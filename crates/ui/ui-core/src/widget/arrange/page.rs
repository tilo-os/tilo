//! `page`: the root of a document-like view.

use taffy::style_helpers::length;
use taffy::{Size, Style};

use super::arranged::{Arranged, Layout, Part, Resolved, wrapper_style};
use tilo_ui_base::widget::Length;

/// The readable width of a page, in `rem`.
pub const MEASURE_REM: f32 = 40.0;

pub struct PageLayout {
    measure: Option<Length>,
    /// Take the height the page is given: a canvas (a board, a map) fills the pane it is in
    /// instead of being as tall as what it holds, and keeps its gutter above and below rather
    /// than beside it.
    fill: bool,
    /// One row of the page's content, which a virtual list stacks: the gutter at the sides
    /// only, and the row's own spacing above and below.
    row: Option<RowSpacing>,
    /// Width taken from each side when the pane is narrower than a page.
    reduction: f32,
}

#[derive(Clone, Copy, Debug)]
enum RowSpacing {
    After(tilo_ui_base::tokens::Rhythm),
    Foot { fixed_gutter: bool },
}

/// The normal page gutter, also used for vertical spacing at every width.
fn content_gutter(resolved: &Resolved) -> f32 {
    resolved.gap(tilo_ui_base::tokens::Rhythm::Group)
}

impl PageLayout {
    fn side(&self, resolved: &Resolved) -> f32 {
        content_gutter(resolved) - self.reduction
    }
}

impl Layout for PageLayout {
    fn name(&self) -> &'static str {
        "Page"
    }

    fn readable_column(&self) -> Option<Length> {
        self.measure
    }

    fn shares_label_column(&self) -> bool {
        self.row.is_none()
    }

    fn settles(&self) -> bool {
        self.row.is_some()
    }

    fn settle(&mut self, allocated: Size<f32>, resolved: &Resolved) -> bool {
        if matches!(
            self.row,
            None | Some(RowSpacing::Foot { fixed_gutter: true })
        ) {
            return false;
        }
        // Below the minimum page width, spend the side gutters before
        // wrapping the content. Leave room for the overlay scrollbar.
        // A transcript, its individual rows and its composer share this rule.
        let spare = content_gutter(resolved) - resolved.gap(tilo_ui_base::tokens::Rhythm::Sibling);
        let reduction = ((resolved.page_min_width - allocated.width) * 0.5)
            .min(spare)
            .max(0.0);
        let changed = (self.reduction - reduction).abs() > f32::EPSILON;
        self.reduction = reduction;
        changed
    }

    fn container(&self, resolved: &Resolved, lead: f32) -> Style {
        let gutter = length(content_gutter(resolved));
        let side = length(self.side(resolved) + lead);
        let (top, bottom) = match self.row {
            Some(RowSpacing::After(gap)) => (length(resolved.gap(gap)), length(0.0_f32)),
            Some(RowSpacing::Foot { .. }) => (
                length(resolved.gap(tilo_ui_base::tokens::Rhythm::Section)),
                gutter,
            ),
            None => (gutter, gutter),
        };
        Style {
            display: taffy::Display::Flex,
            flex_direction: taffy::FlexDirection::Column,
            align_items: Some(taffy::AlignItems::Center),
            padding: taffy::Rect {
                left: side,
                right: side,
                top,
                bottom,
            },
            size: Size {
                width: taffy::style_helpers::percent(1.0_f32),
                // A page that fills is as tall as the pane it is in: what it holds stands on
                // the pane's floor and scrolls inside itself (a board's lists), instead of the
                // page growing past the pane with what it holds.
                height: if self.fill {
                    taffy::style_helpers::percent(1.0_f32)
                } else {
                    taffy::Dimension::auto()
                },
            },
            ..Style::default()
        }
    }

    fn part(&self, _index: usize, part: &Part, resolved: &Resolved) -> Style {
        let mut style = wrapper_style();
        style.size.width = taffy::style_helpers::percent(1.0_f32);
        if self.fill {
            style.size.height = taffy::style_helpers::percent(1.0_f32);
        }
        // A pinned navigation section supplies its own row insets, just
        // like the scrolling section above it. Let its selection and
        // keyboard focus extend across the full sidebar.
        if matches!(self.row, Some(RowSpacing::Foot { .. }))
            && part
                .element
                .as_any()
                .is_some_and(|any| any.is::<crate::widget::NavList>())
        {
            style.size.width = taffy::Dimension::auto();
            style.align_self = Some(taffy::AlignSelf::Stretch);
            style.margin.left = length(-self.side(resolved));
            style.margin.right = style.margin.left;
        }
        if let Some(measure) = self.measure {
            style.max_size.width = length(measure.resolve(resolved.rem));
        }
        style
    }
}

pub type Page = Arranged<PageLayout>;

impl Arranged<PageLayout> {
    /// A page whose content is at most about 40 rem wide.
    #[must_use]
    pub fn new() -> Self {
        Self::with_layout(PageLayout {
            measure: Some(Length::Rem(MEASURE_REM)),
            fill: false,
            row: None,
            reduction: 0.0,
        })
    }

    #[must_use]
    pub fn full() -> Self {
        Self::with_layout(PageLayout {
            measure: None,
            fill: false,
            row: None,
            reduction: 0.0,
        })
    }

    /// `page(fill)`: the height the page is given, for a canvas that fills its pane (a board's
    /// lists, a map, a media page) instead of growing with what it holds. A page that fills its
    /// pane is a surface: it takes the pane's height, and keeps the page gutter at its sides so
    /// what it holds starts on the same content edge as every other page.
    #[must_use]
    pub const fn filling(mut self) -> Self {
        self.layout.fill = true;
        self
    }

    #[must_use]
    pub const fn row_after(mut self, gap: tilo_ui_base::tokens::Rhythm) -> Self {
        self.layout.row = Some(RowSpacing::After(gap));
        self
    }

    /// The bar at the foot of a page's column (a conversation's composer): the page's gutter
    /// at its sides and below it, and a section's gap above, so it sits close under the content
    /// it follows.
    #[must_use]
    pub const fn foot(mut self) -> Self {
        self.layout.row = Some(RowSpacing::Foot {
            fixed_gutter: false,
        });
        self
    }

    #[must_use]
    pub const fn measure(mut self, measure: Length) -> Self {
        self.layout.measure = Some(measure);
        self
    }

    /// A document keeps its full page gutter even on a phone. A bar
    /// following it uses that same gutter, including after a view switch.
    pub fn set_foot_column(&mut self, measure: Option<Length>, fixed_gutter: bool) {
        self.layout.measure = measure;
        self.layout.row = Some(RowSpacing::Foot { fixed_gutter });
        if fixed_gutter {
            self.layout.reduction = 0.0;
        }
    }

    pub const fn set_readable_measure(&mut self, measure: Option<Length>) {
        self.layout.measure = measure;
    }
}

impl Default for Arranged<PageLayout> {
    fn default() -> Self {
        Self::new()
    }
}

/// The space a transcript's list of page rows ([`Page::row_after`]) leaves above its first row
/// and below its last: above, the page's gutter less the gap the first row has over it, so the
/// first message stands where a page's first child does; below, nothing, since what follows a
/// transcript (its composer) brings its own spacing, and the newest message sits right above
/// it.
#[derive(Debug)]
pub struct TranscriptEdges {
    resolved: Option<Resolved>,
    first: tilo_ui_base::tokens::Rhythm,
}

impl TranscriptEdges {
    #[must_use]
    pub const fn new(first: tilo_ui_base::tokens::Rhythm) -> Self {
        Self {
            resolved: None,
            first,
        }
    }
}

impl crate::widget::virtual_list::ListEdges for TranscriptEdges {
    fn theme(&mut self, theme: &tilo_ui_base::theme::Theme) {
        self.resolved = Some(Resolved::of(theme));
    }

    fn edges(&mut self, _width: f64) -> (f64, f64) {
        let Some(resolved) = self.resolved else {
            return (0.0, 0.0);
        };
        let lead = (content_gutter(&resolved) - resolved.gap(self.first)).max(0.0);
        (f64::from(lead), 0.0)
    }
}

#[test]
fn docked_tools_stay_on_one_line_as_the_pane_narrows_and_widens() {
    use crate::widget::arrange::Row;
    use tilo_ui_base::icons::Icon;
    use tilo_ui_base::interaction::InteractionEnvironment;
    use tilo_ui_base::tokens::Rhythm;
    use tilo_ui_base::widget::Widget;
    use tilo_ui_controls::widget::Button;

    let _settled = tilo_ui_base::motion::testing::settled();
    let mut tools = Row::row().wrap().gap(Rhythm::None).padding(Rhythm::Tight);
    for (label, icon) in [
        ("Attach", Icon::Paperclip),
        ("Edit", Icon::Pencil),
        ("Pin", Icon::Pin),
        ("Copy", Icon::Copy),
        ("Preview", Icon::Eye),
        ("Send", Icon::Send),
    ] {
        tools = tools.push(Box::new(Button::icon_only(label, icon, label)));
    }
    let mut message = Page::full()
        .row_after(Rhythm::Related)
        .push(Box::new(Row::row().fill_width()));
    let mut bar = Page::full().foot().push(Box::new(tools));
    bar.set_interaction_environment(InteractionEnvironment::TOUCH);
    let finger = f64::from(InteractionEnvironment::TOUCH.minimum_target());
    let mut margins = Vec::new();
    for width in [390., 320., 390.] {
        crate::test_support::host_solve(&mut bar, width, 180.);
        let row = bar.children()[0];
        crate::test_support::host_solve(&mut message, width, 180.);
        let content = message.children()[0].get_rect();
        assert!((row.get_rect().x0 - content.x0).abs() < 0.5);
        assert!((row.get_rect().x1 - content.x1).abs() < 0.5);
        let buttons = row.children();
        let first = buttons[0].get_rect();
        let mut end = 0.;
        for button in buttons {
            let rect = button.get_rect();
            assert!((rect.y0 - first.y0).abs() < 0.5, "{rect:?} after {first:?}");
            assert!(
                rect.width() >= finger && rect.height() >= finger,
                "{rect:?}"
            );
            assert!(rect.x0 >= end && rect.x1 <= f64::from(width), "{rect:?}");
            end = rect.x1;
        }
        margins.push(first.x0);
    }
    assert!(margins[1] > 0. && margins[1] < margins[0], "{margins:?}");
    assert!((margins[0] - margins[2]).abs() < 0.5);
}
