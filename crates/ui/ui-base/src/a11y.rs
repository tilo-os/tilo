//! Accessibility semantic model: the **data layer**. Defines the toolkit-ergonomic semantic types —
//! [`Role`], [`AccessNode`], [`AccessState`], and [`Action`] — that every
//! [`Widget`](crate::widget::Widget) describes itself with via
//! [`Widget::accessibility`](crate::widget::Widget::accessibility).

use vello::kurbo::Rect;

/// One control of a window as the shell names it when a person points at it
/// ([`crate::a11y_tree::SemanticTree::pointed_at`]): its semantic id, its role and its accessible
/// name. What a field has is never part of it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PointedControl {
    pub id: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A thin subset of AccessKit's 182 roles covering the widgets the toolkit
/// supports; unknown/rare cases fall back to [`Role::Generic`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub enum Role {
    Window,
    Dialog,
    Group,
    /// Prefer returning `None` from `accessibility()` for pure layout widgets
    /// so they collapse out of the tree; `Generic` is for a rare container
    /// with no richer role that must still appear.
    Generic,
    Toolbar,
    TabBar,
    Tab,
    /// The panel a selected [`Role::Tab`] reveals.
    TabPanel,
    List,
    ListItem,
    Table,
    /// Within a [`Role::Table`] or [`Role::Tree`].
    Row,
    Cell,
    Tree,
    /// Use [`AccessState::expanded`].
    TreeItem,
    Menu,
    MenuItem,
    /// The options a [`Role::ComboBox`] offers while it is open.
    ListBox,
    /// One option of a [`Role::ListBox`]; use [`AccessState::selected`].
    ListBoxOption,

    Button,
    /// Persistent pressed/unpressed state (use [`AccessState::checked`]).
    ToggleButton,
    /// Use [`AccessState::checked`].
    Checkbox,
    /// Use [`AccessState::checked`].
    RadioButton,
    /// Use [`AccessState::checked`].
    Switch,
    Slider,
    /// A focusable divider between two panes that moves with the arrow keys; its value is the first
    /// pane's share in percent.
    Separator,
    SpinButton,
    /// Use [`AccessState::expanded`].
    ComboBox,
    TextInput,
    /// Own role because AccessKit distinguishes it from [`Role::TextInput`].
    MultilineTextInput,
    Link,
    /// Determinate, or with [`AccessState::busy`], indeterminate.
    ProgressBar,
    Spinner,
    Tooltip,

    /// Supply alt text via `name`.
    Image,
    /// A short text label that names another control.
    Label,
    StaticText,
    /// Outline `level` (1 = top level), for heading navigation.
    Heading {
        level: u8,
    },
    Paragraph,
    /// E.g. the block editor.
    Document,
    /// A terminal transcript and input surface. Unlike a text input, its
    /// exposed value is not replaced by [`Action::SetValue`]; input is a
    /// stream owned by the terminal's resource/action contract.
    Terminal,
    Canvas,
    Unknown,
}

/// Tri-state fields use `Option<bool>` where `None` means "the state does
/// not apply" (e.g. a [`Role::Button`] is never `checked`) — matching ARIA's
/// `aria-checked="false"` vs. absent distinction.
///
/// State is **derived, never stored**: a widget computes it from its
/// existing fields at `accessibility()` time, so it can never drift from
/// what `draw` paints.
#[must_use]
#[allow(
    clippy::struct_excessive_bools,
    reason = "this mirrors independent ARIA/AccessKit state flags; combining them into an enum would prevent valid simultaneous states"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct AccessState {
    pub focused: bool,
    /// The item the keyboard is on inside a focused control that keeps the
    /// focus itself: an open combo box's highlighted option. Assistive
    /// technology announces it while focus stays on the control (AccessKit's
    /// `active_descendant`, ARIA's `aria-activedescendant`). Unlike
    /// [`focused`](Self::focused) it never moves the tree's focus.
    pub active_descendant: bool,
    pub focusable: bool,
    /// The control owns a standard context menu.
    pub context_menu: bool,
    pub selected: bool,
    /// `None` = not checkable; tri-state goes through [`AccessState::mixed`], not a third value here.
    pub checked: Option<bool>,
    /// "Partially checked" / indeterminate, for tri-state checkboxes.
    pub mixed: bool,
    /// `None` = not expandable.
    pub expanded: Option<bool>,
    pub disabled: bool,
    pub read_only: bool,
    pub required: bool,
    pub invalid: bool,
    /// The element or its subtree.
    pub busy: bool,
    /// Traps focus.
    pub modal: bool,
    /// Hidden from view, and should be from the tree.
    pub hidden: bool,
    /// Its text wraps onto as many lines as it needs, rather than running on one.
    pub multiline: bool,
    /// When set, widgets must NOT place the secret in [`AccessNode::value`].
    pub protected: bool,
    /// A press that grants or confirms what the person decides (Allow, Delete, Send): a screen
    /// reader presses it, but it is never published where an agent reaches it, so that consent
    /// stays the person's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub consent: bool,
    /// What a text field asks for, so a browser or password manager can fill it in and a page can offer
    /// passkeys on it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autofill: Option<Autofill>,
}

/// What a text field asks for, in the terms browsers and password managers fill fields by (HTML's
/// `autocomplete` tokens).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub enum Autofill {
    /// The name the person signs in with; a page offers passkeys here too.
    Username,
    Email,
    /// The password the person signs in with.
    CurrentPassword,
    /// A password the person is choosing.
    NewPassword,
    /// A code sent to the person or shown by their authenticator.
    OneTimeCode,
    /// The person full name.
    Name,
    /// A telephone number.
    Tel,
}

impl AccessState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn focused(mut self, v: bool) -> Self {
        self.focused = v;
        self
    }
    /// Sets [`active_descendant`](Self::active_descendant).
    pub fn active_descendant(mut self, v: bool) -> Self {
        self.active_descendant = v;
        self
    }
    pub fn focusable(mut self, v: bool) -> Self {
        self.focusable = v;
        self
    }
    /// Advertise a standard context-menu action for this control.
    pub fn context_menu(mut self, v: bool) -> Self {
        self.context_menu = v;
        self
    }
    pub fn selected(mut self, v: bool) -> Self {
        self.selected = v;
        self
    }
    /// Sets [`checked`](Self::checked) to `Some(v)`.
    pub fn checked(mut self, v: bool) -> Self {
        self.checked = Some(v);
        self
    }
    /// Sets [`expanded`](Self::expanded) to `Some(v)`.
    pub fn expanded(mut self, v: bool) -> Self {
        self.expanded = Some(v);
        self
    }
    pub fn disabled(mut self, v: bool) -> Self {
        self.disabled = v;
        self
    }
    pub fn read_only(mut self, v: bool) -> Self {
        self.read_only = v;
        self
    }
    pub fn multiline(mut self, v: bool) -> Self {
        self.multiline = v;
        self
    }
    pub fn protected(mut self, v: bool) -> Self {
        self.protected = v;
        self
    }
    /// Sets [`consent`](Self::consent).
    pub fn consent(mut self, v: bool) -> Self {
        self.consent = v;
        self
    }
    /// Sets [`autofill`](Self::autofill).
    pub fn autofill(mut self, purpose: Option<Autofill>) -> Self {
        self.autofill = purpose;
        self
    }
    pub fn modal(mut self, v: bool) -> Self {
        self.modal = v;
        self
    }
    pub fn busy(mut self, v: bool) -> Self {
        self.busy = v;
        self
    }
}

/// Requested by an assistive technology or the built-in screen reader.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// A button press, a link follow, a menu-item invoke (ARIA/AT-SPI "click").
    Activate,
    Focus,
    ToggleCheck,
    Increment,
    Decrement,
    /// Tree item, combo box, disclosure.
    Expand,
    Collapse,
    /// Text field, spin button.
    SetValue(String),
    /// Extended-grapheme indices into the accessible `TextRun`, matching AccessKit's
    /// selectable-character model rather than Unicode scalars.
    SetSelection {
        /// Where the selection started.
        anchor: usize,
        /// Where it ends.
        focus: usize,
    },
    ScrollIntoView,
    ShowContextMenu,
}

/// Whether activating a control of `role` has a meaning of it, so an assistive technology is offered
/// the activation: the roles a person presses.
#[must_use]
pub fn activation_role(role: Role) -> bool {
    pressable_role(crate::accesskit_bridge::map_role(role))
}

/// Whether a click on a control of `role` is a thing to do: the roles that act when pressed
/// ([`activation_role`]), and the fields a click puts the keyboard in. A field is no button — what
/// the keyboard's own activation does there is typing — but a person, a screen reader or an agent
/// that clicks one lands in it, so the tree offers the click, and the window answers it where the
/// field is drawn, as it answers a person's pointer.
#[must_use]
pub fn clickable_role(role: Role) -> bool {
    matches!(role, Role::TextInput | Role::MultilineTextInput) || activation_role(role)
}

/// [`activation_role`] of a role as the exported tree names it: the same roles, read back from a
/// node a widget described ([`crate::accesskit_bridge::map_role`]).
///
/// A list box's option is one of them: a dropdown's open list is drawn, and its options are the
/// rows a press chooses, so a screen reader and an agent are offered them as controls. A combo
/// box is one too: the closed chooser is pressed to open the list, and what a person, a screen
/// reader or an agent presses by its name is the control itself, never the row it stands on.
#[must_use]
pub const fn pressable_role(role: crate::accesskit::Role) -> bool {
    matches!(
        role,
        crate::accesskit::Role::Button
            | crate::accesskit::Role::CheckBox
            | crate::accesskit::Role::RadioButton
            | crate::accesskit::Role::Switch
            | crate::accesskit::Role::Tab
            | crate::accesskit::Role::MenuItem
            | crate::accesskit::Role::ListItem
            | crate::accesskit::Role::TreeItem
            | crate::accesskit::Role::ListBoxOption
            | crate::accesskit::Role::ComboBox
            | crate::accesskit::Role::Link
    )
}

/// A change to the person's accessibility preferences that a control asked for, such as the sign-in
/// screen's larger-text or high-contrast toggle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AccessibilityRequest {
    /// Multiply text by this factor (1.0 is the default size).
    TextScale(f32),
    HighContrast(bool),
    ScreenReader(bool),
}

/// How urgently a [live region](AccessNode::live) narrates its update *without moving focus* — a toast
/// appearing, a status line changing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum Politeness {
    /// Wait for a natural pause before speaking.
    Polite,
    /// Speak at once, interrupting any in-flight narration.
    Assertive,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
const fn not(value: &bool) -> bool {
    !*value
}

/// The per-widget *local* accessibility semantics returned by
/// [`Widget::accessibility`](crate::widget::Widget::accessibility);
/// `name`/`description` must already be **FTL-resolved** strings (via
/// [`widget_text`](crate::i18n::widget_text)), not translation keys, since
/// AccessKit/AT-SPI consume final text.
#[must_use]
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct AccessNode {
    pub role: Role,
    /// Stable identity of a retained actionable widget within its semantic parent.
    pub semantic_key: Option<String>,
    /// Opaque stable identity used to route actions on a synthetic child back to the widget that
    /// produced it.
    pub action_target: Option<String>,
    /// The primary label a screen reader announces.
    pub name: Option<String>,
    /// The row's own title, the line its [`name`](Self::name) is, kept
    /// apart from everything said after it: a list row is named by the line it
    /// is titled with, and its secondary line is said as its description. A
    /// person, a voice control or a test looking for a row by that line finds
    /// it whatever the rest says. `None` for anything that is not a row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `name` is a fallback the widget found for itself (the value it shows) rather than words given
    /// for it.
    #[serde(default, skip_serializing_if = "not")]
    pub name_found: bool,
    pub description: Option<String>,
    /// What the field shows where its text goes while it holds nothing: the hint a person reads
    /// there, never its value. A screen reader says it as a placeholder, apart from the value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// Never populated for [`protected`](AccessState::protected) elements.
    pub value: Option<String>,
    /// How many UTF-16 code units a [`protected`](AccessState::protected)
    /// value has, which is what the characters a person typed into it
    /// measure in a page field. A host that shows the interface as
    /// HTML keeps the person's text in that field and never receives the
    /// characters back, so this is how it learns the app cleared or replaced
    /// them and its field must let them go too. A masked field shows one
    /// dot per character, so the count of them is already on screen.
    pub value_length: Option<usize>,
    /// Direction-preserving UTF-8 byte endpoints for editable text. The
    /// AccessKit bridge converts these to grapheme indices in a `TextRun`.
    pub text_selection: Option<AccessibleTextSelection>,
    pub state: AccessState,
    /// The `App` watches its spoken text each frame and announces changes at the given politeness
    /// *without* moving focus.
    pub live: Option<Politeness>,
    /// Total items in the owning collection, pairs with
    /// [`pos_in_set`](Self::pos_in_set) to let the reader say "2 of 4".
    pub set_size: Option<usize>,
    pub pos_in_set: Option<usize>,
    pub level: Option<usize>,
    /// Stable identity of THIS node within its parent's
    /// [`children`](Self::children) list, for nodes that are **synthetic** (no
    /// backing [`Widget`](crate::widget::Widget)).
    ///
    /// The export layer derives a synthetic node's assistive-technology id by
    /// chaining these keys from the owning widget downwards, so an AT that
    /// has a reference to "the clip named `intro`" keeps pointing at that
    /// clip across repaints — and the same key path is what comes back on
    /// [`Widget::perform_action`](crate::widget::Widget::perform_action)
    /// when the AT operates the node.
    ///
    /// `None` (the default) means "key me by my ordinal position among my
    /// siblings". That is the right choice for **position-addressed**
    /// structures — a table's rows and cells, where "row 3" is the identity the
    /// user means even after a re-sort. Set an explicit key for
    /// **identity-addressed** structures — a clip on a timeline, a layer, a
    /// note — whose position moves but which stay the same object; use
    /// [`with_hashed_key`](Self::with_hashed_key) to derive one from a string
    /// id.
    ///
    /// Do not mix keyed and unkeyed siblings in one list: an explicit key of
    /// `3` and an ordinal of `3` are indistinguishable downstream.
    pub key: Option<u64>,
    /// Absolute logical-pixel bounds for a synthetic node. Retained widgets
    /// receive their bounds from [`Widget::get_rect`](crate::widget::Widget::get_rect);
    /// virtual rows and cells use this field because they have no widget of
    /// their own. The AccessKit bridge applies the window scale factor.
    pub bounds: Option<AccessBounds>,
    /// Accessible children with no backing [`Widget`](crate::widget::Widget) of their own — a table's
    /// rows and cells, a virtualized list's items.
    pub children: Vec<AccessNode>,
    /// Whether [`name`](Self::name) is the app fixed, localized copy (a
    /// button's label, a heading), the same for everyone, rather than
    /// something a person or a resource put there. Unset means content: a
    /// feedback report hides it until the reporter shows it.
    #[serde(skip)]
    pub interface_name: bool,
    /// What kind of thing this is in the app words, where its role
    /// says too little ("Message" for a chat row that is a list item), in
    /// the reader's language. Always the app copy, never content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_description: Option<String>,
    /// The item of its app's collection this node shows: a note's block id, a task's issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// What this control does, as a stable identity: the record kind it acts on and the operation
    /// (`so.tilo.notes.Notebook` and `new_note`, a field's `title` for a control that edits one),
    /// written as [`tilo_action_types::ActionAddress`] writes an address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// The one call a press of this control makes, where the host that laid its view out says:
    /// the [`action`](Self::action) on the arguments the view gives it, as
    /// `tilo_actions::remote::press_call` hashes them. A web page writes it on the control, and
    /// the press a person signs there is for that call alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub press: Option<String>,
    /// The files of the workspace this control can be dragged out of the window with, by the key
    /// [`crate::carry_out::Offers::offer`] gave them: a page makes its element draggable onto the
    /// computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carries_out: Option<String>,
    /// The glyph a node with no widget of its own shows before its words (a menu row's icon), so
    /// a page draws the row the app draws. A picture, not something read: its name says it.
    #[serde(skip)]
    pub icon: Option<crate::icons::Icon>,
    /// What a node with no widget of its own draws, where that differs from what it is called and
    /// what it says: a menu row's label as shown (an ask-first row's ends in "…"), what stands at
    /// its trailing edge (its shortcut), whether it keeps a leading column and whether it is drawn
    /// as a danger. A page draws this and gives the name and description to assistive technology
    /// alone, as the app does.
    #[serde(skip)]
    pub drawn: Option<Drawn>,
    /// What a document row draws. A host must not infer formatting from
    /// the localized words a screen reader speaks.
    #[serde(skip)]
    pub block_face: Option<BlockFace>,
    /// For numeric range controls (sliders, gauges): `[min, max, step, value]`.
    #[serde(skip)]
    pub numeric_range: Option<[f64; 4]>,
}

/// The presentation of a document row, supplied by the editor along with
/// its text. The editor computes ordinals across the whole list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockFace {
    Heading(u8),
    Numbered {
        ordinal: u32,
        depth: u8,
    },
    Bullet,
    Quote,
    Callout,
    Code {
        language: Option<std::sync::Arc<str>>,
        continued: bool,
    },
    Divider,
    /// A read-only text child. Each run ends at a UTF-8 boundary in its value.
    Inline(std::sync::Arc<Vec<InlineRun>>),
}

/// One part of a paragraph with a consistent appearance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineRun {
    pub end: usize,
    pub styles: Vec<InlineStyle>,
    pub link: Option<InlineLink>,
}

/// A browser address or a control the editor itself handles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineLink {
    Web(std::sync::Arc<str>),
    Action(std::sync::Arc<str>),
}

/// Formatting of a read-only document's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineStyle {
    Bold,
    Italic,
    Code,
    Underline,
    Strike,
    Subscript,
    Superscript,
}

/// What a row draws ([`AccessNode::drawn`]) beside its glyph, check and chevron, which its node
/// already says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    /// Its label as shown.
    pub label: String,
    /// What stands at its trailing edge.
    pub trailing: Option<String>,
    /// It keeps a leading column for its glyph or check, empty when it has neither, because a
    /// row beside it has one: the labels of one menu start at one edge.
    pub gutter: bool,
    /// It is drawn in the theme's danger ink: it destroys what it acts on.
    pub danger: bool,
}

/// A widget's [`AccessNode`] with its synthetic children shared rather than owned, from
/// [`Widget::accessibility_shared`](crate::widget::Widget::accessibility_shared).
#[derive(Clone, Debug, PartialEq)]
pub struct SharedAccessNode {
    /// The widget's node. Its own `children` are empty: they are in [`Self::children`].
    pub node: AccessNode,
    pub children: Vec<std::sync::Arc<AccessNode>>,
}

impl SharedAccessNode {
    /// The node as [`Widget::accessibility`](crate::widget::Widget::accessibility) answers it, the
    /// children copied out where something else still has them.
    pub fn into_owned(self) -> AccessNode {
        let Self { mut node, children } = self;
        node.children
            .extend(children.into_iter().map(std::sync::Arc::unwrap_or_clone));
        node
    }
}

impl AccessNode {
    /// This node and every node under it, in tree order.
    #[must_use]
    pub fn nodes(&self) -> Vec<&Self> {
        let mut out = Vec::new();
        let mut next = vec![self];
        while let Some(node) = next.pop() {
            out.push(node);
            next.extend(node.children.iter().rev());
        }
        out
    }

    pub fn new(role: Role) -> Self {
        Self {
            role,
            semantic_key: None,
            action_target: None,
            name: None,
            title: None,
            name_found: false,
            description: None,
            placeholder: None,
            value: None,
            value_length: None,
            text_selection: None,
            state: AccessState::default(),
            live: None,
            set_size: None,
            pos_in_set: None,
            level: None,
            key: None,
            bounds: None,
            children: Vec::new(),
            interface_name: false,
            role_description: None,
            item: None,
            action: None,
            press: None,
            carries_out: None,
            icon: None,
            drawn: None,
            block_face: None,
            numeric_range: None,
        }
    }

    /// Set numeric range bounds `[min, max, step, value]` for range controls such as sliders.
    pub fn with_numeric_range(mut self, min: f64, max: f64, step: f64, value: f64) -> Self {
        self.numeric_range = Some([min, max, step, value]);
        self
    }

    /// Show `icon` before its words ([`Self::icon`]).
    pub fn with_icon(mut self, icon: Option<crate::icons::Icon>) -> Self {
        self.icon = icon;
        self
    }

    /// Say this control can be dragged out of the window with the files offered under `key`
    /// ([`Self::carries_out`]).
    pub fn with_carries_out(mut self, key: impl Into<String>) -> Self {
        self.carries_out = Some(key.into()).filter(|key| !key.is_empty());
        self
    }

    /// Say what this control does ([`Self::action`]): the identity of the app action it runs, or of the
    /// field it edits, in the language of ids.
    pub fn with_action(mut self, action: impl Into<String>) -> Self {
        self.action = Some(action.into()).filter(|action| !action.is_empty());
        self
    }

    /// Say the one call a press of this control makes ([`Self::press`]): on the node itself, and
    /// on each part of it a press reaches (a row's box), since any press of the control makes
    /// that call or none.
    pub fn with_press(mut self, press: Option<String>) -> Self {
        fn pressing(node: &mut AccessNode, press: &str) {
            for part in &mut node.children {
                if part.action_target.is_some() && part.press.is_none() {
                    part.press = Some(press.to_owned());
                }
                pressing(part, press);
            }
        }
        let Some(press) = press else {
            return self;
        };
        pressing(&mut self, &press);
        self.press = Some(press);
        self
    }

    /// Say what this control does on the part of itself a press reaches: the child at `part`,
    /// which the widget describes as the button its own action is drawn as (an empty state's
    /// action), when that child is a button with nothing of its own to do, and on the node itself
    /// otherwise.
    ///
    /// A control that holds a button of its own is pressed at that button: a person points at it,
    /// a screen reader activates it and an agent presses it by its box. The node around it stands
    /// for the whole control and is no press target itself, so a press at the middle of it answers
    /// nothing, and the action said there would name a control no one can operate.
    pub fn with_action_on_child(mut self, part: usize, action: impl Into<String>) -> Self {
        let action = Some(action.into()).filter(|action| !action.is_empty());
        let pressed = self.action.is_none()
            && self.action_target.is_none()
            && self.children.get(part).is_some_and(|child| {
                child.role == Role::Button
                    && child.action_target.is_some()
                    && child.action.is_none()
            });
        if pressed {
            self.children[part].action = action;
        } else {
            self.action = action;
        }
        self
    }
}

/// What a control the view answers itself says it does, before its key: the identity ends at the
/// key, as an action-bound control's ends at its action.
pub const VIEW_CONTROL: &str = "tilo.view";

/// What the part `part` of a control that does `identity` says it does: a row of a list, a
/// choice of a strip, which its owner draws and answers the press of. The part's key stands where
/// the control's own key does, so every part is its own and keeps its address across a rebuild
/// and in every language: after a control the view answers itself, the part's key follows the
/// control's (`tilo.view` and `list/row`); for a control that runs an action, it stands before
/// the action, which stays the identity's end.
#[must_use]
pub fn part_identity(identity: &str, part: &str) -> String {
    let sep = tilo_action_types::KEY_SEP;
    if part.is_empty() {
        return identity.to_owned();
    }
    if identity
        .strip_prefix(VIEW_CONTROL)
        .is_some_and(|rest| rest.starts_with(sep))
    {
        return format!("{identity}/{part}");
    }
    match identity.rsplit_once(sep) {
        Some((head, action)) => format!("{head}{sep}{part}{sep}{action}"),
        None => format!("{identity}{sep}{part}"),
    }
}

/// Whether a node of `role` is a control a person presses or edits, rather than words, a picture
/// or what holds them.
#[must_use]
pub fn is_control(role: Role) -> bool {
    matches!(
        role,
        Role::Button
            | Role::ToggleButton
            | Role::Checkbox
            | Role::RadioButton
            | Role::Switch
            | Role::Slider
            | Role::SpinButton
            | Role::ComboBox
            | Role::TextInput
            | Role::MultilineTextInput
            | Role::Link
            | Role::Tab
            | Role::MenuItem
            | Role::ListBoxOption
    )
}

/// Whether a node of `role` is a part a control's owner answers the press of by its key: a row
/// of a list or a tree, a choice of a strip or a tab bar.
fn is_keyed_part(role: Role) -> bool {
    matches!(
        role,
        Role::ListItem
            | Role::TreeItem
            | Role::ListBoxOption
            | Role::Row
            | Role::Tab
            | Role::ToggleButton
            | Role::RadioButton
    )
}

impl AccessNode {
    /// Say on each part of this control that its owner answers the press of by key (a row of a
    /// list, a choice of a strip) and that says nothing of its own what it does, as the control's
    /// identity `identity` with the part's key ([`part_identity`]).
    pub fn with_parts_identified(mut self, identity: &str) -> Self {
        fn visit(node: &mut AccessNode, identity: &str) {
            for part in &mut node.children {
                if part.action.is_none()
                    && is_keyed_part(part.role)
                    && let Some(key) = part.semantic_key.as_deref()
                {
                    part.action = Some(part_identity(identity, key));
                }
                visit(part, identity);
            }
        }
        visit(&mut self, identity);
        self
    }
}

/// Whether the targets `one` and `other` name the same resource: the same name, a published
/// address and the id inside it (`tl:<app>:<id>` and `<id>`), or a row's target, which names the
/// item it presents by its key (`key:<id>`, or `key:<widget>~<widget>/<id>` where the list chains
/// its own key over the item's).
///
/// A node that presents an item, runs an action on one, or is itself that item names it one of
/// these ways; a caller that knows the resource it means finds it by this rule.
#[must_use]
pub fn names_one_resource(one: &str, other: &str) -> bool {
    if one == other {
        return true;
    }
    let (carried, named) = (inside_address(one), inside_address(other));
    if carried == named {
        return true;
    }
    // A list row's key is the item it presents, bare, or chained under the list's own key with
    // `~` and the row's key before the item.
    let key = carried.strip_prefix("key:").unwrap_or(carried);
    if key == named {
        return true;
    }
    let row = key.split_once('~').map_or(key, |(_, after)| after);
    if row == named {
        return true;
    }
    let item = row.split_once('/').map_or(row, |(_, item)| item);
    item == named
}

/// `name` without the app a published address carries (`tl:<app>:<id>` is `<id>`); a name that is
/// no published address is itself.
#[must_use]
pub fn inside_address(name: &str) -> &str {
    name.strip_prefix("tl:")
        .and_then(|rest| rest.split_once(':'))
        .filter(|(app, id)| !app.is_empty() && !id.is_empty())
        .map_or(name, |(_, id)| id)
}

impl AccessNode {
    /// Say which item of its collection this node shows ([`Self::item`]).
    pub fn with_item(mut self, item: impl Into<String>) -> Self {
        self.item = Some(item.into()).filter(|item| !item.is_empty());
        self
    }

    /// Mark the name as the app fixed, localized copy ([`Self::interface_name`]).
    pub fn with_interface_name(mut self, interface: bool) -> Self {
        self.interface_name = interface;
        self
    }

    /// Say what kind of thing this is in the app words ([`Self::role_description`]).
    pub fn with_role_description(mut self, kind: impl Into<String>) -> Self {
        self.role_description = Some(kind.into()).filter(|kind| !kind.trim().is_empty());
        self
    }

    pub fn with_semantic_key(mut self, key: impl Into<String>) -> Self {
        self.semantic_key = Some(key.into());
        self
    }

    /// Whether this node's id stays the same control across a rebuild: it has a semantic key of its
    /// own, or the key it hashed, rather than its place among its siblings.
    pub fn is_keyed(&self) -> bool {
        self.semantic_key.is_some() || self.key.is_some()
    }

    /// Attach an opaque, widget-local target for actions on this synthetic node.
    pub fn with_action_target(self, target: impl Into<String>) -> Self {
        self.with_owned_action_target(target.into())
    }

    fn with_owned_action_target(mut self, target: String) -> Self {
        // An actionable synthetic node necessarily needs stable identity for
        // agents and AT to hold across frames. Derive the existing compact key
        // from the same opaque target so authors cannot accidentally provide
        // routability without durability.
        self.key = Some(hash_key(&target));
        self.semantic_key = Some(target.clone());
        self.action_target = Some(target);
        self
    }

    /// Route every keyed actionable descendant through its existing
    /// [`Widget::perform_action`](crate::widget::Widget::perform_action) implementation.
    pub fn with_keyed_action_routes(mut self, namespace: &str) -> Self {
        fn actionable(role: Role) -> bool {
            matches!(
                role,
                Role::Button
                    | Role::ToggleButton
                    | Role::Checkbox
                    | Role::RadioButton
                    | Role::Switch
                    | Role::ComboBox
                    | Role::Slider
                    | Role::SpinButton
                    | Role::TextInput
                    | Role::MultilineTextInput
                    | Role::ListBoxOption
            )
        }

        fn visit(node: &mut AccessNode, namespace: &str, parent: &[u64]) {
            let mut path = parent.to_vec();
            if let Some(key) = node.key {
                path.push(key);
            }
            if (actionable(node.role) || node.state.context_menu)
                && node.action_target.is_none()
                && !path.is_empty()
            {
                let encoded = path
                    .iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join("/");
                let target = format!("tilo.key-action:{namespace}:{encoded}");
                node.semantic_key = Some(target.clone());
                node.action_target = Some(target);
            }
            for child in &mut node.children {
                visit(child, namespace, &path);
            }
        }

        visit(&mut self, namespace, &[]);
        self
    }

    /// Name the node with words a view gives it, replacing a name its widget found for itself
    /// ([`Self::with_found_name`]): the name is no longer a fallback ([`Self::name_found`]) for
    /// a parent's words to say over.
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self.name_found = false;
        self
    }

    /// The title the node's [`name`](Self::name) starts with, kept apart for
    /// anything looking the node up by the line it is titled with.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into()).filter(|title| !title.is_empty());
        self
    }

    /// Whether the node answers to `name`: it is named it, or it is a row
    /// titled it — the one test every row lookup shares.
    pub fn answers_to(&self, name: &str) -> bool {
        self.name.as_deref() == Some(name) || self.title.as_deref() == Some(name)
    }

    /// The line the node is titled with when it is a row, else the name it is
    /// known by.
    pub fn shown_name(&self) -> Option<&str> {
        self.title.as_deref().or(self.name.as_deref())
    }

    /// [`Self::with_name`] for a name that may be empty, when an empty label should collapse to
    /// `None`.
    pub fn with_optional_name(mut self, name: Option<String>) -> Self {
        self.name = name;
        self.name_found = false;
        self
    }

    /// [`Self::with_name`] for a name the widget found for itself, the value it shows: a parent that
    /// has the control's words says its ([`Self::name_found`]).
    pub fn with_found_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self.name_found = true;
        self
    }

    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The hint the field shows where its text goes while it holds nothing
    /// ([`Self::placeholder`]): what a person reads there, said as the placeholder it is, never as
    /// the field's value or its instructions.
    pub fn with_placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into()).filter(|placeholder| !placeholder.is_empty());
        self
    }

    /// Set or drop the description, for a node whose default one would only
    /// repeat what its name already says.
    pub fn with_optional_description(mut self, description: Option<String>) -> Self {
        self.description = description;
        self
    }

    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn with_optional_value(mut self, value: Option<String>) -> Self {
        self.value = value;
        self
    }

    /// Publish the length of a [`protected`](AccessState::protected) value without its characters (see
    /// [`Self::value_length`]).
    pub fn with_value_length(mut self, value_length: usize) -> Self {
        self.value_length = Some(value_length);
        self
    }

    /// Publish an editable caret (`anchor == focus`) or selection. Endpoints
    /// are UTF-8 bytes and are clamped to extended grapheme boundaries by the
    /// bridge, matching the toolkit editing contract.
    pub fn with_text_selection(mut self, anchor: usize, focus: usize) -> Self {
        self.text_selection = Some(AccessibleTextSelection { anchor, focus });
        self
    }

    pub fn with_state(mut self, state: AccessState) -> Self {
        self.state = state;
        self
    }

    pub fn with_live(mut self, politeness: Politeness) -> Self {
        self.live = Some(politeness);
        self
    }

    /// `pos_in_set` is 1-based within a total of `set_size`. Read out as "N of M".
    pub fn with_position(mut self, pos_in_set: usize, set_size: usize) -> Self {
        self.pos_in_set = Some(pos_in_set);
        self.set_size = Some(set_size);
        self
    }

    pub fn with_level(mut self, level: usize) -> Self {
        self.level = Some(level);
        self
    }

    /// Set this node's stable [`key`](Self::key) within its sibling list.
    ///
    /// Use this for a synthetic node whose *identity* outlives its *position* —
    /// a clip that can be dragged along a track, a layer that can be
    /// reordered. The key must be unique among the node's siblings and stable
    /// for as long as the element it describes exists.
    pub fn with_key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    /// Set this node's stable [`key`](Self::key) by hashing any hashable value
    /// — the ergonomic form of [`with_key`](Self::with_key) for elements
    /// identified by a string (`clip.id`), a tuple (`(track, clip)`), or a
    /// UUID.
    ///
    /// ```
    /// # use tilo_ui_base::a11y::{AccessNode, Role};
    /// let clip = AccessNode::new(Role::ListItem).with_hashed_key("clip-intro");
    /// assert_eq!(clip.key, Some(tilo_ui_base::a11y::hash_key(&"clip-intro")));
    /// ```
    pub fn with_hashed_key(mut self, key: impl std::hash::Hash) -> Self {
        self.key = Some(hash_key(&key));
        self
    }

    /// Attach absolute logical-pixel geometry to a synthetic semantic node.
    pub fn with_bounds(mut self, bounds: Rect) -> Self {
        self.bounds = Some(bounds.into());
        self
    }

    /// Attach synthetic [`children`](Self::children) — accessible elements with no backing widget (a
    /// table's rows/cells).
    pub fn with_children(mut self, children: Vec<AccessNode>) -> Self {
        self.children = children;
        self
    }
}

/// Hash any hashable value into the `u64` key space used by
/// [`AccessNode::key`].
///
/// This is the *inverse-less* half of the key contract: a widget hashes its
/// element ids on the way out, and compares an incoming key path element back
/// against `hash_key(&id)` on the way in (see
/// [`Widget::perform_action`](crate::widget::Widget::perform_action)).
/// The hash is a plain FNV-1a with a fixed basis, so it is deterministic within
/// and across processes — unlike [`std::collections::hash_map::RandomState`],
/// which would hand an assistive technology a different id every launch.
pub fn hash_key(value: &impl std::hash::Hash) -> u64 {
    let mut h = fnv::FnvHasher::default();
    std::hash::Hash::hash(value, &mut h);
    std::hash::Hasher::finish(&h)
}

/// The role `role` as semantic declarations name it (`button`, `list_item`): the words an
/// outline, an inspection and a resource's semantic tree all describe it by.
#[must_use]
pub fn role_name(role: Role) -> &'static str {
    match role {
        Role::Window => "window",
        Role::Dialog => "dialog",
        Role::Group => "group",
        Role::Generic => "generic",
        Role::Toolbar => "toolbar",
        Role::TabBar => "tab_bar",
        Role::Tab => "tab",
        Role::TabPanel => "tab_panel",
        Role::List => "list",
        Role::ListItem => "list_item",
        Role::Table => "table",
        Role::Row => "row",
        Role::Cell => "cell",
        Role::Tree => "tree",
        Role::TreeItem => "tree_item",
        Role::Menu => "menu",
        Role::MenuItem => "menu_item",
        Role::ListBox => "list_box",
        Role::ListBoxOption => "list_box_option",
        Role::Button => "button",
        Role::ToggleButton => "toggle_button",
        Role::Checkbox => "checkbox",
        Role::RadioButton => "radio_button",
        Role::Switch => "switch",
        Role::Slider => "slider",
        Role::Separator => "separator",
        Role::SpinButton => "spin_button",
        Role::ComboBox => "combo_box",
        Role::TextInput => "text_input",
        Role::MultilineTextInput => "multiline_text_input",
        Role::Link => "link",
        Role::ProgressBar => "progress_bar",
        Role::Spinner => "spinner",
        Role::Tooltip => "tooltip",
        Role::Image => "image",
        Role::Label => "label",
        Role::StaticText => "static_text",
        Role::Heading { .. } => "heading",
        Role::Paragraph => "paragraph",
        Role::Document => "document",
        Role::Terminal => "terminal",
        Role::Canvas => "canvas",
        Role::Unknown => "unknown",
    }
}

/// Every name, value and description `root` and its descendants expose to assistive technology,
/// depth first: a row's secondary line is said as its description, after the name it does not
/// change.
pub fn texts(root: &dyn crate::widget::Widget) -> Vec<String> {
    fn node(access: &AccessNode, out: &mut Vec<String>) {
        out.extend(access.name.clone());
        out.extend(access.value.clone());
        out.extend(access.description.clone());
        for child in &access.children {
            node(child, out);
        }
    }
    fn visit(widget: &dyn crate::widget::Widget, out: &mut Vec<String>) {
        if let Some(access) = widget.accessibility() {
            node(&access, out);
        }
        widget.for_each_child(&mut |child| visit(child, out));
    }
    let mut out = Vec::new();
    visit(root, &mut out);
    out
}

/// Serializable absolute logical-pixel geometry for a synthetic [`AccessNode`].
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct AccessBounds {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl AccessBounds {
    #[must_use]
    pub fn to_rect(self) -> Rect {
        Rect::new(self.x0, self.y0, self.x1, self.y1)
    }
}

impl From<Rect> for AccessBounds {
    fn from(value: Rect) -> Self {
        Self {
            x0: value.x0,
            y0: value.y0,
            x1: value.x1,
            y1: value.y1,
        }
    }
}

/// Where a synthetic node (one of `owner`'s accessibility children, at `path` below its node) is drawn:
/// its bounds, else the rect the owner reports for it.
pub fn synthetic_bounds(
    access: &AccessNode,
    owner: &dyn crate::widget::Widget,
    path: &[usize],
) -> Option<AccessBounds> {
    access.bounds.or_else(|| {
        owner
            .synthetic_accessibility_rect(path)
            .filter(|rect| rect.width() > 0.0 || rect.height() > 0.0)
            .map(Into::into)
    })
}

/// `owner`'s accessibility node with every synthetic descendant's
/// geometry filled in by [`synthetic_bounds`], as the native accessibility
/// tree reads it: a node exported without bounds would otherwise be placed
/// over its owner's whole rect, and a pointer sent to its centre would miss.
pub fn with_synthetic_bounds(
    mut access: AccessNode,
    owner: &dyn crate::widget::Widget,
) -> AccessNode {
    fn fill(node: &mut AccessNode, owner: &dyn crate::widget::Widget, path: &mut Vec<usize>) {
        for (index, child) in node.children.iter_mut().enumerate() {
            path.push(index);
            child.bounds = synthetic_bounds(child, owner, path);
            fill(child, owner, path);
            path.pop();
        }
    }
    fill(&mut access, owner, &mut Vec::new());
    access
}

/// Whether layout gave `widget` a place with an area on the window: one it never placed (a
/// list's row it did not lay out) reads as a box at the origin.
pub fn is_placed(widget: &dyn crate::widget::Widget) -> bool {
    widget.get_rect().area() > 0.0
}

/// `node` and everything under it as published by a widget nothing laid out ([`is_placed`]): no
/// bounds anywhere, so nothing in it is a place to press.
pub fn unplace(node: &mut AccessNode) {
    node.bounds = None;
    node.children.iter_mut().for_each(unplace);
}

/// Editable-text selection in the widget's native UTF-8 document space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AccessibleTextSelection {
    pub anchor: usize,
    pub focus: usize,
}

/// Stored in the per-user settings CRDT and mirrored into spawned sandboxes
/// via `TILO_A11Y_*` env vars. Defaults are all-off so existing single-user
/// setups are unaffected until a user opts in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub struct A11ySettings {
    /// Use a high-contrast theme track (see [`Theme::high_contrast`]).
    pub high_contrast: bool,
    /// Animations jump to their end state instead of easing.
    pub reduce_motion: bool,
    /// Lets apps/shell enable extra narration hooks and keep idle frames flowing for live regions.
    pub screen_reader: bool,
}

/// WCAG 2.1 luminance and contrast live in [`crate::color`]; re-exported
/// here, where accessibility code has always found them.
pub use crate::color::{contrast_ratio, relative_luminance};

/// The node `widget` states, and what a row of one is called: its, or the first node a widget it wraps
/// names itself with.
pub fn stated_node(widget: &dyn crate::widget::Widget) -> Option<AccessNode> {
    if let Some(node) = widget.accessibility()
        && node.name.is_some()
    {
        return Some(node);
    }
    widget
        .children()
        .into_iter()
        .find_map(|child| stated_node(child))
}

/// The widget that states `widget`'s row ([`stated_node`]), to act on: the one whose node an owner
/// publishing the row hands over, so the one an action on that node reaches.
pub fn stated_widget_mut(
    widget: &mut dyn crate::widget::Widget,
) -> Option<&mut dyn crate::widget::Widget> {
    if widget
        .accessibility()
        .is_some_and(|node| node.name.is_some())
    {
        return Some(widget);
    }
    for child in widget.children_mut() {
        if let Some(stated) = stated_widget_mut(child) {
            return Some(stated);
        }
    }
    None
}

/// What `widget` holds besides the node it states ([`stated_node`]), each part as it publishes
/// itself, placed where it is drawn: a row made of several views (a person's row and the picture
/// of their screen under it) is read whole, not as its first named part alone. A widget that
/// states its own node reads what it holds of its own: a list row's part under its text.
pub fn beside_stated(widget: &dyn crate::widget::Widget) -> Vec<AccessNode> {
    /// `widget` and what it holds as the nodes they publish.
    fn published(widget: &dyn crate::widget::Widget) -> Vec<AccessNode> {
        if widget.accessibility_hidden() {
            return Vec::new();
        }
        let below: Vec<AccessNode> = widget.children().into_iter().flat_map(published).collect();
        let Some(node) = widget.accessibility() else {
            return below;
        };
        let mut node = with_synthetic_bounds(node, widget);
        if node.bounds.is_none() && is_placed(widget) {
            node.bounds = Some(widget.get_rect().into());
        }
        node.children.extend(below);
        vec![node]
    }
    if widget
        .accessibility()
        .is_some_and(|node| node.name.is_some())
    {
        return widget.children().into_iter().flat_map(published).collect();
    }
    let mut beside = Vec::new();
    let mut stated = false;
    for child in widget.children() {
        if stated {
            beside.extend(published(child));
        } else if stated_node(child).is_some() {
            stated = true;
            beside.extend(beside_stated(child));
        }
    }
    beside
}

#[cfg(test)]
mod tests {
    use super::*;
    use vello::peniko::Color;

    /// A list the view answers itself says each of its rows apart by the row's key, after the
    /// list's own; a list bound to an action keeps the action at the end and the row before it;
    /// a row that says what it does itself, and a node that is no part, keep what they say.
    #[test]
    fn each_part_of_an_identified_control_says_its_own_key() {
        let sep = tilo_action_types::KEY_SEP;
        let row = |key: &str| AccessNode::new(Role::ListItem).with_action_target(key.to_owned());
        let list = AccessNode::new(Role::ListBox).with_children(vec![
            row("key:a"),
            row("key:b"),
            row("key:c").with_action("own"),
            AccessNode::new(Role::Button).with_action_target("delete"),
        ]);
        let viewed = list
            .clone()
            .with_parts_identified(&format!("{VIEW_CONTROL}{sep}v1.2"));
        let said: Vec<Option<&str>> = viewed
            .children
            .iter()
            .map(|part| part.action.as_deref())
            .collect();
        let (a, b) = (
            format!("{VIEW_CONTROL}{sep}v1.2/key:a"),
            format!("{VIEW_CONTROL}{sep}v1.2/key:b"),
        );
        assert_eq!(
            said,
            [Some(a.as_str()), Some(b.as_str()), Some("own"), None]
        );
        let bound = list.with_parts_identified(&format!("tl:tasks:list{sep}open"));
        assert_eq!(
            bound.children[0].action.as_deref(),
            Some(format!("tl:tasks:list{sep}key:a{sep}open").as_str())
        );
    }

    tilo_test_env::scenario! {
        fn access_values_build_as_declared_and_contrast_follows_wcag;

        phase access_state_and_settings_default_clear_and_builders_set_only_their_field;
        {
            let s = AccessState::default();
            for (field, set) in [
                ("focused", s.focused),
                ("focusable", s.focusable),
                ("selected", s.selected),
                ("disabled", s.disabled),
                ("read_only", s.read_only),
                ("protected", s.protected),
                ("multiline", s.multiline),
            ] {
                assert!(!set, "default {field} is clear");
            }
            assert_eq!(s.checked, None);
            assert_eq!(s.expanded, None);
            assert_eq!(s, AccessState::new());

            let s = AccessState::new()
                .focusable(true)
                .focused(true)
                .checked(true)
                .disabled(true);
            assert!(s.focusable);
            assert!(s.focused);
            assert_eq!(s.checked, Some(true));
            assert!(s.disabled);
            assert_eq!(s.expanded, None);
            assert!(!s.read_only);
            assert_eq!(
                AccessState::new().checked(false).checked,
                Some(false),
                "checked(false) is Some(false), not None"
            );
            assert_eq!(AccessState::new().expanded(false).expanded, Some(false));

            let s = A11ySettings::default();
            assert!(!s.high_contrast);
            assert!(!s.reduce_motion);
            assert!(!s.screen_reader);
            let s = A11ySettings {
                high_contrast: true,
                reduce_motion: false,
                screen_reader: true,
            };
            let json = serde_json::to_string(&s).unwrap();
            let back: A11ySettings = serde_json::from_str(&json).unwrap();
            assert_eq!(s, back);
        }

        phase access_node_builders_compose_text_live_position_and_level;
        {
            let n = AccessNode::new(Role::Button);
            assert_eq!(n.role, Role::Button);
            assert_eq!(n.name, None);
            assert_eq!(n.description, None);
            assert_eq!(n.value, None);
            assert_eq!(n.state, AccessState::default());

            let n = AccessNode::new(Role::Slider)
                .with_name("Volume")
                .with_description("Output volume")
                .with_value("50%")
                .with_state(AccessState::new().focusable(true).focused(true));
            assert_eq!(n.role, Role::Slider);
            assert_eq!(n.name.as_deref(), Some("Volume"));
            assert_eq!(n.description.as_deref(), Some("Output volume"));
            assert_eq!(n.value.as_deref(), Some("50%"));
            assert!(n.state.focusable && n.state.focused);

            let bare = AccessNode::new(Role::Group);
            assert_eq!(bare.live, None);
            assert_eq!(bare.set_size, None);
            assert_eq!(bare.pos_in_set, None);
            assert_eq!(bare.level, None);
            let live = AccessNode::new(Role::Group).with_live(Politeness::Assertive);
            assert_eq!(live.live, Some(Politeness::Assertive));
            let item = AccessNode::new(Role::Tab).with_position(2, 4);
            assert_eq!(item.pos_in_set, Some(2));
            assert_eq!(item.set_size, Some(4));
            let row = AccessNode::new(Role::TreeItem).with_level(3);
            assert_eq!(row.level, Some(3));

            let named = AccessNode::new(Role::StaticText).with_optional_name(Some("Hi".into()));
            assert_eq!(named.name.as_deref(), Some("Hi"));
            let anon = AccessNode::new(Role::Image).with_optional_name(None);
            assert_eq!(anon.name, None);
            let masked = AccessNode::new(Role::TextInput).with_optional_value(None);
            assert_eq!(masked.value, None);

            // A name a view gives a node replaces one its widget found for itself: the node no
            // longer says its name is a fallback, so a parent's words do not replace it.
            let found = AccessNode::new(Role::TextInput).with_found_name("Search");
            assert!(found.name_found);
            let named = found.clone().with_name("Search the workspace");
            assert_eq!(named.name.as_deref(), Some("Search the workspace"));
            assert!(!named.name_found);
            let unnamed = found.with_optional_name(Some("Search".into()));
            assert!(!unnamed.name_found);

            let h2 = Role::Heading { level: 2 };
            assert_eq!(h2, Role::Heading { level: 2 });
            assert_ne!(h2, Role::Heading { level: 3 });
        }

        phase contrast_ratio_and_relative_luminance_follow_wcag;
        {
            let white = Color::from_rgb8(255, 255, 255);
            let black = Color::from_rgb8(0, 0, 0);
            // Black-on-white is the WCAG maximum, 21:1.
            let r = contrast_ratio(white, black);
            assert!(
                (r - 21.0).abs() < 0.01,
                "black/white contrast should be ~21:1, got {r}"
            );
            assert!((contrast_ratio(black, white) - r).abs() < 1e-9);
            assert!((contrast_ratio(white, white) - 1.0).abs() < 1e-9);

            assert!((relative_luminance(white) - 1.0).abs() < 1e-6);
            assert!(relative_luminance(black).abs() < 1e-6);
            let red = relative_luminance(Color::from_rgb8(255, 0, 0));
            let green = relative_luminance(Color::from_rgb8(0, 255, 0));
            let blue = relative_luminance(Color::from_rgb8(0, 0, 255));
            assert!(green > red && red > blue);
        }
    }

    /// A resource is named by its published address as by the id inside it, and a list row's
    /// target names the item it presents.
    #[test]
    fn a_resource_is_named_by_its_address_or_the_id_or_the_row_that_presents_it() {
        assert_eq!(inside_address("tl:so.tilo.migrate:root-a/i1"), "root-a/i1");
        assert_eq!(inside_address("root-a/i1"), "root-a/i1");
        assert_eq!(inside_address("devices/abc/migrate"), "devices/abc/migrate");
        assert!(names_one_resource(
            "tl:so.tilo.migrate:root-a/i1",
            "root-a/i1"
        ));
        assert!(names_one_resource(
            "key:list.t142.body~list.for3/root-a/i1",
            "tl:so.tilo.migrate:root-a/i1"
        ));
        assert!(!names_one_resource(
            "key:list.t142.body~list.for3/root-a/i1",
            "tl:so.tilo.migrate:root-a/i2"
        ));
        // A row whose key is the item itself, as a list of resources keys its rows.
        assert!(names_one_resource(
            "key:root-a/i1",
            "tl:so.tilo.migrate:root-a/i1"
        ));
        assert!(!names_one_resource("root-a/i1/check", "root-a/i1"));
    }
}

/// Stable identity of a semantic node, preserved across [`refresh`](crate::a11y_tree::SemanticTree::refresh)
/// as long as the backing widget or resource recurs.
///
/// The string form encodes the node's origin so ids never collide between the
/// widget walk and the resource forest:
/// * `"root"` — the synthetic window root.
/// * `"w<taffy_id>"` — a laid-out widget, keyed by its `taffy::NodeId` (stable
///   between structural rebuilds, exactly the key the AccessKit bridge uses).
/// * `"<parent>~<index>"` — a synthetic a11y child (a table row/cell) with no
///   widget of it, keyed by its position under its parent.
/// * `"r:<resource_id>"` — a resource from the app's action model, keyed by its
///   already-stable [`ResourceId`](tilo_action_types::ResourceId).
#[derive(Clone, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct SemanticId(pub String);

impl std::borrow::Borrow<str> for SemanticId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

const KEYED: &str = "~k:";
const REPEATED: char = '#';

impl SemanticId {
    pub fn root() -> Self {
        SemanticId("root".into())
    }
    pub fn widget(taffy_id: taffy::NodeId) -> Self {
        SemanticId(format!("w{}", u64::from(taffy_id)))
    }
    pub fn synthetic(parent: &SemanticId, index: usize) -> Self {
        SemanticId(format!("{}~{}", parent.0, index))
    }
    pub fn synthetic_of(
        parent: &SemanticId,
        index: usize,
        access: &crate::a11y::AccessNode,
    ) -> Self {
        if let Some(key) = &access.semantic_key {
            return SemanticId::keyed(parent, key);
        }
        access.key.map_or_else(
            || SemanticId::synthetic(parent, index),
            |key| SemanticId::keyed(parent, key),
        )
    }
    pub fn keyed(parent: &SemanticId, key: impl std::fmt::Display) -> Self {
        SemanticId(format!("{}{KEYED}{}", parent.0, key))
    }
    pub fn repeat(id: &SemanticId, n: usize) -> Self {
        SemanticId(format!("{}{REPEATED}{n}", id.0))
    }
    pub fn control_key(&self) -> Option<&str> {
        let (_, keyed) = self.0.rsplit_once(KEYED)?;
        Some(
            keyed
                .rsplit_once(REPEATED)
                .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                .map_or(keyed, |(key, _)| key),
        )
    }
    pub fn resource(id: &str) -> Self {
        SemanticId(format!("r:{id}"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<Role> for String {
    fn from(role: Role) -> Self {
        role_name(role).to_owned()
    }
}

/// Where widgets a host paints through a transform of its own stand: the mapping from the space
/// they are laid out in to the window's. A canvas that scales and places a page lays what it holds
/// out in page coordinates; the person points at it, a screen reader reads it and a window's shell
/// lists it where it is drawn, so the host tells, and assistive technology maps each placed
/// subtree by this.
pub mod placement {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use vello::kurbo::Affine;

    use crate::widget::Widget;

    thread_local! {
        static PLACED: RefCell<HashMap<usize, Affine>> = RefCell::new(HashMap::new());
    }

    /// The address a placed widget is known by: the one its box stands at for as long as it is
    /// the widget the page holds.
    fn address(widget: &dyn Widget) -> usize {
        std::ptr::from_ref(widget).cast::<()>() as usize
    }

    /// Say `widget`, and everything it holds, is painted at `transform` from the coordinates it
    /// is laid out in to the window's. Its address, to forget it by when its host lets it go.
    pub fn note(widget: &dyn Widget, transform: Affine) -> usize {
        let address = address(widget);
        PLACED.with(|placed| placed.borrow_mut().insert(address, transform));
        address
    }

    /// Forget the widget at `address`: what stood there was let go, and another widget may take
    /// its box.
    pub fn forget(address: usize) {
        PLACED.with(|placed| placed.borrow_mut().remove(&address));
    }

    /// The mapping `widget` is painted through, when the host that placed it said so.
    #[must_use]
    pub fn of(widget: &dyn Widget) -> Option<Affine> {
        let address = address(widget);
        PLACED.with(|placed| placed.borrow().get(&address).copied())
    }
}
