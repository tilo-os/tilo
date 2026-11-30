//! Notifications over the strip: the shared banner stack in the top-right corner and, on request,
//! the shared notification centre under it, both reading a [`DesktopNotifications`] log the host
//! posts into.
//! Every banner that leaves the stack (closed, timed out, chosen, pushed off by newer ones) is
//! retained in the centre until the person dismisses it there, as on the native desktop. What the
//! person chose is handed back to the host as [`NotificationOutcome`]s: only the host can answer
//! the application that sent a notification.
use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;

use ui::time::Instant;

use super::{ContinuityNotificationId, HistoryActivation, Notification, NotificationLog};

/// What the banner stack and the notification centre need from the desktop that shows them. Reads
/// go through [`Self::log`]; every mutation is the host's, so it can answer the sender and persist
/// what changed.
pub trait NotificationHost {
    /// The live banners and retained history.
    fn log(&self) -> Ref<'_, NotificationLog>;

    /// While locked, banners collapse to a redacted count.
    fn session_locked(&self) -> bool {
        false
    }

    /// Why fresh banners are being held (Do Not Disturb, presenting, a focus schedule), for the
    /// notification centre's header. `None` when they show.
    fn quiet_status(&self) -> Option<String> {
        None
    }

    /// The banner stack laid out `on_screen` (newest first) at `now` , and the person `held` them
    /// (the pointer on the stack, keyboard focus in a banner). Forward
    /// to [`NotificationLog::present`]: a banner ages only while it is on screen and unheld.
    /// Viewer-local, no repaint.
    fn present(&self, now: ui::time::Instant, on_screen: &[u32], held: bool);

    /// The person asked for the notification centre (the card in place of banners that did not
    /// fit).
    fn open_center(&self);

    /// Host-owned choices for this notification. The shared banner draws at most two using the
    /// shared toast control; default activation remains the body of the card. Empty when no live
    /// host action is available.
    fn actions_for(&self, _notification: &Notification) -> Vec<(String, String)> {
        Vec::new()
    }

    /// Invoke one choice returned by `actions_for` , through the same host operation exposed to
    /// automation. The host preserves the card until durable completion and reports a refusal
    /// instead of silently removing it.
    fn invoke_action(&self, _id: u32, _key: &str) {}

    /// The person closed live banner `id` .
    fn dismiss(&self, id: u32);

    /// The person selected live banner `id` (not its close button).
    fn activate(&self, id: u32);

    /// The person answered live banner `id` 's inline reply with `text` . The banners app carries
    /// this to its link; a host that paints banners itself takes no reply, and its stack offers
    /// none.
    fn reply(&self, _id: u32, _text: &str) {}

    /// The person opened retained notification `id` from the centre.
    fn activate_history(&self, id: u32) -> HistoryActivation;

    /// The person dismissed retained notification `id` from the centre.
    fn dismiss_history(&self, id: u32);

    /// The person dismissed every retained notification of app group `key` .
    fn dismiss_history_group(&self, key: &str) {
        let ids = self.log().group_ids(key);
        for id in ids {
            self.dismiss_history(id);
        }
    }

    /// Clear the retained history, reversibly.
    fn clear_history(&self);

    /// Restore the most recent Clear all while it is still reversible.
    fn undo_clear(&self);

    /// Viewer-local centre state (selection, folding, scrolling) changed and the host should
    /// repaint.
    fn changed(&self) {}
}

/// What the person did with a notification that its sender should hear.
#[derive(Clone, Debug)]
pub enum NotificationOutcome {
    /// The person chose the notification: its default action, or opening its application.
    Activated {
        notification: Box<Notification>,
        action: Option<String>,
    },
    /// The person closed a banner or removed a retained notification from the centre.
    Dismissed {
        id: u32,
        /// It was the daemon's, and the log still knew it: the sender hears its notification is
        /// gone rather than having run out.
        answers_sender: bool,
    },
}

#[derive(Default)]
pub struct NoticeState {
    pub log: RefCell<NotificationLog>,
    /// Where a notification posted without the daemon's id takes its own.
    ids: crate::Ids,
    /// Bumped by every change, so the layer repaints only when one happened.
    pub revision: Cell<u64>,
    pub outcomes: RefCell<Vec<NotificationOutcome>>,
    /// The person asked the centre open or closed (the bell, a chord, the banner stack's "more"
    /// card): whoever draws it over the windows takes the ask on its next pass.
    pub centre_asked: Cell<Option<bool>>,
    /// An app a row of the centre asked to open: the shell focuses its window.
    pub open_app: RefCell<Option<String>>,
    /// Notifications posted since the person last looked at the centre, by id: what the bell
    /// counts.
    pub unread: RefCell<std::collections::BTreeSet<u32>>,
    /// The host shows the banners elsewhere (an app of their own); the surface shows only the
    /// centre.
    pub banners_elsewhere: Cell<bool>,
    /// The notification centre is open: no banner stands over it, and what arrives while it is open
    /// goes into it rather than onto the shell.
    pub centre_open: Cell<bool>,
    /// Told of each outcome as it happens.
    pub taps: RefCell<Vec<OutcomeTap>>,
    /// Why fresh banners are held right now (Do Not Disturb, a focus schedule, presenting), as the
    /// bar and the centre's header say it.
    pub quiet: RefCell<Option<String>>,
    /// What each app's badge shows, by the id the launcher attributed: its unread count where the
    /// person keeps its badges on, and none where they hide them.
    pub badges: RefCell<std::collections::BTreeMap<String, u32>>,
    /// The shell's own centre stands over the shell, as its reading says. Its own state: the shell
    /// knows when it closes, the shell's layer when its own does.
    shell_centre: Cell<bool>,
}

pub type OutcomeTap = Rc<dyn Fn(&NotificationOutcome)>;

impl NoticeState {
    pub fn touch(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    fn retire_active(&self, id: u32) -> Option<Notification> {
        let taken = self.log.borrow_mut().take_active(id)?;
        self.log.borrow_mut().retain(taken.clone());
        self.touch();
        Some(taken)
    }

    fn activated(&self, notification: Notification) {
        let action = notification.default_action_key();
        self.outcome(NotificationOutcome::Activated {
            notification: Box::new(notification),
            action,
        });
    }

    /// Hand `outcome` to the host: its taps now, its queue for later.
    fn outcome(&self, outcome: NotificationOutcome) {
        let taps = self.taps.borrow().clone();
        for tap in &taps {
            tap(&outcome);
        }
        self.outcomes.borrow_mut().push(outcome);
    }
}

impl NotificationHost for NoticeState {
    fn log(&self) -> Ref<'_, NotificationLog> {
        self.log.borrow()
    }
    fn present(&self, now: Instant, on_screen: &[u32], held: bool) {
        self.log.borrow_mut().present(now, on_screen, held);
    }
    fn open_center(&self) {
        self.centre_asked.set(Some(true));
        self.touch();
    }
    fn quiet_status(&self) -> Option<String> {
        self.quiet.borrow().clone()
    }
    fn dismiss(&self, id: u32) {
        // The person closed the banner: its sender hears it was dismissed, not that it ran out.
        if let Some(notification) = self.retire_active(id) {
            self.outcome(NotificationOutcome::Dismissed {
                id,
                answers_sender: notification.answers_sender,
            });
        }
    }
    fn activate(&self, id: u32) {
        if let Some(notification) = self.retire_active(id) {
            self.activated(notification);
        }
    }
    fn activate_history(&self, id: u32) -> HistoryActivation {
        let Some(notification) = self.log.borrow().history_entry(id).cloned() else {
            return HistoryActivation::Missing;
        };
        if !notification.actions.is_empty() {
            self.activated(notification);
            return HistoryActivation::Invoked;
        }
        match (&notification.app_id, &notification.app_name) {
            (Some(app_id), label) => HistoryActivation::OpenApp {
                app_id: app_id.clone(),
                label: label.clone().unwrap_or_else(|| app_id.clone()),
            },
            (None, _) => HistoryActivation::Unavailable,
        }
    }
    fn dismiss_history(&self, id: u32) {
        // A notice still up as a banner goes off the stack with it; one retired into the centre
        // goes from the centre. Either way it is dismissed.
        let taken = {
            let mut log = self.log.borrow_mut();
            log.take_active(id).or_else(|| log.take_history(id))
        };
        if let Some(notification) = taken {
            self.outcome(NotificationOutcome::Dismissed {
                id,
                answers_sender: notification.answers_sender,
            });
            self.touch();
        }
    }
    fn clear_history(&self) {
        if self.log.borrow_mut().clear_history(ui::time::now()) {
            self.touch();
        }
    }
    fn undo_clear(&self) {
        if self.log.borrow_mut().undo_clear() {
            self.touch();
        }
    }
    fn changed(&self) {
        self.touch();
    }
    /// An ask the host posted shows its choices as buttons: "Not now" and the action itself. An
    /// application's notification shows the action it named ("Try again"); one without opens on a
    /// click.
    fn actions_for(&self, notification: &Notification) -> Vec<(String, String)> {
        if super::is_host_offer(notification) {
            // Painted secondary first, so the answer ends the row.
            notification.actions.iter().rev().cloned().collect()
        } else {
            notification.actions.clone()
        }
    }
    fn invoke_action(&self, id: u32, key: &str) {
        if key == super::NOT_NOW_ACTION {
            // Put off, not refused: the ask waits in the centre.
            self.retire_active(id);
            return;
        }
        if let Some(notification) = self.retire_active(id) {
            self.outcome(NotificationOutcome::Activated {
                notification: Box::new(notification),
                action: Some(key.to_owned()),
            });
            return;
        }
        // A retained row's action answers its sender the same way, and the row leaves the centre:
        // the person has dealt with it.
        let retained = self.log.borrow_mut().take_history(id);
        if let Some(notification) = retained {
            self.outcome(NotificationOutcome::Activated {
                notification: Box::new(notification),
                action: Some(key.to_owned()),
            });
            self.touch();
        }
    }
}

/// A desktop's notifications: the live banners and the retained history the surface shows. The host
/// posts into it and reads back what the person did. Cheap to clone; single-threaded.
#[derive(Clone, Default)]
pub struct DesktopNotifications {
    pub log: Rc<NoticeState>,
}

impl DesktopNotifications {
    /// Notifications numbered from `ids`, the daemon's: a notification an app sent keeps the
    /// daemon's id, and one the desktop posts takes the next.
    #[must_use]
    pub fn with_ids(ids: crate::Ids) -> Self {
        Self {
            log: Rc::new(NoticeState {
                ids,
                ..NoticeState::default()
            }),
        }
    }

    /// The id the next notification posted without one takes, for a poster that names it
    /// before it shows it.
    #[must_use]
    pub fn next_id(&self) -> u32 {
        self.log.ids.alloc()
    }

    /// Whether its notifications are numbered from `ids`.
    #[must_use]
    pub fn numbered_from(&self, ids: &crate::Ids) -> bool {
        self.log.ids.is(ids)
    }

    /// `notification` with its id: the one it came with, or the next.
    fn numbered(&self, mut notification: Notification) -> Notification {
        if notification.id == 0 {
            notification.id = self.next_id();
        }
        notification
    }

    /// Show `notification` as a banner; any it pushes off the stack retire to the centre. Returns
    /// its id. One that arrives while the centre is open goes straight into the centre: the person
    /// is reading it, so a banner there would cover a row and take the press meant for it.
    pub fn post(&self, notification: Notification) -> u32 {
        let notification = self.numbered(notification);
        let id = notification.id;
        self.log.unread.borrow_mut().insert(id);
        if self.log.centre_open.get() {
            self.log.log.borrow_mut().retain(notification);
        } else {
            let evicted = self.log.log.borrow_mut().show(notification);
            for retired in evicted {
                self.log.log.borrow_mut().retain(retired);
            }
        }
        self.log.touch();
        id
    }

    /// Withdraw notification `id` , live or retained: its sender took it back.
    pub fn withdraw(&self, id: u32) -> bool {
        let mut log = self.log.log.borrow_mut();
        let taken = log.take_active(id).is_some() | log.take_history(id).is_some();
        drop(log);
        if taken {
            self.log.touch();
        }
        taken
    }

    /// Withdraw every ask for host action `id` , live or retained: the host no longer offers it (it
    /// was done, perhaps from search).
    pub fn withdraw_host_action(&self, id: &str) -> bool {
        let mut log = self.log.log.borrow_mut();
        let asks: Vec<u32> = log
            .active()
            .iter()
            .chain(log.history())
            .filter(|notification| super::offers(notification, id))
            .map(|notification| notification.id)
            .collect();
        for ask in &asks {
            let _ = log.take_active(*ask).is_some() || log.take_history(*ask).is_some();
        }
        drop(log);
        if !asks.is_empty() {
            self.log.touch();
        }
        !asks.is_empty()
    }

    /// Show `notification` in the centre without a banner: a quiet mode (Do Not Disturb, a focus
    /// schedule) holds it back, and the person reads it there. Returns its id.
    pub fn post_quiet(&self, notification: Notification) -> u32 {
        let notification = self.numbered(notification);
        let id = notification.id;
        self.log.unread.borrow_mut().insert(id);
        self.log.log.borrow_mut().retain(notification);
        self.log.touch();
        id
    }

    /// Replace the banner or centre row the same origin as `notification` showed before, keeping
    /// its local id so hit targets and centre selection survive: what another device's notification
    /// update is. Returns the id it shows under; `None` when the shell showed none from that origin
    /// yet.
    pub fn replace_remote(&self, notification: &Notification) -> Option<u32> {
        let route = notification.remote_route.as_ref()?;
        let existing = {
            let log = self.log.log.borrow();
            log.active()
                .iter()
                .chain(log.history().iter())
                .find(|shown| shown.remote_route.as_ref() == Some(route))
                .map(|shown| shown.id)?
        };
        self.log.log.borrow_mut().replace_remote(notification);
        self.log.unread.borrow_mut().insert(existing);
        self.log.touch();
        Some(existing)
    }

    /// Take every copy of the notification `id` another device projected,
    /// live or retained: its origin is done with it. Returns whether the shell
    /// showed any.
    pub fn retire_remote(&self, source_device: &str, id: ContinuityNotificationId) -> bool {
        let gone: Vec<u32> = {
            let log = self.log.log.borrow();
            log.active()
                .iter()
                .chain(log.history().iter())
                .filter(|shown| {
                    shown.remote_route.as_ref().is_some_and(|route| {
                        route.source_device == source_device && route.notification_id == id
                    })
                })
                .map(|shown| shown.id)
                .collect()
        };
        let retired = self.log.log.borrow_mut().retire_remote(source_device, id);
        if retired {
            let mut unread = self.log.unread.borrow_mut();
            for id in gone {
                unread.remove(&id);
            }
            drop(unread);
            self.log.touch();
        }
        retired
    }

    /// Why fresh banners are held now, for the bar's silenced bell and the centre's header; `None`
    /// while they show.
    pub fn set_quiet(&self, quiet: Option<String>) {
        let changed = *self.log.quiet.borrow() != quiet;
        if changed {
            *self.log.quiet.borrow_mut() = quiet;
            self.log.touch();
        }
    }

    /// Whether fresh banners are held now.
    #[must_use]
    pub fn quiet(&self) -> bool {
        self.log.quiet.borrow().is_some()
    }

    /// The centre stands open on the shell: what arrives joins its list, so no banner covers it. A
    /// banner up when it opens goes into it, since a stack over an open centre would take the
    /// presses meant for its rows. Opened or closed, the person has seen what it holds: nothing is
    /// unread after.
    pub fn set_centre_open(&self, open: bool) {
        if open == self.log.centre_open.get() {
            return;
        }
        self.mark_read();
        if open {
            self.retire_banners();
        }
        self.log.centre_open.set(open);
    }

    /// The shell's centre stands over the shell, or has closed: the shell says which, every pass,
    /// since it knows every way the person leaves it. What arrives joins the list it shows while it
    /// is up, and none covers it.
    pub fn set_shell_centre(&self, open: bool) {
        if open && !self.log.shell_centre.get() {
            self.retire_banners();
        }
        self.log.shell_centre.set(open);
    }

    /// Whether the centre is open, on the shell or over it.
    #[must_use]
    pub fn centre_open(&self) -> bool {
        self.log.centre_open.get() || self.log.shell_centre.get()
    }

    /// Retire every banner still up into the centre: what a surface opening over them does, so none
    /// covers it.
    pub fn retire_banners(&self) {
        let banners: Vec<u32> = self.log().active().iter().map(|n| n.id).collect();
        for id in banners {
            self.log.retire_active(id);
        }
    }

    /// Whether the retained history changed since the host last wrote it out: a host persisting the
    /// centre writes it when this says so.
    #[must_use]
    pub fn take_history_dirty(&self) -> bool {
        self.log.log.borrow_mut().take_history_dirty()
    }

    /// How many unread notifications the app with verified id `app_id` shows as its badge: its
    /// count where the person keeps its badges on, and none where they hide them.
    #[must_use]
    pub fn app_badge(&self, app_id: &str) -> u32 {
        self.log.badges.borrow().get(app_id).copied().unwrap_or(0)
    }

    /// Show each app's badge as `badges` says: its unread count where the person keeps its badges
    /// on, and none where they hide them. What every view of the badges reads changes with it.
    pub fn show_badges(&self, badges: std::collections::BTreeMap<String, u32>) {
        let mut held = self.log.badges.borrow_mut();
        if *held == badges {
            return;
        }
        *held = badges;
        drop(held);
        self.log.touch();
    }

    /// When the shell's notifications next change with nobody asking: a banner's dwell running out,
    /// or the Clear all undo closing.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.log.log.borrow().next_deadline()
    }

    /// Retire banners whose dwell ran out and forget a lapsed Clear all. Returns whether anything
    /// changed.
    pub fn expire(&self, now: Instant) -> bool {
        let expired = self.log.log.borrow_mut().take_expired(now);
        let mut changed = !expired.is_empty();
        for retired in expired {
            self.log.log.borrow_mut().retain(retired);
        }
        changed |= self.log.log.borrow_mut().expire_clear(now);
        if changed {
            self.log.touch();
        }
        changed
    }

    /// The banner stack laid out `on_screen` at `now` , `held` or not; see
    /// [`NotificationLog::present`].
    pub fn present(&self, now: Instant, on_screen: &[u32], held: bool) {
        self.log.present(now, on_screen, held);
    }

    /// The centre's history as a host keeps it between sessions: each row's words, sender and age,
    /// and whether the person has seen it. What a row could act on, and a row that is only an
    /// offer of this host's, do not outlive the session.
    pub fn kept(&self, wall_now: ui::time::SystemTime) -> Result<Vec<u8>, serde_json::Error> {
        let history: Vec<Notification> = self
            .log
            .log
            .borrow()
            .history()
            .iter()
            .filter(|notification| !super::is_host_offer(notification))
            .cloned()
            .collect();
        super::encode_history(&history, |id| self.is_unread(id), wall_now, ui::time::now())
    }

    /// Replace the centre's history with the one [`Self::kept`] wrote elsewhere, as Settings or an
    /// agent changed it while this session runs: shown as it is now, nothing as new banners.
    pub fn replace_kept(
        &self,
        bytes: &[u8],
        wall_now: ui::time::SystemTime,
    ) -> Result<(), serde_json::Error> {
        let kept = super::decode_history(bytes, wall_now, ui::time::now())?;
        let mut history = Vec::with_capacity(kept.len());
        {
            let mut unread = self.log.unread.borrow_mut();
            for notification in self.log.log.borrow().history() {
                unread.remove(&notification.id);
            }
            for (notification, was_unread) in kept {
                let notification = self.numbered(notification);
                if was_unread {
                    unread.insert(notification.id);
                }
                history.push(notification);
            }
        }
        self.log.log.borrow_mut().replace_history(history);
        self.log.touch();
        Ok(())
    }

    /// Put the history [`Self::kept`] wrote back into the centre, without showing it as new
    /// banners: what the person had not seen is still unread, so the bell counts it again.
    pub fn restore_kept(
        &self,
        bytes: &[u8],
        wall_now: ui::time::SystemTime,
    ) -> Result<(), serde_json::Error> {
        let kept = super::decode_history(bytes, wall_now, ui::time::now())?;
        if kept.is_empty() {
            return Ok(());
        }
        let mut history = Vec::with_capacity(kept.len());
        {
            let mut unread = self.log.unread.borrow_mut();
            for (notification, was_unread) in kept {
                let notification = self.numbered(notification);
                if was_unread {
                    unread.insert(notification.id);
                }
                history.push(notification);
            }
        }
        self.log.log.borrow_mut().restore_history(history);
        self.log.touch();
        Ok(())
    }

    /// Also tell `tap` of each outcome as it happens: for a host that answers a notification's
    /// sender the moment the person chose, while the surface carries out its own part (opening the
    /// app).
    pub fn on_outcome(&self, tap: impl Fn(&NotificationOutcome) + 'static) {
        self.log.taps.borrow_mut().push(Rc::new(tap));
    }

    /// The host shows the banners in a surface of their own (the surface's banner feed); the
    /// desktop surface shows only the centre.
    pub fn show_banners_elsewhere(&self) {
        self.log.banners_elsewhere.set(true);
        self.log.touch();
    }

    /// Ask for the notification centre open or closed: whoever draws it takes the ask
    /// ([`Self::take_centre_ask`]).
    pub fn ask_centre(&self, open: bool) {
        self.log.centre_asked.set(Some(open));
        self.log.touch();
    }

    /// Whether the person last asked the centre open or closed since this was last called.
    pub fn take_centre_ask(&self) -> Option<bool> {
        self.log.centre_asked.take()
    }

    /// The app a row of the centre asked to open since this was last called.
    pub fn take_open_app(&self) -> Option<String> {
        self.log.open_app.borrow_mut().take()
    }

    /// What the person chose since the last call, oldest first.
    pub fn take_outcomes(&self) -> Vec<NotificationOutcome> {
        std::mem::take(&mut *self.log.outcomes.borrow_mut())
    }

    pub fn revision(&self) -> u64 {
        self.log.revision.get()
    }

    /// Notifications posted since the centre was last open that are still shown, as a banner or in
    /// the centre: the bell's count. One withdrawn or cleared is no longer news.
    pub fn unread(&self) -> usize {
        let log = self.log.log.borrow();
        let unread = self.log.unread.borrow();
        log.active()
            .iter()
            .chain(log.history())
            .filter(|notification| unread.contains(&notification.id))
            .count()
    }

    /// The person saw every notification: the centre opened or closed.
    pub fn mark_read(&self) {
        let had = !std::mem::take(&mut *self.log.unread.borrow_mut()).is_empty();
        if had {
            // What is kept between sessions says which rows were read.
            self.log.log.borrow_mut().history_changed();
            self.log.touch();
        }
    }

    /// Whether the notification `id` is one the person has not seen: what the centre's unread mark
    /// on its row says, and the same set the bell counts.
    pub fn is_unread(&self, id: u32) -> bool {
        self.log.unread.borrow().contains(&id)
    }

    /// Banners on screen and notifications retained in the centre.
    pub fn counts(&self) -> (usize, usize) {
        let log = self.log.log.borrow();
        (log.active().len(), log.history().len())
    }

    pub fn log(&self) -> Ref<'_, NotificationLog> {
        self.log.log.borrow()
    }

    /// Choose the retained notification `id` in the centre: its action runs,
    /// its app opens, or nothing can act on it any more.
    pub fn activate_history(&self, id: u32) -> HistoryActivation {
        self.host().activate_history(id)
    }

    /// Dismiss the retained notification `id` from the centre.
    pub fn dismiss_history(&self, id: u32) {
        self.host().dismiss_history(id);
    }

    /// Run the action `key` of the retained notification `id` .
    pub fn invoke_action(&self, id: u32, key: &str) {
        self.host().invoke_action(id, key);
    }

    /// Clear the centre, keeping the clear undoable for a while.
    pub fn clear_history(&self) {
        self.host().clear_history();
    }

    /// Clear every notice the shell lists, the banners still up with the ones retired into the
    /// centre: the banners retire into the centre first, so one Undo brings all of them back.
    pub fn clear_all(&self) {
        self.retire_banners();
        self.host().clear_history();
    }

    /// Bring back what the last Clear all took.
    pub fn undo_clear(&self) {
        self.host().undo_clear();
    }

    /// Whether the last Clear all can still be undone.
    pub fn can_undo_clear(&self) -> bool {
        self.log.log.borrow().can_undo_clear()
    }

    pub fn host(&self) -> &dyn NotificationHost {
        &*self.log
    }
}

#[cfg(test)]
mod unread_tests {
    use super::*;

    /// The bell counts what the person has not seen across a restart: a kept notice they never looked
    /// at is unread in the next session, and one they read stays read.
    #[test]
    fn unread_notices_stay_unread_across_a_restart() {
        let wall = ui::time::SystemTime::now();
        let before = DesktopNotifications::default();
        before.post_quiet(Notification::new("Seen", ""));
        let _ = before.take_history_dirty();
        before.mark_read();
        assert!(
            before.take_history_dirty(),
            "reading the centre is kept with it"
        );
        before.post_quiet(Notification::new("New", ""));
        assert_eq!(before.unread(), 1);
        let kept = before.kept(wall).unwrap();
        let after = DesktopNotifications::default();
        after.restore_kept(&kept, wall).unwrap();
        assert_eq!(after.counts(), (0, 2), "both rows are back in the centre");
        assert_eq!(after.unread(), 1, "only the one never seen is unread");
        let unread: Vec<_> = after
            .log()
            .history()
            .iter()
            .filter(|notice| after.is_unread(notice.id))
            .map(|notice| notice.title.clone())
            .collect();
        assert_eq!(unread, ["New"]);
    }
}

#[cfg(test)]
mod centre_tests {
    use super::*;
    use crate::centre::RemoteNotificationRoute;

    fn two() -> DesktopNotifications {
        let notifications = DesktopNotifications::default();
        for i in 0..2 {
            notifications.post(Notification::new(format!("n{i}"), "body"));
        }
        notifications
    }

    tilo_test_env::scenario! {
        fn the_centre_holds_news_and_arrivals;

        phase notifications_stay_unread_until_the_centre_opens;
        // The bell counts what arrived since the person last looked: opening the centre reads it all,
        // and one taken back is no longer news.
        {
            let notifications = two();
            assert_eq!(notifications.unread(), 2);
            // Each row says whether it is news, by the same set the bell counts: the centre's rows and
            // its header never disagree.
            let ids: Vec<u32> = notifications
                .log()
                .history()
                .iter()
                .chain(notifications.log().active())
                .map(|notification| notification.id)
                .collect();
            assert!(ids.iter().all(|id| notifications.is_unread(*id)));
            let revision = notifications.revision();
            notifications.set_centre_open(true);
            assert_eq!(notifications.unread(), 0, "opening the centre reads them");
            assert!(
                ids.iter().all(|id| !notifications.is_unread(*id)),
                "every row is read once the centre opened"
            );
            assert_ne!(notifications.revision(), revision, "the bell repaints");
            notifications.set_centre_open(false);
            let fresh = notifications.post(Notification::new("Grace renamed it", ""));
            assert_eq!(notifications.unread(), 1, "a new one is unread");
            assert!(notifications.withdraw(fresh));
            assert_eq!(notifications.unread(), 0, "a withdrawn one is not news");
        }

        phase another_devices_projection_updates_in_place_and_retires_together;
        // A notification another of the person's devices projected updates the row it already shows,
        // and its live and kept copies go together when that device is done with it.
        {
            let notifications = DesktopNotifications::default();
            let id = ContinuityNotificationId {
                epoch: [3; 16],
                token: [4; 16],
            };
            let route = RemoteNotificationRoute {
                source_device: "laptop".into(),
                source_label: "Laptop".into(),
                notification_id: id,
            };
            let mut first =
                Notification::new("New mail", "From Ada").with_app_name("Mail · From Laptop");
            first.remote_route = Some(route.clone());
            let shown = notifications.post(first);
            let mut update = Notification::new("Two new mails", "From Ada and Grace")
                .with_app_name("Mail · From Laptop");
            update.remote_route = Some(route);
            assert_eq!(
                notifications.replace_remote(&update),
                Some(shown),
                "the row it already shows takes the update"
            );
            assert_eq!(notifications.counts(), (1, 0), "one row, not two");
            assert_eq!(notifications.log().active()[0].title, "Two new mails");

            notifications.host().dismiss(shown);
            assert_eq!(notifications.counts(), (0, 1));
            assert!(notifications.retire_remote("laptop", id));
            assert_eq!(notifications.counts(), (0, 0), "the kept copy goes too");
            assert!(!notifications.is_unread(shown));
            assert!(
                !notifications.retire_remote("laptop", id),
                "nothing left to take away"
            );
            assert!(
                !notifications.retire_remote("studio", id),
                "another device's id is not this one's"
            );
        }

        phase the_shells_centre_holds_arrivals_without_opening_the_shells_panel;
        // The shell draws its own centre over the shell: a banner up when it opens goes into it, what
        // arrives joins it, and once the shell says it closed, the shell's own panel is not opened in
        // its place.
        {
            let notifications = two();
            notifications.set_shell_centre(true);
            assert!(notifications.centre_open());
            assert!(
                notifications.log().active().is_empty(),
                "the banner up went into it rather than covering it"
            );
            notifications.set_shell_centre(false);
            assert!(!notifications.centre_open());
        }

        phase a_banner_never_stands_over_the_open_centre;
        // The person opened the centre to read what it holds: no banner stands over the rows it
        // covers, what arrives meanwhile goes into the centre, and the ones that came before are rows
        // of it too — a banner is gone from the shell once the centre took it.
        {
            let notifications = two();
            notifications.set_centre_open(true);
            assert_eq!(
                notifications.log().active().len(),
                0,
                "nothing stands over the centre"
            );
            // One arriving now belongs to the rows the person is reading.
            notifications.post(Notification::new("Kaffee ist fertig", ""));
            assert!(
                notifications.log().active().is_empty(),
                "it does not become a banner"
            );
            assert!(
                notifications
                    .log()
                    .history()
                    .iter()
                    .any(|notification| notification.title == "Kaffee ist fertig"),
                "it is a row of the centre"
            );
            notifications.set_centre_open(false);
            assert!(
                notifications.log().active().is_empty(),
                "the banners the centre took stay rows of the centre"
            );
            assert!(
                notifications.log().history().len() >= 3,
                "all three are rows the person reads there"
            );
            // What arrives once it is closed is a banner again.
            notifications.post(Notification::new("Das Wasser kocht", ""));
            assert_eq!(
                notifications.log().active().len(),
                1,
                "a shell with no centre over it shows banners again"
            );
        }

        phase banners_retire_into_the_centre_and_it_closes_on_an_outside_press;
        {
            let notifications = two();
            let id = notifications.log().active()[0].id;
            notifications.host().dismiss(id);
            assert_eq!(notifications.counts(), (1, 1));
            notifications.set_centre_open(true);
            assert!(notifications.centre_open());
            notifications.set_centre_open(false);
            assert!(
                !notifications.centre_open(),
                "a centre closed no longer holds arrivals: the next one is a banner"
            );
            assert!(
                matches!(
                    notifications.take_outcomes().as_slice(),
                    [NotificationOutcome::Dismissed { answers_sender: false, .. }]
                ),
                "closing a banner with no sender answers nobody, and still says it was dismissed"
            );
        }
    }
}
