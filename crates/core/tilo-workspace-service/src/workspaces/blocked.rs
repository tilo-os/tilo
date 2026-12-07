//! The keys a host's operator blocks: a record of their own workspace, refused
//! everywhere this host serves.
//!
//! A host is a device of the person who runs it, and that person keeps what is
//! theirs in their own workspace ([`super::person_workspace`]). The blocked
//! keys are one record of it ([`BLOCKED`]): the device public keys and the user
//! root public keys the operator names, each a typed action on the record
//! ([`Blocked`]), so a block has an author and a history and reaches the
//! operator's other devices as any record of theirs does instead of living in a
//! file beside them. Every host that holds the record refuses those keys where
//! the record stands: once a workspace's own governance decides membership, the
//! operator's two levers are stopping a workspace and this explicit block, and
//! no workspace's membership or entry rule lifts a block.
//!
//! The record is read through the store as the host serves it, and kept in
//! [`BlockedKeys`] so an admission decision reads it without waiting: the
//! follower started with the host reads it again whenever this host takes a
//! write of it and whenever the operator's workspace settles, and every change
//! announces a narrowed authority ([`crate::authority_epoch::bump`]), which
//! re-checks the live links and sessions. A blocked device's links and sessions
//! end on that check, as a revoked device's do, and it is refused when it dials
//! again until the operator unblocks it.
//!
//! A device the person took back is refused the same way: the record of their
//! devices ([`DEVICES`]) holds the root-signed revocation of it, and every host
//! that holds that record reads the entry with the blocked keys and refuses the
//! key as revoked once the change arrives, on every protocol, until its
//! certificate ends.

use std::collections::BTreeSet;

use tilo_lock::RwLockRecover as _;
use tilo_resource::{Collection, Id, Model, Refusal, resource};
use tilo_server_protocol::WorkspaceId;
use tilo_user_identity::RevocationEntry;

use super::Workspaces;
use super::person_workspace;
use super::person_workspace::devices::{DEVICES, Devices};

/// The record of the operator's blocked keys in their own workspace.
pub const BLOCKED: (&str, &str) = ("so.tilo.host", "blocked");

/// The person's blocked keys: devices by their key, and people by their root.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Blocked {
    /// Device public keys, lowercase hex.
    pub devices: Collection<BlockedKey>,
    /// User root public keys, lowercase hex: every device of that person.
    pub users: Collection<BlockedKey>,
}

/// One blocked key. It holds nothing of its own: the key is the entry's id, and
/// the record's history says who blocked it and when.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct BlockedKey {}

#[resource(kind = "tilo.host.blocked", read_content = tilo_resource::read::fields)]
impl Blocked {
    /// Block the device `device` (32 bytes, lowercase hex) on every host that
    /// holds this record.
    #[action(external)]
    pub fn block_device(&mut self, device: String) -> Result<(), Refusal> {
        let key = key_id(&device)?;
        if !self.devices.contains(&key) {
            self.devices.push(key, BlockedKey::default());
        }
        Ok(())
    }

    /// Stop blocking the device `device`.
    #[action(external)]
    pub fn unblock_device(&mut self, device: String) -> Result<(), Refusal> {
        self.devices.remove(&key_id(&device)?);
        Ok(())
    }

    /// Block the person whose root is `user` (32 bytes, lowercase hex): every
    /// device of theirs is refused on every host that holds this record.
    #[action(external)]
    pub fn block_user(&mut self, user: String) -> Result<(), Refusal> {
        let key = key_id(&user)?;
        if !self.users.contains(&key) {
            self.users.push(key, BlockedKey::default());
        }
        Ok(())
    }

    /// Stop blocking the person whose root is `user`.
    #[action(external)]
    pub fn unblock_user(&mut self, user: String) -> Result<(), Refusal> {
        self.users.remove(&key_id(&user)?);
        Ok(())
    }
}

/// `text` as a key's id: 32 bytes in lowercase hex, the spelling the record
/// keeps and every reader compares.
fn key_id(text: &str) -> Result<Id, Refusal> {
    let text = text.trim();
    let mut bytes = [0; 32];
    hex::decode_to_slice(text, &mut bytes)
        .ok()
        .filter(|()| text == hex::encode(bytes))
        .map(|()| Id::from_raw(text.to_owned()))
        .ok_or_else(|| Refusal::new("a key is 32 bytes in lowercase hex"))
}

/// The keys this host refuses now, as the records say them: those the operator
/// blocks, and the devices of theirs the record of their devices holds a
/// revocation for. It holds what that record certifies too, so a host asked
/// whether a key is one of the person's answers from here ([`crate::sources`] is
/// filled from it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockedKeys {
    devices: BTreeSet<[u8; 32]>,
    users: BTreeSet<[u8; 32]>,
    certified: BTreeSet<[u8; 32]>,
    /// The root-signed revocations the record of the person's devices holds, each checked
    /// against the root that certified the device it names.
    revocations: Vec<RevocationEntry>,
    /// The keys the record's entries confine to one workspace alone, with its id: their
    /// certificates, which the root signed, say so.
    confined: std::collections::BTreeMap<[u8; 32], [u8; 16]>,
}

impl BlockedKeys {
    /// What `state` holds: keys the actions wrote, and nothing of an entry
    /// written outside them that does not spell one.
    #[must_use]
    pub(crate) fn of(state: &Blocked) -> Self {
        let keys = |collection: &Collection<BlockedKey>| -> BTreeSet<[u8; 32]> {
            collection
                .ids()
                .filter_map(|id| key_bytes(id.as_str()))
                .collect()
        };
        Self {
            devices: keys(&state.devices),
            users: keys(&state.users),
            certified: BTreeSet::new(),
            revocations: Vec::new(),
            confined: std::collections::BTreeMap::new(),
        }
    }

    /// What the record of `person`'s devices says: the keys their root certified, and the entries
    /// it signed for them. Nothing blocked: each key is the one its root certified, and an entry
    /// another root signed counts for nothing.
    #[must_use]
    pub(crate) fn revoking(record: &Devices, person: &[u8; 32]) -> Self {
        let listed = record.listed(person);
        Self {
            certified: listed
                .iter()
                .map(|listed| listed.cert.device_public_key)
                .collect(),
            revocations: record.revocations(person),
            confined: listed
                .iter()
                .filter_map(|listed| {
                    Some((
                        listed.cert.device_public_key,
                        listed.cert.capabilities.workspace?,
                    ))
                })
                .collect(),
            ..Self::default()
        }
    }

    /// The keys the record of the person's devices confines to one workspace alone, each with
    /// that workspace's id.
    pub fn confined_keys(&self) -> impl Iterator<Item = ([u8; 32], [u8; 16])> + '_ {
        self.confined
            .iter()
            .map(|(key, workspace)| (*key, *workspace))
    }

    /// The keys the record of the person's devices holds, as their root certified them.
    pub fn certified_keys(&self) -> impl Iterator<Item = &[u8; 32]> {
        self.certified.iter()
    }

    /// The revocations the record of the person's devices holds, each the root's own signature.
    #[must_use]
    pub fn revocations(&self) -> &[RevocationEntry] {
        &self.revocations
    }

    /// Whether the record of the person's devices holds `device`.
    #[must_use]
    pub fn certified(&self, device: &[u8; 32]) -> bool {
        self.certified.contains(device)
    }

    /// A number that moves when what this holds does: what a cache of the person's devices is
    /// keyed on.
    #[must_use]
    pub fn generation(&self) -> u64 {
        let mut generation = (self.devices.len() as u64)
            ^ ((self.users.len() as u64) << 8)
            ^ ((self.certified.len() as u64) << 16)
            ^ ((self.revocations.len() as u64) << 24)
            ^ ((self.confined.len() as u64) << 32);
        for key in self.certified.iter().chain(
            self.revocations
                .iter()
                .map(|entry| &entry.revoked_device_public_key),
        ) {
            let head = u64::from_le_bytes(
                key.get(..8)
                    .and_then(|head| head.try_into().ok())
                    .unwrap_or_default(),
            );
            generation = generation.rotate_left(1) ^ head;
        }
        generation
    }

    /// Whether `device`, a device of `user`, is blocked.
    #[must_use]
    pub(crate) fn blocks(&self, device: &[u8; 32], user: &[u8; 32]) -> bool {
        self.devices.contains(device) || self.users.contains(user)
    }

    /// Whether the revocations the record of the person's devices holds refuse `cert`, by the one
    /// rule every revocation is read by ([`tilo_user_identity::revocation::cert_refused`]): its own key, and
    /// what issued it when that does not outlive its issuer, such as a device's workspace service,
    /// a placed key or an agent grant.
    #[must_use]
    pub fn refuses(&self, cert: &tilo_user_identity::DeviceCert) -> bool {
        tilo_user_identity::revocation::cert_refused(cert, None, |root, key| {
            self.revoked_at(root, key)
        })
    }

    /// When the person's root `root` took its device `key` back, as the record of their devices
    /// says, if it did.
    #[must_use]
    pub fn revoked_at(&self, root: &[u8; 32], key: &[u8; 32]) -> Option<u64> {
        self.revocations
            .iter()
            .filter(|entry| {
                entry.user_public_key == *root && entry.revoked_device_public_key == *key
            })
            .map(|entry| entry.revoked_at_ns)
            .min()
    }
}

/// `text` as 32 bytes in lowercase hex, or `None`.
pub(crate) fn key_bytes(text: &str) -> Option<[u8; 32]> {
    let mut bytes = [0; 32];
    tilo_failure::ignored!(
        "text that is not a key's hex names no key, which is the answer asked for",
        hex::decode_to_slice(text, &mut bytes).ok()
    )
    .filter(|()| text == hex::encode(bytes))?;
    Some(bytes)
}

impl Workspaces {
    /// The keys this host's operator blocks and the person's devices record holds now
    /// ([`BlockedKeys`]).
    #[must_use]
    pub fn blocked_keys(&self) -> BlockedKeys {
        self.inner.host.blocked.read_recover().clone()
    }

    /// Apply `action` to the operator's blocked-keys record as this host, and
    /// keep what it says: the one write a block or an unblock makes.
    ///
    /// # Errors
    /// This host holds no copy of its operator's workspace, the record refused
    /// the action, or it could not be written.
    pub(crate) async fn apply_blocked(
        &self,
        action: tilo_resource::Invoke<Blocked>,
    ) -> Result<(), String> {
        // The write reads the record again as it lands ([`Self::read_wrote`]).
        person_workspace::apply::<Blocked>(self, BLOCKED, action).await?;
        // A block narrows what admission reads even when the record already
        // said so on another device: the announcement is what ends the links
        // and sessions of a key it now refuses.
        crate::authority_epoch::bump();
        Ok(())
    }

    /// Whether `app`'s record `record` in `workspace` is one the keys this host refuses and the
    /// person's devices are read from: their own workspace's two records.
    ///
    /// A write of one, this device's own or admitted from another, is a write of what admission
    /// holds, so it is read again as it lands.
    pub(crate) fn reads_blocked(&self, workspace: &str, app: &str, record: &str) -> bool {
        workspace == person_workspace::workspace_id(self)
            && [BLOCKED, DEVICES]
                .iter()
                .any(|(kept, name)| *kept == app && *name == record)
    }

    /// Read the keys this host refuses again when this device just wrote `app`'s record `record`
    /// in `workspace` ([`Self::reads_blocked`]): the follower reads an admitted one, this reads
    /// the device's own, so a device the record now lists is admitted without waiting for the
    /// follower to wake.
    pub(crate) async fn read_wrote(&self, workspace: &str, app: &str, record: &str) {
        if self.reads_blocked(workspace, app, record) {
            self.refresh_blocked().await;
        }
        // An agent paused, taken out or listed is answered as such from the call after the write.
        #[cfg(feature = "apps")]
        self.read_wrote_agents(workspace, app, record).await;
    }

    /// Read the blocked-keys record and the record of the operator's devices
    /// again, and keep what they say. A record this host holds no copy of
    /// leaves the keys it had: nothing says they were lifted.
    ///
    /// What the person's root revoked comes from the rows their own workspace's governance
    /// carries, which a write to a record cannot take out, and from the entries the devices
    /// record holds, which is all a device has of the revocation of the device hosting that
    /// workspace, as the workspace carries none of its own host's. Each entry its root's
    /// signature holds is kept in the host's log for as long as the host is
    /// ([`Self::record`]), and the devices record reads with the log held in it
    /// ([`Devices::seen`]). Nothing is written back into the record.
    pub async fn refresh_blocked(&self) {
        // The reads and the keep are one step. Two refreshes run at once: this device's own
        // write waits for this ([`Self::read_wrote`]), and the follower wakes on every write's
        // broadcast ([`Self::follow_blocked`]). Without the hold, a refresh that read the
        // devices record before this device's write landed could keep its older snapshot after
        // the one that read the newer, and the device the write listed would no longer be
        // certified. The hold is taken here and nowhere else, and the write that asks for this
        // read has already kept and released the workspace, so waiting here closes no cycle.
        let one_at_a_time = self.inner.blocked_refreshes.lock().await;
        let person = self.device_cert().user_public_key;
        let carried = self.carried_by_own(&person).await;
        if let Err(error) = self.record(&carried) {
            tracing::warn!(%error, "the revocations the person's workspace carries were not kept in the log");
        }
        let blocked = person_workspace::read::<Blocked>(self, BLOCKED).await;
        let devices = person_workspace::read::<Devices>(self, DEVICES)
            .await
            .map(|record| {
                if let Err(error) = self.record(&record.revocations(&person)) {
                    tracing::warn!(%error, "the devices record's revocations were not kept in the log");
                }
                // Held again with what the log took in: what stands of a device is its one rule's
                // over the log as it is now ([`tilo_user_identity::standing_revocations`]).
                record.seen(self.revocations().iter())
            });
        let mut next = self.blocked_keys();
        if let Ok(state) = blocked {
            let of = BlockedKeys::of(&state);
            (next.devices, next.users) = (of.devices, of.users);
        }
        if let Ok(record) = devices {
            let of = BlockedKeys::revoking(&record, &person);
            (next.certified, next.revocations, next.confined) =
                (of.certified, of.revocations, of.confined);
        }
        self.keep_blocked(next);
        drop(one_at_a_time);
    }

    /// The revocations of `person`'s root that their own workspace's governance carries, as this
    /// device's copy of it holds them, hosted here or a member's: none while it holds no copy.
    async fn carried_by_own(&self, person: &[u8; 32]) -> Vec<RevocationEntry> {
        let Some(own) = WorkspaceId::parse(&person_workspace::workspace_id(self)) else {
            return Vec::new();
        };
        self.reading(own)
            .await
            .map(|reading| {
                reading
                    .replica
                    .read(|peer| peer.governance().carried_revocations())
            })
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| entry.user_public_key == *person)
            .collect()
    }

    /// Keep `next` as the keys this host refuses, announcing the narrowing that
    /// changes what admission decides.
    fn keep_blocked(&self, next: BlockedKeys) {
        let (changed, revoked) = {
            let mut keys = self.inner.host.blocked.write_recover();
            if *keys == next {
                drop(keys);
                (false, Vec::new())
            } else {
                // A revocation the record of the person's devices holds now and did not before:
                // the key it names is ended where it is linked, as one the host took in is.
                let revoked = next
                    .revocations
                    .iter()
                    .filter(|entry| !keys.revocations.contains(entry))
                    .map(|entry| (entry.user_public_key, entry.revoked_device_public_key))
                    .collect::<Vec<_>>();
                *keys = next;
                drop(keys);
                (true, revoked)
            }
        };
        for (user, device) in &revoked {
            self.end_key(user, device);
        }
        if changed {
            crate::authority_epoch::bump();
        }
    }

    /// Follow the blocked-keys record and the record of the operator's devices:
    /// read them once as the host opens, then again whenever this host takes a
    /// write of either and whenever the operator's workspace settles.
    pub(super) fn follow_blocked(&self) {
        let following = self.downgrade();
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let admin = person_workspace::workspace_id(self);
        let mut writes = self.document_writes();
        let mut governance = self.governance_changes();
        runtime.spawn(async move {
            loop {
                let Some(workspaces) = following.upgrade() else {
                    return;
                };
                workspaces.refresh_blocked().await;
                drop(workspaces);
                tokio::select! {
                    write = writes.recv() => match write {
                        // The records name the keys; a change to any other says
                        // nothing about them.
                        Ok(write)
                            if following.upgrade().is_some_and(|workspaces| {
                                workspaces.reads_blocked(
                                    &write.workspace,
                                    &write.app,
                                    &write.record,
                                )
                            }) => {}
                        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    },
                    change = governance.recv() => match change {
                        Ok(workspace) if workspace == admin => {}
                        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    },
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_user_identity::{
        DeviceCapabilities, DeviceCert, RevocationReason, sign_device_cert, sign_revocation_entry,
    };

    /// The person's devices record, holding the VM their root confined to one workspace, says
    /// so to every host that reads it, and says it is taken back once their root revokes it.
    #[test]
    fn the_devices_record_says_a_vm_reaches_its_workspace_alone_until_it_is_revoked() {
        let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
        let person = root.verifying_key().to_bytes();
        let workspace = [0x11; 16];
        let mut vm = DeviceCert {
            user_public_key: person,
            device_public_key: [9; 32],
            device_label: "Workspace computer".into(),
            capabilities: DeviceCapabilities::workspace_device(workspace),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        sign_device_cert(&mut vm, &root).unwrap();
        let mut record = tilo_resource::Replica::<Devices>::new().in_app("so.tilo.model", "Model");
        record.apply(Devices::keeping(&vm).unwrap()).unwrap();
        let read = BlockedKeys::revoking(&record.state().unwrap(), &person);
        assert!(read.certified(&vm.device_public_key));
        assert_eq!(
            read.confined_keys().collect::<Vec<_>>(),
            vec![(vm.device_public_key, workspace)]
        );
        assert!(!read.refuses(&vm));

        let mut entry = RevocationEntry {
            user_public_key: person,
            revoked_device_public_key: vm.device_public_key,
            revoked_at_ns: 2,
            reason: RevocationReason::Lost,
            signature: [0; 64],
        };
        sign_revocation_entry(&mut entry, &root).unwrap();
        record
            .apply(Devices::REVOKE_DEVICE.with((
                hex::encode(vm.device_public_key),
                hex::encode(postcard::to_allocvec(&entry).unwrap()),
            )))
            .unwrap();
        let read = BlockedKeys::revoking(&record.state().unwrap(), &person);
        assert!(read.refuses(&vm), "the person's root took the VM back");
    }

    /// A device's workspace service goes with the device once the person's root revokes it,
    /// though no revocation names the service: the record answers by the rule every revocation
    /// is read by.
    #[test]
    fn what_a_revoked_device_issued_is_refused_with_it() {
        let desk = crate::workspaces::fixtures::person_device(0x33);
        let person = desk.user_public_key;
        let mut service = tilo_user_identity::prepare_service_cert(
            &desk,
            ed25519_dalek::SigningKey::from_bytes(&[0x57; 32])
                .verifying_key()
                .to_bytes(),
            "Desk's workspaces",
            desk.issued_at_ns,
        );
        sign_device_cert(
            &mut service,
            &ed25519_dalek::SigningKey::from_bytes(&[0x33; 32]),
        )
        .unwrap();
        let mut record = tilo_resource::Replica::<Devices>::new().in_app("so.tilo.model", "Model");
        record.apply(Devices::keeping(&desk).unwrap()).unwrap();
        let read = BlockedKeys::revoking(&record.state().unwrap(), &person);
        assert!(!read.refuses(&service));

        let mut entry = RevocationEntry {
            user_public_key: person,
            revoked_device_public_key: desk.device_public_key,
            revoked_at_ns: desk.issued_at_ns + 1,
            reason: RevocationReason::Compromised,
            signature: [0; 64],
        };
        sign_revocation_entry(
            &mut entry,
            &ed25519_dalek::SigningKey::from_bytes(&[0x50; 32]),
        )
        .unwrap();
        record
            .apply(Devices::REVOKE_DEVICE.with((
                hex::encode(desk.device_public_key),
                hex::encode(postcard::to_allocvec(&entry).unwrap()),
            )))
            .unwrap();
        let read = BlockedKeys::revoking(&record.state().unwrap(), &person);
        assert!(read.refuses(&desk));
        assert!(read.refuses(&service), "what the desk issued goes with it");
    }

    /// Whether this host refuses `device` and `service` everywhere it reads a revocation: its
    /// own list, the keys the devices record blocks, and every read of the record.
    async fn refuses_everywhere(
        workspaces: &Workspaces,
        (device, service): (&DeviceCert, &DeviceCert),
        followed: &crate::workspaces::FollowedRecord,
    ) {
        let person = device.user_public_key;
        for cert in [device, service] {
            assert!(workspaces.revocations().refuses(cert), "the host's list");
            assert!(workspaces.blocked_keys().refuses(cert), "the blocked keys");
        }
        let read = person_workspace::read::<Devices>(workspaces, DEVICES)
            .await
            .expect("the record reads");
        assert_eq!(read.revocations(&person).len(), 1, "a read of the record");
        assert!(
            !read
                .listed(&person)
                .iter()
                .any(
                    |listed| listed.cert.device_public_key == device.device_public_key
                        && !listed.device.revoked(&listed.cert)
                ),
            "a list reads the device revoked"
        );
        assert_eq!(
            followed
                .state::<Devices>()
                .expect("the followed record reads")
                .revocations(&person)
                .len(),
            1,
            "a reader that follows the record, as nearby and the local network do"
        );
    }

    /// A revocation the person's root signed counts for good once this host took it in, though
    /// the devices record never held it: at every gate and reader, and after the host restarts
    /// too, while nothing writes it into the record.
    #[tokio::test]
    async fn a_revocation_the_record_never_held_counts_across_a_restart() {
        use crate::workspaces::fixtures::{device_cert, hosting_device, test_host};
        let dir = tempfile::tempdir().unwrap();
        let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
        let person = root.verifying_key().to_bytes();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let own = person_workspace::found_named_by_the_fixture(server.workspaces())
            .await
            .expect("the person's workspace is founded here");
        let (laptop_key, laptop) = device_cert(
            &root,
            "Laptop",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        let mut service = tilo_user_identity::prepare_service_cert(
            &laptop,
            ed25519_dalek::SigningKey::from_bytes(&[0x57; 32])
                .verifying_key()
                .to_bytes(),
            "Laptop's workspaces",
            laptop.issued_at_ns,
        );
        sign_device_cert(&mut service, &laptop_key).unwrap();
        let mut entry = RevocationEntry {
            user_public_key: person,
            revoked_device_public_key: laptop.device_public_key,
            revoked_at_ns: laptop.issued_at_ns + 1,
            reason: RevocationReason::Compromised,
            signature: [0; 64],
        };
        sign_revocation_entry(&mut entry, &root).unwrap();

        let workspaces = server.workspaces();
        person_workspace::devices::keep(workspaces, &laptop)
            .await
            .expect("the laptop is kept");
        crate::workspaces::fixtures::revoked_past_the_record(workspaces, &own, &entry).await;
        let followed = workspaces.follow_record(&own, DEVICES);
        let raw = workspaces
            .resource_document(&own, DEVICES.0, DEVICES.1)
            .await
            .expect("the record reads")
            .expect("the record is held");
        assert!(
            tilo_resource::Replica::<Devices>::load(&raw)
                .unwrap()
                .state()
                .unwrap()
                .revocations(&person)
                .is_empty(),
            "nothing writes the revocation into the record"
        );
        let mut changes = followed.changes();
        tilo_test_env::within("the follower reads the record", async {
            while changes.borrow_and_update().as_deref() != Some(&raw[..]) {
                changes.changed().await.expect("the follower runs");
            }
        })
        .await;
        refuses_everywhere(workspaces, (&laptop, &service), &followed).await;
        drop(followed);

        // The next part reads the same store.
        server.shutdown().await;
        let reopened = test_host(dir.path(), &key, &owner).await;
        let workspaces = reopened.workspaces();
        workspaces.refresh_blocked().await;
        let followed = workspaces.follow_record(&own, DEVICES);
        let mut changes = followed.changes();
        tilo_test_env::within("the follower reads the record", async {
            while changes.borrow_and_update().is_none() {
                changes.changed().await.expect("the follower runs");
            }
        })
        .await;
        refuses_everywhere(workspaces, (&laptop, &service), &followed).await;
        drop(followed);
        reopened.shutdown().await;
    }

    /// A revocation the person's root signed counts for good once this host took it in: a raw
    /// write that takes it out of the devices record later revokes nothing back, at any gate or
    /// reader, and not after the host restarts either, though nothing writes it back into the
    /// record.
    #[tokio::test]
    async fn a_revocation_outlasts_a_raw_write_that_takes_it_out_of_the_record() {
        use crate::workspaces::fixtures::{device_cert, hosting_device, test_host};
        let dir = tempfile::tempdir().unwrap();
        let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
        let person = root.verifying_key().to_bytes();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let own = person_workspace::found_named_by_the_fixture(server.workspaces())
            .await
            .expect("the person's workspace is founded here");
        let (laptop_key, laptop) = device_cert(
            &root,
            "Laptop",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        let mut service = tilo_user_identity::prepare_service_cert(
            &laptop,
            ed25519_dalek::SigningKey::from_bytes(&[0x57; 32])
                .verifying_key()
                .to_bytes(),
            "Laptop's workspaces",
            laptop.issued_at_ns,
        );
        sign_device_cert(&mut service, &laptop_key).unwrap();
        let mut entry = RevocationEntry {
            user_public_key: person,
            revoked_device_public_key: laptop.device_public_key,
            revoked_at_ns: laptop.issued_at_ns + 1,
            reason: RevocationReason::Compromised,
            signature: [0; 64],
        };
        sign_revocation_entry(&mut entry, &root).unwrap();

        let workspaces = server.workspaces();
        person_workspace::devices::keep(workspaces, &laptop)
            .await
            .expect("the laptop is kept");
        workspaces
            .announce_revocations(vec![entry.clone()])
            .await
            .expect("the person's root takes it back");
        workspaces.refresh_blocked().await;
        let followed = workspaces.follow_record(&own, DEVICES);

        // A raw write takes the revocation out of the record.
        let kind = <Devices as tilo_resource::Resource>::KIND;
        workspaces
            .author_record_kept(
                &own,
                (DEVICES.0, kind, DEVICES.1),
                crate::workspaces::fixtures::strip_revocations,
            )
            .await
            .expect("the raw write is kept");
        workspaces.refresh_blocked().await;
        let raw = workspaces
            .resource_document(&own, DEVICES.0, DEVICES.1)
            .await
            .expect("the record reads")
            .expect("the record is held");
        assert!(
            tilo_resource::Replica::<Devices>::load(&raw)
                .unwrap()
                .state()
                .unwrap()
                .revocations(&person)
                .is_empty(),
            "nothing writes the revocation back into the record"
        );
        let mut changes = followed.changes();
        tilo_test_env::within("the follower reads the record the raw write left", async {
            while changes.borrow_and_update().as_deref() != Some(&raw[..]) {
                changes.changed().await.expect("the follower runs");
            }
        })
        .await;
        refuses_everywhere(workspaces, (&laptop, &service), &followed).await;
        drop(followed);

        // The next part reads the same store.
        server.shutdown().await;
        let reopened = test_host(dir.path(), &key, &owner).await;
        let workspaces = reopened.workspaces();
        workspaces.refresh_blocked().await;
        let followed = workspaces.follow_record(&own, DEVICES);
        let mut changes = followed.changes();
        tilo_test_env::within("the follower reads the record", async {
            while changes.borrow_and_update().is_none() {
                changes.changed().await.expect("the follower runs");
            }
        })
        .await;
        refuses_everywhere(workspaces, (&laptop, &service), &followed).await;
        drop(followed);
        reopened.shutdown().await;
    }

    /// Read `own`'s devices record raw, write it again with every revocation taken out, and
    /// read what this host refuses again.
    async fn delete_revocations_raw(workspaces: &Workspaces, own: &str) {
        let kind = <Devices as tilo_resource::Resource>::KIND;
        workspaces
            .author_record_kept(
                own,
                (DEVICES.0, kind, DEVICES.1),
                crate::workspaces::fixtures::strip_revocations,
            )
            .await
            .expect("the raw write is kept");
        workspaces.refresh_blocked().await;
    }

    /// A device the person retired and later reported stolen is stolen from the report on and
    /// cut off from its retirement, though a raw write took the retirement out of the record and
    /// the host restarted in between, and the report stands though a raw write takes it out too.
    #[tokio::test]
    async fn a_stolen_report_raises_a_retirement_across_raw_deletes_and_restarts() {
        use crate::workspaces::fixtures::{device_cert, hosting_device, test_host};
        let dir = tempfile::tempdir().unwrap();
        let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
        let person = root.verifying_key().to_bytes();
        let (key, owner) = hosting_device();
        let (_, laptop) = device_cert(
            &root,
            "Laptop",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        let revoked = |reason: RevocationReason, at: u64| {
            let mut entry = RevocationEntry {
                user_public_key: person,
                revoked_device_public_key: laptop.device_public_key,
                revoked_at_ns: laptop.issued_at_ns + at,
                reason,
                signature: [0; 64],
            };
            sign_revocation_entry(&mut entry, &root).unwrap();
            entry
        };
        let (retired_at, stolen_at) = (laptop.issued_at_ns + 1, laptop.issued_at_ns + 5);

        let server = test_host(dir.path(), &key, &owner).await;
        let own = person_workspace::found_named_by_the_fixture(server.workspaces())
            .await
            .expect("the person's workspace is founded here");
        person_workspace::devices::keep(server.workspaces(), &laptop)
            .await
            .expect("the laptop is kept");
        server
            .workspaces()
            .announce_revocations(vec![revoked(RevocationReason::Retired, 1)])
            .await
            .expect("the person retires the laptop");
        server.workspaces().refresh_blocked().await;
        delete_revocations_raw(server.workspaces(), &own).await;
        server.shutdown().await;

        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        workspaces.refresh_blocked().await;
        assert!(
            workspaces
                .revocations()
                .retired(&person, &laptop.device_public_key)
                .is_some()
        );
        workspaces
            .announce_revocations(vec![revoked(RevocationReason::Stolen, 5)])
            .await
            .expect("the person reports the laptop stolen");
        workspaces.refresh_blocked().await;
        let stolen = [(
            Some(retired_at),
            Some((RevocationReason::Stolen, stolen_at)),
        ); 2];
        assert_eq!(standing_on(workspaces, &laptop).await, stolen);
        assert!(
            workspaces
                .revocations()
                .retired(&person, &laptop.device_public_key)
                .is_none(),
            "a stolen device is told nothing of a retirement"
        );

        // A host whose own list is gone reads the retirement's cut-off and the report again from
        // the rows the person's workspace carries, whatever the record holds.
        server.shutdown().await;
        std::fs::remove_file(dir.path().join(crate::workspace_files::REVOCATIONS_FILE))
            .expect("the host's own list is dropped");
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        workspaces.refresh_blocked().await;
        assert_eq!(standing_on(workspaces, &laptop).await, stolen);

        // The report itself is taken out of the record raw, and the host restarts again.
        delete_revocations_raw(workspaces, &own).await;
        assert_eq!(standing_on(workspaces, &laptop).await, stolen);
        server.shutdown().await;
        let server = test_host(dir.path(), &key, &owner).await;
        server.workspaces().refresh_blocked().await;
        assert_eq!(standing_on(server.workspaces(), &laptop).await, stolen);
        server.shutdown().await;
    }

    /// How this host stands on `device`: when it was cut off, and the reason reported last with
    /// its time, in its own list and in a read of the devices record.
    async fn standing_on(
        workspaces: &Workspaces,
        device: &DeviceCert,
    ) -> [(Option<u64>, Option<(RevocationReason, u64)>); 2] {
        let (person, key) = (device.user_public_key, device.device_public_key);
        let list = workspaces.revocations();
        let read = person_workspace::read::<Devices>(workspaces, DEVICES)
            .await
            .expect("the record reads")
            .revocations(&person);
        let from_record = tilo_user_identity::standing_revocations(read);
        [
            (
                list.revoked_at(&person, &key),
                list.reported(&person, &key)
                    .map(|entry| (entry.reason, entry.revoked_at_ns)),
            ),
            (
                from_record
                    .as_ref()
                    .map(|(earliest, _)| earliest.revoked_at_ns),
                from_record.map(|(earliest, raised)| {
                    let reported = raised.unwrap_or(earliest);
                    (reported.reason, reported.revoked_at_ns)
                }),
            ),
        ]
    }

    /// A device the person retired and later reported stolen is stolen from the report on and
    /// cut off from its retirement, though the devices record never held the retirement and the
    /// host restarted in between, and the report stands across further restarts.
    #[tokio::test]
    async fn a_stolen_report_raises_a_retirement_the_record_never_held_across_restarts() {
        use crate::workspaces::fixtures::{device_cert, hosting_device, test_host};
        let dir = tempfile::tempdir().unwrap();
        let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
        let person = root.verifying_key().to_bytes();
        let (key, owner) = hosting_device();
        let (_, laptop) = device_cert(
            &root,
            "Laptop",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        let revoked = |reason: RevocationReason, at: u64| {
            let mut entry = RevocationEntry {
                user_public_key: person,
                revoked_device_public_key: laptop.device_public_key,
                revoked_at_ns: laptop.issued_at_ns + at,
                reason,
                signature: [0; 64],
            };
            sign_revocation_entry(&mut entry, &root).unwrap();
            entry
        };
        let (retired_at, stolen_at) = (laptop.issued_at_ns + 1, laptop.issued_at_ns + 5);

        let server = test_host(dir.path(), &key, &owner).await;
        let own = person_workspace::found_named_by_the_fixture(server.workspaces())
            .await
            .expect("the person's workspace is founded here");
        person_workspace::devices::keep(server.workspaces(), &laptop)
            .await
            .expect("the laptop is kept");
        let retired = revoked(RevocationReason::Retired, 1);
        crate::workspaces::fixtures::revoked_past_the_record(server.workspaces(), &own, &retired)
            .await;
        server.shutdown().await;

        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        workspaces.refresh_blocked().await;
        assert!(
            workspaces
                .revocations()
                .retired(&person, &laptop.device_public_key)
                .is_some()
        );
        workspaces
            .announce_revocations(vec![revoked(RevocationReason::Stolen, 5)])
            .await
            .expect("the person reports the laptop stolen");
        workspaces.refresh_blocked().await;
        let stolen = [(
            Some(retired_at),
            Some((RevocationReason::Stolen, stolen_at)),
        ); 2];
        assert_eq!(standing_on(workspaces, &laptop).await, stolen);
        assert!(
            workspaces
                .revocations()
                .retired(&person, &laptop.device_public_key)
                .is_none(),
            "a stolen device is told nothing of a retirement"
        );

        // A host whose own list is gone reads the retirement's cut-off and the report again from
        // the rows the person's workspace carries, whatever the record holds.
        server.shutdown().await;
        std::fs::remove_file(dir.path().join(crate::workspace_files::REVOCATIONS_FILE))
            .expect("the host's own list is dropped");
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        workspaces.refresh_blocked().await;
        assert_eq!(standing_on(workspaces, &laptop).await, stolen);

        // The host restarts again.
        server.shutdown().await;
        let server = test_host(dir.path(), &key, &owner).await;
        server.workspaces().refresh_blocked().await;
        assert_eq!(standing_on(server.workspaces(), &laptop).await, stolen);
        server.shutdown().await;
    }

    /// A revocation the person announces is written into their devices record, though this
    /// host keeps it in its own list first: what a read of the record holds of that list says
    /// nothing of what the record itself holds, which every device that was not linked reads.
    #[tokio::test]
    async fn an_announced_revocation_is_written_into_the_record() {
        use crate::workspaces::fixtures::{device_cert, hosting_device, test_host};
        let dir = tempfile::tempdir().unwrap();
        let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
        let person = root.verifying_key().to_bytes();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        let own = person_workspace::found_named_by_the_fixture(workspaces)
            .await
            .expect("the person's workspace is founded here");
        let (_, laptop) = device_cert(
            &root,
            "Laptop",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        person_workspace::devices::keep(workspaces, &laptop)
            .await
            .expect("the laptop is kept");
        let mut entry = RevocationEntry {
            user_public_key: person,
            revoked_device_public_key: laptop.device_public_key,
            revoked_at_ns: laptop.issued_at_ns + 1,
            reason: RevocationReason::Lost,
            signature: [0; 64],
        };
        sign_revocation_entry(&mut entry, &root).unwrap();
        workspaces
            .announce_revocations(vec![entry.clone()])
            .await
            .expect("the revocation is announced");
        let raw = workspaces
            .resource_document(&own, DEVICES.0, DEVICES.1)
            .await
            .expect("the record reads")
            .expect("the record is held");
        let held = tilo_resource::Replica::<Devices>::load(&raw)
            .unwrap()
            .state()
            .unwrap();
        assert_eq!(held.revocations(&person), vec![entry]);
        server.shutdown().await;
    }
}
