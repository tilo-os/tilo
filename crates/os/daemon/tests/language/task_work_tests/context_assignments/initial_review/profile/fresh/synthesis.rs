//! Follow the same mixed scan from the paired-device action to each actual
//! provider request. Neither a raw passage nor a plan can supply the master.
use super::*;

const STUDIO: &str = "Rae North advises Kite Studio.";
const MAKER: &str = "Rae West designed the paper exhibit.";
const RECEIPT: &str = "Board meeting 2026-12-27";
const MEETING: &str = "Board meeting 2026-12-29";
const OCR_DATE: &str = "Paid 12/24/2026";
const REPORTED: &str = "Quoted from Lin: I prefer early meetings.";
const SORT: &str = "=== STAGE 2 OUTPUT: AUDITED SORTED & LABELED UNIVERSE";

fn mixed_scan() -> Value {
    scan(
        &["notes", "profile"],
        &json!({
            "profile":{"fullName":"Jo Wren","jobTitle":"Designer","organization":"Boxwood Press"},
            "notes":[
                {"title":"Paper","folder":"Drafts","modifiedIso":"2025-01-06T12:00:00Z","origin":"appleNotes","excerpt":LINE},
                {"title":"Pattern","folder":"Archive","modifiedIso":"2025-01-05T12:00:00Z","excerpt":STUDIO},
                {"title":"Receipt","folder":"Screenshots & Receipts (Downloads)","modifiedIso":"2025-01-04T12:00:00Z","excerpt":RECEIPT},
                {"title":"Prototype","folder":"Voice Memos","modifiedIso":"2025-01-03T12:00:00Z","excerpt":format!("Voice memo (42s): {MAKER}")},
                {"title":"Card","folder":"Granola Meetings","modifiedIso":"2025-01-02T12:00:00Z","excerpt":MEETING},
                {"title":"Paid","folder":"Screenshots & Receipts","modifiedIso":"2025-01-01T12:00:00Z","excerpt":OCR_DATE},
                {"title":"Interview","origin":"appleNotes","modifiedIso":"2024-12-31T12:00:00Z","excerpt":REPORTED}
            ]
        }),
    )
}

fn scripted_graph() -> Value {
    json!({
        "organizations":[{"canonicalName":"Kite Studio","sourceRefs":["src:note-002"]}],
        "people":[
            {"canonicalName":"Rae North","sourceRefs":["src:note-002"]},
            {"canonicalName":"Rae West","organization":"Invented Employer","sourceRefs":["src:note-004"]},
            {"canonicalName":"Missing Person","sourceRefs":["src:mail-001"]}
        ],
        "relations":[
            {"subject":"Rae North","subjectKind":"person","predicate":"advises",
                "object":"Kite Studio","objectKind":"organization","epistemic":"observed",
                "confidence":"high","evidence":STUDIO,"sourceRefs":["src:note-002"]},
            {"subject":"Rae North","predicate":"works_at","object":"Kite Studio","sourceRefs":["src:note-002"]}
        ],
        "tensions":[{"kind":"hidden-risk","title":"Meeting schedule uncertain",
            "detail":"The receipt and meeting notes disagree on the date.",
            "sourceRefs":["src:note-003","src:note-005"]}]
    })
}

fn check_notes(input: &str) {
    let mut rest = input;
    for (index, passage) in [LINE, STUDIO, RECEIPT, MAKER, MEETING, OCR_DATE, REPORTED]
        .into_iter()
        .enumerate()
    {
        let citation = format!("[src:note-{:03}]", index.saturating_add(1));
        let (_, tail) = rest
            .split_once(&citation)
            .expect("missing or reordered note");
        assert!(tail.lines().next().unwrap().contains(passage));
        rest = tail;
    }
}

fn check_planning(input: &str) {
    let (before_sort, _) = input.split_once(SORT).unwrap();
    let (raw, master) = before_sort
        .split_once("## Tier-1 Mastered Knowledge Graph")
        .unwrap();
    check_notes(raw);
    assert!(master.contains("'Rae' -> Rae North vs. Rae West"));
    assert!(master.contains("Rae North `advises` Kite Studio [src:note-002]"));
    assert!(!master.contains("Invented Employer") && !master.contains("`works_at`"));
    assert!(master.contains("[Hidden Risk] **Meeting schedule uncertain**"));
    // The model did not return this second, independently audited conflict.
    let conflict = master
        .lines()
        .find(|line| line.contains("[Competing Claim] **Board Meeting date**"))
        .unwrap();
    for token in ["2026-12-27", "2026-12-29", "[src:note-003,src:note-005]"] {
        assert!(conflict.contains(token), "{conflict}");
    }
    assert!(!input.contains("Missing Person") && !input.contains("src:mail-001"));
}

#[test]
fn mixed_notes_reach_the_graph_and_its_findings_reach_all_three_planning_stages() {
    host::run(|host| async move {
        let (owner, script) = setup(&host).await;
        // The Stage 2 shards run concurrently. Only the goals classifier
        // reads sortedGoals, whatever the order of the provider calls.
        let sort = json!({"sortedGoals":[{
            "title":"Prepare the paper exhibit","evidence":MAKER,
            "sourceRefs":["src:note-004","src:note-999"]
        }]});
        for _ in 0..3 {
            script.then(Reply::text(&sort.to_string()));
        }
        let answer = json!({"lifeSummary":"Workshop notes","facts":[
            {"text":LINE,"sourceRefs":["src:note-001"]},
            {"text":OCR_DATE,"sourceRefs":["src:note-006"]},
            {"text":"I paid for the meeting.","sourceRefs":["src:note-006"]},
            {"text":REPORTED,"sourceRefs":["src:note-007"]},
            {"text":"I prefer early meetings.","sourceRefs":["src:note-007"]}
        ]});
        for reply in [scripted_graph(), json!({}), answer.clone(), answer] {
            script.then(Reply::text(&reply.to_string()));
        }

        call(&owner, context::target(context::SYNC), mixed_scan()).await;
        reviewed(&host).await;
        let calls = script.asked();
        assert_eq!(calls.len(), 7);
        assert!(
            calls
                .iter()
                .all(|c| c.protected && c.request.tools.is_empty())
        );
        let goals = calls[..3]
            .iter()
            .find(|call| words(&call.request, Role::System).contains("Stage 2C"))
            .unwrap();
        check_notes(&words(&goals.request, Role::User));
        assert!(words(&calls[3].request, Role::System).contains("rejectedNonEntities"));
        let graph = words(&calls[3].request, Role::User);
        let (base, audited) = graph.split_once(SORT).unwrap();
        let (raw, master) = base
            .split_once("## Verified Knowledge Graph Entity Master")
            .unwrap();
        check_notes(raw);
        assert!(master.contains("**Jo Wren**"));
        assert!(
            audited.contains("Prepare the paper exhibit") && audited.contains("source-verified")
        );
        assert!(!graph.contains("src:note-999") && !graph.contains("Meeting schedule uncertain"));
        for (call, stage) in calls[4..]
            .iter()
            .zip(["Stage 3 of a", "STAGE 4 OF 5", "Stage 5 of 5"])
        {
            assert!(words(&call.request, Role::System).contains(stage));
            check_planning(&words(&call.request, Role::User));
        }
        let learned = facts(&owner).await;
        assert_eq!(learned.facts.len(), 1);
        assert_eq!(learned.facts[0].text, LINE);
        close(owner).await;
    });
}

const EXCERPT: &str = "Eden Vale advises Larch Works on Indigo Press. Only reviewer. Review prints Dec 27. Ticket Router is automated.\nChoir with Eden Lake — Grüße!\nQuoted from Lin: I prefer early meetings.";

// Run the original Swift comparison case through the paired device and real
// classifiers. Its date-only rows are evidence, not timed edits to a fact.
#[test]
fn the_original_profiler_document_survives_the_signed_upload_before_synthesis() {
    host::run(|host| async move {
        let (owner, script) = setup(&host).await;
        let sections = json!({
            "profile":{"fullName":"Jo Wren","jobTitle":"Designer","emails":["jo@larch.example"],"organization":"Larch Works"},
            "notes":[
                {"title":"Studio","folder":"Notes","modifiedIso":"2026-12-22","excerpt":EXCERPT},
                {"title":"Calendar","folder":"Notes","modifiedIso":"2026-12-23","excerpt":"Indigo Press print review Dec 29."}
            ],
            "files":[{"name":"Paperwheel","kind":"git-repo","modifiedIso":"2026-12-22","readmeExcerpt":"Printing tools"}]
        });
        for _ in 0..3 {
            script.then(Reply::text("{}"));
        }
        script.then(Reply::text(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../core/app-host/src/agents/device_context/truth_audit/synthesis/mixed.json"
        ))));
        script.then(Reply::text("{}"));
        let answer = json!({"lifeSummary":"I prefer early meetings.","facts":[
            {"text":"I prefer early meetings.","sourceRefs":["src:note-001"]},
            {"text":REPORTED,"sourceRefs":["src:note-001"]},
            {"text":"Indigo Press print review Dec 29.","sourceRefs":["src:note-002"]}
        ]});
        for _ in 0..2 {
            script.then(Reply::text(&answer.to_string()));
        }
        let upload = scan(&["files", "notes", "profile"], &sections);
        call(&owner, context::target(context::SYNC), upload).await;
        reviewed(&host).await;
        let calls = script.asked();
        assert_eq!(calls.len(), 7);
        let goals = calls[..3]
            .iter()
            .find(|call| words(&call.request, Role::System).contains("Stage 2C"))
            .unwrap();
        for call in std::iter::once(goals).chain(&calls[3..]) {
            let input = words(&call.request, Role::User);
            assert!(input.contains(&format!("[src:note-001] Mixed Notes excerpt (origin and author unknown) — Studio (2026-12-22): {EXCERPT}")));
            assert!(input.contains("Calendar (2026-12-23): Indigo Press print review Dec 29."));
            assert!(!input.contains("2026-12-22T") && !input.contains("2026-12-23T"));
        }
        for call in &calls[4..] {
            let input = words(&call.request, Role::User);
            assert!(input.contains("Eden Vale `advises` Larch Works [src:note-001]"));
            assert!(input.contains("[Hidden Risk] **Review window**"));
            assert!(!input.contains("src:mail-998"));
        }
        let status = call(&owner, context::target(context::STATUS), json!({})).await;
        assert!(
            !status["lifeSummary"]
                .as_str()
                .unwrap()
                .contains("early meetings")
        );
        assert!(facts(&owner).await.facts.is_empty());
        close(owner).await;
    });
}
