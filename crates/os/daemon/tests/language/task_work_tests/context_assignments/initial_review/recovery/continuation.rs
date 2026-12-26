//! A paired Mac reads and releases the ordinary briefing on the same connection.
use super::*;

async fn day(owner: &Member) -> Value {
    call(owner, person_day::target(person_day::READ), json!({})).await["intro"]["state"].clone()
}

#[test]
fn the_signed_mac_can_continue_before_finishing_its_introduction() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        assert_eq!(day(&owner).await, "not-started");
        let chat = owner
            .visible_documents(host.workspace(), "so.tilo.chat")
            .await
            .0;
        let mut parts = scan(true).into_iter();
        let staged = mac
            .ask(&host, &owner, context::SYNC, parts.next().unwrap())
            .await;
        assert_eq!(staged["briefingReady"], false);
        assert_eq!(staged["introHeld"], true);
        assert!(script.asked().is_empty());
        studio_review(&script);
        let receipt = mac
            .ask(&host, &owner, context::SYNC, parts.next().unwrap())
            .await;
        super::super::reviewed(&host).await;

        let mut ready = mac.ask(&host, &owner, context::STATUS, json!({})).await;
        assert_eq!(
            ready["devices"][0]["distilledHash"],
            receipt["devices"][0]["contentHash"]
        );
        assert_eq!(ready["devices"][0]["distilledFactsCount"], 2);
        assert_eq!(facts(&owner).await.facts.len(), 2);
        assert!(ready["lifeSummary"].as_str().unwrap().contains(FIRST));
        assert_eq!(ready["distillationPending"], false);
        assert_eq!(ready["distillationStage"], "ready");
        assert_eq!(ready["briefingReady"], true);
        assert_eq!(day(&owner).await, "not-started");
        assert_eq!(
            owner
                .visible_documents(host.workspace(), "so.tilo.chat")
                .await
                .0,
            chat
        );
        assert_eq!(ready["introHeld"], true, "{ready}");

        // A retry is a different action on this resource. A malformed
        // combination cannot release the hold or start another review.
        assert!(matches!(
            mac.send(
                host.workspace(),
                &owner,
                context::DISTILL,
                json!({"holdIntro":false,"retryId":"old"})
            )
            .await,
            Err(ActionCallError::InvalidRequest { .. })
        ));
        assert_eq!(
            mac.ask(&host, &owner, context::STATUS, json!({})).await,
            ready
        );
        let released = mac
            .ask(&host, &owner, context::DISTILL, json!({"holdIntro":false}))
            .await;
        ready["introHeld"] = json!(false);
        assert_eq!(released, ready);
        assert_eq!(
            mac.ask(&host, &owner, context::STATUS, json!({})).await,
            released
        );
        assert_eq!(day(&owner).await, "not-started");
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        assert_eq!(day(&owner).await, "done");
        assert_eq!(script.asked().len(), 7);
        assert_eq!(balance(&host), (7, 0));
        close(owner).await;
    });
}

// Both sections fit the Mac's 384 KiB cap, while together they exceed the
// ordinary 540 KiB transfer limit. No direct Apple Notes provenance.
fn second_scan() -> (Value, Value) {
    let notes: Vec<_> = (0..240).map(|i| json!({
        "title":format!("Studio {i}"), "folder":"Sketches","modifiedIso":"2026-01-03T09:00:00Z",
        "excerpt":"Paper folds. ".repeat(86)
    })).collect();
    let chats: Vec<_> = (0..240)
        .map(|i| {
            json!({
                "contentHash":format!("project-{i}"),"source":"Sketches","project":"Origami",
                "dateIso":"2026-01-02","preview":"Kite folds","fullText":"Blue kites. ".repeat(96)
            })
        })
        .collect();
    let sizes = [&notes, &chats].map(|rows| serde_json::to_vec(rows).unwrap().len());
    assert!(sizes.iter().all(|&size| size <= 384 * 1024));
    assert!(sizes.iter().sum::<usize>() > 540 * 1024);
    let mut batch = json!({"deviceId":"folding-mac","deviceName":"Folding","platform":"macos","osVersion":"15.4",
        "enabledSources":["files","notes"],"clearDisabled":true,"contentHash":"uploading",
        "transfer":{"id":"folds","index":0,"count":2},"sections":{"notes":notes}});
    let first = batch.clone();
    batch["transfer"]["index"] = json!(1);
    batch["clearDisabled"] = json!(false);
    batch["sections"] = json!({"aiChats":chats});
    batch["contentHash"] =
        json!("293d5845a0a31a88c61a71ada9a2011a2131ecda8821c6d0f10470e3f75ee7de");
    (first, batch)
}

#[test]
fn clearing_a_second_staging_only_device_keeps_the_first_paid_receipt() {
    host::run(|host| async move {
        let (mac, owner, script) = before_scan(&host).await;
        limit(&host, &owner, 50_000_000).await;
        let other = Mac::pair(&host).await;
        let second = other.connect(&host).await;
        // Both Macs must see an empty, unheld status before either starts
        // holding the introduction. Neither starts a scan on pending input.
        let peers = [(&mac, &owner), (&other, &second)];
        for (device, session) in peers {
            let empty = device.ask(&host, session, context::STATUS, json!({})).await;
            assert_eq!(empty["distillationPending"], false);
            assert_eq!(empty["introHeld"], false);
            assert_eq!(empty["devices"], json!([]));
            let proof = device
                .ask(
                    &host,
                    session,
                    context::ANALYSIS_OFFER,
                    json!({"version":3,"checkNoteOrigin":"appleNotes"}),
                )
                .await;
            assert_eq!(proof["state"], "noteOriginSupported");
        }
        for (device, session) in peers {
            let held = device
                .ask(&host, session, context::DISTILL, json!({"holdIntro":true}))
                .await;
            assert_eq!(held["introHeld"], true);
            assert_eq!(held["distillationPending"], false);
        }
        let (first, last) = second_scan();
        failed(&host, &mac, &owner, &script, scan(false)).await;
        let saved = failed_version(&host, &mac, &owner).await;
        let choice = approval(&offer(&host, &mac, &owner).await);
        other.ask(&host, &second, context::SYNC, first).await;
        assert_eq!(offer(&host, &mac, &owner).await["reason"], "incomplete");
        close(second).await;
        close(owner).await;
        restart(&host, &script).await;

        let owner = mac.connect(&host).await;
        let status = mac.ask(&host, &owner, context::STATUS, json!({})).await;
        assert_eq!(status["devices"].as_array().unwrap().len(), 1);
        assert_eq!(status["devices"][0]["contentHash"], saved);
        assert_eq!(offer(&host, &mac, &owner).await["reason"], "incomplete");
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, choice).await,
            json!({"state":"notStarted","reason":"incomplete"})
        );
        // This is an explicit device clear on a known staging-only ID. The
        // ordinary status does not list it or offer it as a cancellation.
        mac.ask(
            &host,
            &owner,
            context::CLEAR,
            json!({"deviceId":"folding-mac"}),
        )
        .await;
        let second = other.connect(&host).await;
        let late = other
            .send(host.workspace(), &second, context::SYNC, last)
            .await;
        assert!(
            matches!(late, Err(ActionCallError::Refused { .. })),
            "{late:?}"
        );
        assert_eq!(failed_version(&host, &mac, &owner).await, saved);
        approval(&offer(&host, &mac, &owner).await);
        assert_eq!(balance(&host), (12, 0));
        no_dispatch(&host, &script).await;
        let settings = call(
            &owner,
            initiative::target(initiative::PROPOSALS, initiative::LIST),
            json!({}),
        )
        .await;
        assert_eq!(settings["contextSuggestions"], false);
        assert_eq!(settings["draftSeconds"], 0);
        close(second).await;
        close(owner).await;
    });
}
