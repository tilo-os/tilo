//! Check what the approved review can see and which results are grounded.

use super::evidence::ground;
use super::*;
use serde_json::json;
use tilo_actions::remote::person_device_context::{
    AiChatCandidateItem, AppUsageItem, AppsData, BrowsingData, CalendarData, CalendarEventItem,
    ContactItem, DevAuthBinding, DeviceContextSections, FileProjectItem, MailThreadItem,
    MessageThreadItem, NoteItem, NoteOrigin, ProfileData, ReminderItem, WebPageItem,
};

const OMIT: &str = "field-outside-the-projection";
const SOL: &str = "gpt-6.2-sol";
fn saved() -> DeviceContextSections {
    DeviceContextSections {
        profile: Some(ProfileData {
            full_name: "Arden Kite".into(),
            job_title: "Textile designer".into(),
            timezone: "Europe/Berlin".into(),
            languages: vec!["Cymraeg".into()],
            emails: vec![OMIT.into()],
            wallet_signals: vec![OMIT.into()],
            dev_auth: vec![DevAuthBinding {
                vault_ref: OMIT.into(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        contacts: Some(vec![
            ContactItem {
                name: OMIT.into(),
                ..Default::default()
            },
            ContactItem {
                is_me: true,
                organization: OMIT.into(),
                ..Default::default()
            },
        ]),
        calendar: Some(CalendarData {
            events: ["2020-01-02T11:30:00Z", "2020-01-09T11:30:00Z"]
                .map(|start| CalendarEventItem {
                    title: "Weaving circle".into(),
                    start_iso: start.into(),
                    recurring: true,
                    attendees: vec![OMIT.into()],
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        }),
        reminders: Some(vec![
            ReminderItem {
                title: OMIT.into(),
                completed: true,
                ..Default::default()
            },
            ReminderItem {
                title: "Review dye samples".into(),
                due_iso: "2020-01-14".into(),
                ..Default::default()
            },
        ]),
        notes: Some(vec![NoteItem {
            origin: Some(NoteOrigin::AppleNotes),
            modified_iso: "2020-01-03T11:00:00Z".into(),
            title: "Indigo pattern".into(),
            excerpt: "I keep spare thread in the sample drawer.".into(),
            ..Default::default()
        }]),
        messages: Some(vec![MessageThreadItem {
            handle: OMIT.into(),
            message_count_30d: 42,
            recent_snippets: vec![OMIT.into()],
            ..Default::default()
        }]),
        mail: Some(
            ["sent", "inbound", ""]
                .map(|d| MailThreadItem {
                    body: OMIT.into(),
                    sender: OMIT.into(),
                    subject: OMIT.into(),
                    direction: d.into(),
                    ..Default::default()
                })
                .to_vec(),
        ),
        browsing: Some(BrowsingData {
            recent_pages: vec![WebPageItem {
                path: OMIT.into(),
                ..Default::default()
            }],
            ..Default::default()
        }),
        files: Some(vec![FileProjectItem {
            name: "Pattern archive".into(),
            stack: vec!["Kotlin".into()],
            local_path: OMIT.into(),
            remote_url: OMIT.into(),
            ..Default::default()
        }]),
        apps: Some(AppsData {
            apps: vec![AppUsageItem {
                name: "Loom".into(),
                minutes_30d: 235,
                ..Default::default()
            }],
            ..Default::default()
        }),
        ai_chats: Some(vec![AiChatCandidateItem {
            full_text: OMIT.into(),
            ..Default::default()
        }]),
    }
}

#[test]
fn only_enabled_profile_evidence_reaches_the_audit_and_critique() {
    let mut raw = saved();
    for excerpt in [
        "Recovery code: ",
        "Forwarded message from: ",
        "Printed at /",
        "Contact me at a@",
        "A quote “",
    ] {
        raw.notes.as_mut().unwrap().push(NoteItem {
            origin: Some(NoteOrigin::AppleNotes),
            modified_iso: "2020-01-03T11:00:00Z".into(),
            title: "Notes".into(),
            excerpt: format!("{excerpt}{OMIT}"),
            ..Default::default()
        });
    }
    let prepared = Prepared::new(&raw, observed(), None).unwrap();
    let (_, master) = prepared
        .shards
        .people_input
        .split_once("## Verified Knowledge Graph Entity Master")
        .unwrap();
    assert!(master.contains("**Arden Kite**"));
    assert!(!master.contains(OMIT));
    let audit = DeterministicAudit::analyze(&prepared.evidence);
    let mut draft = DistillOutput::default();
    audit.audit_distill_output(&mut draft);
    let mut plan = handoff::Input::from(String::new());
    plan.append_ceo(&draft);
    for input in [
        prepared.base.as_str(),
        &prepared.shards.projects_input,
        &prepared.shards.people_input,
        &prepared.shards.goals_input,
        &plan,
    ] {
        assert!(!input.contains(OMIT));
    }
    for marker in [
        "Arden Kite",
        "Europe/Berlin",
        "Weaving circle",
        "Review dye samples",
        "Indigo pattern",
        "42 messages",
        "3 mail records",
        "Pattern archive",
        "Kotlin",
        "Loom",
    ] {
        assert!(prepared.base.contains(marker), "{marker}");
    }
}
#[test]
fn no_unpriced_overflow_or_expired_call_and_no_larger_output_than_declared() {
    let mut model = ModelDescriptor::new(SOL);
    model.max_output_tokens = Some(256);
    model.context_window = Some(4096);
    let (output, timeout, _) = limits(&model, None, 100, 725).unwrap();
    assert_eq!((output, timeout), (256, Duration::from_millis(725)));
    assert_eq!(limits(&model, None, 100, 0), Err(AnalysisHold::Expired));
    assert_eq!(
        limits(&model, None, usize::MAX, 725),
        Err(AnalysisHold::Incomplete)
    );
    let mut s = saved();
    s.notes.as_mut().unwrap()[0].excerpt = "We wrote the report. ".repeat(60);
    s.notes = Some(vec![s.notes.unwrap().remove(0); 7]);
    assert!(matches!(
        Prepared::new(&s, observed(), None).and_then(|p| p.estimate(&model)),
        Err(AnalysisHold::Incomplete)
    ));
    assert_eq!(
        limits(&ModelDescriptor::new("gemini-unlisted"), None, 1, 100),
        Err(AnalysisHold::Budget)
    );
    assert_eq!(
        limits(&ModelDescriptor::new("unlisted"), None, 1, 100),
        Err(AnalysisHold::Budget)
    );
}

#[test]
fn route_and_daily_limit_must_still_match_after_spend() {
    let finite = AnalysisDayLimit::from_setting(Some(2_000_000)).unwrap();
    let scope = AnalysisScope {
        assistant: "a".into(),
        activation: "v".into(),
        route: "b".into(),
        model: "model".into(),
        destination: "origin".into(),
        day_limit_micros: finite,
    };
    let options = SnapshotOptions {
        route: scope.route.clone(),
        model: scope.model.clone(),
        destination: scope.destination.clone(),
        vision: false,
    };
    assert_eq!(check(&scope, &options, finite), Ok(()));
    for amount in [None, Some(1), Some(1_999_999), Some(2_000_001)] {
        let cap = AnalysisDayLimit::from_setting(amount).unwrap();
        assert_eq!(check(&scope, &options, cap), Err(AnalysisHold::Changed));
    }
    for field in ["route", "model", "destination"] {
        let mut value = json!(&options);
        value[field] = json!("different");
        assert_eq!(
            check(&scope, &serde_json::from_value(value).unwrap(), finite),
            Err(AnalysisHold::Changed)
        );
    }
}

fn observed() -> i64 {
    "2020-01-10T11:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond()
}
#[test]
fn volume_cannot_turn_locale_or_other_speakers_into_personal_evidence() {
    let mut s = DeviceContextSections {
        profile: Some(ProfileData {
            locale: "fr-CA".into(),
            ..Default::default()
        }),
        contacts: Some(vec![
            ContactItem {
                job_title: "Guide".into(),
                ..Default::default()
            };
            2000
        ]),
        mail: Some(vec![
            MailThreadItem {
                direction: "inbound".into(),
                subject: "I will call".into(),
                ..Default::default()
            };
            8000
        ]),
        ..Default::default()
    };
    assert!(matches!(
        Prepared::new(&s, observed(), None),
        Err(AnalysisHold::Incomplete)
    ));
    s.files = saved().files;
    assert!(
        !Prepared::new(&s, observed(), None)
            .unwrap()
            .base
            .contains("I will call")
    );
}

#[test]
fn the_critical_review_must_agree_with_the_source_property() {
    let sections = evidence::approved(&saved(), observed()).unwrap();
    let model = |tool: &str| {
        serde_json::from_value::<DistillOutput>(json!({
        "lifeSummary":"A new program [src:file-001]",
        "facts":[{"text":"I won the design prize","source":"[src:file-001]"}],
        "relations":[{"subject":"Pattern archive","predicate":"uses_tool","objectEntity":tool,"sourceRefs":["src:file-001"]}]
    })).unwrap()
    };
    for (a, b) in [("Python", "Python"), ("Kotlin", "Python")] {
        assert_eq!(
            ground(&sections, &model(a), &mut model(b)),
            Err(AnalysisHold::Incomplete)
        );
    }
    let mut review = model("Kotlin");
    ground(&sections, &model("Kotlin"), &mut review).unwrap();
    assert_eq!(review.facts.len(), 1);
    assert_eq!(review.facts[0].text, "Pattern archive uses Kotlin.");
    assert!(
        review
            .life_summary
            .contains("Pattern archive uses Kotlin. [src:file-001]")
    );
    assert!(!review.life_summary.contains("prize"));
}

#[test]
fn a_long_note_and_recurring_calendar_entry_yield_independently_checkable_properties() {
    const STATEMENT: &str = "I teach evening workshops in the west annex of Willow Mill.";
    let mut raw = saved();
    raw.notes = Some(vec![NoteItem {
        title: "Meeting notes".into(),
        origin: Some(NoteOrigin::AppleNotes),
        folder: "Private cabinet".into(),
        excerpt: format!(
            "{} {STATEMENT} Printed maps leave out the covered entrance.",
            "工房の織機を点検しました。 ".repeat(87)
        ),
        modified_iso: "2019-06-07T10:00:00Z".into(),
    }]);
    let prepared = Prepared::new(&raw, observed(), None).unwrap();
    assert!(prepared.base.len() > 3000);
    let model = |quote: &str, claim: &str| {
        serde_json::from_value::<DistillOutput>(json!({
            "lifeSummary":"Workshops [src:note-001]\nWeaving [src:cal-002]",
            "facts":[{"text":quote,"source":"[src:note-001]","value":"west annex of Willow Mill"},
                {"text":claim,"source":"[src:cal-002]","value":"Weaving circle"}]
        }))
        .unwrap()
    };
    let draft = model(STATEMENT, "A weaving group meets here.");
    let mut review = model(STATEMENT, "This is a recurring calendar event.");
    // The model selected two occurrences of the same recurring event.
    let mut again = model(STATEMENT, "Recurring").facts.remove(1);
    again.source = "[src:cal-001]".into();
    review.facts.push(again);
    ground(&prepared.evidence, &draft, &mut review).unwrap();
    assert!(review.life_summary.contains("author unknown"));
    assert_eq!(review.facts.len(), 2);
    assert!(review.life_summary.contains("2 entries"));
    assert!(!review.life_summary.contains("meets here"));
    assert!(!review.life_summary.contains("Printed maps"));
    assert!(!prepared.base.contains("Private cabinet"));
    let fact = &review.facts[0];
    let selected =
        super::super::sources::scoped_observations("studio", &prepared.evidence, &raw, fact)
            .unwrap();
    let ordinary = super::super::sources::observations("studio", &raw, fact).unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].text.as_deref(), Some(STATEMENT));
    assert_eq!(selected[0].observation.key, ordinary[0].observation.key);
    assert!(prepared.base.contains(STATEMENT));
    let mut fabricated = model("I own the west annex of Willow Mill.", "");
    fabricated.facts.truncate(1);
    assert_eq!(
        ground(&prepared.evidence, &draft, &mut fabricated),
        Err(AnalysisHold::Incomplete)
    );
}

#[test]
fn the_critique_can_supply_ordinary_cited_facts_without_a_summary_or_value_slot() {
    for (excerpt, text, source, expected) in [
        (
            "My favourite podcast is 99% Invisible.",
            "My favourite podcast is 99% Invisible",
            "Notes [src:note-001]",
            "My favourite podcast is 99% Invisible.",
        ),
        (
            "I keep the bicycle keys in a side pocket. The bicycle keys have a blue tag.",
            "I keep the bicycle keys in a side pocket.",
            "Workshop list (src:note-001)",
            "I keep the bicycle keys in a side pocket.",
        ),
        (
            "For labels I usually buy 2.5 mm tape",
            "For labels I usually buy 2.5 mm tape.",
            "[src:note-001]",
            "For labels I usually buy 2.5 mm tape",
        ),
        (
            "La radio est dans le placard !",
            "La radio est dans le placard !",
            "Notes [SRC:NOTE-001]",
            "La radio est dans le placard !",
        ),
    ] {
        let sections = DeviceContextSections {
            notes: Some(vec![NoteItem {
                origin: Some(NoteOrigin::AppleNotes),
                modified_iso: "2020-01-03T11:00:00Z".into(),
                title: "Personal notes".into(),
                excerpt: excerpt.into(),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let approved = Prepared::new(&sections, observed(), None).unwrap().evidence;
        let mut review: DistillOutput =
            serde_json::from_value(json!({"facts":[{"text":text,"source":source}]})).unwrap();
        let audit = DeterministicAudit::analyze(&approved);
        audit.audit_distill_output(&mut review);
        ground(&approved, &DistillOutput::default(), &mut review).unwrap();
        assert_eq!(review.facts.len(), 1);
        assert_eq!(review.facts[0].text, expected);
        assert_eq!(review.facts[0].source, "[src:note-001]");
        assert!(
            review
                .life_summary
                .contains(&format!("{expected} [src:note-001]"))
        );
    }
}

#[test]
fn a_citation_cannot_resolve_missing_competing_or_conditional_evidence() {
    for (excerpt, claim, source) in [
        (
            "The press is in the yard. The press is in the studio.",
            "The press is in the yard.",
            "[src:note-001]",
        ),
        (
            "If we move, the press is in the studio.",
            "The press is in the studio.",
            "[src:note-001]",
        ),
        (
            "The press is in the studio?",
            "The press is in the studio.",
            "[src:note-001]",
        ),
        (
            "The press is in the studio.",
            "The press is in the studio.",
            "[src:note-002]",
        ),
        (
            "The press is in the studio.",
            "The press is in the studio.",
            "[src:note-001] [src:file-001]",
        ),
        (
            "The press is 2.5 metres wide.",
            "The press is 2.",
            "Notes [src:note-001]",
        ),
        (
            "The press is in the studio.",
            "The press is in the kitchen.",
            "Notes [src:note-001]",
        ),
    ] {
        let sections = DeviceContextSections {
            notes: Some(vec![NoteItem {
                origin: Some(NoteOrigin::AppleNotes),
                modified_iso: "2020-01-03T11:00:00Z".into(),
                title: "Personal notes".into(),
                excerpt: excerpt.into(),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let mut review: DistillOutput =
            serde_json::from_value(json!({"facts":[{"text":claim,"source":source}]})).unwrap();
        assert_eq!(
            ground(&sections, &DistillOutput::default(), &mut review),
            Err(AnalysisHold::Incomplete)
        );
    }
    let timed = "2020-01-03T11:00:00Z";
    for (date, excerpt) in [
        (timed, ""),
        (timed, "   "),
        (timed, "!!!"),
        (timed, "The assignment is unconfirmed."),
        (timed, "Quoted from Lin: I prefer early meetings."),
        ("2020-01-03", "The press is in the yard."),
    ] {
        let sections = DeviceContextSections {
            notes: Some(vec![NoteItem {
                origin: Some(NoteOrigin::AppleNotes),
                modified_iso: date.into(),
                title: "Personal notes".into(),
                excerpt: excerpt.into(),
                ..Default::default()
            }]),
            ..Default::default()
        };
        assert!(matches!(
            Prepared::new(&sections, observed(), None),
            Err(AnalysisHold::Incomplete)
        ));
    }
}

#[test]
fn no_review_from_sensitive_or_future_notes_and_zero_minute_app_guesses() {
    let mut s = DeviceContextSections {
        apps: Some(AppsData {
            apps: vec![AppUsageItem {
                name: "Loom".into(),
                minutes_30d: 0,
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(matches!(
        Prepared::new(&s, observed(), None),
        Err(AnalysisHold::Incomplete)
    ));
    let mut notes = Vec::new();
    for folder in [
        "Notes",
        "Workshop",
        "AI Activity",
        "Screenshots & Receipts",
        "Voice Memos",
        "Wispr Flow Meetings",
    ] {
        notes.push(NoteItem {
            title: "Workshop".into(),
            folder: folder.into(),
            modified_iso: "2020-01-02T09:00:00Z".into(),
            excerpt: format!("Recovery code: {OMIT}"),
            ..Default::default()
        });
    }
    notes.push(NoteItem {
        origin: Some(NoteOrigin::AppleNotes),
        modified_iso: "2020-04-04T22:00:00Z".into(),
        excerpt: format!("The wrapping paper is in the {OMIT} drawer."),
        ..notes[0].clone()
    });
    s.notes = Some(notes);
    assert!(matches!(
        Prepared::new(&s, observed(), None),
        Err(AnalysisHold::Incomplete)
    ));
    let line = "Proof sheets are stored in the violet drawer.";
    let rows = s.notes.as_mut().unwrap();
    rows.push(NoteItem {
        origin: Some(NoteOrigin::AppleNotes),
        excerpt: line.into(),
        ..rows[0].clone()
    });
    let prepared = Prepared::new(&s, observed(), None).unwrap();
    for text in [
        &prepared.base,
        &prepared.shards.projects_input,
        &prepared.shards.people_input,
        &prepared.shards.goals_input,
    ] {
        assert!(!text.contains(OMIT));
    }
    let mut critique: DistillOutput = serde_json::from_value(json!({"facts":[
        {"text":line,"source":"Notes [src:note-001]"},
        {"text":line,"source":"Notes [src:note-008]"},
        {"text":"I prefer violet.","source":"[src:note-008]"},
        {"text":"Uses Loom.","value":"Loom","source":"[src:apps]"}
    ]}))
    .unwrap();
    ground(&prepared.evidence, &DistillOutput::default(), &mut critique).unwrap();
    assert_eq!(critique.facts.len(), 1);
    assert_eq!(critique.facts[0].text, line);
    assert_eq!(critique.facts[0].source, "[src:note-008]");
    assert!(!critique.life_summary.contains("prefer"));
}

#[test]
fn approved_mixed_documents_keep_their_slots_and_cannot_update_an_apple_note() {
    use super::super::sources;
    let quote = "The bindery shelf is in the west annex.";
    let mut row = NoteItem {
        title: "Minutes".into(),
        folder: "Workshop".into(),
        excerpt: quote.into(),
        modified_iso: "2020-01-03T11:00:00Z".into(),
        ..Default::default()
    };
    let mut rows = vec![NoteItem::default(); 251];
    rows[0] = NoteItem {
        excerpt: format!("Password: {OMIT}"),
        ..row.clone()
    };
    rows[1] = NoteItem {
        excerpt: "I manage the evening shift.".into(),
        ..row.clone()
    };
    rows[249] = row.clone();
    rows[250] = NoteItem {
        excerpt: format!("Outside {OMIT}."),
        ..row.clone()
    };
    let raw = DeviceContextSections {
        notes: Some(rows),
        ..Default::default()
    };
    let p = Prepared::new(&raw, observed(), None).unwrap();
    let label = "Mixed Notes excerpt (origin and author unknown)";
    assert!(p.base.contains(&format!("[src:note-250] {label}")));
    assert!(p.base.contains("I manage the evening shift."));
    assert!(p.base.contains(quote));
    assert!(!p.base.contains(OMIT));
    assert_eq!(
        p.evidence.note_slots().map(|(i, _)| i).collect::<Vec<_>>(),
        [1, 249]
    );
    let mut review: DistillOutput = serde_json::from_value(json!({"facts":[
        {"text":"You manage the evening shift.", "source":"[src:note-002]"},
        {"text":quote, "source":"Owner says [src:note-250]", "value":"in the west annex"}
    ]}))
    .unwrap();
    ground(&p.evidence, &DistillOutput::default(), &mut review).unwrap();
    assert!(review.life_summary.contains(label));
    assert!(!review.life_summary.contains("shift"));
    assert_eq!(review.facts.len(), 1);
    let fact = &review.facts[0];
    assert_eq!(fact.text, quote);
    assert_eq!(fact.source, "[src:note-250]");
    assert!(sources::scoped_observations("studio", &p.evidence, &raw, fact).is_none());
    let mut citation = fact.source.clone();
    sources::attribute_document(&p.evidence, &mut citation);
    assert_eq!(citation, format!("{label} [src:note-250]"));
    row.origin = Some(NoteOrigin::AppleNotes);
    let direct = DeviceContextSections {
        notes: Some(vec![row]),
        ..Default::default()
    };
    let mut fact = review.facts.remove(0);
    fact.source = "[src:note-001]".into();
    assert_eq!(
        sources::observations("studio", &direct, &fact)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn full_review_prices_the_complete_saved_projection_before_any_request() {
    let mut model = ModelDescriptor::new(SOL);
    model.context_window = Some(128_000);
    model.max_output_tokens = Some(16_384);
    let mut raw = saved();
    let mut row = raw.notes.take().unwrap().remove(0);
    row.origin = None;
    for (lines, affordable) in [(12, true), (20, false)] {
        raw.notes = Some(
            (1..=250)
                .map(|i| NoteItem {
                    title: format!("Workshop {i}"),
                    excerpt:
                        "The press operator recorded grain direction and thickness for each sheet. "
                            .repeat(lines),
                    ..row.clone()
                })
                .collect(),
        );
        let prepared = Prepared::new(&raw, observed(), None).unwrap();
        assert_eq!(prepared.evidence.note_slots().count(), 250);
        let prices = prepared.estimate(&model).unwrap();
        assert_eq!(prices.len(), 7);
        let mut total = 0_u64;
        for (i, (size, tokens)) in prices.into_iter().enumerate() {
            if i >= 2 {
                assert!(size > 200_000);
            }
            assert_eq!(tokens, 16_384);
            let amount = tilo_model_gateway::pricing::estimated_max_cost_micros(
                SOL,
                estimated_text_tokens(size),
                u64::from(tokens),
            )
            .unwrap();
            total = total.checked_add(amount).unwrap();
        }
        assert_eq!(total <= 2_000_000, affordable, "{total}");
    }
}

#[test]
fn the_profile_budget_counts_both_messages_including_utf8_and_framing() {
    let model = ModelDescriptor::new(SOL);
    let system = format!(
        "{}{}\n\n{SAVED}",
        prompts::CRITICAL_REVIEW_SYSTEM_PROMPT,
        ground_instructions()
    );
    let bytes = handoff::capacity(&model, 16_384, system.len());
    assert_eq!(bytes + system.len(), 411_648);
    let instructions = system.len() - SAVED.len() - 2;
    assert_eq!(
        limits(&model, None, bytes + instructions, 725).unwrap().2,
        411_648
    );
    assert_eq!(
        limits(&model, None, bytes + instructions + 1, 725),
        Err(AnalysisHold::Incomplete)
    );
    let raw = "a".repeat(bytes - "歌".len()) + "歌";
    let at_limit = handoff::Input::from(raw.clone());
    let linked = tilo_person_services::model_answers::Linked {
        provider: "Fixture".into(),
        provider_id: "fixture".into(),
        protocol: tilo_person_services::model_answers::ProviderProtocol::OpenAiCompatible,
        model,
    };
    assert_eq!(
        at_limit.ordinary(
            Some(7),
            &tilo_person_services::model_answers::UploadRoute {
                linked,
                output_limit: Some(16_384),
                profile_limits: None
            },
            128_000,
            system.len()
        ),
        Some((raw.clone(), 128_000))
    );
    assert_eq!(
        handoff::Input::from(raw + "!").fit(7, bytes),
        Err(AnalysisHold::Incomplete)
    );
}

#[test]
fn full_profile_ceiling_is_not_the_conversation_preview_or_an_output_target() {
    let model = ModelDescriptor::new(SOL);
    let direct = ProfileLimits {
        context: 1_050_000,
        input: 922_000,
        output: 128_000,
    };
    for output in [128_000, 4096] {
        let limits = ProfileLimits { output, ..direct };
        let all = (922_000 - 512) * 4;
        assert_eq!(handoff::profile_capacity(limits, output, 0), all);
        assert_eq!(handoff::profile_output(limits, all as u64), Ok(output));
        assert_eq!(
            handoff::profile_output(limits, all as u64 + 1),
            Err(AnalysisHold::Incomplete)
        );
    }
    let small = ProfileLimits {
        context: 64_000,
        ..direct
    };
    assert_eq!(handoff::profile_output(small, 200_000), Ok(13_488));
    let prepared = Prepared::new(&saved(), observed(), Some(direct)).unwrap();
    let sizes = prepared.estimate(&model).unwrap();
    let mut calls = quotes(&model, &sizes);
    allocate(&mut calls, None).unwrap();
    assert_eq!(calls.len(), 7);
    assert!(calls.iter().all(|q| q.output == 128_000));
    let cost = |calls: &[Quote], more: u32| {
        calls
            .iter()
            .map(|q| q.cost(q.body, q.output + more).unwrap())
            .sum::<u64>()
    };
    allocate(&mut calls, Some(2_000_000)).unwrap();
    assert!(cost(&calls, 0) <= 2_000_000 && cost(&calls, 1) > 2_000_000);
    assert_eq!(allocate(&mut calls, Some(0)), Err(AnalysisHold::Budget));
}

#[test]
fn full_request_moves_to_long_context_pricing_at_the_first_extra_byte() {
    let mut calls = [
        Quote::saved(SOL, 1_088_000, 128_000),
        Quote::saved(SOL, 1_088_001, 128_000),
    ];
    assert_eq!(calls[0].cost(calls[0].body, 128_000), Some(1_824_000));
    assert_eq!(calls[1].cost(calls[1].body, 128_000), Some(3_008_004));
    allocate(&mut calls, Some(4_832_003)).unwrap();
    assert!(calls.iter().all(|q| q.output == 127_999));
}

fn wide_saved_sections() -> DeviceContextSections {
    let label = |i: usize, n: usize| format!("Visit {i} {} end {i}", "ö".repeat(n));
    let stamped = saved().notes.unwrap().remove(0);
    let sections = DeviceContextSections {
        notes: Some(
            (0..250)
                .map(|i| NoteItem {
                    title: format!("Archive {i}"),
                    excerpt: format!("The loom is in the north workshop. {}.", label(i, 640)),
                    ..stamped.clone()
                })
                .collect(),
        ),
        files: Some(
            (0..150)
                .map(|i| FileProjectItem {
                    name: label(i, 1_120),
                    ..Default::default()
                })
                .collect(),
        ),
        reminders: Some(
            (0..200)
                .map(|i| ReminderItem {
                    title: label(i, 830),
                    ..Default::default()
                })
                .collect(),
        ),
        calendar: Some(CalendarData {
            events: (0..300)
                .map(|i| CalendarEventItem {
                    title: label(i, 510),
                    recurring: true,
                    start_iso: "2024-06-08T10:00:00Z".into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }),
        apps: Some(AppsData {
            apps: (0..120)
                .map(|i| AppUsageItem {
                    name: label(i, 1_270),
                    minutes_30d: 40,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }),
        ..Default::default()
    };
    for part in serde_json::to_value(&sections)
        .unwrap()
        .as_object()
        .unwrap()
        .values()
    {
        assert!(part.to_string().len() < 384 * 1024);
    }
    sections
}

#[test]
fn saved_wide_window() {
    use tilo_actions::remote::person_device_context::{
        SortedGoalSeedItem, Stage2SortSummaryRecord,
    };
    let mut model = ModelDescriptor::new(SOL);
    model.context_window = Some(1_050_000);
    let raw = wide_saved_sections();
    let direct = Some(ProfileLimits {
        context: 1_050_000,
        input: 922_000,
        output: 128_000,
    });
    let all = Prepared::new(&raw, observed(), direct).unwrap();
    let bounded = Prepared::new(&raw, observed(), None).unwrap();
    let counts = evidence::coverage(&raw);
    assert!(all.base.strip_suffix(&counts).unwrap().len() > 1_600 * 1024);
    assert!(bounded.base.strip_suffix(&counts).unwrap().len() <= 1_600 * 1024);
    let charges = bounded.estimate(&model).unwrap();
    let full = all.estimate(&model).unwrap();
    assert_eq!(charges.len(), 7);
    for (i, full_input, input) in [
        (
            1,
            &all.shards.projects_input,
            &bounded.shards.projects_input,
        ),
        (2, &all.shards.goals_input, &bounded.shards.goals_input),
    ] {
        assert!(full_input.len() > 450 * 1024 && input.len() <= 450 * 1024);
        assert!(input.contains("Partial coverage"));
        assert_eq!(
            full[i].0 - charges[i].0,
            (full_input.len() - input.len()) as u64
        );
        assert_eq!((full[i].1, charges[i].1), (128_000, 16_384));
    }
    let mut skipped = None;
    for (i, note) in all.evidence.note_slots() {
        let id = format!("src:note-{:03}", i + 1);
        let tag = format!("[{id}]");
        let goals = &bounded.shards.goals_input;
        assert!(all.base.contains(&note.excerpt) && all.shards.goals_input.contains(&note.excerpt));
        assert_eq!(goals.contains(&tag), goals.contains(&note.excerpt));
        assert_eq!(
            bounded.audit.is_valid_ref(&id),
            bounded.base.contains(&note.excerpt)
        );
        if !goals.contains(&tag) && bounded.audit.is_valid_ref(&id) {
            skipped = Some(id);
        }
    }
    // A guessed classification cannot be verified by a later, wider stage.
    let mut sort = Stage2SortSummaryRecord {
        sorted_goals: vec![SortedGoalSeedItem {
            source_refs: vec![skipped.unwrap()],
            ..Default::default()
        }],
        ..Default::default()
    };
    bounded.shards.omitted.restrict(&mut sort);
    assert!(sort.sorted_goals.is_empty());
    assert!(bounded.shards.goals_input.contains("[src:note-250]"));
    assert!(bounded.base.contains("[src:note-250]"));
    let small = saved();
    let ordinary = Prepared::new(&small, observed(), None).unwrap();
    let official = Prepared::new(&small, observed(), direct).unwrap();
    assert_eq!(ordinary.base, official.base);
    assert_eq!(
        ordinary.shards.people_input.as_str(),
        official.shards.people_input.as_str()
    );
    assert_eq!(
        ordinary.shards.goals_input.as_str(),
        official.shards.goals_input.as_str()
    );
    assert_eq!(
        ordinary.shards.projects_input.as_str(),
        official.shards.projects_input.as_str()
    );
}
