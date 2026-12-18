//! A document's save status, said in the window's bar ([`tilo_ui::window_toolbar::notify`]). A save that
//! lands within [`SAVE_STALL`] says nothing, however long it took: a document that autosaves needs no
//! "Saving…" and no "Saved". If nobody sees the window then (the document is out of sight), the surface
//! asks the host to raise a notification ([`SaveStatusSurface::take_notice`]), since the person could
//! lose work they cannot see.

use std::cell::RefCell;
use tilo_ui_base::{i18n::widget_format, i18n::widget_text};

use tilo_process_services::time::{Duration, Instant};
use tilo_ui::widget::toast::{ToastKind, Transient};
use tilo_ui::window_toolbar::{ToolbarAction, ToolbarNotice};

/// What a document's save state is, as the save status surface says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveState {
    /// Nothing to report (memory only, or nothing changed yet).
    Idle,
    Saving,
    /// The last change is stored.
    Saved,
    /// The last save failed; the text says why.
    Failed(String),
}

impl From<&crate::resource::ResourceSaveStatus> for SaveState {
    fn from(status: &crate::resource::ResourceSaveStatus) -> Self {
        use crate::resource::ResourceSaveStatus;
        match status {
            ResourceSaveStatus::Saved => Self::Saved,
            ResourceSaveStatus::Saving => Self::Saving,
            ResourceSaveStatus::Failed(reason) => Self::Failed(reason.clone()),
            ResourceSaveStatus::MemoryOnly => Self::Idle,
        }
    }
}

/// What a person did about a save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveAction {
    /// "Try again" on a save that failed or gave up waiting.
    Retry,
}

/// The bar action id of the save notice's "Try again".
pub const SAVE_RETRY_ACTION: &str = "save-status-retry";

/// How long a save may wait for the store to confirm before the surface says so in plain words and asks
/// the host to submit the changes again. Until then it says nothing: a document whose every change is a
/// CRDT operation saves continuously, and a save that is merely slow is a performance bug to fix where
/// it happens, never news for the person.
pub const SAVE_STALL: Duration = Duration::from_secs(10);
/// How long a save may stay unconfirmed before the surface stops waiting and asks the person to try
/// again: the first submission's [`SAVE_STALL`], then as long again for the retry it asked for, so the
/// retry gets the same chance before the person is asked.
pub const SAVE_GIVE_UP: Duration = Duration::from_secs(20);
/// How long a save that gave up may go unseen before the surface takes it that nobody sees the
/// document: a window in view draws in the frame its wake asks for, far sooner.
const UNSEEN_GRACE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    #[default]
    Quiet,
    Retrying,
    NotSaved,
}

/// What to tell a person who cannot see a document whose save gave up: post it as a notification whose
/// action is "Try again", and route that action to [`SaveStatusSurface::retry_from_notice`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveNotice {
    pub title: String,
    pub body: String,
    pub action: String,
}

/// A document's save status, in the window's bar (see the module).
#[derive(Debug, Default)]
pub struct SaveStatusSurface {
    state: Option<SaveState>,
    /// The reason of the failure a save has not yet ended: it stands through the retries until a save
    /// succeeds.
    failure: Option<String>,
    passing: Transient<(String, ToastKind)>,
    saving_since: Option<Instant>,
    stage: Stage,
    retry: bool,
    unseen_since: Option<Instant>,
    notified: bool,
    withdraw: bool,
    published: RefCell<Option<ToolbarNotice>>,
}

impl Drop for SaveStatusSurface {
    fn drop(&mut self) {
        if let Some(notice) = self.published.get_mut().take() {
            tilo_ui::window_toolbar::withdraw(&notice);
        }
    }
}

impl SaveStatusSurface {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Report the save state. A change says it; the same state again does nothing, so calling this
    /// every frame is fine.
    pub fn set(&mut self, state: SaveState, now: Instant) -> bool {
        if self.state.as_ref() == Some(&state) {
            return false;
        }
        let before = self.notice();
        let noticed = self.stage > Stage::Quiet;
        // The store can answer between the stall timer and the next host
        // flush. Never resubmit a change that has already settled.
        self.retry = false;
        self.saving_since = (state == SaveState::Saving).then_some(now);
        self.stage = Stage::Quiet;
        self.unseen_since = None;
        self.withdraw |= self.notified;
        self.notified = false;
        let recovered = self.failure.is_some() && state == SaveState::Saved;
        match &state {
            SaveState::Failed(reason) => self.failure = Some(reason.clone()),
            SaveState::Saving => {}
            SaveState::Saved | SaveState::Idle => self.failure = None,
        }
        self.state = Some(state);
        // Only a save the person saw waiting, or the one that ends a
        // failure, is worth confirming.
        if self.state == Some(SaveState::Saved) && (noticed || recovered) {
            self.passing
                .show((widget_text("save-status-saved"), ToastKind::Success));
        } else {
            self.passing.dismiss();
        }
        before != self.notice()
    }

    /// The save state last reported, for an app's accessibility status and automation.
    #[must_use]
    pub fn state(&self) -> Option<&SaveState> {
        self.state.as_ref()
    }

    /// Expose the latest save to a reader inspecting this window, even when
    /// the bar is quiet. This is deliberately not a live announcement on
    /// every keystroke. Keep the existing controls at their original indices.
    #[must_use]
    pub fn with_accessible_status(
        &self,
        root: Option<tilo_ui_base::a11y::AccessNode>,
    ) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::a11y::{AccessNode, Role};

        let Some(state) = self.state() else {
            return root;
        };
        let label = match state {
            SaveState::Idle => return root,
            SaveState::Failed(_) => "save-status-failed",
            SaveState::Saving if self.failure.is_some() => "save-status-failed",
            SaveState::Saving if self.stage == Stage::NotSaved => "save-status-not-saved",
            SaveState::Saving if self.stage == Stage::Retrying => "save-status-stalled",
            SaveState::Saving => "save-status-saving",
            SaveState::Saved => "save-status-saved",
        };
        let mut root = root.unwrap_or_else(|| AccessNode::new(Role::Group));
        root.children.push(
            AccessNode::new(Role::StaticText)
                .with_semantic_key("window-save-status")
                .with_name(widget_text(label)),
        );
        Some(root)
    }

    /// Move an unconfirmed save along at `now`: "Retrying…" (asking for a submission) past
    /// [`SAVE_STALL`], "Not saved" past [`SAVE_GIVE_UP`], and let a passing notice go once its time is
    /// up. Returns whether what the surface says changed.
    pub fn advance(&mut self, now: Instant) -> bool {
        let before = self.notice();
        self.passing
            .keep_while(self.stage == Stage::Retrying && self.waiting());
        self.passing.expire();
        if self.waiting() {
            let since = *self.saving_since.get_or_insert(now);
            let waited = now.saturating_duration_since(since);
            let stage = if waited >= SAVE_GIVE_UP {
                Stage::NotSaved
            } else if waited >= SAVE_STALL {
                Stage::Retrying
            } else {
                Stage::Quiet
            };
            if stage > self.stage {
                if self.stage < Stage::Retrying {
                    self.retry = true;
                }
                if stage == Stage::NotSaved {
                    // Seen only once the window is.
                    self.unseen_since = Some(now);
                    self.passing.dismiss();
                } else {
                    self.passing
                        .show_progress((widget_text("save-status-stalled"), ToastKind::Warning));
                }
                self.stage = stage;
            }
        }
        before != self.notice()
    }

    fn waiting(&self) -> bool {
        self.state == Some(SaveState::Saving) && self.failure.is_none()
    }

    /// The window was seen (it drew a frame): a save that gave up is said in place, and a notification
    /// about it would only repeat it.
    pub fn seen(&mut self) {
        if self.unseen_since.take().is_some() {
            self.withdraw |= self.notified;
            self.notified = false;
        }
    }

    /// Whether the surface asked for the record's changes to be submitted again (a save that stalled),
    /// once.
    pub fn take_retry(&mut self) -> bool {
        std::mem::take(&mut self.retry)
    }

    /// "Try again" pressed beside the save's notice in the window's bar, once: the host submits the
    /// changes again.
    pub fn take_bar_action(&mut self) -> Option<SaveAction> {
        if !tilo_ui::window_toolbar::take_notice_press(SAVE_RETRY_ACTION) {
            return None;
        }
        if self.gave_up() {
            self.wait_again();
        } else if self.failure.is_none() {
            return None;
        }
        Some(SaveAction::Retry)
    }

    /// A notification to raise about a save that gave up while nobody saw the window, once, at `now`.
    pub fn take_notice(
        &mut self,
        now: Instant,
        document: Option<&str>,
        app: &str,
    ) -> Option<SaveNotice> {
        self.advance(now);
        let unseen = self.unseen_since?;
        if self.notified || now.saturating_duration_since(unseen) < UNSEEN_GRACE {
            return None;
        }
        self.notified = true;
        let title = match document.map(str::trim).filter(|title| !title.is_empty()) {
            Some(document) => widget_format(
                "save-status-not-saved-named",
                &[("document", document.into())],
            ),
            None => widget_text("save-status-not-saved"),
        };
        Some(SaveNotice {
            title,
            body: widget_format("save-status-not-saved-notice", &[("app", app.into())]),
            action: widget_text("save-status-retry"),
        })
    }

    /// Whether a notification [`Self::take_notice`] raised should come down (the save landed or failed
    /// differently, the person tried again, or the window is in view again and says it in place), once.
    pub fn take_withdrawal(&mut self) -> bool {
        std::mem::take(&mut self.withdraw)
    }

    fn wait_again(&mut self) {
        self.saving_since = None;
        self.stage = Stage::Quiet;
        self.unseen_since = None;
        self.withdraw |= self.notified;
        self.notified = false;
    }

    /// "Try again" from the notification [`Self::take_notice`] raised: the host submits the changes
    /// again and the wait starts over.
    pub fn retry_from_notice(&mut self) {
        if self.gave_up() {
            self.wait_again();
        }
    }

    /// Whether the document has work the window should mark unsaved
    /// ([`tilo_ui::window_toolbar::ToolbarLocation::edited`]): a save that failed, or one still
    /// unconfirmed past [`SAVE_STALL`].
    #[must_use]
    pub fn shows_unsaved(&self) -> bool {
        self.failure.is_some() || (self.waiting() && self.stage != Stage::Quiet)
    }

    /// Whether the current save gave up waiting and asks the person.
    #[must_use]
    pub fn gave_up(&self) -> bool {
        self.waiting() && self.stage == Stage::NotSaved
    }

    /// The reason of the failure that stands, if any.
    #[must_use]
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// What the window's bar says of the save, if anything: a failure or a save that gave up, held with
    /// "Try again", or a passing "Saved" or "Retrying…".
    #[must_use]
    pub fn notice(&self) -> Option<ToolbarNotice> {
        let retry = || {
            ToolbarAction::new(
                SAVE_RETRY_ACTION,
                "rotate-cw",
                widget_text("save-status-retry"),
            )
        };
        if let Some(reason) = &self.failure {
            let text = format!("{}: {reason}", widget_text("save-status-failed"));
            return Some(ToolbarNotice::new(text, ToastKind::Error).action(retry()));
        }
        if self.gave_up() {
            return Some(
                ToolbarNotice::new(widget_text("save-status-not-saved"), ToastKind::Error)
                    .action(retry()),
            );
        }
        self.passing
            .get()
            .map(|(text, kind)| ToolbarNotice::new(text.clone(), *kind))
    }

    /// Keep the window's bar saying the save's notice while there is one, and take it down once there
    /// is not; call on every sync.
    pub fn publish(&self) {
        let want = self.notice();
        let mut published = self.published.borrow_mut();
        if *published == want {
            return;
        }
        if let Some(gone) = published.take() {
            tilo_ui::window_toolbar::withdraw(&gone);
        }
        if let Some(notice) = want {
            tilo_ui::window_toolbar::notify(Some(notice.clone()));
            *published = Some(notice);
        }
    }

    /// Whether the window's bar says something other than the save's notice now: a passing notice whose
    /// time is over is still up until the next [`Self::publish`].
    #[must_use]
    pub fn needs_publish(&self) -> bool {
        *self.published.borrow() != self.notice()
    }

    /// When the surface next moves along by itself: a passing notice's end, or an unconfirmed save's
    /// next stage.
    #[must_use]
    pub fn next_wake_deadline(&self) -> Option<Instant> {
        let since = self.saving_since;
        let stage = match self.stage {
            _ if !self.waiting() => None,
            Stage::Quiet => since.and_then(|t| t.checked_add(SAVE_STALL)),
            Stage::Retrying => since.and_then(|t| t.checked_add(SAVE_GIVE_UP)),
            Stage::NotSaved => self
                .unseen_since
                .filter(|_| !self.notified)
                .and_then(|t| t.checked_add(UNSEEN_GRACE)),
        };
        match (self.passing.deadline(), stage) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

#[cfg(test)]
#[path = "save_status_tests.rs"]
mod tests;
