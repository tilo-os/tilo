//! Boundary cases for a signed choice before the first provider call.
use super::super::super::super::promise_clock::pin;
use super::*;
use std::fs;
use tilo_clock::testing::OwnProcess;
use tilo_person_services::person_device_context::PendingDeviceDistillation;

fn storage(host: &Host) -> std::path::PathBuf {
    let services = PersonServices::of(host.daemon().workspaces());
    services
        .dir()
        .join("people")
        .join(hex::encode(services.device_person()))
        .join("device-context")
}

async fn waiting(host: &Host) -> PendingDeviceDistillation {
    let services = PersonServices::of(host.daemon().workspaces());
    services
        .person_pending_device_distillation(&services.device_person(), Some(host.workspace()))
        .await
        .unwrap()
}

#[test]
fn the_choice_ends_at_commit_even_if_erasing_the_evicted_slot_fails() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(before_scan(&host)).await;
        finish_intro(&owner).await;
        agent(&host, &owner, "pause-agent").await;
        // Force a real eviction when the Mac joins. The first device is
        // oldest, including when several writes have the same timestamp.
        for index in 0..context::MAX_DEVICES {
            let mut item = phone();
            item["deviceId"] = json!(format!("old-{index}"));
            mac.ask(&host, &owner, context::SYNC, item).await;
        }
        hold(&host, &mac, &owner).await;
        let dir = storage(&host);
        let full = scan(false).remove(0);
        // A failed slot write precedes commit, so retry still owns the choice.
        let blocked = dir.join("studio-mac.enc");
        fs::create_dir(&blocked).unwrap();
        assert!(matches!(
            mac.send(host.workspace(), &owner, context::SYNC, full.clone())
                .await,
            Err(ActionCallError::Refused { .. })
        ));
        fs::remove_dir(&blocked).unwrap();
        // Eviction cleanup follows commit. A directory cannot be unlinked
        // as a file, even when the test runner has elevated privileges.
        let retired = dir.join("old-0.enc");
        fs::remove_file(&retired).unwrap();
        fs::create_dir(&retired).unwrap();
        assert!(matches!(
            mac.send(host.workspace(), &owner, context::SYNC, full.clone())
                .await,
            Err(ActionCallError::Refused { .. })
        ));
        fs::remove_dir(&retired).unwrap();
        let selected = waiting(&host).await;
        assert_eq!(selected.device_id, "studio-mac");
        assert_eq!(selected.dispatch.unwrap().profile_review(), Some(true));
        let status = mac.ask(&host, &owner, context::STATUS, json!({})).await;
        let mut later = full;
        later["sections"]["notes"][0]["excerpt"] = json!("Another note.");
        if let Some(revision) = status.get("scanRevision") {
            later["scanRevision"] = revision.clone();
        }
        mac.ask(&host, &owner, context::SYNC, later).await;
        assert_eq!(
            waiting(&host).await.dispatch.unwrap().profile_review(),
            Some(false)
        );
        assert!(script.asked().is_empty());
        assert_eq!(balance(&host), (0, 0));
        close(owner).await;
    });
}

#[test]
fn an_old_unattributed_profile_flag_cannot_upgrade_a_phone_or_delta() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(before_scan(&host)).await;
        finish_intro(&owner).await;
        agent(&host, &owner, "pause-agent").await;
        let mut original = scan(false).remove(0);
        original["sections"]["notes"][0]["excerpt"] = json!("Earlier version.");
        let receipt = mac.ask(&host, &owner, context::SYNC, original).await;
        let mut delta = scan(false).remove(0);
        delta["baseHash"] = receipt["devices"][0]["contentHash"].clone();
        delta["clearDisabled"] = json!(false);
        mac.ask(&host, &owner, context::SYNC, delta).await;
        mac.ask(&host, &owner, context::SYNC, phone()).await;
        close(owner).await;
        // Recreate the old shape on disk. Keep the actual signed receipts
        // and sealed sections, including the conditional update.
        let path = storage(&host).join("meta.json");
        let mut saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let attempts = saved["uploadAttempts"].as_object_mut().unwrap();
        assert_eq!(attempts.len(), 2);
        for attempt in attempts.values_mut() {
            assert_eq!(attempt["state"], "Fresh");
            assert!(attempt.get("profile_sender").is_none());
            attempt["profile"] = json!(true);
        }
        fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        assert_eq!(
            waiting(&host).await.dispatch.unwrap().profile_review(),
            Some(false)
        );
        quick(&script);
        quick(&script);
        agent(&host, &owner, "resume-agent").await;
        mac.ask(&host, &owner, context::DISTILL, json!({})).await;
        reviewed(&host).await;
        assert_eq!(script.asked().len(), 2);
        assert_eq!(balance(&host), (2, 0));
        assert!(facts(&owner).await.facts.is_empty());
        close(owner).await;
    });
}

#[test]
fn a_sealed_choice_outlives_the_collection_deadline() {
    host::run(|host| async move {
        let process = OwnProcess::of_a_test_in_its_own_process();
        let now = tilo_clock::unix_now_ms_i64();
        let _start = pin(process, now);
        let (mac, owner, script) = Box::pin(setup(&host)).await;
        finish_intro(&owner).await;
        let mut parts = scan(true).into_iter();
        let _collecting = pin(process, now + 29 * 60_000);
        mac.ask(&host, &owner, context::SYNC, parts.next().unwrap())
            .await;
        close(owner).await;
        restart(&host, &script).await;
        let _later = pin(process, now + 31 * 60_000);
        let owner = mac.connect(&host).await;
        assert_eq!(
            mac.ask(&host, &owner, context::STATUS, json!({})).await["introHeld"],
            false
        );
        studio_review(&script);
        mac.ask(&host, &owner, context::SYNC, parts.next().unwrap())
            .await;
        learned_once(&host, &owner, &script, 0).await;
        close(owner).await;
    });
}

#[test]
fn an_unbound_choice_expires_before_a_late_first_batch() {
    host::run(|host| async move {
        let process = OwnProcess::of_a_test_in_its_own_process();
        let now = tilo_clock::unix_now_ms_i64();
        let _start = pin(process, now);
        let (mac, owner, script) = Box::pin(setup(&host)).await;
        finish_intro(&owner).await;
        let _later = pin(process, now + 31 * 60_000);
        quick(&script);
        for batch in scan(true) {
            mac.ask(&host, &owner, context::SYNC, batch).await;
        }
        reviewed(&host).await;
        assert_eq!(script.asked().len(), 1);
        assert_eq!(balance(&host), (1, 0));
        assert!(facts(&owner).await.facts.is_empty());
        close(owner).await;
    });
}

#[test]
fn the_selected_full_receipt_can_replace_an_identical_unsent_delta() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(before_scan(&host)).await;
        finish_intro(&owner).await;
        let mut original = scan(false).remove(0);
        original["sections"]["notes"][0]["excerpt"] = json!("The previous draft.");
        quick(&script);
        let receipt = mac.ask(&host, &owner, context::SYNC, original).await;
        reviewed(&host).await;
        agent(&host, &owner, "pause-agent").await;
        hold(&host, &mac, &owner).await;
        let full = scan(false).remove(0);
        let mut delta = full.clone();
        delta["baseHash"] = receipt["devices"][0]["contentHash"].clone();
        delta["clearDisabled"] = json!(false);
        mac.ask(&host, &owner, context::SYNC, delta).await;
        let pending = waiting(&host).await;
        assert_eq!(
            pending.dispatch.as_ref().unwrap().profile_review(),
            Some(false)
        );
        mac.ask(&host, &owner, context::SYNC, full.clone()).await;
        let replaced = waiting(&host).await;
        assert_eq!(pending.record_hash, replaced.record_hash);
        assert_ne!(pending.content_hash, replaced.content_hash);
        assert_eq!(replaced.dispatch.unwrap().profile_review(), Some(true));
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        studio_review(&script);
        agent(&host, &owner, "resume-agent").await;
        mac.ask(&host, &owner, context::DISTILL, json!({})).await;
        learned_once(&host, &owner, &script, 1).await;
        let ack = mac.ask(&host, &owner, context::SYNC, full).await;
        assert_eq!(ack["distillationPending"], false);
        assert_eq!(balance(&host), (8, 0));
        close(owner).await;
    });
}

#[test]
fn a_selected_replacement_does_not_restart_the_same_sent_input() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(setup(&host)).await;
        failed(&host, &mac, &owner, &script, scan(false)).await;
        hold(&host, &mac, &owner).await;
        let mut same = scan(false).remove(0);
        same["deviceName"] = json!("Renamed studio");
        mac.ask(&host, &owner, context::SYNC, same).await;
        close(owner).await;
        restart(&host, &script).await;
        no_dispatch(&host, &script).await;
        assert_eq!(balance(&host), (12, 0));
    });
}

#[test]
fn releasing_a_busy_worker_wakes_a_late_choice_on_the_same_revision_once() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(before_scan(&host)).await;
        finish_intro(&owner).await;
        agent(&host, &owner, "pause-agent").await;
        mac.ask(&host, &owner, context::SYNC, scan(false).remove(0))
            .await;
        let services = PersonServices::of(host.daemon().workspaces());
        let person = services.device_person();
        let old = waiting(&host).await;
        hold(&host, &mac, &owner).await;
        let next = waiting(&host).await;
        assert_eq!(old.record_hash, next.record_hash);
        assert!(!services.is_current_device_distillation(&person, &old));
        assert!(services.is_current_device_distillation(&person, &next));
        // The host can already have consumed every change while the
        // original worker was busy. Its release needs a distinct wake.
        let mut wake = services.device_context_changes();
        services.wake_newer_device_context(&person, old.dispatch.as_ref());
        assert!(wake.has_changed().unwrap());
        wake.borrow_and_update();
        services.wake_newer_device_context(&person, next.dispatch.as_ref());
        assert!(!wake.has_changed().unwrap());
        assert!(script.asked().is_empty());
        studio_review(&script);
        agent(&host, &owner, "resume-agent").await;
        // Exercise the same release with the worker enabled. No owner
        // action requests another review, even on a duplicate wake.
        for _ in 0..2 {
            services.wake_newer_device_context(&person, old.dispatch.as_ref());
        }
        learned_once(&host, &owner, &script, 0).await;
        close(owner).await;
    });
}

#[test]
fn a_sealed_choice_cannot_finish_after_the_workspace_loses_private_ownership() {
    use super::super::super::super::{paired_reviews::create_fieldwork, sharing::add_editor};
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(before_scan(&host)).await;
        finish_intro(&owner).await;
        let other = create_fieldwork(&host).await;
        host.daemon()
            .workspaces()
            .enter(&other, (&mac.1, &mac.0))
            .await
            .unwrap();
        let moved = host.dial(mac.0.clone(), Some(mac.1.clone()), &other).await;
        let mut parts = scan(true).into_iter();
        for (verb, body) in [
            (context::DISTILL, json!({"holdIntro":true})),
            (context::SYNC, parts.next().unwrap()),
        ] {
            assert!(matches!(
                mac.send(&other, &moved, verb, body).await,
                Ok(InvocationUpdate::Succeeded { .. })
            ));
        }
        add_editor(&host, &other, "Studio partner").await;
        let reply = mac
            .send(&other, &moved, context::SYNC, parts.next().unwrap())
            .await;
        assert!(
            matches!(reply, Err(ActionCallError::Refused { .. })),
            "{reply:?}"
        );
        let status = mac.ask(&host, &owner, context::STATUS, json!({})).await;
        assert_eq!(status["hasContext"], false);
        assert!(script.asked().is_empty());
        assert_eq!(balance(&host), (0, 0));
        close(moved).await;
        close(owner).await;
    });
}
