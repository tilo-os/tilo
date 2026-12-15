//! The notification centre reading a notice whole. A notice that names nowhere to lead opens as
//! a page that says who sent it, its title and everything it says, and the way back names the
//! list it returns to. A sender that asked for no preview says so in place of its words, and a
//! page longer than a phone's room scrolls by the keyboard.
//!
//! The scenarios stage the centre's reading as the session publishes it; what the page's controls
//! call is recorded as the app's own actions, so a press is held to the verb it ran.

#![cfg(target_os = "linux")]
use tilo_ui_base::Theme;
use tilolang_runtime::UiNode;
use tilolang_runtime::Value;

use crate::shell_staged::StagedWindow;

fn surface(shell: &StagedWindow, here: &str, x: Option<f64>) {
    use serde_json::json;

    let host = shell.instance.host().expect("the shell's host");
    let place = x.map(|x| json!({"x": x, "y": 24.0, "w": 360.0, "h": 580.0}));
    crate::fixtures::set_reading(
        &host,
        "desktop:overlays",
        &json!({
            "here": here, "place": place,
            "overview_flight": 1.0, "switcher_revealed": false, "switcher_scope": "workspace",
            "spotlight": "", "history_app": "", "history_kind": "", "ask": "",
            "ask_detail": "", "ask_answer": "", "ask_open": false, "about": false,
            "emoji": false, "peek": null, "about_sheet": null, "strips_open": false
        }),
    );
}

/// A question has one place on the current display. Opening a notice
/// replaces the list, so the question needs its corner again.
#[test]
fn only_a_visible_notification_list_takes_over_the_question_banner() {
    use crate::fixtures::set_reading;
    use crate::shell_staged::{desktop, staged as scene};
    use serde_json::json;

    for (primary, place_x, reading, expected, detail) in [
        (true, 100.0, None, 1, false),
        (true, 100.0, Some(1), 1, true),
        (true, 100.0, Some(99), 1, false),
        // The centre is on the other output. This display keeps its
        // normal presentation, with banners on the primary display only.
        (true, 1400.0, None, 1, false),
        (false, 1400.0, None, 0, false),
        (false, 100.0, None, 1, false),
    ] {
        let mut shell = staged(
            "a call to change before approving",
            Theme::light(),
            (1280, 800),
        );
        let host = shell.instance.host().expect("the shell's host");
        set_reading(
            &host,
            "session:screen",
            &json!({
                "output": 0, "connector": "HEADLESS-1", "name": "Desk",
                "x": 0, "y": 0, "width": 1280, "height": 800, "scale": 1.0, "primary": primary
            }),
        );
        surface(&shell, "centre", Some(place_x));
        set_reading(
            &host,
            "session:notifications",
            &json!({
                "count": 1, "reading": reading, "quiet": null, "banners": [], "banner": null,
                "undo": false, "focused": null, "notices": [{
                    "number": 1, "title": "A saved copy", "body": "Backup complete.",
                    "from": "Files", "kind": "info", "seen": false, "preview": true,
                    "actions": [], "age_seconds": 0
                }]
            }),
        );
        shell.exchange();
        let failed = host.runtime().take_view_failures();
        assert!(failed.is_empty(), "a view failed: {failed:?}");
        let tree = shell.instance.root_tree().expect("the window's tree");
        let buttons = |property: &str, label: &str| {
            tree.of_kind("ui.Button")
                .into_iter()
                .filter(|button| {
                    crate::fixtures::given(button.props.get(property)) == Some(&Value::text(label))
                })
                .count()
        };
        assert_eq!(
            buttons("label", "Set alarm"),
            expected,
            "primary={primary} x={place_x} reading={reading:?}: {:?}",
            shell.said()
        );
        assert_eq!(
            buttons("accessible_name", "Back to notifications"),
            usize::from(detail),
            "primary={primary} x={place_x} reading={reading:?}: {:?}",
            shell.said()
        );
    }

    let (host, _) = scene("a press on the shell's own surfaces");
    set_reading(&host, "desktop:overlays", &json!({"here": "centre"}));
    let window = desktop(&host);
    assert_eq!(
        window.tree().of_kind("ui.Popover").len(),
        1,
        "the original press keeps its anchor"
    );
}

/// Even a long list under a pending decision keeps its header in reach.
/// Wheel the body to the last notice, then use the same Clear all button.
#[test]
fn a_full_centre_keeps_its_header_in_reach_while_the_notices_scroll() {
    use serde_json::json;

    let bounds = |shell: &StagedWindow, label: &str| {
        shell
            .accessible()
            .into_iter()
            .filter(|node| node.name.as_deref() == Some(label))
            .find_map(|node| node.bounds)
            .unwrap_or_else(|| panic!("no {label} in {:?}", shell.said()))
    };
    for (theme, width, height) in [(Theme::dark(), 1400, 920), (Theme::light(), 390, 844)] {
        let mut shell = staged("a call to change before approving", theme, (width, height));
        let host = shell.instance.host().expect("the shell's host");
        let rows: Vec<_> = (1..=10)
            .map(|number| {
                json!({
                    "number": number, "title": format!("Backup {number}"), "body": "Complete",
                    "from": "Files", "kind": "info", "seen": true, "preview": true,
                    "actions": [], "age_seconds": 0
                })
            })
            .collect();
        crate::fixtures::set_reading(
            &host,
            "session:notifications",
            &json!({
                "count": 0, "reading": null, "quiet": null, "banners": [], "banner": null,
                "undo": false, "focused": null, "notices": rows
            }),
        );
        shell.exchange();
        let header = bounds(&shell, "Clear all");
        let height = f64::from(height);
        assert!(
            header.y0 >= 0.0 && header.y1 < height,
            "clipped header {header:?}"
        );
        assert!(shell.shows("Set alarm"));
        shell
            .harness
            .hover_at(f64::from(width) - 150.0, height / 2.0);
        shell.harness.scroll(0.0, -80.0);
        shell.exchange();
        let last = bounds(&shell, "Backup 10");
        assert!(
            last.y0 >= header.y1 && last.y1 <= height,
            "last row {last:?}, header {header:?}"
        );
        assert_eq!(bounds(&shell, "Clear all"), header);
        shell.press("Clear all");
        assert!(shell.ran("clear"));
    }
}

/// The centre staged as its scenario in `theme` and `viewport`, with no view failed to draw.
fn staged(scenario: &str, theme: Theme, viewport: (u32, u32)) -> StagedWindow {
    let mut theme = theme;
    theme.reduce_motion = true;
    let shell = StagedWindow::staged(scenario, viewport, theme);
    let failed = shell
        .instance
        .host()
        .expect("the window runs a host")
        .runtime()
        .take_view_failures();
    assert!(failed.is_empty(), "a view failed: {failed:?}");
    let tree: UiNode = shell.instance.root_tree().expect("the window's tree");
    if let Some(reason) = tree
        .of_kind("ui.Text")
        .into_iter()
        .find(|node| node.key.contains("/reason"))
    {
        panic!("a view failed: {:?}", reason.props);
    }
    shell
}

/// A named key pressed into the window, as a person does.
fn press_key(shell: &mut StagedWindow, key: tilo_ui_base::winit::keyboard::NamedKey) {
    let event = tilo_ui_base::synthetic_input::key_press(
        tilo_ui_base::winit::keyboard::Key::Named(key),
        None,
    );
    shell.harness.send(&event);
    shell.exchange();
}

/// Whether the way back to the list stands on the page, named for what it returns to.
fn way_back(shell: &StagedWindow) -> bool {
    shell
        .accessible()
        .iter()
        .any(|node| node.name.as_deref() == Some("Back to notifications"))
}

/// A notice that names nowhere to lead is read whole, the way back returns to the list, and
/// Escape is that same way back from the keyboard.
#[test]
fn a_notice_nothing_can_open_is_read_in_full_and_the_way_back_returns_to_the_list() {
    let mut shell = staged(
        "the notification centre, reading a notice",
        Theme::light(),
        (1280, 900),
    );
    for words in [
        "Disk almost full",
        "Settings",
        "A backup of 40 GB is still writing to Home",
    ] {
        assert!(
            shell.shows(words),
            "the page says `{words}`: {:?}",
            shell.said()
        );
    }
    assert!(
        !shell.shows("Backup finished"),
        "the list stands behind the page, not beside it: {:?}",
        shell.said()
    );
    assert!(way_back(&shell), "the way back stands on the page");
    shell.press("Back to notifications");
    assert!(
        shell.ran("close-reading"),
        "the way back returns to the list: {:?}",
        shell.called.calls()
    );

    // Escape is the way back without reaching for the button.
    let mut shell = staged(
        "the notification centre, reading a notice",
        Theme::light(),
        (1280, 900),
    );
    press_key(&mut shell, tilo_ui_base::winit::keyboard::NamedKey::Escape);
    assert!(
        shell.ran("close-reading"),
        "Escape returns to the list: {:?}",
        shell.called.calls()
    );
}

/// A sender that asked for no preview keeps its words unseen; the same page on a phone, in the
/// dark, stands whole and scrolls by the keyboard.
#[test]
fn a_notice_it_may_not_preview_says_so_and_a_long_page_scrolls_on_a_phone() {
    let shell = staged(
        "the notification centre, reading a notice it may not preview",
        Theme::light(),
        (1280, 900),
    );
    assert!(
        shell.shows("Notification preview hidden"),
        "the page says the preview is hidden: {:?}",
        shell.said()
    );
    assert!(
        !shell.shows("The launch date is the 14th."),
        "none of the words it was sent with shows: {:?}",
        shell.said()
    );

    let mut shell = staged(
        "the notification centre, reading a notice",
        Theme::dark(),
        (320, 420),
    );
    assert!(shell.shows("Disk almost full"), "{:?}", shell.said());
    assert!(way_back(&shell), "the way back stands on a phone too");
    for node in shell.harness.inspection().root.nodes() {
        if node.rect[2] <= 0.0 || node.rect[3] <= 0.0 {
            continue;
        }
        assert!(
            node.rect[0] >= -1.0 && node.rect[0] + node.rect[2] <= 321.0,
            "nothing of the page runs off the display: {node:?}"
        );
    }
    // Tab walks the page's controls and then the region its words are in; the page keys move
    // them a screen at a time. The window decides where the keyboard starts.
    let top = |shell: &StagedWindow| {
        shell
            .harness
            .inspection()
            .root
            .nodes()
            .into_iter()
            .filter(|node| {
                node.semantics
                    .as_ref()
                    .and_then(|access| access.name.clone())
                    .is_some_and(|name| name.contains("A backup of 40"))
            })
            .map(|node| node.rect[1])
            .fold(f64::INFINITY, f64::min)
    };
    let before = top(&shell);
    assert!(
        before.is_finite(),
        "the words stand on the page: {:?}",
        shell.said()
    );
    let mut after = before;
    for _ in 0..4 {
        press_key(
            &mut shell,
            tilo_ui_base::winit::keyboard::NamedKey::PageDown,
        );
        after = top(&shell);
        if after < before - 1.0 {
            break;
        }
        press_key(&mut shell, tilo_ui_base::winit::keyboard::NamedKey::Tab);
    }
    assert!(
        after < before - 1.0,
        "PageDown pages the words: {before} → {after}"
    );
}

/// The centre's list as the person meets it: every notice stands under the sender that told it,
/// long titles read whole, and a row's dismiss is the notification's own verb, naming the notice
/// it puts away.
#[test]
fn the_centre_lists_many_notices_and_a_rows_dismiss_names_the_notice() {
    let mut shell = staged("the notification centre", Theme::light(), (1280, 900));
    for words in [
        "The release board moved to Review",
        "Calendar: Standup in 10 minutes",
        "Fieldwork is waiting for you",
    ] {
        assert!(
            shell.shows(words),
            "the list says `{words}`: {:?}",
            shell.said()
        );
    }
    assert!(
        shell.shows("Fieldwork"),
        "a group names the sender that told it: {:?}",
        shell.said()
    );
    shell.press("Dismiss");
    let calls = shell.called.calls();
    let (action, args) = calls
        .iter()
        .find(|(name, _)| name == "dismiss")
        .cloned()
        .unwrap_or_else(|| panic!("a row's dismiss ran the notification's verb: {calls:?}"));
    assert_eq!(action, "dismiss", "the notification centre's own verb");
    assert!(
        args.iter().any(|(named, value)| named == "notification"
            && match value {
                Value::Int(number) => *number > 0,
                Value::Opt(Some(number)) => matches!(**number, Value::Int(number) if number > 0),
                _ => false,
            }),
        "the dismiss names the notice it puts away: {args:?}"
    );
}

/// The centre holds the keyboard while it is open, and Tab walks its controls one after another
/// rather than standing on the first.
#[test]
fn tab_walks_the_controls_of_the_open_centre() {
    let mut shell = staged("the notification centre", Theme::dark(), (1280, 800));
    let mut held = vec![shell.holds_keyboard()];
    for _ in 0..4 {
        press_key(&mut shell, tilo_ui_base::winit::keyboard::NamedKey::Tab);
        held.push(shell.holds_keyboard());
    }
    assert!(
        held.iter().all(Option::is_some),
        "the open centre holds the keyboard: {held:?}"
    );
    let distinct: std::collections::BTreeSet<_> = held.iter().collect();
    assert_eq!(
        distinct.len(),
        held.len(),
        "each Tab moves to the next control: {held:?}"
    );
    for expected in held.iter().rev().skip(1) {
        shell.harness.key("Shift+Tab");
        shell.exchange();
        assert_eq!(
            &shell.holds_keyboard(),
            expected,
            "Shift+Tab retraces the list"
        );
    }
    assert_eq!(
        shell.holds_keyboard().as_deref(),
        Some("Search notifications")
    );
    shell.harness.type_text("backup");
    shell.exchange();
    assert!(shell.shows("Backup finished"), "{:?}", shell.said());
    assert!(!shell.shows("Three threads filed"), "{:?}", shell.said());
}

#[test]
fn closing_the_centre_returns_the_keyboard_to_the_shell() {
    let mut shell = staged("the notification centre", Theme::light(), (1280, 800));
    surface(&shell, "", None);
    shell.exchange();
    shell.harness.clear_focus();
    let mut visited = std::collections::BTreeSet::new();
    for _ in 0..2 {
        press_key(&mut shell, tilo_ui_base::winit::keyboard::NamedKey::Tab);
        let before = shell.holds_keyboard().expect("a control on the desktop");
        assert!(
            visited.insert(before.clone()),
            "Tab went on to another control"
        );
        surface(&shell, "centre", None);
        shell.exchange();
        assert_eq!(
            shell.holds_keyboard().as_deref(),
            Some("Search notifications")
        );
        assert!(
            shell
                .harness
                .focus_access_nodes()
                .iter()
                .all(|node| node.name.as_ref() != Some(&before)),
            "the centre keeps Tab inside it"
        );
        surface(&shell, "", None);
        shell.exchange();
        assert_eq!(shell.holds_keyboard(), Some(before));
    }
}
