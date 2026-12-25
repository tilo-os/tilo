//! A resource's versions: the changes that made, changed or removed it, read from the history of
//! the documents it is in, each as the action that made it stamped it ([`Stamp`]).

use automerge::Automerge;
use serde::{Deserialize, Serialize};

use crate::stamp::Stamp;

/// What one change did to a resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VersionKind {
    Made,
    Changed,
    Removed,
}

/// One version of a resource.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    /// The action that made it; `None` for a change that names none.
    pub stamp: Option<Stamp>,
    pub kind: VersionKind,
    /// The change made the resource, whatever [`Self::kind`] says: a restore that brings a
    /// removed one back makes its object again, and its kind stays `Changed` so the step sorts
    /// and reads as the restore it is.
    #[serde(skip)]
    pub made: bool,
    /// The fields it set; empty for one that made or removed the resource.
    pub fields: Vec<String>,
    /// It changed the resource's content.
    pub content: bool,
    /// The change, by its hash in hex.
    pub change: String,
    /// The counter of the change's first operation: its place in the order every holder agrees
    /// on.
    pub op: u64,
    /// For the change that removed the resource, the resource it was nested in then: where it
    /// stood. `None` for any other change, and where the store does not know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The resources nested in it the change made or removed, in the order it did: a change of
    /// what it holds rather than of the resource itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested: Vec<Nested>,
}

impl Version {
    /// Its place in the order versions are listed newest first by: the moment its action was
    /// stamped at, then the counter of its change's first operation.
    #[must_use]
    pub fn order(&self) -> (u64, u64) {
        (self.stamp.as_ref().map_or(0, |stamp| stamp.moment), self.op)
    }
}

/// A resource nested in another that a change made or removed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Nested {
    pub kind: String,
    pub id: String,
    /// Made by the change; else removed.
    pub made: bool,
}

/// The versions of every resource of one document, read once per change: a read of one
/// resource's history then costs its own versions, not every change of the document it shares
/// with a thousand others.
#[derive(Default)]
pub struct Touches {
    /// The heads of the document as read so far.
    heads: Vec<automerge::ChangeHash>,
    by_id: std::collections::HashMap<String, Vec<Version>>,
    /// The changes that made or removed a resource, in the order they were read: each a
    /// version of what held that resource.
    steps: Vec<Version>,
    /// The resources each holder had made in it: the step, the place in that step, and the
    /// kind and id of what was made.
    made_in: std::collections::HashMap<String, Vec<(usize, usize, String, String)>>,
    /// The steps that removed each resource, with its place in each.
    removed_by: std::collections::HashMap<String, Vec<(usize, usize)>>,
    /// Each resource's newest version's place in the order of [`Version::order`], and its kind
    /// when a change named it.
    newest_of: std::collections::HashMap<String, ((u64, u64), Option<String>)>,
    /// The resources by their newest version, the most recent first: what a window's catch-up
    /// reads a page of, however many resources the document holds.
    by_newest: std::collections::BTreeSet<(std::cmp::Reverse<(u64, u64)>, String)>,
    /// The steps of whoever invoked them, in the order they were read ([`Self::invoked`]).
    invoked: Vec<InvokedStep>,
    // Undo can be queried before anyone asks for individual resource versions.
    invoked_heads: Vec<automerge::ChangeHash>,
}

/// A draft's versions after a shared reading. Only the draft advances this cursor.
/// A document on another branch is read from its own beginning.
#[derive(Default)]
pub struct DraftVersions {
    start: Vec<automerge::ChangeHash>,
    extra: Touches,
}

impl DraftVersions {
    /// Follow the draft from the last reading common to it and the store.
    pub fn read(&mut self, base: Option<&Touches>, doc: &Automerge, doc_id: &str) {
        let start = base
            .filter(|read| read.heads.iter().all(|head| doc.has_change(head)))
            .map_or(&[][..], |read| read.heads.as_slice());
        if self.start != start || self.extra.heads.iter().any(|head| !doc.has_change(head)) {
            self.start = start.to_vec();
            self.extra = Touches {
                heads: self.start.clone(),
                invoked_heads: self.start.clone(),
                ..Touches::default()
            };
        }
        self.extra.read(doc, doc_id);
    }

    /// The versions in the same store reading passed to the last read, then the draft's.
    pub fn versions_of<'a>(
        &'a self,
        base: Option<&'a Touches>,
        id: &str,
    ) -> impl Iterator<Item = &'a Version> {
        base.filter(|read| read.heads == self.start)
            .and_then(|read| read.versions_of(id))
            .into_iter()
            .flatten()
            .chain(self.extra.versions_of(id).into_iter().flatten())
    }
}

/// A change an invocation made, as one step of its invoker's: what an undo of theirs takes
/// back, and an undo they made, which a redo takes back in turn.
#[derive(Clone, Debug)]
pub struct InvokedStep {
    /// Who invoked it.
    pub by: tilo_member_types::Actor,
    /// When it was invoked, as its stamp says.
    pub moment: u64,
    /// Its change's first operation: what orders the changes of one moment.
    pub op: u64,
    /// The invocation it is of.
    pub invocation: String,
    /// The invocation an undo takes back; `None` for any other step.
    pub undoes: Option<String>,
    /// The gesture it is one call of: the letters of a burst of typing, each a press its window
    /// signed, are one step.
    pub gesture: Option<String>,
}

impl InvokedStep {
    /// The step a stamp names, or `None` for a change that is no one's step: what makes a record,
    /// housekeeping and content from outside, and a change no call names.
    fn of(stamp: Stamp, op: u64) -> Option<Self> {
        // What makes a record is the platform's, not the step of a person naming the record's
        // kind: a root made at a host's start names the person it made it for, and undo would
        // otherwise take that making back instead of their last edit.
        if stamp.verb == tilo_actions::CREATE_ACTION || stamp.invocation.is_empty() {
            return None;
        }
        // Housekeeping and content from outside are no one's step ([`tilo_actions::ChangeKind`]).
        if stamp
            .context
            .as_ref()
            .is_some_and(|context| !context.change.is_content())
        {
            return None;
        }
        Some(Self {
            by: stamp.invoked_by()?,
            moment: stamp.moment,
            op,
            gesture: stamp
                .context
                .as_ref()
                .and_then(|context| context.gesture)
                .map(|gesture| gesture.0.to_string()),
            invocation: stamp.invocation,
            undoes: stamp.undoes,
        })
    }
}

impl Touches {
    /// The resources the document has versions of, as far as it was read: those it holds and
    /// those it held once.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.by_id.keys().map(String::as_str)
    }

    /// The versions of `id`, oldest first, in the document `doc_id` as it is now: the changes
    /// it took since the last read are read first.
    pub fn of(&mut self, doc: &Automerge, doc_id: &str, id: &str) -> Vec<Version> {
        self.read(doc, doc_id);
        self.by_id.get(id).cloned().unwrap_or_default()
    }

    /// The versions of the resource `parent` the changes of this document made, oldest
    /// first: each change that made a resource nested in it, or removed one of `removed` (the
    /// kinds and ids of those removed from it).
    pub fn nested(
        &mut self,
        doc: &Automerge,
        doc_id: &str,
        parent: &str,
        removed: &std::collections::BTreeSet<(String, String)>,
    ) -> Vec<Version> {
        self.read(doc, doc_id);
        let mut picked: Vec<(usize, usize, Nested)> = Vec::new();
        for (step, at, kind, id) in self.made_in.get(parent).into_iter().flatten() {
            picked.push((
                *step,
                *at,
                Nested {
                    kind: kind.clone(),
                    id: id.clone(),
                    made: true,
                },
            ));
        }
        for (kind, id) in removed {
            for (step, at) in self.removed_by.get(id).into_iter().flatten() {
                picked.push((
                    *step,
                    *at,
                    Nested {
                        kind: kind.clone(),
                        id: id.clone(),
                        made: false,
                    },
                ));
            }
        }
        picked.sort_by_key(|(step, at, _)| (*step, *at));
        let mut versions: Vec<(usize, Version)> = Vec::new();
        for (step, _, nested) in picked {
            match versions.last_mut() {
                Some((last, version)) if *last == step => version.nested.push(nested),
                _ => {
                    if let Some(version) = self.steps.get(step) {
                        let mut version = version.clone();
                        version.nested.push(nested);
                        versions.push((step, version));
                    }
                }
            }
        }
        versions.into_iter().map(|(_, version)| version).collect()
    }

    /// The first of [`Self::nested`], or its last with `last`, read without building the rest:
    /// a root's versions name every item each change put in it, and one end of its history is
    /// one step and the items of that step.
    pub fn nested_end(
        &mut self,
        doc: &Automerge,
        doc_id: &str,
        parent: &str,
        removed: &std::collections::BTreeSet<(String, String)>,
        last: bool,
    ) -> Option<Version> {
        self.read(doc, doc_id);
        let made = self
            .made_in
            .get(parent)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let steps = made.iter().map(|(step, ..)| *step).chain(
            removed
                .iter()
                .flat_map(|(_, id)| self.removed_by.get(id).into_iter().flatten())
                .map(|(step, _)| *step),
        );
        let step = if last { steps.max() } else { steps.min() }?;
        let mut picked: Vec<(usize, Nested)> = made
            .iter()
            .filter(|(at_step, ..)| *at_step == step)
            .map(|(_, at, kind, id)| {
                (
                    *at,
                    Nested {
                        kind: kind.clone(),
                        id: id.clone(),
                        made: true,
                    },
                )
            })
            .collect();
        for (kind, id) in removed {
            for (at_step, at) in self.removed_by.get(id).into_iter().flatten() {
                if *at_step == step {
                    picked.push((
                        *at,
                        Nested {
                            kind: kind.clone(),
                            id: id.clone(),
                            made: false,
                        },
                    ));
                }
            }
        }
        picked.sort_by_key(|(at, _)| *at);
        let mut version = self.steps.get(step)?.clone();
        version
            .nested
            .extend(picked.into_iter().map(|(_, nested)| nested));
        Some(version)
    }

    /// The resources of this document by their newest version, most recent first, each with
    /// that version's place in the order and its kind when a change named it, as last read
    /// ([`Self::read`]).
    pub fn by_newest(&self) -> impl Iterator<Item = ((u64, u64), &str, Option<&str>)> {
        self.by_newest.iter().map(|(std::cmp::Reverse(at), id)| {
            let kind = self.newest_of.get(id).and_then(|(_, kind)| kind.as_deref());
            (*at, id.as_str(), kind)
        })
    }

    /// The versions of `id` as last read, oldest first.
    pub fn versions_of(&self, id: &str) -> Option<&Vec<Version>> {
        self.by_id.get(id)
    }

    /// The invocation steps as last read by [`Self::read`] or [`Self::read_invoked`].
    pub fn invoked(&self) -> &[InvokedStep] {
        &self.invoked
    }

    /// Undo and Redo only need the labels and operation numbers. On a cold
    /// start leave decoding edits and finding their paths to a version read.
    pub fn read_invoked(&mut self, doc: &Automerge) -> &[InvokedStep] {
        let heads = doc.get_heads();
        if self.invoked_heads != heads {
            if self.invoked_heads.iter().any(|head| !doc.has_change(head)) {
                self.invoked.clear();
                self.invoked_heads.clear();
            }
            self.invoked.extend(
                doc.get_changes_meta(&self.invoked_heads)
                    .into_iter()
                    .filter_map(|meta| {
                        InvokedStep::of(Stamp::of_message(meta.message.as_deref()?)?, meta.start_op)
                    }),
            );
            self.invoked_heads = heads;
        }
        self.invoked()
    }

    /// Read the changes the document took since the last read. Versions read from changes the
    /// document does not hold (a staged copy's, never taken in) are let go first, and the
    /// document is read again from its start.
    pub fn read(&mut self, doc: &Automerge, doc_id: &str) {
        let heads = doc.get_heads();
        if heads != self.heads && self.heads.iter().any(|head| !doc.has_change(head)) {
            *self = Self::default();
        }
        if heads != self.heads {
            let changes = doc.get_changes(&self.heads);
            self.take(doc, doc_id, &changes, heads);
        } else if self.invoked_heads != heads {
            // A steps-only read may have seen a draft that was abandoned.
            self.read_invoked(doc);
        }
    }

    /// Read `doc` from its start, whose every change `changes` holds as
    /// `doc.get_changes(&[])` gives them: a caller that walks them already reads them once.
    pub fn read_whole(&mut self, doc: &Automerge, doc_id: &str, changes: &[automerge::Change]) {
        *self = Self::default();
        self.take(doc, doc_id, changes, doc.get_heads());
    }

    /// Take the versions `changes` of `doc` made, the changes past the last read, which leave
    /// the document at `heads`.
    fn take(
        &mut self,
        doc: &Automerge,
        doc_id: &str,
        changes: &[automerge::Change],
        heads: Vec<automerge::ChangeHash>,
    ) {
        // When the two readings are in step, reuse the changes already
        // fetched for versions. Otherwise catch up from the labels alone.
        let together = self.invoked_heads == self.heads;
        if together {
            self.invoked_heads.clone_from(&heads);
        } else {
            self.read_invoked(doc);
        }
        for change in changes {
            tilo_actions::profiling::measure("history.change.read", || ());
            if together
                && let Some(step) = Stamp::of(change)
                    .and_then(|stamp| InvokedStep::of(stamp, change.start_op().get()))
            {
                self.invoked.push(step);
            }
            if let Some((id, version)) = checkpoint(change) {
                self.by_id.entry(id).or_default().push(version);
                continue;
            }
            let Some((touched, _)) = crate::touch::touched(doc, doc_id, change) else {
                continue;
            };
            let step = self.steps.len();
            let mut stepped = false;
            for (at, (resource, touch)) in touched.resources.iter().enumerate() {
                let version = version(change, touch);
                if touch.made
                    && let (Some(parent), Some(kind)) = (&touch.parent, &touch.kind)
                {
                    self.made_in.entry(parent.clone()).or_default().push((
                        step,
                        at,
                        kind.clone(),
                        resource.clone(),
                    ));
                    stepped = true;
                }
                if touch.removed {
                    self.removed_by
                        .entry(resource.clone())
                        .or_default()
                        .push((step, at));
                    stepped = true;
                }
                if stepped && self.steps.len() == step {
                    self.steps.push(Version {
                        kind: VersionKind::Changed,
                        fields: Vec::new(),
                        content: false,
                        ..version.clone()
                    });
                }
                let at = version.order();
                let kind = touch.kind.clone();
                match self.newest_of.get_mut(resource) {
                    Some((was, held_kind)) => {
                        self.by_newest
                            .remove(&(std::cmp::Reverse(*was), resource.clone()));
                        *was = at;
                        if kind.is_some() {
                            *held_kind = kind;
                        }
                    }
                    None => {
                        self.newest_of.insert(resource.clone(), (at, kind));
                    }
                }
                self.by_newest
                    .insert((std::cmp::Reverse(at), resource.clone()));
                self.by_id
                    .entry(resource.clone())
                    .or_default()
                    .push(version);
            }
        }
        self.heads = heads;
    }
}

/// The versions the changes of the document `doc_id` whose stamp `stamped` admits made, oldest
/// first, each with the id of the resource it is a version of.
pub fn stamped(
    doc: &Automerge,
    doc_id: &str,
    stamped: &dyn Fn(&Stamp) -> bool,
) -> Vec<(Version, String)> {
    let mut versions = Vec::new();
    for change in doc.get_changes(&[]) {
        if !Stamp::of(&change).is_some_and(|stamp| stamped(&stamp)) {
            continue;
        }
        let Some((touched, _)) = crate::touch::touched(doc, doc_id, &change) else {
            continue;
        };
        for (id, touch) in &touched.resources {
            versions.push((version(&change, touch), id.clone()));
        }
    }
    versions
}

/// What `change` of the document `doc_id` (applied to `doc`) did to each resource it touched;
/// `None` for a change that writes where the store keeps nothing.
#[must_use]
pub fn touched_by(
    doc: &Automerge,
    doc_id: &str,
    change: &automerge::Change,
) -> Option<crate::touch::Touched> {
    crate::touch::touched(doc, doc_id, change).map(|(touched, _)| touched)
}

/// The resource a checkpoint names, and the version it is of it: a change with no operations,
/// stamped with the checkpoint's verb, its name and the resource's id.
fn checkpoint(change: &automerge::Change) -> Option<(String, Version)> {
    if !change.is_empty() {
        return None;
    }
    let stamp = Stamp::of(change).filter(|stamp| stamp.verb == Stamp::CHECKPOINT_VERB)?;
    let id = stamp.args.get(1)?.as_str()?.to_owned();
    Some((
        id,
        Version {
            stamp: Some(stamp),
            kind: VersionKind::Changed,
            made: false,
            fields: Vec::new(),
            content: false,
            change: change.hash().to_string(),
            op: change.start_op().get(),
            parent: None,
            nested: Vec::new(),
        },
    ))
}

/// The version `change` is of a resource it touched as `touch` says.
fn version(change: &automerge::Change, touch: &crate::touch::Touch) -> Version {
    let stamp = Stamp::of(change);
    // A restore that brings a removed resource back makes its object again: that is the step
    // through history it is, never the record's making.
    let kind = if touch.made && !restored(stamp.as_ref()) {
        VersionKind::Made
    } else if touch.removed {
        VersionKind::Removed
    } else {
        VersionKind::Changed
    };
    Version {
        stamp,
        kind,
        made: touch.made,
        fields: touch.fields.iter().cloned().collect(),
        content: touch.content,
        change: change.hash().to_string(),
        op: change.start_op().get(),
        parent: None,
        nested: Vec::new(),
    }
}

/// Whether `stamp` is a step that brings an earlier version back: the platform's own verb for it,
/// or the history step the store stamped the change with.
fn restored(stamp: Option<&Stamp>) -> bool {
    use tilo_actions::{Did, HistoryOp};
    let Some(stamp) = stamp else {
        return false;
    };
    stamp.verb == Stamp::RESTORE_VERB
        || matches!(
            stamp.context.as_deref().and_then(|context| context.what.as_ref()),
            Some(Did::History(step)) if step.op == HistoryOp::Restore
        )
}

#[cfg(test)]
mod tests {
    use automerge::transaction::{CommitOptions, Transactable as _};
    use automerge::{AutoCommit, ROOT};

    use super::{Stamp, Touches};

    /// Ada's call `invocation` writes a field of the record `r:task` in `doc`.
    fn invoked(doc: &mut AutoCommit, invocation: &str, moment: u64) {
        let stamp = Stamp {
            verb: "rename".to_owned(),
            invoker: Stamp::by(&tilo_member_types::Actor::from(
                tilo_member_types::MemberId::person("ada"),
            )),
            invocation: invocation.to_owned(),
            moment,
            ..Stamp::default()
        };
        doc.put(ROOT, invocation, moment).unwrap();
        doc.commit_with(CommitOptions::default().with_message(stamp.message()));
    }

    fn invocations(touches: &Touches) -> Vec<&str> {
        touches
            .invoked()
            .iter()
            .map(|step| step.invocation.as_str())
            .collect()
    }

    /// The steps read of a draft the document never took in are let go with the rest of what was
    /// read of it: the document as it stands names only its own steps, read once each.
    #[test]
    fn a_draft_never_taken_in_leaves_no_step_behind() {
        let mut doc = AutoCommit::new();
        invoked(&mut doc, "first", 1);
        let mut draft = doc.fork();
        invoked(&mut draft, "drafted", 2);

        let mut touches = Touches::default();
        touches.read_invoked(draft.document());
        assert_eq!(invocations(&touches), ["first", "drafted"]);
        touches.read(draft.document(), "store");
        assert_eq!(invocations(&touches), ["first", "drafted"]);

        touches.read(doc.document(), "store");
        assert_eq!(
            invocations(&touches),
            ["first"],
            "the draft's step went with it"
        );

        invoked(&mut doc, "second", 3);
        touches.read_invoked(doc.document());
        touches.read(doc.document(), "store");
        assert_eq!(
            invocations(&touches),
            ["first", "second"],
            "a step taken in after is read once"
        );
    }
}
