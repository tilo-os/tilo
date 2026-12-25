//! What a person's agents learned about them: short facts, each with where it came from and
//! when, kept as the person's own record in the workspace.
//!
//! The record is each member's own there (`[resources] own` in Chat's manifest): it reaches
//! that person's devices and nobody else's, and only they, or software acting for them, read or
//! change it. Another member's agent is refused it by the rule that refuses the other member.
//! Chat keeps the kind, beside the workspace's agents, because it serves every agent a person
//! keeps there and not one app.
//!
//! Every turn of the person's agents is told the facts, and the agents write them through the
//! record's verbs: `learn`, `correct`, `forget`. The person changes the same list through the
//! same verbs wherever a view lists it, and asking an agent what it knows reads it too. Nothing
//! holds a second copy.
//!
//! Each fact names the person it was learned about ([`Fact::about`]): the person who wrote it,
//! or whom the agent that wrote it acted for. Where one record holds what an agent learned from
//! several people (a server keeps one per workspace), that is its reader rule: a fact is read,
//! corrected and forgotten for the person it is about and nobody else ([`Fact::is_about`]).
//! What Ada taught her agent is not there for Bo's turn of the same agent, and what Bo teaches
//! it is his.

pub mod dates;

pub use dates::{DateWindow, IsoDate};

use std::collections::BTreeMap;
use tilo_resource::items::item_resource_id;
use tilo_resource::{ActionCx, Collection, Id, Model, NonBlank, Refusal, SearchEntry, resource};

/// The record's kind.
pub const KIND: &str = "chat.learned";

/// The most facts one person's record keeps.
pub const MAX_FACTS: usize = 200;

/// The most one fact says, in bytes: a sentence or two.
pub const MAX_FACT: usize = 400;

/// The most a fact's source says, in bytes.
pub const MAX_SOURCE: usize = 200;

pub const ISO_DATE_LEN: usize = 10;
pub const MAX_AUTHORITY: usize = 64;
pub const AUTHORITY_DECISION_MODEL: &str = "decision_model";
pub const AUTHORITY_LARGE_MODEL: &str = "large_model";
pub const AUTHORITY_PERSON: &str = "person";

/// A single value observed in a source that can be edited. The host identifies
/// the source and property across scans and dates the evidence independently
/// of when the model happened to read it.
#[derive(Model, Default, Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    pub key: String,
    pub observed_ms: i64,
}

/// One thing learned about the person.
#[derive(Model, Default, Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    /// What was learned, in a sentence or two.
    #[model(label)]
    pub text: String,
    /// Where it came from, in words: that the person said so, or the record or message it was
    /// read in.
    pub source: String,
    /// When it was learned or last corrected, in milliseconds since the Unix epoch.
    pub at: i64,
    /// The agent that wrote it down, by its id; `None` where the person wrote it themselves.
    pub by: Option<String>,
    /// The person it was learned about, by their person id: who wrote it down, or whom the
    /// agent that did acted for. `None` where the writer named no person: an agent writing in
    /// the person's own record on their device, which is about them and nobody else.
    pub about: Option<String>,
    /// Inclusive ISO start date (`YYYY-MM-DD`) for time-bounded facts.
    pub starts_on: Option<String>,
    /// Inclusive ISO end date (`YYYY-MM-DD`) for time-bounded facts.
    pub ends_on: Option<String>,
    /// Authority label of whoever wrote or confirmed the fact (`person`, `large_model`, `decision_model`).
    pub authority: Option<String>,
    /// The last verified observation of this property. Keep its identity
    /// through personal corrections so another scan cannot add a competing row.
    pub observation: Option<Observation>,
}

impl Fact {
    /// Whether this fact was learned about `person`: only then is it read, corrected or
    /// forgotten for them.
    #[must_use]
    pub fn is_about(&self, person: &str) -> bool {
        self.about.as_deref() == Some(person)
    }

    #[must_use]
    pub fn authority(&self) -> Option<&str> {
        self.authority.as_deref()
    }

    #[must_use]
    pub fn is_confirmed(&self) -> bool {
        match self.authority.as_deref() {
            Some(AUTHORITY_PERSON) => true,
            Some(_) => false,
            None => self.by.is_none(),
        }
    }
}

/// What a person's agents learned about them, oldest first: each fact with its
/// source, its time and who wrote it down.
#[derive(Model, Default, Debug, Clone, PartialEq)]
#[model(check = Learned::valid)]
pub struct Learned {
    /// The facts: kept, corrected and forgotten only by the record's verbs, so each says where
    /// it came from and when.
    #[model(readonly)]
    pub facts: Collection<Fact>,
    /// A forgotten observation must not be relearned on the next scan.
    /// Retain the member-scoped source key, never the forgotten words.
    #[model(readonly)]
    forgotten: BTreeMap<String, i64>,
}

/// Only separate complete statements. In particular a period inside an
/// identifier or number is part of the evidence.
pub fn statements(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        text = text.trim_start();
        if text.is_empty() {
            return None;
        }
        let end = text
            .match_indices(['.', '!', '?', '。', '！', '？'])
            .find_map(|(i, end)| {
                let next = i.checked_add(end.len())?;
                (matches!(end, "。" | "！" | "？")
                    || text.get(next..)?.starts_with(char::is_whitespace))
                .then_some(next)
            })
            .unwrap_or(text.len());
        let (sentence, rest) = text.split_at(end);
        text = rest;
        Some(sentence.trim_end())
    })
}

// A numbered citation is local to one upload. A reviewer can also group
// statements or omit a value hint, losing the dated property key. Remember
// the declined statement independently in the same member's tombstones.
fn statement_key(person: &str, text: &str) -> String {
    let words = text
        .trim()
        .trim_end_matches(['.', '!', '?', '。', '！', '？'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    format!("{person}:statement:{}", blake3::hash(words.as_bytes()))
}

impl Learned {
    #[must_use]
    pub fn declined_statement(&self, person: &str, text: &str) -> bool {
        statements(text).any(|line| self.forgotten.contains_key(&statement_key(person, line)))
    }

    #[must_use]
    pub fn was_forgotten(&self, person: &str, observation: &Observation) -> bool {
        self.forgotten
            .get(&format!("{person}:{}", observation.key))
            .is_some_and(|until| *until >= observation.observed_ms)
    }

    /// What search finds in the record: each fact by what it says, opening it at its item.
    #[must_use]
    pub fn search(&self) -> Vec<SearchEntry> {
        self.facts
            .iter()
            .filter(|(_, fact)| !fact.text.trim().is_empty())
            .map(|(id, fact)| {
                SearchEntry::new(fact.text.trim(), "")
                    .anchored(item_resource_id::<Self>("facts", id))
            })
            .collect()
    }

    fn upsert(&mut self, cx: &mut ActionCx, text: &str, source: &str) -> Result<Id, Refusal> {
        let text = clean_text(text)?;
        let source = clean_source(source)?;
        let about = about(cx);
        // The ordinary full review can submit a group as one general fact.
        // A new citation cannot authorize a declined statement in the group.
        if let Some(person) = about.as_deref()
            && writer(cx).is_some()
            && source.contains("src:")
            && self.declined_statement(person, &text)
        {
            return Err(Refusal::new("This statement was corrected or forgotten."));
        }
        let known = self
            .facts
            .iter()
            .find(|(_, fact)| fact.about == about && fact.text.eq_ignore_ascii_case(&text))
            .map(|(id, _)| id.clone());
        let id = if let Some(id) = known {
            id
        } else {
            if self.facts.len() >= MAX_FACTS {
                return Err(too_many());
            }
            let id = cx.id();
            self.facts.push(id.clone(), Fact::default());
            id
        };
        let fact = self.facts.get_mut(&id).ok_or_else(|| no_such(&id))?;
        fact.text = text;
        fact.source = source;
        fact.at = cx.now_ms();
        fact.by = writer(cx);
        fact.about = about;
        Ok(id)
    }

    pub fn learn_dated(
        &mut self,
        cx: &mut ActionCx,
        text: &str,
        source: &str,
        starts_on: Option<&str>,
        ends_on: Option<&str>,
        authority: Option<&str>,
    ) -> Result<Id, Refusal> {
        let starts_on = clean_optional_date(starts_on, "starts_on")?;
        let ends_on = clean_optional_date(ends_on, "ends_on")?;
        check_date_window(starts_on.as_deref(), ends_on.as_deref())?;
        let authority = clean_optional_authority(authority)?;
        let id = self.upsert(cx, text, source)?;
        let fact = self.facts.get_mut(&id).ok_or_else(|| no_such(&id))?;
        fact.starts_on = starts_on;
        fact.ends_on = ends_on;
        fact.authority = authority;
        Ok(id)
    }

    pub fn confirm(
        &mut self,
        cx: &mut ActionCx,
        fact: &Id,
        starts_on: Option<&str>,
        ends_on: Option<&str>,
    ) -> Result<(), Refusal> {
        let starts_on = clean_optional_date(starts_on, "starts_on")?;
        let ends_on = clean_optional_date(ends_on, "ends_on")?;
        let about = about(cx);
        let found = self
            .facts
            .get_mut(fact)
            .filter(|found| found.about == about)
            .ok_or_else(|| no_such(fact))?;
        let next_start = starts_on.or_else(|| found.starts_on.clone());
        let next_end = ends_on.or_else(|| found.ends_on.clone());
        check_date_window(next_start.as_deref(), next_end.as_deref())?;
        found.starts_on = next_start;
        found.ends_on = next_end;
        found.authority = Some(AUTHORITY_PERSON.to_owned());
        found.at = cx.now_ms();
        found.by = None;
        Ok(())
    }

    pub fn set_authority(
        &mut self,
        cx: &mut ActionCx,
        fact: &Id,
        authority: Option<&str>,
    ) -> Result<(), Refusal> {
        let authority = clean_optional_authority(authority)?;
        let about = about(cx);
        let found = self
            .facts
            .get_mut(fact)
            .filter(|found| found.about == about)
            .ok_or_else(|| no_such(fact))?;
        found.authority = authority;
        found.at = cx.now_ms();
        Ok(())
    }

    fn valid(&self) -> Result<(), Refusal> {
        if self.facts.len() > MAX_FACTS {
            return Err(too_many());
        }
        for (_, fact) in self.facts.iter() {
            check_text(&fact.text)?;
            check_source(&fact.source)?;
            if fact.by.as_deref().is_some_and(|by| {
                by.is_empty() || by.len() > 256 || by.chars().any(char::is_control)
            }) {
                return Err(Refusal::new(
                    "a fact names the agent that wrote it down by its id",
                ));
            }
            if fact.about.as_deref().is_some_and(|about| {
                about.is_empty() || about.len() > 256 || about.chars().any(char::is_control)
            }) {
                return Err(Refusal::new(
                    "a fact names the person it is about by their person id",
                ));
            }
            if let Some(d) = fact.starts_on.as_deref() {
                check_iso_date(d, "starts_on")?;
            }
            if let Some(d) = fact.ends_on.as_deref() {
                check_iso_date(d, "ends_on")?;
            }
            check_date_window(fact.starts_on.as_deref(), fact.ends_on.as_deref())?;
            if let Some(a) = fact.authority.as_deref() {
                check_authority(a)?;
            }
        }
        Ok(())
    }
}

#[resource(
    kind = "chat.learned",
    search = Learned::search,
    read_content = tilo_resource::read::fields
)]
impl Learned {
    /// Keep a fact.
    ///
    /// Something lasting about the person or how they want things done, in a sentence or two,
    /// with where it came from. A fact kept already is not kept twice: saying it again renews
    /// its source and its time.
    #[action]
    pub fn learn(
        &mut self,
        cx: &mut ActionCx,
        #[param("What was learned, in a sentence or two")] text: NonBlank,
        #[param(
            "Where it came from: that the person said so, or the record or message it was read in"
        )]
        source: NonBlank,
    ) -> Result<(), Refusal> {
        self.upsert(cx, text.as_str(), source.as_str()).map(drop)
    }

    /// Correct a fact.
    ///
    /// What it says now, and where the correction came from when that differs from where the
    /// fact came from.
    #[action(item = facts)]
    pub fn correct(
        &mut self,
        cx: &mut ActionCx,
        fact: &Id,
        #[param("What it says now, in a sentence or two")] text: NonBlank,
        #[param("Where the correction came from; none to keep where the fact came from")]
        source: Option<String>,
    ) -> Result<(), Refusal> {
        let text = clean_text(text.as_str())?;
        let source = match source.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(source) => Some(clean_source(source)?),
        };
        let about = about(cx);
        let found = self
            .facts
            .get_mut(fact)
            .filter(|found| found.about == about)
            .ok_or_else(|| no_such(fact))?;
        if let Some(person) = about.as_deref()
            && writer(cx).is_none()
            && (found.observation.is_some() || found.source.contains("src:"))
        {
            self.forgotten.extend(
                statements(&found.text).map(|line| (statement_key(person, line), i64::MAX)),
            );
            found.authority = Some(AUTHORITY_PERSON.to_owned());
        }
        found.text = text;
        if let Some(source) = source {
            found.source = source;
        }
        found.at = cx.now_ms();
        found.by = writer(cx);
        Ok(())
    }

    /// Forget a fact.
    ///
    /// It is told to no later turn.
    #[action(item = facts)]
    pub fn forget(&mut self, cx: &mut ActionCx, fact: &Id) -> Result<(), Refusal> {
        let about = about(cx);
        if self
            .facts
            .get(fact)
            .is_none_or(|found| found.about != about)
        {
            return Err(no_such(fact));
        }
        let removed = self.facts.remove(fact).ok_or_else(|| no_such(fact))?;
        if let Some(person) = about.as_deref()
            && writer(cx).is_none()
            && (removed.observation.is_some() || removed.source.contains("src:"))
        {
            self.forgotten.extend(
                statements(&removed.text).map(|line| (statement_key(person, line), i64::MAX)),
            );
        }
        if let (Some(person), Some(observation)) = (about, &removed.observation) {
            // A person's decision survives later reviews. An agent retiring
            // obsolete evidence can accept a genuinely newer observation.
            let until = if writer(cx).is_none() {
                i64::MAX
            } else {
                observation.observed_ms
            };
            self.forgotten
                .insert(format!("{person}:{}", observation.key), until);
        }
        Ok(())
    }
}

/// The agent an action is by, by its id; `None` for a person acting themselves.
fn writer(cx: &ActionCx) -> Option<String> {
    cx.invoked_by()
        .and_then(|acting| acting.agent_id().map(str::to_owned))
}

/// The person an action is for: who invoked it, or whom the agent that did acts for. `None`
/// for a writer that names no person, as an agent does in a person's own record on their
/// device, which is theirs.
fn about(cx: &ActionCx) -> Option<String> {
    let invoked = cx
        .invoked_by()
        .and_then(|acting| acting.people().first().map(|person| (*person).to_owned()));
    invoked
        .or_else(|| {
            cx.author()
                .and_then(|author| author.person_id())
                .map(str::to_owned)
        })
        .filter(|person| !person.is_empty())
}

fn no_such(fact: &Id) -> Refusal {
    Refusal::new(format!("there is no fact {fact}"))
}

fn too_many() -> Refusal {
    Refusal::new(format!(
        "at most {MAX_FACTS} facts are kept: forget one that no longer holds first"
    ))
}

fn clean_text(text: &str) -> Result<String, Refusal> {
    let text = text.trim().to_owned();
    check_text(&text)?;
    Ok(text)
}

fn check_text(text: &str) -> Result<(), Refusal> {
    if text.trim().is_empty() || text.len() > MAX_FACT {
        return Err(Refusal::new(format!(
            "a fact is a sentence or two, at most {MAX_FACT} bytes"
        )));
    }
    if text.chars().any(char::is_control) {
        return Err(Refusal::new("a fact is one line of text"));
    }
    Ok(())
}

fn clean_source(source: &str) -> Result<String, Refusal> {
    let source = source.trim().to_owned();
    check_source(&source)?;
    Ok(source)
}

fn check_source(source: &str) -> Result<(), Refusal> {
    if source.trim().is_empty() || source.len() > MAX_SOURCE {
        return Err(Refusal::new(format!(
            "a fact says where it came from, in at most {MAX_SOURCE} bytes"
        )));
    }
    if source.chars().any(char::is_control) {
        return Err(Refusal::new("a fact's source is one line of text"));
    }
    Ok(())
}

fn clean_optional_date(date: Option<&str>, field: &str) -> Result<Option<String>, Refusal> {
    match date.map(str::trim) {
        None | Some("") => Ok(None),
        Some(v) => {
            check_iso_date(v, field)?;
            Ok(Some(v.to_owned()))
        }
    }
}

fn check_iso_date(date: &str, field: &str) -> Result<(), Refusal> {
    IsoDate::parse(date)
        .map(drop)
        .map_err(|e| Refusal::new(format!("a fact's {field} is invalid: {e}")))
}

fn check_date_window(starts_on: Option<&str>, ends_on: Option<&str>) -> Result<(), Refusal> {
    DateWindow::parse(starts_on, ends_on)
        .map(drop)
        .map_err(Refusal::new)
}

fn clean_optional_authority(authority: Option<&str>) -> Result<Option<String>, Refusal> {
    match authority.map(str::trim) {
        None | Some("") => Ok(None),
        Some(v) => {
            check_authority(v)?;
            Ok(Some(v.to_owned()))
        }
    }
}

fn check_authority(authority: &str) -> Result<(), Refusal> {
    if authority.is_empty()
        || authority.len() > MAX_AUTHORITY
        || authority.chars().any(char::is_control)
    {
        return Err(Refusal::new(format!(
            "a fact's authority is a non-empty label of at most {MAX_AUTHORITY} bytes"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use tilo_resource::AppNamed;
    use tilo_resource::{Model as _, Replica};

    use super::*;

    const ADA: &str = "ada";
    const ASSISTANT: &str = "assistant";

    fn learn(text: &str, source: &str) -> tilo_resource::Invoke<Learned> {
        Learned::LEARN.with(learned::Learn {
            text: NonBlank::parse(text).expect("a fact"),
            source: NonBlank::parse(source).expect("a source"),
        })
    }

    fn correct(fact: &Id, text: &str, source: Option<&str>) -> tilo_resource::Invoke<Learned> {
        Learned::CORRECT.with(learned::Correct {
            fact: fact.clone(),
            text: NonBlank::parse(text).expect("a fact"),
            source: source.map(str::to_owned),
        })
    }

    fn forget(fact: &Id) -> tilo_resource::Invoke<Learned> {
        Learned::FORGET.with(learned::Forget { fact: fact.clone() })
    }

    fn facts(record: &Replica<Learned, AppNamed>) -> Vec<(Id, Fact)> {
        record
            .state()
            .unwrap()
            .facts
            .iter()
            .map(|(id, fact)| (id.clone(), fact.clone()))
            .collect()
    }

    /// The person's agent keeps what it learned with its source and its time, corrects it, and
    /// the person takes it away again: one list, written by both through the same verbs.
    #[test]
    fn a_fact_is_kept_with_its_source_corrected_and_forgotten() {
        let mut person = Replica::<Learned>::new()
            .in_app("so.tilo.model", "Model")
            .as_author(ADA);
        let mut agent = person.fork().as_agent_for(ASSISTANT, ADA);
        agent.set_now_ms(1_000);
        agent
            .apply(learn(
                "  Prefers answers in German.  ",
                "They said so in the conversation",
            ))
            .unwrap();
        person.sync_with(&mut agent).unwrap();
        let kept = facts(&person);
        let [(id, fact)] = kept.as_slice() else {
            panic!("one fact, not {kept:?}");
        };
        assert_eq!(
            fact,
            &Fact {
                text: "Prefers answers in German.".into(),
                source: "They said so in the conversation".into(),
                at: 1_000,
                by: Some(ASSISTANT.into()),
                about: Some(ADA.into()),
                starts_on: None,
                ends_on: None,
                authority: None,
                observation: None,
            }
        );
        // Said again, it is the fact it was, with its newer source and time.
        agent.set_now_ms(2_000);
        agent
            .apply(learn(
                "prefers answers in german.",
                "Their note \"About me\"",
            ))
            .unwrap();
        let again = facts(&agent);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].0, *id);
        assert_eq!(again[0].1.source, "Their note \"About me\"");
        assert_eq!(again[0].1.at, 2_000);
        // The person corrects it themselves: the record says they did.
        person.sync_with(&mut agent).unwrap();
        person.set_now_ms(3_000);
        person
            .apply(correct(id, "Prefers answers in English at work.", None))
            .unwrap();
        let corrected = facts(&person);
        assert_eq!(corrected[0].1.text, "Prefers answers in English at work.");
        assert_eq!(corrected[0].1.source, "Their note \"About me\"");
        assert_eq!(
            (corrected[0].1.at, corrected[0].1.by.clone()),
            (3_000, None)
        );
        person
            .apply(correct(
                id,
                "Prefers answers in English.",
                Some("They said so"),
            ))
            .unwrap();
        assert_eq!(facts(&person)[0].1.source, "They said so");
        // Forgotten, it is gone, and there is nothing left to correct or forget.
        person.apply(forget(id)).unwrap();
        assert_eq!(facts(&person), Vec::new());
        assert!(person.apply(forget(id)).is_err());
        assert!(person.apply(correct(id, "Anything.", None)).is_err());
    }

    /// One record holding what an agent learned from two people: each person's facts are theirs.
    /// What Ada taught the agent is neither corrected nor forgotten for Bo, the same words Bo
    /// says are a fact of his own, and each reads only their own.
    #[test]
    fn a_fact_is_read_and_changed_only_for_the_person_it_is_about() {
        const BO: &str = "bo";
        let mut for_ada = Replica::<Learned>::new()
            .in_app("so.tilo.model", "Model")
            .as_agent_for(ASSISTANT, ADA);
        for_ada
            .apply(learn("Takes coffee black.", "They said so"))
            .unwrap();
        let mut for_bo = for_ada.fork().as_agent_for(ASSISTANT, BO);
        let (hers, _) = facts(&for_bo).remove(0);
        assert!(for_bo.apply(correct(&hers, "Takes tea.", None)).is_err());
        assert!(for_bo.apply(forget(&hers)).is_err());
        for_bo
            .apply(learn("takes coffee black.", "They said so"))
            .unwrap();
        let both = facts(&for_bo);
        assert_eq!(both.len(), 2, "his words are a fact of his own: {both:?}");
        let about = |person: &str| -> Vec<String> {
            both.iter()
                .filter(|(_, fact)| fact.is_about(person))
                .map(|(_, fact)| fact.text.clone())
                .collect()
        };
        assert_eq!(about(ADA), ["Takes coffee black."]);
        assert_eq!(about(BO), ["takes coffee black."]);
        assert_eq!(
            facts(&for_ada)[0].1.text,
            "Takes coffee black.",
            "hers as it was"
        );

        // An agent that names no person, as in a person's own record on their device, keeps
        // facts about nobody else: it changes them, and nobody named reads or changes them.
        let mut own = Replica::<Learned>::new()
            .in_app("so.tilo.model", "Model")
            .as_acting(tilo_actions::Acting::agent(ASSISTANT, "ada").handed());
        own.apply(learn("Works from Graz.", "They said so"))
            .unwrap();
        let (graz, kept) = facts(&own).remove(0);
        assert_eq!(kept.about, None);
        assert!(!kept.is_about(ADA) && !kept.is_about(BO));
        own.apply(correct(&graz, "Works from Vienna.", None))
            .unwrap();
        let mut named = own.fork().as_agent_for(ASSISTANT, BO);
        assert!(named.apply(forget(&graz)).is_err());
    }

    /// A fact is one bounded line with a source, and the list is bounded.
    #[test]
    fn a_fact_is_one_bounded_line_and_the_list_is_bounded() {
        let mut record = Replica::<Learned>::new()
            .in_app("so.tilo.model", "Model")
            .as_author(ADA);
        for (text, source) in [
            ("x".repeat(MAX_FACT + 1), "They said so".to_owned()),
            ("two\nlines".to_owned(), "They said so".to_owned()),
            ("Likes tea.".to_owned(), "y".repeat(MAX_SOURCE + 1)),
        ] {
            assert!(record.apply(learn(&text, &source)).is_err(), "{text:?}");
        }
        assert_eq!(facts(&record), Vec::new());
        for n in 0..MAX_FACTS {
            record
                .apply(learn(&format!("Fact {n}."), "They said so"))
                .unwrap();
        }
        let refused = record
            .apply(learn("One more.", "They said so"))
            .unwrap_err();
        assert!(refused.to_string().contains("forget one"), "{refused}");
        // A fact kept already still renews at the limit.
        record.apply(learn("Fact 7.", "A newer source")).unwrap();
        assert_eq!(facts(&record).len(), MAX_FACTS);
    }

    /// What the record holds reads back as it was written, by its fields.
    #[test]
    fn the_record_reads_back_as_it_was_written() {
        let mut record = Replica::<Learned>::new()
            .in_app("so.tilo.model", "Model")
            .as_author(ADA);
        record.set_now_ms(1_700_000_000_000);
        record
            .apply(learn("Works from Graz.", "They said so"))
            .unwrap();
        let state = record.state().unwrap();
        let read = Learned::from_json(&state.to_json()).expect("the record reads");
        assert_eq!(read, state);
        let content = tilo_resource::read::fields(&state, None).unwrap();
        assert!(
            content.to_string().contains("Works from Graz."),
            "{content}"
        );
        assert_eq!(state.search().len(), 1);
    }

    #[test]
    fn dated_fact_metadata_and_confirmation_round_trip() {
        let mut state = Learned::default();
        let doc = tilo_resource::Doc::new();
        let mut cx = ActionCx::for_apply(&doc, b"learned-test", 5_000);
        let id = state
            .learn_dated(
                &mut cx,
                "In Vienna for the week.",
                "Said in chat",
                Some("2026-05-01"),
                Some("2026-05-07"),
                Some(AUTHORITY_LARGE_MODEL),
            )
            .unwrap();
        let kept = state.facts.get(&id).unwrap();
        assert_eq!(
            (
                kept.starts_on.as_deref(),
                kept.ends_on.as_deref(),
                kept.authority(),
                kept.is_confirmed()
            ),
            (
                Some("2026-05-01"),
                Some("2026-05-07"),
                Some(AUTHORITY_LARGE_MODEL),
                false
            )
        );

        state
            .confirm(&mut cx, &id, None, Some("2026-05-08"))
            .unwrap();
        let c = state.facts.get(&id).unwrap();
        assert_eq!(
            (
                c.starts_on.as_deref(),
                c.ends_on.as_deref(),
                c.authority(),
                c.is_confirmed()
            ),
            (
                Some("2026-05-01"),
                Some("2026-05-08"),
                Some(AUTHORITY_PERSON),
                true
            )
        );

        state
            .set_authority(&mut cx, &id, Some(AUTHORITY_DECISION_MODEL))
            .unwrap();
        assert!(!state.facts.get(&id).unwrap().is_confirmed());

        for (s, e) in [
            (Some("2026-05-10"), Some("2026-05-01")),
            (Some("not-a-date"), None),
            (Some("2027-02-29"), None),
            (None, Some("2027-04-31")),
        ] {
            assert!(state.learn_dated(&mut cx, "Bad.", "s", s, e, None).is_err());
        }
        assert_eq!(Learned::from_json(&state.to_json()).unwrap(), state);
    }
}
