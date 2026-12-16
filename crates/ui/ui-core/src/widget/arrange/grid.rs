//! `grid(min:)` and `grid(columns:)`: the responsive grid.

use taffy::style_helpers::{fr, length, minmax, repeat};
use taffy::{Size, Style};

use super::arranged::{Arranged, Layout, Part, Resolved, lead_container, wrapper_style};
use super::units::{Axis, columns_for};
use tilo_ui_base::tokens::Rhythm;
use tilo_ui_base::widget::Length;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Columns {
    /// As many equal columns of at least this width as fit.
    AtLeast(Length),
    Fixed(u16),
    /// This many, each never narrower than its content: a column keeps what it holds whole
    /// and the grid overflows when the space does not hold it, rather than squeezing a cell
    /// to a sliver of itself. What overflow the owner handles (a bar gives parts up).
    FixedKeepingContent(u16),
}

pub struct GridLayout {
    columns: Columns,
    gap: Rhythm,
    count: u16,
    /// How many items the grid holds: a row never has more columns than items, so a few cards
    /// share the whole width instead of leaving empty columns beside them.
    items: usize,
    /// Each item as tall as its content rather than its row: a dashboard's cards of different
    /// lengths, which would otherwise stand with empty space under the shorter ones.
    hug: bool,
    hug_center: bool,
}

impl GridLayout {
    #[must_use]
    pub fn count_for(&self, width: f32, resolved: &Resolved) -> u16 {
        match self.columns {
            Columns::Fixed(count) | Columns::FixedKeepingContent(count) => count.max(1),
            Columns::AtLeast(min) => {
                let found = columns_for(width, min.resolve(resolved.rem), resolved.gap(self.gap));
                let kept = found.max(1).min(self.items.max(1));
                u16::try_from(kept).unwrap_or(u16::MAX)
            }
        }
    }

    #[must_use]
    pub const fn columns(&self) -> u16 {
        self.count
    }
}

impl Layout for GridLayout {
    fn name(&self) -> &'static str {
        "Grid"
    }

    fn items(&mut self, count: usize) {
        self.items = count;
    }

    fn container(&self, resolved: &Resolved, lead: f32) -> Style {
        let gap = length(resolved.gap(self.gap));
        // A column that keeps its content takes at least its min-content width: the grid
        // overflows rather than squeezing what a cell holds.
        let min = match self.columns {
            Columns::FixedKeepingContent(_) => taffy::style_helpers::min_content(),
            Columns::Fixed(_) | Columns::AtLeast(_) => length(0.0_f32),
        };
        lead_container(
            Style {
                display: taffy::Display::Grid,
                grid_template_columns: if self.hug_center {
                    let side = minmax(min, fr(1.0_f32));
                    vec![repeat(
                        1,
                        vec![side, taffy::style_helpers::max_content(), side],
                    )]
                } else {
                    vec![repeat(self.count.max(1), vec![minmax(min, fr(1.0_f32))])]
                },
                grid_auto_rows: vec![taffy::style_helpers::auto()],
                align_items: Some(if self.hug {
                    taffy::AlignItems::Start
                } else {
                    taffy::AlignItems::Stretch
                }),
                gap: Size {
                    width: gap,
                    height: gap,
                },
                min_size: Size {
                    width: length(0.0_f32),
                    height: taffy::Dimension::auto(),
                },
                size: Size {
                    width: taffy::style_helpers::percent(1.0_f32),
                    height: taffy::Dimension::auto(),
                },
                ..Style::default()
            },
            lead,
            self.leading(),
        )
    }
    fn part(&self, _index: usize, part: &Part, resolved: &Resolved) -> Style {
        let mut style = wrapper_style();
        part.fit.apply(&mut style, Axis::Inline, resolved.rem);
        let span = part.span.clamp(1, self.count.max(1));
        style.grid_column = taffy::Line {
            start: taffy::GridPlacement::Span(span),
            end: taffy::GridPlacement::Auto,
        };
        style
    }

    fn settles(&self) -> bool {
        true
    }

    fn settle(&mut self, allocated: Size<f32>, resolved: &Resolved) -> bool {
        let count = self.count_for(allocated.width, resolved);
        let changed = count != self.count;
        self.count = count;
        changed
    }
}

/// A responsive grid. Items fill the columns; an item may span several.
pub type Grid = Arranged<GridLayout>;

impl Arranged<GridLayout> {
    /// As many equal columns of at least `min` as fit: one column on a phone, five on a monitor,
    /// with no breakpoints.
    #[must_use]
    pub fn auto(min: Length) -> Self {
        Self::with_layout(GridLayout {
            columns: Columns::AtLeast(min),
            gap: Rhythm::Sibling,
            count: 1,
            items: usize::MAX,
            hug: false,
            hug_center: false,
        })
    }

    #[must_use]
    pub fn columns(count: u16) -> Self {
        Self::with_layout(GridLayout {
            columns: Columns::Fixed(count),
            gap: Rhythm::Sibling,
            count: count.max(1),
            items: usize::MAX,
            hug: false,
            hug_center: false,
        })
    }

    /// A fixed number of columns, each never narrower than what it holds: the grid overflows
    /// where the space does not hold its content, instead of squeezing a cell.
    #[must_use]
    pub fn columns_keeping_content(count: u16) -> Self {
        Self::with_layout(GridLayout {
            columns: Columns::FixedKeepingContent(count),
            gap: Rhythm::Sibling,
            count: count.max(1),
            items: usize::MAX,
            hug: false,
            hug_center: false,
        })
    }

    /// Fit the middle group to its contents. Equal outer tracks keep a
    /// short clock centred and leave the remaining width for navigation.
    pub(crate) fn balanced_bar() -> Self {
        let mut grid = Self::columns_keeping_content(3);
        grid.layout.hug_center = true;
        grid
    }

    /// Items as tall as their content, each at the top of its row.
    #[must_use]
    pub const fn hugging(mut self) -> Self {
        self.layout.hug = true;
        self
    }

    #[must_use]
    pub const fn gap(mut self, gap: Rhythm) -> Self {
        self.layout.gap = gap;
        self
    }

    #[must_use]
    pub fn push_span(mut self, child: tilo_ui_base::widget::Element, span: u16) -> Self {
        let mut part = Part::new(child);
        part.span = span.max(1);
        self.parts.push(part);
        self
    }
}
