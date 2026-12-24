//! `layers`: children drawn on top of each other, each at one of nine logical positions.

use taffy::style_helpers::{fr, length, line, minmax, percent};
use taffy::{Size, Style};

use super::Side;
use super::arranged::{Arranged, Layout, Part, Resolved, lead_container, wrapper_style};
use super::units::{At, Axis, Direction};

pub struct LayersLayout {
    direction: Direction,
    straddling: Vec<usize>,
    toolbar: Option<At>,
}

impl Layout for LayersLayout {
    const LAYERED: bool = true;

    fn name(&self) -> &'static str {
        "Layers"
    }

    fn container(&self, _resolved: &Resolved, lead: f32) -> Style {
        // Measure the body at the actual column width so wrapping contributes
        // to the row's natural height.
        // An intrinsic grid pass can instead return the unwrapped height.
        if self.toolbar.is_some() {
            let mut style = wrapper_style();
            if self.toolbar == Some(At::Trailing) {
                // Inline controls also contribute their height, even on a one-line row.
                style.flex_direction = self.direction.row();
            }
            return lead_container(style, lead, self.leading());
        }
        lead_container(
            Style {
                display: taffy::Display::Grid,
                grid_template_columns: vec![minmax(length(0.0_f32), fr(1.0_f32))],
                // As tall as the tallest layer where the layers' height is open (a card's image
                // under its badge), and no taller than a height they are given (a window's shell):
                // a layer longer than that scrolls or overflows inside it, never the cell.
                grid_template_rows: vec![minmax(length(0.0_f32), fr(1.0_f32))],
                min_size: Size {
                    width: length(0.0_f32),
                    height: taffy::Dimension::auto(),
                },
                ..Style::default()
            },
            lead,
            self.leading(),
        )
    }

    fn leading(&self) -> Side {
        match self.direction {
            Direction::Rtl => Side::Trailing,
            Direction::Ltr => Side::Leading,
        }
    }

    fn part(&self, _index: usize, part: &Part, resolved: &Resolved) -> Style {
        let mut style = wrapper_style();
        part.fit.apply(&mut style, Axis::Inline, resolved.rem);
        // A layer that fills takes the whole cell. A grid child's flex-grow says
        // nothing, so the fill is a width the cell resolves, and the layer keeps
        // its own height (a bar at the top is as tall as the bar).
        if part.fit.width.fill.is_some() {
            style.size.width = percent(1.0_f32);
            style.flex_grow = 0.0;
            style.flex_basis = taffy::Dimension::auto();
        }
        // A layer placed at an edge keeps its own height (a bar at the top is as tall
        // as the bar); only the layer that takes the whole cell, the one with no
        // position, fills it top to bottom.
        if part.at.is_none() && part.fit.height.fill.is_some() {
            style.size.height = percent(1.0_f32);
        }
        if self.straddling.contains(&_index) {
            style.size.height = length(0.0_f32);
            style.min_size.height = length(0.0_f32);
            style.justify_content = Some(taffy::JustifyContent::Center);
        }
        if self.toolbar == Some(At::Trailing) {
            // Both wrappers span the same column. Overlap them by one column so
            // the actions reserve height without taking width from the text.
            style.size.width = percent(1.0_f32);
            style.flex_shrink = 0.0;
            if part.at.is_some() {
                let (edge, _) = At::Trailing.aligns(self.direction);
                style.align_items = Some(edge);
                style.justify_content = Some(taffy::JustifyContent::Center);
                match self.direction {
                    Direction::Ltr => style.margin.left = percent(-1.0_f32),
                    Direction::Rtl => style.margin.right = percent(-1.0_f32),
                }
            }
            return style;
        }
        if self.toolbar.is_some() {
            if part.at.is_none() && self.straddling.is_empty() {
                style.flex_grow = 1.0;
            }
            if part.at.is_some() {
                style.position = taffy::Position::Absolute;
                style.inset.top = length(0.0_f32);
                match self.direction {
                    Direction::Ltr => style.inset.right = length(0.0_f32),
                    Direction::Rtl => style.inset.left = length(0.0_f32),
                }
            }
            return style;
        }
        let cell = taffy::Line {
            start: line(1),
            end: taffy::GridPlacement::Auto,
        };
        style.grid_column = cell.clone();
        style.grid_row = cell;
        let (inline, block) = part.at.map_or(
            (taffy::AlignSelf::Stretch, taffy::AlignSelf::Stretch),
            |at| at.aligns(self.direction),
        );
        style.justify_self = Some(inline);
        style.align_self = Some(block);
        // A place the system settled (a caret a surface was opened beside) moves the layer from
        // the position it was placed at, by whole logical pixels.
        if part.at.is_some()
            && let Some((x, y)) = part.offset
        {
            style.margin.left = taffy::LengthPercentageAuto::length(x);
            style.margin.top = taffy::LengthPercentageAuto::length(y);
        }
        style
    }
}

/// Children over each other; the first fills the cell, the others sit at their position.
pub type Layers = Arranged<LayersLayout>;

impl Arranged<LayersLayout> {
    #[must_use]
    pub fn layers() -> Self {
        Self::with_layout(LayersLayout {
            direction: Direction::Ltr,
            straddling: Vec::new(),
            toolbar: None,
        })
    }

    #[must_use]
    pub const fn direction(mut self, direction: Direction) -> Self {
        self.layout.direction = direction;
        self
    }

    #[must_use]
    pub fn push_at(mut self, child: tilo_ui_base::widget::Element, at: super::units::At) -> Self {
        let mut part = Part::new(child);
        part.at = Some(at);
        self.parts.push(part);
        self
    }

    /// Controls sit inside the trailing edge without changing how the body wraps.
    #[must_use]
    pub(crate) fn with_inset_toolbar(
        mut self,
        child: tilo_ui_base::widget::Element,
        at: At,
    ) -> Self {
        self.layout.toolbar = Some(at);
        self.push_at(child, at)
    }

    /// A transcript row sets the height. The hover controls float over its top edge.
    #[must_use]
    pub(crate) fn with_toolbar(mut self, child: tilo_ui_base::widget::Element) -> Self {
        self.layout.toolbar = Some(At::TopTrailing);
        self.push_straddling(child, super::units::At::TopTrailing)
    }

    /// Add a child at `at`, centred on that edge of the cell rather than inside it: half over
    /// the cell, half outside (at a top position, on the top edge).
    #[must_use]
    pub fn push_straddling(
        self,
        child: tilo_ui_base::widget::Element,
        at: super::units::At,
    ) -> Self {
        let index = self.parts.len();
        let mut layers = self.push_at(child, at);
        layers.layout.straddling.push(index);
        layers
    }
}
