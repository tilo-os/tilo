//! The Mac can lose a reply and redeliver the very same signed invocation.
//! A cold host must enforce a later withdrawal even without its replay cache.
mod lifetimes;
use super::*;

async fn accepted(owner: &Member, request: &InvokeRequest) -> Value {
    let reply = owner.send(request.clone()).await;
    let Ok(InvocationUpdate::Succeeded { output, .. }) = reply else {
        panic!("sync: {reply:?}");
    };
    output.value.unwrap()
}

async fn refused(owner: &Member, request: InvokeRequest) {
    let reply = owner.send(request).await;
    assert!(
        matches!(&reply, Err(ActionCallError::Refused { reason }) if reason.contains("new scan")),
        "{reply:?}"
    );
}

async fn status(host: &Host, mac: &Mac, owner: &Member) -> Value {
    mac.ask(host, owner, context::STATUS, json!({})).await
}

async fn revision(host: &Host, mac: &Mac, owner: &Member) -> Value {
    let status = status(host, mac, owner).await;
    let value = status["scanRevision"].as_str().unwrap();
    assert_eq!(value.len(), 64);
    assert!(
        value
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    );
    json!(value)
}

async fn erased(host: &Host, mac: &Mac, owner: &Member, script: &ScriptedProvider) {
    let status = status(host, mac, owner).await;
    assert_eq!(status["hasContext"], false);
    assert_eq!(status["distillationPending"], false);
    assert_eq!(status["devices"], json!([]));
    no_dispatch(host, script).await;
    assert_eq!(balance(host), (12, 0));
}

#[test]
fn a_lost_single_reply_cannot_restore_an_erased_scan_but_the_owner_can() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        assert!(
            status(&host, &mac, &owner)
                .await
                .get("scanRevision")
                .is_none()
        );
        let mut scan = scan(false).remove(0);
        let upload = mac.signed(host.workspace(), context::SYNC, &scan);
        outline(&script);
        script.then(malformed());
        accepted(&owner, &upload).await;
        failed_review(&host).await;
        let original = failed_version(&host, &mac, &owner).await;
        let other = Mac::pair(&host).await;
        let reader = other.connect(&host).await;
        let cleared = other.ask(&host, &reader, context::CLEAR, json!({})).await;
        assert!(cleared.get("scanRevision").is_none());
        let other_revision = revision(&host, &other, &reader).await;
        let first = revision(&host, &mac, &owner).await;
        assert_ne!(other_revision, first);
        close(reader).await;
        // The warm cache can answer this request without publishing it.
        accepted(&owner, &upload).await;
        erased(&host, &mac, &owner, &script).await;
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        assert_eq!(revision(&host, &mac, &owner).await, first);
        refused(&owner, upload).await;
        // Neither a fresh signature nor a different claimed device proves
        // that this scan began after the clear.
        let mut renamed = scan.clone();
        renamed["deviceId"] = json!("new-identifier");
        refused(
            &owner,
            mac.signed(host.workspace(), context::SYNC, &renamed),
        )
        .await;
        let mut old = mac.signed(host.workspace(), context::SYNC, &scan);
        old.revision = Some(first.as_str().unwrap().into());
        refused(&owner, old).await;
        scan["scanRevision"] = other_revision;
        refused(&owner, mac.signed(host.workspace(), context::SYNC, &scan)).await;
        mac.ask(&host, &owner, context::CLEAR, json!({})).await;
        let current = revision(&host, &mac, &owner).await;
        assert_ne!(current, first);
        for stale in [first, json!("A".repeat(64)), json!("")] {
            scan["scanRevision"] = stale;
            refused(&owner, mac.signed(host.workspace(), context::SYNC, &scan)).await;
        }
        erased(&host, &mac, &owner, &script).await;

        // Same sources, evidence and content hash. The deliberate scan began
        // with a new signed observation, and pays for one ordinary profile.
        scan["scanRevision"] = current.clone();
        mac.ask(&host, &owner, context::DISTILL, json!({"holdIntro":true}))
            .await;
        studio_review(&script);
        let renewal = mac.signed(host.workspace(), context::SYNC, &scan);
        let reply = accepted(&owner, &renewal).await;
        assert!(reply.get("scanRevision").is_none());
        super::super::reviewed(&host).await;
        assert_eq!(script.asked().len(), 13);
        assert_eq!(balance(&host), (19, 0));
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        assert_ne!(revision(&host, &mac, &owner).await, current);
        let ack = accepted(&owner, &renewal).await;
        assert_ne!(ack["devices"][0]["contentHash"], original);
        assert_eq!(
            ack["devices"][0]["contentHash"],
            reply["devices"][0]["contentHash"]
        );
        assert_eq!(ack["briefingReady"], true);
        let learned = facts(&owner).await;
        for text in [FIRST, SECOND] {
            assert!(learned.facts.iter().any(|f| f.text == text));
        }
        assert_eq!(script.asked().len(), 13);
        assert_eq!(balance(&host), (19, 0));
        let settings = call(
            &owner,
            initiative::target(initiative::PROPOSALS, initiative::LIST),
            json!({}),
        )
        .await;
        assert_eq!(settings["contextSuggestions"], false);
        assert_eq!(settings["draftSeconds"], 0);
        close(owner).await;
    });
}

#[test]
fn mixed_batches_use_one_initial_observation_and_acknowledge_the_same_receipt() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        failed(&host, &mac, &owner, &script, scan(false)).await;
        let old_hash = failed_version(&host, &mac, &owner).await;
        mac.ask(&host, &owner, context::CLEAR, json!({})).await;
        let sign = |args: &Value| mac.signed(host.workspace(), context::SYNC, args);
        let mut delta = scan(false).remove(0);
        delta["baseHash"] = old_hash;
        delta["clearDisabled"] = json!(false);
        assert!(matches!(
            owner.send(sign(&delta)).await,
            Err(ActionCallError::Refused { .. })
        ));

        // The first part contains only Messages. The whole selection includes Notes.
        let mut batches = scan(true);
        for part in &batches {
            refused(&owner, sign(part)).await;
        }
        let first = revision(&host, &mac, &owner).await;
        for part in &mut batches {
            part["scanRevision"] = first.clone();
        }
        accepted(&owner, &sign(&batches[0])).await;
        mac.ask(&host, &owner, context::CLEAR, json!({"source":"notes"}))
            .await;
        for part in &batches {
            refused(&owner, sign(part)).await;
        }
        erased(&host, &mac, &owner, &script).await;
        let fresh = revision(&host, &mac, &owner).await;
        assert_ne!(fresh, first);
        for part in &mut batches {
            part["transfer"]["id"] = json!("renewal");
            part["scanRevision"] = fresh.clone();
        }
        mac.ask(&host, &owner, context::DISTILL, json!({"holdIntro":true}))
            .await;
        let opening = sign(&batches[0]);
        let final_part = sign(&batches[1]);
        accepted(&owner, &opening).await;
        close(owner).await;
        let owner = mac.connect(&host).await;
        accepted(&owner, &opening).await;
        let mut missing = batches[1].clone();
        missing.as_object_mut().unwrap().remove("scanRevision");
        refused(&owner, sign(&missing)).await;
        batches[1]["scanRevision"] = first;
        refused(&owner, sign(&batches[1])).await;
        erased(&host, &mac, &owner, &script).await;
        studio_review(&script);
        accepted(&owner, &final_part).await;
        super::super::reviewed(&host).await;
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        for batch in [&opening, &final_part] {
            let ack = accepted(&owner, batch).await;
            assert_eq!(ack["briefingReady"], true);
        }
        assert_eq!(script.asked().len(), 13);
        assert_eq!(balance(&host), (19, 0));
        close(owner).await;
    });
}

#[test]
fn the_observation_is_private_and_bound_to_the_signing_workspace() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        failed(&host, &mac, &owner, &script, scan(false)).await;
        mac.ask(&host, &owner, context::CLEAR, json!({})).await;
        let first = revision(&host, &mac, &owner).await;
        let other = super::super::super::paired_reviews::create_fieldwork(&host).await;
        host.daemon()
            .workspaces()
            .enter(&other, (&mac.1, &mac.0))
            .await
            .unwrap();
        let moved = host.dial(mac.0.clone(), Some(mac.1.clone()), &other).await;
        let inspect = async || {
            let Ok(InvocationUpdate::Succeeded { output, .. }) =
                mac.send(&other, &moved, context::STATUS, json!({})).await
            else {
                panic!("owner status unavailable");
            };
            output.value.unwrap()
        };
        let observed = inspect().await;
        assert!(observed["scanRevision"].is_string());
        assert_ne!(observed["scanRevision"], first);
        let mut upload = scan(false).remove(0);
        upload["scanRevision"] = Value::Null;
        assert!(matches!(
            mac.send(host.workspace(), &owner, context::SYNC, upload.clone())
                .await,
            Err(ActionCallError::InvalidRequest { .. })
        ));
        upload["scanRevision"] = first;
        refused(&moved, mac.signed(&other, context::SYNC, &upload)).await;
        upload["scanRevision"] = observed["scanRevision"].clone();
        super::super::super::sharing::add_editor(&host, &other, "Studio partner").await;
        assert!(inspect().await.get("scanRevision").is_none());
        refused(&moved, mac.signed(&other, context::SYNC, &upload)).await;
        erased(&host, &mac, &owner, &script).await;
        close(moved).await;
        close(owner).await;
    });
}
