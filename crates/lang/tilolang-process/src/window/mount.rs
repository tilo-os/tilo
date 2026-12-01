//! The tl window's mount: the package this process runs, shown by the instance view.
//!
//! A tl window is one mount (`ui_app::mount`): the app's id, title and icon are the package's, its
//! scenarios are the package's, and its root is the instance view
//! ([`super::hosted::HostedWindow`]) — in a session the window whose instance the session's
//! tilolang host runs, without one a window running its instance in this process. Nothing of a
//! workspace record is opened: the instance keeps its own state, and the window only shows it.

use std::sync::OnceLock;

use ui::launch::{LaunchArgs, LaunchError};
use ui::mount::{MountCx, Mounted, PreparedMount};
use ui::widget::Widget;

/// The mount of the package this process runs, or was bound to by a spare window.
#[must_use]
pub fn mount() -> &'static dyn Mounted {
    static MOUNT: OnceLock<TlMount> = OnceLock::new();
    MOUNT.get_or_init(TlMount::new)
}

/// The tl window's mount. See [`mount`].
pub struct TlMount {
    id: &'static str,
    title: &'static str,
    icon: Option<&'static str>,
    scenarios: &'static [&'static str],
}

impl TlMount {
    fn new() -> Self {
        // Receivers decide each change against the surface; the launcher names the package's own
        // file (`TILO_SURFACE`), which the identity registers when the window is prepared. Without
        // a launcher (a test, a capture) the surface is generated from the same metadata here.
        register_surface();
        match (super::bound(), super::installed_bundle()) {
            (Some(bound), _) => Self {
                id: leak(&bound.app),
                title: leak(&bound.title),
                icon: bound.icon.as_deref().map(super::icon_name),
                // A spare holds no package, so it knows no scenario.
                scenarios: &[],
            },
            (None, Some(bundle)) => Self {
                id: leak(&bundle.meta.app),
                title: leak(&bundle.meta.title),
                icon: bundle.meta.icon.as_deref().map(super::icon_name),
                scenarios: scenario_names(&bundle.meta),
            },
            (None, None) => Self {
                id: super::UNBUNDLED_ID,
                title: "tilolang",
                icon: Some("code-editor"),
                scenarios: &[],
            },
        }
    }
}

impl Mounted for TlMount {
    fn app_id(&self) -> &'static str {
        self.id
    }

    fn title(&self) -> &'static str {
        self.title
    }

    fn icon(&self) -> Option<&'static str> {
        self.icon
    }

    fn kind(&self) -> &'static str {
        super::RESOURCE_TYPE
    }

    fn label(&self) -> &'static str {
        "Apps"
    }

    fn catalog(&self) -> Option<&'static ui::i18n::EmbeddedCatalog> {
        Some(&super::i18n::CATALOG)
    }

    fn scenarios(&self) -> &'static [&'static str] {
        self.scenarios
    }

    /// A capture stands on its scenario run whole: one that stopped at a step fails the capture
    /// there, in the words of the step that failed and why.
    fn scenario_input(
        &self,
        _scenario: Option<&str>,
        _driver: &mut ui::headless::Driver,
    ) -> Result<(), String> {
        super::hosted::take_stage_failure().map_or(Ok(()), Err)
    }

    fn build_root(&self, cx: &MountCx<'_>) -> Box<dyn ui::widget::AppWidget> {
        ui::framework::launch_root(cx, view(cx))
    }

    fn prepare(&self, args: &LaunchArgs) -> Result<PreparedMount, LaunchError> {
        ui::framework::prepare_mount(mount(), args)
    }
}

/// The window's view: the one whose instance its host runs, or one running its instance in this
/// process.
fn view(cx: &MountCx<'_>) -> Box<dyn Widget> {
        super::i18n::ensure();
        let hosted = super::hosted::is_hosted();
        let window = if hosted {
            Some(super::hosted::HostedWindow::new(super::hosted::window_instance()))
        } else {
            in_process(cx.me().id(), cx.workspace().unwrap_or_default(), &cx.files())
        };
        let Some(mut window) = window else {
            return ui::framework::failed(super::i18n::t("tilolang-open-failed"));
        };
        window.present_saves(cx.saves());
        // A window whose instance this process runs reaches its origins' services through the
        // connectors the device's daemon runs, over the connection the launch handed this
        // process. A hosted window's instance runs in the session's host, which has its own.
        if !hosted && cx.mode().is_live() {
            window.attach_handed_origins();
        }
        // A search hit, or an agent's `open`, shows the resource it names.
        if let Some(reveals) = window.reveals() {
            cx.on_open(move |anchor: &str| reveals.borrow_mut().push(anchor.to_owned()));
        }
    Box::new(window)
}

/// The window of the installed package for `me` in `workspace`, running its instance in this
/// process over the app's document on this device, kept in the app's data area (`files`): a
/// window without a session (`tilolang dev`, a capture). `None` when nothing is installed, or the
/// instance does not start.
fn in_process(
    me: &str,
    workspace: &str,
    files: &ui::storage::AppFiles,
) -> Option<super::hosted::HostedWindow> {
    let Some(bundle) = super::installed_bundle_shared() else {
        tracing::error!("no package is installed in this runtime");
        return None;
    };
    // The app's resources are this device's alone, under the workspace's own id: a profile names
    // its workspace by id, as a session does, so the app's access to the workspace covers its
    // route; a profile naming it by a plain name (`personal`) gets one derived, so the same
    // window kept twice is one workspace's.
    let workspace_id = tilo_failure::ignored!(
        "a workspace named by a plain name rather than its id gets one derived from that name",
        uuid::Uuid::parse_str(workspace).ok()
    )
    .unwrap_or_else(|| uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, workspace.as_bytes()));
    let storage = match files.paths().data().native_path() {
        Ok(data) => Some(data.join("tilolang")),
        Err(error) => {
            tracing::warn!(%error, "no data area for the app's document: it is kept in memory");
            None
        }
    };
    // The machine code the device's daemon compiled for this app's modules, read from the store
    // the launcher granted read-only; a module it did not compile runs on the interpreter. No
    // module is compiled in this process.
    if let Some(dir) =
        std::env::var_os(runtime_portal::process_link::COMPILED_ENV).filter(|dir| !dir.is_empty())
    {
        tilolang_tilo::runtime::engine::compiled_from(std::path::PathBuf::from(dir));
    }
    let route = crate::route_of(&bundle.meta, workspace_id, me);
    let spec = crate::hosted::Spec::new(bundle.meta.app.clone(), workspace, 1, me);
    super::hosted::HostedWindow::in_process(spec, route, bundle, storage)
        .inspect_err(|error| tracing::error!(%error, "the app's instance did not start"))
        .ok()
}

/// Register the package's committed surface when no launcher named one.
fn register_surface() {
    static SURFACE: OnceLock<()> = OnceLock::new();
    SURFACE.get_or_init(|| {
        if std::env::var_os(ui::app_surface::SURFACE_FILE_ENV).is_some() {
            return;
        }
        let Some(bundle) = super::installed_bundle() else {
            return;
        };
        match bundle.surface() {
            Ok(surface) => ui::app_surface::register_package(&bundle.meta.app, &surface),
            Err(error) => tracing::error!(%error, "the package's surface is unusable"),
        }
    });
}

/// The scenario names of `meta`, kept for the process (a mount lists them statically).
fn scenario_names(meta: &tilolang_tilo::tilolang::PackageMeta) -> &'static [&'static str] {
    static NAMES: OnceLock<std::sync::Mutex<std::collections::HashMap<String, &'static [&'static str]>>> =
        OnceLock::new();
    let mut names = NAMES
        .get_or_init(std::sync::Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    names.entry(meta.app.clone()).or_insert_with(|| {
        let leaked: Vec<&'static str> = meta
            .scenarios
            .iter()
            .map(|scenario| leak(&scenario.name))
            .collect();
        Box::leak(leaked.into_boxed_slice())
    })
}

/// `text` for as long as the process runs.
fn leak(text: &str) -> &'static str {
    Box::leak(text.to_owned().into_boxed_str())
}
