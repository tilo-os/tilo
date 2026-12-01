//! The readout that answers a media or mode key: what it says, where it stands, and what it leaves
//! alone.
//! Key presses go through the seat the way a person's do, and what the readout says is read from
//! the session's accessible labels — the same words a screen reader gets.

use super::*;

/// Step the session until its readout says `words` , and what it says there.
/// The readout is up for a moment of its own, and a machine running a whole suite at once can spend
/// that moment on the turn that raised it: the turns that wait for it and the read of what it says
/// happen at one reading of the clock, so the readout the key raised is the one read.
#[track_caller]
pub(super) fn readout_saying(session: &mut Session, words: &str) -> String {
    tilo_process_services::time::testing::with_monotonic_time(
        tilo_process_services::time::now(),
        || {
            pump(session, &mut [], |session, _| {
                session
                    .accessible_labels()
                    .iter()
                    .any(|label| label.contains(words))
            });
        },
    );
    session
        .accessible_labels()
        .iter()
        .find(|label| label.contains(words))
        .cloned()
        .unwrap_or_default()
}

/// Keep every display the session shows as `<name>-<display>.png` where `TL_SHELL_SHOTS` names,
/// once what came in is at rest.
fn keep_displays(session: &mut Session, name: &str) {
    let Some(dir) = std::env::var_os("TL_SHELL_SHOTS") else {
        return;
    };
    let from = Instant::now();
    while from.elapsed() < Duration::from_millis(400) {
        session.step(Duration::from_millis(16)).expect("step");
    }
    std::fs::create_dir_all(&dir).expect("the shots' directory");
    for output in session.compositor().outputs() {
        let shot = session
            .compositor()
            .screenshot(&output.name)
            .expect("screenshot");
        let path = std::path::Path::new(&dir).join(format!("{name}-{}.png", output.name));
        image::save_buffer(
            path,
            &shot.rgba,
            shot.width,
            shot.height,
            image::ColorType::Rgba8,
        )
        .expect("the shot is written");
    }
}

tilo_test_env::scenario! {
    fn a_key_is_answered_by_the_readout;

    phase a_volume_key_names_the_output_it_changed;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let asked = Rc::new(RefCell::new(Vec::new()));
        let headphones = Audio::speakers(Rc::clone(&asked));
        {
            let mut sound = headphones.sound.borrow_mut();
            sound.volume = Some(0.65);
            sound.muted = false;
            sound.outputs = vec![tilo_audio_service::sound::Device {
                node: 40,
                name: "bluez_output.AC_80_0A_0B_0C_0D.1".to_owned(),
                label: "Studio headphones".to_owned(),
                chosen: true,
                ..tilo_audio_service::sound::Device::default()
            }];
        }
        let mut session = crate::common::headless(Options {
            services: vec![Box::new(headphones)],
            collab: false,
            ..Options::default()
        });
        tap(&mut session, keys::VOLUME_UP);
        assert_eq!(
            readout_saying(&mut session, "Studio headphones"),
            "Studio headphones, 65%",
            "the readout says which output it changed, and its level"
        );
    }

    phase a_brightness_key_on_a_machine_that_dims_nothing_says_so;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = crate::common::headless(Options {
            collab: false,
            ..Options::default()
        });
        tap(&mut session, keys::BRIGHTNESS_DOWN);
        pump(&mut session, &mut [], |session, _| {
            session
                .accessible_labels()
                .iter()
                .any(|label| label == "No adjustable display")
        });
        let said = session.accessible_labels().join("\n");
        assert!(
            !said.contains("0%"),
            "a machine with nothing to dim reports no level, never zero percent: {said}"
        );
    }
}

#[test]
fn a_brightness_key_answers_on_the_display_it_changed() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let dials = Dials::with(&[("eDP-1", 0.5), ("HEADLESS-2", 0.5)]);
    let mut session = crate::common::headless_on(
        &[
            OutputConfig::new("eDP-1", WIDTH, HEIGHT),
            OutputConfig::new("HEADLESS-2", WIDTH, HEIGHT),
        ],
        Options {
            backlights: Some(Box::new(dials.clone())),
            collab: false,
            ..Options::default()
        },
    );
    pump(&mut session, &mut [], |_, _| true);
    let first = session
        .compositor()
        .screenshot("eDP-1")
        .expect("screenshot")
        .rgba;
    let second = session
        .compositor()
        .screenshot("HEADLESS-2")
        .expect("screenshot")
        .rgba;
    tap(&mut session, keys::BRIGHTNESS_DOWN);
    let said = readout_saying(&mut session, "Built-in display");
    assert_eq!(
        said, "Built-in display, 40%",
        "the readout names the display it dimmed"
    );
    assert_eq!(
        dials.asked("eDP-1"),
        [40.0],
        "the display the person works on is the one dimmed"
    );
    pump(&mut session, &mut [], |_, _| true);
    assert_ne!(
        session
            .compositor()
            .screenshot("eDP-1")
            .expect("screenshot")
            .rgba,
        first,
        "the display whose brightness changed answers for itself"
    );
    assert_eq!(
        session
            .compositor()
            .screenshot("HEADLESS-2")
            .expect("screenshot")
            .rgba,
        second,
        "the other display is left alone, with no readout of its own"
    );
}

/// A brightness key on a laptop whose screen cannot be dimmed but whose external monitor can: the
/// monitor dims, and the readout shows on it and on the display the person works on.
#[test]
fn a_brightness_key_answers_on_the_monitor_it_dimmed_and_where_the_person_works() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let dials = Dials::with(&[("HEADLESS-2", 0.5)]);
    let mut session = crate::common::headless_on(
        &[
            OutputConfig::new("eDP-1", WIDTH, HEIGHT),
            OutputConfig::new("HEADLESS-2", WIDTH, HEIGHT),
        ],
        Options {
            backlights: Some(Box::new(dials.clone())),
            collab: false,
            ..Options::default()
        },
    );
    pump(&mut session, &mut [], |_, _| true);
    let shot = |session: &mut Session, output: &str| {
        session
            .compositor()
            .screenshot(output)
            .expect("screenshot")
            .rgba
    };
    let (first, second) = (
        shot(&mut session, "eDP-1"),
        shot(&mut session, "HEADLESS-2"),
    );
    tap(&mut session, keys::BRIGHTNESS_DOWN);
    readout_saying(&mut session, "40%");
    assert_eq!(
        dials.asked("HEADLESS-2"),
        [40.0],
        "the monitor that dims is dimmed"
    );
    let osd = session
        .read("session:osd")
        .expect("the readout is published");
    assert_eq!(
        osd["displays"],
        serde_json::json!(["HEADLESS-2", "eDP-1"]),
        "the monitor it dimmed, then the display the person works on: {osd}"
    );
    pump(&mut session, &mut [], |_, _| true);
    assert_ne!(
        shot(&mut session, "HEADLESS-2"),
        second,
        "the monitor shows its readout"
    );
    assert_ne!(
        shot(&mut session, "eDP-1"),
        first,
        "and so does the working display"
    );
    keep_displays(&mut session, "osd-external-monitor");
}

/// Shift on a brightness key moves every display that can be dimmed, and the readout shows on
/// each of them.
#[test]
fn shift_on_a_brightness_key_answers_on_every_display_it_moved() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let dials = Dials::with(&[("eDP-1", 0.5), ("HEADLESS-2", 0.5)]);
    let mut session = crate::common::headless_on(
        &[
            OutputConfig::new("eDP-1", WIDTH, HEIGHT),
            OutputConfig::new("HEADLESS-2", WIDTH, HEIGHT),
        ],
        Options {
            backlights: Some(Box::new(dials.clone())),
            collab: false,
            ..Options::default()
        },
    );
    pump(&mut session, &mut [], |_, _| true);
    let shot = |session: &mut Session, output: &str| {
        session
            .compositor()
            .screenshot(output)
            .expect("screenshot")
            .rgba
    };
    let (first, second) = (
        shot(&mut session, "eDP-1"),
        shot(&mut session, "HEADLESS-2"),
    );
    key(&mut session, keys::LEFT_SHIFT, true);
    tap(&mut session, keys::BRIGHTNESS_DOWN);
    key(&mut session, keys::LEFT_SHIFT, false);
    readout_saying(&mut session, "40%");
    assert_eq!(dials.asked("eDP-1"), [40.0], "the built-in display moves");
    assert_eq!(dials.asked("HEADLESS-2"), [40.0], "and so does the monitor");
    let osd = session
        .read("session:osd")
        .expect("the readout is published");
    assert_eq!(
        osd["displays"],
        serde_json::json!(["eDP-1", "HEADLESS-2"]),
        "every display it moved: {osd}"
    );
    pump(&mut session, &mut [], |_, _| true);
    assert_ne!(
        shot(&mut session, "eDP-1"),
        first,
        "the built-in display shows it"
    );
    assert_ne!(
        shot(&mut session, "HEADLESS-2"),
        second,
        "and so does the monitor"
    );
    keep_displays(&mut session, "osd-shift-every-display");
}

/// Typing along the foot of the screen moves the readout to the top, the same inset below it as it
/// stands above the foot, so it covers no line the person types; a caret high on the screen leaves
/// it where a glance finds it.
#[test]
fn the_readout_stands_clear_of_a_caret_on_the_bottom_line() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let speakers = Audio::speakers(Rc::new(RefCell::new(Vec::new())));
    {
        let mut sound = speakers.sound.borrow_mut();
        sound.volume = Some(0.5);
        sound.muted = false;
        sound.outputs = vec![tilo_audio_service::sound::Device {
            node: 40,
            name: "alsa_output.speakers".to_owned(),
            label: "Speakers".to_owned(),
            chosen: true,
            ..tilo_audio_service::sound::Device::default()
        }];
    }
    let mut session = crate::common::headless(Options {
        services: vec![Box::new(speakers)],
        collab: false,
        ..Options::default()
    });
    let mut client = mapped(&mut session, "org.example.Notes");
    // A window as tall as the screen below its top: the page the person types on reaches the foot.
    let (_, (_, top, _, _)) = window(session.compositor(), "org.example.Notes").expect("window");
    client.show(WIDTH, HEIGHT - top, [200, 40, 40, 255]);
    pump(&mut session, &mut [&mut client], |session, _| {
        window(session.compositor(), "org.example.Notes")
            .is_some_and(|(_, (_, y, _, h))| y + h >= HEIGHT - 40)
    });
    let (_, (wx, wy, ww, wh)) = window(session.compositor(), "org.example.Notes").expect("window");
    // The caret on the pill's line: the middle of the screen, just above the inset the pill stands
    // at. The field is enabled once the window has the keyboard, as a toolkit enables it on the
    // focus it is given.
    let (line_x, line_y) = (WIDTH / 2 - wx, HEIGHT - 64 - 30 - wy);
    assert!(
        line_y + 18 < wh && line_x + 2 < ww,
        "the window reaches the pill's line: {wx},{wy} {ww}x{wh}"
    );
    let deadline = tilo_test_env::hang_deadline();
    while session.compositor().text_caret().is_none() {
        if !session.compositor().text_entry().wants_typing {
            client.type_into_a_field();
        }
        client.caret_at(line_x, line_y, 2, 18);
        client.exchange();
        session
            .step(Duration::from_millis(16))
            .expect("a turn of the session");
        client.exchange();
        assert!(
            std::time::Instant::now() < deadline,
            "the compositor is told where the caret stands"
        );
    }
    // Each press and what it is checked by are read at one reading of the clock: the pill holds
    // for a moment of it, which a loaded machine can spend before the frames are read.
    let start = tilo_process_services::time::now();
    tilo_process_services::time::testing::with_monotonic_time(start, || {
        tap(&mut session, keys::VOLUME_UP);
        pump(&mut session, &mut [&mut client], |session, _| {
            session
                .read("session:osd")
                .is_some_and(|osd| osd["placement"] == serde_json::json!("top"))
        });
        let said = readout_saying(&mut session, "Speakers, ");
        let (_, y, _, h) = session
            .shell_text_bounds(&said)
            .expect("the pill is laid out");
        assert!(
            (y - 64.0).abs() <= 1.0,
            "the pill stands the inset below the top ({y}, {h} tall), clear of the caret"
        );
        keep_displays(&mut session, "osd-caret-bottom-line");
    });
    // The caret moves up the page: the pill goes back to the foot.
    client.caret_at(line_x, 40, 2, 18);
    tilo_process_services::time::testing::with_monotonic_time(
        start + std::time::Duration::from_secs(5),
        || {
            tap(&mut session, keys::VOLUME_UP);
            pump(&mut session, &mut [&mut client], |session, _| {
                session
                    .read("session:osd")
                    .is_some_and(|osd| osd["placement"] == serde_json::json!("bottom"))
            });
            let said = readout_saying(&mut session, "Speakers, ");
            let (_, y, _, h) = session
                .shell_text_bounds(&said)
                .expect("the pill is laid out");
            assert!(
                (f64::from(HEIGHT) - (y + h) - 64.0).abs() <= 1.0,
                "the pill stands the inset above the foot ({y}, {h} tall)"
            );
            keep_displays(&mut session, "osd-caret-moved-up");
        },
    );
}

#[test]
fn a_mode_change_is_confirmed_in_words() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    invoke(&mut session, tilo_session::NIGHT_LIGHT_RESOURCE, "toggle");
    assert_eq!(
        readout_saying(&mut session, "Night light"),
        "Night light on",
        "warmth on is confirmed, not a level"
    );
    invoke(&mut session, tilo_session::MAGNIFIER_RESOURCE, "toggle");
    assert_eq!(
        readout_saying(&mut session, "Magnifier"),
        "Magnifier on",
        "the magnifier says it is on"
    );
    invoke_with(
        &mut session,
        "session:notifications",
        "set-quiet",
        &serde_json::json!({"on": true}),
    );
    assert_eq!(
        readout_saying(&mut session, "disturb"),
        "Do not disturb on",
        "whoever flipped the switch, the readout says so"
    );
    invoke_with(
        &mut session,
        "session:input",
        "toggle-touchpad",
        &serde_json::json!({"on": false}),
    );
    assert_eq!(
        readout_saying(&mut session, "Touchpad"),
        "Touchpad off",
        "the touchpad says what it now does"
    );
}
