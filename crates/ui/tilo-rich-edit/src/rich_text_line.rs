//! A single editable line of text wrapping a local-mode [`TextInput`], the leaf cell of a block
//! editor.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use tilo_sort::CompactSort as _;
use tilo_ui_base::{widget::AppModel, widget::ModelPath};
use ui::widget::document_line::DocumentLine as _;

use automerge::{AutoCommit, ObjId, ReadDoc, ScalarValue};
use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use tilo_ui_base::{richtext::RichSpan, richtext::inline_emoji};
use ui::color_compat::ColorCompat;
use ui::widget::document_line::SingleLineAttributes;
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;
use tilo_ui_controls::widget::TextInput;
use tilo_ui_controls::widget::code_editor::TokenKind;
use tilo_ui_input_widgets::markdown_input;
use ui::widget::marks::{self, Mark, MarkSegment, MarkSpan, PageId};

/// A stored run size is in points, the unit every document codec writes; the
/// toolkit draws in logical pixels at 96 dpi.
const POINTS_TO_PIXELS: f32 = 96.0 / 72.0;

/// A presentation-only syntax colour over a byte range of the line, painted
/// from the theme's [`SyntaxPalette`](tilo_ui_base::tokens::SyntaxPalette) and never
/// written to the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransientColorSpan {
    pub range: std::ops::Range<usize>,
    pub kind: TokenKind,
}

/// Emitted when a key would carry the edit out of the line itself; the
/// parent (a `BlockEditor`) drains these via [`RichTextLine::take_signal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineSignal {
    /// Parent splits the line at `split_at`, drops the suffix into a new
    /// block, and re-focuses.
    Enter {
        split_at: usize,
    },
    /// Same as `Enter`, but the new block is flagged a soft-break
    /// continuation (no top spacing, reads as one paragraph).
    SoftNewline {
        split_at: usize,
    },
    /// Caret was at byte 0 with no selection; parent decides whether to
    /// merge with the previous block, delete an empty block, or no-op.
    BackspaceAtStart,
    ArrowUp,
    ArrowDown,
    /// Ctrl+Shift+Up: parent extends the selection up across the block
    /// boundary from `caret`, instead of moving focus.
    SelectBlockUp {
        caret: usize,
    },
    /// Mirror of `SelectBlockUp` extending down.
    SelectBlockDown {
        caret: usize,
    },
    /// User typed `[[`; parent opens a
    /// [`LinkPopover`](tilo_ui::widget::LinkPopover) anchored at `open_at`.
    LinkOpen {
        open_at: usize,
    },
}

#[cfg(test)]
thread_local! {
    /// Lines painted and lines drawn again by moving what they drew, and the
    /// words of each line painted, for the tests that pin a scroll frame's
    /// work.
    static FACE_WORK: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    static PAINTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(crate) fn take_face_work() -> (usize, usize) {
    FACE_WORK.with(std::cell::Cell::take)
}

#[cfg(test)]
pub(crate) fn take_painted_lines() -> Vec<String> {
    PAINTED.with(|painted| std::mem::take(&mut *painted.borrow_mut()))
}

#[cfg(test)]
fn note_face_work(painted: Option<&str>) {
    FACE_WORK.with(|work| {
        let (paints, moves) = work.get();
        work.set(match painted {
            Some(_) => (paints.saturating_add(1), moves),
            None => (paints, moves.saturating_add(1)),
        });
    });
    if let Some(text) = painted {
        PAINTED.with(|lines| lines.borrow_mut().push(text.to_owned()));
    }
}

#[cfg(not(test))]
fn note_face_work(_painted: Option<&str>) {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ImagePreview {
    #[default]
    Absent,
    Present {
        dimensions: Option<(u32, u32)>,
        editing: bool,
        /// The tallest the preview may be, in logical pixels: a share of the
        /// host's visible height, so a tall picture never fills the editor.
        max_height: Option<u32>,
        /// The width the person sized the picture to, in logical pixels at
        /// 1× text; `None` fills the column.
        width: Option<u32>,
    },
}

impl ImagePreview {
    fn is_present(self) -> bool {
        matches!(self, Self::Present { .. })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct StackMeasure {
    pub(super) width: f32,
    /// The float bands the height was measured beside: a line narrows in the same width beside a
    /// picture, so a height measured beside one is not the height beside none.
    bands: tilo_ui_base::text_render::RowBands,
    pub(super) height: f32,
}

/// How many widths one line keeps its height for: the width the host solved and the ones it
/// probes for an intrinsic size.
const STACKED_WIDTHS: usize = 4;

/// The width a wrapped line is measured at when no definite one is given: the theme's reading
/// measure. A line measured narrower than one glyph fits wraps each character onto a row of its
/// own, which for prose is thousands of rows laid out and dropped for a width nothing is ever
/// shown at; the width a line assumes is where such a query is answered instead.
fn assumed_line_width(theme: &Theme) -> f32 {
    theme.tokens.metrics.reading_measure
}

fn default_measurement_theme() -> Arc<Theme> {
    static DEFAULT: LazyLock<Arc<Theme>> = LazyLock::new(|| Arc::new(Theme::dark()));
    Arc::clone(&DEFAULT)
}

#[derive(Default)]
struct RichTextDirty {
    marks: bool,
    styled_layout: bool,
}

/// What a line's drawing was made of: the words it shows, the marks over them, the paint-only
/// colours a fenced run adds, the box it was painted in, and the theme roles it painted with.
#[derive(Clone, PartialEq)]
struct LineFace {
    text: String,
    marks: Vec<MarkSpan>,
    colors: Vec<TransientColorSpan>,
    width: u64,
    height: u64,
    theme: LineFaceTheme,
}

/// The theme roles a line's drawing reads: the inks, a marked run's ground, the caret and the
/// selection, the palette a fence's colours are resolved from, and the scale and motion it
/// paints at.
#[derive(Clone, PartialEq)]
struct LineFaceTheme {
    text_primary: vello::peniko::Color,
    text_dim: vello::peniko::Color,
    text_tertiary: vello::peniko::Color,
    danger: vello::peniko::Color,
    selection: vello::peniko::Color,
    accent_ink: vello::peniko::Color,
    raised: vello::peniko::Color,
    content: vello::peniko::Color,
    syntax: tilo_ui_base::tokens::SyntaxPalette,
    radius: f32,
    caret_width: f64,
    text_scale: f32,
    reduce_motion: bool,
}

impl LineFaceTheme {
    fn of(theme: &Theme) -> Self {
        let colors = &theme.tokens.colors;
        Self {
            text_primary: colors.text_primary,
            text_dim: colors.text_dim,
            text_tertiary: colors.text_tertiary,
            danger: colors.semantic.danger,
            selection: colors.intent.selection_tint,
            accent_ink: colors.intent.accent_ink,
            raised: colors.surfaces.raised,
            content: colors.surfaces.content,
            syntax: theme.tokens.syntax.clone(),
            radius: theme.tokens.radii.control,
            caret_width: theme.caret_width,
            text_scale: theme.text_scale,
            reduce_motion: theme.reduce_motion,
        }
    }
}

/// How the words of a paragraph set in a named style read where their own marks say nothing:
/// the face, size in points, weight, slant and ink its style sets. A run's own look wins.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RunLook {
    pub family: Option<tilo_ui_base::richtext::FontFamily>,
    pub size: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub color: Option<[u8; 3]>,
}

#[tilo_ui_base::component::not_a_component(
    part,
    "the line `ui.RichTextLine` edits its bound text in"
)]
pub struct RichTextLine {
    inner: TextInput,
    /// At most one signal in flight per frame; new signals overwrite the slot.
    signal: Option<LineSignal>,
    /// The line's 1× type size: its role's, or a document editor's own
    /// (a heading block under the page zoom).
    font_size: f32,
    // The paragraph's own multiplier is separate from the line height
    // used to shape wrapped prose. The block already allows for leading.
    paragraph_spacing: f32,
    wrap: bool,
    /// The rows sit as close as a document's prose (see
    /// [`Self::set_compact_wrapped`]).
    compact_wrapped: bool,
    inline_formatting: bool,
    /// Shared by every line of one editor: the editor hands out one `Arc`
    /// per theme, so preparing an unchanged theme is a pointer comparison.
    measurement_theme: Arc<Theme>,
    /// The heights stacking hosts measured, newest first, one per width: valid while the line
    /// reports no pending measurement.
    stack_measures: Vec<StackMeasure>,
    layout_inset: f32,
    /// The width the line's text is laid out at, where the box it paints in is narrower than
    /// that: a prefixed line's box starts after the gutter its text column is reserved for, so
    /// its text wraps to the wider column the stack measured and finishes at the box's edge.
    measured_width: Option<f32>,
    /// The bands a floating picture leaves beside the line's rows, in the line's own text space:
    /// rows standing in one wrap to the width it leaves and start past the picture.
    row_bands: tilo_ui_base::text_render::RowBands,
    layout_header_height: f32,
    table_preview: Option<bool>,
    table_source_height: f32,
    image_preview: ImagePreview,
    /// The height a picture's editable source took beside its picture, with the width it was
    /// measured at, newest first: a host measures a line at widths it never applies (a flex
    /// solve probes a child's intrinsic size), and a source measured at one of those is not the
    /// size the source takes at the width the line is applied at, so the picture would start
    /// inside itself.
    image_source: Vec<(f32, f32)>,
    /// Kept sorted by `range.start`.
    marks: Vec<MarkSpan>,
    /// Paint-only semantic colours (for example fenced-code syntax). These
    /// never enter Automerge or the Markdown mark model.
    transient_colors: Vec<TransientColorSpan>,
    /// The look of the named style the line's paragraph is set in, under its own marks.
    run_look: Option<RunLook>,
    /// What the owner derived `transient_colors` from, if it said: an owner that derives them
    /// (a code run's syntax) compares this rather than deriving them again.
    transient_key: Option<u64>,
    /// Formatting-only edits must notify the owning document just like typing.
    dirty: RichTextDirty,
    paint_dirty: bool,
    /// What the last frame drew, appended again while the line holds and
    /// only moves ([`tilo_ui_base::widget::CachedPaint`]).
    face: tilo_ui_base::widget::CachedPaint,
    /// What `face` was drawn from.
    face_key: Option<LineFace>,
    accent_rgb: Option<[u8; 3]>,
    syntax: Option<tilo_ui_base::tokens::SyntaxPalette>,
    /// Drained once `handle_event` observes a text-input edit.
    pending_marks: Vec<Mark>,
    /// Snapshot used to detect splice direction + length so `marks` stays
    /// aligned across user edits.
    prev_text: String,
    /// Cursor position before the most-recent edit; used with `prev_text` to
    /// figure out where the splice landed.
    prev_cursor: usize,
    /// Marks that end at this byte for good: text typed there next does not
    /// continue them (a span closed by its typed markdown delimiter).
    closed: Option<(usize, Vec<Mark>)>,
    /// `(byte_start, byte_end, author_id)` read from the bound Text's marks
    /// during `sync`; drives the authorship highlight in `BlockEditor::draw`.
    author_runs: Vec<(usize, usize, String)>,
    /// The colours mentions are painted in; accent ink when unset.
    mention_paint: Option<marks::MentionPaint>,
    /// The revision of the window's workspace emoji the line's runs were
    /// last built against: when it moves, a `:name:` may have become a
    /// picture or stopped being one.
    emoji_revision: Option<u64>,
    /// A field of its own (a composer) rather than a block editor's line: its keys stay the
    /// field's (Enter, the arrows and Backspace at the start go to the field and the view's key
    /// bindings), and nothing is signalled to a block editor.
    composer: bool,
    /// How its recorded changes are painted: in their own colours, or in the text's ink.
    change_style: ChangeStyle,
}

/// How a recorded change is painted over the words it covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChangeStyle {
    /// An insertion underlined in the accent ink and a deletion struck in the danger one: each
    /// change reads as itself.
    #[default]
    Marked,
    /// The same marks in the text's own ink: underlined where written, struck where removed,
    /// without the change's colour.
    Plain,
}

impl RichTextLine {
    pub fn new() -> Self {
        // Block-editor cells render as document copy, not a form field. `@` is the block
        // editor's own: it writes a mention mark naming the member, which the field's
        // inline completion cannot.
        let mut inner = TextInput::local()
            .with_plain_chrome()
            .with_completion(tilo_ui_controls::widget::TextCompletion::EMOJI);
        inner.set_document_inset(true);
        inner.set_deferred_autocorrection(true);
        Self {
            inner,
            signal: None,
            font_size: tilo_ui_base::tokens::typography::stock().size(TextRole::Body),
            paragraph_spacing: 1.0,
            wrap: false,
            compact_wrapped: false,
            inline_formatting: true,
            measurement_theme: default_measurement_theme(),
            stack_measures: Vec::new(),
            layout_inset: 0.0,
            measured_width: None,
            row_bands: tilo_ui_base::text_render::RowBands::default(),
            layout_header_height: 0.0,
            table_preview: None,
            table_source_height: 0.0,
            image_preview: ImagePreview::Absent,
            image_source: Vec::new(),
            marks: Vec::new(),
            transient_colors: Vec::new(),
            run_look: None,
            transient_key: None,
            dirty: RichTextDirty::default(),
            paint_dirty: true,
            face: tilo_ui_base::widget::CachedPaint::default(),
            face_key: None,
            accent_rgb: None,
            syntax: None,
            pending_marks: Vec::new(),
            prev_text: String::new(),
            prev_cursor: 0,
            closed: None,
            author_runs: Vec::new(),
            mention_paint: None,
            emoji_revision: None,
            composer: false,
            change_style: ChangeStyle::Marked,
        }
    }

    /// The line around `inner`, a field its caller built (a state-bound field, its edits
    /// reported where it was bound).
    #[must_use]
    pub fn from_input(inner: TextInput) -> Self {
        let text = inner.value().to_owned();
        let mut line = Self::new();
        line.inner = inner;
        line.inner.set_document_inset(true);
        line.prev_text.clone_from(&text);
        line.prev_cursor = text.len();
        line
    }

    pub fn set_composer(&mut self, composer: bool) {
        self.paint_dirty = true;
        self.composer = composer;
    }

    /// Paint mentions in the colours `paint` gives each member.
    pub fn set_mention_paint(&mut self, paint: Option<marks::MentionPaint>) {
        self.paint_dirty = true;
        self.mention_paint = paint;
        self.refresh_attributes();
    }

    fn mention_rgb(&self, id: &str) -> (Option<[u8; 3]>, Option<[u8; 3]>) {
        let rgb = |color: vello::peniko::Color| [color.r(), color.g(), color.b()];
        match &self.mention_paint {
            Some(paint) => {
                let colors = paint(id);
                (Some(rgb(colors.ink)), colors.band.map(rgb))
            }
            None => (self.accent_rgb, None),
        }
    }

    #[must_use]
    pub fn with_text(mut self, s: &str) -> Self {
        self.inner = self.inner.with_initial_value(s);
        self.prev_text = s.to_string();
        self.prev_cursor = s.len();
        self
    }

    /// Set the line in `role`: `Body` for interface copy, `Reading` for
    /// long-form text. The default is `Body`.
    #[must_use]
    pub fn with_text_role(mut self, role: TextRole) -> Self {
        self.set_text_role(role);
        self
    }

    /// Change the line's role; its height is measured again.
    pub fn set_text_role(&mut self, role: TextRole) {
        self.paint_dirty = true;
        self.inner.set_text_role(role);
        self.set_size(tilo_ui_base::tokens::typography::stock().size(role));
    }

    /// A document editor's own 1× size for this line (a heading block, the
    /// page zoom).
    #[must_use]
    pub(crate) fn with_size(mut self, size: f32) -> Self {
        self.set_size(size);
        self
    }

    #[must_use]
    pub fn with_mono(mut self) -> Self {
        self.inner.set_mono(true);
        self
    }

    pub fn set_mono(&mut self, mono: bool) {
        self.paint_dirty = true;
        if self.inner.is_mono() != mono {
            self.forget_stack_heights();
        }
        self.inner.set_mono(mono);
    }

    /// Source-code cells retain literal text rather than prose formatting or
    /// note-link shortcuts. Monospace alone does not imply these semantics.
    pub fn set_inline_formatting(&mut self, enabled: bool) {
        self.paint_dirty = true;
        if self.inline_formatting != enabled {
            self.dirty.styled_layout = true;
            self.forget_stack_heights();
        }
        self.inline_formatting = enabled;
        self.inner.set_compact_multiline(!enabled);
        if !enabled {
            self.pending_marks.clear();
        }
    }

    pub fn inline_formatting(&self) -> bool {
        self.inline_formatting
    }

    /// Whether the caret types into inline code: inside a code span, at its
    /// end (where the document extends the span over what is typed), or
    /// with code set for the text typed next.
    pub fn caret_in_code(&self) -> bool {
        let caret = self.inner.cursor_pos();
        self.inline_formatting
            && (self
                .pending_marks
                .iter()
                .any(|mark| matches!(mark, Mark::Code))
                || self.marks.iter().any(|span| {
                    matches!(span.mark, Mark::Code)
                        && span.range.start < caret
                        && caret <= span.range.end
                }))
    }

    fn closes_inline_code(&self, event: &WindowEvent) -> bool {
        let typed = match event {
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        state: ElementState::Pressed,
                        text: Some(text),
                        ..
                    },
                ..
            } => text.as_str(),
            WindowEvent::Ime(winit::event::Ime::Commit(text)) => text.as_str(),
            _ => return false,
        };
        if !self.inline_formatting || !typed.ends_with('`') {
            return false;
        }
        let text = self.inner.value();
        text.get(..self.inner.cursor_pos().min(text.len()))
            .and_then(|head| markdown_input::detect_inline(&format!("{head}{typed}")))
            .is_some_and(|found| found.kind == markdown_input::InlineKind::Code)
    }

    /// A host that prepares its lines every layout says these repeatedly;
    /// each one redraws the line only where it says something new.
    pub fn set_wrap(&mut self, wrap: bool) {
        if self.wrap != wrap {
            self.paint_dirty = true;
            self.forget_stack_heights();
            self.wrap = wrap;
        }
        self.inner.set_multiline(wrap);
    }

    pub(super) fn set_compact_wrapped(&mut self, compact: bool) {
        if self.compact_wrapped != compact {
            self.paint_dirty = true;
            self.compact_wrapped = compact;
        }
        self.inner.set_compact_multiline(compact);
    }

    pub(super) fn set_layout_inset(&mut self, inset: f32) {
        if self.layout_inset.to_bits() != inset.to_bits() {
            self.paint_dirty = true;
            self.forget_stack_heights();
            self.layout_inset = inset;
        }
    }

    pub(super) fn set_layout_header_height(&mut self, height: f32) {
        if self.layout_header_height.to_bits() != height.to_bits() {
            self.paint_dirty = true;
            self.forget_stack_heights();
            self.layout_header_height = height;
        }
    }

    pub(super) fn set_table_preview(&mut self, visual: Option<bool>) {
        if self.table_preview != visual {
            self.paint_dirty = true;
            self.forget_stack_heights();
            self.table_preview = visual;
        }
    }

    pub(super) fn table_source_height(&self) -> f32 {
        self.table_source_height
    }

    pub(super) fn set_image_preview(&mut self, preview: ImagePreview) {
        self.paint_dirty = true;
        if self.image_preview != preview {
            self.forget_stack_heights();
        }
        self.image_preview = preview;
    }

    /// The height the picture's editable source takes at `width`, the width the line is applied
    /// at: the measurement made there, else the newest one made.
    pub(super) fn image_source_height_at(&self, width: f64) -> f32 {
        let width = tilo_ui_base::num::f32_of_f64(width);
        self.image_source
            .iter()
            .find(|(measured, _)| (measured - width).abs() < 0.5)
            .or_else(|| self.image_source.first())
            .map_or(0.0, |(_, height)| *height)
    }

    pub fn value(&self) -> &str {
        self.inner.value()
    }

    /// Used by `BlockEditor` to back each block with the per-block `Text` at
    /// `pages[id].blocks[i].text`.
    pub fn bind_text(&mut self, obj: ObjId) {
        self.paint_dirty = true;
        self.inner.bind_text(obj);
    }

    pub(super) fn adopt_bound_text(&mut self, state: &AutoCommit) -> Result<(), String> {
        self.paint_dirty = true;
        self.inner.adopt_bound_text(state)?;
        self.align_bound_projection(state);
        self.refresh_attributes();
        Ok(())
    }

    fn align_bound_projection(&mut self, state: &AutoCommit) {
        self.prev_text = self.inner.value().to_string();
        self.prev_cursor = self.inner.cursor_pos();

        // Marks are char-indexed; convert to byte ranges for the line's geometry.
        self.author_runs.clear();
        if let Some(obj) = self.inner.bound_obj().cloned() {
            let text = self.inner.value().to_string();
            if let Ok(marks) = state.marks(&obj) {
                for m in marks {
                    if m.name.as_str() != tilo_resource::text::AUTHOR_MARK {
                        continue;
                    }
                    let ScalarValue::Str(author) = &m.value else {
                        continue;
                    };
                    let bs = char_to_byte(&text, m.start);
                    let be = char_to_byte(&text, m.end);
                    if be > bs {
                        self.author_runs.push((bs, be, author.to_string()));
                    }
                }
            }
        }
    }

    pub fn bound_obj(&self) -> Option<ObjId> {
        self.inner.bound_obj().cloned()
    }

    pub fn set_local_author(&mut self, author: Option<tilo_ui_base::permissions::MemberId>) {
        self.paint_dirty = true;
        self.inner.set_local_author(author);
    }

    pub fn set_align(&mut self, align: tilo_ui_base::richtext::TextAlign) {
        self.paint_dirty = true;
        self.inner.set_align(align);
    }

    pub fn align(&self) -> tilo_ui_base::richtext::TextAlign {
        self.inner.align()
    }

    pub fn author_runs(&self) -> &[(usize, usize, String)] {
        &self.author_runs
    }

    /// Show who wrote which run of an unbound line: byte ranges and the
    /// writer's id, as the model owning the text records them.
    pub fn set_author_runs(&mut self, runs: Vec<(usize, usize, String)>) {
        self.paint_dirty = true;
        self.author_runs = runs;
    }

    pub fn set_text(&mut self, s: &str) {
        self.follow_text(s);
        self.set_cursor_pos(s.len());
    }

    /// Follow an incoming edit, keeping the selection the inner field mapped
    /// through the change. Explicit replacements still put the caret last.
    pub(super) fn follow_text(&mut self, s: &str) {
        self.paint_dirty = true;
        self.closed = None;
        self.inner.set_text(s);
        self.dirty.styled_layout |= !self.marks.is_empty();
        self.marks.clear();
        self.dirty.marks = false;
        self.pending_marks.clear();
        self.prev_text = s.to_string();
        self.prev_cursor = self.inner.cursor_pos();
        self.refresh_attributes();
    }

    pub fn take_dirty(&mut self) -> Option<String> {
        let text = self.inner.take_dirty();
        if std::mem::take(&mut self.dirty.marks) {
            Some(text.unwrap_or_else(|| self.inner.value().to_owned()))
        } else {
            text
        }
    }

    pub fn is_focused(&self) -> bool {
        self.inner.is_focused()
    }

    /// Whether the underlying input currently refuses editing.
    pub fn is_disabled(&self) -> bool {
        self.inner.is_disabled()
    }

    pub fn set_focus(&mut self, focused: bool) {
        self.paint_dirty = true;
        self.inner.set_focus(focused);
    }

    pub fn cursor_at_start(&self) -> bool {
        self.inner.cursor_pos() == 0
    }

    pub fn cursor_at_end(&self) -> bool {
        self.inner.cursor_pos() == self.inner.value().len()
    }

    pub fn cursor_pos(&self) -> usize {
        self.inner.cursor_pos()
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        self.inner.selection_range_public()
    }

    pub fn set_cursor_pos(&mut self, pos: usize) {
        self.paint_dirty = true;
        self.inner.set_cursor_pos(pos);
        self.prev_cursor = self.inner.cursor_pos();
    }

    pub fn take_signal(&mut self) -> Option<LineSignal> {
        self.signal.take()
    }

    /// `BlockEditor` owns its children's rects and lays them out manually
    /// rather than via taffy nesting.
    pub fn apply_layout_external(&mut self, rect: Rect) {
        self.measured_width = None;
        self.inner.apply_layout_external(rect);
    }

    /// [`Self::apply_layout_external`] for a box laid out narrower than the width the line's
    /// text is measured at: a prefixed line's box starts after its gutter, so its text wraps to
    /// the column the stack measured at `measured_width` and ends on the box's trailing edge.
    pub fn apply_layout_external_measured(&mut self, rect: Rect, measured_width: f32) {
        self.measured_width = Some(measured_width);
        self.inner.apply_layout_external(rect);
    }

    /// A document editor's own 1× size; its height is measured again.
    pub(crate) fn set_size(&mut self, size: f32) {
        if self.font_size.to_bits() != size.to_bits() {
            self.paint_dirty = true;
            self.forget_stack_heights();
            self.font_size = size;
            self.inner.set_base_size(size);
        }
    }

    pub fn marks(&self) -> &[MarkSpan] {
        &self.marks
    }

    /// What the line's accessibility node is built from besides its text:
    /// [`TextInput::accessibility_state`].
    pub(crate) fn accessibility_state(&self) -> ui::widget::document_line::TextAccessibilityState {
        self.inner.accessibility_state()
    }

    pub fn set_marks(&mut self, mut marks: Vec<MarkSpan>) {
        self.paint_dirty = true;
        marks.compact_sort_by_key(|s| s.range.start);
        self.dirty.styled_layout |= self.marks != marks;
        self.marks = marks;
    }

    /// Set the look of the named style the paragraph is set in ([`RunLook`]).
    pub fn set_run_look(&mut self, look: Option<RunLook>) {
        if self.run_look == look {
            return;
        }
        self.run_look = look;
        self.paint_dirty = true;
        self.dirty.styled_layout = true;
    }

    /// The look of the named style the paragraph is set in, where it is set in one.
    #[must_use]
    pub fn run_look(&self) -> Option<RunLook> {
        self.run_look
    }

    pub fn set_transient_colors(&mut self, colors: Vec<TransientColorSpan>) {
        self.paint_dirty |= self.transient_key.is_some() || self.transient_colors != colors;
        self.transient_key = None;
        self.replace_transient_colors(colors);
    }

    /// [`Self::set_transient_colors`], remembering `key` as what they were
    /// derived from; [`Self::transient_colors_key`] returns it until the
    /// colours are set again.
    pub fn set_keyed_transient_colors(&mut self, key: u64, colors: Vec<TransientColorSpan>) {
        self.paint_dirty |= self.transient_key != Some(key) || self.transient_colors != colors;
        self.transient_key = Some(key);
        self.replace_transient_colors(colors);
    }

    pub fn transient_colors_key(&self) -> Option<u64> {
        self.transient_key
    }

    fn replace_transient_colors(&mut self, colors: Vec<TransientColorSpan>) {
        if self.transient_colors == colors {
            return;
        }
        self.paint_dirty = true;
        self.dirty.styled_layout = true;
        self.transient_colors = colors;
        self.refresh_attributes();
    }

    #[doc(hidden)]
    pub fn transient_colors(&self) -> &[TransientColorSpan] {
        &self.transient_colors
    }

    pub fn has_pending_autocorrection(&self) -> bool {
        self.inner.has_pending_autocorrection()
    }

    /// Make the correction the last typed word boundary left pending (see
    /// [`TextInput::apply_pending_autocorrection`]), carrying the marks over
    /// it as typing does.
    pub fn apply_pending_autocorrection(&mut self) -> bool {
        self.paint_dirty = true;
        if !self.inner.apply_pending_autocorrection() {
            return false;
        }
        self.update_after_edit();
        true
    }

    /// Surround the selection without replacing the rich text inside it.
    pub(crate) fn surround(&mut self, before: &str, after: &str) {
        let at = self.cursor_pos();
        let (start, end) = self.selection_range().unwrap_or((at, at));
        for (pos, text) in [(end, after), (start, before)] {
            if !text.is_empty() {
                self.set_cursor_pos(pos);
                self.inner.insert_at_cursor(text);
                self.update_after_edit();
            }
        }
        self.inner
            .set_selection(start + before.len(), end + before.len());
        self.prev_cursor = self.inner.cursor_pos();
    }

    fn update_after_edit(&mut self) {
        self.paint_dirty = true;
        let new_text = self.inner.value().to_string();
        if new_text != self.prev_text {
            self.reconcile_marks_after_edit(&new_text);
            self.prev_text = new_text;
            self.refresh_attributes();
        }
        self.prev_cursor = self.inner.cursor_pos();
    }

    /// Text typed next at byte `at` does not continue `marks`, though a
    /// span of each ends there: the person ended them on purpose. Moving
    /// the caret or editing elsewhere forgets this.
    pub fn close_marks_at(&mut self, at: usize, marks: Vec<Mark>) {
        self.paint_dirty = true;
        self.closed = Some((at, marks));
    }

    pub fn add_mark(&mut self, span: MarkSpan) {
        self.paint_dirty = true;
        self.marks.push(span);
        self.marks.compact_sort_by_key(|s| s.range.start);
        self.dirty.styled_layout = true;
    }

    pub fn pending_marks(&self) -> &[Mark] {
        &self.pending_marks
    }

    /// With no active selection, pushes the mark onto the pending list so
    /// the next typed character inherits it.
    pub fn toggle_mark(&mut self, mark: Mark) {
        self.paint_dirty = true;
        if !self.inline_formatting {
            return;
        }
        if let Some((s, e)) = self.inner.selection_range_public() {
            marks::toggle_mark_range(&mut self.marks, s..e, mark);
            self.dirty.marks = true;
            self.dirty.styled_layout = true;
        } else if let Some(idx) = self.pending_marks.iter().position(|m| m.same_kind(&mark)) {
            self.pending_marks.remove(idx);
        } else {
            self.pending_marks.push(mark);
        }
    }

    /// Set the run's own look — its colour, size, face or baseline shift — over the
    /// selection, replacing whatever that kind was there; at a caret, it is the look the
    /// text typed next takes. A raised or lowered stretch toggles back to plain text when
    /// it is asked for again.
    pub fn set_look_mark(&mut self, mark: Mark) {
        self.paint_dirty = true;
        if !self.inline_formatting {
            return;
        }
        if let Some((s, e)) = self.inner.selection_range_public() {
            let range = s..e;
            let mut spans = self.marks.clone();
            let already = marks::range_covered_by(&spans, &range, &mark);
            marks::remove_mark_from_range(&mut spans, range.clone(), &mark);
            let raised = matches!(mark, Mark::Superscript | Mark::Subscript);
            if !(already && raised) {
                marks::add_mark_to_range(&mut spans, range, mark);
            }
            self.set_marks(spans);
            self.dirty.marks = true;
            self.dirty.styled_layout = true;
        } else {
            let already = self.pending_marks.contains(&mark);
            self.pending_marks
                .retain(|pending| !pending.same_kind(&mark));
            let raised = matches!(mark, Mark::Superscript | Mark::Subscript);
            if !(already && raised) {
                self.pending_marks.push(mark);
            }
        }
    }

    /// Set the line's text flush with its rect's edge: a read-only body that lines up with
    /// what stands beside it. Given before the line is laid out.
    pub(crate) fn set_flush(&mut self) {
        self.paint_dirty = true;
        self.inner.set_document_inset(false);
    }

    /// How far the line's text starts inside its rect: the text field's
    /// own horizontal inset (none for the editor's plain lines).
    pub fn text_inset(&self, theme: &Theme) -> f64 {
        self.inner.text_inset_x(theme)
    }

    /// The first visual row's band, `(top, height)`, where a block's
    /// prefix (a bullet, an ordinal, a checkbox) sits.
    pub(super) fn first_row_band(&self) -> (f64, f64) {
        self.inner.first_row_band()
    }

    pub(super) fn line_style(&self, text_scale: f32) -> tilo_ui_base::text_render::TextStyle {
        self.inner.line_style(text_scale)
    }

    pub fn caret_rect(&self, theme: &Theme, byte: usize) -> Rect {
        self.inner.caret_rect(theme, byte)
    }

    pub fn selection_rect(&self, theme: &Theme, start: usize, end: usize) -> Rect {
        self.inner.selection_rect(theme, start, end)
    }

    /// The byte whose caret stop is nearest `x`, from the shaped caret stops.
    pub fn byte_for_pixel_x(&self, _theme: &Theme, x: f64) -> usize {
        self.inner
            .byte_at_point(Point::new(x, self.inner.get_rect().center().y))
    }

    #[doc(hidden)]
    pub fn inner_mut(&mut self) -> &mut TextInput {
        &mut self.inner
    }

    /// For `BlockEditor`'s cross-block drag coordinator, to check drag state without `&mut self`.
    #[doc(hidden)]
    pub fn inner(&self) -> &TextInput {
        &self.inner
    }

    /// What the last draw painted outside the line's rect
    /// ([`TextInput::overhang`]).
    #[must_use]
    pub fn overhang(&self) -> Option<Rect> {
        self.inner.overhang()
    }

    fn refresh_attributes(&mut self) {
        let text = self.inner.value();
        // Ignore malformed mark endpoints while still retaining every UTF-8
        // byte in the complete run list.
        let marks: Vec<_> = self
            .marks
            .iter()
            .filter(|mark| {
                mark.range.start < mark.range.end
                    && mark.range.end <= text.len()
                    && text.is_char_boundary(mark.range.start)
                    && text.is_char_boundary(mark.range.end)
            })
            .cloned()
            .collect();
        let mut attributes = SingleLineAttributes::default();
        for segment in marks::segments_for(text.len(), &marks) {
            let range = (segment.range.start, segment.range.end);
            let mut boundaries = vec![segment.range.start, segment.range.end];
            for color in &self.transient_colors {
                for boundary in [color.range.start, color.range.end] {
                    if segment.range.contains(&boundary) && text.is_char_boundary(boundary) {
                        boundaries.push(boundary);
                    }
                }
            }
            boundaries.compact_sort();
            boundaries.dedup();
            for endpoints in boundaries.windows(2) {
                let &[start, end] = endpoints else { continue };
                let Some(slice) = text.get(start..end) else {
                    continue;
                };
                let syntax = self
                    .transient_colors
                    .iter()
                    .rev()
                    .find(|color| color.range.start <= start && color.range.end >= end)
                    .and_then(|color| {
                        let rgb = self.syntax.as_ref()?.color(color.kind);
                        Some([rgb.r(), rgb.g(), rgb.b()])
                    });
                let (mention_ink, mention_band) = segment
                    .mention
                    .as_deref()
                    .map_or((None, None), |id| self.mention_rgb(id));
                let color = if mention_ink.is_some() {
                    mention_ink
                } else if segment.code || segment.link.is_some() || segment.external_link {
                    self.accent_rgb
                } else {
                    syntax
                };
                let mut span = RichSpan::new(slice)
                    .bold(segment.bold || segment.mention.is_some())
                    .italic(segment.italic)
                    .color(color)
                    .pill(mention_band.is_some())
                    .background(mention_band);
                span.kind = mark_kind(&segment);
                if segment.code || !self.inline_formatting || !slice.contains(':') {
                    attributes.spans.push(span);
                } else {
                    attributes
                        .spans
                        .extend(inline_emoji::split_spans_in_window(vec![span]));
                }
            }
            if segment.underline {
                attributes.underlines.push(range);
            }
            if segment.strikethrough {
                attributes.strikes.push(range);
            }
            if segment.code {
                attributes.chips.push(range);
            }
            if (segment.link.is_some() || segment.external_link) && !segment.underline {
                attributes.links.push(range);
            }
        }
        self.inner.set_single_line_attributes(attributes);
    }

    fn prepare_attributes(&mut self, theme: &Theme) {
        let color = theme.tokens.colors.text_primary;
        self.accent_rgb = Some([color.r(), color.g(), color.b()]);
        self.syntax = Some(theme.tokens.syntax.clone());
        self.refresh_attributes();
    }

    /// Ctrl/Super + b/i/e/u toggles the corresponding mark. Returns `true`
    /// when `c` matched one of the shortcuts (case-insensitively).
    fn handle_mark_shortcut(&mut self, c: &str) -> bool {
        match c.to_lowercase().as_str() {
            "b" => self.toggle_mark(Mark::Bold),
            "i" => self.toggle_mark(Mark::Italic),
            "e" => self.toggle_mark(Mark::Code),
            "u" => self.toggle_mark(Mark::Underline),
            _ => return false,
        }
        true
    }

    /// Reconciles `marks`/`pending_marks` against a text edit (diffed
    /// against `prev_text`, which the caller updates afterward), and emits
    /// `LinkOpen` when the edit just typed a `[[` at the caret.
    fn reconcile_marks_after_edit(&mut self, new_text: &str) {
        self.paint_dirty = true;
        let (at, inserted, removed) = diff_splice(&self.prev_text, new_text);
        marks::carry_through_edit(&mut self.marks, at, inserted, removed);
        if let Some((closed_at, closed)) = self.closed.take()
            && closed_at == at
            && inserted > 0
        {
            for mark in &closed {
                marks::remove_mark_from_range(
                    &mut self.marks,
                    at..at.saturating_add(inserted),
                    mark,
                );
            }
        }

        if inserted > 0 && !self.pending_marks.is_empty() {
            let range = at..at.saturating_add(inserted);
            let pending = std::mem::take(&mut self.pending_marks);
            for m in pending {
                marks::add_mark_to_range(&mut self.marks, range.clone(), m);
            }
        }

        let caret = self.inner.cursor_pos();
        if self.inline_formatting
            && inserted > 0
            && let Some(prefix) = new_text.as_bytes().get(..caret)
            && prefix.ends_with(b"[[")
            && let Some(open_at) = caret.checked_sub(2)
        {
            self.signal = Some(LineSignal::LinkOpen { open_at });
        }
    }

    /// Give the input attributed text before it measures or paints. Overpainting plain glyphs
    /// cannot preserve wrapping or pointer/caret geometry.
    fn sync_wrapped_spans(&mut self, theme: &Theme) {
        if self.wrap && !self.inline_formatting && !self.transient_colors.is_empty() {
            let text = self.value();
            let mut boundaries = vec![0, text.len()];
            for color in &self.transient_colors {
                for boundary in [color.range.start, color.range.end] {
                    if text.is_char_boundary(boundary) {
                        boundaries.push(boundary);
                    }
                }
            }
            boundaries.compact_sort();
            boundaries.dedup();
            let spans = boundaries
                .windows(2)
                .filter_map(|range| {
                    let &[start, end] = range else {
                        return None;
                    };
                    let mut span = tilo_ui_base::richtext::RichSpan::new(text.get(start..end)?);
                    if self.inner.is_mono() {
                        span.family = Some(tilo_ui_base::richtext::FontFamily::Mono);
                    }
                    if let Some(color) = self
                        .transient_colors
                        .iter()
                        .rev()
                        .find(|color| color.range.contains(&start))
                    {
                        let color = transient_color(theme, color.kind);
                        span.color = Some([color.r(), color.g(), color.b()]);
                    }
                    Some(span)
                })
                .collect();
            self.paint_dirty |= self.inner.set_rich_spans(Some(spans));
            return;
        }
        let emoji = window_emoji_revision();
        self.paint_dirty |= self.emoji_revision != emoji;
        self.emoji_revision = emoji;
        if !self.wrap || !self.inline_formatting {
            self.paint_dirty |= self.inner.set_rich_spans(None);
            return;
        }
        if self.marks.is_empty() && self.run_look.is_none() {
            let text = self.value();
            let spans = inline_emoji::writes_window_emoji(text)
                .then(|| inline_emoji::split_spans_in_window(vec![RichSpan::new(text)]));
            self.paint_dirty |= self.inner.set_rich_spans(spans);
            return;
        }
        let text = self.value();
        let look = self.run_look.unwrap_or_default();
        let spans: Vec<RichSpan> = marks::segments_for(text.len(), &self.marks)
            .into_iter()
            .filter_map(|segment| {
                let source = text.get(segment.range.clone())?;
                // The paragraph's style sets the words first; their own marks and meanings
                // are laid over it.
                let mut span = tilo_ui_base::richtext::RichSpan::new(source)
                    .bold(segment.bold || segment.mention.is_some() || look.bold == Some(true))
                    .italic(segment.italic || look.italic == Some(true));
                span.size = look.size.map(|points| points * POINTS_TO_PIXELS);
                span.family = look.family;
                span.color = look.color;
                span.kind = mark_kind(&segment);
                if let Some(id) = segment.mention.as_deref() {
                    let (ink, band) = self.mention_rgb(id);
                    span.color = ink;
                    span.pill = band.is_some();
                    span.background = band;
                }
                if segment.code {
                    span.family = Some(tilo_ui_base::richtext::FontFamily::Mono);
                    let background = theme.tokens.colors.surfaces.raised;
                    span.background = Some([background.r(), background.g(), background.b()]);
                }
                if segment.code
                    || segment.link.is_some()
                    || segment.external_link
                    || segment.resource_link.is_some()
                {
                    let color = theme.tokens.colors.text_primary;
                    span.color = Some([color.r(), color.g(), color.b()]);
                }
                // The run's own look is what the person asked for it, so it wins
                // over the meanings above: a coloured word in a quote keeps its
                // colour, and a highlighted link keeps its band.
                if let Some(points) = segment.size {
                    span.size = Some(f32::from(points) * POINTS_TO_PIXELS);
                }
                if let Some(family) = segment.family {
                    span.family = Some(family);
                }
                if let Some(rgb) = segment.color {
                    span.color = Some(rgb);
                }
                if let Some(rgb) = segment.highlight {
                    span.background = Some(rgb);
                    span.pill = false;
                }
                span.baseline = segment.baseline;
                Some(span)
            })
            .collect();
        let spans = if text.contains(':') {
            inline_emoji::split_spans_in_window(spans)
        } else {
            spans
        };
        self.paint_dirty |= self.inner.set_rich_spans(Some(spans));
    }

    /// Whether the window's workspace emoji changed since the line's runs
    /// were built, for a line that writes a `:name:` at all. Asked where no
    /// window's code runs, nothing moved.
    fn emoji_moved(&self) -> bool {
        self.inline_formatting
            && self.value().contains(':')
            && window_emoji_revision().is_some_and(|now| self.emoji_revision != Some(now))
    }

    fn draw_wrapped_mark_decorations(&self, scene: &mut Scene, transform: Affine, theme: &Theme) {
        if !self.inline_formatting {
            return;
        }
        for span in &self.marks {
            // A comment's words carry a faint band, as a remarked passage does: the thread
            // itself stands in the margin, where its marker points.
            if matches!(span.mark, Mark::Comment(_)) {
                let band = theme
                    .tokens
                    .colors
                    .intent
                    .accent_ink
                    .with_alpha_factor(0.12);
                for bounds in self
                    .inner
                    .selection_rects(theme, span.range.start, span.range.end)
                {
                    scene.fill(vello::peniko::Fill::NonZero, transform, band, None, &bounds);
                }
                continue;
            }
            let (color, strike) = match span.mark {
                Mark::Link(_)
                | Mark::Transclusion(_)
                | Mark::ExternalLink(_)
                | Mark::ResourceLink(_)
                | Mark::Underline => (theme.tokens.colors.text_primary, false),
                // A tracked change says what it did: an insertion is underlined in the accent
                // ink, a deletion struck in the danger one, until the person takes or rejects it.
                Mark::Insertion(_) => (self.change_ink(theme, true), false),
                Mark::Strikethrough => (theme.tokens.colors.text_primary, true),
                Mark::Deletion(_) => (self.change_ink(theme, false), true),
                _ => continue,
            };
            for bounds in self
                .inner
                .selection_rects(theme, span.range.start, span.range.end)
            {
                let y = if strike {
                    bounds.y0 + bounds.height() * 0.52
                } else {
                    bounds.y1 - 1.0
                };
                let rule = Rect::new(bounds.x0, y - 1.0, bounds.x1, y + 1.0);
                scene.fill(vello::peniko::Fill::NonZero, transform, color, None, &rule);
            }
        }
    }

    /// The ink a recorded change is painted in: the change's own when the person reads all
    /// markup, the text's when they read the simple one.
    fn change_ink(&self, theme: &Theme, written: bool) -> vello::peniko::Color {
        match (self.change_style, written) {
            (ChangeStyle::Marked, true) => theme.tokens.colors.intent.accent_ink,
            (ChangeStyle::Marked, false) => theme.tokens.colors.semantic.danger,
            (ChangeStyle::Plain, true) => theme.tokens.colors.text_primary,
            (ChangeStyle::Plain, false) => theme.tokens.colors.text_dim,
        }
    }

    /// Paint the recorded changes over it this way ([`ChangeStyle`]).
    pub fn set_change_style(&mut self, style: ChangeStyle) {
        if self.change_style == style {
            return;
        }
        self.change_style = style;
        self.paint_dirty = true;
    }

    pub fn mark_rects(&self, theme: &Theme, range: std::ops::Range<usize>) -> Vec<Rect> {
        self.inner.selection_rects(theme, range.start, range.end)
    }

    /// [`Self::mark_rects`] under the theme the line was last laid out in,
    /// for a host that scrolls a range into view between frames.
    #[must_use]
    pub fn prepared_range_rects(&self, range: std::ops::Range<usize>) -> Vec<Rect> {
        self.mark_rects(&self.measurement_theme, range)
    }
}

impl RichTextLine {
    /// Resolve everything layout reads from the theme.
    pub(super) fn prepare_layout(&mut self, theme: &Arc<Theme>) {
        if !Arc::ptr_eq(&self.measurement_theme, theme) {
            self.prepare_attributes(theme);
            self.inner.capture_layout_text_scale(theme.text_scale);
            self.measurement_theme = Arc::clone(theme);
            self.forget_stack_heights();
            self.forget_face();
        }
        self.inner.set_base_size(self.font_size);
        self.inner.set_multiline(self.wrap);
        self.sync_wrapped_spans(theme);
    }

    fn forget_face(&mut self) {
        self.face = tilo_ui_base::widget::CachedPaint::default();
        self.face_key = None;
    }

    /// Draw everything this line shows into `scene`, which the line keeps and
    /// moves while it holds (see [`Self::keeps_its_drawing`]).
    fn paint_into(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        #[cfg(test)]
        let attributes_probe = tilo_ui_controls::frame_probe::span("line_attributes");
        self.prepare_attributes(theme);
        self.sync_wrapped_spans(theme);
        #[cfg(test)]
        drop(attributes_probe);
        #[cfg(test)]
        let input_probe = tilo_ui_controls::frame_probe::span("text_input_draw");
        self.inner
            .draw_child(scene, transform, text_renderer, theme, &env);
        #[cfg(test)]
        drop(input_probe);

        if self.marks.is_empty() && self.transient_colors.is_empty() {
            return;
        }

        let text = self.inner.value();
        let segments = if self.inline_formatting {
            marks::segments_for(text.len(), &self.marks)
        } else {
            Vec::new()
        };
        if segments.is_empty() && self.transient_colors.is_empty() {
            return;
        }

        if self.wrap {
            self.draw_wrapped_mark_decorations(scene, transform, theme);
        }
    }

    fn face_of(&self, theme: &Theme) -> LineFace {
        let rect = self.inner.get_rect();
        LineFace {
            text: self.inner.value().to_owned(),
            marks: self.marks.clone(),
            colors: self.transient_colors.clone(),
            width: rect.width().to_bits(),
            height: rect.height().to_bits(),
            theme: LineFaceTheme::of(theme),
        }
    }

    /// Whether the drawing kept from the last frame is still what this line
    /// shows, so this frame only moves it: nothing of its own changed, the
    /// document did not, and nothing in it moves on its own — the person's
    /// own caret, a settling suggestion, a completion list, a scroll glide,
    /// or someone else in the document.
    fn keeps_its_drawing(&self, theme: &Theme, env: &tilo_ui_base::DrawEnv<'_>) -> bool {
        if self.paint_dirty || self.face.is_empty() {
            return false;
        }
        if self.inner.paint_changed() || self.inner.needs_animation_frame() {
            return false;
        }
        if self.inner.is_focused()
            || tilo_ui_base::presence::capability::presence_key(&self.inner)
                .is_some_and(|key| env.sites.get(&key).is_some_and(|people| !people.is_empty()))
        {
            return false;
        }
        self.face_key.as_ref().is_some_and(|face| {
            let rect = self.inner.get_rect();
            face.text == self.inner.value()
                && face.marks == self.marks
                && face.colors == self.transient_colors
                && face.width == rect.width().to_bits()
                && face.height == rect.height().to_bits()
                && face.theme == LineFaceTheme::of(theme)
        })
    }

    /// The spacing between the line's rows, as a multiple of the normal leading: a paragraph
    /// set single (1), 1.15, 1.5 or double (2). Setting the spacing it already has changes
    /// nothing, and its measured heights are kept only while it fits.
    pub(super) fn set_line_spacing(&mut self, multiplier: f32) {
        let ratio = TextInput::DEFAULT_LINE_HEIGHT_RATIO * multiplier.clamp(0.5, 3.0);
        self.set_row_ratio(ratio);
        self.paragraph_spacing =
            self.inner.line_height_ratio() / TextInput::DEFAULT_LINE_HEIGHT_RATIO;
    }

    pub(super) fn set_prose_leading(&mut self, leading: f32) {
        self.set_row_ratio(leading);
        self.paragraph_spacing = 1.0;
    }

    fn set_row_ratio(&mut self, ratio: f32) {
        if (self.inner.line_height_ratio() - ratio).abs() <= 1e-4 {
            return;
        }
        self.inner.set_line_height_ratio(ratio);
        self.forget_stack_heights();
        self.paint_dirty = true;
    }

    /// The fixed row height of a line that is not measured, and the minimum
    /// of one that is: the line's size at its role's leading (Body 1.45,
    /// Heading 1.3, a title tighter), so headings stand taller than
    /// paragraph rows without a measure pass and the rhythm is the one
    /// every other surface uses.
    pub(super) fn row_height(&self, text_scale: f32) -> f32 {
        let style = tilo_ui_base::tokens::typography::stock().style(self.inner.text_role());
        let leading = (style.line_height_px() / style.size.max(1.0)).max(1.0);
        (self.font_size * text_scale * leading * self.paragraph_spacing).max(20.0 * text_scale)
    }

    /// Whether the line's height comes from measuring its content rather
    /// than from [`Self::row_height`].
    pub(super) fn measures_height(&self) -> bool {
        self.wrap || self.table_preview.is_some() || self.image_preview.is_present()
    }

    /// The height last measured at `width`, while nothing that feeds the
    /// measurement has changed since.
    pub(super) fn stacked_height(
        &self,
        width: f32,
        bands: &tilo_ui_base::text_render::RowBands,
    ) -> Option<f32> {
        self.stack_measures
            .iter()
            .find(|measure| measure.width.to_bits() == width.to_bits() && measure.bands == *bands)
            .filter(|_| !self.layout_needs_measure())
            .map(|measure| measure.height)
    }

    /// The bands a floating picture leaves beside this line's rows.
    pub(super) fn set_row_bands(&mut self, bands: tilo_ui_base::text_render::RowBands) {
        if self.row_bands == bands {
            return;
        }
        self.row_bands = bands.clone();
        self.paint_dirty = true;
        self.forget_stack_heights();
        self.inner.set_row_bands(bands);
    }

    /// The bands the line's rows are laid out beside.
    pub(super) fn row_bands(&self) -> &tilo_ui_base::text_render::RowBands {
        &self.row_bands
    }

    /// The inset above the first row, in the line's rect: rows are placed from the top of the
    /// text inside the field's chrome, which a host folding the line at a picture counts from.
    pub(super) fn text_top_inset(&self) -> f32 {
        tilo_ui_base::num::f32_of_f64(self.inner.text_top_inset())
    }

    pub(super) fn forget_stacked_height(&mut self) {
        self.paint_dirty = true;
        self.forget_stack_heights();
    }

    fn forget_stack_heights(&mut self) {
        self.stack_measures.clear();
        self.image_source.clear();
    }

    /// The tallest height the line took at any width: what a host that cannot measure keeps for
    /// a width it never measured, where a wider width's height is too short for this one.
    pub(super) fn tallest_height(&self) -> Option<f32> {
        self.stack_measures
            .iter()
            .map(|measure| measure.height)
            .max_by(f32::total_cmp)
    }

    /// Measure the line's content at `width` for a host that stacks lines
    /// itself, remembering the result for [`Self::stacked_height`].
    pub(super) fn measure_stacked(&mut self, width: f32, text_renderer: &mut TextRenderer) -> f32 {
        let height = self
            .measure(
                Size {
                    width: Some(width),
                    height: None,
                },
                Size {
                    width: taffy::AvailableSpace::Definite(width),
                    height: taffy::AvailableSpace::MaxContent,
                },
                text_renderer,
            )
            .height;
        if self.wrap && self.table_preview.is_none() && !self.image_preview.is_present() {
            self.inner.adopt_measured_layout();
        }
        self.stack_measures
            .retain(|measure| measure.width.to_bits() != width.to_bits());
        self.stack_measures.insert(
            0,
            StackMeasure {
                width,
                bands: self.row_bands.clone(),
                height,
            },
        );
        self.stack_measures.truncate(STACKED_WIDTHS);
        height
    }

    /// The line's size for `known` / `available`, shaped with the
    /// measurement theme; [`Widget::measure`] acknowledges it.
    fn measure_content(
        &mut self,
        known: Size<Option<f32>>,
        available: Size<taffy::AvailableSpace>,
        text_renderer: &mut TextRenderer,
    ) -> Size<f32> {
        let theme = Arc::clone(&self.measurement_theme);
        self.sync_wrapped_spans(&theme);
        if let Some(visual) = self.table_preview {
            let width = known
                .width
                .unwrap_or(match available.width {
                    taffy::AvailableSpace::Definite(width) => width,
                    _ => assumed_line_width(&self.measurement_theme),
                })
                .max(1.0);
            self.table_source_height = if visual {
                0.0
            } else {
                self.inner
                    .measure_wrapped_content(width, text_renderer, &self.measurement_theme)
            };
            let preview_height = crate::block_editor::measure_table_preview_height(
                self.value(),
                width,
                text_renderer,
                &self.measurement_theme,
            );
            return Size {
                width,
                height: self.table_source_height
                    + preview_height
                    + crate::block_editor::table_toolbar_height(
                        width,
                        self.measurement_theme.text_scale,
                    ),
            };
        }
        if let ImagePreview::Present {
            dimensions,
            editing,
            max_height,
            width: sized,
        } = self.image_preview
        {
            let width = known
                .width
                .unwrap_or(match available.width {
                    taffy::AvailableSpace::Definite(width) => width,
                    _ => assumed_line_width(&self.measurement_theme),
                })
                .max(1.0);
            let source_height = if editing {
                self.inner.measure_wrapped_content(
                    (width - self.layout_inset).max(1.0),
                    text_renderer,
                    &self.measurement_theme,
                )
            } else {
                0.0
            };
            self.image_source
                .retain(|(measured, _)| measured.to_bits() != width.to_bits());
            self.image_source.insert(0, (width, source_height));
            self.image_source.truncate(STACKED_WIDTHS);
            // The image stands on the editor's content edge, inside the
            // line's text inset on both sides, at its native aspect, and
            // never taller than its share of the visible height: a capped
            // picture is painted narrower, its aspect kept.
            let pad = self.text_inset(&self.measurement_theme) as f32;
            let image_width =
                (width - 2.0 * pad)
                    .max(1.0)
                    .min(sized.map_or(f32::INFINITY, |sized| {
                        tilo_ui_base::num::f32_of_u32(sized) * self.measurement_theme.text_scale
                    }));
            let preview_height = dimensions
                .map_or(
                    220.0 * self.measurement_theme.text_scale,
                    |(image_w, image_h)| {
                        image_width * image_h.max(1) as f32 / image_w.max(1) as f32
                    },
                )
                .min(max_height.map_or(f32::INFINITY, |max| {
                    tilo_ui_base::num::f32_of_u32(max.max(1))
                }));
            return Size {
                width,
                height: source_height
                    + if editing {
                        6.0 * self.measurement_theme.text_scale
                    } else {
                        0.0
                    }
                    + preview_height,
            };
        }
        if !self.wrap {
            self.prepare_attributes(&self.measurement_theme.clone());
            return self.inner.measure(known, available, text_renderer);
        }
        let width = known.width.unwrap_or(match available.width {
            taffy::AvailableSpace::Definite(width) => width,
            _ => assumed_line_width(&self.measurement_theme),
        });
        let height = self.inner.measure_wrapped_content(
            (width - self.layout_inset).max(1.0),
            text_renderer,
            &self.measurement_theme,
        );
        Size {
            width,
            height: height + self.layout_header_height,
        }
    }
}

impl Default for RichTextLine {
    fn default() -> Self {
        Self::new()
    }
}

impl tilo_ui_base::widget::TextFits for RichTextLine {
    fn cut_text(&mut self, text: &mut TextRenderer) -> Option<tilo_ui_base::widget::CutText> {
        if !self.wrap {
            return None;
        }
        let rect = self.get_rect();
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return None;
        }
        #[allow(
            clippy::cast_possible_truncation,
            reason = "the line's on-screen box is a bounded size, far inside f32's range"
        )]
        let width = self.measured_width.unwrap_or_else(|| rect.width() as f32);
        let needs = self
            .measure(
                Size {
                    width: Some(width),
                    height: None,
                },
                Size {
                    width: taffy::AvailableSpace::Definite(width),
                    height: taffy::AvailableSpace::MaxContent,
                },
                text,
            )
            .height;
        // The stack measures the whole block. Its shifted text rectangle
        // starts below the code or callout header that the editor paints.
        let needs = if self.measured_width.is_some() {
            needs - self.layout_header_height
        } else {
            needs
        };
        (f64::from(needs) > rect.height() + 1.0).then(|| tilo_ui_base::widget::CutText {
            said: self.inner.value().chars().take(80).collect(),
            needs,
            #[allow(
                clippy::cast_possible_truncation,
                reason = "the line's on-screen box is a bounded size, far inside f32's range"
            )]
            has: rect.height() as f32,
        })
    }
}

impl Widget for RichTextLine {
    tilo_ui_base::provides!(dyn tilo_ui_base::widget::TextFits);

    /// The inner field's timers (a settling squiggle, a suggestion for the
    /// word under the caret) must wake the host; the field is not a child.
    fn next_wake_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        self.inner.next_wake_deadline()
    }

    fn layout_needs_measure(&self) -> bool {
        (self.wrap && (self.dirty.styled_layout || self.emoji_moved()))
            || self.inner.layout_needs_measure()
    }

    /// A wrapping line's height follows its text and its inline marks, both of which `measure`
    /// re-applies; a line that scrolls stands one line tall whatever its marks.
    fn is_layout_dirty(&self) -> bool {
        (self.wrap && (self.dirty.styled_layout || self.emoji_moved()))
            || self.inner.is_layout_dirty()
    }

    /// The solve read the size it asked for: a line one line tall is never measured, and its
    /// request is met all the same.
    fn layout_measured(&mut self) {
        self.dirty.styled_layout = false;
        self.inner.acknowledge_layout_measure();
    }

    /// Where the field's text stands in it, as the field paints it: an audit of a window reads
    /// the line a composer or a block editor shows, whether it stands in the middle of a band
    /// taller than itself or at its inset.
    fn layout_info(&self) -> Option<tilo_ui_base::widget::LayoutInfo> {
        self.inner.layout_info()
    }

    /// The inner field is no child, so it takes the host's inputs from here: a coarse pointer
    /// makes the field a finger's target tall, as any field is.
    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.paint_dirty = true;
        self.inner.set_interaction_environment(environment);
    }

    /// Read what the document holds. A sync is not a paint: the text and the
    /// styling it shows mark their own frames, and the authorship runs are
    /// the part only this read computes.
    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        let (state, path) = tilo_ui_base::doc::document_ref(state, path);
        self.inner.sync(state, path);
        let authors = std::mem::take(&mut self.author_runs);
        self.align_bound_projection(state);
        if self.author_runs != authors {
            self.paint_dirty = true;
        }
        self.refresh_attributes();
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.prepare_layout(&Arc::new(theme.clone()));
        let height = self.row_height(theme.text_scale);
        let style = Style {
            size: Size {
                width: Dimension::percent(1.0),
                height: if self.measures_height() {
                    Dimension::auto()
                } else {
                    Dimension::length(height)
                },
            },
            min_size: Size {
                width: Dimension::auto(),
                height: Dimension::length(height),
            },
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.inner.apply_layout_external(rect);
    }

    fn measure(
        &mut self,
        known: Size<Option<f32>>,
        available: Size<taffy::AvailableSpace>,
        text_renderer: &mut TextRenderer,
    ) -> Size<f32> {
        let size = self.measure_content(known, available, text_renderer);
        self.dirty.styled_layout = false;
        self.inner.acknowledge_layout_measure();
        size
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        if env.should_cull(self.inner.paint_bounds()) {
            return;
        }
        if self.keeps_its_drawing(theme, &env) {
            note_face_work(None);
        } else {
            let rect = self.inner.get_rect();
            let mut face = std::mem::take(&mut self.face);
            self.paint_into(&mut tilo_ui_base::DrawCtx::new(
                face.repaint(rect),
                Affine::IDENTITY,
                text_renderer,
                theme,
                env.clone(),
            ));
            self.face = face;
            self.face_key = Some(self.face_of(theme));
            note_face_work(Some(self.inner.value()));
        }
        self.face.append(scene, transform, self.inner.get_rect());
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        self.paint_dirty = true;
        // Intercepted before the inner TextInput sees them — otherwise Enter
        // would be filtered as a control char, and Backspace at byte 0 would
        // silently no-op (TextInput already guards `cursor_pos > 0`).
        if let WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    logical_key,
                    state: ElementState::Pressed,
                    ..
                },
            ..
        } = event
            && self.inner.is_focused()
        {
            if (ctx.modifiers.state().control_key() || ctx.modifiers.state().super_key())
                && let Key::Character(c) = logical_key
                && self.handle_mark_shortcut(c)
            {
                *ctx.handled = true;
                return;
            }

            match logical_key {
                _ if self.composer => {}
                // Wrapped prose owns real newlines in its Text object. Let
                // TextInput splice Shift+Enter so marks, undo, and peers see
                // the same line break, without creating another list item.
                Key::Named(NamedKey::Enter)
                    if self.wrap && self.inline_formatting && ctx.modifiers.state().shift_key() => {
                }
                Key::Named(NamedKey::Enter) => {
                    // Shift+Enter is a soft-break; plain Enter splits.
                    let split_at = self.inner.cursor_pos();
                    self.signal = if ctx.modifiers.state().shift_key() {
                        Some(LineSignal::SoftNewline { split_at })
                    } else {
                        Some(LineSignal::Enter { split_at })
                    };
                    *ctx.handled = true;
                    return;
                }
                Key::Named(NamedKey::Backspace) => {
                    // Otherwise the inner input handles the delete.
                    if self.inner.cursor_pos() == 0 && self.selection_range().is_none() {
                        self.signal = Some(LineSignal::BackspaceAtStart);
                        *ctx.handled = true;
                        return;
                    }
                }
                Key::Named(NamedKey::ArrowUp)
                    if !self.wrap
                        || !self.inner.has_visual_row(false)
                        || ((ctx.modifiers.state().control_key()
                            || ctx.modifiers.state().super_key())
                            && ctx.modifiers.state().shift_key()) =>
                {
                    let m = ctx.modifiers.state();
                    self.signal = if m.shift_key() {
                        Some(LineSignal::SelectBlockUp {
                            caret: self.inner.cursor_pos(),
                        })
                    } else {
                        Some(LineSignal::ArrowUp)
                    };
                    *ctx.handled = true;
                    return;
                }
                Key::Named(NamedKey::ArrowDown)
                    if !self.wrap
                        || !self.inner.has_visual_row(true)
                        || ((ctx.modifiers.state().control_key()
                            || ctx.modifiers.state().super_key())
                            && ctx.modifiers.state().shift_key()) =>
                {
                    let m = ctx.modifiers.state();
                    self.signal = if m.shift_key() {
                        Some(LineSignal::SelectBlockDown {
                            caret: self.inner.cursor_pos(),
                        })
                    } else {
                        Some(LineSignal::ArrowDown)
                    };
                    *ctx.handled = true;
                    return;
                }
                _ => {}
            }
        }

        // A word typed in inline code is code: it is never autocorrected,
        // nor is the word a typed backtick closes into code.
        let in_code = self.caret_in_code() || self.closes_inline_code(event);
        self.inner.set_autocorrect(in_code.then_some(false));
        self.inner.handle_event(event, ctx);

        // Reconcile marks against any text edit using byte-deltas from the previous snapshot.
        let new_text = self.inner.value().to_string();
        if new_text != self.prev_text {
            self.reconcile_marks_after_edit(&new_text);
            self.prev_text = new_text;
            self.refresh_attributes();
        }
        self.prev_cursor = self.inner.cursor_pos();
        if self
            .closed
            .as_ref()
            .is_some_and(|(at, _)| *at != self.prev_cursor)
        {
            self.closed = None;
        }
    }

    fn needs_redraw(&self) -> bool {
        self.paint_dirty || (self.inner.needs_redraw() || self.inner.needs_animation_frame())
    }

    /// After a frame drew this line.
    fn mark_drawn(&mut self) {
        self.paint_dirty = false;
        Widget::mark_drawn(&mut self.inner);
    }

    /// An outer drawing that was kept stands for this line's pixels; keeping
    /// them here too would only hold them twice. The line paints itself again
    /// when the outer drawing is built anew.
    fn release_scene_cache(&mut self) {
        self.forget_face();
        Widget::release_scene_cache(&mut self.inner);
    }

    fn name(&self) -> &'static str {
        "RichTextLine"
    }

    fn get_rect(&self) -> Rect {
        self.inner.get_rect()
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        self.inner.cursor_shape(point)
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn set_focus(&mut self, focused: bool) {
        self.paint_dirty = true;
        self.inner.set_focus(focused);
    }

    fn is_focused(&self) -> bool {
        self.inner.is_focused()
    }

    fn ime_cursor_rect(&self) -> Option<Rect> {
        Widget::ime_cursor_rect(&self.inner)
    }

    fn ime_content(&self) -> Option<tilo_ui_base::ime::InputContent> {
        Some(tilo_ui_base::ime::InputContent::TEXT)
    }

    /// `multiline` is cleared — a block editor stacks many of these to form a document.
    fn ime_edit_fingerprint(&self, key: &[u8; 32]) -> Option<[u8; 32]> {
        self.inner.ime_edit_fingerprint(key)
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        Widget::accessibility(&self.inner)
    }

    fn accessibility_hidden(&self) -> bool {
        Widget::accessibility_hidden(&self.inner)
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        self.paint_dirty = true;
        let (state, path) = tilo_ui_base::doc::document(state, path);
        let handled = Widget::perform_action(&mut self.inner, action, &[], state, path);
        if handled && matches!(action, tilo_ui_base::a11y::Action::SetValue(_)) {
            self.marks.clear();
            self.pending_marks.clear();
            self.prev_text = self.inner.value().to_string();
            self.prev_cursor = self.inner.cursor_pos();
            self.refresh_attributes();
        }
        handled
    }
}

fn window_emoji_revision() -> Option<u64> {
    tilo_ui_base::workspace_emoji::current().map(|source| source.revision())
}

fn transient_color(theme: &Theme, kind: TokenKind) -> vello::peniko::Color {
    theme.tokens.syntax.color(kind)
}

/// Clamps to the end. Converts Automerge marks (char-indexed) to the byte
/// offsets the line's geometry uses.
fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map_or(text.len(), |(b, _)| b)
}

/// Returns `(at, inserted, removed)`. The simple LCP/LCS-prefix algorithm is
/// fine because a `TextInput` always splices at the caret, so the diff is a
/// single insertion or deletion.
pub(crate) fn diff_splice(old: &str, new: &str) -> (usize, usize, usize) {
    let oa = old.as_bytes();
    let na = new.as_bytes();

    let mut prefix = oa.iter().zip(na.iter()).take_while(|(o, n)| o == n).count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix = prefix.saturating_sub(1);
    }

    let o_rest = oa.len().saturating_sub(prefix);
    let n_rest = na.len().saturating_sub(prefix);

    // Longest common suffix within the bytes past the prefix.
    let mut suffix = oa
        .iter()
        .skip(prefix)
        .rev()
        .zip(na.iter().skip(prefix).rev())
        .take_while(|(o, n)| o == n)
        .count();

    while !old.is_char_boundary(old.len().saturating_sub(suffix))
        || !new.is_char_boundary(new.len().saturating_sub(suffix))
    {
        suffix = suffix.saturating_sub(1);
    }
    let removed = o_rest.saturating_sub(suffix);
    let inserted = n_rest.saturating_sub(suffix);
    (prefix, inserted, removed)
}

/// Used by `MainPanel::handle_event` to route clicks on link spans to
/// the page-navigation handler.
pub fn link_at_byte(marks_list: &[MarkSpan], byte: usize) -> Option<PageId> {
    for s in marks_list {
        if let Mark::Link(id) | Mark::Transclusion(id) = &s.mark
            && s.range.start <= byte
            && byte < s.range.end
        {
            return Some(*id);
        }
    }
    None
}

/// What a marked stretch is: a mention names a person
/// ([`TextKind::Identifier`](tilo_ui_base::text_render::TextKind::Identifier)) and an external link is
/// a [`TextKind::Url`](tilo_ui_base::text_render::TextKind::Url), whatever its label says.
fn mark_kind(segment: &MarkSegment) -> Option<tilo_ui_base::text_render::TextKind> {
    if segment.code {
        None
    } else if segment.mention.is_some() {
        Some(tilo_ui_base::text_render::TextKind::Identifier)
    } else if segment.external_link {
        Some(tilo_ui_base::text_render::TextKind::Url)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::presence::PresenceCtx;
    use tilo_ui_controls::{testing::Dispatch, testing::dispatch};
    use ui::widget::marks::Mark;
    use winit::keyboard::{ModifiersState, NamedKey};

    use tilo_ui_base::synthetic_input::named_key;

    use tilo_ui_base::synthetic_input::char_key;

    #[test]
    fn a_code_header_is_outside_the_text_box_but_missing_rows_still_count() {
        use tilo_ui_base::widget::TextFits;

        let mut line = RichTextLine::new().with_text("first row\nsecond row");
        line.set_wrap(true);
        line.set_layout_header_height(28.0);
        let mut renderer = TextRenderer::new();
        let height = f64::from(line.measure_stacked(240.0, &mut renderer));
        line.apply_layout_external_measured(Rect::new(0.0, 28.0, 240.0, height), 240.0);
        assert!(line.cut_text(&mut renderer).is_none());
        line.apply_layout_external_measured(Rect::new(0.0, 28.0, 240.0, height - 12.0), 240.0);
        assert!(line.cut_text(&mut renderer).is_some());
    }

    fn layout_and_draw(line: &mut RichTextLine, theme: &Theme, width: f32) -> Scene {
        let mut taffy = TaffyTree::<()>::new();
        let mut node_map = HashMap::new();
        let node = line.build_layout(&mut taffy, theme, &mut node_map);
        tilo_ui_base::widget::solve_test_layout(
            &mut taffy,
            node,
            Some((
                taffy::AvailableSpace::Definite(width),
                taffy::AvailableSpace::MaxContent,
            )),
        )
        .expect("rich line layout");
        line.apply_layout(&taffy, node, Point::ZERO);

        let mut renderer = TextRenderer::new();
        renderer.set_text_scale(theme.text_scale);
        let mut scene = Scene::new();
        line.draw(&mut tilo_ui_base::DrawCtx::new(
            &mut scene,
            Affine::IDENTITY,
            &mut renderer,
            theme,
            PresenceCtx::empty().draw_env(),
        ));
        scene
    }

    tilo_test_env::scenario! {
        /// A rich line: its shaping and geometry, its binding and edits, its keys and its marks.
        /// Each phase was a test of its own and builds its own fixture.
        fn a_rich_line_shapes_binds_edits_and_marks;

        phase rich_mark_geometry_is_authoritative_for_paint_selection_and_pointer;
        {
            {
                assert_eq!(diff_splice("éx", "êx"), (0, 2, 2));
                assert_eq!(diff_splice("xé", "xê"), (1, 2, 2));
            }

            {
                let mut line = RichTextLine::new().with_text("aBz");
                line.set_marks(vec![MarkSpan::new(1..2, Mark::Bold)]);
                let scene = layout_and_draw(&mut line, &Theme::dark(), 320.0);
                assert_eq!(scene.encoding().resources.glyphs.len(), 3);
            }

            {
                for scale in [1.0, 2.0] {
                    let theme = Theme::dark().with_text_scale(scale);
                    let mut line = RichTextLine::new().with_text("WWW end");
                    layout_and_draw(&mut line, &theme, 400.0);
                    let plain = line.caret_rect(&theme, 3).x0;
                    line.set_marks(vec![MarkSpan::new(0..3, Mark::Bold)]);
                    layout_and_draw(&mut line, &theme, 400.0);
                    let bold = line.caret_rect(&theme, 3).x0;
                    assert!(
                        (bold - plain).abs() > 0.1,
                        "bold must change the authoritative advances"
                    );
                    assert!((line.selection_rect(&theme, 0, 3).x1 - bold).abs() < 0.01);
                    assert_eq!(line.byte_for_pixel_x(&theme, bold), 3);
                    line.set_marks(vec![]);
                    layout_and_draw(&mut line, &theme, 400.0);
                    assert!((line.caret_rect(&theme, 3).x0 - plain).abs() < 0.01);
                }
            }

            {
                for scale in [1.0, 2.0] {
                    let theme = Theme::dark().with_text_scale(scale);
                    let mut line = RichTextLine::new().with_text("prefix WWW tail");
                    line.set_marks(vec![MarkSpan::new(7..10, Mark::Bold)]);
                    line.set_focus(true);
                    line.inner_mut().set_selection(7, 10);
                    layout_and_draw(&mut line, &theme, 80.0);
                    assert!(line.inner().scroll_x() > 0.0);
                    let x = line.caret_rect(&theme, 10).x0;
                    assert!(x <= line.get_rect().x1);
                    assert!((line.selection_rect(&theme, 7, 10).x1 - x).abs() < 0.01);
                    assert_eq!(line.byte_for_pixel_x(&theme, x), 10);
                }
            }
        }

        phase bound_line_reads_the_document_and_keeps_edits_for_its_owner;
        {
            {
                use automerge::{ObjType, ROOT, transaction::Transactable};
                let mut doc = automerge::AutoCommit::new();
                let tid = doc.put_object(&ROOT, "t", ObjType::Text).unwrap();
                doc.splice_text(&tid, 0, 0, "hello").unwrap();

                let mut line = RichTextLine::new();
                line.bind_text(tid.clone());
                line.sync(&doc, &ROOT);
                assert_eq!(line.value(), "hello");
            }

            {
                use automerge::{ObjType, ROOT, ReadDoc, transaction::Transactable};
                let mut doc = automerge::AutoCommit::new();
                let tid = doc.put_object(&ROOT, "t", ObjType::Text).unwrap();

                let mut line = RichTextLine::new();
                line.bind_text(tid.clone());
                line.set_focus(true);

                let mut on_doc = Dispatch::new().doc(&mut doc);
                for c in ["h", "i"] {
                    on_doc.send(&mut line, &char_key(c));
                }

                assert_eq!(line.value(), "hi");
                assert_eq!(doc.text(&tid).unwrap(), "", "the owner writes the edit");
                assert_eq!(line.take_dirty().as_deref(), Some("hi"));
            }

            {
                use automerge::{ObjType, ROOT, transaction::Transactable};
                let mut doc = automerge::AutoCommit::new();
                let tid = doc.put_object(&ROOT, "t", ObjType::Text).unwrap();
                doc.splice_text(&tid, 0, 0, "hi").unwrap();
                doc.mark(
                    &tid,
                    automerge::marks::Mark::new(
                        tilo_resource::text::AUTHOR_MARK.to_string(),
                        "alice",
                        0,
                        2,
                    ),
                    automerge::marks::ExpandMark::None,
                )
                .unwrap();

                let mut line = RichTextLine::new();
                line.bind_text(tid.clone());
                line.sync(&doc, &ROOT);
                assert!(
                    line.author_runs().iter().any(|(_, _, a)| a == "alice"),
                    "expected an alice author run, got {:?}",
                    line.author_runs()
                );
            }

            {
                assert_eq!(diff_splice("abc", "abXc"), (2, 1, 0));
                assert_eq!(diff_splice("abc", "abc"), (3, 0, 0));
                assert_eq!(diff_splice("abc", "ab"), (2, 0, 1));
                assert_eq!(diff_splice("", "hi"), (0, 2, 0));
            }
        }

        phase construction_and_programmatic_state_do_not_count_as_edits;
        {
            {
                let l = RichTextLine::new();
                assert_eq!(l.value(), "");
                assert!(!l.is_focused());
                assert!(l.cursor_at_start());
                assert!(l.cursor_at_end());
            }

            {
                let l = RichTextLine::new().with_text("hello");
                assert_eq!(l.value(), "hello");
                assert!(l.cursor_at_end());
                assert!(!l.cursor_at_start());
            }

            {
                let mut l = RichTextLine::new();
                l.set_text("seeded");
                assert!(
                    l.take_dirty().is_none(),
                    "programmatic set_text is not dirty"
                );
                assert_eq!(l.value(), "seeded");
                assert!(l.cursor_at_end());
            }

            {
                let mut l = RichTextLine::new().with_text("abc");
                l.set_cursor_pos(0);
                assert!(l.cursor_at_start());
                assert!(!l.cursor_at_end());
                l.set_cursor_pos(3);
                assert!(l.cursor_at_end());
            }

            {
                use tilo_ui_base::a11y::Role;
                let l = RichTextLine::new().with_text("hello world");
                let node = Widget::accessibility(&l).expect("editable line is a text input");
                assert_eq!(node.role, Role::TextInput);
                assert_eq!(node.value.as_deref(), Some("hello world"));
                assert!(!node.state.multiline, "a single line is not multiline");
                assert!(node.state.focusable);
                assert!(!node.state.focused, "fresh line is not focused");
                assert!(!node.state.protected, "block text is never a secret field");
            }

            {
                let mut l = RichTextLine::new().with_text("x");
                Widget::set_focus(&mut l, true);
                let node = Widget::accessibility(&l).unwrap();
                assert!(node.state.focused);
            }
        }

        phase boundary_keys_yield_block_signals;
        {
            {
                let mut l = RichTextLine::new().with_text("abcdef");
                l.set_focus(true);
                l.set_cursor_pos(3);
                dispatch(&mut l, &named_key(NamedKey::Enter));
                match l.take_signal() {
                    Some(LineSignal::Enter { split_at: 3 }) => {}
                    other => panic!("expected Enter@3, got {other:?}"),
                }
                assert_eq!(l.value(), "abcdef");
            }

            {
                let mut l = RichTextLine::new().with_text("hi");
                l.set_focus(true);
                dispatch(&mut l, &named_key(NamedKey::Enter));
                match l.take_signal() {
                    Some(LineSignal::Enter { split_at }) => assert_eq!(split_at, 2),
                    other => panic!("expected Enter@2, got {other:?}"),
                }
            }

            {
                let mut l = RichTextLine::new().with_text("abc");
                l.set_focus(true);
                l.set_cursor_pos(0);
                dispatch(&mut l, &named_key(NamedKey::Backspace));
                assert_eq!(l.take_signal(), Some(LineSignal::BackspaceAtStart));
                assert_eq!(l.value(), "abc");
            }

            {
                let mut l = RichTextLine::new().with_text("abc");
                l.set_focus(true);
                l.set_cursor_pos(3);
                dispatch(&mut l, &named_key(NamedKey::Backspace));
                assert!(l.take_signal().is_none());
                assert_eq!(l.value(), "ab");
                assert!(l.take_dirty().is_some());
            }

            {
                let mut l = RichTextLine::new().with_text("x");
                l.set_focus(true);
                dispatch(&mut l, &named_key(NamedKey::ArrowUp));
                assert_eq!(l.take_signal(), Some(LineSignal::ArrowUp));
                dispatch(&mut l, &named_key(NamedKey::ArrowDown));
                assert_eq!(l.take_signal(), Some(LineSignal::ArrowDown));
            }

            {
                let mut l = RichTextLine::new();
                l.set_focus(true);
                dispatch(&mut l, &char_key("["));
                assert!(l.take_signal().is_none());
                dispatch(&mut l, &char_key("["));
                match l.take_signal() {
                    Some(LineSignal::LinkOpen { open_at: 0 }) => {}
                    other => panic!("expected LinkOpen{{open_at:0}}, got {other:?}"),
                }
                assert_eq!(l.value(), "[[");
            }
        }

        phase typing_edits_only_when_focused_and_reports_one_dirty_edge;
        {
            {
                let mut l = RichTextLine::new();
                l.set_focus(true);
                dispatch(&mut l, &char_key("h"));
                dispatch(&mut l, &char_key("i"));
                assert_eq!(l.value(), "hi");
                let dirty = l.take_dirty();
                assert_eq!(dirty.as_deref(), Some("hi"));
                assert!(l.take_dirty().is_none());
            }

            {
                let mut l = RichTextLine::new().with_text("abc");
                dispatch(&mut l, &named_key(NamedKey::Enter));
                assert!(l.take_signal().is_none(), "unfocused line must not emit");
                dispatch(&mut l, &char_key("z"));
                assert_eq!(l.value(), "abc");
            }

            {
                let mut line = RichTextLine::new().with_text("text");
                let mut doc = AutoCommit::new();
                assert!(Widget::perform_action(
                    line.inner_mut(),
                    &tilo_ui_base::a11y::Action::SetSelection {
                        anchor: 0,
                        focus: 4
                    },
                    &[],
                    &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                    &automerge::ROOT
                ));
                let _ = line.take_dirty(); // Selection has its own presentation edge.
                line.toggle_mark(Mark::Bold);
                assert_eq!(line.take_dirty().as_deref(), Some("text"));
                assert!(line.take_dirty().is_none());
                line.set_marks(Vec::new());
                assert!(line.take_dirty().is_none());
                assert!(Widget::perform_action(
                    line.inner_mut(),
                    &tilo_ui_base::a11y::Action::SetSelection {
                        anchor: 4,
                        focus: 4
                    },
                    &[],
                    &mut tilo_ui_base::widget::Edits::lend(&mut doc),
                    &automerge::ROOT
                ));
                let _ = line.take_dirty(); // Selection has its own presentation edge.
                line.toggle_mark(Mark::Bold);
                assert!(
                    line.take_dirty().is_none(),
                    "pending typing style changes no content yet"
                );
            }
        }

        phase marks_toggle_apply_pending_and_shift_with_edits;
        {
            {
                let mut l = RichTextLine::new().with_text("hello");
                l.set_focus(true);
                l.inner_mut().set_cursor_pos(0);
                l.toggle_mark(Mark::Bold);
                assert_eq!(l.pending_marks(), &[Mark::Bold]);
                l.toggle_mark(Mark::Bold);
                assert!(l.pending_marks().is_empty());
            }

            {
                let mut line = RichTextLine::new().with_text("hello");
                line.inner_mut().set_selection(0, 5);
                line.toggle_mark(Mark::Bold);
                assert_eq!(line.take_dirty().as_deref(), Some("hello"));
                assert!(line.take_dirty().is_none());
                assert_eq!(line.marks(), &[MarkSpan::new(0..5, Mark::Bold)]);
                line.toggle_mark(Mark::Italic);
                line.set_text("replacement");
                assert!(
                    line.take_dirty().is_none(),
                    "programmatic replacement discards the old edit"
                );
            }

            {
                let mut l = RichTextLine::new();
                l.set_focus(true);
                l.toggle_mark(Mark::Bold);
                assert_eq!(l.pending_marks().len(), 1);
                dispatch(&mut l, &char_key("x"));
                assert_eq!(l.value(), "x");
                assert!(l.pending_marks().is_empty());
                assert_eq!(l.marks().len(), 1);
                assert_eq!(l.marks()[0].range, 0..1);
                assert_eq!(l.marks()[0].mark, Mark::Bold);
            }

            {
                let mut l = RichTextLine::new().with_text("hello");
                l.set_marks(vec![MarkSpan::new(2..4, Mark::Bold)]);
                l.set_focus(true);
                l.set_cursor_pos(0);
                dispatch(&mut l, &char_key("X"));
                assert_eq!(l.value(), "Xhello");
                assert_eq!(l.marks()[0].range, 3..5);
            }

            {
                let mut l = RichTextLine::new().with_text("Xhello");
                l.set_marks(vec![MarkSpan::new(3..5, Mark::Bold)]);
                l.set_focus(true);
                l.set_cursor_pos(1);
                dispatch(&mut l, &named_key(NamedKey::Backspace));
                assert_eq!(l.value(), "hello");
                assert_eq!(l.marks()[0].range, 2..4);
            }

            {
                let id = uuid::Uuid::from_u128(7);
                let marks = vec![MarkSpan::new(2..6, Mark::Link(id))];
                assert_eq!(link_at_byte(&marks, 3), Some(id));
                assert_eq!(link_at_byte(&marks, 1), None);
                assert_eq!(link_at_byte(&marks, 6), None);
            }
        }

        phase literal_code_is_immune_to_formatting_and_note_links;
        {
            {
                for modifier in [ModifiersState::CONTROL, ModifiersState::SUPER] {
                    for shortcut in ["b", "i", "e", "u"] {
                        let mut line = RichTextLine::new().with_text("source").with_mono();
                        line.set_focus(true);
                        line.inner_mut().set_selection(0, 6);
                        line.set_inline_formatting(false);
                        Dispatch::new()
                            .modifiers(modifier)
                            .send(&mut line, &char_key(shortcut));
                        assert_eq!(line.value(), "source");
                        assert!(line.marks().is_empty());
                        assert!(line.pending_marks().is_empty());
                        assert!(line.take_dirty().is_none());

                        line.set_inline_formatting(true);
                        Dispatch::new()
                            .modifiers(modifier)
                            .send(&mut line, &char_key(shortcut));
                        assert_eq!(line.marks().len(), 1, "prose shortcut {shortcut} restored");
                    }
                }
            }

            {
                let mut line = RichTextLine::new();
                line.set_focus(true);
                Dispatch::new()
                    .modifiers(ModifiersState::CONTROL)
                    .send(&mut line, &char_key("b"));
                assert_eq!(line.pending_marks(), &[Mark::Bold]);
                line.set_inline_formatting(false);
                dispatch(&mut line, &char_key("["));
                dispatch(&mut line, &char_key("["));
                assert_eq!(line.value(), "[[");
                assert!(line.take_signal().is_none());
                assert!(line.marks().is_empty());
                line.set_inline_formatting(true);
                dispatch(&mut line, &char_key("["));
                assert!(matches!(
                    line.take_signal(),
                    Some(LineSignal::LinkOpen { .. })
                ));
            }
        }
    }

    /// A line in a window whose workspace has an emoji draws its picture,
    /// wrapped or not, marked or not; it stops once the workspace drops it.
    #[test]
    fn a_workspace_emoji_draws_as_its_picture_until_the_workspace_drops_it() {
        use tilo_ui_base::{
            richtext::inline_emoji::testing::Fixed, richtext::inline_emoji::testing::workspace,
        };
        let draws_picture = |scene: &Scene| {
            scene
                .encoding()
                .draw_tags
                .contains(&vello_encoding::DrawTag::IMAGE)
        };
        let theme = Theme::dark();
        let text = "nice :party_parrot: work";
        let at = text.find(':').unwrap();
        let emoji = at..at + ":party_parrot:".len();

        assert!(
            !draws_picture(&layout_and_draw(
                &mut RichTextLine::new().with_text(text),
                &theme,
                400.0
            )),
            "outside a window the name is text"
        );

        let scope = tilo_process_services::wake::WakeScope::new();
        let _entry = scope.enter();
        let source = std::rc::Rc::new(Fixed::new(workspace()));
        tilo_ui_base::workspace_emoji::register(&scope.handle(), source.clone());
        for (wrap, marked) in [(false, false), (true, false), (true, true), (false, true)] {
            let mut line = RichTextLine::new().with_text(text);
            line.set_wrap(wrap);
            if marked {
                line.set_marks(vec![MarkSpan {
                    range: 0..4,
                    mark: Mark::Bold,
                }]);
            }
            assert!(
                draws_picture(&layout_and_draw(&mut line, &theme, 400.0)),
                "wrap {wrap}, marked {marked}"
            );
            let rects = line.mark_rects(&theme, emoji.clone());
            let advance =
                f64::from(tilo_ui_base::richtext::inline_emoji::ADVANCE_EM * line.font_size);
            assert_eq!(rects.len(), 1);
            assert!(
                (rects[0].width() - advance).abs() < 0.5,
                "one emoji wide: {} vs {advance}",
                rects[0].width()
            );
            assert_eq!(line.value(), text, "the text is unchanged");
            assert!(!line.emoji_moved(), "drawn against the emoji now");

            source.set(tilo_ui_base::workspace_emoji::WorkspaceEmoji::default());
            assert!(
                line.emoji_moved() && line.is_layout_dirty(),
                "the workspace's emoji moved"
            );
            assert!(!draws_picture(&layout_and_draw(&mut line, &theme, 400.0)));
            let rects = line.mark_rects(&theme, emoji.clone());
            assert!(
                rects[0].width() > advance * 2.0,
                "`:party_parrot:` is text again"
            );
            source.set(workspace());
        }

        let mut code = RichTextLine::new().with_text(":tilo:");
        code.set_marks(vec![MarkSpan {
            range: 0..6,
            mark: Mark::Code,
        }]);
        for wrap in [false, true] {
            code.set_wrap(wrap);
            assert!(
                !draws_picture(&layout_and_draw(&mut code, &theme, 400.0)),
                "inline code keeps `:tilo:`, wrap {wrap}"
            );
        }
    }
}

#[path = "rich_text_line_component.rs"]
mod component;
pub use component::{DeclaredLine, RichTextLineProps};

#[cfg(test)]
#[path = "rich_text_line_attributed_tests.rs"]
mod attributed_tests;
