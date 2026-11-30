//! What a view reaches: the record's live state, who reads it, the run it
//! is part of and its storage. [`ViewCx`](super::ViewCx) dereferences to it.

use std::rc::{Rc, Weak};

use tilo_resource::Resource;
use tilo_ui_base::LocalState;
use ui_app::resource::ResourceSaveStatus;

use super::live::Live;
use super::scenario::{Run, RunMode};
use super::settings::{Setting, ViewStorage};

/// The record, run and storage a view works in. See the module docs.
pub struct ResourceEnv<R: Resource> {
    pub(crate) live: Live<R>,
    pub(crate) alive: Weak<()>,
    /// Who reads the view; `None` in a view of a past version.
    pub(crate) me: Option<tilo_resource::MemberId>,
    pub(crate) saved: LocalState<ResourceSaveStatus>,
    pub(crate) saves: super::saves::Saves,
    pub(crate) run: Run,
    pub(crate) storage: Rc<ViewStorage>,
    pub(crate) wake: Option<tilo_process_services::wake::WakeHandle>,
}

impl<R: Resource> Clone for ResourceEnv<R> {
    fn clone(&self) -> Self {
        Self {
            live: self.live.clone(),
            alive: self.alive.clone(),
            me: self.me.clone(),
            saved: self.saved.clone(),
            saves: self.saves.clone(),
            run: self.run.clone(),
            storage: Rc::clone(&self.storage),
            wake: self.wake.clone(),
        }
    }
}

impl<R: Resource> ResourceEnv<R> {
    /// Wakes the app from another thread — a worker's result, a socket's
    /// message — so the window syncs and draws it without waiting for
    /// input.
    pub fn waker(&self) -> tilo_process_services::wake::WakeHandle {
        self.wake.clone().unwrap_or_default()
    }

    /// Who this view is for: the member reading and acting through it.
    /// `None` in a view of a past version.
    pub fn me(&self) -> Option<&tilo_resource::MemberId> {
        self.me.as_ref()
    }

    /// Whether this view shows a past version in History mode, drawn from a
    /// frozen document. It must start no work there.
    pub fn is_past(&self) -> bool {
        self.run.mode == RunMode::Past
    }

    /// Whether the record's latest edits are durable, for automation and
    /// an accessibility status. The window already says what there is to
    /// say of saving: never show this as "Saving…" or "Saved".
    pub fn save_status(&self) -> LocalState<ResourceSaveStatus> {
        self.saved.clone()
    }

    /// The window's report of saves the app makes outside its record (a
    /// file it writes), presented with the record's own on the window's
    /// save status. See [`Saves`](super::Saves).
    pub fn saves(&self) -> super::Saves {
        self.saves.clone()
    }

    /// The workspace the window keeps its records in. `None` in a past
    /// version and where the window keeps no records in a workspace.
    pub fn workspace(&self) -> Option<String> {
        if self.is_past() {
            return None;
        }
        self.storage
            .workspace_store()
            .map(ui_app::resource::ResourceStore::home)
    }

    /// What the view is built for: a window someone uses, a past version in
    /// History, or a screenshot. Start work that reaches outside the process
    /// (an engine, a socket, a probe) only when it [is live](RunMode::is_live).
    pub fn mode(&self) -> RunMode {
        self.run.mode
    }

    /// What the window's launch named (paths, URLs). Empty for a plain
    /// start, a past version and a capture.
    pub fn launch_arguments(&self) -> &[String] {
        &self.run.launched.arguments
    }

    /// The service of type `T` the host that mounts the app in its own
    /// process lent it ([`ProcessContext::lend`](ui_app::application::ProcessContext::lend)),
    /// taken once. `None` in the app's own process, and for a past version
    /// or a capture, which start nothing.
    pub fn take_lent<S: 'static>(&self) -> Option<S> {
        if !self.run.mode.is_live() {
            return None;
        }
        self.run.launched.lent.take::<S>()
    }

    /// Whether the window is private: its record, settings and files are
    /// thrown away with the process.
    pub fn is_private(&self) -> bool {
        self.run.private
    }

    /// Whether this is a view another app's window embeds
    /// ([`ui_app::window_share`]) and not a window of its own.
    pub fn is_embedded(&self) -> bool {
        self.run.embedded
    }

    /// The app's typed settings of type `S`, kept current while this scope
    /// lives. `S` declares whether they follow the person or stay on the
    /// device ([`Scope`](settings_model::Scope)).
    pub fn settings<S>(&self) -> Setting<S>
    where
        S: settings_model::SettingsSchema + Clone + PartialEq + Send + Sync,
    {
        self.storage.follow(self.alive.clone())
    }

    /// The device this window runs on. `None` in a view of a past version.
    pub fn device(&self) -> Option<&str> {
        self.storage.device()
    }

    /// The window's own route to the session's services, where it runs in
    /// one. `None` outside a session, in a past version and in a capture.
    pub fn session(&self) -> Option<::collaboration::browser_service_sessions::Client> {
        if self.is_past() {
            return None;
        }
        self.storage.session()
    }

    /// The app's files, secrets and settings documents, as its host gave
    /// them.
    pub fn storage(&self) -> &ui_app::storage::AppStorage {
        self.storage.storage()
    }
}
