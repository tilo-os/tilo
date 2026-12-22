//! A scroll in a [`VirtualList`] moves its rows without rebuilding them, mounts the rows it brings
//! near in a rebuild the frame's damage describes, and offers the host a copy of the rows that stay
//! on screen: presented over the last frame (copies, then damage) as a window that copies presents
//! it, every frame equals a full render, in dark, light and high contrast, at 100 % and 200 %,
//! scrolling down and back up.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test scenes and pixel tallies: failures are the assertion"
)]
use std::cell::*;
use std::collections::*;
use std::path::*;
use std::rc::*;
use std::sync::atomic::*;
use std::sync::*;
use std::time::*;
use taffy::style_helpers::percent;
use taffy::{Dimension, Size, Style};
use tilo_ui_app::app::driver::Driver;
use tilo_ui_app::headless::*;
use tilo_ui_app::kurbo::*;
use tilo_ui_app::testing::*;
use tilo_ui_app::vello::*;
use tilo_ui_app::widget::*;
use tilo_ui_base::a11y::*;
use tilo_ui_base::component::*;
use tilo_ui_base::i18n::*;
use tilo_ui_base::icons::*;
use tilo_ui_base::interaction::*;
use tilo_ui_base::paint::*;
use tilo_ui_base::presence::*;
use tilo_ui_base::synthetic_input::*;
use tilo_ui_base::text_selection::*;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::*;
use tilo_ui_base::widget::*;
use vello::Scene;
use winit::event::*;
use winit::keyboard::*;

use std::cell::RefCell;
use std::rc::Rc;
use tilo_ui_app::app::{App, AppSurface, SurfaceDamage};
use tilo_ui_base::collection_transition::ListModelChange;
use tilo_ui_base::offscreen::OffscreenRenderer;
use vello::kurbo::RoundedRect;
use winit::event::MouseScrollDelta;

const ROW: f32 = 36.0;

struct Message {
    label: String,
    rect: Rect,
    drawn: bool,
}

impl Widget for Message {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let style = Style {
            size: Size {
                width: percent(1.0_f32),
                height: Dimension::length(ROW),
            },
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    tilo_ui_base::rect_geometry!();

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        if self.label.ends_with('0') || self.label.ends_with('3') || self.label.ends_with('6') {
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                theme.tokens.colors.intent.selection,
                None,
                &RoundedRect::from_rect(self.rect.inset(-3.0), 6.0),
            );
        }
        text.draw_text(
            scene,
            &self.label,
            15.0,
            theme.text_primary,
            transform.pre_translate(vello::kurbo::Vec2::new(
                self.rect.x0 + 12.0,
                self.rect.y0 + 9.0,
            )),
            None,
        );
        self.drawn = true;
    }

    fn name(&self) -> &'static str {
        "Message"
    }

    fn needs_redraw(&self) -> bool {
        !self.drawn
    }

    fn mark_drawn(&mut self) {}
}

fn transcript(theme: &Theme) -> App {
    let model = VecListModel::new((0..400_u32).collect(), |key| *key).unwrap();
    let list = VirtualList::new(model, ROW, |_, _, key| {
        Box::new(Message {
            label: format!("Message {key}: the quick brown fox jumps over the lazy dog"),
            rect: Rect::ZERO,
            drawn: false,
        })
    })
    .with_viewport_height(480.0);
    let mut app = App::new_with_controlled_inputs(tilo_ui_app::state::State::new(), Box::new(list));
    app.set_theme(theme.clone());
    app
}

struct Window {
    scale: f64,
}

impl AppSurface for Window {
    fn scale_factor(&self) -> f64 {
        self.scale
    }
    fn inner_size(&self) -> winit::dpi::PhysicalSize<u32> {
        winit::dpi::PhysicalSize::new(
            (640.0 * self.scale).round() as u32,
            (480.0 * self.scale).round() as u32,
        )
    }
    fn request_redraw(&self) {}
    fn set_cursor(&self, _: winit::window::CursorIcon) {}
}

#[derive(Debug, Default)]
struct Run {
    frames: usize,
    copied_frames: usize,
    repainted: f64,
    whole: usize,
    why: Option<&'static str>,
}

/// The device pixels `rects` cover, each once, in a `size` window.
fn covered(rects: &[Rect], size: winit::dpi::PhysicalSize<u32>) -> f64 {
    let (width, height) = (size.width as usize, size.height as usize);
    let window = Rect::new(0.0, 0.0, width as f64, height as f64);
    let mut cells = vec![false; width * height];
    for rect in rects {
        let rect = rect.intersect(window).expand();
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            continue;
        }
        for y in rect.y0 as usize..rect.y1 as usize {
            cells[y * width + rect.x0 as usize..y * width + rect.x1 as usize].fill(true);
        }
    }
    cells.iter().filter(|cell| **cell).count() as f64
}

fn scroll(theme: &Theme, scale: f64, runs: &[(f64, usize)]) -> Vec<Run> {
    let window = Window { scale };
    let size = window.inner_size();
    let mut app = transcript(theme);
    let background = theme.tokens.colors.surfaces.content;
    let mut damage = SurfaceDamage::copying();
    let mut scene = Scene::new();
    for at in 0..6 {
        if at == 3 {
            app.surface_input(
                &window,
                tilo_ui_base::synthetic_input::cursor_moved(200.0 * scale, 200.0 * scale),
                false,
            );
        }
        scene.reset();
        app.surface_frame_with_damage(&window, &mut scene, &mut damage);
    }
    let _ = damage.take_copying();
    let mut presented = OffscreenRenderer::try_new(size.width, size.height)
        .expect("a scroll's copies are checked on the GPU the toolkit renders with");
    let mut full = OffscreenRenderer::new(size.width, size.height);
    let _ = presented.render(&scene, background);
    let mut done = Vec::new();
    for &(step, frames) in runs {
        let mut run = Run::default();
        for frame in 0..frames {
            app.surface_input(
                &window,
                WindowEvent::MouseWheel {
                    device_id: winit::event::DeviceId::dummy(),
                    delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(
                        0.0,
                        -step * scale,
                    )),
                    phase: winit::event::TouchPhase::Moved,
                },
                false,
            );
            scene.reset();
            app.surface_frame_with_damage(&window, &mut scene, &mut damage);
            run.frames += 1;
            if let Some((copies, rects)) = damage.take_copying() {
                if !copies.is_empty() {
                    run.copied_frames += 1;
                    run.repainted += covered(&rects, size);
                }
                let _ = presented
                    .render_copies_and_damage_gpu_wait(&scene, background, &copies, &rects);
            } else {
                run.whole += 1;
                run.why = run.why.or_else(|| damage.repainted());
                let _ = presented.render(&scene, background);
            }
            if frame % 4 == 3 || frame + 1 == frames {
                let expected = full.render(&scene, background);
                let actual = presented.readback_current();
                let differing = OffscreenRenderer::pixels_differing_beyond_aa(&actual, &expected);
                assert_eq!(
                    differing, 0,
                    "frame {frame} of a {step} px scroll at {scale}x presented {differing} \
                     pixels a full render does not have ({run:?})"
                );
            }
        }
        done.push(run);
    }
    done
}

#[test]
fn only_a_continuing_edge_softens_the_rows_ink() {
    // Half a row is visible at one end. The same selection fills all
    // rows, so the outside ground should show through only at that end.
    for theme in [
        Theme::light(),
        Theme::dark(),
        Theme::light().with_reduce_transparency(true),
        Theme::high_contrast(),
    ] {
        let soften = !theme.reduce_transparency && !theme.colors_are_forced();
        let model = VecListModel::new((0..12_u32).collect(), |key| *key).unwrap();
        let list = VirtualList::new(model, ROW, |_, _, _| {
            Box::new(Message {
                label: "Row 0".into(),
                rect: Rect::ZERO,
                drawn: false,
            })
        })
        .with_viewport_height(162.0);
        let mut window = Driver::for_root(tilo_ui_app::State::new(), list, (240, 162), theme);
        let sample = |window: &Driver| {
            let pixels = window.render_rgba_transparent();
            let alpha = |y: usize| pixels[(y * 240 + 120) * 4 + 3];
            [alpha(5), alpha(80), alpha(156)]
        };
        let [top, middle, bottom] = sample(&window);
        assert!(middle > 0);
        assert_eq!(top, middle);
        assert_eq!(bottom < middle, soften);
        let list = window
            .root_widget_mut()
            .as_any_mut()
            .unwrap()
            .downcast_mut::<VirtualList<VecListModel<u32, u32>>>()
            .unwrap();
        let end = list.max_scroll_offset();
        list.set_scroll_offset(end);
        window.relayout();
        let [top, middle, bottom] = sample(&window);
        assert_eq!(bottom, middle);
        assert_eq!(top < middle, soften);
    }
}

#[test]
fn scrolling_a_virtual_list_copies_the_rows_and_matches_a_full_render() {
    for (name, theme, scale) in [("dark", Theme::dark(), 1.0), ("light", Theme::light(), 2.0)] {
        let runs = scroll(&theme, scale, &[(40.0, 16), (-24.0, 8)]);
        eprintln!("virtual list {name} {scale}x: {runs:?}");
        let window = 640.0 * 480.0 * scale * scale;
        for run in &runs {
            assert_eq!(run.whole, 0, "{name} {scale}x: {run:?}");
            assert!(
                run.copied_frames * 4 >= run.frames * 3,
                "{name} {scale}x: most frames copy ({run:?})"
            );
            let per_frame = run.repainted / run.copied_frames.max(1) as f64;
            assert!(
                per_frame < window * 0.3,
                "{name} {scale}x: a frame that copies repaints the exposed strip and the \
                     bar ({per_frame} of {window} px, {run:?})"
            );
        }
    }
}

struct Arriving {
    groups: Rc<RefCell<Vec<Option<RowGroup>>>>,
    changes: Rc<RefCell<Vec<ListModelChange<u64>>>>,
}

impl ListModel for Arriving {
    type Key = u64;

    fn len(&self) -> usize {
        self.groups.borrow().len()
    }

    fn key_at(&self, index: usize) -> Option<u64> {
        (index < self.len()).then_some(index as u64)
    }

    fn index_of(&self, key: &u64) -> Option<usize> {
        let index = usize::try_from(*key).ok()?;
        (index < self.len()).then_some(index)
    }

    fn group_at(&self, index: usize) -> Option<RowGroup> {
        self.groups.borrow().get(index).cloned().flatten()
    }

    fn discloses(&self) -> bool {
        true
    }

    fn poll_changes(&mut self) -> Vec<ListModelChange<u64>> {
        std::mem::take(&mut *self.changes.borrow_mut())
    }

    fn needs_poll(&self) -> bool {
        !self.changes.borrow().is_empty()
    }
}

#[test]
fn a_heading_that_changes_as_a_row_arrives_leaves_nothing_behind() {
    arrives_and_matches("Today", None);
    arrives_and_matches("Overdue", None);
    arrives_and_matches("Today", Some(1));
}

fn arrives_and_matches(first: &str, counted: Option<usize>) {
    let theme = Theme::light();
    let window = Window { scale: 1.0 };
    let size = window.inner_size();
    let today = || Some(RowGroup::heading("Today".to_owned()));
    let groups = Rc::new(RefCell::new(vec![
        Some(RowGroup::heading(first.to_owned())),
        None,
    ]));
    let changes = Rc::new(RefCell::new(Vec::new()));
    let model = Arriving {
        groups: Rc::clone(&groups),
        changes: Rc::clone(&changes),
    };
    let list = VirtualList::new(model, ROW, |_, _, key| {
        Box::new(Message {
            label: format!("Task {key}"),
            rect: Rect::ZERO,
            drawn: false,
        })
    })
    .in_view("Today", Some(counted.unwrap_or(2)))
    .with_viewport_height(480.0);
    let mut app = App::new_with_controlled_inputs(tilo_ui_app::state::State::new(), Box::new(list));
    app.set_theme(theme.clone());
    let background = theme.tokens.colors.surfaces.content;
    let mut damage = SurfaceDamage::copying();
    let mut scene = Scene::new();
    for _ in 0..6 {
        scene.reset();
        app.surface_frame_with_damage(&window, &mut scene, &mut damage);
    }
    let _ = damage.take_copying();
    let mut presented = OffscreenRenderer::try_new(size.width, size.height)
        .expect("the frames are checked on the GPU the toolkit renders with");
    let mut full = OffscreenRenderer::new(size.width, size.height);
    let _ = presented.render(&scene, background);
    groups.borrow_mut()[1] = today();
    changes
        .borrow_mut()
        .push(ListModelChange::RowsChanged { keys: vec![1] });
    for frame in 0..8 {
        if frame == 4 && counted.is_some() {
            app.root_widget_mut()
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<VirtualList<Arriving>>())
                .expect("the list")
                .set_view_title(Some("Today".to_owned()), Some(2));
        }
        scene.reset();
        app.surface_frame_with_damage(&window, &mut scene, &mut damage);
        match damage.take_copying() {
            Some((copies, rects)) => {
                let _ = presented
                    .render_copies_and_damage_gpu_wait(&scene, background, &copies, &rects);
            }
            None => {
                let _ = presented.render(&scene, background);
            }
        }
        let expected = full.render(&scene, background);
        let actual = presented.readback_current();
        let differing = OffscreenRenderer::pixels_differing_beyond_aa(&actual, &expected);
        assert_eq!(
            differing, 0,
            "frame {frame} after the row arrived under {first} ({counted:?}) presented {differing} pixels a \
             full render does not have"
        );
    }
    let list = app
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<VirtualList<Arriving>>())
        .expect("the list");
    let headings = list.test_group_headings();
    let first_row = list.test_row_box(0).expect("the first row is placed");
    if first == "Today" {
        assert!(
            headings.is_empty(),
            "the title says the rows' one group: no heading stands over them ({headings:?})"
        );
        assert!(
            (first_row.height() - f64::from(ROW)).abs() < 0.5,
            "the first row takes its own height, the band's area gone: {first_row:?}"
        );
    } else {
        assert_eq!(
            headings,
            ["Overdue".to_owned(), "Today".to_owned()],
            "two groups keep their headings"
        );
    }
}
