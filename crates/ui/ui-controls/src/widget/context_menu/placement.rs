//! Where a menu's panel stands: below the item it opened from, or above it where below has less
//! height, kept inside the window and on the display's pixels the frame draws on.

use super::{
    ANCHOR_GAP, ContextMenu, PADDING, PanelAlign, PopoverSide, ROW_HEIGHT, Rect, floating_surface,
};

impl ContextMenu {
    pub(super) fn can_hover_submenu(&self, menu: &mut Self) -> bool {
        self.viewport.is_none_or(|window| {
            let theme = self.list.theme();
            let viewport = window.inset(-PADDING);
            if !fits_beside(self.rect, super::minimum_width(theme), viewport) {
                return false;
            }
            tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
                menu.layout_within(text, theme);
            });
            fits_beside(self.rect, menu.measured_width, viewport)
        })
    }

    /// Stand the rows in the panel as it is now: a box that no longer holds
    /// them scrolls them back inside it.
    pub(super) fn place_scroll(&mut self) {
        if self.anchor.is_none() {
            return;
        }
        self.list.set_rect(self.rect);
    }

    /// Mirrors the `build_layout` + `apply_layout` geometry without a taffy
    /// round-trip. A no-op when the menu has never been positioned. Lets a
    /// standalone consumer (one that owns a `ContextMenu` as a field rather
    /// than a tree node) hit-test and draw the menu directly.
    pub fn layout_at_position(&mut self) {
        let was = self.rect;
        self.place_at_position();
        if self.rect != was {
            self.dirty = true;
        }
    }

    /// The panel's box for the state it is in.
    ///
    /// One placement for every way a menu opens: below its anchor, or above
    /// it where below has less height, hugging the anchor's leading edge,
    /// kept inside the window, and on the device pixels the frame draws on.
    fn place_at_position(&mut self) {
        let Some(anchor) = self.anchor else {
            return;
        };
        let Some(viewport) = self.viewport else {
            // Not in a window yet (opened between frames): stand it at the
            // anchor's leading edge until the first paint places it in the
            // window it is presented in.
            let height =
                PADDING * 2.0 + self.query_height() + self.content_height().max(ROW_HEIGHT);
            let width = self.legacy_width();
            self.rect = floating_surface::on_device_pixels(Rect::new(
                anchor.x0,
                anchor.y0,
                anchor.x0 + width,
                anchor.y0 + height,
            ));
            self.place_scroll();
            return;
        };
        // Every anchored floating panel keeps the same air from the
        // window's edges (`floating_surface::viewport_margin`, the `s2`
        // step), popovers and menus alike. A window too small for the
        // menu and its air gives up the air first, on that axis only.
        let full = self.content_height() + PADDING * 2.0 + self.query_height();
        let margin_x = PADDING
            .min((viewport.width() - self.measured_width) / 2.0)
            .max(0.0);
        let margin_y = PADDING.min((viewport.height() - full) / 2.0).max(0.0);
        let viewport = Rect::new(
            viewport.x0 + margin_x,
            viewport.y0 + margin_y,
            viewport.x1 - margin_x,
            viewport.y1 - margin_y,
        );
        let width = self.measured_width.min(viewport.width().max(0.0));
        let nested = matches!(self.side, PopoverSide::Left | PopoverSide::Right);
        if nested && fits_beside(anchor, width, viewport) {
            // A nested menu opens beside its row, its first row level
            // with it: the panel starts one inset above the row.
            let height = full.min(viewport.height().max(0.0));
            let row = anchor.inflate(0.0, PADDING);
            self.rect = floating_surface::on_device_pixels(
                floating_surface::place_aligned(
                    row,
                    (width, height),
                    self.side,
                    PanelAlign::Leading,
                    0.0,
                    viewport,
                )
                .0,
            );
            self.place_scroll();
            return;
        }
        // Without room on either side, open above or below the parent row.
        // Touch its edge so the pointer can enter without crossing another row.
        let gap = if nested || is_point(anchor) {
            0.0
        } else {
            ANCHOR_GAP
        };
        let below = floating_surface::anchored_extent(anchor, PopoverSide::Below, gap, viewport);
        let above = floating_surface::anchored_extent(anchor, PopoverSide::Above, gap, viewport);
        // A menu opened from a control or a row stands beside it, on the side with room for it.
        // A submenu keeps the parent row clear and scrolls if needed. A top-level menu taller
        // than either side stands whole over what opened it when it fits the window, otherwise
        // it takes the taller side and scrolls its rows. A menu opened at the pointer has
        // no control to keep clear: it opens from the point, covers it where the window's edge
        // leaves no width, and never jumps to the point's other side.
        let spare = if below >= full {
            below
        } else {
            below.max(above)
        };
        let one_row = (self.row_height + PADDING * 2.0).min(full);
        let fits_window = full <= viewport.height() + 0.5;
        let beside = spare >= one_row && (nested || (gap > 0.0 && (spare >= full || !fits_window)));
        let (rect, side) = if beside {
            let height = full.min(spare).min(viewport.height().max(0.0));
            floating_surface::place_aligned(
                anchor,
                (width, height),
                PopoverSide::Below,
                self.align,
                gap,
                viewport,
            )
        } else {
            let height = full.min(viewport.height().max(0.0));
            let x = anchor
                .x0
                .clamp(viewport.x0, (viewport.x1 - width).max(viewport.x0));
            let y = anchor
                .y0
                .clamp(viewport.y0, (viewport.y1 - height).max(viewport.y0));
            (Rect::new(x, y, x + width, y + height), PopoverSide::Below)
        };
        // Rows the panel cannot show at once scroll within it, and the panel
        // ends with the last row it shows whole: a row cut down to a sliver
        // at its edge is a target a person can see but cannot aim at.
        let rect = self.whole_last_row(rect, nested && side == PopoverSide::Above);
        // Narrowed by a query, it keeps the top edge it opened with and
        // gives up height at the bottom: the field stays put.
        let rect = match self.pinned_top {
            Some(top) if top + rect.height() <= viewport.y1 + 0.5 => {
                Rect::new(rect.x0, top, rect.x1, top + rect.height())
            }
            _ => rect,
        };
        self.rect = floating_surface::on_device_pixels(rect);
        self.place_scroll();
    }

    /// `rect` with the panel's body cut back to the last row it holds whole, when it holds more
    /// rows than fit: what it cannot show scrolls in instead of being half-shown.
    fn whole_last_row(&self, rect: Rect, keep_bottom: bool) -> Rect {
        let spare = self.body_height(rect.height());
        if self.content_height() <= spare + 0.5 {
            return rect;
        }
        let mut whole = 0.0;
        for &index in &self.shown {
            let height = self.item_height(index);
            if whole + height > spare + 0.5 {
                break;
            }
            whole += height;
        }
        if whole <= 0.0 {
            return rect;
        }
        let height = whole + PADDING * 2.0 + self.query_height();
        // When opening upward, trim the far edge. A gap at the opener
        // exposes another parent row and crossing it closes the submenu.
        if keep_bottom {
            Rect::new(rect.x0, rect.y1 - height, rect.x1, rect.y1)
        } else {
            Rect::new(rect.x0, rect.y0, rect.x1, rect.y0 + height)
        }
    }

    /// The height a panel of `height` gives its rows: what is left of it under the query field
    /// and its own air.
    fn body_height(&self, height: f64) -> f64 {
        (height - PADDING * 2.0 - self.query_height()).max(0.0)
    }
}

fn fits_beside(anchor: Rect, width: f64, viewport: Rect) -> bool {
    anchor.x0 - viewport.x0 >= width || viewport.x1 - anchor.x1 >= width
}

/// A box with no area: the point a pointer opened a menu at.
pub(super) fn is_point(at: Rect) -> bool {
    at.width() == 0.0 && at.height() == 0.0
}
