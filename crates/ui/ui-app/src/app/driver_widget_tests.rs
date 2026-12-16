//! What a widget's tests read of the app through the driver: the page its frame composes, the
//! controls and accessibility names it exposes, the frames its layout skipped, the work a retained
//! frame still owes and input handed to the root under a modifier state of its own.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test fixture: a failure is the assertion"
)]

use std::cell::Cell;
use std::rc::Rc;

use winit::event::{ElementState, Modifiers};
use winit::keyboard::{Key, ModifiersState};

use crate::app::driver::Driver;
use crate::headless::ControlInput;
use crate::state::State;
use crate::{widget::Button, widget::Column, widget::Labelled, widget::Text, widget::TextInput};
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{platform::Platform, platform::PlatformConventions};
use tilo_ui_nav::NavShell;

/// A shell with a sidebar and content, as an app shows one.
fn shell() -> NavShell {
    NavShell::new()
        .sidebar(Box::new(Text::new("Mailboxes")))
        .overview(Box::new(Text::new("Overview")))
        .content(Box::new(Text::new("Design review")))
        .sidebar_header("Mailboxes", Vec::new())
        .overview_header("Inbox", Vec::new())
        .content_header("Design review", Vec::new())
}

#[test]
fn the_page_composes_the_app_the_frame_laid_out() {
    let driver = Driver::for_root(
        State::new(),
        Text::new("Hello"),
        (400, 300),
        tilo_ui_base::Theme::dark(),
    );
    let composition = driver.composition();
    assert_eq!(composition.viewport, [400, 300]);
    assert_eq!(composition.root.widget, "Text");
    let [x, y, width, height] = composition.root.rect;
    assert_eq!(
        (x, y),
        (0.0, 0.0),
        "the root stands at the surface's origin"
    );
    assert!(
        width > 0.0 && height > 0.0,
        "the root's text covers an area: {width} by {height}"
    );
}

#[test]
fn an_exported_node_is_named_by_the_label_that_names_its_control() {
    let field = Column::new()
        .with_no_padding()
        .with_intrinsic_height()
        .push(Box::new(Text::new("Display name").naming_its_control()))
        .push(Box::new(Labelled::new(
            "Display name",
            Box::new(TextInput::local().with_id("display-name")),
        )));
    let driver = Driver::new(State::new(), Box::new(field), (400, 200));
    let named = driver.a11y_nodes_named("Display name");
    assert_eq!(named.len(), 1, "the label names the field once: {named:?}");
    let node = driver.a11y_node(named[0]).expect("the exported node");
    assert_eq!(node.role(), tilo_ui_base::accesskit::Role::TextInput);
}

#[test]
fn a_control_operates_as_a_person_would() {
    let pressed = Rc::new(Cell::new(0));
    let button = Button::new("save", "Save").on_click({
        let pressed = Rc::clone(&pressed);
        move || pressed.set(pressed.get() + 1)
    });
    let mut driver = Driver::for_root(State::new(), button, (200, 80), tilo_ui_base::Theme::dark());
    let control = driver
        .controls()
        .into_iter()
        .find(|control| control.name.as_deref() == Some("Save"))
        .expect("the button offers a control");
    driver
        .operate_control(&control.id, &ControlInput::Press)
        .expect("the press lands");
    assert_eq!(pressed.get(), 1);
}

#[test]
fn a_frame_that_settled_skips_nothing_and_measures_nothing_again() {
    let mut driver = Driver::for_root(
        State::new(),
        Text::new("Hello"),
        (400, 300),
        tilo_ui_base::Theme::dark(),
    );
    assert_eq!(driver.take_skip_report(), None, "the layout settles");
    assert!(
        driver.layout_measure_requesters().is_empty(),
        "nothing asks for a measure after the frame that laid it out"
    );
}

#[test]
fn the_root_takes_a_key_under_the_modifier_state_it_is_given() {
    let mut driver = Driver::for_root(
        State::new(),
        shell(),
        (1280, 800),
        tilo_ui_base::Theme::dark(),
    );
    driver
        .root_mut::<NavShell>()
        .set_platform_conventions(PlatformConventions::new(Platform::Linux));
    driver.relayout();
    let key = tilo_ui_base::synthetic_input::key_input(
        &Key::Character("L".into()),
        ElementState::Pressed,
    );
    let modifiers = Modifiers::from(ModifiersState::CONTROL | ModifiersState::SHIFT);
    assert!(driver.dispatch_to_root_with(&key, &modifiers));
    assert!(
        !driver.root::<NavShell>().is_sidebar_open(),
        "the first key closes it"
    );
    // The first key changed what the window shows: the next waits for the frame that draws it,
    // which that change asks for itself, and is taken then under the modifiers it was pressed
    // with. Nothing more from the person is needed for it to run.
    assert!(driver.dispatch_to_root_with(&key, &modifiers));
    assert!(
        !driver.root::<NavShell>().is_sidebar_open(),
        "the second key waits for the first one's frame"
    );
    assert!(
        driver.frame_schedule().needs_redraw,
        "the first key's change asks for the frame the second waits for"
    );
    driver.settle();
    assert!(
        driver.root::<NavShell>().is_sidebar_open(),
        "on that frame the second key opens it again"
    );
}

/// A question names the action in its headline and on the answer that carries it out, and its
/// panel may be named for it too. The answer is the control a press by that name means, so it
/// comes first.
#[test]
fn a_name_said_beside_a_control_is_the_control() {
    use crate::widget::Popover;
    use vello::kurbo::Rect as KurboRect;
    let panel = Popover::with_content(
        Column::new()
            .push(Box::new(Text::new("Forget the network")))
            .push(Box::new(Button::new("forget", "Forget the network"))),
    )
    .with_label("Forget the network")
    .open(true)
    .with_viewport(KurboRect::new(0.0, 0.0, 800.0, 600.0));
    let driver = Driver::new(State::new(), Box::new(panel), (800, 600));
    let named = driver.a11y_nodes_named("Forget the network");
    let roles: Vec<_> = named
        .iter()
        .filter_map(|&id| driver.a11y_node(id))
        .map(|node| node.role())
        .collect();
    assert_eq!(
        roles.first(),
        Some(&tilo_ui_base::accesskit::Role::Button),
        "the answer comes first: {roles:?}"
    );
    assert!(
        roles.len() > 1,
        "the headline says the name as well: {roles:?}"
    );
}

/// A pointer that enters a button and then leaves the window, with no move across the control
/// after it — the person carries it up onto another surface — leaves no hovered face behind, and
/// the press the leave ended clicks nothing when a release comes back over the button.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_pointer_leaving_the_window_ends_a_buttons_hover() {
    use tilo_ui_base::offscreen::OffscreenRenderer;
    use tilo_ui_base::synthetic_input::PointerAction as Act;

    let clicked = Rc::new(Cell::new(0u32));
    let button = Button::new("save", "Save").on_click({
        let clicked = Rc::clone(&clicked);
        move || clicked.set(clicked.get() + 1)
    });
    let mut driver = Driver::for_root(
        State::new(),
        button,
        (240, 80),
        tilo_ui_base::Theme::dark().with_reduce_motion(true),
    );
    let bounds = driver
        .controls()
        .into_iter()
        .find(|control| control.name.as_deref() == Some("Save"))
        .and_then(|control| control.bounds)
        .expect("the button offers a control with bounds");
    let (x, y) = (bounds.center().x, bounds.center().y);
    let at_rest = driver.render_rgba();
    driver.hover_at(x, y);
    let hovered = driver.render_rgba();
    assert!(
        OffscreenRenderer::pixels_differing_beyond_aa(&hovered, &at_rest) > 0,
        "the pointer over the button fills it"
    );

    // The window hears the pointer leave and no move across the control after it.
    driver.send(&Act::Leave.event(1.0));
    let after_leave = driver.render_rgba();
    assert_eq!(
        OffscreenRenderer::pixels_differing_beyond_aa(&after_leave, &at_rest),
        0,
        "no pixel of the button still looks hovered once the pointer left the window"
    );

    // A press the leave ended is no click when the pointer comes back and releases over it.
    driver.hover_at(x, y);
    driver.press_and_hold_at(x, y);
    driver.send(&Act::Leave.event(1.0));
    driver.hover_at(x, y);
    driver.release_here();
    assert_eq!(
        clicked.get(),
        0,
        "a press the pointer leave ended clicks nothing when its release comes back over it"
    );

    // The same press and release without a leave in between is the click it is.
    driver.press_and_hold_at(x, y);
    driver.release_here();
    assert_eq!(
        clicked.get(),
        1,
        "a press and release over the button clicks it"
    );
}
