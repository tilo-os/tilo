//! A single focus surface for a draft and its actions. The row still owns
//! layout, hit testing and the transitions when Send and Stop trade places.

use super::{Decorator, HashMap, RichInput, Theme, Widget};
use tilo_ui_base::motion::{Thumb, frame_now, unit_opacity};
use tilo_ui_base::surface;
use tilo_ui_base::tokens::colors::mix8;
use tilo_ui_base::tokens::{MotionSource, Rhythm};
use tilo_ui_base::widget::DrawChild;
use ui::widget::arrange::{Align, Row, Stack};
use vello::kurbo::{Rect, RoundedRect, Stroke};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Chrome {
    Row,
    WithTools,
    Embedded,
}

#[tilo_ui_base::component::not_a_component(
    layout,
    "the `row` grouping a submitting `ui.RichInput` with its `ui.Button` actions"
)]
pub struct ComposerRow {
    row: Row,
    chrome: Chrome,
    focus: Thumb,
    pending: bool,
    painted: Option<Rect>,
    shadow: Option<tilo_ui_base::tokens::Shadow>,
}

impl ComposerRow {
    #[must_use]
    pub fn new(row: Row) -> Self {
        Self::surface(row.gap(Rhythm::Tight).align(Align::End), Chrome::Row)
    }

    /// A column with the draft row above its tool strip. Both rows keep their
    /// own hit targets and layout while the column paints the shared edge.
    #[must_use]
    pub fn with_tools(stack: Stack) -> Self {
        Self::surface(stack.gap(Rhythm::Tight), Chrome::WithTools)
    }

    fn surface(row: Row, chrome: Chrome) -> Self {
        Self {
            row: row.padding(if chrome == Chrome::Row {
                Rhythm::Tight
            } else {
                Rhythm::Related
            }),
            chrome,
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
        // Follow single-child view calls down to the input row. Do not
        // visit the tool strip or its menus on each keystroke.
        fn in_draft(node: &dyn Widget, through_stack: bool) -> bool {
            let mut focused = false;
            let mut first = true;
            node.for_each_child(&mut |child| {
                if through_stack && first {
                    let kind = child.as_any();
                    focused = if kind.is_some_and(|any| any.is::<RichInput>()) {
                        child.is_focused()
                    } else {
                        in_draft(child, !kind.is_some_and(|any| any.is::<ComposerRow>()))
                    };
                    first = false;
                } else if !through_stack && child.is_focused() {
                    focused |= child.as_any().is_some_and(|any| any.is::<RichInput>());
                }
            });
            focused
        }
        self.chrome != Chrome::Embedded && in_draft(&self.row, self.chrome == Chrome::WithTools)
    }

    /// Reconciliation can replace just the first row. Reconnect it to the
    /// surrounding surface before laying it out, including through view calls.
    fn embed_draft(&mut self) {
        let mut first = self.row.child_mut(0);
        while let Some(child) = first {
            let Some(any) = child.as_any_mut() else { break };
            if let Some(input) = any.downcast_mut::<RichInput>() {
                input.line.inner_mut().set_grouped_chrome(true);
                break;
            }
            if let Some(draft) = any.downcast_mut::<Self>() {
                // The outer column already owns the inset. Keep the same
                // row, input and pending action transitions across edits.
                if draft.chrome != Chrome::Embedded {
                    let row = std::mem::replace(&mut draft.row, Row::row());
                    draft.row = row.padding(Rhythm::None);
                    draft.chrome = Chrome::Embedded;
                }
                break;
            }
            first = any
                .downcast_mut::<Stack>()
                .and_then(|stack| stack.child_mut(0));
        }
    }

    // Conditional Send and Stop can be inside transparent fragments.
    // Walk the row in order, leaving leading attachments unstyled.
    fn group_draft(row: &mut Row, after_input: &mut bool) {
        for index in 0..row.len() {
            let Some(any) = row.child_mut(index).and_then(|child| child.as_any_mut()) else {
                continue;
            };
            if let Some(input) = any.downcast_mut::<RichInput>() {
                input.line.inner_mut().set_grouped_chrome(true);
                *after_input = true;
            } else if let Some(fragment) = any.downcast_mut::<Stack>() {
                Self::group_draft(fragment, after_input);
            } else if *after_input
                && let Some(button) = any.downcast_mut::<tilo_ui_controls::widget::Button>()
            {
                button.set_composer_action();
            }
        }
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
        if self.chrome == Chrome::WithTools {
            self.embed_draft();
        }
        self.shadow = match self.chrome {
            Chrome::Embedded | Chrome::Row => None,
            Chrome::WithTools => Some(theme.tokens.elevation.window.with_alpha_scaled(0.45)),
        };
        if self.chrome == Chrome::WithTools {
            return self.row.build_layout(taffy, theme, node_map);
        }
        Self::group_draft(&mut self.row, &mut false);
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
        self.painted = Some(self.bounds());
        if self.chrome == Chrome::Embedded {
            self.row.draw_child(scene, transform, text, theme, &env);
            return;
        }
        let rect = self.row.get_rect();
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
        let level = unit_opacity(self.focus.get(now));
        let mut fill = colors.surfaces.raised;
        if !contrast {
            if let Some(shadow) = &self.shadow {
                surface::shadow(scene, transform, rect, radius, shadow);
            }
            // A writing surface sits closer to the page than the controls
            // on it. Bring it gently toward the page as the caret enters.
            fill = mix8(colors.surfaces.content, fill, 0.44 - 0.12 * level);
        }
        surface::card(scene, transform, rect, radius, fill);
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
