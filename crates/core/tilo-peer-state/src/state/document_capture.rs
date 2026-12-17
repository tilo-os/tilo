//! An admitted record captured for a reader, from the live peer, within a
//! byte limit.
use super::{AutoCommit, Route, StatePeer, SystemTime, backend::PeerDocument};
use automerge::transaction::Transactable as _;
use automerge::{Automerge, ChangeHash};
use collab_types::{Ed25519PublicKey, OpKind, SealedCompaction, SignedOp};

/// The most bytes one whole-record capture hands out, whatever the caller allows: a reader that
/// keeps the record opened reads it under its own [`StatePeer::open_document`] allowance, which
/// is the caller's.
const MAX_CAPTURE_BYTES: usize = 8 * 1024 * 1024;

/// Opens one sealed operation of an encrypted record into its plaintext,
/// through the embedding owner's channel keys.
pub type OpenSealed<'a> = &'a mut dyn FnMut(&SignedOp) -> Result<Vec<u8>, String>;

/// Why a record was not captured. These are observations; the embedding
/// owner authenticates caller and time.
#[derive(Debug)]
pub enum PeerDocumentReadError {
    /// The reader is no current member of the workspace.
    Membership(crate::state::MembershipError),
    Denied,
    Missing,
    Encrypted,
    Incomplete,
    Capacity,
    Opening(String),
    /// A write this device opened was refused as a received change is: the
    /// refusal names the write, and nothing of it is applied or projected.
    Refused(Box<crate::ChangeRefused>),
}
impl std::fmt::Display for PeerDocumentReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(refused) => write!(f, "document read refusal: {refused}"),
            other => write!(f, "document read refusal: {other:?}"),
        }
    }
}
impl std::error::Error for PeerDocumentReadError {}

/// Why a sealed write this device opened cannot be applied or projected.
pub(crate) enum OpenedRefusal {
    /// The workspace's rules refuse the write, as they refuse a change it
    /// received in the clear.
    Refused(Box<crate::ChangeRefused>),
    /// This device cannot decide the write here and now.
    CannotDecide(String),
}

impl std::fmt::Display for OpenedRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(refused) => f.write_str(&refused.reason),
            Self::CannotDecide(reason) => f.write_str(reason),
        }
    }
}

/// Complete history bytes and heads from one currently permitted read.
/// It carries data only, with no owner credential or mutable peer.
pub struct PeerDocumentCapture {
    heads: Vec<ChangeHash>,
    bytes: Vec<u8>,
    /// The sealed writes the read left out because the workspace's rules
    /// refuse them, or because they build on one that is.
    refused: Vec<super::sealed_compaction::UnmergedWrite>,
}

impl StatePeer {
    /// A digest of `record` of `app` as this state holds it now: any write
    /// admitted to it since changes it, in the clear or sealed, and reading it
    /// saves and opens nothing. `None` for a record not held. Equal revisions
    /// at two moments mean the record took no write between them.
    #[must_use]
    pub fn document_revision(&self, app: &str, record: &str) -> Option<[u8; 32]> {
        let document = self.core.documents.get(&Route {
            app: app.into(),
            record: record.into(),
        })?;
        let mut hasher = blake3::Hasher::new_derive_key("tilo record revision v1");
        for head in document.doc.base_heads() {
            hasher.update(&head.0);
        }
        hasher.update(
            &u64::try_from(document.sealed.len())
                .unwrap_or(u64::MAX)
                .to_le_bytes(),
        );
        hasher.update(
            &u64::try_from(document.sealed.bytes())
                .unwrap_or(u64::MAX)
                .to_le_bytes(),
        );
        if let Some(last) = document.sealed.last() {
            hasher.update(blake3::hash(&last.payload).as_bytes());
        }
        Some(*hasher.finalize().as_bytes())
    }
}

impl PeerDocumentCapture {
    pub fn revision(&self) -> [u8; 32] {
        collab_types::document::revision(&self.heads)
    }
    pub fn heads(&self) -> &[ChangeHash] {
        &self.heads
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// The sealed writes this read left out because the workspace's rules
    /// refuse them ([`super::sealed_compaction::UnmergedReason::Refused`]), or
    /// because they build on one that is
    /// ([`super::sealed_compaction::UnmergedReason::BuiltOnRefused`]): the
    /// record reads without them.
    #[must_use]
    pub fn refused(&self) -> &[super::sealed_compaction::UnmergedWrite] {
        &self.refused
    }

    fn from_document(document: &Automerge, maximum: usize) -> Result<Self, PeerDocumentReadError> {
        Ok(Self {
            heads: document.get_heads(),
            bytes: saved(document, maximum)?,
            refused: Vec::new(),
        })
    }
}

/// A record captured whole: what a reader loads it from, and what that load may skip.
#[derive(Clone, Debug)]
pub struct Captured {
    /// The document, saved whole at the heads it was captured at, with the changes written since
    /// appended as change chunks.
    pub bytes: Vec<u8>,
    /// The load hint for exactly `bytes` ([`tilo_automerge::load_hint`]), when they are large
    /// enough to need one: the reader takes the change hashes from it instead of rebuilding them.
    pub hint: Option<Vec<u8>>,
}

impl Captured {
    /// `bytes` saved from `document`, at `heads`, and the load hint for them.
    fn of(document: &Automerge, bytes: Vec<u8>, heads: &[ChangeHash]) -> Self {
        let hint = tilo_automerge::load_hint::encode(&bytes, document.change_hashes(), heads);
        Self { bytes, hint }
    }
}

/// A record's last whole capture as it is kept: the bytes it handed out, the heads they stand at,
/// and their load hint.
struct CapturedAt {
    bytes: Vec<u8>,
    heads: Vec<ChangeHash>,
    hint: Option<Vec<u8>>,
}

/// The bytes of `document` saved whole, at most `maximum`: what a reader loads them from.
///
/// # Errors
/// The document misses a change one it holds depends on, or its save exceeds `maximum`.
fn saved(document: &Automerge, maximum: usize) -> Result<Vec<u8>, PeerDocumentReadError> {
    if !automerge::ReadDoc::get_missing_deps(document, &[]).is_empty() {
        return Err(PeerDocumentReadError::Incomplete);
    }
    let bytes = document.save();
    if bytes.len() > maximum {
        return Err(PeerDocumentReadError::Capacity);
    }
    Ok(bytes)
}

/// `document` whole, as a reader loads it: saved compressed, at most `maximum` bytes. A record's
/// history handed out change by change loads by applying each change in turn, several times
/// slower than a saved document (whose columns load at once) and many times its size, and
/// every reader of a whole record (an app opening it, the person's mentions, the page keeping it
/// for whoever opens it) loads it. The save keeps every change and who made it.
///
/// The bytes come with their [load hint](tilo_automerge::load_hint), a hint this device's own
/// store made from the document it rebuilt: the reader skips rebuilding every change's hash.
///
/// # Errors
/// The document misses a change one it holds depends on, or its save exceeds `maximum`.
pub fn saved_whole(
    document: &Automerge,
    maximum: usize,
) -> Result<Captured, PeerDocumentReadError> {
    let bytes = saved(document, maximum)?;
    Ok(Captured::of(document, bytes, &document.get_heads()))
}

/// The changes of `document` a holder of `since` lacks, as raw change chunks: every change for an
/// empty `since`, whose original writers they all keep, and which load as a complete document
/// without allocating an unbounded compressed save first. At most `maximum` bytes.
///
/// # Errors
/// The document misses a change one it holds depends on, or the changes exceed `maximum`.
pub fn changes_since(
    document: &Automerge,
    since: &[ChangeHash],
    maximum: usize,
) -> Result<Vec<u8>, PeerDocumentReadError> {
    if !automerge::ReadDoc::get_missing_deps(document, &[]).is_empty() {
        return Err(PeerDocumentReadError::Incomplete);
    }
    let changes = document.get_changes(since);
    if changes.is_empty() && since.is_empty() {
        // An empty graph still needs a canonical header: a zero-byte
        // stream is not a valid broker capture. This is library-format
        // data, never cached record state or an authority fallback.
        static EMPTY_DOCUMENT: std::sync::LazyLock<Vec<u8>> =
            std::sync::LazyLock::new(|| AutoCommit::new().save());
        if EMPTY_DOCUMENT.len() > maximum {
            return Err(PeerDocumentReadError::Capacity);
        }
        return Ok(EMPTY_DOCUMENT.clone());
    }
    // Count the chunks before allocating the output.
    let size = changes.iter().try_fold(0usize, |size, change| {
        size.checked_add(change.raw_bytes().len())
            .filter(|size| *size <= maximum)
            .ok_or(PeerDocumentReadError::Capacity)
    })?;
    let mut bytes = Vec::with_capacity(size);
    for change in changes {
        bytes.extend_from_slice(change.raw_bytes());
    }
    Ok(bytes)
}

/// A sealed record as one reader last opened it, kept for its next read: that read opens only the
/// writes sealed since, onto what this holds, unless the record's history was compacted or
/// replaced meanwhile. A reader that keeps none opens the whole history on every read.
///
/// What it holds is plaintext the reader's keys opened, so it lives with that reader, in its
/// memory, and is never stored here. A read the workspace refuses (the reader was removed, may no
/// longer read the record, or the history no longer covers every write) forgets it: what is kept
/// never answers a reader the workspace would not answer. A write that does not open with the
/// keys the reader holds now, or that the reader cannot decide yet, stops the read there: what
/// opened before it is kept, and the next read goes on from it.
///
/// Before a record this device founded is first opened, it keeps the founding write as drafted
/// ([`Self::keep_drafted`]): the first read takes it as the history's first write.
#[derive(Default)]
pub struct KeptDocument(Option<Opened>, Option<DraftedWrite>);

impl KeptDocument {
    /// Whether a record is kept opened.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.0.is_some()
    }

    /// The bytes kept: what was opened of the history, and the last whole capture of it. The
    /// opened document takes several times as much in memory again, in proportion.
    #[must_use]
    pub fn size(&self) -> usize {
        self.0.as_ref().map_or(0, |opened| {
            opened
                .size
                .saturating_add(opened.captured.as_ref().map_or(0, |at| at.bytes.len()))
        })
    }

    /// Let go of what is kept.
    pub fn forget(&mut self) {
        self.0 = None;
        self.1 = None;
    }

    /// Where the kept record stands in its history: how many writes were opened, and the
    /// signature of the last. `None` when nothing is kept.
    pub(crate) fn opened_to(&self) -> Option<OpenedTo> {
        self.0.as_ref().map(|opened| OpenedTo {
            count: opened.count,
            last: opened.last,
        })
    }

    /// Keep `drafted`, this device's own write drafted and decided over the record as it stands
    /// at `at`, for the read that finds it next in the history: that read takes its plaintext
    /// as it was drafted, rather than opening and deciding the write again. Kept only while the
    /// record still stands at `at`; a write that lands anywhere else, or never lands, is opened
    /// and decided as any other.
    ///
    /// A founding write was decided over [`OpenedTo::NOTHING`], the record no write builds yet:
    /// it is kept for the first read, which takes it only as the history's first write, over a
    /// record that holds nothing else.
    pub(crate) fn keep_drafted(&mut self, at: OpenedTo, drafted: DraftedWrite) {
        match self.0.as_mut() {
            Some(opened) if opened.count == at.count && opened.last == at.last => {
                opened.drafted = Some((at.count, drafted));
            }
            None if at == OpenedTo::NOTHING => self.1 = Some(drafted),
            _ => {}
        }
    }

    /// The record as the writes opened so far build it, without those the workspace's rules
    /// refuse: what the next write of its history is decided over.
    pub(crate) fn record(&self) -> Option<&AutoCommit> {
        self.0.as_ref().map(|opened| &opened.document)
    }

    /// The writes the reads of what is kept found the workspace's rules refuse, by their place in
    /// the history, each with its refusal.
    pub(crate) fn verdicts(&self) -> &[(usize, Box<crate::ChangeRefused>)] {
        self.0.as_ref().map_or(&[], |opened| &opened.verdicts)
    }

    /// The sealed writes the reads of what is kept left out because the workspace's rules refuse
    /// them, or because they build on one that is: the record reads without them, and every
    /// reader that opens them leaves out the same.
    #[must_use]
    pub fn refused(&self) -> &[super::sealed_compaction::UnmergedWrite] {
        self.0.as_ref().map_or(&[], |opened| &opened.refused)
    }

    /// The kept record captured whole, at most `maximum` bytes: the bytes the last capture made
    /// (the document saved whole) with the changes since appended, rather than the document
    /// saved again, and the load hint for them. `None` when nothing is kept.
    ///
    /// # Errors
    ///
    /// The document exceeds `maximum`, or it does not save.
    pub fn capture(&mut self, maximum: usize) -> Option<Result<Captured, PeerDocumentReadError>> {
        let opened = self.0.as_mut()?;
        let document = opened.document.committed_document();
        let heads = document.get_heads();
        let captured = match opened.captured.take() {
            Some(at) if !at.bytes.is_empty() => {
                let mut bytes = at.bytes;
                if at.heads != heads {
                    for change in document.get_changes(&at.heads) {
                        bytes.extend_from_slice(change.raw_bytes());
                    }
                }
                Captured {
                    bytes,
                    hint: at.hint,
                }
            }
            _ => match saved_whole(document, usize::MAX) {
                Ok(captured) => captured,
                Err(error) => return Some(Err(error)),
            },
        };
        let answer = if captured.bytes.len() > maximum {
            Err(PeerDocumentReadError::Capacity)
        } else {
            // Whoever loads these bytes next on this thread (the window showing the record,
            // the activity reading its list of records) takes a copy of the document they
            // were saved from instead of loading it again.
            tilo_automerge::shared::hold(&captured.bytes, &opened.document);
            Ok(captured.clone())
        };
        opened.captured = Some(CapturedAt {
            bytes: captured.bytes,
            heads,
            hint: captured.hint,
        });
        Some(answer)
    }
}

/// Where a kept record stands in its history ([`KeptDocument::opened_to`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct OpenedTo {
    count: usize,
    last: Option<collab_types::Signature>,
}

impl OpenedTo {
    /// Before the first write of a record this device holds nothing of: where a write that
    /// founds it is decided, over an empty record.
    pub(crate) const NOTHING: Self = Self {
        count: 0,
        last: None,
    };
}

/// A sealed write this device drafted and decided over the record it keeps opened: the write
/// whose author and sealed bytes it names is the one whose plaintext it holds.
pub(crate) struct DraftedWrite {
    author: [u8; 32],
    sealed: blake3::Hash,
    plaintext: Vec<u8>,
}

impl DraftedWrite {
    /// `write`, drafted by this device as `plaintext` and decided over the kept record.
    pub(crate) fn of(write: &SignedOp, plaintext: Vec<u8>) -> Self {
        Self {
            author: *write.author.as_bytes(),
            sealed: blake3::hash(&write.payload),
            plaintext,
        }
    }

    /// Whether `op`, as the history holds it, is this write: the same author's same sealed
    /// bytes. Only the author's device signs as it, and the sealed bytes carry a nonce each seal
    /// draws, so no other write matches.
    fn is(&self, op: &SignedOp) -> bool {
        op.kind == OpKind::Change
            && *op.author.as_bytes() == self.author
            && blake3::hash(&op.payload) == self.sealed
    }
}

struct Opened {
    /// The heads of the cleartext document the writes were merged onto.
    base: Vec<ChangeHash>,
    /// How many writes of the history were opened.
    count: usize,
    /// The signature of the last of them.
    last: Option<collab_types::Signature>,
    /// The bytes opened, counted against a read's maximum.
    size: usize,
    /// Segments of writes not yet complete.
    transfers: collab_types::Transfers,
    document: AutoCommit,
    /// The bytes the last whole capture of `document` handed out, and the heads they stand at,
    /// with their load hint: the changes written after it are appended to the same bytes, and the
    /// hint stays the one made for their leading document chunk.
    captured: Option<CapturedAt>,
    /// Writes opened and read without, each stuck behind a change its writer never sent, by their
    /// place in the history: tried again on every read, so one whose base turns up after all is
    /// taken in.
    stuck: Vec<(usize, collab_types::DocumentMutation)>,
    /// Writes opened by a read that stopped when its turn was over (`crate::opening`) and that
    /// wait for a change a write not opened yet may carry: merged with the writes the next read
    /// opens.
    waiting: Vec<(usize, collab_types::DocumentMutation)>,
    /// The changes of the writes the workspace's rules refuse, and of those built on them: a
    /// write opened later that builds on one is left out with it.
    refusing: super::sealed_compaction::RefusedChanges,
    /// The writes left out for that.
    refused: Vec<super::sealed_compaction::UnmergedWrite>,
    /// The writes the workspace's rules refuse, by their place in the history, with the refusal:
    /// what this device files as its verdict on each.
    verdicts: Vec<(usize, Box<crate::ChangeRefused>)>,
    /// This device's own write drafted over the record as it stands, with the place in the
    /// history it was drafted for ([`KeptDocument::keep_drafted`]).
    drafted: Option<(usize, DraftedWrite)>,
}

impl Opened {
    /// The record opened, without a write whose segments are not all here yet, as it read the
    /// moment before that write began to arrive; its segments are kept for the next read, which
    /// opens only what was admitted since. A write whose writer stopped sending it (it ended,
    /// or the workspace refused a segment) never completes: refused while one was arriving,
    /// the record did not read for any reader, for good. Whatever builds on such a write waits
    /// for it as a write whose base is still on its way does.
    fn read(&self) -> &Automerge {
        self.document.committed_document()
    }

    /// Whether `document`'s history continues the one this opened: its cleartext document is
    /// the one these writes were merged onto, and the sealed writes opened are still the ones
    /// the history starts with.
    fn continues(&self, document: &PeerDocument) -> bool {
        document.doc.committed_document().get_heads() == self.base
            && document.sealed.len() >= self.count
            && self.count.checked_sub(1).is_none_or(|last| {
                document.sealed.written().nth(last).map(|op| op.signature) == self.last
            })
    }
}

impl StatePeer {
    /// Decide a sealed `write` this device opened as `mutation` before it is
    /// applied or projected: the checks admission runs on the same write in
    /// the clear, including the invocation a change made for a caller keeps,
    /// as of when the write was written, so every device that opens it, at any
    /// time, decides it alike. The claims its envelope made to devices without
    /// the key must name exactly the changes it carries, as they say them. A
    /// refusal names the write as a received change's is named, so the reader
    /// tells its author.
    ///
    /// A write of a record kept sealed is decided over `base`, the record its history opens to
    /// ([`super::sealed_compaction::take_write`]): the copy this device keeps of it holds none of
    /// its writes. Without it the write is decided where the record is read.
    pub(crate) fn check_opened_write(
        &self,
        (app, record): (&str, &str),
        write: &SignedOp,
        mutation: &collab_types::DocumentMutation,
        base: Option<&AutoCommit>,
    ) -> Result<(), OpenedRefusal> {
        self.check_carried((app, record), write, mutation)?;
        if base.is_none() && self.holds_sealed((app, record)) {
            return Err(OpenedRefusal::CannotDecide(
                "a write of a sealed record is decided over the record its history opens to".into(),
            ));
        }
        let applied = self.applied_or_admitted((app, record), write, mutation);
        // A resource store's change reads the kinds of the records it writes from the changes it
        // builds on. Where this device holds the record without them (it holds it sealed), it
        // decides the write by the kinds its claims name, checked above against the changes it
        // carries, as a device without the key decides it; claims that name none yet (the
        // writer's own draft) leave it to where it is admitted.
        if self.store_write_without_its_base((app, record), mutation, base) {
            if claims_name_no_kinds(record, write) {
                return Err(OpenedRefusal::CannotDecide(
                    "the record is held here without the changes the write builds on".into(),
                ));
            }
            return self.decide_opened(app, record, write, (write, None), admitted(applied, base));
        }
        self.check_opened_write_whole((app, record), write, mutation, admitted(applied, base))
    }

    /// Whether this device holds `record` of `app` sealed: its writes are in its history, and the
    /// copy it keeps holds none of them.
    fn holds_sealed(&self, (app, record): (&str, &str)) -> bool {
        self.core
            .documents
            .get(&Route {
                app: app.into(),
                record: record.into(),
            })
            .is_some_and(|document| document.encryption_required)
    }

    /// That `write` is a write, and carries what its claims say: what every decision of an
    /// opened write checks first.
    fn check_carried(
        &self,
        (app, record): (&str, &str),
        write: &SignedOp,
        mutation: &collab_types::DocumentMutation,
    ) -> Result<(), OpenedRefusal> {
        // A checkpoint is no write of its own and nothing a reader takes on its writer's word:
        // it is read against the writes it stands in for, each decided here as itself
        // ([`super::checkpoints::read_checkpoint`]).
        if write.kind == OpKind::Compaction {
            return Err(OpenedRefusal::CannotDecide(
                "a checkpoint is read against the writes it stands in for, never decided as a write"
                    .into(),
            ));
        }
        // What a device without the key decided the write by must be what it carries: a write
        // that claims harmless actions to them and carries others is refused here.
        if !write.claims.is_empty() {
            collab_admission::check_opened_mutation_of(write, Some(record), mutation)
                .map_err(|refusal| self.refused_opened(app, record, write, &refusal))?;
        }
        Ok(())
    }

    /// Decide `write` of a record read in the order its log holds the writes, as opening it,
    /// checking its checkpoint and compacting it read it: by the changes it carries, as admission
    /// decides the same write in the clear, over `base`, the record the writes before it that
    /// were taken in build ([`super::sealed_compaction::take_write`]).
    pub(crate) fn check_write_in_log(
        &self,
        (app, record): (&str, &str),
        write: &SignedOp,
        mutation: &collab_types::DocumentMutation,
        base: &AutoCommit,
    ) -> Result<(), OpenedRefusal> {
        self.check_carried((app, record), write, mutation)?;
        self.check_opened_write_whole(
            (app, record),
            write,
            mutation,
            super::authority::Reading {
                retained: true,
                applied: self.applied_or_admitted((app, record), write, mutation),
                in_log: true,
                base: Some(base),
                carried: super::authority::Carried::AsItsOp,
            },
        )
    }

    /// Decide `write` by the changes it carries, as admission decides the same write in the
    /// clear.
    fn check_opened_write_whole(
        &self,
        (app, record): (&str, &str),
        write: &SignedOp,
        mutation: &collab_types::DocumentMutation,
        reading: super::authority::Reading<'_>,
    ) -> Result<(), OpenedRefusal> {
        let mut opened = write.clone();
        // A cleartext op names each change's action in the change itself; the
        // sealed envelope's claims were what a device without the key decided.
        opened.claims.clear();
        opened.encryption = None;
        // A write small enough to carry as itself is decided whole, as
        // admission decides the same write in the clear.
        if let Ok(payload) = mutation.encode() {
            opened.payload = payload;
            return self.decide_opened(app, record, write, (&opened, None), reading);
        }
        // A write past what one op carries was written as segments, none of
        // which carries its changes whole: it is decided by the changes it was
        // assembled into, as admission decides them, grants and callers alike.
        match mutation {
            collab_types::DocumentMutation::Snapshot(bytes) => {
                // A whole record is decided by the changes it holds, as the same writes would be
                // in the clear: a stand-in carrying nothing would leave the signer's word to
                // decide it. Bytes this device cannot open are refused, never taken as empty.
                let changes = match tilo_automerge_isolate::load(bytes) {
                    Ok(mut record) => record.get_changes(&[]),
                    Err(_) => {
                        return Err(self.refused_opened(
                            app,
                            record,
                            write,
                            &collab_types::ReceiptRefusal::Unclaimed,
                        ));
                    }
                };
                opened.payload = Vec::new();
                let reading = super::authority::Reading {
                    carried: super::authority::Carried::Whole,
                    ..reading
                };
                self.decide_opened(app, record, write, (&opened, Some(&changes)), reading)
            }
            collab_types::DocumentMutation::Incremental(bytes) => {
                let changes = tilo_automerge_isolate::parse_changes(bytes).map_err(|_| {
                    self.refused_opened(
                        app,
                        record,
                        write,
                        &collab_types::ReceiptRefusal::Unclaimed,
                    )
                })?;
                opened.payload = Vec::new();
                self.decide_opened(app, record, write, (&opened, Some(&changes)), reading)
            }
        }
    }

    /// Whether `mutation` is a change of a resource store's record that builds on changes this
    /// state does not hold of it: in `base`, the record its history opens to, where it is sealed.
    fn store_write_without_its_base(
        &self,
        (app, record): (&str, &str),
        mutation: &collab_types::DocumentMutation,
        base: Option<&AutoCommit>,
    ) -> bool {
        matches!(mutation, collab_types::DocumentMutation::Incremental(bytes)
            if collab_types::is_store_document(record)
                && !self.holds_what_changes_build_on((app, record), bytes, base))
    }

    /// Whether this state holds every change that the changes `bytes` encode build on, in
    /// `record` of `app` (or in `base`, the record a sealed one opens to): what reading the
    /// records they write needs.
    fn holds_what_changes_build_on(
        &self,
        (app, record): (&str, &str),
        bytes: &[u8],
        base: Option<&AutoCommit>,
    ) -> bool {
        use automerge::ReadDoc as _;
        let Ok(changes) = tilo_automerge_isolate::parse_changes(bytes) else {
            return false;
        };
        let route = Route {
            app: app.into(),
            record: record.into(),
        };
        let made: std::collections::BTreeSet<_> =
            changes.iter().map(automerge::Change::hash).collect();
        let deps: Vec<_> = changes
            .iter()
            .flat_map(|change| change.deps().iter().copied())
            .filter(|dep| !made.contains(dep))
            .collect();
        if deps.is_empty() {
            return true;
        }
        if let Some(base) = base {
            return base.get_missing_deps(&deps).is_empty();
        }
        self.core
            .documents
            .get(&route)
            .is_some_and(|held| held.doc.get_missing_deps(&deps).is_empty())
    }

    /// `write` refused by the workspace's rules as `refusal`, named as a received change's
    /// refusal is.
    fn refused_opened(
        &self,
        app: &str,
        record: &str,
        write: &SignedOp,
        refusal: &collab_types::ReceiptRefusal,
    ) -> OpenedRefusal {
        OpenedRefusal::Refused(Box::new(crate::ChangeRefused::of(
            self.core.workspace.clone(),
            self.core.workspace.clone(),
            app,
            record,
            write,
            refusal,
            format!("the opened write is refused: {refusal}"),
        )))
    }

    /// Decide `write`, a write this device drafted of `record` of `app` whose plaintext is
    /// `mutation`, before it is signed: as every device that opens it will decide it, so the
    /// workspace never keeps a write its readers refuse, which would leave the whole record
    /// unreadable, and never hands its signer a write it refuses to sign. A write in the clear
    /// whose changes do not all name their action is refused as its signer refuses it; then the
    /// write is decided as a reader decides it once it holds it in the clear
    /// ([`Self::check_opened_write`]), whoever each change was made for. What cannot be decided
    /// here yet is decided as before, where it is admitted and where it is read.
    ///
    /// # Errors
    /// A change in the clear names no action; or the workspace's rules refuse the write, named as
    /// a server names a refused change.
    pub(crate) fn check_drafted_write(
        &self,
        (app, record): (&str, &str),
        write: &SignedOp,
        mutation: &collab_types::DocumentMutation,
    ) -> Result<(), crate::owner::WriteRefusal> {
        use crate::owner::WriteRefusal;
        // What the signer refuses to sign: a change in the clear that names no action.
        collab_types::claim::check_claimed(write, tilo_automerge_isolate::parse_changes).map_err(
            |unclaimed| WriteRefusal::Refused(format!("{record} of {app}: {unclaimed}")),
        )?;
        // A sealed write was decided so where it was drafted
        // ([`Self::draft_checked_write`]), on this same state.
        if write.encryption.is_some() {
            return Ok(());
        }
        match self.check_opened_write((app, record), write, mutation, None) {
            Ok(()) | Err(OpenedRefusal::CannotDecide(_)) => Ok(()),
            Err(OpenedRefusal::Refused(refused)) => Err(WriteRefusal::ChangeRefused(refused)),
        }
    }

    /// Decide the opened change `opened` of `write` as admission decides a
    /// change it received in the clear: by the changes `opened` carries, or by
    /// those it was assembled into when it is too large to carry them.
    fn decide_opened(
        &self,
        app: &str,
        record: &str,
        write: &SignedOp,
        (opened, changes): (&SignedOp, Option<&[automerge::Change]>),
        reading: super::authority::Reading<'_>,
    ) -> Result<(), OpenedRefusal> {
        match self.authorize_document_as(
            write.author.as_bytes(),
            app,
            record,
            write,
            (opened, changes),
            write.timestamp,
            reading,
        ) {
            Ok(super::authority::Authorized::Admit { .. }) => Ok(()),
            Ok(super::authority::Authorized::Hold(waiting)) => Err(OpenedRefusal::CannotDecide(
                format!("the opened write waits for {waiting}"),
            )),
            Err(super::authority::AuthorizeRefusal::Rules(refusal, said)) => {
                Err(OpenedRefusal::Refused(Box::new(crate::ChangeRefused::of(
                    self.core.workspace.clone(),
                    self.core.workspace.clone(),
                    app,
                    record,
                    if changes.is_some() { write } else { opened },
                    &refusal,
                    said,
                ))))
            }
            Err(super::authority::AuthorizeRefusal::Denied(reason)) => {
                Err(OpenedRefusal::CannotDecide(reason.to_string()))
            }
        }
    }
}

impl StatePeer {
    /// Capture `app`'s `record` for the device `reader` under its current
    /// membership and Read permission, at most `maximum` bytes of it. An
    /// encrypted record is refused without `open`; with it, its retained
    /// sealed history is opened through the embedding owner's already-held
    /// channel keys, once that history is known to cover every admitted
    /// write.
    pub fn capture_document(
        &self,
        reader: [u8; 32],
        route: (&str, &str),
        now: SystemTime,
        maximum: usize,
        open: Option<OpenSealed<'_>>,
    ) -> Result<PeerDocumentCapture, PeerDocumentReadError> {
        let maximum = maximum.min(MAX_CAPTURE_BYTES);
        let mut kept = KeptDocument::default();
        let document = self.open_document(reader, route, now, maximum, open, &mut kept)?;
        let mut capture = PeerDocumentCapture::from_document(document, maximum)?;
        capture.refused = kept.refused().to_vec();
        Ok(capture)
    }

    /// Whether the device `reader` may read the resource at `route` now and, for one read through
    /// its keys (`sealed`), whether the sealed writes held cover every admitted write: what
    /// [`Self::open_document`] decides before it opens anything, decided without opening it.
    ///
    /// # Errors
    /// As [`Self::open_document`] refuses before it opens: the reader may not read the resource,
    /// it is not held, or its history does not cover every admitted write.
    pub fn document_opens(
        &self,
        reader: [u8; 32],
        route: (&str, &str),
        now: SystemTime,
        sealed: bool,
    ) -> Result<(), PeerDocumentReadError> {
        self.readable(reader, route, now, sealed).map(drop)
    }

    /// `app`'s `record` for the device `reader`, under its current membership and Read
    /// permission: the document itself when it is held in the clear; an encrypted record's
    /// retained sealed history opened through the embedding owner's channel keys (`open`) onto
    /// what `kept` opened of it before, once that history is known to cover every admitted write.
    /// What it opens is at most `maximum` bytes: a sealed record reads in the workspace its caller
    /// allows, as one held in the clear does. Its sealed history is bounded where it is admitted
    /// (`MAX_SEALED_BYTES` of writes after a compaction set of at most
    /// `MAX_COMPACTION_SET_BYTES`), so the workspace a caller allows covers a record whatever its history
    /// holds; a fixed bound of the capture's own refused a late joiner's record for good while
    /// every caller allowed several times its size.
    ///
    /// # Errors
    /// The reader may not read the record, it is not held, it is encrypted and nothing opens it,
    /// its history does not cover every admitted write or none of it opens, or it exceeds
    /// `maximum`.
    pub fn open_document<'a>(
        &'a self,
        reader: [u8; 32],
        (app, record): (&str, &str),
        now: SystemTime,
        maximum: usize,
        open: Option<OpenSealed<'_>>,
        kept: &'a mut KeptDocument,
    ) -> Result<&'a Automerge, PeerDocumentReadError> {
        let document = match self.readable(reader, (app, record), now, open.is_some()) {
            Ok(document) => document,
            // A reader who may no longer read the resource keeps nothing of it. A history still
            // arriving (the workspace's admissions not all here yet) keeps what opened: the next
            // read goes on from it once the history continues it, where forgetting it made a
            // page catching up on a large resource open every part from its first write again
            // after each write it took in.
            Err(
                error @ (PeerDocumentReadError::Membership(_)
                | PeerDocumentReadError::Denied
                | PeerDocumentReadError::Missing),
            ) => {
                kept.forget();
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        match (document.encryption_required, open) {
            (true, Some(open)) => open_history(self, (app, record), document, open, maximum, kept),
            (true, None) => Err(PeerDocumentReadError::Encrypted),
            (false, _) => {
                kept.forget();
                Ok(document.doc.committed_document())
            }
        }
    }

    /// `app`'s `record` when the device `reader` may read it now: a current member with Read
    /// permission on it, and for a sealed one read through keys (`opening`), a history that
    /// covers every admitted write.
    fn readable(
        &self,
        reader: [u8; 32],
        (app, record): (&str, &str),
        now: SystemTime,
        opening: bool,
    ) -> Result<&PeerDocument, PeerDocumentReadError> {
        let member = self
            .permissions(reader, now)
            .map_err(PeerDocumentReadError::Membership)?;
        if !self.reads_document_as(&member, (app, record), now) {
            return Err(PeerDocumentReadError::Denied);
        }
        let route = Route {
            app: app.into(),
            record: record.into(),
        };
        let document = self
            .core
            .documents
            .get(&route)
            .ok_or(PeerDocumentReadError::Missing)?;
        if document.encryption_required && opening {
            self.check_sealed_coverage(&route, document)?;
        }
        Ok(document)
    }

    fn check_sealed_coverage(
        &self,
        route: &Route,
        document: &PeerDocument,
    ) -> Result<(), PeerDocumentReadError> {
        if document.sealed.is_empty() {
            return Err(PeerDocumentReadError::Encrypted);
        }
        if !self.core.exact_selected {
            return Err(PeerDocumentReadError::Incomplete);
        }
        let held: std::collections::HashSet<_> = document
            .sealed
            .iter()
            .map(|op| (*op.author.as_bytes(), op.seq))
            .collect();
        let compaction = document
            .sealed
            .first()
            .filter(|op| op.kind == OpKind::Compaction)
            .map(SealedCompaction::parse)
            .transpose()
            .map_err(|error| PeerDocumentReadError::Opening(error.to_string()))?;
        let covered = |author: [u8; 32], sequence| {
            document
                .covered
                .get(&hex::encode(author))
                .is_some_and(|floor| *floor >= sequence)
                || held.contains(&(author, sequence))
                || compaction.as_ref().is_some_and(|checkpoint| {
                    checkpoint.covers.iter().any(|(key, floor)| {
                        *key == Ed25519PublicKey::from_bytes(author) && *floor >= sequence
                    })
                })
                // A write an earlier checkpoint folded is carried by the one that folded that
                // checkpoint in turn, whose covers name only what it folded directly: the
                // replica's marks keep every write a compaction it took in folded.
                || self
                    .core
                    .exact_admissions
                    .covers(&crate::admission::AdmissionKey {
                        workspace: self.core.workspace.clone(),
                        app: route.app.clone(),
                        record: route.record.clone(),
                        author,
                        sequence,
                    })
        };
        if self
            .core
            .exact_admissions
            .of_route(&self.core.workspace, &route.app, &route.record)
            .any(|(key, _)| !covered(key.author, key.sequence))
            || document
                .channel
                .last_seq_per_author
                .iter()
                .any(|(author, floor)| !covered(*author.as_bytes(), *floor))
        {
            return Err(PeerDocumentReadError::Incomplete);
        }
        Ok(())
    }
}

/// `document`'s history as `kept` opened it so far, or fresh from its cleartext part, which counts
/// toward `maximum` and is refused when it is already past it.
fn opened_history(
    document: &PeerDocument,
    kept: &mut KeptDocument,
    maximum: usize,
) -> Result<Opened, PeerDocumentReadError> {
    let layout = document.doc.stored_layout();
    let base = layout.base_len.saturating_add(layout.since_len);
    if base > maximum {
        return Err(PeerDocumentReadError::Capacity);
    }
    let founded = kept.1.take();
    Ok(
        match kept.0.take().filter(|opened| opened.continues(document)) {
            Some(opened) => opened,
            None => Opened {
                base: document.doc.committed_document().get_heads(),
                count: 0,
                last: None,
                size: base,
                transfers: collab_types::Transfers::default(),
                captured: None,
                stuck: Vec::new(),
                waiting: Vec::new(),
                refusing: super::sealed_compaction::RefusedChanges::of(document),
                refused: Vec::new(),
                verdicts: Vec::new(),
                // The write this device founded the record with was decided over an empty
                // record: it stands for the first write only where the history opens onto one.
                drafted: founded
                    .filter(|_| document.doc.committed_document().get_heads().is_empty())
                    .map(|founded| (0, founded)),
                // The document's cleartext part as it stands, which is what a sealed history opens
                // onto ([`super::sealed_compaction::open_sealed_after`]): a compaction folds the
                // writes it opened into it and leaves the checkpoint it was covered by behind, so
                // opening onto that checkpoint read a document as it was before its compaction.
                document: (*document.doc).clone(),
            },
        },
    )
}

/// What a checkpoint this reader cannot read yet makes of the read: one whose writes are not
/// here waits for them; one this device cannot decide is not opened.
/// How a write this device opens to admit it is read: as one a holder handed on from what it kept,
/// `applied` when this device already applied or admitted it, over `base` where it is sealed.
const fn admitted(applied: bool, base: Option<&AutoCommit>) -> super::authority::Reading<'_> {
    super::authority::Reading {
        retained: true,
        applied,
        in_log: false,
        base,
        carried: super::authority::Carried::AsItsOp,
    }
}

fn checkpoint_refused(refusal: super::checkpoints::CheckpointRefusal) -> PeerDocumentReadError {
    match refusal {
        super::checkpoints::CheckpointRefusal::Waits => PeerDocumentReadError::Incomplete,
        super::checkpoints::CheckpointRefusal::CannotDecide(reason) => {
            PeerDocumentReadError::Opening(reason)
        }
    }
}

/// `document`'s sealed history opened onto its cleartext document, continuing what `kept` opened
/// of it before. A read that stops at a write it cannot open or decide yet keeps what it opened,
/// and the next read goes on from that write: opening and merging the history again from its
/// first write cost a record's whole history for every read that found the same write still
/// undecidable. A read whose merge itself fails keeps nothing: the record it built is in doubt.
#[allow(
    clippy::too_many_lines,
    reason = "one pass over the history's segments, each opened, checked and applied in turn"
)]
fn open_history<'a>(
    peer: &StatePeer,
    (app, record): (&str, &str),
    document: &PeerDocument,
    open: OpenSealed<'_>,
    maximum: usize,
    kept: &'a mut KeptDocument,
) -> Result<&'a Automerge, PeerDocumentReadError> {
    // The cleartext document the history opens onto counts toward `maximum`: one already past it
    // is refused before anything of the history is opened.
    let mut opened = opened_history(document, kept, maximum)?;
    // Admission order may differ from causal order on a keyless replica. A
    // write whose sequences the record already holds is folded away: the
    // record cannot carry both changes of one writer's sequence, and the
    // capture carries the change that reached it first. A write stuck behind
    // a change its own writer never sent is read without: no device will ever
    // send what it waits for, and refusing the record for it refused every
    // reader the whole record for good.
    let signed: Vec<super::unsent_bases::Signed> = document
        .sealed
        .iter()
        .map(|op| super::unsent_bases::Signed {
            author: *op.author.as_bytes(),
            seq: op.seq,
        })
        .collect();
    let signers = super::sealed_compaction::Signers {
        of: &|index| signed.get(index).copied(),
        held: &|| super::unsent_bases::HeldThrough::of(document),
    };
    // Within a turn (`crate::opening`) the writes merge a few at a time, and the read stops once
    // the turn is over: what it opened is kept, with the writes still waiting for a change a later
    // write may carry, and the next read goes on from there.
    let in_turns = crate::opening::in_a_turn();
    let mut writes = std::mem::take(&mut opened.waiting);
    // What a read opened before it stopped is kept with the writes still waiting: the next read
    // goes on from there. Kept for a write that does not open (its segments or its key are not
    // here yet) and for one this device cannot decide yet (its surface, the rules it was written
    // under, or a removal cut it waits for); not for a merge this device itself failed.
    macro_rules! stop_keeping {
        ($error:expr) => {{
            opened.waiting = writes;
            kept.0 = Some(opened);
            return Err($error);
        }};
    }
    let from = opened.count;
    let mut ops = document
        .sealed
        .iter_from(from)
        .enumerate()
        .map(|(at, op)| (at.saturating_add(from), op))
        .peekable();
    // A write too large for one frame was written as segments, each a sealed write of its own:
    // it is read once all of them are held.
    while let Some((index, op)) = ops.next() {
        let op: &SignedOp = &op;
        // This device's own write, drafted and decided over the record as it stood just here, is
        // taken as it was drafted: opening and deciding it again would repeat the same decision.
        let drafted = match opened.drafted.take() {
            Some((at, drafted)) if at == index && drafted.is(op) => Some(drafted.plaintext),
            Some(later) if later.0 > index => {
                opened.drafted = Some(later);
                None
            }
            _ => None,
        };
        let own = drafted.is_some();
        // Timed apart, so a write's report says how many writes each read opened again.
        let _write = if own {
            tracing::trace_span!("open.own_write")
        } else {
            tracing::trace_span!("open.write")
        }
        .entered();
        let opening = match drafted {
            Some(plaintext) => Ok(plaintext),
            None => open(op),
        };
        let plaintext = match opening {
            Ok(plaintext) => plaintext,
            // A write whose key has not reached this reader yet is read without, with every write
            // after it, until the key is here: what opened before it still reads, as the reader
            // read it a moment ago. A record none of whose writes open is still arriving.
            Err(_) if index > 0 && opened.transfers.is_empty() => break,
            Err(why) => stop_keeping!(PeerDocumentReadError::Opening(why)),
        };
        // A write of an action whose writes to other records are not all here is read without,
        // with every write after it, until they are: the records change together.
        let waits = match peer.sealed_action_waits((app, record), op, &plaintext) {
            Ok(waits) => waits,
            Err(why) => stop_keeping!(PeerDocumentReadError::Opening(why)),
        };
        if waits.is_some() {
            break;
        }
        opened.size = opened.size.saturating_add(plaintext.len());
        if opened.size > maximum {
            return Err(PeerDocumentReadError::Capacity);
        }
        let transferred = match opened.transfers.take(*op.author.as_bytes(), &plaintext) {
            Ok(transferred) => transferred,
            Err(why) => stop_keeping!(PeerDocumentReadError::Opening(why)),
        };
        if let Some(mutation) = transferred {
            // A write is decided as admission decides the same write in the
            // clear before any of it is merged into what the reader reads. One
            // the workspace's rules refuse is read without, with every write
            // built on it, and named; one this device cannot decide yet is
            // still arriving. A checkpoint is read against the writes it stands in for: what
            // they merge to, without those the rules refuse; one whose writes are not here and
            // that not every device with the record's keys checked waits for them.
            if op.kind == OpKind::Compaction {
                let read = match super::checkpoints::read_checkpoint(
                    document,
                    &mutation,
                    &mut *open,
                    &mut |write, mutation, base| {
                        peer.check_write_in_log((app, record), write, mutation, base)
                    },
                    &|checkpoint| peer.checkpoint_settled((app, record), checkpoint),
                ) {
                    Ok(read) => read,
                    Err(refusal) => stop_keeping!(checkpoint_refused(refusal)),
                };
                read.refuse_in(&mut opened.refusing);
                opened.refused.extend(read.named().iter().cloned());
                opened.take(
                    (index, read.instead.unwrap_or(mutation)),
                    &mut writes,
                    &signers,
                )?;
            } else {
                // Decided over the record the writes before it that were taken in build, which
                // each write taken in is merged into before the next is decided.
                let decided = if own {
                    Ok(())
                } else {
                    peer.check_write_in_log((app, record), op, &mutation, &opened.document)
                };
                match decided {
                    Ok(()) => opened.take((index, mutation), &mut writes, &signers)?,
                    Err(OpenedRefusal::Refused(refused)) => {
                        opened.refusing.refuse(&mutation);
                        opened
                            .refused
                            .push(super::sealed_compaction::UnmergedWrite {
                                author: *op.author.as_bytes(),
                                seq: op.seq,
                                reason: super::sealed_compaction::UnmergedReason::Refused {
                                    refusal: refused.reason.clone(),
                                },
                            });
                        opened.verdicts.push((index, refused));
                    }
                    Err(OpenedRefusal::CannotDecide(reason)) => {
                        stop_keeping!(PeerDocumentReadError::Opening(reason));
                    }
                }
            }
            opened.count = index.saturating_add(1);
            opened.last = Some(op.signature);
            if in_turns && ops.peek().is_some() && crate::opening::due() {
                crate::opening::stopped();
                stop_keeping!(PeerDocumentReadError::Incomplete);
            }
            continue;
        }
        opened.count = index.saturating_add(1);
        opened.last = Some(op.signature);
    }
    opened.merge_last(writes, &signers)?;
    Ok(kept.0.insert(opened).read())
}

impl Opened {
    /// Take `write` into the document ([`super::sealed_compaction::take_write`]), naming it where
    /// the workspace's rules leave it out; one that waits for a change a later write may carry
    /// waits in `waiting`.
    ///
    /// # Errors
    /// The write does not read, or this device could not merge it.
    fn take(
        &mut self,
        write: (usize, collab_types::DocumentMutation),
        waiting: &mut Vec<(usize, collab_types::DocumentMutation)>,
        signers: &super::sealed_compaction::Signers<'_>,
    ) -> Result<(), PeerDocumentReadError> {
        let left = super::sealed_compaction::take_write(
            &mut self.document,
            waiting,
            write,
            (super::sealed_compaction::LeftOut::Named, Some(signers)),
            &mut self.refusing,
        )
        .map_err(PeerDocumentReadError::Opening)?;
        for (index, reason, mutation) in left {
            match reason {
                super::sealed_compaction::UnmergedReason::Unreadable(why) => {
                    return Err(PeerDocumentReadError::Opening(why));
                }
                super::sealed_compaction::UnmergedReason::AlreadyHeld { .. } => {}
                super::sealed_compaction::UnmergedReason::WaitsForAction { .. }
                | super::sealed_compaction::UnmergedReason::MissingDependencies { .. }
                | super::sealed_compaction::UnmergedReason::BehindUnsent { .. } => {
                    waiting.push((index, mutation));
                }
                reason => name_refused(&mut self.refused, vec![(index, reason, mutation)], signers),
            }
        }
        Ok(())
    }

    /// Merge `writes`, the last of the history, and the writes read without before, over the
    /// document.
    ///
    /// # Errors
    /// A write does not read, or one waits for a change the history does not hold.
    fn merge_last(
        &mut self,
        writes: Vec<(usize, collab_types::DocumentMutation)>,
        signers: &super::sealed_compaction::Signers<'_>,
    ) -> Result<(), PeerDocumentReadError> {
        let (mut merged, left) = super::sealed_compaction::merge_writes(
            std::mem::take(&mut self.document),
            writes,
            super::sealed_compaction::LeftOut::Named,
            Some(signers),
            &mut self.refusing,
        )
        .map_err(PeerDocumentReadError::Opening)?;
        // A write read without before stays so until what it builds on is here: only its arrival
        // changes that, and the merge tells it. One built on a refused write is read without for
        // good.
        let (built, stuck_before) = self.refusing.left_out(std::mem::take(&mut self.stuck));
        name_refused(&mut self.refused, built, signers);
        let mut stuck = Vec::new();
        for (index, mutation) in stuck_before {
            match super::sealed_compaction::merge_write(&mut merged, &mutation) {
                super::sealed_compaction::WriteMerge::Waiting => stuck.push((index, mutation)),
                super::sealed_compaction::WriteMerge::Applied
                | super::sealed_compaction::WriteMerge::AlreadyHeld { .. } => {}
                super::sealed_compaction::WriteMerge::Refused(why)
                | super::sealed_compaction::WriteMerge::Device(why) => {
                    return Err(PeerDocumentReadError::Opening(why));
                }
            }
        }
        self.stuck = stuck;
        for (index, reason, mutation) in left {
            match reason {
                super::sealed_compaction::UnmergedReason::AlreadyHeld { .. } => {}
                reason @ (super::sealed_compaction::UnmergedReason::Refused { .. }
                | super::sealed_compaction::UnmergedReason::BuiltOnRefused { .. }) => {
                    name_refused(&mut self.refused, vec![(index, reason, mutation)], signers);
                }
                super::sealed_compaction::UnmergedReason::BehindUnsent { .. } => {
                    self.stuck.push((index, mutation));
                }
                super::sealed_compaction::UnmergedReason::MissingDependencies { .. }
                | super::sealed_compaction::UnmergedReason::WaitsForAction { .. } => {
                    return Err(PeerDocumentReadError::Incomplete);
                }
                super::sealed_compaction::UnmergedReason::Unreadable(why) => {
                    return Err(PeerDocumentReadError::Opening(why));
                }
            }
        }
        self.document = merged;
        Ok(())
    }
}

/// Name `left`, writes a read leaves out for the workspace's rules, in `refused`.
fn name_refused(
    refused: &mut Vec<super::sealed_compaction::UnmergedWrite>,
    left: Vec<super::sealed_compaction::LeftWrite>,
    signers: &super::sealed_compaction::Signers<'_>,
) {
    for (index, reason, _) in left {
        if let Some(signed) = (signers.of)(index) {
            refused.push(super::sealed_compaction::UnmergedWrite {
                author: signed.author,
                seq: signed.seq,
                reason,
            });
        }
    }
}

/// Whether `write`'s claims name none of the kinds it writes in `record`: the writer's own draft,
/// before its store names them. A content document's id names its kind, which decides a claim
/// that names none.
fn claims_name_no_kinds(record: &str, write: &SignedOp) -> bool {
    if collab_types::claim::store_content_kind(record).is_some() {
        return write.claims.is_empty();
    }
    write.claims.is_empty()
        || write.claims.iter().any(|claim| {
            collab_types::claim::whole_edit_kinds(&claim.action)
                .is_some_and(|kinds| kinds.is_empty())
        })
}
