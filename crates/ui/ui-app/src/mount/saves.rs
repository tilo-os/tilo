//! A mounted window's save status (HIG §7, "Status has two homes").
//!
//! Saving is the system's job, so a window says nothing about it. The mount's root holds one
//! [`SaveStatusSurface`] and feeds it the saves its app reports through [`Saves`]: no app wires
//! it. A save that lands, however slowly, says nothing. Only a save still unconfirmed after
//! [`SAVE_STALL`](crate::SAVE_STALL) ("Couldn't save yet. Retrying…", then "Not saved" with
//! "Try again") or one that failed (an error with "Try again", held until a save succeeds) is
//! said, in the window's bar, and the save that ends either says "Saved" once.
//!
//! An app that persists outside the record it shows (a file it writes) reports those saves
//! through [`Saves`]; the same surface says them. It never shows a save pill, a "Saving…" line or
//! a "Saved" notice of its own.

use std::cell::RefCell;
use std::rc::Rc;

use tilo_process_services::time::Instant;

use crate::{SaveAction, SaveState, SaveStatusSurface};

/// Saves an app makes for itself, for the window's save status.
///
/// Report each save's state as it changes ([`Self::saving`], [`Self::saved`], [`Self::failed`]);
/// the window says nothing unless the save stalls or fails, and then offers "Try again", which
/// the app reads with [`Self::take_retry`] and answers by saving again. Clones share one report.
#[derive(Clone, Default)]
pub struct Saves(Rc<RefCell<Reported>>);

#[derive(Default)]
struct Reported {
    /// The last state reported; `None` before any.
    state: Option<SaveState>,
    /// The person asked to try the failed save again.
    retry: bool,
}

impl Saves {
    /// A save started and is not stored yet.
    pub fn saving(&self) {
        self.report(SaveState::Saving);
    }

    /// The save landed.
    pub fn saved(&self) {
        self.report(SaveState::Saved);
    }

    /// The save failed; `reason` says why, in the person's words.
    pub fn failed(&self, reason: impl Into<String>) {
        self.report(SaveState::Failed(reason.into()));
    }

    /// Report a save's state.
    pub fn report(&self, state: SaveState) {
        self.0.borrow_mut().state = Some(state);
    }

    /// Whether the person asked to try the stalled or failed save again, once. The app saves
    /// again and reports it.
    pub fn take_retry(&self) -> bool {
        std::mem::take(&mut self.0.borrow_mut().retry)
    }

    /// The state last reported, `None` before any: for automation and tests, never for a
    /// "Saving…" or "Saved" of the app's own.
    #[must_use]
    pub fn state(&self) -> Option<SaveState> {
        self.0.borrow().state.clone()
    }

    fn ask_retry(&self) {
        self.0.borrow_mut().retry = true;
    }
}

/// Whether a save in `state` is one "Try again" would submit again.
fn unsettled(state: &SaveState) -> bool {
    matches!(state, SaveState::Saving | SaveState::Failed(_))
}

/// The save status a mounted window says in its bar: the app's own [`Saves`], on one
/// [`SaveStatusSurface`].
pub struct SaveIndicator {
    surface: SaveStatusSurface,
    saves: Saves,
    /// The notification raised for a save that gave up out of sight.
    pub(crate) notices: super::save_notice::SaveNotices,
    /// The app's name, which that notification says the changes are in.
    app: &'static str,
}

impl SaveIndicator {
    /// A window's save status for `saves`, in the app called `app`.
    #[must_use]
    pub fn new(saves: Saves, app: &'static str) -> Self {
        Self {
            surface: SaveStatusSurface::new(),
            saves,
            notices: super::save_notice::SaveNotices::new(),
            app,
        }
    }

    /// The window's content with its current, inspectable save state.
    #[must_use]
    pub fn with_accessible_status(
        &self,
        root: Option<tilo_ui_base::a11y::AccessNode>,
    ) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.surface.with_accessible_status(root)
    }

    /// Keep the window's bar saying the save: its notice, and the mark on a document whose work
    /// is not yet saved.
    fn present(&self) {
        self.surface.publish();
        crate::window_toolbar::show_edited(self.surface.shows_unsaved());
    }

    /// Bring the surface up to date at `now`: the app's state, the stage of a save that waits,
    /// and a submission the surface asked for.
    fn follow(&mut self, now: Instant) {
        if let Some(state) = self.saves.state() {
            self.surface.set(state, now);
        }
        self.surface.advance(now);
        if self.surface.take_retry() {
            self.ask_retry();
        }
    }

    /// On every sync of the window: run "Try again" pressed in the window's bar, bring the
    /// surface up to `now`, and keep the bar saying it.
    pub fn sync(&mut self, now: Instant) {
        if let Some(action) = self.surface.take_bar_action() {
            self.acted(action);
        }
        self.follow(now);
        // Out of sight, a save that gave up is said by a notification, named by the document the
        // window's bar names.
        let title = crate::window_toolbar::declared()
            .and_then(|bar| bar.location)
            .map(|location| location.label);
        if self
            .notices
            .deliver(&mut self.surface, title.as_deref(), self.app, now)
        {
            self.ask_retry();
        }
        self.present();
    }

    /// The window drew a frame: the person can see what its bar says.
    pub fn seen(&mut self) {
        self.surface.seen();
    }

    /// Present the save state as it stands at `now`, forgetting how long it took to get there.
    ///
    /// Staging a capture spends wall time no person waited through (decodes, page renders, a
    /// loaded machine), and a save that waited past [`SAVE_STALL`](crate::SAVE_STALL) in it
    /// would put "Retrying…", or the "Saved" that confirms a noticed wait, into the frame — or
    /// not, depending on how fast the machine was. A save that landed says nothing, as one that
    /// landed at once; a failure still shows; a save still in flight starts its wait now.
    pub fn settle_for_capture(&mut self, now: Instant) {
        self.surface = SaveStatusSurface::new();
        self.follow(now);
        self.present();
    }

    /// Submit the app's save again, when it is unsettled.
    fn ask_retry(&self) {
        if self.saves.state().as_ref().is_some_and(unsettled) {
            self.saves.ask_retry();
        }
    }

    fn acted(&self, action: SaveAction) {
        if action == SaveAction::Retry {
            self.ask_retry();
        }
    }

    /// When the surface next moves along by itself.
    #[must_use]
    pub fn next_wake_deadline(&self) -> Option<Instant> {
        self.surface.next_wake_deadline()
    }

    /// Whether the window needs a sync for the bar to say what changed.
    #[must_use]
    pub fn needs_redraw(&self, now: Instant) -> bool {
        self.saves
            .state()
            .is_some_and(|state| self.surface.state() != Some(&state))
            || self.surface.needs_publish()
            || self.next_wake_deadline().is_some_and(|due| due <= now)
    }

    /// What the window's bar says of the save, for a test.
    #[cfg(test)]
    pub(crate) fn said(&self) -> Option<String> {
        self.surface.notice().map(|notice| notice.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SAVE_STALL;
    use tilo_process_services::time::Duration;

    fn at(t0: Instant, secs: u64) -> Instant {
        t0.checked_add(Duration::from_secs(secs)).unwrap()
    }

    fn init() {
        tilo_ui_base::i18n::I18nManager::init("en-US");
        crate::window_toolbar::notify(None);
    }

    tilo_test_env::scenario! {
        fn a_save_speaks_only_when_it_stalls_or_fails;

        phase a_save_that_lands_says_nothing_however_slow;
        {
            init();
            let t0 = tilo_process_services::time::now();
            let saves = Saves::default();
            let mut indicator = SaveIndicator::new(saves.clone(), "Probe");
            saves.saving();
            indicator.sync(at(t0, 9));
            assert_eq!(indicator.said(), None, "nothing before the stall");
            assert_eq!(crate::window_toolbar::notice(), None, "the bar is quiet");
            saves.saved();
            assert_eq!(
                indicator.said(),
                None,
                "no Saved for a save nobody waited on"
            );
            assert!(!saves.take_retry());
        }

        phase a_stalled_save_speaks_at_the_stall_and_retries_once;
        {
            init();
            let t0 = tilo_process_services::time::now();
            let saves = Saves::default();
            let mut indicator = SaveIndicator::new(saves.clone(), "Probe");
            saves.saving();
            assert!(indicator.needs_redraw(t0), "a reported save is a sync");
            indicator.sync(t0);
            assert_eq!(
                indicator.next_wake_deadline(),
                Some(at(t0, SAVE_STALL.as_secs())),
                "the window wakes at the stall, not before"
            );
            let stalled = at(t0, SAVE_STALL.as_secs());
            assert!(indicator.needs_redraw(stalled), "the due stall is a sync");
            indicator.sync(stalled);
            assert_eq!(
                crate::window_toolbar::notice().map(|notice| notice.text).as_deref(),
                Some("Couldn't save yet. Retrying…"),
                "the window's bar says it"
            );
            assert!(saves.take_retry(), "the stall submits once more");
            assert!(!saves.take_retry());
            saves.saved();
            indicator.sync(at(t0, 12));
            assert_eq!(
                indicator.said().as_deref(),
                Some("Saved"),
                "the waited-on save ends with Saved"
            );
        }
    }
}
