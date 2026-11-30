//! Transient notices.
use tilo_process_services::time::Duration;
use tilo_ui_base::theme::Theme;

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
pub fn transient_expired(shown: tilo_process_services::time::Instant, ttl: Duration) -> bool {
    !tilo_process_services::time::wall_frozen()
        && tilo_process_services::time::now().saturating_duration_since(shown) > ttl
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
    since: tilo_process_services::time::Instant,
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
            since: tilo_process_services::time::now(),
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
            shown.since = tilo_process_services::time::now();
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
    pub fn since(&self) -> Option<tilo_process_services::time::Instant> {
        self.span().map(|(since, _)| since)
    }

    /// When the message showing came up and when it leaves.
    #[must_use]
    pub fn span(
        &self,
    ) -> Option<(
        tilo_process_services::time::Instant,
        tilo_process_services::time::Instant,
    )> {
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
    pub fn deadline(&self) -> Option<tilo_process_services::time::Instant> {
        if tilo_process_services::time::wall_frozen() {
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

/// How long a transient card has been up for someone to read, which is
/// what its lifetime counts against. The clock runs only while the card is
/// on screen and nobody holds it (the pointer on it, keyboard focus in it):
/// a card that never fit on screen, or one being read, never runs out under
/// the reader. The shell's notification banners keep it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dwell {
    spent: Duration,
    since: Option<tilo_process_services::time::Instant>,
    first_shown: Option<tilo_process_services::time::Instant>,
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
    pub fn spent(&self, now: tilo_process_services::time::Instant) -> Duration {
        self.since.map_or(self.spent, |since| {
            self.spent
                .saturating_add(now.saturating_duration_since(since))
        })
    }

    #[must_use]
    pub fn left(&self, lifetime: Duration, now: tilo_process_services::time::Instant) -> Duration {
        lifetime.saturating_sub(self.spent(now))
    }

    #[must_use]
    pub fn is_over(&self, lifetime: Duration, now: tilo_process_services::time::Instant) -> bool {
        self.left(lifetime, now).is_zero()
    }

    pub fn present(
        &mut self,
        now: tilo_process_services::time::Instant,
        on_screen: bool,
        held: bool,
    ) {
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
    pub fn grant(
        &mut self,
        lifetime: Duration,
        now: tilo_process_services::time::Instant,
        floor: Duration,
    ) {
        let cap = lifetime.saturating_sub(floor);
        if self.spent(now) > cap {
            self.spent = cap;
            if self.since.is_some() {
                self.since = Some(now);
            }
        }
    }

    #[must_use]
    pub fn ends_at(&self, lifetime: Duration) -> Option<tilo_process_services::time::Instant> {
        let since = self.since?;
        since.checked_add(lifetime.saturating_sub(self.spent))
    }

    #[must_use]
    pub fn first_shown(&self) -> Option<tilo_process_services::time::Instant> {
        self.first_shown
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.since.is_some()
    }
}

pub fn kind_icon(kind: ToastKind) -> tilo_ui_base::icons::Icon {
    match kind {
        ToastKind::Info => crate::widget::BannerKind::Info,
        ToastKind::Success => crate::widget::BannerKind::Success,
        ToastKind::Warning => crate::widget::BannerKind::Warning,
        ToastKind::Error => crate::widget::BannerKind::Error,
    }
    .default_icon()
}

pub fn kind_color(kind: ToastKind, theme: &Theme) -> vello::peniko::Color {
    match kind {
        ToastKind::Info => theme.tokens.colors.semantic.info,
        ToastKind::Success => theme.tokens.colors.semantic.success,
        ToastKind::Warning => theme.tokens.colors.semantic.warning,
        ToastKind::Error => theme.tokens.colors.semantic.danger,
    }
}
