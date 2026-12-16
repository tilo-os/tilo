//! The grants a workspace admitted, as its governance records them.
use super::facades::{PeerGovernance, PeerGovernanceMut};
use super::{ROOT, SystemTime, err, workspace_map};
use automerge::transaction::Transactable as _;
use automerge::{ObjType, ReadDoc as _, Value};
use collab_types::signer::DeviceSigner;
use collab_types::workspace_grant::{WORKSPACE_GRANTS_KEY, WorkspaceGrant};

/// The grants `doc` records, ordered by id. An entry this build cannot read is
/// left out.
#[must_use]
pub fn workspace_grants_of(doc: &automerge::AutoCommit) -> Vec<WorkspaceGrant> {
    let Ok(Some((Value::Object(ObjType::Map), grants))) = doc.get(ROOT, WORKSPACE_GRANTS_KEY)
    else {
        return Vec::new();
    };
    doc.keys(&grants)
        .filter_map(|id| {
            let (Value::Scalar(value), _) = doc.get(&grants, id.as_str()).ok()?? else {
                return None;
            };
            let automerge::ScalarValue::Str(json) = value.as_ref() else {
                return None;
            };
            let grant: WorkspaceGrant = serde_json::from_str(json).ok()?;
            (grant.id == id).then_some(grant)
        })
        .collect()
}

/// How the workspace ended the grant of the key `device` speaks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantEnded {
    /// Its person revoked it.
    Revoked,
    /// The expiry its person gave it passed.
    Expired,
}

/// The grants `doc` records, by the entry each is kept under: what [`key_grant_in`] reads, once
/// per state of the governance ([`crate::cached_document::CachedDocument::key_grants`]). An entry
/// this build cannot read is no grant.
pub(crate) fn key_grants_of(
    doc: &automerge::AutoCommit,
) -> std::collections::BTreeMap<String, WorkspaceGrant> {
    let Ok(Some((Value::Object(ObjType::Map), grants))) = doc.get(ROOT, WORKSPACE_GRANTS_KEY)
    else {
        return std::collections::BTreeMap::new();
    };
    doc.keys(&grants)
        .filter_map(|id| {
            let Ok(Some((Value::Scalar(value), _))) = doc.get(&grants, id.as_str()) else {
                return None;
            };
            let automerge::ScalarValue::Str(json) = value.as_ref() else {
                return None;
            };
            let grant = tilo_failure::ignored!(
                "a grant entry that does not read back is no grant",
                serde_json::from_str::<WorkspaceGrant>(json).ok()
            )?;
            Some((id, grant))
        })
        .collect()
}

/// The grant `doc` records for the key `device` speaks for.
fn key_grant_in(
    doc: &crate::cached_document::CachedDocument,
    device: &[u8; 32],
) -> Option<WorkspaceGrant> {
    doc.key_grants()
        .get(&WorkspaceGrant::id_of(device))
        .cloned()
}

/// Whether `doc` lists the key `device` speaks for as revoked by its person.
#[must_use]
fn revoked_key_in(doc: &crate::cached_document::CachedDocument, device: &[u8; 32]) -> bool {
    key_grant_in(doc, device).is_some_and(|grant| grant.revoked_ms.is_some())
}

/// How the key `device`'s grant ended at `now_ms`, if it has: its person revoked it, or the
/// expiry they gave it passed. One rule for every place that reads whether a key's grant still
/// stands, so nothing that decides a key's authority sees an ended grant as a live one.
#[must_use]
pub(crate) fn ended_key_in(
    doc: &crate::cached_document::CachedDocument,
    device: &[u8; 32],
    now_ms: u64,
) -> Option<GrantEnded> {
    ended_grant(key_grant_in(doc, device).as_ref(), now_ms, None)
}

/// How `grant` ended at `now_ms`, if it has: revoked, or its expiry passed. Read as of a write's
/// own time (`ends_at_ms`), a revocation stamped after it has not ended it yet.
pub(crate) fn ended_grant(
    grant: Option<&WorkspaceGrant>,
    now_ms: u64,
    ends_at_ms: Option<u64>,
) -> Option<GrantEnded> {
    let grant = grant?;
    if grant
        .revoked_ms
        .is_some_and(|revoked| ends_at_ms.is_none_or(|at| revoked <= at))
    {
        return Some(GrantEnded::Revoked);
    }
    grant
        .expires_ms
        .is_some_and(|expiry| now_ms >= expiry)
        .then_some(GrantEnded::Expired)
}

/// The grant `doc` records for the key `device` speaks for, as it stood at `heads` (now, with
/// none): one entry read, never the workspace's every grant.
pub(crate) fn grant_at(
    doc: &automerge::AutoCommit,
    device: &[u8; 32],
    heads: Option<&[automerge::ChangeHash]>,
) -> Option<WorkspaceGrant> {
    let Some(automerge::ScalarValue::Str(json)) = crate::workspace::winner_at(
        doc,
        WORKSPACE_GRANTS_KEY,
        &WorkspaceGrant::id_of(device),
        heads,
    ) else {
        return None;
    };
    tilo_failure::ignored!(
        "a grant entry that does not read back is no grant",
        serde_json::from_str::<WorkspaceGrant>(&json).ok()
    )
}

impl PeerGovernance<'_> {
    /// Whether the workspace lists the key `device` speaks for as revoked: such a key is no
    /// member here, whatever its certificate says, and every read, write and action it would make
    /// is refused, as its person's revocation of it says.
    #[must_use]
    pub fn revoked_key(self, device: &[u8; 32]) -> bool {
        self.peer
            .core
            .workspace_doc
            .as_ref()
            .is_some_and(|doc| revoked_key_in(doc, device))
    }

    /// The grants the workspace admitted, as its governance records them.
    #[must_use]
    pub fn workspace_grants(self) -> Vec<WorkspaceGrant> {
        self.peer
            .core
            .workspace_doc
            .as_deref()
            .map_or_else(Vec::new, workspace_grants_of)
    }
}

impl PeerGovernanceMut<'_> {
    /// Record `grant` among the workspace's grants, authored by the host
    /// `key`; recording it as it is recorded changes nothing. Returns whether
    /// it changed the workspace.
    ///
    /// # Errors
    /// The grant cannot be encoded, or the workspace's governance cannot be
    /// written.
    pub fn author_workspace_grant(
        self,
        grant: &WorkspaceGrant,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let held = self
            .peer
            .governance()
            .workspace_grants()
            .into_iter()
            .find(|held| held.id == grant.id);
        if held.as_ref() == Some(grant) {
            return Ok(false);
        }
        let json = serde_json::to_string(grant).map_err(|error| error.to_string())?;
        let id = grant.id.clone();
        self.write(key, now, |doc| {
            let grants = workspace_map(doc, WORKSPACE_GRANTS_KEY)?;
            doc.put(&grants, id.as_str(), json.as_str()).map_err(err)
        })
    }

    /// Record the grant `own`, a key its person made for an agent or a program, is admitted
    /// under, written by that key itself (`key`) beside its own row: named `name`, what it
    /// joined as, where its join says one; else as the workspace lists it already, else as its
    /// certificate is labelled. A revocation the workspace records of it stands. A certificate
    /// that is no key's grant records nothing. Whether it changed the workspace.
    ///
    /// # Errors
    /// The grant cannot be encoded, or the workspace's governance cannot be
    /// written.
    pub fn author_own_grant(
        self,
        own: &tilo_user_identity::DeviceCert,
        name: Option<&str>,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let Some(scope) = &own.capabilities.agent else {
            return Ok(false);
        };
        let id = WorkspaceGrant::id_of(&own.device_public_key);
        let held = self
            .peer
            .governance()
            .workspace_grants()
            .into_iter()
            .find(|held| held.id == id);
        let named = name.map(str::trim).filter(|name| !name.is_empty());
        let grant = WorkspaceGrant {
            id,
            person: hex::encode(own.user_public_key),
            device: hex::encode(own.device_public_key),
            name: match (named, &held) {
                (Some(named), _) => named.to_owned(),
                (None, Some(held)) => held.name.clone(),
                (None, None) => own.device_label.clone(),
            },
            scope: scope.workspace_name(),
            expires_ms: own.expires_at_ns.map(|expiry| expiry / 1_000_000),
            // A key that another grant minted names it, so the key that made it
            // lists it wherever the workspace is held.
            parent: own
                .issuer
                .as_deref()
                .map(|issuer| WorkspaceGrant::id_of(&issuer.device_public_key)),
            created_ms: own.issued_at_ns / 1_000_000,
            revoked_ms: held.as_ref().and_then(|held| held.revoked_ms),
        };
        self.author_workspace_grant(&grant, key, now)
    }

    /// Mark the grant `id` revoked at `revoked_ms`, authored by the host
    /// `key`. Returns whether it changed the workspace.
    ///
    /// # Errors
    /// The workspace's governance cannot be written.
    pub fn author_workspace_grant_revoked(
        self,
        id: &str,
        revoked_ms: u64,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let Some(mut grant) = self
            .peer
            .governance()
            .workspace_grants()
            .into_iter()
            .find(|held| held.id == id)
        else {
            return Ok(false);
        };
        if grant.revoked_ms.is_some() {
            return Ok(false);
        }
        grant.revoked_ms = Some(revoked_ms);
        self.author_workspace_grant(&grant, key, now)
    }
}

#[cfg(test)]
mod tests {
    use super::WorkspaceGrant;
    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn grant(device: [u8; 32]) -> WorkspaceGrant {
        WorkspaceGrant {
            id: format!("grant-{}", hex::encode(&device[..6])),
            person: hex::encode([1; 32]),
            device: hex::encode(device),
            name: "Visa backend".into(),
            scope: None,
            expires_ms: None,
            parent: None,
            created_ms: 1,
            revoked_ms: None,
        }
    }

    /// The host that admitted a key records its grant, every member's copy
    /// reads it, and its person's revocation is recorded once.
    #[test]
    #[expect(
        clippy::panic_in_result_fn,
        reason = "the regression returns setup errors and asserts actual production outcomes"
    )]
    fn a_host_records_the_grant_it_admitted_and_its_revocation() -> TestResult {
        let (mut peer, owner_copy, _, _, now) = crate::admission_tests::seeded();
        assert!(peer.governance().workspace_grants().is_empty());
        let admitted = grant([7; 32]);
        assert!(
            peer.governance_mut()
                .author_workspace_grant(&admitted, &owner_copy, now)?
        );
        assert_eq!(peer.governance().workspace_grants(), vec![admitted.clone()]);
        assert!(
            !peer
                .governance_mut()
                .author_workspace_grant(&admitted, &owner_copy, now)?,
            "recording it as it is recorded changes nothing"
        );
        assert!(peer.governance_mut().author_workspace_grant_revoked(
            &admitted.id,
            42,
            &owner_copy,
            now
        )?);
        let revoked = peer.governance().workspace_grants();
        assert_eq!(revoked[0].revoked_ms, Some(42));
        assert!(
            !peer.governance_mut().author_workspace_grant_revoked(
                &admitted.id,
                43,
                &owner_copy,
                now
            )?,
            "a revoked grant stays revoked at the first time it was"
        );
        assert_eq!(
            peer.governance().workspace_grants().len(),
            1,
            "the workspace's copy holds the grant"
        );
        Ok(())
    }

    /// A key its person approved acts as their agent in the workspace on
    /// every device holding it, whoever signs what it changes: the server's
    /// device here. Revoking its grant ends that with the next change.
    #[test]
    #[expect(
        clippy::panic_in_result_fn,
        reason = "the regression returns setup errors and asserts actual production outcomes"
    )]
    fn an_approved_key_acts_as_its_persons_agent_until_its_grant_is_revoked() -> TestResult {
        use ed25519_dalek::SigningKey;
        use tilo_action_policy::{Answer, Context, TreePath};
        use tilo_action_types::ActionKind;
        use tilo_member_types::Acting;
        use tilo_user_identity::{AgentScope, DeviceCapabilities, DeviceCert, sign_device_cert};
        let (mut peer, owner_copy, _, server, now) = crate::admission_tests::seeded();
        let root = SigningKey::from_bytes(&[1; 32]);
        let key = SigningKey::from_bytes(&[9; 32]).verifying_key().to_bytes();
        let mut cert = DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key,
            device_label: "Visa backend".into(),
            capabilities: DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
            issued_at_ns: 1_000_000_000_000,
            // A day, as an agent's grant lasts at most a bounded while.
            expires_at_ns: Some(87_400_000_000_000),
            signature: [0; 64],
            issuer: None,
        };
        sign_device_cert(&mut cert, &root)?;
        peer.governance_mut()
            .admit_member_device(&cert, &SigningKey::from_bytes(&[9; 32]), now)?;
        let person = hex::encode(root.verifying_key().to_bytes());
        let agent = tilo_member_types::key_agent_id(&key);
        // The key's call, carried out and signed by another device of the
        // workspace's: the change names the key's agent, for its person.
        let invoker = Acting::handed_agent(agent, person);
        let node = TreePath::workspace(peer.workspace_id()).app("test.app");
        let decided = |peer: &crate::StatePeer| {
            peer.permissions(server.device_public_key, now)
                .map(|signer| {
                    signer.invoked_by(&invoker).map(|access| {
                        access.answer(&node, ActionKind::Undoable, &Context::at_secs(2000))
                    })
                })
                .map_err(|error| error.to_string())
        };
        assert_eq!(
            decided(&peer)?,
            Some(Answer::Allow),
            "the approved key writes"
        );
        let mut listed = grant(key);
        listed.id = WorkspaceGrant::id_of(&key);
        peer.governance_mut()
            .author_workspace_grant(&listed, &owner_copy, now)?;
        assert_eq!(
            decided(&peer)?,
            Some(Answer::Allow),
            "listing it changes nothing"
        );
        peer.governance_mut()
            .author_workspace_grant_revoked(&listed.id, 42, &owner_copy, now)?;
        assert_ne!(
            decided(&peer)?,
            Some(Answer::Allow),
            "its revoked grant ends it"
        );
        Ok(())
    }
}
