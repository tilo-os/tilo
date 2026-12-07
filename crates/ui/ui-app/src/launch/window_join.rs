//! Live window dispatch and workspace connection handoff for mounted windows.

use super::{DefinitionDispatch, LaunchArgs, LaunchError, LaunchSpec};
use crate::App;
use crate::window_link::Arriving;

/// Mounted windows own no record, so there is no early workspace join to start.
pub(super) fn start_join(_spec: &LaunchSpec, _args: &LaunchArgs) -> Option<()> {
    None
}

/// Build the live window `args` launch, without running its loop.
///
/// # Errors
/// The window's build failed, or `args` launch no live window.
pub(super) fn build_window(spec: &LaunchSpec, args: &LaunchArgs) -> Result<App, LaunchError> {
    super::dispatch_definition(spec, args)?
        .into_app()
        .ok_or_else(|| LaunchError::Operation("this launch opens no window".to_owned()))
}

static HANDED: std::sync::Mutex<Option<Result<::collaboration::HandedConnection, String>>> =
    std::sync::Mutex::new(None);

static WAS_HANDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn hand(connection: Result<::collaboration::HandedConnection, String>) {
    *HANDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(connection);
    WAS_HANDED.store(true, std::sync::atomic::Ordering::Release);
}

static REJOINS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn rejoin(connection: Result<::collaboration::HandedConnection, String>) {
    hand(connection);
    REJOINS.store(true, std::sync::atomic::Ordering::Release);
}

pub(super) fn take_rejoin() -> bool {
    REJOINS.swap(false, std::sync::atomic::Ordering::AcqRel)
}

pub(super) fn was_handed() -> bool {
    WAS_HANDED.load(std::sync::atomic::Ordering::Acquire)
}

pub(super) fn dispatch_live(
    spec: &LaunchSpec,
    args: &LaunchArgs,
    _joining: Option<()>,
    _dress: impl FnOnce(App) -> App,
) -> Option<Result<DefinitionDispatch, LaunchError>> {
    Some(super::dispatch_definition(spec, args))
}

/// Whether the window in front gives its place to rejoin another workspace.
#[must_use]
pub fn window_gives_place() -> bool {
    REJOINS.load(std::sync::atomic::Ordering::Acquire)
}

/// Whether `args` open a live window of the native component `spec`.
pub(super) fn live_native(spec: &LaunchSpec, args: &LaunchArgs) -> bool {
    spec.component_native_services && super::opens_native_window(args)
}

/// Build the live app `args` launch for a window requested by the shell.
pub(crate) fn dispatch_window(
    spec: &LaunchSpec,
    args: &LaunchArgs,
) -> Result<WindowBuild, LaunchError> {
    let args = window_args(args);
    super::dispatch_definition(spec, &args)
        .map(|dispatched| WindowBuild::Built(dispatched.into_app()))
}

pub(crate) fn dispatch_window_arrived(
    spec: &LaunchSpec,
    args: &LaunchArgs,
    _arriving: Arriving,
) -> Result<Option<App>, LaunchError> {
    let args = window_args(args);
    super::dispatch_definition(spec, &args).map(DefinitionDispatch::into_app)
}

fn window_args(args: &LaunchArgs) -> LaunchArgs {
    let mut args = args.clone();
    args.positionals = crate::window_link::requested_open().into_iter().collect();
    args
}

/// What [`dispatch_window`] built.
pub(crate) enum WindowBuild {
    Built(Option<App>),
}

impl DefinitionDispatch {
    fn into_app(self) -> Option<App> {
        match self {
            Self::Native(app) => Some(*app),
            _ => None,
        }
    }
}

/// The connection a native launch's manager joins on.
///
/// # Errors
/// The process is its own launcher and has no connection for this window.
pub(super) fn native_connection() -> Result<::collaboration::NativeConnection, LaunchError> {
    if crate::window_link::is_building() {
        return Ok(::collaboration::NativeConnection::Window(
            crate::window_link::take_collaboration(),
        ));
    }
    if !was_handed() {
        return Ok(::collaboration::NativeConnection::Launch);
    }
    let handed = HANDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    match handed {
        Some(Ok(connection)) => Ok(::collaboration::NativeConnection::Handed(connection)),
        Some(Err(why)) => Err(LaunchError::Operation(why)),
        None => Err(LaunchError::Operation(
            "this window has no connection to its workspace: its process handed one to its first \
             window only"
                .to_owned(),
        )),
    }
}
