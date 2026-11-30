#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::panic,
    clippy::unreachable,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "in a test these are the assertion, not a hazard; pixel probes round f64 rects to u32"
)]

use crate::support::render::write_png;
use std::collections::HashMap;
use tilo_ui_base::widget::TaffyTreeExt;

use taffy::{AvailableSpace, Style};
use taffy::{NodeId, Size, TaffyTree};
use tilo_ui_choosers::permission_prompt;

use tilo_ui_app::{widget::ModalDialog, widget::Popover, widget::PopoverSide, widget::Text};
use tilo_ui_base::TextRole;
use tilo_ui_base::offscreen::OffscreenRenderer;
use tilo_ui_base::overlay::FocusTrap;
use tilo_ui_base::presence::PresenceCtx;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;
use tilo_ui_choosers::{PROMPT_HEIGHT, PermissionPrompt};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, Vec2};
use vello::peniko::Color;

#[test]
fn focus_trap_cycles_only_within_members() {
    // Motion reads at its end: this test checks the resting frame.
    let _settled = tilo_ui_base::motion::testing::settled();
    let trap = FocusTrap::new(vec![1, 2, 3]);
    assert_eq!(trap.next_from(1), Some(2));
    assert_eq!(trap.next_from(3), Some(1));
    assert_eq!(trap.prev_from(1), Some(3));
}

// ---------------------------------------------------------------------------
// Rest edges of the two overlay Panels (HIG §9.5), rendered at 1× on the dark
// and the light preset. A Panel's edge is derived against the ground and has
// to visibly move against the panel's own fill; the declared `border_standard`
// both used to stroke sat within rounding distance of `raised` on the dark
// preset and read as no edge at all. `TILO_UI_SCREENSHOT_DIR` dumps
// `modal_dialog_{dark,light}.png` and `popover_{dark,light}.png`.
// ---------------------------------------------------------------------------

// Both axes must fit a shell panel. Short landscape windows intentionally
// present full-window sheets, which have no floating panel edge.
const CANVAS_W: u32 = 960;
const CANVAS_H: u32 = 720;

fn luminance_of(px: (u8, u8, u8, u8)) -> f64 {
    tilo_ui_base::a11y::relative_luminance(Color::from_rgba8(px.0, px.1, px.2, px.3))
}

/// The edge pixel one step inside `panel`'s left side, mid-height, against
/// the fill six pixels further in — clear of the corner radius and of any
/// title text.
fn assert_edge_registers(rgba: &[u8], panel: Rect, name: &str, surface: &str) {
    let y = panel.center().y.round() as u32;
    let x_edge = panel.x0.round() as u32;
    let edge = OffscreenRenderer::sample(rgba, CANVAS_W, x_edge, y);
    let inside = OffscreenRenderer::sample(rgba, CANVAS_W, x_edge.saturating_add(6), y);
    assert_eq!(edge.3, 0xff, "{surface}/{name}: edge pixel is opaque");
    assert_eq!(inside.3, 0xff, "{surface}/{name}: fill pixel is opaque");
    let delta = (luminance_of(edge) - luminance_of(inside)).abs();
    eprintln!("{surface}/{name}: edge {edge:?} vs fill {inside:?} → Δlum={delta:.4}");
    assert!(
        delta >= tilo_ui_base::tokens::colors::FLOATING_EDGE_MIN_DELTA,
        "{surface}/{name}: edge {edge:?} does not register against fill {inside:?} \
         (Δlum={delta:.4} < {})",
        tilo_ui_base::tokens::colors::FLOATING_EDGE_MIN_DELTA
    );
}

fn themes() -> [(&'static str, Theme); 2] {
    [("dark", Theme::dark()), ("light", Theme::light())]
}

/// A fixed-size popover body that paints one label. `Popover` sizes
/// its panel from `Widget::measure`, and the bare taffy pass used here has
/// no text measure, so a `Text` alone would collapse the panel around its
/// glyphs.
struct FixedContent {
    rect: Rect,
    size: taffy::Size<f32>,
    label: &'static str,
}

impl FixedContent {
    fn new(w: f32, h: f32, label: &'static str) -> Self {
        Self {
            rect: Rect::ZERO,
            size: taffy::Size {
                width: w,
                height: h,
            },
            label,
        }
    }
}

impl Widget for FixedContent {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let style = Style {
            size: Size::from_lengths(self.size.width, self.size.height),
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        _known: taffy::Size<Option<f32>>,
        _available: taffy::Size<AvailableSpace>,
        _text_renderer: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        self.size
    }

    fn apply_layout(&mut self, _taffy: &TaffyTree<()>, _node: NodeId, origin: Point) {
        self.rect = Rect::new(
            origin.x,
            origin.y,
            origin.x + f64::from(self.size.width),
            origin.y + f64::from(self.size.height),
        );
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        let style = theme.text(TextRole::Caption);
        let (_, h) = text_renderer.measure_style(self.label, None, &style);
        let y = self.rect.y0 + (self.rect.height() - f64::from(h)) / 2.0;
        text_renderer.draw_style(
            scene,
            self.label,
            theme.tokens.colors.text_primary,
            transform.pre_translate(Vec2::new(self.rect.x0, y)),
            None,
            &style,
        );
    }

    fn name(&self) -> &'static str {
        "FixedContent"
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }
}

fn lay_out(widget: &mut dyn Widget, theme: &Theme) {
    let mut taffy: TaffyTree<()> = TaffyTree::new();
    let mut map: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
    let node = widget.build_layout(&mut taffy, theme, &mut map);
    tilo_ui_base::widget::solve_test_layout(&mut taffy, node, None).unwrap();
    widget.apply_layout(&taffy, node, Point::ZERO);
}

#[test]
fn overlay_panels_register_their_edge_in_both_themes() {
    // Motion reads at its end: this test checks the resting frame.
    let _settled = tilo_ui_base::motion::testing::settled();
    {
        let viewport = Rect::new(0.0, 0.0, f64::from(CANVAS_W), f64::from(CANVAS_H));
        for (name, theme) in themes() {
            let mut dialog = ModalDialog::new(
                "Discard changes?",
                Text::new("Your edits to the shared page will be lost."),
            )
            .open(true);
            let mut tr = TextRenderer::new();
            let mut renderer = OffscreenRenderer::new(CANVAS_W, CANVAS_H);
            let mut scene = Scene::new();
            let presence = PresenceCtx::default();
            let previous = presence.push_viewport(viewport);
            dialog.draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                &mut scene,
                Affine::IDENTITY,
                &mut tr,
                &theme,
                presence.draw_env(),
            ));
            presence.pop_viewport(previous);
            let panel = dialog.get_rect();
            assert!(panel.width() > 100.0, "{name}: dialog laid out ({panel:?})");
            let rgba = renderer.render(&scene, theme.tokens.colors.surfaces.content);
            write_png(&format!("modal_dialog_{name}"), CANVAS_W, CANVAS_H, &rgba);
            assert_edge_registers(&rgba, panel, name, "modal-dialog");
        }
    }

    {
        let viewport = Rect::new(0.0, 0.0, f64::from(CANVAS_W), f64::from(CANVAS_H));
        let anchor = Rect::new(240.0, 60.0, 400.0, 92.0);
        for (name, theme) in themes() {
            let content = FixedContent::new(200.0, 40.0, "Shared with 3 members");
            let mut popover = Popover::with_content(content)
                .anchored(anchor)
                .side(PopoverSide::Below)
                .open(true)
                .with_viewport(viewport);
            lay_out(&mut popover, &theme);
            let mut tr = TextRenderer::new();
            let mut renderer = OffscreenRenderer::new(CANVAS_W, CANVAS_H);
            let mut scene = Scene::new();
            let presence = PresenceCtx::default();
            popover.draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                &mut scene,
                Affine::IDENTITY,
                &mut tr,
                &theme,
                presence.draw_env(),
            ));
            let panel = popover.get_rect();
            assert!(panel.width() > 40.0, "{name}: popover laid out ({panel:?})");
            let rgba = renderer.render(&scene, theme.tokens.colors.surfaces.content);
            write_png(&format!("popover_{name}"), CANVAS_W, CANVAS_H, &rgba);
            assert_edge_registers(&rgba, panel, name, "popover");
        }
    }

    // The permission prompt is a Panel too (HIG §9.5): its edge derives against
    // the ground and has to register against the prompt's `surfaces.overlay`
    // fill in both themes. `TILO_UI_SCREENSHOT_DIR` dumps
    // `permission_prompt_{dark,light}.png`.
    {
        // Wide enough for the label and both consent buttons; the height is the
        // prompt's own fixed band so the probe lands on its centre line.
        let panel = Rect::new(20.0, 40.0, 620.0, 40.0 + PROMPT_HEIGHT);
        for (name, theme) in themes() {
            let mut prompt = PermissionPrompt::new(
                "org.tilo.Photos".to_string(),
                "read your Pictures folder".to_string(),
                true,
            );
            prompt.set_rect(panel);
            let mut tr = TextRenderer::new();
            let mut renderer = OffscreenRenderer::new(CANVAS_W, CANVAS_H);
            let mut scene = Scene::new();
            let presence = PresenceCtx::default();
            prompt.draw(&mut tilo_ui_base::draw::DrawCtx::new(
                &mut scene,
                Affine::IDENTITY,
                &mut tr,
                &theme,
                presence.draw_env(),
            ));
            let rgba = renderer.render(&scene, theme.tokens.colors.surfaces.content);
            write_png(
                &format!("permission_prompt_{name}"),
                CANVAS_W,
                CANVAS_H,
                &rgba,
            );
            assert_edge_registers(&rgba, prompt.get_rect(), name, "permission-prompt");
        }
    }
}
