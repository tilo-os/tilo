//! `MediaTransport`: what is playing and the controls that steer it, as one band of real controls —
//! art and song, like and lyrics, shuffle, previous, play/pause, next and repeat over the scrubber,
//! the queue and the volume.
//!
//! Playback belongs to the window, not to the page open, so the transport is meant for
//! [`NavShell::bottom_band`](crate::widget::NavShell::bottom_band): it spans the window under every
//! column.
//!
//! The app's player is the one truth. It declares what plays through a [`TransportFeed`]
//! ([`TransportFeed::show`], cheap when nothing changed) and hands in the actions the controls
//! invoke ([`TransportActions`]): each one runs one of the app's own resource actions, as an agent
//! invoking it would, so what the person presses is never a callback beside the app's actions. A
//! control the app hands no action for is not there. What only changes what the window shows (the
//! queue, the lyrics, the compact form's More menu, the art) and a swipe across the band come back
//! as [`TransportEvent`]s ([`TransportFeed::take_events`]). The transport keeps nothing of its own
//! but where the knob is while a finger or the pointer holds it.
//!
//! Two forms, chosen by width: **wide** puts the song on the left, the transport centred over the
//! scrubber, the queue and volume on the right; **compact** (narrower than two large media cards)
//! puts the song beside previous, play and next, with the volume and a More button the app answers
//! with a menu. The volume is reachable at every width, a slider where it fits and else a speaker
//! button whose popover holds it; the art opens what plays when the app says what that is
//! ([`TransportState::opens`]), and a horizontal swipe across the band skips a song. A control the
//! app leaves out (a local file can't be liked) is not there at all, and everything rests disabled
//! while nothing can play.
//! ```ignore
//! let transport = TransportFeed::new();
//! let actions = TransportActions { play_pause: Some(play_pause), ..TransportActions::default() };
//! let shell = NavShell::new().bottom_band(Box::new(MediaTransport::new(&transport, actions)));
//! // each sync:
//! transport.show(TransportState { title, playing, .. });
//! for event in transport.take_events() { /* show the queue, the lyrics, a menu */ }
//! ```

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use taffy::{NodeId, Size, TaffyTree};
use vello::kurbo::{Point, Rect};
use vello::peniko::ImageData;

use tilo_ui_base::ColorCompat as _;
use tilo_ui_base::component::Event;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::paint::PaintCtx;

use crate::widget::media_card::MediaSize;
use crate::widget::now_playing::{Song, SongFace};
use tilo_actions::ActionBinding;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;

use crate::{widget::Slider, widget::SliderFace, widget::When};
use tilo_ui_base::{
    widget::Element, widget::Manual, widget::ManualContext, widget::TaffyTreeExt, widget::Widget,
    widget::WidgetLayoutError,
};
use tilo_ui_controls::{
    widget::Button, widget::ControlSize, widget::PanelAlign, widget::PopoverSide,
    widget::TransportControl,
};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

/// The song's art in the transport.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum TransportArt {
    #[default]
    None,
    Placeholder,
    Image(ImageData),
    Picture(crate::widget::PictureSource),
}

/// What a repeat control repeats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransportRepeat {
    #[default]
    Off,
    All,
    One,
}

tilo_ui_base::choice!(TransportRepeat, "TransportRepeat", {
    Off => "off",
    All => "all",
    One => "one",
});

/// What plays, as the app's player has it: everything the transport shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransportState {
    pub controls_only: bool,
    pub title: String,
    /// Who it is by, or why it can't play.
    pub subtitle: String,
    /// The subtitle says why it can't play: it reads as an error.
    pub error: bool,
    pub art: TransportArt,
    pub art_name: String,
    pub opens: Option<String>,
    pub playing: bool,
    pub idle: bool,
    pub position_ms: f64,
    pub duration_ms: f64,
    pub volume: f64,
    /// The machine's level was read: a band whose volume it does not know offers no control for
    /// it, rather than a level it would be making up.
    pub volume_known: bool,
    pub shuffle: Option<bool>,
    pub repeat: Option<TransportRepeat>,
    pub liked: Option<bool>,
    pub lyrics: Option<bool>,
    pub queue: Option<bool>,
    pub more: bool,
}

/// The app's actions the transport's controls invoke, each through the resource/action
/// API.
#[derive(Clone, Default)]
pub struct TransportActions {
    pub play_pause: Option<ActionBinding<()>>,
    pub previous: Option<ActionBinding<()>>,
    pub next: Option<ActionBinding<()>>,
    pub shuffle: Option<ActionBinding<()>>,
    pub repeat: Option<ActionBinding<()>>,
    pub like: Option<ActionBinding<()>>,
    pub mute: Option<ActionBinding<()>>,
    /// Go to a fraction (`0..=1`) of the song, once the scrubber is let go.
    pub seek: Option<ActionBinding<f64>>,
    pub volume: Option<ActionBinding<f64>>,
}

/// What the person asked for that changes what the window shows, rather than what plays
/// ([`TransportActions`]), and the swipe across the band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransportEvent {
    Previous,
    Next,
    Lyrics,
    Queue,
    More(Rect),
    OpenPlaying,
}

/// What this module's own tests measure and paint with, which the widget tests
/// that live in `tilo-ui-app` read too: the type as the module defines it, at a
/// visibility a test outside the crate can name.
pub(crate) mod metrics_local {
    #[cfg(any(test, feature = "test-support"))]
    use super::{CHILDREN, Rect, TransportState, layout};
    use super::{MediaSize, TextRole, Theme};
    use tilo_ui_controls::{
        widget::ButtonFace, widget::ControlSize, widget::TransportControl, widget::TransportFace,
    };

    /// How wide a band is, which picks the controls it shows.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum Form {
        Compact,
        /// Wide, with the volume a mute toggle only.
        #[default]
        Wide,
        WideWithVolume,
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Metrics {
        pub control: f64,
        /// The side the glyph inside a regular control takes: the ink a trailing icon's face
        /// reaches past, so an edge reads on the band's inset rather than its face's.
        pub glyph: f64,
        pub play: f64,
        pub skip: f64,
        pub caption: f64,
        pub song: f64,
        pub time: f64,
        pub large: f64,
        pub small: f64,
        pub group: f64,
        pub section: f64,
        pub sibling: f64,
        pub related: f64,
        pub tight: f64,
        pub swipe: f64,
        /// The square a control takes where a person reaches it: a finger's minimum target, which
        /// the controls themselves grow to. Zero where the band was laid out without one, as this
        /// module's own tests lay it out.
        pub target: f64,
    }

    impl Metrics {
        pub fn of(theme: &Theme) -> Self {
            let rhythm = &theme.tokens.spacing.rhythm;
            let line = |role| f64::from(theme.text(role).line_height_px());
            Self {
                control: ButtonFace::height(ControlSize::Regular, theme),
                glyph: ButtonFace::glyph(ControlSize::Regular, theme),
                play: TransportFace::side(TransportControl::PlayPause { playing: false }, theme),
                skip: TransportFace::side(TransportControl::Next, theme),
                caption: line(TextRole::Caption),
                // The title and the line under it, with the gap a stack of the two keeps
                // between them: the rect the song is given holds both without running over.
                song: line(TextRole::Body)
                    + line(TextRole::Caption)
                    + f64::from(rhythm.tight) / 2.0,
                time: 0.0,
                large: MediaSize::Large.extent(theme),
                small: MediaSize::Small.extent(theme),
                group: f64::from(rhythm.group),
                section: f64::from(rhythm.section),
                sibling: f64::from(rhythm.sibling),
                related: f64::from(rhythm.related),
                tight: f64::from(rhythm.tight),
                swipe: 2.0 * f64::from(theme.tokens.metrics.min_pointer_target),
                target: 0.0,
            }
        }

        /// The side a control takes: the theme's, grown to the square a finger reaches for where
        /// the pointer is coarse, as the control itself grows there.
        pub fn control_side(&self) -> f64 {
            self.control.max(self.target)
        }

        /// How far a control's own edge stands from the ink at its middle: a trailing icon's face
        /// reaches this far past its glyph, so the band moves the face out by it to put the glyph
        /// on the band's inset.
        pub fn ink_pad(&self) -> f64 {
            ((self.control_side() - self.glyph) / 2.0).max(0.0)
        }

        /// The scrubber's row: a caption line, never under a comfortable
        /// pointer target.
        pub fn scrub(&self) -> f64 {
            self.caption
                .max(self.section + self.related)
                .max(self.target)
        }

        pub fn form(&self, width: f64) -> Form {
            if width < 2.0 * self.large {
                Form::Compact
            } else if width < 3.0 * self.large {
                Form::Wide
            } else {
                Form::WideWithVolume
            }
        }

        pub fn top(&self, form: Form) -> f64 {
            let control = self.control_side().max(self.play);
            if form == Form::Compact {
                control.max(self.song)
            } else {
                control
            }
        }

        pub fn height(&self, form: Form) -> f64 {
            let controls = self.control_side().max(self.play);
            let side = self.section;
            if form == Form::Compact {
                // The cover and the words stand on their own line, the controls centred under
                // them, and the rail under those. Every edge keeps the same inset, so the band
                // reads as one plate rather than more air at its foot than its head.
                2.0 * side + self.top(form) + self.related + controls + self.tight + self.scrub()
            } else {
                2.0 * side + self.top(form) + self.tight + self.scrub()
            }
        }
    }
    /// The bands a transport lays its controls in at `width`: what a test outside this crate
    /// reads.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn layout_for_test(
        state: &TransportState,
        handed: &[bool; CHILDREN],
        m: &Metrics,
        width: f64,
    ) -> (Form, [Rect; CHILDREN], f64) {
        let (band, rects, height) = layout(state, handed, m, width);
        (band.form, rects, height)
    }
}
use metrics_local::{Form, Metrics};

/// Both the layout and the interactive tree follow the same fit decision.
/// A caller with a More menu already owns its compact actions. Otherwise
/// keep the playback modes beside play, and tools beside the track name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Band {
    form: Form,
    modes: bool,
    like: bool,
    queue: bool,
    lyrics: bool,
}

impl Band {
    fn fit(state: &TransportState, handed: &[bool; CHILDREN], m: &Metrics, width: f64) -> Self {
        let form = m.form(width);
        if form != Form::Compact || state.more {
            return Self {
                form,
                ..Self::default()
            };
        }
        let inner = width - 2.0 * m.section;
        let control = m.control_side();
        let play = m.play.max(m.target);
        let skip = m.skip.max(m.target);
        let modes = inner >= play + 2.0 * (skip + m.related + control + m.tight);
        // Preserve a full cover and a readable title even on a touch screen.
        let mut room = if state.controls_only {
            inner
        } else {
            inner - m.top(form) - m.related - m.small * 0.75
        };
        let mut reserve = |index: usize, offered: bool| {
            if !handed[index] || !offered || room < control + m.tight {
                return false;
            }
            room -= control + m.tight;
            true
        };
        if state.controls_only {
            reserve(MORE, state.more);
        }
        reserve(VOLUME_MENU, state.volume_known);
        let queue = reserve(QUEUE, state.queue.is_some());
        let like = reserve(LIKE, state.liked.is_some());
        let lyrics = reserve(LYRICS, state.lyrics.is_some());
        Self {
            form,
            modes,
            like,
            queue,
            lyrics,
        }
    }
}

#[derive(Default)]
struct Shared {
    state: RefCell<TransportState>,
    revision: Cell<u64>,
    events: RefCell<Vec<TransportEvent>>,
    metrics: Cell<Metrics>,
    form: Cell<Band>,
    more: Cell<Rect>,
    origin: Cell<Point>,
    placed: Cell<[Rect; CHILDREN]>,
    handed: Cell<[bool; CHILDREN]>,
    song: RefCell<SongFace>,
    scrub: Cell<Option<f64>>,
    art_lent: Cell<bool>,
    /// The square a control takes where the person reaches it, as the widgets inside the band are
    /// reached: a finger's minimum target, zero while no band has been told one.
    target: Cell<f64>,
}

impl Shared {
    fn push(&self, event: TransportEvent) {
        self.events.borrow_mut().push(event);
    }

    /// How the band is reached: the controls inside it grow to the pointer's minimum target where
    /// the pointer is coarse, so what the band lays out grows with them.
    fn note_reach(&self, environment: tilo_ui_base::interaction::InteractionEnvironment) {
        self.target.set(f64::from(environment.minimum_target()));
    }

    fn follow_song(&self, theme: &Theme, now: tilo_process_services::time::Instant) {
        let song = song_of(&self.state.borrow());
        self.song.borrow_mut().show(&song, theme.motion(), now);
    }

    /// Asked while a frame lays out, so it reads at the frame's instant, as every motion that sizes
    /// or places what it moves does.
    fn song_moving(&self) -> bool {
        self.song
            .borrow()
            .is_moving(tilo_ui_base::motion::frame_now())
    }

    fn follow_art(&self) -> bool {
        let picture = match &self.state.borrow().art {
            TransportArt::Picture(picture) => picture.clone(),
            _ => return false,
        };
        let Some(image) = crate::pictures::Pictures::window().get(&picture) else {
            return false;
        };
        self.state.borrow_mut().art = TransportArt::Image(image.clone());
        self.song.borrow_mut().stand_art(TransportArt::Image(image));
        self.revision.set(self.revision.get().wrapping_add(1));
        true
    }

    fn caption(&self, side: Caption) -> String {
        let state = self.state.borrow();
        if state.idle {
            return String::new();
        }
        match side {
            Caption::Elapsed => time(
                self.scrub
                    .get()
                    .map_or(state.position_ms, |held| held * state.duration_ms),
            ),
            Caption::Total => time(state.duration_ms),
        }
    }
}

fn song_of(state: &TransportState) -> Song {
    Song {
        title: state.title.clone(),
        subtitle: state.subtitle.clone(),
        detail: String::new(),
        error: state.error,
        art: state.art.clone(),
        art_name: state.art_name.clone(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Caption {
    Elapsed,
    Total,
}

/// Where an app declares what plays and takes what the person asked for.
#[derive(Clone, Default)]
pub struct TransportFeed(Rc<Shared>);

impl TransportFeed {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Show `state`.
    pub fn show(&self, state: TransportState) {
        if *self.0.state.borrow() == state {
            return;
        }
        *self.0.state.borrow_mut() = state;
        self.0.revision.set(self.0.revision.get().wrapping_add(1));
    }

    /// What the transport shows.
    #[must_use]
    pub fn shown(&self) -> TransportState {
        self.0.state.borrow().clone()
    }

    /// What the person asked for since the last call, in order.
    #[must_use]
    pub fn take_events(&self) -> Vec<TransportEvent> {
        std::mem::take(&mut *self.0.events.borrow_mut())
    }

    /// Where the art stands in the window, while it is there: what a page showing the song
    /// large zooms from and back to.
    #[must_use]
    pub fn art_rect(&self) -> Option<Rect> {
        let art = self.0.placed.get()[ART];
        (art.width() > 0.0).then(|| art + self.0.origin.get().to_vec2())
    }

    /// The corners of the band's art.
    #[must_use]
    pub fn art_radius(theme: &Theme) -> f64 {
        f64::from(theme.tokens.radii.control)
    }

    /// The song as the band shows it.
    #[must_use]
    pub fn song(&self) -> Song {
        song_of(&self.0.state.borrow())
    }

    /// Whether a page has the cover in flight to or from it: while it does, the band leaves
    /// the art's place empty, so one cover moves, not two.
    pub fn lend_art(&self, lent: bool) {
        if self.0.art_lent.replace(lent) != lent {
            self.0.revision.set(self.0.revision.get().wrapping_add(1));
        }
    }
}

struct Follow<W> {
    widget: W,
    shared: Rc<Shared>,
    seen: Option<u64>,
    fresh: bool,
    apply: fn(&mut W, &TransportState) -> bool,
}

impl<W: Widget + 'static> Follow<W> {
    fn new(widget: W, shared: &Rc<Shared>, apply: fn(&mut W, &TransportState) -> bool) -> Self {
        let mut follow = Self {
            widget,
            shared: shared.clone(),
            seen: None,
            fresh: false,
            apply,
        };
        follow.follow();
        follow
    }

    fn follow(&mut self) -> bool {
        let revision = self.shared.revision.get();
        if self.seen == Some(revision) {
            return false;
        }
        self.seen = Some(revision);
        self.fresh |= (self.apply)(&mut self.widget, &self.shared.state.borrow());
        true
    }
}

impl<W: Widget + 'static> tilo_ui_base::widget::Decorator for Follow<W> {
    type Inner = W;

    fn inner(&self) -> &W {
        &self.widget
    }

    fn inner_mut(&mut self) -> &mut W {
        &mut self.widget
    }

    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        self.follow();
        self.widget.sync(state, path);
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let followed = self.follow();
        self.widget.update(state, path) | followed
    }

    fn needs_redraw(&self) -> bool {
        self.fresh || (self.widget.needs_redraw() || self.widget.needs_animation_frame())
    }

    fn mark_drawn(&mut self) {
        self.fresh = false;
        self.widget.mark_drawn();
    }
}

struct Art {
    shared: Rc<Shared>,
    report: Option<Rc<dyn Fn()>>,
    seen: Option<u64>,
    rect: Rect,
    dirty: bool,
    pressed: bool,
    focused: bool,
    cursor: Point,
}

impl Art {
    fn opens(&self) -> Option<String> {
        self.shared.state.borrow().opens.clone()
    }

    fn open(&self) {
        if let Some(report) = &self.report {
            report();
        }
        if self.opens().is_some() {
            self.shared.push(TransportEvent::OpenPlaying);
        }
    }
}

impl Widget for Art {
    /// The band it stands in places it: it asks for no layout of its own.
    fn is_layout_dirty(&self) -> bool {
        false
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        taffy.widget_leaf(taffy::Style::default(), node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.dirty |= rect != self.rect;
        self.rect = rect;
    }

    fn update(
        &mut self,
        _: &tilo_ui_base::widget::AppModel,
        _: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let followed = self.shared.follow_art();
        let revision = self.shared.revision.get();
        if self.seen == Some(revision) {
            return followed;
        }
        self.seen = Some(revision);
        self.dirty = true;
        true
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        if self.rect.width() <= 0.0 {
            return;
        }
        let now = tilo_ui_base::motion::frame_now();
        self.shared.follow_song(theme, now);
        if self.shared.art_lent.get() {
            return;
        }
        let radius = TransportFeed::art_radius(theme);
        let ctx = &mut PaintCtx::new(scene, transform, text, theme);
        self.shared
            .song
            .borrow()
            .paint_art(ctx, self.rect, radius, now);
    }

    fn needs_redraw(&self) -> bool {
        self.dirty || self.shared.song_moving()
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
    }

    fn needs_animation_frame(&self) -> bool {
        self.shared.song_moving()
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn name(&self) -> &'static str {
        "TransportArt"
    }

    fn test_id(&self) -> Option<&str> {
        Some("transport.art")
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if self.opens().is_none() {
            self.pressed = false;
            return;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => self.cursor = ctx.logical(position),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let inside = self.rect.contains(self.cursor);
                match state {
                    ElementState::Pressed => {
                        self.pressed = inside;
                        if inside {
                            *ctx.focus_target = Some(ctx.node_id);
                            *ctx.handled = true;
                        }
                    }
                    ElementState::Released => {
                        if std::mem::take(&mut self.pressed) && inside {
                            self.open();
                            *ctx.handled = true;
                        }
                    }
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(NamedKey::Enter | NamedKey::Space),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } if self.focused => {
                self.open();
                *ctx.handled = true;
            }
            _ => {}
        }
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        (self.opens().is_some() && self.rect.contains(point))
            .then_some(winit::window::CursorIcon::Pointer)
    }

    fn is_focusable(&self) -> bool {
        self.opens().is_some()
    }

    fn set_focus(&mut self, focused: bool) {
        self.dirty |= self.focused != focused;
        self.focused = focused;
    }

    fn is_focused(&self) -> bool {
        self.focused
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _root: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        if *action == tilo_ui_base::a11y::Action::Activate && self.opens().is_some() {
            self.open();
            return true;
        }
        false
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let name = self.opens()?;
        Some(
            AccessNode::new(Role::Button)
                .with_name(name)
                .with_state(AccessState::new().focusable(true).focused(self.focused)),
        )
    }
}

struct SongLines {
    shared: Rc<Shared>,
    seen: Option<u64>,
    rect: Rect,
    dirty: bool,
}

impl Widget for SongLines {
    /// The band it stands in places it: it asks for no layout of its own.
    fn is_layout_dirty(&self) -> bool {
        false
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        taffy.widget_leaf(taffy::Style::default(), node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.dirty |= rect != self.rect;
        self.rect = rect;
    }

    fn update(
        &mut self,
        _: &tilo_ui_base::widget::AppModel,
        _: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let revision = self.shared.revision.get();
        if self.seen == Some(revision) {
            return false;
        }
        self.seen = Some(revision);
        self.dirty = true;
        true
    }

    fn needs_redraw(&self) -> bool {
        self.dirty || self.shared.song_moving()
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        if self.rect.width() <= 0.0 {
            return;
        }
        let now = tilo_ui_base::motion::frame_now();
        self.shared.follow_song(theme, now);
        let ctx = &mut PaintCtx::new(scene, transform, text, theme);
        self.shared
            .song
            .borrow()
            .paint_lines(ctx, self.rect, None, now);
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
    }

    fn needs_animation_frame(&self) -> bool {
        self.shared.song_moving()
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn name(&self) -> &'static str {
        "TransportSong"
    }

    fn test_id(&self) -> Option<&str> {
        Some("transport.song")
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        let state = self.shared.state.borrow();
        let song = song_of(&state);
        let spoken = crate::widget::TextStackFace::new(&song.title)
            .secondary(&song.subtitle)
            .spoken();
        Some(AccessNode::new(Role::StaticText).with_name(spoken))
    }
}

fn triggered_children(
    shared: &Rc<Shared>,
    triggers: &TransportTriggers,
    open: Option<Event>,
) -> Vec<Element> {
    let mut parts: Vec<Element> = children(shared, &TransportActions::default());
    parts[ART] = Box::new(Art {
        shared: shared.clone(),
        report: open.map(event_report),
        seen: None,
        rect: Rect::ZERO,
        dirty: true,
        pressed: false,
        focused: false,
        cursor: Point::ZERO,
    });
    if let Some(event) = &triggers.like {
        parts[LIKE] = Box::new(Follow::new(
            event_button(
                "transport.like",
                Icon::Heart,
                &tilo_ui_base::i18n::widget_format("media-like", &[]),
                Some(event),
            ),
            shared,
            like_face,
        ));
    }
    if let Some(event) = &triggers.lyrics {
        parts[LYRICS] = Box::new(Follow::new(
            event_button(
                "transport.lyrics",
                Icon::Captions,
                &tilo_ui_base::i18n::widget_format("media-lyrics", &[]),
                Some(event),
            ),
            shared,
            |b, state| toggle(b, state.lyrics, false),
        ));
    }
    if let Some(event) = &triggers.shuffle {
        parts[SHUFFLE] = Box::new(Follow::new(
            event_button(
                "transport.shuffle",
                Icon::Shuffle,
                &tilo_ui_base::i18n::widget_format("media-shuffle", &[]),
                Some(event),
            ),
            shared,
            |b, state| toggle(b, state.shuffle, state.idle),
        ));
    }
    if let Some(event) = &triggers.previous {
        parts[PREVIOUS] = Box::new(Follow::new(
            event_transport(
                "transport.previous",
                TransportControl::Previous,
                Some(event),
            ),
            shared,
            |b, state| {
                b.set_enabled(!state.idle);
                false
            },
        ));
    }
    if let Some(event) = &triggers.play_pause {
        parts[PLAY] = Box::new(Follow::new(
            event_transport(
                "transport.play",
                TransportControl::PlayPause { playing: false },
                Some(event),
            ),
            shared,
            |b, state| {
                b.set_transport(TransportControl::PlayPause {
                    playing: state.playing,
                });
                b.set_enabled(!state.idle);
                false
            },
        ));
    }
    if let Some(event) = &triggers.next {
        parts[NEXT] = Box::new(Follow::new(
            event_transport("transport.next", TransportControl::Next, Some(event)),
            shared,
            |b, state| {
                b.set_enabled(!state.idle);
                false
            },
        ));
    }
    if let Some(event) = &triggers.repeat {
        parts[REPEAT] = Box::new(Follow::new(
            event_button(
                "transport.repeat",
                Icon::Repeat,
                &tilo_ui_base::i18n::widget_format("media-repeat", &[]),
                Some(event),
            ),
            shared,
            |b, state| {
                let repeat = state.repeat.unwrap_or_default();
                let (icon, key) = match repeat {
                    TransportRepeat::One => (Icon::Repeat1, "media-repeat-one"),
                    TransportRepeat::All => (Icon::Repeat, "media-repeat-all"),
                    TransportRepeat::Off => (Icon::Repeat, "media-repeat"),
                };
                let name = tilo_ui_base::i18n::widget_format(key, &[]);
                b.set_icon(icon);
                b.set_accessible_name(&name);
                b.set_tooltip(Some(name));
                toggle(b, Some(repeat != TransportRepeat::Off), state.idle)
            },
        ));
    }
    let seek = triggers.seek.clone();
    if seek.is_none() {
        // Nothing can move the place (a locked screen): the rail only reads it, with no thumb,
        // no focus and nothing to hold.
        parts[SCRUBBER] = Box::new(Rail {
            shared: shared.clone(),
            rect: Rect::ZERO,
            dirty: true,
        });
    } else {
        parts[SCRUBBER] = Box::new(Scrubber {
            slider: Follow::new(
                event_slider(
                    Slider::from_state(&tilo_ui_base::LocalState::new(0.0))
                        .with_id("transport.position")
                        .with_accessible_name(&tilo_ui_base::i18n::widget_format(
                            "media-position",
                            &[],
                        ))
                        .value_text({
                            let shared = shared.clone();
                            move |fraction| time(fraction * shared.state.borrow().duration_ms)
                        })
                        .reads_out_while_held()
                        .commits_on_release(),
                    seek.as_ref(),
                ),
                shared,
                |slider, state| {
                    let before = (slider.value(), slider.is_enabled());
                    slider.set_enabled(!state.idle);
                    if !slider.is_held() {
                        let fraction = if state.duration_ms > 0.0 {
                            (state.position_ms / state.duration_ms).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        slider.set_value(fraction);
                    }
                    (before.0 - slider.value()).abs() > f64::EPSILON
                        || before.1 != slider.is_enabled()
                },
            ),
        });
    }
    if let Some(event) = &triggers.queue {
        parts[QUEUE] = Box::new(Follow::new(
            event_button(
                "transport.queue",
                Icon::ListMusic,
                &tilo_ui_base::i18n::widget_format("media-queue", &[]),
                Some(event),
            ),
            shared,
            |b, state| toggle(b, state.queue, false),
        ));
    }
    if let Some(event) = &triggers.mute {
        parts[MUTE] = Box::new(Follow::new(
            event_button(
                "transport.mute",
                Icon::Volume2,
                &tilo_ui_base::i18n::widget_format("media-mute", &[]),
                Some(event),
            ),
            shared,
            |b, state| {
                let muted = state.volume <= 0.0;
                b.set_icon(speaker(state.volume));
                let name = tilo_ui_base::i18n::widget_format(
                    if muted { "media-unmute" } else { "media-mute" },
                    &[],
                );
                b.set_accessible_name(&name);
                b.set_tooltip(Some(name));
                false
            },
        ));
    }
    let volume = triggers.volume.clone();
    parts[VOLUME] = Box::new(Follow::new(
        event_slider(
            Slider::from_state(&tilo_ui_base::LocalState::new(1.0))
                .with_id("transport.volume")
                .with_accessible_name(&tilo_ui_base::i18n::widget_format("media-volume", &[])),
            volume.as_ref(),
        ),
        shared,
        follow_volume,
    ));
    parts[VOLUME_MENU] = Box::new(Follow::new(
        Button::icon_only(
            "transport.volume-menu",
            Icon::Volume2,
            &tilo_ui_base::i18n::widget_format("media-volume", &[]),
        )
        .control_size(ControlSize::Regular)
        .with_popover(VolumePanel {
            slider: event_slider(
                Slider::from_state(&tilo_ui_base::LocalState::new(1.0))
                    .with_id("transport.volume-menu.slider")
                    .with_accessible_name(&tilo_ui_base::i18n::widget_format("media-volume", &[])),
                volume.as_ref(),
            ),
        })
        .side(PopoverSide::Above)
        .aligned(PanelAlign::Trailing),
        shared,
        |menu, state| {
            menu.button_mut().set_icon(speaker(state.volume));
            follow_volume(&mut menu.popover_mut().content_mut().slider, state)
        },
    ));
    let shared_for_presence = shared.clone();
    parts
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            let shared = shared_for_presence.clone();
            Box::new(When::new(part, move || {
                present(
                    index,
                    &shared.state.borrow(),
                    shared.form.get(),
                    &shared.handed.get(),
                )
            })) as Element
        })
        .collect()
}

fn event_report(event: Event) -> Rc<dyn Fn()> {
    let run: std::cell::RefCell<Box<dyn FnMut()>> = std::cell::RefCell::new(match event {
        Event::Action(binding) => {
            let mut emitter =
                tilo_ui_base::widget::ActionEmitter::new(tilo_ui_controls::Bind::bound(binding));
            Box::new(move || {
                if let Err(error) = emitter.emit(()) {
                    tracing::warn!(%error, "a transport control's action refused its arguments");
                }
            })
        }
        Event::View(intent) => {
            let sender = intent.sender();
            Box::new(sender)
        }
        Event::None => Box::new(|| {}),
    });
    Rc::new(move || {
        if let Ok(mut run) = run.try_borrow_mut() {
            (*run)();
        }
    })
}

struct TimeLabel {
    shared: Rc<Shared>,
    side: Caption,
    rect: Rect,
    drawn: Option<String>,
}

impl Widget for TimeLabel {
    /// The band it stands in places it: it asks for no layout of its own.
    fn is_layout_dirty(&self) -> bool {
        false
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        taffy.widget_leaf(taffy::Style::default(), node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        if rect != self.rect {
            self.drawn = None;
        }
        self.rect = rect;
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        let label = self.shared.caption(self.side);
        if !label.is_empty() {
            let style = theme.text(TextRole::Caption).numeric();
            let (width, height) = text.measure_style(&label, None, &style);
            // The elapsed time starts at the plate's own inset, beside the rail it reads against,
            // and the total ends there: each label sits on its side of the rail.
            let x = match self.side {
                Caption::Elapsed => self.rect.x0,
                Caption::Total => self.rect.x1 - f64::from(width),
            };
            let y = self.rect.y0 + (self.rect.height() - f64::from(height)) / 2.0;
            text.draw_style(
                scene,
                &label,
                theme.text_dim,
                transform.pre_translate((x, y).into()),
                None,
                &style,
            );
        }
        self.drawn = Some(label);
    }

    fn needs_redraw(&self) -> bool {
        self.drawn.as_deref() != Some(self.shared.caption(self.side).as_str())
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn name(&self) -> &'static str {
        "TransportTime"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        let label = self.shared.caption(self.side);
        (!label.is_empty()).then(|| AccessNode::new(Role::StaticText).with_name(label))
    }
}

/// The rail a song's playhead rides: the track and the part played, without the knob a person
/// drags, since the screen behind the lock takes no scrub.
fn paint_track(
    scene: &mut vello::Scene,
    transform: vello::kurbo::Affine,
    theme: &Theme,
    rect: Rect,
    value: f64,
) {
    let track_rect = SliderFace::new(rect, value).track_rect();
    let track_radius = track_rect.height() / 2.0;
    let unfilled = theme.tokens.colors.intent.selection;
    let filled = theme.tokens.colors.intent.value_fill;
    let track_shape = vello::kurbo::RoundedRect::from_rect(track_rect, track_radius);
    scene.fill(
        vello::peniko::Fill::NonZero,
        transform,
        unfilled,
        None,
        &track_shape,
    );
    scene.stroke(
        &vello::kurbo::Stroke::new(1.0),
        transform,
        tilo_ui_base::surface::edge_on(unfilled),
        None,
        &track_shape,
    );
    let active = Rect::new(
        track_rect.x0,
        track_rect.y0,
        track_rect.x0 + value.clamp(0.0, 1.0) * track_rect.width(),
        track_rect.y1,
    );
    if active.width() > 0.0 {
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            filled,
            None,
            &vello::kurbo::RoundedRect::from_rect(active, track_radius),
        );
    }
}

struct Scrubber {
    slider: Follow<Slider>,
}

impl tilo_ui_base::widget::Decorator for Scrubber {
    type Inner = Follow<Slider>;

    fn inner(&self) -> &Follow<Slider> {
        &self.slider
    }

    fn inner_mut(&mut self) -> &mut Follow<Slider> {
        &mut self.slider
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        Widget::handle_event(&mut self.slider, event, ctx);
        let slider = &self.slider.widget;
        self.slider
            .shared
            .scrub
            .set(slider.is_held().then(|| slider.value()));
    }
}

/// A rail that only reads the place in a song: what a band without a seek action shows where a
/// slider would stand, with no thumb, no focus and nothing to hold.
struct Rail {
    shared: Rc<Shared>,
    rect: Rect,
    dirty: bool,
}

impl Rail {
    fn fraction(&self) -> f64 {
        let state = self.shared.state.borrow();
        if state.duration_ms > 0.0 {
            (state.position_ms / state.duration_ms).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

impl Widget for Rail {
    /// The band it stands in places it: it asks for no layout of its own.
    fn is_layout_dirty(&self) -> bool {
        false
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        taffy.widget_leaf(taffy::Style::default(), node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.dirty |= rect != self.rect;
        self.rect = rect;
    }

    fn update(
        &mut self,
        _: &tilo_ui_base::widget::AppModel,
        _: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        self.dirty = true;
        true
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, _text, theme, mut env) = ctx.parts();
        if self.rect.width() <= 0.0 || self.rect.height() <= 0.0 {
            return;
        }
        paint_track(scene, transform, theme, self.rect, self.fraction());
    }

    fn needs_redraw(&self) -> bool {
        self.dirty
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn name(&self) -> &'static str {
        "TransportRail"
    }

    fn test_id(&self) -> Option<&str> {
        Some("transport.rail")
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a fraction of 100 rounds to a whole percent, from 0 to 100"
        )]
        let percent = (self.fraction() * 100.0).round() as i64;
        Some(
            AccessNode::new(Role::ProgressBar)
                .with_name(tilo_ui_base::i18n::widget_format("media-position", &[]))
                .with_value(format!("{percent}%")),
        )
    }
}

#[cfg(not(any(test, feature = "test-support")))]
const ART: usize = 0;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub const ART: usize = 0;
#[cfg(not(any(test, feature = "test-support")))]
const SONG: usize = 1;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub const SONG: usize = 1;
const LIKE: usize = 2;
const LYRICS: usize = 3;
const SHUFFLE: usize = 4;
const PREVIOUS: usize = 5;
#[cfg(not(any(test, feature = "test-support")))]
const PLAY: usize = 6;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub const PLAY: usize = 6;
const NEXT: usize = 7;
const REPEAT: usize = 8;
#[cfg(not(any(test, feature = "test-support")))]
const ELAPSED: usize = 9;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub const ELAPSED: usize = 9;
#[cfg(not(any(test, feature = "test-support")))]
const SCRUBBER: usize = 10;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub const SCRUBBER: usize = 10;
#[cfg(not(any(test, feature = "test-support")))]
const TOTAL: usize = 11;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub const TOTAL: usize = 11;
const QUEUE: usize = 12;
const MUTE: usize = 13;
const VOLUME: usize = 14;
const MORE: usize = 15;
const VOLUME_MENU: usize = 16;
const CHILDREN: usize = 17;

/// Which controls a band was handed, as a test outside this crate reads it.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn handed_for_test(actions: &TransportActions) -> [bool; CHILDREN] {
    handed(actions)
}

fn handed(actions: &TransportActions) -> [bool; CHILDREN] {
    std::array::from_fn(|index| match index {
        PLAY => actions.play_pause.is_some(),
        PREVIOUS => actions.previous.is_some(),
        NEXT => actions.next.is_some(),
        SHUFFLE => actions.shuffle.is_some(),
        REPEAT => actions.repeat.is_some(),
        LIKE => actions.like.is_some(),
        MUTE => actions.mute.is_some(),
        SCRUBBER => actions.seek.is_some(),
        VOLUME | VOLUME_MENU => actions.volume.is_some(),
        _ => true,
    })
}

fn present(index: usize, state: &TransportState, band: Band, handed: &[bool; CHILDREN]) -> bool {
    if state.controls_only && matches!(index, ART | SONG) {
        return false;
    }
    let form = band.form;
    // The rail is a reading, not only a control: a track whose length is known shows where it is
    // even where the lock screen hands nothing that could move it.
    if !handed[index] && index != SCRUBBER {
        return false;
    }
    // A track whose length nothing knows has no rail to stand on and no time to read: the band
    // shows what plays and who made it, and nothing of a position it cannot tell.
    if matches!(index, ELAPSED | SCRUBBER | TOTAL) && state.duration_ms <= 0.0 {
        return false;
    }
    // A level nothing read has no control to move: the band offers no volume for a machine whose
    // volume it does not know.
    if matches!(index, VOLUME | VOLUME_MENU) && !state.volume_known {
        return false;
    }
    let wide = form != Form::Compact;
    match index {
        // An empty cover is no cover: a narrow band keeps the room for the words that say what
        // plays, not for a blank tile.
        ART => {
            state.art != TransportArt::None
                && !(form == Form::Compact
                    && state.art == TransportArt::Placeholder
                    && state.art_name.trim().is_empty())
        }
        LIKE => (wide || band.like) && state.liked.is_some(),
        LYRICS => (wide || band.lyrics) && state.lyrics.is_some(),
        SHUFFLE => (wide || band.modes) && state.shuffle.is_some(),
        REPEAT => (wide || band.modes) && state.repeat.is_some(),
        QUEUE => (wide || band.queue) && state.queue.is_some(),
        VOLUME | MUTE => form == Form::WideWithVolume,
        VOLUME_MENU => form != Form::WideWithVolume,
        MORE => !wide && state.more,
        _ => true,
    }
}

const HOUR_MS: f64 = 3_600_000.0;

pub(crate) fn time(ms: f64) -> String {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a song's position in whole seconds, clamped at zero"
    )]
    let seconds = (ms.max(0.0) / 1000.0) as u64;
    tilo_ui_base::format::timecode(seconds)
}

fn bound(button: Button, action: Option<&ActionBinding<()>>) -> Button {
    match action {
        Some(action) => button.on_action(action.clone()),
        None => button,
    }
}

fn button(id: &str, icon: Icon, name: &str, action: Option<&ActionBinding<()>>) -> Button {
    bound(
        Button::icon_only(id, icon, name).control_size(ControlSize::Regular),
        action,
    )
}

fn view_button(
    id: &str,
    icon: Icon,
    name: &str,
    shared: &Rc<Shared>,
    event: TransportEvent,
) -> Button {
    let shared = shared.clone();
    Button::icon_only(id, icon, name)
        .control_size(ControlSize::Regular)
        .on_open(move || shared.push(event))
}

fn event_button(id: &str, icon: Icon, name: &str, event: Option<&Event>) -> Button {
    let button = Button::icon_only(id, icon, name).control_size(ControlSize::Regular);
    match event {
        Some(event) => {
            let event = event.clone();
            button.on_open(move || event.fire(None))
        }
        None => button,
    }
}

fn event_transport(id: &str, control: TransportControl, event: Option<&Event>) -> Button {
    match event {
        Some(event) => {
            let event = event.clone();
            Button::transport(id, control).on_open(move || event.fire(None))
        }
        None => Button::transport(id, control),
    }
}

fn event_slider(slider: Slider, event: Option<&Event>) -> Slider {
    match event {
        Some(event) => {
            let event = event.clone();
            slider.on_change(move |value| {
                event.fire(Some(tilo_ui_base::component::Value::Float(value)));
            })
        }
        None => slider,
    }
}

fn bound_slider(slider: Slider, action: Option<&ActionBinding<f64>>) -> Slider {
    match action {
        Some(action) => slider.on_action(action.clone()),
        None => slider,
    }
}

/// A toggle that is on while `on` holds, rests while idle.
/// The heart says whether the song is liked by its own fill, never by a
/// ground behind it: a filled heart is a liked song, an outline one is not.
fn like_face(button: &mut Button, state: &TransportState) -> bool {
    let liked = state.liked == Some(true) && !state.idle;
    let name =
        tilo_ui_base::i18n::widget_format(if liked { "media-unlike" } else { "media-like" }, &[]);
    button.set_accessible_name(&name);
    button.set_icon(if liked {
        Icon::HeartFilled
    } else {
        Icon::Heart
    });
    button.set_toggled(false);
    button.set_enabled(!state.idle);
    false
}

fn toggle(button: &mut Button, on: Option<bool>, idle: bool) -> bool {
    button.set_toggled(on == Some(true) && !idle);
    button.set_enabled(!idle);
    false
}

struct VolumePanel {
    slider: Slider,
}

impl tilo_ui_base::widget::Decorator for VolumePanel {
    type Inner = Slider;

    fn inner(&self) -> &Slider {
        &self.slider
    }

    fn inner_mut(&mut self) -> &mut Slider {
        &mut self.slider
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let node = self.slider.build_layout(taffy, theme, node_map);
        if let Ok(style) = taffy.style(node) {
            let mut style = style.clone();
            style.size.width = taffy::Dimension::length(tilo_ui_base::num::f32_of_f64(
                MediaSize::Large.extent(theme),
            ));
            let _ = taffy.set_style(node, style);
        }
        node
    }
}

/// Set a volume slider from the declared volume, unless it is held.
fn follow_volume(slider: &mut Slider, state: &TransportState) -> bool {
    let before = slider.value();
    if !slider.is_held() {
        slider.set_value(state.volume.clamp(0.0, 1.0));
    }
    (before - slider.value()).abs() > f64::EPSILON
}

fn speaker(volume: f64) -> Icon {
    if volume <= 0.0 {
        Icon::VolumeX
    } else {
        Icon::Volume2
    }
}

/// What each of a band's controls does, as a view gives them: the band reports what the
/// person pressed, and the view's action does the rest.
#[derive(Clone, Default)]
pub struct TransportTriggers {
    pub play_pause: Option<Event>,
    pub previous: Option<Event>,
    pub next: Option<Event>,
    pub shuffle: Option<Event>,
    pub repeat: Option<Event>,
    pub like: Option<Event>,
    pub mute: Option<Event>,
    pub seek: Option<Event>,
    pub volume: Option<Event>,
    pub lyrics: Option<Event>,
    pub queue: Option<Event>,
    pub open: Option<Event>,
}

fn children(shared: &Rc<Shared>, actions: &TransportActions) -> Vec<Element> {
    let parts: [Element; CHILDREN] = [
        Box::new(Art {
            shared: shared.clone(),
            report: None,
            seen: None,
            rect: Rect::ZERO,
            dirty: true,
            pressed: false,
            focused: false,
            cursor: Point::ZERO,
        }),
        Box::new(SongLines {
            shared: shared.clone(),
            seen: None,
            rect: Rect::ZERO,
            dirty: true,
        }),
        Box::new(Follow::new(
            button(
                "transport.like",
                Icon::Heart,
                &tilo_ui_base::i18n::widget_format("media-like", &[]),
                actions.like.as_ref(),
            ),
            shared,
            like_face,
        )),
        Box::new(Follow::new(
            view_button(
                "transport.lyrics",
                Icon::Captions,
                &tilo_ui_base::i18n::widget_format("media-lyrics", &[]),
                shared,
                TransportEvent::Lyrics,
            ),
            shared,
            |b, state| toggle(b, state.lyrics, false),
        )),
        Box::new(Follow::new(
            button(
                "transport.shuffle",
                Icon::Shuffle,
                &tilo_ui_base::i18n::widget_format("media-shuffle", &[]),
                actions.shuffle.as_ref(),
            ),
            shared,
            |b, state| toggle(b, state.shuffle, state.idle),
        )),
        Box::new(Follow::new(
            bound(
                Button::transport("transport.previous", TransportControl::Previous),
                actions.previous.as_ref(),
            ),
            shared,
            |b, state| {
                b.set_enabled(!state.idle);
                false
            },
        )),
        Box::new(Follow::new(
            bound(
                Button::transport(
                    "transport.play",
                    TransportControl::PlayPause { playing: false },
                ),
                actions.play_pause.as_ref(),
            ),
            shared,
            |b, state| {
                b.set_transport(TransportControl::PlayPause {
                    playing: state.playing,
                });
                b.set_enabled(!state.idle);
                false
            },
        )),
        Box::new(Follow::new(
            bound(
                Button::transport("transport.next", TransportControl::Next),
                actions.next.as_ref(),
            ),
            shared,
            |b, state| {
                b.set_enabled(!state.idle);
                false
            },
        )),
        Box::new(Follow::new(
            button(
                "transport.repeat",
                Icon::Repeat,
                &tilo_ui_base::i18n::widget_format("media-repeat", &[]),
                actions.repeat.as_ref(),
            ),
            shared,
            |b, state| {
                let repeat = state.repeat.unwrap_or_default();
                let (icon, key) = match repeat {
                    TransportRepeat::One => (Icon::Repeat1, "media-repeat-one"),
                    TransportRepeat::All => (Icon::Repeat, "media-repeat-all"),
                    TransportRepeat::Off => (Icon::Repeat, "media-repeat"),
                };
                let name = tilo_ui_base::i18n::widget_format(key, &[]);
                b.set_icon(icon);
                b.set_accessible_name(&name);
                b.set_tooltip(Some(name));
                toggle(b, Some(repeat != TransportRepeat::Off), state.idle)
            },
        )),
        Box::new(TimeLabel {
            shared: shared.clone(),
            side: Caption::Elapsed,
            rect: Rect::ZERO,
            drawn: None,
        }),
        if actions.seek.is_none() {
            Box::new(Rail {
                shared: shared.clone(),
                rect: Rect::ZERO,
                dirty: true,
            })
        } else {
            Box::new(Scrubber {
                slider: Follow::new(
                    bound_slider(
                        Slider::from_state(&tilo_ui_base::LocalState::new(0.0))
                            .with_id("transport.position")
                            .with_accessible_name(&tilo_ui_base::i18n::widget_format(
                                "media-position",
                                &[],
                            ))
                            .value_text({
                                let shared = shared.clone();
                                move |fraction| time(fraction * shared.state.borrow().duration_ms)
                            })
                            .reads_out_while_held()
                            .commits_on_release(),
                        actions.seek.as_ref(),
                    ),
                    shared,
                    |slider, state| {
                        let before = (slider.value(), slider.is_enabled());
                        slider.set_enabled(!state.idle);
                        if !slider.is_held() {
                            let fraction = if state.duration_ms > 0.0 {
                                (state.position_ms / state.duration_ms).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            slider.set_value(fraction);
                        }
                        (before.0 - slider.value()).abs() > f64::EPSILON
                            || before.1 != slider.is_enabled()
                    },
                ),
            })
        },
        Box::new(TimeLabel {
            shared: shared.clone(),
            side: Caption::Total,
            rect: Rect::ZERO,
            drawn: None,
        }),
        Box::new(Follow::new(
            view_button(
                "transport.queue",
                Icon::ListMusic,
                "Queue",
                shared,
                TransportEvent::Queue,
            ),
            shared,
            |b, state| toggle(b, state.queue, false),
        )),
        Box::new(Follow::new(
            button(
                "transport.mute",
                Icon::Volume2,
                "Mute",
                actions.mute.as_ref(),
            ),
            shared,
            |b, state| {
                let muted = state.volume <= 0.0;
                b.set_icon(speaker(state.volume));
                let name = tilo_ui_base::i18n::widget_format(
                    if muted { "media-unmute" } else { "media-mute" },
                    &[],
                );
                b.set_accessible_name(&name);
                b.set_tooltip(Some(name));
                false
            },
        )),
        Box::new(Follow::new(
            bound_slider(
                Slider::from_state(&tilo_ui_base::LocalState::new(1.0))
                    .with_id("transport.volume")
                    .with_accessible_name(&tilo_ui_base::i18n::widget_format("media-volume", &[])),
                actions.volume.as_ref(),
            ),
            shared,
            follow_volume,
        )),
        Box::new({
            let shared = shared.clone();
            Button::icon_only(
                "transport.more",
                Icon::MoreHorizontal,
                &tilo_ui_base::i18n::widget_format("media-more-controls", &[]),
            )
            .control_size(ControlSize::Regular)
            .on_open(move || {
                let origin = shared.origin.get().to_vec2();
                shared.push(TransportEvent::More(shared.more.get() + origin));
            })
        }),
        Box::new(Follow::new(
            Button::icon_only(
                "transport.volume-menu",
                Icon::Volume2,
                &tilo_ui_base::i18n::widget_format("media-volume", &[]),
            )
            .control_size(ControlSize::Regular)
            .with_popover(VolumePanel {
                slider: bound_slider(
                    Slider::from_state(&tilo_ui_base::LocalState::new(1.0))
                        .with_id("transport.volume-menu.slider")
                        .with_accessible_name(&tilo_ui_base::i18n::widget_format(
                            "media-volume",
                            &[],
                        )),
                    actions.volume.as_ref(),
                ),
            })
            .side(PopoverSide::Above)
            .aligned(PanelAlign::Trailing),
            shared,
            |menu, state| {
                menu.button_mut().set_icon(speaker(state.volume));
                follow_volume(&mut menu.popover_mut().content_mut().slider, state)
            },
        )),
    ];
    parts
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            let shared = shared.clone();
            Box::new(When::new(part, move || {
                present(
                    index,
                    &shared.state.borrow(),
                    shared.form.get(),
                    &shared.handed.get(),
                )
            })) as Element
        })
        .collect()
}

fn square(x: f64, mid: f64, side: f64) -> Rect {
    Rect::new(x, mid - side / 2.0, x + side, mid + side / 2.0)
}

struct Run<'a> {
    rects: &'a mut [Rect; CHILDREN],
    on: [bool; CHILDREN],
    x: f64,
    mid: f64,
}

impl Run<'_> {
    fn push(&mut self, index: usize, side: f64, gap: f64) {
        if self.on[index] {
            self.rects[index] = square(self.x, self.mid, side);
            self.x += side + gap;
        }
    }

    fn push_back(&mut self, index: usize, width: f64, side: f64, gap: f64) {
        if self.on[index] {
            self.rects[index] = Rect::new(
                self.x - width,
                self.mid - side / 2.0,
                self.x,
                self.mid + side / 2.0,
            );
            self.x -= width + gap;
        }
    }
}

fn place_song(
    rects: &mut [Rect; CHILDREN],
    on: [bool; CHILDREN],
    m: &Metrics,
    span: (f64, f64),
    art: f64,
    mid: f64,
) {
    if !on[SONG] && !on[ART] {
        return;
    }
    let (mut x0, x1) = span;
    if on[ART] {
        // The art takes what room the span has and never runs over the controls beside the song:
        // a narrow band, or a large text scale, leaves a small cover rather than a covered button.
        let art = art.min((x1 - x0).max(0.0));
        rects[ART] = square(x0, mid, art);
        x0 += art + m.sibling;
    }
    rects[SONG] = Rect::new(x0, mid - m.song / 2.0, x1.max(x0), mid + m.song / 2.0);
}

fn place_scrub(rects: &mut [Rect; CHILDREN], m: &Metrics, x0: f64, x1: f64, y: f64) {
    let row = Rect::new(x0, y, x1, y + m.scrub());
    // Centre the ink in the full hit area. A tall finger target must not
    // run off the bottom of the window or leave a void under the controls.
    let ink = Rect::from_center_size(row.center(), (row.width(), m.caption));
    let text = |a: f64, b: f64| Rect::new(a, ink.y0, b, ink.y1);
    rects[ELAPSED] = text(ink.x0, ink.x0 + m.time);
    rects[TOTAL] = text(ink.x1 - m.time, ink.x1);
    let gap = m.related + SliderFace::overhang();
    let knob0 = ink.x0 + m.time + gap;
    let knob1 = (ink.x1 - m.time - gap).max(knob0);
    rects[SCRUBBER] = Rect::new(
        knob0,
        ink.center().y - m.scrub() / 2.0,
        knob1,
        ink.center().y + m.scrub() / 2.0,
    );
}

fn layout(
    state: &TransportState,
    handed: &[bool; CHILDREN],
    m: &Metrics,
    width: f64,
) -> (Band, [Rect; CHILDREN], f64) {
    let band = Band::fit(state, handed, m, width);
    let form = band.form;
    let on = std::array::from_fn(|index| present(index, state, band, handed));
    let mut rects = [Rect::ZERO; CHILDREN];
    let known = state.duration_ms > 0.0;
    let height = if known {
        m.height(form)
    } else {
        m.height(form) - m.tight - m.scrub()
    };
    let side = m.section;
    let x0 = side;
    let x1 = (width - side).max(side);
    let y0 = side;
    let top = m.top(form);
    let mid = y0 + top / 2.0;
    let scrub_y = y0 + top + m.tight;
    // A trailing icon's face reaches past its glyph: moving the face out by that much puts the
    // ink on the band's own inset, as the art's edge is, so every visible edge reads alike.
    let ink_pad = m.ink_pad();
    let nudge_ink = |rects: &mut [Rect; CHILDREN], on: &[bool; CHILDREN], indices: &[usize]| {
        for &index in indices {
            if on[index] {
                let rect = rects[index];
                rects[index] = Rect::new(rect.x0 + ink_pad, rect.y0, rect.x1 + ink_pad, rect.y1);
            }
        }
    };
    if form == Form::Compact {
        let controls_h = m.control_side().max(m.play);
        let controls_y = if state.controls_only {
            // With no track row, centre the tools below the timeline.
            let tools = [MORE, VOLUME_MENU, QUEUE, LYRICS, LIKE];
            let count = tools.iter().filter(|&&i| on[i]).count() as f64;
            let span = count * (m.control_side() + m.tight) - m.tight;
            let mut run = Run {
                rects: &mut rects,
                on,
                x: f64::midpoint(x0, x1) + span / 2.0,
                mid: height - side - top / 2.0,
            };
            for index in tools {
                run.push_back(index, m.control_side(), m.control_side(), m.tight);
            }
            y0
        } else {
            let mut run = Run {
                rects: &mut rects,
                on,
                x: x1,
                mid,
            };
            run.push_back(MORE, m.control_side(), m.control_side(), m.sibling);
            run.push_back(VOLUME_MENU, m.control_side(), m.control_side(), m.sibling);
            for index in [QUEUE, LYRICS, LIKE] {
                run.push_back(index, m.control_side(), m.control_side(), m.tight);
            }
            let text_end = run.x;
            nudge_ink(&mut rects, &on, &[MORE, VOLUME_MENU, QUEUE, LYRICS, LIKE]);
            place_song(&mut rects, on, m, (x0, text_end), top, mid);
            y0 + top + m.related
        };
        let controls_mid = controls_y + controls_h / 2.0;
        // Anchor play independently of whether a neighbour is available.
        let center = f64::midpoint(x0, x1);
        let play = m.play.max(m.target);
        let skip = m.skip.max(m.target);
        let control = m.control_side();
        let pitch = (play + skip) / 2.0 + m.related;
        let mode_pitch = pitch + (skip + control) / 2.0 + m.tight;
        for (index, delta, size) in [
            (SHUFFLE, -mode_pitch, control),
            (PREVIOUS, -pitch, skip),
            (PLAY, 0.0, play),
            (NEXT, pitch, skip),
            (REPEAT, mode_pitch, control),
        ] {
            if on[index] {
                rects[index] = square(center + delta - size / 2.0, controls_mid, size);
            }
        }
        if known {
            place_scrub(&mut rects, m, x0, x1, controls_y + controls_h + m.tight);
        }
        return (band, rects, height);
    }
    let inner = x1 - x0;
    let middle = y0 + (height - 2.0 * side) / 2.0;
    let left = x0 + (inner * 0.36).min(m.large);
    let mut run = Run {
        rects: &mut rects,
        on,
        x: left,
        mid: middle,
    };
    run.push_back(LYRICS, m.control_side(), m.control_side(), m.tight);
    run.push_back(LIKE, m.control_side(), m.control_side(), m.related);
    let song_end = run.x;
    place_song(&mut rects, on, m, (x0, song_end), m.play, middle);
    let mut run = Run {
        rects: &mut rects,
        on,
        x: x1,
        mid: middle,
    };
    run.push_back(VOLUME, m.small / 2.0, m.control_side(), m.tight);
    run.push_back(MUTE, m.control_side(), m.control_side(), m.related);
    run.push_back(VOLUME_MENU, m.control_side(), m.control_side(), m.related);
    run.push_back(QUEUE, m.control_side(), m.control_side(), m.related);
    let right = run.x + m.related;
    // An icon button at the trailing edge moves out by its face's pad so the glyph lands on the
    // band's inset; with the inline volume slider at the edge its own track is the edge.
    if !on[VOLUME] {
        nudge_ink(&mut rects, &on, &[MUTE, VOLUME_MENU, QUEUE]);
    }
    let (c0, c1) = (left + m.group, (right - m.group).max(left + m.group));
    // The central row is as wide as the controls the band holds: a player with one song keeps
    // its play in the middle of the room, whatever it has beside it.
    let centre = [
        (SHUFFLE, m.control_side(), m.sibling),
        (PREVIOUS, m.skip, m.related),
        (PLAY, m.play, m.related),
        (NEXT, m.skip, m.sibling),
        (REPEAT, m.control_side(), 0.0),
    ];
    let row = centre.iter().fold(
        (0.0, 0.0, false),
        |(span, last_gap, any), (index, side, gap)| {
            if on[*index] {
                (span + if any { last_gap } else { 0.0 } + side, *gap, true)
            } else {
                (span, last_gap, any)
            }
        },
    );
    // The central row stands on the band's own middle, held inside the room the song and the
    // trailing controls leave: a player with one song keeps its play in the middle of the window,
    // never in the rest of the room beside it.
    let middle_x = f64::midpoint(x0, x1) - row.0 / 2.0;
    let x = if middle_x < c0 {
        c0
    } else if middle_x + row.0 > c1 {
        (c1 - row.0).max(c0)
    } else {
        middle_x
    };
    let mut run = Run {
        rects: &mut rects,
        on,
        x,
        mid,
    };
    run.push(SHUFFLE, m.control_side(), m.sibling);
    run.push(PREVIOUS, m.skip, m.related);
    run.push(PLAY, m.play, m.related);
    run.push(NEXT, m.skip, m.sibling);
    run.push(REPEAT, m.control_side(), 0.0);
    if known {
        place_scrub(&mut rects, m, c0, c1, scrub_y);
    }
    (band, rects, height)
}

fn policy(shared: &Shared, ctx: &mut ManualContext<'_>) -> Result<Size<f32>, WidgetLayoutError> {
    let metrics = shared.metrics.get();
    let width = f64::from(ctx.available().width);
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let (band, rects, height) = layout(
        &shared.state.borrow(),
        &shared.handed.get(),
        &metrics,
        width,
    );
    shared.form.set(band);
    shared.more.set(rects[MORE]);
    shared.placed.set(rects);
    for (index, rect) in rects.into_iter().enumerate() {
        ctx.place(index, rect)?;
    }
    Ok(Size {
        width: tilo_ui_base::num::f32_of_f64(width),
        height: tilo_ui_base::num::f32_of_f64(height),
    })
}

#[tilo_ui_base::component::not_a_component(
    part,
    "the band `ui.MediaTransport` is built from, its controls reporting the view's events"
)]
pub struct MediaTransport {
    content: Manual,
    shared: Rc<Shared>,
    theme: Option<Theme>,
    built_form: Band,
    structure_dirty: bool,
    swipe: Option<Point>,
    cursor: Point,
    /// Stand on its own plate: a floating panel over the picture rather than controls laid on a
    /// surface, so the band's edge is a reason for its inset and its words read whatever is
    /// behind it.
    panel: bool,
}

impl MediaTransport {
    fn swipes_from(&self, point: Point) -> bool {
        let rect = self.content.get_rect();
        if !rect.contains(point) || self.shared.state.borrow().idle {
            return false;
        }
        let local = point - rect.origin().to_vec2();
        !self
            .shared
            .placed
            .get()
            .iter()
            .enumerate()
            .any(|(index, placed)| index != ART && index != SONG && placed.contains(local))
    }

    fn end_swipe(&mut self) -> bool {
        let Some(start) = self.swipe.take() else {
            return false;
        };
        let (dx, dy) = (self.cursor.x - start.x, self.cursor.y - start.y);
        if dx.abs() < self.shared.metrics.get().swipe || dx.abs() <= dy.abs() {
            return false;
        }
        self.shared.push(if dx < 0.0 {
            TransportEvent::Next
        } else {
            TransportEvent::Previous
        });
        true
    }
    /// The transport showing what `feed` declares, its controls invoking the app's
    /// `actions`.
    #[must_use]
    pub fn new(feed: &TransportFeed, actions: TransportActions) -> Self {
        let shared = feed.0.clone();
        shared.handed.set(handed(&actions));
        let placing = shared.clone();
        let mut content = Manual::new(move |ctx| policy(&placing, ctx));
        for child in children(&shared, &actions) {
            content = content.child(child);
        }
        Self {
            content,
            built_form: shared.form.get(),
            shared,
            theme: None,
            structure_dirty: false,
            swipe: None,
            cursor: Point::ZERO,
            panel: false,
        }
    }

    /// The transport showing what `feed` declares, its controls reporting the view's
    /// `triggers`: what the person pressed reaches the view's action, which changes what
    /// plays or what the window shows.
    #[must_use]
    pub fn triggered(feed: &TransportFeed, triggers: TransportTriggers) -> Self {
        let shared = feed.0.clone();
        let handed: [bool; CHILDREN] = std::array::from_fn(|index| match index {
            PLAY => triggers.play_pause.is_some(),
            PREVIOUS => triggers.previous.is_some(),
            NEXT => triggers.next.is_some(),
            SHUFFLE => triggers.shuffle.is_some(),
            REPEAT => triggers.repeat.is_some(),
            LIKE => triggers.like.is_some(),
            MUTE => triggers.mute.is_some(),
            SCRUBBER => triggers.seek.is_some(),
            VOLUME | VOLUME_MENU => triggers.volume.is_some(),
            LYRICS => triggers.lyrics.is_some(),
            QUEUE => triggers.queue.is_some(),
            _ => true,
        });
        shared.handed.set(handed);
        let placing = shared.clone();
        let mut content = Manual::new(move |ctx| policy(&placing, ctx));
        let open = triggers.open.clone();
        for child in triggered_children(&shared, &triggers, open) {
            content = content.child(child);
        }
        Self {
            content,
            built_form: shared.form.get(),
            shared,
            theme: None,
            structure_dirty: false,
            swipe: None,
            cursor: Point::ZERO,
            panel: false,
        }
    }
    /// Stand on its own plate: the band floats over the picture it belongs to (a lock screen's
    /// artwork, a video's frame) and paints the theme's raised surface under itself, so its
    /// inset reads as the plate's and its words keep the contrast they were measured for.
    #[must_use]
    pub fn with_panel(mut self, panel: bool) -> Self {
        self.panel = panel;
        self
    }

    /// Show or hide the band's own plate; whether it changed.
    pub fn set_panel(&mut self, panel: bool) -> bool {
        if self.panel == panel {
            return false;
        }
        self.panel = panel;
        true
    }
}

impl tilo_ui_base::widget::identity::concrete::Decorator for MediaTransport {
    type Inner = Manual;

    fn inner(&self) -> &Manual {
        &self.content
    }

    fn inner_mut(&mut self) -> &mut Manual {
        &mut self.content
    }

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.shared.note_reach(environment);
        Widget::set_interaction_environment(&mut self.content, environment);
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        // The band lays out to the square a person reaches for as well as to the theme: a finger's
        // minimum target, which the controls inside it grow to, is read where it was told.
        let metrics = Metrics {
            time: self.shared.metrics.get().time,
            target: self.shared.target.get(),
            ..Metrics::of(theme)
        };
        if self.shared.metrics.get() != metrics {
            self.shared.metrics.set(metrics);
            self.content.invalidation().invalidate();
        }
        self.theme = Some(theme.clone());
        self.built_form = self.shared.form.get();
        Widget::build_layout(&mut self.content, taffy, theme, node_map)
    }

    /// The time labels are as wide as the longest time the track can show.
    fn size_before_solve(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) {
        Widget::size_before_solve(&mut self.content, taffy, node, text);
        if let Some(theme) = &self.theme {
            let style = theme.text(TextRole::Caption).numeric();
            let widest = if self.shared.state.borrow().duration_ms >= HOUR_MS {
                "00:00:00"
            } else {
                "00:00"
            };
            let time = f64::from(text.measure_style(widest, None, &style).0).ceil();
            let metrics = self.shared.metrics.get();
            if (metrics.time - time).abs() > f64::EPSILON {
                self.shared.metrics.set(Metrics { time, ..metrics });
                self.content.invalidation().invalidate();
            }
        }
    }

    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) -> bool {
        Widget::adjust_layout_style(&mut self.content, taffy, node, text)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        Widget::apply_layout(&mut self.content, taffy, node, origin);
        self.shared.origin.set(self.content.get_rect().origin());
        if self.shared.form.get() != self.built_form {
            self.built_form = self.shared.form.get();
            self.structure_dirty = true;
        }
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        match event {
            WindowEvent::CursorMoved { position, .. } => self.cursor = ctx.logical(position),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.swipes_from(self.cursor) => self.swipe = Some(self.cursor),
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } if self.end_swipe() => {
                *ctx.handled = true;
                return;
            }
            _ => {}
        }
        Widget::handle_event(&mut self.content, event, ctx);
    }

    fn touch_claim(&self, point: Point) -> tilo_ui_base::interaction::TouchClaim {
        if self.swipes_from(point) {
            tilo_ui_base::interaction::TouchClaim::Drag
        } else {
            Widget::touch_claim(&self.content, point)
        }
    }

    fn wants_pointer_capture(&self) -> bool {
        self.swipe.is_some() || Widget::wants_pointer_capture(&self.content)
    }

    fn take_structure_dirty(&mut self) -> bool {
        let own = std::mem::take(&mut self.structure_dirty);
        Widget::take_structure_dirty(&mut self.content) | own
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the band draws under its own key, the plate it paints first"
    )]
    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        if self.panel {
            let rect = self.content.get_rect();
            #[allow(
                unused_variables,
                unused_mut,
                reason = "a draw binds only the parts it uses"
            )]
            let (scene, transform, _text, theme, mut env) = ctx.parts();
            if rect.width() > 0.0 && rect.height() > 0.0 && !env.should_cull(rect) {
                let radius = theme.radius_standard.min(rect.height() / 2.0);
                let shape = vello::kurbo::RoundedRect::from_rect(rect, radius);
                let ground = theme
                    .tokens
                    .colors
                    .surfaces
                    .raised
                    .with_alpha_factor(if theme.colors_are_forced() { 1.0 } else { 0.86 });
                scene.fill(
                    vello::peniko::Fill::NonZero,
                    transform,
                    ground,
                    None,
                    &shape,
                );
                let edge = if theme.colors_are_forced() {
                    // A forced palette keeps the plate's edge at the contrast text keeps: the
                    // derived hairline all but vanishes against the artwork.
                    theme.text_primary
                } else {
                    tilo_ui_base::surface::edge_on(theme.tokens.colors.surfaces.raised)
                };
                scene.stroke(
                    &vello::kurbo::Stroke::new(1.0),
                    transform,
                    edge,
                    None,
                    &shape,
                );
            }
        }
        self.content.draw(ctx);
    }

    fn needs_redraw(&self) -> bool {
        self.structure_dirty || Widget::needs_redraw(&self.content)
    }

    fn name(&self) -> &str {
        "MediaTransport"
    }
}
