//! The retained parts of a column header the shell owns itself: the title
//! (with its count). The actions that do not fit overflow into the toolkit's
//! one button ([`tilo_ui::widget::OverflowButton`]).

use std::collections::HashMap;
use tilo_ui_base::num::f32_of_f64;

use taffy::{NodeId, Size, Style, TaffyTree};
use vello::kurbo::Rect;

use tilo_ui_chrome::widget::window_header::header_row;

use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::{widget::TaffyTreeExt, widget::Widget};

/// A column's title in the header row: `Heading`, and an optional count in
/// a quiet pill after it. Measured by the host, so the actions after it
/// start where the title ends.
pub(super) struct HeaderTitle {
    pub(super) title: Option<String>,
    /// The same title in a form that fits a tighter row: a date span numbers only, where the
    /// month names do not fit. The row's layout says when it stands instead of the title.
    pub(super) short: Option<String>,
    pub(super) count: Option<usize>,
    /// The window's sidebar stands beside the content drawing this same count for the place
    /// chosen in it: the header leaves the number to the place.
    pub(super) repeated_by_sidebar: bool,
    /// The content shows this same title in a heading of its own, on screen right now: the
    /// header keeps its place in the row but draws nothing, so one title is never twice.
    pub(super) covered: bool,
    /// The content edits the page's title in a field and shows no heading of it: the sheet draws
    /// the title once — the field the person types in — and the header's heading stands where
    /// the field does, saying the words the field holds, so the page keeps its name.
    pub(super) edited: Option<super::TitleShown>,
    theme: Theme,
    rect: Rect,
    /// The least width the title and its count need to read as words rather than as an ellipsis
    /// alone, as the last measure found it.
    pub(super) least_width: f64,
    /// The width the title's words take whole, as the last measure found it.
    title_width: f64,
    /// The width the short form takes whole, as the last measure found it (0 without one).
    short_width: f64,
    /// The title, count, cover and edited place the last measure saw; a change needs another.
    measured: Option<(
        Option<String>,
        Option<String>,
        Option<usize>,
        bool,
        Option<super::TitleShown>,
    )>,
    /// The title, count, place and cover the last draw painted; a change needs
    /// another. `None` until drawn in the current theme.
    painted: Option<(Option<String>, Option<String>, Option<usize>, Rect, bool)>,
}

impl HeaderTitle {
    pub(super) fn new() -> Self {
        Self {
            title: None,
            short: None,
            count: None,
            repeated_by_sidebar: false,
            covered: false,
            edited: None,
            theme: Theme::dark(),
            rect: Rect::ZERO,
            least_width: 0.0,
            title_width: 0.0,
            short_width: 0.0,
            measured: None,
            painted: None,
        }
    }

    /// The width the short form takes whole, 0 without one.
    pub(super) fn short_width(&self) -> f64 {
        self.short_width
    }

    /// The full name without its optional count.
    pub(super) fn name_width(&self) -> f64 {
        self.title_width
    }

    /// Whether the row's `has` leaves the title width to show its first letter and an ellipsis,
    /// rather than an ellipsis alone (`HeaderRowLayout::title_opens`). A title given no width at
    /// all is not painted, so there is no ellipsis to misread.
    pub(super) fn opens_within(&self, has: f64) -> bool {
        self.title.is_none()
            || self.covered
            || self.least_width <= 0.0
            || has <= 0.5
            || has + 0.5 >= self.least_width
    }

    /// Whether `width` holds the title as words: its first letter and an ellipsis at least.
    pub(super) fn reads_within(&self, width: f64) -> bool {
        self.title.is_none() || self.least_width <= 0.0 || width + 0.5 >= self.least_width
    }

    pub(super) fn is_shown(&self) -> bool {
        self.title.is_some()
    }

    pub(super) fn is_covered(&self) -> bool {
        self.covered
    }

    /// Take the row's title away while `covered`, or give it back. The row keeps its height
    /// either way: it is the shell's, not the title's.
    pub(super) fn set_covered(&mut self, covered: bool) {
        self.covered = covered;
    }

    /// Where the field that edits the page's title stands and what it says, while the page shows
    /// the title in a field and no heading of it: the header draws nothing there, and its heading
    /// node stands where the field does, saying the field's words, so the page keeps its name.
    pub(super) fn set_edited(&mut self, edited: Option<super::TitleShown>) {
        self.edited = edited;
    }

    /// The count the header draws: none while the place beside it already shows it, and none
    /// for zero, which wants no attention.
    fn shown_count(&self) -> Option<usize> {
        self.count
            .filter(|count| *count > 0 && !self.repeated_by_sidebar)
    }
}

impl Widget for HeaderTitle {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.theme = theme.clone();
        self.measured = None;
        self.painted = None;
        let style = Style {
            flex_shrink: 1.0,
            min_size: Size::from_lengths(0.0, 0.0),
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        _available: taffy::Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let count = self.shown_count();
        self.measured = Some((
            self.title.clone(),
            self.short.clone(),
            count,
            self.covered,
            self.edited.clone(),
        ));
        self.short_width = self.short.as_deref().map_or(0.0, |short| {
            header_row::measure_title(text, &self.theme, short, None).0
        });
        let Some(title) = self.title.as_deref() else {
            return taffy::Size::ZERO;
        };
        if self.covered {
            return taffy::Size::ZERO;
        }
        self.title_width = header_row::measure_title(text, &self.theme, title, None).0;
        let (w, h) = header_row::measure_title(text, &self.theme, title, count);
        self.least_width = header_row::least_title_width(text, &self.theme, title);
        taffy::Size {
            width: known.width.unwrap_or(f32_of_f64(w.ceil())),
            height: known.height.unwrap_or(f32_of_f64(h.ceil())),
        }
    }

    tilo_ui_base::rect_geometry!();

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        // A title the row cannot give its least reading goes away whole: a lone ellipsis names
        // nothing, and the window's menu still names the window.
        if self.covered || self.rect.width() <= 0.0 {
            return;
        }
        // The short form stands where the row's layout gave the title only its room: the date
        // span numbers only, in the same band.
        let words = if self.rect.width() + 0.5 >= self.title_width {
            self.title.as_deref()
        } else {
            self.short
                .as_deref()
                .filter(|_| self.rect.width() + 0.5 >= self.short_width)
                // With no short form that fits, let the shared painter elide the full name.
                .or_else(|| {
                    self.title
                        .as_deref()
                        .filter(|_| self.reads_within(self.rect.width()))
                })
        };
        if let Some(title) = words {
            // A count can take the name's spare room, never its last words.
            let count = self.shown_count().filter(|count| {
                header_row::measure_title(text, theme, title, Some(*count)).0
                    <= self.rect.width() + 0.5
            });
            header_row::paint_title_in(scene, transform, text, theme, self.rect, title, count);
        }
    }

    fn name(&self) -> &'static str {
        "NavShellTitle"
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    /// A title that shows what it painted needs no frame: a pointer moving
    /// over the window repaints nothing here.
    fn needs_redraw(&self) -> bool {
        let count = self.shown_count();
        self.painted
            .as_ref()
            .is_none_or(|(title, short, painted, rect, covered)| {
                *title != self.title
                    || *short != self.short
                    || *painted != count
                    || *rect != self.rect
                    || *covered != self.covered
            })
    }

    fn mark_drawn(&mut self) {
        self.painted = Some((
            self.title.clone(),
            self.short.clone(),
            self.shown_count(),
            self.rect,
            self.covered,
        ));
    }

    fn is_layout_dirty(&self) -> bool {
        let count = self.shown_count();
        self.measured
            .as_ref()
            .is_none_or(|(title, short, measured, covered, edited)| {
                *title != self.title
                    || *short != self.short
                    || *measured != count
                    || *covered != self.covered
                    || *edited != self.edited
            })
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        if self.covered && self.edited.is_none() {
            return None;
        }
        if let Some(shown) = &self.edited {
            let node = AccessNode::new(Role::Heading { level: 2 })
                .with_name(shown.words.clone())
                .with_bounds(shown.rect);
            return Some(node);
        }
        let title = self.title.clone()?;
        let mut node = AccessNode::new(Role::Heading { level: 2 }).with_name(title);
        if let Some(count) = self.shown_count() {
            node = node.with_value(count.to_string());
        }
        Some(node)
    }
}
