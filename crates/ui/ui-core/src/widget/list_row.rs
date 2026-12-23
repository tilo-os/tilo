//! `ListRow`: one row of a content list (a message, a contact, a request, a file, a
//! device), as a retained widget and as the [`ListRowFace`] immediate painter with
//! identical geometry.
//!
//! A row has up to four columns: leading, text, facts and trailing, each optional except the
//! title.
//!
//! Hover (or keyboard focus) swaps the facts column for the row's actions. The row height
//! comes from the measured line boxes of its text, never a constant, so it grows with the
//! text scale. Selection is the lift (HIG §9.3), and rows sit edge to edge, with no rule
//! between them.

use std::borrow::Cow;
use std::collections::HashMap;
use tilo_ui_base::i18n::widget_text;

use tilo_ui_base::component::Person;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
use tilo_ui_base::{chrome::RowJoin, chrome::SelectionState};

use taffy::style_helpers::{auto, length, percent};
use taffy::{NodeId, Style, TaffyTree};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::tokens::colors::PresenceHue;
use tilo_ui_base::{text_render::FontChoice, text_render::TextRenderer};
use tilo_ui_controls::{widget::activation::Activation, widget::activation::Interaction};
use vello::kurbo::{Point, Rect};
use vello::peniko::{Color, ImageData};
use winit::event::{ElementState, MouseButton, WindowEvent};

use crate::{widget::Fact, widget::MediaArt, widget::MediaSource};
use tilo_ui_base::widget::avatar_face::AvatarFace;
use tilo_ui_base::{
    widget::ActionEmitter, widget::DrawChild, widget::Element, widget::MediaAspect,
    widget::TaffyTreeExt, widget::Tone, widget::Widget,
};
use tilo_ui_controls::widget::ChipStyle;

/// Who made what a row shows, as the fields the row paints: the person's face and
/// their name, then what wrote for them — an agent, an app, a program — as a chip
/// wearing its own mark and its own colour. A row shows the person and the writer as
/// two things, never one label joined from two names
/// ([`AuthorParts`](crate::history_source::sentence::AuthorParts)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowAuthor<'a> {
    /// The person the change is in the name of.
    pub person: &'a str,
    /// That person's actor, which colours their face.
    pub identity: &'a str,
    /// The picture they set, already decoded by the app's image store.
    pub image: Option<&'a ImageData>,
    /// What wrote for them, when something did; nothing for the person's own change.
    pub writer: Option<RowWriter<'a>>,
}

/// The software that wrote for the person, worn as a chip: its name and the hue its
/// mark and label wear, so an agent reads as an agent wherever it writes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowWriter<'a> {
    pub label: &'a str,
    pub hue: PresenceHue,
}

/// What sits in a row's leading column.
#[derive(Clone, Copy)]
pub enum RowLeading<'a> {
    Avatar(AvatarFace<'a>),
    Icon(Icon),
    Badge(&'a str),
    Thumbnail(&'a ImageData),
    Media(MediaArt<'a>, MediaAspect),
    Checkbox { checked: bool, icon: Option<Icon> },
    Swatch(Color),
    Series(usize),
    Signal(crate::widget::SignalLevel),
    Face(tilo_ui_base::presence::Face<'a>),
    Paint(&'a dyn Fn(&mut PaintCtx<'_>, Rect)),
}

impl std::fmt::Debug for RowLeading<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Avatar(face) => f.debug_tuple("Avatar").field(face).finish(),
            Self::Icon(icon) => f.debug_tuple("Icon").field(icon).finish(),
            Self::Badge(badge) => f.debug_tuple("Badge").field(badge).finish(),
            Self::Thumbnail(_) => f.write_str("Thumbnail"),
            Self::Media(_, aspect) => f.debug_tuple("Media").field(aspect).finish(),
            Self::Checkbox { checked, icon } => f
                .debug_struct("Checkbox")
                .field("checked", checked)
                .field("icon", icon)
                .finish(),
            Self::Series(index) => f.debug_tuple("Series").field(index).finish(),
            Self::Swatch(colour) => f.debug_tuple("Swatch").field(colour).finish(),
            Self::Signal(level) => f.debug_tuple("Signal").field(level).finish(),
            Self::Face(face) => f.debug_tuple("Face").field(face).finish(),
            Self::Paint(_) => f.write_str("Paint"),
        }
    }
}

/// A status dot on the row's trailing edge, on the title's line; beside a check or a
/// disclosure chevron it centres with them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowStatus {
    Active,
    Warning,
    Error,
    Idle,
    /// Someone else is at the item, in the hue they wear.
    Presence(PresenceHue),
}

impl RowStatus {
    pub(crate) fn colour(self, theme: &Theme) -> Color {
        let colors = &theme.tokens.colors;
        match self {
            Self::Active => colors.semantic.success,
            Self::Warning => colors.semantic.warning,
            Self::Error => colors.semantic.danger,
            Self::Idle => theme.text_tertiary,
            Self::Presence(hue) => colors.presence.hue(hue),
        }
    }

    pub(crate) fn spoken(self) -> Option<&'static str> {
        match self {
            Self::Active => Some("Active"),
            Self::Warning => Some("Needs attention"),
            Self::Error => Some("Error"),
            Self::Idle => Some("Idle"),
            Self::Presence(_) => None,
        }
    }
}

/// How prominent a row's trailing value is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RowValue {
    #[default]
    Body,
    Title,
}

/// Measure the leading column that fits every badge in `badges`, so a list
/// of rows with badges of different lengths keeps one title edge. Pass the
/// result to every row's [`ListRowFace::leading_column`]. A [`Section`]
/// does this for the retained rows it holds.
///
/// [`Section`]: crate::widget::Section
pub fn badge_column_width(text: &mut TextRenderer, theme: &Theme, badges: &[&str]) -> f64 {
    let metrics = RowMetrics::new(theme);
    let pad = f64::from(theme.tokens.spacing.s1) * 2.0;
    badges
        .iter()
        .map(|badge| f64::from(text.measure_style(badge, None, &metrics.badge).0) + pad)
        .fold(0.0, f64::max)
        .ceil()
}

/// A single-choice list marks just the current row. When several rows can
/// be chosen, each row shows a box, including those still available to pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowCheck {
    Single(bool),
    Multiple(bool),
    Mixed,
}

fn row_fill(theme: &Theme, selected: bool, hovered: bool) -> Option<Color> {
    let state = SelectionState::new(selected, hovered, false);
    (selected || hovered).then(|| {
        tilo_ui_base::chrome::selection_tier_on(theme, state, theme.tokens.colors.surfaces.content)
            .fill
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct RowGeometry {
    leading: Rect,
    text_x: f64,
    text_right: f64,
    title_right: f64,
    second_right: f64,
    trailing: Option<Rect>,
    avatar: Option<Rect>,
    value_right: f64,
    /// The left edge of the room the value keeps: its own width, capped so
    /// the title always keeps a column ([`tilo_ui_base::tokens::Metrics::row_title_min_width`]).
    value_left: f64,
    dot_x: Option<f64>,
    change: Option<Rect>,
    check: Option<Rect>,
    disclosure: Option<Rect>,
    marks_right: Option<f64>,
    count_right: Option<f64>,
    meta_right: f64,
    meta_left: f64,
    facts_cy: f64,
    stacked_top: Option<f64>,
    /// The author cell, when the row shows who made it ([`ListRow::author_cell`]).
    author: Option<Rect>,
}

pub const MAX_MARKS: usize = 3;

/// How many lines a card's title may take before it is cut with an ellipsis: a card is a small
/// document, and its title says what it is without being opened.
pub const CARD_TITLE_LINES: u8 = 3;

/// A widget that can be shown as a card: what a card component (a board's
/// [`BoardCard`](super::BoardCard)) asks of the one widget it was given, so the card is that
/// widget's own surface and what it says is written once. Asked as a capability, so a widget
/// wrapped in a host's pane, a context menu or any other decorator still answers.
pub trait CardBody {
    fn show_as_card(&mut self, selected: bool, activate: tilo_ui_base::component::Event);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum RowMark {
    Icon(Icon),
    Swatch(Color),
}

/// Immediate-mode list row.
#[derive(Clone, Debug)]
pub struct ListRowFace<'a> {
    title: &'a str,
    item: Option<&'a str>,
    prefix: Option<&'a str>,
    title_lines: u8,
    inline_card_value: bool,
    file_name: bool,
    tile: bool,
    title_family: Option<&'a FontChoice>,
    found: &'a [&'a str],
    subtitle: Option<&'a str>,
    secondary: Option<&'a str>,
    described: bool,
    /// Where the row stands, when it is part of something it is not drawn under: a subtask's
    /// task ("in Call the landlord"). The row draws it as its secondary line and says it after
    /// its title in its name.
    within: Option<&'a str>,
    /// The line under the title as separate facts, painted where a secondary line would stand:
    /// facts are their own components, never one string joined by a separator glyph.
    facts: &'a [Fact],
    secondary_lines: u8,
    multiline_preview: bool,
    note: Option<&'a str>,
    /// The note stands on a line of its own under the row ([`ListRow`]'s note line), so the face
    /// neither paints it nor makes room for it; it still says it.
    note_under: bool,
    meta: Option<&'a str>,
    meta_spans: &'a [(&'a str, Tone)],
    value: Option<(&'a str, RowValue)>,
    value_digits: u8,
    avatar: Option<AvatarFace<'a>>,
    /// Who made it, as its own cell: the person's face and name, and the writer's
    /// chip ([`ListRow::author_cell`]).
    author: Option<RowAuthor<'a>>,
    mark_label: Option<&'a str>,
    marks: [Option<RowMark>; MAX_MARKS],
    mark_tone: Tone,
    tags: &'a [(&'a str, ChipStyle)],
    count: Option<usize>,
    leading: Option<RowLeading<'a>>,
    leading_column: Option<f64>,
    /// Keep the glyph column whether or not this row has a glyph: a tree whose rows mix rows with
    /// a leading glyph and rows without keeps one title column for all of them.
    glyph_column: bool,
    /// The column a leading control takes, left empty: a row that takes the place of one whose
    /// own control is gone (a struck row) keeps the title column of the rows around it.
    leading_empty: bool,
    nested: bool,
    depth: u32,
    chevron_column: f64,
    status: Option<RowStatus>,
    change: Option<RowChange<'a>>,
    struck: bool,
    quiet: bool,
    faint: bool,
    disclosure: bool,
    disclosure_turn: f64,
    checked: Option<RowCheck>,
    emphasized: bool,
    selected: bool,
    join: RowJoin,
    next_selected: bool,
    separator: bool,
    actions: &'a [RowAction<'a>],
    hovered_action: Option<usize>,
    reveal_actions: bool,
    swipe: Option<(SwipeAction<'a>, f64)>,
    trailing_width: Option<f64>,
    /// The width the list keeps after every row's trailing control, at
    /// least: its rows' controls stand in one column.
    trailing_after: f64,
    interaction: Interaction,
    frame: Option<Rect>,
    /// The least a row a person presses is tall: the input's minimum for adjacent collection
    /// rows (48 for a finger, as a button's face grows to its target), so a finger never lands
    /// on the row beside it.
    min_target: f64,
    /// The smallest the press on the leading box may be: the target the person's pointer needs
    /// (`interaction::InteractionEnvironment::minimum_target`), so a finger on a box is never a
    /// press on the row. Zero where nothing leads with a box.
    check_target: f64,
    check_pose: Option<tilo_ui_controls::widget::checkbox::CheckPose>,
    card: bool,
    dense: bool,
    /// Stands as a row of an outline ([`Self::outline`]).
    outline: bool,
    /// The row's own height, where it is not the list's row height: an outline's row token.
    /// The row stands at it, taller only when what it holds needs more.
    row_height: Option<f64>,
}

impl<'a> ListRowFace<'a> {
    /// Who else is at the item, when the row shows them: the identity its presence dot
    /// stands for ([`ListRow::presence`]).

    #[cfg(any(test, feature = "test-support"))]
    pub fn presence_hue(&self) -> Option<PresenceHue> {
        match self.status {
            Some(RowStatus::Presence(hue)) => Some(hue),
            _ => None,
        }
    }

    /// Whether the row stands in for an item that was removed ([`ListRow::struck`]): its
    /// title struck through.
    #[cfg(any(test, feature = "test-support"))]
    pub fn title_struck(&self) -> bool {
        self.struck
    }

    /// Say which item of its collection the row shows
    /// ([`AccessNode::item`](tilo_ui_base::a11y::AccessNode::item)).
    #[must_use]
    pub fn item(mut self, item: Option<&'a str>) -> Self {
        self.item = item;
        self
    }

    #[must_use]
    pub fn new(title: &'a str) -> Self {
        Self {
            title,
            item: None,
            prefix: None,
            title_lines: 1,
            inline_card_value: false,
            file_name: false,
            tile: false,
            title_family: None,
            found: &[],
            subtitle: None,
            secondary: None,
            described: false,
            within: None,
            facts: &[],
            note: None,
            note_under: false,
            secondary_lines: 1,
            multiline_preview: false,
            meta: None,
            meta_spans: &[],
            value: None,
            value_digits: 0,
            avatar: None,
            author: None,
            mark_label: None,
            marks: [None; MAX_MARKS],
            mark_tone: Tone::Neutral,
            tags: &[],
            count: None,
            leading: None,
            leading_column: None,
            glyph_column: false,
            leading_empty: false,
            nested: false,
            depth: 0,
            chevron_column: 0.0,
            status: None,
            change: None,
            struck: false,
            quiet: false,
            faint: false,
            disclosure: false,
            disclosure_turn: 0.0,
            checked: None,
            emphasized: false,
            selected: false,
            join: RowJoin::NONE,
            next_selected: false,
            separator: false,
            actions: &[],
            hovered_action: None,
            reveal_actions: false,
            swipe: None,
            trailing_width: None,
            trailing_after: 0.0,
            interaction: Interaction::default(),
            frame: None,
            min_target: 0.0,
            check_target: 0.0,
            check_pose: None,
            card: false,
            dense: false,
            outline: false,
            row_height: None,
        }
    }

    /// Show the row as a card: a surface of its own, its title wrapped over up to
    /// [`CARD_TITLE_LINES`] lines. Facts go below the text. A lone reference can sit
    /// beside the title when the measured row fits both.
    #[must_use]
    pub fn card(mut self) -> Self {
        self.card = true;
        self
    }

    /// Show the row as a dense row: one quiet line at the caption's size, as tall as that
    /// line and its inset (a reference under content).
    #[must_use]
    pub fn dense(mut self) -> Self {
        self.dense = true;
        self
    }

    /// Stand the row `px` tall, rather than the list's row height for what it holds: a tree's
    /// own row token, shorter than a list's. What the row holds still fits inside it.
    #[must_use]
    pub fn row_height(mut self, px: f32) -> Self {
        self.row_height = Some(f64::from(px));
        self
    }

    /// How many lines the title may take: [`Self::two_line_title`] sets two, a card sets
    /// what its title wraps to.
    #[must_use]
    pub fn title_lines(mut self, lines: u8) -> Self {
        self.title_lines = lines.clamp(1, CARD_TITLE_LINES);
        self
    }

    fn metrics(&self, theme: &Theme) -> RowMetrics {
        if self.card {
            RowMetrics::card(theme)
        } else if self.dense {
            RowMetrics::dense(theme)
        } else if self.outline {
            RowMetrics::outline(theme)
        } else if self.subtitle.is_some() && self.secondary.is_some() {
            RowMetrics::preview(theme)
        } else {
            RowMetrics::new(theme)
        }
    }

    /// Draw the leading checkbox where its motion is this frame rather than at rest on its
    /// value ([`crate::widget::checkbox::CheckMotion::pose`]).
    #[must_use]
    pub fn check_pose(mut self, pose: tilo_ui_controls::widget::checkbox::CheckPose) -> Self {
        self.check_pose = Some(pose);
        self
    }

    /// Mark `words`, what a search found the row by, where the title has them: each at the
    /// start of a word, whatever its case, under the find bar's match wash
    /// ([`paint_find_match`](crate::widget::paint_find_match)).
    #[must_use]
    pub fn found(mut self, words: &'a [&'a str]) -> Self {
        self.found = words;
        self
    }

    /// A quiet word before the title, on its line and in the weaker ink: where the item
    /// came from.
    #[must_use]
    pub fn prefix(mut self, word: &'a str) -> Self {
        self.prefix = Some(word);
        self
    }

    /// See [`ListRowFace::two_line_title`].
    #[must_use]
    pub fn two_line_title(mut self) -> Self {
        self.title_lines = 2;
        self
    }

    /// Set the title in `family`: only for a list of fonts, where the title
    /// is its own sample.
    #[must_use]
    pub fn title_family(mut self, family: &'a FontChoice) -> Self {
        self.title_family = Some(family);
        self
    }

    /// A `Body` line between the title and the secondary text (a message's subject under
    /// its sender).
    #[must_use]
    pub fn subtitle(mut self, text: &'a str) -> Self {
        self.subtitle = Some(text);
        self
    }

    /// The secondary line under the title (a preview, an address, a path), elided to one
    /// line.
    #[must_use]
    pub fn secondary(mut self, text: &'a str) -> Self {
        self.secondary = Some(text);
        self
    }

    /// Where the row stands, when it is part of something it is not drawn under: a subtask's
    /// task. The row says it after its title in its name, as it draws it under the title.
    #[must_use]
    pub fn within(mut self, text: &'a str) -> Self {
        self.within = Some(text);
        self
    }

    /// The line under the title as separate facts ([`Fact`]), in place of a secondary line: a
    /// host and what it used, a plan and its usage. They stand apart by a sibling gap and each
    /// elides on its own, so nothing must join them into one string with a separator.
    #[must_use]
    pub fn facts(mut self, facts: &'a [Fact]) -> Self {
        self.facts = facts;
        self
    }

    /// A line under the text of the row's own: what waits on the item, which the app says and
    /// the row only carries.
    #[must_use]
    pub fn note(mut self, text: &'a str) -> Self {
        self.note = Some(text);
        self
    }

    /// The note stands on a line of its own under the row rather than in the text's column.
    #[must_use]
    pub(super) fn note_under(mut self, under: bool) -> Self {
        self.note_under = under;
        self
    }

    /// See [`ListRowFace::two_line_secondary`].
    #[must_use]
    pub fn two_line_secondary(mut self) -> Self {
        self.secondary_lines = 2;
        self
    }

    /// See [`ListRowFace::secondary_lines`].
    #[must_use]
    pub fn secondary_lines(mut self, lines: u8) -> Self {
        self.secondary_lines = lines.clamp(1, 4);
        self
    }

    /// When it happened or is due (a day, with the time of day it is due where the view
    /// pairs one), in tabular figures: the first fact of the facts column, on the title's
    /// line.
    #[must_use]
    pub fn meta(mut self, text: &'a str) -> Self {
        self.meta = Some(text);
        self
    }

    /// A meta made of toned figures (`+2.4%` in success, `−0.8%` in danger), each made
    /// legible on the row's ground and on its lift.
    #[must_use]
    pub fn meta_spans(mut self, spans: &'a [(&'a str, Tone)]) -> Self {
        self.meta_spans = spans;
        self
    }

    /// A figure among the facts (how far a branch got, a temperature, a size), between who it
    /// is and how important it is: a caption in dim ink, as the row's other facts.
    #[must_use]
    pub fn value(mut self, text: &'a str) -> Self {
        self.value = Some((text, RowValue::Body));
        self
    }

    /// Align trailing values across rows, including rows with no value,
    /// by reserving this many tabular digits in the current caption font.
    #[must_use]
    pub fn value_digits(mut self, digits: u8) -> Self {
        self.value_digits = digits;
        self
    }

    /// [`Self::value`] as the row's main figure, in `Title`.
    #[must_use]
    pub fn title_value(mut self, text: &'a str) -> Self {
        self.value = Some((text, RowValue::Title));
        self
    }

    /// Who the item is, as a fact in the facts column: their face, between when it is due
    /// and how far it has got.
    #[must_use]
    pub fn avatar(mut self, avatar: AvatarFace<'a>) -> Self {
        self.avatar = Some(avatar);
        self
    }

    /// Who made it, as its own cell in the facts column: the person's face and name, and
    /// what wrote for them as a chip wearing its own mark. Shown instead of the person's
    /// face and meta, which would otherwise say only the writer's name.
    #[must_use]
    pub fn author(mut self, author: RowAuthor<'a>) -> Self {
        self.author = Some(author);
        self
    }

    /// See [`ListRowFace::mark`].
    #[must_use]
    pub fn mark(mut self, icon: Icon) -> Self {
        self.push_mark(RowMark::Icon(icon));
        self
    }

    /// The tone the row's mark reads in (an item's priority): a theme role,
    /// never a colour.
    #[must_use]
    pub fn mark_tone(mut self, tone: Tone) -> Self {
        self.mark_tone = tone;
        self
    }

    /// A colour the item carries (its project, its calendar), as a small swatch among the
    /// marks after the title.
    #[must_use]
    pub fn swatch_mark(mut self, color: Color) -> Self {
        self.push_mark(RowMark::Swatch(color));
        self
    }

    fn push_mark(&mut self, mark: RowMark) {
        if let Some(slot) = self.marks.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(mark);
        }
    }

    /// Tags after the title, each a small pill in its style.
    #[must_use]
    pub fn tags(mut self, tags: &'a [(&'a str, ChipStyle)]) -> Self {
        self.tags = tags;
        self
    }

    /// See [`ListRowFace::count`].
    #[must_use]
    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    #[must_use]
    pub fn leading(mut self, leading: RowLeading<'a>) -> Self {
        self.leading = Some(leading);
        self
    }

    /// The width every row of this list reserves for its leading column,
    /// from [`badge_column_width`]. Any kind of leading content centres in a
    /// column at least this wide.
    #[must_use]
    pub fn leading_column(mut self, width: f64) -> Self {
        self.leading_column = Some(width);
        self
    }

    /// Keep the glyph column whether or not the row has a leading glyph: rows of one tree or
    /// list that mix the two keep one title column, as a row's leading control, its checkbox and
    /// its face stand in one column.
    #[must_use]
    pub fn glyph_column(mut self, keep: bool) -> Self {
        self.glyph_column = keep;
        self
    }

    /// Indent the row one leading column, under the row above it: an
    /// option that belongs to the one above and shows only while it applies.
    #[must_use]
    pub fn nested(mut self, nested: bool) -> Self {
        self.nested = nested;
        self
    }

    /// Keep the column a leading control takes, and draw nothing in it: a row that takes the
    /// place of one whose own control is gone keeps the title column of the rows it is among.
    #[must_use]
    pub fn leading_empty(mut self, empty: bool) -> Self {
        self.leading_empty = empty;
        self
    }

    /// See [`ListRowFace::chevron_column`].
    #[must_use]
    pub fn chevron_column(mut self, px: f64) -> Self {
        self.chevron_column = px.max(0.0);
        self
    }

    /// See [`ListRowFace::depth`].
    #[must_use]
    pub fn depth(mut self, depth: u32) -> Self {
        self.depth = depth;
        self
    }

    #[must_use]
    pub fn change(mut self, change: RowChange<'a>) -> Self {
        self.change = Some(change);
        self
    }

    /// The row stands for an item that was removed: its title struck through, in the weaker
    /// ink, at the row's own height.
    #[must_use]
    pub fn struck(mut self, struck: bool) -> Self {
        self.struck = struck;
        self
    }

    /// The row reads as subordinate to the rows around it: its title in the weaker ink, as
    /// an outline's quieter branch does.
    #[must_use]
    pub fn quiet(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }

    /// The row reads as one a window shows for where another stands: its title in the
    /// quietest ink, under a match a search keeps in its place.
    #[must_use]
    pub fn faint(mut self, faint: bool) -> Self {
        self.faint = faint;
        self
    }

    /// Where the face of an unseen change sits in `rect`, when the row shows one.
    #[must_use]
    pub fn change_rect(&self, rect: Rect, text: &mut TextRenderer, theme: &Theme) -> Option<Rect> {
        self.geometry(rect, &self.metrics(theme), text, theme)
            .change
    }

    #[must_use]
    pub fn status(mut self, status: RowStatus) -> Self {
        self.status = Some(status);
        self
    }

    /// A trailing chevron: activating the row opens a page.
    #[must_use]
    pub fn disclosure(mut self) -> Self {
        self.disclosure = true;
        self
    }

    /// A trailing chevron for a row that opens in place, turned `turn` of the way (0
    /// closed, 1 open) from pointing at the row's end to pointing down —
    /// [`tilo_ui_base::motion::Disclose`]'s `turn`.
    #[must_use]
    pub fn disclosure_turned(mut self, turn: f64) -> Self {
        self.disclosure = true;
        self.disclosure_turn = turn.clamp(0.0, 1.0);
        self
    }

    /// See [`ListRowFace::checked`].
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(RowCheck::Single(checked));
        self
    }

    /// Unread or otherwise new: the title takes the strong weight.
    #[must_use]
    pub fn emphasized(mut self, emphasized: bool) -> Self {
        self.emphasized = emphasized;
        self
    }

    #[must_use]
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Which neighbours are selected with this row: a run of selected rows is one lift with
    /// no notch.
    #[must_use]
    pub fn joined(mut self, join: RowJoin) -> Self {
        self.join = join;
        self
    }

    /// Draw the inset separator along the bottom edge.
    #[must_use]
    pub fn separator(mut self, next_selected: bool) -> Self {
        self.separator = true;
        self.next_selected = next_selected;
        self
    }

    /// Actions shown in place of the meta while the row is hovered or focused.
    #[must_use]
    pub fn actions(mut self, actions: &'a [RowAction<'a>]) -> Self {
        self.actions = actions;
        self
    }

    /// Which action the pointer (or the keyboard) is on.
    #[must_use]
    pub fn hovered_action(mut self, index: Option<usize>) -> Self {
        self.hovered_action = index;
        self
    }

    /// Show the actions without hover: a selected row under a touch pointer, which has no
    /// hover.
    #[must_use]
    pub fn reveal_actions(mut self, reveal: bool) -> Self {
        self.reveal_actions = reveal;
        self
    }

    /// The row slid `offset` logical pixels toward its leading edge, revealing `action`
    /// behind its trailing edge.
    #[must_use]
    pub fn swiped(mut self, action: SwipeAction<'a>, offset: f64) -> Self {
        self.swipe = Some((action, offset.max(0.0)));
        self
    }

    /// Reserve `width` at the trailing edge for one persistent control (a switch, a button,
    /// a small progress ring) the host lays out itself in [`Self::trailing_rect`].
    #[must_use]
    pub fn trailing_width(mut self, width: f64) -> Self {
        self.trailing_width = Some(width.max(0.0));
        self
    }

    /// Keep at least `width` after the trailing slot, where a row of the
    /// same list holds a mark this one does not: the list's controls stand
    /// in one column.
    #[must_use]
    pub(crate) fn trailing_after(mut self, width: f64) -> Self {
        self.trailing_after = width.max(0.0);
        self
    }

    #[must_use]
    pub fn interaction(mut self, interaction: Interaction) -> Self {
        self.interaction = interaction;
        self
    }

    /// A disabled row: dimmed, no hover, no actions.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.interaction.disabled = !enabled;
        self
    }

    #[must_use]
    pub(crate) fn frame(mut self, frame: Rect) -> Self {
        self.frame = Some(frame);
        self
    }

    fn untitled(&self) -> bool {
        self.title.trim().is_empty()
    }

    fn shown_title(&self) -> Cow<'_, str> {
        if self.untitled() {
            Cow::Owned(widget_text("list-row-untitled"))
        } else {
            Cow::Borrowed(self.title)
        }
    }

    fn spoken_name(&self) -> String {
        // A row is named by the line it is titled with, so a person, a voice control or an agent
        // that asks for it by that line reaches it whatever else the row says. Its secondary
        // line is said after the name as its description. A row titled with nothing is named by
        // its secondary line, which is then all it is known by.
        let titled = !self.title.trim().is_empty();
        let title: std::borrow::Cow<'_, str> = if titled {
            std::borrow::Cow::Borrowed(self.title.trim())
        } else if let Some(secondary) = self
            .secondary
            .as_ref()
            .map(|secondary| secondary.trim())
            .filter(|secondary| !secondary.is_empty())
        {
            std::borrow::Cow::Borrowed(secondary)
        } else {
            self.shown_title()
        };
        let mut name = String::new();
        if let Some(RowLeading::Badge(badge)) = &self.leading {
            name.push_str(badge);
            name.push(' ');
        }
        if let Some(prefix) = &self.prefix {
            name.push_str(prefix);
            name.push(' ');
        }
        name.push_str(title.as_ref());
        // Where the row stands, when it is part of something it is not drawn under, is part of
        // what it shows: "Find the number, in Call the landlord" is the row a person, a voice or
        // an agent asks for, as the row draws that under its title.
        if titled
            && let Some(within) = self
                .within
                .map(str::trim)
                .filter(|within| !within.is_empty())
        {
            name.push_str(", ");
            name.push_str(within);
        }
        name
    }

    /// The row's accessibility node: a list item named by its badge and title, with the
    /// secondary line, the subtitle, meta, value, count, tags and status after it, and one
    /// button child per action. The title alone is kept as the node's
    /// [`title`](tilo_ui_base::a11y::AccessNode::title), the line the row is found by.
    pub fn accessibility(&self, rect: Rect, action_target: impl Into<String>) -> AccessNode {
        let spans: String = self
            .meta_spans
            .iter()
            .map(|(span, _)| *span)
            .collect::<Vec<_>>()
            .join(" ");
        let count = self.count.map(|count| count.to_string());
        let facts: String = self
            .facts
            .iter()
            .map(|fact| fact.text.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let meta = self.meta.filter(|_| self.meta_spans.is_empty());
        let mut value: Vec<&str> = self.tags.iter().map(|(label, _)| *label).collect();
        value.extend(
            [
                self.subtitle,
                (!facts.is_empty()).then_some(facts.as_str()),
                self.note,
                meta,
                (!spans.is_empty()).then_some(spans.as_str()),
                self.value.map(|(value, _)| value),
                count.as_deref(),
                self.mark_label,
                self.status.and_then(RowStatus::spoken),
                self.change.map(|change| change.spoken),
            ]
            .into_iter()
            .flatten(),
        );
        let swatch = match self.leading {
            Some(RowLeading::Swatch(color)) => {
                Some(crate::widget::ColorSwatch::new(color).spoken_name())
            }
            _ => None,
        };
        value.extend(swatch.as_deref());
        let checked = match (self.checked, self.leading) {
            (Some(RowCheck::Mixed), _) => Some(false),
            (Some(RowCheck::Single(checked) | RowCheck::Multiple(checked)), _)
            | (None, Some(RowLeading::Checkbox { checked, .. })) => Some(checked),
            _ => None,
        };
        let mut state = AccessState::new()
            .focusable(true)
            .focused(self.interaction.focused)
            .selected(self.selected)
            .disabled(self.interaction.disabled);
        state.mixed = self.checked == Some(RowCheck::Mixed);
        if let Some(checked) = checked {
            state = state.checked(checked);
        }
        let target: String = action_target.into();
        let role = if matches!(self.checked, Some(RowCheck::Multiple(_) | RowCheck::Mixed)) {
            Role::Checkbox
        } else {
            Role::ListItem
        };
        let mut node = AccessNode::new(role)
            .with_name(self.spoken_name())
            .with_title(self.shown_title())
            .with_action_target(target.clone())
            .with_bounds(rect)
            .with_state(state);
        if let Some(RowLeading::Icon(icon)) = self.leading {
            node = node.with_icon(Some(icon));
        }
        if let Some(item) = self.item {
            node = node.with_item(item);
        }
        if !value.is_empty() {
            node = node.with_value(value.join(", "));
        }
        if !self.actions.is_empty() {
            node = node.with_children(
                self.actions
                    .iter()
                    .enumerate()
                    .map(|(index, action)| {
                        AccessNode::new(Role::Button)
                            .with_name(action.label)
                            .with_action_target(format!("{target}/action/{index}"))
                            .with_state(AccessState::new().disabled(self.interaction.disabled))
                    })
                    .collect(),
            );
        }
        node
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AvatarTint {
    Colour(Color),
    Hue(PresenceHue),
}

enum Leading {
    Avatar {
        name: String,
        identity: String,
        image: Option<ImageData>,
        square: bool,
        glyph: Option<Icon>,
        tint: Option<AvatarTint>,
        agent: bool,
    },
    Icon(Icon),
    Badge(String),
    Thumbnail(ImageData),
    Media {
        source: MediaSource,
        aspect: MediaAspect,
        loaded: Option<ImageData>,
    },
    Checkbox {
        checked: bool,
        on_toggle: Box<dyn FnMut(bool)>,
        icon: Option<Icon>,
    },
    Swatch(Color),
    Series(usize),
    Signal(crate::widget::SignalLevel),
    /// A person's face in the leading column, as every surface draws them: a ring in their colour
    /// and the ground between it and the face, so a list's people line up under each other.
    Face {
        who: Option<tilo_ui_base::component::Person>,
        name: String,
        identity: String,
        image: Option<ImageData>,
        square: bool,
        glyph: Option<Icon>,
        agent: bool,
        colour: Color,
    },
}

struct PendingPortraits {
    leading: Option<crate::widget::PictureSource>,
    fact: Option<crate::widget::PictureSource>,
}

struct FactAvatar {
    name: String,
    identity: String,
    who: Option<tilo_ui_base::component::Person>,
    image: Option<ImageData>,
    square: bool,
    glyph: Option<Icon>,
}

/// The author cell a retained row keeps: its own [`RowAuthor`], owned.
struct AuthorCell {
    person: String,
    identity: String,
    image: Option<ImageData>,
    writer: Option<(String, PresenceHue)>,
}

impl AuthorCell {
    fn borrowed(&self) -> RowAuthor<'_> {
        RowAuthor {
            person: &self.person,
            identity: &self.identity,
            image: self.image.as_ref(),
            writer: self
                .writer
                .as_ref()
                .map(|(label, hue)| RowWriter { label, hue: *hue }),
        }
    }
}

impl FactAvatar {
    fn face(&self) -> AvatarFace<'_> {
        let face = match &self.who {
            Some(who) => AvatarFace::of(who),
            None => AvatarFace::new(&self.name, &self.identity),
        }
        .image(self.image.as_ref());
        let face = if self.square { face.square() } else { face };
        match self.glyph {
            Some(glyph) => face.glyph(glyph),
            None => face,
        }
    }
}

enum ActionHandler {
    Callback(Box<dyn FnMut()>),
    Bound(ActionEmitter<()>),
}

struct OwnedAction {
    icon: Icon,
    label: String,
    handler: ActionHandler,
}

impl OwnedAction {
    fn run(&mut self, control: &str) {
        match &mut self.handler {
            ActionHandler::Callback(f) => f(),
            ActionHandler::Bound(emitter) => {
                if let Err(error) = emitter.emit(()) {
                    tracing::warn!(%error, %control, "row action refused its arguments");
                }
            }
        }
    }

    fn is_available(&self) -> bool {
        match &self.handler {
            ActionHandler::Callback(_) => true,
            ActionHandler::Bound(emitter) => emitter.is_available(),
        }
    }
}

struct OwnedSwipe {
    icon: Icon,
    label: String,
    destructive: bool,
    on_activate: Option<Box<dyn FnMut()>>,
    press: tilo_ui_base::widget::Press,
}

impl OwnedSwipe {
    fn run(&mut self) {
        if !self.press.is_none() {
            self.press.run();
        } else if let Some(callback) = &mut self.on_activate {
            callback();
        }
    }
}

const SWIPE_COMMIT: f64 = 0.4;

#[derive(Clone, Copy)]
enum SwipeMotion {
    Drag {
        id: u64,
        start: f64,
        held: f64,
    },
    Return {
        at: tilo_ui_base::time::Instant,
        from: f64,
    },
}

impl ListRow {
    /// A title allowed a second line can share a narrower band with a
    /// trailing action. Use the same threshold when a wrapped control
    /// reclaims its place beside the title after a resize.
    fn minimum_text_band(&self, metrics: &RowMetrics) -> f64 {
        let lines = if self.wrap_title { 6.0 } else { 8.0 };
        lines * f64::from(metrics.title.line_height_px())
    }
}

struct Changed {
    by: Person,
    spoken: String,
    said: String,
    show: Option<Box<dyn FnMut()>>,
}

/// The change a retained row shows, as [`ListRow::shown_change`] reads it: who made it,
/// what they are called, what they did (the sentence under the title), and what assistive
/// technology hears of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShownChange<'a> {
    pub by: &'a Person,
    pub said: &'a str,
    pub spoken: &'a str,
}

/// A retained list row. Construct with a stable id and a title; press
/// activates it (pointer, Enter/Space, or assistive technology).
pub struct ListRow {
    title: String,
    item: Option<String>,
    /// The field of the item the title shows ([`Self::edits`]).
    edits: Option<String>,
    prefix: Option<String>,
    laid_out: bool,
    title_elided: bool,
    two_line_title: bool,
    wrap_title: bool,
    file_name: bool,
    tile: bool,
    title_family: Option<FontChoice>,
    subtitle: Option<String>,
    secondary: Option<String>,
    /// Where the row stands, when it is part of something it is not drawn under: a subtask's
    /// task. Said after the title in the row's name.
    within: Option<String>,
    /// The most lines the secondary text may take: the count the row asked for.
    secondary_line_count: u8,
    /// The lines it takes at the width the row leaves it, once laid out: a caption
    /// wraps onto as many lines as it needs, and the row is as tall as they are.
    secondary_shown: Option<u8>,
    note: Option<String>,
    meta: Option<String>,
    meta_spans: Vec<(String, Tone)>,
    value: Option<(String, RowValue)>,
    value_digits: u8,
    mark: Option<Icon>,
    mark_label: Option<String>,
    mark_tone: Tone,
    tags: Vec<(String, ChipStyle)>,
    count: Option<usize>,
    avatar: Option<FactAvatar>,
    // Only rows awaiting a portrait hold addresses. Rebinding drops both old requests.
    portraits: Option<Box<PendingPortraits>>,
    /// Who made it, as the cell ([`ListRow::author_cell`]).
    author: Option<AuthorCell>,
    leading: Option<Leading>,
    leading_column: Option<f64>,
    /// Keep the glyph column whether or not this row has a glyph ([`ListRowFace::glyph_column`]).
    glyph_column: bool,
    /// The column a leading control takes, left empty ([`ListRowFace::leading_empty`]).
    leading_empty: bool,
    nested: bool,
    depth: u32,
    chevron_column: f64,
    /// The box the list holding the row lifts it in ([`Self::set_lift_box`]).
    lift_box: Option<Rect>,
    column_badges: Option<std::rc::Rc<[String]>>,
    pub(crate) shared_leading: Option<f64>,
    /// An icon in a mixed list leaves the same room before its title as a checkbox.
    pub(crate) checkbox_column: bool,
    pub(crate) shared_after_trailing: Option<f64>,
    leading_tooltip: Option<String>,
    tooltip: Option<String>,
    description: Option<String>,
    /// The files the row can be dragged out of the window with
    /// ([`tilo_ui_base::carry_out`]), by their offer's key.
    carries_out: Option<String>,
    status: Option<RowStatus>,
    change: Option<Changed>,
    pub(super) completion_history: bool,
    struck: bool,
    quiet: bool,
    faint: bool,
    disclosure: bool,
    checked: Option<RowCheck>,
    emphasized: bool,
    selected: bool,
    join: RowJoin,
    separator: bool,
    next_selected: bool,
    actions: Vec<OwnedAction>,
    hovered_action: Option<usize>,
    armed_action: Option<usize>,
    tooltips_suppressed: bool,
    pressed_part: tilo_ui_controls::pointer_replay::HeldPress<RowPart>,
    shortcuts: Vec<(tilo_ui_base::platform::Shortcut, std::rc::Rc<dyn Fn()>)>,
    swipe: Option<OwnedSwipe>,
    swipe_motion: Option<SwipeMotion>,
    swipe_offset: f64,
    trailing: Option<Trailing>,
    below: Option<Below>,
    note_line: Option<NoteLine>,
    band: Band,
    activation: Activation,
    /// The list's action a press on the row runs, where the row is a destination of a list that
    /// chooses (a press opens what the row stands for): the row is a control of the list's, so a
    /// reader, an agent and a press by name reach it even where the view binds no event of its
    /// own to the row.
    list_action: Option<String>,
    check_binding: Option<tilo_ui_base::widget::binding::BoxedBinding<bool>>,
    check_action: Option<tilo_ui_base::widget::ActionEmitter<()>>,
    /// What the box edits, when the app binds it to a field and gives it no action of its own: the
    /// identity anyone looks it up by, as the host names the field.
    check_identity: Option<String>,
    /// The one call a press of the box makes, as the host that laid the view out said it
    /// ([`AccessNode::press`]).
    check_press: Option<String>,
    environment: tilo_ui_base::interaction::InteractionEnvironment,
    metrics: Option<RowMetrics>,
    theme: Option<Theme>,
    rect: Rect,
    dirty: bool,
    feel: tilo_ui_base::motion::Feel,
    check: tilo_ui_controls::widget::checkbox::CheckMotion,
    check_pose: Option<tilo_ui_controls::widget::checkbox::CheckPose>,
    hand_on: tilo_ui_base::motion::HandOn<KeptRow>,
    card: bool,
    card_lift: Option<Box<super::card::CardLift>>,
    painted_selection: Option<bool>,
    measured_title_lines: u8,
    inline_card_value: bool,
    dense: bool,
    /// Stands as a row of an outline ([`Self::outline`]).
    outline: bool,
    row_height: Option<f64>,
}

impl ListRow {
    fn follow_portraits(&mut self) {
        let Some(pending) = &mut self.portraits else {
            return;
        };
        let pictures = crate::pictures::Pictures::window();
        let mut load = |address: &mut Option<crate::widget::PictureSource>,
                        slot: &mut Option<ImageData>| {
            let Some(source) = address else { return };
            if let Some(image) = pictures.get(source) {
                *slot = Some(image);
                *address = None;
                self.dirty = true;
            } else if pictures.failed(source) {
                *address = None;
            }
        };
        if let Some(Leading::Avatar { image, .. } | Leading::Face { image, .. }) = &mut self.leading
        {
            load(&mut pending.leading, image);
        }
        if let Some(fact) = &mut self.avatar {
            load(&mut pending.fact, &mut fact.image);
        }
        if pending.leading.is_none() && pending.fact.is_none() {
            self.portraits = None;
        }
    }

    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self::new_owned(id.into(), title.into())
    }

    fn new_owned(id: String, title: String) -> Self {
        Self {
            title,
            item: None,
            edits: None,
            prefix: None,
            laid_out: false,
            title_elided: false,
            two_line_title: false,
            wrap_title: false,
            file_name: false,
            tile: false,
            title_family: None,
            subtitle: None,
            secondary: None,
            within: None,
            note: None,
            secondary_line_count: 1,
            secondary_shown: None,
            meta: None,
            meta_spans: Vec::new(),
            value: None,
            value_digits: 0,
            mark: None,
            mark_label: None,
            mark_tone: Tone::Neutral,
            tags: Vec::new(),
            count: None,
            portraits: None,
            avatar: None,
            author: None,
            leading: None,
            leading_column: None,
            glyph_column: false,
            leading_empty: false,
            nested: false,
            depth: 0,
            chevron_column: 0.0,
            lift_box: None,
            column_badges: None,
            shared_leading: None,
            checkbox_column: false,
            shared_after_trailing: None,
            leading_tooltip: None,
            carries_out: None,
            tooltip: None,
            description: None,
            status: None,
            change: None,
            completion_history: false,
            struck: false,
            quiet: false,
            faint: false,
            disclosure: false,
            checked: None,
            emphasized: false,
            selected: false,
            join: RowJoin::NONE,
            separator: false,
            next_selected: false,
            actions: Vec::new(),
            hovered_action: None,
            armed_action: None,
            tooltips_suppressed: false,
            pressed_part: tilo_ui_controls::pointer_replay::HeldPress::default(),
            shortcuts: Vec::new(),
            swipe: None,
            swipe_motion: None,
            swipe_offset: 0.0,
            trailing: None,
            below: None,
            note_line: None,
            band: Band::new(),
            activation: Activation::new(id),
            list_action: None,
            check_binding: None,
            check_action: None,
            check_identity: None,
            check_press: None,
            environment: tilo_ui_base::interaction::InteractionEnvironment::default(),
            metrics: None,
            theme: None,
            rect: Rect::ZERO,
            dirty: true,
            feel: tilo_ui_base::motion::Feel::Standard,
            check: tilo_ui_controls::widget::checkbox::CheckMotion::default(),
            check_pose: None,
            hand_on: tilo_ui_base::motion::HandOn::default(),
            card: false,
            card_lift: None,
            painted_selection: None,
            measured_title_lines: 1,
            inline_card_value: false,
            dense: false,
            outline: false,
            row_height: None,
        }
    }

    fn metrics(&self, theme: &Theme) -> RowMetrics {
        if self.card {
            RowMetrics::card(theme)
        } else if self.dense {
            RowMetrics::dense(theme)
        } else if self.outline {
            RowMetrics::outline(theme)
        } else if self.subtitle.is_some() && self.secondary.is_some() {
            RowMetrics::preview(theme)
        } else {
            RowMetrics::new(theme)
        }
    }

    /// Show the row as a dense row: one quiet line at the caption's size, as tall as that
    /// line and its inset (a reference under content).
    #[must_use]
    pub fn dense(mut self) -> Self {
        self.set_dense();
        self
    }

    /// Stand the row `px` tall, rather than the list's row height for what it holds
    /// ([`ListRowFace::row_height`]).
    #[must_use]
    pub fn row_height(mut self, px: f32) -> Self {
        self.row_height = Some(f64::from(px));
        self.dirty = true;
        self
    }

    /// [`Self::dense`], for a row a host has already built.
    pub fn set_dense(&mut self) {
        self.dense = true;
        self.dirty = true;
    }

    /// Whether the row stands dense ([`ListRowFace::dense`]).
    #[must_use]
    pub const fn is_dense(&self) -> bool {
        self.dense
    }

    /// Show the row as a card: a surface of its own, its title wrapped over up to
    /// [`CARD_TITLE_LINES`] lines. Facts go below the text. A lone reference can sit
    /// beside the title when the measured row fits both.
    #[must_use]
    pub fn card(mut self) -> Self {
        self.set_card();
        self
    }

    /// [`Self::card`], for a row a host has already built.
    pub fn set_card(&mut self) {
        self.card = true;
        self.dirty = true;
    }

    /// Whether the row stands as a card: its own surface, as a card component showed it
    /// ([`CardBody::show_as_card`]).
    #[must_use]
    pub const fn is_card(&self) -> bool {
        self.card
    }

    /// Have a press on the row (or Enter or Space while it has the keyboard) report
    /// `event`: what a component's card does when it opens what it stands for.
    pub fn set_activate(&mut self, event: tilo_ui_base::component::Event) {
        self.activation.set_item_event(
            event,
            matches!(self.checked, Some(RowCheck::Multiple(_) | RowCheck::Mixed)),
        );
        self.dirty = true;
    }

    /// The commands the row's menu offers with the keys they declare: pressing one while
    /// the row has the keyboard runs it, as choosing it in the menu does.
    #[must_use]
    pub fn shortcuts(
        mut self,
        shortcuts: Vec<(tilo_ui_base::platform::Shortcut, std::rc::Rc<dyn Fn()>)>,
    ) -> Self {
        self.shortcuts = shortcuts;
        self
    }

    /// See [`ListRowFace::two_line_title`].
    #[must_use]
    pub fn two_line_title(mut self) -> Self {
        self.two_line_title = true;
        self
    }

    /// See [`ListRowFace::title_family`]: only for a list of fonts.
    #[must_use]
    pub fn title_family(mut self, family: FontChoice) -> Self {
        self.title_family = Some(family);
        self
    }

    /// See [`ListRowFace::subtitle`].
    #[must_use]
    pub fn subtitle(mut self, text: impl Into<String>) -> Self {
        self.subtitle = Some(text.into());
        self
    }

    /// See [`ListRowFace::secondary`].
    #[must_use]
    pub fn secondary(mut self, text: impl Into<String>) -> Self {
        self.secondary = Some(text.into());
        self.secondary_shown = None;
        self
    }

    /// Where the row stands, when it is part of something it is not drawn under: a subtask's
    /// task. The row says it after its title in its name, as it draws it under the title.
    #[must_use]
    pub fn within(mut self, text: impl Into<String>) -> Self {
        self.within = Some(text.into());
        self
    }

    /// See [`ListRowFace::two_line_secondary`].
    #[must_use]
    pub fn two_line_secondary(mut self) -> Self {
        self.secondary_line_count = 2;
        self.secondary_shown = None;
        self
    }

    /// See [`ListRowFace::secondary_lines`].
    #[must_use]
    pub fn secondary_lines(mut self, lines: u8) -> Self {
        self.secondary_line_count = lines.clamp(1, 4);
        self.secondary_shown = None;
        self
    }

    /// See [`ListRowFace::note`].
    #[must_use]
    pub fn note(mut self, text: impl Into<String>) -> Self {
        self.note = Some(text.into());
        self
    }

    /// See [`ListRowFace::meta`].
    #[must_use]
    pub fn meta(mut self, text: impl Into<String>) -> Self {
        self.meta = Some(text.into());
        self
    }

    /// See [`ListRowFace::meta_spans`].
    #[must_use]
    pub fn meta_spans(mut self, spans: &[(&str, Tone)]) -> Self {
        self.meta_spans = spans
            .iter()
            .map(|(text, tone)| ((*text).to_owned(), *tone))
            .collect();
        self
    }

    /// Say which item of its collection the row shows
    /// ([`AccessNode::item`](tilo_ui_base::a11y::AccessNode::item)): a task's issue, a note's
    /// block.
    #[must_use]
    pub fn item(mut self, item: impl Into<String>) -> Self {
        self.item = Some(item.into()).filter(|item| !item.is_empty());
        self.dirty = true;
        self
    }

    /// Name the field of the row's item its title shows (`title`): a write there, an agent's
    /// rename, is drawn on the title as on the field that edits it
    /// ([`TextInput::set_edits`](crate::widget::TextInput::set_edits)), the characters it wrote
    /// in the writer's colour and its caret wearing what it did.
    #[must_use]
    pub fn edits(mut self, field: impl Into<String>) -> Self {
        self.edits = Some(field.into());
        self.dirty = true;
        self
    }

    /// A quiet word before the title, on its line and in the weaker ink: the item's reference
    /// (`#1`), apart from the title it names.
    #[must_use]
    pub fn prefix(mut self, word: impl Into<String>) -> Self {
        self.prefix = Some(word.into()).filter(|word| !word.is_empty());
        self.dirty = true;
        self
    }

    /// See [`ListRowFace::value`].
    #[must_use]
    pub fn value(mut self, text: impl Into<String>) -> Self {
        self.value = Some((text.into(), RowValue::Body));
        self
    }

    /// Align trailing values across rows, including rows with no value,
    /// by reserving this many tabular digits in the current caption font.
    #[must_use]
    pub fn value_digits(mut self, digits: u8) -> Self {
        self.value_digits = digits;
        self
    }

    /// See [`ListRowFace::title_value`].
    #[must_use]
    pub fn title_value(mut self, text: impl Into<String>) -> Self {
        self.value = Some((text.into(), RowValue::Title));
        self
    }

    /// Replace the trailing value (a ticking clock).
    pub fn set_value(&mut self, text: impl Into<String>) {
        let text = text.into();
        if let Some((value, _)) = &mut self.value {
            if *value != text {
                *value = text;
                self.dirty = true;
            }
        } else {
            self.value = Some((text, RowValue::Body));
            self.dirty = true;
        }
    }

    /// See [`ListRowFace::mark`].
    #[must_use]
    pub fn mark(mut self, icon: Icon) -> Self {
        self.mark = Some(icon);
        self
    }

    /// The row can be dragged out of the window, onto the computer's desktop
    /// or file manager, with the files offered under `key`
    /// ([`tilo_ui_base::carry_out::Offers::offer`]).
    #[must_use]
    pub fn carries_out(mut self, key: impl Into<String>) -> Self {
        self.carries_out = Some(key.into());
        self
    }

    /// The tone the row's mark and its checkbox ring read in ([`ListRowFace::mark_tone`]).
    #[must_use]
    pub fn mark_tone(mut self, tone: Tone) -> Self {
        self.mark_tone = tone;
        self
    }

    /// See [`ListRowFace::tags`].
    #[must_use]
    pub fn tags(mut self, tags: &[(&str, ChipStyle)]) -> Self {
        self.tags = tags
            .iter()
            .map(|(label, style)| ((*label).to_owned(), *style))
            .collect();
        self
    }

    /// See [`ListRowFace::count`].
    #[must_use]
    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    /// A person's avatar in the leading column: the row _is_ the person (a contact, an
    /// account).
    #[must_use]
    pub fn avatar(mut self, name: impl Into<String>, identity: impl Into<String>) -> Self {
        self.leading = Some(Leading::Avatar {
            name: name.into(),
            identity: identity.into(),
            image: None,
            square: false,
            glyph: None,
            tint: None,
            agent: false,
        });
        self
    }

    /// Who made what the row shows, as the cell the toolkit paints everywhere: the
    /// person's face and name, then the software that wrote for them as a chip wearing
    /// its own mark ([`RowAuthor`]). Shown instead of the person's face and meta, so a row
    /// an agent wrote names the person it was written for and the agent beside it.
    #[must_use]
    pub fn author_cell(mut self, person: impl Into<String>, identity: impl Into<String>) -> Self {
        self.author = Some(AuthorCell {
            person: person.into(),
            identity: identity.into(),
            image: None,
            writer: None,
        });
        self
    }

    /// The writer of an [`Self::author_cell`]: what wrote for the person, in the hue its
    /// mark wears.
    #[must_use]
    pub fn author_writer(mut self, label: impl Into<String>, hue: PresenceHue) -> Self {
        if let Some(author) = &mut self.author {
            author.writer = Some((label.into(), hue));
        }
        self
    }

    /// The leading avatar is an agent's own face ([`AvatarFace::agent`]), in its tint.
    #[must_use]
    pub fn agent_face(mut self) -> Self {
        if let Some(Leading::Avatar { agent, square, .. }) = &mut self.leading {
            *agent = true;
            *square = true;
        }
        self
    }

    /// An app without artwork of its own in the leading avatar: its glyph on the neutral
    /// square, the mark the shell shows for it ([`AvatarFace::glyph`]).
    #[must_use]
    pub fn avatar_glyph(mut self, icon: Icon) -> Self {
        if let Some(Leading::Avatar { glyph, .. }) = &mut self.leading {
            *glyph = Some(icon);
        }
        self
    }

    /// The person's picture for the leading avatar.
    #[must_use]
    pub fn avatar_image(mut self, image: ImageData) -> Self {
        if let Some(Leading::Avatar { image: slot, .. }) = &mut self.leading {
            *slot = Some(image);
        }
        self
    }

    /// Make the leading avatar square: an account or a site, not a person.
    #[must_use]
    pub fn square(mut self) -> Self {
        if let Some(Leading::Avatar { square, .. }) = &mut self.leading {
            *square = true;
        }
        self
    }

    /// Tint the leading avatar in `hue`, one of the presence palette's colours, instead of
    /// the hue its identity derives: what an agent's client looks like (warm for one, cool
    /// for another), in every theme.
    #[must_use]
    pub fn avatar_hue(mut self, hue: PresenceHue) -> Self {
        if let Some(Leading::Avatar { tint, .. }) = &mut self.leading {
            *tint = Some(AvatarTint::Hue(hue));
        }
        self
    }

    /// Play the row's own motion — its mark, its coming and going in a list — at `feel`
    /// rather than the theme's pace.
    #[must_use]
    pub fn with_feel(mut self, feel: tilo_ui_base::motion::Feel) -> Self {
        self.feel = feel;
        self
    }

    /// [`Self::with_feel`] on a row already built.
    pub fn set_feel(&mut self, feel: tilo_ui_base::motion::Feel) {
        if self.feel != feel {
            self.feel = feel;
            self.dirty = true;
        }
    }

    /// See [`ListRowFace::leading_column`].
    #[must_use]
    pub fn leading_column(mut self, width: f64) -> Self {
        self.leading_column = Some(width);
        self
    }

    /// See [`ListRowFace::glyph_column`].
    #[must_use]
    pub fn glyph_column(mut self, keep: bool) -> Self {
        self.glyph_column = keep;
        self
    }

    /// See [`ListRowFace::nested`].
    #[must_use]
    pub fn nested(mut self) -> Self {
        self.nested = true;
        self
    }

    /// See [`ListRowFace::leading_empty`].
    #[must_use]
    pub fn leading_empty(mut self, empty: bool) -> Self {
        self.leading_empty = empty;
        self
    }

    /// See [`ListRowFace::chevron_column`].
    #[must_use]
    pub fn chevron_column(mut self, px: f64) -> Self {
        self.chevron_column = px.max(0.0);
        self
    }

    /// See [`ListRowFace::depth`].
    #[must_use]
    pub fn depth(mut self, depth: u32) -> Self {
        self.depth = depth;
        self
    }

    /// The leading column fits every badge in `badges`, measured when the
    /// row is laid out: the rows of a
    /// [`VirtualList`](crate::widget::virtual_list::VirtualList), which
    /// mounts only those on screen, keep one title edge with the rest.
    #[must_use]
    pub fn badge_column(mut self, badges: std::rc::Rc<[String]>) -> Self {
        self.column_badges = Some(badges);
        self
    }

    /// What the pointer resting on the row shows, where no part of it (the leading badge,
    /// an action, a title cut short) says more.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// What a reader hears of the row beyond its name and value — a task's status beside
    /// its reference, say.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub fn active(mut self) -> Self {
        self.status = Some(RowStatus::Active);
        self
    }

    #[must_use]
    pub fn warning(mut self) -> Self {
        self.status = Some(RowStatus::Warning);
        self
    }

    #[must_use]
    pub fn error(mut self) -> Self {
        self.status = Some(RowStatus::Error);
        self
    }

    #[must_use]
    pub fn idle(mut self) -> Self {
        self.status = Some(RowStatus::Idle);
        self
    }

    /// The row stands for a removed item: its title struck through
    /// ([`ListRowFace::struck`]).
    #[must_use]
    pub fn struck(mut self) -> Self {
        self.set_struck();
        self
    }

    /// [`Self::struck`], for a row already built.
    pub fn set_struck(&mut self) {
        self.dirty |= !self.struck;
        self.struck = true;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub const fn is_struck(&self) -> bool {
        self.struck
    }

    /// The row reads as subordinate to the rows around it: its title in the weaker ink
    /// ([`ListRowFace::quiet`]).
    #[must_use]
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// The row reads as one a window shows for where another stands
    /// ([`ListRowFace::faint`]).
    #[must_use]
    pub fn faint(mut self) -> Self {
        self.faint = true;
        self
    }

    /// A change `by` made to what the row shows and the person has not seen: their face on
    /// the trailing edge and their colour faintly under the row, at its own height, and `said`
    /// as a line under the row's title; `spoken` (who, in which run) on hover and to assistive
    /// technology; pressing the face runs `show`.
    #[must_use]
    pub fn change(
        mut self,
        by: Person,
        spoken: impl Into<String>,
        said: impl Into<String>,
        show: Option<Box<dyn FnMut()>>,
    ) -> Self {
        let spoken = spoken.into();
        if self.tooltip.is_none() {
            self.tooltip = Some(spoken.clone());
        }
        self.change = Some(Changed {
            by,
            spoken,
            said: said.into(),
            show,
        });
        self
    }

    /// The change the row shows, while the person has not seen it: who made it, what they
    /// are called and what they did, as the row draws them.
    #[must_use]
    pub fn shown_change(&self) -> Option<ShownChange<'_>> {
        let change = self.change.as_ref()?;
        Some(ShownChange {
            by: &change.by,
            said: &change.said,
            spoken: &change.spoken,
        })
    }

    /// Hide this row's tooltip while something the host paints covers the list it stands
    /// in: the list keeps the flag over every row it mounts
    /// ([`crate::widget::VirtualList`]).
    pub(crate) fn suppress_tooltips(&mut self, suppressed: bool) {
        self.tooltips_suppressed = suppressed;
    }

    /// The presence dot of `person`, in the hue they wear.
    #[must_use]
    pub fn presence(mut self, person: &Person) -> Self {
        self.status = Some(RowStatus::Presence(person.hue));
        self
    }

    /// A trailing chevron: activating the row opens a page.
    #[must_use]
    pub fn disclosure(mut self) -> Self {
        self.disclosure = true;
        self
    }

    /// See [`ListRowFace::checked`].
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(RowCheck::Single(checked));
        self
    }

    /// Show a trailing box for a choice in a set. The whole row activates
    /// the choice, leaving its leading column available for artwork.
    #[must_use]
    pub fn choice(mut self, chosen: bool) -> Self {
        self.checked = Some(RowCheck::Multiple(chosen));
        self
    }

    /// Move the check of a single-choice list.
    pub fn set_checked(&mut self, checked: bool) {
        if self.checked != Some(RowCheck::Single(checked)) {
            self.checked = Some(RowCheck::Single(checked));
            self.dirty = true;
        }
    }

    /// Unread or otherwise new: the title takes the strong weight.
    #[must_use]
    pub fn emphasized(mut self, emphasized: bool) -> Self {
        self.emphasized = emphasized;
        self
    }

    #[must_use]
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// A disabled row is dimmed, skipped by focus and inert.
    #[must_use]
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.activation.state.disabled = !enabled;
        self
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.activation.state.disabled == enabled {
            self.activation.state.disabled = !enabled;
            self.dirty = true;
        }
    }

    /// One persistent control at the trailing edge: a [`Toggle`], a [`Button`], a
    /// [`ToggleGroup`], a small [`ProgressRing`] or a [`Badge`].
    #[must_use]
    pub fn trailing(mut self, control: Element) -> Self {
        self.trailing = Some(Trailing {
            element: control,
            node: None,
            wrapped: false,
            natural: 0.0,
            margins: 0.0,
            fill: None,
            own_min: taffy::Dimension::auto(),
            on_disclosure_column: false,
        });
        self
    }

    /// [`Self::trailing`] for an icon button that opens what the row is about while the row
    /// itself does something else (a network row that connects, its chevron opening the
    /// network's page).
    #[must_use]
    pub fn trailing_disclosure(self, button: Element) -> Self {
        let mut row = self.trailing(button);
        if let Some(trailing) = &mut row.trailing {
            trailing.on_disclosure_column = true;
        }
        row
    }

    /// Whether the trailing control sits under the text (the row is narrow).
    pub fn trailing_wrapped(&self) -> bool {
        self.trailing.as_ref().is_some_and(|t| t.wrapped)
    }

    /// Set by the list the row sits in ([`crate::widget::Section`]): whether a separator
    /// runs under the row and whether the row below is selected, which hides it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn separator_state(&self) -> (bool, bool) {
        (self.separator, self.next_selected)
    }

    /// Set by the list: which selected neighbours this row's lift joins.
    pub(crate) fn set_join(&mut self, join: RowJoin) {
        if self.join != join {
            self.join = join;
            self.dirty = true;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn join(&self) -> RowJoin {
        self.join
    }

    /// Set by the list: the badge column its consecutive rows share.
    pub(crate) fn set_shared_leading(&mut self, width: Option<f64>) {
        if self.shared_leading != width {
            self.shared_leading = width;
            self.dirty = true;
        }
    }

    /// The leading column this row was given by its list, as a test reads it.
    #[cfg(test)]
    pub(crate) fn shared_leading_for_tests(&self) -> Option<f64> {
        self.shared_leading
    }

    /// Set by the list: the width its consecutive rows keep after their
    /// trailing controls, so the controls stand in one column.
    pub(crate) fn set_shared_after_trailing(&mut self, width: Option<f64>) {
        if self.shared_after_trailing != width {
            self.shared_after_trailing = width;
            self.dirty = true;
        }
    }

    /// The width this row's marks take after its trailing control, for
    /// the list to share across its rows; none without a control.
    pub(crate) fn marks_after_trailing(&self, theme: &Theme) -> f64 {
        if self.trailing.is_none() {
            return 0.0;
        }
        let m = self.metrics(theme);
        self.with_face(|face| face.marks_after_trailing(&m))
    }

    /// Add an action revealed while the row is hovered or focused.
    #[must_use]
    pub fn action(
        mut self,
        icon: Icon,
        label: impl Into<String>,
        on_activate: impl FnMut() + 'static,
    ) -> Self {
        self.actions.push(OwnedAction {
            icon,
            label: label.into(),
            handler: ActionHandler::Callback(Box::new(on_activate)),
        });
        self
    }

    /// [`Self::action`] through an exported resource action: the host
    /// resolves its policy (and asks for confirmation where it must) before
    /// it runs, and the action shows only while it is available.
    #[must_use]
    pub fn action_binding(
        mut self,
        icon: Icon,
        label: impl Into<String>,
        binding: tilo_actions::ActionBinding<()>,
    ) -> Self {
        self.actions.push(OwnedAction {
            icon,
            label: label.into(),
            handler: ActionHandler::Bound(ActionEmitter::new(tilo_ui_controls::Bind::bound(
                binding,
            ))),
        });
        self
    }

    /// Swiping the row toward its leading edge reveals `icon`; releasing past the threshold
    /// runs `on_activate`.
    #[must_use]
    pub fn swipe_action(
        mut self,
        icon: Icon,
        label: impl Into<String>,
        destructive: bool,
        on_activate: impl FnMut() + 'static,
    ) -> Self {
        self.swipe = Some(OwnedSwipe {
            icon,
            label: label.into(),
            destructive,
            on_activate: Some(Box::new(on_activate)),
            press: tilo_ui_base::widget::Press::default(),
        });
        self
    }

    /// Swiping the row toward its leading edge reveals `icon`; releasing past the threshold
    /// runs `binding` as its action, as [`Self::action_binding`] runs a trailing action.
    #[must_use]
    pub fn swipe_binding(
        mut self,
        icon: Icon,
        label: impl Into<String>,
        destructive: bool,
        binding: tilo_actions::ActionBinding<()>,
    ) -> Self {
        self.swipe = Some(OwnedSwipe {
            icon,
            label: label.into(),
            destructive,
            on_activate: None,
            press: tilo_ui_base::widget::Press::of(tilo_ui_base::component::Event::Action(
                tilo_ui_controls::Bind::bound(binding),
            )),
        });
        self
    }

    /// Run `f` when the row is activated.
    #[must_use]
    pub fn on_activate(mut self, f: impl FnMut() + 'static) -> Self {
        self.activation.set_callback(Box::new(f));
        self
    }

    /// Route activation through an exported resource action.
    #[must_use]
    pub fn on_action(mut self, binding: tilo_actions::ActionBinding<()>) -> Self {
        self.activation.set_action(binding);
        self
    }

    /// A press that opens or shows something: a double-click asks for it once.
    #[must_use]
    pub fn on_open(mut self, f: impl FnMut() + 'static) -> Self {
        self.activation.set_open(Box::new(f));
        self
    }

    pub fn set_selected(&mut self, selected: bool) {
        if self.selected != selected {
            self.selected = selected;
            self.dirty = true;
        }
    }

    pub fn is_selected(&self) -> bool {
        self.selected
    }

    /// The action a press on this row runs, where the row stands for a destination of a list that
    /// chooses: the list's own press for the row, so a person tapping it, a screen reader
    /// activating it and an agent naming it are the one press. The row then publishes itself as
    /// a control of the list, under its name.
    pub fn set_list_action(&mut self, target: impl Into<String>) {
        self.list_action = Some(target.into());
    }

    fn reveal_actions(&self) -> bool {
        (self.selected && !self.environment.supports_hover()) || self.armed_action.is_some()
    }

    fn outer(&self) -> Rect {
        if self.card {
            return self.rect;
        }
        let bleed = self.metrics.as_ref().map_or(0.0, |m| m.bleed);
        self.rect.inflate(bleed, 0.0)
    }

    fn text_band(&self) -> Rect {
        let outer = self.outer();
        // A control wrapped under the text, a part standing there or the note on its own line
        // leaves the text the band at the row's top.
        if self.below.is_some()
            || self.note_line.as_ref().is_some_and(|line| line.under)
            || self.trailing.as_ref().is_some_and(|t| t.wrapped)
        {
            return Rect::new(
                outer.x0,
                outer.y0,
                outer.x1,
                outer.y0 + f64::from(self.band.height),
            );
        }
        outer
    }

    fn trailing_reserve(&self) -> Option<f64> {
        let trailing = self.trailing.as_ref()?;
        (!trailing.wrapped).then(|| trailing.element.get_rect().width())
    }

    /// Checklists, portraits and rows asking to wrap use a second line only if needed. Measure in the same
    /// column as paint so the room used by a check, disclosure or fact is reserved.
    /// The band already excludes a trailing control, if there is one.
    fn fit_row_title(&mut self, width: f64, text: &mut TextRenderer) {
        if self.card || self.two_line_title {
            return;
        }
        let lines = if (self.wrap_title
            || matches!(self.leading, Some(Leading::Checkbox { .. }))
            || matches!(
                self.leading,
                Some(Leading::Media {
                    aspect: MediaAspect::Portrait,
                    ..
                })
            ))
            && let (Some(m), Some(theme)) = (&self.metrics, &self.theme)
        {
            let band = Rect::new(-m.bleed, 0.0, width + m.bleed, 1.0);
            self.with_face_over(None, None, |face| {
                let geo = face.geometry(band, m, text, theme);
                let room = face.title_width(&geo, text, theme, m);
                let title = face.shown_title();
                if title.contains('\n')
                    || text.measure_style(&title, None, &face.title_style(m)).0 > room
                {
                    2
                } else {
                    1
                }
            })
        } else {
            1
        };
        if self.measured_title_lines != lines {
            self.measured_title_lines = lines;
            self.dirty = true;
        }
    }

    /// How many lines the secondary text takes in a text band `width` wide and `height` tall, no
    /// more than the row asked for: `None` for a row without one. A caption wraps onto as many
    /// lines as it needs and the row is as tall as they are, however wide the control beside it.
    fn secondary_lines_at(&self, width: f64, height: f64, text: &mut TextRenderer) -> Option<u8> {
        let secondary = self.secondary.as_deref()?;
        if self.secondary_line_count == 1 {
            return Some(1);
        }
        let metrics = self.metrics.as_ref()?;
        let theme = self.theme.as_ref()?;
        let band = Rect::new(0.0, 0.0, width, height.max(1.0));
        let width = self.with_face_over(None, None, |face| {
            let geo = face.geometry(band, metrics, text, theme);
            (geo.second_right - geo.text_x).max(0.0)
        });
        let lines = text
            .wrap_lines(
                secondary,
                &metrics.secondary,
                tilo_ui_base::num::f32_of_f64(width),
            )
            .len();
        Some(lines.clamp(1, usize::from(self.secondary_line_count)) as u8)
    }

    /// The grid the row laid itself out on, for an audit comparing rows with each other. Read
    /// from the geometry the row paints from, so the two never disagree.
    fn grid(&self) -> Option<tilo_ui_base::widget::RowLayout> {
        let metrics = self.metrics.as_ref()?;
        let theme = self.theme.as_ref()?;
        let band = self.text_band();
        Some(tilo_ui_base::text_render::with_layout_renderer(
            theme,
            |text| {
                self.with_face(|face| {
                    let geo = face.geometry(band, metrics, text, theme);
                    let content_right = band.x1 - metrics.bleed;
                    let mut facts_left = content_right;
                    if let Some(right) = geo.marks_right {
                        facts_left = facts_left.min(right - face.marks_width(metrics));
                    }
                    if let Some(count_right) = geo.count_right {
                        facts_left = facts_left.min(count_right);
                    }
                    if let Some(avatar) = geo.avatar {
                        facts_left = facts_left.min(avatar.x0);
                    }
                    if self.value.is_some() {
                        facts_left = facts_left.min(geo.value_right);
                    }
                    if let Some(trailing) = geo.trailing {
                        facts_left = facts_left.min(trailing.x0);
                    }
                    facts_left = facts_left.min(geo.meta_left).max(geo.text_right);
                    tilo_ui_base::widget::RowLayout {
                        depth: self.depth,
                        content_left: tilo_ui_base::num::f32_of_f64(geo.leading.x0),
                        text_x: tilo_ui_base::num::f32_of_f64(geo.text_x),
                        text_right: tilo_ui_base::num::f32_of_f64(geo.text_right),
                        facts_left: tilo_ui_base::num::f32_of_f64(facts_left),
                        content_right: tilo_ui_base::num::f32_of_f64(content_right),
                        marks_left: geo.marks_right.map(|right| {
                            tilo_ui_base::num::f32_of_f64(right - face.marks_width(metrics))
                        }),
                    }
                })
            },
        ))
    }

    /// The row as the face it draws, read by its own layout and paint, the list that builds it and
    /// its tests.
    pub fn with_face<R>(&self, f: impl FnOnce(&ListRowFace<'_>) -> R) -> R {
        self.with_face_over(self.trailing_reserve(), self.secondary_shown, f)
    }

    /// [`Self::with_face`], with the width the trailing control takes and the lines its secondary
    /// text takes (the most the row asked for when `None`) said outright: a row measured before
    /// it is laid out at that width passes them.
    fn with_face_over<R>(
        &self,
        trailing_width: Option<f64>,
        secondary_lines: Option<u8>,
        f: impl FnOnce(&ListRowFace<'_>) -> R,
    ) -> R {
        let actions: Vec<RowAction<'_>> = self
            .actions
            .iter()
            .filter(|a| a.is_available())
            .map(|a| RowAction {
                icon: a.icon,
                label: &a.label,
            })
            .collect();
        let tags: Vec<(&str, ChipStyle)> = self
            .tags
            .iter()
            .map(|(label, style)| (label.as_str(), *style))
            .collect();
        let spans: Vec<(&str, Tone)> = self
            .meta_spans
            .iter()
            .map(|(text, tone)| (text.as_str(), *tone))
            .collect();
        let mut interaction = self.activation.state;
        // A row that does nothing when pressed (a setting's label beside its
        // switch, a reading) does not lift under the pointer: only what
        // acts answers hover.
        interaction.hovered &= self.environment.supports_hover() && self.answers_pointer();
        let mut face = ListRowFace::new(&self.title)
            .item(self.item.as_deref())
            .emphasized(self.emphasized)
            .selected(self.selected)
            .joined(self.join)
            .actions(&actions)
            .hovered_action(self.armed_action.or(self.hovered_action))
            .reveal_actions(self.reveal_actions())
            .tags(&tags)
            .meta_spans(&spans)
            .interaction(interaction);
        face.file_name = self.file_name;
        face.tile = self.tile;
        if self.answers_pointer() {
            face.min_target = f64::from(self.environment.minimum_collection_row());
        }
        if self.checkbox_column || matches!(self.leading, Some(Leading::Checkbox { .. })) {
            face.check_target = f64::from(self.environment.minimum_target());
        }
        if let Some(prefix) = &self.prefix {
            face = face.prefix(prefix);
        }
        if let Some(pose) = self.check_pose {
            face = face.check_pose(pose);
        }
        if self.card {
            face = face.card().title_lines(self.measured_title_lines);
            face.inline_card_value = self.inline_card_value;
        } else if self.two_line_title || self.measured_title_lines > 1 {
            face = face.two_line_title();
        }
        if self.dense {
            face = face.dense();
        }
        if self.outline {
            face = face.outline();
        }
        if let Some(height) = self.row_height {
            face.row_height = Some(height);
        }
        if let Some(family) = &self.title_family {
            face = face.title_family(family);
        }
        if let Some(subtitle) = &self.subtitle {
            face = face.subtitle(subtitle);
        }
        if let Some(secondary) = &self.secondary {
            face = face
                .secondary(secondary)
                .secondary_lines(secondary_lines.unwrap_or(self.secondary_line_count).max(1));
        }
        // Retain the requested capacity even after fitting the preview to one line.
        face.multiline_preview = self.secondary_line_count > 1;
        if let Some(within) = &self.within {
            face = face.within(within);
        }
        face.described = self.description.is_some();
        if let Some(note) = &self.note {
            face = face
                .note(note)
                .note_under(self.note_line.as_ref().is_some_and(|line| line.under));
        }
        if let Some(meta) = &self.meta {
            face = face.meta(meta);
        }
        face.value_digits = self.value_digits;
        if let Some((value, size)) = &self.value {
            face = match size {
                RowValue::Body => face.value(value),
                RowValue::Title => face.title_value(value),
            };
        }
        if let Some(mark) = self.mark {
            face = face.mark(mark).mark_tone(self.mark_tone);
            face.mark_label = self.mark_label.as_deref();
        }
        if let Some(count) = self.count {
            face = face.count(count);
        }
        face.checked = self.checked;
        if let Some(width) = self.shared_after_trailing {
            face = face.trailing_after(width);
        }
        if let Some(width) = self.leading_column.or(self.shared_leading) {
            face = face.leading_column(width);
        }
        face = face.glyph_column(self.glyph_column);
        face = face.nested(self.nested);
        face = face.leading_empty(self.leading_empty);
        face = face.depth(self.depth);
        face = face.chevron_column(self.chevron_column);
        if let Some(avatar) = &self.avatar {
            face = face.avatar(avatar.face());
        }
        if let Some(author) = &self.author {
            face = face.author(author.borrowed());
        }
        if let Some(leading) = &self.leading {
            face = face.leading(match leading {
                Leading::Avatar {
                    name,
                    identity,
                    image,
                    square,
                    glyph,
                    tint,
                    agent,
                } => {
                    let avatar = AvatarFace::new(name, identity).image(image.as_ref());
                    let avatar = if *square { avatar.square() } else { avatar };
                    let avatar = match glyph {
                        Some(glyph) => avatar.glyph(*glyph),
                        None => avatar,
                    };
                    let avatar = match tint {
                        Some(AvatarTint::Colour(colour)) => avatar.presence(*colour),
                        Some(AvatarTint::Hue(hue)) => avatar.hue(*hue),
                        None => avatar,
                    };
                    RowLeading::Avatar(if *agent { avatar.agent() } else { avatar })
                }
                Leading::Face {
                    who,
                    name,
                    identity,
                    image,
                    square,
                    glyph,
                    agent,
                    colour,
                } => {
                    let avatar = if let Some(who) = who {
                        AvatarFace::of(who)
                    } else {
                        let avatar = AvatarFace::new(name, identity);
                        let avatar = if *square { avatar.square() } else { avatar };
                        let avatar = match glyph {
                            Some(glyph) => avatar.glyph(*glyph),
                            None => avatar,
                        };
                        if *agent { avatar.agent() } else { avatar }
                    }
                    .image(image.as_ref())
                    .presence(*colour);
                    RowLeading::Face(tilo_ui_base::presence::Face {
                        avatar,
                        colour: *colour,
                        dimmed: false,
                        active: None,
                        scale: 1.0,
                        follows_you: false,
                    })
                }
                Leading::Icon(icon) => RowLeading::Icon(*icon),
                Leading::Badge(badge) => RowLeading::Badge(badge),
                Leading::Thumbnail(image) => RowLeading::Thumbnail(image),
                Leading::Media {
                    source,
                    aspect,
                    loaded,
                } => RowLeading::Media(
                    match (loaded, source) {
                        (Some(image), _) | (None, MediaSource::Image(image)) => {
                            MediaArt::Image(image)
                        }
                        (None, MediaSource::AppIcon(icon)) => MediaArt::AppIcon(icon),
                        (None, MediaSource::Kind(icon)) => MediaArt::Kind(*icon),
                        (None, MediaSource::Mosaic(images)) => MediaArt::Mosaic(images),
                        _ => MediaArt::Placeholder,
                    },
                    *aspect,
                ),
                Leading::Checkbox { checked, icon, .. } => RowLeading::Checkbox {
                    checked: *checked,
                    icon: *icon,
                },
                Leading::Series(index) => RowLeading::Series(*index),
                Leading::Swatch(colour) => RowLeading::Swatch(*colour),
                Leading::Signal(level) => RowLeading::Signal(*level),
            });
        }
        face = face.struck(
            self.struck
                || (!self.completion_history
                    && matches!(&self.leading, Some(Leading::Checkbox { checked: true, .. }))),
        );
        face = face.quiet(self.quiet).faint(self.faint);
        if let Some(change) = &self.change {
            face = face.change(RowChange {
                by: &change.by,
                spoken: &change.spoken,
                said: &change.said,
            });
        }
        if let Some(status) = self.status {
            face = face.status(status);
        }
        if self.disclosure {
            face = face.disclosure();
        }
        if self.separator {
            face = face.separator(self.next_selected);
        }
        if let Some(width) = trailing_width {
            face = face.trailing_width(width);
        }
        if let Some(frame) = self.frame_override() {
            face = face.frame(frame);
        }
        if let Some(swipe) = &self.swipe
            && self.swipe_offset > 0.0
        {
            face = face.swiped(
                SwipeAction {
                    icon: swipe.icon,
                    label: &swipe.label,
                    destructive: swipe.destructive,
                },
                self.swipe_offset,
            );
        }
        f(&face)
    }

    fn answers_pointer(&self) -> bool {
        self.activation.is_bound()
            || !self.actions.is_empty()
            || matches!(self.leading, Some(Leading::Checkbox { .. }))
    }

    /// Whether a press on the row itself does something: it opens what it names, or it ticks
    /// its box. A row that only shows something beside its own controls answers no press of
    /// its own, whatever those controls offer.
    fn presses_self(&self) -> bool {
        self.activation.is_bound()
            || self.list_action.is_some()
            || matches!(self.leading, Some(Leading::Checkbox { .. }))
    }

    /// Whether the row is a choice: it stands beside a chooser, which a press anywhere on the
    /// line opens. The chooser is the one control the row publishes, and pressing its words
    /// opens its list as pressing the chooser does.
    fn opens_its_chooser(&self) -> bool {
        !self.presses_self()
            && self.trailing.as_ref().is_some_and(|trailing| {
                trailing
                    .element
                    .as_any()
                    .is_some_and(|any| any.is::<crate::widget::Dropdown>())
            })
    }

    fn shown_actions(&self) -> Vec<usize> {
        self.actions
            .iter()
            .enumerate()
            .filter(|(_, a)| a.is_available())
            .map(|(i, _)| i)
            .collect()
    }

    /// Where the row's hover actions sit, in the order it shows them: what a host presses
    /// to reach them from a script or a test.
    pub(crate) fn action_rects(&self) -> Vec<Rect> {
        let (Some(metrics), Some(theme)) = (&self.metrics, &self.theme) else {
            return Vec::new();
        };
        let band = self.text_band();
        tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            self.with_face(|face| face.action_rects_with(band, metrics, text, theme))
        })
    }

    fn action_slots(&self) -> Vec<Rect> {
        let (Some(metrics), Some(theme)) = (&self.metrics, &self.theme) else {
            return Vec::new();
        };
        let band = self.text_band();
        tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            self.with_face(|face| face.action_slots_with(band, metrics, text, theme))
        })
    }

    /// Whether a press at `point` is one of the row's own controls': a hover action, its check,
    /// a trailing control or a change. Those keep the press; on any other part of it the list
    /// takes the press, to drag the row and, let go without a drag, to press it.
    pub(crate) fn claims_pointer(&self, point: Point) -> bool {
        if self.activation.state.disabled {
            return false;
        }
        self.action_rects().iter().any(|rect| rect.contains(point))
            || matches!(self.leading, Some(Leading::Checkbox { .. }))
                && self.leading_hit().is_some_and(|rect| rect.contains(point))
            || self
                .trailing
                .as_ref()
                .is_some_and(|trailing| trailing.element.get_rect().contains(point))
            || self.change_hit().is_some_and(|rect| rect.contains(point))
    }

    fn change_hit(&self) -> Option<Rect> {
        self.change.as_ref()?.show.as_ref()?;
        self.change_face()
    }

    /// Where the row draws the face of the unseen change it shows, once it is laid out.
    #[must_use]
    pub fn change_face(&self) -> Option<Rect> {
        self.change.as_ref()?;
        let theme = self.theme.as_ref()?;
        let band = self.text_band();
        tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            self.with_face(|face| face.change_rect(band, text, theme))
        })
    }

    fn leading_hit(&self) -> Option<Rect> {
        let theme = self.theme.as_ref()?;
        if !matches!(
            self.leading,
            Some(
                Leading::Checkbox { .. }
                    | Leading::Badge(_)
                    | Leading::Icon(_)
                    | Leading::Signal(_)
            )
        ) {
            return None;
        }
        let band = self.text_band();
        Some(tilo_ui_base::text_render::with_layout_renderer(
            theme,
            |text| self.with_face(|face| face.leading_rect(band, text, theme)),
        ))
    }

    /// The person's click on the row's check. One whose action they may not run keeps its mark,
    /// and the press is sent all the same, to be refused with why
    /// ([`tilo_ui_base::widget::ActionEmitter::press`]).
    fn click_checkbox(&mut self) -> bool {
        if let Some(action) = &mut self.check_action
            && !action.is_available()
            && matches!(self.leading, Some(Leading::Checkbox { .. }))
        {
            if let Err(error) = action.press(()) {
                tracing::warn!(%error, "a row's check refused the action's arguments");
            }
            return true;
        }
        self.toggle_checkbox()
    }

    fn toggle_checkbox(&mut self) -> bool {
        // A check whose action is not available keeps its mark.
        let refused = self
            .check_action
            .as_ref()
            .is_some_and(|action| !action.is_available());
        if let Some(Leading::Checkbox {
            checked, on_toggle, ..
        }) = &mut self.leading
        {
            if !refused {
                *checked = !*checked;
            }
            let now = *checked;
            self.dirty = true;
            if let Some(action) = &mut self.check_action {
                if let Err(error) = action.emit(()) {
                    tracing::warn!(%error, "a row's check refused the action's arguments");
                }
                return true;
            }
            on_toggle(now);
            return true;
        }
        false
    }

    fn run_action(&mut self, shown_index: usize) -> bool {
        let shown = self.shown_actions();
        let Some(&index) = shown.get(shown_index) else {
            return false;
        };
        let control = self.activation.id().to_owned();
        if let Some(action) = self.actions.get_mut(index) {
            action.run(&control);
            return true;
        }
        false
    }

    fn follow_swipe(&mut self, theme: &Theme) {
        if let Some(SwipeMotion::Return { at, from }) = self.swipe_motion {
            use tilo_ui_base::motion::{Direction, Snap, frame_now};
            let progress = Snap::SPEC.progress_after(
                Direction::Exit,
                self.feel.over(theme.motion()),
                tilo_ui_base::tokens::MotionSource::Gesture,
                frame_now().saturating_duration_since(at),
            );
            self.swipe_offset = from * (1.0 - progress);
            if progress >= 1.0 {
                self.swipe_motion = None;
            }
        }
    }

    fn handle_swipe(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        use winit::event::TouchPhase;
        let WindowEvent::Touch(touch) = event else {
            return;
        };
        let x = touch.location.x / ctx.scale_factor;
        let y = touch.location.y / ctx.scale_factor;
        match touch.phase {
            TouchPhase::Started if self.outer().contains(Point::new(x, y)) => {
                self.swipe_motion = Some(SwipeMotion::Drag {
                    id: touch.id,
                    start: x,
                    held: self.swipe_offset,
                });
            }
            TouchPhase::Moved => {
                if let Some(SwipeMotion::Drag { id, start, held }) = self.swipe_motion
                    && id == touch.id
                {
                    let offset = (held + start - x).clamp(0.0, self.outer().width());
                    if (offset - self.swipe_offset).abs() > f64::EPSILON {
                        self.swipe_offset = offset;
                        self.dirty = true;
                        *ctx.handled = true;
                    }
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if let Some(SwipeMotion::Drag { id, start, held }) = self.swipe_motion
                    && id == touch.id
                {
                    let committed = touch.phase == TouchPhase::Ended
                        && self.swipe_offset >= self.outer().width() * SWIPE_COMMIT
                        // Catching an interrupted return must not count as a new swipe.
                        && (held == 0.0 || start - x >= self.outer().width() * SWIPE_COMMIT);
                    if committed && let Some(swipe) = &mut self.swipe {
                        swipe.run();
                    }
                    if self.swipe_offset > 0.0 {
                        *ctx.handled = true;
                    }
                    self.swipe_motion = if !committed && self.swipe_offset > 0.0 {
                        Some(SwipeMotion::Return {
                            at: tilo_ui_base::motion::frame_now(),
                            from: self.swipe_offset,
                        })
                    } else {
                        self.swipe_offset = 0.0;
                        None
                    };
                    self.dirty = true;
                }
            }
            TouchPhase::Started => {}
        }
    }
}

impl crate::widget::ReservedShape for ListRow {
    fn reserved_shape(&self) -> tilo_ui_base::widget::SkeletonShape {
        tilo_ui_base::widget::SkeletonShape::Row(self.shape())
    }
}

impl crate::widget::RowSelectionSink for ListRow {
    fn take_selection(&mut self, selection: crate::widget::RowSelection) {
        self.set_selected(selection.selected);
        self.set_join(selection.join());
    }
}

impl crate::widget::RowActionRects for ListRow {
    fn row_action_rects(&self) -> Vec<Rect> {
        ListRow::action_rects(self)
    }
}

impl CardBody for ListRow {
    fn show_as_card(&mut self, selected: bool, activate: tilo_ui_base::component::Event) {
        self.set_card();
        self.set_selected(selected);
        self.set_activate(activate);
    }
}

/// Stand a part on a line of its own under the row's text, the row's width from the text's edge
/// `text_edge`: its basis is the whole row, which leaves it no room beside the text, and it gives
/// back the leading column it stands clear of.
fn stand_under(style: &mut Style, text_edge: f64, pad_y: f64) {
    style.flex_basis = percent(1.0_f32);
    style.flex_grow = 0.0;
    style.flex_shrink = 1.0;
    style.size.width = auto();
    style.min_size.width = length(0.0_f32);
    style.align_self = Some(taffy::AlignSelf::FlexStart);
    style.margin.left = length(tilo_ui_base::num::f32_of_f64(text_edge));
    style.margin.right = length(0.0_f32);
    style.margin.top = length(0.0_f32);
    style.margin.bottom = length(tilo_ui_base::num::f32_of_f64(pad_y));
}

/// Grow the band the row's text stands in to the height that text takes, and say whether it
/// changed: a row whose caption took another line is laid out again.
fn settle_trailing(
    row: &mut ListRow,
    taffy: &mut TaffyTree<()>,
    node: NodeId,
    text: &mut TextRenderer,
) -> bool {
    if !row.has_parts() {
        return false;
    }
    let filled = row.fill_under_text(taffy, node, text);
    let Some(theme) = &row.theme else {
        return filled;
    };
    let height = row.with_face(|face| face.height(text, theme));
    let height = tilo_ui_base::num::f32_of_f64(height);
    if (height - row.band.height).abs() < 0.5 {
        return filled;
    }
    row.band.height = height;
    let Some(band) = row.band.node else {
        return filled;
    };
    let Ok(style) = taffy.style(band) else {
        return filled;
    };
    let mut style = style.clone();
    style.size.height = length(height);
    taffy.set_style(band, style).is_ok() || filled
}

impl Widget for ListRow {
    tilo_ui_base::provides!(
        dyn crate::widget::CardBody,
        dyn tilo_ui_base::widget::controls::ActionControls,
        dyn tilo_ui_base::widget::ResourceOperations,
        dyn crate::widget::ReservedShape,
        dyn crate::widget::RowActionRects,
        dyn crate::widget::RowSelectionSink
    );

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        if self.environment != environment {
            self.environment = environment;
            self.dirty = true;
        }
        if let Some(trailing) = &mut self.trailing {
            trailing.element.set_interaction_environment(environment);
        }
        if let Some(below) = &mut self.below {
            below.element.set_interaction_environment(environment);
        }
    }

    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        self.follow_portraits();
        if let Some(binding) = &mut self.check_binding
            && let tilo_ui_base::widget::binding::Pulled::Value(checked) = binding.pull(state, path)
            && let Some(Leading::Checkbox { checked: shown, .. }) = &mut self.leading
            && *shown != checked
        {
            *shown = checked;
            self.dirty = true;
        }
        if let Some(Leading::Media { source, loaded, .. }) = &mut self.leading
            && loaded.is_none()
            && let Some(image) = source.picture()
        {
            *loaded = Some(image);
            self.dirty = true;
        }
        if let Some(trailing) = &mut self.trailing {
            trailing.element.sync(state, path);
        }
        if let Some(below) = &mut self.below {
            below.element.sync(state, path);
        }
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let trailing = self
            .trailing
            .as_mut()
            .is_some_and(|trailing| trailing.element.update(state, path));
        let below = self
            .below
            .as_mut()
            .is_some_and(|below| below.element.update(state, path));
        trailing || below
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.laid_out = true;
        if let Some((kept, _)) = self.hand_on.build(self.identity().as_deref()) {
            self.take_up(kept);
        }
        let metrics = self.metrics(theme);
        let column_gap = metrics.column_gap;
        let pad_y = metrics.pad_y;
        let min_text = self.minimum_text_band(&metrics);
        let after_trailing = self.with_face(|face| face.after_trailing(&metrics));
        self.metrics = Some(metrics);
        self.theme = Some(theme.clone());
        if let Some(badges) = &self.column_badges {
            let badges: Vec<&str> = badges.iter().map(String::as_str).collect();
            let width = tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
                badge_column_width(text, theme, &badges)
            });
            if self.leading_column != Some(width) {
                self.leading_column = Some(width);
                self.dirty = true;
            }
        }
        let row_style = Style {
            size: taffy::Size {
                width: percent(1.0_f32),
                height: taffy::Dimension::auto(),
            },
            min_size: taffy::Size {
                width: length(0.0_f32),
                height: taffy::Dimension::auto(),
            },
            flex_shrink: 0.0,
            ..Default::default()
        };
        self.keep_note_line(theme.text_tertiary);
        if !self.has_parts() {
            let node = taffy.leaf_node(row_style);
            node_map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
            return node;
        }
        if self.band.height <= 0.0 {
            self.band.height = tilo_ui_base::num::f32_of_f64(
                f64::from(theme.text(TextRole::Body).line_height_px()) + 2.0 * pad_y,
            )
            .max(theme.tokens.metrics.min_pointer_target + theme.tokens.spacing.s2);
        }
        // What stands under the text starts in the text's column: the leading column and its gap
        // stay clear, as they do for the lines under the title.
        let text_edge = self.holds_under().then(|| {
            let bleed = self.metrics.as_ref().map_or(0.0, |m| m.bleed);
            let band_rect = Rect::new(
                -bleed,
                0.0,
                f64::from(u16::MAX),
                f64::from(self.band.height),
            );
            let m = self.metrics(theme);
            tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
                self.with_face(|face| face.text_x(band_rect, &m, text, theme))
            })
            .max(0.0)
        });
        let band = taffy.leaf_node(Style {
            flex_grow: 1.0,
            flex_shrink: 1.0,
            flex_basis: length(0.0_f32),
            size: taffy::Size {
                width: auto(),
                height: length(self.band.height),
            },
            min_size: taffy::Size {
                width: length(tilo_ui_base::num::f32_of_f64(min_text)),
                height: auto(),
            },
            ..Default::default()
        });
        self.band.node = Some(band);
        let mut children = vec![band];
        if let Some(trailing) = &mut self.trailing {
            let child = trailing.element.build_layout(taffy, theme, node_map);
            if let Ok(style) = taffy.style(child) {
                let mut style = style.clone();
                if style.size.width == percent(1.0_f32) {
                    style.size.width = auto();
                }
                // Never wider than the row: under the text it takes the row's
                // width at most, and a row of controls wraps inside it.
                style.max_size.width = percent(1.0_f32);
                style.flex_shrink = 0.0;
                style.align_self = Some(taffy::AlignSelf::Center);
                let (before, after) = (
                    tilo_ui_base::num::f32_of_f64(column_gap),
                    tilo_ui_base::num::f32_of_f64(after_trailing),
                );
                style.margin.left = length(before);
                style.margin.right = length(after);
                style.margin.top = length(tilo_ui_base::num::f32_of_f64(pad_y));
                style.margin.bottom = length(tilo_ui_base::num::f32_of_f64(pad_y));
                trailing.own_min = style.min_size.width;
                trailing.margins = before + after;
                trailing.fill = None;
                let _ = taffy.set_style(child, style);
            }
            trailing.node = Some(child);
            children.push(child);
        }
        let text_edge = text_edge.unwrap_or(0.0);
        if let Some(line) = &mut self.note_line {
            let child = line.text.build_layout(taffy, theme, node_map);
            if let Ok(style) = taffy.style(child) {
                let mut style = style.clone();
                stand_under(&mut style, text_edge, pad_y);
                // It takes no room while the note fits beside the text, where the face shows it.
                style.display = if line.under {
                    taffy::Display::Block
                } else {
                    taffy::Display::None
                };
                let _ = taffy.set_style(child, style);
            }
            line.node = Some(child);
            children.push(child);
        }
        if let Some(below) = &mut self.below {
            let child = below.element.build_layout(taffy, theme, node_map);
            if let Ok(style) = taffy.style(child) {
                let mut style = style.clone();
                stand_under(&mut style, text_edge, pad_y);
                let _ = taffy.set_style(child, style);
            }
            below.node = Some(child);
            children.push(child);
        }
        let style = Style {
            display: taffy::Display::Flex,
            flex_direction: taffy::FlexDirection::Row,
            flex_wrap: taffy::FlexWrap::Wrap,
            align_items: Some(taffy::AlignItems::Center),
            // The text's line keeps its height however tall the row stands: a row given more room
            // than its lines take leaves it under them rather than spreading the lines apart.
            align_content: Some(taffy::AlignContent::FlexStart),
            ..row_style
        };
        taffy.widget_node(style, &children, node_map, self)
    }

    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) -> bool {
        // A row with nothing beside its text measured these lines already: no restyle follows.
        let area = taffy.layout(self.band.node.unwrap_or(node)).ok().copied();
        if self.band.node.is_some()
            && let Some(area) = area
        {
            self.fit_row_title(f64::from(area.size.width), text);
        }
        if let Some(area) = area
            && let Some(lines) = self.secondary_lines_at(
                f64::from(area.size.width),
                f64::from(area.size.height),
                text,
            )
            && self.secondary_shown != Some(lines)
        {
            self.secondary_shown = Some(lines);
            self.dirty = true;
        }
        let placed = area.is_some_and(|area| {
            self.band.node.is_some() && self.place_note(taffy, f64::from(area.size.width), text)
        });
        settle_trailing(self, taffy, node, text) || placed
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text_renderer: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let Some(theme) = self.theme.clone() else {
            return taffy::Size::ZERO;
        };
        let width = known.width.unwrap_or(match available.width {
            taffy::AvailableSpace::Definite(w) => w,
            _ => 0.0,
        });
        if self.card {
            (self.measured_title_lines, self.inline_card_value) = self
                .with_face(|face| face.measure_card_title(f64::from(width), text_renderer, &theme));
        } else {
            self.fit_row_title(f64::from(width), text_renderer);
        }
        // A caption wraps at the width asked about, so the height answered is the one drawn.
        let lines = if self.has_parts() {
            self.secondary_shown
        } else {
            self.secondary_lines_at(f64::from(width), 0.0, text_renderer)
        };
        let height = self.with_face_over(self.trailing_reserve(), lines, |face| {
            face.height(text_renderer, &theme)
        });
        taffy::Size {
            width,
            height: tilo_ui_base::num::f32_of_f64(height),
        }
    }

    fn layout_info(&self) -> Option<tilo_ui_base::widget::LayoutInfo> {
        Some(tilo_ui_base::widget::LayoutInfo::Row(self.grid()?))
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        if rect != self.rect {
            self.dirty = true;
        }
        self.rect = rect;
        if let Some((kept, _)) = self.hand_on.place(rect) {
            self.take_up(kept);
        }
        if let Some(line) = &mut self.note_line
            && let Some(child) = line.node
        {
            // A note shown beside the text stands nowhere of its own.
            if line.under {
                line.text.apply_layout(taffy, child, rect.origin());
            } else {
                line.text.apply_layout_external(Rect::ZERO);
            }
        }
        if let Some(below) = &mut self.below
            && let Some(child) = below.node
        {
            below.element.apply_layout(taffy, child, rect.origin());
        }
        let band_height = self.band.height;
        let Some(trailing) = &mut self.trailing else {
            return;
        };
        let (Some(band), Some(child)) = (self.band.node, trailing.node) else {
            return;
        };
        let band_y = taffy.layout(band).map_or(0.0, |l| l.location.y);
        let child_layout = taffy.layout(child).copied().unwrap_or_default();
        let wrapped = child_layout.location.y >= band_y + band_height - 0.5;
        if wrapped != trailing.wrapped {
            trailing.wrapped = wrapped;
            self.dirty = true;
        }
        let mut child_origin = rect.origin();
        if wrapped {
            let theme = self.theme.clone();
            let shift = theme.map_or(0.0, |theme| {
                let band_rect = self.text_band();
                let m = self.metrics(&theme);
                tilo_ui_base::text_render::with_layout_renderer(&theme, |text| {
                    self.with_face(|face| face.text_x(band_rect, &m, text, &theme))
                }) - self.rect.x0
                    - f64::from(child_layout.location.x)
            });
            let spare = rect.width()
                - f64::from(child_layout.location.x)
                - f64::from(child_layout.size.width);
            let scale = f64::from(tilo_ui_base::widget::device_scale());
            child_origin.x = ((child_origin.x + shift.min(spare)) * scale).round() / scale;
        } else if trailing.on_disclosure_column
            && let Some(metrics) = &self.metrics
        {
            // The chevron's column ends on the layout box's edge; the
            // button's centre moves onto it, never past the bleed.
            let width = f64::from(child_layout.size.width);
            child_origin.x += ((width - metrics.icon) / 2.0).clamp(0.0, metrics.bleed);
        }
        if let Some(trailing) = &mut self.trailing {
            trailing.element.apply_layout(taffy, child, child_origin);
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        self.follow_swipe(theme);
        if env.should_cull(self.outer()) {
            self.card_lift = None;
            self.painted_selection = None;
            return;
        }
        self.follow_portraits();
        let band = self.text_band();
        let checked = match (&self.leading, self.checked) {
            (Some(Leading::Checkbox { checked, .. }), _) => Some(*checked),
            (_, Some(RowCheck::Multiple(chosen))) => Some(chosen),
            (_, Some(RowCheck::Mixed)) => Some(true),
            _ => None,
        };
        if let Some(checked) = checked {
            let now = tilo_ui_base::motion::frame_now();
            self.check.follow_input(
                checked,
                if self.checked == Some(RowCheck::Mixed) {
                    tilo_ui_controls::widget::checkbox::CheckGlyph::Mixed
                } else {
                    tilo_ui_controls::widget::checkbox::CheckGlyph::Check
                },
                self.feel.over(theme.motion()),
                now,
            );
            self.check_pose = Some(self.check.pose(now));
        }
        // Keep resting rows allocation-free. Keyboard and remote selection
        // changes can arrive without the pointer ever visiting this card.
        let mut lift = self.card_lift.take();
        if self.card
            && lift.is_none()
            && let Some(previous) = self.painted_selection
            && previous != self.selected
        {
            lift = Some(Box::new(super::card::CardLift::at_selection(previous)));
        }
        self.painted_selection = self.card.then_some(self.selected);
        // The face reveals the swipe action and shifts its own text. Clip
        // the moving row at its original edge, including any child views.
        let offset = self.swipe_offset.min(band.width());
        if offset > 0.0 {
            scene.push_layer(
                vello::peniko::Fill::NonZero,
                vello::peniko::BlendMode::default(),
                1.0,
                transform,
                &self.selection_frame(),
            );
        }
        self.title_elided = self.with_face(|face| {
            let state = face.interaction;
            let fill = if face.card && (state.hovered || state.pressed || lift.is_some()) {
                let motion = lift.get_or_insert_with(Default::default);
                let fill = motion.fill(
                    theme,
                    state,
                    true,
                    face.selected,
                    self.feel.over(theme.motion()),
                );
                if !motion.pending && !state.pressed && !state.hovered {
                    lift = None;
                }
                Some(fill)
            } else {
                None
            };
            face.paint_with_fill(
                &mut PaintCtx::new(scene, transform, text_renderer, theme),
                band,
                fill,
            )
        });
        self.card_lift = lift;
        let transform = if offset > 0.0 {
            transform * vello::kurbo::Affine::translate((-offset, 0.0))
        } else {
            transform
        };
        tilo_ui_base::widget::draw_over(
            self,
            &mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ),
        );
        if let Some(trailing) = &mut self.trailing {
            trailing
                .element
                .draw_child(scene, transform, text_renderer, theme, &env);
        }
        if let Some(line) = &mut self.note_line
            && line.under
        {
            line.text
                .draw_child(scene, transform, text_renderer, theme, &env);
        }
        if let Some(below) = &mut self.below {
            below
                .element
                .draw_child(scene, transform, text_renderer, theme, &env);
        }
        if offset > 0.0 {
            scene.pop_layer();
        }
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if let Some(trailing) = &mut self.trailing
            && let Some(node) = trailing.node
        {
            trailing
                .element
                .handle_event(event, &mut ctx.reborrow(ctx.path, node));
            if *ctx.handled {
                self.dirty = true;
                return;
            }
        }
        if let Some(below) = &mut self.below
            && let Some(node) = below.node
        {
            below
                .element
                .handle_event(event, &mut ctx.reborrow(ctx.path, node));
            if *ctx.handled {
                self.dirty = true;
                return;
            }
        }
        if self.swipe.is_some() {
            self.handle_swipe(event, ctx);
        }
        if self.handle_key(event, ctx) {
            return;
        }
        let mut exclude = self.action_rects();
        let leading = self.leading_hit();
        if matches!(self.leading, Some(Leading::Checkbox { .. }))
            && let Some(r) = leading
        {
            exclude.push(r);
        }
        if let Some(trailing) = &self.trailing {
            exclude.push(trailing.element.get_rect());
        }
        let change = self.change_hit();
        if let Some(r) = change {
            exclude.push(r);
        }
        let outer = self.outer();
        if let WindowEvent::CursorMoved { .. } = event {
            let changed = self.activation.handle_pointer(event, ctx, outer, &exclude);
            let cursor = self.activation.cursor();
            let hovered = self.action_rects().iter().position(|r| r.contains(cursor));
            if changed || hovered != self.hovered_action {
                self.hovered_action = hovered;
                self.dirty = true;
            }
            if !self.activation.state.hovered && !self.activation.state.focused {
                self.armed_action = None;
            }
            return;
        }
        if let WindowEvent::MouseInput {
            state,
            button: MouseButton::Left,
            ..
        } = event
        {
            use tilo_ui_controls::{pointer_replay::PressAt, pointer_replay::Release};
            let cursor = self.activation.cursor();
            let rects = self.action_rects();
            let over = rects
                .iter()
                .position(|r| r.contains(cursor))
                .map(|index| (RowPart::Action(index), rects[index]))
                .or_else(|| {
                    (matches!(self.leading, Some(Leading::Checkbox { .. }))
                        && !self.activation.state.disabled)
                        .then_some(leading)
                        .flatten()
                        .filter(|r| r.contains(cursor))
                        .map(|r| (RowPart::Check, r))
                })
                .or_else(|| {
                    change
                        .filter(|r| r.contains(cursor))
                        .map(|r| (RowPart::Change, r))
                });
            let key = over.map(|(part, _)| part.key(self.activation.id()));
            let at = over
                .zip(key.as_deref())
                .map(|((target, rect), key)| PressAt { target, key, rect });
            // A press anywhere on a choice's line is the press of its chooser, as pressing
            // its words should open the list. The chooser saw the event first and left it,
            // because the press was not where it stands; it is given that press here.
            if at.is_none()
                && self.opens_its_chooser()
                && let Some(trailing) = &mut self.trailing
                && let Some(node) = trailing.node
            {
                let centre = trailing.element.get_rect().center();
                let moved = tilo_ui_base::synthetic_input::cursor_moved(
                    centre.x * ctx.scale_factor,
                    centre.y * ctx.scale_factor,
                );
                trailing
                    .element
                    .handle_event(&moved, &mut ctx.reborrow(ctx.path, node));
                trailing
                    .element
                    .handle_event(event, &mut ctx.reborrow(ctx.path, node));
                if *ctx.handled {
                    self.dirty = true;
                    return;
                }
            }
            match state {
                ElementState::Pressed => {
                    if let Some(at) = at {
                        self.pressed_part.press(at);
                        *ctx.handled = true;
                        return;
                    }
                }
                ElementState::Released => match self.pressed_part.release(at) {
                    Release::NotHeld => {}
                    Release::Cancelled => {
                        *ctx.handled = true;
                        return;
                    }
                    Release::Click(part) => {
                        *ctx.handled = true;
                        match part {
                            RowPart::Action(index) => {
                                self.run_action(index);
                            }
                            RowPart::Check => {
                                self.click_checkbox();
                            }
                            RowPart::Change => {
                                if let Some(show) =
                                    self.change.as_mut().and_then(|change| change.show.as_mut())
                                {
                                    show();
                                }
                            }
                        }
                        return;
                    }
                },
            }
        }
        if self.activation.handle_pointer(event, ctx, outer, &exclude) {
            self.dirty = true;
        }
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        let pressable = self.activation.is_bound()
            || self.opens_its_chooser()
            || matches!(self.leading, Some(Leading::Checkbox { .. }))
                && self.leading_hit().is_some_and(|r| r.contains(point))
            || self.action_rects().iter().any(|r| r.contains(point));
        (pressable && self.outer().contains(point)).then_some(winit::window::CursorIcon::Pointer)
    }

    fn tooltip_target_at(&self, point: Point) -> Option<(Rect, String)> {
        if self.tooltips_suppressed {
            return None;
        }
        if let Some(tooltip) = &self.leading_tooltip
            && let Some(r) = self.leading_hit()
            && r.contains(point)
        {
            return Some((r, tooltip.clone()));
        }
        let shown = self.shown_actions();
        let action = self
            .action_rects()
            .into_iter()
            .zip(shown)
            .find(|(r, _)| r.contains(point))
            .and_then(|(r, index)| self.actions.get(index).map(|a| (r, a.label.clone())));
        action
            .or_else(|| {
                let band = self.text_band();
                (self.title_elided && band.contains(point)).then(|| (band, self.title.clone()))
            })
            .or_else(|| {
                let outer = self.outer();
                outer
                    .contains(point)
                    .then(|| self.tooltip.clone().map(|tooltip| (outer, tooltip)))
                    .flatten()
            })
    }

    fn is_focusable(&self) -> bool {
        self.answers_pointer() && !self.activation.state.disabled
    }

    fn set_focus(&mut self, focused: bool) {
        if self.activation.state.focused != focused {
            self.activation.state.focused = focused;
            if !focused {
                self.armed_action = None;
            }
            self.dirty = true;
        }
    }

    fn is_focused(&self) -> bool {
        self.activation.state.focused
    }

    fn is_enabled(&self) -> bool {
        !self.activation.state.disabled
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        match key_path {
            [] => {
                use tilo_ui_base::a11y::Action;
                match action {
                    Action::Activate => {
                        if let Some(armed) = self.armed_action {
                            return self.run_action(armed);
                        }
                        if self.activation.activate() {
                            return true;
                        }
                        if self.toggle_checkbox() {
                            return true;
                        }
                        // A choice's line is its chooser's: pressing the words beside a chooser
                        // opens its list, as pressing the chooser does.
                        self.opens_its_chooser()
                            && self.trailing.as_mut().is_some_and(|trailing| {
                                trailing
                                    .element
                                    .perform_action(action, key_path, state, path)
                            })
                    }
                    Action::ToggleCheck
                        if matches!(
                            self.checked,
                            Some(RowCheck::Multiple(_) | RowCheck::Mixed)
                        ) =>
                    {
                        self.activation.activate()
                    }
                    Action::ToggleCheck => self.toggle_checkbox(),
                    _ => false,
                }
            }
            [index] if matches!(action, tilo_ui_base::a11y::Action::Activate) => {
                usize::try_from(*index).is_ok_and(|index| self.run_action(index))
            }
            _ => false,
        }
    }

    fn needs_redraw(&self) -> bool {
        // The box as drawn against the box now, as a checkbox compares them: the frame
        // where the check comes to rest is past its motion, and still paints the last pose.
        let now = tilo_ui_base::motion::frame_now();
        self.dirty
            || matches!(self.swipe_motion, Some(SwipeMotion::Return { .. }))
            || self.card_lift.as_ref().is_some_and(|lift| lift.pending)
            || self.check.is_moving(now)
            || self
                .check_pose
                .is_some_and(|shown| shown != self.check.pose(now))
            || self
                .trailing
                .as_ref()
                .is_some_and(|t| t.element.needs_redraw() || t.element.needs_animation_frame())
            || self
                .below
                .as_ref()
                .is_some_and(|b| b.element.needs_redraw() || b.element.needs_animation_frame())
            || self
                .note_line
                .as_ref()
                .is_some_and(|line| line.under && line.text.needs_redraw())
    }

    /// Animate the surface and the leading checkbox independently.
    fn needs_animation_frame(&self) -> bool {
        matches!(self.swipe_motion, Some(SwipeMotion::Return { .. }))
            || self.card_lift.as_ref().is_some_and(|lift| lift.pending)
            || self.check.is_moving(tilo_ui_base::motion::frame_now())
            || tilo_ui_base::widget::defaults::needs_animation_frame(&|visit| {
                self.for_each_child(visit)
            })
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        if let Some(trailing) = &mut self.trailing {
            trailing.element.mark_drawn();
        }
        if let Some(below) = &mut self.below {
            below.element.mark_drawn();
        }
        if let Some(line) = &mut self.note_line {
            line.text.mark_drawn();
        }
    }

    fn is_layout_dirty(&self) -> bool {
        // Never laid out yet; a row inside a collapsed section keeps an
        // empty box without asking to be measured again on every frame.
        !self.laid_out
            || self
                .trailing
                .as_ref()
                .is_some_and(|t| t.element.is_layout_dirty())
            || self
                .below
                .as_ref()
                .is_some_and(|b| b.element.is_layout_dirty())
            || self
                .note_line
                .as_ref()
                .is_some_and(|line| line.text.is_layout_dirty())
    }

    fn accessibility_child_name(&self, child_index: usize) -> Option<String> {
        if child_index != 1 || self.trailing.is_none() {
            return None;
        }
        (!self.title.is_empty()).then(|| self.title.clone())
    }

    // The control (child 1, after the band's stand-in) is described by the
    // row's own explanation, then its subtitle and secondary line, which a
    // reader would otherwise only meet on the row.
    fn accessibility_child_description(&self, child_index: usize) -> Option<String> {
        if child_index != 1 || self.trailing.is_none() {
            return None;
        }
        let mut words: Vec<&str> = Vec::new();
        let lines = [
            self.description.as_deref(),
            self.subtitle.as_deref(),
            self.secondary.as_deref(),
        ];
        for line in lines.into_iter().flatten() {
            if line.is_empty() || words.contains(&line) {
                continue;
            }
            words.push(line);
        }
        (!words.is_empty()).then(|| words.join(", "))
    }

    // The band's stand-in, then the control at the trailing edge, then the note's own line, then
    // what stands under the text: the order of the row's layout nodes.
    fn children(&self) -> Vec<&dyn Widget> {
        if !self.has_parts() {
            return Vec::new();
        }
        let mut children: Vec<&dyn Widget> = vec![&self.band.slot];
        children.extend(self.trailing.iter().map(|t| t.element.as_ref()));
        children.extend(self.note_line.iter().map(|line| &line.text as &dyn Widget));
        children.extend(self.below.iter().map(|b| b.element.as_ref()));
        children
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        if !self.has_parts() {
            return Vec::new();
        }
        let mut children: Vec<&mut (dyn Widget + '_)> = vec![&mut self.band.slot];
        if let Some(t) = &mut self.trailing {
            children.push(t.element.as_mut());
        }
        if let Some(line) = &mut self.note_line {
            children.push(&mut line.text);
        }
        if let Some(b) = &mut self.below {
            children.push(b.element.as_mut());
        }
        children
    }

    fn wants_pointer_capture(&self) -> bool {
        matches!(self.swipe_motion, Some(SwipeMotion::Drag { .. }))
            || self
                .trailing
                .as_ref()
                .is_some_and(|t| t.element.wants_pointer_capture())
            || self
                .below
                .as_ref()
                .is_some_and(|b| b.element.wants_pointer_capture())
    }

    fn name(&self) -> &'static str {
        "ListRow"
    }

    fn test_id(&self) -> Option<&str> {
        Some(self.activation.id())
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn accessibility(&self) -> Option<AccessNode> {
        let id = self.activation.id().to_owned();
        let target = self.list_action.clone().unwrap_or_else(|| id.clone());
        let outer = self.outer();
        let mut node = self
            .with_face(|face| face.accessibility(outer, target.clone()))
            .with_semantic_key(self.activation.id());
        // A row a press on it does nothing to — a settings line showing its value beside a
        // control — is no control of its own: it is the line the setting is read on, named for
        // the control beside it. Publishing it as a list item would offer a second control of
        // the same name, which an agent or a screen reader cannot tell from the one that
        // answers the press, and would take the press a caller made on that one.
        if !self.presses_self() {
            node.role = Role::Group;
            node.action_target = None;
            node.action = None;
            node.state.focusable = false;
            node.state.focused = false;
        } else if self.tile
            && !self.file_name
            && self.checked.is_none()
            && self.item.is_none()
            && matches!(self.leading, Some(Leading::Icon(_)))
            && self.trailing.is_none()
            && self.below.is_none()
            && self.actions.is_empty()
        {
            // A standalone app shortcut is a command, including in a grid.
            node.role = Role::Button;
        }
        if let Some(tooltip) = &self.leading_tooltip {
            node.description = Some(tooltip.clone());
        }
        // The secondary line is said under the name it does not change: a message is its
        // sender, and its subject follows. A row that says where it stands in its name has
        // said its secondary line already; only the line's own words are said again.
        if node.description.is_none()
            && self.within.is_none()
            && !self.title.trim().is_empty()
            && let Some(secondary) = self.secondary.as_deref().filter(|s| !s.is_empty())
        {
            node.description = Some(secondary.to_owned());
        }
        if let Some(description) = &self.description {
            node.description = Some(description.clone());
        }
        if let Some(key) = &self.carries_out {
            node = node.with_carries_out(key.clone());
        }
        let rects = self.action_slots();
        for ((child, index), rect) in node
            .children
            .iter_mut()
            .zip(self.shown_actions())
            .zip(rects)
        {
            child.action_target = Some(format!("{id}/action/{index}"));
            child.bounds = Some(rect.into());
        }
        if let Some(Leading::Checkbox { checked, .. }) = &self.leading
            && let Some(rect) = self.leading_hit()
        {
            let mut args = fluent::FluentArgs::new();
            args.set("title", node.name.clone().unwrap_or_default());
            let mut box_node = AccessNode::new(Role::Checkbox)
                .with_name(tilo_ui_base::i18n::widget_text_with(
                    "list-row-check",
                    Some(&args),
                ))
                .with_action_target(format!("{id}/check"))
                .with_bounds(rect.into())
                .with_state(
                    AccessState::new()
                        .checked(*checked)
                        .disabled(self.activation.state.disabled),
                );
            box_node.drawn = Some(tilo_ui_base::a11y::Drawn::default());
            // What the box does, as the window publishes it: the app's action for a check, on the
            // item this row shows — so a person pressing the box, a screen reader toggling it and an
            // agent naming it are the one operation, on that one item.
            if let Some(identity) = self
                .check_action
                .as_ref()
                .map(|action| action.binding().identity().encode())
                .or_else(|| self.check_identity.clone())
            {
                box_node.action = Some(identity);
            }
            box_node.press.clone_from(&self.check_press);
            node.children.push(box_node);
        }
        Some(node)
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let id = self.activation.id().to_owned();
        // The list's own press for the row, handed to the row first by a list that opens nothing
        // itself: a row whose view says what activating it opens runs that, as a pointer's press
        // on it does, rather than leaving the list only to select it.
        let the_lists_press_for_it =
            self.activation.is_bound() && self.list_action.as_deref() == Some(target);
        if target == id || the_lists_press_for_it {
            return self.perform_action(action, &[], state, path);
        }
        if target.strip_prefix(id.as_str()) == Some("/check") {
            return matches!(
                action,
                tilo_ui_base::a11y::Action::Activate | tilo_ui_base::a11y::Action::ToggleCheck
            ) && self.toggle_checkbox();
        }
        let Some(index) = target
            .strip_prefix(id.as_str())
            .and_then(|rest| rest.strip_prefix("/action/"))
            .and_then(|index| index.parse::<usize>().ok())
        else {
            return false;
        };
        if !matches!(action, tilo_ui_base::a11y::Action::Activate) {
            return false;
        }
        let control = id;
        match self.actions.get_mut(index) {
            Some(row_action) if row_action.is_available() => {
                row_action.run(&control);
                true
            }
            _ => false,
        }
    }
}

impl tilo_ui_base::widget::ResourceOperations for ListRow {
    fn resource_operation_handlers(&self) -> std::collections::HashSet<String> {
        let mut handlers = std::collections::HashSet::new();
        if let Some(trailing) = &self.trailing {
            handlers.extend(tilo_ui_base::widget::resource_operation_handlers(
                &*trailing.element,
            ));
        }
        if let Some(below) = &self.below {
            handlers.extend(tilo_ui_base::widget::resource_operation_handlers(
                &*below.element,
            ));
        }
        handlers
    }

    fn start_operation(
        &mut self,
        op: &tilo_ui_base::widget::ResourceOperation<'_>,
        doc: &mut tilo_ui_base::widget::Edits<'_>,
        path: &automerge::ObjId,
    ) -> Result<Option<tilo_ui_base::widget::ResourceOperationStart>, String> {
        tilo_ui_base::widget::start_in_children(self, op, doc, path)
    }
}

#[path = "list_row_keys.rs"]
mod keys;

#[path = "list_row_shape.rs"]
mod shape;
pub use shape::RowShapeFace;

mod kept;
use kept::KeptRow;

mod geometry;
pub use geometry::mark_text_inset;

mod metrics;
use metrics::RowMetrics;

mod leading;

mod part;
use part::RowPart;

mod edge;
pub use edge::{RowAction, RowChange, SwipeAction};

mod trailing;
use trailing::Trailing;

mod below;
use below::{Band, Below, NoteLine};

mod colour;

mod paint;

mod held;
pub(crate) use paint::paint_code_badge;

mod spans;
use spans::found_spans;

#[cfg(test)]
#[path = "list_row_tests.rs"]
mod tests;

mod component;
#[path = "list_row_controls.rs"]
mod controls;
pub use component::{ListRowProps, SwipeActionProps};

mod control_row;
pub use control_row::ControlRow;

mod control_row_component;
pub use control_row_component::ControlRowProps;

impl tilo_ui_base::presence::capability::PublishesPresence for ListRow {
    fn written_place<'a>(
        &'a self,
        theme: &'a Theme,
    ) -> Option<tilo_ui_base::presence::capability::WrittenPlace<'a>> {
        let field = self.edits.as_ref()?;
        let item = self.item.as_ref()?;
        let band = self.text_band();
        Some(tilo_ui_base::presence::capability::WrittenPlace {
            region: Some(field.as_str()),
            block: item.as_str(),
            text: std::borrow::Cow::Borrowed(self.title.as_str()),
            edited: None,
            selected: None,
            field: None,
            place: Box::new(move |text, _, start, end| {
                let mut span = None;
                self.with_face(|face| {
                    let (bands, caret) = face.title_span(band, (start, end), text, theme);
                    span = Some((bands, Some(caret)));
                });
                span.unwrap_or_default()
            }),
        })
    }
}

/// What a row's parts say to a test outside this crate.
#[cfg(any(test, feature = "test-support"))]
impl ListRow {
    /// The band the row's title is drawn in.
    pub fn text_band_for_tests(&self) -> Rect {
        self.text_band()
    }

    /// The level the check's fill stands at, once drawn.
    pub fn check_level_for_tests(&self) -> Option<f32> {
        self.check_pose.map(|pose| pose.level)
    }

    /// Toggles the row's leading checkbox as a press on it would.
    pub fn toggle_leading_check_for_tests(&mut self) {
        let Some(Leading::Checkbox { checked, .. }) = self.leading.as_mut() else {
            return;
        };
        *checked = !*checked;
        self.dirty = true;
    }

    /// Binds the row's check to a run, as a view's props would.
    pub fn set_check_action_for_tests(
        &mut self,
        action: Option<tilo_ui_base::widget::ActionEmitter<()>>,
    ) {
        self.check_action = action;
    }
}
