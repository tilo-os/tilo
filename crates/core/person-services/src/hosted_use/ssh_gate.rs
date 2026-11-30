//! Server-side vault-backed SSH signing broker and dev-auth discovery for machine workers.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use accounts::vault_items::{self, ItemId, ItemKind, Place, UsedFor, VaultItems};
use ed25519_dalek::{Signer as _, SigningKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tilo_actions::text::base64_encode;
use zeroize::Zeroizing;

use super::broker::{GateApprover, GateCaller};
use super::http_guard::{absorb_bytes, normalize_entry_id};
use super::not_delegated;
use crate::PersonServices;
use crate::asking::{ssh_once_scope, ssh_sign_scope};

pub const SSH_SIGN_WORD: &str = "tilo.egress/ssh-sign";
pub const MAX_SIGN_DATA_BYTES: usize = 64 * 1024;
const OPENSSH_KEY_MAGIC: &[u8] = b"openssh-key-v1\0";
const SSH_ED25519: &str = "ssh-ed25519";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshIdentityView {
    pub item_id: String,
    pub key_type: String,
    pub public_key_blob_base64: String,
    pub public_key_openssh: String,
    pub fingerprint_sha256: String,
    pub comment: String,
    pub places: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshSignRequest {
    pub item_id: String,
    pub host: String,
    pub data_base64: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshSignResponse {
    pub item_id: String,
    pub algorithm: String,
    pub signature_blob_base64: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshApprovalNeeded {
    pub item_id: String,
    pub place: String,
    pub digest: String,
    pub fingerprint_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SshGateOutcome {
    Ok(SshSignResponse),
    NeedsApproval(SshApprovalNeeded),
    Refused { status: u16, reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevHttpAuthView {
    pub item_id: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sent_in: String,
    pub places: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevAuthSummary {
    pub ssh_identities: Vec<SshIdentityView>,
    pub http_items: Vec<DevHttpAuthView>,
}

struct ParsedEd25519Key {
    public_blob: Vec<u8>,
    secret_seed: Zeroizing<[u8; 32]>,
    comment: String,
}

fn decode_base64_standard(input: &str) -> Result<Vec<u8>, String> {
    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let val = |b: u8| match b {
        b'A'..=b'Z' => Ok(b.saturating_sub(b'A')),
        b'a'..=b'z' => Ok(b.saturating_sub(b'a').saturating_add(26)),
        b'0'..=b'9' => Ok(b.saturating_sub(b'0').saturating_add(52)),
        b'+' | b'-' => Ok(62),
        b'/' | b'_' => Ok(63),
        _ => Err("invalid base64 character".to_owned()),
    };
    let mut out = Vec::with_capacity(cleaned.len());
    for c in cleaned.chunks(4) {
        let (Some(&c0), Some(&c1)) = (c.first(), c.get(1)) else {
            return Err("invalid base64 length".to_owned());
        };
        let (b0, b1) = (val(c0)?, val(c1)?);
        out.push((b0 << 2) | (b1 >> 4));
        if let Some(&c2) = c.get(2).filter(|&&b| b != b'=') {
            let b2 = val(c2)?;
            out.push((b1 << 4) | (b2 >> 2));
            if let Some(&c3) = c.get(3).filter(|&&b| b != b'=') {
                out.push((b2 << 6) | val(c3)?);
            }
        }
    }
    Ok(out)
}

fn read_u32(slice: &[u8], cur: &mut usize) -> Result<u32, String> {
    let end = cur
        .checked_add(4)
        .filter(|e| *e <= slice.len())
        .ok_or_else(|| "truncated OpenSSH key data".to_owned())?;
    let bytes: [u8; 4] = slice
        .get(*cur..end)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| "truncated OpenSSH key u32".to_owned())?;
    *cur = end;
    Ok(u32::from_be_bytes(bytes))
}

fn read_ssh_string<'a>(slice: &'a [u8], cur: &mut usize) -> Result<&'a [u8], String> {
    let len = usize::try_from(read_u32(slice, cur)?).map_err(|_| "length overflow".to_owned())?;
    let end = cur
        .checked_add(len)
        .filter(|e| *e <= slice.len())
        .ok_or_else(|| "truncated OpenSSH string".to_owned())?;
    let out = slice
        .get(*cur..end)
        .ok_or_else(|| "truncated OpenSSH string".to_owned())?;
    *cur = end;
    Ok(out)
}

fn push_ssh_string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn parse_openssh_ed25519_private_key(pem: &str) -> Result<ParsedEd25519Key, String> {
    let (mut b64, mut inside) = (Zeroizing::new(String::new()), false);
    for line in pem.lines().map(str::trim) {
        if line == "-----BEGIN OPENSSH PRIVATE KEY-----" {
            inside = true;
        } else if line == "-----END OPENSSH PRIVATE KEY-----" {
            break;
        } else if inside {
            b64.push_str(line);
        }
    }
    if b64.is_empty() {
        return Err("expected an OpenSSH PEM private key (BEGIN OPENSSH PRIVATE KEY)".into());
    }
    let raw = Zeroizing::new(decode_base64_standard(&b64)?);
    if !raw.starts_with(OPENSSH_KEY_MAGIC) {
        return Err("unsupported SSH private key header (expected openssh-key-v1)".into());
    }
    let mut cur = OPENSSH_KEY_MAGIC.len();
    let (cipher, kdf, _) = (
        read_ssh_string(&raw, &mut cur)?,
        read_ssh_string(&raw, &mut cur)?,
        read_ssh_string(&raw, &mut cur)?,
    );
    if cipher != b"none" || kdf != b"none" {
        return Err(
            "passphrase-encrypted SSH private keys must be decrypted before sealing in the vault"
                .into(),
        );
    }
    if read_u32(&raw, &mut cur)? < 1 {
        return Err("OpenSSH private key contains no keys".into());
    }
    let (public_blob, priv_sec, mut pc) = (
        read_ssh_string(&raw, &mut cur)?.to_vec(),
        read_ssh_string(&raw, &mut cur)?,
        0,
    );
    if read_u32(priv_sec, &mut pc)? != read_u32(priv_sec, &mut pc)? {
        return Err("OpenSSH private key check integers did not match".into());
    }
    if read_ssh_string(priv_sec, &mut pc)? != SSH_ED25519.as_bytes() {
        return Err("only ssh-ed25519 keys are currently supported by the host SSH signer".into());
    }
    let _ = read_ssh_string(priv_sec, &mut pc)?;
    let seed_slice = read_ssh_string(priv_sec, &mut pc)?
        .get(..32)
        .ok_or_else(|| "truncated Ed25519 private key bytes".to_owned())?;
    let mut seed = Zeroizing::new([0u8; 32]);
    seed.copy_from_slice(seed_slice);
    let comment = String::from_utf8_lossy(read_ssh_string(priv_sec, &mut pc)?)
        .trim()
        .to_owned();
    let mut expected = Vec::with_capacity(56);
    push_ssh_string(&mut expected, SSH_ED25519.as_bytes());
    push_ssh_string(
        &mut expected,
        SigningKey::from_bytes(&seed).verifying_key().as_bytes(),
    );
    if public_blob != expected {
        return Err("OpenSSH public key blob did not match Ed25519 private key".into());
    }
    Ok(ParsedEd25519Key {
        public_blob,
        secret_seed: seed,
        comment,
    })
}

fn public_key_view(
    item_id: &str,
    parsed: &ParsedEd25519Key,
    places: Vec<String>,
) -> SshIdentityView {
    let blob_b64 = base64_encode(&parsed.public_blob, false, true);
    let openssh = if parsed.comment.is_empty() {
        format!("{SSH_ED25519} {blob_b64}")
    } else {
        format!("{SSH_ED25519} {blob_b64} {}", parsed.comment)
    };
    let fp = base64_encode(&Sha256::digest(&parsed.public_blob), false, false);
    SshIdentityView {
        item_id: item_id.to_owned(),
        key_type: SSH_ED25519.to_owned(),
        public_key_blob_base64: blob_b64,
        public_key_openssh: openssh,
        fingerprint_sha256: format!("SHA256:{fp}"),
        comment: parsed.comment.clone(),
        places,
    }
}

pub fn parse_ssh_place(raw: &str) -> Result<Place, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Err("SSH signing target host is required".into());
    }
    let place = if t.contains("://") {
        Place::parse(t)
    } else {
        Place::parse(&format!("ssh://{t}"))
    }
    .map_err(|e| e.to_string())?;
    if place.scheme() != "ssh" {
        return Err("SSH signing requires an ssh:// target".into());
    }
    Ok(place)
}

#[must_use]
pub fn ssh_sign_digest(item_id: &str, place: &str, data: &[u8]) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"tilo.ssh.sign.v1");
    for part in [item_id.as_bytes(), place.as_bytes(), data] {
        absorb_bytes(&mut h, part);
    }
    hex::encode(h.finalize().as_bytes().get(..16).unwrap_or_default())
}

fn sign_ed25519_openssh_blob(seed: &[u8; 32], data: &[u8]) -> String {
    let mut blob = Vec::with_capacity(88);
    push_ssh_string(&mut blob, SSH_ED25519.as_bytes());
    push_ssh_string(
        &mut blob,
        &SigningKey::from_bytes(seed).sign(data).to_bytes(),
    );
    base64_encode(&blob, false, true)
}

fn inspect_ssh_identity_in(
    items: &mut VaultItems,
    id: &ItemId,
    places: Vec<String>,
) -> Result<SshIdentityView, String> {
    let first = Place::parse(
        places
            .first()
            .ok_or_else(|| "SSH key vault item has no bound place".to_owned())?,
    )
    .map_err(|e| e.to_string())?;
    let released = items
        .use_for(
            id,
            ItemKind::SshKey,
            std::slice::from_ref(&first),
            "tilo-ssh-identities",
            UsedFor {
                using: "tilo.egress/ssh-list-public",
                what: "read public key",
                allowed: None,
            },
        )
        .map_err(|e| e.to_string())?;
    Ok(public_key_view(
        id.as_str(),
        &parse_openssh_ed25519_private_key(released.secret.as_str())?,
        places,
    ))
}

fn validate_ssh_sign_request(
    caller: &GateCaller,
    req: &SshSignRequest,
) -> Result<(String, ItemId, Place, Vec<u8>), (u16, String)> {
    let item_id = normalize_entry_id(&req.item_id).to_owned();
    if !caller.may_use(&item_id) {
        return Err((403, not_delegated().to_owned()));
    }
    let item = ItemId::parse(&item_id)
        .ok_or_else(|| (404, vault_items::ItemError::NotFound.to_string()))?;
    let place = parse_ssh_place(&req.host).map_err(|r| (400, r))?;
    let data = decode_base64_standard(&req.data_base64).map_err(|r| (400, r))?;
    if data.is_empty() || data.len() > MAX_SIGN_DATA_BYTES {
        return Err((
            400,
            "SSH signing payload must be non-empty and at most 64 KiB".into(),
        ));
    }
    Ok((item_id, item, place, data))
}

impl PersonServices {
    /// Approve one exact SSH signing request (bound by its digest).
    pub fn allow_ssh_once(
        &self,
        person: [u8; 32],
        workspace: &str,
        agent: &str,
        digest: &str,
    ) {
        if let Err(error) = self.grant_once_asking(&person, ssh_once_scope(workspace, agent, digest))
        {
            tracing::warn!(%error, "refused invalid broker ssh once approval scope");
        }
    }

    /// Grant standing SSH authentication signing for one vault SSH key at one place.
    pub async fn allow_ssh_always(
        &self,
        person: [u8; 32],
        workspace: &str,
        item_id: &str,
        place_raw: &str,
        (agent, agent_name): (&str, &str),
    ) -> Result<(), String> {
        let item = ItemId::parse(normalize_entry_id(item_id))
            .ok_or_else(|| vault_items::ItemError::NotFound.to_string())?;
        let place = parse_ssh_place(place_raw)?;
        self.verify_vault_item_fits(workspace, &item, &place, &[ItemKind::SshKey])
            .await?;
        self.grant_gate_always(
            &person,
            ssh_sign_scope(workspace, agent, item.as_str(), place.as_str()),
            agent_name,
            "Sign SSH authentication",
            place.as_str(),
        )
    }

    /// List SSH public identities available to `caller`.
    pub async fn ssh_identities(&self, caller: &GateCaller) -> Vec<SshIdentityView> {
        self.vault_at(&caller.workspace)
            .changing(|items| {
                let facts: Vec<_> = items
                    .facts()
                    .into_iter()
                    .filter(|f| f.kind == ItemKind::SshKey && caller.may_use(f.id.as_str()))
                    .collect();
                Ok(facts
                    .into_iter()
                    .filter_map(|f| {
                        inspect_ssh_identity_in(
                            items,
                            &f.id,
                            f.places.into_iter().map(String::from).collect(),
                        )
                        .ok()
                    })
                    .collect())
            })
            .await
            .unwrap_or_default()
    }

    /// Summarize non-secret SSH and HTTP developer credentials available to `caller`.
    pub async fn dev_auth_summary(&self, caller: &GateCaller) -> DevAuthSummary {
        let ws_root = self.workspace_root(&caller.workspace);
        let mcp_owned = crate::connections::owned_vault_entry_ids(&ws_root);
        self.vault_at(&caller.workspace)
            .changing(|items| {
                let mut summary = DevAuthSummary::default();
                let facts = items.facts();
                for f in facts {
                    if !caller.may_use(f.id.as_str()) || mcp_owned.contains(f.id.as_str()) {
                        continue;
                    }
                    let places: Vec<String> = f.places.into_iter().map(String::from).collect();
                    match f.kind {
                        ItemKind::SshKey => {
                            if let Ok(v) = inspect_ssh_identity_in(items, &f.id, places) {
                                summary.ssh_identities.push(v);
                            }
                        }
                        ItemKind::Key | ItemKind::Login
                            if places
                                .iter()
                                .any(|p| p.starts_with("https://") || p.starts_with("http://")) =>
                        {
                            let (kind, sent_in) = if f.kind == ItemKind::Login {
                                ("login".to_owned(), "basic".to_owned())
                            } else {
                                (
                                    "key".to_owned(),
                                    items
                                        .key_in(&f.id)
                                        .map_or_else(|_| "bearer".to_owned(), |h| h.to_string()),
                                )
                            };
                            summary.http_items.push(DevHttpAuthView {
                                item_id: f.id.as_str().to_owned(),
                                kind,
                                sent_in,
                                places,
                            });
                        }
                        ItemKind::Key
                        | ItemKind::Login
                        | ItemKind::CodeGenerator
                        | ItemKind::Value
                        | ItemKind::Note
                        | ItemKind::Wifi => {}
                    }
                }
                Ok(summary)
            })
            .await
            .unwrap_or_default()
    }

    /// Generate a `.gitconfig` snippet routing HTTPS hosts through the egress credential proxy.
    pub async fn dev_auth_gitconfig(
        &self,
        caller: &GateCaller,
        egress_url: &str,
    ) -> String {
        let base = egress_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return String::new();
        }
        let mut by_auth: BTreeMap<String, (bool, String)> = BTreeMap::new();
        for item in &self.dev_auth_summary(caller).await.http_items {
            let is_login = item.kind == "login";
            for auth in item.places.iter().filter_map(|p| {
                let a = p.strip_prefix("https://")?.trim_end_matches('/');
                (!a.is_empty()
                    && !a.contains('/')
                    && !a.contains('@')
                    && !a.chars().any(char::is_whitespace))
                .then_some(a)
            }) {
                if !by_auth.get(auth).is_some_and(|(ex, _)| *ex || !is_login) {
                    by_auth.insert(auth.to_owned(), (is_login, item.item_id.clone()));
                }
            }
        }
        let mut out = String::new();
        for (auth, (_, id)) in by_auth {
            let _ = write!(
                out,
                "[url \"{base}/v1/proxy/{id}/{auth}/\"]\n\tinsteadOf = https://{auth}/\n"
            );
        }
        out
    }

    /// Sign an SSH challenge payload using a vault-sealed Ed25519 key.
    pub async fn ssh_sign(
        &self,
        caller: &GateCaller,
        request: SshSignRequest,
    ) -> SshGateOutcome {
        let (item_id, item, place, data) = match validate_ssh_sign_request(caller, &request) {
            Ok(v) => v,
            Err((status, reason)) => return SshGateOutcome::Refused { status, reason },
        };
        let digest = ssh_sign_digest(item.as_str(), place.as_str(), &data);
        let outcome = self
            .vault_at(&caller.workspace)
            .changing(|vault| {
                if let Err(e) = vault.fits(&item, ItemKind::SshKey, std::slice::from_ref(&place)) {
                    return Ok(SshGateOutcome::Refused {
                        status: if matches!(e, vault_items::ItemError::NotFound) {
                            404
                        } else {
                            403
                        },
                        reason: e.to_string(),
                    });
                }
                let Some(allowed) = GateApprover::Services(self).check_lasting_or_once(
                    caller,
                    |ws| ssh_sign_scope(ws, &caller.agent, item.as_str(), place.as_str()),
                    ssh_once_scope(&caller.workspace, &caller.agent, &digest),
                ) else {
                    let fp = inspect_ssh_identity_in(
                        vault,
                        &item,
                        vec![place.as_str().to_owned()],
                    )
                    .map(|v| v.fingerprint_sha256)
                    .unwrap_or_default();
                    return Ok(SshGateOutcome::NeedsApproval(SshApprovalNeeded {
                        item_id: item_id.clone(),
                        place: place.as_str().to_owned(),
                        digest: digest.clone(),
                        fingerprint_sha256: fp,
                    }));
                };
                let what = format!("ssh-sign {}", place.as_str());
                let released = match vault.use_for(
                    &item,
                    ItemKind::SshKey,
                    std::slice::from_ref(&place),
                    &caller.agent_name,
                    UsedFor {
                        using: SSH_SIGN_WORD,
                        what: &what,
                        allowed: Some(allowed),
                    },
                ) {
                    Ok(r) => r,
                    Err(e) => {
                        return Ok(SshGateOutcome::Refused {
                            status: 403,
                            reason: e.to_string(),
                        });
                    }
                };
                Ok(match parse_openssh_ed25519_private_key(released.secret.as_str()) {
                    Ok(p) => SshGateOutcome::Ok(SshSignResponse {
                        item_id: item_id.clone(),
                        algorithm: SSH_ED25519.to_owned(),
                        signature_blob_base64: sign_ed25519_openssh_blob(&p.secret_seed, &data),
                    }),
                    Err(reason) => SshGateOutcome::Refused {
                        status: 400,
                        reason,
                    },
                })
            })
            .await;
        match outcome {
            Ok(res) => res,
            Err(reason) => SshGateOutcome::Refused {
                status: 500,
                reason,
            },
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn add_gate_ssh_key_for_test(
        &self,
        workspace: &str,
        places: &[&str],
        pem: &str,
    ) -> Result<String, String> {
        self.add_gate_item_for_test(
            workspace,
            ItemKind::SshKey,
            places
                .iter()
                .map(|p| parse_ssh_place(p))
                .collect::<Result<Vec<_>, _>>()?,
            pem,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "in a test these are assertions"
    )]

    use ed25519_dalek::{Signature, Verifier as _, VerifyingKey};

    use super::*;

    fn synthetic_pem(seed: [u8; 32], comment: &str) -> String {
        let pub_bytes = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
        let (mut pub_blob, mut priv_b, mut raw) = (Vec::new(), Vec::new(), Vec::new());
        push_ssh_string(&mut pub_blob, SSH_ED25519.as_bytes());
        push_ssh_string(&mut pub_blob, &pub_bytes);
        priv_b.extend_from_slice(&0x1234_5678_u32.to_be_bytes());
        priv_b.extend_from_slice(&0x1234_5678_u32.to_be_bytes());
        push_ssh_string(&mut priv_b, SSH_ED25519.as_bytes());
        push_ssh_string(&mut priv_b, &pub_bytes);
        push_ssh_string(&mut priv_b, &[seed.as_slice(), &pub_bytes].concat());
        push_ssh_string(&mut priv_b, comment.as_bytes());
        let mut pad = 1u8;
        while priv_b.len() % 8 != 0 {
            priv_b.push(pad);
            pad = pad.wrapping_add(1);
        }
        raw.extend_from_slice(OPENSSH_KEY_MAGIC);
        for s in [b"none".as_slice(), b"none", b""] {
            push_ssh_string(&mut raw, s);
        }
        raw.extend_from_slice(&1_u32.to_be_bytes());
        push_ssh_string(&mut raw, &pub_blob);
        push_ssh_string(&mut raw, &priv_b);
        format!(
            "-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n",
            base64_encode(&raw, false, true)
        )
    }

    #[tokio::test]
    async fn parses_signs_enforces_binding_approval_and_generates_dev_auth_gitconfig() {
        let seed = [0x42u8; 32];
        let parsed = parse_openssh_ed25519_private_key(&synthetic_pem(seed, "ada@tilo")).unwrap();
        assert_eq!(parsed.comment, "ada@tilo");
        let sig_blob =
            decode_base64_standard(&sign_ed25519_openssh_blob(&parsed.secret_seed, b"chal"))
                .unwrap();
        let mut cur = 0;
        assert_eq!(
            read_ssh_string(&sig_blob, &mut cur).unwrap(),
            SSH_ED25519.as_bytes()
        );
        let sig = Signature::from_slice(read_ssh_string(&sig_blob, &mut cur).unwrap()).unwrap();
        VerifyingKey::from_bytes(&SigningKey::from_bytes(&seed).verifying_key().to_bytes())
            .unwrap()
            .verify(b"chal", &sig)
            .unwrap();

        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let server = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let ws = PersonServices::of(server.workspaces());
        let (workspace, _workspace_id, _actions) = crate::fixtures::hosted(&ws).await;
        let person = [0x11u8; 32];
        let item_id = ws
            .add_gate_ssh_key_for_test(
                &workspace,
                &["ssh://github.com:22"],
                &synthetic_pem([0x24u8; 32], "x@m"),
            )
            .await
            .unwrap();
        let caller = GateCaller {
            person,
            workspace: workspace.clone(),
            agent: "coder-1".into(),
            agent_name: "Coder".into(),
            delegated_items: None,
        };
        let ids = ws.ssh_identities(&caller).await;
        assert!(
            ids.len() == 1
                && ids[0].public_key_openssh.starts_with("ssh-ed25519 ")
                && ids[0].fingerprint_sha256.starts_with("SHA256:")
        );

        let data_b64 = base64_encode(b"challenge", false, true);
        let req = |host: &str| SshSignRequest {
            item_id: item_id.clone(),
            host: host.into(),
            data_base64: data_b64.clone(),
        };
        assert!(matches!(
            ws.ssh_sign(&caller, req("evil.example")).await,
            SshGateOutcome::Refused { status: 403, .. }
        ));
        assert!(matches!(
            ws.ssh_sign(
                &GateCaller {
                    delegated_items: Some(std::collections::BTreeSet::new()),
                    ..caller.clone()
                },
                req("github.com")
            )
            .await,
            SshGateOutcome::Refused { status: 403, .. }
        ));
        let SshGateOutcome::NeedsApproval(need) =
            ws.ssh_sign(&caller, req("github.com")).await
        else {
            panic!("expected NeedsApproval");
        };
        assert_eq!(need.place, "ssh://github.com:22");
        ws.allow_ssh_once(person, &workspace, "coder-1", &need.digest);
        assert!(matches!(
            ws.ssh_sign(&caller, req("github.com")).await,
            SshGateOutcome::Ok(_)
        ));
        assert!(matches!(
            ws.ssh_sign(&caller, req("github.com")).await,
            SshGateOutcome::NeedsApproval(_)
        ));

        let (fkey, fgit, npm) = ws
            .vault_at(&workspace)
            .changing(|v| {
                let add = |v: &mut VaultItems, k, o, u: &str, s: &str| {
                    v.add(accounts::vault_items::NewItem::new(
                        k,
                        vec![Place::parse(o).unwrap()],
                        u.into(),
                        s.into(),
                    ))
                    .unwrap()
                    .id
                    .as_str()
                    .to_owned()
                };
                let fkey = add(
                    v,
                    ItemKind::Key,
                    "https://code.tilo.so",
                    "",
                    "tok-1234567890abcdef",
                );
                let fgit = add(
                    v,
                    ItemKind::Login,
                    "https://code.tilo.so",
                    "alice",
                    "pass-1234567890abcdef",
                );
                let npm = add(
                    v,
                    ItemKind::Key,
                    "https://registry.npmjs.org",
                    "",
                    "npm-1234567890abcdef",
                );
                Ok((fkey, fgit, npm))
            })
            .await
            .unwrap();
        assert_eq!(
            ws.dev_auth_summary(&caller)
                .await
                .http_items
                .iter()
                .find(|i| i.item_id == fgit)
                .unwrap()
                .sent_in,
            "basic"
        );
        let gc = ws
            .dev_auth_gitconfig(&caller, "http://127.0.0.1:4100")
            .await;
        assert!(
            gc.contains(&format!(
                "[url \"http://127.0.0.1:4100/v1/proxy/{fgit}/code.tilo.so/\"]\n\tinsteadOf = https://code.tilo.so/"
            )) && !gc.contains(&fkey)
                && gc.contains(&npm)
        );
        server.shutdown().await;
    }
}
