//! The scroll view's bars: where a track and its thumb stand, when the bar is
//! shown and how it fades, the hover zone that keeps a thin thumb grabbable, the
//! page-and-hold pacing, and the edge fades that say the content continues.

use super::{
    Affine, FIT_EPS, HOLD_REPEAT_MS, HOVER_EXPAND, Instant, MIN_THUMB_LEN, PAGE_FRACTION, Rect,
    ScrollAxis, Scrollable, deadline_after, f32_of_f64,
};
use crate::color_compat::ColorCompat;
use tilo_ui_base::scroll::scrollbar;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::ScrollMetrics;
use vello::Scene;
use vello::kurbo::RoundedRect;

impl Scrollable {
    pub(super) fn vbar_active(&self) -> bool {
        self.show_scrollbar
            && self.axis_has_vertical()
            && self.effective_viewport_h() > 0.0
            && self.bar_span(true) > self.effective_viewport_h() + FIT_EPS
    }
    pub(super) fn hbar_active(&self) -> bool {
        self.show_scrollbar
            && self.axis_has_horizontal()
            && self.viewport_w > 0.0
            && self.bar_span(false) > self.viewport_w + FIT_EPS
    }

    // Magnification adds visual overhang, not scrollable shortcuts. The
    // thumb and its drag mapping follow the resting run throughout the wave.
    fn bar_span(&self, vertical: bool) -> f32 {
        if self.strip && self.strip_rest > 0.0 && vertical != self.horizontal_strip() {
            self.strip_rest
        } else if vertical {
            self.content_h
        } else {
            self.content_w
        }
    }

    fn compact_track(&self) -> bool {
        self.strip && self.overlay && self.bar_margin == 0.0
    }

    // Centre a short position rail under a strip, as on the web. Leave
    // enough travel to drag even the minimum thumb on a narrow surface.
    // Use the same bounds for painting, hover, paging and pointer capture.
    fn track_bounds(&self, track: Rect, vertical: bool) -> Rect {
        let track = self.corners.clear(track, vertical);
        if !self.compact_track() {
            return track;
        }
        let span = if vertical {
            track.height()
        } else {
            track.width()
        };
        let length = (span * 0.45).clamp(3.0 * MIN_THUMB_LEN, 180.0);
        let inset = ((span - length) * 0.5).max(0.0);
        if vertical {
            Rect::new(track.x0, track.y0 + inset, track.x1, track.y1 - inset)
        } else {
            Rect::new(track.x0 + inset, track.y0, track.x1 - inset, track.y1)
        }
    }

    pub(super) fn vertical_track(&self) -> Option<Rect> {
        if !self.vbar_active() {
            return None;
        }
        let (thickness, margin) = (self.bar_thickness, self.bar_margin);
        let x1 = self.rect.x1 - margin;
        let x0 = x1 - thickness;
        let y0 = self.rect.y0 + margin;
        let mut y1 = self.content_viewport_rect().y1 - margin;
        if self.hbar_active() {
            y1 -= thickness + margin;
        }
        let track = self.track_bounds(Rect::new(x0, y0, x1, y1), true);
        if track.height() <= MIN_THUMB_LEN.min(1.0) {
            return None;
        }
        Some(track)
    }

    pub(super) fn horizontal_track(&self) -> Option<Rect> {
        if !self.hbar_active() {
            return None;
        }
        let (thickness, margin) = (self.bar_thickness, self.bar_margin);
        let y1 = self.rect.y1 - margin;
        let y0 = y1 - thickness;
        let x0 = self.rect.x0 + margin;
        let mut x1 = self.rect.x1 - margin;
        if self.vbar_active() {
            x1 -= thickness + margin;
        }
        let track = self.track_bounds(Rect::new(x0, y0, x1, y1), false);
        if track.width() <= MIN_THUMB_LEN.min(1.0) {
            return None;
        }
        Some(track)
    }

    pub(super) fn v_metrics(&self) -> ScrollMetrics {
        ScrollMetrics::new(
            f64::from(self.bar_span(true)),
            f64::from(self.effective_viewport_h()),
            f64::from(self.offset_y),
        )
    }
    pub(super) fn h_metrics(&self) -> ScrollMetrics {
        ScrollMetrics::new(
            f64::from(self.bar_span(false)),
            f64::from(self.viewport_w),
            f64::from(self.offset_x),
        )
    }

    pub(super) fn vertical_thumb(&self) -> Option<Rect> {
        let track = self.vertical_track()?;
        self.vbar.thumb_rect(track, self.v_metrics())
    }

    pub(super) fn horizontal_thumb(&self) -> Option<Rect> {
        let track = self.horizontal_track()?;
        self.hbar.thumb_rect(track, self.h_metrics())
    }

    /// `ScrollAxis::Both` has no single thumb and always returns `None`.
    pub fn thumb_rect(&self, axis: ScrollAxis) -> Option<Rect> {
        match axis {
            ScrollAxis::Vertical => self.vertical_thumb(),
            ScrollAxis::Horizontal => self.horizontal_thumb(),
            ScrollAxis::Both => None,
        }
    }

    pub(super) fn vertical_hover_zone(&self) -> Option<Rect> {
        let t = self.vertical_track()?;
        Some(Rect::new(t.x0 - HOVER_EXPAND, t.y0, self.rect.x1, t.y1))
    }
    pub(super) fn horizontal_hover_zone(&self) -> Option<Rect> {
        let t = self.horizontal_track()?;
        Some(Rect::new(t.x0, t.y0 - HOVER_EXPAND, t.x1, self.rect.y1))
    }

    pub(super) fn bar_pinned(&self) -> bool {
        self.focused
            || self.hold.is_some()
            || self.pointer_near_bar.contains(&true)
            || self.vbar.is_active()
            || self.hbar.is_active()
    }

    /// `now`/`reduce_motion` injected so the fade curve is unit-testable.
    pub(super) fn bar_opacity_at(&self, now: Instant, reduce_motion: bool) -> f32 {
        let held = !self.overlay || reduce_motion || self.bar_pinned();
        tilo_ui_base::scroll::scrollbar::BarFade::opacity(self.last_activity, now, held)
    }

    pub(super) fn bar_opacity(&self, theme: &Theme) -> f32 {
        self.bar_opacity_at(tilo_ui_base::motion::frame_now(), theme.reduce_motion)
    }

    pub(super) fn fade_held(&self) -> bool {
        !self.overlay || self.reduce_motion_active || self.bar_pinned()
    }

    pub(super) fn fade_in_progress_at(&self, now: Instant) -> bool {
        tilo_ui_base::scroll::scrollbar::BarFade::fading(self.last_activity, now, self.fade_held())
    }

    pub(super) fn bar_motion_in_progress(&self) -> bool {
        self.reveals.iter().any(|r| r.needs_frame())
            || self.fade_in_progress_at(tilo_ui_base::motion::frame_now())
    }

    pub(super) fn fade_start_deadline_at(&self, now: Instant) -> Option<Instant> {
        tilo_ui_base::scroll::scrollbar::BarFade::fade_deadline(
            self.last_activity,
            now,
            self.fade_held(),
        )
    }

    /// Once the fade deadline passes, the compositor still needs one frame to
    /// replace the last visible thumb with the transparent scene. The opaque
    /// hold is neither an animation nor an expired fade.
    pub(super) fn needs_terminal_fade_frame_at(&self, now: Instant) -> bool {
        self.terminal_bar_damage.get()
            || (self.bar_visible_last_draw.get()
                && !self.fade_held()
                && tilo_ui_base::scroll::scrollbar::BarFade::finished(self.last_activity, now))
    }

    pub(super) fn needs_terminal_fade_frame(&self) -> bool {
        self.needs_terminal_fade_frame_at(tilo_ui_base::motion::frame_now())
    }

    pub(super) fn advance_hold(&mut self, now: Instant) {
        let Some(hold) = self.hold else { return };
        if now < hold.next_at {
            return;
        }
        if let Some(h) = &mut self.hold {
            h.next_at = deadline_after(now, HOLD_REPEAT_MS);
        }
        let page = if hold.vertical {
            self.effective_viewport_h() * PAGE_FRACTION
        } else {
            self.viewport_w * PAGE_FRACTION
        };
        let reached = if hold.vertical {
            match self.vertical_thumb() {
                Some(thumb) => {
                    thumb.contains(hold.anchor)
                        || (hold.dir > 0.0 && thumb.y1 >= hold.anchor.y)
                        || (hold.dir < 0.0 && thumb.y0 <= hold.anchor.y)
                }
                None => true,
            }
        } else {
            match self.horizontal_thumb() {
                Some(thumb) => {
                    thumb.contains(hold.anchor)
                        || (hold.dir > 0.0 && thumb.x1 >= hold.anchor.x)
                        || (hold.dir < 0.0 && thumb.x0 <= hold.anchor.x)
                }
                None => true,
            }
        };
        if reached {
            return;
        }
        if hold.vertical {
            self.scroll_by(0.0, f32_of_f64(hold.dir) * page);
        } else {
            self.scroll_by(f32_of_f64(hold.dir) * page, 0.0);
        }
    }

    pub(super) fn faded_edges(&self) -> Vec<tilo_ui_base::surface::ContentEdge> {
        use tilo_ui_base::surface::ContentEdge;
        let mut edges = Vec::new();
        if !self.edge_fade {
            return edges;
        }
        if self.axis_has_vertical() {
            if self.offset_y > FIT_EPS {
                edges.push(ContentEdge::Top);
            }
            if self.max_offset_y() - self.offset_y > FIT_EPS {
                edges.push(ContentEdge::Bottom);
            }
        }
        if self.axis_has_horizontal() {
            let max_x = (self.content_w - self.viewport_w).max(0.0);
            if self.offset_x > FIT_EPS {
                edges.push(ContentEdge::Leading);
            }
            if max_x - self.offset_x > FIT_EPS {
                edges.push(ContentEdge::Trailing);
            }
        }
        edges
    }

    fn fade_band(&self, area: Rect, edge: tilo_ui_base::surface::ContentEdge) -> Rect {
        use tilo_ui_base::surface::{ContentEdge, content_edge_fade_band};
        let mut band = content_edge_fade_band(area, edge);
        if self.strip {
            // The mask recedes with the last tile, independent of scrollbar
            // thickness. A small overflow should never dim a whole control.
            let inset = f64::from(match edge {
                ContentEdge::Top => self.offset_y,
                ContentEdge::Bottom => self.max_offset_y() - self.offset_y,
                ContentEdge::Leading => self.offset_x,
                ContentEdge::Trailing => self.content_w - self.viewport_w - self.offset_x,
            })
            .max(0.0);
            // Use the same balance as the lift, including its release.
            // Only the edge beside the raised shortcut yields its fade.
            let bias = 1.0 - 2.0 * self.strip_balance;
            let near = match edge {
                ContentEdge::Top | ContentEdge::Leading => bias,
                ContentEdge::Bottom | ContentEdge::Trailing => -bias,
            };
            let width = tilo_ui_base::surface::CONTENT_FADE_PX;
            let reveal = near.max(0.0) * (self.strip_lift * 4.0).min(1.0);
            let inset = inset.min(width - (width - 4.0) * reveal);
            match edge {
                ContentEdge::Top => band.y1 = band.y1.min(band.y0 + inset),
                ContentEdge::Bottom => band.y0 = band.y0.max(band.y1 - inset),
                ContentEdge::Leading => band.x1 = band.x1.min(band.x0 + inset),
                ContentEdge::Trailing => band.x0 = band.x0.max(band.x1 - inset),
            }
        }
        band
    }

    /// What this view paints over its content inside `clip` that does not
    /// move with it: its bars' tracks and the bands its edge fades cover.
    pub(super) fn copy_overlays(&self, clip: Rect) -> Vec<Rect> {
        let mut overlays: Vec<Rect> = [self.vertical_track(), self.horizontal_track()]
            .into_iter()
            .flatten()
            .collect();
        if self.edge_fade {
            // A copied frame can contain any part of the previous mask,
            // including a wider band than the current scroll distance.
            use tilo_ui_base::surface::{ContentEdge, content_edge_fade_band};
            if self.axis_has_vertical() {
                overlays.push(content_edge_fade_band(clip, ContentEdge::Top));
                overlays.push(content_edge_fade_band(clip, ContentEdge::Bottom));
            }
            if self.axis_has_horizontal() {
                overlays.push(content_edge_fade_band(clip, ContentEdge::Leading));
                overlays.push(content_edge_fade_band(clip, ContentEdge::Trailing));
            }
        }
        overlays
    }

    pub(super) fn draw_edge_fades(&self, scene: &mut Scene, transform: Affine, theme: &Theme) {
        let edges = self.faded_edges();
        if edges.is_empty() {
            return;
        }
        let mut area = self.content_viewport_rect();
        if self.reserve_vertical {
            area.x1 -= f64::from(self.content_gutter);
        }
        if self.reserve_horizontal {
            area.y1 -= f64::from(self.content_gutter);
        }
        let ground = theme.tokens.colors.surfaces.content;
        for edge in edges {
            let band = self.fade_band(area, edge);
            if self.strip {
                super::mask_edge(scene, transform, band, edge, theme);
            } else {
                tilo_ui_base::surface::paint_content_edge_fade(
                    scene, transform, band, edge, ground,
                );
            }
        }
    }

    pub(super) fn draw_scrollbars(&self, scene: &mut Scene, transform: Affine, theme: &Theme) {
        let fade = self.bar_opacity(theme);
        // Only the transient part needs a final damage frame. Counting
        // the resting marker here would keep waking the compositor.
        let bright = self.show_scrollbar && fade > 0.003;
        if self.bar_visible_last_draw.replace(bright) && !bright {
            self.terminal_bar_damage.set(true);
        }
        // A strip can end exactly between controls. Retain a quiet thumb
        // when it overflows at rest, never just because a face grew.
        let span = if self.horizontal_strip() {
            self.viewport_w
        } else {
            self.viewport_h
        };
        let opacity = if self.strip && self.strip_rest > span + FIT_EPS {
            0.45 + 0.55 * fade
        } else {
            fade
        };
        let visible = self.show_scrollbar && opacity > 0.003;
        for (index, (track, thumb, active)) in [
            (
                self.vertical_track(),
                self.vertical_thumb(),
                self.vbar.is_active(),
            ),
            (
                self.horizontal_track(),
                self.horizontal_thumb(),
                self.hbar.is_active(),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let reveal = &self.reveals[index];
            // Damage may be collected after the last moving sample.
            if reveal.needs_frame() {
                self.terminal_bar_damage.set(true);
            }
            let (true, Some(track), Some(thumb)) = (visible, track, thumb) else {
                reveal.clear();
                continue;
            };
            let vertical = index == 0;
            let near = active
                || self.pointer_near_bar[index]
                || self.hold.is_some_and(|hold| hold.vertical == vertical);
            let progress = reveal.progress(theme, near);
            let compact = self.compact_track();
            if compact || progress > 0.0 {
                let (track, strength) = if compact {
                    // Even at rest the rail shows how far the strip continues.
                    (scrollbar::strip_thumb_face(track, vertical, progress), 1.0)
                } else {
                    (track, opacity * f32_of_f64(progress))
                };
                let track_color = scrollbar::track_color(theme).with_alpha_factor(strength);
                scene.fill(
                    vello::peniko::Fill::NonZero,
                    transform,
                    track_color,
                    None,
                    &RoundedRect::from_rect(track, self.bar_thickness / 2.0),
                );
            }
            let thumb = if compact {
                scrollbar::strip_thumb_face(thumb, vertical, progress)
            } else {
                scrollbar::thumb_face(thumb, vertical, progress)
            };
            let radius = thumb.width().min(thumb.height()) / 2.0;
            let color =
                scrollbar::thumb_color(theme, active || self.focused).with_alpha_factor(opacity);
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                color,
                None,
                &RoundedRect::from_rect(thumb, radius),
            );
        }
    }
}
