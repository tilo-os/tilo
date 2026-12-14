//! Proposal book and per-kind approval/silence rules.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tilo_actions::MemberId;
use tilo_actions::remote::person_events::SetUp;
use tilo_actions::remote::person_initiative::{
    self as pi, Kind, Proposal, Proposals, Propose, ProposedTask, State,
};

use super::super::events::{Definition, told_as_of};

const MAX_KEPT: usize = 200;

/// Chosen by the host path. The model cannot mark a proposal as an
/// observation or remove that provenance on a retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Assistant,
    Observation,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Made {
    declined: u32,
    /// A standing decision belongs to the agent the person actually approved.
    /// An older bare `always` flag names no agent, so requires fresh consent.
    #[serde(skip_serializing_if = "Option::is_none")]
    always_for: Option<MemberId>,
}

impl Made {
    const fn quiet(&self) -> bool {
        self.declined >= pi::QUIET_AFTER
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InTracker {
    Unknown,
    Waits,
    Given,
    Dropped,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Book {
    proposals: Vec<Proposal>,
    kinds: BTreeMap<String, Made>,
    /// Who proposed each task, independently of the task's initial (empty) assignment.
    /// Old books lack this information: never infer an actor from a title or pick a
    /// different assistant because the one that proposed the task has since retired.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    proposers: BTreeMap<String, MemberId>,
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
    pub(super) fn waiting_summary(&self) -> Vec<(String, String, String)> {
        self.proposals
            .iter()
            .filter(|p| p.state.waits())
            .map(|p| (p.id.clone(), p.kind.clone(), p.title.clone()))
            .collect()
    }

    pub(super) fn quiet_and_always(&self) -> (Vec<&str>, Vec<&str>) {
        let of = |f: fn(&Made) -> bool| {
            self.kinds
                .iter()
                .filter(|(_, m)| f(m))
                .map(|(k, _)| k.as_str())
                .collect()
        };
        (of(Made::quiet), of(|m| m.always_for.is_some()))
    }

    pub(super) fn waiting_titles(&self) -> Vec<&str> {
        self.proposals
            .iter()
            .filter(|p| p.state.waits())
            .map(|p| p.title.as_str())
            .collect()
    }

    pub(super) fn matches(
        &self,
        proposal: &Proposal,
        wanted: &Propose,
        proposer: &MemberId,
    ) -> bool {
        self.proposers.get(&proposal.id) == Some(proposer)
            && proposal.kind == wanted.kind
            && proposal.title == wanted.title
            && proposal.why == wanted.why
            && proposal.event == wanted.event
    }

    pub(super) fn propose(
        &mut self,
        wanted: Propose,
        id: String,
        look: Option<String>,
        now_ms: i64,
        proposer: &MemberId,
        source: Source,
    ) -> Result<Proposal, String> {
        let from_context = source == Source::Observation;
        if from_context && wanted.event.is_some() {
            return Err("a context suggestion can only propose an unassigned task".into());
        }
        if let Some(made) = self.kinds.get(&wanted.kind).filter(|m| m.quiet()) {
            return Err(format!(
                "your person turned `{}` down {} times: it is not proposed again until they say so",
                wanted.kind, made.declined
            ));
        }
        if let Some(waits) = self
            .proposals
            .iter()
            .find(|p| p.state.waits() && self.matches(p, &wanted, proposer))
        {
            if waits.from_context != from_context {
                // Do not link automatic resolution to a task the person asked
                // for directly, or start an observation as a manual request.
                return Err("an equivalent proposal is already waiting for a decision".into());
            }
            return Ok(waits.clone());
        }
        if self.proposals.iter().filter(|p| p.state.waits()).count() >= pi::MAX_WAITING {
            return Err(format!(
                "{} proposals wait for your person already: propose more once they decided some",
                pi::MAX_WAITING
            ));
        }
        let proposal = Proposal {
            id,
            kind: wanted.kind,
            title: wanted.title,
            why: wanted.why,
            from_context,
            task: None,
            event: wanted.event,
            state: State::Proposed,
            proposed_at_ms: now_ms,
            decided_at_ms: None,
            look,
            set_up: None,
        };
        self.proposers.insert(proposal.id.clone(), proposer.clone());
        self.proposals.push(proposal.clone());
        while self.proposals.len() > MAX_KEPT {
            let Some(oldest) = self.proposals.iter().position(|p| !p.state.waits()) else {
                break;
            };
            let old = self.proposals.remove(oldest);
            self.proposers.remove(&old.id);
        }
        Ok(proposal)
    }

    pub(super) fn get(&self, id: &str) -> Result<&Proposal, String> {
        self.proposals
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| "you keep no such proposal here".into())
    }

    pub(super) fn proposer(&self, id: &str) -> Option<&MemberId> {
        self.proposers.get(id)
    }

    pub(super) fn starts_on_filing(&self, proposal: &Proposal) -> bool {
        !proposal.from_context
            && proposal.event.is_none()
            && proposal.task.is_none()
            && self
                .kinds
                .get(&proposal.kind)
                .and_then(|m| m.always_for.as_ref())
                .is_some_and(|approved| self.proposer(&proposal.id) == Some(approved))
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
            made.always_for = self.proposers.get(id).cloned();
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
            made.always_for = None;
        }
        Ok(declined)
    }

    pub(super) fn ask_first(&mut self, kind: &str) {
        if let Some(m) = self.kinds.get_mut(kind) {
            m.always_for = None;
        }
        self.kinds.retain(|_, m| *m != Made::default());
    }

    pub(super) fn propose_again(&mut self, kind: &str) {
        if let Some(m) = self.kinds.get_mut(kind) {
            m.declined = 0;
        }
        self.kinds.retain(|_, m| *m != Made::default());
    }

    pub(super) fn stands_as(
        &mut self,
        id: &str,
        task: ProposedTask,
        started: bool,
    ) -> Result<Proposal, String> {
        let p = self.get_mut(id)?;
        if started && p.from_context {
            return Err("a context suggestion needs the person's approval".into());
        }
        p.task = Some(task);
        if started {
            p.state = State::Started;
            p.decided_at_ms = Some(p.proposed_at_ms);
        }
        Ok(p.clone())
    }

    pub(super) fn set_up_as(&mut self, id: &str, event: String) {
        if let Ok(p) = self.get_mut(id) {
            p.set_up = Some(event);
        }
    }

    pub(super) fn withdraw(&mut self, id: &str) {
        self.proposals.retain(|p| p.id != id);
        self.proposers.remove(id);
    }

    pub(super) fn waiting_tasks(&self) -> impl Iterator<Item = (&Proposal, &ProposedTask)> {
        self.proposals
            .iter()
            .filter(|p| p.state.waits())
            .filter_map(|p| Some((p, p.task.as_ref()?)))
    }

    pub(super) fn reconcile(
        &mut self,
        in_tracker: impl Fn(&str) -> InTracker,
        now_ms: i64,
    ) -> bool {
        let mut changed = false;
        for p in &mut self.proposals {
            let Some(task) = p.task.as_ref().filter(|_| p.state.waits()) else {
                continue;
            };
            // Cancellation in a shared tracker does not establish a personal preference.
            // Only an explicit decline should make a kind of proposal quieter.
            p.state = match in_tracker(&task.issue) {
                InTracker::Given => State::Accepted,
                InTracker::Dropped => State::Declined,
                InTracker::Waits | InTracker::Unknown => continue,
            };
            p.decided_at_ms = Some(now_ms);
            changed = true;
        }
        changed
    }

    pub(super) fn listed(&self) -> Proposals {
        Proposals {
            context_suggestions: false,
            draft_seconds: 0,
            proposals: self.proposals.iter().rev().cloned().collect(),
            kinds: self
                .kinds
                .iter()
                .map(|(k, m)| Kind {
                    kind: k.clone(),
                    declined: m.declined,
                    quiet: m.quiet(),
                    always: m.always_for.is_some(),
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
        b.propose(
            wanted(k, t),
            id.into(),
            None,
            1,
            &scout(),
            Source::Assistant,
        )
    }

    fn scout() -> MemberId {
        MemberId::agent("scout", hex::encode([1_u8; 32]))
    }

    #[test]
    fn an_unknown_projection_neither_accepts_nor_teaches_a_decline() {
        let mut book = Book::default();
        for id in ["one", "two"] {
            prop(&mut book, "review", id, id).unwrap();
            book.stands_as(
                id,
                ProposedTask {
                    issue: format!("tl:so.tilo.tasks:{id}"),
                    number: None,
                },
                false,
            )
            .unwrap();
        }
        let before = book.listed();
        assert!(!book.reconcile(|_| InTracker::Unknown, 2));
        assert_eq!(book.listed(), before);
        assert!(book.reconcile(|_| InTracker::Dropped, 3));
        assert!(book.listed().kinds.is_empty());
        assert!(prop(&mut book, "review", "next", "next").is_ok());
    }

    #[test]
    fn standing_consent_is_bound_to_the_proposer_and_survives_a_restart() {
        let mut book = Book::default();
        prop(&mut book, "review", "Review March", "a").unwrap();
        book.accept("a", true, 2).unwrap();
        let serialized = serde_json::to_value(&book).unwrap();
        let mut restored = serde_json::from_value::<Book>(serialized).unwrap();
        let authorized = prop(&mut restored, "review", "Review April", "b").unwrap();
        assert!(restored.starts_on_filing(&authorized));
        let other = MemberId::agent("writer", hex::encode([1_u8; 32]));
        let independent = restored
            .propose(
                wanted("review", "Review April"),
                "c".into(),
                None,
                3,
                &other,
                Source::Assistant,
            )
            .unwrap();
        assert_ne!(authorized.id, independent.id);
        assert!(!restored.starts_on_filing(&independent));
        restored.ask_first("review");
        assert!(!restored.starts_on_filing(&authorized));

        let mut legacy: Book = serde_json::from_value(serde_json::json!({
            "kinds": {"review": {"declined":0, "always":true}},
            "proposals":[{"id":"prior", "title":"March", "why":"Proof", "kind":"review", "state":"proposed","proposedAtMs":4}]
        })).unwrap();
        assert!(legacy.proposer("prior").is_none());
        let next = prop(&mut legacy, "review", "Review April", "new").unwrap();
        assert!(!legacy.starts_on_filing(&next));
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated proposal lifecycle unit test"
    )]
    fn silence_always_dedup_caps_reconcile_and_bounds() {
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

        let mut b3 = Book::default();
        prop(&mut b3, "file-receipts", "March", "a").unwrap();
        b3.accept("a", true, 2).unwrap();
        let april = prop(&mut b3, "file-receipts", "April", "b").unwrap();
        assert!(b3.starts_on_filing(&april));
        assert_eq!(b3.get("b").unwrap().state, State::Proposed);
        let filed = b3
            .stands_as(
                "b",
                ProposedTask {
                    issue: "b-task".into(),
                    number: None,
                },
                true,
            )
            .unwrap();
        assert_eq!(filed.state, State::Started);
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
            b3.propose(ev_p, "c".into(), None, 3, &scout(), Source::Assistant)
                .unwrap()
                .state,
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
                false,
            )
            .unwrap();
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
