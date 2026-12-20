//! Built-in screen reader. Narrates the semantic tree ([`crate::a11y::AccessNode`])
//! through an offline TTS stack.

pub use settings_model::accessibility::ScreenReaderSettings;
use tts::{NullSpeaker, Priority, Speaker, SpeechQueue, Utterance};

use vello::kurbo::Point;

use crate::a11y::SemanticId;
use crate::a11y::{AccessNode, Role};
use crate::widget::Widget;

mod phrase {
    use crate::a11y::Role;
    use crate::i18n::widget_text;

    /// `I18nManager::lookup` returns the key verbatim for an unknown message — that's the
    /// "nothing loaded" signal to substitute English.
    pub fn localized(key: &str, english: &str) -> String {
        let resolved = widget_text(key);
        if resolved == key {
            english.to_string()
        } else {
            resolved
        }
    }

    /// Returns `""` for roles that read better with no role word at all (a screen reader
    /// saying "Hello, static text" is noise).
    pub fn role_word(role: Role) -> String {
        let (key, english) = match role {
            Role::Window => ("sr-role-window", "window"),
            Role::Dialog => ("sr-role-dialog", "dialog"),
            Role::Group => ("sr-role-group", "group"),
            Role::Toolbar => ("sr-role-toolbar", "toolbar"),
            Role::TabBar => ("sr-role-tab-bar", "tab bar"),
            Role::Tab => ("sr-role-tab", "tab"),
            Role::TabPanel => ("sr-role-tab-panel", "tab panel"),
            Role::List => ("sr-role-list", "list"),
            Role::ListItem => ("sr-role-list-item", "list item"),
            Role::Table => ("sr-role-table", "table"),
            Role::Row => ("sr-role-row", "row"),
            Role::Cell => ("sr-role-cell", "cell"),
            Role::Tree => ("sr-role-tree", "tree"),
            Role::TreeItem => ("sr-role-tree-item", "tree item"),
            Role::Menu => ("sr-role-menu", "menu"),
            Role::MenuItem => ("sr-role-menu-item", "menu item"),
            Role::ListBox => ("sr-role-list-box", "list box"),
            Role::ListBoxOption => ("sr-role-option", "option"),

            Role::Button => ("sr-role-button", "button"),
            Role::ToggleButton => ("sr-role-toggle-button", "toggle button"),
            Role::Checkbox => ("sr-role-checkbox", "checkbox"),
            Role::RadioButton => ("sr-role-radio-button", "radio button"),
            Role::Switch => ("sr-role-switch", "switch"),
            Role::Slider => ("sr-role-slider", "slider"),
            Role::Separator => ("sr-role-separator", "separator"),
            Role::SpinButton => ("sr-role-spin-button", "spin button"),
            Role::ComboBox => ("sr-role-combo-box", "combo box"),
            Role::TextInput => ("sr-role-text-input", "edit text"),
            Role::MultilineTextInput => ("sr-role-multiline-text-input", "multi-line edit text"),
            Role::Link => ("sr-role-link", "link"),
            Role::ProgressBar => ("sr-role-progress-bar", "progress bar"),
            Role::Spinner => ("sr-role-spinner", "busy indicator"),
            Role::Tooltip => ("sr-role-tooltip", "tooltip"),

            Role::Image => ("sr-role-image", "image"),
            Role::Generic
            | Role::Label
            | Role::StaticText
            | Role::Paragraph
            | Role::Heading { .. }
            | Role::Unknown => ("", ""),
            Role::Document => ("sr-role-document", "document"),
            Role::Terminal => ("sr-role-terminal", "terminal"),
            Role::Canvas => ("sr-role-canvas", "canvas"),
        };
        if key.is_empty() {
            String::new()
        } else {
            localized(key, english)
        }
    }

    pub fn checked() -> String {
        localized("sr-state-checked", "checked")
    }
    pub fn not_checked() -> String {
        localized("sr-state-not-checked", "not checked")
    }
    pub fn partially_checked() -> String {
        localized("sr-state-partially-checked", "partially checked")
    }
    /// Reads more naturally than "checked" for a toggle/switch.
    pub fn on() -> String {
        localized("sr-state-on", "on")
    }
    pub fn off() -> String {
        localized("sr-state-off", "off")
    }
    pub fn selected() -> String {
        localized("sr-state-selected", "selected")
    }
    pub fn expanded() -> String {
        localized("sr-state-expanded", "expanded")
    }
    pub fn collapsed() -> String {
        localized("sr-state-collapsed", "collapsed")
    }
    /// The long-standing screen-reader word for disabled (Orca/VoiceOver convention) —
    /// clearer than "disabled" when spoken.
    pub fn dimmed() -> String {
        localized("sr-state-dimmed", "dimmed")
    }
    pub fn read_only() -> String {
        localized("sr-state-read-only", "read only")
    }
    pub fn required() -> String {
        localized("sr-state-required", "required")
    }
    pub fn invalid() -> String {
        localized("sr-state-invalid", "invalid entry")
    }
    pub fn busy() -> String {
        localized("sr-state-busy", "busy")
    }
    /// A protected (password) field — the value is never spoken.
    pub fn protected() -> String {
        localized("sr-state-protected", "protected")
    }

    pub fn heading_word(level: u8) -> String {
        let resolved = crate::i18n::I18nManager::format(
            "sr-heading-level",
            &[("level", f64::from(level).into())],
        );
        if resolved == "sr-heading-level" {
            format!("heading level {level}")
        } else {
            resolved
        }
    }

    /// "N of M" — an item's position within its collection.
    pub fn position_word(pos: usize, size: usize) -> String {
        #[allow(
            clippy::cast_precision_loss,
            reason = "pos/size are a list position and length, always far below where \
                      f64 loses integer precision"
        )]
        let (pos_f, size_f) = (pos as f64, size as f64);
        let resolved = crate::i18n::I18nManager::format(
            "sr-position",
            &[("pos", pos_f.into()), ("size", size_f.into())],
        );
        if resolved == "sr-position" {
            format!("{pos} of {size}")
        } else {
            resolved
        }
    }

    /// "level N" — hierarchy depth for nested structures (tree rows).
    pub fn level_word(level: usize) -> String {
        #[allow(
            clippy::cast_precision_loss,
            reason = "level is a hierarchy depth, always far below where f64 loses \
                      integer precision"
        )]
        let level_f = level as f64;
        let resolved = crate::i18n::I18nManager::format("sr-level", &[("level", level_f.into())]);
        if resolved == "sr-level" {
            format!("level {level}")
        } else {
            resolved
        }
    }

    pub fn deleted() -> String {
        localized("sr-deleted", "deleted")
    }
    pub fn no_next() -> String {
        localized("sr-no-next", "no more")
    }
    pub fn no_prev() -> String {
        localized("sr-no-prev", "no previous")
    }
}

/// Compose the spoken phrase for an accessible node — the pure, heavily
/// unit-tested core of the screen reader.
///
/// Segments join in order: name, value ([`protected`](crate::a11y::AccessState::protected)
/// contributes "protected" instead), role word, states (dimmed last), then
/// position-in-set and hierarchy level. Empty segments are dropped.
///
/// ```
/// use tilo_ui_base::a11y::{AccessNode, AccessState, Role};
/// use tilo_ui_base::screen_reader::describe;
///
/// let node = AccessNode::new(Role::Checkbox)
///     .with_name("Accept")
///     .with_state(AccessState::new().checked(true).disabled(true));
/// assert_eq!(describe(&node), "Accept, checkbox, checked, dimmed");
/// ```
pub fn describe(node: &AccessNode) -> String {
    let mut parts: Vec<String> = Vec::new();

    if let Some(name) = node.name.as_deref()
        && !name.is_empty()
    {
        parts.push(name.to_string());
    }

    match node.role {
        Role::Heading { level } => parts.push(phrase::heading_word(level)),
        other => {
            let w = phrase::role_word(other);
            if !w.is_empty() {
                parts.push(w);
            }
        }
    }

    if node.state.protected {
        parts.push(phrase::protected());
    } else if let Some(value) = node.value.as_deref()
        && !value.is_empty()
    {
        parts.push(value.to_string());
    }

    push_state_words(node, &mut parts);

    if let (Some(pos), Some(size)) = (node.pos_in_set, node.set_size) {
        parts.push(phrase::position_word(pos, size));
    }
    if let Some(level) = node.level {
        parts.push(phrase::level_word(level));
    }

    parts.join(", ")
}

/// Value + state, without name or role — confirms the result of activating or adjusting a
/// control (e.g. "checked") without re-reading the whole label.
pub fn describe_state(node: &AccessNode) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(active) = active_descendant(node) {
        parts.push(describe(active));
    }
    if node.state.protected {
        parts.push(phrase::protected());
    } else if let Some(value) = node.value.as_deref()
        && !value.is_empty()
    {
        parts.push(value.to_string());
    }
    push_state_words(node, &mut parts);
    parts.join(", ")
}

fn active_descendant(node: &AccessNode) -> Option<&AccessNode> {
    node.children.iter().find_map(|child| {
        if child.state.active_descendant {
            Some(child)
        } else {
            active_descendant(child)
        }
    })
}

fn push_state_words(node: &AccessNode, parts: &mut Vec<String>) {
    let s = &node.state;
    let switchy = matches!(node.role, Role::Switch | Role::ToggleButton);

    if s.mixed {
        parts.push(phrase::partially_checked());
    } else if let Some(checked) = s.checked {
        if switchy {
            parts.push(if checked { phrase::on() } else { phrase::off() });
        } else {
            parts.push(if checked {
                phrase::checked()
            } else {
                phrase::not_checked()
            });
        }
    }

    if s.selected {
        parts.push(phrase::selected());
    }

    if let Some(expanded) = s.expanded {
        parts.push(if expanded {
            phrase::expanded()
        } else {
            phrase::collapsed()
        });
    }

    if s.required {
        parts.push(phrase::required());
    }
    if s.invalid {
        parts.push(phrase::invalid());
    }
    // Read-only only matters for editable controls; a static label is trivially "read
    // only" and saying so is noise.
    if s.read_only && is_editable_role(node.role) {
        parts.push(phrase::read_only());
    }
    if s.busy {
        parts.push(phrase::busy());
    }

    if s.disabled {
        parts.push(phrase::dimmed());
    }
}

fn is_editable_role(role: Role) -> bool {
    matches!(
        role,
        Role::TextInput | Role::MultilineTextInput | Role::ComboBox | Role::SpinButton
    )
}

/// One stop of the reading cursor: an accessible node, and the id the retained tree
/// ([`crate::a11y_tree::SemanticTree`]) gives it, when the order was read from that tree.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadingItem {
    pub id: Option<SemanticId>,
    pub node: AccessNode,
}

#[derive(Clone, Debug, PartialEq)]
/// An opaque reading position, valid only for the item the reader heard.
pub struct Cursor {
    index: usize,
    id: Option<SemanticId>,
    /// The role and name the person heard the item read out with, while the cursor is on it.
    heard: Option<(Role, Option<String>)>,
}

fn heard(node: &AccessNode) -> Option<(Role, Option<String>)> {
    Some((node.role, node.name.clone()))
}

pub struct ScreenReader {
    speaker: Box<dyn Speaker>,
    queue: SpeechQueue,
    cursor: Option<Cursor>,
}

impl Default for ScreenReader {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenReader {
    /// Speaks through the current process's speech ([`tts::current_speaker`]). Never panics:
    /// with no speech available this is a [`NullSpeaker`] and narration is silently
    /// dropped.
    pub fn new() -> Self {
        Self::with_speaker(tts::current_speaker())
    }

    pub fn with_speaker(speaker: Box<dyn Speaker>) -> Self {
        Self {
            speaker,
            queue: SpeechQueue::new(),
            cursor: None,
        }
    }

    pub fn null() -> Self {
        Self::with_speaker(Box::new(NullSpeaker::new()))
    }

    pub fn speaker(&self) -> &dyn Speaker {
        self.speaker.as_ref()
    }

    /// Set the speech rate (1.0 = engine default; 2.0 ≈ twice as fast).
    pub fn set_rate(&mut self, rate: f32) {
        self.speaker.set_rate(rate);
    }

    /// Select a backend voice (e.g. an espeak-ng voice id like `"en-us"`).
    pub fn set_voice(&mut self, voice: &str) {
        self.speaker.set_voice(voice);
    }

    /// Speak at the rate and in the voice the person chose in Settings ([`settings`]).
    pub fn configure(&mut self, settings: &ScreenReaderSettings) {
        self.set_rate(settings.rate);
        if let Some(voice) = settings.voice.engine_voice() {
            self.set_voice(voice);
        }
    }

    fn enqueue(&mut self, utterance: Utterance) {
        let interrupted = self.queue.push(utterance);
        if interrupted {
            self.speaker.stop();
        }
        self.queue.drive(self.speaker.as_mut());
    }

    /// Speaks [`describe`] of the newly-focused node, interrupting any previous narration
    /// — rapid arrow navigation speaks only the control landed on, never a backlog (see
    /// `focus_storm` test).
    pub fn announce_focus(&mut self, node: &AccessNode) {
        let text = describe(node);
        if text.is_empty() {
            return;
        }
        self.enqueue(Utterance::new(text));
        self.cursor = None;
    }

    /// The live-region entry point: errors/permission prompts use
    /// [`Priority::Important`](tts::Priority) (survives a focus interrupt); polite toasts
    /// use [`Priority::Notification`](tts::Priority).
    pub fn announce(&mut self, text: impl Into<String>, priority: Priority, interrupt: bool) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        self.enqueue(
            Utterance::new(text)
                .with_priority(priority)
                .with_interrupt(interrupt),
        );
    }

    /// Interrupting — dragging a slider should track the latest value, not queue every
    /// intermediate one.
    pub fn announce_value_change(&mut self, value: impl Into<String>) {
        let value = value.into();
        if value.is_empty() {
            return;
        }
        self.enqueue(Utterance::new(value));
    }

    /// Spoken at [`Priority::Text`](tts::Priority), interrupting, so a fast typist's
    /// echoes coalesce.
    pub fn echo_char(&mut self, ch: char) {
        let text = if ch == ' ' {
            "space".to_string()
        } else {
            ch.to_string()
        };
        self.enqueue(Utterance::new(text).with_priority(Priority::Text));
    }

    pub fn echo_word(&mut self, word: &str) {
        if word.is_empty() {
            return;
        }
        self.enqueue(Utterance::new(word.to_string()).with_priority(Priority::Text));
    }

    /// A single deleted character is spoken as "X deleted"; otherwise just "deleted".
    pub fn echo_deletion(&mut self, deleted: &str) {
        let text = match deleted.chars().count() {
            1 => format!("{deleted} {}", phrase::deleted()),
            _ => phrase::deleted(),
        };
        self.enqueue(Utterance::new(text).with_priority(Priority::Text));
    }

    /// The "silence key" (Orca convention): stop all speech and discard anything pending.
    pub fn stop(&mut self) {
        self.queue.clear();
        self.speaker.stop();
    }

    pub fn is_speaking(&self) -> bool {
        self.speaker.is_speaking()
    }

    fn speak_item(&mut self, node: &AccessNode) {
        let text = describe(node);
        if !text.is_empty() {
            self.enqueue(Utterance::new(text));
        }
    }

    fn land(&mut self, order: &[ReadingItem], index: usize) -> Option<AccessNode> {
        let item = order.get(index)?;
        self.cursor = Some(Cursor {
            index,
            id: item.id.clone(),
            heard: heard(&item.node),
        });
        self.speak_item(&item.node);
        Some(item.node.clone())
    }

    fn anchor(&mut self, order: &[ReadingItem]) -> Option<usize> {
        let cursor = self.cursor.as_ref()?;
        // An item found by another id was never read out where the cursor is.
        let kept = cursor.id.as_ref().and_then(|id| {
            let index = order.iter().position(|item| item.id.as_ref() == Some(id))?;
            Some((index, cursor.heard.clone()))
        });
        let found = match &cursor.id {
            Some(id) if order.get(cursor.index).and_then(|item| item.id.as_ref()) == Some(id) => {
                Some(cursor.index)
            }
            Some(id) => order
                .iter()
                .position(|item| item.id.as_ref() == Some(id))
                .or_else(|| (cursor.index < order.len()).then_some(cursor.index)),
            None => (cursor.index < order.len()).then_some(cursor.index),
        };
        match found {
            Some(index) => {
                let id = order.get(index).and_then(|item| item.id.clone());
                let heard = kept
                    .filter(|(at, _)| *at == index)
                    .and_then(|(_, heard)| heard);
                self.cursor = Some(Cursor { index, id, heard });
            }
            None => self.cursor = None,
        }
        found
    }

    /// Whether `order` still holds the item the cursor landed on: its id, with the role and name
    /// the person heard it read out with.
    #[must_use]
    pub fn on_explored_item(&self, order: &[ReadingItem]) -> bool {
        let Some(Cursor {
            id: Some(id),
            heard: Some(said),
            ..
        }) = &self.cursor
        else {
            return false;
        };
        // An item known only by its place cannot be told from its namesakes.
        let by_place =
            id.0.rsplit_once('~')
                .is_some_and(|(_, at)| at.parse::<usize>().is_ok());
        let heard_as = |item: &&ReadingItem| heard(&item.node).as_ref() == Some(said);
        let mut namesakes = order.iter().filter(heard_as);
        let mine = namesakes.clone().any(|item| item.id.as_ref() == Some(id));
        mine && !(by_place && namesakes.nth(1).is_some())
    }

    /// The item the cursor is on in `order`, which a double tap activates.
    pub fn cursor_item<'a>(&mut self, order: &'a [ReadingItem]) -> Option<&'a ReadingItem> {
        let index = self.anchor(order)?;
        order.get(index)
    }

    /// A "say all": speaks every node's [`describe`] as bulk
    /// [`Priority::Text`](tts::Priority) (so a later focus change interrupts it).
    pub fn read_all(&mut self, root: &dyn Widget) {
        self.read_all_in(&widget_reading_order(root));
    }

    /// [`Self::read_all`] over `order`.
    pub fn read_all_in(&mut self, order: &[ReadingItem]) {
        self.cursor = order.first().map(|item| Cursor {
            index: 0,
            id: item.id.clone(),
            heard: heard(&item.node),
        });
        let mut first = true;
        for p in order
            .iter()
            .map(|item| describe(&item.node))
            .filter(|p| !p.is_empty())
        {
            self.enqueue(
                Utterance::new(p)
                    .with_priority(Priority::Text)
                    .with_interrupt(first),
            );
            first = false;
        }
    }

    /// Refreshes the reading order without moving the cursor.
    pub fn seed_reading_order(&mut self, root: &dyn Widget) -> usize {
        let order = widget_reading_order(root);
        self.anchor(&order);
        order.len()
    }

    /// Returns `None` (speaking nothing) at the end of the document.
    pub fn read_next(&mut self, root: &dyn Widget) -> Option<AccessNode> {
        self.read_next_in(&widget_reading_order(root))
    }

    /// [`Self::read_next`] over `order`.
    pub fn read_next_in(&mut self, order: &[ReadingItem]) -> Option<AccessNode> {
        let next = match self.anchor(order) {
            None => 0,
            Some(i) => i.saturating_add(1),
        };
        if next >= order.len() {
            if order.is_empty() {
                self.cursor = None;
            }
            return None;
        }
        self.land(order, next)
    }

    /// Returns `None` at the start of the document.
    pub fn read_prev(&mut self, root: &dyn Widget) -> Option<AccessNode> {
        self.read_prev_in(&widget_reading_order(root))
    }

    /// [`Self::read_prev`] over `order`.
    pub fn read_prev_in(&mut self, order: &[ReadingItem]) -> Option<AccessNode> {
        if order.is_empty() {
            self.cursor = None;
            return None;
        }
        let prev = match self.anchor(order) {
            None => order.len().saturating_sub(1),
            Some(0) => return None,
            Some(i) => i.saturating_sub(1),
        };
        self.land(order, prev)
    }

    /// Explore by touch: speak the item of `order` under `point` and put the cursor on
    /// it, pressing nothing.
    pub fn explore_in(&mut self, order: &[ReadingItem], point: Point) -> Option<AccessNode> {
        let under = order.iter().rposition(|item| {
            !item.node.state.hidden
                && item
                    .node
                    .bounds
                    .is_some_and(|bounds| bounds.to_rect().contains(point))
        })?;
        if self.anchor(order) == Some(under) {
            return None;
        }
        self.land(order, under)
    }

    /// Keep the explored item across a modifier key during a double tap.
    pub fn explored_cursor(&self) -> Option<Cursor> {
        self.cursor.clone()
    }

    /// Automatic keyboard focus can clear the cursor. Never resume on a replacement
    /// or by position, or displace a cursor the reader has since moved.
    pub fn resume_exploration(&mut self, cursor: Cursor, order: &[ReadingItem]) {
        if self.cursor.is_none() {
            self.cursor = Some(cursor);
            if !self.on_explored_item(order) {
                self.cursor = None;
            }
        }
    }

    pub fn cursor(&self) -> Option<usize> {
        self.cursor.as_ref().map(|cursor| cursor.index)
    }

    /// Speaks a short "no more" cue and returns `None` when nothing ahead matches `pred`.
    pub fn read_next_matching(
        &mut self,
        root: &dyn Widget,
        pred: impl Fn(&AccessNode) -> bool,
    ) -> Option<AccessNode> {
        self.read_next_matching_in(&widget_reading_order(root), pred)
    }

    /// [`Self::read_next_matching`] over `order`.
    pub fn read_next_matching_in(
        &mut self,
        order: &[ReadingItem],
        pred: impl Fn(&AccessNode) -> bool,
    ) -> Option<AccessNode> {
        if order.is_empty() {
            self.cursor = None;
            return None;
        }
        let start = self.anchor(order).map_or(0, |i| i.saturating_add(1));
        let found = order
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, item)| pred(&item.node))
            .map(|(i, _)| i);
        if let Some(i) = found {
            self.land(order, i)
        } else {
            self.enqueue(Utterance::new(phrase::no_next()));
            None
        }
    }

    pub fn read_prev_matching(
        &mut self,
        root: &dyn Widget,
        pred: impl Fn(&AccessNode) -> bool,
    ) -> Option<AccessNode> {
        self.read_prev_matching_in(&widget_reading_order(root), pred)
    }

    /// [`Self::read_prev_matching`] over `order`.
    pub fn read_prev_matching_in(
        &mut self,
        order: &[ReadingItem],
        pred: impl Fn(&AccessNode) -> bool,
    ) -> Option<AccessNode> {
        if order.is_empty() {
            self.cursor = None;
            return None;
        }
        let end = self.anchor(order).unwrap_or(order.len());
        let found = order.iter().take(end).rposition(|item| pred(&item.node));
        if let Some(i) = found {
            self.land(order, i)
        } else {
            self.enqueue(Utterance::new(phrase::no_prev()));
            None
        }
    }

    /// Jump to the next heading and speak it ("Insert + H").
    pub fn read_next_heading(&mut self, root: &dyn Widget) -> Option<AccessNode> {
        self.read_next_matching(root, is_heading)
    }

    /// Jump to the previous heading and speak it ("Insert + Shift + H").
    pub fn read_prev_heading(&mut self, root: &dyn Widget) -> Option<AccessNode> {
        self.read_prev_matching(root, is_heading)
    }

    /// Jump to the next form field / interactive control and speak it ("Insert + F").
    pub fn read_next_control(&mut self, root: &dyn Widget) -> Option<AccessNode> {
        self.read_next_matching(root, is_form_field)
    }

    /// Jump to the previous form field / interactive control and speak it ("Insert +
    /// Shift + F").
    pub fn read_prev_control(&mut self, root: &dyn Widget) -> Option<AccessNode> {
        self.read_prev_matching(root, is_form_field)
    }
}

pub fn is_heading(node: &AccessNode) -> bool {
    matches!(node.role, Role::Heading { .. })
}

/// Deliberately covers the editable + actionable controls (buttons, toggles, inputs,
/// ranges, selectors) but not structural containers or static content.
pub fn is_form_field(node: &AccessNode) -> bool {
    matches!(
        node.role,
        Role::Button
            | Role::ToggleButton
            | Role::Checkbox
            | Role::RadioButton
            | Role::Switch
            | Role::Slider
            | Role::Separator
            | Role::SpinButton
            | Role::ComboBox
            | Role::TextInput
            | Role::MultilineTextInput
            | Role::Link
    )
}

/// The accessibility walk ([`crate::a11y_tree::walk`]) the AccessKit bridge and the
/// retained tree take, flattened.
pub fn flatten_reading_order(root: &dyn Widget) -> Vec<AccessNode> {
    use crate::a11y_walk::HostedByIndex;
    use crate::a11y_walk::{A11yVisitor, Visit, walk, walk_synthetic_children};

    struct Flatten(Vec<AccessNode>);
    impl A11yVisitor for Flatten {
        type Scope = ();
        type Pending = Vec<AccessNode>;
        type SyntheticPending = ();

        fn open(
            &mut self,
            w: &dyn Widget,
            _slot: Option<(&dyn Widget, usize)>,
            (): &mut (),
        ) -> Visit<Vec<AccessNode>, ()> {
            let Some(node) = w.accessibility() else {
                return Visit::Collapse;
            };
            let node = crate::a11y::with_synthetic_bounds(node, w);
            let children = node.children.clone();
            self.0.push(node);
            Visit::Node(children, ())
        }

        fn close<'w>(
            &mut self,
            w: &'w dyn Widget,
            children: Vec<AccessNode>,
            (): (),
            hosted: HostedByIndex<'w>,
            _represented: Vec<&'w dyn Widget>,
            (): &mut (),
        ) {
            walk_synthetic_children::<false, Self, _>(self, w, &children, hosted, &mut ());
        }

        fn open_synthetic(
            &mut self,
            _owner: &dyn Widget,
            _path: &[usize],
            node: &AccessNode,
            (): &mut (),
        ) -> ((), ()) {
            self.0.push(AccessNode {
                children: Vec::new(),
                ..node.clone()
            });
            ((), ())
        }

        fn close_synthetic(
            &mut self,
            _owner: &dyn Widget,
            _path: &[usize],
            _node: &AccessNode,
            (): (),
            (): (),
            (): &mut (),
        ) {
        }
    }
    let mut flatten = Flatten(Vec::new());
    walk::<false, _>(&mut flatten, root, None, &mut ());
    flatten.0
}

fn widget_reading_order(root: &dyn Widget) -> Vec<ReadingItem> {
    flatten_reading_order(root)
        .into_iter()
        .map(|node| ReadingItem { id: None, node })
        .collect()
}

/// The screen reader as the person set it up in this process's settings: off, at the engine's
/// rate and in the system voice where there are none.
#[must_use]
pub fn settings() -> ScreenReaderSettings {
    ScreenReaderSettings::from_section(&crate::settings_source::load_section(
        settings_model::accessibility::SECTION,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::{AccessNode, AccessState, Role};
    use crate::widget::TaffyTreeExt;
    use tts::NullSpeaker;

    fn n(role: Role) -> AccessNode {
        AccessNode::new(role)
    }

    tilo_test_env::scenario! {
        fn describe_speaks_what_a_node_is_and_the_state_it_is_in;

        phase describe_speaks_role_name_value_and_content;
        {
            {
                let node = n(Role::Button).with_name("Save");
                assert_eq!(describe(&node), "Save, button");
            }

            {
                let node = n(Role::Button);
                assert_eq!(describe(&node), "button");
            }

            {
                let node = n(Role::Slider).with_name("Volume").with_value("50%");
                assert_eq!(describe(&node), "Volume, slider, 50%");
            }

            {
                let node = n(Role::TextInput).with_name("Name").with_value("Ada");
                assert_eq!(describe(&node), "Name, edit text, Ada");
            }

            {
                let node = n(Role::MultilineTextInput).with_name("Notes");
                assert_eq!(describe(&node), "Notes, multi-line edit text");
            }

            {
                let node = n(Role::Heading { level: 2 }).with_name("Introduction");
                assert_eq!(describe(&node), "Introduction, heading level 2");
            }

            {
                let node = n(Role::Link).with_name("Learn more");
                assert_eq!(describe(&node), "Learn more, link");
            }

            {
                let node = n(Role::MenuItem).with_name("Open");
                assert_eq!(describe(&node), "Open, menu item");
            }

            {
                let node = n(Role::StaticText).with_name("Hello world");
                assert_eq!(describe(&node), "Hello world");
            }

            {
                let node = n(Role::Generic);
                assert_eq!(describe(&node), "");
            }

            {
                let node = n(Role::ProgressBar)
                    .with_name("Loading")
                    .with_value("40%")
                    .with_state(AccessState::new().busy(true));
                assert_eq!(describe(&node), "Loading, progress bar, 40%, busy");
            }
        }

        phase describe_speaks_checked_toggled_expanded_and_selected_states;
        {
            {
                let checked = n(Role::Checkbox)
                    .with_name("Accept")
                    .with_state(AccessState::new().checked(true));
                assert_eq!(describe(&checked), "Accept, checkbox, checked");

                let unchecked = n(Role::Checkbox)
                    .with_name("Accept")
                    .with_state(AccessState::new().checked(false));
                assert_eq!(describe(&unchecked), "Accept, checkbox, not checked");
            }

            {
                let mut state = AccessState::new().checked(true);
                state.mixed = true;
                let node = n(Role::Checkbox).with_name("Toppings").with_state(state);
                assert_eq!(describe(&node), "Toppings, checkbox, partially checked");
            }

            {
                let on = n(Role::Switch)
                    .with_name("Wi-Fi")
                    .with_state(AccessState::new().checked(true));
                assert_eq!(describe(&on), "Wi-Fi, switch, on");

                let off = n(Role::Switch)
                    .with_name("Wi-Fi")
                    .with_state(AccessState::new().checked(false));
                assert_eq!(describe(&off), "Wi-Fi, switch, off");
            }

            {
                let node = n(Role::ToggleButton)
                    .with_name("Bold")
                    .with_state(AccessState::new().checked(true));
                assert_eq!(describe(&node), "Bold, toggle button, on");
            }

            {
                let expanded = n(Role::TreeItem)
                    .with_name("Folder")
                    .with_state(AccessState::new().expanded(true));
                assert_eq!(describe(&expanded), "Folder, tree item, expanded");

                let collapsed = n(Role::ComboBox)
                    .with_name("Country")
                    .with_state(AccessState::new().expanded(false));
                assert_eq!(describe(&collapsed), "Country, combo box, collapsed");
            }

            {
                let item = n(Role::ListItem)
                    .with_name("Inbox")
                    .with_state(AccessState::new().selected(true));
                assert_eq!(describe(&item), "Inbox, list item, selected");

                let tab = n(Role::Tab)
                    .with_name("General")
                    .with_state(AccessState::new().selected(true));
                assert_eq!(describe(&tab), "General, tab, selected");
            }
        }

        phase describe_orders_qualifiers_and_never_speaks_protected_values;
        {
            {
                let node = n(Role::TextInput)
                    .with_name("Password")
                    .with_value("hunter2")
                    .with_state(AccessState::new().protected(true));
                let phrase = describe(&node);
                assert!(
                    !phrase.contains("hunter2"),
                    "protected value must never be spoken, got {phrase:?}"
                );
                assert_eq!(phrase, "Password, edit text, protected");
            }

            {
                let node = n(Role::Checkbox)
                    .with_name("Accept")
                    .with_state(AccessState::new().checked(true).disabled(true));
                assert_eq!(describe(&node), "Accept, checkbox, checked, dimmed");
            }

            {
                let node = n(Role::Button)
                    .with_name("Go")
                    .with_state(AccessState::new().disabled(true));
                assert_eq!(describe(&node), "Go, button, dimmed");
            }

            {
                let mut state = AccessState::new();
                state.required = true;
                state.invalid = true;
                let node = n(Role::TextInput).with_name("Email").with_state(state);
                assert_eq!(describe(&node), "Email, edit text, required, invalid entry");
            }

            {
                let mut state = AccessState::new();
                state.read_only = true;
                let editable = n(Role::TextInput).with_name("Id").with_state(state);
                assert_eq!(describe(&editable), "Id, edit text, read only");
                let static_text = n(Role::StaticText).with_name("Label").with_state(state);
                assert_eq!(describe(&static_text), "Label");
            }

            {
                let node = n(Role::Tab)
                    .with_name("Inbox")
                    .with_state(AccessState::new().selected(true))
                    .with_position(2, 4);
                assert_eq!(describe(&node), "Inbox, tab, selected, 2 of 4");
            }

            {
                let node = n(Role::TreeItem)
                    .with_name("Src")
                    .with_position(3, 7)
                    .with_level(2);
                assert_eq!(describe(&node), "Src, tree item, 3 of 7, level 2");
            }

            {
                // "N of M" is only spoken when both are present.
                let mut node = n(Role::ListItem).with_name("Item");
                node.pos_in_set = Some(2);
                assert_eq!(describe(&node), "Item, list item");
            }
        }
    }

    #[test]
    fn a_row_deleted_above_the_explored_one_leaves_no_explored_item() {
        let row = |index: usize, name: &str| ReadingItem {
            id: Some(SemanticId(format!("list~{index}"))),
            node: AccessNode::new(Role::Button).with_name(name),
        };
        let mut reader = null_reader();
        let order = [row(0, "Cancel"), row(1, "Send")];
        reader.read_next_in(&order);
        assert!(reader.on_explored_item(&order));
        // Cancel is deleted: Send now has the id Cancel was read out with.
        let rebuilt = [row(0, "Send"), row(1, "Draft")];
        assert!(
            !reader.on_explored_item(&rebuilt),
            "Send took Cancel's place"
        );
        reader.cursor_item(&rebuilt);
        assert!(
            !reader.on_explored_item(&rebuilt),
            "and the cursor moving onto it"
        );
    }

    #[test]
    fn a_row_known_by_its_place_among_namesakes_is_no_explored_item() {
        let row = |index: usize| ReadingItem {
            id: Some(SemanticId(format!("list~{index}"))),
            node: AccessNode::new(Role::Button).with_name("Untitled"),
        };
        let mut reader = null_reader();
        let order = [row(0), row(1), row(2)];
        for _ in 0..3 {
            reader.read_next_in(&order);
            assert!(!reader.on_explored_item(&order));
        }
    }

    fn null_reader() -> ScreenReader {
        ScreenReader::with_speaker(Box::new(NullSpeaker::new()))
    }

    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct SharedRecorder(Rc<RefCell<NullSpeaker>>);

    impl Speaker for SharedRecorder {
        fn speak_utterance(&mut self, u: Utterance) {
            self.0.borrow_mut().speak_utterance(u);
        }
        fn stop(&mut self) {
            self.0.borrow_mut().stop();
        }
        fn set_rate(&mut self, r: f32) {
            self.0.borrow_mut().set_rate(r);
        }
        fn set_voice(&mut self, v: &str) {
            self.0.borrow_mut().set_voice(v);
        }
        fn is_speaking(&self) -> bool {
            self.0.borrow().is_speaking()
        }
        fn backend_name(&self) -> &'static str {
            "shared-null"
        }
    }
    // SAFETY-ish: Speaker requires Send; SharedRecorder is only used in
    // single-threaded tests. We satisfy the bound with an unsafe impl scoped to
    // the test module.
    #[allow(
        clippy::non_send_fields_in_send_ty,
        reason = "the Rc<RefCell<_>> is deliberately asserted Send above — this test \
                  double never actually crosses a thread"
    )]
    unsafe impl Send for SharedRecorder {}

    fn recording_reader() -> (ScreenReader, SharedRecorder) {
        let rec = SharedRecorder::default();
        let reader = ScreenReader::with_speaker(Box::new(rec.clone()));
        (reader, rec)
    }

    tilo_test_env::scenario! {
        fn speech_coalesces_announcements_and_echoes_typing;

        phase announcements_coalesce_interrupt_and_reach_the_speaker;
        {
            {
                let mut r = ScreenReader::new();
                r.announce_focus(&n(Role::Button).with_name("Ok"));
                // Contract under test is "does not panic" (output may be a real backend).
                let _ = null_reader();
            }

            {
                let (mut r, rec) = recording_reader();
                r.announce_focus(&n(Role::Button).with_name("Save"));
                assert_eq!(rec.0.borrow().spoken(), &["Save, button".to_string()]);
            }

            {
                let (mut r, rec) = recording_reader();
                r.announce_focus(&n(Role::Generic)); // describes to ""
                assert!(rec.0.borrow().spoken().is_empty());
            }

            {
                let (mut r, rec) = recording_reader();
                for name in ["New", "Open", "Save", "Print", "Close"] {
                    r.announce_focus(&n(Role::Button).with_name(name));
                }
                let recref = rec.0.borrow();
                assert_eq!(recref.last(), Some("Close, button"));
                assert!(
                    recref.stop_count() >= 4,
                    "interrupts should stop in-flight speech"
                );
            }

            {
                let mut q = SpeechQueue::new();
                q.push(Utterance::new("First, button"));
                q.push(Utterance::new("Second, button"));
                assert_eq!(q.len(), 1, "newer focus must replace pending older focus");
                assert_eq!(q.peek().unwrap().text, "Second, button");
            }

            {
                let (mut r, rec) = recording_reader();
                r.announce_value_change("75%");
                assert_eq!(rec.0.borrow().spoken(), &["75%".to_string()]);
            }

            {
                let mut q = SpeechQueue::new();
                q.push(Utterance::new("Permission denied").with_priority(Priority::Important));
                q.push(Utterance::new("Allow, button")); // Message, interrupt
                assert_eq!(q.len(), 2);
                assert_eq!(q.pop().unwrap().text, "Permission denied");
                assert_eq!(q.pop().unwrap().text, "Allow, button");
            }

            {
                let (mut r, rec) = recording_reader();
                r.announce_focus(&n(Role::Button).with_name("Go"));
                assert!(rec.0.borrow().is_speaking());
                r.stop();
                assert!(!rec.0.borrow().is_speaking());
                assert!(rec.0.borrow().stop_count() >= 1);
            }

            {
                let (mut r, rec) = recording_reader();
                r.set_rate(1.5);
                r.set_voice("en-us");
                assert_eq!(rec.0.borrow().rate(), 1.5);
                assert_eq!(rec.0.borrow().voice(), Some("en-us"));
            }
        }

        phase typing_echo_speaks_chars_words_and_deletions;
        {
            {
                let (mut r, rec) = recording_reader();
                r.echo_char('a');
                r.echo_char(' ');
                let recref = rec.0.borrow();
                assert_eq!(recref.spoken(), &["a".to_string(), "space".to_string()]);
                assert_eq!(recref.utterances()[0].priority, Priority::Text);
            }

            {
                let (mut r, rec) = recording_reader();
                r.echo_word("hello");
                assert_eq!(rec.0.borrow().spoken(), &["hello".to_string()]);
            }

            {
                let (mut r, rec) = recording_reader();
                r.echo_deletion("x");
                r.echo_deletion("multiple chars");
                let recref = rec.0.borrow();
                assert_eq!(
                    recref.spoken(),
                    &["x deleted".to_string(), "deleted".to_string()]
                );
            }
        }
    }

    use crate::theme::Theme;
    use std::collections::HashMap;
    use taffy::TaffyTree;

    struct TW {
        access: Option<AccessNode>,
        kids: Vec<Box<dyn Widget>>,
    }
    impl TW {
        fn new(access: Option<AccessNode>) -> Self {
            Self {
                access,
                kids: vec![],
            }
        }
        fn child(mut self, c: Box<dyn Widget>) -> Self {
            self.kids.push(c);
            self
        }
    }
    impl Widget for TW {
        fn build_layout(
            &mut self,
            taffy: &mut TaffyTree<()>,
            theme: &Theme,
            node_map: &mut HashMap<taffy::NodeId, *mut dyn Widget>,
        ) -> taffy::NodeId {
            let kids: Vec<_> = self
                .kids
                .iter_mut()
                .map(|c| c.build_layout(taffy, theme, node_map))
                .collect();
            taffy.widget_node(taffy::Style::default(), &kids, node_map, self)
        }
        fn children(&self) -> Vec<&dyn Widget> {
            self.kids.iter().map(Box::as_ref).collect()
        }
        fn name(&self) -> &'static str {
            "tw"
        }
        fn accessibility(&self) -> Option<AccessNode> {
            self.access.clone()
        }
    }

    fn sample_tree() -> TW {
        let heading = TW::new(Some(n(Role::Heading { level: 1 }).with_name("Title")));
        let name = TW::new(Some(n(Role::TextInput).with_name("Name")));
        let ok = TW::new(Some(n(Role::Button).with_name("OK")));
        let group = TW::new(Some(n(Role::Group).with_name("Form")))
            .child(Box::new(name))
            .child(Box::new(ok));
        let link = TW::new(Some(n(Role::Link).with_name("Help")));
        let wrapper = TW::new(None).child(Box::new(link)); // presentational
        TW::new(None) // presentational root
            .child(Box::new(heading))
            .child(Box::new(group))
            .child(Box::new(wrapper))
    }

    tilo_test_env::scenario! {
        fn the_reading_cursor_follows_the_flattened_order_and_quick_nav;

        phase reading_cursor_walks_the_flattened_order;
        {
            {
                let root = sample_tree();
                let order = flatten_reading_order(&root);
                let roles: Vec<Role> = order.iter().map(|n| n.role).collect();
                assert_eq!(
                    roles,
                    vec![
                        Role::Heading { level: 1 },
                        Role::Group,
                        Role::TextInput,
                        Role::Button,
                        Role::Link,
                    ]
                );
            }

            {
                let root = sample_tree();
                let (mut r, rec) = recording_reader();
                let a = r.read_next(&root).unwrap();
                assert_eq!(a.role, Role::Heading { level: 1 });
                let b = r.read_next(&root).unwrap();
                assert_eq!(b.role, Role::Group);
                let c = r.read_next(&root).unwrap();
                assert_eq!(c.role, Role::TextInput);
                let recref = rec.0.borrow();
                assert_eq!(
                    recref.spoken(),
                    &[
                        "Title, heading level 1".to_string(),
                        "Form, group".to_string(),
                        "Name, edit text".to_string(),
                    ]
                );
            }

            {
                let root = sample_tree();
                let mut r = recording_reader().0;
                for _ in 0..5 {
                    assert!(r.read_next(&root).is_some());
                }
                assert!(
                    r.read_next(&root).is_none(),
                    "cursor must not run off the end"
                );
                assert_eq!(r.cursor(), Some(4));
            }

            {
                let root = sample_tree();
                let mut r = recording_reader().0;
                r.read_next(&root); // Heading (0)
                r.read_next(&root); // Group (1)
                let back = r.read_prev(&root).unwrap();
                assert_eq!(back.role, Role::Heading { level: 1 });
                assert_eq!(r.cursor(), Some(0));
                assert!(r.read_prev(&root).is_none());
            }

            {
                let root = sample_tree();
                let mut r = recording_reader().0;
                let last = r.read_prev(&root).unwrap();
                assert_eq!(last.role, Role::Link);
                assert_eq!(r.cursor(), Some(4));
            }

            {
                let root = sample_tree();
                let (mut r, rec) = recording_reader();
                r.read_all(&root);
                let recref = rec.0.borrow();
                assert_eq!(
                    recref.spoken(),
                    &[
                        "Title, heading level 1".to_string(),
                        "Form, group".to_string(),
                        "Name, edit text".to_string(),
                        "OK, button".to_string(),
                        "Help, link".to_string(),
                    ]
                );
                drop(recref);
                assert_eq!(r.cursor(), Some(0));
                let recref = rec.0.borrow();
                assert!(recref.utterances()[0].interrupt);
                assert!(!recref.utterances()[1].interrupt);
            }

            {
                let root = sample_tree();
                let mut r = recording_reader().0;
                r.read_next(&root);
                r.read_next(&root);
                assert_eq!(r.cursor(), Some(1));
                r.announce_focus(&n(Role::Button).with_name("Elsewhere"));
                assert_eq!(
                    r.cursor(),
                    None,
                    "focus change re-anchors the reading cursor"
                );
            }

            {
                let root = sample_tree();
                let mut r = recording_reader().0;
                assert_eq!(r.seed_reading_order(&root), 5);
            }
        }

        phase the_reading_order_lists_a_widgets_synthetic_children_after_it;
        {
            let keys = vec![
                n(Role::Button).with_name("1"),
                n(Role::Button).with_name("2"),
            ];
            let keyboard = TW::new(Some(n(Role::Group).with_name("Keys").with_children(keys)));
            let root = TW::new(None)
                .child(Box::new(keyboard))
                .child(Box::new(TW::new(Some(n(Role::Button).with_name("Done")))));
            let names: Vec<_> = flatten_reading_order(&root)
                .into_iter()
                .map(|node| node.name.unwrap_or_default())
                .collect();
            assert_eq!(names, ["Keys", "1", "2", "Done"]);
            let (mut r, rec) = recording_reader();
            r.read_next(&root);
            r.read_next(&root);
            r.read_next(&root);
            assert_eq!(
                r.read_prev(&root).map(|node| node.name),
                Some(Some("1".into()))
            );
            assert_eq!(
                rec.0.borrow().spoken(),
                ["Keys, group", "1, button", "2, button", "1, button"]
            );
        }

        phase quick_nav_jumps_between_headings_and_controls;
        {
            {
                let root = quicknav_tree();
                let mut r = recording_reader().0;
                let a = r.read_next_heading(&root).unwrap();
                assert_eq!(a.role, Role::Heading { level: 1 });
                assert_eq!(a.name.as_deref(), Some("Top"));
                let b = r.read_next_heading(&root).unwrap();
                assert_eq!(b.role, Role::Heading { level: 2 });
                assert_eq!(b.name.as_deref(), Some("Body"));
                let c = r.read_next_heading(&root).unwrap();
                assert_eq!(c.name.as_deref(), Some("Footer"));
                assert!(r.read_next_heading(&root).is_none());
            }

            {
                let root = quicknav_tree();
                let mut r = recording_reader().0;
                let last = r.read_prev_heading(&root).unwrap();
                assert_eq!(last.name.as_deref(), Some("Footer"));
                let mid = r.read_prev_heading(&root).unwrap();
                assert_eq!(mid.name.as_deref(), Some("Body"));
                let first = r.read_prev_heading(&root).unwrap();
                assert_eq!(first.name.as_deref(), Some("Top"));
                assert!(r.read_prev_heading(&root).is_none());
            }

            {
                let root = quicknav_tree();
                let mut r = recording_reader().0;
                let a = r.read_next_control(&root).unwrap();
                assert_eq!(a.role, Role::Button);
                assert_eq!(a.name.as_deref(), Some("Go"));
                let b = r.read_next_control(&root).unwrap();
                assert_eq!(b.role, Role::TextInput);
                assert!(r.read_next_control(&root).is_none());
            }

            {
                let root = quicknav_tree();
                let mut r = recording_reader().0;
                let last = r.read_prev_control(&root).unwrap();
                assert_eq!(last.role, Role::TextInput);
                let prev = r.read_prev_control(&root).unwrap();
                assert_eq!(prev.role, Role::Button);
                assert!(r.read_prev_control(&root).is_none());
            }

            {
                let root =
                    TW::new(None).child(Box::new(TW::new(Some(n(Role::Button).with_name("Solo")))));
                let (mut r, rec) = recording_reader();
                assert!(r.read_next_heading(&root).is_none());
                assert_eq!(rec.0.borrow().last(), Some(phrase::no_next().as_str()));
            }

            {
                assert!(is_heading(&n(Role::Heading { level: 1 })));
                assert!(!is_heading(&n(Role::Button)));
                for role in [
                    Role::Button,
                    Role::Checkbox,
                    Role::Switch,
                    Role::Slider,
                    Role::ComboBox,
                    Role::TextInput,
                    Role::Link,
                ] {
                    assert!(is_form_field(&n(role)), "{role:?} should be a form field");
                }
                assert!(!is_form_field(&n(Role::StaticText)));
                assert!(!is_form_field(&n(Role::Group)));
            }
        }
    }

    fn quicknav_tree() -> TW {
        TW::new(None)
            .child(Box::new(TW::new(Some(
                n(Role::Heading { level: 1 }).with_name("Top"),
            ))))
            .child(Box::new(TW::new(Some(
                n(Role::Paragraph).with_name("intro"),
            ))))
            .child(Box::new(TW::new(Some(
                n(Role::Heading { level: 2 }).with_name("Body"),
            ))))
            .child(Box::new(TW::new(Some(n(Role::Button).with_name("Go")))))
            .child(Box::new(TW::new(Some(
                n(Role::TextInput).with_name("Name"),
            ))))
            .child(Box::new(TW::new(Some(
                n(Role::Heading { level: 2 }).with_name("Footer"),
            ))))
    }
}
