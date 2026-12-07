//! The `AppWidget` trait — the single contract between the tilo shell and any in-process app hosted
//! inside a tile. Extends the base `Widget` trait with app-level metadata (kind, title, icon,
//! permission hint, commands).

use std::cell::RefCell;
use std::rc::Weak;
use tilo_ui_base::widget::Widget;
use tilo_ui_chrome::widget::AppKind;

/// The person's answer to [`AppProcessIntent::AllowHostShell`]: `None` until they choose, then whether
/// the device's own shell was allowed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostShellAllow {
    pub answer: Option<bool>,
}

/// A typed, device-local request from app content to shell chrome.
#[derive(Debug, Clone)]
pub enum AppProcessIntent {
    ShowWorkspaceActivity {
        resource_id: String,
        version_id: Option<[u8; 16]>,
        /// A factual app-native event that may not yet be part of the shell's CRDT record index.
        entry: Option<crate::widget::HistoryEntry>,
    },
    /// Show what an agent's task run did: History, at the run (`group`, its
    /// `runtime_collab::task_run_group`), listed as one unit with Undo for each step and for the run.
    ShowTaskRun { group: String },
    /// Open the platform search scoped to this app (or one part of it), with the query already typed.
    OpenSearch(tilo_ui_controls::widget::search_request::SearchRequest),
    /// Terminal asks for the device's own shell, which the person has not allowed on this device yet.
    AllowHostShell {
        reply: Weak<RefCell<HostShellAllow>>,
    },
}

impl AppProcessIntent {
    /// The app-native event a [`Self::ShowWorkspaceActivity`] carries.
    fn activity_entry(&self) -> Option<&crate::widget::HistoryEntry> {
        match self {
            Self::ShowWorkspaceActivity { entry, .. } => entry.as_ref(),
            _ => None,
        }
    }
}

impl PartialEq for AppProcessIntent {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                left @ Self::ShowWorkspaceActivity {
                    resource_id: left_resource,
                    version_id: left_version,
                    ..
                },
                right @ Self::ShowWorkspaceActivity {
                    resource_id: right_resource,
                    version_id: right_version,
                    ..
                },
            ) => {
                left_resource == right_resource
                    && left_version == right_version
                    && left.activity_entry() == right.activity_entry()
            }
            (Self::OpenSearch(left), Self::OpenSearch(right)) => left == right,
            (
                Self::AllowHostShell { reply: left_reply },
                Self::AllowHostShell { reply: right_reply },
            ) => Weak::ptr_eq(left_reply, right_reply),
            _ => false,
        }
    }
}

/// A lightweight icon descriptor usable before the full asset pipeline lands.
#[derive(Debug, Clone)]
pub enum IconDescriptor {
    Glyph(&'static str),
    Named(String),
}

/// An [`AppCommand::invoke`] handler.
pub type AppCommandInvoke =
    Box<dyn Fn(&mut automerge::AutoCommit, &automerge::ObjId) + Send + Sync>;

/// A command palette entry contributed by an app.
pub struct AppCommand {
    pub id: String,
    pub label: String,
    pub shortcut: Option<String>,
    pub invoke: AppCommandInvoke,
}

impl std::fmt::Debug for AppCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppCommand")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("shortcut", &self.shortcut)
            .field("invoke", &"<fn>")
            .finish()
    }
}

impl tilo_ui_base::widget::identity::AsDynWidget for dyn AppWidget {
    fn as_dyn_widget(&self) -> &dyn Widget {
        self
    }

    fn as_dyn_widget_mut(&mut self) -> &mut dyn Widget {
        self
    }
}

tilo_ui_base::draw_child_of_dyn!(AppWidget);

/// Trait every in-process app implements so the shell can host it inside a `TileContent::App`.
pub trait AppWidget: Widget {
    /// Capture app-owned local presentation alongside the ordinary View.
    fn capture_application_view(
        &self,
    ) -> Result<Option<crate::application_view::ApplicationLocalView>, crate::view::ThawError> {
        Ok(None)
    }
    /// Prepare current topology from an immutable latest-record loan.
    fn restore_application_view(
        &mut self,
        _local: &crate::application_view::ApplicationLocalView,
        _doc: &automerge::AutoCommit,
    ) -> Result<crate::application_view::ApplicationFocusRestore, crate::view::ThawError> {
        Err(crate::view::ThawError::State(
            "application-local restoration unsupported".into(),
        ))
    }
    /// Finish after ordinary View restoration and before any mount or capture.
    fn finish_application_view_restore(&mut self) -> Result<(), crate::view::ThawError> {
        Ok(())
    }

    fn app_kind(&self) -> AppKind;
    fn app_title(&self) -> &str;
    fn app_icon(&self) -> IconDescriptor;
    /// Which role permission applies to this app.
    fn permission_hint(&self) -> Option<AppKind> {
        None
    }
    /// Command-palette contributions.
    fn commands(&self) -> Vec<AppCommand> {
        vec![]
    }

    /// Framework-owned durability, delivered only after the record loan ends. Returns whether the
    /// window shows anything new of it (its bar's notice or unsaved mark): a save that lands within
    /// [`crate::save_status::SAVE_STALL`] shows nothing.
    fn resource_save_status(&mut self, _status: crate::resource::ResourceSaveStatus) -> bool {
        false
    }

    /// The workspace refused a change this record made, and the record withdrew it: the action is refused as
    /// one refused on this device is.
    fn record_refused(&mut self, _refusal: &crate::resource::ResourceRefusal) {}

    /// What the app said it did since last asked ("Added Buy milk"), for the record to hold until the
    /// workspace keeps it ([`crate::resource::ResourceStore::hold_notice`]).
    fn take_notices(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// The workspace kept what `text` says the app did: say it now.
    fn record_said(&mut self, _text: &str) {}

    /// Answer a device-owner operation from the authenticated hosting shell.
    fn device_shell_operation(
        &mut self,
        _operation: &tilo_ui_chrome::floating_surface::DeviceShellOperation,
    ) -> Result<serde_json::Value, String> {
        Err("This application has no device shell".into())
    }

    /// Handle the trusted shell owner selecting the device shell, without granting it.
    fn request_device_shell(&mut self) -> bool {
        false
    }

    /// Whether the person asked to try a failed record save again ([`crate::SaveAction::Retry`] on the
    /// [`crate::SaveStatusSurface`]), once.
    fn take_save_retry(&mut self) -> bool {
        false
    }

    /// Drain a one-shot request for shell-owned chrome.
    fn take_process_intent(&mut self) -> Option<AppProcessIntent> {
        None
    }

    /// The narrowest window this app is still usable in, in logical px: a Tilo app's compact layout, a
    /// client's `xdg_toplevel` min-size hint.
    fn min_window_width(&self) -> Option<f64> {
        tilo_ui_base::widget::minimum_window_width(self)
    }

    /// The widest window this app can fill, in logical px: a client's `xdg_toplevel` max-size hint.
    fn max_window_width(&self) -> Option<f64> {
        None
    }

    /// What a private window offers its own device: the resources and actions its API publishes, for
    /// the host to list and invoke for this device's person without publishing them to any workspace.
    fn device_local_resources(&self) -> Option<Vec<tilo_actions::ResourceSpec>> {
        None
    }

    /// Invoke one of [`Self::device_local_resources`]' actions as the window's own person, through its
    /// API.
    fn invoke_device_local_action(
        &mut self,
        address: &tilo_actions::ActionAddress,
        _arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<tilo_ui_base::widget::ResourceOperationStart, tilo_actions::ApiError> {
        Err(tilo_actions::ApiError::Unknown(address.clone()))
    }

    /// Invoke one of [`Self::device_local_resources`]' actions as `actor` (an agent or a script),
    /// or as the window's own person when `None`: the same API, with the invocation admitted for
    /// whoever asked, so an action that acts on this device's person alone is refused for anyone
    /// else. A window that keeps no such distinction answers as it does for the person.
    fn invoke_this_device_action_as(
        &mut self,
        _actor: Option<&tilo_actions::Actor>,
        address: &tilo_actions::ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<tilo_ui_base::widget::ResourceOperationStart, tilo_actions::ApiError> {
        self.invoke_device_local_action(address, arguments)
    }

    /// What an app keeping its own document publishes for the search of its window: its resources and
    /// its search providers, which its host cannot read through its widgets.
    fn window_search(&self) -> Option<WindowPublication> {
        None
    }
}

/// What a window publishes for its own search: the resources it holds and can act on, and the
/// search providers that find what it keeps.
pub struct WindowPublication {
    pub resources: Vec<tilo_actions::ResourceSpec>,
    pub providers: Vec<Box<dyn crate::search::SearchProvider>>,
}

/// A view built by newly loaded app code, with the decoders of the actions it
/// publishes. They travel together: the view encodes its actions with the new
/// code, so only the new code's decoders can read them back.
pub struct DevRoot {
    pub view: Box<dyn AppWidget>,
    pub registry: tilo_ui::tilo_actions::ActionRegistry,
}
