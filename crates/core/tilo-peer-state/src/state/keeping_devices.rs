//! The devices holding a workspace, written by the workspace's governance and
//! read by every member.
//!
//! Each is named by its own signed address, so a member reaches the workspace
//! wherever it is held. The address says how the device holds it
//! ([`CopyRole`]): with its keys, reading it and taking its work, or as a
//! store of its ciphertext alone. Who gets the workspace's keys is read from
//! these entries and its membership alike on every device
//! ([`PeerGovernance::key_holders`]).
use super::copies::CopyRole;
use super::facades::{PeerGovernance, PeerGovernanceMut};
use super::{ROOT, SystemTime, err, workspace_map};
use crate::{cached_document::CachedDocument, join::TransportHint};
use automerge::transaction::Transactable as _;
use automerge::{ObjType, ReadDoc as _, Value};
use collab_types::signer::DeviceSigner;
use tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1;

/// Key of the workspace's hosts in its governance: a map from each
/// host's device key (hex) to its signed address (JSON).
pub const WORKSPACE_KEEPING_DEVICES_KEY: &str = "keeping_devices_v1";

/// Suffix of the key under which a host keeps its own word of where it answers now, beside the
/// entry the workspace's administrators named it by ([`moved_key`]).
const MOVED: &str = "/moved";

/// The key of `device`'s own word of where it answers now, said of `entry`, the one the workspace
/// names it by: an administrator who names it anew meanwhile, at any address, is not undone by it.
fn moved_key(device: &[u8; 32], entry: &TransportHint) -> String {
    let entry = blake3::hash(serde_json::to_string(entry).unwrap_or_default().as_bytes());
    format!("{}{MOVED}/{}", hex::encode(device), entry.to_hex())
}

/// Take every word `device` said of where it answers out of `hosts`.
fn unsay_moves(
    doc: &mut automerge::AutoCommit,
    hosts: &automerge::ObjId,
    device: &[u8; 32],
) -> Result<(), String> {
    let said = format!("{}{MOVED}", hex::encode(device));
    let words: Vec<String> = doc
        .keys(hosts)
        .filter(|key| key.starts_with(&said))
        .collect();
    words
        .iter()
        .try_for_each(|word| doc.delete(hosts, word.as_str()).map_err(err))
}

/// The hosts `doc` names, ordered by device key, each at the address it reads ([`named_hosts`]).
#[must_use]
pub fn keeping_devices_of(doc: &automerge::AutoCommit) -> Vec<TransportHint> {
    named_hosts(doc)
        .into_iter()
        .map(|host| host.word.map_or(host.entry.0, |word| word.0))
        .collect()
}

/// A host's signed address, and what it says when this build reads it.
type Signed = (
    TransportHint,
    Option<tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1>,
);

/// A host as the workspace names it: the entry it was named by, and its own word of where it
/// answers now when that word stands.
struct NamedHost {
    entry: Signed,
    word: Option<Signed>,
}

/// The hosts `doc` names, ordered by device key. An entry this build cannot read, or one its host
/// did not sign, is left out: whoever wrote the list, only a host's own signature names where it
/// answers. A host's own word of where it answers now ([`moved_key`]) stands in for its entry
/// while the entry stands and the word, signed by the same device, says no more than it
/// ([`says_no_more`]): an administrator who takes the host out or names it anew while it moves
/// is not undone by the move.
fn named_hosts(doc: &automerge::AutoCommit) -> Vec<NamedHost> {
    let Ok(Some((Value::Object(ObjType::Map), hosts))) =
        doc.get(ROOT, WORKSPACE_KEEPING_DEVICES_KEY)
    else {
        return Vec::new();
    };
    let signed = |key: &str, device: &[u8; 32]| -> Option<Signed> {
        let (Value::Scalar(value), _) = doc.get(&hosts, key).ok()?? else {
            return None;
        };
        let automerge::ScalarValue::Str(json) = value.as_ref() else {
            return None;
        };
        let hint: TransportHint = serde_json::from_str(json).ok()?;
        if hint.host.device_public_key != *device
            || tilo_workspace_join::verify_transport_hint(&hint).is_err()
        {
            return None;
        }
        // Read as its certificate stood when it was issued: every device reads the same.
        let said =
            tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::from_transport_hint_at(
                &hint,
                hint.host.issued_at_ns,
            )
            .ok();
        Some((hint, said))
    };
    doc.keys(&hosts)
        .filter_map(|key| {
            let mut device = [0; 32];
            hex::decode_to_slice(&key, &mut device).ok()?;
            let entry = signed(&key, &device)?;
            let word = signed(&moved_key(&device, &entry.0), &device).filter(|word| {
                entry
                    .1
                    .as_ref()
                    .zip(word.1.as_ref())
                    .is_some_and(|(entry, word)| says_no_more(entry, word))
            });
            Some(NamedHost { entry, word })
        })
        .collect()
}

/// Whether the change from `at` to `after` only signs anew the address the device `author` keeps
/// for itself: the workspace's hosts and how many copies they keep read the same but for that
/// device's own word of where it answers now ([`moved_key`]), which stands. It may name where it
/// answers now, and run none of the workspace's work, or none of its members', where it ran it;
/// its role and everything else it says of itself stay as an administrator named them. What a
/// host may write whatever its person's role: an administrator naming a host is the workspace's
/// trust in it, and it only says where it moved or takes back some of what it offered.
///
/// It is judged where it was written, as every receiver judges it whatever else it holds: what an
/// administrator wrote meanwhile prevails as the hosts are read ([`named_hosts`]). Its certificate
/// is judged at `at_ns`, the time of the write, and the addresses must be ones a member's device
/// may be sent to ([`reachable_entry`]).
pub(crate) fn resigns_own_entry(
    (at, after): (&automerge::AutoCommit, &automerge::AutoCommit),
    author: &[u8; 32],
    at_ns: u64,
) -> bool {
    let copies = |doc: &automerge::AutoCommit| {
        doc.get(ROOT, super::COPY_POLICY_KEY)
            .ok()
            .flatten()
            .map(|(value, _)| format!("{value:?}"))
    };
    if copies(at) != copies(after) {
        return false;
    }
    let entries =
        |doc: &automerge::AutoCommit| -> Option<std::collections::BTreeMap<String, String>> {
            match doc.get(ROOT, WORKSPACE_KEEPING_DEVICES_KEY).ok()? {
                Some((Value::Object(ObjType::Map), hosts)) => Some(
                    doc.keys(&hosts)
                        .map(|device| {
                            let value = doc.get(&hosts, device.as_str()).ok().flatten();
                            (device, format!("{:?}", value.map(|(value, _)| value)))
                        })
                        .collect(),
                ),
                _ => None,
            }
        };
    let host = |doc: &automerge::AutoCommit| {
        named_hosts(doc)
            .into_iter()
            .find(|host| host.entry.0.host.device_public_key == *author)
    };
    let (Some(before), Some(mut named), Some(mut written)) =
        (host(at), entries(at), entries(after))
    else {
        return false;
    };
    let own = moved_key(author, &before.entry.0);
    named.remove(&own);
    if written.remove(&own).is_none() || named != written {
        return false;
    }
    let Some((word, Some(said))) = host(after).and_then(|host| host.word) else {
        return false;
    };
    tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::from_transport_hint_at(
        &word, at_ns,
    )
    .is_ok()
        && !crate::workspace::saved_shortcut::workspace_revocations(at)
            .is_revoked(&word.host.user_public_key, author)
        && before
            .entry
            .1
            .is_some_and(|entry| says_no_more(&entry, &said) && reachable_entry(&entry, &said))
}

/// Whether `written` is `named` but for where it answers, running no work `named` did not.
fn says_no_more(
    named: &tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1,
    written: &tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1,
) -> bool {
    let mut kept = written.clone();
    kept.runs_work = named.runs_work;
    kept.takes_members_work = named.takes_members_work;
    kept.endpoint_addr
        .addrs
        .clone_from(&named.endpoint_addr.addrs);
    kept.packet_relay_url.clone_from(&named.packet_relay_url);
    kept == *named
        && (named.runs_work || !written.runs_work)
        && (named.takes_members_work || !written.takes_members_work)
}

/// Whether every member's device may be sent where `entry` says its host answers, `named` saying
/// where an administrator named it: there still, or at addresses its own device would sign
/// ([`tilo_delivery_protocol::workspace_join::reachable`]), none unspecified, and its relay among
/// them over https, or none. A dial proves the host's key in its QUIC handshake before anything
/// is sent; a relay is spoken to before that, so it must prove its name.
fn reachable_entry(named: &WorkspaceDeviceHintV1, entry: &WorkspaceDeviceHintV1) -> bool {
    if (&entry.endpoint_addr, &entry.packet_relay_url)
        == (&named.endpoint_addr, &named.packet_relay_url)
    {
        return true;
    }
    let addr = &entry.endpoint_addr;
    let relays: Vec<String> = addr.relay_urls().map(ToString::to_string).collect();
    let relay = &entry.packet_relay_url;
    tilo_delivery_protocol::workspace_join::reachable(addr) == *addr
        && addr.ip_addrs().all(|socket| !socket.ip().is_unspecified())
        && relays.iter().all(|url| url.starts_with("https://"))
        && (relays.contains(relay) || (relays.is_empty() && relay == "iroh:direct"))
}

/// How the holder whose signed address is `hint` holds the workspace, as the
/// address says: with its keys, or as a store of its ciphertext. An address
/// that does not say is read as a store's: nobody is given keys it did not
/// sign for.
#[must_use]
pub fn holder_role(hint: &TransportHint) -> CopyRole {
    let holds_keys = tilo_failure::ignored!(
        "an address another build signed is not one this one reads: it holds no keys",
        tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::from_transport_hint(hint)
            .ok()
    )
    .is_some_and(|address| address.holds_keys);
    if holds_keys {
        CopyRole::KeyHolder
    } else {
        CopyRole::Store
    }
}

impl PeerGovernance<'_> {
    /// Whether the workspace may give `person` (their user key) a place or a grant: a person's own
    /// takes no one else ([`crate::workspace::membership::takes_person`]).
    #[must_use]
    pub fn takes_person(self, person: &[u8; 32]) -> bool {
        let workspace = &self.peer.core.workspace;
        self.peer.core.workspace_doc.as_ref().is_some_and(|doc| {
            let policy = doc.workspace_policy(workspace);
            crate::workspace::membership::takes_person(policy, workspace, &hex::encode(person), doc)
        })
    }

    /// Whether the governance names `host` among the workspace's holders ([`Self::keeping_roles`]).
    #[must_use]
    pub fn names_host(self, host: &tilo_user_identity::DeviceCert) -> bool {
        self.keeping_roles()
            .iter()
            .any(|(hint, _)| hint.host == *host)
    }

    /// How the governance names `device` holding the workspace, if it names
    /// it among the workspace's holders.
    #[must_use]
    pub fn holder_role(self, device: &[u8; 32]) -> Option<CopyRole> {
        self.keeping_roles()
            .iter()
            .find(|(hint, _)| &hint.host.device_public_key == device)
            .map(|(_, role)| *role)
    }

    /// The holder whose copy makes the workspace's compacted base, the same
    /// on every device: of the holders with the keys that are the owner's or
    /// an administrator's ([`StatePeer::administers_history`]), the device the
    /// workspace was founded on while it is one, else the first by device
    /// key. `None` while it names no such holder. A newer base is taken only
    /// from those people's devices, and only one device may make each, so
    /// when the one making it stops holding the workspace the next one takes
    /// over.
    #[must_use]
    pub fn base_maker(self) -> Option<[u8; 32]> {
        let makers: Vec<[u8; 32]> = self
            .keeping_roles()
            .iter()
            .filter(|(hint, role)| {
                self.peer.administers_history(&hint.host.user_public_key)
                    && *role == CopyRole::KeyHolder
            })
            .map(|(hint, _)| hint.host.device_public_key)
            .collect();
        self.founder()
            .filter(|founder| makers.contains(founder))
            .or_else(|| makers.into_iter().min())
    }

    /// Whether the workspace's hosts name `device` at all, whether or not it may keep the
    /// workspace now ([`Self::keeping_devices`] lists only those that may): a host taken out of
    /// it is named no more.
    #[must_use]
    pub fn lists_host(self, device: &[u8; 32]) -> bool {
        (self.peer.core.workspace_doc.as_ref()).is_some_and(|doc| {
            (doc.keeping_devices().iter()).any(|(hint, _)| hint.host.device_public_key == *device)
        })
    }

    /// The holders of the workspace, as its governance names them.
    #[must_use]
    pub fn keeping_devices(self) -> Vec<TransportHint> {
        let roles = self.keeping_roles();
        roles.iter().map(|(hint, _)| hint.clone()).collect()
    }

    /// The holders of the workspace, each with how it holds it ([`holder_role`]): only those it
    /// may name ([`crate::workspace::membership::takes_host`]), so a host an older build took in
    /// against that is dialled for nothing and sealed no keys.
    pub(crate) fn keeping_roles(self) -> std::sync::Arc<Vec<(TransportHint, CopyRole)>> {
        let (Some(doc), workspace) = (&self.peer.core.workspace_doc, &self.peer.core.workspace)
        else {
            return std::sync::Arc::default();
        };
        let (all, policy) = (doc.keeping_devices(), doc.workspace_policy(workspace));
        let takes = |hint: &TransportHint| {
            crate::workspace::membership::takes_host(policy, workspace, hint)
        };
        if all.iter().all(|(hint, _)| takes(hint)) {
            return all;
        }
        std::sync::Arc::new(
            all.iter()
                .filter(|(hint, _)| takes(hint))
                .cloned()
                .collect(),
        )
    }
}

impl PeerGovernanceMut<'_> {
    /// Name `hint`'s host among the workspace's hosts at that address, authored
    /// by `key`; it replaces the host's earlier address. Naming it as it is
    /// named changes nothing, and an address its host did not sign is
    /// refused. Returns whether it changed the workspace.
    pub fn author_keeping_device(
        self,
        hint: &TransportHint,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        tilo_workspace_join::verify_transport_hint(hint)?;
        if self.peer.governance().keeping_devices().contains(hint) {
            return Ok(false);
        }
        // One an older build names anyway is read as no host ([`PeerGovernance::keeping_roles`]).
        let policy = self.peer.governance().member_policy()?;
        if !crate::workspace::membership::takes_host(&policy, &self.peer.core.workspace, hint) {
            return Err("a person's own workspace is kept by their own devices alone".into());
        }
        let json = serde_json::to_string(hint).map_err(|error| error.to_string())?;
        let device = &hint.host.device_public_key;
        self.write(key, now, |doc| {
            let hosts = workspace_map(doc, WORKSPACE_KEEPING_DEVICES_KEY)?;
            // Named anew, the host's own word of where it moved since is the earlier naming's.
            unsay_moves(doc, &hosts, device)?;
            doc.put(&hosts, hex::encode(device).as_str(), json.as_str())
                .map_err(err)
        })
    }

    /// Say, as the host `hint` names and signed by its own device `key`, where it answers now:
    /// its word beside its entry, read in the entry's place ([`keeping_devices_of`]). Returns
    /// whether it changed the workspace.
    ///
    /// # Errors
    /// Every member's device would refuse the word: no entry of its own is named, it says more
    /// than that entry or names an address a member may not be sent to. Or the governance could
    /// not be written.
    pub fn author_own_address(
        self,
        hint: &TransportHint,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        tilo_workspace_join::verify_transport_hint(hint)?;
        if self.peer.governance().keeping_devices().contains(hint) {
            return Ok(false);
        }
        let json = serde_json::to_string(hint).map_err(|error| error.to_string())?;
        let said = WorkspaceDeviceHintV1::from_transport_hint(hint).map_err(err)?;
        let device = hint.host.device_public_key;
        self.write(key, now, |doc| {
            // Said only where every member takes it in: beside its own entry, saying no more.
            let entry = named_hosts(doc)
                .into_iter()
                .find(|host| host.entry.0.host.device_public_key == device);
            let takes = |named: &WorkspaceDeviceHintV1| {
                says_no_more(named, &said) && reachable_entry(named, &said)
            };
            let entry = entry.map(|host| host.entry);
            let Some((entry, _)) = entry.filter(|(_, named)| named.as_ref().is_some_and(takes))
            else {
                return Err("this host's address says more than the workspace names it by".into());
            };
            let hosts = workspace_map(doc, WORKSPACE_KEEPING_DEVICES_KEY)?;
            doc.put(&hosts, moved_key(&device, &entry), json.as_str())
                .map_err(err)
        })
    }

    /// [`Self::author_keeping_device_removed`], with the owner's root's word for `device` taken
    /// back in the same step when `word` ([`Self::take_back_word`]): a device that takes in the
    /// one takes in the other. Returns whether it changed the workspace.
    ///
    /// # Errors
    ///
    /// As either.
    pub fn author_kept_device_removed(
        self,
        device: &[u8; 32],
        word: bool,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let peer = self.peer;
        let took =
            word && PeerGovernanceMut { peer: &mut *peer }.take_back_word(device, key, now)?;
        let removed = PeerGovernanceMut { peer }.author_keeping_device_removed(device, key, now)?;
        Ok(took || removed)
    }

    /// Name the host `device` among the workspace's hosts no more, authored by
    /// the owner's device `key`, and take the word it said of its own copy with
    /// it: a copy report belongs to the device that made it, and this device
    /// hosts the workspace no more. Returns whether it changed the workspace.
    pub fn author_keeping_device_removed(
        self,
        device: &[u8; 32],
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        // Any host it names is taken out, one it may not name included.
        let doc = self.peer.core.workspace_doc.as_ref();
        let all = doc.map_or_else(Default::default, CachedDocument::keeping_devices);
        let named = |(hint, _): &(TransportHint, _)| hint.host.device_public_key == *device;
        if !all.iter().any(named) {
            return Ok(false);
        }
        self.write(key, now, |doc| {
            let Some((Value::Object(ObjType::Map), hosts)) =
                doc.get(ROOT, WORKSPACE_KEEPING_DEVICES_KEY).map_err(err)?
            else {
                return Ok(());
            };
            doc.delete(&hosts, hex::encode(device).as_str())
                .map_err(err)?;
            unsay_moves(doc, &hosts, device)?;
            if let Some((Value::Object(ObjType::Map), rows)) =
                doc.get(ROOT, super::copies::HELD_COPIES_KEY).map_err(err)?
            {
                doc.delete(&rows, hex::encode(device).as_str())
                    .map_err(err)?;
            }
            Ok(())
        })
    }

    /// Apply `change` to the workspace's governance signed by `key`, for this
    /// module and the workspace's grants beside it.
    pub(crate) fn write(
        self,
        key: &dyn DeviceSigner,
        now: SystemTime,
        change: impl FnOnce(&mut automerge::AutoCommit) -> Result<(), String>,
    ) -> Result<bool, String> {
        let mut doc = self
            .peer
            .core
            .workspace_doc
            .clone()
            .ok_or("missing workspace")?;
        let before = doc.get_heads();
        doc.set_actor(self.peer.workspace_actor_of(key));
        change(&mut doc)?;
        self.peer.write_governance(doc, &before, key, now)
    }
}

#[cfg(test)]
mod tests {
    use crate::join::TransportHint;
    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// `host`'s address `at`, signed by its device `key`.
    fn hint(
        host: &tilo_user_identity::DeviceCert,
        key: &ed25519_dalek::SigningKey,
        at: &str,
    ) -> Result<TransportHint, String> {
        tilo_workspace_join::sign_transport_hint("iroh", at, host.clone(), [3; 32], key)
    }

    /// The owner names a host and moves or removes it; every member's
    /// copy reads what it named. An address its host did not sign is refused.
    #[test]
    #[expect(
        clippy::panic_in_result_fn,
        reason = "the regression returns setup errors and asserts actual production outcomes"
    )]
    fn the_owner_names_the_workspaces_hosts() -> TestResult {
        let (mut peer, owner_copy, nas_key, nas, now) = crate::admission_tests::seeded();
        assert!(peer.governance().keeping_devices().is_empty());
        let first = hint(&nas, &nas_key, "first")?;
        let forged = TransportHint {
            opaque_json: "elsewhere".into(),
            ..first.clone()
        };
        assert!(
            peer.governance_mut()
                .author_keeping_device(&forged, &owner_copy, now)
                .is_err(),
            "only the host signs where it answers"
        );
        assert!(
            peer.governance_mut()
                .author_keeping_device(&first, &owner_copy, now)?
        );
        assert!(
            !peer
                .governance_mut()
                .author_keeping_device(&first, &owner_copy, now)?,
            "naming it as it is named changes nothing"
        );
        let moved = hint(&nas, &nas_key, "moved")?;
        assert!(
            peer.governance_mut()
                .author_keeping_device(&moved, &owner_copy, now)?
        );
        assert_eq!(peer.governance().keeping_devices(), [moved]);
        assert!(peer.governance_mut().author_keeping_device_removed(
            &nas.device_public_key,
            &owner_copy,
            now
        )?);
        assert!(peer.governance().keeping_devices().is_empty());
        Ok(())
    }

    /// Any device of the owner names the workspace's hosts, not only the one the
    /// workspace was made on; every receiver leaves out an entry its host did
    /// not sign, whoever wrote it.
    #[test]
    #[expect(
        clippy::panic_in_result_fn,
        reason = "the regression returns setup errors and asserts actual production outcomes"
    )]
    fn another_device_of_the_owner_names_a_host() -> TestResult {
        use automerge::ReadDoc as _;
        use automerge::transaction::Transactable as _;
        let (mut peer, _, member_key, member, now) = crate::admission_tests::seeded();
        assert_eq!(member.user_public_key, peer.owner());
        let signed = hint(&member, &member_key, "mine")?;
        let forged = TransportHint {
            opaque_json: "elsewhere".into(),
            ..signed.clone()
        };
        for (entry, named) in [(forged, 0), (signed, 1)] {
            let mut doc = peer
                .admitted_workspace()
                .ok_or("workspace missing")?
                .clone();
            let before = doc.get_heads();
            doc.set_actor(automerge::ActorId::from(member.device_public_key.to_vec()));
            let hosts = match doc.get(automerge::ROOT, super::WORKSPACE_KEEPING_DEVICES_KEY)? {
                Some((automerge::Value::Object(automerge::ObjType::Map), hosts)) => hosts,
                _ => doc.put_object(
                    automerge::ROOT,
                    super::WORKSPACE_KEEPING_DEVICES_KEY,
                    automerge::ObjType::Map,
                )?,
            };
            doc.put(
                &hosts,
                hex::encode(member.device_public_key).as_str(),
                serde_json::to_string(&entry)?.as_str(),
            )?;
            // The operation naming the hosts it changes, as every writer of
            // governance records one.
            let op = crate::members::SignedMembershipOp::signed_writing(
                &crate::members::op::tests_support::workspace_of(&doc),
                &member,
                &member_key,
                (
                    crate::members::heads(&crate::members::op::tests_support::held_ops(&doc)),
                    tilo_clock::unix_now_ns(),
                ),
                crate::members::MembershipOpCommand::Governance {
                    rows: vec![crate::workspace::GovernanceRow::Hosts],
                },
                Some(crate::members::op::pending_writes(&doc)?),
            )?;
            crate::members::put_op(&mut doc, &op)?;
            crate::fixture::sign_pending(&mut doc, &member_key);
            let changes = doc
                .get_changes(&before)
                .into_iter()
                .map(|change| change.raw_bytes().to_vec())
                .collect();
            let workspace = peer.workspace_id().to_owned();
            peer.receive_from(
                crate::TransportOrigin::RetainedServerDelta(member.device_public_key),
                crate::NeighbourMsg::SyncResp { changes, workspace },
                now,
            )?;
            assert_eq!(peer.governance().keeping_devices().len(), named);
        }
        Ok(())
    }
}
