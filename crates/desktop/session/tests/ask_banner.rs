//! A program's question standing with the banners: a program asks whether its app may reach the
//! internet, the session keeps the call as the person's asked record, and the shell draws that
//! question as a card in the corner of the display, over what the person works on.
//!
//! The card is one panel: its own ground, the question's words inside it and the answers under
//! them. It stands at a banner's width, never shrunk to just its padding, so the words are read
//! and the yes is drawn where a person presses it. The test walks the whole path in a light look
//! and a dark one: the question is asked on the program's own channel, the session raises it
//! through the device's dispatch, the record is drawn by the shell's own views, and pressing the
//! yes answers the call the program waits on. An app the person declined the internet for starts
//! nothing: the launch is refused, and says why where they look.
//!
//! `ASK_BANNER_DISPLAY` (as `WIDTHxHEIGHT`, default 1280x800) lays the whole test out on another
//! display, so the same run proves the banner at a phone's width; `TL_SHELL_SHOTS` keeps the
//! frames it draws.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session outlives every call"
)]

use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value, json};
use tilo_compositor::{OutputConfig, Screenshot};
use tilo_desktop_search::providers::AppEntry;
use tilo_service::{AskReceiver, AskSender, Question};
use tilo_session::{AppLists, AppSocket, Launches, Lists, Options, Session};

/// One display's refresh: how often the session asks its clients for their next frame.
const REFRESH: Duration = Duration::from_millis(16);
/// The band the bar takes at the top of the shell, above the room a banner stands in.
const BAR: i32 = 44;
/// The person's settings, which publish the appearance section a look is chosen through.
const APPEARANCE: &str = "settings/appearance";
/// The words the question shows, as its title names what the app reaches.
const ASKED: &str = "wants to use the internet";
/// The question's own line under its title.
const DETAIL: &str = "YouTube wants to reach any website.";
/// The yes a plain permission question offers.
const YES: &str = "Allow";
/// The way out beside it.
const NO: &str = "Don't allow";

/// The display the test runs on: `ASK_BANNER_DISPLAY`'s `WIDTHxHEIGHT`, else a laptop's.
fn display() -> (i32, i32) {
    static SIZE: std::sync::OnceLock<(i32, i32)> = std::sync::OnceLock::new();
    *SIZE.get_or_init(|| {
        std::env::var("ASK_BANNER_DISPLAY")
            .ok()
            .and_then(|text| {
                let (width, height) = text.split_once('x')?;
                Some((width.parse().ok()?, height.parse().ok()?))
            })
            .unwrap_or((1280, 800))
    })
}

/// A headless session at the test's display, its shell the whole screen, with the person's
/// settings beside it and the channel their programs ask their questions on: the programs' side of
/// it and the `asked` records the session reads are the same channel.
fn session() -> (Session, AskSender, AskReceiver) {
    let (width, height) = display();
    let (asks, questions) = tilo_service::asks::channel();
    let session = crate::common::on_its_daemon(
        &[OutputConfig::new("HEADLESS-1", width, height)],
        Options {
            services: vec![Box::new(settings_sections::service::SettingsService::new())],
            asks: Some((asks.clone(), questions.clone())),
            lists: installed_apps(),
            collab: false,
            ..Options::default()
        },
    );
    (session, asks, questions)
}

/// [`session`] too, with the development control socket open at `socket`: what a test lists and
/// presses by name or by what a control does, as `tilo-control` does.
fn session_with_control(socket: &Path) -> (Session, AskSender, AskReceiver) {
    let (width, height) = display();
    let (asks, questions) = tilo_service::asks::channel();
    let session = crate::common::on_its_daemon(
        &[OutputConfig::new("HEADLESS-1", width, height)],
        Options {
            asks: Some((asks.clone(), questions.clone())),
            lists: installed_apps(),
            collab: false,
            test_control: Some(socket.to_path_buf()),
            ..Options::default()
        },
    );
    (session, asks, questions)
}

/// The apps this device lists as installed, as the session reads them: a question is asked by an
/// app the person has installed here, so the card names it by the device's name for it.
fn installed_apps() -> Lists {
    Lists::fixed(AppLists {
        applications: vec![
            AppEntry {
                id: "so.tilo.tube".to_owned(),
                title: "YouTube".to_owned(),
                category: None,
            },
            AppEntry {
                id: REACHING.to_owned(),
                title: "Reaching".to_owned(),
                category: None,
            },
        ],
        ..AppLists::default()
    })
}

/// The question an app asks before it first reaches the internet, as the session asks it of its
/// programs: the kind the app's launch asks in, the app it is asked for, and the sites it declares
/// (`*` is any).
fn network_question(handle: &str) -> Question {
    Question {
        handle: handle.to_owned(),
        kind: "app.network".to_owned(),
        app_id: Some("so.tilo.tube".to_owned()),
        label: "YouTube".to_owned(),
        details: json!({ "hosts": ["*"], "calls": false }),
    }
}

/// Run frames until the shell shows the control `name`.
#[track_caller]
fn until_control(session: &mut Session, name: &str) {
    crate::common::wait_for(session, format!("the control {name:?}"), |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        crate::common::on_screen_at(session, name, display().0, display().1).map(|_| ())
    });
}

/// The identity of the control `name`, once the shell draws it: what it does, as a caller names
/// it ([`tilo_session::Session::controls`]).
#[track_caller]
fn identity_of(session: &mut Session, name: &str) -> String {
    crate::common::wait_for(
        session,
        format!("the control {name:?}'s identity"),
        |session| {
            session.settle_services();
            session.step(REFRESH).expect("step");
            session
                .controls()
                .into_iter()
                .find(|control| control.name == name && control.identity.is_some())
                .and_then(|control| control.identity)
        },
    )
}

/// Run frames until the question `handle` has reached the session that raises it: the program's
/// side of the channel says so, whatever the shell has drawn yet.
#[track_caller]
fn until_raised(session: &mut Session, questions: &AskReceiver, handle: &str) {
    crate::common::wait_for(
        session,
        format!("the question {handle:?} to be asked"),
        |session| {
            session.settle_services();
            session.step(REFRESH).expect("step");
            questions.question(handle).is_some().then_some(())
        },
    );
}

/// Run frames until the shell shows no control named `name`.
#[track_caller]
fn until_gone(session: &mut Session, name: &str) {
    crate::common::wait_for(session, format!("{name} to go"), |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        crate::common::on_screen_at(session, name, display().0, display().1)
            .is_none()
            .then_some(())
    });
}

/// Choose the appearance `theme` in `mode` as Settings does, and run frames until the shell reads
/// the choice: what the next frame is drawn in.
#[track_caller]
fn choose(session: &mut Session, theme: &str, mode: &str) {
    // The settings service publishes its sections on a pass of its own.
    crate::common::wait_for(session, "the appearance section", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        session.read(APPEARANCE)
    });
    // The frame the shell draws before the switch: the look it shows now.
    let before = frame(session);
    let key = if mode == "light" {
        "light_theme"
    } else {
        "dark_theme"
    };
    // The person's own accent, chosen rather than the hue a scratch identity derives: the same
    // in every run of the test, so the looks it captures compare.
    for (field, value) in [(key, theme), ("mode", mode), ("accent", "violet")] {
        let arguments: Map<String, Value> = json!({ "value": value })
            .as_object()
            .expect("an object")
            .clone();
        session
            .invoke(
                APPEARANCE,
                &settings_store::workspace::verb(field),
                &arguments,
            )
            .unwrap_or_else(|error| panic!("set {field}: {error:?}"));
    }
    let held = |session: &Session| {
        let read = session
            .read(APPEARANCE)
            .unwrap_or_else(|| panic!("the session publishes the appearance section"));
        read.get(key) == Some(&json!(theme))
            && read.get("mode") == Some(&json!(mode))
            && read.get("accent") == Some(&json!("violet"))
    };
    crate::common::wait_for(session, format!("the {mode} look"), |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        held(session).then_some(())
    });
    // The shell draws the look on the frames after it reads it, and a narrower display lays its
    // page out again: run frames until the look stands below the bar and then stops changing, so
    // a capture taken now is the look at rest and not one on its way.
    let mut last = frame(session);
    let mut drawn = !same_below_bar(&before, &last);
    for _ in 0..240 {
        session.settle_services();
        for _ in 0..2 {
            session.step(REFRESH).expect("step");
        }
        let next = frame(session);
        if !drawn {
            drawn = !same_below_bar(&before, &next);
            last = next;
            continue;
        }
        if same_below_bar(&last, &next) {
            return;
        }
        last = next;
    }
    assert!(drawn, "the shell draws the {mode} look");
}

/// The frame the session draws now, without keeping it.
fn frame(session: &mut Session) -> Screenshot {
    session
        .compositor()
        .screenshot("HEADLESS-1")
        .expect("a frame of the display")
}

/// Whether two frames stand the same under the bar: the bar's clock may tick between them, and
/// nothing a look changes stands there.
fn same_below_bar(a: &Screenshot, b: &Screenshot) -> bool {
    let (start, width) = (BAR.max(0), a.width);
    let row = usize::try_from(width).unwrap_or(0) * 4;
    let from = usize::try_from(start).unwrap_or(0) * row;
    a.rgba.get(from..) == b.rgba.get(from..)
}

/// Whether `inner` stands inside `outer`, a pixel of rounding either way.
fn inside(outer: (f64, f64, f64, f64), inner: (f64, f64, f64, f64)) -> bool {
    let (ox, oy, ow, oh) = outer;
    let (ix, iy, iw, ih) = inner;
    ix >= ox - 1.0 && iy >= oy - 1.0 && ix + iw <= ox + ow + 1.0 && iy + ih <= oy + oh + 1.0
}

/// The pixels of `rect` as (x, y, colour), on the display the shot is of.
fn pixels(
    shot: &Screenshot,
    rect: (f64, f64, f64, f64),
) -> impl Iterator<Item = (u32, u32, [u8; 4])> + '_ {
    let (width, _) = display();
    let scale = f64::from(shot.width) / f64::from(width);
    let x0 = (rect.0 * scale).round().max(0.0) as u32;
    let y0 = (rect.1 * scale).round().max(0.0) as u32;
    let x1 = (((rect.0 + rect.2) * scale).round() as u32).min(shot.width);
    let y1 = (((rect.1 + rect.3) * scale).round() as u32).min(shot.height);
    (y0..y1)
        .flat_map(move |y| (x0..x1).filter_map(move |x| shot.pixel(x, y).map(|rgba| (x, y, rgba))))
}

/// How strongly what is drawn in `rect` stands out from what holds it: the spread of the pixels'
/// brightness. Words drawn on a ground read as ink over it, and a panel that was laid out with no
/// room for its words paints nothing there.
fn contrast(shot: &Screenshot, rect: (f64, f64, f64, f64)) -> u32 {
    let luma = |rgba: [u8; 4]| {
        (0.2126 * f64::from(rgba[0]) + 0.7152 * f64::from(rgba[1]) + 0.0722 * f64::from(rgba[2]))
            .round() as u32
    };
    let mut low = u32::MAX;
    let mut high = 0;
    for (_, _, rgba) in pixels(shot, rect) {
        let luma = luma(rgba);
        low = low.min(luma);
        high = high.max(luma);
    }
    assert!(low <= high, "pixels inside {rect:?}");
    high - low
}

/// The panel the question stands in, as the pixels show it: the bounds of what the question
/// brought to the top of the display, its frame and shadow with it, and how much it drew. The
/// search stops under the tallest a banner may stand, so a control that changes elsewhere on the
/// display (the bell's badge above the bar, the launcher at its foot) is not taken for the panel.
fn panel(before: &Screenshot, after: &Screenshot) -> ((f64, f64, f64, f64), usize) {
    /// The tallest a question banner stands: two questions at a banner's width and its shadow.
    const BANNER_ROOM: f64 = 520.0;
    let (width, _) = display();
    let scale = f64::from(after.width) / f64::from(width);
    let top = (f64::from(BAR) * scale).round() as u32;
    let bottom = top
        .saturating_add((BANNER_ROOM * scale).round() as u32)
        .min(after.height);
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    let mut count = 0;
    for y in top..bottom {
        for x in 0..after.width {
            if before.pixel(x, y) != after.pixel(x, y) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
                count += 1;
            }
        }
    }
    assert!(
        count > 0,
        "the question draws nothing in the corner of the display"
    );
    (
        (
            f64::from(x0) / scale,
            f64::from(y0) / scale,
            f64::from(x1 + 1 - x0) / scale,
            f64::from(y1 + 1 - y0) / scale,
        ),
        count,
    )
}

/// What a person gets of the question now: its words, its detail and its yes, all inside one
/// panel that stands at a banner's width against the edge of the display, with the words painted.
fn the_question_stands_as_one_panel(
    session: &mut Session,
    look: &str,
    before: &Screenshot,
) -> (f64, f64, f64, f64) {
    let (width, height) = display();
    let title = session
        .shell_text_bounds(ASKED)
        .unwrap_or_else(|| panic!("the question's words are laid out ({look})"));
    assert!(
        title.2 > 80.0,
        "the question's words have the room to be read ({look}): {title:?}"
    );
    let detail = session
        .shell_text_bounds(DETAIL)
        .unwrap_or_else(|| panic!("the question's detail is laid out ({look})"));
    assert!(
        detail.2 > 80.0,
        "the question's detail has the room to be read ({look}): {detail:?}"
    );
    let yes = crate::common::on_screen_at(session, YES, width, height)
        .unwrap_or_else(|| panic!("the question's {YES:?} stands on screen ({look})"));
    assert!(
        yes.2 > 20.0 && yes.3 > 20.0,
        "the question's {YES:?} has a shape to press ({look}): {yes:?}"
    );

    let after = crate::common::shot(session, &format!("ask-{look}"));
    let (panel, drawn) = panel(before, &after);
    assert!(
        panel.2 > 300.0 && panel.3 > 100.0,
        "the question stands as a banner's card, not a strip of its own padding ({look}): \
         {panel:?}, {drawn} pixels"
    );
    assert!(
        panel.0 + panel.2 <= f64::from(width) && panel.0 >= 0.0,
        "the question stands inside the display ({look}): {panel:?}"
    );
    for (what, rect) in [("question", title), ("detail", detail), ("yes", yes)] {
        assert!(
            inside(panel, rect),
            "the {what} stands inside the question's panel ({look}): {rect:?} in {panel:?}"
        );
    }
    assert!(
        contrast(&after, title) > 48,
        "the question's words are painted inside its panel ({look}): {title:?}"
    );
    assert!(
        contrast(&after, yes) > 48,
        "the question's {YES:?} is painted inside its panel ({look}): {yes:?}"
    );
    panel
}

#[test]
fn a_programs_question_stands_as_a_panel_with_its_words_and_its_yes() {
    let _home = tilo_test_env::TestHome::new().expect("a home of the test's own");
    let _settled = tilo_ui_base::motion::testing::settled();
    let (width, height) = display();
    let (mut session, asks, raised) = session();
    // The shell is up, with the start cards a person sees on an empty shell.
    crate::common::wait_for(&mut session, "the shell", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        crate::common::on_screen_at(session, "Open an app", width, height).map(|_| ())
    });
    // The workspace the shell shows: where an app's question is asked, as its launch asks it.
    let workspace = session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
        .expect("a workspace is in front");

    // Nothing of the shell's own teaching stands over the question in these captures: the
    // person's switch for the control hints is off, as it is for anyone who turned it off.
    session
        .invoke(
            "settings/control-hints",
            "show-control-hints",
            &Map::from_iter([("enabled".to_owned(), json!(false))]),
        )
        .expect("the control hints are turned off");
    // Nothing under the pointer tints a capture: it rests on the bar's clock.
    crate::common::point_to(&mut session, (f64::from(width) / 2.0, 20.0));

    // In the light look, the app asks before it reaches the internet: the session keeps the call
    // as the person's asked record, and the shell draws it where a person is looking.
    choose(&mut session, "paper-light", "light");
    let before = crate::common::shot(&mut session, "ask-before-light");
    let handle = "app.network:light:so.tilo.tube";
    let mut first = asks.in_workspace(&workspace).ask(network_question(handle));
    until_raised(&mut session, &raised, handle);
    until_control(&mut session, YES);
    the_question_stands_as_one_panel(&mut session, "light", &before);

    // The person's yes answers the call the program waits on, and the question goes.
    crate::common::press_at(&mut session, YES, width, height);
    until_gone(&mut session, YES);
    let answered = first
        .until(Some(tilo_clock::now() + Duration::from_secs(30)))
        .expect("the program is answered");
    assert!(
        answered.is_some(),
        "the person's yes answers the program's question"
    );

    // The pointer stands where the yes was pressed; take it to the bar, so the next look's card is
    // captured at rest rather than with its Allow under the pointer (whose tint is the light
    // accent's, whatever the look).
    crate::common::point_to(&mut session, (f64::from(width) / 2.0, 20.0));

    // The same in the dark look: the card is as legible there, and its way out declines.
    choose(&mut session, "tilo-dark", "dark");
    let before = crate::common::shot(&mut session, "ask-before-dark");
    let handle = "app.network:dark:so.tilo.tube";
    let mut second = asks.in_workspace(&workspace).ask(network_question(handle));
    until_raised(&mut session, &raised, handle);
    until_control(&mut session, YES);
    the_question_stands_as_one_panel(&mut session, "dark", &before);
    crate::common::press_at(&mut session, NO, width, height);
    until_gone(&mut session, NO);
    let declined = second
        .until(Some(tilo_clock::now() + Duration::from_secs(30)))
        .expect("the program is told");
    assert!(
        declined.is_none(),
        "the person's no answers the program's question with no"
    );
}

/// An app the launcher starts asks whether it may reach the internet: the corner banner's yes is
/// pressed by name, and the answer reaches the program through the asked record's own action, so
/// the call the launch waits on runs.
#[test]
fn an_app_networks_question_is_allowed_through_the_banner_and_the_action_goes_through() {
    let (width, height) = display();
    let (mut session, asks, raised) = session();
    crate::common::wait_for(&mut session, "the shell", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        crate::common::on_screen_at(session, "Open an app", width, height).map(|_| ())
    });
    let workspace = session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
        .expect("a workspace is in front");
    let handle = "app.network:allow:so.tilo.tube";
    let mut program = asks.in_workspace(&workspace).ask(network_question(handle));
    until_raised(&mut session, &raised, handle);
    until_control(&mut session, YES);
    crate::common::press_at(&mut session, YES, width, height);
    until_gone(&mut session, YES);
    let answered = program
        .until(Some(tilo_clock::now() + Duration::from_secs(30)))
        .expect("the program is answered");
    assert!(
        answered.is_some(),
        "the banner's yes answers the program's question through the asked action"
    );
}

/// The bell moves a pending choice between the corner and the centre.
/// A second request can arrive and leave without losing the original.
#[test]
fn the_notification_centre_offers_each_waiting_answer_once() {
    const BELL: &str = "Notifications, 1 question waiting";
    let _settled = tilo_ui_base::motion::testing::settled();
    let (width, height) = display();
    let (mut session, asks, raised) = session();
    until_control(&mut session, "Open an app");
    let asks = asks.in_workspace(workspace_in_front(&session));
    let handle = "app.network:centre:so.tilo.tube";
    let mut original = asks.ask(network_question(handle));
    until_raised(&mut session, &raised, handle);
    until_control(&mut session, BELL);
    let yes = identity_of(&mut session, YES);
    let no = identity_of(&mut session, NO);
    assert_ne!(yes, no);
    let at_rest = session.shell_control(YES).unwrap().1;

    for (open, shot) in [
        (true, "ask-centre-open"),
        (false, "ask-centre-closed"),
        (true, "ask-centre-reopened"),
    ] {
        crate::common::press_at(&mut session, BELL, width, height);
        crate::common::until(
            &mut session,
            "the question to move with the bell",
            |session| {
                session.settle_services();
                session.step(REFRESH).unwrap();
                // The centre has its own header above the question. Wait for
                // its layout, not just the command that opens the surface.
                (crate::common::shell_here(session) == "centre") == open
                    && session
                        .shell_controls(YES)
                        .iter()
                        .any(|&(_, y, _, _)| ((y - at_rest).abs() > 1.0) == open)
            },
        );
        crate::common::shot(&mut session, shot);
        for (label, action) in [(YES, &yes), (NO, &no)] {
            let buttons = session.shell_controls(label);
            assert_eq!(
                buttons.len(),
                1,
                "{shot} has duplicate {label} controls at {buttons:?}"
            );
            assert_eq!(&identity_of(&mut session, label), action);
        }
        assert!(raised.question(handle).is_some());
    }

    let another = "app.network:centre:so.tilo.tube:2";
    let pending = asks.ask(network_question(another));
    until_raised(&mut session, &raised, another);
    until_control(&mut session, "Notifications, 2 questions waiting");
    assert_eq!(session.shell_controls(YES).len(), 2);
    assert_eq!(session.shell_controls(NO).len(), 2);
    drop(pending);
    until_control(&mut session, BELL);
    assert_eq!(identity_of(&mut session, YES), yes);
    crate::common::press_at(&mut session, YES, width, height);
    until_gone(&mut session, YES);
    assert!(
        original
            .until(Some(tilo_clock::now() + Duration::from_secs(30)))
            .expect("the original program receives the answer")
            .is_some()
    );
    assert!(raised.pending().is_empty());
}

/// A single pixel scroll can pull the list past its beginning. Its release must
/// return the waiting answer to the same spot without dismissing the centre.
#[test]
fn scrolling_past_the_top_returns_the_pending_question_to_reach() {
    use tilo_notifications_service::centre::Notification;

    let (width, height) = display();
    let root = crate::common::private_home();
    let socket = root.path().join("test-control.sock");
    let (mut session, asks, raised) = session_with_control(&socket);
    until_control(&mut session, "Open an app");
    let handle = "app.network:scroll:so.tilo.tube";
    let mut program = asks
        .in_workspace(workspace_in_front(&session))
        .ask(network_question(handle));
    until_raised(&mut session, &raised, handle);
    for number in 1..=10 {
        session.notices().post_quiet(
            Notification::new(format!("Reminder {number}"), "Read the field notes")
                .with_app_name("Clocks"),
        );
    }
    crate::common::until(&mut session, "a full list", |session| {
        session.settle_services();
        session.step(REFRESH).unwrap();
        crate::common::helpers::notification_centre(session)
            .notices
            .len()
            == 10
    });
    crate::common::helpers::chord(&mut session, &[125, 30]);
    until_control(&mut session, "Clear all");
    until_control(&mut session, NO);
    let declined = identity_of(&mut session, NO);
    let (x, y, w, h) = session.shell_control(NO).unwrap();
    let answer = crate::common::control(
        &mut session,
        &socket,
        &json!({
            "op": "scroll", "x": x + w / 2.0, "y": y + h / 2.0,
            "unit": "pixel", "dy": 1175.0,
        }),
    );
    assert_eq!(answer, json!({"ok": {}}));
    crate::common::until(&mut session, "the list to spring back", |session| {
        session.step(REFRESH).unwrap();
        crate::common::on_screen_at(session, NO, width, height)
            .is_some_and(|(_, top, _, _)| (top - y).abs() < 1.0)
    });
    assert_eq!(identity_of(&mut session, NO), declined);
    assert!(raised.question(handle).is_some());
    crate::common::press_at(&mut session, "Clear all", width, height);
    until_control(&mut session, "Undo");
    assert_eq!(identity_of(&mut session, NO), declined);
    crate::common::press_at(&mut session, NO, width, height);
    until_gone(&mut session, NO);
    assert!(
        program
            .until(Some(tilo_clock::now() + Duration::from_secs(30)))
            .expect("the original program receives the decline")
            .is_none()
    );
}

/// A tilolang view's control says what it presses, and a test or an agent presses it by that:
/// the question's answers are listed by the action they run (`<record>#resolve`), each answer
/// carrying which one it is, so activating Allow's identity approves the call and activating
/// Don't allow's declines it. A second activation of an answer the card no longer offers comes
/// back refused.
#[test]
fn each_answers_control_is_pressed_by_what_it_does() {
    let (width, height) = display();
    let root = crate::common::private_home();
    let socket = root.path().join("test-control.sock");
    let (mut session, asks, raised) = session_with_control(&socket);
    crate::common::wait_for(&mut session, "the shell", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        crate::common::on_screen_at(session, "Open an app", width, height).map(|_| ())
    });
    let workspace = session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
        .expect("a workspace is in front");
    let handle = "app.network:identity:so.tilo.tube";
    let mut program = asks.in_workspace(&workspace).ask(network_question(handle));
    until_raised(&mut session, &raised, handle);
    until_control(&mut session, YES);
    until_control(&mut session, NO);

    // Each answer runs the asked record's own `resolve`, the action an agent names, and says
    // which answer it is: the card draws two of them, and they are two controls.
    let allow = identity_of(&mut session, YES);
    let decline = identity_of(&mut session, NO);
    assert_ne!(
        allow, decline,
        "the card's answers are controls of their own"
    );
    for identity in [&allow, &decline] {
        assert!(
            identity.ends_with("\u{1f}resolve"),
            "an answer names the action it runs: {identity:?}"
        );
    }
    assert!(
        !allow.starts_with("record:") && !allow.starts_with("tl:"),
        "the identity is the settled address form: {allow:?}"
    );

    // The session lists both among the controls that answer a record.
    let listed = crate::common::control(
        &mut session,
        &socket,
        &json!({"op": "list_targets", "doing": "resolve"}),
    );
    for identity in [&allow, &decline] {
        assert!(
            listed["targets"].as_array().is_some_and(|targets| targets
                .iter()
                .any(|target| target["identity"] == json!(identity))),
            "the answer {identity:?} is listed by what it does: {listed}"
        );
    }

    // Activating Allow by what it does approves the call, as a press does.
    assert_eq!(
        crate::common::control(
            &mut session,
            &socket,
            &json!({"op": "click_named", "identity": allow}),
        ),
        json!({"ok": {}}),
        "the Allow answer is activated by the action it runs"
    );
    until_gone(&mut session, YES);
    let approved = program
        .until(Some(tilo_clock::now() + Duration::from_secs(30)))
        .expect("the call is answered through the dispatch");
    assert!(
        approved.is_some(),
        "Allow approves the call the program waits on"
    );

    // The card no longer offers that answer: the session refuses a second activation rather than
    // answering the record again.
    let again = crate::common::control(
        &mut session,
        &socket,
        &json!({"op": "click_named", "identity": allow}),
    );
    assert!(
        again.get("error").is_some(),
        "an answer it no longer offers is refused: {again}"
    );

    // A second question: activating Don't allow by what it does declines the call.
    let second = "app.network:identity:so.tilo.tube:2";
    let mut refused = asks.in_workspace(&workspace).ask(network_question(second));
    until_raised(&mut session, &raised, second);
    until_control(&mut session, NO);
    let way_out = identity_of(&mut session, NO);
    assert_ne!(
        way_out, decline,
        "each question's way out names its own record"
    );
    assert_eq!(
        crate::common::control(
            &mut session,
            &socket,
            &json!({"op": "click_named", "identity": way_out}),
        ),
        json!({"ok": {}}),
        "the Don't allow answer is activated by the action it runs"
    );
    until_gone(&mut session, NO);
    let declined = refused
        .until(Some(tilo_clock::now() + Duration::from_secs(30)))
        .expect("the call is answered through the dispatch");
    assert!(
        declined.is_none(),
        "Don't allow declines the call the program waits on"
    );
}

/// Two questions stand at once, each with its own Allow: a caller pressing one of them by what it
/// does answers that question, never the other the same name also names. A tool answering the
/// asking card for adding a device pressed the person's own "Add a device" instead.
#[test]
fn an_answer_pressed_by_what_it_does_is_never_another_of_its_name() {
    let (width, height) = display();
    let root = crate::common::private_home();
    let socket = root.path().join("test-control.sock");
    let (mut session, asks, raised) = session_with_control(&socket);
    crate::common::wait_for(&mut session, "the shell", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        crate::common::on_screen_at(session, "Open an app", width, height).map(|_| ())
    });
    let workspace = session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
        .expect("a workspace is in front");
    let handles = [
        "app.network:identity:so.tilo.tube",
        "app.network:identity:so.tilo.tube:2",
    ];
    let mut programs: Vec<_> = handles
        .iter()
        .map(|handle| asks.in_workspace(&workspace).ask(network_question(handle)))
        .collect();
    for handle in handles {
        until_raised(&mut session, &raised, handle);
    }
    // Both questions' yeses, each a control of its own that goes by one name.
    let allows = |session: &mut Session| {
        session
            .controls()
            .into_iter()
            .filter(|control| control.name == YES)
            .filter_map(|control| control.identity)
            .filter(|identity| identity.ends_with("\u{1f}approve\u{1f}resolve"))
            .collect::<Vec<_>>()
    };
    // A phone shows one banner and a way to the rest in the notification centre.
    let more = "1 more question";
    let stacked = crate::common::wait_for(&mut session, "both pending questions", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        if crate::common::on_screen_at(session, more, width, height).is_some() {
            Some(true)
        } else {
            (allows(session).len() == 2).then_some(false)
        }
    });
    if stacked {
        assert_eq!(allows(&mut session).len(), 1);
        crate::common::press_at(&mut session, more, width, height);
    }
    let both = crate::common::wait_for(&mut session, "two questions' Allow", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        let both = allows(session);
        (both.len() == 2).then_some(both)
    });
    // The later of the two, where a press by its name alone lands on the first.
    let (other, pressed) = (both[0].clone(), both[1].clone());
    assert_eq!(
        crate::common::control(
            &mut session,
            &socket,
            &json!({"op": "click_named", "identity": pressed}),
        ),
        json!({"ok": {}}),
        "the later Allow is activated by the action it runs"
    );
    crate::common::wait_for(
        &mut session,
        "the pressed question to be answered",
        |session| {
            session.settle_services();
            session.step(REFRESH).expect("step");
            (!allows(session).contains(&pressed)).then_some(())
        },
    );
    assert_eq!(
        allows(&mut session),
        vec![other],
        "the question nobody answered still stands"
    );
    let answered: Vec<bool> = programs
        .iter_mut()
        .map(|program| {
            program
                .until(Some(tilo_clock::now() + Duration::from_millis(500)))
                .is_some_and(|answer| answer.is_some())
        })
        .collect();
    assert_eq!(
        answered.iter().filter(|answered| **answered).count(),
        1,
        "one press answers one question: {answered:?}"
    );
}

/// The app the network test installs: a package that declares a site it reaches.
const REACHING: &str = "so.tilo.reaching";

/// An app the person installed, which declares the internet it reaches, waits at its first start in
/// the workspace for them to answer what it may reach: its program asks first, and the window they
/// open meanwhile waits on that same question, which stands on screen for them with its yes. Their
/// yes starts what waited.
#[test]
fn a_window_opened_while_its_apps_network_question_waits_starts_on_the_answer() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (width, height) = display();
    let runs = tempfile::tempdir().expect("a directory for the app's starts");
    // What the launcher was asked to start, one line each: the session starts other apps through
    // it too, so the app's own start is the line naming it.
    let started = runs.path().join("starts");
    let (mut session, apps, _questions, _launcher) = reaching_session(&started);
    crate::common::wait_for(&mut session, "the shell", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        crate::common::on_screen_at(session, "Open an app", width, height).map(|_| ())
    });
    let workspace = workspace_in_front(&session);
    let at = apps.workspace_named(&workspace);
    let launch = reaching();
    apps.start(&launch, &at).expect("its program is asked for");
    apps.start_beside(&launch, &at, None, None)
        .expect("its window is asked for");

    until_control(&mut session, YES);
    assert!(
        !reaching_started(&started),
        "nothing of the app starts before the person answers"
    );
    crate::common::press_at(&mut session, YES, width, height);
    crate::common::wait_for(&mut session, "the app to start on the answer", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        if let Some(tilo_session::apps::LaunchState::CouldNotOpen { why }) =
            apps.launch_state(REACHING, &workspace)
        {
            panic!("the approved window could not start: {why}");
        }
        reaching_started(&started).then_some(())
    });
}

/// A session whose launches go through a stand-in launcher that records each ask in `starts`, with
/// [`REACHING`] installed: the app's own starts are the lines naming it. The questions its programs
/// ask are the test's to answer, on the shell as a person does.
#[track_caller]
fn reaching_session(
    starts: &Path,
) -> (
    Session,
    std::rc::Rc<tilo_session::apps::Apps>,
    AskReceiver,
    tilo_test_env::StandIn,
) {
    use std::rc::Rc;
    use tilo_session::apps::Apps;

    let (width, height) = display();
    let launcher = tilo_test_env::stand_in(
        starts.with_file_name("tilo-launcher"),
        &format!(
            "printf '%s\\n' \"$*\" >> '{starts}'\nhold\n",
            starts = starts.display(),
        ),
    )
    .expect("the launcher program");
    let apps = Rc::new(Apps::with_launcher(
        tilo_app_launch::SessionEnvironment::from_process(),
        None,
        Some(launcher.path().to_owned()),
    ));
    let (asks, questions) = tilo_service::asks::channel();
    let session = crate::common::on_its_daemon_with(
        &[OutputConfig::new("HEADLESS-1", width, height)],
        |device| {
            crate::common::helpers::install_signed_probe(
                &device.store(),
                REACHING,
                "Reaching",
                Some("reaching.example"),
            );
            Options {
                // The person's yes is the workspace's grant: the answer is written where the
                // workspace keeps it, which a session with no workspace view has nowhere to do.
                // The shell joins this device's daemon as a computer's shell does, with the
                // seeded apps' services and the socket the launcher hands it.
                collab: true,
                services: crate::common::seeded_apps_of(device),
                asks: Some((asks.clone(), questions.clone())),
                lists: installed_apps(),
                apps: Some(Rc::clone(&apps) as Rc<dyn tilo_session::AppActions>),
                launch: Some(Rc::clone(&apps)),
                app_socket: AppSocket::Launcher,
                launches: std::sync::Arc::new(Launches::default()),
                ..Options::default()
            }
        },
    );
    // Keep the launcher's FIFO open for as long as the test can start a window.
    (session, apps, questions, launcher)
}

/// The launch of [`REACHING`] a person or a program asks for.
fn reaching() -> tilo_app_launch::Launch {
    tilo_app_launch::Launch::Package {
        app: REACHING.to_owned(),
        open: None,
    }
}

/// Whether any of [`REACHING`] started: a line of the launcher's asks naming it.
fn reaching_started(starts: &Path) -> bool {
    std::fs::read_to_string(starts)
        .unwrap_or_default()
        .contains(REACHING)
}

/// The workspace the shell shows, where the app's question is asked.
#[track_caller]
fn workspace_in_front(session: &Session) -> String {
    session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
        .expect("a workspace is in front")
}

/// A session that came up without its shell having drawn a frame still asks the person before an
/// app it installed reaches the internet: the launch is held, the question stands on screen, and
/// the app starts on the person's yes alone. A device whose dispatch is still coming up is a wait
/// the question is put again through, never the person's no.
#[test]
fn an_app_launched_before_the_shell_is_up_starts_on_the_persons_answer_alone() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (width, height) = display();
    let runs = tempfile::tempdir().expect("a directory for the app's starts");
    let started = runs.path().join("starts");
    let (mut session, apps, _questions, _launcher) = reaching_session(&started);
    // No frame has run yet: the shell has drawn nothing, as when a program of the login asks for
    // its app at once.
    let at = apps.workspace_named(&workspace_in_front(&session));
    apps.start(&reaching(), &at)
        .expect("its program is asked for");
    until_control(&mut session, YES);
    assert!(
        !reaching_started(&started),
        "nothing of the app starts before the person answers"
    );
    crate::common::press_at(&mut session, YES, width, height);
    crate::common::wait_for(&mut session, "the app to start on the answer", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        reaching_started(&started).then_some(())
    });
}

/// The person declines what an app they installed may reach: its launch starts nothing, and the
/// person reads why. No window came to say it, so it is a notice naming the app, and the app never
/// ran.
#[test]
fn a_declined_network_question_refuses_the_launch_in_words() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (width, height) = display();
    let runs = tempfile::tempdir().expect("a directory for the app's starts");
    let started = runs.path().join("starts");
    let (mut session, apps, questions, _launcher) = reaching_session(&started);
    crate::common::wait_for(&mut session, "the shell", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        crate::common::on_screen_at(session, "Open an app", width, height).map(|_| ())
    });
    let at = apps.workspace_named(&workspace_in_front(&session));
    let handle = format!("app.network:{}:{REACHING}", at.id);
    apps.start(&reaching(), &at)
        .expect("its program is asked for");
    until_control(&mut session, YES);
    crate::common::press_at(&mut session, NO, width, height);
    until_gone(&mut session, NO);
    // The session heard the person's no: the question stops waiting for an answer.
    crate::common::wait_for(&mut session, "the question to be answered no", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        questions.question(&handle).is_none().then_some(())
    });
    crate::common::wait_for(&mut session, "the refused launch in words", |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        let centre: tilo_session::hosted::NotificationCentre =
            serde_json::from_value(session.read("session:notifications")?).ok()?;
        centre
            .notices
            .iter()
            .any(|notice| {
                notice.title.ends_with("did not open") && notice.body.contains("use the internet")
            })
            .then_some(())
    });
    assert!(
        !reaching_started(&started),
        "a launch the person declined starts nothing"
    );
}
