//! Inspect the actual private Chat request, including the user-side live
//! context and graph. The provider never repeats facts into Chat history.
use super::super::{profile::words, reviewed};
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
    outline(script);
    let response = json!({"lifeSummary":"Review","relations":[
        {"subject":NAME,"predicate":"works_at","objectEntity":COMPANY,"sourceRefs":["src:profile"]},
        {"subject":PROJECT,"predicate":"uses_tool","objectEntity":"Elm","sourceRefs":["src:file-001"]}
    ]});
    for _ in 0..2 {
        script.then(Reply::text(&response.to_string()).costing(1));
    }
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
    let before = script.asked().len();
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
        json!({"who":who,"body":QUESTION}),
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
    assert_eq!(asked.len(), before + 1);
    let request = &asked[before].request;
    let user = words(request, Role::User);
    assert!(user.contains(QUESTION));
    (words(request, Role::System), user)
}

struct Readback {
    status: Option<Value>,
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
    let services = PersonServices::of(host.daemon().workspaces());
    let device = services
        .person_device_context_for_turn(&services.device_person(), Some(host.workspace()))
        .map(|t| t.0)
        .unwrap_or_default();
    drop(services);
    let graph = recall(host, mac, owner).await;
    let (system, user) = prompt(host, mac, owner, script).await;
    if !graph.is_empty() {
        assert!(user.contains(&graph), "missing live graph: {graph}");
    }
    Readback {
        status,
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
        for (path, text) in ["status", "device", "graph", "system", "user"]
            .into_iter()
            .zip([
                &json!(view.status).to_string(),
                &view.device,
                &view.graph,
                &view.system,
                &view.user,
            ])
        {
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
        for field in fields {
            assert!(seed.contains(field), "{field}: {seed}");
        }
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
            review(&script);
            mac.ask(&host, &owner, context::SYNC, profile(true)).await;
            reviewed(&host).await;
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
        assert!(before.graph.contains(COMPANY));
        if !saved {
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
            assert_eq!(view.system.contains(CURRENT), correct);
            assert!(view.system.contains(PROJECT));
            if !saved {
                assert!(view.graph.contains(PROJECT) && view.graph.contains(NAME));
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
        assert_eq!(script.asked().len(), 9);
    });
}
