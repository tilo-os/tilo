//! Workspace settings as the session publishes them (`desktop:workspace-settings`), and what the
//! person chose there on its way back to the session.
//!
//! The shell draws the settings over the windows while their part is up
//! ([`Part::WorkspaceSettings`]); the session keeps what they show current and carries out every
//! choice ([`super::follow`]).

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_device_surfaces::workspace_settings::{
    Refusal, WorkspaceSettings, WorkspaceSettingsEffect,
};
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_session_core::desktop::overlays::{Overlays, Part};

use crate::i18n::t;

/// The settings' resource in the session's catalogue.
pub const WORKSPACE_SETTINGS: &str = "desktop:workspace-settings";

/// Workspace settings as the session publishes them: what they show, and the choices they take.
#[derive(tilo_resource::Row)]
#[row(
    kind = "desktop.workspace-settings",
    label = "Workspace settings",
    effects = WorkspaceSettingsEffect
)]
pub struct WorkspaceSettingsReading;

/// What the settings show and what was chosen there, shared by the session and its service.
#[derive(Default)]
struct Shown {
    settings: WorkspaceSettings,
    asked: Vec<WorkspaceSettingsEffect>,
    /// Why the workspace refused the last change, until the person puts it away.
    notice: Option<Refusal>,
}

/// Workspace settings as the session keeps them: up while their part stands over the windows.
#[derive(Clone)]
pub struct WorkspaceSettingsState {
    overlays: Overlays,
    shown: Rc<RefCell<Shown>>,
}

impl std::fmt::Debug for WorkspaceSettingsState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceSettingsState")
            .field("open", &self.is_open())
            .finish_non_exhaustive()
    }
}

impl WorkspaceSettingsState {
    /// The settings, standing in `overlays` while they are up.
    pub(crate) fn new(overlays: Overlays) -> Self {
        Self {
            overlays,
            shown: Rc::default(),
        }
    }

    /// The settings as one of the session's services.
    pub(crate) fn served(&self) -> Served {
        Served {
            state: self.clone(),
            published: None,
        }
    }

    /// Whether the settings stand over the windows.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.overlays.is_open(Part::WorkspaceSettings)
    }

    /// Put the settings up: settings already up stay as they are.
    pub(crate) fn open(&self) {
        if !self.is_open() {
            self.overlays.open(Part::WorkspaceSettings, None);
        }
    }

    /// Take the settings down.
    pub(crate) fn close(&self) {
        self.overlays.close(Part::WorkspaceSettings);
    }

    /// Show `settings`, with the note about the last refusal the person has not put away.
    pub(crate) fn show(&self, settings: WorkspaceSettings) {
        self.shown.borrow_mut().settings = settings;
    }

    /// What the settings show now, as the session last built them.
    #[must_use]
    pub fn settings(&self) -> WorkspaceSettings {
        self.reading()
    }

    /// What the settings show now, with whether they are up and the refusal's note.
    fn reading(&self) -> WorkspaceSettings {
        let shown = self.shown.borrow();
        WorkspaceSettings {
            open: self.is_open(),
            notice: shown.notice.clone(),
            ..shown.settings.clone()
        }
    }

    /// Why the workspace refused the last change the person asked for, if it has not been put
    /// away.
    #[must_use]
    pub fn notice(&self) -> Option<Refusal> {
        self.shown.borrow().notice.clone()
    }

    /// Say why the workspace refused a change: the note the settings show over the tab the person
    /// asked on, until they put it away.
    pub(crate) fn refuse(&self, notice: Refusal) {
        self.shown.borrow_mut().notice = Some(notice);
    }

    /// Say what became of a change the workspace took, in its own words: the note the settings
    /// show over the tab the person asked on.
    pub(crate) fn say(&self, said: String, done: bool) {
        self.shown.borrow_mut().notice = Some(Refusal {
            title: said,
            detail: None,
            done,
        });
    }

    /// Put the note away: what is refused after it says so again.
    pub(crate) fn dismiss_notice(&self) {
        self.shown.borrow_mut().notice = None;
    }

    /// Ask what `effect` names, as a press in the settings would.
    pub fn ask(&self, effect: WorkspaceSettingsEffect) {
        self.shown.borrow_mut().asked.push(effect);
    }

    /// The choices made since the session last asked, oldest first.
    pub(crate) fn take_asked(&self) -> Vec<WorkspaceSettingsEffect> {
        std::mem::take(&mut self.shown.borrow_mut().asked)
    }
}

/// Workspace settings as one of the session's services: their reading and their choices.
pub(crate) struct Served {
    state: WorkspaceSettingsState,
    published: Option<WorkspaceSettings>,
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<WorkspaceSettingsEffect>(
            tilo_resource::LiveRow::typed::<WorkspaceSettingsReading>(
                WORKSPACE_SETTINGS,
                t("session-resource-workspace-settings"),
            )
            .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == WORKSPACE_SETTINGS).then(|| reading(&self.state.reading()))
    }

    fn poll(&mut self) -> bool {
        let now = self.state.reading();
        if self.published.as_ref() == Some(&now) {
            return false;
        }
        self.published = Some(now);
        true
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != WORKSPACE_SETTINGS {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let effect =
            decode::<WorkspaceSettingsEffect>(&self.resources(), resource, action, arguments)?;
        if effect == WorkspaceSettingsEffect::Close {
            // The settings' own close: they leave the screen at once, as Escape takes them.
            self.state.close();
        }
        self.state.ask(effect);
        Ok(Started::Done(ActionOutput::default()))
    }
}
