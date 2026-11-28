//! The tilolang shell's system overlays in every style: the quick settings the bar's status
//! opens, the notification centre the bell opens (and the banner a notice rises as), and the
//! launcher the dock's entry opens. Each is the shell's own view of the layout (`apps/tl/shell`),
//! drawn over the same bar and dock whatever style the person shows, and each runs the session's
//! own published actions, so a press, the agent and the REPL change the same thing.
//!
//! These fail without the change:
//!
//! - the launcher listed only the layout's own rows, never the installed apps, so a person could type
//!   "no" and Enter found nothing to open;
//! - there was no way to post a notice as a script or an agent (only an app's `notify`, or a
//!   service's own notice), so `session.notify` — and the banner and centre count it feeds — could
//!   not be driven end to end.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use std::time::Duration;

use serde_json::{Map, Value, json};
use tilo_compositor::{InputEvent, KeyRepeat, OutputConfig};
use tilo_session::{CLIPBOARD_RESOURCE, Options, Session};

const WIDTH: i32 = 1280;
const HEIGHT: i32 = 800;
/// The Escape key, evdev's.
const KEY_ESCAPE: u32 = 1;
/// The Enter key, evdev's.
const KEY_ENTER: u32 = 28;
/// The Backspace key, evdev's.
const KEY_BACKSPACE: u32 = 14;

fn options() -> Options {
    Options {
        presentation: ui::headless::fixture_runner_inputs,
        services: vec![Box::new(settings_sections::service::SettingsService::new())],
        // This device's apps, as the launcher reads them: the store `common::app_store` built and
        // pinned for the run, read once here as a device's store is.
        lists: tilo_session::Lists::fixed(tilo_session::AppLists::read()),
        ..Options::default()
    }
}

/// A session as the shell of a device daemon of the test's own: the styles it lists are the ones
/// the daemon publishes from the device's store.
fn session() -> Session {
    let mut session =
        crate::common::on_its_daemon(&[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)], options());
    session.compositor().set_key_repeat(KeyRepeat {
        delay: Duration::from_secs(1),
        rate: 0,
    });
    session
}

/// The layout as the session publishes it on its API: what an agent reads.
fn centre(session: &Session) -> tilo_session::hosted::NotificationCentre {
    serde_json::from_value(
        session
            .read("session:notifications")
            .expect("the session publishes its notifications"),
    )
    .expect("the notifications read as the centre")
}

#[track_caller]
fn until(session: &mut Session, done: impl FnMut(&mut Session) -> bool) {
    crate::common::until(session, "the shell's answer", done);
}

/// A press on the shell's control named `name` once it stands still: what a person does.
fn press(session: &mut Session, name: &str) {
    crate::common::press(session, name);
}

/// The person's appearance mode, as the settings' own section publishes it.
fn appearance_mode(session: &Session) -> Value {
    session
        .read("settings/appearance")
        .map(|section| section["mode"].clone())
        .unwrap_or_default()
}

/// Show the surface `surface` over the shell through the layout's own `show-surface`, as an agent
/// does, and run frames until it is up.
fn show(session: &mut Session, surface: &str) {
    session
        .invoke(
            "desktop:overlays",
            "show-surface",
            &Map::from_iter([("surface".to_owned(), Value::String(surface.to_owned()))]),
        )
        .unwrap();
    until(session, |session| {
        crate::common::shell_here(session) == surface
    });
}

/// Close the surface `surface` through the layout's own `close-surface`.
fn close(session: &mut Session, surface: &str) {
    session
        .invoke(
            "desktop:overlays",
            "close-surface",
            &Map::from_iter([("part".to_owned(), Value::String(surface.to_owned()))]),
        )
        .unwrap();
    until(session, |session| {
        crate::common::shell_here(session) == "none"
    });
}

/// Press `keycode` and let it up again, a frame apart, as the compositor sends it.
fn tap(session: &mut Session, keycode: u32) {
    for pressed in [true, false] {
        session
            .compositor()
            .input(InputEvent::Key { keycode, pressed })
            .unwrap();
        session.step(Duration::from_millis(1)).unwrap();
    }
}

/// Type lower-case letters on the keyboard, one key at a time.
fn type_text(session: &mut Session, text: &str) {
    const ROWS: [(&str, u32); 3] = [("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)];
    for letter in text.chars() {
        let keycode = ROWS
            .iter()
            .find_map(|(row, first)| {
                row.chars()
                    .position(|c| c == letter)
                    .map(|at| first + u32::try_from(at).unwrap())
            })
            .unwrap_or_else(|| panic!("no key types {letter:?}"));
        tap(session, keycode);
    }
}

/// Show the style `style` (`strips`, `frames`, `frameless`, `desktop`), as the bar's switch does: the
/// three canvas styles through the shell's own `show_style` (`show_preset`), and the desktop through
/// the chrome's `apply(windows_desktop)` preset, which draws the traditional desktop. Frames until
/// the layout has drawn it and placed its bar.
fn show_style(session: &mut Session, style: &str) {
    if style == "desktop" {
        session
            .run_shell_action("apply", vec![Value::from("windows_desktop")])
            .unwrap_or_else(|why| panic!("the layout shows {style}: {why}"));
        until(session, |session| {
            crate::common::preset_menu(session).is_none()
        });
    } else {
        let named = match style {
            "strips" | "frames" | "frameless" => format!("so.tilo.shell:{style}"),
            other => panic!("no such style {other}"),
        };
        crate::common::show_preset(session, &named);
    }
    // Frames for the new style's views to run and place their controls.
    for _ in 0..30 {
        session.step(Duration::from_millis(16)).unwrap();
    }
}

/// The styles the layout's bar offers, by the name the switch lists each under. The layouttop is last:
/// it is the chrome's own preset, so switching away from it mid-run would change the bar too.
fn styles() -> [(&'static str, &'static str); 4] {
    [
        ("strips", "Strips"),
        ("frames", "Frames"),
        ("frameless", "Frameless"),
        ("desktop", "Desktop"),
    ]
}

// ---- Quick settings ------------------------------------------------------------------------

/// In every style, the bar's status opens the quick settings, and the Dark mode tile runs
/// the appearance settings' own published action: the mode turns from what it was to the other,
/// as Settings and an agent turn it. The panel closes on Escape.
#[test]
fn quick_settings_opens_and_toggles_dark_mode_in_every_style() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _home = tilo_test_env::TestHome::new().unwrap();
    crate::common::app_store();
    let mut session = session();
    until(&mut session, |session| {
        session
            .accessible_labels()
            .iter()
            .any(|label| label.starts_with("Showing "))
    });
    for (key, name) in styles() {
        show_style(&mut session, key);
        // The status opens the quick settings: the network's button, named by the link it is on.
        session
            .invoke(
                "desktop:overlays",
                "show-surface",
                &Map::from_iter([(
                    "surface".to_owned(),
                    Value::String("quick-settings".to_owned()),
                )]),
            )
            .unwrap();
        until(&mut session, |session| {
            crate::common::shell_here(session) == "quick-settings"
        });
        until(&mut session, |session| {
            session.shell_control("Dark mode").is_some()
        });
        let dark = json!("dark");
        let was_dark = appearance_mode(&session) == dark;
        press(&mut session, "Dark mode");
        until(&mut session, |session| {
            (appearance_mode(session) == dark) != was_dark
        });
        // The tile's press reached the settings, named nowhere but the settings' own action.
        assert!(
            session.shell_refusals().is_empty(),
            "{name}: the dark mode tile reached the settings: {:?}",
            session.shell_refusals()
        );
        // Escape closes it, as a surface over the shell does.
        tap(&mut session, KEY_ESCAPE);
        until(&mut session, |session| {
            crate::common::shell_here(session) == "none"
        });
    }
}

/// A person whose history holds more copies than the panel offers at rest narrows it by typing:
/// the search field over the clipboard keeps the copies its words match and drops the rest, so
/// finding a line copied an hour ago is a word of it, not a scroll through everything. The copies
/// arrive through the clipboard's own published `copy`, as an app's Copy or an agent's call does.
#[test]
fn quick_settings_finds_a_copy_by_its_words() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _home = tilo_test_env::TestHome::new().unwrap();
    crate::common::app_store();
    let mut session = session();
    until(&mut session, |session| {
        session
            .accessible_labels()
            .iter()
            .any(|label| label.starts_with("Showing "))
    });
    for text in [
        "alphaprint",
        "betaprint",
        "gammaprint",
        "betapage",
        "deltapage",
    ] {
        session
            .invoke(
                CLIPBOARD_RESOURCE,
                "copy",
                &Map::from_iter([("text".to_owned(), Value::String(text.to_owned()))]),
            )
            .unwrap_or_else(|error| panic!("copy {text}: {error:?}"));
    }
    show(&mut session, "quick-settings");
    until(&mut session, |session| {
        session.shell_control("Keep alphaprint").is_some()
            && session.shell_control("Keep betaprint").is_some()
    });
    // Typing a word of one copy leaves it and the copies that hold it, and nothing else.
    press(&mut session, "Search copies");
    type_text(&mut session, "alpha");
    until(&mut session, |session| {
        session.shell_control("Keep alphaprint").is_some()
            && session.shell_control("Keep betaprint").is_none()
    });
    assert!(
        session.shell_refusals().is_empty(),
        "the clipboard's copies reached the shell: {:?}",
        session.shell_refusals()
    );
    close(&mut session, "quick-settings");
}

// ---- Notifications -------------------------------------------------------------------------

/// A notice posted through the session's own `notify` rises as the shell's banner (the toast) and
/// shows in the bell's count; the bell opens the centre with it listed, and its Dismiss takes it
/// off. Holds in every style: the banner and the centre are the layout's, drawn over whatever
/// style shows.
#[test]
fn a_notice_rises_as_a_banner_and_opens_the_centre_in_every_style() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _home = tilo_test_env::TestHome::new().unwrap();
    crate::common::app_store();
    let mut session = session();
    until(&mut session, |session| {
        session
            .accessible_labels()
            .iter()
            .any(|label| label.starts_with("Showing "))
    });
    for (key, style) in styles() {
        show_style(&mut session, key);
        // The session posts a notice, as an agent or the REPL does: the centre's own `notify`.
        session
            .invoke(
                "session:notifications",
                "notify",
                &Map::from_iter([
                    ("title".to_owned(), Value::String("Tea is ready".to_owned())),
                    (
                        "body".to_owned(),
                        Value::String("Steeped four minutes".to_owned()),
                    ),
                    ("from".to_owned(), Value::String("Clocks".to_owned())),
                    ("kind".to_owned(), Value::String("success".to_owned())),
                ]),
            )
            .unwrap_or_else(|error| panic!("{style}: notify: {error:?}"));
        // The banner (the toast) shows it, and the bell counts it.
        until(&mut session, |session| {
            session.shell_says("Tea is ready") && session.shell_says("Notifications, 1 unread")
        });
        // The bell opens the centre, and the notice is listed there.
        session
            .invoke(
                "desktop:overlays",
                "show-surface",
                &Map::from_iter([("surface".to_owned(), Value::String("centre".to_owned()))]),
            )
            .unwrap();
        until(&mut session, |session| {
            crate::common::shell_here(session) == "centre"
        });
        until(&mut session, |session| {
            session.shell_control("Tea is ready").is_some()
        });
        // Dismiss takes it off the screen, through the centre's own `dismiss`.
        let id = centre(&session)
            .notices
            .iter()
            .find(|notice| notice.title == "Tea is ready")
            .map_or_else(
                || panic!("{style}: the centre names the notice"),
                |notice| notice.number,
            );
        session
            .invoke(
                "session:notifications",
                "dismiss",
                &Map::from_iter([("notification".to_owned(), Value::from(id))]),
            )
            .unwrap();
        until(&mut session, |session| {
            !centre(session)
                .notices
                .iter()
                .any(|notice| notice.title == "Tea is ready")
        });
        assert!(
            session.shell_refusals().is_empty(),
            "{style}: the notice's actions reached the layout: {:?}",
            session.shell_refusals()
        );
        close(&mut session, "centre");
    }
}

// ---- The launcher --------------------------------------------------------------------------

/// The launcher lists the installed apps (Notes among them), typing narrows them, and Enter opens
/// the first: typing "no" and Enter presses the layout's own `open-app` for Notes. Holds in every
/// style, the launcher being the shell's one view over all of them.
#[test]
fn the_launcher_lists_apps_filters_and_opens_notes_on_enter() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _home = tilo_test_env::TestHome::new().unwrap();
    crate::common::app_store();
    let mut session = session();
    until(&mut session, |session| {
        session
            .accessible_labels()
            .iter()
            .any(|label| label.starts_with("Showing "))
    });
    // The apps the session reads from the store, as the launcher lists them.
    until(&mut session, |session| {
        session.read("session:apps").is_some_and(|apps| {
            apps["installed"]
                .as_array()
                .is_some_and(|apps| apps.iter().any(|app| app["key"] == "so.tilo.notes"))
        })
    });
    for (key, style) in styles() {
        show_style(&mut session, key);
        show(&mut session, "launcher");
        // The launcher lists Notes before anything is typed: the installed apps are the list,
        // not only the layout's own rows.
        until(&mut session, |session| {
            session.shell_control("Notes").is_some()
        });
        // Typing narrows to Notes: the only app row left named before the layout's own rows.
        // The launcher keeps the person's last query in its field (`launcher.tl`): a style shown
        // after another opens it on the "no" typed there, which the person clears first.
        let field = crate::common::LAUNCHER_SEARCH;
        press(&mut session, field);
        for _ in 0.."no".len() {
            crate::common::key(&mut session, KEY_BACKSPACE);
        }
        type_text(&mut session, "no");
        until(&mut session, |session| {
            session.shell_control("Notes").is_some()
        });
        // Enter opens the first app: the layout starts Notes, through its own `open-app`, and
        // holds the place its window takes. The window list names the windows a person can walk
        // to, not the place a launch holds while its window comes, and this session starts no app
        // here: the place showing Notes is what says the launch was asked for.
        tap(&mut session, KEY_ENTER);
        until(&mut session, |session| {
            crate::common::places(session)
                .iter()
                .any(|place| place.shows == "so.tilo.notes")
        });
        assert!(
            session.shell_refusals().is_empty(),
            "{style}: the launcher's Enter reached the layout: {:?}",
            session.shell_refusals()
        );
        // The app opened as a tab of the workspace in front, so the launcher is done: a later
        // style starts from the layout at rest with Notes closed again.
        if crate::common::shell_here(&session) != "none" {
            close(&mut session, "launcher");
        }
        // A colon is text, never the search's query language: `app:` typed in the field keeps the
        // launcher drawn, its field and rows in place.
        show(&mut session, "launcher");
        press(&mut session, field);
        type_text(&mut session, "app");
        assert!(session.compositor().type_char(':').expect("a key types it"));
        session.step(Duration::from_millis(16)).expect("step");
        session.step(Duration::from_millis(16)).expect("step");
        let drawn = session.accessible_labels().join("\n");
        assert!(
            drawn.contains(field) && !drawn.contains("This couldn't be shown"),
            "{style}: `app:` is text and the launcher still draws: {drawn:?}"
        );
        // Clear whatever the field holds, so the next style opens the launcher at rest.
        for _ in 0..32 {
            crate::common::key(&mut session, KEY_BACKSPACE);
        }
        close(&mut session, "launcher");
    }
}

// ---- Refusals --------------------------------------------------------------------------------

/// A link the person follows to an app this device does not have is refused by the device's
/// dispatch, and the person hears it as the notice a failed press gets.
#[test]
fn a_link_the_person_follows_that_is_refused_says_why() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut fixture = crate::common::linked::Builder::without_an_app().start();
    fixture
        .session
        .invoke(
            "session:invite",
            "open-link",
            &Map::from_iter([(
                "link".to_owned(),
                Value::String("tilo://open#/me/so.tilo.notes".to_owned()),
            )]),
        )
        .expect("the link is followed");
    until(&mut fixture.session, |session| {
        centre(session)
            .notices
            .iter()
            .any(|notice| notice.title == "Opening that app did not work")
    });
    let notice = centre(&fixture.session)
        .notices
        .into_iter()
        .find(|notice| notice.title == "Opening that app did not work")
        .expect("the refusal is said");
    assert!(
        !notice.body.is_empty(),
        "the notice names why the link opened nothing: {notice:?}"
    );
}
