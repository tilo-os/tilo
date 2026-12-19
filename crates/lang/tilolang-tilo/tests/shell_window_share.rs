//! A shared page on the desktop, from its offer to the viewer leaving and the owner stopping.
//! The session supplies a different tab on the viewer. All commands name the local tab.
#![cfg(target_os = "linux")]

use serde_json::{Value as Json, json};
use tilo_ui_base::Theme;
use tilolang_runtime::{ResourceRef, Value};
use tilolang_tilo::host::Host;

use crate::common::labelled_key_opt;
use crate::fixtures::set_reading;
use crate::shell_staged::{StagedWindow, desktop, staged};

const LOCAL: &str = "p1";
const SOURCE: &str = "724";
const WORKSPACE: &str = "studio";
const UNKNOWN: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const LAPTOP: &str = "aaccdd00aaccdd00aaccdd00aaccdd00aaccdd00aaccdd00aaccdd00aaccdd00";

fn reading(shell: &mut StagedWindow, at: &str, document: &Json) {
    let host = shell.instance.host().expect("the desktop opens");
    set_reading(&host, at, document);
    shell.exchange();
    assert!(!shell.shows("trap:"), "{:?}", shell.said());
}

fn browser(host: &Host, elsewhere: bool, preview: &str) -> Json {
    // Use the scenario's complete window reading so the session supplies every
    // window field, including the ones unrelated to a Browser share.
    let at = ResourceRef::parse_id("session:windows", "so.tilo.device#Windows").unwrap();
    let (mut windows, _) = host.runtime().reading(&at).expect("the staged window");
    let window = &mut windows["all"][0];
    assert_eq!(window["key"], LOCAL);
    window["title"] = json!("Web page");
    window["origin_app"] = json!("Browser");
    window["app_key"] = json!("so.tilo.browser");
    window["icon"] = json!("globe");
    window["workspace_key"] = json!(WORKSPACE);
    window["elsewhere"] = json!(elsewhere);
    window["as_page"] = json!(true);
    window["preview"] = json!(preview);
    window["device_name"] = json!("Mia’s laptop");
    window["device"] = json!(LAPTOP.to_uppercase());
    window["author"] = json!({
        "identity": UNKNOWN, "name": "", "kind": "person", "colour": "",
        "agent": "", "run": "", "title": "",
    });
    windows
}

fn desk(elsewhere: bool, preview: &str, viewport: (u32, u32)) -> StagedWindow {
    let mut theme = Theme::light();
    theme.reduce_motion = true;
    let mut shell = StagedWindow::staged("a window on another device", viewport, theme);
    let host = shell.instance.host().expect("the desktop opens");
    let windows = browser(&host, elsewhere, preview);
    reading(&mut shell, "session:windows", &windows);
    shell
}

fn sharing(shell: &mut StagedWindow, shares: &Json) {
    reading(shell, "session:window-share", shares);
}

#[test]
fn private_window_drafts_stay_local_and_find_reaches_the_page() {
    for field in ["rename", "location", "find"] {
        let (host, called) = staged("a window on another device");
        let mut windows = browser(&host, false, "withheld");
        windows["all"][0]["bar_field"] = json!(field);
        set_reading(&host, "session:windows", &windows);
        let mut view = desktop(&host);
        let fields = view.tree().of_kind("ui.TextInput");
        assert_eq!(fields.len(), 1, "the window opens its {field} field");
        let input = fields[0].key.clone();
        let typed = Value::text("only on this device");
        view.edit(&input, &typed).unwrap();
        view.poll_patches().unwrap();
        assert_eq!(view.bound_value(&input), Some(typed.clone()));
        if field == "find" {
            view.fire_with(&input, "changed", Some(&typed)).unwrap();
            assert_eq!(called.called().1, "bar-search");
            assert_eq!(called.argument("tab"), Value::text(LOCAL));
            assert_eq!(called.argument("query"), typed);
            view.fire(&input, "cancel").unwrap();
            assert_eq!(called.called().1, "bar-search-close");
            assert!(called.calls().iter().all(|(verb, _)| verb != "search"));
        }
        assert!(
            host.runtime().take_view_writes().is_empty(),
            "{field} has no draft for another device to restore"
        );
    }
}

fn offers(shell: &mut StagedWindow, tab: &str, workspace: &str, source: &str) {
    reading(
        shell,
        "session:continuity",
        &json!({
            "offer": "transfer", "app": "Browser", "app_id": "so.tilo.browser",
            "tab": tab, "workspace": workspace, "device": "Mia’s laptop", "source": source,
        }),
    );
}

fn well(shell: &StagedWindow) -> bool {
    shell
        .instance
        .root_tree()
        .expect("the desktop's tree")
        .of_kind("ui.WindowWell")
        .iter()
        .any(|node| node.props.get("place") == Some(&Value::text(LOCAL)))
}

fn asked(shell: &StagedWindow, verb: &str) {
    assert_eq!(shell.called.called().1, verb);
    assert_eq!(shell.called.argument("tab"), Value::text(LOCAL));
    assert_eq!(shell.called.argument("workspace"), Value::text(WORKSPACE));
}

fn offered_page() -> Json {
    json!({"available": [{
        "tab": SOURCE, "shown_in": LOCAL, "workspace": WORKSPACE, "as_page": true,
    }]})
}

#[test]
fn the_page_is_watched_only_on_request_and_leaving_keeps_the_offer() {
    let mut shell = desk(true, "none", (840, 720));
    let mut share = offered_page();
    sharing(&mut shell, &share);
    assert!(shell.shows("Watch live"), "{:?}", shell.said());
    assert!(!shell.shows(UNKNOWN));
    assert!(!shell.shows(LAPTOP));
    assert!(!shell.shows("Open here"));
    assert!(!well(&shell));
    assert!(!shell.ran("watch"));
    shell.press("Watch live");
    asked(&shell, "watch");

    share["watching"] = json!([{
        "tab": SOURCE, "workspace": WORKSPACE, "host": LAPTOP, "shown_in": LOCAL,
        "as_page": true, "pictured": false, "waiting_for": "Waiting for the first page",
    }]);
    sharing(&mut shell, &share);
    assert!(shell.shows("Waiting for the first page"));
    assert!(!well(&shell));
    share["watching"][0]["pictured"] = json!(true);
    share["watching"][0]["waiting_for"] = json!("");
    sharing(&mut shell, &share);
    assert!(well(&shell));
    // Never leave an obsolete picture in front of a person reconnecting.
    share["watching"][0]["waiting_for"] = json!("Reconnecting to the page");
    sharing(&mut shell, &share);
    assert!(!well(&shell));
    assert!(shell.shows("Reconnecting to the page"));
    share["watching"][0]["waiting_for"] = json!("");
    sharing(&mut shell, &share);
    assert!(well(&shell));
    shell.press("Leave live view");
    asked(&shell, "unwatch");

    share["watching"] = json!([]);
    sharing(&mut shell, &share);
    assert!(!well(&shell));
    assert!(shell.shows("Watch live"));
    sharing(&mut shell, &json!({}));
    assert!(!shell.shows("Watch live"));
    assert!(shell.shows("Live sharing is off"));
}

#[test]
fn narrow_live_views_keep_an_independent_exit_and_require_a_new_watch_after_leaving() {
    let mut shell = desk(true, "none", (390, 844));
    let mut share = offered_page();
    share["watching"] = json!([{
        "tab": SOURCE, "workspace": WORKSPACE, "host": LAPTOP, "shown_in": LOCAL,
        "as_page": true, "pictured": true, "waiting_for": "",
    }]);
    sharing(&mut shell, &share);
    assert!(well(&shell));
    assert!(has_item(&shell, "Fill the strip"));
    assert!(!shell.shows("Maximize"));
    shell.press("Leave live view");
    asked(&shell, "unwatch");
    share["watching"] = json!([]);
    sharing(&mut shell, &share);
    assert!(!well(&shell));
    assert!(!shell.ran("stop") && !shell.ran("watch"));
    shell.press("Watch live");
    asked(&shell, "watch");
    assert!(!shell.ran("take"));
}

#[test]
fn only_a_matching_offer_can_open_a_separate_page() {
    let mut shell = desk(true, "none", (320, 568));
    offers(&mut shell, LOCAL, WORKSPACE, LAPTOP);
    assert!(shell.shows("Open here"));
    assert!(!shell.shows("Watch live"));
    sharing(&mut shell, &offered_page());
    offers(&mut shell, SOURCE, "elsewhere", LAPTOP);
    assert!(!shell.shows("Open here"));
    offers(&mut shell, "another-tab", WORKSPACE, LAPTOP);
    assert!(!shell.shows("Open here"));
    offers(&mut shell, SOURCE, WORKSPACE, UNKNOWN);
    assert!(!shell.shows("Open here"));
    offers(&mut shell, SOURCE, WORKSPACE, "");
    assert!(!shell.shows("Open here"));
    offers(&mut shell, SOURCE, WORKSPACE, LAPTOP);
    let mut unavailable = offered_page();
    for (state, reason) in [("away", "offline"), ("left", "left the workspace")] {
        unavailable["hosted"] = json!([{
            "tab": LOCAL, "workspace": WORKSPACE, "state": state, "waiting_for": "",
        }]);
        sharing(&mut shell, &unavailable);
        assert!(shell.shows(reason));
        assert!(!shell.shows("Open here"));
        assert!(!shell.shows("Watch live"));
    }
    sharing(&mut shell, &offered_page());
    assert!(shell.shows("Watch live"));
    shell.press("Open here");
    assert_eq!(shell.called.called().1, "take");
    assert_eq!(shell.called.argument("offer"), Value::text("transfer"));
    assert!(!shell.ran("watch"));
}

/// A menu row as the shell publishes it to the menu.
fn has_item(shell: &StagedWindow, label: &str) -> bool {
    let tree = shell.instance.root_tree().expect("the desktop's tree");
    labelled_key_opt(&tree, "ui.MenuItem", label).is_some()
}

fn pending_share() -> Json {
    json!({"starting": [{
        "tab": LOCAL, "workspace": WORKSPACE, "app_id": "so.tilo.browser",
        "awaits_page": true, "waiting_for": "Waiting for the page",
    }]})
}

#[test]
fn the_automatic_people_card_steps_aside_for_the_remote_page() {
    let mut shell = desk(true, "none", (840, 720));
    let (team, _) = staged("the shell's widgets");
    let at = ResourceRef::parse_id("session:people", "so.tilo.device#People").unwrap();
    let (mut people, _) = team.runtime().reading(&at).expect("the staged roster");
    people["rows"].as_array_mut().unwrap().truncate(1);
    reading(&mut shell, "session:people", &people);
    let at = "devices/{device}/settings/widgets";
    let mut widgets = json!({"team": {
        "enabled": true, "show": "pause", "places": [], "always_on_strips": [], "width": null,
    }});
    let card = |window: &StagedWindow| {
        let tree = window.instance.root_tree().unwrap();
        labelled_key_opt(&tree, "ui.FloatingPanel", "People here").is_some()
    };
    reading(&mut shell, at, &widgets);
    assert!(!card(&shell));
    sharing(&mut shell, &offered_page());
    offers(&mut shell, SOURCE, WORKSPACE, LAPTOP);
    assert!(shell.shows("Open here") && shell.shows("Watch live"));
    assert!(!card(&shell));
    widgets["team"]["show"] = json!("always");
    reading(&mut shell, at, &widgets);
    assert!(card(&shell), "the person's explicit choice still wins");
    widgets["team"]["show"] = json!("pause");
    reading(&mut shell, at, &widgets);
    let host = shell.instance.host().unwrap();
    reading(
        &mut shell,
        "session:windows",
        &browser(&host, false, "live"),
    );
    assert!(card(&shell), "switching to a local page restores the card");
}

#[test]
fn a_small_screen_keeps_stop_in_reach_outside_the_shared_window() {
    let mut theme = Theme::dark();
    theme.reduce_motion = true;
    let mut shell = StagedWindow::staged("the default shell", (320, 568), theme);
    sharing(&mut shell, &pending_share());
    shell.press("Sharing 1 window");
    shell.press("Stop sharing");
    assert_eq!(shell.called.called().1, "stop");
    assert_eq!(shell.called.argument("tab"), Value::text(LOCAL));
}

#[test]
fn desktop_bars_keep_stop_and_microphone_accessible_on_touch() {
    for preset in ["the windows preset", "the macos preset"] {
        let mut shell =
            StagedWindow::staged(preset, (320, 568), Theme::dark().with_reduce_motion(true));
        shell
            .harness
            .set_interaction_environment(tilo_ui_base::interaction::InteractionEnvironment::TOUCH);
        shell.harness.relayout();
        reading(
            &mut shell,
            "sound",
            &json!({"uses": [{
                "client_id": 7, "pid": 4242, "app_id": "so.tilo.meet", "label": "Meet",
                "binary": "meet", "kind": "microphone",
            }]}),
        );
        sharing(&mut shell, &pending_share());
        assert!(
            shell.shows("Meet is using the microphone"),
            "{:?}",
            shell.said()
        );
        shell.tap("Sharing 1 window");
        shell.tap("Stop sharing");
        assert_eq!(shell.called.called().1, "stop");
        assert_eq!(shell.called.argument("tab"), Value::text(LOCAL));
        sharing(&mut shell, &json!({"starting": [], "sharing": []}));
        assert!(!shell.shows("Sharing 1 window"));
        shell.tap("Meet is using the microphone");
        assert_eq!(
            shell.called.argument("surface"),
            Value::text("quick-settings")
        );
    }
}

#[test]
fn a_small_window_can_close_find_without_stopping_a_share() {
    let mut shell = desk(false, "live", (320, 568));
    let host = shell.instance.host().unwrap();
    let mut windows = browser(&host, false, "live");
    windows["all"][0]["bar_field"] = json!("find");
    reading(&mut shell, "session:windows", &windows);
    sharing(&mut shell, &pending_share());
    shell.press("Close the search");
    assert_eq!(shell.called.called().1, "bar-search-close");
    assert!(!shell.ran("stop"));
    shell.press("Starting share…");
    shell.press("Stop sharing");
    assert_eq!(shell.called.called().1, "stop");
}

#[test]
fn a_read_only_page_can_be_stopped_while_waiting_and_never_offers_control() {
    let mut shell = desk(false, "live", (1280, 800));
    assert!(shell.shows("Maximize"));
    assert!(has_item(&shell, "Search this window"));
    assert!(has_item(&shell, "History of this window"));
    assert!(has_item(&shell, "Back in this window"));
    shell.press("Share this window");
    assert!(shell.shows("Only you can click or type"));
    assert!(shell.shows("Text and form entries are visible"));
    assert!(!shell.ran("share"));
    shell.press("Share live with workspace");
    assert_eq!(shell.called.called().1, "share");
    assert_eq!(shell.called.argument("tab"), Value::text(LOCAL));
    sharing(&mut shell, &pending_share());
    assert!(!shell.shows("Share this window"));
    shell.press("Starting share…");
    shell.press("Stop sharing");
    assert_eq!(shell.called.called().1, "stop");
    assert_eq!(shell.called.argument("tab"), Value::text(LOCAL));
    let mut shares = json!({"sharing": [{
        "tab": LOCAL, "workspace": WORKSPACE, "app_id": "so.tilo.browser",
        "input_allowed": false, "as_page": true, "viewers": [{"peer": "18446744073709551615", "can_control": false}],
        "streaming": false, "waiting_for": "Waiting for the page", "opened_from": "",
    }]});
    sharing(&mut shell, &shares);
    assert!(shell.shows("Shared, 1 waiting"));
    assert!(!shell.shows("Shared, 1 watching"));
    shares["sharing"][0]["streaming"] = json!(true);
    shares["sharing"][0]["waiting_for"] = json!("");
    sharing(&mut shell, &shares);
    assert!(shell.shows("Shared, 1 watching"));
    assert!(has_item(&shell, "Stop sharing"));
    assert!(!has_item(&shell, "Let them control it"));
    assert!(!shell.shows(UNKNOWN));
    let protected = desk(false, "withheld", (1280, 800));
    assert!(!protected.shows("Share this window"));
    assert!(!has_item(&protected, "Share live with workspace"));
}

/// A long device label keeps its full spoken name without covering the adjacent controls.
#[test]
fn a_continuation_leaves_room_for_notifications() {
    for (width, mut theme) in [(840, Theme::light()), (1280, Theme::dark())] {
        theme.reduce_motion = true;
        let mut shell = StagedWindow::staged("the default shell", (width, 720), theme);
        let device = "The laptop upstairs by the window in the studio";
        reading(
            &mut shell,
            "session:continuity",
            &json!({
                "offer": "transfer", "app": "Browser", "app_id": "so.tilo.browser",
                "tab": SOURCE, "workspace": WORKSPACE, "device": device,
            }),
        );
        let spoken = shell.accessible();
        let bounds = |name: &str| {
            spoken
                .iter()
                .find(|node| {
                    node.name
                        .as_ref()
                        .is_some_and(|text| text.starts_with(name))
                })
                .and_then(|node| node.bounds)
                .unwrap_or_else(|| {
                    panic!(
                        "missing {name:?} on the {width} wide bar: {:?}",
                        shell.said()
                    )
                })
        };
        let accept = format!("Continue Browser from {device}");
        let dismiss = format!("Dismiss Browser from {device}");
        let take = bounds(&accept);
        let bell = bounds("Notifications");
        assert!(
            take.x0 >= 0.0 && take.x1 <= bell.x0 && bell.x1 <= f64::from(width),
            "the offer and the bell at {width}: {take:?} {bell:?}"
        );
        if width == 840 {
            assert!(has_item(&shell, &accept));
            assert!(has_item(&shell, &dismiss));
        } else {
            let dismiss = bounds(&dismiss);
            assert!(
                take.x1 <= dismiss.x0 && dismiss.x1 <= bell.x0,
                "the offer and the bell at {width}: {take:?} {dismiss:?} {bell:?}"
            );
        }
    }
}
