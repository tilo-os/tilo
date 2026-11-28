//! Transient notices.
use crate::time::Duration;
use tilo_ui_base::num::f32_of_f64;
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, RoundedRect};
use vello::peniko::{BlendMode, Fill};

use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_controls::widget::ButtonRole;
use tilo_ui_controls::{widget::Button, widget::ButtonFace, widget::ControlSize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToastKind {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

/// Whether a transient shown at `shown` for `ttl` has expired. Under the
/// capture clock (`--shots`) nothing expires, so a scenario that stages a
/// toast keeps it in frame.
#[must_use]
pub fn transient_expired(shown: crate::time::Instant, ttl: Duration) -> bool {
    !crate::time::wall_frozen() && crate::time::now().saturating_duration_since(shown) > ttl
}

pub const NOTICE_LIFETIME: Duration = Duration::from_secs(4);

/// How long a notice with a button ("Undo") stays: long enough to read it and reach the button.
pub const ACTION_NOTICE_LIFETIME: Duration = Duration::from_secs(6);

/// A message an app shows over its content for a while. It is one of two
/// kinds:
///
/// - plain information (a confirmation, a status, a failure, [`Self::show`])
///   stops reporting once it has been up for [`NOTICE_LIFETIME`], so a
///   message nobody takes down still leaves; showing one again starts its
///   time over;
/// - progress (work under way, "Opening book.epub",
///   [`Self::show_progress`]) stays while the app reports the work as still
///   running ([`Self::keep_while`]) and leaves once it no longer does, or a
///   [`NOTICE_LIFETIME`] after it last did, so no stale progress stays.
///
/// The message shows in the window's bar ([`Self::publish`], on every sync):
/// the app asks to be woken at [`Self::deadline`] and, there, renews
/// progress and calls [`Self::expire`]. A message that needs the person to
/// act before it goes is not a transient one.
#[derive(Debug)]
pub struct Transient<T> {
    current: Option<Shown<T>>,
    shown: u64,
    published: std::cell::RefCell<Option<(u64, crate::window_toolbar::ToolbarNotice)>>,
}

#[derive(Clone, Debug)]
struct Shown<T> {
    value: T,
    since: crate::time::Instant,
    lifetime: Duration,
    progress: bool,
    number: u64,
}

impl<T> Default for Transient<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// A copy keeps the message but not the bar's notice: the original took it
/// up and takes it down.
impl<T: Clone> Clone for Transient<T> {
    fn clone(&self) -> Self {
        Self {
            current: self.current.clone(),
            shown: self.shown,
            published: std::cell::RefCell::new(None),
        }
    }
}

impl<T> Drop for Transient<T> {
    fn drop(&mut self) {
        if let Some((_, notice)) = self.published.get_mut().take() {
            crate::window_toolbar::withdraw(&notice);
        }
    }
}

impl<T> Transient<T> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            current: None,
            shown: 0,
            published: std::cell::RefCell::new(None),
        }
    }

    pub fn publish(&self, notice: impl FnOnce(&T) -> crate::window_toolbar::ToolbarNotice) {
        let want = self
            .current
            .as_ref()
            .filter(|_| self.get().is_some())
            .map(|shown| (shown.number, notice(&shown.value)));
        let mut published = self.published.borrow_mut();
        if *published == want {
            return;
        }
        if let Some((_, gone)) = published.take() {
            crate::window_toolbar::withdraw(&gone);
        }
        if let Some((number, notice)) = want {
            crate::window_toolbar::notify(Some(notice.clone()));
            *published = Some((number, notice));
        }
    }

    #[must_use]
    pub fn showing(value: T) -> Self {
        let mut transient = Self::new();
        transient.show(value);
        transient
    }

    #[must_use]
    pub fn showing_progress(value: T) -> Self {
        let mut transient = Self::new();
        transient.show_progress(value);
        transient
    }

    pub fn show(&mut self, value: T) {
        self.put(value, NOTICE_LIFETIME, false);
    }

    /// Show `value` for `lifetime` rather than [`NOTICE_LIFETIME`]: a notice with a button stays
    /// [`ACTION_NOTICE_LIFETIME`].
    pub fn show_for(&mut self, value: T, lifetime: Duration) {
        self.put(value, lifetime, false);
    }

    pub fn show_progress(&mut self, value: T) {
        self.put(value, NOTICE_LIFETIME, true);
    }

    fn put(&mut self, value: T, lifetime: Duration, progress: bool) {
        self.shown = self.shown.wrapping_add(1);
        self.current = Some(Shown {
            value,
            since: crate::time::now(),
            lifetime,
            progress,
            number: self.shown,
        });
    }

    /// Report whether the work a progress message follows is still running,
    /// on every sync: while it is the message stays, once it is not the
    /// message goes. Plain information keeps its own time. Whether a
    /// message went.
    pub fn keep_while(&mut self, busy: bool) -> bool {
        let Some(shown) = self.current.as_mut().filter(|shown| shown.progress) else {
            return false;
        };
        if busy {
            shown.since = crate::time::now();
            return false;
        }
        self.dismiss()
    }

    #[must_use]
    pub fn is_progress(&self) -> bool {
        self.get().is_some() && self.current.as_ref().is_some_and(|shown| shown.progress)
    }

    pub fn dismiss(&mut self) -> bool {
        self.current.take().is_some()
    }

    #[must_use]
    pub fn get(&self) -> Option<&T> {
        self.current
            .as_ref()
            .filter(|shown| !transient_expired(shown.since, shown.lifetime))
            .map(|shown| &shown.value)
    }

    #[must_use]
    pub fn as_deref(&self) -> Option<&T::Target>
    where
        T: std::ops::Deref,
    {
        self.get().map(std::ops::Deref::deref)
    }

    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.get().is_some()
    }

    #[must_use]
    pub fn since(&self) -> Option<crate::time::Instant> {
        self.span().map(|(since, _)| since)
    }

    /// When the message showing came up and when it leaves.
    #[must_use]
    pub fn span(&self) -> Option<(crate::time::Instant, crate::time::Instant)> {
        self.get()?;
        let shown = self.current.as_ref()?;
        Some((shown.since, shown.since + shown.lifetime))
    }

    pub fn expire(&mut self) -> bool {
        self.current.is_some() && self.get().is_none() && self.dismiss()
    }

    /// When the message leaves (progress: when it must next be renewed),
    /// for a widget's `next_wake_deadline`. It stays due while the window's
    /// bar still shows the message, so the frame that takes it down runs at
    /// that time without further input; once a sync has [published](Self::publish)
    /// its leaving there is none, so the widget is not woken over and over.
    /// Under the capture clock nothing leaves.
    #[must_use]
    pub fn deadline(&self) -> Option<crate::time::Instant> {
        if crate::time::wall_frozen() {
            return None;
        }
        let shown = self.current.as_ref()?;
        let in_the_bar = self
            .published
            .borrow()
            .as_ref()
            .is_some_and(|(number, _)| *number == shown.number);
        (self.get().is_some() || in_the_bar).then(|| shown.since + shown.lifetime)
    }
}

/// The one transient message an app shows in its window's bar: a
/// confirmation, something under way, or a failure. The app shows it and
/// [publishes](Self::publish) it on every sync; the notice keeps its own
/// lifetime ([`Transient`]), and the bar announces it.
#[derive(Clone, Debug, Default)]
pub struct Notice {
    current: Transient<(String, ToastKind)>,
}

impl Notice {
    pub fn show(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.current.show((text.into(), kind));
    }

    pub fn show_progress(&mut self, text: impl Into<String>) {
        self.current.show_progress((text.into(), ToastKind::Info));
    }

    pub fn keep_while(&mut self, busy: bool) -> bool {
        self.current.keep_while(busy)
    }

    pub fn dismiss(&mut self) -> bool {
        self.current.dismiss()
    }

    pub fn get(&self) -> Option<(&str, ToastKind)> {
        self.current
            .get()
            .map(|(text, kind)| (text.as_str(), *kind))
    }

    pub fn is_shown(&self) -> bool {
        self.current.is_shown()
    }

    pub fn expire(&mut self) -> bool {
        self.current.expire()
    }

    pub fn deadline(&self) -> Option<crate::time::Instant> {
        self.current.deadline()
    }

    pub fn publish(&self) {
        self.current
            .publish(|(text, kind)| crate::window_toolbar::ToolbarNotice::new(text.clone(), *kind));
    }
}

/// How long a transient card has been up for someone to read, which is
/// what its lifetime counts against. The clock runs only while the card is
/// on screen and nobody holds it (the pointer on it, keyboard focus in it):
/// a card that never fit on screen, or one being read, never runs out under
/// the reader. The shell's notification banners keep it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dwell {
    spent: Duration,
    since: Option<crate::time::Instant>,
    first_shown: Option<crate::time::Instant>,
}

impl Dwell {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            spent: Duration::ZERO,
            since: None,
            first_shown: None,
        }
    }

    #[must_use]
    pub fn spent(&self, now: crate::time::Instant) -> Duration {
        self.since.map_or(self.spent, |since| {
            self.spent
                .saturating_add(now.saturating_duration_since(since))
        })
    }

    #[must_use]
    pub fn left(&self, lifetime: Duration, now: crate::time::Instant) -> Duration {
        lifetime.saturating_sub(self.spent(now))
    }

    #[must_use]
    pub fn is_over(&self, lifetime: Duration, now: crate::time::Instant) -> bool {
        self.left(lifetime, now).is_zero()
    }

    pub fn present(&mut self, now: crate::time::Instant, on_screen: bool, held: bool) {
        if on_screen {
            self.first_shown.get_or_insert(now);
        }
        match (on_screen && !held, self.since) {
            (true, None) => self.since = Some(now),
            (false, Some(_)) => {
                self.spent = self.spent(now);
                self.since = None;
            }
            _ => {}
        }
    }

    pub fn spend(&mut self, elapsed: Duration) {
        self.spent = self.spent.saturating_add(elapsed);
    }

    /// Leave at least `floor` of a `lifetime` at `now`: a card the person
    /// just let go of gets a moment before it starts to leave, instead of
    /// fading the instant the pointer moves off it.
    pub fn grant(&mut self, lifetime: Duration, now: crate::time::Instant, floor: Duration) {
        let cap = lifetime.saturating_sub(floor);
        if self.spent(now) > cap {
            self.spent = cap;
            if self.since.is_some() {
                self.since = Some(now);
            }
        }
    }

    #[must_use]
    pub fn ends_at(&self, lifetime: Duration) -> Option<crate::time::Instant> {
        let since = self.since?;
        since.checked_add(lifetime.saturating_sub(self.spent))
    }

    #[must_use]
    pub fn first_shown(&self) -> Option<crate::time::Instant> {
        self.first_shown
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.since.is_some()
    }
}

pub(crate) fn kind_icon(kind: ToastKind) -> tilo_ui_base::icons::Icon {
    match kind {
        ToastKind::Info => crate::widget::BannerKind::Info,
        ToastKind::Success => crate::widget::BannerKind::Success,
        ToastKind::Warning => crate::widget::BannerKind::Warning,
        ToastKind::Error => crate::widget::BannerKind::Error,
    }
    .default_icon()
}

pub(crate) fn kind_color(kind: ToastKind, theme: &Theme) -> vello::peniko::Color {
    match kind {
        ToastKind::Info => theme.tokens.colors.semantic.info,
        ToastKind::Success => theme.tokens.colors.semantic.success,
        ToastKind::Warning => theme.tokens.colors.semantic.warning,
        ToastKind::Error => theme.tokens.colors.semantic.danger,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SenderMark<'a> {
    pub image: Option<&'a tilo_ui_base::icons::AppImage>,
    /// The glyph painted when there is no artwork, or it cannot be decoded.
    pub icon: Option<tilo_ui_base::icons::Icon>,
}

impl<'a> SenderMark<'a> {
    #[must_use]
    pub const fn new(
        image: Option<&'a tilo_ui_base::icons::AppImage>,
        icon: Option<tilo_ui_base::icons::Icon>,
    ) -> Self {
        Self { image, icon }
    }
}

/// The notice a host shows over everything for a while, not in a window's bar: the shell's
/// "Link copied", or "Notes closed" with its Undo after the window went. A small pill near the
/// bottom of [`Self::place`]'s area; a press of a button, by pointer or assistive technology,
/// hands its action's id to the host, which carries it out.
#[tilo_ui_base::component::not_a_component(framework, "the host's notice drawn over its windows")]
pub struct NoticeLayer {
    notice: std::rc::Rc<std::cell::RefCell<Transient<crate::window_toolbar::ToolbarNotice>>>,
    rect: Rect,
    reduce_motion: bool,
    /// Where each button was last drawn.
    buttons: Vec<Rect>,
    /// The button the pointer is over, and whether a press began on it.
    hovered: Option<usize>,
    pressed: bool,
    on_press: Box<dyn Fn(&str)>,
    drawn: std::cell::Cell<Option<(Option<crate::time::Instant>, Option<usize>, bool)>>,
    /// The notice the last update found up, by when it came up: one posted from outside the
    /// layer's app (the shell's close) is what it declares from then on.
    taken: Option<crate::time::Instant>,
}

impl NoticeLayer {
    pub fn new(
        notice: std::rc::Rc<std::cell::RefCell<Transient<crate::window_toolbar::ToolbarNotice>>>,
        on_press: impl Fn(&str) + 'static,
    ) -> Self {
        Self {
            notice,
            rect: Rect::ZERO,
            reduce_motion: false,
            buttons: Vec::new(),
            hovered: None,
            pressed: false,
            on_press: Box::new(on_press),
            drawn: std::cell::Cell::new(None),
            taken: None,
        }
    }

    /// Show the pill within `area`, such as the display the person works on.
    pub fn place(&mut self, area: Rect) {
        self.rect = area;
    }

    fn motion(&self) -> tilo_ui_base::tokens::EffectiveMotion {
        tilo_ui_base::tokens::EffectiveMotion::new(
            tilo_ui_base::tokens::Motion::default(),
            self.reduce_motion,
        )
    }

    fn button_at(&self, at: Point) -> Option<usize> {
        self.notice.borrow().get()?;
        self.buttons.iter().position(|button| button.contains(at))
    }

    /// The pointer moved to `at` (logical, in the surface the layer draws on), or left it.
    pub fn pointer_at(&mut self, at: Option<Point>) {
        self.hovered = at.and_then(|at| self.button_at(at));
        if self.hovered.is_none() {
            self.pressed = false;
        }
    }

    /// The primary button went down (`down`) or up at `at`. Whether a button of the pill takes
    /// it: a press that begins on one is its own, and its release there presses it.
    pub fn press(&mut self, at: Point, down: bool) -> bool {
        let on = self.button_at(at);
        if down {
            self.pressed = on.is_some();
            return self.pressed;
        }
        let pressed = std::mem::take(&mut self.pressed);
        if pressed && let Some(index) = on {
            self.press_action(|actions| actions.get(index));
        }
        pressed
    }

    /// Hand the action `pick` chooses of the notice up to the host. Whether there was one.
    fn press_action(
        &self,
        pick: impl FnOnce(
            &[crate::window_toolbar::ToolbarAction],
        ) -> Option<&crate::window_toolbar::ToolbarAction>,
    ) -> bool {
        let id = {
            let notice = self.notice.borrow();
            notice
                .get()
                .and_then(|shown| pick(&shown.actions))
                .map(|action| action.id.clone())
        };
        id.inspect(|id| (self.on_press)(id)).is_some()
    }

    fn paint(
        &self,
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
        notice: &crate::window_toolbar::ToolbarNotice,
        alpha: f32,
    ) -> Vec<Rect> {
        let viewport = self.rect;
        if alpha <= 0.0 || notice.text.is_empty() {
            return Vec::new();
        }
        let style = theme
            .text(TextRole::Label)
            .with_weight(tilo_ui_base::text_render::TextWeight::Medium);
        let inset = f64::from(theme.tokens.spacing.s8);
        let pad_x = f64::from(theme.tokens.spacing.s4);
        let pad_y = f64::from(theme.tokens.spacing.s2);
        let icon = f64::from(theme.tokens.metrics.icon_sm);
        let gap = f64::from(theme.tokens.spacing.s2);
        // A button stands in the pill's end, as far from its edges as from its top and bottom.
        let button_inset = f64::from(theme.tokens.spacing.s1);
        let face = |at: Rect, name| {
            ButtonFace::new(at, name)
                .role(ButtonRole::Primary)
                .control_size(ControlSize::Small)
        };
        let widths: Vec<f64> = notice
            .actions
            .iter()
            .map(|action| face(Rect::ZERO, &action.name).intrinsic_width(text_renderer, theme))
            .collect();
        let button_height = if widths.is_empty() {
            0.0
        } else {
            ButtonFace::height(ControlSize::Small, theme)
        };
        let trailing = pad_x + widths.iter().map(|width| width + button_inset).sum::<f64>();
        let max_text = (viewport.width() - 2.0 * inset - pad_x - trailing - icon - gap).max(0.0);
        let (text_width, text_height) = text_renderer.measure_style(&notice.text, None, &style);
        let text_width = f64::from(text_width).min(max_text);
        let text_height = f64::from(text_height);
        let height = (text_height.max(icon) + 2.0 * pad_y).max(button_height + 2.0 * button_inset);
        let width = (pad_x + icon + gap + text_width + trailing)
            .min((viewport.width() - 2.0 * inset).max(0.0));
        let center = viewport.center().x;
        let bottom = viewport.y1 - inset;
        let rect = Rect::new(
            center - width / 2.0,
            bottom - height,
            center + width / 2.0,
            bottom,
        );
        let radius = rect.height() / 2.0;
        let faded = alpha < 0.999;
        if faded {
            scene.push_layer(
                Fill::NonZero,
                BlendMode::default(),
                alpha,
                transform,
                &tilo_ui_controls::widget::floating_surface::painted_bounds(rect, theme),
            );
        }
        tilo_ui_base::surface::shadow(
            scene,
            transform,
            rect,
            radius,
            &theme.tokens.elevation.floating,
        );
        let colors = &theme.tokens.colors;
        scene.fill(
            Fill::NonZero,
            transform,
            colors.surfaces.overlay,
            None,
            &RoundedRect::from_rect(rect, radius),
        );
        tilo_ui_base::surface::floating_edge(scene, transform, rect, radius, theme);
        let center_y = rect.center().y;
        let x0 = rect.x0 + pad_x;
        tilo_ui_base::icons::draw_icon(
            scene,
            transform,
            Rect::from_center_size(Point::new(x0 + icon / 2.0, center_y), (icon, icon)),
            kind_icon(notice.kind),
            kind_color(notice.kind, theme),
            tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
        );
        let origin = Point::new(x0 + icon + gap, center_y - text_height / 2.0);
        text_renderer.draw_style(
            scene,
            &notice.text,
            colors.on_surface(colors.surfaces.overlay).ink,
            transform.pre_translate(origin.to_vec2()),
            Some(f32_of_f64(max_text)),
            &style,
        );
        let mut x1 =
            rect.x1 - button_inset - (radius - button_height / 2.0 - button_inset).max(0.0);
        let mut buttons = vec![Rect::ZERO; widths.len()];
        for (index, (action, width)) in notice.actions.iter().zip(widths).enumerate().rev() {
            let at = Rect::new(
                x1 - width,
                center_y - button_height / 2.0,
                x1,
                center_y + button_height / 2.0,
            );
            let hovered = self.hovered == Some(index);
            let face = face(at, &action.name)
                .hovered(hovered)
                .pressed(self.pressed && hovered);
            Button::paint(scene, transform, text_renderer, theme, &face);
            buttons[index] = at;
            x1 = at.x0 - button_inset;
        }
        if faded {
            scene.pop_layer();
        }
        buttons
    }
}

impl tilo_ui_base::widget::Widget for NoticeLayer {
    fn name(&self) -> &'static str {
        "Notice"
    }

    /// A notice came up or went: what the layer says (its text, its buttons) changed.
    fn update(
        &mut self,
        _state: &tilo_ui_base::widget::AppModel,
        _path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let up = {
            let notice = self.notice.borrow();
            notice.get().and(notice.since())
        };
        std::mem::replace(&mut self.taken, up) != up
    }

    fn build_layout(
        &mut self,
        tree: &mut taffy::TaffyTree<()>,
        _theme: &Theme,
        map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn tilo_ui_base::widget::Widget>,
    ) -> taffy::NodeId {
        use tilo_ui_base::widget::TaffyTreeExt as _;
        let style = taffy::Style {
            position: taffy::Position::Absolute,
            inset: taffy::Rect {
                left: taffy::LengthPercentageAuto::length(0.0),
                top: taffy::LengthPercentageAuto::length(0.0),
                right: taffy::LengthPercentageAuto::auto(),
                bottom: taffy::LengthPercentageAuto::auto(),
            },
            size: taffy::Size {
                width: taffy::Dimension::percent(1.0),
                height: taffy::Dimension::percent(1.0),
            },
            ..Default::default()
        };
        tree.widget_leaf(style, map, self)
    }

    tilo_ui_base::rect_geometry!();

    /// The layer covers the surface whatever it says: once laid out it has nothing to measure.
    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.reduce_motion = theme.reduce_motion;
        let now = crate::time::now();
        let shown = {
            let notice = self.notice.borrow();
            notice.get().cloned().zip(notice.span())
        };
        self.buttons = shown.map_or_else(Vec::new, |(notice, span)| {
            let alpha = tilo_ui_base::motion::Transient::opacity(
                tilo_ui_base::motion::Transient::CONFIRMATION,
                span,
                now,
                self.motion(),
            );
            self.paint(scene, transform, text, theme, &notice, alpha)
        });
        self.drawn.set(Some((
            self.notice.borrow().since(),
            self.hovered,
            self.pressed,
        )));
    }

    fn needs_redraw(&self) -> bool {
        self.drawn.get() != Some((self.notice.borrow().since(), self.hovered, self.pressed))
    }

    /// A toast the frame left out (scrolled out of its view) shows nothing that could be stale:
    /// it rests as it stands, and is drawn whole once it comes back into view.
    fn mark_drawn(&mut self) {
        self.drawn.set(Some((
            self.notice.borrow().since(),
            self.hovered,
            self.pressed,
        )));
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
    }

    fn needs_animation_frame(&self) -> bool {
        let span = self.notice.borrow().span();
        span.is_some_and(|span| {
            tilo_ui_base::motion::Transient::is_moving(
                tilo_ui_base::motion::Transient::CONFIRMATION,
                span,
                crate::time::now(),
                self.motion(),
            )
        })
    }

    /// The fade's start, or the moment the notice goes.
    fn next_wake_deadline(&self) -> Option<crate::time::Instant> {
        let (_, gone) = self.notice.borrow().span()?;
        let now = crate::time::now();
        let fade_from = tilo_ui_base::motion::Transient::exit_starts(
            tilo_ui_base::motion::Transient::CONFIRMATION,
            gone,
            self.motion(),
        );
        if !self.reduce_motion && now < fade_from {
            Some(fade_from)
        } else {
            (now < gone).then_some(gone)
        }
    }

    /// A polite status with the words, and each button where it is drawn: a reader presses it as
    /// the pointer does.
    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Politeness, a11y::Role};
        let notice = self.notice.borrow();
        let shown = notice.get();
        let buttons = shown
            .into_iter()
            .flat_map(|notice| notice.actions.iter().enumerate())
            .map(|(index, action)| {
                let button = AccessNode::new(Role::Button)
                    .with_name(action.name.clone())
                    .with_hashed_key(&action.id);
                match self.buttons.get(index) {
                    Some(rect) => button.with_bounds(*rect),
                    None => button,
                }
            })
            .collect();
        Some(
            AccessNode::new(Role::Label)
                .with_live(Politeness::Polite)
                .with_value(shown.map(|notice| notice.text.clone()).unwrap_or_default())
                .with_children(buttons)
                .with_keyed_action_routes("notice"),
        )
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let Some(&key) = key_path.last() else {
            return false;
        };
        matches!(action, tilo_ui_base::a11y::Action::Activate)
            && self.press_action(|actions| {
                actions
                    .iter()
                    .find(|action| tilo_ui_base::a11y::hash_key(&action.id) == key)
            })
    }
}

#[cfg(test)]
#[path = "toast_tests.rs"]
mod tests;
