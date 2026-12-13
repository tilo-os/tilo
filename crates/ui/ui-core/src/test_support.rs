#![allow(
    dead_code,
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "shared crate-local test harness helpers"
)]

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};

use taffy::{AvailableSpace, NodeId, TaffyTree};
use tilo_process_services::time::{Duration, Instant};
use tilo_ui_base::Theme;
use tilo_ui_base::draw::DrawCtx;
use tilo_ui_base::presence::PresenceCtx;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::widget::Widget;
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use winit::event::{Touch, TouchPhase, WindowEvent};

/// Lay out `widget` inside an explicit `width` × `height` viewport under `theme`.
pub(crate) fn lay_out_in_theme(
    widget: &mut dyn Widget,
    width: f32,
    height: f32,
    theme: &Theme,
) -> (TaffyTree<()>, NodeId) {
    let mut taffy = TaffyTree::<()>::new();
    let mut nodes = HashMap::new();
    let node = widget.build_layout(&mut taffy, theme, &mut nodes);
    tilo_ui_base::widget::solve_test_layout(
        &mut taffy,
        node,
        Some((
            AvailableSpace::Definite(width),
            AvailableSpace::Definite(height),
        )),
    )
    .expect("test widget solves its layout");
    widget.apply_layout(&taffy, node, Point::ZERO);
    (taffy, node)
}

/// Lay out `widget` inside an explicit `width` × `height` viewport under `Theme::dark()`.
pub(crate) fn lay_out_in(
    widget: &mut dyn Widget,
    width: f32,
    height: f32,
) -> (TaffyTree<()>, NodeId) {
    lay_out_in_theme(widget, width, height, &Theme::dark())
}

/// Lay out `widget` inside a flex-column container of size `width` × `height` under `theme`.
pub(crate) fn lay_out_in_column(
    widget: &mut dyn Widget,
    width: f32,
    height: f32,
    theme: &Theme,
) -> (TaffyTree<()>, NodeId) {
    let mut taffy = TaffyTree::<()>::new();
    let mut nodes = HashMap::new();
    let node = widget.build_layout(&mut taffy, theme, &mut nodes);
    let root = taffy
        .new_with_children(
            taffy::Style {
                display: taffy::Display::Flex,
                flex_direction: taffy::FlexDirection::Column,
                size: taffy::Size::from_lengths(width, height),
                ..Default::default()
            },
            &[node],
        )
        .expect("column wrapper node");
    tilo_ui_base::widget::solve_test_layout(
        &mut taffy,
        root,
        Some((
            AvailableSpace::Definite(width),
            AvailableSpace::Definite(height),
        )),
    )
    .expect("test widget solves its column layout");
    widget.apply_layout(&taffy, node, Point::ZERO);
    (taffy, node)
}

/// Lay out `widget` at its intrinsic size under `theme`.
pub(crate) fn lay_out_intrinsic(widget: &mut dyn Widget, theme: &Theme) -> (TaffyTree<()>, NodeId) {
    let mut taffy = TaffyTree::<()>::new();
    let mut nodes = HashMap::new();
    let node = widget.build_layout(&mut taffy, theme, &mut nodes);
    tilo_ui_base::widget::solve_test_layout(&mut taffy, node, None)
        .expect("test widget solves its intrinsic layout");
    widget.apply_layout(&taffy, node, Point::ZERO);
    (taffy, node)
}

/// Lay out `widget` with text measurement inside `width` × `height` under `theme`.
pub(crate) fn lay_out_measured(
    widget: &mut dyn Widget,
    width: f32,
    height: f32,
    theme: &Theme,
) -> (TaffyTree<()>, NodeId) {
    let mut tree = TaffyTree::<()>::new();
    let mut nodes = HashMap::new();
    let mut text = TextRenderer::new();
    let node = widget.build_layout(&mut tree, theme, &mut nodes);
    tree.compute_layout_with_measure(
        node,
        taffy::Size {
            width: AvailableSpace::Definite(width),
            height: AvailableSpace::Definite(height),
        },
        |known, available, id, _, _| {
            nodes
                .get(&id)
                .map(|p| {
                    // SAFETY: `widget` exclusively owns the unchanged tree during measurement.
                    unsafe { (**p).measure(known, available, &mut text) }
                })
                .unwrap_or(taffy::Size::ZERO)
        },
    )
    .expect("test measured layout solves");
    widget.apply_layout(&tree, node, Point::ZERO);
    (tree, node)
}

/// Solve `root` through the full host layout path under `theme`.
pub(crate) fn host_solve_with_theme(root: &mut dyn Widget, width: f32, height: f32, theme: &Theme) {
    let mut tree = TaffyTree::<()>::new();
    let mut nodes: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
    let node = root.build_layout(&mut tree, theme, &mut nodes);
    let mut bindings = tilo_ui_base::widget::bound_nodes::BoundNodeMap::new();
    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    // SAFETY: exact live, exclusively owned widget tree and matching maps.
    unsafe {
        bindings.rebuild(root, &tree, node, &nodes);
        tilo_ui_base::widget::compute_widget_layout(
            &mut tree,
            node,
            taffy::Size {
                width: AvailableSpace::Definite(width),
                height: AvailableSpace::Definite(height),
            },
            &nodes,
            &bindings,
            &mut text,
        )
        .expect("test host layout solves");
    }
    root.apply_layout(&tree, node, Point::ZERO);
}

/// Solve `root` through the full host layout path under `Theme::dark()`.
pub(crate) fn host_solve(root: &mut dyn Widget, width: f32, height: f32) {
    host_solve_with_theme(root, width, height, &Theme::dark());
}

/// Draw `widget` into a fresh `Scene` with a fresh `TextRenderer`.
pub(crate) fn draw_widget(widget: &mut dyn Widget, theme: &Theme) -> Scene {
    let mut text = TextRenderer::new();
    draw_widget_with_text(widget, theme, &mut text)
}

/// Draw `widget` into a fresh `Scene` using the supplied `TextRenderer`.
pub(crate) fn draw_widget_with_text(
    widget: &mut dyn Widget,
    theme: &Theme,
    text: &mut TextRenderer,
) -> Scene {
    let mut scene = Scene::new();
    widget.draw(&mut DrawCtx::new(
        &mut scene,
        Affine::IDENTITY,
        text,
        theme,
        PresenceCtx::empty().draw_env(),
    ));
    scene
}

/// Draw `widget` once and mark it drawn.
pub(crate) fn present_widget(widget: &mut dyn Widget, theme: &Theme) {
    let _ = draw_widget(widget, theme);
    widget.mark_drawn();
}

/// Count the vello draw tags recorded by drawing `widget` under `theme`.
pub(crate) fn draw_tags(widget: &mut dyn Widget, theme: &Theme) -> usize {
    draw_widget(widget, theme).encoding().draw_tags.len()
}

/// Construct a synthetic touch event at `at` with finger `id`.
pub(crate) fn touch_event(id: u64, phase: TouchPhase, at: Point) -> WindowEvent {
    WindowEvent::Touch(Touch {
        device_id: winit::event::DeviceId::dummy(),
        phase,
        location: winit::dpi::PhysicalPosition::new(at.x, at.y),
        force: None,
        id,
    })
}

/// Advance a monotonic test instant by `millis`.
pub(crate) fn ms(t0: Instant, millis: u64) -> Instant {
    t0.checked_add(Duration::from_millis(millis))
        .expect("test instants stay in range")
}

/// A widget paired with the `TaffyTree` and root `NodeId` it was laid out in.
pub(crate) struct Laid<W> {
    pub(crate) widget: W,
    pub(crate) taffy: TaffyTree<()>,
    pub(crate) node: NodeId,
}

impl<W: Widget> Laid<W> {
    pub(crate) fn of(mut widget: W, width: f32, height: f32) -> Self {
        let (taffy, node) = lay_out_in(&mut widget, width, height);
        Self {
            widget,
            taffy,
            node,
        }
    }

    pub(crate) fn send(&mut self, event: &WindowEvent) -> bool {
        tilo_ui_controls::testing::Dispatch::new()
            .layout(&self.taffy, self.node)
            .send(&mut self.widget, event)
            .handled
    }

    pub(crate) fn present(&mut self, theme: &Theme) {
        present_widget(&mut self.widget, theme);
    }
}

impl Laid<Box<dyn Widget>> {
    pub(crate) fn boxed(mut widget: impl Widget + 'static, width: f32, height: f32) -> Self {
        let (taffy, node) = lay_out_in(&mut widget, width, height);
        Self {
            widget: Box::new(widget),
            taffy,
            node,
        }
    }

    pub(crate) fn send_with_doc(&mut self, event: &WindowEvent) {
        let mut doc = automerge::AutoCommit::new();
        tilo_ui_controls::testing::Dispatch::new()
            .doc(&mut doc)
            .layout(&self.taffy, self.node)
            .send(self.widget.as_mut(), event);
    }

    pub(crate) fn update(&mut self) -> bool {
        self.widget.update(&(), &())
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.widget.next_wake_deadline()
    }

    pub(crate) fn serve(&mut self, now: Instant) -> bool {
        self.widget.serve_deadline(now)
    }

    pub(crate) fn drawn_tags_reduced_motion(&mut self) -> usize {
        let mut theme = Theme::dark();
        theme.reduce_motion = true;
        draw_tags(self.widget.as_mut(), &theme)
    }

    pub(crate) fn centre_of<T: 'static>(&self) -> Point {
        fn find<T: 'static>(widget: &dyn Widget) -> Option<Rect> {
            if let Some(any) = widget.as_any()
                && any.is::<T>()
            {
                return Some(widget.get_rect());
            }
            let mut found = None;
            widget.for_each_child(&mut |child| {
                if found.is_none() {
                    found = find::<T>(child);
                }
            });
            found
        }
        find::<T>(self.widget.as_ref())
            .unwrap_or_else(|| panic!("the tree holds no {}", std::any::type_name::<T>()))
            .center()
    }
}

impl<W> Deref for Laid<W> {
    type Target = W;

    fn deref(&self) -> &Self::Target {
        &self.widget
    }
}

impl<W> DerefMut for Laid<W> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.widget
    }
}
