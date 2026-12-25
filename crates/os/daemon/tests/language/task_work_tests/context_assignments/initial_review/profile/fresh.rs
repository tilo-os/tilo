//! A paired device goes through the ordinary upload attempt. Only the provider
//! replies are scripted, including mistakes made despite the source labels.
mod scope;
mod synthesis;

use super::*;

const OCR: &str = "I manage the night shift at Copperstrand Hospital.";
const QUOTE: &str = "I prefer the Port Azure clinic.";
const LINE: &str = "The studio key is in the maple cabinet.";
const FILE_LINE: &str = "The studio inventory label is JUNO-28.";
const UNUSED: &str = "NightShift Planner";

async fn setup(host: &Host) -> (Member, Arc<ScriptedProvider>) {
    let owner = host.member("Studio Mac", host.workspace()).await;
    call(
        &owner,
        RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_CREATE),
        json!({"name":"Scout","id":"scout"}),
    )
    .await;
    let script = host.scripted_models([]);
    call(
        &owner,
        context::target(context::DISTILL),
        json!({"holdIntro":true}),
    )
    .await;
    (owner, script)
}

fn output(script: &ScriptedProvider, answer: &Value) {
    for _ in 0..3 {
        script.then(Reply::text("{}"));
    }
    script.then(Reply::text(r#"{"people":[]}"#));
    let company =
        json!({"relations":answer.get("relations").cloned().unwrap_or_else(|| json!([]))});
    script.then(Reply::text(&company.to_string()));
    for _ in 0..2 {
        script.then(Reply::text(&answer.to_string()));
    }
}

fn scan(sources: &[&str], sections: &Value) -> Value {
    json!({
        "deviceId":"studio-mac", "deviceName":"Studio", "platform":"macos",
        "enabledSources":sources, "clearDisabled":true, "sections":sections
    })
}

fn untrusted(text: &str) -> bool {
    [
        "Copperstrand",
        "Port Azure",
        UNUSED,
        "Invented",
        "outside-scope",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}

#[test]
fn the_first_profile_uses_measured_activity_and_direct_documentary_evidence() {
    host::run(|host| async move {
        let (owner, script) = setup(&host).await;
        let second = "The printing workshop opens in May.";
        let sections = json!({
            "profile":{"fullName":"Jamie Doe","organization":"Atlas Studio",
                       "companySignals":format!("[Note] {OCR}"),"longitudinalReport":UNUSED},
            "notes":[
                {"title":"Shift change","folder":"Notes","modifiedIso":"2025-03-04T15:00:00Z","excerpt":OCR},
                {"title":"Interview","origin":"appleNotes","modifiedIso":"2025-03-03T15:00:00Z","excerpt":format!("Morgan said: “{QUOTE}”")},
                {"title":"Storage","folder":"Workshop","modifiedIso":"2025-03-02T15:00:00Z","origin":"appleNotes","excerpt":format!("{LINE} {second}")},
                {"title":"Label","modifiedIso":"2025-03-01T10:00:00Z","excerpt":"Recovery code: outside-scope"}
            ],
            "apps":{"apps":[{"name":UNUSED,"installed":true},{"name":"Sketchpad","minutes30d":43}]},
            "calendar":{"events":[{"title":"Open studio","recurring":true}]},
            "files":[{"name":"Patternbook","stack":["Lua"]},
                     {"name":"Inventory","modifiedIso":"2025-03-01T10:00:00Z","detail":FILE_LINE}]
        });
        let answer = json!({
            "lifeSummary":format!("{OCR} {QUOTE} I rely on {UNUSED}."),
            "facts":[
                {"text":OCR,"source":"Apple Notes [src:note-001]"},
                {"text":QUOTE,"source":"[src:note-002]"},
                {"text":"Invented job","source":"[src:note-003]"},
                {"text":"Invented role","source":"[src:profile]"},
                {"text":"Invented owner"},
                {"text":LINE,"source":"Owner says","sourceRefs":["src:note-003"],"provenance":"inferred"},
                {"text":second,"source":"[src:note-003]","sourceRefs":["src:note-001"],"provenance":"source-verified"},
                {"text":FILE_LINE,"source":"[src:file-002]"},
                {"text":UNUSED,"source":"[src:apps]","value":UNUSED},
                {"text":"Invented preference","source":"[src:apps]","value":"Sketchpad"},
                {"text":"Invented attendance","source":"[src:cal-001]","value":"Open studio"}
            ],
            "relations":[
                {"subject":"Jamie Doe","predicate":"works_at","objectEntity":"Copperstrand","sourceRefs":["src:note-001"]},
                {"subject":"Atlas Studio","predicate":"uses_tool","objectEntity":UNUSED,"sourceRefs":["src:apps"]},
                {"subject":"Patternbook","predicate":"uses_tool","objectEntity":"Lua","sourceRefs":["src:file-001"]}
            ]
        });
        output(&script, &answer);
        let upload = scan(
            &["apps", "calendar", "files", "notes", "profile"],
            &sections,
        );
        let received = call(&owner, context::target(context::SYNC), upload).await;
        reviewed(&host).await;
        let status = call(&owner, context::target(context::STATUS), json!({})).await;
        let learned = facts(&owner).await;
        assert_eq!(learned.facts.len(), 5, "{learned:?}");
        assert_eq!(status["devices"][0]["distilledFactsCount"], 5);
        assert!(
            learned.facts.iter().any(|f| f.text == LINE
                && f.source == "Apple Notes excerpt (author unknown) [src:note-003]")
        );
        let summary = status["lifeSummary"].as_str().unwrap();
        assert!(!summary.contains(second));
        for marker in [
            LINE,
            FILE_LINE,
            "author unknown",
            "Sketchpad",
            "43 minutes",
            "Open studio",
            "Patternbook uses Lua",
        ] {
            assert!(summary.contains(marker), "{summary}");
        }
        let loops = call(&owner, context::target(context::OPEN_LOOPS), json!({})).await;
        for data in [received, status, json!(learned), loops] {
            assert!(!untrusted(&data.to_string()), "{data}");
        }
        let calls = script.asked();
        assert_eq!(calls.len(), 7);
        let mut saw_mixed = false;
        for asked in &calls {
            for message in &asked.request.messages {
                for part in &message.content {
                    if let Content::Text { text } = part {
                        if text.contains(OCR) {
                            assert!(text.contains(
                                "[src:note-001] Mixed Notes excerpt (origin and author unknown)"
                            ));
                            assert!(
                                text.contains(
                                    "[src:note-003] Apple Notes excerpt (author unknown)"
                                )
                            );
                            saw_mixed = true;
                        }
                        assert!(!untrusted(&text.replace(OCR, "")));
                    }
                }
            }
        }
        assert!(saw_mixed, "eligible legacy evidence must reach the review");
        let raw = call(
            &owner,
            context::target(context::READ),
            json!({"section":"all"}),
        )
        .await;
        assert_eq!(raw["devices"][0]["sections"]["notes"][0]["excerpt"], OCR);
        assert_eq!(
            raw["devices"][0]["sections"]["apps"]["apps"][0]["name"],
            UNUSED
        );
        close(owner).await;
    });
}

#[test]
fn an_inventory_alone_cannot_report_learning() {
    host::run(|host| async move {
        let (owner, script) = setup(&host).await;
        let upload = scan(
            &["apps"],
            &json!({"apps":{"apps":[{"name":UNUSED,"installed":true}]}}),
        );
        let receipt = call(&owner, context::target(context::SYNC), upload).await;
        assert_eq!(receipt["lifeSummary"], "");
        failed_review(&host).await;
        let status = call(&owner, context::target(context::STATUS), json!({})).await;
        assert_eq!(status["devices"][0]["distilledFactsCount"], 0);
        assert_eq!(status["briefingReady"], false);
        assert_eq!(status["introHeld"], false);
        assert!(status["retryId"].is_null());
        assert!(
            status["distillationDetail"]
                .as_str()
                .unwrap()
                .contains("installed")
        );
        assert!(facts(&owner).await.facts.is_empty());
        assert!(script.asked().is_empty());
        close(owner).await;
    });
}

#[test]
fn a_sparse_profile_can_finish_without_fabricating_a_fact() {
    host::run(|host| async move {
        let (owner, script) = setup(&host).await;
        output(
            &script,
            &json!({"lifeSummary":"Invented narrative","facts":[]}),
        );
        let upload = scan(
            &["profile"],
            &json!({"profile":{"timezone":"Pacific/Auckland"}}),
        );
        call(&owner, context::target(context::SYNC), upload).await;
        reviewed(&host).await;
        let status = call(&owner, context::target(context::STATUS), json!({})).await;
        assert_eq!(status["briefingReady"], true);
        assert_eq!(status["devices"][0]["distilledFactsCount"], 0);
        assert!(
            status["lifeSummary"]
                .as_str()
                .unwrap()
                .contains("Pacific/Auckland")
        );
        assert!(!untrusted(&status.to_string()));
        assert!(facts(&owner).await.facts.is_empty());
        close(owner).await;
    });
}

#[test]
fn matching_an_earlier_title_cannot_authorize_an_import_to_edit_a_property() {
    host::run(|host| async move {
        let (owner, script) = setup(&host).await;
        let answer = |text| json!({"callsToAction":[],"facts":[{"text":text,"source":"Alleged owner [src:note-001]"}]});
        let note = |text, date| json!({"title":"Storage","folder":"Workshop","modifiedIso":date,"excerpt":text});
        let mut original = note(LINE, "2025-03-02T15:00:00Z");
        original["origin"] = json!("appleNotes");
        output(&script, &answer(LINE));
        let receipt = call(
            &owner,
            context::target(context::SYNC),
            scan(&["notes"], &json!({"notes":[original]})),
        )
        .await;
        reviewed(&host).await;
        let kept = facts(&owner).await;
        assert_eq!(kept.facts[0].text, LINE);

        let spoof = "The studio key is in the Copperstrand lobby.";
        let mut delta = scan(
            &["notes"],
            &json!({"notes":[note(spoof,"2025-03-03T15:00:00Z")]}),
        );
        delta["clearDisabled"] = json!(false);
        delta["baseHash"] = receipt["devices"][0]["contentHash"].clone();
        script.then(Reply::text(&answer(spoof).to_string()));
        call(&owner, context::target(context::SYNC), delta).await;
        reviewed(&host).await;
        assert_eq!(facts(&owner).await, kept);
        let status = call(&owner, context::target(context::STATUS), json!({})).await;
        assert!(!untrusted(&status.to_string()));
        assert_eq!(status["devices"][0]["distilledFactsCount"], 0);

        let next = "The studio key is in the oak drawer.";
        let mut edit = note(next, "2025-03-04T15:00:00Z");
        edit["origin"] = json!("appleNotes");
        script.then(Reply::text(&answer(next).to_string()));
        call(
            &owner,
            context::target(context::SYNC),
            scan(&["notes"], &json!({"notes":[edit]})),
        )
        .await;
        reviewed(&host).await;
        let latest = facts(&owner).await;
        assert_eq!(latest.facts.len(), 1);
        assert_eq!(latest.facts[0].id, kept.facts[0].id);
        assert_eq!(latest.facts[0].text, next);
        assert_eq!(latest.facts[0].source, kept.facts[0].source);
        assert_eq!(script.asked().len(), 9);
        close(owner).await;
    });
}

#[test]
fn reconnecting_with_the_last_committed_part_cannot_buy_another_profile() {
    host::run(|host| async move {
        use tilo_user_identity::DeviceCapabilities;
        let (owner, script) = setup(&host).await;
        close(owner).await;
        let (key, cert) = host.certify("Studio Mac", DeviceCapabilities::member());
        host.daemon()
            .workspaces()
            .enter(host.workspace(), (&cert, &key))
            .await
            .unwrap();
        let dial = || host.dial(key.clone(), Some(cert.clone()), host.workspace());
        let [first, middle, last] = mac_parts(
            "reconnect",
            &format!("{FIRST} {SECOND}"),
            "c7fcdc658899de2bd4e8a2a84516f69aab1e4ef0494583426851fcafd7d18c66",
        );
        let sync = context::target(context::SYNC);
        let mac = dial().await;
        call(&mac, sync.clone(), first.clone()).await;
        close(mac).await;
        let mac = dial().await;
        for part in [first, middle] {
            let staged = call(&mac, sync.clone(), part).await;
            assert_eq!(staged["hasContext"], false);
        }
        assert!(script.asked().is_empty());
        profile(&script, false);

        // Model the receiver committing while the sender loses the last
        // acknowledgement. Discard its answer and reopen the same device.
        drop(call(&mac, sync.clone(), last.clone()).await);
        close(mac).await;
        let mac = dial().await;
        let receipt = call(&mac, sync.clone(), last.clone()).await;
        let version = &receipt["devices"][0]["contentHash"];
        assert!(version.is_string());
        reviewed(&host).await;
        let kept = facts(&mac).await;
        assert_eq!(kept.facts.len(), 1);
        assert_eq!(kept.facts[0].text, FIRST);
        assert_eq!(script.asked().len(), 7);
        assert_eq!(balance(&host), (7, 0));
        close(mac).await;
        restart(&host, &script).await;

        let mac = dial().await;
        let settled = call(&mac, sync, last).await;
        assert_eq!(settled["devices"][0]["contentHash"], *version);
        assert_eq!(settled["devices"][0]["distilledHash"], *version);
        assert_eq!(settled["distillationPending"], false);
        assert_eq!(settled["briefingReady"], true);
        assert_eq!(facts(&mac).await, kept);
        assert_eq!(script.asked().len(), 7);
        assert_eq!(balance(&host), (7, 0));
        check_chat(&host, &mac, &script).await;
        close(mac).await;
    });
}
