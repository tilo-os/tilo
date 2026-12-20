use super::*;
use crate::test_support::{Laid as BaseLaid, present_widget};
use tilo_ui_base::theme::Theme;

fn drawn(bar: &mut HoverToolbar) {
    present_widget(bar, &Theme::dark());
}

type Laid = BaseLaid<HoverToolbar>;

fn laid_bar(bar: HoverToolbar) -> Laid {
    let mut laid = BaseLaid::of(bar, 600.0, 200.0);
    laid.present(&Theme::dark());
    laid
}

fn message() -> Laid {
    let row = Box::new(
        tilo_ui_controls::widget::Container::new()
            .with_no_padding()
            .with_width(560.0)
            .with_child(Box::new(tilo_ui_base::widget::Spacer::fixed(64.0))),
    );
    laid_bar(HoverToolbar::new(
        row,
        vec![
            Box::new(Button::icon_only(
                "react",
                tilo_ui_base::icons::Icon::ThumbsUp,
                "React",
            )),
            Box::new(Button::icon_only(
                "reply",
                tilo_ui_base::icons::Icon::Reply,
                "Reply",
            )),
        ],
    ))
}

tilo_test_env::scenario! {
    fn the_toolbar_shows_for_hover_and_keyboard_focus;

    phase the_toolbar_shows_while_the_row_is_hovered;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut laid = message();
        assert!(!laid.is_shown(), "hidden until the pointer comes");
        let row = Widget::get_rect(&*laid);
        laid.send(&tilo_ui_base::synthetic_input::cursor_moved(
            row.center().x,
            row.center().y,
        ));
        assert!(laid.is_shown());
        let strip = Widget::children(&*laid)[1].get_rect();
        assert!(strip.y0 < row.y0);
        laid.send(&tilo_ui_base::synthetic_input::cursor_moved(
            strip.center().x,
            (strip.y0 + row.y0) / 2.0,
        ));
        assert!(laid.is_shown(), "the top half remains reachable above the message");
        laid.send(&tilo_ui_base::synthetic_input::cursor_moved(
            row.center().x,
            row.y1 + 40.0,
        ));
        assert!(!laid.is_shown(), "and goes when it leaves");
    }

    phase focus_in_the_toolbar_shows_it_for_the_keyboard;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut laid = message();
        let mut focused = false;
        for child in Widget::children_mut(&mut *laid) {
            focus_button(child, None, &mut focused);
        }
        assert!(focused, "the toolbar's buttons are in the focus order");
        drawn(&mut laid);
        assert!(laid.is_shown(), "focus in it shows it");
    }
}

#[test]
fn the_first_click_does_not_wait_for_the_reveal_to_paint() {
    use tilo_ui_base::synthetic_input::{cursor_moved, mouse_press, mouse_release};
    let now = tilo_process_services::time::now();
    tilo_process_services::time::testing::with_monotonic_time(now, || {
        let mut laid = message();
        let row = Widget::get_rect(&*laid);
        let strip = Widget::children(&*laid)[1].get_rect();
        let target = Point::new(strip.x0 + strip.width() / 4.0, strip.center().y);
        laid.send(&cursor_moved(row.center().x, row.center().y));
        laid.send(&cursor_moved(target.x, target.y));
        assert!(laid.claims_pointer(target));
        assert!(
            laid.send(&mouse_press()),
            "the visible action receives the down event"
        );
        assert!(
            laid.send(&mouse_release()),
            "the action completes before the next frame"
        );
    });
}

fn focus_button(widget: &mut dyn Widget, label: Option<&str>, done: &mut bool) {
    if *done {
        return;
    }
    let matches_label = label.is_none_or(|want| {
        widget
            .accessibility()
            .and_then(|node| node.name)
            .is_some_and(|name| name == want)
    });
    if widget.is_focusable() && widget.name() == "Button" && matches_label {
        widget.set_focus(true);
        *done = true;
        return;
    }
    for child in widget.children_mut() {
        focus_button(child, label, done);
    }
}

/// A place on a canvas under its handle band: its content (a field it focuses) and the handle's
/// one control.
fn place() -> Laid {
    let content = Box::new(
        tilo_ui_controls::widget::Container::new()
            .with_no_padding()
            .with_width(560.0)
            .with_child(Box::new(Button::new("inside", "Inside the place"))),
    );
    laid_bar(HoverToolbar::above(
        content,
        vec![Box::new(Button::icon_only(
            "close",
            tilo_ui_base::icons::Icon::X,
            "Close",
        ))],
        44.0,
    ))
}

/// A place's handle never shows at rest (`canvas.md` §2, §7): focus in what the place holds — a
/// field, a row, an answer being read — is the content's, and leaves the handle away. Hover shows
/// it, and so does focus in the handle's own controls, which Tab reaches.
#[test]
fn a_places_handle_stays_away_for_focus_in_its_content() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut laid = place();
    let mut focused = false;
    for child in Widget::children_mut(&mut *laid) {
        focus_button(child, Some("Inside the place"), &mut focused);
    }
    assert!(focused, "the content's button took focus");
    drawn(&mut laid);
    assert!(
        !laid.is_shown(),
        "focus in the place's content leaves its handle away"
    );
    let mut on_handle = false;
    for child in Widget::children_mut(&mut *laid) {
        focus_button(child, Some("Close"), &mut on_handle);
    }
    assert!(on_handle, "the handle's control is in the focus order");
    drawn(&mut laid);
    assert!(laid.is_shown(), "focus in the handle shows it");
}

#[test]
fn sweeping_across_messages_leaves_no_trail_and_clears_the_last_frame() {
    use crate::test_support::{draw_tags, ms};
    use tilo_ui_base::synthetic_input::cursor_moved;

    for show_frame in [false, true] {
        let mut laid = message();
        let theme = Theme::dark().with_reduce_motion(false);
        let row = Widget::get_rect(&*laid);
        let idle = draw_tags(&mut *laid, &theme);
        let start = tilo_process_services::time::now();
        let at = |millis| tilo_ui_base::motion::pin_frame_at(ms(start, millis));
        {
            let _frame = at(0);
            laid.send(&cursor_moved(row.center().x, row.center().y));
        }
        if show_frame {
            let _frame = at(20);
            laid.present(&theme);
            assert!(laid.painted > 0.0 && laid.painted < 1.0);
        }
        let mut last = laid.painted;
        {
            let _frame = at(32);
            laid.send(&cursor_moved(row.center().x, row.y1 + 20.0));
        }
        for millis in [33, 42, 52] {
            let _frame = at(millis);
            laid.present(&theme);
            assert!(
                laid.painted <= last,
                "brightened after leaving at {millis} ms"
            );
            last = laid.painted;
        }
        let _frame = at(700);
        if last > 0.0 {
            assert!(
                Widget::needs_animation_frame(&*laid),
                "a final clear is due"
            );
        }
        assert_eq!(draw_tags(&mut *laid, &theme), idle);
        Widget::mark_drawn(&mut *laid);
        assert!(!Widget::needs_animation_frame(&*laid));
    }
}

#[test]
fn tabbing_into_a_message_mid_reveal_shows_the_focused_action_immediately() {
    use tilo_ui_base::synthetic_input::cursor_moved;

    let mut laid = message();
    let _frame = tilo_ui_base::motion::pin_frame();
    let row = Widget::get_rect(&*laid);
    laid.send(&cursor_moved(row.center().x, row.center().y));
    let mut focused = false;
    focus_button(&mut *laid, Some("Reply"), &mut focused);
    assert!(focused);
    drawn(&mut laid);
    assert!((laid.painted - 1.0).abs() < f64::EPSILON);
}

#[test]
fn a_fading_reply_cannot_take_a_press_on_the_preceding_message() {
    use crate::test_support::ms;
    use tilo_ui_base::synthetic_input::{cursor_moved, mouse_press};
    let mut laid = message();
    let row = Widget::get_rect(&*laid);
    let strip = Widget::children(&*laid)[1].get_rect();
    let start = tilo_process_services::time::now();
    {
        let _frame = tilo_ui_base::motion::pin_frame_at(start);
        laid.send(&cursor_moved(row.center().x, row.center().y));
    }
    let _frame = tilo_ui_base::motion::pin_frame_at(ms(start, 500));
    drawn(&mut laid);
    assert!(laid.painted > 0.0);
    laid.send(&cursor_moved(row.center().x, row.y1 + 20.0));
    let target = Point::new(strip.x0 + strip.width() / 4.0, (strip.y0 + row.y0) / 2.0);
    laid.send(&cursor_moved(target.x, target.y));
    assert!(!laid.claims_pointer(target));
    assert!(!laid.send(&mouse_press()));
}
