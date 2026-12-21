//! A `DragSource`'s press, wherever it stands: a source a person picks up from inside a
//! scrolling region lifts as one picked up anywhere else, and the drag it makes keeps the
//! pointer as it leaves what the region shows, so the drop it was let go with names where the
//! person let go. The region claims a press only for a gesture that is the region's own — its
//! bars — and never a press a drag source inside it claims.

use super::*;
use crate::test_support::Laid as BaseLaid;
use crate::widget::scrollable::Scrollable;
use crate::{widget::DragSource, widget::drag_bus};
use tilo_ui_base::{widget::Spacer, widget::Widget};

/// A widget laid out in its own tree, which every event is then dispatched against.
struct Laid(BaseLaid<Box<dyn Widget>>);

impl std::ops::Deref for Laid {
    type Target = BaseLaid<Box<dyn Widget>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Laid {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Laid {
    /// Lay `widget` out in a viewport `width` by `height`.
    fn of(widget: impl Widget + 'static, width: f32, height: f32) -> Self {
        Self(BaseLaid::boxed(widget, width, height))
    }

    fn send(&mut self, event: &winit::event::WindowEvent) {
        self.0.send_with_doc(event);
    }

    /// The centre of the source inside the laid-out tree: a press lands on the view a person
    /// sees, not on where a page's gutter leaves it.
    fn source_centre(&self) -> Point {
        self.0.centre_of::<DragSource>()
    }

    /// The centre of the laid-out widget of type `T`.
    fn centre_of<T: 'static>(&self) -> Point {
        self.0.centre_of::<T>()
    }

    /// Press at `from` and carry the pointer to `to` in the steps a hand's does, without letting
    /// go: what the drag is while it travels.
    fn press_and_travel(&mut self, from: (f64, f64), to: (f64, f64)) {
        self.send(&tilo_ui_base::synthetic_input::cursor_moved(from.0, from.1));
        self.send(&tilo_ui_base::synthetic_input::mouse_press());
        for at in [0.25, 0.5, 0.75, 1.0] {
            self.send(&tilo_ui_base::synthetic_input::cursor_moved(
                from.0 + (to.0 - from.0) * at,
                from.1 + (to.1 - from.1) * at,
            ));
        }
    }

    fn release(&mut self) {
        self.send(&tilo_ui_base::synthetic_input::mouse_release());
    }

    /// [`Self::press_and_travel`] and then let go there.
    fn drag(&mut self, from: (f64, f64), to: (f64, f64)) {
        self.press_and_travel(from, to);
        self.release();
    }

    /// The scroll view it holds, to read where its content stands.
    fn scroll(&self) -> &Scrollable {
        self.0
            .widget
            .as_any()
            .and_then(|any| any.downcast_ref::<Scrollable>())
            .expect("a scroll view")
    }
}

/// A box that holds everything, for reading a drop that ended anywhere.
fn everywhere() -> Rect {
    Rect::new(-1_000_000.0, -1_000_000.0, 1_000_000.0, 1_000_000.0)
}

/// A source of one inert row, `height` tall, carried at `resource`.
fn source(resource: &str, height: f32) -> DragSource {
    DragSource::new(
        "source",
        Box::new(Spacer::fixed(height)),
        resource,
        "the row",
    )
}

/// A live scroll view: a viewport `width` by `height` showing content `content_h` tall under a
/// finger, holding `child`.
fn scroll_of(child: Element, width: f32, height: f32, content_h: f32) -> Scrollable {
    let mut scroll = Scrollable::new_vertical().with_child(child);
    scroll.set_content_size(width, content_h);
    scroll.set_viewport_size(width, height);
    scroll
}

#[test]
fn a_press_on_a_source_lifts_it_wherever_it_stands_and_a_drag_out_lands_where_let_go() {
    // The class's reference case: a source that stands on its own page lifts as soon as a
    // press travels past the threshold.
    let mut laid = Laid::of(source("notes.page:one", 40.0), 300.0, 400.0);
    let from = laid.source_centre();
    laid.press_and_travel((from.x, from.y), (from.x, from.y + 100.0));
    let in_flight = drag_bus::current();
    drag_bus::end(None);
    let in_flight = in_flight.expect("the source published what it lifted");
    assert_eq!(in_flight.source, "source");

    // The same source inside a scroll view with far more content than it shows, in the
    // layouts a view composes around it (a page, a stack): a press over the source is the
    // source's, and what it holds lifts as it does anywhere else.
    let scrolled = || {
        scroll_of(
            Box::new(crate::widget::arrange::Stack::stack().push_part(
                crate::widget::arrange::Part::new(Box::new(
                    crate::widget::arrange::Page::full().push_part(
                        crate::widget::arrange::Part::new(Box::new(source("notes.page:one", 40.0))),
                    ),
                )),
            )),
            300.0,
            200.0,
            4_000.0,
        )
    };
    let mut laid = Laid::of(scrolled(), 300.0, 200.0);
    let from = laid.source_centre();
    laid.press_and_travel((from.x, from.y), (from.x, 320.0));
    let in_flight = drag_bus::current();
    drag_bus::end(None);
    let in_flight = in_flight.expect("a source inside a scroll view lifts what it holds");
    assert_eq!(in_flight.source, "source");
    assert!(
        in_flight.pointer.y > 200.0,
        "the lift follows the pointer past the region's foot: {}",
        in_flight.pointer.y
    );

    // The drop leg: a resource picked up inside the scroll view — behind the page and stack a
    // view composes it in — is carried out of the region and let go beyond its foot, and is
    // reported dropped where the person let go, not clipped to the region's edge, which is what
    // a source that lost the pointer as it left would say.
    let mut laid = Laid::of(scrolled(), 300.0, 200.0);
    let from = laid.source_centre();
    laid.drag((from.x, from.y), (from.x, 320.0));
    let landed = drag_bus::take("elsewhere", everywhere());
    drag_bus::end(None);
    let landed = landed.expect("the drag that ended outside the region reports a drop");
    assert_eq!(landed.source, "source");
    assert!(
        landed.pointer.y > 200.0,
        "the drop is where the person let go, past the region's foot: {}",
        landed.pointer.y
    );
    let tilo_ui_base::dnd::DragPayload::Custom { blob, .. } = landed.payload else {
        panic!("a resource drag");
    };
    assert_eq!(String::from_utf8(blob).unwrap(), "notes.page:one");
}

#[test]
fn a_press_on_a_scrolls_own_bar_still_drags_the_bar() {
    // The region's own gesture is untouched: a press on its scrollbar's thumb and a drag along
    // the axis it scrolls moves the content, and lifts nothing.
    let mut laid = Laid::of(
        scroll_of(Box::new(Spacer::fixed(4_000.0)), 300.0, 200.0, 4_000.0),
        300.0,
        200.0,
    );
    let thumb = laid
        .scroll()
        .thumb_rect(tilo_ui_base::widget::ScrollAxis::Vertical)
        .expect("a live scrollbar has a thumb");
    let grab = thumb.center();
    let before = laid.scroll().offset_y();
    laid.drag((grab.x, grab.y), (grab.x, grab.y + 60.0));
    assert!(
        laid.scroll().offset_y() > before,
        "the thumb dragged moves the view: {before} then {}",
        laid.scroll().offset_y()
    );
    assert!(
        drag_bus::current().is_none(),
        "a bar's own drag lifts nothing"
    );
    drag_bus::end(None);
}

/// A press that is not over the source is not the source's. The shell lays the windows, with
/// their handles, under a bar of its own, and a press on the bar reaches the window's handle
/// first: the handle took every such press, lifted a row the pointer was nowhere near, and held
/// the pointer, so the release that would have clicked the bar's button went to it instead and
/// the button never saw the end of its press.
#[test]
fn a_press_outside_a_source_is_not_the_sources_and_leaves_the_release_to_what_was_pressed() {
    let clicks = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let counted = std::rc::Rc::clone(&clicks);
    let button = tilo_ui_controls::widget::Button::new("bar", "Bar").on_click(move || {
        counted.set(counted.get().saturating_add(1));
    });
    // The button stands in the column's top part, the source under it: the stack asks its
    // children from the last, so the source hears the press first and the button hears it
    // after, as the shell's window handles and its bar do.
    let mut laid = Laid::of(
        crate::widget::arrange::Stack::stack()
            .gap(tilo_ui_base::tokens::Rhythm::None)
            .push_part(crate::widget::arrange::Part::new(Box::new(button)))
            .push_part(crate::widget::arrange::Part::new(Box::new(source(
                "notes.page:one",
                40.0,
            )))),
        300.0,
        300.0,
    );
    // The press lands on the button, under the source.
    let button_at = laid.centre_of::<tilo_ui_controls::widget::Button>();
    laid.send(&tilo_ui_base::synthetic_input::cursor_moved(
        button_at.x,
        button_at.y,
    ));
    laid.send(&tilo_ui_base::synthetic_input::mouse_press());
    assert!(
        drag_bus::current().is_none(),
        "a press outside the source lifts nothing"
    );
    laid.release();
    assert!(
        drag_bus::current().is_none(),
        "letting go outside the source ends nothing on the bus"
    );
    assert_eq!(
        clicks.get(),
        1,
        "the release stays with the button the press was on"
    );
    drag_bus::end(None);
}

/// A source at the top of a column, a target under it: a press on the source carried down onto
/// the target and let go there reports the drop the source carried, by the resource's address.
/// The two are the pair a view composes — a place's handle over a composer, a chip over a
/// canvas — and what the target reports is what any runtime's drop target takes, so this is the
/// path a drop crosses from one view to another on.
#[test]
fn a_drop_onto_a_target_reports_the_resource_the_source_carried() {
    let queue = tilo_ui_base::Intents::default();
    let dropped = tilo_ui_base::component::Event::View(tilo_ui_base::component::Intent::new(
        &queue, "target", "drop",
    ));
    let target = crate::widget::DropTarget::new(
        "target",
        Box::new(Spacer::fixed(120.0)) as Element,
        dropped,
    );
    let source = DragSource::new(
        "source",
        Box::new(Spacer::fixed(40.0)) as Element,
        "notes.pages:page_1",
        "The page",
    );
    let mut laid = Laid::of(
        crate::widget::arrange::Stack::stack()
            .gap(tilo_ui_base::tokens::Rhythm::None)
            .push_part(crate::widget::arrange::Part::new(Box::new(source)))
            .push_part(crate::widget::arrange::Part::new(Box::new(target))),
        300.0,
        300.0,
    );
    // The source stands in the column's top 40px; the target from 40 to 160.
    let from = laid.source_centre();
    laid.drag((from.x, from.y), (from.x, 120.0));
    // The target takes a drop in its `update`, run by the frame after the release: the drop it
    // was let go with is fired then, carrying the resource the source carried.
    let doc = automerge::AutoCommit::new();
    laid.widget.update(&doc, &automerge::ROOT);
    let fired = queue.take();
    drag_bus::end(None);
    assert_eq!(
        fired,
        vec![tilo_ui_base::component::Fired {
            key: "target".to_owned(),
            event: "drop".to_owned(),
            // The resource, and where inside the target it was let go: a view that lays what
            // arrived at the drop puts it where the person's hand was, not at a corner.
            value: Some(tilo_ui_base::component::Value::List(vec![
                tilo_ui_base::component::Value::Resource("notes.pages:page_1".to_owned()),
                tilo_ui_base::component::Value::List(vec![
                    tilo_ui_base::component::Value::Int(60),
                    tilo_ui_base::component::Value::Int(80),
                ]),
            ])),
            gesture: None,
        }],
        "the drop carries the resource the drag let go with, and where in the target it landed"
    );
}

#[test]
fn a_drag_carried_away_lands_nowhere_here() {
    let payload = tilo_ui_base::dnd::DragPayload::Custom {
        kind: RESOURCE_PAYLOAD.to_owned(),
        blob: b"notes.page:one".to_vec(),
    };
    let pointer = vello::kurbo::Point::new(10.0, 10.0);
    drag_bus::publish(drag_bus::InFlight {
        source: "source".into(),
        payload: payload.clone(),
        label: String::new(),
        pointer,
        runs: Vec::new(),
    });
    drag_bus::carry_away();
    assert!(
        drag_bus::current().is_none(),
        "nothing here shows it any more"
    );
    drag_bus::end(Some(drag_bus::Landed {
        source: "source".into(),
        payload: payload.clone(),
        pointer,
    }));
    assert!(drag_bus::take("elsewhere", everywhere()).is_none());
    // The next drag lands as every drag does.
    drag_bus::end(Some(drag_bus::Landed {
        source: "source".into(),
        payload,
        pointer,
    }));
    assert!(drag_bus::take("elsewhere", everywhere()).is_some());
}

/// What a row standing for `files` carries on the bus.
fn files_payload(files: &[&str]) -> tilo_ui_base::dnd::DragPayload {
    tilo_ui_base::dnd::DragPayload::Custom {
        kind: super::FILES_PAYLOAD.to_owned(),
        blob: files
            .iter()
            .flat_map(|file| [file.as_bytes(), b"\0"].concat())
            .collect(),
    }
}

/// A row's files the desktop carried, dropped back on the window they came from, land on the
/// target under the pointer as the row's own drag: a file manager's entry let go over a folder
/// row reaches that folder with every file it carried, at the point the person let go, once. A
/// file this window never offered is another app's and no target here takes it.
#[test]
fn files_the_desktop_carried_back_land_on_the_target_under_the_pointer() {
    let queue = tilo_ui_base::Intents::default();
    let target = |key: &str, height: f32| {
        Box::new(
            crate::widget::DropTarget::new(
                key,
                Box::new(Spacer::fixed(height)) as Element,
                tilo_ui_base::component::Event::View(tilo_ui_base::component::Intent::new(
                    &queue, key, "drop",
                )),
            )
            .with_files(tilo_ui_base::component::Event::View(
                tilo_ui_base::component::Intent::new(&queue, key, "drop_files"),
            )),
        ) as Element
    };
    let mut laid = Laid::of(
        crate::widget::arrange::Stack::stack()
            .gap(tilo_ui_base::tokens::Rhythm::None)
            .push_part(crate::widget::arrange::Part::new(target("music", 60.0)))
            .push_part(crate::widget::arrange::Part::new(target("photos", 120.0))),
        300.0,
        300.0,
    );
    let doc = automerge::AutoCommit::new();
    let (song, cover) = (
        "/home/ada/Downloads/song.ogg",
        "/home/ada/Downloads/cover.jpg",
    );
    drag_bus::offer(
        "row".into(),
        files_payload(&[song, cover]),
        "song.ogg".into(),
        vec![song.into(), cover.into()],
    );

    // The desktop's drag comes over the window, the pointer moves with it into the second
    // target, and both files are let go there.
    laid.send(&winit::event::WindowEvent::HoveredFile(song.into()));
    laid.send(&tilo_ui_base::synthetic_input::cursor_moved(50.0, 100.0));
    laid.widget.update(&doc, &automerge::ROOT);
    assert!(queue.take().is_empty(), "a hover drops nothing");
    laid.send(&winit::event::WindowEvent::DroppedFile(song.into()));
    laid.send(&winit::event::WindowEvent::DroppedFile(cover.into()));
    laid.widget.update(&doc, &automerge::ROOT);
    assert_eq!(
        queue.take(),
        vec![tilo_ui_base::component::Fired {
            key: "photos".to_owned(),
            event: "drop_files".to_owned(),
            value: Some(tilo_ui_base::component::Value::List(vec![
                tilo_ui_base::component::Value::List(vec![
                    tilo_ui_base::component::Value::Text(song.to_owned()),
                    tilo_ui_base::component::Value::Text(cover.to_owned()),
                ]),
                tilo_ui_base::component::Value::List(vec![
                    tilo_ui_base::component::Value::Int(50),
                    tilo_ui_base::component::Value::Int(40),
                ]),
            ])),
            gesture: None,
        }],
        "the target under the pointer takes the row's files once, where they were let go"
    );
    assert!(
        !drag_bus::came_back_nowhere(std::path::Path::new(song)),
        "the drag is over once every file came back"
    );

    // Another app's file dropped on the same target is not this window's drag.
    laid.send(&winit::event::WindowEvent::DroppedFile(
        "/home/ada/elsewhere.txt".into(),
    ));
    laid.widget.update(&doc, &automerge::ROOT);
    assert!(
        queue.take().is_empty(),
        "no target takes another app's files"
    );
}

/// A row's files the desktop carried, let go on their own window where no target is, land
/// nowhere: the window does not take its own files in again, and a drop after the person pressed
/// elsewhere is another app's, even of the same file.
#[test]
fn files_the_desktop_carried_back_onto_no_target_land_nowhere() {
    let song = std::path::Path::new("/home/ada/Downloads/song.ogg");
    let offer = || {
        drag_bus::offer(
            "row".into(),
            files_payload(&["/home/ada/Downloads/song.ogg"]),
            "song.ogg".into(),
            vec![song.to_path_buf()],
        );
    };
    offer();
    assert!(drag_bus::came_back_nowhere(song), "the window's own drag");
    assert!(
        drag_bus::take("anywhere", everywhere()).is_none(),
        "it lands nowhere"
    );

    offer();
    drag_bus::forget_offer();
    assert!(
        !drag_bus::came_back_nowhere(song),
        "after a press, another app's"
    );
}

/// Where no desktop carries a drag (a browser, a window of its own), a row standing for device
/// files drags them on the window's own bus, and a target there takes them as the files they are.
#[test]
fn a_rows_files_dragged_inside_the_window_land_on_the_target_as_files() {
    let queue = tilo_ui_base::Intents::default();
    let target = crate::widget::DropTarget::new(
        "folder",
        Box::new(Spacer::fixed(120.0)) as Element,
        tilo_ui_base::component::Event::View(tilo_ui_base::component::Intent::new(
            &queue, "folder", "drop",
        )),
    )
    .with_files(tilo_ui_base::component::Event::View(
        tilo_ui_base::component::Intent::new(&queue, "folder", "drop_files"),
    ));
    let source = DragSource::new(
        "row",
        Box::new(Spacer::fixed(40.0)) as Element,
        "",
        "notes.md",
    )
    .with_files(vec!["/home/ada/notes.md".into()]);
    let mut laid = Laid::of(
        crate::widget::arrange::Stack::stack()
            .gap(tilo_ui_base::tokens::Rhythm::None)
            .push_part(crate::widget::arrange::Part::new(Box::new(source)))
            .push_part(crate::widget::arrange::Part::new(Box::new(target))),
        300.0,
        300.0,
    );
    let from = laid.source_centre();
    laid.drag((from.x, from.y), (from.x, 120.0));
    // A process whose host carries its drags (another test of this process may have said so)
    // hands the files to the desktop instead: they come back where they were let go, and the
    // pointer travels with the desktop's drag, so the target under it is the one they are let
    // go on.
    if drag_bus::offered().is_some() {
        laid.send(&tilo_ui_base::synthetic_input::cursor_moved(from.x, 120.0));
        laid.send(&winit::event::WindowEvent::DroppedFile(
            "/home/ada/notes.md".into(),
        ));
    }
    let doc = automerge::AutoCommit::new();
    laid.widget.update(&doc, &automerge::ROOT);
    let fired = queue.take();
    drag_bus::end(None);
    assert_eq!(
        fired
            .iter()
            .map(|f| (f.key.as_str(), f.event.as_str()))
            .collect::<Vec<_>>(),
        vec![("folder", "drop_files")],
        "the files land as files: {fired:?}"
    );
    assert_eq!(
        fired[0].value,
        Some(tilo_ui_base::component::Value::List(vec![
            tilo_ui_base::component::Value::List(vec![tilo_ui_base::component::Value::Text(
                "/home/ada/notes.md".to_owned()
            )]),
            tilo_ui_base::component::Value::List(vec![
                tilo_ui_base::component::Value::Int(60),
                tilo_ui_base::component::Value::Int(80),
            ]),
        ]))
    );
}

/// A press on what a source wraps that stays put is the child's click: the release reaches it as
/// though the source were not there, so a card still activates and a row still opens.
#[test]
fn a_press_that_stays_put_still_reaches_what_the_source_wraps() {
    use std::cell::Cell;
    use std::rc::Rc;

    let pressed = Rc::new(Cell::new(0));
    let counted = Rc::clone(&pressed);
    let button = tilo_ui_controls::widget::Button::new("go", "Go")
        .on_click(move || counted.set(counted.get() + 1));
    let queue = tilo_ui_base::Intents::default();
    let mut source = DragSource::new("source", Box::new(button), "thing", "the thing");
    source.activate = tilo_ui_base::component::Event::View(tilo_ui_base::component::Intent::new(
        &queue, "source", "activate",
    ));
    let mut laid = Laid::of(source, 300.0, 400.0);
    let at = laid.source_centre();
    laid.send(&tilo_ui_base::synthetic_input::cursor_moved(at.x, at.y));
    laid.send(&tilo_ui_base::synthetic_input::mouse_press());
    laid.release();
    assert!(queue.take().is_empty(), "the button consumed the click");
    assert_eq!(
        pressed.get(),
        1,
        "the press stayed put: it is the child's click"
    );
}

#[test]
fn a_handle_activates_once_only_for_a_stationary_click() {
    use tilo_ui_base::component::{Described, Event, Intent};

    let queue = tilo_ui_base::Intents::default();
    let source = DragSource::from_props(
        "handle",
        DragSourceProps {
            content: Some(Box::new(Spacer::fixed(40.))),
            resource: "dock".into(),
            activate: Event::View(Intent::new(&queue, "handle", "activate")),
            ..Default::default()
        },
    );
    let mut laid = Laid::of(source, 300., 400.);
    let at = laid.source_centre();
    laid.drag((at.x, at.y), (at.x + 30., at.y));
    drag_bus::end(None);
    assert!(queue.take().is_empty(), "dragging does not also activate");
    laid.drag((at.x, at.y), (at.x, at.y));
    assert_eq!(queue.take().len(), 1);
}

#[test]
fn a_dock_handle_paints_its_tiles_only_on_the_matching_guide_and_drops_once() {
    use crate::widget::{DropTarget, DropTargetProps};
    use tilo_ui_base::component::{Described, Event, Intent};
    use tilo_ui_base::draw::DrawCtx;
    use tilo_ui_base::presence::PresenceCtx;
    use tilo_ui_base::text_render::TextRenderer;
    use vello::kurbo::Affine;

    let source = DragSource::from_props(
        "handle",
        DragSourceProps {
            content: Some(Box::new(Spacer::fixed(40.0))),
            resource: "dock".into(),
            handle: true,
            preview_tiles: vec!["notebook".into(), "mail".into()],
            ..Default::default()
        },
    );
    let mut held = Laid::of(source, 300.0, 400.0);
    let queue = tilo_ui_base::Intents::default();
    let mut lane = Laid::of(
        DropTarget::from_props(
            "lane",
            DropTargetProps {
                fill_height: true,
                guide_for: vec!["dock".into()],
                drop: Event::View(Intent::new(&queue, "lane", "drop")),
                ..Default::default()
            },
        ),
        84.0,
        400.0,
    );
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let mut text = TextRenderer::new();
    let mut overlay = |lane: &mut Laid| {
        lane.update();
        let mut scene = vello::Scene::new();
        let presence = PresenceCtx::empty();
        let mut ctx = DrawCtx::new(
            &mut scene,
            Affine::IDENTITY,
            &mut text,
            &theme,
            presence.draw_env(),
        );
        lane.widget.draw(&mut ctx);
        lane.widget.draw_overlay(&mut ctx);
        scene.encoding().draw_tags.len()
    };
    let rest = overlay(&mut lane);
    let from = held.source_centre();
    held.press_and_travel((from.x, from.y), (120.0, 160.0));
    let rail = overlay(&mut lane);
    assert!(rail > rest);
    held.send(&tilo_ui_base::synthetic_input::cursor_moved(40.0, 160.0));
    assert!(overlay(&mut lane) > rail + 2);
    assert!(queue.take().is_empty());
    held.release();
    assert_eq!(overlay(&mut lane), rest);
    lane.update();
    assert_eq!(queue.take().len(), 1);
    assert!(drag_bus::preview_tiles().is_none());
}

#[test]
fn a_long_plain_run_keeps_missing_artwork_in_place_and_counts_every_shortcut() {
    use tilo_ui_base::component::Described;
    use tilo_ui_base::icons::Icon;

    let mut names = vec!["uninstalled.app".to_owned(), "so.tilo.notes".to_owned()];
    names.resize(10_000, "mail".to_owned());
    let source = DragSource::from_props(
        "handle",
        DragSourceProps {
            content: Some(Box::new(Spacer::fixed(40.0))),
            resource: "dock".into(),
            handle: true,
            preview_tiles: names,
            marks: vec![crate::widget::DragMarkProps {
                count: Some(12),
                running: true,
                ..Default::default()
            }],
            preview_plain: true,
            preview_size: Some(38.0),
            preview_min_size: Some(32.0),
            ..Default::default()
        },
    );
    let mut held = Laid::of(source, 300.0, 400.0);
    let from = held.source_centre();
    held.press_and_travel((from.x, from.y), (120.0, 160.0));
    let preview = drag_bus::preview_tiles().expect("the live drag carries the dock");
    assert!(preview.plain);
    let mark = preview
        .marks
        .first()
        .expect("the first shortcut carries its state");
    assert!(mark.running);
    assert_eq!(mark.count, Some(12));
    assert_eq!(preview.total, 10_000);
    assert!(preview.icons.len() < preview.total);
    assert_eq!(preview.icons.first(), Some(&Icon::AppWindow));
    assert_eq!(preview.icons.get(1), Some(&Icon::Notebook));
    assert_eq!(preview.icons.get(2), Some(&Icon::Mail));
    drag_bus::end(None);
    assert!(drag_bus::preview_tiles().is_none());
}
