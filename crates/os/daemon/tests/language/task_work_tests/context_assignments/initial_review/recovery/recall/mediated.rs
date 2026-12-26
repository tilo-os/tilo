//! Chat tools act as the assistant. Changing an unrelated field is not
//! a new observation of employment, but changing the employer is.
use super::*;

#[test]
fn chat_correct_then_review() {
    mediated(true);
}

#[test]
fn chat_forget_then_review() {
    mediated(false);
}

fn mediated(correct: bool) {
    host::run(move |host| async move {
        let (mac, owner, script) = setup(&host).await;
        review(&script);
        mac.ask(&host, &owner, context::SYNC, profile(false)).await;
        reviewed(&host, &mac, &owner).await;
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        let work = facts(&owner).await.facts.pop().unwrap();
        let (verb, question, input) = if correct {
            (
                "correct",
                "Please correct my job. I teach weaving at Juniper School.",
                json!({"fact":work.id,"text":CURRENT}),
            )
        } else {
            (
                "forget",
                "Please forget my employment information.",
                json!({"fact":work.id}),
            )
        };
        let tool = Reply::saying(vec![Content::ToolCall(ToolCall {
            id: "update".into(),
            name: verb.into(),
            input,
            extra_content: None,
        })]);
        let (system, _) = Box::pin(chat(&host, &mac, &owner, &script, question, Some(tool))).await;
        assert!(system.contains(JOB));
        let changed = facts(&owner).await;
        if correct {
            let fact = &changed.facts[0];
            assert_eq!(fact.text, CURRENT);
            assert_eq!(fact.by, work.by);
            assert!(fact.source.contains("so.tilo.chat"));
        } else {
            assert!(changed.facts.is_empty());
        }

        // Identical signed replay cannot start a second review.
        mac.ask(&host, &owner, context::SYNC, profile(false)).await;
        assert_eq!(script.asked().len(), 9);
        let before = Box::pin(inspect(&host, &mac, &owner, &script)).await;
        assert!(!before.system.contains(JOB) && !before.user.contains(JOB));
        assert_eq!(before.system.contains(CURRENT), correct);

        // A second unrelated edit after reopening must still compare
        // against the property time from before the first nickname edit.
        let mut owner = owner;
        for nickname in ["Periwinkle", "Moonbeam"] {
            let after = Box::pin(rescan_work(&host, &mac, owner, &script, nickname, COMPANY)).await;
            absent(&after, &[COMPANY, JOB]);
            for view in after {
                assert!(view.graph.contains(nickname));
                assert_eq!(view.system.contains(CURRENT), correct);
                let learned: learned::Facts = serde_json::from_str(&view.learned).unwrap();
                assert_eq!(learned.facts, changed.facts);
            }
            owner = mac.connect(&host).await;
        }
        let new = Box::pin(rescan_work(
            &host,
            &mac,
            owner,
            &script,
            "Moonbeam",
            "Cedar Workshop",
        ))
        .await;
        for view in new {
            let learned: learned::Facts = serde_json::from_str(&view.learned).unwrap();
            assert!(
                learned
                    .facts
                    .iter()
                    .any(|f| f.text.contains("Cedar Workshop") && f.by == work.by)
            );
            assert!(view.user.contains("Cedar Workshop") && view.system.contains("Cedar Workshop"));
            assert!(!view.user.contains(COMPANY) && !view.system.contains(COMPANY));
        }
    });
}

async fn rescan_work(
    host: &Host,
    mac: &Mac,
    owner: Member,
    script: &Arc<ScriptedProvider>,
    nickname: &str,
    company: &str,
) -> [Readback; 2] {
    let count = script.asked().len();
    mac.ask(host, &owner, context::DISTILL, json!({"holdIntro":true}))
        .await;
    let mut next = profile(false);
    next["sections"]["profile"]["nickname"] = json!(nickname);
    next["sections"]["profile"]["organization"] = json!(company);
    next.as_object_mut().unwrap().remove("contentHash");
    review_for(script, company);
    mac.ask(host, &owner, context::SYNC, next).await;
    reviewed(host, mac, &owner).await;
    assert_eq!(script.asked().len(), count + 7);
    call(
        &owner,
        person_day::target(person_day::FINISH_INTRO),
        json!({}),
    )
    .await;
    Box::pin(both(host, mac, owner, script)).await
}

#[test]
fn a_personal_correction_still_wins_over_changed_employment() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        review(&script);
        mac.ask(&host, &owner, context::SYNC, profile(false)).await;
        reviewed(&host, &mac, &owner).await;
        let work = facts(&owner).await.facts.pop().unwrap();
        signed(
            &host,
            &mac,
            &owner,
            learned::target(learned::CORRECT),
            json!({"fact":work.id,"text":CURRENT,"source":"Owner"}),
        )
        .await;
        let views = Box::pin(rescan_work(
            &host,
            &mac,
            owner,
            &script,
            NICK,
            "Cedar Workshop",
        ))
        .await;
        absent(&views, &[JOB, COMPANY, "Cedar Workshop"]);
        for view in views {
            let learned: learned::Facts = serde_json::from_str(&view.learned).unwrap();
            assert_eq!(learned.facts.len(), 1);
            let fact = &learned.facts[0];
            assert_eq!(fact.id, work.id);
            assert!(fact.by.is_none());
            assert_eq!(fact.text, CURRENT);
            assert!(view.system.contains(CURRENT));
        }
    });
}
