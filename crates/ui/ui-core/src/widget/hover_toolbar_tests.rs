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
