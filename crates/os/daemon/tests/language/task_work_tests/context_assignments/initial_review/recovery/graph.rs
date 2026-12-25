//! A graph turn can end the first profile before a plan was ever requested.
use super::*;

async fn first_turn(host: &Host, graph: Option<Reply>) -> (Mac, Member, Arc<ScriptedProvider>) {
    let (mac, owner, script) = setup(host).await;
    limit(host, &owner, 50_000_000).await;
    classify(&script);
    if let Some(reply) = graph {
        script.then(reply);
    }
    mac.ask(host, &owner, context::SYNC, scan(false).remove(0))
        .await;
    failed_review(host).await;
    let hash = failed_version(host, &mac, &owner).await;
    assert_eq!(script.asked().len(), 4);
    let spent = balance(host);
    close(owner).await;
    restart(host, &script).await;
    let owner = mac.connect(host).await;
    assert_eq!(failed_version(host, &mac, &owner).await, hash);
    assert_eq!(script.asked().len(), 4);
    assert_eq!(balance(host), spent);
    (mac, owner, script)
}

#[test]
fn malformed_finished_graph_allows_one_new_choice_after_restart() {
    host::run(|host| async move {
        let (mac, owner, script) =
            Box::pin(first_turn(&host, Some(Reply::text("[").costing(7)))).await;
        let request = approval(&offer(&host, &mac, &owner).await);
        assert_eq!(script.asked().len(), 4);
        assert_eq!(balance(&host), (10, 0));
        studio_review(&script);
        let result = mac
            .ask(&host, &owner, context::ANALYZE_ONCE, request.clone())
            .await;
        assert_eq!(result, json!({"state":"learned","facts":2}));
        assert_eq!(script.asked().len(), 11);
        assert_eq!(balance(&host), (17, 0));
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        assert_eq!(offer(&host, &mac, &owner).await, result);
        assert_eq!(facts(&owner).await.facts.len(), 2);
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, request).await,
            json!({"state":"held","reason":"alreadyAttempted"})
        );
        assert_eq!(script.asked().len(), 11);
        assert_eq!(balance(&host), (17, 0));
        close(owner).await;
    });
}

fn denied(graph: Option<Reply>) {
    host::run(move |host| async move {
        let (mac, owner, script) = Box::pin(first_turn(&host, graph)).await;
        assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
        assert!(facts(&owner).await.facts.is_empty());
        assert_eq!(script.asked().len(), 4);
        close(owner).await;
    });
}

#[test]
fn dropped_graph_response_is_not_a_terminal_answer() {
    denied(None);
}

#[test]
fn partial_graph_with_a_tool_stop_is_not_a_terminal_answer() {
    denied(Some(tool_stop()));
}

#[test]
fn a_json_value_rejected_by_the_graph_schema_is_not_malformed_text() {
    denied(Some(Reply::text(r#"{"people":"none"}"#).costing(7)));
}

#[test]
fn an_audit_rejection_is_not_malformed_text() {
    denied(Some(Reply::text(r#"{"facts":[]}"#).costing(7)));
}

#[test]
fn withdrawing_the_scan_invalidates_the_graph_choice() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(first_turn(&host, Some(malformed()))).await;
        let request = approval(&offer(&host, &mac, &owner).await);
        mac.ask(
            &host,
            &owner,
            context::CLEAR,
            json!({"deviceId":"studio-mac"}),
        )
        .await;
        assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
        let refusal = mac.ask(&host, &owner, context::ANALYZE_ONCE, request).await;
        assert!(matches!(
            refusal["state"].as_str(),
            Some("held" | "notStarted")
        ));
        assert_eq!(script.asked().len(), 4);
        close(owner).await;
    });
}

#[test]
fn a_malformed_saved_graph_spends_the_single_choice() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(first_turn(&host, Some(malformed()))).await;
        let request = approval(&offer(&host, &mac, &owner).await);
        classify(&script);
        script.then(malformed());
        let result = mac
            .ask(&host, &owner, context::ANALYZE_ONCE, request.clone())
            .await;
        assert_eq!(result, json!({"state":"consumed"}));
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        assert_eq!(offer(&host, &mac, &owner).await, result);
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, request).await["reason"],
            "alreadyAttempted"
        );
        assert_eq!(script.asked().len(), 8);
        assert_eq!(balance(&host), (20, 0));
        close(owner).await;
    });
}
