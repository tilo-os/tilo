//! Exact canonical admission observations. These are not durable commit receipts.
use crate::ReceiveOutcome;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::Bound::Included;
mod resources;

pub const MAX_EXACT_ADMISSIONS: usize = 65_536;
pub const MAX_EXACT_ADMISSION_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdmissionError {
    WriterSelectionRequired,
    ConflictingSequence,
    ResourceLimit,
    /// The sealed history of the record the input writes has no room for it: a device holding
    /// the record's keys compacts it, and the input is taken then.
    HistoryFull,
    /// The input was refused by the workspace's rules: why, as its author is told it, and the
    /// refusing device's own words.
    Rejected {
        reason: neighbour_wire::RefusalReason,
        detail: String,
    },
    /// The workspace's rules refused a document change: the document it writes, the changes it
    /// carries and why, as a server's refusal of a change names them. Its author's session is
    /// told the same shape, and so is every device the change is sent to.
    ChangeRefused(Box<crate::ChangeRefused>),
    /// This device could not decide the input: its isolated Automerge worker
    /// crashed, overran its deadline or never started. That says nothing about
    /// the input, so it is no refusal of a write and leaves no verdict.
    Device(String),
    /// The writer's key signed two different changes under one sequence number: one device key
    /// running on two machines. Its changes are refused until the person re-adds one of them.
    CopiedDevice(CopiedDevice),
}

/// A device whose key runs on two machines, as a receiver found it: two different changes,
/// each signed by the key, under one sequence number. No receiver can tell the machines apart,
/// so it takes nothing more under the key until the person re-adds one of them with a ticket,
/// which gives that one a key of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopiedDevice {
    /// The device's key.
    pub device: [u8; 32],
    /// The device's name, as its certificate gives it.
    pub name: String,
}

impl std::fmt::Display for CopiedDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is running on two machines; its changes clash. Re-add one of them with a ticket",
            self.name
        )
    }
}
impl AdmissionError {
    /// Whether this device failed to decide the input, rather than the input
    /// being refused. A caller keeps no verdict and drops nothing on one.
    #[must_use]
    pub fn is_device_failure(&self) -> bool {
        matches!(self, Self::Device(_))
    }

    /// The input refused for `reason`, said in `detail`.
    pub fn rejected(reason: neighbour_wire::RefusalReason, detail: impl std::fmt::Display) -> Self {
        Self::Rejected {
            reason,
            detail: detail.to_string(),
        }
    }

    /// The input is not the shape the workspace admits: it does not decode, or what it says does
    /// not fit what it claims to be.
    pub fn malformed(detail: impl std::fmt::Display) -> Self {
        Self::rejected(neighbour_wire::RefusalReason::Malformed, detail)
    }

    /// The writer may not do this: the workspace's rules and the writer's role withhold it.
    pub fn forbidden(detail: impl std::fmt::Display) -> Self {
        Self::rejected(neighbour_wire::RefusalReason::Forbidden, detail)
    }

    /// Why the input was refused, as its author is told it.
    #[must_use]
    pub fn reason(&self) -> neighbour_wire::RefusalReason {
        use neighbour_wire::RefusalReason;
        match self {
            Self::WriterSelectionRequired => RefusalReason::Malformed,
            // Not for good: the key is taken again once the person re-adds one machine.
            Self::ConflictingSequence | Self::CopiedDevice(_) => RefusalReason::Conflict,
            Self::ResourceLimit | Self::HistoryFull => RefusalReason::Full,
            Self::Rejected { reason, .. } => *reason,
            Self::ChangeRefused(refused) => refused.reason_class(),
            Self::Device(_) => RefusalReason::Other,
        }
    }
}

impl From<crate::MembershipError> for AdmissionError {
    fn from(error: crate::MembershipError) -> Self {
        Self::rejected(error.refusal_reason(), error)
    }
}
impl std::fmt::Display for AdmissionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WriterSelectionRequired => {
                f.write_str("exact admission requires selecting exact admissions")
            }
            Self::ConflictingSequence => {
                f.write_str("signed operation conflicts with exact admitted sequence")
            }
            Self::ResourceLimit => f.write_str("exact admission index quota exceeded"),
            Self::HistoryFull => f.write_str(
                "sealed record history is full; a key holder must compact it \
                 (PeerPublication::draft_sealed_compaction)",
            ),
            Self::Rejected { detail, .. } => f.write_str(detail),
            Self::Device(reason) => f.write_str(reason),
            Self::ChangeRefused(refused) => f.write_str(&refused.reason),
            Self::CopiedDevice(copied) => copied.fmt(f),
        }
    }
}
impl std::error::Error for AdmissionError {}
impl From<tilo_automerge_isolate::Rejected> for AdmissionError {
    fn from(value: tilo_automerge_isolate::Rejected) -> Self {
        if value.refuses_input() {
            Self::malformed(value)
        } else {
            Self::Device(value.to_string())
        }
    }
}
impl From<crate::workspace::AdmissionFailure> for AdmissionError {
    fn from(value: crate::workspace::AdmissionFailure) -> Self {
        match value {
            crate::workspace::AdmissionFailure::Refused(refusal) => {
                Self::rejected(refusal.reason(), refusal)
            }
            crate::workspace::AdmissionFailure::Device(reason) => Self::Device(reason),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct AdmissionKey {
    pub workspace: String,
    pub app: String,
    pub record: String,
    pub author: [u8; 32],
    pub sequence: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentAdmission {
    pub(crate) key: AdmissionKey,
    pub(crate) operation_id: [u8; 32],
}
impl DocumentAdmission {
    pub fn workspace(&self) -> &str {
        &self.key.workspace
    }
    pub fn app(&self) -> &str {
        &self.key.app
    }
    pub fn record(&self) -> &str {
        &self.key.record
    }
    pub fn author(&self) -> [u8; 32] {
        self.key.author
    }
    pub fn sequence(&self) -> u64 {
        self.key.sequence
    }
    pub fn operation_id(&self) -> [u8; 32] {
        self.operation_id
    }
    pub(crate) fn from_op(
        workspace: &str,
        app: &str,
        record: &str,
        op: &collab_types::SignedOp,
    ) -> Result<Self, AdmissionError> {
        let bytes = collab_types::canonical_bytes(op).map_err(AdmissionError::malformed)?;
        Ok(Self {
            key: AdmissionKey {
                workspace: workspace.into(),
                app: app.into(),
                record: record.into(),
                author: *op.author.as_bytes(),
                sequence: op.seq,
            },
            operation_id: *blake3::hash(&bytes).as_bytes(),
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MissingPrerequisite {
    /// The workspace's rules: its members, roles and grants.
    Rules,
    Certificate,
    DocumentCheckpoint,
    CheckpointCoverage,
    CausalDependencies,
    PersistedMls,
    ExactHistoricalEvidence,
    /// The app surface the op names is not here yet: the op is decided
    /// once it is.
    AppSurface,
    /// An earlier write of the same author to the same record was let go
    /// unapplied: applied first, this one would leave that one behind for
    /// good, its sequence overtaken.
    EarlierWrite,
    /// Its author's device was removed and the cut of that removal is not
    /// here yet ([`crate::removals`]): whether the write is history is
    /// decided once it is.
    RemovalCut,
    /// The workspace itself: this device is still taking it in (joining it, or opening it as
    /// it starts), and decides the write once it holds it.
    Workspace,
    /// The writes to the other records of the action the write is one part of: the action's
    /// records change together, once all of them are here.
    ActionParts {
        /// The action's commit, by its id ([`collab_types::WorkspaceCommit::id`]).
        action: [u8; 32],
        /// The workspace the commit names.
        workspace: String,
    },
}
impl std::fmt::Display for MissingPrerequisite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Rules => "the workspace's rules",
            Self::Certificate => "its author's certificate",
            Self::DocumentCheckpoint => "its record's checkpoint",
            Self::CheckpointCoverage => "the governance covering its checkpoint",
            Self::CausalDependencies => "the changes it builds on",
            Self::PersistedMls => "its record's encryption state",
            Self::ExactHistoricalEvidence => "exact evidence of its earlier admission",
            Self::AppSurface => "its app surface",
            Self::EarlierWrite => "an earlier write of its author to its record",
            Self::RemovalCut => "the cut of its author's removal",
            Self::Workspace => "the workspace, which this device is still taking in",
            Self::ActionParts { action, workspace } => {
                return write!(
                    f,
                    "the rest of action {} of workspace {workspace}",
                    hex::encode(action)
                );
            }
        })
    }
}

/// An app message this device let go unapplied: what it was and what it
/// waited for. Never applied, so nothing of it entered the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DroppedInput {
    pub author: [u8; 32],
    pub app: String,
    pub record: String,
    pub sequence: u64,
    /// What it still waited for when it was let go; `None` when it can no
    /// longer be decided at all.
    pub waiting_for: Option<MissingPrerequisite>,
    pub reason: DropReason,
}

/// Why a held app message was let go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropReason {
    /// The workspace refuses it now, as any delivery of it would be.
    Refused(String),
    /// It writes a record outside the part of the workspace this device's own person holds, so
    /// the device keeps none of it.
    OutsidePart,
}

impl std::fmt::Display for DroppedInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} write {} of {}/{:?} ",
            hex::encode(&self.author[..4]),
            self.sequence,
            self.app,
            self.record
        )?;
        match &self.reason {
            DropReason::Refused(why) => write!(f, "is refused now: {why}"),
            DropReason::OutsidePart => {
                f.write_str("writes a record this device's own person does not read")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputDisposition {
    Accepted(DocumentAdmission),
    Duplicate(DocumentAdmission),
    RetryLater(MissingPrerequisite),
    MetadataOnly,
    UnsupportedFamily,
    /// The change writes a record outside the part of the workspace this device's own person
    /// holds: the device keeps none of it, whatever its sender offered and whoever wrote it.
    OutsidePart,
}
/// A message that waited in the prerequisite queue and was taken in with
/// the input a report is about: what it waited for came with that input.
#[derive(Clone, Debug)]
pub struct Released {
    /// The device that wrote it.
    pub author: [u8; 32],
    pub message: neighbour_wire::NeighbourMsg,
    /// Whether it came as retained history rather than live.
    pub retained: bool,
}
/// A held message decided again with the input a report is about that still
/// waits, and what it waits for now: what it waited for came, and it needs
/// something else besides.
#[derive(Clone, Debug)]
pub struct StillHeld {
    pub message: neighbour_wire::NeighbourMsg,
    pub waiting_for: MissingPrerequisite,
}
#[derive(Clone, Debug)]
pub struct AdmissionReport {
    pub(crate) primary: InputDisposition,
    pub(crate) settled: Vec<DocumentAdmission>,
    pub(crate) summary: ReceiveOutcome,
    /// The held messages taken in with this input, in the order they were.
    pub(crate) released: Vec<Released>,
    /// The held messages decided again with this input that still wait.
    pub(crate) still_held: Vec<StillHeld>,
}
impl AdmissionReport {
    pub fn primary(&self) -> &InputDisposition {
        &self.primary
    }
    pub fn settled(&self) -> &[DocumentAdmission] {
        &self.settled
    }
    /// The messages that waited for something this input brought, taken in
    /// with it: a reader of what was admitted reads these as well, or it
    /// misses writes that came before the ones they build on.
    pub fn released(&self) -> &[Released] {
        &self.released
    }
    pub fn summary(&self) -> &ReceiveOutcome {
        &self.summary
    }
    /// The held messages this input had decided again that still wait, with
    /// what each waits for now.
    pub fn still_held(&self) -> &[StillHeld] {
        &self.still_held
    }
    pub(crate) fn new(primary: InputDisposition, summary: ReceiveOutcome) -> Self {
        let settled = match &primary {
            InputDisposition::Accepted(op) => vec![op.clone()],
            _ => vec![],
        };
        Self {
            primary,
            settled,
            summary,
            released: Vec::new(),
            still_held: Vec::new(),
        }
    }
    /// What deciding the held `message` again took in: the message itself
    /// when it was accepted now, after whatever it released in turn.
    pub(crate) fn taken_in(
        &self,
        author: [u8; 32],
        message: neighbour_wire::NeighbourMsg,
        retained: bool,
    ) -> Vec<Released> {
        let mut taken = Vec::new();
        if matches!(self.primary, InputDisposition::Accepted(_)) {
            taken.push(Released {
                author,
                message,
                retained,
            });
        }
        taken.extend(self.released.iter().cloned());
        taken
    }
    pub(crate) fn metadata(summary: ReceiveOutcome) -> Self {
        Self::new(InputDisposition::MetadataOnly, summary)
    }
}
impl std::ops::Deref for AdmissionReport {
    type Target = ReceiveOutcome;
    fn deref(&self) -> &ReceiveOutcome {
        &self.summary
    }
}
impl std::ops::DerefMut for AdmissionReport {
    fn deref_mut(&mut self) -> &mut ReceiveOutcome {
        &mut self.summary
    }
}

/// One writer of one record: whose writes a compaction's mark covers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct WriterKey {
    pub workspace: String,
    pub app: String,
    pub record: String,
    pub author: [u8; 32],
}
impl WriterKey {
    fn of(key: &AdmissionKey) -> Self {
        Self {
            workspace: key.workspace.clone(),
            app: key.app.clone(),
            record: key.record.clone(),
            author: key.author,
        }
    }
    /// This writer's write at `sequence`.
    pub(crate) fn at(&self, sequence: u64) -> AdmissionKey {
        AdmissionKey {
            workspace: self.workspace.clone(),
            app: self.app.clone(),
            record: self.record.clone(),
            author: self.author,
            sequence,
        }
    }
}

/// Compact positive evidence only. Never evicted to meet a quota.
///
/// Every admission copies the peer it is decided in, and the index grows
/// with every write a workspace keeps: its settled entries are shared between
/// copies, so a copy costs the few entries since they last settled, not the
/// whole index. The settled entries are kept in runs, each shared, encoded and
/// digested once: settling the recent entries adds them as a run and merges it
/// with the runs no larger than it, so an entry is copied and encoded again a
/// few times over its life, never with every settling. A durable copy of the
/// index each governance change re-encodes only the entries since they last
/// settled, and the index is stored as its runs and its recent entries apart,
/// so whoever writes it to disk can tell the parts it already wrote by
/// pointer.
///
/// Once a compaction this peer admitted folds a record's writes into one
/// snapshot, their exact entries give way to one mark per writer: every
/// write of that writer at or below its mark is in the snapshot. A write a
/// mark covers is already decided, whatever its bytes, so it is ignored;
/// above the mark the evidence stays exact. The index then grows with the
/// writes since the last compaction and with the writers, not with every
/// write the workspace ever kept.
#[derive(Clone, Default)]
pub(crate) struct ExactAdmissions {
    /// The settled runs, oldest first: none empty, and no key in two of them.
    settled: Vec<std::sync::Arc<Settled>>,
    /// Entries since the last settling, none of them in a run.
    recent: BTreeMap<AdmissionKey, [u8; 32]>,
    entry_bytes: usize,
    /// The highest sequence of each writer a compaction folded away.
    marks: std::sync::Arc<BTreeMap<WriterKey, u64>>,
    mark_bytes: usize,
}
/// One settled run of an [`ExactAdmissions`] and, once asked for, its
/// encoding as one of the index's wire maps.
#[derive(Default)]
struct Settled {
    entries: BTreeMap<AdmissionKey, [u8; 32]>,
    encoded: std::sync::OnceLock<std::sync::Arc<[u8]>>,
    /// The length and digest of that encoding, once a durable hash asked: taken once per
    /// run, not on every commit.
    digest: std::sync::OnceLock<crate::state::StretchDigest>,
}
impl Clone for Settled {
    /// A copy is only ever made to be changed: it starts unencoded.
    fn clone(&self) -> Self {
        Self::of(self.entries.clone())
    }
}
impl std::ops::Deref for Settled {
    type Target = BTreeMap<AdmissionKey, [u8; 32]>;
    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}
impl Settled {
    fn of(entries: BTreeMap<AdmissionKey, [u8; 32]>) -> Self {
        Self {
            entries,
            encoded: std::sync::OnceLock::new(),
            digest: std::sync::OnceLock::new(),
        }
    }
    /// The run's wire map, encoded once.
    fn encoded(&self) -> Result<std::sync::Arc<[u8]>, AdmissionError> {
        if let Some(encoded) = self.encoded.get() {
            return Ok(encoded.clone());
        }
        let encoded: std::sync::Arc<[u8]> = postcard::to_allocvec(&self.entries)
            .map_err(AdmissionError::malformed)?
            .into();
        Ok(self.encoded.get_or_init(|| encoded).clone())
    }
    /// The length and digest of the run's wire map, taken once.
    fn digest(&self) -> Result<crate::state::StretchDigest, AdmissionError> {
        if let Some(digest) = self.digest.get() {
            return Ok(*digest);
        }
        let digest = |bytes: &[u8]| {
            (
                u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                *blake3::hash(bytes).as_bytes(),
            )
        };
        let taken = match self.encoded.get() {
            Some(encoded) => digest(encoded),
            None => {
                digest(&postcard::to_allocvec(&self.entries).map_err(AdmissionError::malformed)?)
            }
        };
        Ok(*self.digest.get_or_init(|| taken))
    }
}

/// An index encoded in parts ([`ExactAdmissions::encode_parts`]): the count of its runs, each
/// run's wire map, shared and encoded once, then its recent entries and marks.
pub(crate) struct IndexParts<Run> {
    pub(crate) runs_count: Vec<u8>,
    pub(crate) runs: Vec<Run>,
    pub(crate) rest: Vec<u8>,
}
impl<Run> IndexParts<Run> {
    /// The encoded length of the whole index, `run_len` measuring a run.
    pub(crate) fn len(&self, run_len: impl Fn(&Run) -> u64) -> u64 {
        let small = u64::try_from(self.runs_count.len().saturating_add(self.rest.len()))
            .unwrap_or(u64::MAX);
        self.runs
            .iter()
            .map(run_len)
            .fold(small, u64::saturating_add)
    }
}

/// An index of the layout before runs (durable layouts before 25): its settled entries as one
/// map, then its recent entries and marks, as this build's layout reads it. One run of the
/// settled entries when there are any, none when there are none; the rest is the same bytes.
pub(crate) fn index_of_one_settled_map(bytes: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    // A map's first byte is its entry count's: zero only for an empty one.
    if bytes.first() == Some(&0) {
        return bytes.into();
    }
    let mut runs = Vec::with_capacity(bytes.len().saturating_add(1));
    runs.push(1);
    runs.extend_from_slice(bytes);
    runs.into()
}

/// One entry of an index: the write's key and the hash of its bytes.
pub(crate) type Entry<'a> = (&'a AdmissionKey, &'a [u8; 32]);

/// Entries an index keeps apart before it settles them. Every write copies them with the state
/// it is checked on and keeps them again with its own change, so they stay few; an entry is
/// merged into a larger run only each time the entries settled after it double.
const RECENT_ADMISSIONS: usize = 32;
fn count_bytes(mut count: usize) -> usize {
    let mut bytes = 1usize;
    while count >= 128 {
        count >>= 7;
        // At most ten iterations for a usize.
        bytes = bytes.saturating_add(1);
    }
    bytes
}
impl ExactAdmissions {
    pub(crate) fn get(&self, key: &AdmissionKey) -> Option<&[u8; 32]> {
        self.recent
            .get(key)
            .or_else(|| self.settled.iter().rev().find_map(|run| run.get(key)))
    }
    /// Whether a compaction this index took in already folded the write
    /// `key` names: it is decided, and nothing about it is kept exactly.
    pub(crate) fn covers(&self, key: &AdmissionKey) -> bool {
        self.marks
            .get(&WriterKey::of(key))
            .is_some_and(|mark| key.sequence <= *mark)
    }
    /// The highest sequence of the writer of `key` a compaction folded, if any.
    pub(crate) fn mark(&self, key: &AdmissionKey) -> Option<u64> {
        self.marks.get(&WriterKey::of(key)).copied()
    }
    pub(crate) fn len(&self) -> usize {
        self.settled
            .iter()
            .map(|run| run.len())
            .fold(self.recent.len(), usize::saturating_add)
    }
    /// Every entry, in key order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&AdmissionKey, &[u8; 32])> {
        let mut maps: Vec<_> = self
            .settled
            .iter()
            .map(|run| run.entries.iter().peekable())
            .chain(std::iter::once(self.recent.iter().peekable()))
            .collect();
        std::iter::from_fn(move || {
            let next = maps
                .iter_mut()
                .enumerate()
                .filter_map(|(at, map)| map.peek().map(|&(key, _)| (at, key)))
                .min_by(|a, b| a.1.cmp(b.1))?
                .0;
            maps.get_mut(next)?.next()
        })
    }
    /// Every writer's mark, in key order.
    pub(crate) fn marks(&self) -> impl Iterator<Item = (&WriterKey, u64)> {
        self.marks.iter().map(|(writer, mark)| (writer, *mark))
    }

    /// The entries of `app`'s record `record` in `workspace`, across the settled runs and the
    /// recent ones. A record's history is checked to cover its own writes, never the
    /// workspace's: a key orders by route before its writer, so each run answers a record's
    /// entries from a range, and a write in a workspace of many records costs them, not every
    /// admission the workspace holds.
    pub(crate) fn of_route<'a>(
        &'a self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> impl Iterator<Item = (&'a AdmissionKey, &'a [u8; 32])> + 'a {
        let bound = |author: [u8; 32], sequence: u64| AdmissionKey {
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            record: record.to_owned(),
            author,
            sequence,
        };
        let first = bound([0; 32], 0);
        let last = bound([u8::MAX; 32], u64::MAX);
        let runs = self.settled.iter().flat_map({
            let first = first.clone();
            let last = last.clone();
            move |run| {
                run.entries
                    .range((Included(first.clone()), Included(last.clone())))
            }
        });
        runs.chain(self.recent.range((Included(first), Included(last))))
    }
    /// Add an entry `check` measured as `bytes`, settling the recent ones
    /// once there are enough of them.
    pub(super) fn add(&mut self, key: AdmissionKey, operation_id: [u8; 32], bytes: usize) {
        self.recent.insert(key, operation_id);
        // `check` bounded the new total by MAX_EXACT_ADMISSION_BYTES.
        self.entry_bytes = self.entry_bytes.saturating_add(bytes);
        if self.recent.len() >= RECENT_ADMISSIONS {
            self.settle();
        }
    }
    /// Settle the recent entries as a run, merged with each newest run no larger than it: the
    /// runs halve in size from the oldest, so there are few of them, and an entry is merged
    /// again only when the entries settled after it outgrow it.
    fn settle(&mut self) {
        let mut run = std::mem::take(&mut self.recent);
        while self
            .settled
            .last()
            .is_some_and(|last| last.len() <= run.len())
        {
            let Some(last) = self.settled.pop() else {
                break;
            };
            let mut entries = std::sync::Arc::try_unwrap(last)
                .map_or_else(|shared| shared.entries.clone(), |owned| owned.entries);
            if entries.len() < run.len() {
                std::mem::swap(&mut entries, &mut run);
            }
            entries.append(&mut run);
            run = entries;
        }
        if !run.is_empty() {
            self.settled.push(std::sync::Arc::new(Settled::of(run)));
        }
    }
    /// The run that holds `key`, if one does.
    fn run_of(&self, key: &AdmissionKey) -> Option<usize> {
        self.settled.iter().rposition(|run| run.contains_key(key))
    }
    /// Take the entry of `key` out of the recent entries or the run that holds it, dropping a
    /// run it empties. Whether there was one.
    fn remove(&mut self, key: &AdmissionKey) -> bool {
        if self.recent.remove(key).is_some() {
            return true;
        }
        let Some(at) = self.run_of(key) else {
            return false;
        };
        let Some(run) = self.run_mut(at) else {
            return false;
        };
        run.remove(key);
        if run.is_empty() {
            self.settled.remove(at);
        }
        true
    }
    /// Name the write `key` admitted by `to`, the hash of its bytes as this build writes them,
    /// where the index names it by `from`, the hash of the bytes an earlier build kept it as.
    pub(crate) fn moved(&mut self, key: &AdmissionKey, from: &[u8; 32], to: [u8; 32]) {
        if let Some(id) = self.recent.get_mut(key) {
            if id == from {
                *id = to;
            }
            return;
        }
        let Some(at) = self.run_of(key) else {
            return;
        };
        if self.settled.get(at).and_then(|run| run.get(key)) == Some(from)
            && let Some(run) = self.run_mut(at)
        {
            run.insert(key.clone(), to);
        }
    }
    /// Take the entry of `key` out: the write it admitted was withdrawn.
    pub(crate) fn withdraw(&mut self, key: &AdmissionKey) -> Result<(), AdmissionError> {
        let Some(operation_id) = self.get(key).copied() else {
            return Ok(());
        };
        let bytes = resources::entry_bytes(&DocumentAdmission {
            key: key.clone(),
            operation_id,
        })?;
        self.remove(key);
        self.entry_bytes = self.entry_bytes.saturating_sub(bytes);
        Ok(())
    }
    /// Start a run the wire index holds, for [`Self::add_decoded`] to fill.
    fn start_run(&mut self) {
        self.settled.push(std::sync::Arc::default());
    }
    /// Whether the run [`Self::start_run`] started last holds no entry.
    fn last_run_empty(&self) -> bool {
        self.settled.last().is_some_and(|run| run.is_empty())
    }
    /// Add a decoded entry `check` measured as `bytes` to the run started last or to the recent
    /// entries, as the wire index placed it.
    fn add_decoded(
        &mut self,
        settled: bool,
        key: AdmissionKey,
        operation_id: [u8; 32],
        bytes: usize,
    ) {
        let last = self.settled.len().checked_sub(1);
        match last.filter(|_| settled).and_then(|at| self.run_mut(at)) {
            Some(run) => {
                run.insert(key, operation_id);
            }
            None => {
                self.recent.insert(key, operation_id);
            }
        }
        self.entry_bytes = self.entry_bytes.saturating_add(bytes);
    }
    /// A compaction of `record` of `app` folded every write of each listed
    /// author up to its sequence: their exact entries become that author's
    /// mark. Marks only ever rise.
    ///
    /// # Errors
    ///
    /// [`AdmissionError::ResourceLimit`] if the marks would not fit the
    /// index; it is unchanged then.
    pub(crate) fn cover(
        &mut self,
        (workspace, app, record): (&str, &str, &str),
        covers: impl IntoIterator<Item = ([u8; 32], u64)>,
    ) -> Result<(), AdmissionError> {
        let mut next = self.clone();
        for (author, sequence) in covers {
            let writer = WriterKey {
                workspace: workspace.into(),
                app: app.into(),
                record: record.into(),
                author,
            };
            let prior = next.marks.get(&writer).copied();
            if prior.is_some_and(|mark| mark >= sequence) {
                continue;
            }
            let key = |sequence| AdmissionKey {
                workspace: workspace.into(),
                app: app.into(),
                record: record.into(),
                author,
                sequence,
            };
            let range = key(0)..=key(sequence);
            let folded: Vec<(AdmissionKey, [u8; 32])> = next
                .settled
                .iter()
                .flat_map(|run| run.range(range.clone()))
                .chain(next.recent.range(range.clone()))
                .map(|(key, id)| (key.clone(), *id))
                .collect();
            for (key, operation_id) in folded {
                let bytes = resources::entry_bytes(&DocumentAdmission {
                    key: key.clone(),
                    operation_id,
                })?;
                next.remove(&key);
                next.entry_bytes = next.entry_bytes.saturating_sub(bytes);
            }
            if let Some(mark) = prior {
                next.mark_bytes = next
                    .mark_bytes
                    .saturating_sub(resources::mark_bytes(&writer, mark)?);
            }
            next.mark_bytes = next
                .mark_bytes
                .saturating_add(resources::mark_bytes(&writer, sequence)?);
            std::sync::Arc::make_mut(&mut next.marks).insert(writer, sequence);
        }
        if next.marks.len() > MAX_EXACT_ADMISSIONS
            || next.total_bytes(0, 0) > MAX_EXACT_ADMISSION_BYTES
        {
            return Err(AdmissionError::ResourceLimit);
        }
        *self = next;
        Ok(())
    }
    /// The run at `at` to change: no longer shared, and unencoded.
    fn run_mut(&mut self, at: usize) -> Option<&mut BTreeMap<AdmissionKey, [u8; 32]>> {
        let run = std::sync::Arc::make_mut(self.settled.get_mut(at)?);
        run.encoded = std::sync::OnceLock::new();
        run.digest = std::sync::OnceLock::new();
        Some(&mut run.entries)
    }
    /// What `self` and `before` hold beyond the runs and marks they share, when they share their
    /// marks: `before`'s entries beyond them, then `self`'s. A copy shares every run until it
    /// settles, and a settling merges only the newest, smallest runs, so these are the few
    /// entries since rather than the whole index.
    pub(crate) fn beyond_shared<'a>(
        &'a self,
        before: &'a Self,
    ) -> Option<(
        impl Iterator<Item = Entry<'a>>,
        impl Iterator<Item = Entry<'a>>,
    )> {
        if !std::sync::Arc::ptr_eq(&self.marks, &before.marks) {
            return None;
        }
        let shared = self
            .settled
            .iter()
            .zip(&before.settled)
            .take_while(|(mine, theirs)| std::sync::Arc::ptr_eq(mine, theirs))
            .count();
        let beyond = |index: &'a Self| {
            index
                .settled
                .iter()
                .skip(shared)
                .flat_map(|run| run.entries.iter())
                .chain(index.recent.iter())
        };
        Some((beyond(before), beyond(self)))
    }
    /// Whether the index holds more than half of what it may: its sealed
    /// records' histories are then worth compacting, which folds their
    /// entries into marks.
    pub(crate) fn pressed(&self) -> bool {
        self.len() > MAX_EXACT_ADMISSIONS / 2
            || self.total_bytes(0, 0) > MAX_EXACT_ADMISSION_BYTES / 2
    }
    /// The encoded size with `more` entries of `bytes` in all added, at most.
    fn total_bytes(&self, more: usize, bytes: usize) -> usize {
        // A count for each run, one a settling may add, and the recent entries, each at most
        // the whole's, and the count of runs.
        let maps = self.settled.len().saturating_add(2);
        self.entry_bytes
            .saturating_add(bytes)
            .saturating_add(count_bytes(self.len().saturating_add(more)).saturating_mul(maps))
            .saturating_add(count_bytes(maps))
            .saturating_add(self.mark_bytes)
            .saturating_add(count_bytes(self.marks.len()))
    }
    /// The canonical index: its runs, oldest first (none empty), its recent
    /// entries (each map in key order, no key in two), then its marks.
    pub(super) fn serialize_index<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeTuple as _;
        let runs: Vec<&BTreeMap<AdmissionKey, [u8; 32]>> =
            self.settled.iter().map(|run| &run.entries).collect();
        let mut tuple = serializer.serialize_tuple(3)?;
        tuple.serialize_element(&runs)?;
        tuple.serialize_element(&self.recent)?;
        tuple.serialize_element(&*self.marks)?;
        tuple.end()
    }
    /// Install decoded `marks`: none of the index's entries may be one they
    /// cover, and they must fit beside the entries.
    pub(super) fn with_marks(
        mut self,
        marks: BTreeMap<WriterKey, u64>,
    ) -> Result<Self, AdmissionError> {
        if marks.len() > MAX_EXACT_ADMISSIONS {
            return Err(AdmissionError::ResourceLimit);
        }
        let mut bytes = 0usize;
        for (writer, mark) in &marks {
            bytes = bytes.saturating_add(resources::mark_bytes(writer, *mark)?);
        }
        self.marks = std::sync::Arc::new(marks);
        self.mark_bytes = bytes;
        if self.iter().any(|(key, _)| self.covers(key)) {
            return Err(AdmissionError::rejected(
                neighbour_wire::RefusalReason::Conflict,
                "exact admission entry at or below its writer's mark",
            ));
        }
        if self.total_bytes(0, 0) > MAX_EXACT_ADMISSION_BYTES {
            return Err(AdmissionError::ResourceLimit);
        }
        Ok(self)
    }
    pub(crate) fn check(&self, op: &DocumentAdmission) -> Result<usize, AdmissionError> {
        if let Some(prior) = self.get(&op.key) {
            return if prior == &op.operation_id {
                Ok(0)
            } else {
                Err(AdmissionError::ConflictingSequence)
            };
        }
        // Folded into a snapshot this peer holds: already decided.
        if self.covers(&op.key) {
            return Ok(0);
        }
        if self.len() >= MAX_EXACT_ADMISSIONS {
            return Err(AdmissionError::ResourceLimit);
        }
        // Bound string lengths before counting the unchanged canonical key.
        let names = op
            .workspace()
            .len()
            .saturating_add(op.app().len())
            .saturating_add(op.record().len());
        if names > MAX_EXACT_ADMISSION_BYTES {
            return Err(AdmissionError::ResourceLimit);
        }
        let bytes = resources::entry_bytes(op)?;
        if self.total_bytes(1, bytes) > MAX_EXACT_ADMISSION_BYTES {
            return Err(AdmissionError::ResourceLimit);
        }
        Ok(bytes)
    }
    pub(crate) fn insert(&mut self, op: &DocumentAdmission) -> Result<(), AdmissionError> {
        let bytes = self.check(op)?;
        if bytes != 0 {
            self.add(op.key.clone(), op.operation_id, bytes);
        }
        Ok(())
    }
    pub(crate) fn encode(&self) -> Result<Vec<u8>, AdmissionError> {
        let parts = self.encode_parts()?;
        let mut bytes = Vec::with_capacity(
            usize::try_from(parts.len(|run| u64::try_from(run.len()).unwrap_or(u64::MAX)))
                .unwrap_or(0),
        );
        bytes.extend_from_slice(&parts.runs_count);
        for run in &parts.runs {
            bytes.extend_from_slice(run);
        }
        bytes.extend_from_slice(&parts.rest);
        Ok(bytes)
    }
    /// The count of runs and the recent entries and marks, encoded, checked to fit beside
    /// runs whose encodings take `runs` bytes.
    fn small_parts(&self, runs: u64) -> Result<(Vec<u8>, Vec<u8>), AdmissionError> {
        let rejected = |e: postcard::Error| AdmissionError::malformed(e);
        let count = postcard::to_allocvec(&self.settled.len()).map_err(rejected)?;
        let rest = postcard::to_allocvec(&(&self.recent, &*self.marks)).map_err(rejected)?;
        if usize::try_from(runs)
            .unwrap_or(usize::MAX)
            .saturating_add(count.len())
            .saturating_add(rest.len())
            > MAX_EXACT_ADMISSION_BYTES
        {
            return Err(AdmissionError::ResourceLimit);
        }
        Ok((count, rest))
    }
    /// [`Self::encode_parts`] without keeping the runs, which are the bulk: their lengths and
    /// digests, and the other parts' bytes. What a durable hash folds in on a session that
    /// stores nothing.
    pub(crate) fn digested_parts(
        &self,
    ) -> Result<IndexParts<crate::state::StretchDigest>, AdmissionError> {
        let runs = self
            .settled
            .iter()
            .map(|run| run.digest())
            .collect::<Result<Vec<_>, _>>()?;
        let total = runs.iter().map(|run| run.0).fold(0, u64::saturating_add);
        let (runs_count, rest) = self.small_parts(total)?;
        Ok(IndexParts {
            runs_count,
            runs,
            rest,
        })
    }
    /// [`Self::encode`] in parts: the count of runs, each run, shared and encoded once, then
    /// the rest.
    pub(crate) fn encode_parts(&self) -> Result<IndexParts<std::sync::Arc<[u8]>>, AdmissionError> {
        let runs = self
            .settled
            .iter()
            .map(|run| run.encoded())
            .collect::<Result<Vec<_>, _>>()?;
        let total = runs
            .iter()
            .map(|run| u64::try_from(run.len()).unwrap_or(u64::MAX))
            .fold(0, u64::saturating_add);
        let (runs_count, rest) = self.small_parts(total)?;
        Ok(IndexParts {
            runs_count,
            runs,
            rest,
        })
    }
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, AdmissionError> {
        resources::decode_index(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_files::native::migration::assert_golden_bytes;

    fn admission(author: u8, sequence: u64, id: u8) -> DocumentAdmission {
        DocumentAdmission {
            key: AdmissionKey {
                workspace: "workspace".into(),
                app: "so.tilo.chat".into(),
                record: "lounge".into(),
                author: [author; 32],
                sequence,
            },
            operation_id: [id; 32],
        }
    }

    /// The index this build writes: one run of one admission it settled, one
    /// it saw recently, and how far it has read one writer. Kept in hex so the
    /// layout stays the one devices already hold; a field added, removed or
    /// reordered changes these bytes.
    const KEPT: &str = "010109776f726b73706163650c736f2e74696c6f2e63686174066c6f756e676501010101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010101010109776f726b73706163650c736f2e74696c6f2e63686174066c6f756e676502020202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020109776f726b73706163650c736f2e74696c6f2e63686174066c6f756e6765090909090909090909090909090909090909090909090909090909090909090905";

    fn kept_index() -> ExactAdmissions {
        let mut index = ExactAdmissions::default();
        index
            .settled
            .push(std::sync::Arc::new(Settled::of(BTreeMap::from([(
                admission(1, 1, 1).key,
                [1; 32],
            )]))));
        index.recent.insert(admission(2, 2, 2).key, [2; 32]);
        std::sync::Arc::make_mut(&mut index.marks).insert(
            WriterKey {
                workspace: "workspace".into(),
                app: "so.tilo.chat".into(),
                record: "lounge".into(),
                author: [9; 32],
            },
            5,
        );
        index
    }

    tilo_test_env::scenario! {
        fn the_admission_index_keeps_one_exact_ordered_encoding;

        phase the_admission_index_kept_here_reads_and_writes_as_it_is;
        {
            assert_golden_bytes(
                "a peer's admission index",
                &hex::decode(KEPT).unwrap(),
                |bytes| {
                    let index = ExactAdmissions::decode(bytes).unwrap();
                    assert_eq!(index.len(), 2);
                    assert_eq!(index.get(&admission(1, 1, 1).key), Some(&[1; 32]));
                    assert_eq!(index.get(&admission(2, 2, 2).key), Some(&[2; 32]));
                    assert!(index.covers(&admission(9, 5, 3).key));
                    assert!(!index.covers(&admission(9, 6, 4).key));
                },
                || kept_index().encode().unwrap(),
            );
        }

        phase delivery_admission_index_bounds_and_duplicate_decode_are_fail_closed;
        {
            let fact = DocumentAdmission {
                key: AdmissionKey {
                    workspace: String::new(),
                    app: String::new(),
                    record: "x".repeat(MAX_EXACT_ADMISSION_BYTES - 100),
                    author: [0; 32],
                    sequence: 0,
                },
                operation_id: [1; 32],
            };
            let mut index = ExactAdmissions::default();
            index.insert(&fact).unwrap();
            let before = index.encode().unwrap();
            let mut second = fact.clone();
            second.key.record = "different".into();
            assert_eq!(index.insert(&second), Err(AdmissionError::ResourceLimit));
            assert_eq!(index.encode().unwrap(), before);
            assert!(
                ExactAdmissions::decode(&[0x81, 0x80, 0x04]).is_err(),
                "65537 entries refused before reading any key"
            );
            assert!(
                ExactAdmissions::decode(&[0, 0, 1]).is_err(),
                "trailing data refused"
            );
            let mut duplicate = vec![2];
            let row = postcard::to_allocvec(&(&second.key, second.operation_id)).unwrap();
            duplicate.extend(&row);
            duplicate.extend(&row);
            duplicate.push(0);
            assert!(ExactAdmissions::decode(&duplicate).is_err());
            assert!(ExactAdmissions::decode(&vec![0; MAX_EXACT_ADMISSION_BYTES + 1]).is_err());
        }

        phase a_cover_folds_entries_into_a_mark_that_only_rises;
        // A compaction's cover turns a writer's folded entries into one mark:
        // below it every write is decided, above it evidence stays exact, and
        // the encoded index refuses an entry its mark covers.
        {
            let admission = |author: u8, sequence: u64, id: u8| DocumentAdmission {
                key: AdmissionKey {
                    workspace: "workspace".into(),
                    app: "app".into(),
                    record: "record".into(),
                    author: [author; 32],
                    sequence,
                },
                operation_id: [id; 32],
            };
            let mut index = ExactAdmissions::default();
            for sequence in 1..=600 {
                index.insert(&admission(1, sequence, 1)).unwrap();
                index.insert(&admission(2, sequence, 1)).unwrap();
            }
            let full = index.encode().unwrap().len();
            index
                .cover(("workspace", "app", "record"), [([1; 32], 500)])
                .unwrap();
            assert_eq!(index.len(), 700);
            assert!(index.encode().unwrap().len() < full);
            assert!(index.covers(&admission(1, 500, 9).key));
            assert!(!index.covers(&admission(1, 501, 1).key));
            assert!(!index.covers(&admission(2, 1, 1).key));
            // Folded: any bytes at a covered sequence are already decided.
            assert_eq!(index.check(&admission(1, 7, 9)), Ok(0));
            // Above the mark: a different write at a held sequence conflicts.
            assert_eq!(
                index.check(&admission(1, 501, 9)),
                Err(AdmissionError::ConflictingSequence)
            );
            let before = index.encode().unwrap();
            index
                .cover(("workspace", "app", "record"), [([1; 32], 10)])
                .unwrap();
            assert_eq!(index.encode().unwrap(), before);
            let decoded = ExactAdmissions::decode(&before).unwrap();
            assert_eq!(decoded.encode().unwrap(), before);
            assert_eq!(decoded.marks().count(), 1);

            // An index holding an entry its own mark covers is not canonical.
            let mut entries: BTreeMap<_, _> = index.iter().map(|(k, v)| (k.clone(), *v)).collect();
            entries.insert(admission(1, 3, 1).key, [1; 32]);
            let marks: BTreeMap<_, _> = index.marks().map(|(k, v)| (k.clone(), v)).collect();
            let forged =
                postcard::to_allocvec(&(entries, BTreeMap::<AdmissionKey, [u8; 32]>::new(), marks))
                    .unwrap();
            assert!(ExactAdmissions::decode(&forged).is_err());
        }

        phase a_copy_shares_settled_admissions_and_encodes_one_ordered_index;
        // Copies share the settled runs; the index still reads as one map in
        // key order, encodes each run and its recent entries apart, and
        // decodes back to the same bytes.
        {
            let admission = |sequence: u64| DocumentAdmission {
                key: AdmissionKey {
                    workspace: "workspace".into(),
                    app: "app".into(),
                    record: "record".into(),
                    author: [u8::try_from(sequence % 7).unwrap(); 32],
                    sequence,
                },
                operation_id: [1; 32],
            };
            let mut index = ExactAdmissions::default();
            // Out of key order, past three settlings.
            for sequence in (0..3 * RECENT_ADMISSIONS as u64 + 20).rev() {
                index.insert(&admission(sequence)).unwrap();
            }
            let copy = index.clone();
            assert!(copy.beyond_shared(&index).is_some_and(|(before, after)| {
                before.count() == index.recent.len() && after.count() == copy.recent.len()
            }));
            assert!(copy.recent.len() < RECENT_ADMISSIONS);
            let keys: Vec<_> = index.iter().map(|(key, _)| key.clone()).collect();
            let mut sorted = keys.clone();
            sorted.sort();
            assert_eq!(keys, sorted);
            assert_eq!(keys.len(), 3 * RECENT_ADMISSIONS + 20);
            let bytes = index.encode().unwrap();
            let runs: Vec<_> = index.settled.iter().map(|run| &run.entries).collect();
            let marks = BTreeMap::<WriterKey, u64>::new();
            assert_eq!(
                bytes,
                postcard::to_allocvec(&(runs, &index.recent, marks)).unwrap()
            );
            let decoded = ExactAdmissions::decode(&bytes).unwrap();
            assert_eq!(decoded.encode().unwrap(), bytes);
            assert_eq!(decoded.recent.len(), index.recent.len());
            assert_eq!(decoded.settled.len(), index.settled.len());

            // Each run is encoded once and shared by every copy until a
            // settling merges it.
            let parts = index.encode_parts().unwrap();
            let again = copy.encode_parts().unwrap();
            assert_eq!(parts.runs.len(), 2, "three settlings are a run of two and a run of one");
            for (run, shared) in parts.runs.iter().zip(&again.runs) {
                assert!(std::sync::Arc::ptr_eq(run, shared));
            }
            let mut grown = copy;
            for sequence in 1000..1000 + RECENT_ADMISSIONS as u64 {
                grown.insert(&admission(sequence)).unwrap();
            }
            // The new run merged with the run of one settling, and then with the run of two: one run.
            let resettled = grown.encode_parts().unwrap();
            assert_eq!(resettled.runs.len(), 1);
            assert!(!std::sync::Arc::ptr_eq(&parts.runs[0], &resettled.runs[0]));
            let (before, after) = grown.beyond_shared(&index).unwrap();
            assert_eq!(before.count(), index.len(), "no run is shared after a merge of all");
            assert_eq!(after.count(), grown.len());
            assert_eq!(
                ExactAdmissions::decode(&grown.encode().unwrap())
                    .unwrap()
                    .len(),
                grown.len()
            );
        }

        phase a_routes_entries_are_answered_apart_from_the_workspaces;
        // A record's entries are answered from the settled runs and the recent ones, and no
        // other route's are read: what a write in a workspace of many records costs.
        {
            let admission = |app: &str, record: &str, sequence: u64| DocumentAdmission {
                key: AdmissionKey {
                    workspace: "workspace".into(),
                    app: app.into(),
                    record: record.into(),
                    author: [1; 32],
                    sequence,
                },
                operation_id: [3; 32],
            };
            let mut index = ExactAdmissions::default();
            let entries = RECENT_ADMISSIONS as u64 + 5;
            for sequence in 0..entries {
                index.insert(&admission("asked", "record", sequence)).unwrap();
                index.insert(&admission("other", "record", sequence)).unwrap();
                index.insert(&admission("asked", "other", sequence)).unwrap();
            }
            let mut answered: Vec<u64> = index
                .of_route("workspace", "asked", "record")
                .map(|(key, _)| key.sequence)
                .collect();
            answered.sort_unstable();
            assert_eq!(answered, (0..entries).collect::<Vec<_>>());
            assert_eq!(index.of_route("workspace", "asked", "absent").count(), 0);
        }

        phase a_settling_merges_only_runs_no_larger_than_the_new_one;
        // Settling the recent entries copies only the newest, smallest runs:
        // the oldest run, the bulk of the index, stays shared and encoded
        // until the entries after it outgrow it.
        {
            let admission = |sequence: u64| DocumentAdmission {
                key: AdmissionKey {
                    workspace: "workspace".into(),
                    app: "app".into(),
                    record: "record".into(),
                    author: [1; 32],
                    sequence,
                },
                operation_id: [2; 32],
            };
            let mut index = ExactAdmissions::default();
            let mut sequence = 0;
            for _ in 0..40 * RECENT_ADMISSIONS {
                sequence += 1;
                index.insert(&admission(sequence)).unwrap();
            }
            // 40 runs' worth of entries: runs of 32, then 8.
            let sizes: Vec<usize> = index.settled.iter().map(|run| run.len()).collect();
            assert_eq!(sizes, [32 * RECENT_ADMISSIONS, 8 * RECENT_ADMISSIONS]);
            let oldest = index.encode_parts().unwrap().runs[0].clone();
            let mut merged = 0;
            for _ in 0..20 {
                let before = index.clone();
                for _ in 0..RECENT_ADMISSIONS {
                    sequence += 1;
                    index.insert(&admission(sequence)).unwrap();
                }
                let (_, beyond) = index.beyond_shared(&before).unwrap();
                merged += beyond.count();
                assert!(std::sync::Arc::ptr_eq(&index.encode_parts().unwrap().runs[0], &oldest));
            }
            assert!(
                merged < 20 * 4 * RECENT_ADMISSIONS,
                "settling 20 times copies a few runs each time, not the index: {merged}"
            );
            // A withdrawal from a run leaves the other runs shared, and a run it empties goes.
            let before = index.clone();
            index.withdraw(&admission(1).key).unwrap();
            assert!(std::sync::Arc::ptr_eq(&index.settled[1], &before.settled[1]));
            assert_eq!(index.len(), before.len() - 1);
            let bytes = index.encode().unwrap();
            assert_eq!(ExactAdmissions::decode(&bytes).unwrap().encode().unwrap(), bytes);
            // An empty run is not canonical.
            let empty = BTreeMap::<AdmissionKey, [u8; 32]>::new();
            let forged = postcard::to_allocvec(&(
                vec![&empty],
                &empty,
                BTreeMap::<WriterKey, u64>::new(),
            ))
            .unwrap();
            assert!(ExactAdmissions::decode(&forged).is_err());
            // The index as layouts before runs kept it reads as one run.
            let mut one = ExactAdmissions::default();
            for sequence in 1..=RECENT_ADMISSIONS as u64 + 3 {
                one.insert(&admission(sequence)).unwrap();
            }
            let kept_before = postcard::to_allocvec(&(
                &one.settled[0].entries,
                &one.recent,
                BTreeMap::<WriterKey, u64>::new(),
            ))
            .unwrap();
            assert_eq!(
                index_of_one_settled_map(&kept_before).as_ref(),
                one.encode().unwrap().as_slice()
            );
            let none_settled =
                postcard::to_allocvec(&(&empty, &one.recent, BTreeMap::<WriterKey, u64>::new()))
                    .unwrap();
            assert_eq!(
                ExactAdmissions::decode(&index_of_one_settled_map(&none_settled))
                    .unwrap()
                    .len(),
                3
            );
        }
    }
}
