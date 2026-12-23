//! `IconWidget` — a leaf that paints one themed vector glyph from the shared
//! [`tilo_ui_base::icons::Icon`] set, at one of the theme's icon sizes ([`IconSize`]).

use std::collections::HashMap;
use taffy::{NodeId, Size, Style, TaffyTree};
use vello::kurbo::Rect;
use vello::peniko::Color;

use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{icons::Icon, icons::LUCIDE_DEFAULT_STROKE_PX};

#[path = "icon_component.rs"]
mod component;
pub use component::IconProps;

pub(crate) fn paint_app_tile(
    scene: &mut vello::Scene,
    transform: vello::kurbo::Affine,
    rect: Rect,
    theme: &Theme,
    icon: Icon,
    ink: Color,
    (day, minute): (i64, Option<i64>),
) {
    use tilo_ui_base::icons::tile;
    tile::background(scene, transform, rect, theme, icon.name(), 0.0);
    if !tile::paint_with_time(scene, transform, rect, icon, day, minute) {
        icon.draw(scene, transform, rect.inset(-rect.width() * 0.24), ink);
    }
}

/// Provider artwork stays the same from a choice row to its heading.
pub(crate) fn mark_ink(icon: Icon, theme: &Theme) -> Color {
    if let Some([r, g, b]) = icon.provider_ink(theme) {
        return Color::from_rgb8(r, g, b);
    }
    theme.text_primary
}

/// A status already applied to an item. Keep its silhouette the same when
/// switching between the item's list row and media card.
pub(crate) fn paint_status_mark(
    ctx: &mut tilo_ui_base::paint::PaintCtx<'_>,
    icon: Icon,
    rect: Rect,
    ink: Color,
) {
    match icon {
        Icon::Star | Icon::Pin => icon.draw_filled(ctx.scene, ctx.transform, rect, ink),
        _ => icon.draw(ctx.scene, ctx.transform, rect, ink),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tint {
    Primary,
    Dim,
    Accent,
    Tone(tilo_ui_base::widget::Tone),
    Fixed(Color),
}

/// A glyph sized for a caption, control, title or thumbnail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconSize {
    Small,
    #[default]
    Regular,
    Large,
    /// A file without a thumbnail. Twice the title glyph, with room for detail.
    Preview,
    /// A large thumbnail in a zoomed grid, three times the title glyph.
    Thumbnail,
}

impl IconSize {
    /// The edge length this size resolves to in `theme`.
    #[must_use]
    pub fn px(self, theme: &Theme) -> f32 {
        let metrics = &theme.tokens.metrics;
        match self {
            Self::Small => metrics.icon_sm,
            Self::Regular => metrics.icon_md,
            Self::Large => metrics.icon_lg,
            Self::Preview => metrics.icon_lg * 2.0,
            Self::Thumbnail => metrics.icon_lg * 3.0,
        }
    }
}

/// Themed glyph widget — see module docs.
pub struct IconWidget {
    props: IconProps,
    /// The ink its props resolve to; a cache of them, set where the glyph or tint changes.
    tint: Tint,
    stroke_px: f64,
    visual_scale: f32,
    rect: Rect,
    dirty: bool,
    layout_dirty: bool,
}

impl IconWidget {
    /// `icon` at [`IconSize::Regular`].
    #[must_use]
    pub fn new(icon: Icon) -> Self {
        Self {
            props: IconProps {
                icon,
                ..IconProps::default()
            },
            tint: Tint::Primary,
            stroke_px: LUCIDE_DEFAULT_STROKE_PX,
            visual_scale: 1.0,
            rect: Rect::ZERO,
            dirty: true,
            layout_dirty: true,
        }
    }

    /// What the glyph means, where it says something on its own ("Mail: the server could
    /// not be reached"): read on hover, as a control's tooltip is.
    #[must_use]
    pub fn describing(mut self, description: impl Into<String>) -> Self {
        self.props.description = Some(description.into());
        self
    }

    fn set_description(&mut self, description: Option<String>) {
        if self.props.description != description {
            self.props.description = description;
            self.dirty = true;
        }
    }

    fn set_glyph(&mut self, icon: Icon, size: IconSize, tint: Tint) {
        if self.props.icon == icon
            && self.props.size.unwrap_or_default() == size
            && self.tint == tint
        {
            return;
        }
        self.props.icon = icon;
        self.props.size = Some(size);
        self.tint = tint;
        self.dirty = true;
        self.layout_dirty = true;
    }

    #[must_use]
    pub fn with_color(mut self, color: Color) -> Self {
        self.tint = Tint::Fixed(color);
        self
    }

    /// For secondary icons that should recede next to their label.
    #[must_use]
    pub fn dim(mut self) -> Self {
        self.tint = Tint::Dim;
        self
    }

    /// Resolve the glyph through the active theme's primary accent.
    #[must_use]
    pub fn accent(mut self) -> Self {
        self.tint = Tint::Accent;
        self
    }

    /// Resolve the glyph through a status's colour in the active theme: a passed check in
    /// success, a warning sign in warning.
    #[must_use]
    pub fn tone(mut self, tone: tilo_ui_base::widget::Tone) -> Self {
        self.tint = Tint::Tone(tone);
        self
    }

    #[must_use]
    pub fn with_stroke(mut self, stroke_px: f64) -> Self {
        self.stroke_px = stroke_px;
        self
    }

    pub fn icon(&self) -> Icon {
        self.props.icon
    }

    fn resolve_color(&self, theme: &Theme) -> Color {
        match self.tint {
            Tint::Primary
                if !self.props.tile
                    && self.props.file_name.is_none()
                    && matches!(
                        self.props.size.unwrap_or_default(),
                        IconSize::Regular | IconSize::Large
                    ) =>
            {
                mark_ink(self.props.icon, theme)
            }
            Tint::Primary => theme.text_primary,
            Tint::Dim => theme.text_dim,
            Tint::Accent => theme.tokens.colors.intent.accent_ink,
            Tint::Tone(tone) => tone.colour(theme),
            Tint::Fixed(c) => c,
        }
    }
    fn paint_glyph(&self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, _text_renderer, theme, mut env) = ctx.parts();
        if self.rect.width() <= 0.0 || self.rect.height() <= 0.0 {
            return;
        }
        let color = self.resolve_color(theme);
        if self.props.tile
            && !theme.colors_are_forced()
            && !theme.tokens.colors.palette.high_contrast
        {
            paint_app_tile(
                scene,
                transform,
                self.rect,
                theme,
                self.props.icon,
                color,
                (self.props.calendar_day, self.props.clock_minute),
            );
            return;
        }
        let preview = matches!(
            self.props.size,
            Some(IconSize::Preview | IconSize::Thumbnail)
        ) || self.props.file_name.is_some();
        if preview
            && !theme.colors_are_forced()
            && !theme.tokens.colors.palette.high_contrast
            && tilo_ui_base::icons::tile::preview::paint(
                scene,
                transform,
                self.rect - vello::kurbo::Vec2::new(0.0, env.preview_lift),
                self.props.icon,
            )
        {
            return;
        }
        if self.props.icon.is_brand() {
            self.props
                .icon
                .draw_filled(scene, transform, self.rect, color);
        } else {
            let stroke = if (self.stroke_px - LUCIDE_DEFAULT_STROKE_PX).abs() < f64::EPSILON {
                // The theme's stroke at the glyph's optical size: the same weight whether it
                // stands in a row at 14 px or leads a bar at 20.
                let edge = f64::from(self.rect.width().min(self.rect.height()));
                f64::from(theme.tokens.icon_stroke_px)
                    * tilo_ui_base::icons::optical_stroke_factor(edge)
            } else {
                self.stroke_px
            };
            self.props
                .icon
                .draw_with_stroke(scene, transform, self.rect, color, stroke);
        }
    }
}

impl Widget for IconWidget {
    tilo_ui_base::described!();

    // Magnify can carry a decorative icon as well as a target. Measure
    // the scaled vector directly so the artwork and its bounds agree.
    fn set_visual_scale(&mut self, scale: f64) {
        let scale = if scale.is_finite() && scale > 0.0 {
            tilo_ui_base::num::f32_of_f64(scale)
        } else {
            1.0
        };
        if (self.visual_scale - scale).abs() > f32::EPSILON {
            self.visual_scale = scale;
            self.layout_dirty = true;
            self.dirty = true;
        }
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let edge = self.props.size.unwrap_or_default().px(theme) * self.visual_scale;
        let style = Style {
            size: Size::from_lengths(edge, edge),
            flex_shrink: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    tilo_ui_base::rect_geometry!(measured);

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        self.paint_glyph(ctx);
        tilo_ui_controls::widget::badge::CountBadge::paint_icon(
            ctx,
            self.rect,
            self.props.count,
            self.props.dot,
            self.props.alert,
            self.props.tile,
            self.visual_scale,
        );
    }

    fn name(&self) -> &'static str {
        "IconWidget"
    }

    fn tooltip(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.props
            .description
            .as_deref()
            .filter(|it| !it.is_empty())
            .map(std::borrow::Cow::Borrowed)
    }

    /// A glyph that stands without words beside it is read by what it means, as it says it on
    /// hover; one without a meaning of its own is decoration beside its words, and a reader hears
    /// those.
    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        let meaning = self.tooltip()?;
        Some(AccessNode::new(Role::Image).with_name(meaning.into_owned()))
    }

    tilo_ui_base::redraw_flag!();
}

#[cfg(test)]
mod tests {
    use super::*;
    use taffy::prelude::TaffyMaxContent;
    use tilo_ui_base::presence::PresenceCtx;
    use tilo_ui_base::text_render::TextRenderer;
    use vello::Scene;
    use vello::kurbo::Affine;
    use vello_encoding::DrawTag;

    fn paint(w: &mut IconWidget) -> Scene {
        let theme = Theme::dark();
        let mut tr = TextRenderer::new();
        let presence = PresenceCtx::default();
        let mut scene = Scene::new();
        let edge = f64::from(w.props.size.unwrap_or_default().px(&theme));
        w.rect = Rect::new(0.0, 0.0, edge, edge);
        w.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            &mut scene,
            Affine::IDENTITY,
            &mut tr,
            &theme,
            presence.draw_env(),
        ));
        scene
    }

    #[test]
    fn a_tile_keeps_its_size_as_the_unread_count_changes_to_a_dot_and_clears() {
        use tilo_ui_base::component::Described;
        let props = |count, dot| IconProps {
            icon: Icon::Mail,
            tile: true,
            size: Some(IconSize::Preview),
            count,
            dot,
            ..Default::default()
        };
        let mut tile = IconWidget::from_props("mail", props(None, false));
        let empty = paint(&mut tile);
        let bounds = tile.rect;
        assert!(tile.set_props(props(Some(128), true)));
        let numbered = paint(&mut tile);
        assert_eq!(tile.rect, bounds);
        assert!(!numbered.encoding().resources.glyph_runs.is_empty());
        assert!(tile.set_props(props(Some(0), true)));
        let dot = paint(&mut tile);
        assert!(dot.encoding().resources.glyph_runs.is_empty());
        assert!(dot.encoding().draw_tags.len() > empty.encoding().draw_tags.len());
        assert!(tile.set_props(props(None, false)));
        let clear = paint(&mut tile);
        assert_eq!(
            clear.encoding().draw_tags.len(),
            empty.encoding().draw_tags.len()
        );
        assert_eq!(tile.rect, bounds);
    }

    tilo_test_env::scenario! {
        fn an_icon_paints_its_glyph_and_says_what_it_means;

        phase icon_widget_paints_resolved_glyph_or_nothing;
        {
            /// A laid-out icon widget must emit at least one stroke into the scene.
            fn icon_widget_paints_glyph() {
                let mut w = IconWidget::new(Icon::Home).sized(IconSize::Large);
                let scene = paint(&mut w);
                let color_tags = scene
                    .encoding()
                    .draw_tags
                    .iter()
                    .filter(|t| **t == DrawTag::COLOR)
                    .count();
                assert!(color_tags >= 1, "icon widget must paint its glyph");
            }

            fn icon_widget_zero_rect_is_noop() {
                let theme = Theme::dark();
                let mut tr = TextRenderer::new();
                let presence = PresenceCtx::default();
                let mut scene = Scene::new();
                let mut w = IconWidget::new(Icon::Home).sized(IconSize::Large);
                w.draw(&mut tilo_ui_base::draw::DrawCtx::new(&mut scene, Affine::IDENTITY, &mut tr, &theme, presence.draw_env()));
                let tags = scene.encoding().draw_tags.len();
                assert_eq!(tags, 0, "no draw work for a zero-size icon");
            }

            fn icon_widget_color_resolution() {
                let theme = Theme::dark();
                let primary = IconWidget::new(Icon::Star);
                assert_eq!(primary.resolve_color(&theme), theme.text_primary);

                let dim = IconWidget::new(Icon::Star).dim();
                assert_eq!(dim.resolve_color(&theme), theme.text_dim);

                let fixed = IconWidget::new(Icon::Star).with_color(Color::from_rgb8(1, 2, 3));
                assert_eq!(fixed.resolve_color(&theme), Color::from_rgb8(1, 2, 3));
            }

            fn icon_widget_sizes_follow_the_theme() {
                let theme = Theme::dark();
                let metrics = &theme.tokens.metrics;
                assert_eq!(IconSize::Small.px(&theme), metrics.icon_sm);
                assert_eq!(IconSize::Regular.px(&theme), metrics.icon_md);
                assert_eq!(IconSize::Large.px(&theme), metrics.icon_lg);
                assert_eq!(
                    IconWidget::new(Icon::Star).props.size.unwrap_or_default(),
                    IconSize::Regular
                );
            }

            fn magnification_resets_when_the_pointer_leaves() {
                let mut icon = IconWidget::new(Icon::Star);
                let mut measure = |scale| {
                    icon.set_visual_scale(scale);
                    let mut tree = TaffyTree::new();
                    let node = icon.build_layout(&mut tree, &Theme::dark(), &mut HashMap::new());
                    tree.compute_layout(node, Size::MAX_CONTENT).unwrap();
                    tree.layout(node).unwrap().size
                };
                let rest = measure(1.0);
                let peak = measure(2.5);
                assert!(peak.width > rest.width * 2.0);
                assert_eq!(peak.width, peak.height);
                assert_eq!(measure(1.0), rest);
            }

            magnification_resets_when_the_pointer_leaves();
            icon_widget_paints_glyph();
            icon_widget_sizes_follow_the_theme();
            icon_widget_zero_rect_is_noop();
            icon_widget_color_resolution();
        }

        phase an_icon_says_what_it_means_on_hover_and_to_a_reader;
        {
            let mut w = IconWidget::new(Icon::WifiOff).describing("Mail: no route to host");
            w.rect = Rect::new(0.0, 0.0, 20.0, 20.0);
            assert_eq!(w.tooltip().as_deref(), Some("Mail: no route to host"));
            assert_eq!(
                w.tooltip_target_at(vello::kurbo::Point::new(10.0, 10.0)),
                Some((w.rect, "Mail: no route to host".to_owned()))
            );

            let read = Widget::accessibility(&w).expect("a glyph with a meaning is read");
            assert_eq!(read.role, tilo_ui_base::a11y::Role::Image);
            assert_eq!(read.name.as_deref(), Some("Mail: no route to host"));

            let mut plain = IconWidget::new(Icon::WifiOff);
            plain.rect = Rect::new(0.0, 0.0, 20.0, 20.0);
            assert!(
                Widget::accessibility(&plain).is_none(),
                "a glyph beside its words is decoration"
            );
            assert_eq!(plain.tooltip(), None);
            assert_eq!(
                plain.tooltip_target_at(vello::kurbo::Point::new(10.0, 10.0)),
                None
            );
        }
    }
}
