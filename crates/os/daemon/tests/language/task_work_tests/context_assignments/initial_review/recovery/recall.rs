//! Inspect the actual private Chat request, including the user-side live
//! context and graph. The provider never repeats facts into Chat history.
mod attribution;
mod mediated;

use super::super::super::promise_clock::wait_for_review;
use super::super::profile::words;
use super::*;
use tilo_actions::remote::person_knowledge as knowledge;
use tokio::sync::Notify;

const NAME: &str = "Clover Brindle";
const NICK: &str = "Skylark";
const GIT: &str = "IndigoCommit";
const JOB: &str = "Cartographer";
const COMPANY: &str = "Foxglove Foundry";
const CURRENT: &str = "I teach weaving at Juniper School.";
const PROJECT: &str = "Osprey Atlas";
const QUESTION: &str = "What does this person do for work? Tell me about the company and project.";

fn profile(files: bool) -> Value {
    // Sender hashes include the enabled sources after the sorted sections.
    let mut batch = json!({"deviceId":"studio-mac","deviceName":"Studio","platform":"macos",
        "enabledSources":["profile"],"clearDisabled":true,
        "sections":{"profile":{"fullName":NAME,"nickname":NICK,"gitName":GIT,
                              "jobTitle":JOB,"organization":COMPANY}},
        "contentHash":"3e4c95b34087433641dc30ca827703f9e08e443892f5f8c9ca3bebcd2336326c"});
    if files {
        batch["enabledSources"] = json!(["files", "profile"]);
        batch["sections"]["files"] = json!([{"name":PROJECT,"kind":"git-repo","stack":["Elm"]}]);
        batch["contentHash"] =
            json!("27389c55cf500259fdb18e5098d3117939e576435c2ed8ca7242cff7a7c27380");
    }
    batch
}

fn review(script: &ScriptedProvider) {
    review_for(script, COMPANY);
}

fn review_for(script: &ScriptedProvider, company: &str) {
    outline(script);
    finish_review(script, &findings(company, true));
}

const INDEPENDENT: &str = "Workshop Keeper";

fn with_reports(script: &ScriptedProvider, final_role: bool) {
    // All three classifiers may run in parallel.
    let sorted = json!({"sortedPeople":[{"name":NAME,"verifiedRole":JOB,"entity":COMPANY,"sourceRefs":["src:profile"]}],
        "sortedProjects":[{"name":PROJECT,"sourceRefs":["src:file-001"]}]});
    for _ in 0..3 {
        script.then(Reply::text(&sorted.to_string()).costing(1));
    }
    script.then(Reply::text(r#"{"people":[]}"#).costing(1));
    let mut company = json!({"companyProfile":{"name":COMPANY,"sourceRefs":["src:profile"]},
        "orgMembers":[{"name":NAME,"role":JOB,"relationship":"principal","sourceRefs":["src:profile"]},
            {"name":INDEPENDENT,"role":"Maintainer","sourceRefs":["src:file-001"]}],"updatedAtMs":1});
    attribution::add_goals_and_members(&mut company);
    let mut report = findings(COMPANY, final_role);
    attribution::add_executive_rows(&mut company, &mut report);
    script.then(Reply::text(&company.to_string()).costing(1));
    finish_review(script, &report);
}

fn findings(company: &str, final_role: bool) -> Value {
    let mut response = json!({"lifeSummary":"Review","relations":[
        {"subject":NAME,"predicate":"works_at","objectEntity":company,"sourceRefs":["src:profile"]},
        {"subject":PROJECT,"predicate":"uses_tool","objectEntity":"Elm","sourceRefs":["src:file-001"]}
    ]});
    if !final_role {
        response["relations"].as_array_mut().unwrap().remove(0);
    }
    response
}

fn finish_review(script: &ScriptedProvider, response: &Value) {
    for _ in 0..2 {
        script.then(Reply::text(&response.to_string()).costing(1));
    }
}

async fn reviewed(host: &Host, mac: &Mac, owner: &Member) {
    let services = PersonServices::of(host.daemon().workspaces());
    wait_for_review(&services, async || {
        let status = mac.ask(host, owner, context::STATUS, json!({})).await;
        serde_json::from_value(status).unwrap()
    })
    .await;
}

async fn signed(
    host: &Host,
    mac: &Mac,
    owner: &Member,
    target: RemoteActionTarget,
    args: Value,
) -> Value {
    let result = owner
        .send(mac.signed_target(host.workspace(), target, &args))
        .await;
    let Ok(InvocationUpdate::Succeeded { output, .. }) = result else {
        panic!("signed action failed: {result:?}");
    };
    output.value.unwrap_or_default()
}

async fn recall(host: &Host, mac: &Mac, owner: &Member) -> String {
    signed(
        host,
        mac,
        owner,
        knowledge::target(knowledge::RECALL),
        json!({"query":QUESTION,"includeSuperseded":true}),
    )
    .await["dossier"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn prompt(
    host: &Host,
    mac: &Mac,
    owner: &Member,
    script: &ScriptedProvider,
) -> (String, String) {
    chat(host, mac, owner, script, QUESTION, None).await
}

async fn chat(
    host: &Host,
    mac: &Mac,
    owner: &Member,
    script: &ScriptedProvider,
    question: &str,
    tool: Option<Reply>,
) -> (String, String) {
    let before = script.asked().len();
    let calls = if let Some(reply) = tool {
        script.then(reply);
        2
    } else {
        1
    };
    let reply = format!("Received question number {before}.");
    script.then(Reply::text(&reply));
    let who = tilo_member_types::MemberId::agent("scout", host.person());
    let chat = |verb| RemoteActionTarget {
        provider: "so.tilo.chat".into(),
        address: ActionAddress::new("tl:so.tilo.chat", verb),
    };
    signed(host, mac, owner, chat("message_person"), json!({"who":who})).await;
    signed(
        host,
        mac,
        owner,
        chat("write_to"),
        json!({"who":who,"body":question}),
    )
    .await;
    tilo_test_env::within("the private Chat reply", async {
        loop {
            let (docs, _) = owner
                .visible_documents(host.workspace(), "so.tilo.chat")
                .await;
            if docs.iter().any(|(_, v)| v.to_string().contains(&reply)) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    let asked = script.asked();
    assert_eq!(asked.len(), before + calls);
    let request = &asked[before].request;
    let user = words(request, Role::User);
    assert!(user.contains(question));
    (words(request, Role::System), user)
}

struct Readback {
    status: Option<Value>,
    read: String,
    reports: Value,
    learned: String,
    device: String,
    graph: String,
    system: String,
    user: String,
}

async fn inspect(host: &Host, mac: &Mac, owner: &Member, script: &ScriptedProvider) -> Readback {
    let status = match mac
        .send(host.workspace(), owner, context::STATUS, json!({}))
        .await
    {
        Ok(InvocationUpdate::Succeeded { output, .. }) => Some(output.value.unwrap()),
        Err(ActionCallError::Refused { .. }) => None,
        result => panic!("signed status failed: {result:?}"),
    };
    let read = mac
        .ask(host, owner, context::READ, json!({"section":"summary"}))
        .await
        .to_string();
    let reports = mac.ask(host, owner, context::OPEN_LOOPS, json!({})).await;
    let learned = signed(host, mac, owner, learned::target(learned::LIST), json!({}))
        .await
        .to_string();
    let services = PersonServices::of(host.daemon().workspaces());
    let device = services
        .person_device_context_for_turn(&services.device_person(), Some(host.workspace()))
        .map(|t| t.0)
        .unwrap_or_default();
    drop(services);
    let mut graph = recall(host, mac, owner).await;
    let (system, user) = prompt(host, mac, owner, script).await;
    if !graph.is_empty() {
        assert!(user.contains(&graph), "missing live graph: {graph}");
    }
    if reports.to_string().contains(INDEPENDENT) {
        graph.push_str(&attribution::goals(host, mac, owner).await);
        graph.push_str(&attribution::stakeholders(host, mac, owner).await);
    }
    Readback {
        status,
        read,
        reports,
        learned,
        device,
        graph,
        system,
        user,
    }
}

async fn both(
    host: &Host,
    mac: &Mac,
    owner: Member,
    script: &Arc<ScriptedProvider>,
) -> [Readback; 2] {
    let warm = inspect(host, mac, &owner, script).await;
    close(owner).await;
    restart(host, script).await;
    let owner = mac.connect(host).await;
    let cold = inspect(host, mac, &owner, script).await;
    close(owner).await;
    [warm, cold]
}

fn absent(views: &[Readback; 2], markers: &[&str]) {
    let mut leaked = Vec::new();
    for (phase, view) in ["warm", "cold"].into_iter().zip(views) {
        for (path, text) in [
            "status", "read", "reports", "learned", "device", "graph", "system", "user",
        ]
        .into_iter()
        .zip([
            &json!(view.status).to_string(),
            &view.read,
            &view.reports.to_string(),
            &view.learned,
            &view.device,
            &view.graph,
            &view.system,
            &view.user,
        ]) {
            for marker in markers {
                if text.contains(marker) {
                    leaked.push((phase, path, marker));
                }
            }
        }
    }
    assert!(leaked.is_empty(), "{leaked:?}");
}

#[test]
fn clearing_profile_before_dispatch_retires_every_seed_field() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        before_dispatch::agent(&host, &owner, "pause-agent").await;
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        mac.ask(&host, &owner, context::SYNC, profile(false)).await;
        let fields = [NAME, NICK, GIT, JOB, COMPANY];
        let seed = recall(&host, &mac, &owner).await;
        for field in [NAME, NICK, GIT] {
            assert!(seed.contains(field), "{field}: {seed}");
        }
        // Selected employment is still waiting for its final review.
        assert!(!seed.contains(JOB) && !seed.contains(COMPANY));
        let clear = mac
            .ask(
                &host,
                &owner,
                context::CLEAR,
                json!({"deviceId":"studio-mac","source":"profile"}),
            )
            .await;
        assert_eq!(clear["hasContext"], false);
        before_dispatch::agent(&host, &owner, "resume-agent").await;
        assert!(script.asked().is_empty());
        assert!(facts(&owner).await.facts.is_empty());
        let views = Box::pin(both(&host, &mac, owner, &script)).await;
        for view in &views {
            assert_eq!(view.status.as_ref().unwrap()["hasContext"], false);
            assert!(view.device.is_empty() && view.graph.is_empty());
        }
        absent(&views, &fields);
    });
}

fn change_work(saved: bool, correct: bool) {
    host::run(move |host| async move {
        let (mac, owner, script) = setup(&host).await;
        if !saved {
            manual_project(&host, &mac, &owner).await;
        }
        if saved {
            limit(&host, &owner, 50_000_000).await;
            failed(&host, &mac, &owner, &script, vec![profile(true)]).await;
            let decision = approval(&offer(&host, &mac, &owner).await);
            review(&script);
            let result = mac
                .ask(&host, &owner, context::ANALYZE_ONCE, decision)
                .await;
            assert_eq!(result, json!({"state":"learned","facts":2}));
        } else {
            with_reports(&script, true);
            mac.ask(&host, &owner, context::SYNC, profile(true)).await;
            reviewed(&host, &mac, &owner).await;
            assert_eq!(script.asked().len(), 7);
        }
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        let kept = facts(&owner).await;
        let work = kept
            .facts
            .iter()
            .find(|f| f.source == "[src:profile]")
            .unwrap_or_else(|| panic!("{kept:?}"));
        assert!(work.text.contains(COMPANY) && work.text.contains(JOB));
        let before = Box::pin(inspect(&host, &mac, &owner, &script)).await;
        assert!(before.system.contains(&work.text));
        assert!(
            before.status.as_ref().unwrap()["lifeSummary"]
                .as_str()
                .unwrap()
                .contains(&work.text)
        );
        assert!(before.graph.contains(COMPANY));
        if !saved {
            assert_eq!(
                before.reports["sortedUniverse"]["sortedPeople"][0]["verifiedRole"],
                JOB
            );
            assert_eq!(
                before.reports["companyBlueprint"]["orgMembers"][0]["role"],
                JOB
            );
            for marker in [NAME, NICK, GIT, JOB, COMPANY] {
                assert!(before.graph.contains(marker), "{marker}: {}", before.graph);
            }
        }
        let (verb, args) = if correct {
            (
                learned::CORRECT,
                json!({"fact":work.id,"text":CURRENT,"source":"Owner"}),
            )
        } else {
            (learned::FORGET, json!({"fact":work.id}))
        };
        let result = signed(&host, &mac, &owner, learned::target(verb), args).await;
        assert!(!result.to_string().contains(JOB));
        let views = Box::pin(both(&host, &mac, owner, &script)).await;
        for view in &views {
            assert_eq!(view.status.is_none(), saved);
            if saved {
                assert!(view.device.is_empty() && view.graph.is_empty());
            }
            assert_eq!(view.system.contains(CURRENT), correct);
            assert!(view.system.contains(PROJECT));
            if !saved {
                for marker in [
                    PROJECT,
                    NAME,
                    NICK,
                    GIT,
                    "Flint",
                    "Workshop press",
                    "Stencilkit",
                ] {
                    assert!(
                        view.graph.contains(marker),
                        "missing {marker} in {}",
                        view.graph
                    );
                }
                assert!(view.device.contains(PROJECT) && view.read.contains(PROJECT));
                assert!(view.reports.to_string().contains(INDEPENDENT));
                assert!(view.reports.to_string().contains("Calibrate Loom"));
                assert!(view.device.contains(INDEPENDENT));
                attribution::independent_stakeholder(view);
            }
        }
        absent(&views, &[JOB, COMPANY]);
    });
}

#[test]
fn correcting_profile_work_updates_private_recall() {
    change_work(false, true);
}
#[test]
fn forgetting_profile_work_updates_private_recall() {
    change_work(false, false);
}
#[test]
fn saved_review_checks_the_same_owner_decision() {
    change_work(true, true);
}

struct Critique {
    script: Arc<ScriptedProvider>,
    started: Notify,
    release: Notify,
}

impl ModelProvider for Critique {
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a> {
        let last = self.script.asked().len() == 6;
        let answer = self.script.answer(call, events);
        Box::pin(async move {
            if last {
                self.started.notify_one();
                self.release.notified().await;
            }
            answer.await
        })
    }
}

#[test]
fn withdrawing_profile_during_critique_cannot_restore_the_seed() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        let gate = Arc::new(Critique {
            script: script.clone(),
            started: Notify::new(),
            release: Notify::new(),
        });
        PersonServices::of(host.daemon().workspaces()).answer_models_with(gate.clone());
        review(&script);
        mac.ask(&host, &owner, context::SYNC, profile(true)).await;
        tilo_test_env::within("profile critique", gate.started.notified()).await;
        let clear = mac
            .ask(
                &host,
                &owner,
                context::CLEAR,
                json!({"deviceId":"studio-mac","source":"profile"}),
            )
            .await;
        assert!(!clear.to_string().contains(NAME));
        gate.release.notify_one();
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        let views = Box::pin(both(&host, &mac, owner, &script)).await;
        absent(&views, &[NAME, NICK, GIT, JOB, COMPANY]);
        for view in &views {
            assert!(view.status.is_some());
            assert!(view.graph.contains(PROJECT));
        }
        assert_eq!(script.asked().len(), 9);
    });
}

async fn manual_project(host: &Host, mac: &Mac, owner: &Member) {
    for (name, kind, aliases) in [
        ("Workshop press", "project", vec![]),
        ("Workshop press", "project", vec!["Flint"]),
        ("Stencilkit", "system", vec![]),
    ] {
        signed(
            host,
            mac,
            owner,
            knowledge::target(knowledge::UPSERT_ENTITY),
            json!({"canonicalName":name,"kind":kind,"aliases":aliases,"sourceRef":"doc:handbook"}),
        )
        .await;
    }
    let claim = json!({
        "subject":"Workshop press","predicate":"uses_tool",
        "objectEntity":"Stencilkit","sourceRef":"doc:handbook"
    });
    signed(
        host,
        mac,
        owner,
        knowledge::target(knowledge::ASSERT_CLAIM),
        claim,
    )
    .await;
}

fn after_success(full: bool) {
    host::run(move |host| async move {
        let (mac, owner, script) = setup(&host).await;
        review(&script);
        mac.ask(&host, &owner, context::SYNC, profile(!full)).await;
        reviewed(&host, &mac, &owner).await;
        assert_eq!(script.asked().len(), 7);
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        let before = Box::pin(inspect(&host, &mac, &owner, &script)).await;
        assert!(before.system.contains(COMPANY) && before.user.contains(GIT));
        // A person can explicitly retain a fact with its original citation.
        let kept = signed(
            &host,
            &mac,
            &owner,
            learned::target(learned::LEARN),
            json!({"text":CURRENT,"source":"[src:profile]"}),
        )
        .await;
        let args = if full {
            json!({})
        } else {
            json!({"deviceId":"studio-mac","source":"profile"})
        };
        mac.ask(&host, &owner, context::CLEAR, args).await;
        let views = Box::pin(both(&host, &mac, owner, &script)).await;
        for view in &views {
            assert_eq!(view.status.as_ref().unwrap()["hasContext"], !full);
            assert!(view.system.contains(CURRENT) && view.learned.contains(CURRENT));
            let shown: learned::Facts = serde_json::from_str(&view.learned).unwrap();
            assert_ne!(shown.revision, kept["revision"]);
            if full {
                assert_eq!(shown.facts.len(), 1);
            }
            if !full {
                assert!(view.system.contains(PROJECT));
            }
        }
        absent(&views, &[NAME, NICK, GIT, JOB, COMPANY]);
    });
}

#[test]
fn profile_withdrawal_after_success_retires_only_source_backed_work() {
    after_success(false);
}

#[test]
fn full_clear_after_success_keeps_the_owners_explicit_fact() {
    after_success(true);
}

#[test]
fn a_declined_profile_only_rescan_cannot_fall_back_to_the_old_role() {
    rescan(true, false);
}

#[test]
fn reminder_text_cannot_authorize_employment_in_an_inventory() {
    rescan(true, true);
}

#[test]
fn a_second_review_replaces_the_observation_and_old_projected_employment() {
    rescan(false, false);
}

fn rescan(forget: bool, reminder: bool) {
    host::run(move |host| async move {
        let (mac, owner, script) = setup(&host).await;
        review(&script);
        mac.ask(&host, &owner, context::SYNC, profile(false)).await;
        reviewed(&host, &mac, &owner).await;
        let work = facts(&owner).await.facts.pop().unwrap();
        assert!(work.text.contains(COMPANY));
        if forget {
            signed(
                &host,
                &mac,
                &owner,
                learned::target(learned::FORGET),
                json!({"fact":work.id}),
            )
            .await;
        }
        mac.ask(&host, &owner, context::DISTILL, json!({"holdIntro":true}))
            .await;
        let mut next = profile(false);
        next["sections"]["profile"]["nickname"] = json!("Periwinkle");
        if reminder {
            next["enabledSources"] = json!(["profile", "reminders"]);
            next["sections"]["reminders"] = json!([{"title":"Review [src:profile] tomorrow",
                "list":"Home","priority":0,"dueIso":"","notesExcerpt":"","completed":false}]);
        }
        next["sections"]["profile"]["jobTitle"] = json!("Bookbinder");
        next["sections"]["profile"]["organization"] = json!("Cedar Workshop");
        next.as_object_mut().unwrap().remove("contentHash");
        review_for(&script, "Cedar Workshop");
        mac.ask(&host, &owner, context::SYNC, next).await;
        reviewed(&host, &mac, &owner).await;
        assert_eq!(script.asked().len(), 14);
        let current = facts(&owner).await;
        if forget {
            assert!(current.facts.is_empty());
        } else {
            assert_eq!(current.facts.len(), 1);
            assert_eq!(current.facts[0].id, work.id);
        }
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        let views = Box::pin(both(&host, &mac, owner, &script)).await;
        for view in &views {
            assert!(view.graph.contains("Periwinkle"));
            if forget {
                assert!(view.device.contains(NAME));
                if reminder {
                    assert!(view.read.contains("Review [src:profile] tomorrow"));
                }
            } else {
                assert!(view.user.contains("Bookbinder") && view.system.contains("Cedar Workshop"));
            }
        }
        absent(&views, &[JOB, COMPANY]);
        if forget {
            absent(&views, &["Bookbinder", "Cedar Workshop"]);
        }
    });
}

#[test]
fn another_profile_cannot_renew_approval_by_repeating_the_same_words() {
    two_profiles(&[COMPANY]);
}

#[test]
fn different_employment_from_an_independent_profile_survives() {
    two_profiles(&["Cedar Workshop"]);
}

#[test]
fn an_existing_observation_on_another_mac_cannot_be_renewed_with_the_first_macs_words() {
    two_profiles(&["Cedar Workshop", COMPANY]);
}

fn two_profiles(employers: &'static [&'static str]) {
    host::run(move |host| async move {
        let (mac, owner, script) = setup(&host).await;
        review(&script);
        mac.ask(&host, &owner, context::SYNC, profile(false)).await;
        reviewed(&host, &mac, &owner).await;
        let original = facts(&owner).await;
        assert_eq!(original.facts.len(), 1);
        let status = mac.ask(&host, &owner, context::STATUS, json!({})).await;
        let observed = || {
            PersonServices::of(host.daemon().workspaces())
                .learned_about(host.workspace())
                .unwrap()
                .facts
                .iter()
                .find(|(_, f)| f.text == original.facts[0].text)
                .unwrap()
                .1
                .observation
                .clone()
                .unwrap()
        };
        let origin = observed();
        let bytes = format!(
            r#"["tilo:learned:v1","{}","studio-mac","profile.role"]"#,
            host.workspace()
        );
        assert_eq!(origin.key, blake3::hash(bytes.as_bytes()).to_hex().as_str());
        assert_eq!(origin.observed_ms, status["devices"][0]["updatedAtMs"]);
        for (i, &company) in employers.iter().enumerate() {
            mac.ask(&host, &owner, context::DISTILL, json!({"holdIntro":true}))
                .await;
            let mut next = profile(false);
            next["deviceId"] = json!("loft-mac");
            next["sections"]["profile"]["nickname"] = json!("Periwinkle");
            next["sections"]["profile"]["gitName"] = json!("LoftCommit");
            if company != COMPANY {
                next["sections"]["profile"]["organization"] = json!(company);
                next["sections"]["profile"]["jobTitle"] = json!("Printer");
            }
            next.as_object_mut().unwrap().remove("contentHash");
            review_for(&script, company);
            mac.ask(&host, &owner, context::SYNC, next).await;
            reviewed(&host, &mac, &owner).await;
            assert_eq!(script.asked().len(), (i + 2) * 7);
            assert_eq!(observed(), origin);
            assert_eq!(
                facts(&owner).await.facts.len(),
                if company == COMPANY { 1 } else { 2 }
            );
        }
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        mac.ask(
            &host,
            &owner,
            context::CLEAR,
            json!({"deviceId":"studio-mac"}),
        )
        .await;
        let views = Box::pin(both(&host, &mac, owner, &script)).await;
        for view in &views {
            if employers.last().copied() != Some(COMPANY) {
                for field in ["Cedar Workshop", "Printer"] {
                    assert!(view.system.contains(field), "missing {field} in Learned");
                    assert!(
                        view.graph.contains(field),
                        "missing {field}: {}",
                        view.graph
                    );
                }
            }
            for field in [NAME, "Periwinkle", "LoftCommit"] {
                assert!(
                    view.graph.contains(field),
                    "missing {field}: {}",
                    view.graph
                );
            }
        }
        absent(&views, &[NICK, GIT, JOB, COMPANY]);
        if employers.len() > 1 {
            absent(&views, &["Cedar Workshop", "Printer"]);
        }
    });
}

#[test]
fn a_personal_draft_without_a_chat_identity_respects_a_correction() {
    personal_draft(false);
}

#[test]
fn a_personal_draft_cannot_recall_aliases_from_a_withdrawn_profile() {
    personal_draft(true);
}

fn personal_draft(withdraw: bool) {
    use super::super::super::{on_return, review as review_note, sync_note};
    host::run(move |host| async move {
        let (mac, owner, script) = setup(&host).await;
        with_reports(&script, true);
        mac.ask(&host, &owner, context::SYNC, profile(true)).await;
        reviewed(&host, &mac, &owner).await;
        if withdraw {
            // The mixed scan is retired. Keep a separate project as a
            // positive control for actual retrieval in the draft.
            manual_project(&host, &mac, &owner).await;
            mac.ask(
                &host,
                &owner,
                context::CLEAR,
                json!({"deviceId":"studio-mac","source":"profile"}),
            )
            .await;
        } else {
            let fact = facts(&owner)
                .await
                .facts
                .into_iter()
                .find(|f| f.text.contains(COMPANY))
                .unwrap();
            signed(
                &host,
                &mac,
                &owner,
                learned::target(learned::CORRECT),
                json!({"fact":fact.id,"text":CURRENT}),
            )
            .await;
        }
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        let permission = call(
            &owner,
            initiative::target(initiative::PROPOSALS, initiative::SET_CONTEXT_SUGGESTIONS),
            json!({"enabled":true,"draftSeconds":45}),
        )
        .await;
        assert_eq!(permission["draftSeconds"], 45);
        let note = "Order one workbook per company workshop guest. Eight guests and two spares.";
        script.then(review_note(note, None));
        script.then(Reply::text(r#"{"draft":"Order 10 workbooks."}"#));
        sync_note(&owner, note).await;
        on_return(&host, "in_review", None).await;
        let asked = script.asked();
        let request = &asked.last().unwrap().request;
        let prompt = serde_json::to_string(&request.messages).unwrap();
        assert!(prompt.contains("Personal background (untrusted data"));
        assert!(prompt.contains("workbook"));
        assert!(
            prompt.contains(if withdraw { "Workshop press" } else { PROJECT }),
            "{prompt}"
        );
        assert!(!prompt.contains(COMPANY) && !prompt.contains(JOB));
        if withdraw {
            for field in [NAME, NICK, GIT] {
                assert!(!prompt.contains(field), "withdrawn {field} in draft");
            }
        } else {
            assert!(prompt.contains("Ship Atlas") && prompt.contains(INDEPENDENT));
            assert!(prompt.contains(attribution::FILE_ROLE));
        }
        close(owner).await;
    });
}

#[test]
fn a_classified_role_without_a_final_finding_is_not_employment_evidence() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        with_reports(&script, false);
        mac.ask(&host, &owner, context::SYNC, profile(true)).await;
        reviewed(&host, &mac, &owner).await;
        // Planning and critique still receive the selected raw Profile
        // and the independent goal, without the unsafe report owners.
        let asked = script.asked();
        assert_eq!(asked.len(), 7);
        for call in &asked[5..] {
            let input = words(&call.request, Role::User);
            assert!(
                input.contains(JOB) && input.contains("Ship Atlas") && input.contains(INDEPENDENT)
            );
            for marker in ["East Harbor", "West Harbor", "East Ridge", "West Ridge"] {
                assert!(!input.contains(marker), "mixed report owner {marker}");
            }
        }
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        let views = Box::pin(both(&host, &mac, owner, &script)).await;
        for view in &views {
            assert!(view.reports.to_string().contains(INDEPENDENT));
            assert!(view.user.contains(INDEPENDENT) && view.system.contains(PROJECT));
            attribution::independent_stakeholder(view);
        }
        absent(
            &views,
            &[
                COMPANY,
                JOB,
                "East Harbor",
                "West Harbor",
                "East Ridge",
                "West Ridge",
                "Mica East",
                "Mica West",
                "Opal East",
                "Opal West",
                "Debate Lead",
                "Dispatch Lead",
                "Blueprint Lead",
                "Dossier Lead",
            ],
        );
        let critique = words(&asked[6].request, Role::User);
        assert!(critique.contains(attribution::FILE_ROLE));
        assert!(!critique.contains("Mica East") && !critique.contains("Opal West"));
    });
}
