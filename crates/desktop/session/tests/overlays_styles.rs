//! The tilolang shell's quick settings in every style: the panel the bar's status opens is the
//! shell's own view of the layout (`apps/tl/shell`), drawn over the same bar and dock whatever
//! style the person shows, and each control runs the session's own published actions, so a press,
//! the agent and the REPL change the same thing.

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
