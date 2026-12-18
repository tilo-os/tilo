//! A single focus surface for a draft and its actions. The row still owns
//! layout, hit testing and the transitions when Send and Stop trade places.

use super::{Decorator, HashMap, RichInput, Theme, Widget};
use tilo_ui_base::motion::{Thumb, frame_now, unit_opacity};
use tilo_ui_base::surface;
use tilo_ui_base::tokens::{MotionSource, Rhythm};
use tilo_ui_base::widget::DrawChild;
use ui::widget::arrange::{Align, Row};
use vello::kurbo::{Rect, RoundedRect, Stroke};

#[tilo_ui_base::component::not_a_component(
    layout,
    "the `row` grouping a submitting `ui.RichInput` with its `ui.Button` actions"
)]
pub struct ComposerRow {
    row: Row,
    focus: Thumb,
    pending: bool,
    painted: Option<Rect>,
    shadow: Option<tilo_ui_base::tokens::Shadow>,
}

impl ComposerRow {
    #[must_use]
    pub fn new(row: Row) -> Self {
        Self {
            row: row
                .padding(Rhythm::Related)
                .gap(Rhythm::Tight)
                .align(Align::End),
            focus: Thumb::default(),
            pending: false,
            painted: None,
            shadow: None,
        }
    }

    /// Reconcile the actions in place without replacing the focused draft.
    pub fn row_mut(&mut self) -> &mut Row {
        &mut self.row
    }

    fn focused(&self) -> bool {
        let mut focused = false;
        self.row.for_each_child(&mut |child| {
            focused |=
                child.is_focused() && child.as_any().is_some_and(|any| any.is::<RichInput>());
        });
        focused
    }

    fn bounds(&self) -> Rect {
        let rect = self.row.get_rect();
        self.shadow
            .as_ref()
            .and_then(|shadow| surface::shadow_bounds(rect, shadow))
            .map_or(rect, |bounds| bounds.union(rect))
    }
}

impl Decorator for ComposerRow {
    type Inner = Row;

    fn inner(&self) -> &Row {
        &self.row
    }
    fn inner_mut(&mut self) -> &mut Row {
        &mut self.row
    }

    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        self.shadow = Some(theme.tokens.elevation.contact);
        for child in self.row.children_mut() {
            if let Some(input) = child
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<RichInput>())
            {
                input.line.inner_mut().set_grouped_chrome(true);
            }
        }
        self.row.build_layout(taffy, theme, node_map)
    }

    fn paint_bounds(&self) -> Rect {
        self.row.paint_bounds().union(self.bounds())
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        self.row.collect_damage(regions);
        let bounds = self.bounds();
        if self.painted != Some(bounds) {
            regions.extend(self.painted);
            regions.push(bounds);
        } else if self.pending || self.focused() != (self.focus.target() > 0.0) {
            regions.push(bounds);
        }
    }

    fn needs_animation_frame(&self) -> bool {
        self.pending || self.row.needs_animation_frame()
    }

    fn needs_redraw(&self) -> bool {
        self.pending || self.row.needs_redraw() || self.focused() != (self.focus.target() > 0.0)
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        let (scene, transform, text, theme, env) = ctx.parts();
        let rect = self.row.get_rect();
        self.painted = Some(self.bounds());
        let radius = f64::from(theme.tokens.radii.panel).min(rect.height() * 0.5);
        let colors = &theme.tokens.colors;
        let now = frame_now();
        let target = if self.focused() { 1.0 } else { 0.0 };
        let contrast = theme.colors_are_forced() || colors.palette.high_contrast;
        if contrast || theme.motion().reduced() {
            self.focus.snap(target);
        } else if (self.focus.target() - target).abs() > f64::EPSILON {
            self.focus
                .go(target, theme.motion(), MotionSource::Pointer, now);
        }
        self.pending = self.focus.is_moving(now);
        if !contrast {
            surface::shadow(
                scene,
                transform,
                rect,
                radius,
                &theme.tokens.elevation.contact,
            );
        }
        surface::card(scene, transform, rect, radius, colors.surfaces.raised);
        let level = unit_opacity(self.focus.get(now));
        if level > 0.0 {
            let width = surface::selected_edge_width(theme);
            let inset = width / 2.0;
            scene.stroke(
                &Stroke::new(width),
                transform,
                colors.border_focus.multiply_alpha(level),
                None,
                &RoundedRect::from_rect(rect.inset(-inset), (radius - inset).max(0.0)),
            );
        }
        self.row.draw_child(scene, transform, text, theme, &env);
    }
}
