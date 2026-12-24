use crate::widget::ControlSize;
use crate::widget::Interaction;
use crate::widget::activation::Act;
use crate::widget::badge::{BadgeMetrics, CountBadge};
use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use tilo_ui_base::component::Person;
use tilo_ui_base::i18n::widget_text;
use tilo_ui_base::num::f32_of_f64;
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::part_paint::{Easing, Part, PartMotion, States, Transition};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::colors::{ON_FILL_MIN_CONTRAST, VISIBLE_STEP_MIN_CONTRAST};
use tilo_ui_base::widget::ActionEmitter;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{presence::PathSegment, presence::PresenceKey};
use tilo_ui_base::{text_render::TextRenderer, text_render::TextStyle};
use tilo_ui_base::{widget::AppModel, widget::ModelPath, widget::Tone};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, RoundedRect};
use winit::event::WindowEvent;

#[allow(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent interaction/lifecycle flag (hover, press, focus, enabled, cache-dirty), not a combinatorial state machine"
)]
pub struct Button {
    id: String,
    label: String,
    /// A fact told at the face's trailing edge, after the label (`Self::with_detail`): the time a
    /// choice stands for, the amount a row holds. The label then stands at the leading edge, so
    /// the face reads as a row the choice offers rather than a word centred in a button.
    detail: Option<String>,
    /// A labelled button that opens a menu shows a trailing chevron, so it
    /// reads as a choice rather than an action.
    pub opens_menu: bool,
    /// The menu it opens stands open ([`MenuButton`](crate::widget::MenuButton)): it shows held,
    /// as while it is pressed, until the menu closes.
    pub menu_open: bool,
    /// A current value with a menu, such as a date, person or status.
    shows_choice: bool,
    composer_action: bool,
    /// Accessible name for an icon-only button (empty visible label);
    /// left unset when the label itself serves as the accessible name.
    accessible_name: Option<String>,
    /// What it says is news: a screen reader announces it without the person moving focus.
    live: Option<tilo_ui_base::a11y::Politeness>,
    /// Fluent key or plain string, shown by the host's central
    /// [`TooltipHost`](crate::widget::TooltipHost); on an icon-only button it is also the
    /// accessible name unless one was set.
    tooltip: Option<String>,
    /// Why it cannot be pressed now, where that says more than the label (an action whose
    /// requirement does not hold): spoken as its description, beside the name it announces.
    description: Option<String>,
    /// What the row took from a labelled button it shows icon-only
    /// ([`Self::set_compact_toolbar_presentation`]): its words, the name and tooltip it had, and
    /// the key hint — which goes with the words, since a hint under an icon alone is a wide
    /// button with nothing to read.
    compact_presentation: Option<(
        String,
        Option<String>,
        Option<String>,
        Option<tilo_ui_base::platform::Shortcut>,
    )>,
    menu_only: bool,
    menu_group: Option<String>,
    rect: Rect,
    light_reveal: Option<(f32, f32)>,
    pointer: crate::widget::activation::Targets,
    is_focused: bool,
    /// Focus came from pressing the button: the pointer already shows where
    /// the person is, so the focus ring is kept for keyboard focus.
    pressed_into_focus: bool,
    /// Drawn instead of (icon-only) or before (icon + label) the text.
    icon: Option<tilo_ui_base::icons::Icon>,
    additional_icons: Box<[tilo_ui_base::icons::Icon]>,
    calendar_day: i64,
    clock_minute: Option<i64>,
    /// A picture drawn in the icon's place (an icon-only button), with an optional badge pill: what
    /// an extension's toolbar action shows. The glyph in `icon` stays the fallback and the layout
    /// key.
    image: Option<vello::peniko::ImageData>,
    faces: Vec<Person>,
    /// The first of `faces` follows the person looking, and their face wears the follower's mark.
    face_follows_you: bool,
    avatar: Option<Person>,
    placeholder: bool,
    content_tone: Option<Tone>,
    transport: Option<(crate::widget::TransportControl, f64)>,
    badge: Option<String>,
    /// A count or dot on an icon-only face's icon ([`Self::with_count`]), and how large it was
    /// measured, in `adjust_layout_style`.
    count: Option<CountBadge>,
    count_size: vello::kurbo::Size,
    // Only retain the old corner for painting. Its name and unread state
    // change immediately, even when the pointer is held on the icon.
    count_exit: Option<Box<tilo_ui_base::motion::Presence>>,
    count_arrived: bool,
    count_pulse: Option<Box<tilo_ui_base::motion::Attention>>,
    /// Stretch to the parent's width instead of sizing to the label.
    fill_width: bool,
    role: ButtonRole,
    /// It wears the primary face while the pointer is over it ([`Self::primary_on_hover`]): one of
    /// several equal answers, the one a press there gives.
    primary_on_hover: bool,
    toggled: Option<bool>,
    shortcut: Option<tilo_ui_base::platform::Shortcut>,
    header_action: bool,
    /// The width `measure` settled on, pinned onto the node so a stretching
    /// parent cannot widen an intrinsic button.
    measured_width: Option<f32>,
    control_size: ControlSize,
    metrics: FaceMetrics,
    /// A scale an ancestor lays it at: a dock item under the pointer
    /// ([`Widget::set_visual_scale`]). The face measures and paints at it, so the tile grows
    /// rather than being drawn larger inside the space it had.
    visual_scale: f64,
    /// The face's own way to a new control size: it starts at the ratio of the size it left to
    /// the one it takes, and springs to 1, so a bar or a dock whose size setting changed grows
    /// through the shared motion instead of jumping to its new size.
    resize: tilo_ui_base::motion::MotionValue<f64>,
    /// The control size the pending transition leaves, resolved at the next layout, where the
    /// theme gives both sizes their heights.
    resize_from: Option<ControlSize>,
    /// The badge's metrics at its own scale: the count stands on the glyph, so it grows with the
    /// face from the scale it is laid at now, not only from the one it was built at.
    count_base: Option<BadgeMetrics>,
    on_click: Option<Box<dyn FnMut()>>,
    action: Option<ActionEmitter<()>>,
    /// The action a view's own event runs, which the window named although it binds no control of
    /// its own for it (the call gives the action arguments): the button is that action's place,
    /// and pressing it reports the event.
    names: Option<tilo_actions::ActionAddress>,
    /// Resource and handler synthesized by `on_effect` / `on_view`: ordinary Rust, reachable only
    /// through the published action API.
    presence_path: Vec<PathSegment>,
    enabled: bool,
    enabled_binding: Option<tilo_ui_base::widget::binding::BoxedBinding<bool>>,
    /// While it waits to open ([`Self::opening_at`]): the moment it opens, in seconds since 1970,
    /// and whether it is enabled then. Its face counts the time left as its detail.
    opening: Option<(i64, bool)>,
    /// The page's encouraged action: a focus reset lands here, so Enter
    /// activates it.
    default_focus: bool,
    /// The main answer of the panel it stands in, marked by that panel as it
    /// lays it out ([`crate::widget::Popover`]): an opening panel's keyboard
    /// starts here unless a control is marked [`Self::with_default_focus`].
    main_answer: bool,
    /// The last painted body, border and label; a move only translates it.
    face: tilo_ui_base::widget::CachedPaint,
    // Only a miniature with unread activity needs two independent transforms.
    counter_face: Option<Box<tilo_ui_base::widget::CachedPaint>>,
    dirty: bool,
    layout_dirty: bool,
    /// Whether the layout solver has ever placed it. A button only its host
    /// places ([`Self::apply_layout_external`]) has no node to measure.
    solver_placed: bool,
    i18n_revision: u64,
    interaction: tilo_ui_base::interaction::InteractionEnvironment,
    last_state: (bool, bool, bool, bool), // (hovered, pressed, focused, enabled)
    /// The theme roles the cached face was painted from, so a theme change
    /// that keeps the layout (dark to light, a new emphasis) repaints it.
    last_theme: Option<ThemeKey>,
    motion: tilo_ui_base::part_paint::PartMotion,
    /// When the pointer changed the face. A navigation button may leave the
    /// screen before its first paint and return after the feedback is over.
    feedback_at: Option<tilo_process_services::time::Instant>,
    activation_at: Option<tilo_process_services::time::Instant>,
    /// The fill actually shown, so reversing mid-fade starts on that frame.
    shown_fill: vello::peniko::Color,
    /// Also keeps the last, settled repaint pending until it reaches the cache.
    fade_from: Option<(vello::peniko::Color, f32)>,
    shown_opening: f32,
    painted_hit: Option<vello::kurbo::BezPath>,
}

type ThemeKey = (
    vello::peniko::Color,
    vello::peniko::Color,
    vello::peniko::Color,
    vello::peniko::Color,
    vello::peniko::Color,
    vello::peniko::Color,
    u32,
    u64,
    bool,
);

fn theme_key(theme: &Theme) -> ThemeKey {
    let colors = &theme.tokens.colors;
    (
        colors.surfaces.raised,
        colors.intent.accent,
        colors.intent.on_accent,
        colors.text_primary,
        colors.semantic.danger,
        colors.intent.accent_ink,
        theme.tokens.radii.control.to_bits(),
        theme
            .painter(tilo_ui_base::tokens::SurfaceRole::Control)
            .id(),
        theme.motion().reduced(),
    )
}

impl Button {
    /// Box this widget in the SDK so thin apps reuse its shared implementation.
    /// This keeps the widget's vtable instantiation out of the app.
    #[must_use]
    pub fn into_widget(self) -> Box<dyn tilo_ui_base::widget::Widget> {
        Box::new(self)
    }

    fn focus_visible(&self) -> bool {
        self.is_focused && !self.pressed_into_focus && tilo_ui_base::focus_visible::shown()
    }

    fn effectively_enabled(&self) -> bool {
        self.enabled && self.action.as_ref().is_none_or(ActionEmitter::is_available)
    }
    pub fn new(id: &str, label: &str) -> Self {
        Self {
            id: id.to_string(),
            label: label.to_string(),
            names: None,
            detail: None,
            accessible_name: None,
            live: None,
            tooltip: None,
            description: None,
            compact_presentation: None,
            menu_only: false,
            menu_group: None,
            rect: Rect::ZERO,
            light_reveal: None,
            pointer: crate::widget::activation::Targets::default(),
            is_focused: false,
            pressed_into_focus: false,
            icon: None,
            additional_icons: Box::default(),
            calendar_day: 0,
            clock_minute: None,
            image: None,
            faces: Vec::new(),
            face_follows_you: false,
            avatar: None,
            placeholder: false,
            content_tone: None,
            transport: None,
            badge: None,
            count: None,
            count_size: vello::kurbo::Size::ZERO,
            count_exit: None,
            count_arrived: false,
            count_pulse: None,
            fill_width: false,
            role: ButtonRole::Secondary,
            primary_on_hover: false,
            toggled: None,
            opens_menu: false,
            menu_open: false,
            shows_choice: false,
            composer_action: false,
            shortcut: None,
            header_action: false,
            measured_width: None,
            control_size: ControlSize::Regular,
            metrics: FaceMetrics::stock(ControlSize::Regular),
            visual_scale: 1.0,
            resize: tilo_ui_base::motion::MotionValue::new(1.0),
            resize_from: None,
            count_base: None,
            default_focus: false,
            main_answer: false,
            on_click: None,
            action: None,
            presence_path: Vec::new(),
            enabled: true,
            enabled_binding: None,
            opening: None,
            face: tilo_ui_base::widget::CachedPaint::default(),
            counter_face: None,
            dirty: true,
            layout_dirty: false,
            solver_placed: false,
            i18n_revision: tilo_ui_base::i18n::I18nManager::revision(),
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
            last_state: (false, false, false, true),
            last_theme: None,
            motion: tilo_ui_base::part_paint::PartMotion::new(
                tilo_ui_base::part_paint::States::REST,
            ),
            shown_fill: vello::peniko::Color::TRANSPARENT,
            feedback_at: None,
            activation_at: None,
            fade_from: None,
            shown_opening: 0.,
            painted_hit: None,
        }
    }

    /// An empty path leaves presence opt-out (the default).
    #[must_use]
    pub fn with_presence(mut self, path: Vec<PathSegment>) -> Self {
        self.presence_path = path;
        self
    }

    #[must_use]
    pub fn on_click<F: FnMut() + 'static>(mut self, f: F) -> Self {
        self.on_click = Some(Box::new(f));
        self.names = None;
        self
    }

    #[must_use]
    pub fn on_action(mut self, binding: impl crate::Bind<()>) -> Self {
        self.action = Some(ActionEmitter::new(crate::Bind::bound(binding)));
        self.on_click = None;
        self.names = None;
        self
    }

    /// A press that opens or shows something; the same as [`Self::on_click`].
    #[must_use]
    pub fn on_open<F: FnMut() + 'static>(self, f: F) -> Self {
        self.on_click(f)
    }

    /// A press that reports the view's own event, which named the action it runs: the button is
    /// where that action stands, so a caller finds it there although the window binds no control
    /// of its own for it.
    #[must_use]
    pub fn on_view(mut self, intent: tilo_ui_base::component::Intent) -> Self {
        self.action = None;
        self.names = intent.names().cloned();
        self.on_click = Some(Box::new(intent.sender()));
        self
    }

    /// With an empty label the icon is centred (icon-only button); with
    /// a label it sits to its left.
    #[must_use]
    pub fn with_icon(mut self, icon: tilo_ui_base::icons::Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// A header action that belongs in its header's menu: the row's More button holds it, so a
    /// header keeps its everyday actions in reach and the rest one press away.
    #[must_use]
    pub fn in_menu(mut self) -> Self {
        self.menu_only = true;
        self
    }

    #[must_use]
    pub fn with_menu_group(mut self, group: impl Into<String>) -> Self {
        self.menu_group = Some(group.into());
        self
    }

    pub fn kind(&self) -> ButtonRole {
        self.role
    }

    pub fn menu_group(&self) -> Option<&str> {
        self.menu_group.as_deref()
    }

    pub fn glyph(&self) -> Option<tilo_ui_base::icons::Icon> {
        self.icon
    }

    pub fn declared_key(&self) -> Option<tilo_ui_base::platform::Shortcut> {
        self.action_shortcut().cloned()
    }

    fn action_shortcut(&self) -> Option<&tilo_ui_base::platform::Shortcut> {
        self.shortcut
            .as_ref()
            .or_else(|| self.compact_presentation.as_ref()?.3.as_ref())
    }

    /// Headers keep shortcuts in tooltips and the overflow menu. Reserve
    /// the face for the command name even when the header has ample room.
    pub fn use_header_presentation(&mut self) {
        if !self.header_action {
            self.header_action = true;
            if self.shortcut.is_some() {
                self.measured_width = None;
                self.layout_dirty = true;
                self.dirty = true;
            }
        }
    }

    /// Why it cannot be pressed now, where that says more than its label.
    pub fn why_disabled(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Draw `image` where the icon would be, and a small pill with `badge`
    /// on its bottom-right corner. Only an icon-only button shows either.
    #[must_use]
    pub fn with_image(mut self, image: vello::peniko::ImageData, badge: Option<&str>) -> Self {
        self.image = Some(image);
        self.badge = badge.filter(|text| !text.is_empty()).map(str::to_owned);
        self.dirty = true;
        self
    }

    /// Show only who is here, as their faces: up to three, then a face counting the rest. As wide
    /// as the group and as tall as its face, its label the name a reader hears, no text on it at
    /// any width; a press opens the roster.
    #[must_use]
    pub fn with_faces(self, faces: impl IntoIterator<Item = String>) -> Self {
        self.with_faces_of(faces.into_iter().map(Person::named))
    }

    /// Show who is here as their faces: each member's own ([`tilo_ui_base::widget::AvatarFace::of`]),
    /// named for a reader.
    #[must_use]
    pub fn with_faces_of(mut self, faces: impl IntoIterator<Item = Person>) -> Self {
        self.faces = faces.into_iter().collect();
        self.layout_dirty = true;
        self.dirty = true;
        self
    }

    /// Mark the first face as following the person looking ([`tilo_ui_base::presence::Face`]): it
    /// wears the follower's mark, a disc in its colour with an eye on its own edge, as the bare
    /// roster's faces do.
    #[must_use]
    pub fn with_follows_you(mut self, follows: bool) -> Self {
        if self.face_follows_you != follows {
            self.face_follows_you = follows;
            self.dirty = true;
        }
        self
    }

    /// Lead with one person's avatar before the label, so a chip names who it is about as well as
    /// what it is called, in the presence `hue` the workspace gives them
    /// ([`PresenceCtx::hue_for`](tilo_ui_base::presence::PresenceCtx::hue_for)): the one they chose, never one
    /// derived here.
    #[must_use]
    pub fn with_avatar(mut self, who: Person) -> Self {
        self.avatar = Some(who);
        self.layout_dirty = true;
        self.dirty = true;
        self
    }

    #[must_use]
    pub fn with_placeholder(mut self) -> Self {
        self.placeholder = true;
        self.dirty = true;
        self
    }

    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.set_tone(tone);
        self
    }

    pub fn set_tone(&mut self, tone: Tone) {
        let tone = (tone != Tone::Neutral).then_some(tone);
        if tone == self.content_tone {
            return;
        }
        self.content_tone = tone;
        self.dirty = true;
    }

    /// It opens something over itself: it wears the trailing chevron every choice control
    /// wears, so a row of them reads as one kind of thing.
    #[must_use]
    pub fn showing_choice(mut self) -> Self {
        self.opens_menu = true;
        self.shows_choice = true;
        // The value and disclosure arrow identify an inline choice together.
        // Keep a whole row of facts quieter than the document's main action.
        self.control_size(ControlSize::Small)
    }

    /// The trailing action beside a submitting draft. The composer owns
    /// this presentation so other uses of the same glyph keep their role.
    pub fn set_composer_action(&mut self) {
        if !self.composer_action {
            self.composer_action = true;
            self.dirty = true;
        }
    }

    pub fn set_label(&mut self, label: impl Into<String>, placeholder: bool) {
        let label = label.into();
        if label == self.label && placeholder == self.placeholder {
            return;
        }
        if label != self.label {
            self.layout_dirty = true;
        }
        self.label = label;
        self.placeholder = placeholder;
        self.dirty = true;
    }

    /// Tell `detail` at the face's trailing edge, after the label, in the secondary ink: what the
    /// choice stands for (`Tomorrow morning` … `Sat 09:00`). The label then stands at the leading
    /// edge, and a screen reader hears the two as one name.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.set_detail(Some(detail.into()));
        self
    }

    pub fn set_detail(&mut self, detail: Option<String>) {
        if detail == self.detail {
            return;
        }
        self.layout_dirty = true;
        self.detail = detail;
        self.dirty = true;
    }

    #[must_use]
    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    /// Take the words and glyph of `fresh`, keeping this button's place and press; a shape apart
    /// (icon-only for a label, another role or size) can only change by building it again. A
    /// button a row has compacted takes `fresh`'s words as what it shows when the row gives it
    /// width again, and keeps showing its face.
    pub fn take_words(&mut self, fresh: &Button) -> bool {
        let compact = self.compact_presentation.is_some();
        if fresh.icon.is_some() != self.icon.is_some()
            || (!compact && fresh.label.is_empty() != self.label.is_empty())
            || fresh.role != self.role
            || fresh.primary_on_hover != self.primary_on_hover
            || fresh.faces != self.faces
            || fresh.face_follows_you != self.face_follows_you
            || fresh.avatar != self.avatar
        {
            return false;
        }
        // A new size is taken in place: the face keeps its state and grows there, rather than
        // being replaced at the new size.
        self.set_control_size(fresh.control_size);
        if compact {
            if let Some(presentation) = self.compact_presentation.as_mut() {
                presentation.0.clone_from(&fresh.label);
                presentation.1.clone_from(&fresh.accessible_name);
                presentation.2.clone_from(&fresh.tooltip);
                presentation.3.clone_from(&fresh.shortcut);
            }
        } else {
            self.set_label(fresh.label.clone(), fresh.placeholder);
        }
        self.set_detail(fresh.detail.clone());
        if fresh.faces != self.faces || fresh.face_follows_you != self.face_follows_you {
            self.faces.clone_from(&fresh.faces);
            self.face_follows_you = fresh.face_follows_you;
            self.dirty = true;
        }
        if let Some(icon) = fresh.icon {
            self.set_icon(icon);
        }
        if fresh.accessible_name != self.accessible_name {
            if let Some(name) = &fresh.accessible_name {
                self.set_accessible_name(name);
            } else {
                self.accessible_name = None;
                self.dirty = true;
            }
        }
        self.tooltip.clone_from(&fresh.tooltip);
        true
    }

    /// Stand `content` on the icon's top-trailing corner in `style`: how many new things wait
    /// behind the control, as an app icon's count does. Only an icon-only face shows it, and a zero
    /// count is none.
    #[must_use]
    pub fn with_count(
        mut self,
        content: crate::widget::BadgeContent,
        style: crate::widget::ChipStyle,
    ) -> Self {
        self.count_exit = None;
        self.count = crate::widget::badge::shows(&content).then_some(CountBadge {
            content,
            style,
            metrics: None,
        });
        self.dirty = true;
        self
    }

    pub fn shows_count(&self, content: Option<&crate::widget::BadgeContent>, alert: bool) -> bool {
        use crate::widget::BadgeContent;
        if self.count_exit.is_some() {
            return content.is_none();
        }
        let same = |a: &BadgeContent, b: &BadgeContent| match (a, b) {
            (BadgeContent::Count(a), BadgeContent::Count(b)) => a == b,
            (BadgeContent::Dot, BadgeContent::Dot) => true,
            _ => false,
        };
        match (&self.count, content) {
            (None, None) => true,
            (Some(shown), Some(content)) => {
                same(&shown.content, content)
                    && matches!(shown.style, crate::widget::ChipStyle::Tinted(_)) == alert
            }
            _ => false,
        }
    }

    fn append_face(
        &self,
        scene: &mut Scene,
        transform: Affine,
        placement: Option<&tilo_ui_base::draw::TileCounter>,
    ) {
        self.face.append(scene, transform, self.rect);
        if let (Some(counter), Some(place)) = (&self.counter_face, placement)
            && let Some(rect) = self.count_rect()
        {
            let slot = place.bounds;
            let scale = (slot.width() / rect.width())
                .min(slot.height() / rect.height())
                .min(1.0);
            let at = place.transform
                * Affine::translate(slot.center() - rect.center())
                * Affine::scale_about(scale, rect.center());
            counter.append(scene, at, self.rect);
        }
    }

    fn count_rect(&self) -> Option<Rect> {
        let badge = self.count.as_ref()?;
        if !self.label.is_empty() || self.icon.is_none() || self.count_size.width <= 0.0 {
            return None;
        }
        if self.role == ButtonRole::Tile {
            return Some(CountBadge::tile_rect(self.rect, self.count_size));
        }
        let icon = self.metrics_now().icon.min(self.rect.height());
        // On enlarged controls use the room around the glyph. The badge
        // stays inside the button without covering the icon's top corner.
        let offset = (self.visual_scale - 1.0).clamp(0.0, 1.0) * self.count_size.height * 0.5;
        // Let the digits grow left from a fixed corner as 9 turns into 10.
        // Keep the envelope's top stroke clear wherever the face has room.
        let mut corner = Point::new(
            self.rect.center().x + icon / 2.0 + offset,
            self.rect.center().y - icon / 2.0 - offset,
        );
        if self.role == ButtonRole::Plain
            && matches!(badge.content, crate::widget::BadgeContent::Count(_))
        {
            corner.x -= (self.count_size.width - self.count_size.height) / 2.0;
            corner.y = self.rect.center().y - (icon + self.count_size.height) / 2.0 - 1.0;
        }
        let count = Rect::from_center_size(corner, self.count_size);
        // The face is what paints and presses the control, so the count stands on the icon's
        // corner only as far as that leaves it inside the face, on every side: a count that
        // hung past the face's edge would be cut by whatever clips the control.
        let left = count.x0.clamp(
            self.rect.x0,
            (self.rect.x1 - count.width()).max(self.rect.x0),
        );
        let top = count.y0.clamp(
            self.rect.y0,
            (self.rect.y1 - count.height()).max(self.rect.y0),
        );
        Some(count.with_origin((left, top)))
    }

    /// How a screen reader announces it where that says more than the label ("61%, charging" beside
    /// a charging glyph).
    #[must_use]
    pub fn with_accessible_name(mut self, name: &str) -> Self {
        self.accessible_name = Some(name.to_string());
        self
    }

    /// On an icon-only button, also the accessible name absent an explicit one, so the same short
    /// label serves mouse and screen-reader users.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn set_tooltip(&mut self, text: Option<String>) {
        self.tooltip = text;
    }

    /// Why it cannot be pressed now, where the label does not say: assistive technology reads it as
    /// the description, so the announced name stays the action's own.
    #[must_use]
    pub fn with_description(mut self, why: impl Into<String>) -> Self {
        self.description = Some(why.into());
        self
    }

    /// Change why it cannot be pressed, as its state does ("Nothing is done yet" once the last
    /// done task is cleared).
    pub fn set_description(&mut self, why: Option<String>) {
        if self.description != why {
            self.description = why;
            self.dirty = true;
        }
    }

    /// Announce what it says without the person moving focus, when it changes: a polite wait for a
    /// pause, or assertive speech ([`AccessNode::live`]).
    #[must_use]
    pub fn with_live(mut self, politeness: tilo_ui_base::a11y::Politeness) -> Self {
        self.live = Some(politeness);
        self
    }

    /// Change what an icon-only button is announced as, for a control whose meaning flips with
    /// state ("Show sidebar" / "Hide sidebar").
    pub fn set_accessible_name(&mut self, name: &str) {
        if self.accessible_name.as_deref() != Some(name) {
            self.accessible_name = Some(name.to_owned());
            self.dirty = true;
        }
    }

    fn observe_i18n_revision(&mut self) {
        let revision = tilo_ui_base::i18n::I18nManager::revision();
        if revision != self.i18n_revision {
            self.i18n_revision = revision;
            self.dirty = true;
            self.layout_dirty = true;
        }
    }

    pub fn transport(id: &str, control: crate::widget::TransportControl) -> Self {
        let mut button = Self::icon_only(id, control.icon(), &control.name());
        button.transport = Some((control, 0.0));
        button
    }

    pub fn set_transport(&mut self, control: crate::widget::TransportControl) {
        if self.transport.map(|(shown, _)| shown) == Some(control) {
            return;
        }
        let side = self.transport.map_or(0.0, |(_, side)| side);
        self.transport = Some((control, side));
        self.icon = Some(control.icon());
        let name = control.name();
        self.set_accessible_name(&name);
        self.tooltip = Some(name);
        self.dirty = true;
    }

    pub fn set_icon(&mut self, icon: tilo_ui_base::icons::Icon) {
        if self.icon != Some(icon) {
            self.icon = Some(icon);
            self.dirty = true;
        }
    }

    /// An icon-only button: `icon` is what it shows, `label` what a reader hears and the tooltip
    /// says. A square of its [`ControlSize`]'s height, never under the minimum pointer target.
    #[track_caller]
    pub fn icon_only(id: &str, icon: tilo_ui_base::icons::Icon, label: &str) -> Self {
        debug_assert!(
            !label.trim().is_empty(),
            "an icon-only button needs its accessible name: it is also its tooltip"
        );
        Self::new(id, "")
            .with_icon(icon)
            .with_accessible_name(label)
            .tooltip(label)
            .role(ButtonRole::Plain)
    }

    #[must_use]
    pub fn fill_width(mut self) -> Self {
        self.fill_width = true;
        self.layout_dirty = true;
        self
    }

    pub fn set_fill_width(&mut self, fill: bool) {
        if self.fill_width != fill {
            self.fill_width = fill;
            self.measured_width = None;
            self.layout_dirty = true;
        }
    }

    #[must_use]
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.control_size = size;
        self.metrics = FaceMetrics::stock(size);
        self.dirty = true;
        self.layout_dirty = true;
        self
    }

    /// Take the size `size` in place: a button whose setting changed while it stands keeps its
    /// face and its state, and grows through the shared motion from the size it leaves to the one
    /// it takes, so the bar or dock it stands in gives the room in steps rather than at once.
    pub fn set_control_size(&mut self, size: ControlSize) {
        if size == self.control_size {
            return;
        }
        self.resize_from = Some(self.control_size);
        self.control_size = size;
        self.metrics = FaceMetrics::stock(size);
        self.dirty = true;
        self.layout_dirty = true;
    }

    /// The face's metrics this frame: its own size, under the scale an ancestor lays it at and
    /// the journey to a new control size it is on.
    fn metrics_now(&self) -> FaceMetrics {
        self.scaled_metrics(self.metrics.clone())
    }

    /// `metrics` under the scale this frame shows the face at.
    fn scaled_metrics(&self, mut metrics: FaceMetrics) -> FaceMetrics {
        if self.shows_choice {
            // Keep the value close to its glyph and disclosure arrow.
            metrics.icon_gap = metrics.icon_gap.min(metrics.pad_x / 2.0);
            metrics.pad_x -= metrics.icon_gap / 2.0;
            metrics.icon -= metrics.icon_gap / 2.0;
        }
        metrics.scaled(self.current_scale())
    }

    /// The scale the face is laid at this frame: an ancestor's, and the journey to a new size.
    fn current_scale(&self) -> f64 {
        self.visual_scale * self.resize.get(tilo_ui_base::motion::frame_now())
    }

    #[must_use]
    pub fn is_primary(&self) -> bool {
        self.role.is_primary()
    }

    #[must_use]
    pub fn role(mut self, role: ButtonRole) -> Self {
        self.role = role;
        self.dirty = true;
        self
    }

    #[must_use]
    pub const fn role_of(&self) -> ButtonRole {
        self.role
    }

    /// Whether this window command requests the symbols on its whole group.
    pub fn reveals_window_lights(&self) -> bool {
        self.role == ButtonRole::WindowLight
            && self.effectively_enabled()
            && (self.focus_visible()
                || self.shows_held()
                || (self.is_hovered() && self.interaction.supports_hover()))
    }

    /// Follow the frame's shared fade while keeping press feedback local.
    pub fn set_light_reveal(&mut self, opacity: f32) {
        self.set_window_light(opacity, 1.0);
    }

    /// The symbols follow the group hover. The discs also follow window activation.
    pub fn set_window_light(&mut self, opacity: f32, color: f32) {
        let light = Some((opacity, color));
        if self.role == ButtonRole::WindowLight && self.light_reveal != light {
            self.light_reveal = light;
            self.dirty = true;
        }
    }

    /// Wear the primary face while the pointer is over it, and its own role otherwise: a row of
    /// equal answers, none suggested, shows which one a click there gives. Keyboard focus stays
    /// neutral and shows the ring alone, since an answer the person only reached is not yet chosen
    /// over the others.
    #[must_use]
    pub fn primary_on_hover(mut self) -> Self {
        self.primary_on_hover = true;
        self.dirty = true;
        self
    }

    pub fn set_role(&mut self, role: ButtonRole) {
        if self.role != role {
            self.role = role;
            self.dirty = true;
        }
    }

    /// Make this a toggle button: while `on` it stands on a lift of its ground (HIG §9.3) and is
    /// announced as a pressed toggle.
    #[must_use]
    pub fn toggled(mut self, on: bool) -> Self {
        self.set_toggled(on);
        self
    }

    pub fn set_toggled(&mut self, on: bool) {
        if self.toggled != Some(on) {
            self.toggled = Some(on);
            self.dirty = true;
        }
    }

    /// Whether its face shows held: while a press holds it, and while the menu it opens is open.
    fn shows_held(&self) -> bool {
        self.pointer.pressed().is_some() || self.menu_open
    }

    fn is_hovered(&self) -> bool {
        self.pointer.hovered().is_some()
    }

    #[must_use]
    pub fn is_toggled(&self) -> bool {
        self.toggled == Some(true)
    }

    #[must_use]
    pub fn shortcut_hint(mut self, shortcut: tilo_ui_base::platform::Shortcut) -> Self {
        self.shortcut = Some(shortcut);
        self.dirty = true;
        self.layout_dirty = true;
        self
    }

    #[must_use]
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled != enabled {
            // A press may disable its own button and focus an editor in
            // the same update. Once the button leaves the tab order the
            // layout can no longer find it to relinquish the keyboard.
            if !enabled {
                self.set_focus(false);
            }
            self.enabled = enabled;
            self.dirty = true;
        }
    }

    #[must_use]
    pub fn enabled_from(mut self, state: &tilo_ui_base::LocalState<bool>) -> Self {
        let (enabled, binding) = tilo_ui_base::widget::binding::local(state);
        self.enabled = enabled;
        self.enabled_binding = Some(binding);
        self
    }

    #[must_use]
    pub fn enabled_while<S: Clone + 'static>(
        mut self,
        state: &tilo_ui_base::LocalState<S>,
        ready: impl Fn(&S) -> bool + 'static,
    ) -> Self {
        let (enabled, binding) = tilo_ui_base::widget::binding::derived(state, ready);
        self.enabled = enabled;
        self.enabled_binding = Some(binding);
        self
    }

    /// It cannot be pressed before `at` (seconds since 1970): until then it stands dimmed and
    /// counts the time left at its trailing edge, and at `at` it opens by itself. A view has no
    /// clock, so a press a rule opens after a wait (a turn's time running out) says when, and the
    /// button keeps the time.
    #[must_use]
    pub fn opening_at(mut self, at: i64) -> Self {
        self.opening = Some((at, self.enabled));
        self.follow_opening(tilo_process_services::time::unix_now_i64());
        self
    }

    /// Read the clock against the moment it opens: the seconds left on its face, or, once the
    /// moment has come, the press it was waiting for. Whether its face changed.
    fn follow_opening(&mut self, now: i64) -> bool {
        let Some((at, enabled)) = self.opening else {
            return false;
        };
        let before = (self.enabled, self.detail.clone());
        if now >= at {
            self.opening = None;
            self.set_detail(None);
            self.set_enabled(enabled);
        } else {
            let left = u64::try_from(at.saturating_sub(now)).unwrap_or(u64::MAX);
            self.set_detail(Some(tilo_ui_base::format::timecode(left)));
            self.set_enabled(false);
        }
        before != (self.enabled, self.detail.clone())
    }

    /// Mark this button as its page's encouraged action: when the page is
    /// rebuilt with a focus reset, keyboard focus starts here, so Enter
    /// activates it.
    #[must_use]
    pub fn with_default_focus(mut self) -> Self {
        self.default_focus = true;
        self
    }

    /// Mark this button as the main answer of the panel it stands in: when that panel opens,
    /// the keyboard starts here unless the view marked a control default focus. The panel marks
    /// it as it lays it out ([`crate::widget::Popover`]); a view does not call this.
    pub fn set_main_answer(&mut self, main: bool) {
        self.main_answer = main;
    }

    pub fn set_compact_toolbar_presentation(&mut self, compact: bool) {
        if compact && !self.label.is_empty() && self.compact_presentation.is_none() {
            self.compact_presentation = Some((
                std::mem::take(&mut self.label),
                self.accessible_name.take(),
                self.tooltip.take(),
                self.shortcut.take(),
            ));
            self.accessible_name = self
                .compact_presentation
                .as_ref()
                .and_then(|presentation| presentation.1.clone())
                .or_else(|| {
                    self.compact_presentation
                        .as_ref()
                        .map(|presentation| presentation.0.clone())
                });
            self.tooltip = self
                .compact_presentation
                .as_ref()
                .and_then(|presentation| presentation.2.clone())
                .or_else(|| self.accessible_name.clone());
            self.dirty = true;
        } else if !compact
            && let Some((label, accessible_name, tooltip, shortcut)) =
                self.compact_presentation.take()
        {
            self.label = label;
            self.accessible_name = accessible_name;
            self.tooltip = tooltip;
            self.shortcut = shortcut;
            self.dirty = true;
        }
    }

    /// Whether [`Self::set_compact_toolbar_presentation`] leaves a glyph to show instead of
    /// the label: a labelled button with an icon or with faces, or one already shown that way.
    pub fn shrinks_to_icon(&self) -> bool {
        (self.icon.is_some() || !self.faces.is_empty())
            && (!self.label.is_empty() || self.compact_presentation.is_some())
    }

    /// Whether the button is shown icon-only by a row short of width
    /// ([`Self::set_compact_toolbar_presentation`]).
    pub fn is_shown_compact(&self) -> bool {
        self.compact_presentation.is_some()
    }

    /// A header action that stands in its header's menu rather than in the row
    /// ([`Self::in_menu`]).
    pub fn is_menu_only(&self) -> bool {
        self.menu_only
    }

    pub fn apply_layout_external(&mut self, rect: Rect) {
        // Bitwise: this asks whether the stored size changed at all, not
        // whether it changed by more than some tolerance.
        let size_changed = rect.width().to_bits() != self.rect.width().to_bits()
            || rect.height().to_bits() != self.rect.height().to_bits();
        self.rect = rect;
        self.layout_dirty = false;
        if size_changed {
            self.dirty = true;
        }
    }
}

/// The chroma of a destructive button's danger wash: enough to read as the danger hue beside the
/// neutral secondary face, far below the status tones' own.
const DANGER_WASH_CHROMA: f32 = 0.035;

/// A flush button's hover plate is one lift step of its ground, and its press half a step past.
/// The plate is a state cue, not the control's boundary, so it holds no non-text floor: one held
/// there came out a mid-grey slab that cost the label its own floor.
const FLUSH_HOVER_LIFT: f32 = 1.0;
const FLUSH_PRESS_LIFT: f32 = 1.5;

/// `ground` lifted by each of `steps` (a button's states, rising), and the one label that reads on
/// every one: the label `wanted` takes on `ground`. Where a lift would cost that label its floor
/// (high contrast's steps are large, and a light label on a lifted dark ground loses to it), every
/// step is drawn back by the same share, so the states stay apart and the label stays put.
use tilo_ui_base::page_css::lifts_under_label;

/// What a button does: a role is its whole appearance, so an app never picks a fill, an ink, an
/// edge or a radius for one.
///
/// | Role | Use | Face |
/// |---|---|---|
/// | `Primary` | the one main action of a view | inverted: primary ink as the fill, the content surface as the label |
/// | `Secondary` | every other action | a raised control with a derived edge and primary ink |
/// | `Destructive` | deletes, removes or revokes something | the secondary face in a wash of the danger hue, lettered in danger ink; filled solid only inside the confirmation step |
/// | `Plain` | inline text actions, toolbar glyphs, close buttons | nothing at rest, a lift of its ground under the pointer; a labelled one's ink sits on its layout edge and its lift and hit area reach outward |
/// | `Tile` | app glyph on a colored tile | translucent pointer feedback leaves the artwork visible |
/// | `Key` | a keypad or keyboard key (a calculator digit, an on-screen key, a one-letter toggle) | a faint lift of its ground with type sized to the key |
/// | `Bar` | a control of the shell's top bar or a window's bar | the bar control ([`crate::widget::BarControlFace`]): nothing at rest, half a lift under the pointer, a whole lift while pressed or on, its icon in primary ink on the bar's ground |
///
/// Every role has the control radius (`radii.control`): buttons are not pills.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum ButtonRole {
    Primary,
    #[default]
    Secondary,
    Destructive,
    Plain,
    Tile,
    /// A window control with a coloured disc and a persistent action glyph.
    WindowLight,
    Key,
    Bar,
    /// An operation on the input, distinct from the keys that enter it.
    OperatorKey,
    /// Commit a keypad entry with the same geometry and motion as the other keys.
    PrimaryKey,
}

impl ButtonRole {
    const fn is_key(self) -> bool {
        matches!(self, Self::Key | Self::OperatorKey | Self::PrimaryKey)
    }

    const fn is_primary(self) -> bool {
        matches!(self, Self::Primary | Self::PrimaryKey)
    }

    const fn flush(self) -> bool {
        matches!(self, Self::Plain)
    }
}

tilo_ui_base::choice!(ButtonRole, "ButtonRole", {
    Primary => "primary",
    Secondary => "secondary",
    Destructive => "destructive",
    Plain => "plain",
    Tile => "tile",
    WindowLight => "window_light",
    Key => "key",
    Bar => "bar",
    OperatorKey => "operator_key",
    PrimaryKey => "primary_key",
});

/// Glyphs authored as one closed outline, so a toggle that is on draws them
/// filled (a starred item, a pinned one).
fn fills_when_on(icon: tilo_ui_base::icons::Icon) -> bool {
    matches!(
        icon,
        tilo_ui_base::icons::Icon::Star | tilo_ui_base::icons::Icon::Pin
    )
}

type FaceColors = (
    vello::peniko::Color,
    Option<vello::peniko::Color>,
    vello::peniko::Color,
);

fn confirmation_face_colors(theme: &Theme, interact: Interaction) -> FaceColors {
    let colors = &theme.tokens.colors;
    let rest = colors.semantic.danger;
    let active = colors.lift_on(rest, 0.5);
    // The label is resolved over both fills, so it does not change under
    // the pointer, and the feedback never costs it its contrast.
    let ink = colors.ink_on_any(
        &[rest, active],
        colors.intent.on_accent,
        ON_FILL_MIN_CONTRAST,
    );
    let fill = if interact.hovered || interact.pressed {
        active
    } else {
        rest
    };
    (fill, None, ink)
}

pub fn face_colors(theme: &Theme, role: ButtonRole, interact: Interaction) -> FaceColors {
    use vello::peniko::Color;
    let colors = &theme.tokens.colors;
    let intent = &colors.intent;

    // Disabled never keeps the fill of an enabled primary or destructive action, since a
    // translucent "Save" still reads as actionable: a faced role falls back to the secondary rest
    // face.
    if interact.disabled {
        let ink = colors.ink_on_any(
            &[colors.surfaces.raised],
            colors.text_primary,
            ON_FILL_MIN_CONTRAST,
        );
        return if matches!(role, ButtonRole::Plain | ButtonRole::Bar) {
            // These bare buttons skip the disabled group veil. Start at
            // tertiary ink and raise contrast only where the ground needs it.
            let dim = colors.ink_on_any(
                &[
                    colors.surfaces.content,
                    colors.surfaces.raised,
                    colors.surfaces.base,
                ],
                colors.text_tertiary,
                tilo_ui_base::tokens::colors::NON_TEXT_MIN_CONTRAST,
            );
            (Color::TRANSPARENT, None, dim)
        } else if matches!(role, ButtonRole::WindowLight | ButtonRole::Tile) {
            (Color::TRANSPARENT, None, ink)
        } else if role.is_key() {
            (colors.lift_on(colors.surfaces.content, 0.5), None, ink)
        } else {
            let rest = colors.surfaces.raised;
            (rest, Some(tilo_ui_base::surface::edge_on(rest)), ink)
        };
    }

    match role {
        ButtonRole::Primary | ButtonRole::PrimaryKey => {
            let (rest, hover, pressed) = (
                intent.accent,
                intent.accent_hover,
                colors.intent.accent_pressed,
            );
            let fill = if interact.pressed {
                pressed
            } else if interact.hovered {
                hover
            } else {
                rest
            };
            // The label of the inverted fill is the theme's own (`intent.on_accent`), resolved over
            // every fill so it does not change under the pointer.
            let ink = colors.ink_on_any(
                &[rest, hover, pressed],
                intent.on_accent,
                ON_FILL_MIN_CONTRAST,
            );
            (fill, None, ink)
        }
        ButtonRole::Secondary | ButtonRole::Destructive => {
            // A destructive action wears a wash of the danger hue at the raised surface's
            // lightness, so the roles read as one family: the raised neutral, a tone's wash, the
            // accent's fill. Built in OKLCH, so a cool or warm neutral never bends its hue.
            // The face is the raised tier while that is a visible step off the ground it
            // stands on (a card re-points both), and a lift step of that ground where not.
            // The face is the raised tier while that is a visible step off the ground it
            // stands on (a card re-points both), and where not, as few lift steps of that ground
            // as make one: a warm or quiet palette's single step can fall short. High contrast
            // keeps its face on the ground: its boundary is the hairline edge below.
            let ground = colors.surfaces.content;
            let seen = |face: Color| {
                tilo_ui_base::a11y::contrast_ratio(face, ground) >= VISIBLE_STEP_MIN_CONTRAST
            };
            let raised = if colors.palette.high_contrast || seen(colors.surfaces.raised) {
                colors.surfaces.raised
            } else {
                [1.0, 1.5, 2.0, 2.5, 3.0]
                    .into_iter()
                    .map(|steps| colors.lift_on(ground, steps))
                    .find(|face| seen(*face))
                    .unwrap_or_else(|| colors.lift_on(ground, 3.0))
            };
            let wanted = if role == ButtonRole::Destructive {
                colors.semantic.danger
            } else {
                colors.text_primary
            };
            let ([raised, hover, active], ink) =
                lifts_under_label(colors, raised, wanted, [0.0, 0.5, 1.0]);
            let wash = |neutral: Color| {
                if role == ButtonRole::Destructive {
                    let l = tilo_ui_paint::color::Oklch::from_color(neutral).l;
                    let danger = tilo_ui_paint::color::Oklch::from_color(colors.semantic.danger);
                    tilo_ui_paint::color::oklch(l, DANGER_WASH_CHROMA, danger.h)
                } else {
                    neutral
                }
            };
            let (rest, hover, active) = (wash(raised), wash(hover), wash(active));
            let ink = colors.ink_on_any(&[rest, hover, active], ink, ON_FILL_MIN_CONTRAST);
            let fill = if interact.pressed {
                active
            } else if interact.hovered {
                hover
            } else {
                rest
            };
            // A secondary face's fill sits a surface step off its ground, and a quiet dark
            // palette's step is under the 3:1 a control's rest boundary needs, so the face
            // states a boundary measured on the ground it stands on, as a card's does.
            let edge = if colors.palette.high_contrast {
                // High contrast keeps the theme's hairline (`chrome::panel_border`).
                Some(tilo_ui_base::chrome::panel_border(theme))
            } else {
                Some(tilo_ui_base::surface::edge_on_ground(rest, ground))
            };
            (fill, edge, ink)
        }
        ButtonRole::Key | ButtonRole::OperatorKey => {
            let ([rest, hover, pressed], ink) = if role == ButtonRole::OperatorKey {
                tilo_ui_base::page_css::operator_key_colors(colors)
            } else {
                lifts_under_label(
                    colors,
                    colors.surfaces.content,
                    colors.text_primary,
                    [0.5, 1.0, 1.5],
                )
            };
            let fill = if interact.pressed {
                pressed
            } else if interact.hovered {
                hover
            } else {
                rest
            };
            (fill, None, ink)
        }
        ButtonRole::Bar | ButtonRole::WindowLight => {
            let ([hover, pressed], ink) = lifts_under_label(
                colors,
                colors.surfaces.content,
                colors.text_primary,
                [FLUSH_HOVER_LIFT, FLUSH_PRESS_LIFT],
            );
            let fill = if interact.pressed {
                pressed
            } else if interact.hovered {
                hover
            } else {
                Color::TRANSPARENT
            };
            (fill, None, ink)
        }
        ButtonRole::Tile if !theme.colors_are_forced() && !colors.palette.high_contrast => {
            let wash = if interact.pressed {
                Color::from_rgba8(0, 0, 0, 36)
            } else if interact.hovered {
                Color::from_rgba8(255, 255, 255, 12)
            } else {
                Color::TRANSPARENT
            };
            (wash, None, colors.text_primary)
        }
        ButtonRole::Tile | ButtonRole::Plain => {
            // Hover and press are neutral lifts of the ground: never the
            // accent, which is for what is selected. At rest a plain button
            // paints nothing: it stands on the ground its container handed it
            // (`surfaces.content`, re-pointed by `Theme::on_ground` inside a
            // region). One ink reads on the ground, the plate and the press.
            let ([hover, pressed], ink) = lifts_under_label(
                colors,
                colors.surfaces.content,
                colors.text_primary,
                [FLUSH_HOVER_LIFT, FLUSH_PRESS_LIFT],
            );
            let fill = if interact.pressed {
                pressed
            } else if interact.hovered {
                hover
            } else {
                Color::TRANSPARENT
            };
            (fill, None, ink)
        }
    }
}

fn state_face_colors(
    theme: &Theme,
    role: ButtonRole,
    confirms: bool,
    on: bool,
    interact: Interaction,
) -> (FaceColors, Interaction) {
    let on = on && !interact.disabled;
    let interact = Interaction {
        hovered: interact.hovered && !on,
        ..interact
    };
    let (fill, edge, ink) = resolve_face_colors(theme, role, confirms, interact);
    let fill = if on && !interact.pressed {
        theme.tokens.colors.intent.selection
    } else {
        fill
    };
    ((fill, edge, ink), interact)
}

fn resolve_face_colors(
    theme: &Theme,
    role: ButtonRole,
    confirms: bool,
    interact: Interaction,
) -> FaceColors {
    if confirms && role == ButtonRole::Destructive && !interact.disabled {
        confirmation_face_colors(theme, interact)
    } else {
        face_colors(theme, role, interact)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct FaceMetrics {
    height: f64,
    /// Inset of the content from each side.
    pad_x: f64,
    icon: f64,
    /// The side of a person's face leading a label: a step larger than an icon, so their
    /// initials stay legible in a chip.
    avatar: f64,
    icon_gap: f64,
    hint_gap: f64,
    label_style: TextStyle,
}

impl FaceMetrics {
    fn of(size: ControlSize, theme: &Theme) -> Self {
        let metrics = &theme.tokens.metrics;
        let spacing = &theme.tokens.spacing;
        // Lucide at 16 in every small and regular control, 20 in a large one.
        let (pad_x, icon) = match size {
            ControlSize::Small => (spacing.s2, metrics.icon_control),
            ControlSize::Regular => (spacing.s3, metrics.icon_control),
            ControlSize::Large => (spacing.s4, metrics.icon_bar),
        };
        let height = size.height(theme);
        // The icon grows with the label at a large text scale, never past
        // the face's inner band.
        let icon = (f64::from(icon) * f64::from(theme.text_scale.max(1.0)))
            .min(height - 2.0 * f64::from(spacing.s1))
            .round();
        let avatar = (f64::from(metrics.icon_md) * f64::from(theme.text_scale.max(1.0)))
            .max(icon)
            .min(height - 2.0 * f64::from(spacing.s1))
            .round();
        Self {
            height,
            pad_x: f64::from(pad_x),
            icon,
            avatar,
            icon_gap: f64::from(metrics.icon_label_gap),
            hint_gap: f64::from(spacing.s3),
            label_style: size.label_style(theme),
        }
    }

    fn of_role(size: ControlSize, role: ButtonRole, theme: &Theme) -> Self {
        let mut metrics = Self::of(size, theme);
        if role.is_key() {
            use tilo_ui_base::tokens::TextRole;
            metrics.label_style = theme.text(match size {
                ControlSize::Small => TextRole::Label,
                ControlSize::Regular => TextRole::Heading,
                ControlSize::Large => TextRole::Title,
            });
            metrics.icon = f64::from(metrics.label_style.size).round();
        }
        if matches!(role, ButtonRole::Bar | ButtonRole::WindowLight) {
            // A bar control fills the bar's band inside the chrome's tight inset, so its size is
            // the band's height less that inset: `Small`, `Regular` and `Large` make the bar 28,
            // 32 and 40 tall at 1×, which is what the bar's size setting asks for.
            let tokens = &theme.tokens;
            metrics.height =
                (metrics.height - 2.0 * f64::from(tokens.spacing.rhythm.tight)).max(1.0);
            metrics.pad_x = f64::from(tokens.spacing.rhythm.related);
            metrics.label_style = theme.text(tilo_ui_base::tokens::TextRole::Label);
        }
        metrics
    }

    fn stock(size: ControlSize) -> Self {
        static STOCK: std::sync::LazyLock<[FaceMetrics; 3]> = std::sync::LazyLock::new(|| {
            let theme = Theme::dark();
            [
                FaceMetrics::of(ControlSize::Small, &theme),
                FaceMetrics::of(ControlSize::Regular, &theme),
                FaceMetrics::of(ControlSize::Large, &theme),
            ]
        });
        let index = match size {
            ControlSize::Small => 0,
            ControlSize::Regular => 1,
            ControlSize::Large => 2,
        };
        STOCK
            .get(index)
            .cloned()
            .unwrap_or_else(|| Self::of(size, &Theme::dark()))
    }

    /// The same face `factor` times larger: what a dock item under the pointer is, and where a
    /// button on its way between two control sizes stands at each frame. The label grows with
    /// the glyph, so the face reads as one thing rather than an icon in a large box.
    fn scaled(mut self, factor: f64) -> Self {
        let factor = if factor.is_finite() && factor > 0.0 {
            factor
        } else {
            1.0
        };
        if (factor - 1.0).abs() < 1e-6 {
            return self;
        }
        self.height *= factor;
        self.pad_x *= factor;
        self.icon *= factor;
        self.avatar *= factor;
        self.icon_gap *= factor;
        self.hint_gap *= factor;
        self.label_style.size = f32_of_f64(f64::from(self.label_style.size) * factor);
        self.label_style.line_height = f32_of_f64(f64::from(self.label_style.line_height) * factor);
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FaceSizer {
    metrics: FaceMetrics,
}

impl FaceSizer {
    pub fn of(size: ControlSize, theme: &Theme) -> Self {
        Self {
            metrics: FaceMetrics::of(size, theme),
        }
    }

    pub fn stock(size: ControlSize) -> Self {
        Self {
            metrics: FaceMetrics::stock(size),
        }
    }

    pub fn height(&self) -> f64 {
        self.metrics.height
    }

    pub fn intrinsic_width(
        &self,
        text: &mut TextRenderer,
        icon: Option<tilo_ui_base::icons::Icon>,
        label: &str,
    ) -> f64 {
        FaceContent {
            additional_icons: &[],
            calendar_day: 0,
            clock_minute: None,
            icon,
            image: None,
            faces: &[],
            follows_you: false,
            avatar: None,
            placeholder: false,
            tone: None,
            badge: None,
            label,
            detail: None,
            hint: None,
            flush: false,
            filled_icon: false,
            menu: false,
        }
        .intrinsic_width(&self.metrics, text, self.metrics.height, false)
    }
}

fn paint_corner_badge(ctx: &mut PaintCtx<'_>, rect: Rect, label: &str) {
    use crate::widget::badge::BadgeFace;
    let height = BadgeFace::height(ctx.theme);
    let width = BadgeFace::intrinsic_width(label, ctx.text, ctx.theme).min(rect.width());
    let pill = Rect::new(rect.x1 - width, rect.y1 - height, rect.x1, rect.y1);
    BadgeFace::new(pill, label).paint(ctx.scene, ctx.transform, ctx.text, ctx.theme);
}

struct FaceContent<'a> {
    additional_icons: &'a [tilo_ui_base::icons::Icon],
    calendar_day: i64,
    clock_minute: Option<i64>,
    icon: Option<tilo_ui_base::icons::Icon>,
    /// Painted instead of `icon` on an icon-only face.
    image: Option<&'a vello::peniko::ImageData>,
    faces: &'a [Person],
    /// The first face follows the person looking, and wears the follower's mark.
    follows_you: bool,
    avatar: Option<&'a Person>,
    placeholder: bool,
    /// What the content marks means: its colour, where the face's own ink would stand.
    tone: Option<Tone>,
    badge: Option<&'a str>,
    label: &'a str,
    detail: Option<&'a str>,
    hint: Option<String>,
    flush: bool,
    filled_icon: bool,
    menu: bool,
}

impl FaceContent<'_> {
    fn extra_width(&self, side: f64, gap: f64) -> f64 {
        tilo_ui_base::num::f64_of_usize(self.additional_icons.len()) * (side + gap)
    }

    /// The narrowest face of `height` that shows everything without eliding:
    /// an icon-only face is a square, a group of faces is as wide as the faces it shows, and a
    /// labelled action is at least twice its height. A choice already shows an arrow, so
    /// reserve one full pointer target and let the value determine the rest.
    fn intrinsic_width(
        &self,
        metrics: &FaceMetrics,
        text: &mut TextRenderer,
        height: f64,
        choice: bool,
    ) -> f64 {
        // A face with no label draws its icon alone (see `paint`): a shortcut hint or a detail
        // beside it is never painted, so it must not hold room the row could give a field.
        if self.label.is_empty() {
            if !self.faces.is_empty() {
                let pad = if self.flush { 0.0 } else { metrics.pad_x };
                let group = tilo_ui_base::presence::FaceStack::in_face(height)
                    .group_width(self.faces.len());
                return (group + 2.0 * pad).ceil();
            }
            if self.icon.is_some() && !self.additional_icons.is_empty() {
                return (metrics.icon
                    + self.extra_width(metrics.icon, metrics.icon_gap)
                    + 2.0 * metrics.pad_x)
                    .ceil()
                    .max(height);
            }
            return height;
        }
        let pad = if self.flush { 0.0 } else { metrics.pad_x };
        let mut width = 2.0 * pad;
        if self.avatar.is_some() {
            width += metrics.avatar + metrics.icon_gap;
        } else if self.icon.is_some() {
            width +=
                metrics.icon + metrics.icon_gap + self.extra_width(metrics.icon, metrics.icon_gap);
        }
        if !self.faces.is_empty() {
            width += tilo_ui_base::presence::FaceStack::in_face(height)
                .group_width(self.faces.len())
                + metrics.icon_gap;
        }
        if !self.label.is_empty() {
            width += f64::from(text.measure_style(self.label, None, &metrics.label_style).0);
        }
        if let Some(detail) = self.detail {
            width += metrics.hint_gap
                + f64::from(text.measure_style(detail, None, &metrics.label_style).0);
        }
        if let Some(hint) = &self.hint {
            width += metrics.hint_gap
                + f64::from(text.measure_style(hint, None, &metrics.label_style).0);
        }
        if self.menu && !self.label.is_empty() {
            width += metrics.icon_gap + metrics.icon;
        }
        if self.flush {
            width.ceil()
        } else {
            width
                .ceil()
                .max(if choice || !self.additional_icons.is_empty() {
                    height
                } else {
                    2.0 * height
                })
        }
    }

    /// The group of who is here from `left` on, centred on the face: the faces shown and a
    /// face counting the rest, on the bar's own ground so each face's ring separates
    /// it from the next.
    fn draw_faces(&self, ctx: &mut PaintCtx<'_>, left: f64, center_y: f64, side: f64) {
        let stack = tilo_ui_base::presence::FaceStack::in_face(side);
        let (shown, more) = stack.group(self.faces.len());
        let palette = &ctx.theme.tokens.colors.presence;
        let mut faces: Vec<tilo_ui_base::presence::Face<'_>> = self
            .faces
            .iter()
            .take(shown)
            .map(|who| tilo_ui_base::presence::Face::of(who, palette.hue(who.hue)))
            .collect();
        // The face the control is about wears the follower's mark, where its person follows the
        // one looking: the badge the presence face already draws, never a count's dot.
        if let Some(first) = faces.first_mut() {
            first.follows_you = self.follows_you;
        }
        let width = stack.width_of(faces.len(), more);
        stack.paint(
            ctx,
            (left + width, center_y),
            (&faces, more),
            tilo_ui_base::chrome::panel_ground(ctx.theme),
        );
    }

    fn draw_image(&self, ctx: &mut PaintCtx<'_>, image: &vello::peniko::ImageData, rect: Rect) {
        let (width, height) = (f64::from(image.width), f64::from(image.height));
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let place = Affine::translate((rect.x0, rect.y0))
            * Affine::scale_non_uniform(rect.width() / width, rect.height() / height);
        ctx.scene.fill(
            vello::peniko::Fill::NonZero,
            ctx.transform,
            &vello::peniko::ImageBrush::new(image.clone()),
            Some(place),
            &rect,
        );
    }

    fn draw_icon(
        &self,
        ctx: &mut PaintCtx<'_>,
        icon: tilo_ui_base::icons::Icon,
        rect: Rect,
        ink: vello::peniko::Color,
        gap: f64,
    ) {
        let mut bounds = rect;
        for glyph in self.additional_icons {
            bounds = bounds + vello::kurbo::Vec2::new(rect.width() + gap, 0.0);
            tilo_ui_base::icons::draw_icon(
                ctx.scene,
                ctx.transform,
                bounds,
                *glyph,
                ink,
                tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
            );
        }
        if self.filled_icon {
            icon.draw_filled(ctx.scene, ctx.transform, rect, ink);
        } else {
            tilo_ui_base::icons::draw_icon(
                ctx.scene,
                ctx.transform,
                rect,
                icon,
                ink,
                tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
            );
        }
    }

    /// Paints the content centred in `rect`. A label that does not fit is
    /// elided, never painted across the edge; the hint is dropped before the
    /// label is shortened.
    fn paint(
        &self,
        ctx: &mut PaintCtx<'_>,
        face: &FacePaint<'_>,
        ink: vello::peniko::Color,
        hint_ink: vello::peniko::Color,
    ) {
        let (rect, metrics, role) = (face.rect, face.metrics, face.role);
        // The app's primary action says its whole words: a box the row planned narrower than
        // them clips nothing of what it does.
        let whole = role.is_primary();
        let ink = self.tone.map_or(ink, |tone| tone.colour(ctx.theme));
        let icon_px = metrics.icon.min(rect.height());
        let extra = self.extra_width(icon_px, metrics.icon_gap);
        if self.label.is_empty() {
            if !self.faces.is_empty() {
                let width = tilo_ui_base::presence::FaceStack::in_face(rect.height())
                    .group_width(self.faces.len());
                self.draw_faces(
                    ctx,
                    rect.center().x - width / 2.0,
                    rect.center().y,
                    rect.height(),
                );
                return;
            }
            if let Some(who) = self.avatar {
                // A touch target grows independently of the face on the bar.
                let side = metrics.avatar.min(rect.height()).min(rect.width());
                let face = Rect::new(
                    rect.center().x - side / 2.0,
                    rect.center().y - side / 2.0,
                    rect.center().x + side / 2.0,
                    rect.center().y + side / 2.0,
                );
                tilo_ui_base::widget::AvatarFace::of(who).paint(ctx, face);
                return;
            }
            if let Some(image) = self.image {
                let ix = rect.center().x - icon_px / 2.0;
                let iy = rect.center().y - icon_px / 2.0;
                self.draw_image(ctx, image, Rect::new(ix, iy, ix + icon_px, iy + icon_px));
                if let Some(badge) = self.badge {
                    paint_corner_badge(ctx, rect, badge);
                }
                return;
            }
            if let Some(icon) = self.icon {
                if role == ButtonRole::Tile
                    && self.additional_icons.is_empty()
                    && !ctx.theme.colors_are_forced()
                    && !ctx.theme.tokens.colors.palette.high_contrast
                    && tilo_ui_base::icons::tile::paint_interactive(
                        ctx.scene,
                        ctx.transform,
                        rect,
                        icon,
                        self.calendar_day,
                        self.clock_minute,
                        f64::from(face.opening),
                    )
                {
                    return;
                }
                let ix = rect.center().x - (icon_px + extra) / 2.0;
                let iy = rect.center().y - icon_px / 2.0;
                self.draw_icon(
                    ctx,
                    icon,
                    Rect::new(ix, iy, ix + icon_px, iy + icon_px),
                    ink,
                    metrics.icon_gap,
                );
            }
            return;
        }
        let style = &metrics.label_style;
        let avatar_px = metrics.avatar.min(rect.height());
        let lead = if self.avatar.is_some() {
            avatar_px + metrics.icon_gap
        } else if self.icon.is_some() {
            icon_px + metrics.icon_gap + extra
        } else {
            0.0
        } + if self.faces.is_empty() {
            0.0
        } else {
            tilo_ui_base::presence::FaceStack::in_face(rect.height()).group_width(self.faces.len())
                + metrics.icon_gap
        };
        let pad = if self.flush { 0.0 } else { metrics.pad_x };
        if let Some(detail) = self.detail.filter(|detail| !detail.is_empty()) {
            let detail_w = f64::from(ctx.text.measure_style(detail, None, style).0);
            let detail_x = rect.x1 - pad - detail_w;
            let label_width = (detail_x - metrics.hint_gap - rect.x0 - pad - lead).max(1.0);
            // A pixel and a half of slack: a face sized to its measured label never elides it
            // over shaping round-off. A primary's words are never cut.
            let slack = if whole { 10_000.0 } else { 1.5 };
            let label =
                ctx.text
                    .elide_to_width_style(self.label, f32_of_f64(label_width + slack), style);
            let (_, label_h) = ctx.text.measure_style(&label, None, style);
            let text_y = rect.y0 + (rect.height() - f64::from(label_h)) / 2.0;
            let leading = rect.x0 + pad;
            if let Some(icon) = self.icon {
                let iy = rect.center().y - icon_px / 2.0;
                self.draw_icon(
                    ctx,
                    icon,
                    Rect::new(leading, iy, leading + icon_px, iy + icon_px),
                    ink,
                    metrics.icon_gap,
                );
            }
            if let Some(who) = self.avatar {
                let iy = rect.center().y - avatar_px / 2.0;
                let face = Rect::new(leading, iy, leading + avatar_px, iy + avatar_px);
                tilo_ui_base::widget::AvatarFace::of(who).paint(ctx, face);
            }
            if !self.faces.is_empty() {
                self.draw_faces(ctx, leading, rect.center().y, rect.height());
            }
            let label_x = leading + lead;
            let label_ink = if self.placeholder { hint_ink } else { ink };
            ctx.text(&label, style, label_ink, Point::new(label_x, text_y), None);
            ctx.text(detail, style, hint_ink, Point::new(detail_x, text_y), None);
            return;
        }
        let trail = if self.menu {
            metrics.icon_gap + icon_px
        } else {
            0.0
        };
        let spare = (rect.width() - 2.0 * pad - lead - trail).max(1.0);
        let hint = self.hint.as_ref().and_then(|hint| {
            let label_w = f64::from(ctx.text.measure_style(self.label, None, style).0);
            let hint_w = f64::from(ctx.text.measure_style(hint, None, style).0);
            (label_w + metrics.hint_gap + hint_w <= spare).then_some((hint.as_str(), hint_w))
        });
        let label_width = hint.map_or(spare, |(_, hint_w)| spare - metrics.hint_gap - hint_w);
        // A pixel and a half of slack: a face sized to its measured label never elides it over
        // shaping round-off, which a label and the shortcut beside it each add to. A primary's
        // words are never cut.
        let slack = if whole { 10_000.0 } else { 1.5 };
        let label = ctx.text.elide_to_width_style(
            self.label,
            f32_of_f64(label_width.max(1.0) + slack),
            style,
        );
        let (label_w, label_h) = ctx.text.measure_style(&label, None, style);
        let hint_w = hint.map_or(0.0, |(_, w)| metrics.hint_gap + w);
        let cluster = lead + f64::from(label_w) + hint_w + trail;
        // Plain actions with a leading glyph read as a list when stretched. Keep the
        // glyph and label columns steady as the words (or the available width) change.
        let start_x = if self.flush && self.icon.is_some() && !self.menu {
            rect.x0 + pad
        } else {
            rect.center().x - cluster / 2.0
        };
        if let Some(icon) = self.icon {
            let iy = rect.center().y - icon_px / 2.0;
            let mut bounds = Rect::new(start_x, iy, start_x + icon_px, iy + icon_px);
            // Leave the label and its measured advance alone. Use one pixel
            // of the gap on each side for the fine detail in provider marks.
            let mut glyph_ink = ink;
            if role == ButtonRole::Bar && icon.is_brand() && self.tone.is_none() {
                bounds = bounds.inset((start_x - rect.x0).clamp(0.0, 1.0));
                if !face.interact.disabled
                    && let Some([r, g, b]) = icon.provider_ink(ctx.theme)
                {
                    glyph_ink = vello::peniko::Color::from_rgb8(r, g, b);
                }
            }
            self.draw_icon(ctx, icon, bounds, glyph_ink, metrics.icon_gap);
        }
        if let Some(who) = self.avatar {
            let iy = rect.center().y - avatar_px / 2.0;
            let face = Rect::new(start_x, iy, start_x + avatar_px, iy + avatar_px);
            tilo_ui_base::widget::AvatarFace::of(who).paint(ctx, face);
        }
        if !self.faces.is_empty() {
            self.draw_faces(ctx, start_x, rect.center().y, rect.height());
        }
        let text_y = rect.y0 + (rect.height() - f64::from(label_h)) / 2.0;
        let label_x = start_x + lead;
        let label_ink = if self.placeholder { hint_ink } else { ink };
        ctx.text(&label, style, label_ink, Point::new(label_x, text_y), None);
        if let Some((hint, _)) = hint {
            let hint_x = label_x + f64::from(label_w) + metrics.hint_gap;
            ctx.text(hint, style, hint_ink, Point::new(hint_x, text_y), None);
        }
        if self.menu {
            let ix = label_x + f64::from(label_w) + hint_w + metrics.icon_gap;
            let iy = rect.center().y - icon_px / 2.0;
            tilo_ui_base::icons::draw_icon(
                ctx.scene,
                ctx.transform,
                Rect::new(ix, iy, ix + icon_px, iy + icon_px),
                tilo_ui_base::icons::Icon::ChevronDown,
                ink,
                tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
            );
        }
    }
}

fn hint_ink(
    theme: &Theme,
    role: ButtonRole,
    ink: vello::peniko::Color,
    fill: vello::peniko::Color,
) -> vello::peniko::Color {
    match role {
        ButtonRole::Primary | ButtonRole::PrimaryKey => ink,
        ButtonRole::Secondary
        | ButtonRole::Destructive
        | ButtonRole::Plain
        | ButtonRole::Key
        | ButtonRole::OperatorKey
        | ButtonRole::Tile
        | ButtonRole::Bar
        | ButtonRole::WindowLight => {
            let ground = if fill.components[3] > 0.0 {
                fill
            } else {
                theme.tokens.colors.surfaces.content
            };
            theme.tokens.colors.ink_on_any(
                &[ground],
                theme.tokens.colors.text_dim,
                ON_FILL_MIN_CONTRAST,
            )
        }
    }
}

fn shortcut_text(shortcut: &tilo_ui_base::platform::Shortcut) -> String {
    shortcut.label(tilo_ui_base::platform::PlatformConventions::new(
        tilo_ui_base::platform::Platform::current(),
    ))
}

/// One button face, painted: the shared body of the retained [`Button`] and
/// the immediate-mode [`Button::paint`], so the two are pixel-identical.
struct FacePaint<'a> {
    supports_hover: bool,
    light_reveal: Option<(f32, f32)>,
    rect: Rect,
    role: ButtonRole,
    /// A field that opens a list, edged as a dropdown is.
    field: bool,
    composer_action: bool,
    confirms: bool,
    on: bool,
    interact: Interaction,
    content: FaceContent<'a>,
    metrics: &'a FaceMetrics,
    moment: tilo_ui_base::part_paint::Moment,
    opening: f32,
    palette: Option<FaceColors>,
}

fn container_states(interact: Interaction, on: bool) -> tilo_ui_base::part_paint::States {
    States::REST
        .with(States::HOVERED, interact.hovered)
        .with(States::PRESSED, interact.pressed)
        .with(States::FOCUSED, interact.focused)
        .with(States::DISABLED, interact.disabled)
        .with(States::ON, on)
}

impl FacePaint<'_> {
    fn colors(&self, theme: &Theme) -> FaceColors {
        self.palette.unwrap_or_else(|| {
            let (fill, edge, ink) =
                state_face_colors(theme, self.role, self.confirms, self.on, self.interact).0;
            if self.composer_action
                && self.role == ButtonRole::Plain
                && !self.interact.disabled
                && !self.interact.pressed
                && !self.interact.hovered
                && !self.on
                && !theme.colors_are_forced()
                && !theme.tokens.colors.palette.high_contrast
            {
                let colors = &theme.tokens.colors;
                let rest = colors.surfaces.raised;
                return (
                    rest,
                    None,
                    colors.ink_on_any(&[rest], colors.text_dim, ON_FILL_MIN_CONTRAST),
                );
            }
            if self.inline_choice(theme)
                && !self.interact.hovered
                && !self.interact.pressed
                && !self.on
            {
                let ground = theme.tokens.colors.surfaces.content;
                let wash = ground.lerp_rect(fill, 0.55);
                (
                    wash,
                    edge,
                    theme
                        .tokens
                        .colors
                        .ink_on_any(&[wash], ink, ON_FILL_MIN_CONTRAST),
                )
            } else {
                (fill, edge, ink)
            }
        })
    }

    fn inline_choice(&self, theme: &Theme) -> bool {
        self.field
            && self.role == ButtonRole::Secondary
            && !theme.colors_are_forced()
            && !theme.tokens.colors.palette.high_contrast
    }

    fn face_rect(&self) -> Rect {
        if self.content.flush {
            self.rect.inflate(self.metrics.pad_x, 0.0)
        } else {
            self.rect
        }
    }

    fn painted_container(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
    ) -> Option<tilo_ui_base::part_paint::Painted> {
        let set = theme.painter(tilo_ui_base::tokens::SurfaceRole::Control);
        let (fill, edge, ink) = self.colors(theme);
        tilo_ui_base::part_paint::paint_part(
            scene,
            transform,
            self.face_rect(),
            (
                set,
                tilo_ui_base::part_paint::Part::ButtonContainer,
                tilo_ui_base::tokens::SurfaceRole::Control,
            ),
            self.moment,
            &tilo_ui_base::part_paint::part_tokens(
                theme,
                tilo_ui_base::tokens::SurfaceRole::Control,
                (fill, ink, edge.unwrap_or(vello::peniko::Color::TRANSPARENT)),
                theme.tokens.colors.surfaces.content,
            ),
            theme,
        )
    }

    fn painted_shape(&self, theme: &Theme) -> Option<vello::kurbo::BezPath> {
        self.painted_container(&mut Scene::new(), Affine::IDENTITY, theme)?
            .hit
    }

    /// The disc is optical. Layout, focus and hit testing keep the full
    /// bar button. Touch always shows the command.
    fn window_light(&self, ctx: &mut PaintCtx<'_>) -> bool {
        use tilo_ui_base::icons::Icon;
        let colors = &ctx.theme.tokens.colors;
        if self.role != ButtonRole::WindowLight
            || self.interact.disabled
            || !self.content.label.is_empty()
            || ctx.theme.colors_are_forced()
            || colors.palette.high_contrast
        {
            return false;
        }
        let Some(icon) = self.content.icon else {
            return false;
        };
        let tone = match icon {
            Icon::X => colors.window_lights[0],
            Icon::Minus => colors.window_lights[1],
            Icon::Maximize2 | Icon::Minimize2 => colors.window_lights[2],
            _ => return false,
        };
        let tone = if self.supports_hover
            && let Some((_, color)) = self.light_reveal
            && color < 1.0
        {
            use tilo_ui_base::tokens::colors::mix8;
            mix8(
                mix8(colors.surfaces.base, colors.text_dim, 0.44),
                tone,
                color,
            )
        } else {
            tone
        };
        let active = |state: States| {
            if state.contains(States::PRESSED) {
                0.88
            } else if state.contains(States::HOVERED) {
                1.1
            } else {
                1.0
            }
        };
        let from = active(self.moment.state.was);
        let scale = from + (active(self.moment.state.now) - from) * f64::from(self.moment.progress);
        // Touch keeps the larger, labelled face. A mouse can reveal the
        // command on approach without changing the hit target or layout.
        let size = if self.supports_hover { 1.0 } else { 1.25 };
        let diameter = (self.metrics.icon * size * scale)
            .min(self.rect.height())
            .min(self.rect.width());
        let disc = vello::kurbo::Circle::new(self.rect.center(), diameter / 2.0);
        let ink = colors.ink_on_any(&[tone], colors.text_primary, ON_FILL_MIN_CONTRAST);
        ctx.scene.fill(
            vello::peniko::Fill::NonZero,
            ctx.transform,
            tone,
            None,
            &disc,
        );
        ctx.scene.stroke(
            &vello::kurbo::Stroke::new(1.0),
            ctx.transform,
            vello::peniko::Color::from_rgba8(0, 0, 0, 32),
            None,
            &vello::kurbo::Circle::new(self.rect.center(), (diameter - 1.0).max(0.0) / 2.0),
        );
        let reveal = |state: States| {
            if !self.supports_hover
                || state.contains(States::HOVERED)
                || state.contains(States::PRESSED)
                || state.contains(States::FOCUSED)
            {
                1.0
            } else {
                0.0
            }
        };
        let start = reveal(self.moment.state.was);
        let opacity = start + (reveal(self.moment.state.now) - start) * self.moment.progress;
        let opacity = if self.supports_hover {
            self.light_reveal.map_or(opacity, |(symbols, _)| symbols)
        } else {
            1.0
        };
        if opacity > 0.0 {
            let side = diameter * 0.7;
            self.content.draw_icon(
                ctx,
                icon,
                Rect::from_center_size(self.rect.center(), (side, side)),
                ink.multiply_alpha(opacity),
                self.metrics.icon_gap,
            );
        }
        true
    }

    /// A key's legend follows the fill's release. Its face, hit area and
    /// focus outline keep their bounds, with no extra layout or clock.
    fn legend_transform(&self, theme: &Theme, transform: Affine) -> Affine {
        if (!self.composer_action && !self.role.is_key())
            || self.interact.disabled
            || theme.motion().reduced()
            || theme.colors_are_forced()
            || theme.tokens.colors.palette.high_contrast
        {
            return transform;
        }
        if self.composer_action {
            // The glyph follows the existing control clock, including the
            // release from a press. Its face and focus ring stay still.
            let pose = |state: States| {
                let down = state.contains(States::PRESSED);
                let send = self.content.icon == Some(tilo_ui_base::icons::Icon::Send);
                let lift =
                    if send && !down && self.role.is_primary() && state.contains(States::HOVERED) {
                        1.0
                    } else {
                        0.0
                    };
                let scale = if send { 1.0 } else { 0.8 };
                (lift, if down { scale * 0.82 } else { scale })
            };
            let (x, size) = pose(self.moment.state.was);
            let (to, end) = pose(self.moment.state.now);
            let t = f64::from(self.moment.progress.clamp(0.0, 1.0));
            let shift = x + (to - x) * t;
            return transform
                * Affine::translate((shift, -shift))
                * Affine::scale_about(size + (end - size) * t, self.rect.center());
        }
        let depth = if self.moment.state.now.contains(States::PRESSED) {
            1.0
        } else if self.moment.state.was.contains(States::PRESSED) {
            1.0 - f64::from(self.moment.progress.clamp(0.0, 1.0))
        } else {
            return transform;
        };
        transform * Affine::scale_about(1.0 - 0.1 * depth, self.rect.center())
    }

    fn paint(&self, ctx: &mut PaintCtx<'_>) -> Option<vello::kurbo::BezPath> {
        let theme = ctx.theme;
        let disabled = self.interact.disabled;
        let (fill, edge, ink) = self.colors(theme);
        let mut container = Scene::new();
        let light = self.window_light(ctx);
        let painted = if light {
            None
        } else {
            self.painted_container(&mut container, ctx.transform, theme)
        };
        // A date, person or status is an inline value. A touch target can be
        // much taller than its label. Keep that space available to the finger.
        let mut face_rect = self.face_rect();
        let radius = if painted.is_none() && self.composer_action {
            face_rect.height().min(face_rect.width()) * 0.5
        } else if painted.is_none() && self.inline_choice(theme) {
            let line = f64::from(self.metrics.label_style.line_height_px_at(theme.text_scale));
            let content = line.max(self.metrics.avatar).max(self.metrics.icon);
            let height = content + 2.0 * f64::from(theme.tokens.spacing.s1);
            let inset = ((face_rect.height() - height) * 0.5).floor().max(0.0);
            face_rect = face_rect.inflate(0.0, -inset);
            face_rect.height() * 0.5
        } else {
            f64::from(theme.tokens.radii.control)
        };
        let shape = if self.role == ButtonRole::Tile {
            tilo_ui_base::icons::tile::surface(face_rect)
        } else {
            RoundedRect::from_rect(face_rect, radius)
        };
        // Disabled is the rest face under one group alpha (HIG §9.5), the same signal every
        // filled control gives. A bare face (plain, bar) has no fill to dim and states its own
        // dim ink, so a veil over it would only push its glyph under the non-text floor.
        let veiled = disabled && !matches!(self.role, ButtonRole::Plain | ButtonRole::Bar);
        if veiled {
            let clip = if painted.is_some() {
                RoundedRect::from_rect(face_rect, 0.0)
            } else {
                shape
            };
            crate::widget::paint_disabled(ctx.scene, ctx.transform, &clip);
        }
        if painted.is_some() {
            ctx.scene.append(&container, None);
        }
        // A painted container draws its own fill; a boundary the role states still stands over
        // it (a secondary face measures its edge on the ground), and only where the role names
        // none does the toolkit's own hairline stand in for the rest edge.
        let bordered = light
            || painted.is_some()
            || tilo_ui_base::surface::control_face(ctx.scene, ctx.transform, &shape, fill, theme);
        let edge = if self.field
            && self.role == ButtonRole::Secondary
            && !theme.colors_are_forced()
            && !theme.tokens.colors.palette.high_contrast
        {
            // The chevron stays legible on its own. Theme-drawn borders and
            // keyboard focus take precedence over this quiet resting edge.
            (!bordered).then_some(theme.tokens.colors.overlay_border_subtle)
        } else if self.field && self.role == ButtonRole::Secondary && edge.is_none() && !bordered {
            Some(tilo_ui_base::surface::edge_on(
                theme.tokens.colors.surfaces.raised,
            ))
        } else {
            edge
        };
        let hit = painted.and_then(|painted| painted.hit);
        let hint = hint_ink(theme, self.role, ink, fill);
        if !light {
            let transform = self.legend_transform(theme, ctx.transform);
            self.content
                .paint(&mut ctx.with_transform(transform), self, ink, hint);
        }
        // Rest edge and focus ring share one half-pixel-inset outline. A disabled face's edge
        // dims with the face under the one group alpha, so it reads as the same button,
        // disabled, rather than as an outlined button of another style.
        let outline = tilo_ui_base::surface::edge_outline(face_rect, radius);
        if disabled {
            if let Some(edge) = edge {
                ctx.scene.stroke(
                    &vello::kurbo::Stroke::new(REST_BORDER_WIDTH),
                    ctx.transform,
                    edge,
                    None,
                    &outline,
                );
            }
            if veiled {
                ctx.scene.pop_layer();
            }
            return hit;
        }
        if self.interact.focused && !disabled {
            let ring = theme.tokens.colors.intent.accent_ink;
            if let Some(hit) = &hit {
                ctx.scene.stroke(
                    &vello::kurbo::Stroke::new(FOCUS_RING_WIDTH),
                    ctx.transform,
                    ring,
                    None,
                    hit,
                );
                return Some(hit.clone());
            }
            // The tile's artwork lifts inside the scrolling lane. Its full
            // hit box can reach beyond the clip, so trace the actual face.
            // Separate the ring from artwork of any app colour.
            if self.role == ButtonRole::Tile {
                let gap = f64::from(theme.tokens.metrics.chrome_rule_px);
                let contour = |outset: f64| {
                    RoundedRect::from_rect(
                        shape.rect().inset(outset),
                        shape.radii().top_left + outset,
                    )
                };
                ctx.scene.stroke(
                    &vello::kurbo::Stroke::new(gap),
                    ctx.transform,
                    theme.tokens.colors.surfaces.content,
                    None,
                    &contour(gap / 2.0),
                );
                ctx.scene.stroke(
                    &vello::kurbo::Stroke::new(FOCUS_RING_WIDTH),
                    ctx.transform,
                    ring,
                    None,
                    &contour(gap + FOCUS_RING_WIDTH / 2.0),
                );
                return hit;
            }
            ctx.scene.stroke(
                &vello::kurbo::Stroke::new(FOCUS_RING_WIDTH),
                ctx.transform,
                ring,
                None,
                &outline,
            );
            // Your colour on a fill of your colour (a primary face, an "on"
            // toggle) would only make the face look larger: a line of the
            // ground both are made to stand out from parts the two.
            if fill.components[3] > 0.0
                && tilo_ui_base::a11y::contrast_ratio(ring, fill)
                    < tilo_ui_base::tokens::colors::NON_TEXT_MIN_CONTRAST
            {
                let gap = f64::from(theme.tokens.metrics.chrome_rule_px);
                let inset = FOCUS_RING_WIDTH - 0.5 + gap / 2.0;
                ctx.scene.stroke(
                    &vello::kurbo::Stroke::new(gap),
                    ctx.transform,
                    theme.tokens.colors.surfaces.content,
                    None,
                    &RoundedRect::from_rect(face_rect.inset(-inset), (radius - inset).max(0.0)),
                );
            }
        } else if let Some(edge) = edge {
            ctx.scene.stroke(
                &vello::kurbo::Stroke::new(REST_BORDER_WIDTH),
                ctx.transform,
                edge,
                None,
                &outline,
            );
        }
        hit
    }
}

/// An immediate-mode button: the [`Button`] look for a canvas host that owns
/// its own hit-testing. Built fluently:
/// `ButtonFace::new(rect, "Save").role(ButtonRole::Primary).hovered(hit)`.
///
/// Size the rect from the face itself, so rect and glyphs agree at every
/// scale: [`ButtonFace::height`] for the height,
/// [`ButtonFace::intrinsic_width`] for the width, and hit-test with
/// [`ButtonFace::hit_rect`] (never smaller than the minimum pointer target).
pub struct ButtonFace<'a> {
    rect: Rect,
    label: &'a str,
    tone: Option<Tone>,
    icon: Option<tilo_ui_base::icons::Icon>,
    role: ButtonRole,
    confirms: bool,
    on: bool,
    interact: Interaction,
    hover_level: f32,
    control_size: ControlSize,
    shortcut: Option<tilo_ui_base::platform::Shortcut>,
    detail: Option<&'a str>,
    accessible_name: Option<&'a str>,
}

impl<'a> ButtonFace<'a> {
    pub fn new(rect: Rect, label: &'a str) -> Self {
        Self {
            rect,
            label,
            tone: None,
            icon: None,
            role: ButtonRole::Secondary,
            confirms: false,
            on: false,
            interact: Interaction::default(),
            hover_level: 1.0,
            control_size: ControlSize::Regular,
            shortcut: None,
            detail: None,
            accessible_name: None,
        }
    }
    /// An icon-only face; `name` is its accessible name.
    pub fn icon_only(rect: Rect, icon: tilo_ui_base::icons::Icon, name: &'a str) -> Self {
        Self::new(rect, "")
            .icon(icon)
            .accessible_name(name)
            .role(ButtonRole::Plain)
    }
    #[must_use]
    pub fn role(mut self, role: ButtonRole) -> Self {
        self.role = role;
        self
    }
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = (tone != Tone::Neutral).then_some(tone);
        self
    }
    /// The confirmation step of a destructive action, the one place a
    /// destructive face is filled: the button that goes ahead with what
    /// cannot be undone, in the dialog's decision or at the control that
    /// asked.
    #[must_use]
    pub fn confirming(mut self) -> Self {
        self.confirms = true;
        self
    }
    #[must_use]
    pub fn icon(mut self, icon: tilo_ui_base::icons::Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    #[must_use]
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.control_size = size;
        self
    }
    #[must_use]
    pub fn shortcut_hint(mut self, shortcut: tilo_ui_base::platform::Shortcut) -> Self {
        self.shortcut = Some(shortcut);
        self
    }
    #[must_use]
    pub fn detail(mut self, detail: &'a str) -> Self {
        self.detail = Some(detail);
        self
    }
    #[must_use]
    pub fn toggled(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    #[must_use]
    pub fn hovered(mut self, v: bool) -> Self {
        self.interact.hovered = v;
        self.hover_level = 1.0;
        self
    }
    /// Ease a plain button's hover plate without fading the glyph, focus
    /// ring, selection or press. The host supplies the shared motion sample.
    #[must_use]
    pub fn plain_hover(mut self, level: f32) -> Self {
        self.interact.hovered = level > 0.0;
        self.hover_level = level.clamp(0.0, 1.0);
        self
    }
    #[must_use]
    pub fn pressed(mut self, v: bool) -> Self {
        self.interact.pressed = v;
        self
    }
    #[must_use]
    pub fn focused(mut self, v: bool) -> Self {
        self.interact.focused = v;
        self
    }
    #[must_use]
    pub fn disabled(mut self, v: bool) -> Self {
        self.interact.disabled = v;
        self
    }
    /// For callers that expose their own accessibility node for the region.
    #[must_use]
    pub fn accessible_name(mut self, name: &'a str) -> Self {
        self.accessible_name = Some(name);
        self
    }
    pub fn spoken_name(&self) -> &str {
        if self.label.is_empty() {
            self.accessible_name.unwrap_or("")
        } else {
            self.label
        }
    }

    pub fn colors(&self, theme: &Theme) -> FaceColors {
        resolve_face_colors(theme, self.role, self.confirms, self.interact)
    }
    pub fn height(size: ControlSize, theme: &Theme) -> f64 {
        FaceMetrics::of(size, theme).height
    }

    /// The side of the glyph inside a control of `size`, as the face draws it: what a layout
    /// beside a button's icon measures against.
    pub fn glyph(size: ControlSize, theme: &Theme) -> f64 {
        FaceMetrics::of(size, theme).icon
    }
    pub fn intrinsic_width(&self, text: &mut TextRenderer, theme: &Theme) -> f64 {
        let label = localized_label(self.label);
        let metrics = FaceMetrics::of_role(self.control_size, self.role, theme);
        FaceContent {
            additional_icons: &[],
            calendar_day: 0,
            clock_minute: None,
            icon: self.icon,
            image: None,
            faces: &[],
            follows_you: false,
            avatar: None,
            placeholder: false,
            tone: None,
            badge: None,
            label: &label,
            detail: self.detail,
            hint: self.shortcut.as_ref().map(shortcut_text),
            flush: false,
            filled_icon: false,
            menu: false,
        }
        .intrinsic_width(&metrics, text, metrics.height, false)
    }
    /// Where this face draws its icon: on a labelled face it leads the
    /// label, the two centred together. A host that paints its own mark in
    /// the icon's place (a colour swatch over the choice it names) puts it
    /// exactly here, so the two never stand side by side. Ignores a
    /// shortcut hint.
    pub fn icon_rect(&self, text: &mut TextRenderer, theme: &Theme) -> Option<Rect> {
        self.icon?;
        let metrics = FaceMetrics::of_role(self.control_size, self.role, theme);
        let rect = self.rect;
        let icon_px = metrics.icon.min(rect.height());
        let iy = rect.center().y - icon_px / 2.0;
        let label = localized_label(self.label);
        if label.is_empty() {
            let ix = rect.center().x - icon_px / 2.0;
            return Some(Rect::new(ix, iy, ix + icon_px, iy + icon_px));
        }
        let lead = icon_px + metrics.icon_gap;
        let spare = (rect.width() - 2.0 * metrics.pad_x - lead).max(1.0);
        let style = &metrics.label_style;
        let shown = text.elide_to_width_style(&label, f32_of_f64(spare + 0.5), style);
        let label_w = f64::from(text.measure_style(&shown, None, style).0);
        let start_x = if self.detail.is_some_and(|detail| !detail.is_empty()) {
            rect.x0 + metrics.pad_x
        } else {
            rect.center().x - (lead + label_w) / 2.0
        };
        Some(Rect::new(start_x, iy, start_x + icon_px, iy + icon_px))
    }
    pub fn hit_rect(&self, theme: &Theme) -> Rect {
        let target = f64::from(theme.tokens.metrics.min_pointer_target);
        let grow_x = ((target - self.rect.width()) / 2.0).max(0.0);
        let grow_y = ((target - self.rect.height()) / 2.0).max(0.0);
        self.rect.inflate(grow_x, grow_y)
    }
    pub fn contains(&self, theme: &Theme, point: Point) -> bool {
        let metrics = FaceMetrics::of_role(self.control_size, self.role, theme);
        match self.painter(&metrics, "").painted_shape(theme) {
            Some(shape) => tilo_ui_base::part_paint::hit_contains(&shape, point),
            None => self.hit_rect(theme).contains(point),
        }
    }

    fn painter<'b>(&'b self, metrics: &'b FaceMetrics, label: &'b str) -> FacePaint<'b> {
        FacePaint {
            opening: 0.,
            supports_hover: false,
            light_reveal: None,
            palette: None,
            rect: self.rect,
            role: self.role,
            field: false,
            composer_action: false,
            confirms: self.confirms,
            on: self.on,
            interact: self.interact,
            content: FaceContent {
                additional_icons: &[],
                calendar_day: 0,
                clock_minute: None,
                icon: self.icon,
                image: None,
                faces: &[],
                follows_you: false,
                avatar: None,
                placeholder: false,
                tone: self.tone,
                badge: None,
                label,
                detail: self.detail,
                hint: self.shortcut.as_ref().map(shortcut_text),
                flush: false,
                filled_icon: self.icon.is_some_and(|icon| {
                    icon.is_brand()
                        || icon == tilo_ui_base::icons::Icon::HeartFilled
                        || (self.on && fills_when_on(icon))
                }),
                menu: false,
            },
            metrics,
            moment: tilo_ui_base::part_paint::Moment::settled(container_states(
                self.interact,
                self.on,
            )),
        }
    }
}

/// Focus ring and rest border, stroked centred on the face outline like
/// every other control (checkbox, toggle, segmented strip).
pub const FOCUS_RING_WIDTH: f64 = 2.0;
pub const REST_BORDER_WIDTH: f64 = 1.0;

/// How far past a control's face its ink may reach under `theme`: the focus
/// ring, the ground-coloured line that parts it from a fill of your colour,
/// and their antialiasing. A 2 px mark stroked centred on a rect reaches no
/// further, so a region drawn as a part of its own pads its bounds by this.
#[must_use]
pub fn focus_ring_reach(theme: &Theme) -> f64 {
    FOCUS_RING_WIDTH + f64::from(theme.tokens.metrics.chrome_rule_px) + 0.5
}

/// Resolve a label key for painting, measuring or speaking. An empty key is
/// an icon-only face and stays empty: routed through the catalogue it would come
/// back as the pseudo-locale's `⟦⟧` markers — a visible bracket pair beside
/// the glyph, and a non-empty spoken name that hides the `accessible_name` /
/// tooltip fallback.
fn localized_label(key: &str) -> String {
    if key.is_empty() {
        String::new()
    } else {
        widget_text(key)
    }
}

impl Button {
    pub fn paint(
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
        face: &ButtonFace<'_>,
    ) {
        let label = localized_label(face.label);
        let metrics = FaceMetrics::of_role(face.control_size, face.role, theme);
        let mut painter = face.painter(&metrics, &label);
        if face.role == ButtonRole::Plain
            && face.interact.hovered
            && face.hover_level < 1.0
            && !face.on
            && !face.interact.pressed
            && !face.interact.disabled
        {
            let (fill, edge, ink) = painter.colors(theme);
            painter.palette = Some((fill.multiply_alpha(face.hover_level), edge, ink));
        }
        painter.paint(&mut PaintCtx::new(scene, transform, text_renderer, theme));
    }

    fn has_tile_motion(&self) -> bool {
        self.role == ButtonRole::Tile
            && self.icon.is_some_and(tilo_ui_base::icons::tile::has_motion)
    }

    // A stationary pointer can still be over a tile after an arrow
    // key moves the wave. A pointer move can leave the keyboard ring on.
    fn face_hovered(&self) -> bool {
        if self.has_tile_motion() && tilo_ui_base::focus_visible::navigating() {
            self.focus_visible()
        } else {
            self.is_hovered() && self.interaction.supports_hover()
        }
    }

    fn face_paint<'b>(
        &'b self,
        metrics: &'b FaceMetrics,
        label: &'b str,
        hint: Option<String>,
        moment: tilo_ui_base::part_paint::Moment,
    ) -> FacePaint<'b> {
        let interact = super::shown::interaction(Interaction {
            // A hover face is the pointer's answer, so a surface with none never paints one —
            // however the hover was recorded (a pointer replayed where a control was rebuilt).
            hovered: self.face_hovered(),
            pressed: self.shows_held(),
            focused: self.focus_visible(),
            disabled: !self.effectively_enabled(),
        });
        let on = self.is_toggled();
        // The pointer alone names the answer a press gives. Keyboard focus wears the ring, not the
        // fill: a filled choice reads as the suggested one, and the keyboard has not suggested it.
        let engaged = interact.hovered && !interact.disabled;
        let composer_action = self.composer_action
            && label.is_empty()
            && matches!(
                self.icon,
                Some(tilo_ui_base::icons::Icon::Send | tilo_ui_base::icons::Icon::Square)
            );
        // During a resize the allocation can shrink before the shell
        // switches layouts. Keep secondary icons inside the hit target.
        let mut additional_icons = self.additional_icons.as_ref();
        if !additional_icons.is_empty() {
            let side = metrics.icon.min(self.rect.height());
            let fit = tilo_ui_base::num::usize_of_f64(
                ((self.rect.width() - side) / (side + metrics.icon_gap))
                    .floor()
                    .max(0.),
            );
            additional_icons = additional_icons.get(..fit).unwrap_or(additional_icons);
        }
        FacePaint {
            opening: 0.,
            supports_hover: self.interaction.supports_hover(),
            light_reveal: self.light_reveal,
            palette: None,
            rect: self.rect,
            role: if self.primary_on_hover && engaged {
                ButtonRole::Primary
            } else {
                self.role
            },
            field: self.shows_choice,
            composer_action,
            confirms: false,
            on,
            interact,
            content: FaceContent {
                additional_icons,
                calendar_day: self.calendar_day,
                clock_minute: self.clock_minute,
                flush: self.flush_face(label),
                icon: self.icon,
                image: self.image.as_ref(),
                faces: self.shown_faces(),
                follows_you: self.face_follows_you,
                avatar: self.avatar.as_ref(),
                placeholder: self.placeholder,
                tone: self.content_tone,
                badge: self.badge.as_deref(),
                label,
                detail: self.detail.as_deref(),
                hint,
                filled_icon: self.icon.is_some_and(|icon| {
                    icon.is_brand()
                        || (composer_action && icon == tilo_ui_base::icons::Icon::Square)
                        || icon == tilo_ui_base::icons::Icon::HeartFilled
                        || (on && fills_when_on(icon))
                }),
                menu: self.opens_menu && self.role != ButtonRole::Bar,
            },
            metrics,
            moment,
        }
    }

    /// Whether the face stands flush on the button's own edges: a plain control's words have no
    /// padding of their own, and a control a row compacted stands as its one face's square — the
    /// square the row planned for it — rather than a padded pill wider than that square.
    fn flush_face(&self, label: &str) -> bool {
        self.role.flush() && (!label.is_empty() || self.compact_presentation.is_some())
    }

    /// The faces the button shows: one while a row short of width has it compact — the one who
    /// changed it newest, which the group names last — and the group itself otherwise.
    fn shown_faces(&self) -> &[Person] {
        if self.compact_presentation.is_some() {
            self.faces.last().map_or(&[], std::slice::from_ref)
        } else {
            &self.faces
        }
    }

    fn content(&self) -> (String, Option<String>) {
        (
            localized_label(&self.label),
            // Touch controls keep their space for the label. The declared
            // key still works, including on a phone with an attached keyboard.
            self.shortcut
                .as_ref()
                .filter(|_| !self.header_action && self.interaction.supports_hover())
                .map(shortcut_text),
        )
    }

    /// Intrinsic width of a single icon before the parent lays out its row.
    /// Labelled controls and groups need a text or presence measurement.
    #[must_use]
    pub fn icon_only_width(&self, theme: &Theme) -> Option<f64> {
        if self.icon.is_none()
            || !self.additional_icons.is_empty()
            || !self.label.is_empty()
            || !self.faces.is_empty()
            || self.fill_width
            || self.transport.is_some()
        {
            return None;
        }
        let metrics = FaceMetrics::of_role(self.control_size, self.role, theme);
        Some(self.target_height(self.scaled_metrics(metrics).height))
    }

    fn face_height(&self) -> f64 {
        let height = self
            .transport
            .map_or(self.metrics_now().height, |(_, side)| side);
        self.target_height(height)
    }

    fn target_height(&self, height: f64) -> f64 {
        // The theme already sizes every control for a finger under a coarse pointer
        // (`Theme::for_pointer`), the window bar's included; a transport face takes its side
        // from elsewhere, so it is held to the same target here.
        if self.interaction.supports_hover() {
            height
        } else {
            height.max(f64::from(self.interaction.minimum_target()))
        }
    }

    fn intrinsic_width(&self, text: &mut TextRenderer) -> f32 {
        if self.transport.is_some() {
            return f32_of_f64(self.face_height());
        }
        let (label, hint) = self.content();
        let metrics = self.metrics_now();
        f32_of_f64(
            FaceContent {
                additional_icons: &self.additional_icons,
                calendar_day: self.calendar_day,
                clock_minute: self.clock_minute,
                flush: self.flush_face(&label),
                icon: self.icon,
                image: None,
                faces: self.shown_faces(),
                follows_you: self.face_follows_you,
                avatar: self.avatar.as_ref(),
                placeholder: self.placeholder,
                tone: None,
                badge: None,
                label: &label,
                detail: self.detail.as_deref(),
                hint,
                filled_icon: false,
                menu: self.opens_menu && self.role != ButtonRole::Bar,
            }
            .intrinsic_width(&metrics, text, self.face_height(), self.shows_choice),
        )
    }

    pub fn hit_rect(&self) -> Rect {
        // A finger presses a square: the face may stand narrower than the target its press
        // needs (an action the bar wrote compact), so the rect it is pressed and reported
        // through is padded to the pointer's own, as a mouse's is. Bar controls stand a cluster
        // gap apart, so a padded target reaches at most into that gap.
        let rect = if self.interaction.supports_hover() {
            // A menu includes its disclosure control in its measured width.
            // Keep its reported target on the same rect that opens the menu,
            // including beside a scrolling strip or at the screen edge.
            if self.role.flush() && !self.label.is_empty() && !self.opens_menu {
                self.rect.inflate(self.metrics_now().pad_x, 0.0)
            } else {
                self.rect
            }
        } else {
            self.rect
        };
        self.interaction.minimum_target_rect(rect)
    }
}

impl Button {
    fn pin_measured_width(&self, taffy: &mut TaffyTree<()>, node: NodeId) -> bool {
        let Some(width) = self.measured_width.filter(|_| !self.fill_width) else {
            return false;
        };
        let Ok(style) = taffy.style(node) else {
            return false;
        };
        // A face never pins narrower than the target its style floors it at: the row that holds
        // it places its neighbours by that floor, never inside the face.
        let width = style
            .min_size
            .width
            .into_option()
            .map_or(width, |floor| width.max(floor));
        let width = Dimension::length(width);
        if style.size.width == width {
            return false;
        }
        let mut style = style.clone();
        style.size.width = width;
        taffy.set_style(node, style).is_ok()
    }

    /// Measure the count so [`Self::count_rect`] can place it. The count stands inside the
    /// face, so the face's own size is all it needs: the node's margins are its parent's
    /// and stay as the parent gave them.
    fn measure_count(&mut self, text: &mut TextRenderer) {
        let tile = self.role == ButtonRole::Tile;
        let plain = self.role == ButtonRole::Plain;
        let width = ((tile || plain) && self.count.is_some()).then(|| {
            let side = self.face_height();
            if tile {
                CountBadge::tile_count_width(side)
            } else {
                side
            }
        });
        let scale = self.current_scale();
        let Some(count) = self.count.as_mut() else {
            self.count_size = vello::kurbo::Size::ZERO;
            return;
        };
        // Keep the same type size as 9 becomes 10. On a crowded shelf
        // stop shrinking the digits before the art reaches its minimum.
        let scale = if tile {
            count.tile_scale(scale)
        } else if plain {
            // At desktop sizes let the line icon rise around a readable
            // counter. A dot already has its full size at rest.
            if matches!(count.content, crate::widget::BadgeContent::Count(_)) {
                scale.clamp(1.0, 1.2)
            } else {
                1.0
            }
        } else {
            scale
        };
        let metrics = self.count_base.clone().map(|badge| badge.scaled(scale));
        if (plain || tile)
            && count.metrics.is_some()
            && count.metrics == metrics
            && width.is_some_and(|room| self.count_size.width <= room)
        {
            // A new count clears its metrics. The same count can follow
            // the wave without reshaping its digits on every layout pass.
            return;
        }
        count.metrics = metrics;
        self.count_size = match width {
            Some(width) => count.size_on_tile(text, width),
            None => count.size(text),
        };
    }

    /// The face's height on the node, as the input asks for it now: a button made before the
    /// window told it a finger reaches it grows to the finger's target when it is laid out
    /// again, not only when its node is built anew.
    fn pin_face_height(&self, taffy: &mut TaffyTree<()>, node: NodeId) -> bool {
        let Ok(style) = taffy.style(node) else {
            return false;
        };
        let height = f32_of_f64(self.face_height());
        if style.size.height == Dimension::length(height) {
            return false;
        }
        let mut style = style.clone();
        style.size.height = Dimension::length(height);
        style.min_size = Size::from_lengths(height, height);
        taffy.set_style(node, style).is_ok()
    }
}

impl Widget for Button {
    tilo_ui_base::provides!(
        dyn tilo_ui_base::widget::controls::ActionControls,
        dyn tilo_ui_base::presence::capability::PublishesPresence,
    );

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        if self.interaction != environment {
            if !self.interaction.sizes_alike(environment) {
                self.measured_width = None;
                self.layout_dirty = true;
            }
            self.interaction = environment;
            if !environment.supports_hover() {
                self.pointer.rehover(&[]);
            }
            self.dirty = true;
        }
    }

    fn pending_activation(&self) -> Option<tilo_process_services::time::Instant> {
        self.activation_at
    }

    fn has_held_press(&self) -> bool {
        self.pointer.pressed().is_some() && self.is_hovered() && self.effectively_enabled()
    }

    fn set_visual_scale(&mut self, scale: f64) {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        if (scale - self.visual_scale).abs() > 1e-5 {
            self.visual_scale = scale;
            self.measured_width = None;
            self.layout_dirty = true;
            self.dirty = true;
        }
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let moving = self.resize.is_moving(tilo_ui_base::motion::frame_now());
        if moving {
            // The face's height follows the motion, so the frame that shows it lays the bar or
            // dock it stands in out again.
            self.layout_dirty = true;
            tilo_ui_base::widget::note_layout_moved();
        }
        let children = tilo_ui_base::widget::defaults::update(self.children_mut(), state, path);
        moving || children
    }

    fn needs_animation_frame(&self) -> bool {
        self.fade_from.is_some()
            || self.count_pulse.is_some()
            || self.count_exit.is_some()
            || self.resize.is_moving(tilo_ui_base::motion::frame_now())
            || tilo_ui_base::widget::defaults::needs_animation_frame(&|visit| {
                self.for_each_child(visit)
            })
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        self.observe_i18n_revision();
        if let Some(binding) = &mut self.enabled_binding
            && let tilo_ui_base::widget::binding::Pulled::Value(enabled) = binding.pull(state, path)
        {
            match &mut self.opening {
                Some((_, when_open)) => *when_open = enabled,
                None => self.set_enabled(enabled),
            }
        }
        self.follow_opening(tilo_process_services::time::unix_now_i64());
    }

    fn serve_deadline(&mut self, _now: tilo_process_services::time::Instant) -> bool {
        self.follow_opening(tilo_process_services::time::unix_now_i64())
    }

    /// While it waits to open, the next whole second, when the time left on its face changes.
    fn next_wake_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        let (at, _) = self.opening?;
        let now_ms = tilo_process_services::time::unix_now_ms_i64();
        let next = (now_ms / 1000)
            .saturating_add(1)
            .min(at)
            .saturating_mul(1000);
        let wait = u64::try_from(next.saturating_sub(now_ms).max(0)).ok()?;
        tilo_process_services::time::now()
            .checked_add(tilo_process_services::time::Duration::from_millis(wait))
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.observe_i18n_revision();
        self.measured_width = None;
        let metrics = FaceMetrics::of_role(self.control_size, self.role, theme);
        if let Some((control, side)) = &mut self.transport {
            *side = crate::widget::TransportFace::side(*control, theme);
        }
        if metrics != self.metrics {
            // A theme scale change re-shapes the label; the cached face must
            // not survive at the old metrics. (The live App rebuilds widgets
            // on a theme change; a host that only lays the tree out again
            // relies on this.)
            self.dirty = true;
            self.metrics = metrics;
        }
        // A size setting changed: the face starts where the size it left stood and springs to its
        // new one, so a bar or dock it belongs to grows in frames rather than in one jump.
        if let Some(from) = self.resize_from.take() {
            let from = FaceMetrics::of_role(from, self.role, theme);
            let ratio = (from.height / self.metrics.height.max(1.0)).clamp(0.4, 2.5);
            let now = tilo_ui_base::motion::frame_now();
            self.resize.snap(ratio);
            let timing = tilo_ui_base::motion::ControlChange::grow(theme.motion());
            self.resize.set(1.0, timing, now);
            self.dirty = true;
        }
        if self.count.is_some() {
            let badge = BadgeMetrics::of(theme);
            if self.count_base.as_ref() != Some(&badge) {
                self.count_base = Some(badge);
                self.dirty = true;
            }
        }
        let height = f32_of_f64(self.face_height());
        let style = Style {
            // An intrinsic button is as wide as its label while its parent has the room for it.
            // A parent too narrow to hold it gives the button width back down to its target, and
            // the painter elides the label rather than pushing the face past the row it stands in.
            flex_shrink: 1.0,
            min_size: Size::from_lengths(height, height),
            max_size: Size {
                width: Dimension::percent(1.0),
                height: Dimension::auto(),
            },
            size: Size {
                width: if self.fill_width {
                    Dimension::percent(1.0)
                } else {
                    Dimension::auto()
                },
                height: Dimension::length(height),
            },
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        known: Size<Option<f32>>,
        _available: Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> Size<f32> {
        let intrinsic = self.intrinsic_width(text);
        // A face laid out before its label's metrics are known measures nothing: the width is
        // asked for again on the next pass, rather than kept as none at all.
        if !self.fill_width && intrinsic > 0.0 {
            // Pinned onto the node after the pass, so a stretching parent
            // cannot widen an intrinsic button.
            self.measured_width = Some(intrinsic);
        }
        Size {
            width: known.width.unwrap_or(intrinsic),
            height: known
                .height
                .unwrap_or_else(|| f32_of_f64(self.face_height())),
        }
    }

    /// The face's height and, for an intrinsic button, the label's width: both follow from what
    /// the button shows, so the first solve has them.
    fn size_before_solve(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) {
        self.measure_count(text);
        self.pin_face_height(taffy, node);
        if self.fill_width {
            return;
        }
        if self.measured_width.is_none() {
            let intrinsic = self.intrinsic_width(text);
            // A label whose metrics are not read yet measures nothing: the width is asked for
            // again next pass, not kept as none.
            if intrinsic > 0.0 {
                self.measured_width = Some(intrinsic);
            }
        }
        self.pin_measured_width(taffy, node);
    }

    /// An intrinsic button's width is its measured content. Taffy only asks
    /// `measure` for an axis it cannot resolve, so the label is measured
    /// here as well and the width pinned when the solver has not done so.
    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) -> bool {
        self.measure_count(text);
        let tall = self.pin_face_height(taffy, node);
        if self.fill_width {
            return tall;
        }
        if self.measured_width.is_none() {
            let intrinsic = self.intrinsic_width(text);
            if intrinsic > 0.0 {
                self.measured_width = Some(intrinsic);
            }
        }
        self.pin_measured_width(taffy, node) | tall
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        // A button the solver places for the first time was measured as it stands: what it was
        // handed before (a label, a detail) is in that measure, and asks for no second solve.
        if !self.solver_placed {
            self.layout_dirty = false;
        }
        self.solver_placed = true;
        if self.face.resized(self.rect) {
            self.dirty = true;
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (out_scene, out_transform, text_renderer, theme, mut env) = ctx.parts();
        self.observe_i18n_revision();
        let current_state = (
            self.face_hovered(),
            self.shows_held(),
            self.focus_visible(),
            self.effectively_enabled(),
        );
        if current_state != self.last_state {
            self.dirty = true;
            self.last_state = current_state;
        }
        let key = theme_key(theme);
        let same_theme = self.last_theme == Some(key);
        if !same_theme {
            self.dirty = true;
            self.last_theme = Some(key);
        }
        let interact = super::shown::interaction(Interaction {
            // A hover face is the pointer's answer, so a surface with none never paints one —
            // however the hover was recorded (a pointer replayed where a control was rebuilt).
            hovered: self.face_hovered(),
            pressed: self.shows_held(),
            focused: self.focus_visible(),
            disabled: !self.effectively_enabled(),
        });
        let on = self.is_toggled();
        let now = tilo_ui_base::motion::frame_now();
        let mut visibility = 1.0;
        if let Some(exit) = &mut self.count_exit {
            self.dirty = true;
            exit.show(
                false,
                tilo_ui_base::motion::Appear::SPEC,
                theme.motion(),
                tilo_ui_base::motion::recent_input(now).unwrap_or_default(),
                now,
            );
            if theme.motion().reduced() || !exit.is_moving(now) {
                self.count_exit = None;
                self.count = None;
                self.count_size = vello::kurbo::Size::ZERO;
            } else {
                visibility = exit.progress(now);
            }
        }
        if std::mem::take(&mut self.count_arrived) && !theme.motion().reduced() {
            self.count_pulse
                .get_or_insert_with(Box::default)
                .pulse(theme.motion(), now);
        }
        if let Some(pulse) = &self.count_pulse {
            // Repaint the last settled frame before returning to the cache.
            self.dirty = true;
            if theme.motion().reduced() || !pulse.is_moving(now) {
                self.count_pulse = None;
            }
        }
        let states = container_states(interact, on);
        let previous = self.motion.target();
        let moving = self.fade_from.is_some();
        self.activation_at = None;
        let feedback_at = self.feedback_at.take().unwrap_or(now);
        if !same_theme || theme.motion().reduced() || theme.colors_are_forced() {
            self.motion = PartMotion::new(states);
        } else if previous != states {
            // Press, focus, disabled and selection feedback must be immediate.
            // Only ease the surface coming under the pointer or being released.
            // Tile art responds to keyboard focus too. Its focus ring
            // still paints immediately, independently of the moving layers.
            let before = if self.has_tile_motion() {
                previous.with(States::FOCUSED, interact.focused)
            } else {
                previous
            };
            let fade = !interact.pressed
                && !interact.disabled
                && !self.primary_on_hover
                && self.transport.is_none()
                && !theme.tokens.colors.palette.high_contrast
                && before
                    .with(States::HOVERED, interact.hovered)
                    .with(States::PRESSED, false)
                    == states;
            let inherit = if fade {
                Transition::Eased {
                    duration: theme.motion().fast().as_secs_f32(),
                    easing: Easing::EaseOut,
                }
            } else {
                Transition::None
            };
            let set = theme.painter(tilo_ui_base::tokens::SurfaceRole::Control);
            self.motion.go(
                states,
                (Some(set), Part::ButtonContainer),
                inherit,
                false,
                if fade { feedback_at } else { now },
            );
        }
        let moment = self.motion.at(now);
        if moment.settled {
            self.fade_from = None;
        } else if previous != states {
            self.fade_from = Some((self.shown_fill, self.shown_opening));
        }
        let separate = env.tile_counter.is_some()
            && self.role == ButtonRole::Tile
            && self.count_rect().is_some();
        if separate != self.counter_face.is_some() {
            self.counter_face = separate.then(Box::default);
            self.dirty = true;
        }
        // The disabled group alpha is painted into the face, so appending
        // it applies none: a second layer would dim a disabled face twice.
        if !self.dirty && !moving && moment.settled && !self.face.is_empty() {
            self.append_face(out_scene, out_transform, env.tile_counter);
            tilo_ui_base::widget::draw_over(
                self,
                &mut tilo_ui_base::draw::DrawCtx::new(
                    out_scene,
                    out_transform,
                    text_renderer,
                    theme,
                    env.clone(),
                ),
            );
            return;
        }
        let enabled = self.effectively_enabled();
        // The geometry is read from the theme handed in, so a host that
        // positions the button without a `build_layout` pass still gets the
        // theme's type; the scale it shows at now is its own (a dock item under
        // the pointer, a size setting it is moving to).
        let metrics =
            self.scaled_metrics(FaceMetrics::of_role(self.control_size, self.role, theme));
        if let Some((control, _)) = self.transport {
            let face = crate::widget::TransportFace::new(self.rect, control)
                .hovered(self.is_hovered())
                .pressed(self.shows_held())
                .focused(self.focus_visible())
                .disabled(!enabled);
            crate::widget::TransportFace::paint(
                self.face.repaint(self.rect),
                Affine::IDENTITY,
                theme,
                &face,
            );
            self.painted_hit = None;
            self.append_face(out_scene, out_transform, env.tile_counter);
            tilo_ui_base::widget::draw_over(
                self,
                &mut tilo_ui_base::draw::DrawCtx::new(
                    out_scene,
                    out_transform,
                    text_renderer,
                    theme,
                    env.clone(),
                ),
            );
            return;
        }
        // Returning from a detail page can restore a header action before
        // its row has refitted the label. Honour the square slot even on
        // that first paint, keeping the full name for measurement and speech.
        let (label, hint) = if self.header_action
            && self.icon.is_some()
            && self.rect.width() <= self.rect.height() + 0.5
        {
            (String::new(), None)
        } else {
            self.content()
        };
        // The app's primary action says its whole words: where the box it stands in holds them
        // but not the key hint beside them, the hint gives way rather than the words it stands
        // beside.
        let hint = hint.filter(|hint| {
            if !self.role.is_primary() {
                return true;
            }
            let flush = self.flush_face(&label);
            let pad = if flush { 0.0 } else { metrics.pad_x };
            let icon_px = metrics.icon.min(self.rect.height());
            let lead = if self.icon.is_some() {
                icon_px + metrics.icon_gap
            } else {
                0.0
            };
            let trail = if self.opens_menu && self.role != ButtonRole::Bar {
                metrics.icon_gap + icon_px
            } else {
                0.0
            };
            let spare = (self.rect.width() - 2.0 * pad - lead - trail).max(1.0);
            let label_w = f64::from(
                text_renderer
                    .measure_style(&label, None, &metrics.label_style)
                    .0,
            );
            let hint_w = f64::from(
                text_renderer
                    .measure_style(hint, None, &metrics.label_style)
                    .0,
            );
            label_w + metrics.hint_gap + hint_w <= spare + 1.5
        });
        let mut cached = std::mem::take(&mut self.face);
        let mut face = self.face_paint(&metrics, &label, hint, moment);
        let (target, edge, ink) = face.colors(theme);
        if self.has_tile_motion() && !theme.motion().reduced() && !interact.disabled {
            let end = f32::from(interact.hovered && !interact.pressed);
            face.opening = self.fade_from.map_or(end, |(_, start)| {
                start + (end - start) * moment.progress.clamp(0., 1.)
            });
        }
        let shown = self.fade_from.map_or(target, |(from, _)| {
            if moment.progress <= 0.0 {
                from
            } else {
                from.lerp_rect(target, moment.progress.min(1.0))
            }
        });
        face.palette = Some((shown, edge, ink));
        let hit = face.paint(&mut PaintCtx::new(
            cached.repaint(self.rect),
            Affine::IDENTITY,
            text_renderer,
            theme,
        ));
        self.shown_opening = face.opening;
        self.shown_fill = shown;
        self.face = cached;
        if let (Some(count), Some(rect)) = (&self.count, self.count_rect()) {
            let scale = self
                .count_pulse
                .as_ref()
                .map_or(1.0, |pulse| pulse.scale(now));
            let transform = Affine::scale_about(scale * (0.72 + 0.28 * visibility), rect.center());
            let scene = match &mut self.counter_face {
                Some(counter) => counter.repaint(self.rect),
                None => self.face.scene_mut(),
            };
            if visibility < 1.0 {
                scene.push_layer(
                    vello::peniko::Fill::NonZero,
                    vello::peniko::BlendMode::default(),
                    f32_of_f64(visibility),
                    Affine::IDENTITY,
                    &rect.inset(2.0),
                );
            }
            if self.role == ButtonRole::Tile {
                count.paint_tile(scene, transform, rect, text_renderer, theme);
            } else {
                count.paint(scene, transform, rect, text_renderer, theme);
            }
            if visibility < 1.0 {
                scene.pop_layer();
            }
        }
        self.painted_hit = hit.map(|hit| Affine::translate(-self.rect.origin().to_vec2()) * hit);
        self.append_face(out_scene, out_transform, env.tile_counter);
        tilo_ui_base::widget::draw_over(
            self,
            &mut tilo_ui_base::draw::DrawCtx::new(
                out_scene,
                out_transform,
                text_renderer,
                theme,
                env.clone(),
            ),
        );
    }

    fn needs_redraw(&self) -> bool {
        self.dirty
            || self.count_pulse.is_some()
            || self.count_exit.is_some()
            || self.fade_from.is_some()
            || self.resize.is_moving(tilo_ui_base::motion::frame_now())
            || self.i18n_revision != tilo_ui_base::i18n::I18nManager::revision()
            || (
                self.face_hovered(),
                self.shows_held(),
                self.focus_visible(),
                self.effectively_enabled(),
            ) != self.last_state
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
    }

    /// A missing rect keeps the first frame's `compute_layout` running so
    /// `apply_layout` can populate it; after that it stays clean (pure
    /// translation handled via the cache's append transform, no taffy
    /// involvement). Only a button the solver has *never* placed counts as
    /// missing: a button its parent gives no width is placed at zero size, and
    /// asking for that measure again every frame kept a still window
    /// recomposing. The rect is the laid-out one, not the paint cache's: a
    /// button that is not drawn (scrolled or panned out of view) has
    /// nothing new to measure.
    fn is_layout_dirty(&self) -> bool {
        (!self.solver_placed && self.rect == Rect::ZERO)
            || self.layout_dirty
            || self.i18n_revision != tilo_ui_base::i18n::I18nManager::revision()
    }

    fn layout_needs_measure(&self) -> bool {
        // A missing paint cache asks for drawing, not another intrinsic
        // measurement. Geometry is available as soon as layout is applied.
        // A button only its host places has no node for the solver to
        // measure: the host sizes it, however hidden or unplaced it is.
        self.solver_placed
            && (self.layout_dirty
                || self.i18n_revision != tilo_ui_base::i18n::I18nManager::revision())
    }

    /// The solver measured the face it asked for, whether or not this frame
    /// draws the control: a shut overflow API's button finds no `mark_drawn`.
    fn layout_measured(&mut self) {
        self.layout_dirty = false;
    }

    fn needs_idle_sync(&self) -> bool {
        self.i18n_revision != tilo_ui_base::i18n::I18nManager::revision()
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if !self.enabled {
            return;
        }
        // Its action is not the person's to run here: it looks it, and their press is still
        // answered, with why ([`ActionEmitter::press`]), never dropped unseen.
        let refused = !self.effectively_enabled();
        // A hover change is a repaint (`needs_redraw` compares the state), not consumed input: a
        // parent that stops at the first handled child must still deliver a move to the widget
        // the pointer actually went to.
        let look = (self.is_hovered(), self.shows_held());
        let face = [((), self.rect)];
        match self.pointer.handle(event, ctx, &self.id, &face) {
            Some(Act::Held(())) if !refused => {
                self.pressed_into_focus |= !self.is_focused;
                *ctx.focus_target = Some(ctx.node_id);
            }
            Some(Act::Click(())) if refused => {
                if let Some(action) = &mut self.action
                    && let Err(error) = action.press(())
                {
                    tracing::warn!(%error, button = %self.id, "action-bound control refused its arguments");
                }
            }
            Some(Act::Click(())) => self.activate(),
            _ => {}
        }
        if look != (self.is_hovered(), self.shows_held()) {
            self.feedback_at = Some(tilo_ui_base::motion::frame_now());
        }
    }

    fn name(&self) -> &'static str {
        "Button"
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn test_id(&self) -> Option<&str> {
        Some(self.id.as_str())
    }

    fn tooltip(&self) -> Option<std::borrow::Cow<'_, str>> {
        if self.header_action
            && let Some(key) = self.action_shortcut()
        {
            let title = self
                .tooltip
                .as_deref()
                .or(self.accessible_name.as_deref())
                .unwrap_or(&self.label);
            return Some(std::borrow::Cow::Owned(format!(
                "{} ({})",
                localized_label(title),
                shortcut_text(key)
            )));
        }
        // A tile can name an app and describe the specific window it
        // will open. Keep both when the destination changes under hover.
        if self.role == ButtonRole::Tile
            && let (Some(name), Some(detail)) = (&self.accessible_name, &self.description)
            && self.tooltip.as_ref() == Some(detail)
            && !name.is_empty()
            // A restore button already names its window. In that case
            // the title alone remains the most useful hint.
            && !name.contains(detail.as_str())
        {
            return Some(std::borrow::Cow::Owned(format!("{name}\n{detail}")));
        }
        self.tooltip.as_deref().map(std::borrow::Cow::Borrowed)
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn paint_bounds(&self) -> Rect {
        self.count_rect()
            .map_or(self.rect, |count| self.rect.union(count))
    }

    fn test_rects(&self) -> Vec<(String, Rect)> {
        let Some(count) = self.count_rect() else {
            return Vec::new();
        };
        let icon = self.metrics_now().icon.min(self.rect.height());
        vec![
            ("count".to_owned(), count),
            (
                "icon".to_owned(),
                Rect::from_center_size(self.rect.center(), (icon, icon)),
            ),
        ]
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        // The pointer says where the face was drawn; the press is the whole box layout gave the
        // button, so the corner of an inset face is still the button's to press.
        let shown = match &self.painted_hit {
            Some(hit) => {
                tilo_ui_base::part_paint::hit_contains(hit, point - self.rect.origin().to_vec2())
            }
            None => self.hit_rect().contains(point),
        };
        shown.then_some(winit::window::CursorIcon::Pointer)
    }

    fn is_focusable(&self) -> bool {
        true
    }
    fn is_default_keyboard_focus(&self) -> bool {
        self.default_focus
    }
    fn marks(&self) -> tilo_ui_base::widget::Marks {
        tilo_ui_base::widget::Marks::NONE
            .with(tilo_ui_base::widget::Marks::MAIN_ANSWER, self.main_answer)
    }
    fn set_focus(&mut self, focused: bool) {
        self.pressed_into_focus &= focused;
        self.is_focused = focused;
    }
    fn is_focused(&self) -> bool {
        self.is_focused
    }
    fn is_enabled(&self) -> bool {
        self.effectively_enabled()
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _root: &ModelPath,
    ) -> bool {
        use tilo_ui_base::a11y::Action;
        if !self.effectively_enabled() {
            return false;
        }
        match action {
            Action::Activate => {
                self.activate();
                true
            }
            _ => false,
        }
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        let label = localized_label(&self.label);
        let spoken = |text: &str| {
            let spoken = widget_text(text);
            (!spoken.is_empty()).then_some(spoken)
        };
        // The key the name was resolved from: the app's own copy when its
        // catalogue holds it.
        // A name its app states says what the visible label may not (the charge shows "61%"
        // and is announced with the charging too); an icon-only button has only that name,
        // falling back to its tooltip so the glyph is never silent.
        let (key, name) = if let Some(named) = self.accessible_name.as_deref().and_then(spoken) {
            (
                self.accessible_name.as_deref().unwrap_or_default(),
                Some(named),
            )
        } else if label.is_empty() {
            let key = self.tooltip.as_deref().unwrap_or_default();
            (key, spoken(key))
        } else {
            (self.label.as_str(), Some(label))
        };
        let interface = name.is_some() && tilo_ui_base::i18n::I18nManager::has_message(key);
        let role = if self.toggled.is_some() {
            Role::ToggleButton
        } else {
            Role::Button
        };
        let node = AccessNode::new(role)
            .with_semantic_key(&self.id)
            .with_icon(self.icon)
            .with_bounds(self.painted_hit.as_ref().map_or_else(
                || self.hit_rect(),
                |hit| {
                    self.interaction.minimum_target_rect(
                        vello::kurbo::Shape::bounding_box(hit) + self.rect.origin().to_vec2(),
                    )
                },
            ))
            .with_optional_name(name)
            .with_interface_name(interface)
            .with_state(AccessState {
                focusable: self.is_focusable(),
                focused: self.is_focused(),
                disabled: !self.is_enabled(),
                checked: self.toggled,
                ..Default::default()
            });
        // Why it cannot be pressed now, if it says: read beside its name, never instead of it.
        // A fact at the trailing edge is such a word too: the label names the choice, the fact
        // says what it stands for.
        let description = self
            .description
            .as_deref()
            .map(|why| widget_text(why))
            .filter(|why| !why.trim().is_empty())
            .or_else(|| {
                self.detail
                    .clone()
                    .filter(|detail| !detail.trim().is_empty())
            });
        let node = match description {
            Some(why) => node.with_description(why),
            None => node,
        };
        Some(match self.live {
            Some(politeness) => node.with_live(politeness),
            None => node,
        })
    }
}

impl tilo_ui_base::presence::capability::PublishesPresence for Button {
    fn presence_key(&self) -> Option<PresenceKey> {
        PresenceKey::widget(&self.presence_path)
    }
}

impl tilo_ui_base::widget::controls::ActionControls for Button {
    tilo_ui_base::optional_emitter_controls!(ownership);
    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        if let Some(action) = &self.action {
            return vec![action.metadata(self.id.clone())];
        }
        self.names
            .clone()
            .map(|address| {
                vec![tilo_ui_base::widget::ControlBindingMetadata {
                    control_id: self.id.clone(),
                    kind: tilo_ui_base::widget::ControlBindingKind::Action(address),
                }]
            })
            .unwrap_or_default()
    }
    fn has_action_control_bindings(&self) -> bool {
        self.action.is_some()
    }
    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        if let Some(action) = &mut self.action {
            let before = action.is_available();
            action.refresh_availability(allowed);
            if before != action.is_available() {
                self.dirty = true;
            }
        }
    }
}

impl Button {
    fn activate(&mut self) {
        if let Some(action) = &mut self.action {
            if let Err(error) = action.emit(()) {
                tracing::warn!(%error, button = %self.id, "action-bound control refused its arguments");
                return;
            }
        } else if let Some(cb) = &mut self.on_click {
            cb();
        } else {
            self.unanswered_press();
            return;
        }
        self.activation_at = Some(tilo_ui_base::motion::frame_now());
        self.dirty = true;
    }

    fn unanswered_press(&self) {
        // A button nothing is bound to and nothing answers runs nothing: it says so with the
        // label the person read on it, so the window refuses the press at it instead of taking
        // the press and answering nothing.
        tilo_ui_base::widget::controls::note_unanswered_press(
            &self.id,
            "press",
            &self.label,
            self.hit_rect(),
        );
    }
}

/// A button's role, metrics and hit area, and a face's rectangle, for a test
/// outside this crate.
#[cfg(any(test, feature = "test-support"))]
impl Button {
    /// The role the button was built as.
    pub fn role_for_tests(&self) -> ButtonRole {
        self.role
    }

    /// Sizes a button's face from a control size as the stock metrics would.
    pub fn set_stock_metrics_for_tests(&mut self, size: ControlSize, theme: &Theme) {
        self.metrics = FaceMetrics::of(size, theme);
    }

    /// The area a pointer presses the button in.
    pub fn hit_rect_for_tests(&self) -> Rect {
        self.hit_rect()
    }

    /// The face a draw would have left, so a test meets a drawn button without painting one.
    pub fn set_painted_hit_for_tests(&mut self, hit: vello::kurbo::BezPath) {
        self.painted_hit = Some(hit);
    }
}

#[cfg(any(test, feature = "test-support"))]
impl ButtonFace<'_> {
    /// The rectangle the face paints into.
    pub fn rect_for_tests(&self) -> Rect {
        self.rect
    }
}
#[cfg(test)]
mod tests;

mod component;
pub use component::ButtonProps;
