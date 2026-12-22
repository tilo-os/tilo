//! How the canvas feels to point at (`docs/designs/app-language/canvas.md` §7, "The bar it is
//! held to"): free space is a text cursor and says once what it is for, an answer hugs its words
//! up to the room it was asked in, and what arrives grows out of where the person pointed.
use super::test_support::*;

use super::*;
use tilo_ui_base::{component::Fired, component::Intent};

#[test]
fn a_desktop_keeps_restored_windows_in_reach_without_moving_the_canvas() {
    for contain_pins in [false, true] {
        let mut map = Map::from_props(
            "work",
            MapProps {
                contain_pins,
                ..MapProps::default()
            },
        )
        .pin(
            "note",
            place(700., 400., 420., 370., false),
            Box::new(tilo_ui_base::widget::Spacer::new()),
        )
        .pin(
            "wide",
            place(-50., 40., 960., 750., false),
            Box::new(tilo_ui_base::widget::Spacer::new()),
        );
        laid(&mut map);
        let drawn = map.laid.borrow();
        if contain_pins {
            assert_eq!(drawn["note"], Rect::new(380., 230., 800., 600.));
            assert_eq!(drawn["wide"], Rect::new(0., 0., 800., 600.));
        } else {
            assert_eq!(drawn["note"], Rect::new(700., 400., 1120., 770.));
            assert_eq!(drawn["wide"], Rect::new(-50., 40., 910., 790.));
        }
        assert_eq!(
            map.canvas_places()["note"],
            place(700., 400., 420., 370., false)
        );
    }
}

#[test]
fn opening_fit_tracks_the_viewport_until_the_person_navigates() {
    let mut folder = place(40., 80., 500., 360., false);
    folder.band = band_of(true);
    let mut preview = place(580., 80., 560., 430., false);
    preview.band = folder.band;
    let mut map = Map::from_props(
        "work",
        MapProps {
            ground: true,
            ..MapProps::default()
        },
    )
    .pin(
        "folder",
        folder,
        Box::new(tilo_ui_base::widget::Spacer::new()),
    )
    .pin(
        "preview",
        preview,
        Box::new(tilo_ui_base::widget::Spacer::new()),
    );
    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    let mut resize = |map: &mut Map, width| {
        tilo_ui_base::widget::layout::lay_out_detached(
            map,
            Rect::new(0., 0., width, 800.),
            &Theme::dark(),
            &mut text,
        )
        .expect("the map lays out");
    };
    resize(&mut map, 320.);
    assert!(map.laid.borrow()["folder"].x1 < 320.);
    resize(&mut map, 768.);
    let list = map.laid.borrow()["folder"];
    let detail = map.laid.borrow()["preview"];
    assert!(list.x0 >= 11.9 && list.width() >= 320.);
    assert!(detail.x1 <= 756.1 && detail.x0 > list.x1 && detail.width() >= 320.);
    resize(&mut map, 960.);
    let list = map.laid.borrow()["folder"];
    let detail = map.laid.borrow()["preview"];
    assert!(list.x0 >= 11.9 && list.width() >= 400.);
    assert!(detail.x1 <= 948.1 && detail.x0 > list.x1);
    assert_eq!(map.canvas_places()["preview"], preview);
    resize(&mut map, 1280.);
    assert_eq!(map.laid.borrow()["preview"].x0, 580.);
    assert_eq!(map.laid.borrow()["folder"].width(), 500.);
    resize(&mut map, 390.);
    assert!((map.laid.borrow()["folder"].width() - 366.).abs() < 0.01);
    assert_eq!(map.canvas_places()["folder"], folder);
    let mut camera = map.camera();
    camera.origin.x += 90.;
    map.set_camera(camera);
    resize(&mut map, 1280.);
    assert!(map.camera().same(camera));
}

#[test]
fn opening_a_wide_place_keeps_the_handle_in_reach_and_respects_later_pans() {
    let mut first = place(40., 80., 1000., 700., false);
    first.band = band_of(true);
    let mut map = Map::from_props(
        "work",
        MapProps {
            ground: true,
            ..MapProps::default()
        },
    )
    .pin("note", first, Box::new(tilo_ui_base::widget::Spacer::new()));
    laid(&mut map);
    let rect = map.laid.borrow()["note"];
    assert!(rect.x0 > 0. && rect.y0 > 0. && rect.x1 < 800. && rect.y1 < 600.);
    assert_eq!(map.canvas_places()["note"], first);
    let mut camera = map.camera();
    camera.origin.x += 90.;
    map.set_camera(camera);
    laid(&mut map);
    assert!(map.camera().same(camera));
    assert!(map.laid.borrow()["note"].x0 < 0.);
}

/// Over the free canvas the pointer is a text cursor, since a click there puts a caret to write
/// at; over a place, what the place holds says, and outside the map the map says nothing.
#[test]
fn free_space_shows_a_text_cursor() {
    let queue = tilo_ui_base::Intents::<Fired>::default();
    let mut map = Map::new().pin(
        "note",
        place(100.0, 100.0, 200.0, 150.0, false),
        Box::new(tilo_ui_base::widget::Spacer::new()),
    );
    map.press = Event::View(Intent::new(&queue, CANVAS, "press"));
    laid(&mut map);
    assert_eq!(
        map.cursor_shape(Point::new(600.0, 400.0)),
        Some(winit::window::CursorIcon::Text),
        "free space invites writing"
    );
    assert_eq!(
        map.cursor_shape(Point::new(200.0, 170.0)),
        None,
        "over a place the place's own content says what the pointer is"
    );
    assert_eq!(map.cursor_shape(Point::new(900.0, 700.0)), None);
    // A map nobody points on (no `press`) is not a page to write on.
    let mut still = Map::new();
    laid(&mut still);
    assert_eq!(still.cursor_shape(Point::new(400.0, 300.0)), None);
}

/// The empty canvas says what it is for at its middle, and is read so to assistive technology;
/// once anything stands on it, or the person points at it, it says nothing.
#[test]
fn the_empty_canvas_says_once_what_it_is_for() {
    let hint = "Click anywhere and say what you want";
    let mut map = Map::from_props(
        "canvas",
        MapProps {
            name: Some("Canvas".into()),
            hint: Some(hint.into()),
            ..MapProps::default()
        },
    );
    laid(&mut map);
    let described = map
        .accessibility()
        .and_then(|node| node.description)
        .unwrap_or_default();
    assert_eq!(described, hint, "the empty canvas says it");
    let mut held = Map::from_props(
        "canvas",
        MapProps {
            name: Some("Canvas".into()),
            hint: Some(hint.into()),
            ..MapProps::default()
        },
    )
    .pin(
        "note",
        place(0.0, 0.0, 200.0, 100.0, false),
        Box::new(tilo_ui_base::widget::Spacer::new()),
    );
    laid(&mut held);
    assert!(
        held.accessibility()
            .and_then(|node| node.description)
            .is_none(),
        "a canvas with something on it says nothing"
    );
    // Told it was said (the shell's record), the map takes it back in place.
    assert!(map.set_props(MapProps {
        name: Some("Canvas".into()),
        hint: Some(String::new()),
        ..MapProps::default()
    }));
    assert!(
        map.accessibility()
            .and_then(|node| node.description)
            .is_none(),
        "said once, it is gone"
    );
}

/// An answer hugs its words up to the room it was asked in, where a place that fills its room
/// stands at its whole height: a short reply is a short card, never a tall one cut or padded.
#[test]
fn an_answer_hugs_its_words_up_to_its_room() {
    let words = || -> Element {
        Box::new(tilo_ui_controls::widget::Text::new(
            "Two tasks are due this week.",
        ))
    };
    let mut map = Map::new()
        .pin("answer", place(0.0, 0.0, 400.0, 400.0, true), words())
        .pin("filled", place(500.0, 0.0, 200.0, 400.0, false), words());
    laid(&mut map);
    let laid_out = map.laid.borrow().clone();
    let answer = laid_out["answer"];
    let filled = laid_out["filled"];
    assert!(
        answer.height() > 1.0 && answer.height() < 100.0,
        "the answer is as tall as its line: {answer:?}"
    );
    assert!(
        (filled.height() - 400.0).abs() < 0.5,
        "a place that fills stands at its height: {filled:?}"
    );
    // Words longer than the room stand at the room's height, never past it.
    let long = "A reply that goes on. ".repeat(200);
    let mut tall = Map::new().pin(
        "answer",
        place(0.0, 0.0, 300.0, 200.0, true),
        Box::new(tilo_ui_controls::widget::Text::new(&long)),
    );
    laid(&mut tall);
    let answer = tall.laid.borrow()["answer"];
    assert!(
        (answer.height() - 200.0).abs() < 0.5,
        "an answer longer than its room stands at the room's height: {answer:?}"
    );
}

/// What arrives grows out of where it was asked: on its first frame it stands at the point the
/// person pointed at, half its size and unseen; on its last it stands at its place, whole. With
/// reduced motion it only fades in where it stands.
#[test]
fn an_answer_grows_out_of_where_it_was_asked() {
    let rect = Rect::new(400.0, 300.0, 800.0, 500.0);
    let from = Point::new(100.0, 80.0);
    let motion = tilo_ui_base::tokens::EffectiveMotion::default();
    let start = tilo_ui_base::motion::WindowMotion::grown_pose(0.0, rect, from, motion);
    let drawn = start.drawn_rect(rect);
    assert!(
        (drawn.x0 - from.x).abs() < 0.5 && (drawn.y0 - from.y).abs() < 0.5,
        "it starts at the point it was asked at: {drawn:?}"
    );
    assert!(
        (drawn.width() - rect.width() / 2.0).abs() < 0.5,
        "half its size: {drawn:?}"
    );
    assert!(start.opacity < 0.01, "unseen at first");
    let halfway = tilo_ui_base::motion::WindowMotion::grown_pose(0.5, rect, from, motion);
    let mid = halfway.drawn_rect(rect);
    assert!(
        (from.x..rect.x0).contains(&mid.x0),
        "on its way from the caret to its place: {mid:?}"
    );
    assert!(
        mid.width() > drawn.width() && mid.width() < rect.width(),
        "growing on its way: {mid:?}"
    );
    let end = tilo_ui_base::motion::WindowMotion::grown_pose(1.0, rect, from, motion);
    assert!(end.is_rest(), "it rests at its place");
    let reduced =
        tilo_ui_base::tokens::EffectiveMotion::new(tilo_ui_base::tokens::Motion::default(), true);
    let still = tilo_ui_base::motion::WindowMotion::grown_pose(0.3, rect, from, reduced);
    assert_eq!(
        still.transform,
        Affine::IDENTITY,
        "reduced motion: it fades in where it stands"
    );
}

/// A view that says no height of its own (a list that scrolls measures as nothing) cannot hug:
/// its place fills its most rather than as a sliver.
#[test]
fn a_view_with_no_height_of_its_own_fills_its_most() {
    let mut map = Map::new().pin(
        "list",
        place(0.0, 0.0, 400.0, 300.0, true),
        Box::new(tilo_ui_base::widget::Spacer::new()),
    );
    laid(&mut map);
    let list = map.laid.borrow()["list"];
    assert!(
        (list.height() - 300.0).abs() < 0.5,
        "it stands at its most: {list:?}"
    );
}

/// A map of the world draws back until the whole world fits, and its pins keep the size the
/// view gave them at every zoom, standing centred on the places they name.
#[test]
fn a_world_map_draws_back_to_the_world_with_its_pins_screen_sized() {
    let mut map = Map::from_props(
        "places",
        MapProps {
            name: Some("Places".into()),
            world: true,
            latitude: Some(52.52),
            longitude: Some(13.405),
            pins: vec![MapPinProps {
                key: "photo".into(),
                name: Some("Photo".into()),
                latitude: Some(48.8566),
                longitude: Some(2.3522),
                width: Some(96),
                height: Some(96),
                ..MapPinProps::default()
            }],
            ..MapProps::default()
        },
    );
    laid(&mut map);
    assert!(
        (map.camera.zoom - MAP_ZOOM_WORLD_MIN).abs() < 1e-12,
        "a map of the world opens showing the whole world: {}",
        map.camera.zoom
    );
    let drawn = map.laid.borrow()["photo"];
    assert!(
        (drawn.width() - 96.0).abs() < 0.5 && (drawn.height() - 96.0).abs() < 0.5,
        "a world pin keeps the size its view gave it on screen, not the camera's scale: {drawn:?}"
    );
    let at = mercator_project(48.8566, 2.3522);
    let on_screen = map.shown.get().to_screen(Point::ORIGIN, at);
    assert!(
        (drawn.center().x - on_screen.x).abs() < 0.5
            && (drawn.center().y - on_screen.y).abs() < 0.5,
        "its middle stands on its place: {drawn:?} against {on_screen:?}"
    );
}

/// A window whose place just left stands at its last spot and takes nothing: a press on it points
/// at no place, paints no caret under it and sizes nothing, so the actions of a place that has
/// left the layout are never reachable while its frame plays its departure.
#[test]
fn a_leaving_place_takes_no_press_and_sizes_nothing() {
    let pins = |leaving: bool| {
        let mut map = Map::from_props(
            "canvas",
            MapProps {
                pins: vec![MapPinProps {
                    key: "gone".into(),
                    name: Some("A note".into()),
                    x: Some(100),
                    y: Some(100),
                    width: Some(200),
                    height: Some(150),
                    leaving,
                    item: Some("gone".into()),
                    body: vec![Box::new(tilo_ui_base::widget::Spacer::new())],
                    ..MapPinProps::default()
                }],
                ..MapProps::default()
            },
        );
        laid(&mut map);
        map
    };
    // The place's own middle and its trailing edge, in the map's own coordinates.
    let (middle, edge) = (Point::new(200.0, 170.0), Point::new(300.0, 170.0));

    let leaving = pins(true);
    assert!(
        leaving.leaving_pin_under(middle),
        "the place still stands where it stood"
    );
    assert_eq!(
        leaving.pin_under(middle),
        None,
        "a press on it points at no place"
    );
    assert_eq!(
        leaving.pin_under(edge),
        None,
        "and its edge is no handle to size"
    );
    assert_eq!(
        leaving.edge_at(edge),
        None,
        "so dragging there sizes nothing"
    );
    assert_eq!(
        leaving.cursor_shape(middle),
        None,
        "and the canvas under it takes no caret"
    );

    let standing = pins(false);
    assert_eq!(
        standing.pin_under(middle).as_deref(),
        Some("gone"),
        "a window that stands is the place a press points at"
    );
    assert!(
        standing.edge_at(edge).is_some(),
        "and its edge is its handle"
    );
}

#[test]
fn desktop_edges_respect_stacking_and_the_work_area() {
    use tilo_ui_base::component::Value;
    use tilo_ui_base::synthetic_input::{
        cursor_moved, key_press, mouse_press, mouse_release, mouse_wheel,
    };
    use tilo_ui_controls::testing::Dispatch;
    let queue = tilo_ui_base::Intents::<Fired>::default();
    let mut map = reports(
        Map::from_props(
            "work",
            MapProps {
                contain_pins: true,
                ..Default::default()
            },
        )
        .pin(
            "rear",
            place(20., 20., 400., 350., false),
            Box::new(tilo_ui_base::widget::Spacer::new()),
        )
        .pin(
            "front",
            place(250., 100., 350., 350., false),
            Box::new(tilo_ui_base::widget::Spacer::new()),
        ),
        &queue,
        "resize",
    );
    laid(&mut map);
    let mut input = Dispatch::new();
    input.send(&mut map, &cursor_moved(700., 500.));
    let camera = map.camera;
    input.send(&mut map, &mouse_wheel(0., -2.));
    assert_eq!(map.camera, camera);
    assert_eq!(map.cursor_shape(Point::new(420., 200.)), None);
    for cancel in [
        Some(key_press(Key::Named(NamedKey::Escape), None)),
        Some(WindowEvent::Focused(false)),
        None,
    ] {
        input.send(&mut map, &cursor_moved(599., 449.));
        input.send(&mut map, &mouse_press());
        assert!(map.wants_pointer_capture());
        input.send(&mut map, &cursor_moved(970., 705.));
        if let Some(event) = cancel {
            input.send(&mut map, &event);
            input.send(&mut map, &mouse_release());
            assert!(queue.take().is_empty());
        } else {
            input.send(&mut map, &mouse_release());
            let events = queue.take();
            assert_eq!(events.len(), 1);
            assert_eq!(
                events[0].value,
                Some(Value::List(vec![
                    Value::Text("front".into()),
                    Value::List(vec![Value::Int(550), Value::Int(500)])
                ]))
            );
        }
    }
}

#[test]
fn moving_by_the_bar_keeps_the_grab_point_and_dropping_a_file_uses_the_pointer() {
    use tilo_ui::widget::drag_bus;
    use tilo_ui_base::component::Value;
    let queue = tilo_ui_base::Intents::<Fired>::default();
    let mut map = Map::from_props(
        "work",
        MapProps {
            contain_pins: true,
            ..Default::default()
        },
    );
    map.drop = Event::View(Intent::new(&queue, CANVAS, "drop"));
    laid(&mut map);
    for (pointer, moving, x, y) in [
        (Point::new(410., 180.), true, 210, 165),
        (Point::new(790., 590.), true, 400, 300),
        (Point::new(410., 180.), false, 410, 180),
    ] {
        drag_bus::carry(
            "bar".into(),
            b"tl:note".to_vec(),
            "Note".into(),
            pointer,
            Rect::new(20., 30., 420., 330.),
        );
        if moving {
            drag_bus::hold_frame(Rect::new(20., 30., 420., 330.), Point::new(220., 45.));
        }
        let preview = drag_bus::moving_window(map.get_rect()).map(|frame| map.desktop_frame(frame));
        assert_eq!(
            preview.map(|rect| rect.origin()),
            moving.then_some(Point::new(x as f64, y as f64))
        );
        assert!(drag_bus::let_go_here());
        map.update(&(), &());
        let events = queue.take();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].value,
            Some(Value::List(vec![
                Value::Resource("tl:note".into()),
                Value::List(vec![Value::Int(x), Value::Int(y)])
            ]))
        );
    }
}

#[test]
fn two_fingers_can_navigate_the_canvas_but_leave_desktop_windows_in_place() {
    use tilo_ui_controls::testing::Dispatch;
    use winit::event::{DeviceId, Touch, TouchPhase};
    for contain_pins in [false, true] {
        let mut map = Map::from_props(
            "work",
            MapProps {
                contain_pins,
                ..Default::default()
            },
        );
        laid(&mut map);
        let before = map.camera;
        let mut input = Dispatch::new();
        for (id, phase, x) in [
            (1, TouchPhase::Started, 200.),
            (2, TouchPhase::Started, 400.),
            (2, TouchPhase::Moved, 520.),
            (1, TouchPhase::Moved, 240.),
            (2, TouchPhase::Ended, 520.),
            (1, TouchPhase::Ended, 240.),
        ] {
            input.send(
                &mut map,
                &WindowEvent::Touch(Touch {
                    device_id: DeviceId::dummy(),
                    phase,
                    location: winit::dpi::PhysicalPosition::new(x, 200.),
                    force: None,
                    id,
                }),
            );
        }
        if contain_pins {
            assert_eq!(map.camera, before);
        } else {
            assert!(map.camera.zoom > before.zoom);
            assert_ne!(map.camera.origin, before.origin);
        }
    }
}

#[test]
fn overview_reveals_the_distant_preview_and_home_restores_reading_size() {
    use tilo_ui_base::synthetic_input::{char_key, named_key};
    use tilo_ui_controls::testing::Dispatch;
    let mut map = Map::from_props(
        "work",
        MapProps {
            ground: true,
            ..Default::default()
        },
    );
    for (key, x) in [("files", 40.), ("preview", 1240.)] {
        let mut card = place(x, 80., 500., 360., false);
        card.band = band_of(true);
        map = map.pin(key, card, Box::new(tilo_ui_base::widget::Spacer::new()));
    }
    laid(&mut map);
    let home = map.camera;
    assert!(map.laid.borrow()["preview"].x0 > 800.);
    let mut input = Dispatch::new();
    input.send(&mut map, &char_key("f"));
    assert_eq!(map.camera, home);
    map.set_focus(true);
    map.motion = tilo_ui_base::tokens::EffectiveMotion::new(Default::default(), true);
    input.send(&mut map, &char_key("f"));
    assert!(map.glide.is_none());
    assert!(map.shown.get().zoom < home.zoom);
    laid(&mut map);
    let screen = Rect::new(0., 0., 800., 600.);
    for key in ["files", "preview"] {
        let card = map.laid.borrow()[key];
        assert_eq!(card.intersect(screen), card);
    }
    map.motion = tilo_ui_base::tokens::EffectiveMotion::new(Default::default(), true);
    input.send(&mut map, &named_key(NamedKey::Home));
    assert!(map.shown.get().same(home));
}

#[test]
fn repeated_zoom_holds_the_centre_and_a_press_takes_over_mid_flight() {
    use tilo_ui_base::synthetic_input::{char_key, cursor_moved, mouse_press};
    use tilo_ui_controls::testing::Dispatch;
    let mut map = Map::from_props(
        "work",
        MapProps {
            ground: true,
            ..Default::default()
        },
    );
    laid(&mut map);
    map.set_focus(true);
    let mut input = Dispatch::new();
    input.send(&mut map, &cursor_moved(400., 300.));
    input.send(&mut map, &char_key("+"));
    input.send(&mut map, &char_key("="));
    assert!(map.camera.zoom > 1.5);
    let now = tilo_ui_base::motion::frame_now();
    map.step_camera(now + std::time::Duration::from_millis(42));
    let visible = map.shown.get();
    assert!(visible.zoom > 1. && visible.zoom < map.camera.zoom);
    let centre = map.rect.center();
    assert!(
        visible
            .to_canvas(map.rect.origin(), centre)
            .distance(centre)
            < 0.01
    );
    input.send(&mut map, &mouse_press());
    assert!(map.camera.same(visible));
    assert!(!map.step_camera(now + std::time::Duration::from_secs(1)));
}

#[test]
fn a_phone_can_visit_the_paired_preview_and_return_without_moving_the_cards() {
    visit_preview_and_return(390., 780.);
}

#[test]
fn a_partly_visible_preview_and_folder_remain_reachable_in_both_directions() {
    // Each card peeks in beside its neighbour. Press below the fully
    // visible one, not over the exposed part of the other card.
    visit_preview_and_return(720., 780.);
}

#[test]
fn a_short_canvas_leaves_a_return_trip_clear_of_the_launcher() {
    visit_preview_and_return(390., 360.);
}

fn visit_preview_and_return(width: f64, height: f64) {
    use tilo_ui_base::synthetic_input::{cursor_moved, mouse_press, mouse_release};
    use tilo_ui_controls::testing::Dispatch;
    let card = |key: &str, name: &str, x, width| MapPinProps {
        key: key.into(),
        name: Some(name.into()),
        x: Some(x),
        y: Some(80),
        width: Some(width),
        height: Some(360),
        grows: true,
        band: true,
        ..Default::default()
    };
    let mut map = Map::from_props(
        "work",
        MapProps {
            ground: true,
            pins: vec![
                card("files", "Field guide", 40, 500),
                card("detail", "Preview", 580, 560),
            ],
            ..Default::default()
        },
    );
    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    let mut layout = |map: &mut Map, width| {
        tilo_ui_base::widget::layout::lay_out_detached(
            map,
            Rect::new(0., 0., width, height),
            &Theme::dark(),
            &mut text,
        )
        .expect("canvas layout");
    };
    layout(&mut map, width);
    let original = map.camera;
    let mut input = Dispatch::new();
    for key in ["detail", "files"] {
        let (_, button) = map.neighbours.as_ref().unwrap().shown().expect("jump");
        assert!(button.y1 <= height && button.x0 >= 0. && button.x1 <= width);
        assert!(button.y1 < height - 80. || button.x0 >= 80.);
        let point = button.center();
        let (x, y) = (point.x, point.y);
        assert!(map.over_pin(point));
        input.send(&mut map, &cursor_moved(x, y));
        input.send(&mut map, &mouse_press());
        input.send(&mut map, &mouse_release());
        assert!(map.free_press.is_none());
        map.step_camera(tilo_ui_base::motion::frame_now() + std::time::Duration::from_secs(1));
        layout(&mut map, width);
        let shown = map.laid.borrow()[key];
        assert!(
            shown.x0 >= 0. && shown.x1 <= width,
            "{key} should be readable: {shown:?}"
        );
    }
    assert!(map.camera.same(original));
}
