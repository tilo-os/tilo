//! Deterministic truthfulness, provenance, direction ("whose move is it"), closure detection,
//! source-conflict surfacing, hard-vs-soft deadline classification, and banned-imperative audit
//! for the 5-stage device-context distillation pipeline.

mod replies;
#[cfg(test)]
mod reply_tests;
mod review;
pub(super) mod synthesis;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use tilo_actions::remote::person_device_context::{
    CompanyBlueprintRecord, DeviceContextSections, DistilledRelationItem, MailThreadItem,
    SourceConflictRecord, Stage2SortSummaryRecord, ThreadDirectionRecord, truncate_utf8,
};
use tilo_person_services::person_device_context::open_loops::scan_src_tokens;

use super::{DistillOutput, clean_single_line, mcp_sweep, normalize_mail_subject_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MailDirection {
    Inbound,
    Outbound,
    Draft,
}

impl MailDirection {
    #[must_use]
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Inbound => "inbound",
            Self::Outbound => "outbound",
            Self::Draft => "draft",
        }
    }
}

#[derive(Clone, Debug)]
struct RawSourceMeta {
    hard_deadline_source: bool,
}

#[derive(Clone, Debug)]
struct ChronoEvent {
    date_iso: String,
    ref_id: String,
    tokens: HashSet<String>,
    lower: String,
    is_calendar: bool,
    is_wallet: bool,
    is_completed_reminder: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct DeterministicAudit {
    valid_refs: HashMap<String, RawSourceMeta>,
    outgoing: HashMap<String, String>,
    pub thread_directions: Vec<ThreadDirectionRecord>,
    pub closed_refs: HashSet<String>,
    pub closed_topics: Vec<(HashSet<String>, String, String)>,
    pub conflicts: Vec<SourceConflictRecord>,
}

/// Extract normalized own email addresses from Profile & Me-card Contacts.
#[must_use]
pub(super) fn own_email_set(sections: &DeviceContextSections) -> HashSet<String> {
    let mut set = HashSet::new();
    if let Some(p) = &sections.profile {
        for e in &p.emails {
            let clean = e.trim().to_ascii_lowercase();
            if clean.contains('@') {
                set.insert(clean);
            }
        }
        let ge = p.git_email.trim().to_ascii_lowercase();
        if ge.contains('@') {
            set.insert(ge);
        }
    }
    if let Some(contacts) = &sections.contacts {
        for c in contacts.iter().filter(|c| c.is_me) {
            for e in &c.emails {
                let clean = e.trim().to_ascii_lowercase();
                if clean.contains('@') {
                    set.insert(clean);
                }
            }
        }
    }
    set
}

/// Deterministically classify raw mail direction using explicit wire `direction`, multilingual
/// mailbox labels, `"To:"` prefix, and sender address matching the principal's own emails
/// (which catches outbound messages stored in Archive / All Mail!).
#[must_use]
pub(super) fn classify_mail_direction(
    m: &MailThreadItem,
    own_emails: &HashSet<String>,
) -> MailDirection {
    match m.direction.trim().to_ascii_lowercase().as_str() {
        "outbound" | "sent" => return MailDirection::Outbound,
        "draft" => return MailDirection::Draft,
        "inbound" => return MailDirection::Inbound,
        _ => {}
    }
    let mb = m.mailbox.to_ascii_lowercase();
    if mb.contains("draft")
        || mb.contains("entwurf")
        || mb.contains("entwürf")
        || mb.contains("brouillon")
        || m.sender.starts_with("Draft")
    {
        return MailDirection::Draft;
    }
    if mb.contains("sent")
        || mb.contains("gesendet")
        || mb.contains("envoy")
        || mb.contains("enviado")
        || mb.contains("inviat")
        || mb.contains("verzonden")
        || m.sender.starts_with("To:")
    {
        return MailDirection::Outbound;
    }
    let addr = m.sender_address.trim().to_ascii_lowercase();
    if !addr.is_empty() && own_emails.contains(&addr) {
        return MailDirection::Outbound;
    }
    MailDirection::Inbound
}

pub(super) fn topic_tokens(raw: &str) -> HashSet<String> {
    const STOP: &[&str] = &[
        "the",
        "and",
        "for",
        "with",
        "from",
        "that",
        "this",
        "your",
        "have",
        "been",
        "will",
        "about",
        "please",
        "thanks",
        "thank",
        "hello",
        "dear",
        "team",
        "update",
        "action",
        "required",
        "notice",
        "notification",
        "alert",
        "email",
        "mail",
        "message",
        "reply",
        "follow",
        "today",
        "tomorrow",
        "week",
        "month",
        "year",
        "into",
        "over",
        "under",
        "still",
        "open",
        "pending",
        "sent",
        "inbox",
        "draft",
        "replied",
        "subject",
        "regarding",
        "fwd",
    ];
    raw.split(|c: char| !c.is_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|t| {
            t.len() >= 4 && !STOP.contains(&t.as_str()) && !t.chars().all(|c| c.is_ascii_digit())
        })
        .collect()
}

fn domain_token(addr: &str) -> Option<String> {
    const GENERIC: &[&str] = &[
        "gmail",
        "googlemail",
        "icloud",
        "outlook",
        "hotmail",
        "yahoo",
        "proton",
        "protonmail",
        "docusign",
        "hellosign",
        "dropboxsign",
        "pandadoc",
        "adobe",
        "stripe",
        "mail",
        "noreply",
    ];
    let (_, dom) = addr.split_once('@')?;
    let host = dom.trim().to_ascii_lowercase();
    let base = host.split('.').next()?.to_owned();
    (base.len() >= 4 && !GENERIC.contains(&base.as_str())).then_some(base)
}

pub(super) fn shares_entity_topic(a: &HashSet<String>, b: &HashSet<String>) -> bool {
    let shared = a.intersection(b).count();
    let min_n = a.len().min(b.len());
    shared >= 2 || (shared >= 1 && min_n <= 2)
}

/// Don't mistake a question, a pending action or a promise for its outcome.
/// Check the surrounding sentence as well, since a quote can omit a negation.
pub(super) fn completion_passage(text: &str, quote: &str) -> bool {
    let Some((prefix, suffix)) = text.split_once(quote) else {
        return false;
    };
    let boundary = ['.', '!', '?', '。', '！', '？', '\n', '—', '|'];
    let before = prefix.rsplit(boundary).next().unwrap_or_default();
    let after = if quote.ends_with(boundary) {
        ""
    } else {
        suffix.split_inclusive(boundary).next().unwrap_or_default()
    };
    let sentence = format!("{before}{quote}{after}")
        .replace('’', "'")
        .to_lowercase();
    if review::outstanding(&sentence)
        || sentence.contains(['?', '？'])
        || sentence.contains("n't ")
        || sentence.contains("'ll ")
    {
        return false;
    }
    !sentence.split(|c: char| !c.is_alphabetic()).any(|word| {
        matches!(
            word,
            "pending"
                | "unknown"
                | "unconfirmed"
                | "uncertain"
                | "undecided"
                | "unsure"
                | "unbekannt"
                | "unklar"
                | "awaiting"
                | "not"
                | "never"
                | "until"
                | "will"
                | "would"
                | "should"
                | "might"
                | "could"
                | "if"
                | "tomorrow"
                | "noch"
                | "nicht"
                | "morgen"
                | "würde"
                | "falls"
        )
    })
}

fn is_signing_open_text(low: &str) -> bool {
    (low.contains("sign")
        || low.contains("docusign")
        || low.contains("hellosign")
        || low.contains("signature"))
        && (low.contains("please sign")
            || low.contains("review and sign")
            || low.contains("signature requested")
            || low.contains("action required")
            || low.contains("sent you a document")
            || low.contains("awaiting signature")
            || low.contains("agreement")
            || low.contains("contract")
            || low.contains("safe")
            || low.contains("nda"))
}

fn is_signing_closed_text(low: &str) -> bool {
    low.contains("all parties have signed")
        || low.contains("fully signed")
        || low.contains("countersigned")
        || low.contains("has been signed")
        || low.contains("signed and completed")
        || low.contains("completed:")
        || low.contains("document completed")
        || low.contains("envelope completed")
        || low.contains("agreement executed")
        || low.contains("fully executed")
        || low.contains("just signed")
        || low.contains("sent the signed")
        || low.contains("attached the signed")
        || low.contains("signed copy attached")
        || low.contains("voided")
        || low.contains("declined to sign")
        || low.contains("signature declined")
        || (low.contains("completed")
            && (low.contains("docusign") || low.contains("hellosign") || low.contains("sign")))
}

fn is_security_open_text(low: &str) -> bool {
    low.contains("security alert")
        || low.contains("security advisory")
        || low.contains("vulnerability")
        || low.contains("cve-")
        || low.contains("dependabot")
        || low.contains("security report")
        || low.contains("security incident")
        || low.contains("compromised")
}

fn is_security_closed_text(low: &str) -> bool {
    low.contains("no longer affected")
        || low.contains("no longer vulnerable")
        || low.contains("not affected")
        || low.contains("remediated")
        || low.contains("patched")
        || low.contains("mitigated")
        || low.contains("upgraded to")
        || low.contains("fixed the vulnerability")
        || low.contains("dismissed alert")
        || low.contains("alert dismissed")
        || low.contains("advisory closed")
        || low.contains("false positive")
        || low.contains("resolved")
        || low.contains("fixed in")
        || low.contains("issue closed")
}

fn is_billing_open_text(low: &str) -> bool {
    low.contains("past due")
        || low.contains("payment failed")
        || low.contains("invoice overdue")
        || (low.contains("invoice") && (low.contains("due") || low.contains("unpaid")))
}

fn is_billing_closed_text(low: &str) -> bool {
    low.contains("receipt for your payment")
        || low.contains("payment received")
        || low.contains("thank you for your payment")
        || low.contains("payment succeeded")
        || low.contains("invoice paid")
        || low.contains("paid in full")
        || low.contains("paid now")
        || low.contains("wire sent")
        || low.contains("wire transfer sent")
        || low.contains("payment sent")
        || low.contains("settled in full")
        || low.contains("balance paid")
        || low.contains("marked as paid")
}

fn is_cancel_or_reschedule_text(low: &str) -> bool {
    low.contains("cancelled")
        || low.contains("canceled")
        || low.contains("cancelling")
        || low.contains("canceling")
        || low.contains("rescheduled")
        || low.contains("need to reschedule")
        || low.contains("postponed")
        || low.contains("pushing back")
        || low.contains("moving our call")
        || low.contains("won't make it")
        || low.contains("can't make it")
        || low.contains("moved to")
        || low.contains("pushing our")
}

/// Extract normalized currency amounts like `$3m`, `$5.5m`, `€2m` from fundraising/round text.
fn extract_round_amounts(text: &str) -> Vec<String> {
    let low = text.to_ascii_lowercase();
    let is_round = low.contains("round")
        || low.contains("raise")
        || low.contains("raising")
        || low.contains("seed")
        || low.contains("series")
        || low.contains("valuation")
        || low.contains("funding");
    if !is_round {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0_usize;
    while let Some(&cur) = bytes.get(i) {
        let is_currency = cur == b'$'
            || (cur == 0xE2
                && bytes.get(i.saturating_add(1)) == Some(&0x82)
                && bytes.get(i.saturating_add(2)) == Some(&0xAC));
        if is_currency {
            let sym = if cur == b'$' { "$" } else { "€" };
            let mut j = if cur == b'$' {
                i.saturating_add(1)
            } else {
                i.saturating_add(3)
            };
            while bytes.get(j) == Some(&b' ') {
                j = j.saturating_add(1);
            }
            let num_start = j;
            while let Some(&b) = bytes.get(j)
                && (b.is_ascii_digit() || b == b'.')
            {
                j = j.saturating_add(1);
            }
            if j > num_start {
                let num = text.get(num_start..j).unwrap_or("");
                let rest = text
                    .get(j..)
                    .unwrap_or("")
                    .trim_start()
                    .to_ascii_lowercase();
                let unit = if rest.starts_with("million")
                    || rest.starts_with('m') && !rest.starts_with("mo")
                {
                    Some("M")
                } else if rest.starts_with("billion") || rest.starts_with('b') {
                    Some("B")
                } else if rest.starts_with('k') {
                    Some("K")
                } else {
                    None
                };
                if let Some(u) = unit {
                    let norm = format!("{sym}{num}{u}");
                    if !out.contains(&norm) {
                        out.push(norm);
                    }
                }
            }
            i = j;
        } else {
            i = i.saturating_add(1);
        }
    }
    out
}

/// Extract ISO `YYYY-MM-DD` dates from text.
fn extract_iso_dates(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    if bytes.len() < 10 {
        return out;
    }
    let mut i = 0_usize;
    while i.saturating_add(10) <= bytes.len() {
        let end = i.saturating_add(10);
        if let Some(&[y0, y1, y2, y3, b'-', m0, m1, b'-', d0, d1]) = bytes.get(i..end)
            && [y0, y1, y2, y3, m0, m1, d0, d1]
                .iter()
                .all(u8::is_ascii_digit)
            && let Some(date) = text.get(i..end)
        {
            if !out.iter().any(|d| d == date) {
                out.push(date.to_owned());
            }
            i = end;
            continue;
        }
        i = i.saturating_add(1);
    }
    out
}

// An offset-free wall time (including a date on its own) cannot establish
// that one message was sent after another.
fn instant(raw: &str) -> Option<jiff::Timestamp> {
    if raw.is_empty() {
        return None;
    }
    tilo_failure::ignored!(
        "an absent or invalid timestamp cannot put a message in chronological order",
        raw.trim().parse::<jiff::Timestamp>().ok()
    )
}

#[derive(Default)]
struct MailThreadAcc {
    subject: String,
    counterparty: String,
    last_in_iso: String,
    last_in_ref: String,
    last_out_iso: String,
    last_out_ref: String,
    inbound_replied: bool,
    undated_inbound: bool,
    refs: Vec<String>,
    tokens: HashSet<String>,
}

struct MsgOutbound {
    counterparty_tokens: HashSet<String>,
    topic_tokens: HashSet<String>,
    date_iso: String,
    at: jiff::Timestamp,
    ref_id: String,
}

impl DeterministicAudit {
    #[must_use]
    #[allow(
        clippy::too_many_lines,
        reason = "builds raw source index, deterministic thread directions, chronological closures, and raw conflicts"
    )]
    pub(super) fn analyze(sections: &DeviceContextSections) -> Self {
        let mut audit = Self::default();
        let own_emails = own_email_set(sections);
        let mut events: Vec<ChronoEvent> = Vec::new();
        let mut msg_outbounds: Vec<MsgOutbound> = Vec::new();

        // 0. Register Profile, Contacts, Browsing & Apps raw section pointers
        if sections.profile.is_some() {
            audit.valid_refs.insert(
                "src:profile".to_owned(),
                RawSourceMeta {
                    hard_deadline_source: false,
                },
            );
        }
        if let Some(contacts) = &sections.contacts {
            for idx in 0..contacts.len().min(250) {
                audit.valid_refs.insert(
                    format!("src:contact-{:03}", idx.saturating_add(1)),
                    RawSourceMeta {
                        hard_deadline_source: false,
                    },
                );
            }
        }
        if sections.browsing.is_some() {
            audit.valid_refs.insert(
                "src:browsing".to_owned(),
                RawSourceMeta {
                    hard_deadline_source: false,
                },
            );
        }
        if sections
            .apps
            .as_ref()
            .is_some_and(|apps| apps.usage().next().is_some())
        {
            audit.valid_refs.insert(
                "src:apps".to_owned(),
                RawSourceMeta {
                    hard_deadline_source: false,
                },
            );
        }

        // 1. Index Calendar events (hard external deadline source)
        if let Some(cal) = &sections.calendar {
            for (idx, ev) in cal.events.iter().take(300).enumerate() {
                let ref_id = format!("src:cal-{:03}", idx.saturating_add(1));
                audit.valid_refs.insert(
                    ref_id.clone(),
                    RawSourceMeta {
                        hard_deadline_source: true,
                    },
                );
                let combined = format!(
                    "{} {} {}",
                    ev.title,
                    ev.attendees.join(" "),
                    ev.notes_excerpt
                );
                events.push(ChronoEvent {
                    date_iso: ev.start_iso.clone(),
                    ref_id,
                    tokens: topic_tokens(&combined),
                    lower: combined.to_ascii_lowercase(),
                    is_calendar: true,
                    is_wallet: false,
                    is_completed_reminder: false,
                });
            }
        }

        // 2. Index Reminders
        if let Some(rems) = &sections.reminders {
            for (idx, r) in rems.iter().take(200).enumerate() {
                let ref_id = format!("src:rem-{:03}", idx.saturating_add(1));
                audit.valid_refs.insert(
                    ref_id.clone(),
                    RawSourceMeta {
                        hard_deadline_source: !r.due_iso.trim().is_empty(),
                    },
                );
                let combined = format!("{} {}", r.title, r.notes_excerpt);
                events.push(ChronoEvent {
                    date_iso: r.due_iso.clone(),
                    ref_id,
                    tokens: topic_tokens(&combined),
                    lower: combined.to_ascii_lowercase(),
                    is_calendar: false,
                    is_wallet: false,
                    is_completed_reminder: r.completed,
                });
            }
        }

        // 3. Index Notes
        for (idx, n) in sections.note_slots() {
            let ref_id = format!("src:note-{:03}", idx.saturating_add(1));
            audit.valid_refs.insert(
                ref_id.clone(),
                RawSourceMeta {
                    hard_deadline_source: false,
                },
            );
            let combined = format!("{} {}", n.title, n.excerpt);
            events.push(ChronoEvent {
                date_iso: n.modified_iso.clone(),
                ref_id,
                tokens: topic_tokens(&combined),
                lower: combined.to_ascii_lowercase(),
                is_calendar: false,
                is_wallet: false,
                is_completed_reminder: false,
            });
        }

        // 4. Index Files & Documents
        if let Some(files) = &sections.files {
            for (idx, f) in files.iter().take(150).enumerate() {
                let ref_id = format!("src:file-{:03}", idx.saturating_add(1));
                audit.valid_refs.insert(
                    ref_id.clone(),
                    RawSourceMeta {
                        hard_deadline_source: f.kind == "document",
                    },
                );
                let combined = format!("{} {} {}", f.name, f.detail, f.readme_excerpt);
                events.push(ChronoEvent {
                    date_iso: f.modified_iso.clone(),
                    ref_id,
                    tokens: topic_tokens(&combined),
                    lower: combined.to_ascii_lowercase(),
                    is_calendar: false,
                    is_wallet: false,
                    is_completed_reminder: false,
                });
            }
        }

        // 5. Index Wallet signals
        if let Some(p) = &sections.profile {
            for (idx, sig) in p.wallet_signals.iter().take(48).enumerate() {
                let ref_id = format!("src:wallet-{:03}", idx.saturating_add(1));
                let dt = extract_iso_dates(sig)
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                audit.valid_refs.insert(
                    ref_id.clone(),
                    RawSourceMeta {
                        hard_deadline_source: false,
                    },
                );
                events.push(ChronoEvent {
                    date_iso: dt,
                    ref_id,
                    tokens: topic_tokens(sig),
                    lower: sig.to_ascii_lowercase(),
                    is_calendar: false,
                    is_wallet: true,
                    is_completed_reminder: false,
                });
            }
        }

        // 6. Index AI Chats
        if let Some(chats) = &sections.ai_chats {
            for (idx, _c) in chats.iter().enumerate() {
                let ref_id = format!("src:ai-{:03}", idx.saturating_add(1));
                audit.valid_refs.insert(
                    ref_id,
                    RawSourceMeta {
                        hard_deadline_source: false,
                    },
                );
            }
        }

        // 7. Index Mail & compute deterministic Mail thread direction ("whose move is it")
        let mut mail_groups: BTreeMap<String, MailThreadAcc> = BTreeMap::new();
        if let Some(mail) = &sections.mail {
            for (idx, m) in mail.iter().take(400).enumerate() {
                let ref_id = format!("src:mail-{:03}", idx.saturating_add(1));
                let dir = classify_mail_direction(m, &own_emails);
                let text = format!("{} {} {}", m.subject, m.snippet, m.body);
                let low = text.to_ascii_lowercase();
                let is_legal_or_tax = low.contains("tax")
                    || low.contains("vat")
                    || low.contains("filing deadline")
                    || low.contains("court")
                    || low.contains("notary")
                    || low.contains("due date");
                audit.valid_refs.insert(
                    ref_id.clone(),
                    RawSourceMeta {
                        hard_deadline_source: is_legal_or_tax,
                    },
                );
                let mut toks = topic_tokens(&format!("{} {} {}", m.sender, m.subject, m.snippet));
                if let Some(dom) = domain_token(&m.sender_address) {
                    toks.insert(dom);
                }
                events.push(ChronoEvent {
                    date_iso: m.date_iso.clone(),
                    ref_id: ref_id.clone(),
                    tokens: toks.clone(),
                    lower: low,
                    is_calendar: false,
                    is_wallet: false,
                    is_completed_reminder: false,
                });

                let key = normalize_mail_subject_key(&m.subject);
                if key.is_empty() {
                    continue;
                }
                let acc = mail_groups.entry(key).or_default();
                if acc.subject.is_empty() {
                    acc.subject = clean_single_line(&m.subject, 120);
                }
                let raw_who = if m.sender.is_empty() {
                    m.sender_address.as_str()
                } else {
                    m.sender.trim_start_matches("To:").trim()
                };
                if !raw_who.is_empty() && acc.counterparty.is_empty() {
                    acc.counterparty = clean_single_line(raw_who, 80);
                }
                acc.refs.push(ref_id.clone());
                acc.tokens.extend(toks);
                let at = instant(&m.date_iso);
                match dir {
                    MailDirection::Outbound => {
                        let body = if m.body.trim().is_empty() {
                            &m.snippet
                        } else {
                            &m.body
                        };
                        audit
                            .outgoing
                            .insert(ref_id.clone(), clean_single_line(body, body.len()));
                        if acc.last_out_ref.is_empty() || at > instant(&acc.last_out_iso) {
                            acc.last_out_iso.clone_from(&m.date_iso);
                            acc.last_out_ref = ref_id;
                        }
                    }
                    MailDirection::Inbound => {
                        acc.undated_inbound |= at.is_none();
                        let replied = m.mailbox.to_ascii_lowercase().contains("replied");
                        let previous = instant(&acc.last_in_iso);
                        if acc.last_in_ref.is_empty() || at > previous {
                            acc.last_in_iso.clone_from(&m.date_iso);
                            acc.last_in_ref = ref_id;
                            acc.inbound_replied = replied;
                            if !raw_who.is_empty()
                                && !own_emails
                                    .contains(&m.sender_address.trim().to_ascii_lowercase())
                            {
                                acc.counterparty = clean_single_line(raw_who, 80);
                            }
                        } else if at == previous {
                            // A flag on one of two simultaneous messages covers only that one.
                            acc.inbound_replied &= replied;
                        }
                    }
                    MailDirection::Draft => {}
                }
            }
        }

        // 8. Index Messages/WhatsApp & compute deterministic Message direction
        if let Some(msgs) = &sections.messages {
            for (idx, t) in msgs.iter().take(150).enumerate() {
                let ref_id = format!("src:msg-{:03}", idx.saturating_add(1));
                audit.valid_refs.insert(
                    ref_id.clone(),
                    RawSourceMeta {
                        hard_deadline_source: false,
                    },
                );
                let who = if t.contact_name.is_empty() {
                    t.handle.as_str()
                } else {
                    t.contact_name.as_str()
                };
                let joined = t.recent_snippets.join(" || ");
                let combined = format!("{who} {joined}");
                // Only an individually dated message can establish that an
                // earlier request was answered. Mixed snippets remain context.
                let dated = (t.recent_snippets.len() == 1).then_some(t.last_message_iso.as_str());
                events.push(ChronoEvent {
                    date_iso: dated.unwrap_or_default().to_owned(),
                    ref_id: ref_id.clone(),
                    tokens: topic_tokens(&combined),
                    lower: combined.to_ascii_lowercase(),
                    is_calendar: false,
                    is_wallet: false,
                    is_completed_reminder: false,
                });

                if matches!(
                    t.service.as_str(),
                    "Notification" | "Wispr Flow" | "Superwhisper"
                ) {
                    continue;
                }
                let Some(newest) = t.recent_snippets.first() else {
                    continue;
                };
                let me_last = newest.trim_start().starts_with("Me:")
                    || newest.contains("] Me:")
                    || newest.contains(" Me: ");
                if me_last {
                    audit
                        .outgoing
                        .insert(ref_id.clone(), clean_single_line(newest, newest.len()));
                    if let Some(at) = dated.and_then(instant) {
                        msg_outbounds.push(MsgOutbound {
                            counterparty_tokens: topic_tokens(who),
                            topic_tokens: topic_tokens(&combined),
                            date_iso: t.last_message_iso.clone(),
                            at,
                            ref_id: ref_id.clone(),
                        });
                    }
                }
                let whose_move = if me_last {
                    "counterparty-owes-reply"
                } else {
                    "principal-owes-reply"
                };
                audit.thread_directions.push(ThreadDirectionRecord {
                    thread_key: format!("msg:{}", clean_single_line(who, 64).to_ascii_lowercase()),
                    channel: t.service.clone(),
                    counterparty: clean_single_line(who, 80),
                    entity_id: String::new(),
                    subject: clean_single_line(newest, 100),
                    whose_move: whose_move.to_owned(),
                    last_inbound_iso: if me_last {
                        String::new()
                    } else {
                        t.last_message_iso.clone()
                    },
                    last_outbound_iso: if me_last {
                        t.last_message_iso.clone()
                    } else {
                        String::new()
                    },
                    last_inbound_ref: if me_last {
                        String::new()
                    } else {
                        ref_id.clone()
                    },
                    last_outbound_ref: if me_last { ref_id } else { String::new() },
                    closed: false,
                    closed_by_ref: String::new(),
                    closure_reason: String::new(),
                });
            }
        }

        // 9. Deterministic chronological closure detection across ALL raw signals
        // Keep undated observations for conflicts. A closure, even within
        // one mail thread, needs two known instants in strict order.
        events.sort_by_cached_key(|event| instant(&event.date_iso));
        let dated: Vec<_> = events
            .iter()
            .filter_map(|event| instant(&event.date_iso).map(|at| (at, event)))
            .collect();
        let threads: HashMap<_, _> = mail_groups
            .iter()
            .flat_map(|(key, acc)| acc.refs.iter().map(move |id| (id.as_str(), key.as_str())))
            .collect();
        let mut closure_by_ref: HashMap<String, (String, String)> = HashMap::new();
        for (i, &(start, earlier)) in dated.iter().enumerate() {
            let sign_open =
                is_signing_open_text(&earlier.lower) && !is_signing_closed_text(&earlier.lower);
            let sec_open =
                is_security_open_text(&earlier.lower) && !is_security_closed_text(&earlier.lower);
            let bill_open =
                is_billing_open_text(&earlier.lower) && !is_billing_closed_text(&earlier.lower);
            let cal_open = earlier.is_calendar;
            if !(sign_open || sec_open || bill_open || cal_open) {
                continue;
            }
            let thread = threads.get(earlier.ref_id.as_str()).copied();
            let mail = thread.and_then(|key| mail_groups.get(key));
            for &(end, later) in dated.iter().skip(i.saturating_add(1)) {
                if end <= start {
                    continue;
                }
                let same_thread =
                    thread.is_some() && thread == threads.get(later.ref_id.as_str()).copied();
                if !same_thread && !shares_entity_topic(&earlier.tokens, &later.tokens) {
                    continue;
                }
                let reason = if sign_open && is_signing_closed_text(&later.lower) {
                    Some("Later signed/executed confirmation")
                } else if sec_open && is_security_closed_text(&later.lower) {
                    Some("Later security resolution/remediation notice")
                } else if bill_open && (is_billing_closed_text(&later.lower) || later.is_wallet) {
                    Some("Later payment receipt or Apple Pay confirmation")
                } else if cal_open
                    && !later.is_calendar
                    && is_cancel_or_reschedule_text(&later.lower)
                {
                    Some("Later cancellation or reschedule message")
                } else if later.is_completed_reminder && !earlier.is_completed_reminder {
                    Some("Matching Reminder marked completed")
                } else {
                    None
                };
                if let Some(why) = reason {
                    audit.closed_refs.insert(earlier.ref_id.clone());
                    // The receipt answers this request, but a newer inbound
                    // message in the same thread can start a new one.
                    if mail.is_some_and(|acc| {
                        acc.undated_inbound
                            || (acc.last_in_ref != later.ref_id
                                && instant(&acc.last_in_iso).is_some_and(|at| at >= end))
                    }) {
                        continue;
                    }
                    closure_by_ref.insert(
                        earlier.ref_id.clone(),
                        (later.ref_id.clone(), why.to_owned()),
                    );
                    audit.closed_topics.push((
                        earlier.tokens.clone(),
                        later.ref_id.clone(),
                        why.to_owned(),
                    ));
                    break;
                }
            }
        }

        // For ties keep source order. A tied outbound is never evidence
        // that the inbound was answered.
        msg_outbounds.sort_by_key(|m| std::cmp::Reverse(m.at));
        for (key, acc) in mail_groups {
            let mut closed = false;
            let mut closed_by_ref = String::new();
            let mut closure_reason = String::new();
            for r in &acc.refs {
                if let Some((by, why)) = closure_by_ref.get(r) {
                    closed = true;
                    closed_by_ref.clone_from(by);
                    closure_reason.clone_from(why);
                    break;
                }
            }
            let mut last_out_iso = acc.last_out_iso;
            let mut last_out_ref = acc.last_out_ref;
            let inbound = instant(&acc.last_in_iso);
            let outbound = instant(&last_out_iso);
            if !closed
                && !acc.undated_inbound
                && let Some(received) = inbound
            {
                let cp_toks = topic_tokens(&acc.counterparty);
                if !cp_toks.is_empty()
                    && let Some(later_msg) = msg_outbounds.iter().find(|m| {
                        m.at > received
                            && Some(m.at) > outbound
                            && m.counterparty_tokens.intersection(&cp_toks).count() >= 1
                            && (m.topic_tokens.intersection(&acc.tokens).count() >= 1
                                || m.counterparty_tokens.intersection(&cp_toks).count() >= 2)
                    })
                {
                    last_out_iso.clone_from(&later_msg.date_iso);
                    last_out_ref.clone_from(&later_msg.ref_id);
                }
            }

            let whose_move = if closed {
                "closed"
            } else if acc.last_in_ref.is_empty() && last_out_ref.is_empty() {
                "draft-unsent"
            } else if !acc.undated_inbound
                && (instant(&last_out_iso) > inbound
                    || (acc.inbound_replied && outbound != inbound))
            {
                "counterparty-owes-reply"
            } else if !acc.last_in_ref.is_empty() {
                "principal-owes-reply"
            } else {
                "no-reply-required"
            };

            audit.thread_directions.push(ThreadDirectionRecord {
                thread_key: format!("mail:{key}"),
                channel: "Mail".to_owned(),
                counterparty: acc.counterparty,
                entity_id: String::new(),
                subject: acc.subject,
                whose_move: whose_move.to_owned(),
                last_inbound_iso: acc.last_in_iso,
                last_outbound_iso: last_out_iso,
                last_inbound_ref: acc.last_in_ref,
                last_outbound_ref: last_out_ref,
                closed,
                closed_by_ref,
                closure_reason,
            });
        }

        // 10. Deterministic Raw Source-Conflict Detection (round size / milestone date clashes)
        detect_raw_conflicts(&events, &mut audit.conflicts);

        audit
    }

    /// Report which side wrote last. A group message, receipt, or FYI
    /// can arrive last without transferring any responsibility.
    #[must_use]
    pub(super) fn format_prompt_ledger(&self) -> String {
        let mut lines = Vec::new();
        let counterparty_owes: Vec<&ThreadDirectionRecord> = self
            .thread_directions
            .iter()
            .filter(|t| !t.closed && t.whose_move == "counterparty-owes-reply")
            .take(16)
            .collect();
        let principal_owes: Vec<&ThreadDirectionRecord> = self
            .thread_directions
            .iter()
            .filter(|t| !t.closed && t.whose_move == "principal-owes-reply")
            .take(16)
            .collect();
        let closed_items: Vec<&ThreadDirectionRecord> = self
            .thread_directions
            .iter()
            .filter(|t| t.closed)
            .take(16)
            .collect();

        if !counterparty_owes.is_empty() {
            lines.push("### The person sent the last message".to_owned());
            for t in counterparty_owes {
                lines.push(format!(
                    "- [{}] {} — \"{}\" (lastOut={} [{}], lastIn={} [{}])",
                    t.channel,
                    t.counterparty,
                    t.subject,
                    t.last_outbound_iso,
                    t.last_outbound_ref,
                    t.last_inbound_iso,
                    t.last_inbound_ref
                ));
            }
        }
        if !principal_owes.is_empty() {
            lines.push("### The last message was incoming".to_owned());
            for t in principal_owes {
                lines.push(format!(
                    "- [{}] {} — \"{}\" (lastIn={} [{}])",
                    t.channel, t.counterparty, t.subject, t.last_inbound_iso, t.last_inbound_ref
                ));
            }
        }
        if !closed_items.is_empty() {
            lines.push(
                "### DETERMINISTICALLY CLOSED BY LATER SIGNAL (DO NOT LIST AS ACTIVE CTA/BLOCKER)"
                    .to_owned(),
            );
            for t in closed_items {
                lines.push(format!(
                    "- [CLOSED] {} — \"{}\" (closed by [{}]: {})",
                    t.counterparty, t.subject, t.closed_by_ref, t.closure_reason
                ));
            }
        }
        if !self.conflicts.is_empty() {
            lines.push(
                "### RAW SOURCE CONFLICTS (Surface BOTH claims with refs; NEVER silently pick one!)"
                    .to_owned(),
            );
            for c in &self.conflicts {
                lines.push(format!(
                    "- [CONFLICT] {}: \"{}\" ([{}] {}) VS \"{}\" ([{}] {})",
                    c.topic,
                    c.claim_a,
                    c.source_ref_a,
                    c.date_a,
                    c.claim_b,
                    c.source_ref_b,
                    c.date_b
                ));
            }
        }
        if lines.is_empty() {
            return String::new();
        }
        format!(
            "\n## Latest messages and completed work\n\
             Cite original [src:...] IDs. Leave [CLOSED] items alone. \
             Message direction alone establishes no obligation. Check who agreed to act. \
             If the person promised a follow-up, quote their sent promise.\n{}\n",
            lines.join("\n")
        )
    }

    pub(super) fn retain_chats(&mut self, promoted: &HashSet<String>) {
        self.valid_refs
            .retain(|id, _| !id.starts_with("src:ai-") || promoted.contains(id));
    }

    // Negative knowledge (closures and vetoes) still covers the upload.
    // Only the rendered rows may supply positive provenance or a direction.
    pub(super) fn exclude(&mut self, omitted: &HashSet<String>) {
        self.valid_refs.retain(|id, _| !omitted.contains(id));
        self.outgoing.retain(|id, _| !omitted.contains(id));
        self.thread_directions.retain(|dir| {
            [
                &dir.last_inbound_ref,
                &dir.last_outbound_ref,
                &dir.closed_by_ref,
            ]
            .into_iter()
            .all(|id| !omitted.contains(id))
        });
    }

    /// References are issued by the grant-checked reader, never by the model, the
    /// connection catalogue, an empty response or a token embedded in service text.
    pub(super) fn include_reads(&mut self, sweep: &mcp_sweep::Sweep) {
        for id in sweep.references() {
            self.valid_refs.insert(
                id.to_owned(),
                RawSourceMeta {
                    hard_deadline_source: false,
                },
            );
        }
    }

    #[must_use]
    pub(super) fn is_valid_ref(&self, raw: &str) -> bool {
        self.valid_refs.contains_key(&normalize_ref_token(raw))
    }

    /// A dependency and the person's own obligation to send an update can
    /// both be outstanding. Only a cited, actual outgoing promise can wake it.
    fn promise_sources<'a>(
        &'a self,
        item: &'a super::CallToAction,
    ) -> impl Iterator<Item = &'a str> {
        let words = item.promised.trim();
        item.source_refs
            .iter()
            .map(String::as_str)
            .filter(move |id| {
                words.chars().count() >= 8
                    && !words.ends_with('?')
                    && self
                        .outgoing
                        .get(*id)
                        .is_some_and(|sent| sent.contains(words))
                    && self.thread_directions.iter().any(|dir| {
                        dir.last_outbound_ref == *id && dir.whose_move == "counterparty-owes-reply"
                    })
            })
    }

    pub(super) fn cites_sent_promise(&self, item: &super::CallToAction) -> bool {
        self.promise_sources(item).next().is_some()
    }

    /// A model can omit the clock or propose an earlier one. A cited
    /// instruction to check at a time still constrains the worker.
    pub(super) fn exact_check(&self, item: &super::CallToAction) -> bool {
        item.source_refs
            .iter()
            .filter_map(|id| self.outgoing.get(id))
            .any(|sent| {
                let text = sent.to_lowercase().replace('’', "'");
                [
                    "i will check at ",
                    "i'll check at ",
                    "i will check back at ",
                    "i'll check back at ",
                ]
                .iter()
                .any(|start| text.contains(start))
            })
    }

    pub(super) fn promised_review(
        &self,
        item: &super::CallToAction,
        sections: &DeviceContextSections,
        zone: Option<&jiff::tz::TimeZone>,
        now_ms: i64,
    ) -> Option<i64> {
        let due = item
            .review_at
            .as_deref()?
            .trim()
            .parse::<jiff::Timestamp>()
            .ok()?;
        let mut candidates = self.promise_sources(item);
        let id = candidates.next()?;
        let sent = super::sources::passage(sections, id)?.observed_ms?;
        let original = self.outgoing.get(id)?;
        if !super::timing::quotes_sentence(original, item.promised.trim()) {
            return None;
        }
        if candidates.next().is_some() || sent > now_ms {
            return None;
        }
        super::timing::supported(
            sent,
            item.promised.trim(),
            item.review_when.as_deref(),
            due,
            zone,
        )
        .then(|| due.as_millisecond())
    }

    /// A draft may be retired only with a passage from a newer observation
    /// about that work. A calendar start or reminder due date is not a receipt.
    pub(super) fn confirms_completion(
        &self,
        sections: &DeviceContextSections,
        item: &tilo_actions::remote::person_device_context::OpenLoopItem,
        hint: &super::ResolvedLoopHint,
        now_ms: i64,
    ) -> bool {
        self.completion_sources(sections, item, hint, now_ms)
            .next()
            .is_some()
    }

    // Report the actual supporting source. A different, unrelated citation
    // in the same model answer must never grant permission to revise a reply.
    fn completion_sources(
        &self,
        sections: &DeviceContextSections,
        item: &tilo_actions::remote::person_device_context::OpenLoopItem,
        hint: &super::ResolvedLoopHint,
        now_ms: i64,
    ) -> impl Iterator<Item = String> {
        let quote = hint.quote.trim();
        let valid_quote = quote.chars().count() >= 8 && !quote.ends_with('?');
        let original = topic_tokens(&format!("{} {}", item.title, item.opened_evidence));
        scan_src_tokens(&hint.evidence)
            .into_iter()
            .filter(move |id| {
                if !valid_quote || !self.is_valid_ref(id) {
                    return false;
                }
                let Some(source) = super::sources::passage(sections, id) else {
                    return false;
                };
                source
                    .observed_ms
                    .is_some_and(|at| item.updated_at_ms < at && at <= now_ms)
                    && completion_passage(&source.text, quote)
                    && shares_entity_topic(&original, &topic_tokens(&source.text))
            })
    }

    #[must_use]
    pub(super) fn extract_valid_refs(
        &self,
        explicit: &[String],
        evidence_text: &str,
    ) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for r in explicit {
            let norm = normalize_ref_token(r);
            if self.valid_refs.contains_key(&norm) && seen.insert(norm.clone()) {
                out.push(norm);
            }
        }
        for tok in scan_src_tokens(evidence_text) {
            if self.valid_refs.contains_key(&tok) && seen.insert(tok.clone()) {
                out.push(tok);
            }
        }
        out
    }

    fn has_hard_deadline_backing(&self, refs: &[String]) -> bool {
        refs.iter().any(|r| {
            self.valid_refs
                .get(r)
                .is_some_and(|m| m.hard_deadline_source)
        })
    }

    fn matches_closed(
        &self,
        refs: &[String],
        title: &str,
        evidence: &str,
    ) -> Option<(String, String)> {
        for r in refs {
            if self.closed_refs.contains(r) {
                return Some((
                    r.clone(),
                    "Raw source ref deterministically closed".to_owned(),
                ));
            }
        }
        let toks = topic_tokens(&format!("{title} {evidence}"));
        if toks.is_empty() {
            return None;
        }
        for (closed_toks, by_ref, why) in &self.closed_topics {
            if shares_entity_topic(&toks, closed_toks) {
                return Some((by_ref.clone(), why.clone()));
            }
        }
        None
    }

    fn matching_direction(
        &self,
        refs: &[String],
        title: &str,
        evidence: &str,
    ) -> Option<&ThreadDirectionRecord> {
        for r in refs {
            if let Some(found) = self
                .thread_directions
                .iter()
                .find(|t| t.last_inbound_ref == *r || t.last_outbound_ref == *r)
            {
                return Some(found);
            }
        }
        let toks = topic_tokens(&format!("{title} {evidence}"));
        if toks.is_empty() {
            return None;
        }
        self.thread_directions.iter().find(|t| {
            let tt = topic_tokens(&format!("{} {}", t.counterparty, t.subject));
            !tt.is_empty() && shares_entity_topic(&toks, &tt)
        })
    }

    // A stale companion must not turn a Profile-dependent row into an
    // independent claim, or make it look like Profile alone verified it.
    // Other records can still use their remaining issued citations.
    fn audit_report_row(
        &self,
        refs: &mut Vec<String>,
        provenance: &mut String,
        resolve: impl FnOnce(&[String]) -> Vec<String>,
    ) -> bool {
        let explicit: Vec<_> = refs
            .iter()
            .flat_map(|entry| entry.trim().trim_matches(['[', ']']).split(','))
            .map(str::to_owned)
            .collect();
        let stale = explicit.iter().any(|id| !self.is_valid_ref(id));
        let checked = resolve(&explicit);
        // Scanning can reject a malformed selection, never authorize one.
        if refs
            .iter()
            .flat_map(|entry| scan_src_tokens(entry))
            .any(|id| {
                (id == "src:profile" && stale)
                    || (self.valid_refs.contains_key(&id) && !checked.contains(&id))
            })
        {
            return false;
        }
        *provenance = provenance_label(&checked);
        *refs = checked;
        true
    }

    // Blueprint and executive rows, including their typed edges, select
    // evidence explicitly. Only older rows without a selection use inline
    // citations. Check that whole selection before dropping stale IDs.
    fn audit_selection(
        &self,
        refs: &mut Vec<String>,
        evidence: &str,
        provenance: &mut String,
    ) -> bool {
        if refs.is_empty() {
            *refs = scan_src_tokens(evidence);
        }
        self.audit_report_row(refs, provenance, |ids| self.relation_refs(ids, evidence))
    }

    /// Audit Stage 2 Sorted Universe records immediately after Stage 2 so downstream Stages 3-5
    /// never mistake unbacked Stage 2 hypotheses for verified primary evidence.
    pub(super) fn audit_stage2_sort(&self, sort: &mut Stage2SortSummaryRecord) {
        // The classifier also cites evidence inline, including when a
        // single guessed pointer has no match in this scan.
        sort.entities.retain_mut(|ent| {
            self.audit_report_row(&mut ent.source_refs, &mut ent.provenance, |refs| {
                self.extract_valid_refs(refs, &ent.evidence)
            })
        });
        sort.sorted_people.retain_mut(|person| {
            self.audit_report_row(&mut person.source_refs, &mut person.provenance, |refs| {
                self.extract_valid_refs(refs, &person.evidence)
            })
        });
        sort.sorted_projects.retain_mut(|proj| {
            let text = format!("{} {}", proj.summary, proj.reason);
            self.audit_report_row(&mut proj.source_refs, &mut proj.provenance, |refs| {
                self.extract_valid_refs(refs, &text)
            })
        });
        sort.sorted_goals.retain_mut(|goal| {
            let text = format!("{} {}", goal.source, goal.evidence);
            self.audit_report_row(&mut goal.source_refs, &mut goal.provenance, |refs| {
                self.extract_valid_refs(refs, &text)
            })
        });
    }

    /// Audit Stage 3 Company Blueprint records & typed relations immediately after Stage 3 before
    /// handing off to Stage 4 (CEO) and Stage 5 (Chairman).
    pub(super) fn audit_stage3_company(&self, company: &mut CompanyBlueprintRecord) {
        let profile = &mut company.company_profile;
        if !self.audit_selection(
            &mut profile.source_refs,
            &profile.mission_and_product,
            &mut profile.provenance,
        ) {
            *profile = tilo_actions::remote::person_device_context::CompanyProfileRecord::default();
        }
        company.company_goals.retain_mut(|goal| {
            self.audit_selection(&mut goal.source_refs, &goal.evidence, &mut goal.provenance)
        });
        company.org_members.retain_mut(|member| {
            self.audit_selection(
                &mut member.source_refs,
                &member.evidence,
                &mut member.provenance,
            )
        });
        company.operating_workflows.retain_mut(|wf| {
            self.audit_selection(&mut wf.source_refs, &wf.evidence, &mut wf.provenance)
        });
        company.proposed_agents.retain_mut(|agent| {
            self.audit_selection(
                &mut agent.source_refs,
                &agent.evidence,
                &mut agent.provenance,
            )
        });
        company.org_gaps.retain_mut(|gap| {
            self.audit_selection(&mut gap.source_refs, &gap.evidence, &mut gap.provenance)
                && self
                    .matches_closed(&gap.source_refs, &gap.title, &gap.evidence)
                    .is_none()
        });
        self.audit_relations(&mut company.relations);
    }

    // Inline citations recover missing references. They cannot strengthen or
    // replace an explicit selection, even if all its pointers are stale.
    fn relation_refs(&self, explicit: &[String], evidence: &str) -> Vec<String> {
        self.extract_valid_refs(explicit, if explicit.is_empty() { evidence } else { "" })
    }

    fn audit_relations(&self, relations: &mut Vec<DistilledRelationItem>) {
        relations.retain_mut(|rel| {
            if !self.audit_selection(&mut rel.source_refs, &rel.explanation, &mut rel.provenance) {
                return false;
            }
            let pred_low = rel.predicate.trim().to_ascii_lowercase();
            if !tilo_person_services::person_knowledge::synthesis::supports_relation(
                &pred_low,
                &rel.source_refs,
            ) {
                return false;
            }
            if matches!(pred_low.as_str(), "blocked_by" | "risk_is")
                && self
                    .matches_closed(&rel.source_refs, &rel.subject, &rel.explanation)
                    .is_some()
            {
                return false;
            }
            true
        });
    }

    /// Post-Stage-4/5 deterministic truthfulness audit:
    /// 1. Audits every `sourceRefs` against raw `SourceIndex` -> sets `provenance = "source-verified" | "inferred"`.
    /// 2. Enforces mathematical `whoseMove` (never lets model blame user when user sent last!).
    /// 3. Strips items closed by a later chronological signal without guessing a loop ID.
    /// 4. Separates hard external deadlines from soft suggested dates & sanitizes banned imperatives.
    /// 5. Merges deterministic raw `SourceConflictRecord`s + `ThreadDirectionRecord`s onto `DistillOutput`.
    #[allow(
        clippy::too_many_lines,
        reason = "audits every DistillOutput section deterministically against raw source provenance"
    )]
    pub(super) fn audit_distill_output(&self, out: &mut DistillOutput) {
        out.ownership_debate.retain_mut(|item| {
            self.audit_selection(&mut item.source_refs, &item.evidence, &mut item.provenance)
        });
        out.chairman_brief.retain_mut(|item| {
            if !self.audit_selection(&mut item.source_refs, &item.evidence, &mut item.provenance) {
                return false;
            }
            item.executive_move = sanitize_imperative(&item.executive_move, false);
            true
        });
        out.stakeholders.retain_mut(|item| {
            if !self.audit_selection(&mut item.source_refs, &item.evidence, &mut item.provenance) {
                return false;
            }
            item.next_move = sanitize_imperative(&item.next_move, false);
            true
        });
        out.meeting_briefs.retain_mut(|item| {
            self.audit_selection(&mut item.source_refs, &item.context, &mut item.provenance)
                && self
                    .matches_closed(&item.source_refs, &item.title, &item.context)
                    .is_none()
        });
        out.delegations.retain_mut(|item| {
            if !self.audit_selection(&mut item.source_refs, &item.evidence, &mut item.provenance) {
                return false;
            }
            if let Some(dir) =
                self.matching_direction(&item.source_refs, &item.deliverable, &item.evidence)
            {
                item.whose_move = dir.whose_move.clone();
            } else if item.whose_move.trim().is_empty() {
                "counterparty-owes-reply".clone_into(&mut item.whose_move);
            }
            true
        });
        out.decisions.retain_mut(|item| {
            if !self.audit_selection(&mut item.source_refs, &item.evidence, &mut item.provenance)
                || self
                    .matches_closed(&item.source_refs, &item.title, &item.evidence)
                    .is_some()
            {
                return false;
            }
            let hard = self.has_hard_deadline_backing(&item.source_refs)
                && !item.deadline_iso.trim().is_empty();
            item.deadline_kind =
                normalize_deadline_kind(&item.deadline_kind, &item.deadline_iso, hard);
            let is_hard = item.deadline_kind == "hard-external";
            item.title = sanitize_imperative(&item.title, is_hard);
            item.recommended_call = sanitize_imperative(&item.recommended_call, is_hard);
            if let Some(dir) =
                self.matching_direction(&item.source_refs, &item.title, &item.evidence)
            {
                item.whose_move = dir.whose_move.clone();
            }
            true
        });
        // Plans and blockers also contribute entities and edges to the graph.
        out.plans.retain_mut(|item| {
            if !self.audit_selection(&mut item.source_refs, &item.evidence, &mut item.provenance) {
                return false;
            }
            let hard = self.has_hard_deadline_backing(&item.source_refs)
                && !item.target_date_iso.trim().is_empty();
            item.deadline_kind =
                normalize_deadline_kind(&item.deadline_kind, &item.target_date_iso, hard);
            true
        });
        // Audit Blockers (strip deterministically closed blockers, fix direction, sanitize imperatives)
        out.blockers.retain_mut(|item| {
            if !self.audit_selection(&mut item.source_refs, &item.evidence, &mut item.provenance)
                || self
                    .matches_closed(&item.source_refs, &item.title, &item.evidence)
                    .is_some()
            {
                return false;
            }
            let hard = self.has_hard_deadline_backing(&item.source_refs);
            item.deadline_kind = normalize_deadline_kind(&item.deadline_kind, "", hard);
            let is_hard = item.deadline_kind == "hard-external";
            item.title = sanitize_imperative(&item.title, is_hard);
            item.preventive_action = sanitize_imperative(&item.preventive_action, is_hard);
            if let Some(dir) =
                self.matching_direction(&item.source_refs, &item.title, &item.evidence)
            {
                item.whose_move = dir.whose_move.clone();
            }
            true
        });
        // Audit Calls To Action (strip closed, enforce mathematical whoseMove, sanitize imperatives)
        out.calls_to_action.retain_mut(|item| {
            // A copied passage can itself contain text that looks like a
            // citation. Respect the explicit selection. Older answers use
            // only inline references.
            let inline = if item.source_refs.is_empty() { item.evidence.as_str() } else { "" };
            let refs = self.extract_valid_refs(&item.source_refs, inline);
            // A title can describe many commitments. Suppress the stale suggestion here
            // without using its words to close a persisted loop.
            if self.matches_closed(&refs, &item.title, &item.evidence).is_some() {
                return false;
            }
            if let Some(dir) = self.matching_direction(&refs, &item.title, &item.evidence) {
                // The last sender can still owe a promised follow-up. Do not
                // infer that from a model label or a different person's mail.
                let promise = item.promised.trim();
                let owes_follow_up = dir.whose_move == "counterparty-owes-reply"
                    && promise.chars().count() >= 8 && !promise.ends_with('?')
                    && refs.contains(&dir.last_outbound_ref)
                    && self.outgoing.get(&dir.last_outbound_ref)
                        .is_some_and(|sent| sent.contains(promise));
                item.whose_move = if owes_follow_up {
                    "principal-owes-reply".to_owned()
                } else {
                    dir.whose_move.clone()
                };
                if item.whose_move == "counterparty-owes-reply"
                    && item.status.trim().eq_ignore_ascii_case("open")
                {
                    "waiting-on-other".clone_into(&mut item.status);
                    let low_act = item.suggested_action.to_ascii_lowercase();
                    if low_act.starts_with("reply to")
                        || low_act.starts_with("respond to")
                        || low_act.contains("you owe a reply")
                    {
                        item.suggested_action = format!(
                            "Counterparty ({}) owes the reply — wait or send a light nudge if needed.",
                            dir.counterparty
                        );
                    }
                }
            }
            let hard = self.has_hard_deadline_backing(&refs);
            item.deadline_kind =
                normalize_deadline_kind(&item.deadline_kind, &item.evidence_date_iso, hard);
            let is_hard = item.deadline_kind == "hard-external";
            item.title = sanitize_imperative(&item.title, is_hard);
            item.suggested_action = sanitize_imperative(&item.suggested_action, is_hard);
            if refs.is_empty() && super::OpenLoopState::parse(&item.status).is_some_and(super::OpenLoopState::is_active) {
                super::OpenLoopState::NeedsVerification.as_str().clone_into(&mut item.status);
            }
            item.provenance = provenance_label(&refs);
            item.source_refs = refs;
            true
        });
        out.resolved_loop_ids.retain(|hint| {
            let refs = scan_src_tokens(&hint.evidence);
            !hint.loop_id.trim().is_empty()
                && !refs.is_empty()
                && refs.iter().all(|id| self.is_valid_ref(id))
        });
        out.source_conflicts.retain(|conflict| {
            self.is_valid_ref(&conflict.source_ref_a)
                && self.is_valid_ref(&conflict.source_ref_b)
                && normalize_ref_token(&conflict.source_ref_a)
                    != normalize_ref_token(&conflict.source_ref_b)
        });
        // The Profiler supplies sourceRefs. Older reviews cite the row in
        // source. Resolve both together before any property or author lookup.
        // Dropping one invalid pointer could silently reassign a statement.
        out.facts.retain_mut(|fact| {
            let refs = self.extract_valid_refs(&fact.source_refs, &fact.source);
            let [id] = refs.as_slice() else { return false };
            if fact
                .source_refs
                .iter()
                .any(|r| normalize_ref_token(r) != *id)
                || scan_src_tokens(&fact.source)
                    .iter()
                    .chain(scan_src_tokens(&fact.text).iter())
                    .any(|token| token != id)
            {
                return false;
            }
            fact.source = format!("[{id}]");
            fact.source_refs.clear();
            true
        });

        // Audit typed knowledge-graph relations emitted by Stage 4/5
        self.audit_relations(&mut out.relations);

        // Merge deterministic raw conflicts with model-reported conflicts (deduplicated)
        for c in &self.conflicts {
            let dup = out.source_conflicts.iter().any(|existing| {
                existing.source_ref_a == c.source_ref_a && existing.source_ref_b == c.source_ref_b
            });
            if !dup {
                out.source_conflicts.push(c.clone());
            }
        }
        out.thread_directions.clone_from(&self.thread_directions);
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "detects round-size, named-milestone, generalized entity-date, and valuation/ARR raw source conflicts"
)]
fn detect_raw_conflicts(events: &[ChronoEvent], out: &mut Vec<SourceConflictRecord>) {
    const MILESTONES: &[(&str, &str)] = &[
        ("demo day", "Demo Day date"),
        ("board meeting", "Board Meeting date"),
        ("public launch", "Public Launch date"),
        ("filing deadline", "Filing Deadline date"),
        ("company offsite", "Company Offsite date"),
    ];
    const DATE_CUES: &[&str] = &[
        "launch", "deadline", "release", "closing", "target", "ship", "go-live", "signing",
        "kickoff", "due",
    ];
    const MAX_CONFLICTS: usize = 8;

    // 1. Conflicting round / fundraising amounts across distinct raw items
    let mut round_mentions: Vec<(String, String, String, String)> = Vec::new();
    for ev in events {
        for amt in extract_round_amounts(&ev.lower) {
            round_mentions.push((
                amt,
                ev.ref_id.clone(),
                ev.date_iso.clone(),
                truncate_utf8(&ev.lower, 120),
            ));
        }
    }
    if let Some((first, rest)) = round_mentions.split_first()
        && let Some(other) = rest.iter().find(|m| m.0 != first.0 && m.1 != first.1)
    {
        out.push(SourceConflictRecord {
            topic: "Fundraising / round size".to_owned(),
            entity_id: String::new(),
            claim_a: format!("Mentions {} ({})", first.0, first.3),
            source_ref_a: first.1.clone(),
            date_a: first.2.clone(),
            claim_b: format!("Mentions {} ({})", other.0, other.3),
            source_ref_b: other.1.clone(),
            date_b: other.2.clone(),
            note: "Multiple raw sources cite different round amounts; confirm canonical figure."
                .to_owned(),
        });
    }

    // 2. Conflicting dates for named milestones (Demo Day, Launch, Board Meeting, Offsite, etc.)
    for &(needle, label) in MILESTONES {
        let mut hits: Vec<(String, String, String)> = Vec::new();
        for ev in events {
            if !ev.lower.contains(needle) {
                continue;
            }
            let mut dates = extract_iso_dates(&ev.lower);
            if dates.is_empty() && ev.is_calendar && ev.date_iso.len() >= 10 {
                dates.push(ev.date_iso.get(..10).unwrap_or("").to_owned());
            }
            for d in dates {
                if !hits.iter().any(|h| h.0 == d && h.1 == ev.ref_id) {
                    hits.push((d, ev.ref_id.clone(), ev.date_iso.clone()));
                }
            }
        }
        if let Some((first, rest)) = hits.split_first()
            && let Some(other) = rest.iter().find(|h| h.0 != first.0 && h.1 != first.1)
        {
            out.push(SourceConflictRecord {
                topic: label.to_owned(),
                entity_id: String::new(),
                claim_a: format!("{label}: {}", first.0),
                source_ref_a: first.1.clone(),
                date_a: first.2.clone(),
                claim_b: format!("{label}: {}", other.0),
                source_ref_b: other.1.clone(),
                date_b: other.2.clone(),
                note: "Distinct raw sources specify different dates; verify latest authoritative schedule.".to_owned(),
            });
        }
    }

    // 3. Generalized target-date conflict detection on ANY shared entity/project milestone across distinct raw items
    let dated_events: Vec<(&ChronoEvent, Vec<String>)> = events
        .iter()
        .filter_map(|ev| {
            if !DATE_CUES.iter().any(|cue| ev.lower.contains(cue)) {
                return None;
            }
            let mut dates = extract_iso_dates(&ev.lower);
            if dates.is_empty() && ev.is_calendar && ev.date_iso.len() >= 10 {
                dates.push(ev.date_iso.get(..10).unwrap_or("").to_owned());
            }
            (!dates.is_empty() && ev.tokens.len() >= 2).then_some((ev, dates))
        })
        .collect();

    for (i, (ev_a, dates_a)) in dated_events.iter().enumerate() {
        if out.len() >= MAX_CONFLICTS {
            break;
        }
        for (ev_b, dates_b) in dated_events.iter().skip(i.saturating_add(1)) {
            if out.len() >= MAX_CONFLICTS {
                break;
            }
            if ev_a.ref_id == ev_b.ref_id {
                continue;
            }
            let already_pair = out.iter().any(|c| {
                (c.source_ref_a == ev_a.ref_id && c.source_ref_b == ev_b.ref_id)
                    || (c.source_ref_a == ev_b.ref_id && c.source_ref_b == ev_a.ref_id)
            });
            if already_pair {
                continue;
            }
            let shared: Vec<&String> = ev_a.tokens.intersection(&ev_b.tokens).collect();
            if shared.len() < 2 {
                continue;
            }
            let Some(da) = dates_a.first() else {
                continue;
            };
            let Some(db) = dates_b.iter().find(|d| *d != da) else {
                continue;
            };
            let mut topic_words: Vec<&str> = shared.into_iter().map(String::as_str).collect();
            topic_words.sort_unstable();
            topic_words.truncate(3);
            let topic = format!("Milestone date ({})", topic_words.join(" "));
            out.push(SourceConflictRecord {
                topic,
                entity_id: String::new(),
                claim_a: format!("Mentions {da} ({})", truncate_utf8(&ev_a.lower, 100)),
                source_ref_a: ev_a.ref_id.clone(),
                date_a: ev_a.date_iso.clone(),
                claim_b: format!("Mentions {db} ({})", truncate_utf8(&ev_b.lower, 100)),
                source_ref_b: ev_b.ref_id.clone(),
                date_b: ev_b.date_iso.clone(),
                note: "Distinct raw sources cite conflicting milestone dates on the same topic; verify authoritative date.".to_owned(),
            });
        }
    }
}

fn normalize_ref_token(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c| matches!(c, '[' | ']' | '(' | ')' | ',' | '.' | '`' | '"' | '\''))
        .to_ascii_lowercase()
}

fn provenance_label(refs: &[String]) -> String {
    if refs.is_empty() {
        "inferred".to_owned()
    } else {
        "source-verified".to_owned()
    }
}

fn normalize_deadline_kind(raw: &str, date_iso: &str, has_hard_backing: bool) -> String {
    let low = raw.trim().to_ascii_lowercase();
    if has_hard_backing && (low == "hard-external" || !date_iso.trim().is_empty()) {
        "hard-external".to_owned()
    } else if low == "hard-external" || low == "soft-suggested" || !date_iso.trim().is_empty() {
        "soft-suggested".to_owned()
    } else {
        "none".to_owned()
    }
}

/// Sanitize pushy fabricated imperatives (`"sign today"`, `"must sign today"`, `"reply today"`,
/// etc.) unless backed by a verified `hard-external` deadline.
#[must_use]
pub(super) fn sanitize_imperative(raw: &str, is_hard_external: bool) -> String {
    const REPLACEMENTS: &[(&str, &str)] = &[
        ("needs to be signed today", "can be reviewed for signing"),
        ("must be signed today", "can be reviewed for signing"),
        ("must sign today", "review and consider signing"),
        ("sign today", "review and consider signing"),
        ("sign asap", "review and consider signing"),
        ("immediately sign", "review and consider signing"),
        ("urgent: sign", "review and consider signing"),
        ("execute today", "review when ready"),
        ("must reply today", "follow up when ready"),
        ("must respond today", "respond when ready"),
        ("reply immediately", "follow up when ready"),
        ("respond immediately", "respond when ready"),
        ("reply asap", "follow up when ready"),
        ("respond asap", "respond when ready"),
        ("reply today", "follow up when ready"),
        ("respond today", "respond when ready"),
        ("must pay today", "verify and schedule payment"),
        ("pay immediately", "verify and schedule payment"),
        ("pay asap", "verify and schedule payment"),
        ("pay today", "verify and schedule payment"),
        ("send today", "consider sending when ready"),
        ("action immediately", "review next step"),
        ("act today", "review next step"),
    ];
    if is_hard_external || raw.trim().is_empty() {
        return raw.to_owned();
    }
    let mut out = raw.to_owned();
    for &(needle, replacement) in REPLACEMENTS {
        loop {
            let low = out.to_ascii_lowercase();
            let Some(pos) = low.find(needle) else {
                break;
            };
            let end = pos.saturating_add(needle.len());
            if let (Some(before), Some(after)) = (out.get(..pos), out.get(end..)) {
                let rep = if before.trim().is_empty() {
                    let mut chars = replacement.chars();
                    match chars.next() {
                        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                        None => String::new(),
                    }
                } else {
                    replacement.to_owned()
                };
                out = format!("{before}{rep}{after}");
            } else {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use tilo_actions::remote::person_device_context::{
        CalendarData, CalendarEventItem, ExecutiveDecisionItem, FileProjectItem, MailThreadItem,
        NoteItem, ProfileData,
    };

    use super::*;
    use crate::agents::device_context::{CallToAction, DistilledBlockerInput};

    #[test]
    fn a_report_cannot_reassign_a_mixed_row_or_expand_an_explicit_selection() {
        use tilo_actions::remote::person_device_context::CompanyGoalRecord;

        let audit = DeterministicAudit::analyze(&DeviceContextSections {
            profile: Some(ProfileData::default()),
            files: Some(vec![FileProjectItem::default()]),
            ..Default::default()
        });
        let goal = |title: &str, refs: &[&str], evidence: &str| CompanyGoalRecord {
            title: title.into(),
            source_refs: refs.iter().map(|r| (*r).to_owned()).collect(),
            evidence: evidence.into(),
            ..Default::default()
        };
        let mut report = CompanyBlueprintRecord {
            company_goals: vec![
                goal("Stale first", &["[src:file-999, src:profile]"], ""),
                goal(
                    "Stale last",
                    &["[src:profile, src:file-999]"],
                    "See [src:file-001]",
                ),
                goal("Separate", &["src:file-999", "src:profile"], ""),
                goal("Malformed", &["[src:file-001 src:profile]"], ""),
                goal("Unverified", &["src:file-999"], "See [src:file-001]"),
                goal("File", &["src:file-001"], "Sample [src:profile]"),
                goal("Inline", &[], "See [src:profile]"),
                goal("Both", &["[ src:file-001, src:profile ]"], ""),
            ],
            ..Default::default()
        };
        audit.audit_stage3_company(&mut report);
        let rows = &report.company_goals;
        assert_eq!(
            rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            ["Unverified", "File", "Inline", "Both"]
        );
        assert!(rows[0].source_refs.is_empty());
        assert_eq!(rows[0].provenance, "inferred");
        assert_eq!(rows[1].source_refs, ["src:file-001"]);
        assert_eq!(rows[2].source_refs, ["src:profile"]);
        assert_eq!(rows[3].source_refs, ["src:file-001", "src:profile"]);
    }

    #[test]
    fn no_executive_row_or_edge_can_lose_its_profile_dependency() {
        use serde_json::json;

        let audit = DeterministicAudit::analyze(&DeviceContextSections {
            profile: Some(ProfileData::default()),
            files: Some(vec![FileProjectItem::default()]),
            notes: Some(vec![NoteItem::default()]),
            ..Default::default()
        });
        for refs in [
            json!(["[src:file-999, src:profile]"]),
            json!(["[src:profile, src:file-999]"]),
            json!(["src:file-001", "[src:profile, src:file-999]"]),
            json!(["src:profile", "src:file-999"]),
        ] {
            for evidence in ["", "Sample [src:file-001]"] {
                let edge = json!({"subject":"Reed","predicate":"role_is","objectLiteral":"Printer",
                    "sourceRefs":refs,"explanation":evidence});
                let mut company: CompanyBlueprintRecord =
                    serde_json::from_value(json!({"relations":[edge]})).unwrap();
                let mut report: DistillOutput = serde_json::from_value(json!({
                    "ownershipDebate":[{"recommendedOwner":"Printer","sourceRefs":refs,"evidence":evidence}],
                    "chairmanBrief":[{"headline":"Printer","sourceRefs":refs,"evidence":evidence}],
                    "stakeholders":[{"roleOrOrg":"Printer","sourceRefs":refs,"evidence":evidence}],
                    "meetingBriefs":[{"title":"Printer","sourceRefs":refs,"context":evidence}],
                    "delegations":[{"owner":"Printer","sourceRefs":refs,"evidence":evidence}],
                    "decisions":[{"title":"Printer","sourceRefs":refs,"evidence":evidence}],
                    "plans":[{"entity":"Printer","sourceRefs":refs,"evidence":evidence}],
                    "blockers":[{"ownerOrDependency":"Printer","sourceRefs":refs,"evidence":evidence}],
                    "relations":[edge],
                })).unwrap();
                audit.audit_stage3_company(&mut company);
                audit.audit_distill_output(&mut report);
                assert!(company.relations.is_empty());
                assert!(report.relations.is_empty());
                assert!(report.ownership_debate.is_empty());
                assert!(report.chairman_brief.is_empty());
                assert!(report.stakeholders.is_empty());
                assert!(report.meeting_briefs.is_empty());
                assert!(report.delegations.is_empty());
                assert!(report.decisions.is_empty());
                assert!(report.plans.is_empty());
                assert!(report.blockers.is_empty());
            }
        }
        let mut report: DistillOutput = serde_json::from_value(json!({
            "stakeholders":[
                {"name":"Mira","sourceRefs":["src:file-001"],"evidence":"Sample [src:profile]"},
                {"name":"Jo","sourceRefs":["src:file-999"],"evidence":"Sample [src:file-001]"},
                {"name":"Lee","evidence":"See [src:profile, src:file-999]"}
            ],
            "relations":[
                {"predicate":"role_is","sourceRefs":["[src:profile, src:file-001]"]},
                {"predicate":"role_is","explanation":"See [src:file-001]"},
                {"predicate":"works_at","sourceRefs":["src:note-001"],"explanation":"Sample [src:profile]"}
            ]
        })).unwrap();
        audit.audit_distill_output(&mut report);
        assert_eq!(report.stakeholders.len(), 2);
        assert_eq!(report.stakeholders[0].source_refs, ["src:file-001"]);
        assert!(report.stakeholders[1].source_refs.is_empty());
        assert_eq!(report.stakeholders[1].provenance, "inferred");
        assert_eq!(report.relations.len(), 2);
        assert_eq!(
            report.relations[0].source_refs,
            ["src:profile", "src:file-001"]
        );
        assert_eq!(report.relations[1].source_refs, ["src:file-001"]);
    }

    #[test]
    fn a_marker_copied_from_a_note_cannot_expand_an_explicit_selection() {
        let note = |excerpt: &str| NoteItem {
            excerpt: excerpt.into(),
            ..Default::default()
        };
        let sections = DeviceContextSections {
            notes: Some(vec![
                note("The sample contains [src:note-002] as plain text."),
                note("Private information from a different project."),
            ]),
            ..Default::default()
        };
        let action = |source_refs: Vec<String>, evidence: &str| CallToAction {
            title: "Review sample".into(),
            status: "open".into(),
            source_refs,
            evidence: evidence.into(),
            ..Default::default()
        };
        let mut report = DistillOutput {
            calls_to_action: vec![
                action(vec!["src:note-001".into()], "Sample [src:note-002]"),
                action(vec![], "Check this sample [src:note-001]"),
                action(vec!["src:note-900".into()], "Sample [src:note-002]"),
            ],
            ..Default::default()
        };
        DeterministicAudit::analyze(&sections).audit_distill_output(&mut report);
        assert_eq!(report.calls_to_action.len(), 3);
        for item in &report.calls_to_action[..2] {
            assert_eq!(item.source_refs, ["src:note-001"]);
            let shared = super::super::cited_sources(&sections, &item.source_refs).unwrap();
            assert_eq!(shared.len(), 1);
            assert!(!shared[0].text.contains("Private information"));
        }
        assert!(report.calls_to_action[2].source_refs.is_empty());
    }

    #[test]
    fn a_partial_quote_cannot_hide_a_negation_promise_or_question() {
        for (text, quote) in [
            (
                "I haven't delivered the supplies yet.",
                "delivered the supplies",
            ),
            (
                "I’ll deliver the supplies tomorrow.",
                "deliver the supplies",
            ),
            ("Have you delivered the supplies?", "delivered the supplies"),
            ("Die Lieferung ist noch nicht angekommen.", "angekommen"),
            ("The route is still unknown.", "The route"),
        ] {
            assert!(!completion_passage(text, quote));
        }
        assert!(completion_passage(
            "The permit has been issued. The shop will open tomorrow.",
            "The permit has been issued.",
        ));
        assert!(completion_passage(
            "We were not sure before. The supplies arrived! Thank you.",
            "The supplies arrived!"
        ));
    }

    #[test]
    fn a_message_can_arrive_last_without_assigning_work() {
        let sections = DeviceContextSections {
            mail: Some(vec![
                MailThreadItem {
                    sender: "Workshop".into(),
                    direction: "inbound".into(),
                    subject: "For information only".into(),
                    body: "The registrar will handle this.".into(),
                    date_iso: "2027-05-17T11:17:00Z".into(),
                    ..Default::default()
                },
                MailThreadItem {
                    sender: "Me".into(),
                    direction: "outbound".into(),
                    subject: "Delivery status".into(),
                    body: "I will follow up today at 13:00.".into(),
                    date_iso: "2027-05-17T11:20:00Z".into(),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };
        let audit = DeterministicAudit::analyze(&sections);
        let prompt = audit.format_prompt_ledger();
        assert!(prompt.contains("lastIn=2027-05-17T11:17:00Z [src:mail-001]"));
        assert!(prompt.contains("lastOut=2027-05-17T11:20:00Z [src:mail-002]"));
        assert!(!prompt.to_lowercase().contains("owes reply"));
        assert!(!prompt.contains("-owes-reply"));
        assert!(audit.cites_sent_promise(&CallToAction {
            promised: "I will follow up today at 13:00.".into(),
            source_refs: vec!["src:mail-002".into()],
            ..Default::default()
        }));
    }

    #[test]
    fn a_review_time_must_come_from_the_sent_promise() {
        let due = "2027-04-06T14:00:00Z";
        let result = |sent: &str, when: &str| {
            let sections = DeviceContextSections {
                mail: Some(vec![MailThreadItem {
                    direction: "outbound".into(),
                    sender: "Me".into(),
                    mailbox: "Sent".into(),
                    subject: "Sign replacement".into(),
                    body: sent.into(),
                    date_iso: "2027-04-05T13:00:00Z".into(),
                    ..Default::default()
                }]),
                ..Default::default()
            };
            let item = CallToAction {
                promised: sent.into(),
                review_at: Some(due.into()),
                review_when: Some(when.into()),
                source_refs: vec!["src:mail-001".into()],
                ..Default::default()
            };
            DeterministicAudit::analyze(&sections).promised_review(
                &item,
                &sections,
                Some(&jiff::tz::TimeZone::UTC),
                i64::MAX,
            )
        };
        assert!(result("I will prepare the replacement instructions.", "").is_none());
        assert!(
            result(
                "I will prepare the replacement instructions.",
                "replacement"
            )
            .is_none()
        );
        assert!(result("I will prepare the replacement instructions.", "next week").is_none());
        assert!(result("I will let you know by 2027-04-07T14:00:00Z.", "").is_none());
        assert!(result("I will update you by 2027-04-06T16:00:00+02:00.", "").is_some());
        assert!(result("I'll report back tomorrow afternoon.", "tomorrow afternoon").is_some());
    }

    #[test]
    fn a_schedule_needs_the_whole_time_in_the_original_sent_sentence() {
        let accepted = |body: &str, promised: &str, phrase: &str, due: &str| {
            let sections = DeviceContextSections {
                mail: Some(vec![MailThreadItem {
                    direction: "outbound".into(),
                    sender: "Me".into(),
                    mailbox: "Sent".into(),
                    subject: "Weekly dispatch".into(),
                    body: body.into(),
                    date_iso: "2027-04-05T06:00:00Z".into(),
                    ..Default::default()
                }]),
                ..Default::default()
            };
            let item = CallToAction {
                promised: promised.into(),
                review_when: Some(phrase.into()),
                review_at: Some(due.into()),
                source_refs: vec!["src:mail-001".into()],
                ..Default::default()
            };
            DeterministicAudit::analyze(&sections)
                .promised_review(&item, &sections, Some(&jiff::tz::TimeZone::UTC), i64::MAX)
                .is_some()
        };
        let sentence = "I'll report tomorrow at 09:00.";
        let due = "2027-04-06T09:00:00Z";
        let later = "2027-04-06T20:00:00Z";
        let today = "2027-04-05T09:00:00Z";
        assert!(accepted(sentence, sentence, "tomorrow at 09:00", due));
        assert!(!accepted(sentence, sentence, "tomorrow", later));
        assert!(!accepted(sentence, sentence, "09:00", today));
        assert!(!accepted(
            sentence,
            "I'll report tomorrow",
            "tomorrow",
            later
        ));
        assert!(!accepted(sentence, "I'll report tomorrow", "tomorrow", due));
        assert!(!accepted(sentence, sentence, "tomorrow at 09:00", later));
        for suffix in [
            " am",
            " pm",
            " CET",
            " Pacific time",
            " +09:00",
            " Europe/Paris",
        ] {
            let full = format!("I'll report tomorrow at 09:00{suffix}.");
            assert!(
                !accepted(&full, &full, "tomorrow at 09:00", due),
                "{suffix}"
            );
            assert!(
                !accepted(&full, sentence, "tomorrow at 09:00", due),
                "{suffix}"
            );
        }
        let explicit = "I'll report tomorrow at 9:00 pm.";
        assert!(accepted(
            explicit,
            explicit,
            "tomorrow at 9:00 pm",
            "2027-04-06T21:00:00Z"
        ));
        assert!(!accepted(explicit, explicit, "tomorrow at 9:00 pm", due));
        let other =
            format!("Yesterday's van left at 07:00. {sentence} This evening we leave at 20:00.");
        assert!(accepted(&other, sentence, "tomorrow at 09:00", due));
        for punctuation in [":", "—", "–", "-"] {
            let when = format!("tomorrow{punctuation} 09:00");
            let full = format!("I'll report {when}.");
            assert!(!accepted(&full, &full, "09:00", today));
            assert!(accepted(&full, &full, &when, due));
        }
        for subject in ["12 boxes", "PDF", "project update"] {
            let full = format!("I'll send the {subject} tomorrow at 09:00.");
            assert!(accepted(&full, &full, "tomorrow at 09:00", due));
        }
        let conflict = "I'll report by 2027-04-06T09:00:00Z PST.";
        assert!(!accepted(conflict, conflict, "2027-04-06T09:00:00Z", due));
        let unknown = "I'll report tomorrow at 09:00 CST.";
        assert!(!accepted(unknown, unknown, "tomorrow at 09:00 CST", due));
    }

    #[test]
    fn only_the_actual_sent_promise_can_change_who_needs_to_reply() {
        let sections = DeviceContextSections {
            mail: Some(vec![MailThreadItem {
                direction: "outbound".into(),
                mailbox: "Sent".into(),
                subject: "Lamp delivery".into(),
                body: "I will check the stock and get back to you tomorrow.".into(),
                date_iso: "2026-10-13T10:00:00Z".into(),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let audit = DeterministicAudit::analyze(&sections);
        for (promise, expected) in [
            (
                "I will check the stock and get back to you tomorrow.",
                "open",
            ),
            ("I will ask the courier.", "waiting-on-other"),
            ("", "waiting-on-other"),
        ] {
            let mut report = DistillOutput {
                calls_to_action: vec![CallToAction {
                    title: "Lamp delivery".into(),
                    status: "open".into(),
                    promised: promise.into(),
                    source_refs: vec!["src:mail-001".into()],
                    ..Default::default()
                }],
                ..Default::default()
            };
            audit.audit_distill_output(&mut report);
            assert_eq!(report.calls_to_action[0].status, expected);
        }
    }

    #[test]
    fn a_later_unrelated_chat_cannot_date_a_previous_completion() {
        use tilo_actions::remote::person_device_context::{MessageThreadItem, OpenLoopItem};
        let claim = "The bicycle inspection was completed.";
        let now = "2027-04-06T14:30:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        let item = OpenLoopItem {
            id: "bicycle".into(),
            title: "Check the bicycle inspection".into(),
            updated_at_ms: now.saturating_sub(1),
            ..Default::default()
        };
        let proof = super::super::ResolvedLoopHint {
            loop_id: item.id.clone(),
            evidence: "Inspector [src:msg-001]".into(),
            quote: claim.into(),
        };
        let resolves = |recent_snippets| {
            let sections = DeviceContextSections {
                messages: Some(vec![MessageThreadItem {
                    contact_name: "Facilities".into(),
                    last_message_iso: "2027-04-06T14:30:00Z".into(),
                    recent_snippets,
                    ..Default::default()
                }]),
                ..Default::default()
            };
            DeterministicAudit::analyze(&sections)
                .confirms_completion(&sections, &item, &proof, now)
        };
        assert!(resolves(vec![claim.into()]));
        assert!(!resolves(vec![
            "The printer has moved.".into(),
            claim.into()
        ]));
    }

    #[test]
    fn completion_requires_a_new_dated_passage_about_the_same_work() {
        use tilo_actions::remote::person_device_context::OpenLoopItem;
        let sections = DeviceContextSections {
            mail: Some(vec![MailThreadItem {
                date_iso: "2026-10-13T11:00:00Z".into(),
                subject: "Greenhouse delivery".into(),
                body: "Everything arrived intact.".into(),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let audit = DeterministicAudit::analyze(&sections);
        let at = "2026-10-13T11:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        let mut item = OpenLoopItem {
            title: "Verify the greenhouse delivery".into(),
            updated_at_ms: at - 1,
            ..Default::default()
        };
        let mut hint = super::super::ResolvedLoopHint {
            loop_id: "loop-1".into(),
            evidence: "Delivery confirmed [src:mail-001]".into(),
            quote: "Everything arrived intact.".into(),
        };
        let check = |item: &OpenLoopItem, hint: &_, now| {
            audit.confirms_completion(&sections, item, hint, now)
        };
        assert!(check(&item, &hint, at));
        assert!(!check(&item, &hint, at - 1));
        item.updated_at_ms = at;
        assert!(!check(&item, &hint, at));
        item.updated_at_ms = at - 1;
        hint.quote = "The courier left it outside.".into();
        assert!(!check(&item, &hint, at));
        hint.quote = "Everything arrived intact.".into();
        item.title = "Replace lawnmower battery".into();
        assert!(!check(&item, &hint, at));
    }

    /// Person-agnostic golden-truth regression suite covering all 6 failure patterns:
    /// 1. Outbound-last payment vendor email in Archive/All Mail -> `counterparty-owes-reply`, CTA flipped.
    /// 2. Earlier contract signature request closed by later "All parties have signed" confirmation.
    /// 3. Earlier security advisory closed by later "no longer affected / remediated" notice.
    /// 4. Conflicting round sizes ($3M vs $5M) and Demo Day dates surfaced as `SourceConflictRecord`s.
    /// 5. Unbacked "Sign today" imperative downgraded to `soft-suggested` & sanitized.
    /// 6. Provenance verification: valid raw `[src:mail-001]` -> `source-verified`; hallucinated ref -> `inferred`.
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "end-to-end regression fixture covering all 6 truthfulness failure modes"
    )]
    fn golden_truth_regression_suite_catches_direction_closure_conflicts_imperatives_and_provenance()
     {
        let sections = DeviceContextSections {
            profile: Some(ProfileData {
                full_name: "Alex Rivera".into(),
                emails: vec!["alex@northstar.example".into()],
                ..ProfileData::default()
            }),
            calendar: Some(CalendarData {
                events: vec![CalendarEventItem {
                    title: "Demo Day Pitch".into(),
                    calendar: "Work".into(),
                    start_iso: "2026-03-24T17:00:00Z".into(),
                    end_iso: "2026-03-24T19:00:00Z".into(),
                    ..CalendarEventItem::default()
                }],
                ..CalendarData::default()
            }),
            notes: Some(vec![NoteItem {
                origin: None,
                title: "Spring Plan".into(),
                folder: "Strategy".into(),
                modified_iso: "2026-02-10T10:00:00Z".into(),
                excerpt: "Demo Day is scheduled for 2026-03-18; fundraising seed round target $3M.".into(),
            }]),
            files: Some(vec![FileProjectItem {
                name: "seed-deck.md".into(),
                kind: "document".into(),
                folder: "Documents".into(),
                modified_iso: "2026-02-20T12:00:00Z".into(),
                readme_excerpt: "Seed round raising $5M at $25M post.".into(),
                ..FileProjectItem::default()
            }]),
            mail: Some(vec![
                // mail-001: Inbound from payment processor on Day 1
                MailThreadItem {
                    sender: "PayGate Support".into(),
                    sender_address: "onboarding@paygate.example".into(),
                    subject: "PayGate merchant onboarding documents".into(),
                    mailbox: "INBOX".into(),
                    date_iso: "2026-11-20T09:00:00Z".into(),
                    count_30d: 2,
                    snippet: "Please send your incorporation certificate.".into(),
                    direction: "inbound".into(),
                    body: "Please send your incorporation certificate to complete merchant KYC.".into(),
                },
                // mail-002: Outbound reply from principal stored in All Mail (detected via own_emails!) on Day 2
                MailThreadItem {
                    sender: "Alex Rivera".into(),
                    sender_address: "alex@northstar.example".into(),
                    subject: "Re: PayGate merchant onboarding documents".into(),
                    mailbox: "All Mail".into(),
                    date_iso: "2026-11-21T14:00:00Z".into(),
                    count_30d: 2,
                    snippet: "Attached the certificate, let us know next steps.".into(),
                    direction: String::new(), // deliberately blank to prove own_emails fallback!
                    body: "Attached the incorporation certificate. Waiting on your review.".into(),
                },
                // mail-003: Contract signature request on Day 1
                MailThreadItem {
                    sender: "CloudAI Legal".into(),
                    sender_address: "legal@cloudai.example".into(),
                    subject: "Please sign: CloudAI Enterprise DPA".into(),
                    mailbox: "INBOX".into(),
                    date_iso: "2026-11-10T10:00:00Z".into(),
                    count_30d: 1,
                    snippet: "Review and sign the CloudAI Enterprise DPA via DocuSign.".into(),
                    direction: "inbound".into(),
                    body: "Your signature is requested on the CloudAI Enterprise DPA agreement.".into(),
                },
                // mail-004: Later signed confirmation on Day 3 -> MUST close mail-003!
                MailThreadItem {
                    sender: "DocuSign".into(),
                    sender_address: "dse@docusign.example".into(),
                    subject: "Completed: CloudAI Enterprise DPA".into(),
                    mailbox: "INBOX".into(),
                    date_iso: "2026-11-12T15:00:00Z".into(),
                    count_30d: 1,
                    snippet: "All parties have signed the CloudAI Enterprise DPA.".into(),
                    direction: "inbound".into(),
                    body: "All parties have signed and completed the CloudAI Enterprise DPA.".into(),
                },
                // mail-005: Security advisory on Day 1
                MailThreadItem {
                    sender: "InfraSec".into(),
                    sender_address: "alerts@infrasec.example".into(),
                    subject: "Security advisory CVE-2026-9999 affecting Gateway Proxy".into(),
                    mailbox: "INBOX".into(),
                    date_iso: "2026-11-15T08:00:00Z".into(),
                    count_30d: 1,
                    snippet: "Gateway Proxy vulnerability CVE-2026-9999 detected.".into(),
                    direction: "inbound".into(),
                    body: "Security advisory for Gateway Proxy CVE-2026-9999.".into(),
                },
                // mail-006: Later remediation notice on Day 4 -> MUST close mail-005!
                MailThreadItem {
                    sender: "InfraSec".into(),
                    sender_address: "alerts@infrasec.example".into(),
                    subject: "Resolved: CVE-2026-9999 Gateway Proxy".into(),
                    mailbox: "INBOX".into(),
                    date_iso: "2026-11-18T11:00:00Z".into(),
                    count_30d: 1,
                    snippet: "Your cluster is no longer affected; patched and remediated.".into(),
                    direction: "inbound".into(),
                    body: "Gateway Proxy CVE-2026-9999 has been patched and your workspace is no longer affected.".into(),
                },
            ]),
            ..DeviceContextSections::default()
        };

        let audit = DeterministicAudit::analyze(&sections);

        // 1. PayGate direction MUST be counterparty-owes-reply (NOT principal-owes-reply!)
        let paygate = audit
            .thread_directions
            .iter()
            .find(|t| t.subject.contains("PayGate"))
            .expect("PayGate direction record");
        assert_eq!(paygate.whose_move, "counterparty-owes-reply");
        assert!(!paygate.closed);

        // 2 & 3. CloudAI DPA & CVE-2026-9999 MUST be deterministically closed
        assert!(
            audit.closed_refs.contains("src:mail-003"),
            "CloudAI signing must be closed"
        );
        assert!(
            audit.closed_refs.contains("src:mail-005"),
            "Gateway security advisory must be closed"
        );

        // 4. Conflicting round sizes ($3M vs $5M) & Demo Day dates (2026-03-18 vs 2026-03-24) surfaced!
        assert!(
            audit
                .conflicts
                .iter()
                .any(|c| c.topic.contains("round size")
                    && c.claim_a.contains("$3M")
                    && c.claim_b.contains("$5M")),
            "expected round-size conflict: {:?}",
            audit.conflicts
        );
        assert!(
            audit.conflicts.iter().any(|c| c.topic.contains("Demo Day")
                && c.claim_a.contains("2026-03-18")
                && c.claim_b.contains("2026-03-24")),
            "expected Demo Day date conflict: {:?}",
            audit.conflicts
        );

        // Simulate a flawed Stage 5 output trying to resurrect closed items, invert PayGate,
        // emit "Sign today", and hallucinate a fake sourceRef!
        let mut draft = DistillOutput {
            calls_to_action: vec![
                CallToAction {
                    area: "Company".into(),
                    title: "Reply to PayGate onboarding".into(),
                    status: "open".into(),
                    evidence: "PayGate asked for docs [src:mail-001]".into(),
                    suggested_action: "Reply to PayGate today with certificate".into(),
                    source_refs: vec!["src:mail-001".into()],
                    ..CallToAction::default()
                },
                CallToAction {
                    area: "Legal".into(),
                    title: "Sign CloudAI Enterprise DPA today".into(),
                    status: "open".into(),
                    evidence: "DPA awaits signature [src:mail-003]".into(),
                    suggested_action: "Sign today".into(),
                    source_refs: vec!["src:mail-003".into()],
                    ..CallToAction::default()
                },
            ],
            blockers: vec![
                DistilledBlockerInput {
                    title: "Gateway Proxy CVE-2026-9999 vulnerability".into(),
                    evidence: "InfraSec advisory [src:mail-005]".into(),
                    source_refs: vec!["src:mail-005".into()],
                    ..DistilledBlockerInput::default()
                },
                DistilledBlockerInput {
                    title: "Hallucinated unbacked risk".into(),
                    evidence: "Model intuition only [src:mail-999]".into(),
                    source_refs: vec!["src:mail-999".into()],
                    ..DistilledBlockerInput::default()
                },
            ],
            decisions: vec![ExecutiveDecisionItem {
                title: "Sign today on optional advisor memo".into(),
                recommended_call: "Must sign today before next week".into(),
                deadline_iso: "2026-11-25".into(),
                deadline_kind: "hard-external".into(),
                evidence: "Mentioned casually in notes [src:note-001]".into(),
                source_refs: vec!["src:note-001".into()],
                ..ExecutiveDecisionItem::default()
            }],
            ..DistillOutput::default()
        };

        audit.audit_distill_output(&mut draft);

        // Closed CloudAI CTA and closed Gateway security blocker MUST be removed!
        assert_eq!(draft.calls_to_action.len(), 1);
        assert!(draft.calls_to_action[0].title.contains("PayGate"));
        // PayGate CTA flipped from "open" -> "waiting-on-other" with counterparty-owes-reply!
        assert_eq!(draft.calls_to_action[0].status, "waiting-on-other");
        assert_eq!(
            draft.calls_to_action[0].whose_move,
            "counterparty-owes-reply"
        );
        assert_eq!(draft.calls_to_action[0].provenance, "source-verified");

        // Security blocker stripped; hallucinated blocker tagged "inferred" with empty valid refs!
        assert_eq!(draft.blockers.len(), 1);
        assert_eq!(draft.blockers[0].title, "Hallucinated unbacked risk");
        assert_eq!(draft.blockers[0].provenance, "inferred");
        assert!(draft.blockers[0].source_refs.is_empty());
        assert!(
            draft.resolved_loop_ids.is_empty(),
            "a closed item cannot supply a loop ID by title"
        );

        // Banned "Sign today" / "Must sign today" sanitized & unbacked hard-external downgraded!
        assert_eq!(draft.decisions[0].deadline_kind, "soft-suggested");
        assert!(
            !draft.decisions[0]
                .title
                .to_ascii_lowercase()
                .contains("sign today")
        );
        assert!(
            !draft.decisions[0]
                .recommended_call
                .to_ascii_lowercase()
                .contains("sign today")
        );
        assert_eq!(draft.decisions[0].provenance, "source-verified");

        // Conflicts preserved on output
        assert!(draft.source_conflicts.len() >= 2);
    }

    #[test]
    fn cross_channel_reply_stage2_stage3_audit_and_entity_date_conflicts() {
        use tilo_actions::remote::person_device_context::{
            CompanyBlueprintRecord, CompanyProfileRecord, DistilledRelationItem, MessageThreadItem,
            OrgGapRecord, SortedEntityItem, Stage2SortSummaryRecord,
        };

        let sections = DeviceContextSections {
            profile: Some(ProfileData {
                full_name: "Alex Rivera".into(),
                emails: vec!["alex@northstar.example".into()],
                ..ProfileData::default()
            }),
            mail: Some(vec![MailThreadItem {
                sender: "Jordan Lee".into(),
                sender_address: "jordan@partner.example".into(),
                subject: "Apollo Release rollout schedule".into(),
                mailbox: "INBOX".into(),
                date_iso: "2026-11-20T09:00:00Z".into(),
                count_30d: 2,
                snippet: "Can you confirm the Apollo Release target date 2026-12-10?".into(),
                direction: "inbound".into(),
                body: String::new(),
            }]),
            messages: Some(vec![MessageThreadItem {
                contact_name: "Jordan Lee".into(),
                handle: "+14155550123".into(),
                service: "WhatsApp".into(),
                is_group: false,
                message_count_30d: 4,
                last_message_iso: "2026-11-21T16:00:00Z".into(),
                recent_snippets: vec![
                    "[2026-11-21] Me: Replied on Apollo Release rollout — targeting 2026-12-18 now."
                        .into(),
                ],
            }]),
            ..DeviceContextSections::default()
        };

        let audit = DeterministicAudit::analyze(&sections);

        // 1. Cross-channel reply: inbound Mail on Nov 20 answered by outbound WhatsApp on Nov 21!
        let mail_dir = audit
            .thread_directions
            .iter()
            .find(|t| t.channel == "Mail" && t.counterparty.contains("Jordan"))
            .expect("Jordan Mail thread");
        assert_eq!(mail_dir.whose_move, "counterparty-owes-reply");
        assert_eq!(mail_dir.last_outbound_ref, "src:msg-001");

        // 2. Generalized entity-date conflict detected across Mail (2026-12-10) vs WhatsApp (2026-12-18)!
        assert!(
            audit
                .conflicts
                .iter()
                .any(|c| c.claim_a.contains("2026-12-10") && c.claim_b.contains("2026-12-18")),
            "expected generalized Apollo Release date conflict: {:?}",
            audit.conflicts
        );

        // 3. Stage 2 & Stage 3 provenance audit catches unbacked claims & verifies raw refs!
        let mut s2 = Stage2SortSummaryRecord {
            entities: vec![
                SortedEntityItem {
                    name: "Partner Co".into(),
                    source_refs: vec!["src:mail-001".into()],
                    ..SortedEntityItem::default()
                },
                SortedEntityItem {
                    name: "Hallucinated Corp".into(),
                    source_refs: vec!["src:mail-999".into()],
                    ..SortedEntityItem::default()
                },
            ],
            ..Stage2SortSummaryRecord::default()
        };
        audit.audit_stage2_sort(&mut s2);
        assert_eq!(s2.entities[0].provenance, "source-verified");
        assert_eq!(s2.entities[1].provenance, "inferred");
        assert!(s2.entities[1].source_refs.is_empty());

        let mut co = CompanyBlueprintRecord {
            company_profile: CompanyProfileRecord {
                name: "Northstar".into(),
                source_refs: vec!["src:profile".into()],
                ..CompanyProfileRecord::default()
            },
            org_gaps: vec![OrgGapRecord {
                title: "Unowned QA".into(),
                source_refs: Vec::new(),
                ..OrgGapRecord::default()
            }],
            relations: vec![DistilledRelationItem {
                subject: "Northstar".into(),
                predicate: "partner_of".into(),
                object_entity: "Partner Co".into(),
                source_refs: vec!["src:mail-001".into()],
                ..DistilledRelationItem::default()
            }],
            ..CompanyBlueprintRecord::default()
        };
        audit.audit_stage3_company(&mut co);
        assert_eq!(co.company_profile.provenance, "source-verified");
        assert_eq!(co.org_gaps[0].provenance, "inferred");
        assert_eq!(co.relations[0].provenance, "source-verified");

        // 4. Expanded imperative sanitizer catches ASAP & immediately phrasing.
        let cleaned = sanitize_imperative("Sign ASAP and reply immediately", false);
        assert!(!cleaned.to_ascii_lowercase().contains("sign asap"));
        assert!(!cleaned.to_ascii_lowercase().contains("reply immediately"));
    }

    fn letter(direction: &str, date: &str) -> MailThreadItem {
        MailThreadItem {
            sender: "Mira Hart".into(),
            subject: "Estuary survey".into(),
            direction: direction.into(),
            date_iso: date.into(),
            ..Default::default()
        }
    }

    const EARLY: &str = "2027-04-06T16:00:00+02:00";
    const LATE: &str = "2027-04-06T14:30:00Z";

    #[test]
    fn latest_mail_and_reply_flags_follow_instants_instead_of_input_order() {
        let mut old = letter("inbound", EARLY);
        old.mailbox = "Replied".into();
        let audit = DeterministicAudit::analyze(&DeviceContextSections {
            mail: Some(vec![
                letter("inbound", LATE),
                old,
                letter("outbound", "2027-04-06T14:15:00Z"),
                letter("outbound", EARLY),
                letter("outbound", "broken"),
            ]),
            ..Default::default()
        });
        let dir = &audit.thread_directions[0];
        assert_eq!(dir.last_inbound_ref, "src:mail-001");
        assert_eq!(dir.last_outbound_ref, "src:mail-003");
        assert_eq!(dir.whose_move, "principal-owes-reply");
    }

    #[test]
    fn a_reply_or_completion_needs_a_strictly_later_instant() {
        for (request, answer, later) in [
            (EARLY, LATE, true),
            (LATE, "2027-04-06T14:30:00.001Z", true),
            (LATE, EARLY, false),
            (EARLY, "2027-04-06T14:00:00Z", false),
            (EARLY, "2027-04-06T17:00:00", false),
            (EARLY, "2027-04-31T17:00:00Z", false),
            ("", LATE, false),
        ] {
            let mut mail = vec![letter("inbound", request), letter("outbound", answer)];
            let sections = |mail| DeviceContextSections {
                mail: Some(mail),
                ..Default::default()
            };
            let audit = DeterministicAudit::analyze(&sections(mail.clone()));
            let dir = &audit.thread_directions[0];
            let expected = if later {
                "counterparty-owes-reply"
            } else {
                "principal-owes-reply"
            };
            assert_eq!(dir.whose_move, expected, "{dir:?}");

            mail[0].body = "Please sign the survey agreement.".into();
            mail[1].body = "All parties have signed the survey agreement.".into();
            let audit = DeterministicAudit::analyze(&sections(mail));
            assert_eq!(audit.closed_refs.contains("src:mail-001"), later);
            assert_eq!(audit.thread_directions[0].closed, later);
        }
    }

    #[test]
    fn a_previous_confirmation_cannot_close_a_newer_request_in_the_same_thread() {
        let mut first = letter("inbound", "2027-04-06T13:00:00Z");
        first.body = "Please sign the survey agreement.".into();
        let mut signed = letter("outbound", EARLY);
        signed.body = "All parties have signed the survey agreement.".into();
        let mut next = letter("inbound", LATE);
        next.body = "Please sign the survey addendum.".into();
        let audit = DeterministicAudit::analyze(&DeviceContextSections {
            mail: Some(vec![first, next, signed]),
            ..Default::default()
        });
        assert!(audit.closed_refs.contains("src:mail-001"));
        assert_eq!(
            audit.thread_directions[0].whose_move,
            "principal-owes-reply"
        );
        assert!(
            audit
                .matches_closed(
                    &["src:mail-002".into()],
                    "Estuary survey",
                    "Sign the addendum"
                )
                .is_none()
        );
    }

    #[test]
    fn cross_channel_replies_select_the_newest_valid_message() {
        use tilo_actions::remote::person_device_context::MessageThreadItem;

        let message = |date: &str| MessageThreadItem {
            contact_name: "Mira Hart".into(),
            service: "Messages".into(),
            last_message_iso: date.into(),
            recent_snippets: vec!["Me: Here is the estuary survey.".into()],
            ..Default::default()
        };
        let mut sections = DeviceContextSections {
            mail: Some(vec![letter("inbound", EARLY)]),
            ..Default::default()
        };
        let mut replies = vec![
            message("invalid"),
            message("2027-04-06T14:00:00Z"),
            message("2027-04-06T16:59:00+03:00"),
        ];
        let direction = |sections: &DeviceContextSections| {
            DeterministicAudit::analyze(sections)
                .thread_directions
                .into_iter()
                .find(|dir| dir.channel == "Mail")
                .unwrap()
        };
        let mut mixed = message(LATE);
        mixed
            .recent_snippets
            .insert(0, "Me: Lunch is ready.".into());
        sections.messages = Some(vec![mixed]);
        assert_eq!(direction(&sections).whose_move, "principal-owes-reply");
        sections.messages = Some(replies.clone());
        assert_eq!(direction(&sections).whose_move, "principal-owes-reply");
        replies.extend([
            message("2027-04-06T14:15:00Z"),
            message(LATE),
            message("2027-04-06T16:30:00+02:00"),
        ]);
        sections.messages = Some(replies);
        let dir = direction(&sections);
        assert_eq!(dir.whose_move, "counterparty-owes-reply");
        assert_eq!(dir.last_outbound_ref, "src:msg-005");
        assert_eq!(dir.last_outbound_iso, LATE);
    }
}
