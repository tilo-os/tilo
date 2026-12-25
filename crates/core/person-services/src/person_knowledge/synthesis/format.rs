//! Model handoff, in the profiler's section order and with its display limits.
use super::{Authority, BTreeMap, Kind, ProfileKnowledge, clean_one_line, description, fold_key};
use tilo_actions::remote::person_knowledge::{EntityRecord, EpistemicKind};

fn attr<'a>(e: &'a EntityRecord, key: &str) -> &'a str {
    e.attributes.get(key).map_or("", String::as_str)
}

fn joined(items: &[&str], sep: &str) -> String {
    items
        .iter()
        .copied()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(sep)
}

fn field(text: &str, before: &str, after: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("{before}{text}{after}")
    }
}

fn organization(e: &EntityRecord) -> String {
    let domains = e
        .aliases
        .iter()
        .filter(|a| a.contains('.') && !a.contains([' ', '@']))
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let summary = description(&e.status, &clean_one_line(&e.summary, 560))
        .chars()
        .take(140)
        .collect::<String>();
    format!(
        "- **{}**{}{}{}",
        e.canonical_name,
        field(
            e.attributes
                .get("sphere")
                .map_or(e.sphere.as_str(), String::as_str),
            " [",
            "]"
        ),
        field(&domains, " domains=[", "]"),
        field(&summary, " — ", "")
    )
}

fn person(e: &EntityRecord) -> String {
    let role = joined(&[attr(e, "role"), attr(e, "organization")], " @ ");
    let meta = joined(&[attr(e, "sphere"), &role], " · ");
    let email = e
        .aliases
        .iter()
        .find(|a| a.contains('@'))
        .map_or("", String::as_str);
    format!(
        "- **{}**{}{}{}{}{}{}",
        e.canonical_name,
        field(email, " <", ">"),
        field(&meta, " (", ")"),
        field(attr(e, "channel"), " via [", "]"),
        field(attr(e, "language"), " lang=", ""),
        field(attr(e, "birthday"), " bday=", ""),
        field(attr(e, "note"), " (NOTE: ", ")")
    )
}

impl ProfileKnowledge {
    #[must_use]
    pub fn baseline(&self) -> String {
        self.format(false)
    }

    pub(super) fn format(&self, mastered: bool) -> String {
        let mut rows: Vec<_> = self
            .book
            .entities
            .values()
            .filter(|e| {
                if mastered {
                    self.admitted.contains(&e.id)
                } else {
                    e.authority == Authority::DecisionModel
                        && (!e.source_ref.starts_with("src:contact-")
                            || self.principal.as_ref() == Some(&e.id)
                            || e.sphere == super::KnowledgeSphere::Family)
                }
            })
            .collect();
        if rows.is_empty() && self.alerts.is_empty() && self.edges.is_empty() {
            return String::new();
        }
        rows.sort_by_key(|e| {
            (
                self.principal.as_ref() != Some(&e.id),
                attr(e, "tier") != "core",
                &e.canonical_name,
            )
        });
        let header = if mastered {
            "Tier-1 Mastered Knowledge Graph (Authoritative Entities, Relations & Tensions)"
        } else {
            "Verified Knowledge Graph Entity Master (Canonical IDs, Unified Companies & Bot Exclusions)"
        };
        let mut lines = vec![format!("\n## {header}")];
        let mut orgs = rows
            .iter()
            .filter(|e| e.kind == Kind::Company)
            .take(24)
            .peekable();
        if orgs.peek().is_some() {
            lines.push("### Canonical Organizations (ONE node per company — NEVER duplicate by domain or legal suffix):".into());
            lines.extend(orgs.map(|e| organization(e)));
        }
        let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let (personal, work): (Vec<&EntityRecord>, Vec<&EntityRecord>) = rows
            .into_iter()
            .filter(|e| e.kind == Kind::Person)
            .partition(|e| {
                matches!(
                    attr(e, "sphere"),
                    "family" | "personal-friend" | "ex-partner" | "personal-context"
                )
            });
        if !personal.is_empty() || !work.is_empty() {
            lines.push("### Verified Humans (Work, Family & Personal — NEVER merge two distinct humans who share a first name):".into());
            for e in work.iter().take(26).chain(personal.iter().take(14)) {
                lines.push(person(e));
            }
            for e in work.into_iter().chain(personal) {
                if let Some(first) = fold_key(&e.canonical_name).split_whitespace().next() {
                    names
                        .entry(first.into())
                        .or_default()
                        .push(e.canonical_name.clone());
                }
            }
        }
        if mastered {
            self.relations(&mut lines);
        }
        let mut warnings = Vec::new();
        for (first, mut people) in names {
            if people.len() > 1 {
                people.sort();
                let mut chars = first.chars();
                if let Some(c) = chars.next() {
                    warnings.push(format!(
                        "'{}{}' -> {}",
                        c.to_uppercase(),
                        chars.as_str(),
                        people.join(" vs. ")
                    ));
                }
            }
        }
        if !warnings.is_empty() {
            lines.push(format!(
                "### Ambiguous First-Name Disambiguation Warning (NEVER conflate): {}",
                warnings.join("; ")
            ));
        }
        if !self.excluded.is_empty() {
            lines.push(format!("### Already-Excluded Automated / Bot / Non-Human Senders (DO NOT include as people): {}",self.excluded.iter().take(12).cloned().collect::<Vec<_>>().join("; ")));
        }
        lines.push(String::new());
        lines.join("\n")
    }

    fn relations(&self, lines: &mut Vec<String>) {
        if !self.edges.is_empty() {
            lines.push("### Verified Semantic Relations:".into());
            for (id, pred) in self.edges.iter().take(45) {
                let Some(c) = self
                    .book
                    .claims
                    .get(id)
                    .filter(|c| c.superseded_at_ms.is_none())
                else {
                    continue;
                };
                let Some(obj) = &c.object_entity_id else {
                    continue;
                };
                let refs = c
                    .source_ref
                    .split(',')
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(",");
                let evidence = c.explanation.chars().take(100).collect::<String>();
                let tag = if c.epistemic == EpistemicKind::Observed {
                    ""
                } else {
                    c.epistemic.as_str()
                };
                lines.push(format!(
                    "- {} `{pred}` {} [{refs}]{}{}",
                    self.book.entity_name(&c.subject_id),
                    self.book.entity_name(obj),
                    field(tag, " (", ")"),
                    field(&evidence, " — ", "")
                ));
            }
        }
        if !self.alerts.is_empty() {
            lines.push("### Read-Between-the-Lines Tensions & Operational Alerts:".into());
            for (id, label) in self.alerts.iter().take(18) {
                if let Some(t) = self.book.contradictions.get(id) {
                    let detail = t.detail.chars().take(180).collect::<String>();
                    let refs = t
                        .source_refs
                        .iter()
                        .take(2)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(",");
                    lines.push(format!("- [{label}] **{}**: {detail} [{refs}]", t.headline));
                }
            }
        }
    }
}
