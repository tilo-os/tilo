//! A notice's own strip, where the window is compact: the notice's text
//! and its actions as buttons that name themselves, on the bar's own surface. The row stands as it
//! does without a notice, and the strip comes and goes on the standard motion. The shell's bar
//! grows by the strip, so the window's content moves down once as the notice comes and back once it
//! has gone; a window's own row ([`crate::part_row`]) floats it over the app at the window's foot
//! instead.
use super::paint::{labelled_face, layered};
use super::{Affine, CONTROL_PX, LOCATION_ICON_PX, Point, Rect, Scene, TextRenderer, Theme};
use tilo_ui::window_toolbar::ToolbarNotice;
use tilo_ui_base::motion::Appearing;
use tilo_ui_base::{tokens::EffectiveMotion, tokens::TextRole};

// A floating card can wrap a recovery instruction without taking rows
// away from the application. The embedded strip shares the tab bar.
const CARD_LINES: usize = 4;
const BAR_LINES: usize = 2;

#[derive(Clone, Debug, Default)]
pub(super) struct NoticeStrip {
    notice: Option<ToolbarNotice>,
    open: bool,
    appearing: Appearing,
    motion: EffectiveMotion,
    measured: Option<Measured>,
    rect: Rect,
}

#[derive(Clone, Debug, PartialEq)]
struct Measured {
    text: String,
    actions: Vec<String>,
    width: f64,
    text_scale: u32,
    floating: bool,
    lines: Vec<String>,
    line_height: f64,
    gap: f64,
    text_rect: Rect,
    buttons: Vec<Rect>,
    height: f64,
}

impl NoticeStrip {
    pub(super) fn offer(&mut self, notice: Option<&ToolbarNotice>, motion: EffectiveMotion) {
        self.motion = motion;
        match notice {
            Some(notice) => {
                if self.notice.as_ref() != Some(notice) {
                    self.notice = Some(notice.clone());
                }
                self.open = true;
                if self.rect.area() > 0.0 {
                    self.appearing.follow(true, motion);
                }
            }
            None if self.open => {
                self.open = false;
                self.appearing.follow(false, motion);
            }
            None => {}
        }
    }

    /// Measure the notice as `theme` draws it across `width`. Returns
    /// whether the strip's height changed. A strip that has gone lets its
    /// notice go here.
    ///
    /// The buttons stand after the text where the whole text stands beside
    /// them; where it would be cut short there they go on rows of their own
    /// under it, as many to a row as fit, so the text keeps the whole
    /// width. Every button names itself.
    pub(super) fn measure(&mut self, theme: &Theme, width: f64, floating: bool) -> bool {
        let before = self.height();
        if !self.open && !self.appearing.is_drawn() {
            self.notice = None;
            self.measured = None;
            self.rect = Rect::ZERO;
            return before > 0.0;
        }
        let Some(notice) = self.notice.as_ref() else {
            return false;
        };
        let actions: Vec<String> = notice
            .actions
            .iter()
            .map(|action| action.name.clone())
            .collect();
        let text_scale = theme.text_scale.to_bits();
        if width <= 0.0
            || self.measured.as_ref().is_some_and(|m| {
                m.text == notice.text
                    && m.actions == actions
                    && (m.width - width).abs() < 0.5
                    && m.text_scale == text_scale
                    && m.floating == floating
            })
        {
            return false;
        }
        let gap = f64::from(theme.tokens.spacing.s2);
        let measured = tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            let widths: Vec<f64> = actions
                .iter()
                .map(|name| labelled_face(Rect::ZERO, name, false).intrinsic_width(text, theme))
                .collect();
            let style = theme.text(TextRole::Body);
            let line_height = f64::from(style.line_height_px());
            let mut clamp = |spare: f64| {
                text.clamp_to_lines(
                    &notice.text,
                    &style,
                    tilo_ui_base::num::f32_of_f64(spare.max(0.0)),
                    if floating { CARD_LINES } else { BAR_LINES },
                )
            };
            let lead = LOCATION_ICON_PX + gap;
            let span = widths.iter().sum::<f64>()
                + gap * f64::from(u32::try_from(widths.len().saturating_sub(1)).unwrap_or(0));
            let beside_width = width - lead - if widths.is_empty() { 0.0 } else { gap + span };
            let beside = clamp(beside_width);
            let rows_of = |lines: &[String]| {
                f64::from(u32::try_from(lines.len()).unwrap_or(1).max(1)) * line_height
            };
            if widths.is_empty() || whole_text(&beside, &notice.text) {
                let block = rows_of(&beside).max(CONTROL_PX);
                let height = block + 2.0 * gap;
                let y = height / 2.0;
                let mut x = width - span;
                let buttons = widths
                    .iter()
                    .map(|w| {
                        let rect = Rect::new(x, y - CONTROL_PX / 2.0, x + w, y + CONTROL_PX / 2.0);
                        x = rect.x1 + gap;
                        rect
                    })
                    .collect();
                let text_h = rows_of(&beside);
                return (
                    beside,
                    Rect::new(0.0, y - text_h / 2.0, beside_width + lead, y + text_h / 2.0),
                    buttons,
                    height,
                    line_height,
                );
            }
            let lines = clamp(width - lead);
            let text_h = rows_of(&lines);
            let mut rows: Vec<Vec<f64>> = Vec::new();
            for w in &widths {
                match rows.last_mut() {
                    Some(row)
                        if row.iter().sum::<f64>()
                            + gap * f64::from(u32::try_from(row.len()).unwrap_or(0))
                            + w
                            <= width =>
                    {
                        row.push(*w);
                    }
                    _ => rows.push(vec![*w]),
                }
            }
            let mut buttons = Vec::with_capacity(widths.len());
            let mut y = gap + text_h + gap;
            for row in &rows {
                let row_span = row.iter().sum::<f64>()
                    + gap * f64::from(u32::try_from(row.len().saturating_sub(1)).unwrap_or(0));
                let mut x = width - row_span;
                for w in row {
                    buttons.push(Rect::new(x, y, x + w, y + CONTROL_PX));
                    x += w + gap;
                }
                y += CONTROL_PX + gap;
            }
            (
                lines,
                Rect::new(0.0, gap, width, gap + text_h),
                buttons,
                y,
                line_height,
            )
        });
        let (lines, text_rect, buttons, height, line_height) = measured;
        self.measured = Some(Measured {
            text: notice.text.clone(),
            actions,
            width,
            text_scale,
            floating,
            lines,
            line_height,
            gap,
            text_rect,
            buttons,
            height,
        });
        (self.height() - before).abs() > 0.5
    }

    pub(super) fn height(&self) -> f64 {
        match (&self.notice, &self.measured) {
            (Some(_), Some(measured)) if self.open || self.appearing.is_drawn() => measured.height,
            _ => 0.0,
        }
    }

    pub(super) fn place(&mut self, rect: Rect) {
        self.rect = rect;
        if self.open && rect.area() > 0.0 {
            self.appearing.follow(true, self.motion);
        }
    }

    pub(super) fn rect(&self) -> Rect {
        self.rect
    }

    pub(super) fn needs_frame(&self) -> bool {
        self.appearing.is_moving()
            || (self.open && self.measured.is_some() && self.rect.area() <= 0.0)
            || (!self.open && self.notice.is_some() && !self.appearing.is_drawn())
    }

    pub(super) fn notice(&self) -> Option<&ToolbarNotice> {
        self.notice
            .as_ref()
            .filter(|_| self.open && self.rect.area() > 0.0)
    }

    pub(super) fn buttons(&self) -> Vec<Rect> {
        match (&self.measured, self.notice()) {
            (Some(measured), Some(_)) => measured
                .buttons
                .iter()
                .map(|rect| *rect + self.rect.origin().to_vec2())
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn text_rect(&self) -> Rect {
        self.measured.as_ref().map_or(Rect::ZERO, |measured| {
            measured.text_rect + self.rect.origin().to_vec2()
        })
    }

    pub(super) fn whole(&self) -> bool {
        self.measured
            .as_ref()
            .is_some_and(|measured| whole_text(&measured.lines, &measured.text))
    }

    pub(super) fn paint(
        &self,
        scene: &mut Scene,
        transform: Affine,
        (tr, theme): (&mut TextRenderer, &Theme),
        (hovered, pressed): (Option<usize>, Option<usize>),
    ) {
        let (Some(notice), Some(measured)) = (self.notice.as_ref(), self.measured.as_ref()) else {
            return;
        };
        if self.rect.area() <= 0.0 || !self.appearing.is_drawn() {
            return;
        }
        let opacity = tilo_ui_base::num::f32_of_f64(self.appearing.progress().clamp(0.0, 1.0));
        let text_rect = self.text_rect();
        let origin = self.rect.origin().to_vec2();
        // Fade one composited surface. Painting the ground separately
        // leaves a blank rectangle at either end of the transition.
        let elevation = &theme.tokens.elevation.floating;
        let pad = f64::from(theme.tokens.spacing.s3);
        let card = self.rect.inflate(pad, 0.0);
        let clip = if measured.floating {
            tilo_ui_base::surface::shadow_bounds(card, elevation)
                .unwrap_or(card)
                .union(card)
        } else {
            self.rect
        };
        layered(scene, transform, clip, opacity, |scene| {
            if measured.floating {
                let radius = f64::from(theme.tokens.radii.panel);
                tilo_ui_base::surface::shadow(scene, transform, card, radius, elevation);
                let shape = vello::kurbo::RoundedRect::from_rect(card, radius);
                let ground = theme.tokens.colors.surfaces.raised;
                scene.fill(
                    vello::peniko::Fill::NonZero,
                    transform,
                    ground,
                    None,
                    &shape,
                );
                scene.stroke(
                    &vello::kurbo::Stroke::new(f64::from(theme.tokens.metrics.chrome_rule_px)),
                    transform,
                    tilo_ui_base::surface::edge_on(ground),
                    None,
                    &shape,
                );
            }
            let icon = Point::new(
                text_rect.x0 + LOCATION_ICON_PX / 2.0,
                text_rect.y0 + measured.line_height / 2.0,
            );
            tilo_ui_base::icons::draw_icon(
                scene,
                transform,
                Rect::from_center_size(icon, (LOCATION_ICON_PX, LOCATION_ICON_PX)),
                tilo_ui::widget::toast::kind_icon(notice.kind),
                tilo_ui::widget::toast::kind_color(notice.kind, theme),
                tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
            );
            let style = theme.text(TextRole::Body);
            let x = text_rect.x0 + LOCATION_ICON_PX + measured.gap;
            let mut y = text_rect.y0;
            for line in &measured.lines {
                let at = transform * Affine::translate((x, y));
                tr.draw_style(
                    scene,
                    line,
                    theme.tokens.colors.text_primary,
                    at,
                    None,
                    &style,
                );
                y += measured.line_height;
            }
            for (i, (action, rect)) in notice.actions.iter().zip(&measured.buttons).enumerate() {
                let face = labelled_face(*rect + origin, &action.name, action.primary)
                    .hovered(hovered == Some(i) && action.enabled)
                    .pressed(pressed == Some(i) && action.enabled)
                    .disabled(!action.enabled);
                tilo_ui_controls::widget::Button::paint(scene, transform, tr, theme, &face);
            }
        });
    }
}

fn whole_text(lines: &[String], text: &str) -> bool {
    let letters = |text: &str| -> String { text.chars().filter(|c| !c.is_whitespace()).collect() };
    letters(&lines.concat()) == letters(text)
}

impl super::ToolbarRow {
    pub(crate) fn strip_opacity(&self) -> f64 {
        self.strip.appearing.progress()
    }

    pub(crate) fn strip_moving(&self) -> bool {
        self.strip.needs_frame()
    }

    /// Keep painting a departing card after it has stopped accepting input.
    pub(crate) fn painted_strip_band(&self) -> Option<Rect> {
        let rect = self.strip.rect();
        (self.strip.appearing.is_drawn() && rect.area() > 0.0).then_some(rect)
    }

    /// Where the notice's strip stands while one is up and laid out.
    pub(crate) fn strip_band(&self) -> Option<Rect> {
        self.strip.notice()?;
        let rect = self.strip.rect();
        (rect.area() > 0.0).then_some(rect)
    }
}
