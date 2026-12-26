//! Zero-LLM, Day-1 deterministic raw-to-graph seeder & loose-data cross-source linker.
//!
//! Runs automatically on `sync_device_context` (and idempotently before distillation projection)
//! at `KnowledgeAuthority::DecisionModel`, so `assistant.knowledge` is populated immediately on
//! first sync with zero user setup:
//! - Masters Principal, Primary Company, Contacts, Mail correspondents, Calendar attendees,
//!   Messages/WhatsApp counterparties, Git repos, Strategy Docs, and `SaaS` tools with unified
//!   cross-channel aliases (emails, normalized phone digits, domains, repo slugs).
//! - Emits real typed entity-to-entity edges (`works_at`, `owns`, `member_of`, `uses_tool`,
//!   `partner_of`, `depends_on`, `blocked_by`, `committed_to`, `relates_to_concept`) backed by
//!   exact raw `[src:...]` pointers.
//! - Scans loose artifacts (Notes, Documents, Reminders, Mail, Messages) with word-boundary
//!   entity matching to link co-occurring people, projects, companies, and systems across silos.

use std::collections::{BTreeMap, HashMap, HashSet};

use tilo_actions::remote::person_device_context::DeviceContextSections;
use tilo_actions::remote::person_knowledge::{
    AssertClaimRequest, ConfidenceLevel, EntityKind, EpistemicKind, IngestUpdateRequest,
    KnowledgeAuthority, KnowledgeSphere, Predicate, UpdateEventKind, UpsertEntityRequest,
};

use super::model::{clean_one_line, fold_key, slugify, today_iso};

const GENERIC_EMAIL_DOMAINS: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "yahoo.com",
    "proton.me",
    "protonmail.com",
    "gmx.de",
    "web.de",
    "t-online.de",
    "fastmail.com",
    "hey.com",
    "users.noreply.github.com",
    "noreply.github.com",
    "github.com",
    "docusign.net",
    "docusign.com",
    "calendar-notification.google.com",
];

const BULK_LOCAL_PARTS: &[&str] = &[
    "noreply",
    "no-reply",
    "donotreply",
    "do-not-reply",
    "mailer-daemon",
    "notifications",
    "newsletter",
    "updates",
    "marketing",
    "promo",
    "promotions",
    "digest",
    "bounce",
];

const KNOWN_SAAS_TOOLS: &[(&str, &str)] = &[
    ("github.com", "GitHub"),
    ("gitlab.com", "GitLab"),
    ("linear.app", "Linear"),
    ("figma.com", "Figma"),
    ("notion.so", "Notion"),
    ("slack.com", "Slack"),
    ("stripe.com", "Stripe"),
    ("vercel.com", "Vercel"),
    ("cloudflare.com", "Cloudflare"),
    ("supabase.com", "Supabase"),
    ("sentry.io", "Sentry"),
    ("datadoghq.com", "Datadog"),
    ("posthog.com", "PostHog"),
    ("hubspot.com", "HubSpot"),
    ("atlassian.net", "Atlassian"),
    ("asana.com", "Asana"),
    ("airtable.com", "Airtable"),
    ("ramp.com", "Ramp"),
    ("mercury.com", "Mercury"),
    ("granola.ai", "Granola"),
    ("intercom.com", "Intercom"),
    ("miro.com", "Miro"),
    ("cal.com", "Cal.com"),
    ("docusign.com", "DocuSign"),
];

const LOOSE_MATCH_STOPWORDS: &[&str] = &[
    "work",
    "home",
    "mail",
    "note",
    "notes",
    "team",
    "chat",
    "plan",
    "test",
    "main",
    "info",
    "data",
    "sync",
    "call",
    "meet",
    "meeting",
    "week",
    "daily",
    "weekly",
    "inbox",
    "draft",
    "update",
    "review",
    "apple",
    "google",
    "calendar",
    "reminder",
    "reminders",
    "messages",
    "general",
    "personal",
    "company",
    "project",
    "projects",
    "family",
];

fn normalize_phone_digits(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if digits.len() >= 10 {
        let start = digits.len().saturating_sub(10);
        Some(digits.get(start..).unwrap_or(&digits).to_owned())
    } else {
        None
    }
}

fn email_domain(raw: &str) -> Option<String> {
    let clean = raw.trim().to_ascii_lowercase();
    let (_, dom) = clean.split_once('@')?;
    let host = dom.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-');
    if host.contains('.') && host.len() >= 4 {
        Some(host.to_owned())
    } else {
        None
    }
}

pub(super) fn is_work_domain(domain: &str) -> bool {
    let low = domain.trim().to_ascii_lowercase();
    !low.is_empty()
        && low.contains('.')
        && !GENERIC_EMAIL_DOMAINS.contains(&low.as_str())
        && !low.ends_with(".noreply.github.com")
}

pub(super) fn is_bulk_sender_email(email: &str) -> bool {
    let low = email.trim().to_ascii_lowercase();
    let local = low.split_once('@').map_or(low.as_str(), |(l, _)| l);
    BULK_LOCAL_PARTS.iter().any(|p| local.contains(p))
}

fn company_name_from_domain(domain: &str) -> String {
    let host = domain
        .trim()
        .to_ascii_lowercase()
        .trim_start_matches("www.")
        .trim_start_matches("mail.")
        .trim_start_matches("app.")
        .to_owned();
    let stem = host.split('.').next().unwrap_or(&host);
    let mut parts = Vec::new();
    for seg in stem.split(['-', '_']) {
        let mut chars = seg.chars();
        if let Some(first) = chars.next() {
            parts.push(format!("{}{}", first.to_ascii_uppercase(), chars.as_str()));
        }
    }
    parts.join(" ")
}

fn parse_participant(raw: &str) -> (String, Option<String>) {
    let cleaned = raw
        .trim()
        .trim_end_matches("[declined]")
        .trim_end_matches("[tentative]")
        .trim();
    if let Some(lt) = cleaned.find('<')
        && let Some(rest) = cleaned.get(lt.saturating_add(1)..)
        && let Some(gt) = rest.find('>')
    {
        let email = rest.get(..gt).unwrap_or("").trim().to_ascii_lowercase();
        let name = cleaned.get(..lt).unwrap_or("").trim().to_owned();
        if email.contains('@') {
            return (name, Some(email));
        }
    }
    if cleaned.contains('@') && !cleaned.contains(' ') {
        return (String::new(), Some(cleaned.to_ascii_lowercase()));
    }
    (cleaned.to_owned(), None)
}

fn display_name_from_email(email: &str) -> String {
    let local = email.split_once('@').map_or(email, |(l, _)| l);
    let mut words = Vec::new();
    for seg in local.split(['.', '_', '-', '+']) {
        let seg = seg.trim();
        if seg.is_empty() || seg.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let mut chars = seg.chars();
        if let Some(first) = chars.next() {
            words.push(format!("{}{}", first.to_ascii_uppercase(), chars.as_str()));
        }
    }
    words.join(" ")
}

struct SeedBuilder {
    defer_resolution: bool,
    omit_work: bool,
    entities: Vec<UpsertEntityRequest>,
    key_to_idx: HashMap<String, usize>,
    claims: Vec<AssertClaimRequest>,
    claim_dedup: HashSet<(String, Predicate, String)>,
}

impl SeedBuilder {
    fn new() -> Self {
        Self {
            entities: Vec::new(),
            defer_resolution: false,
            omit_work: false,
            key_to_idx: HashMap::new(),
            claims: Vec::new(),
            claim_dedup: HashSet::new(),
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "masters an entity across aliases without duplicate nodes in one seed batch"
    )]
    fn master_entity(
        &mut self,
        canonical_name: &str,
        kind: EntityKind,
        sphere: KnowledgeSphere,
        aliases: &[String],
        summary: &str,
        source_ref: &str,
    ) -> Option<String> {
        let clean = clean_one_line(canonical_name, 140);
        let name_fk = fold_key(&clean);
        if clean.is_empty() || name_fk.is_empty() {
            return None;
        }
        let mut lookup_keys = vec![name_fk.clone()];
        for a in aliases {
            let fk = fold_key(a);
            if !fk.is_empty() && !lookup_keys.contains(&fk) {
                lookup_keys.push(fk);
            }
        }
        // The profiler must identify shared mailboxes and phones across the
        // entire snapshot before any alias joins can be made.
        if self.defer_resolution {
            lookup_keys.clear();
        }
        let existing_idx = lookup_keys
            .iter()
            .find_map(|k| self.key_to_idx.get(k).copied());

        if let Some(idx) = existing_idx
            && let Some(ent) = self.entities.get_mut(idx)
        {
            // Upgrade generic/email-derived name when a cleaner multi-word human name arrives.
            if ent.canonical_name.contains('@') && !clean.contains('@') {
                let old_name = ent.canonical_name.clone();
                ent.canonical_name.clone_from(&clean);
                if !ent
                    .aliases
                    .iter()
                    .any(|a| fold_key(a) == fold_key(&old_name))
                {
                    ent.aliases.push(old_name);
                }
            }
            if ent.summary.is_empty() && !summary.trim().is_empty() {
                ent.summary = clean_one_line(summary, 300);
            }
            if ent.sphere == KnowledgeSphere::General && sphere != KnowledgeSphere::General {
                ent.sphere = sphere;
            }
            let canon_fk = fold_key(&ent.canonical_name);
            for raw_alias in std::iter::once(&clean).chain(aliases.iter()) {
                let ca = clean_one_line(raw_alias, 120);
                let fk = fold_key(&ca);
                if !ca.is_empty()
                    && !fk.is_empty()
                    && fk != canon_fk
                    && !ent.aliases.iter().any(|a| fold_key(a) == fk)
                    && ent.aliases.len() < 16
                {
                    ent.aliases.push(ca);
                }
            }
            for k in lookup_keys {
                self.key_to_idx.entry(k).or_insert(idx);
            }
            return Some(ent.canonical_name.clone());
        }

        let mut clean_aliases: Vec<String> = Vec::new();
        for a in aliases {
            let ca = clean_one_line(a, 120);
            let fk = fold_key(&ca);
            if !ca.is_empty()
                && !fk.is_empty()
                && fk != name_fk
                && !clean_aliases.iter().any(|x| fold_key(x) == fk)
                && clean_aliases.len() < 16
            {
                clean_aliases.push(ca);
            }
        }
        let idx = self.entities.len();
        self.entities.push(UpsertEntityRequest {
            canonical_name: clean.clone(),
            kind,
            sphere,
            aliases: clean_aliases,
            summary: clean_one_line(summary, 300),
            status: String::new(),
            attributes: BTreeMap::new(),
            source_ref: clean_one_line(source_ref, 180),
            authority: Some(KnowledgeAuthority::DecisionModel),
        });
        for k in lookup_keys {
            self.key_to_idx.entry(k).or_insert(idx);
        }
        Some(clean)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "emits deduplicated deterministic edge or literal claim with raw sourceRef"
    )]
    fn assert_edge(
        &mut self,
        subject: &str,
        predicate: Predicate,
        object_entity: Option<&str>,
        object_literal: &str,
        slot_key: &str,
        source_ref: &str,
        explanation: &str,
    ) {
        if self.defer_resolution {
            return;
        }
        let subj_fk = fold_key(subject);
        if subj_fk.is_empty() || source_ref.trim().is_empty() {
            return;
        }
        if let Some(obj) = object_entity
            && fold_key(obj) == subj_fk
        {
            return;
        }
        let dedup_obj = object_entity.map_or_else(|| fold_key(object_literal), fold_key);
        if dedup_obj.is_empty() {
            return;
        }
        if !self.claim_dedup.insert((subj_fk, predicate, dedup_obj)) {
            return;
        }
        self.claims.push(AssertClaimRequest {
            subject: subject.to_owned(),
            predicate,
            object_entity: object_entity.map(str::to_owned),
            object_literal: clean_one_line(object_literal, 240),
            slot_key: slot_key.to_owned(),
            explanation: clean_one_line(explanation, 280),
            epistemic: EpistemicKind::Observed,
            confidence: ConfidenceLevel::Medium,
            blind_spots: String::new(),
            source_ref: clean_one_line(source_ref, 180),
            excerpt: String::new(),
            valid_from: String::new(),
            authority: Some(KnowledgeAuthority::DecisionModel),
        });
    }
}

fn contains_phrase_boundary(haystack_padded: &str, phrase: &str) -> bool {
    if phrase.len() < 4 || LOOSE_MATCH_STOPWORDS.contains(&phrase) {
        return false;
    }
    let needle = format!(" {phrase} ");
    haystack_padded.contains(&needle)
}

fn padded_folded(raw: &str) -> String {
    let f = fold_key(raw);
    if f.is_empty() {
        String::new()
    } else {
        format!(" {f} ")
    }
}

/// Build an idempotent `IngestUpdateRequest` directly from raw `DeviceContextSections`
/// using zero LLM calls. Masters entities with unified email/phone/domain aliases,
/// wires typed entity-to-entity edges, and links loose artifacts across sources.
#[must_use]
pub fn build_device_context_seed_update(
    sections: &DeviceContextSections,
    now_ms: i64,
) -> Option<IngestUpdateRequest> {
    visible_seed(sections, now_ms, None)
}

pub(super) fn visible_seed(
    sections: &DeviceContextSections,
    now_ms: i64,
    projection: Option<(&super::isolation::Projection, &str)>,
) -> Option<IngestUpdateRequest> {
    let mut builder = SeedBuilder::new();
    if let Some((view, device)) = projection
        && let (Some(decisions), Some(profile)) = (&view.decisions, &sections.profile)
    {
        builder.omit_work = !decisions.allows_work(device, now_ms, profile);
    }
    let mut b = build_seed(sections, builder, now_ms);
    if projection.is_some_and(|(view, _)| !view.isolated) {
        // A file can contribute an alias or summary to the principal in
        // this very seed. Resolve the same eligible input together, then
        // reinsert only the Profile rows excluded from the cached graph.
        b.entities.retain(|e| e.source_ref == "src:profile");
        b.claims.retain(|c| c.source_ref == "src:profile");
    }
    if b.entities.is_empty() && b.claims.is_empty() {
        return None;
    }

    Some(IngestUpdateRequest {
        kind: UpdateEventKind::Sync,
        title: "Deterministic Day-1 Device Context Seed".to_owned(),
        summary: format!(
            "Mastered {} entities and {} cross-source typed claims directly from raw device context.",
            b.entities.len(),
            b.claims.len()
        ),
        source_ref: "src:device-sync".to_owned(),
        at_date: today_iso(now_ms),
        concepts: Vec::new(),
        entities: b.entities,
        supersede: Vec::new(),
        claims: b.claims,
    })
}

pub(super) fn profile_candidates(
    sections: &DeviceContextSections,
    now_ms: i64,
) -> Vec<UpsertEntityRequest> {
    let builder = SeedBuilder {
        defer_resolution: true,
        ..SeedBuilder::new()
    };
    build_seed(sections, builder, now_ms).entities
}

#[allow(
    clippy::too_many_lines,
    reason = "deterministic Day-1 multi-source entity mastering and cross-source loose-data linker"
)]
fn build_seed(sections: &DeviceContextSections, mut b: SeedBuilder, now_ms: i64) -> SeedBuilder {
    let mut own_emails: HashSet<String> = HashSet::new();
    let mut primary_domains: HashSet<String> = HashSet::new();
    let mut principal_name: Option<String> = None;
    let mut primary_company: Option<String> = None;

    // 1. Principal & Primary Company from Profile + Me card
    if let Some(p) = &sections.profile {
        let mut p_aliases = Vec::new();
        if !p.nickname.trim().is_empty() {
            p_aliases.push(p.nickname.clone());
        }
        if !p.git_name.trim().is_empty() {
            p_aliases.push(p.git_name.clone());
        }
        for e in &p.emails {
            let norm = e.trim().to_ascii_lowercase();
            if norm.contains('@') {
                own_emails.insert(norm.clone());
                p_aliases.push(norm.clone());
                if let Some(dom) = email_domain(&norm)
                    && is_work_domain(&dom)
                {
                    primary_domains.insert(dom);
                }
            }
        }
        let ge = p.git_email.trim().to_ascii_lowercase();
        if ge.contains('@') {
            own_emails.insert(ge.clone());
            p_aliases.push(ge.clone());
            if let Some(dom) = email_domain(&ge)
                && is_work_domain(&dom)
            {
                primary_domains.insert(dom);
            }
        }
        let pname = if p.full_name.trim().is_empty() {
            p.git_name.as_str()
        } else {
            p.full_name.as_str()
        };
        let role = if b.omit_work { "" } else { &p.job_title };
        if let Some(mastered) = b.master_entity(
            pname,
            EntityKind::Person,
            KnowledgeSphere::PrimaryCompany,
            &p_aliases,
            role,
            "src:profile",
        ) {
            if !role.trim().is_empty() {
                b.assert_edge(
                    &mastered,
                    Predicate::RoleIs,
                    None,
                    role,
                    "default",
                    "src:profile",
                    "",
                );
            }
            principal_name = Some(mastered);
        }
        // An email domain is not independent confirmation of a declined employer.
        let org_name = if b.omit_work || (b.defer_resolution && p.organization.trim().is_empty()) {
            String::new()
        } else if p.organization.trim().is_empty() {
            primary_domains
                .iter()
                .next()
                .map(|d| company_name_from_domain(d))
                .unwrap_or_default()
        } else {
            p.organization.trim().to_owned()
        };
        if !org_name.is_empty() {
            let dom_aliases: Vec<String> = primary_domains.iter().cloned().collect();
            if let Some(co) = b.master_entity(
                &org_name,
                EntityKind::Company,
                KnowledgeSphere::PrimaryCompany,
                &dom_aliases,
                "",
                "src:profile",
            ) {
                if let Some(ref me) = principal_name {
                    b.assert_edge(
                        me,
                        Predicate::WorksAt,
                        Some(&co),
                        "",
                        "primary-org",
                        "src:profile",
                        "",
                    );
                }
                primary_company = Some(co);
            }
        }
    }

    // 2. Contacts (unifies name + emails + phones + org + job title)
    if let Some(contacts) = &sections.contacts {
        for (idx, c) in contacts.iter().take(160).enumerate() {
            let src_ref = format!("src:contact-{:03}", idx.saturating_add(1));
            if c.is_me {
                for e in &c.emails {
                    let norm = e.trim().to_ascii_lowercase();
                    if norm.contains('@') {
                        own_emails.insert(norm);
                    }
                }
                continue;
            }
            let mut aliases = Vec::new();
            if !c.nickname.trim().is_empty() {
                aliases.push(c.nickname.clone());
            }
            let mut work_dom: Option<String> = None;
            for e in &c.emails {
                let norm = e.trim().to_ascii_lowercase();
                if norm.contains('@') {
                    aliases.push(norm.clone());
                    if work_dom.is_none()
                        && let Some(dom) = email_domain(&norm)
                        && is_work_domain(&dom)
                    {
                        work_dom = Some(dom);
                    }
                }
            }
            for ph in &c.phones {
                if let Some(digits) = normalize_phone_digits(ph) {
                    aliases.push(digits);
                }
            }
            let is_internal = work_dom
                .as_ref()
                .is_some_and(|d| primary_domains.contains(d))
                || primary_company
                    .as_ref()
                    .is_some_and(|pc| fold_key(pc) == fold_key(&c.organization));
            let is_family = c.relationships.iter().any(|r| {
                let low = r.to_ascii_lowercase();
                low.contains("spouse")
                    || low.contains("wife")
                    || low.contains("husband")
                    || low.contains("mother")
                    || low.contains("father")
                    || low.contains("sister")
                    || low.contains("brother")
                    || low.contains("parent")
                    || low.contains("child")
            });
            let sphere = if is_internal {
                KnowledgeSphere::PrimaryCompany
            } else if is_family {
                KnowledgeSphere::Family
            } else if !c.organization.trim().is_empty() || work_dom.is_some() {
                KnowledgeSphere::External
            } else {
                KnowledgeSphere::General
            };
            if let Some(person_name) = b.master_entity(
                &c.name,
                EntityKind::Person,
                sphere,
                &aliases,
                &c.job_title,
                &src_ref,
            ) {
                if !c.job_title.trim().is_empty() {
                    b.assert_edge(
                        &person_name,
                        Predicate::RoleIs,
                        None,
                        &c.job_title,
                        "default",
                        &src_ref,
                        "",
                    );
                }
                let org_raw = c
                    .organization
                    .split('/')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                let org_label = if org_raw.is_empty() && !b.defer_resolution {
                    work_dom
                        .as_deref()
                        .map(company_name_from_domain)
                        .unwrap_or_default()
                } else {
                    org_raw
                };
                if !org_label.is_empty() {
                    let org_aliases: Vec<String> = work_dom.into_iter().collect();
                    let org_sphere = if is_internal {
                        KnowledgeSphere::PrimaryCompany
                    } else {
                        KnowledgeSphere::External
                    };
                    if let Some(org_name) = b.master_entity(
                        &org_label,
                        EntityKind::Company,
                        org_sphere,
                        &org_aliases,
                        "",
                        &src_ref,
                    ) {
                        b.assert_edge(
                            &person_name,
                            Predicate::WorksAt,
                            Some(&org_name),
                            "",
                            "primary-org",
                            &src_ref,
                            "",
                        );
                    }
                }
            }
        }
    }

    // 3. Mail correspondents & external partner companies
    if let Some(mail) = &sections.mail {
        for (idx, m) in mail.iter().take(250).enumerate() {
            let src_ref = format!("src:mail-{:03}", idx.saturating_add(1));
            let addr = m.sender_address.trim().to_ascii_lowercase();
            if addr.is_empty() || own_emails.contains(&addr) {
                continue;
            }
            let work_dom = email_domain(&addr).filter(|d| is_work_domain(d));
            let is_internal = work_dom
                .as_ref()
                .is_some_and(|d| primary_domains.contains(d));
            let org_name = work_dom.as_ref().and_then(|dom| {
                let label = company_name_from_domain(dom);
                let org_sphere = if is_internal {
                    KnowledgeSphere::PrimaryCompany
                } else {
                    KnowledgeSphere::External
                };
                b.master_entity(
                    &label,
                    EntityKind::Company,
                    org_sphere,
                    std::slice::from_ref(dom),
                    "",
                    &src_ref,
                )
            });
            if let Some(ref org) = org_name
                && !is_internal
                && let Some(ref pc) = primary_company
                && fold_key(pc) != fold_key(org)
            {
                b.assert_edge(
                    pc,
                    Predicate::PartnerOf,
                    Some(org),
                    "",
                    &format!("partner-{}", slugify(org)),
                    &src_ref,
                    &m.subject,
                );
            }
            if is_bulk_sender_email(&addr) {
                continue;
            }
            let raw_name = m
                .sender
                .trim_start_matches("To:")
                .trim_start_matches("Draft to:")
                .trim();
            let candidate_name = if raw_name.is_empty()
                || raw_name.contains('@')
                || raw_name.eq_ignore_ascii_case("recipient")
            {
                display_name_from_email(&addr)
            } else {
                raw_name.to_owned()
            };
            let sphere = if is_internal {
                KnowledgeSphere::PrimaryCompany
            } else if org_name.is_some() {
                KnowledgeSphere::External
            } else {
                KnowledgeSphere::General
            };
            if let Some(person_name) = b.master_entity(
                &candidate_name,
                EntityKind::Person,
                sphere,
                std::slice::from_ref(&addr),
                "",
                &src_ref,
            ) && let Some(ref org) = org_name
            {
                b.assert_edge(
                    &person_name,
                    Predicate::WorksAt,
                    Some(org),
                    "",
                    "primary-org",
                    &src_ref,
                    "",
                );
            }
        }
    }

    // 4. Calendar attendees, email domains & recurring workflows/rituals
    if let Some(cal) = &sections.calendar {
        let mut title_counts: HashMap<String, usize> = HashMap::new();
        for ev in cal.events.iter().take(250) {
            let fk = fold_key(&ev.title);
            if !fk.is_empty() {
                let c = title_counts.entry(fk).or_insert(0);
                *c = c.saturating_add(1);
            }
        }
        for (idx, ev) in cal.events.iter().take(250).enumerate() {
            let src_ref = format!("src:cal-{:03}", idx.saturating_add(1));
            if ev.attendees.is_empty() {
                continue;
            }
            let is_ritual =
                ev.recurring || title_counts.get(&fold_key(&ev.title)).copied().unwrap_or(0) >= 2;
            let ritual_name = if is_ritual && !ev.title.trim().is_empty() {
                let r = b.master_entity(
                    &ev.title,
                    EntityKind::Workflow,
                    KnowledgeSphere::PrimaryCompany,
                    &[],
                    &format!("Recurring calendar ritual ({})", ev.calendar),
                    &src_ref,
                );
                if let (Some(pc), Some(rn)) = (&primary_company, &r) {
                    b.assert_edge(
                        pc,
                        Predicate::Owns,
                        Some(rn),
                        "",
                        &format!("ritual-{}", slugify(rn)),
                        &src_ref,
                        "",
                    );
                }
                r
            } else {
                None
            };

            let mut ev_people = Vec::new();
            for raw_att in ev.attendees.iter().take(8) {
                let (name, email) = parse_participant(raw_att);
                if email.as_deref().is_some_and(|e| own_emails.contains(e)) {
                    continue;
                }
                let work_dom = email
                    .as_deref()
                    .and_then(email_domain)
                    .filter(|d| is_work_domain(d));
                let is_internal = work_dom
                    .as_ref()
                    .is_some_and(|d| primary_domains.contains(d));
                let display = if !name.is_empty() {
                    name
                } else if let Some(ref e) = email {
                    display_name_from_email(e)
                } else {
                    continue;
                };
                let aliases: Vec<String> = email.into_iter().collect();
                let sphere = if is_internal {
                    KnowledgeSphere::PrimaryCompany
                } else if work_dom.is_some() {
                    KnowledgeSphere::External
                } else {
                    KnowledgeSphere::General
                };
                if let Some(person_name) =
                    b.master_entity(&display, EntityKind::Person, sphere, &aliases, "", &src_ref)
                {
                    if let Some(dom) = work_dom {
                        let org_label = company_name_from_domain(&dom);
                        let org_sphere = if is_internal {
                            KnowledgeSphere::PrimaryCompany
                        } else {
                            KnowledgeSphere::External
                        };
                        if let Some(org_name) = b.master_entity(
                            &org_label,
                            EntityKind::Company,
                            org_sphere,
                            &[dom],
                            "",
                            &src_ref,
                        ) {
                            b.assert_edge(
                                &person_name,
                                Predicate::WorksAt,
                                Some(&org_name),
                                "",
                                "primary-org",
                                &src_ref,
                                "",
                            );
                            if !is_internal
                                && let Some(ref pc) = primary_company
                                && fold_key(pc) != fold_key(&org_name)
                            {
                                b.assert_edge(
                                    pc,
                                    Predicate::PartnerOf,
                                    Some(&org_name),
                                    "",
                                    &format!("partner-{}", slugify(&org_name)),
                                    &src_ref,
                                    &ev.title,
                                );
                            }
                        }
                    }
                    if let Some(ref rn) = ritual_name {
                        b.assert_edge(
                            &person_name,
                            Predicate::MemberOf,
                            Some(rn),
                            "",
                            &format!("ritual-{}", slugify(rn)),
                            &src_ref,
                            "",
                        );
                    }
                    ev_people.push(person_name);
                }
            }
            // Small meeting co-attendance -> direct collaborator relationship.
            if ev_people.len() <= 4 {
                for (i, left) in ev_people.iter().enumerate() {
                    for right in ev_people.iter().skip(i.saturating_add(1)) {
                        b.assert_edge(
                            left,
                            Predicate::PartnerOf,
                            Some(right),
                            "",
                            &format!("collab-{}", slugify(right)),
                            &src_ref,
                            &ev.title,
                        );
                    }
                }
            }
        }
    }

    // 5. Messages & WhatsApp (unifies phone/chat handles onto mastered people + group teams)
    if let Some(msgs) = &sections.messages {
        for (idx, t) in msgs.iter().take(120).enumerate() {
            if matches!(
                t.service.as_str(),
                "Notification" | "Wispr Flow" | "Superwhisper"
            ) {
                continue;
            }
            let src_ref = format!("src:msg-{:03}", idx.saturating_add(1));
            if t.is_group {
                if let Some(group_name) = b.master_entity(
                    &t.contact_name,
                    EntityKind::Team,
                    KnowledgeSphere::General,
                    &[],
                    &format!("{} group thread", t.service),
                    &src_ref,
                ) {
                    for snip in t.recent_snippets.iter().take(15) {
                        let body = snip
                            .find("] ")
                            .and_then(|pos| snip.get(pos.saturating_add(2)..))
                            .unwrap_or(snip.as_str());
                        if let Some((speaker, _)) = body.split_once(": ") {
                            let sp = speaker.trim();
                            if !sp.is_empty()
                                && !sp.eq_ignore_ascii_case("me")
                                && let Some(&idx) = b.key_to_idx.get(&fold_key(sp))
                                && let Some(ent) = b.entities.get(idx)
                                && ent.kind == EntityKind::Person
                            {
                                let sp_canon = ent.canonical_name.clone();
                                b.assert_edge(
                                    &sp_canon,
                                    Predicate::MemberOf,
                                    Some(&group_name),
                                    "",
                                    &format!("group-{}", slugify(&group_name)),
                                    &src_ref,
                                    "",
                                );
                            }
                        }
                    }
                }
            } else {
                let mut aliases = Vec::new();
                if let Some(digits) = normalize_phone_digits(&t.handle) {
                    aliases.push(digits);
                } else if t.handle.contains('@') {
                    aliases.push(t.handle.trim().to_ascii_lowercase());
                }
                let display = if !t.contact_name.trim().is_empty() {
                    t.contact_name.as_str()
                } else if !t.handle.trim().is_empty() {
                    t.handle.as_str()
                } else {
                    continue;
                };
                let _ = b.master_entity(
                    display,
                    EntityKind::Person,
                    KnowledgeSphere::General,
                    &aliases,
                    "",
                    &src_ref,
                );
            }
        }
    }

    // 6. Local Git Repos & Strategy Docs (`files`)
    let mut doc_entities: Vec<(usize, String, String)> = Vec::new();
    if let Some(files) = &sections.files {
        for (idx, f) in files.iter().take(120).enumerate() {
            let src_ref = format!("src:file-{:03}", idx.saturating_add(1));
            if f.kind == "git-repo" {
                let mut aliases = Vec::new();
                if let Some(slug) = f.remote_url.rsplit('/').next() {
                    let clean_slug = slug.trim_end_matches(".git").trim();
                    if !clean_slug.is_empty() {
                        aliases.push(clean_slug.to_owned());
                    }
                }
                if let Some(proj_name) = b.master_entity(
                    &f.name,
                    EntityKind::Project,
                    KnowledgeSphere::PrimaryCompany,
                    &aliases,
                    &f.readme_excerpt,
                    &src_ref,
                ) {
                    if let Some(ref pc) = primary_company {
                        b.assert_edge(
                            pc,
                            Predicate::Owns,
                            Some(&proj_name),
                            "",
                            &format!("project-{}", slugify(&proj_name)),
                            &src_ref,
                            "",
                        );
                    }
                    for tech in f.stack.iter().take(6) {
                        if let Some(tool_name) = b.master_entity(
                            tech,
                            EntityKind::System,
                            KnowledgeSphere::PrimaryCompany,
                            &[],
                            "",
                            &src_ref,
                        ) {
                            b.assert_edge(
                                &proj_name,
                                Predicate::UsesTool,
                                Some(&tool_name),
                                "",
                                &format!("stack-{}", slugify(&tool_name)),
                                &src_ref,
                                "",
                            );
                        }
                    }
                }
            } else if f.kind == "document" && doc_entities.len() < 30 {
                let combined = format!("{} {} {}", f.name, f.detail, f.readme_excerpt);
                if let Some(doc_name) = b.master_entity(
                    &f.name,
                    EntityKind::Document,
                    KnowledgeSphere::PrimaryCompany,
                    &[],
                    &f.readme_excerpt,
                    &src_ref,
                ) {
                    doc_entities.push((idx, doc_name, combined));
                }
            }
        }
    }

    // 7. SaaS Toolstack from Browsing & Apps
    if let Some(ref pc) = primary_company {
        if let Some(browsing) = &sections.browsing {
            for dom in browsing.top_domains.iter().take(80) {
                let low = dom.domain.to_ascii_lowercase();
                for &(needle, label) in KNOWN_SAAS_TOOLS {
                    if low == needle || low.ends_with(&format!(".{needle}")) {
                        if let Some(tool) = b.master_entity(
                            label,
                            EntityKind::System,
                            KnowledgeSphere::PrimaryCompany,
                            &[needle.to_owned()],
                            "",
                            "src:browsing",
                        ) {
                            b.assert_edge(
                                pc,
                                Predicate::UsesTool,
                                Some(&tool),
                                "",
                                &format!("tool-{}", slugify(&tool)),
                                "src:browsing",
                                "",
                            );
                        }
                        break;
                    }
                }
            }
        }
        if let Some(apps) = &sections.apps {
            for app in apps.usage().take(80) {
                let low = app.name.to_ascii_lowercase();
                for &(_, label) in KNOWN_SAAS_TOOLS {
                    if low == label.to_ascii_lowercase() {
                        if let Some(tool) = b.master_entity(
                            label,
                            EntityKind::System,
                            KnowledgeSphere::PrimaryCompany,
                            &[],
                            "",
                            "src:apps",
                        ) {
                            b.assert_edge(
                                pc,
                                Predicate::UsesTool,
                                Some(&tool),
                                "",
                                &format!("tool-{}", slugify(&tool)),
                                "src:apps",
                                "",
                            );
                        }
                        break;
                    }
                }
            }
        }
    }

    if b.defer_resolution {
        return b;
    }

    // 8. Loose-Data Cross-Source Linker: scan Notes, Docs, Reminders, Mail & Messages for
    // word-boundary co-mentions of mastered entities to weave disconnected artifacts into ONE graph.
    let matchable: Vec<(String, String, EntityKind)> = b
        .entities
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                EntityKind::Person
                    | EntityKind::Company
                    | EntityKind::Project
                    | EntityKind::System
                    | EntityKind::Workflow
            )
        })
        .filter_map(|e| {
            let fk = fold_key(&e.canonical_name);
            (fk.len() >= 4 && !LOOSE_MATCH_STOPWORDS.contains(&fk.as_str()))
                .then(|| (fk, e.canonical_name.clone(), e.kind))
        })
        .collect();

    let mut loose_links_added = 0_usize;
    let mut link_loose_text = |text: &str, src_ref: &str, owner_doc: Option<&str>, label: &str| {
        if loose_links_added >= 120 {
            return;
        }
        let hay = padded_folded(text);
        if hay.is_empty() {
            return;
        }
        let low = text.to_ascii_lowercase();
        let is_blocked = low.contains("blocked by")
            || low.contains("blocking")
            || low.contains("waiting on")
            || low.contains("blocker");
        let is_depends =
            low.contains("depends on") || low.contains("integrat") || low.contains("migration");
        let is_committed = low.contains("promised")
            || low.contains("committed")
            || low.contains("will send")
            || low.contains("deliverable")
            || low.contains("sign-off");

        let mut hits: Vec<(&str, EntityKind)> = Vec::new();
        for (fk, canon, kind) in &matchable {
            if contains_phrase_boundary(&hay, fk) && !hits.iter().any(|(c, _)| *c == canon.as_str())
            {
                hits.push((canon.as_str(), *kind));
                if hits.len() >= 6 {
                    break;
                }
            }
        }
        if let Some(doc) = owner_doc {
            for (target, _) in &hits {
                if loose_links_added >= 120 {
                    break;
                }
                b.assert_edge(
                    doc,
                    Predicate::RelatesToConcept,
                    Some(target),
                    "",
                    &format!("mentions-{}", slugify(target)),
                    src_ref,
                    label,
                );
                loose_links_added = loose_links_added.saturating_add(1);
            }
        }
        if hits.len() < 2 {
            return;
        }
        for (i, &(left, lkind)) in hits.iter().enumerate() {
            for &(right, rkind) in hits.iter().skip(i.saturating_add(1)) {
                if loose_links_added >= 120 {
                    break;
                }
                let maybe_edge = match (lkind, rkind) {
                    (
                        EntityKind::Project | EntityKind::Workflow,
                        EntityKind::System | EntityKind::Company,
                    ) => {
                        let pred = if is_blocked {
                            Predicate::BlockedBy
                        } else if is_depends {
                            Predicate::DependsOn
                        } else {
                            Predicate::RelatesToConcept
                        };
                        Some((left, pred, right))
                    }
                    (
                        EntityKind::System | EntityKind::Company,
                        EntityKind::Project | EntityKind::Workflow,
                    ) => {
                        let pred = if is_blocked {
                            Predicate::BlockedBy
                        } else if is_depends {
                            Predicate::DependsOn
                        } else {
                            Predicate::RelatesToConcept
                        };
                        Some((right, pred, left))
                    }
                    (
                        EntityKind::Person,
                        EntityKind::Project | EntityKind::Workflow | EntityKind::System,
                    ) => {
                        let pred = if is_committed {
                            Predicate::CommittedTo
                        } else {
                            Predicate::RelatesToConcept
                        };
                        Some((left, pred, right))
                    }
                    (
                        EntityKind::Project | EntityKind::Workflow | EntityKind::System,
                        EntityKind::Person,
                    ) => {
                        if is_blocked {
                            Some((left, Predicate::BlockedBy, right))
                        } else if is_committed {
                            Some((right, Predicate::CommittedTo, left))
                        } else {
                            Some((right, Predicate::RelatesToConcept, left))
                        }
                    }
                    _ => None,
                };
                if let Some((s, pred, o)) = maybe_edge {
                    b.assert_edge(
                        s,
                        pred,
                        Some(o),
                        "",
                        &format!("loose-{}-{}", pred.as_str(), slugify(o)),
                        src_ref,
                        label,
                    );
                    loose_links_added = loose_links_added.saturating_add(1);
                }
            }
        }
    };

    for (idx, doc_name, combined) in &doc_entities {
        let src_ref = format!("src:file-{:03}", idx.saturating_add(1));
        link_loose_text(combined, &src_ref, Some(doc_name), doc_name);
    }
    if let Some(notes) = &sections.notes {
        for (idx, n) in notes.iter().take(100).enumerate() {
            if n.origin.is_none() || !n.profile_excerpt(now_ms) {
                continue;
            }
            let src_ref = format!("src:note-{:03}", idx.saturating_add(1));
            let text = format!("{} {}", n.title, n.excerpt);
            link_loose_text(&text, &src_ref, None, &n.title);
        }
    }
    if let Some(rems) = &sections.reminders {
        for (idx, r) in rems.iter().filter(|r| !r.completed).take(60).enumerate() {
            let src_ref = format!("src:rem-{:03}", idx.saturating_add(1));
            let text = format!("{} {}", r.title, r.notes_excerpt);
            link_loose_text(&text, &src_ref, None, &r.title);
        }
    }
    if let Some(mail) = &sections.mail {
        for (idx, m) in mail.iter().take(120).enumerate() {
            let src_ref = format!("src:mail-{:03}", idx.saturating_add(1));
            let body_or_snip = if m.body.trim().is_empty() {
                m.snippet.as_str()
            } else {
                m.body.as_str()
            };
            let text = format!("{} {} {}", m.sender, m.subject, body_or_snip);
            link_loose_text(&text, &src_ref, None, &m.subject);
        }
    }
    if let Some(msgs) = &sections.messages {
        for (idx, m) in msgs.iter().take(60).enumerate() {
            if matches!(
                m.service.as_str(),
                "Notification" | "Wispr Flow" | "Superwhisper"
            ) {
                continue;
            }
            let src_ref = format!("src:msg-{:03}", idx.saturating_add(1));
            let text = format!("{} {}", m.contact_name, m.recent_snippets.join(" "));
            link_loose_text(&text, &src_ref, None, &m.contact_name);
        }
    }

    b
}
