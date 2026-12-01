//! A window whose input is a finger rings no focus until a key is pressed: switching the window
//! to touch hides the ring, and a tap that places focus leaves it hidden. A hybrid device keeps
//! its pointer and the ring a key brought; turning it to touch hides that ring, and a key press
//! brings it back.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test fixture: a failure is the assertion"
)]

use tilo_ui_app::State;
use tilo_ui_app::app::driver::Driver;
use tilo_ui_app::widget::{Button, Column};
use tilo_ui_base::focus_visible;
use tilo_ui_base::interaction::InteractionEnvironment;
use tilo_ui_base::synthetic_input::named_key;
use tilo_ui_base::theme::Theme;
use winit::keyboard::NamedKey;

/// A window of two buttons that answer a press, the first of which a tap can reach.
fn window(environment: InteractionEnvironment) -> Driver {
    window_in(Theme::dark(), environment)
}

fn window_in(theme: Theme, environment: InteractionEnvironment) -> Driver {
    let mut driver = Driver::for_root(
        State::new(),
        Column::new()
            .push(Box::new(Button::new("one", "One").on_click(|| {})))
            .push(Box::new(Button::new("two", "Two").on_click(|| {}))),
        (400, 200),
        theme,
    );
    driver.set_interaction_environment(environment);
    driver
}

fn centre(driver: &Driver, id: &str) -> (f64, f64) {
    let rect = *driver
        .targets()
        .get(id)
        .unwrap_or_else(|| panic!("no control named {id:?}"));
    (rect.center().x, rect.center().y)
}

fn focused_name(driver: &Driver) -> String {
    driver
        .focused_access_node()
        .and_then(|node| node.name)
        .unwrap_or_else(|| panic!("nothing holds the keyboard"))
}

fn press_tab(driver: &mut Driver) {
    driver.send(&named_key(NamedKey::Tab));
}

#[test]
fn a_touch_window_rings_no_focus_until_a_key_press() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut driver = window(InteractionEnvironment::TOUCH);
    assert!(
        !focus_visible::shown(),
        "a finger's window rings nothing before anything is focused"
    );

    // The finger focuses the first button; its bounds take the tap, and no ring shows.
    let (x, y) = centre(&driver, "one");
    driver.tap_at(x, y);
    assert_eq!(focused_name(&driver), "One", "the tap places focus");
    assert!(!focus_visible::shown(), "a tap rings no focus");

    // The keyboard brings the ring back, wherever focus lands next.
    press_tab(&mut driver);
    assert!(focus_visible::shown(), "a key press shows the ring again");
    assert_eq!(focused_name(&driver), "Two", "the key moves focus on");
}

#[test]
fn a_hybrid_window_turned_to_touch_hides_the_ring_a_key_brought() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // A touchscreen beside a pointer and a keyboard. The keyboard moves focus, and its ring
    // shows.
    let mut driver = window(InteractionEnvironment::POINTER);
    press_tab(&mut driver);
    assert!(focus_visible::shown(), "a key press rings the focus");

    // The device turns to its touchscreen. No touch reaches the window yet (a finger's first
    // contact can be the one that turned it), and the ring goes with the switch itself.
    let touch_environment = InteractionEnvironment::POINTER.with_touch_modality();
    assert!(
        touch_environment.drags_files(),
        "the touchscreen changes the modality, not the devices the window has"
    );
    driver.set_interaction_environment(touch_environment);
    assert!(
        !focus_visible::shown(),
        "turning to touch hides the ring a key brought"
    );

    // The keyboard brings the ring back even while the window is the finger's: the key makes
    // the window the keyboard's, and the ring it brings stands.
    press_tab(&mut driver);
    assert!(focus_visible::shown(), "a key press rings it again");
}

/// How many pixels of the band `reach` device pixels either side of the control `id`'s edge differ
/// between two frames of the window: where its focus ring is drawn.
fn ring_pixels(driver: &Driver, id: &str, before: &[u8], after: &[u8], reach: i64) -> usize {
    let rect = driver.targets()[id];
    let scale = driver.input_scale();
    let (width, height) = driver.device_size();
    let (x0, y0, x1, y1) = (
        (rect.x0 * scale).round() as i64,
        (rect.y0 * scale).round() as i64,
        (rect.x1 * scale).round() as i64,
        (rect.y1 * scale).round() as i64,
    );
    let mut differ = 0;
    for y in (y0 - reach).max(0)..(y1 + reach).min(i64::from(height)) {
        for x in (x0 - reach).max(0)..(x1 + reach).min(i64::from(width)) {
            let inside = x >= x0 + reach && x < x1 - reach && y >= y0 + reach && y < y1 - reach;
            if inside {
                continue;
            }
            let at = usize::try_from((y * i64::from(width) + x) * 4).unwrap();
            if before[at..at + 4] != after[at..at + 4] {
                differ += 1;
            }
        }
    }
    differ
}

/// What a person on a touch window sees, in both themes: the button a tap focused has no ring
/// around it, and the button a key moves focus to has one. Each frame is also written as a PNG
/// beside the test's build, for a person to look at.
#[test]
fn a_tap_shows_no_ring_and_a_key_shows_one() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let shots = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("touch-focus-ring");
    for (name, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        let mut driver = window_in(theme, InteractionEnvironment::TOUCH);
        let untouched = driver.render_rgba();
        driver.render_png(&shots.join(format!("{name}-0-untouched.png")));

        let (x, y) = centre(&driver, "one");
        driver.tap_at(x, y);
        assert_eq!(focused_name(&driver), "One");
        let tapped = driver.render_rgba();
        driver.render_png(&shots.join(format!("{name}-1-tapped.png")));
        assert_eq!(
            ring_pixels(&driver, "one", &untouched, &tapped, 4),
            0,
            "{name}: no ring stands around the button a tap focused"
        );

        press_tab(&mut driver);
        assert_eq!(focused_name(&driver), "Two");
        let keyed = driver.render_rgba();
        driver.render_png(&shots.join(format!("{name}-2-key.png")));
        assert!(
            ring_pixels(&driver, "two", &untouched, &keyed, 4) > 0,
            "{name}: a ring stands around the button a key focused"
        );
    }
}

/// The built-in screen reader draws no cursor of its own, so the focus ring is where a person who
/// reads the screen too follows it: with the reader on, a touch window and a press that places
/// focus both keep the ring, and turning the reader off hides it again until a key brings it back.
#[test]
fn a_screen_reader_rings_the_focus_whatever_moved_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut driver = window(InteractionEnvironment::TOUCH);
    driver.app_mut().set_screen_reader_enabled(true);
    assert!(
        focus_visible::shown(),
        "with the reader on, a finger's window rings its focus"
    );
    let (x, y) = centre(&driver, "one");
    driver.click_at(x, y);
    assert_eq!(focused_name(&driver), "One", "the press places focus");
    assert!(
        focus_visible::shown(),
        "with the reader on, the focus a press placed rings"
    );

    driver.app_mut().set_screen_reader_enabled(false);
    assert!(
        !focus_visible::shown(),
        "with the reader off, the press's focus rings nothing again"
    );
}
