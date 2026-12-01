//! What a person calls important and the situations it depends on (`so.tilo.assistant`).

use std::fmt::Write as _;
use std::path::PathBuf;

use serde_json::Value;
use tilo_actions::remote::person_day::{DayTime, TIME_FACT};
use tilo_actions::remote::person_telling::{
    self, Acknowledge, Fact, ForgetFact, Holds, Importance, Insist, Insisting, KeepOnHost, Kind,
    LetThrough, Line, ListAfter, MAX_FACT_NAME_BYTES, MAX_FACT_VALUE_BYTES, MAX_FACTS,
    MAX_LINE_BYTES, MAX_LINES, Say, SetFact, Tell, Teller, Unsay,
};
use tilo_actions::remote::{ActionCallError, Caller, CatalogueRow, InvokeRequest};
use tilo_user_identity::DeviceCert;

use crate::PersonServices;
use crate::person_caller::{CallerAuth, PersonCaller, argument_or_default};
use crate::person_doc_store::PersonJsonCache;
use crate::person_settings::{answer, argument};

const MAX_WORKSPACE_BYTES: usize = 128;
const MAX_IMPORTANCE_BYTES: u64 = 512 * 1024;
const ERR_IMPORTANCE_TOO_LARGE: &str = "importance rules exceed size limit";

pub(crate) type ImportanceCache = PersonJsonCache<Importance>;

pub(super) fn new_importance_cache() -> ImportanceCache {
    PersonJsonCache::default()
}

fn importance_path(services: &PersonServices, person: &[u8; 32]) -> PathBuf {
    services
        .person_settings_root(person)
        .join("assistant")
        .join("importance.json")
}

fn same(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

fn is_reserved_time_fact(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case(TIME_FACT)
}

fn caller_may_importance(who: &PersonCaller, action: &str) -> bool {
    match who {
        PersonCaller::Person { .. } => true,
        PersonCaller::Agent { own, .. } => match action {
            person_telling::READ => true,
            person_telling::LET_THROUGH | person_telling::KEEP_ON_HOST => false,
            _ => *own,
        },
    }
}

/// Apply `saying` to `rule` at `now_ms`.
pub(super) fn apply_say(
    rule: &mut Importance,
    saying: Say,
    by: &str,
    now_ms: u64,
) -> Result<(), String> {
    let words = saying.words.trim();
    if words.is_empty() {
        return Err("A line needs words".to_owned());
    }
    if words.len() > MAX_LINE_BYTES {
        return Err("That is longer than a line may be".to_owned());
    }
    let only_while = match saying.only_while {
        None => None,
        Some(holds) => {
            let (fact, is_raw) = (holds.fact.trim(), holds.is.trim());
            if fact.is_empty()
                || is_raw.is_empty()
                || fact.len() > MAX_FACT_NAME_BYTES
                || is_raw.len() > MAX_FACT_VALUE_BYTES
            {
                return Err(
                    "A line that depends on a situation names it and how it stands".to_owned(),
                );
            }
            let (fact_clean, is_clean) = if is_reserved_time_fact(fact) {
                let normalized = is_raw.to_ascii_lowercase();
                if DayTime::parse(&normalized).is_none() {
                    return Err(
                        "The reserved `time` situation takes one of: work, focus, quiet, off"
                            .to_owned(),
                    );
                }
                (TIME_FACT.to_owned(), normalized)
            } else {
                (fact.to_owned(), is_raw.to_owned())
            };
            Some(Holds {
                fact: fact_clean,
                is: is_clean,
            })
        }
    };
    if let Some(line) = rule.lines.iter_mut().find(|line| same(&line.words, words)) {
        line.only_while = only_while;
        by.clone_into(&mut line.by);
        line.at_ms = now_ms;
        return Ok(());
    }
    if rule.lines.len() >= MAX_LINES {
        return Err("The rule holds no more lines".to_owned());
    }
    rule.lines.push(Line {
        id: format!("line-{}", rule.revision.saturating_add(1)),
        words: words.to_owned(),
        only_while,
        by: by.to_owned(),
        at_ms: now_ms,
    });
    Ok(())
}

pub(super) fn apply_unsay(rule: &mut Importance, unsaying: &Unsay) -> Result<(), String> {
    let before = rule.lines.len();
    rule.lines.retain(|line| line.id != unsaying.line);
    if rule.lines.len() == before {
        return Err("No line has that id".to_owned());
    }
    Ok(())
}

pub(super) fn apply_set_fact(
    rule: &mut Importance,
    setting: &SetFact,
    by: &str,
    now_ms: u64,
) -> Result<(), String> {
    let (name, value) = (setting.name.trim(), setting.value.trim());
    if is_reserved_time_fact(name) {
        return Err(
            "The `time` situation is derived live from your day schedule and cannot be set manually"
                .to_owned(),
        );
    }
    if name.is_empty() || value.is_empty() {
        return Err("A situation has a name and says how it stands".to_owned());
    }
    if name.len() > MAX_FACT_NAME_BYTES || value.len() > MAX_FACT_VALUE_BYTES {
        return Err("That is longer than a situation may be".to_owned());
    }
    if let Some(expires_at_ms) = setting.expires_at_ms
        && expires_at_ms <= now_ms
    {
        return Err("A temporary situation's expiry must be in the future".to_owned());
    }
    let source = setting
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(fact) = rule.facts.iter_mut().find(|fact| same(&fact.name, name)) {
        value.clone_into(&mut fact.value);
        by.clone_into(&mut fact.by);
        fact.at_ms = now_ms;
        fact.source = source;
        fact.expires_at_ms = setting.expires_at_ms;
        return Ok(());
    }
    if rule.facts.len() >= MAX_FACTS {
        return Err("The rule holds no more situations".to_owned());
    }
    rule.facts.push(Fact {
        name: name.to_owned(),
        value: value.to_owned(),
        by: by.to_owned(),
        at_ms: now_ms,
        source,
        expires_at_ms: setting.expires_at_ms,
    });
    Ok(())
}

pub(super) fn apply_forget_fact(rule: &mut Importance, name: &str) -> Result<(), String> {
    if is_reserved_time_fact(name) {
        return Err("The `time` situation is derived live and cannot be forgotten".to_owned());
    }
    if rule.fact(name).is_none() {
        return Err("No situation has that name".to_owned());
    }
    let waited_on = rule.lines.iter().any(|line| {
        line.only_while
            .as_ref()
            .is_some_and(|holds| same(&holds.fact, name))
    });
    if waited_on {
        return Err("A line still depends on that situation".to_owned());
    }
    rule.facts.retain(|fact| !same(&fact.name, name));
    Ok(())
}

pub(super) fn apply_set_insisting(
    rule: &mut Importance,
    insisting: Insisting,
) -> Result<(), String> {
    rule.insists = insisting.checked()?;
    Ok(())
}

pub(super) fn apply_let_through(rule: &mut Importance, letting: LetThrough) {
    rule.through_quiet.retain(|kind| *kind != letting.kind);
    if letting.may {
        rule.through_quiet.push(letting.kind);
    }
}

pub(super) fn apply_keep_on_host(
    rule: &mut Importance,
    keeping: &KeepOnHost,
) -> Result<(), String> {
    let workspace = keeping.workspace.trim();
    if workspace.is_empty() || workspace.len() > MAX_WORKSPACE_BYTES {
        return Err("A workspace is named by its id".to_owned());
    }
    rule.kept_on_host.retain(|kept| kept != workspace);
    if keeping.kept {
        rule.kept_on_host.push(workspace.to_owned());
    }
    Ok(())
}

enum ImportanceChange {
    Say(Say),
    Unsay(Unsay),
    SetFact(SetFact),
    ForgetFact(ForgetFact),
    SetInsisting(Insisting),
    LetThrough(LetThrough),
    KeepOnHost(KeepOnHost),
}

impl ImportanceChange {
    fn from_request(request: &InvokeRequest) -> Result<Self, ActionCallError> {
        Ok(match request.target.address.action.as_str() {
            person_telling::SAY => Self::Say(argument(request, "a line and its words")?),
            person_telling::UNSAY => Self::Unsay(argument(request, "a line by its id")?),
            person_telling::SET_FACT => {
                Self::SetFact(argument(request, "a situation and how it stands")?)
            }
            person_telling::FORGET_FACT => {
                Self::ForgetFact(argument(request, "a situation by its name")?)
            }
            person_telling::SET_INSISTING => {
                Self::SetInsisting(argument(request, "how often and how many times")?)
            }
            person_telling::LET_THROUGH => {
                Self::LetThrough(argument(request, "a kind and whether it may")?)
            }
            person_telling::KEEP_ON_HOST => {
                Self::KeepOnHost(argument(request, "a workspace and whether it is kept")?)
            }
            _ => return Err(ActionCallError::UnknownAction),
        })
    }

    fn apply(self, rule: &mut Importance, by: &str, now_ms: u64) -> Result<(), String> {
        match self {
            Self::Say(s) => apply_say(rule, s, by, now_ms),
            Self::Unsay(u) => apply_unsay(rule, &u),
            Self::SetFact(s) => apply_set_fact(rule, &s, by, now_ms),
            Self::ForgetFact(f) => apply_forget_fact(rule, &f.name),
            Self::SetInsisting(i) => apply_set_insisting(rule, i),
            Self::LetThrough(l) => {
                apply_let_through(rule, l);
                Ok(())
            }
            Self::KeepOnHost(k) => apply_keep_on_host(rule, &k),
        }
    }
}

/// Format a person's importance rule for an assistant turn prompt.
#[must_use]
pub fn told_in_a_turn(rule: &Importance) -> String {
    let mut told = String::new();
    if rule.lines.is_empty() {
        told.push_str("Your person has not said what is important to them.");
    } else {
        told.push_str("What your person calls important, in their own words:");
        for line in &rule.lines {
            let _ = write!(told, "\n- {}", line.words);
            if let Some(h) = &line.only_while {
                let _ = write!(told, " (counts only while `{}` is `{}`)", h.fact, h.is);
            }
        }
    }
    let active_facts = rule.active_facts_at(tilo_clock::unix_now_ms());
    if !active_facts.is_empty() {
        told.push_str("\nHow the situations stand now:");
        for fact in active_facts {
            let _ = write!(told, "\n- {}: {}", fact.name, fact.value);
            if let Some(src) = fact.source.as_deref() {
                let _ = write!(told, " (from {src})");
            }
            if let Some(exp) = fact.expires_at_ms {
                let _ = write!(told, " (temporary until {exp})");
            }
        }
    }
    told.push_str(
        "\nWhen they tell you that something is or is not important to them, or that a \
         situation changed (including a temporary state like being tired or heads-down until a \
         time), write it down with the actions of `so.tilo.assistant` on `assistant.importance` \
         (`say` with their own words, and `onlyWhile` when the line depends on a situation; \
         `unsay`; `set-fact` with optional `source` and `expiresAtMs`; `forget-fact`). You never \
         decide what is important and you never notify: what you write for them is marked by \
         their rule and told for you.",
    );
    told
}

impl PersonServices {
    /// What `person` calls important, as this host keeps it.
    #[must_use]
    pub fn importance_of(&self, person: &[u8; 32]) -> Importance {
        let path = importance_path(self, person);
        self.inner
            .telling
            .rules
            .read_or_load(person, &path, MAX_IMPORTANCE_BYTES, "telling")
    }

    /// What `person`'s assistant is told about their importance rule before a turn.
    #[must_use]
    pub fn importance_told(&self, person: &[u8; 32]) -> String {
        told_in_a_turn(&self.importance_of(person))
    }

    /// Replace `person`'s importance rule in tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn keep_importance(&self, person: &[u8; 32], rule: &Importance) -> Result<(), String> {
        let path = importance_path(self, person);
        self.inner
            .telling
            .rules
            .mutate(
                person,
                &path,
                MAX_IMPORTANCE_BYTES,
                ("telling", ERR_IMPORTANCE_TOO_LARGE),
                |state| {
                    *state = rule.clone();
                    Ok(((), true))
                },
            )
            .map(|_| ())
    }

    /// Moves whenever anybody's importance rule changed.
    #[must_use]
    pub fn importance_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.telling.rules.changes()
    }

    /// Seed inferred importance lines if the person has none set yet.
    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn seed_inferred_importance_if_unset(
        &self,
        person: &[u8; 32],
        _workspace: Option<&str>,
        lines: Vec<String>,
        by: &str,
    ) -> Result<u32, String> {
        let cleaned: Vec<String> = lines
            .into_iter()
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .take(3)
            .collect();
        if cleaned.is_empty() {
            return Ok(0);
        }
        let writer = by.trim().to_owned();
        let now_ms = tilo_clock::unix_now_ms();
        let path = importance_path(self, person);
        let (added, _, _) = self.inner.telling.rules.mutate(
            person,
            &path,
            MAX_IMPORTANCE_BYTES,
            ("telling", ERR_IMPORTANCE_TOO_LARGE),
            |rule| {
                if !rule.lines.is_empty() {
                    return Ok((0_u32, false));
                }
                let mut count = 0_u32;
                for words in cleaned {
                    if apply_say(
                        rule,
                        Say {
                            words,
                            only_while: None,
                        },
                        &writer,
                        now_ms,
                    )
                    .is_ok()
                    {
                        rule.revision = rule.revision.saturating_add(1);
                        count = count.saturating_add(1);
                    }
                }
                Ok((count, count > 0))
            },
        )?;
        Ok(added)
    }

    /// Let a person's own device toggle `let-through` on their importance rule.
    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn let_through_person_importance(
        &self,
        workspace_id: collab_types::WorkspaceId,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let t = &request.target;
        if t.provider != person_telling::PROVIDER
            || t.address.resource != person_telling::IMPORTANCE
            || t.address.action != person_telling::LET_THROUGH
        {
            return Err(ActionCallError::UnknownAction);
        }
        if caller.acting().agent_id().is_some() {
            return Err(ActionCallError::NotPermitted);
        }
        let person = caller
            .user_public_key()
            .ok_or(ActionCallError::UnknownAction)?;
        let workspace = workspace_id.to_string();
        if !self.owns_for_person(person, &workspace) {
            return Err(ActionCallError::NotPermitted);
        }
        let change = ImportanceChange::from_request(request)?;
        answer(&self.apply_importance_change(person, "", change))
    }

    fn apply_importance_change(
        &self,
        person: &[u8; 32],
        by: &str,
        change: ImportanceChange,
    ) -> Result<Importance, String> {
        let path = importance_path(self, person);
        let now_ms = tilo_clock::unix_now_ms();
        let ((), rule, _) = self.inner.telling.rules.mutate(
            person,
            &path,
            MAX_IMPORTANCE_BYTES,
            ("telling", ERR_IMPORTANCE_TOO_LARGE),
            |rule| {
                change.apply(rule, by, now_ms)?;
                rule.revision = rule.revision.saturating_add(1);
                Ok(((), true))
            },
        )?;
        Ok(rule)
    }

    /// Answer a `so.tilo.assistant` telling/importance/push-addresses request.
    pub(crate) async fn assistant_telling_invoke(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let target = &request.target;
        if target.provider != person_telling::PROVIDER {
            return Err(ActionCallError::UnknownAction);
        }
        let resolved = self
            .resolve_person_caller(workspace_id, caller, auth)
            .await?;
        let workspace = resolved.caller.workspace();
        let resource = target.address.resource.as_str();
        let action = target.address.action.as_str();
        if let CallerAuth::HostedTurn(turn) = auth {
            let allowed = match resource {
                person_telling::IMPORTANCE => caller_may_importance(&resolved.caller, action),
                person_telling::TOLD => {
                    matches!(action, person_telling::TELL | person_telling::INSIST)
                }
                _ => false,
            };
            if !allowed {
                return Err(ActionCallError::UnknownAction);
            }
            if !turn.may_take(workspace, target) {
                return Err(ActionCallError::NotPermitted);
            }
        }
        match resource {
            person_telling::IMPORTANCE => {
                if !caller_may_importance(&resolved.caller, action) {
                    return Err(ActionCallError::UnknownAction);
                }
                if action == person_telling::READ {
                    return answer(&Ok::<_, String>(
                        self.importance_of(resolved.caller.person()),
                    ));
                }
                let change = ImportanceChange::from_request(request)?;
                answer(&self.apply_importance_change(
                    resolved.caller.person(),
                    resolved.caller.writer_name().unwrap_or(""),
                    change,
                ))
            }
            person_telling::TOLD => {
                let asked = match auth {
                    CallerAuth::Device(cert) => (workspace_id, caller, cert),
                    CallerAuth::HostedTurn(turn) => (Some(turn.workspace), turn.caller, None),
                };
                self.assistant_told_invoke(&resolved.caller, asked, request)
                    .await
            }
            person_telling::ADDRESSES => {
                let (PersonCaller::Person { person, .. }, CallerAuth::Device(Some(cert))) =
                    (&resolved.caller, auth)
                else {
                    return Err(ActionCallError::UnknownAction);
                };
                self.addresses_invoke(person, &cert.device_public_key, request)
            }
            _ => Err(ActionCallError::UnknownAction),
        }
    }

    async fn assistant_told_invoke(
        &self,
        asking: &PersonCaller,
        asked: (
            Option<collab_types::WorkspaceId>,
            &Caller,
            Option<&DeviceCert>,
        ),
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        match (request.target.address.action.as_str(), asking) {
            (
                person_telling::TELL,
                PersonCaller::Agent {
                    person,
                    id,
                    name,
                    workspace,
                    ..
                },
            ) => {
                let tell: Tell = argument(request, "what to tell")?;
                let offered_records: Vec<super::records::Offered> = tell
                    .actions
                    .iter()
                    .map(super::told::offered_from_wire)
                    .collect();
                if let Err(refused) = self.offers_its_own(asked, &offered_records).await {
                    return answer(&Err::<Value, String>(refused));
                }
                let teller = Teller {
                    agent: id.clone(),
                    name: name.clone(),
                };
                let offered_by = (!tell.actions.is_empty()).then(|| teller.clone());
                let telling = super::told::ToTellJudged {
                    id: None,
                    kind: Kind::News,
                    tell,
                    from: Some(teller),
                    workspace: Some(workspace.clone()),
                    words_stay: false,
                    spender: None,
                };
                answer(&self.tell_judged_offered(person, telling, offered_by).await)
            }
            (person_telling::LIST, PersonCaller::Person { person, .. }) => {
                let after: ListAfter = argument_or_default(request, "a place in the log")?;
                let list = self.told_listed(person, after.after, after.wait_ms).await;
                answer(&Ok::<_, String>(super::told::told_list_to_wire(list)))
            }
            (person_telling::ACKNOWLEDGE, PersonCaller::Person { person, .. }) => {
                let seen: Acknowledge = argument(request, "the thing by its id")?;
                let updated = self.acknowledge_told(person, &seen.told, &seen.device, &seen.by);
                answer(&updated.map(super::told::told_to_wire))
            }
            (person_telling::INSIST, asking) => {
                let insist: Insist = argument(request, "the thing by its id, and whether")?;
                let updated = self.insist_told(
                    asking.person(),
                    &insist.told,
                    insist.insists,
                    asking.is_person(),
                );
                answer(&updated.map(super::told::told_to_wire))
            }
            _ => Err(ActionCallError::UnknownAction),
        }
    }

    /// Catalogue rows for `so.tilo.assistant` telling/importance actions.
    pub(crate) async fn assistant_telling_catalogue_rows(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
    ) -> Vec<CatalogueRow> {
        let Ok(resolved) = self.resolve_person_caller(workspace_id, caller, auth).await else {
            return Vec::new();
        };
        let Some(own) = resolved.caller.agent_own() else {
            return Vec::new();
        };
        Self::filter_hosted_rows(
            auth,
            resolved.caller.workspace(),
            crate::actions::telling::assistant_agent_rows(own),
            |_| true,
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "in a test these are assertions"
    )]

    use super::*;

    #[test]
    fn importance_formatting_reserved_time_and_temporary_facts() {
        assert!(told_in_a_turn(&Importance::default()).contains("`assistant.importance`"));
        let mut rule = Importance::default();
        let now = tilo_clock::unix_now_ms();
        assert!(
            apply_set_fact(
                &mut rule,
                &SetFact {
                    name: " TIME ".into(),
                    value: "work".into(),
                    source: None,
                    expires_at_ms: None,
                },
                "",
                now
            )
            .is_err()
        );
        assert!(apply_forget_fact(&mut rule, "time").is_err());
        assert!(
            apply_say(
                &mut rule,
                Say {
                    words: "X".into(),
                    only_while: Some(Holds {
                        fact: "time".into(),
                        is: "lunch".into(),
                    }),
                },
                "",
                now
            )
            .is_err()
        );
        apply_say(
            &mut rule,
            Say {
                words: "Client".into(),
                only_while: Some(Holds {
                    fact: "Time".into(),
                    is: " WORK ".into(),
                }),
            },
            "",
            now,
        )
        .unwrap();
        assert_eq!(rule.lines[0].only_while.as_ref().unwrap().is, "work");
        assert!(
            apply_set_fact(
                &mut rule,
                &SetFact {
                    name: "energy".into(),
                    value: "fried".into(),
                    source: Some("inferred".into()),
                    expires_at_ms: Some(now.saturating_sub(1_000)),
                },
                "A",
                now
            )
            .is_err()
        );
        let future = now.saturating_add(60_000);
        apply_set_fact(
            &mut rule,
            &SetFact {
                name: "energy".into(),
                value: "fried".into(),
                source: Some("inferred".into()),
                expires_at_ms: Some(future),
            },
            "A",
            now,
        )
        .unwrap();
        let f = rule.fact("energy").unwrap().clone();
        assert!(f.is_active_at(future - 1) && !f.is_active_at(future));
        let formatted = told_in_a_turn(&rule);
        assert!(formatted.contains("counts only while `time` is `work`"));
        assert!(formatted.contains("- energy: fried (from inferred)"));
    }
}
