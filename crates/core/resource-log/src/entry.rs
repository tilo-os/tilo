//! Entries: one invocation each, a clear signed envelope and a sealed body.

use serde::{Deserialize, Serialize};

use crate::action::Action;
use crate::id::{
    DeviceKey, Hash, LogId, MemberId, ResourceId, Signature, Signer, WorkspaceId, verify,
};
use crate::value::Value;

pub const VERSION: u8 = 1;
const ENVELOPE_LABEL: &str = "tilo resource-log entry envelope";
const APPROVAL_LABEL: &str = "tilo resource-log approval";

/// What anyone who stores or forwards an entry can check.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct Envelope {
    pub version: u8,
    pub workspace: WorkspaceId,
    pub log: LogId,
    pub device: DeviceKey,
    pub member: MemberId,
    /// When an agent acts, the person it acts for.
    pub acting_for: Option<MemberId>,
    /// The device's own count of entries in this log, from 1.
    pub seq: u64,
    pub body_hash: Hash,
    pub body_len: u32,
}

impl Envelope {
    pub fn bytes(&self) -> Vec<u8> {
        postcard::to_allocvec(self).unwrap_or_default()
    }
}

/// An entry as it is stored and sent.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct Entry {
    pub envelope: Envelope,
    pub signature: Signature,
    /// The sealed body.
    pub body: Vec<u8>,
}

impl Entry {
    /// The entry's id: the hash of its envelope.
    pub fn id(&self) -> Hash {
        Hash::of("tilo resource-log entry id", &self.envelope.bytes())
    }

    /// Whether the envelope is signed by its device and the sealed body is the one it
    /// names.
    pub fn is_signed(&self) -> bool {
        self.envelope.version == VERSION
            && verify(
                &self.envelope.device.0,
                ENVELOPE_LABEL,
                &self.envelope.bytes(),
                &self.signature,
            )
            && u32::try_from(self.body.len()).ok() == Some(self.envelope.body_len)
            && Hash::of("tilo resource-log body", &self.body) == self.envelope.body_hash
    }

    /// Opens and decodes the body.
    pub fn open(&self, sealer: &dyn Sealer) -> Option<Body> {
        let plain = sealer.open(&self.envelope, &self.body)?;
        postcard::from_bytes(&plain).ok()
    }

    /// Seals and signs a body.
    pub fn new(signer: &Signer, sealer: &dyn Sealer, head: EntryHead, body: &Body) -> Self {
        let mut envelope = Envelope {
            version: VERSION,
            workspace: head.workspace,
            log: head.log,
            device: signer.device(),
            member: head.member,
            acting_for: head.acting_for,
            seq: head.seq,
            body_hash: Hash::default(),
            body_len: 0,
        };
        let plain = postcard::to_allocvec(body).unwrap_or_default();
        let body_bytes = sealer.seal(&envelope, plain);
        envelope.body_hash = Hash::of("tilo resource-log body", &body_bytes);
        envelope.body_len = u32::try_from(body_bytes.len()).unwrap_or(u32::MAX);
        let signature = signer.sign(ENVELOPE_LABEL, &envelope.bytes());
        Self {
            envelope,
            signature,
            body: body_bytes,
        }
    }

    /// The bytes the entry takes on disk and on the wire.
    pub fn size(&self) -> usize {
        self.body.len().saturating_add(200)
    }
}

/// The envelope fields its author chooses.
#[derive(Clone, Copy, Debug)]
pub struct EntryHead {
    pub workspace: WorkspaceId,
    pub log: LogId,
    pub member: MemberId,
    pub acting_for: Option<MemberId>,
    pub seq: u64,
}

/// What only the log's readers see.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct Body {
    pub target: ResourceId,
    pub action: Action,
    /// The package version whose code runs a verb.
    pub package: Option<Hash>,
    /// The arguments, including everything that would differ on replay.
    pub args: Value,
    /// The first character id this entry's text inserts use.
    pub lamport: u64,
    /// The resources the action changes. A replay that changes another refuses it.
    pub touches: Vec<ResourceId>,
    /// When the grant says Ask: the asked person's device's approval.
    pub approval: Option<Approval>,
    pub task: Option<ResourceId>,
    pub gesture: Option<u64>,
}

impl Body {
    /// What an approval signs: the body without its approval, and who invokes it.
    pub fn approval_bytes(&self, workspace: WorkspaceId, log: LogId, member: MemberId) -> Vec<u8> {
        let mut without = self.clone();
        without.approval = None;
        without.touches = Vec::new();
        postcard::to_allocvec(&(workspace, log, member, without)).unwrap_or_default()
    }

    /// Approves this body for `member`'s invocation, signed by the asked person's device.
    pub fn approve(
        &mut self,
        approver: &Signer,
        workspace: WorkspaceId,
        log: LogId,
        member: MemberId,
    ) {
        let signature = approver.sign(APPROVAL_LABEL, &self.approval_bytes(workspace, log, member));
        self.approval = Some(Approval {
            device: approver.device(),
            signature,
        });
    }

    pub fn approval_valid(
        &self,
        workspace: WorkspaceId,
        log: LogId,
        member: MemberId,
    ) -> Option<DeviceKey> {
        let approval = self.approval?;
        verify(
            &approval.device.0,
            APPROVAL_LABEL,
            &self.approval_bytes(workspace, log, member),
            &approval.signature,
        )
        .then_some(approval.device)
    }
}

/// An asked person's yes.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct Approval {
    pub device: DeviceKey,
    pub signature: Signature,
}

/// Seals bodies under the log's reader group key. In Tilo this is `tilo-seal` with the key
/// group's key.
pub trait Sealer: Send + Sync {
    fn seal(&self, envelope: &Envelope, plain: Vec<u8>) -> Vec<u8>;
    fn open(&self, envelope: &Envelope, sealed: &[u8]) -> Option<Vec<u8>>;
}

/// Leaves bodies as they are: for tests and measurements, where sealing is not what is
/// measured.
pub struct Unsealed;

impl Sealer for Unsealed {
    fn seal(&self, _envelope: &Envelope, plain: Vec<u8>) -> Vec<u8> {
        plain
    }

    fn open(&self, _envelope: &Envelope, sealed: &[u8]) -> Option<Vec<u8>> {
        Some(sealed.to_vec())
    }
}
