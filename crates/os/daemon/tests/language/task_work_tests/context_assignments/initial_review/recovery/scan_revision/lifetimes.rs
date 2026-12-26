use super::*;

fn cleared_prefix(clear: Value) {
    host::run(move |host| async move {
        let mac = Mac::pair(&host).await;
        let owner = mac.connect(&host).await;
        let mut parts = notes_and_reminders("opening", false, false);
        let sign = |args: &Value| mac.signed(host.workspace(), context::SYNC, args);
        let old = [sign(&parts[0]), sign(&parts[1])];
        assert_eq!(accepted(&owner, &old[0]).await["hasContext"], false);
        mac.ask(&host, &owner, context::CLEAR, clear).await;
        close(owner).await;
        let script = ScriptedProvider::answering([]);
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        // The reply to part zero was lost. The old sender still has both parts.
        let opening = owner.send(old[0].clone()).await;
        let finish = owner.send(old[1].clone()).await;
        assert_eq!(status(&host, &mac, &owner).await["hasContext"], false);
        assert!(matches!(opening, Err(ActionCallError::Refused { .. })));
        assert!(matches!(finish, Err(ActionCallError::Refused { .. })));
        let observed = revision(&host, &mac, &owner).await;
        for part in &mut parts {
            part["transfer"]["id"] = json!("deliberate");
            part["scanRevision"] = observed.clone();
            accepted(&owner, &sign(part)).await;
        }
        assert_eq!(status(&host, &mac, &owner).await["hasContext"], true);
        assert!(script.asked().is_empty());
        close(owner).await;
    });
}

#[test]
fn clearing_only_staging_prevents_redelivery_after_restart() {
    cleared_prefix(json!({}));
}

#[test]
fn clearing_a_source_in_the_missing_part_revokes_the_whole_transfer() {
    cleared_prefix(json!({"deviceId":"studio-mac","source":"notes"}));
}

fn base(inventory: &Value, id: &str) -> Value {
    inventory["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["deviceId"] == id)
        .unwrap()["contentHash"]
        .clone()
}

#[test]
fn a_conditional_update_cannot_cross_erasure_even_if_the_same_bytes_return_twice() {
    host::run(|host| async move {
        let mac = Mac::pair(&host).await;
        let owner = mac.connect(&host).await;
        let mut original = scan(false).remove(0);
        let sign = |args: &Value| mac.signed(host.workspace(), context::SYNC, args);
        let hash = |inventory: &Value| base(inventory, "studio-mac");
        let a = hash(&accepted(&owner, &sign(&original)).await);
        let mut delta = original.clone();
        delta["baseHash"] = a.clone();
        delta["clearDisabled"] = json!(false);
        delta["sections"]["notes"][0]["excerpt"] = json!("The former studio closed.");
        let old = sign(&delta);
        let b = hash(&accepted(&owner, &old).await);
        assert_ne!(a, b);
        mac.ask(
            &host,
            &owner,
            context::CLEAR,
            json!({"deviceId":"studio-mac"}),
        )
        .await;
        close(owner).await;
        let script = ScriptedProvider::answering([]);
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        original["scanRevision"] = revision(&host, &mac, &owner).await;
        let restored = hash(&accepted(&owner, &sign(&original)).await);
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        let view = mac
            .ask(
                &host,
                &owner,
                context::READ,
                json!({"deviceId":"studio-mac"}),
            )
            .await;
        assert_eq!(view["devices"][0]["summary"]["contentHash"], restored);
        let reply = owner.send(old).await;
        assert!(
            matches!(reply, Err(ActionCallError::Refused { .. })),
            "retired delta was accepted"
        );
        assert_ne!(restored, a);
        assert_eq!(hash(&status(&host, &mac, &owner).await), restored);
        let mut current = delta.clone();
        current["baseHash"] = restored.clone();
        let newer = hash(&accepted(&owner, &sign(&current)).await);
        assert_ne!(newer, b);
        assert_eq!(hash(&accepted(&owner, &sign(&current)).await), newer);
        current["sections"] = original["sections"].clone();
        current["baseHash"] = newer;
        assert_eq!(hash(&accepted(&owner, &sign(&current)).await), restored);
        assert!(matches!(
            owner.send(sign(&delta)).await,
            Err(ActionCallError::Refused { .. })
        ));
        refused(&owner, sign(&scan(false)[0])).await;
        assert!(script.asked().is_empty());
        close(owner).await;
    });
}

// Ordinary phone updates have neither a base nor a scan observation.
fn phone(id: &str, zone: &str) -> Value {
    json!({"deviceId":id,"deviceName":"Phone","platform":"ios","osVersion":"iOS",
        "enabledSources":["profile"],"clearDisabled":false,"contentHash":"phone-content",
        "sections":{"profile":{"computerName":"Phone","timezone":zone}}})
}

#[test]
fn an_independent_verified_phone_keeps_only_its_surviving_selection() {
    host::run(|host| async move {
        let mac = Mac::pair(&host).await;
        let owner = mac.connect(&host).await;
        let mobile = Mac::pair(&host).await;
        let reader = mobile.connect(&host).await;
        let first = mobile
            .ask(
                &host,
                &reader,
                context::SYNC,
                phone("iphone-main", "Europe/Berlin"),
            )
            .await;
        let before = base(&first, "iphone-main");
        let mut desktop = phone("desktop", "Europe/London");
        desktop["platform"] = json!("macos");
        desktop["clearDisabled"] = json!(true);
        desktop["enabledSources"] = json!(["notes", "profile"]);
        desktop["sections"]["notes"] = scan(false)[0]["sections"]["notes"].clone();
        mac.ask(&host, &owner, context::SYNC, desktop).await;
        let cleared = mac
            .ask(&host, &owner, context::CLEAR, json!({"deviceId":"desktop"}))
            .await;
        assert_eq!(base(&cleared, "iphone-main"), before);
        close(owner).await;
        close(reader).await;
        let script = ScriptedProvider::answering([]);
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        let reader = mobile.connect(&host).await;
        let update = phone("iphone-main", "Europe/Paris");
        let send = |payload: &Value| mobile.signed(host.workspace(), context::SYNC, payload);
        let mut delta = update.clone();
        delta["baseHash"] = before.clone();
        delta["sections"]["profile"]["timezone"] = json!("Europe/Vienna");
        let applied = accepted(&reader, &send(&delta)).await;
        assert_ne!(base(&applied, "iphone-main"), before);
        let current = accepted(&reader, &send(&update)).await;
        assert_ne!(base(&current, "iphone-main"), base(&applied, "iphone-main"));
        refused(&owner, mac.signed(host.workspace(), context::SYNC, &update)).await;
        refused(&reader, send(&phone("other", "Europe/Paris"))).await;
        let mut wider = update.clone();
        wider["enabledSources"] = json!(["notes", "profile"]);
        wider["sections"]["notes"] = scan(false)[0]["sections"]["notes"].clone();
        refused(&reader, send(&wider)).await;
        mac.ask(&host, &owner, context::CLEAR, json!({"source":"profile"}))
            .await;
        refused(&reader, send(&update)).await;
        assert!(
            !status(&host, &mac, &owner).await["hasContext"]
                .as_bool()
                .unwrap()
        );
        close(reader).await;
        close(owner).await;
    });
}

#[test]
fn a_new_pending_phone_has_no_continuity_with_the_sealed_prefix() {
    host::run(|host| async move {
        let mac = Mac::pair(&host).await;
        let owner = mac.connect(&host).await;
        let mobile = Mac::pair(&host).await;
        let reader = mobile.connect(&host).await;
        mac.ask(&host, &owner, context::SYNC, scan(false).remove(0))
            .await;
        mac.ask(&host, &owner, context::CLEAR, json!({})).await;
        let initial = revision(&host, &mac, &owner).await;
        let mut batches = scan(true);
        for part in &mut batches {
            part["scanRevision"] = initial.clone();
        }
        mac.ask(&host, &owner, context::SYNC, batches.remove(0))
            .await;
        let other = mobile
            .ask(
                &host,
                &reader,
                context::SYNC,
                phone("iphone", "Europe/Paris"),
            )
            .await;
        assert_eq!(revision(&host, &mac, &owner).await, initial);
        assert!(matches!(
            mac.send(host.workspace(), &owner, context::SYNC, batches.remove(0))
                .await,
            Err(ActionCallError::Refused { .. })
        ));
        let result = status(&host, &mac, &owner).await;
        assert_eq!(result["devices"].as_array().unwrap().len(), 1);
        assert_eq!(base(&result, "iphone"), base(&other, "iphone"));
        close(reader).await;
        close(owner).await;
    });
}

#[test]
fn an_old_device_label_without_a_proven_sender_cannot_continue_after_withdrawal() {
    host::run(|host| async move {
        let mac = Mac::pair(&host).await;
        let owner = mac.connect(&host).await;
        let services = PersonServices::of(host.daemon().workspaces());
        // The ordinary older slot has sealed data and no proof of the sender.
        let original = phone("legacy", "Europe/London");
        services
            .sync_device_context(
                (&services.device_person(), Some(host.workspace())),
                serde_json::from_value(original).unwrap(),
            )
            .await
            .unwrap();
        drop(services);
        mac.ask(
            &host,
            &owner,
            context::SYNC,
            phone("other", "Europe/Berlin"),
        )
        .await;
        let prior = mac
            .ask(&host, &owner, context::CLEAR, json!({"deviceId":"other"}))
            .await;
        let before = base(&prior, "legacy");
        let mut update = phone("legacy", "Europe/Paris");
        refused(&owner, mac.signed(host.workspace(), context::SYNC, &update)).await;
        update["baseHash"] = before.clone();
        assert!(matches!(
            mac.send(host.workspace(), &owner, context::SYNC, update)
                .await,
            Err(ActionCallError::Refused { .. })
        ));
        assert_eq!(base(&status(&host, &mac, &owner).await, "legacy"), before);
        close(owner).await;
    });
}

#[test]
fn clearing_a_different_selection_leaves_the_staged_transfer_intact() {
    host::run(|host| async move {
        let mac = Mac::pair(&host).await;
        let owner = mac.connect(&host).await;
        let mut parts = notes_and_reminders("separate", false, false).into_iter();
        mac.ask(
            &host,
            &owner,
            context::SYNC,
            phone("other", "Europe/Berlin"),
        )
        .await;
        mac.ask(&host, &owner, context::SYNC, parts.next().unwrap())
            .await;
        mac.ask(&host, &owner, context::CLEAR, json!({"source":"profile"}))
            .await;
        close(owner).await;
        let script = ScriptedProvider::answering([]);
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        let saved = mac
            .ask(&host, &owner, context::SYNC, parts.next().unwrap())
            .await;
        assert_eq!(saved["devices"].as_array().unwrap().len(), 1);
        assert_eq!(saved["devices"][0]["deviceId"], "studio-mac");
        assert_eq!(
            saved["devices"][0]["presentSources"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        close(owner).await;
    });
}

#[test]
fn a_mac_prefix_waits_for_the_paid_phone_answer_then_finishes_once() {
    use super::super::super::reviewed;
    use super::super::{
        limits::InFlight,
        selection::{finish_intro, hold, learned_once, quick},
    };
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(before_scan(&host)).await;
        finish_intro(&owner).await;
        let mobile = Mac::pair(&host).await;
        let reader = mobile.connect(&host).await;
        mac.ask(&host, &owner, context::SYNC, scan(true).remove(0))
            .await;
        mac.ask(&host, &owner, context::CLEAR, json!({})).await;
        quick(&script);
        mobile
            .ask(
                &host,
                &reader,
                context::SYNC,
                phone("iphone-main", "Europe/Berlin"),
            )
            .await;
        reviewed(&host).await;
        assert_eq!(balance(&host), (1, 0));
        hold(&host, &mac, &owner).await;
        let initial = revision(&host, &mac, &owner).await;
        let mut parts = scan(true);
        for part in &mut parts {
            part["scanRevision"] = initial.clone();
        }
        mac.ask(&host, &owner, context::SYNC, parts.remove(0)).await;
        let last = parts.remove(0);
        let gate = Arc::new(InFlight {
            script: script.clone(),
            at: 2,
            started: tokio::sync::Notify::new(),
            resume: tokio::sync::Notify::new(),
        });
        quick(&script);
        PersonServices::of(host.daemon().workspaces()).answer_models_with(gate.clone());
        mobile
            .ask(
                &host,
                &reader,
                context::SYNC,
                phone("iphone-main", "Europe/Paris"),
            )
            .await;
        tilo_test_env::within("the second phone handoff", gate.started.notified()).await;
        let pending = status(&host, &mac, &owner).await;
        assert_eq!(pending["scanRevision"], initial);
        assert_eq!(pending["devices"][0]["distillationPending"], true);
        assert!(matches!(
            mac.send(host.workspace(), &owner, context::SYNC, last.clone())
                .await,
            Err(ActionCallError::Refused { .. })
        ));
        gate.resume.notify_one();
        reviewed(&host).await;
        let settled = status(&host, &mac, &owner).await;
        assert_eq!(settled["devices"].as_array().unwrap().len(), 1);
        assert_eq!(base(&settled, "iphone-main"), base(&pending, "iphone-main"));
        assert_eq!(balance(&host), (2, 0));
        assert_eq!(script.asked().len(), 2);
        // Receiver proof only. The client discards its proof on refusal.
        studio_review(&script);
        let final_request = mac.signed(host.workspace(), context::SYNC, &last);
        accepted(&owner, &final_request).await;
        learned_once(&host, &owner, &script, 2).await;
        close(reader).await;
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        let receipt = accepted(&owner, &final_request).await;
        assert_eq!(receipt["distillationPending"], false);
        assert_eq!(balance(&host), (9, 0));
        assert_eq!(script.asked().len(), 9);
        close(owner).await;
    });
}
