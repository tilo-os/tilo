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
