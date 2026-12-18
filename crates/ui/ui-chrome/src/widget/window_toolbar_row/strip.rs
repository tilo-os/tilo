//! A notice's own strip, where the window is compact: the notice's text
//! and its actions as buttons that name themselves, on the bar's own surface. The row stands as it
//! does without a notice, and the strip comes and goes on the standard motion. The shell's bar
//! grows by the strip, so the window's content moves down once as the notice comes and back once it
//! has gone; a window's own row ([`crate::part_row`]) floats it over the app at the window's foot
//! instead.
use super::paint::labelled_face;
use super::{Affine, CONTROL_PX, LOCATION_ICON_PX, Point, Rect, Scene, TextRenderer, Theme};
use tilo_ui::window_toolbar::ToolbarNotice;
use tilo_ui_base::motion::{Appearing, Pose};
use tilo_ui_base::{tokens::EffectiveMotion, tokens::TextRole};
use tilo_ui_controls::widget::{ButtonFace, ButtonRole, ControlSize};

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
    fitted: f64,
    button_height: f64,
    text_scale: u32,
    floating: bool,
    lines: Vec<String>,
    line_height: f64,
    gap: f64,
    text_rect: Rect,
    buttons: Vec<Rect>,
    height: f64,
}

// Floating notices have room for the same action faces as an app.
// Only the tab bar uses the compact, unframed toolbar controls.
fn action_face(rect: Rect, name: &str, primary: bool, floating: bool) -> ButtonFace<'_> {
    if !floating {
        return labelled_face(rect, name, primary);
    }
    ButtonFace::new(rect, name).role(if primary {
        ButtonRole::Primary
    } else {
        ButtonRole::Secondary
    })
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
        let text_scale = theme.text_scale.to_bits();
        let button_height = if floating {
            ControlSize::Regular.height(theme)
        } else {
            CONTROL_PX
        };
        if width <= 0.0
            || self.measured.as_ref().is_some_and(|m| {
                m.text == notice.text
                    && m.actions
                        .iter()
                        .eq(notice.actions.iter().map(|action| &action.name))
                    && (m.width - width).abs() < 0.5
                    && (m.button_height - button_height).abs() < 0.5
                    && m.text_scale == text_scale
                    && m.floating == floating
            })
        {
            return false;
        }
        let actions: Vec<String> = notice
            .actions
            .iter()
            .map(|action| action.name.clone())
            .collect();
        let gap = f64::from(theme.tokens.spacing.s2);
        let measured = tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            let widths: Vec<f64> = actions
                .iter()
                .map(|name| {
                    action_face(Rect::ZERO, name, false, floating)
                        .intrinsic_width(text, theme)
                        .min(width)
                })
                .collect();
            let style = theme.text(TextRole::Body);
            let line_height = f64::from(style.line_height_px());
            let lead = LOCATION_ICON_PX + gap;
            let span = widths.iter().sum::<f64>()
                + gap * f64::from(u32::try_from(widths.len().saturating_sub(1)).unwrap_or(0));
            let reserved = lead + if widths.is_empty() { 0.0 } else { gap + span };
            let mut clamp = |spare: f64| {
                let width = tilo_ui_base::num::f32_of_f64(spare.max(0.0));
                let limit = if floating { CARD_LINES } else { BAR_LINES };
                let lines = text.clamp_to_lines(&notice.text, &style, width, limit);
                // Rebalance only a complete message with a stranded last
                // word. Never undo an ellipsis or add another line.
                if floating
                    && lines.len() > 1
                    && lines
                        .last()
                        .is_some_and(|line| line.split_whitespace().count() == 1)
                    && whole_text(&lines, &notice.text)
                    && let Some(balanced) = text.balanced_lines(&notice.text, &style, width)
                {
                    return balanced;
                }
                lines
            };
            let beside_width = width - reserved;
            let beside = clamp(beside_width);
            let rows_of = |lines: &[String]| {
                f64::from(u32::try_from(lines.len()).unwrap_or(1).max(1)) * line_height
            };
            let fits = beside_width > 0.0 && whole_text(&beside, &notice.text);
            if widths.is_empty() || fits {
                // Fit one-line confirmations to their words. A long notice
                // is shaped only at its bounded width, never on an infinite line.
                let width = if floating && beside.len() == 1 && fits {
                    let words = text.measure_style(&beside[0], None, &style).0;
                    width.min(reserved + f64::from(words).ceil())
                } else {
                    width
                };
                let beside_width = width - reserved;
                let text_h = rows_of(&beside);
                let block = if floating && widths.is_empty() {
                    text_h
                } else {
                    text_h.max(button_height)
                };
                let height = block + 2.0 * gap;
                let y = height / 2.0;
                let mut x = width - span;
                let buttons = widths
                    .iter()
                    .map(|w| {
                        let rect =
                            Rect::new(x, y - button_height / 2.0, x + w, y + button_height / 2.0);
                        x = rect.x1 + gap;
                        rect
                    })
                    .collect();
                return (
                    width,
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
                    buttons.push(Rect::new(x, y, x + w, y + button_height));
                    x += w + gap;
                }
                y += button_height + gap;
            }
            (
                width,
                lines,
                Rect::new(0.0, gap, width, gap + text_h),
                buttons,
                y,
                line_height,
            )
        });
        let (fitted, lines, text_rect, buttons, height, line_height) = measured;
        self.measured = Some(Measured {
            text: notice.text.clone(),
            actions,
            width,
            fitted,
            button_height,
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

    // Share the card's actual position between painting, pointer targets
    // and assistive technology. Embedded strips only fade in their band.
    fn pose(&self) -> Pose {
        if self.measured.as_ref().is_some_and(|m| m.floating) {
            self.appearing
                .pose(self.rect, Point::new(self.rect.center().x, self.rect.y1))
        } else {
            Pose::REST.fade(tilo_ui_base::num::f32_of_f64(self.appearing.progress()))
        }
    }

    pub(super) fn rect(&self) -> Rect {
        self.pose().drawn_rect(self.rect)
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

    pub(super) fn hit_button(&self, point: Point) -> Option<usize> {
        self.notice()?;
        let point = self.pose().to_local(point) - self.rect.origin().to_vec2();
        self.measured
            .as_ref()?
            .buttons
            .iter()
            .position(|r| r.contains(point))
    }

    pub(super) fn buttons(&self) -> Vec<Rect> {
        match (&self.measured, self.notice()) {
            (Some(measured), Some(_)) => measured
                .buttons
                .iter()
                .map(|rect| self.pose().drawn_rect(*rect + self.rect.origin().to_vec2()))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn text_rect(&self) -> Rect {
        self.measured.as_ref().map_or(Rect::ZERO, |measured| {
            self.pose()
                .drawn_rect(measured.text_rect + self.rect.origin().to_vec2())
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
        let origin = self.rect.origin().to_vec2();
        let text_rect = measured.text_rect + origin;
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
        self.pose().paint(
            scene,
            transform,
            clip.inflate(2.0, 2.0),
            |scene, transform| {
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
                for (i, (action, rect)) in notice.actions.iter().zip(&measured.buttons).enumerate()
                {
                    let face = action_face(
                        *rect + origin,
                        &action.name,
                        action.primary,
                        measured.floating,
                    )
                    .hovered(hovered == Some(i) && action.enabled)
                    .pressed(pressed == Some(i) && action.enabled)
                    .disabled(!action.enabled);
                    tilo_ui_controls::widget::Button::paint(scene, transform, tr, theme, &face);
                }
            },
        );
    }
}

fn whole_text(lines: &[String], text: &str) -> bool {
    lines
        .iter()
        .flat_map(|line| line.chars())
        .filter(|c| !c.is_whitespace())
        .eq(text.chars().filter(|c| !c.is_whitespace()))
}

impl super::ToolbarRow {
    pub(crate) fn fitted_strip_width(&self) -> f64 {
        self.strip.measured.as_ref().map_or(0.0, |m| m.fitted)
    }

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
