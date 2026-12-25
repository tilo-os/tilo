//! The grid's layout, the change each gesture lands, and 10k events on one week.
//!
//! Gestures are driven through the grid's own event handling, over the places its accessibility
//! tree puts each event, so a test presses and drags where a person would.
use super::test_support::*;

use super::*;
use jiff::civil::Date;
use tilo_ui_base::a11y::{AccessBounds, Role};
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::synthetic_input::{cursor_moved, mouse_press, mouse_release};
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{component::Fired, component::Value};
use tilo_ui_controls::testing::Dispatch;
use vello::kurbo::{Affine, Point, Rect};

fn send(timeline: &mut Timeline, event: winit::event::WindowEvent) {
    Dispatch::new().send(timeline, &event);
}

/// Press where the gesture starts, move through the middle to where it lands, and let go.
fn gesture(timeline: &mut Timeline, from: Point, to: Point) {
    send(timeline, cursor_moved(from.x, from.y));
    send(timeline, mouse_press());
    let mid = Point::new((from.x + to.x) / 2.0, (from.y + to.y) / 2.0);
    send(timeline, cursor_moved(mid.x, mid.y));
    send(timeline, cursor_moved(to.x, to.y));
    send(timeline, mouse_release());
}

fn drag_arguments(event: &Fired) -> (&Value, &Value) {
    let Some(Value::List(args)) = &event.value else {
        panic!("a drag has two arguments");
    };
    let [first, second] = args.as_slice() else {
        panic!("unexpected drag arguments: {args:?}");
    };
    (first, second)
}

fn local_time(value: &Value) -> jiff::civil::DateTime {
    let Value::Text(text) = value else {
        panic!("expected a moment: {value:?}");
    };
    let instant = text
        .parse::<jiff::Timestamp>()
        .expect("a drag carries an instant");
    tilo_ui_base::clock::at(instant).datetime()
}

fn press(timeline: &mut Timeline, at: Point) {
    send(timeline, cursor_moved(at.x, at.y));
    send(timeline, mouse_press());
    send(timeline, mouse_release());
}

/// Where the event titled `title` stands, as the accessibility tree puts it.
fn item_bounds(timeline: &Timeline, title: &str) -> AccessBounds {
    timeline
        .accessibility()
        .expect("the grid says what it is")
        .nodes()
        .into_iter()
        .find(|node| node.role == Role::Button && node.name.as_deref() == Some(title))
        .and_then(|node| node.bounds)
        .unwrap_or_else(|| panic!("{title} stands on the grid"))
}

fn relaid(timeline: &mut Timeline) {
    timeline.layout_for(area(), &Theme::dark());
}

tilo_test_env::scenario! {
    /// Overlapping events share a day's width, and each gesture lands the one typed change.
    fn the_grid_lays_overlapping_events_side_by_side_and_each_gesture_lands_its_change;

    phase an_items_menu_is_the_items_and_runs_where_it_is_opened;
    {
        let queue: tilo_ui_base::Intents<Fired> = tilo_ui_base::Intents::default();
        let mut timeline = week(Date::new(2026, 8, 31).unwrap());
        let day = timeline.days[2];
        timeline.set_items_for_test(vec![item(0, day, 10 * 60, 11 * 60)]);
        timeline.set_item_events_for_test(vec![item_events(&queue)]);
        relaid(&mut timeline);
        assert!(
            timeline.menus_at(None).is_empty(),
            "no menu, nothing to open"
        );
        // A menu the view wrote for the item, named by the item's key.
        let menu = ItemMenu {
            key: timeline.items[0].id.clone(),
            parts: vec![tilo_ui::widget::MenuPart::Item(
                tilo_ui_controls::widget::MenuItemProps {
                    label: "Duplicate".into(),
                    ..Default::default()
                },
            )],
        };
        timeline.set_item_menus_for_test(vec![menu]);
        assert!(timeline.has_item_menus());
        let inside = item_bounds(&timeline, "Event 0").to_rect().center();
        let entries = timeline.menus_at(Some(inside));
        assert_eq!(entries.len(), 1, "the item under the pointer offers its menu");
        assert_eq!(
            entries[0].item().label(),
            Some("Duplicate"),
            "the entry is the one the view wrote"
        );
        let elsewhere = center_of(2, 13 * 60);
        assert!(
            timeline.menus_at(Some(elsewhere)).is_empty(),
            "nothing under the pointer where no item stands"
        );
    }

    phase overlapping_events_take_their_own_column;
    {
        let split = |index, of| Split { index, of };
        assert_eq!(
            splits(&[(540, 600), (570, 660), (600, 630), (720, 780)]),
            vec![split(0, 2), split(1, 2), split(0, 2), split(0, 1)]
        );
        assert_eq!(
            splits(&[(540, 600), (540, 600), (540, 600)]),
            vec![split(0, 3), split(1, 3), split(2, 3)]
        );
        assert_eq!(
            splits(&[(540, 600), (600, 660)]),
            vec![split(0, 1), split(0, 1)]
        );
    }

    phase dragging_empty_hours_creates_an_event_at_the_snapped_times;
    {
        let queue: tilo_ui_base::Intents<Fired> = tilo_ui_base::Intents::default();
        let mut timeline = week(Date::new(2026, 8, 31).unwrap());
        timeline.set_events_for_test(grid_events(&queue));
        let target = timeline.days[2];
        let from = center_of(2, 9 * 60 + 7);
        gesture(&mut timeline, from, center_of(2, 10 * 60 + 53));
        let fired = queue.take();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].event, "created");
        let (start, end) = drag_arguments(&fired[0]);
        assert_eq!(local_time(start), target.at(9, 0, 0, 0));
        assert_eq!(local_time(end), target.at(11, 0, 0, 0));
    }

    phase dragging_an_event_moves_it_to_the_day_and_time_it_lands_on;
    {
        let queue: tilo_ui_base::Intents<Fired> = tilo_ui_base::Intents::default();
        let mut timeline = week(Date::new(2026, 8, 31).unwrap());
        timeline.set_events_for_test(grid_events(&queue));
        let (from_day, to_day) = (timeline.days[1], timeline.days[4]);
        timeline.set_items_for_test(vec![item(0, from_day, 10 * 60, 11 * 60)]);
        timeline.set_item_events_for_test(vec![item_events(&queue)]);
        relaid(&mut timeline);
        // A quarter into the block: fifteen minutes past its start, as a hand grabs it.
        let rect = item_bounds(&timeline, "Event 0").to_rect();
        let grab = Point::new(rect.center().x, rect.y0 + rect.height() * 0.25);
        gesture(&mut timeline, grab, center_of(4, 14 * 60 + 15));
        let fired = queue.take();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].event, "moved");
        let (resource, start) = drag_arguments(&fired[0]);
        assert_eq!(resource, &Value::Resource("resource-0".into()));
        assert_eq!(local_time(start), to_day.at(14, 0, 0, 0));
    }

    phase dragging_an_events_bottom_edge_resizes_only_its_end;
    {
        let queue: tilo_ui_base::Intents<Fired> = tilo_ui_base::Intents::default();
        let mut timeline = week(Date::new(2026, 8, 31).unwrap());
        timeline.set_events_for_test(grid_events(&queue));
        let day = timeline.days[2];
        timeline.set_items_for_test(vec![item(0, day, 9 * 60, 10 * 60)]);
        timeline.set_item_events_for_test(vec![item_events(&queue)]);
        relaid(&mut timeline);
        let rect = item_bounds(&timeline, "Event 0").to_rect();
        let grip = Point::new(rect.center().x, rect.y1 - 1.0);
        gesture(&mut timeline, grip, center_of(5, 11 * 60 + 40));
        let fired = queue.take();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].event, "resized");
        let (resource, end) = drag_arguments(&fired[0]);
        assert_eq!(resource, &Value::Resource("resource-0".into()));
        assert_eq!(local_time(end), day.at(11, 45, 0, 0));
    }

    phase pressing_an_event_reports_it_and_pressing_empty_hours_opens_the_day;
    {
        let queue: tilo_ui_base::Intents<Fired> = tilo_ui_base::Intents::default();
        let mut timeline = week(Date::new(2026, 8, 31).unwrap());
        timeline.set_events_for_test(grid_events(&queue));
        let first = timeline.days[0];
        let day = timeline.days[3];
        timeline.set_items_for_test(vec![item(0, day, 3 * 60, 4 * 60)]);
        timeline.set_item_events_for_test(vec![item_events(&queue)]);
        relaid(&mut timeline);
        let inside = item_bounds(&timeline, "Event 0").to_rect().center();
        press(&mut timeline, inside);
        let fired = queue.take();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].event, "pressed");
        assert_eq!(fired[0].value, Some(Value::Resource("resource-0".into())));

        let empty = center_of(0, 3 * 60);
        press(&mut timeline, empty);
        let fired = queue.take();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].event, "open_day");
        assert_eq!(fired[0].value, Some(Value::Text(first.to_string())));
    }

    phase ten_thousand_events_lay_out_and_only_the_viewport_is_painted;
    {
        let mut timeline = week(Date::new(2026, 8, 31).unwrap());
        let days = timeline.days.clone();
        let items = (0..10_000)
            .map(|index| {
                let start = (i64::try_from(index).unwrap_or(0) * 10) % (24 * 60);
                item(index, days[index % 7], start, start + 1)
            })
            .collect();
        timeline.set_items_for_test(items);
        timeline.layout_for(Rect::new(100.0, 40.0, 1300.0, 240.0), &Theme::dark());
        let theme = Theme::dark();
        let mut scene = vello::Scene::new();
        let mut text = TextRenderer::new();
        timeline.draw(&mut tilo_ui_base::draw::DrawCtx::new(&mut scene, Affine::IDENTITY, &mut text, &theme, tilo_ui_base::presence::PresenceCtx::empty().draw_env()));
        assert!(timeline.painted() > 0, "the week shows its events");
        assert!(
            timeline.painted() < 2_000,
            "only the hours on screen are painted, not all 10k (was {})",
            timeline.painted()
        );
    }

    phase the_month_draws_a_multi_day_event_as_one_bar_and_takes_the_rest_to_more;
    {
        let day = Date::new(2026, 11, 3).unwrap();
        let mut items = vec![TimelineItem {
            id: "span".into(),
            resource: Some("span".into()),
            title: "Conference".into(),
            location: String::new(),
            tone: TimelineTone::First,
            color: vello::peniko::Color::BLACK,
            stack: 0,
            day: Date::new(2026, 11, 2).unwrap(),
            end_day: Date::new(2026, 11, 5).unwrap(),
            start_min: 0,
            end_min: 24 * 60,
            clock_end_min: 24 * 60,
            all_day: true,
        }];
        for index in 0..5 {
            let offset = i64::try_from(index).unwrap_or(0);
            items.push(item(index, day, 9 * 60 + offset, 10 * 60 + offset));
        }
        let theme = Theme::dark();
        let mut scene = vello::Scene::new();
        let mut text = TextRenderer::new();
        let mut ctx = PaintCtx::new(&mut scene, Affine::IDENTITY, &mut text, &theme);
        let face = MonthFace {
            anchor: day,
            today: day,
            items: &items,
            untitled: "",
        };
        let report = face.paint(&mut ctx, Rect::new(0.0, 0.0, 700.0, 600.0), None);
        let bars: Vec<Rect> = report
            .hits
            .iter()
            .filter(|(_, target)| matches!(target, MonthTarget::OpenEvent(id) if id == "span"))
            .map(|(rect, _)| *rect)
            .collect();
        assert_eq!(bars.len(), 1, "one event spans days as one bar");
        assert!(
            bars[0].width() > 700.0 / 7.0 * 2.0,
            "the bar crosses the days it covers, was {} wide",
            bars[0].width()
        );
        let chips = report
            .hits
            .iter()
            .filter(|(_, target)| matches!(target, MonthTarget::OpenEvent(id) if id != "span"))
            .count();
        assert!(chips >= 1, "the day's events show");
        assert!(chips < 5, "only the slots a cell has show, the rest is more");
    }
}

/// The hour a week's scroll stops at reads under the header, never cut by its edge: a label the
/// scroll has carried half above the body's top keeps its words whole, and one gone entirely
/// above it says nothing.
#[test]
fn a_hour_label_the_scroll_carried_up_reads_under_the_header() {
    use super::face::hour_label_top;
    let body_top = 100.0;
    let pad = 2.0;
    let label = 16.0;
    assert_eq!(
        hour_label_top(200.0, body_top, pad, label),
        Some(202.0),
        "a line in the body keeps its label on its line"
    );
    assert_eq!(
        hour_label_top(95.0, body_top, pad, label),
        Some(102.0),
        "a line just above the body's top stands its label under the header"
    );
    assert_eq!(
        hour_label_top(60.0, body_top, pad, label),
        None,
        "a line whose label is gone above the body says nothing"
    );
}

#[test]
fn month_opens_the_painted_appointment_and_cancels_a_cross_cell_press() {
    let day = Date::new(2026, 6, 30).unwrap();
    let queue = tilo_ui_base::Intents::<Fired>::default();
    let mut timeline = Timeline::new(
        TimelineMode::Month,
        day,
        vec![
            item(0, day, 14 * 60, 15 * 60),
            item(1, day, 9 * 60, 10 * 60),
        ],
    );
    timeline.set_events_for_test(grid_events(&queue));
    timeline.set_item_events_for_test(vec![item_events(&queue), item_events(&queue)]);
    let theme = Theme::light();
    timeline.layout_for(Rect::new(0.0, 0.0, 980.0, 760.0), &theme);
    let mut scene = vello::Scene::new();
    let mut text = TextRenderer::new();
    timeline.draw(&mut tilo_ui_base::draw::DrawCtx::new(
        &mut scene,
        Affine::IDENTITY,
        &mut text,
        &theme,
        tilo_ui_base::presence::PresenceCtx::empty().draw_env(),
    ));
    let first = item_bounds(&timeline, "Event 1").to_rect();
    let second = item_bounds(&timeline, "Event 0").to_rect();
    let line = f64::from(
        theme
            .text(tilo_ui_base::tokens::TextRole::Caption)
            .line_height_px(),
    );
    assert!(first.height() >= 2.0 * line && second.height() >= 2.0 * line);
    assert!(first.y1 < second.y0);
    // The time line belongs to the same appointment as its title.
    let morning = Point::new(first.center().x, first.y1 - line / 2.0);
    let afternoon = second.center();
    gesture(&mut timeline, morning, afternoon);
    assert!(
        queue.take().is_empty(),
        "releasing on a different event cancels"
    );
    press(&mut timeline, morning);
    let fired = queue.take();
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].event, "pressed");
    assert_eq!(fired[0].value, Some(Value::Resource("resource-1".into())));
    press(&mut timeline, Point::new(morning.x, first.y0 - 4.0));
    let fired = queue.take();
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].event, "open_day");
    assert_eq!(fired[0].value, Some(Value::Text(day.to_string())));

    // Resizing to a phone trades chips for whole-day targets, including the marks.
    timeline.layout_for(Rect::new(0.0, 0.0, 390.0, 300.0), &theme);
    timeline.draw(&mut tilo_ui_base::draw::DrawCtx::new(
        &mut scene,
        Affine::IDENTITY,
        &mut text,
        &theme,
        tilo_ui_base::presence::PresenceCtx::empty().draw_env(),
    ));
    let cell = item_bounds(&timeline, &tilo_ui_base::format::day_heading(day, false)).to_rect();
    let mark = Point::new(cell.center().x, cell.y1 - 4.0);
    gesture(
        &mut timeline,
        mark,
        Point::new(mark.x + cell.width(), mark.y),
    );
    assert!(queue.take().is_empty());
    press(&mut timeline, mark);
    let fired = queue.take();
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].event, "open_day");
    assert_eq!(fired[0].value, Some(Value::Text(day.to_string())));
}
