//! The lock screen, as the session keeps it: this build's lock view (`apps/tl/lock`) over the
//! session's `lock` reading, standing on every display while the session is locked and coming down
//! when it unlocks. The session keeps what it shows current, carries out what it asks, checks the
//! passwords it was given off the loop, and lifts the lock for one that unlocks.
//!
//! The view is trusted, as setup is: the session runs the copy this build ships, never a package a
//! person installed or bound, and prepares it when the session starts. A session whose lock view
//! cannot be prepared does not lock ([`crate::Session::can_lock`]), so a lock never leaves the
//! machine with nothing that could lift it.

use std::sync::Arc;
use std::task::Waker;
use std::time::{Duration, Instant};

use tilo_compositor::Error;
use tilo_device_surfaces::lock::{
    BatteryStatus, LinkKind, LinkStatus, Lock, LockDisplay, LockEffect, Status,
};
use tilo_session_core::desktop::host::chrome::LinkKind as BarLinkKind;
use tilo_session_core::surface::{Scroll, ShellSurface, SurfaceLayer};
use tilo_session_core::surface::{SurfaceIme, SurfaceKey, SurfaceTextInput};
use tilo_session_core::surfaces::Published;
use tilo_ui_base::host_operation::ResourceOperationStart;

use crate::SessionAction;
use crate::lock_service;
use crate::shell::part_view::{PartSurface, PartView, Spec};
use crate::unlock;

/// The lock view's part, as the overlay stack and assistive technology name it.
const PART: &str = "lock";

/// How long the screen waits for a key, a press or a finger before it shows the artwork alone.
const QUIET_AFTER: Duration = Duration::from_secs(20);

/// The lock screen on its layer: this build's lock view, over every display while the session is
/// locked.
pub(crate) struct LockLayer {
    part: PartView,
    /// The prepared view, or why it could not be.
    spec: Result<Spec, String>,
    /// The reading the view has now.
    reading: String,
    person: String,
    /// The theme the view draws in, as the session last handed it: another one lays it out again.
    theme: Option<tilo_ui_base::Theme>,
    waker: Waker,
    /// When the screen goes quiet unless someone touches it first, while it is up and awake.
    quiet_at: Option<Instant>,
    /// The password was accepted, and the view was handed a frame since: it is leaving.
    leaving: bool,
}

impl LockLayer {
    /// The lock layer for `person`'s session, drawing at `scale` and waking `waker` when its view
    /// has something to ask. The view is prepared now, so a lock finds it ready.
    pub(crate) fn new(scale: f64, waker: Waker, person: &str) -> Self {
        let spec = tilolang_tilo::lock::compile().and_then(|compiled| {
            let dir = crate::parts::shipped_package(&compiled, PART)
                .ok_or("this build's lock screen could not be written to run")?;
            Ok(Spec {
                app: tilolang_tilo::lock::LOCK_APP.to_owned(),
                view: tilolang_tilo::lock::LOCK_VIEW.to_owned(),
                dir,
                root: None,
                surface: PartSurface {
                    id: lock_service::LOCK.to_owned(),
                    kind: lock_service::LOCK.to_owned(),
                    app: tilolang_tilo::platform::DEVICE_APP.to_owned(),
                    title: "Lock screen".to_owned(),
                    // The device's own resource, which the device's package declares.
                    text: String::new(),
                },
            })
        });
        if let Err(why) = &spec {
            tracing::error!(%why, "the lock screen cannot be prepared: this session will not lock");
        }
        Self {
            part: PartView::new(PART, scale, std::rc::Rc::new(|| true)),
            spec,
            reading: String::new(),
            person: person.to_owned(),
            theme: None,
            waker,
            quiet_at: None,
            leaving: false,
        }
    }

    /// Draw the view in `theme`, the person's own, when it is another than the one it wears: a
    /// light session locks into a light screen, and a palette changed while the lock is up
    /// reaches it.
    pub(crate) fn set_theme(&mut self, theme: tilo_ui_base::Theme) {
        if self.theme.as_ref() == Some(&theme) {
            return;
        }
        self.theme = Some(theme.clone());
        self.part.set_theme(theme);
    }

    /// Whether a lock can be shown: the view was prepared.
    pub(crate) fn ready(&self) -> bool {
        self.spec.is_ok()
    }

    /// Whether the lock view stands over the displays.
    pub(crate) fn up(&self) -> bool {
        self.part.is_open()
    }

    /// Whether the view has left: it drew a frame since the lock started leaving, and its leaving
    /// animation is over.
    fn left(&self) -> bool {
        self.leaving && self.part.next_deadline().is_none()
    }

    /// Show `lock` over every display: the view opens with the first reading and takes each one
    /// after it. `quiet_at` is when the screen goes quiet unless touched first.
    fn show(&mut self, lock: &Lock, quiet_at: Option<Instant>) {
        self.quiet_at = quiet_at;
        if !lock.unlocking {
            self.leaving = false;
        }
        let reading = tilo_service::reading(lock).to_string();
        if self.part.is_open() {
            if reading != self.reading && self.part.publish(&reading) {
                self.reading = reading;
            }
            return;
        }
        let spec = match &self.spec {
            Ok(spec) => spec,
            Err(why) => {
                tracing::error!(%why, "the lock screen cannot show the lock");
                return;
            }
        };
        let waker = self.waker.clone();
        match self.part.open(
            spec,
            &self.person,
            Arc::new(move || waker.wake_by_ref()),
            &reading,
        ) {
            Ok(()) => self.reading = reading,
            Err(why) => tracing::error!(%why, "the lock screen's view did not run"),
        }
    }

    /// Take the view down: the lock has lifted.
    fn hide(&mut self) {
        self.part.close();
        self.reading.clear();
        self.quiet_at = None;
        self.leaving = false;
    }

    /// What the view asked since the session last looked, as the lock's own effects, oldest
    /// first. An ask that is no effect of the lock's is refused where it was made.
    fn take_effects(&self) -> Vec<LockEffect> {
        let published = [lock_service::resource()];
        let mut effects = Vec::new();
        self.part.serve(|ask| {
            let arguments: serde_json::Map<String, serde_json::Value> = ask
                .arguments
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            let effect = tilo_resource::effect::decode::<LockEffect>(
                &published,
                &ask.resource,
                &ask.action,
                &arguments,
            )
            .map_err(|error| error.to_string())?;
            effects.push(effect);
            Ok(())
        });
        effects
    }
}

impl Published for LockLayer {
    /// The lock's resource is the session's lock service's; the layer publishes what it draws.
    fn resources(&mut self) -> Vec<tilo_actions::ResourceSpec> {
        Vec::new()
    }

    fn invoke(
        &mut self,
        address: &tilo_actions::ActionAddress,
        _arguments: &serde_json::Map<String, serde_json::Value>,
        _look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> Result<ResourceOperationStart, tilo_actions::ApiError> {
        Err(tilo_actions::ApiError::Unknown(address.clone()))
    }

    fn accessible_labels(&mut self) -> Vec<String> {
        self.part.accessible_labels()
    }

    /// The lock's controls by name, so a tool presses the field and the buttons the person sees.
    fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
        self.part.controls()
    }

    fn press(&mut self, name: &str) -> Result<(), String> {
        self.part.press(name)
    }

    fn a11y_tree(&mut self) -> Option<ui::accesskit::TreeUpdate> {
        if !self.up() {
            return None;
        }
        self.part.a11y_tree()
    }

    fn a11y_name(&self) -> Option<String> {
        Some(crate::i18n::t("session-lock-screen"))
    }

    fn a11y_action(
        &mut self,
        target: ui::accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        self.up() && self.part.a11y_action(target, action)
    }

    fn wants_keyboard(&self) -> bool {
        self.up()
    }

    fn offered(&self) -> bool {
        self.up()
    }

    /// The lock is the one surface a locked session offers.
    fn serves_while_locked(&self) -> bool {
        self.up()
    }
}

impl ShellSurface for LockLayer {
    fn layers(&self) -> Vec<SurfaceLayer> {
        self.part.layers()
    }

    fn accepts_pointer(&self, _x: f64, _y: f64) -> bool {
        // The lock covers every display: the pointer reaches nothing under it.
        self.up()
    }

    fn pointer_motion(&mut self, x: f64, y: f64) {
        self.part.pointer_motion(x, y);
    }

    fn pointer_leave(&mut self) {
        self.part.pointer_leave();
    }

    fn pointer_button(&mut self, button: u32, pressed: bool) {
        self.part.pointer_button(button, pressed);
    }

    fn pointer_axis(&mut self, scroll: Scroll) {
        self.part.pointer_axis(scroll);
    }

    fn pointer_modifiers(&mut self, held: tilo_session_core::surface::KeyModifiers) {
        self.part.pointer_modifiers(held);
    }

    fn takes_fingers(&self, _x: f64, _y: f64) -> bool {
        false
    }

    fn wants_keyboard(&self) -> bool {
        self.up()
    }

    fn key(&mut self, key: &SurfaceKey) {
        self.part.key(key);
    }

    fn text_input(&self) -> Option<SurfaceTextInput> {
        self.part.text_input()
    }

    fn ime(&mut self, event: SurfaceIme) {
        self.part.ime(event);
    }

    fn above_lock(&self) -> bool {
        self.up()
    }

    /// The lock is what the displays show while the session is locked.
    fn drawn_over_lock(&self) -> bool {
        self.up()
    }

    /// What is typed into the field never leaves the person's own displays.
    fn withholds_captures(&self) -> bool {
        self.up()
    }

    fn phase(&self) -> &'static str {
        "the lock screen"
    }

    fn prepare_frame(&mut self) -> bool {
        let drew = self.part.prepare_frame();
        // The frame that took the leaving reading starts the view's leave.
        self.leaving |= self.reading.contains("\"unlocking\":true");
        drew
    }

    fn next_deadline(&self) -> Option<Instant> {
        [self.part.next_deadline(), self.quiet_at]
            .into_iter()
            .flatten()
            .min()
    }

    fn set_frame_interval(&mut self, interval: Duration) {
        self.part.set_frame_interval(interval);
    }

    fn cursor(&self) -> tilo_session_core::surface::CursorIcon {
        self.part.cursor()
    }

    fn outputs_changed(&mut self, outputs: &[tilo_session_core::surface::SurfaceOutput]) {
        self.part.outputs_changed(outputs);
    }
}

impl crate::Session {
    /// Carry out what the compositor's session did since the last pass: a lock puts the screen up
    /// and tells the person's other devices of a lock they took here, an unlock takes it down, and
    /// the idle timers' suspend goes to the system.
    fn follow_session_transitions(&mut self, lock: &lock_service::Lock) {
        use tilo_compositor::SessionTransition;
        for event in self.compositor.take_session_events() {
            match event {
                SessionTransition::Locked => {
                    // The idle timer's lock, and one this device followed from another, stay here:
                    // only the person's own lock is told to their other devices.
                    if self.compositor.lock_by_idle() {
                        self.shared.owner_session.locked_by_idle();
                    } else if !self.shared.owner_session.followed_lock() {
                        self.shared
                            .owner_session
                            .changed_by_person(tilo_clock::unix_now_ms());
                    }
                    // What of the person's stood over the shell goes down with the lock: a panel
                    // or a menu up at the moment it locked was theirs to open, not to find again
                    // over the lock screen. The session's own surfaces close here rather than in
                    // the chrome, which a locked session draws nothing of.
                    self.shared.surfaces.clear_panel();
                    self.shared.surfaces.clear_shell();
                    self.forget_attempts(lock);
                    lock.lifted();
                }
                SessionTransition::Unlocked => {
                    // The person unlocked here, whether they typed it or another device of theirs
                    // did: their other devices are told.
                    self.shared
                        .owner_session
                        .changed_by_person(tilo_clock::unix_now_ms());
                    self.forget_attempts(lock);
                    lock.lifted();
                    self.lock_layer.borrow_mut().hide();
                }
                SessionTransition::Suspend => {
                    // The idle timers ran out: the machine sleeps, unless something holds it awake.
                    // A session in a window of another desktop runs no idle timers, and never
                    // suspends the host that desktop owns.
                    if self.shared.hosted {
                        tracing::info!("a session in a window does not suspend its host");
                    } else {
                        self.suspend_for_idle();
                    }
                }
                _ => {}
            }
        }
    }

    /// Forget the passwords waiting to be checked, those the lock took in and the session has not
    /// taken yet among them, and the check in flight: a new lock, or the end of one, owes nothing
    /// to an attempt given to the one before.
    fn forget_attempts(&mut self, lock: &lock_service::Lock) {
        drop(lock.take_attempts());
        self.unlocking.waiting = None;
        self.unlocking.checking = None;
    }

    /// Follow the session's lock: show the lock screen while the session is locked and take it
    /// down when it unlocks; keep what it shows current, carry out what it asks, check the
    /// passwords it was given off the loop, and lift the lock for one that unlocks. Nothing but an
    /// accepted password lifts a lock. A suspend the idle timers asked for goes to the system.
    pub(crate) fn follow_lock(&mut self) -> Result<(), Error> {
        let lock = self.shared.lock.clone();
        // The screen wears the person's theme, as every surface the session draws does.
        self.lock_layer
            .borrow_mut()
            .set_theme(self.warmth.theme().clone());
        self.follow_session_transitions(&lock);
        // What the lock screen asked goes in first, over the same path a tool's ask takes, so the
        // same check answers it.
        let asked = self.lock_layer.borrow().take_effects();
        for effect in asked {
            lock.take_in(&effect);
        }
        for asked in lock.take_asked() {
            self.answer_lock(&asked);
        }
        // A locked session is shown by its lock screen: the person's own lock, the idle timer and
        // the machine going to sleep all lock it here. Nothing but the screen offers an action
        // while it is up. A lock a client put up of its own is that client's, and ends with it.
        let locked = self.compositor.locked();
        self.shared.published.locked(locked);
        // Whose session it is, as their own avatar on the bar names them: read while the lock is up,
        // since it is shown nowhere else.
        let (person, colour) = if locked {
            let networked = self.shared.sync.as_ref();
            let own = networked.map_or_else(crate::sync::OwnPresence::default, |sync| sync.own());
            let (name, identity) =
                crate::people::own_face(networked.map(|_| &own), &self.shared.person);
            let (red, green, blue) = crate::people::own_rgb(&identity);
            (
                tilo_ui_base::presence::person_label(&name),
                Some(format!("{red:02x}{green:02x}{blue:02x}")),
            )
        } else {
            let shown = lock.shown();
            (shown.person, shown.colour)
        };
        // The screen goes quiet once no one touched the machine for a while, and comes back with
        // the next key, press or finger.
        let idle = self.compositor.input_idle();
        let quiet = idle >= QUIET_AFTER;
        let quiet_at = (!quiet)
            .then(|| Instant::now().checked_add(QUIET_AFTER.saturating_sub(idle)))
            .flatten();
        lock.show(Lock {
            screens: self.lock_screens(),
            clock: tilo_ui_base::clock::time_of_day(tilo_ui_base::clock::local_now()),
            date: tilo_ui_base::format::day_heading(tilo_ui_base::clock::today(), false),
            person,
            colour,
            status: self.lock_status(),
            // What is live in the workspaces, by its own type's actions, before the player here.
            media: crate::live_list::lock_media(
                &self.shared.live.rows,
                &self.shared.services.borrow(),
            )
            .or_else(|| {
                lock_service::media(&self.shared.readings, self.shared.handoff.borrow().as_ref())
            }),
            quiet,
            ..lock.shown()
        });
        if self.compositor.session_locked() {
            self.lock_layer.borrow_mut().show(&lock.shown(), quiet_at);
        }
        // The machine may sleep once the lock screen's frame is in.
        self.admit_sleep_if_locked();
        if let Some(newest) = lock.take_attempts().pop() {
            self.unlocking.waiting = Some(newest);
        }
        while let Ok((attempt, verdict)) = self.unlocking.verdicts.1.try_recv() {
            // A verdict is the attempt's it judged: one for a check the lock no longer waits on,
            // as the session locked or unlocked meanwhile, says nothing of what waits now.
            if self.unlocking.checking != Some(attempt) {
                continue;
            }
            self.unlocking.checking = None;
            match verdict {
                unlock::Verdict::Unlocks => {
                    self.unlocking.waiting = None;
                    lock.unlocked();
                }
                unlock::Verdict::Wrong => lock.refuse(lock_service::wrong_password()),
                unlock::Verdict::Unavailable => lock.refuse(lock_service::unavailable()),
            }
        }
        self.check_next_attempt(&lock);
        // The screen leaves before the shell comes back: the lock ends once it has had the time
        // its leaving takes. A screen that is not up has nothing to leave, and the lock lifts at
        // once rather than waiting on an animation nothing draws.
        if lock.shown().unlocking {
            if self.lock_layer.borrow().left() {
                lock.left();
            }
            if self.lock_layer.borrow().up() && !lock.dissolve_finished() {
                // Keep the loop turning while the screen leaves; it is one short animation, and
                // nothing else is going on.
                self.unlocking.wake.wake_by_ref();
                return Ok(());
            }
            self.compositor.unlock()?;
            // An unlock lands as a transition: follow it at once.
            return self.follow_lock();
        }
        Ok(())
    }

    /// Check the password waiting, off the loop, when no check runs: an attempt given while
    /// another is checked waits for its verdict, so checks never run side by side.
    fn check_next_attempt(&mut self, lock: &lock_service::Lock) {
        // An unlocked session has no lock for a password to lift: what was given to it is
        // dropped unchecked, and an accepted one never asks to lift a lock that is not there.
        if !self.compositor.session_locked() {
            self.unlocking.waiting = None;
            return;
        }
        if self.unlocking.checking.is_some() {
            // The check runs on whatever was said meanwhile: a refusal of an empty try a tool
            // gave does not hide it, and its verdict is what the screen says next.
            if !lock.shown().checking {
                lock.checking();
            }
            return;
        }
        if lock.shown().unlocking {
            return;
        }
        let Some(password) = self.unlocking.waiting.take() else {
            return;
        };
        self.unlocking.attempts = self.unlocking.attempts.wrapping_add(1);
        let attempt = self.unlocking.attempts;
        lock.checking();
        let verifier = std::sync::Arc::clone(&self.unlocking.verifier);
        let user = self.unlocking.user.clone();
        let verdicts = self.unlocking.verdicts.0.clone();
        let wake = self.unlocking.wake.clone();
        let checking = std::thread::Builder::new()
            .name("tilo-unlock".into())
            .spawn(move || {
                let _ = verdicts.send((attempt, verifier.verify(&user, &password)));
                wake.wake();
            });
        match checking {
            Ok(_) => self.unlocking.checking = Some(attempt),
            Err(error) => {
                tracing::warn!(%error, "the password could not be checked");
                lock.refuse(lock_service::unavailable());
            }
        }
    }

    /// The person's session was unlocked — here with their password, or on another of their
    /// devices: the screen that showed the lock leaves, and the compositor lifts the lock once it
    /// has, so a lock followed from elsewhere comes down the way one taken here does.
    pub(crate) fn unlock_by_person(&mut self) -> Result<(), Error> {
        self.shared.lock.unlocked();
        self.follow_lock()
    }

    /// The displays the lock stands on, in the lock screen's own coordinates (the corner of the
    /// rectangle they all make): the one the person works on first, as it takes the prompt, then
    /// the others in reading order, which show the artwork alone.
    fn lock_screens(&self) -> Vec<LockDisplay> {
        lock_screens(
            self.compositor
                .outputs()
                .iter()
                .filter(|output| output.enabled)
                .filter_map(|output| output.rect),
            self.working_output().and_then(|output| output.rect),
        )
    }

    /// What the device says about itself, as the lock screen shows it.
    pub(crate) fn lock_status(&self) -> Status {
        let readings = self.shared.readings.borrow();
        Status {
            link: readings.link().map(|link| LinkStatus {
                kind: match link.kind {
                    BarLinkKind::Wired => LinkKind::Wired,
                    BarLinkKind::Wifi => LinkKind::Wifi,
                    BarLinkKind::Offline => LinkKind::Offline,
                },
                name: link.name,
            }),
            battery: readings.charge().map(|(percent, charging)| BatteryStatus {
                percent: Some(i64::from(percent)),
                charging,
                failing: percent <= crate::status::CRITICAL_PERCENT && !charging,
            }),
            layout: self.lock_layout(self.shared.lock_layout.get()),
            next_layout: self.next_lock_layout(),
            layouts: i64::try_from(self.shared.lock_layouts.len()).unwrap_or(i64::MAX),
            power: !self.shared.hosted,
            // What waits behind the unlock, as the bar's bell counts it: a locked machine still
            // says the person has news.
            notifications: i64::try_from(self.shared.notifications.borrow().desktop().unread())
                .unwrap_or(i64::MAX),
        }
    }

    /// The keyboard layout at `index` , as the lock screen names it (`DE`).
    pub(crate) fn lock_layout(&self, index: usize) -> Option<String> {
        let source = self.shared.lock_layouts.get(index)?;
        Some(source.split(':').next().unwrap_or(source).to_uppercase())
    }

    /// The layout the screen's switch goes to, the way its button says where it leads.
    pub(crate) fn next_lock_layout(&self) -> Option<String> {
        let count = self.shared.lock_layouts.len();
        let next = self
            .shared
            .lock_layout
            .get()
            .checked_add(1)
            .filter(|next| *next < count)
            .unwrap_or(0);
        self.lock_layout(next)
    }

    /// Carry out what the lock screen asked of the session besides unlocking.
    pub(crate) fn answer_lock(&mut self, asked: &LockEffect) {
        match asked {
            LockEffect::NextLayout => {
                let count = self.shared.lock_layouts.len();
                if count == 0 {
                    return;
                }
                let index = self.shared.lock_layout.get();
                let next = index
                    .checked_add(1)
                    .filter(|next| *next < count)
                    .unwrap_or(0);
                let Some(source) = self.shared.lock_layouts.get(next).cloned() else {
                    return;
                };
                self.shared.lock_layout.set(next);
                let (layout, variant) = match source.split_once(':') {
                    Some((layout, variant)) => (layout.to_owned(), variant.to_owned()),
                    None => (source, String::new()),
                };
                crate::controls::apply_keyboard(
                    &mut self.compositor,
                    &tilo_compositor::KeyboardLayout {
                        layout,
                        variant,
                        ..tilo_compositor::KeyboardLayout::default()
                    },
                );
            }
            LockEffect::PlayPause | LockEffect::NextTrack | LockEffect::PreviousTrack => {
                lock_service::transport(
                    asked,
                    &self.shared.readings,
                    &self.shared.live.rows,
                    &self.shared.services,
                );
            }
            LockEffect::Suspend => self.session_action(SessionAction::Suspend),
            LockEffect::Restart => self.session_action(SessionAction::Restart),
            LockEffect::ShutDown => self.session_action(SessionAction::ShutDown),
            // What was typed is the session's until the screen asks to unlock, and what it held is
            // taken when it does.
            LockEffect::TypePassword { .. } | LockEffect::Unlock => {}
        }
    }
}

/// The displays at `outputs` as the lock screen stands on them, the corner of the rectangle they
/// all make its origin: `working` first, then the rest in reading order. One display is the whole
/// screen, said by no screen at all.
fn lock_screens(
    outputs: impl Iterator<Item = (i32, i32, i32, i32)>,
    working: Option<(i32, i32, i32, i32)>,
) -> Vec<LockDisplay> {
    let mut outputs: Vec<(i32, i32, i32, i32)> =
        outputs.filter(|(_, _, w, h)| *w > 0 && *h > 0).collect();
    if outputs.len() < 2 {
        return Vec::new();
    }
    let left = outputs.iter().map(|(x, ..)| *x).min().unwrap_or(0);
    let top = outputs.iter().map(|(_, y, ..)| *y).min().unwrap_or(0);
    outputs.sort_by_key(|output| (Some(*output) != working, output.1, output.0));
    outputs
        .into_iter()
        .map(|(x, y, width, height)| LockDisplay {
            x: i64::from(x.saturating_sub(left)),
            y: i64::from(y.saturating_sub(top)),
            width: i64::from(width),
            height: i64::from(height),
        })
        .collect()
}
