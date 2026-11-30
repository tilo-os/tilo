//! A long list on a phone-sized window, thrown by one fast swipe: the rows are still there
//! afterwards, and every frame the host presents over the last equals a full render.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a screenshot fixture: a failure is the assertion"
)]

use super::*;
use crate::app::{AppSurface, SurfaceDamage};
use crate::widget::{Column, Element, ListRow, Scrollable, Section, VecListModel, VirtualList};
use tilo_process_services::time::testing::with_monotonic_time;
use tilo_ui_base::offscreen::OffscreenRenderer;
use winit::event::{MouseScrollDelta, TouchPhase};

/// A phone's window, in logical pixels.
const WIDTH: f64 = 412.0;
const HEIGHT: f64 = 915.0;
/// The rows the phone's app list holds.
const ROWS: usize = 40;
/// The swipe: this far, then the finger lifts.
const SWIPE: f64 = 1100.0;
/// A frame every 1/120 s.
const FRAME_NS: u64 = 8_333_333;
/// How many frames the glide after the lift is followed.
const GLIDE_FRAMES: usize = 120;

#[derive(Clone, Copy)]
struct Window {
    scale: f64,
}

impl AppSurface for Window {
    fn scale_factor(&self) -> f64 {
        self.scale
    }
    fn inner_size(&self) -> winit::dpi::PhysicalSize<u32> {
        winit::dpi::PhysicalSize::new(
            (WIDTH * self.scale).round() as u32,
            (HEIGHT * self.scale).round() as u32,
        )
    }
    fn request_redraw(&self) {}
    fn set_cursor(&self, _: winit::window::CursorIcon) {}
}

fn wheel(dy: f64, phase: TouchPhase) -> WindowEvent {
    WindowEvent::MouseWheel {
        device_id: winit::event::DeviceId::dummy(),
        delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, dy)),
        phase,
    }
}

/// The phone's page: a scroller holding a column of rows, more than a screen holds.
fn apps_page(kind: u8) -> Box<dyn Widget> {
    match kind {
        0 => {
            let mut column = Column::new().with_intrinsic_height();
            for row in 0..ROWS {
                column = column.push(Box::new(ListRow::new(
                    format!("app-{row}"),
                    format!("App {row}"),
                )));
            }
            Box::new(Scrollable::new_vertical().with_child(Box::new(column)))
        }
        1 => {
            let mut rows: Vec<Element> = Vec::new();
            for row in 0..ROWS {
                rows.push(Box::new(ListRow::new(
                    format!("app-{row}"),
                    format!("App {row}"),
                )));
            }
            let column = Column::new()
                .with_intrinsic_height()
                .push(Box::new(Section::titled("Apps", rows)));
            Box::new(Scrollable::new_vertical().with_child(Box::new(column)))
        }
        _ => {
            let count = if kind == 3 { 200 } else { ROWS };
            let model = VecListModel::new((0..count).collect::<Vec<_>>(), |key| *key).unwrap();
            Box::new(
                VirtualList::new(model, 56.0, |_, index, _| {
                    Box::new(ListRow::new(format!("app-{index}"), format!("App {index}")))
                        as Box<dyn Widget>
                })
                .filling(),
            )
        }
    }
}

/// An app showing `root`, laid out and drawn until it rests, the pointer over its middle.
fn shown(root: Box<dyn Widget>, window: Window) -> (App, Scene, SurfaceDamage) {
    let mut app = App::new_with_controlled_inputs(crate::state::State::new(), root);
    app.set_theme(Theme::dark());
    let mut damage = SurfaceDamage::copying().drawing_only_damage();
    let mut scene = Scene::new();
    for at in 0..6 {
        if at == 2 {
            app.surface_input(
                &window,
                tilo_ui_base::synthetic_input::cursor_moved(
                    WIDTH * window.scale / 2.0,
                    HEIGHT * window.scale / 2.0,
                ),
                false,
            );
        }
        scene.reset();
        app.surface_frame_with_damage(&window, &mut scene, &mut damage);
    }
    let _ = damage.take_copying();
    (app, scene, damage)
}

/// How far the page scrolled, in logical pixels.
fn scrolled_by(app: &App, kind: u8) -> f64 {
    if kind >= 2 {
        // A virtual list's rows stand at their own places: the row mounted highest shows how
        // far its place passed above the view.
        rows_shown(app)
            .iter()
            .map(|(index, top)| *index as f64 * 56.0 - top)
            .fold(0.0, f64::max)
    } else {
        app.root_widget
            .as_ref()
            .as_any()
            .and_then(|any| any.downcast_ref::<Scrollable>())
            .map_or(0.0, |scroller| f64::from(scroller.offset_y()))
    }
}

/// The top of every row the list lays out, by its place in the column.
fn rows_shown(app: &App) -> Vec<(usize, f64)> {
    let mut rows = Vec::new();
    fn walk(widget: &dyn Widget, rows: &mut Vec<(usize, f64)>) {
        if widget.name() == "ListRow" {
            if let Some(index) =
                widget
                    .accessibility()
                    .and_then(|node| node.name)
                    .and_then(|name| {
                        name.strip_prefix("App ")
                            .and_then(|n| n.parse::<usize>().ok())
                    })
            {
                rows.push((index, widget.get_rect().y0));
            }
        }
        widget.for_each_child(&mut |child| walk(child, rows));
    }
    walk(app.root_widget.as_ref(), &mut rows);
    rows
}

/// What a scenario showed: the offset the page came to, the rows still laid out, and how many
/// pixels the presented page differs from a full render of the last frame.
#[derive(Debug)]
struct Ran {
    scrolled: f64,
    rows: usize,
    differing: usize,
}

fn run(scale: f64, moves: usize, stalled_ns: u64, kind: u8) -> Ran {
    let window = Window { scale };
    let (mut app, mut scene, mut damage) = shown(apps_page(kind), window);
    let theme = Theme::dark();
    let ground = theme.tokens.colors.surfaces.content;
    let size = window.inner_size();
    let size = (size.width, size.height);
    let mut presented = OffscreenRenderer::try_new(size.0, size.1)
        .expect("a host's copies are checked on the GPU the toolkit renders with");
    let mut full = OffscreenRenderer::new(size.0, size.1);
    let _ = presented.render(&scene, ground);
    let start = tilo_process_services::time::now();
    let at = |frame: u64| start + std::time::Duration::from_nanos(frame * FRAME_NS);
    let mut tick = 0_u64;
    // The swipe: `SWIPE` logical pixels in `moves` moves, the finger then lifting.
    for _ in 0..moves {
        tick += 1;
        with_monotonic_time(at(tick), || {
            app.surface_input(
                &window,
                wheel(-SWIPE * scale / moves as f64, TouchPhase::Moved),
                false,
            );
            scene.reset();
            app.surface_frame_with_damage(&window, &mut scene, &mut damage);
        });
        let _ = damage.take_copying();
    }
    tick += 1;
    with_monotonic_time(at(tick), || {
        app.surface_input(&window, wheel(0.0, TouchPhase::Ended), false);
    });
    if stalled_ns > 0 {
        tick += stalled_ns / FRAME_NS;
    }
    for _ in 0..GLIDE_FRAMES {
        tick += 1;
        with_monotonic_time(at(tick), || {
            scene.reset();
            app.surface_frame_with_damage(&window, &mut scene, &mut damage);
        });
        if let Some((copies, pending)) = damage.take_copying() {
            let _ = presented.render_copies_and_damage_gpu_wait(&scene, ground, &copies, &pending);
        } else {
            let _ = presented.render(&scene, ground);
        }
    }
    let expected = full.render(&scene, ground);
    let actual = presented.readback_current();
    Ran {
        scrolled: scrolled_by(&app, kind),
        rows: rows_shown(&app).len(),
        differing: OffscreenRenderer::pixels_differing_beyond_aa(&actual, &expected),
    }
}

/// The phone's own pixels per logical pixel.
const PHONE_SCALE: f64 = 2.625;

#[test]
fn a_fast_swipe_on_a_phones_list_leaves_its_rows() {
    // A stalled frame after the lift makes the glide take one long step, the step that runs
    // past the list's end and stretches its band.
    for (label, scale, moves, stalled_ns, kind) in [
        ("column", PHONE_SCALE, 10, 0, 0),
        ("section", PHONE_SCALE, 10, 0, 1),
        ("virtual list", PHONE_SCALE, 10, 0, 2),
        ("virtual list, one jump", PHONE_SCALE, 1, 0, 2),
        ("virtual list at 1x", 1.0, 10, 0, 2),
        (
            "virtual list, a stalled frame",
            PHONE_SCALE,
            10,
            300_000_000,
            2,
        ),
        (
            "tall virtual list, a stalled frame",
            PHONE_SCALE,
            10,
            300_000_000,
            3,
        ),
    ] {
        let ran = run(scale, moves, stalled_ns, kind);
        assert!(
            ran.scrolled > HEIGHT / 2.0,
            "{label}: the swipe scrolled the page: {ran:?}"
        );
        assert!(
            ran.rows > 0,
            "{label}: the list still lays its rows out: {ran:?}"
        );
        assert_eq!(
            ran.differing, 0,
            "{label}: the presented page differs from a full render after the swipe: {ran:?}"
        );
    }
}
