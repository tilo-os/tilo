//! Text input: a field for single-line or wrapping text, with a caret, selection,
//! completion and spelling. Its edits splice the text it shows.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use tilo_process_services::time::Instant;
use tilo_sort::CompactSort as _;
use tilo_ui_base::i18n::widget_text;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::{widget::AppModel, widget::ModelPath};

use crate::widget::code_editor::{Highlighter, Span};
use crate::widget::context_menu::ContextMenu;
use crate::widget::control_size::ControlSize;
use crate::widget::mention_picker::MentionCandidate;
use crate::widget::text_completion::{CompletionKey, CompletionList, TextCompletion};
use automerge::{AutoCommit, ObjId, ReadDoc};
use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
#[cfg(feature = "model")]
use tilo_resource::{TextEdit, text::splice_between};
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::text_break::line_break_opportunities;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{gesture::DragSelect, gesture::Granularity};
use tilo_ui_base::{ime::Capitalization, ime::InputContent, ime::InputPurpose};
use tilo_ui_base::{presence::PathSegment, presence::PresenceKey};
use tilo_ui_base::{richtext::RichSpan, richtext::RichTextLayout, richtext::TextAlign};
use tilo_ui_base::{text_break::grapheme_indices, text_break::graphemes};
use tilo_ui_base::{
    text_edit::CaretWord, text_edit::Edit, text_edit::EditCore, text_edit::Motion,
    text_edit::TypingRun,
};
use tilo_ui_base::{
    text_render::FontChoice, text_render::TextKind, text_render::TextRenderer,
    text_render::TextScaling, text_render::TextStyle, text_render::TextWeight,
};
use tilo_ui_base::{
    text_selection::TextAffinity, text_selection::TextPosition, text_selection::clipboard_copy,
    text_selection::clipboard_copy_primary, text_selection::clipboard_paste_primary,
    text_selection::extend_span_drag, text_selection::grapheme_boundary_at_or_before,
    text_selection::line_boundaries, text_selection::word_boundaries,
};
use tilo_ui_base::{tokens::SyntaxPalette, tokens::TextRole};
use tilo_ui_base::{
    widget::ActionEmitter, widget::ControlBindingKind, widget::ControlBindingMetadata,
};
use tilo_ui_paint::color_compat::ColorCompat;
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, RoundedRect, Stroke};
use vello::peniko::BlendMode;
use winit::event::{ElementState, KeyEvent, Modifiers, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};
use zeroize::Zeroize;

/// How a field's message under it reads: a hint (`neutral`) or what the field refused (`error`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageTone {
    #[default]
    Neutral,
    Error,
}

tilo_ui_base::choice!(MessageTone, "MessageTone", {
    Neutral => "neutral",
    Error => "error",
});

#[path = "text_input_preparation.rs"]
mod preparation;
use preparation::Preparation;

/// Widths besides the current one whose shaped paragraph a multiline field
/// keeps: a layout pass measures at most three (min-content, max-content and
/// the final width).
const MAX_ALTERNATE_LAYOUTS: usize = 2;

struct AlternateLayout {
    layout: RichTextLayout,
    preparation: Option<Preparation>,
    signature: u64,
}

#[path = "text_input_damage.rs"]
mod damage;
#[path = "text_input_reveal.rs"]
mod reveal;
#[path = "text_input_scroll.rs"]
mod scroll;
#[path = "text_input_single_line.rs"]
mod single_line;
use reveal::RevealToggle;

#[path = "text_input_spelling.rs"]
mod spelling;
use spelling::{
    Autocorrection, AutocorrectionPreview, PersonalSpelling, PreviewKey, SPELL_EDIT_SETTLE,
    is_autocorrect_boundary,
};

#[path = "text_input_menu.rs"]
mod menu;
use menu::CtxAction;

#[path = "text_input_input.rs"]
mod input;

#[path = "text_input_written.rs"]
mod written;

#[path = "text_input_report.rs"]
mod report;
use report::Edited;

pub fn paint_invalid_edge(scene: &mut Scene, transform: Affine, field: Rect, theme: &Theme) {
    scene.stroke(
        &vello::kurbo::Stroke::new(1.5),
        transform,
        theme.tokens.colors.semantic.danger,
        None,
        &vello::kurbo::RoundedRect::from_rect(
            field,
            tilo_ui_base::chrome::ChromeRole::Control.radius(theme, field.height()),
        ),
    );
}

pub fn paint_preedit_underline(
    scene: &mut Scene,
    transform: Affine,
    segment: vello::kurbo::Line,
    theme: &tilo_ui_base::Theme,
) {
    scene.stroke(
        &Stroke::new(theme.caret_width / 2.0),
        transform,
        theme.tokens.colors.text_primary,
        None,
        &segment,
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RegisteredTextAction {
    id: String,
    label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextActionRequest {
    pub id: String,
    pub text: String,
    pub range: (usize, usize),
}

impl TextActionRequest {
    #[must_use]
    pub fn result(&self, replacement: impl Into<String>) -> TextActionResult {
        TextActionResult {
            range: self.range,
            original: self.text.clone(),
            replacement: replacement.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextActionResult {
    pub range: (usize, usize),
    pub original: String,
    pub replacement: String,
}

/// What a menu offers on the misspelled word a field has selected: the word itself, where it
/// stands, the corrections the dictionary suggests, and whether the person may keep it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellingMenu {
    pub word: String,
    /// The word's byte range in the field's text.
    pub start: usize,
    pub end: usize,
    /// Corrections, the likeliest first.
    pub suggestions: Vec<String>,
    /// Whether the person's own dictionary is readable, so "Add to dictionary" can work.
    pub can_add: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextInputKind {
    #[default]
    Prose,
    Name,
    Search,
    Username,
    Email,
    Url,
    Path,
    Code,
    Number,
    Phone,
    Pin,
    Password,
    Secret,
}

impl TextInputKind {
    fn checks_spelling(self) -> bool {
        matches!(self, Self::Prose)
    }

    /// What a field of this kind offers inline unless its owner says
    /// otherwise. Prose and a name are written, so both triggers are
    /// offered; a search query, a handle, an address, a path and code are
    /// matched or parsed, so `:` and `@` there are syntax.
    fn default_completion(self) -> TextCompletion {
        match self {
            Self::Prose | Self::Name => TextCompletion::ALL,
            _ => TextCompletion::PLAIN,
        }
    }

    fn refuses_completion(self) -> bool {
        matches!(self.text_kind(), TextKind::Secret | TextKind::Numeric)
    }

    #[must_use]
    pub const fn text_kind(self) -> TextKind {
        match self {
            Self::Prose | Self::Name | Self::Search => TextKind::Prose,
            Self::Username | Self::Email | Self::Path => TextKind::Identifier,
            Self::Url => TextKind::Url,
            Self::Code => TextKind::Code,
            Self::Number | Self::Phone | Self::Pin => TextKind::Numeric,
            Self::Password | Self::Secret => TextKind::Secret,
        }
    }

    /// What a field of this kind asks of an input method, before the
    /// field's own overrides. Prose asks for nothing beyond the input
    /// method's defaults, so ordinary text keeps the prediction and
    /// capitalisation it always had.
    #[must_use]
    pub const fn input_content(self) -> InputContent {
        let mut content = match self {
            Self::Prose | Self::Path | Self::Code => InputContent::TEXT,
            Self::Name => InputContent::of(InputPurpose::Name),
            Self::Search => InputContent::of(InputPurpose::Search),
            Self::Username => InputContent::of(InputPurpose::Text),
            Self::Email => InputContent::of(InputPurpose::Email),
            Self::Url => InputContent::of(InputPurpose::Url),
            Self::Number => InputContent::of(InputPurpose::Number),
            Self::Phone => InputContent::of(InputPurpose::Phone),
            Self::Pin => InputContent::of(InputPurpose::Pin),
            Self::Password | Self::Secret => InputContent::PASSWORD,
        };
        match self {
            Self::Name => content.hints.capitalization = Capitalization::Words,
            Self::Username | Self::Email | Self::Url => content.hints.lowercase = true,
            _ => {}
        }
        content
    }
}

const LINE_HEIGHT_RATIO: f32 = 1.25;
pub const ML_PAD_X: f64 = 10.0;
const ML_PAD_Y: f64 = 8.0;
const GUTTER_DIGIT_RATIO: f64 = 0.62;
const GUTTER_PAD_L: f64 = 8.0;
const GUTTER_PAD_R: f64 = 12.0;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum DragUnit {
    Char,
    Word,
    Line,
}

type TextChangeCallback = Box<dyn FnMut(&str)>;

type LocateText = Box<dyn Fn(&AutoCommit) -> Option<ObjId>>;

/// Complete committed-text runs for an unmasked single line. Decorations use
/// byte ranges in that same text; IME insertion remaps them only for display.
#[derive(Clone, Debug, Default)]
pub struct SingleLineAttributes {
    pub spans: Vec<RichSpan>,
    pub underlines: Vec<(usize, usize)>,
    pub strikes: Vec<(usize, usize)>,
    pub chips: Vec<(usize, usize)>,
    pub links: Vec<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PromptFit {
    pub shown: String,
    pub width: f32,
    pub limit: f32,
}

/// A field that prompts while it holds nothing, reporting what it painted and whether that fit
/// ([`PromptFit`]): the prompt a field cannot elide — wrapped in a field that cannot wrap, or
/// run past a field narrower than it — is text a person reads cut off mid-word.
pub trait PlaceholderFit {
    fn placeholder_fit(&self) -> Option<PromptFit>;
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent widget-configuration or ephemeral-UI-state flag (hover/focus/drag/dirty/secret/etc), not a state machine; grouping them would misrepresent orthogonal concerns and ripple through every accessor in this file"
)]
pub struct TextInput {
    id: String,
    path: Vec<PathSegment>,
    rect: Rect,
    is_hovered: bool,
    invalid: bool,
    change: Option<(tilo_ui_base::component::Person, String)>,
    is_focused: bool,
    caret_paint_suppressed: bool,
    host_shows_text: bool,
    ml_caret: Option<(Rect, RoundedRect)>,
    text: String,
    pending_paste: Option<PendingPaste>,
    /// Caret, selection (always on grapheme boundaries), the IME composition, and the optional
    /// per-character admission rule for domain-specific fields (a spreadsheet cell-reference box,
    /// say), which applies to keyboard, IME, paste, accessibility and programmatic insertion alike.
    /// The composition shows only in the display layout, never through value, clipboard, CRDT or
    /// a11y.
    core: EditCore,
    typing: TypingRun,
    is_dragging: bool,
    drag_unit: DragUnit,
    drag_anchor_span: (usize, usize),
    drag_select: DragSelect,
    /// An edit waits for the owner to take it ([`Self::take_dirty`]): the
    /// notification is not a pending paint, so it never asks for a frame.
    /// Cleared on `take_dirty()`/`set_text()` — a programmatic write isn't a user edit.
    dirty: bool,
    repaint: bool,
    /// The field was placed somewhere else since the last frame drew it.
    /// What it paints is as it was, so a frame is due for where it stands,
    /// not for what it draws: a host that keeps a field's drawing moves it
    /// there instead of painting it again.
    moved: bool,
    focus_wanted: bool,
    /// The title of the document the window is for ([`Self::as_title`]).
    title: bool,
    on_change: Option<TextChangeCallback>,
    action: Option<ActionEmitter<Edited>>,
    last_notified_text: String,
    local_state: Option<tilo_ui_base::local_state::LocalBinding<String>>,
    layout_dirty: bool,
    /// How tall each line of multiline text stands, as a multiple of the type's size: the
    /// default leading (1.25) until a document asks for single, 1.5 or double spacing.
    line_height_ratio: f32,
    /// Optional local-only mirror for secrets and other values that must not
    /// enter an Automerge history. The owner controls its lifetime and can
    /// zero/clear it immediately after use.
    external_buffer: Option<Arc<Mutex<String>>>,
    last_mouse_pos: Point,
    char_x_positions: Vec<f64>,
    single_layout: Option<RichTextLayout>,
    single_attributes: Option<SingleLineAttributes>,
    /// The signature [`Self::single_attributes`] was hashed to when it was
    /// set: what it is compared against, so a line whose attributes hold is
    /// not hashed again for every frame drawn.
    single_attributes_signature: Option<u64>,
    single_origin: Point,
    shaped_layout_signature: u64,
    shaped_preparation: Option<Preparation>,
    shaped_layout_epoch: Option<Arc<()>>,
    layout_syntax: Option<SyntaxPalette>,
    /// The multiline paragraph at the other widths one layout pass measures (Taffy asks for min-
    /// and max-content besides the final width), most recently used first. Each width keeps its own
    /// wrap, so a pass visiting all splices an edit into each instead of wrapping every paragraph
    /// again.
    alternate_layouts: Vec<AlternateLayout>,
    /// The bands a floating picture leaves beside this field's rows, if any: rows standing in one
    /// wrap to the width it leaves and start past the picture.
    row_bands: tilo_ui_base::text_render::RowBands,
    rich_spans: Option<Vec<RichSpan>>,
    scroll_x: f64,
    compact_multiline: bool,
    text_role: TextRole,
    themed_role_size: Option<(TextRole, f32)>,
    /// A document editor built on this field (a heading block, a code view)
    /// sets its own 1× base size instead of a role's.
    font_size_override: Option<f32>,
    layout_text_scale: Option<f32>,
    /// The widget's own size for its text, beside the window's scale: a code editor a person
    /// zooms. `1.0` is the size the theme gives it.
    own_text_scale: f32,
    /// The text scale used for the most recent paint. Code gutter geometry is
    /// derived from the same scale as its shaped line-number text so it never
    /// intrudes into the viewport at accessibility sizes.
    gutter_text_scale: f64,
    plain: bool,
    grouped_chrome: bool,
    bound_text: Option<ObjId>,
    /// Finds the text object to show in the document each sync reads: a record's text field,
    /// wherever the record keeps it now ([`Self::bound_at`]).
    locate_text: Option<LocateText>,
    /// What the field edits: the field (`title`) of the item that holds it (empty for the
    /// record's own), as an action's text anchor names it ([`Self::set_edits`]).
    edits: Option<(String, String)>,
    adopted: Option<preparation::Adopted>,
    local_author: Option<tilo_member_types::MemberId>,
    align: TextAlign,
    secret: bool,
    disabled: bool,
    kind: TextInputKind,
    web_address: Option<address::WebAddress>,
    inset_buttons: bool,
    autofill: Option<tilo_ui_base::a11y::Autofill>,
    autofill_said: bool,
    completion: CompletionList,
    /// During a rebuild props arrive before the host restores the keyboard by field id.
    pending_suggestions: Box<[crate::widget::autocomplete::SuggestionProps]>,
    completion_setting: Option<TextCompletion>,
    mention_candidates: Vec<MentionCandidate>,
    on_completion_create: Option<Box<dyn FnMut(char, &str)>>,
    on_command: Option<Box<dyn FnMut(&crate::widget::completion::Candidate)>>,
    on_reference_inserted: Option<Box<dyn FnMut(char, std::ops::Range<usize>, &str)>>,
    mention_roster: Vec<MentionCandidate>,
    spellcheck: Option<bool>,
    autocorrect: Option<bool>,
    spell_active: bool,
    spell_language: String,
    /// Cached by (language, text), so drawing idle fields never starts work.
    spell_cache_key: Option<(String, String)>,
    spell_spans: Vec<(usize, usize)>,
    shown: tilo_ui_base::scroll_copy::ShownFrames<damage::FieldShown>,
    /// `spell_spans` were cleared while idle and no longer describe the
    /// cached text, so the next check cannot splice into them.
    spell_spans_stale: bool,
    spell_dictionary: Option<spellcheck::Dictionary>,
    /// Ephemeral view of the shared host service, never an app vocabulary store.
    personal_spelling: Option<PersonalSpelling>,
    /// The identity generation and settings revision the personal spelling
    /// was last read at, so an unchanged service is not asked again for every
    /// frame drawn.
    last_personal_spelling_read: Option<(u64, u64)>,
    ignored_spellings: HashSet<String>,
    /// Caches both preview hits and misses so idle redraws never re-query a
    /// dictionary for the same caret word.
    autocorrection_preview_key: Option<PreviewKey>,
    autocorrection_preview: Option<AutocorrectionPreview>,
    caret_word: CaretWord,
    suggestion_chip: Option<Rect>,
    /// Where a correction may stand past the field: the part of a note shown.
    pub chip_room: Option<Rect>,
    last_autocorrection: Option<Autocorrection>,
    /// A correction taken back with Backspace: where the word starts and
    /// the word as typed. It is not corrected again there.
    declined_autocorrection: Option<(usize, String)>,
    defer_autocorrection: bool,
    pending_autocorrection: Option<AutocorrectionPreview>,
    text_actions: Vec<RegisteredTextAction>,
    pending_text_action: Option<TextActionRequest>,
    context_menu: Box<ContextMenu>,
    context_actions: Vec<Option<CtxAction>>,
    accessible_name: String,
    /// The name is one the field found for itself (the word of the field it edits, or the words
    /// it shows to type) rather than words a view gave it: a caption placed beside it
    /// ([`crate::widget::Labelled`]) names it instead.
    accessible_name_found: bool,
    placeholder: String,
    placeholder_icon: Option<Icon>,
    /// A sentence under the field: what is wrong with it, or a hint. It stands on the field's
    /// own text inset, and the line it takes is reserved, so showing it never moves the field:
    /// `Some("")` keeps the room and says nothing.
    message: Option<String>,
    message_tone: MessageTone,
    message_icon: Option<Icon>,
    /// The line the message stands in: the bottom band of the field's layout box, set as the
    /// field is placed.
    message_line: Option<Rect>,
    /// The room a message line keeps below the field, from the theme's caption and rhythm.
    message_reserve: f64,
    mono: bool,
    family: Option<FontChoice>,
    multiline: bool,
    multiline_shaped: bool,
    wheel_glide: tilo_ui_base::virtual_viewport::ScrollMomentum,
    reduce_motion: bool,
    /// Plain `Enter` submits instead of inserting a newline; multiline keeps
    /// `Shift+Enter` for a real newline (chat-composer pattern).
    enter_submits: bool,
    submit_requested: bool,
    entry: bool,
    entry_hover: Option<Box<tilo_ui_base::motion::Mark>>,
    entry_fading: bool,
    leaving_commits: bool,
    /// Trailing show/hide control of a single-line secret field; it owns
    /// the reveal state. The plaintext still never reaches the a11y tree or
    /// `text_review`.
    reveal: RevealToggle,
    reveal_node: Option<NodeId>,
    lines: Vec<VisualLine>,
    goal_x: Option<f64>,
    scroll_y: f64,
    preserve_unfocused_scroll: bool,
    hand_scrolled: bool,
    gutter: bool,
    measured_gutter_width: f64,
    highlight_current_line: bool,
    highlighter: Option<Box<dyn Highlighter>>,
    tab_spaces: Option<usize>,
    hl_spans: Vec<Vec<Span>>,
    hl_line_starts: Vec<usize>,
    hl_text: Option<Arc<str>>,
    last_scroll_caret: Option<usize>,
    last_caret_width: f64,
    interaction: tilo_ui_base::interaction::InteractionEnvironment,
    control_size: ControlSize,
    /// A wrapping field is at least this many lines tall.
    min_lines: usize,
    field_pad_x: f64,
    /// The single-line band of the latest layout; a wrapping chrome'd field
    /// is never shorter.
    band_height: f64,
    own_width: f32,
    /// The prompt the last frame showed while the field held nothing, so an audit sees a prompt
    /// the field painted past its own edge ([`PlaceholderFit`]); cleared by a wrapping draw,
    /// whose prompt wraps instead of fitting one line.
    prompt_fit: Option<PromptFit>,
    /// A plain field inside a toolkit document view keeps the document's own
    /// text inset instead of the zero inset of a plain app field.
    document_inset: bool,
    /// A caret on a surface ([`Self::as_caret`]): no well and no fill, and only as
    /// wide as what it holds — the words typed, or its prompt while it holds none.
    caret: bool,
    /// What a caret field was last measured holding: an edit that changes it lays the field out
    /// again, so its width follows the words.
    caret_measured: Option<String>,
    on_submit: Option<TextChangeCallback>,
    /// What the submit action is called, as the person reads it: the field publishes it as its
    /// accessibility default action, which the on-screen keyboard labels its Return key by.
    submit_name: Option<String>,
    /// Shift+Enter was pressed ([`Self::set_on_shift_submit`]): a search that steps back with
    /// it, where Enter asks for the next match.
    on_shift_submit: Option<TextChangeCallback>,
    /// Find (Ctrl+F, ⌘F) was pressed while the field had the keyboard
    /// ([`Self::set_on_find_chord`]): a field that is a find's asks its host for the next step
    /// instead of typing the control character.
    on_find_chord: Option<Box<dyn FnMut()>>,
    /// The selection settled ([`Self::with_selection_event`]): what a read-only field's reader
    /// gets of the run someone chose, as `<start>:<end>` bytes, or nothing on a collapse.
    selection_event: Option<tilo_ui_base::component::Event>,
    /// Escape let go of what was being typed ([`Self::set_cancel_event`]): the field clears, and
    /// what holds it is told, so a caret on a canvas goes away with it.
    cancel_event: tilo_ui_base::component::Event,
    /// The field's text went from empty to non-empty ([`Self::set_begin_event`]): the first
    /// change, which makes the item a list entry names. Carries the text it now holds.
    begin_event: tilo_ui_base::component::Event,
    /// The field's text changed as the person typed ([`Self::set_changed_event`]): what redraws
    /// what the words are for, as they are typed, such as a window's search.
    changed_event: tilo_ui_base::component::Event,
    /// The field gained the keyboard.
    focus_event: tilo_ui_base::component::Event,
    /// The field lost the keyboard ([`Self::set_blur_event`]): a list's entry that was left
    /// empty is taken away by what listens.
    blur_event: tilo_ui_base::component::Event,
    /// What the typed letters say of the keyboard's Caps Lock, in a secret field
    /// ([`Self::set_caps_lock_event`]): only typing can tell, and only a masked field hides what
    /// was typed from the person typing it.
    caps: tilo_ui_base::caps_lock::CapsLockEstimate,
    /// Told when that guess changes: carries whether Caps Lock is on.
    caps_event: tilo_ui_base::component::Event,
    /// The field turned invalid since its last paint: the paint starts its shake, where the
    /// person's motion setting is known.
    refused: bool,
    /// How many times this field was drawn (diagnostics: a field that asks for a frame it is
    /// never drawn in asks forever).
    draws: u32,
    /// The shake a refused field gives, sideways about where it stands.
    shake: tilo_ui_base::motion::Attention,
    submit_action: Option<ActionEmitter<String>>,
    accessory: Option<Accessory>,
    /// `font_size_override` is a document-space size, never grown by the text
    /// scale ([`Self::with_content_size`]).
    content_sized: bool,
    span_highlighter: Option<SpanHighlighter>,
    mistakes: Option<MistakeMarker>,
    read_only: bool,
    /// Link targets over byte ranges of a read-only text
    /// ([`Self::with_links`]); addresses in the prose are linked besides.
    links: Vec<(std::ops::Range<usize>, String)>,
}

struct PendingPaste {
    result: std::sync::mpsc::Receiver<Option<String>>,
    text: zeroize::Zeroizing<String>,
    caret: TextPosition,
    anchor: usize,
    /// Enter was pressed before the clipboard replied. It belongs to this edit.
    submit: bool,
}

/// Colours spans of a field's text from the theme: each `(range, colour)`
/// is a byte range of the text and the ink it takes (a reference in a
/// formula, in the colour of the cells it outlines).
pub type SpanHighlighter =
    Box<dyn Fn(&str, &Theme) -> Vec<(std::ops::Range<usize>, vello::peniko::Color)>>;

/// The byte ranges of a field's text its owner judges wrong (a word outside
/// the list an entry must come from); see [`TextInput::with_mistakes`].
pub type MistakeMarker = Box<dyn Fn(&str) -> Vec<std::ops::Range<usize>>>;

/// Where a detected address opens: a web link as it is (a bare host gets
/// `https://`), an email address as `mailto:`; mentions and workspace
/// aliases are not links.
fn link_target(what: tilo_ui_base::text_detect::Detected, text: &str) -> Option<String> {
    use tilo_ui_base::text_detect::Detected;
    match what {
        Detected::Url => {
            let text = text.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '>']);
            let has_scheme = text
                .split_once("://")
                .is_some_and(|(scheme, _)| !scheme.is_empty());
            let target = if has_scheme {
                text.to_owned()
            } else {
                format!("https://{text}")
            };
            // Only the web: a `javascript:` or `file:` look-alike never opens.
            (target.starts_with("https://") || target.starts_with("http://")).then_some(target)
        }
        Detected::Email => Some(format!("mailto:{text}")),
        Detected::Mention | Detected::WorkspaceAlias => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
/// What assistive technology reads of a text field: opaque, for the toolkit's accessibility tree.
pub struct TextAccessibilityState {
    secret: bool,
    multiline: bool,
    disabled: bool,
    focused: bool,
    invalid: bool,
    selection: (usize, usize),
    accessory: Option<(Rect, Option<bool>)>,
    /// The field's name is one it found for itself, not words its view gave it: a view that
    /// keeps a node built from this state rebuilds it when this changes.
    name_found: bool,
}

pub enum AccessoryAction {
    Clear,
    Run(Box<dyn FnMut()>),
    /// A toggle that stays pressed (a "clear this for every photo" switch): shown whatever the
    /// field holds, on the selection lift while on and announced as a pressed toggle. A
    /// press flips it and passes the new state; the host keeps it in step with
    /// [`TextInput::set_accessory_pressed`].
    Toggle {
        pressed: bool,
        on_toggle: Box<dyn FnMut(bool)>,
    },
    Submit,
    /// Return to the value before the edit, exactly as pressing Escape does.
    Cancel,
}

const ACCESSORY_TARGET: &str = "text-input-accessory";

pub use tilo_ui_base::accesskit_bridge::SUBMIT_TARGET;

struct Accessory {
    icon: tilo_ui_base::icons::Icon,
    name: String,
    action: AccessoryAction,
    hovered: bool,
}

/// One on-screen row: a whole short logical line, or one soft-wrapped
/// fragment. Rebuilt every `draw`; caret/selection/hit-test all read it so
/// they agree pixel-for-pixel with what was painted.
#[derive(Clone, Debug)]
struct VisualLine {
    start: usize,
    /// Exclusive, NOT counting a trailing hard `\n`.
    end: usize,
    /// `false` on a soft-wrapped row: a boundary byte there belongs to the
    /// next row's start, not this row's end.
    hard_break: bool,
    char_x: Vec<f64>,
    y: f64,
}

struct LineWrap {
    size: f32,
    wrap_w: f64,
    lh: f64,
    y: f64,
    lines: Vec<VisualLine>,
}

/// Which logical line each multiline-body visual row belongs to, which rows
/// start one, and the logical line holding the caret.
struct LogicalRows {
    line_of_row: Vec<usize>,
    is_line_start: Vec<bool>,
    caret_line: usize,
}

type Seg = (String, f64, vello::peniko::Color);

type RowDraws = Vec<(f64, Vec<Seg>)>;

type GutterNums = Vec<(f64, String, bool)>;

impl TextInput {
    fn effectively_disabled(&self) -> bool {
        self.disabled
            || self
                .action
                .as_ref()
                .is_some_and(|action| !action.is_available())
    }

    /// Whether the trailing accessory can be used now. A field that cannot be changed cannot be
    /// committed either, and a go button with nothing typed has nothing to hand over: it stands
    /// dimmed where it is, and a press on it is a press on the field.
    fn accessory_ready(&self) -> bool {
        if self.effectively_disabled() {
            return false;
        }
        match self.accessory.as_ref().map(|accessory| &accessory.action) {
            Some(AccessoryAction::Submit) => !self.text.is_empty(),
            _ => true,
        }
    }

    pub fn new(path: Vec<PathSegment>) -> Self {
        Self::with_language(path, spellcheck::default_language())
    }

    fn with_language(path: Vec<PathSegment>, spell_language: String) -> Self {
        Self {
            id: String::new(),
            path,
            rect: Rect::ZERO,
            is_hovered: false,
            invalid: false,
            change: None,
            is_focused: false,
            caret_paint_suppressed: false,
            host_shows_text: false,
            ml_caret: None,
            text: String::new(),
            pending_paste: None,
            core: EditCore::new(),
            typing: TypingRun::default(),
            is_dragging: false,
            drag_unit: DragUnit::Char,
            drag_anchor_span: (0, 0),
            drag_select: DragSelect::new(),
            last_mouse_pos: Point::ZERO,
            char_x_positions: Vec::new(),
            single_layout: None,
            single_attributes: None,
            single_attributes_signature: None,
            single_origin: Point::ZERO,
            shaped_layout_signature: u64::MAX,
            shaped_preparation: None,
            shaped_layout_epoch: None,
            layout_syntax: None,
            alternate_layouts: Vec::new(),
            row_bands: tilo_ui_base::text_render::RowBands::default(),
            rich_spans: None,
            scroll_x: 0.0,
            compact_multiline: false,
            dirty: false,
            repaint: true,
            moved: true,
            focus_wanted: false,
            title: false,
            on_change: None,
            action: None,
            last_notified_text: String::new(),
            local_state: None,
            layout_dirty: false,
            line_height_ratio: LINE_HEIGHT_RATIO,
            external_buffer: None,
            text_role: TextRole::Body,
            themed_role_size: None,
            font_size_override: None,
            layout_text_scale: None,
            own_text_scale: 1.0,
            gutter_text_scale: 1.0,
            plain: false,
            grouped_chrome: false,
            bound_text: None,
            locate_text: None,
            edits: None,
            adopted: None,
            local_author: None,
            align: TextAlign::Left,
            secret: false,
            disabled: false,
            kind: TextInputKind::Prose,
            web_address: None,
            inset_buttons: false,
            autofill: None,
            autofill_said: false,
            completion: CompletionList::default(),
            pending_suggestions: Box::default(),
            completion_setting: None,
            mention_candidates: Vec::new(),
            on_completion_create: None,
            on_command: None,
            on_reference_inserted: None,
            mention_roster: Vec::new(),
            spellcheck: None,
            autocorrect: None,
            spell_active: false,
            spell_language,
            spell_cache_key: None,
            spell_spans: Vec::new(),
            shown: tilo_ui_base::scroll_copy::ShownFrames::default(),
            spell_spans_stale: false,
            spell_dictionary: None,
            personal_spelling: None,
            last_personal_spelling_read: None,
            ignored_spellings: HashSet::new(),
            autocorrection_preview_key: None,
            autocorrection_preview: None,
            caret_word: CaretWord::default(),
            suggestion_chip: None,
            chip_room: None,
            last_autocorrection: None,
            declined_autocorrection: None,
            defer_autocorrection: false,
            pending_autocorrection: None,
            text_actions: Vec::new(),
            pending_text_action: None,
            context_menu: Box::new(ContextMenu::new()),
            context_actions: Vec::new(),
            accessible_name: String::new(),
            accessible_name_found: false,
            placeholder: String::new(),
            placeholder_icon: None,
            message: None,
            message_tone: MessageTone::Neutral,
            message_icon: None,
            message_line: None,
            message_reserve: 0.0,
            mono: false,
            family: None,
            multiline: false,
            multiline_shaped: false,
            wheel_glide: tilo_ui_base::virtual_viewport::ScrollMomentum::new(),
            reduce_motion: false,
            enter_submits: false,
            submit_requested: false,
            entry: false,
            entry_hover: None,
            entry_fading: false,
            leaving_commits: false,
            reveal: RevealToggle::new(),
            reveal_node: None,
            lines: Vec::new(),
            goal_x: None,
            scroll_y: 0.0,
            preserve_unfocused_scroll: false,
            hand_scrolled: false,
            gutter: false,
            measured_gutter_width: 0.0,
            highlight_current_line: false,
            highlighter: None,
            tab_spaces: None,
            hl_spans: Vec::new(),
            hl_line_starts: Vec::new(),
            hl_text: None,
            last_scroll_caret: None,
            last_caret_width: 2.0,
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
            control_size: ControlSize::Regular,
            min_lines: 0,
            field_pad_x: f64::from(tilo_ui_base::tokens::Spacing::BASE.s3),
            band_height: f64::from(tilo_ui_base::tokens::Metrics::BASE.min_pointer_target),
            own_width: tilo_ui_base::tokens::Metrics::BASE.field_min_width,
            prompt_fit: None,
            document_inset: false,
            caret: false,
            caret_measured: None,
            on_submit: None,
            submit_name: None,
            on_shift_submit: None,
            on_find_chord: None,
            selection_event: None,
            cancel_event: tilo_ui_base::component::Event::None,
            begin_event: tilo_ui_base::component::Event::None,
            changed_event: tilo_ui_base::component::Event::None,
            focus_event: tilo_ui_base::component::Event::None,
            blur_event: tilo_ui_base::component::Event::None,
            caps: tilo_ui_base::caps_lock::CapsLockEstimate::new(),
            caps_event: tilo_ui_base::component::Event::None,
            refused: false,
            draws: 0,
            shake: tilo_ui_base::motion::Attention::default(),
            submit_action: None,
            accessory: None,
            content_sized: false,
            span_highlighter: None,
            mistakes: None,
            read_only: false,
            links: Vec::new(),
        }
    }

    pub fn set_align(&mut self, align: TextAlign) {
        self.repaint = true;
        if self.align != align {
            self.align = align;
            self.drop_shaped_layouts();
            self.dirty = true;
            self.layout_dirty = true;
        }
    }

    pub fn align(&self) -> TextAlign {
        self.align
    }

    pub fn set_local_author(&mut self, author: Option<tilo_member_types::MemberId>) {
        self.repaint = true;
        self.local_author = author;
    }

    pub fn bind_text(&mut self, obj: ObjId) {
        self.repaint = true;
        self.local_state = None;
        self.bound_text = Some(obj);
    }

    pub fn clear_text_binding(&mut self) {
        self.repaint = true;
        self.bound_text = None;
    }

    pub fn bound_obj(&self) -> Option<&ObjId> {
        self.bound_text.as_ref()
    }

    /// Show the bound text as `state` holds it, keeping the caret where it was in the text.
    ///
    /// # Errors
    /// Why the bound text cannot be read from `state`: none is bound, or the document has no text
    /// there.
    pub fn adopt_bound_text(&mut self, state: &AutoCommit) -> Result<(), String> {
        let obj = self
            .bound_text
            .clone()
            .ok_or_else(|| "text is not bound".to_string())?;
        let seen = preparation::Adopted::of(state, &obj, &self.text);
        if self.adopted.as_ref() == Some(&seen) {
            return Ok(());
        }
        let text = state.text(&obj).map_err(|e| e.to_string())?;
        let (anchor, caret) = (self.core.anchor(), self.core.caret());
        let (anchor, caret) = (
            written::through_change(&self.text, &text, anchor),
            written::through_change(&self.text, &text, caret),
        );
        // Showing the document's text is not a user edit.
        self.adopt_model_text(text.clone());
        if !self.core.has_preedit() {
            self.core.set_selection(anchor, caret);
        }
        self.clamp_to_text();
        self.last_notified_text.clone_from(&self.text);
        self.adopted = Some(seen.showing(&self.text));
        Ok(())
    }

    fn adopt_model_text(&mut self, text: String) {
        if self.text != text {
            self.repaint = true;
            self.text = text;
            self.layout_dirty |= self.multiline || self.single_attributes.is_some();
        }
    }

    pub fn capture_layout_text_scale(&mut self, text_scale: f32) {
        if self.layout_text_scale != Some(text_scale) {
            self.layout_text_scale = Some(text_scale);
            self.layout_dirty |= self.multiline || self.single_attributes.is_some();
        }
    }

    #[must_use]
    pub fn with_text_role(mut self, role: TextRole) -> Self {
        self.set_text_role(role);
        self
    }

    #[must_use]
    pub fn with_plain_chrome(mut self) -> Self {
        self.plain = true;
        self
    }

    pub fn set_text_role(&mut self, role: TextRole) {
        self.repaint = true;
        if self.text_role != role || self.font_size_override.is_some() {
            self.layout_dirty |= self.multiline || self.single_attributes.is_some();
            self.text_role = role;
            self.font_size_override = None;
            self.content_sized = false;
        }
    }

    #[must_use]
    pub fn text_role(&self) -> TextRole {
        self.text_role
    }

    pub fn set_base_size(&mut self, size: f32) {
        if self.font_size_override != Some(size) {
            self.layout_dirty |= self.multiline || self.single_attributes.is_some();
            self.font_size_override = Some(size);
        }
    }

    /// Let a surrounding control paint the field and its focus ring. Keep the
    /// text inset, wrapping and minimum touch target of a standalone field.
    pub fn set_grouped_chrome(&mut self, grouped: bool) {
        self.repaint |= self.grouped_chrome != grouped;
        self.grouped_chrome = grouped;
    }

    pub fn set_plain_chrome(&mut self, plain: bool) {
        self.repaint = true;
        self.plain = plain;
    }

    /// The leading a multiline field stands at unless a document sets line spacing.
    pub const DEFAULT_LINE_HEIGHT_RATIO: f32 = LINE_HEIGHT_RATIO;

    /// How tall each line of multiline text stands, as a multiple of the type's size: 1.25
    /// unless a document says otherwise. A paragraph set double-spaced is twice as tall and
    /// its rows stand twice as far apart, so the document's pages break where they print.
    pub fn set_line_height_ratio(&mut self, ratio: f32) {
        let ratio = if ratio.is_finite() {
            ratio
        } else {
            LINE_HEIGHT_RATIO
        };
        let ratio = ratio.clamp(1.0, 4.0);
        if (ratio - self.line_height_ratio).abs() > 1e-4 {
            self.line_height_ratio = ratio;
            self.layout_dirty |= self.multiline || self.single_attributes.is_some();
            self.repaint = true;
        }
    }

    /// The multiple of the type's size each line stands at.
    #[must_use]
    pub fn line_height_ratio(&self) -> f32 {
        self.line_height_ratio
    }

    #[must_use]
    pub fn with_mono(mut self) -> Self {
        self.mono = true;
        self.kind = TextInputKind::Code;
        self
    }

    pub fn set_mono(&mut self, mono: bool) {
        self.repaint = true;
        if self.mono != mono {
            self.layout_dirty |= self.multiline || self.single_attributes.is_some();
        }
        self.mono = mono;
        if mono {
            self.set_kind(TextInputKind::Code);
        }
    }

    pub fn is_mono(&self) -> bool {
        self.mono
    }

    /// Declare the exceptional structured intent of a field. Natural-language
    /// prose is already the default and never needs an annotation.
    #[must_use]
    pub fn with_kind(mut self, kind: TextInputKind) -> Self {
        self.set_kind(kind);
        self
    }

    pub fn set_kind(&mut self, kind: TextInputKind) {
        self.repaint = true;
        self.kind = kind;
        self.spell_cache_key = None;
        self.spell_spans.clear();
    }

    pub fn kind(&self) -> TextInputKind {
        self.kind
    }

    #[must_use]
    pub fn with_spellcheck(mut self, on: bool) -> Self {
        self.set_spellcheck(Some(on));
        self
    }

    /// Check this field's spelling or not, as its owner says: `None` follows the kind and the
    /// person's preference, as a field left alone does.
    pub fn set_spellcheck(&mut self, on: Option<bool>) {
        if self.spellcheck == on {
            return;
        }
        self.spellcheck = on;
        self.spell_cache_key = None;
        self.spell_spans.clear();
        self.repaint = true;
    }

    pub fn spellcheck_enabled(&self) -> bool {
        self.checks_spelling()
    }

    #[must_use]
    pub fn with_autocorrect(mut self, on: bool) -> Self {
        self.autocorrect = Some(on);
        self
    }

    pub fn set_autocorrect(&mut self, on: Option<bool>) {
        self.repaint = true;
        self.autocorrect = on;
    }

    /// Leave the correction a typed word boundary makes pending instead of
    /// making it in the same keystroke; the host applies it with
    /// [`Self::apply_pending_autocorrection`] once the boundary is written,
    /// so the boundary and the correction are two undo steps.
    pub fn set_deferred_autocorrection(&mut self, on: bool) {
        self.repaint = true;
        self.defer_autocorrection = on;
        if !on {
            self.pending_autocorrection = None;
        }
    }

    pub fn has_pending_autocorrection(&self) -> bool {
        self.pending_autocorrection.is_some()
    }

    pub fn apply_pending_autocorrection(&mut self) -> bool {
        self.repaint = true;
        let Some(pending) = self.pending_autocorrection.take() else {
            return false;
        };
        let boundary = self.text.get(pending.end..self.core.caret());
        boundary.is_some_and(|boundary| boundary.chars().count() == 1)
            && self.apply_autocorrection(pending)
    }

    /// Replace `range`, which must still hold `expected`, with `replacement`
    /// as exactly one undo step: the typing before it is closed off as a
    /// step of its own, and typing after it starts a new one. Leaves the
    /// replacement selected.
    ///
    /// Refuses, changing nothing, when the range no longer holds `expected`
    /// (the text moved while an asynchronous action ran, or a member
    /// edited it), when the field is read-only or disabled, or while an
    /// input method composition is open.
    pub fn replace_range(
        &mut self,
        range: Range<usize>,
        expected: &str,
        replacement: &str,
    ) -> bool {
        let start = range.start;
        let Some(end) = self.replace_step(range, expected, replacement) else {
            return false;
        };
        self.core.set_selection(start, end);
        true
    }

    pub fn apply_text_action_result(&mut self, result: &TextActionResult) -> bool {
        self.repaint = true;
        let (start, end) = result.range;
        self.replace_range(start..end, &result.original, &result.replacement)
    }

    fn replace_step(
        &mut self,
        range: Range<usize>,
        expected: &str,
        replacement: &str,
    ) -> Option<usize> {
        if self.read_only
            || self.disabled
            || self.core.has_preedit()
            || self.text.get(range.clone()) != Some(expected)
        {
            return None;
        }
        self.notify_user_change(true);
        self.typing.close();
        let edit = self.core.replace(range.clone(), replacement);
        let end = edit.at.saturating_add(edit.inserted.len());
        if !edit.is_noop() && !self.apply_edit(&edit) {
            return None;
        }
        self.last_autocorrection = None;
        self.typing.close();
        self.notify_user_change(false);
        Some(end)
    }

    pub fn autocorrect_enabled(&self) -> bool {
        self.field_allows_spelling()
            && self
                .autocorrect
                .unwrap_or_else(|| crate::text_assistance::preferences().auto_correct)
    }

    #[must_use]
    pub fn with_spell_language(mut self, language: &str) -> Self {
        self.set_spell_language(language);
        self
    }

    pub fn set_spell_language(&mut self, language: &str) {
        self.repaint = true;
        self.spell_language = language.to_string();
        self.spell_cache_key = None;
        self.autocorrection_preview_key = None;
        self.autocorrection_preview = None;
        if self.spell_active {
            self.warm_up_spelling();
        }
    }

    pub fn spell_language(&self) -> &str {
        &self.spell_language
    }

    /// Add a host-owned action to the selection context menu. Activating it
    /// produces a request drained by `take_text_action_request`; the widget
    /// never blocks on the action itself.
    #[must_use]
    pub fn with_text_action(mut self, id: &str, label: &str) -> Self {
        self.add_text_action(id, label);
        self
    }

    pub fn add_text_action(&mut self, id: &str, label: &str) {
        self.repaint = true;
        if id.is_empty() || label.is_empty() {
            return;
        }
        self.text_actions.push(RegisteredTextAction {
            id: id.to_string(),
            label: label.to_string(),
        });
    }

    pub fn take_text_action_request(&mut self) -> Option<TextActionRequest> {
        self.pending_text_action.take()
    }

    #[must_use]
    pub fn with_font_family(mut self, family: FontChoice) -> Self {
        self.family = Some(family);
        self
    }

    pub fn set_font_family(&mut self, family: Option<FontChoice>) {
        self.repaint = true;
        if self.family != family {
            self.layout_dirty |= self.multiline || self.single_attributes.is_some();
            self.family = family;
        }
    }

    pub fn font_family(&self) -> Option<&FontChoice> {
        self.family.as_ref()
    }

    fn measure_str(&self, tr: &mut TextRenderer, s: &str, size: f32) -> (f32, f32) {
        if let Some(fam) = &self.family {
            tr.measure_font(s, size, None, TextWeight::Regular, false, fam)
        } else if self.mono {
            tr.measure_styled(s, size, None, TextWeight::Regular, false, true)
        } else {
            tr.measure(s, size, None)
        }
    }

    fn shaped_signature(
        &self,
        display: &str,
        family: &FontChoice,
        size: f32,
        width: Option<f32>,
    ) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hash = DefaultHasher::new();
        display.hash(&mut hash);
        family.hash(&mut hash);
        size.to_bits().hash(&mut hash);
        self.kind.text_kind().hash(&mut hash);
        self.text_role.weight().hash(&mut hash);
        (self.align as u8).hash(&mut hash);
        width.map(f32::to_bits).hash(&mut hash);
        if self.core.has_preedit() {
            self.core.caret().hash(&mut hash);
            self.core.preedit_cursor().hash(&mut hash);
        }
        hash.finish()
    }

    fn attributed_signature(base: u64, spans: &[RichSpan]) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hash = DefaultHasher::new();
        base.hash(&mut hash);
        for span in spans {
            span.text.hash(&mut hash);
            span.color.hash(&mut hash);
            span.bold.hash(&mut hash);
            span.italic.hash(&mut hash);
            span.size.map(f32::to_bits).hash(&mut hash);
            span.family.hash(&mut hash);
            span.background.hash(&mut hash);
            span.baseline.hash(&mut hash);
            span.kind.hash(&mut hash);
            span.workspace_emoji.hash(&mut hash);
            span.pill.hash(&mut hash);
        }
        hash.finish()
    }

    pub fn set_rich_spans(&mut self, spans: Option<Vec<RichSpan>>) -> bool {
        if self.rich_spans == spans {
            return false;
        }
        self.rich_spans = spans;
        self.shaped_preparation = None;
        self.layout_dirty = true;
        true
    }

    fn palette_display_spans(&self, syntax: &SyntaxPalette) -> Vec<RichSpan> {
        let mut colored = Vec::<(usize, usize, [u8; 3])>::new();
        if self.highlighter.is_some() {
            for (line, spans) in self.hl_spans.iter().enumerate() {
                let Some(&line_start) = self.hl_line_starts.get(line) else {
                    continue;
                };
                let Some(line_tail) = self.text.get(line_start..) else {
                    continue;
                };
                let line_end = line_tail
                    .find('\n')
                    .map_or(self.text.len(), |at| line_start.saturating_add(at));
                for span in spans {
                    let start = line_start.saturating_add(span.range.start).min(line_end);
                    let end = line_start.saturating_add(span.range.end).min(line_end);
                    if start >= end
                        || !self.text.is_char_boundary(start)
                        || !self.text.is_char_boundary(end)
                    {
                        continue;
                    }
                    let color = syntax.color(span.kind);
                    colored.push((start, end, [color.r(), color.g(), color.b()]));
                }
            }
        }
        colored.compact_sort_by_key(|&(start, end, _)| (start, end));

        let mut spans = Vec::new();
        let mut cursor = 0usize;
        for (start, end, color) in colored {
            let start = start.max(cursor);
            if start >= end {
                continue;
            }
            if cursor < start
                && let Some(before) = self.text.get(cursor..start)
            {
                spans.push(RichSpan::new(before));
            }
            if let Some(mid) = self.text.get(start..end) {
                spans.push(RichSpan::new(mid).color(Some(color)));
            }
            cursor = end;
        }
        if (cursor < self.text.len() || spans.is_empty())
            && let Some(tail) = self.text.get(cursor..)
        {
            spans.push(RichSpan::new(tail));
        }

        // An optimistic edit can temporarily precede its parent's mark update.
        // Never shape stale text in that interval.
        if let Some(authored) = &self.rich_spans
            && authored
                .iter()
                .map(|span| span.text.as_str())
                .collect::<String>()
                == self.text
        {
            spans.clone_from(authored);
        }

        self.insert_preedit_span(spans)
    }

    fn insert_preedit_span(&self, spans: Vec<RichSpan>) -> Vec<RichSpan> {
        if !self.core.has_preedit() {
            return spans;
        }
        let at = self.core.caret().min(self.text.len());
        let mut display = Vec::with_capacity(spans.len().saturating_add(2));
        let mut consumed = 0usize;
        let mut inserted = false;
        for span in spans {
            let end = consumed.saturating_add(span.text.len());
            if !inserted && at <= end {
                let local = at.saturating_sub(consumed);
                if let (Some(before_str), Some(after_str)) =
                    (span.text.get(..local), span.text.get(local..))
                {
                    if !before_str.is_empty() {
                        let mut before = span.clone();
                        before.text = before_str.to_string();
                        display.push(before);
                    }
                    display.push(RichSpan::new(self.core.preedit()));
                    if !after_str.is_empty() {
                        let mut after = span.clone();
                        after.text = after_str.to_string();
                        display.push(after);
                    }
                } else {
                    // `local` didn't land on a char boundary — shouldn't
                    // happen since the core keeps the caret on one, but
                    // fall back to keeping the span intact rather than
                    // panicking on a slice.
                    display.push(span);
                    display.push(RichSpan::new(self.core.preedit()));
                }
                inserted = true;
            } else {
                display.push(span);
            }
            consumed = end;
        }
        if !inserted {
            display.push(RichSpan::new(self.core.preedit()));
        }
        display
    }

    pub fn set_single_line_attributes(&mut self, attributes: SingleLineAttributes) {
        let signature = Self::single_attributes_signature(&attributes);
        if self.single_attributes_signature != Some(signature) {
            self.single_attributes_signature = Some(signature);
            self.single_attributes = Some(attributes);
            self.drop_shaped_layouts();
            self.layout_dirty = true;
        }
    }

    fn replace_single_line_attributes(&mut self, attributes: SingleLineAttributes) {
        self.single_attributes_signature = Some(Self::single_attributes_signature(&attributes));
        self.single_attributes = Some(attributes);
    }

    fn single_attributes_signature(attributes: &SingleLineAttributes) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        Self::attributed_signature(0, &attributes.spans).hash(&mut hash);
        attributes.underlines.hash(&mut hash);
        attributes.strikes.hash(&mut hash);
        attributes.chips.hash(&mut hash);
        attributes.links.hash(&mut hash);
        hash.finish()
    }

    fn valid_single_attributes(&self) -> Option<&SingleLineAttributes> {
        self.single_attributes.as_ref().filter(|attributes| {
            attributes
                .spans
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>()
                == self.text
        })
    }

    /// Preedit is its own run: adjacent committed decorations do not expand
    /// over it. An insertion inside a marked run splits its decoration.
    fn display_ranges(&self, ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
        let at = self.core.caret().min(self.text.len());
        let extra = self.core.preedit().len();
        let mut display = Vec::new();
        for &(start, end) in ranges {
            if start >= end
                || end > self.text.len()
                || !self.text.is_char_boundary(start)
                || !self.text.is_char_boundary(end)
            {
                continue;
            }
            if extra == 0 || end <= at {
                display.push((start, end));
            } else if start >= at {
                display.push((start.saturating_add(extra), end.saturating_add(extra)));
            } else {
                display.push((start, at));
                display.push((at.saturating_add(extra), end.saturating_add(extra)));
            }
        }
        display
    }

    pub fn local() -> Self {
        Self::new(Vec::new())
    }

    #[doc(hidden)]
    pub fn local_with_language(language: &str) -> Self {
        Self::with_language(Vec::new(), language.to_owned())
    }

    pub fn from_state(state: &tilo_ui_base::LocalState<String>) -> Self {
        let (value, binding) = tilo_ui_base::local_state::LocalBinding::new(state);
        let mut input = Self::local().with_initial_value(&value);
        input.local_state = Some(binding);
        input
    }

    /// A composite field that reconciles host updates itself consumes the
    /// revision here so sync cannot apply it a second time.
    pub(super) fn poll_local_state(&mut self) -> Option<String> {
        self.local_state
            .as_mut()
            .and_then(tilo_ui_base::local_state::LocalBinding::poll)
    }

    /// Carry only the editing position and IME composition into a rebuilt
    /// control. The new widget owns its callbacks, filters and pending work.
    pub fn resume_edit(&mut self, previous: &Self) {
        if previous.is_focused
            && self.id == previous.id
            && !self.id.is_empty()
            && self.edits == previous.edits
            && self.path == previous.path
            && self.kind == previous.kind
            && !self.holds_secret()
            && !previous.holds_secret()
            && !self.read_only
            && !self.effectively_disabled()
            && let (Some(now), Some(was)) = (&self.local_state, &previous.local_state)
            && now.same_state(was)
            && self.text == previous.text
        {
            let old = &previous.core;
            self.core
                .set_selection_position(old.anchor(), old.caret_position());
            self.core.set_preedit(old.preedit(), old.preedit_cursor());
        }
    }

    pub fn follows(&self, state: &tilo_ui_base::LocalState<String>) -> bool {
        self.local_state
            .as_ref()
            .is_some_and(|binding| binding.follows(state))
    }

    pub fn follow(&mut self, state: &tilo_ui_base::LocalState<String>) {
        let (value, binding) = tilo_ui_base::local_state::LocalBinding::new(state);
        self.local_state = Some(binding);
        self.set_text(&value);
    }

    #[must_use]
    pub fn with_change(
        mut self,
        change: Option<(tilo_ui_base::component::Person, String)>,
    ) -> Self {
        self.change = change;
        self
    }

    #[must_use]
    pub fn with_presence_path(mut self, path: Vec<PathSegment>) -> Self {
        self.path = path;
        self
    }

    #[must_use]
    pub fn with_char_filter(mut self, filter: fn(char) -> bool) -> Self {
        self.core.set_filter(Some(filter));
        self.text.retain(filter);
        self.clamp_to_text();
        self.last_notified_text.clone_from(&self.text);
        if self.action.is_none() {
            self.publish_local_state();
        }
        self
    }

    /// Where a value the field is handed, rather than typed into, puts the caret: after it, where
    /// typing goes on, unless the field is only read, where the value is shown from its start —
    /// a caret at the end would drag the view to a link's meaningless tail.
    fn caret_for_value(&self) -> usize {
        if self.read_only { 0 } else { self.text.len() }
    }

    #[must_use]
    pub fn with_initial_value(mut self, s: &str) -> Self {
        self.text = s.to_string();
        self.core.set_caret(self.caret_for_value());
        self.dirty = false;
        self.last_notified_text.clone_from(&self.text);
        self.publish_local_state();
        self
    }

    pub fn set_text(&mut self, s: &str) {
        self.repaint = true;
        if self.text == s {
            return;
        }
        if self.completion.has_choices() {
            self.completion.close();
        }
        self.pending_suggestions = Box::default();
        self.pending_paste = None;
        // A person editing the field keeps their place when its text changes under them (another
        // member's words arriving): the caret and selection move with the text around them, so
        // what they type next lands where they were typing.
        let kept = (self.is_focused && !self.read_only).then(|| {
            let selection = self.core.selection();
            (
                written::through_change(&self.text, s, selection.anchor),
                written::through_change(&self.text, s, selection.cursor),
            )
        });
        if self.holds_secret() {
            self.text.zeroize();
            self.last_notified_text.zeroize();
        }
        self.text = s.to_string();
        self.core.collapse();
        match kept {
            Some((anchor, cursor)) => self.core.set_selection(anchor, cursor),
            None => self.core.set_caret(self.caret_for_value()),
        }
        self.clamp_to_text();
        self.scroll_x = 0.0;
        self.dirty = false;
        self.layout_dirty = self.multiline || self.single_attributes.is_some();
        self.typing.close();
        self.last_notified_text.clone_from(&self.text);
        if self.action.is_none() {
            self.publish_local_state();
        }
    }

    pub fn value(&self) -> &str {
        &self.text
    }

    /// Whether an IME candidate is displayed but not yet committed as text.
    /// Composite editors must leave candidate-selection keys to the IME.
    pub fn is_composing(&self) -> bool {
        self.core.has_preedit()
    }

    /// Register an app-local callback for committed user edits. Keyboard input, paste,
    /// accessibility edits and committed IME text notify once with the complete new value; IME
    /// preedit, cursor and selection changes, [`Self::set_text`] and CRDT synchronization do not.
    /// It runs beside a bound action ([`Self::on_action`]), in either order.
    #[must_use]
    pub fn on_change(mut self, callback: impl FnMut(&str) + 'static) -> Self {
        self.on_change = Some(Box::new(callback));
        self.last_notified_text.clone_from(&self.text);
        self
    }

    #[must_use]
    pub fn on_action(mut self, binding: tilo_actions::ActionBinding<String>) -> Self {
        self.action = Some(ActionEmitter::new(crate::Bind::bound(
            binding.map_input(|edited: Edited| edited.after),
        )));
        self
    }

    #[must_use]
    #[cfg(feature = "model")]
    pub fn on_text_edit(mut self, binding: tilo_actions::ActionBinding<TextEdit>) -> Self {
        self.action = Some(ActionEmitter::new(crate::Bind::bound(binding.map_input(
            |Edited { before, after }: Edited| {
                splice_between(&before, &after).unwrap_or(TextEdit::ReplaceText { text: after })
            },
        ))));
        self
    }

    pub fn insert_at_cursor(&mut self, s: &str) {
        self.repaint = true;
        self.insert_str(s);
        self.notify_user_change(false);
    }

    pub fn delete_local_selection(&mut self) {
        self.delete_selection();
        self.notify_user_change(false);
    }

    pub fn cursor_pos(&self) -> usize {
        self.core.caret()
    }

    pub fn caret_position(&self) -> TextPosition {
        self.core.caret_position()
    }

    pub fn set_cursor_pos(&mut self, pos: usize) {
        self.repaint = true;
        self.pending_paste = None;
        self.core
            .set_caret(grapheme_boundary_at_or_before(&self.text, pos));
        self.goal_x = None;
    }

    pub fn set_caret_position(&mut self, position: TextPosition) {
        self.repaint = true;
        self.pending_paste = None;
        self.core.set_caret_position(TextPosition::with_affinity(
            grapheme_boundary_at_or_before(&self.text, position.byte),
            position.affinity,
        ));
        self.goal_x = None;
    }

    pub fn selection_range_public(&self) -> Option<(usize, usize)> {
        self.selection_range()
    }

    pub fn selection_anchor_focus_public(&self) -> Option<(usize, usize)> {
        self.core
            .has_selection()
            .then(|| (self.core.anchor(), self.core.caret()))
    }

    pub fn selection_anchor_focus_or_caret(&self) -> (usize, usize) {
        (self.core.anchor(), self.core.caret())
    }

    pub fn char_x_positions(&self) -> &[f64] {
        &self.char_x_positions
    }

    /// Whether the field's own value runs past the width it shows while the field is not being
    /// typed in, so its trailing edge is where the text is cut.
    fn shows_trailing_fade(&self, content_w: f64, visible: f64) -> bool {
        !self.plain && !self.multiline && !self.is_focused && content_w > visible + 0.5
    }

    pub fn scroll_x(&self) -> f64 {
        self.scroll_x
    }

    pub fn set_preserve_unfocused_scroll(&mut self, preserve: bool) {
        self.repaint = true;
        self.preserve_unfocused_scroll = preserve;
    }

    pub fn body_line_height(&self) -> f64 {
        self.line_height()
    }

    pub fn gutter_width(&self) -> f64 {
        self.code_gutter_w()
    }

    /// The font size the shaped single line was laid out at.
    #[cfg(any(test, feature = "test-support"))]
    pub fn shaped_font_size_for_test(&self) -> Option<f32> {
        self.single_layout
            .as_ref()
            .map(|layout| layout.buffer.metrics().font_size)
    }

    pub fn byte_at_point(&self, point: Point) -> usize {
        self.position_at_point(point).byte
    }

    pub fn position_at_point(&self, point: Point) -> TextPosition {
        self.resolve_position(point)
    }

    pub fn is_plain(&self) -> bool {
        self.plain
    }

    pub fn text_padding_x(&self, theme: &Theme) -> f64 {
        if self.plain {
            0.0
        } else if self.inset_buttons && !self.multiline {
            self.band()
        } else {
            f64::from(theme.padding_standard)
        }
    }

    pub fn text_inset_x(&self, theme: &Theme) -> f64 {
        if self.multiline {
            self.ml_left()
        } else {
            self.text_padding_x(theme)
        }
    }

    pub fn text_band(&self) -> (f64, f64) {
        if self.multiline {
            return (
                self.multiline_top() - self.shown_scroll_y(),
                self.line_height(),
            );
        }
        if !self.masked()
            && let Some(layout) = &self.single_layout
        {
            return (
                self.single_origin.y,
                f64::from(layout.buffer.metrics().line_height),
            );
        }
        let text_size = self.effective_font_size();
        let line_height = f64::from(text_size * LINE_HEIGHT_RATIO);
        let text_y = self.rect.y0 + (self.rect.height() - line_height) / 2.0;
        (text_y, line_height)
    }

    pub fn first_row_band(&self) -> (f64, f64) {
        if self.multiline {
            (
                self.multiline_top() - self.shown_scroll_y(),
                self.line_height(),
            )
        } else {
            self.text_band()
        }
    }

    pub fn line_style(&self, scale: f32) -> TextStyle {
        self.multiline_style(scale)
    }

    fn caret_x_at(&self, theme: &Theme, position: TextPosition) -> f64 {
        if !self.masked()
            && let Some(layout) = &self.single_layout
        {
            return self.shaped_origin().x
                + f64::from(
                    layout
                        .caret_geometry_at(self.text_to_layout_position(position))
                        .0,
                )
                - self.scroll_x;
        }
        let off = self
            .char_x_positions
            .get(position.byte)
            .copied()
            .unwrap_or_else(|| self.char_x_positions.last().copied().unwrap_or(0.0));
        self.rect.x0 + self.text_padding_x(theme) + off - self.scroll_x
    }

    /// Where the shaped layout's origin sits in the field. A painted line keeps the
    /// point its draw set; a line laid out but not painted (its paint reused, or its
    /// draw culled) still places carets and selections where the draw would, from the
    /// rect it was laid out at.
    fn shaped_origin(&self) -> Point {
        if self.multiline && !self.multiline_shaped {
            Point::new(
                self.rect.x0 + self.ml_left(),
                self.multiline_top() - self.shown_scroll_y(),
            )
        } else {
            self.single_origin
        }
    }

    fn caret_x(&self, theme: &Theme, byte: usize) -> f64 {
        self.caret_x_at(theme, TextPosition::new(byte))
    }

    /// Peer carets render through this too, so a remote caret is
    /// pixel-identical, only recoloured.
    pub fn caret_rect(&self, theme: &Theme, byte: usize) -> Rect {
        self.caret_rect_at(theme, TextPosition::new(byte))
    }

    /// Caret geometry for an exact byte-and-affinity position.
    pub fn caret_rect_at(&self, theme: &Theme, position: TextPosition) -> Rect {
        if self.multiline {
            if !self.masked()
                && let Some(layout) = &self.single_layout
            {
                let origin = self.shaped_origin();
                let (x, top, height) =
                    layout.caret_geometry_at(self.text_to_layout_position(position));
                let x = origin.x + f64::from(x);
                let y = origin.y + f64::from(top);
                return Rect::new(x, y, x + theme.caret_width, y + f64::from(height));
            }
            return self.caret_rect_ml(position.byte, theme.caret_width);
        }
        let x = self.caret_x_at(theme, position);
        let (text_y, line_height) = self.text_band();
        Rect::new(x, text_y, x + theme.caret_width, text_y + line_height)
    }

    pub fn selection_rect(&self, theme: &Theme, start: usize, end: usize) -> Rect {
        if !self.masked()
            && let Some(layout) = &self.single_layout
        {
            let origin = self.shaped_origin();
            let mut bands = layout
                .selection_rects(
                    self.text_to_layout_byte(start),
                    self.text_to_layout_byte(end),
                )
                .into_iter();
            if let Some((x0, y0, x1, y1)) = bands.next() {
                let mut rect = Rect::new(
                    origin.x + f64::from(x0) - self.scroll_x,
                    origin.y + f64::from(y0),
                    origin.x + f64::from(x1) - self.scroll_x,
                    origin.y + f64::from(y1),
                );
                for (x0, y0, x1, y1) in bands {
                    rect = rect.union(Rect::new(
                        origin.x + f64::from(x0) - self.scroll_x,
                        origin.y + f64::from(y0),
                        origin.x + f64::from(x1) - self.scroll_x,
                        origin.y + f64::from(y1),
                    ));
                }
                return rect;
            }
        }
        let x0 = self.caret_x(theme, start);
        let x1 = self.caret_x(theme, end);
        let (text_y, line_height) = self.text_band();
        Rect::new(x0.min(x1), text_y, x0.max(x1), text_y + line_height)
    }

    pub fn selection_rects(&self, theme: &Theme, start: usize, end: usize) -> Vec<Rect> {
        if !self.masked()
            && let Some(layout) = &self.single_layout
        {
            let origin = self.shaped_origin();
            return layout
                .selection_rects(
                    self.text_to_layout_byte(start),
                    self.text_to_layout_byte(end),
                )
                .into_iter()
                .map(|(x0, y0, x1, y1)| {
                    Rect::new(
                        origin.x + f64::from(x0) - self.scroll_x,
                        origin.y + f64::from(y0),
                        origin.x + f64::from(x1) - self.scroll_x,
                        origin.y + f64::from(y1),
                    )
                })
                .collect();
        }
        if !self.multiline {
            return vec![self.selection_rect(theme, start, end)];
        }
        let lh = self.line_height();
        let px = self.ml_left();
        let top = self.multiline_top();
        let mut out = Vec::new();
        for r in &self.lines {
            let lo = start.max(r.start);
            let hi = end.min(r.end);
            if lo > hi {
                continue;
            }
            // Selection continuing past this row's break: extend the
            // highlight past the last glyph to mark the newline.
            let spans_break = end > r.end;
            let x0 = self.x_in_row(r, lo);
            let mut x1 = self.x_in_row(r, hi);
            if spans_break && hi == r.end {
                x1 += f64::from(self.effective_font_size()) * 0.4;
            }
            if x1 - x0 < 0.5 {
                continue;
            }
            let y0 = top + r.y - self.shown_scroll_y();
            out.push(Rect::new(
                self.rect.x0 + px + x0,
                y0,
                self.rect.x0 + px + x1,
                y0 + lh,
            ));
        }
        out
    }

    fn effective_font_size(&self) -> f32 {
        self.font_size_override.unwrap_or_else(|| {
            self.themed_role_size
                .filter(|(role, _)| *role == self.text_role)
                .map_or_else(
                    || tilo_ui_base::tokens::typography::stock().size(self.text_role),
                    |(_, size)| size,
                )
        })
    }

    fn line_height(&self) -> f64 {
        if self.multiline_shaped
            && let Some(layout) = &self.single_layout
        {
            return f64::from(layout.buffer.metrics().line_height);
        }
        f64::from(self.effective_font_size() * self.line_height_ratio)
    }

    pub fn content_height(&self) -> f64 {
        if self.multiline_shaped
            && let Some(layout) = &self.single_layout
        {
            return f64::from(layout.height()) + self.multiline_padding_y() * 2.0;
        }
        let lh = self.line_height();
        let rows = u32::try_from(self.lines.len().max(1)).unwrap_or(u32::MAX);
        f64::from(rows) * lh + self.multiline_padding_y() * 2.0
    }

    fn x_in_row(&self, r: &VisualLine, byte: usize) -> f64 {
        let b = grapheme_boundary_at_or_before(&self.text, byte.clamp(r.start, r.end));
        let ci = self
            .text
            .get(r.start..b)
            .map_or(0, |s| graphemes(s).count());
        r.char_x
            .get(ci)
            .copied()
            .unwrap_or_else(|| r.char_x.last().copied().unwrap_or(0.0))
    }

    fn byte_of_row_char(&self, r: &VisualLine, ci: usize) -> usize {
        let Some(row_text) = self.text.get(r.start..r.end) else {
            return r.end;
        };
        match grapheme_indices(row_text).nth(ci) {
            Some((b, _)) => r.start.saturating_add(b),
            None => r.end,
        }
    }

    /// A byte at both the end of a soft-wrapped row and the start of the next
    /// lands on the next row's left edge, not a phantom position past the right edge.
    fn locate_ml(&self, byte: usize) -> (usize, f64) {
        if self.lines.is_empty() {
            return (0, 0.0);
        }
        for (i, r) in self.lines.iter().enumerate() {
            if byte >= r.start && byte < r.end {
                return (i, self.x_in_row(r, byte));
            }
        }
        for (i, r) in self.lines.iter().enumerate().rev() {
            if byte >= r.start && byte <= r.end {
                if byte == r.end
                    && !r.hard_break
                    && let Some(next) = self.lines.get(i.saturating_add(1))
                    && next.start == byte
                {
                    return (i.saturating_add(1), 0.0);
                }
                return (i, self.x_in_row(r, byte));
            }
        }
        let last = self.lines.len().saturating_sub(1);
        let Some(r) = self.lines.get(last) else {
            return (0, 0.0);
        };
        (last, self.x_in_row(r, r.end))
    }

    fn caret_rect_ml(&self, byte: usize, width: f64) -> Rect {
        let (i, x) = self.locate_ml(byte);
        let y = self.lines.get(i).map_or(0.0, |r| r.y);
        let cx = self.rect.x0 + self.ml_left() + x;
        let cy = self.multiline_top() + y - self.shown_scroll_y();
        Rect::new(cx, cy, cx + width, cy + self.line_height())
    }

    fn cursor_from_point(&self, pt: Point) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let lh = self.line_height();
        let local_y = pt.y - self.multiline_top() + self.shown_scroll_y();
        let max_row = self.lines.len().saturating_sub(1);
        let row = {
            let row_f = (local_y / lh).floor().max(0.0);
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "row_f is floored and clamped to >= 0.0 just above; Rust's `as` float-to-int cast saturates rather than UB for any out-of-range value, and the result is immediately bounded to max_row below"
            )]
            let candidate = row_f as usize;
            candidate.min(max_row)
        };
        let Some(r) = self.lines.get(row) else {
            return 0;
        };
        let rel_x = pt.x - (self.rect.x0 + self.ml_left());
        let mut best = 0usize;
        let mut best_d = f64::MAX;
        for (ci, &cx) in r.char_x.iter().enumerate() {
            let d = (rel_x - cx).abs();
            if d < best_d {
                best_d = d;
                best = ci;
            }
        }
        // Snapping to the very last boundary of a soft-wrapped row would jump
        // the caret to the next row's start; keep it on this row.
        let is_last = row == max_row;
        if best.saturating_add(1) == r.char_x.len() && !r.hard_break && !is_last && best > 0 {
            best = best.saturating_sub(1);
        }
        self.byte_of_row_char(r, best)
    }

    fn move_vertical(&mut self, down: bool, extend: bool) {
        if self.multiline_shaped
            && let Some(layout) = &self.single_layout
        {
            let position = self.text_to_layout_position(self.caret_position());
            let (x, top, height) = layout.caret_geometry_at(position);
            let goal = self.goal_x.unwrap_or_else(|| f64::from(x));
            let y = if down {
                top + height * 1.5
            } else {
                (top - height * 0.5).max(0.0)
            };
            #[allow(
                clippy::cast_possible_truncation,
                reason = "goal is a bounded on-screen x coordinate for vello/layout hit-testing, never near f32's range"
            )]
            let goal_x32 = goal as f32;
            let target = self.layout_to_text_position(layout.hit_position(goal_x32, y));
            self.set_cursor_position(target, extend);
            self.goal_x = Some(goal);
            return;
        }
        if self.lines.is_empty() {
            return;
        }
        let (i, cur_x) = self.locate_ml(self.core.caret());
        let goal = self.goal_x.unwrap_or(cur_x);
        let target = if down {
            if let Some(next) = i.checked_add(1).filter(|&n| n < self.lines.len()) {
                next
            } else {
                self.set_cursor(self.text.len(), extend);
                self.goal_x = Some(goal);
                return;
            }
        } else if i > 0 {
            i.saturating_sub(1)
        } else {
            self.set_cursor(0, extend);
            self.goal_x = Some(goal);
            return;
        };
        let Some(r) = self.lines.get(target) else {
            return;
        };
        let mut best = 0usize;
        let mut best_d = f64::MAX;
        for (ci, &cx) in r.char_x.iter().enumerate() {
            let d = (goal - cx).abs();
            if d < best_d {
                best_d = d;
                best = ci;
            }
        }
        let is_last = target == self.lines.len().saturating_sub(1);
        if best.saturating_add(1) == r.char_x.len() && !r.hard_break && !is_last && best > 0 {
            best = best.saturating_sub(1);
        }
        let byte = self.byte_of_row_char(r, best);
        self.set_cursor(byte, extend);
        self.goal_x = Some(goal);
    }

    pub fn vertical_goal_x(&self) -> f64 {
        if let Some(goal) = self.goal_x {
            return self.single_origin.x + goal;
        }
        self.caret_rect_at(&Theme::dark(), self.caret_position()).x0
    }

    pub fn set_vertical_goal_x(&mut self, x: f64) {
        self.goal_x = Some(x - self.single_origin.x);
    }

    pub fn move_visual_row(&mut self, down: bool) {
        self.move_vertical(down, false);
    }

    pub fn set_selection_at(&mut self, anchor: usize, cursor: TextPosition) {
        self.pending_paste = None;
        let anchor = anchor.min(self.text.len());
        let byte = cursor.byte.min(self.text.len());
        self.core
            .set_selection_position(anchor, TextPosition::with_affinity(byte, cursor.affinity));
    }

    pub fn has_visual_row(&self, down: bool) -> bool {
        if let Some(layout) = &self.single_layout {
            let (_, top, height) =
                layout.caret_geometry_at(self.text_to_layout_position(self.caret_position()));
            return if down {
                top + height < layout.height() - 0.5
            } else {
                top > 0.5
            };
        }
        let (row, _) = self.locate_ml(self.core.caret());
        if down {
            row.saturating_add(1) < self.lines.len()
        } else {
            row > 0
        }
    }

    fn build_lines(&mut self, tr: &mut TextRenderer, avail_w: f64) {
        let mut wrap = LineWrap {
            size: self.effective_font_size(),
            wrap_w: if avail_w > 1.0 { avail_w } else { f64::MAX },
            lh: self.line_height(),
            y: 0.0,
            lines: Vec::new(),
        };
        let mut para_start = 0usize;
        while let Some(tail) = self.text.get(para_start..) {
            let rel_nl = tail.find('\n');
            let para_end = rel_nl.map_or(self.text.len(), |i| para_start.saturating_add(i));
            self.wrap_paragraph(tr, &mut wrap, para_start..para_end, rel_nl.is_some());
            match rel_nl {
                Some(i) => para_start = para_start.saturating_add(i).saturating_add(1),
                None => break,
            }
        }
        self.lines = wrap.lines;
    }

    /// Uses UAX #14 opportunities, matching cosmic-text's shaped layout. It
    /// falls back to an extended-grapheme boundary only when an unbreakable
    /// segment is itself wider than `wrap_w`.
    ///
    /// Every index below (`a`, `b`, `k`, `row_start_k`, `next_break`) is kept
    /// in range by this function's own loop invariants — `k < nchars ==
    /// boundaries.len() - 1` throughout, and `push_row` is only ever called
    /// with `a <= b <= nchars`. The `.get`/`unwrap_or` fallbacks below exist
    /// so a future change to this invariant degrades gracefully instead of
    /// panicking; they are not expected to trigger.
    fn wrap_paragraph(
        &self,
        tr: &mut TextRenderer,
        wrap: &mut LineWrap,
        span: Range<usize>,
        hard_break: bool,
    ) {
        let Range { start, end } = span;
        let (size, wrap_w, lh) = (wrap.size, wrap.wrap_w, wrap.lh);
        let (y, out) = (&mut wrap.y, &mut wrap.lines);
        let Some(para) = self.text.get(start..end) else {
            return;
        };
        let mut boundaries: Vec<usize> = grapheme_indices(para).map(|(i, _)| i).collect();
        boundaries.push(para.len()); // end sentinel
        let cum: Vec<f64> = boundaries
            .iter()
            .map(|&b| {
                f64::from(
                    self.measure_str(
                        tr,
                        &self.display_slice(start, start.saturating_add(b)),
                        size,
                    )
                    .0,
                )
            })
            .collect();
        let nchars = boundaries.len().saturating_sub(1);
        if nchars == 0 {
            out.push(VisualLine {
                start,
                end,
                hard_break,
                char_x: vec![0.0],
                y: *y,
            });
            *y += lh;
            return;
        }
        let push_row = |out: &mut Vec<VisualLine>, y: &mut f64, a: usize, b: usize, hard: bool| {
            let base = cum.get(a).copied().unwrap_or(0.0);
            let char_x: Vec<f64> = (a..=b)
                .map(|j| cum.get(j).copied().unwrap_or(base) - base)
                .collect();
            out.push(VisualLine {
                start: start.saturating_add(boundaries.get(a).copied().unwrap_or(0)),
                end: start.saturating_add(boundaries.get(b).copied().unwrap_or(para.len())),
                hard_break: hard,
                char_x,
                y: *y,
            });
            *y += lh;
        };
        let breaks: Vec<usize> = line_break_opportunities(para)
            .map(|(byte, _)| byte)
            .collect();
        let mut next_break = 0usize;
        let mut row_start_k = 0usize;
        let mut last_break_k: Option<usize> = None;
        let mut k = 0usize;
        while k < nchars {
            let boundary_k = boundaries.get(k).copied().unwrap_or(usize::MAX);
            while breaks
                .get(next_break)
                .is_some_and(|&byte| byte <= boundary_k)
            {
                if breaks.get(next_break) == Some(&boundary_k) && k > row_start_k {
                    last_break_k = Some(k);
                }
                next_break = next_break.saturating_add(1);
            }
            let row_w = cum.get(k.saturating_add(1)).copied().unwrap_or(0.0)
                - cum.get(row_start_k).copied().unwrap_or(0.0);
            if row_w > wrap_w && k > row_start_k {
                let break_k = last_break_k
                    .filter(|&candidate| candidate > row_start_k)
                    .unwrap_or(k);
                push_row(out, y, row_start_k, break_k, false);
                row_start_k = break_k;
                last_break_k = None;
                continue;
            }
            k = k.saturating_add(1);
        }
        push_row(out, y, row_start_k, nchars, hard_break);
    }

    fn draw_text_run(
        &self,
        scene: &mut Scene,
        tr: &mut TextRenderer,
        text: &str,
        size: f32,
        color: vello::peniko::Color,
        origin: Affine,
    ) {
        if let Some(fam) = &self.family {
            tr.draw_style(
                scene,
                text,
                color,
                origin,
                None,
                &TextStyle::new(size).with_family(fam.clone()),
            );
        } else {
            tr.draw_style(
                scene,
                text,
                color,
                origin,
                None,
                &TextStyle::new(size).with_family(self.role_family()),
            );
        }
    }

    fn drop_shaped_layouts(&mut self) {
        self.single_layout = None;
        self.alternate_layouts.clear();
    }

    fn select_layout_for_width(&mut self, tr: &mut TextRenderer, width: f32) {
        let Some(current_width) = self
            .shaped_preparation
            .as_ref()
            .map(Preparation::width)
            .filter(|_| self.single_layout.is_some())
        else {
            return;
        };
        if current_width.to_bits() == width.to_bits() {
            return;
        }
        if self.holds_secret() {
            // Never keep a second copy of a revealed secret.
            self.alternate_layouts.clear();
            return;
        }
        let Some(layout) = self.single_layout.take() else {
            return;
        };
        let current = AlternateLayout {
            layout,
            preparation: self.shaped_preparation.take(),
            signature: self.shaped_layout_signature,
        };
        let found = self.alternate_layouts.iter().position(|alternate| {
            alternate
                .preparation
                .as_ref()
                .is_some_and(|prepared| prepared.width().to_bits() == width.to_bits())
        });
        if let Some(index) = found {
            let alternate = self.alternate_layouts.remove(index);
            self.single_layout = Some(alternate.layout);
            self.shaped_preparation = alternate.preparation;
            self.shaped_layout_signature = alternate.signature;
        } else if self.alternate_layouts.len() < MAX_ALTERNATE_LAYOUTS {
            self.single_layout = Some(current.layout.duplicate(&mut tr.font_system));
        } else {
            self.single_layout = self.alternate_layouts.pop().map(|oldest| oldest.layout);
        }
        self.alternate_layouts.insert(0, current);
    }

    fn refresh_layout_epoch(&mut self, renderer: &TextRenderer) {
        if self
            .shaped_layout_epoch
            .as_ref()
            .is_none_or(|epoch| !Arc::ptr_eq(epoch, renderer.layout_epoch()))
        {
            self.drop_shaped_layouts();
            self.shaped_layout_epoch = Some(Arc::clone(renderer.layout_epoch()));
        }
    }

    fn ensure_shaped_layout(
        &mut self,
        tr: &mut TextRenderer,
        theme: &Theme,
        style: &TextStyle,
        available_width: f32,
    ) {
        self.adopt_layout_syntax(theme);
        self.ensure_palette_layout(tr, &theme.tokens.syntax, style, available_width);
    }

    fn adopt_layout_syntax(&mut self, theme: &Theme) {
        if self.layout_syntax.as_ref() != Some(&theme.tokens.syntax) {
            self.layout_syntax = Some(theme.tokens.syntax.clone());
        }
    }

    fn ensure_palette_layout(
        &mut self,
        tr: &mut TextRenderer,
        syntax: &SyntaxPalette,
        style: &TextStyle,
        available_width: f32,
    ) {
        self.refresh_layout_epoch(tr);
        self.select_layout_for_width(tr, available_width);
        if self.single_layout.is_some()
            && self
                .shaped_preparation
                .as_ref()
                .is_some_and(|prepared| prepared.matches(self, style, available_width, syntax))
        {
            return;
        }
        self.refresh_highlight();
        let display = self.layout_display_text();
        let spans = if self.paints_highlight() {
            Vec::new()
        } else {
            self.palette_display_spans(syntax)
        };
        debug_assert!(
            spans.is_empty()
                || spans
                    .iter()
                    .map(|span| span.text.as_str())
                    .collect::<String>()
                    == display
        );
        let signature = Self::attributed_signature(
            self.shaped_signature(&display, &style.family, style.size, Some(available_width)),
            &spans,
        );
        let browser_emoji = tr.browser_color_emoji_installed();
        let mut layout = if spans.iter().all(RichSpan::is_unstyled) {
            RichTextLayout::shape_paragraphs_reusing_browser(
                &mut tr.font_system,
                &display,
                style,
                Some(available_width),
                self.align,
                self.single_layout.take(),
                browser_emoji,
                self.alternate_layouts
                    .first()
                    .map(|alternate| &alternate.layout),
            )
        } else {
            RichTextLayout::shape_styled_reusing_browser(
                &mut tr.font_system,
                &spans,
                style,
                Some(available_width),
                self.align,
                self.single_layout.take(),
                browser_emoji,
            )
        };
        if self.holds_secret() {
            layout.discard_prepared_inputs();
        }
        tr.note_browser_rich_layout(&layout);
        if self.core.has_preedit() {
            let start = self.core.caret().min(self.text.len());
            layout.add_underline(start..start.saturating_add(self.core.preedit().len()));
        }
        self.underline_links(&mut layout);
        if !self.row_bands.is_empty() {
            layout.set_row_bands(&mut tr.font_system, &self.row_bands);
        }
        self.single_layout = Some(layout);
        self.shaped_layout_signature = signature;
        self.shaped_preparation = Preparation::capture(self, style, available_width, Some(syntax));
    }

    fn multiline_style(&self, scale: f32) -> TextStyle {
        let family = self.family.clone().unwrap_or(self.role_family());
        let mut style = TextStyle::new(self.effective_font_size() * scale)
            .with_line_height(self.line_height_ratio)
            .with_weight(self.text_role.weight())
            .with_family(family);
        style.scaling = TextScaling::Resolved;
        style.kind = self.kind.text_kind();
        if self.kind == TextInputKind::Code {
            style.wrap_mode = tilo_ui_base::text_render::TextWrapMode::Indented;
        }
        style
    }

    fn update_gutter_metrics(&mut self, tr: &mut TextRenderer, style: &TextStyle, scale: f32) {
        if !self.gutter || !self.multiline {
            self.measured_gutter_width = 0.0;
            return;
        }
        let lines = self
            .text
            .bytes()
            .filter(|&byte| byte == b'\n')
            .count()
            .saturating_add(1);
        let label = lines.max(10).to_string();
        let (number_width, _) = tr.measure_style(&label, None, style);
        self.measured_gutter_width =
            f64::from(number_width) + (GUTTER_PAD_L + GUTTER_PAD_R) * f64::from(scale);
    }

    /// Keeps the caret in view by adjusting `self.scroll_y`. Only re-centres
    /// when the caret moved since the last draw, so a wheel scroll away from
    /// it sticks.
    fn update_ml_scroll(&mut self, caret_top: f32, caret_height: f32, layout_height: f32) {
        let view_height = (self.rect.height() - self.multiline_padding_y() * 2.0).max(1.0);
        if self.is_focused && self.last_scroll_caret != Some(self.core.caret()) {
            if f64::from(caret_top) - self.scroll_y < 0.0 {
                self.scroll_y = f64::from(caret_top);
            } else if f64::from(caret_top + caret_height) - self.scroll_y > view_height {
                self.scroll_y = f64::from(caret_top + caret_height) - view_height;
            }
        } else if !self.is_focused && !self.preserve_unfocused_scroll && !self.hand_scrolled {
            self.scroll_y = 0.0;
        }
        self.last_scroll_caret = Some(self.core.caret());
        let max_scroll = (f64::from(layout_height) - view_height).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    /// Embedded auto-height editors must reserve exactly the paragraph and
    /// padding used by painting, including attributed runs and empty lines.
    pub fn measure_wrapped_content(
        &mut self,
        width: f32,
        tr: &mut TextRenderer,
        theme: &Theme,
    ) -> f32 {
        self.prepare_theme(theme);
        self.gutter_text_scale = f64::from(self.scale_for(theme.text_scale));
        let available = (f64::from(width) - self.ml_left() - self.ml_pad_x()).max(1.0);
        let style = self.multiline_style(self.scale_for(theme.text_scale));
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a widget width bounded by the screen fits f32"
        )]
        let available_width = available as f32;
        self.ensure_shaped_layout(tr, theme, &style, available_width);
        let minimum =
            self.effective_font_size() * self.scale_for(theme.text_scale) * self.line_height_ratio;
        let height = self
            .single_layout
            .as_ref()
            .map_or(minimum, |layout| layout.height().max(minimum));
        let height = f64::from(height) + if self.compact_multiline { 0.0 } else { 16.0 };
        // The field's least height, as [`Self::measure`] gives it: a wrapping chrome'd field
        // is at least a band tall (a finger's target under a coarse pointer). A line measured
        // through here is the leaf of a decorator (`RichInput`), the only measure it gets, so
        // without the floor it would come out shorter than the same field laid out as a node.
        let floor = self.multiline_floor(self.scale_for(theme.text_scale));
        #[allow(
            clippy::cast_possible_truncation,
            reason = "content height is a bounded on-screen size for taffy layout, never near f32's range"
        )]
        let height = height.max(floor) as f32;
        height
    }

    pub fn prepare_wrapped_layout(&mut self, tr: &mut TextRenderer, theme: &Theme) {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "bounded widget geometry is consumed by the f32 text layout API"
        )]
        let width = self.rect.width() as f32;
        self.measure_wrapped_content(width, tr, theme);
        self.single_origin = Point::new(
            self.rect.x0 + self.ml_left(),
            self.multiline_top() - self.shown_scroll_y(),
        );
        self.multiline_shaped = true;
    }

    fn draw_code_gutter_background(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        gutter_width: f64,
    ) {
        if gutter_width <= 0.0 {
            return;
        }
        let gutter = Rect::new(
            self.rect.x0,
            self.rect.y0,
            self.rect.x0 + gutter_width,
            self.rect.y1,
        );
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            theme
                .tokens
                .colors
                .lift_on(theme.tokens.colors.surfaces.raised, 0.5)
                .with_alpha_factor(0.35),
            None,
            &gutter,
        );
        let edge = self.rect.x0 + gutter_width;
        scene.stroke(
            &Stroke::new(1.0),
            transform,
            tilo_ui_base::surface::edge_on(theme.tokens.colors.surfaces.raised),
            None,
            &vello::kurbo::Line::new((edge, self.rect.y0), (edge, self.rect.y1)),
        );
    }

    fn current_line_band(&self, theme: &Theme) -> Option<vello::peniko::Color> {
        (self.highlight_current_line && self.is_focused && !self.shows_placeholder()).then(|| {
            theme
                .tokens
                .colors
                .lift_on(theme.tokens.colors.surfaces.raised, 0.5)
                .with_alpha_factor(0.6)
        })
    }

    fn draw_current_line_band(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        caret_byte: usize,
        gutter_width: f64,
    ) {
        let Some(band_color) = self.current_line_band(theme) else {
            return;
        };
        let Some(layout) = &self.single_layout else {
            return;
        };
        for (top, height) in layout.logical_line_bands(caret_byte) {
            let y0 = self.single_origin.y + f64::from(top);
            let band = Rect::new(
                self.rect.x0 + gutter_width,
                y0,
                self.rect.x1,
                y0 + f64::from(height),
            );
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                band_color,
                None,
                &band,
            );
        }
    }

    pub fn suppress_caret_paint(&mut self, suppressed: bool) {
        self.caret_paint_suppressed = suppressed;
    }

    fn draw_ml_caret(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        (caret_position, shape): (TextPosition, &RoundedRect),
    ) {
        self.ml_caret = None;
        if !self.is_focused || !tilo_ui_base::caret_owner::shown() || self.effectively_disabled() {
            return;
        }
        let Some(layout) = self.single_layout.as_ref() else {
            return;
        };
        let (x, top, height) = layout.caret_geometry_at(caret_position);
        let caret = Rect::new(
            self.single_origin.x + f64::from(x),
            self.single_origin.y + f64::from(top),
            self.single_origin.x + f64::from(x) + theme.caret_width,
            self.single_origin.y + f64::from(top + height),
        );
        self.ml_caret = Some((caret, *shape));
        if self.caret_paint_suppressed {
            return;
        }
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            theme.tokens.colors.intent.accent_ink,
            None,
            &caret,
        );
    }

    pub fn paints_shaped_caret(&self) -> bool {
        self.multiline && !self.masked()
    }

    /// Paint the caret the last draw left out ([`Self::suppress_caret_paint`]) within the field's
    /// clip, so a host can keep it in a damage part of its own. Returns where it painted; `None`
    /// when the last draw showed no caret, the clip hides it, or this already painted it.
    pub fn draw_caret_apart(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
    ) -> Option<Rect> {
        if !tilo_ui_base::caret_owner::shown() {
            self.ml_caret = None;
            return None;
        }
        let (caret, shape) = self.ml_caret.take()?;
        let bounds = shape.rect();
        let painted = caret.intersect(bounds);
        if painted.width() <= 0.0 || painted.height() <= 0.0 {
            return None;
        }
        let color = theme.tokens.colors.intent.accent_ink;
        let radii = shape.radii();
        let radius = radii
            .top_left
            .max(radii.top_right)
            .max(radii.bottom_left)
            .max(radii.bottom_right);
        let clear_of_corners = (caret.x0 >= bounds.x0 + radius && caret.x1 <= bounds.x1 - radius)
            || (caret.y0 >= bounds.y0 + radius && caret.y1 <= bounds.y1 - radius);
        if clear_of_corners {
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                color,
                None,
                &painted,
            );
        } else {
            scene.push_layer(
                vello::peniko::Fill::NonZero,
                BlendMode::default(),
                1.0,
                transform,
                &shape,
            );
            scene.fill(vello::peniko::Fill::NonZero, transform, color, None, &caret);
            scene.pop_layer();
        }
        Some(painted)
    }

    /// Every unmasked multiline input — attributed source code included — uses the same shaped
    /// paragraph for paint, wrapping, carets, selection, hit-testing, vertical movement and IME
    /// composition. `visible` is the part of the field the host's viewport shows; glyph rows wholly
    /// outside it are not encoded.
    fn draw_multiline_shaped(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        tr: &mut TextRenderer,
        theme: &Theme,
        shape: &RoundedRect,
        visible: Rect,
    ) {
        self.prompt_fit = None;
        let size = self.effective_font_size();
        let style = self.multiline_style(self.scale_for(theme.text_scale));
        self.update_gutter_metrics(tr, &style, self.scale_for(theme.text_scale));
        let left = self.ml_left();
        #[allow(
            clippy::cast_possible_truncation,
            reason = "widget width is a bounded on-screen size for vello/layout math, never near f32's range"
        )]
        let available_width = (self.rect.width() - left - self.ml_pad_x()).max(1.0) as f32;
        #[cfg(test)]
        let probe = crate::frame_probe::span("text.shape");
        self.ensure_shaped_layout(tr, theme, &style, available_width);
        #[cfg(test)]
        drop(probe);

        let caret_position = if self.core.has_preedit() {
            TextPosition::new(self.preedit_layout_caret())
        } else {
            self.text_to_layout_position(self.caret_position())
        };
        let caret_byte = caret_position.byte;
        let scrolls_to_caret = self.is_focused && self.last_scroll_caret != Some(self.core.caret());
        let Some((caret_top, caret_height, layout_height)) =
            self.single_layout.as_ref().map(|layout| {
                let (top, height) = if scrolls_to_caret {
                    let (_, top, height) = layout.caret_geometry_at(caret_position);
                    (top, height)
                } else {
                    (0.0, 0.0)
                };
                (top, height, layout.height())
            })
        else {
            return;
        };
        self.update_ml_scroll(caret_top, caret_height, layout_height);
        self.single_origin = Point::new(
            self.rect.x0 + left,
            self.multiline_top() - self.shown_scroll_y(),
        );
        self.multiline_shaped = true;
        self.lines.clear();

        // A scrolling preview keeps the same breathing room at both ends.
        // Clip in the existing layer so the next row cannot peek through the inset.
        let inset = self.multiline_padding_y();
        let body;
        let shape = if self.read_only
            && self.rect.height() > 2.0 * inset
            && f64::from(layout_height) + 2.0 * inset > self.rect.height() + 0.5
        {
            body = RoundedRect::from_rect(self.rect.inflate(0.0, -inset), shape.radii());
            &body
        } else {
            shape
        };

        scene.push_layer(
            vello::peniko::Fill::NonZero,
            BlendMode::default(),
            1.0,
            transform,
            shape,
        );

        let gutter_width = self.code_gutter_w();
        self.draw_code_gutter_background(scene, transform, theme, gutter_width);
        self.draw_current_line_band(scene, transform, theme, caret_byte, gutter_width);

        // What a copy keeps on screen is not encoded again (`draw_cull`).
        let _kept = tilo_ui_base::draw_cull::keep_scope(scene, self.field_keep(transform, theme));
        let leave_out = self.paint_selection_keeping_lines(
            (scene, transform),
            tr,
            theme,
            &style,
            (visible, gutter_width, caret_byte),
        );

        #[allow(
            clippy::arithmetic_side_effects,
            reason = "Affine transform composition over f64 screen coordinates"
        )]
        let text_transform =
            transform * Affine::translate((self.single_origin.x, self.single_origin.y));
        if self.shows_placeholder() {
            self.draw_placeholder(
                scene,
                tr,
                theme,
                text_transform,
                available_width,
                size * self.scale_for(theme.text_scale),
            );
        } else if let Some(layout) = &self.single_layout {
            let color = if self.effectively_disabled() {
                theme.text_dim
            } else {
                theme.text_primary
            };
            let syntax = &theme.tokens.syntax;
            let paint = |byte: usize| self.highlight_color_at(byte, syntax);
            #[cfg(test)]
            let _probe = crate::frame_probe::span("text.rows");
            tr.draw_rich_in_clip_painted_leaving_out(
                scene,
                layout,
                text_transform,
                color,
                (transform.transform_rect_bbox(visible), &leave_out),
                self.paints_highlight()
                    .then_some(&paint as &dyn Fn(usize) -> Option<vello::peniko::Color>),
            );
            self.tint_selected_emoji(scene, text_transform, theme, layout);
        }

        #[cfg(test)]
        let probe = crate::frame_probe::span("text.gutter");
        self.draw_gutter_line_numbers(
            scene,
            transform,
            tr,
            theme,
            &style,
            caret_byte,
            (gutter_width, visible, &leave_out),
        );
        #[cfg(test)]
        drop(probe);
        self.draw_ml_caret(scene, transform, theme, (caret_position, shape));
        scene.pop_layer();
    }

    fn update_ml_body_scroll(&mut self, lh: f64) {
        let (caret_row, _) = self.locate_ml(self.core.caret());
        let caret_top = self.lines.get(caret_row).map_or(0.0, |r| r.y);
        let caret_bot = caret_top + lh;
        let view_h = self.rect.height() - self.multiline_padding_y() * 2.0;
        let caret_moved = self.last_scroll_caret != Some(self.core.caret());
        if self.is_focused {
            if caret_moved {
                if caret_top - self.scroll_y < 0.0 {
                    self.scroll_y = caret_top;
                } else if caret_bot - self.scroll_y > view_h {
                    self.scroll_y = caret_bot - view_h;
                }
            }
        } else if !self.preserve_unfocused_scroll && !self.hand_scrolled {
            self.scroll_y = 0.0;
        }
        self.last_scroll_caret = Some(self.core.caret());
        let rows = f64::from(u32::try_from(self.lines.len()).unwrap_or(u32::MAX));
        let content_h = rows * lh;
        let max_scroll = (content_h - view_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    /// Per-row logical-line index and whether the row starts a new logical
    /// line (a row starts one iff the previous row ended at a hard `\n`),
    /// plus which logical line the caret is on.
    fn ml_body_row_metadata(&self) -> LogicalRows {
        let mut line_of_row: Vec<usize> = Vec::with_capacity(self.lines.len());
        let mut is_line_start: Vec<bool> = Vec::with_capacity(self.lines.len());
        let mut cur_line = 0usize;
        let mut prev_hard_break = false;
        for (i, line) in self.lines.iter().enumerate() {
            let starts_new_line = i == 0 || prev_hard_break;
            if i > 0 && prev_hard_break {
                cur_line = cur_line.saturating_add(1);
            }
            line_of_row.push(cur_line);
            is_line_start.push(starts_new_line);
            prev_hard_break = line.hard_break;
        }
        let caret_idx = self.core.caret().min(self.text.len());
        let caret_line = self
            .text
            .get(..caret_idx)
            .map_or(0, |s| s.bytes().filter(|&b| b == b'\n').count());
        LogicalRows {
            line_of_row,
            is_line_start,
            caret_line,
        }
    }

    fn draw_body_current_line_band(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        rows: &LogicalRows,
        lh: f64,
        gutter_w: f64,
    ) {
        let (line_of_row, caret_line) = (&rows.line_of_row, rows.caret_line);
        let Some(band_color) = self.current_line_band(theme) else {
            return;
        };
        let view_h = self.rect.height() - self.multiline_padding_y() * 2.0;
        for (row, &lor) in self.lines.iter().zip(line_of_row.iter()) {
            if lor != caret_line {
                continue;
            }
            let top = row.y - self.shown_scroll_y();
            if top + lh < 0.0 || top > view_h {
                continue;
            }
            let y0 = self.multiline_top() + top;
            let band = Rect::new(self.rect.x0 + gutter_w, y0, self.rect.x1, y0 + lh);
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                band_color,
                None,
                &band,
            );
        }
    }

    fn collect_ml_body_rows(
        &self,
        rows: &LogicalRows,
        lh: f64,
        text_color: vello::peniko::Color,
        theme: &Theme,
    ) -> (RowDraws, GutterNums) {
        let LogicalRows {
            line_of_row,
            is_line_start,
            caret_line,
        } = rows;
        let caret_line = *caret_line;
        let view_h = self.rect.height() - self.multiline_padding_y() * 2.0;
        let gutter_w = self.code_gutter_w();
        let mut row_draws: RowDraws = Vec::new();
        let mut gutter_nums: GutterNums = Vec::new();
        for (i, ((line, &li), &starts_new_line)) in self
            .lines
            .iter()
            .zip(line_of_row.iter())
            .zip(is_line_start.iter())
            .enumerate()
        {
            let top = line.y - self.shown_scroll_y();
            if top + lh < 0.0 || top > view_h {
                continue;
            }
            if gutter_w > 0.0 && starts_new_line {
                gutter_nums.push((line.y, li.saturating_add(1).to_string(), li == caret_line));
            }
            let segs = self.row_segments(i, li, text_color, theme);
            if !segs.is_empty() {
                row_draws.push((line.y, segs));
            }
        }
        (row_draws, gutter_nums)
    }

    fn draw_body_gutter_numbers(
        &self,
        scene: &mut Scene,
        transform: Affine,
        tr: &mut TextRenderer,
        theme: &Theme,
        size: f32,
        gutter_w: f64,
        gutter_nums: &[(f64, String, bool)],
    ) {
        if gutter_w <= 0.0 {
            return;
        }
        for (ry, num, current) in gutter_nums {
            let w = f64::from(self.measure_str(tr, num, size).0);
            let x = self.rect.x0 + gutter_w - GUTTER_PAD_R * self.gutter_text_scale - w;
            #[allow(
                clippy::arithmetic_side_effects,
                reason = "Affine transform composition over f64 screen coordinates"
            )]
            let origin =
                transform * Affine::translate((x, self.multiline_top() + ry - self.scroll_y));
            let col = if *current {
                theme.text_primary
            } else {
                theme.text_dim
            };
            self.draw_text_run(scene, tr, num, size, col, origin);
        }
    }

    fn draw_body_rows(
        &self,
        scene: &mut Scene,
        transform: Affine,
        tr: &mut TextRenderer,
        size: f32,
        left: f64,
        row_draws: &[(f64, Vec<Seg>)],
    ) {
        for (ry, segs) in row_draws {
            for (text, x, color) in segs {
                if text.is_empty() {
                    continue;
                }
                #[allow(
                    clippy::arithmetic_side_effects,
                    reason = "Affine transform composition over f64 screen coordinates"
                )]
                let origin = transform
                    * Affine::translate((
                        self.rect.x0 + left + x,
                        self.multiline_top() + ry - self.scroll_y,
                    ));
                self.draw_text_run(scene, tr, text, size, *color, origin);
            }
        }
    }

    fn draw_multiline_body(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        tr: &mut TextRenderer,
        theme: &Theme,
        shape: &RoundedRect,
    ) {
        self.prompt_fit = None;
        let size = self.effective_font_size();
        let lh = self.line_height();
        let left = self.ml_left();
        let gutter_w = self.code_gutter_w();
        let avail_w = self.rect.width() - left - self.ml_pad_x();
        self.build_lines(tr, avail_w);
        self.refresh_highlight();
        self.update_ml_body_scroll(lh);

        scene.push_layer(
            vello::peniko::Fill::NonZero,
            BlendMode::default(),
            1.0,
            transform,
            shape,
        );

        let rows = self.ml_body_row_metadata();
        self.draw_code_gutter_background(scene, transform, theme, gutter_w);
        self.draw_body_current_line_band(scene, transform, theme, &rows, lh, gutter_w);

        if let Some((s, e)) = self.selection_range() {
            let sel_color = theme.tokens.colors.intent.selection_tint;
            for r in self.selection_rects(theme, s, e) {
                scene.fill(vello::peniko::Fill::NonZero, transform, sel_color, None, &r);
            }
        }

        if self.shows_placeholder() {
            #[allow(
                clippy::arithmetic_side_effects,
                reason = "Affine transform composition over f64 screen coordinates"
            )]
            let origin = transform
                * Affine::translate((self.rect.x0 + left, self.multiline_top() - self.scroll_y));
            self.draw_placeholder(
                scene,
                tr,
                theme,
                origin,
                avail_w as f32,
                size * self.scale_for(theme.text_scale),
            );
        }

        let text_color = if self.effectively_disabled() {
            theme.text_dim
        } else {
            theme.text_primary
        };
        let (row_draws, gutter_nums) = self.collect_ml_body_rows(&rows, lh, text_color, theme);

        self.draw_body_gutter_numbers(scene, transform, tr, theme, size, gutter_w, &gutter_nums);
        self.draw_body_rows(scene, transform, tr, size, left, &row_draws);

        if !self.caret_paint_suppressed
            && self.is_focused
            && tilo_ui_base::caret_owner::shown()
            && !self.effectively_disabled()
        {
            let caret = self.caret_rect_ml(self.core.caret(), theme.caret_width);
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                theme.tokens.colors.intent.accent_ink,
                None,
                &caret,
            );
        }

        scene.pop_layer();
    }

    /// Splits the row against the logical line's [`Span`]s when a
    /// highlighter is set, gaps kept `default`. Returned `x` is line-relative
    /// (add [`ml_left`] + `rect.x0` to place it).
    fn row_segments(
        &self,
        i: usize,
        line_idx: usize,
        default: vello::peniko::Color,
        theme: &Theme,
    ) -> Vec<Seg> {
        let Some(r) = self.lines.get(i) else {
            return Vec::new();
        };
        let (rs, re) = (r.start, r.end);
        let mut out: Vec<Seg> = Vec::new();
        if self.highlighter.is_some()
            && let Some(spans) = self.hl_spans.get(line_idx)
            && let Some(&ls) = self.hl_line_starts.get(line_idx)
        {
            let mut cur = rs;
            for sp in spans {
                let ss = ls.saturating_add(sp.range.start);
                let se = ls.saturating_add(sp.range.end);
                let a = ss.max(rs).max(cur);
                let b = se.min(re);
                if a >= b {
                    continue;
                }
                if a > cur
                    && let Some(before) = self.text.get(cur..a)
                {
                    out.push((before.to_string(), self.x_in_row(r, cur), default));
                }
                if let Some(mid) = self.text.get(a..b) {
                    out.push((
                        mid.to_string(),
                        self.x_in_row(r, a),
                        theme.tokens.syntax.color(sp.kind),
                    ));
                }
                cur = b;
            }
            if cur < re
                && let Some(tail) = self.text.get(cur..re)
            {
                out.push((tail.to_string(), self.x_in_row(r, cur), default));
            }
        } else {
            let text = self.display_slice(rs, re);
            if !text.is_empty() {
                out.push((text, 0.0, default));
            }
        }
        out
    }

    pub fn take_dirty(&mut self) -> Option<String> {
        if self.dirty {
            self.dirty = false;
            Some(self.text.clone())
        } else {
            None
        }
    }

    pub fn acknowledge_layout_measure(&mut self) {
        self.layout_dirty = false;
    }

    pub fn apply_layout_external(&mut self, rect: Rect) {
        self.moved = true;
        self.single_origin.x += rect.x0 - self.rect.x0;
        self.single_origin.y += rect.y0 - self.rect.y0;
        self.rect = rect;
        self.refresh_multiline_origin();
        self.refresh_reveal_control();
    }

    fn refresh_multiline_origin(&mut self) {
        if self.multiline && self.multiline_shaped {
            self.single_origin = Point::new(
                self.rect.x0 + self.ml_left(),
                self.multiline_top() - self.scroll_y,
            );
        }
    }

    /// Adopt the paragraph just shaped by [`Self::measure_wrapped_content`]
    /// for hit-testing and carets, as painting would. A host that skips
    /// painting an off-screen field keeps its geometry current this way.
    pub fn adopt_measured_layout(&mut self) {
        if self.multiline && !self.masked() && self.single_layout.is_some() {
            self.multiline_shaped = true;
            self.lines.clear();
            self.refresh_multiline_origin();
        }
    }

    /// Embedded hosts that route movement only to their focused child must
    /// transfer the current pointer before forwarding a press to a new child.
    /// This updates hover/hit-test input without changing caret or selection.
    pub fn update_pointer_position(&mut self, point: Point) -> bool {
        let hover = self.rect.contains(point);
        let changed = hover != self.is_hovered;
        self.is_hovered = hover;
        self.last_mouse_pos = point;
        changed
    }

    #[must_use]
    pub fn with_id(mut self, id: &str) -> Self {
        self.set_id(id);
        self
    }

    pub fn set_id(&mut self, id: &str) {
        self.id = id.to_string();
        self.reveal.set_field_id(id);
    }

    /// Mirror edits into caller-owned process-local memory without creating a
    /// CRDT object. Intended for passwords/PINs; use with [`Self::local`].
    /// Publishing consumes the edit notification (`take_dirty`), just as a
    /// document binding does; an idle sync never republishes a consumed edit.
    #[must_use]
    pub fn with_external_buffer(mut self, buffer: Arc<Mutex<String>>) -> Self {
        self.local_state = None;
        self.external_buffer = Some(buffer);
        self
    }

    #[must_use]
    pub fn with_secret(mut self, on: bool) -> Self {
        self.set_secret(on);
        self
    }

    pub fn set_secret(&mut self, on: bool) {
        self.repaint = true;
        self.secret = on;
        if on {
            self.shaped_preparation = None;
            self.hl_text = None;
            self.drop_shaped_layouts();
            self.set_kind(TextInputKind::Password);
        }
    }

    pub fn is_secret(&self) -> bool {
        self.secret
    }

    /// Whether the field holds a secret: a masked field, or one whose kind is
    /// a password or key even while it shows its text in the clear. Such a
    /// value never reaches the accessibility tree, a review, presence, the
    /// primary selection or an input method's suggestions.
    fn holds_secret(&self) -> bool {
        self.secret || matches!(self.kind.text_kind(), TextKind::Secret)
    }

    pub fn accessibility_state(&self) -> TextAccessibilityState {
        TextAccessibilityState {
            secret: self.holds_secret(),
            multiline: self.multiline && !self.title,
            disabled: self.effectively_disabled(),
            focused: self.is_focused,
            invalid: self.invalid,
            selection: (self.core.anchor(), self.core.caret()),
            accessory: self.accessory_rect().zip(self.accessory.as_ref()).map(
                |(rect, accessory)| {
                    (
                        rect,
                        match accessory.action {
                            AccessoryAction::Toggle { pressed, .. } => Some(pressed),
                            _ => None,
                        },
                    )
                },
            ),
            // As the node is built: a found name is its own, else the placeholder it shows,
            // else none.
            name_found: if self.accessible_name.is_empty() {
                !self.placeholder.is_empty()
            } else {
                self.accessible_name_found
            },
        }
    }

    #[must_use]
    pub fn with_reveal(mut self, on: bool) -> Self {
        self.reveal.set_revealed(on);
        self
    }

    pub fn set_reveal(&mut self, on: bool) {
        self.repaint = true;
        self.reveal.set_revealed(on);
    }

    pub fn toggle_reveal(&mut self) {
        self.repaint = true;
        if self.secret {
            self.reveal.set_revealed(!self.reveal.revealed());
        }
    }

    pub fn is_revealed(&self) -> bool {
        self.reveal.revealed()
    }

    pub fn has_reveal_control(&self) -> bool {
        self.secret && !self.multiline
    }

    pub fn reveal_control_rect(&self) -> Option<Rect> {
        self.has_reveal_control().then(|| self.reveal.get_rect())
    }

    /// Area the trailing edge keeps free of text: the show/hide control when
    /// present, otherwise the same padding as the leading edge.
    fn trailing_text_inset(&self, padding_x: f64) -> f64 {
        if self.has_reveal_control() {
            RevealToggle::width_for(self.rect.height())
        } else if self.inset_buttons && self.accessory_rect().is_some() {
            0.0
        } else {
            padding_x
        }
    }

    fn refresh_reveal_control(&mut self) {
        self.reveal.set_enabled(!self.effectively_disabled());
        if self.has_reveal_control() {
            self.reveal.place(self.rect, self.accessory_width());
        } else {
            self.reveal.set_focus(false);
        }
    }

    #[must_use]
    pub fn multiline(mut self, on: bool) -> Self {
        self.multiline = on;
        self
    }

    pub fn set_multiline(&mut self, on: bool) {
        if self.multiline != on {
            self.repaint = true;
            self.multiline = on;
        }
    }

    pub fn set_compact_multiline(&mut self, compact: bool) {
        if self.compact_multiline != compact {
            self.compact_multiline = compact;
            self.layout_dirty = true;
        }
    }

    /// The bands a floating picture leaves beside the field's rows. A band narrows the rows whose
    /// top stands in it and starts them past the picture, so the words flow beside the picture and
    /// take the whole width again once they pass its bottom.
    pub fn set_row_bands(&mut self, bands: tilo_ui_base::text_render::RowBands) {
        if self.row_bands == bands {
            return;
        }
        self.row_bands = bands;
        self.drop_shaped_layouts();
        self.shaped_preparation = None;
        self.layout_dirty = true;
        self.repaint = true;
    }

    fn multiline_padding_y(&self) -> f64 {
        if self.compact_multiline {
            0.0
        } else {
            ML_PAD_Y
        }
    }

    /// The inset above a wrapping field's first row, inside its rect: what a host placing other
    /// things against those rows counts from.
    pub fn text_top_inset(&self) -> f64 {
        self.multiline_padding_y()
    }

    /// The top of a wrapping field's content, in window coordinates and before its scroll: the
    /// inset its chrome keeps — or, where the field stands one band tall and holds one line,
    /// that line centred in it.
    ///
    /// A field grows to its text, but a band can be taller than one line: a composer on a phone
    /// stands at the target a finger reaches, and a row may stretch the field to the face of the
    /// button beside it. A single-line field centres its text in that band ([`Self::text_band`]);
    /// a wrapping field that holds one line centres it the same way, so the words and the caret
    /// stand in the middle of the control a person touches rather than at its top edge. Anything
    /// more is not a band's height: text that wraps, a field given lines of its own (`min_lines`, a
    /// note's box), a document's page and a field stretched to fill a pane all start at the inset
    /// and grow down.
    fn multiline_top(&self) -> f64 {
        let inset = self.rect.y0 + self.multiline_padding_y();
        let line = self.line_height();
        let limit = self.rect.height() - line;
        if self.plain
            || self.min_lines > 0
            || !self.fits_one_line()
            || limit <= 2.0 * self.multiline_padding_y() + 0.5
            || self.rect.height() > self.band() + 0.5
        {
            return inset;
        }
        self.rect.y0 + limit / 2.0
    }

    fn fits_one_line(&self) -> bool {
        if self.multiline_shaped
            && let Some(layout) = &self.single_layout
        {
            return f64::from(layout.height()) <= self.line_height() * 1.5;
        }
        self.lines.len() <= 1
    }

    /// The rows the field's text takes as it is laid out, never less than one: an empty field
    /// holds the line its placeholder stands on.
    fn content_rows(&self) -> u32 {
        if self.multiline_shaped
            && let Some(layout) = &self.single_layout
        {
            let line = self.line_height().max(1.0);
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a window holds far fewer rows of text than u32's range, and a short field's height is positive"
            )]
            let rows = (f64::from(layout.height()) / line).round() as u32;
            return rows.max(1);
        }
        u32::try_from(self.lines.len()).unwrap_or(u32::MAX).max(1)
    }

    pub fn is_multiline(&self) -> bool {
        self.multiline
    }

    #[must_use]
    pub fn with_gutter(mut self, on: bool) -> Self {
        self.gutter = on;
        self
    }

    pub fn set_gutter(&mut self, on: bool) {
        self.repaint = true;
        self.gutter = on;
    }

    #[must_use]
    pub fn with_current_line_highlight(mut self, on: bool) -> Self {
        self.highlight_current_line = on;
        self
    }

    pub fn set_current_line_highlight(&mut self, on: bool) {
        self.repaint = true;
        self.highlight_current_line = on;
    }

    #[must_use]
    pub fn with_highlighter(mut self, h: Box<dyn Highlighter>) -> Self {
        self.highlighter = Some(h);
        self.hl_text = None;
        self.shaped_preparation = None;
        self
    }

    pub fn set_highlighter(&mut self, h: Option<Box<dyn Highlighter>>) {
        self.repaint = true;
        self.highlighter = h;
        self.hl_text = None;
        self.shaped_preparation = None;
    }

    #[must_use]
    pub fn with_tab_width(mut self, n: usize) -> Self {
        self.tab_spaces = Some(n);
        self
    }

    pub fn set_tab_width(&mut self, n: usize) {
        self.repaint = true;
        self.tab_spaces = Some(n);
    }

    fn code_gutter_w(&self) -> f64 {
        if !self.gutter || !self.multiline {
            return 0.0;
        }
        if self.measured_gutter_width > 0.0 {
            return self.measured_gutter_width;
        }
        let lines = self
            .text
            .bytes()
            .filter(|&b| b == b'\n')
            .count()
            .saturating_add(1);
        // Counted with integer division rather than `log10().floor()` so a
        // float-precision wobble near a power of ten can't under-count a digit.
        let mut digits = 0u32;
        let mut n = lines;
        while n > 0 {
            digits = digits.saturating_add(1);
            n /= 10;
        }
        let digits = digits.max(2);
        let scale = self.gutter_text_scale;
        let adv = f64::from(self.effective_font_size()) * scale * GUTTER_DIGIT_RATIO;
        GUTTER_PAD_L * scale + f64::from(digits) * adv + GUTTER_PAD_R * scale
    }

    fn ml_left(&self) -> f64 {
        self.ml_pad_x() + self.code_gutter_w()
    }

    /// Whether the highlighter's colours paint over plainly shaped text:
    /// always, unless authored runs style the text instead.
    fn paints_highlight(&self) -> bool {
        self.highlighter.is_some() && self.rich_spans.is_none()
    }

    /// The highlighter's colour at `byte` of the laid-out text (the source
    /// with any composition shown at the caret), in `syntax`'s colours.
    /// `None` between tokens and within the composition.
    fn highlight_color_at(
        &self,
        byte: usize,
        syntax: &SyntaxPalette,
    ) -> Option<vello::peniko::Color> {
        let byte = if self.core.has_preedit() {
            let caret = self.core.caret().min(self.text.len());
            let composed = self.core.preedit().len();
            if byte >= caret.saturating_add(composed) {
                byte.saturating_sub(composed)
            } else if byte >= caret {
                return None;
            } else {
                byte
            }
        } else {
            byte
        };
        let line = self
            .hl_line_starts
            .partition_point(|start| *start <= byte)
            .checked_sub(1)?;
        let local = byte.saturating_sub(*self.hl_line_starts.get(line)?);
        let spans = self.hl_spans.get(line)?;
        let span = spans.get(spans.partition_point(|span| span.range.end <= local))?;
        span.range.contains(&local).then(|| syntax.color(span.kind))
    }

    fn refresh_highlight(&mut self) {
        let Some(hl) = &self.highlighter else {
            self.hl_text = None;
            self.hl_spans.clear();
            self.hl_line_starts.clear();
            return;
        };
        if !self.holds_secret() && self.hl_text.as_deref() == Some(self.text.as_str()) {
            return;
        }
        self.hl_text = (!self.holds_secret()).then(|| Arc::from(self.text.as_str()));
        self.hl_spans.clear();
        self.hl_line_starts.clear();
        let mut carry = 0u64;
        let mut start = 0usize;
        for line in self.text.split('\n') {
            self.hl_line_starts.push(start);
            let ls = hl.spans(line, carry);
            carry = ls.carry;
            self.hl_spans.push(ls.spans);
            start = start.saturating_add(line.len()).saturating_add(1);
        }
    }

    #[must_use]
    pub fn with_enter_submits(mut self, on: bool) -> Self {
        self.enter_submits = on;
        self
    }

    #[must_use]
    pub fn with_entry(mut self, on: bool) -> Self {
        self.entry = on;
        self.enter_submits = self.enter_submits || on;
        self
    }

    /// The field holds a value, not a draft: leaving it commits what it holds, exactly as Enter
    /// does, and it goes on showing it. A settings field saves with no Save button, so typing a
    /// name and going on to something else keeps the name.
    #[must_use]
    pub fn with_leaving_commits(mut self, on: bool) -> Self {
        self.leaving_commits = on;
        self.enter_submits = self.enter_submits || on;
        self
    }

    pub fn take_submit(&mut self) -> bool {
        std::mem::take(&mut self.submit_requested)
    }

    /// Whether Enter runs an action: the field's submit.
    fn can_submit(&self) -> bool {
        self.on_submit.is_some() || self.submit_action.is_some()
    }

    #[must_use]
    pub fn disabled(mut self, on: bool) -> Self {
        self.set_disabled(on);
        self
    }

    pub fn set_disabled(&mut self, on: bool) {
        self.repaint = true;
        self.disabled = on;
        if on {
            self.pending_paste = None;
            self.is_dragging = false;
            self.is_hovered = false;
        }
        self.reveal.set_enabled(!self.effectively_disabled());
    }

    pub fn is_disabled(&self) -> bool {
        self.effectively_disabled()
    }

    #[must_use]
    pub fn with_placeholder(mut self, hint: impl Into<tilo_ui_base::i18n::LabelKey>) -> Self {
        self.placeholder = hint.into().into();
        self
    }

    /// A sentence under the field: what is wrong with what it holds, or a hint. The line is
    /// reserved, so showing or hiding it moves nothing.
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Show `message` under the field from now on, in `tone`, after `icon`; whether it changed
    /// what the field shows.
    pub fn set_message(
        &mut self,
        message: Option<String>,
        tone: MessageTone,
        icon: Option<Icon>,
    ) -> bool {
        if self.message == message && self.message_tone == tone && self.message_icon == icon {
            return false;
        }
        self.message = message;
        self.message_tone = tone;
        self.message_icon = icon;
        self.layout_dirty = true;
        self.repaint = true;
        true
    }

    /// The room a message line takes under a field: one caption line and the rhythm's tight
    /// gap between it and the field.
    #[must_use]
    pub fn message_room(theme: &Theme) -> f64 {
        let line = f64::from(theme.text(TextRole::Caption).line_height_px());
        Self::on_device_grid(line + f64::from(theme.tokens.spacing.rhythm.tight))
    }

    /// `height` rounded up to an even whole pixel: an even offset lands on a device pixel at 1×,
    /// 1.5× and 2× alike, so a field's own edges stay on the grid the box it stands in is on.
    fn on_device_grid(height: f64) -> f64 {
        (height / 2.0).ceil() * 2.0
    }

    /// Where the message's words begin: the field's own text inset, past the glyph when it has
    /// one.
    fn message_text_x(&self, theme: &Theme) -> f64 {
        let x = self.rect.x0 + self.field_pad_x;
        match self.message_icon {
            Some(_) => {
                x + f64::from(theme.tokens.metrics.icon_sm)
                    + f64::from(theme.tokens.spacing.rhythm.related)
            }
            None => x,
        }
    }

    /// Paint the field's message in the line reserved under it: the glyph, then the sentence, on
    /// the field's own text inset, elided at the band's end.
    fn paint_message(
        &self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
    ) {
        let Some(line) = self.message_line else {
            return;
        };
        let Some(message) = self.message.as_deref().filter(|it| !it.trim().is_empty()) else {
            return;
        };
        let colors = &theme.tokens.colors;
        let style = theme.text(TextRole::Caption);
        let (glyph_ink, ink) = if self.message_tone == MessageTone::Error {
            (colors.semantic.danger, theme.text_primary)
        } else {
            let quiet = colors.secondary_ink();
            (quiet, quiet)
        };
        let mut x = self.message_text_x(theme);
        if let Some(icon) = self.message_icon {
            let side = f64::from(theme.tokens.metrics.icon_sm);
            let y = line.center().y - side / 2.0;
            icon.draw(
                scene,
                transform,
                Rect::new(x, y, x + side, y + side),
                glyph_ink,
            );
            x += side + f64::from(theme.tokens.spacing.rhythm.related);
        }
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a field's width is a bounded on-screen size, far inside f32"
        )]
        let width = (line.x1 - x).max(1.0) as f32;
        let shown = text.elide_to_width_style(message, width, &style);
        let (_, height) = text.measure_style(&shown, None, &style);
        let y = line.y0 + (line.height() - f64::from(height)) / 2.0;
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "Affine transform composition over f64 screen coordinates"
        )]
        let origin = transform * Affine::translate((x, y));
        text.draw_style(scene, &shown, ink, origin, None, &style);
    }

    #[must_use]
    pub fn wants_focus(mut self) -> Self {
        self.focus_wanted = true;
        self
    }

    /// Ask the window to give the field the keyboard.
    pub fn request_focus(&mut self) {
        self.focus_wanted = true;
    }

    /// The title of the document the window is for: set large and wrapping as a heading does,
    /// with Enter leaving it and no line breaks in it, so it is announced as a one-line field.
    #[must_use]
    pub fn as_title(mut self) -> Self {
        self.title = true;
        self.core.set_filter(Some(|ch| ch != '\n' && ch != '\r'));
        self.with_text_role(TextRole::LargeTitle)
            .with_plain_chrome()
            .multiline(true)
            .with_enter_submits(true)
    }

    /// Name what the field edits: the field `field` of the item `item` (empty for the record's
    /// own). An action that writes there is drawn where it lands, as the writer's caret and the
    /// characters it wrote; and assistive technology addresses an item's field by both, so an
    /// action sent for an item the field no longer shows is refused.
    pub fn set_edits(&mut self, edits: Option<(String, String)>) {
        self.repaint |= self.edits != edits;
        self.edits = edits;
    }

    #[must_use]
    pub fn with_edits(mut self, field: impl Into<String>, item: impl Into<String>) -> Self {
        self.set_edits(Some((field.into(), item.into())));
        self
    }

    /// What assistive technology addresses the field by: the item's field it edits.
    fn semantic_target(&self) -> Option<String> {
        let (field, item) = self.edits.as_ref()?;
        (!item.is_empty()).then(|| format!("{field}:{item}"))
    }

    /// The id the field's accessibility node and its control bindings share: what it edits
    /// when it edits an item, else its own id.
    fn control_identity(&self) -> String {
        self.semantic_target()
            .or_else(|| self.test_id().map(str::to_owned))
            .unwrap_or_else(|| "text_input".to_string())
    }

    /// Set the stable label announced for this field by assistive technology.
    /// Placeholder text is intentionally not used as the label because it
    /// disappears after entry and often describes format rather than purpose.
    #[must_use]
    pub fn with_accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible_name = name.into();
        self.accessible_name_found = false;
        self
    }

    /// [`Self::with_accessible_name`] for a name the field found for itself rather than words a
    /// view gave it: a caption the view places beside it names it over this one.
    #[must_use]
    pub fn with_found_accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible_name = name.into();
        self.accessible_name_found = true;
        self
    }

    pub fn set_accessible_name(&mut self, name: impl Into<String>) {
        self.repaint = true;
        self.accessible_name = name.into();
        self.accessible_name_found = false;
    }

    /// [`Self::set_accessible_name`] for a name the field found for itself.
    pub fn set_found_accessible_name(&mut self, name: impl Into<String>) {
        self.repaint = true;
        self.accessible_name = name.into();
        self.accessible_name_found = true;
    }

    pub fn set_placeholder(&mut self, hint: &str) {
        self.repaint = true;
        self.placeholder = hint.to_string();
    }

    pub fn placeholder(&self) -> &str {
        &self.placeholder
    }

    pub fn shows_placeholder(&self) -> bool {
        !self.placeholder.is_empty() && self.text.is_empty() && !self.is_composing()
    }

    #[must_use]
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.set_control_size(size);
        self
    }

    pub fn set_control_size(&mut self, size: ControlSize) {
        self.repaint = true;
        if self.control_size != size {
            self.control_size = size;
            self.layout_dirty = true;
        }
    }

    /// A wrapping field at least `lines` lines tall, with the same text
    /// inset as a single-line field and never shorter than one.
    #[must_use]
    pub fn with_min_lines(mut self, lines: usize) -> Self {
        self.multiline = true;
        self.min_lines = lines;
        self.layout_dirty = true;
        self
    }

    #[must_use]
    pub fn with_clear_button(self) -> Self {
        self.with_trailing_accessory(
            tilo_ui_base::icons::Icon::X,
            "Clear",
            AccessoryAction::Clear,
        )
    }

    #[must_use]
    pub fn with_trailing_accessory(
        mut self,
        icon: tilo_ui_base::icons::Icon,
        name: &str,
        action: AccessoryAction,
    ) -> Self {
        self.accessory = Some(Accessory {
            icon,
            name: name.to_string(),
            action,
            hovered: false,
        });
        self
    }

    #[must_use]
    pub fn accessory_pressed(&self) -> Option<bool> {
        match self.accessory.as_ref().map(|accessory| &accessory.action) {
            Some(AccessoryAction::Toggle { pressed, .. }) => Some(*pressed),
            _ => None,
        }
    }

    pub fn set_accessory_pressed(&mut self, on: bool) {
        self.repaint = true;
        if let Some(Accessory {
            action: AccessoryAction::Toggle { pressed, .. },
            ..
        }) = self.accessory.as_mut()
            && *pressed != on
        {
            *pressed = on;
        }
    }

    /// Edit text that belongs to a document in place, at the document's own
    /// `px` size (a note on a zoomed page): the text scale does not grow it,
    /// the document's zoom does.
    #[must_use]
    pub fn with_content_size(mut self, px: f32) -> Self {
        self.set_content_size(Some(px));
        self
    }

    pub fn set_content_size(&mut self, px: Option<f32>) {
        self.repaint = true;
        let sized = px.is_some();
        if self.font_size_override != px || self.content_sized != sized {
            self.font_size_override = px;
            self.content_sized = sized;
            self.layout_dirty = true;
        }
    }

    #[must_use]
    pub fn with_span_highlighter(
        mut self,
        highlighter: impl Fn(&str, &Theme) -> Vec<(std::ops::Range<usize>, vello::peniko::Color)>
        + 'static,
    ) -> Self {
        self.span_highlighter = Some(Box::new(highlighter));
        self
    }

    /// Underline what `marker` finds wrong in the text, as a misspelling is, for entries checked
    /// against something other than a dictionary (the words of a recovery key). The marker sees the
    /// text as drawn, so marks never lag an edit; it should leave the word still being typed alone.
    #[must_use]
    pub fn with_mistakes(
        mut self,
        marker: impl Fn(&str) -> Vec<std::ops::Range<usize>> + 'static,
    ) -> Self {
        self.mistakes = Some(Box::new(marker));
        self
    }

    /// Show text the person can select and copy but not change: a message
    /// body, a log. The field keeps the keyboard (arrows, Home, End, select
    /// all, copy) and the pointer (drag, double click), but typing, pasting
    /// and cutting do nothing, and keys it does not use reach the app.
    /// Addresses in the text are links, underlined, that open on a click.
    #[must_use]
    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.set_read_only(read_only);
        self
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.repaint = true;
        if self.read_only != read_only {
            self.read_only = read_only;
            self.pending_paste = None;
            self.drop_shaped_layouts();
            self.layout_dirty = true;
            if read_only && !self.is_focused {
                // A value set while the field was still editable sat its caret at the end: shown
                // for reading it starts at the beginning, where the person reads it. A field the
                // person is in keeps its caret, so a lock that lifts puts them back where they
                // were typing.
                self.core.set_caret(0);
                self.scroll_x = 0.0;
            }
        }
    }

    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn set_runs(&mut self, runs: Vec<RichSpan>) {
        self.repaint = true;
        let text: String = runs.iter().map(|run| run.text.as_str()).collect();
        let changed = self.text != text;
        self.set_text(&text);
        if changed {
            self.core.collapse();
            self.core.set_caret(0);
        }
        self.set_rich_spans(Some(runs));
    }

    /// Targets for byte ranges of a read-only text whose words are not their
    /// own address (an HTML mail's "click here"). These win over the
    /// addresses found in the prose.
    #[must_use]
    pub fn with_links(mut self, links: Vec<(std::ops::Range<usize>, String)>) -> Self {
        self.set_links(links);
        self
    }

    pub fn set_links(&mut self, links: Vec<(std::ops::Range<usize>, String)>) {
        self.repaint = true;
        if self.links != links {
            self.links = links;
            self.drop_shaped_layouts();
            self.layout_dirty = true;
        }
    }

    /// Every link of a read-only text: the given ones, then the addresses in
    /// the prose they do not cover, each with where it opens.
    fn link_targets(&self) -> Vec<(std::ops::Range<usize>, String)> {
        if !self.read_only {
            return Vec::new();
        }
        let mut found: Vec<(std::ops::Range<usize>, String)> = self
            .links
            .iter()
            .filter(|(range, _)| {
                range.start < range.end
                    && self.text.is_char_boundary(range.start)
                    && self.text.is_char_boundary(range.end)
                    && range.end <= self.text.len()
            })
            .cloned()
            .collect();
        for span in tilo_ui_base::text_detect::identifier_spans(&self.text) {
            let covered = found
                .iter()
                .any(|(range, _)| range.start < span.range.end && span.range.start < range.end);
            if covered {
                continue;
            }
            let Some(text) = self.text.get(span.range.clone()) else {
                continue;
            };
            if let Some(target) = link_target(span.what, text) {
                found.push((span.range, target));
            }
        }
        found.compact_sort_by_key(|(range, _)| range.start);
        found
    }

    /// Where the link under byte `byte` opens, if there is one.
    fn link_at(&self, byte: usize) -> Option<String> {
        self.link_targets()
            .into_iter()
            .find(|(range, _)| range.contains(&byte))
            .map(|(_, target)| target)
    }

    fn underline_links(&self, layout: &mut RichTextLayout) {
        for (range, _) in self.link_targets() {
            layout.add_underline(range);
        }
    }

    /// Keep the document's text inset on a plain field inside a toolkit
    /// document view (a block, a table cell, a code view).
    pub fn keep_document_inset(&mut self) {
        self.document_inset = true;
    }

    pub fn drop_document_inset(&mut self) {
        self.document_inset = false;
    }

    /// Where the trailing accessory sits: a square at the field's trailing
    /// edge, one band tall, while it is shown. The show/hide control of a
    /// secret field steps one square inboard of it, so the two never share
    /// pixels.
    fn accessory_rect(&self) -> Option<Rect> {
        let accessory = self.accessory.as_ref()?;
        if self.multiline
            || (matches!(accessory.action, AccessoryAction::Clear) && self.text.is_empty())
            || (matches!(
                accessory.action,
                AccessoryAction::Submit | AccessoryAction::Cancel
            ) && !self.is_focused)
            || (matches!(accessory.action, AccessoryAction::Cancel) && self.cancel_event.is_none())
        {
            return None;
        }
        let edge = self.rect.height();
        let outboard = if self.has_reveal_control() {
            RevealToggle::width_for(edge)
        } else {
            0.0
        };
        (self.rect.width() > edge * 2.0 + outboard).then(|| {
            Rect::new(
                self.rect.x1 - edge,
                self.rect.y0,
                self.rect.x1,
                self.rect.y0 + edge,
            )
        })
    }

    fn accessory_width(&self) -> f64 {
        self.accessory_rect().map_or(0.0, |rect| rect.width())
    }

    fn draw_accessory(&self, scene: &mut Scene, transform: Affine, theme: &Theme) {
        let (Some(rect), Some(accessory)) = (self.accessory_rect(), self.accessory.as_ref()) else {
            return;
        };
        let inset = f64::from(theme.tokens.spacing.s1);
        let face = rect.inset(-inset);
        let enabled = self.accessory_ready();
        let on = enabled
            && matches!(
                accessory.action,
                AccessoryAction::Toggle { pressed: true, .. }
            );
        let lift = if on {
            Some(theme.tokens.colors.intent.selection)
        } else {
            (accessory.hovered && enabled).then_some(theme.tokens.colors.intent.selection_hover)
        };
        if let Some(lift) = lift {
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                lift,
                None,
                &RoundedRect::from_rect(face, f64::from(theme.tokens.radii.item)),
            );
        }
        if !enabled {
            let bounds = RoundedRect::from_rect(face, f64::from(theme.tokens.radii.item));
            crate::widget::paint_disabled(scene, transform, &bounds);
        }
        let ink = if on {
            theme.tokens.colors.text_primary
        } else {
            theme.text_dim
        };
        let edge = f64::from(theme.tokens.metrics.icon_sm);
        tilo_ui_base::icons::draw_icon(
            scene,
            transform,
            Rect::from_center_size(rect.center(), (edge, edge)),
            accessory.icon,
            ink,
            tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
        );
        if !enabled {
            scene.pop_layer();
        }
    }

    fn press_accessory(&mut self) -> bool {
        let Some(rect) = self.accessory_rect() else {
            return false;
        };
        if !rect.contains(self.last_mouse_pos) || !self.accessory_ready() {
            return false;
        }
        self.run_accessory()
    }

    fn run_accessory(&mut self) -> bool {
        let Some(accessory) = self.accessory.as_mut() else {
            return false;
        };
        match &mut accessory.action {
            AccessoryAction::Run(callback) => callback(),
            AccessoryAction::Toggle { pressed, on_toggle } => {
                *pressed = !*pressed;
                on_toggle(*pressed);
            }
            AccessoryAction::Clear => {
                self.core.set_selection(0, self.text.len());
                self.delete_selection();
            }
            AccessoryAction::Submit => self.fire_submit(),
            AccessoryAction::Cancel => return self.cancel(),
        }
        true
    }

    fn apply_span_highlighter(&mut self, theme: &Theme) {
        let Some(highlight) = &self.span_highlighter else {
            return;
        };
        if self.masked() {
            return;
        }
        let mut ranges = highlight(&self.text, theme);
        ranges.compact_sort_by_key(|(range, _)| (range.start, range.end));
        let mut spans = Vec::new();
        let mut cursor = 0usize;
        for (range, color) in ranges {
            let start = range.start.max(cursor).min(self.text.len());
            let end = range.end.min(self.text.len());
            if start >= end
                || !self.text.is_char_boundary(start)
                || !self.text.is_char_boundary(end)
            {
                continue;
            }
            if cursor < start
                && let Some(before) = self.text.get(cursor..start)
            {
                spans.push(RichSpan::new(before));
            }
            if let Some(mid) = self.text.get(start..end) {
                spans.push(RichSpan::new(mid).color(Some([color.r(), color.g(), color.b()])));
            }
            cursor = end;
        }
        if (cursor < self.text.len() || spans.is_empty())
            && let Some(tail) = self.text.get(cursor..)
        {
            spans.push(RichSpan::new(tail));
        }
        self.replace_single_line_attributes(SingleLineAttributes {
            spans,
            ..SingleLineAttributes::default()
        });
    }

    fn fire_submit(&mut self) {
        self.submit_requested = true;
        let text = if self.entry {
            self.text.trim().to_owned()
        } else {
            self.text.clone()
        };
        if let Some(action) = &mut self.submit_action {
            let _ = action.emit(text.clone());
        }
        if let Some(callback) = self.on_submit.as_mut() {
            callback(&text);
        }
        if self.entry {
            let sent = std::mem::take(&mut self.text);
            self.set_text("");
            self.report_cleared(!sent.trim().is_empty());
        }
    }

    fn report_cleared(&mut self, cleared: bool) {
        if cleared {
            self.report_change(false);
        }
    }

    fn scale_for(&self, scale: f32) -> f32 {
        if self.content_sized {
            1.0
        } else {
            scale * self.own_text_scale
        }
    }

    /// How large this widget's text reads, as a factor of the size the theme gives it, beside the
    /// window's own scale (`1.0` for neither).
    pub fn set_own_text_scale(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 && (self.own_text_scale - factor).abs() > f32::EPSILON
        {
            self.own_text_scale = factor;
            self.layout_dirty |= self.multiline || self.single_attributes.is_some();
            self.repaint = true;
        }
    }

    fn role_family(&self) -> FontChoice {
        if self.mono {
            return FontChoice::Monospace;
        }
        match self.text_role {
            TextRole::Reading => FontChoice::Serif,
            TextRole::Code => FontChoice::Monospace,
            _ => FontChoice::SansSerif,
        }
    }

    /// Placeholder text cannot grow a wrapping editor. A field still one
    /// control tall needs the same elision as a single-line field, or its
    /// second line ends up painted through the lower border. Keep the
    /// complete hint in accessibility and leave typed text free to wrap.
    fn draw_placeholder(
        &mut self,
        scene: &mut Scene,
        tr: &mut TextRenderer,
        theme: &Theme,
        origin: Affine,
        limit: f32,
        size: f32,
    ) {
        let placeholder = widget_text(&self.placeholder);
        let style = self.placeholder_style(size);
        let ink = theme.tokens.colors.secondary_ink();
        if self.multiline && (self.plain || self.rect.height() > self.band() + 0.5) {
            tr.draw_style(scene, &placeholder, ink, origin, Some(limit), &style);
            return;
        }
        // Never trade a word for a decorative glyph. Keep the editing origin
        // unchanged so the caret and the first keystroke always line up.
        let mut origin = origin;
        let mut limit = limit;
        if let Some(icon) = self.placeholder_icon
            && !self.multiline
            && !self.is_focused
            && !placeholder.is_empty()
        {
            let edge = theme.tokens.metrics.icon_sm;
            let inset = edge + theme.tokens.spacing.rhythm.related;
            let (width, height) = tr.measure_style(&placeholder, None, &style);
            if width + inset <= limit {
                let side = f64::from(edge);
                let center = Point::new(side / 2.0, f64::from(height) / 2.0);
                tilo_ui_base::icons::draw_icon(
                    scene,
                    origin,
                    Rect::from_center_size(center, (side, side)),
                    icon,
                    ink,
                    tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
                );
                origin = origin.pre_translate((f64::from(inset), 0.0).into());
                limit -= inset;
            }
        }
        let shown = tr.elide_to_width_style(&placeholder, limit, &style);
        let (width, _) = tr.measure_style(&shown, None, &style);
        tr.draw_style(scene, &shown, ink, origin, None, &style);
        self.prompt_fit = Some(PromptFit {
            shown,
            width,
            limit,
        });
    }

    fn placeholder_style(&self, size: f32) -> TextStyle {
        let mut style = TextStyle::new(size)
            .with_weight(self.text_role.weight())
            .with_family(self.family.clone().unwrap_or_else(|| self.role_family()));
        if self.content_sized {
            style.scaling = TextScaling::Content;
        }
        style
    }

    fn ml_pad_x(&self) -> f64 {
        if !self.plain {
            self.field_pad_x
        } else if self.document_inset {
            ML_PAD_X
        } else {
            0.0
        }
    }

    fn font_size_in(&self, theme: &Theme) -> f32 {
        self.font_size_override
            .unwrap_or_else(|| theme.tokens.typography.size(self.text_role) / theme.text_scale)
    }

    pub fn prepare_theme(&mut self, theme: &Theme) {
        self.capture_layout_text_scale(self.scale_for(theme.text_scale));
        self.adopt_field_theme(theme);
    }

    #[must_use]
    pub fn interaction(&self) -> tilo_ui_base::interaction::InteractionEnvironment {
        self.interaction
    }

    pub fn band_in(&self, theme: &Theme) -> f64 {
        let line_px = f64::from(
            self.font_size_in(theme) * self.scale_for(theme.text_scale) * LINE_HEIGHT_RATIO,
        );
        let grown = (line_px + 2.0 * f64::from(theme.tokens.spacing.s1)).ceil();
        self.control_size.height(theme).max(grown)
    }

    fn adopt_field_theme(&mut self, theme: &Theme) {
        let role_size = (
            self.text_role,
            theme.tokens.typography.size(self.text_role) / theme.text_scale,
        );
        if self.themed_role_size != Some(role_size) {
            self.themed_role_size = Some(role_size);
            self.layout_dirty |= self.multiline || self.single_attributes.is_some();
        }
        self.own_width = Self::own_width_in(theme);
        let pad = f64::from(theme.padding_standard);
        let band = self.band_in(theme);
        if (pad - self.field_pad_x).abs() > f64::EPSILON || (band - self.band_height).abs() > 0.01 {
            self.field_pad_x = pad;
            self.band_height = band;
            self.layout_dirty |= self.multiline;
        }
        let reserve = if self.message.is_some() {
            Self::message_room(theme)
        } else {
            0.0
        };
        if (reserve - self.message_reserve).abs() > f64::EPSILON {
            self.message_reserve = reserve;
            self.layout_dirty |= self.multiline;
        }
    }

    #[must_use]
    pub fn own_width_in(theme: &Theme) -> f32 {
        theme.tokens.metrics.field_min_width
            * tilo_ui_base::tokens::Metrics::text_growth(theme.text_scale)
    }

    fn band(&self) -> f64 {
        if self.interaction.supports_hover() {
            self.band_height
        } else {
            self.band_height
                .max(f64::from(self.interaction.minimum_target()))
        }
    }

    /// The least height of a wrapping chrome'd field: one band, or
    /// `min_lines` lines and the vertical inset; a coarse pointer makes it at
    /// least the touch target, as a single-line field's band is.
    fn multiline_floor(&self, scale: f32) -> f64 {
        if self.plain {
            return 0.0;
        }
        let line =
            f64::from(self.effective_font_size() * self.scale_for(scale) * self.line_height_ratio);
        let lines = f64::from(u32::try_from(self.min_lines).unwrap_or(u32::MAX));
        (lines * line + 2.0 * self.multiline_padding_y()).max(self.band())
    }

    fn masked(&self) -> bool {
        self.secret && !self.reveal.revealed()
    }

    pub fn display_text(&self) -> String {
        if self.masked() {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        }
    }

    /// Text passed to the shaped single-line layout. IME preedit occupies a
    /// temporary display-only byte range at the committed caret.
    fn layout_display_text(&self) -> String {
        if self.masked() {
            return self.display_text();
        }
        self.core.display_text(&self.text).into_owned()
    }

    fn text_to_layout_byte(&self, byte: usize) -> usize {
        let byte = grapheme_boundary_at_or_before(&self.text, byte);
        if self.masked() {
            byte
        } else {
            self.core.to_display(&self.text, byte)
        }
    }

    fn text_to_layout_position(&self, position: TextPosition) -> TextPosition {
        TextPosition::with_affinity(self.text_to_layout_byte(position.byte), position.affinity)
    }

    fn layout_to_text_byte(&self, byte: usize) -> usize {
        if !self.core.has_preedit() || self.masked() {
            return grapheme_boundary_at_or_before(&self.text, byte);
        }
        self.core.from_display(&self.text, byte)
    }

    fn layout_to_text_position(&self, position: TextPosition) -> TextPosition {
        TextPosition::with_affinity(self.layout_to_text_byte(position.byte), position.affinity)
    }

    fn preedit_layout_caret(&self) -> usize {
        if !self.core.has_preedit() || self.masked() {
            return self.text_to_layout_byte(self.core.caret());
        }
        self.core.display_caret(&self.text)
    }

    /// Keyed by real-text byte offsets so caret placement stays correct against the masked glyph run.
    fn display_prefix(&self, byte_idx: usize) -> String {
        let Some(prefix) = self.text.get(..byte_idx) else {
            return String::new();
        };
        if self.masked() {
            "•".repeat(prefix.chars().count())
        } else {
            prefix.to_string()
        }
    }

    fn display_slice(&self, start: usize, end: usize) -> String {
        let Some(slice) = self.text.get(start..end) else {
            return String::new();
        };
        if self.masked() {
            "•".repeat(slice.chars().count())
        } else {
            slice.to_string()
        }
    }

    fn selection_range(&self) -> Option<(usize, usize)> {
        self.core
            .selected_range()
            .map(|range| (range.start, range.end))
    }

    /// The selection over the pictures of the workspace emoji it covers,
    /// which hide the band painted under the text. A composition shifts
    /// the layout's bytes; it is typed with nothing selected.
    fn tint_selected_emoji(
        &self,
        scene: &mut Scene,
        text_transform: Affine,
        theme: &Theme,
        layout: &RichTextLayout,
    ) {
        if let Some((start, end)) = self.selection_range()
            && !self.core.has_preedit()
        {
            let tint = theme.tokens.colors.intent.selection_tint;
            layout.tint_selected_emoji(scene, text_transform, start..end, tint);
        }
    }

    fn has_selection(&self) -> bool {
        self.core.has_selection()
    }

    fn selected_str(&self) -> Option<&str> {
        self.core.selected(&self.text)
    }

    fn set_cursor(&mut self, pos: usize, extend: bool) {
        self.set_cursor_position(TextPosition::new(pos), extend);
    }

    fn set_cursor_position(&mut self, position: TextPosition, extend: bool) {
        let pos = position.byte.min(self.text.len());
        self.core
            .place_position(TextPosition::with_affinity(pos, position.affinity), extend);
        self.goal_x = None;
    }

    fn apply_edit(&mut self, edit: &Edit) -> bool {
        if edit.is_noop() {
            return false;
        }
        if edit.char_splice(&self.text).is_none() {
            self.clamp_to_text();
            return false;
        }
        self.pending_paste = None;
        edit.apply(&mut self.text);
        self.goal_x = None;
        self.typing.touch();
        self.repaint = true;
        self.dirty = true;
        self.layout_dirty |= self.multiline || self.single_attributes.is_some();
        true
    }

    fn delete_selection(&mut self) {
        if !self.core.has_selection() {
            return;
        }
        let edit = self.core.delete_selection();
        self.apply_edit(&edit);
    }

    fn insert_str(&mut self, s: &str) {
        let edit = self.core.insert(s);
        self.apply_insert(&edit);
    }

    fn apply_insert(&mut self, edit: &Edit) {
        if edit.inserted.is_empty() {
            return;
        }
        self.last_autocorrection = None;
        self.apply_edit(edit);
    }

    /// `width == 0` removes a single leading whitespace char instead of a tab-stop.
    fn outdent(&mut self, width: usize) {
        let caret = self.core.caret();
        let Some(before_caret) = self.text.get(..caret) else {
            return;
        };
        let line_start = before_caret.rfind('\n').map_or(0, |i| i.saturating_add(1));
        let w = if width == 0 { 1 } else { width };
        let Some(line_tail) = self.text.get(line_start..) else {
            return;
        };
        let mut remove = 0usize;
        for c in line_tail.chars() {
            if c == '\t' {
                remove = 1;
                break;
            } else if c == ' ' && remove < w {
                remove = remove.saturating_add(1);
            } else {
                break;
            }
        }
        if remove == 0 {
            return;
        }
        let edit = Edit {
            at: line_start,
            removed: remove,
            inserted: String::new(),
        };
        if self.apply_edit(&edit) {
            self.core
                .set_caret(caret.saturating_sub(remove).max(line_start));
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.is_dragging
    }

    /// Handle a pointer event for a chrome surface that owns this field
    /// outside the retained widget tree: the chrome lays the field out
    /// itself but still wants the toolkit's caret placement, drag selection,
    /// double-click words and right-click menu. Returns whether the field
    /// took the event.
    ///
    /// The caller keeps its own text and selection; read the selection back
    /// with [`Self::selection_anchor_focus_or_caret`] after a `true` answer.
    pub fn handle_chrome_pointer(
        &mut self,
        event: &WindowEvent,
        scale_factor: f64,
        modifiers: Modifiers,
    ) -> bool {
        let mut handled = false;
        let mut focus = None;
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.handle_cursor_moved(*position, scale_factor, &mut handled);
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.handle_left_click(*state, modifiers, &mut focus, NodeId::new(0), &mut handled);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                self.handle_right_click(&mut focus, NodeId::new(0), &mut handled);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Middle,
                ..
            } => {
                self.handle_middle_click(&mut focus, NodeId::new(0), &mut handled);
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                self.handle_mouse_wheel(delta, *phase, scale_factor, &mut handled);
            }
            _ => {}
        }
        handled
    }

    pub fn set_selection(&mut self, anchor: usize, cursor: usize) {
        self.repaint = true;
        self.set_selection_at(anchor, TextPosition::new(cursor));
    }

    /// A secret refuses Copy and Cut, shown or not, as password fields do
    /// everywhere: its value never leaves the field.
    fn do_copy(&self) {
        if let Some(s) = self.shareable_selection() {
            clipboard_copy(s);
        }
    }

    fn do_cut(&mut self) {
        if let Some(s) = self.shareable_selection() {
            let owned = s.to_string();
            // Delete only once the text is on a clipboard; a failed copy
            // must not lose the selection.
            if tilo_ui_base::text_selection::clipboard_copy_accepted(&owned) {
                self.delete_selection();
            }
        }
    }

    fn do_paste(&mut self) {
        self.pending_paste = Some(PendingPaste {
            result: tilo_ui_base::text_selection::request_clipboard_paste(),
            text: zeroize::Zeroizing::new(self.text.clone()),
            caret: self.core.caret_position(),
            anchor: self.core.anchor(),
            submit: false,
        });
        self.poll_pending_paste();
    }

    fn poll_pending_paste(&mut self) {
        let Some(pending) = self.pending_paste.as_ref() else {
            return;
        };
        if self.disabled
            || self.text != *pending.text
            || self.core.caret_position() != pending.caret
            || self.core.anchor() != pending.anchor
            || self.core.has_preedit()
        {
            self.pending_paste = None;
            return;
        }
        let paste = match pending.result.try_recv() {
            Ok(value) => value,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        };
        let submit = pending.submit;
        self.pending_paste = None;
        let Some(paste) = paste else { return };
        let cleaned = self.clean_pasted_text(&paste);
        if cleaned.is_empty() {
            return;
        }
        self.insert_str(&cleaned);
        // Publish the edit before an action reads it. A refused edit restores
        // the old text, which must never be submitted in place of the paste.
        self.notify_user_change(false);
        if submit && self.is_focused && self.enter_submits && !self.effectively_disabled() {
            self.fire_submit();
        }
    }

    fn clean_pasted_text(&self, paste: &str) -> String {
        let cleaned: String = if self.multiline {
            paste
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .chars()
                .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
                .collect()
        } else {
            paste.chars().filter(|c| !c.is_control()).collect()
        };
        self.core.admit(&cleaned).into_owned()
    }

    fn do_select_all(&mut self) {
        // A shortcut handled by the window can reselect the same range without
        // delivering a key to the field. The previous paste no longer owns it.
        self.pending_paste = None;
        if !self.text.is_empty() {
            self.core.select_all(&self.text);
        }
    }

    pub fn select_all(&mut self) {
        self.repaint = true;
        self.do_select_all();
    }

    fn cursor_from_x(&self, logical_x: f64) -> usize {
        if self.char_x_positions.is_empty() {
            return 0;
        }
        let padding_x = 10.0;
        let relative_x = logical_x - (self.rect.x0 + padding_x) + self.scroll_x;
        let mut best_dist = f64::MAX;
        let mut best_idx = 0;
        for (i, _) in grapheme_indices(&self.text) {
            let Some(&x) = self.char_x_positions.get(i) else {
                continue;
            };
            let dist = (relative_x - x).abs();
            if dist < best_dist {
                best_dist = dist;
                best_idx = i;
            }
        }
        let end = self.text.len();
        if let Some(&x) = self.char_x_positions.get(end) {
            let end_dist = (relative_x - x).abs();
            if end_dist < best_dist {
                best_idx = end;
            }
        }
        best_idx
    }

    fn resolve_position(&self, pt: Point) -> TextPosition {
        if (!self.multiline || self.multiline_shaped)
            && !self.masked()
            && let Some(layout) = &self.single_layout
        {
            #[allow(
                clippy::cast_possible_truncation,
                reason = "pointer coordinates are bounded on-screen positions for vello/layout hit-testing, never near f32's range"
            )]
            let (x, y) = (
                (pt.x - self.single_origin.x + self.scroll_x) as f32,
                (pt.y - self.single_origin.y) as f32,
            );
            self.layout_to_text_position(layout.hit_position(x, y))
        } else if self.multiline {
            TextPosition::new(self.cursor_from_point(pt))
        } else {
            TextPosition::new(self.cursor_from_x(pt.x))
        }
    }

    fn resolve_cursor(&self, pt: Point) -> usize {
        self.resolve_position(pt).byte
    }

    fn clamp_to_text(&mut self) {
        self.core.clamp_to(&self.text);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "a POD bundle of independent interaction flags a field can be in any combination of"
)]
struct FieldState {
    hovered: bool,
    focused: bool,
    invalid: bool,
    disabled: bool,
    read_only: bool,
}

fn paint_field_chrome(
    scene: &mut Scene,
    transform: Affine,
    theme: &Theme,
    shape: &RoundedRect,
    state: FieldState,
) {
    let disabled = state.disabled;
    let rest = theme.tokens.colors.surfaces.raised;
    // Focus keeps the rest fill: the ring alone marks it, so a focused
    // field reads as the same field. Hover is a half lift of an idle one.
    let bg_color = if state.hovered && !state.focused && !disabled {
        theme.tokens.colors.lift_on(rest, 0.5)
    } else {
        rest
    };
    // Disabled is the rest face under one group alpha (HIG §9.5), so rest
    // and disabled never look alike; a "one step darker" fill with the
    // same declared border did, on the dark preset.
    if disabled {
        crate::widget::paint_disabled(scene, transform, shape);
    }
    let bordered = tilo_ui_base::surface::control_face(scene, transform, shape, bg_color, theme);
    // One edge per state, in this order: a value the form rejected takes danger ink; a focused
    // field the focus ring every focused control wears; forced colours and a theme that declares
    // its own border take that declared edge. Otherwise an enabled, editable field takes a rest
    // hairline measured against the ground it stands on, while a disabled or read-only field
    // takes none: the level step separates a value that invites no typing. The hairline comes
    // from the resting fill, so it holds still when the pointer lifts the field beneath it.
    let colors = &theme.tokens.colors;
    let edge = if state.invalid && !disabled {
        Some((
            1.5,
            colors.ink_on_any(
                &[bg_color, colors.surfaces.content],
                colors.semantic.danger,
                tilo_ui_base::tokens::colors::NON_TEXT_MIN_CONTRAST,
            ),
        ))
    } else if state.focused && !disabled && !theme.colors_are_forced() {
        // The field the keyboard is in wears the focus ring every focused control wears, so a
        // person who tabs into a form sees where they are, not only a caret in an empty field.
        Some((super::button::FOCUS_RING_WIDTH, colors.border_focus))
    } else if theme.colors_are_forced() && !bordered {
        // Accessibility deliberately collapses surface levels. Keep the
        // declared contrast edge instead of deriving a decorative hairline;
        // disabled fields keep this edge under the existing group opacity.
        Some((
            if state.focused { 2.0 } else { 1.0 },
            if state.focused {
                colors.border_focus
            } else {
                colors.border_standard
            },
        ))
    } else if !bordered && !disabled && !state.read_only {
        // Measured against the ground and both faces the well can show (rest and its hover
        // lift), then resolved opaque on the ground, so lifting the fill under the pointer moves
        // the well and not the line a person reads.
        Some((
            1.0,
            tilo_ui_base::tokens::colors::composite(
                tilo_ui_base::surface::edge_between(
                    rest,
                    colors.lift_on(rest, 0.5),
                    colors.surfaces.content,
                ),
                colors.surfaces.content,
            ),
        ))
    } else {
        None
    };
    // The edge sits on a half-pixel-inset outline, so it never bleeds onto
    // the ground.
    if let Some((border_w, border_color)) = edge {
        scene.stroke(
            &Stroke::new(border_w),
            transform,
            border_color,
            None,
            &tilo_ui_base::surface::edge_outline(shape.rect(), shape.radii().top_left),
        );
    }
    if disabled {
        scene.pop_layer();
    }
}

pub struct FieldFace<'a> {
    rect: Rect,
    text: &'a str,
    placeholder: &'a str,
    role: TextRole,
    state: FieldState,
}

impl<'a> FieldFace<'a> {
    #[must_use]
    pub fn new(rect: Rect, text: &'a str) -> Self {
        Self {
            rect,
            text,
            placeholder: "",
            role: TextRole::Body,
            state: FieldState::default(),
        }
    }
    #[must_use]
    pub fn placeholder(mut self, placeholder: &'a str) -> Self {
        self.placeholder = placeholder;
        self
    }
    #[must_use]
    pub fn text_role(mut self, role: TextRole) -> Self {
        self.role = role;
        self
    }
    #[must_use]
    pub fn hovered(mut self, hovered: bool) -> Self {
        self.state.hovered = hovered;
        self
    }
    #[must_use]
    pub fn focused(mut self, focused: bool) -> Self {
        self.state.focused = focused;
        self
    }
    #[must_use]
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.state.invalid = invalid;
        self
    }
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.state.disabled = disabled;
        self
    }
    #[must_use]
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.state.read_only = read_only;
        self
    }

    #[must_use]
    pub fn height(size: ControlSize, theme: &Theme) -> f64 {
        let line = f64::from(theme.text(TextRole::Body).size * LINE_HEIGHT_RATIO);
        let grown = (line + 2.0 * f64::from(theme.tokens.spacing.s1)).ceil();
        size.height(theme).max(grown)
    }

    #[must_use]
    pub fn text_rect(&self, theme: &Theme) -> Rect {
        let pad = f64::from(theme.padding_standard).min(self.rect.width() / 2.0);
        Rect::new(
            self.rect.x0 + pad,
            self.rect.y0,
            self.rect.x1 - pad,
            self.rect.y1,
        )
    }

    pub fn paint_chrome(&self, scene: &mut Scene, transform: Affine, theme: &Theme) {
        let shape = RoundedRect::from_rect(self.rect, f64::from(theme.tokens.radii.control));
        paint_field_chrome(scene, transform, theme, &shape, self.state);
    }

    pub fn paint(
        &self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
    ) {
        self.paint_chrome(scene, transform, theme);
        let (shown, ink) = if self.text.is_empty() {
            (self.placeholder, theme.tokens.colors.secondary_ink())
        } else if self.state.disabled {
            (self.text, theme.text_dim)
        } else {
            (self.text, theme.text_primary)
        };
        if shown.is_empty() {
            return;
        }
        let style = theme.text(self.role);
        let limit = self.text_rect(theme);
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a field width is a bounded on-screen size, far inside f32"
        )]
        let width = limit.width().max(1.0) as f32;
        let line = text.elide_to_width_style(shown, width, &style);
        let (_, h) = text.measure_style(&line, None, &style);
        let y = limit.y0 + (limit.height() - f64::from(h)) / 2.0;
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "Affine transform composition over f64 screen coordinates"
        )]
        let origin = transform * Affine::translate((limit.x0, y));
        text.draw_style(scene, &line, ink, origin, None, &style);
    }
}

impl Drop for TextInput {
    fn drop(&mut self) {
        if self.holds_secret() {
            self.text.zeroize();
            self.last_notified_text.zeroize();
        }
        self.core.clear_preedit();
    }
}

impl tilo_ui_base::widget::ResourceOperations for TextInput {}

impl PlaceholderFit for TextInput {
    fn placeholder_fit(&self) -> Option<PromptFit> {
        self.prompt_fit.clone()
    }
}

impl Widget for TextInput {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn own_page_title(&self) -> Option<String> {
        (self.text_role.heading_level() == Some(1))
            .then(|| self.text.trim().to_owned())
            .filter(|shown| !shown.is_empty())
    }

    fn take_focus_request(&mut self) -> Option<String> {
        std::mem::take(&mut self.focus_wanted)
            .then(|| self.test_id().unwrap_or_default().to_owned())
    }

    fn wants_focus(&self) -> Option<String> {
        self.focus_wanted
            .then(|| self.test_id().unwrap_or_default().to_owned())
    }

    tilo_ui_base::provides!(
        dyn tilo_ui_base::widget::controls::ActionControls,
        dyn tilo_ui_base::presence::capability::PublishesPresence,
        dyn tilo_ui_base::widget::undo_points::UndoPoints,
        dyn tilo_ui_base::widget::ResourceOperations,
        dyn crate::widget::PlaceholderFit
    );

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.interaction = environment;
        self.is_hovered &= environment.supports_hover();
    }

    /// Read the field's bound state. A sync is a read of what the document
    /// holds, not a paint: a field lending its document after a frame's draw
    /// would otherwise ask for a frame forever, and the flags of the pieces
    /// that do move (a paste landing, a bound value replaced) are theirs to
    /// raise below.
    fn sync(&mut self, state: &AppModel, root: &ModelPath) {
        let (state, _) = tilo_ui_base::doc::document_ref(state, root);
        if let Some(value) = self.poll_local_state() {
            self.set_text(&value);
        }
        if let Some(locate) = &self.locate_text {
            let located = locate(state);
            if located != self.bound_text {
                match located {
                    Some(obj) => self.bind_text(obj),
                    None => self.clear_text_binding(),
                }
            }
        }
        if self.bound_text.is_some() {
            let _ = self.adopt_bound_text(state);
        }
        // A concurrent change of the bound value invalidates a waiting paste.
        self.poll_pending_paste();
        if self.action.is_none()
            && self.dirty
            && let Some(buffer) = &self.external_buffer
            && let Ok(mut value) = buffer.lock()
        {
            value.zeroize();
            value.push_str(&self.text);
            self.dirty = false;
        }
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.prepare_theme(theme);
        self.adopt_layout_syntax(theme);
        let height = if self.multiline {
            Dimension::auto()
        } else {
            #[allow(
                clippy::cast_possible_truncation,
                reason = "a control band is a few dozen logical pixels, far inside f32"
            )]
            let band = self.band_height as f32;
            #[allow(
                clippy::cast_possible_truncation,
                reason = "a message line is a caption and a gap, far inside f32"
            )]
            let reserve = self.message_reserve as f32;
            // A fine pointer keeps the size's band (a Small field beside a
            // Small button); a coarse one grows it to the touch target. The message's line
            // stands under the band, kept whether or not it says anything; both land on the
            // device grid.
            if self.interaction.supports_hover() {
                Dimension::length(Self::on_device_grid(f64::from(band) + f64::from(reserve)) as f32)
            } else {
                Dimension::length(Self::on_device_grid(
                    f64::from(band.max(self.interaction.minimum_target())) + f64::from(reserve),
                ) as f32)
            }
        };
        let style = Style {
            size: Size {
                // A caret is as wide as what it holds (`measure`); a field takes its row.
                width: if self.caret {
                    Dimension::auto()
                } else {
                    Dimension::percent(1.0)
                },
                height,
            },
            min_size: Size {
                width: if self.has_reveal_control() {
                    Dimension::length(self.own_width)
                } else {
                    Dimension::auto()
                },
                height: Dimension::auto(),
            },
            // A single-line field is its band tall, never squashed to
            // nothing when what is above or below it outgrows a column.
            flex_shrink: if self.multiline { 1.0 } else { 0.0 },
            flex_direction: taffy::FlexDirection::Column,
            ..Default::default()
        };
        self.refresh_reveal_control();
        let node = if self.has_reveal_control() {
            let reveal = self.reveal.build_layout(taffy, theme, node_map);
            self.reveal_node = Some(reveal);
            taffy.parent_node(style, &[reveal])
        } else {
            self.reveal_node = None;
            taffy.leaf_node(style)
        };
        node_map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        node
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let full = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        // The message's line is the bottom of the box the field takes in its column; the field
        // itself is the rest, so its well, caret, selection and reveal never see the band.
        if self.message_reserve > 0.0 {
            let field = Rect::new(
                full.x0,
                full.y0,
                full.x1,
                (full.y1 - self.message_reserve).max(full.y0),
            );
            self.message_line = Some(Rect::new(full.x0, field.y1, full.x1, full.y1));
            self.apply_layout_external(field);
        } else {
            self.message_line = None;
            self.apply_layout_external(full);
        }
    }

    /// Single-line keeps its fixed row height from `build_layout` (0 here)
    /// and measures at its own width where it is given none. Embedded callers
    /// use `apply_layout_external` and never reach this.
    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text_renderer: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        self.refresh_layout_epoch(text_renderer);
        self.gutter_text_scale = f64::from(self.scale_for(text_renderer.text_scale()));
        if !self.multiline {
            if !self.masked() && self.single_attributes.is_some() {
                let scale = self
                    .layout_text_scale
                    .unwrap_or_else(|| self.scale_for(text_renderer.text_scale()));
                let display = self.layout_display_text();
                self.build_single_line_metrics(
                    text_renderer,
                    &display,
                    self.effective_font_size(),
                    scale,
                );
            }
            self.layout_dirty = false;
            if self.caret {
                return self.measure_caret(text_renderer, known.width, available.width);
            }
            // Its height is the band `build_layout` set. Its width is the width
            // it is given; where nothing gives it a width (a row that wraps, a run
            // that hugs its items) it stands at its own width, never at 0.
            return taffy::Size {
                width: known.width.unwrap_or(self.own_width),
                height: 0.0,
            };
        }
        let width = known.width.unwrap_or(match available.width {
            taffy::AvailableSpace::Definite(w) => w,
            _ => 400.0,
        });
        if !self.masked() {
            let scale = self
                .layout_text_scale
                .unwrap_or_else(|| self.scale_for(text_renderer.text_scale()));
            let style = self.multiline_style(scale);
            self.update_gutter_metrics(text_renderer, &style, scale);
            #[allow(
                clippy::cast_possible_truncation,
                reason = "layout width originates as f32; nonnegative insets only reduce it before shaping at f32 precision"
            )]
            let available_width =
                (f64::from(width) - self.ml_left() - self.ml_pad_x()).max(1.0) as f32;
            let syntax = self.layout_syntax.take();
            if let Some(palette) = &syntax {
                self.ensure_palette_layout(text_renderer, palette, &style, available_width);
            } else if self.single_layout.is_none()
                || !self
                    .shaped_preparation
                    .as_ref()
                    .is_some_and(|prepared| prepared.matches_inputs(self, &style, available_width))
            {
                let display = self.layout_display_text();
                let signature = self.shaped_signature(
                    &display,
                    &style.family,
                    style.size,
                    Some(available_width),
                );
                let browser_emoji = text_renderer.browser_color_emoji_installed();
                let mut layout = RichTextLayout::shape_plain_browser(
                    &mut text_renderer.font_system,
                    &display,
                    &style,
                    Some(available_width),
                    browser_emoji,
                );
                text_renderer.note_browser_rich_layout(&layout);
                if self.core.has_preedit() {
                    let start = self.core.caret().min(self.text.len());
                    layout.add_underline(start..start.saturating_add(self.core.preedit().len()));
                }
                self.underline_links(&mut layout);
                self.single_layout = Some(layout);
                self.shaped_layout_signature = signature;
                self.shaped_preparation = Preparation::capture(self, &style, available_width, None);
            }
            self.layout_syntax = syntax;
            self.multiline_shaped = true;
            self.lines.clear();
            self.refresh_multiline_origin();
            let height = self.single_layout.as_ref().map_or_else(
                || f64::from(style.line_height_px()),
                |layout| f64::from(layout.height()),
            ) + ML_PAD_Y * 2.0;
            self.layout_dirty = false;
            #[allow(
                clippy::cast_possible_truncation,
                reason = "content height is a bounded on-screen size for taffy layout, never near f32's range"
            )]
            return taffy::Size {
                width,
                // Taffy rounds layout boxes to pixels. Never round intrinsic
                // text below its last row: subpixel inner overflow would eat
                // the first wheel event instead of scrolling the outer pane.
                height: Self::on_device_grid(
                    (height + self.message_reserve).max(self.multiline_floor(scale)),
                ) as f32,
            };
        }
        let avail_w = (f64::from(width) - self.ml_left() - self.ml_pad_x()).max(1.0);
        self.build_lines(text_renderer, avail_w);
        #[allow(
            clippy::cast_possible_truncation,
            reason = "content height is a bounded on-screen size for taffy layout, never near f32's range"
        )]
        let height = Self::on_device_grid(
            (self.content_height() + self.message_reserve)
                .max(self.multiline_floor(self.layout_text_scale.unwrap_or(1.0))),
        ) as f32;
        self.layout_dirty = false;
        taffy::Size { width, height }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        let now = tilo_ui_base::motion::frame_now();
        self.draws = self.draws.saturating_add(1);
        if std::mem::take(&mut self.refused) {
            self.shake.refuse(theme.motion(), now);
        }
        // A refused field is drawn where its shake has pushed it, and nothing beside it moves.
        // The message under it does not shake: what it says is already settled.
        let still = transform;
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "Affine * Affine is kurbo's float matrix product: it cannot overflow or panic"
        )]
        let transform = transform * Affine::translate((self.shake.offset(now).x, 0.0));
        let fallback_presence = Default::default();
        let presence = env.presence.unwrap_or(&fallback_presence);
        self.last_caret_width = theme.caret_width;
        self.ml_caret = None;
        self.reduce_motion = theme.reduce_motion;
        if self.reduce_motion {
            self.wheel_glide.stop();
        }
        self.gutter_text_scale = f64::from(self.scale_for(theme.text_scale));
        self.prepare_theme(theme);
        // The workspace's roster arrives with the frame; a field completes from
        // what this window last saw, plus any people its app supplied.
        // Fields that are not collecting a mention read no roster at all.
        if self.is_focused && self.completion().mentions() {
            self.mention_roster =
                crate::widget::mention_picker::merged_roster(presence, &self.mention_candidates);
        } else {
            self.mention_roster.clear();
        }
        self.refresh_completion();
        if self.holds_secret() && (!self.text.is_empty() || self.core.has_preedit()) {
            tilo_ui_base::secret_paint::note_secret_painted();
        }
        let shape = RoundedRect::from_rect(self.rect, f64::from(theme.tokens.radii.control));
        self.entry_fading = false;
        if !self.plain && !self.grouped_chrome {
            self.follow_entry_hover(theme, now);
            self.entry_fading = self
                .entry_hover
                .as_ref()
                .is_some_and(|mark| mark.is_moving(now));
            self.draw_field_chrome(scene, transform, theme, &shape);
        }
        self.draw_accessory(scene, transform, theme);

        if self.multiline {
            if self.masked() {
                self.multiline_shaped = false;
                self.drop_shaped_layouts();
                self.draw_multiline_body(scene, transform, text_renderer, theme, &shape);
            } else {
                let visible = env.viewport.map_or(self.rect, |viewport| {
                    Rect::new(
                        self.rect.x0,
                        self.rect.y0.max(viewport.y0),
                        self.rect.x1,
                        self.rect
                            .y1
                            .min(viewport.y1)
                            .max(self.rect.y0.max(viewport.y0)),
                    )
                });
                self.draw_multiline_shaped(scene, transform, text_renderer, theme, &shape, visible);
            }
            self.draw_spelling(scene, transform, theme);
            self.draw_pending_token(scene, transform, theme);
            self.draw_autocorrection(scene, transform, theme);
            self.draw_autocorrection_preview(scene, transform, text_renderer, theme);
            self.draw_peers(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ));
            #[cfg(test)]
            let _probe = crate::frame_probe::span("text.note");
            self.note_shown(transform, theme, text_renderer);
            return;
        }
        self.multiline_shaped = false;

        let text_size = self.effective_font_size();
        let line_height =
            f64::from(text_size * self.scale_for(theme.text_scale) * LINE_HEIGHT_RATIO);
        let padding_x = self.text_padding_x(theme);
        let text_y = self.rect.y0 + (self.rect.height() - line_height) / 2.0;

        if let Some(site) = self.resting_site() {
            self.draw_site(
                &mut PaintCtx::new(scene, transform, text_renderer, theme),
                site,
                text_y,
            );
            self.paint_message(scene, still, text_renderer, theme);
            return;
        }

        // `char_x_positions` remains as a compatibility/readback surface, but
        // normal text now gets every position from the same shaped paragraph
        // used for paint and hit-testing. Masked fields keep the prefix path
        // because bullet byte offsets intentionally differ from the secret.
        self.apply_span_highlighter(theme);
        let display = self.layout_display_text();
        #[cfg(test)]
        let metrics_probe = crate::frame_probe::span("single_line_metrics");
        let total_w = self.build_single_line_metrics(
            text_renderer,
            &display,
            text_size,
            self.scale_for(theme.text_scale),
        );
        #[cfg(test)]
        drop(metrics_probe);
        self.single_origin = Point::new(self.rect.x0 + padding_x, text_y);

        let cursor_x_offset = self.single_line_cursor_x_offset(total_w);
        let content_w = f64::from(total_w).max(cursor_x_offset);
        self.update_single_line_scroll(cursor_x_offset, content_w, theme);
        self.hand_line_to_host(
            text_renderer,
            transform,
            theme,
            text_size,
            padding_x,
            text_y,
        );

        // The text shows only in the width its scroll keeps the caret in: inside the field's inset
        // on both edges, never under the show/hide control or the trailing accessory.
        let text_clip = Rect::new(
            self.rect.x0 + padding_x,
            self.rect.y0,
            (self.rect.x0 + padding_x + self.text_width(theme) + theme.caret_width)
                .min(self.rect.x1),
            self.rect.y1,
        );
        scene.push_layer(
            vello::peniko::Fill::NonZero,
            BlendMode::default(),
            1.0,
            transform,
            &text_clip,
        );

        let own_text = !self.host_shows_text;
        if own_text {
            self.draw_single_line_decorations(scene, transform, theme, true);
            self.draw_single_line_selection(scene, transform, theme);
        }

        #[cfg(test)]
        let glyph_probe = crate::frame_probe::span("single_line_glyphs");
        self.draw_single_line_text(
            &mut PaintCtx::new(scene, transform, text_renderer, theme),
            &display,
        );
        #[cfg(test)]
        drop(glyph_probe);

        if own_text {
            self.draw_single_line_decorations(scene, transform, theme, false);
        }
        if own_text && self.is_focused && !self.effectively_disabled() {
            self.draw_single_line_caret(scene, transform, theme);
        }

        scene.pop_layer();
        // A value longer than the field cuts its words at the trailing edge: a field nobody is
        // typing in fades the cut words into the field's ground rather than slicing a glyph.
        if self.shows_trailing_fade(content_w, text_clip.width()) {
            let rest = theme.tokens.colors.surfaces.raised;
            let ground = if self.is_hovered {
                theme.tokens.colors.lift_on(rest, 0.5)
            } else {
                rest
            };
            tilo_ui_base::surface::content_edge_fade(
                scene,
                transform,
                text_clip,
                tilo_ui_base::surface::ContentEdge::Trailing,
                ground,
            );
        }
        if self.has_reveal_control() {
            self.refresh_reveal_control();
            self.reveal
                .draw_child(scene, transform, text_renderer, theme, &env);
        }
        if own_text {
            #[cfg(test)]
            let spelling_probe = crate::frame_probe::span("single_line_spelling");
            self.draw_spelling(scene, transform, theme);
            #[cfg(test)]
            drop(spelling_probe);
            self.draw_pending_token(scene, transform, theme);
            self.draw_autocorrection(scene, transform, theme);
            self.draw_autocorrection_preview(scene, transform, text_renderer, theme);
        }
        self.draw_peers(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            text_renderer,
            theme,
            env.clone(),
        ));
        self.paint_message(scene, still, text_renderer, theme);
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        // One whose action the person may not run still takes their typing: what they type is
        // sent to be refused with why, and the field keeps what it held ([`Self::report_change`]).
        if self.disabled {
            return;
        }
        self.repaint = true;
        if let WindowEvent::KeyboardInput { event: key, .. } = event
            && key.state == ElementState::Pressed
            && self.holds_secret()
            && let Some(text) = key.text.as_deref()
        {
            self.observe_caps(text, ctx.modifiers.state().shift_key());
        }
        if matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } | WindowEvent::Ime(winit::event::Ime::Preedit(..) | winit::event::Ime::Commit(..))
        ) {
            self.pending_paste = None;
        }
        self.clamp_to_text();

        // The show/hide control sees input first; a press it takes never
        // places the caret or moves focus.
        if self.has_reveal_control() {
            self.refresh_reveal_control();
            let node = self.reveal_node.unwrap_or(ctx.node_id);
            let already_handled = *ctx.handled;
            self.reveal
                .handle_event(event, &mut ctx.reborrow(ctx.path, node));
            if *ctx.handled && !already_handled {
                return;
            }
        }

        if self
            .completion
            .scroll_choices(event, ctx, self.last_mouse_pos)
        {
            self.repaint = true;
            return;
        }

        // A press on the open candidate list accepts its row instead of
        // moving the caret under it.
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } = event
            && self.is_focused
            && self.completion.contains(self.last_mouse_pos)
        {
            if !self.completion.choose_at(self.last_mouse_pos)
                && let Some(pick) = self.completion.click_at(self.last_mouse_pos)
            {
                self.accept_completion(pick);
            }
            *ctx.handled = true;
            return;
        }

        // A press on the suggestion chip accepts it instead of moving the caret.
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } = event
            && self.is_focused
            && self
                .suggestion_chip
                .is_some_and(|chip| chip.contains(self.last_mouse_pos))
            && self.accept_suggestion()
        {
            *ctx.handled = true;
            self.notify_user_change(false);
            return;
        }

        // An open menu owns the keys and the pointer's presses, never editing
        // the text beneath; the pointer's moves are the field's too.
        if self.context_menu.is_open()
            && matches!(
                event,
                WindowEvent::KeyboardInput { .. }
                    | WindowEvent::Ime(_)
                    | WindowEvent::CursorMoved { .. }
                    | WindowEvent::MouseWheel { .. }
                    | WindowEvent::MouseInput {
                        button: MouseButton::Left,
                        ..
                    }
            )
        {
            let mut taken = false;
            Widget::handle_event(
                &mut *self.context_menu,
                event,
                &mut tilo_ui_base::widget::EventCtx {
                    handled: &mut taken,
                    ..ctx.reborrow(ctx.path, ctx.node_id)
                },
            );
            if let Some(index) = self.context_menu.take_selection() {
                self.dispatch_context_action(index);
            }
            if taken || !matches!(event, WindowEvent::CursorMoved { .. }) {
                *ctx.handled = true;
                self.repaint = true;
                self.notify_user_change(false);
                return;
            }
        }

        match event {
            // Only when hovered, so it never steals the wheel from a surrounding scroll region.
            WindowEvent::MouseWheel { delta, phase, .. }
                if self.multiline
                    && self.is_hovered
                    && !self.disabled
                    && !crate::content_zoom::is_zoom_scroll(event, ctx.modifiers) =>
            {
                self.handle_mouse_wheel(delta, *phase, ctx.scale_factor, ctx.handled);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.handle_cursor_moved(*position, ctx.scale_factor, ctx.handled);
                if self.completion.hover_at(self.last_mouse_pos) {
                    self.repaint = true;
                    self.dirty = true;
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } if self.is_hovered && !self.disabled => {
                self.handle_right_click(ctx.focus_target, ctx.node_id, ctx.handled);
            }
            WindowEvent::MouseInput {
                state: element_state,
                button: MouseButton::Left,
                ..
            } => {
                self.handle_left_click(
                    *element_state,
                    *ctx.modifiers,
                    ctx.focus_target,
                    ctx.node_id,
                    ctx.handled,
                );
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Middle,
                ..
            } if self.is_hovered && !self.disabled && !self.read_only => {
                self.handle_middle_click(ctx.focus_target, ctx.node_id, ctx.handled);
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        text,
                        state: element_state,
                        ..
                    },
                ..
            } => {
                self.handle_keyboard_input(
                    logical_key,
                    text.as_deref(),
                    *element_state,
                    *ctx.modifiers,
                    ctx.handled,
                );
            }
            WindowEvent::Ime(winit::event::Ime::Commit(t)) => {
                self.handle_ime_commit(t, ctx.handled);
            }
            WindowEvent::Ime(winit::event::Ime::Preedit(t, cursor)) => {
                self.handle_ime_preedit(t, *cursor, ctx.handled);
            }
            _ => {}
        }
        self.refresh_completion();
        self.notify_user_change(matches!(
            event,
            WindowEvent::KeyboardInput { .. } | WindowEvent::Ime(winit::event::Ime::Commit(_))
        ));
    }

    fn name(&self) -> &'static str {
        "TextInput"
    }

    fn test_id(&self) -> Option<&str> {
        if self.id.is_empty() {
            Some("text_input")
        } else {
            Some(self.id.as_str())
        }
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    /// A single-line field scrolls content horizontally rather than growing,
    /// so it only needs re-measure before its first layout or right after a
    /// user edit — never blocking the scroll fast path while idle.
    fn layout_needs_measure(&self) -> bool {
        self.is_layout_dirty()
    }

    /// Same inputs as [`Self::layout_needs_measure`]: an input's size follows
    /// its content only through an edit or a model change that reshapes
    /// multiline or attributed text (`layout_dirty`, cleared by `measure`).
    /// Whether the owner has taken the edit yet (`dirty`) is not one of
    /// them, so an edit is measured in one frame however long its owner
    /// waits to publish it, and idle inputs are never re-measured.
    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
            || self.layout_dirty
            || (self.caret && self.caret_measured.as_deref() != Some(self.caret_shown()))
    }

    /// The solve read the size it asked for: a field the solver sizes from its style is never
    /// measured, and its request is met all the same. A caret field whose node the solver sized
    /// that way has nowhere for its words to grow into, so they are what its box already holds.
    fn layout_measured(&mut self) {
        self.layout_dirty = false;
        if self.caret {
            self.caret_measured = Some(self.caret_shown().to_owned());
        }
    }

    /// Where the field's text stands in it, so an audit of a window holds it to the band a
    /// person reads: one line in the middle of the field it is typed into.
    ///
    /// The band is read from the field's layout, never from a painted frame: a window laid out
    /// and never drawn reports the same line a drawn one does.
    fn layout_info(&self) -> Option<tilo_ui_base::widget::LayoutInfo> {
        if self.rect == Rect::ZERO {
            return None;
        }
        let line = if self.multiline {
            self.line_height()
        } else {
            f64::from(self.effective_font_size() * LINE_HEIGHT_RATIO)
        };
        let top = if self.multiline {
            self.multiline_top()
        } else {
            self.rect.y0 + (self.rect.height() - line) / 2.0
        };
        Some(tilo_ui_base::widget::LayoutInfo::Text(
            tilo_ui_base::widget::TextLayout {
                top: tilo_ui_base::num::f32_of_f64(top),
                line: tilo_ui_base::num::f32_of_f64(line),
                rows: self.content_rows(),
                lines: u32::try_from(self.min_lines).unwrap_or(u32::MAX),
                band: tilo_ui_base::num::f32_of_f64(self.band()),
                document: self.plain,
            },
        ))
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        if self.has_reveal_control() && self.reveal.contains(point) {
            Some(winit::window::CursorIcon::Pointer)
        } else if !self.effectively_disabled()
            && self
                .accessory_rect()
                .is_some_and(|rect| rect.contains(point))
        {
            Some(winit::window::CursorIcon::Default)
        } else if !self.effectively_disabled()
            && self.read_only
            && self.rect.contains(point)
            && self.link_at(self.resolve_position(point).byte).is_some()
        {
            Some(winit::window::CursorIcon::Pointer)
        } else if !self.disabled && self.rect.contains(point) {
            Some(winit::window::CursorIcon::Text)
        } else {
            None
        }
    }

    fn tooltip_target_at(&self, point: Point) -> Option<(Rect, String)> {
        if self.has_reveal_control()
            && let Some(tip) = self.reveal.tooltip_at(point)
        {
            return Some(tip);
        }
        self.change
            .as_ref()
            .filter(|_| self.rect.contains(point))
            .map(|(_, note)| (self.rect, note.clone()))
    }

    fn children(&self) -> Vec<&dyn Widget> {
        if self.has_reveal_control() {
            vec![&self.reveal]
        } else {
            Vec::new()
        }
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        if self.has_reveal_control() {
            visitor(&self.reveal);
        }
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        if self.has_reveal_control() {
            vec![&mut self.reveal]
        } else {
            Vec::new()
        }
    }

    /// Repaints like a leaf when something it shows moved; the show/hide
    /// control's own paint is a child's. Asking unconditionally kept every
    /// window that holds a field painting forever, which is what an idle
    /// window costs: nothing changed, so nothing is drawn. The pending edit
    /// notification ([`Self::dirty`]) is left out for the same reason: an
    /// owner that reads the text when the person submits leaves it in place,
    /// and a field sitting in a window people are not touching must not keep
    /// that window drawing.
    fn needs_redraw(&self) -> bool {
        self.moved || self.paint_changed()
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        self.collect_damage_for(self, regions);
    }

    fn mark_drawn(&mut self) {
        self.repaint = false;
        self.moved = false;
        self.mark_shown();
        tilo_ui_base::widget::defaults::mark_drawn(self.children_mut());
    }

    fn is_focusable(&self) -> bool {
        !self.disabled
    }
    /// Start a blank page ready to type. Returning to a loaded page should leave the page
    /// in view, without selecting its address or opening the suggestions again.
    fn marks(&self) -> tilo_ui_base::widget::Marks {
        use tilo_ui_base::widget::Marks;
        Marks::NONE.with(Marks::LIST_ENTRY, self.entry).with(
            Marks::EXPLICIT_FOCUS,
            self.web_address
                .as_ref()
                .is_some_and(|a| !a.loaded.is_empty()),
        )
    }
    /// A field that turns invalid shakes once, so the person sees which answer was refused; one
    /// that stays invalid stays still.
    fn set_invalid(&mut self, invalid: bool) {
        if invalid && !self.invalid {
            // The frame the refusal owes is the one that draws it: the shake starts as it is
            // drawn, so the field asks to be drawn in the same breath.
            self.repaint = true;
        }
        self.refused |= invalid && !self.invalid;
        self.invalid = invalid;
    }
    fn window_focus_changed(&mut self, focused: bool) {
        // The window keeps its focused editor and selection across a tab switch.
        // A clipboard reply belongs only to the activation that requested it.
        if !focused {
            self.pending_paste = None;
        }
        for child in self.children_mut() {
            child.window_focus_changed(focused);
        }
    }
    fn set_focus(&mut self, focused: bool) {
        let left = !focused && self.is_focused;
        let entering = focused && !self.is_focused;
        if focused != self.is_focused {
            self.hand_scrolled = false;
        }
        // A tab, a pointer press and focus restored to a rebuilt location field all
        // reveal the same full address. Leave a draft's own caret alone.
        if entering && self.resting_site().is_some() {
            self.select_all();
        }
        self.is_focused = focused;
        if entering {
            if !self.pending_suggestions.is_empty() {
                let rows = std::mem::take(&mut self.pending_suggestions);
                self.set_suggestions(rows.into_vec());
            }
            self.focus_event.fire(None);
        }
        if focused {
            self.activate_spelling();
        }
        if !focused {
            self.pending_paste = None;
            self.core.clear_preedit();
            self.completion.close();
            let entry_commits = self.entry && !self.text.trim().is_empty();
            if left && (entry_commits || self.leaving_commits) {
                self.fire_submit();
            }
            if left {
                self.blur_event.fire(None);
            }
        }
    }
    fn is_focused(&self) -> bool {
        self.is_focused
    }
    fn wants_tab_input(&self) -> bool {
        self.tab_spaces.is_some() || self.completion.is_open()
    }
    fn ime_cursor_rect(&self) -> Option<Rect> {
        if !self.is_focused || self.effectively_disabled() {
            return None;
        }
        if self.multiline && !self.multiline_shaped {
            return Some(self.caret_rect_ml(self.core.caret(), self.last_caret_width));
        }
        let (x, top, height) = if (!self.multiline || self.multiline_shaped)
            && !self.masked()
            && let Some(layout) = &self.single_layout
        {
            let position = if self.core.has_preedit() {
                TextPosition::new(self.preedit_layout_caret())
            } else {
                self.text_to_layout_position(self.caret_position())
            };
            let (x, top, height) = layout.caret_geometry_at(position);
            (
                self.single_origin.x + f64::from(x) - self.scroll_x,
                self.single_origin.y + f64::from(top),
                f64::from(height),
            )
        } else {
            let offset = self
                .char_x_positions
                .get(self.core.caret())
                .copied()
                .unwrap_or(0.0);
            (
                self.single_origin.x + offset - self.scroll_x,
                self.single_origin.y,
                self.line_height(),
            )
        };
        Some(Rect::new(x, top, x + self.last_caret_width, top + height))
    }

    fn ime_content(&self) -> Option<InputContent> {
        let mut content = self.kind.input_content();
        if self.secret && !content.is_secret() {
            // A secret PIN keeps its digit pad.
            content = if content.purpose == InputPurpose::Pin {
                content.secret()
            } else {
                InputContent::PASSWORD
            };
        }
        if !content.is_secret() {
            content.hints.spellcheck |= self.spellcheck == Some(true);
            content.hints.completion |= self.autocorrect == Some(true);
            content.hints.multiline = self.multiline;
        }
        Some(content)
    }

    fn ime_multiline(&self) -> bool {
        self.multiline && !self.holds_secret()
    }

    fn ime_edit_fingerprint(&self, key: &[u8; 32]) -> Option<[u8; 32]> {
        (!self.holds_secret() && !self.core.has_preedit()).then(|| {
            tilo_ui_base::ime::edit_fingerprint(
                &self.text,
                self.core.anchor(),
                self.core.caret(),
                key,
            )
        })
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        // A secret (password or key) input never leaks its value into the a11y
        // tree — it reports `protected` and a `None` value instead.
        let secret = self.holds_secret();
        let value = (!secret).then(|| self.text.clone());
        let role = if self.multiline && !self.title {
            Role::MultilineTextInput
        } else {
            Role::TextInput
        };
        let mut node = AccessNode::new(role)
            .with_optional_value(value)
            .with_state(AccessState {
                focusable: self.is_focusable(),
                focused: self.is_focused(),
                disabled: self.effectively_disabled(),
                protected: secret,
                // A title wraps as a note does, though it takes no line breaks of its own.
                multiline: self.multiline,
                invalid: self.invalid,
                autofill: self.autofill(),
                ..Default::default()
            });
        if let Some(target) = self.semantic_target() {
            // A field that edits an item is addressed by what it edits: an
            // action sent for an item it no longer shows is refused, and a
            // replaced item gives the node a new identity.
            node = node.with_action_target(target);
        } else if !self.id.is_empty() {
            node = node.with_semantic_key(&self.id);
        }
        if self.action.is_none() && self.on_change.is_none() {
            node = node.with_action_target(self.control_identity());
        }
        if secret {
            node = node.with_value_length(self.text.encode_utf16().count());
        } else {
            node = node.with_text_selection(self.core.anchor(), self.core.caret());
        }
        if !self.accessible_name.is_empty() {
            let name = widget_text(&self.accessible_name);
            node = if self.accessible_name_found {
                node.with_found_name(name)
            } else {
                node.with_name(name)
            };
        } else if !self.placeholder.is_empty() {
            node = node.with_found_name(widget_text(&self.placeholder));
        }
        // An empty field shows its placeholder where the text goes (a note's heading shows what
        // the note is called until it is given a title): a reader is told it as the placeholder it
        // is, apart from the field's value and its instructions, as a document's hint is.
        if self.shows_placeholder() {
            node = node.with_placeholder(widget_text(&self.placeholder));
        }
        // What the field says of itself under it is its description: a refusal, or the hint.
        if let Some(message) = self.message.as_deref().filter(|it| !it.trim().is_empty()) {
            node = node.with_description(message.to_owned());
        }
        if let (Some(rect), Some(accessory)) = (self.accessory_rect(), self.accessory.as_ref()) {
            let (role, checked) = match accessory.action {
                AccessoryAction::Toggle { pressed, .. } => (Role::ToggleButton, Some(pressed)),
                _ => (Role::Button, None),
            };
            node = node.with_children(vec![
                AccessNode::new(role)
                    .with_name(widget_text(&accessory.name))
                    .with_bounds(rect)
                    .with_state(AccessState {
                        disabled: !self.accessory_ready(),
                        checked,
                        ..Default::default()
                    })
                    .with_action_target(ACCESSORY_TARGET),
            ]);
        }
        if let Some(name) = self.submit_name.as_ref().filter(|_| self.can_submit()) {
            // The field's default action, as the accessibility tree names it: a control drawn
            // nowhere that runs the same submit Enter does, labelled with the action's name.
            node.children.push(
                AccessNode::new(Role::Button)
                    .with_name(widget_text(name))
                    .with_action(SUBMIT_TARGET)
                    .with_action_target(SUBMIT_TARGET),
            );
        }
        if let Some(drawer) = self.completion.access() {
            node.children.push(drawer);
        }
        Some(node)
    }

    /// The node above never sets `hidden`; answer without cloning the text.
    fn accessibility_hidden(&self) -> bool {
        false
    }

    fn synthetic_accessibility_rect(&self, path: &[usize]) -> Option<Rect> {
        (path == [0]).then(|| self.accessory_rect()).flatten()
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        root: &ModelPath,
    ) -> bool {
        if matches!(action, tilo_ui_base::a11y::Action::Activate)
            && self.completion.choose_target(target)
        {
            return true;
        }
        // The field's accessibility default action runs the same submit Enter does.
        if target == SUBMIT_TARGET {
            if !matches!(action, tilo_ui_base::a11y::Action::Activate)
                || self.effectively_disabled()
                || !self.can_submit()
            {
                return false;
            }
            self.fire_submit();
            return true;
        }
        if self.semantic_target().as_deref() == Some(target)
            || (!self.id.is_empty() && self.id == target)
        {
            return self.perform_action(action, &[], state, root);
        }
        if target != ACCESSORY_TARGET
            || !matches!(action, tilo_ui_base::a11y::Action::Activate)
            || !self.accessory_ready()
            || self.accessory_rect().is_none()
        {
            return false;
        }
        self.run_accessory()
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _root: &ModelPath,
    ) -> bool {
        use tilo_ui_base::a11y::Action;

        if self.effectively_disabled() {
            return false;
        }
        // A title is typed in where it stands: an edit or a selection set on it takes the
        // keyboard there, as a press on it does.
        if self.title && matches!(action, Action::SetValue(_) | Action::SetSelection { .. }) {
            self.focus_wanted = true;
        }
        match action {
            // A press at the field takes the keyboard there, as a pointer click does: a session
            // presses a control by what it does, and a press at a field is typing into it.
            Action::Activate => {
                self.focus_wanted = true;
                self.repaint = true;
                true
            }
            Action::SetValue(value) => {
                let cleaned = if self.multiline && !self.title {
                    value
                        .replace("\r\n", "\n")
                        .replace('\r', "\n")
                        .chars()
                        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
                        .collect::<String>()
                } else {
                    value.chars().filter(|c| !c.is_control()).collect()
                };
                self.core.select_all(&self.text);
                if cleaned.is_empty() {
                    self.delete_selection();
                } else {
                    self.insert_str(&cleaned);
                }
                self.notify_user_change(false);
                true
            }
            Action::SetSelection { anchor, focus } => {
                let byte_at = |character_index: usize| {
                    grapheme_indices(&self.text)
                        .nth(character_index)
                        .map_or(self.text.len(), |(byte, _)| byte)
                };
                let anchor = byte_at(*anchor);
                let focus = byte_at(*focus);
                self.core.set_selection(anchor, focus);
                self.goal_x = None;
                self.repaint = true;
                self.dirty = true;
                true
            }
            _ => false,
        }
    }

    // The drawer can extend out of a window's header, over the document. Offer it a
    // press before the page underneath, while the field keeps the keyboard.
    fn modal_capture(&self) -> Option<Rect> {
        self.context_menu.modal_capture().or_else(|| {
            self.completion
                .has_choices()
                .then(|| self.completion.rect())
                .flatten()
        })
    }

    fn wants_pointer_capture(&self) -> bool {
        self.is_dragging
    }

    /// A finger dragged across the text selects it, as the mouse does; one
    /// dragged up or down scrolls what holds the field (or the lines of a
    /// field that scrolls itself), so a swipe that begins on a field neither
    /// focuses it nor brings up the keyboard. A tap is a click where it lifts.
    fn touch_claim(&self, point: Point) -> tilo_ui_base::interaction::TouchClaim {
        if !self.disabled && self.rect.contains(point) {
            tilo_ui_base::interaction::TouchClaim::DragAcross
        } else {
            tilo_ui_base::interaction::TouchClaim::Pointer
        }
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        self.repaint = true;
        self.advance_wheel_glide();
        tilo_ui_base::widget::defaults::update(self.children_mut(), state, path)
    }

    fn animation_detail(&self) -> Option<String> {
        let now = tilo_ui_base::motion::frame_now();
        let reasons: Vec<&str> = [
            ("refused", self.refused),
            ("shake", self.shake.is_moving(now)),
            (
                "entry_hover",
                self.entry_hover
                    .as_ref()
                    .is_some_and(|mark| mark.is_moving(now)),
            ),
            ("completion", self.completion.is_animating()),
            ("wheel_glide", self.wheel_glide.is_active()),
        ]
        .into_iter()
        .filter_map(|(why, moving)| moving.then_some(why))
        .collect();
        (!reasons.is_empty())
            .then(|| format!("{} (drawn {} times)", reasons.join(", "), self.draws))
    }

    fn needs_animation_frame(&self) -> bool {
        self.refused
            || self.shake.is_moving(tilo_ui_base::motion::frame_now())
            || self
                .entry_hover
                .as_ref()
                .is_some_and(|mark| mark.is_moving(tilo_ui_base::motion::frame_now()))
            || self.completion.is_animating()
            || self.wheel_glide.is_active()
            || self
                .wheel_glide
                .give_needs_frame(tilo_ui_base::motion::frame_now())
            || tilo_ui_base::widget::defaults::needs_animation_frame(&|visit| {
                self.for_each_child(visit)
            })
    }

    fn next_wake_deadline(&self) -> Option<Instant> {
        if !self.is_focused {
            return None;
        }
        let now = tilo_process_services::time::now();
        let squiggle = (self.checks_spelling() && self.spell_active)
            .then(|| self.typing.last_edit())
            .flatten()
            .map(|edited| edited + SPELL_EDIT_SETTLE);
        let suggestion = (self.checks_spelling() || self.autocorrect_enabled())
            .then(|| self.caret_word.deadline())
            .flatten();
        [squiggle, suggestion]
            .into_iter()
            .flatten()
            .filter(|deadline| *deadline > now)
            .min()
    }

    fn text_review(&self) -> Option<(usize, String)> {
        // A secret field never surfaces its contents.
        if !self.is_focused || self.holds_secret() {
            return None;
        }
        Some((self.core.caret(), self.text.clone()))
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        Widget::draw_overlay(
            &mut *self.context_menu,
            &mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text_renderer,
                theme,
                env.clone(),
            ),
        );
        self.paint_completion(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            text_renderer,
            theme,
            env.clone(),
        ));
    }
}

impl tilo_ui_base::widget::undo_points::UndoPoints for TextInput {
    fn get_state(&self) -> Option<String> {
        if self.core.has_selection() {
            let anchor = self.core.anchor();
            let affinity = if self.core.affinity() == TextAffinity::After {
                "a"
            } else {
                "b"
            };
            return Some(format!("{}:{affinity}:{anchor}", self.core.caret()));
        }
        Some(match self.core.affinity() {
            // Keep the historical state shape for the overwhelmingly common
            // unambiguous/default caret.
            TextAffinity::Before => self.core.caret().to_string(),
            TextAffinity::After => format!("{}:a", self.core.caret()),
        })
    }
    fn set_state(&mut self, state: &str) {
        let mut parts = state.split(':');
        let byte = parts.next().unwrap_or_default();
        let affinity = parts.next().unwrap_or("b");
        let anchor = parts.next().and_then(|anchor| anchor.parse::<usize>().ok());
        if let Ok(pos) = byte.parse::<usize>() {
            let affinity = if affinity == "a" {
                TextAffinity::After
            } else {
                TextAffinity::Before
            };
            self.core.set_selection_position(
                anchor.unwrap_or(pos),
                TextPosition::with_affinity(pos, affinity),
            );
        }
    }
}

impl tilo_ui_base::presence::capability::PublishesPresence for TextInput {
    fn presence_key(&self) -> Option<PresenceKey> {
        (!self.path.is_empty()).then(|| PresenceKey::Widget {
            path: self.path.clone(),
        })
    }

    #[cfg(feature = "model")]
    fn presence_payload(&self) -> Option<(PresenceKey, ::collaboration::PresencePayload)> {
        if !self.is_focused || self.holds_secret() {
            return None;
        }
        let key = self.presence_key()?;
        let payload = match self.core.selected_range() {
            Some(range) => ::collaboration::PresencePayload::Selection {
                start: range.start,
                end: range.end,
            },
            None => ::collaboration::PresencePayload::Caret {
                pos: self.core.caret(),
            },
        };
        Some((key, payload))
    }

    /// A draft under way while the person types in the field and its Enter sends what it holds
    /// into a record the workspace shares (a message into a conversation): written under that
    /// record. A search box, a setting or a password is never one, and a field left or emptied
    /// (sent) stops being one.
    fn composing_draft(&self) -> Option<(PresenceKey, u64)> {
        if !self.is_focused || self.holds_secret() || self.text.trim().is_empty() {
            return None;
        }
        let (app, id, kind) = self.submit_action.as_ref()?.binding().shared_resource()?;
        Some((
            PresenceKey::resource(app, id, kind),
            std::hash::BuildHasher::hash_one(&rustc_hash::FxBuildHasher, &self.text),
        ))
    }

    #[cfg(feature = "model")]
    fn shared_selection(&self) -> Option<tilo_ui_base::shared_subject::SharedSelection> {
        self.is_focused
            .then(|| self.shareable_selection())
            .flatten()
            .map(|text| {
                tilo_ui_base::shared_subject::SharedSelection::of_text(text).within(self.rect)
            })
    }

    fn presence_range_rects(
        &self,
        theme: &Theme,
        key: &PresenceKey,
        range: tilo_ui_base::presence::SelectionRange,
    ) -> Vec<Rect> {
        if self.presence_key().as_ref() != Some(key) || self.holds_secret() {
            return Vec::new();
        }
        if range.start == range.end {
            vec![self.caret_rect(theme, range.start)]
        } else {
            self.selection_rects(
                theme,
                range.start.min(range.end),
                range.start.max(range.end),
            )
        }
    }

    fn written_place<'a>(
        &'a self,
        theme: &'a Theme,
    ) -> Option<tilo_ui_base::presence::capability::WrittenPlace<'a>> {
        let (region, block) = self.edits.as_ref().filter(|_| !self.holds_secret())?;
        let selected = self
            .is_focused
            .then(|| self.selection_anchor_focus_or_caret());
        Some(tilo_ui_base::presence::capability::WrittenPlace {
            region: Some(region.as_str()),
            block: block.as_str(),
            text: std::borrow::Cow::Borrowed(self.text.as_str()),
            edited: self.typing.last_edit(),
            selected,
            field: Some(self.accessible_name.as_str()),
            place: Box::new(move |_, _, start, end| {
                (
                    self.selection_rects(theme, start, end),
                    Some(
                        tilo_ui_base::presence::LabeledCaret::within(
                            self.caret_rect(theme, end),
                            self.rect.y0,
                        )
                        .among(
                            self.selection_rects(theme, 0, self.text.len()),
                            self.rect.x1,
                        ),
                    ),
                )
            }),
        })
    }
}

impl tilo_ui_base::widget::controls::ActionControls for TextInput {
    fn attach_controls(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
        if let Some(action) = &mut self.action {
            let _ = action.attach(domain, attachment);
        }
        if let Some(action) = &mut self.submit_action {
            let _ = action.attach(domain, attachment);
        }
    }
    fn take_control_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        self.action
            .as_mut()
            .and_then(ActionEmitter::take)
            .or_else(|| self.submit_action.as_mut().and_then(ActionEmitter::take))
    }
    fn control_action_bindings(&self) -> Vec<ControlBindingMetadata> {
        let mut bindings = self.field_action_bindings();
        if self.has_reveal_control()
            && let Some(reveal) = Widget::test_id(&self.reveal)
        {
            bindings.push(ControlBindingMetadata::semantic(reveal));
        }
        if self.accessory.is_some() && self.accessory_rect().is_some() {
            bindings.push(ControlBindingMetadata::semantic(ACCESSORY_TARGET));
        }
        bindings
    }
    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        TextInput::refresh_control_action_availability(self, allowed);
    }
}

impl TextInput {
    pub fn paint_changed(&self) -> bool {
        self.repaint
            || self.layout_dirty
            || self.entry_fading
            || tilo_ui_base::widget::redraw_or_children(false, self)
    }

    /// Whether anyone else is shown in this field now (a peer's caret, their
    /// selection, what they are typing): what a host that keeps the drawing
    /// it made of the field asks before keeping it.

    fn draw_peers(&self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        if let Some(overlay) = ctx.env.overlay {
            overlay.paint_over(self, ctx.scene, ctx.transform, ctx.text_renderer, ctx.theme);
        }
    }

    fn field_action_bindings(&self) -> Vec<ControlBindingMetadata> {
        let control_id = self.control_identity();
        let mut bindings = self.value_bindings(&control_id);
        if let Some(action) = &self.submit_action {
            bindings.push(action.metadata(control_id.clone()));
        }
        bindings
    }
    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        if let Some(action) = &mut self.action {
            action.refresh_availability(allowed);
        }
        if let Some(action) = &mut self.submit_action {
            action.refresh_availability(allowed);
        }
        self.reveal.set_enabled(!self.effectively_disabled());
    }
}

impl TextInput {
    fn value_bindings(&self, control_id: &str) -> Vec<ControlBindingMetadata> {
        if let Some(action) = &self.action {
            vec![action.metadata(control_id)]
        } else if self.bound_text.is_some() {
            vec![ControlBindingMetadata {
                control_id: control_id.to_string(),
                kind: ControlBindingKind::CollaborativeDocument("<nested-text>".to_string()),
            }]
        } else if self.on_change.is_some() {
            Vec::new()
        } else {
            vec![ControlBindingMetadata {
                control_id: control_id.to_string(),
                kind: ControlBindingKind::SemanticAction(control_id.to_string()),
            }]
        }
    }
}

#[cfg(test)]
#[path = "text_input_tests.rs"]
mod tests;

mod address;
mod caret;
pub(crate) mod component;
mod events;
pub use component::TextInputProps;
mod completion;

/// What a text field's tests read of it from outside the module.
#[cfg(feature = "test-support")]
impl TextInput {
    /// The box the field was laid out in.
    #[must_use]
    pub fn test_rect(&self) -> vello::kurbo::Rect {
        self.rect
    }

    /// Whether a finger is dragging a selection across it.
    #[must_use]
    pub fn test_is_dragging(&self) -> bool {
        self.is_dragging
    }
}
