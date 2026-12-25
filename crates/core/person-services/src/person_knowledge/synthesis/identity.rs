//! Strict kind-scoped resolution before the knowledge book performs an upsert.
//! A shared identifier is negative evidence for a join, never a bridge.
use super::{
    Authority, BTreeMap, BTreeSet, DirtySet, Kind, ProfileKnowledge, SemanticRelation,
    UpsertEntityRequest, clean_one_line, entity, fold_key, seed, wire,
};

#[derive(Default)]
pub(super) struct Identities {
    names: BTreeMap<(Kind, String), Option<String>>,
    person_aliases: BTreeMap<String, Option<String>>,
    owners: BTreeMap<String, String>,
    shared: BTreeSet<String>,
    rejected: BTreeSet<String>,
}

fn key(kind: Kind, raw: &str) -> String {
    let mut name = fold_key(raw);
    if kind == Kind::Company {
        while let Some((stem, last)) = name.rsplit_once(' ') {
            if !matches!(
                last,
                "inc" | "llc" | "ltd" | "gmbh" | "limited" | "corp" | "corporation" | "ag" | "plc"
            ) {
                break;
            }
            name = stem.to_owned();
        }
    }
    name
}

fn hard_key(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if let Some((user, domain)) = raw.split_once('@') {
        return (!user.is_empty()
            && domain.contains('.')
            && !raw.contains(char::is_whitespace)
            && !domain.contains('@'))
        .then(|| raw.to_ascii_lowercase());
    }
    if !raw
        .chars()
        .all(|c| c.is_ascii_digit() || "+-(). ".contains(c))
    {
        return None;
    }
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    (7..=15).contains(&digits.len()).then(|| {
        digits
            .get(digits.len().saturating_sub(10)..)
            .unwrap_or_default()
            .to_owned()
    })
}

fn automated(email: &str) -> bool {
    let Some((local, host)) = email.split_once('@') else {
        return false;
    };
    seed::is_bulk_sender_email(email)
        || matches!(
            local.split('+').next().unwrap_or(""),
            "support"
                | "info"
                | "sales"
                | "billing"
                | "admin"
                | "hello"
                | "team"
                | "jobs"
                | "help"
                | "assistant"
                | "bot"
                | "alerts"
                | "postmaster"
        )
        || [
            "privaterelay.appleid.com",
            "-resident.",
            "leasing",
            "residential",
            "apartments",
            "properties",
            "docusign.",
            "meetelise.",
        ]
        .iter()
        .any(|token| host.contains(token))
        || (host == "icloud.com" && local.contains("_at_"))
}

fn nonhuman(name: &str) -> bool {
    let lower = name.to_lowercase();
    name.contains(['@', ';', '<', '>'])
        || [
            " via ",
            " from ",
            " at ",
            " über ",
            "redacted",
            "[bot]",
            "draft to:",
            "(google docs)",
        ]
        .iter()
        .any(|cue| lower.contains(cue))
        || fold_key(name).split_whitespace().any(|part| {
            matches!(
                part,
                "bot"
                    | "recipient"
                    | "undisclosed"
                    | "newsletter"
                    | "notifications"
                    | "support"
                    | "automated"
                    | "leasing"
                    | "team"
            )
        })
}

impl Identities {
    pub(super) fn from_candidates(candidates: &[UpsertEntityRequest]) -> Self {
        let mut ids = Self::default();
        for p in candidates.iter().filter(|e| e.kind == Kind::Person) {
            let name = fold_key(&p.canonical_name);
            for alias in p.aliases.iter().filter_map(|s| hard_key(s)) {
                if ids
                    .owners
                    .insert(alias.clone(), name.clone())
                    .is_some_and(|prior| prior != name)
                {
                    ids.shared.insert(alias);
                }
            }
        }
        ids.owners.retain(|id, _| !ids.shared.contains(id));
        ids
    }

    fn register(&mut self, kind: Kind, name: &str, id: &str) {
        let k = key(kind, name);
        if k.is_empty() {
            return;
        }
        Self::register_unique(&mut self.names, (kind, k), id);
    }

    fn register_unique<K: Ord>(map: &mut BTreeMap<K, Option<String>>, key: K, id: &str) {
        map.entry(key)
            .and_modify(|v| {
                if v.as_deref() != Some(id) {
                    *v = None;
                }
            })
            .or_insert_with(|| Some(id.to_owned()));
    }
}

impl ProfileKnowledge {
    pub(super) fn resolve(&self, kind: Kind, name: &str) -> Option<String> {
        self.identities.names.get(&(kind, key(kind, name)))?.clone()
    }

    pub(super) fn endpoint(&self, kind: Kind, name: &str) -> Option<String> {
        // A model alias may name a relation endpoint. It must never merge
        // a later canonical person into the first person in response order.
        let id = self.resolve(kind, name).or_else(|| {
            if kind != Kind::Person {
                return None;
            }
            self.identities.person_aliases.get(&fold_key(name))?.clone()
        })?;
        if kind == Kind::Person && !self.admitted.contains(&id) {
            return None;
        }
        if kind == Kind::Person
            && !fold_key(name).contains(' ')
            && self.book.entities.values().any(|e| {
                e.kind == Kind::Person
                    && e.id != id
                    && fold_key(&e.canonical_name).split_whitespace().next()
                        == Some(&fold_key(name))
            })
        {
            return None;
        }
        Some(id)
    }

    /// Swift also creates mentioned endpoints absent from the model's entity
    /// arrays. Only a cited, visible source may supply such a name. Relations
    /// alone never admit a person past the human and disambiguation checks.
    pub(super) fn relation_endpoint(
        &mut self,
        kind: Kind,
        name: &str,
        refs: &[String],
        mentions: &impl Fn(&str, &str) -> bool,
    ) -> Option<String> {
        if self.identities.rejected.contains(&fold_key(name)) {
            return None;
        }
        if let Some(id) = self.endpoint(kind, name) {
            // A previous relation's mentioned endpoint is not independent
            // evidence for a new relation.
            if self
                .book
                .entities
                .get(&id)?
                .attributes
                .get("tier")
                .is_some_and(|t| t == "mentioned")
                && !refs.iter().any(|r| mentions(r, name))
            {
                return None;
            }
            return Some(id);
        }
        if kind == Kind::Person || name.trim().is_empty() || name.len() > 140 {
            return None;
        }
        let source = refs.iter().find(|id| mentions(id, name))?;
        let mut req = entity(kind, name, "", "", "");
        req.attributes.insert("tier".into(), "mentioned".into());
        self.admit(req, std::slice::from_ref(source))
    }

    pub(super) fn put(
        &mut self,
        mut req: UpsertEntityRequest,
        authority: Authority,
    ) -> Option<String> {
        let name = clean_one_line(&req.canonical_name, 140);
        if fold_key(&name).is_empty() || req.source_ref.is_empty() {
            return None;
        }
        let mut target = self.resolve(req.kind, &name);
        if req.kind == Kind::Company && self.identities.rejected.contains(&fold_key(&name)) {
            return None;
        }
        if req.kind == Kind::Person {
            let principal = req
                .attributes
                .get("sphere")
                .is_some_and(|s| s == "principal");
            if !principal
                && (nonhuman(&name)
                    || target
                        .as_ref()
                        .is_some_and(|id| Some(id) == self.principal.as_ref())
                    || req.aliases.iter().any(|a| {
                        automated(a)
                            || (a.contains('@')
                                && self.identities.shared.contains(a)
                                && req.source_ref.starts_with("src:mail-"))
                    }))
            {
                return None;
            }
            // Nicknames and model aliases are not identity keys. Only keep
            // hard identifiers present in this snapshot's deterministic seed.
            req.aliases = req
                .aliases
                .iter()
                .filter_map(|a| hard_key(a))
                .filter(|a| !self.identities.shared.contains(a) && !automated(a))
                .collect();
        } else if req.kind == Kind::Company {
            let domain = name.to_ascii_lowercase();
            if matches!(domain.as_str(), "personal" | "family")
                || (domain.contains('.') && !domain.contains(' ') && !seed::is_work_domain(&domain))
            {
                return None;
            }
            let mut hits: BTreeSet<_> = req
                .aliases
                .iter()
                .filter_map(|a| self.resolve(Kind::Company, a))
                .collect();
            hits.extend(target);
            if hits.len() > 1 {
                return None;
            }
            target = hits.pop_first();
            req.aliases.sort();
        }
        let result = self
            .book
            .upsert_resolved(
                &req,
                (name.clone(), target),
                authority,
                "distillation",
                self.timestamp,
                &mut self.index,
                &mut DirtySet::default(),
            )
            .ok()?;
        let e = result.entity;
        self.identities.register(e.kind, &name, &e.id);
        if e.kind != Kind::Person {
            for alias in &e.aliases {
                self.identities.register(e.kind, alias, &e.id);
            }
        }
        Some(e.id)
    }

    pub(super) fn admit(
        &mut self,
        mut req: UpsertEntityRequest,
        refs: &[String],
    ) -> Option<String> {
        req.source_ref.clone_from(refs.first()?);
        let id = self.put(req, Authority::LargeModel)?;
        self.admitted.insert(id.clone());
        Some(id)
    }

    pub(super) fn reject(&mut self, item: &wire::RejectedNonEntity) {
        let name = clean_one_line(&item.raw_name, 100);
        if !name.is_empty() {
            self.identities.rejected.insert(fold_key(&name));
            let reason = if item.reason.is_empty() {
                "non-human/noise".to_owned()
            } else {
                clean_one_line(&item.reason, 120)
            };
            self.excluded
                .push(format!("{name} (AI Master rejected: {reason})"));
        }
        if let Some(identifier) = hard_key(&item.identifier) {
            self.identities.rejected.insert(identifier);
        }
    }

    pub(super) fn organization(&mut self, name: &str, refs: &[String]) -> Option<String> {
        if self.identities.rejected.contains(&fold_key(name)) {
            return None;
        }
        if let Some(id) = self.resolve(Kind::Company, name) {
            self.admitted.insert(id.clone());
            return Some(id);
        }
        self.admit(entity(Kind::Company, name, "", "", ""), refs)
    }

    pub(super) fn person(
        &mut self,
        mut p: wire::MasteredPerson,
        refs: &[String],
        birthday: Option<(String, String)>,
    ) -> Result<(), String> {
        let name = &p.canonical_name;
        let existing = self.resolve(Kind::Person, name);
        let principal = existing.is_some() && existing == self.principal;
        let folded = fold_key(name);
        let rejected = &self.identities.rejected;
        // A claimed email/phone must never override an incompatible full
        // name or identify the principal on its own. Unknown keys are ignored.
        let incompatible = p
            .emails
            .iter()
            .chain(&p.phones)
            .filter_map(|s| hard_key(s))
            .any(|a| {
                rejected.contains(&a)
                    || automated(&a)
                    || (a.contains('@') && self.identities.shared.contains(&a))
                    || self
                        .identities
                        .owners
                        .get(&a)
                        .is_some_and(|owner| owner != &folded)
            });
        if refs.is_empty()
            || incompatible
            || (!principal
                && (p.sphere.eq_ignore_ascii_case("principal")
                    || p.tier.eq_ignore_ascii_case("principal")
                    || rejected.contains(&folded)
                    || existing
                        .as_ref()
                        .and_then(|id| self.book.entities.get(id))
                        .is_some_and(|e| e.aliases.iter().any(|a| rejected.contains(a)))))
        {
            return Ok(());
        }
        // Preserve the deterministic principal. Documentary evidence about
        // a namesake cannot edit the person's own role or contact details.
        if principal {
            return Ok(());
        }
        // This would otherwise add both a verified role annotation and a
        // company node before the implicit employment link is audited.
        if !super::supports_relation("works_at", refs) {
            p.organization.clear();
        }
        let mut req = entity(Kind::Person, name, &p.sphere, "", &p.summary);
        // A model date alone is not contact evidence.
        if let Some((date, source)) = birthday
            && (p.birthday.is_empty() || p.birthday == date)
        {
            req.attributes.insert("birthday".into(), date);
            req.attributes.insert("birthday_source".into(), source);
        }
        for (attr, value) in [
            ("role", &p.role),
            ("organization", &p.organization),
            ("language", &p.preferred_language),
            ("note", &p.disambiguation_note),
            ("tier", &p.tier),
        ] {
            if !value.is_empty() {
                req.attributes.insert(attr.into(), value.clone());
            }
        }
        let Some(id) = self.admit(req, refs) else {
            return Ok(());
        };
        for alias in p
            .aliases
            .iter()
            .filter(|a| fold_key(a).contains(' ') && !nonhuman(a))
        {
            Identities::register_unique(&mut self.identities.person_aliases, fold_key(alias), &id);
        }
        if !p.organization.is_empty()
            && let Some(org) = self.organization(&p.organization, refs)
        {
            let pred = match p.sphere.as_str() {
                "founder" => "cofounder_of",
                "investor" => "investor_at",
                "advisor-board" => "advisor_to",
                _ => "works_at",
            };
            let evidence = if p.role.is_empty() {
                p.summary
            } else {
                format!("{} — {}", p.role, p.summary)
            };
            self.link(
                &id,
                &org,
                pred,
                refs,
                &SemanticRelation {
                    evidence,
                    ..Default::default()
                },
            )?;
        }
        Ok(())
    }
}
