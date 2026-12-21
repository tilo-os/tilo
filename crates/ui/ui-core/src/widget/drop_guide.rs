//! Passive artwork inside an animated edge guide. Only the target handles input.
use crate::widget::drag_bus::PreviewTiles;
use vello::kurbo::{Point, Rect};

impl crate::widget::DragMarkProps {
    fn draw(
        &self,
        ctx: &mut tilo_ui_base::draw::DrawCtx<'_>,
        rect: Rect,
        vertical: bool,
        sign: f64,
    ) {
        use tilo_ui_controls::widget::badge::{
            BadgeMetrics, CountBadge, count_content, count_style,
        };
        let (scene, transform, text, theme, _) = ctx.parts();
        let side = rect.width();
        if side < 16.0 {
            return;
        }
        if self.running || self.selected {
            let offset = sign * (side / 2.0 + 2.0);
            let span = if self.selected { 12.0 } else { 4.0 };
            let (at, size) = if vertical {
                (rect.center() + (offset, 0.0), (4.0, span))
            } else {
                (rect.center() + (0.0, offset), (span, 4.0))
            };
            let colors = &theme.tokens.colors;
            let ink = if self.selected {
                colors.intent.drop_line
            } else {
                colors.secondary_ink()
            };
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                ink,
                None,
                &Rect::from_center_size(at, size).to_rounded_rect(2.0),
            );
        }
        if let Some(content) = count_content(self.count, self.dot) {
            let badge = CountBadge {
                content,
                style: count_style(self.alert),
                metrics: Some(BadgeMetrics::of(theme).scaled((side / 40.0).clamp(0.8, 1.25))),
            };
            let size = badge.size(text);
            let corner = Rect::from_origin_size((rect.x1 - size.width, rect.y0), size);
            badge.paint(scene, transform, corner, text, theme);
        }
    }
}

/// The guide has the same button size limits as the run it represents. On a
/// short edge leave room for a count before fitting the last complete button.
pub(super) struct Guide<'a> {
    tiles: &'a PreviewTiles,
    count: usize,
    pitch: f64,
    pub(super) face: f64,
    end: f64,
    pub(super) length: f64,
    vertical: bool,
}

impl<'a> Guide<'a> {
    pub(super) fn fit(
        tiles: &'a PreviewTiles,
        long: f64,
        short: f64,
        vertical: bool,
    ) -> Option<Self> {
        use tilo_ui_base::num::{f64_of_usize, usize_of_f64};

        // Keep the same clearance around the icon as its button. A plain
        // glyph has no optical inset of its own.
        let gap = if tiles.plain { 14.0 } else { 12.0 };
        let max_face = tiles.size.min(short - 12.0);
        if max_face < 24.0 {
            return None;
        }
        let min_pitch = tiles.minimum.clamp(24.0, max_face) + gap;
        // Give up the handles before the first three shortcuts.
        let tools = long >= 108.0 + min_pitch * f64_of_usize(tiles.total.min(3));
        let end = if tools { 54.0 } else { 0.0 };
        let room = long - 2.0 * end;
        let slots = usize_of_f64((room / min_pitch).floor()).min(tiles.icons.len());
        let overflow = slots < tiles.total;
        // The count occupies the resize end on crowded docks. When neither
        // grip fits it needs its own cell instead.
        let tail = if overflow && end == 0.0 { 44.0 } else { 0.0 };
        let available = room - tail;
        let count = slots.min(usize_of_f64((available.max(0.0) / min_pitch).floor()));
        if count == 0 && long < 44.0 {
            return None;
        }
        let pitch = (max_face + gap).min(available / f64_of_usize(count.max(1)));
        Some(Self {
            tiles,
            count,
            face: (pitch - gap).max(0.0),
            pitch,
            end,
            length: 2.0 * end + f64_of_usize(count) * pitch + tail,
            vertical,
        })
    }

    pub(super) fn draw(
        &self,
        ctx: &mut tilo_ui_base::draw::DrawCtx<'_>,
        centre: Point,
        depth: f64,
        reach: f64,
        sign: f64,
    ) {
        use tilo_ui_base::icons::{Icon, tile};
        use tilo_ui_base::num::{f32_of_f64, f64_of_usize};

        let at = |offset: f64| {
            let d = offset - self.length / 2.0;
            if self.vertical {
                centre + (0.0, d)
            } else {
                centre + (d, 0.0)
            }
        };
        let side = self.face.min(depth);
        for (index, icon) in self.tiles.icons.iter().take(self.count).enumerate() {
            let offset = self.end + (f64_of_usize(index) + 0.5) * self.pitch;
            // The rail grows from its centre. Skip artwork outside its
            // current clip instead of sending invisible paths to the GPU.
            if (offset - self.length / 2.0).abs() > (reach + self.pitch) / 2.0 {
                continue;
            }
            let point = at(offset);
            let (scene, transform, _, theme, _) = ctx.parts();
            let colors = &theme.tokens.colors;
            let rect = Rect::from_center_size(point, (side, side));
            if self.tiles.plain {
                let glyph = (side * 0.5).max(16.0).min(side);
                icon.draw(
                    scene,
                    transform,
                    Rect::from_center_size(point, (glyph, glyph)),
                    colors.text_primary,
                );
            } else {
                tile::background(scene, transform, rect, theme, icon.name(), 0.0);
                let mark = rect.inflate(-side * 0.125, -side * 0.125);
                if !tile::paint(scene, transform, mark, *icon) {
                    icon.draw(scene, transform, mark, colors.text_primary);
                }
            }
            if let Some(mark) = self.tiles.marks.get(index) {
                mark.draw(ctx, rect, self.vertical, sign);
            }
        }
        let (scene, transform, text, theme, _) = ctx.parts();
        let colors = &theme.tokens.colors;
        let remaining = self.tiles.total.saturating_sub(self.count);
        if self.end > 0.0 {
            let handle = |offset| Rect::from_center_size(at(offset), (18.0, 18.0));
            Icon::GripVertical.draw(
                scene,
                transform,
                handle(self.end / 2.0),
                colors.intent.drop_line,
            );
            if remaining == 0 {
                let rect = handle(self.length - self.end / 2.0);
                let axis = if self.vertical {
                    transform
                        * vello::kurbo::Affine::rotate_about(
                            std::f64::consts::FRAC_PI_2,
                            rect.center(),
                        )
                } else {
                    transform
                };
                Icon::ChevronsUpDown.draw(scene, axis, rect, colors.secondary_ink());
            }
        }
        if remaining > 0 {
            let label = format!("+{remaining}");
            let end = self.end.max(44.0);
            let point = at(self.length - end / 2.0);
            let size = theme.text(tilo_ui_base::tokens::TextRole::Label).size;
            let (w, h) = text.measure(&label, size, None);
            let scale = (f32_of_f64(end.min(depth) - 4.0) / w.max(1.0)).clamp(0.0, 1.0);
            if scale > 0.0 {
                let origin = point
                    - vello::kurbo::Vec2::new(
                        f64::from(w * scale) / 2.0,
                        f64::from(h * scale) / 2.0,
                    );
                text.draw_text(
                    scene,
                    &label,
                    size * scale,
                    colors.text_primary,
                    transform.pre_translate(origin.to_vec2()),
                    None,
                );
            }
        }
    }
}
