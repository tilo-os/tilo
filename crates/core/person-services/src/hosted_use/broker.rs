//! Host-side credential & egress broker for machine workers.

use std::collections::BTreeSet;
use std::time::Duration;

use accounts::vault_items::{self, Allowance, ItemId, ItemKind, KeyIn, Place, UsedFor};
use collab_types::WorkspaceId;
use serde::{Deserialize, Serialize};
use tilo_actions::remote::asking::{Asked, Words};
use tilo_net::{HeaderName, HeaderValue, Method, Url};

use super::http_guard::{
    AcceptEncodingPolicy, GuardedRequest, HeaderGuardError, INSIDE, Struck, UrlGuardError,
    VaultPreflight, absorb_bytes, normalize_entry_id, sanitize_request_headers, send_and_scrub,
    validate_url,
};
use super::not_delegated;
use crate::asking::{Allowing, AskingDecision, egress_once_scope, egress_read_scope};
use crate::connections::wire::{Destinations, Lookup, system_lookup};
use crate::{PersonServices, VaultAt};

pub const EGRESS_READ_WORD: &str = "tilo.egress/read";
pub const EGRESS_OUTSIDE_WORD: &str = "tilo.egress/outside";
pub(super) const GLOBAL_EGRESS_WORKSPACE: &str = "*";
pub const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(60);

const NOT_A_URL: &str = "An egress request names a valid http(s) URL";
const NOT_AN_HTTPS_URL: &str = "External egress requires an https:// address";
const UNSUPPORTED_METHOD: &str = "Only GET, HEAD, OPTIONS, POST, PUT, PATCH and DELETE are allowed";
const BODY_TOO_LARGE: &str = "The request body is larger than the egress broker carries";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EgressEffect {
    Read,
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalReason {
    MutatingRequest,
    AuthenticatedRead,
    UnauthenticatedRead,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GatePolicy {
    pub allow_public_reads: bool,
}

#[derive(Clone, Debug)]
pub struct GateCaller {
    pub person: [u8; 32],
    pub workspace: String,
    pub agent: String,
    pub agent_name: String,
    pub delegated_items: Option<BTreeSet<String>>,
}

impl GateCaller {
    #[must_use]
    pub fn may_use(&self, item_id: &str) -> bool {
        self.delegated_items
            .as_ref()
            .is_none_or(|allowed| allowed.contains(item_id))
    }
}

#[derive(Clone, Debug)]
pub struct EgressRequest {
    pub method: String,
    pub url: String,
    pub vault_item: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EgressResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressApprovalNeeded {
    pub effect: EgressEffect,
    pub reason: ApprovalReason,
    pub method: String,
    pub origin: String,
    pub path: String,
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_item: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateOutcome {
    Ok(EgressResponse),
    NeedsApproval(EgressApprovalNeeded),
    Refused { status: u16, reason: String },
}

#[must_use]
pub fn request_digest(
    method: &str,
    canonical_url: &str,
    vault_item: Option<&str>,
    headers: &[(String, String)],
    body: &[u8],
) -> String {
    let mut hdrs: Vec<(String, String)> = headers
        .iter()
        .filter_map(|(n, v)| {
            let l = n.trim().to_ascii_lowercase();
            (!l.is_empty() && l != "accept-encoding").then(|| (l, v.trim().to_owned()))
        })
        .collect();
    hdrs.sort();
    let mut h = blake3::Hasher::new();
    h.update(b"tilo.egress.v2");
    for s in [
        method.as_bytes(),
        canonical_url.as_bytes(),
        vault_item.unwrap_or_default().as_bytes(),
    ] {
        absorb_bytes(&mut h, s);
    }
    h.update(&u64::try_from(hdrs.len()).unwrap_or(u64::MAX).to_le_bytes());
    for (n, v) in &hdrs {
        absorb_bytes(&mut h, n.as_bytes());
        absorb_bytes(&mut h, v.as_bytes());
    }
    absorb_bytes(&mut h, body);
    hex::encode(h.finalize().as_bytes().get(..16).unwrap_or_default())
}

pub(crate) enum GateApprover<'a> {
    Services(&'a PersonServices),
    #[cfg(test)]
    Local(&'a crate::asking::LocalAsking),
}

impl GateApprover<'_> {
    pub(super) fn decide_and_spend(
        &self,
        person: &[u8; 32],
        scope: &Asked,
    ) -> Option<AskingDecision> {
        match self {
            Self::Services(services) => services.decide_and_spend_asking(person, scope),
            #[cfg(test)]
            Self::Local(local) => local.decide_and_spend(person, scope),
        }
    }

    pub(super) fn permission_used(&self, person: &[u8; 32], id: &str) {
        match self {
            Self::Services(services) => services.permission_used(person, id),
            #[cfg(test)]
            Self::Local(_) => {}
        }
    }

    pub(super) fn check_lasting_or_once(
        &self,
        caller: &GateCaller,
        lasting_scope: impl Fn(&str) -> Asked,
        once_scope: &Asked,
    ) -> Option<Allowance> {
        for ws in [caller.workspace.as_str(), GLOBAL_EGRESS_WORKSPACE] {
            if let Some(decision) = self.decide_and_spend(&caller.person, &lasting_scope(ws)) {
                return Some(match decision {
                    AskingDecision::Lasting(id) => {
                        self.permission_used(&caller.person, &id);
                        Allowance::Always
                    }
                    AskingDecision::Once => Allowance::Once,
                });
            }
        }
        self.decide_and_spend(&caller.person, once_scope)
            .map(|_| Allowance::Once)
    }
}

pub(crate) struct GateEnv<'a> {
    pub(crate) reach: Destinations,
    pub(crate) lookup: Lookup,
    pub(crate) vault: VaultAt<'a>,
    pub(crate) approver: GateApprover<'a>,
}

fn classify_method(raw: &str) -> Result<(Method, EgressEffect), (u16, String)> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "GET" => Ok((Method::GET, EgressEffect::Read)),
        "HEAD" => Ok((Method::HEAD, EgressEffect::Read)),
        "OPTIONS" => Ok((Method::OPTIONS, EgressEffect::Read)),
        "POST" => Ok((Method::POST, EgressEffect::Outside)),
        "PUT" => Ok((Method::PUT, EgressEffect::Outside)),
        "PATCH" => Ok((Method::PATCH, EgressEffect::Outside)),
        "DELETE" => Ok((Method::DELETE, EgressEffect::Outside)),
        _ => Err((405, UNSUPPORTED_METHOD.to_owned())),
    }
}

fn parse_url(raw: &str, reach: Destinations) -> Result<(Url, Place), (u16, String)> {
    validate_url(raw, reach).map_err(|e| match e {
        UrlGuardError::InvalidUrl => (400, NOT_A_URL.to_owned()),
        UrlGuardError::EmbeddedCredentials => (
            400,
            "Egress URLs may not carry embedded credentials; reference a vault item instead"
                .to_owned(),
        ),
        UrlGuardError::NotHttps => (403, NOT_AN_HTTPS_URL.to_owned()),
        UrlGuardError::DisallowedDestination => (403, INSIDE.to_owned()),
    })
}

fn sanitize_headers(
    raw: &[(String, String)],
    key_in: Option<&KeyIn>,
) -> Result<Vec<(HeaderName, HeaderValue)>, (u16, String)> {
    sanitize_request_headers(
        raw.iter().map(|(n, v)| (n.as_str(), v.as_str())),
        key_in,
        AcceptEncodingPolicy::ForceIdentity,
    )
    .map_err(|e| match e {
        HeaderGuardError::TooManyHeaders => (400, "Too many request headers".to_owned()),
        HeaderGuardError::ReservedHeader(l) => (
            400,
            format!("The header {l} is reserved for the host broker and cannot be set by a worker"),
        ),
        HeaderGuardError::ValueTooLarge => (400, "A header value is too large".to_owned()),
        HeaderGuardError::InvalidName => (400, "Invalid header name".to_owned()),
        HeaderGuardError::InvalidValue => (400, "Invalid header value".to_owned()),
    })
}

struct ValidatedRequest<'a> {
    method: Method,
    effect: EgressEffect,
    url: Url,
    place: Place,
    vault: Option<VaultPreflight<'a>>,
    headers: Vec<(HeaderName, HeaderValue)>,
    body: Vec<u8>,
}

fn approval_challenge(
    v: &ValidatedRequest<'_>,
    reason: ApprovalReason,
    digest: String,
) -> EgressApprovalNeeded {
    EgressApprovalNeeded {
        effect: v.effect,
        reason,
        method: v.method.as_str().to_owned(),
        origin: v.url.origin().ascii_serialization(),
        path: v.url.path().to_owned(),
        digest,
        vault_item: v.vault.as_ref().map(|vault| vault.item_id.clone()),
    }
}

async fn validate_request<'a>(
    env: &GateEnv<'a>,
    caller: &GateCaller,
    req: EgressRequest,
) -> Result<ValidatedRequest<'a>, (u16, String)> {
    let (method, effect) = classify_method(&req.method)?;
    if req.body.len() > MAX_BODY_BYTES {
        return Err((413, BODY_TOO_LARGE.to_owned()));
    }
    let (url, place) = parse_url(&req.url, env.reach)?;
    let vault = if let Some(raw_item) = req.vault_item.as_deref() {
        if !caller.may_use(normalize_entry_id(raw_item)) {
            return Err((403, not_delegated().to_owned()));
        }
        Some(VaultPreflight::open(env.vault, raw_item, &url, &place).await?)
    } else {
        None
    };
    let headers = sanitize_headers(&req.headers, vault.as_ref().map(|v| &v.key_in))?;
    Ok(ValidatedRequest {
        method,
        effect,
        url,
        place,
        vault,
        headers,
        body: req.body,
    })
}

fn authorize_egress(
    env: &GateEnv<'_>,
    caller: &GateCaller,
    v: &ValidatedRequest<'_>,
    policy: GatePolicy,
) -> Result<Option<Allowance>, Box<EgressApprovalNeeded>> {
    let sanitized: Vec<(String, String)> = v
        .headers
        .iter()
        .map(|(n, val)| {
            (
                n.as_str().to_owned(),
                val.to_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    let digest = request_digest(
        v.method.as_str(),
        v.url.as_str(),
        v.vault.as_ref().map(|x| x.item_id.as_str()),
        &sanitized,
        &v.body,
    );
    let once = || egress_once_scope(&caller.workspace, &caller.agent, &digest);
    let spend_once = || {
        env.approver
            .decide_and_spend(&caller.person, &once())
            .is_some()
    };
    match (v.effect, &v.vault) {
        (EgressEffect::Outside, _) if spend_once() => Ok(Some(Allowance::Once)),
        (EgressEffect::Outside, _) => Err(Box::new(approval_challenge(
            v,
            ApprovalReason::MutatingRequest,
            digest,
        ))),
        (EgressEffect::Read, Some(vault)) => env
            .approver
            .check_lasting_or_once(
                caller,
                |ws| egress_read_scope(ws, &caller.agent, vault.item.as_str(), v.place.as_str()),
                &once(),
            )
            .map(Some)
            .ok_or_else(|| {
                Box::new(approval_challenge(
                    v,
                    ApprovalReason::AuthenticatedRead,
                    digest,
                ))
            }),
        (EgressEffect::Read, None) if policy.allow_public_reads || spend_once() => Ok(None),
        (EgressEffect::Read, None) => Err(Box::new(approval_challenge(
            v,
            ApprovalReason::UnauthenticatedRead,
            digest,
        ))),
    }
}

async fn release_and_inject_secret(
    caller: &GateCaller,
    mut v: ValidatedRequest<'_>,
    allowance: Option<Allowance>,
) -> Result<(GuardedRequest, Struck), (u16, String)> {
    let struck = if let Some(vault) = v.vault.take() {
        let using = match v.effect {
            EgressEffect::Read => EGRESS_READ_WORD,
            EgressEffect::Outside => EGRESS_OUTSIDE_WORD,
        };
        vault
            .release_and_key(
                &v.place,
                &caller.agent_name,
                UsedFor {
                    using,
                    what: "",
                    allowed: allowance,
                },
                &v.method,
                &mut v.url,
                &mut v.headers,
            )
            .await?
    } else {
        Struck::of(&[])
    };
    Ok((
        GuardedRequest {
            method: v.method,
            url: v.url,
            headers: v.headers,
            body: v.body,
            deadline: DEADLINE,
            max_body_bytes: MAX_RESPONSE_BYTES,
        },
        struck,
    ))
}

pub(crate) async fn execute(
    env: GateEnv<'_>,
    caller: &GateCaller,
    request: EgressRequest,
    policy: GatePolicy,
) -> GateOutcome {
    let (guarded, struck) = {
        let validated = match validate_request(&env, caller, request).await {
            Ok(v) => v,
            Err((status, reason)) => return GateOutcome::Refused { status, reason },
        };
        let allowance = match authorize_egress(&env, caller, &validated, policy) {
            Ok(a) => a,
            Err(need) => return GateOutcome::NeedsApproval(*need),
        };
        match release_and_inject_secret(caller, validated, allowance).await {
            Ok(pair) => pair,
            Err((status, reason)) => return GateOutcome::Refused { status, reason },
        }
    };
    match send_and_scrub(env.reach, env.lookup, guarded, &struck, true).await {
        Ok(r) => GateOutcome::Ok(EgressResponse {
            status: r.status,
            headers: r.headers,
            body: r.body,
            truncated: r.truncated,
        }),
        Err(e) => {
            let (status, reason) = e.into_status_message("The upstream response was cut short");
            GateOutcome::Refused { status, reason }
        }
    }
}

impl PersonServices {
    pub(super) fn grant_gate_always(
        &self,
        person: &[u8; 32],
        scope: Asked,
        agent_name: &str,
        action: &str,
        on: &str,
    ) -> Result<(), String> {
        self.let_always(
            person,
            Allowing {
                scope,
                name: agent_name.to_owned(),
                words: Words {
                    action: action.to_owned(),
                    on: on.to_owned(),
                    place: String::new(),
                },
                asked_by: None,
            },
        )
        .map(drop)
    }

    pub(super) async fn verify_vault_item_fits(
        &self,
        workspace: &str,
        item: &ItemId,
        place: &Place,
        kinds: &[ItemKind],
    ) -> Result<(), String> {
        let workspaces: Vec<String> = if workspace == GLOBAL_EGRESS_WORKSPACE {
            self.ids()
                .await
                .into_iter()
                .map(|id| id.to_string())
                .collect()
        } else {
            vec![workspace.to_owned()]
        };
        let mut last_err = vault_items::ItemError::NotFound.to_string();
        for ws in workspaces {
            let check = self
                .vault_at(&ws)
                .changing(|v| {
                    for kind in kinds {
                        match v.fits(item, *kind, std::slice::from_ref(place)) {
                            Ok(_) => return Ok(()),
                            Err(vault_items::ItemError::WrongKind) => {}
                            Err(other) => return Err(other),
                        }
                    }
                    Err(vault_items::ItemError::WrongKind)
                })
                .await;
            match check {
                Ok(()) => return Ok(()),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) async fn add_gate_item_for_test(
        &self,
        workspace: &str,
        kind: ItemKind,
        places: Vec<Place>,
        secret: &str,
    ) -> Result<String, String> {
        let secret = secret.to_owned();
        self.vault_at(workspace)
            .changing(|v| {
                v.add(vault_items::NewItem::new(
                    kind,
                    places,
                    String::new(),
                    secret,
                ))
            })
            .await
            .map(|k| k.id.as_str().to_owned())
    }

    /// Approve one exact broker egress request (bound by its digest).
    pub fn allow_egress_once(
        &self,
        person: [u8; 32],
        workspace: &str,
        agent: &str,
        digest: &str,
    ) -> Result<(), String> {
        self.grant_once_asking(&person, egress_once_scope(workspace, agent, digest))
    }

    /// Approve one exact broker egress request, logging invalid scope errors.
    pub fn allow_gate_once(&self, person: [u8; 32], workspace: &str, agent: &str, digest: &str) {
        if let Err(error) = self.allow_egress_once(person, workspace, agent, digest) {
            tracing::warn!(%error, "refused invalid broker once approval scope");
        }
    }

    /// Grant standing read-only authenticated egress for one vault item at one origin.
    pub async fn allow_egress_read_always(
        &self,
        person: [u8; 32],
        workspace: &str,
        item_id: &str,
        origin: &str,
        (agent, agent_name): (&str, &str),
    ) -> Result<(), String> {
        let item = ItemId::parse(normalize_entry_id(item_id))
            .ok_or_else(|| vault_items::ItemError::NotFound.to_string())?;
        let place = Place::parse(origin).map_err(|e| e.to_string())?;
        self.verify_vault_item_fits(workspace, &item, &place, &[ItemKind::Key, ItemKind::Login])
            .await?;
        self.grant_gate_always(
            &person,
            egress_read_scope(workspace, agent, item.as_str(), place.as_str()),
            agent_name,
            "Read from an external service",
            place.as_str(),
        )
    }

    /// Grant standing read-only authenticated egress across workspaces for one vault item.
    pub async fn allow_gate_read(
        &self,
        person: [u8; 32],
        item_id: &str,
        origin: &str,
        agent: (&str, &str),
    ) -> Result<(), String> {
        self.allow_egress_read_always(person, GLOBAL_EGRESS_WORKSPACE, item_id, origin, agent)
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn add_gate_key_for_test(
        &self,
        workspace: &str,
        origin: &str,
        secret: &str,
    ) -> Result<String, String> {
        self.add_gate_item_for_test(
            workspace,
            ItemKind::Key,
            vec![Place::parse(origin).map_err(|e| e.to_string())?],
            secret,
        )
        .await
    }

    /// Which vault items `person` delegates to the host broker in `workspace`.
    /// `None` means all items of `person` are reachable when admitted; `Some(empty)` denies all.
    pub async fn gate_delegated_items(
        &self,
        workspace: WorkspaceId,
        person: [u8; 32],
    ) -> Option<BTreeSet<String>> {
        if self.person_device(workspace, person).await.is_some() {
            None
        } else {
            Some(BTreeSet::new())
        }
    }

    /// Execute one brokered HTTP egress request with credential injection and scrubbing.
    pub async fn proxy_egress(
        &self,
        caller: &GateCaller,
        request: EgressRequest,
        policy: GatePolicy,
    ) -> GateOutcome {
        execute(
            GateEnv {
                reach: self.call_reach(),
                lookup: system_lookup(),
                vault: self.vault_at(&caller.workspace),
                approver: GateApprover::Services(self),
            },
            caller,
            request,
            policy,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "in a test these are the assertion"
    )]

    use std::sync::Mutex;
    use std::sync::atomic::Ordering;

    use accounts::vault_items::{NewItem, VaultItems};
    use test_http::{Reply, Responder};
    use tilo_actions::text::base64_encode;

    use super::super::http_guard::answering;
    use super::*;
    use crate::asking::LocalAsking;

    const SECRET: &str = "ghp_madeUpTestToken/0123+456?789&test=1";
    const PERSON: [u8; 32] = [7; 32];

    fn caller(delegated_items: Option<BTreeSet<String>>) -> GateCaller {
        GateCaller {
            person: PERSON,
            workspace: "ws-1".into(),
            agent: "coder-1".into(),
            agent_name: "Coder".into(),
            delegated_items,
        }
    }

    fn req(method: &str, url: impl Into<String>, vault_item: Option<String>) -> EgressRequest {
        EgressRequest {
            method: method.into(),
            url: url.into(),
            vault_item,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    struct Fx {
        vault: Mutex<VaultItems>,
        asking: LocalAsking,
    }

    impl Fx {
        fn new() -> Self {
            Self {
                vault: Mutex::new(VaultItems::default()),
                asking: LocalAsking::default(),
            }
        }
        fn allow_once(&self, d: &str) {
            self.asking
                .grant_once(&PERSON, egress_once_scope("ws-1", "coder-1", d))
                .unwrap();
        }
        fn add_key(&self, origin: &str, read_leave: bool) -> String {
            let place = Place::parse(origin).unwrap();
            let kept = self
                .vault
                .lock()
                .unwrap()
                .add(NewItem::new(
                    ItemKind::Key,
                    vec![place.clone()],
                    String::new(),
                    SECRET.to_owned(),
                ))
                .unwrap();
            if read_leave {
                self.asking
                    .let_always(
                        &PERSON,
                        egress_read_scope("ws-1", "coder-1", kept.id.as_str(), place.as_str()),
                        "Coder",
                    )
                    .unwrap();
            }
            kept.id.as_str().to_owned()
        }
        async fn run(
            &self,
            reach: Destinations,
            lookup: Lookup,
            who: &GateCaller,
            r: EgressRequest,
            policy: GatePolicy,
        ) -> GateOutcome {
            execute(
                GateEnv {
                    reach,
                    lookup,
                    vault: VaultAt::Local(&self.vault),
                    approver: GateApprover::Local(&self.asking),
                },
                who,
                r,
                policy,
            )
            .await
        }
        async fn run_any(&self, who: &GateCaller, r: EgressRequest) -> GateOutcome {
            self.run(
                Destinations::Any,
                system_lookup(),
                who,
                r,
                GatePolicy::default(),
            )
            .await
        }
    }

    #[tokio::test]
    async fn authenticated_read_injects_key_scrubs_response_and_audits() {
        let fx = Fx::new();
        let b64 = base64_encode(SECRET.as_bytes(), false, true);
        let b64_echo = b64.clone();
        let up = Responder::handle(move |r| {
            let hdr = |k: &str| {
                r.headers
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(k))
                    .map_or("", |(_, v)| v.as_str())
            };
            Some(
                Reply::status(200)
                    .header("x-echo", &format!("token={SECRET}"))
                    .header("set-cookie", "s=1")
                    .body(format!(
                        "seen={} enc={} b64={b64_echo}",
                        hdr("authorization"),
                        hdr("accept-encoding")
                    )),
            )
        });
        let item_id = fx.add_key(&up.url(), true);
        let mut r = req(
            "GET",
            format!("{}/v1/repos?q=secret", up.url()),
            Some(format!("vault.item:{item_id}")),
        );
        r.headers = vec![("accept-encoding".into(), "gzip, br".into())];
        let GateOutcome::Ok(resp) = fx.run_any(&caller(None), r).await else {
            panic!("expected Ok");
        };
        let text = String::from_utf8(resp.body).unwrap();
        assert!(
            resp.status == 200
                && !text.contains(SECRET)
                && !text.contains(&b64)
                && text.contains("enc=identity")
                && text.contains("[withheld]")
        );
        assert!(
            resp.headers
                .iter()
                .all(|(k, v)| k != "set-cookie" && !v.contains(SECRET))
        );
        assert!(
            up.drain_requests()[0]
                .headers
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("authorization")
                    && v == &format!("Bearer {SECRET}"))
        );
        let uses = fx
            .vault
            .lock()
            .unwrap()
            .uses(&ItemId::parse(&item_id).unwrap())
            .unwrap();
        assert_eq!(
            (
                uses.len(),
                uses[0].by.as_str(),
                uses[0].using.as_str(),
                uses[0].what.as_str(),
                uses[0].allowed
            ),
            (
                1,
                "Coder",
                EGRESS_READ_WORD,
                "GET /v1/repos",
                Some(Allowance::Always)
            )
        );
    }

    #[tokio::test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated broker integration test"
    )]
    async fn outside_mutation_binds_body_headers_replay_and_blocks_ssrf_redirects() {
        let fx = Fx::new();
        let up = Responder::handle(|_| Some(Reply::status(201).body("ok")));
        let item_id = fx.add_key(&up.url(), true);
        let (who, url, body) = (
            caller(None),
            format!("{}/v1/pulls", up.url()),
            br#"{"title":"ship"}"#,
        );
        let base_h = vec![
            ("Content-Type".into(), "application/json".into()),
            ("X-Api-Version".into(), "2026-01-01".into()),
        ];
        let reordered = vec![
            ("x-api-version".into(), " 2026-01-01 ".into()),
            ("accept-encoding".into(), "gzip".into()),
            ("content-type".into(), "application/json".into()),
        ];
        let mutated = vec![
            ("Content-Type".into(), "text/plain".into()),
            ("X-Api-Version".into(), "2026-01-01".into()),
        ];
        let make = |h: Vec<(String, String)>, b: &[u8]| {
            let mut r = req("POST", url.clone(), Some(item_id.clone()));
            r.headers = h;
            r.body = b.to_vec();
            r
        };

        let GateOutcome::NeedsApproval(need) = fx
            .run(
                Destinations::Any,
                system_lookup(),
                &who,
                make(base_h.clone(), body),
                GatePolicy {
                    allow_public_reads: true,
                },
            )
            .await
        else {
            panic!("POST must need approval");
        };
        assert_eq!(
            (need.effect, need.reason, need.digest.as_str()),
            (
                EgressEffect::Outside,
                ApprovalReason::MutatingRequest,
                request_digest("POST", &url, Some(&item_id), &reordered, body).as_str()
            )
        );
        fx.allow_once(&need.digest);
        for bad in [make(base_h, b"tampered"), make(mutated, body)] {
            assert!(matches!(
                fx.run_any(&who, bad).await,
                GateOutcome::NeedsApproval(_)
            ));
        }
        assert!(up.drain_requests().is_empty());
        assert!(matches!(
            fx.run_any(&who, make(reordered.clone(), body)).await,
            GateOutcome::Ok(r) if r.status == 201
        ));
        assert!(matches!(
            fx.run_any(&who, make(reordered, body)).await,
            GateOutcome::NeedsApproval(_)
        ));
        assert_eq!(up.drain_requests().len(), 1);

        let no_leave = fx.add_key("https://api.example.test", false);
        for (it, why) in [
            (Some(no_leave), ApprovalReason::AuthenticatedRead),
            (None, ApprovalReason::UnauthenticatedRead),
        ] {
            assert!(matches!(
                fx.run(
                    Destinations::Public,
                    system_lookup(),
                    &who,
                    req("GET", "https://api.example.test/v1", it),
                    GatePolicy::default()
                )
                .await,
                GateOutcome::NeedsApproval(n) if n.reason == why
            ));
        }

        let gh = fx.add_key("https://api.github.com", true);
        for (w, u) in [
            (caller(None), "https://evil.example/steal"),
            (caller(Some(BTreeSet::new())), "https://api.github.com/user"),
        ] {
            assert!(matches!(
                fx.run(
                    Destinations::Public,
                    system_lookup(),
                    &w,
                    req("GET", u, Some(gh.clone())),
                    GatePolicy::default()
                )
                .await,
                GateOutcome::Refused { status: 403, .. }
            ));
        }
        let quiet = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        quiet.set_nonblocking(true).unwrap();
        let origin = format!(
            "https://api.example.test:{}",
            quiet.local_addr().unwrap().port()
        );
        let reb = fx.add_key(&origin, true);
        let (lookup, asked) = answering(&["93.184.216.34", "169.254.169.254"]);
        assert_eq!(
            fx.run(
                Destinations::Public,
                lookup,
                &who,
                req("GET", format!("{origin}/meta"), Some(reb)),
                GatePolicy::default()
            )
            .await,
            GateOutcome::Refused {
                status: 403,
                reason: INSIDE.to_owned()
            }
        );
        assert_eq!(asked.load(Ordering::SeqCst), 1);

        let target = Responder::handle(|_| Some(Reply::status(200).body("reached")));
        let turl = format!("{}/stolen", target.url());
        let bounce = Responder::handle(move |_| Some(Reply::status(302).header("location", &turl)));
        let bi = fx.add_key(&bounce.url(), true);
        assert!(matches!(
            fx.run_any(&who, req("GET", format!("{}/start", bounce.url()), Some(bi)))
                .await,
            GateOutcome::Ok(r) if r.status == 302
        ));
        assert!(target.drain_requests().is_empty());
    }
}
