//! One reading of a person's log, as every surface that shows it keeps it.
//!
//! The session's notification centre and a phone's notifications read the same log
//! ([`super::declared::ToldAction::List`]); this keeps what that read says — the place read up to,
//! each thing that still waits, and what changed since the last look — so a surface is shown only
//! what moved and two surfaces cannot disagree about what stands.

use std::collections::BTreeMap;

use super::records::{About, Told, ToldList};

/// What one look at the log changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// The things that now stand, new or changed since the last look, oldest first, and whether
    /// the surface already showed each: one it showed is replaced, not sounded anew.
    pub stood: Vec<(Told, bool)>,
    /// The things that wait no more, by id.
    pub went: Vec<String>,
}

/// A person's log as one surface reads it: the place read up to, and each thing that stands.
#[derive(Clone, Debug, Default)]
pub struct Reader {
    after: u64,
    standing: BTreeMap<String, Told>,
}

impl Reader {
    /// The place in the log this has read up to.
    #[must_use]
    pub fn after(&self) -> u64 {
        self.after
    }

    /// Take the answer `list` as what the log says now: a thing that waits stands or is brought
    /// up to date where it changed, and one that waits no more goes.
    pub fn take(&mut self, list: ToldList) -> Changes {
        self.after = self.after.max(list.newest);
        let mut changes = Changes::default();
        for told in list.told {
            if told.waits() {
                let was = self.standing.get(&told.id);
                let again = was.is_some();
                let moved = was.is_none_or(|was| !shows_same(was, &told));
                self.standing.insert(told.id.clone(), told.clone());
                if moved {
                    changes.stood.push((told, again));
                }
            } else {
                // A surface that kept a notice for it from before a restart finds it here too.
                self.standing.remove(&told.id);
                changes.went.push(told.id);
            }
        }
        changes
    }

    /// The thing `id` as the log last said it, while it stands.
    #[must_use]
    pub fn told(&self, id: &str) -> Option<&Told> {
        self.standing.get(id)
    }

    /// Where the thing `id` is, while it stands.
    #[must_use]
    pub fn about(&self, id: &str) -> Option<&About> {
        self.told(id).and_then(|told| told.about.as_ref())
    }

    /// Each thing that stands, as the log last said it.
    pub fn standing(&self) -> impl Iterator<Item = &Told> {
        self.standing.values()
    }

    /// The things that wait, newest first: what a widget shows, newest at its top.
    #[must_use]
    pub fn waiting(&self) -> Vec<&Told> {
        let mut waiting: Vec<&Told> = self.standing().collect();
        waiting.sort_by_key(|told| (std::cmp::Reverse(told.at_ms), &told.id));
        waiting
    }

    /// Forget the thing `id`: a surface that could not show it shows it again at the next look.
    pub fn forget(&mut self, id: &str) {
        self.standing.remove(id);
    }
}

/// Whether `a` and `b` show the same to a person: what a notice says, not its place in the log or
/// the pushes already made of it.
fn shows_same(a: &Told, b: &Told) -> bool {
    a.kind == b.kind
        && a.from == b.from
        && a.title == b.title
        && a.words == b.words
        && a.about == b.about
        && a.outside == b.outside
        && a.actions == b.actions
        && a.insists.map(|insists| insists.raised) == b.insists.map(|insists| insists.raised)
        && a.at_ms == b.at_ms
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::person_telling::records::{Acknowledged, Insists, Kind};

    /// A thing the person's assistant told them, waiting for them.
    fn waiting(id: &str) -> Told {
        Told {
            id: id.into(),
            kind: Kind::Question,
            title: "Deploy".into(),
            words: "The build is green.".into(),
            reaches: true,
            outside: true,
            at_ms: 7,
            ..Told::default()
        }
    }

    /// A look shows a thing once, shows it again where it changed, and takes it away where it
    /// waits no more.
    #[test]
    fn a_look_shows_only_what_moved() {
        let mut reader = Reader::default();
        let told = waiting("question:ws-1:1");
        let list = |told: Vec<Told>, newest| ToldList { told, newest };
        let first = reader.take(list(vec![told.clone()], 3));
        assert_eq!(first.stood.len(), 1);
        assert!(!first.stood[0].1, "it never stood before");
        assert_eq!(reader.after(), 3);
        assert!(reader.take(list(vec![told.clone()], 3)).stood.is_empty());
        let mut raised = told.clone();
        raised.insists = Some(Insists {
            raised: 2,
            ..Insists::default()
        });
        let again = reader.take(list(vec![raised], 4));
        assert_eq!(again.stood.len(), 1);
        assert!(again.stood[0].1);
        let mut answered = told;
        answered.acknowledged = Some(Acknowledged::default());
        assert_eq!(
            reader.take(list(vec![answered], 5)).went,
            ["question:ws-1:1"]
        );
        assert!(reader.standing().next().is_none());
    }
}
