//! An outstanding message and the fact needed to finish it are different things.
use super::super::{
    CallToAction, DeviceContextSections, DistillOutput, OpenLoopItem, OpenLoopState,
    ResolvedLoopHint, sources,
};
use super::DeterministicAudit;
use tilo_actions::remote::person_device_context::{MailThreadItem, OpenLoopTask};

const REQUEST: &str = "Is the lift ready for inspection?";
const SENT: &str = "I will send you the lift inspection result.";
const ANSWER: &str = "The lift inspection is complete. The certificate is ready.";

fn ms(iso: &str) -> i64 {
    iso.parse::<jiff::Timestamp>().unwrap().as_millisecond()
}

fn example() -> (DeviceContextSections, OpenLoopItem, DistillOutput) {
    let mail = |from: &str, subject: &str, text: &str, at: &str, outgoing: bool| MailThreadItem {
        sender: from.into(),
        sender_address: from.into(),
        subject: subject.into(),
        body: text.into(),
        date_iso: at.into(),
        direction: if outgoing { "outbound" } else { "inbound" }.into(),
        mailbox: if outgoing { "Sent" } else { "Inbox" }.into(),
        ..Default::default()
    };
    let input = DeviceContextSections {
        mail: Some(vec![
            mail(
                "faye@factory.example",
                "Lift inspection",
                REQUEST,
                "2027-06-02T09:00:00Z",
                false,
            ),
            mail(
                "me@studio.example",
                "Re: Lift inspection",
                SENT,
                "2027-06-02T09:05:00Z",
                true,
            ),
            mail(
                "desk@survey.example",
                "Inspection certificate",
                ANSWER,
                "2027-06-02T11:30:00+01:00",
                false,
            ),
        ]),
        ..Default::default()
    };
    let refs = vec!["src:mail-001".to_owned(), "src:mail-002".to_owned()];
    let prior = OpenLoopItem {
        id: "p".into(),
        area: "Logistics".into(),
        title: "Inspection approval".into(),
        provenance: "source-verified".into(),
        state: OpenLoopState::Open,
        opened_evidence: "Awaiting the lift inspection certificate.".into(),
        suggested_action: "Reply to Faye to say the inspection is still pending.".into(),
        updated_at_ms: ms("2027-06-02T10:00:00Z"),
        passage_digests: sources::observed_passages(&input, &refs)
            .into_keys()
            .collect(),
        material_digest: Some("r1".into()),
        source_refs: refs,
        linked_task: Some(OpenLoopTask {
            workspace: "w".into(),
            task_id: "t".into(),
            evidence_hash: "r1".into(),
        }),
        ..Default::default()
    };
    let review = DistillOutput {
        calls_to_action: vec![CallToAction {
            title: "Email Faye the lift inspection result".into(),
            status: "open".into(),
            area: "Logistics".into(),
            evidence: ANSWER.into(),
            promised: SENT.into(),
            provenance: "source-verified".into(),
            source_refs: vec![
                "src:mail-001".into(),
                "src:mail-002".into(),
                "src:mail-003".into(),
            ],
            ..Default::default()
        }],
        resolved_loop_ids: vec![ResolvedLoopHint {
            loop_id: "p".into(),
            evidence: "The certificate arrived [src:mail-003]".into(),
            quote: "The lift inspection is complete.".into(),
        }],
        ..Default::default()
    };
    (input, prior, review)
}

fn check(input: &DeviceContextSections, items: &[OpenLoopItem], out: &mut DistillOutput) -> usize {
    DeterministicAudit::analyze(input)
        .continuing_replies(input, items, out, "w", ms("2027-06-02T11:00:00Z"))
        .len()
}

#[test]
fn a_dependency_update_keeps_the_promised_reply_even_if_source_positions_change() {
    let (mut input, old, mut out) = example();
    input.mail.as_mut().unwrap().swap(0, 1);
    let mut independent = out.calls_to_action[0].clone();
    independent.title = "Archive the lift certificate".into();
    out.calls_to_action.push(independent.clone());
    assert_eq!(check(&input, std::slice::from_ref(&old), &mut out), 1);
    assert!(out.resolved_loop_ids.is_empty());
    assert_eq!(out.calls_to_action[0].prior_loop_id.as_deref(), Some("p"));
    assert_eq!(out.calls_to_action[0].title, old.title);
    assert_eq!(out.calls_to_action[1].title, independent.title);
    assert!(out.calls_to_action[1].prior_loop_id.is_none());
}

#[test]
fn separate_work_and_real_closures_cannot_be_reinterpreted_as_revisions() {
    for case in 0..13 {
        let (mut input, old, mut out) = example();
        let mut prior = vec![old.clone()];
        let call = &mut out.calls_to_action[0];
        let mail = input.mail.as_mut().unwrap();
        match case {
            0 => call.title = "Reply to Rowan about the inspection".into(),
            1 => call.title = "Reply to Faye@another.example about the inspection".into(),
            2 => call.promised = "I will send you".into(),
            3 => call.source_refs.truncate(2),
            4 => mail[0].body = "A different request.".into(),
            5 => mail[2].date_iso = "2027-06-02T11:00:00+02:00".into(),
            6 => {
                mail[2].sender = "faye@factory.example".into();
                mail[2].sender_address = "faye@factory.example".into();
            }
            7 => call.prior_loop_id = Some("other".into()),
            8 => prior[0].material_digest = Some("different".into()),
            9 => prior[0].linked_task.as_mut().unwrap().workspace = "another".into(),
            10 => prior.push(OpenLoopItem {
                id: "other".into(),
                ..old.clone()
            }),
            11 => out.calls_to_action.push(out.calls_to_action[0].clone()),
            _ => call.suggested_action = "Reply to someone else.".into(),
        }
        assert_eq!(check(&input, &prior, &mut out), 0, "case {case}");
        assert_eq!(out.resolved_loop_ids.len(), 1, "case {case}");
    }
}

#[test]
fn a_repeated_resolution_cannot_split_the_same_updated_reply() {
    let (input, mut old, mut out) = example();
    old.updated_at_ms = ms("2027-06-02T10:45:00Z");
    old.passage_digests = sources::observed_passages(&input, &out.calls_to_action[0].source_refs)
        .into_keys()
        .collect();
    let (_, _, mut no_resolution) = example();
    no_resolution.resolved_loop_ids.clear();
    for review in [&mut out, &mut no_resolution] {
        assert_eq!(check(&input, std::slice::from_ref(&old), review), 1);
        assert!(review.resolved_loop_ids.is_empty());
        assert_eq!(
            review.calls_to_action[0].prior_loop_id.as_deref(),
            Some("p")
        );
        assert_eq!(review.calls_to_action[0].title, old.title);
    }
}
