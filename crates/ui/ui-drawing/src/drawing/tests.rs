use vello::kurbo::{Point, Rect};

use super::{Anchor, Drawing, Ink, Meaning, Shape, Weight};
use tilo_clock::time::Duration;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::{component::PropType, component::Value};
use tilo_ui_base::{tokens::EffectiveMotion, tokens::Motion, tokens::TextRole};

/// The `to` of the drawing's second arc as drawn at `at`.
fn drawn_to(drawing: &Drawing, at: tilo_clock::time::Instant) -> f64 {
    let _frame = tilo_ui_base::motion::pin_frame_at(at);
    let shapes = drawing
        .shapes_at(at)
        .unwrap_or_else(|| drawing.shapes.clone());
    match &shapes[1] {
        Shape::Arc { to, .. } => *to,
        other => panic!("not an arc: {other:?}"),
    }
}

/// A drawing at rest on `ring(0.2)` that has been drawn with `motion`.
fn drawn_ring(motion: EffectiveMotion) -> Drawing {
    let mut drawing = Drawing::default();
    drawing.set_shapes(ring(0.2));
    drawing.motion = Some(motion);
    drawing
}

fn ring(to: f64) -> Vec<Shape> {
    vec![
        Shape::Arc {
            cx: 0.5,
            cy: 0.5,
            radius: 0.4,
            from: 0.0,
            to: 1.0,
            stroke: Ink::Track,
            weight: Weight::Regular,
        },
        Shape::Arc {
            cx: 0.5,
            cy: 0.5,
            radius: 0.4,
            from: 0.0,
            to,
            stroke: Ink::Accent,
            weight: Weight::Regular,
        },
    ]
}

tilo_test_env::scenario! {
    /// The shapes of a drawing.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_drawing_reads_and_hit_tests_its_shapes;

    phase a_shape_reads_from_its_case;
    {
        let value = Value::Case {
            case: "arc".to_owned(),
            fields: vec![
                ("cx".to_owned(), Value::Float(0.5)),
                ("cy".to_owned(), Value::Float(0.5)),
                ("radius".to_owned(), Value::Float(0.4)),
                ("from".to_owned(), Value::Int(0)),
                ("to".to_owned(), Value::Float(0.6)),
                ("stroke".to_owned(), Value::Choice("accent".to_owned())),
            ],
        };
        assert_eq!(Shape::from_value(&value).unwrap(), ring(0.6)[1]);
        let wrong = Value::Case {
            case: "arc".to_owned(),
            fields: vec![],
        };
        assert!(
            Shape::from_value(&wrong)
                .unwrap_err()
                .contains("needs `cx`")
        );
    }

    phase a_press_finds_the_topmost_shape;
    {
        let drawing = Drawing {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            shapes: vec![
                Shape::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 1.0,
                    h: 1.0,
                    round: 0.0,
                    fill: Some(Ink::Track),
                    stroke: None,
                    weight: Weight::Regular,
                },
                Shape::Ellipse {
                    cx: 0.5,
                    cy: 0.5,
                    rx: 0.1,
                    ry: 0.1,
                    fill: Some(Ink::Accent),
                    stroke: None,
                    weight: Weight::Regular,
                },
            ],
            ..Drawing::default()
        };
        assert_eq!(drawing.shape_at(Point::new(50.0, 50.0), 1.0), Some(1));
        assert_eq!(drawing.shape_at(Point::new(5.0, 5.0), 1.0), Some(0));
        assert_eq!(drawing.shape_at(Point::new(150.0, 5.0), 1.0), None);
    }

    phase the_shape_description_names_every_case;
    {
        let described = super::drawing_component::shape_description();
        let cases: Vec<&str> = described.cases.iter().map(|c| c.name.as_str()).collect();
        // Every shape a drawing can hold: the shapes a mark is drawn with, the surface a chart
        // shades (a mesh of cells) and the content it carries (a picture by address, a label).
        assert_eq!(
            cases,
            [
                "rect", "ellipse", "arc", "line", "path", "mesh", "text", "area", "oval", "stroke",
                "picture", "label"
            ]
        );
    }

    phase a_text_reads_with_the_themes_roles_and_its_defaults;
    {
        let value = Value::Case {
            case: "text".to_owned(),
            fields: vec![
                ("x".to_owned(), Value::Float(0.5)),
                ("y".to_owned(), Value::Float(0.5)),
                ("text".to_owned(), Value::Text("62%".to_owned())),
                ("role".to_owned(), Value::Choice("title".to_owned())),
            ],
        };
        assert_eq!(
            Shape::from_value(&value).unwrap(),
            Shape::Text {
                x: 0.5,
                y: 0.5,
                text: "62%".to_owned(),
                role: TextRole::Title,
                ink: Ink::Ink,
                anchor: Anchor::Middle,
                strong: false,
            }
        );
    }

    phase a_text_is_found_where_it_was_set;
    {
        let mut drawing = Drawing {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            shapes: ring(0.5),
            ..Drawing::default()
        };
        drawing.shapes.push(Shape::Text {
            x: 0.5,
            y: 0.5,
            text: "50%".to_owned(),
            role: TextRole::Title,
            ink: Ink::Ink,
            anchor: Anchor::Middle,
            strong: true,
        });
        drawing.text_boxes = vec![None, None, Some(Rect::new(40.0, 44.0, 60.0, 56.0))];
        assert_eq!(drawing.shape_at(Point::new(50.0, 50.0), 1.0), Some(2));
    }

    phase hover_reports_each_change_of_shape_once;
    {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = seen.clone();
        let mut drawing = Drawing {
            on_hover: Some(Box::new(move |at| log.borrow_mut().push(at))),
            ..Drawing::default()
        };
        drawing.hover(Some(1));
        drawing.hover(Some(1));
        drawing.hover(Some(0));
        drawing.hover(None);
        drawing.hover(None);
        assert_eq!(*seen.borrow(), [Some(1), Some(0), None]);
    }

    phase a_new_reading_moves_from_where_it_is_drawn_and_comes_to_rest;
    {
        let mut drawing = drawn_ring(EffectiveMotion::new(Motion::default(), false));
        let start = tilo_clock::time::now();
        {
            let _frame = tilo_ui_base::motion::pin_frame_at(start);
            drawing.set_shapes(ring(0.8));
        }
        assert!((drawn_to(&drawing, start) - 0.2).abs() < 1e-6, "it starts where it was");
        let mid = drawn_to(&drawing, start + Duration::from_millis(60));
        assert!(mid > 0.2 && mid < 0.8, "on its way: {mid}");
        let later = start + Duration::from_secs(3);
        {
            let _frame = tilo_ui_base::motion::pin_frame_at(later);
            assert!(!drawing.is_moving(later), "at rest it asks for no frames");
        }
        assert!((drawn_to(&drawing, later) - 0.8).abs() < 1e-6);
    }

    phase a_reading_taken_mid_flight_goes_on_from_where_it_is_drawn;
    {
        let mut drawing = drawn_ring(EffectiveMotion::new(Motion::default(), false));
        let start = tilo_clock::time::now();
        {
            let _frame = tilo_ui_base::motion::pin_frame_at(start);
            drawing.set_shapes(ring(0.8));
        }
        let turn = start + Duration::from_millis(60);
        let there = drawn_to(&drawing, turn);
        {
            let _frame = tilo_ui_base::motion::pin_frame_at(turn);
            drawing.set_shapes(ring(0.1));
        }
        let after = drawn_to(&drawing, turn);
        assert!((after - there).abs() < 1e-6, "no jump: {there} then {after}");
        let soon = drawn_to(&drawing, turn + Duration::from_millis(4));
        assert!((soon - there).abs() < 0.02, "it turns, never jumps: {there} then {soon}");
        let rest = drawn_to(&drawing, turn + Duration::from_secs(3));
        assert!((rest - 0.1).abs() < 1e-6, "it comes to rest at the new reading: {rest}");
    }

    phase reduced_motion_and_a_still_feel_land_at_once;
    {
        let start = tilo_clock::time::now();
        let _frame = tilo_ui_base::motion::pin_frame_at(start);
        let mut reduced = drawn_ring(EffectiveMotion::new(Motion::default(), true));
        reduced.set_shapes(ring(0.8));
        assert!(!reduced.is_moving(start));

        let mut still = drawn_ring(EffectiveMotion::new(Motion::default(), false));
        still.feel = tilo_ui_base::motion::Feel::Still;
        still.set_shapes(ring(0.8));
        assert!(!still.is_moving(start));
    }

    phase a_pointer_drags_wheels_pinches_and_says_where_it_is;
    {
        use std::cell::RefCell;
        use std::rc::Rc;
        use winit::event::{DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};

        let heard: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let mut drawing = Drawing {
            rect: Rect::new(0.0, 0.0, 100.0, 50.0),
            ..Drawing::default()
        };
        let note = |label: &'static str, two: bool| {
            let heard = Rc::clone(&heard);
            let boxed: Box<dyn FnMut(f64, f64)> = if two {
                Box::new(move |x: f64, y: f64| {
                    heard.borrow_mut().push(format!("{label} {x:.2} {y:.2}"));
                })
            } else {
                Box::new(move |x: f64, _y: f64| {
                    heard.borrow_mut().push(format!("{label} {x:.2}"));
                })
            };
            boxed
        };
        drawing.on_pointer = Some(note("pointer", true));
        drawing.on_drag_start = Some(note("start", true));
        drawing.on_drag = Some(note("drag", true));
        drawing.on_drag_end = Some(note("end", true));
        drawing.on_wheel = Some(note("wheel", true));
        drawing.on_pinch = Some({
            let heard = Rc::clone(&heard);
            Box::new(move |x: f64| heard.borrow_mut().push(format!("pinch {x:.2}")))
        });

        let moved = |x: f64, y: f64| WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(x, y),
        };
        let click = |state: ElementState| WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: MouseButton::Left,
        };

        // Artwork inside a card leaves the enclosing control its entire click.
        let mut preview = Drawing {
            rect: drawing.rect,
            meaning: Meaning::Decoration,
            ..Drawing::default()
        };
        for button in [MouseButton::Left, MouseButton::Middle] {
            let input = |state| WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state,
                button,
            };
            assert!(!preview.gesture(&moved(50.0, 25.0), 1.0));
            assert!(!preview.gesture(&input(ElementState::Pressed), 1.0));
            assert!(!preview.gesture(&moved(51.0, 25.0), 1.0));
            assert!(!preview.gesture(&input(ElementState::Released), 1.0));
        }

        // A pointer move inside reports its place as fractions of the box.
        assert!(!drawing.gesture(&moved(50.0, 25.0), 1.0));
        // A press begins a drag; the moves under it are the drawing's, so a page does not scroll.
        assert!(!drawing.gesture(&click(ElementState::Pressed), 1.0));
        assert!(drawing.gesture(&moved(75.0, 25.0), 1.0));
        assert!(drawing.gesture(&click(ElementState::Released), 1.0));
        // A wheel and a pinch over it are its own too.
        let wheel = WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, -20.0)),
            phase: winit::event::TouchPhase::Moved,
        };
        assert!(drawing.gesture(&wheel, 1.0));
        let pinch = WindowEvent::PinchGesture {
            device_id: DeviceId::dummy(),
            delta: 0.5,
            phase: winit::event::TouchPhase::Moved,
        };
        assert!(drawing.gesture(&pinch, 1.0));
        // Away from the drawing, they are no one's here.
        assert!(!drawing.gesture(&moved(500.0, 500.0), 1.0));
        assert!(!drawing.gesture(&click(ElementState::Pressed), 1.0));

        assert_eq!(
            *heard.borrow(),
            [
                "pointer 0.50 0.50",
                "start 0.50 0.50",
                "pointer 0.75 0.50",
                "drag 0.75 0.50",
                "end 0.75 0.50",
                "wheel 0.00 -20.00",
                "pinch 1.50",
            ]
        );
    }

    phase captured_moves_keep_hover_in_sync_across_the_edge;
    {
        use std::cell::RefCell;
        use std::rc::Rc;
        use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

        let hits = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&hits);
        let mut drawing = Drawing {
            rect: Rect::new(0., 0., 12., 48.),
            shapes: vec![Shape::Rect {
                x: 0., y: 0., w: 1., h: 1., round: 0.,
                fill: None, stroke: None, weight: Weight::Regular,
            }],
            on_hover: Some(Box::new(move |at| sink.borrow_mut().push(at))),
            on_drag: Some(Box::new(|_, _| {})),
            ..Drawing::default()
        };
        let moved = |y| WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(12., y),
        };
        let press = WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Left,
        };
        drawing.gesture(&moved(48.), 2.);
        drawing.gesture(&press, 2.);
        for y in [-4., -16., 6., 48.] {
            assert!(drawing.gesture(&moved(y), 2.));
        }
        drawing.gesture(&WindowEvent::Focused(false), 2.);
        assert_eq!(*hits.borrow(), [Some(0), None, Some(0), None]);
    }

    phase resizing_the_preview_does_not_move_the_pointer;
    {
        use std::cell::RefCell;
        use std::rc::Rc;
        use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

        let travel = Rc::new(RefCell::new(Vec::new()));
        let record = || {
            let travel = Rc::clone(&travel);
            Box::new(move |x, y| travel.borrow_mut().push((x, y))) as Box<dyn FnMut(f64, f64)>
        };
        let mut drawing = Drawing {
            rect: Rect::new(0., 40., 16., 80.),
            on_drag: Some(record()),
            on_drag_end: Some(record()),
            ..Drawing::default()
        };
        let moved = |y| WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(16., y),
        };
        let button = |state| WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: MouseButton::Left,
        };
        drawing.gesture(&moved(120.), 2.);
        drawing.gesture(&button(ElementState::Pressed), 2.);
        drawing.gesture(&moved(100.), 2.);
        drawing.rect = Rect::new(4., 30., 20., 80.);
        drawing.gesture(&moved(100.), 2.);
        drawing.gesture(&button(ElementState::Released), 2.);
        assert_eq!(*travel.borrow(), [(0.5, 0.25); 3]);
        drawing.gesture(&button(ElementState::Pressed), 2.);
        drawing.gesture(&button(ElementState::Released), 2.);
        assert_eq!(travel.borrow().last(), Some(&(0.25, 0.4)));
    }

    phase a_pen_presses_and_middles_pan;
    {
        use std::cell::RefCell;
        use std::rc::Rc;
        use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

        let heard: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let mut drawing = Drawing {
            rect: Rect::new(0.0, 0.0, 100.0, 50.0),
            ..Drawing::default()
        };
        let pair = |label: &'static str| {
            let heard = Rc::clone(&heard);
            Box::new(move |x: f64, y: f64| {
                heard.borrow_mut().push(format!("{label} {x:.2} {y:.2}"));
            }) as Box<dyn FnMut(f64, f64)>
        };
        let pen = {
            let heard = Rc::clone(&heard);
            Box::new(move |pressure: f64| {
                heard.borrow_mut().push(format!("pen {pressure:.2}"));
            }) as Box<dyn FnMut(f64)>
        };
        drawing.on_press_at = Some(pair("press"));
        drawing.on_pan_start = Some(pair("pan_start"));
        drawing.on_pan_at = Some(pair("pan"));
        drawing.on_pan_end = Some(pair("pan_end"));
        drawing.on_pen = Some(pen);

        let moved = |x: f64, y: f64| WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(x, y),
        };
        let click = |state: ElementState, button: MouseButton| WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button,
        };

        // A stylus presses as the left button does, and its pressure comes with the press.
        // The pointer is over the drawing before it presses.
        assert!(!drawing.gesture(&moved(50.0, 25.0), 1.0));
        let mut input = tilo_ui_base::pen::PenInput::default();
        let _ = input.route(&WindowEvent::PenSample {
            device_id: DeviceId::dummy(),
            pressure: 0.6,
            tilt: (10.0, -20.0),
            eraser: false,
        });
        let press = click(ElementState::Pressed, MouseButton::Left);
        let release = click(ElementState::Released, MouseButton::Left);
        {
            let _pen = input.route(&press);
            assert!(!drawing.gesture(&press, 1.0));
        }
        assert!(drawing.gesture(&release, 1.0));

        // The middle button holds the drawing and pans it; releasing it ends the pan.
        assert!(!drawing.gesture(&moved(50.0, 25.0), 1.0));
        assert!(drawing.gesture(&click(ElementState::Pressed, MouseButton::Middle), 1.0));
        assert!(drawing.gesture(&moved(75.0, 25.0), 1.0));
        assert!(drawing.gesture(&click(ElementState::Released, MouseButton::Middle), 1.0));
        assert_eq!(
            *heard.borrow(),
            [
                "pen 0.60",
                "press 0.50 0.50",
                "pan_start 0.50 0.50",
                "pan 0.75 0.50",
                "pan_end 0.75 0.50",
            ]
        );
    }

    phase a_clipped_drawing_keeps_the_radius_it_is_given;
    {
        use tilo_ui_base::component::Described as _;
        let props = super::drawing_component::DrawingProps {
            clip: Some(8.0),
            ..Default::default()
        };
        let drawing = Drawing::from_props("", props);
        assert_eq!(drawing.clip, Some(8.0));
    }

    phase the_first_reading_and_a_new_form_land_at_once;
    {
        let start = tilo_clock::time::now();
        let _frame = tilo_ui_base::motion::pin_frame_at(start);
        let mut first = Drawing::default();
        first.set_shapes(ring(0.2));
        first.set_shapes(ring(0.8));
        assert!(!first.is_moving(start), "never drawn: nothing to move from");

        let mut drawing = drawn_ring(EffectiveMotion::new(Motion::default(), false));
        let mut grown = ring(0.8);
        grown.pop();
        drawing.set_shapes(grown);
        assert!(!drawing.is_moving(start), "a shape gone: no number to follow");
    }
}

/// A drawing that names a shipped theme draws in it, whatever theme the window runs in, so a
/// preview can show a theme other than the one in use; a name no theme has follows the window.
#[test]
fn a_named_theme_draws_in_its_colours() {
    use crate::drawing::DrawingProps;
    use tilo_ui_base::component::Described as _;

    let preview = |theme: Option<&str>| {
        Drawing::from_props(
            "preview",
            DrawingProps {
                theme: theme.map(str::to_owned),
                ..DrawingProps::default()
            },
        )
    };
    let running = Theme::dark();
    let light = Theme::light();
    let drawn = preview(Some("light"));
    let theme = drawn.drawn_theme(&running);
    assert_eq!(
        theme.tokens.colors.surfaces.content,
        light.tokens.colors.surfaces.content
    );
    assert_eq!(
        theme.tokens.colors.text_primary,
        light.tokens.colors.text_primary
    );
    assert_ne!(
        theme.tokens.colors.surfaces.content,
        running.tokens.colors.surfaces.content
    );

    // A name, not only an id, and its own look's side.
    let paper = Theme::named("paper-light").expect("a shipped theme");
    let named = preview(Some("Paper light"));
    assert_eq!(
        named.drawn_theme(&running).tokens.colors.surfaces.content,
        paper.tokens.colors.surfaces.content
    );

    // A name no shipped theme has, and nothing at all, follow the running theme.
    for theme in [preview(Some("no-such-look")), preview(None)] {
        assert_eq!(
            theme.drawn_theme(&running).tokens.colors.surfaces.content,
            running.tokens.colors.surfaces.content
        );
    }
}

/// A drawing shows the cursor its view gives it over its box and nothing outside it: a canvas
/// says where a person may draw, and a hand says the picture is being dragged.
#[test]
fn a_drawing_shows_the_cursor_it_is_given() {
    use crate::drawing::DrawingProps;
    use tilo_ui_base::component::Described as _;
    use tilo_ui_base::widget::Cursor;
    use tilo_ui_base::widget::Widget as _;

    let mut drawing = Drawing::from_props(
        "canvas",
        DrawingProps {
            cursor: Some(Cursor::Crosshair),
            ..DrawingProps::default()
        },
    );
    drawing.rect = Rect::new(10.0, 20.0, 110.0, 120.0);
    assert_eq!(
        drawing.cursor_shape(Point::new(50.0, 60.0)),
        Some(winit::window::CursorIcon::Crosshair),
        "the crosshair over the box"
    );
    assert_eq!(
        drawing.cursor_shape(Point::new(5.0, 60.0)),
        None,
        "nothing beside it"
    );

    // The cursor follows the reading: a hand while the picture is dragged.
    let mut grabbed = Drawing::from_props(
        "canvas",
        DrawingProps {
            cursor: Some(Cursor::Grabbing),
            ..DrawingProps::default()
        },
    );
    grabbed.rect = drawing.rect;
    assert_eq!(
        grabbed.cursor_shape(Point::new(50.0, 60.0)),
        Some(winit::window::CursorIcon::Grabbing)
    );

    // One that names none leaves the window's own.
    let mut plain = Drawing::from_props("plain", DrawingProps::default());
    plain.rect = drawing.rect;
    assert_eq!(plain.cursor_shape(Point::new(50.0, 60.0)), None);
}

#[test]
fn changing_ink_reverses_from_the_painted_frame_and_goes_idle() {
    use tilo_ui_base::draw::DrawCtx;
    use tilo_ui_base::presence::PresenceCtx;
    use tilo_ui_base::text_render::TextRenderer;
    use tilo_ui_base::widget::Widget;
    use vello::Scene;
    use vello::kurbo::Affine;

    // Hold the geometry still so the paint alone has to keep frames coming.
    let shapes = |ink| {
        vec![Shape::Rect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            round: 0.5,
            fill: Some(ink),
            stroke: None,
            weight: Weight::Hairline,
        }]
    };
    let mut text = TextRenderer::new();
    for theme in [Theme::light(), Theme::dark()] {
        let mut drawing = Drawing {
            rect: Rect::new(0.0, 0.0, 16.0, 6.0),
            ..Drawing::default()
        };
        let mut paint = |drawing: &mut Drawing| {
            let mut scene = Scene::new();
            drawing.draw(&mut DrawCtx::new(
                &mut scene,
                Affine::IDENTITY,
                &mut text,
                &theme,
                PresenceCtx::empty().draw_env(),
            ));
            drawing.mark_drawn();
            scene.encoding().draw_data.clone()
        };
        let start = tilo_clock::time::now();
        let initial = {
            let _frame = tilo_ui_base::motion::pin_frame_at(start);
            drawing.set_shapes(shapes(Ink::Muted));
            let initial = paint(&mut drawing);
            drawing.set_shapes(shapes(Ink::Accent));
            assert_eq!(paint(&mut drawing), initial);
            assert!(drawing.needs_animation_frame());
            initial
        };
        {
            let _frame = tilo_ui_base::motion::pin_frame_at(start + Duration::from_millis(60));
            let midway = paint(&mut drawing);
            assert_ne!(midway, initial);
            drawing.set_shapes(shapes(Ink::Muted));
            assert_eq!(paint(&mut drawing), midway);
        }
        let _frame = tilo_ui_base::motion::pin_frame_at(start + Duration::from_secs(1));
        assert_eq!(paint(&mut drawing), initial);
        assert!(!drawing.needs_animation_frame());
        assert!(!drawing.needs_redraw());
        drawing.motion = Some(EffectiveMotion::new(Motion::default(), true));
        drawing.set_shapes(shapes(Ink::Accent));
        assert_ne!(paint(&mut drawing), initial);
        assert!(!drawing.needs_animation_frame());
    }
}

#[test]
fn a_resize_caption_stays_in_the_window_and_releases_the_pointer() {
    use tilo_ui_base::draw::{DrawCtx, DrawEnv};
    use tilo_ui_base::widget::{Cursor, Widget};
    use vello::Scene;
    use vello::kurbo::Affine;
    use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    let viewport = Rect::new(0., 0., 390., 600.);
    let button = |state| WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state,
        button: MouseButton::Left,
    };
    for (cursor, rect) in [
        (Cursor::ResizeVertical, Rect::new(20., 532., 36., 580.)),
        (Cursor::ResizeVertical, Rect::new(310., 20., 326., 68.)),
        (Cursor::ResizeHorizontal, Rect::new(20., 220., 68., 236.)),
        (Cursor::ResizeHorizontal, Rect::new(322., 80., 370., 96.)),
    ] {
        let mut theme = Theme::dark();
        theme.reduce_motion = true;
        let mut grip = Drawing {
            rect,
            label: Some("Resize".to_owned()),
            cursor: Some(cursor),
            on_drag_end: Some(Box::new(|_, _| {})),
            ..Drawing::default()
        };
        let mut overlay = |grip: &mut Drawing| {
            let mut scene = Scene::new();
            grip.draw_overlay(&mut DrawCtx::new(
                &mut scene,
                Affine::IDENTITY,
                &mut text,
                &theme,
                DrawEnv {
                    viewport: Some(viewport),
                    ..DrawEnv::default()
                },
            ));
            !scene.encoding().draw_tags.is_empty()
        };
        grip.drag.cursor = rect.center();
        assert_eq!(grip.tooltip().as_deref(), Some("Resize"));
        assert!(!overlay(&mut grip));
        grip.gesture(&button(ElementState::Pressed), 1.);
        grip.label = Some("175%".to_owned());
        assert!(grip.tooltip().is_none());
        assert!(overlay(&mut grip));
        let shown = grip.drag.caption.as_ref().unwrap();
        assert_eq!(shown.label, "175%");
        assert_eq!(shown.rect.intersect(viewport), shown.rect);
        assert!(shown.rect.intersect(rect).is_zero_area());
        let before = shown.rect.center();
        let travel = (before - rect.center()).normalize() * 16.;
        grip.drag.cursor += travel;
        assert!(overlay(&mut grip));
        let after = grip.drag.caption.as_ref().unwrap().rect.center();
        assert!((after - before).dot(travel) > 0., "caption stayed behind");
        grip.gesture(&button(ElementState::Released), 1.);
        assert!(!overlay(&mut grip));
        assert!(!grip.needs_animation_frame());
        assert!(!grip.wants_pointer_capture());
    }
}
