//! A [`super::VirtualList`] whose rows stand in columns: a grid of cards that costs the cards on
//! screen. The mounted rows are the cells of one layout grid, with a node standing in for the rows
//! above them and one for the rows below, and the number of columns is set as the solve styles the
//! list for its width: the cards a row holds follow from the width in the solve that lays them out.
//!
//! The list's geometry stays one row after another. Each card counts a share of the height of the
//! line it stands in, so the lines come to their measured heights and a line starts where its first
//! card does.
use std::cell::Cell;
use std::ops::Range;

use taffy::style_helpers::{fr, length, line, minmax, percent};
use taffy::{Dimension, NodeId};

use super::{ListKey, VirtualRows, px};
use tilo_ui_base::widget::layout::Styles;

/// How many columns a grid list holds, and the gap between them: written by what knows the width
/// the list is solved at (the grid that hosts it), and read by the list as it styles its columns.
#[derive(Debug)]
pub struct GridColumns {
    count: Cell<usize>,
    gap: Cell<f64>,
    row_gap: Cell<f64>,
}

impl GridColumns {
    #[must_use]
    pub fn new() -> Self {
        Self {
            count: Cell::new(1),
            gap: Cell::new(0.0),
            row_gap: Cell::new(0.0),
        }
    }

    /// How many columns the list holds, one at least.
    #[must_use]
    pub fn count(&self) -> usize {
        self.count.get().max(1)
    }

    pub fn set_count(&self, count: usize) {
        self.count.set(count.max(1));
    }

    pub fn set_gap(&self, gap: f64) {
        self.gap.set(gap.max(0.0));
    }

    pub fn set_row_gap(&self, gap: f64) {
        self.row_gap.set(gap.max(0.0));
    }

    fn gap(&self) -> f64 {
        self.gap.get()
    }
}

impl Default for GridColumns {
    fn default() -> Self {
        Self::new()
    }
}

/// What a grid list keeps of its columns.
pub(super) struct ListGrid {
    pub(super) columns: std::rc::Rc<GridColumns>,
    /// The columns the rows' heights are kept for: their shares of the lines they stand in.
    pub(super) kept: usize,
    /// How tall a line of cards is taken to be before it is measured.
    pub(super) line_estimate: f64,
    /// The node standing in for the lines above the mounted ones.
    pub(super) above: Option<NodeId>,
}

impl VirtualRows {
    /// Stand the rows in as many columns as `columns` says, a line of cards to a row of the grid.
    #[must_use]
    pub fn in_grid(mut self, columns: std::rc::Rc<GridColumns>) -> Self {
        let count = columns.count();
        let line_estimate = self.viewport.estimated_height();
        self.viewport
            .set_estimated_height(line_estimate / f64_of(count));
        self.grid = Some(ListGrid {
            columns,
            kept: count,
            line_estimate,
            above: None,
        });
        self
    }

    /// The columns the rows' heights are kept for, one for a list that is no grid.
    pub(super) fn grid_columns(&self) -> usize {
        self.grid.as_ref().map_or(1, |grid| grid.kept)
    }

    /// Where an arrow moves the keyboard in a grid: Up and Down a line of cards, to the card in the
    /// same column (Down to the last card when the line below ends before that column), Left and
    /// Right one card. `None` for a list that is no grid, or a key that is no arrow.
    pub(super) fn grid_step(&mut self, key: &winit::keyboard::Key, extend: bool) -> Option<bool> {
        use winit::keyboard::{Key, NamedKey};
        let columns = self.grid.as_ref()?.columns.count().max(1);
        let last = self.model.len().checked_sub(1)?;
        let current = self
            .focused_key
            .clone()
            .and_then(|key| self.model.index_of(&key));
        let to = match (key, current) {
            (
                Key::Named(
                    NamedKey::ArrowDown
                    | NamedKey::ArrowUp
                    | NamedKey::ArrowLeft
                    | NamedKey::ArrowRight,
                ),
                None,
            ) => 0,
            (Key::Named(NamedKey::ArrowDown), Some(at)) => {
                if at / columns == last / columns {
                    at
                } else {
                    at.saturating_add(columns).min(last)
                }
            }
            (Key::Named(NamedKey::ArrowUp), Some(at)) => at.checked_sub(columns).unwrap_or(at),
            (Key::Named(NamedKey::ArrowRight), Some(at)) => at.saturating_add(1).min(last),
            (Key::Named(NamedKey::ArrowLeft), Some(at)) => at.saturating_sub(1),
            _ => return None,
        };
        Some(self.focus_index(to, extend))
    }

    /// Where the row `index` stands from the top of the rows: for a grid, the top of its line.
    pub(super) fn row_top(&self, index: usize) -> f64 {
        let columns = self.grid_columns();
        self.viewport
            .item_top(index - index % columns)
            .unwrap_or_default()
    }

    /// `range` widened to whole lines of the grid.
    pub(super) fn whole_lines(&self, range: Range<usize>) -> Range<usize> {
        let columns = self.grid_columns();
        if columns <= 1 || range.is_empty() {
            return range;
        }
        let count = self.model.len();
        let start = range.start - range.start % columns;
        let end = range
            .end
            .div_ceil(columns)
            .saturating_mul(columns)
            .min(count);
        start..end.max(start)
    }

    /// The columns the list holds now differ from the ones its heights were kept for: what it knew
    /// of each line no longer stands, and the rows are taken at the estimate again, the row the
    /// person reads kept where it was.
    pub(super) fn keep_columns(&mut self) -> bool {
        let Some(grid) = self.grid.as_mut() else {
            return false;
        };
        let count = grid.columns.count();
        if count == grid.kept {
            return false;
        }
        grid.kept = count;
        let estimate = grid.line_estimate / f64_of(count);
        let anchor = self.capture_anchor();
        let len = self.model.len();
        self.viewport.reconcile(len, |_| None, anchor.as_ref());
        self.viewport.set_estimated_height(estimate);
        true
    }

    /// Take the heights the solve gave the mounted cards: each line is as tall as its tallest
    /// card, and each card counts its share of it.
    pub(super) fn measure_lines(&mut self, measured: Vec<(usize, ListKey, f64)>) {
        let columns = self.grid_columns();
        let len = self.model.len();
        let gap = self
            .grid
            .as_ref()
            .map_or(0.0, |grid| grid.columns.row_gap.get());
        let mut at = 0;
        let mut shares = Vec::with_capacity(measured.len());
        while at < measured.len() {
            let line = measured[at].0 / columns;
            let end = measured[at..]
                .iter()
                .position(|(index, ..)| index / columns != line)
                .map_or(measured.len(), |past| at + past);
            let height = measured[at..end]
                .iter()
                .map(|(_, _, height)| *height)
                .fold(0.0, f64::max);
            // The last line of the grid shares its height between the cards it has.
            let first = line * columns;
            let cards = if first + columns > len {
                len - first
            } else {
                columns
            };
            // The viewport owns the pitch, including space between mounted
            // bands. Keep it outside the cards and off the final line.
            let after = if first + cards < len { gap } else { 0.0 };
            let share = (height + after) / f64_of(cards.max(1));
            for (index, key, _) in measured[at..end].iter().cloned() {
                shares.push((index, key, share.max(1.0)));
            }
            at = end;
        }
        self.viewport.measure_all(shares);
    }

    /// The grid's own style: as many equal columns as it holds, its rows in them, and the room a
    /// list keeps at its sides.
    pub(super) fn grid_style(&self, mut style: taffy::Style, columns: usize) -> taffy::Style {
        let Some(grid) = self.grid.as_ref() else {
            return style;
        };
        let columns = columns.max(1);
        style.display = taffy::Display::Grid;
        style.grid_template_columns = vec![taffy::style_helpers::repeat(
            u16::try_from(columns).unwrap_or(u16::MAX),
            vec![minmax(length(0.0_f32), fr(1.0_f32))],
        )];
        // Each mounted line is as tall as its kept height, so the room below them starts where
        // those heights end, and the list ends where its rows do rather than a pixel past: the
        // room above the lines, then a row a line. The room below is an implicit row after them.
        let mut rows = Vec::with_capacity(self.mounted.len() / columns + 2);
        rows.push(taffy::style_helpers::auto());
        for line in self.mounted.chunks(columns) {
            if let Some(row) = line.first() {
                rows.push(length(px(self.line_height(columns, row.index))));
            }
        }
        style.grid_template_rows = rows;
        style.grid_auto_rows = vec![taffy::style_helpers::auto()];
        // The rows stand at the top of the list whatever room it was given.
        style.align_content = Some(taffy::AlignContent::Start);
        style.gap = taffy::Size {
            width: length(px(grid.columns.gap())),
            height: length(0.0_f32),
        };
        style.align_items = Some(taffy::AlignItems::Start);
        style.padding = taffy::Rect {
            left: length(px(self.lead)),
            right: length(px(self.trailing_inset())),
            top: length(0.0_f32),
            bottom: length(0.0_f32),
        };
        style
    }

    /// A node of the grid that spans every column: the room above the mounted lines, or below.
    pub(super) fn spanning_style(height: f64) -> taffy::Style {
        taffy::Style {
            size: taffy::Size {
                width: percent(1.0_f32),
                height: Dimension::length(px(height.max(0.0))),
            },
            grid_column: taffy::Line {
                start: line(1),
                end: line(-1),
            },
            flex_shrink: 0.0,
            ..taffy::Style::default()
        }
    }

    /// How tall the line the row at `index` stands in is at `columns`, as the kept heights have
    /// it: the cards of a line each count their share of it, and the line ends where the next one
    /// starts.
    fn line_height(&self, columns: usize, index: usize) -> f64 {
        let first = index - index % columns;
        let top = self.viewport.item_top(first).unwrap_or_default();
        let bottom = self
            .viewport
            .item_top(first + columns)
            .unwrap_or_else(|| self.mounted_bottom());
        (bottom - top).max(0.0)
    }

    /// Where the mounted rows of a grid end, as its heights have them.
    pub(super) fn mounted_bottom(&self) -> f64 {
        let end = self.mounted_range.end;
        self.viewport
            .item_top(end)
            .unwrap_or_else(|| self.viewport.content_extent() - self.viewport.edges().1)
    }

    /// Stand the mounted cards in the grid, after the room above them.
    pub(super) fn place_cards(&self, taffy: &mut impl Styles) {
        let Some(grid) = self.grid.as_ref() else {
            return;
        };
        let above = grid.above;
        let first = self.mounted.first().map(|row| row.index);
        for row in &self.mounted {
            let Some(child) = row.node else {
                continue;
            };
            let Some(current) = taffy.style_of(child) else {
                continue;
            };
            let mut style = current.clone();
            style.position = taffy::Position::Relative;
            style.inset = taffy::Rect::auto();
            style.margin = taffy::Rect::zero();
            style.size.width = Dimension::auto();
            style.flex_shrink = 0.0;
            if style != *current {
                let _ = taffy.set_style_of(child, style);
            }
        }
        if let Some(above) = above {
            let top = first.map_or(0.0, |first| self.row_top(first));
            let _ = taffy.set_style_of(above, Self::spanning_style(top));
        }
    }

    /// Style the grid for the width the solve lays it out at: the columns that width holds, and the
    /// room above and below the mounted cards as tall as those columns make them.
    pub(super) fn style_grid_for_width(
        &self,
        styles: &mut taffy::Restyle<'_>,
        width: taffy::AvailableSpace,
    ) {
        let Some(node) = self.layout_node else {
            return;
        };
        let Some(grid) = self.grid.as_ref() else {
            return;
        };
        let columns = grid.columns.count();
        let (kept, line_estimate, above) = (grid.kept, grid.line_estimate, grid.above);
        if let Some(current) = styles.style_of(node) {
            let style = self.grid_style(current.clone(), columns);
            if style != *current {
                let _ = styles.set_style_of(node, style);
            }
        }
        // Each card is a column wide: the solve measures it at that width, not at every width the
        // grid's tracks are worked out from.
        let card = match width {
            taffy::AvailableSpace::Definite(width) => {
                let room = f64::from(width) - self.lead - self.trailing_inset();
                let gaps = grid.columns.gap() * f64_of(columns.saturating_sub(1));
                Dimension::length(px(((room - gaps) / f64_of(columns)).floor().max(0.0)))
            }
            _ => Dimension::auto(),
        };
        for row in &self.mounted {
            let Some(child) = row.node else {
                continue;
            };
            if let Some(current) = styles.style_of(child)
                && current.size.width != card
            {
                let mut style = current.clone();
                style.size.width = card;
                let _ = styles.set_style_of(child, style);
            }
        }
        let first = self.mounted.first().map_or(0, |row| row.index);
        if columns == kept {
            // At the columns its heights were kept for, the rooms above and below the mounted
            // cards are what the heights make them, whatever a probe at another width set them to.
            let rooms = [
                above.map(|above| (above, Self::spanning_style(self.row_top(first)))),
                self.natural.map(|natural| (natural, self.natural_style())),
            ];
            for (room, style) in rooms.into_iter().flatten() {
                if styles.style_of(room) != Some(&style) {
                    let _ = styles.set_style_of(room, style);
                }
            }
            return;
        }
        // At other columns than its heights were kept for, the lines above and below the mounted
        // cards are taken at the estimate.
        let len = self.model.len();
        let rest = len.saturating_sub(self.mounted_range.end);
        let per_card = line_estimate / f64_of(columns);
        if let Some(above) = above {
            let _ = styles.set_style_of(above, Self::spanning_style(f64_of(first) * per_card));
        }
        if let Some(natural) = self.natural {
            let below = f64_of(rest) * per_card;
            let end = if self.fit_rows {
                f64::INFINITY
            } else {
                super::NATURAL_MOST
            };
            let _ = styles.set_style_of(natural, Self::spanning_style(below.min(end)));
        }
    }
}

fn f64_of(value: usize) -> f64 {
    tilo_ui_base::num::f64_of_usize(value)
}
