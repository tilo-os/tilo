use vello::kurbo::Point;
use winit::event::TouchPhase;

use super::*;
use crate::test_support::{Laid as BaseLaid, touch_event};
use tilo_process_services::time::testing::with_monotonic_time;
use tilo_process_services::time::{Duration, Instant, now};
use tilo_ui_base::{component::Event, component::Fired, component::Intent};

const WIDTH: f32 = 400.0;

fn touch(phase: TouchPhase, at: Point) -> WindowEvent {
    touch_event(7, phase, at)
}

struct Runs(tilo_ui_base::Intents<Fired>);

impl Runs {
    fn new() -> Self {
        Self(tilo_ui_base::Intents::default())
    }

    fn get(&self) -> usize {
        self.0.take().len()
    }
}

fn counted(label: &str, runs: &Runs) -> SwipeActionProps {
    SwipeActionProps {
        label: label.to_owned(),
        icon: None,
        destructive: false,
        swipe: Event::View(Intent::new(&runs.0, label, "swipe")),
    }
}

struct Laid(BaseLaid<SwipeRow>);

impl Laid {
    fn send(&mut self, event: &WindowEvent) -> bool {
        self.0.send(event)
    }

    fn offset(&self) -> f64 {
        self.0.widget.offset()
    }
}

fn row(leading: Option<SwipeActionProps>, trailing: Option<SwipeActionProps>) -> Laid {
    let row = SwipeRow::new(
        Box::new(
            crate::widget::arrange::Stack::stack()
                .fill_width()
                .push(Box::new(tilo_ui_base::widget::Spacer::fixed(48.0))),
        ),
        leading,
        trailing,
    );
    Laid(BaseLaid::of(row, WIDTH, 48.0))
}

/// Drag the row from its middle by `dx` and let go, at `at`.
fn swipe(row: &mut Laid, dx: f64, at: Instant) {
    let start = Point::new(f64::from(WIDTH) / 2.0, 24.0);
    with_monotonic_time(at, || {
        row.send(&touch(TouchPhase::Started, start));
    });
    let steps = 6;
    for step in 1..=steps {
        let t = at + Duration::from_millis(16 * step);
        let x = start.x + dx * f64::from(u32::try_from(step).unwrap_or(0)) / f64::from(6);
        with_monotonic_time(t, || {
            row.send(&touch(TouchPhase::Moved, Point::new(x, start.y)));
        });
    }
    with_monotonic_time(at + Duration::from_millis(16 * (steps + 30)), || {
        row.send(&touch(TouchPhase::Ended, Point::new(start.x + dx, start.y)));
    });
}

tilo_test_env::scenario! {
    /// A row swiped by a finger.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_swipe_row_follows_runs_and_springs_back;

    phase a_swipe_past_the_threshold_runs_its_action_and_springs_back;
    {
        let runs = Runs::new();
        let mut row = row(None, Some(counted("Reply", &runs)));
        let at = now();
        swipe(&mut row, -f64::from(WIDTH) * 0.6, at);
        assert_eq!(
            runs.get(),
            1,
            "past the threshold, letting go runs the action"
        );
        let later = at + Duration::from_secs(3);
        with_monotonic_time(later, || {
            assert!(
                row.offset().abs() < 0.5,
                "the row settled back, not left open"
            );
            assert!(
                !Widget::needs_animation_frame(&row.0.widget),
                "and asks for no more frames"
            );
        });
    }

    phase a_flick_can_finish_a_short_swipe_but_a_pause_or_reversal_cancels;
    {
        for (middle, end, delay, destructive, expected) in [
            (220., 260., 4, false, 1),
            (220., 260., 160, false, 0),
            (220., 260., 4, true, 0),
            (390., 350., 4, false, 0),
        ] {
            let runs = Runs::new();
            let mut action = counted("Favorite", &runs);
            action.destructive = destructive;
            let mut row = row(Some(action), None);
            let at = now();
            for (ms, phase, x) in [
                (0, TouchPhase::Started, 200.),
                (12, TouchPhase::Moved, middle),
                (24, TouchPhase::Moved, end),
                (24 + delay, TouchPhase::Ended, end),
            ] {
                with_monotonic_time(at + Duration::from_millis(ms), || {
                    row.send(&touch(phase, Point::new(x, 24.)));
                });
            }
            assert_eq!(runs.get(), expected, "to {end} after {delay}ms, destructive={destructive}");
        }
    }

    phase a_cancelled_swipe_and_a_tap_on_the_rebound_never_commit;
    {
        use tilo_ui_base::interaction::{TouchClaim,TouchPointerEmulator};
        let runs = Runs::new();
        let mut row = row(Some(counted("Favorite", &runs)), None);
        let mut emulator = TouchPointerEmulator::default();
        with_monotonic_time(now(), || {
            for (phase,x) in [
                (TouchPhase::Started, 100.),
                (TouchPhase::Moved, 300.),
                (TouchPhase::Cancelled, 300.),
                (TouchPhase::Started, 300.),
                (TouchPhase::Ended, 300.),
            ] {
                let event = touch(phase, Point::new(x,24.));
                let WindowEvent::Touch(contact) = &event else { unreachable!() };
                for pointer in emulator.events_claimed(contact, |_| TouchClaim::DragAcross) {
                    row.send(&pointer.window_event(contact.device_id));
                }
                row.send(&event);
                assert_eq!(runs.get(), 0, "{phase:?}");
            }
        });
    }

    phase a_short_swipe_springs_back_without_running;
    {
        let runs = Runs::new();
        let mut row = row(None, Some(counted("Reply", &runs)));
        let at = now();
        swipe(&mut row, -f64::from(WIDTH) * 0.15, at);
        assert_eq!(runs.get(), 0, "short of the threshold, nothing runs");
        let just_after = at + Duration::from_millis(16 * 37);
        with_monotonic_time(just_after, || {
            assert!(row.offset() < 0.0, "the row is on its way back");
            assert!(
                Widget::needs_animation_frame(&row.0.widget),
                "it springs back over frames"
            );
        });
    }

    phase the_row_follows_the_finger_each_way_it_has_an_action_for;
    {
        let runs = Runs::new();
        let mut row = row(Some(counted("React", &runs)), None);
        let start = Point::new(200.0, 24.0);
        let at = now();
        with_monotonic_time(at, || {
            row.send(&touch(TouchPhase::Started, start));
            row.send(&touch(TouchPhase::Moved, Point::new(260.0, 24.0)));
            assert!(
                (row.offset() - 60.0).abs() < 0.5,
                "it is where the finger is"
            );
            row.send(&touch(TouchPhase::Moved, Point::new(120.0, 24.0)));
            assert!(
                row.offset().abs() < 0.5,
                "no trailing action: it does not move that way"
            );
        });
    }

    phase a_vertical_drag_is_the_lists_scroll_and_moves_nothing;
    {
        let runs = Runs::new();
        let mut row = row(None, Some(counted("Reply", &runs)));
        let at = now();
        with_monotonic_time(at, || {
            row.send(&touch(TouchPhase::Started, Point::new(200.0, 10.0)));
            let handled = row.send(&touch(TouchPhase::Moved, Point::new(195.0, 60.0)));
            assert!(!handled, "the scroll is not taken");
            row.send(&touch(TouchPhase::Moved, Point::new(100.0, 60.0)));
            assert!(row.offset().abs() < 0.5);
            row.send(&touch(TouchPhase::Ended, Point::new(100.0, 60.0)));
        });
        assert_eq!(runs.get(), 0);
    }

    phase a_tap_is_the_lists_click_and_not_the_rows;
    {
        let runs = Runs::new();
        let mut row = row(None, Some(counted("Reply", &runs)));
        let at = now();
        let spot = Point::new(f64::from(WIDTH) / 2.0, 24.0);
        with_monotonic_time(at, || {
            row.send(&touch(TouchPhase::Started, spot));
            row.send(&tilo_ui_base::synthetic_input::cursor_moved(spot.x, spot.y));
            row.send(&tilo_ui_base::synthetic_input::mouse_press());
            assert!(
                !row.send(&tilo_ui_base::synthetic_input::mouse_release()),
                "the tap is not the swipe's"
            );
            assert!(row.offset().abs() < 0.5, "and the row did not move");
        });
        assert_eq!(runs.get(), 0);
    }

    phase a_touch_during_the_settle_catches_the_row_where_it_is_drawn;
    {
        let runs = Runs::new();
        let mut row = row(None, Some(counted("Reply", &runs)));
        let at = now();
        swipe(&mut row, -f64::from(WIDTH) * 0.2, at);
        let caught = at + Duration::from_millis(16 * 38);
        let held = with_monotonic_time(caught, || {
            let drawn = row.offset();
            assert!(drawn < -1.0, "still on its way back");
            row.send(&touch(TouchPhase::Started, Point::new(200.0, 24.0)));
            drawn
        });
        let later = caught + Duration::from_secs(2);
        with_monotonic_time(later, || {
            assert!(
                (row.offset() - held).abs() < 0.5,
                "held under the finger, it stays where it was caught"
            );
            row.send(&touch(TouchPhase::Moved, Point::new(140.0, 24.0)));
            assert!(
                (row.offset() - (held - 60.0)).abs() < 0.5,
                "and follows the finger from there"
            );
        });
    }

    phase an_armed_or_destructive_label_reads_at_body_text_contrast_in_both_shades;
    {
        for theme in [Theme::light(), Theme::dark()] {
            for (destructive, armed) in [(false, true), (true, false), (true, true)] {
                let (fill, ink) = super::uncovered_colors(&theme, destructive, armed);
                let ratio = tilo_ui_base::a11y::contrast_ratio(ink, fill);
                assert!(
                    ratio >= tilo_ui_base::tokens::contrast::BODY_TEXT_MIN_CONTRAST,
                    "destructive {destructive}, armed {armed}: {ratio:.2}"
                );
            }
        }
    }

}
