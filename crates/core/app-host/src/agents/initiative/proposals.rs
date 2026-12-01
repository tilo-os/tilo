//! Proposal book and per-kind approval/silence rules.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tilo_actions::remote::person_events::SetUp;
use tilo_actions::remote::person_initiative::{
    self as pi, Kind, Proposal, Proposals, Propose, ProposedTask, State,
};

use super::super::events::{Definition, told_as_of};

const MAX_KEPT: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Made {
    declined: u32,
    always: bool,
}

impl Made {
    const fn quiet(self) -> bool {
        self.declined >= pi::QUIET_AFTER
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InTracker {
    Waits,
    Given,
    Dropped,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Book {
    proposals: Vec<Proposal>,
    kinds: BTreeMap<String, Made>,
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn checked(wanted: Propose) -> Result<Propose, String> {
    let kind = pi::kind_word(&wanted.kind).ok_or_else(|| {
        format!(
            "a kind is your own short word for this sort of work, at most {} bytes",
            pi::MAX_KIND_BYTES
        )
    })?;
    let title = one_line(&wanted.title);
    if title.is_empty() || title.chars().count() > pi::MAX_TITLE_CHARS {
        return Err(format!(
            "a proposal has a title of at most {} characters",
            pi::MAX_TITLE_CHARS
        ));
    }
    let why = one_line(&wanted.why);
    if why.is_empty() || why.chars().count() > pi::MAX_WHY_CHARS {
        return Err(format!(
            "a proposal says why in one line of at most {} characters",
            pi::MAX_WHY_CHARS
        ));
    }
    let event = wanted
        .event
        .map(|ev| -> Result<SetUp, String> {
            let c = Definition {
                id: String::new(),
                name: ev.name.clone(),
                when: ev.when.clone(),
                only_if: ev.only_if.clone(),
                every: ev.every,
                instruction: ev.instruction.clone(),
                told_as: told_as_of(ev.told_as.as_deref().unwrap_or_default())?,
                set_up_at_ms: 0,
            }
            .checked()?;
            Ok(SetUp {
                name: c.name,
                when: c.when,
                only_if: c.only_if,
                every: c.every,
                instruction: c.instruction,
                ..ev
            })
        })
        .transpose()?;
    Ok(Propose {
        kind,
        title,
        why,
        event,
    })
}

impl Book {
    fn made(&self, kind: &str) -> Made {
        self.kinds.get(kind).copied().unwrap_or_default()
    }

    pub(super) fn waiting_summary(&self) -> Vec<(String, String, String)> {
        self.proposals
            .iter()
            .filter(|p| p.state.waits())
            .map(|p| (p.id.clone(), p.kind.clone(), p.title.clone()))
            .collect()
    }

    pub(super) fn quiet_and_always(&self) -> (Vec<&str>, Vec<&str>) {
        let of = |f: fn(Made) -> bool| {
            self.kinds
                .iter()
                .filter(|(_, m)| f(**m))
                .map(|(k, _)| k.as_str())
                .collect()
        };
        (of(Made::quiet), of(|m| m.always))
    }

    pub(super) fn waiting_titles(&self) -> Vec<&str> {
        self.proposals
            .iter()
            .filter(|p| p.state.waits())
            .map(|p| p.title.as_str())
            .collect()
    }

    pub(super) fn propose(
        &mut self,
        wanted: Propose,
        id: String,
        look: Option<String>,
        now_ms: i64,
    ) -> Result<Proposal, String> {
        let made = self.made(&wanted.kind);
        if made.quiet() {
            return Err(format!(
                "your person turned `{}` down {} times: it is not proposed again until they say so",
                wanted.kind, made.declined
            ));
        }
        if let Some(waits) = self
            .proposals
            .iter()
            .find(|p| p.state.waits() && p.kind == wanted.kind && p.title == wanted.title)
        {
            return Ok(waits.clone());
        }
        if self.proposals.iter().filter(|p| p.state.waits()).count() >= pi::MAX_WAITING {
            return Err(format!(
                "{} proposals wait for your person already: propose more once they decided some",
                pi::MAX_WAITING
            ));
        }
        let started = made.always && wanted.event.is_none();
        let proposal = Proposal {
            id,
            kind: wanted.kind,
            title: wanted.title,
            why: wanted.why,
            task: None,
            event: wanted.event,
            state: if started {
                State::Started
            } else {
                State::Proposed
            },
            proposed_at_ms: now_ms,
            decided_at_ms: started.then_some(now_ms),
            look,
            set_up: None,
        };
        self.proposals.push(proposal.clone());
        while self.proposals.len() > MAX_KEPT {
            let Some(oldest) = self.proposals.iter().position(|p| !p.state.waits()) else {
                break;
            };
            self.proposals.remove(oldest);
        }
        Ok(proposal)
    }

    pub(super) fn get(&self, id: &str) -> Result<&Proposal, String> {
        self.proposals
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| "you keep no such proposal here".into())
    }

    fn get_mut(&mut self, id: &str) -> Result<&mut Proposal, String> {
        self.proposals
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| "you keep no such proposal here".into())
    }

    pub(super) fn accept(
        &mut self,
        id: &str,
        always: bool,
        now_ms: i64,
    ) -> Result<Proposal, String> {
        let p = self.get_mut(id)?;
        match p.state {
            State::Declined => {
                return Err("it was turned down: it has to be proposed again".into());
            }
            State::Proposed => {
                p.state = State::Accepted;
                p.decided_at_ms = Some(now_ms);
            }
            State::Accepted | State::Started => {}
        }
        let accepted = p.clone();
        if always {
            let made = self.kinds.entry(accepted.kind.clone()).or_default();
            made.always = true;
            made.declined = 0;
        }
        Ok(accepted)
    }

    pub(super) fn decline(&mut self, id: &str, now_ms: i64) -> Result<Proposal, String> {
        let p = self.get_mut(id)?;
        match p.state {
            State::Declined => return Ok(p.clone()),
            State::Accepted | State::Started => {
                return Err("its work was begun already: stop it where it is worked on".into());
            }
            State::Proposed => {
                p.state = State::Declined;
                p.decided_at_ms = Some(now_ms);
            }
        }
        let declined = p.clone();
        let made = self.kinds.entry(declined.kind.clone()).or_default();
        made.declined = made.declined.saturating_add(1);
        if made.quiet() {
            made.always = false;
        }
        Ok(declined)
    }

    pub(super) fn waits_again(&mut self, id: &str) {
        if let Ok(p) = self.get_mut(id)
            && p.state == State::Accepted
        {
            p.state = State::Proposed;
            p.decided_at_ms = None;
            p.set_up = None;
        }
    }

    pub(super) fn ask_first(&mut self, kind: &str) {
        if let Some(m) = self.kinds.get_mut(kind) {
            m.always = false;
        }
        self.kinds.retain(|_, m| *m != Made::default());
    }

    pub(super) fn propose_again(&mut self, kind: &str) {
        if let Some(m) = self.kinds.get_mut(kind) {
            m.declined = 0;
        }
        self.kinds.retain(|_, m| *m != Made::default());
    }

    pub(super) fn stands_as(&mut self, id: &str, task: ProposedTask) {
        if let Ok(p) = self.get_mut(id) {
            p.task = Some(task);
        }
    }

    pub(super) fn set_up_as(&mut self, id: &str, event: String) {
        if let Ok(p) = self.get_mut(id) {
            p.set_up = Some(event);
        }
    }

    pub(super) fn withdraw(&mut self, id: &str) {
        self.proposals.retain(|p| p.id != id);
    }

    pub(super) fn withdraw_resolved_waiting(
        &mut self,
        ids: &[String],
        resolved_titles: &[String],
    ) -> Vec<Proposal> {
        let lowers: Vec<String> = resolved_titles
            .iter()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| t.len() >= 4)
            .collect();
        let (mut removed, mut kept) = (Vec::new(), Vec::with_capacity(self.proposals.len()));
        for p in self.proposals.drain(..) {
            let matches = p.state.waits()
                && (ids.iter().any(|id| id == &p.id)
                    || lowers.iter().any(|rt| {
                        let pt = p.title.to_ascii_lowercase();
                        pt.contains(rt) || rt.contains(&pt)
                    }));
            if matches {
                removed.push(p);
            } else {
                kept.push(p);
            }
        }
        self.proposals = kept;
        removed
    }

    pub(super) fn waits_in_tracker(&self) -> bool {
        self.proposals
            .iter()
            .any(|p| p.state.waits() && p.task.is_some())
    }

    pub(super) fn reconcile(
        &mut self,
        in_tracker: impl Fn(&str) -> InTracker,
        now_ms: i64,
    ) -> bool {
        let decided: Vec<(String, InTracker)> = self
            .proposals
            .iter()
            .filter(|p| p.state.waits())
            .filter_map(|p| Some((p.id.clone(), in_tracker(&p.task.as_ref()?.issue))))
            .filter(|(_, s)| *s != InTracker::Waits)
            .collect();
        for (id, stands) in &decided {
            let outcome = match stands {
                InTracker::Given => self.accept(id, false, now_ms),
                InTracker::Dropped => self.decline(id, now_ms),
                InTracker::Waits => continue,
            };
            if let Err(error) = outcome {
                tracing::warn!(proposal = %id, %error, "reconcile proposal transition skipped");
            }
        }
        !decided.is_empty()
    }

    pub(super) fn listed(&self) -> Proposals {
        Proposals {
            proposals: self.proposals.iter().rev().cloned().collect(),
            kinds: self
                .kinds
                .iter()
                .map(|(k, m)| Kind {
                    kind: k.clone(),
                    declined: m.declined,
                    quiet: m.quiet(),
                    always: m.always,
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;

    fn wanted(kind: &str, title: &str) -> Propose {
        checked(Propose {
            kind: kind.into(),
            title: title.into(),
            why: "Changed.".into(),
            event: None,
        })
        .unwrap()
    }

    fn prop(b: &mut Book, k: &str, t: &str, id: &str) -> Result<Proposal, String> {
        b.propose(wanted(k, t), id.into(), None, 1)
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated proposal lifecycle unit test"
    )]
    fn silence_always_dedup_caps_reconcile_bounds_and_rollback() {
        let mut b = Book::default();
        for id in ["a", "b"] {
            assert_eq!(
                prop(&mut b, "Compare price pages", &format!("Compare {id}"), id).map(|p| p.state),
                Ok(State::Proposed)
            );
            assert_eq!(b.decline(id, 2).map(|p| p.state), Ok(State::Declined));
        }
        assert!(matches!(
            prop(&mut b, "compare-price-pages", "Compare c", "c"),
            Err(w) if w.contains("turned `compare-price-pages` down 2 times")
        ));
        assert!(prop(&mut b, "review", "Review two", "d").is_ok());
        assert_eq!(
            b.listed().kinds,
            [Kind {
                kind: "compare-price-pages".into(),
                declined: 2,
                quiet: true,
                always: false
            }]
        );
        assert_eq!(
            (b.listed().proposals[0].id.as_str(), b.quiet_and_always()),
            ("d", (vec!["compare-price-pages"], vec![]))
        );
        b.propose_again("compare-price-pages");
        assert!(
            prop(&mut b, "compare-price-pages", "Compare c", "c").is_ok()
                && b.listed().kinds.is_empty()
        );

        let mut b2 = Book::default();
        prop(&mut b2, "tidy", "Notes", "a").unwrap();
        b2.decline("a", 2).unwrap();
        b2.decline("a", 3).unwrap();
        assert!(b2.listed().kinds[0].declined == 1 && b2.accept("a", false, 4).is_err());
        prop(&mut b2, "tidy", "Files", "b").unwrap();
        assert_eq!(
            b2.accept("b", false, 5).map(|p| p.state),
            Ok(State::Accepted)
        );
        assert_eq!(
            b2.accept("b", false, 6).map(|p| p.decided_at_ms),
            Ok(Some(5))
        );
        assert!(b2.decline("b", 7).is_err() && b2.decline("nobody", 8).is_err());
        b2.set_up_as("b", "ev".into());
        b2.waits_again("b");
        assert_eq!(
            (
                b2.get("b").unwrap().state,
                b2.get("b").unwrap().set_up.clone()
            ),
            (State::Proposed, None)
        );
        b2.waits_again("a");
        assert_eq!(b2.get("a").unwrap().state, State::Declined);

        let mut b3 = Book::default();
        prop(&mut b3, "file-receipts", "March", "a").unwrap();
        b3.accept("a", true, 2).unwrap();
        assert_eq!(
            prop(&mut b3, "file-receipts", "April", "b").unwrap().state,
            State::Started
        );
        let ev_p = checked(Propose {
            event: Some(SetUp {
                name: "R".into(),
                when: "every day at 18:00".into(),
                instruction: "File.".into(),
                ..SetUp::default()
            }),
            ..wanted("file-receipts", "Ev")
        })
        .unwrap();
        assert_eq!(
            b3.propose(ev_p, "c".into(), None, 3).unwrap().state,
            State::Proposed
        );
        b3.ask_first("file-receipts");
        assert_eq!(
            prop(&mut b3, "file-receipts", "May", "d").unwrap().state,
            State::Proposed
        );

        let mut b4 = Book::default();
        let first = prop(&mut b4, "tidy", "Tidy the notes", "a").unwrap();
        assert_eq!(
            prop(&mut b4, "tidy", "  Tidy   the notes ", "b").unwrap(),
            first
        );
        for n in 1..pi::MAX_WAITING {
            prop(&mut b4, "tidy", &format!("T {n}"), &n.to_string()).unwrap();
        }
        assert!(matches!(
            prop(&mut b4, "tidy", "More", "m"),
            Err(w) if w.contains("wait for your person already")
        ));
        b4.accept("a", false, 2).unwrap();
        assert!(prop(&mut b4, "tidy", "More", "m").is_ok());

        let mut b5 = Book::default();
        for (id, t) in [("a", "1"), ("b", "2"), ("c", "3")] {
            prop(&mut b5, "tidy", t, id).unwrap();
            b5.stands_as(
                id,
                ProposedTask {
                    issue: format!("issues/{id}"),
                    number: None,
                },
            );
        }
        prop(&mut b5, "tidy", "No task", "e").unwrap();
        assert!(b5.reconcile(
            |i| match i {
                "issues/a" => InTracker::Given,
                "issues/b" => InTracker::Dropped,
                _ => InTracker::Waits,
            },
            9
        ));
        assert_eq!(
            (
                b5.get("a").unwrap().state,
                b5.get("b").unwrap().state,
                b5.get("c").unwrap().state,
                b5.get("e").unwrap().state
            ),
            (
                State::Accepted,
                State::Declined,
                State::Proposed,
                State::Proposed
            )
        );
        assert!(!b5.reconcile(
            |i| if i == "issues/b" {
                InTracker::Dropped
            } else {
                InTracker::Waits
            },
            10
        ));

        let base = || Propose {
            kind: "tidy".into(),
            title: "T".into(),
            why: "A\nB".into(),
            event: None,
        };
        assert_eq!(checked(base()).unwrap().why, "A B");
        assert!(
            checked(Propose {
                kind: " - ".into(),
                ..base()
            })
            .unwrap_err()
            .contains("short word")
        );
        assert!(
            checked(Propose {
                title: " ".into(),
                ..base()
            })
            .unwrap_err()
            .contains("title")
        );
        assert!(
            checked(Propose {
                why: "x".repeat(pi::MAX_WHY_CHARS.saturating_add(1)),
                ..base()
            })
            .unwrap_err()
            .contains("one line")
        );
        assert!(
            checked(Propose {
                event: Some(SetUp {
                    name: "S".into(),
                    when: "in two minutes".into(),
                    instruction: "Hi.".into(),
                    ..SetUp::default()
                }),
                ..base()
            })
            .unwrap_err()
            .contains("once at")
        );

        let mut b6 = Book::default();
        prop(&mut b6, "tidy", "Kept", "waits").unwrap();
        for n in 0..MAX_KEPT.saturating_add(3) {
            let id = n.to_string();
            prop(&mut b6, "tidy", &format!("T {n}"), &id).unwrap();
            b6.accept(&id, false, 2).unwrap();
        }
        assert_eq!(
            (
                b6.proposals.len(),
                b6.proposals[0].id.as_str(),
                b6.proposals[1].id.as_str()
            ),
            (MAX_KEPT, "waits", "4")
        );
    }
}
