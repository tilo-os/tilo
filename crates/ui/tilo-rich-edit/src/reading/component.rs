//! A document read a page at a time, as a described component: its text set in a reading face
//! and measured into pages, shown a page (or a spread, or scrolled) at a time, with the passages
//! a reader marked drawn under their words.

use tilo_ui_base::widget::capability::ReadingNavigation;
use vello::kurbo::{Affine, Rect};
use vello::peniko::Color;
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};

use tilo_ui_base::motion::{Direction, Drill, MotionValue, Pose, Snap};
use tilo_ui_base::tokens::MotionSource;
use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::Value,
};
use tilo_ui_base::{text_render::FontChoice, text_render::TextRenderer};
use tilo_ui_base::{widget::TaffyTreeExt as _, widget::Widget};
use ui::ColorCompat as _;

mod pointer;
mod sample;
mod scroll;
mod swipe;
mod visible;
use pointer::Press;
use swipe::Gesture;

use super::from_rich;
use super::layout::{ChapterLayout, ChapterLayoutRequest, LaidBlock, LayoutKind, layout_chapter};
use super::model::{Block, CompositionStyle, ReadingStyle};
use super::page::{PagePaint, draw_blocks_with_body};

/// How a reading page shows its text: a page at a time, scrolled as one column, or two pages
/// side by side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ReadingMode {
    #[default]
    Paged,
    Continuous,
    TwoUp,
}

impl ReadingMode {
    /// The mode a case name reads as (`"paged"`, `"continuous"`, `"inline"`, `"two_up"`).
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name {
            "continuous" | "inline" => Self::Continuous,
            "two_up" => Self::TwoUp,
            _ => Self::Paged,
        }
    }
}

/// A document read a page at a time: its text set in a reading face, broken into pages the box
/// it is given fits, one page (or a spread, or a column) shown, and the page turned by the
/// reader. The app keeps where the reader is: it says which page shows here, and hears `turned`
/// when the reader moves and `selected` when they mark a passage.
#[derive(Component, Default)]
#[component(name = "Reading", role = "Document")]
pub struct ReadingProps {
    /// The text read: its paragraphs, headings, quotes, lists and section breaks.
    #[component(positional)]
    pub value: Option<tilo_ui_graph::rich::RichText>,
    /// A short sample in the reader's type and colours. Never records progress.
    /// With a boundary handler, horizontal swipes request the adjacent section.
    pub sample: Option<String>,
    /// An optional chapter heading on the same sheet as the sample.
    pub sample_heading: Option<String>,
    /// Previous sample as [heading, excerpt], revealed under a rightward drag.
    pub sample_before: Vec<String>,
    /// Next sample as [heading, excerpt], revealed under a leftward drag.
    pub sample_after: Vec<String>,
    /// Previous section to reveal during a backward swipe from the first spread.
    /// Its final spread is laid out only when the reader drags it into view.
    pub section_before: Option<tilo_ui_graph::rich::RichText>,
    /// Next section to reveal during a forward swipe from the last spread.
    pub section_after: Option<tilo_ui_graph::rich::RichText>,
    /// Passage highlights belonging to section_before, in its own coordinates.
    pub highlights_before: Vec<String>,
    /// Passage highlights belonging to section_after, in its own coordinates.
    pub highlights_after: Vec<String>,
    /// The text's size as a multiple of the reading base (1.0 unless said), between 0.8 and 2.
    pub scale: Option<f64>,
    /// The line spacing as a multiple of the face's own (1.2 unless said).
    pub spacing: Option<f64>,
    /// Whether paragraphs are justified like a book's or set ragged; ragged unless said.
    pub justified: bool,
    /// The face the body is set in: `serif`, `sans`, `mono`, or a reading face the toolkit ships
    /// (`libertinus`, `literata`, `garamond`, `source_serif`). Serif unless said.
    pub face: Option<String>,
    /// The book's language, for hyphenation in its words.
    pub language: Option<String>,
    /// How the text is shown: `paged` a page at a time, `continuous` one column scrolled, or
    /// `two_up` two pages side by side. Use `inline` for text inside a scrolling
    /// page that also holds the title, byline and other controls.
    pub mode: Option<String>,
    /// Ordinal of the current section. Moving between sections turns the sheet too.
    pub section: Option<i64>,
    /// Number of sections, when known. A pull past either end springs back
    /// without asking the app to navigate beyond the document.
    pub section_count: Option<i64>,
    /// Extend the paper to the edges of its container, keeping the text inset.
    pub flush: bool,
    /// Space around a column of type: `narrow`, `medium` (the default), or `wide`.
    pub margin: Option<String>,
    /// Mark this page with a ribbon at the outer edge of the paper.
    pub bookmarked: bool,
    /// Let the window fade its controls while the person reads.
    pub immersive: bool,
    /// Slide between pages and chapters unless disabled here or by reduced motion.
    pub animate_turns: Option<bool>,
    /// The page shown, counted from 0 (a spread, in two pages side by side); a page past the end
    /// shows the last. Use -1 to enter a section on its last page and receive its index.
    pub page: Option<i64>,
    /// How far down the column stands in the continuous mode, `0` its top to `1` its foot.
    pub place: Option<f64>,
    /// Inspect a destination without navigating. A zero-based page (spread in two-up)
    /// or a percentage from 0 to 100 in continuous mode. Omit to end the preview.
    pub preview_at: Option<i64>,
    /// Inspect another section in the same viewport. Supply its ordinal and
    /// preview_value together. Neither changes the visible text or the bookmark.
    pub preview_section: Option<i64>,
    /// Text of the other section to measure while preview_at is set.
    pub preview_value: Option<tilo_ui_graph::rich::RichText>,
    /// The measured passage as in `showing`, then the requested destination and
    /// section (0 when omitted). For another section a seventh entry gives
    /// its page count, or the largest scroll percentage (0 or 100) in continuous
    /// mode. Sent again if reflow changes the destination.
    #[component(event(value = Vec<i64>))]
    pub previewed: Event,
    /// The block to show, counted from 0: the page it stands on is the page shown. Asking for
    /// the same block again after another moved the page shows it again, so a link to a passage
    /// lands on it every time.
    pub reveal: Option<i64>,
    /// Character within the requested block. A link without an offset goes to its beginning.
    pub reveal_character: Option<i64>,
    /// A saved block and character from `showing`, used on first presentation.
    /// The page number alone cannot locate a passage laid out at a different width.
    pub resume: Vec<i64>,
    /// The paper behind the words, as a colour (`#rrggbb`); the theme's content colour unless
    /// said.
    pub paper: Option<String>,
    /// The words' colour, as a colour (`#rrggbb`); the theme's text colour unless said.
    pub ink: Option<String>,
    /// The passages the reader marked, drawn under their words: each `block:start:end:colour`,
    /// its characters in that block's words and the colour of its band (`#rrggbb`).
    pub highlights: Vec<String>,
    /// Current search result as block, start and exclusive end in characters. The
    /// underline distinguishes it from stored highlights even without colour.
    pub active_match: Vec<i64>,
    /// How many pages (or spreads) the text has, each time it changes.
    #[component(event(value = i64))]
    pub pages: Event,
    /// The page the reader turned to, by a key or a press: carries the page, counted from 0,
    /// and the block the page begins at.
    #[component(event(value = i64, at = i64))]
    pub turned: Event,
    /// Navigation beyond the text, -1 before the start or 1 after the end.
    #[component(event(value = i64))]
    pub boundary: Event,
    /// How far down the column the reader scrolled in the continuous mode: carries `0`..`1`.
    #[component(event(value = f64))]
    pub moved: Event,
    /// Whether the last page, spread or bottom of the scrolling section is visible.
    /// Reported after layout and whenever that answer changes, including on resize.
    #[component(event(value = bool))]
    pub at_end: Event,
    /// The passage the reader selected: carries the block, its first and last character.
    #[component(event(value = Vec<i64>))]
    pub selected: Event,
    /// The reading anchor as block and character, followed by its character offset in the
    /// section and the section length. A paragraph break counts as one character.
    #[component(event(value = Vec<i64>))]
    pub showing: Event,
    /// One resume point once navigation settles. The list starts with the four fields of
    /// showing, then section, page and page count (zero in continuous mode).
    /// The second argument is the exact scroll fraction within the section.
    #[component(event(value = Vec<i64>, at = f64))]
    pub positioned: Event,
}

/// The passages a reader selected here, in the text's coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Band {
    block: usize,
    start: usize,
    end: usize,
}

pub struct Reading {
    key: String,
    sample: bool,
    text: Option<tilo_ui_graph::rich::RichText>,
    style: ReadingStyle,
    face: String,
    language: String,
    mode: ReadingMode,
    inline: bool,
    section: Option<i64>,
    section_count: Option<i64>,
    adjacent: [Adjacent; 2],
    flush: bool,
    margin: Option<String>,
    bookmarked: bool,
    ribbon: tilo_ui_base::motion::Appearing,
    immersive: bool,
    animate_turns: bool,
    gesture: Gesture,
    notches: tilo_ui_base::widget::WheelNotches,
    column: Option<Box<scroll::Column>>,
    boundary: Event,
    crossing: Option<Crossing>,
    page: usize,
    place: f64,
    paper: Option<Color>,
    ink: Option<Color>,
    highlights: Vec<String>,
    active_match: Option<(usize, usize, usize)>,
    pages: Event,
    turned: Event,
    moved: Event,
    at_end: Event,
    reported_end: Option<bool>,
    preview_at: Option<i64>,
    previewed: Event,
    preview: Option<Box<SectionPreview>>,
    reported_preview: Option<[i64; 7]>,
    selected: Event,
    showing: Event,
    positioned: Event,
    reported_position: Option<([i64; 7], f64)>,
    rect: Rect,
    laid: Option<Laid>,
    // Intrinsic sizing must not move the selection or the visible reading anchor.
    measured: Option<Box<Laid>>,
    // A responsive page can try the same few column widths repeatedly.
    column_heights: Vec<(f32, f32)>,
    reported: Option<usize>,
    reveal: Option<(usize, usize)>,
    shown_reveal: Option<(usize, usize)>,
    focused: Option<(usize, usize)>,
    anchor: Option<(usize, usize)>,
    reflow: bool,
    pressed: Option<Press>,
    paper_bounds: std::cell::Cell<Rect>,
    toggle_controls: std::cell::Cell<bool>,
    /// The passage selected now, a band for each block it crosses.
    drawn: Vec<Band>,
    turn: Option<Turn>,
    excerpt: tilo_ui_base::motion::Presence,
    cursor: vello::kurbo::Point,
    dirty: bool,
}

/// A boundary request is asynchronous. Further turns in the same burst
/// belong to the incoming chapter, whose page count isn't known yet.
struct Crossing {
    destination: i64,
    requested: tilo_ui_base::time::Instant,
    steps: isize,
}

/// Cache only a sheet the reader has actually dragged into view.
#[derive(Default)]
struct Adjacent {
    value: Option<Box<tilo_ui_graph::rich::RichText>>,
    bands: Vec<(usize, usize, usize, Color)>,
    laid: std::cell::OnceCell<Box<Laid>>,
}

fn sample_text(heading: Option<String>, text: String) -> tilo_ui_graph::rich::RichText {
    use tilo_ui_graph::rich::{Attr, Block, RichText};
    let mut blocks = Vec::new();
    if let Some(heading) = heading.filter(|name| !name.trim().is_empty()) {
        blocks.push(Block {
            kind: "heading".to_owned(),
            text: heading,
            attrs: [("level".to_owned(), Attr::Int(3))].into(),
            ..Default::default()
        });
    }
    if !text.is_empty() || blocks.is_empty() {
        blocks.push(Block {
            kind: "paragraph".to_owned(),
            text,
            ..Default::default()
        });
    }
    RichText {
        blocks,
        ..Default::default()
    }
}

/// Only the destination under inspection is kept. Moving the slider reuses
/// the layout until the section, typography or viewport changes.
struct SectionPreview {
    section: i64,
    value: tilo_ui_graph::rich::RichText,
    laid: std::cell::OnceCell<Laid>,
}

/// A chapter laid out for the current text and typography.
struct Laid {
    // The requested column size keys reflow. A chapter that fits on one
    // leaf can use the wider single-page measure without changing this key.
    width: f32,
    measure: f32,
    height: f32,
    layout: ChapterLayout,
    // Character offsets in source order, with the section length at the end.
    starts: Vec<usize>,
    frontispiece: bool,
}

/// Everything that moves with a sheet, including the marks on that page.
#[derive(Clone, Copy)]
struct Spread<'a> {
    laid: &'a Laid,
    start: usize,
    face: &'a FontChoice,
    ink: Color,
    ink_dim: Color,
    bands: &'a [(usize, usize, usize, Color)],
    active_match: Option<(usize, usize, usize)>,
    offset: f32,
}

/// A chapter can leave the view before its last frame leaves the screen.
struct Previous {
    laid: Laid,
    bands: Vec<(usize, usize, usize, Color)>,
    active_match: Option<(usize, usize, usize)>,
    offset: f32,
}

struct Turn {
    anim: MotionValue<f64>,
    /// Signed finger speed in spreads per second, before the first frame.
    release: Option<f64>,
    from_page: usize,
    previous: Option<Previous>,
    /// While a requested chapter is in flight, draw from the old sheet's
    /// coordinates. The animation itself belongs to the destination.
    pending: Option<f64>,
    /// Remaining signed distance to the destination, in spreads.
    offset: f64,
}

impl Turn {
    fn leaving<'a>(&'a self, current: Spread<'a>) -> Spread<'a> {
        let start = self.from_page;
        if let Some(old) = &self.previous {
            Spread {
                start,
                laid: &old.laid,
                bands: &old.bands,
                active_match: old.active_match,
                offset: old.offset,
                ..current
            }
        } else {
            Spread { start, ..current }
        }
    }
}

impl Reading {
    /// The face the page is shaped in: one of the toolkit's own, or any family the device
    /// sets text in, named as the person's settings name it.
    fn face_choice(&self) -> FontChoice {
        let face = self.face.trim();
        match face {
            "" | "serif" => FontChoice::Serif,
            "sans" => FontChoice::SansSerif,
            "mono" => FontChoice::Monospace,
            "libertinus" => {
                FontChoice::Named(tilo_ui_base::ReadingFace::Libertinus.family().to_owned())
            }
            "literata" => {
                FontChoice::Named(tilo_ui_base::ReadingFace::Literata.family().to_owned())
            }
            "garamond" => {
                FontChoice::Named(tilo_ui_base::ReadingFace::Garamond.family().to_owned())
            }
            "source_serif" => {
                FontChoice::Named(tilo_ui_base::ReadingFace::SourceSerif.family().to_owned())
            }
            family => FontChoice::Named(family.to_owned()),
        }
    }

    /// The box the words sit inside: inset from `self.rect` when `paper` paints a sheet behind
    /// them so lines never touch the paper's edge.
    fn content_rect(&self) -> Rect {
        self.page_box(self.mode)
    }

    fn page_box(&self, mode: ReadingMode) -> Rect {
        self.inset_page(self.rect, mode)
    }

    const PAPER_INSET: f64 = 0.055;
    const MIN_INSET: f64 = 18.0;
    const MAX_INSET: f64 = 56.0;

    fn inset_page(&self, rect: Rect, mode: ReadingMode) -> Rect {
        if self.paper.is_none() {
            return rect;
        }
        // A wide window gives the page room to breathe instead of
        // stretching a single line all the way across the display.
        let (gutter, measure) = match self.margin.as_deref() {
            Some("narrow") => (16.0, 42.0),
            Some("wide") => (32.0, 30.0),
            _ => (24.0, 36.0),
        };
        let width = rect.width();
        let height = rect.height();
        let column = measure * f64::from(self.style.body_size());
        let limit = if mode == ReadingMode::TwoUp {
            2.0 * column + 48.0
        } else {
            column
        };
        let x = (width * 0.06)
            .clamp(gutter, gutter * 2.5)
            .min(width.max(0.0) / 6.0)
            .max((width - limit) / 2.0);
        let y = (height * Self::PAPER_INSET)
            .clamp(Self::MIN_INSET, Self::MAX_INSET)
            .min(height.max(0.0) / 6.0);
        rect.inflate(-x, -y)
    }

    /// Inside a scrolling page the parent owns the whole column. Give it the
    /// length of the article, keeping a bounded reader free to scroll itself.
    fn column_height(&mut self, width: f32, text: &mut TextRenderer) -> f32 {
        let rect = self.inset_page(Rect::new(0.0, 0.0, f64::from(width), 0.0), self.mode);
        let w = tilo_ui_base::num::f32_of_f64(rect.width());
        if w <= 1.0 {
            return 0.0;
        }
        let (_, h) = self.layout_size(w, 0.0);
        let fits = |laid: &&Laid| (laid.width - w).abs() < 0.5 && (laid.height - h).abs() < 0.5;
        let height = if let Some(laid) = self
            .laid
            .as_ref()
            .filter(fits)
            .or_else(|| self.measured.as_deref().filter(fits))
        {
            laid.layout.total_height
        } else if let Some((_, height)) = self
            .column_heights
            .iter()
            .find(|(width, _)| width.to_bits() == w.to_bits())
        {
            *height
        } else {
            let measured =
                self.measured
                    .insert(Box::new(self.typeset(self.text.as_ref(), w, h, text)));
            let height = measured.layout.total_height;
            if self.column_heights.len() == 16 {
                self.column_heights.remove(0);
            }
            self.column_heights.push((w, height));
            height
        };
        if self.paper.is_none() {
            height.ceil()
        } else {
            // Invert the two vertical insets from inset_page.
            let body = f64::from(height);
            let inset = (body * Self::PAPER_INSET / (1.0 - 2.0 * Self::PAPER_INSET))
                .clamp(Self::MIN_INSET, Self::MAX_INSET)
                .min(body / 4.0);
            tilo_ui_base::num::f32_of_f64((body + 2.0 * inset).ceil())
        }
    }

    /// The title and byline of a short frontispiece sit just above the
    /// optical centre. Painting and selection use the same origin.
    fn text_rect(&self, laid: &Laid) -> Rect {
        let mut rect = self.content_rect();
        if laid.frontispiece {
            rect.y0 += (rect.height() - f64::from(laid.layout.total_height)).max(0.0) * 0.4;
        }
        rect
    }

    /// The size the text is laid out at, for a page box `width` × `height`.
    fn layout_size(&self, width: f32, height: f32) -> (f32, f32) {
        match self.mode {
            ReadingMode::TwoUp => (width / 2.0 - 24.0, height),
            ReadingMode::Continuous => (width, f32::MAX / 4.0),
            ReadingMode::Paged => (width, height),
        }
    }

    fn page_count(&self) -> usize {
        if self.sample {
            return 1;
        }
        let Some(laid) = &self.laid else {
            return 1;
        };
        self.pages_in(laid)
    }

    fn pages_in(&self, laid: &Laid) -> usize {
        let pages = laid.layout.page_count();
        if self.mode == ReadingMode::TwoUp {
            pages.div_ceil(2).max(1)
        } else {
            pages
        }
    }

    /// The first page the spread shows.
    fn first_page(&self) -> usize {
        self.spread_start(self.page)
    }

    fn spread_start(&self, page: usize) -> usize {
        match self.mode {
            ReadingMode::TwoUp => page.saturating_mul(2),
            _ => page,
        }
    }

    /// Lay the text out for `width` × `height` when it is not laid out for it already. The
    /// continuous mode sets the whole text as one column: its pages are never turned.
    fn lay_out(&mut self, width: f32, height: f32, text: &mut TextRenderer) {
        if width <= 1.0 || height <= 1.0 {
            return;
        }
        let (w, h) = self.layout_size(width, height);
        if let Some(laid) = &self.laid
            && (laid.width - w).abs() < 0.5
            && (laid.height - h).abs() < 0.5
        {
            return;
        }
        self.end_preview();
        // A resize moves the lines under a drag. Its source character
        // offsets stay valid until set_props receives different text.
        self.laid = Some(match self.measured.take() {
            Some(laid) if (laid.width - w).abs() < 0.5 && (laid.height - h).abs() < 0.5 => *laid,
            _ => self.typeset(self.text.as_ref(), w, h, text),
        });
        if let Some(preview) = &mut self.preview {
            preview.laid.take();
        }
        for sheet in &mut self.adjacent {
            sheet.laid.take();
        }
        self.reflow = true;
        self.dirty = true;
    }

    fn typeset(
        &self,
        source: Option<&tilo_ui_graph::rich::RichText>,
        w: f32,
        h: f32,
        text: &mut TextRenderer,
    ) -> Laid {
        let blocks = source.map(from_rich::blocks_of).unwrap_or_default();
        let face = self.face_choice();
        let mut request = ChapterLayoutRequest {
            blocks: &blocks,
            content_width: w,
            content_height: h,
            settings: &self.style,
            chapter: 0,
            language: &self.language,
            base_family: &face,
            font_multiplier: 1.0,
            font_signature: 0,
        };
        // Try the ordinary page measure first for a title and byline.
        // At large type sizes the same title might span two narrow pages.
        // A longer chapter always keeps the spread's original line breaks.
        let title = matches!(
            blocks.as_slice(),
            [Block::Heading { .. }]
                | [
                    Block::Heading { .. },
                    Block::Heading { .. } | Block::Paragraph { .. }
                ]
        ) && source.is_some_and(|rich| {
            rich.blocks
                .iter()
                .all(|block| block.text.chars().nth(120).is_none())
        });
        let span_spread = title && self.mode == ReadingMode::TwoUp;
        if span_spread {
            request.content_width =
                tilo_ui_base::num::f32_of_f64(self.page_box(ReadingMode::Paged).width());
        }
        let mut layout = layout_chapter(text, &request);
        if span_spread && layout.page_count() > 1 {
            request.content_width = w;
            layout = layout_chapter(text, &request);
        }
        let measure = request.content_width;
        if self.is_location_sample() {
            sample::fit(&mut layout, measure, h, &face, text);
        }
        let frontispiece = !self.is_location_sample()
            && title
            && layout.page_count() == 1
            && layout.blocks.iter().all(|block| block.lines.len() <= 3);
        if frontispiece {
            for block in &mut layout.blocks {
                for line in &mut block.lines {
                    let end = line
                        .runs
                        .iter()
                        .map(|run| run.x + run.width)
                        .fold(0.0, f32::max);
                    let left = line.runs.iter().map(|run| run.x).fold(end, f32::min);
                    let shift = (measure - end - left) / 2.0 - block.indent;
                    for run in &mut line.runs {
                        run.x += shift;
                    }
                }
            }
        }
        // Count source characters once when laying out the section. A scroll
        // through a long chapter can report a different line on every frame.
        let mut starts = Vec::with_capacity(blocks.len() + 1);
        let mut length = 0;
        if let Some(text) = source {
            for block in &text.blocks {
                length += usize::from(!starts.is_empty());
                starts.push(length);
                length += block.text.chars().count();
            }
        }
        starts.push(length);
        Laid {
            starts,
            frontispiece,
            measure,
            width: w,
            height: h,
            layout,
        }
    }

    /// Resolve navigation only against the final column. A layout probe may
    /// be wider or taller, and can never change a person's reading position.
    fn present_page(&mut self, text: &mut TextRenderer) {
        if self.laid.is_none() {
            return;
        }
        // Use the layout being presented. Measurements can probe other sizes,
        // and a stationary page may get no further model update.
        self.report_pages();
        let reflow = std::mem::take(&mut self.reflow);
        if let Some((block, character)) = self.reveal.filter(|v| Some(*v) != self.shown_reveal) {
            self.shown_reveal = self.reveal;
            self.anchor = Some((block, character));
            self.locate(block, character, true);
        } else if reflow && let Some((block, character)) = self.anchor {
            self.locate(block, character, false);
        }
        let steps = self
            .crossing
            .take_if(|c| Some(c.destination) == self.section)
            .map_or(0, |c| c.steps);
        // Resolve the last-page sentinel before applying backward turns.
        // Publish only the final position, never a transient landing page.
        let landing = self.page.min(self.bound());
        let (page, remaining) = self.page_destination(landing, steps);
        if self.page != page {
            self.page = page;
            self.anchor = None;
            self.report_turn();
        }
        self.note_page_start();
        if reflow || self.reported_preview.is_none() {
            self.report_preview(text);
        }
        // The text anchor can stay fixed while resizing reveals or hides the end.
        // Measure the settled viewport independently of passage notifications.
        if !self.at_end.is_none()
            && let Some(laid) = &self.laid
        {
            let at_end = match self.mode {
                ReadingMode::Continuous => self.scroll_extent(laid) * (1.0 - self.place) <= 0.5,
                ReadingMode::Paged | ReadingMode::TwoUp => self.page == self.bound(),
            };
            if self.reported_end != Some(at_end) {
                self.reported_end = Some(at_end);
                self.at_end.fire(Some(Value::Bool(at_end)));
            }
        }
        // A short chapter can use up fewer turns than were requested.
        // Crossing its edge uses one more. Report the visible passage first.
        if remaining != 0 {
            self.request_section(remaining > 0, remaining - remaining.signum());
        }
    }

    fn report_position(&mut self) {
        if self.positioned.is_none()
            || self.crossing.is_some()
            || self.turn.is_some()
            || self.column.as_ref().is_some_and(|column| column.moving())
        {
            return;
        }
        let Some(laid) = &self.laid else { return };
        let (block, character) = self.anchor.unwrap_or_default();
        let [block, character, offset, length] = Self::passage_position(laid, block, character);
        let (pages, place) = if self.mode == ReadingMode::Continuous {
            (0, self.place)
        } else {
            (self.page_count(), 0.0)
        };
        let position = [
            block,
            character,
            offset,
            length,
            self.section.unwrap_or_default(),
            i64::try_from(self.page).unwrap_or(i64::MAX),
            i64::try_from(pages).unwrap_or(i64::MAX),
        ];
        if self.reported_position != Some((position, place)) {
            self.reported_position = Some((position, place));
            self.positioned.fire(Some(Value::List(vec![
                Value::List(position.map(Value::Int).into()),
                Value::Float(place),
            ])));
        }
    }

    /// Keep a source location through repeated reflows. Choosing the first word of
    /// the new page on each resize would slowly walk back through the chapter.
    fn locate(&mut self, block: usize, character: usize, navigate: bool) {
        let Some(laid) = &self.laid else { return };
        let Some(b) = laid.layout.blocks.iter().find(|b| b.index == block) else {
            self.anchor = None;
            return;
        };
        let y = b
            .lines
            .iter()
            .rev()
            .find(|line| line.runs.iter().any(|run| run.char_start <= character))
            .map_or(b.top, |line| line.y);
        if self.mode == ReadingMode::Continuous {
            let extent = self.scroll_extent(laid);
            // The first line has paragraph spacing above it. Restoring the
            // chapter start must keep that space, including after a resize.
            let place = if extent > 0.0 && (block, character) != (0, 0) {
                f64::from(y) / extent
            } else {
                0.0
            };
            let anchor = self.anchor;
            self.scroll_to(place);
            self.anchor = anchor;
            return;
        }
        let page = laid
            .layout
            .pages
            .partition_point(|start| *start <= y)
            .saturating_sub(1);
        let page = if self.mode == ReadingMode::TwoUp {
            page / 2
        } else {
            page
        };
        let leaving = self.first_page();
        self.page = page.min(self.bound());
        if navigate
            && self.first_page() != leaving
            && self
                .turn
                .as_ref()
                .is_none_or(|turn| turn.previous.is_none())
        {
            self.begin_turn(leaving, self.first_page() > leaving, None);
        }
        if navigate || self.first_page() != leaving {
            self.report_turn();
        }
    }

    fn location_of(&self, page: usize) -> Option<(usize, usize)> {
        self.location_at(self.laid.as_ref()?, page, self.place)
    }

    fn location_at(&self, laid: &Laid, page: usize, place: f64) -> Option<(usize, usize)> {
        let start =
            laid.layout.pages.get(page).copied().unwrap_or(0.0) + self.offset_at(laid, place);
        let b = laid.layout.blocks.iter().find(|b| b.bottom > start)?;
        let character = b
            .lines
            .iter()
            .find(|line| line.y + b.line_height > start)
            .and_then(|line| line.runs.iter().map(|run| run.char_start).min())
            .unwrap_or(0);
        Some((b.index, character))
    }

    fn block_of(&self, page: usize) -> usize {
        self.location_of(page).map_or(0, |(block, _)| block)
    }

    fn passage_position(laid: &Laid, block: usize, character: usize) -> [i64; 4] {
        let length = laid.starts.last().copied().unwrap_or_default();
        let start = laid.starts.get(block).copied().unwrap_or_default();
        let offset = start.saturating_add(character).min(length);
        [block, character, offset, length].map(|n| i64::try_from(n).unwrap_or(i64::MAX))
    }

    // A preview never touches the live anchor, emits a turn or starts a transition.
    fn report_preview(&mut self, text: &mut TextRenderer) {
        let (Some(target), Some(laid)) = (self.preview_at, &self.laid) else {
            return;
        };
        if self.previewed.is_none() {
            return;
        }
        let (laid, section) = if let Some(other) = &self.preview {
            let layout = other
                .laid
                .get_or_init(|| self.typeset(Some(&other.value), laid.width, laid.height, text));
            (layout, other.section)
        } else {
            (laid, self.section.unwrap_or_default())
        };
        let count = self.pages_in(laid);
        let (page, place) = if self.mode == ReadingMode::Continuous {
            (
                0,
                tilo_ui_base::num::f64_of_i64(target.clamp(0, 100)) / 100.0,
            )
        } else {
            let page = usize::try_from(target.max(0))
                .unwrap_or(usize::MAX)
                .min(count.saturating_sub(1));
            (self.spread_start(page), 0.0)
        };
        let (block, character) = self.location_at(laid, page, place).unwrap_or_default();
        let [block, character, offset, length] = Self::passage_position(laid, block, character);
        let extent = if self.mode == ReadingMode::Continuous {
            if self.scroll_extent(laid) > 0.0 {
                100
            } else {
                0
            }
        } else {
            i64::try_from(count).unwrap_or(i64::MAX)
        };
        let result = [block, character, offset, length, target, section, extent];
        if self.reported_preview != Some(result) {
            self.reported_preview = Some(result);
            // Preserve the six fields of a live-section inspection.
            let fields = if self.preview.is_some() { 7 } else { 6 };
            self.previewed.fire(Some(Value::List(
                result[..fields].iter().copied().map(Value::Int).collect(),
            )));
        }
    }

    fn note_page_start(&mut self) {
        let Some((block, character)) = self.anchor.or_else(|| self.location_of(self.first_page()))
        else {
            return;
        };
        self.anchor = Some((block, character));
        if self.focused == self.anchor {
            return;
        }
        self.focused = self.anchor;
        if !self.showing.is_none()
            && let Some(laid) = &self.laid
        {
            let position = Self::passage_position(laid, block, character).map(Value::Int);
            self.showing.fire(Some(Value::List(position.into())));
        }
    }

    fn can_cross(&self, forward: bool) -> bool {
        if self.boundary.is_none() {
            return false;
        }
        match (self.section, self.section_count) {
            (Some(section), Some(count)) if forward => section.saturating_add(1) < count,
            (Some(section), Some(_)) => section > 0,
            _ => true,
        }
    }

    fn advance(&mut self, distance: f64) -> bool {
        let forward = distance > 0.0;
        if self.mode == ReadingMode::Continuous {
            let extent = self
                .laid
                .as_ref()
                .map_or(0.0, |laid| self.scroll_extent(laid));
            if extent > 0.0
                && (if forward {
                    self.place < 1.0
                } else {
                    self.place > 0.0
                })
            {
                self.scroll_to(self.place + distance / extent);
                return true;
            }
            return self.request_section(forward, 0);
        }
        self.turn_pages(if forward { 1 } else { -1 })
    }

    fn page_destination(&self, from: usize, steps: isize) -> (usize, isize) {
        let target = from.saturating_add_signed(steps).min(self.bound());
        (target, steps - (target.cast_signed() - from.cast_signed()))
    }

    fn turn_pages(&mut self, steps: isize) -> bool {
        if let Some(crossing) = &mut self.crossing {
            // With a known chapter count we already checked this destination.
            // A slow layout must not turn a second notch into a duplicate request.
            // An unbounded host can decline the request at either end.
            if self.section_count.is_some()
                || self.section == Some(crossing.destination)
                || tilo_ui_base::motion::frame_now().saturating_duration_since(crossing.requested)
                    < tilo_ui_base::widget::WHEEL_GESTURE_GAP
            {
                crossing.steps = crossing.steps.saturating_add(steps);
                return true;
            }
            self.crossing = None;
        }
        let from = self.page.min(self.bound());
        let (target, remaining) = self.page_destination(from, steps);
        if target != from {
            self.turn_to(target);
        }
        let crossed =
            remaining != 0 && self.request_section(remaining > 0, remaining - remaining.signum());
        crossed || target != from
    }

    fn request_section(&mut self, forward: bool, steps: isize) -> bool {
        if !self.can_cross(forward) {
            return false;
        }
        let step = if forward { 1 } else { -1 };
        if !self.sample && self.mode != ReadingMode::Continuous {
            self.crossing = self.section.map(|section| Crossing {
                destination: section.saturating_add(step),
                requested: tilo_ui_base::motion::frame_now(),
                steps,
            });
        }
        self.boundary.fire(Some(Value::Int(step)));
        true
    }

    fn begin_turn(&mut self, from_page: usize, forward: bool, previous: Option<Previous>) {
        if !self.animate_turns {
            return;
        }
        let direction = if forward { 1.0 } else { -1.0 };
        if previous.is_some()
            && let Some(turn) = &mut self.turn
            && turn.pending == Some(direction)
            && turn.from_page == from_page
        {
            // Keep the exact motion and velocity that began on finger lift.
            turn.pending = None;
            turn.previous = previous;
            return;
        }
        // At a chapter boundary the app supplies the next layout asynchronously.
        // Carry over the remaining pull while the outgoing page is settling.
        let mut offset = -direction;
        let mut release = None;
        if previous.is_some()
            && let Some(turn) = &self.turn
            && turn.previous.is_none()
            && turn.pending.is_none()
            && turn.from_page == from_page
            && turn.offset * direction > 0.0
        {
            offset += turn.offset
                * (1.0
                    - turn
                        .anim
                        .get(tilo_ui_base::motion::frame_now())
                        .clamp(0.0, 1.0));
            release = turn.release;
        }
        self.turn = Some(Turn {
            anim: MotionValue::new(0.0),
            release,
            pending: None,
            offset,
            from_page,
            previous,
        });
    }

    fn turn_to(&mut self, page: usize) {
        let page = page.min(self.page_count().saturating_sub(1));
        if page == self.page {
            return;
        }
        let leaving = self.first_page();
        self.page = page;
        self.anchor = None;
        self.begin_turn(leaving, self.first_page() > leaving, None);
        self.dirty = true;
        self.note_page_start();
        self.report_turn();
    }

    fn report_turn(&self) {
        if !self.turned.is_none() {
            let block = self
                .anchor
                .map_or_else(|| self.block_of(self.first_page()), |(block, _)| block);
            self.turned.fire(Some(Value::List(vec![
                Value::Int(i64::try_from(self.page).unwrap_or(i64::MAX)),
                Value::Int(i64::try_from(block).unwrap_or(i64::MAX)),
            ])));
        }
    }

    fn scroll_to(&mut self, place: f64) {
        let place = place.clamp(0.0, 1.0);
        if (place - self.place).abs() < 1e-6 {
            return;
        }
        self.place = place;
        self.anchor = None;
        self.dirty = true;
        if !self.moved.is_none() {
            self.moved.fire(Some(Value::Float(place)));
        }
    }

    fn report_pages(&mut self) {
        if self.pages.is_none() {
            return;
        }
        let count = self.page_count();
        if self.reported.replace(count) != Some(count) {
            self.pages
                .fire(Some(Value::Int(i64::try_from(count).unwrap_or(i64::MAX))));
        }
    }

    /// The word under `point`, as a band: presses and drags select whole words.
    fn word_at(&self, point: vello::kurbo::Point) -> Option<Band> {
        self.line_word(point, 0.0)
    }

    /// Snap horizontally only. A drag across the space between paragraphs
    /// keeps its last endpoint until it reaches another line of text.
    fn line_word(&self, point: vello::kurbo::Point, reach: f64) -> Option<Band> {
        let laid = self.laid.as_ref()?;
        let mut nearest = None;
        let mut distance = f64::INFINITY;
        // The gutter divides a spread. Never reach across it to a word
        // on the other page when the nearer page ends in a short line.
        let right = self.paired(laid, self.first_page()) && point.x >= self.rect.center().x;
        let window = self.windows(laid).nth(usize::from(right))?;
        for block in window.blocks(&laid.layout) {
            for (run, rect) in window.runs(block) {
                if !(rect.y0..rect.y1).contains(&point.y) {
                    continue;
                }
                if rect.contains(point) {
                    return Self::whole_word(block, run.char_start);
                }
                let dx = (point.x - point.x.clamp(rect.x0, rect.x1)).abs();
                if reach > 0.0 && dx <= reach && dx < distance {
                    nearest = Some((block, run.char_start));
                    distance = dx;
                }
            }
        }
        let (block, chars) = nearest?;
        Self::whole_word(block, chars)
    }

    fn whole_word(b: &LaidBlock, chars: usize) -> Option<Band> {
        let chars_of: Vec<char> = b.text.chars().collect();
        let mut from = chars.min(chars_of.len());
        let mut to = from;
        while from > 0 && chars_of.get(from - 1).is_some_and(|c| !c.is_whitespace()) {
            from -= 1;
        }
        while to < chars_of.len() && chars_of.get(to).is_some_and(|c| !c.is_whitespace()) {
            to += 1;
        }
        (from < to).then_some(Band {
            block: b.index,
            start: from,
            end: to,
        })
    }

    /// The passage from `from` to `to`, a band for each block it crosses: the words after `from`
    /// in its block to its end, every block between, and the words before `to` in its block.
    fn passage(&self, from: Band, to: Band) -> Vec<Band> {
        let Some(laid) = &self.laid else {
            return Vec::new();
        };
        let (first, last) = if from.block <= to.block {
            (from, to)
        } else {
            (to, from)
        };
        if first.block == last.block {
            return vec![Band {
                block: first.block,
                start: first.start.min(last.start),
                end: first.end.max(last.end),
            }];
        }
        let mut passage = Vec::new();
        let chars = |block: usize| {
            laid.layout
                .blocks
                .iter()
                .find(|b| b.index == block)
                .map_or(0, |b| b.char_len)
        };
        passage.push(Band {
            block: first.block,
            start: first.start,
            end: chars(first.block),
        });
        for block in first.block + 1..last.block {
            passage.push(Band {
                block,
                start: 0,
                end: chars(block),
            });
        }
        passage.push(Band {
            block: last.block,
            start: 0,
            end: last.end,
        });
        passage
    }

    /// The flow's vertical offset in the page box for the mode and place shown.
    fn scroll_extent(&self, laid: &Laid) -> f64 {
        (f64::from(laid.layout.total_height) - self.content_rect().height()).max(0.0)
    }

    /// In a scrolling column the top and bottom padding travel with the text.
    /// Clip at the page edges, keeping the reading anchor at the inset line.
    fn viewport_offset(&self, laid: &Laid) -> f32 {
        if self.mode == ReadingMode::Continuous {
            self.offset(laid)
                - tilo_ui_base::num::f32_of_f64(self.text_rect(laid).y0 - self.rect.y0)
        } else {
            0.0
        }
    }

    fn offset(&self, laid: &Laid) -> f32 {
        self.offset_at(laid, self.column_place())
            + tilo_ui_base::num::f32_of_f64(self.column_give())
    }

    fn offset_at(&self, laid: &Laid, place: f64) -> f32 {
        if self.mode == ReadingMode::Continuous {
            tilo_ui_base::num::f32_of_f64(self.scroll_extent(laid) * place.clamp(0.0, 1.0))
        } else {
            0.0
        }
    }

    fn paint(
        &mut self,
        scene: &mut vello::Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &tilo_ui_base::theme::Theme,
    ) {
        let now = tilo_ui_base::motion::frame_now();
        let motion = theme.motion();
        if let Some(turn) = &mut self.turn {
            let spec = if self.mode == ReadingMode::Continuous {
                Drill::SPEC
            } else {
                tilo_ui_base::motion::PanelSlide::SPEC
            };
            if let Some(speed) = turn.release.take() {
                // Animation progress runs from zero to one over the remaining
                // distance. Only carry momentum toward the chosen resting page.
                let velocity = if turn.offset.abs() > f64::EPSILON {
                    (-speed / turn.offset).clamp(0.0, 10.0)
                } else {
                    0.0
                };
                turn.anim.release(
                    1.0,
                    velocity,
                    Snap::SPEC.timing(Direction::Enter, motion, MotionSource::Gesture),
                    now,
                );
            } else if turn.anim.target() < 1.0 {
                turn.anim.set(
                    1.0,
                    spec.timing(Direction::Enter, motion, MotionSource::Pointer),
                    now,
                );
            }
            if !turn.anim.is_moving(now) {
                if let Some(direction) = turn.pending.take().filter(|_| !motion.reduced()) {
                    // A host may decline navigation. Return to the live page
                    // if no section arrived over the entire animation.
                    turn.anim = MotionValue::new(0.0);
                    turn.offset = direction;
                } else {
                    self.turn = None;
                }
            }
            self.dirty = true;
        }
        let colors = &theme.tokens.colors;
        let ink = self.ink.unwrap_or(colors.text_primary);
        let ink_dim = self.ink.map_or(colors.text_dim, |ink| ink.with_alpha(0.6));
        let preview = self.is_location_sample();
        if preview {
            self.settle_excerpt(motion);
        }
        let radius = if self.flush || self.paper.is_none() {
            0.0
        } else if preview {
            f64::from(theme.tokens.radii.detail)
        } else {
            f64::from(theme.tokens.radii.panel)
        };
        let sheet = vello::kurbo::RoundedRect::from_rect(self.rect, radius);
        if let Some(paper) = self.paper {
            if preview {
                tilo_ui_base::surface::shadow(
                    scene,
                    transform,
                    self.rect,
                    radius,
                    &theme.tokens.elevation.contact,
                );
            }
            scene.fill(vello::peniko::Fill::NonZero, transform, paper, None, &sheet);
            if preview {
                // A narrow crease along the paper's binding, in the chosen ink.
                use vello::peniko::{Brush, Fill, Gradient};
                let x = self.rect.x0;
                let fold = Gradient::new_linear((x, 0.0), (self.content_rect().x0, 0.0))
                    .with_stops([
                        (0.0_f32, ink.with_alpha(0.10)),
                        (0.18, ink.with_alpha(0.02)),
                        (0.30, ink.with_alpha(0.11)),
                        (1.0, ink.with_alpha(0.0)),
                    ]);
                scene.fill(
                    Fill::NonZero,
                    transform,
                    &Brush::Gradient(fold),
                    None,
                    &sheet,
                );
            }
        }
        self.ribbon.follow(self.bookmarked, motion);
        if self.ribbon.is_drawn() {
            // The ribbon lives entirely in the margin, including on a phone.
            let column = self.content_rect();
            let gutter = (self.rect.x1 - column.x1).clamp(0.0, 88.0);
            let x = column.x1 + gutter * 0.5;
            let half = (gutter * 0.3).min(10.0);
            let progress = self.ribbon.progress();
            let length = (half * 3.8).min(self.rect.height())
                * if motion.reduced() { 1.0 } else { progress };
            let y = self.rect.y0;
            let mut ribbon = vello::kurbo::BezPath::new();
            ribbon.move_to((x - half, y));
            ribbon.line_to((x + half, y));
            ribbon.line_to((x + half, y + length));
            ribbon.line_to((x, y + length * 0.8));
            ribbon.line_to((x - half, y + length));
            ribbon.close_path();
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                colors
                    .intent
                    .accent
                    .with_alpha(tilo_ui_base::num::f32_of_f64(progress)),
                None,
                &ribbon,
            );
        }
        let bands = self.bands(ink);
        let face = self.face_choice();
        let Some(laid) = &self.laid else { return };
        let spread = Spread {
            laid,
            start: self.first_page(),
            face: &face,
            ink,
            ink_dim,
            bands: &bands,
            active_match: self.active_match,
            offset: self.viewport_offset(laid),
        };
        let progress = self
            .turn
            .as_ref()
            .map_or(0.0, |turn| turn.anim.get(now).clamp(0.0, 1.0));
        if self.mode == ReadingMode::Continuous
            && let Some(turn) = &self.turn
        {
            // The chapter follows the same axis as the column the reader pulled.
            let pose = |position| {
                let pose = Drill::pose(position, self.rect.height(), motion);
                Pose {
                    transform: Affine::translate((0.0, pose.transform.translation().x)),
                    ..pose
                }
            };
            self.draw_spread(
                scene,
                transform,
                text,
                turn.leaving(spread),
                pose(turn.offset * progress),
            );
            self.draw_spread(
                scene,
                transform,
                text,
                spread,
                pose(-turn.offset * (1.0 - progress)),
            );
        } else if !motion.reduced()
            && let Some(offset) = self.slide_offset(progress)
            && offset.abs() > f64::EPSILON
        {
            scene.push_clip_layer(vello::peniko::Fill::NonZero, transform, &sheet);
            self.draw_slide(scene, transform, text, spread, offset);
            scene.pop_layer();
        } else {
            self.draw_spread(scene, transform, text, spread, Pose::REST);
        }
        if self.mode == ReadingMode::Continuous
            && let Some(paper) = self.paper
        {
            self.draw_scroll_edges(scene, transform, laid, paper);
        }
        self.draw_pull(scene, transform, ink);
    }

    /// Soften only the line entering or leaving the sheet. The first and last
    /// words stay fully inked when the column reaches either end.
    fn draw_scroll_edges(
        &self,
        scene: &mut vello::Scene,
        transform: Affine,
        laid: &Laid,
        paper: Color,
    ) {
        use vello::peniko::{Brush, Fill, Gradient};
        let column = self.content_rect();
        let depth = (column.y0 - self.rect.y0).min(18.0);
        let extent = self.scroll_extent(laid);
        if depth <= 0.0 || extent <= 0.0 {
            return;
        }
        let scrolled = f64::from(self.offset(laid));
        for (edge, inward, distance) in [
            (self.rect.y0, depth, scrolled),
            (self.rect.y1, -depth, extent - scrolled),
        ] {
            if distance <= 0.0 {
                continue;
            }
            let opacity = tilo_ui_base::num::f32_of_f64((distance / depth).min(1.0));
            let wash = Gradient::new_linear((column.x0, edge), (column.x0, edge + inward))
                .with_stops([
                    (0.0_f32, paper.with_alpha(opacity)),
                    (1.0, paper.with_alpha(0.0)),
                ]);
            scene.fill(
                Fill::NonZero,
                transform,
                &Brush::Gradient(wash),
                None,
                &Rect::new(column.x0, edge, column.x1, edge + inward).abs(),
            );
        }
    }

    /// The passages marked, as bands: the reader's marks and the live selection.
    fn bands(&self, selection_ink: Color) -> Vec<(usize, usize, usize, Color)> {
        highlight_bands(&self.highlights)
            .chain(self.drawn.iter().map(|band| {
                (
                    band.block,
                    band.start,
                    band.end,
                    selection_ink.with_alpha(0.25),
                )
            }))
            .collect()
    }

    /// Draw the spread beginning at `start`, posed by `pose`, in `paint`'s colours.
    fn draw_spread(
        &self,
        scene: &mut vello::Scene,
        transform: Affine,
        text: &mut TextRenderer,
        paint: Spread<'_>,
        pose: Pose,
    ) {
        let laid = paint.laid;
        if !pose.is_visible() {
            return;
        }
        let posed = transform * pose.transform;
        let layered = pose.opacity < 0.999;
        let clip = self.rect;
        if layered {
            scene.push_layer(
                vello::peniko::Fill::NonZero,
                vello::peniko::BlendMode::default(),
                pose.opacity,
                transform,
                &clip,
            );
        }
        let content = self.text_rect(laid);
        if laid.frontispiece && content.height() - f64::from(laid.layout.total_height) > 40.0 {
            let at = content.y0 + f64::from(laid.layout.total_height) + 24.0;
            let x = content.center().x;
            let rule = paint.ink.with_alpha(0.38);
            for side in [-1.0, 1.0] {
                scene.stroke(
                    &vello::kurbo::Stroke::new(1.0),
                    posed,
                    rule,
                    None,
                    &vello::kurbo::Line::new((x + side * 10.0, at), (x + side * 45.0, at)),
                );
            }
            scene.fill(
                vello::peniko::Fill::NonZero,
                posed * Affine::translate((x, at)) * Affine::rotate(std::f64::consts::FRAC_PI_4),
                paint.ink.with_alpha(0.6),
                None,
                &Rect::new(-2.5, -2.5, 2.5, 2.5),
            );
        }
        if self.paired(laid, paint.start) {
            let x = content.center().x;
            scene.stroke(
                &vello::kurbo::Stroke::new(1.0),
                posed,
                paint.ink.with_alpha(0.13),
                None,
                &vello::kurbo::Line::new((x, content.y0), (x, content.y1)),
            );
        }
        for (page, rect) in self.columns(laid, paint.start) {
            draw_blocks_with_body(
                scene,
                posed,
                text,
                &laid.layout,
                page,
                &PagePaint {
                    rect,
                    paper: None,
                    ink: paint.ink,
                    ink_dim: paint.ink_dim,
                    base_family: paint.face,
                    marks: paint.bands,
                    active_match: paint.active_match,
                    offset: paint.offset,
                },
                if self.is_location_sample() {
                    self.excerpt_pose()
                } else {
                    Pose::REST
                },
            );
        }
        if layered {
            scene.pop_layer();
        }
    }

    fn bound(&self) -> usize {
        self.page_count().saturating_sub(1)
    }
}

impl Described for Reading {
    type Props = ReadingProps;

    fn from_props(key: &str, props: ReadingProps) -> Self {
        let mut reading = Self {
            key: key.to_owned(),
            sample: props.sample.is_some(),
            text: None,
            style: ReadingStyle::default(),
            face: String::new(),
            language: "en".to_owned(),
            mode: ReadingMode::Paged,
            inline: false,
            page: 0,
            place: 0.0,
            paper: None,
            ink: None,
            highlights: Vec::new(),
            active_match: None,
            pages: Event::None,
            section: None,
            section_count: None,
            adjacent: Default::default(),
            flush: false,
            margin: None,
            bookmarked: false,
            ribbon: tilo_ui_base::motion::Appearing::closed(),
            immersive: false,
            animate_turns: true,
            gesture: Gesture::Idle,
            notches: Default::default(),
            column: None,
            boundary: Event::None,
            crossing: None,
            turned: Event::None,
            moved: Event::None,
            at_end: Event::None,
            reported_end: None,
            preview_at: None,
            previewed: Event::None,
            preview: None,
            reported_preview: None,
            selected: Event::None,
            showing: Event::None,
            positioned: Event::None,
            reported_position: None,
            rect: Rect::ZERO,
            laid: None,
            measured: None,
            column_heights: Vec::new(),
            reported: None,
            reveal: None,
            shown_reveal: None,
            focused: None,
            anchor: None,
            reflow: false,
            pressed: None,
            paper_bounds: std::cell::Cell::new(Rect::ZERO),
            toggle_controls: std::cell::Cell::new(false),
            drawn: Vec::new(),
            turn: None,
            excerpt: tilo_ui_base::motion::Presence::opened(),
            cursor: vello::kurbo::Point::ZERO,
            dirty: true,
        };
        reading.set_props(props);
        reading
    }

    fn set_props(&mut self, props: ReadingProps) -> bool {
        // A sample never owns a reading position or selection. A switch
        // between a sample and a live book needs a fresh surface.
        if self.sample != props.sample.is_some() {
            return false;
        }
        let props = if let Some(text) = props.sample {
            let sample = |words: Vec<String>| {
                let [heading, text]: [String; 2] = words.try_into().ok()?;
                Some(sample_text(Some(heading), text))
            };
            ReadingProps {
                section_before: sample(props.sample_before),
                section_after: sample(props.sample_after),
                value: Some(sample_text(props.sample_heading, text)),
                section_count: props.section_count,
                section: props.section,
                boundary: props.boundary,
                scale: props.scale,
                spacing: props.spacing,
                face: props.face,
                language: props.language,
                margin: props.margin,
                justified: props.justified,
                paper: props.paper,
                ink: props.ink,
                animate_turns: props.animate_turns,
                ..ReadingProps::default()
            }
        } else {
            props
        };
        let ReadingProps {
            sample: _,
            sample_heading: _,
            sample_before: _,
            sample_after: _,
            section_before,
            section_after,
            highlights_before,
            highlights_after,
            value,
            scale,
            spacing,
            justified,
            face,
            language,
            mode,
            page,
            place,
            preview_at,
            preview_section,
            preview_value,
            previewed,
            reveal,
            reveal_character,
            resume,
            paper,
            ink,
            highlights,
            active_match,
            pages,
            turned,
            section,
            section_count,
            flush,
            margin,
            bookmarked,
            immersive,
            animate_turns,
            boundary,
            moved,
            at_end,
            selected,
            showing,
            positioned,
        } = props;
        let mut style = ReadingStyle::with_scale(scale.map_or(1.0, tilo_ui_base::num::f32_of_f64));
        if let Some(spacing) = spacing {
            style.line_spacing = tilo_ui_base::num::f32_of_f64(spacing)
                .clamp(ReadingStyle::SPACING_MIN, ReadingStyle::SPACING_MAX);
        }
        style.composition = if justified {
            CompositionStyle::Book
        } else {
            CompositionStyle::Ragged
        };
        let active_match = match active_match.as_slice() {
            &[block, start, end] if block >= 0 && start >= 0 && end > start => {
                usize::try_from(block)
                    .ok()
                    .zip(usize::try_from(start).ok())
                    .zip(usize::try_from(end).ok())
                    .map(|((block, start), end)| (block, start, end))
            }
            _ => None,
        };
        // Compare content once on delivery. A frame of a page turn must
        // never walk the chapter, and a style change can keep the same
        // number of marks while changing the layout.
        let text_changed = self.text != value;
        let typography_changed = style != self.style
            || face.as_deref().is_some_and(|face| face != self.face)
            || mode.as_deref().is_some_and(|mode| {
                ReadingMode::from_name(mode) != self.mode || (mode == "inline") != self.inline
            })
            || language
                .as_deref()
                .is_some_and(|l| !l.is_empty() && l != self.language);
        let sample_changed = self.sample && self.boundary.is_none() != boundary.is_none();
        let typeset = text_changed || typography_changed || sample_changed;
        // A confirmed preview already has the destination's line breaks.
        // Transfer them only for the same source and typography. lay_out
        // still checks the final viewport dimensions before drawing.
        let prepared = self
            .preview
            .as_mut()
            .filter(|preview| {
                !typography_changed
                    && preview_at.is_none()
                    && section != self.section
                    && section == Some(preview.section)
                    && value.as_ref() == Some(&preview.value)
            })
            .and_then(|preview| preview.laid.take())
            .or_else(|| {
                let (from, to) = self.section.zip(section)?;
                if typography_changed || from.abs_diff(to) != 1 {
                    return None;
                }
                let sheet = &mut self.adjacent[usize::from(to > from)];
                if sheet.value.as_deref() != value.as_ref() {
                    return None;
                }
                sheet.laid.take().map(|laid| *laid)
            });
        for (sheet, (neighbour, marks)) in self.adjacent.iter_mut().zip([
            (section_before, highlights_before),
            (section_after, highlights_after),
        ]) {
            if sheet.value.as_deref() != neighbour.as_ref() {
                sheet.value = neighbour.map(Box::new);
                sheet.laid.take();
                self.dirty = true;
            }
            let bands = highlight_bands(&marks).collect::<Vec<_>>();
            self.dirty |= sheet.bands != bands;
            sheet.bands = bands;
        }
        if typeset
            || paper
                .as_deref()
                .and_then(ui::color::parse_hex)
                .map(|c| Color::from_rgb8(c.r(), c.g(), c.b()))
                != self.paper
            || ink
                .as_deref()
                .and_then(ui::color::parse_hex)
                .map(|c| Color::from_rgb8(c.r(), c.g(), c.b()))
                != self.ink
            || active_match != self.active_match
            || highlights != self.highlights
        {
            self.dirty = true;
        }
        let inset_changed = self.flush != flush || self.margin != margin;
        if (typography_changed || inset_changed) && !text_changed && self.section == section {
            self.preserve_column_anchor();
        }
        self.style = style;
        if let Some(face) = face {
            self.face = face;
        }
        if let Some(name) = mode.as_deref() {
            self.inline = name == "inline";
        }
        let mode = mode.as_deref().map_or(self.mode, ReadingMode::from_name);
        let mode_changed = self.mode != mode;
        if mode_changed {
            self.notches = Default::default();
            self.cancel_gesture();
            self.turn = None;
            self.reported = None;
            self.mode = mode;
        }
        if let Some(language) = language.filter(|l| !l.is_empty()) {
            self.language = language;
        }
        self.paper = paper
            .as_deref()
            .and_then(ui::color::parse_hex)
            .map(|c| Color::from_rgb8(c.r(), c.g(), c.b()));
        self.ink = ink
            .as_deref()
            .and_then(ui::color::parse_hex)
            .map(|c| Color::from_rgb8(c.r(), c.g(), c.b()));
        if self.pages.is_none() {
            self.reported = None;
        }
        self.pages = pages;
        self.turned = turned;
        self.boundary = boundary;
        self.dirty |= inset_changed;
        self.reflow |= inset_changed;
        self.margin = margin;
        self.dirty |= self.bookmarked != bookmarked;
        self.bookmarked = bookmarked;
        self.flush = flush;
        self.immersive = immersive;
        if !immersive {
            self.toggle_controls.set(false);
        }
        self.animate_turns = animate_turns.unwrap_or(true);
        if !self.animate_turns && self.turn.take().is_some() {
            self.dirty = true;
        }
        if sample_changed || !self.animate_turns {
            self.excerpt.snap(true);
        } else if self.is_location_sample()
            && text_changed
            && self.section == section
            && self.laid.is_some()
            && self.turn.is_none()
            && !self.excerpt.is_moving(tilo_ui_base::motion::frame_now())
        {
            // A stream of slider changes shares one arrival. Never blank the
            // sample or queue older positions while the finger keeps moving.
            self.excerpt.snap(false);
        }
        self.moved = moved;
        if self.section != section || text_changed || mode_changed || self.at_end.is_none() {
            self.reported_end = None;
        }
        self.at_end = at_end;
        let other = preview_section
            .zip(preview_value)
            .filter(|_| preview_at.is_some());
        let preview_changed = match (&self.preview, &other) {
            (Some(old), Some((section, value))) => old.section != *section || old.value != *value,
            (None, None) => false,
            _ => true,
        };
        if preview_changed {
            self.preview = other.map(|(section, value)| {
                Box::new(SectionPreview {
                    section,
                    value,
                    laid: std::cell::OnceCell::new(),
                })
            });
        }
        if preview_changed
            || self.preview_at != preview_at
            || self.previewed.is_none()
            || self.section != section
            || text_changed
            || mode_changed
        {
            self.reported_preview = None;
            self.dirty |= preview_at.is_some();
        }
        self.preview_at = preview_at;
        self.previewed = previewed;
        self.selected = selected;
        self.showing = showing;
        if self.positioned.is_none() || text_changed {
            self.reported_position = None;
        }
        self.positioned = positioned;
        let reveal = reveal.and_then(|block| {
            let block = usize::try_from(block).ok()?;
            let character = reveal_character
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0);
            Some((block, character))
        });
        let reset_column = reveal != self.reveal
            || text_changed
            || mode_changed
            || self.section != section
            || (place.unwrap_or(0.0) - self.place).abs() > 1e-6;
        if reveal != self.reveal {
            self.shown_reveal = None;
            self.dirty = true;
        }
        self.reveal = reveal;
        // A scrolled column has no page index. Clamping a stale index in
        // present_page would emit a turn and overwrite its scroll position.
        let page = match page {
            _ if mode == ReadingMode::Continuous => 0,
            Some(-1) => usize::MAX,
            _ => page.and_then(|p| usize::try_from(p).ok()).unwrap_or(0),
        };
        let place = place.unwrap_or(0.0).clamp(0.0, 1.0);
        let changed = self.section.zip(section).filter(|(old, new)| old != new);
        if mode_changed
            || reveal.is_some()
            || self.boundary.is_none()
            || (self.section != section
                && self
                    .crossing
                    .as_ref()
                    .is_some_and(|c| Some(c.destination) != section))
        {
            self.crossing = None;
        }
        self.section = section;
        self.section_count = section_count;
        if self.text.is_none() {
            if let [block, character, ..] = resume.as_slice() {
                self.anchor = usize::try_from(*block)
                    .ok()
                    .zip(usize::try_from(*character).ok());
            }
        } else if changed.is_some()
            || (!mode_changed && (page != self.page || (place - self.place).abs() > 1e-6))
        {
            self.anchor = None;
        }
        if self.text.is_some() && ((!mode_changed && page != self.page) || changed.is_some()) {
            self.end_preview();
            let leaving = self.first_page();
            let forward = changed.map_or(page >= self.page, |(old, new)| new > old);
            let previous = if changed.is_some() {
                self.laid
                    .take()
                    .filter(|_| self.animate_turns)
                    .map(|laid| Previous {
                        offset: self.viewport_offset(&laid),
                        laid,
                        bands: self.bands(self.ink.unwrap_or(Color::BLACK)),
                        active_match: self.active_match,
                    })
            } else {
                None
            };
            self.begin_turn(leaving, forward, previous);
            self.dirty = true;
        }
        if (place - self.place).abs() > 1e-6 {
            self.dirty = true;
        }
        // Keep the exact scroll and stretch of the outgoing column until
        // the turn above has captured its visible position.
        if reset_column {
            self.column = None;
        }
        // Hand the outgoing layout to the turn above before invalidating it.
        if typeset || prepared.is_some() {
            self.reflow |= prepared.is_some();
            self.measured = None;
            self.column_heights.clear();
            self.laid = prepared;
        }
        if changed.is_some() || text_changed {
            self.reported = None;
            self.cancel_press();
            self.focused = None;
            self.shown_reveal = None;
        }
        self.page = page;
        self.place = place;
        self.highlights = highlights;
        self.active_match = active_match;
        self.text = value;
        true
    }
}

impl tilo_ui_base::widget::capability::ReadingSurface for Reading {
    fn reading_surface(&self) -> Option<(Rect, Color)> {
        self.immersive.then_some((self.rect, self.paper?))
    }

    fn set_reading_paper(&self, paper: Rect) {
        self.paper_bounds.set(paper);
    }

    fn take_reading_toggle(&self) -> bool {
        self.toggle_controls.take()
    }
}

// Keep the sample stable while dragging a type slider, so the control stays
// beneath the pointer. The sample shows fewer lines at larger sizes.
impl Reading {
    fn sample_height(&self) -> f32 {
        let lines = if self.boundary.is_none() { 6.0 } else { 9.0 };
        lines * ReadingStyle::BODY_CONTENT_PX
    }
}

impl Widget for Reading {
    tilo_ui_base::described!();
    tilo_ui_base::provides!(dyn tilo_ui_base::widget::capability::ReadingSurface);

    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        _theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        let style = taffy::Style {
            size: taffy::Size {
                width: taffy::Dimension::percent(1.0),
                height: if self.sample {
                    taffy::Dimension::length(self.sample_height())
                } else {
                    taffy::Dimension::auto()
                },
            },
            min_size: taffy::Size {
                width: taffy::Dimension::length(0.0),
                height: taffy::Dimension::length(0.0),
            },
            flex_grow: if self.sample { 0.0 } else { 1.0 },
            flex_shrink: if self.sample { 0.0 } else { 1.0 },
            ..taffy::Style::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let width = known.width.unwrap_or(match available.width {
            taffy::AvailableSpace::Definite(width) => width,
            taffy::AvailableSpace::MinContent | taffy::AvailableSpace::MaxContent => 640.0,
        });
        let height = if self.sample {
            self.sample_height()
        } else if self.inline
            && known.height.is_none()
            && !matches!(available.height, taffy::AvailableSpace::Definite(_))
        {
            self.column_height(width, text)
        } else {
            known.height.unwrap_or(match available.height {
                taffy::AvailableSpace::Definite(height) => height,
                taffy::AvailableSpace::MinContent | taffy::AvailableSpace::MaxContent => 900.0,
            })
        };

        taffy::Size { width, height }
    }

    fn apply_layout(
        &mut self,
        taffy: &taffy::TaffyTree<()>,
        node: taffy::NodeId,
        origin: vello::kurbo::Point,
    ) {
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        if (rect.width() - self.rect.width()).abs() > 0.5
            || (rect.height() - self.rect.height()).abs() > 0.5
        {
            self.preserve_column_anchor();
            self.dirty = true;
            self.reflow = true;
        }
        self.rect = rect;
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        #[allow(unused_variables, reason = "a draw binds only the parts it uses")]
        let (scene, transform, text, theme, env) = ctx.parts();
        let content = self.content_rect();
        self.lay_out(
            tilo_ui_base::num::f32_of_f64(content.width()),
            tilo_ui_base::num::f32_of_f64(content.height()),
            text,
        );
        if !self.sample {
            self.step_column(theme.motion());
            self.present_page(text);
        }
        self.paint(scene, transform, text, theme);
        // Paint retires a completed turn. Persistence follows the resting
        // passage so it cannot interrupt a drag or a burst of wheel input.
        if !self.sample {
            self.report_position();
        }
    }

    fn needs_redraw(&self) -> bool {
        self.dirty
    }

    fn needs_animation_frame(&self) -> bool {
        self.column.as_ref().is_some_and(|column| column.moving())
            || self.ribbon.is_moving()
            || !self.excerpt.is_open()
            || self.excerpt.is_moving(tilo_ui_base::motion::frame_now())
            // Paint retires the turn on the first frame at rest. The previous
            // frame may still expose a sliver of the outgoing page.
            || self.turn.is_some()
    }

    fn mark_drawn(&mut self) {
        self.dirty = self.needs_animation_frame();
    }

    fn is_layout_dirty(&self) -> bool {
        let content = self.content_rect();
        let (width, height) = self.layout_size(
            tilo_ui_base::num::f32_of_f64(content.width()),
            tilo_ui_base::num::f32_of_f64(content.height()),
        );
        self.laid.as_ref().is_none_or(|laid| {
            (laid.width - width).abs() > 0.5 || (laid.height - height).abs() > 0.5
        })
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn wants_pointer_capture(&self) -> bool {
        self.pressed.is_some()
    }

    fn touch_claim(&self, point: vello::kurbo::Point) -> tilo_ui_base::interaction::TouchClaim {
        use tilo_ui_base::interaction::TouchClaim;
        if !self.selected.is_none() && self.word_at(point).is_some() {
            TouchClaim::HoldSelect
        } else {
            TouchClaim::Pointer
        }
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if self.sample
            && (self.boundary.is_none() || matches!(event, WindowEvent::KeyboardInput { .. }))
        {
            return;
        }
        match event {
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                let Some(command) = ReadingNavigation::from_key(logical_key, ctx.modifiers.state())
                else {
                    return;
                };
                self.stop_column();
                self.cancel_press();
                self.cancel_gesture();
                *ctx.handled |= match command {
                    ReadingNavigation::Backward | ReadingNavigation::Forward => {
                        let step = self.content_rect().height().max(1.0) * 0.9;
                        self.advance(if command == ReadingNavigation::Backward {
                            -step
                        } else {
                            step
                        })
                    }
                    ReadingNavigation::Start | ReadingNavigation::End => {
                        let end = command == ReadingNavigation::End;
                        if self.mode == ReadingMode::Continuous {
                            if self
                                .laid
                                .as_ref()
                                .is_some_and(|laid| self.scroll_extent(laid) > 0.0)
                            {
                                self.scroll_to(if end { 1.0 } else { 0.0 });
                            }
                        } else {
                            self.turn_to(if end { self.bound() } else { 0 });
                        }
                        true
                    }
                };
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.move_press(ctx.logical(position));
            }
            WindowEvent::MouseInput {
                state,
                button: button @ (MouseButton::Left | MouseButton::Right),
                ..
            } => {
                *ctx.handled |= match state {
                    ElementState::Pressed => self.begin_press(*button),
                    ElementState::Released => self.release_press(*button),
                };
            }
            WindowEvent::Touch(touch)
                if touch.phase == winit::event::TouchPhase::Started
                    && self.rect.contains(ctx.logical(touch.location)) =>
            {
                self.catch_column();
            }
            WindowEvent::Touch(touch)
                if matches!(
                    touch.phase,
                    winit::event::TouchPhase::Ended | winit::event::TouchPhase::Cancelled
                ) =>
            {
                self.brake_tap();
            }
            WindowEvent::Focused(false) => {
                self.crossing = None;
                self.notches = Default::default();
                self.stop_column();
                self.cancel_gesture();
                self.cancel_press();
            }
            WindowEvent::MouseWheel { delta, phase, .. }
                if self.rect.contains(self.cursor)
                    || (self.immersive && self.paper_bounds.get().contains(self.cursor))
                    || !matches!(self.gesture, Gesture::Idle) =>
            {
                self.cancel_press();
                *ctx.handled = self.wheel(delta, *phase, ctx.scale_factor);
            }
            _ => {}
        }
    }

    fn name(&self) -> &'static str {
        "Reading"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        let laid = self.laid.as_ref()?;
        Some(self.document(laid))
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let (tilo_ui_base::a11y::Action::ShowContextMenu, [key]) = (action, key_path) else {
            return false;
        };
        self.select_fragment(*key)
    }

    /// Where each block the page shows stands, in the window: what a caller presses to mark a
    /// passage, and what a reader jumps between, is a line of text and not the page it is set
    /// on. [`Self::accessibility`] lists the blocks in this same order.
    fn synthetic_accessibility_rect(&self, path: &[usize]) -> Option<vello::kurbo::Rect> {
        let laid = self.laid.as_ref()?;
        self.visible_blocks(laid)
            .nth(*path.first()?)
            .map(|fragment| fragment.bounds)
    }
}

fn highlight_bands(entries: &[String]) -> impl Iterator<Item = (usize, usize, usize, Color)> {
    entries
        .iter()
        .filter_map(|mark| mark_range(mark))
        .map(|(block, from, to, ink)| (block, from, to, ink.with_alpha(0.45)))
}

/// One highlight a reading app reports, read: `block:start:end:colour`. A range that marks no
/// characters, a number that is not one, or a colour that is not, marks nothing.
fn mark_range(entry: &str) -> Option<(usize, usize, usize, Color)> {
    let mut parts = entry.split(':');
    let block = parts.next()?.parse().ok()?;
    let start: usize = parts.next()?.parse().ok()?;
    let end: usize = parts.next()?.parse().ok()?;
    let colour = parts.next()?;
    if start >= end {
        return None;
    }
    let colour = ui::color::parse_hex(colour)?;
    Some((
        block,
        start,
        end,
        Color::from_rgb8(colour.r(), colour.g(), colour.b()),
    ))
}

#[cfg(test)]
mod tests {
    mod gestures;
    mod visible;
    use tilo_ui_base::{component::Fired, component::Intent};
    use tilo_ui_controls::testing::dispatch;
    use tilo_ui_graph::rich::{Block as WireBlock, RichText};
    use winit::keyboard::NamedKey;

    use super::*;

    fn lay_out(
        reading: &mut Reading,
        width: f32,
        height: f32,
    ) -> Result<(), tilo_ui_base::widget::WidgetLayoutError> {
        tilo_ui_controls::testing::lay_out(reading, width, height)?;
        reading.draw(&mut tilo_ui_base::DrawCtx::new(
            &mut vello::Scene::new(),
            Affine::IDENTITY,
            &mut TextRenderer::new(),
            &tilo_ui_base::theme::Theme::dark(),
            tilo_ui_base::presence::PresenceCtx::empty().draw_env(),
        ));
        Ok(())
    }

    #[test]
    fn chapter_keys_keep_the_reader_and_accessible_position_together() {
        use tilo_ui_base::synthetic_input::named_key;
        use tilo_ui_controls::testing::Dispatch;
        use winit::keyboard::ModifiersState;

        for mode in [
            ReadingMode::Paged,
            ReadingMode::TwoUp,
            ReadingMode::Continuous,
        ] {
            let (mut book, queue) = reader(&long_text(), None);
            book.mode = mode;
            book.boundary = Event::View(Intent::new(&queue, "r", "boundary"));
            let position = |book: &mut Reading| {
                lay_out(book, 480.0, 216.0).unwrap();
                book.accessibility().unwrap().description.unwrap()
            };
            let first = position(&mut book);
            assert!(
                !Dispatch::new()
                    .modifiers(ModifiersState::CONTROL)
                    .send(&mut book, &named_key(NamedKey::End))
                    .handled
            );
            assert_eq!(position(&mut book), first);
            assert!(dispatch(&mut book, &named_key(NamedKey::End)));
            let last = position(&mut book);
            assert_ne!(first, last);
            if mode == ReadingMode::Continuous {
                assert_eq!(last, "100%");
            }
            assert!(dispatch(&mut book, &named_key(NamedKey::End)));
            assert!(
                Dispatch::new()
                    .modifiers(ModifiersState::SHIFT)
                    .send(&mut book, &named_key(NamedKey::Space))
                    .handled
            );
            let previous = position(&mut book);
            assert_ne!(previous, last);
            assert_ne!(previous, first);
            assert!(dispatch(&mut book, &named_key(NamedKey::Home)));
            assert_eq!(position(&mut book), first);
            assert!(!queue.take().iter().any(|e| e.event == "boundary"));
        }
    }

    #[test]
    fn the_end_follows_the_visible_section_across_navigation_and_reflow() {
        use tilo_ui_base::synthetic_input::named_key;

        for mode in [
            ReadingMode::Paged,
            ReadingMode::TwoUp,
            ReadingMode::Continuous,
        ] {
            let (mut book, queue) = reader(
                &"A path leads from the garden to the sea. ".repeat(18),
                None,
            );
            book.mode = mode;
            book.at_end = Event::View(Intent::new(&queue, "r", "at_end"));
            let report = || {
                queue
                    .take()
                    .into_iter()
                    .filter(|event| event.event == "at_end")
                    .filter_map(|event| event.value)
                    .collect::<Vec<_>>()
            };
            lay_out(&mut book, 480.0, 216.0).unwrap();
            assert_eq!(report(), [Value::Bool(false)], "{mode:?}");
            lay_out(&mut book, 480.0, 216.0).unwrap();
            assert!(report().is_empty());
            // The first word stays put while a taller viewport reveals the last.
            lay_out(&mut book, 480.0, 1600.0).unwrap();
            assert_eq!(report(), [Value::Bool(true)], "{mode:?}");
            lay_out(&mut book, 480.0, 216.0).unwrap();
            assert_eq!(report(), [Value::Bool(false)]);
            for _ in 0..40 {
                if !dispatch(&mut book, &named_key(NamedKey::PageDown)) {
                    break;
                }
                lay_out(&mut book, 480.0, 216.0).unwrap();
            }
            assert_eq!(report(), [Value::Bool(true)], "{mode:?}");
            assert!(dispatch(&mut book, &named_key(NamedKey::PageUp)));
            lay_out(&mut book, 480.0, 216.0).unwrap();
            assert_eq!(report(), [Value::Bool(false)]);
        }
    }

    #[test]
    fn scrolling_moves_the_leading_margin_away_with_the_first_line() {
        let (mut reading, _) = reader(&long_text(), None);
        reading.mode = ReadingMode::Continuous;
        reading.paper = Some(Color::WHITE);
        lay_out(&mut reading, 360.0, 500.0).unwrap();
        let laid = reading.laid.as_ref().unwrap();
        let window = reading.windows(laid).next().unwrap();
        let (_, bounds) = window.runs(&laid.layout.blocks[0]).next().unwrap();
        let word = bounds.center();
        let edge = vello::kurbo::Point::new(word.x, reading.rect.y0 + 10.0);
        assert!(edge.y < reading.content_rect().y0);
        assert!(reading.word_at(edge).is_none());
        let extent = reading.scroll_extent(laid);
        reading.scroll_to((word.y - edge.y) / extent);
        let hit = reading
            .word_at(edge)
            .expect("the top word scrolls into the margin");
        assert_eq!((hit.block, hit.start), (0, 0));
    }

    #[test]
    fn a_scrolled_bookmark_returns_to_the_visible_paragraph() {
        let (mut reading, _) = reader("Opening", None);
        reading.mode = ReadingMode::Continuous;
        reading.text.as_mut().unwrap().blocks = (0..40)
            .map(|i| WireBlock {
                kind: "paragraph".to_owned(),
                text: format!("Paragraph {i}"),
                ..WireBlock::default()
            })
            .collect();
        lay_out(&mut reading, 360.0, 500.0).unwrap();
        reading.scroll_to(0.5);
        let bookmark = reading.block_of(0);
        assert!(bookmark > 0);
        reading.scroll_to(0.0);
        reading.reveal = Some((bookmark, 0));
        lay_out(&mut reading, 360.0, 500.0).unwrap();
        assert_eq!(reading.block_of(0), bookmark);
    }

    #[test]
    fn a_wider_desk_keeps_the_same_lines_and_word_targets() {
        let (mut reading, _) = reader(&long_text(), None);
        reading.paper = Some(Color::WHITE);
        lay_out(&mut reading, 1100.0, 720.0).unwrap();
        let pages = reading.page_count();
        let start = reading.content_rect();
        let first = (0..100)
            .find_map(|y| {
                let point = vello::kurbo::Point::new(start.x0 + 5.0, start.y0 + f64::from(y));
                reading.word_at(point).map(|band| (point, band))
            })
            .expect("a word at the start of the first paragraph");
        lay_out(&mut reading, 1920.0, 720.0).unwrap();
        assert_eq!(reading.page_count(), pages);
        assert!(reading.word_at(first.0).is_none());
        assert_eq!(
            reading.word_at(first.0 + vello::kurbo::Vec2::new(410.0, 0.0)),
            Some(first.1)
        );
    }

    #[test]
    fn measuring_a_larger_column_cannot_turn_the_page() {
        let (mut reading, queue) = reader(&long_text(), None);
        lay_out(&mut reading, 320.0, 480.0).unwrap();
        dispatch(
            &mut reading,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::PageDown),
        );
        let _ = queue.take();
        tilo_ui_controls::testing::lay_out(&mut reading, 3000.0, 4000.0).unwrap();
        lay_out(&mut reading, 320.0, 480.0).unwrap();
        assert_eq!(reading.page, 1);
        assert!(queue.take().is_empty());
    }

    fn reader(text: &str, scale: Option<f64>) -> (Reading, tilo_ui_base::Intents<Fired>) {
        let queue = tilo_ui_base::Intents::default();
        let props = ReadingProps {
            value: Some(RichText {
                blocks: vec![WireBlock {
                    kind: "paragraph".to_owned(),
                    text: text.to_owned(),
                    ..WireBlock::default()
                }],
                styles: Default::default(),
                embeds: Vec::new(),
            }),
            scale,
            pages: Event::View(Intent::new(&queue, "r", "pages")),
            turned: Event::View(Intent::new(&queue, "r", "turned")),
            ..ReadingProps::default()
        };
        (Reading::from_props("r", props), queue)
    }

    fn long_text() -> String {
        "A reading page breaks its words into pages as the column it is given holds them. "
            .repeat(80)
    }

    #[test]
    fn a_scrolling_page_can_own_the_whole_article_without_an_inner_scroll() {
        use taffy::AvailableSpace::{Definite, MaxContent};
        let mut text = TextRenderer::new();
        for paper in [None, Some(Color::from_rgb8(245, 234, 214))] {
            for (article, short) in [("One line.".to_owned(), true), (long_text(), false)] {
                let (mut book, _) = reader(&article, None);
                book.set_props(ReadingProps {
                    value: book.text.clone(),
                    mode: Some("inline".to_owned()),
                    ..ReadingProps::default()
                });
                book.paper = paper;
                let width = 340.0;
                let measure = |book: &mut Reading, height, text: &mut TextRenderer| {
                    book.measure(
                        taffy::Size {
                            width: Some(width),
                            height: None,
                        },
                        taffy::Size {
                            width: Definite(width),
                            height,
                        },
                        text,
                    )
                    .height
                };
                let height = measure(&mut book, MaxContent, &mut text);
                assert_eq!(
                    measure(&mut book, taffy::AvailableSpace::MinContent, &mut text),
                    height
                );
                if short {
                    assert!(height > 0.0 && height < 120.0, "{height}");
                } else {
                    assert!(height > 900.0, "{height}");
                }
                lay_out(&mut book, width, height).unwrap();
                let laid = book.laid.as_ref().unwrap();
                assert!(
                    (book.content_rect().height() - f64::from(laid.layout.total_height)).abs()
                        < 1.1
                );
                assert_eq!(measure(&mut book, Definite(240.0), &mut text), 240.0);
                lay_out(&mut book, width, 240.0).unwrap();
                assert_eq!(
                    book.scroll_extent(book.laid.as_ref().unwrap()) > 0.0,
                    !short
                );
            }
        }
    }

    #[test]
    fn a_type_sample_reflows_without_turning_or_consuming_the_panels_input() {
        use tilo_ui_base::synthetic_input::{cursor_moved, mouse_wheel, named_key};

        let queue = tilo_ui_base::Intents::default();
        let sample = |scale| ReadingProps {
            sample: Some(
                "A reading page breaks its words into pages as the column it is given holds them. "
                    .repeat(3),
            ),
            scale: Some(scale),
            paper: Some("#f5ead6".into()),
            pages: Event::View(Intent::new(&queue, "r", "pages")),
            turned: Event::View(Intent::new(&queue, "r", "turned")),
            showing: Event::View(Intent::new(&queue, "r", "showing")),
            ..ReadingProps::default()
        };
        let mut reading = Reading::from_props("sample", sample(1.0));
        lay_out(&mut reading, 320.0, 114.0).unwrap();
        let initial = reading.accessibility().unwrap().name.unwrap();
        assert!(initial.starts_with("A reading"));
        assert!(reading.set_props(sample(2.0)));
        lay_out(&mut reading, 320.0, 114.0).unwrap();
        let large = reading.accessibility().unwrap().name.unwrap();
        assert!(large.starts_with("A reading") && large.len() < initial.len());
        dispatch(&mut reading, &cursor_moved(40.0, 40.0));
        assert!(!dispatch(&mut reading, &mouse_wheel(0.0, -1.0)));
        assert!(!dispatch(&mut reading, &named_key(NamedKey::ArrowRight)));
        assert!(queue.take().is_empty());
    }

    #[test]
    fn wheel_crosses_a_short_section_in_either_layout() {
        use tilo_ui_base::synthetic_input::{cursor_moved, mouse_wheel};
        for mode in [ReadingMode::Paged, ReadingMode::Continuous] {
            let (mut reading, queue) = reader("Title", None);
            reading.mode = mode;
            reading.boundary = Event::View(Intent::new(&queue, "r", "boundary"));
            lay_out(&mut reading, 480.0, 320.0).unwrap();
            let _ = queue.take();
            dispatch(&mut reading, &cursor_moved(40.0, 40.0));
            assert!(!dispatch(&mut reading, &mouse_wheel(1.0, 0.0)));
            for y in [-1_i16, 1] {
                assert!(dispatch(&mut reading, &mouse_wheel(0.0, f32::from(y))));
                let events = queue.take();
                assert_eq!(events.len(), 1);
                assert_eq!(events[0].event, "boundary");
                assert_eq!(events[0].value, Some(Value::Int(i64::from(-y))));
            }
        }
    }

    #[test]
    fn one_wheel_click_is_one_page_even_when_split_across_reports() {
        use tilo_ui_base::synthetic_input::{cursor_moved, mouse_wheel};
        let (mut book, _) = reader(&long_text(), None);
        lay_out(&mut book, 480.0, 320.0).unwrap();
        dispatch(&mut book, &cursor_moved(40.0, 40.0));
        for _ in 0..8 {
            dispatch(&mut book, &mouse_wheel(0.0, -0.125));
        }
        assert_eq!(book.page, 1);
        // Slight recoil, then two fast clicks in a single report.
        dispatch(&mut book, &mouse_wheel(0.0, 0.125));
        dispatch(&mut book, &mouse_wheel(0.0, -2.0));
        assert_eq!(book.page, 3);
        for _ in 0..3 {
            dispatch(&mut book, &mouse_wheel(0.0, 1.0));
        }
        assert_eq!(book.page, 0);
    }

    #[test]
    fn a_trackpad_gesture_turns_once_and_lifting_does_not_turn_back() {
        use winit::event::{MouseScrollDelta, TouchPhase};
        let (mut reading, queue) = reader(&long_text(), None);
        lay_out(&mut reading, 480.0, 320.0).unwrap();
        let _ = queue.take();
        dispatch(
            &mut reading,
            &tilo_ui_base::synthetic_input::cursor_moved(40.0, 40.0),
        );
        use tilo_ui_base::motion::{frame_now, pin_frame_at};
        let now = frame_now();
        for (ms, phase, y) in [
            (0, TouchPhase::Started, -2.0),
            (10, TouchPhase::Moved, -8.0),
            (20, TouchPhase::Moved, -120.0),
            // No lift delivered. A later short scroll still turns a page.
            (400, TouchPhase::Moved, -10.0),
            (410, TouchPhase::Ended, -12.0),
            // Two short strokes in quick succession, one in each direction.
            (430, TouchPhase::Started, -3.0),
            (440, TouchPhase::Moved, -3.5),
            (450, TouchPhase::Ended, 0.0),
            (470, TouchPhase::Started, 3.0),
            (480, TouchPhase::Ended, 4.0),
            (500, TouchPhase::Started, -3.0),
            (510, TouchPhase::Cancelled, -10.0),
            // A whole stroke in one frame, then a lift without motion.
            (530, TouchPhase::Ended, -12.0),
            (540, TouchPhase::Ended, 0.0),
        ] {
            let _frame = pin_frame_at(now + std::time::Duration::from_millis(ms));
            dispatch(
                &mut reading,
                &WindowEvent::MouseWheel {
                    device_id: winit::event::DeviceId::dummy(),
                    delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, y)),
                    phase,
                },
            );
        }
        assert_eq!(queue.take().len(), 5);
        assert_eq!(reading.page, 3);
    }

    #[test]
    fn a_long_text_is_more_than_one_page() {
        let (mut reading, _) = reader(&long_text(), None);
        lay_out(&mut reading, 480.0, 320.0).expect("the page lays out");
        assert!(reading.page_count() > 1, "the words take more than a page");
    }

    #[test]
    fn the_page_asked_for_past_the_end_shows_the_last() {
        let (mut reading, _) = reader(&long_text(), None);
        reading.set_props(ReadingProps {
            value: reading.text.clone(),
            page: Some(99),
            ..ReadingProps::default()
        });
        lay_out(&mut reading, 480.0, 320.0).expect("the page lays out");
        assert_eq!(reading.page, reading.page_count() - 1);
    }

    #[test]
    fn a_bigger_text_makes_more_pages() {
        let (mut small, _) = reader(&long_text(), Some(1.0));
        lay_out(&mut small, 480.0, 320.0).expect("the page lays out");
        let (mut large, _) = reader(&long_text(), Some(2.0));
        lay_out(&mut large, 480.0, 320.0).expect("the page lays out");
        assert!(
            large.page_count() > small.page_count(),
            "twice the text takes more pages: {} against {}",
            large.page_count(),
            small.page_count()
        );
    }

    #[test]
    fn the_next_key_turns_the_page_and_says_where_it_went() {
        let (mut reading, queue) = reader(&long_text(), None);
        lay_out(&mut reading, 480.0, 320.0).expect("the page lays out");
        assert!(reading.page_count() > 1);
        let _ = queue.take();
        assert!(dispatch(
            &mut reading,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::ArrowRight)
        ));
        let fired = queue.take();
        assert_eq!(fired.len(), 1, "one turn: {fired:?}");
        assert_eq!(fired[0].event, "turned");
        match &fired[0].value {
            Some(Value::List(items)) => {
                assert_eq!(items.first(), Some(&Value::Int(1)), "the page it went to");
                assert!(
                    matches!(items.get(1), Some(Value::Int(_))),
                    "and the block the page begins at: {items:?}"
                );
            }
            other => panic!("a turn says its page and block, not {other:?}"),
        }
        assert_eq!(reading.page, 1);
    }

    #[test]
    fn inspecting_a_destination_follows_reflow_without_turning_or_recording_it() {
        for (mode, target) in [("paged", 2), ("two_up", 2), ("continuous", 70)] {
            let (mut book, queue) = reader(&long_text(), None);
            let value = book.text.clone();
            let props = |inspect: bool, go: bool| ReadingProps {
                value: value.clone(),
                mode: Some(mode.to_owned()),
                section: Some(3),
                preview_at: inspect.then_some(target),
                page: (go && mode != "continuous").then_some(target),
                place: (go && mode == "continuous").then_some(0.7),
                previewed: Event::View(Intent::new(&queue, "r", "previewed")),
                showing: Event::View(Intent::new(&queue, "r", "showing")),
                turned: Event::View(Intent::new(&queue, "r", "turned")),
                moved: Event::View(Intent::new(&queue, "r", "moved")),
                ..ReadingProps::default()
            };
            book.set_props(props(false, false));
            lay_out(&mut book, 480.0, 240.0).unwrap();
            let before = book.accessibility().unwrap().name;
            let _ = queue.take();
            book.set_props(props(true, false));
            let preview = || {
                let events = queue.take();
                assert_eq!(events.len(), 1, "{mode}");
                assert_eq!(events[0].event, "previewed");
                let Some(Value::List(view)) = &events[0].value else {
                    panic!("no passage")
                };
                assert_eq!(&view[4..], &[Value::Int(target), Value::Int(3)]);
                view[..4].to_vec()
            };
            lay_out(&mut book, 480.0, 240.0).unwrap();
            let first = preview();
            assert_eq!(book.accessibility().unwrap().name, before);
            lay_out(&mut book, 480.0, 240.0).unwrap();
            assert!(queue.take().is_empty());
            lay_out(&mut book, 480.0, 440.0).unwrap();
            let resized = preview();
            assert_ne!(first, resized);
            book.set_props(props(false, false));
            lay_out(&mut book, 480.0, 440.0).unwrap();
            assert!(queue.take().is_empty());
            book.set_props(props(false, true));
            lay_out(&mut book, 480.0, 440.0).unwrap();
            let shown = queue
                .take()
                .into_iter()
                .find(|e| e.event == "showing")
                .unwrap();
            assert_eq!(shown.value, Some(Value::List(resized)));
        }
    }

    #[test]
    fn previewing_another_chapter_matches_the_passage_opened_after_resizing() {
        for (mode, target) in [("paged", 2), ("two_up", 2), ("continuous", 70)] {
            let (mut book, queue) = reader("Still reading here.", None);
            let live = book.text.clone();
            let destination = reader(
                &"The ferry crossed the bay before the morning mist lifted. ".repeat(20),
                None,
            )
            .0
            .text;
            let props = |inspect: Option<i64>, go: bool| ReadingProps {
                value: if go {
                    destination.clone()
                } else {
                    live.clone()
                },
                mode: Some(mode.to_owned()),
                section: Some(if go { 3 } else { 1 }),
                preview_at: inspect,
                preview_section: inspect.map(|_| 3),
                preview_value: inspect.and(destination.clone()),
                page: (go && mode != "continuous").then_some(target),
                place: (go && mode == "continuous").then_some(0.7),
                previewed: Event::View(Intent::new(&queue, "r", "previewed")),
                showing: Event::View(Intent::new(&queue, "r", "showing")),
                turned: Event::View(Intent::new(&queue, "r", "turned")),
                moved: Event::View(Intent::new(&queue, "r", "moved")),
                pages: Event::View(Intent::new(&queue, "r", "pages")),
                ..ReadingProps::default()
            };
            let preview = |expected| {
                let events = queue.take();
                assert_eq!(events.len(), 1, "{mode}");
                assert_eq!(events[0].event, "previewed");
                let Some(Value::List(view)) = &events[0].value else {
                    panic!("no passage")
                };
                assert_eq!(&view[4..6], &[Value::Int(expected), Value::Int(3)]);
                assert!(matches!(view[6], Value::Int(n) if n > target));
                (view[..4].to_vec(), view[6].clone())
            };
            book.set_props(props(None, false));
            lay_out(&mut book, 320.0, 160.0).unwrap();
            let _ = queue.take();
            book.set_props(props(Some(0), false));
            lay_out(&mut book, 320.0, 160.0).unwrap();
            let first = preview(0);
            book.set_props(props(Some(target), false));
            lay_out(&mut book, 320.0, 160.0).unwrap();
            assert_ne!(first.0, preview(target).0);
            lay_out(&mut book, 320.0, 240.0).unwrap();
            let (position, count) = preview(target);
            assert_eq!(
                book.accessibility().unwrap().name.as_deref(),
                Some("Still reading here.")
            );
            book.set_props(props(None, false));
            lay_out(&mut book, 320.0, 240.0).unwrap();
            assert!(queue.take().is_empty());
            // Reopen after cancelling, then accept the preview on screen.
            book.set_props(props(Some(target), false));
            lay_out(&mut book, 320.0, 240.0).unwrap();
            assert_eq!(preview(target).0, position);
            book.set_props(props(None, true));
            lay_out(&mut book, 320.0, 240.0).unwrap();
            let shown = queue
                .take()
                .into_iter()
                .find(|e| e.event == "showing")
                .unwrap();
            assert_eq!(shown.value, Some(Value::List(position)));
            if mode != "continuous" {
                assert_eq!(count, Value::Int(i64::try_from(book.page_count()).unwrap()));
            }
        }
    }

    #[test]
    fn a_passages_position_counts_unicode_characters_in_every_layout() {
        for mode in [
            ReadingMode::Paged,
            ReadingMode::TwoUp,
            ReadingMode::Continuous,
        ] {
            let (mut reading, queue) = reader("Été 🌊", None);
            reading.mode = mode;
            reading.text.as_mut().unwrap().blocks.push(WireBlock {
                kind: "paragraph".to_owned(),
                text: "海の色".to_owned(),
                ..WireBlock::default()
            });
            reading.showing = Event::View(Intent::new(&queue, "r", "showing"));
            reading.reveal = Some((1, 2));
            lay_out(&mut reading, 800.0, 480.0).unwrap();
            let showing = queue
                .take()
                .into_iter()
                .find(|e| e.event == "showing")
                .unwrap();
            assert_eq!(
                showing.value,
                Some(Value::List(vec![
                    Value::Int(1),
                    Value::Int(2),
                    Value::Int(8),
                    Value::Int(9),
                ]))
            );
        }
    }

    #[test]
    fn a_passage_inside_a_long_paragraph_survives_reflow_and_reopening() {
        let (mut phone, queue) = reader(&long_text(), None);
        phone.showing = Event::View(Intent::new(&queue, "r", "showing"));
        lay_out(&mut phone, 320.0, 480.0).unwrap();
        let _ = queue.take();
        let next = tilo_ui_base::synthetic_input::named_key(NamedKey::PageDown);
        for _ in 0..3 {
            assert!(dispatch(&mut phone, &next));
        }
        let events = queue.take();
        let here = events.iter().rev().find(|e| e.event == "showing").unwrap();
        let Some(Value::List(position)) = &here.value else {
            panic!("no reading position")
        };
        let [
            Value::Int(0),
            Value::Int(character),
            Value::Int(offset),
            Value::Int(length),
        ] = position.as_slice()
        else {
            panic!("expected a character within the first paragraph")
        };
        assert!(*character > 0);
        assert_eq!(offset, character);
        assert_eq!(
            usize::try_from(*length).unwrap(),
            long_text().chars().count()
        );
        let mut desk = Reading::from_props(
            "r",
            ReadingProps {
                value: phone.text.clone(),
                resume: vec![0, *character],
                page: Some(3),
                ..ReadingProps::default()
            },
        );
        lay_out(&mut desk, 1080.0, 720.0).unwrap();
        assert!(desk.page < 3);
        assert!(desk.location_of(desk.page).unwrap().1 <= usize::try_from(*character).unwrap());
        assert!(
            desk.page == desk.bound()
                || desk.location_of(desk.page + 1).unwrap().1
                    > usize::try_from(*character).unwrap()
        );
        lay_out(&mut desk, 360.0, 660.0).unwrap();
        lay_out(&mut desk, 320.0, 480.0).unwrap();
        assert_eq!(
            desk.page, 3,
            "the same passage, without rounding back a page"
        );
        assert!(dispatch(&mut desk, &next));
        assert_eq!(desk.page, 4);
    }

    #[test]
    fn the_page_counts_the_pages_it_has() {
        let (mut reading, queue) = reader(&long_text(), None);
        lay_out(&mut reading, 480.0, 320.0).expect("the page lays out");
        let count = || {
            let events = queue.take();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].event, "pages");
            let Some(Value::Int(n)) = events[0].value else {
                panic!("expected a page count")
            };
            n
        };
        let wide = count();
        assert!(wide > 1);
        lay_out(&mut reading, 480.0, 320.0).unwrap();
        assert!(queue.take().is_empty());
        lay_out(&mut reading, 280.0, 320.0).unwrap();
        assert!(count() > wide);
    }

    #[test]
    fn two_up_counts_spreads_and_shows_two_pages() {
        let (mut reading, _) = reader(&long_text(), None);
        lay_out(&mut reading, 480.0, 320.0).expect("the page lays out");
        let paged = reading.page_count();
        let (mut spread, _) = reader(&long_text(), None);
        spread.set_props(ReadingProps {
            value: spread.text.clone(),
            mode: Some("two_up".to_owned()),
            ..ReadingProps::default()
        });
        lay_out(&mut spread, 480.0, 320.0).expect("the spread lays out");
        // A spread is two pages of half the width: its count is the pages it sets, two to a
        // spread, so a spread of a full-width page holds about as many as the page did.
        let laid_pages = spread
            .laid
            .as_ref()
            .expect("the spread laid out")
            .layout
            .page_count();
        assert_eq!(
            spread.page_count(),
            laid_pages.div_ceil(2),
            "a spread is two pages"
        );
        assert!(
            spread.page_count() * 2 > paged,
            "a spread shows two half-width pages: {laid_pages} against the page's {paged}"
        );
        assert_eq!(spread.first_page(), 0);
    }

    #[test]
    fn a_highlight_entry_bands_its_passage_in_its_colour() {
        assert_eq!(
            mark_range("2:4:9:#f5d76e"),
            Some((2, 4, 9, Color::from_rgb8(0xf5, 0xd7, 0x6e)))
        );
        assert_eq!(
            mark_range("2:9:4:#f5d76e"),
            None,
            "an empty range marks nothing"
        );
        assert_eq!(mark_range("two:4:9:#f5d76e"), None, "a block is a number");
        assert_eq!(mark_range("1:0:3"), None, "a colour is named");
    }

    #[test]
    fn disabling_turns_mid_animation_keeps_the_page_and_navigation() {
        let (mut reading, _) = reader(&long_text(), None);
        lay_out(&mut reading, 480.0, 320.0).expect("the page lays out");
        let next = tilo_ui_base::synthetic_input::named_key(NamedKey::ArrowRight);
        assert!(dispatch(&mut reading, &next));
        let props = ReadingProps {
            value: reading.text.clone(),
            page: Some(1),
            animate_turns: Some(false),
            ..ReadingProps::default()
        };
        reading.set_props(props);
        assert_eq!(reading.page, 1);
        assert!(!reading.needs_animation_frame());
        assert!(dispatch(&mut reading, &next));
        assert_eq!(reading.page, 2);
        assert!(!reading.needs_animation_frame());
    }

    #[test]
    fn a_turn_requests_frames_until_the_page_lands() {
        let (mut reading, _) = reader(&long_text(), None);
        lay_out(&mut reading, 480.0, 320.0).expect("the page lays out");
        assert!(reading.turn.is_none(), "a page at rest does not move");
        assert!(dispatch(
            &mut reading,
            &tilo_ui_base::synthetic_input::named_key(NamedKey::ArrowRight)
        ));
        assert!(reading.turn.is_some(), "the page it left is in motion");
        assert!(
            reading.needs_animation_frame(),
            "a turn asks for the frames it moves on"
        );
    }

    #[test]
    fn the_page_says_its_words_to_assistive_technology() {
        let (mut reading, _) = reader("A passage read aloud.", None);
        lay_out(&mut reading, 480.0, 320.0).expect("the page lays out");
        let node = reading.accessibility().expect("a page reads as a document");
        assert_eq!(node.role, tilo_ui_base::a11y::Role::Document);
        assert!(
            node.name
                .unwrap_or_default()
                .contains("A passage read aloud."),
            "the page's words are its name"
        );
        assert_eq!(
            node.children.len(),
            1,
            "the page reads a line per paragraph"
        );
        assert_eq!(
            node.children[0].role,
            tilo_ui_base::a11y::Role::Paragraph,
            "each line is a paragraph a reader meets"
        );
    }

    #[test]
    fn each_block_the_page_shows_stands_where_it_is_drawn() {
        let mut page = Reading::from_props(
            "r",
            ReadingProps {
                value: Some(RichText {
                    blocks: vec![
                        WireBlock {
                            kind: "paragraph".to_owned(),
                            text: "A passage read aloud.".to_owned(),
                            ..WireBlock::default()
                        },
                        WireBlock {
                            kind: "paragraph".to_owned(),
                            text: "Another line under it.".to_owned(),
                            ..WireBlock::default()
                        },
                    ],
                    styles: Default::default(),
                    embeds: Vec::new(),
                }),
                ..ReadingProps::default()
            },
        );
        lay_out(&mut page, 480.0, 320.0).expect("the page lays out");
        let first = page
            .synthetic_accessibility_rect(&[0])
            .expect("the first block stands somewhere");
        let second = page
            .synthetic_accessibility_rect(&[1])
            .expect("the second block stands somewhere");
        assert!(
            first.y0 >= page.rect.y0 && first.y1 <= page.rect.y1,
            "a block stands on the page it is set on: {first:?} in {:?}",
            page.rect
        );
        assert!(
            second.y0 >= first.y1,
            "the blocks come in the order the page sets them: {first:?}, {second:?}"
        );
        assert!(
            page.synthetic_accessibility_rect(&[2]).is_none(),
            "a block the page does not show stands nowhere"
        );
    }

    #[test]
    fn a_heading_reads_as_one_to_assistive_technology() {
        let mut heading = WireBlock {
            kind: "heading".to_owned(),
            text: "Chapter Five".to_owned(),
            ..WireBlock::default()
        };
        heading
            .attrs
            .insert("level".to_owned(), tilo_ui_graph::rich::Attr::Int(2));
        let mut reading = Reading::from_props(
            "r",
            ReadingProps {
                value: Some(RichText {
                    blocks: vec![
                        heading,
                        WireBlock {
                            kind: "paragraph".to_owned(),
                            text: "The words after it.".to_owned(),
                            ..WireBlock::default()
                        },
                    ],
                    styles: Default::default(),
                    embeds: Vec::new(),
                }),
                ..ReadingProps::default()
            },
        );
        lay_out(&mut reading, 480.0, 320.0).expect("the page lays out");
        let node = reading.accessibility().expect("a page reads as a document");
        assert_eq!(node.children.len(), 2);
        for index in 0..2 {
            let rect = reading
                .synthetic_accessibility_rect(&[index])
                .expect("visible text");
            assert!(
                reading
                    .word_at((rect.x0 + 4.0, rect.center().y).into())
                    .is_some()
            );
        }
        assert_eq!(
            node.children[0].role,
            tilo_ui_base::a11y::Role::Heading { level: 2 },
            "a heading reads as a heading, at its level"
        );
        assert_eq!(node.children[1].role, tilo_ui_base::a11y::Role::Paragraph);
    }

    #[test]
    fn a_selection_crosses_blocks_as_bands() {
        let mut rich = RichText {
            blocks: vec![
                WireBlock {
                    kind: "paragraph".to_owned(),
                    text: "The first block's words".to_owned(),
                    ..WireBlock::default()
                },
                WireBlock {
                    kind: "paragraph".to_owned(),
                    text: "The middle block".to_owned(),
                    ..WireBlock::default()
                },
                WireBlock {
                    kind: "paragraph".to_owned(),
                    text: "The last block's words".to_owned(),
                    ..WireBlock::default()
                },
            ],
            styles: Default::default(),
            embeds: Vec::new(),
        };
        rich.blocks[2].kind = "paragraph".to_owned();
        let mut reading = Reading::from_props(
            "r",
            ReadingProps {
                value: Some(rich),
                ..ReadingProps::default()
            },
        );
        lay_out(&mut reading, 480.0, 320.0).expect("the page lays out");
        let passage = reading.passage(
            Band {
                block: 0,
                start: 4,
                end: 9,
            },
            Band {
                block: 2,
                start: 4,
                end: 9,
            },
        );
        assert_eq!(passage.len(), 3, "a band for each block it crosses");
        assert_eq!(
            passage[0],
            Band {
                block: 0,
                start: 4,
                end: "The first block's words".chars().count()
            }
        );
        assert_eq!(
            passage[1],
            Band {
                block: 1,
                start: 0,
                end: "The middle block".chars().count()
            }
        );
        assert_eq!(
            passage[2],
            Band {
                block: 2,
                start: 0,
                end: 9
            }
        );
    }

    #[test]
    fn a_mode_reads_from_its_name() {
        assert_eq!(ReadingMode::from_name("two_up"), ReadingMode::TwoUp);
        assert_eq!(
            ReadingMode::from_name("continuous"),
            ReadingMode::Continuous
        );
        assert_eq!(ReadingMode::from_name("paged"), ReadingMode::Paged);
        assert_eq!(ReadingMode::from_name("elsewhere"), ReadingMode::Paged);
    }
}
