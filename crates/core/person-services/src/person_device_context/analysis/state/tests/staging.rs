//! Only a provably completed transfer may coexist with a saved review.
use super::*;
use crate::fixtures::{caller, host_dispatch, hosted, hosting_device, test_host};
use crate::person_vault::vault_tests::ask_at;
use serde_json::Value;
use tilo_actions::remote::{ActionCallError, person_device_context as context};
use tilo_workspace_service::workspaces::fixtures::remember_admitted;

pub(super) async fn send(
    s: &PersonServices,
    ws: &str,
    cert: &tilo_user_identity::DeviceCert,
    action: &str,
    args: Value,
) -> Result<Value, ActionCallError> {
    ask_at(
        &host_dispatch(s),
        collab_types::WorkspaceId::parse(ws).unwrap(),
        (cert, &caller(cert)),
        context::target(action),
        args,
    )
    .await
}

#[tokio::test]
async fn a_crash_after_commit_leaves_a_verified_prefix_that_requires_no_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    remember_admitted(&owner, &key);
    let who = &owner.user_public_key;
    let (ws, saved, last) = {
        let host = test_host(dir.path(), &key, &owner).await;
        let s = PersonServices::of(host.workspaces());
        let ws = hosted(&s).await.0;
        let (saved, last) = before_cleanup(&s, who, &ws, "original");
        save(&s, who, &saved);
        (ws, saved, last)
    };

    let host = test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let _route = bind(&s);
    let stage = s.uploads_dir(who).join("desk.enc");
    let bytes = std::fs::read(&stage).unwrap();
    let changes = s.device_context_changes();
    let ask = |action, args| send(&s, &ws, &owner, action, args);
    let inspect = || ask(context::ANALYSIS_OFFER, json!({"version":3}));
    // Losing the last acknowledgement is harmless, even across a restart.
    let pending = ask(context::STATUS, json!({})).await.unwrap();
    assert_eq!(pending["distillationPending"], true);
    let decision = accept(
        serde_json::from_value(inspect().await.unwrap()).unwrap(),
        &saved,
    );
    assert_eq!(
        ask(context::SYNC, json!(last)).await.unwrap()["devices"],
        pending["devices"]
    );
    accept(
        serde_json::from_value(inspect().await.unwrap()).unwrap(),
        &saved,
    );
    let mut conflict = json!(last);
    conflict["contentHash"] = json!("different");
    assert!(ask(context::SYNC, conflict).await.is_err());
    assert_eq!(s.load_device_context_store(who).unwrap(), saved);
    assert_eq!(std::fs::read(&stage).unwrap(), bytes);
    assert!(!changes.has_changed().unwrap());

    // Matching filenames or even copied receipt digests do not suffice.
    let seal = s.device_context_key(who);
    let uploads = s.uploads_dir(who);
    let max = crate::person_device_context::MAX_DEVICE_SECTIONS_BYTES;
    let data = accounts::sealed_blob::read(&uploads, &seal, "desk", max)
        .unwrap()
        .unwrap();
    let original: Value = serde_json::from_slice(&data).unwrap();
    for (path, changed) in [
        ("/workspace", json!("different")),
        ("/receipt/id", json!("replacement")),
        ("/receipt/batches/1", json!("wrong")),
        ("/first/transfer/count", json!(4)),
        ("/first/sections/contacts", json!([{"name":"Other"}])),
        ("/first/sections/notes", json!([])),
    ] {
        let mut other = original.clone();
        *other.pointer_mut(path).unwrap() = changed;
        accounts::sealed_blob::write(
            &uploads,
            &seal,
            "desk",
            &serde_json::to_vec(&other).unwrap(),
            max,
        )
        .unwrap();
        assert_eq!(
            inspect().await.unwrap(),
            json!({"state":"held","reason":"incomplete"}),
            "{path}"
        );
    }
    std::fs::write(&stage, b"truncated").unwrap();
    assert_eq!(inspect().await.unwrap()["reason"], "incomplete");
    std::fs::write(&stage, bytes).unwrap();
    // A real receipt is never a substitute for current private authority.
    crate::fixtures::admit(&s, &ws, &owner, 55).await;
    assert!(matches!(
        inspect().await,
        Err(ActionCallError::UnknownAction)
    ));
    assert!(matches!(
        ask(context::ANALYZE_ONCE, json!(decision)).await,
        Err(ActionCallError::UnknownAction)
    ));
    assert_eq!(s.load_device_context_store(who).unwrap(), saved);
}

#[tokio::test]
async fn an_interrupted_replacement_is_still_held_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    remember_admitted(&owner, &key);
    let who = &owner.user_public_key;
    let (ws, saved, decision, mut last) = {
        let host = test_host(dir.path(), &key, &owner).await;
        let s = PersonServices::of(host.workspaces());
        let _route = bind(&s);
        let ws = hosted(&s).await.0;
        let saved = saved_upload(&s, who, &ws, "original");
        save(&s, who, &saved);
        let offered = send(
            &s,
            &ws,
            &owner,
            context::ANALYSIS_OFFER,
            json!({"version":3}),
        )
        .await
        .unwrap();
        let decision = accept(serde_json::from_value(offered).unwrap(), &saved);
        let first = json!({
            "deviceId":"desk","deviceName":"Desk","osVersion":"","platform":"macos",
            "enabledSources":["contacts","notes","reminders"],"clearDisabled":true,
            "sections":{"contacts":[],"reminders":[]},"contentHash":PARTIAL_UPLOAD_HASH,
            "transfer":{"id":"replacement","index":0,"count":2}
        });
        let result = send(&s, &ws, &owner, context::SYNC, first.clone())
            .await
            .unwrap();
        assert_eq!(
            result["devices"][0]["contentHash"],
            saved.devices["desk"].content_hash
        );
        (ws, saved, decision, first)
    };
    let host = test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let _route = bind(&s);
    let ask = |action, args| send(&s, &ws, &owner, action, args);
    let inspect = || ask(context::ANALYSIS_OFFER, json!({"version":3}));
    assert_eq!(
        ask(context::STATUS, json!({})).await.unwrap()["distillationPending"],
        true
    );
    assert_eq!(
        inspect().await.unwrap(),
        json!({"state":"held","reason":"incomplete"})
    );
    assert_eq!(
        ask(context::ANALYZE_ONCE, json!(decision)).await.unwrap(),
        json!({"state":"notStarted","reason":"incomplete"})
    );
    assert_eq!(s.load_device_context_store(who).unwrap(), saved);
    assert!(
        s.person_pending_device_distillation(who, Some(&ws))
            .await
            .is_none()
    );
    // An unrelated device clear and an out-of-order final cannot free the old choice.
    ask(context::CLEAR, json!({"deviceId":"elsewhere"}))
        .await
        .unwrap();
    last["clearDisabled"] = json!(false);
    last["sections"] = json!({"notes":[{"title":"Another version"}]});
    last["contentHash"] = json!("new");
    last["transfer"]["index"] = json!(1);
    last["transfer"]["id"] = json!("unrelated");
    assert!(ask(context::SYNC, last.clone()).await.is_err());
    assert_eq!(inspect().await.unwrap()["reason"], "incomplete");
    assert_eq!(s.load_device_context_store(who).unwrap(), saved);

    // Only the matching transfer can finish. It replaces the slot
    // and cannot inherit an approval for the earlier evidence.
    last["transfer"]["id"] = json!("replacement");
    let new = ask(context::SYNC, last).await.unwrap();
    assert_ne!(
        new["devices"][0]["contentHash"],
        saved.devices["desk"].content_hash
    );
    assert_ne!(
        ask(context::ANALYZE_ONCE, json!(decision)).await.unwrap()["state"],
        "learned"
    );
    assert!(
        s.load_device_context_store(who)
            .unwrap()
            .publication
            .analysis_once
            .is_none()
    );
}

#[tokio::test]
async fn a_second_upload_blocks_the_first_call_and_clearing_it_preserves_the_claim() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    remember_admitted(&owner, &key);
    let host = test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let _route = bind(&s);
    let ws = hosted(&s).await.0;
    let who = &owner.user_public_key;
    let (saved, _) = before_cleanup(&s, who, &ws, "original");
    save(&s, who, &saved);
    let ask = |action, args| send(&s, &ws, &owner, action, args);
    let offered = ask(context::ANALYSIS_OFFER, json!({"version":3}))
        .await
        .unwrap();
    let decision = accept(serde_json::from_value(offered).unwrap(), &saved);
    let input = s
        .claim_analysis_once(who, &ws, &decision, None, &owner.device_public_key)
        .await
        .unwrap();
    let mut claimed = s.load_device_context_store(who).unwrap();
    let first = json!({
        "deviceId":"second","deviceName":"Studio","osVersion":"","platform":"macos",
        "enabledSources":["contacts","notes"],"clearDisabled":true,
        "sections":{"contacts":[]},"contentHash":PARTIAL_UPLOAD_HASH,
        "transfer":{"id":"other","index":0,"count":2}
    });
    ask(context::SYNC, first.clone()).await.unwrap();
    assert_eq!(
        s.begin_learning_stage(&input, 1).await,
        Err(AnalysisHold::Incomplete)
    );
    ask(context::CLEAR, json!({"deviceId":"second"}))
        .await
        .unwrap();
    assert_eq!(
        ask(context::ANALYSIS_OFFER, json!({"version":3}))
            .await
            .unwrap()["state"],
        "consumed"
    );
    assert_eq!(
        ask(context::ANALYZE_ONCE, json!(decision)).await.unwrap()["reason"],
        "alreadyAttempted"
    );
    assert!(matches!(
        ask(context::SYNC, first).await,
        Err(ActionCallError::Refused { .. })
    ));
    // Only the staged selection's delivery boundary changes. Check the
    // complete prior claim, sealed slot and receipt byte for byte.
    claimed.scan_withdrawals = [
        (context::ContextSource::Contacts, 1),
        (context::ContextSource::Notes, 1),
    ]
    .into();
    assert_eq!(s.load_device_context_store(who).unwrap(), claimed);
}
