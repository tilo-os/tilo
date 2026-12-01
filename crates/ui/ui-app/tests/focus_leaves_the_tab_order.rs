//! The keyboard is never left on a control Tab no longer reaches: a control that holds it and
//! leaves the Tab order hands it on.

#![cfg(test)]

use tilo_ui_app::headless::Driver;
use tilo_ui_app::widget::Text;
use tilo_ui_app::widget::{DeclaredPanel, FloatingPanelProps};
use tilo_ui_base::component::Described as _;

/// The keyboard is on a panel's body while it scrolls; the window grows until the body has
/// nothing left to scroll, and the body leaves the Tab order. The keyboard goes on to the stop
/// after it, the panel's button, rather than staying on a control Tab no longer reaches.
#[test]
fn the_keyboard_moves_on_when_its_control_leaves_the_tab_order() {
    use tilo_ui_app::widget::Button;
    use tilo_ui_app::widget::arrange::{Layers, Stack};
    let lines = (0..12)
        .map(|line| {
            Box::new(Text::new(&format!("Line {line} of what the panel says")))
                as tilo_ui_base::widget::Element
        })
        .collect();
    let panel = DeclaredPanel::from_props(
        "note",
        FloatingPanelProps {
            width: Some(280.0),
            header: Some(Box::new(Text::new("Note"))),
            body: lines,
            footer: Some(Box::new(Button::new("done", "Done"))),
            ..FloatingPanelProps::default()
        },
    );
    let root = Layers::layers().push(Box::new(
        Stack::stack()
            .fill_width()
            .fill_height()
            .push(Box::new(panel)),
    ));
    let mut driver = Driver::new(tilo_ui_app::State::new(), Box::new(root), (320, 240));
    driver.relayout();
    driver.relayout();
    let said = |driver: &Driver| {
        driver
            .focused_access_node()
            .map(|node| (node.role, node.name.clone()))
    };
    let body = driver
        .tab(false)
        .expect("the body scrolls in a short window, and Tab reaches it first");
    assert_ne!(
        said(&driver).and_then(|(_, name)| name).as_deref(),
        Some("Done"),
        "the first stop is the body, before the panel's button"
    );
    driver.resize((320, 900)).expect("the window grows");
    for _ in 0..4 {
        driver.relayout();
    }
    assert!(
        !driver.focus_order().contains(&body),
        "with nothing left to scroll, the body is no stop for Tab"
    );
    assert_eq!(
        said(&driver).and_then(|(_, name)| name).as_deref(),
        Some("Done"),
        "the keyboard went on to the stop after the body"
    );
}

/// The same body holds a button among its lines: once it has nothing left to scroll and leaves
/// the Tab order, the keyboard goes to that button, the first stop it holds, before the panel's
/// own button after it.
#[test]
fn the_keyboard_goes_to_the_first_stop_its_control_holds() {
    use tilo_ui_app::widget::Button;
    use tilo_ui_app::widget::arrange::{Layers, Stack};
    let lines = (0..12)
        .map(|line| {
            if line == 6 {
                Box::new(Button::new("more", "Read more")) as tilo_ui_base::widget::Element
            } else {
                Box::new(Text::new(&format!("Line {line} of what the panel says")))
                    as tilo_ui_base::widget::Element
            }
        })
        .collect();
    let panel = DeclaredPanel::from_props(
        "note",
        FloatingPanelProps {
            width: Some(280.0),
            header: Some(Box::new(Text::new("Note"))),
            body: lines,
            footer: Some(Box::new(Button::new("done", "Done"))),
            ..FloatingPanelProps::default()
        },
    );
    let root = Layers::layers().push(Box::new(
        Stack::stack()
            .fill_width()
            .fill_height()
            .push(Box::new(panel)),
    ));
    let mut driver = Driver::new(tilo_ui_app::State::new(), Box::new(root), (320, 240));
    driver.relayout();
    driver.relayout();
    let said = |driver: &Driver| {
        driver
            .focused_access_node()
            .and_then(|node| node.name.clone())
    };
    let body = driver
        .tab(false)
        .expect("the body scrolls in a short window, and Tab reaches it first");
    assert!(
        !matches!(said(&driver).as_deref(), Some("Done" | "Read more")),
        "the first stop is the body itself, before the buttons"
    );
    driver.resize((320, 900)).expect("the window grows");
    for _ in 0..4 {
        driver.relayout();
    }
    assert!(
        !driver.focus_order().contains(&body),
        "with nothing left to scroll, the body is no stop for Tab"
    );
    assert_eq!(
        said(&driver).as_deref(),
        Some("Read more"),
        "the keyboard went to the first stop the body holds"
    );
}
