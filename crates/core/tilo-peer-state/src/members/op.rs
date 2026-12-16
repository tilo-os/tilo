//! One signed membership operation: what a member's device wrote, and proof
//! that it wrote it.
//!
//! An operation is immutable and names itself: [`SignedMembershipOp::id`] is
//! the BLAKE3 of the bytes every device stores. The workspace document keeps
//! each under a root key of its own ([`op_key`]), so a receiver never has to
//! choose between two writers' rows: it keeps both operations and derives the
//! membership from the set ([`super::replay`]). Two devices writing the
//! workspace's first operation at once write two keys, where two maps to
//! merge would be two objects only one device's history could keep.

use std::collections::HashMap;

use collab_types::signer::DeviceSigner;
use serde::{Deserialize, Serialize};
use tilo_action_policy::Change;
use tilo_user_identity::DeviceCert;

use crate::workspace::GovernanceRow;

/// The prefix of the workspace document keys holding membership operations,
/// each [`SignedMembershipOp::id`] in hex after it.
pub const MEMBERS_KEY: &str = tilo_desktop_model::projection::WORKSPACE_MEMBERS_KEY;

/// The document key `id`'s operation is stored under.
#[must_use]
pub fn op_key(id: OpId) -> String {
    format!("{MEMBERS_KEY}/{}", id.to_key())
}

/// The operation key a document key names, when it names one.
#[must_use]
pub fn keyed(key: &str) -> Option<&str> {
    key.strip_prefix(MEMBERS_KEY)?.strip_prefix('/')
}

/// What an operation signs over, before anything else: a device that signs
/// this domain string for some other purpose signs no operation.
const SIGNING_DOMAIN: &[u8] = b"tilo.workspace.membership/2";

/// The id of one membership operation: the BLAKE3 of its signed bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct OpId(pub [u8; 32]);

impl OpId {
    /// The id as the workspace document keys it.
    #[must_use]
    pub fn to_key(self) -> String {
        hex::encode(self.0)
    }
}

impl std::fmt::Display for OpId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

/// What a membership operation does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MembershipOpCommand {
    /// The workspace's membership changes its author's device made, in the
    /// order it made them. Replay checks each against the membership at the
    /// point the operation is reached, so an operation naming a change its
    /// author was not allowed to make changes nothing at all.
    ///
    /// The changes are steps, not the membership they lead to: two members who
    /// wrote at the same time each wrote what they did, and neither one's
    /// operation takes the other's away.
    Project { changes: Vec<Change> },
    /// The governance parts its author's device changed, as the rows they are
    /// ([`GovernanceRow`]). What the values are is the document's history; the
    /// operation says which parts of it the change touched, and every receiver
    /// checks each is its author's to change. A batch that changes a part of
    /// the governance without an operation naming it changes nothing at all.
    Governance { rows: Vec<GovernanceRow> },
    /// Its author's device recorded `person` (a user key) redeeming the
    /// invitation `invite` (its id): replay checks the invitation the
    /// workspace's log holds for them against the membership at that point,
    /// and admits them with the invitation's role at the operation's time.
    /// Whoever records the redemption writes it; the invitation is its
    /// authority, not its writer.
    Admit { invite: [u8; 32], person: [u8; 32] },
    /// Its author's device came into the workspace under its entry: `entry` is
    /// the digest of the entry ([`crate::state::entry_digest`]) it relied on,
    /// and `person` is the author's own person. Replay checks the entry the
    /// workspace's governance held where this operation sits, and admits the
    /// person at the role that entry opened at. No invitation is behind it,
    /// and the host that answered the join signed nothing for them.
    Enter { entry: [u8; 32], person: [u8; 32] },
    /// Its author's device made `base`, the hash of the base change of
    /// `workspace`'s document at `generation`, that the document's history
    /// starts over from ([`crate::workspace::compaction`]). It is kept beside
    /// the member list, never in it, and changes no membership.
    Compact {
        workspace: String,
        generation: u64,
        base: [u8; 32],
    },
    /// Its author's device took `device`, which the workspace had removed, back onto its member
    /// list, as `servers add` brings a removed server back: the row loses its removal mark and
    /// gains nothing else. Only a device that keeps its person's root does this, and `root` shows
    /// it: that root's signature marking the author's device as the one keeping it
    /// ([`tilo_user_identity::root_holder::keeps_root`]), which every receiver checks itself.
    /// `answered` is the removals of the device it answers, as its mark names them
    /// ([`crate::marks`]): signed here, so no mark answers what its readmission did not.
    Readmit {
        device: [u8; 32],
        #[serde(with = "serde_bytes")]
        root: [u8; 64],
        answered: Vec<String>,
    },
}

/// Why a membership operation this build cannot read is refused, as a person reads it.
pub const UNREAD: &str = "A change to the members can't be read by this version of Tilo";

/// One member's change to a workspace's authority, signed by their device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedMembershipOp {
    /// The device that wrote it: its certificate names the person it acts for.
    pub author: DeviceCert,
    /// The operations this one was written on top of: the membership heads its
    /// writer held.
    pub parents: Vec<OpId>,
    /// When its writer made it, in nanoseconds since the Unix epoch: the
    /// instant its grants are judged at, on every device.
    pub at_ns: u64,
    pub command: MembershipOpCommand,
    /// The author device's signature over [`SignedMembershipOp::signing_bytes`].
    #[serde(with = "serde_bytes")]
    pub sig: [u8; 64],
    /// What the change keeping it writes beside the operations it keeps, as [`writes_of`]
    /// digests it: every row write of that change is its author's signed write, whoever relays
    /// it. Stored after the fields above, and only when there is one: an operation written
    /// before keeps the bytes, and so the id, it was written with.
    #[serde(skip)]
    pub writes: Option<[u8; 32]>,
}

/// The fields an operation signs over, in the order they are signed. The workspace it is
/// written in comes first, and is not stored: each reader judges it as its own workspace's, so
/// an operation never counts in a workspace it was not written in.
#[derive(Serialize)]
struct Signed<'a> {
    workspace: &'a str,
    author: &'a DeviceCert,
    parents: &'a [OpId],
    at_ns: u64,
    command: &'a MembershipOpCommand,
}

impl SignedMembershipOp {
    /// Write `command` in `workspace` as `device`, on top of the operations `parents`.
    pub fn signed(
        workspace: &str,
        device: &DeviceCert,
        key: &dyn DeviceSigner,
        parents: Vec<OpId>,
        at_ns: u64,
        command: MembershipOpCommand,
    ) -> Result<Self, String> {
        Self::signed_writing(workspace, device, key, (parents, at_ns), command, None)
    }

    /// [`Self::signed`], signing too `writes`, what the change it joins writes beside it
    /// ([`writes_of`]).
    pub fn signed_writing(
        workspace: &str,
        device: &DeviceCert,
        key: &dyn DeviceSigner,
        (parents, at_ns): (Vec<OpId>, u64),
        command: MembershipOpCommand,
        writes: Option<[u8; 32]>,
    ) -> Result<Self, String> {
        let unsigned = Self {
            author: device.clone(),
            parents,
            at_ns,
            command,
            sig: [0; 64],
            writes,
        };
        let sig = collab_types::signer::sign_now(key, unsigned.signing_bytes(workspace)?)
            .map_err(|error| error.to_string())?;
        Ok(Self { sig, ..unsigned })
    }

    /// The bytes the author device signs in `workspace`: the domain, then the
    /// workspace and the operation without its signature.
    pub fn signing_bytes(&self, workspace: &str) -> Result<Vec<u8>, String> {
        let mut bytes = SIGNING_DOMAIN.to_vec();
        bytes.extend(
            postcard::to_stdvec(&Signed {
                workspace,
                author: &self.author,
                parents: &self.parents,
                at_ns: self.at_ns,
                command: &self.command,
            })
            .map_err(|error| error.to_string())?,
        );
        bytes.extend(self.writes.iter().flatten());
        Ok(bytes)
    }

    /// Its id: the BLAKE3 of its stored bytes.
    pub fn id(&self) -> Result<OpId, String> {
        Ok(OpId(*blake3::hash(&self.to_bytes()?).as_bytes()))
    }

    /// The bytes a workspace document keeps for it.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut bytes = postcard::to_stdvec(self).map_err(|error| error.to_string())?;
        bytes.extend(self.writes.iter().flatten());
        Ok(bytes)
    }

    /// The operation `bytes` hold, unverified.
    ///
    /// # Errors
    /// The bytes are no operation this build reads: one a newer or older build wrote in another
    /// form. The refusal says so in words a person reads, [`UNREAD`]; [`logged`] logs the
    /// operation's id where a change is refused for it.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let unread = || UNREAD.to_owned();
        let (mut op, rest): (Self, _) = postcard::take_from_bytes(bytes).map_err(|_| unread())?;
        op.writes = match rest {
            [] => None,
            rest => Some(<[u8; 32]>::try_from(rest).map_err(|_| unread())?),
        };
        Ok(op)
    }

    /// Read the operation `bytes` hold, when they hold one that proves its
    /// writer in `workspace`: its device certificate chain verifies and the
    /// signature over its own bytes in `workspace` is the author device's.
    pub fn verified(bytes: &[u8], workspace: &str) -> Result<Self, String> {
        let op = Self::from_bytes(bytes)?;
        op.verify(workspace)?;
        Ok(op)
    }

    /// [`Self::verified`] and the operation's id, remembered by the stored
    /// bytes: every read of the workspace's membership reads every operation
    /// its log holds (one more with each admission), and an operation's
    /// bytes prove the same writer whenever they are read in the same
    /// workspace. Only operations that prove their writer are remembered, each
    /// with the workspace it proved it in, and only for that workspace.
    ///
    /// # Errors
    ///
    /// As [`Self::verified`], or the operation has no id.
    pub fn verified_stored(
        bytes: &[u8],
        workspace: &str,
    ) -> Result<(OpId, std::sync::Arc<Self>), String> {
        use std::sync::Arc;
        /// Room for the logs of every workspace a host holds, kept from
        /// growing without bound.
        const LIMIT: usize = 65_536;
        let seen = verified_ops();
        let known = seen
            .lock()
            .ok()
            .and_then(|seen| seen.get(workspace)?.get(bytes).cloned());
        if let Some(known) = known {
            return Ok(known);
        }
        let op = Self::verified(bytes, workspace)?;
        let id = op.id()?;
        let known = (id, Arc::new(op));
        if let Ok(mut seen) = seen.lock() {
            if seen.values().map(HashMap::len).sum::<usize>() >= LIMIT {
                seen.clear();
            }
            let ops = seen.entry(workspace.to_owned()).or_default();
            ops.insert(bytes.to_vec(), known.clone());
        }
        Ok(known)
    }

    /// Whether the operation proves its writer in `workspace`.
    pub fn verify(&self, workspace: &str) -> Result<(), String> {
        tilo_user_identity::verify_device_cert(&self.author).map_err(|error| error.to_string())?;
        // Every replay of the workspace's membership reads every operation
        // its log holds: one that verified before is remembered.
        tilo_user_identity::verify_remembered(
            &self.author.device_public_key,
            &self.signing_bytes(workspace)?,
            &self.sig,
            true,
        )
        .map_err(|refused| match refused {
            tilo_user_identity::RememberedRefusal::Key => {
                "membership operation names no device key".to_owned()
            }
            tilo_user_identity::RememberedRefusal::Signature => {
                "membership operation is not signed by its author's device".to_owned()
            }
        })
    }

    /// The person whose device wrote it, hex.
    #[must_use]
    pub fn person(&self) -> String {
        hex::encode(self.author.user_public_key)
    }
}

type VerifiedOps = HashMap<String, HashMap<Vec<u8>, (OpId, std::sync::Arc<SignedMembershipOp>)>>;

/// The operations [`SignedMembershipOp::verified_stored`] remembers, by the
/// workspace they proved their writer in and their stored bytes.
fn verified_ops() -> &'static std::sync::Mutex<VerifiedOps> {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<VerifiedOps>> = std::sync::OnceLock::new();
    SEEN.get_or_init(Default::default)
}

pub(crate) fn clear_verified_ops() {
    if let Ok(mut seen) = verified_ops().lock() {
        seen.clear();
        seen.shrink_to_fit();
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;
    use ed25519_dalek::SigningKey;
    use tilo_action_policy::Role;
    use tilo_user_identity::{DeviceCapabilities, sign_device_cert};

    pub(crate) fn device(seed: u8) -> (SigningKey, DeviceCert) {
        let root = SigningKey::from_bytes(&[seed; 32]);
        let key = SigningKey::from_bytes(&[seed.wrapping_add(1); 32]);
        let mut cert = DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key.device_public_key(),
            device_label: format!("device {seed}"),
            capabilities: DeviceCapabilities::member(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        sign_device_cert(&mut cert, &root).unwrap();
        (key, cert)
    }

    /// The workspace `doc` names itself, which every operation written into it signs: empty for
    /// a document that names none.
    pub(crate) fn workspace_of(doc: &automerge::AutoCommit) -> String {
        use automerge::ReadDoc as _;
        doc.get(automerge::ROOT, "workspace")
            .ok()
            .flatten()
            .and_then(|(value, _)| value.into_string().ok())
            .unwrap_or_default()
    }

    /// Every operation `doc` holds that proves its author in the workspace `doc` names.
    pub(crate) fn held_ops(doc: &automerge::AutoCommit) -> crate::members::HeldOps {
        crate::members::ops(doc, &workspace_of(doc))
    }

    /// Sign `changes` as `by`, `at_ns` in, on top of every operation `doc`
    /// holds, with what `doc`'s open change writes, and write the operation into `doc`.
    pub(crate) fn sign_into(
        doc: &mut automerge::AutoCommit,
        by: &(SigningKey, DeviceCert),
        at_ns: u64,
        changes: Vec<Change>,
    ) -> OpId {
        let workspace = workspace_of(doc);
        let parents = crate::members::heads(&crate::members::ops(doc, &workspace));
        let op = SignedMembershipOp::signed_writing(
            &workspace,
            &by.1,
            &by.0,
            (parents, at_ns),
            MembershipOpCommand::Project { changes },
            Some(pending_writes(doc).unwrap()),
        )
        .unwrap();
        put_op(doc, &op).unwrap()
    }

    /// `op` signed again by `key`, its author's, with what `doc`'s open change writes, and
    /// written into `doc` as its writer writes it.
    pub(crate) fn put_signed(
        doc: &mut automerge::AutoCommit,
        op: &SignedMembershipOp,
        key: &SigningKey,
    ) -> OpId {
        let op = SignedMembershipOp::signed_writing(
            &workspace_of(doc),
            &op.author,
            key,
            (op.parents.clone(), op.at_ns),
            op.command.clone(),
            Some(pending_writes(doc).unwrap()),
        )
        .unwrap();
        put_op(doc, &op).unwrap()
    }

    /// Sign, as `by`, that `person` holds `role`: adding them, or setting the
    /// role of the member they already are.
    pub(crate) fn set_member(
        doc: &mut automerge::AutoCommit,
        by: &(SigningKey, DeviceCert),
        person: &str,
        role: Role,
    ) -> OpId {
        let person = person.to_owned();
        let change = if crate::members::replay_declared(doc)
            .members
            .contains_key(&person)
        {
            Change::SetRole { person, role }
        } else {
            Change::AddMember { person, role }
        };
        sign_into(doc, by, 1_000, vec![change])
    }

    /// The workspace [`an_op`] is written in.
    pub(crate) const AN_OP_WORKSPACE: &str = "6b3f9a10-0000-4000-8000-00000000000a";

    pub(crate) fn an_op() -> (SigningKey, SignedMembershipOp) {
        let (key, cert) = device(9);
        let op = SignedMembershipOp::signed(
            AN_OP_WORKSPACE,
            &cert,
            &key,
            Vec::new(),
            1_700_000_000_000_000_000,
            MembershipOpCommand::Project {
                changes: vec![Change::AddMember {
                    person: "member".to_owned(),
                    role: Role::Editor,
                }],
            },
        )
        .unwrap();
        (key, op)
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::{AN_OP_WORKSPACE, an_op, device};
    use super::*;
    use tilo_action_policy::Role;

    tilo_test_env::scenario! {
        fn a_membership_operation_is_its_stored_bytes_and_its_authors;

        phase an_operation_keeps_its_bytes_and_its_id;
        // An operation's bytes are what every device stores and what its id names:
        // they are stored format, and its id is what other operations name as a
        // parent.
        {
            let (_, op) = an_op();
            let bytes = op.to_bytes().unwrap();
            assert_eq!(
                hex::encode(blake3::hash(&bytes).as_bytes()),
                op.id().unwrap().to_string(),
                "the id is the hash of the stored bytes"
            );
            assert_eq!(SignedMembershipOp::verified(&bytes, AN_OP_WORKSPACE).unwrap(), op);
            // The stored bytes are the operation itself: its author's person key
            // starts them, so a store reads who wrote it without decoding the
            // command.
            assert_eq!(&bytes[..32], &op.author.user_public_key);
        }

        phase an_operation_that_is_not_its_authors_is_refused;
        {
            let (_, mut op) = an_op();
            assert!(op.verify(AN_OP_WORKSPACE).is_ok());
            let (other, other_cert) = device(11);
            // Signed by another device, but naming its original author.
            op.sig = ed25519_dalek::Signer::sign(&other, &op.signing_bytes(AN_OP_WORKSPACE).unwrap()).to_bytes();
            assert!(op.verify(AN_OP_WORKSPACE).is_err(), "another device signed it");
            // Signed by the device it names: the author was rewritten, and so was
            // the signature.
            op.author = other_cert;
            op.sig = ed25519_dalek::Signer::sign(&other, &op.signing_bytes(AN_OP_WORKSPACE).unwrap()).to_bytes();
            op.verify(AN_OP_WORKSPACE).expect("signed by the device it names");
            let (_, mut tampered) = an_op();
            if let MembershipOpCommand::Project { changes } = &mut tampered.command {
                changes.push(Change::SetRole {
                    person: "member".to_owned(),
                    role: Role::Owner,
                });
            }
            assert!(tampered.verify(AN_OP_WORKSPACE).is_err(), "the command was changed");
            let (_, mut forged) = an_op();
            forged.author.device_label = "someone else's".into();
            assert!(
                forged.verify(AN_OP_WORKSPACE).is_err(),
                "the certificate chain no longer verifies"
            );
        }

        phase an_operation_counts_only_in_the_workspace_it_was_written_in;
        // The workspace is signed and not stored: the same bytes read in another workspace
        // prove nothing there, however often they proved their writer in their own, and a
        // reading remembered for one workspace is never handed to another.
        {
            let (key, op) = an_op();
            let bytes = op.to_bytes().unwrap();
            let other = "6b3f9a10-0000-4000-8000-00000000000b";
            SignedMembershipOp::verified_stored(&bytes, AN_OP_WORKSPACE)
                .expect("it proves its writer where it was written");
            assert_eq!(
                SignedMembershipOp::verified_stored(&bytes, other).err().as_deref(),
                Some("membership operation is not signed by its author's device"),
                "the reading remembered for its own workspace does not count in another"
            );
            assert!(SignedMembershipOp::verified(&bytes, other).is_err());
            assert!(op.verify(other).is_err());
            let again = SignedMembershipOp::signed(
                other,
                &op.author,
                &key,
                op.parents.clone(),
                op.at_ns,
                op.command.clone(),
            )
            .unwrap();
            assert_eq!(
                again.to_bytes().unwrap().len(),
                bytes.len(),
                "the workspace is not stored"
            );
            assert_ne!(again.sig, op.sig, "it is signed");
            again.verify(other).expect("signed for the other workspace, it counts there");
            assert!(again.verify(AN_OP_WORKSPACE).is_err());
        }

        phase the_key_is_the_id_in_hex;
        {
            let (_, op) = an_op();
            let key = op.id().unwrap().to_key();
            assert_eq!(key.len(), 64);
            assert_eq!(hex::decode(&key).unwrap(), op.id().unwrap().0.to_vec());
        }
    }
}

/// What one change writes, as the membership operations it keeps sign it: each operation
/// signs the digest of the change's writes before it ([`SignedMembershipOp::writes`]), each
/// write its key and the value it sets, or the deletion. It reads the change alone, never the
/// document after it, so a concurrent merge leaves a signed operation as it was.
pub struct ChangeWrites {
    /// The operations the change keeps, each as its bytes say, unverified, with the digest of
    /// the writes before it.
    pub ops: Vec<(SignedMembershipOp, [u8; 32])>,
    /// The digest of every write of the change.
    pub all: [u8; 32],
    /// Whether the change writes anything after its last operation: what no operation signed.
    pub trailing: bool,
}

/// [`ChangeWrites`] of `change`.
///
/// # Errors
/// A write does not encode, or an operation does not decode.
pub fn writes_of(change: &automerge::Change) -> Result<ChangeWrites, String> {
    writes_of_ops(&change.decode().operations)
}

/// [`writes_of`] over a change's operations, decoded once by its caller.
///
/// # Errors
/// A write does not encode, or an operation does not decode.
pub fn writes_of_ops(operations: &[automerge::legacy::Op]) -> Result<ChangeWrites, String> {
    let mut hasher = writes_hasher();
    let mut ops = Vec::new();
    let mut trailing = false;
    for write in operations {
        if let Some(bytes) = op_bytes(write) {
            ops.push((
                SignedMembershipOp::from_bytes(bytes)?,
                *hasher.finalize().as_bytes(),
            ));
            trailing = false;
            continue;
        }
        let encoded = serde_json::to_vec(&write).map_err(|error| error.to_string())?;
        hasher.update(&(encoded.len() as u64).to_le_bytes());
        hasher.update(&encoded);
        trailing = true;
    }
    Ok(ChangeWrites {
        ops,
        all: *hasher.finalize().as_bytes(),
        trailing,
    })
}

/// Whether any of `operations` keeps a membership operation: what [`writes_of_ops`] reads one
/// from.
#[must_use]
pub fn carries_ops(operations: &[automerge::legacy::Op]) -> bool {
    operations.iter().any(|write| op_bytes(write).is_some())
}

/// `error`, the refusal of what holds the membership operations `held`: the id of every one of
/// them this build cannot read goes to the log, which names it to whoever reads the log, never to
/// the person.
#[must_use]
pub fn logged<'a, E>(error: E, held: impl IntoIterator<Item = &'a [u8]>) -> E {
    for bytes in held {
        if SignedMembershipOp::from_bytes(bytes).is_err() {
            tracing::warn!(
                operation = %hex::encode(blake3::hash(bytes).as_bytes()),
                "a membership operation is written in a form this build does not read"
            );
        }
    }
    error
}

/// The membership operations among a change's `operations`, as written.
pub fn kept(operations: &[automerge::legacy::Op]) -> impl Iterator<Item = &[u8]> {
    operations.iter().filter_map(op_bytes)
}

/// The bytes of the membership operation `write` keeps, when it keeps one.
fn op_bytes(write: &automerge::legacy::Op) -> Option<&[u8]> {
    use automerge::legacy::{Key, ObjectId, OpType};
    match (&write.obj, &write.key, &write.action) {
        (ObjectId::Root, Key::Map(key), OpType::Put(automerge::ScalarValue::Bytes(bytes)))
            if keyed(key).is_some() =>
        {
            Some(bytes)
        }
        _ => None,
    }
}

/// What an operation joining the change `doc` would commit now signs: the digest of its writes
/// so far ([`ChangeWrites`]).
///
/// # Errors
/// As [`writes_of`].
pub fn pending_writes(doc: &automerge::AutoCommit) -> Result<[u8; 32], String> {
    let mut committed = doc.clone();
    match committed
        .commit()
        .and_then(|_| committed.get_last_local_change())
    {
        Some(change) => Ok(writes_of(&change)?.all),
        None => Ok(*writes_hasher().finalize().as_bytes()),
    }
}

/// What [`writes_of`] digests in.
fn writes_hasher() -> blake3::Hasher {
    blake3::Hasher::new_derive_key("tilo membership operation writes v1")
}

/// Write `op` into `doc` under the key of its own id.
pub fn put_op(doc: &mut automerge::AutoCommit, op: &SignedMembershipOp) -> Result<OpId, String> {
    use automerge::transaction::Transactable as _;
    let id = op.id()?;
    doc.put(
        automerge::ROOT,
        op_key(id).as_str(),
        automerge::ScalarValue::Bytes(op.to_bytes()?),
    )
    .map_err(|error| error.to_string())?;
    Ok(id)
}
