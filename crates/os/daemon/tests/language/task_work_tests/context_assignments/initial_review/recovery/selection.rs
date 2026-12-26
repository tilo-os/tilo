//! Two independently signed devices publishing context for one owner.
mod lifetime;
use super::super::{profile::words, reviewed};
use super::before_dispatch::agent;
use super::*;

const PHONE: &str = "The phone belongs in the blue drawer.";

fn phone() -> Value {
    json!({"deviceId":"phone","deviceName":"Phone","platform":"ios",
        "enabledSources":["notes"],"clearDisabled":true,
        "sections":{"notes":[{"title":"Phone note","excerpt":PHONE}]}})
}

pub(super) fn quick(script: &ScriptedProvider) {
    script.then(Reply::text(r#"{"callsToAction":[]}"#).costing(1));
}

pub(super) async fn finish_intro(owner: &Member) {
    call(
        owner,
        person_day::target(person_day::FINISH_INTRO),
        json!({}),
    )
    .await;
}

pub(super) async fn hold(host: &Host, mac: &Mac, owner: &Member) {
    let status = mac
        .ask(host, owner, context::DISTILL, json!({"holdIntro":true}))
        .await;
    assert_eq!(status["introHeld"], true);
}

pub(super) async fn learned_once(
    host: &Host,
    owner: &Member,
    script: &ScriptedProvider,
    prior: usize,
) {
    reviewed(host).await;
    let asked = script.asked();
    assert_eq!(asked.len(), prior + 7);
    assert_eq!(balance(host), (u64::try_from(prior + 7).unwrap(), 0));
    for q in &asked[prior..] {
        assert!(!words(&q.request, Role::User).contains(PHONE));
    }
    let learned = facts(owner).await;
    assert_eq!(learned.facts.len(), 2);
    for text in [FIRST, SECOND] {
        assert!(
            learned
                .facts
                .iter()
                .any(|f| f.text == text && f.source.starts_with("Apple Notes excerpt"))
        );
    }
}

fn collecting(staged: bool) {
    host::run(move |host| async move {
        let (mac, owner, script) = Box::pin(before_scan(&host)).await;
        finish_intro(&owner).await;
        let peer = Mac::pair(&host).await;
        let session = peer.connect(&host).await;
        let mut ordinary = phone();
        if staged {
            quick(&script);
            let mut first = phone();
            first["sections"]["notes"][0]["excerpt"] = json!("An earlier note.");
            let base = peer.ask(&host, &session, context::SYNC, first).await;
            reviewed(&host).await;
            ordinary["baseHash"] = base["devices"][0]["contentHash"].clone();
            ordinary["clearDisabled"] = json!(false);
        }
        hold(&host, &mac, &owner).await;
        let mut parts = scan(true).into_iter();
        if staged {
            mac.ask(&host, &owner, context::SYNC, parts.next().unwrap())
                .await;
        }
        quick(&script);
        studio_review(&script);
        peer.ask(&host, &session, context::SYNC, ordinary).await;
        reviewed(&host).await;
        let count = 1 + usize::from(staged);
        assert_eq!(script.asked().len(), count);
        assert!(facts(&owner).await.facts.is_empty());
        close(session).await;
        for batch in parts {
            mac.ask(&host, &owner, context::SYNC, batch).await;
        }
        learned_once(&host, &owner, &script, count).await;
        close(owner).await;
    });
}

#[test]
fn the_phone_sync_during_collection_leaves_the_mac_selection_alone() {
    collecting(false);
}

#[test]
fn a_phone_delta_between_batches_cannot_spend_the_mac_selection() {
    collecting(true);
}

#[test]
fn another_device_sync_keeps_the_exact_pending_selection_and_its_own_sources() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(setup(&host)).await;
        finish_intro(&owner).await;
        agent(&host, &owner, "pause-agent").await;
        for batch in scan(true) {
            mac.ask(&host, &owner, context::SYNC, batch).await;
        }
        let peer = Mac::pair(&host).await;
        let session = peer.connect(&host).await;
        peer.ask(&host, &session, context::SYNC, phone()).await;
        close(session).await;
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        assert!(script.asked().is_empty());
        quick(&script);
        studio_review(&script);
        agent(&host, &owner, "resume-agent").await;
        mac.ask(&host, &owner, context::DISTILL, json!({})).await;
        learned_once(&host, &owner, &script, 1).await;
        close(owner).await;
        let fresh = Arc::new(ReadBack::default());
        restart(&host, &fresh).await;
        let owner = mac.connect(&host).await;
        chat(&host, &owner).await;
        assert_eq!(fresh.0.asked().len(), 1);
        assert_eq!(balance(&host), (8, 0));
        close(owner).await;
    });
}

#[test]
fn the_sealed_first_batch_requires_the_same_signer_after_reopening() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(setup(&host)).await;
        finish_intro(&owner).await;
        let mut parts = scan(true).into_iter();
        mac.ask(&host, &owner, context::SYNC, parts.next().unwrap())
            .await;
        close(owner).await;
        restart(&host, &script).await;
        let part = parts.next().unwrap();
        let other = Mac::pair(&host).await;
        let peer = other.connect(&host).await;
        assert!(matches!(
            other
                .send(host.workspace(), &peer, context::SYNC, part.clone())
                .await,
            Err(ActionCallError::Refused { .. })
        ));
        close(peer).await;
        let owner = mac.connect(&host).await;
        assert_eq!(
            mac.ask(&host, &owner, context::STATUS, json!({})).await["introHeld"],
            false
        );
        assert!(script.asked().is_empty());
        studio_review(&script);
        mac.ask(&host, &owner, context::SYNC, part).await;
        learned_once(&host, &owner, &script, 0).await;
        close(owner).await;
    });
}

#[test]
fn clearing_only_the_staged_scan_does_not_move_its_choice_to_another_upload() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(setup(&host)).await;
        finish_intro(&owner).await;
        let mut parts = scan(true).into_iter();
        mac.ask(&host, &owner, context::SYNC, parts.next().unwrap())
            .await;
        mac.ask(
            &host,
            &owner,
            context::CLEAR,
            json!({"deviceId":"studio-mac"}),
        )
        .await;
        assert!(matches!(
            mac.send(
                host.workspace(),
                &owner,
                context::SYNC,
                parts.next().unwrap()
            )
            .await,
            Err(ActionCallError::Refused { .. })
        ));
        let mut fresh = scan(false).remove(0);
        let status = mac.ask(&host, &owner, context::STATUS, json!({})).await;
        fresh["scanRevision"] = status["scanRevision"].clone();
        quick(&script);
        mac.ask(&host, &owner, context::SYNC, fresh).await;
        reviewed(&host).await;
        assert_eq!(balance(&host), (1, 0));
        assert_eq!(script.asked().len(), 1);
        assert!(facts(&owner).await.facts.is_empty());
        close(owner).await;
    });
}

#[test]
fn a_concurrent_hold_survives_the_other_macs_completion() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(setup(&host)).await;
        finish_intro(&owner).await;
        let other = Mac::pair(&host).await;
        let peer = other.connect(&host).await;
        hold(&host, &other, &peer).await;
        studio_review(&script);
        mac.ask(&host, &owner, context::SYNC, scan(false).remove(0))
            .await;
        learned_once(&host, &owner, &script, 0).await;
        let mut more = scan(false).remove(0);
        more["deviceId"] = json!("second-mac");
        studio_review(&script);
        other.ask(&host, &peer, context::SYNC, more).await;
        reviewed(&host).await;
        assert_eq!(script.asked().len(), 14);
        assert_eq!(balance(&host), (14, 0));
        close(peer).await;
        close(owner).await;
    });
}

#[test]
fn a_delta_from_the_requesting_mac_is_not_the_selected_full_scan() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(before_scan(&host)).await;
        finish_intro(&owner).await;
        let mut original = scan(false).remove(0);
        original["sections"]["notes"][0]["excerpt"] = json!("An earlier note.");
        quick(&script);
        let receipt = mac
            .ask(&host, &owner, context::SYNC, original.clone())
            .await;
        reviewed(&host).await;
        hold(&host, &mac, &owner).await;
        original["baseHash"] = receipt["devices"][0]["contentHash"].clone();
        original["clearDisabled"] = json!(false);
        original["sections"]["notes"][0]["excerpt"] = json!("An ordinary edit.");
        quick(&script);
        mac.ask(&host, &owner, context::SYNC, original).await;
        reviewed(&host).await;
        assert_eq!(balance(&host), (2, 0));
        studio_review(&script);
        mac.ask(&host, &owner, context::SYNC, scan(false).remove(0))
            .await;
        learned_once(&host, &owner, &script, 2).await;
        close(owner).await;
    });
}

#[test]
fn the_same_device_name_and_transfer_do_not_prove_who_asked_for_a_profile() {
    host::run(|host| async move {
        let (_mac, owner, script) = Box::pin(setup(&host)).await;
        finish_intro(&owner).await;
        let other = Mac::pair(&host).await;
        let peer = other.connect(&host).await;
        quick(&script);
        for part in scan(true) {
            other.ask(&host, &peer, context::SYNC, part).await;
        }
        reviewed(&host).await;
        assert!(facts(&owner).await.facts.is_empty());
        assert_eq!(script.asked().len(), 1);
        assert_eq!(balance(&host), (1, 0));
        close(peer).await;
        close(owner).await;
    });
}

#[test]
fn a_new_receipt_for_the_same_bytes_cannot_inherit_a_selection() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(setup(&host)).await;
        finish_intro(&owner).await;
        agent(&host, &owner, "pause-agent").await;
        for id in ["original", "replacement"] {
            for mut part in scan(true) {
                part["transfer"]["id"] = json!(id);
                mac.ask(&host, &owner, context::SYNC, part).await;
            }
        }
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        quick(&script);
        agent(&host, &owner, "resume-agent").await;
        mac.ask(&host, &owner, context::DISTILL, json!({})).await;
        reviewed(&host).await;
        assert_eq!(script.asked().len(), 1);
        assert_eq!(balance(&host), (1, 0));
        assert!(facts(&owner).await.facts.is_empty());
        close(owner).await;
    });
}

#[test]
fn the_same_signer_publishing_elsewhere_cannot_move_a_waiting_profile() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(setup(&host)).await;
        finish_intro(&owner).await;
        agent(&host, &owner, "pause-agent").await;
        let other = super::super::super::paired_reviews::create_fieldwork(&host).await;
        host.daemon()
            .workspaces()
            .enter(&other, (&mac.1, &mac.0))
            .await
            .unwrap();
        let moved = host.dial(mac.0.clone(), Some(mac.1.clone()), &other).await;
        let mut ordinary = scan(false).remove(0);
        ordinary["deviceId"] = json!("fieldwork");
        ordinary["sections"]["notes"][0]["excerpt"] = json!(PHONE);
        assert!(matches!(
            mac.send(&other, &moved, context::SYNC, ordinary.clone())
                .await,
            Ok(InvocationUpdate::Succeeded { .. })
        ));
        mac.ask(&host, &owner, context::SYNC, scan(false).remove(0))
            .await;
        ordinary["sections"]["notes"][0]["title"] = json!("Fieldwork");
        assert!(matches!(
            mac.send(&other, &moved, context::SYNC, ordinary).await,
            Ok(InvocationUpdate::Succeeded { .. })
        ));
        close(moved).await;
        close(owner).await;
        restart(&host, &script).await;

        let services = PersonServices::of(host.daemon().workspaces());
        for (workspace, id, selected) in [
            (other.as_str(), "fieldwork", false),
            (host.workspace(), "studio-mac", true),
        ] {
            let pending = services
                .person_pending_device_distillation(&services.device_person(), Some(workspace))
                .await
                .unwrap();
            assert_eq!(pending.device_id, id);
            assert_eq!(pending.dispatch.unwrap().profile_review(), Some(selected));
            let notes = pending.sections.notes.unwrap();
            assert_eq!(notes[0].excerpt, if selected { FIRST } else { PHONE });
        }
        assert!(script.asked().is_empty());
        assert_eq!(balance(&host), (0, 0));
    });
}

#[test]
fn a_different_signer_cannot_select_or_reassign_a_paused_full_scan() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(before_scan(&host)).await;
        finish_intro(&owner).await;
        agent(&host, &owner, "pause-agent").await;
        mac.ask(&host, &owner, context::SYNC, scan(false).remove(0))
            .await;
        let other = Mac::pair(&host).await;
        let peer = other.connect(&host).await;
        hold(&host, &other, &peer).await;
        let mut replacement = scan(false).remove(0);
        replacement["deviceName"] = json!("Another Mac");
        assert!(matches!(
            other
                .send(host.workspace(), &peer, context::SYNC, replacement)
                .await,
            Err(ActionCallError::Refused { .. })
        ));
        close(peer).await;
        quick(&script);
        agent(&host, &owner, "resume-agent").await;
        mac.ask(&host, &owner, context::DISTILL, json!({})).await;
        reviewed(&host).await;
        assert_eq!(script.asked().len(), 1);
        assert_eq!(balance(&host), (1, 0));
        assert!(facts(&owner).await.facts.is_empty());
        close(owner).await;
    });
}
