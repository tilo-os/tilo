//! Rebuild deterministic signals in this request's disposable knowledge book.
//! Use the audit timestamp for both windows, with no scheduler or wall-clock read.
use super::{
    AssertClaimRequest, Authority, DirtySet, Kind, Predicate, ProfileKnowledge,
    ReadBetweenLinesTension, ThreadDirectionRecord, fold_key,
};
use crate::person_device_context::open_loops::{civil_from_days, parse_iso_day};

fn upcoming(raw: &str, today: i64) -> Option<(String, String, i64)> {
    let parts: Vec<_> = raw.trim().split('-').filter(|s| !s.is_empty()).collect();
    let ([m, d] | [_, m, d]) = parts.as_slice() else {
        return None;
    };
    let tag = format!("{:02}-{:02}", m.parse::<u8>().ok()?, d.parse::<u8>().ok()?);
    let year = civil_from_days(today).0;
    let days = [year, year.saturating_add(1)]
        .into_iter()
        .filter_map(|y| parse_iso_day(&format!("{y}-{tag}")))
        .find(|day| *day >= today)?
        .saturating_sub(today);
    let when = match days {
        0 => "today".to_owned(),
        1 => "tomorrow".to_owned(),
        2..=45 => format!("in {days} days"),
        _ => return None,
    };
    Some((tag, when, days))
}

impl ProfileKnowledge {
    fn counterparty(&self, name: &str) -> Option<String> {
        let key = fold_key(name);
        let mut people = self.book.entities.values().filter(|e| {
            e.kind == Kind::Person
                && self.admitted.contains(&e.id)
                && (fold_key(&e.canonical_name) == key
                    || (!key.contains(' ')
                        && fold_key(&e.canonical_name).split_whitespace().next() == Some(&key)))
        });
        let person = people.next()?;
        (people.next().is_none() && Some(&person.id) != self.principal.as_ref())
            .then(|| person.canonical_name.clone())
    }

    pub(super) fn operational_alerts(
        &mut self,
        directions: &[ThreadDirectionRecord],
        audit: &impl Fn(&[String], &str) -> Vec<String>,
        mentions: &impl Fn(&str, &str) -> bool,
    ) -> Result<(), String> {
        if self.timestamp <= 0 {
            return Ok(());
        }
        let today = self.timestamp.div_euclid(86_400_000);
        for td in directions {
            if td.closed || td.whose_move != "counterparty-owes-reply" {
                continue;
            }
            let Some(sent) = parse_iso_day(&td.last_outbound_iso) else {
                continue;
            };
            let days = today.saturating_sub(sent);
            let refs = audit(std::slice::from_ref(&td.last_outbound_ref), "");
            if !(4..=45).contains(&days)
                || refs.is_empty()
                || !mentions(&td.last_outbound_ref, &td.subject)
            {
                continue;
            }
            let Some(person) = self.counterparty(&td.counterparty) else {
                continue;
            };
            let date = td.last_outbound_iso.chars().take(10).collect::<String>();
            let channel = if td.channel.is_empty() {
                "Messages"
            } else {
                &td.channel
            };
            self.tension(
                ReadBetweenLinesTension {
                    kind: "silent-dependency".into(),
                    title: format!("Waiting {days}d on {person} ({channel})"),
                    detail: format!("{} — principal spoke last on {date}.", td.subject),
                    involved_entities: vec![person],
                    ..Default::default()
                },
                refs,
                true,
            );
        }
        self.birthdays(today)
    }

    fn birthdays(&mut self, today: i64) -> Result<(), String> {
        for id in self.admitted.clone() {
            let Some(person) = self.book.entities.get(&id).cloned() else {
                continue;
            };
            if person.kind != Kind::Person || Some(&id) == self.principal.as_ref() {
                continue;
            }
            let attrs = &person.attributes;
            let (Some(raw), Some(source)) = (attrs.get("birthday"), attrs.get("birthday_source"))
            else {
                continue;
            };
            let Some((tag, when, days)) = upcoming(raw, today) else {
                continue;
            };
            // The Swift claim is literal, so it never appears among semantic
            // edges. Only the nearer 30-day window becomes a planning alert.
            self.book.assert_claim(
                &AssertClaimRequest {
                    subject: id.clone(),
                    predicate: Predicate::StatusIs,
                    object_literal: format!("{tag} ({when})"),
                    slot_key: "has_upcoming_birthday".into(),
                    source_ref: source.clone(),
                    valid_from: tag,
                    explanation: format!("Contact birthday {raw} is {when}"),
                    ..Default::default()
                },
                Authority::DecisionModel,
                "distillation",
                self.timestamp,
                &mut self.index,
                &mut DirtySet::default(),
            )?;
            if days <= 30 {
                let name = &person.canonical_name;
                let sphere = attrs
                    .get("sphere")
                    .filter(|s| !s.is_empty())
                    .map_or_else(String::new, |s| format!(" [{s}]"));
                self.tension(
                    ReadBetweenLinesTension {
                        kind: "personal-context".into(),
                        title: format!("Upcoming birthday: {name} ({when})"),
                        detail: format!("{name}'s birthday ({raw}) is {when}{sphere}."),
                        involved_entities: vec![name.clone()],
                        ..Default::default()
                    },
                    vec![source.clone()],
                    true,
                );
            }
        }
        Ok(())
    }
}
