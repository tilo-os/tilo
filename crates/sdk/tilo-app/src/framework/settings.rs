//! An app's typed settings, files and secrets as views reach them: from
//! their context, scoped to the app and the settings document its host gave
//! it.

#![allow(dead_code, reason = "kept for the parts that read it next")]
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use settings_model::SettingsSchema;
use tilo_ui_base::LocalState;
use ui_app::storage::{AppStorage, Settings, SettingsRevision};

/// One typed settings value, kept current while the view lives: a write
/// from this window, another window, the Settings app or another of the
/// person's devices (for [`Scope::Personal`](settings_model::Scope))
/// reaches [`Self::state`] on the next frame.
///
/// Bind controls to [`Self::state`] and write with [`Self::set`]. Settings
/// are not the document: they are not undone and never seen by
/// members.
pub struct Setting<T> {
    settings: Settings<T>,
    value: LocalState<T>,
}

impl<T> Clone for Setting<T> {
    fn clone(&self) -> Self {
        Self {
            settings: self.settings.clone(),
            value: self.value.clone(),
        }
    }
}

impl<T: SettingsSchema + Clone + PartialEq + Send + Sync> Setting<T> {
    /// The current value.
    #[must_use]
    pub fn get(&self) -> T {
        self.value.with(Clone::clone)
    }

    /// The value as state that follows every write.
    #[must_use]
    pub fn state(&self) -> LocalState<T> {
        self.value.clone()
    }

    /// Store `value`.
    ///
    /// # Errors
    ///
    /// When the document refuses it (see [`Settings::set`]); the value shown
    /// stays the stored one.
    pub fn set(&self, value: T) -> std::io::Result<()> {
        self.settings.set(&value)?;
        self.value.set(value);
        Ok(())
    }

    /// Change the stored value with `change`.
    ///
    /// # Errors
    ///
    /// As [`Self::set`].
    pub fn update(&self, change: impl FnOnce(&mut T)) -> std::io::Result<()> {
        let value = self.settings.update(change)?;
        self.value.set(value);
        Ok(())
    }

    /// The underlying settings, for code that runs off the view (a job).
    #[must_use]
    pub fn settings(&self) -> &Settings<T> {
        &self.settings
    }
}

type Refresh = Box<dyn FnMut()>;

/// The app's storage and the settings its views follow. Shared by every
/// scope of one root; the root refreshes it each sync.
pub(crate) struct ViewStorage {
    storage: AppStorage,
    followed: RefCell<Vec<(Weak<()>, Refresh)>>,
    /// This device, in a live window.
    device: Option<String>,
    /// The store of the app's records in the workspace: not in a view of a
    /// past version.
    store: Option<ui_app::resource::ResourceStore>,
    /// The workspace's emoji, as the window's views draw them.
    emoji: Option<Rc<super::emoji::WindowEmoji>>,
    /// The window's own route to the session, where it runs in one: taken while the window is
    /// constructed, the only time it can be, and handed to views built any time after.
    session: Option<::collaboration::browser_service_sessions::Client>,
}

/// What the host gives a live window beside its record. None of it reaches
/// a view of a past version.
#[derive(Default)]
pub(crate) struct Hosted {
    pub(crate) device: Option<String>,
    /// The store of the app's records in the workspace, and what the
    /// window's person may do there (`None`: a past version, where nobody
    /// edits).
    pub(crate) records: Option<(
        ui_app::resource::ResourceStore,
        Option<tilo_actions::verdicts::LivePermissions>,
    )>,
    /// The records every app of the workspace opens, and the window's wake
    /// scope, against which the workspace's emoji are registered.
    pub(crate) workspace: Option<(
        ui_app::resource::workspace::WorkspaceResources,
        tilo_process_services::wake::WakeHandle,
    )>,
    /// Wakes the window from another thread.
    pub(crate) wake: Option<tilo_process_services::wake::WakeHandle>,
}

impl ViewStorage {
    pub(crate) fn new(storage: AppStorage, hosted: Hosted, app_id: &'static str) -> Rc<Self> {
        let (store, permissions) = hosted.records.unzip();
        let emoji = hosted.workspace.map(|(records, wake)| {
            super::emoji::register(&wake, records, permissions.flatten(), app_id)
        });
        let session = ::collaboration::browser_service_sessions::Client::capture_kept(
            store
                .as_ref()
                .map(ui_app::resource::ResourceStore::home)
                .as_deref(),
        );
        Rc::new(Self {
            storage,
            followed: RefCell::default(),
            device: hosted.device,
            store,
            emoji,
            session,
        })
    }

    /// The window's own route to the session, where it runs in one.
    pub(crate) fn session(&self) -> Option<::collaboration::browser_service_sessions::Client> {
        self.session
            .as_ref()
            .map(::collaboration::browser_service_sessions::Client::another)
    }

    pub(crate) fn storage(&self) -> &AppStorage {
        &self.storage
    }

    /// The store of the app's records in the workspace; `None` in a view of
    /// a past version.
    pub(crate) fn workspace_store(&self) -> Option<&ui_app::resource::ResourceStore> {
        self.store.as_ref()
    }

    /// The workspace's records the window's views opened beside its own: each
    /// synced on its own route, so a change made anywhere else reaches the
    /// window while it is open (an emoji added draws at once).
    pub(crate) fn kept_beside(&self) -> Vec<ui_app::history_mode::HistoryOwner> {
        self.emoji
            .as_ref()
            .and_then(|emoji| emoji.kept_beside())
            .into_iter()
            .collect()
    }

    /// This device's id, in a live window.
    pub(crate) fn device(&self) -> Option<&str> {
        self.device.as_deref()
    }

    /// `T`, followed for as long as `alive` is.
    pub(crate) fn follow<T>(&self, alive: Weak<()>) -> Setting<T>
    where
        T: SettingsSchema + Clone + PartialEq + Send + Sync,
    {
        let settings = self.storage.settings::<T>();
        let mut seen: SettingsRevision = settings.revision();
        let value = LocalState::new(settings.get());
        let setting = Setting {
            settings: settings.clone(),
            value: value.clone(),
        };
        self.followed.borrow_mut().push((
            alive,
            Box::new(move || {
                let revision = settings.revision();
                if revision == seen {
                    return;
                }
                seen = revision;
                let stored = settings.get();
                if value.with(|shown| *shown != stored) {
                    value.set(stored);
                }
            }),
        ));
        setting
    }

    /// Read every followed setting whose document changed, dropping those
    /// of views that are gone, and take up the emoji a person chose.
    pub(crate) fn refresh(&self) {
        let _profile = tilo_resource::profiling::Phase::start("framework.view_storage_refresh");
        if let Some(emoji) = &self.emoji {
            emoji.settle();
        }
        // Take the list so a refresh that builds a view (a switch reacting
        // to the new value) may follow more without a reentrant borrow.
        let mut current = std::mem::take(&mut *self.followed.borrow_mut());
        current.retain_mut(|(alive, refresh)| {
            if alive.strong_count() == 0 {
                return false;
            }
            refresh();
            true
        });
        let mut list = self.followed.borrow_mut();
        current.append(&mut list);
        *list = current;
    }
}
