//! Driving a mounted window's real app in a test: the root its launch builds, mounted in a native
//! [`ui_app::App`] on a fresh private profile, without running its event loop.

use ui_app::application::{ComponentRunnerInputs, MountIdentity};
use ui_app::launch::LaunchError;

use super::profile::Kept;
use ui_app::mount::{Mounted, RunMode, WindowPlan};

/// The instance a test's window mounts.
const INSTANCE: u64 = 7;

/// Drive the live window `mount` opens: the real [`ui_app::App`], which a test feeds input
/// through [`ui_app::App::surface_input`]. Its files are kept on a fresh private profile, which
/// takes each write as the window sends it.
pub fn drive_live_window<T>(
    mount: &'static dyn Mounted,
    drive: impl FnOnce(&mut ui_app::App) -> T,
) -> Result<T, LaunchError> {
    let mut app = live_window(mount)?;
    let seen = drive(&mut app);
    app.close_components();
    Ok(seen)
}

/// [`drive_live_window`] in a headless [`ui_app::headless::Driver`] of `viewport`: the window's
/// frames, its window parts and its widgets, as a test steps them.
pub fn drive_live_frames<T>(
    mount: &'static dyn Mounted,
    viewport: (u32, u32),
    drive: impl FnOnce(&mut ui_app::headless::Driver) -> T,
) -> Result<T, LaunchError> {
    let (root, inputs, author) = mounted(mount)?;
    let mut driver = ui_app::headless::Driver::for_mounted(root, viewport, inputs, author);
    Ok(drive(&mut driver))
}

/// [`drive_live_window`] with the window shown in a region of a host's scene, as the shell shows
/// an in-process app: the real app in a [`ui_app::app::EmbeddedApp`], which the drive lays out,
/// draws into its own scene and feeds input through `ui_app::app::EmbeddedApp::send_input`.
#[cfg(feature = "native")]
pub fn drive_live_embedded<T>(
    mount: &'static dyn Mounted,
    drive: impl FnOnce(&mut ui_app::app::EmbeddedApp) -> T,
) -> Result<T, LaunchError> {
    let app = live_window(mount)?;
    let mut tile = ui_app::app::EmbeddedApp::new(app, |_| {})?;
    let seen = drive(&mut tile);
    tile.app_mut().close_components();
    Ok(seen)
}

/// The window `mount` opens on a fresh private profile, mounted as a live window is.
fn live_window(mount: &'static dyn Mounted) -> Result<ui_app::App, LaunchError> {
    let (root, inputs, author) = mounted(mount)?;
    let identity = MountIdentity {
        app_id: mount.app_id().to_owned(),
        device_id: "test-device".to_owned(),
        workspace: Some(tilo_resource::fresh_uuid().to_string()),
        author,
        instance: INSTANCE,
    };
    ui_app::App::from_mounted(root, inputs, &identity, mount.behaviour())
}

/// The window's root, its runner inputs and the author it acts as, on a fresh private profile
/// the root holds for as long as it lives.
fn mounted(
    mount: &'static dyn Mounted,
) -> Result<
    (
        Box<dyn ui_app::widget::AppWidget>,
        ComponentRunnerInputs,
        tilo_actions::MemberId,
    ),
    LaunchError,
> {
    let profile = Kept::fresh()?;
    let root = profile.path().to_path_buf();
    let files = ui_app::storage::AppFiles::at(ui_app::storage::AppPaths::under(
        root.join("files"),
        mount.app_id(),
    ));
    let content = super::profile::profile_content(&root);
    let identity = MountIdentity::capture(
        mount.app_id(),
        tilo_resource::fresh_uuid().to_string(),
        INSTANCE,
    );
    let author = identity.author.clone();
    let plan = WindowPlan::new(
        identity,
        files,
        Some(content),
        RunMode::Live,
        Vec::new(),
        Vec::new(),
        &[],
        None,
        Some(profile),
    );
    let prepared = plan.build(mount, ComponentRunnerInputs::from_native_process());
    Ok((prepared.root, prepared.runner_inputs, author))
}
