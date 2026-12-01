//! The words' menu a slide's text opens from the keyboard: every row it holds stands inside the
//! window, where a person presses it.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

mod support;

use support::{accessible, settle_motion};

const SLIDES: &str = "so.tilo.slides";

/// A wide window, where the rail, the slide and its properties stand side by side.
const WINDOW: (u32, u32) = (1280, 800);

/// The rows the words' menu holds for the selected words, from its first to its last.
const ROWS: [&str; 9] = [
    "Bold",
    "Italic",
    "Heading 1",
    "Heading 2",
    "Heading 3",
    "Body text",
    "Bulleted list",
    "Numbered list",
    "Cut",
];

/// Every named control the window publishes to assistive technology, with where it stands in
/// the window: the tree a screen reader and the session's shell read.
fn published(window: &tilolang_window::Window) -> Vec<(String, tilo_ui_base::accesskit::Rect)> {
    window
        .harness
        .a11y_nodes()
        .into_iter()
        .filter_map(|(_, node)| {
            let name = node.label()?.trim().to_owned();
            let bounds = node.bounds()?;
            Some((name, bounds))
        })
        .collect()
}

/// Press the control `name` where it stands, as a person does.
fn press(window: &mut tilolang_window::Window, name: &str) {
    let at = accessible(window)
        .into_iter()
        .find(|node| node.name.as_deref() == Some(name) && node.bounds.is_some())
        .and_then(|node| node.bounds)
        .unwrap_or_else(|| panic!("the window offers {name:?}"));
    window
        .harness
        .click_at(f64::midpoint(at.x0, at.x1), f64::midpoint(at.y0, at.y1));
    settle_motion(
        window,
        tilo_process_services::time::Duration::from_millis(400),
    );
}

/// The words' menu the keyboard opens on a slide's text lies wholly inside the window: the page
/// is laid out in its own coordinates and painted scaled into the window, so a row published in
/// the page's space stands past the window's foot although the person sees it.
#[test]
fn the_words_menu_a_slide_opens_from_the_keyboard_stands_inside_the_window() {
    let mut window = support::open_app(
        SLIDES,
        &support::packages_of("slides"),
        WINDOW,
        tilo_ui_base::Theme::light(),
    );
    press(&mut window, "Add slide");
    press(&mut window, "Text");
    window.harness.key("Shift+F10");
    settle_motion(
        &mut window,
        tilo_process_services::time::Duration::from_millis(400),
    );

    let controls = published(&window);
    for name in ROWS {
        let bounds = controls
            .iter()
            .find(|(label, _)| label == name)
            .map_or_else(
                || {
                    let shown: Vec<&str> =
                        controls.iter().map(|(label, _)| label.as_str()).collect();
                    panic!("the words' menu publishes {name:?}: {shown:?}")
                },
                |(_, bounds)| *bounds,
            );
        assert!(
            bounds.x0 >= 0.0
                && bounds.y0 >= 0.0
                && bounds.x1 <= f64::from(WINDOW.0)
                && bounds.y1 <= f64::from(WINDOW.1)
                && bounds.x1 > bounds.x0
                && bounds.y1 > bounds.y0,
            "{name} stands inside the window: {bounds:?}"
        );
    }
}

/// The control a person presses whose name starts with `prefix`: a menu button names its own
/// state ("Zoom: Fit", "Zoom: 100%").
fn press_prefix(window: &mut tilolang_window::Window, prefix: &str) {
    let at = accessible(window)
        .into_iter()
        .find(|node| {
            node.name
                .as_deref()
                .is_some_and(|name| name.starts_with(prefix))
                && node.bounds.is_some()
        })
        .and_then(|node| node.bounds)
        .unwrap_or_else(|| panic!("the window offers a control named {prefix}…"));
    window
        .harness
        .click_at(f64::midpoint(at.x0, at.x1), f64::midpoint(at.y0, at.y1));
    settle_motion(
        window,
        tilo_process_services::time::Duration::from_millis(400),
    );
}

/// A placed text control is published where it is drawn at two zoom levels: the page is laid out
/// in page coordinates and painted scaled, and the published bounds follow the scale, so a press
/// at their centre lands in the editor both times.
#[test]
fn a_placed_text_control_stands_where_it_is_drawn_at_two_zoom_levels() {
    let mut window = support::open_app(
        SLIDES,
        &support::packages_of("slides"),
        WINDOW,
        tilo_ui_base::Theme::light(),
    );
    press(&mut window, "Add slide");
    press(&mut window, "Text");
    let mut places = Vec::new();
    for step in ["Fit", "75%"] {
        press_prefix(&mut window, "Zoom:");
        press(&mut window, step);
        let controls = published(&window);
        let (label, bounds) = controls
            .iter()
            .find(|(label, _)| label == "Paragraph block 1")
            .cloned()
            .unwrap_or_else(|| {
                let shown: Vec<&str> = controls.iter().map(|(label, _)| label.as_str()).collect();
                panic!("the page publishes its text box: {shown:?}")
            });
        // The row a place's editor publishes is as wide as the box: where any of it is drawn, a
        // press reaches the place. A zoomed page may put part of the row past the window.
        let visible = (
            bounds.x0.max(0.0),
            bounds.y0.max(0.0),
            bounds.x1.min(f64::from(WINDOW.0)),
            bounds.y1.min(f64::from(WINDOW.1)),
        );
        assert!(
            visible.2 > visible.0 && visible.3 > visible.1,
            "at {step} the placed {label:?} is drawn where the window shows it: {bounds:?}"
        );
        // A press where it is published reaches the place: the text box is chosen there.
        window.harness.click_at(
            f64::midpoint(visible.0, visible.2),
            f64::midpoint(visible.1, visible.3),
        );
        settle_motion(
            &mut window,
            tilo_process_services::time::Duration::from_millis(400),
        );
        let update = window.harness.a11y_tree_update();
        let focused = update
            .nodes
            .into_iter()
            .find(|(id, _)| *id == update.focus)
            .map(|(_, node)| node.role());
        assert!(
            matches!(
                focused,
                Some(
                    tilo_ui_base::accesskit::Role::Group
                        | tilo_ui_base::accesskit::Role::MultilineTextInput
                        | tilo_ui_base::accesskit::Role::Document
                        | tilo_ui_base::accesskit::Role::Paragraph
                )
            ),
            "a press at the published {label:?} put the keyboard in the editor at {step}: {focused:?}"
        );
        places.push((bounds.x0, bounds.y0, bounds.x1, bounds.y1));
    }
    assert_ne!(
        places[0], places[1],
        "the placed control moves with the page's scale: {places:?}"
    );
}
