//! A `DropTarget`'s spring: a drag that rests on the target says so once, after the moment it
//! has rested long enough, so a view can open what the target stands for — a folder's row opens
//! its folder under the hand carrying a file.

use std::collections::HashMap;

use super::*;
use crate::time::Duration;
use crate::time::Instant;
use crate::widget::drag_bus;
use taffy::{AvailableSpace, Size, TaffyTree};
use tilo_ui_base::Theme;
use tilo_ui_base::component::Event;
use tilo_ui_base::component::{Fired, Intent};
use tilo_ui_base::widget::Spacer;
use tilo_ui_base::widget::Widget;
use vello::kurbo::{Point, Rect};

/// A widget laid out at 200 by 120, read through the `Widget` trait alone: a target is a
/// decorator too, and the trait's own deadline and update are the ones a window calls.
struct Laid {
    widget: Box<dyn Widget>,
}

impl Laid {
    fn of(mut widget: impl Widget + 'static) -> Self {
        let mut taffy = TaffyTree::<()>::new();
        let mut nodes = HashMap::new();
        let node = widget.build_layout(&mut taffy, &Theme::dark(), &mut nodes);
        taffy
            .compute_layout(
                node,
                Size {
                    width: AvailableSpace::Definite(200.0),
                    height: AvailableSpace::Definite(120.0),
                },
            )
            .expect("the widget solves its layout");
        widget.apply_layout(&taffy, node, Point::ZERO);
        Self {
            widget: Box::new(widget),
        }
    }

    fn update(&mut self) -> bool {
        self.widget.update(&(), &())
    }

    fn deadline(&self) -> Option<Instant> {
        self.widget.next_wake_deadline()
    }

    fn serve(&mut self, now: Instant) -> bool {
        self.widget.serve_deadline(now)
    }

    /// The drawing tags the widget records into a fresh scene: what it paints, counted. A theme
    /// that lands at once shows the target's whole answer in the one frame it is drawn.
    fn drawn_tags(&mut self) -> usize {
        use tilo_ui_base::presence::PresenceCtx;
        let mut scene = vello::Scene::new();
        let mut text = tilo_ui_base::text_render::TextRenderer::new();
        let mut theme = Theme::dark();
        theme.reduce_motion = true;
        self.widget.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            &mut scene,
            vello::kurbo::Affine::IDENTITY,
            &mut text,
            &theme,
            PresenceCtx::empty().draw_env(),
        ));
        scene.encoding().draw_tags.len()
    }

    /// The target the wrapper holds, and the slot its last draw painted.
    fn slot(&mut self) -> (Rect, Option<Rect>) {
        self.drawn_tags();
        let target = self
            .widget
            .as_any()
            .and_then(|any| any.downcast_ref::<DropTarget>())
            .expect("the wrapper holds its target");
        (target.extent(), target.drawn_slot())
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
    drag_bus::carry(
        "elsewhere".to_owned(),
        vec![7],
        "notes.md".to_owned(),
        Point::new(20.0, 20.0),
        Rect::new(0.0, 0.0, 200.0, 120.0),
    );
}

/// A drag over a target paints its answer: the accent wash, the line, the opening slot and the
/// lifted card of what it carries, and all of them go when the drag does.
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
        offering > at_rest + 3,
        "the wash, the line, the slot and the lifted card are painted: {at_rest} -> {offering}"
    );
    // The slot stands where the drop would land: at the target's trailing end, clear of its edge
    // by the target's own inset.
    let (extent, slot) = laid.slot();
    let slot = slot.expect("the slot opens where the drop would land");
    assert!(
        slot.x1 < extent.x1 && slot.x1 > extent.x1 - 40.0,
        "the slot stands in from the target's trailing edge: {slot:?} in {extent:?}"
    );
    assert!(
        slot.height() > 24.0,
        "the slot stands as tall as a card: {slot:?}"
    );
    drag_bus::end(None);
    laid.update();
    assert_eq!(
        laid.drawn_tags(),
        at_rest,
        "what the drag drew leaves with it"
    );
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
