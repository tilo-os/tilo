//! The [`Widget`] contract: what one node of a toolkit tree implements, with the small
//! vocabulary its implementors share: lengths and width classes, the scroll axis and its
//! geometry, tooltip sides, and the shapes a skeleton or a list row stands in with.

use super::{
    AppModel, Disclosing, DrawCtx, Edits, EventCtx, HashMap, Instant, LayoutInfo, ManualPolicy,
    ModelPath, NativeViewLifecycle, NodeId, ObjId, PhysicalInput, Placement, Remount,
    StructureChange, TaffyTree, TextRenderer, Theme, WindowEvent, capability, defaults, router,
};

/// A length in a widget's own units: `Rem` follows the theme's body size, so enlarged text grows
/// it, and `Dp` is logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Rem(f32),
    Dp(f32),
}

impl Length {
    #[must_use]
    pub fn resolve(self, rem: f32) -> f32 {
        match self {
            Self::Rem(value) => value * rem,
            Self::Dp(value) => value,
        }
    }
}

/// The width classes of a view's container (layout.md, "Responding to space"): in `rem`, so
/// enlarged text moves a window to a narrower class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WidthClass {
    Compact,
    Medium,
    Expanded,
    Wide,
}

/// Where the class boundaries lie, in `rem`: one token with what a tilolang app reads from
/// `space` (`tilo_ui_graph::layout`), so the shell and an app agree on when a window is compact.
pub const COMPACT_BELOW: f32 = tilo_ui_graph::layout::COMPACT_BELOW;
pub const MEDIUM_BELOW: f32 = tilo_ui_graph::layout::MEDIUM_BELOW;
pub const EXPANDED_BELOW: f32 = tilo_ui_graph::layout::EXPANDED_BELOW;
pub const HYSTERESIS: f32 = tilo_ui_graph::layout::HYSTERESIS;

impl WidthClass {
    #[must_use]
    pub fn of(width_rem: f32) -> Self {
        if width_rem < COMPACT_BELOW {
            Self::Compact
        } else if width_rem < MEDIUM_BELOW {
            Self::Medium
        } else if width_rem < EXPANDED_BELOW {
            Self::Expanded
        } else {
            Self::Wide
        }
    }

    /// The class of `width_rem` given the class it was in: it holds inside a small band around
    /// each boundary, so a window resized exactly at one does not flicker between layouts.
    #[must_use]
    pub fn with_history(width_rem: f32, previous: Option<Self>) -> Self {
        let Some(previous) = previous else {
            return Self::of(width_rem);
        };
        let (low, high) = previous.band();
        if width_rem >= low - HYSTERESIS && width_rem < high + HYSTERESIS {
            previous
        } else {
            Self::of(width_rem)
        }
    }

    #[must_use]
    pub const fn band(self) -> (f32, f32) {
        match self {
            Self::Compact => (f32::NEG_INFINITY, COMPACT_BELOW),
            Self::Medium => (COMPACT_BELOW, MEDIUM_BELOW),
            Self::Expanded => (MEDIUM_BELOW, EXPANDED_BELOW),
            Self::Wide => (EXPANDED_BELOW, f32::INFINITY),
        }
    }
}

/// The axis a scroll view scrolls along.
#[derive(Clone, Copy, Debug)]
pub enum ScrollAxis {
    Vertical,
    Horizontal,
    Both,
}

/// Which side of a control its tooltip goes: below it, or beside it for a control in a vertical
/// rail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TooltipSide {
    #[default]
    Below,
    Beside,
    /// Dock labels open towards the workspace, clear of the magnified face.
    DockAbove,
    DockBelow,
    DockLeft,
    DockRight,
}

impl TooltipSide {
    pub fn is_dock(self) -> bool {
        !matches!(self, Self::Below | Self::Beside)
    }

    pub fn beside(self) -> bool {
        matches!(self, Self::Beside | Self::DockLeft | Self::DockRight)
    }

    /// A dock determines the direction for its whole strip. A regular
    /// vertical rail only redirects controls using the default placement.
    #[must_use]
    pub fn within(self, parent: Self) -> Self {
        if parent.is_dock() || self == Self::Below {
            parent
        } else {
            self
        }
    }
}

/// What [`Widget::take_app_activation`] reports: the person gave the keyboard to another window.
#[cfg(feature = "model")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppActivation {
    /// The window's app is not in yet, or the frame may not hand it the keyboard now (a dialog or
    /// search has it). A control left focused in the window the person left gives the keyboard up
    /// at once, so nothing typed meanwhile reaches it.
    Moved,
    /// The window's app is in: the frame gives it keyboard focus.
    Ready(collab_types::history::InstanceId),
}

/// Logical pixels one page of a scroll view moves: the fraction of the viewport a
/// page action turns.
pub const PAGE_FRACTION: f64 = 0.9;

/// Content must exceed the viewport by more than this (logical px) on an
/// axis before it is considered scrollable — otherwise the content
/// "fits" and the bar should be hidden entirely.
pub const FIT_EPS: f64 = 0.5;

/// The scroll geometry along one axis, all lengths in logical px. `content` is the full
/// scrollable extent, `viewport` the visible window, and `offset` the current scroll position
/// (`0` = start).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollMetrics {
    pub content: f64,
    pub viewport: f64,
    pub offset: f64,
}

impl ScrollMetrics {
    pub fn new(content: f64, viewport: f64, offset: f64) -> Self {
        Self {
            content,
            viewport,
            offset,
        }
    }

    /// The maximum reachable offset — how far the content can travel past
    /// the viewport. Zero when the content fits.
    pub fn max_scroll(&self) -> f64 {
        (self.content - self.viewport).max(0.0)
    }

    /// Whether the content overflows the viewport by more than [`FIT_EPS`]
    /// (i.e. a bar is worth showing).
    pub fn overflows(&self) -> bool {
        self.content > self.viewport + FIT_EPS && self.viewport > 0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrimaryScrollRegion {
    pub key: &'static str,
    pub owner_generation: Option<uuid::Uuid>,
    pub metrics: ScrollMetrics,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PrimaryScrollAction {
    Line(i8),
    Page(i8),
    Absolute(f64),
    Start,
    End,
}
impl PrimaryScrollAction {
    pub fn offset(self, m: ScrollMetrics) -> Option<f64> {
        if !m.content.is_finite()
            || !m.viewport.is_finite()
            || !m.offset.is_finite()
            || m.content < 0.0
            || m.viewport < 0.0
        {
            return None;
        }
        let next = match self {
            Self::Line(sign @ (-1 | 1)) => m.offset + f64::from(sign) * 48.0,
            Self::Page(sign @ (-1 | 1)) => m.offset + f64::from(sign) * m.viewport * PAGE_FRACTION,
            Self::Absolute(offset) => offset,
            Self::Start => 0.0,
            Self::End => m.max_scroll(),
            _ => return None,
        };
        next.is_finite().then(|| next.clamp(0.0, m.max_scroll()))
    }

    /// Apply the action to `target`, whose primary region `region` reads:
    /// `set` moves it to the clamped offset only when that differs, and the
    /// result reports the region as it reads afterwards.
    #[expect(
        clippy::float_cmp,
        reason = "the clamped target is compared exactly: identical means the scroll did not move"
    )]
    pub fn apply_to<T: ?Sized>(
        self,
        target: &mut T,
        region: impl Fn(&T) -> Option<PrimaryScrollRegion>,
        set: impl FnOnce(&mut T, &PrimaryScrollRegion, f64),
    ) -> PrimaryScrollResult {
        let Some(before) = region(target) else {
            return PrimaryScrollResult::Unsupported;
        };
        let Some(next) = self.offset(before.metrics) else {
            return PrimaryScrollResult::Unsupported;
        };
        if next == before.metrics.offset {
            return PrimaryScrollResult::Unchanged(before);
        }
        set(target, &before, next);
        region(target).map_or(
            PrimaryScrollResult::Unsupported,
            PrimaryScrollResult::Changed,
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PrimaryScrollResult {
    Unsupported,
    Unchanged(PrimaryScrollRegion),
    Changed(PrimaryScrollRegion),
}
impl PrimaryScrollResult {
    #[must_use]
    pub fn stamp(self, generation: uuid::Uuid) -> Self {
        match self {
            Self::Unsupported => self,
            Self::Unchanged(mut r) => {
                r.owner_generation = Some(generation);
                Self::Unchanged(r)
            }
            Self::Changed(mut r) => {
                r.owner_generation = Some(generation);
                Self::Changed(r)
            }
        }
    }
}

/// The shape of a card's art.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum MediaAspect {
    #[default]
    Square,
    Wide,
    Portrait,
    Ratio(f64),
    Circle,
}

// The shapes a component's art takes by name; a photo's own ratio comes from the photo.
crate::choice!(MediaAspect, "MediaAspect", {
    Square => "square",
    Wide => "wide",
    Portrait => "portrait",
    Circle => "circle",
});

impl MediaAspect {
    /// Width over height.
    #[must_use]
    pub fn ratio(self) -> f64 {
        match self {
            Self::Wide => 16.0 / 9.0,
            Self::Portrait => 2.0 / 3.0,
            Self::Ratio(r) if r.is_finite() && r > 0.0 => r,
            Self::Square | Self::Circle | Self::Ratio(_) => 1.0,
        }
    }
}

/// What the pointer shows over a widget: the shape the window draws for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    /// The window's own.
    #[default]
    Default,
    /// Something a press acts on.
    Pointer,
    /// A field that takes text.
    Text,
    /// A place to draw or aim on.
    Crosshair,
    /// Something that can be dragged.
    Grab,
    /// Something being dragged.
    Grabbing,
    /// Something that moves.
    Move,
    /// A grip that changes width.
    ResizeHorizontal,
    /// A grip that changes height.
    ResizeVertical,
    /// A press that does nothing here.
    NotAllowed,
}

crate::choice!(Cursor, "Cursor", {
    Default => "default",
    Pointer => "pointer",
    Text => "text",
    Crosshair => "crosshair",
    Grab => "grab",
    Grabbing => "grabbing",
    Move => "move",
    ResizeHorizontal => "resize_horizontal",
    ResizeVertical => "resize_vertical",
    NotAllowed => "not_allowed",
});

impl Cursor {
    /// The pointer a window draws for it.
    #[must_use]
    pub fn icon(self) -> winit::window::CursorIcon {
        match self {
            Self::Default => winit::window::CursorIcon::Default,
            Self::Pointer => winit::window::CursorIcon::Pointer,
            Self::Text => winit::window::CursorIcon::Text,
            Self::Crosshair => winit::window::CursorIcon::Crosshair,
            Self::Grab => winit::window::CursorIcon::Grab,
            Self::Grabbing => winit::window::CursorIcon::Grabbing,
            Self::Move => winit::window::CursorIcon::Move,
            Self::ResizeHorizontal => winit::window::CursorIcon::EwResize,
            Self::ResizeVertical => winit::window::CursorIcon::NsResize,
            Self::NotAllowed => winit::window::CursorIcon::NotAllowed,
        }
    }
}

/// What leads a kind of row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum RowLeadingShape {
    #[default]
    None,
    Mark,
    Avatar,
    Tile,
    Media(MediaAspect),
}

crate::choice!(RowLeadingShape, "RowLeadingShape", {
    None => "none",
    Mark => "mark",
    Avatar => "avatar",
    Tile => "tile",
});

/// The geometry of a kind of list row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowShape {
    pub leading: RowLeadingShape,
    pub title_lines: u8,
    pub subtitle: bool,
    pub secondary_lines: u8,
    pub title_value: bool,
}

impl Default for RowShape {
    fn default() -> Self {
        Self::TITLE
    }
}

impl RowShape {
    pub const TITLE: Self = Self {
        leading: RowLeadingShape::None,
        title_lines: 1,
        subtitle: false,
        secondary_lines: 0,
        title_value: false,
    };

    /// This kind with `lines` secondary lines under the title.
    #[must_use]
    pub const fn with_secondary(mut self, lines: u8) -> Self {
        self.secondary_lines = lines;
        self
    }

    /// This kind led by `leading`.
    #[must_use]
    pub const fn led_by(mut self, leading: RowLeadingShape) -> Self {
        self.leading = leading;
        self
    }

    /// This kind with a subtitle line.
    #[must_use]
    pub const fn with_subtitle(mut self) -> Self {
        self.subtitle = true;
        self
    }

    /// This kind with a two-line title.
    #[must_use]
    pub const fn two_line_title(mut self) -> Self {
        self.title_lines = 2;
        self
    }
}

/// What a skeleton stands in for: the geometry of the content that will
/// replace it, the box a read on its way reserves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SkeletonShape {
    /// `lines` lines of body text; the last is shorter.
    Text { lines: u8 },
    /// A list row of a kind ([`RowShape`]): the list's real row geometry.
    Row(RowShape),
    /// A media card's art and its title.
    Media(MediaAspect),
    /// A status chip: a pill of a short label's width.
    Chip,
    /// A page: the whole space the region is given, its content filling it
    /// (and scrolling inside it). Lines of body text fill the skeleton.
    Page,
    /// A picture of a known height another program draws over it (an app's own card): one
    /// rounded block of the skeleton's tone, the width it is given.
    Block { height: f64 },
    /// Content whose shape is not known (a window that declared none): its
    /// ground and nothing on it. The placeholder never guesses what will
    /// stand there.
    Ground,
}

impl SkeletonShape {
    #[must_use]
    pub fn fills(self) -> bool {
        matches!(self, Self::Page)
    }
}

/// What a widget is marked as, for the passes that read it from outside (binding, layout, focus
/// and the page's title): answers a widget gives about itself, one [`Widget::marks`] for all of
/// them. One method keeps every widget type's table of methods one entry wide for all these
/// marks, where a method each would add an entry to every widget type's table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks(u16);

impl Marks {
    /// No marks: what a widget is unless it says otherwise.
    pub const NONE: Self = Self(0);
    /// Structural chrome that opts out of the component binding it would otherwise inherit from
    /// its parent.
    pub const RESETS_BINDING_INHERITANCE: Self = Self(1);
    /// An item of a list opened where its row stands, among the list's other rows: what it shows
    /// is that item's, never the page's, so its title is not the page's own.
    pub const ITEM_OPENED_IN_PLACE: Self = Self(1 << 1);
    /// Its [`own_page_title`](Widget::own_page_title) is a heading a screen reader reads as the
    /// page's name, not only the field the person types it in, which names itself.
    pub const PAGE_TITLE_IS_HEADING: Self = Self(1 << 2);
    /// A field a person types an item into at a list's end: not the window's starting field, so
    /// opening the window leaves the keyboard free for its shortcuts
    /// ([`super::keyboard_entry_rank`]).
    pub const LIST_ENTRY: Self = Self(1 << 3);
    /// The main answer of the panel this control stands in, as that panel marks it: an opening
    /// panel's keyboard starts here, after a control marked
    /// [`Widget::is_default_keyboard_focus`].
    pub const MAIN_ANSWER: Self = Self(1 << 4);
    /// Tab and directional focus travel stay inside this subtree while no trap holds focus: the
    /// focused window, so keyboard travel cycles through the window the person is in (its bar and
    /// its app) and never wanders onto other windows or the shell's chrome, which the keyboard
    /// reaches through its own shortcuts.
    pub const SCOPES_KEYBOARD_FOCUS: Self = Self(1 << 5);
    /// A band that comes and goes (an in-window banner): when its view stops building it, its
    /// column draws it leaving ([`Disclosing`]).
    pub const BAND: Self = Self(1 << 6);
    /// Given less room than it needs, it keeps its words whole, wrapping between them rather than
    /// breaking one, where a control that elides fits any width. A row lays such a part out at no
    /// less than the room its longest word needs, and moves it down a line rather than break it.
    pub const KEEPS_ITS_WORDS: Self = Self(1 << 7);
    /// Its items keep their own width whatever room it is given: a run of tiles that neither
    /// wraps, elides nor scrolls. A row never lays such a part out narrower than its items, even
    /// where it takes a share of the row's room beside other parts that do: squeezed, its items
    /// would stand over each other.
    pub const KEEPS_ITS_ITEMS: Self = Self(1 << 8);
    /// Takes focus by Tab, a shortcut or a press. Simply bringing a window forward keeps
    /// the keyboard available to its content (see [`super::keyboard_entry_rank`]).
    pub const EXPLICIT_FOCUS: Self = Self(1 << 9);

    /// Grow the artwork in its slot during a row insertion, shrinking
    /// it on removal. Layout and pointer targets keep their full size.
    pub const GROW_IN_PLACE: Self = Self(1 << 10);

    /// Whether every mark of `other` is among these.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// These marks, with `other`'s too when `on`.
    #[must_use]
    pub const fn with(self, other: Self, on: bool) -> Self {
        if on { Self(self.0 | other.0) } else { self }
    }
}

impl std::ops::BitOr for Marks {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

pub trait Widget {
    /// Concrete identity for host-side frame maps that must distinguish a wrapper from its first field
    /// even when they share a data address.
    #[doc(hidden)]
    fn concrete_type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// What this widget is marked as ([`Marks`]).
    fn marks(&self) -> Marks {
        Marks::NONE
    }

    /// Whether the window this widget fills is cleared to the theme's content colour behind it.
    #[doc(hidden)]
    fn paints_ground(&self) -> bool {
        true
    }
    /// Whether it lays out the parts a view gives it, rather than drawing a face at the size it is
    /// given. A row gives its room to such a root and to a primitive container alike, so a
    /// component stands in a row exactly as the primitive its root is would: true for the layout
    /// containers (`Arranged`, `Container`) and the surfaces whose body is one of them (`Card`,
    /// `Section`, `DeclaredPanel`, `ChromeBody`); false for a control or a face, which keeps its
    /// own size (a button, a magnified dock tile).
    #[doc(hidden)]
    fn holds_parts(&self) -> bool {
        false
    }
    /// Drawn live content whose input and bound dispatch a framework surface suspends: it stays visible
    /// and keeps its state, but takes no events and opens no records.
    #[doc(hidden)]
    fn inactive_bound_dispatch_boundary(&self) -> Option<NodeId> {
        None
    }

    /// Read-only state evidence for opt-in scheduled native input diagnostics.
    fn native_input_snapshot(
        &self,
        _state: &AppModel,
        _path: &ModelPath,
    ) -> Option<serde_json::Value> {
        None
    }

    /// Opt in only when this wheel event changes scroll geometry and nothing else: no document edit,
    /// focus or selection, action availability, resource declaration, pending command or work that
    /// requires `sync`.
    fn view_only_scroll(&self, _event: &WindowEvent) -> bool {
        false
    }

    /// Keep new content visible while the reader is at the bottom.
    fn follows_end(&self) -> bool {
        false
    }

    /// Explicit app-owned region; never search secondary children implicitly.
    fn primary_vertical_scroll(&self) -> Option<PrimaryScrollRegion> {
        None
    }
    fn apply_primary_vertical_scroll(
        &mut self,
        _action: PrimaryScrollAction,
    ) -> PrimaryScrollResult {
        PrimaryScrollResult::Unsupported
    }

    /// The children a traversal of the records and components this widget
    /// holds reaches, which may differ from the children it draws and gives
    /// input to: a hidden window still owns its records.
    fn retained_children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.children_mut()
    }

    /// Answer a request for a capability this widget takes part in (see [`capability`]).
    fn provide<'a>(&'a self, _request: &mut capability::Request<'a, '_>) {}

    /// Exclusive counterpart to [`Widget::provide`].
    fn provide_mut<'a>(&'a mut self, _request: &mut capability::RequestMut<'a, '_>) {}

    /// Attach native child views through this owner's retained lifecycle topology.
    fn mount_native_views(&mut self, host: &crate::widget::native_view::NativeViewHost<'_>) {
        if let Some(lifecycle) = capability::capability_mut::<dyn NativeViewLifecycle>(self) {
            lifecycle.mount_native_view(host);
        }
        defaults::mount_native_views(self.children_mut(), host);
    }

    /// Tear native children down while their parent window still exists.
    fn unmount_native_views(&mut self) {
        defaults::unmount_native_views(self.children_mut());
        if let Some(lifecycle) = capability::capability_mut::<dyn NativeViewLifecycle>(self) {
            lifecycle.unmount_native_view();
        }
    }

    /// Begin a native-view frame through this owner's retained lifecycle topology.
    fn native_view_frame_start(&mut self) {
        if let Some(lifecycle) = capability::capability_mut::<dyn NativeViewLifecycle>(self) {
            lifecycle.native_view_frame_start();
        }
        defaults::native_view_frame_start(self.children_mut());
    }

    /// Receive host-selected platform conventions.
    fn set_platform_conventions(&mut self, conventions: crate::platform::PlatformConventions) {
        defaults::set_platform_conventions(self.children_mut(), conventions);
    }

    /// Receive the host's current input capabilities.
    fn set_interaction_environment(
        &mut self,
        environment: crate::interaction::InteractionEnvironment,
    ) {
        defaults::set_interaction_environment(self.children_mut(), environment);
    }

    /// Tell this widget whether it stands in a window bar.
    fn set_window_bar_control(&mut self, in_bar: bool) {
        defaults::set_window_bar_control(self.children_mut(), in_bar);
    }

    /// Lay this widget at `scale`, an ancestor enlarging it in place (a dock item under the
    /// pointer, a tile whose size changes): 1 is its own size. A container passes it to what it
    /// holds, so whatever inside can grow does; a widget that grows says so by measuring and
    /// painting at the scale, so the space it takes grows with it and its neighbours make room
    /// rather than being overlapped. One that cannot grow in its layout keeps its size.
    fn set_visual_scale(&mut self, scale: f64) {
        defaults::set_visual_scale(self.children_mut(), scale);
    }

    /// Whether a control inside this face is holding a pointer press. Decorations
    /// follow the control's own hit testing, denial and cancellation decisions.
    fn has_held_press(&self) -> bool {
        let mut held = false;
        self.for_each_child(&mut |child| held = held || child.has_held_press());
        held
    }

    /// When a control dispatched an activation awaiting paint. A decoration
    /// can animate the same response for pointer, keyboard and access actions.
    fn pending_activation(&self) -> Option<Instant> {
        let mut latest = None;
        self.for_each_child(&mut |child| latest = latest.max(child.pending_activation()));
        latest
    }

    /// How much this widget, or what it holds, is magnified now: 1 at rest, more while it grows
    /// under the pointer ([`Widget::set_visual_scale`]). A body that keeps its own room for the
    /// layout reads it to tell its rested size from a magnified one.
    fn magnification(&self) -> f64 {
        defaults::magnification(&|visit| self.for_each_child(visit))
    }

    /// Pull model state into this widget before layout.
    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        defaults::sync(self.children_mut(), state, path);
    }

    /// Notice, between frames, state outside the document (a chrome revision, a momentum scroll still
    /// ticking) and report whether anything changed.
    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        defaults::update(self.children_mut(), state, path)
    }

    /// Apply, after the sync pass, what the widget took up there and must write: a worker's answer, a
    /// chooser's file, an event a child queued.
    fn settle(&mut self, edits: &mut Edits<'_>, path: &ObjId) {
        defaults::settle(self.children_mut(), edits, path);
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId;

    fn measure(
        &mut self,
        _known: taffy::Size<Option<f32>>,
        _available: taffy::Size<taffy::AvailableSpace>,
        _text_renderer: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        taffy::Size::ZERO
    }
    /// Owned manual policy descriptor; the host invokes it outside widget borrows.
    #[doc(hidden)]
    fn manual_layout_policy(&self) -> Option<ManualPolicy> {
        None
    }

    /// Read-only resolved decisions for widgets with an explicit layout policy.
    fn layout_info(&self) -> Option<LayoutInfo> {
        None
    }

    /// Set on this node, in `taffy`, the size this widget knows before any solve: what follows
    /// from its own content (a label's width, a face's height) rather than from the size it is
    /// given. A size stated here is in the first solve; one stated only after it
    /// ([`Self::adjust_layout_style`]) solves the window again.
    fn size_before_solve(
        &mut self,
        _taffy: &mut TaffyTree<()>,
        _node: NodeId,
        _text: &mut TextRenderer,
    ) {
    }

    /// Style this node's insides for `width`, the width a solve lays it out at (its own width when
    /// its parent decided it, else the width it may take), before the solve lays it out there: a
    /// layout that follows its width (a label beside its control or above it, a grid's column
    /// count) is decided within the one solve. Only a node whose widget marked it
    /// (`TaffyTree::set_restyled_for_width`) is asked, once for each width it is solved at.
    ///
    /// It may set what the node's own layout reads (its tracks, gaps and the alignment of what it
    /// holds) and any style of its children's nodes, and nothing that depends on the width last
    /// asked: the solve asks for several widths, the last of which need not be the one it keeps.
    fn style_for_width(
        &mut self,
        _styles: &mut taffy::Restyle<'_>,
        _width: taffy::AvailableSpace,
        _text: &mut TextRenderer,
    ) {
    }

    /// Style this node again once the solve laid it out to `laid` (not only measured it), its
    /// children placed: whether it set a style its layout is solved again with, at the size its
    /// parent gave it. A scroll view reserves a gutter for its bar once what it holds turns out
    /// to overflow it. Asked of a node marked as for [`Self::style_for_width`], under the same
    /// rules.
    fn style_laid_out(
        &mut self,
        _styles: &mut taffy::Restyle<'_>,
        _laid: &taffy::LayoutOutput,
    ) -> bool {
        false
    }

    /// Adjust this node's style using its allocated size, before final geometry is applied.
    ///
    /// Decide from the `taffy` it is handed what to set there, never from
    /// what this widget set last: one widget is adjusted in more than one tree
    /// (a manual region measures its children in a copy of the window's tree
    /// before it places them), and a widget that remembered having set a style
    /// in the copy leaves the window's own tree without it.
    fn adjust_layout_style(
        &mut self,
        _taffy: &mut TaffyTree<()>,
        _node: NodeId,
        _text: &mut TextRenderer,
    ) -> bool {
        false
    }

    /// Take the geometry layout gave this node.
    fn apply_layout(
        &mut self,
        _taffy: &TaffyTree<()>,
        _node: NodeId,
        _origin: vello::kurbo::Point,
    ) {
    }
    /// Paint into `scene`. The default paints nothing.
    fn draw(&mut self, _ctx: &mut DrawCtx<'_>) {}

    /// Observe this app's ordinary foreground physical input before framework shortcuts consume it.
    fn observe_physical_input(&mut self, _input: PhysicalInput) {}

    /// The window gained or lost the person's focus. A secret the window shows hides itself
    /// when the window loses it, and shows again only when the app sends a new value; the
    /// default passes the change to the children it keeps.
    fn window_focus_changed(&mut self, focused: bool) {
        for child in self.children_mut() {
            child.window_focus_changed(focused);
        }
    }

    /// Handle one input event with the runtime services for this retained node.
    fn handle_event(&mut self, _event: &WindowEvent, _ctx: &mut EventCtx<'_>) {}
    fn children(&self) -> Vec<&dyn Widget> {
        vec![]
    }
    /// Allocation-free read-only child traversal.
    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        defaults::for_each_child(self.children(), visitor);
    }
    /// The children of [`Self::for_each_child`] that may paint inside the [`layout_clip`] in effect:
    /// what a scroll view's damage and copy plan need.
    fn for_each_child_in_clip(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        self.for_each_child(visitor);
    }
    /// Children this widget keeps in the retained tree but does not route input to: a subtree it does
    /// not own and answers the person's events for itself, like a host drawing another widget's card
    /// over the windows.
    fn for_each_hosted_child(&self, _visitor: &mut dyn FnMut(&dyn Widget)) {}
    /// Every child this widget's [`Self::build_layout`] gives a layout node, also those
    /// [`Self::for_each_child`] keeps from routing (a hidden pane, a title, a spacer).
    fn for_each_layout_child(&self, _visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        false
    }
    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        vec![]
    }

    /// The readable column this widget keeps what it shows in, when it is one: a page's measure, a list
    /// that reads its rows at it.
    fn readable_column(&self) -> Option<Length> {
        None
    }

    fn name(&self) -> &str;
    /// Stable id for the e2e test harness; `None` falls back to a path-based key.
    fn test_id(&self) -> Option<&str> {
        None
    }

    /// The order the keyboard walks this widget's children in, as indices into the children it
    /// lays out, when it differs from the order they are drawn in: a shell paints its sidebar
    /// over the content and reads it before. `None` walks them as they are drawn. A person
    /// meeting a window with Tab reaches its chrome, then its sidebar, then what the sidebar
    /// chose, though the sidebar is painted last so a drawer covers what it stands over.
    fn focus_child_order(&self) -> Option<Vec<usize>> {
        None
    }

    /// The name the scroll view around this widget keeps in view, when it is the one a view
    /// marked ([`Scrollable::keep_in_view`](crate::widget::Scrollable::keep_in_view)): the front
    /// strip of a row its person pans, so a change of the front brings it into view rather than
    /// leaving the person to find it.
    fn kept_in_view(&self) -> Option<&str> {
        None
    }

    /// The places the items this view holds stand in, in the window's own pixels, in their order:
    /// what a drop target above them reads to open its slot at the insertion index and stand its
    /// line between neighbours. A view that holds items another way leaves it empty; a container
    /// passes it through from the one that does.
    fn drop_places(&self) -> Vec<vello::kurbo::Rect> {
        let mut found = Vec::new();
        self.for_each_child(&mut |child| {
            if found.is_empty() {
                found = child.drop_places();
            }
        });
        found
    }

    /// Downcast to the concrete widget, for hosts and tests that reach a known widget through `dyn
    /// Widget`.
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }

    /// Whether this widget is the one at `address`, or stands in the tree for it: a [`Decorator`]
    /// stands for every widget it wraps, so a scroller drawn inside one is found where the decorator is
    /// ([`crate::scroll_copy::offer`]).
    fn stands_for(&self, address: *const ()) -> bool {
        std::ptr::from_ref(self).cast::<()>() == address
    }

    /// Context that should remain visible with a focused descendant, such as a form control and its
    /// validation message.
    fn focus_reveal_context(&self) -> Option<vello::kurbo::Rect> {
        None
    }

    /// Show `rect` of the descendant `target` (its own rect, or the part of it to show, as laid out)
    /// inside every enclosing viewport.
    fn reveal_descendant(&mut self, target: *const dyn Widget, rect: vello::kurbo::Rect) -> bool {
        defaults::reveal_descendant(self.children_mut(), target, rect)
    }

    /// Named hit rects for widgets that paint several affordances into one rect instead of composing
    /// children.
    fn test_rects(&self) -> Vec<(String, vello::kurbo::Rect)> {
        Vec::new()
    }

    /// The text field this widget presents without the tree's focus reaching it — a search card
    /// the shell draws over its windows, which takes the keys by its own rule. An input method
    /// serves it as it serves a focused field's: the caret it draws is where composition stands.
    /// `None` when this widget presents no such field.
    fn ime_field(&self) -> Option<crate::ime::ImeWindowState> {
        None
    }

    /// The rectangle this widget occupies.
    fn get_rect(&self) -> vello::kurbo::Rect {
        vello::kurbo::Rect::ZERO
    }

    /// Absolute logical clip applied to ordinary children during painting and pointer routing.
    fn child_clip_rect(&self) -> Option<vello::kurbo::Rect> {
        None
    }

    /// For a surface that stands over the window (a popover, a menu), the absolute logical point
    /// it appears from: the summoning control's centre, the caret, a context menu's pointer. A
    /// host drawing the surface with elements of its own grows it from there, as
    /// [`crate::motion::Appear`] does natively. `None` for anything else, and for a surface that
    /// appears about its own centre (a dialog).
    fn appears_from(&self) -> Option<vello::kurbo::Point> {
        None
    }

    /// The surface this widget has open over the window that the window's layout does not hold
    /// (a menu button's menu, drawn over everything from the button's own draw): what a host that
    /// renders with elements of its own shows as a layer of its own, over the window, arriving
    /// from its control, never as a part of the widget that opened it. `None` while it is closed,
    /// and for a widget that opens nothing.
    fn overlay_surface(&self) -> Option<&dyn Widget> {
        None
    }

    /// The words this widget shows as the heading of the page it belongs to, when it is the page's own
    /// title: a large-title text the content edits or sets at the top of a document.
    fn own_page_title(&self) -> Option<String> {
        None
    }

    /// Offsets along `axis` that this widget, as a scroll view's content, offers it to settle on,
    /// measured from its own leading edge: a board's lists ([`tilo_ui_window_widgets::Board`]).
    fn snap_points(&self, axis: ScrollAxis, out: &mut Vec<f32>) {
        let _ = (axis, out);
    }

    /// One-shot request to open the host's action palette directly at a typed resource action.
    fn take_action_palette_request(&mut self) -> Option<tilo_action_types::ActionAddress> {
        defaults::take_action_palette_request(self.children_mut())
    }

    /// One-shot request to open the host's search palette, the same one the platform search shortcut
    /// opens.
    fn take_search_request(&mut self) -> bool {
        defaults::take_search_request(self.children_mut())
    }

    /// `point` is logical coords, same space as [`Widget::get_rect`]; `None` defers to the default
    /// arrow.
    fn cursor_shape(&self, _point: vello::kurbo::Point) -> Option<winit::window::CursorIcon> {
        None
    }

    /// Opt out of touch-to-pointer emulation for contacts that begin at `point` (logical coords, same
    /// space as [`Widget::get_rect`]).
    fn claims_raw_touch(&self, _point: vello::kurbo::Point) -> bool {
        false
    }

    /// What a one-finger contact that begins at `point` (logical coords) means here, when a drag moves
    /// something rather than scrolling.
    fn touch_claim(&self, _point: vello::kurbo::Point) -> crate::interaction::TouchClaim {
        crate::interaction::TouchClaim::Pointer
    }

    /// Revealed after a dwell over the widget's rect, via the toolkit's one tooltip mechanism
    /// ([`crate::widget::tooltip::TooltipHost`]), hit-tested like [`cursor_shape`](Self::cursor_shape)
    /// so containers need not forward it.
    fn tooltip(&self) -> Option<std::borrow::Cow<'_, str>> {
        None
    }

    /// Which side of the control its tooltip goes: below by default, beside it for a control in a
    /// vertical rail.
    fn tooltip_side(&self) -> TooltipSide {
        TooltipSide::Below
    }

    fn tooltip_target_at(
        &self,
        point: vello::kurbo::Point,
    ) -> Option<(vello::kurbo::Rect, String)> {
        let rect = self.get_rect();
        if !rect.contains(point) {
            return None;
        }
        self.tooltip()
            .filter(|tooltip| !tooltip.is_empty())
            .map(|tooltip| (rect, tooltip.into_owned()))
    }

    fn is_focusable(&self) -> bool {
        false
    }
    /// Preferred control when its app is explicitly activated without a valid saved control.
    fn is_default_keyboard_focus(&self) -> bool {
        false
    }

    fn set_focus(&mut self, _focused: bool) {}

    /// The window holding this content fills its display (a maximized window): it has nothing beside it
    /// to round its corners against or to set it apart from, so content that frames or clips itself to
    /// the window's shape draws edge to edge instead.
    fn set_full_bleed(&mut self, _full_bleed: bool) {}

    /// The form's validation verdict for this control, set by [`Field::with_error`]: an invalid control
    /// edges itself in danger ink and reports `invalid` to assistive technology.
    fn set_invalid(&mut self, _invalid: bool) {}

    /// An explicit runner focus request, after resolving the actual keyboard owner.
    fn focus_requested(&mut self, target: Option<NodeId>, tree: &TaffyTree<()>) {
        defaults::focus_requested(self.children_mut(), target, tree);
    }

    fn is_focused(&self) -> bool {
        false
    }

    /// The box a context menu opened from the keyboard stands against: the item that has the keyboard,
    /// so the menu opens under it rather than under the whole widget.
    fn context_menu_anchor(&self) -> Option<vello::kurbo::Rect> {
        None
    }

    /// Whether a focused widget owns Tab instead of the host's focus traversal.
    fn wants_tab_input(&self) -> bool {
        false
    }

    /// Caret rectangle for the platform input method, in window-logical coordinates.
    fn ime_cursor_rect(&self) -> Option<vello::kurbo::Rect> {
        None
    }

    /// While any widget answers `true`, the host restricts Tab/directional focus to this subtree
    /// (wrapping at the ends) and restores the prior focus once it goes back to `false`.
    fn traps_focus(&self) -> bool {
        false
    }

    /// One-shot (reading MUST clear it): the person brought another window forward (they opened,
    /// clicked or switched to it). [`AppActivation::Ready`] names its app
    /// instance, whose keyboard focus the frame restores, or puts on its default control, so what
    /// they type next reaches it; only when `ready` (the frame may hand the keyboard over now) is it
    /// taken, and until then the move alone is reported.
    #[cfg(feature = "model")]
    fn take_app_activation(&mut self, ready: bool) -> Option<AppActivation> {
        defaults::take_app_activation(self.children_mut(), ready)
    }

    /// One-shot (reading MUST clear it): the test id of the control this subtree asks to take the
    /// keyboard once the runner laid it out, such as the first field of a view a person's press just
    /// opened, so what they type next lands there. An empty id asks for no control at all: the
    /// keyboard leaves the field it is in (an editor rebuilt for another record, a view's `blur()`).
    fn take_focus_request(&mut self) -> Option<String> {
        defaults::take_focus_request(self.children_mut())
    }

    /// The control this subtree asks to take the keyboard, by the same id
    /// [`Self::take_focus_request`] answers, without taking it: a field built with an autofocus, a
    /// view a press opened. It reads the same state `take_focus_request` reads, so a widget that
    /// asks for the keyboard says so here too while it waits for the frame that places it. A
    /// window holds what the person types while this names a control that does not have the
    /// keyboard yet.
    fn wants_focus(&self) -> Option<String> {
        None
    }

    /// Whether `event`, a key or what an input method gives, typed with `modifiers`, waits for the
    /// answer this subtree awaits (a press its app has not answered) before anything in the
    /// window takes it: a key the answer's view is for (the
    /// field it opens, Enter, Tab, a system chord), unlike a letter the view places at once. The
    /// window holds what waits, in order, and hands it on once the answer is drawn.
    fn keeps_input(
        &mut self,
        event: &winit::event::WindowEvent,
        modifiers: winit::event::Modifiers,
    ) -> bool {
        defaults::keeps_input(self.children_mut(), event, modifiers)
    }

    /// Role, name/description/value, and [`AccessState`](crate::a11y::AccessState).
    fn accessibility(&self) -> Option<crate::a11y::AccessNode> {
        None
    }

    /// The live picture this widget shows, by its address in the window's live pictures
    /// ([`crate::live_pictures`]), when a host that decodes it draws it in the widget's place
    /// rather than a still of its paint: a call's tile. `None` for everything else.
    fn live_picture(&self) -> Option<String> {
        None
    }

    /// Which child of [`Self::accessibility`] is the button a press reaches, for a widget that
    /// draws its own control inside a larger box ([`crate::widget::EmptyState`]'s action): what the
    /// control does is said on that child, where a person, a screen reader and an agent press it,
    /// and never on the box around it. `None` for a widget whose own node is what a press reaches.
    fn pressable_child(&self) -> Option<usize> {
        None
    }

    /// Take `identity` as what this control does ([`crate::widget::Identified`]) where it says so
    /// itself: `false` for one that holds no identity of its own, which the host builds again.
    fn identify(&mut self, identity: &str) -> bool {
        let _ = identity;
        false
    }

    /// [`Self::accessibility`] with its synthetic children shared, for a widget that keeps them between
    /// frames: each child it did not change is handed over as the very `Arc` of the last frame, which
    /// the semantic tree takes as unchanged without copying or comparing it.
    fn accessibility_shared(&self) -> Option<crate::a11y::SharedAccessNode> {
        None
    }

    /// Whether [`Self::accessibility`] reports this subtree hidden, for a host that asks it of every
    /// node to prune focus traversal.
    fn accessibility_hidden(&self) -> bool {
        self.accessibility_root()
            .is_some_and(|node| node.state.hidden)
    }

    /// [`Self::accessibility`]'s own node with its `children` left empty: its role, identity
    /// (`semantic_key`) and state.
    fn accessibility_root(&self) -> Option<crate::a11y::AccessNode> {
        self.accessibility().map(|mut node| {
            node.children.clear();
            node
        })
    }

    /// Geometry for an immediate-mode semantic child from
    /// [`AccessNode::children`](crate::a11y::AccessNode::children).
    fn synthetic_accessibility_rect(&self, _path: &[usize]) -> Option<vello::kurbo::Rect> {
        None
    }

    /// Move this widget's own immediate-mode focus to a synthetic semantic child.
    fn focus_synthetic_accessibility(&mut self, _path: &[usize]) -> bool {
        false
    }

    /// Reparent one retained [`children`](Widget::children) entry beneath a synthetic child returned by
    /// [`accessibility`](Widget::accessibility).
    fn accessibility_child_parent(&self, _child_index: usize) -> Option<usize> {
        None
    }

    /// Reparent one retained [`children`](Widget::children) entry beneath a nested path of synthetic
    /// children returned by [`accessibility`](Widget::accessibility).
    fn accessibility_child_path(&self, child_index: usize) -> Option<Vec<usize>> {
        self.accessibility_child_parent(child_index)
            .map(|parent| vec![parent])
    }

    /// Whether one retained [`children`](Widget::children) entry is already represented in this
    /// widget's own synthetic [`accessibility`](Widget::accessibility) tree, so the bridge must not
    /// export it a second time.
    fn accessibility_represents_child(&self, _child_index: usize) -> bool {
        false
    }

    /// The path of the node this widget publishes for one retained [`children`](Widget::children)
    /// entry, where a page puts what the child composes under it: the node
    /// [`accessibility`](Widget::accessibility) hangs the child's own controls off, or the node
    /// that stands for the child itself. A widget whose node covers more than the child it speaks
    /// for names it here, since the node does not stand where the child's own box does: a list's
    /// row covers its lift, the row widget only the content between its gutters.
    fn accessibility_child_node(&self, child_index: usize) -> Option<Vec<usize>> {
        self.accessibility_child_path(child_index)
    }

    /// Whether this widget lays one retained [`children`](Widget::children) entry out itself (an
    /// [`Embedded`](tilo_ui_window_widgets::Embedded) part of a painted page) rather than through the window's
    /// layout, which then gives it no node.
    fn lays_out_child(&self, _child_index: usize) -> bool {
        false
    }

    /// Whether this widget opens a context menu over one retained [`children`](Widget::children)
    /// entry (a context menu area around a card or a layout):
    /// the child's node says it has a menu, so a screen reader, an agent or a walk opens it by the
    /// child's identity, as a right-click on it does.
    fn offers_menu_over(&self, _child_index: usize) -> bool {
        false
    }

    /// What describes one retained [`children`](Widget::children) entry to assistive technology, when
    /// this widget holds the words for it: a row's secondary line is its trailing switch's description.
    fn accessibility_child_description(&self, _child_index: usize) -> Option<String> {
        None
    }

    /// What names one retained [`children`](Widget::children) entry to assistive technology, when this
    /// widget holds the words for it: a row's caption names the switch, slider or chooser it holds.
    fn accessibility_child_name(&self, _child_index: usize) -> Option<String> {
        None
    }

    /// What one retained [`children`](Widget::children) entry is called in a widget's path, when this
    /// widget names its children by what they show rather than by their place among the siblings
    /// of their kind: a list calls a row by its key, so a row still on its way, shown by a
    /// placeholder, renames neither itself when it arrives nor the rows after it. Unique among the
    /// children, and free of `/` and `#`, which separate a path's parts.
    fn child_path_name(&self, _child_index: usize) -> Option<String> {
        None
    }

    /// Perform an accessibility [`Action`](crate::a11y::Action) on this
    /// widget, or on one of its **synthetic** accessibility nodes. May mutate
    /// the CRDT like [`handle_event`](Widget::handle_event).
    ///
    /// `key_path` names the target relative to this widget; **empty** means
    /// the widget itself. A widget that paints its own contents (a timeline of
    /// clips, a spreadsheet grid, a table of rows) has no child widgets to
    /// receive an action, so it describes its structure through
    /// [`AccessNode::children`](crate::a11y::AccessNode::children) instead, and
    /// the host resolves an activated node back to `(this widget, key path)`:
    /// one element per level of nesting — `[row]` for a table row, `[row,
    /// cell]` for a cell inside it. Each element is the node's
    /// [`key`](crate::a11y::AccessNode::key), or its ordinal among its siblings
    /// when it declared none.
    ///
    /// For an element keyed by identity rather than position, compare the
    /// incoming key against [`hash_key`](crate::a11y::hash_key) of your own id:
    ///
    /// ```ignore
    /// fn perform_action(&mut self, action: &Action, key_path: &[u64], ..) -> bool {
    ///     let Some(&clip_key) = key_path.first() else { return false };
    ///     let Some(clip) = self.clips.iter().find(|c| hash_key(&c.id) == clip_key) else {
    ///         return false;   // stale reference — do nothing, never guess
    ///     };
    ///     ...
    /// }
    /// ```
    ///
    /// Returns `true` if the widget consumed the action. Default `false` ("not
    /// handled") falls back to generic dispatch (`Focus` moves keyboard focus,
    /// `Activate` synthesises a click on the whole widget); widgets with
    /// richer semantics (slider inc/dec, combo expand/collapse, per-element
    /// canvases) override to handle those verbs precisely.
    fn perform_action(
        &mut self,
        _action: &crate::a11y::Action,
        _key_path: &[u64],
        _state: &mut crate::widget::Edits<'_>,
        _path: &ModelPath,
    ) -> bool {
        false
    }

    /// The actions this widget offers as its own, over what a context menu its owner opens on it
    /// shows: a person who right-clicks or long-presses the widget reaches them beside the
    /// owner's rows, and each runs through [`Self::perform_action`] at the key path it names.
    /// Empty for a widget that offers none: nothing of a widget is published as a press it did
    /// not declare here.
    fn own_actions(&self) -> Vec<crate::widget::OwnAction> {
        Vec::new()
    }

    /// Handle an action addressed to a synthetic accessibility child created by this widget.
    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &crate::a11y::Action,
        state: &mut crate::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        let Some(key_path) = defaults::key_action_path(target) else {
            return false;
        };
        self.perform_action(action, &key_path, state, path)
    }

    /// A disabled (`false`) widget is excluded from focus traversal, must reject input in
    /// `handle_event`, and renders dimmed (see [`DISABLED_ALPHA`]).
    fn is_enabled(&self) -> bool {
        true
    }

    /// This field needs a host that consumes deferred receipts.
    fn ime_requires_deferred_ack(&self) -> bool {
        defaults::ime_requires_deferred_ack(self.ime_cursor_rect(), &|visit| {
            self.for_each_child(visit);
        })
    }

    /// Ordinary input-method commits (a composing keyboard IME, the on-screen keyboard) cannot reach
    /// this field: its text arrives only through deferred receipts (a browser page field), so hosts
    /// keep standard text input closed outside a dictation session.
    fn ime_refuses_ordinary_commits(&self) -> bool {
        defaults::ime_refuses_ordinary_commits(self.ime_cursor_rect(), &|visit| {
            self.for_each_child(visit);
        })
    }

    /// Begin one bounded deferred session after explicit host consent, preserving the existing
    /// original-field fingerprint.
    fn start_deferred_text(&mut self) -> Option<tilo_presentation::text_input::Receipt> {
        let caret = self.ime_cursor_rect()?;
        defaults::start_deferred_text(self.children_mut(), caret)
    }

    /// A private asynchronous final.
    fn commit_deferred_text(
        &mut self,
        text: &str,
    ) -> Option<tilo_presentation::text_input::Receipt> {
        let caret = self.ime_cursor_rect()?;
        defaults::commit_deferred_text(self.children_mut(), caret, text)
    }

    /// The focused widget wants platform text input (Wayland `text-input-v3`, native IMEs elsewhere).
    fn ime_content(&self) -> Option<crate::ime::InputContent> {
        None
    }

    /// Whether the original focused editor accepts line feeds as text.
    fn ime_multiline(&self) -> bool {
        let Some(caret) = self.ime_cursor_rect() else {
            return false;
        };
        defaults::ime_multiline(caret, &|visit| self.for_each_child(visit))
    }

    /// Opaque local invalidation of deferred input, including selection edits that leave the caret
    /// rectangle unchanged.
    fn ime_edit_fingerprint(&self, key: &[u8; 32]) -> Option<[u8; 32]> {
        let caret = self.ime_cursor_rect()?;
        defaults::ime_edit_fingerprint(caret, key, &|visit| self.for_each_child(visit), &|| {
            self.accessibility()
        })
    }

    /// Default `true`; false only for a widget in place of a window's content whose first frame has
    /// not drawn.
    fn presented(&self) -> bool {
        true
    }
    /// Where this content's first frame comes from while it has not [`presented`](Widget::presented):
    /// this device (an app starting here), another device or a host.
    fn arrives_from(&self) -> crate::arriving::Source {
        crate::arriving::Source::Local
    }
    /// How much of what this content's first frame waits on has come, when that measures itself (its
    /// app downloaded before it starts).
    fn arrival_progress(&self) -> Option<crate::arriving::Progress> {
        None
    }
    /// The shape this content declares for the placeholder in place of its first frame.
    fn arrival_shape(&self) -> crate::widget::SkeletonShape {
        crate::widget::SkeletonShape::Ground
    }

    /// `(caret_byte, text)`, byte offset on a char boundary.
    fn text_review(&self) -> Option<(usize, String)> {
        None
    }

    /// Delivers an out-of-band string payload from [`crate::app::UserEvent::External`] (e.g.
    fn on_external_event(
        &mut self,
        _payload: &str,
        _state: &mut crate::widget::Edits<'_>,
        _root: &ModelPath,
    ) {
    }

    /// Global back/forward gesture (swipe/edge-pull), recognised by
    /// [`crate::gesture::NavGestureRecognizer`] and delivered to the whole tree; return `true` once
    /// consumed.
    fn on_nav_gesture(
        &mut self,
        dir: crate::gesture::NavDirection,
        state: &AppModel,
        path: &ModelPath,
    ) -> bool {
        defaults::on_nav_gesture(self.children_mut(), dir, state, path)
    }

    /// Which directions [`Self::on_nav_gesture`] would consume now.
    fn nav_availability(&self) -> crate::gesture::NavAvailability {
        defaults::nav_availability(self.children())
    }

    /// One-shot (reading MUST clear it) signal to move focus to this subtree's first focusable widget
    /// after the next rebuild.
    fn take_focus_reset(&mut self) -> bool {
        false
    }

    /// One-shot (reading MUST clear it) request to change the window's accessibility preferences,
    /// raised by a control the person used.
    fn take_accessibility_request(&mut self) -> Option<crate::a11y::AccessibilityRequest> {
        defaults::take_accessibility_request(self.children_mut())
    }

    /// Route history when this widget, or one it contains, is a [`Router`].
    fn dev_route(&self) -> Option<router::RouteSnapshot> {
        defaults::dev_route(self.children())
    }

    /// Put `route` back. Returns whether a router in this subtree accepted it.
    fn restore_dev_route(&mut self, route: &router::RouteSnapshot) -> bool {
        defaults::restore_dev_route(self.children_mut(), route)
    }

    /// Theme/high-contrast/reduced-motion/scale, polled under [`crate::app::App::appearance_reconcile`]
    /// — how a settings pane re-themes the running app live without a back-channel.
    fn appearance_intent(&self) -> Option<crate::theme::AppearanceIntent> {
        None
    }

    /// The narrowest this window still works at, in logical pixels: the minimum of its compact layout
    /// (a `NavShell` answers with one column at a time).
    fn minimum_window_width(&self) -> Option<f64> {
        None
    }

    /// The whole size this window wants, in logical pixels, when the app is the window's only content
    /// and knows how big it must be: the on-screen keyboard parked to a strip.
    fn preferred_window_size(&self) -> Option<(f64, f64)> {
        None
    }

    /// Apply the effective reduced-motion preference before the host asks this subtree whether it needs
    /// another animation frame.
    fn set_motion_reduced(&mut self, reduced: bool) {
        defaults::set_motion_reduced(self.children_mut(), reduced);
    }

    fn needs_idle_sync(&self) -> bool {
        false
    }

    fn wants_pointer_capture(&self) -> bool {
        false
    }

    /// While this widget is a band on its way in or out (`motion::Disclosure`: an in-window banner
    /// arriving or leaving), or a content-sized container one moves in, how far what follows it is
    /// drawn from where it is laid out.
    fn disclosing(&self) -> Option<Disclosing> {
        None
    }

    /// Where a band on its way ([`Disclosing::Band`]) stands while it is out of the layout: its slot's
    /// top and width (`slot`'s height is zero), set by its container after each layout.
    fn place_disclosing(&mut self, _slot: vello::kurbo::Rect) {}

    /// Where a band stands in its column, set by the column after each layout: what it leaves when
    /// dropped, so the column a rebuild makes can draw it leaving.
    fn note_placement(&mut self, _placement: Placement) {}

    /// Why this widget itself asks for animation frames, for diagnostics that name a shell which
    /// keeps painting.
    fn animation_detail(&self) -> Option<String> {
        None
    }

    /// `App` polls this in `Event::AboutToWait`; without it a curve would freeze until an unrelated
    /// event woke it.
    fn needs_animation_frame(&self) -> bool {
        defaults::needs_animation_frame(&|visit| self.for_each_child(visit))
    }

    /// Earliest wall-clock deadline at which this subtree needs a sync or redraw with no input: the
    /// loop sleeps until then (not animation).
    fn next_wake_deadline(&self) -> Option<Instant> {
        defaults::next_wake_deadline(&|visit| self.for_each_child(visit))
    }

    /// Until when the frame that would show this subtree waits for data it reads from this device
    /// ([`crate::arriving`]): a local read that has not answered and is still inside its frame budget.
    fn holds_frame_until(&self, now: Instant) -> Option<Instant> {
        defaults::holds_frame_until(&|visit| self.for_each_child(visit), now)
    }

    /// A deadline this subtree asked for ([`Self::next_wake_deadline`]) is due at `now`: do the work it
    /// was for, and say whether anything changed. A subtree asks its children for the deadline, so
    /// it serves it by serving theirs: a widget that keeps a moment of its own hears of it however
    /// deep it stands.
    fn serve_deadline(&mut self, now: Instant) -> bool {
        defaults::serve_deadline(self.children_mut(), now)
    }

    /// `Some(rect)` when this subtree holds an *open* modal, its panel box.
    fn modal_capture(&self) -> Option<vello::kurbo::Rect> {
        defaults::modal_capture(&|visit| self.for_each_child(visit))
    }

    /// Close every modal this subtree presents, as its own way out does (a host whose surface is a
    /// modal sheet calls it when the shell takes the sheet down).
    fn dismiss_presented_modal(&mut self) -> bool {
        defaults::dismiss_presented_modal(self.children_mut())
    }

    /// The modal this widget holds the pointer for, with a card of its own, was pressed off that
    /// card, and nothing there took the press: put it away as a press on its backdrop does, by its
    /// own rule, telling whoever opened it. A dialog that keeps its backdrop presses stays up.
    /// Whether it went. A modal that closes on a press outside it by itself (a menu, a popover)
    /// has nothing to do here: the press that reaches it closes it.
    fn dismiss_by_press_off(&mut self) -> bool {
        false
    }

    /// Whether this subtree presents a modal still drawn (arriving, open or leaving): the counterpart
    /// of [`Widget::dismiss_presented_modal`].
    fn presents_modal(&self) -> bool {
        defaults::presents_modal(self.modal_capture(), &|visit| self.for_each_child(visit))
    }

    /// True if this subtree's structural composition changed since the last frame; reading clears it.
    fn take_structure_dirty(&mut self) -> bool {
        defaults::take_structure_dirty(self.children_mut())
    }

    /// [`Self::take_structure_dirty`], saying whether the frame's damage can still describe the rebuild
    /// ([`StructureChange::Described`]).
    fn take_structure_change(&mut self) -> StructureChange {
        StructureChange::of(self.take_structure_dirty())
    }

    /// The host skipped the frame it laid this widget's tree out in, because the tree would not
    /// settle (`why`). A window that cannot draw its app's page shows its shared error state
    /// instead of leaving the person the frame before it. Whether this changed what the widget
    /// shows: the host then builds the tree again and draws what replaced it.
    fn layout_failed(&mut self, _why: &str) -> bool {
        false
    }

    /// This widget's own layout node while the widgets under it are laid out again in place, in it, by
    /// the coming [`Self::remount_children`]: it then names none of them through
    /// [`Self::for_each_layout_child`], and the host lets go of every node under this one, as their
    /// widgets may be gone.
    #[doc(hidden)]
    fn relaid_layout_node(&self) -> Option<NodeId> {
        None
    }

    /// Carry out a [`StructureChange::Children`] this widget or one under it reported, in the retained
    /// layout tree, through `remount` (see [`remount`]).
    fn remount_children(&mut self, remount: &mut Remount<'_>) -> bool {
        self.children_mut()
            .into_iter()
            .all(|child| child.remount_children(remount))
    }

    /// Work already requested by this view whose completion will replace a placeholder.
    fn has_pending_visual_work(&self) -> bool {
        defaults::has_pending_visual_work(&|visit| self.for_each_child(visit))
    }

    /// Temporary feedback currently presented, such as a save acknowledgement.
    fn has_transient_feedback(&self) -> bool {
        defaults::has_transient_feedback(self.children())
    }

    /// Default `false` (clean).
    fn needs_redraw(&self) -> bool {
        defaults::needs_redraw(&|visit| self.for_each_child(visit))
    }

    /// Logical-pixel bounds whose visual output differs from the last frame.
    fn collect_damage(&self, regions: &mut Vec<vello::kurbo::Rect>) {
        if self.needs_redraw() || self.needs_animation_frame() {
            regions.push(self.get_rect());
        }
    }

    /// Whether, after this frame's draw, this widget's own [`Self::collect_damage`] covers every pixel
    /// a relayout changed by moving or resizing its layout box: a host that repaints where moved
    /// widgets were and are may then leave this widget's box to it (its children's boxes still count).
    fn damage_covers_own_box(&self) -> bool {
        false
    }

    /// Called after this widget's scene lands in the composed frame, to clear a `dirty` flag: paint
    /// only, never layout dirt ([`Self::is_layout_dirty`]).
    fn mark_drawn(&mut self) {
        defaults::mark_drawn(self.children_mut());
    }

    /// Rest this widget's children after a frame drew them, for a widget that keeps its own dirty flag:
    /// it clears the flag itself, then calls this.
    fn mark_children_drawn(&mut self) {
        defaults::mark_drawn(self.children_mut());
    }

    /// Release retained encoded-scene storage in this subtree without marking its visual/model state
    /// dirty.
    fn release_scene_cache(&mut self) {
        defaults::release_scene_cache(self.children_mut());
    }

    /// Default `true`; widgets with a fixed intrinsic size should override to `false` unless a
    /// size-affecting mutation landed. A widget that places children answers from them: it asks
    /// layout when one of them does, and it asks nothing when it holds none, since there is no
    /// size of its own to solve.
    fn is_layout_dirty(&self) -> bool {
        defaults::is_layout_dirty(&|visit| self.for_each_child(visit))
    }

    /// Whether this widget composes its children from the size it was last allocated (it reads its own
    /// rect while building its layout: a compact layout under a width, a count of columns, an inset
    /// from a drawer).
    fn composition_follows_allocation(&self) -> bool {
        false
    }

    /// Whether a `layout_dirty` frame needs taffy to **re-solve** sizes (`compute_layout`) rather than
    /// just reposition already-solved boxes.
    fn layout_needs_measure(&self) -> bool {
        defaults::layout_needs_measure(&|visit| self.for_each_child(visit))
            .unwrap_or_else(|| self.is_layout_dirty())
    }

    /// Meet the measure request [`Self::layout_needs_measure`] just reported: the solver asking is
    /// measuring this widget's node now, so whatever its geometry depended on is read in this pass.
    fn layout_measured(&mut self) {}

    /// Everything this widget paints, children included; [`draw_child`] skips the draw when it misses
    /// the viewport.
    fn paint_bounds(&self) -> vello::kurbo::Rect {
        self.get_rect()
    }

    /// **Top-layer pass**, run once after the whole `draw` recursion, so anything emitted here
    /// composites above every sibling regardless of tree order — the toolkit's overlay mechanism for
    /// content that escapes its layout box (an open [`Dropdown`], a popover).
    fn draw_overlay(&mut self, ctx: &mut DrawCtx<'_>) {
        defaults::draw_overlay(self.children_mut(), ctx);
    }
}
