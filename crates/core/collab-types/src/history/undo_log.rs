//! Ctrl+Z over the document's own history.
//!
//! There is one undo engine: the document's history
//! ([`steps`](crate::history::steps)). An undo marks what it took
//! back as undone in the same forward change, a redo reverts that undo, and
//! the changes of one gesture (the keystrokes of a word) share a step id so
//! they are taken back as one step. Ctrl+Z, an agent's `undo` and a script's
//! read and write the same history, and it survives a restart.
//!
//! [`UndoLog`] is what a window keeps beside it: where the next step starts
//! (the commit boundary and the open step id), and transient presentation of
//! the steps made in this session (where the caret was, which window instance
//! made them, who the host said made a change that carries no entry).

use std::collections::{HashMap, HashSet, VecDeque};
use tilo_sort::CompactSort as _;

use automerge::transaction::Transactable;
use automerge::{AutoCommit, ChangeHash, ScalarValue};
use tilo_actions::{ActionContext, ActionId, Did, HistoryOp};
use tilo_resource::history::Version;

use crate::MemberId;

use crate::history::authors;
use crate::history::steps::{self, UNDONE_KEY};

/// A window instance of an app, as the runtime numbers it.
pub type InstanceId = u64;

/// One step of the history as a window shows it: the changes it brackets,
/// where the caret was, and who made it.
#[derive(Clone, Debug)]
pub struct UndoEntry {
    pub before: Vec<ChangeHash>,
    pub after: Vec<ChangeHash>,
    pub focused_node_idx: Option<usize>,
    pub widget_metadata: Option<String>,
    pub author: Option<MemberId>,
    /// Runtime instance attribution, independent of authenticated author/CRDT actor.
    pub instance_id: Option<InstanceId>,
    /// The entry of the step this undoes or redoes, so history names "Undo
    /// Rename" after the step itself.
    pub step: Option<ActionContext>,
}

/// What a window remembers about a change it made, for this session only.
#[derive(Clone, Debug, Default)]
struct StepPresentation {
    focused_node_idx: Option<usize>,
    widget_metadata: Option<String>,
    /// Who the host said made it, when its changes name nobody.
    author: Option<MemberId>,
    instance_id: Option<InstanceId>,
    /// The step it closed in, so this session takes it back with the rest
    /// of that step.
    step: u64,
}

/// A document's undo, as one window drives it. See the module docs.
pub struct UndoLog {
    /// Heads as of the last commit boundary: where the next step starts.
    last_heads: Vec<ChangeHash>,
    /// Bumped every time the history moves. Lets a host tell "the history
    /// moved" from "same as last frame" without reading the document.
    revision: u64,
    /// The step the changes made until the next boundary join.
    open: ActionId,
    /// Every step this history opened: a change committed under one that no step closed over was
    /// written here, and is nobody's step.
    opened: HashSet<ActionId>,
    /// This session's changes: where the caret was when their step closed,
    /// who the host said made them, and which instance.
    presented: HashMap<ChangeHash, StepPresentation>,
    /// Numbers this session's steps.
    steps: u64,
    /// The document's history as the engine reads it, kept up to date.
    index: std::cell::RefCell<steps::StepIndex>,
    /// How many changes the document had when this history began.
    origin_len: usize,
    /// The changes since then it never closed a step over, as last read.
    unclosed: std::cell::RefCell<Unclosed>,
    /// What [`Self::next_undo_in`] and [`Self::next_redo_in`] last answered
    /// per author, window and direction, with what it depended on: every
    /// frame asks, and the answer moves only with the document or this
    /// history.
    next: std::cell::RefCell<HashMap<NextQuery, (HistoryMoment, Option<UndoEntry>)>>,
    /// Whether a change an author made on another of their devices is a step
    /// of theirs too, as its stamp names them, where a window's history counts
    /// only what this device wrote.
    any_device: bool,
}

/// The changes from `origin` on that no step of a history closed over,
/// read up to the change at `read`: what the next read adds to, so asking
/// for the next undo reads what came since, not every change of the
/// session.
#[derive(Default)]
struct Unclosed {
    origin: usize,
    read: usize,
    open: HashSet<ChangeHash>,
}

#[cfg(test)]
thread_local! {
    /// Changes [`UndoLog::open_changes`] read, for the test that pins it.
    static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// An author's window and whether it asks for the next redo.
type NextQuery = (MemberId, InstanceId, bool);

/// What the next undo or redo depends on: the document's committed heads
/// and what is still pending on top of them, and this history's revision
/// and baseline.
#[doc(hidden)]
pub type HistoryMoment = (Vec<ChangeHash>, usize, u64, usize);

/// How many answers `UndoLog::next` keeps before starting afresh.
const NEXT_KEPT: usize = 32;

impl Default for UndoLog {
    /// A history with no baseline yet, for a holder that swaps a document's
    /// own in and out.
    fn default() -> Self {
        Self {
            last_heads: Vec::new(),
            revision: 0,
            open: ActionId::new(),
            opened: HashSet::new(),
            presented: HashMap::new(),
            steps: 0,
            index: std::cell::RefCell::default(),
            origin_len: 0,
            unclosed: std::cell::RefCell::default(),
            next: std::cell::RefCell::default(),
            any_device: false,
        }
    }
}

fn step_key(version: &Version) -> ChangeHash {
    version.hash
}

/// The changes of the span `before..after`: those `after` reaches that came
/// after `before`.
fn span_changes(doc: &AutoCommit, before: &[ChangeHash], after: &[ChangeHash]) -> Vec<ChangeHash> {
    let document = doc.committed_document();
    let since: HashSet<ChangeHash> = document
        .get_changes_meta(before)
        .iter()
        .map(|meta| meta.hash)
        .collect();
    let mut seen = HashSet::new();
    let mut queue: VecDeque<ChangeHash> = after.iter().copied().collect();
    let mut out = Vec::new();
    while let Some(hash) = queue.pop_front() {
        if !since.contains(&hash) || !seen.insert(hash) {
            continue;
        }
        out.push(hash);
        if let Some(meta) = document.get_change_meta_by_hash(&hash) {
            queue.extend(meta.deps.iter().copied());
        }
    }
    out
}

/// The heads a step starts from and ends at.
fn bracket(doc: &AutoCommit, step: &[Version]) -> (Vec<ChangeHash>, Vec<ChangeHash>) {
    let document = doc.committed_document();
    let hashes: HashSet<ChangeHash> = step.iter().map(|version| version.hash).collect();
    let mut before: Vec<ChangeHash> = step
        .iter()
        .filter_map(|version| document.get_change_meta_by_hash(&version.hash))
        .flat_map(|meta| meta.deps)
        .filter(|dep| !hashes.contains(dep))
        .collect();
    before.compact_sort();
    before.dedup();
    let after = step
        .first()
        .map(|newest| vec![newest.hash])
        .unwrap_or_default();
    (before, after)
}

/// What a history may take back: not the open step, and in a window's history only what this
/// device wrote; one that follows a person onto their other devices takes what their stamps name,
/// wherever it was written.
struct Reach {
    open: HashSet<ChangeHash>,
    device: authors::DeviceActors,
}

/// Where a history move was taken: the window and its caret.
struct Placement {
    instance: Option<InstanceId>,
    focus: Option<usize>,
    metadata: Option<String>,
}

/// Whether the change `version` was made by an actor working for `author`: an agent their device
/// ran for them, or a bot or app they set on it
/// ([`tilo_actions::Acting::acting_for`]). That step is theirs as their own is, and their undo
/// takes it back with it.
fn acted_for(version: &Version, author: &MemberId) -> bool {
    let Some(person) = author.person_id() else {
        return false;
    };
    version
        .context
        .as_ref()
        .and_then(|context| context.invoker.as_ref())
        .is_some_and(|invoker| invoker.acting.acted_for_person() == Some(person))
}

/// Whether an entry is an undo or redo through history.
fn moves_history(context: &ActionContext) -> Option<&HistoryOp> {
    match &context.what {
        Some(Did::History(step)) if matches!(step.op, HistoryOp::Undo | HistoryOp::Redo) => {
            Some(&step.op)
        }
        _ => None,
    }
}

/// The entry of the step an undo or redo moved, in the app and resource it
/// was in.
fn moved_step(context: &ActionContext) -> Option<ActionContext> {
    let Some(Did::History(step)) = &context.what else {
        return None;
    };
    let of = step.of.as_deref().cloned()?;
    Some(
        ActionContext {
            what: None,
            item: None,
            gesture: None,
            ..context.clone()
        }
        .with_described(of),
    )
}

/// `context`, the entry of the newest change of `step`, claiming beside what it did every
/// moderation edit (a rename of a shared desktop's strip, say) an older change of the step claimed.
/// Taking the step back or bringing it back again does all its changes did, so a step of several
/// changes that moderated in any of them is moderation however it ends.
fn with_step_moderation(mut context: ActionContext, step: &[Version]) -> ActionContext {
    let mut own = Vec::new();
    if let Some(what) = &context.what {
        crate::claim::moderation_edits(what, &mut own);
    }
    let mut older = Vec::new();
    for what in step
        .iter()
        .skip(1)
        .filter_map(|version| version.context.as_ref()?.what.as_ref())
    {
        crate::claim::moderation_edits(what, &mut older);
    }
    older.retain(|edit| !own.contains(edit));
    if older.is_empty() {
        return context;
    }
    context.what = Some(Did::group(context.what.take().into_iter().chain(older)));
    context
}

/// A step's bracket: the heads before it and after it.
pub type Bracket = (Vec<ChangeHash>, Vec<ChangeHash>);

impl UndoLog {
    /// A history over `doc` as it stands. The current heads become the
    /// baseline the next step brackets against, so content already in the
    /// document is not attributed to a step nobody took here.
    pub fn new(doc: &mut AutoCommit) -> Self {
        let heads = doc.get_heads();
        let mut log = Self {
            last_heads: heads,
            revision: 0,
            open: ActionId::new(),
            opened: HashSet::new(),
            presented: HashMap::new(),
            steps: 0,
            index: std::cell::RefCell::default(),
            origin_len: 0,
            unclosed: std::cell::RefCell::default(),
            next: std::cell::RefCell::default(),
            any_device: false,
        };
        log.index.borrow_mut().refresh(doc);
        log.origin_len = log.index.borrow().len();
        log.open_next();
        log
    }

    /// Count an author's changes on their other devices as steps of theirs:
    /// the document is one several of their devices write, and what they did
    /// there, as its stamp names them, is theirs to take back here.
    #[must_use]
    pub fn on_any_device(mut self) -> Self {
        self.any_device = true;
        self
    }

    /// Open the next step: the changes made from now on join it.
    fn open_next(&mut self) {
        self.open = ActionId::new();
        self.opened.insert(self.open);
        tilo_actions::open_step(Some(self.open));
    }

    /// A counter that changes whenever the history this window drives moves,
    /// and never otherwise: the cheap "did anything change?" test for an
    /// Undo control.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Heads as of the last commit boundary: where the next step starts.
    #[doc(hidden)]
    pub fn last_heads(&self) -> &[ChangeHash] {
        &self.last_heads
    }

    /// Continue the revision count of the history this one replaces, so a
    /// host never mistakes a new document's history for the old one's.
    #[doc(hidden)]
    pub fn set_revision(&mut self, revision: u64) {
        self.revision = revision;
    }

    /// Whether another distinct revision can be issued.
    #[doc(hidden)]
    pub fn can_bump(&self) -> bool {
        self.revision != u64::MAX
    }

    fn bump(&mut self) {
        if let Some(next) = self.revision.checked_add(1) {
            self.revision = next;
        }
    }

    /// Re-baseline against the document's current heads: what a merge of
    /// remote changes needs, so the next local step brackets against the
    /// merged picture. A step open before the merge ends at it.
    pub fn rebase(&mut self, doc: &mut AutoCommit) {
        self.last_heads = doc.get_heads();
        // What arrived is its authors' steps, not this window's open one.
        let mut index = self.index.borrow_mut();
        index.refresh(doc);
        self.origin_len = index.len();
        drop(index);
        self.open_next();
    }

    /// Begin again over `doc`, a document whose history lost changes (the
    /// workspace refused them): no step names a change it no longer holds. The
    /// revision still moves forward, so a host sees the history changed.
    pub fn restart(&mut self, doc: &mut AutoCommit) {
        let revision = self.revision;
        *self = Self::new(doc);
        self.revision = revision;
        self.bump();
    }

    /// Who a change is by, as far as this window knows: the host's word for
    /// this session's steps, else the invoker its entry records.
    fn author_of(&self, version: &Version) -> Option<MemberId> {
        let presented = self.presented.get(&step_key(version));
        presented.and_then(|step| step.author.clone()).or_else(|| {
            version
                .context
                .as_ref()
                .and_then(|context| context.invoker.as_ref())
                .and_then(|invoker| invoker.acting.member_id().cloned())
        })
    }

    /// Whether a change is a step `author` takes back from `instance`:
    /// their own (an unattributed step of this session is anyone's), and
    /// for an instance, one it made or one from before this session.
    /// Without an author, any step of this session.
    fn claims(
        &self,
        version: &Version,
        author: Option<&MemberId>,
        instance: Option<InstanceId>,
        reach: &Reach,
    ) -> bool {
        // The open step is no step yet: it ends at the next boundary. Where the history follows
        // the person across their devices, a change that reached the document since it began is
        // a step of whoever its stamp names, as one from before it is; only what was written
        // here under a step this history opened and never closed is left out.
        if reach.open.contains(&version.hash) && (!self.any_device || self.written_here(version)) {
            return false;
        }
        let presented = self.presented.get(&step_key(version));
        if version
            .context
            .as_ref()
            .and_then(|context| context.group.as_ref())
            .is_some_and(|group| group.kind == steps::AGENT_SESSION)
        {
            return false;
        }
        let by = match author {
            None => presented.is_some(),
            Some(author) => match self.author_of(version) {
                Some(by) => by == *author || acted_for(version, author),
                None => presented.is_some(),
            },
        };
        // Whose step it is, `by`, is what its stamp names alone, never its actor, which whoever
        // writes a change sets. The writer only keeps a window's history to what was done on
        // this device; where the history follows the person across their devices, that is
        // every step their stamp names.
        let theirs =
            presented.is_some() || self.any_device || reach.device.wrote_here(&version.actor);
        by && instance
            .is_none_or(|instance| presented.is_none_or(|step| step.instance_id == Some(instance)))
            && theirs
    }

    /// Whether `version` was committed under a step this history opened.
    fn written_here(&self, version: &Version) -> bool {
        version
            .context
            .as_ref()
            .and_then(|context| context.gesture)
            .is_some_and(|gesture| self.opened.contains(&gesture))
    }

    /// Whether `next` is a change of the step `last` is in: the step this
    /// session closed both in, else the step their entries record (one
    /// gesture, or one action's invocation).
    fn joins(&self, last: &Version, next: &Version) -> bool {
        match (
            self.presented.get(&step_key(last)),
            self.presented.get(&step_key(next)),
        ) {
            (Some(last), Some(next)) => last.step == next.step,
            (None, None) => steps::same_step(last, next),
            _ => false,
        }
    }

    /// What this history can take back in `doc`: not the changes since it
    /// began that it never closed a step over, and the writers that tell
    /// what this device wrote, which a window's history keeps to.
    fn open_changes(&self, doc: &AutoCommit) -> Reach {
        // Changes made since this history began that it never closed a step
        // over (the open step, an unrecorded raw write) are nobody's step in
        // a window's history; one that follows the person across their
        // devices takes those that reached it from elsewhere by their stamps
        // ([`Self::claims`]).
        let mut index = self.index.borrow_mut();
        index.refresh(doc);
        let mut unclosed = self.unclosed.borrow_mut();
        if unclosed.origin != self.origin_len {
            *unclosed = Unclosed {
                origin: self.origin_len,
                read: self.origin_len,
                open: HashSet::new(),
            };
        }
        // A step closes over changes already read: they leave the set.
        unclosed
            .open
            .retain(|hash| !self.presented.contains_key(hash));
        let read = unclosed.read.max(self.origin_len)..index.len();
        #[cfg(test)]
        READ.with(|counted| counted.set(counted.get().saturating_add(read.len())));
        let fresh: Vec<ChangeHash> = read
            .filter_map(|position| index.hash(position))
            .filter(|hash| !self.presented.contains_key(hash))
            .collect();
        unclosed.open.extend(fresh);
        unclosed.read = unclosed.read.max(index.len());
        Reach {
            open: unclosed.open.clone(),
            device: authors::DeviceActors::of(doc.get_actor()),
        }
    }

    fn step_entry(&self, doc: &AutoCommit, step: &[Version]) -> UndoEntry {
        let (before, after) = bracket(doc, step);
        let presented = step
            .first()
            .and_then(|newest| self.presented.get(&step_key(newest)));
        UndoEntry {
            before,
            after,
            focused_node_idx: presented.and_then(|step| step.focused_node_idx),
            widget_metadata: presented.and_then(|step| step.widget_metadata.clone()),
            author: step.first().and_then(|newest| self.author_of(newest)),
            instance_id: presented.and_then(|step| step.instance_id),
            // A redo stands for the step it brought back.
            step: step
                .first()
                .and_then(|newest| {
                    let context = newest.context.as_ref()?;
                    if moves_history(context) == Some(&HistoryOp::Redo) {
                        moved_step(context)
                    } else {
                        Some(context.clone())
                    }
                })
                .map(|context| with_step_moderation(context, step)),
        }
    }

    fn next_undo_step(
        &self,
        doc: &AutoCommit,
        author: Option<&MemberId>,
        instance: Option<InstanceId>,
    ) -> Option<Vec<Version>> {
        let open = self.open_changes(doc);
        self.index
            .borrow_mut()
            .steps(
                doc,
                &|version| self.claims(version, author, instance, &open),
                &|last, next| self.joins(last, next),
                1,
            )
            .into_iter()
            .next()
    }

    fn next_redo_undo(
        &self,
        doc: &AutoCommit,
        author: Option<&MemberId>,
        instance: Option<InstanceId>,
    ) -> Option<Version> {
        let open = self.open_changes(doc);
        self.index
            .borrow_mut()
            .undos(
                doc,
                &|version| self.claims(version, author, instance, &open),
                1,
            )
            .into_iter()
            .next()
    }

    /// The step a Ctrl+Z by `author` would take back, without taking it
    /// back. With an author, other people's steps are walked past; without
    /// one, any step of this session.
    pub fn next_undo_as(&self, doc: &AutoCommit, author: Option<&MemberId>) -> Option<UndoEntry> {
        self.next_undo_step(doc, author, None)
            .map(|step| self.step_entry(doc, &step))
    }

    /// The undo a Ctrl+Shift+Z by `author` would bring back. The entry
    /// brackets the undo change; the caret is where it was when the undo
    /// was taken.
    pub fn next_redo_as(&self, doc: &AutoCommit, author: Option<&MemberId>) -> Option<UndoEntry> {
        self.next_redo_undo(doc, author, None)
            .map(|undo| self.redo_entry(doc, &undo))
    }

    fn redo_entry(&self, doc: &AutoCommit, undo: &Version) -> UndoEntry {
        let mut entry = self.step_entry(doc, std::slice::from_ref(undo));
        // The step the undo took back, in the app and resource it was in.
        entry.step = undo.context.as_ref().and_then(moved_step);
        entry
    }

    /// Whether `author` has anything to undo — true exactly when
    /// [`undo_as`](Self::undo_as) would take a step back.
    pub fn can_undo_as(&self, doc: &AutoCommit, author: Option<&MemberId>) -> bool {
        self.next_undo_step(doc, author, None).is_some()
    }

    pub fn can_redo_as(&self, doc: &AutoCommit, author: Option<&MemberId>) -> bool {
        self.next_redo_undo(doc, author, None).is_some()
    }

    /// The newest step of this session in effect, whoever made it.
    pub fn peek_last_undo(&self, doc: &AutoCommit) -> Option<UndoEntry> {
        self.next_undo_as(doc, None)
    }

    /// How many steps of this session are in effect, whoever made them.
    pub fn undo_depth(&self, doc: &AutoCommit) -> usize {
        let open = self.open_changes(doc);
        self.index
            .borrow_mut()
            .steps(
                doc,
                &|version| self.claims(version, None, None, &open),
                &|last, next| self.joins(last, next),
                usize::MAX,
            )
            .len()
    }

    /// The brackets of this session's steps in effect and of its undos redo
    /// would bring back, newest first.
    #[doc(hidden)]
    pub fn brackets(&self, doc: &AutoCommit) -> (Vec<Bracket>, Vec<Bracket>) {
        let open = self.open_changes(doc);
        let undo = self
            .index
            .borrow_mut()
            .steps(
                doc,
                &|version| self.claims(version, None, None, &open),
                &|last, next| self.joins(last, next),
                usize::MAX,
            )
            .iter()
            .map(|step| bracket(doc, step))
            .collect();
        let open = self.open_changes(doc);
        let redo = self
            .index
            .borrow_mut()
            .undos(
                doc,
                &|version| self.claims(version, None, None, &open),
                usize::MAX,
            )
            .iter()
            .map(|undo| bracket(doc, std::slice::from_ref(undo)))
            .collect();
        (undo, redo)
    }

    /// Commit `doc`'s open transaction as a step, bracketed from the last
    /// boundary. Returns `true` iff this committed a change (there were
    /// pending ops). `false` means the transaction was empty — the caller can
    /// then skip any persistence / broadcast work.
    pub fn commit_action_authored(
        &mut self,
        doc: &mut AutoCommit,
        focused_node_idx: Option<usize>,
        metadata: Option<String>,
        author: Option<MemberId>,
    ) -> bool {
        self.commit_action_authored_with_message(doc, focused_node_idx, metadata, author, None)
    }

    /// As [`Self::commit_action_authored`], with the entry of native CRDT
    /// edits that deliberately do not travel through an action envelope (for
    /// example, co-edited flowing text).
    pub fn commit_action_authored_with_message(
        &mut self,
        doc: &mut AutoCommit,
        focused_node_idx: Option<usize>,
        metadata: Option<String>,
        author: Option<MemberId>,
        message: Option<String>,
    ) -> bool {
        if !self.can_bump() {
            return false;
        }
        self.commit_owned_pending(
            doc,
            self.last_heads.clone(),
            OwnedActionAttribution {
                author,
                instance_id: None,
                focused_node_idx,
                widget_metadata: metadata,
                message,
            },
        )
        .changed
    }

    /// The entry of a change this window commits: the given one (or none),
    /// attributed to `author` and joined to the open step.
    fn stamp(
        &self,
        message: Option<String>,
        author: Option<&MemberId>,
        doc: &AutoCommit,
    ) -> Option<String> {
        let mut context = message.as_deref().map_or_else(
            || Some(ActionContext::default()),
            ActionContext::from_change_message,
        );
        let Some(context) = context.as_mut() else {
            // An app's own commit message is kept as it is.
            return message;
        };
        if context.invoker.is_none()
            && let Some(author) = author
        {
            context.invoker = Some(tilo_actions::ActionInvoker::admitted(
                &tilo_actions::Acting::member(author.clone()),
            ));
        }
        if context.gesture.is_none() {
            context.gesture = Some(self.open);
        }
        context.entry_in(doc)
    }

    /// Record a step already committed into `doc` out of band (an action the
    /// palette dispatched, which owns its own commit boundary), bracketed by
    /// `before`. Unattributed: an author-scoped Ctrl+Z of this session claims
    /// it.
    pub fn record_committed_action(
        &mut self,
        doc: &mut AutoCommit,
        before: Vec<ChangeHash>,
        focused_node_idx: Option<usize>,
        metadata: Option<String>,
    ) -> bool {
        self.record_committed_action_authored(doc, before, focused_node_idx, metadata, None)
    }

    /// As [`Self::record_committed_action`], naming who performed it — for a
    /// change that reached this document from outside the window (an agent,
    /// a member's published operation) under the caller's own actor.
    /// The name keeps the steps apart afterwards.
    pub fn record_committed_action_authored(
        &mut self,
        doc: &mut AutoCommit,
        before: Vec<ChangeHash>,
        focused_node_idx: Option<usize>,
        metadata: Option<String>,
        author: Option<MemberId>,
    ) -> bool {
        let after = doc.get_heads();
        self.record_committed_span(doc, before, after, focused_node_idx, metadata, author, None)
    }

    /// Record a bound action of one window instance.
    pub fn record_committed_action_in(
        &mut self,
        doc: &mut AutoCommit,
        before: Vec<ChangeHash>,
        focused_node_idx: Option<usize>,
        metadata: Option<String>,
        author: MemberId,
        instance: InstanceId,
    ) -> bool {
        let after = doc.get_heads();
        self.record_committed_span(
            doc,
            before,
            after,
            focused_node_idx,
            metadata,
            Some(author),
            Some(instance),
        )
    }

    /// Close the step `before..after`: remember where the caret was and who
    /// made it, and open the next step.
    #[doc(hidden)]
    pub fn record_committed_span(
        &mut self,
        doc: &AutoCommit,
        before: Vec<ChangeHash>,
        after: Vec<ChangeHash>,
        focused_node_idx: Option<usize>,
        metadata: Option<String>,
        author: Option<MemberId>,
        instance_id: Option<InstanceId>,
    ) -> bool {
        if after == before {
            // Nothing was committed: the next step starts where this one would have.
            self.last_heads = before;
            return false;
        }
        if !self.can_bump() {
            return false;
        }
        self.steps = self.steps.wrapping_add(1);
        // Each of the step's changes is presented alike; the last takes what was given.
        let mut changes = span_changes(doc, &before, &after).into_iter().peekable();
        let (mut metadata, mut author) = (metadata, author);
        while let Some(hash) = changes.next() {
            let (widget_metadata, author) = if changes.peek().is_some() {
                (metadata.clone(), author.clone())
            } else {
                (metadata.take(), author.take())
            };
            self.presented.insert(
                hash,
                StepPresentation {
                    focused_node_idx,
                    widget_metadata,
                    author,
                    instance_id,
                    step: self.steps,
                },
            );
        }
        self.last_heads = after;
        self.open_next();
        self.bump();
        true
    }

    /// Take back the step `author` (from `instance`) would undo, as one new
    /// change that marks it undone. `focus` / `metadata` are where the caret
    /// is now, for the redo to return to.
    fn undo_step(
        &mut self,
        doc: &mut AutoCommit,
        author: Option<&MemberId>,
        instance: Option<InstanceId>,
        focus: Option<usize>,
        metadata: Option<String>,
    ) -> Option<UndoEntry> {
        if !self.can_bump() {
            return None;
        }
        doc.get_heads();
        let step = self.next_undo_step(doc, author, instance)?;
        let entry = self.step_entry(doc, &step);
        // Undoing a redo takes back again the steps it brought back.
        let step = self.taken_back_by(doc, step);
        super::write_revert_patches(doc, &entry.after, &entry.before);
        for version in &step {
            if version.context.as_ref().and_then(moves_history) == Some(&HistoryOp::Undo) {
                continue;
            }
            let key = format!("{UNDONE_KEY}{}", version.hash);
            let _ = doc.put(automerge::ROOT, key, ScalarValue::Boolean(true));
        }
        // The move is the act of whoever asked for it (the person, where the step was an agent's
        // for them), so their redo finds it and the history names them.
        let by = author.cloned().or_else(|| entry.author.clone());
        self.commit_move(
            doc,
            HistoryOp::Undo,
            entry.step.as_ref(),
            by,
            Placement {
                instance,
                focus,
                metadata,
            },
        );
        Some(entry)
    }

    /// The changes undoing `step` takes back: a redo's own originals, any
    /// other change itself.
    fn taken_back_by(&self, doc: &AutoCommit, step: Vec<Version>) -> Vec<Version> {
        let mut index = self.index.borrow_mut();
        index.refresh(doc);
        step.into_iter()
            .flat_map(|version| {
                let back = index.brought_back(doc, &version);
                if back.is_empty() {
                    return vec![version];
                }
                back.iter()
                    .filter_map(|hash| {
                        let hash = steps::recorded_hash(hash)?;
                        index.full(doc, index.position(&hash)?)
                    })
                    .collect()
            })
            .collect()
    }

    /// Commit an undo or redo of `step` by `by`, as its own step, from
    /// where `place` says it was taken.
    fn commit_move(
        &mut self,
        doc: &mut AutoCommit,
        op: HistoryOp,
        step: Option<&ActionContext>,
        by: Option<MemberId>,
        place: Placement,
    ) {
        let Placement {
            instance,
            focus,
            metadata,
        } = place;
        let entry = ActionContext {
            what: Some(Did::history(op, 1, step.and_then(ActionContext::described))),
            app: step.and_then(|step| step.app.clone()),
            resource: step.and_then(|step| step.resource.clone()),
            group: step.and_then(|step| step.group.clone()),
            invoker: by
                .as_ref()
                .map(|by| {
                    tilo_actions::ActionInvoker::admitted(&tilo_actions::Acting::member(by.clone()))
                })
                .or_else(|| step.and_then(|step| step.invoker.clone())),
            gesture: Some(ActionId::new()),
            ..ActionContext::default()
        };
        let message = entry.entry_in(&*doc);
        let moved = tilo_resource::history::commit_stamped_with_message(doc, message);
        let Some(moved) = moved else {
            return;
        };
        self.steps = self.steps.wrapping_add(1);
        self.presented.insert(
            moved,
            StepPresentation {
                focused_node_idx: focus,
                widget_metadata: metadata,
                author: by,
                instance_id: instance,
                step: self.steps,
            },
        );
        self.last_heads = doc.get_heads();
        self.open_next();
        self.bump();
    }

    /// Bring back the undo `author` (from `instance`) would redo, by
    /// reverting it.
    fn redo_step(
        &mut self,
        doc: &mut AutoCommit,
        author: Option<&MemberId>,
        instance: Option<InstanceId>,
        focus: Option<usize>,
        metadata: Option<String>,
    ) -> Option<UndoEntry> {
        if !self.can_bump() {
            return None;
        }
        doc.get_heads();
        let undo = self.next_redo_undo(doc, author, instance)?;
        let entry = self.redo_entry(doc, &undo);
        super::write_revert_patches(doc, &entry.after, &entry.before);
        // The move is the act of whoever asked for it (the person, where the step was an agent's
        // for them), so their redo finds it and the history names them.
        let by = author.cloned().or_else(|| entry.author.clone());
        self.commit_move(
            doc,
            HistoryOp::Redo,
            entry.step.as_ref(),
            by,
            Placement {
                instance,
                focus,
                metadata,
            },
        );
        Some(entry)
    }

    /// Take back the step `author` would undo (see
    /// the toolkit's `State::undo_as`).
    pub fn undo_as(
        &mut self,
        doc: &mut AutoCommit,
        author: Option<&MemberId>,
        focus: Option<usize>,
        metadata: Option<String>,
    ) -> Option<UndoEntry> {
        self.undo_step(doc, author, None, focus, metadata)
    }

    /// Bring back the undo `author` would redo.
    pub fn redo_as(
        &mut self,
        doc: &mut AutoCommit,
        author: Option<&MemberId>,
        focus: Option<usize>,
        metadata: Option<String>,
    ) -> Option<UndoEntry> {
        self.redo_step(doc, author, None, focus, metadata)
    }

    /// The step `author`'s window `instance` would undo.
    pub fn next_undo_in(
        &self,
        doc: &AutoCommit,
        author: &MemberId,
        instance: InstanceId,
    ) -> Option<UndoEntry> {
        self.next_kept(doc, (author.clone(), instance, false), || {
            self.next_undo_step(doc, Some(author), Some(instance))
                .map(|step| self.step_entry(doc, &step))
        })
    }

    /// Where the document and this history stand: what the next undo or
    /// redo of any window depends on, to keep an answer while it holds.
    #[doc(hidden)]
    pub fn moment(&self, doc: &AutoCommit) -> HistoryMoment {
        (
            doc.base_heads(),
            doc.pending_ops(),
            self.revision,
            self.origin_len,
        )
    }

    /// `find`'s answer to `query`, kept while the document and this history
    /// stand where they stood when it was found.
    fn next_kept(
        &self,
        doc: &AutoCommit,
        query: NextQuery,
        find: impl FnOnce() -> Option<UndoEntry>,
    ) -> Option<UndoEntry> {
        let state = self.moment(doc);
        if let Some((kept, answer)) = self.next.borrow().get(&query)
            && *kept == state
        {
            return answer.clone();
        }
        let answer = find();
        let mut next = self.next.borrow_mut();
        if next.len() >= NEXT_KEPT {
            next.clear();
        }
        next.insert(query, (state, answer.clone()));
        answer
    }

    /// The undo `author`'s window `instance` would redo.
    pub fn next_redo_in(
        &self,
        doc: &AutoCommit,
        author: &MemberId,
        instance: InstanceId,
    ) -> Option<UndoEntry> {
        self.next_kept(doc, (author.clone(), instance, true), || {
            self.next_redo_undo(doc, Some(author), Some(instance))
                .map(|undo| self.redo_entry(doc, &undo))
        })
    }

    /// Take back the step `author`'s window `instance` would undo.
    pub fn undo_in(
        &mut self,
        doc: &mut AutoCommit,
        author: &MemberId,
        instance: InstanceId,
        focus: Option<usize>,
        metadata: Option<String>,
    ) -> Option<UndoEntry> {
        self.undo_step(doc, Some(author), Some(instance), focus, metadata)
    }

    /// Bring back the undo `author`'s window `instance` would redo.
    pub fn redo_in(
        &mut self,
        doc: &mut AutoCommit,
        author: &MemberId,
        instance: InstanceId,
        focus: Option<usize>,
        metadata: Option<String>,
    ) -> Option<UndoEntry> {
        self.redo_step(doc, Some(author), Some(instance), focus, metadata)
    }

    /// See the toolkit's `State::restore_to_heads`.
    pub fn restore_to_heads(
        &mut self,
        doc: &mut AutoCommit,
        target_heads: &[ChangeHash],
        focused_node_idx: Option<usize>,
        metadata: Option<String>,
        author: Option<MemberId>,
    ) -> bool {
        self.restore_to_heads_owned(
            doc,
            target_heads,
            OwnedActionAttribution {
                author,
                instance_id: None,
                focused_node_idx,
                widget_metadata: metadata,
                message: None,
            },
        )
    }

    pub fn restore_to_heads_in(
        &mut self,
        doc: &mut AutoCommit,
        target_heads: &[ChangeHash],
        focused_node_idx: Option<usize>,
        metadata: Option<String>,
        author: MemberId,
        instance: InstanceId,
    ) -> bool {
        self.restore_to_heads_owned(
            doc,
            target_heads,
            OwnedActionAttribution {
                author: Some(author),
                instance_id: Some(instance),
                focused_node_idx,
                widget_metadata: metadata,
                message: None,
            },
        )
    }

    fn restore_to_heads_owned(
        &mut self,
        doc: &mut AutoCommit,
        target_heads: &[ChangeHash],
        attribution: OwnedActionAttribution,
    ) -> bool {
        let current = doc.get_heads();
        if current == target_heads {
            return false;
        }
        if !self.can_bump() {
            return false;
        }
        super::write_revert_patches(doc, &current, target_heads);
        let receipt = self.commit_owned_pending(doc, current, attribution);
        receipt.changed
    }
}

/// Existing native commits and new owned restores use this same attribution.
#[doc(hidden)]
pub struct OwnedActionAttribution {
    pub author: Option<MemberId>,
    pub instance_id: Option<InstanceId>,
    pub focused_node_idx: Option<usize>,
    pub widget_metadata: Option<String>,
    pub message: Option<String>,
}

/// Whether two head sets name the same frontier, in any order.
#[doc(hidden)]
pub fn same_frontier(left: &[ChangeHash], right: &[ChangeHash]) -> bool {
    let normalize = |heads: &[ChangeHash]| {
        let mut heads = heads.to_vec();
        heads.compact_sort();
        heads.dedup();
        heads
    };
    normalize(left) == normalize(right)
}

/// What committing an owned action left: the heads after it and whether it
/// changed anything.
#[doc(hidden)]
#[derive(Debug)]
pub struct OwnedActionReceipt {
    pub after: Vec<ChangeHash>,
    pub changed: bool,
}

impl UndoLog {
    /// The canonical physical stamp + explicit undo span finalizer. Capacity is
    /// reserved by the caller before any writes; no user callbacks run here.
    #[doc(hidden)]
    pub fn commit_owned_pending(
        &mut self,
        doc: &mut AutoCommit,
        before: Vec<ChangeHash>,
        attribution: OwnedActionAttribution,
    ) -> OwnedActionReceipt {
        let message = self.stamp(attribution.message, attribution.author.as_ref(), doc);
        let committed = tilo_resource::history::commit_stamped_with_message(doc, message).is_some();
        let after = doc.get_heads();
        if committed {
            self.record_committed_span(
                doc,
                before,
                after.clone(),
                attribution.focused_node_idx,
                attribution.widget_metadata,
                attribution.author,
                attribution.instance_id,
            );
        } else {
            // Native no-op commits historically refresh their baseline. Restore
            // no-ops never enter this finalizer and preserve all bookkeeping.
            self.last_heads.clone_from(&after);
        }
        OwnedActionReceipt {
            after,
            changed: committed,
        }
    }
}

#[cfg(test)]
#[path = "undo_log_tests.rs"]
mod tests;
