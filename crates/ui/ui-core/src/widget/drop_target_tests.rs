//! A `DropTarget`'s spring: a drag that rests on the target says so once, after the moment it
//! has rested long enough, so a view can open what the target stands for — a folder's row opens
//! its folder under the hand carrying a file.

use super::*;
use crate::test_support::Laid as BaseLaid;
use crate::widget::arrange::{Row, Stack};
use crate::widget::drag_bus;
use tilo_process_services::time::Duration;
use tilo_process_services::time::Instant;
use tilo_ui_base::component::Event;
use tilo_ui_base::component::{Fired, Intent};
use tilo_ui_base::widget::Spacer;
use tilo_ui_base::widget::Widget;
use tilo_ui_controls::widget::Container;
use vello::kurbo::{Point, Rect};

/// A widget laid out at 200 by 120, read through the `Widget` trait alone.
struct Laid(BaseLaid<Box<dyn Widget>>);

impl Laid {
    fn of(widget: impl Widget + 'static) -> Self {
        Self(BaseLaid::boxed(widget, 200.0, 120.0))
    }

    fn update(&mut self) -> bool {
        self.0.update()
    }

    fn deadline(&self) -> Option<Instant> {
        self.0.deadline()
    }

    fn serve(&mut self, now: Instant) -> bool {
        self.0.serve(now)
    }

    fn drawn_tags(&mut self) -> usize {
        self.0.drawn_tags_reduced_motion()
    }

    fn target(&self) -> &DropTarget {
        self.0
            .widget
            .as_any()
            .and_then(|any| any.downcast_ref::<DropTarget>())
            .expect("the wrapper holds its target")
    }

    /// The target the wrapper holds, the slot its last draw painted, and the line it stood at a
    /// drop's insertion boundary.
    fn answer(&mut self) -> (Rect, Option<Rect>, Option<(bool, f64)>) {
        self.drawn_tags();
        let target = self.target();
        (target.extent(), target.drawn_slot(), target.drawn_line())
    }

    /// The places the target's content holds, as its answer reads them.
    fn places(&self) -> Vec<Rect> {
        self.target().drawn_places()
    }
}

/// A target whose spring is queued on `queue`.
fn target(queue: &tilo_ui_base::Intents<Fired>) -> DropTarget {
    // The target takes the room it is laid in, so the drag it rests under is over it and the
    // slot it opens has a card's room.
    DropTarget::filling("folder", Box::new(Spacer::fixed(40.0)), Event::None)
        .with_files(Event::None)
        .with_spring(Event::View(Intent::new(queue, "folder", "hover")))
}

fn carried() {
    carried_at(Point::new(20.0, 20.0));
}

fn carried_at(pointer: Point) {
    drag_bus::carry(
        "elsewhere".to_owned(),
        vec![7],
        "notes.md".to_owned(),
        pointer,
        Rect::new(0.0, 0.0, 200.0, 120.0),
    );
}

/// The near enough that a laid-out box lands where the test expects it.
fn same(left: Rect, right: Rect) -> bool {
    (left.x0 - right.x0).abs() < 0.5
        && (left.y0 - right.y0).abs() < 0.5
        && (left.x1 - right.x1).abs() < 0.5
        && (left.y1 - right.y1).abs() < 0.5
}

/// A row of three places, 40 by 60 each, on the row's own pitch.
fn places_row() -> Row {
    let mut row = Row::row();
    for _ in 0..3 {
        row = row.push(Box::new(
            Container::new().with_no_padding().with_size(40.0, 60.0),
        ));
    }
    row
}

/// A column of three places, 60 by 30 each, on the column's own pitch.
fn places_column() -> Stack {
    let mut column = Stack::stack();
    for _ in 0..3 {
        column = column.push(Box::new(
            Container::new().with_no_padding().with_size(60.0, 30.0),
        ));
    }
    column
}

/// A drag over a target paints its answer: the wash, the opening slot and the lifted card of what
/// it carries, and all of them go when the drag does. A target that holds no places offers the
/// whole room it has, where its own invitation stands, without a line.
#[test]
fn a_drag_over_a_target_paints_its_answer() {
    let queue = tilo_ui_base::Intents::<Fired>::default();
    let mut laid = Laid::of(target(&queue));
    laid.update();
    let at_rest = laid.drawn_tags();
    carried();
    assert!(laid.update(), "the drag over the target changes it");
    let offering = laid.drawn_tags();
    assert!(
        offering > at_rest + 2,
        "the wash, the slot and the lifted card are painted: {at_rest} -> {offering}"
    );
    let (extent, slot, line) = laid.answer();
    let inset = f64::from(Theme::dark().tokens.spacing.rhythm.related);
    let slot = slot.expect("the slot opens where the drop would land");
    assert!(
        same(slot, extent.inflate(-inset, -inset)),
        "a target with no places offers its whole room: {slot:?} in {extent:?}"
    );
    assert_eq!(line, None, "an empty target stands no insertion line");
    drag_bus::end(None);
    laid.update();
    assert_eq!(
        laid.drawn_tags(),
        at_rest,
        "what the drag drew leaves with it"
    );
}

/// A drop among a row of places opens the slot of the place it would take, sized by that place,
/// and stands its line at the boundary it is nearest.
#[test]
fn a_drop_lands_at_the_place_it_is_nearest() {
    let mut laid = Laid::of(
        DropTarget::filling("folder", Box::new(places_row()), Event::None).with_files(Event::None),
    );
    laid.update();
    carried_at(Point::new(60.0, 30.0));
    laid.update();
    let places = laid.places();
    assert_eq!(places.len(), 3, "the row holds three places: {places:?}");
    let (_, slot, line) = laid.answer();
    let slot = slot.expect("the slot opens where the drop would land");
    assert!(
        same(slot, places[1]),
        "the slot is the second place, at its own size and pitch: {slot:?}, not {:?}",
        places[1]
    );
    let boundary = (places[0].x1 + places[1].x0) / 2.0;
    assert!(
        line.is_some_and(|(vertical, at)| vertical && (at - boundary).abs() < 0.5),
        "the line stands between the first place and the second, at {boundary}: {line:?}"
    );
    drag_bus::end(None);
    laid.update();
}

/// A drop past the last place opens the slot one pitch on, and stands its line at the last
/// boundary: the place a drop there would take.
#[test]
fn a_drop_past_the_last_place_takes_the_next_pitch() {
    let mut laid = Laid::of(
        DropTarget::filling("folder", Box::new(places_row()), Event::None).with_files(Event::None),
    );
    laid.update();
    carried_at(Point::new(180.0, 30.0));
    laid.update();
    let places = laid.places();
    let gap = places[1].x0 - places[0].x1;
    let (_, slot, line) = laid.answer();
    let slot = slot.expect("the slot opens where the drop would land");
    let next = Rect::new(
        places[2].x1 + gap,
        places[2].y0,
        places[2].x1 + gap + places[2].width(),
        places[2].y1,
    );
    assert!(
        same(slot, next),
        "the slot stands one pitch past the last place: {slot:?}, not {next:?}"
    );
    let boundary = places[2].x1 + gap / 2.0;
    assert!(
        line.is_some_and(|(vertical, at)| vertical && (at - boundary).abs() < 0.5),
        "the line stands at the last place's trailing boundary, at {boundary}: {line:?}"
    );
    drag_bus::end(None);
    laid.update();
}

/// A list laid one place under another lands on its own axis: the slot is the row the drop is
/// nearest, and the line crosses the list where neighbours meet.
#[test]
fn a_drop_down_a_list_lands_at_its_row() {
    let mut laid = Laid::of(
        DropTarget::filling("folder", Box::new(places_column()), Event::None)
            .with_files(Event::None),
    );
    laid.update();
    carried_at(Point::new(30.0, 50.0));
    laid.update();
    let places = laid.places();
    assert_eq!(places.len(), 3, "the column holds three places: {places:?}");
    let (_, slot, line) = laid.answer();
    let slot = slot.expect("the slot opens where the drop would land");
    assert!(
        same(slot, places[1]),
        "the slot is the second row of the list: {slot:?}, not {:?}",
        places[1]
    );
    let boundary = (places[0].y1 + places[1].y0) / 2.0;
    assert!(
        line.is_some_and(|(vertical, at)| !vertical && (at - boundary).abs() < 0.5),
        "the line crosses the list between the first row and the second, at {boundary}: {line:?}"
    );
    drag_bus::end(None);
    laid.update();
}

#[test]
fn a_drag_that_rests_on_a_target_says_so_once() {
    let queue = tilo_ui_base::Intents::<Fired>::default();
    let mut laid = Laid::of(target(&queue));
    carried();
    assert!(laid.update(), "the drag over it changes it");
    let rested = laid
        .deadline()
        .expect("a drag over the target asks for the moment it has rested");
    assert!(
        queue.take().is_empty(),
        "the drag has not rested yet when it comes over"
    );
    // Before the moment, nothing is said.
    assert!(!laid.serve(rested - Duration::from_millis(1)));
    assert!(queue.take().is_empty(), "a drag only passing says nothing");
    // At it, the target says so once.
    assert!(laid.serve(rested));
    let said = queue.take();
    assert_eq!(said.len(), 1, "one spring for one drag");
    assert_eq!(said[0].key, "folder");
    assert_eq!(said[0].event, "hover");
    // Still held, it does not say it again.
    assert!(laid.deadline().is_none());
    drag_bus::end(None);
    laid.update();
    assert!(laid.deadline().is_none());
}

#[test]
fn a_drag_that_goes_before_resting_says_nothing() {
    let queue = tilo_ui_base::Intents::<Fired>::default();
    let mut laid = Laid::of(target(&queue));
    carried();
    assert!(laid.update());
    let rested = laid.deadline().expect("it rests on the target");
    // The drag ends before the moment comes.
    drag_bus::end(None);
    assert!(laid.update());
    assert!(laid.deadline().is_none(), "the drag took it");
    // A pass at the old moment says nothing: the drag is no longer here.
    laid.serve(rested);
    assert!(queue.take().is_empty(), "a drag gone says nothing");
}

/// A target stands as tall as what it holds, like any container; the one a gap between windows
/// uses says it fills the room instead, so a tab carried into it at any height lands.
#[test]
fn a_target_holds_its_content_unless_it_asks_to_fill_the_room() {
    use crate::widget::scrollable::test_support::host_solve;
    use tilo_ui_controls::widget::Container;

    /// Every box `name` names in `widget`, in tree order.
    fn find(widget: &dyn Widget, name: &str, out: &mut Vec<Rect>) {
        if widget.name() == name {
            out.push(widget.get_rect());
        }
        widget.for_each_child(&mut |child| find(child, name, out));
    }

    fn body() -> Element {
        Box::new(
            Container::new()
                .with_no_padding()
                .with_size(100.0, 30.0)
                .with_id("held"),
        )
    }

    /// The target's box in a 200-pixel column.
    fn target_box(target: DropTarget) -> Rect {
        let column = crate::widget::arrange::Stack::stack()
            .fill_width()
            .fill_height()
            .push(Box::new(target));
        let mut place: Element = Box::new(
            Container::new()
                .with_no_padding()
                .with_size(200.0, 200.0)
                .with_child(Box::new(column)),
        );
        host_solve(&mut *place, 200.0, 200.0);
        let mut found = Vec::new();
        find(&*place, "DropTarget", &mut found);
        *found.first().expect("the target stands")
    }

    let target = DropTarget::new("a", body(), Event::default());
    assert!(
        !target.fills_height(),
        "the default target holds its content"
    );
    let packing = target_box(target);
    assert!(
        (packing.height() - 30.0).abs() < 1.0,
        "the target stands as tall as what it holds: {packing:?}"
    );
    assert!(
        DropTarget::filling("a", body(), Event::default()).fills_height(),
        "a gap between windows asks to fill the room"
    );
}

#[test]
fn leaving_a_target_releases_the_drop_immediately_and_fades_the_slot() {
    use tilo_process_services::time::testing::with_monotonic_time;
    let queue = tilo_ui_base::Intents::<Fired>::default();
    let mut laid = Laid::of(target(&queue));
    let theme = Theme::dark().with_reduce_motion(false);
    let start = tilo_process_services::time::now();
    let paint = |laid: &mut Laid| {
        let tags = crate::test_support::draw_tags(laid.0.widget.as_mut(), &theme);
        laid.0.widget.mark_drawn();
        tags
    };
    let rest = paint(&mut laid);
    with_monotonic_time(start, || {
        tilo_ui_base::motion::note_source(MotionSource::Pointer);
        carried();
        laid.update();
        paint(&mut laid);
    });
    with_monotonic_time(start + Duration::from_secs(1), || {
        paint(&mut laid);
        assert!(laid.target().drawn_slot().is_some());
        tilo_ui_base::motion::note_source(MotionSource::Pointer);
        drag_bus::end(None);
        laid.update();
        assert!(laid.deadline().is_none());
        assert!(paint(&mut laid) > rest);
        assert!(laid.0.widget.needs_animation_frame());
    });
    with_monotonic_time(start + Duration::from_secs(2), || {
        assert!(laid.0.widget.needs_redraw());
        assert_eq!(paint(&mut laid), rest);
        assert!(!laid.0.widget.needs_animation_frame());
        assert!(!laid.0.widget.needs_redraw());
    });
}

/// A different view under an edge lane can still receive its own drag.
#[test]
fn an_edge_guide_leaves_unrelated_drops_for_the_view_under_it() {
    let queue = tilo_ui_base::Intents::<Fired>::default();
    let mut edge = target(&queue);
    edge.guide_for = vec!["dock".to_owned()];
    let mut laid = Laid::of(edge);
    laid.update();
    let rest = laid.drawn_tags();
    carried();
    laid.update();
    assert_eq!(laid.drawn_tags(), rest);
    assert!(laid.deadline().is_none());
    assert!(drag_bus::let_go_here());
    laid.update();
    assert!(drag_bus::take("underneath", laid.target().extent()).is_some());
}

#[test]
fn a_corner_previews_and_delivers_to_only_the_nearest_edge() {
    let queue = tilo_ui_base::Intents::<Fired>::default();
    let lane = |key, width, height| {
        let mut edge = DropTarget::filling(
            key,
            Box::new(Spacer::fixed(40.0)),
            Event::View(Intent::new(&queue, key, "drop")),
        );
        edge.guide_for = vec!["dock".to_owned()];
        Laid(BaseLaid::boxed(edge, width, height))
    };
    let mut top = lane("top", 390.0, 84.0);
    let mut left = lane("left", 84.0, 568.0);
    for (x, y, expected) in [(12.0, 32.0, "left"), (30.0, 8.0, "top"), (8.0, 8.0, "top")] {
        drag_bus::carry(
            "handle".to_owned(),
            b"dock".to_vec(),
            "Dock".to_owned(),
            Point::new(x, y),
            Rect::new(0.0, 0.0, 390.0, 568.0),
        );
        top.update();
        left.update();
        assert_eq!(top.deadline().is_some(), expected == "top");
        assert_eq!(left.deadline().is_some(), expected == "left");
        assert!(drag_bus::let_go_here());
        left.update();
        top.update();
        let fired = queue.take();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].key, expected);
    }
}
