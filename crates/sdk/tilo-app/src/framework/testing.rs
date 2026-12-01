//! Driving a framework app's real window in a test: the same definition and
//! component a live launch opens, mounted in a native [`ui_app::App`] on a
//! fresh private profile, without running its event loop.

use tilo_action_policy::Role;
use tilo_ui_base::permissions::MemberId;
use ui_app::application::{ApplicationOwner, ComponentRunnerInputs};
use ui_app::launch::LaunchError;

use super::app::{ResourceApp, definition, prepare_on};
use super::profile::Kept;

/// The workspace a test opens the app in. A workspace is named by a UUID: a
/// record kept in one has a route to travel on only then, and what its window
/// stores is sealed for that workspace's members.
pub const TEST_WORKSPACE: &str = "5b1f7c0e-2a84-4d63-9f51-0c8e7a4b6d92";

/// The person a test's window is for.
const AUTHOR: &str = "test-author";

/// The instance a test's window mounts.
const INSTANCE: u64 = 7;

/// Drive the window `A`'s live launch opens: the real [`ui_app::App`],
/// which a test feeds input through [`ui_app::App::surface_input`]. Its
/// records are kept in the workspace of a fresh private profile, which takes
/// each write as the window sends it.
pub fn drive_live_window<A: ResourceApp, T>(
    drive: impl FnOnce(&mut ui_app::App) -> T,
) -> Result<T, LaunchError> {
    let profile = Kept::fresh()?;
    let host = private_host::<A>(&profile)?;
    let (component, inputs) = live_window::<A>(host, profile.path())?;
    let mut app = ui_app::App::from_component(component, inputs)?;
    let seen = drive(&mut app);
    app.close_components();
    Ok(seen)
}

/// [`drive_live_window`] in a headless [`ui_app::headless::Driver`] of
/// `viewport`: the window's frames, its window parts and its widgets, as a
/// test steps them.
pub fn drive_live_frames<A: ResourceApp, T>(
    viewport: (u32, u32),
    drive: impl FnOnce(&mut ui_app::headless::Driver) -> T,
) -> Result<T, LaunchError> {
    let profile = Kept::fresh()?;
    let host = private_host::<A>(&profile)?;
    let (component, inputs) = live_window::<A>(host, profile.path())?;
    let mut driver = ui_app::headless::Driver::from_component(component, viewport, inputs)?;
    Ok(drive(&mut driver))
}

/// [`drive_live_window`] with the window shown in a region of a host's
/// scene, as the shell shows an in-process app: the real app in a
/// [`ui_app::app::EmbeddedApp`], which the drive lays out, draws into its
/// own scene and feeds input through
/// `ui_app::app::EmbeddedApp::send_input`.
#[cfg(feature = "native")]
pub fn drive_live_embedded<A: ResourceApp, T>(
    drive: impl FnOnce(&mut ui_app::app::EmbeddedApp) -> T,
) -> Result<T, LaunchError> {
    let profile = Kept::fresh()?;
    let host = private_host::<A>(&profile)?;
    let (component, inputs) = live_window::<A>(host, profile.path())?;
    let app = ui_app::App::from_component(component, inputs)?;
    let mut tile = ui_app::app::EmbeddedApp::new(app, |_| {})?;
    let seen = drive(&mut tile);
    tile.app_mut().close_components();
    Ok(seen)
}

/// The host of `A`'s window on the private `profile`, keeping its records in
/// [`TEST_WORKSPACE`] there: nothing carries them anywhere else, so the
/// window writes its own.
fn private_host<A: ResourceApp>(
    profile: &std::rc::Rc<Kept>,
) -> Result<ApplicationOwner, LaunchError> {
    ApplicationOwner::with_port(
        Some((profile.records(), true)),
        definition::<A>().app_id(),
        "test-device".into(),
        TEST_WORKSPACE,
        MemberId::person(AUTHOR),
        tilo_ui_base::permissions::SharedPermissions::default(),
        tilo_actions::ActionContext::default(),
    )
}

/// The live window `A` opens on `host`, mounted as a real window is: the
/// component, with the content store the host lends every window, and a
/// device keeping the workspace, with the person its owner, answering what
/// it asks.
fn live_window<A: ResourceApp>(
    mut host: ApplicationOwner,
    directory: &std::path::Path,
) -> Result<(ui_app::application::AppComponent, ComponentRunnerInputs), LaunchError> {
    let definition = definition::<A>();
    let prepared = prepare_on(
        &mut host,
        definition,
        INSTANCE,
        None,
        ComponentRunnerInputs::from_native_process(),
    )?;
    // The window's settings and files are the private profile's too, never the person's: a
    // window that keeps where the person was, or a file it wrote, writes it in this profile,
    // so a window another test opens reads none of it.
    let mut prepared = super::profile::in_profile(prepared, directory, definition.app_id());
    prepared
        .context
        .provide_content(super::profile::window_content(directory));
    prepared.context.provide_harness_device(
        super::harness_device::HarnessDevice::member_of(
            TEST_WORKSPACE,
            &MemberId::person(AUTHOR),
            Role::Owner,
        )
        .shown(),
    );
    let component = definition.instantiate(prepared.context, prepared.target, prepared.restore)?;
    Ok((component, prepared.runner_inputs))
}
