//! Host-supplied presentation, identity, and window behaviour shared by mounted windows and the
//! session.

use crate::application_view::{InstanceViewStore, SavedInstanceView};
use crate::launch_error::LaunchError;
use crate::resource::ResourceStore;
use crate::view::ThawError;
use std::rc::Rc;
use tilo_ui_base::permissions::MemberId;

mod runner;
pub use runner::{NativeProcess, NativeProfile};

pub use collab_types::history::InstanceId;

/// What decides a window's questions for its person: a stand-in device a harness hands the
/// window it opens.
pub type ShownDevice = Rc<
    dyn Fn(&[tilo_ui::shown_actions::ShownAction]) -> Vec<tilo_ui::shown_actions::ActionDecision>,
>;

/// Where playback stood on the device or app that handed the launch's media over: the launch
/// continues it from there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaybackHandoff {
    pub position_ms: u64,
    /// Whether playback was running and continues running here.
    pub resume_playing: bool,
    /// What the media was called where it played, when the launch's argument alone does not say (a
    /// stream's URL).
    pub title: Option<String>,
}

/// One of an app's command-line options a launch named: `--purpose number` has a value, a switch
/// such as `--debug-hit-areas` none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchOption {
    /// The option as written, with its dashes: `--purpose`.
    pub name: String,
    /// Its value; `None` for a switch.
    pub value: Option<String>,
}

/// Presentation owned by a runner.
pub struct ComponentRunnerInputs {
    /// Effective snapshot, with scale metadata describing its baked values, as when
    /// each scale builder is applied once to a fresh theme. Runners preserve its
    /// palette, custom tokens, UI scale, and motion while replacing its text factor.
    pub theme: tilo_ui_base::Theme,
    /// The single owned renderer supplies the requested text factor and font locale.
    pub text_renderer: tilo_ui_base::TextRenderer,
}

/// The runner inputs every application test draws with: the pinned font catalogue and the dark
/// theme a capture is usually taken in.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn fixture_runner_inputs() -> ComponentRunnerInputs {
    ComponentRunnerInputs {
        theme: tilo_ui_base::theme::Theme::dark(),
        text_renderer: tilo_ui_base::font_catalog::fixture_renderer(),
    }
}

impl ComponentRunnerInputs {
    /// Explicit native-runner discovery of the system's presentation settings and fonts.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_native_process() -> Self {
        let accessibility = tilo_process_services::process::environment().accessibility;
        let theme = tilo_ui_base::Theme::configured().with_a11y(
            &tilo_ui_base::a11y::A11ySettings {
                high_contrast: accessibility.high_contrast,
                reduce_motion: accessibility.reduce_motion,
                ..Default::default()
            },
            accessibility.text_scale.unwrap_or(1.0),
            accessibility.ui_scale.unwrap_or(1.0),
        );
        let mut text_renderer = tilo_ui_base::TextRenderer::new();
        text_renderer.set_text_scale(theme.text_scale);
        text_renderer.apply_typography(&theme.tokens.typography);
        Self {
            theme,
            text_renderer,
        }
    }
}

/// Who a window that keeps no record of its own is for: the app it shows, the device it runs on,
/// the workspace the launcher named, and the instance the shell asked for.
pub struct MountIdentity {
    pub app_id: String,
    pub device_id: String,
    /// The workspace the launch names, when it names one: a window of a device no person signed in
    /// on has none.
    pub workspace: Option<String>,
    pub author: MemberId,
    pub instance: InstanceId,
}

impl MountIdentity {
    /// This process's launch identity for `app_id`, stopping before any record: no store is opened,
    /// nothing is read.
    ///
    /// # Errors
    /// A package identity that is not the launch's, or a launch with no persistent profile root.
    pub fn open(app_id: &str) -> Result<Self, LaunchError> {
        let author = ::collaboration::local_user_id();
        let resolved = runner::NativeProcessEnvironment::capture().resolve(app_id, &author)?;
        Ok(Self {
            app_id: resolved.package_id,
            device_id: resolved.device_id,
            workspace: resolved.workspace_id,
            author,
            instance: tilo_ui::window_link::requested_instance().unwrap_or(resolved.instance_id),
        })
    }

    /// The identity a capture or a test window is built for: `workspace` of its own, the capture
    /// author, the capture device and `instance`.
    #[must_use]
    pub fn capture(app_id: &str, workspace: String, instance: InstanceId) -> Self {
        Self {
            app_id: app_id.to_owned(),
            device_id: "capture-device".to_owned(),
            workspace: Some(workspace),
            author: MemberId::person("capture-author"),
            instance,
        }
    }
}

/// How the window hosting a component treats its tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComponentBehaviour {
    /// After a structural rebuild, focus the first focusable field again so a filter that rebuilds
    /// the tree keeps its caret.
    pub autofocus_on_structure_change: bool,
    /// Apply the tree's [`tilo_ui_base::widget::Widget::appearance_intent`] live: scale, theme,
    /// contrast and motion follow it each tick.
    pub appearance_reconcile: bool,
    /// Withhold the window from screenshots, recordings, screen sharing and remote viewers, as
    /// [`tilo_ui::App::set_capture_protected`] does: for apps that show secrets, such as a password
    /// manager.
    pub capture_protected: bool,
    /// What the window is to the session: an ordinary app window, the session's on-screen input
    /// surface, or a sheet over the shell.
    pub window: WindowRole,
}

/// What a component's window is to the session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowRole {
    /// An app window a person opens, arranges and closes.
    #[default]
    Ordinary,
    /// The session's on-screen input surface, such as an on-screen keyboard.
    InputSurface,
    /// A sheet the shell shows over the whole screen (the power menu).
    Sheet,
}

impl ComponentBehaviour {
    /// Every behaviour off; a component spells out only what it turns on, `ComponentBehaviour {
    /// capture_protected: true, ..ComponentBehaviour::DEFAULT }`.
    pub const DEFAULT: Self = Self {
        autofocus_on_structure_change: false,
        appearance_reconcile: false,
        capture_protected: false,
        window: WindowRole::Ordinary,
    };
}

impl Default for ComponentBehaviour {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Clone)]
pub struct ComponentCloseReport {
    pub recovery: Option<SavedInstanceView>,
    pub view_error: Option<String>,
    pub view_retry: Option<Rc<InstanceViewStore>>,
    pub resource_error: Option<String>,
    pub record_retry: Option<ResourceStore>,
    /// Exact legacy owner for scoped close/retry; None keeps component close behavior.
    pub record_retry_target: Option<crate::DocumentId>,
    /// Reserved for fallible lifecycle results. Arbitrary app panics propagate.
    pub teardown_error: Option<String>,
}

impl ComponentCloseReport {
    /// Retry the same dirty canonical owner, retaining it until durability succeeds.
    pub fn retry_resource(&mut self) -> Result<(), String> {
        if let Some(records) = &self.record_retry {
            match &self.record_retry_target {
                Some(id) => records.try_flush_resource(id),
                None => records.try_flush(),
            }
            .inspect_err(|error| self.resource_error = Some(error.clone()))?;
            self.record_retry = None;
            self.record_retry_target = None;
            self.resource_error = None;
        }
        Ok(())
    }

    pub fn retry_view(&mut self) -> Result<(), ThawError> {
        let Some(store) = &self.view_retry else {
            return Ok(());
        };
        let saved = self
            .recovery
            .as_ref()
            .ok_or_else(|| ThawError::InvalidView("missing recovery envelope".into()))?;
        store
            .save(saved)
            .inspect_err(|e| self.view_error = Some(e.to_string()))?;
        self.view_error = None;
        self.view_retry = None;
        Ok(())
    }
}
