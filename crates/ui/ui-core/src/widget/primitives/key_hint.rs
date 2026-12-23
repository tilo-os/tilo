//! `KeyHint`: drawn keycaps and what they do ("Enter Save", "Esc Cancel"), never a sentence
//! with a separator glyph (`docs/design-language.md`, "Primitives").

use tilo_ui_base::num::f32_of_f64;
use vello::kurbo::{Affine, Point, Rect};

use crate::widget::InputHint;
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::{text_render::TextRenderer, text_render::TextStyle};

#[path = "key_hint_component.rs"]
mod component;
pub use component::{KeyHintProps, KeyHintsProps};

/// One hint: the keys of a chord, as printed on the keyboard, and what
/// pressing them does.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyHint {
    pub keys: Vec<String>,
    pub label: String,
}

impl KeyHint {
    /// A hint for one key or a chord. Key names go through the person's
    /// keyboard legends ([`tilo_ui_base::keycaps::active`]), so `Ctrl` reads
    /// `Strg` on a German keyboard.
    #[must_use]
    pub fn new<'a>(keys: impl IntoIterator<Item = &'a str>, label: impl Into<String>) -> Self {
        let caps = tilo_ui_base::keycaps::active();
        Self {
            keys: keys.into_iter().map(|k| caps.token(k)).collect(),
            label: label.into(),
        }
    }
}

fn label_style(theme: &Theme) -> TextStyle {
    theme.text(TextRole::Caption)
}

#[derive(Clone, Copy, Debug)]
pub struct KeyHintsFace<'a> {
    hints: &'a [KeyHint],
}

impl<'a> KeyHintsFace<'a> {
    #[must_use]
    pub fn new(hints: &'a [KeyHint]) -> Self {
        Self { hints }
    }

    #[must_use]
    pub fn height(theme: &Theme) -> f64 {
        InputHint::keycap_height(theme)
    }

    fn hint_width(hint: &KeyHint, text: &mut TextRenderer, theme: &Theme) -> f64 {
        let caps = InputHint::measure_keycap_labels(&hint.keys, text, theme);
        if hint.label.is_empty() {
            return caps;
        }
        let label = f64::from(text.measure_style(&hint.label, None, &label_style(theme)).0);
        caps + f64::from(theme.tokens.spacing.rhythm.related) + label
    }

    #[must_use]
    pub fn width(&self, text: &mut TextRenderer, theme: &Theme) -> f64 {
        let gap = f64::from(theme.tokens.spacing.rhythm.sibling);
        let widths: f64 = self
            .hints
            .iter()
            .map(|h| Self::hint_width(h, text, theme))
            .sum();
        #[allow(
            clippy::cast_precision_loss,
            reason = "a strip holds a handful of hints"
        )]
        let gaps = self.hints.len().saturating_sub(1) as f64 * gap;
        widths + gaps
    }

    /// Paint the hints that fit in `rect` from its leading edge, centred on
    /// its middle line; a hint that would not fit whole is left out.
    /// Returns the painted width.
    pub fn paint(&self, ctx: &mut PaintCtx<'_>, rect: Rect) -> f64 {
        let theme = ctx.theme;
        let rhythm = theme.tokens.spacing.rhythm;
        let style = label_style(theme);
        let cap_h = InputHint::keycap_height(theme);
        let line = f64::from(ctx.text.measure_style("Ag", None, &style).1);
        let cy = rect.center().y;
        let mut x = rect.x0;
        for (i, hint) in self.hints.iter().enumerate() {
            let gap = if i == 0 {
                0.0
            } else {
                f64::from(rhythm.sibling)
            };
            if x + gap + Self::hint_width(hint, ctx.text, theme) > rect.x1 {
                break;
            }
            x += gap;
            x += InputHint::paint_keycap_labels_at(
                ctx.scene,
                ctx.transform,
                Point::new(x, cy - cap_h / 2.0),
                &hint.keys,
                ctx.text,
                theme,
            );
            if hint.label.is_empty() {
                continue;
            }
            x += f64::from(rhythm.related);
            ctx.text.draw_style(
                ctx.scene,
                &hint.label,
                theme.tokens.colors.text_dim,
                ctx.transform.pre_translate((x, cy - line / 2.0).into()),
                None,
                &style,
            );
            x += f64::from(ctx.text.measure_style(&hint.label, None, &style).0);
        }
        x - rect.x0
    }

    /// What a screen reader says for each hint: "Enter: Save".
    #[must_use]
    pub fn spoken(&self) -> Vec<String> {
        self.hints
            .iter()
            .map(|h| format!("{}: {}", h.keys.join(" + "), h.label))
            .collect()
    }
}

/// The same measured columns drive the scroll extent and the ink. If a
/// chord would squeeze the command, give it its own line below the text.
struct GuideRow {
    top: f64,
    label_y: f64,
    label_width: f32,
    keys: Point,
    scale: f64,
}

#[derive(Default)]
struct Guide {
    width: f32,
    height: f32,
    rows: Vec<GuideRow>,
}

impl Guide {
    fn layout(&mut self, hints: &[KeyHint], width: f32, text: &mut TextRenderer, theme: &Theme) {
        let width = width.max(1.0).floor();
        if self.width.to_bits() == width.to_bits() {
            return;
        }
        self.width = width;
        self.rows.clear();
        let rhythm = theme.tokens.spacing.rhythm;
        let gap = f64::from(rhythm.related);
        let tight = f64::from(rhythm.tight);
        // These are labels, so their spacing follows the ink even on a
        // touch display where the interactive controls grow to 48 px.
        let spacing = if width < theme.tokens.metrics.panel_width_utility {
            tight * 1.5
        } else {
            gap
        };
        let style = theme.text(TextRole::Body);
        let cap = InputHint::keycap_height(theme);
        let mut y = 0.0;
        for hint in hints {
            let keys = InputHint::measure_keycap_labels(&hint.keys, text, theme);
            let room = f64::from(width);
            let scale = (room / keys.max(1.0)).min(1.0);
            let x = room - keys * scale;
            let stacked = !hint.label.is_empty() && x - gap < room * 0.45;
            let label_width = if stacked {
                width
            } else {
                f32_of_f64((x - gap).max(1.0))
            };
            let label = f64::from(text.measure_style(&hint.label, Some(label_width), &style).1);
            let ink = if stacked {
                label + tight + cap
            } else {
                label.max(cap)
            };
            let height = (ink + spacing).ceil();
            let start = y + (height - ink) / 2.0;
            self.rows.push(GuideRow {
                top: y,
                label_y: if stacked {
                    start
                } else {
                    y + (height - label) / 2.0
                },
                label_width,
                keys: Point::new(
                    x,
                    if stacked {
                        start + label + tight
                    } else {
                        y + (height - cap * scale) / 2.0
                    },
                ),
                scale,
            });
            y += height;
        }
        self.height = f32_of_f64(y);
    }

    fn paint(&self, hints: &[KeyHint], ctx: &mut PaintCtx<'_>, rect: Rect, viewport: Option<Rect>) {
        let colors = &ctx.theme.tokens.colors;
        let visible = viewport.map_or(rect, |view| {
            ctx.transform.inverse().transform_rect_bbox(view)
        });
        let first = self
            .rows
            .partition_point(|row| rect.y0 + row.top < visible.y0)
            .saturating_sub(1);
        for (hint, row) in hints[first..].iter().zip(&self.rows[first..]) {
            if rect.y0 + row.top >= visible.y1 {
                break;
            }
            if row.top > 0.0 {
                let y = rect.y0 + row.top;
                ctx.fill_rect(
                    Rect::new(rect.x0, y, rect.x1, y + 1.0),
                    colors.overlay_border_subtle,
                );
            }
            ctx.text_role(
                &hint.label,
                TextRole::Body,
                colors.text_primary,
                Point::new(rect.x0, rect.y0 + row.label_y),
                Some(row.label_width),
            );
            let origin = rect.origin().to_vec2() + row.keys.to_vec2();
            InputHint::paint_keycap_labels_at(
                ctx.scene,
                ctx.transform * Affine::translate(origin) * Affine::scale(row.scale),
                Point::ZERO,
                &hint.keys,
                ctx.text,
                ctx.theme,
            );
        }
    }
}

/// A retained strip of key hints: a chord's drawn keycaps on a row's trailing edge (a shortcut
/// that cannot be changed), or several chords side by side, a `sibling` gap apart.
pub struct KeyHints {
    hints: Vec<KeyHint>,
    rect: Rect,
    dirty: bool,
    layout_dirty: bool,
    theme: Theme,
    guide: Option<Guide>,
}

impl KeyHints {
    pub fn set_hints(&mut self, hints: Vec<KeyHint>) {
        let same = self.hints.len() == hints.len()
            && self
                .hints
                .iter()
                .zip(&hints)
                .all(|(was, now)| was.keys == now.keys && was.label == now.label);
        if same {
            return;
        }
        self.hints = hints;
        if let Some(guide) = &mut self.guide {
            guide.width = 0.0;
        }
        self.dirty = true;
        self.layout_dirty = true;
    }

    #[must_use]
    pub fn new(hints: Vec<KeyHint>) -> Self {
        Self {
            hints,
            rect: Rect::ZERO,
            dirty: true,
            layout_dirty: true,
            theme: Theme::dark(),
            guide: None,
        }
    }
}

impl tilo_ui_base::widget::Widget for KeyHints {
    tilo_ui_base::described!();

    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<
            taffy::NodeId,
            *mut dyn tilo_ui_base::widget::Widget,
        >,
    ) -> taffy::NodeId {
        use tilo_ui_base::widget::TaffyTreeExt as _;
        if &self.theme != theme {
            self.theme = theme.clone();
            self.guide = None;
            self.dirty = true;
            self.layout_dirty = true;
        }
        if crate::widget::modal_dialog::in_dialog_body() {
            self.guide.get_or_insert_with(Guide::default);
            let style = taffy::Style {
                flex_shrink: 0.0,
                size: taffy::Size {
                    width: taffy::Dimension::percent(1.0),
                    height: taffy::Dimension::auto(),
                },
                ..Default::default()
            };
            return taffy.widget_leaf(style, node_map, self);
        }
        self.guide = None;
        let width = tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            KeyHintsFace::new(&self.hints).width(text, theme)
        });
        let style = taffy::Style {
            flex_shrink: 1.0,
            size: taffy::Size {
                width: taffy::Dimension::length(tilo_ui_base::num::f32_of_f64(width.ceil())),
                height: taffy::Dimension::length(tilo_ui_base::num::f32_of_f64(
                    KeyHintsFace::height(theme),
                )),
            },
            min_size: taffy::Size {
                width: taffy::Dimension::length(0.0_f32),
                height: taffy::Dimension::auto(),
            },
            max_size: taffy::Size {
                width: taffy::style_helpers::percent(1.0_f32),
                height: taffy::Dimension::auto(),
            },
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let theme = &self.theme;
        let Some(guide) = &mut self.guide else {
            return taffy::Size {
                width: f32_of_f64(KeyHintsFace::new(&self.hints).width(text, theme)),
                height: f32_of_f64(KeyHintsFace::height(theme)),
            };
        };
        let width = known.width.unwrap_or(match available.width {
            taffy::AvailableSpace::Definite(w) => w,
            _ => theme.tokens.metrics.panel_width_sheet,
        });
        guide.layout(&self.hints, width, text, theme);
        taffy::Size {
            width,
            height: guide.height,
        }
    }

    tilo_ui_base::rect_geometry!(measured);

    fn needs_redraw(&self) -> bool {
        self.dirty
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        let (scene, transform, text_renderer, theme, env) = ctx.parts();
        if let Some(guide) = &mut self.guide {
            guide.layout(
                &self.hints,
                f32_of_f64(self.rect.width()),
                text_renderer,
                theme,
            );
            guide.paint(
                &self.hints,
                &mut PaintCtx::new(scene, transform, text_renderer, theme),
                self.rect,
                env.viewport,
            );
            return;
        }
        // A little width past the measure so rounding never drops
        // the last hint.
        let rect = self.rect.inflate(1.0, 0.0);
        KeyHintsFace::new(&self.hints).paint(
            &mut PaintCtx::new(scene, transform, text_renderer, theme),
            rect,
        );
    }

    fn name(&self) -> &'static str {
        "KeyHints"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        let spoken: Vec<String> = self
            .hints
            .iter()
            .map(|hint| {
                if hint.label.is_empty() {
                    hint.keys.join(" + ")
                } else {
                    format!("{}: {}", hint.keys.join(" + "), hint.label)
                }
            })
            .collect();
        Some(
            tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::StaticText)
                .with_name(spoken.join(", "))
                .with_bounds(self.rect),
        )
    }
}
