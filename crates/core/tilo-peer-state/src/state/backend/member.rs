//! One current-member algorithm over actual admitted workspace data.
use super::{PeerCore, Role, SystemTime};
use crate::state::DelegateInactive;
use crate::state::MembershipError;
use tilo_action_policy::ActingPolicy as _;
use tilo_member_types::MemberId;

/// The role `person` acts with in `workspace` under `policy` on their device `device`: none for a
/// stranger or a blocked member. In a person's own workspace no one else acts but through a device
/// their root's word has keep it for them, while that word stands: taken back, the device enters,
/// syncs, reads keys and signs no more.
pub(in crate::state) fn role_in(
    policy: &tilo_action_policy::WorkspacePolicy,
    workspace: &str,
    (person, device): (&str, &[u8; 32]),
) -> Option<Role> {
    if policy.owner.as_deref() == Some(person) {
        return Some(Role::Owner);
    }
    let role = policy.members.get(person)?.role();
    let own = (policy.owner())
        .is_some_and(|owner| tilo_action_policy::roles::is_workspace_of_person(workspace, owner));
    if own && !policy.kept_for_owner(device) {
        return None;
    }
    let node = tilo_action_policy::TreePath::workspace(workspace);
    let blocked = policy.grants.iter().any(|grant| {
        grant.grantee.person_id() == Some(person)
            && grant.node == node
            && grant.answer == tilo_action_policy::Answer::Deny
            && grant.kinds == tilo_action_types::KindSet::ALL
    });
    (!blocked).then_some(role)
}
fn key_text(key: &[u8; 32]) -> String {
    hex::encode(key)
}
/// What its person having removed a device means to the question asked of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Removal {
    /// The device is asked about now: removed, it holds no role.
    Refuses,
    /// A write of the device's history is asked about, one the cut of its
    /// removal keeps ([`crate::removals`]): it is decided as its person's,
    /// as it was when the workspace took it.
    IsHistory,
}
/// A current member's role, and the bound on it when its device is a
/// delegate.
/// What a device's key stands as in a workspace apart from its role there: the person it acts
/// as, and the agent it acts as when its identity row names a delegation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SignerStanding {
    /// The root key of the person the device acts as.
    pub person: [u8; 32],
    /// The agent it acts as, and the grants its delegation hands it.
    pub agent: Option<crate::state::ActingAs>,
}

/// What the device `identity` names stands as in `workspace` at `now_ns`, as that row and the
/// workspace's `grant` for its key say: its person, and the agent it acts as. A key whose grant
/// its person ended, a device the person revoked, or an ended delegation stands as no one here,
/// and every reader of its authority reads that end the same.
///
/// The one standing function every reader shares: [`current`] on the command path, history replay
/// and the admission gates, each reading a change's signer here, never the device that carried
/// it. Admission passes the row and grant as the change's own past held them, so an end counts
/// against the writes made after it and no other. Replay reads a write at its own time
/// (`ends_at`): an end stamped after it does not take it back. Signatures — the key's, its
/// revocations' — are checked here, and the change that carries a write once where it is admitted
/// ([`crate::workspace::signature`]).
///
/// # Errors
/// Why the device stands as no one here, as [`MembershipError`] says.
pub(crate) fn signer_access(
    identity: &crate::state::DeviceRow,
    workspace: &str,
    (now_ns, ends_at): (u64, Option<u64>),
    grant: Option<&collab_types::workspace_grant::WorkspaceGrant>,
) -> Result<SignerStanding, MembershipError> {
    standing(
        Some(identity),
        &identity.device_cert,
        workspace,
        (now_ns, ends_at, true),
        grant,
        Removal::Refuses,
    )
}

/// [`signer_access`] with the certificate and row as a reader holds them, and what its person
/// removing the device means to the question ([`Removal`]).
fn standing(
    identity: Option<&crate::state::DeviceRow>,
    cert: &tilo_user_identity::DeviceCert,
    workspace: &str,
    (now_ns, ends_at, valid): (u64, Option<u64>, bool),
    grant: Option<&collab_types::workspace_grant::WorkspaceGrant>,
    removal: Removal,
) -> Result<SignerStanding, MembershipError> {
    let source = &cert.device_public_key;
    if identity.is_some_and(|identity| identity.device_cert.device_public_key != *source) {
        return Err(MembershipError::CertificateMismatch);
    }
    // The workspace's word is a certificate a root signed for this very device, valid at the time
    // the write is judged as the one it carries would have to be. One check reads both the
    // signature and the time; a reader that checked the signature itself and asks the validity
    // of the certificate the device carries does not ask again (`valid` false).
    if valid {
        tilo_user_identity::verify_device_cert_at(cert, now_ns)
            .map_err(MembershipError::Certificate)?;
    }
    // A grant the workspace ended ends the key it names at once, whatever its certificate still
    // says: its person revoked it, or its expiry passed. The key is nobody's agent here, so the
    // delegate its certificate would make it is no one's either, and every reader of its
    // authority reads the same end. Replay reads a write at its own time (`ends_at`): an end
    // stamped after it does not take it back.
    if removal == Removal::Refuses
        && let Some(ended) = super::super::workspace_grants::ended_grant(
            grant,
            now_ns / 1_000_000,
            ends_at.map(|at| at / 1_000_000),
        )
    {
        return Err(match ended {
            super::super::workspace_grants::GrantEnded::Revoked => MembershipError::Revoked,
            super::super::workspace_grants::GrantEnded::Expired => {
                MembershipError::Delegate(DelegateInactive::Delegation)
            }
        });
    }
    if let Some(identity) = identity {
        if identity.removed && removal == Removal::Refuses && ends_at.is_none() {
            return Err(MembershipError::Absent);
        }
        let mut revoked = false;
        for entry in &identity.revocations {
            if entry.user_public_key != cert.user_public_key {
                return Err(MembershipError::RevocationRoot);
            }
            // Every entry is its root's, checked once however often a standing reads it, and it
            // says when the device it names stopped: a write replay reads at its own time is
            // judged as it stood then.
            let digest = tilo_user_identity::revocation::revocation_signing_digest(entry)
                .map_err(MembershipError::Revocation)?;
            tilo_user_identity::verify_remembered(
                &entry.user_public_key,
                &digest,
                &entry.signature,
                false,
            )
            .map_err(|_| {
                MembershipError::Revocation(tilo_user_identity::RevocationError::BadSignature)
            })?;
            revoked |= ends_at.is_none_or(|at| entry.revoked_at_ns <= at)
                && &entry.revoked_device_public_key == source;
        }
        if revoked && removal == Removal::Refuses {
            return Err(MembershipError::Revoked);
        }
        identity
            .delegate_acting(workspace, now_ns)
            .map_err(MembershipError::Delegate)?;
    }
    let person = hex::encode(cert.user_public_key);
    // A delegate acts with its person's authority bounded by its own: an
    // agent by the agent preset. It does not govern the workspace, and never
    // rises above an Editor.
    let agent = match identity.and_then(|identity| identity.delegate.as_ref()) {
        // A key its person's root certified as one of their agents is that agent, by the id the
        // certificate names, whichever device holds the key: one agent on every device, acting
        // with its grants here and never as its person. A grant that names no agent — one for a
        // workspace alone — is the agent its key is
        // ([`tilo_member_types::key_agent_id`]), the id `approved_keys` gives that key's grant
        // and the one its caller acts as
        // ([`tilo_workspace_join::key_caller::caller_of_key`]). A server key is not an agent but its person
        // there ([`tilo_user_identity::DeviceCapabilities::own_key_grant`]).
        None => match cert.capabilities.agent.as_ref() {
            Some(scope) if !cert.capabilities.server_key => {
                if !scope.reaches(workspace) {
                    return Err(MembershipError::Delegate(DelegateInactive::OtherWorkspace));
                }
                let agent = match scope {
                    tilo_user_identity::AgentScope::Agent(grant) => grant.agent.clone(),
                    _ => collab_types::workspace_grant::key_agent_id(source),
                };
                Some(crate::state::ActingAs {
                    actor: tilo_member_types::Actor::Member(MemberId::agent(
                        agent.clone(),
                        person.as_str(),
                    )),
                    grants: tilo_member_types::Acting::handed_agent(&agent, person.as_str())
                        .handed_preset(workspace),
                })
            }
            _ => None,
        },
        Some(row) => {
            // An active delegation names an agent: a retired bot's never verifies.
            let agent_id = row
                .delegation
                .delegate
                .agent_id()
                .ok_or(MembershipError::Delegate(DelegateInactive::Delegation))?;
            Some(crate::state::ActingAs {
                actor: tilo_member_types::Actor::Member(MemberId::agent(
                    agent_id.to_owned(),
                    person.as_str(),
                )),
                // Its person handed it the delegation its root-signed
                // certificate names.
                grants: tilo_member_types::Acting::handed_agent(agent_id, person.as_str())
                    .handed_preset(workspace),
            })
        }
    };
    Ok(SignerStanding {
        person: cert.user_public_key,
        agent,
    })
}

fn current(
    peer: &PeerCore,
    source: &[u8; 32],
    now: SystemTime,
    removal: Removal,
) -> Result<(Role, Option<crate::state::ActingAs>), MembershipError> {
    // What the device carries now, for the validity every reader asks of it.
    let held = match removal {
        Removal::Refuses => peer.certificate_typed(source, now),
        Removal::IsHistory => peer.certificate_held(source, now),
    };
    let workspace = peer
        .workspace_doc
        .as_ref()
        .ok_or(MembershipError::RulesMissing)?;
    let policy = workspace.workspace_policy(&peer.workspace);
    let key = key_text(source);
    // Decoded once per document state, not on every lookup. The workspace's own row for the
    // device is whom it is here; a device it names among those keeping the workspace (its
    // server) is known by that signed address. The certificate a link brought is the device's
    // current one, which can name another person once its person certified it again for one.
    let identity = workspace
        .identities()
        .get(key.as_str())
        .map(|identity| {
            identity
                .as_ref()
                .map_err(|error| MembershipError::MalformedIdentity(error.clone()))
        })
        .transpose()?;
    let keeping = if identity.is_none() {
        super::super::keeping_devices_of(workspace)
            .into_iter()
            .find(|hint| hint.host.device_public_key == *source)
            .map(|hint| hint.host)
    } else {
        None
    };
    let cert = match (identity, &keeping) {
        (Some(row), _) => &row.device_cert,
        (None, Some(host)) => host,
        (None, None) => return Err(MembershipError::Absent),
    };
    // The workspace's word is a certificate a root signed for this very device: a row naming
    // the device by one that does not verify names no one.
    if cert.device_public_key != *source || tilo_user_identity::verify_device_cert(cert).is_err() {
        return Err(MembershipError::CertificateMismatch);
    }
    // A device certified again carries a certificate issued after the writes it made under the
    // one the workspace knows it by, and a write is judged at when it was made: the certificate
    // the workspace holds for the device answers for it then, valid at `now` as the one it carries
    // would have to be.
    if let Err(error) = held {
        let known_then = matches!(error, super::CertificateLookupError::Validity(_))
            && tilo_user_identity::verify_device_cert_at(cert, crate::state::now_ns(now)).is_ok()
            && cert.capabilities.reaches_workspace(&peer.workspace)
            && cert.capabilities.records.is_none()
            && !peer.revocations.refuses(cert);
        if !known_then {
            return Err(error.into());
        }
    }
    // The grants are the document's, read once per state of it; the certificate's validity is the
    // one the device carries, read above.
    let grants = workspace.key_grants();
    let standing = standing(
        identity,
        cert,
        &peer.workspace,
        (crate::state::now_ns(now), None, false),
        grants.get(&collab_types::workspace_grant::WorkspaceGrant::id_of(
            source,
        )),
        removal,
    )?;
    let person = key_text(&standing.person);
    let role = role_in(policy, &peer.workspace, (person.as_str(), source))
        .ok_or(MembershipError::NoMembership)?;
    let role = if standing.agent.is_some() {
        tilo_action_policy::roles::agent_policy::role(role)
    } else {
        role
    };
    Ok((role, standing.agent))
}
/// Whether `cert`'s device is held to the foreign-device bound: a device
/// that is not the person's own, unless the replica was made on it or joined
/// through it (`origin`).
pub(in crate::state) fn foreign(cert: &tilo_user_identity::DeviceCert, origin: &[u8; 32]) -> bool {
    cert.capabilities.foreign && cert.device_public_key != *origin
}
/// The role `source`'s device acts with now, and the bound on it when it is
/// a delegate.
pub(in crate::state) fn role(
    peer: &PeerCore,
    source: &[u8; 32],
    now: SystemTime,
) -> Result<(Role, Option<crate::state::ActingAs>), MembershipError> {
    current(peer, source, now, Removal::Refuses)
}
/// [`role`] for a write of `source`'s history: the role its person holds,
/// whether or not they removed the device since. Asked only of a write the
/// cut of the removal keeps; it never says what the device may do now.
pub(in crate::state) fn role_in_history(
    peer: &PeerCore,
    source: &[u8; 32],
    now: SystemTime,
) -> Result<(Role, Option<crate::state::ActingAs>), MembershipError> {
    current(peer, source, now, Removal::IsHistory)
}
#[cfg(test)]
mod tests;
