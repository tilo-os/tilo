use std::cell::*;
use std::collections::*;
use std::path::*;
use std::rc::*;
use std::sync::atomic::*;
use std::sync::*;
use std::time::*;
use tilo_ui_app::app::driver::Driver;
use tilo_ui_app::headless::*;
use tilo_ui_app::kurbo::*;
use tilo_ui_app::testing::*;
use tilo_ui_app::vello::*;
use tilo_ui_app::widget::toolbar::Orientation;
use tilo_ui_app::widget::*;
use tilo_ui_base::a11y::Action;
use tilo_ui_base::a11y::*;
use tilo_ui_base::component::*;
use tilo_ui_base::i18n::*;
use tilo_ui_base::icons::*;
use tilo_ui_base::interaction::*;
use tilo_ui_base::paint::*;
use tilo_ui_base::presence::*;
use tilo_ui_base::synthetic_input::*;
use tilo_ui_base::text_selection::*;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::*;
use tilo_ui_base::widget::*;
use winit::event::*;
use winit::keyboard::*;
#[test]
fn held_activation_keys_do_not_repeat_admitted_toolbar_commands() {
    use std::cell::Cell;
    use std::rc::Rc;
    use tilo_ui_app::app::driver::Framed;
    let _settled = tilo_ui_base::motion::testing::settled();
    let press = || WindowEvent::KeyboardInput {
        device_id: winit::event::DeviceId::dummy(),
        event: tilo_ui_base::synthetic_input::key_event(
            Key::Named(NamedKey::Enter),
            None,
            ElementState::Pressed,
        ),
        is_synthetic: true,
    };
    for width in [800, 100] {
        let calls = Rc::new(Cell::new(0));
        let count = Rc::clone(&calls);
        let toolbar = Toolbar::new(Orientation::Horizontal)
            .push_button("Open workspace settings", move || {
                count.set(count.get() + 1)
            });
        let mut frame = Framed::new(
            tilo_ui_app::State::new(),
            toolbar,
            (width, 480),
            Theme::dark(),
        );
        assert!(Framed::harness(&frame).native_app_audit().is_certified());
        if width == 100 {
            Framed::harness_mut(&mut frame)
                .perform_named("toolbar.overflow", &Action::Activate)
                .unwrap();
            Framed::harness_mut(&mut frame).poll_frame().unwrap();
        }
        Framed::harness_mut(&mut frame)
            .perform_named("toolbar.item.0", &Action::Focus)
            .unwrap();
        let mut held = press();
        if let WindowEvent::KeyboardInput { event, .. } = &mut held {
            event.repeat = true;
        }
        Framed::harness_mut(&mut frame).send_host_event(&held);
        Framed::harness_mut(&mut frame).poll_frame().unwrap();
        assert_eq!(
            calls.get(),
            0,
            "{width}: a held key cannot start a new command"
        );
        Framed::harness_mut(&mut frame).send_host_event(&press());
        Framed::harness_mut(&mut frame).poll_frame().unwrap();
        assert_eq!(
            calls.get(),
            1,
            "{width}: one deliberate key press invokes once"
        );
        for _ in 0..3 {
            Framed::harness_mut(&mut frame).send_host_event(&held);
            Framed::harness_mut(&mut frame).poll_frame().unwrap();
        }
        assert_eq!(calls.get(), 1, "{width}: repetition must not invoke again");
    }
}

/// A toolbar nothing touches draws no frame. What it shows changing (the pointer over a command,
/// a press, a command turned on, its More menu opening) asks for the frames that show it, and the
/// bar is still again once they have.
#[test]
fn a_still_toolbar_draws_no_frame_until_what_it_shows_changes() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let toolbar = || {
        Toolbar::new(Orientation::Horizontal)
            .push_toggle("Bold", false, || {})
            .push_button("Share", || {})
            .push_button("Export", || {})
            .push_button("Print", || {})
    };
    let shows = |host: &mut Driver, what: &str| {
        assert!(host.frame_owed(), "{what} asks for the frame that shows it");
        let drawn = host.frames();
        host.idle();
        assert!(host.frames() > drawn, "{what} is drawn");
        assert!(
            !host.frame_owed(),
            "{what} shown, the toolbar owes no frame"
        );
    };
    let mut host = Driver::new(tilo_ui_app::State::new(), Box::new(toolbar()), (900, 120));
    host.set_coalesce_input_frames(true);
    host.idle();
    assert!(
        !host.frame_owed(),
        "a toolbar nothing touches owes no frame"
    );

    let share = host
        .widget_mut::<Toolbar>()
        .and_then(|bar| bar.item_rect(1))
        .expect("Share is shown")
        .center();
    host.hover_at(share.x, share.y);
    shows(&mut host, "the pointer over Share");
    host.send(&tilo_ui_base::synthetic_input::mouse_input(
        ElementState::Pressed,
        MouseButton::Left,
    ));
    shows(&mut host, "a press on Share");
    host.send(&tilo_ui_base::synthetic_input::mouse_input(
        ElementState::Released,
        MouseButton::Left,
    ));
    shows(&mut host, "the press let go");
    host.widget_mut::<Toolbar>()
        .expect("the toolbar")
        .set_active(0, true);
    shows(&mut host, "Bold turned on");

    let mut narrow = Driver::new(tilo_ui_app::State::new(), Box::new(toolbar()), (100, 120));
    narrow.idle();
    assert!(
        !narrow.frame_owed(),
        "a folded toolbar nothing touches owes no frame"
    );
    narrow
        .widget_mut::<Toolbar>()
        .expect("the toolbar")
        .open_overflow();
    assert!(
        narrow
            .widget_mut::<Toolbar>()
            .is_some_and(|bar| bar.is_overflow_open()),
        "the More menu is open"
    );
    shows(&mut narrow, "the More menu opening");
}

/// A toolbar holding a control of its own (a clock) under a page keeps the height of its row,
/// and the control stands at its own width among the commands rather than across the toolbar.
#[test]
fn a_toolbar_with_a_control_under_a_page_keeps_its_row() {
    fn find<'a>(widget: &'a dyn Widget, name: &str) -> Option<&'a dyn Widget> {
        if widget.name() == name {
            return Some(widget);
        }
        widget
            .children()
            .into_iter()
            .find_map(|child| find(child, name))
    }
    let clock = Column::new()
        .with_no_padding()
        .with_intrinsic_height()
        .push(Box::new(Text::new("12:40")));
    let toolbar = Toolbar::new(Orientation::Horizontal)
        .push_button("Previous", || {})
        .push_element(Box::new(clock))
        .push_button("Next", || {});
    let page = Column::new()
        .with_no_padding()
        .push(Box::new(Text::new("The page")))
        .push(Box::new(toolbar));
    let mut host = Driver::new(tilo_ui_app::State::new(), Box::new(page), (900, 600));
    host.poll_frame().expect("the frame draws");
    let shown = find(host.root_widget(), "Toolbar")
        .and_then(|bar| bar.as_any())
        .and_then(|any| any.downcast_ref::<Toolbar>())
        .expect("the toolbar");
    let bar = shown.get_rect();
    assert!(
        bar.height() < 80.0,
        "the toolbar is as tall as its row: {bar:?}"
    );
    let clock = shown.item_rect(1).expect("the clock stands in the row");
    assert!(
        clock.width() < bar.width() / 2.0,
        "the clock stands at its own width: {clock:?} in {bar:?}"
    );
    assert!(
        shown.item_rect(2).is_some_and(|next| next.x0 >= clock.x1),
        "the command after it stays in the row"
    );
}

/// Whatever holds a toolbar gives it less room than its commands: they fold into More, and the
/// toolbar gives way no further, so on a touchscreen More keeps a finger's whole target.
#[test]
fn a_squeezed_toolbar_keeps_a_fingers_more_button() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let finger = f64::from(InteractionEnvironment::TOUCH.minimum_target());
    for room in [40, 100] {
        let toolbar = Toolbar::new(Orientation::Horizontal)
            .push_icon(Icon::Pencil, "Hand to agent", || {})
            .push_icon(Icon::Pin, "Pin", || {})
            .push_icon(Icon::Bell, "Remind me", || {});
        let row = tilo_ui_app::widget::Row::new().push(Box::new(toolbar));
        let mut harness = Driver::new(tilo_ui_app::State::new(), Box::new(row), (room, 120));
        harness.set_interaction_environment(InteractionEnvironment::TOUCH);
        harness.relayout();
        let inspection = harness.inspection();
        let toolbar = inspection
            .root
            .nodes()
            .into_iter()
            .find(|node| node.widget == "Toolbar")
            .expect("the toolbar stands in the row");
        let targets: Vec<_> = toolbar
            .semantics
            .iter()
            .flat_map(|said| said.children.iter())
            .filter_map(|part| {
                part.bounds
                    .map(|bounds| (part.name.clone(), bounds.to_rect()))
            })
            .collect();
        assert!(
            targets
                .iter()
                .any(|(name, _)| name.as_deref() == Some("More commands")),
            "{room}: what has no room folds into More: {targets:?}"
        );
        assert!(
            targets
                .iter()
                .all(|(_, rect)| rect.width() >= finger - 0.5 && rect.height() >= finger - 0.5),
            "{room}: each command in reach takes a finger's target: {targets:?}"
        );
    }
}

#[test]
fn toolbar_hover_crosses_commands_without_moving_them_or_drawing_after_settling() {
    for reduced in [false, true] {
        let bar = Toolbar::new(Orientation::Horizontal)
            .push_icon(Icon::Pencil, "Edit", || {})
            .push_button("Share", || {});
        let mut host = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(bar),
            (460, 100),
            Theme::light().with_reduce_motion(reduced),
        );
        let bounds = |host: &Driver| {
            let toolbar = host
                .root_widget()
                .as_any()
                .unwrap()
                .downcast_ref::<Toolbar>()
                .unwrap();
            [toolbar.item_rect(0).unwrap(), toolbar.item_rect(1).unwrap()]
        };
        let start = bounds(&host);
        for point in [start[0].center(), start[1].center(), Point::new(450., 90.)] {
            host.hover_at(point.x, point.y);
            host.relayout();
            assert_eq!(host.root_widget().needs_animation_frame(), !reduced);
            assert!(host.wait_until(Duration::from_secs(3), |host| host.next_frame().is_none()));
            assert_eq!(bounds(&host), start);
            assert!(!host.frame_owed());
        }
    }
}

#[test]
fn toolbar_end_reaches_more_and_home_returns_to_the_first_command() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let invoked = Rc::new(Cell::new(false));
    let first = Rc::clone(&invoked);
    let bar = Toolbar::new(Orientation::Horizontal)
        .push_icon(Icon::Pencil, "Edit", move || first.set(true))
        .push_button("Share this document with the workspace", || {});
    let mut host = Driver::new(tilo_ui_app::State::new(), Box::new(bar), (160, 100));
    host.key("Tab");
    host.key("End");
    host.key("Enter");
    assert!(host.widget_mut::<Toolbar>().unwrap().is_overflow_open());
    host.key("Escape");
    host.key("Home");
    host.key("Enter");
    assert!(invoked.get());
}
