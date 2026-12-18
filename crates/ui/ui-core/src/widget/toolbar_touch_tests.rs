//! A toolbar a finger reaches.

use super::*;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::interaction::InteractionEnvironment;

#[test]
fn on_touch_every_command_is_a_fingers_target() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut tb = Toolbar::new(Orientation::Horizontal)
        .push_icon(Icon::Pencil, "Bold", || {})
        .push_icon(Icon::Pin, "Pin", || {});
    let theme = Theme::dark();
    let mut text = TextRenderer::new();
    let lay = |tb: &mut Toolbar, text: &mut TextRenderer| {
        tb.lay_out_in(Rect::new(0.0, 0.0, 400.0, 80.0), text, &theme);
        (0..2)
            .map(|index| tb.item_rect(index).expect("each command shows"))
            .collect::<Vec<_>>()
    };
    let pointer = f64::from(InteractionEnvironment::default().minimum_target());
    for rect in lay(&mut tb, &mut text) {
        assert!(
            (rect.width() - pointer).abs() < 0.5,
            "a pointer's {pointer}: {rect:?}"
        );
    }
    Widget::set_interaction_environment(&mut tb, InteractionEnvironment::TOUCH);
    let finger = f64::from(InteractionEnvironment::TOUCH.minimum_target());
    for rect in lay(&mut tb, &mut text) {
        assert!(
            rect.width() >= finger - 0.5 && rect.height() >= finger - 0.5,
            "a finger's {finger}: {rect:?}"
        );
    }
    Widget::set_interaction_environment(&mut tb, InteractionEnvironment::default());
    for rect in lay(&mut tb, &mut text) {
        assert!(
            (rect.width() - pointer).abs() < 0.5,
            "a pointer's again: {rect:?}"
        );
    }
}

#[test]
fn touch_commands_tighten_then_spread_without_shrinking_targets() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut tb = Toolbar::new(Orientation::Horizontal)
        .push_spacer()
        .push_icon(Icon::Pencil, "Edit", || {})
        .with_priority(20)
        .push_icon(Icon::Pin, "Pin", || {})
        .with_priority(10)
        .push_icon(Icon::Copy, "Copy", || {})
        .with_priority(5)
        .push_icon(Icon::Eye, "Preview", || {})
        .push_icon(Icon::Send, "Send", || {});
    let theme = Theme::dark();
    let mut text = TextRenderer::new();
    Widget::set_interaction_environment(&mut tb, InteractionEnvironment::TOUCH);
    let finger = f64::from(InteractionEnvironment::TOUCH.minimum_target());
    let width = 4.0 * finger + 24.0;
    tb.lay_out_in(Rect::new(0.0, 0.0, width, 64.0), &mut text, &theme);
    let edit = tb.item_rect(1).expect("edit");
    let pin = tb.item_rect(2).expect("pin");
    let copy = tb.item_rect(3).expect("copy");
    assert!(tb.item_rect(4).is_none() && tb.item_rect(5).is_none());
    let strip = [edit, pin, copy, tb.overflow_rect];
    assert!(strip.iter().all(|rect| rect.width() >= finger));
    assert!(strip.windows(2).all(|pair| pair[1].x0 >= pair[0].x1 + 4.0));
    assert!(tb.overflow_rect.x1 <= width);
    tb.lay_out_in(Rect::new(0.0, 0.0, 500.0, 64.0), &mut text, &theme);
    assert!(!tb.has_overflow());
    assert!(
        tb.item_rect(2).expect("pin").x0 - tb.item_rect(1).expect("edit").x1 > pin.x0 - edit.x1
    );
}
