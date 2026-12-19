//! Undoing somebody else's work: a contiguous run of changes, addressed by
//! what it is rather than by where it sits on a local stack.
//!
//! [`UndoLog`](crate::history::UndoLog) only holds actions *this* process
//! handled — a peer's change re-baselines without pushing — so "undo what
//! the agent just did" finds nothing there. A run is addressed instead by
//! content-addressed [`HistoryEntryId`], so a peer that only ever received
//! those changes can undo them. The inverse is written *forward* through
//! [`write_patches`](crate::history::write_patches), never cut out of the
//! graph, so the original keeps its author and the undo is itself undoable.
//!
//! Not wholesale: a revert takes back the run's own change and leaves
//! everybody else's alone. In text it removes exactly the characters the run
//! inserted and puts back exactly the ones it deleted, wherever they are now
//! ([`text`]), so somebody typing elsewhere in the same text keeps their
//! words. A value somebody else set since (a field, a mark, a text they
//! rewrote inside the run's own words, a container they wrote in) keeps their
//! value: that part is left alone and reported in [`RevertOutcome::kept`].
//! Nothing here refuses: what is kept was overwritten, and taking the run
//! back means leaving the newer value in place.

use std::collections::{HashMap, HashSet};

use automerge::transaction::Transactable;
use automerge::{AutoCommit, ChangeHash, ObjId, ObjType, Patch, PatchAction, Prop, ReadDoc};

mod text;

use crate::history::HistoryEntryId;
use crate::history::authors::{HistoryAuthor, ResolveAuthor};
use crate::history::entry_id_from_hash;
use crate::history::write_selected_patches;
use tilo_resource::history::is_schema_genesis;

/// A contiguous run of changes, addressed by its first and last change.
///
/// Both ends are inclusive and content-addressed, so the same `ChangeRange` names
/// the same work on every peer that has those changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeRange {
    pub start: HistoryEntryId,
    pub end: HistoryEntryId,
}

impl ChangeRange {
    pub fn new(start: HistoryEntryId, end: HistoryEntryId) -> Self {
        Self { start, end }
    }

    pub fn single(only: HistoryEntryId) -> Self {
        Self {
            start: only,
            end: only,
        }
    }
}

/// A place in the document a change wrote to, at the granularity where two
/// writers collide.
///
/// Deliberately *not* the whole object for sequences: two people appending
/// different paragraphs to the same list have not collided, and treating the
/// shared parent as a conflict would make almost every run un-undoable in a
/// document anybody is still working in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    /// One text object whose part of the run somebody else has since
    /// rewritten (edited inside the run's own words, or wrote where it
    /// deleted), or a mark they have since set again in it.
    Text(ObjId),
    /// One key of one map. Two writers on the same key is a plain overwrite.
    Field(ObjId, String),
    /// A whole object the run brought into existence that somebody has since
    /// written inside. Undoing the run would remove the container and take
    /// their work with it, so the container stays.
    Object(ObjId),
}

/// A slot the revert declined to touch, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptSlot {
    pub slot: Slot,
    /// Whoever wrote to it after the run, resolved through the caller's
    /// directory so the reason can name a person rather than an actor hex.
    pub by: HistoryAuthor,
    /// Actor hex, for a caller grouping by identity rather than display name.
    pub actor_hex: String,
}

/// What a revert did, and what it deliberately did not do.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RevertOutcome {
    /// Changes the run covered.
    pub covered: usize,
    /// Slots whose effect was inverted.
    pub reverted: usize,
    /// Slots left alone because somebody else set them after the run: their
    /// newer value stands. The run is still taken back; this says where its
    /// effect was already overwritten.
    pub kept: Vec<KeptSlot>,
    /// True when the document changed. A run whose effect had already
    /// been undone reverts nothing and is not an error.
    pub wrote: bool,
}

impl RevertOutcome {
    /// True when every slot the run wrote was inverted: nobody had set any
    /// of them since.
    pub fn is_complete(&self) -> bool {
        self.kept.is_empty()
    }

    /// Distinct people whose later edits held part of the run back, in
    /// first-seen order.
    pub fn blocked_by(&self) -> Vec<HistoryAuthor> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        for k in &self.kept {
            if seen.insert(k.actor_hex.clone()) {
                out.push(k.by.clone());
            }
        }
        out
    }
}

/// Why a run could not be addressed at all — distinct from "addressed it and
/// chose to keep some of it", which is [`RevertOutcome::kept`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RevertError {
    /// Neither end of the run names a change in this document. The usual cause
    /// is asking the wrong document — a run recorded against the photo
    /// editor's, handed to the word processor's.
    UnknownRun,
    /// The run's ends are in the document but the end precedes the start.
    Inverted,
}

/// Both returned head sets are prefix frontiers of the document's own causal
/// order, so they are valid arguments to `AutoCommit::diff` and mean the
/// same thing on every peer holding the same changes.
///
/// # Errors
///
/// [`RevertError::UnknownRun`] when neither end of `run` names a change in
/// `doc` — the usual cause is a run recorded against a different document.
/// [`RevertError::Inverted`] when the run's end precedes its start.
pub fn run_bounds(
    doc: &mut AutoCommit,
    run: &ChangeRange,
) -> Result<(Vec<ChangeHash>, Vec<ChangeHash>, usize), RevertError> {
    let versions = tilo_resource::history::versions(doc);
    let bounds = locate(doc, run, &versions)?;
    Ok((bounds.before, bounds.after, bounds.covered))
}

struct Bounds {
    before: Vec<ChangeHash>,
    after: Vec<ChangeHash>,
    covered: usize,
    next: usize,
}

fn locate(
    doc: &mut AutoCommit,
    run: &ChangeRange,
    versions: &[tilo_resource::history::Version],
) -> Result<Bounds, RevertError> {
    let mut first = None;
    let mut last = None;
    for (index, v) in versions.iter().enumerate() {
        let id = entry_id_from_hash(&v.hash.to_string());
        if id == run.start && first.is_none() {
            first = Some(index);
        }
        if id == run.end {
            last = Some(index);
        }
    }
    let (Some(i0), Some(i1)) = (first, last) else {
        return Err(RevertError::UnknownRun);
    };
    if i1 < i0 {
        return Err(RevertError::Inverted);
    }
    // A run starting at the document's very first change is bracketed by the
    // empty document — the starting state, and a valid head set for `diff`.
    let before = if i0 == 0 {
        Vec::new()
    } else {
        // `i0 != 0` in this branch, so this matches plain subtraction.
        tilo_resource::history::prefix_heads(doc, i0.saturating_sub(1))
    };
    let after = tilo_resource::history::prefix_heads(doc, i1);
    // `i1 >= i0` was just checked above, so the subtraction never
    // saturates and the result matches `i1 - i0 + 1` exactly.
    Ok(Bounds {
        before,
        after,
        covered: i1.saturating_sub(i0).saturating_add(1),
        // The entire frontier above belongs to this exact prefix, even
        // with concurrent heads. Each new change adds its own unique hash,
        // so no earlier prefix can have the same frontier.
        next: i1.saturating_add(1),
    })
}

/// Structural sequence work returns `None` on purpose: `write_patches`
/// re-anchors those positions through cursors, so a concurrent insert
/// elsewhere in the same list is already handled and is not a reason to
/// leave anything. Text is sequence work too: its characters are re-anchored
/// the same way, and whether somebody rewrote a change's own text is
/// [`text::rewritten`]'s question. A mark is a value over a span: setting it
/// again is a [`Slot::Text`].
fn slot_of(p: &Patch) -> Option<Slot> {
    match &p.action {
        PatchAction::Mark { .. } => Some(Slot::Text(p.obj.clone())),
        PatchAction::PutMap { key, .. } | PatchAction::DeleteMap { key } => {
            Some(Slot::Field(p.obj.clone(), key.clone()))
        }
        PatchAction::Increment {
            prop: Prop::Map(key),
            ..
        } => Some(Slot::Field(p.obj.clone(), key.clone())),
        PatchAction::SpliceText { .. }
        | PatchAction::DeleteSeq { .. }
        | PatchAction::Insert { .. }
        | PatchAction::PutSeq { .. }
        | PatchAction::Increment { .. }
        // A conflict marker carries no content.
        | PatchAction::Conflict { .. } => None,
    }
}

/// Whether `p` writes a text object's characters: what [`text::rewritten`]
/// decides for the whole text.
fn writes_text(doc: &AutoCommit, p: &Patch) -> bool {
    matches!(
        p.action,
        PatchAction::SpliceText { .. }
            | PatchAction::DeleteSeq { .. }
            | PatchAction::Insert { .. }
            | PatchAction::PutSeq { .. }
    ) && matches!(doc.object_type(&p.obj), Ok(ObjType::Text))
}

/// Objects the run brought into existence.
///
/// Undoing an insertion removes the *container*, not just its contents. If
/// somebody has since written inside a paragraph the run created, the dangerous
/// patch is the structural delete of that paragraph — and it mentions only an
/// index, so knowing what it would destroy means knowing which objects the run
/// made.
fn objects_created(forward: &[Patch]) -> HashSet<ObjId> {
    let mut out = HashSet::new();
    for p in forward {
        match &p.action {
            PatchAction::PutMap { value, .. } | PatchAction::PutSeq { value, .. } => {
                if matches!(value.0, automerge::Value::Object(_)) {
                    out.insert(value.1.clone());
                }
            }
            PatchAction::Insert { values, .. } => {
                for (v, id, _) in values.iter() {
                    if matches!(v, automerge::Value::Object(_)) {
                        out.insert(id.clone());
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// What the one change `hash` did to `doc`'s objects: those it brought into existence, and those
/// it wrote in (each object a patch of it lands in, and every object on the way to it).
pub(crate) fn objects_of_change(
    doc: &AutoCommit,
    hash: ChangeHash,
) -> (HashSet<ObjId>, HashSet<ObjId>) {
    let doc = doc.committed_document();
    let Some(meta) = doc.get_change_meta_by_hash(&hash) else {
        return (HashSet::new(), HashSet::new());
    };
    let patches = doc.diff(&meta.deps, &[hash]);
    let wrote = patches
        .iter()
        .flat_map(|p| std::iter::once(&p.obj).chain(p.path.iter().map(|(o, _)| o)))
        .cloned()
        .collect();
    (objects_created(&patches), wrote)
}

/// What changes after a run wrote, by whom: [`later_writers`].
struct Later {
    /// Each slot, with the first actor that wrote it.
    slots: HashMap<Slot, String>,
    /// What changes made with the run in their history typed and deleted
    /// in each text object.
    text: HashMap<ObjId, text::LaterText>,
}

/// The changes made with the run (the changes `after` has and `before` has
/// not) in their history: what could have built on it. A change made
/// concurrently never saw the run's text, so it cannot have rewritten it.
fn made_after_run(
    doc: &AutoCommit,
    before: &[ChangeHash],
    after: &[ChangeHash],
) -> HashSet<ChangeHash> {
    let metas = doc.committed_document().get_changes_meta(&[]);
    let deps: HashMap<ChangeHash, &[ChangeHash]> = metas
        .iter()
        .map(|meta| (meta.hash, meta.deps.as_slice()))
        .collect();
    let ancestors = |heads: &[ChangeHash]| {
        let mut seen: HashSet<ChangeHash> = HashSet::new();
        let mut stack: Vec<ChangeHash> = heads.to_vec();
        while let Some(hash) = stack.pop() {
            if seen.insert(hash) {
                stack.extend(deps.get(&hash).copied().unwrap_or_default().iter().copied());
            }
        }
        seen
    };
    let had = ancestors(before);
    let run: HashSet<ChangeHash> = ancestors(after)
        .into_iter()
        .filter(|hash| !had.contains(hash))
        .collect();
    let mut out: HashSet<ChangeHash> = HashSet::new();
    // Listed in causal order: every dependency comes before what needs it.
    for meta in &metas {
        if !run.contains(&meta.hash)
            && meta
                .deps
                .iter()
                .any(|dep| run.contains(dep) || out.contains(dep))
        {
            out.insert(meta.hash);
        }
    }
    out
}

/// Slots written by changes that landed after `after`, mapped to the actor
/// that wrote them.
///
/// Walked change by change rather than as one aggregate diff, because the
/// aggregate cannot say *who* — and "kept, because Alice edited it" is the
/// whole value of the report. Changes by `by` itself are skipped: a later
/// change by the author being undone is their own business, not somebody
/// building on it. A later change landing anywhere inside an object from
/// `created` (visible via `Patch::path`) protects that whole object, since
/// the inverse would delete it outright.
fn later_writers(
    doc: &mut AutoCommit,
    bounds: &Bounds,
    versions: &[tilo_resource::history::Version],
    by: Option<&str>,
    invoker: Option<&tilo_actions::Actor>,
    forward: &mut Option<Vec<Patch>>,
) -> Later {
    let (before, after) = (&bounds.before, &bounds.after);
    let saw_run = made_after_run(doc, before, after);
    let start_at = bounds.next;
    // What the step made and what it wrote are read only where a change was
    // made after it: with none, nobody could have built on it, so taking the
    // step back reads none of its characters (a paste nobody touched since).
    let created = if start_at < versions.len() {
        let read = doc.diff(before, after);
        let created = objects_created(&read);
        *forward = Some(read);
        created
    } else {
        HashSet::new()
    };
    let undone = if start_at < versions.len() {
        crate::history::steps::undone(doc)
    } else {
        HashSet::new()
    };
    let mut out: HashMap<Slot, String> = HashMap::new();
    let mut typed: HashMap<ObjId, text::LaterText> = HashMap::new();
    for i in start_at..versions.len() {
        // `i` is always `< versions.len()` by the loop bound; retain the
        // checked access for a panic-free path.
        let Some(v) = versions.get(i).cloned() else {
            continue;
        };
        // The same writer, or the same authenticated invoker writing from
        // another of their writers (a mount, a device, their undo), builds
        // on nobody else's work. A writer that writes for several members (a
        // device's store, serving an agent's call and then its person's) is
        // the same writer only for the invoker the run was made for.
        let later_invoker = v
            .context
            .as_ref()
            .and_then(|context| context.invoker.as_ref())
            .map(|other| &other.acting.by);
        let same_invoker = invoker.is_some_and(|invoker| later_invoker == Some(invoker));
        let other_invoker = invoker.is_some() && later_invoker.is_some() && !same_invoker;
        if same_invoker || (!other_invoker && by.is_some_and(|b| b.eq_ignore_ascii_case(&v.actor)))
        {
            continue;
        }
        // A later step that was taken back since leaves nothing of its own, and neither does
        // the undo that took it back: the earlier step is undone as if neither was made, so
        // a write undone before its file's making is undone takes the file with it.
        if undone.contains(&v.hash.to_string()) || undid_only(doc, &v, &undone) {
            continue;
        }
        let lo = if i == 0 {
            Vec::new()
        } else {
            // `i != 0` in this branch, so this matches plain subtraction.
            tilo_resource::history::prefix_heads(doc, i.saturating_sub(1))
        };
        let hi = tilo_resource::history::prefix_heads(doc, i);
        let patches = doc.diff(&lo, &hi);
        // A change that only wrote history's metadata did not touch content.
        if crate::history::is_history_metadata(&patches) {
            continue;
        }
        if saw_run.contains(&v.hash) {
            text::record_later(doc, &patches, (&lo, &hi), &v.actor, &mut typed);
        }
        for p in &patches {
            if let Some(s) = slot_of(p) {
                out.entry(s).or_insert_with(|| v.actor.clone());
            }
            // Every created ancestor is protected: the inverse deletes the
            // *outermost* container, so protecting only the innermost object
            // would let the whole paragraph go anyway.
            for o in std::iter::once(&p.obj).chain(p.path.iter().map(|(o, _)| o)) {
                if created.contains(o) {
                    out.entry(Slot::Object(o.clone()))
                        .or_insert_with(|| v.actor.clone());
                }
            }
        }
    }
    Later {
        slots: out,
        text: typed,
    }
}

/// Whether `version` is an undo, and every step it took back is still undone.
fn undid_only(
    doc: &AutoCommit,
    version: &tilo_resource::history::Version,
    undone: &HashSet<String>,
) -> bool {
    matches!(
        crate::history::steps::kind_of(doc, version),
        crate::history::steps::Kind::Undo(moved)
            if !moved.is_empty() && moved.iter().all(|step| undone.contains(step))
    )
}

/// The object living at `prop` of `obj` as of `after`, when it is one the run
/// created and somebody has since written inside.
fn blocked_container(
    doc: &AutoCommit,
    after: &[ChangeHash],
    obj: &ObjId,
    prop: impl Into<Prop>,
    later: &HashMap<Slot, String>,
) -> Option<(Slot, String)> {
    let (value, id) = doc.get_at(obj, prop, after).ok().flatten()?;
    if !matches!(value, automerge::Value::Object(_)) {
        return None;
    }
    let slot = Slot::Object(id);
    let actor = later.get(&slot)?.clone();
    Some((slot, actor))
}

/// Three kinds of hold-back: a patch writing to a [`Slot`] somebody has
/// set since would overwrite their value; a patch writing the characters
/// of a text somebody has rewritten since ([`text::rewritten`]) would undo
/// their rewrite; a patch *removing or replacing a container* the run
/// created that somebody has since written inside would delete their work
/// outright. A multi-element removal is split so the elements nobody
/// touched still go.
#[allow(
    clippy::too_many_lines,
    reason = "classification keeps the patch shadow, conflict attribution, and write decision in one auditable pass"
)]
fn classify(
    doc: &AutoCommit,
    inverse: Vec<Patch>,
    (later, rewritten): (&HashMap<Slot, String>, &HashMap<ObjId, String>),
    after: &[ChangeHash],
    covered: usize,
    authors: &dyn ResolveAuthor,
) -> (RevertOutcome, Vec<(Patch, bool)>) {
    let mut writable = Vec::new();
    let mut list_indices: HashMap<ObjId, Vec<Option<usize>>> = HashMap::new();
    let mut kept: Vec<KeptSlot> = Vec::new();
    let mut kept_seen: HashSet<Slot> = HashSet::new();
    let mut reverted_slots: HashSet<Slot> = HashSet::new();
    let mut structural = 0usize;

    for p in inverse {
        // Removals first: they are the patches that can destroy a container.
        match &p.action {
            PatchAction::Insert { index, values }
                if matches!(doc.object_type(&p.obj), Ok(ObjType::List)) =>
            {
                let order = list_indices
                    .entry(p.obj.clone())
                    .or_insert_with(|| (0..doc.length_at(&p.obj, after)).map(Some).collect());
                let index = (*index).min(order.len());
                order.splice(index..index, std::iter::repeat_n(None, values.len()));
            }
            PatchAction::DeleteSeq { index, length }
                if matches!(doc.object_type(&p.obj), Ok(ObjType::List)) =>
            {
                let order = list_indices
                    .entry(p.obj.clone())
                    .or_insert_with(|| (0..doc.length_at(&p.obj, after)).map(Some).collect());
                let end = index.saturating_add(*length).min(order.len());
                let anchors = if *index < end {
                    order.drain(*index..end).collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                for anchor in anchors {
                    let blocked =
                        anchor.and_then(|at| blocked_container(doc, after, &p.obj, at, later));
                    let apply = if let Some((slot, actor)) = blocked {
                        if kept_seen.insert(slot.clone()) {
                            kept.push(KeptSlot {
                                by: authors.resolve(&actor),
                                slot,
                                actor_hex: actor,
                            });
                        }
                        false
                    } else {
                        structural = structural.saturating_add(1);
                        true
                    };
                    // Every unit removal occupies this same evolving index.
                    // Skipped removals still advance the replay's logical shadow.
                    writable.push((
                        Patch {
                            obj: p.obj.clone(),
                            path: p.path.clone(),
                            action: PatchAction::DeleteSeq {
                                index: *index,
                                length: 1,
                            },
                        },
                        apply,
                    ));
                }
                continue;
            }
            PatchAction::DeleteMap { key } | PatchAction::PutMap { key, .. } => {
                if let Some((slot, actor)) =
                    blocked_container(doc, after, &p.obj, key.as_str(), later)
                {
                    if kept_seen.insert(slot.clone()) {
                        kept.push(KeptSlot {
                            by: authors.resolve(&actor),
                            slot,
                            actor_hex: actor,
                        });
                    }
                    writable.push((p, false));
                    continue;
                }
            }
            _ => {}
        }

        if writes_text(doc, &p) {
            let slot = Slot::Text(p.obj.clone());
            if let Some(actor) = rewritten.get(&p.obj) {
                if kept_seen.insert(slot.clone()) {
                    kept.push(KeptSlot {
                        by: authors.resolve(actor),
                        slot,
                        actor_hex: actor.clone(),
                    });
                }
                writable.push((p, false));
            } else {
                reverted_slots.insert(slot);
                writable.push((p, true));
            }
            continue;
        }
        if let Some(s) = slot_of(&p) {
            if let Some(actor) = later.get(&s) {
                if kept_seen.insert(s.clone()) {
                    kept.push(KeptSlot {
                        by: authors.resolve(actor),
                        slot: s,
                        actor_hex: actor.clone(),
                    });
                }
                writable.push((p, false));
            } else {
                reverted_slots.insert(s);
                writable.push((p, true));
            }
        } else {
            structural = structural.saturating_add(1);
            writable.push((p, true));
        }
    }

    let outcome = RevertOutcome {
        covered,
        reverted: reverted_slots.len().saturating_add(structural),
        kept,
        wrote: false,
    };
    (outcome, writable)
}

/// Work out what undoing `run` would do, without touching the document.
///
/// The dry run behind an affordance that says *before* the user commits to
/// it what stays: "undo, except the title Bob renamed since".
///
/// # Errors
///
/// Propagates [`RevertError`] from [`run_bounds`] when `run` cannot be
/// addressed in `doc`.
pub fn plan_revert(
    doc: &mut AutoCommit,
    run: &ChangeRange,
    by: Option<&str>,
    authors: &dyn ResolveAuthor,
) -> Result<RevertOutcome, RevertError> {
    let versions = tilo_resource::history::versions(doc);
    let bounds = locate(doc, run, &versions)?;
    Ok(plan(doc, &bounds, &versions, (by, None), authors).0)
}

/// The revert of the changes between `before` and `after` (`covered` of
/// them) by the actor `by` (and the invoker `invoker` writing from other
/// actors): what it does and leaves, and its patches, each marked whether
/// to write it.
fn plan(
    doc: &mut AutoCommit,
    bounds: &Bounds,
    versions: &[tilo_resource::history::Version],
    (by, invoker): (Option<&str>, Option<&tilo_actions::Actor>),
    authors: &dyn ResolveAuthor,
) -> (RevertOutcome, Vec<(Patch, bool)>) {
    let (before, after) = (&bounds.before, &bounds.after);
    let inverse = doc.diff(after, before);
    let mut forward = None;
    let later = later_writers(doc, bounds, versions, by, invoker, &mut forward);
    let rewritten = text::rewritten(
        doc,
        forward.as_deref().unwrap_or_default(),
        (before, after),
        &later.text,
    );
    classify(
        doc,
        inverse,
        (&later.slots, &rewritten),
        after,
        bounds.covered,
        authors,
    )
}

/// Undo a run of changes by writing its inverse forward into `doc`.
///
/// `by` is the actor hex whose run this is; later changes under that same
/// actor are not treated as somebody building on it.
///
/// The transaction is left **open**: the caller commits, so the undo lands
/// stamped and attributed under whoever asked for it, exactly like a typed
/// edit. A caller that forgets to commit has written nothing.
///
/// # Errors
///
/// Propagates [`RevertError`] from [`run_bounds`] when `run` cannot be
/// addressed in `doc`.
pub fn revert_invocation(
    doc: &mut AutoCommit,
    run: &ChangeRange,
    by: Option<&str>,
    authors: &dyn ResolveAuthor,
) -> Result<RevertOutcome, RevertError> {
    let versions = tilo_resource::history::versions(doc);
    let bounds = locate(doc, run, &versions)?;
    let (mut outcome, patches) = plan(doc, &bounds, &versions, (by, None), authors);

    if !patches.iter().any(|(_, apply)| *apply) {
        return Ok(outcome);
    }
    let pending_before = doc.pending_ops();
    // `after` is the state the reverted elements still exist in; `before` is the
    // state a re-inserted element's boundary is expressed in.
    write_selected_patches(doc, patches, &bounds.before, &bounds.after);
    outcome.wrote = doc.pending_ops() > pending_before;
    Ok(outcome)
}

/// Undo one entry's share of a run of work by writing its inverse forward
/// into `doc`: [`revert_invocation`] for a run of one change, which is what a step
/// of an agent's run names (the toolkit's `InvocationStep`).
///
/// This is the step the reader's history takes back, and it is the same one
/// `undo` publishes: a run undone by an agent's report and one undone by
/// Ctrl+Z write the same inverse, through the same classification of what a
/// later writer has since changed.
///
/// The transaction is left **open**, as with [`revert_invocation`]: the caller
/// commits.
///
/// # Errors
///
/// Propagates [`RevertError`] from [`run_bounds`] when the change cannot be
/// addressed in `doc`.
pub fn revert_step(
    doc: &mut AutoCommit,
    change: &ChangeHash,
    by: Option<&str>,
    authors: &dyn ResolveAuthor,
) -> Result<RevertOutcome, RevertError> {
    let run = ChangeRange::single(entry_id_from_hash(&change.to_string()));
    revert_invocation(doc, &run, by, authors)
}

/// Undo several changes, each on its own, into one open transaction:
/// `changes` pairs each change with the actor hex whose work it is, newest
/// first. Every revert is planned before any is written, because reading
/// the history closes the open transaction, which would commit the first
/// revert as a change of its own.
///
/// As with [`revert_invocation`] the caller commits. Each outcome's
/// [`RevertOutcome::kept`] says what somebody else had set since and stays.
///
/// # Errors
///
/// [`RevertError::UnknownRun`] when a change is not in `doc`.
pub fn revert_changes(
    doc: &mut AutoCommit,
    changes: &[(ChangeHash, String)],
    authors: &dyn ResolveAuthor,
) -> Result<Vec<RevertOutcome>, RevertError> {
    revert_changes_keeping(doc, changes, authors, &|_| true)
}

/// Whether `patch` writes the readers of a document, which a revert leaves as it finds them.
fn writes_readers(patch: &Patch) -> bool {
    patch.obj == automerge::ROOT
        && match &patch.action {
            PatchAction::PutMap { key, .. } | PatchAction::DeleteMap { key } => {
                key == crate::touch::READERS
            }
            _ => false,
        }
}

/// [`revert_changes`], keeping every patch `keep` admits.
fn revert_changes_keeping(
    doc: &mut AutoCommit,
    changes: &[(ChangeHash, String)],
    authors: &dyn ResolveAuthor,
    keep: &dyn Fn(&Patch) -> bool,
) -> Result<Vec<RevertOutcome>, RevertError> {
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    // Planning reads one committed snapshot. No patches are written until
    // every plan is complete. A subsequent command reads its own versions.
    let versions = tilo_resource::history::versions(doc);
    let mut plans = Vec::with_capacity(changes.len());
    for (hash, actor) in changes {
        let run = ChangeRange::single(entry_id_from_hash(&hash.to_string()));
        let bounds = locate(doc, &run, &versions)?;
        let invoker = tilo_actions::entry_of(doc.committed_document(), *hash)
            .and_then(|context| context.invoker)
            .map(|invoker| invoker.acting.by);
        let (outcome, mut patches) = plan(
            doc,
            &bounds,
            &versions,
            (Some(actor), invoker.as_ref()),
            authors,
        );
        patches.retain(|(patch, _)| keep(patch));
        plans.push((outcome, patches, bounds.before, bounds.after));
    }
    Ok(plans
        .into_iter()
        .map(|(mut outcome, patches, before, after)| {
            if patches.iter().any(|(_, apply)| *apply) {
                let pending_before = doc.pending_ops();
                write_selected_patches(doc, patches, &before, &after);
                outcome.wrote = doc.pending_ops() > pending_before;
            }
            outcome
        })
        .collect())
}

/// Take back in `doc` every change stamped with the invocation `invocation`, and every change of
/// the gesture `gesture` names (its id and invoker: the other letters of a burst of typing, each a
/// call of its own), and nothing a later change did besides, as one change stamped `stamp`: an
/// invocation of its own, which names the verb it takes back and the invocation in `undoes`. The change, written and not yet applied to `doc`; `None` where the invocation changed nothing of
/// it, or what it changed is taken back already.
///
/// Every patch `keep` refuses is left as it stands: a step that touched a field the document's
/// type no longer declares is taken back for everything else, and that field is no-op, so an
/// undo never fails over a value nothing can read.
///
/// # Errors
/// When the document cannot be written.
pub fn revert_changes_stamped(
    doc: &automerge::Automerge,
    invocation: &str,
    gesture: Option<(&str, &str)>,
    stamp: &tilo_actions::stamp::Stamp,
    keep: &dyn Fn(&Patch) -> bool,
) -> Result<Option<automerge::Change>, automerge::AutomergeError> {
    // The verb the invocation was made as, which the undo names: a holder admits the undo as
    // that verb, since what it writes is what that verb wrote, taken back.
    let mut verb = None;
    let mut changes: Vec<(ChangeHash, String)> = doc
        .get_changes_meta(&[])
        .into_iter()
        .filter(|meta| {
            let Some(made) = meta
                .message
                .as_deref()
                .and_then(tilo_actions::stamp::Stamp::of_message)
                .filter(|made| {
                    made.invocation == invocation
                        || gesture.is_some_and(|(gesture, invoker)| {
                            made.invoker == invoker && gesture_of(made).as_deref() == Some(gesture)
                        })
                })
            else {
                return false;
            };
            verb.get_or_insert(made.verb);
            true
        })
        .map(|meta| (meta.hash, meta.actor.to_hex_string()))
        .collect();
    if changes.is_empty() {
        return Ok(None);
    }
    changes.reverse();
    let mut working = AutoCommit::from(doc.clone());
    // Who reads a document is fixed when it is placed: taking back the change that placed it
    // takes back what it wrote there, never its readers.
    let outcomes =
        revert_changes_keeping(&mut working, &changes, &super::authors::Unnamed, &|patch| {
            !writes_readers(patch) && keep(patch)
        })
        .map_err(|_| automerge::AutomergeError::Fail)?;
    if !outcomes.iter().any(|outcome| outcome.wrote) {
        return Ok(None);
    }
    // History reads the step it takes from the invocation it undoes and that invocation's verb
    // ([`tilo_actions::stamp::Stamp::action_context`]).
    let stamp = tilo_actions::stamp::Stamp {
        verb: verb.unwrap_or_else(|| stamp.verb.clone()),
        undoes: Some(invocation.to_owned()),
        ..stamp.clone()
    };
    working.commit_with(
        automerge::transaction::CommitOptions::default().with_message(stamp.message()),
    );
    Ok(working.get_last_local_change())
}

/// The changes `entries` name, each with the actor whose work it is, newest
/// first: what [`revert_changes`] takes. An entry is a History row, so it
/// names every change of a person's typing it stands for
/// ([`super::typing`]). An entry not in `doc` is skipped.
pub fn changes_of_entries(
    doc: &mut AutoCommit,
    entries: &[HistoryEntryId],
) -> Vec<(ChangeHash, String)> {
    let changes: Vec<(ChangeHash, String, i64)> = doc
        .get_changes(&[])
        .into_iter()
        .map(|change| {
            (
                change.hash(),
                change.actor_id().to_hex_string(),
                change.timestamp().saturating_mul(1000),
            )
        })
        .collect();
    // Each change's run, in the log's order: a typing run's changes share
    // one, every other change is a run of its own.
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut typing = super::typing::TypingRuns::<usize>::default();
    for (index, (hash, actor, time_ms)) in changes.iter().enumerate() {
        let typed = tilo_actions::entry_of(doc.committed_document(), *hash)
            .as_ref()
            .and_then(super::typing::TypedField::of);
        if let Some(&mut run) = typing.continues(actor, typed.as_ref(), *time_ms)
            && let Some(members) = runs.get_mut(run)
        {
            members.push(index);
            continue;
        }
        if let Some(field) = typed {
            typing.start(actor, field, *time_ms, runs.len());
        }
        runs.push(vec![index]);
    }
    let mut selected: Vec<usize> = runs
        .into_iter()
        .filter(|members| {
            members.iter().any(|&index| {
                changes.get(index).is_some_and(|(hash, _, _)| {
                    entries.contains(&entry_id_from_hash(&hash.to_string()))
                })
            })
        })
        .flatten()
        .collect();
    // `get_changes` lists them in causal order; undo the newest first.
    selected.sort_unstable_by(|a, b| b.cmp(a));
    selected
        .into_iter()
        .filter_map(|index| changes.get(index))
        .map(|(hash, actor, _)| (*hash, actor.clone()))
        .collect()
}

/// The contiguous run of changes authored by `actor_hex`, ending at the
/// document's newest change by that actor.
///
/// How "undo what the agent just did" finds its target when nobody recorded
/// a run: the agent commits under one stable actor, so its work is a
/// maximal run of consecutive changes under that actor, stopping at the
/// first change by anybody else.
pub fn latest_invocation_by(doc: &mut AutoCommit, actor_hex: &str) -> Option<ChangeRange> {
    let versions = tilo_resource::history::versions(doc);
    // Schema genesis is written by a fixed actor nobody is, so inverting it
    // would take the document's containers with it.
    let mine = |v: &tilo_resource::history::Version| {
        !is_schema_genesis(v) && v.actor.eq_ignore_ascii_case(actor_hex)
    };
    let last = versions.iter().rposition(mine)?;
    let mut first = last;
    while first > 0 {
        // `first > 0` here, so this matches plain subtraction; `first` only
        // ever holds an in-bounds index, so `get` is always `Some` — the
        // `else` branch exists only to avoid an unchecked index.
        let prev = first.saturating_sub(1);
        if !versions.get(prev).is_some_and(mine) {
            break;
        }
        first = prev;
    }
    let start_hash = &versions.get(first)?.hash.to_string();
    let end_hash = &versions.get(last)?.hash.to_string();
    Some(ChangeRange::new(
        entry_id_from_hash(start_hash),
        entry_id_from_hash(end_hash),
    ))
}
/// The gesture the change stamped `stamp` is one change of, as its context names it: the id
/// every letter of one burst of typing carries, each written under a call of its own.
#[must_use]
pub fn gesture_of(stamp: &tilo_actions::stamp::Stamp) -> Option<String> {
    stamp
        .context
        .as_ref()
        .and_then(|context| context.gesture)
        .map(|gesture| gesture.0.to_string())
}

#[cfg(test)]
mod replay_regressions {
    use super::*;
    use automerge::{ActorId, ROOT};

    fn insert(doc: &mut AutoCommit, list: &ObjId, index: usize, label: &str) -> ObjId {
        let block = doc.insert_object(list, index, ObjType::Map).unwrap();
        doc.put(&block, "label", label).unwrap();
        block
    }

    #[test]
    fn a_revert_at_concurrent_heads_keeps_the_next_peer_edit() {
        let mut doc = AutoCommit::new().with_actor(ActorId::from(b"alice".as_slice()));
        let mut peer = doc.fork().with_actor(ActorId::from(b"bob".as_slice()));
        for (writer, key) in [(&mut doc, "title"), (&mut peer, "place")] {
            writer.put(ROOT, key, "Maple").unwrap();
            writer.put(ROOT, format!("{key}-draft"), true).unwrap();
            writer.commit();
        }
        tilo_automerge::ApplyIncoming::merge_incoming(&mut doc, &mut peer).unwrap();
        assert_eq!(doc.get_heads().len(), 2);
        let versions = tilo_resource::history::versions(&mut doc);
        let last = versions.last().unwrap();
        let key = if last.actor == doc.get_actor().to_hex_string() {
            "title"
        } else {
            "place"
        };
        doc.set_actor(ActorId::from(b"casey".as_slice()));
        doc.put(ROOT, key, "Cedar").unwrap();
        doc.commit();
        let run = ChangeRange::single(entry_id_from_hash(&last.hash.to_string()));
        let result = revert_invocation(&mut doc, &run, None, &crate::history::TestWords).unwrap();
        assert!(result.wrote);
        assert_eq!(result.kept.len(), 1);
        assert_eq!(
            doc.get(ROOT, key).unwrap().unwrap().0.as_str(),
            Some("Cedar")
        );
        assert!(doc.get(ROOT, format!("{key}-draft")).unwrap().is_none());
        assert_eq!(doc.length(ROOT), 3);
    }

    #[test]
    fn filtered_reverts_preserve_later_peer_content_and_formatting() {
        // phase: filtered_removal_keeps_middle_peer_child_and_targets_later_original_element
        {
            let mut doc = AutoCommit::new().with_actor(ActorId::from(b"alice".as_slice()));
            let list = doc.put_object(ROOT, "blocks", ObjType::List).unwrap();
            insert(&mut doc, &list, 0, "keep-tail");
            doc.commit();
            insert(&mut doc, &list, 0, "remove-a");
            let protected = insert(&mut doc, &list, 1, "protect-b");
            insert(&mut doc, &list, 2, "remove-c");
            insert(&mut doc, &list, 4, "remove-e");
            let change = doc.commit().unwrap();
            doc.set_actor(ActorId::from(b"bob".as_slice()));
            doc.put(&protected, "label", "peer edited b").unwrap();
            doc.commit();
            let run = ChangeRange::single(entry_id_from_hash(&change.to_string()));
            let result =
                revert_invocation(&mut doc, &run, None, &crate::history::TestWords).unwrap();
            assert!(result.wrote);
            assert_eq!(result.kept.len(), 1);
            let labels = (0..doc.length(&list))
                .map(|index| {
                    let block = doc.get(&list, index).unwrap().unwrap().1;
                    doc.get(block, "label")
                        .unwrap()
                        .unwrap()
                        .0
                        .as_str()
                        .unwrap()
                        .to_string()
                })
                .collect::<Vec<_>>();
            assert_eq!(labels, ["peer edited b", "keep-tail"]);
        }
        // phase: filtered_mark_revert_preserves_later_peer_formatting
        {
            use automerge::marks::{ExpandMark, Mark};
            let mut doc = AutoCommit::new().with_actor(ActorId::from(b"alice".as_slice()));
            let text = doc.put_object(ROOT, "body", ObjType::Text).unwrap();
            doc.splice_text(&text, 0, 0, "hello").unwrap();
            doc.commit();
            doc.mark(
                &text,
                Mark::new("bold".into(), true, 0, 5),
                ExpandMark::After,
            )
            .unwrap();
            let change = doc.commit().unwrap();
            doc.set_actor(ActorId::from(b"bob".as_slice()));
            doc.mark(
                &text,
                Mark::new("italic".into(), true, 0, 5),
                ExpandMark::After,
            )
            .unwrap();
            doc.commit();
            let before = doc.marks(&text).unwrap();
            let result = revert_invocation(
                &mut doc,
                &ChangeRange::single(entry_id_from_hash(&change.to_string())),
                None,
                &crate::history::TestWords,
            )
            .unwrap();
            assert!(!result.wrote);
            assert_eq!(result.kept.len(), 1);
            assert_eq!(doc.marks(&text).unwrap(), before);
            assert_eq!(doc.text(&text).unwrap(), "hello");
        }
    }

    /// Taking back a paste deletes its characters as one run: the change is
    /// the one deleting them one at a time makes, over tombstones, a list
    /// element two writers set at once and characters wider than one unit,
    /// and a rollback takes the run back whole.
    #[test]
    fn a_run_deleted_at_once_is_the_change_one_at_a_time_makes() {
        use automerge::transaction::CommitOptions;
        fn read(doc: &AutoCommit, obj: &ObjId) -> String {
            match doc.object_type(obj) {
                Ok(ObjType::Text) => doc.text(obj).unwrap(),
                _ => format!("{:?}", doc.values(obj).collect::<Vec<_>>()),
            }
        }
        fn splice(doc: &mut AutoCommit, obj: &ObjId, index: usize, del: usize) {
            let del = isize::try_from(del).unwrap();
            if doc.object_type(obj) == Ok(ObjType::Text) {
                doc.splice_text(obj, index, del, "").unwrap();
            } else {
                doc.splice(
                    obj,
                    index,
                    del,
                    std::iter::empty::<automerge::ScalarValue>(),
                )
                .unwrap();
            }
        }
        fn same(doc: &mut AutoCommit, obj: &ObjId, index: usize, length: usize) {
            let before = read(doc, obj);
            let carol = || ActorId::from(b"carol".as_slice());
            let mut whole = doc.fork().with_actor(carol());
            let mut each = doc.fork().with_actor(carol());
            let mut back = doc.fork().with_actor(carol());
            splice(&mut whole, obj, index, length);
            splice(&mut back, obj, index, length);
            back.rollback();
            assert_eq!(read(&back, obj), before, "a rollback takes the run back");
            assert_eq!(back.save(), doc.save(), "a rollback takes the run back");
            let mut gone = 0;
            while gone < length && index < each.length(obj) {
                let len = each.length(obj);
                splice(&mut each, obj, index, 1);
                gone += len - each.length(obj);
            }
            whole.commit_with(CommitOptions::default().with_time(7));
            each.commit_with(CommitOptions::default().with_time(7));
            assert_eq!(read(&whole, obj), read(&each, obj), "{index} {length}");
            assert_eq!(whole.save(), each.save(), "{index} {length}");
        }
        let mut doc = AutoCommit::new().with_actor(ActorId::from(b"ada".as_slice()));
        let text = doc.put_object(ROOT, "text", ObjType::Text).unwrap();
        doc.splice_text(&text, 0, 0, &"the quick brown fox ".repeat(50))
            .unwrap();
        doc.commit();
        doc.splice_text(&text, 10, 5, "").unwrap();
        doc.splice_text(&text, 40, 3, "").unwrap();
        doc.commit();
        same(&mut doc, &text, 3, 200);
        same(&mut doc, &text, 0, 5000);
        let list = doc.put_object(ROOT, "list", ObjType::List).unwrap();
        for n in 0..20_i64 {
            doc.insert(&list, 0, n).unwrap();
        }
        doc.commit();
        let mut bob = doc.fork().with_actor(ActorId::from(b"bob".as_slice()));
        doc.put(&list, 5, 100_i64).unwrap();
        bob.put(&list, 5, 200_i64).unwrap();
        doc.commit();
        bob.commit();
        tilo_automerge::ApplyIncoming::merge_incoming(&mut doc, &mut bob).unwrap();
        same(&mut doc, &list, 2, 10);
        let mut wide = AutoCommit::new_with_encoding(automerge::TextEncoding::Utf16CodeUnit)
            .with_actor(ActorId::from(b"ada".as_slice()));
        let text = wide.put_object(ROOT, "text", ObjType::Text).unwrap();
        wide.splice_text(&text, 0, 0, &"a\u{1F600}b\u{1F600}".repeat(20))
            .unwrap();
        wide.commit();
        same(&mut wide, &text, 2, 9);
        same(&mut wide, &text, 1, 30);
    }
}
