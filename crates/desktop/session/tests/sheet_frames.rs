//! A hosted sheet is what the session shows and what its control socket names: the frame a snapshot
//! writes has the sheet's own pixels in it, and `list_targets` lists the controls the sheet is
//! pressed by — the same way an app's window is listed and pressed.
//! A sheet is drawn by a hosted surface of the session's own, not by a client's window, so both
//! halves are the session's to answer: what it composited, and what it lends a tool that presses by
//! name.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::path::Path;

use serde_json::{Value, json};
use tilo_device_surfaces::workspace_settings::Tab;
use tilo_session::{Options, Session};
use tilo_session_core::desktop::verbs::CHROME_RESOURCE;

/// A headless session on one display, its control socket at `socket` .
fn session(socket: &Path) -> Session {
    crate::common::headless(Options {
        collab: false,
        test_control: Some(socket.to_path_buf()),
        ..Options::default()
    })
}

/// Invoke `action` of `resource` , as the person's own choice.
fn invoke(session: &mut Session, resource: &str, action: &str) {
    session
        .invoke(resource, action, &serde_json::Map::new())
        .unwrap_or_else(|error| panic!("{resource} {action}: {error:?}"));
    session
        .step(std::time::Duration::from_millis(1))
        .expect("a frame");
}

/// The shell as `snapshot` writes it, the request `tilo-control snapshot` makes.
fn snapshot(session: &mut Session, socket: &Path, path: &Path) -> image::RgbaImage {
    let answer = crate::common::control(
        session,
        socket,
        &json!({"op": "snapshot", "path": path.to_str().unwrap()}),
    );
    assert_eq!(answer, json!({"ok": {"frame": 0}}), "{answer}");
    image::open(path).expect("a PNG").into_rgba8()
}

/// The controls the socket lists, by name.
fn targets(session: &mut Session, socket: &Path) -> Vec<String> {
    let answer = crate::common::control(session, socket, &json!({"op": "list_targets"}));
    answer["targets"]
        .as_array()
        .unwrap_or_else(|| panic!("list_targets answers its targets: {answer}"))
        .iter()
        .filter_map(|target: &Value| target["name"].as_str().map(str::to_owned))
        .collect()
}

/// Where `after` differs from `before` : what the sheet changed, and how much of the display that
/// is.
fn differed(before: &image::RgbaImage, after: &image::RgbaImage) -> (u32, u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    let mut changed: u32 = 0;
    for y in 0..after.height() {
        for x in 0..after.width() {
            if before.get_pixel(x, y) != after.get_pixel(x, y) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                changed = changed.saturating_add(1);
            }
        }
    }
    (x0, y0, x1, y1, changed)
}

#[test]
fn a_sheet_the_person_opened_is_in_the_snapshot_and_its_controls_are_listed() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = session(&socket);

    let shell = snapshot(&mut session, &socket, &root.path().join("shell.png"));
    invoke(&mut session, CHROME_RESOURCE, "workspace-settings");
    let state = session
        .workspace_settings()
        .expect("the session hosts the workspace settings sheet")
        .clone();
    assert!(state.is_open(), "the sheet the person opened is up");

    // The next frame is the sheet's: the display changed where the sheet stands, over a large part
    // of it.
    let sheet = snapshot(&mut session, &socket, &root.path().join("sheet.png"));
    let (x0, y0, x1, y1, changed) = differed(&shell, &sheet);
    assert!(
        x1 > x0 && y1 > y0,
        "the snapshot shows the sheet: nothing changed in it"
    );
    assert!(
        changed > 40_000,
        "the sheet's own panel is drawn, not a sliver of it: {changed} pixels changed, \
         between ({x0}, {y0}) and ({x1}, {y1})"
    );

    // And the shell names the controls the sheet is pressed by, as it names an app's window's: the
    // tabs it switches with, by what they say.
    let people = tilo_session_core::desktop::i18n::t("workspace-settings-tab-people");
    let agents = tilo_session_core::desktop::i18n::t("workspace-settings-tab-agents");
    let listed = targets(&mut session, &socket);
    for name in [&people, &agents] {
        assert!(
            listed.iter().any(|target| target == name),
            "the sheet's {name} tab is a control a tool presses: {listed:?}"
        );
    }

    // A press on one of them through the socket reaches the sheet: its tabs switch as they do under
    // a person's press.
    let pressed = crate::common::control(
        &mut session,
        &socket,
        &json!({"op": "click_named", "name": agents, "verb": "activate"}),
    );
    assert_eq!(pressed, json!({"ok": {}}), "{pressed}");
    crate::common::until(
        &mut session,
        "the Agents tab to be the one shown",
        |session| {
            session
                .workspace_settings()
                .is_some_and(|state| state.settings().tab == Tab::Agents)
        },
    );
}

#[test]
fn the_invite_sheet_the_launchpad_opens_is_drawn_and_listed() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = session(&socket);

    let shell = snapshot(&mut session, &socket, &root.path().join("shell.png"));
    // The empty shell's launchpad is what the person presses to invite someone: the sheet it opens
    // is the session's own, drawn over the shell.
    let invite = tilo_session_core::desktop::i18n::t("invite-title");
    let pressed = crate::common::control(
        &mut session,
        &socket,
        &json!({"op": "click_named", "name": invite, "verb": "activate"}),
    );
    assert_eq!(pressed, json!({"ok": {}}), "{pressed}");
    session
        .step(std::time::Duration::from_millis(1))
        .expect("a frame");
    let open = session
        .invite_sheet()
        .expect("the session hosts the invite sheet")
        .is_open();
    assert!(open, "the launchpad's invite card puts the sheet up");

    let sheet = snapshot(&mut session, &socket, &root.path().join("invite.png"));
    let (x0, y0, x1, y1, changed) = differed(&shell, &sheet);
    assert!(
        x1 > x0 && y1 > y0,
        "the snapshot shows the invite sheet: nothing changed in it"
    );
    assert!(
        changed > 40_000,
        "the invite sheet's own card is drawn, not a sliver of it: {changed} pixels changed, \
         between ({x0}, {y0}) and ({x1}, {y1})"
    );

    let close = tilo_session_core::desktop::i18n::t("invite-close");
    let listed = targets(&mut session, &socket);
    assert!(
        listed.iter().any(|target| target == &close),
        "the invite sheet's {close} control is one a tool presses: {listed:?}"
    );
}

/// Whether the session shows `text` anywhere: drawn and said, as a person and a screen reader
/// meet it.
fn says(session: &mut Session, socket: &Path, text: &str) -> bool {
    let answer = crate::common::control(session, socket, &json!({"op": "says", "text": text}));
    answer["answer"]["says"]
        .as_bool()
        .unwrap_or_else(|| panic!("`says` answers whether it does: {answer}"))
}

/// The tab `name` of workspace settings as the control socket lists it: the control by that name
/// on the line of the strip's Agents tab (the one tab this test never chooses), not the top bar's
/// People button. Its place, and whether it shows itself chosen.
fn settings_tab(session: &mut Session, socket: &Path, name: &str) -> Option<([f64; 4], bool)> {
    let agents = tilo_session_core::desktop::i18n::t("workspace-settings-tab-agents");
    let answer = crate::common::control(session, socket, &json!({"op": "list_targets"}));
    let targets = answer["targets"].as_array()?.clone();
    let place = |target: &Value| -> Option<[f64; 4]> {
        let rect = target["rect"].as_array()?;
        Some([
            rect.first()?.as_f64()?,
            rect.get(1)?.as_f64()?,
            rect.get(2)?.as_f64()?,
            rect.get(3)?.as_f64()?,
        ])
    };
    let strip = targets
        .iter()
        .find(|target| target["name"] == agents.as_str())
        .and_then(place)?;
    // The strip's line: the band Agents stands in, which every tab's middle falls in.
    let (top, bottom) = (strip[1], strip[1] + strip[3]);
    targets
        .iter()
        .filter(|target| target["name"] == name)
        .find_map(|target| {
            let rect = place(target)?;
            let middle = rect[1] + rect[3] / 2.0;
            (top <= middle && middle <= bottom)
                .then(|| (rect, target["selected"].as_bool().unwrap_or(false)))
        })
}

/// Press the tab `name` of workspace settings with the pointer where it is drawn, as the person
/// does.
fn press_tab(session: &mut Session, socket: &Path, name: &str) {
    let ([x, y, w, h], _) = settings_tab(session, socket, name).unwrap_or_else(|| {
        let listed = crate::common::control(session, socket, &json!({"op": "list_targets"}));
        let named: Vec<&Value> = listed["targets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|target| !target["name"].as_str().unwrap_or("~").contains('~'))
            .collect();
        panic!("the sheet's {name} tab stands on the strip's line: {named:?}")
    });
    assert!(
        w > 20.0 && h > 20.0,
        "the {name} tab stands at its own size, not squeezed: {w}×{h}"
    );
    let pressed = crate::common::control(
        session,
        socket,
        &json!({"op": "click_at", "x": x + w / 2.0, "y": y + h / 2.0}),
    );
    assert_eq!(pressed, json!({"ok": {}}), "{pressed}");
}

/// A press on a tab of workspace settings with the pointer, as the person does, shows that tab's
/// page under the strip: People's members, then Emoji's own control. The strip lights the tab
/// together with its page, never ahead of it.
#[test]
fn pressing_a_workspace_settings_tab_shows_its_page() {
    tabs_show_their_pages(true);
}

/// Workspace settings opened before the shell has drawn a frame, as an agent or a shortcut opens
/// them at once: the strip is laid out before its sheet has any room, and still stands with every
/// tab at its own size, listed and pressed as after the shell drew.
#[test]
fn workspace_settings_opened_before_the_first_frame_list_their_tabs() {
    tabs_show_their_pages(false);
}

/// Open workspace settings, the shell drawn first when `drawn_first`, and press People, then
/// Emoji, checking each page shows with its tab lit.
fn tabs_show_their_pages(drawn_first: bool) {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = session(&socket);
    if drawn_first {
        // The shell is up and drawn before the person opens the settings from its bar.
        snapshot(&mut session, &socket, &root.path().join("shell.png"));
    }
    invoke(&mut session, CHROME_RESOURCE, "workspace-settings");
    let shown = |session: &Session| {
        session
            .workspace_settings()
            .expect("the session hosts the workspace settings sheet")
            .settings()
    };
    assert_eq!(
        shown(&session).tab,
        Tab::General,
        "the settings open on General"
    );
    // The sheet is drawn, as the person sees it before pressing anything.
    snapshot(&mut session, &socket, &root.path().join("sheet.png"));

    // People: the page names the people sharing the workspace, which General does not.
    let people = tilo_session_core::desktop::i18n::t("workspace-settings-tab-people");
    press_tab(&mut session, &socket, &people);
    crate::common::until(
        &mut session,
        "the People tab to be the one shown",
        |session| shown(session).tab == Tab::People,
    );
    // Words only the People page says: how many share the workspace.
    let count = shown(&session).people.count;
    assert!(
        !count.is_empty(),
        "the People page says how many share the workspace"
    );
    crate::common::until(&mut session, "the People page under the strip", |session| {
        says(session, &socket, &count)
    });
    crate::common::until(
        &mut session,
        "the People tab lit with its page",
        |session| settings_tab(session, &socket, &people).is_some_and(|(_, lit)| lit),
    );
    let general = shown(&session).general;
    assert!(
        !says(&mut session, &socket, &general.identity.title),
        "General's page is gone once People shows: {:?}",
        general.identity.title
    );

    // Emoji: its own control, Add emoji, stands where People's page was.
    let emoji = tilo_session_core::desktop::i18n::t("workspace-settings-tab-emoji");
    press_tab(&mut session, &socket, &emoji);
    crate::common::until(
        &mut session,
        "the Emoji tab to be the one shown",
        |session| shown(session).tab == Tab::Emoji,
    );
    let emoji_count = shown(&session).emoji.count;
    assert!(
        !emoji_count.is_empty(),
        "the Emoji page says how many it holds"
    );
    crate::common::until(&mut session, "the Emoji page under the strip", |session| {
        says(session, &socket, &emoji_count)
    });
    crate::common::until(&mut session, "the Emoji tab lit with its page", |session| {
        settings_tab(session, &socket, &emoji).is_some_and(|(_, lit)| lit)
    });
    assert!(
        !says(&mut session, &socket, &count),
        "People's page is gone once Emoji shows: {count:?}"
    );
}
