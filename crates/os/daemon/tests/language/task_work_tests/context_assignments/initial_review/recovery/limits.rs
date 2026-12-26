//! The owner changes the daily limit using the ordinary workspace roster action.
use super::*;
use tokio::sync::Notify;

pub(super) fn unmetered(o: &Value) -> Value {
    assert_eq!(o["state"], "fullOffered", "{o}");
    assert_eq!(o["version"], 3);
    assert_eq!(o["approval"], "retryFailedSavedContextOnceUnmetered");
    assert_eq!(o["dayLimitMicros"], "unmetered");
    assert_eq!(o["maxCalls"], 7);
    assert_eq!(o["enabledSources"], json!(["notes"]));
    assert_eq!(o["notesScope"], "mixedSavedExcerpts");
    json!({"version":3,"approval":o["approval"],"offerId":o["offerId"],"expiresAtMs":o["expiresAtMs"]})
}

async fn charged(host: &Host, micros: u64) {
    assert_eq!(balance(host), (micros, 0));
    let record = collab_types::workspace_document_id(tilo_workspace_agent::KIND);
    let roster = host
        .daemon()
        .workspaces()
        .read_resource::<tilo_workspace_agent::WorkspaceAgents>(
            host.workspace(),
            (tilo_workspace_agent::OWNER, record.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let scout = roster.agents.iter().find(|a| a.id.0 == "scout").unwrap();
    assert_eq!(scout.spend_limit_micros, None);
    assert_eq!(scout.spent_on(&tilo_app_host::agents::today()), micros);
}

async fn changed(host: &Host, mac: &Mac, owner: &Member, request: Value) {
    assert_eq!(
        mac.ask(host, owner, context::ANALYZE_ONCE, request).await,
        json!({"state":"notStarted","reason":"changed"})
    );
}

#[test]
fn changing_the_limit_never_promotes_a_choice_or_starts_a_review() {
    host::run(|host| async move {
        let (mac, owner, script, finite) = Box::pin(ready_to_choose(&host)).await;
        limit(&host, &owner, 0).await;
        assert_eq!(
            offer(&host, &mac, &owner).await,
            json!({"state":"held","reason":"spendLimitRequired"})
        );
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, finite.clone())
                .await,
            json!({"state":"notStarted","reason":"spendLimitRequired"})
        );
        limit(&host, &owner, 50_000_000).await;
        changed(&host, &mac, &owner, finite).await;
        let mut capped = approval(&offer(&host, &mac, &owner).await);
        set_limit(&host, &owner, None).await;
        no_dispatch(&host, &script).await;
        changed(&host, &mac, &owner, capped.clone()).await;
        capped["approval"] = json!("retryFailedSavedContextOnceUnmetered");
        changed(&host, &mac, &owner, capped).await;
        let old = unmetered(&offer(&host, &mac, &owner).await);
        for wrong in [
            "retryFailedSavedContextOnce",
            "learnFromSavedContextOnce",
            "learnFromSavedContextOnceUnmetered",
        ] {
            let mut mismatch = old.clone();
            mismatch["approval"] = json!(wrong);
            changed(&host, &mac, &owner, mismatch).await;
        }
        limit(&host, &owner, 50_000_000).await;
        changed(&host, &mac, &owner, old.clone()).await;
        set_limit(&host, &owner, None).await;
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        changed(&host, &mac, &owner, old).await;
        let request = unmetered(&offer(&host, &mac, &owner).await);
        no_dispatch(&host, &script).await;
        charged(&host, 12).await;
        assert!(facts(&owner).await.facts.is_empty());

        studio_review(&script);
        let result = mac
            .ask(&host, &owner, context::ANALYZE_ONCE, request.clone())
            .await;
        assert_eq!(result, json!({"state":"learned","facts":2}));
        assert_eq!(script.asked().len(), 13);
        assert!(
            script.asked()[6..]
                .iter()
                .all(|q| q.protected && q.request.tools.is_empty())
        );
        charged(&host, 19).await;
        close(owner).await;
        let cold = ScriptedProvider::answering([]);
        restart(&host, &cold).await;
        let owner = mac.connect(&host).await;
        assert_eq!(offer(&host, &mac, &owner).await, result);
        assert_eq!(facts(&owner).await.facts.len(), 2);
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, request).await,
            json!({"state":"held","reason":"alreadyAttempted"})
        );
        assert!(cold.asked().is_empty());
        charged(&host, 19).await;
        close(owner).await;
    });
}

// Pause a real protected handoff, leaving its measured response outstanding.
pub(super) struct InFlight {
    pub(super) script: Arc<ScriptedProvider>,
    pub(super) at: usize,
    pub(super) started: Notify,
    pub(super) resume: Notify,
}

impl ModelProvider for InFlight {
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a> {
        let answer = self.script.answer(call, events);
        Box::pin(async move {
            if self.script.asked().len() == self.at {
                self.started.notify_one();
                self.resume.notified().await;
            }
            answer.await
        })
    }
}

fn edit_during_review(at: usize) {
    host::run(move |host| async move {
        let (mac, owner, first) = setup(&host).await;
        failed(&host, &mac, &owner, &first, scan(false)).await;
        let request = unmetered(&offer(&host, &mac, &owner).await);
        let editor = host.member("Workspace owner", host.workspace()).await;
        let gate = Arc::new(InFlight {
            script: ScriptedProvider::answering([]),
            at,
            started: Notify::new(),
            resume: Notify::new(),
        });
        studio_review(&gate.script);
        PersonServices::of(host.daemon().workspaces()).answer_models_with(gate.clone());
        let submit = mac.ask(&host, &owner, context::ANALYZE_ONCE, request.clone());
        let edit = async {
            tilo_test_env::within("a protected review call", gate.started.notified()).await;
            limit(&host, &editor, 0).await;
            set_limit(&host, &editor, None).await;
            gate.resume.notify_one();
        };
        let (reply, ()) = tokio::join!(submit, edit);
        assert_eq!(reply, json!({"state":"consumed"}));
        assert_eq!(gate.script.asked().len(), at);
        assert!(facts(&owner).await.facts.is_empty());
        let spent = 12 + u64::try_from(at).unwrap();
        charged(&host, spent).await;
        close(editor).await;
        close(owner).await;
        restart(&host, &first).await;
        let owner = mac.connect(&host).await;
        assert_eq!(offer(&host, &mac, &owner).await, reply);
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, request).await,
            json!({"state":"held","reason":"alreadyAttempted"})
        );
        assert!(facts(&owner).await.facts.is_empty());
        assert_eq!(first.asked().len(), 6);
        charged(&host, spent).await;
        close(owner).await;
    });
}

#[test]
fn clearing_a_stop_cannot_continue_the_old_review() {
    edit_during_review(1);
}

#[test]
fn clearing_a_stop_during_the_critique_cannot_publish() {
    edit_during_review(7);
}
