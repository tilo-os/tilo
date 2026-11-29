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
        for change in changes {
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
    let kind = if touch.made {
        VersionKind::Made
    } else if touch.removed {
        VersionKind::Removed
    } else {
        VersionKind::Changed
    };
    Version {
        stamp: Stamp::of(change),
        kind,
        fields: touch.fields.iter().cloned().collect(),
        content: touch.content,
        change: change.hash().to_string(),
        op: change.start_op().get(),
        parent: None,
        nested: Vec::new(),
    }
}
