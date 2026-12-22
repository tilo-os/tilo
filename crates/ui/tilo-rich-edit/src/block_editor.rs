//! `BlockEditor`: a stack of [`RichTextLine`]-backed blocks (paragraph, heading, lists, code, divider)
//! with split-on-Enter, merge-on-Backspace, arrow-key navigation and markdown-shortcut promotion (`# `
//! -> H1, etc).

use std::collections::HashMap;
use std::fmt::Write as _;
use tilo_sort::CompactSort as _;
use tilo_ui_base::num::f32_of_f64;
use tilo_ui_base::{i18n::widget_format, i18n::widget_text};
use tilo_ui_base::{widget::AppModel, widget::ModelPath};
use ui::widget::document_line::DocumentLine as _;

use automerge::{AutoCommit, ObjId, ObjType, ReadDoc, Value};
use serde::{Deserialize, Serialize};
use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use uuid::Uuid;
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, RoundedRect, Stroke};
use vello::peniko::Fill;
use winit::event::{ElementState, KeyEvent, Modifiers, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use crate::block_editor_body::Markup;
use crate::rich_text_line::{ChangeStyle, LineSignal, RichTextLine, TransientColorSpan};
use crate::slash_menu::{SlashCommand, SlashHostCommand, SlashMenu};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::{icons::Icon, icons::draw_icon};
use tilo_ui_base::{presence::PathSegment, presence::PresenceCtx, presence::PresenceKey};
use tilo_ui_base::{text_render::TextRenderer, text_render::TextStyle};
use tilo_ui_base::{
    text_selection::clipboard_copy, text_selection::clipboard_copy_accepted,
    text_selection::clipboard_paste,
};
use tilo_ui_base::{widget::EventCtx, widget::Remount, widget::StructureChange, widget::Widget};
use tilo_ui_controls::widget::Button;
use tilo_ui_controls::{widget::code_editor::SyntaxHighlighter, widget::code_editor::TokenKind};
use ui::color_compat::ColorCompat;
use ui::widget::link_popover::{LinkPopover, PageEntry};
use ui::widget::marks::{Mark, MarkSpan, PageId, opens_safely};

pub const MAX_LIST_INDENT: u8 = 5;
/// The smallest and largest a view can zoom the document: 40% to 300%, as a page's zoom field
/// offers them.
pub const ZOOM_MIN: f32 = 0.4;
pub const ZOOM_MAX: f32 = 3.0;
/// Matches the 28px indent step Notion uses in its dense block view.
pub const LIST_INDENT_STEP_PX: f32 = 28.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    Page(PageId),
    External(String),
    Resource(String),
}

fn colours_code(kind: TokenKind) -> bool {
    !matches!(
        kind,
        TokenKind::Text | TokenKind::Variable | TokenKind::Emphasis | TokenKind::Strong
    )
}

struct SyntaxKeys(rustc_hash::FxHasher);

impl SyntaxKeys {
    fn new(language: &str) -> Self {
        let mut hasher = rustc_hash::FxHasher::default();
        std::hash::Hasher::write(&mut hasher, language.as_bytes());
        std::hash::Hasher::write_usize(&mut hasher, language.len());
        Self(hasher)
    }

    fn line_key(&mut self, line: &str) -> u64 {
        std::hash::Hasher::write(&mut self.0, line.as_bytes());
        std::hash::Hasher::write_usize(&mut self.0, line.len());
        std::hash::Hasher::finish(&self.0)
    }
}

/// Colour each fenced code run by its grammar, and clear the colours of
/// every other block. A run is highlighted again only when its language or
/// one of its lines changed since its colours were derived: each line keeps
/// the key it was coloured under, so an unchanged frame parses nothing.
/// Returns how many lines were highlighted.
fn refresh_syntax_colors(blocks: &mut [Block]) -> usize {
    let mut highlighted = 0usize;
    let mut index = 0usize;
    while let Some(block) = blocks.get(index) {
        let BlockKind::CodeBlock { lang } = &block.kind else {
            if let Some(block) = blocks.get_mut(index) {
                block.line.set_transient_colors(Vec::new());
            }
            index = index.saturating_add(1);
            continue;
        };
        let start = index;
        let mut end = start.saturating_add(1);
        while blocks
            .get(end)
            .is_some_and(|next| block.same_code_group(next))
        {
            end = end.saturating_add(1);
        }
        index = end;
        let language = lang.as_deref().unwrap_or_default();
        let Some(run) = blocks.get(start..end) else {
            break;
        };
        let mut keys = SyntaxKeys::new(language);
        if run
            .iter()
            .all(|line| line.line.transient_colors_key() == Some(keys.line_key(line.text())))
        {
            continue;
        }
        let language = language.to_owned();
        let Some(run) = blocks.get_mut(start..end) else {
            break;
        };
        let mut keys = SyntaxKeys::new(&language);
        let mut state = SyntaxHighlighter::for_token_or_plain(&language).start();
        for block in run {
            let key = keys.line_key(block.text());
            let colors = state
                .highlight_line(block.text())
                .into_iter()
                .filter(|span| colours_code(span.kind))
                .map(|span| TransientColorSpan {
                    range: span.range,
                    kind: span.kind,
                })
                .collect();
            block.line.set_keyed_transient_colors(key, colors);
            highlighted = highlighted.saturating_add(1);
        }
    }
    highlighted
}

/// Each `CodeBlock` stores one authored source line. It may wrap visually;
/// Enter creates the next source row without changing existing line breaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Quote,
    /// Constructor helpers clamp to [1, 3]; other values are invalid.
    Heading(u8),
    Bullet {
        indent: u8,
    },
    /// The number is computed from position within its run at the same
    /// indent (`numbered_ordinals`), not stored — renumbers automatically.
    Numbered {
        indent: u8,
    },
    Checklist {
        indent: u8,
        done: bool,
    },
    CodeBlock {
        lang: Option<String>,
    },
    /// GitHub-flavoured Markdown table stored as editable source and rendered
    /// as a native grid.
    Table {
        visual: bool,
    },
    Divider,
    /// A paragraph set apart as a note, tip, warning, …: a GitHub-flavoured
    /// alert (`> [!WARNING]`), stored as `callout:warning`.
    Callout(CalloutKind),
    /// The document's table of contents, drawn where it stands: its line holds the field's
    /// placeholder and the layout draws the headings over it, so it lists them as they stand
    /// now rather than as they were when it was made.
    Toc,
}

impl BlockKind {
    /// The role a block's line is set in, so a page's body, headings and
    /// code use the same ladder as every other surface: body `Body`, H1
    /// `LargeTitle`, H2 `Title`, H3+ `Heading`, code and tables `Code`.
    pub fn text_role(&self) -> TextRole {
        match self {
            BlockKind::Paragraph
            | BlockKind::Quote
            | BlockKind::Callout(_)
            | BlockKind::Bullet { .. }
            | BlockKind::Numbered { .. }
            | BlockKind::Checklist { .. }
            | BlockKind::Divider
            | BlockKind::Toc => TextRole::Body,
            BlockKind::Heading(1) => TextRole::LargeTitle,
            BlockKind::Heading(2) => TextRole::Title,
            BlockKind::Heading(_) => TextRole::Heading,
            BlockKind::CodeBlock { .. } | BlockKind::Table { .. } => TextRole::Code,
        }
    }

    /// Unscaled type size of a block's line: its role's 1× size. The
    /// accessibility text scale and the document zoom are applied where this
    /// is consumed (`RichTextLine`, the prefix painters).
    pub(crate) fn font_size(&self) -> f32 {
        tilo_ui_base::tokens::typography::stock().size(self.text_role())
    }

    pub fn supports_indent(&self) -> bool {
        matches!(
            self,
            BlockKind::Bullet { .. } | BlockKind::Numbered { .. } | BlockKind::Checklist { .. }
        )
    }

    pub fn is_editable(&self) -> bool {
        !matches!(self, BlockKind::Divider | BlockKind::Toc)
    }

    pub fn indent(&self) -> u8 {
        match self {
            BlockKind::Bullet { indent }
            | BlockKind::Numbered { indent }
            | BlockKind::Checklist { indent, .. } => *indent,
            _ => 0,
        }
    }

    /// The kind a bound block list spells as `stored` (`paragraph`,
    /// `heading2`, `bullet:1`, `checklist:0:1`, `code:rust`, …), when it is
    /// a valid spelling: how an owner reads blocks it stored in that form.
    pub fn from_stored(stored: &str) -> Option<Self> {
        let kind = kind_from_str(stored);
        (kind_to_str(&kind) == stored).then_some(kind)
    }

    /// This kind's stored spelling, the inverse of [`Self::from_stored`].
    pub fn stored(&self) -> String {
        kind_to_str(self)
    }
}

pub struct Block {
    /// Durable identity.  List indexes are deliberately not used by action
    /// payloads: concurrent insertions make them an unstable address.
    pub id: String,
    pub kind: BlockKind,
    /// Identity of the authored fence, shared by its source rows. None is the
    /// read-only compatibility form for older contiguous same-language runs.
    pub code_group: Option<String>,
    /// Outline depth for non-list content. List kinds retain their wire-compatible depth.
    pub nesting: u8,
    pub line: RichTextLine,
    /// The paragraph's own look, as its content carries it: where its lines align, the space
    /// it keeps from the paragraphs around it, its indent and the named style it is set in.
    pub style: ParagraphStyle,
    /// Set by Shift+Enter: renders with no inter-block top spacing so
    /// the two lines read as one paragraph.
    pub soft_break: bool,
}

/// A paragraph's spacing and indent are stored in points, the unit every document codec
/// writes; the toolkit draws in logical pixels at 96 dpi.
const PIXELS_PER_POINT: f32 = 96.0 / 72.0;

/// The space between two sheets, in pixels at the scale the paper is drawn at.
const PAGE_GAP_PX: f32 = 24.0;

/// Ephemeral pointer state for the editor's block-order handle.  The durable
/// result is still produced by the normal semantic-diff bridge as a stable-id
/// [`BlockEditOp::Move`]; this only owns the gesture before that action exists.
#[derive(Debug, Clone, Copy)]
struct BlockDrag {
    source: usize,
    target: usize,
    start: Point,
    active: bool,
}

impl Block {
    fn with_id(kind: BlockKind, line: RichTextLine) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            kind,
            code_group: None,
            nesting: 0,
            line,
            style: ParagraphStyle::default(),
            soft_break: false,
        }
    }

    /// A prose block of `kind` holding `text`, set in the kind's size: what
    /// every text kind's constructor makes. One copy, not inlined: each
    /// constructor building its own line put the whole line constructor
    /// into the module once per kind.
    #[inline(never)]
    fn text_block(kind: BlockKind, text: &str) -> Self {
        let line = RichTextLine::new()
            .with_text(text)
            .with_size(kind.font_size());
        Self::with_id(kind, line)
    }

    pub fn paragraph(text: &str) -> Self {
        Self::text_block(BlockKind::Paragraph, text)
    }

    pub fn quote(text: &str) -> Self {
        Self::text_block(BlockKind::Quote, text)
    }

    pub fn callout(kind: CalloutKind, text: &str) -> Self {
        Self::text_block(BlockKind::Callout(kind), text)
    }

    pub fn heading(level: u8, text: &str) -> Self {
        Self::text_block(BlockKind::Heading(level.clamp(1, 6)), text)
    }

    pub fn bullet(indent: u8, text: &str) -> Self {
        Self::text_block(
            BlockKind::Bullet {
                indent: indent.min(MAX_LIST_INDENT),
            },
            text,
        )
    }

    pub fn numbered(indent: u8, text: &str) -> Self {
        Self::text_block(
            BlockKind::Numbered {
                indent: indent.min(MAX_LIST_INDENT),
            },
            text,
        )
    }

    pub fn checklist(indent: u8, done: bool, text: &str) -> Self {
        Self::text_block(
            BlockKind::Checklist {
                indent: indent.min(MAX_LIST_INDENT),
                done,
            },
            text,
        )
    }

    pub fn code_block(lang: Option<String>, text: &str) -> Self {
        let kind = BlockKind::CodeBlock { lang };
        let mut line = RichTextLine::new()
            .with_text(text)
            .with_size(kind.font_size())
            .with_mono();
        line.set_inline_formatting(false);
        Self::with_id(kind, line)
    }

    pub fn table(text: &str, visual: bool) -> Self {
        let kind = BlockKind::Table { visual };
        Self::with_id(
            kind.clone(),
            RichTextLine::new()
                .with_text(text)
                .with_size(kind.font_size())
                .with_mono(),
        )
    }

    /// Empty inner line keeps a uniform shape; never focused or edited.
    pub fn divider() -> Self {
        Self::with_id(
            BlockKind::Divider,
            RichTextLine::new().with_size(BlockKind::Divider.font_size()),
        )
    }

    /// A table of contents: its line holds the field's placeholder under the `field` mark that
    /// names it, which a document keeps and a layout draws the headings over. Never focused or
    /// edited.
    pub fn toc() -> Self {
        let placeholder = tilo_doc::schema::FIELD_PLACEHOLDER.to_string();
        let mut line = RichTextLine::new()
            .with_text(&placeholder)
            .with_size(BlockKind::Toc.font_size());
        line.set_marks(vec![MarkSpan::new(
            0..placeholder.len(),
            Mark::Field(tilo_doc::schema::FIELD_TOC.to_owned()),
        )]);
        Self::with_id(BlockKind::Toc, line)
    }

    pub fn text(&self) -> &str {
        self.line.value()
    }

    pub fn indent(&self) -> u8 {
        if self.kind.supports_indent() {
            self.kind.indent()
        } else {
            self.nesting
        }
    }

    pub fn set_indent(&mut self, depth: u8) {
        let depth = depth.min(MAX_LIST_INDENT);
        match &mut self.kind {
            BlockKind::Bullet { indent }
            | BlockKind::Numbered { indent }
            | BlockKind::Checklist { indent, .. } => {
                *indent = depth;
                self.nesting = 0;
            }
            _ => self.nesting = depth,
        }
    }

    pub fn same_code_group(&self, other: &Self) -> bool {
        matches!(self.kind, BlockKind::CodeBlock { .. })
            && self.kind == other.kind
            && self.code_group == other.code_group
            && self.indent() == other.indent()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockEditOp {
    TextSplice {
        block_id: String,
        start: usize,
        end: usize,
        text: String,
    },
    Insert {
        block_id: String,
        after: Option<String>,
        kind: String,
        text: String,
    },
    Delete {
        block_id: String,
    },
    Move {
        block_id: String,
        after: Option<String>,
    },
    SetKind {
        block_id: String,
        kind: String,
    },
    SetChecklist {
        block_id: String,
        done: bool,
    },
    SetNesting {
        block_id: String,
        depth: u8,
    },
    SetCodeGroup {
        block_id: String,
        group_id: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BlockSnapshot {
    id: String,
    kind: String,
    text: String,
    code_group: Option<String>,
    nesting: u8,
}

/// Display-only, bounded projection for a live page embed. The source CRDT
/// keeps only the stable UUID mark; hosts refresh this projection on sync.
/// The excerpt is the start of what the page says: a card shows a few lines of
/// it, a line per paragraph it breaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransclusionPreview {
    pub title: String,
    pub excerpt: String,
}

/// A picture being sized by dragging its handle: which block, where the
/// drag began and the width then, and the width it has reached, in logical
/// pixels at 1× text.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ImageResize {
    index: usize,
    start_x: f64,
    start_width: f64,
    width: u32,
}

struct ImageAttachment {
    source: String,
    editing: bool,
    command: std::rc::Rc<std::cell::Cell<Option<bool>>>,
    edit: Button,
    done: Button,
    node: Option<NodeId>,
    node_editing: bool,
}

impl ImageAttachment {
    fn new(id: &str, source: &str) -> Self {
        let command = std::rc::Rc::new(std::cell::Cell::new(None));
        let edit_command = command.clone();
        let done_command = command.clone();
        Self {
            source: source.into(),
            editing: false,
            node: None,
            node_editing: false,
            edit: Button::new(&format!("notes.image-edit:{id}"), "notes-image-edit")
                .on_open(move || edit_command.set(Some(true))),
            done: Button::new(&format!("notes.image-done:{id}"), "notes-image-done")
                .on_open(move || done_command.set(Some(false))),
            command,
        }
    }

    fn button(&self) -> &Button {
        if self.editing { &self.done } else { &self.edit }
    }
    fn button_mut(&mut self) -> &mut Button {
        if self.editing {
            &mut self.done
        } else {
            &mut self.edit
        }
    }

    fn laid_out_node(&self) -> Option<NodeId> {
        self.node.filter(|_| self.node_editing == self.editing)
    }

    fn placed_node(&self) -> Option<NodeId> {
        self.node
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashRequest {
    pub command: SlashHostCommand,
    pub block: String,
    pub text: String,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "independent editor interaction and lifecycle flags"
)]
pub struct BlockEditor {
    /// What it answers to ([`Widget::test_id`]): `block_editor` unless its owner names it.
    id: Option<String>,
    pub(crate) blocks: Vec<Block>,
    pub(crate) focused: Option<usize>,
    /// Decoupled from `focused` so the index survives blur/refocus.
    pub(crate) is_focused: bool,
    tab_navigation: bool,
    caret_paint_suppressed: bool,
    pub(crate) rect: Rect,
    text_scale: f64,
    handle: HandleMetrics,
    /// The text inset of the block lines: where a paragraph's text starts
    /// inside its line rect, and so the editor's one content edge.
    text_pad: f64,
    content_sized: bool,
    min_lines: u8,
    /// The view asked for the keyboard in this editor, and it has not taken it yet.
    focus_asked: bool,
    focus_prop: bool,
    /// The colour the words are painted in, where a view sets one (a slide's text box on its
    /// deck's ground); the theme's text ink unless said.
    ink: Option<vello::peniko::Color>,
    /// Reflow text blocks to the available width instead of giving each
    /// block a horizontally scrolling single line.
    wrap_lines: bool,
    compact_paragraph_spacing: bool,
    content_node: Option<NodeId>,
    layout_node: Option<NodeId>,
    stack_leaf: Box<BlockStackLeaf>,
    stack_boxes: Vec<StackBox>,
    /// The last stacking pass: each block's unrounded top relative to the
    /// editor, its height, the width it ran at, and the stack's total height.
    stack: BlockStack,
    /// The theme lines measure under, shared by all of them and replaced only
    /// when the theme's content changes.
    layout_theme: std::sync::Arc<Theme>,
    layout_theme_fingerprint: Option<u64>,
    #[cfg(test)]
    stack_measures: usize,
    read_only: bool,
    /// How the document's recorded changes are painted: as changes in their own colours, as
    /// marks in the text's ink, or not at all ([`Markup`]).
    markup: Markup,
    block_handles: bool,
    flush: bool,
    handle_reveal: handle_reveal::HandleReveal,
    mention_paint: Option<ui::widget::marks::MentionPaint>,
    /// How every line is aligned within the editor's width (a centred
    /// slide title); left unless the owner says otherwise.
    text_align: tilo_ui_base::richtext::TextAlign,
    /// The bound document's named styles, by the name a paragraph's style names: the look a
    /// paragraph set in one takes where it says nothing of its own.
    named_styles: std::collections::BTreeMap<String, styles::StyleLook>,
    font_scale: f32,
    /// How much larger the document reads than its own size: a zoom of 1 shows it as it is,
    /// and 2 sets every block twice as large and breaks the pages again.
    zoom: f32,
    marker_x_height: Option<(std::sync::Arc<()>, f64)>,
    #[cfg(test)]
    painted_blocks: usize,
    /// Code lines syntax-highlighted, for tests that a frame derives
    /// colours only for what changed.
    #[cfg(test)]
    highlighted_lines: usize,
    /// Formula previews whose source text was joined, for tests that a
    /// frame derives it only for what it paints.
    #[cfg(test)]
    formula_sources: usize,
    pub(crate) dirty: bool,
    paint_damage: ui::widget::paint_damage::PaintDamage,
    /// Where each line this draw painted past its own rect (a correction
    /// chip floats above or below its field), by block id.
    line_overhang: HashMap<String, Rect>,
    drawn_overhang: HashMap<String, Rect>,
    /// Where each visual table's focused cell painted in the last draw,
    /// by block id.
    table_focus_paint: HashMap<String, Rect>,
    drawn_table_focus: HashMap<String, Rect>,
    /// A table cell's text changed since the last layout: the table's line
    /// measures again, as its rows may have grown or shrunk.
    table_relayout: bool,
    /// Blocks came, went or changed their kind, depth or fence since the
    /// last layout: their lines are prepared and the stack measured again
    /// ([`Self::restack`]). No widget comes or goes with a block, so the
    /// host relayouts rather than rebuilding its tree.
    restack: bool,
    /// Which blocks the person may have changed since the owning model last
    /// asked ([`Self::take_edit_scope`]).
    edit_scope: EditScope,
    /// Set when the editor's widgets or layout nodes change (an image's
    /// button, the find bar, a new document); drained by
    /// `take_structure_dirty` so the host rebuilds taffy. A change to the
    /// block list alone is a [`Self::restack`].
    structure_dirty: bool,
    edit_pending: bool,
    /// Structural text replacement must flush as one host undo boundary even
    /// when triggered by a character key (which ordinary `TextInput` debounces).
    commit_pending: bool,
    inline_conversion: Option<inline_markdown::InlineConversion>,
    typing_to_settle: Option<inline_markdown::TypingToSettle>,
    pub(crate) last_mouse_pos: Point,
    /// `(block_idx, byte)` start of an in-flight cross-block selection
    /// drag. While set, `CursorMoved` paints selection bands across every
    /// block between start and pointer — the only way to extend a
    /// selection past a paragraph boundary, since a block's own
    /// `TextInput` drag only tracks x within its own rect.
    cross_block_drag_start: Option<(usize, usize)>,
    /// Furthest range touched this drag, so retreating (down then back
    /// up) knows which blocks to clear.
    cross_block_drag_touched: Option<(usize, usize)>,
    /// Canonical document-level selection. Per-line selections are only its
    /// painted representation; clipboard and replacement semantics read this.
    pub(crate) document_selection: Option<DocumentSelection>,
    /// Exact membership retained after a structural batch command. Text alone
    /// cannot distinguish an included empty last block from a column-zero end.
    retained_block_selection: Option<RetainedBlockSelection>,
    text_menu: text_menu::TextMenu,
    slash_menu: SlashMenu,
    /// Byte offset where `/` was typed. The query after it stays in the
    /// block as typed; `/<query>` is spliced back out on commit.
    slash_open_at: Option<usize>,
    slash_request: Option<SlashRequest>,
    link_popover: LinkPopover,
    /// Byte offset of the leading `[[`, spliced back out once a page
    /// is selected.
    link_open_at: Option<usize>,
    /// The popovers open while handling a key event, before a draw has the
    /// current glyph geometry.  Retaining the block + byte lets the overlay
    /// refresh against the actual rendered caret (and its real theme) just
    /// before it paints instead of guessing from a line edge.
    slash_anchor_caret: Option<(usize, usize)>,
    link_anchor_caret: Option<(usize, usize)>,
    mention_picker: crate::mention_picker::MentionPicker,
    mention_roster: Vec<tilo_ui_controls::widget::MentionCandidate>,
    mention_extra: Vec<tilo_ui_controls::widget::MentionCandidate>,
    /// Whether the owner painted the popovers itself this frame
    /// ([`Self::draw_overlay`]), so the window's overlay pass leaves them.
    popovers_painted: bool,
    overlay_viewport: Option<Rect>,
    popover_bounds: Option<Rect>,
    live_link_hits: Vec<(Rect, LinkTarget)>,
    /// How the references in the text read, and where each was painted.
    references: references::References,
    transclusion_previews: HashMap<PageId, TransclusionPreview>,
    transclusion_rects: Vec<Option<(Rect, Card)>>,
    /// How tall the card of each embed stands, by the block it is the whole of: what it shows of
    /// what it projects was measured at the width the stack laid it out at, and the stack starts
    /// from it when nothing has measured it yet.
    card_heights: HashMap<String, f32>,
    pending_transclusion_opens: Vec<PageId>,
    /// Where the links inside the cards painted last were painted, and what each names.
    card_links: Vec<(Rect, String)>,
    pending_resource_link_opens: Vec<String>,
    pending_external_link_opens: Vec<String>,
    /// Images pasted into the editor, for its host to store and place after
    /// the caret: the editor holds text, and an image becomes a block once
    /// the host keeps its bytes with the document.
    pub(crate) pasted_images: Vec<ImagePasteRequest>,
    /// Painted copy controls for fenced-code runs. Each tuple retains the
    /// inclusive block range so pointer and accessibility activation copy the
    /// exact source, including newlines, without touching document state.
    code_copy_hits: Vec<(Rect, usize, usize)>,
    copied_code_start: Option<usize>,
    copied_code_feedback: Option<(String, tilo_process_services::time::Instant)>,
    /// A freshly typed fence edits its language until Enter. The language is
    /// canonical block metadata; this only remembers the local input mode.
    opening_code_fence: Option<(String, Option<String>)>,
    /// Reordering begins only from the quiet six-dot handle, preserving normal
    /// text selection drags everywhere else in a block.
    block_drag: Option<BlockDrag>,
    block_drag_scroll: tilo_ui_base::reorder::ReorderController<usize>,
    tooltip_viewport: Option<Rect>,
    /// `Some`: backed by this Automerge block-Map list, bound per-line
    /// so edits sync. `None`: local-only (examples/tests).
    blocks_list: Option<ObjId>,
    local_author: Option<tilo_ui_base::permissions::MemberId>,
    kbd_sel_anchor: Option<(usize, usize)>,
    empty_hint: String,
    /// Reserved preview geometry for the final source line in each TeX/Typst
    /// fenced block. Source remains an ordinary CRDT-backed code line.
    formula_preview_rects: Vec<Option<Rect>>,
    table_preview_rects: Vec<Option<Rect>>,
    table_editors: HashMap<String, crate::block_editor_table::DocumentTable>,
    table_mode_controls: HashMap<String, TableModeControl>,
    /// Each block's accessibility row as the last frame built it, by
    /// position ([`Self::access_rows`]).
    access_rows: std::cell::RefCell<Vec<Option<AccessRow>>>,
    image_preview_rects: Vec<Option<Rect>>,
    image_store: Option<tilo_ui_base::ImageStore>,
    /// Where a picture pasted or dropped into the document goes: the host keeps its bytes and
    /// answers the address they are at, and the editor puts the picture in at the caret. Unset:
    /// the picture is left to the host as an [`ImagePasteRequest`], which places it itself.
    pub(crate) image_inserter: Option<ImageInserter>,
    /// The view's `image` event: a picture written into the document names it, by its name and
    /// the address its bytes are at, as one part of the same gesture the edit is.
    pub(crate) image_event: Option<tilo_ui_base::component::Event>,
    link_pages_offered: bool,
    host_commands: Vec<SlashHostCommand>,
    view_commands: Vec<String>,
    view_command: Option<Box<dyn FnMut(&str)>>,
    /// Retain decoded dimensions even if the bounded image cache evicts pixels.
    /// Layout must not alternate between a placeholder and the actual aspect ratio.
    image_dimensions: HashMap<String, (u32, u32)>,
    image_resize: Option<ImageResize>,
    image_attachments: HashMap<String, ImageAttachment>,
    viewport_height: Option<f64>,
    formula_chrome: Vec<Option<FormulaChrome>>,
    visual_formulas: HashMap<usize, VisualFormulaState>,
    visual_formula_focus: Option<usize>,
    preferred_formula_mode: tilo_ui_math::FormulaMode,
    /// Canonical binding stays read-only even after its last block is removed.
    canonical_existing: bool,
    /// An empty canonical list has a local paragraph until the first effective edit.
    canonical_empty: bool,
    interception_before: Option<Vec<BlockSnapshot>>,
    /// The block the person last edited here, and when: what someone else wrote there before then
    /// no longer glows as theirs.
    edited_at: Option<(String, tilo_process_services::time::Instant)>,
    /// Operations initiated by a synthetic accessibility control. Unlike
    /// pointer/key input there is no enclosing window event for `MainPanel` to
    /// drain, so retain them until the app's next sync dispatches the same
    /// action-owned delta.
    pending_semantic_ops: Vec<BlockEditOp>,
    replace_enabled: bool,
    find_replace: Option<FindReplace>,
    /// The text the window's search last found in
    /// ([`ui::widget::find_bar::Findable::content_revision`]): a replacement of
    /// one of its matches is refused once the text moved on.
    find_revision: u64,
    find_matches: Vec<FindMatch>,
    find_active: Option<usize>,
    window_find: bool,
    find_reveal: bool,
    /// The heading a view last asked the editor to show (`reveal`), as it asked: the ask it
    /// answers again only when it changes.
    revealed: Option<String>,
    /// The block last asked for by its place (`reveal`), as it was asked: a view asking for a
    /// heading again after it is not asking for that heading anew.
    revealed_block: Option<String>,
    /// The formatting a view last asked for (`format`), as it asked: the ask it answers again
    /// only when it changes.
    asked_format: Option<String>,
    /// Whether an ask the view made since changed how the document reads — a run marked, a
    /// look set — so the owner takes the rich text again although the words and paragraphs
    /// stand as they did.
    pub(crate) formatted: bool,
    /// The picture a view last asked to write in at the caret (`insert`), as it asked: the ask
    /// it answers again only when it changes.
    insert_ask: Option<String>,
    /// The block a view last asked to make a link to the record it made from it (`link`), as it
    /// asked: the ask it answers again only when it changes.
    link_ask: Option<String>,
    /// The block the slash menu's last page was chosen in: the block the view names again with
    /// `link` once it made the page, which reads as that page from then on.
    page_block: Option<String>,
    /// The paper the document is set on, when a view asks for pages: the stack breaks the
    /// blocks into sheets and the draw puts the paper, the header and the footer under them.
    pages: Option<Pages>,
    /// The view asking how many sheets the document fills (`page_count`), and the count it was
    /// last told: a layout that fills the same number says nothing.
    page_count_event: Option<tilo_ui_base::component::Event>,
    published_page_count: Option<i64>,
    /// The view asking which sheet the caret stands on (`page_shown`), and the sheet it was last
    /// told: a caret that stays on its sheet says nothing.
    page_shown_event: Option<tilo_ui_base::component::Event>,
    published_page_shown: Option<i64>,
    /// Presence keys from the host whose model owns the blocks
    /// ([`Self::set_presence_key`]); the editor's own block-id keys otherwise.
    presence_key: Option<present::PresenceKeyFn>,
    pub(super) body: Option<crate::block_editor_body::BodyBinding>,
    /// Whether the document's spelling is checked as a person types, as its view says; the kind's
    /// and the person's preference when nothing is said.
    spellcheck: Option<bool>,
    /// The dictionary the document is checked against, as its view says; the person's own when
    /// nothing is said.
    spell_language: Option<String>,
}

/// What a `reveal` that names a block by its place in the document starts with (`¶5:1`, counted
/// from 0); a heading's place among the headings is the bare number.
const BLOCK_PLACE: char = '¶';

/// Structural command membership, invalidated until a local editing gesture.
enum RetainedBlockSelection {
    Active(Vec<String>),
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FindMatch {
    block: usize,
    start: usize,
    end: usize,
}

#[derive(Clone, Debug)]
pub struct FindReplaceTarget {
    pub block: BlockContent,
    pub start_byte: usize,
    pub end_byte: usize,
}

#[derive(Clone, Debug)]
pub enum FindReplace {
    One(FindReplaceTarget, String),
    All(FindReplaceBatch),
}

/// One search snapshot, with byte ranges into its blocks.
#[derive(Clone, Debug)]
pub struct FindReplaceBatch {
    pub blocks: Vec<BlockContent>,
    pub matches: Vec<(usize, std::ops::Range<usize>)>,
    pub replacement: String,
}

const CODE_HEADER_HEIGHT: f64 = 28.0;
/// How far a code run's ground reaches above its first line's header and
/// below its last line: 4 px stays inside the inter-block gap, never
/// overlapping a neighbour.
const CODE_PAD_Y: f64 = 4.0;
const FORMULA_BLOCK_MIN_HEIGHT: f32 = 164.0;
const FORMULA_VISUAL_MIN_HEIGHT: f32 = 132.0;
const FORMULA_HEADER_HEIGHT: f64 = 28.0;
const FORMULA_SOURCE_HEIGHT: f64 = 24.0;
const FORMULA_PREVIEW_GAP: f64 = 6.0;
const TABLE_ROW_HEIGHT: f64 = 34.0;
const TRANSCLUSION_MIN_HEIGHT: f32 = 76.0;

/// Where the person writes, as [`BlockEditor::typing_caret`] hands it back: the block, the words
/// it held, and the caret in them, in bytes.
pub(super) struct TypingCaret {
    block: usize,
    text: String,
    at: usize,
}

/// The caret `at` in `before`, in the text `after` the same words stand in once the change
/// between them is applied: the smallest splice, as the store applies it
/// ([`tilo_actions::splice_between`]), moves a place after what it changed by what it wrote and
/// removed, keeps a place before it, and puts one inside it after the words it wrote. A place
/// past what `after` holds stands at its end.
fn map_caret(before: &str, at: usize, after: &str) -> usize {
    let Some(splice) = tilo_actions::splice_between(before, after) else {
        return at.min(after.len());
    };
    let caret = before
        .char_indices()
        .take_while(|(byte, _)| *byte < at)
        .count();
    let wrote = splice.insert.chars().count();
    let changed = splice.at.saturating_add(splice.delete);
    let mapped = if caret < splice.at {
        caret
    } else if caret >= changed {
        caret.saturating_sub(splice.delete).saturating_add(wrote)
    } else {
        splice.at.saturating_add(wrote)
    };
    after
        .char_indices()
        .nth(mapped)
        .map_or(after.len(), |(byte, _)| byte)
}

impl BlockEditor {
    /// Starts with one empty paragraph — there must be a block to focus.
    pub fn new() -> Self {
        tilo_ui_base::i18n::I18nManager::register_widget_messages();
        let mut s = Self {
            id: None,
            blocks: Vec::new(),
            focused: None,
            is_focused: false,
            tab_navigation: false,
            caret_paint_suppressed: false,
            rect: Rect::ZERO,
            text_scale: 1.0,
            handle: HandleMetrics::default(),
            text_pad: 0.0,
            content_sized: false,
            min_lines: 0,
            focus_asked: false,
            focus_prop: false,

            wrap_lines: false,
            compact_paragraph_spacing: false,
            marker_x_height: None,
            content_node: None,
            layout_node: None,
            stack_leaf: Box::new(BlockStackLeaf {
                editor: std::ptr::null_mut(),
            }),
            stack_boxes: Vec::new(),
            stack: BlockStack::default(),
            layout_theme: std::sync::Arc::new(Theme::dark()),
            layout_theme_fingerprint: None,
            #[cfg(test)]
            stack_measures: 0,
            read_only: false,
            markup: Markup::All,
            block_handles: true,
            flush: false,
            handle_reveal: handle_reveal::HandleReveal::default(),
            mention_paint: None,
            text_align: tilo_ui_base::richtext::TextAlign::Left,
            named_styles: std::collections::BTreeMap::new(),
            ink: None,
            font_scale: 1.0,
            zoom: 1.0,
            #[cfg(test)]
            painted_blocks: 0,
            #[cfg(test)]
            highlighted_lines: 0,
            #[cfg(test)]
            formula_sources: 0,
            dirty: true,
            paint_damage: ui::widget::paint_damage::PaintDamage::default(),
            line_overhang: HashMap::new(),
            drawn_overhang: HashMap::new(),
            table_focus_paint: HashMap::new(),
            drawn_table_focus: HashMap::new(),
            table_relayout: false,
            restack: false,
            structure_dirty: true,
            edit_pending: false,
            edit_scope: EditScope::Anywhere,
            commit_pending: false,
            inline_conversion: None,
            typing_to_settle: None,
            last_mouse_pos: Point::ZERO,
            cross_block_drag_start: None,
            cross_block_drag_touched: None,
            document_selection: None,
            retained_block_selection: None,
            text_menu: text_menu::TextMenu::default(),
            slash_menu: SlashMenu::new(),
            slash_open_at: None,
            slash_request: None,
            link_popover: LinkPopover::new(),
            link_open_at: None,
            slash_anchor_caret: None,
            link_anchor_caret: None,
            mention_picker: crate::mention_picker::MentionPicker::default(),
            mention_roster: Vec::new(),
            mention_extra: Vec::new(),
            popovers_painted: false,
            overlay_viewport: None,
            popover_bounds: None,
            live_link_hits: Vec::new(),
            references: references::References::default(),
            transclusion_previews: HashMap::new(),
            transclusion_rects: Vec::new(),
            card_heights: HashMap::new(),
            pending_transclusion_opens: Vec::new(),
            card_links: Vec::new(),
            pending_resource_link_opens: Vec::new(),
            pending_external_link_opens: Vec::new(),
            pasted_images: Vec::new(),
            code_copy_hits: Vec::new(),
            copied_code_start: None,
            copied_code_feedback: None,
            opening_code_fence: None,
            block_drag: None,
            block_drag_scroll: tilo_ui_base::reorder::ReorderController::new(),
            tooltip_viewport: None,
            blocks_list: None,
            local_author: None,
            kbd_sel_anchor: None,
            empty_hint: widget_text("block-editor-empty"),
            formula_preview_rects: Vec::new(),
            table_preview_rects: Vec::new(),
            table_editors: HashMap::new(),
            table_mode_controls: HashMap::new(),
            access_rows: std::cell::RefCell::new(Vec::new()),
            image_preview_rects: Vec::new(),
            image_store: None,
            image_inserter: None,
            image_event: None,
            link_pages_offered: false,
            host_commands: Vec::new(),
            view_commands: Vec::new(),
            view_command: None,
            image_dimensions: HashMap::new(),
            image_resize: None,
            viewport_height: None,
            image_attachments: HashMap::new(),
            formula_chrome: Vec::new(),
            visual_formulas: HashMap::new(),
            visual_formula_focus: None,
            preferred_formula_mode: tilo_ui_math::FormulaMode::Visual,
            canonical_existing: false,
            canonical_empty: false,
            interception_before: None,
            edited_at: None,
            pending_semantic_ops: Vec::new(),
            replace_enabled: false,
            find_replace: None,
            find_revision: 0,
            find_matches: Vec::new(),
            find_active: None,
            window_find: false,
            find_reveal: false,
            revealed: None,
            revealed_block: None,
            asked_format: None,
            formatted: false,
            insert_ask: None,
            link_ask: None,
            page_block: None,
            pages: None,
            page_count_event: None,
            published_page_count: None,
            page_shown_event: None,
            published_page_shown: None,
            presence_key: None,
            body: None,
            spellcheck: None,
            spell_language: None,
        };
        s.blocks.push(Block::paragraph(""));
        s
    }

    #[must_use]
    pub fn with_id(mut self, id: &str) -> Self {
        self.id = Some(id.to_owned());
        self
    }

    #[must_use]
    pub fn with_empty_hint(mut self, hint: &str) -> Self {
        self.empty_hint = hint.to_string();
        self
    }

    #[must_use]
    pub fn with_wrap_lines(mut self, wrap: bool) -> Self {
        self.wrap_lines = wrap;
        self
    }

    #[must_use]
    pub fn with_compact_paragraph_spacing(mut self, compact: bool) -> Self {
        self.compact_paragraph_spacing = compact;
        self
    }

    pub fn set_empty_hint(&mut self, hint: &str) {
        self.empty_hint = hint.to_string();
    }

    /// Restrict tooltip targets to the host's visible document viewport.
    /// Hosts must refresh this after scrolling or resizing, using the same
    /// window-coordinate clip as painting (including the handle gutter).
    pub fn set_tooltip_viewport(&mut self, viewport: Option<Rect>) {
        self.tooltip_viewport = viewport;
    }

    /// The height of the host's visible document area (a scrolling host's
    /// viewport, not the editor's content extent). An image preview is
    /// never taller than [`IMAGE_VIEWPORT_FRACTION`] of it, so a large
    /// picture leaves a margin to see and drag past it. Hosts refresh it before
    /// layout; returns whether it changed, so a host can lay out again.
    pub fn set_viewport_height(&mut self, height: Option<f64>) -> bool {
        let height = height.filter(|height| height.is_finite() && *height > 0.0);
        let changed = self.viewport_height != height;
        self.viewport_height = height;
        changed
    }

    pub fn empty_hint(&self) -> &str {
        &self.empty_hint
    }

    /// Note the blocks as they are before an edit, unless an earlier edit the
    /// owner has not taken yet is already noted.
    fn begin_edit(&mut self) {
        if let Some(block) = self.focused.and_then(|index| self.blocks.get(index)) {
            self.edited_at = Some((block.id.clone(), tilo_process_services::time::now()));
        }
        if self.interception_before.is_none() {
            self.interception_before = Some(self.block_snapshot());
        }
    }

    /// The user's edits since the owner last took them, as semantic block
    /// operations for the owner to submit as actions. The editor never
    /// writes the document itself.
    pub fn take_edit_ops(&mut self) -> Vec<BlockEditOp> {
        let Some(before) = self.interception_before.take() else {
            return Vec::new();
        };
        let after = self.block_snapshot();
        if self.canonical_empty && before != after {
            self.canonical_empty = false;
            semantic_block_ops(&[], &after)
        } else {
            semantic_block_ops(&before, &after)
        }
    }

    pub fn take_pending_semantic_ops(&mut self) -> Vec<BlockEditOp> {
        std::mem::take(&mut self.pending_semantic_ops)
    }

    fn block_snapshot(&self) -> Vec<BlockSnapshot> {
        self.blocks
            .iter()
            .map(|block| BlockSnapshot {
                id: block.id.clone(),
                kind: kind_to_str(&block.kind),
                text: block.text().to_string(),
                code_group: block.code_group.clone(),
                nesting: block.nesting,
            })
            .collect()
    }

    pub fn from_markdown(md: &str) -> Self {
        let mut editor = Self::new();
        editor.blocks.clear();
        // The writer separates paragraphs with two newlines. An empty
        // opening paragraph is a place to type before a quote or signature.
        let mut rest = md;
        while let Some(after) = rest.strip_prefix("\n\n") {
            editor.blocks.push(Block::paragraph(""));
            rest = after;
        }
        let mut lines = rest.split('\n').peekable();
        while let Some(line) = lines.next() {
            if line.trim().is_empty() {
                continue;
            }
            let (depth, body) = parse_list_indent(line);
            if depth > 0
                && !body.starts_with("- ")
                && !body.starts_with("* ")
                && strip_ordered_prefix(body).is_none()
            {
                let mut nested = body.to_string();
                while let Some(next) = lines.peek().copied() {
                    if !next.trim().is_empty() && parse_list_indent(next).0 < depth {
                        break;
                    }
                    let _ = lines.next();
                    nested.push('\n');
                    let mut content = next;
                    for _ in 0..depth {
                        content = content
                            .strip_prefix("  ")
                            .or_else(|| content.strip_prefix('\t'))
                            .unwrap_or(content);
                    }
                    nested.push_str(content);
                }
                for mut block in Self::from_markdown(&nested).blocks {
                    block.set_indent(block.indent().saturating_add(depth));
                    editor.blocks.push(block);
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("```") {
                let lang = if rest.is_empty() {
                    None
                } else {
                    Some(rest.to_string())
                };
                let mut body: Vec<&str> = Vec::new();
                for next in lines.by_ref() {
                    if next == "```" {
                        break;
                    }
                    body.push(next);
                }
                let mut block = Block::code_block(lang, &body.join("\n"));
                block.code_group = Some(block.id.clone());
                editor.blocks.push(block);
                continue;
            }
            // Three hyphens only, for byte-stable round-trip.
            if line == "---" {
                editor.blocks.push(Block::divider());
                continue;
            }
            // A table of contents is a field block, drawn live: its line is the Markdown
            // `[TOC]`, which is also what it is written back as.
            if line.trim().eq_ignore_ascii_case(tilo_doc::schema::TOC_LINE) {
                editor.blocks.push(Block::toc());
                continue;
            }
            if let Some(kind) = line.strip_prefix('>').and_then(CalloutKind::from_marker) {
                let mut body: Vec<&str> = Vec::new();
                while let Some(quoted) = lines.peek().and_then(|next| next.strip_prefix('>')) {
                    body.push(quoted.strip_prefix(' ').unwrap_or(quoted));
                    let _ = lines.next();
                }
                editor.blocks.push(Block::callout(kind, &body.join("\n")));
                continue;
            }
            if let Some(first) = line.strip_prefix("> ") {
                let mut quote = first.to_owned();
                while let Some(next) = lines.peek().and_then(|line| line.strip_prefix("> ")) {
                    if CalloutKind::from_marker(next).is_some() {
                        break;
                    }
                    quote.push('\n');
                    quote.push_str(next);
                    let _ = lines.next();
                }
                editor.blocks.push(Block::quote(&quote));
                continue;
            }
            // Checklist must be checked before bullet: `- [ ]` also
            // matches the bullet prefix `- `.
            let (indent, body) = parse_list_indent(line);
            if let Some(check_body) = body
                .strip_prefix("- [ ] ")
                .or_else(|| body.strip_prefix("* [ ] "))
            {
                editor
                    .blocks
                    .push(Block::checklist(indent, false, check_body));
                continue;
            }
            if let Some(check_body) = body
                .strip_prefix("- [x] ")
                .or_else(|| body.strip_prefix("* [x] "))
                .or_else(|| body.strip_prefix("- [X] "))
                .or_else(|| body.strip_prefix("* [X] "))
            {
                editor
                    .blocks
                    .push(Block::checklist(indent, true, check_body));
                continue;
            }
            if let Some(bullet_body) = body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
                editor.blocks.push(Block::bullet(indent, bullet_body));
                continue;
            }
            if let Some(num_body) = strip_ordered_prefix(body) {
                editor.blocks.push(Block::numbered(indent, num_body));
                continue;
            }
            // Headings are never indented — use the raw `line`, not `body`.
            if let Some((level, prefix_len)) = heading_markdown_prefix(line) {
                editor.blocks.push(Block::heading(
                    level,
                    line.get(prefix_len..).unwrap_or_default(),
                ));
            } else {
                editor.blocks.push(Block::paragraph(line));
            }
        }
        if editor.blocks.is_empty() {
            editor.blocks.push(Block::paragraph(""));
        }
        editor
    }

    /// Inverse of `from_markdown`; round-trip is byte-stable.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let ordinals = numbered_ordinals(&self.blocks);
        for (i, b) in self.blocks.iter().enumerate() {
            if i > 0 {
                out.push_str("\n\n");
            }
            let start = out.len();
            match &b.kind {
                BlockKind::Paragraph | BlockKind::Table { .. } => out.push_str(b.text()),
                BlockKind::Quote => {
                    out.push_str("> ");
                    out.push_str(&b.text().replace('\n', "\n> "));
                }
                BlockKind::Callout(kind) => {
                    out.push_str("> ");
                    out.push_str(&kind.marker());
                    if !b.text().is_empty() {
                        for line in b.text().split('\n') {
                            out.push_str("\n> ");
                            out.push_str(line);
                        }
                    }
                }
                BlockKind::Heading(1) => {
                    out.push_str("# ");
                    out.push_str(b.text());
                }
                BlockKind::Heading(2) => {
                    out.push_str("## ");
                    out.push_str(b.text());
                }
                BlockKind::Heading(level) => {
                    out.push_str(&"#".repeat(usize::from((*level).clamp(3, 6))));
                    out.push(' ');
                    out.push_str(b.text());
                }
                BlockKind::Bullet { indent } => {
                    push_indent(&mut out, *indent);
                    out.push_str("- ");
                    out.push_str(b.text());
                }
                BlockKind::Numbered { indent } => {
                    push_indent(&mut out, *indent);
                    let _ = write!(out, "{}. ", ordinals.get(i).copied().unwrap_or(0).max(1));
                    out.push_str(b.text());
                }
                BlockKind::Checklist { indent, done } => {
                    push_indent(&mut out, *indent);
                    out.push_str(if *done { "- [x] " } else { "- [ ] " });
                    out.push_str(b.text());
                }
                BlockKind::CodeBlock { lang } => {
                    out.push_str("```");
                    if let Some(l) = lang {
                        out.push_str(l);
                    }
                    out.push('\n');
                    out.push_str(b.text());
                    out.push_str("\n```");
                }
                BlockKind::Divider => {
                    out.push_str("---");
                }
                BlockKind::Toc => {
                    out.push_str(tilo_doc::schema::TOC_LINE);
                }
            }
            if b.nesting > 0 {
                let content = out.split_off(start);
                for (index, line) in content.split('\n').enumerate() {
                    if index > 0 {
                        out.push('\n');
                    }
                    push_indent(&mut out, b.nesting);
                    out.push_str(line);
                }
            }
        }
        out.push('\n');
        out
    }

    /// Drains per-block + edit-pending dirty; `structure_dirty` is only
    /// peeked here, and stays set until `take_structure_dirty`.
    pub fn is_dirty(&mut self) -> bool {
        for b in &mut self.blocks {
            if b.line.take_dirty().is_some() {
                self.edit_pending = true;
            }
        }
        let was = self.edit_pending || self.structure_dirty;
        self.edit_pending = false;
        was
    }

    pub fn is_focused(&self) -> bool {
        self.is_focused
    }

    /// Ask for the keyboard in this editor, as a view does for the box it just made or the box a
    /// person opened: the host focuses it as the tree it built is laid out.
    pub fn request_focus(&mut self) {
        self.focus_asked = true;
    }

    pub fn suppress_caret_paint(&mut self, suppressed: bool) {
        self.caret_paint_suppressed = suppressed;
    }

    pub fn set_focus(&mut self, focused: bool) {
        if focused != self.is_focused {
            self.tab_navigation = false;
        }
        if !focused && self.mention_picker.is_open() {
            self.mention_picker.close();
            self.dirty = true;
        }
        if focused && self.read_only {
            return;
        }
        if focused
            && self
                .table_editors
                .values()
                .any(|table| table.projected_focus().is_some())
        {
            self.is_focused = true;
            for block in &mut self.blocks {
                block.line.set_focus(false);
            }
            self.dirty = true;
            return;
        }
        if !focused {
            for table in self.table_editors.values_mut() {
                table.blur_projection();
            }
        }
        if !focused && self.take_block_drag().is_some() {
            self.dirty = true;
        }
        if focused == self.is_focused {
            // The host may transfer focus from the registered line to this
            // aggregate editor, blurring that line before calling us.
            if let Some(block) = self.focused.and_then(|index| self.blocks.get_mut(index))
                && block.line.is_focused() != focused
            {
                block.line.set_focus(focused);
                self.dirty = true;
            }
            return;
        }
        self.is_focused = focused;
        if focused {
            if self.focused.is_none() && self.visual_formula_focus.is_none() {
                self.focused = Some(0);
            }
            if let Some(idx) = self.focused
                && let Some(b) = self.blocks.get_mut(idx)
            {
                b.line.set_focus(true);
            }
        } else {
            self.visual_formula_focus = None;
            if let Some(idx) = self.focused
                && let Some(b) = self.blocks.get_mut(idx)
            {
                b.line.set_focus(false);
            }
        }
        self.dirty = true;
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn content_bottom(&self) -> f64 {
        (0..self.blocks.len())
            .filter_map(|index| self.block_paint_rect(index).map(|rect| rect.y1))
            .fold(self.rect.y0, f64::max)
    }

    fn block_paint_rect(&self, index: usize) -> Option<Rect> {
        let block = self.blocks.get(index)?;
        let mut rect = block.line.get_rect();
        rect.x0 = content_edge(
            rect,
            prefix_gutter_for(&block.kind) * self.text_scale,
            block.line.text_inset(&self.layout_theme),
        );
        rect.y0 -= code_header_height(&self.blocks, index, self.text_scale);
        for preview in [
            &self.formula_preview_rects,
            &self.table_preview_rects,
            &self.image_preview_rects,
        ] {
            if let Some(Some(preview)) = preview.get(index) {
                rect = rect.union(*preview);
            }
        }
        if let Some(Some((preview, _))) = self.transclusion_rects.get(index) {
            rect = rect.union(*preview);
        }
        Some(rect)
    }

    fn paint_extent(&self) -> Rect {
        self.line_overhang
            .values()
            .chain(self.table_focus_paint.values())
            .fold(self.rect, |extent, painted| extent.union(*painted))
    }

    pub fn blocks_mut(&mut self) -> &mut Vec<Block> {
        self.edit_scope = EditScope::Anywhere;
        &mut self.blocks
    }

    /// Which blocks the person may have changed since the last call: a host
    /// that owns the document compares only those with what it presented.
    /// Plain typing in a paragraph names that paragraph and its neighbours;
    /// anything else (a structural edit, a pointer, an action, direct access
    /// to the blocks) may have changed any block.
    pub fn take_edit_scope(&mut self) -> EditScope {
        std::mem::replace(&mut self.edit_scope, EditScope::Nothing)
    }

    pub fn note_edit_anywhere(&mut self) {
        self.edit_scope = EditScope::Anywhere;
    }

    /// Blocks came, went or changed their kind, depth or fence: lay the
    /// stack out again before the next frame. No widget comes or goes with a
    /// block, so the host relayouts instead of rebuilding its tree, and the
    /// editor's damage says what moved.
    pub(super) fn restack(&mut self) {
        self.restack = true;
        self.dirty = true;
        self.apply_spelling();
    }

    /// Check the document's spelling as its view says, or against the dictionary it names: each
    /// of its lines is checked so, and a line made later is too.
    pub fn set_spelling(&mut self, on: Option<bool>, language: Option<&str>) {
        self.spellcheck = on;
        let changed = match (self.spell_language.as_deref(), language) {
            (_, None) => false,
            (Some(now), Some(wanted)) => now != wanted,
            (None, Some(_)) => true,
        };
        if let Some(language) = language {
            if changed {
                self.spell_language = Some(language.to_owned());
            }
        } else {
            self.spell_language = None;
        }
        self.apply_spelling();
    }

    /// The spelling setting every line of the document takes.
    fn apply_spelling(&mut self) {
        for block in &mut self.blocks {
            let line = block.line.inner_mut();
            if let Some(on) = self.spellcheck {
                line.set_spellcheck(Some(on));
            }
            if let Some(language) = self.spell_language.as_deref() {
                if line.spell_language() != language {
                    line.set_spell_language(language);
                }
            }
        }
    }

    /// The block the person writes in and the words into it, when the keyboard is in this
    /// editor: what a document another wrote into keeps, so their typing stays where they made
    /// it and goes on from there.
    pub(super) fn typing_caret(&self) -> Option<TypingCaret> {
        if !self.is_focused {
            return None;
        }
        let index = self.focused?;
        let block = self.blocks.get(index)?;
        Some(TypingCaret {
            block: index,
            text: block.text().to_owned(),
            at: block.line.cursor_pos(),
        })
    }

    /// Put the keyboard back at `caret` after [`Self::set_blocks`] showed a document that
    /// changed under it, the caret mapped through the same splice the store applies
    /// ([`map_caret`]): words written or removed before it move it, so typing goes on right
    /// after what the person had typed; one whose block is gone goes to the last block.
    pub(super) fn restore_typing(&mut self, caret: TypingCaret) {
        let block = caret.block.min(self.blocks.len().saturating_sub(1));
        let at = self.blocks.get(block).map_or(0, |block| {
            map_caret(&caret.text, caret.at, block.line.value())
        });
        self.focused = Some(block);
        self.is_focused = true;
        if let Some(block) = self.blocks.get_mut(block) {
            block.line.set_focus(true);
            block.line.set_cursor_pos(at);
        }
        self.dirty = true;
    }

    pub fn set_blocks(&mut self, blocks: Vec<Block>) {
        self.edit_scope = EditScope::Anywhere;
        self.blocks = blocks;
        if self.blocks.is_empty() {
            self.blocks.push(Block::paragraph(""));
        }
        self.style_changes();
        self.apply_spelling();
        self.focused = None;
        self.is_focused = false;
        self.retained_block_selection = None;
        self.document_selection = None;
        self.cross_block_drag_start = None;
        self.cross_block_drag_touched = None;
        self.kbd_sel_anchor = None;
        self.formula_preview_rects.clear();
        self.table_preview_rects.clear();
        self.formula_chrome.clear();
        self.visual_formulas.clear();
        self.visual_formula_focus = None;
        self.restack();
    }

    /// Paint the document's recorded changes the way the person reads them ([`Markup`]).
    pub(super) fn set_markup(&mut self, markup: Markup) {
        if self.markup == markup {
            return;
        }
        self.markup = markup;
        self.style_changes();
        self.dirty = true;
    }

    /// How the document's recorded changes are painted, on every line.
    fn style_changes(&mut self) {
        let style = match self.markup {
            Markup::Simple => ChangeStyle::Plain,
            Markup::All | Markup::None => ChangeStyle::Marked,
        };
        for block in &mut self.blocks {
            block.line.set_change_style(style);
        }
    }

    /// Show the blocks without taking input or focus: a read-only view of
    /// rich text (a sent message, a comment reply).
    #[must_use]
    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.set_read_only(read_only);
        self
    }

    /// The handle gutter of a block document: the gutter its drag handles hang in, outside the text
    /// column, as wide as a handle and the gap to the text. Zero when the editor shows no handles.
    /// A page that holds the editor keeps its one content gutter outside this gutter: it places the
    /// editor's rect on its gutter and lines its title and metadata up with the text
    /// ([`Self::text_inset`] in from the rect), so a hovered handle stands a full gutter clear of
    /// the sidebar or window edge.
    pub fn handle_gutter(&self, theme: &Theme) -> f64 {
        if self.block_handles && !self.read_only {
            let handle = HandleMetrics::from_tokens(&theme.tokens.spacing, &theme.tokens.metrics);
            handle.width + handle.gap
        } else {
            0.0
        }
    }

    /// How far a paragraph's text starts inside the editor's rect: the
    /// handle gutter (when shown) or the lines' own text inset, whichever
    /// is wider. Every block kind starts at this edge, so a host lines a
    /// title, a caption or a composer's controls up with it instead of
    /// measuring a laid-out caret.
    pub fn text_inset(&self, theme: &Theme) -> f64 {
        let line = self.blocks.first().map_or_else(
            || RichTextLine::new().text_inset(theme),
            |b| b.line.text_inset(theme),
        );
        line.max(self.handle_gutter(theme))
    }

    /// Show or hide the drag handle beside each block. A composer or a
    /// read-only row has none: its blocks are not rearranged by dragging.
    #[must_use]
    pub fn with_block_handles(mut self, shown: bool) -> Self {
        self.block_handles = shown;
        self
    }

    /// Set the text flush with the editor's edge, without the document's inset: a read-only
    /// body under a name, a quote or chips, all starting at one edge.
    #[must_use]
    pub fn with_flush_text(mut self) -> Self {
        self.flush = true;
        self
    }

    /// Paint mentions in the colours `paint` gives each member.
    pub fn set_mention_paint(&mut self, paint: Option<ui::widget::marks::MentionPaint>) {
        self.set_owner_mention_paint(paint);
    }

    fn apply_mention_paint(&mut self, paint: Option<ui::widget::marks::MentionPaint>) {
        for block in &mut self.blocks {
            block.line.set_mention_paint(paint.clone());
        }
        self.mention_paint = paint;
        self.dirty = true;
    }

    pub(crate) fn mention_paint(&self) -> Option<&ui::widget::marks::MentionPaint> {
        self.mention_paint.as_ref()
    }

    pub fn insert_text(&mut self, text: &str) -> bool {
        self.insert_marked(text, None, "")
    }

    /// Put a mention of the member `id`, shown as `label` (`@Ada`), at
    /// the caret of the focused block, followed by a space. The label is one
    /// marked run, so it reads back as a reference, not as text that happens
    /// to start with `@`.
    pub fn insert_mention(&mut self, id: &tilo_actions::MemberId, label: &str) -> bool {
        self.insert_marked(label, Some(Mark::Mention(id.clone())), " ")
    }

    #[must_use]
    pub fn text_before_caret(&self) -> Option<&str> {
        let block = self.focused.and_then(|index| self.blocks.get(index))?;
        let text = block.line.value();
        text.get(..block.line.cursor_pos().min(text.len()))
    }

    /// Select the `bytes` before the caret in the focused block, so the next
    /// insertion replaces them (the typed `@ad` a picked mention replaces).
    pub fn select_before_caret(&mut self, bytes: usize) {
        let Some(block) = self.focused.and_then(|index| self.blocks.get_mut(index)) else {
            return;
        };
        let caret = block.line.cursor_pos().min(block.line.value().len());
        let start = block
            .line
            .value()
            .floor_char_boundary(caret.saturating_sub(bytes));
        block.line.inner_mut().set_selection(start, caret);
        self.dirty = true;
    }

    fn insert_marked(&mut self, text: &str, mark: Option<Mark>, after: &str) -> bool {
        if text.is_empty() || self.read_only {
            return false;
        }
        let Some(index) = self.focused.filter(|index| *index < self.blocks.len()) else {
            return false;
        };
        self.edit_scope
            .widen(EditScope::Blocks(index..index.saturating_add(1)));
        let Some(block) = self.blocks.get_mut(index) else {
            return false;
        };
        let line = &mut block.line;
        let value = line.value().to_owned();
        let (start, end) = line
            .selection_range()
            .filter(|(start, end)| start < end)
            .unwrap_or_else(|| {
                let at = line.cursor_pos().min(value.len());
                (at, at)
            });
        let (start, end) = (
            value.floor_char_boundary(start),
            value.floor_char_boundary(end.max(start)),
        );
        let mut next = value;
        next.replace_range(start..end, &format!("{text}{after}"));
        let inserted = text.len().saturating_add(after.len());
        let mut spans = line.marks().to_vec();
        ui::widget::marks::shift_after_edit(&mut spans, start, inserted, end - start);
        if let Some(mark) = mark {
            spans.push(MarkSpan::new(start..start.saturating_add(text.len()), mark));
        }
        line.set_text(&next);
        line.set_marks(spans);
        line.set_cursor_pos(start.saturating_add(inserted));
        self.dirty = true;
        true
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        if self.read_only != read_only && self.compact_paragraph_spacing {
            self.restack();
        }
        self.read_only = read_only;
        if read_only {
            Self::set_focus(self, false);
        }
        self.dirty = true;
    }

    /// Set the paper the document is set on, or `None` to write on one continuous page: the
    /// stack breaks blocks into sheets, and each sheet carries the header in its top margin
    /// and the footer and its number in the bottom one.
    pub fn set_pages(&mut self, pages: Option<Pages>) {
        if self.pages == pages {
            return;
        }
        self.pages = pages;
        self.restack();
        self.dirty = true;
    }

    /// The paper the document is set on, when the view asked for pages.
    #[must_use]
    pub fn pages(&self) -> Option<&Pages> {
        self.pages.as_ref()
    }

    /// How many sheets the document fills at the width it was last laid out at: the count a
    /// status bar writes as "Page N of M". Zero writes on one continuous page.
    #[must_use]
    pub fn page_count(&self) -> usize {
        if self.pages.is_some() {
            self.stack.pages.pages.len().max(1)
        } else {
            0
        }
    }

    /// Align every line within the editor's width: a text box whose
    /// alignment belongs to the box rather than to each paragraph.
    #[must_use]
    pub fn with_text_align(mut self, align: tilo_ui_base::richtext::TextAlign) -> Self {
        self.set_text_align(align);
        self
    }

    /// The look a view sets on the document as a whole: the size its body text takes, in points,
    /// and how its paragraphs line up where they say nothing (`left`, `center`, `right`,
    /// `justify`). A box that holds a slide's words is as large as the slide's author said, and
    /// its title may centre while its body stays left.
    pub fn set_look(&mut self, size: Option<f64>, align: Option<&str>) {
        if let Some(px) = size {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "a text size in points, far inside f32"
            )]
            self.set_body_size(px as f32);
        }
        if let Some(align) = align {
            use tilo_ui_base::richtext::TextAlign;
            let align = match align {
                "center" | "centre" => TextAlign::Center,
                "right" => TextAlign::Right,
                "justify" | "justified" => TextAlign::Justified,
                _ => TextAlign::Left,
            };
            self.set_text_align(align);
        }
    }

    pub fn set_text_align(&mut self, align: tilo_ui_base::richtext::TextAlign) {
        if self.text_align != align {
            self.text_align = align;
            self.dirty = true;
        }
    }

    #[must_use]
    pub fn text_align(&self) -> tilo_ui_base::richtext::TextAlign {
        self.text_align
    }

    /// Paint the words in `ink`, or the theme's text ink for `None`: a text box on a deck's own
    /// ground keeps that ground's readable ink, whatever theme the reader uses.
    pub fn set_ink(&mut self, ink: Option<vello::peniko::Color>) {
        if self.ink != ink {
            self.ink = ink;
            self.dirty = true;
        }
    }

    #[must_use]
    pub fn ink(&self) -> Option<vello::peniko::Color> {
        self.ink
    }

    /// Size body text at `px` logical pixels; every other kind keeps its
    /// size relative to body text.
    #[must_use]
    pub fn with_body_size(mut self, px: f32) -> Self {
        self.set_body_size(px);
        self
    }

    pub fn set_body_size(&mut self, px: f32) {
        let body = BlockKind::Paragraph.font_size();
        let scale = if px.is_finite() && px > 0.0 && body > 0.0 {
            px / body
        } else {
            1.0
        };
        if self.font_scale.to_bits() != scale.to_bits() {
            self.font_scale = scale;
            self.structure_dirty = true;
            self.dirty = true;
        }
    }

    pub(crate) fn writing_lines(lines: Option<i64>) -> u8 {
        lines.unwrap_or_default().clamp(0, 100) as u8
    }

    fn set_min_lines(&mut self, lines: Option<i64>) {
        let lines = Self::writing_lines(lines);
        if self.min_lines != lines {
            self.min_lines = lines;
            self.structure_dirty = true;
            self.dirty = true;
        }
    }

    #[must_use]
    pub fn body_size(&self) -> f32 {
        BlockKind::Paragraph.font_size() * self.font_scale
    }

    /// Show the document larger or smaller: `zoom` 1 shows it as it is, 2 sets every block
    /// twice as large. The page breaks again at the zoom, as it would printed larger.
    pub fn set_zoom(&mut self, zoom: f32) {
        let zoom = if zoom.is_finite() {
            zoom.clamp(ZOOM_MIN, ZOOM_MAX)
        } else {
            1.0
        };
        if (zoom - self.zoom).abs() <= 1e-4 {
            return;
        }
        self.zoom = zoom;
        self.structure_dirty = true;
        self.dirty = true;
        self.restack();
    }

    /// How much larger the document reads than its own size.
    #[must_use]
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn select_all(&mut self) {
        self.handle_document_selection_ctrl_key(&Key::Character("a".into()));
        self.dirty = true;
    }

    #[must_use]
    pub fn has_open_popup(&self) -> bool {
        self.slash_menu.is_visible()
            || self.link_popover.is_visible()
            || self.mention_picker.is_open()
    }

    #[must_use]
    pub fn mention_picker_open(&self) -> bool {
        self.mention_picker.is_open()
    }

    #[must_use]
    pub fn mention_picker_rect(&self) -> Option<Rect> {
        self.mention_picker.rect()
    }

    pub fn set_popover_bounds(&mut self, bounds: Option<Rect>) {
        self.popover_bounds = bounds;
    }

    pub fn set_mention_people(&mut self, people: Vec<tilo_ui_controls::widget::MentionCandidate>) {
        self.mention_extra = people;
    }

    #[must_use]
    pub fn local_author(&self) -> Option<&tilo_ui_base::permissions::MemberId> {
        self.local_author.as_ref()
    }

    pub fn set_local_author(&mut self, author: Option<tilo_ui_base::permissions::MemberId>) {
        for b in &mut self.blocks {
            b.line.set_local_author(author.clone());
        }
        self.local_author = author;
    }

    pub fn bind_existing_blocks(&mut self, state: &AutoCommit, list: ObjId) -> Result<(), String> {
        let invalid = |message: &str| String::from(message);
        if state.object_type(&list).ok() != Some(ObjType::List) {
            return Err(invalid("canonical blocks must be a List"));
        }
        let len = state.length(&list);
        let mut objects = Vec::with_capacity(len);
        for index in 0..len {
            let values = state
                .get_all(&list, index)
                .map_err(|e| invalid(&e.to_string()))?;
            let [(Value::Object(ObjType::Map), map)] = values.as_slice() else {
                return Err(invalid("canonical block must be one Map"));
            };
            objects.push(map.clone());
        }
        self.bind_existing_block_objects(state, &objects)?;
        self.blocks_list = Some(list);
        Ok(())
    }

    /// Adopt an action owner's ordered projection of existing block objects.
    ///
    /// The owner resolves hierarchy and ordering, then reprojects after document
    /// changes. Storage order need not match display order, and moving an object
    /// never requires replacing its collaborative Text. Like list binding, this
    /// method is read-only and local edits are emitted as semantic operations.
    ///
    /// # Errors
    /// Rejects malformed or duplicate identities and non-Text bodies before
    /// changing the editor. The owner supplies its visible canonical block Maps.
    pub fn bind_existing_block_objects(
        &mut self,
        state: &AutoCommit,
        objects: &[ObjId],
    ) -> Result<(), String> {
        let invalid = |message: &str| String::from(message);
        let mut blocks = Vec::with_capacity(objects.len());
        let mut ids = std::collections::HashSet::new();
        for map in objects {
            if state.object_type(map).ok() != Some(ObjType::Map) {
                return Err(invalid("canonical block must be a Map"));
            }
            let read_string = |key: &str| -> Result<String, String> {
                let values = state
                    .get_all(map, key)
                    .map_err(|e| invalid(&e.to_string()))?;
                match values.as_slice() {
                    [(Value::Scalar(value), _)] => value
                        .as_str()
                        .map(str::to_string)
                        .ok_or_else(|| invalid("canonical block field must be a string")),
                    _ => Err(invalid("canonical block field is missing or conflicted")),
                }
            };
            let id = read_string("id")?;
            let uuid = Uuid::parse_str(&id).map_err(|e| invalid(&e.to_string()))?;
            if uuid.is_nil() || !ids.insert(uuid) {
                return Err(invalid("nil or duplicate block UUID"));
            }
            let spelling = read_string("kind")?;
            let kind = kind_from_str(&spelling);
            if !valid_existing_kind(&spelling) {
                return Err(invalid("invalid canonical block kind"));
            }
            let values = state
                .get_all(map, "text")
                .map_err(|e| invalid(&e.to_string()))?;
            let [(Value::Object(ObjType::Text), text)] = values.as_slice() else {
                return Err(invalid("canonical block text must be one Text"));
            };
            let mut block = block_for_kind(&kind);
            block.id = id;
            block.nesting = read_nesting(state, map)?;
            if kind.supports_indent() && block.nesting > 0 {
                return Err(invalid("list depth belongs to its kind"));
            }
            block.code_group = read_code_group(state, map)?;
            if block.code_group.is_some() && !matches!(kind, BlockKind::CodeBlock { .. }) {
                return Err(invalid("code group on a non-code block"));
            }
            block.line.set_local_author(self.local_author.clone());
            block.line.bind_text(text.clone());
            block.line.adopt_bound_text(state)?;
            blocks.push(block);
        }
        // The placeholder is local and deliberately unbound; it never has a stable caret.
        if blocks.is_empty() {
            let mut block = Block::paragraph("");
            block.line.set_local_author(self.local_author.clone());
            blocks.push(block);
        }
        self.set_blocks(blocks);
        self.canonical_existing = true;
        self.canonical_empty = objects.is_empty();
        // Structural sync belongs to the action owner's projection. Looking
        // through a physical List here would silently undo its logical order.
        self.blocks_list = None;
        self.edit_pending = false;
        self.interception_before = None;
        self.pending_semantic_ops.clear();
        Ok(())
    }

    /// Preserves focus + caret across the rebuild so a remote edit
    /// elsewhere doesn't yank the local caret.
    #[expect(
        clippy::indexing_slicing,
        reason = "the restored focus index is clamped to the non-empty rebuilt projection"
    )]
    fn rebuild_from_doc(&mut self, state: &AutoCommit, list: &ObjId, doc_len: usize) {
        let saved_focus = self.focused;
        let saved_id = self
            .focused
            .and_then(|i| self.blocks.get(i))
            .map(|b| b.id.clone());
        let saved_table_cell = self.focused_table_cell();
        let saved_table_caret = saved_table_cell
            .as_ref()
            .and_then(|(id, _, _)| self.table_editors.get(id))
            .and_then(crate::block_editor_table::DocumentTable::projected_caret);
        let saved_caret = self
            .focused
            .and_then(|i| self.blocks.get(i))
            .map(|b| b.line.cursor_pos());

        let mut new_blocks = Vec::with_capacity(doc_len);
        for i in 0..doc_len {
            let kind = kind_from_str(&read_block_kind(state, list, i));
            let mut b = block_for_kind(&kind);
            b.id = read_block_id_at(state, list, i);
            b.nesting = list_map(state, list, i)
                .and_then(|map| read_nesting(state, &map).ok())
                .unwrap_or(0);
            b.code_group = list_map(state, list, i)
                .and_then(|map| read_code_group(state, &map).ok().flatten());
            b.line.set_local_author(self.local_author.clone());
            if let Some(t) = doc_text_obj(state, list, i) {
                b.line.bind_text(t);
                b.line.sync(state, list);
            }
            new_blocks.push(b);
        }
        if new_blocks.is_empty() {
            new_blocks.push(Block::paragraph(""));
        }
        self.blocks = new_blocks;
        // Structural changes invalidate index-addressed endpoints. A fresh
        // local selection is safer than painting stale bytes on new blocks.
        self.retained_block_selection = None;
        self.document_selection = None;
        self.cross_block_drag_start = None;
        self.cross_block_drag_touched = None;
        self.kbd_sel_anchor = None;
        self.structure_dirty = true;

        if let Some(fi) = saved_focus {
            let fi = saved_id
                .as_ref()
                .and_then(|id| self.blocks.iter().position(|b| &b.id == id))
                .unwrap_or_else(|| fi.min(self.blocks.len().saturating_sub(1)));
            self.focus_block(fi, CursorPlacement::Start);
            if let Some((id, row, column)) = saved_table_cell
                && self.blocks[fi].id == id
                && matches!(self.blocks[fi].kind, BlockKind::Table { visual: true })
                && let Some(table) = self.table_editors.get_mut(&id)
            {
                let rows = markdown_table_data_rows(self.blocks[fi].text());
                let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
                if !rows.is_empty() && columns > 0 {
                    table.focus_projected_cell(
                        row.min(rows.len().saturating_sub(1)),
                        column.min(columns.saturating_sub(1)),
                    );
                    if let Some(caret) = saved_table_caret {
                        table.restore_projected_caret(&caret);
                    }
                }
            } else if let Some(b) = self.blocks.get_mut(fi)
                && let Some(c) = saved_caret
            {
                b.line.set_cursor_pos(c);
            }
        }
    }

    pub fn focused_index(&self) -> Option<usize> {
        self.focused
    }

    pub fn is_composing(&self) -> bool {
        self.focused
            .and_then(|index| self.blocks.get(index))
            .is_some_and(|block| {
                block.line.inner().is_composing()
                    || self.table_editors.get(&block.id).is_some_and(
                        crate::block_editor_table::DocumentTable::projected_is_composing,
                    )
            })
    }

    pub fn focused_table_cell(&self) -> Option<(String, usize, usize)> {
        self.blocks.iter().find_map(|block| {
            self.table_editors
                .get(&block.id)
                .and_then(crate::block_editor_table::DocumentTable::projected_focus)
                .map(|(row, column)| (block.id.clone(), row, column))
        })
    }

    /// Every match of `query` in the editable blocks, in reading order.
    fn find_ranges(
        &self,
        query: &str,
        options: ui::widget::find_bar::FindOptions,
    ) -> Vec<FindMatch> {
        let mut found = Vec::new();
        if query.is_empty() {
            return found;
        }
        let options = tilo_doc::find::FindOptions {
            case: options.match_case,
            whole: options.whole_word,
        };
        for (block, item) in self.blocks.iter().enumerate() {
            if !item.kind.is_editable() {
                continue;
            }
            found.extend(
                tilo_doc::find::ranges(item.text(), query, options)
                    .into_iter()
                    .map(|(start, end)| FindMatch { block, start, end }),
            );
        }
        found
    }

    pub fn take_find_reveal(&mut self) -> Option<Rect> {
        if !std::mem::take(&mut self.find_reveal) {
            return None;
        }
        let found = self.find_matches.get(self.find_active?)?;
        let block = self.blocks.get(found.block)?;
        block
            .line
            .prepared_range_rects(found.start..found.end)
            .into_iter()
            .reduce(|all, rect| all.union(rect))
            .or_else(|| Some(block.line.get_rect()))
    }

    /// The window's search matches by block: `(start, end, current)` spans
    /// each block paints.
    fn window_find_spans(&self) -> Vec<Vec<(usize, usize, bool)>> {
        let mut spans = vec![Vec::new(); self.blocks.len()];
        if !self.window_find {
            return spans;
        }
        for (index, found) in self.find_matches.iter().enumerate() {
            if let Some(block) = spans.get_mut(found.block) {
                block.push((found.start, found.end, self.find_active == Some(index)));
            }
        }
        spans
    }

    /// What the window's find found, as the app hosting this document answered it: the words,
    /// how they match, and the match it stands on. `None` closes the find and clears what it
    /// found, as the bar's Escape does.
    pub fn set_find_state(&mut self, state: Option<&str>) -> bool {
        let Some(state) = state else {
            if !self.window_find && self.find_matches.is_empty() {
                return false;
            }
            <Self as ui::widget::find_bar::Findable>::clear_find(self);
            return true;
        };
        let Ok(state) = serde_json::from_str::<tilo_doc::find::FindState>(state) else {
            return false;
        };
        let options = ui::widget::find_bar::FindOptions {
            match_case: state.options.case,
            whole_word: state.options.whole,
            mode: ui::widget::find_bar::FindMode::Text,
        };
        self.window_find = !state.query.is_empty();
        self.find_matches = self.find_ranges(&state.query, options);
        self.find_revision = ui::widget::find_bar::Findable::content_revision(self);
        self.find_active = state.current.checked_sub(1);
        self.dirty = true;
        true
    }

    pub fn set_find_replace_enabled(&mut self, enabled: bool) {
        self.replace_enabled = enabled;
    }

    pub fn take_find_replace(&mut self) -> Option<FindReplace> {
        self.find_replace.take()
    }

    /// Whether the window's search may replace with `with` now: a host
    /// applies it, the document is editable, no replacement waits, and the
    /// text is the one the search found its matches in.
    fn can_find_replace(&self, with: &str) -> bool {
        self.replace_enabled
            && !self.read_only
            && !self.is_composing()
            && self.find_replace.is_none()
            && self.find_revision == ui::widget::find_bar::Findable::content_revision(self)
            && !with.chars().any(|c| c.is_control() && c != '\t')
    }

    pub fn focus_block(&mut self, idx: usize, cursor_at: CursorPlacement) {
        self.retained_block_selection = None;
        self.tab_navigation = false;
        for table in self.table_editors.values_mut() {
            table.blur_projection();
        }
        let target = idx.min(self.blocks.len().saturating_sub(1));
        if let Some(block) = self.blocks.get(target)
            && matches!(block.kind, BlockKind::Table { visual: true })
        {
            let rows: Vec<Vec<String>> = markdown_table_data_rows(block.text())
                .into_iter()
                .map(|row| row.into_iter().map(decode_table_cell).collect())
                .collect();
            let row = if matches!(cursor_at, CursorPlacement::End) {
                rows.len().saturating_sub(1)
            } else {
                0
            };
            let column = if matches!(cursor_at, CursorPlacement::End) {
                rows.get(row).map_or(0, |row| row.len().saturating_sub(1))
            } else {
                0
            };
            let table = self
                .table_editors
                .entry(block.id.clone())
                .or_insert_with(|| {
                    crate::block_editor_table::DocumentTable::new(format!("table-{}", block.id))
                });
            table.project_cells(&rows);
            table.focus_projected_cell(row, column);
            for block in &mut self.blocks {
                block.line.set_focus(false);
            }
            self.focused = Some(target);
            self.is_focused = true;
            self.dirty = true;
            self.publish_page_shown(None);
            return;
        }
        if let Some(prev) = self.focused
            && prev != target
            && let Some(b) = self.blocks.get_mut(prev)
        {
            b.line.set_focus(false);
        }
        if let Some(b) = self.blocks.get_mut(target) {
            b.line.set_focus(true);
            match cursor_at {
                CursorPlacement::Start => b.line.set_cursor_pos(0),
                CursorPlacement::End => {
                    let end = b.line.value().len();
                    b.line.set_cursor_pos(end);
                }
                CursorPlacement::Byte(p) => b.line.set_cursor_pos(p),
            }
        }
        self.focused = Some(target);
        self.is_focused = true;
        self.dirty = true;
        self.publish_page_shown(None);
    }

    /// Show the block a view asks for (`reveal`): a heading by its place among the document's
    /// headings (`"3:1"`), or any block by its place in the document (`"¶5:4"`, the sixth block:
    /// what a search hit on a paragraph asks for), then the count the asker changes with each
    /// ask, so asking for a block already shown shows it again. The caret goes to the block's
    /// start and the scroll keeps it in view.
    ///
    /// A heading's ask and a block's are told apart: a view whose heading ask stands while a
    /// block was asked for is not asking for that heading anew.
    pub fn reveal_asked(&mut self, asked: Option<String>) {
        let Some(ask) = asked else {
            self.revealed = None;
            return;
        };
        let Some((at, _count)) = ask.rsplit_once(':') else {
            return;
        };
        let index = if let Some(place) = at.trim().strip_prefix(BLOCK_PLACE) {
            if self.revealed_block.as_ref() == Some(&ask) {
                return;
            }
            let index = place
                .parse::<usize>()
                .ok()
                .filter(|&index| index < self.blocks.len());
            self.revealed_block = Some(ask);
            index
        } else {
            if self.revealed.as_ref() == Some(&ask) {
                return;
            }
            let index = at
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|place| self.heading_block(place));
            self.revealed = Some(ask);
            index
        };
        if let Some(index) = index {
            self.focus_block(index, CursorPlacement::Start);
        }
    }

    /// Take the ask a view made of a new editor (`reveal`), showing only a block the window asked
    /// for: a heading's place the view asked of the document shown before is no place in this
    /// one, and is taken as answered.
    pub fn reveal_opened(&mut self, asked: Option<String>) {
        let of_block = asked
            .as_deref()
            .is_some_and(|ask| ask.trim_start().starts_with(BLOCK_PLACE));
        if of_block {
            self.reveal_asked(asked);
        } else {
            self.revealed = asked;
        }
    }

    /// The block the heading at `place` among the document's headings (`Self::headings`) stands
    /// at: a heading's place in an outline is not its block's when other blocks stand between.
    fn heading_block(&self, place: usize) -> Option<usize> {
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| matches!(block.kind, BlockKind::Heading(_)))
            .map(|(index, _)| index)
            .nth(place)
    }

    /// Splitting at byte 0 of an empty block still produces two blocks
    /// — how the user gets a blank line by hitting Enter twice.
    pub fn split_at_cursor(&mut self, idx: usize, split_at: usize) {
        self.note_edit_anywhere();
        let Some(block) = self.blocks.get_mut(idx) else {
            return;
        };
        let cur_kind = block.kind.clone();
        let text = block.line.value().to_string();
        let split = split_at.min(text.len());
        let split = text.floor_char_boundary(split);
        let (prefix, suffix) = text.split_at(split);
        let prefix_marks = marks_before(block.line.marks(), split);
        let suffix_marks = marks_after(block.line.marks(), split);
        block.line.set_text(prefix);
        block.line.set_marks(prefix_marks);
        let mut suffix_block = match cur_kind {
            BlockKind::Bullet { indent } => Block::bullet(indent, suffix),
            BlockKind::Numbered { indent } => Block::numbered(indent, suffix),
            BlockKind::Checklist { indent, .. } => {
                // Unchecked even if the source was checked — "add a new todo".
                Block::checklist(indent, false, suffix)
            }
            BlockKind::CodeBlock { ref lang } => Block::code_block(lang.clone(), suffix),
            BlockKind::Quote => Block::quote(suffix),
            _ => Block::paragraph(suffix),
        };
        suffix_block.line.set_marks(suffix_marks);
        block.code_group.clone_into(&mut suffix_block.code_group);
        suffix_block.set_indent(block.indent());
        let next_idx = idx.saturating_add(1);
        self.blocks.insert(next_idx, suffix_block);
        self.restack();
        self.focus_block(next_idx, CursorPlacement::Start);
    }

    /// No-op at `idx == 0`. The surviving block keeps the *previous*
    /// block's kind — backspacing a paragraph into a heading folds the
    /// text into the heading, not the reverse.
    pub fn merge_with_previous(&mut self, idx: usize) {
        self.note_edit_anywhere();
        if idx == 0 {
            return;
        }
        let prev_idx = idx.saturating_sub(1);
        let Some(cur_text) = self.blocks.get(idx).map(|b| b.line.value().to_string()) else {
            return;
        };
        let Some(prev_text) = self
            .blocks
            .get(prev_idx)
            .map(|b| b.line.value().to_string())
        else {
            return;
        };
        let join_at = prev_text.len();
        let merged = format!("{prev_text}{cur_text}");
        let mut marks = self.blocks[prev_idx].line.marks().to_vec();
        marks.extend(self.blocks[idx].line.marks().iter().map(|span| {
            MarkSpan::new(
                span.range.start.saturating_add(join_at)..span.range.end.saturating_add(join_at),
                span.mark.clone(),
            )
        }));
        if let Some(b) = self.blocks.get_mut(prev_idx) {
            b.line.set_text(&merged);
            b.line.set_marks(marks);
        }
        self.blocks.remove(idx);
        self.restack();
        self.focus_block(prev_idx, CursorPlacement::Byte(join_at));
    }

    /// Never deletes the last block — the editor always retains at
    /// least one paragraph to receive focus.
    pub fn delete_empty(&mut self, idx: usize) {
        self.note_edit_anywhere();
        if self.blocks.len() <= 1 {
            // A lone block resets to an empty Paragraph rather than vanishing.
            if let Some(b) = self.blocks.get_mut(0) {
                b.kind = BlockKind::Paragraph;
                b.line.set_text("");
                b.line = RichTextLine::new().with_size(BlockKind::Paragraph.font_size());
                b.line.set_focus(self.is_focused);
            }
            self.focused = Some(0);
            self.restack();
            return;
        }
        let target = idx.saturating_sub(1);
        self.blocks.remove(idx);
        self.restack();
        let target = target.min(self.blocks.len().saturating_sub(1));
        self.focus_block(target, CursorPlacement::End);
    }

    /// The caller must restrict *when* this runs — it must only fire on
    /// the keystroke right after an empty paragraph, or typing `#`
    /// mid-paragraph would promote wrongly; see `handle_event`.
    pub fn try_promote_to_heading(&mut self, idx: usize) -> bool {
        self.note_edit_anywhere();
        let Some(b) = self.blocks.get_mut(idx) else {
            return false;
        };
        if !matches!(b.kind, BlockKind::Paragraph) {
            return false;
        }
        let text = b.line.value().to_string();
        let Some((level, prefix_len)) = heading_markdown_prefix(&text) else {
            return false;
        };
        Self::remove_line_range(&mut b.line, 0..prefix_len);
        b.line.set_cursor_pos(0);
        self.start_typed_block(idx, BlockKind::Heading(level))
    }

    pub fn try_promote_to_quote(&mut self, idx: usize) -> bool {
        self.note_edit_anywhere();
        let Some(block) = self.blocks.get_mut(idx) else {
            return false;
        };
        if !matches!(block.kind, BlockKind::Paragraph) || !block.line.value().starts_with("> ") {
            return false;
        }
        Self::remove_line_range(&mut block.line, 0..2);
        block.line.set_cursor_pos(0);
        self.start_typed_block(idx, BlockKind::Quote)
    }

    fn remove_line_range(line: &mut RichTextLine, range: std::ops::Range<usize>) {
        let text = line.value();
        let (Some(head), Some(tail)) = (text.get(..range.start), text.get(range.end..)) else {
            return;
        };
        if range.start > range.end {
            return;
        }
        let updated = format!("{head}{tail}");
        let mut spans = line.marks().to_vec();
        ui::widget::marks::shift_after_edit(&mut spans, range.start, 0, range.len());
        let cursor = line.cursor_pos();
        let cursor = if cursor >= range.end {
            cursor.saturating_sub(range.len())
        } else {
            cursor.min(range.start)
        };
        line.set_text(&updated);
        line.set_marks(spans);
        line.set_cursor_pos(cursor);
    }

    /// Insert `text` at byte `at`, marks after it moving along, the caret
    /// after the insertion.
    fn insert_line_text(line: &mut RichTextLine, at: usize, text: &str) {
        let current = line.value();
        let at = current.floor_char_boundary(at.min(current.len()));
        let (Some(head), Some(tail)) = (current.get(..at), current.get(at..)) else {
            return;
        };
        let updated = format!("{head}{text}{tail}");
        let mut spans = line.marks().to_vec();
        ui::widget::marks::shift_after_edit(&mut spans, at, text.len(), 0);
        line.set_text(&updated);
        line.set_marks(spans);
        line.set_cursor_pos(at.saturating_add(text.len()));
    }

    pub fn insert_link(&mut self, target: &str) -> bool {
        self.insert_link_to(target, target)
    }

    pub fn insert_link_to(&mut self, target: &str, label: &str) -> bool {
        self.note_edit_anywhere();
        let target = target.trim();
        let label = label.trim();
        if target.is_empty() || label.is_empty() {
            return false;
        }
        let Some(block) = self.focused.and_then(|index| self.blocks.get_mut(index)) else {
            return false;
        };
        let line = &mut block.line;
        // A `tilo://open#…` address names a resource of this shell, which
        // opens in the app that keeps it rather than in a web browser.
        let mark = if html::is_resource_link(target) {
            Mark::ResourceLink(target.to_owned())
        } else {
            Mark::ExternalLink(target.to_owned())
        };
        if let Some((start, end)) = line.selection_range().filter(|(start, end)| start < end) {
            let mut spans = line.marks().to_vec();
            spans.retain(|span| {
                !(matches!(span.mark, Mark::ExternalLink(_) | Mark::ResourceLink(_))
                    && span.range.start < end
                    && start < span.range.end)
            });
            spans.push(MarkSpan::new(start..end, mark));
            line.set_marks(spans);
        } else {
            let at = line.cursor_pos().min(line.value().len());
            let mut text = line.value().to_owned();
            text.insert_str(at, label);
            let mut spans = line.marks().to_vec();
            ui::widget::marks::shift_after_edit(&mut spans, at, label.len(), 0);
            spans.push(MarkSpan::new(at..at.saturating_add(label.len()), mark));
            line.set_text(&text);
            line.set_marks(spans);
            line.set_cursor_pos(at.saturating_add(label.len()));
        }
        self.dirty = true;
        true
    }

    pub fn focused_kind(&self) -> Option<&BlockKind> {
        self.focused
            .and_then(|index| self.blocks.get(index))
            .map(|block| &block.kind)
    }

    /// Convert the block at `idx` because the person typed its Markdown
    /// marker: the marker starts a block at its own level. A line that only
    /// continues the list item above carries that item's depth in `nesting`,
    /// which must not become the new block's level.
    fn start_typed_block(&mut self, idx: usize, kind: BlockKind) -> bool {
        if let Some(block) = self.blocks.get_mut(idx) {
            block.nesting = 0;
        }
        self.try_convert_to(idx, kind)
    }

    /// Preserve authored formatting, caret, binding and outline context.
    /// A divider holds no text, so turning a block that has some into one
    /// puts a divider above it instead: converting never deletes writing.
    pub fn try_convert_to(&mut self, idx: usize, new_kind: BlockKind) -> bool {
        self.note_edit_anywhere();
        if matches!(new_kind, BlockKind::Divider)
            && self
                .blocks
                .get(idx)
                .is_some_and(|block| !block.line.value().is_empty())
        {
            return self.insert_divider(idx);
        }
        let Some(b) = self.blocks.get_mut(idx) else {
            return false;
        };
        if b.kind == new_kind {
            return false;
        }
        let depth = b.indent();
        let same_kind = std::mem::discriminant(&b.kind) == std::mem::discriminant(&new_kind);
        let font_size = new_kind.font_size();
        let is_divider = matches!(new_kind, BlockKind::Divider);
        b.line = std::mem::take(&mut b.line).with_size(font_size);
        let is_code = matches!(new_kind, BlockKind::CodeBlock { .. });
        b.line.set_mono(is_code);
        b.line.set_inline_formatting(!is_code);
        if is_divider {
            b.line.set_focus(false);
        }
        b.code_group = if matches!(new_kind, BlockKind::CodeBlock { .. }) {
            b.code_group.clone().or_else(|| Some(b.id.clone()))
        } else {
            None
        };
        b.kind = new_kind;
        if !b.kind.supports_indent() || !same_kind {
            b.set_indent(depth.max(b.kind.indent()));
        } else {
            b.nesting = 0;
        }
        self.restack();
        // Dividers aren't focusable — push focus to the next block (or a
        // fresh trailing paragraph) so the user can keep typing.
        if is_divider && self.focused == Some(idx) {
            let next_idx = idx.saturating_add(1);
            if next_idx >= self.blocks.len() {
                self.blocks.push(Block::paragraph(""));
            }
            self.focus_block(next_idx, CursorPlacement::Start);
        }
        true
    }

    fn list_subtree_end(&self, index: usize) -> usize {
        let Some(parent) = self.blocks.get(index) else {
            return index.saturating_add(1).min(self.blocks.len());
        };
        let depth = parent.indent();
        let mut end = index.saturating_add(1);
        while self
            .blocks
            .get(end)
            .is_some_and(|child| child.indent() > depth)
        {
            end = end.saturating_add(1);
        }
        end
    }

    /// Shift an item and all descendants together, preserving their relative
    /// depths. Clamp the entire operation rather than flattening deep children.
    pub fn try_indent(&mut self, idx: usize, delta: i8) -> bool {
        let (idx, last) = self.fenced_code_run(idx).unwrap_or((idx, idx));
        self.indent_blocks(idx..self.list_subtree_end(last), delta)
    }

    pub fn selected_block_range(&self) -> Option<std::ops::Range<usize>> {
        if let Some(retained) = &self.retained_block_selection {
            let RetainedBlockSelection::Active(ids) = retained else {
                return None;
            };
            let start = self
                .blocks
                .iter()
                .position(|block| Some(&block.id) == ids.first())?;
            let end = start.checked_add(ids.len())?;
            if !self
                .blocks
                .get(start..end)?
                .iter()
                .map(|block| &block.id)
                .eq(ids)
            {
                return None;
            }
            let mut root = start;
            while root < end {
                let group = self.movable_group(root);
                if group.start != root || group.end > end {
                    return None;
                }
                root = group.end;
            }
            return Some(start..end);
        }
        let Some(selection) = self.document_selection else {
            return self.focused.and_then(|index| self.block_group_range(index));
        };
        let (first, last) = selection.ordered();
        let last = if last.byte == 0 && last.block > first.block {
            last.block.saturating_sub(1)
        } else {
            last.block
        };
        let start = self
            .fenced_code_run(first.block)
            .map_or(first.block, |(start, _)| start);
        let last = self.fenced_code_run(last).map_or(last, |(_, end)| end);
        // Walk selected roots, skipping each expanded subtree. Extending only
        // the last selected child's subtree would leave its siblings behind
        // even when their parent is also selected.
        let mut end = start;
        while end <= last && end < self.blocks.len() {
            let row = self.fenced_code_run(end).map_or(end, |(_, end)| end);
            end = self.list_subtree_end(row);
        }
        self.blocks.get(start..end)?;
        Some(start..end)
    }

    pub fn block_group_range(&self, index: usize) -> Option<std::ops::Range<usize>> {
        self.blocks.get(index)?;
        Some(self.movable_group(index))
    }

    /// Plan a selected sibling batch's move past its adjacent sibling subtree.
    /// Returns the source rows and the insertion boundary in the current order.
    /// A move never implicitly changes a root's parent or splits a code fence.
    pub fn selected_block_move(&self, up: bool) -> Option<(std::ops::Range<usize>, usize)> {
        let range = self.selected_block_range()?;
        let depth = self.blocks.get(range.start)?.indent();
        let mut root = range.start;
        while root < range.end {
            if self.blocks.get(root)?.indent() != depth {
                return None;
            }
            root = self.movable_group(root).end;
        }
        if root != range.end {
            return None;
        }
        let mut adjacent = if up {
            range.start.checked_sub(1)?
        } else {
            range.end
        };
        if up {
            while self.blocks.get(adjacent)?.indent() > depth {
                adjacent = adjacent.checked_sub(1)?;
            }
        }
        if self.blocks.get(adjacent)?.indent() != depth {
            return None;
        }
        let neighbor = self.movable_group(adjacent);
        let boundary = if up { neighbor.start } else { neighbor.end };
        Some((range, boundary))
    }

    fn try_indent_selection(&mut self, delta: i8) -> bool {
        self.selected_block_range()
            .is_some_and(|range| self.indent_blocks(range, delta))
    }

    fn indent_blocks(&mut self, range: std::ops::Range<usize>, delta: i8) -> bool {
        if self.read_only {
            return false;
        }
        let Some(parent) = self.blocks.get(range.start) else {
            return false;
        };
        // Prose can nest under preceding prose as well as lists. Preserve the
        // established first-list-item indentation, but never orphan first prose.
        if !parent.kind.supports_indent() && parent.indent() == 0 && range.start == 0 {
            return false;
        }
        let Some(subtree) = self.blocks.get(range.clone()) else {
            return false;
        };
        let shallowest = subtree.iter().map(Block::indent).min().unwrap_or(0);
        let deepest = subtree.iter().map(Block::indent).max().unwrap_or(0);
        let minimum_shift = i8::try_from(shallowest).unwrap_or(i8::MAX).saturating_neg();
        let maximum_shift =
            i8::try_from(MAX_LIST_INDENT.saturating_sub(deepest)).unwrap_or(i8::MAX);
        let shift = delta.max(minimum_shift).min(maximum_shift);
        if shift == 0 {
            return false;
        }
        let Some(subtree) = self.blocks.get_mut(range) else {
            return false;
        };
        for block in subtree {
            block.set_indent(clamp_indent(block.indent(), shift));
        }
        // Backspace is normally classified as local typing. An outdent may
        // touch arbitrarily many descendants, all of which must be committed.
        self.note_edit_anywhere();
        self.restack();
        self.edit_pending = true;
        self.commit_pending = true;
        true
    }
    pub(crate) fn checkbox_hit_test_last_mouse(&self) -> Option<usize> {
        self.checkbox_hit_test(self.last_mouse_pos)
    }

    fn checklist_box_rect(&self, block: &Block) -> Option<Rect> {
        if !matches!(block.kind, BlockKind::Checklist { .. }) {
            return None;
        }
        let gutter = prefix_gutter_for(&block.kind) * self.text_scale;
        let prefix_x0 = content_edge(
            block.line.get_rect(),
            gutter,
            block.line.text_inset(&self.layout_theme),
        );
        Some(list_marker::checklist_box(
            &block.line,
            prefix_x0,
            self.text_scale,
        ))
    }

    fn checkbox_hit_test(&self, p: Point) -> Option<usize> {
        for (idx, b) in self.blocks.iter().enumerate() {
            if !matches!(b.kind, BlockKind::Checklist { .. }) {
                continue;
            }
            let gutter = prefix_gutter_for(&b.kind) * self.text_scale;
            let prefix_x0 = content_edge(
                b.line.get_rect(),
                gutter,
                b.line.text_inset(&self.layout_theme),
            );
            let r = list_marker::checklist_box(&b.line, prefix_x0, self.text_scale);
            // ~4px slop so users don't have to land pixel-perfect.
            let slop = 4.0;
            let slopped = Rect::new(r.x0 - slop, r.y0 - slop, r.x1 + slop, r.y1 + slop);
            if slopped.contains(p) {
                return Some(idx);
            }
        }
        None
    }

    fn insert_divider(&mut self, idx: usize) -> bool {
        if idx > self.blocks.len() {
            return false;
        }
        let mut divider = Block::divider();
        if let Some(depth) = self.blocks.get(idx).map(Block::indent) {
            divider.set_indent(depth);
        }
        self.blocks.insert(idx, divider);
        if let Some(focused) = self.focused.filter(|&focused| focused >= idx) {
            self.focused = Some(focused.saturating_add(1));
        }
        self.restack();
        self.slash_structure_changed();
        true
    }

    fn slash_structure_changed(&mut self) {
        self.edit_pending = true;
        self.commit_pending = true;
        self.structure_dirty = true;
        self.dirty = true;
    }

    /// Carry out the slash menu's chosen row. Typed after `/`, the query is spliced out with the
    /// slash; a `/` opened at the start of its block turns that block into the chosen kind, its
    /// text kept, while one typed after text splits the block there and starts a new block of that
    /// kind, so "Groceries /todo" never loses the groceries. From the block handle's menu (no `/`),
    /// the block turns. Idempotent: if the focused block changed since the menu opened, the command
    /// applies to it and leaves its text alone.
    fn commit_slash_selection(&mut self, command: SlashCommand) {
        let Some(focused_idx) = self.focused else {
            return;
        };
        let trigger = self.slash_open_at.take().and_then(|open_byte| {
            let block = self.blocks.get_mut(focused_idx)?;
            let text = block.line.value().to_string();
            let cursor = block.line.cursor_pos().min(text.len());
            let start = open_byte.min(text.len());
            if cursor > start {
                Self::remove_line_range(&mut block.line, start..cursor);
            }
            block.line.set_cursor_pos(start);
            Some(start)
        });
        match command {
            SlashCommand::Block(kind) => self.slash_make_block(focused_idx, trigger, kind),
            SlashCommand::LinkPage => self.slash_link_page(focused_idx, trigger),
            SlashCommand::EmbedPage => self.slash_embed_page(focused_idx, trigger),
            SlashCommand::Host(SlashHostCommand::Named(label)) => {
                if let Some(run) = self.view_command.as_mut() {
                    run(&label);
                }
                self.edit_pending = true;
                self.dirty = true;
            }
            SlashCommand::Host(command) => {
                if let Some(block) = self.blocks.get(focused_idx) {
                    // The block a page is made from is the one the words stand in: the view
                    // makes the page and names it again, and this is the block it reads as.
                    if matches!(command, SlashHostCommand::Page) {
                        self.page_block = Some(block.id.clone());
                    }
                    self.slash_request = Some(SlashRequest {
                        command,
                        block: block.id.clone(),
                        text: block.line.value().to_string(),
                    });
                }
                self.dirty = true;
            }
        }
    }

    fn slash_make_block(&mut self, mut idx: usize, trigger: Option<usize>, mut kind: BlockKind) {
        if let Some(mut descriptor) = formula_descriptor(&kind) {
            descriptor.mode = self.preferred_formula_mode;
            kind = BlockKind::CodeBlock {
                lang: Some(descriptor.fence_language()),
            };
        }
        if let Some(at) = trigger.filter(|&at| at > 0) {
            let Some(block) = self.blocks.get_mut(idx) else {
                return;
            };
            let text = block.line.value().to_string();
            let kept = text.get(..at).map_or(at, |head| head.trim_end().len());
            if kept < at {
                Self::remove_line_range(&mut block.line, kept..at);
            }
            self.split_at_cursor(idx, kept);
            idx = idx.saturating_add(1);
            if matches!(kind, BlockKind::Divider) {
                self.insert_divider(idx);
                return;
            }
            self.slash_structure_changed();
        }
        if matches!(kind, BlockKind::Table { .. })
            && let Some(block) = self.blocks.get_mut(idx)
            && block.text().trim().is_empty()
        {
            const TABLE_TEMPLATE: &str = "| Column | Value |\n| --- | --- |\n|  |  |";
            block.line.set_text(TABLE_TEMPLATE);
            block.line.set_cursor_pos(TABLE_TEMPLATE.len());
        }
        if self.try_convert_to(idx, kind) {
            self.slash_structure_changed();
        }
    }

    fn slash_link_page(&mut self, idx: usize, trigger: Option<usize>) {
        self.slash_pick_page(idx, trigger, "[[");
    }

    fn slash_embed_page(&mut self, idx: usize, trigger: Option<usize>) {
        self.slash_pick_page(idx, trigger, "![[");
    }

    fn slash_pick_page(&mut self, idx: usize, trigger: Option<usize>, opener: &str) {
        let Some(block) = self.blocks.get_mut(idx) else {
            return;
        };
        let at = trigger.unwrap_or_else(|| block.line.cursor_pos());
        Self::insert_line_text(&mut block.line, at, opener);
        let caret = block.line.cursor_pos();
        self.link_popover
            .set_anchor(self.fallback_popover_anchor(idx));
        self.link_popover.set_filter("");
        self.link_popover.set_visible(true);
        self.link_open_at = Some(at.saturating_add(opener.len().saturating_sub(2)));
        self.link_anchor_caret = Some((idx, caret));
        self.dirty = true;
    }

    /// Offer the slash commands this host answers besides the block kinds:
    /// with `link_pages`, a link to another page (the host also gives the
    /// pages, [`Self::set_link_pages`]); and each of `host`, which the host
    /// carries out when [`Self::take_slash_request`] hands it over.
    pub fn set_slash_commands(&mut self, link_pages: bool, host: &[SlashHostCommand]) {
        self.link_pages_offered = link_pages;
        self.host_commands = host.to_vec();
        self.refresh_slash_commands();
    }

    #[must_use]
    pub fn with_slash_commands(mut self, link_pages: bool, host: &[SlashHostCommand]) -> Self {
        self.set_slash_commands(link_pages, host);
        self
    }

    /// Offer the commands the editor itself carries out besides the block kinds, a picture and a
    /// page of its own, leaving a link to another page offered as it stands.
    pub fn set_slash_host(&mut self, host: &[SlashHostCommand]) {
        self.host_commands = host.to_vec();
        self.refresh_slash_commands();
    }

    /// The slash command the person chose that only the host can carry
    /// out, once. The `/query` is already gone from the block.
    pub fn take_slash_request(&mut self) -> Option<SlashRequest> {
        self.slash_request.take()
    }

    pub fn link_block_to_page(&mut self, id: &str, page: &PageEntry) -> bool {
        self.note_edit_anywhere();
        let Some(index) = self.blocks.iter().position(|block| block.id == id) else {
            return false;
        };
        self.begin_edit();
        let Some(block) = self.blocks.get_mut(index) else {
            return false;
        };
        let mark = match (&page.reference, page.id) {
            (Some(reference), _) => Mark::Reference(reference.clone()),
            (None, Some(id)) => Mark::Link(id),
            (None, None) => return false,
        };
        block.line.set_text(&page.title);
        block
            .line
            .set_marks(vec![MarkSpan::new(0..page.title.len(), mark)]);
        block.line.set_cursor_pos(page.title.len());
        self.edit_pending = true;
        self.commit_pending = true;
        self.dirty = true;
        true
    }

    /// Follow the query typed after `/`: the menu narrows to it, and closes
    /// once the slash is gone, the caret left the query, or the query has
    /// turned into prose (it starts with a space, or a space ends a query
    /// nothing matches), so "A / B" and "and /or so" stay plain text.
    fn sync_slash_query(&mut self) {
        if !self.slash_menu.is_visible() || !self.slash_menu.is_inline() {
            return;
        }
        let query = self.slash_open_at.and_then(|open| {
            let (index, _) = self.slash_anchor_caret?;
            if self.focused != Some(index) || self.document_selection.is_some() {
                return None;
            }
            let line = &self.blocks.get(index)?.line;
            let text = line.value();
            let cursor = line.cursor_pos();
            if text.get(open..open.saturating_add(1)) != Some("/") || cursor <= open {
                return None;
            }
            text.get(open.saturating_add(1)..cursor).map(str::to_owned)
        });
        let Some(query) = query else {
            self.close_slash_menu();
            return;
        };
        if query.starts_with(char::is_whitespace) || query.contains('\n') {
            self.close_slash_menu();
            return;
        }
        if self.slash_menu.filter() == query {
            return;
        }
        self.slash_menu.set_filter(&query);
        if self.slash_menu.visible_len() == 0 && query.ends_with(char::is_whitespace) {
            self.close_slash_menu();
        }
        self.dirty = true;
    }

    fn close_slash_menu(&mut self) {
        self.slash_menu.set_visible(false);
        self.slash_open_at = None;
        self.slash_anchor_caret = None;
        self.dirty = true;
    }

    fn set_formula_mode(&mut self, start: usize, mode: tilo_ui_math::FormulaMode) {
        let Some(mut descriptor) = self
            .blocks
            .get(start)
            .and_then(|block| formula_descriptor(&block.kind))
        else {
            return;
        };
        if descriptor.mode == mode {
            return;
        }
        let end = formula_run_end(&self.blocks, start);
        let Some(run) = self.blocks.get(start..=end) else {
            return;
        };
        let source = run.iter().map(Block::text).collect::<Vec<_>>().join("\n");
        descriptor.mode = mode;
        let language = descriptor.fence_language();
        let Some(run_mut) = self.blocks.get_mut(start..=end) else {
            return;
        };
        for block in run_mut {
            block.kind = BlockKind::CodeBlock {
                lang: Some(language.clone()),
            };
            block.line.set_focus(false);
        }
        self.preferred_formula_mode = mode;
        if mode == tilo_ui_math::FormulaMode::Visual {
            self.visual_formulas
                .insert(start, VisualFormulaState::new(descriptor.syntax, &source));
            self.visual_formula_focus = Some(start);
            self.focused = None;
        } else {
            self.visual_formula_focus = None;
            self.focused = Some(start);
            if let Some(block) = self.blocks.get_mut(start) {
                block.line.set_focus(true);
                block.line.set_cursor_pos(block.line.value().len());
            }
        }
        self.structure_dirty = true;
        self.commit_pending = true;
        self.dirty = true;
    }

    fn commit_visual_formula_edit(
        &mut self,
        start: usize,
        end: usize,
        syntax: tilo_ui_math::FormulaSyntax,
    ) {
        let Some(visual) = self.visual_formulas.get_mut(&start) else {
            return;
        };
        let source = syntax.serialize(&visual.editor.expr);
        visual.source.clone_from(&source);
        if let Some(block) = self.blocks.get_mut(start) {
            block.line.set_text(&source);
        }
        for block in self
            .blocks
            .iter_mut()
            .take(end.saturating_add(1))
            .skip(start.saturating_add(1))
        {
            block.line.set_text("");
        }
        self.commit_pending = true;
        self.edit_pending = true;
        self.dirty = true;
    }

    /// Host calls this AFTER the main draw pass — popovers must paint
    /// last so they land above every other widget.
    pub fn draw_overlay(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
    ) {
        self.popovers_painted = true;
        self.paint_popovers(scene, transform, text_renderer, theme);
    }

    /// The paper under the words, when a view asked for pages: one sheet per page the stack
    /// broke at, its top margin saying the header, its bottom one the footer and the number.
    fn paint_pages(
        &self,
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
    ) {
        let Some(spec) = &self.pages else {
            return;
        };
        let grid = &self.stack.pages;
        if grid.pages.is_empty() || self.stack.width.is_none() {
            return;
        }
        let colors = &theme.tokens.colors;
        let x0 = self.rect.x0 - f64::from(grid.margin_left);
        let x1 = self.rect.x1 + f64::from(grid.margin_right);
        // Paper can extend past a phone's viewport. Keep the running text inside
        // the writing column and fit it once, even for a long document.
        let count = grid.pages.len();
        let labels = self.page_labels(spec, text_renderer);
        for (index, start) in grid.pages.iter().enumerate() {
            let y0 = self.rect.y0 + f64::from(*start) - f64::from(grid.margin_top);
            let sheet_rect = Rect::new(x0, y0, x1, y0 + f64::from(grid.sheet));
            let paper = RoundedRect::from_rect(sheet_rect, 4.0);
            scene.fill(
                Fill::NonZero,
                transform,
                colors.surfaces.raised,
                None,
                &paper,
            );
            scene.stroke(
                &Stroke::new(1.0),
                transform,
                colors.border_standard,
                None,
                &paper,
            );
            let footer_y = sheet_rect.y1 - labels.bottom;
            let mut draw = |label: &str, x: f64, y: f64| {
                if !label.is_empty() {
                    text_renderer.draw_text(
                        scene,
                        label,
                        labels.size,
                        colors.text_tertiary,
                        transform.pre_translate((x, y).into()),
                        None,
                    );
                }
            };
            draw(&labels.header, labels.left, y0 + labels.top);
            draw(&labels.footer, labels.left, footer_y);
            if let Some(x) = labels.number {
                draw(
                    &format!("{} / {count}", index.saturating_add(1)),
                    x,
                    footer_y,
                );
            }
        }
    }

    fn paint_popovers(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
    ) {
        self.refresh_popover_anchors(theme);
        self.paint_text_menu(scene, transform, text_renderer, theme);
        self.slash_menu
            .draw_overlay(scene, transform, text_renderer, theme);
        self.link_popover
            .draw_overlay(scene, transform, text_renderer, theme);
        if let Some((index, byte)) = self.mention_picker.anchor()
            && let Some(line) = self.blocks.get(index).map(|block| &block.line)
        {
            let caret = line.caret_rect(theme, byte);
            self.mention_picker.paint(
                scene,
                transform,
                text_renderer,
                theme,
                caret,
                self.popover_bounds.or(self.overlay_viewport),
            );
        }
    }

    fn follow_mention_caret(&mut self) {
        let Some(index) = self.focused.filter(|_| self.is_focused && !self.read_only) else {
            if self.mention_picker.is_open() {
                self.mention_picker.close();
                self.dirty = true;
            }
            return;
        };
        let Some(block) = self.blocks.get(index) else {
            return;
        };
        let editable =
            block.kind.is_editable() && !matches!(block.kind, BlockKind::CodeBlock { .. });
        let collapsed = block
            .line
            .selection_range()
            .is_none_or(|(start, end)| start == end);
        if !editable || !collapsed || self.document_selection.is_some() {
            if self.mention_picker.is_open() {
                self.mention_picker.close();
                self.dirty = true;
            }
            return;
        }
        let text = block.line.value();
        let before = text
            .get(..block.line.cursor_pos().min(text.len()))
            .unwrap_or_default();
        let marks = block.line.marks();
        let in_mention = |at: usize| {
            marks
                .iter()
                .any(|span| span.mark.reference().is_some() && span.range.contains(&at))
        };
        if self
            .mention_picker
            .follow(index, before, in_mention, &self.mention_roster)
        {
            self.dirty = true;
        }
    }

    fn commit_mention(&mut self, who: &tilo_ui_controls::widget::MentionCandidate) {
        let typed = self.mention_picker.typed();
        self.mention_picker.close();
        self.select_before_caret(typed);
        if self.insert_mention(&who.id, &who.label()) {
            self.commit_pending = true;
            self.edit_pending = true;
        }
        self.dirty = true;
    }

    fn handle_mention_picker_key(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        use crate::mention_picker::PickerKey;
        match self.mention_picker.handle_key(event) {
            PickerKey::Pass => {
                if self.mention_picker.owns_key(event)
                    && matches!(event, WindowEvent::KeyboardInput { event, .. } if event.state == winit::event::ElementState::Released)
                {
                    *ctx.handled = true;
                    return true;
                }
                false
            }
            PickerKey::Handled => {
                *ctx.handled = true;
                self.dirty = true;
                true
            }
            PickerKey::Pick(who) => {
                self.commit_mention(&who);
                *ctx.handled = true;
                true
            }
        }
    }

    /// Re-anchor overlays from rendered caret geometry.  Event handling cannot
    /// safely invent a theme: plain and padded fields have different text
    /// origins, and custom fonts can change every advance.  This runs in the
    /// overlay paint pass, after the line has shaped with the active theme.
    fn refresh_popover_anchors(&mut self, theme: &Theme) {
        self.slash_menu.set_scale(self.text_scale);
        self.link_popover.set_scale(self.text_scale);
        if self.slash_menu.is_visible()
            && let Some((index, byte)) = self.slash_anchor_caret
            && let Some(line) = self.blocks.get(index).map(|block| &block.line)
        {
            let caret = line.caret_rect(theme, byte);
            self.slash_menu
                .set_caret(caret, self.popover_bounds.or(self.overlay_viewport));
        }
        if self.link_popover.is_visible()
            && let Some((index, byte)) = self.link_anchor_caret
            && let Some(line) = self.blocks.get(index).map(|block| &block.line)
        {
            let caret = line.caret_rect(theme, byte);
            self.link_popover
                .set_caret(caret, self.popover_bounds.or(self.overlay_viewport));
        }
    }

    fn fallback_popover_anchor(&self, index: usize) -> Point {
        self.blocks.get(index).map_or(Point::ZERO, |block| {
            let rect = block.line.get_rect();
            Point::new(rect.x0, rect.y1 + 2.0)
        })
    }

    /// The padding the editor adds before its lines for the handle gutter:
    /// the gutter less the lines' own text inset, so the text starts
    /// [`Self::handle_gutter`] in from the editor's rect. Zero when handles
    /// are hidden.
    fn handle_column(&self) -> f64 {
        if self.block_handles && !self.read_only {
            (self.handle.width + self.handle.gap - self.text_pad).max(0.0)
        } else {
            0.0
        }
    }

    /// Reserved target in the handle gutter just left of an editable block, so it never narrows
    /// text or steals list and checkbox clicks. Geometry from [`HandleMetrics`]: a `width` column
    /// ending `gap` before the block's leading edge, `height` tall at 1× and growing with the text
    /// scale like the line beside it. The rect is also the hit target, so it grows to the pointer
    /// minimum where the block is that tall — never taller than the block, or two single-line
    /// paragraphs would share one handle.
    fn block_drag_handle_rect(&self, index: usize) -> Option<Rect> {
        if !self.block_handles || self.read_only {
            return None;
        }
        let block = self.blocks.get(index)?;
        let line = self.block_paint_rect(index)?;
        let leading_edge = line.x0;
        let source = block.line.get_rect();
        let center_y = if source.height() > 0.0 {
            list_marker::first_row_center(&block.line)
        } else {
            line.center().y
        };
        let HandleMetrics {
            width,
            height,
            gap,
            min_target,
        } = self.handle;
        let half_height = ((height * self.text_scale) / 2.0)
            .max(min_target.min(line.height()) / 2.0)
            .min(line.height() / 2.0);
        let right = leading_edge - gap;
        Some(Rect::new(
            right - width,
            center_y - half_height,
            right,
            center_y + half_height,
        ))
    }

    fn movable_group(&self, index: usize) -> std::ops::Range<usize> {
        if let Some((start, end)) = self.fenced_code_run(index) {
            start..self.list_subtree_end(end)
        } else {
            index..self.list_subtree_end(index)
        }
    }

    fn neighboring_group(&self, source: usize, up: bool) -> Option<usize> {
        let group = self.movable_group(source);
        let mut target = if up {
            group.start.checked_sub(1)?
        } else {
            group.end
        };
        let current = self.blocks.get(group.start)?;
        let depth = current.indent();
        {
            if up {
                while target > 0
                    && self
                        .blocks
                        .get(target)
                        .is_some_and(|block| block.indent() > depth)
                {
                    target = target.saturating_sub(1);
                }
            }
            let adjacent = self.blocks.get(target)?;
            if depth > 0 && adjacent.indent() < depth {
                return None; // Moving is not implicit outdenting/reparenting.
            }
        }
        self.blocks.get(target).map(|_| target)
    }

    fn group_move_boundary(
        &self,
        source: usize,
        target: usize,
    ) -> Option<(std::ops::Range<usize>, usize)> {
        if source >= self.blocks.len() || target >= self.blocks.len() {
            return None;
        }
        let group = self.movable_group(source);
        if group.contains(&target) {
            return None;
        }
        let mut destination = target;
        let depth = self.blocks.get(group.start)?.indent();
        while destination > 0
            && self
                .blocks
                .get(destination)
                .is_some_and(|block| block.indent() > depth)
        {
            destination = destination.saturating_sub(1);
        }
        let other = self.movable_group(destination);
        if other.start < group.end && group.start < other.end {
            return None;
        }
        let boundary = if other.start > group.start {
            other.end
        } else {
            other.start
        };
        Some((group, boundary))
    }

    fn move_block_to(&mut self, source: usize, target: usize) -> bool {
        let Some((group, boundary)) = self.group_move_boundary(source, target) else {
            return false;
        };
        let focus_offset = self
            .focused
            .filter(|index| group.contains(index))
            .unwrap_or(source)
            .saturating_sub(group.start);
        self.clear_cross_block_selection();
        self.cross_block_drag_start = None;
        self.kbd_sel_anchor = None;
        let count = group.len();
        let insertion = if boundary > group.start {
            boundary.saturating_sub(count)
        } else {
            boundary
        };
        let moving: Vec<_> = self.blocks.drain(group).collect();
        self.blocks.splice(insertion..insertion, moving);
        self.focused = Some(insertion.saturating_add(focus_offset));
        for (index, block) in self.blocks.iter_mut().enumerate() {
            block
                .line
                .set_focus(self.is_focused && self.focused == Some(index));
        }
        self.structure_dirty = true;
        self.commit_pending = true;
        self.edit_pending = true;
        self.dirty = true;
        true
    }

    /// [`Widget::accessibility_shared`], with `control` added to every
    /// block's row. Each row is the one of the last frame while nothing it
    /// is built from changed (`Self::access_rows`), so a keystroke builds
    /// the row of the block it typed into, not the document's.
    pub fn accessibility_shared_with(
        &self,
        control: Option<&RowControl<'_>>,
    ) -> Option<tilo_ui_base::a11y::SharedAccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let children: Vec<AccessNode> = self
            .formula_chrome
            .iter()
            .enumerate()
            .filter_map(|(start, chrome)| {
                let chrome = chrome.as_ref()?;
                let syntax = match chrome.descriptor.syntax {
                    tilo_ui_math::FormulaSyntax::Tex => "TeX",
                    tilo_ui_math::FormulaSyntax::Typst => "Typst",
                };
                let source = self
                    .blocks
                    .get(start..=chrome.end)?
                    .iter()
                    .map(Block::text)
                    .collect::<Vec<_>>()
                    .join("\n");
                Some(
                    AccessNode::new(Role::Group)
                        .with_name(format!("{syntax} formula"))
                        .with_hashed_key(format!("notes.formula:{}", self.blocks.get(start)?.id))
                        .with_value(source)
                        .with_children(vec![
                            AccessNode::new(Role::ToggleButton)
                                .with_name(widget_text("block-a11y-formula-source"))
                                .with_state(AccessState::new().checked(
                                    chrome.descriptor.mode == tilo_ui_math::FormulaMode::Source,
                                )),
                            AccessNode::new(Role::ToggleButton)
                                .with_name(widget_text("block-a11y-formula-visual"))
                                .with_state(AccessState::new().checked(
                                    chrome.descriptor.mode == tilo_ui_math::FormulaMode::Visual,
                                )),
                        ]),
                )
            })
            .collect();
        // Read each copy control just before the code it acts on. The layout
        // records runs in document order, so each row is consumed once.
        let mut children: Vec<std::sync::Arc<AccessNode>> =
            children.into_iter().map(std::sync::Arc::new).collect();
        let mut rows = self.access_rows(control).into_iter();
        let mut cursor = 0;
        for (bounds, start, end) in &self.code_copy_hits {
            children.extend(rows.by_ref().take(start.saturating_sub(cursor)));
            cursor = *start;
            let Some(run) = self.blocks.get(*start..=*end) else {
                continue;
            };
            let Some(target) = self.code_copy_run_target(*start, *end) else {
                continue;
            };
            let language = run.first().and_then(|block| match &block.kind {
                BlockKind::CodeBlock { lang } => lang.as_deref(),
                _ => None,
            });
            let copy = AccessNode::new(Role::Button)
                .with_name(language.map_or_else(
                    || widget_text("block-editor-copy-code-hint"),
                    |lang| {
                        widget_format("block-a11y-copy-lang", &[("lang", lang.to_string().into())])
                    },
                ))
                .with_action_target(target)
                .with_bounds(*bounds)
                .with_state(AccessState::new().focusable(true));
            children.push(std::sync::Arc::new(copy));
        }
        children.extend(rows);
        if let Some(mut menu) = Widget::accessibility(&*self.slash_menu) {
            fn namespace_targets(node: &mut AccessNode) {
                if let Some(target) = node.action_target.take() {
                    node.action_target = Some(format!("notes.slash-menu:{target}"));
                }
                for child in &mut node.children {
                    namespace_targets(child);
                }
            }
            namespace_targets(&mut menu);
            menu.semantic_key = Some("notes.slash-menu".into());
            menu.bounds = Some(self.slash_menu.get_rect().into());
            children.push(std::sync::Arc::new(menu));
        }
        if let Some(menu) = self.text_menu_access_node() {
            children.push(std::sync::Arc::new(menu));
        }
        let mentions = self.mention_picker.access_rows();
        if !mentions.is_empty() {
            let mut list = AccessNode::new(tilo_ui_base::a11y::Role::List)
                .with_name(widget_text("widget-mention-list"));
            list.semantic_key = Some("editor.mention-picker".into());
            list.bounds = self.mention_picker.rect().map(Into::into);
            list.children = mentions;
            children.push(std::sync::Arc::new(list));
        }
        Some(tilo_ui_base::a11y::SharedAccessNode {
            node: self.document_access_node(),
            children,
        })
    }

    /// Every block's row of the accessibility tree, in order. A row whose block has no table, image
    /// or embedded note is the very row of the last frame while everything it is built from is the
    /// same ([`AccessRowInputs`]); only the others are built. Debug builds build the kept rows too
    /// and prove them equal.
    fn access_rows(
        &self,
        control: Option<&RowControl<'_>>,
    ) -> Vec<std::sync::Arc<tilo_ui_base::a11y::AccessNode>> {
        let total = self.blocks.len();
        let selected_blocks = self
            .retained_block_selection
            .as_ref()
            .and_then(|_| self.selected_block_range());
        // Every block's controls carry the same labels: look each up once,
        // not once per block per frame.
        let labels = AccessRowContext {
            change_type: widget_text("block-editor-change-type"),
            text: tilo_ui_base::i18n::widget_text("widget-block-text"),
            indent: tilo_ui_base::i18n::widget_text("widget-block-indent"),
            outdent: tilo_ui_base::i18n::widget_text("widget-block-outdent"),
            revision: tilo_ui_base::i18n::I18nManager::revision(),
            control,
        };
        let ordinals = numbered_ordinals(&self.blocks);
        let move_flags = self.access_row_move_flags();
        let mut kept = self.access_rows.borrow_mut();
        kept.resize_with(total, || None);
        self.blocks
            .iter()
            .zip(kept.iter_mut())
            .enumerate()
            .map(|(index, (block, slot))| {
                let selected = selected_blocks
                    .as_ref()
                    .is_some_and(|range| range.contains(&index));
                let ordinal = ordinals.get(index).copied().unwrap_or(0);
                let flags = move_flags
                    .get(index)
                    .copied()
                    .unwrap_or((true, true, false));
                let inputs = self.access_row_inputs(
                    (index, total),
                    block,
                    selected,
                    ordinal,
                    &labels,
                    flags,
                );
                let plain = self.access_row_is_plain(block);
                if plain
                    && let Some(row) = slot.as_ref().filter(|row| row.inputs == inputs)
                    && self.kept_access_row_holds(row, index, block, &inputs, &labels)
                {
                    return row.node.clone();
                }
                let node = std::sync::Arc::new(self.access_row(index, block, &inputs, &labels));
                match slot {
                    Some(row) if plain => {
                        row.inputs.update(inputs);
                        row.node = node.clone();
                    }
                    _ => {
                        *slot = plain.then(|| AccessRow {
                            inputs: inputs.into_owned(),
                            node: node.clone(),
                        });
                    }
                }
                node
            })
            .collect()
    }

    fn access_row_move_flags(&self) -> Vec<(bool, bool, bool)> {
        let blocks = &self.blocks;
        let total = blocks.len();
        let (mut meta, mut stack) = (vec![(total, 0usize); total], Vec::<(usize, u8)>::new());
        let (mut prev_end, mut suffix_max, mut neighbor) = (total, 0usize, None::<&Block>);
        for ((idx, block), info) in blocks.iter().enumerate().rev().zip(meta.iter_mut().rev()) {
            let depth = block.indent();
            suffix_max = suffix_max.saturating_add(usize::from(depth >= MAX_LIST_INDENT));
            while stack.last().is_some_and(|&(_, next)| next > depth) {
                stack.pop();
            }
            let sub_end = stack.last().map_or(total, |&(next_idx, _)| next_idx);
            stack.push((idx, depth));
            prev_end = if neighbor
                .replace(block)
                .is_some_and(|n| block.same_code_group(n))
            {
                prev_end
            } else {
                sub_end
            };
            *info = (prev_end, suffix_max);
        }
        meta.push((total, 0));
        let mut flags = Vec::with_capacity(total);
        stack.clear();
        let (mut group_start, mut group_up, mut prev_block) = (0usize, true, None::<&Block>);
        for (idx, (block, &(end, _))) in blocks.iter().zip(&meta).enumerate() {
            let depth = block.indent();
            while stack.last().is_some_and(|&(_, prev)| prev > depth) {
                stack.pop();
            }
            if !prev_block
                .replace(block)
                .is_some_and(|p| p.same_code_group(block))
            {
                group_start = idx;
                group_up = idx == 0 || (depth > 0 && stack.last().is_some_and(|&(_, p)| p < depth));
            }
            stack.push((idx, depth));
            let down = blocks
                .get(end)
                .is_none_or(|adj| depth > 0 && adj.indent() < depth);
            let indent = meta.get(group_start).map(|m| m.1) > meta.get(end).map(|m| m.1);
            flags.push((group_up, down, indent));
        }
        flags
    }

    fn access_row_is_plain(&self, block: &Block) -> bool {
        !matches!(block.kind, BlockKind::Table { .. })
            && !self.image_attachments.contains_key(&block.id)
            && transclusion_target(block).is_none()
            && standalone_markdown_image(block.text()).is_none()
    }

    /// Whether the row kept for `block` is the row it would build now.
    /// Release builds trust its inputs; debug builds build it and compare,
    /// failing a test outright where they differ and rebuilding it (and
    /// logging) in any other debug build, so a row is never stale where it
    /// can be seen.
    fn kept_access_row_holds(
        &self,
        row: &AccessRow,
        index: usize,
        block: &Block,
        inputs: &AccessRowInputs<'_>,
        labels: &AccessRowContext<'_>,
    ) -> bool {
        if !cfg!(debug_assertions) {
            return true;
        }
        let fresh = self.access_row(index, block, inputs, labels);
        let holds = fresh == *row.node;
        assert!(
            holds || !cfg!(any(test, feature = "test-support")),
            "block {} changed its accessibility row with nothing it is kept by changing: kept {:?}, built {fresh:?}",
            block.id,
            row.node,
        );
        if !holds {
            tracing::error!(
                block = %block.id,
                "a block changed its accessibility row with nothing it is kept by changing"
            );
        }
        holds
    }

    fn access_row_inputs<'a>(
        &self,
        (index, total): (usize, usize),
        block: &'a Block,
        selected: bool,
        ordinal: u32,
        labels: &AccessRowContext<'_>,
        (up_disabled, down_disabled, indent_disabled): (bool, bool, bool),
    ) -> AccessRowInputs<'a> {
        let line = block.line.get_rect();
        AccessRowInputs {
            id: std::borrow::Cow::Borrowed(&block.id),
            kind: std::borrow::Cow::Borrowed(&block.kind),
            text: std::borrow::Cow::Borrowed(block.text()),
            marks: std::borrow::Cow::Borrowed(block.line.marks()),
            continues_code: index
                .checked_sub(1)
                .and_then(|prev| self.blocks.get(prev))
                .is_some_and(|prev| prev.same_code_group(block)),
            line_state: block.line.accessibility_state(),
            indent: block.indent(),
            ordinal,
            line,
            controls: self.block_drag_handle_rect(index).unwrap_or(line),
            position: index.saturating_add(1),
            total,
            selected,
            up_disabled,
            down_disabled,
            indent_disabled,
            labels: labels.revision,
            control: labels.control.map(|control| control.key),
            read_only: self.read_only,
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one block's row and every part it can hold, emitted in reading order"
    )]
    fn access_row(
        &self,
        index: usize,
        block: &Block,
        inputs: &AccessRowInputs<'_>,
        labels: &AccessRowContext<'_>,
    ) -> tilo_ui_base::a11y::AccessNode {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::BlockFace, a11y::Role};
        let AccessRowInputs {
            indent,
            ordinal,
            line,
            controls: bounds,
            position,
            total,
            selected,
            up_disabled,
            down_disabled,
            indent_disabled,
            read_only,
            ..
        } = *inputs;
        // Read-only rich text (such as chat/assistant messages) cannot be reordered, retyped, or
        // indented, so omit edit-only block manipulation buttons from its accessibility tree.
        let mut block_children = if read_only {
            Vec::new()
        } else {
            vec![
                AccessNode::new(Role::Button)
                    .with_name(widget_text("block-a11y-move-up"))
                    .with_action_target(Self::block_move_target(&block.id, "up"))
                    .with_bounds(bounds)
                    .with_state(
                        AccessState::new()
                            .focusable(!up_disabled)
                            .disabled(up_disabled),
                    ),
                AccessNode::new(Role::Button)
                    .with_name(widget_text("block-a11y-move-down"))
                    .with_action_target(Self::block_move_target(&block.id, "down"))
                    .with_bounds(bounds)
                    .with_state(
                        AccessState::new()
                            .focusable(!down_disabled)
                            .disabled(down_disabled),
                    ),
                AccessNode::new(Role::Button)
                    .with_name(labels.change_type.clone())
                    .with_action_target(format!("notes.block-type:{}", block.id))
                    .with_bounds(bounds)
                    .with_state(AccessState::new().focusable(true)),
            ]
        };
        if block.kind.is_editable()
            && line.height() > 0.0
            && let Some(text) = block.line.accessibility()
        {
            // Text shown to be read (a message's own text) is read, never typed into: assistive
            // technology and a canvas's mirror offer no field to type in.
            let mut text = text;
            text.state.read_only |= read_only;
            block_children.insert(
                0,
                text.with_name(labels.text.clone())
                    .with_action_target(format!("notes.block-text:{}", block.id))
                    .with_bounds(line),
            );
        }
        if !read_only {
            for (direction, label, disabled) in [
                ("in", &labels.indent, indent_disabled),
                ("out", &labels.outdent, indent == 0),
            ] {
                block_children.push(
                    AccessNode::new(Role::Button)
                        .with_name(label.clone())
                        .with_action_target(format!("notes.block-indent:{}:{direction}", block.id))
                        .with_bounds(bounds)
                        .with_state(AccessState::new().focusable(!disabled).disabled(disabled)),
                );
            }
        }
        if let Some(target) = transclusion_target(block) {
            let name = match &target {
                Card::Page(page) => self.transclusion_previews.get(page).map_or_else(
                    || "embedded note".to_owned(),
                    |preview| preview.title.clone(),
                ),
                Card::Record(reference) => self.reference_title(reference, block.text()),
            };
            let card_bounds = self
                .transclusion_rects
                .get(index)
                .and_then(|entry| entry.as_ref().map(|(rect, _)| *rect))
                .map_or(line, |rect| rect);
            block_children.push(
                AccessNode::new(Role::Button)
                    .with_name(widget_format(
                        "block-a11y-open-embed",
                        &[("title", name.into())],
                    ))
                    .with_description(widget_text("block-a11y-embed-description"))
                    .with_action_target(target.action_target())
                    .with_bounds(card_bounds)
                    .with_state(AccessState::new().focusable(true)),
            );
        }
        if matches!(block.kind, BlockKind::Table { .. }) {
            if let Some(control) = self.table_mode_controls.get(&block.id)
                && let Some(mut button) = control.button.accessibility()
            {
                button = button
                    .with_bounds(control.button.get_rect())
                    .with_action_target(format!("notes.table-mode:{}", block.id));
                block_children.push(button);
                for (prefix, button) in [
                    ("notes.table-add-row", &control.add_row),
                    ("notes.table-add-column", &control.add_column),
                ] {
                    if let Some(node) = button.accessibility() {
                        block_children.push(
                            node.with_bounds(button.get_rect())
                                .with_action_target(format!("{prefix}:{}", block.id)),
                        );
                    }
                }
            }
            let table_bounds = self
                .table_preview_rects
                .get(index)
                .and_then(|entry| *entry)
                .unwrap_or(line);
            let headers = markdown_table_data_rows(block.text())
                .into_iter()
                .next()
                .unwrap_or_default();
            let rows = markdown_table_data_rows(block.text())
                .into_iter()
                .enumerate()
                .map(|(row_index, row)| {
                    let cells = row
                        .into_iter()
                        .enumerate()
                        .map(|(column_index, value)| {
                            let target =
                                format!("notes.table-cell:{}:{row_index}:{column_index}", block.id);
                            let mut input = AccessNode::new(Role::MultilineTextInput)
                                .with_name(decode_table_cell(
                                    headers.get(column_index).copied().unwrap_or(""),
                                ))
                                .with_value(decode_table_cell(value))
                                .with_action_target(target)
                                .with_state(AccessState::new().focusable(true));
                            if let Some(rect) = self
                                .table_editors
                                .get(&block.id)
                                .and_then(|table| table.projected_rect(row_index, column_index))
                            {
                                input = input.with_bounds(rect);
                            }
                            AccessNode::new(Role::Cell)
                                .with_name(if row_index == 0 {
                                    widget_format(
                                        "block-a11y-table-column",
                                        &[("column", column_index.saturating_add(1).into())],
                                    )
                                } else {
                                    widget_format(
                                        "block-a11y-table-cell",
                                        &[
                                            ("row", row_index.into()),
                                            ("column", column_index.saturating_add(1).into()),
                                        ],
                                    )
                                })
                                .with_description(decode_table_cell(
                                    headers.get(column_index).copied().unwrap_or(""),
                                ))
                                .with_value(decode_table_cell(value))
                                .with_children(vec![input])
                        })
                        .collect();
                    AccessNode::new(Role::Row)
                        .with_name(if row_index == 0 {
                            widget_text("block-a11y-table-header-row")
                        } else {
                            widget_format("block-a11y-table-row", &[("row", row_index.into())])
                        })
                        .with_children(cells)
                })
                .collect();
            block_children.push(
                AccessNode::new(Role::Table)
                    .with_name(widget_text("block-a11y-table"))
                    .with_value(block.text())
                    .with_bounds(table_bounds)
                    .with_children(rows),
            );
        }
        if let Some(image) = self.image_attachments.get(&block.id) {
            if let Some(button) = image.button().accessibility() {
                block_children.push(
                    button
                        .with_bounds(image.button().get_rect())
                        .with_action_target(format!(
                            "notes.image-{}:{}",
                            if image.editing { "done" } else { "edit" },
                            block.id
                        )),
                );
            }
            if image.editing {
                block_children.push(
                    AccessNode::new(Role::MultilineTextInput)
                        .with_name(widget_text("notes-image-source"))
                        .with_value(block.text())
                        .with_action_target(format!("notes.image-source:{}", block.id))
                        .with_bounds(line)
                        .with_state(
                            AccessState::new()
                                .focusable(true)
                                .focused(block.line.is_focused()),
                        ),
                );
            }
        }
        if let Some((alt, destination)) = self
            .image_attachments
            .get(&block.id)
            .and_then(|image| standalone_markdown_image(&image.source))
            .or_else(|| standalone_markdown_image(block.text()))
        {
            let bounds = self
                .image_preview_rects
                .get(index)
                .and_then(|entry| *entry)
                .unwrap_or(line);
            block_children.push(
                AccessNode::new(Role::Image)
                    .with_name(if alt.is_empty() {
                        widget_text("block-image-untitled")
                    } else {
                        alt.to_owned()
                    })
                    .with_description(destination)
                    .with_bounds(bounds),
            );
        }
        let mut links = Vec::new();
        for span in block.line.marks() {
            let (name, target) = match &span.mark {
                Mark::Link(id) if !id.is_nil() => (
                    widget_text("block-a11y-open-link"),
                    page_link_action_target(*id),
                ),
                Mark::ExternalLink(url) => (
                    widget_text("block-a11y-open-external"),
                    external_link_action_target(url),
                ),
                Mark::ResourceLink(href) => (
                    tilo_ui_base::i18n::widget_format(
                        "block-a11y-open-resource",
                        &[(
                            "label",
                            tilo_ui_base::i18n::ArgValue::from(
                                block
                                    .text()
                                    .get(span.range.clone())
                                    .unwrap_or_default()
                                    .to_owned(),
                            ),
                        )],
                    ),
                    resource_link_action_target(href),
                ),
                _ => continue,
            };
            if read_only {
                use tilo_ui_base::a11y::InlineLink;
                let link = match &span.mark {
                    Mark::ExternalLink(url) => InlineLink::Web(url.as_str().into()),
                    _ => InlineLink::Action(target.as_str().into()),
                };
                links.push((span.range.clone(), link));
            }
            block_children.push(
                AccessNode::new(Role::Link)
                    .with_name(name)
                    .with_value(block.text().get(span.range.clone()).unwrap_or_default())
                    .with_action_target(target)
                    .with_bounds(line)
                    .with_state(AccessState::new().focusable(true)),
            );
        }
        if read_only
            && !block.line.marks().is_empty()
            && let Some(text) = block_children.first_mut()
            && matches!(text.role, Role::TextInput | Role::MultilineTextInput)
        {
            text.block_face = Some(inline_face(block, &links));
        }
        if let Some(control) = labels.control {
            block_children.push((control.build)(&block.id, line));
        }
        let level = usize::from(indent).saturating_add(1);
        // What the block says is its name, so a reader hears the document by
        // rows; an empty one is named by its kind and place. The kind stays
        // in the kind's own words, which the role alone does not say.
        let said = block.text().lines().next().unwrap_or_default().trim();
        let name = if said.is_empty() {
            widget_format(
                "block-a11y-block",
                &[
                    (
                        "kind",
                        accessible_block_name(&block.kind, Some(ordinal)).into(),
                    ),
                    ("position", position.into()),
                ],
            )
        } else {
            said.to_owned()
        };
        let checked = match block.kind {
            BlockKind::Checklist { done, .. } => Some(done),
            _ => None,
        };
        if let Some(checked) = checked {
            let mut checkbox = AccessNode::new(Role::Checkbox)
                .with_name(name.clone())
                .with_state(
                    AccessState::new()
                        .checked(checked)
                        .read_only(read_only)
                        .focusable(!read_only),
                );
            if !read_only {
                checkbox = checkbox.with_action_target(format!("notes.block-check:{}", block.id));
            }
            if let Some(bounds) = self.checklist_box_rect(block) {
                checkbox = checkbox.with_bounds(bounds);
            }
            block_children.push(checkbox);
        }
        let mut group = AccessNode::new(Role::ListItem)
            .with_name(name)
            .with_item(block.id.clone())
            .with_action_target(format!("notes.block:{}", block.id))
            .with_role_description(accessible_block_name(&block.kind, Some(ordinal)))
            .with_state(AccessState::new().selected(selected).focusable(true))
            .with_position(position, total)
            .with_level(level)
            .with_bounds(line)
            .with_children(block_children);
        group.block_face = match block.kind {
            BlockKind::Heading(level) => Some(BlockFace::Heading(level)),
            BlockKind::Numbered { indent } => Some(BlockFace::Numbered {
                ordinal,
                depth: indent,
            }),
            BlockKind::Bullet { .. } => Some(BlockFace::Bullet),
            BlockKind::Quote => Some(BlockFace::Quote),
            BlockKind::Callout(_) => Some(BlockFace::Callout),
            BlockKind::CodeBlock { ref lang } => Some(BlockFace::Code {
                language: lang.as_deref().map(Into::into),
                continued: inputs.continues_code,
            }),
            BlockKind::Divider => Some(BlockFace::Divider),
            BlockKind::Paragraph
            | BlockKind::Checklist { .. }
            | BlockKind::Table { .. }
            | BlockKind::Toc => None,
        };
        if level > 1 {
            group.with_description(widget_format(
                "block-a11y-level",
                &[("level", level.into())],
            ))
        } else {
            group
        }
    }

    fn block_move_target(block_id: &str, direction: &str) -> String {
        format!("notes.block-move:{block_id}:{direction}")
    }

    fn parse_block_move_target(target: &str) -> Option<(&str, bool)> {
        let (id, direction) = target.strip_prefix("notes.block-move:")?.rsplit_once(':')?;
        match direction {
            "up" => Some((id, true)),
            "down" => Some((id, false)),
            _ => None,
        }
    }

    fn move_block_from_semantics(&mut self, target: &str) -> bool {
        let Some((block_id, up)) = Self::parse_block_move_target(target) else {
            return false;
        };
        let Some(source) = self.blocks.iter().position(|block| block.id == block_id) else {
            return false; // Stable target from a stale AT tree: refuse safely.
        };
        let Some(target_index) = self.neighboring_group(source, up) else {
            return false;
        };
        self.begin_edit();
        if !self.move_block_to(source, target_index) {
            return false;
        }
        let ops = self.take_edit_ops();
        self.pending_semantic_ops.extend(ops);
        true
    }

    fn edit_from_semantics(&mut self, command: &str) -> bool {
        if command.starts_with("table-") {
            let Some((id, row, column)) = self.focused_table_cell() else {
                return false;
            };
            let Some(index) = self.blocks.iter().position(|block| block.id == id) else {
                return false;
            };
            self.begin_edit();
            let changed = self.edit_table_structure(index, row, column, command);
            let ops = self.take_edit_ops();
            self.pending_semantic_ops.extend(ops);
            return changed;
        }
        let edits = self.clipboard_command(command);
        let ops = self.take_edit_ops();
        self.pending_semantic_ops.extend(ops);
        edits
    }

    fn try_move_focused_block_shortcut(
        &mut self,
        event: &WindowEvent,
        ctx: &mut EventCtx<'_>,
    ) -> bool {
        use winit::event::{ElementState, KeyEvent};
        let WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    logical_key: Key::Named(key @ (NamedKey::ArrowUp | NamedKey::ArrowDown)),
                    state: ElementState::Pressed,
                    ..
                },
            ..
        } = event
        else {
            return false;
        };
        let modifiers = ctx.modifiers.state();
        if !modifiers.alt_key() || modifiers.control_key() || modifiers.super_key() {
            return false;
        }
        let Some(source) = self.focused else {
            return false;
        };
        if let Some(target) = self.neighboring_group(source, *key == NamedKey::ArrowUp) {
            self.move_block_to(source, target);
        }
        *ctx.handled = true;
        // Consume edge attempts too: Alt+Arrow must never unexpectedly move
        // the text caret when a screen-reader user is moving blocks.
        true
    }

    /// Paint the drag handle of the block holding the caret, the hovered one
    /// and the dragged one. Returns where each handle painted.
    fn draw_block_drag_affordance(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
    ) -> Vec<Rect> {
        let tokens = &theme.tokens;
        let hovered = self.hovered_block();
        let opacity = self.handle_reveal.drawn_opacity();
        let mut painted = Vec::new();
        // At most three blocks show a handle: the dragged one, the caret's and
        // the hovered one. Only those are measured.
        let mut shown = [
            self.block_drag.map(|drag| drag.source),
            self.focused.filter(|_| self.is_focused),
            hovered,
        ];
        shown.compact_sort();
        let mut previous = None;
        for index in shown.into_iter().flatten() {
            if previous.replace(index) == Some(index) {
                continue;
            }
            let Some(handle) = self.block_drag_handle_rect(index) else {
                continue;
            };
            let active = self.block_drag.is_some_and(|drag| drag.source == index);
            // The caret's and the hovered block's handles show only while the
            // pointer has moved since the last keystroke; a dragged one always.
            if !active && opacity <= 0.0 {
                continue;
            }
            let shown = if active { 1.0 } else { opacity };
            painted.push(handle);
            let color = tokens.colors.text_primary.with_alpha_factor(0.72 * shown);
            let center = handle.center();
            let scale = self.text_scale;
            let dot_r = 1.25 * scale;
            let col_pitch = (3.0 * scale).min(handle.width() / 2.0 - dot_r);
            let row_pitch = 5.0 * scale;
            if active || handle.contains(self.last_mouse_pos) {
                scene.fill(
                    vello::peniko::Fill::NonZero,
                    transform,
                    tokens.colors.text_primary.with_alpha_factor(if active {
                        0.22
                    } else {
                        0.12 * shown
                    }),
                    None,
                    &vello::kurbo::RoundedRect::from_rect(handle, 4.0),
                );
            }
            for col in [-col_pitch, col_pitch] {
                for row in [-row_pitch, 0.0, row_pitch] {
                    let dot = Rect::new(
                        center.x + col - dot_r,
                        center.y + row - dot_r,
                        center.x + col + dot_r,
                        center.y + row + dot_r,
                    );
                    scene.fill(vello::peniko::Fill::NonZero, transform, color, None, &dot);
                }
            }
        }
        painted
    }

    /// Where the drag handle the pointer's block shows was painted, if any:
    /// it follows the pointer, not the text, so a host that copies a scroll
    /// of the text repaints it where it is and where it was.
    pub fn hover_handle(&self) -> Option<Rect> {
        if self.block_drag.is_some() {
            return None;
        }
        self.hovered_block()
            .and_then(|index| self.block_drag_handle_rect(index))
    }

    /// Everything the last draw may have painted for where the pointer is
    /// rather than where the text is: the hovered block's drag handle, the
    /// copy chrome of each code run (lit under the pointer), each table's
    /// add-row and add-column controls (shown under it) and each image's
    /// button (shown under it). The text moves under a resting pointer, so a
    /// host that copies a scroll of the text repaints these where they are
    /// and where they were.
    pub fn pointer_chrome(&self) -> Vec<Rect> {
        let mut chrome: Vec<Rect> = self.hover_handle().into_iter().collect();
        chrome.extend(self.code_copy_hits.iter().map(|(rect, _, _)| *rect));
        for control in self.table_mode_controls.values() {
            chrome.extend([control.add_row.get_rect(), control.add_column.get_rect()]);
        }
        chrome.extend(
            self.image_attachments
                .values()
                .map(|image| image.button().get_rect()),
        );
        chrome.retain(|rect| rect.width() > 0.0 && rect.height() > 0.0);
        chrome
    }

    fn hovered_block(&self) -> Option<usize> {
        (0..self.blocks.len()).find_map(|index| {
            let line = self.block_paint_rect(index)?;
            let handle = self.block_drag_handle_rect(index)?;
            Rect::new(handle.x0, line.y0, line.x1, line.y1)
                .contains(self.last_mouse_pos)
                .then_some(index)
        })
    }

    fn hovered_drag_handle(&self) -> Option<usize> {
        (0..self.blocks.len()).find(|&index| {
            self.block_drag_handle_rect(index)
                .is_some_and(|rect| rect.contains(self.last_mouse_pos))
        })
    }

    fn draw_block_drop_indicator(
        &self,
        scene: &mut Scene,
        transform: Affine,
        color: vello::peniko::Color,
        drag: BlockDrag,
    ) {
        let Some((group, boundary)) = self.group_move_boundary(drag.source, drag.target) else {
            return;
        };
        let after = boundary > group.start;
        let index = if after {
            boundary.saturating_sub(1)
        } else {
            boundary
        };
        let Some(rect) = self.block_paint_rect(index) else {
            return;
        };
        let y = if after { rect.y1 } else { rect.y0 };
        let x0 = self
            .block_paint_rect(group.start)
            .map_or(rect.x0, |source| source.x0);
        let insertion = Rect::new(x0 - 4.0, y - 1.0, rect.x1, y + 1.0);
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            color,
            None,
            &insertion,
        );
    }

    fn open_block_type_menu(&mut self, index: usize) -> bool {
        let Some(anchor_rect) = self.block_drag_handle_rect(index) else {
            return false;
        };
        self.focus_block(index, CursorPlacement::Start);
        self.slash_menu.set_caret(
            Rect::new(
                anchor_rect.x1 + 6.0 * self.text_scale,
                anchor_rect.y0,
                anchor_rect.x1 + 6.0 * self.text_scale,
                anchor_rect.y0,
            ),
            self.popover_bounds,
        );
        self.slash_menu.set_inline(false);
        self.slash_menu.set_filter("");
        self.slash_menu.set_visible(true);
        self.slash_open_at = None;
        self.slash_anchor_caret = None;
        self.dirty = true;
        true
    }

    fn take_block_drag(&mut self) -> Option<BlockDrag> {
        self.block_drag_scroll.cancel();
        self.block_drag.take()
    }

    pub fn block_drag_active(&self) -> bool {
        self.block_drag.is_some_and(|drag| drag.active)
    }

    pub fn tick_block_drag(
        &mut self,
        viewport: Rect,
        elapsed: tilo_process_services::time::Duration,
    ) -> f64 {
        if !self.block_drag_active() {
            return 0.0;
        }
        self.block_drag_scroll
            .tick(viewport, elapsed, tilo_process_services::time::now())
            .scroll_delta
    }

    pub fn retarget_block_drag(&mut self) {
        let y = self.last_mouse_pos.y;
        let Some(mut drag) = self.block_drag.filter(|drag| drag.active) else {
            return;
        };
        if let Some(target) = self.block_at_y(y)
            && target != drag.target
        {
            drag.target = target;
            self.block_drag = Some(drag);
            self.dirty = true;
        }
    }

    /// Complete or cancel a handle drag before normal text routing sees its
    /// terminal event. A cancelled drag never changed the projection; a drop
    /// is immediately captured by the semantic action bridge.
    fn handle_block_drag_lifecycle(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        let escape = matches!(
            event,
            WindowEvent::KeyboardInput {
                event: KeyEvent {
                    logical_key: Key::Named(NamedKey::Escape),
                    state: winit::event::ElementState::Pressed,
                    ..
                },
                ..
            }
        );
        if (escape || matches!(event, WindowEvent::Focused(false)))
            && self.take_block_drag().is_some()
        {
            *ctx.handled = true;
            self.dirty = true;
            return true;
        }
        let released = matches!(
            event,
            WindowEvent::MouseInput {
                state: winit::event::ElementState::Released,
                button: MouseButton::Left,
                ..
            }
        );
        let Some(drag) = released.then(|| self.take_block_drag()).flatten() else {
            return false;
        };
        if drag.active {
            let _ = self.move_block_to(drag.source, drag.target);
        } else {
            let _ = self.open_block_type_menu(drag.source);
        }
        *ctx.handled = true;
        self.dirty = true;
        true
    }

    pub fn set_link_pages(&mut self, pages: Vec<PageEntry>) {
        self.link_pages_offered = true;
        self.link_popover.set_items(pages);
        self.refresh_slash_commands();
    }

    pub fn set_links(&mut self, links: impl IntoIterator<Item = (String, String)>) {
        let entries: Vec<PageEntry> = links
            .into_iter()
            .map(|(reference, title)| PageEntry::link(&reference, &title))
            .collect();
        self.link_pages_offered = !entries.is_empty();
        self.link_popover.set_items(entries);
        self.refresh_slash_commands();
    }

    pub fn set_view_commands(&mut self, commands: &[String]) {
        self.view_commands = commands.to_vec();
        self.refresh_slash_commands();
    }

    /// The slash menu's rows: the block kinds, a link when there are pages or records to link,
    /// and each command the host or the view answers.
    fn refresh_slash_commands(&mut self) {
        let mut host = self.host_commands.clone();
        host.extend(
            self.view_commands
                .iter()
                .map(|label| SlashHostCommand::Named(label.clone())),
        );
        self.slash_menu.set_commands(self.link_pages_offered, &host);
    }

    /// Run `command` with the label of the view's slash command the person chose, each time.
    pub fn on_command(&mut self, command: impl FnMut(&str) + 'static) {
        self.view_command = Some(Box::new(command));
    }

    /// The document's headings, each with its level (1 for `#`), in the order they stand.
    #[must_use]
    pub fn headings(&self) -> Vec<(u8, String)> {
        self.blocks
            .iter()
            .filter_map(|block| match block.kind {
                BlockKind::Heading(level) => Some((level, block.text().to_owned())),
                _ => None,
            })
            .collect()
    }

    /// Supply an asynchronous, host-policy-owned image loader. The editor
    /// never performs filesystem or network access itself.
    pub fn set_image_store(&mut self, store: Option<tilo_ui_base::ImageStore>) {
        self.image_store = store;
        self.image_dimensions.clear();
        self.dirty = true;
        self.structure_dirty = true;
    }

    /// A picture's sizing handle: a pill on the picture, ringed so it reads
    /// on light and dark pictures alike.
    fn draw_image_resize_handle(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        handle: Rect,
    ) {
        let pill = vello::kurbo::RoundedRect::from_rect(handle, handle.width() / 2.0);
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            theme.tokens.colors.surfaces.raised,
            None,
            &pill,
        );
        scene.stroke(
            &vello::kurbo::Stroke::new(self.text_scale),
            transform,
            theme.tokens.colors.text_dim,
            None,
            &pill,
        );
    }

    fn image_plate(&self, index: usize) -> Option<Rect> {
        let preview = (*self.image_preview_rects.get(index)?)?;
        let block = self.blocks.get(index)?;
        let image = self.image_attachments.get(&block.id)?;
        let (_, destination) = standalone_markdown_image(&image.source)?;
        Some(
            self.image_dimensions
                .get(destination)
                .map_or(preview, |dimensions| {
                    fitted_image_rect(preview, *dimensions)
                }),
        )
    }

    fn image_resize_handle(&self, index: usize) -> Option<Rect> {
        let block = self.blocks.get(index)?;
        let image = self.image_attachments.get(&block.id)?;
        if image.editing {
            return None;
        }
        let plate = self.image_plate(index)?;
        let shown = self
            .image_resize
            .is_some_and(|resize| resize.index == index)
            || plate.contains(self.last_mouse_pos)
            || (self.is_focused && self.focused == Some(index));
        if !shown || plate.width() < 64.0 * self.text_scale {
            return None;
        }
        let half_width = 3.0 * self.text_scale;
        let half_height = (16.0 * self.text_scale).min(plate.height() / 4.0);
        let x = plate.x1 - 10.0 * self.text_scale;
        let y = plate.center().y;
        Some(Rect::new(
            x - half_width,
            y - half_height,
            x + half_width,
            y + half_height,
        ))
    }

    /// Size pictures with their handles: a press on one starts, the pointer
    /// moving resizes the picture live, and the release writes the width
    /// into the block (`![alt|480](…)`), one undo step.
    fn handle_image_resize(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        use winit::event::{ElementState, MouseButton};
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let Some(resize) = self.image_resize.as_mut() else {
                    return false;
                };
                let point = ctx.logical(position);
                let scale = self.text_scale.max(0.01);
                let column = self
                    .image_preview_rects
                    .get(resize.index)
                    .and_then(|rect| *rect)
                    .map_or(f64::INFINITY, |rect| rect.width() / scale);
                let min_w = f64::from(*IMAGE_WIDTH_RANGE.start());
                let width = (resize.start_width + (point.x - resize.start_x) / scale)
                    .clamp(min_w, column.max(min_w));
                let width =
                    tilo_ui_base::num::u32_of_i64(tilo_ui_base::num::i64_of_f64(width.round()));
                if width != resize.width {
                    resize.width = width;
                    self.structure_dirty = true;
                    self.dirty = true;
                }
                self.last_mouse_pos = point;
                *ctx.handled = true;
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: winit::event::MouseButton::Left,
                ..
            } => {
                let Some(index) = (0..self.blocks.len()).find(|&index| {
                    self.image_resize_handle(index).is_some_and(|handle| {
                        handle.inflate(4.0, 4.0).contains(self.last_mouse_pos)
                    })
                }) else {
                    return false;
                };
                let Some(plate) = self.image_plate(index) else {
                    return false;
                };
                let start_width = plate.width() / self.text_scale.max(0.01);
                self.image_resize = Some(ImageResize {
                    index,
                    start_x: self.last_mouse_pos.x,
                    start_width,
                    width: tilo_ui_base::num::u32_of_i64(tilo_ui_base::num::i64_of_f64(
                        start_width.round(),
                    )),
                });
                *ctx.handled = true;
                self.dirty = true;
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let Some(resize) = self.image_resize.take() else {
                    return false;
                };
                if let Some(block) = self.blocks.get_mut(resize.index)
                    && let Some(sized) = with_markdown_image_width(block.text(), resize.width)
                    && sized != block.text()
                {
                    block.line.set_text(&sized);
                    if let Some(image) = self.image_attachments.get_mut(&block.id) {
                        image.source.clone_from(&sized);
                    }
                    self.edit_pending = true;
                    self.commit_pending = true;
                }
                self.structure_dirty = true;
                self.dirty = true;
                *ctx.handled = true;
                true
            }
            _ => false,
        }
    }

    fn set_image_source_mode(&mut self, id: &str, editing: bool) -> bool {
        let Some(image) = self.image_attachments.get_mut(id) else {
            return false;
        };
        image.editing = editing;
        image.edit.set_focus(false);
        image.done.set_focus(false);
        if let Some(index) = self.blocks.iter().position(|block| block.id == id) {
            self.focus_block(index, CursorPlacement::Start);
        }
        self.structure_dirty = true;
        self.dirty = true;
        true
    }

    #[expect(
        clippy::too_many_lines,
        clippy::indexing_slicing,
        reason = "one cohesive image interaction state machine validates the active block before indexing"
    )]
    fn handle_image_event(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        use winit::event::{ElementState, MouseButton};
        if *ctx.handled {
            return false;
        }
        if self.handle_image_resize(event, ctx) {
            return true;
        }
        if let WindowEvent::CursorMoved { position, .. } = event {
            self.last_mouse_pos = ctx.logical(position);
        }
        for (index, block) in self.blocks.iter().enumerate() {
            if let Some(image) = self.image_attachments.get_mut(&block.id) {
                let hovered = self
                    .image_preview_rects
                    .get(index)
                    .and_then(|rect| *rect)
                    .is_some_and(|rect| rect.contains(self.last_mouse_pos));
                let visible = image.editing
                    || hovered
                    || image.button().is_focused()
                    || (self.is_focused && self.focused == Some(index));
                if visible && let Some(node) = image.laid_out_node() {
                    image
                        .button_mut()
                        .handle_event(event, &mut ctx.reborrow(ctx.path, node));
                    if *ctx.handled {
                        return true;
                    }
                }
            }
        }
        if matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            }
        ) {
            let hit = self
                .image_preview_rects
                .iter()
                .enumerate()
                .find_map(|(index, rect)| {
                    rect.filter(|rect| rect.contains(self.last_mouse_pos))
                        .map(|_| index)
                });
            if let Some(index) = hit {
                self.focus_block(index, CursorPlacement::Start);
                *ctx.focus_target = Some(ctx.node_id);
                *ctx.handled = true;
                self.dirty = true;
                return true;
            }
        }
        if !self.is_focused {
            return false;
        }
        let Some(index) = self.focused else {
            return false;
        };
        let Some(block) = self.blocks.get(index) else {
            return false;
        };
        let id = block.id.clone();
        let Some(image) = self.image_attachments.get(&id) else {
            return false;
        };
        let editing = image.editing;
        if let WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    logical_key,
                    state: ElementState::Pressed,
                    ..
                },
            ..
        } = event
        {
            if editing {
                if matches!(logical_key, Key::Named(NamedKey::Escape)) {
                    self.set_image_source_mode(&id, false);
                    *ctx.handled = true;
                    return true;
                }
                return false;
            }
            let control = ctx.modifiers.state().control_key() || ctx.modifiers.state().super_key();
            if control && let Key::Character(key) = logical_key {
                if key == "c" {
                    // Browser cut first copies to its event clipboard. Copying
                    // a preview must not expose a replacement text selection.
                    clipboard_copy(self.blocks[index].text());
                    *ctx.handled = true;
                    return true;
                }
                if matches!(key.as_str(), "x" | "v") {
                    let cutting = key == "x";
                    if cutting && !clipboard_copy_accepted(self.blocks[index].text()) {
                        *ctx.handled = true;
                        return true;
                    }
                    let replacement = if cutting {
                        String::new()
                    } else {
                        let Some(text) = clipboard_paste() else {
                            *ctx.handled = true;
                            return true;
                        };
                        text
                    };
                    let end = self.blocks[index].text().len();
                    self.select_document_range(
                        DocumentPosition {
                            block: index,
                            byte: 0,
                        },
                        DocumentPosition {
                            block: index,
                            byte: end,
                        },
                    );
                    self.replace_document_selection(&replacement);
                    *ctx.handled = true;
                    return true;
                }
                *ctx.handled = true;
                return true;
            }
            match logical_key {
                Key::Named(NamedKey::Enter | NamedKey::F2) => {
                    self.set_image_source_mode(&id, true);
                }
                Key::Named(NamedKey::ArrowUp | NamedKey::ArrowLeft) => {
                    self.focus_adjacent_visual_row(index, false);
                }
                Key::Named(NamedKey::ArrowDown | NamedKey::ArrowRight) => {
                    self.focus_adjacent_visual_row(index, true);
                }
                Key::Named(NamedKey::Backspace | NamedKey::Delete) => {
                    let end = self.blocks[index].text().len();
                    self.select_document_range(
                        DocumentPosition {
                            block: index,
                            byte: 0,
                        },
                        DocumentPosition {
                            block: index,
                            byte: end,
                        },
                    );
                    self.replace_document_selection("");
                }
                Key::Named(NamedKey::Tab) => return false,
                _ => {}
            }
            *ctx.handled = true;
            self.dirty = true;
            return true;
        }
        if !editing && matches!(event, WindowEvent::Ime(_)) {
            *ctx.handled = true;
            return true;
        }
        false
    }

    fn refresh_image_attachments(&mut self) {
        let had: Vec<String> = self.image_attachments.keys().cloned().collect();
        let commands = self
            .image_attachments
            .iter()
            .filter_map(|(id, image)| image.command.take().map(|editing| (id.clone(), editing)))
            .collect::<Vec<_>>();
        for (id, editing) in commands {
            self.set_image_source_mode(&id, editing);
        }
        self.image_attachments.retain(|id, image| {
            self.blocks.iter().any(|block| {
                block.id == *id
                    && matches!(block.kind, BlockKind::Paragraph)
                    && (image.editing || standalone_markdown_image(block.text()).is_some())
            })
        });
        for block in &self.blocks {
            if matches!(block.kind, BlockKind::Paragraph)
                && standalone_markdown_image(block.text()).is_some()
            {
                let attachment = self
                    .image_attachments
                    .entry(block.id.clone())
                    .or_insert_with(|| ImageAttachment::new(&block.id, block.text()));
                attachment.source = block.text().into();
            }
        }
        if self.image_attachments.len() != had.len()
            || had
                .iter()
                .any(|id| !self.image_attachments.contains_key(id))
        {
            self.structure_dirty = true;
            self.dirty = true;
        }
    }

    /// Offer the correction for the word that has rested under the caret
    /// (a pause at the end of a word, the caret back on an earlier one).
    /// Its line asked to be woken when the word settles, but the frame that
    /// wake brings repaints only a dirty editor: without this the chip
    /// showed only when something else happened to repaint the line.
    fn settle_caret_suggestion_at(&mut self, now: tilo_process_services::time::Instant) {
        let Some(block) = self.focused.and_then(|index| self.blocks.get_mut(index)) else {
            return;
        };
        if block.line.inner_mut().settle_suggestion_at(now) {
            self.dirty = true;
        }
    }

    fn document_access_node(&self) -> tilo_ui_base::a11y::AccessNode {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let node = AccessNode::new(Role::Document)
            .with_description(widget_text("block-a11y-document"))
            .with_state(
                AccessState::new()
                    .focusable(self.is_focusable())
                    .focused(self.is_focused())
                    .read_only(self.read_only)
                    .multiline(true),
            );
        // The hint a person reads where they type, said as the placeholder it is, under the
        // editor's own instructions. It is the hint the drawing shows: one empty paragraph and
        // nothing else, never a document that holds an image, a table or a divider.
        let draws_hint = self.blocks.len() == 1
            && matches!(
                self.blocks.first().map(|block| &block.kind),
                Some(BlockKind::Paragraph)
            )
            && self
                .blocks
                .first()
                .is_some_and(|block| block.text().is_empty());
        if draws_hint {
            node.with_placeholder(self.empty_hint.clone())
        } else {
            node
        }
    }

    fn refresh_image_dimensions(&mut self) {
        let sources = self
            .image_attachments
            .values()
            .filter_map(|image| standalone_markdown_image(&image.source).map(|(_, source)| source))
            .collect::<std::collections::HashSet<_>>();
        self.image_dimensions
            .retain(|source, _| sources.contains(source.as_str()));
        let Some(store) = self.image_store.as_ref() else {
            return;
        };
        for source in sources {
            if let Some(image) = store.get(source) {
                let dimensions = (image.width.max(1), image.height.max(1));
                if self.image_dimensions.get(source) != Some(&dimensions) {
                    self.image_dimensions.insert(source.to_string(), dimensions);
                    self.structure_dirty = true;
                    self.dirty = true;
                }
            }
        }
    }

    /// Preload currently referenced images for deterministic offscreen shots.
    /// Live UI code must rely on [`Widget::needs_animation_frame`] instead.
    #[doc(hidden)]
    pub fn prewarm_images_for_shots(&self) -> bool {
        let Some(store) = self.image_store.as_ref() else {
            return false;
        };
        let mut sources = Vec::new();
        for (_, source) in self
            .blocks
            .iter()
            .filter_map(|block| standalone_markdown_image(block.text()))
        {
            sources.push(source);
            let _ = store.get(source);
        }
        store.block_until_idle(tilo_process_services::time::Duration::from_secs(2));
        !sources.is_empty()
            && sources
                .into_iter()
                .all(|source| store.get(source).is_some())
    }

    pub fn link_popover(&self) -> &LinkPopover {
        &self.link_popover
    }

    #[doc(hidden)]
    pub fn link_popover_mut(&mut self) -> &mut LinkPopover {
        &mut self.link_popover
    }

    /// Resolve a link against the exact geometry produced by the live draw.
    /// A stale layout intentionally refuses rather than approximating with a
    /// different theme or font.
    pub fn link_at_point(&self, point: Point) -> Option<LinkTarget> {
        if let Some(page) = self
            .transclusion_rects
            .iter()
            .flatten()
            .find_map(|(rect, card)| match card {
                Card::Page(id) if rect.contains(point) => Some(*id),
                Card::Page(_) | Card::Record(_) => None,
            })
        {
            return Some(LinkTarget::Page(page));
        }
        self.live_link_hits
            .iter()
            .find_map(|(rect, target)| rect.contains(point).then(|| target.clone()))
    }

    /// Open what the card a click landed on projects, or what a link inside it names. A page
    /// the host keeps is left to it ([`Self::link_at_point`]); a record any app keeps is
    /// activated as the reference it is, so the host opens it wherever it lives. `true` when a
    /// card was.
    /// Open what `reference` names, as activating it does.
    fn open_reference(&mut self, reference: &str) {
        if let Some(open) = self.references.on_open.as_mut() {
            open(reference);
        }
    }

    pub fn take_external_link_open(&mut self) -> Option<String> {
        self.pending_external_link_opens.pop()
    }

    pub fn take_resource_link_open(&mut self) -> Option<String> {
        self.pending_resource_link_opens.pop()
    }

    /// Images for legacy hosts which insert after the caret. Canonical hosts
    /// use [`Self::take_image_paste_requests`] to replace the captured selection.
    pub fn take_pasted_images(&mut self) -> Vec<tilo_process_services::clipboard::ClipboardImage> {
        self.take_image_paste_requests()
            .into_iter()
            .map(|request| request.image)
            .collect()
    }

    pub fn take_image_paste_requests(&mut self) -> Vec<ImagePasteRequest> {
        std::mem::take(&mut self.pasted_images)
    }

    pub(crate) fn image_paste_target(&self) -> Option<ImagePasteTarget> {
        let index = self.focused?;
        let block = self.blocks.get(index)?;
        let preview = self
            .image_attachments
            .get(&block.id)
            .is_some_and(|image| !image.editing);
        let selection = self
            .document_selection
            .filter(|selection| selection.anchor != selection.cursor)
            .map(DocumentSelection::ordered)
            .or_else(|| {
                let (start, end) = if preview {
                    (0, block.text().len())
                } else {
                    block.line.selection_range()?
                };
                (start != end).then_some((
                    DocumentPosition {
                        block: index,
                        byte: start,
                    },
                    DocumentPosition {
                        block: index,
                        byte: end,
                    },
                ))
            });
        let Some((start, mut end)) = selection else {
            return Some(ImagePasteTarget::After(block.id.clone()));
        };
        if end.byte == 0 && end.block > start.block {
            end.block = end.block.saturating_sub(1);
            end.byte = self.blocks.get(end.block)?.text().len();
        }
        let selected = self.blocks.get(start.block..=end.block)?;
        Some(ImagePasteTarget::Replace {
            blocks: selected.iter().map(Block::content).collect(),
            start_byte: start.byte,
            end_byte: end.byte,
        })
    }

    pub(crate) fn paste_image(&mut self) -> bool {
        self.dirty = true;
        if self.read_only || self.is_composing() {
            return false;
        }
        let in_prose = self
            .focused
            .and_then(|index| self.blocks.get(index))
            .is_some_and(|block| {
                !matches!(
                    block.kind,
                    BlockKind::CodeBlock { .. } | BlockKind::Table { .. }
                )
            });
        if !in_prose {
            return false;
        }
        let Some(image) = tilo_ui_base::clipboard_paste_image() else {
            return false;
        };
        let Some(target) = self.image_paste_target() else {
            return false;
        };
        // A host that keeps pictures itself is handed the paste, and the picture goes in at the
        // caret here, as the host's own change of the document.
        match self.keep_pasted_picture(&image) {
            Some(Ok(kept)) => self.place_picture(&kept, target),
            // A picture the host could not keep is never lost in silence: the window says why.
            Some(Err(refusal)) => {
                ui::control_notice::say_in_window(&refusal.words());
                true
            }
            None => {
                self.pasted_images.push(ImagePasteRequest { image, target });
                true
            }
        }
    }

    fn copy_code_run(&mut self, start: usize, end: usize) -> bool {
        if self.fenced_code_run(start) != Some((start, end)) {
            return false;
        }
        let Some(run) = self.blocks.get(start..=end) else {
            return false;
        };
        let Some((first, rest)) = run.split_first() else {
            return false;
        };
        if !matches!(first.kind, BlockKind::CodeBlock { .. })
            || rest
                .iter()
                .any(|block| !matches!(block.kind, BlockKind::CodeBlock { .. }))
        {
            return false;
        }
        clipboard_copy(&run.iter().map(Block::text).collect::<Vec<_>>().join("\n"));
        self.copied_code_start = Some(start);
        self.copied_code_feedback = Some((first.id.clone(), tilo_process_services::time::now()));
        self.dirty = true;
        true
    }

    fn code_copy_target(block: &Block) -> String {
        match &block.code_group {
            Some(group) => format!("notes.code-copy:group:{group}"),
            None => format!("notes.code-copy:block:{}", block.id),
        }
    }

    fn code_copy_run_target(&self, start: usize, end: usize) -> Option<String> {
        let run = self.blocks.get(start..=end)?;
        let first = run.first()?;
        if let Some(group) = &first.code_group
            && self.blocks.iter().enumerate().any(|(index, block)| {
                !(start..=end).contains(&index) && block.code_group.as_ref() == Some(group)
            })
        {
            // Conversion or a concurrent edit can split an authored fence.
            // Address the visible fragment without rewriting collaborative
            // identities during projection. Both boundaries are observed so
            // an old Copy button cannot silently expand after Undo or a merge.
            return Some(format!(
                "notes.code-copy:fragment:{group}:{}:{}",
                first.id,
                run.last()?.id
            ));
        }
        Some(Self::code_copy_target(first))
    }

    fn resolve_code_copy_target(&self, target: &str) -> Option<(usize, usize)> {
        let rest = target.strip_prefix("notes.code-copy:")?;
        let (kind, id) = rest.split_once(':')?;
        if kind == "fragment" {
            let (group, boundaries) = id.split_once(':')?;
            let (first, last) = boundaries.split_once(':')?;
            let index = self.blocks.iter().position(|block| {
                block.id == first && block.code_group.as_deref() == Some(group)
            })?;
            let (start, end) = self.fenced_code_run(index)?;
            return (start == index
                && self.blocks.get(end)?.id == last
                && self.code_copy_run_target(start, end).as_deref() == Some(target))
            .then_some((start, end));
        }
        let index = match kind {
            "group" => self
                .blocks
                .iter()
                .position(|block| block.code_group.as_deref() == Some(id))?,
            "block" => self
                .blocks
                .iter()
                .position(|block| block.id == id && block.code_group.is_none())?,
            _ => return None,
        };
        let (start, end) = self.fenced_code_run(index)?;
        // A conflicted or split group is ambiguous. Do not silently copy only
        // one fragment of an authored fence.
        if kind == "group"
            && self.blocks.iter().enumerate().any(|(i, block)| {
                !(start..=end).contains(&i) && block.code_group.as_deref() == Some(id)
            })
        {
            return None;
        }
        Some((start, end))
    }

    /// The links of the blocks this frame `painted`: a link off screen has
    /// no geometry anyone can point at, and its line's shaped positions may
    /// be from an earlier frame.
    fn refresh_live_link_hits(&mut self, theme: &Theme, painted: &[bool]) {
        self.live_link_hits.clear();
        for (block, _) in self
            .blocks
            .iter()
            .zip(painted)
            .filter(|(_, painted)| **painted)
        {
            let line = &block.line;
            for span in line.marks() {
                let target = match &span.mark {
                    Mark::Link(id) => LinkTarget::Page(*id),
                    Mark::ExternalLink(url) => LinkTarget::External(url.clone()),
                    Mark::ResourceLink(href) => LinkTarget::Resource(href.clone()),
                    _ => continue,
                };
                for rect in line.mark_rects(theme, span.range.clone()) {
                    self.live_link_hits.push((rect, target.clone()));
                }
            }
        }
    }

    fn commit_link_selection(&mut self, page: &PageEntry) {
        let Some(focused_idx) = self.focused else {
            return;
        };
        let Some(open_byte) = self.link_open_at.take() else {
            return;
        };
        let Some(b) = self.blocks.get_mut(focused_idx) else {
            return;
        };
        let text = b.line.value().to_string();
        let cursor = b.line.cursor_pos().min(text.len());
        let start = open_byte.min(text.len());
        if cursor <= start {
            return;
        }
        let embedded = start > 0 && text.get(start.saturating_sub(1)..start) == Some("!");
        let head_end = if embedded {
            start.saturating_sub(1)
        } else {
            start
        };
        let (Some(head), Some(tail)) = (text.get(..head_end), text.get(cursor..)) else {
            return;
        };
        // A record a view offers is written as a reference to it, which every reader reads as
        // it reads now: projected where the paragraph is nothing but it (`![[`, "Embed note"),
        // and mentioned in the prose otherwise. A page is written as the link its id names.
        let projection = embedded && head.trim().is_empty() && tail.trim().is_empty();
        let (head, tail) = if projection { ("", "") } else { (head, tail) };
        let mark = match (&page.reference, embedded, projection, page.id) {
            (Some(reference), _, true, _) => Mark::Embed(reference.clone()),
            (Some(reference), _, false, _) => Mark::Reference(reference.clone()),
            (None, true, _, Some(id)) => Mark::Transclusion(id),
            (None, false, _, Some(id)) => Mark::Link(id),
            (None, _, _, None) => return,
        };
        let mark_start = head.len();
        let title_end = mark_start.saturating_add(page.title.len());
        let mut new_text = String::with_capacity(text.len().saturating_add(page.title.len()));
        new_text.push_str(head);
        new_text.push_str(&page.title);
        new_text.push_str(tail);
        b.line.set_text(&new_text);
        b.line.add_mark(MarkSpan::new(mark_start..title_end, mark));
        b.line.set_cursor_pos(title_end);
        self.dirty = true;
        self.edit_pending = true;
    }

    /// Where the caret is in the document, for a host that keeps it in
    /// view while editing: the focused block's caret, never an open
    /// overlay's field (the slash menu, a link popover, find), whose own
    /// rect says nothing about where the person is writing.
    pub fn document_caret_rect(&self) -> Option<Rect> {
        let block = self.blocks.get(self.focused?)?;
        if self
            .image_attachments
            .get(&block.id)
            .is_some_and(|image| !image.editing)
        {
            return None;
        }
        if let Some(rect) = self
            .table_editors
            .get(&block.id)
            .and_then(crate::block_editor_table::DocumentTable::projected_ime_rect)
        {
            return Some(rect);
        }
        Widget::ime_cursor_rect(&block.line)
    }

    /// So the host can avoid stealing focus from the popover.
    pub fn slash_menu_visible(&self) -> bool {
        self.slash_menu.is_visible()
    }

    fn slash_menu_has_field(&self) -> bool {
        self.slash_menu.is_visible() && !self.slash_menu.is_inline()
    }

    #[doc(hidden)]
    pub fn slash_menu(&self) -> &SlashMenu {
        &self.slash_menu
    }

    pub fn try_toggle_check(&mut self, idx: usize) -> Option<bool> {
        if self.read_only {
            return None;
        }
        self.note_edit_anywhere();
        self.begin_edit();
        let b = self.blocks.get_mut(idx)?;
        if let BlockKind::Checklist { indent, done } = &b.kind {
            let new_done = !*done;
            b.kind = BlockKind::Checklist {
                indent: *indent,
                done: new_done,
            };
            self.dirty = true;
            // Counts as a user edit so the page is dirty + gets persisted.
            self.edit_pending = true;
            Some(new_done)
        } else {
            None
        }
    }
}

/// A UTF-8 byte position in a block document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DocumentPosition {
    pub block: usize,
    pub byte: usize,
}

/// A clipboard image and its original target. Capturing the intent never edits
/// the document; hosts must validate bytes before applying a replacement.
#[derive(Debug, Clone)]
pub struct ImagePasteRequest {
    pub image: tilo_process_services::clipboard::ClipboardImage,
    pub target: ImagePasteTarget,
}

#[derive(Debug, Clone)]
pub enum ImagePasteTarget {
    After(String),
    Replace {
        blocks: Vec<BlockContent>,
        start_byte: usize,
        end_byte: usize,
    },
}

/// Direction-preserving document selection. [`Self::ordered`] provides its
/// normalized start/end pair for editing and serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentSelection {
    pub anchor: DocumentPosition,
    pub cursor: DocumentPosition,
}

impl DocumentSelection {
    pub fn ordered(self) -> (DocumentPosition, DocumentPosition) {
        if self.anchor <= self.cursor {
            (self.anchor, self.cursor)
        } else {
            (self.cursor, self.anchor)
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum CursorPlacement {
    Start,
    End,
    Byte(usize),
}

/// Markdown heading prefix at the start of `text`: `(level, prefix_byte_len)`.
///
/// Shared by `from_markdown`, live `#` to `######` promotion, and the typed-prefix
/// check that only fires when the caret sits exactly on that prefix.
fn heading_markdown_prefix(text: &str) -> Option<(u8, usize)> {
    let hashes = text.bytes().take_while(|byte| *byte == b'#').count();
    let level = u8::try_from(hashes)
        .ok()
        .filter(|level| (1..=6).contains(level))?;
    text.get(hashes..)
        .is_some_and(|rest| rest.starts_with(' '))
        .then_some((level, hashes.saturating_add(1)))
}

fn is_heading_prefix(s: &str) -> bool {
    heading_markdown_prefix(s).is_some_and(|(_, len)| len == s.len())
}

#[expect(
    clippy::too_many_lines,
    reason = "the ordered block diff is kept together so move/insert/delete precedence remains explicit"
)]
fn semantic_block_ops(before: &[BlockSnapshot], after: &[BlockSnapshot]) -> Vec<BlockEditOp> {
    let mut ops = Vec::new();
    let old = before
        .iter()
        .map(|b| (b.id.as_str(), b))
        .collect::<HashMap<_, _>>();
    let new = after
        .iter()
        .map(|b| (b.id.as_str(), b))
        .collect::<HashMap<_, _>>();

    for block in before
        .iter()
        .filter(|block| !new.contains_key(block.id.as_str()))
    {
        ops.push(BlockEditOp::Delete {
            block_id: block.id.clone(),
        });
    }
    for (index, block) in after.iter().enumerate() {
        let after_id = index
            .checked_sub(1)
            .and_then(|i| after.get(i))
            .map(|b| b.id.clone());
        let Some(previous) = old.get(block.id.as_str()) else {
            ops.push(BlockEditOp::Insert {
                block_id: block.id.clone(),
                after: after_id,
                kind: block.kind.clone(),
                text: block.text.clone(),
            });
            if block.nesting > 0 {
                ops.push(BlockEditOp::SetNesting {
                    block_id: block.id.clone(),
                    depth: block.nesting,
                });
            }
            if block.code_group.is_some() {
                ops.push(BlockEditOp::SetCodeGroup {
                    block_id: block.id.clone(),
                    group_id: block.code_group.clone(),
                });
            }
            continue;
        };
        if previous.kind != block.kind {
            match (kind_from_str(&previous.kind), kind_from_str(&block.kind)) {
                (
                    BlockKind::Checklist {
                        indent: old_indent, ..
                    },
                    BlockKind::Checklist {
                        indent: new_indent,
                        done,
                    },
                ) if old_indent == new_indent => ops.push(BlockEditOp::SetChecklist {
                    block_id: block.id.clone(),
                    done,
                }),
                _ => ops.push(BlockEditOp::SetKind {
                    block_id: block.id.clone(),
                    kind: block.kind.clone(),
                }),
            }
        }
        if previous.text != block.text {
            let (start, end, text) = semantic_text_splice(&previous.text, &block.text);
            ops.push(BlockEditOp::TextSplice {
                block_id: block.id.clone(),
                start,
                end,
                text,
            });
        }
        if previous.nesting != block.nesting {
            ops.push(BlockEditOp::SetNesting {
                block_id: block.id.clone(),
                depth: block.nesting,
            });
        }
        if previous.code_group != block.code_group {
            ops.push(BlockEditOp::SetCodeGroup {
                block_id: block.id.clone(),
                group_id: block.code_group.clone(),
            });
        }
    }
    // Ordering is expressed with predecessor UUIDs, so it remains meaningful
    // when another peer inserts adjacent blocks concurrently.
    let mut order = BlockOrder::new(
        before
            .iter()
            .filter(|b| new.contains_key(b.id.as_str()))
            .map(|b| b.id.as_str()),
    );
    for (index, block) in after.iter().enumerate() {
        let Some(node) = order.first_node(block.id.as_str()) else {
            continue;
        };
        let expected = index
            .checked_sub(1)
            .and_then(|i| after.get(i))
            .map(|b| b.id.as_str());
        if order.predecessor_id(node) == expected {
            continue;
        }
        ops.push(BlockEditOp::Move {
            block_id: block.id.clone(),
            after: expected.map(str::to_owned),
        });
        order.move_node_after(node, block.id.as_str(), expected);
    }
    ops
}

struct BlockOrder<'a>(
    Vec<(Option<&'a str>, usize, usize)>,
    HashMap<&'a str, usize>,
    Option<Vec<&'a str>>,
);

impl<'a> BlockOrder<'a> {
    fn new(ids: impl Iterator<Item = &'a str>) -> Self {
        let collected: Vec<&'a str> = ids.collect();
        let mut by_id = HashMap::with_capacity(collected.len());
        if collected
            .iter()
            .enumerate()
            .any(|(i, &id)| by_id.insert(id, i + 1).is_some())
        {
            return Self(Vec::new(), HashMap::new(), Some(collected));
        }
        let n = collected.len();
        let mut nodes = Vec::with_capacity(n + 1);
        nodes.push((None, n, usize::from(n > 0)));
        for (i, id) in collected.into_iter().enumerate() {
            nodes.push((Some(id), i, if i + 1 < n { i + 2 } else { 0 }));
        }
        Self(nodes, by_id, None)
    }

    fn first_node(&self, id: &str) -> Option<usize> {
        self.2.as_ref().map_or_else(
            || self.1.get(id).copied(),
            |d| d.iter().position(|&c| c == id),
        )
    }

    fn predecessor_id(&self, node: usize) -> Option<&'a str> {
        match &self.2 {
            Some(dup) => node.checked_sub(1).and_then(|p| dup.get(p).copied()),
            None => self.0.get(self.0.get(node)?.1)?.0,
        }
    }

    fn link(&mut self, a: usize, b: usize) {
        if let Some(n) = self.0.get_mut(a) {
            n.2 = b;
        }
        if let Some(n) = self.0.get_mut(b) {
            n.1 = a;
        }
    }

    fn move_node_after(&mut self, node: usize, id: &'a str, expected: Option<&str>) {
        if let Some(dup) = &mut self.2 {
            if node < dup.len() {
                dup.remove(node);
            }
            let dest = expected
                .and_then(|t| dup.iter().position(|&c| c == t))
                .map_or(0, |p| p + 1);
            dup.insert(dest, id);
            return;
        }
        let Some(&(_, prev, next)) = self.0.get(node) else {
            return;
        };
        self.link(prev, next);
        let dest = expected
            .and_then(|t| self.1.get(t).copied())
            .filter(|&d| d != node)
            .unwrap_or(0);
        if let Some(&(_, _, after)) = self.0.get(dest) {
            self.link(dest, node);
            self.link(node, after);
        }
    }
}

#[allow(
    clippy::suspicious_operation_groupings,
    reason = "the suffix scan intentionally compares two independently moving end cursors"
)]
fn semantic_text_splice(before: &str, after: &str) -> (usize, usize, String) {
    let mut start = 0;
    while start < before.len()
        && start < after.len()
        && before.as_bytes().get(start) == after.as_bytes().get(start)
    {
        start = start.saturating_add(1);
    }
    start = before
        .floor_char_boundary(start)
        .min(after.floor_char_boundary(start));
    let mut old_end = before.len();
    let mut new_end = after.len();
    while old_end > start
        && new_end > start
        && (before.as_bytes().get(old_end.saturating_sub(1))
            == after.as_bytes().get(new_end.saturating_sub(1)))
    {
        old_end = old_end.saturating_sub(1);
        new_end = new_end.saturating_sub(1);
    }
    old_end = before.ceil_char_boundary(old_end);
    new_end = after.ceil_char_boundary(new_end);
    (
        start,
        old_end,
        after.get(start..new_end).unwrap_or_default().to_string(),
    )
}

fn parse_list_indent(line: &str) -> (u8, &str) {
    let mut bytes = 0usize;
    let mut level: u8 = 0;
    let b = line.as_bytes();
    while level < MAX_LIST_INDENT {
        if b.get(bytes..bytes.saturating_add(2)) == Some(&b"  "[..]) {
            bytes = bytes.saturating_add(2);
            level = level.saturating_add(1);
        } else if b.get(bytes) == Some(&b'\t') {
            bytes = bytes.saturating_add(1);
            level = level.saturating_add(1);
        } else {
            break;
        }
    }
    (level, line.get(bytes..).unwrap_or_default())
}

fn strip_ordered_prefix(body: &str) -> Option<&str> {
    let bytes = body.as_bytes();
    let mut i = 0;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i = i.saturating_add(1);
    }
    if i == 0 {
        return None;
    }
    let sep = *bytes.get(i)?;
    let next = *bytes.get(i.saturating_add(1))?;
    if (sep == b'.' || sep == b')') && next == b' ' {
        body.get(i.saturating_add(2)..)
    } else {
        None
    }
}

/// Applies a signed indent delta and clamps to `[0, MAX_LIST_INDENT]`.
/// Widening to `i16` before adding means the sum can never overflow
/// (`u8::MAX + i8::MIN..=i8::MAX` fits comfortably in `i16`), and the
/// post-clamp range always fits back into `u8`.
fn clamp_indent(indent: u8, delta: i8) -> u8 {
    let next = i16::from(indent).saturating_add(i16::from(delta));
    let next = next.clamp(0, i16::from(MAX_LIST_INDENT));
    u8::try_from(next).unwrap_or(0)
}

fn push_indent(out: &mut String, indent: u8) {
    for _ in 0..indent.min(MAX_LIST_INDENT) {
        out.push_str("  ");
    }
}

pub(crate) fn prefix_gutter_for(kind: &BlockKind) -> f64 {
    match kind {
        // Every list kind sets its text in one column, so bullets, numbers
        // and checkboxes mixed in a document line up: wide enough for a
        // two-digit ordinal ("12.") without colliding with the text.
        BlockKind::Bullet { .. } | BlockKind::Numbered { .. } | BlockKind::Checklist { .. } => 28.0,
        BlockKind::CodeBlock { .. } | BlockKind::Callout(_) => 12.0,
        BlockKind::Quote => 16.0,
        _ => 0.0,
    }
}

pub(crate) const CHECKBOX_SIZE_PX: f64 = 16.0;

/// Geometry of the block drag handle, resolved from `theme.tokens` in `build_layout` (the
/// `Metrics::BASE` / `Spacing::BASE` values until then). The handle lives in the editor's handle
/// gutter, left of the text column, so its **width** and the gap to the text are `ui_scale` metrics
/// that make up that gutter; its **height** and the dot cluster follow the accessibility text scale
/// like the line beside it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HandleMetrics {
    /// Handle column width (`spacing.s4`, 16 px at 1×).
    width: f64,
    /// Handle height at 1× text (`metrics.icon_md`, 20 px), text-scaled.
    height: f64,
    /// Gap between the handle and the text's leading edge
    /// (`metrics.icon_label_gap`, 6 px).
    gap: f64,
    min_target: f64,
}

impl Default for HandleMetrics {
    fn default() -> Self {
        Self::from_tokens(
            &tilo_ui_base::tokens::Spacing::BASE,
            &tilo_ui_base::tokens::Metrics::BASE,
        )
    }
}

impl HandleMetrics {
    fn from_tokens(
        spacing: &tilo_ui_base::tokens::Spacing,
        metrics: &tilo_ui_base::tokens::Metrics,
    ) -> Self {
        Self {
            width: f64::from(spacing.s4),
            height: f64::from(metrics.icon_md),
            gap: f64::from(metrics.icon_label_gap),
            min_target: f64::from(metrics.min_pointer_target),
        }
    }
}

fn formula_descriptor(kind: &BlockKind) -> Option<tilo_ui_math::FormulaDescriptor> {
    let BlockKind::CodeBlock { lang } = kind else {
        return None;
    };
    tilo_ui_math::FormulaDescriptor::from_fence_language(lang.as_deref())
}

// A table is one paragraph of its Markdown source; the grid, the preview and an app's actions
// read and edit it through the one set of helpers the document model keeps.
use tilo_doc::table_source::{
    data_rows as markdown_table_data_rows, decode_cell as decode_table_cell,
};

struct TablePreviewLayout {
    rows: Vec<Vec<String>>,
    row_heights: Vec<f64>,
    columns: usize,
    column_width: f64,
    padding_x: f64,
    stacked_labels: Option<Vec<String>>,
    label_heights: Vec<f64>,
    cell_heights: Vec<Vec<f64>>,
}

struct AccessRow {
    inputs: AccessRowInputs<'static>,
    node: std::sync::Arc<tilo_ui_base::a11y::AccessNode>,
}

/// Everything a plain block's accessibility row is built from
/// ([`BlockEditor::access_row_is_plain`]): while these are the same, so is
/// the row. Compared in order, the geometry a scroll moves first and the
/// text last.
#[derive(Debug, PartialEq)]
struct AccessRowInputs<'a> {
    continues_code: bool,
    line: Rect,
    controls: Rect,
    position: usize,
    total: usize,
    selected: bool,
    up_disabled: bool,
    down_disabled: bool,
    indent_disabled: bool,
    indent: u8,
    /// A numbered item's ordinal in its list, 0 for any other block.
    ordinal: u32,
    labels: u64,
    control: Option<u64>,
    /// The editor shows its text to be read, not edited.
    read_only: bool,
    line_state: ui::widget::document_line::TextAccessibilityState,
    kind: std::borrow::Cow<'a, BlockKind>,
    id: std::borrow::Cow<'a, str>,
    text: std::borrow::Cow<'a, str>,
    marks: std::borrow::Cow<'a, [MarkSpan]>,
}

impl AccessRowInputs<'_> {
    fn into_owned(self) -> AccessRowInputs<'static> {
        use std::borrow::Cow;
        AccessRowInputs {
            continues_code: self.continues_code,
            id: Cow::Owned(self.id.into_owned()),
            kind: Cow::Owned(self.kind.into_owned()),
            text: Cow::Owned(self.text.into_owned()),
            marks: Cow::Owned(self.marks.into_owned()),
            line_state: self.line_state,
            indent: self.indent,
            ordinal: self.ordinal,
            line: self.line,
            controls: self.controls,
            position: self.position,
            total: self.total,
            selected: self.selected,
            up_disabled: self.up_disabled,
            down_disabled: self.down_disabled,
            indent_disabled: self.indent_disabled,
            labels: self.labels,
            control: self.control,
            read_only: self.read_only,
        }
    }
}

impl AccessRowInputs<'static> {
    fn update(&mut self, inputs: AccessRowInputs<'_>) {
        use std::borrow::Cow;
        if self.id != inputs.id {
            self.id = Cow::Owned(inputs.id.into_owned());
        }
        if self.kind != inputs.kind {
            self.kind = Cow::Owned(inputs.kind.into_owned());
        }
        if self.text != inputs.text {
            self.text = Cow::Owned(inputs.text.into_owned());
        }
        if self.marks != inputs.marks {
            self.marks = Cow::Owned(inputs.marks.into_owned());
        }
        self.continues_code = inputs.continues_code;
        self.line_state = inputs.line_state;
        self.indent = inputs.indent;
        self.ordinal = inputs.ordinal;
        self.line = inputs.line;
        self.controls = inputs.controls;
        self.position = inputs.position;
        self.total = inputs.total;
        self.selected = inputs.selected;
        self.up_disabled = inputs.up_disabled;
        self.down_disabled = inputs.down_disabled;
        self.indent_disabled = inputs.indent_disabled;
        self.labels = inputs.labels;
        self.control = inputs.control;
        self.read_only = inputs.read_only;
    }
}

/// What every block row of one frame shares: its controls' labels, looked
/// up once a frame, and the control a host adds to each row.
struct AccessRowContext<'a> {
    change_type: String,
    text: String,
    indent: String,
    outdent: String,
    revision: u64,
    control: Option<&'a RowControl<'a>>,
}

pub struct RowControl<'a> {
    pub key: u64,
    pub build: &'a dyn Fn(&str, Rect) -> tilo_ui_base::a11y::AccessNode,
}

struct TableModeControl {
    button: tilo_ui_controls::widget::Button,
    requested: std::rc::Rc<std::cell::Cell<bool>>,
    visual: bool,
    add_row: tilo_ui_controls::widget::Button,
    add_column: tilo_ui_controls::widget::Button,
    structure: std::rc::Rc<std::cell::Cell<Option<bool>>>,
}

impl TableModeControl {
    fn new(id: &str, visual: bool) -> Self {
        let requested = std::rc::Rc::new(std::cell::Cell::new(false));
        let clicked = requested.clone();
        let button = tilo_ui_controls::widget::Button::new(
            &format!("notes.table-mode:{id}"),
            if visual {
                "table-edit-source"
            } else {
                "table-edit-visual"
            },
        )
        .on_open(move || clicked.set(true));
        let structure = std::rc::Rc::new(std::cell::Cell::new(None));
        let row_request = structure.clone();
        let column_request = structure.clone();
        let add_row = tilo_ui_controls::widget::Button::new(
            &format!("notes.table-add-row:{id}"),
            "table-add-row",
        )
        .on_open(move || row_request.set(Some(true)));
        let add_column = tilo_ui_controls::widget::Button::new(
            &format!("notes.table-add-column:{id}"),
            "table-add-column",
        )
        .on_open(move || column_request.set(Some(false)));
        Self {
            button,
            requested,
            visual,
            add_row,
            add_column,
            structure,
        }
    }
}

pub(super) fn table_toolbar_height(width: f32, scale: f32) -> f32 {
    let columns = (width / (100.0 * scale)).floor().clamp(1.0, 3.0);
    (3.0 / columns).ceil() * 30.0 * scale + 6.0 * scale
}

impl TablePreviewLayout {
    fn height(&self) -> f64 {
        self.row_heights.iter().sum()
    }

    #[expect(
        clippy::arithmetic_side_effects,
        clippy::cast_precision_loss,
        reason = "bounded table-grid rendering converts validated row and column indices to coordinates"
    )]
    fn editor_rects(&self, rect: Rect, scale: f64) -> Vec<Rect> {
        let source_rows = self.rows.len() + usize::from(self.stacked_labels.is_some());
        let mut rects = vec![Rect::ZERO; source_rows.saturating_mul(self.columns)];
        let mut y = rect.y0;
        for (row, height) in self.row_heights.iter().enumerate() {
            if self.stacked_labels.is_some() {
                let mut field_y = y + 8.0 * scale;
                for column in 0..self.columns {
                    let x = rect.x0 + self.padding_x - 10.0;
                    let right = rect.x1 - self.padding_x + 10.0;
                    let label_height = self.label_heights.get(column).copied().unwrap_or(0.0);
                    if row == 0
                        && let Some(slot) = rects.get_mut(column)
                    {
                        *slot = Rect::new(x, field_y - 8.0, right, field_y + label_height + 8.0);
                    }
                    let cell_height = self
                        .cell_heights
                        .get(row)
                        .and_then(|cells| cells.get(column))
                        .copied()
                        .unwrap_or(0.0);
                    if let Some(slot) = rects.get_mut((row + 1) * self.columns + column) {
                        *slot = Rect::new(
                            x,
                            field_y + label_height + 4.0 * scale - 8.0,
                            right,
                            field_y + cell_height - 4.0 * scale + 8.0,
                        );
                    }
                    field_y += cell_height;
                }
            } else {
                for column in 0..self.columns {
                    let x = rect.x0 + self.column_width * column as f64;
                    if let Some(slot) = rects.get_mut(row * self.columns + column) {
                        *slot = Rect::new(
                            x + self.padding_x - 10.0,
                            y + 8.0 * scale - 8.0,
                            x + self.column_width - self.padding_x + 10.0,
                            y + height,
                        );
                    }
                }
            }
            y += height;
        }
        rects
    }
}

#[expect(
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "table measurement is one cohesive pass and converts bounded viewport dimensions for the text API"
)]
fn markdown_table_layout(
    source: &str,
    width: f32,
    renderer: &mut TextRenderer,
    theme: &Theme,
) -> TablePreviewLayout {
    use tilo_ui_base::text_render::TextWeight;
    let mut rows = markdown_table_data_rows(source);
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let scale = f64::from(theme.text_scale);
    let stacked =
        f64::from(width) / (columns as f64) < 96.0 * scale && columns > 1 && rows.len() > 1;
    let column_width = f64::from(width.max(1.0)) / if stacked { 1.0 } else { columns as f64 };
    let padding_x = (10.0 * scale).min(column_width * 0.15);
    let text_width = (column_width - 2.0 * padding_x).max(1.0) as f32;
    let mut display_text = |cell: &str, weight| {
        let mut display = String::new();
        for word in decode_table_cell(cell).split_inclusive(char::is_whitespace) {
            if renderer
                .measure_styled(word, 14.0, None, weight, false, false)
                .0
                > text_width
            {
                for (index, grapheme) in tilo_ui_base::text_break::grapheme_indices(word)
                    .map(|(_, grapheme)| grapheme)
                    .enumerate()
                {
                    if index > 0 {
                        display.push('\u{200b}');
                    }
                    display.push_str(grapheme);
                }
            } else {
                display.push_str(word);
            }
        }
        display
    };
    let stacked_labels = if stacked && rows.len() > 1 {
        let header = rows.remove(0);
        Some(
            (0..columns)
                .map(|column| {
                    display_text(header.get(column).copied().unwrap_or(""), TextWeight::Bold)
                })
                .collect::<Vec<_>>(),
        )
    } else {
        None
    };
    let label_heights = stacked_labels.as_ref().map_or_else(Vec::new, |labels| {
        labels
            .iter()
            .map(|label| {
                f64::from(
                    renderer
                        .measure_styled(
                            label,
                            14.0,
                            Some(text_width),
                            TextWeight::Bold,
                            false,
                            false,
                        )
                        .1,
                )
            })
            .collect::<Vec<_>>()
    });
    let mut row_heights = Vec::with_capacity(rows.len());
    let mut cell_heights = Vec::with_capacity(rows.len());
    let rows = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| {
            let weight = if index == 0 && stacked_labels.is_none() {
                TextWeight::Bold
            } else {
                TextWeight::Regular
            };
            let mut height = TABLE_ROW_HEIGHT * scale;
            let mut heights = Vec::with_capacity(columns);
            let cells = (0..columns)
                .map(|column| {
                    let cell = row.get(column).copied().unwrap_or("");
                    // Preserve every grapheme of an overlong URL/identifier by adding
                    // display-only break opportunities. The canonical cell is unchanged.
                    let mut display = String::new();
                    for word in decode_table_cell(cell).split_inclusive(char::is_whitespace) {
                        if renderer
                            .measure_styled(word, 14.0, None, weight, false, false)
                            .0
                            > text_width
                        {
                            for (index, grapheme) in
                                tilo_ui_base::text_break::grapheme_indices(word)
                                    .map(|(_, grapheme)| grapheme)
                                    .enumerate()
                            {
                                if index > 0 {
                                    display.push('\u{200b}');
                                }
                                display.push_str(grapheme);
                            }
                        } else {
                            display.push_str(word);
                        }
                    }
                    let (_, text_height) = renderer.measure_styled(
                        &display,
                        14.0,
                        Some(text_width),
                        weight,
                        false,
                        false,
                    );
                    height = height.max(f64::from(text_height) + 16.0 * scale);
                    heights.push(
                        f64::from(text_height)
                            + label_heights.get(column).copied().unwrap_or(0.0)
                            + 16.0 * scale,
                    );
                    display
                })
                .collect();
            if stacked_labels.is_some() {
                height = heights.iter().sum::<f64>() + 16.0 * scale;
            }
            row_heights.push(height);
            cell_heights.push(heights);
            cells
        })
        .collect();
    TablePreviewLayout {
        rows,
        row_heights,
        columns,
        column_width,
        padding_x,
        stacked_labels,
        label_heights,
        cell_heights,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the finite measured pixel height is intentionally narrowed for the f32 layout API"
)]
pub(super) fn measure_table_preview_height(
    source: &str,
    width: f32,
    renderer: &mut TextRenderer,
    theme: &Theme,
) -> f32 {
    markdown_table_layout(source, width, renderer, theme).height() as f32
}

fn formula_run_end(blocks: &[Block], start: usize) -> usize {
    let Some(descriptor) = blocks
        .get(start)
        .and_then(|block| formula_descriptor(&block.kind))
    else {
        return start;
    };
    let mut end = start;
    while end.saturating_add(1) < blocks.len()
        && blocks
            .get(end.saturating_add(1))
            .and_then(|block| formula_descriptor(&block.kind))
            == Some(descriptor)
        && blocks
            .get(start)
            .zip(blocks.get(end.saturating_add(1)))
            .is_some_and(|(first, next)| first.same_code_group(next))
    {
        end = end.saturating_add(1);
    }
    end
}

/// Per-block "is this the first block of a formula run" flag: the
/// descriptor changes (or there is no previous block) at this index.
/// Shared by `build_layout` and `apply_layout` so the "which index is a
/// formula boundary" logic lives in exactly one panic-free place.
fn compute_is_formula_start(blocks: &[Block]) -> Vec<bool> {
    blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            formula_descriptor(&block.kind).is_some()
                && index
                    .checked_sub(1)
                    .and_then(|prev| blocks.get(prev))
                    .is_none_or(|prev_block| !prev_block.same_code_group(block))
        })
        .collect()
}

fn compute_is_formula_end(blocks: &[Block]) -> Vec<bool> {
    blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            formula_descriptor(&block.kind).is_some()
                && blocks
                    .get(index.saturating_add(1))
                    .is_none_or(|next_block| !next_block.same_code_group(block))
        })
        .collect()
}

#[derive(Clone)]
struct FormulaRunPreview {
    end: usize,
    descriptor: tilo_ui_math::FormulaDescriptor,
    source: String,
}

#[derive(Clone, Copy, Debug)]
struct FormulaChrome {
    end: usize,
    descriptor: tilo_ui_math::FormulaDescriptor,
    syntax_badge: Rect,
    source_button: Rect,
    visual_button: Rect,
    editor_rect: Rect,
}

struct VisualFormulaState {
    source: String,
    syntax: tilo_ui_math::FormulaSyntax,
    editor: tilo_ui_math::edit::Editor,
    layout: Option<tilo_ui_math::Layout>,
}

impl VisualFormulaState {
    fn new(syntax: tilo_ui_math::FormulaSyntax, source: &str) -> Self {
        Self {
            source: source.to_string(),
            syntax,
            editor: tilo_ui_math::edit::Editor::new(syntax.parse(source).expr),
            layout: None,
        }
    }

    fn sync_source(&mut self, syntax: tilo_ui_math::FormulaSyntax, source: &str) {
        if self.syntax != syntax || self.source != source {
            *self = Self::new(syntax, source);
        }
    }
}

fn draw_formula_preview(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    rect: Rect,
    syntax: tilo_ui_math::FormulaSyntax,
    source: &str,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    if source.trim().is_empty() {
        text_renderer.draw_text(
            scene,
            &widget_text("block-formula-empty"),
            12.0,
            theme.tokens.colors.text_dim,
            transform.pre_translate((rect.x0 + 8.0, rect.y0 + 8.0).into()),
            None,
        );
        return;
    }

    let parsed = syntax.parse(source);
    let diagnostic_height = if parsed.diagnostics.is_empty() {
        0.0
    } else {
        18.0
    };
    let available_width = (rect.width() - 16.0).max(1.0);
    let available_height = (rect.height() - diagnostic_height - 8.0).max(1.0);
    let mut size = 25.0f32;
    let mut formula = tilo_ui_math::layout(&parsed.expr.root, text_renderer, size);
    while size > 13.0 && (formula.width > available_width || formula.height > available_height) {
        size -= 1.5;
        formula = tilo_ui_math::layout(&parsed.expr.root, text_renderer, size);
    }
    let origin = Point::new(
        rect.x0 + (rect.width() - formula.width).max(0.0) * 0.5,
        rect.y0 + (available_height - formula.height).max(0.0) * 0.5,
    );
    tilo_ui_math::draw_layout(
        scene,
        transform,
        text_renderer,
        &formula,
        origin,
        theme.tokens.colors.text_primary,
    );
    if let Some(diagnostic) = parsed.diagnostics.first() {
        let mut message = widget_format(
            "block-formula-diagnostic",
            &[("message", diagnostic.message.clone().into())],
        );
        if message.chars().count() > 90 {
            let mut truncated: String = message.chars().take(89).collect();
            truncated.push('…');
            message = truncated;
        }
        text_renderer.draw_text(
            scene,
            &message,
            11.0,
            theme.tokens.colors.text_dim,
            transform.pre_translate((rect.x0 + 6.0, rect.y1 - 15.0).into()),
            None,
        );
    }
}

fn draw_formula_chrome(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    chrome: FormulaChrome,
) {
    use vello::peniko::Fill;

    let colors = &theme.tokens.colors;
    let syntax = match chrome.descriptor.syntax {
        tilo_ui_math::FormulaSyntax::Tex => "TeX",
        tilo_ui_math::FormulaSyntax::Typst => "Typst",
    };
    scene.fill(
        Fill::NonZero,
        transform,
        colors.surfaces.base,
        None,
        &vello::kurbo::RoundedRect::from_rect(chrome.syntax_badge, 5.0),
    );
    text_renderer.draw_text(
        scene,
        syntax,
        11.0,
        colors.text_primary,
        transform
            .pre_translate((chrome.syntax_badge.x0 + 7.0, chrome.syntax_badge.y0 + 5.0).into()),
        None,
    );
    for (rect, label, selected) in [
        (
            chrome.source_button,
            widget_text("block-formula-source"),
            chrome.descriptor.mode == tilo_ui_math::FormulaMode::Source,
        ),
        (
            chrome.visual_button,
            widget_text("block-formula-visual"),
            chrome.descriptor.mode == tilo_ui_math::FormulaMode::Visual,
        ),
    ] {
        let shape = vello::kurbo::RoundedRect::from_rect(rect, 5.0);
        if selected {
            scene.fill(
                Fill::NonZero,
                transform,
                colors.text_primary.with_alpha_factor(0.20),
                None,
                &shape,
            );
        }
        text_renderer.draw_text(
            scene,
            &label,
            11.0,
            if selected {
                colors.text_primary
            } else {
                colors.text_dim
            },
            transform.pre_translate((rect.x0 + 7.0, rect.y0 + 5.0).into()),
            None,
        );
    }
}

fn visual_formula_origin(rect: Rect, layout: &tilo_ui_math::Layout) -> Point {
    Point::new(
        rect.x0 + (rect.width() - layout.width).max(0.0) * 0.5,
        rect.y0 + (rect.height() - layout.height).max(0.0) * 0.5,
    )
}

fn draw_visual_formula_editor(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    rect: Rect,
    state: &mut VisualFormulaState,
    focused: bool,
) {
    let mut size = 25.0f32;
    let mut layout = tilo_ui_math::layout(&state.editor.expr.root, text_renderer, size);
    while size > 13.0 && (layout.width > rect.width() - 16.0 || layout.height > rect.height() - 8.0)
    {
        size -= 1.5;
        layout = tilo_ui_math::layout(&state.editor.expr.root, text_renderer, size);
    }
    let origin = visual_formula_origin(rect, &layout);
    if let Some(selection) = state.editor.selection() {
        let row_gaps: Vec<_> = layout
            .gaps
            .iter()
            .filter(|gap| gap.steps == selection.steps)
            .collect();
        let x0 = row_gaps
            .iter()
            .find(|gap| gap.index == selection.lo())
            .map(|gap| gap.x);
        let x1 = row_gaps
            .iter()
            .find(|gap| gap.index == selection.hi())
            .map(|gap| gap.x);
        if let (Some(x0), Some(x1)) = (x0, x1) {
            let top = row_gaps
                .iter()
                .map(|gap| gap.top)
                .fold(f64::INFINITY, f64::min);
            let bottom = row_gaps
                .iter()
                .map(|gap| gap.bottom)
                .fold(f64::NEG_INFINITY, f64::max);
            let band = Rect::new(
                origin.x + x0,
                origin.y + top,
                origin.x + x1,
                origin.y + bottom,
            );
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                theme.tokens.colors.intent.selection_tint,
                None,
                &band,
            );
        }
    }
    tilo_ui_math::draw_layout(
        scene,
        transform,
        text_renderer,
        &layout,
        origin,
        theme.tokens.colors.text_primary,
    );
    if focused
        && let Some(gap) = layout.gaps.iter().find(|gap| {
            gap.steps == state.editor.caret.steps && gap.index == state.editor.caret.offset
        })
    {
        let caret = Rect::new(
            origin.x + gap.x - 1.0,
            origin.y + gap.top,
            origin.x + gap.x + 1.0,
            origin.y + gap.bottom,
        );
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            theme.tokens.colors.intent.accent_ink,
            None,
            &caret,
        );
    }
    state.layout = Some(layout);
}

fn handle_visual_formula_key(
    editor: &mut tilo_ui_math::edit::Editor,
    key: &winit::keyboard::Key,
    modifiers: Modifiers,
) -> bool {
    use winit::keyboard::{Key, NamedKey};
    let state = modifiers.state();
    let shift = state.shift_key();
    let ctrl = state.control_key() || state.super_key();
    match key {
        Key::Named(NamedKey::ArrowLeft) => {
            if ctrl {
                editor.move_word_left(shift);
            } else {
                editor.move_left(shift);
            }
            false
        }
        Key::Named(NamedKey::ArrowRight) => {
            if ctrl {
                editor.move_word_right(shift);
            } else {
                editor.move_right(shift);
            }
            false
        }
        Key::Named(NamedKey::ArrowUp) => {
            editor.move_up();
            false
        }
        Key::Named(NamedKey::ArrowDown) => {
            editor.move_down();
            false
        }
        Key::Named(NamedKey::Home) => {
            editor.home(shift);
            false
        }
        Key::Named(NamedKey::End) => {
            editor.end(shift);
            false
        }
        Key::Named(NamedKey::Backspace) => {
            editor.backspace();
            true
        }
        Key::Named(NamedKey::Delete) => {
            editor.delete();
            true
        }
        Key::Character(value) if ctrl => match value.as_str() {
            "a" | "A" => {
                editor.select_all();
                false
            }
            "c" | "C" => {
                if let Some(value) = editor.selected_linear() {
                    clipboard_copy(&value);
                }
                false
            }
            "x" | "X" => {
                if let Some(value) = editor.selected_linear()
                    && clipboard_copy_accepted(&value)
                {
                    editor.delete_selection();
                    return true;
                }
                false
            }
            "v" | "V" => {
                if let Some(value) = clipboard_paste() {
                    editor.paste_linear(
                        &value
                            .chars()
                            .filter(|ch| !ch.is_control())
                            .collect::<String>(),
                    );
                    return true;
                }
                false
            }
            _ => false,
        },
        Key::Character(value) => {
            let mut changed = false;
            for mut ch in value.chars() {
                ch = match ch {
                    '×' => '·',
                    '÷' => '/',
                    '−' => '-',
                    other => other,
                };
                if ch.is_alphanumeric() || "+-*/^(),. %!·π√".contains(ch) {
                    editor.type_char(ch);
                    changed = true;
                }
            }
            changed
        }
        _ => false,
    }
}

pub fn numbered_ordinals(blocks: &[Block]) -> Vec<u32> {
    let mut out = vec![0u32; blocks.len()];
    let mut counters = [0u32; MAX_LIST_INDENT as usize + 1];
    for (i, b) in blocks.iter().enumerate() {
        match b.kind {
            BlockKind::Numbered { indent } => {
                let lvl = (indent as usize).min(MAX_LIST_INDENT as usize);
                if let Some(counter) = counters.get_mut(lvl) {
                    *counter = counter.saturating_add(1);
                    if let Some(o) = out.get_mut(i) {
                        *o = *counter;
                    }
                }
                for c in counters.iter_mut().skip(lvl.saturating_add(1)) {
                    *c = 0;
                }
            }
            BlockKind::Bullet { indent } | BlockKind::Checklist { indent, .. } => {
                for counter in counters.iter_mut().skip(usize::from(indent)) {
                    *counter = 0;
                }
            }
            _ => {
                for counter in counters.iter_mut().skip(usize::from(b.indent())) {
                    *counter = 0;
                }
            }
        }
    }
    out
}

// `BlockKind` is encoded as a compact string in the doc's `kind` field:
// paragraph / heading{1..3} / bullet:{indent} / checklist:{indent}:{0|1}
// / code:{lang} / divider.

/// Keyed by the block's stable CRDT id (never its position), so a peer's
/// caret/selection stays on the same block when blocks are inserted, removed
/// or moved above it on either side.
pub fn block_presence_key(block_id: &str) -> PresenceKey {
    PresenceKey::Widget {
        path: vec![
            PathSegment::Field("notes_block".to_string()),
            PathSegment::Field(block_id.to_string()),
        ],
    }
}

/// A document selection uses one transport frame: the start block's stable
/// id and the number of blocks it spans after that block live in the key,
/// the existing selection payload carries the endpoint bytes. Compact enough
/// for the live presence anchor bound (64 bytes with a UUID block id).
pub fn document_selection_presence_key(start_block_id: &str, span: usize) -> PresenceKey {
    PresenceKey::Widget {
        path: vec![
            PathSegment::Field("notes_sel".to_string()),
            PathSegment::Field(start_block_id.to_string()),
            PathSegment::Index(u32::try_from(span).unwrap_or(u32::MAX)),
        ],
    }
}

fn line_range_rects(
    line: &RichTextLine,
    theme: &tilo_ui_base::theme::Theme,
    start: usize,
    end: usize,
) -> Vec<vello::kurbo::Rect> {
    if start >= end {
        vec![line.caret_rect(theme, start)]
    } else {
        line.inner()
            .selection_rects(theme, start, end)
            .into_iter()
            .collect()
    }
}

fn document_selection_parts(key: &PresenceKey) -> Option<(&str, usize)> {
    let PresenceKey::Widget { path } = key else {
        return None;
    };
    match path.as_slice() {
        [
            PathSegment::Field(tag),
            PathSegment::Field(start),
            PathSegment::Index(span),
        ] if tag == "notes_sel" => Some((start.as_str(), *span as usize)),
        _ => None,
    }
}

fn kind_to_str(kind: &BlockKind) -> String {
    match kind {
        BlockKind::Paragraph => "paragraph".to_string(),
        BlockKind::Quote => "quote".to_string(),
        BlockKind::Heading(n) => format!("heading{n}"),
        BlockKind::Bullet { indent } => format!("bullet:{indent}"),
        BlockKind::Numbered { indent } => format!("numbered:{indent}"),
        BlockKind::Checklist { indent, done } => {
            format!("checklist:{indent}:{}", i32::from(*done))
        }
        BlockKind::CodeBlock { lang } => {
            format!("code:{}", lang.clone().unwrap_or_default())
        }
        BlockKind::Table { visual } => format!("table:{}", i32::from(*visual)),
        BlockKind::Divider => "divider".to_string(),
        BlockKind::Callout(kind) => format!("callout:{}", kind.name()),
        BlockKind::Toc => "toc".to_string(),
    }
}

fn accessible_kind_name(kind: &BlockKind) -> String {
    widget_text(match kind {
        BlockKind::Paragraph => "block-kind-paragraph",
        BlockKind::Quote => "block-kind-quote",
        BlockKind::Heading(_) => "block-kind-heading",
        BlockKind::Bullet { .. } => "block-kind-bullet",
        BlockKind::Numbered { .. } => "block-kind-numbered",
        BlockKind::Checklist { .. } => "block-kind-checklist",
        BlockKind::CodeBlock { .. } => "block-kind-code",
        BlockKind::Table { .. } => "block-kind-table",
        BlockKind::Divider => "block-kind-divider",
        BlockKind::Callout(_) => "block-kind-callout",
        BlockKind::Toc => "block-kind-toc",
    })
}

fn accessible_block_name(kind: &BlockKind, ordinal: Option<u32>) -> String {
    match kind {
        BlockKind::Numbered { indent } => format!(
            "{} {}",
            accessible_kind_name(kind),
            list_marker::ordinal_label(ordinal.unwrap_or(1), *indent)
        ),
        BlockKind::Callout(callout) => widget_format(
            "block-kind-named-callout",
            &[("name", callout.label().into())],
        ),
        _ => accessible_kind_name(kind),
    }
}

fn valid_existing_kind(kind: &str) -> bool {
    BlockKind::from_stored(kind).is_some()
}

fn kind_from_str(s: &str) -> BlockKind {
    if s == "paragraph" {
        return BlockKind::Paragraph;
    }
    if s == "quote" {
        return BlockKind::Quote;
    }
    if s == "divider" {
        return BlockKind::Divider;
    }
    if s == "toc" {
        return BlockKind::Toc;
    }
    if let Some(n) = s.strip_prefix("heading") {
        let lvl = n.parse::<u8>().unwrap_or(1).clamp(1, 6);
        return BlockKind::Heading(lvl);
    }
    if let Some(rest) = s.strip_prefix("bullet:") {
        let indent = rest.parse::<u8>().unwrap_or(0).min(MAX_LIST_INDENT);
        return BlockKind::Bullet { indent };
    }
    if let Some(rest) = s.strip_prefix("numbered:") {
        let indent = rest.parse::<u8>().unwrap_or(0).min(MAX_LIST_INDENT);
        return BlockKind::Numbered { indent };
    }
    if let Some(rest) = s.strip_prefix("checklist:") {
        let mut parts = rest.split(':');
        let indent = parts
            .next()
            .and_then(|p| p.parse::<u8>().ok())
            .unwrap_or(0)
            .min(MAX_LIST_INDENT);
        let done = parts.next().is_some_and(|p| p == "1");
        return BlockKind::Checklist { indent, done };
    }
    if let Some(rest) = s.strip_prefix("code:") {
        let lang = if rest.is_empty() {
            None
        } else {
            Some(rest.to_string())
        };
        return BlockKind::CodeBlock { lang };
    }
    if let Some(visual) = s.strip_prefix("table:") {
        return BlockKind::Table {
            visual: visual == "1",
        };
    }
    if let Some(kind) = s.strip_prefix("callout:").and_then(CalloutKind::from_name) {
        return BlockKind::Callout(kind);
    }
    BlockKind::Paragraph
}

/// Text is bound + pulled from the doc afterwards, so we seed with "".
fn block_for_kind(kind: &BlockKind) -> Block {
    match kind {
        BlockKind::Paragraph => Block::paragraph(""),
        BlockKind::Quote => Block::quote(""),
        BlockKind::Heading(n) => Block::heading(*n, ""),
        BlockKind::Bullet { indent } => Block::bullet(*indent, ""),
        BlockKind::Numbered { indent } => Block::numbered(*indent, ""),
        BlockKind::Checklist { indent, done } => Block::checklist(*indent, *done, ""),
        BlockKind::CodeBlock { lang } => Block::code_block(lang.clone(), ""),
        BlockKind::Table { visual } => Block::table("", *visual),
        BlockKind::Divider => Block::divider(),
        BlockKind::Callout(kind) => Block::callout(*kind, ""),
        BlockKind::Toc => Block::toc(),
    }
}

fn continuation_block(kind: &BlockKind, text: &str) -> Block {
    match kind {
        BlockKind::Bullet { indent } => Block::bullet(*indent, text),
        BlockKind::Numbered { indent } => Block::numbered(*indent, text),
        BlockKind::Checklist { indent, .. } => Block::checklist(*indent, false, text),
        BlockKind::CodeBlock { lang } => Block::code_block(lang.clone(), text),
        BlockKind::Table { visual } => Block::table(text, *visual),
        BlockKind::Quote => Block::quote(text),
        _ => Block::paragraph(text),
    }
}

fn list_map(state: &AutoCommit, list: &ObjId, index: usize) -> Option<ObjId> {
    match state.get(list, index) {
        Ok(Some((Value::Object(ObjType::Map), m))) => Some(m),
        _ => None,
    }
}

fn doc_text_obj(state: &AutoCommit, list: &ObjId, index: usize) -> Option<ObjId> {
    let block = list_map(state, list, index)?;
    match state.get(&block, "text") {
        Ok(Some((Value::Object(ObjType::Text), t))) => Some(t),
        _ => None,
    }
}

fn read_block_kind(state: &AutoCommit, list: &ObjId, index: usize) -> String {
    let Some(block) = list_map(state, list, index) else {
        return "paragraph".to_string();
    };
    match state.get(&block, "kind") {
        Ok(Some((Value::Scalar(v), _))) => match v.as_ref() {
            automerge::ScalarValue::Str(s) => s.to_string(),
            _ => "paragraph".to_string(),
        },
        _ => "paragraph".to_string(),
    }
}

/// A block's persisted UUID. Every writer gives a block its id as it creates it; a block map
/// without one is corrupt, not a block known by another name.
#[expect(
    clippy::expect_used,
    reason = "every block is written with its id; a document missing one cannot be read"
)]
fn read_block_id_at(state: &AutoCommit, list: &ObjId, index: usize) -> String {
    let Some(map) = list_map(state, list, index) else {
        return Uuid::new_v4().to_string();
    };
    read_block_id(state, &map).expect("a document's block map carries its id")
}

fn read_block_id(state: &AutoCommit, map: &ObjId) -> Option<String> {
    let Ok(Some((Value::Scalar(value), _))) = state.get(map, "id") else {
        return None;
    };
    let automerge::ScalarValue::Str(id) = value.as_ref() else {
        return None;
    };
    Uuid::parse_str(id).ok().map(|_| id.to_string())
}

fn read_nesting(state: &AutoCommit, map: &ObjId) -> Result<u8, String> {
    let invalid = || String::from("invalid or conflicted block nesting");
    match state
        .get_all(map, "nesting")
        .map_err(|_| invalid())?
        .as_slice()
    {
        [] => Ok(0),
        [(Value::Scalar(value), _)] => value
            .as_u64()
            .filter(|depth| *depth <= u64::from(MAX_LIST_INDENT))
            .and_then(|depth| u8::try_from(depth).ok())
            .ok_or_else(invalid),
        _ => Err(invalid()),
    }
}

fn read_code_group(state: &AutoCommit, map: &ObjId) -> Result<Option<String>, String> {
    let invalid = || String::from("invalid or conflicted code group");
    let values = state.get_all(map, "code_group").map_err(|_| invalid())?;
    match values.as_slice() {
        [] => Ok(None),
        [(Value::Scalar(value), _)] => {
            let raw = value.as_str().ok_or_else(invalid)?;
            let id = Uuid::parse_str(raw).map_err(|_| invalid())?;
            if id.is_nil() {
                return Err(invalid());
            }
            Ok(Some(raw.to_string()))
        }
        _ => Err(invalid()),
    }
}

fn marks_before(marks: &[MarkSpan], boundary: usize) -> Vec<MarkSpan> {
    marks
        .iter()
        .filter(|span| span.range.start < boundary)
        .map(|span| {
            MarkSpan::new(
                span.range.start..span.range.end.min(boundary),
                span.mark.clone(),
            )
        })
        .collect()
}

/// Marks entirely (or partly) after `boundary`, re-based to start at 0 —
/// the surviving fragment of a replaced selection's trailing edge, ready
/// to be shifted onto wherever the replacement ends up landing.
fn marks_after(marks: &[MarkSpan], boundary: usize) -> Vec<MarkSpan> {
    marks
        .iter()
        .filter(|span| span.range.end > boundary)
        .map(|span| {
            MarkSpan::new(
                span.range.start.max(boundary).saturating_sub(boundary)
                    ..span.range.end.saturating_sub(boundary),
                span.mark.clone(),
            )
        })
        .collect()
}

fn normalize_replacement(replacement: &str) -> String {
    replacement
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect()
}

impl Default for BlockEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl BlockEditor {
    pub fn document_selection(&self) -> Option<DocumentSelection> {
        self.document_selection
    }

    /// Set and paint a document range using UTF-8 byte offsets. Positions are
    /// clamped to existing block/character boundaries.
    pub fn select_document_range(&mut self, anchor: DocumentPosition, cursor: DocumentPosition) {
        self.retained_block_selection = None;
        if self.blocks.is_empty() {
            return;
        }
        let anchor_block = anchor.block.min(self.blocks.len().saturating_sub(1));
        let cursor_block = cursor.block.min(self.blocks.len().saturating_sub(1));
        let Some(anchor_byte) = self
            .blocks
            .get(anchor_block)
            .map(|b| b.line.value().floor_char_boundary(anchor.byte))
        else {
            return;
        };
        let Some(cursor_byte) = self
            .blocks
            .get(cursor_block)
            .map(|b| b.line.value().floor_char_boundary(cursor.byte))
        else {
            return;
        };
        self.focus_block(cursor_block, CursorPlacement::Byte(cursor_byte));
        self.paint_cross_block_selection(anchor_block, anchor_byte, cursor_block, cursor_byte);
        // A caller's range inside one block is still a document selection:
        // it names what `replace_document_selection` and `selected_text`
        // then act on (a picture's source, replaced whole).
        if anchor_block == cursor_block && anchor_byte != cursor_byte {
            self.document_selection = Some(DocumentSelection {
                anchor: DocumentPosition {
                    block: anchor_block,
                    byte: anchor_byte,
                },
                cursor: DocumentPosition {
                    block: cursor_block,
                    byte: cursor_byte,
                },
            });
        }
    }

    /// Retain the exact batch after a structural command, including empty rows.
    /// Missing or interleaved IDs refuse restoration instead of selecting peers.
    pub fn retain_block_selection(&mut self, ids: Vec<String>, reverse: bool) {
        self.retained_block_selection = Some(RetainedBlockSelection::Active(ids.clone()));
        let Some(range) = self.selected_block_range() else {
            self.reconcile_block_selection();
            return;
        };
        let start = DocumentPosition {
            block: range.start,
            byte: 0,
        };
        let last = range.end.saturating_sub(1);
        let end = DocumentPosition {
            block: last,
            byte: self.blocks[last].text().len(),
        };
        let (anchor, cursor) = if reverse { (end, start) } else { (start, end) };
        self.select_document_range(anchor, cursor);
        self.retained_block_selection = Some(RetainedBlockSelection::Active(ids));
    }

    /// Peer structural edits must not turn the old batch into a text selection
    /// that silently includes new content. Keep a refused marker until the next
    /// explicit caret/selection gesture, so a pending command cannot fall back
    /// to moving just the caret's block.
    fn reconcile_block_selection(&mut self) {
        if self.retained_block_selection.is_some() && self.selected_block_range().is_none() {
            self.clear_document_selection();
            // Presentation may already have discarded the old drag bounds.
            // Collapse every retained line's paint, including nonfocused rows.
            for block in &mut self.blocks {
                if block.line.selection_range().is_some() {
                    let cursor = block.line.cursor_pos();
                    block.line.inner_mut().set_selection(cursor, cursor);
                }
            }
            self.retained_block_selection = Some(RetainedBlockSelection::Refused);
        }
    }

    pub fn clear_document_selection(&mut self) {
        self.clear_cross_block_selection();
        self.cross_block_drag_start = None;
        self.kbd_sel_anchor = None;
        if let Some(block) = self.focused.and_then(|index| self.blocks.get_mut(index)) {
            let cursor = block.line.cursor_pos();
            block.line.inner_mut().set_selection(cursor, cursor);
        }
        self.dirty = true;
    }

    pub fn selected_text(&self) -> Option<String> {
        let selection = self.document_selection?;
        let (start, end) = selection.ordered();
        if end.block >= self.blocks.len() {
            return None;
        }
        let mut out = String::new();
        for block_idx in start.block..=end.block {
            if block_idx > start.block {
                out.push('\n');
            }
            let Some(block) = self.blocks.get(block_idx) else {
                continue;
            };
            let text = block.line.value();
            let from = if block_idx == start.block {
                text.floor_char_boundary(start.byte)
            } else {
                0
            };
            let to = if block_idx == end.block {
                text.floor_char_boundary(end.byte)
            } else {
                text.len()
            };
            if from <= to
                && let Some(slice) = text.get(from..to)
            {
                out.push_str(slice);
            }
        }
        Some(out)
    }

    /// Replace a cross-block selection with normalized plain text. All local
    /// mutations happen in this call, so the host commits one Automerge undo
    /// boundary for the originating key/IME event.
    pub fn replace_document_selection(&mut self, replacement: &str) -> bool {
        self.note_edit_anywhere();
        self.begin_edit();
        let Some(selection) = self.document_selection else {
            return false;
        };
        let (start, end) = selection.ordered();
        if (start == end && replacement.is_empty()) || end.block >= self.blocks.len() {
            return false;
        }
        // Every index below is `start.block`, `end.block`, or derived from
        // them plus `inserted.len()`; the bounds check above proves
        // `start.block <= end.block < self.blocks.len()`, and `drain`/
        // `insert` only ever touch the tail from `start.block` onward, so
        // `start.block` and the later `last_idx` stay valid throughout.
        // Still routed through `.get()`/`.get_mut()` rather than `[]` —
        // this widget must not panic on a text edit even if that invariant
        // is ever violated by a future change.
        let (Some(start_text), Some(end_text)) = (
            self.blocks
                .get(start.block)
                .map(|b| b.line.value().to_string()),
            self.blocks
                .get(end.block)
                .map(|b| b.line.value().to_string()),
        ) else {
            return false;
        };
        let start_byte = start_text.floor_char_boundary(start.byte);
        let end_byte = end_text.floor_char_boundary(end.byte);
        let prefix_marks = self
            .blocks
            .get(start.block)
            .map(|b| marks_before(b.line.marks(), start_byte))
            .unwrap_or_default();
        let suffix_marks = self
            .blocks
            .get(end.block)
            .map(|b| marks_after(b.line.marks(), end_byte))
            .unwrap_or_default();
        let prefix = start_text.get(..start_byte).unwrap_or_default();
        let suffix = end_text.get(end_byte..).unwrap_or_default();
        let cleaned = normalize_replacement(replacement);
        let inserted: Vec<&str> = cleaned.split('\n').collect();

        let Some(first_kind) = self.blocks.get(start.block).map(|b| b.kind.clone()) else {
            return false;
        };
        let first_soft_break = self.blocks.get(start.block).is_some_and(|b| b.soft_break);
        // `str::split` on any string (including empty) always yields at
        // least one item, so `inserted` is never empty.
        let first_body = format!("{prefix}{}", inserted.first().copied().unwrap_or(""));
        if let Some(b) = self.blocks.get_mut(start.block) {
            b.line.set_text(&first_body);
            b.line.set_marks(prefix_marks.clone());
            b.soft_break = first_soft_break;
        }

        if start.block < end.block {
            self.blocks.drain(start.block.saturating_add(1)..=end.block);
        }
        let (caret_block, caret_byte) = if inserted.len() == 1 {
            let caret = first_body.len();
            let mut marks = prefix_marks;
            for span in suffix_marks {
                ui::widget::marks::add_mark_to_range(
                    &mut marks,
                    span.range.start.saturating_add(caret)..span.range.end.saturating_add(caret),
                    span.mark,
                );
            }
            if let Some(b) = self.blocks.get_mut(start.block) {
                b.line.set_text(&format!("{first_body}{suffix}"));
                b.line.set_marks(marks);
            }
            (start.block, caret)
        } else {
            self.insert_replacement_tail(start.block, &first_kind, &inserted, suffix, suffix_marks)
        };

        self.retained_block_selection = None;
        self.document_selection = None;
        self.cross_block_drag_start = None;
        self.cross_block_drag_touched = None;
        self.kbd_sel_anchor = None;
        self.structure_dirty = true;
        self.edit_pending = true;
        self.commit_pending = true;
        self.dirty = true;
        self.focus_block(caret_block, CursorPlacement::Byte(caret_byte));
        true
    }

    /// Inserts one new block per remaining line in `inserted` (index 0 was
    /// already folded into the start block by the caller), appending
    /// `suffix` to the last one. Returns `(caret_block, caret_byte)` for
    /// where the cursor should land right after the pasted text.
    #[expect(
        clippy::indexing_slicing,
        reason = "the caller supplies a validated start block and this helper preserves its style"
    )]
    fn insert_replacement_tail(
        &mut self,
        start_block: usize,
        first_kind: &BlockKind,
        inserted: &[&str],
        suffix: &str,
        suffix_marks: Vec<MarkSpan>,
    ) -> (usize, usize) {
        for (offset, line) in inserted.iter().enumerate().skip(1) {
            let body = if offset.saturating_add(1) == inserted.len() {
                format!("{line}{suffix}")
            } else {
                line.to_string()
            };
            let mut block = continuation_block(first_kind, &body);
            self.blocks[start_block]
                .code_group
                .clone_into(&mut block.code_group);
            block.set_indent(self.blocks[start_block].indent());
            block.line.set_local_author(self.local_author.clone());
            self.blocks
                .insert(start_block.saturating_add(offset), block);
        }
        let last_idx = start_block.saturating_add(inserted.len().saturating_sub(1));
        let last_insert_len = inserted.last().map_or(0, |line| line.len());
        let shifted_suffix_marks = suffix_marks
            .into_iter()
            .map(|span| {
                MarkSpan::new(
                    span.range.start.saturating_add(last_insert_len)
                        ..span.range.end.saturating_add(last_insert_len),
                    span.mark,
                )
            })
            .collect();
        if let Some(b) = self.blocks.get_mut(last_idx) {
            b.line.set_marks(shifted_suffix_marks);
        }
        (last_idx, last_insert_len)
    }

    fn handle_document_selection_event(
        &mut self,
        event: &WindowEvent,
        modifiers: Modifiers,
    ) -> bool {
        use winit::event::{ElementState, KeyEvent};
        use winit::keyboard::{Key, NamedKey};

        if self.document_selection.is_none() {
            return false;
        }
        match event {
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Pressed,
                        text,
                        ..
                    },
                ..
            } => {
                let ctrl = modifiers.state().control_key() || modifiers.state().super_key();
                if ctrl {
                    return self
                        .handle_document_selection_ctrl_key(logical_key)
                        .unwrap_or(false);
                }
                if !modifiers.state().shift_key() {
                    let Some(selection) = self.document_selection else {
                        return false;
                    };
                    let (start, end) = selection.ordered();
                    let collapse = match logical_key {
                        Key::Named(
                            NamedKey::ArrowLeft
                            | NamedKey::ArrowUp
                            | NamedKey::Home
                            | NamedKey::PageUp,
                        ) => Some(start),
                        Key::Named(
                            NamedKey::ArrowRight
                            | NamedKey::ArrowDown
                            | NamedKey::End
                            | NamedKey::PageDown
                            | NamedKey::Escape,
                        ) => Some(end),
                        _ => None,
                    };
                    if let Some(position) = collapse {
                        self.clear_cross_block_selection();
                        self.focus_block(position.block, CursorPlacement::Byte(position.byte));
                        if *logical_key == Key::Named(NamedKey::Escape) {
                            self.tab_navigation = true;
                        }
                        return true;
                    }
                }
                match logical_key {
                    Key::Named(NamedKey::Backspace | NamedKey::Delete) => {
                        self.replace_document_selection("")
                    }
                    Key::Named(NamedKey::Enter) => self.replace_document_selection("\n"),
                    Key::Named(NamedKey::Space) => self.replace_document_selection(" "),
                    Key::Character(c) => {
                        let inserted = text.as_ref().map_or(c.as_str(), |t| t.as_str());
                        if inserted.chars().all(char::is_control) {
                            false
                        } else {
                            self.replace_document_selection(inserted)
                        }
                    }
                    _ => false,
                }
            }
            WindowEvent::Ime(winit::event::Ime::Commit(text)) => {
                if text.chars().all(char::is_control) {
                    false
                } else {
                    self.replace_document_selection(text)
                }
            }
            _ => false,
        }
    }

    /// Ctrl/Cmd shortcuts available while a document selection is active:
    /// select-all, copy, cut, paste. `None` when `logical_key` isn't one
    /// of these, so the caller can fall through to its own handling.
    fn handle_document_selection_ctrl_key(
        &mut self,
        logical_key: &winit::keyboard::Key,
    ) -> Option<bool> {
        use winit::keyboard::Key;
        match logical_key {
            Key::Character(c) if c.eq_ignore_ascii_case("a") => {
                let end_block = self.blocks.len().saturating_sub(1);
                let end_byte = self
                    .blocks
                    .get(end_block)
                    .map_or(0, |b| b.line.value().len());
                self.select_document_range(
                    DocumentPosition { block: 0, byte: 0 },
                    DocumentPosition {
                        block: end_block,
                        byte: end_byte,
                    },
                );
                Some(true)
            }
            Key::Character(c) if c.eq_ignore_ascii_case("c") => {
                Some(self.clipboard_command("copy"))
            }
            Key::Character(c) if c.eq_ignore_ascii_case("x") => Some(self.clipboard_command("cut")),
            Key::Character(c) if c.eq_ignore_ascii_case("v") => {
                Some(self.clipboard_command("paste"))
            }
            Key::Character(c)
                if self
                    .document_selection
                    .is_some_and(|selection| selection.anchor.block != selection.cursor.block) =>
            {
                let mark = match c.to_lowercase().as_str() {
                    "b" => Mark::Bold,
                    "i" => Mark::Italic,
                    "u" => Mark::Underline,
                    "e" => Mark::Code,
                    _ => return None,
                };
                Some(self.toggle_mark(mark))
            }
            _ => None,
        }
    }

    /// Clamps to the first/last block when `y` is above/below the
    /// editor, so a drag extends cleanly past either edge.
    fn block_at_y(&self, y: f64) -> Option<usize> {
        if self.blocks.is_empty() {
            return None;
        }
        for i in 0..self.blocks.len() {
            let Some(r) = self.block_paint_rect(i) else {
                continue;
            };
            if y <= r.y1 {
                return Some(i);
            }
        }
        if self
            .blocks
            .first()
            .is_some_and(|b| y < b.line.get_rect().y0)
        {
            Some(0)
        } else {
            Some(self.blocks.len().saturating_sub(1))
        }
    }

    /// Blocks previously dragged through but no longer in range get
    /// cleared, so drag-down-then-back-up leaves the right state.
    fn paint_cross_block_selection(
        &mut self,
        start_block: usize,
        start_byte: usize,
        end_block: usize,
        end_byte: usize,
    ) {
        self.retained_block_selection = None;
        // A range inside one block is that block's own selection: its
        // TextInput moves and extends it with every key (End, Shift+End,
        // Ctrl+Right). A document selection over it would go stale on the
        // first such key and take the copy, the typing and the arrows.
        self.document_selection = (start_block != end_block).then_some(DocumentSelection {
            anchor: DocumentPosition {
                block: start_block,
                byte: start_byte,
            },
            cursor: DocumentPosition {
                block: end_block,
                byte: end_byte,
            },
        });
        let (lo_block, hi_block) = if start_block <= end_block {
            (start_block, end_block)
        } else {
            (end_block, start_block)
        };
        if let Some((prev_lo, prev_hi)) = self.cross_block_drag_touched {
            for i in prev_lo..=prev_hi {
                if (i < lo_block || i > hi_block)
                    && let Some(b) = self.blocks.get_mut(i)
                {
                    let pos = b.line.inner_mut().cursor_pos();
                    b.line.inner_mut().set_selection(pos, pos);
                }
            }
        }
        self.cross_block_drag_touched = Some((lo_block, hi_block));
        if start_block == end_block {
            if let Some(b) = self.blocks.get_mut(start_block) {
                b.line.inner_mut().set_selection(start_byte, end_byte);
            }
            return;
        }
        let forward = start_block < end_block;
        for i in lo_block..=hi_block {
            let Some(len) = self.blocks.get(i).map(|b| b.line.value().len()) else {
                continue;
            };
            let (a, c) = if i == start_block {
                if forward {
                    (start_byte, len)
                } else {
                    (0, start_byte)
                }
            } else if i == end_block {
                if forward {
                    (0, end_byte)
                } else {
                    (end_byte, len)
                }
            } else if forward {
                (0, len)
            } else {
                (len, 0)
            };
            if let Some(b) = self.blocks.get_mut(i) {
                b.line.inner_mut().set_selection(a, c);
            }
        }
    }

    /// `dir` is `-1` up, `+1` down. The active end lands where a plain
    /// arrow would jump to, so the growing selection covers exactly the
    /// "jumped" text. Reuses the mouse drag's band-painting so a
    /// retreating extend clears the blocks it left.
    fn extend_block_selection(&mut self, from_block: usize, caret: usize, dir: i32) {
        let anchor = *self.kbd_sel_anchor.get_or_insert((from_block, caret));
        let target_block = if dir < 0 {
            if from_block == 0 {
                return;
            }
            from_block.saturating_sub(1)
        } else {
            let next = from_block.saturating_add(1);
            if next >= self.blocks.len() {
                return;
            }
            next
        };
        let active_byte = if dir < 0 {
            self.blocks
                .get(target_block)
                .map_or(0, |b| b.line.value().len())
        } else {
            0
        };
        self.focus_block(target_block, CursorPlacement::Byte(active_byte));
        self.paint_cross_block_selection(anchor.0, anchor.1, target_block, active_byte);
        self.dirty = true;
    }

    /// Called on the next fresh click so the new selection doesn't OR
    /// with the old one.
    fn clear_cross_block_selection(&mut self) {
        self.retained_block_selection = None;
        self.document_selection = None;
        if let Some((lo, hi)) = self.cross_block_drag_touched.take() {
            for i in lo..=hi {
                if let Some(b) = self.blocks.get_mut(i) {
                    let pos = b.line.inner_mut().cursor_pos();
                    b.line.inner_mut().set_selection(pos, pos);
                }
            }
        }
    }

    /// A caret-moving key the focused block's TextInput takes while a document selection stands
    /// (Shift+Left, Shift+End, Ctrl+Right): the selection's anchor, and whether the key extends it.
    /// The TextInput moves its own caret; [`Self::follow_caret_from_document_selection`] then makes
    /// the document selection follow, so it never goes stale and takes the copy or the typing that
    /// follows.
    fn document_selection_follows(
        &self,
        event: &WindowEvent,
        modifiers: Modifiers,
    ) -> Option<(DocumentPosition, bool)> {
        let selection = self.document_selection?;
        let WindowEvent::KeyboardInput { event, .. } = event else {
            return None;
        };
        (event.state == ElementState::Pressed
            && matches!(
                event.logical_key,
                Key::Named(
                    NamedKey::ArrowLeft
                        | NamedKey::ArrowRight
                        | NamedKey::ArrowUp
                        | NamedKey::ArrowDown
                        | NamedKey::Home
                        | NamedKey::End
                        | NamedKey::PageUp
                        | NamedKey::PageDown
                )
            ))
        .then_some((selection.anchor, modifiers.state().shift_key()))
    }

    fn follow_caret_from_document_selection(&mut self, anchor: DocumentPosition, extend: bool) {
        let Some(focused) = self.focused else {
            return;
        };
        let Some(caret) = self
            .blocks
            .get(focused)
            .map(|block| block.line.cursor_pos())
        else {
            return;
        };
        if extend {
            self.paint_cross_block_selection(anchor.block, anchor.byte, focused, caret);
        } else {
            self.clear_cross_block_selection();
        }
        self.dirty = true;
    }
}

#[allow(
    clippy::arithmetic_side_effects,
    reason = "kurbo::Affine * Point maps a point through a 2D transform via \
              f64 matrix math; it never panics or overflows"
)]
fn transformed(transform: Affine, p: Point) -> Point {
    transform * p
}

/// Per-frame drawing context shared by every block in
/// [`BlockEditor::draw`] — bundled into one struct so the per-block
/// helpers below stay well under clippy's argument-count limit.
struct BlockDrawCtx<'a> {
    scene: &'a mut Scene,
    text_renderer: &'a mut TextRenderer,
    transform: Affine,
    theme: &'a Theme,
    presence: &'a PresenceCtx,
    env: &'a tilo_ui_base::draw::DrawEnv<'a>,
    line_rects: &'a [Rect],
    ordinals: &'a [u32],
    table_previews: &'a [Option<Rect>],
    image_previews: &'a [Option<Rect>],
    image_attachments: &'a HashMap<String, ImageAttachment>,
    image_store: Option<&'a tilo_ui_base::ImageStore>,
    /// While `Some`, a table draws each cell's text (each row's card, when
    /// its cells stack) into a scene of its own here, with where it paints,
    /// instead of into `scene`: the editor damages a cell, not the table.
    table_cells: Option<Vec<(Rect, Scene)>>,
    table_source: Option<Scene>,
    /// While set, the first block of a code run paints the run's ground into
    /// [`Self::code_ground`] with its bounds, instead of into `scene`: a key
    /// in that line damages the line, not the run.
    collect_code_ground: bool,
    code_ground: Option<(Rect, Scene)>,
    x_height_em: f64,
    /// The document's headings, each with its level and the page it falls on when the view asked
    /// for pages: what a table of contents draws.
    headings: &'a [(u8, String, Option<u32>)],
    /// Where each comment's marker was painted in the margin, with the comment it stands for.
    comment_markers: &'a mut Vec<(Rect, String)>,
}

impl BlockDrawCtx<'_> {
    fn table_cell(&mut self, painted: Rect, draw: impl FnOnce(&mut Self)) {
        if self.table_cells.is_none() {
            draw(self);
            return;
        }
        let outer = std::mem::take(self.scene);
        draw(self);
        let drawn = std::mem::replace(self.scene, outer);
        if let Some(cells) = self.table_cells.as_mut() {
            cells.push((painted, drawn));
        }
    }
}

/// A tracked table block's paint, split where a change can be damaged on
/// its own: [`BlockEditor::draw`] makes each a part.
struct TableParts {
    source: Option<Scene>,
    ground: Scene,
    /// Each cell's text (each row's card, when the cells stack), with where
    /// it paints.
    cells: Vec<(Rect, Scene)>,
    focus: Scene,
    controls: Scene,
    controls_paint: Option<Rect>,
}

/// Formula-run state threaded through [`draw_block`]'s `CodeBlock` arm —
/// kept out of [`BlockDrawCtx`] since only that one arm needs it, and
/// `visual_formulas` needs a mutable borrow the rest of `BlockDrawCtx`
/// doesn't.
struct FormulaDrawCtx<'a> {
    runs: &'a [Option<FormulaRunPreview>],
    code_runs: &'a [Option<usize>],
    chrome: &'a [Option<FormulaChrome>],
    preview_rects: &'a [Option<Rect>],
    visual_formulas: &'a mut HashMap<usize, VisualFormulaState>,
    focus: Option<usize>,
}

#[expect(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "table painting mirrors the cohesive measurement pass and narrows finite pixel widths for text"
)]
fn draw_markdown_table(ctx: &mut BlockDrawCtx<'_>, rect: Rect, source: &str) {
    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return;
    }
    let layout = markdown_table_layout(source, rect.width() as f32, ctx.text_renderer, ctx.theme);
    if layout.rows.is_empty() {
        return;
    }
    let scale = f64::from(ctx.theme.text_scale);
    if let Some(labels) = &layout.stacked_labels {
        let mut row_y = rect.y0;
        for (row_index, row) in layout.rows.iter().enumerate() {
            let height = layout.row_heights.get(row_index).copied().unwrap_or(0.0);
            let card = Rect::new(rect.x0, row_y, rect.x1, row_y + height - 8.0 * scale);
            ctx.table_cell(card.inflate(scale, scale), |ctx| {
                let shape = vello::kurbo::RoundedRect::from_rect(card, 6.0 * scale);
                ctx.scene.fill(
                    vello::peniko::Fill::NonZero,
                    ctx.transform,
                    ctx.theme.tokens.colors.surfaces.raised,
                    None,
                    &shape,
                );
                ctx.scene.stroke(
                    &vello::kurbo::Stroke::new(scale),
                    ctx.transform,
                    tilo_ui_base::surface::edge_on(ctx.theme.tokens.colors.surfaces.raised),
                    None,
                    &shape,
                );
                let mut y = row_y + 8.0 * scale;
                for (column, value) in row.iter().enumerate() {
                    let x = rect.x0 + layout.padding_x;
                    let width =
                        Some((layout.column_width - 2.0 * layout.padding_x).max(1.0) as f32);
                    if let Some(label) = labels.get(column) {
                        ctx.text_renderer.draw_style(
                            ctx.scene,
                            label,
                            ctx.theme.tokens.colors.text_primary,
                            ctx.transform.pre_translate((x, y).into()),
                            width,
                            &TextStyle::new(14.0)
                                .with_weight(tilo_ui_base::text_render::TextWeight::Bold),
                        );
                    }
                    let label_height = layout.label_heights.get(column).copied().unwrap_or(0.0);
                    ctx.text_renderer.draw_style(
                        ctx.scene,
                        value,
                        ctx.theme.tokens.colors.text_primary,
                        ctx.transform
                            .pre_translate((x, y + label_height + 4.0 * scale).into()),
                        width,
                        &TextStyle::new(14.0),
                    );
                    y += layout
                        .cell_heights
                        .get(row_index)
                        .and_then(|heights| heights.get(column))
                        .copied()
                        .unwrap_or(0.0);
                }
            });
            row_y += height;
        }
        return;
    }
    let column_width = layout.column_width;
    let bottom = rect.y0 + layout.height();
    let table_rect = Rect::new(rect.x0, rect.y0, rect.x1, bottom);
    ctx.scene.fill(
        vello::peniko::Fill::NonZero,
        ctx.transform,
        ctx.theme.tokens.colors.surfaces.raised,
        None,
        &vello::kurbo::RoundedRect::from_rect(table_rect, 6.0 * scale),
    );
    let header = Rect::new(
        table_rect.x0,
        table_rect.y0,
        table_rect.x1,
        table_rect.y0 + layout.row_heights.first().copied().unwrap_or(0.0),
    );
    ctx.scene.fill(
        vello::peniko::Fill::NonZero,
        ctx.transform,
        ctx.theme.tokens.colors.lift(0.25),
        None,
        &header,
    );
    let stroke = vello::kurbo::Stroke::new(1.0 * scale);
    for column in 1..layout.columns {
        let x = table_rect.x0 + column_width * column as f64;
        ctx.scene.stroke(
            &stroke,
            ctx.transform,
            tilo_ui_base::surface::edge_on(ctx.theme.tokens.colors.surfaces.base),
            None,
            &vello::kurbo::Line::new((x, table_rect.y0), (x, table_rect.y1)),
        );
    }
    let mut y = table_rect.y0;
    for height in layout
        .row_heights
        .iter()
        .take(layout.rows.len().saturating_sub(1))
    {
        y += height;
        ctx.scene.stroke(
            &stroke,
            ctx.transform,
            tilo_ui_base::surface::edge_on(ctx.theme.tokens.colors.surfaces.base),
            None,
            &vello::kurbo::Line::new((table_rect.x0, y), (table_rect.x1, y)),
        );
    }
    let mut row_y = table_rect.y0;
    for (row_index, (row, height)) in layout.rows.iter().zip(&layout.row_heights).enumerate() {
        for (column_index, value) in row.iter().enumerate() {
            let left = table_rect.x0 + column_width * column_index as f64;
            let x = left + layout.padding_x;
            let y = row_y + 8.0 * scale;
            let cell = Rect::new(left, row_y, left + column_width, row_y + height);
            ctx.table_cell(cell, |ctx| {
                ctx.text_renderer.draw_style(
                    ctx.scene,
                    value,
                    ctx.theme.tokens.colors.text_primary,
                    ctx.transform.pre_translate((x, y).into()),
                    Some((column_width - 2.0 * layout.padding_x).max(1.0) as f32),
                    &TextStyle::new(14.0).with_weight(if row_index == 0 {
                        tilo_ui_base::text_render::TextWeight::Bold
                    } else {
                        tilo_ui_base::text_render::TextWeight::Regular
                    }),
                );
            });
        }
        row_y += height;
    }
}

/// The share of the host's visible height an image preview may take at
/// most, aspect kept: a large picture never fills the editor.
pub const IMAGE_VIEWPORT_FRACTION: f64 = 0.6;

/// The largest rect of the picture's aspect inside `rect`, on its leading
/// edge where the text starts, centred top to bottom.
fn fitted_image_rect(rect: Rect, (width, height): (u32, u32)) -> Rect {
    let ratio =
        (rect.width() / f64::from(width).max(1.0)).min(rect.height() / f64::from(height).max(1.0));
    let size = (f64::from(width) * ratio, f64::from(height) * ratio);
    let centred = Rect::from_center_size(rect.center(), size);
    Rect::new(rect.x0, centred.y0, rect.x0 + size.0, centred.y1)
}

/// Paint a picture into `plate` as it is set: the share of each edge it crops off, and mirrored
/// across the plate's centre. A picture with nothing cropped or flipped paints as it always did.
fn paint_picture(
    scene: &mut Scene,
    transform: Affine,
    plate: Rect,
    image: &vello::peniko::ImageData,
    set: PictureSet,
    radius: f64,
) {
    if !set.flipped() && !set.cropped() {
        tilo_ui_base::image_store::paint_image_cover(scene, transform, plate, image, radius);
        return;
    }
    let (width, height) = (f64::from(image.width), f64::from(image.height));
    if width <= 0.0 || height <= 0.0 || plate.width() <= 0.0 || plate.height() <= 0.0 {
        return;
    }
    let (left, top, right, bottom) = set.crop;
    let (left, top, right, bottom) = (
        f64::from(left) / 100.0,
        f64::from(top) / 100.0,
        f64::from(right) / 100.0,
        f64::from(bottom) / 100.0,
    );
    let visible_w = (1.0 - left - right).max(0.05) * width;
    let visible_h = (1.0 - top - bottom).max(0.05) * height;
    let (sx, sy) = (left * width, top * height);
    // `Affine`'s `Mul` composes two transforms; it has no failure mode, but clippy can't see
    // that for a non-primitive operator overload.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "Affine's Mul composes transform matrices and cannot overflow/panic"
    )]
    let crop = Affine::translate((plate.x0, plate.y0))
        * Affine::scale_non_uniform(plate.width() / visible_w, plate.height() / visible_h)
        * Affine::translate((-sx, -sy));
    let affine = if set.flipped() {
        let centre = plate.center();
        Affine::translate((centre.x, centre.y))
            * Affine::scale_non_uniform(
                if set.flip_h { -1.0 } else { 1.0 },
                if set.flip_v { -1.0 } else { 1.0 },
            )
            * Affine::translate((-centre.x, -centre.y))
            * crop
    } else {
        crop
    };
    let clip = vello::kurbo::RoundedRect::from_rect(plate, radius);
    scene.push_layer(
        Fill::NonZero,
        vello::peniko::BlendMode::default(),
        1.0,
        transform,
        &clip,
    );
    let brush = vello::peniko::ImageBrush::new(image.clone());
    scene.fill(Fill::NonZero, transform, &brush, Some(affine), &plate);
    scene.pop_layer();
}

fn draw_markdown_image(ctx: &mut BlockDrawCtx<'_>, rect: Rect, source: &str) {
    let Some((alt, destination, _, set)) = picture_of(source) else {
        return;
    };
    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return;
    }
    let scale = f64::from(ctx.theme.text_scale);
    let radius = 8.0 * scale;
    let image = ctx.image_store.and_then(|store| store.get(destination));
    // A preview capped to the viewport is narrower than the column: the
    // plate hugs the picture rather than letterboxing it. A picture set free
    // fills the column, and one the text wraps down stands against that edge.
    let plate = image.as_ref().map_or(rect, |image| {
        let fitted = fitted_image_rect(rect, (image.width, image.height));
        if set.free {
            rect
        } else if set.wrap == Some(PictureWrap::Right) {
            Rect::new(rect.x1 - fitted.width(), fitted.y0, rect.x1, fitted.y1)
        } else {
            fitted
        }
    });
    let shape = vello::kurbo::RoundedRect::from_rect(plate, radius);
    ctx.scene.fill(
        vello::peniko::Fill::NonZero,
        ctx.transform,
        ctx.theme.tokens.colors.surfaces.raised,
        None,
        &shape,
    );
    if let Some(image) = image {
        paint_picture(ctx.scene, ctx.transform, plate, &image, set, radius);
        ctx.scene.stroke(
            &vello::kurbo::Stroke::new(scale),
            ctx.transform,
            tilo_ui_base::surface::edge_on(ctx.theme.tokens.colors.surfaces.base),
            None,
            &shape,
        );
        return;
    }
    ctx.scene.stroke(
        &vello::kurbo::Stroke::new(scale),
        ctx.transform,
        tilo_ui_base::surface::edge_on(ctx.theme.tokens.colors.surfaces.base),
        None,
        &shape,
    );
    let icon_rect = Rect::new(
        rect.x0 + 18.0 * scale,
        rect.y0 + 18.0 * scale,
        rect.x0 + 46.0 * scale,
        rect.y0 + 46.0 * scale,
    );
    draw_icon(
        ctx.scene,
        ctx.transform,
        icon_rect,
        Icon::Image,
        ctx.theme.tokens.colors.text_dim,
        1.5 * scale,
    );
    // What the picture is (its description), and, once loading gave up,
    // why it is not shown; never its storage address.
    let label = if alt.is_empty() {
        widget_text("block-image-untitled")
    } else {
        alt.to_owned()
    };
    ctx.text_renderer.draw_style(
        ctx.scene,
        &label,
        ctx.theme.tokens.colors.text_primary,
        ctx.transform
            .pre_translate((rect.x0 + 58.0 * scale, rect.y0 + 18.0 * scale).into()),
        Some(f32_of_f64((rect.width() - 76.0 * scale).max(1.0))),
        &ctx.theme.text(TextRole::Body),
    );
    if ctx
        .image_store
        .is_some_and(|store| store.failed(destination))
    {
        ctx.text_renderer.draw_style(
            ctx.scene,
            &widget_text("block-image-missing"),
            ctx.theme.tokens.colors.text_dim,
            ctx.transform
                .pre_translate((rect.x0 + 58.0 * scale, rect.y0 + 42.0 * scale).into()),
            Some(f32_of_f64((rect.width() - 76.0 * scale).max(1.0))),
            &ctx.theme.text(TextRole::Caption),
        );
    }
}

/// One block's prefix glyph (bullet/ordinal/checkbox/code bar/divider
/// rule) plus its text line. A free function, not a method — it only
/// ever needs `b`, not `self`, which keeps `draw`'s per-block loop out
/// of the borrow checker's way.
#[expect(
    clippy::too_many_lines,
    reason = "block painting is a cohesive exhaustive dispatch over all block kinds"
)]
fn draw_block(
    b: &mut Block,
    idx: usize,
    ctx: &mut BlockDrawCtx<'_>,
    formulas: &mut FormulaDrawCtx<'_>,
) {
    let line_rect = b.line.get_rect();
    if transclusion_target(b).is_some() {
        return;
    }
    draw_comment_markers(b, ctx);
    let scale = f64::from(ctx.theme.text_scale);
    let gutter = prefix_gutter_for(&b.kind) * scale;
    let pad = b.line.text_inset(ctx.theme);
    let prefix_x0 = content_edge(line_rect, gutter, pad);

    match &b.kind {
        BlockKind::Paragraph => {
            if let Some(Some(preview)) = ctx.image_previews.get(idx).copied() {
                let image = ctx.image_attachments.get(&b.id);
                let source = image
                    .map_or_else(|| b.text(), |image| image.source.as_str())
                    .to_string();
                let editing = image.is_some_and(|image| image.editing);
                draw_markdown_image(ctx, preview, &source);
                if !editing {
                    return;
                }
            }
        }
        BlockKind::Heading(_) => {}
        BlockKind::Quote => {
            let rule_w = f64::from(ctx.theme.tokens.spacing.s1) / 2.0;
            let rule = vello::kurbo::RoundedRect::from_rect(
                Rect::new(prefix_x0, line_rect.y0, prefix_x0 + rule_w, line_rect.y1),
                rule_w / 2.0,
            );
            ctx.scene.fill(
                vello::peniko::Fill::NonZero,
                ctx.transform,
                tilo_ui_base::surface::edge_on(ctx.theme.tokens.colors.surfaces.content),
                None,
                &rule,
            );
            let mut quiet = ctx.theme.clone();
            quiet.text_primary = quiet.text_dim;
            quiet.tokens.colors.text_primary = quiet.tokens.colors.text_dim;
            b.line
                .draw_child(ctx.scene, ctx.transform, ctx.text_renderer, &quiet, ctx.env);
            return;
        }

        BlockKind::Callout(kind) => {
            callout::draw_callout(b, *kind, prefix_x0, ctx);
            return;
        }
        BlockKind::Bullet { .. } => {
            let disc = list_marker::bullet_disc(
                &b.line,
                prefix_x0,
                ctx.theme,
                ctx.text_renderer,
                ctx.x_height_em,
            );
            ctx.scene.fill(
                vello::peniko::Fill::NonZero,
                ctx.transform,
                ctx.theme.tokens.colors.text_primary,
                None,
                &disc,
            );
        }
        BlockKind::Numbered { indent } => {
            let ordinal = ctx.ordinals.get(idx).copied().unwrap_or(1);
            let label = list_marker::ordinal_label(ordinal, *indent);
            let (origin, style) = list_marker::ordinal_placement(
                &b.line,
                prefix_x0,
                &label,
                ctx.theme,
                ctx.text_renderer,
            );
            ctx.text_renderer.draw_style(
                ctx.scene,
                &label,
                ctx.theme.tokens.colors.text_primary,
                ctx.transform.pre_translate((origin.x, origin.y).into()),
                None,
                &style,
            );
        }
        BlockKind::Checklist { done, .. } => {
            let checkbox = list_marker::checklist_box(&b.line, prefix_x0, scale);
            draw_checklist_prefix(*done, checkbox, ctx);
        }
        BlockKind::CodeBlock { .. } => {
            draw_code_block_prefix(idx, line_rect, line_rect.x0 - prefix_x0, ctx, formulas);
            let descriptor = formula_descriptor(&b.kind);
            if descriptor.is_none_or(|value| value.mode == tilo_ui_math::FormulaMode::Source) {
                b.line.draw_child(
                    ctx.scene,
                    ctx.transform,
                    ctx.text_renderer,
                    ctx.theme,
                    ctx.env,
                );
            }
            draw_formula_run(idx, ctx, formulas);
            return;
        }
        BlockKind::Table { visual } => {
            if !visual {
                let outer = ctx.table_cells.is_some().then(|| std::mem::take(ctx.scene));
                b.line.draw_child(
                    ctx.scene,
                    ctx.transform,
                    ctx.text_renderer,
                    ctx.theme,
                    ctx.env,
                );
                if let Some(outer) = outer {
                    ctx.table_source = Some(std::mem::replace(ctx.scene, outer));
                }
            }
            if let Some(Some(preview)) = ctx.table_previews.get(idx).copied() {
                draw_markdown_table(ctx, preview, b.text());
            }
            return;
        }
        BlockKind::Divider => {
            let cy = f64::midpoint(line_rect.y0, line_rect.y1);
            let rule = Rect::new(line_rect.x0, cy - 0.5, line_rect.x1, cy + 0.5);
            ctx.scene.fill(
                vello::peniko::Fill::NonZero,
                ctx.transform,
                tilo_ui_base::surface::edge_on(ctx.theme.tokens.colors.surfaces.base),
                None,
                &rule,
            );
            // Never focusable/editable — no inner line to paint.
            return;
        }
        BlockKind::Toc => {
            draw_toc(line_rect.inflate(-pad, 0.0), ctx);
            return;
        }
    }
    b.line.draw_child(
        ctx.scene,
        ctx.transform,
        ctx.text_renderer,
        ctx.theme,
        ctx.env,
    );
}

/// The margin markers of the comments anchored in `b`: one per comment, standing to the right of
/// the writing at the block's first line, which a press opens. Where each was painted is kept,
/// so a press finds it.
fn draw_comment_markers(b: &Block, ctx: &mut BlockDrawCtx<'_>) {
    let scale = f64::from(ctx.theme.text_scale);
    let rect = b.line.get_rect();
    let mut drawn: Vec<&str> = Vec::new();
    for span in b.line.marks() {
        let Mark::Comment(id) = &span.mark else {
            continue;
        };
        if drawn.contains(&id.as_str()) {
            continue;
        }
        drawn.push(id.as_str());
        let size = 10.0 * scale;
        let x0 = rect.x1 + 6.0 * scale;
        let marker = Rect::new(
            x0,
            rect.y0 + 4.0 * scale,
            x0 + size,
            rect.y0 + 4.0 * scale + size,
        );
        let pill = vello::kurbo::RoundedRect::from_rect(marker, size / 2.0);
        ctx.scene.fill(
            vello::peniko::Fill::NonZero,
            ctx.transform,
            ctx.theme
                .tokens
                .colors
                .intent
                .accent_ink
                .with_alpha_factor(0.55),
            None,
            &pill,
        );
        let reach = 5.0 * scale;
        ctx.comment_markers
            .push((marker.inflate(reach, reach), id.clone()));
    }
}

/// A table of contents: the document's headings, one a line, each deeper heading set in from
/// the one above it, and the page each falls on when the view asked for pages. Drawn at layout
/// time from the blocks as they stand now, never from a copy taken when it was made.
fn draw_toc(rect: Rect, ctx: &mut BlockDrawCtx<'_>) {
    let style = ctx.theme.text(TextRole::Body);
    let line_height = f64::from(style.line_height_px_at(ctx.theme.text_scale));
    if ctx.headings.is_empty() {
        ctx.text_renderer.draw_style(
            ctx.scene,
            &widget_text("block-toc-empty"),
            ctx.theme.tokens.colors.text_dim,
            ctx.transform.pre_translate((rect.x0, rect.y0).into()),
            Some(f32_of_f64(rect.width().max(1.0))),
            &style,
        );
        return;
    }
    let scale = f64::from(ctx.theme.text_scale);
    let inset = 18.0 * scale;
    let number = ctx.theme.text(TextRole::Caption);
    let major = style
        .clone()
        .with_weight(tilo_ui_base::text_render::TextWeight::Semibold);
    for (row, (level, text, page)) in ctx.headings.iter().enumerate() {
        let top = rect.y0 + row as f64 * line_height;
        let mut right = rect.x1;
        if let Some(page) = page {
            let label = page.to_string();
            let width = f64::from(ctx.text_renderer.measure_style(&label, None, &number).0);
            let height = f64::from(number.line_height_px_at(ctx.theme.text_scale));
            let y = top + (line_height - height) * 0.5;
            ctx.text_renderer.draw_style(
                ctx.scene,
                &label,
                ctx.theme.tokens.colors.text_dim,
                ctx.transform.pre_translate((rect.x1 - width, y).into()),
                None,
                &number,
            );
            right -= width + inset;
        }
        // Each entry owns one measured line. Preserve some title even for
        // deeply nested headings on a phone.
        let indent = f64::from(level.saturating_sub(1)) * inset;
        let x = rect.x0 + indent.min((right - rect.x0).max(0.0) * 0.5);
        let face = if *level == 1 { &major } else { &style };
        let label = ctx
            .text_renderer
            .elide_to_width_style(text, f32_of_f64(right - x), face);
        ctx.text_renderer.draw_style(
            ctx.scene,
            &label,
            ctx.theme.tokens.colors.text_primary,
            ctx.transform.pre_translate((x, top).into()),
            None,
            face,
        );
    }
}

fn always_draws_its_line(kind: &BlockKind) -> bool {
    matches!(
        kind,
        BlockKind::Paragraph
            | BlockKind::Heading(_)
            | BlockKind::Quote
            | BlockKind::Callout(_)
            | BlockKind::Bullet { .. }
            | BlockKind::Numbered { .. }
            | BlockKind::Checklist { .. }
    )
}

fn damages_where_it_paints(kind: &BlockKind) -> bool {
    match kind {
        BlockKind::CodeBlock { .. } => formula_descriptor(kind).is_none(),
        _ => true,
    }
}

/// The same partition the editor paints. Keep one link across a change of
/// emphasis, even when the same label occurs elsewhere in the paragraph.
fn inline_face(
    block: &Block,
    links: &[(std::ops::Range<usize>, tilo_ui_base::a11y::InlineLink)],
) -> tilo_ui_base::a11y::BlockFace {
    use tilo_ui_base::a11y::{BlockFace, InlineRun, InlineStyle};
    use tilo_ui_base::richtext::BaselineShift;
    let runs = ui::widget::marks::segments_for(block.text().len(), block.line.marks())
        .into_iter()
        .map(|run| {
            let styles = [
                (run.bold, InlineStyle::Bold),
                (run.italic, InlineStyle::Italic),
                (run.code, InlineStyle::Code),
                (run.underline, InlineStyle::Underline),
                (run.strikethrough, InlineStyle::Strike),
                (run.baseline == BaselineShift::Sub, InlineStyle::Subscript),
                (
                    run.baseline == BaselineShift::Super,
                    InlineStyle::Superscript,
                ),
            ]
            .into_iter()
            .filter_map(|(on, style)| on.then_some(style))
            .collect();
            let link = links
                .iter()
                .find(|(range, _)| range.contains(&run.range.start))
                .map(|(_, link)| link.clone());
            InlineRun {
                end: run.range.end,
                styles,
                link,
            }
        })
        .collect();
    BlockFace::Inline(std::sync::Arc::new(runs))
}

fn page_link_action_target(id: PageId) -> String {
    format!("notes.page-link:{id}")
}

fn external_link_action_target(url: &str) -> String {
    format!("notes.external-link:{url}")
}

fn resource_link_action_target(href: &str) -> String {
    format!("notes.resource-link:{href}")
}

fn draw_checklist_prefix(done: bool, box_rect: Rect, ctx: &mut BlockDrawCtx<'_>) {
    tilo_ui_controls::widget::Checkbox::paint(
        ctx.scene,
        ctx.transform,
        ctx.theme,
        &tilo_ui_controls::widget::CheckboxFace::new(box_rect, done),
    );
}

fn content_edge(line: Rect, gutter: f64, pad: f64) -> f64 {
    line.x0 - gutter + pad
}

fn draw_code_block_prefix(
    idx: usize,
    line_rect: Rect,
    gutter: f64,
    ctx: &mut BlockDrawCtx<'_>,
    formulas: &FormulaDrawCtx<'_>,
) {
    // A run breaks whenever the language changes, not just at the
    // code/non-code boundary — two adjacent fences in different
    // languages get their own background rather than merging into one.
    let is_run_start = idx
        .checked_sub(1)
        .is_none_or(|prev| formulas.code_runs.get(prev) != formulas.code_runs.get(idx));
    if !is_run_start {
        return;
    }
    // A formula run spans further than a same-language run alone when
    // its preview sits past the last source line of a shorter language
    // streak; fall back to the language-run end otherwise.
    let end = formulas.runs.get(idx).and_then(Option::as_ref).map_or_else(
        || {
            let mut end = idx;
            while formulas.code_runs.get(end.saturating_add(1)) == formulas.code_runs.get(idx) {
                end = end.saturating_add(1);
            }
            end
        },
        |formula| formula.end,
    );
    let top = formulas.chrome.get(idx).copied().flatten().map_or_else(
        || {
            line_rect.y0
                - CODE_PAD_Y
                - if formulas.runs.get(idx).is_none_or(Option::is_none) {
                    CODE_HEADER_HEIGHT * f64::from(ctx.theme.text_scale)
                } else {
                    0.0
                }
        },
        |chrome| chrome.syntax_badge.y0 - 3.0,
    );
    let bottom = formulas
        .preview_rects
        .get(end)
        .copied()
        .flatten()
        .map_or_else(
            || ctx.line_rects.get(end).map_or(line_rect.y1, |r| r.y1),
            |rect| rect.y1,
        )
        + CODE_PAD_Y;
    let bg_rect = Rect::new(line_rect.x0 - gutter, top, line_rect.x1, bottom);
    let outer = ctx.collect_code_ground.then(|| std::mem::take(ctx.scene));
    let shape = vello::kurbo::RoundedRect::from_rect(bg_rect, 4.0);
    ctx.scene.fill(
        vello::peniko::Fill::NonZero,
        ctx.transform,
        ctx.theme.tokens.colors.surfaces.raised,
        None,
        &shape,
    );
    let bar = Rect::new(bg_rect.x0, bg_rect.y0, bg_rect.x0 + 3.0, bg_rect.y1);
    ctx.scene.fill(
        vello::peniko::Fill::NonZero,
        ctx.transform,
        ctx.theme.tokens.colors.intent.accent_ink,
        None,
        &bar,
    );
    if let Some(outer) = outer {
        let ground = std::mem::replace(ctx.scene, outer);
        ctx.code_ground = Some((bg_rect, ground));
    }
}

fn draw_formula_run(idx: usize, ctx: &mut BlockDrawCtx<'_>, formulas: &mut FormulaDrawCtx<'_>) {
    let Some(formula) = formulas.runs.get(idx).and_then(Option::as_ref) else {
        return;
    };
    let Some(preview_rect) = formulas.preview_rects.get(formula.end).copied().flatten() else {
        return;
    };
    if let Some(chrome) = formulas.chrome.get(idx).copied().flatten() {
        draw_formula_chrome(
            ctx.scene,
            ctx.transform,
            ctx.text_renderer,
            ctx.theme,
            chrome,
        );
    }
    match formula.descriptor.mode {
        tilo_ui_math::FormulaMode::Source => draw_formula_preview(
            ctx.scene,
            ctx.transform,
            ctx.text_renderer,
            ctx.theme,
            preview_rect,
            formula.descriptor.syntax,
            &formula.source,
        ),
        tilo_ui_math::FormulaMode::Visual => {
            let visual = formulas.visual_formulas.entry(idx).or_insert_with(|| {
                VisualFormulaState::new(formula.descriptor.syntax, &formula.source)
            });
            if formulas.focus != Some(idx) {
                visual.sync_source(formula.descriptor.syntax, &formula.source);
            }
            draw_visual_formula_editor(
                ctx.scene,
                ctx.transform,
                ctx.text_renderer,
                ctx.theme,
                preview_rect,
                visual,
                formulas.focus == Some(idx),
            );
        }
    }
}

/// How one block sits in the stack: its top margin, and the fixed height or
/// minimum its content height is clamped to.
#[derive(Clone, Copy, Debug)]
struct StackBox {
    pub(super) margin_top: f32,
    fixed: Option<f32>,
    min: f32,
}

/// The share of the column a picture without a size of its own takes when the text runs down
/// beside it, and the most it may take even with one.
const FLOAT_PICTURE_SHARE: f32 = 0.5;
const FLOAT_PICTURE_MAX_SHARE: f32 = 0.75;
/// How far the text stands from a picture it runs down beside.
const FLOAT_GAP_PX: f32 = 12.0;

/// A picture set against an edge of the column for the text to run down beside it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FloatingPicture {
    side: PictureWrap,
    /// How wide the picture is drawn.
    width: f32,
    /// How tall it is drawn, its aspect kept.
    height: f32,
    /// The room the text keeps between itself and the picture.
    gap: f32,
}

/// A picture as the stack placed it: its block, where it stands, and the setting that puts its
/// rows against one edge.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FloatBand {
    /// The block the picture is written in.
    index: usize,
    float: FloatingPicture,
    top: f32,
    bottom: f32,
}

impl FloatBand {
    /// How much room the picture asks for down the page.
    fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

/// Whether a block lays its rows out beside a picture, or stands below one: prose wraps around a
/// picture, while a block that draws a surface of its own (a table, a fence, a card, a picture)
/// keeps the column and starts below the picture rather than under it.
fn flows_beside_picture(block: &Block) -> bool {
    if transclusion_target(block).is_some()
        || standalone_markdown_image(block.text()).is_some()
        || formula_descriptor(&block.kind).is_some()
    {
        return false;
    }
    matches!(
        block.kind,
        BlockKind::Paragraph
            | BlockKind::Quote
            | BlockKind::Heading(_)
            | BlockKind::Bullet { .. }
            | BlockKind::Numbered { .. }
            | BlockKind::Checklist { .. }
    )
}

/// The bands rows whose top stands at `text_top` are laid out in beside `floats`.
fn bands_beside(floats: &[FloatBand], text_top: f32) -> tilo_ui_base::text_render::RowBands {
    let mut bands = Vec::with_capacity(floats.len());
    for float in floats {
        if float.bottom <= text_top + 0.01 {
            continue;
        }
        let until = float.bottom - text_top;
        let reach = float.float.width + float.float.gap;
        let (left, right) = match float.float.side {
            PictureWrap::Left => (reach, 0.0),
            PictureWrap::Right => (0.0, reach),
        };
        bands.push(tilo_ui_base::text_render::RowBand::new(until, left, right));
    }
    tilo_ui_base::text_render::RowBands::new(bands)
}

/// The paper a document is written on, and the words its pages carry in the margins: what a
/// view asks for with `page`, `header` and `footer`, so a page reads as the sheet it prints as.
#[derive(Clone, Debug, PartialEq)]
pub struct Pages {
    pub paper: Paper,
    /// Words set in every page's top margin, such as the document's title.
    pub header: String,
    /// Words set in every page's bottom margin, before the page number.
    pub footer: String,
    /// The page's margins in points, from its top, right, bottom and left edges: the writing
    /// between them, which is where a page breaks.
    pub margin_top: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    pub margin_left: f32,
}

/// A page's margin when a view asks for pages and says nothing of it: one inch.
pub const DEFAULT_PAGE_MARGIN: f32 = 72.0;

impl Pages {
    /// The paper `name` names, as a view writes it (`A4`, `Letter`, `Legal`), with pages of it
    /// and every margin an inch.
    #[must_use]
    pub fn of(name: &str, header: impl Into<String>, footer: impl Into<String>) -> Option<Self> {
        Some(Self {
            paper: Paper::of(name)?,
            header: header.into(),
            footer: footer.into(),
            margin_top: DEFAULT_PAGE_MARGIN,
            margin_right: DEFAULT_PAGE_MARGIN,
            margin_bottom: DEFAULT_PAGE_MARGIN,
            margin_left: DEFAULT_PAGE_MARGIN,
        })
    }

    /// The four margins as a view sets them, in points from the page's edges.
    #[must_use]
    pub fn with_margins(mut self, top: f32, right: f32, bottom: f32, left: f32) -> Self {
        self.margin_top = top.clamp(0.0, 288.0);
        self.margin_right = right.clamp(0.0, 288.0);
        self.margin_bottom = bottom.clamp(0.0, 288.0);
        self.margin_left = left.clamp(0.0, 288.0);
        self
    }
}

/// The sheets a document is set on, at their size in logical pixels at 96 dpi.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paper {
    A4,
    Letter,
    Legal,
}

impl Paper {
    /// The paper a view names, in the case it writes it.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        match name.trim().to_lowercase().as_str() {
            "a4" => Some(Self::A4),
            "letter" => Some(Self::Letter),
            "legal" => Some(Self::Legal),
            _ => None,
        }
    }

    /// Its width and height in points, the unit a page's margins are set in.
    #[must_use]
    pub fn size(self) -> (f32, f32) {
        match self {
            // Millimetres to points: a point is a 72nd of an inch.
            Self::A4 => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
            Self::Legal => (612.0, 1008.0),
        }
    }
}

/// Where the pages break in the last stack: each page's first block, and the page a text is
/// set in (its content height, its margins and the gap between two sheets), so the draw puts
/// the paper under the words it was measured for.
#[derive(Default)]
struct PageGrid {
    /// Each page's first block, in the stack's coordinates.
    pages: Vec<f32>,
    /// A sheet's height and its margins, in pixels: where its paper and its bands stand.
    sheet: f32,
    margin_top: f32,
    margin_bottom: f32,
    margin_left: f32,
    margin_right: f32,
    /// How much of its own size the paper is drawn at.
    scale: f32,
}

struct PageLabels {
    header: String,
    footer: String,
    size: f32,
    left: f64,
    top: f64,
    bottom: f64,
    number: Option<f64>,
}

impl BlockEditor {
    fn page_labels(&self, spec: &Pages, text: &mut TextRenderer) -> PageLabels {
        let grid = &self.stack.pages;
        let size = (11.0 * grid.scale).clamp(9.0, 14.0);
        let left = self.rect.x0 + self.handle_column() + self.text_pad;
        let right = self.rect.x1 - self.text_pad;
        let width = f32_of_f64((right - left).max(0.0));
        let count = grid.pages.len();
        let (digits, height) = text.measure(&format!("{count} / {count}"), size, None);
        let number = (count > 1 && grid.margin_bottom >= height && digits <= width)
            .then_some(right - f64::from(digits));
        let available = if number.is_some() {
            width - digits - size
        } else {
            width
        };
        let mut fit = |value: &str, margin: f32, room: f32| {
            if value.is_empty() || margin < height || room < size {
                return String::new();
            }
            text.elide_to_width(&value.replace(['\r', '\n'], " "), size, room)
        };
        PageLabels {
            header: fit(&spec.header, grid.margin_top, width),
            footer: fit(&spec.footer, grid.margin_bottom, available),
            size,
            left,
            top: f64::from(grid.margin_top - height) * 0.5,
            bottom: f64::from(grid.margin_bottom + height) * 0.5,
            number,
        }
    }
}

#[derive(Default)]
struct BlockStack {
    tops: Vec<f32>,
    heights: Vec<f32>,
    width: Option<f32>,
    total: f32,
    measured: bool,
    shaping: Option<(std::sync::Arc<()>, u32)>,
    pages: PageGrid,
    /// The pictures floating beside the rows, where the last stack placed them.
    floats: Vec<FloatBand>,
    /// The bands each block's rows were stacked in, so a probe at another width can leave the
    /// lines stacked in the bands the recorded stack belongs to.
    bands: Vec<tilo_ui_base::text_render::RowBands>,
}

/// The leaf that stands for the editor's block stack in the layout tree. A
/// separate allocation, so the host never mistakes it for a second editor at
/// the editor's address; it has no identity, focus or semantics of its own
/// and measures through its editor, which points it back at itself whenever
/// it builds the tree (the same lifetime every node-map pointer carries).
struct BlockStackLeaf {
    editor: *mut BlockEditor,
}

impl BlockStackLeaf {
    fn editor(&self) -> Option<&BlockEditor> {
        // SAFETY: set by the owning editor's `build_layout`; the host only
        // measures a tree while the editor that built it stays in place.
        unsafe { self.editor.as_ref() }
    }

    fn editor_mut(&mut self) -> Option<&mut BlockEditor> {
        // SAFETY: as above; measuring holds no other editor borrow.
        unsafe { self.editor.as_mut() }
    }
}

impl Widget for BlockStackLeaf {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        _node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        taffy.leaf_node(Style::default())
    }

    fn measure(
        &mut self,
        known: Size<Option<f32>>,
        available: Size<taffy::AvailableSpace>,
        text_renderer: &mut TextRenderer,
    ) -> Size<f32> {
        self.editor_mut().map_or(Size::ZERO, |editor| {
            editor.measure_stack(known, available, text_renderer)
        })
    }

    /// The blocks are stacked at the width this tree solved the stack at, measured, before the
    /// editor places them there. The stack is the editor's alone while the host measures it in
    /// more than one tree (a region measures in a copy first) and at more than one width (a
    /// min-content contribution, a measure on the way to a size): the editor's apply, which has
    /// no text renderer, would otherwise lay the blocks out at heights measured for another
    /// width, and a list a paragraph long would stand where nothing is drawn.
    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        text_renderer: &mut TextRenderer,
    ) -> bool {
        let width = taffy.unrounded_layout(node).size.width;
        if let Some(editor) = self.editor_mut() {
            editor.stack_at(width, text_renderer);
        }
        false
    }

    /// The host marks each node it must re-measure; the editor's own node has
    /// children, so its dirtiness alone would leave this leaf's cached size.
    fn layout_needs_measure(&self) -> bool {
        self.editor().is_some_and(Widget::layout_needs_measure)
    }

    /// Its size is the editor's stack, so it can change only when the editor
    /// reports a change (a leaf would otherwise always claim one).
    fn is_layout_dirty(&self) -> bool {
        self.editor()
            .is_some_and(|editor| editor.is_layout_dirty() || editor.layout_needs_measure())
    }

    fn name(&self) -> &'static str {
        "BlockStack"
    }

    fn get_rect(&self) -> Rect {
        self.editor().map_or(Rect::ZERO, |editor| editor.rect)
    }
}

struct HashWriter(std::collections::hash_map::DefaultHasher);

impl std::fmt::Write for HashWriter {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        std::hash::Hasher::write(&mut self.0, text.as_bytes());
        Ok(())
    }
}

impl BlockEditor {
    /// Hand every line one shared theme, replaced only when its content
    /// changes: an unchanged theme then costs each line a pointer compare.
    fn refresh_layout_theme(&mut self, theme: &Theme) {
        use std::fmt::Write as _;
        let mut hasher = HashWriter(std::collections::hash_map::DefaultHasher::new());
        let _ = write!(hasher, "{theme:?}");
        let fingerprint = std::hash::Hasher::finish(&hasher.0);
        if self.layout_theme_fingerprint != Some(fingerprint) {
            self.layout_theme_fingerprint = Some(fingerprint);
            self.layout_theme = std::sync::Arc::new(theme.clone());
        }
    }

    #[expect(
        clippy::too_many_lines,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        reason = "one index-aligned pass prepares each block's line and stack box with finite pixel dimensions"
    )]
    fn prepare_blocks(&mut self, theme: &Theme) {
        self.restack = false;
        self.refresh_image_attachments();
        self.refresh_image_dimensions();
        self.table_editors.retain(|id, _| {
            self.blocks.iter().any(|block| {
                block.id == *id && matches!(block.kind, BlockKind::Table { visual: true })
            })
        });
        self.table_mode_controls.retain(|id, _| {
            self.blocks
                .iter()
                .any(|block| block.id == *id && matches!(block.kind, BlockKind::Table { .. }))
        });
        self.refresh_layout_theme(theme);
        let is_paragraph: Vec<bool> = self
            .blocks
            .iter()
            .map(|block| matches!(block.kind, BlockKind::Paragraph))
            .collect();
        // A block that paints a surface of its own (a code fence, a quote's rule, a callout's
        // wash, a table, a rule) reaches past its box, so it stands apart from the text around
        // it: prose spacing would leave little or no visible gap under a code ground.
        let is_surface: Vec<bool> = self
            .blocks
            .iter()
            .map(|block| {
                matches!(
                    block.kind,
                    BlockKind::CodeBlock { .. }
                        | BlockKind::Quote
                        | BlockKind::Callout(_)
                        | BlockKind::Table { .. }
                        | BlockKind::Divider
                )
            })
            .collect();
        // The lines of one quote or one callout are one unit: they keep the prose gap between
        // them, and the surface gap only at the run's edges.
        let within_surface_run: Vec<bool> = self
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                matches!(block.kind, BlockKind::Quote | BlockKind::Callout(_))
                    && index
                        .checked_sub(1)
                        .is_some_and(|previous| self.blocks[previous].kind == block.kind)
            })
            .collect();
        let is_heading: Vec<bool> = self
            .blocks
            .iter()
            .map(|block| matches!(block.kind, BlockKind::Heading(_)))
            .collect();
        let continues_code: Vec<bool> = self
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                index
                    .checked_sub(1)
                    .is_some_and(|previous| self.blocks[previous].same_code_group(block))
            })
            .collect();
        let is_formula_end = compute_is_formula_end(&self.blocks);
        let code_headers: Vec<f64> = (0..self.blocks.len())
            .map(|index| code_header_height(&self.blocks, index, self.text_scale))
            .collect();
        self.stack_boxes.clear();
        let embeds: Vec<bool> = self
            .blocks
            .iter()
            .map(|block| {
                transclusion_target(block).is_some()
                    || standalone_markdown_image(block.text()).is_some()
            })
            .collect();
        let max_image_height = self.viewport_height.map(|height| {
            tilo_ui_base::num::u32_of_i64(tilo_ui_base::num::i64_of_f64(
                (height * IMAGE_VIEWPORT_FRACTION).round(),
            ))
        });
        let marker_width = list_marker::marker_width(&self.blocks);
        // The headings a table of contents lists, for the height it takes.
        let heading_rows = self
            .blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Heading(_)))
            .count();
        // The space each paragraph asks for below it, read before the blocks are borrowed to
        // prepare them: a block's top margin is the wider of its own ask and the one above.
        // Each paragraph's look, its named style filling what it leaves unset, and the words'
        // look that style sets.
        let looks: Vec<(ParagraphStyle, Option<crate::rich_text_line::RunLook>)> = self
            .blocks
            .iter()
            .map(|block| (self.paragraph_look(block), self.run_look_of(block)))
            .collect();
        let space_after_above: Vec<Option<f32>> =
            looks.iter().map(|(look, _)| look.space_after).collect();
        let prose_leading = theme.text(TextRole::Body).line_height;
        let mut previous_marker = None;
        for (i, b) in self.blocks.iter_mut().enumerate() {
            let (look, run_look) = looks.get(i).cloned().unwrap_or_default();
            b.line.set_run_look(run_look);
            let image = self.image_attachments.get(&b.id);
            let image_preview = image
                .and_then(|image| markdown_image_parts(&image.source))
                .map(|(_, source, width)| (self.image_dimensions.get(source).copied(), width));
            b.line.set_image_preview(match image_preview {
                Some((dimensions, width)) => crate::rich_text_line::ImagePreview::Present {
                    dimensions,
                    width: self
                        .image_resize
                        .filter(|resize| resize.index == i)
                        .map_or(width, |resize| Some(resize.width)),
                    editing: image.is_some_and(|image| image.editing),
                    max_height: max_image_height,
                },
                None => crate::rich_text_line::ImagePreview::Absent,
            });
            b.line.set_table_preview(match b.kind {
                BlockKind::Table { visual } => Some(visual),
                _ => None,
            });
            #[allow(
                clippy::cast_possible_truncation,
                reason = "bounded on-screen block inset"
            )]
            let paragraph_indent =
                look.indent.unwrap_or(0.0) + look.first_line_indent.unwrap_or(0.0).max(0.0);
            b.line.set_layout_inset(
                (prefix_gutter_for(&b.kind) * self.text_scale) as f32
                    + LIST_INDENT_STEP_PX * f32::from(b.indent()) * theme.text_scale
                    + marker_width.get(i).copied().unwrap_or(0.0) * theme.text_scale
                    + paragraph_indent * theme.text_scale,
            );
            b.line.set_wrap(
                (self.wrap_lines
                    || image_preview.is_some()
                    || matches!(b.kind, BlockKind::Table { visual: false }))
                    && formula_descriptor(&b.kind).is_none()
                    && !matches!(b.kind, BlockKind::Table { visual: true }),
            );
            // A paragraph's own look: its lines stand where it says within the width, and its
            // text starts as far from the margin as its indent puts it. A first line's own
            // indent rides with the inset until a hanging one is asked for, which no codec
            // stores yet, so the first line shares the paragraph's.
            b.line.set_align(look.align.unwrap_or(self.text_align));
            // Flowing prose keeps the same baseline spacing when it wraps as
            // when it fits on one line. Preserve print and authored spacing.
            if self.compact_paragraph_spacing
                && self.pages.is_none()
                && look.line_spacing.is_none()
                && b.kind.text_role() == TextRole::Body
            {
                b.line.set_prose_leading(prose_leading);
            } else {
                b.line.set_line_spacing(look.line_spacing.unwrap_or(1.0));
            }
            // A document paragraph already receives spacing from the block stack, and TextInput's
            // normal multiline field padding would add another 8 px above and below every line,
            // making consecutive prose read like separate form fields: keep that padding for richer
            // controls and use the text line-height for compact prose. A list item is prose too,
            // its rows as close as a paragraph's with its marker following its first row; so is a
            // quote line. A code row is a row of its fence, whose painted ground holds the space
            // around it, so field padding would double-space the fence either way.
            b.line.set_compact_wrapped(
                matches!(b.kind, BlockKind::CodeBlock { .. })
                    || (self.compact_paragraph_spacing
                        && (matches!(b.kind, BlockKind::Paragraph | BlockKind::Quote)
                            || b.kind.supports_indent())),
            );
            let header_height = code_headers[i] as f32;
            b.line.set_layout_header_height(header_height);
            b.line.prepare_layout(&self.layout_theme);
            let row_height = b.line.row_height(theme.text_scale);
            let mut stack_box = StackBox {
                margin_top: 0.0,
                fixed: (!b.line.measures_height()).then_some(row_height),
                min: row_height,
            };
            // A table of contents is as tall as the headings it lists, a line each, and says it
            // lists none with one quiet line of its own.
            if matches!(b.kind, BlockKind::Toc) {
                let rows = u32::try_from(heading_rows).unwrap_or(u32::MAX).max(1);
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "a document's headings number far below what a whole number loses"
                )]
                let height = row_height * rows as f32;
                stack_box.fixed = Some(height);
                stack_box.min = height;
            }
            if header_height > 0.0 {
                if let Some(fixed) = stack_box.fixed.as_mut() {
                    *fixed += header_height;
                }
                stack_box.min += header_height;
            }
            // Per-block top margin (not a uniform gap) so it can be zeroed
            // for soft-break continuations, the first block, and consecutive
            // code lines (one contiguous fenced unit).
            let continues_code_block = continues_code[i];
            let against_surface = (is_surface[i]
                || i.checked_sub(1)
                    .is_some_and(|previous| is_surface[previous]))
                && !within_surface_run[i];
            let heading_above = is_heading[i];
            let heading_below = i
                .checked_sub(1)
                .is_some_and(|previous| is_heading[previous]);
            let compact_paragraph_pair = self.compact_paragraph_spacing
                && is_paragraph[i]
                && i.checked_sub(1)
                    .is_some_and(|previous| is_paragraph[previous]);
            // An embed (an embedded note, an image) is an object in the flow: the text it
            // stands between is one group of prose, so it sits a group gap from the line
            // above it and from the one below, the same distance a page puts between the
            // groups a person reads down.
            let around_embed = embeds.get(i).copied().unwrap_or(false)
                || i.checked_sub(1)
                    .and_then(|previous| embeds.get(previous).copied())
                    .unwrap_or(false);
            // A new top-level marker starts a group. Nested items and
            // indented continuation paragraphs stay with their parent.
            let marker = if b.kind.supports_indent() {
                Some((b.indent(), std::mem::discriminant(&b.kind)))
            } else if matches!(b.kind, BlockKind::Paragraph) && b.indent() > 0 {
                previous_marker
            } else {
                None
            };
            let list_item_pair =
                previous_marker
                    .zip(marker)
                    .is_some_and(|((above, before), (depth, current))| {
                        above != 0 || depth != 0 || before == current
                    });
            previous_marker = marker;
            let rhythm = &theme.tokens.spacing.rhythm;
            let item_gap = if self.compact_paragraph_spacing && !self.read_only {
                rhythm.tight / 2.0
            } else {
                rhythm.related / 2.0
            };
            stack_box.margin_top = if i == 0 || b.soft_break || continues_code_block {
                0.0
            } else if heading_above || around_embed {
                rhythm.group * theme.text_scale
            } else if against_surface {
                // A surface a block paints of its own reaches past its box, so it stands a
                // section gap from the text around it.
                rhythm.section * theme.text_scale
            } else if heading_below {
                rhythm.tight * theme.text_scale
            } else if list_item_pair {
                item_gap * theme.text_scale
            } else if compact_paragraph_pair {
                rhythm.tight * theme.text_scale
            } else {
                rhythm.related * theme.text_scale
            };
            // The space a paragraph asks for above it replaces the rhythm's, and the one the
            // paragraph before asked for below it adds to it: a person sets both, and either
            // alone holds.
            let asked_before = look.space_before.map(|points| points * PIXELS_PER_POINT);
            let asked_after_above = space_after_above
                .get(i.saturating_sub(1))
                .copied()
                .flatten()
                .map(|points| points * PIXELS_PER_POINT);
            if i > 0 {
                stack_box.margin_top = match (asked_before, asked_after_above) {
                    (Some(before), Some(after)) => before.max(after) * theme.text_scale,
                    (Some(before), None) => before * theme.text_scale,
                    (None, Some(after)) => after * theme.text_scale,
                    (None, None) => stack_box.margin_top,
                };
            }
            if is_formula_end.get(i).copied().unwrap_or(false) {
                stack_box.min = if formula_descriptor(&b.kind)
                    .is_some_and(|descriptor| descriptor.mode == tilo_ui_math::FormulaMode::Visual)
                {
                    FORMULA_VISUAL_MIN_HEIGHT
                } else {
                    FORMULA_BLOCK_MIN_HEIGHT
                };
            }
            if transclusion_target(b).is_some() {
                // The card shows what it projects, so its height is the height of that content:
                // the stack measures it at the width it lays the blocks out at, and starts here
                // from the height it measured last.
                stack_box.min = self
                    .card_heights
                    .get(&b.id)
                    .copied()
                    .unwrap_or(TRANSCLUSION_MIN_HEIGHT * theme.text_scale);
            }
            self.stack_boxes.push(stack_box);
        }
        // The lines' text inset is known once each line has its wrap mode.
        self.text_pad = self
            .blocks
            .first()
            .map_or(0.0, |block| block.line.text_inset(theme));
    }

    /// Prepare the blocks again after a [`Self::restack`], under the theme
    /// the last tree build laid them out with, and forget the stack so the
    /// next layout measures it.
    fn settle_restack(&mut self) {
        if self.restack {
            let theme = std::sync::Arc::clone(&self.layout_theme);
            self.prepare_blocks(&theme);
            self.stack.width = None;
        }
    }

    /// Stack every block at `width` and break the pages they fall on, with the pictures set at an
    /// edge floating beside the rows after them.
    fn stack_blocks(&mut self, width: f32, mut text_renderer: Option<&mut TextRenderer>) {
        if let Some(text_renderer) = text_renderer.as_deref_mut() {
            self.measure_card_heights(width, text_renderer);
        }
        if let Some(text_renderer) = text_renderer.as_deref() {
            let shaping = (
                std::sync::Arc::clone(text_renderer.layout_epoch()),
                text_renderer.text_scale().to_bits(),
            );
            if self.stack.shaping.as_ref().is_none_or(|(epoch, scale)| {
                !std::sync::Arc::ptr_eq(epoch, &shaping.0) || *scale != shaping.1
            }) {
                for block in &mut self.blocks {
                    block.line.forget_stacked_height();
                }
                self.stack.shaping = Some(shaping);
            }
        }
        let font_scale = self.font_scale * self.zoom;
        let pictures = self.floating_pictures(width);
        // The rows stand beside the pictures floating at their edges, and a page break carries a
        // picture to the next page with the block it is written in: measure in the bands the
        // pictures leave, break the pages, and measure again beside them where the pages put
        // them, until the breaks and the bands agree.
        let mut given: Option<Vec<tilo_ui_base::text_render::RowBands>> = None;
        for _ in 0..3 {
            let (floats, bands) = self.stack_pass(
                width,
                font_scale,
                &pictures,
                given.as_deref(),
                text_renderer.as_deref_mut(),
            );
            self.stack.bands.clone_from(&bands);
            let (shifted, placed) = self.place_pages(width, &floats);
            self.stack.floats = placed;
            if shifted == bands {
                break;
            }
            given = Some(shifted);
        }
        self.stack.width = Some(width);
        self.publish_page_count();
        self.publish_page_shown(None);
    }

    /// Stack every block at `width` in its own flow coordinates, without the room a page break
    /// takes: each block's top is the running total plus its margin, and the total grows by
    /// margin plus height. A line whose content and layout inputs are unchanged reuses its cached
    /// height, so the cost of an edit does not grow with the document; without a text renderer, a
    /// line keeps the height it last measured.
    ///
    /// `pictures` holds the picture floating beside each block, if any: its block takes no room
    /// in the flow, and the rows of the blocks after it stand in the bands it leaves. `given`
    /// holds those bands where an earlier pass measured them (a page break moves the picture and
    /// its bands with the block it is written in); without it each band is read from the picture
    /// the flow alone puts beside the rows.
    fn stack_pass(
        &mut self,
        width: f32,
        font_scale: f32,
        pictures: &[Option<FloatingPicture>],
        given: Option<&[tilo_ui_base::text_render::RowBands]>,
        mut text_renderer: Option<&mut TextRenderer>,
    ) -> (Vec<FloatBand>, Vec<tilo_ui_base::text_render::RowBands>) {
        let count = self.blocks.len();
        let mut tops = Vec::with_capacity(count);
        let mut heights = Vec::with_capacity(count);
        let mut bands = Vec::with_capacity(count);
        let mut active: Vec<FloatBand> = Vec::new();
        let mut floats: Vec<FloatBand> = Vec::new();
        let mut measured = false;
        let mut total = 0.0_f32;
        for index in 0..count {
            let Some(stack_box) = self.stack_boxes.get(index).copied() else {
                continue;
            };
            let mut top = total + stack_box.margin_top;
            // A picture whose bottom stands above this block narrows nothing here.
            active.retain(|float| float.bottom > top + 0.01);
            // A block whose rows cannot narrow (a table, a picture, an embed) does not run
            // beside a picture: it starts below it instead of painting under it.
            let flows = self.blocks.get(index).is_some_and(flows_beside_picture);
            if !flows
                && let Some(bottom) = active.iter().map(|float| float.bottom).fold(
                    None,
                    |lowest: Option<f32>, bottom| {
                        Some(lowest.map_or(bottom, |lowest| lowest.max(bottom)))
                    },
                )
            {
                top = top.max(bottom);
            }
            let text_top = top
                + self
                    .blocks
                    .get(index)
                    .map_or(0.0, |block| block.line.text_top_inset());
            let band = given
                .and_then(|bands| bands.get(index).cloned())
                .unwrap_or_else(|| bands_beside(&active, text_top));
            let mut content = None;
            if let Some(block) = self.blocks.get_mut(index) {
                let role = block.kind.text_role();
                if block.line.inner().text_role() != role {
                    block.line.set_text_role(role);
                }
                block.line.set_size(block.kind.font_size() * font_scale);
                block.line.set_row_bands(band.clone());
                let known = block.line.stacked_height(width, &band);
                content = Some(match (known, text_renderer.as_deref_mut()) {
                    (Some(height), _) => height,
                    (None, Some(text_renderer)) => {
                        #[cfg(test)]
                        {
                            self.stack_measures = self.stack_measures.saturating_add(1);
                        }
                        block.line.measure_stacked(width, text_renderer)
                    }
                    // No renderer to measure with: the line keeps the tallest height it measured
                    // at any width, so a restack the host solves without measuring cannot clip a
                    // line it cannot measure here. A line never measured counts as empty.
                    (None, None) => block.line.tallest_height().unwrap_or(0.0),
                });
            }
            let content = content.unwrap_or(0.0);
            let picture = pictures.get(index).copied().flatten();
            // A picture floating at an edge stands beside the rows after it rather than between
            // them: its block leaves the flow where it stands.
            let height = match picture {
                Some(_) => 0.0,
                None => stack_box.fixed.unwrap_or(content).max(stack_box.min),
            };
            measured |= stack_box.fixed.is_none();
            if let Some(picture) = picture {
                let band = FloatBand {
                    index,
                    float: picture,
                    top,
                    bottom: top + picture.height,
                };
                active.push(band);
                floats.push(band);
            }
            tops.push(top);
            heights.push(height);
            bands.push(band);
            total = top + height;
        }
        self.stack.tops.clone_from(&tops);
        self.stack.heights.clone_from(&heights);
        self.stack.measured = measured;
        // A picture standing past the last block still takes its room in the document.
        self.stack.total = floats
            .iter()
            .fold(total, |total, float| total.max(float.bottom));
        (floats, bands)
    }

    /// The picture floating beside each block, if any.
    fn floating_pictures(&self, width: f32) -> Vec<Option<FloatingPicture>> {
        // A view that does not wrap its lines has no rows to run beside a picture.
        if !self.wrap_lines {
            return vec![None; self.blocks.len()];
        }
        let pad = tilo_ui_base::num::f32_of_f64(self.text_pad);
        let column = (width - 2.0 * pad).max(1.0);
        let max_height = self.viewport_height.map(|height| {
            tilo_ui_base::num::f32_of_f64((height * IMAGE_VIEWPORT_FRACTION).round())
        });
        self.blocks
            .iter()
            .map(|block| self.floating_picture(block, column, max_height))
            .collect()
    }

    /// The picture `block` writes, when it is one set against an edge for the text to run down
    /// beside it: the share of the column it takes, the height its aspect gives it there, and how
    /// far the text stands from it.
    fn floating_picture(
        &self,
        block: &Block,
        column: f32,
        max_height: Option<f32>,
    ) -> Option<FloatingPicture> {
        let image = self.image_attachments.get(&block.id)?;
        // A picture being described shows its source where it is written.
        if image.editing || !matches!(block.kind, BlockKind::Paragraph) {
            return None;
        }
        let (_, destination, sized, set) = picture_of(&image.source)?;
        // The side the text wraps down is what lets it run beside the picture: a picture stood
        // free of the text without a side takes the column, nothing flowing around it.
        let side = set.wrap?;
        let scale = tilo_ui_base::num::f32_of_f64(self.text_scale);
        let mut width = sized
            .map(|pixels| tilo_ui_base::num::f32_of_u32(pixels) * scale)
            .unwrap_or(column * FLOAT_PICTURE_SHARE)
            .min(column * FLOAT_PICTURE_MAX_SHARE)
            .max(1.0);
        let aspect = self
            .image_dimensions
            .get(destination)
            .map_or(1.0, |&(w, h)| {
                tilo_ui_base::num::f32_of_u32(h.max(1)) / tilo_ui_base::num::f32_of_u32(w.max(1))
            });
        let mut height = if self.image_dimensions.contains_key(destination) {
            width * aspect
        } else {
            // An unmeasured picture takes the height a preview assumes for it.
            220.0 * scale
        };
        if let Some(max) = max_height
            && height > max
            && height > 0.0
        {
            // A picture never taller than its share of the viewport, its aspect kept.
            let shrink = max / height;
            width = (width * shrink).max(1.0);
            height = max;
        }
        Some(FloatingPicture {
            side,
            width,
            height: height.max(1.0),
            gap: FLOAT_GAP_PX * scale,
        })
    }

    /// Place the pages the blocks fall on, when a view asked for paper: a block that would run
    /// past the sheet's writing starts the next one, and the stack makes room for the margins
    /// and the gap between the two sheets. A block taller than a sheet overflows it, the way a
    /// first thing on a page never moves; a picture moves to the next page with the block it is
    /// written in.
    ///
    /// Returns the bands the moved blocks' rows stand in, and the pictures where the pages put
    /// them.
    fn place_pages(
        &mut self,
        width: f32,
        floats: &[FloatBand],
    ) -> (Vec<tilo_ui_base::text_render::RowBands>, Vec<FloatBand>) {
        self.stack.pages = PageGrid::default();
        let Some(spec) = self.pages.clone() else {
            let shifted = self.stack.tops.clone();
            self.stack.total = floats
                .iter()
                .fold(self.stack.total, |total, float| total.max(float.bottom));
            return (self.bands_beside(floats, &shifted), floats.to_vec());
        };
        let (paper_width, paper_height) = spec.paper.size();
        // The paper is drawn at the scale that makes its writing as wide as the stack: the text
        // keeps the width it was measured at, and the margins stand outside it.
        let writing = (paper_width - spec.margin_left - spec.margin_right).max(1.0);
        let scale = width / (writing * PIXELS_PER_POINT);
        let margin = spec.margin_top * PIXELS_PER_POINT * scale;
        let bottom = spec.margin_bottom * PIXELS_PER_POINT * scale;
        let content = (paper_height - spec.margin_top - spec.margin_bottom).max(1.0)
            * PIXELS_PER_POINT
            * scale;
        let gap = PAGE_GAP_PX * scale;
        let trim = margin + bottom + gap;
        let natural = std::mem::take(&mut self.stack.tops);
        let mut shifted = Vec::with_capacity(natural.len());
        let mut shifts = Vec::with_capacity(natural.len());
        let mut pages = vec![margin];
        let mut page_start = margin;
        let mut shift = margin;
        for (index, (top, height)) in natural.iter().zip(&self.stack.heights).enumerate() {
            let at = top + shift;
            // A picture asks for the room it takes beside the rows, so one that does not fit
            // opens the next page rather than hanging over the break.
            let need = floats
                .iter()
                .find(|float| float.index == index)
                .map_or(*height, FloatBand::height);
            if at > page_start + 0.01 && at + need > page_start + content {
                shift += (page_start + content - at) + trim;
                page_start += content + trim;
                pages.push(page_start);
            }
            shifts.push(shift);
            shifted.push(top + shift);
        }
        self.stack.tops.clone_from(&shifted);
        self.stack.total = self
            .stack
            .tops
            .last()
            .zip(self.stack.heights.last())
            .map_or(0.0, |(top, height)| top + height)
            .max(page_start + content + bottom);
        self.stack.pages = PageGrid {
            pages,
            sheet: paper_height * PIXELS_PER_POINT * scale,
            margin_top: margin,
            margin_bottom: bottom,
            margin_left: spec.margin_left * PIXELS_PER_POINT * scale,
            margin_right: spec.margin_right * PIXELS_PER_POINT * scale,
            scale,
        };
        let placed: Vec<FloatBand> = floats
            .iter()
            .map(|float| {
                let shift = shifts.get(float.index).copied().unwrap_or(0.0);
                FloatBand {
                    top: float.top + shift,
                    bottom: float.bottom + shift,
                    ..*float
                }
            })
            .collect();
        // A picture standing past the last block still takes its room in the document.
        self.stack.total = placed
            .iter()
            .fold(self.stack.total, |total, float| total.max(float.bottom));
        let bands = self.bands_beside(&placed, &shifted);
        (bands, placed)
    }

    /// The bands each block's rows stand in beside `floats`, whose rects are in the same space as
    /// `tops`: a block below a picture's top and above its bottom narrows by the picture and the
    /// gap that follows it.
    fn bands_beside(
        &self,
        floats: &[FloatBand],
        tops: &[f32],
    ) -> Vec<tilo_ui_base::text_render::RowBands> {
        // A picture beside rows ends with the page it stands on: the rows of another page are
        // not beside it, however tall it is.
        let page_writing = (!self.stack.pages.pages.is_empty()).then(|| {
            (self.stack.pages.sheet - self.stack.pages.margin_top - self.stack.pages.margin_bottom)
                .max(0.0)
        });
        let mut beside: Vec<Vec<tilo_ui_base::text_render::RowBand>> = vec![Vec::new(); tops.len()];
        for float in floats {
            let bottom = page_writing.map_or(float.bottom, |content| {
                let start = self
                    .stack
                    .pages
                    .pages
                    .iter()
                    .copied()
                    .rfind(|start| *start <= float.top + 0.01)
                    .unwrap_or(0.0);
                float.bottom.min(start + content)
            });
            for (index, &top) in tops.iter().enumerate().skip(float.index.saturating_add(1)) {
                if top + 0.01 < float.top || bottom <= top + 0.01 {
                    continue;
                }
                let inset = self
                    .blocks
                    .get(index)
                    .map_or(0.0, |block| block.line.text_top_inset());
                let until = bottom - (top + inset);
                let reach = float.float.width + float.float.gap;
                let (left, right) = match float.float.side {
                    PictureWrap::Left => (reach, 0.0),
                    PictureWrap::Right => (0.0, reach),
                };
                if let Some(slot) = beside.get_mut(index) {
                    slot.push(tilo_ui_base::text_render::RowBand::new(until, left, right));
                }
            }
        }
        beside
            .into_iter()
            .map(tilo_ui_base::text_render::RowBands::new)
            .collect()
    }

    /// Tell the view how many sheets the document fills, when that changed: a status bar reads
    /// it as "Page N of M". One continuous page (no paper asked for) is none.
    fn publish_page_count(&mut self) {
        let pages = if self.pages.is_some() {
            i64::try_from(self.stack.pages.pages.len())
                .unwrap_or(i64::MAX)
                .max(1)
        } else {
            0
        };
        if self.published_page_count == Some(pages) {
            return;
        }
        self.published_page_count = Some(pages);
        if let Some(event) = &self.page_count_event {
            event.fire(Some(tilo_ui_base::component::Value::Int(pages)));
        }
    }

    /// Tell the view which sheet the caret stands on, or the sheet the view's top shows where the
    /// document has no caret, each time that changes: a status band reads the "N" in "Page N of M".
    /// One continuous page is none, as the count is.
    ///
    /// `view_top` is the top of what the host shows, when the frame drawing it asks.
    fn publish_page_shown(&mut self, view_top: Option<f32>) {
        let Some(page) = self.page_shown(view_top) else {
            return;
        };
        if self.published_page_shown == Some(page) {
            return;
        }
        self.published_page_shown = Some(page);
        if let Some(event) = &self.page_shown_event {
            event.fire(Some(tilo_ui_base::component::Value::Int(page)));
        }
    }

    /// The sheet the caret stands on, in its stack's coordinates, or the one the view's top shows
    /// with no caret: one-based, zero when the document writes on one continuous page, and
    /// nothing while a papered document is not laid out yet.
    fn page_shown(&self, view_top: Option<f32>) -> Option<i64> {
        if self.pages.is_none() {
            return Some(0);
        }
        if self.stack.pages.pages.is_empty() {
            return None;
        }
        let caret = self
            .document_caret_rect()
            .map(|caret| tilo_ui_base::num::f32_of_f64(caret.y0 - self.rect.y0));
        let y = caret
            .or(view_top)
            .or_else(|| {
                self.focused
                    .and_then(|index| self.stack.tops.get(index).copied())
            })
            .unwrap_or(0.0);
        let page = self
            .stack
            .pages
            .pages
            .iter()
            .filter(|start| **start <= y + 0.01)
            .count();
        Some(i64::try_from(page).unwrap_or(i64::MAX).max(1))
    }

    /// Each block's rectangle from the last stack, rounded exactly as Taffy
    /// would have rounded one child node per block: the location relative to
    /// the editor, and the height between the rounded absolute edges.
    fn stacked_block_rects(&self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) -> Vec<Rect> {
        let Some(content) = self.content_node else {
            return Vec::new();
        };
        let Ok(content_layout) = taffy.layout(content) else {
            return Vec::new();
        };
        let rounding = !std::ptr::eq(content_layout, taffy.unrounded_layout(content));
        let mut path = vec![node];
        while let Some(parent) = path.last().and_then(|&child| taffy.parent(child)) {
            path.push(parent);
        }
        let absolute_top = path.iter().rev().fold(0.0_f32, |top, &ancestor| {
            top + taffy.unrounded_layout(ancestor).location.y
        });
        let x0 = origin.x + f64::from(content_layout.location.x);
        let width = f64::from(content_layout.size.width);
        // Round the whole stack's edges, not each block's top and height on their own:
        // `absolute_top + top + height` and `absolute_top + (top + height)` differ in the last f32
        // bit, so two contiguous blocks could round their shared edge apart by a pixel and split
        // what paints as one block. A block with no margin above it takes the edge the block before
        // it ended on.
        let mut rects = Vec::with_capacity(self.stack.tops.len());
        let mut shared_top: Option<f32> = None;
        for (index, (&top, &height)) in self.stack.tops.iter().zip(&self.stack.heights).enumerate()
        {
            let (top, height) = if rounding {
                let edge = absolute_top + top;
                let rounded_top = shared_top.take().unwrap_or_else(|| top.round());
                let rounded_height = (edge + height).round() - edge.round();
                let butt_joint = self
                    .stack_boxes
                    .get(index.saturating_add(1))
                    .is_some_and(|next| next.margin_top == 0.0);
                if butt_joint {
                    shared_top = Some(rounded_top + rounded_height);
                }
                (rounded_top, rounded_height)
            } else {
                (top, height)
            };
            let y0 = origin.y + f64::from(top);
            rects.push(Rect::new(x0, y0, x0 + width, y0 + f64::from(height)));
        }
        rects
    }
}

impl tilo_ui_base::widget::TextFits for BlockEditor {
    /// A block's box is the height its text measured at the width it is applied at, so a box
    /// that cannot hold its text means the stack gave the line another width's height: rows
    /// laid out and never painted.
    fn cut_text(&mut self, text: &mut TextRenderer) -> Option<tilo_ui_base::widget::CutText> {
        self.blocks
            .iter_mut()
            .find_map(|block| tilo_ui_base::widget::TextFits::cut_text(&mut block.line, text))
    }
}

impl ui::widget::find_bar::Findable for BlockEditor {
    fn find(
        &mut self,
        query: &str,
        options: ui::widget::find_bar::FindOptions,
    ) -> Vec<ui::widget::find_bar::FindMatch> {
        self.window_find = !query.is_empty();
        self.find_matches = self.find_ranges(query, options);
        self.find_revision = ui::widget::find_bar::Findable::content_revision(self);
        self.find_active = None;
        self.dirty = true;
        // One span per match in the document's own reading order: the
        // offset of its block's text, as if the blocks were one text with a
        // line break between each two.
        let mut offsets = Vec::with_capacity(self.blocks.len());
        let mut at = 0usize;
        for block in &self.blocks {
            offsets.push(at);
            at = at.saturating_add(block.text().len()).saturating_add(1);
        }
        self.find_matches
            .iter()
            .map(|found| {
                let base = offsets.get(found.block).copied().unwrap_or(0);
                ui::widget::find_bar::FindMatch::new(
                    base.saturating_add(found.start),
                    base.saturating_add(found.end),
                )
            })
            .collect()
    }

    fn reveal(&mut self, index: usize) {
        if index < self.find_matches.len() {
            self.find_active = Some(index);
            self.find_reveal = true;
            self.dirty = true;
        }
    }

    fn mark_current(&mut self, index: usize) {
        if index < self.find_matches.len() {
            self.find_active = Some(index);
            self.dirty = true;
        }
    }

    fn clear_find(&mut self) {
        if !self.window_find {
            return;
        }
        self.window_find = false;
        self.find_reveal = false;
        self.find_active = None;
        self.find_matches.clear();
        self.dirty = true;
    }

    fn supports_replace(&self) -> bool {
        self.replace_enabled && !self.read_only
    }

    fn replaces_later(&self) -> bool {
        true
    }

    fn replace(&mut self, index: usize, with: &str) -> bool {
        if !self.can_find_replace(with) {
            return false;
        }
        let Some(found) = self.find_matches.get(index).copied() else {
            return false;
        };
        let Some(block) = self.blocks.get(found.block) else {
            return false;
        };
        self.find_replace = Some(FindReplace::One(
            FindReplaceTarget {
                block: block.content(),
                start_byte: found.start,
                end_byte: found.end,
            },
            with.to_owned(),
        ));
        self.dirty = true;
        true
    }

    fn replace_all(&mut self, with: &str) -> usize {
        let count = self.find_matches.len();
        // The canonical action refuses more matches or more text than this.
        let within_budget = count <= 10_000
            && with
                .chars()
                .count()
                .checked_mul(count)
                .is_some_and(|total| total <= 1_000_000);
        if count == 0 || !within_budget || !self.can_find_replace(with) {
            return 0;
        }
        self.find_replace = Some(FindReplace::All(FindReplaceBatch {
            blocks: self.blocks.iter().map(Block::content).collect(),
            matches: self
                .find_matches
                .iter()
                .map(|found| (found.block, found.start..found.end))
                .collect(),
            replacement: with.to_owned(),
        }));
        self.dirty = true;
        count
    }

    fn content_revision(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.blocks.len().hash(&mut hasher);
        for block in &self.blocks {
            block.text().hash(&mut hasher);
        }
        hasher.finish()
    }
}

impl Widget for BlockEditor {
    tilo_ui_base::provides!(
        dyn tilo_ui_base::presence::capability::PublishesPresence,
        dyn ui::widget::find_bar::Findable,
        dyn tilo_ui_base::widget::TextFits
    );

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    /// What a scroll around the page keeps in view while the editor holds the keyboard: the
    /// block the caret is in, never the whole document.
    fn focus_reveal_context(&self) -> Option<Rect> {
        self.focused.and_then(|at| self.block_paint_rect(at))
    }

    /// The editor's popovers, in the window's top layer — unless its owner
    /// painted them itself this frame, inside its own scroll and clip.
    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        for child in self.children_mut() {
            child.draw_overlay(&mut tilo_ui_base::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ));
        }
        if !self.popovers_painted {
            self.paint_popovers(scene, transform, text_renderer, theme);
        }
    }

    fn settle(&mut self, edits: &mut tilo_ui_base::widget::Edits<'_>, path: &ObjId) {
        self.settle_typing();
        for child in self.children_mut() {
            child.settle(edits, path);
        }
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        let (state, _) = tilo_ui_base::doc::document_ref(state, path);
        self.retire_finished_handle_fade();
        self.settle_caret_suggestion_at(tilo_ui_base::motion::frame_now());
        self.refresh_image_attachments();
        let Some(list) = self.blocks_list.clone() else {
            return;
        };

        // The owner dispatches each edit before this frame's sync; here the
        // editor only binds fresh text objects and adopts structural changes.
        let doc_len = state.length(&list);
        if self.canonical_existing && doc_len == 0 {
            if !self.canonical_empty {
                self.rebuild_from_doc(state, &list, 0);
                self.canonical_empty = true;
            }
            return;
        }
        self.canonical_empty = false;
        if doc_len != self.blocks.len() {
            self.rebuild_from_doc(state, &list, doc_len);
            return;
        }
        let drifted = (0..doc_len).any(|i| {
            let Some(block) = self.blocks.get(i) else {
                return true;
            };
            let Some(map) = list_map(state, &list, i) else {
                return true;
            };
            let id = read_block_id(state, &map);
            let kind = read_block_kind(state, &list, i);
            let text = doc_text_obj(state, &list, i)
                .and_then(|text| state.text(&text).ok())
                .unwrap_or_default();
            id.as_deref() != Some(block.id.as_str())
                || kind != kind_to_str(&block.kind)
                || !read_nesting(state, &map).is_ok_and(|depth| depth == block.nesting)
                || !read_code_group(state, &map).is_ok_and(|group| group == block.code_group)
                || text != block.text()
        });
        if drifted {
            self.rebuild_from_doc(state, &list, doc_len);
            return;
        }
        for (i, block) in self.blocks.iter_mut().enumerate() {
            block.id = read_block_id_at(state, &list, i);
            if block.line.bound_obj().is_none()
                && let Some(text) = doc_text_obj(state, &list, i)
            {
                block.line.bind_text(text);
            }
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        reason = "the five-pass widget contract builds the editor's layout nodes in one pass with finite pixel dimensions"
    )]
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let unit;
        let theme = if self.content_sized {
            unit = theme.at_unit_text_scale();
            &unit
        } else {
            theme
        };
        self.text_scale = f64::from(theme.text_scale);
        self.handle = HandleMetrics::from_tokens(&theme.tokens.spacing, &theme.tokens.metrics);
        if self.flush {
            for block in &mut self.blocks {
                block.line.set_flush();
            }
        }
        self.prepare_blocks(theme);
        // One measured leaf stands for the whole block stack. The editor
        // places its blocks itself from per-line cached heights, so an edit
        // re-measures only the lines it touched and the layout tree does not
        // grow with the document.
        let content = taffy.leaf_node(Style {
            size: Size {
                width: Dimension::percent(1.0),
                height: Dimension::auto(),
            },
            flex_shrink: 0.0,
            ..Default::default()
        });
        self.stack_leaf.editor = std::ptr::from_mut(self);
        let stack_leaf: &mut dyn Widget = self.stack_leaf.as_mut();
        node_map.insert(content, std::ptr::from_mut(stack_leaf));
        self.content_node = Some(content);
        let mut layout_children = vec![content];
        for block in &self.blocks {
            if let Some(image) = self.image_attachments.get_mut(&block.id) {
                let button_node = image.button_mut().build_layout(taffy, theme, node_map);
                let mut style = taffy.style(button_node).cloned().unwrap_or_default();
                style.position = taffy::Position::Absolute;
                let _ = taffy.set_style(button_node, style);
                image.node = Some(button_node);
                image.node_editing = image.editing;
                layout_children.push(button_node);
            }
        }
        let node = taffy.widget_node(self.own_style(theme), &layout_children, node_map, self);
        self.layout_node = Some(node);
        node
    }

    #[expect(
        clippy::too_many_lines,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        reason = "the five-pass widget contract applies one index-aligned layout projection with finite pixel dimensions"
    )]
    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.table_relayout = false;
        self.settle_restack();
        let new_origin = Point::new(self.rect.x0, self.rect.y0);
        if let Some(content) = self.content_node {
            let width = taffy.unrounded_layout(content).size.width;
            if self.stack.tops.len() != self.blocks.len()
                || self.stack.width.map(f32::to_bits) != Some(width.to_bits())
            {
                self.stack_blocks(width, None);
            }
        }
        let block_rects = self.stacked_block_rects(taffy, node, new_origin);
        self.formula_preview_rects = vec![None; self.blocks.len()];
        self.table_preview_rects = vec![None; self.blocks.len()];
        self.image_preview_rects = vec![None; self.blocks.len()];
        self.formula_chrome = vec![None; self.blocks.len()];
        self.transclusion_rects = vec![None; self.blocks.len()];
        let is_formula_start = compute_is_formula_start(&self.blocks);
        let is_formula_end = compute_is_formula_end(&self.blocks);
        let code_headers: Vec<f64> = (0..self.blocks.len())
            .map(|index| code_header_height(&self.blocks, index, self.text_scale))
            .collect();
        let floats = self.stack.floats.clone();
        for (index, (b, block_rect)) in self.blocks.iter_mut().zip(block_rects).enumerate() {
            // A picture floating at an edge stands beside the rows after it rather than between
            // them: it takes the place the stack gave it, and the rows run down past it.
            if let Some(float) = floats.iter().find(|float| float.index == index).copied() {
                let pad = b.line.text_inset(&self.layout_theme);
                let picture = f64::from(float.float.width);
                let (x0, x1) = match float.float.side {
                    PictureWrap::Left => {
                        let x0 = block_rect.x0 + pad;
                        (x0, x0 + picture)
                    }
                    PictureWrap::Right => {
                        let x1 = block_rect.x1 - pad;
                        (x1 - picture, x1)
                    }
                };
                let rect = Rect::new(
                    x0,
                    block_rect.y0,
                    x1,
                    block_rect.y0 + f64::from(float.height()),
                );
                b.line.apply_layout_external(rect);
                if let Some(slot) = self.image_preview_rects.get_mut(index) {
                    *slot = Some(rect);
                }
                if let Some(image) = self.image_attachments.get_mut(&b.id) {
                    let width = 136.0 * self.text_scale;
                    let top = rect.y0 + 8.0 * self.text_scale;
                    image.button_mut().apply_layout_external(Rect::new(
                        (x1 - width - 8.0 * self.text_scale).max(rect.x0),
                        top,
                        x1 - 8.0 * self.text_scale,
                        (top + 32.0 * self.text_scale).min(rect.y1),
                    ));
                }
                continue;
            }
            b.line.apply_layout_external(block_rect);
            let pad = b.line.text_inset(&self.layout_theme);
            // Shift prefixed kinds' text rect right of a reserved gutter
            // so the prefix glyph doesn't overlap editable text.
            let gutter = prefix_gutter_for(&b.kind) * self.text_scale;
            let indent_px =
                f64::from(LIST_INDENT_STEP_PX) * f64::from(b.indent()) * self.text_scale;
            // A formula's source line does not wrap, so it has no document
            // inset of its own; move it in by that inset so its card and
            // source start where a wrapping code block's do.
            let edge_px = if self.wrap_lines && formula_descriptor(&b.kind).is_some() {
                (ui::widget::document_line::TEXT_PAD_X - pad).max(0.0)
            } else {
                0.0
            };
            let original = b.line.get_rect();
            let original = Rect::new(
                original.x0 + indent_px + edge_px,
                original.y0,
                original.x1,
                original.y1,
            );
            if let BlockKind::Table { visual } = b.kind {
                let source_bottom = if visual {
                    original.y0
                } else {
                    (original.y0 + f64::from(b.line.table_source_height())).min(original.y1)
                };
                if let Some(slot) = self.table_preview_rects.get_mut(index) {
                    *slot = Some(Rect::new(
                        original.x0 + pad,
                        source_bottom
                            + f64::from(table_toolbar_height(
                                original.width() as f32,
                                self.text_scale as f32,
                            )),
                        original.x1 - pad,
                        original.y1,
                    ));
                }
                b.line.apply_layout_external(Rect::new(
                    original.x0,
                    original.y0,
                    original.x1,
                    source_bottom,
                ));
                continue;
            }
            if let Some(target) = transclusion_target(b)
                && let Some(slot) = self.transclusion_rects.get_mut(index)
            {
                *slot = Some((
                    Rect::new(
                        original.x0 + pad,
                        original.y0,
                        original.x1 - pad,
                        original.y1,
                    ),
                    target,
                ));
            }
            if let Some(image) = self.image_attachments.get_mut(&b.id) {
                // The size the picture's source takes at the width this block is applied at,
                // not the one it was last measured at: a host measures lines at widths it never
                // applies, and a source measured at one of those would place the picture inside
                // itself.
                let source_bottom = (original.y0
                    + f64::from(b.line.image_source_height_at(original.width())))
                .min(original.y1);
                if let Some(slot) = self.image_preview_rects.get_mut(index) {
                    *slot = Some(Rect::new(
                        original.x0 + pad,
                        source_bottom
                            + if image.editing {
                                6.0 * self.text_scale
                            } else {
                                0.0
                            },
                        original.x1 - pad,
                        original.y1,
                    ));
                }
                b.line.apply_layout_external(Rect::new(
                    original.x0,
                    original.y0,
                    original.x1,
                    source_bottom,
                ));
                let width = if image.editing { 88.0 } else { 136.0 } * self.text_scale;
                let preview = self
                    .image_preview_rects
                    .get(index)
                    .and_then(|rect| *rect)
                    .unwrap_or(original);
                let right = if image.editing {
                    original.x1
                } else {
                    standalone_markdown_image(&image.source)
                        .and_then(|(_, destination)| self.image_dimensions.get(destination))
                        .map_or(preview.x1, |dimensions| {
                            fitted_image_rect(preview, *dimensions).x1
                        })
                };
                image.button_mut().apply_layout_external(Rect::new(
                    (right - width - 8.0 * self.text_scale).max(original.x0),
                    source_bottom + 8.0 * self.text_scale,
                    right - 8.0 * self.text_scale,
                    source_bottom + 40.0 * self.text_scale,
                ));
                continue;
            }
            let descriptor = formula_descriptor(&b.kind);
            let starts_formula = is_formula_start.get(index).copied().unwrap_or(false);
            let ends_formula = is_formula_end.get(index).copied().unwrap_or(false);
            let source_top = if starts_formula {
                (original.y0 + FORMULA_HEADER_HEIGHT).min(original.y1)
            } else {
                original.y0 + code_headers[index]
            };
            let source_bottom = if descriptor
                .is_some_and(|value| value.mode == tilo_ui_math::FormulaMode::Visual)
            {
                source_top
            } else if ends_formula {
                (source_top + FORMULA_SOURCE_HEIGHT).min(original.y1)
            } else {
                original.y1
            };
            if ends_formula {
                let mode = descriptor.map_or(tilo_ui_math::FormulaMode::Source, |value| value.mode);
                let preview = Rect::new(
                    original.x0 + pad + 12.0,
                    (if mode == tilo_ui_math::FormulaMode::Source {
                        source_bottom + FORMULA_PREVIEW_GAP
                    } else {
                        source_top + 2.0
                    })
                    .min(original.y1),
                    original.x1 - 8.0,
                    (original.y1 - 6.0).max(source_bottom + FORMULA_PREVIEW_GAP),
                );
                if let Some(slot) = self.formula_preview_rects.get_mut(index) {
                    *slot = Some(preview);
                }
            }
            if gutter > 0.0
                || indent_px > 0.0
                || starts_formula
                || descriptor.is_some_and(|value| value.mode == tilo_ui_math::FormulaMode::Visual)
                || ends_formula
            {
                let shifted =
                    Rect::new(original.x0 + gutter, source_top, original.x1, source_bottom);
                // The line paints in the box past its gutter and indent, while its text wraps to
                // the whole column the stack measured: tell it the width it is measured at, so
                // its rows are read against the column they are drawn in.
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "the editor's content width is a bounded on-screen size"
                )]
                let measured_width = block_rect.width() as f32;
                b.line
                    .apply_layout_external_measured(shifted, measured_width);
            }
        }
        self.build_formula_chrome_rects();
    }

    #[expect(
        clippy::too_many_lines,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "one cohesive paint pass uses aligned caches and bounded viewport arithmetic"
    )]
    fn draw(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        // A view that sets the words' ink (a slide's text box on its own ground) paints them in
        // it; the theme's text ink is what everything else reads.
        let recoloured = self.ink.map(|ink| {
            let mut recoloured = theme.clone();
            let dim = ink.with_alpha_factor(0.68);
            recoloured.text_primary = ink;
            recoloured.text_dim = dim;
            recoloured.tokens.colors.text_primary = ink;
            recoloured.tokens.colors.text_dim = dim;
            // The view owns the ground behind this editor (e.g. a slide's accent or deep fill),
            // so `secondary_ink()` must step against the ink's own contrast polarity rather than
            // the window's light/dark chrome.
            let ground = if tilo_ui_base::a11y::relative_luminance(ink) > 0.5 {
                vello::peniko::Color::from_rgb8(0, 0, 0)
            } else {
                vello::peniko::Color::from_rgb8(255, 255, 255)
            };
            recoloured.tokens.colors.surfaces.base = ground;
            recoloured.tokens.colors.surfaces.content = ground;
            recoloured.tokens.colors.surfaces.raised = ground;
            recoloured
        });
        let theme = recoloured.as_ref().unwrap_or(theme);
        let fallback_presence = tilo_ui_base::presence::PresenceCtx::default();
        let presence = env.presence.unwrap_or(&fallback_presence);
        #[cfg(test)]
        let setup_probe = tilo_ui_controls::frame_probe::span("block_setup");
        self.paint_references(theme);
        self.popovers_painted = false;
        if self.is_focused && !self.read_only {
            let roster = tilo_ui_controls::widget::mention_picker::merged_roster(
                presence,
                &self.mention_extra,
            );
            if roster != self.mention_roster {
                self.mention_roster = roster;
                self.follow_mention_caret();
            }
            if let Some(viewport) = env.viewport {
                self.overlay_viewport = Some(viewport);
            }
        }
        let incoming = std::mem::take(scene);
        // A selection, in one block or across several, is painted by each
        // block it covers in its own line: a drag that extends it repaints
        // the rows it changed (below), not the editor.
        let track_paragraphs = !self.blocks.is_empty()
            && !self.has_open_popup()
            && self.block_drag.is_none()
            && self.retained_block_selection.is_none()
            && self
                .blocks
                .iter()
                .all(|block| damages_where_it_paints(&block.kind));
        let mut paragraph_parts = Vec::new();
        let mut paragraph_scene = Scene::new();
        self.line_overhang.clear();
        self.table_focus_paint.clear();
        let unit;
        let theme = if self.content_sized {
            unit = theme.at_unit_text_scale();
            &unit
        } else {
            theme
        };
        self.refresh_image_dimensions();
        let single_block = self.blocks.len() == 1;
        let aligns: Vec<Option<tilo_ui_base::richtext::TextAlign>> = self
            .blocks
            .iter()
            .map(|block| self.paragraph_look(block).align)
            .collect();
        for (at, block) in self.blocks.iter_mut().enumerate() {
            let hint = if single_block && matches!(block.kind, BlockKind::Paragraph) {
                self.empty_hint.as_str()
            } else {
                ""
            };
            if block.line.inner().placeholder() != hint {
                block.line.inner_mut().set_placeholder(hint);
            }
            let align = aligns.get(at).copied().flatten().unwrap_or(self.text_align);
            if block.line.align() != align {
                block.line.set_align(align);
            }
        }

        self.paint_pages(scene, transform, text_renderer, theme);
        self.handle_reveal.set_reduce_motion(theme.reduce_motion);
        let shown = self.handle_opacity(tilo_process_services::time::now());
        self.handle_reveal.drawn(shown);
        let handles = self.draw_block_drag_affordance(scene, transform, theme);

        let highlighted = refresh_syntax_colors(&mut self.blocks);
        #[cfg(test)]
        {
            self.highlighted_lines = self.highlighted_lines.saturating_add(highlighted);
        }
        #[cfg(not(test))]
        let _ = highlighted;

        // Precompute run geometry so a multi-line fence paints one background
        // and a formula fence paints one preview after its final source line.
        let line_rects: Vec<Rect> = self.blocks.iter().map(|b| b.line.get_rect()).collect();
        // Where the headings stand, for the damage a table of contents takes: it draws every
        // heading, so a change to any of them repaints it.
        let heading_rects: Vec<Rect> = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| matches!(block.kind, BlockKind::Heading(_)))
            .filter_map(|(index, _)| line_rects.get(index).copied())
            .collect();
        let ordinals = numbered_ordinals(&self.blocks);
        let mut run_start = 0;
        let code_runs = self
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                if !matches!(block.kind, BlockKind::CodeBlock { .. }) {
                    return None;
                }
                if index == 0 || !self.blocks[index - 1].same_code_group(block) {
                    run_start = index;
                }
                Some(run_start)
            })
            .collect::<Vec<_>>();

        let paint_rects: Vec<_> = (0..self.blocks.len())
            .map(|index| self.block_paint_rect(index))
            .collect();
        let find_spans = self.window_find_spans();
        let active_drag = self.block_drag.filter(|drag| drag.active);
        let dragged_group = active_drag.map(|drag| self.movable_group(drag.source));
        // Paint only what the host's viewport can show. The focused block and a dragged group
        // always paint: their geometry feeds the caret, IME and the drag preview even while
        // scrolled out of view. One screen of margin either side keeps the neighbours a keystroke
        // can move the caret into freshly painted, and decorations reaching past a block's own
        // rectangle whole.
        let paint_window = presence
            .viewport
            .get()
            .map(|viewport| viewport.inflate(0.0, viewport.height().max(0.0)));
        let painted: Vec<bool> = paint_rects
            .iter()
            .enumerate()
            .map(|(index, rect)| {
                paint_window.is_none_or(|window| {
                    rect.is_none_or(|rect| rect.y1 >= window.y0 && rect.y0 <= window.y1)
                }) || self.focused == Some(index)
                    || dragged_group
                        .as_ref()
                        .is_some_and(|group| group.contains(&index))
            })
            .collect();

        // A run's ground, formula preview and copy chrome are painted by its
        // first line, so only a run whose first line paints needs them: the
        // rest of the document derives nothing this frame.
        let mut formula_runs: Vec<Option<FormulaRunPreview>> = vec![None; self.blocks.len()];
        let mut formula_index = 0usize;
        while formula_index < self.blocks.len() {
            let Some(descriptor) = self
                .blocks
                .get(formula_index)
                .and_then(|b| formula_descriptor(&b.kind))
            else {
                formula_index = formula_index.saturating_add(1);
                continue;
            };
            let end = formula_run_end(&self.blocks, formula_index);
            if painted.get(formula_index).copied().unwrap_or(false) {
                let source = self
                    .blocks
                    .get(formula_index..=end)
                    .map(|run| run.iter().map(Block::text).collect::<Vec<_>>().join("\n"))
                    .unwrap_or_default();
                #[cfg(test)]
                {
                    self.formula_sources = self.formula_sources.saturating_add(1);
                }
                if let Some(slot) = formula_runs.get_mut(formula_index) {
                    *slot = Some(FormulaRunPreview {
                        end,
                        descriptor,
                        source,
                    });
                }
            }
            formula_index = end.saturating_add(1);
        }

        self.code_copy_hits.clear();
        let mut code_index = 0usize;
        while code_index < code_runs.len() {
            let Some(Some(_)) = code_runs.get(code_index) else {
                code_index = code_index.saturating_add(1);
                continue;
            };
            let mut end = code_index;
            while code_runs.get(end.saturating_add(1)) == code_runs.get(code_index) {
                end = end.saturating_add(1);
            }
            if painted.get(code_index).copied().unwrap_or(false)
                && formula_descriptor(&self.blocks[code_index].kind).is_none()
                && let Some(line) = line_rects.get(code_index)
            {
                let size = 22.0 * self.text_scale;
                let rect = Rect::new(
                    line.x1 - size - 4.0 * self.text_scale,
                    line.y0 - CODE_HEADER_HEIGHT * self.text_scale + 2.0 * self.text_scale,
                    line.x1 - 4.0 * self.text_scale,
                    line.y0 - CODE_HEADER_HEIGHT * self.text_scale + 2.0 * self.text_scale + size,
                );
                self.code_copy_hits.push((rect, code_index, end));
            }
            code_index = end.saturating_add(1);
        }

        let mut drag_offset = active_drag
            .map(|drag| self.last_mouse_pos - drag.start)
            .unwrap_or_default();
        let selected_blocks = self
            .retained_block_selection
            .as_ref()
            .and_then(|_| self.selected_block_range());
        // What each card shows, read before the blocks are painted: how what it projects reads
        // now, and the start of its own content, are the editor's, not the block's.
        let cards: Vec<Option<(String, Vec<tilo_ui_graph::rich::Run>)>> = self
            .blocks
            .iter()
            .map(|block| {
                Some(match transclusion_target(block)? {
                    Card::Page(id) => self.transclusion_previews.get(&id).map_or_else(
                        || {
                            (
                                widget_text("block-embed-missing-title"),
                                vec![tilo_ui_graph::rich::Run {
                                    text: widget_text("block-embed-missing"),
                                    reference: None,
                                }],
                            )
                        },
                        |preview| {
                            (
                                preview.title.clone(),
                                vec![tilo_ui_graph::rich::Run {
                                    text: preview.excerpt.clone(),
                                    reference: None,
                                }],
                            )
                        },
                    ),
                    Card::Record(reference) => (
                        self.reference_title(&reference, block.text()),
                        self.reference_preview(&reference)
                            .unwrap_or_default()
                            .to_vec(),
                    ),
                })
            })
            .collect();
        let x_height_em = list_marker::x_height_em(&mut self.marker_x_height, text_renderer, theme);
        // A table of contents lists the headings as they stand now, with the page each falls on
        // when the view asked for pages.
        let toc: Vec<(u8, String, Option<u32>)> = self
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                let BlockKind::Heading(level) = block.kind else {
                    return None;
                };
                let page = (!self.stack.pages.pages.is_empty()).then(|| {
                    let top = self.stack.tops.get(index).copied().unwrap_or(0.0);
                    let at = self
                        .stack
                        .pages
                        .pages
                        .iter()
                        .filter(|start| **start <= top + 0.01)
                        .count();
                    u32::try_from(at).unwrap_or(1).max(1)
                });
                Some((level, block.text().to_owned(), page))
            })
            .collect();
        let mut comment_markers: Vec<(Rect, String)> = Vec::new();
        let mut ctx = BlockDrawCtx {
            scene,
            text_renderer,
            transform,
            theme,
            presence,
            env: &env,
            line_rects: line_rects.as_slice(),
            ordinals: ordinals.as_slice(),
            table_previews: self.table_preview_rects.as_slice(),
            image_previews: self.image_preview_rects.as_slice(),
            image_attachments: &self.image_attachments,
            image_store: self.image_store.as_ref(),
            table_cells: None,
            table_source: None,
            collect_code_ground: false,
            code_ground: None,
            x_height_em,
            headings: toc.as_slice(),
            comment_markers: &mut comment_markers,
        };
        let mut formulas = FormulaDrawCtx {
            runs: formula_runs.as_slice(),
            code_runs: code_runs.as_slice(),
            chrome: self.formula_chrome.as_slice(),
            preview_rects: self.formula_preview_rects.as_slice(),
            visual_formulas: &mut self.visual_formulas,
            focus: self.visual_formula_focus,
        };

        let outside_prefix = track_paragraphs.then(|| std::mem::take(ctx.scene));
        let mut dragged_scene: Option<(Scene, Rect)> = None;
        let mut card_links: Vec<(Rect, String)> = Vec::new();
        #[cfg(test)]
        drop(setup_probe);
        #[cfg(test)]
        let blocks_probe = tilo_ui_controls::frame_probe::span("block_paint");
        for (idx, b) in self.blocks.iter_mut().enumerate() {
            if !painted[idx] {
                continue;
            }
            #[cfg(test)]
            {
                self.painted_blocks = self.painted_blocks.saturating_add(1);
            }
            let preceding = dragged_group
                .as_ref()
                .filter(|group| group.contains(&idx))
                .map(|_| std::mem::take(ctx.scene));
            if b.text().is_empty()
                && selected_blocks
                    .as_ref()
                    .is_some_and(|range| range.contains(&idx))
            {
                ctx.scene.fill(
                    vello::peniko::Fill::NonZero,
                    ctx.transform,
                    ctx.theme
                        .tokens
                        .colors
                        .intent
                        .accent_ink
                        .with_alpha_factor(0.35),
                    None,
                    &b.line.get_rect(),
                );
            }
            // A tracked line paints its caret as a part of its own, so a caret
            // that comes, goes or moves damages where it is and was, not the
            // line (focus entering an empty paragraph, an arrow key).
            let caret_apart = track_paragraphs
                && preceding.is_none()
                && !self.caret_paint_suppressed
                && always_draws_its_line(&b.kind)
                && !matches!(self.image_preview_rects.get(idx), Some(Some(_)))
                && !matches!(self.transclusion_rects.get(idx), Some(Some(_)))
                && b.line.inner().paints_shaped_caret();
            b.line.inner_mut().suppress_caret_paint(
                preceding.is_some() || self.caret_paint_suppressed || caret_apart,
            );
            b.line.inner_mut().set_chip_bounds(self.popover_bounds);
            if let Some(Some((rect, _))) = self.transclusion_rects.get(idx) {
                let (title, body) = cards.get(idx).cloned().flatten().unwrap_or_default();
                draw_embed_card(
                    &mut cards::CardPaint {
                        scene: &mut *ctx.scene,
                        transform: ctx.transform,
                        text_renderer: &mut *ctx.text_renderer,
                        theme: ctx.theme,
                    },
                    *rect,
                    &title,
                    &body,
                    &mut card_links,
                );
            } else {
                ctx.table_cells =
                    (track_paragraphs && matches!(b.kind, BlockKind::Table { .. })).then(Vec::new);
                ctx.collect_code_ground = track_paragraphs;
                // Each block is an element of its own on a page shown as
                // HTML, kept by the block's id as blocks come and go.
                let block_origin = b.line.get_rect().origin();
                let begun = tilo_ui_base::scene_parts::begin_item(
                    ctx.scene,
                    tilo_ui_base::scene_parts::item_key("ui.block", &b.id),
                    ctx.transform * Affine::translate((block_origin.x, block_origin.y)),
                );
                draw_block(b, idx, &mut ctx, &mut formulas);
                tilo_ui_base::scene_parts::end_widget(ctx.scene, begun);
                ctx.collect_code_ground = false;
                for &(start, end, current) in find_spans.get(idx).into_iter().flatten() {
                    for rect in b.line.mark_rects(ctx.theme, start..end) {
                        ui::widget::paint_find_match(
                            ctx.scene,
                            ctx.transform,
                            rect,
                            current,
                            ctx.theme,
                        );
                    }
                }
            }
            let code_ground = ctx.code_ground.take();
            b.line.inner_mut().suppress_caret_paint(false);
            if let Some(overhang) = b.line.overhang() {
                self.line_overhang.insert(b.id.clone(), overhang);
            }
            // A tracked table's ground (its frame and grid) so far; its source
            // line, cells, focused cell and controls follow apart.
            let source = ctx.table_source.take();
            let mut table_parts = ctx.table_cells.take().map(|cells| TableParts {
                source,
                ground: std::mem::take(ctx.scene),
                cells,
                focus: Scene::new(),
                controls: Scene::new(),
                controls_paint: None,
            });
            if matches!(b.kind, BlockKind::Table { visual: true })
                && let Some(Some(rect)) = self.table_preview_rects.get(idx)
            {
                let table = self.table_editors.entry(b.id.clone()).or_insert_with(|| {
                    crate::block_editor_table::DocumentTable::new(format!("table-{}", b.id))
                });
                let rows: Vec<Vec<String>> = markdown_table_data_rows(b.text())
                    .into_iter()
                    .map(|row| row.into_iter().map(decode_table_cell).collect())
                    .collect();
                table.project_cells(&rows);
                let layout =
                    markdown_table_layout(b.text(), rect.width() as f32, ctx.text_renderer, theme);
                table.project_geometry(
                    &layout.editor_rects(*rect, f64::from(theme.text_scale)),
                    ctx.text_renderer,
                    theme,
                );
                if preceding.is_none() {
                    table.draw_projected_focus(
                        &mut tilo_ui_base::DrawCtx::new(
                            ctx.scene,
                            transform,
                            ctx.text_renderer,
                            theme,
                            ctx.env.clone(),
                        ),
                        self.caret_paint_suppressed,
                    );
                    if let Some(painted) = table.projected_focus_paint() {
                        self.table_focus_paint.insert(b.id.clone(), painted);
                    }
                }
            }
            if let Some(parts) = table_parts.as_mut() {
                parts.focus = std::mem::take(ctx.scene);
            }
            if let BlockKind::Table { visual } = b.kind
                && let Some(Some(rect)) = self.table_preview_rects.get(idx)
            {
                let control = self
                    .table_mode_controls
                    .entry(b.id.clone())
                    .or_insert_with(|| TableModeControl::new(&b.id, visual));
                if control.visual != visual {
                    *control = TableModeControl::new(&b.id, visual);
                }
                let columns = (rect.width() / (100.0 * self.text_scale))
                    .floor()
                    .clamp(1.0, 3.0) as usize;
                let top = rect.y0
                    - f64::from(table_toolbar_height(
                        rect.width() as f32,
                        self.text_scale as f32,
                    ));
                for (position, button) in [
                    &mut control.button,
                    &mut control.add_row,
                    &mut control.add_column,
                ]
                .into_iter()
                .enumerate()
                {
                    let x = rect.x0 + (position % columns) as f64 * 100.0 * self.text_scale;
                    let y = top
                        + (position / columns) as f64 * 30.0 * self.text_scale
                        + 3.0 * self.text_scale;
                    button.apply_layout_external(Rect::new(
                        x,
                        y,
                        (x + 96.0 * self.text_scale).min(rect.x1),
                        y + 24.0 * self.text_scale,
                    ));
                }
                control
                    .button
                    .draw_child(ctx.scene, ctx.transform, ctx.text_renderer, theme, &env);
                if self.focused == Some(idx)
                    || Rect::new(rect.x0, top, rect.x1, rect.y1).contains(self.last_mouse_pos)
                {
                    control.add_row.draw_child(
                        ctx.scene,
                        ctx.transform,
                        ctx.text_renderer,
                        theme,
                        &env,
                    );
                    control.add_column.draw_child(
                        ctx.scene,
                        ctx.transform,
                        ctx.text_renderer,
                        theme,
                        &env,
                    );
                }
                if let Some(parts) = table_parts.as_mut() {
                    let reach = f64::from(theme.tokens.spacing.s2);
                    parts.controls_paint = [&control.button, &control.add_row, &control.add_column]
                        .into_iter()
                        .map(|button| button.get_rect().inflate(reach, reach))
                        .reduce(|all, rect| all.union(rect));
                }
            }
            if let Some(parts) = table_parts.as_mut() {
                parts.controls = std::mem::take(ctx.scene);
            }
            if let (Some(parts), Some(painted)) =
                (table_parts, paint_rects.get(idx).copied().flatten())
            {
                // The table's frame where the block paints, across the
                // editor; each cell where it is; the focused cell where it
                // is and was; the controls where they stand.
                let mut ground = vec![
                    Rect::new(self.rect.x0, painted.y0, self.rect.x1, painted.y1)
                        .union(b.line.get_rect()),
                ];
                ground.extend(self.line_overhang.get(&b.id).copied());
                ground.extend(self.drawn_overhang.get(&b.id).copied());
                if let Some(source) = parts.source {
                    let line = b.line.get_rect();
                    let mut damage = vec![line];
                    damage.extend(self.line_overhang.get(&b.id).copied());
                    damage.extend(self.drawn_overhang.get(&b.id).copied());
                    paragraph_scene.append(&source, None);
                    paragraph_parts.push(ui::widget::paint_damage::PaintPart::placed(
                        format!("{}:source", b.id),
                        line,
                        source,
                        damage,
                    ));
                }
                paragraph_scene.append(&parts.ground, None);
                paragraph_parts.push(ui::widget::paint_damage::PaintPart::placed(
                    b.id.clone(),
                    painted,
                    parts.ground,
                    ground,
                ));
                for (index, (cell, scene)) in parts.cells.into_iter().enumerate() {
                    paragraph_scene.append(&scene, None);
                    paragraph_parts.push(ui::widget::paint_damage::PaintPart::placed(
                        format!("{}:cell:{index}", b.id),
                        cell,
                        scene,
                        vec![cell],
                    ));
                }
                let focus = [
                    self.table_focus_paint.get(&b.id),
                    self.drawn_table_focus.get(&b.id),
                ]
                .into_iter()
                .flatten()
                .copied()
                .collect();
                paragraph_scene.append(&parts.focus, None);
                paragraph_parts.push(ui::widget::paint_damage::PaintPart::placed(
                    format!("{}:focus", b.id),
                    painted,
                    parts.focus,
                    focus,
                ));
                paragraph_scene.append(&parts.controls, None);
                paragraph_parts.push(ui::widget::paint_damage::PaintPart::placed(
                    format!("{}:controls", b.id),
                    painted,
                    parts.controls,
                    parts.controls_paint.into_iter().collect(),
                ));
            } else if track_paragraphs {
                if let Some((ground, scene)) = code_ground {
                    paragraph_scene.append(&scene, None);
                    paragraph_parts.push(ui::widget::paint_damage::PaintPart::placed(
                        format!("{}:ground", b.id),
                        ground,
                        scene,
                        vec![Rect::new(self.rect.x0, ground.y0, self.rect.x1, ground.y1)],
                    ));
                }
                let drawn = std::mem::take(ctx.scene);
                paragraph_scene.append(&drawn, None);
                let rect = b.line.get_rect();
                // A paragraph paints in its line; a heading, quote, list item
                // or rule also in its prefix gutter, so it damages its row of
                // the editor; a code line paints in its line over the run's
                // ground, a part of its own. Then its correction chip where
                // it is and was.
                let row = match (&b.kind, paint_rects.get(idx).copied().flatten()) {
                    (BlockKind::Paragraph | BlockKind::CodeBlock { .. }, _) | (_, None) => rect,
                    (_, Some(painted)) => {
                        Rect::new(self.rect.x0, painted.y0, self.rect.x1, painted.y1).union(rect)
                    }
                };
                // A selection running past the line's end marks its break a
                // little beyond the last glyph: its row across the editor,
                // and past it by that mark.
                let row = if b.line.selection_range().is_some() {
                    let reach = f64::from(b.kind.font_size()) * self.text_scale;
                    Rect::new(self.rect.x0, row.y0, self.rect.x1, row.y1)
                        .union(row)
                        .inflate(reach, 0.0)
                } else {
                    row
                };
                let mut damage = vec![row];
                if matches!(b.kind, BlockKind::Toc) {
                    damage.extend(heading_rects.iter().map(|rect| rect.inflate(1.0, 1.0)));
                }
                damage.extend(self.line_overhang.get(&b.id).copied());
                damage.extend(self.drawn_overhang.get(&b.id).copied());
                paragraph_parts.push(ui::widget::paint_damage::PaintPart::placed(
                    b.id.clone(),
                    rect,
                    drawn,
                    damage,
                ));
                if caret_apart {
                    let mut caret_scene = Scene::new();
                    if let Some(caret) = b.line.inner_mut().draw_caret_apart(
                        &mut caret_scene,
                        ctx.transform,
                        ctx.theme,
                    ) {
                        let damage = vec![caret.inflate(1.0, 1.0)];
                        paragraph_scene.append(&caret_scene, None);
                        paragraph_parts.push(ui::widget::paint_damage::PaintPart::placed(
                            format!("{}:caret", b.id),
                            caret,
                            caret_scene,
                            damage,
                        ));
                    }
                }
            }
            if let Some(preceding) = preceding {
                let preview = std::mem::replace(ctx.scene, preceding);
                let line_rect = b.line.get_rect();
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "bounded on-screen preview width"
                )]
                let text_width = ctx
                    .text_renderer
                    .measure(b.text(), b.kind.font_size(), Some(line_rect.width() as f32))
                    .0;
                let bounds = if let Some(Some(painted)) = paint_rects.get(idx)
                    && (*painted != line_rect
                        || matches!(b.kind, BlockKind::Quote)
                        || transclusion_target(b).is_some())
                {
                    painted.inflate(4.0, 4.0)
                } else {
                    Rect::new(
                        line_rect.x0 - 24.0,
                        line_rect.y0 - 4.0,
                        (line_rect.x0 + f64::from(text_width) + 24.0).min(line_rect.x1 + 8.0),
                        line_rect.y1 + 4.0,
                    )
                };
                ctx.scene.push_layer(
                    vello::peniko::Fill::NonZero,
                    vello::peniko::BlendMode::default(),
                    0.25,
                    ctx.transform,
                    &bounds,
                );
                ctx.scene.append(&preview, None);
                ctx.scene.pop_layer();
                if let Some((combined, combined_bounds)) = &mut dragged_scene {
                    combined.append(&preview, None);
                    *combined_bounds = combined_bounds.union(bounds);
                } else {
                    dragged_scene = Some((preview, bounds));
                }
            }
        }
        self.card_links = card_links;
        #[cfg(test)]
        drop(blocks_probe);
        #[cfg(test)]
        let suffix_probe = tilo_ui_controls::frame_probe::span("block_suffix");
        if let (Some(_), Some((preview, bounds))) = (active_drag, dragged_scene) {
            // Clamp against the actual preview, not the full-width text row:
            // short paragraphs must still follow horizontal pointer movement.
            // Preserve any existing gutter/padding overhang at drag start.
            // Forcing that decoration inside would make the text jump and pin
            // the preview until the pointer caught up with the artificial shift.
            let min = (self.rect.x0 - bounds.x0).min(0.0);
            let max = (self.rect.x1 - bounds.x1).max(0.0);
            drag_offset.x = if min <= max {
                drag_offset.x.clamp(min, max)
            } else {
                0.0
            };
            let delta = drag_offset;
            let ghost_transform = ctx.transform.pre_translate((delta.x, delta.y).into());
            let card = vello::kurbo::RoundedRect::from_rect(bounds, 6.0);
            ctx.scene.fill(
                vello::peniko::Fill::NonZero,
                ghost_transform,
                theme.tokens.colors.surfaces.raised,
                None,
                &card,
            );
            ctx.scene.stroke(
                &vello::kurbo::Stroke::new(1.0),
                ghost_transform,
                tilo_ui_base::surface::edge_on(theme.tokens.colors.surfaces.raised),
                None,
                &card,
            );
            ctx.scene.append(&preview, Some(Affine::translate(delta)));
        }

        // Compact language + copy chrome overlays the upper-right corner of
        // each fenced run, matching established editors while leaving source
        // selection and CRDT text untouched.
        if self.copied_code_feedback.as_ref().is_some_and(|(_, at)| {
            tilo_process_services::time::now()
                .saturating_duration_since(*at)
                .as_secs_f32()
                >= 2.0
        }) {
            self.copied_code_feedback = None;
            self.copied_code_start = None;
        }
        for (rect, start, _) in &self.code_copy_hits {
            let Some((line, inset, run)) = self.blocks.get(*start).map(|block| {
                (
                    block.line.get_rect(),
                    block.line.text_inset(ctx.theme),
                    block.id.clone(),
                )
            }) else {
                continue;
            };
            // Each run's chrome is a part of its own, which moves with the
            // run: a paragraph that came above it repaints it where it was
            // and is, not the editor.
            let held = track_paragraphs.then(|| std::mem::take(ctx.scene));
            let dragging_this_group = dragged_group
                .as_ref()
                .is_some_and(|group| group.contains(start));
            let chrome_transform = if dragging_this_group {
                let delta = drag_offset;
                ctx.transform.pre_translate((delta.x, delta.y).into())
            } else {
                ctx.transform
            };
            let hovered = rect.contains(self.last_mouse_pos);
            let copied = self.copied_code_feedback.as_ref().is_some_and(|(id, _)| {
                self.blocks.get(*start).is_some_and(|block| &block.id == id)
            });
            if hovered || copied {
                ctx.scene.fill(
                    vello::peniko::Fill::NonZero,
                    chrome_transform,
                    ctx.theme.tokens.colors.lift(0.25),
                    None,
                    &vello::kurbo::RoundedRect::from_rect(*rect, 4.0 * self.text_scale),
                );
            }
            draw_icon(
                ctx.scene,
                chrome_transform,
                rect.inflate(-4.0 * self.text_scale, -4.0 * self.text_scale),
                if copied { Icon::Check } else { Icon::Copy },
                ctx.theme.tokens.colors.text_dim,
                1.5 * self.text_scale,
            );
            let code_label = widget_text("block-kind-code-short");
            let language = match self.blocks.get(*start).map(|block| &block.kind) {
                Some(BlockKind::CodeBlock { lang: Some(lang) }) if !lang.is_empty() => {
                    lang.as_str()
                }
                _ => code_label.as_str(),
            };
            let left = line.x0 + inset;
            let available = (rect.x0 - left - 8.0 * self.text_scale).max(0.0);
            // Only the language: how to leave a code block is in the
            // shortcuts sheet and the header's tooltip, never permanent text.
            // The run's label, at the size of the code under it, set on the
            // copy button's centre line so the two read as one header.
            let style = ctx.theme.text(TextRole::Label);
            let language =
                ctx.text_renderer
                    .elide_to_width_style(language, available as f32, &style);
            let top = rect.center().y - f64::from(style.line_height_px()) / 2.0;
            ctx.text_renderer.draw_style(
                ctx.scene,
                &language,
                ctx.theme.tokens.colors.text_dim,
                chrome_transform * Affine::translate((left, top)),
                None,
                &style,
            );
            if let Some(held) = held {
                let chrome = std::mem::replace(ctx.scene, held);
                paragraph_scene.append(&chrome, None);
                let reach = 2.0 * self.text_scale;
                paragraph_parts.push(ui::widget::paint_damage::PaintPart::placed(
                    format!("{run}:chrome"),
                    *rect,
                    chrome,
                    vec![Rect::new(line.x0, rect.y0, rect.x1, rect.y1).inflate(reach, reach)],
                ));
            }
        }

        let document_selections = self.resolve_document_selections(presence);
        for (i, b) in self.blocks.iter().enumerate() {
            if painted[i] {
                self.draw_block_presence(i, b, &document_selections, &mut ctx);
            }
        }
        for (index, block) in self.blocks.iter().enumerate() {
            if !painted[index] {
                continue;
            }
            if let Some(image) = self.image_attachments.get_mut(&block.id) {
                let hovered = self
                    .image_preview_rects
                    .get(index)
                    .and_then(|rect| *rect)
                    .is_some_and(|rect| rect.contains(self.last_mouse_pos));
                if image.editing
                    || hovered
                    || image.button().is_focused()
                    || (self.is_focused && self.focused == Some(index))
                {
                    image
                        .button_mut()
                        .draw_child(scene, transform, text_renderer, theme, &env);
                }
            }
            if let Some(handle) = self.image_resize_handle(index) {
                self.draw_image_resize_handle(scene, transform, theme, handle);
            }
        }
        if let Some(drag) = self.block_drag.filter(|drag| drag.active) {
            self.draw_block_drop_indicator(
                scene,
                transform,
                theme.tokens.colors.intent.accent_ink,
                drag,
            );
        }
        #[cfg(test)]
        let links_probe = tilo_ui_controls::frame_probe::span("block_link_hits");
        // Where the comments' markers stand, for a press to open one.
        self.references.comment_markers = comment_markers;
        self.refresh_live_link_hits(theme, &painted);
        self.refresh_reference_hits(theme, &painted);
        #[cfg(test)]
        drop(links_probe);
        if let Some(prefix) = outside_prefix {
            let suffix = std::mem::take(scene);
            let mut complete = prefix.clone();
            complete.append(&paragraph_scene, None);
            complete.append(&suffix, None);
            *scene = complete;
            // The editor's top edge and width, not its height: a block that
            // came or went grows or shrinks it, and each block is a part
            // that says where it was and is.
            let place = Rect::new(self.rect.x0, self.rect.y0, self.rect.x1, self.rect.y0);
            let reach = f64::from(theme.tokens.spacing.s1);
            let handle_damage: Vec<Rect> = handles
                .iter()
                .map(|handle| handle.inflate(reach, reach))
                .collect();
            paragraph_parts.push(ui::widget::paint_damage::PaintPart::placed(
                "drag-handles",
                handle_damage
                    .iter()
                    .copied()
                    .reduce(|all, handle| all.union(handle))
                    .unwrap_or_else(|| Rect::new(place.x0, place.y0, place.x1, place.y0 + 1.0)),
                prefix,
                handle_damage,
            ));
            self.paint_damage.record(
                self.paint_extent(),
                Some(ui::widget::paint_damage::PaintFrame::new(
                    vec![place, env.viewport.unwrap_or(place)],
                    transform,
                    theme,
                    suffix,
                    paragraph_parts,
                )),
            );
        } else {
            self.paint_damage.record(self.paint_extent(), None);
        }
        let own = std::mem::replace(scene, incoming);
        scene.append(&own, None);
        #[cfg(test)]
        drop(suffix_probe);
        // With no caret to ask, the sheet the view shows is the one its top stands on.
        self.publish_page_shown(
            env.viewport
                .map(|view| tilo_ui_base::num::f32_of_f64(view.y0 - self.rect.y0)),
        );
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if self.activate_card(event) {
            *ctx.handled = true;
            return;
        }
        // A press on a comment's marker in the margin opens its thread, whether the document is
        // being written or only read.
        if self.activate_comment(event) {
            *ctx.handled = true;
            return;
        }
        if self.read_only {
            self.handle_cursor_moved(event, ctx.scale_factor);
            if self.activate_reference(event) {
                *ctx.handled = true;
            }
            return;
        }
        // A picture file dropped on the document goes in where the pointer is, as one pasted
        // into it does: the host keeps it, and a file it refuses leaves the document be.
        if let WindowEvent::DroppedFile(path) = event
            && self.image_inserter.is_some()
            && self.drop_picture(path)
        {
            *ctx.handled = true;
            let _ = self.take_body_edits();
            return;
        }
        self.begin_edit();
        self.reveal_handles_for(event, ctx);
        let typing = self.typing_position(event, *ctx.modifiers);
        self.handle_event_unscoped(event, ctx);
        self.sync_slash_query();
        self.publish_link_query();
        let scope = match typing {
            Some((index, count, id))
                if self.blocks.len() == count
                    && self.focused == Some(index)
                    && self.document_selection.is_none()
                    && self.blocks.get(index).is_some_and(|block| block.id == id) =>
            {
                EditScope::Blocks(index.saturating_sub(1)..index.saturating_add(2))
            }
            _ => EditScope::Anywhere,
        };
        self.edit_scope.widen(scope);
        let _ = self.take_body_edits();
        self.publish_page_shown(None);
    }

    fn name(&self) -> &'static str {
        "BlockEditor"
    }

    fn test_id(&self) -> Option<&str> {
        Some(self.id.as_deref().unwrap_or("block_editor"))
    }

    fn take_focus_request(&mut self) -> Option<String> {
        std::mem::take(&mut self.focus_asked)
            .then(|| self.id.clone().unwrap_or_else(|| "block_editor".to_owned()))
    }

    fn wants_focus(&self) -> Option<String> {
        self.focus_asked
            .then(|| self.id.clone().unwrap_or_else(|| "block_editor".to_owned()))
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    /// The image buttons, in block order: the ones a route reaches by index and the ones
    /// handed out to change are the same buttons in the same order, and an attachment no
    /// block stands is in neither.
    fn children(&self) -> Vec<&dyn Widget> {
        let mut children: Vec<&dyn Widget> = Vec::new();
        for block in &self.blocks {
            if let Some(image) = self.image_attachments.get(&block.id) {
                children.push(image.button());
            }
        }
        children
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        // The attachments are kept by id, so each is placed by the block it belongs to: the
        // same block order `children` reads them in.
        let mut placed: Vec<(usize, &mut (dyn Widget + '_))> = Vec::new();
        for (id, image) in &mut self.image_attachments {
            if let Some(index) = self.blocks.iter().position(|block| block.id == *id) {
                placed.push((index, image.button_mut()));
            }
        }
        placed.sort_unstable_by_key(|(index, _)| *index);
        placed.into_iter().map(|(_, button)| button).collect()
    }

    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        visitor(self.stack_leaf.as_ref());
        self.for_each_child(visitor);
        true
    }

    /// Block lines are not children, so their fields' timers (a settling
    /// squiggle, a suggestion for the word under the caret) are collected
    /// here alongside the children's.
    fn next_wake_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        let mut earliest = self
            .blocks
            .iter()
            .filter_map(|block| block.line.next_wake_deadline())
            .chain(self.handle_fade_deadline())
            .chain(self.handle_fade_end())
            .chain(self.references_wake())
            .min();
        self.for_each_child(&mut |child| {
            if let Some(deadline) = child.next_wake_deadline() {
                earliest = Some(
                    earliest.map_or(deadline, |old: tilo_process_services::time::Instant| {
                        old.min(deadline)
                    }),
                );
            }
        });
        earliest
    }

    fn modal_capture(&self) -> Option<Rect> {
        self.text_menu.modal_rect().or_else(|| {
            let mut capture = None;
            self.for_each_child(&mut |child| {
                if capture.is_none() {
                    capture = child.modal_capture();
                }
            });
            capture
        })
    }

    fn needs_animation_frame(&self) -> bool {
        self.copied_code_feedback.is_some()
            || self.text_menu.needs_animation_frame()
            || self.handles_need_frame()
            || self
                .image_store
                .as_ref()
                .is_some_and(|store| !store.is_idle())
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        if self.reference_at(point).is_some() {
            return Some(winit::window::CursorIcon::Pointer);
        }
        if self.image_resize.is_some()
            || (0..self.blocks.len()).any(|index| {
                self.image_resize_handle(index)
                    .is_some_and(|handle| handle.inflate(4.0, 4.0).contains(point))
            })
        {
            return Some(winit::window::CursorIcon::EwResize);
        }
        if self.checkbox_hit_test(point).is_some() {
            return Some(winit::window::CursorIcon::Pointer);
        }
        if self
            .transclusion_rects
            .iter()
            .flatten()
            .any(|(rect, _)| rect.contains(point))
        {
            return Some(winit::window::CursorIcon::Pointer);
        }
        if self
            .live_link_hits
            .iter()
            .any(|(rect, _)| rect.contains(point))
        {
            return Some(winit::window::CursorIcon::Pointer);
        }
        if self.block_drag.is_some() {
            return Some(winit::window::CursorIcon::Grabbing);
        }
        if (0..self.blocks.len()).any(|index| {
            self.block_drag_handle_rect(index)
                .is_some_and(|rect| rect.contains(point))
        }) {
            return Some(winit::window::CursorIcon::Grab);
        }
        if self.formula_chrome.iter().flatten().any(|chrome| {
            chrome.source_button.contains(point) || chrome.visual_button.contains(point)
        }) || self
            .code_copy_hits
            .iter()
            .any(|(rect, _, _)| rect.contains(point))
        {
            return Some(winit::window::CursorIcon::Pointer);
        }
        if self.rect.contains(point) {
            Some(winit::window::CursorIcon::Text)
        } else {
            None
        }
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn wants_tab_input(&self) -> bool {
        !self.read_only && !self.tab_navigation
    }

    fn tooltip_target_at(&self, point: Point) -> Option<(Rect, String)> {
        if self.block_drag.is_some()
            || self.slash_menu.is_visible()
            || self.link_popover.is_visible()
        {
            return None;
        }
        if self
            .tooltip_viewport
            .is_some_and(|viewport| !viewport.contains(point))
        {
            return None;
        }
        let visible = |rect: Rect| {
            self.tooltip_viewport
                .map_or(rect, |viewport| rect.intersect(viewport))
        };
        if let Some(rect) = (0..self.blocks.len())
            .filter_map(|index| self.block_drag_handle_rect(index))
            .map(visible)
            .find(|rect| rect.contains(point))
        {
            return Some((rect, widget_text("block-editor-change-type")));
        }
        for (rect, start, _) in &self.code_copy_hits {
            let copy_rect = visible(*rect);
            if copy_rect.contains(point) {
                let copied = self.copied_code_feedback.as_ref().is_some_and(|(id, at)| {
                    tilo_process_services::time::now()
                        .saturating_duration_since(*at)
                        .as_secs_f32()
                        < 2.0
                        && self.blocks.get(*start).is_some_and(|block| &block.id == id)
                });
                return Some((
                    copy_rect,
                    if copied {
                        widget_text("block-editor-code-copied")
                    } else {
                        widget_text("block-editor-copy-code-hint")
                    },
                ));
            }
        }
        None
    }

    fn set_focus(&mut self, focused: bool) {
        Self::set_focus(self, focused);
    }

    /// Assistive technology sets the whole text (one paragraph, line breaks
    /// kept) or selects by grapheme offsets into the text, paragraphs joined
    /// by a line break.
    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _path: &ModelPath,
    ) -> bool {
        use tilo_ui_base::a11y::Action;
        if self.read_only {
            return false;
        }
        self.begin_edit();
        match action {
            Action::SetValue(value) => {
                let cleaned: String = value
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .chars()
                    .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
                    .collect();
                let id = self
                    .blocks
                    .first()
                    .map(|block| block.id.clone())
                    .unwrap_or_default();
                let mut block = Block::paragraph(&cleaned);
                if !id.is_empty() {
                    block.id = id;
                }
                self.edit_scope = EditScope::Anywhere;
                self.blocks = vec![block];
                self.retained_block_selection = None;
                self.document_selection = None;
                self.structure_dirty = true;
                self.focus_block(0, CursorPlacement::End);
                self.dirty = true;
                true
            }
            Action::SetSelection { anchor, focus } => {
                self.retained_block_selection = None;
                let text = self
                    .blocks
                    .iter()
                    .map(Block::text)
                    .collect::<Vec<_>>()
                    .join("\n");
                let byte_at = |index: usize| {
                    tilo_ui_base::text_break::grapheme_indices(&text)
                        .nth(index)
                        .map_or(text.len(), |(byte, _)| byte)
                };
                let position = |byte: usize| {
                    let mut offset = 0usize;
                    for (index, block) in self.blocks.iter().enumerate() {
                        let len = block.text().len();
                        if byte <= offset.saturating_add(len) {
                            return DocumentPosition {
                                block: index,
                                byte: byte.saturating_sub(offset),
                            };
                        }
                        offset = offset.saturating_add(len).saturating_add(1);
                    }
                    DocumentPosition {
                        block: self.blocks.len().saturating_sub(1),
                        byte: self.blocks.last().map_or(0, |block| block.text().len()),
                    }
                };
                let (anchor, focus) = (position(byte_at(*anchor)), position(byte_at(*focus)));
                self.focus_block(focus.block, CursorPlacement::Byte(focus.byte));
                if anchor.block == focus.block {
                    self.retained_block_selection = None;
                    self.document_selection = None;
                    if let Some(block) = self.blocks.get_mut(focus.block) {
                        block
                            .line
                            .inner_mut()
                            .set_selection(anchor.byte, focus.byte);
                    }
                } else {
                    self.document_selection = Some(DocumentSelection {
                        anchor,
                        cursor: focus,
                    });
                }
                self.dirty = true;
                true
            }
            _ => false,
        }
    }

    fn is_focused(&self) -> bool {
        self.is_focused
    }

    fn ime_cursor_rect(&self) -> Option<Rect> {
        if self.link_popover.is_visible() {
            return Widget::ime_cursor_rect(&self.link_popover);
        }
        if self.slash_menu_has_field() {
            return Widget::ime_cursor_rect(&*self.slash_menu);
        }
        self.document_caret_rect()
    }

    fn ime_edit_fingerprint(&self, key: &[u8; 32]) -> Option<[u8; 32]> {
        if self.read_only {
            return None;
        }
        self.ime_cursor_rect()?;
        let (scope, field) = if self.link_popover.is_visible() {
            (
                b"link".as_slice(),
                self.link_popover.ime_edit_fingerprint(key)?,
            )
        } else if self.slash_menu_has_field() {
            (
                b"slash".as_slice(),
                self.slash_menu.ime_edit_fingerprint(key)?,
            )
        } else {
            let block = self.blocks.get(self.focused?)?;
            let field = if let Some(table) = self
                .table_editors
                .get(&block.id)
                .filter(|table| table.projected_ime_rect().is_some())
            {
                table.projected_ime_fingerprint(key)?
            } else {
                block.line.ime_edit_fingerprint(key)?
            };
            (block.id.as_bytes(), field)
        };
        let mut stamp = tilo_ui_base::ime::scoped_fingerprint(scope, field, key);
        if let Some(selection) = self.document_selection {
            for offset in [
                selection.anchor.block,
                selection.anchor.byte,
                selection.cursor.block,
                selection.cursor.byte,
            ] {
                stamp = tilo_ui_base::ime::scoped_fingerprint(&offset.to_le_bytes(), stamp, key);
            }
        }
        match &self.retained_block_selection {
            Some(RetainedBlockSelection::Active(ids)) => {
                stamp = tilo_ui_base::ime::scoped_fingerprint(b"retained", stamp, key);
                for id in ids {
                    stamp = tilo_ui_base::ime::scoped_fingerprint(id.as_bytes(), stamp, key);
                }
            }
            Some(RetainedBlockSelection::Refused) => return None,
            None => {}
        }
        Some(stamp)
    }

    fn ime_content(&self) -> Option<tilo_ui_base::ime::InputContent> {
        Some(tilo_ui_base::ime::InputContent::TEXT)
    }

    fn ime_multiline(&self) -> bool {
        self.is_focused
            && !self.read_only
            && !self.link_popover.is_visible()
            && !self.slash_menu_has_field()
            && self.visual_formula_focus.is_none()
            && self.ime_cursor_rect().is_some()
            && self
                .focused
                .and_then(|index| self.blocks.get(index))
                .is_some_and(|block| {
                    block.kind.is_editable() && !matches!(block.kind, BlockKind::Table { .. })
                })
    }

    /// Block contents are not surfaced as a `value` — a screen reader
    /// walks the per-block subtree instead.
    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.accessibility_shared()
            .map(tilo_ui_base::a11y::SharedAccessNode::into_owned)
    }

    fn accessibility_shared(&self) -> Option<tilo_ui_base::a11y::SharedAccessNode> {
        self.accessibility_shared_with(None)
    }

    /// The document's own node without its blocks: what focus capture and
    /// focus order ask of the editor on every frame.
    fn accessibility_root(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        Some(self.document_access_node())
    }

    /// The document node above is never hidden; answer without building
    /// every block's subtree.
    fn accessibility_hidden(&self) -> bool {
        false
    }

    #[expect(
        clippy::too_many_lines,
        clippy::indexing_slicing,
        reason = "one semantic dispatcher keeps every resource action on the same validated target path"
    )]
    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        self.edit_scope = EditScope::Anywhere;
        if let Some(id) = target.strip_prefix("notes.block-type:")
            && matches!(action, tilo_ui_base::a11y::Action::Activate)
            && let Some(index) = self.blocks.iter().position(|block| block.id == id)
        {
            return self.open_block_type_menu(index);
        }
        if let Some(handled) = self.perform_text_menu_action(target, action, state, path) {
            return handled;
        }
        if let Some(target) = target.strip_prefix("notes.slash-menu:") {
            let handled = self
                .slash_menu
                .perform_semantic_action(target, action, state, path);
            if let Some(new_kind) = self.slash_menu.take_selection() {
                self.commit_slash_selection(new_kind);
            }
            if !self.slash_menu.is_visible() {
                self.slash_open_at = None;
                self.slash_anchor_caret = None;
            }
            if handled {
                self.dirty = true;
            }
            return handled;
        }
        if let Some(id) = target.strip_prefix("notes.block-check:") {
            if self.read_only {
                return false;
            }
            let Some(index) = self.blocks.iter().position(|block| block.id == id) else {
                return false;
            };
            return match action {
                tilo_ui_base::a11y::Action::Activate | tilo_ui_base::a11y::Action::ToggleCheck => {
                    if self.try_toggle_check(index).is_none() {
                        return false;
                    }
                    self.dirty = true;
                    self.edit_pending = true;
                    self.commit_pending = true;
                    let ops = self.take_edit_ops();
                    self.pending_semantic_ops.extend(ops);
                    true
                }
                tilo_ui_base::a11y::Action::Focus => {
                    self.focus_block(index, CursorPlacement::Start);
                    true
                }
                _ => false,
            };
        }
        if let Some(id) = target.strip_prefix("notes.block:") {
            let Some(index) = self.blocks.iter().position(|block| block.id == id) else {
                return false;
            };
            return match action {
                tilo_ui_base::a11y::Action::Activate | tilo_ui_base::a11y::Action::Focus => {
                    self.focus_block(index, CursorPlacement::Start);
                    true
                }
                tilo_ui_base::a11y::Action::ScrollIntoView => {
                    self.blocks[index].line.get_rect().height() > 0.0
                }
                _ => false,
            };
        }
        if let Some(id) = target.strip_prefix("notes.block-text:") {
            let Some(index) = self.blocks.iter().position(|block| {
                block.id == id && block.kind.is_editable() && block.line.get_rect().height() > 0.0
            }) else {
                return false;
            };
            if matches!(action, tilo_ui_base::a11y::Action::SetValue(value) if value == self.blocks[index].text())
            {
                return true;
            }
            if matches!(
                action,
                tilo_ui_base::a11y::Action::Focus | tilo_ui_base::a11y::Action::Activate
            ) {
                let cursor = self.blocks[index].line.cursor_pos();
                self.focus_block(index, CursorPlacement::Byte(cursor));
                return true;
            }
            if !matches!(
                action,
                tilo_ui_base::a11y::Action::SetValue(_)
                    | tilo_ui_base::a11y::Action::SetSelection { .. }
            ) {
                return false;
            }
            if matches!(action, tilo_ui_base::a11y::Action::SetSelection { .. }) {
                let cursor = self.blocks[index].line.cursor_pos();
                self.focus_block(index, CursorPlacement::Byte(cursor));
            }
            self.begin_edit();
            let handled = if let tilo_ui_base::a11y::Action::SetValue(value) = action {
                let normalized = value.replace("\r\n", "\n").replace('\r', "\n");
                let is_multiline_kind =
                    matches!(self.blocks[index].kind, BlockKind::CodeBlock { .. });
                if !is_multiline_kind && normalized.contains('\n') {
                    // Splitting a single-line block when a browser contenteditable inserts `\n`
                    // (pressing Enter or pasting multi-line text): keep the first line in this
                    // block and create sibling blocks for each subsequent line.
                    let mut lines = normalized.split('\n');
                    let first = lines.next().unwrap_or_default();
                    let _ = self.blocks[index].line.perform_action(
                        &tilo_ui_base::a11y::Action::SetValue(first.to_owned()),
                        &[],
                        state,
                        path,
                    );
                    let mut cur = index;
                    for next_line in lines {
                        let end = self.blocks[cur].text().len();
                        self.split_at_cursor(cur, end);
                        cur = cur.saturating_add(1);
                        if !next_line.is_empty()
                            && let Some(block) = self.blocks.get_mut(cur)
                        {
                            let _ = block.line.perform_action(
                                &tilo_ui_base::a11y::Action::SetValue(next_line.to_owned()),
                                &[],
                                state,
                                path,
                            );
                        }
                    }
                    self.structure_dirty = true;
                    true
                } else {
                    let ok = self.blocks[index]
                        .line
                        .perform_action(action, &[], state, path);
                    // Promote markdown prefixes typed in a browser block (`# `, `## `, `### `, `- `, `- [ ] `, `- [x] `, `> `, `1. `, ```` ``` ````, `---`).
                    if ok && let Some(block) = self.blocks.get(index) {
                        let now = block.line.value();
                        let caret = block.line.cursor_pos().min(now.len());
                        let indent = block.indent();
                        let shortcut = if matches!(
                            block.kind,
                            BlockKind::Paragraph | BlockKind::Bullet { .. }
                        ) {
                            if now.starts_with("### ") {
                                Some((BlockKind::Heading(3), 4usize))
                            } else if now.starts_with("## ") {
                                Some((BlockKind::Heading(2), 3usize))
                            } else if now.starts_with("# ") {
                                Some((BlockKind::Heading(1), 2usize))
                            } else if now.starts_with("> ") {
                                Some((BlockKind::Quote, 2usize))
                            } else if now.starts_with("- [ ] ") {
                                Some((
                                    BlockKind::Checklist {
                                        indent,
                                        done: false,
                                    },
                                    6usize,
                                ))
                            } else if now.starts_with("- [x] ") || now.starts_with("- [X] ") {
                                Some((BlockKind::Checklist { indent, done: true }, 6usize))
                            } else if matches!(block.kind, BlockKind::Bullet { .. })
                                && now.starts_with("[ ] ")
                            {
                                Some((
                                    BlockKind::Checklist {
                                        indent,
                                        done: false,
                                    },
                                    4usize,
                                ))
                            } else if matches!(block.kind, BlockKind::Bullet { .. })
                                && (now.starts_with("[x] ") || now.starts_with("[X] "))
                            {
                                Some((BlockKind::Checklist { indent, done: true }, 4usize))
                            } else if let Some(rest) = now.strip_prefix("```")
                                && (rest.is_empty() || rest.starts_with(' '))
                            {
                                let lang = rest.trim();
                                Some((
                                    BlockKind::CodeBlock {
                                        lang: (!lang.is_empty()).then(|| lang.to_owned()),
                                    },
                                    now.len(),
                                ))
                            } else if now == "---" {
                                Some((BlockKind::Divider, 3usize))
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if let Some((kind, prefix_len)) =
                            shortcut.or_else(|| typed_list_prefix(&block.kind, indent, now, caret))
                        {
                            let rest = now.get(prefix_len..).unwrap_or_default().to_owned();
                            let is_divider = matches!(kind, BlockKind::Divider);
                            self.try_convert_to(index, kind);
                            if is_divider {
                                let next_idx = index + 1;
                                if next_idx >= self.blocks.len()
                                    || !self.blocks[next_idx].kind.is_editable()
                                {
                                    self.blocks.insert(next_idx, Block::paragraph(""));
                                }
                                self.focus_block(next_idx, CursorPlacement::Start);
                            } else if let Some(block) = self.blocks.get_mut(index) {
                                block.line.set_text(&rest);
                                block.line.set_cursor_pos(rest.len());
                            }
                            self.structure_dirty = true;
                        } else if !matches!(block.kind, BlockKind::CodeBlock { .. }) {
                            // Open or filter the inline `/` slash command menu when typing `/` in a browser block.
                            if let Some(slash_at) = now.rfind('/')
                                && now
                                    .get(..slash_at)
                                    .and_then(|before| before.chars().next_back())
                                    .is_none_or(char::is_whitespace)
                                && let Some(query) = now.get(slash_at.saturating_add(1)..)
                                && !query.contains(char::is_whitespace)
                            {
                                if !self.slash_menu.is_visible() {
                                    let anchor = self.fallback_popover_anchor(index);
                                    self.slash_menu.set_anchor(anchor);
                                    self.slash_menu.set_inline(true);
                                    self.slash_menu.set_visible(true);
                                    self.slash_open_at = Some(slash_at);
                                    self.slash_anchor_caret = Some((index, slash_at));
                                }
                                self.slash_menu.set_filter(query);
                                self.structure_dirty = true;
                            } else if self.slash_menu.is_visible() && self.slash_menu.is_inline() {
                                self.slash_menu.set_visible(false);
                                self.slash_open_at = None;
                                self.slash_anchor_caret = None;
                                self.structure_dirty = true;
                            }
                        }
                    }
                    ok
                }
            } else {
                self.blocks[index]
                    .line
                    .perform_action(action, &[], state, path)
            };
            if handled {
                self.dirty = true;
                if matches!(action, tilo_ui_base::a11y::Action::SetValue(_)) {
                    self.edit_pending = true;
                    self.commit_pending = true;
                }
            }
            let ops = self.take_edit_ops();
            self.pending_semantic_ops.extend(ops);
            return handled;
        }
        if let Some(id) = target.strip_prefix("notes.image-source:") {
            if !self
                .image_attachments
                .get(id)
                .is_some_and(|image| image.editing)
            {
                return false;
            }
            let Some(index) = self.blocks.iter().position(|block| block.id == id) else {
                return false;
            };
            if let tilo_ui_base::a11y::Action::SetValue(value) = action {
                if self.blocks[index].text() == value {
                    return true;
                }
                self.begin_edit();
                self.blocks[index].line.set_text(value);
                self.edit_pending = true;
                self.commit_pending = true;
                self.structure_dirty = true;
                self.dirty = true;
                let ops = self.take_edit_ops();
                self.pending_semantic_ops.extend(ops);
                return true;
            }
            if matches!(
                action,
                tilo_ui_base::a11y::Action::Focus | tilo_ui_base::a11y::Action::Activate
            ) {
                self.focus_block(index, CursorPlacement::Start);
                return true;
            }
            return false;
        }
        for (prefix, command) in [
            ("notes.table-add-row:", "table-add-row"),
            ("notes.table-add-column:", "table-add-column"),
        ] {
            if let Some(id) = target.strip_prefix(prefix)
                && matches!(action, tilo_ui_base::a11y::Action::Activate)
                && let Some(index) = self.blocks.iter().position(|block| block.id == id)
            {
                let (row, column) = self
                    .table_editors
                    .get(id)
                    .and_then(crate::block_editor_table::DocumentTable::projected_focus)
                    .unwrap_or((0, 0));
                self.begin_edit();
                let changed = self.edit_table_structure(index, row, column, command);
                let ops = self.take_edit_ops();
                self.pending_semantic_ops.extend(ops);
                return changed;
            }
        }
        if let Some(target) = target.strip_prefix("notes.table-cell:") {
            let mut parts = target.rsplitn(3, ':');
            if let (Some(column), Some(row), Some(id)) = (parts.next(), parts.next(), parts.next())
                && let (Ok(row), Ok(column)) = (row.parse::<usize>(), column.parse::<usize>())
                && let Some(index) = self.blocks.iter().position(|block| block.id == id)
            {
                match action {
                    tilo_ui_base::a11y::Action::SetValue(value) => {
                        self.begin_edit();
                        let changed = self.apply_table_cell_edit(index, row, column, value);
                        let ops = self.take_edit_ops();
                        self.pending_semantic_ops.extend(ops);
                        return changed;
                    }
                    tilo_ui_base::a11y::Action::Focus | tilo_ui_base::a11y::Action::Activate
                        if self
                            .table_editors
                            .get_mut(id)
                            .is_some_and(|table| table.focus_projected_cell(row, column)) =>
                    {
                        for (other, table) in &mut self.table_editors {
                            if other != id {
                                table.blur_projection();
                            }
                        }
                        self.clear_cross_block_selection();
                        for block in &mut self.blocks {
                            block.line.set_focus(false);
                        }
                        self.focused = Some(index);
                        self.is_focused = true;
                        self.dirty = true;
                        return true;
                    }
                    _ => {}
                }
            }
            return false;
        }
        if let Some(id) = target.strip_prefix("notes.table-mode:")
            && matches!(action, tilo_ui_base::a11y::Action::Activate)
            && let Some(index) = self.blocks.iter().position(|block| block.id == id)
        {
            return self.toggle_table_mode(index, true);
        }
        if !matches!(action, tilo_ui_base::a11y::Action::Activate) {
            return false;
        }
        if let Some((id, direction)) = target
            .strip_prefix("notes.block-indent:")
            .and_then(|rest| rest.rsplit_once(':'))
        {
            let delta = match direction {
                "in" => 1,
                "out" => -1,
                _ => return false,
            };
            let Some(index) = self.blocks.iter().position(|block| block.id == id) else {
                return false;
            };
            self.begin_edit();
            let changed = self.try_indent(index, delta);
            let ops = self.take_edit_ops();
            self.pending_semantic_ops.extend(ops);
            return changed;
        }
        if let Some(command) = target.strip_prefix("notes.editor:") {
            return self.edit_from_semantics(command);
        }
        if let Some(id) = target.strip_prefix("notes.image-edit:") {
            return self.set_image_source_mode(id, true);
        }
        if let Some(id) = target.strip_prefix("notes.image-done:") {
            return self.set_image_source_mode(id, false);
        }
        if let Some(id) = target
            .strip_prefix("notes.transclusion:")
            .and_then(|id| id.parse::<PageId>().ok())
        {
            self.pending_transclusion_opens.push(id);
            self.dirty = true;
            return true;
        }
        if let Some(reference) = target.strip_prefix("notes.reference:") {
            self.open_reference(reference);
            return true;
        }
        if let Some(id) = target
            .strip_prefix("notes.page-link:")
            .and_then(|id| id.parse::<PageId>().ok())
        {
            self.pending_transclusion_opens.push(id);
            self.dirty = true;
            return true;
        }
        if let Some(url) = target.strip_prefix("notes.external-link:") {
            // A link a document carries opens as any link does, when its scheme is one the
            // system opens; a document can say anything, so the others stay inert.
            if opens_safely(url) {
                tilo_ui_base::platform::os_open(url);
            }
            self.pending_external_link_opens.push(url.to_string());
            self.dirty = true;
            return true;
        }
        if let Some(href) = target.strip_prefix("notes.resource-link:") {
            self.pending_resource_link_opens.push(href.to_string());
            self.dirty = true;
            return true;
        }
        if let Some((start, end)) = self.resolve_code_copy_target(target) {
            return self.copy_code_run(start, end);
        }
        self.move_block_from_semantics(target)
    }

    fn needs_redraw(&self) -> bool {
        self.dirty || self.visual_formula_focus.is_some() || self.handles_need_frame()
    }

    fn layout_needs_measure(&self) -> bool {
        self.structure_dirty
            || self.restack
            || self.table_relayout
            || self
                .blocks
                .iter()
                .any(|block| block.line.layout_needs_measure())
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        if (self.needs_redraw() || self.needs_animation_frame()) || self.paint_damage.is_recorded()
        {
            self.paint_damage.collect(self.paint_extent(), regions);
        }
    }

    /// Its damage after a draw says where each block was and is, or repaints
    /// where the editor painted then and paints now.
    fn damage_covers_own_box(&self) -> bool {
        self.paint_damage.covers_own_bounds()
    }

    fn release_scene_cache(&mut self) {
        self.paint_damage.release_scene_cache();
        for child in self.children_mut() {
            child.release_scene_cache();
        }
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        if self.paint_damage.is_recorded() {
            self.drawn_overhang.clone_from(&self.line_overhang);
            self.drawn_table_focus.clone_from(&self.table_focus_paint);
        }
        self.paint_damage.mark_drawn();
        for block in &mut self.blocks {
            Widget::mark_drawn(&mut block.line);
        }
    }

    fn take_structure_dirty(&mut self) -> bool {
        self.take_structure_change().rebuilds()
    }

    /// What changes under the editor — a document's blocks, a picture's
    /// control, its find bar — is a change of its own children, which it
    /// mounts and lets go of in place ([`Self::remount_children`]): every
    /// widget it holds stays alive, so no widget above it is replaced and the
    /// window around it is not composed again for what a note, a task or a
    /// picture shows.
    fn take_structure_change(&mut self) -> StructureChange {
        self.change_of_its_own()
    }

    fn remount_children(&mut self, remount: &mut Remount<'_>) -> bool {
        self.remount_own(remount)
    }

    fn is_layout_dirty(&self) -> bool {
        self.restack
            || self.table_relayout
            || self.blocks.iter().any(|block| block.line.is_layout_dirty())
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        let edited = self.take_body_edits();
        let followed = self.follow_body();
        self.publish_headings();
        self.publish_selection();
        self.publish_slash_request();
        let mut changed = false;
        for child in self.children_mut() {
            changed |= child.update(state, path);
        }
        changed || edited || followed
    }
}

impl BlockEditor {
    /// Each block's part of `selection`, in characters and named by the
    /// owning model's item ids, for a selection shared across blocks.
    fn spanned_ranges(
        &self,
        selection: DocumentSelection,
    ) -> Vec<tilo_actions::InteractionTextRange> {
        let (start, end) = selection.ordered();
        let last = end.block.min(
            start
                .block
                .saturating_add(tilo_actions::interaction::MAX_ANCHOR_ITEMS),
        );
        (start.block..=last)
            .filter_map(|idx| {
                let block = self.blocks.get(idx)?;
                let text = block.text();
                let from = if idx == start.block { start.byte } else { 0 };
                let to = if idx == end.block {
                    end.byte
                } else {
                    text.len()
                };
                let chars = |byte: usize| {
                    text.get(..text.floor_char_boundary(byte))
                        .map_or(0, |head| head.chars().count())
                };
                let Some(PresenceKey::Resource { id, .. }) = self.presence_key_at(idx) else {
                    return None;
                };
                Some(tilo_actions::InteractionTextRange {
                    block: id,
                    start: u64::try_from(chars(from)).unwrap_or(u64::MAX),
                    end: u64::try_from(chars(to.max(from))).unwrap_or(u64::MAX),
                })
            })
            .collect()
    }
}

impl tilo_ui_base::presence::capability::PublishesPresence for BlockEditor {
    fn presence_payload(&self) -> Option<(PresenceKey, collab_types::presence::PresencePayload)> {
        use collab_types::presence::PresencePayload;
        let idx = self.focused?;
        let block = self.blocks.get(idx)?;
        if !block.line.is_focused() {
            return None;
        }
        if let Some(selection) = self.document_selection {
            let (start, end) = selection.ordered();
            if !self.presence_keyed_by_model() {
                let start_id = self.blocks.get(start.block)?.id.as_str();
                return Some((
                    document_selection_presence_key(
                        start_id,
                        end.block.saturating_sub(start.block),
                    ),
                    PresencePayload::Selection {
                        start: start.byte,
                        end: end.byte,
                    },
                ));
            }
            let from = if start.block == idx { start.byte } else { 0 };
            let to = if end.block == idx {
                end.byte
            } else {
                block.text().len()
            };
            return Some((
                self.presence_key_at(idx)?,
                PresencePayload::Selection {
                    start: from.min(to),
                    end: to.max(from),
                },
            ));
        }
        let key = self.presence_key_at(idx)?;
        if let Some((start, end)) = block.line.selection_range() {
            return Some((key, PresencePayload::Selection { start, end }));
        }
        Some((
            key,
            PresencePayload::Caret {
                pos: block.line.cursor_pos(),
            },
        ))
    }

    /// The selection for an agent. Keyed by the owning model's ids, it is
    /// placed in the caret's block in characters (a selection spanning
    /// blocks shares its part there, as presence does, and names every
    /// block's part). Otherwise the blocks are no resource items, and the
    /// selected text travels without a place. Either way the excerpt is the
    /// whole selected text, every block of it.
    fn shared_selection(&self) -> Option<tilo_ui_controls::shared_selection::SharedSelection> {
        use tilo_ui_controls::shared_selection::SharedSelection;
        let idx = self.focused?;
        let block = self.blocks.get(idx)?;
        if !block.line.is_focused() {
            return None;
        }
        let text = block.text();
        let (from, to) = match self.document_selection {
            Some(selection) => {
                let (start, end) = selection.ordered();
                (
                    if start.block == idx { start.byte } else { 0 },
                    if end.block == idx {
                        end.byte
                    } else {
                        text.len()
                    },
                )
            }
            None => block
                .line
                .selection_range()
                .unwrap_or((block.line.cursor_pos(), block.line.cursor_pos())),
        };
        let (from, to) = (
            text.floor_char_boundary(from.min(to)),
            text.floor_char_boundary(from.max(to)),
        );
        let item = self
            .presence_keyed_by_model()
            .then(|| self.presence_key_at(idx))
            .flatten();
        let Some(PresenceKey::Resource { id, kind, .. }) = item else {
            return self
                .selected_text()
                .or_else(|| text.get(from..to).map(str::to_owned))
                .filter(|selected| !selected.trim().is_empty())
                .map(|selected| self.drawn_at(SharedSelection::of_text(&selected)));
        };
        let chars = |byte: usize| text.get(..byte).map_or(0, |head| head.chars().count());
        let selected = text.get(from..to).unwrap_or_default();
        let place = if from == to {
            tilo_actions::SelectionPlace::caret(id, chars(from))
        } else {
            tilo_actions::SelectionPlace::range(id, chars(from), chars(to))
        };
        let mut selection =
            SharedSelection::of_text(self.selected_text().as_deref().unwrap_or(selected))
                .at(place)
                .in_kind(kind);
        if let Some(selection_across) = self.document_selection {
            selection.anchor = selection
                .anchor
                .spanning("body", self.spanned_ranges(selection_across));
        }
        Some(self.drawn_at(selection))
    }

    /// Where a peer's caret or band at `key` is drawn: in the block that key
    /// names, or across the blocks a spanning selection covers, at each
    /// line's own caret and selection geometry.
    fn presence_range_rects(
        &self,
        theme: &tilo_ui_base::theme::Theme,
        key: &PresenceKey,
        range: tilo_ui_base::presence::SelectionRange,
    ) -> Vec<vello::kurbo::Rect> {
        let named = (0..self.blocks.len())
            .find(|index| self.presence_key_at(*index).as_ref() == Some(key))
            .and_then(|index| self.blocks.get(index));
        if let Some(block) = named {
            return line_range_rects(&block.line, theme, range.start, range.end);
        }
        let Some((start_id, span)) = document_selection_parts(key) else {
            return Vec::new();
        };
        let Some(start) = self.blocks.iter().position(|block| block.id == start_id) else {
            return Vec::new();
        };
        let last = start
            .saturating_add(span)
            .min(self.blocks.len().saturating_sub(1));
        let mut rects = Vec::new();
        for index in start..=last {
            let Some(line) = self.blocks.get(index).map(|block| &block.line) else {
                break;
            };
            // The endpoints hold the payload's bytes; the blocks between are
            // covered whole, as they are painted.
            let from = if index == start { range.start } else { 0 };
            let to = if index == last {
                range.end
            } else {
                line.value().len()
            };
            rects.extend(line_range_rects(line, theme, from.min(to), to.max(from)));
        }
        rects
    }
}

impl BlockEditor {
    /// `selection` placed where it is drawn: the blocks it spans (the
    /// focused one when it spans none), so the shell's composer keeps clear
    /// of the whole selected text rather than only the caret's line.
    fn drawn_at(
        &self,
        selection: tilo_ui_controls::shared_selection::SharedSelection,
    ) -> tilo_ui_controls::shared_selection::SharedSelection {
        let (first, last) = match self.document_selection {
            Some(across) => {
                let (start, end) = across.ordered();
                (start.block, end.block)
            }
            None => match self.focused {
                Some(focused) => (focused, focused),
                None => return selection,
            },
        };
        let bounds = self
            .blocks
            .get(first..=last.min(self.blocks.len().saturating_sub(1)))
            .unwrap_or_default()
            .iter()
            .map(|block| Widget::get_rect(&block.line))
            .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)
            .reduce(|all, rect| all.union(rect));
        match bounds {
            Some(bounds) => selection.within(bounds),
            None => selection,
        }
    }
}

impl BlockEditor {
    /// Rebuilds `self.formula_chrome` (the syntax badge + Source/Visual
    /// button rects, keyed by each formula run's first block) from the
    /// just-laid-out `self.formula_preview_rects`. Split out of
    /// `apply_layout` to keep that under the line cap.
    fn build_formula_chrome_rects(&mut self) {
        let mut start = 0usize;
        while start < self.blocks.len() {
            let Some(descriptor) = self
                .blocks
                .get(start)
                .and_then(|b| formula_descriptor(&b.kind))
            else {
                start = start.saturating_add(1);
                continue;
            };
            let end = formula_run_end(&self.blocks, start);
            if let Some(Some(editor_rect)) = self.formula_preview_rects.get(end).copied()
                && let Some(first) = self.blocks.get(start).map(|b| b.line.get_rect())
                && let Some(last) = self.blocks.get(end).map(|b| b.line.get_rect())
            {
                let header_y = first.y0 - FORMULA_HEADER_HEIGHT;
                let badge = Rect::new(first.x0, header_y + 3.0, first.x0 + 40.0, header_y + 25.0);
                let visual_button =
                    Rect::new(last.x1 - 60.0, header_y + 3.0, last.x1, header_y + 25.0);
                let source_button = Rect::new(
                    visual_button.x0 - 68.0,
                    header_y + 3.0,
                    visual_button.x0 - 4.0,
                    header_y + 25.0,
                );
                if let Some(slot) = self.formula_chrome.get_mut(start) {
                    *slot = Some(FormulaChrome {
                        end,
                        descriptor,
                        syntax_badge: badge,
                        source_button,
                        visual_button,
                        editor_rect,
                    });
                }
            }
            start = end.saturating_add(1);
        }
    }

    /// `(start index, end index, user, byte range)` of every remote document
    /// selection whose start block exists here; the span is clamped to the
    /// last block.
    fn resolve_document_selections<'p>(
        &self,
        presence: &'p PresenceCtx,
    ) -> Vec<(
        usize,
        usize,
        &'p tilo_ui_base::permissions::MemberId,
        tilo_ui_base::presence::SelectionRange,
    )> {
        let mut out = Vec::new();
        for (key, list) in &presence.selections {
            let Some((start_id, span)) = document_selection_parts(key) else {
                continue;
            };
            let Some(start) = self.blocks.iter().position(|block| block.id == start_id) else {
                continue;
            };
            let end = start
                .saturating_add(span)
                .min(self.blocks.len().saturating_sub(1));
            for (user, range) in list {
                out.push((start, end, user, *range));
            }
        }
        out
    }
}

impl BlockEditor {
    /// Intercepts keystrokes while the link popover is open, before the
    /// focused line ever sees them. Returns `true` when the caller
    /// should stop routing this event any further.
    fn handle_link_popover_key(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        if !self.link_popover.is_visible()
            || !matches!(
                event,
                WindowEvent::KeyboardInput { .. } | WindowEvent::Ime(_)
            )
        {
            return false;
        }
        let consumed = self.link_popover.handle_key(event);
        if let Some(page) = self.link_popover.take_selection() {
            self.commit_link_selection(&page);
        }
        if !self.link_popover.is_visible() {
            self.link_open_at = None;
            self.link_anchor_caret = None;
        }
        if consumed {
            *ctx.handled = true;
            self.dirty = true;
        }
        consumed
    }

    /// The slash menu owns arrow nav / Enter / Escape / typing-into-filter
    /// while it's visible. Returns `true` when the caller should stop
    /// routing this event any further.
    fn handle_slash_menu_key(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        if !self.slash_menu.is_visible()
            || !matches!(
                event,
                WindowEvent::KeyboardInput { .. } | WindowEvent::Ime(_)
            )
        {
            return false;
        }
        let consumed = self.slash_menu.handle_key(event);
        // Drain the pending selection regardless of `consumed` — Enter may have set it.
        if let Some(new_kind) = self.slash_menu.take_selection() {
            self.commit_slash_selection(new_kind);
        }
        if !self.slash_menu.is_visible() {
            self.slash_open_at = None;
            self.slash_anchor_caret = None;
        }
        if consumed {
            *ctx.handled = true;
            self.dirty = true;
        }
        consumed
    }

    /// Select-all is document-scoped, like a browser editing host, rather
    /// than stopping at the focused paragraph's `TextInput`. Returns
    /// `true` when the caller should stop routing this event any further.
    #[expect(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        reason = "validated non-empty block and code-run endpoints define the selection bounds"
    )]
    fn try_select_all_shortcut(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        use winit::event::{ElementState, KeyEvent};
        use winit::keyboard::Key;

        let WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    logical_key: Key::Character(c),
                    state: ElementState::Pressed,
                    ..
                },
            ..
        } = event
        else {
            return false;
        };
        if !(ctx.modifiers.state().control_key() || ctx.modifiers.state().super_key())
            || !c.eq_ignore_ascii_case("a")
            || self.blocks.is_empty()
        {
            return false;
        }
        let whole_note = self.document_selection.is_some_and(|selection| {
            let (first, last) = selection.ordered();
            first.block == 0
                && first.byte == 0
                && last.block + 1 == self.blocks.len()
                && self
                    .blocks
                    .last()
                    .is_some_and(|block| last.byte == block.text().len())
        });
        if !whole_note
            && let Some(index) = self.focused
            && let Some((start, end)) = self.ordinary_code_run(index)
        {
            let anchor = DocumentPosition {
                block: start,
                byte: 0,
            };
            let cursor = DocumentPosition {
                block: end,
                byte: self.blocks[end].text().len(),
            };
            if self.document_selection.map(DocumentSelection::ordered) != Some((anchor, cursor)) {
                self.select_document_range(anchor, cursor);
                *ctx.handled = true;
                return true;
            }
        }
        let end_block = self.blocks.len().saturating_sub(1);
        let end_byte = self
            .blocks
            .get(end_block)
            .map_or(0, |b| b.line.value().len());
        self.select_document_range(
            DocumentPosition { block: 0, byte: 0 },
            DocumentPosition {
                block: end_block,
                byte: end_byte,
            },
        );
        *ctx.handled = true;
        true
    }

    /// Reset the keyboard-selection anchor on anything but a vertical
    /// Shift+Arrow extend, so the next extend latches a fresh one.
    fn maybe_reset_kbd_sel_anchor(&mut self, event: &WindowEvent, modifiers: Modifiers) {
        use winit::event::{ElementState, KeyEvent};
        use winit::keyboard::{Key, NamedKey};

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
                let m = modifiers.state();
                let is_extend = m.shift_key()
                    && matches!(
                        logical_key,
                        Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown)
                    );
                if !is_extend {
                    self.kbd_sel_anchor = None;
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } => {
                self.kbd_sel_anchor = None;
            }
            _ => {}
        }
    }

    /// Give the topmost overlay first refusal of a pointer press. It closes on
    /// an outside click but deliberately lets that click continue into the
    /// editor, matching normal popover focus behavior.
    fn handle_popover_pointer_press(&mut self, ctx: &mut EventCtx<'_>) -> bool {
        if self.mention_picker.is_open() {
            if let Some(who) = self.mention_picker.click_at(self.last_mouse_pos) {
                self.commit_mention(&who);
                *ctx.handled = true;
                return true;
            }
            if self.mention_picker.contains(self.last_mouse_pos) {
                *ctx.handled = true;
                return true;
            }
            self.mention_picker.close();
            self.dirty = true;
        }
        if self.slash_menu.is_visible() {
            if let Some(new_kind) = self.slash_menu.click_at(self.last_mouse_pos) {
                self.commit_slash_selection(new_kind);
                self.slash_open_at = None;
                self.slash_anchor_caret = None;
                *ctx.handled = true;
                self.dirty = true;
                return true;
            }
            self.slash_menu.set_visible(false);
            self.slash_open_at = None;
            self.slash_anchor_caret = None;
            self.dirty = true;
        }
        if self.link_popover.is_visible() {
            if let Some(page) = self.link_popover.click_at(self.last_mouse_pos) {
                self.commit_link_selection(&page);
                self.link_open_at = None;
                self.link_anchor_caret = None;
                *ctx.handled = true;
                self.dirty = true;
                return true;
            }
            self.link_popover.set_visible(false);
            self.link_open_at = None;
            self.link_anchor_caret = None;
            self.dirty = true;
        }
        false
    }

    fn begin_block_drag_at_handle(&mut self, ctx: &mut EventCtx<'_>) -> bool {
        let Some(source) = (0..self.blocks.len()).find(|&index| {
            self.block_drag_handle_rect(index)
                .is_some_and(|rect| rect.contains(self.last_mouse_pos))
        }) else {
            return false;
        };
        self.clear_cross_block_selection();
        self.visual_formula_focus = None;
        self.focus_block(source, CursorPlacement::Start);
        self.block_drag = Some(BlockDrag {
            source,
            target: source,
            start: self.last_mouse_pos,
            active: false,
        });
        self.block_drag_scroll.begin(source, self.last_mouse_pos);
        *ctx.focus_target = Some(ctx.node_id);
        *ctx.handled = true;
        self.dirty = true;
        true
    }

    /// A left click on the slash-menu, a checklist checkbox, or empty
    /// block space (which arms a cross-block drag). Runs BEFORE event
    /// routing so the click doesn't fall through to `TextInput` (which
    /// would place the caret at byte 0). Returns `true` when the caller
    /// should stop routing this event any further.
    fn handle_mouse_press_gestures(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        use winit::event::{ElementState, MouseButton};

        let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } = event
        else {
            return false;
        };
        if let Some((_, start, end)) = self
            .code_copy_hits
            .iter()
            .copied()
            .find(|(rect, _, _)| rect.contains(self.last_mouse_pos))
            && self.copy_code_run(start, end)
        {
            *ctx.handled = true;
            return true;
        }
        if self.handle_popover_pointer_press(ctx) || self.begin_block_drag_at_handle(ctx) {
            return true;
        }
        if let Some((start, chrome)) = self
            .formula_chrome
            .iter()
            .enumerate()
            .find_map(|(index, chrome)| chrome.map(|value| (index, value)))
            .filter(|(_, chrome)| {
                chrome.source_button.contains(self.last_mouse_pos)
                    || chrome.visual_button.contains(self.last_mouse_pos)
                    || (chrome.descriptor.mode == tilo_ui_math::FormulaMode::Visual
                        && chrome.editor_rect.contains(self.last_mouse_pos))
            })
        {
            if chrome.source_button.contains(self.last_mouse_pos) {
                self.set_formula_mode(start, tilo_ui_math::FormulaMode::Source);
            } else if chrome.visual_button.contains(self.last_mouse_pos) {
                self.set_formula_mode(start, tilo_ui_math::FormulaMode::Visual);
            } else if let Some(visual) = self.visual_formulas.get_mut(&start)
                && let Some(layout) = &visual.layout
            {
                let origin = visual_formula_origin(chrome.editor_rect, layout);
                if let Some(gap) = tilo_ui_math::nearest_gap(
                    &layout.gaps,
                    self.last_mouse_pos.x - origin.x,
                    self.last_mouse_pos.y - origin.y,
                ) {
                    visual.editor.caret.steps.clone_from(&gap.steps);
                    visual.editor.caret.offset = gap.index;
                    visual.editor.anchor = None;
                }
                self.visual_formula_focus = Some(start);
                self.focused = None;
            }
            self.is_focused = true;
            *ctx.focus_target = Some(ctx.node_id);
            *ctx.handled = true;
            self.dirty = true;
            return true;
        }
        self.visual_formula_focus = None;
        if let Some(hit_idx) = self.checkbox_hit_test_last_mouse() {
            let _ = self.try_toggle_check(hit_idx);
            *ctx.handled = true;
            return true;
        }
        self.clear_cross_block_selection();
        // A press in the writing room below the last paragraph appends to it,
        // even when the caret was previously in the middle of that paragraph.
        if self.min_lines > 0
            && self.rect.contains(self.last_mouse_pos)
            && let Some(last) = self.blocks.len().checked_sub(1)
            && let Some(rect) = self.block_paint_rect(last)
            && self.last_mouse_pos.y >= rect.y1
            && self.blocks.last().is_some_and(|b| b.kind.is_editable())
        {
            self.focus_block(last, CursorPlacement::End);
            self.cross_block_drag_start = self.blocks.last().map(|b| (last, b.text().len()));
            *ctx.focus_target = Some(ctx.node_id);
            *ctx.handled = true;
            return true;
        }
        if let Some(block_idx) = self.block_at_y(self.last_mouse_pos.y)
            && let Some(b) = self.blocks.get_mut(block_idx)
        {
            let byte = b.line.inner().byte_at_point(self.last_mouse_pos);
            self.cross_block_drag_start = Some((block_idx, byte));
        }
        false
    }

    fn handle_cursor_moved(&mut self, event: &WindowEvent, scale_factor: f64) {
        if matches!(event, WindowEvent::CursorLeft { .. }) {
            if self.block_drag.is_none() {
                self.last_mouse_pos = Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
            }
            self.dirty = true;
            return;
        }
        let WindowEvent::CursorMoved { position, .. } = event else {
            return;
        };
        let logical = Point::new(position.x / scale_factor, position.y / scale_factor);
        let previous_hover = self.hovered_block();
        let previous_handle = self.hovered_drag_handle();
        self.last_mouse_pos = logical;
        if previous_hover != self.hovered_block() || previous_handle != self.hovered_drag_handle() {
            self.dirty = true;
        }

        // Hovering a slash-menu row moves the highlight to it, so
        // mouse and keyboard drive the same selection cursor.
        if self.slash_menu.is_visible() && self.slash_menu.hover_at(logical) {
            self.dirty = true;
        }
        if self.link_popover.is_visible() && self.link_popover.hover_at(logical) {
            self.dirty = true;
        }
        if self.mention_picker.hover_at(logical) {
            self.dirty = true;
        }

        if let Some(mut drag) = self.block_drag {
            self.dirty = true;
            let dx = logical.x - drag.start.x;
            let dy = logical.y - drag.start.y;
            if !drag.active && dx.hypot(dy) >= 4.0 {
                drag.active = true;
            }
            if drag.active
                && let Some(target) = self.block_at_y(logical.y)
                && target != drag.target
            {
                drag.target = target;
                self.dirty = true;
            }
            self.block_drag = Some(drag);
            self.block_drag_scroll.update(
                logical,
                None,
                tilo_process_services::time::now(),
                |_, _| true,
            );
            return;
        }

        // Per-block drag stays under the start TextInput's control
        // inside its own rect; this only adds a band on the OTHER
        // blocks the pointer crossed into.
        if let Some((start_block, start_byte)) = self.cross_block_drag_start {
            let any_dragging = self.blocks.iter().any(|b| b.line.inner().is_dragging());
            if any_dragging && let Some(end_block) = self.block_at_y(logical.y) {
                let end_byte = self
                    .blocks
                    .get_mut(end_block)
                    .map_or(0, |b| b.line.inner().byte_at_point(logical));
                self.paint_cross_block_selection(start_block, start_byte, end_block, end_byte);
            }
        }
    }

    fn try_open_slash_menu(&mut self, event: &WindowEvent) {
        use winit::event::{ElementState, Ime, KeyEvent};
        use winit::keyboard::Key;

        if self.slash_menu.is_visible() {
            return;
        }
        let character = match event {
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Character(c),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => c.as_str(),
            WindowEvent::Ime(Ime::Commit(text)) => text.as_str(),
            _ => return,
        };
        if character != "/" {
            return;
        }
        let Some(focused_idx) = self.focused else {
            return;
        };
        let can_open = self.blocks.get(focused_idx).is_some_and(|b| {
            !matches!(b.kind, BlockKind::CodeBlock { .. }) && b.kind.is_editable()
        });
        if !can_open {
            return;
        }
        let trigger_byte = self.blocks.get(focused_idx).map_or(0, |block| {
            block
                .line
                .selection_range()
                .map_or(block.line.cursor_pos(), |(start, _)| start)
        });
        // A `/` inside a word ("and/or", "src/lib") is text. The menu opens
        // only at the start of a block or after whitespace.
        let after_boundary = self.blocks.get(focused_idx).is_none_or(|block| {
            let text = block.line.value();
            text.get(..trigger_byte.min(text.len()))
                .and_then(|before| before.chars().next_back())
                .is_none_or(char::is_whitespace)
        });
        if !after_boundary {
            return;
        }
        let anchor = self.fallback_popover_anchor(focused_idx);
        self.slash_menu.set_anchor(anchor);
        self.slash_menu.set_inline(true);
        self.slash_menu.set_filter("");
        self.slash_menu.set_visible(true);
        self.slash_open_at = Some(trigger_byte);
        self.slash_anchor_caret = Some((focused_idx, trigger_byte));
    }

    /// The editable block nearest the page height `at` in this box: the last one starting above
    /// it, else the first one.
    fn nearest_editable_block(&self, at: f64) -> Option<usize> {
        let above = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.kind.is_editable())
            .filter(|(_, block)| block.line.get_rect().y0 <= at)
            .map(|(index, _)| index)
            .next_back();
        above.or_else(|| {
            self.blocks
                .iter()
                .position(|block| block.kind.is_editable())
        })
    }

    /// Focus whichever editable block a left click lands on first, so the
    /// later `TextInput` click handler sets the caret there.
    fn focus_block_under_mouse(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) {
        use winit::event::{ElementState, MouseButton};

        let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } = event
        else {
            return;
        };
        let hit = self
            .blocks
            .iter()
            .position(|b| b.kind.is_editable() && b.line.get_rect().contains(self.last_mouse_pos))
            // A press in this box's own space that no line covers — below the last line, or in
            // the gap between two — still puts the person in the box: the nearest editable
            // block takes the caret, as a click anywhere in a text box does.
            .or_else(|| {
                self.rect
                    .contains(self.last_mouse_pos)
                    .then(|| self.nearest_editable_block(self.last_mouse_pos.y))
                    .flatten()
            });
        let Some(idx) = hit else {
            return;
        };
        if self.focused == Some(idx) {
            *ctx.focus_target = Some(ctx.node_id);
            return;
        }
        if let Some(prev) = self.focused
            && let Some(b) = self.blocks.get_mut(prev)
        {
            b.line.set_focus(false);
        }
        self.focused = Some(idx);
        self.is_focused = true;
        if let Some(b) = self.blocks.get_mut(idx) {
            b.line.set_focus(true);
            // Only the previously focused line saw CursorMoved. Forward the
            // current pointer before the new line handles this same press;
            // otherwise its hover check rejects it or uses a stale position.
            b.line
                .inner_mut()
                .update_pointer_position(self.last_mouse_pos);
        }
        *ctx.focus_target = Some(ctx.node_id);
    }

    #[expect(
        clippy::indexing_slicing,
        reason = "the focused index is validated before it is used"
    )]
    fn route_event_to_focused_block(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) {
        self.settle_typing();
        if self.revert_inline_conversion(event, ctx) {
            return;
        }
        if matches!(
            event,
            WindowEvent::KeyboardInput {
                event: KeyEvent {
                    logical_key: Key::Named(NamedKey::Enter),
                    state: ElementState::Pressed,
                    ..
                },
                ..
            }
        ) && !ctx.modifiers.state().shift_key()
            && !ctx.modifiers.state().control_key()
            && !ctx.modifiers.state().super_key()
            && !ctx.modifiers.state().alt_key()
            && self.document_selection.is_none()
            && let Some(index) = self.focused
            && self.blocks.get(index).is_some_and(|block| {
                matches!(block.kind, BlockKind::CodeBlock { .. })
                    && block.text().trim() == "```"
                    && formula_descriptor(&block.kind).is_none()
                    && block.line.cursor_pos() == block.text().len()
                    && block.line.selection_range().is_none()
            })
        {
            self.try_convert_to(index, BlockKind::Paragraph);
            self.blocks[index].line.set_text("");
            self.blocks[index].line.set_cursor_pos(0);
            self.edit_pending = true;
            self.commit_pending = true;
            *ctx.handled = true;
            return;
        }
        if self.handle_visual_arrow(event, ctx) {
            return;
        }
        let Some(focused_idx) = self.focused else {
            return;
        };
        let typed_markdown = self.typed_markdown_origin(event);
        // Snapshot the text to distinguish an actual content change
        // (typing) from a mere caret move (a click). Markdown shortcuts
        // fire only on content changes; bullets also accept task markers.
        let before_text = self
            .blocks
            .get(focused_idx)
            .filter(|b| matches!(b.kind, BlockKind::Paragraph | BlockKind::Bullet { .. }))
            .map(|b| b.line.value().to_string());
        if let Some(b) = self.blocks.get_mut(focused_idx)
            && b.kind.is_editable()
        {
            b.line.handle_event(event, ctx);
        }
        if let Some(sig) = self
            .blocks
            .get_mut(focused_idx)
            .and_then(|b| b.line.take_signal())
        {
            self.apply_signal(focused_idx, &sig);
        }
        // Promote only when the text changed and everything before the
        // caret is a complete marker. Clicking after an existing marker
        // or typing a marker in the middle of prose does not promote.
        if let Some(before) = before_text
            && let Some(b) = self.blocks.get(focused_idx)
        {
            let now = b.line.value();
            if now != before {
                let caret = b.line.cursor_pos().min(now.len());
                if let Some((kind, prefix_len)) = typed_list_prefix(&b.kind, b.indent(), now, caret)
                {
                    self.start_typed_block(focused_idx, kind);
                    let line = &mut self.blocks[focused_idx].line;
                    Self::remove_line_range(line, 0..prefix_len);
                    self.edit_pending = true;
                    self.commit_pending = true;
                } else if now.get(..caret).is_some_and(is_heading_prefix) {
                    let _ = self.try_promote_to_heading(focused_idx);
                } else if now.get(..caret) == Some("> ") {
                    let _ = self.try_promote_to_quote(focused_idx);
                } else if matches!(b.kind, BlockKind::Paragraph) && now == "---" && caret == 3 {
                    Self::remove_line_range(&mut self.blocks[focused_idx].line, 0..3);
                    self.start_typed_block(focused_idx, BlockKind::Divider);
                    self.edit_pending = true;
                    self.commit_pending = true;
                } else if matches!(b.kind, BlockKind::Paragraph)
                    && caret == now.len()
                    && let Some(language) = now.strip_prefix("```")
                    && language.chars().all(is_fence_language_character)
                {
                    let lang = (!language.is_empty()).then(|| language.to_string());
                    let block = &mut self.blocks[focused_idx];
                    let bound = block.line.bound_obj();
                    block.nesting = 0;
                    block.kind = BlockKind::CodeBlock { lang: lang.clone() };
                    block.code_group = Some(block.id.clone());
                    block.line = RichTextLine::new().with_size(block.kind.font_size());
                    if let Some(bound) = bound {
                        block.line.bind_text(bound);
                    }
                    block.line.set_mono(true);
                    block.line.set_inline_formatting(false);
                    block.line.set_focus(true);
                    self.opening_code_fence = Some((block.id.clone(), lang));
                    self.structure_dirty = true;
                    self.dirty = true;
                    self.edit_pending = true;
                    self.commit_pending = true;
                }
            }
        }
        self.note_typing_to_settle(focused_idx, typed_markdown);
    }
}

fn is_fence_language_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '+' | '#' | '.')
}

/// Recognize only a complete marker before the caret. A bullet can become a
/// task after its `- ` marker has already promoted, preserving its indentation.
fn typed_list_prefix(
    kind: &BlockKind,
    depth: u8,
    text: &str,
    caret: usize,
) -> Option<(BlockKind, usize)> {
    let prefix = text.get(..caret)?;
    // A marker typed on a line that only continues a list item starts at the
    // level of the item it continues, not one deeper inside it: the line's
    // inherited depth is where its text sits, not a level the marker names.
    // On a list item the marker keeps that item's own level.
    let indent = if matches!(kind, BlockKind::Bullet { .. }) {
        depth
    } else {
        depth.saturating_sub(1)
    };
    let task = match prefix {
        "[ ] " => Some(false),
        "[x] " | "[X] " => Some(true),
        _ => None,
    };
    if matches!(kind, BlockKind::Paragraph | BlockKind::Bullet { .. })
        && let Some(done) = task
    {
        return Some((BlockKind::Checklist { indent, done }, prefix.len()));
    }
    if !matches!(kind, BlockKind::Paragraph) {
        return None;
    }
    let new_kind = match prefix {
        "- " | "* " | "+ " => BlockKind::Bullet { indent },
        "1. " | "1) " => BlockKind::Numbered { indent },
        _ => return None,
    };
    Some((new_kind, prefix.len()))
}

fn code_header_height(blocks: &[Block], index: usize, scale: f64) -> f64 {
    let Some(block) = blocks.get(index) else {
        return 0.0;
    };
    if matches!(block.kind, BlockKind::Callout(_)) {
        return callout::callout_header_height() * scale;
    }
    if !matches!(block.kind, BlockKind::CodeBlock { .. })
        || formula_descriptor(&block.kind).is_some()
    {
        return 0.0;
    }
    if index
        .checked_sub(1)
        .and_then(|previous| blocks.get(previous))
        .is_some_and(|previous| previous.same_code_group(block))
    {
        return 0.0;
    }
    CODE_HEADER_HEIGHT * scale
}

#[path = "block_editor_clipboard.rs"]
mod clipboard;
#[path = "block_editor_format.rs"]
mod format;
#[path = "block_editor_html.rs"]
mod html;
#[path = "block_editor_keys.rs"]
mod keys;
pub use html::{blocks_from_html, blocks_to_html};
#[path = "block_editor_handle_reveal.rs"]
mod handle_reveal;
#[path = "block_editor_inline_markdown.rs"]
mod inline_markdown;
#[cfg(test)]
#[path = "block_editor_markdown_shortcut_tests.rs"]
mod markdown_shortcut_tests;
#[path = "block_editor_presence.rs"]
mod presence;
#[path = "block_editor_present.rs"]
mod present;
#[path = "block_editor_references.rs"]
pub mod references;
#[path = "block_editor_remount.rs"]
mod remount;
#[path = "block_editor_styles.rs"]
mod styles;
pub use styles::StyleLook;
#[path = "block_editor_text_menu.rs"]
mod text_menu;
pub use present::{BlockContent, EditScope, ParagraphStyle, PresenceKeyFn};

#[path = "block_editor_cards.rs"]
mod cards;
use cards::{Card, draw_embed_card, transclusion_target};

#[path = "block_editor_stack_measure.rs"]
mod stack_measure;

#[path = "block_editor_picture_markdown.rs"]
mod picture_markdown;
pub(crate) use picture_markdown::{
    IMAGE_WIDTH_RANGE, PictureSet, PictureWrap, picture_of, with_picture,
};
use picture_markdown::{
    markdown_image_parts, standalone_markdown_image, with_markdown_image_width,
};

#[path = "block_editor_callout.rs"]
mod callout;
pub use callout::CalloutKind;

#[path = "block_editor_list_marker.rs"]
mod list_marker;

#[cfg(test)]
#[path = "block_editor_list_callout_tests.rs"]
mod list_callout_tests;

#[cfg(test)]
#[path = "block_editor_fence_tests.rs"]
mod fence_typing_tests;

#[cfg(test)]
#[path = "block_editor_affordance_tests.rs"]
mod affordance_tests;

#[cfg(test)]
#[path = "block_editor_code_keyboard_tests.rs"]
mod code_keyboard_tests;

#[cfg(test)]
#[path = "block_editor_retained_layout_tests.rs"]
mod retained_layout_tests;

#[cfg(test)]
#[path = "block_editor_focus_tests.rs"]
mod focus_tests;

#[cfg(test)]
#[path = "block_editor_outline_tests.rs"]
mod outline_tests;

#[path = "block_editor_pictures.rs"]
mod pictures;
pub use pictures::{ImageInserter, PictureIn};

#[cfg(test)]
#[path = "block_editor_image_paste_tests.rs"]
mod image_paste_tests;

#[cfg(test)]
#[path = "block_editor_change_tests.rs"]
mod change_tests;

#[cfg(test)]
#[path = "block_editor_clipboard_tests.rs"]
mod clipboard_tests;

#[cfg(test)]
#[path = "block_editor_heading_tests.rs"]
mod heading_tests;

impl BlockEditor {
    fn ordinary_code_run(&self, index: usize) -> Option<(usize, usize)> {
        let kind = &self.blocks.get(index)?.kind;
        if !matches!(kind, BlockKind::CodeBlock { .. }) || formula_descriptor(kind).is_some() {
            return None;
        }
        self.fenced_code_run(index)
    }

    #[expect(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        reason = "the seed index is validated and both scans maintain in-bounds neighboring indices"
    )]
    fn fenced_code_run(&self, index: usize) -> Option<(usize, usize)> {
        let kind = &self.blocks.get(index)?.kind;
        if !matches!(kind, BlockKind::CodeBlock { .. }) {
            return None;
        }
        let mut start = index;
        let mut end = index;
        while start > 0 && self.blocks[start - 1].same_code_group(&self.blocks[index]) {
            start -= 1;
        }
        while end + 1 < self.blocks.len()
            && self.blocks[end + 1].same_code_group(&self.blocks[index])
        {
            end += 1;
        }
        Some((start, end))
    }

    #[expect(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        reason = "ordinary_code_run validates the complete inclusive run and its focused seed"
    )]
    fn exit_code_run(&mut self, index: usize, before: bool) {
        let Some((start, end)) = self.ordinary_code_run(index) else {
            return;
        };
        self.clear_cross_block_selection();
        self.opening_code_fence = None;
        let adjacent = if before {
            start.checked_sub(1)
        } else {
            Some(end + 1)
        };
        if let Some(target) = adjacent.filter(|&target| {
            self.blocks.get(target).is_some_and(|block| {
                block.kind == BlockKind::Paragraph && block.indent() == self.blocks[index].indent()
            })
        }) {
            self.focus_block(
                target,
                if before {
                    CursorPlacement::End
                } else {
                    CursorPlacement::Start
                },
            );
            return;
        }
        let target = if before { start } else { end + 1 };
        let mut paragraph = Block::paragraph("");
        paragraph.set_indent(self.blocks[index].indent());
        self.blocks.insert(target, paragraph);
        self.code_keyboard_edited();
        self.focus_block(target, CursorPlacement::Start);
    }

    fn code_keyboard_edited(&mut self) {
        self.edit_pending = true;
        self.commit_pending = true;
        self.structure_dirty = true;
        self.dirty = true;
    }

    #[expect(
        clippy::too_many_lines,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        reason = "one cohesive keyboard transaction operates on an already validated inclusive code run"
    )]
    fn handle_code_keyboard(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        let WindowEvent::KeyboardInput { event, .. } = event else {
            return false;
        };
        if !self.is_focused || event.state != ElementState::Pressed {
            return false;
        }
        let Some(index) = self.focused else {
            return false;
        };
        let Some((start, end)) = self.ordinary_code_run(index) else {
            return false;
        };
        let modifiers = ctx.modifiers.state();
        if modifiers.alt_key() {
            return false;
        }
        let command = modifiers.control_key() || modifiers.super_key();
        if command
            && matches!(&event.logical_key, Key::Character(key) if key.eq_ignore_ascii_case("v"))
        {
            if let Some(text) = clipboard_paste() {
                if self.document_selection.is_none() {
                    let line = &self.blocks[index].line;
                    let (start, end) = line
                        .selection_range()
                        .unwrap_or_else(|| (line.cursor_pos(), line.cursor_pos()));
                    self.document_selection = Some(DocumentSelection {
                        anchor: DocumentPosition {
                            block: index,
                            byte: start,
                        },
                        cursor: DocumentPosition {
                            block: index,
                            byte: end,
                        },
                    });
                }
                self.replace_document_selection(&text);
            }
            *ctx.handled = true;
            return true;
        }
        if command
            && modifiers.shift_key()
            && matches!(&event.logical_key, Key::Character(key) if key.eq_ignore_ascii_case("c"))
        {
            self.copy_code_run(start, end);
            *ctx.handled = true;
            return true;
        }
        if event.logical_key == Key::Named(NamedKey::Enter) && command {
            self.exit_code_run(index, modifiers.shift_key());
            *ctx.handled = true;
            return true;
        }
        if command {
            return false;
        }
        if event.logical_key == Key::Named(NamedKey::Tab) {
            let selection = self.document_selection;
            let local_selection = self.blocks[index].line.selection_range();
            let (first, last) = selection.map_or((index, index), |selection| {
                let (first, last) = selection.ordered();
                (
                    first.block,
                    if last.byte == 0 && last.block > first.block {
                        last.block - 1
                    } else {
                        last.block
                    },
                )
            });
            if first < start || last > end {
                return false;
            }
            let whole_lines =
                selection.is_some() || local_selection.is_some() || modifiers.shift_key();
            let mut changes = Vec::new();
            for line_index in first..=last {
                let line = &mut self.blocks[line_index].line;
                let old_cursor = line.cursor_pos();
                let mut text = line.value().to_owned();
                let (at, removed, inserted) = if modifiers.shift_key() {
                    let removed = if text.starts_with('\t') {
                        1
                    } else {
                        text.bytes()
                            .take(4)
                            .take_while(|byte| *byte == b' ')
                            .count()
                    };
                    text.drain(..removed);
                    (0, removed, 0)
                } else {
                    let at = if whole_lines {
                        0
                    } else {
                        text.floor_char_boundary(old_cursor)
                    };
                    text.insert_str(at, "    ");
                    (at, 0, 4)
                };
                if removed > 0 || inserted > 0 {
                    line.set_text(&text);
                    line.set_cursor_pos(if old_cursor >= at {
                        old_cursor.saturating_sub(removed) + inserted
                    } else {
                        old_cursor
                    });
                }
                changes.push((line_index, removed, inserted));
            }
            let adjust = |position: DocumentPosition| {
                let byte = changes
                    .iter()
                    .find(|(line, _, _)| *line == position.block)
                    .map_or(position.byte, |(_, removed, inserted)| {
                        position.byte.saturating_sub(*removed) + inserted
                    });
                DocumentPosition { byte, ..position }
            };
            if let Some(selection) = selection {
                let anchor = adjust(selection.anchor);
                let cursor = adjust(selection.cursor);
                self.paint_cross_block_selection(
                    anchor.block,
                    anchor.byte,
                    cursor.block,
                    cursor.byte,
                );
                self.kbd_sel_anchor = Some((anchor.block, anchor.byte));
            } else if let Some((a, b)) = local_selection {
                let a = adjust(DocumentPosition {
                    block: index,
                    byte: a,
                })
                .byte;
                let b = adjust(DocumentPosition {
                    block: index,
                    byte: b,
                })
                .byte;
                self.blocks[index].line.inner_mut().set_selection(a, b);
            }
            if changes
                .iter()
                .any(|(_, removed, inserted)| removed + inserted > 0)
            {
                self.code_keyboard_edited();
            }
            *ctx.handled = true;
            return true;
        }
        if self.document_selection.is_none() && self.blocks[index].line.selection_range().is_none()
        {
            if event.logical_key == Key::Named(NamedKey::Enter)
                && !modifiers.shift_key()
                && index == end
                && self.blocks[index].text().trim().is_empty()
            {
                self.try_convert_to(index, BlockKind::Paragraph);
                self.blocks[index].line.set_text("");
                self.blocks[index].line.set_cursor_pos(0);
                self.code_keyboard_edited();
                *ctx.handled = true;
                return true;
            }
            if event.logical_key == Key::Named(NamedKey::Backspace)
                && index == start
                && self.blocks[index].line.cursor_pos() == 0
            {
                if self.blocks[index].text().is_empty() {
                    self.try_convert_to(index, BlockKind::Paragraph);
                    self.code_keyboard_edited();
                }
                *ctx.handled = true;
                return true;
            }
        }
        false
    }

    fn handle_opening_code_fence(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        if !self.is_focused {
            self.opening_code_fence = None;
            return false;
        }
        let Some((id, expected_language)) = self.opening_code_fence.clone() else {
            return false;
        };
        let Some(index) = self.focused.filter(|index| {
            self.blocks.get(*index).is_some_and(|block| {
                block.id == id
                    && block.text().is_empty()
                    && block.kind
                        == (BlockKind::CodeBlock {
                            lang: expected_language.clone(),
                        })
            })
        }) else {
            self.opening_code_fence = None;
            return false;
        };
        let mut language = expected_language.unwrap_or_default();
        match event {
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if matches!(
                    event.logical_key,
                    Key::Named(
                        NamedKey::Shift
                            | NamedKey::Control
                            | NamedKey::Alt
                            | NamedKey::Super
                            | NamedKey::CapsLock
                    )
                ) {
                    return false;
                }
                if ctx.modifiers.state().control_key()
                    || ctx.modifiers.state().super_key()
                    || ctx.modifiers.state().alt_key()
                {
                    self.opening_code_fence = None;
                    return false;
                }
                match &event.logical_key {
                    Key::Named(NamedKey::Enter | NamedKey::Tab) => {
                        self.opening_code_fence = None;
                        *ctx.handled = true;
                        return true;
                    }
                    Key::Named(NamedKey::Backspace) => {
                        if language.pop().is_none() {
                            self.try_convert_to(index, BlockKind::Paragraph);
                            let Some(block) = self.blocks.get_mut(index) else {
                                return false;
                            };
                            block.line.set_text("``");
                            block.line.set_cursor_pos(2);
                            self.opening_code_fence = None;
                            self.edit_pending = true;
                            self.commit_pending = true;
                            *ctx.handled = true;
                            return true;
                        }
                    }
                    Key::Character(text) if text.chars().all(is_fence_language_character) => {
                        language.push_str(text);
                    }
                    _ => {
                        self.opening_code_fence = None;
                        return false;
                    }
                }
            }
            WindowEvent::Ime(winit::event::Ime::Commit(text))
                if text.chars().all(is_fence_language_character) =>
            {
                language.push_str(text);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            }
            | WindowEvent::Focused(false) => {
                self.opening_code_fence = None;
                return false;
            }
            _ => return false,
        }
        let lang = (!language.is_empty()).then_some(language);
        let Some(block) = self.blocks.get_mut(index) else {
            return false;
        };
        block.kind = BlockKind::CodeBlock { lang: lang.clone() };
        self.opening_code_fence = Some((id, lang));
        self.structure_dirty = true;
        self.dirty = true;
        self.edit_pending = true;
        self.commit_pending = true;
        *ctx.handled = true;
        true
    }
}

impl BlockEditor {
    fn edit_table_structure(
        &mut self,
        index: usize,
        row: usize,
        column: usize,
        command: &str,
    ) -> bool {
        let Some(block) = self.blocks.get(index) else {
            return false;
        };
        if !matches!(block.kind, BlockKind::Table { .. }) {
            return false;
        }
        let Some(edit) = tilo_doc::table_source::TableEdit::named(command) else {
            return false;
        };
        let Some(tilo_doc::table_source::Restructured {
            source: updated,
            rows,
            focus: (focus_row, focus_column),
        }) = tilo_doc::table_source::restructured(block.text(), row, column, edit)
        else {
            return false;
        };
        let Some(block) = self.blocks.get_mut(index) else {
            return false;
        };
        block.line.set_text(&updated);
        let block_id = block.id.clone();
        let visual = matches!(block.kind, BlockKind::Table { visual: true });
        for table in self.table_editors.values_mut() {
            table.blur_projection();
        }
        let projected = if visual {
            let table = self
                .table_editors
                .entry(block_id.clone())
                .or_insert_with(|| {
                    crate::block_editor_table::DocumentTable::new(format!("table-{block_id}"))
                });
            let decoded: Vec<Vec<String>> = rows
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|value| decode_table_cell(&value))
                        .collect()
                })
                .collect();
            table.project_cells(&decoded);
            table.focus_projected_cell(focus_row, focus_column)
        } else {
            false
        };
        self.clear_cross_block_selection();
        for (block_index, block) in self.blocks.iter_mut().enumerate() {
            block.line.set_focus(!projected && block_index == index);
        }
        self.focused = Some(index);
        self.is_focused = true;
        self.edit_pending = true;
        self.commit_pending = true;
        self.structure_dirty = true;
        self.dirty = true;
        true
    }

    fn apply_table_cell_edit(
        &mut self,
        index: usize,
        row: usize,
        column: usize,
        value: &str,
    ) -> bool {
        let Some(block) = self.blocks.get(index) else {
            return false;
        };
        if !matches!(block.kind, BlockKind::Table { .. }) {
            return false;
        }
        let Some(source) = tilo_doc::table_source::with_cell(block.text(), row, column, value)
        else {
            return false;
        };
        if self
            .blocks
            .get(index)
            .is_some_and(|block| block.text() == source)
        {
            return false;
        }
        if let Some(block) = self.blocks.get_mut(index) {
            // The line measures the table from its text, so a cell that now
            // wraps relayouts the editor; no widget came or went, so the
            // tree is not rebuilt (which would repaint the window per key).
            block.line.set_text(&source);
            block.line.forget_stacked_height();
        }
        self.table_relayout = true;
        self.edit_pending = true;
        self.commit_pending = true;
        self.dirty = true;
        true
    }

    fn handle_visual_table_event(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        let mut toggle = None;
        let mut structural = None;
        for (id, control) in &mut self.table_mode_controls {
            control.button.handle_event(event, ctx);
            control.add_row.handle_event(event, ctx);
            control.add_column.handle_event(event, ctx);
            // These controls publish their press; the editor hosts them,
            // so the presses are answered here, before the toggle and the
            // structure they ask for are taken.
            let path = ctx.path;
            for button in [
                &mut control.button,
                &mut control.add_row,
                &mut control.add_column,
            ] {
                tilo_ui_controls::widget::resources::start_pending_control_invocations(
                    button,
                    &mut ctx.edits(),
                    path,
                );
            }
            if control.requested.replace(false) {
                toggle = Some(id.clone());
            }
            if let Some(row) = control.structure.take() {
                structural = Some((id.clone(), row));
            }
        }
        if let Some((id, add_row)) = structural
            && let Some(index) = self.blocks.iter().position(|block| block.id == id)
        {
            let (row, column) = self
                .table_editors
                .get(&id)
                .and_then(crate::block_editor_table::DocumentTable::projected_focus)
                .unwrap_or((0, 0));
            self.edit_table_structure(
                index,
                row,
                column,
                if add_row {
                    "table-add-row"
                } else {
                    "table-add-column"
                },
            );
            return true;
        }
        if let Some(id) = toggle
            && let Some(index) = self.blocks.iter().position(|block| block.id == id)
        {
            self.toggle_table_mode(index, false);
            return true;
        }
        if *ctx.handled {
            return true;
        }
        let mut change = None;
        let mut focused = None;
        let mut exit = None;
        for (index, block) in self.blocks.iter().enumerate() {
            if let Some(table) = self.table_editors.get_mut(&block.id) {
                if let Some((row, column, value)) = table.handle_projected_event(event, ctx) {
                    change = Some((index, row, column, value));
                }
                if table.projected_focus().is_some() {
                    focused = Some(index);
                }
                if let Some(down) = table.take_projection_exit() {
                    exit = Some((index, down));
                }
            }
        }
        // A pointer move repaints a table's controls whose hover it changed
        // and a focused cell it may drag a selection in. A move that reaches
        // neither repaints nothing here, so a hand resting on the mouse over
        // a note costs no frame and no accessibility walk.
        if matches!(event, WindowEvent::CursorMoved { .. })
            && (focused.is_some()
                || self.table_mode_controls.values().any(|control| {
                    control.button.needs_redraw()
                        || control.button.needs_animation_frame()
                        || (control.add_row.needs_redraw()
                            || control.add_row.needs_animation_frame())
                        || (control.add_column.needs_redraw()
                            || control.add_column.needs_animation_frame())
                }))
        {
            self.dirty = true;
        }
        if let Some(index) = focused {
            self.clear_cross_block_selection();
            self.focused = Some(index);
            self.is_focused = true;
            for block in &mut self.blocks {
                block.line.set_focus(false);
            }
            self.dirty = true;
        }
        if let Some((index, row, column, value)) = change {
            self.apply_table_cell_edit(index, row, column, &value);
        }
        if let Some((index, down)) = exit {
            let at_boundary = if down {
                index.saturating_add(1) == self.blocks.len()
            } else {
                index == 0
            };
            if at_boundary {
                self.focused = None;
                self.is_focused = false;
                if matches!(event, WindowEvent::KeyboardInput { event, .. } if matches!(event.logical_key, Key::Named(NamedKey::Tab)))
                {
                    *ctx.handled = false;
                }
            } else {
                self.focus_adjacent_visual_row(index, down);
            }
        }
        exit.is_some() || *ctx.handled
    }

    fn toggle_table_mode(&mut self, index: usize, semantic: bool) -> bool {
        let Some(BlockKind::Table { visual }) =
            self.blocks.get(index).map(|block| block.kind.clone())
        else {
            return false;
        };
        if semantic {
            self.begin_edit();
        }
        let changed = self.try_convert_to(index, BlockKind::Table { visual: !visual });
        if semantic {
            let ops = self.take_edit_ops();
            self.pending_semantic_ops.extend(ops);
        }
        if visual {
            self.focus_block(index, CursorPlacement::Start);
        }
        changed
    }

    /// A wrapped editor owns one selection and preferred column across all
    /// paragraphs. Child inputs must not independently extend a stale band.
    fn handle_visual_arrow(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) -> bool {
        use winit::event::ElementState;
        let WindowEvent::KeyboardInput { event, .. } = event else {
            return false;
        };
        let modifiers = ctx.modifiers.state();
        if !self.wrap_lines
            || !self.is_focused
            || event.state != ElementState::Pressed
            || modifiers.control_key()
            || modifiers.super_key()
            || modifiers.alt_key()
        {
            return false;
        }
        let down = match event.logical_key {
            Key::Named(NamedKey::ArrowDown) => true,
            Key::Named(NamedKey::ArrowUp) => false,
            _ => return false,
        };
        let Some(source) = self.focused else {
            return false;
        };
        let Some(block) = self.blocks.get(source) else {
            return false;
        };
        let input = block.line.inner();
        let caret = input.caret_position();
        let goal = input.vertical_goal_x();
        let local_anchor = block
            .line
            .selection_range()
            .map_or(
                caret.byte,
                |(start, end)| {
                    if caret.byte == start { end } else { start }
                },
            );
        let anchor = self
            .document_selection
            .map(|selection| (selection.anchor.block, selection.anchor.byte))
            .or(self.kbd_sel_anchor)
            .unwrap_or((source, local_anchor));
        let within = input.has_visual_row(down);
        if within {
            if let Some(block) = self.blocks.get_mut(source) {
                block.line.inner_mut().move_visual_row(down);
            }
        } else {
            self.focus_adjacent_visual_row(source, down);
        }
        let target = self.focused.unwrap_or(source);
        let Some(position) = self
            .blocks
            .get(target)
            .map(|block| block.line.inner().caret_position())
        else {
            return false;
        };
        if modifiers.shift_key() {
            self.kbd_sel_anchor = Some(anchor);
            self.paint_cross_block_selection(anchor.0, anchor.1, target, position.byte);
            if let Some(block) = self.blocks.get_mut(target) {
                let local_anchor = match target.cmp(&anchor.0) {
                    std::cmp::Ordering::Equal => anchor.1,
                    std::cmp::Ordering::Greater => 0,
                    std::cmp::Ordering::Less => block.line.value().len(),
                };
                block
                    .line
                    .inner_mut()
                    .set_selection_at(local_anchor, position);
            }
        } else {
            self.kbd_sel_anchor = None;
        }
        if let Some(block) = self.blocks.get_mut(target) {
            block.line.inner_mut().set_vertical_goal_x(goal);
        }
        self.dirty = true;
        *ctx.handled = true;
        true
    }

    fn apply_signal(&mut self, idx: usize, sig: &LineSignal) {
        match sig {
            LineSignal::Enter { split_at } => {
                if self.split_code_with_indent(idx, *split_at) {
                    return;
                }
                if self.exit_empty_outline_block(idx) {
                    return;
                }
                if !self.insert_table_newline(idx, *split_at) {
                    self.split_at_cursor(idx, *split_at);
                }
            }
            LineSignal::SoftNewline { split_at } => {
                if self.split_code_with_indent(idx, *split_at) {
                    return;
                }
                if self.insert_table_newline(idx, *split_at) {
                    return;
                }
                self.split_at_cursor(idx, *split_at);
                let new_idx = idx.saturating_add(1);
                if let Some(b) = self.blocks.get_mut(new_idx) {
                    b.soft_break = true;
                }
            }
            LineSignal::BackspaceAtStart => {
                if self.blocks.get(idx).is_some_and(|block| block.indent() > 0) {
                    self.try_indent(idx, -1);
                    return;
                }
                if self.blocks.get(idx).is_some_and(|block| {
                    matches!(
                        block.kind,
                        BlockKind::Heading(_) | BlockKind::Quote | BlockKind::Callout(_)
                    ) || block.kind.supports_indent()
                }) {
                    self.try_convert_to(idx, BlockKind::Paragraph);
                    self.edit_pending = true;
                    self.commit_pending = true;
                    return;
                }
                if idx == 0 {
                    return;
                }
                let block_empty = self
                    .blocks
                    .get(idx)
                    .is_some_and(|b| b.line.value().is_empty());
                if block_empty {
                    self.delete_empty(idx);
                } else {
                    self.merge_with_previous(idx);
                }
            }
            LineSignal::ArrowUp => {
                self.kbd_sel_anchor = None;
                if idx > 0 {
                    self.focus_adjacent_visual_row(idx, false);
                }
            }
            LineSignal::ArrowDown => {
                self.kbd_sel_anchor = None;
                let next_idx = idx.saturating_add(1);
                if next_idx < self.blocks.len() {
                    self.focus_adjacent_visual_row(idx, true);
                }
            }
            LineSignal::SelectBlockUp { caret } => {
                self.extend_block_selection(idx, *caret, -1);
            }
            LineSignal::SelectBlockDown { caret } => {
                self.extend_block_selection(idx, *caret, 1);
            }
            LineSignal::LinkOpen { open_at } => {
                self.link_popover
                    .set_anchor(self.fallback_popover_anchor(idx));
                self.link_popover.set_filter("");
                self.link_popover.set_visible(true);
                self.link_open_at = Some(*open_at);
                let caret = self
                    .blocks
                    .get(idx)
                    .map_or(*open_at, |block| block.line.cursor_pos());
                self.link_anchor_caret = Some((idx, caret));
            }
        }
    }

    fn split_code_with_indent(&mut self, index: usize, split: usize) -> bool {
        if self.ordinary_code_run(index).is_none() {
            return false;
        }
        let Some(block) = self.blocks.get(index) else {
            return false;
        };
        let text = block.text();
        let split = text.floor_char_boundary(split);
        let indent: String = text
            .get(..split)
            .unwrap_or_default()
            .chars()
            .take_while(|character| matches!(character, ' ' | '\t'))
            .collect();
        self.split_at_cursor(index, split);
        let Some(line) = self
            .blocks
            .get_mut(index.saturating_add(1))
            .map(|block| &mut block.line)
        else {
            return false;
        };
        let text = format!("{indent}{}", line.value());
        line.set_text(&text);
        line.set_cursor_pos(indent.len());
        self.code_keyboard_edited();
        true
    }

    fn focus_adjacent_visual_row(&mut self, source: usize, down: bool) {
        let target = if down {
            (source.saturating_add(1)..self.blocks.len()).find(|&index| {
                self.blocks
                    .get(index)
                    .is_some_and(|block| block.kind.is_editable())
            })
        } else {
            (0..source).rev().find(|&index| {
                self.blocks
                    .get(index)
                    .is_some_and(|block| block.kind.is_editable())
            })
        };
        let Some(target) = target else {
            return;
        };
        if self
            .blocks
            .get(target)
            .is_some_and(|block| matches!(block.kind, BlockKind::Table { visual: true }))
        {
            self.focus_block(
                target,
                if down {
                    CursorPlacement::Start
                } else {
                    CursorPlacement::End
                },
            );
            return;
        }
        if self.wrap_lines {
            let Some(block) = self.blocks.get(source) else {
                return;
            };
            let x = block.line.inner().vertical_goal_x();
            let Some(block) = self.blocks.get(target) else {
                return;
            };
            let rect = block.line.get_rect();
            let point = Point::new(x, if down { rect.y0 + 9.0 } else { rect.y1 - 9.0 });
            let position = block.line.inner().position_at_point(point);
            self.focus_block(target, CursorPlacement::Byte(position.byte));
            if let Some(block) = self.blocks.get_mut(target) {
                block.line.inner_mut().set_caret_position(position);
                block.line.inner_mut().set_vertical_goal_x(x);
            }
        } else {
            self.focus_block(
                target,
                if down {
                    CursorPlacement::Start
                } else {
                    CursorPlacement::End
                },
            );
        }
    }

    fn insert_table_newline(&mut self, idx: usize, split_at: usize) -> bool {
        let Some(block) = self.blocks.get_mut(idx) else {
            return false;
        };
        if !matches!(block.kind, BlockKind::Table { visual: false }) {
            return false;
        }
        let source = block.text();
        let split_at = source.floor_char_boundary(split_at);
        let Some((before, after)) = source.split_at_checked(split_at) else {
            return false;
        };
        let mut updated = String::with_capacity(source.len().saturating_add(1));
        updated.push_str(before);
        updated.push('\n');
        updated.push_str(after);
        block.line.set_text(&updated);
        block.line.set_cursor_pos(split_at.saturating_add(1));
        self.dirty = true;
        self.edit_pending = true;
        true
    }

    fn exit_empty_outline_block(&mut self, idx: usize) -> bool {
        let Some(block) = self.blocks.get(idx) else {
            return false;
        };
        if !block.text().is_empty() {
            return false;
        }
        if matches!(block.kind, BlockKind::Paragraph) && block.indent() > 0 {
            if self.continues_list_item(idx) {
                if let Some(block) = self.blocks.get_mut(idx) {
                    block.set_indent(0);
                }
                self.restack();
                self.slash_structure_changed();
                return true;
            }
            return self.try_indent(idx, -1);
        }
        if block.kind.supports_indent()
            && matches!(
                block.kind,
                BlockKind::Bullet { .. } | BlockKind::Numbered { .. } | BlockKind::Checklist { .. }
            )
            && block.indent() < MAX_LIST_INDENT
            && self.follows_list_item_at(idx, block.indent())
        {
            let depth = block.indent().saturating_add(1);
            let converted = self.try_convert_to(idx, BlockKind::Paragraph);
            if let Some(block) = self.blocks.get_mut(idx) {
                block.set_indent(depth);
            }
            self.restack();
            self.slash_structure_changed();
            let _ = converted;
            return true;
        }
        let next = match &block.kind {
            BlockKind::Bullet { indent } if *indent > 0 => BlockKind::Bullet {
                indent: indent.saturating_sub(1),
            },
            BlockKind::Numbered { indent } if *indent > 0 => BlockKind::Numbered {
                indent: indent.saturating_sub(1),
            },
            BlockKind::Checklist { indent, .. } if *indent > 0 => BlockKind::Checklist {
                indent: indent.saturating_sub(1),
                done: false,
            },
            BlockKind::Bullet { .. }
            | BlockKind::Numbered { .. }
            | BlockKind::Checklist { .. }
            | BlockKind::Quote
            | BlockKind::Callout(_) => BlockKind::Paragraph,
            _ => return false,
        };
        self.try_convert_to(idx, next)
    }

    fn follows_list_item_at(&self, idx: usize, depth: u8) -> bool {
        let Some(previous) = idx.checked_sub(1).and_then(|i| self.blocks.get(i)) else {
            return false;
        };
        let is_item = matches!(
            previous.kind,
            BlockKind::Bullet { .. } | BlockKind::Numbered { .. } | BlockKind::Checklist { .. }
        );
        (is_item && previous.indent() >= depth)
            || (matches!(previous.kind, BlockKind::Paragraph) && previous.indent() > depth)
    }

    fn continues_list_item(&self, idx: usize) -> bool {
        let Some(depth) = self.blocks.get(idx).map(Block::indent) else {
            return false;
        };
        self.blocks
            .iter()
            .take(idx)
            .rev()
            .find(|block| block.indent() < depth)
            .is_some_and(|block| {
                matches!(
                    block.kind,
                    BlockKind::Bullet { .. }
                        | BlockKind::Numbered { .. }
                        | BlockKind::Checklist { .. }
                )
            })
    }
}

#[cfg(test)]
#[path = "block_editor_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "block_editor_structure_tests.rs"]
mod structure_tests;

#[cfg(test)]
#[path = "block_editor_access_tests.rs"]
mod access_tests;

#[cfg(test)]
#[path = "block_editor_find_tests.rs"]
mod find_tests;

mod event_routing;
