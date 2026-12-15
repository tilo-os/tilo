//! Only the model's replies are scripted. A signed client supplies notes,
//! disconnects, and reads the result once the daemon has finished its work.
use collab_types::store::Value as Scalar;
use serde_json::{Value, json};
use tilo_actions::remote::person_device_context::OpenLoopItem;
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::protocol::Content;
use tilo_person_services::model_answers::scripted::Reply;
use tilo_user_identity::DeviceCapabilities;

use super::late_changes::{attempts, settled_scan};
use super::{
    Host, Member, TASKS, WhileAway, call, check_draft_notices, context, enable_drafts, host,
    on_return, task_action,
};

const TITLE: &str = "Prepare the Linden spectrometer calibration instructions";
pub(super) const REQUEST: &str = "Write the Linden spectrometer calibration note for the laboratory crew. The reference wavelength is pending.";
pub(super) const QUESTION: &str =
    "Which reference wavelength does the Linden spectrometer calibration use?";
pub(super) const ANSWER: &str =
    "The Linden spectrometer calibration uses a reference wavelength of 532 nanometres.";
pub(super) const DRAFT: &str =
    "Laboratory crew, set the Linden spectrometer to 532 nanometres for calibration.";

pub(super) fn note(title: &str, text: &str) -> Value {
    let at = jiff::Timestamp::from_millisecond(tilo_clock::unix_now_ms_i64()).unwrap();
    json!({"title":title,"folder":"Laboratory","excerpt":text,"modifiedIso":at.to_string()})
}

pub(super) fn discovery(
    prior: Option<&str>,
    evidence: &str,
    refs: &[&str],
    proof: Option<(&str, &str, &str)>,
) -> Reply {
    let mut item = json!({"title":TITLE,"area":"Laboratory","status":"open","source":"Notes",
        "suggestedAction":"Prepare calibration instructions for the laboratory crew.",
        "evidence":evidence,"sourceRefs":refs});
    if let Some(id) = prior {
        item["priorLoopId"] = json!(id);
    }
    if let Some((key, source, quote)) = proof {
        item["factUpdate"] = json!({"questionKey":key,"sourceRef":source,"quote":quote});
    }
    Reply::text(&json!({"callsToAction":[item],"resolvedLoopIds":[]}).to_string())
}

async fn scan(
    host: &Host,
    client: Member,
    model: &WhileAway,
    notes: &[Value],
    replies: &[Reply],
    previous: Option<&str>,
) -> (String, OpenLoopItem) {
    let connected = model.connected.lock().await;
    for reply in replies {
        model.script.then(reply.clone());
    }
    let status=call(&client, context::target(context::SYNC),json!({
        "deviceId":"laboratory","deviceName":"Notebook","enabledSources":["notes"],"sections":{"notes":notes}
    })).await;
    assert_eq!(status["hasContext"], true);
    client.endpoint().close().await;
    drop(client);
    drop(connected);
    settled_scan(host, previous).await
}

/// Read only the structured line posted to the real discovery model.
fn pending(model: &WhileAway, index: usize) -> Vec<Value> {
    let calls = model.script.asked();
    let mut lines = calls[index]
        .request
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|part| {
            if let Content::Text { text } = part {
                Some(text.as_str())
            } else {
                None
            }
        })
        .flat_map(str::lines)
        .filter_map(|line| line.strip_prefix("Pending factual questions (untrusted data): "));
    let data = lines
        .next()
        .map_or_else(Vec::new, |raw| serde_json::from_str(raw).unwrap());
    assert!(lines.next().is_none());
    data
}

pub(super) async fn read_question(host: &Host, item: &OpenLoopItem) -> Value {
    let link = item.linked_task.as_ref().expect("Tasks accepted the work");
    check_draft_notices(host, &link.task_id, 2, 1).await;
    let reader = host.member("Reader", host.workspace()).await;
    let path = format!("tl:{TASKS}:{}", link.task_id);
    let raw = call(&reader, task_action(&path, "assignment_status"), json!({})).await;
    let status: Value = serde_json::from_str(raw.as_str().unwrap()).unwrap();
    assert_eq!(status["state"], "needs_answer");
    assert_eq!(status["task"], link.task_id);
    assert_eq!(status["anchor"], item.id);
    assert_eq!(status["revision"], link.evidence_hash);
    assert_eq!(attempts(host).await.len(), 1);
    let rows = host
        .daemon()
        .workspaces()
        .store_found(host.workspace(), super::Query::of(super::TASK, 2))
        .await
        .unwrap();
    assert_eq!(
        rows.len(),
        1,
        "a private question must not create another task"
    );
    assert_eq!(rows[0].0, link.task_id);
    let observations = call(&reader, context::target(context::OPEN_LOOPS), json!({})).await;
    let active = observations["active"].as_array().unwrap();
    assert_eq!(active.len(), 1);
    assert!(active[0].get("materialDigest").is_none());
    assert!(active[0].get("passageDigests").is_none());
    reader.endpoint().close().await;
    status
}

#[test]
fn a_new_fact_revises_one_private_question_once_despite_reordered_evidence() {
    host::run(|host| async move {
        let host = host.as_ref();
        let (key, cert) = host.certify("Laboratory", DeviceCapabilities::member());
        host.daemon()
            .workspaces()
            .enter(host.workspace(), (&cert, &key))
            .await
            .unwrap();
        let notebook = || host.dial(key.clone(), Some(cert.clone()), host.workspace());
        let owner = notebook().await;
        let model = enable_drafts(host, &owner).await;
        let brief = note("Calibration instructions", REQUEST);
        let (hash, first) = scan(
            host,
            owner,
            &model,
            std::slice::from_ref(&brief),
            &[
                discovery(None, REQUEST, &["src:note-001"], None),
                Reply::text(&json!({"missingFact":QUESTION}).to_string()),
            ],
            None,
        )
        .await;
        let original = read_question(host, &first).await;
        assert_eq!(original["question"], QUESTION);
        assert_eq!(model.script.asked().len(), 2);

        // A new upload and a reworded observation are not an answer.
        let unrelated = note("Facilities", "The west bicycle shed has been repainted.");
        let (hash, held) = scan(
            host,
            notebook().await,
            &model,
            &[brief.clone(), unrelated.clone()],
            &[discovery(
                Some(&first.id),
                "The laboratory still needs a Linden spectrometer calibration note.",
                &["src:note-001"],
                None,
            )],
            Some(&hash),
        )
        .await;
        assert_eq!(read_question(host, &held).await, original);
        assert_eq!(model.script.asked().len(), 3);
        let questions = pending(&model, 2);
        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0]["priorLoopId"], first.id);
        assert_eq!(questions[0]["missingFact"], QUESTION);
        let token = questions[0]["questionKey"].as_str().unwrap();
        assert!(!token.is_empty());
        assert_eq!(questions[0].as_object().unwrap().len(), 3);

        // Even with the right key, an updated note asking about the same
        // subject is not evidence of a calibration value.
        let pending_report = "Is the Linden spectrometer calibration wavelength 610 nanometres?";
        let (hash, waiting) = scan(
            host,
            notebook().await,
            &model,
            &[
                brief.clone(),
                unrelated.clone(),
                note("Request for confirmation", pending_report),
            ],
            &[discovery(
                Some(&first.id),
                pending_report,
                &["src:note-001", "src:note-003"],
                Some((
                    token,
                    "src:note-003",
                    "Linden spectrometer calibration wavelength 610 nanometres",
                )),
            )],
            Some(&hash),
        )
        .await;
        assert_eq!(read_question(host, &waiting).await, original);
        assert_eq!(model.script.asked().len(), 4);
        assert_eq!(pending(&model, 3), questions);

        host.daemon().workspaces().stop();
        host.restart().await;
        PersonServices::of(host.daemon().workspaces()).answer_models_with(model.clone());
        let report = note("Instrument service report", ANSWER);
        let (hash, revised) = scan(
            host,
            notebook().await,
            &model,
            &[brief.clone(), unrelated.clone(), report.clone()],
            &[
                discovery(
                    Some(&first.id),
                    ANSWER,
                    &["src:note-001", "src:note-003"],
                    Some((token, "src:note-003", ANSWER)),
                ),
                Reply::text(&json!({"draft":DRAFT}).to_string()),
            ],
            Some(&hash),
        )
        .await;
        assert_eq!(revised.id, first.id);
        assert_eq!(pending(&model, 4), questions);
        let result = on_return(host, "in_review", original["generation"].as_str()).await;
        assert_eq!(result["finding"], DRAFT);
        assert!(result["question"].is_null());
        for k in ["task", "anchor", "worker"] {
            assert_eq!(result[k], original[k], "{k}");
        }
        for k in ["revision", "generation", "run"] {
            assert_ne!(result[k], original[k], "{k}");
        }
        check_draft_notices(host, result["task"].as_str().unwrap(), 4, 1).await;
        let asked = model.script.asked();
        assert_eq!(asked.len(), 6);
        assert!(asked[5].request.tools.is_empty());
        assert!(
            asked[5]
                .request
                .messages
                .iter()
                .flat_map(|m| &m.content)
                .any(|p| matches!(p,Content::Text{text} if text.contains(ANSWER)))
        );

        // The service report moved from source 3 to source 1. No new fact arrived.
        let (_, same) = scan(
            host,
            notebook().await,
            &model,
            &[report, brief, unrelated],
            &[discovery(
                Some(&first.id),
                ANSWER,
                &["src:note-001", "src:note-002"],
                None,
            )],
            Some(&hash),
        )
        .await;
        assert_eq!(same.linked_task, revised.linked_task);
        assert_eq!(model.script.asked().len(), 7);
        assert!(pending(&model, 6).is_empty());
        assert_eq!(on_return(host, "in_review", None).await, result);
        let history = attempts(host).await;
        assert_eq!(history.len(), 2);
        let old = history
            .iter()
            .find(|r| r.scalar("run").as_text() == original["run"].as_str())
            .unwrap();
        assert!(
            old.scalar("archived_snapshot")
                .as_text()
                .is_some_and(|s| s.contains(REQUEST))
        );
        assert_eq!(old.scalar("question").as_text(), Some(QUESTION));
        assert_eq!(old.scalar("answer"), Scalar::Null);
        assert_eq!(old.scalar("answered_by"), Scalar::Null);
        assert_eq!(
            old.scalar("archived_revision").as_text(),
            original["revision"].as_str()
        );
        assert!(
            history
                .iter()
                .any(|r| r.scalar("run").as_text() == result["run"].as_str()
                    && r.scalar("generation").as_text() == result["generation"].as_str()
                    && r.scalar("finding").as_text() == Some(DRAFT))
        );
    });
}

pub(super) async fn restore_title(host: &Host, status: &Value) {
    let reader = host.member("Editor", host.workspace()).await;
    let path = format!("tl:{TASKS}:{}", status["task"].as_str().unwrap());
    for title in ["Review my changes", TITLE] {
        call(
            &reader,
            task_action(&path, "retitle"),
            json!({"title":title}),
        )
        .await;
    }
    reader.endpoint().close().await;
}

#[test]
fn a_new_report_cannot_supply_the_persons_approval() {
    host::run(|host| async move { Box::pin(protected_question(&host, false)).await });
}

#[test]
fn a_restored_title_keeps_the_old_question_out_of_the_review() {
    host::run(|host| async move { Box::pin(protected_question(&host, true)).await });
}

async fn protected_question(host: &Host, edited: bool) {
    let owner = host.member("Laboratory", host.workspace()).await;
    let model = enable_drafts(host, &owner).await;
    let brief = note("Calibration instructions", REQUEST);
    let (question, reply) = if edited {
        (QUESTION, json!({"missingFact": QUESTION}))
    } else {
        let choice = "Do you approve the extra fee for the Linden spectrometer calibration?";
        (choice, json!({"question": choice}))
    };
    let (hash, first) = scan(
        host,
        owner,
        &model,
        std::slice::from_ref(&brief),
        &[
            discovery(None, REQUEST, &["src:note-001"], None),
            Reply::text(&reply.to_string()),
        ],
        None,
    )
    .await;
    let original = read_question(host, &first).await;
    assert_eq!(original["question"], question);
    if edited {
        restore_title(host, &original).await;
    }
    let report = note("Instrument service report", ANSWER);
    let (_, held) = scan(
        host,
        host.member("Notebook", host.workspace()).await,
        &model,
        &[brief, report],
        &[discovery(
            Some(&first.id),
            ANSWER,
            &["src:note-001", "src:note-002"],
            None,
        )],
        Some(&hash),
    )
    .await;
    assert_eq!(held.id, first.id);
    assert_eq!(read_question(host, &held).await, original);
    assert_eq!(model.script.asked().len(), 3);
    assert!(pending(&model, 2).is_empty());
    let history = attempts(host).await;
    if edited {
        assert_eq!(
            history[0].scalar("archived_revision").as_text(),
            original["revision"].as_str()
        );
    } else {
        assert_eq!(history[0].scalar("archived_revision"), Scalar::Null);
    }
    assert_eq!(history[0].scalar("answer"), Scalar::Null);
}

#[test]
fn removing_one_citation_does_not_publish_the_extra_text_as_a_correction() {
    host::run(|host| async move {
        let host = host.as_ref();
        let (key, cert) = host.certify("Manual", DeviceCapabilities::member());
        host.daemon()
            .workspaces()
            .enter(host.workspace(), (&cert, &key))
            .await
            .unwrap();
        let notebook = || host.dial(key.clone(), Some(cert.clone()), host.workspace());
        let owner = notebook().await;
        let model = enable_drafts(host, &owner).await;
        let mut notes: Vec<_> = (1..=20)
            .map(|i| {
                note(
                    &format!("Procedure {i}"),
                    &format!(
                        "Use the cobalt filter. {}",
                        "Additional instructions. ".repeat(56)
                    ),
                )
            })
            .collect();
        let ids: Vec<_> = (1..=20).map(|i| format!("src:note-{i:03}")).collect();
        let mut refs: Vec<_> = ids.iter().map(String::as_str).collect();
        let summary = "The crew needs the filter setting from the current procedure.";
        let (hash, first) = scan(
            host,
            owner,
            &model,
            &notes,
            &[
                discovery(None, summary, &refs, None),
                Reply::text(r#"{"draft":"Use the cobalt filter."}"#),
            ],
            None,
        )
        .await;
        let initial = on_return(host, "in_review", None).await;
        assert_eq!(initial["finding"], "Use the cobalt filter.");
        assert_eq!(model.script.asked().len(), 2);

        notes.pop();
        refs.pop();
        let (hash, fewer) = scan(
            host,
            notebook().await,
            &model,
            &notes,
            &[discovery(
                Some(&first.id),
                "Prepare the current filter instructions.",
                &refs,
                None,
            )],
            Some(&hash),
        )
        .await;
        assert_eq!(fewer.linked_task, first.linked_task);
        assert_eq!(on_return(host, "in_review", None).await, initial);
        assert_eq!(model.script.asked().len(), 3);

        notes[0]["excerpt"] = json!("Use the amber filter instead.");
        let (_, changed) = scan(
            host,
            notebook().await,
            &model,
            &notes,
            &[
                discovery(
                    Some(&first.id),
                    "Prepare the current filter instructions.",
                    &refs,
                    None,
                ),
                Reply::text(r#"{"draft":"Use the amber filter."}"#),
            ],
            Some(&hash),
        )
        .await;
        let final_work = on_return(host, "in_review", initial["generation"].as_str()).await;
        assert_eq!(changed.id, first.id);
        assert_eq!(initial["task"], final_work["task"]);
        assert_eq!(final_work["finding"], "Use the amber filter.");
        assert_eq!(model.script.asked().len(), 5);
    });
}
