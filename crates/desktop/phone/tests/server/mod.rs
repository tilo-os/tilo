//! What the phone's tests add to the person's server [`test_server::Server`] stands up: Notes
//! built from the tree into a signed `.tapp`, the window a phone opens on it, and the phone that
//! joins the workspace with the ticket its person's laptop printed.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports,
    reason = "test support: a failure here is the test's failure; each test uses part of it"
)]

use std::path::{Path, PathBuf};

use tilolang_process::window::hosted::HostedWindow;
use ui::widget::Widget as _;

use crate::support;

pub use test_server::{Server, server::WORKSPACE_NAME};

/// The app the workspace runs, by the id every device and view names it: Notes.
pub const NOTES: &str = "so.tilo.notes";

/// Wait for the workspace's installation to reach the phone. The default catalogue
/// already names Notes while the phone still has no source for it.
pub fn notes_listed(
    phone: &tilo_runtime::in_process::Device,
    workspace: &str,
) -> Vec<tilo_runtime::in_process::App> {
    support::until("the phone can run Notes from the workspace", || {
        let apps = phone
            .apps(workspace)
            .map_err(|error| format!("{error:#}"))?;
        let notes = apps
            .iter()
            .find(|app| app.key == NOTES)
            .ok_or("Notes is missing")?;
        if let Some(reason) = &notes.pending {
            return Err(format!("Notes is pending: {reason}"));
        }
        Ok(apps)
    })
}

/// Notes' window joined to `workspace`, once it shows Notes' own page.
pub fn notes_window(phone: &tilo_runtime::in_process::Device, workspace: &str) -> HostedWindow {
    let mut window = notes_opened(phone, workspace);
    support::until("Notes' window shows Notes", || {
        window.update(&(), &());
        let view = window.view().ok_or("the window is not connected")?;
        match view.title() {
            Some("Notes") => Ok(()),
            other => Err(format!("the window shows {other:?}")),
        }
    });
    window
}

/// Notes' window joined to `workspace`, once it opens.
pub fn notes_opened(phone: &tilo_runtime::in_process::Device, workspace: &str) -> HostedWindow {
    support::until("the phone opens Notes, which its workspace runs", || {
        let connection = phone
            .window_connection(NOTES, workspace)
            .map_err(|error| format!("{error:#}"))?;
        tilo_phone::view::open(
            NOTES,
            workspace,
            tilo_phone::view::Records::Workspace(connection),
        )
    })
}

/// The person presses the action whose id ends with `action` in the window, as its palette
/// offers it.
pub fn press(what: &str, window: &mut HostedWindow, action: &str) {
    let offered = support::until(what, || {
        window.update(&(), &());
        let view = window.view().ok_or("the window is not connected")?;
        view.actions()
            .iter()
            .find(|offered| offered.address.action.ends_with(action))
            .map(|offered| offered.address.clone())
            .ok_or_else(|| format!("the window offers {:?}", view.actions()))
    });
    window
        .view_mut()
        .expect("the window is connected")
        // As the person's press of it, which the window was handling.
        .invoke_action(offered, None, Some(1));
    window.update(&(), &());
}

/// Whether a note stands in the window: an action its `Note` type declares, which the window
/// publishes only where a note is shown.
pub fn note_in(window: &HostedWindow) -> Result<(), String> {
    let view = window.view().ok_or("the window is not connected")?;
    let offered = view.actions();
    let stand = offered.iter().any(|offered| {
        ["retitle", "pin", "duplicate"]
            .iter()
            .any(|action| offered.address.action.ends_with(action))
    });
    if stand {
        Ok(())
    } else {
        Err(format!("the window offers {offered:?}"))
    }
}

/// The person's server with this test's phone home laid out: the daemon reads its places from the
/// process's environment once, before anything starts.
pub fn for_phone() -> (support::Home, Server) {
    let mut home = support::Home::new();
    let server = Server::start();
    home.relay(&server.relay_url());
    (home, server)
}

/// The person's laptop, serving the ticket a phone signs in with.
pub fn laptop(server: &Server) -> support::Issuing {
    support::Issuing::start(
        server.runtime.handle(),
        &server.person,
        server.entry(),
        server.workspaces(),
    )
    .expect("the laptop's ticket and endpoint are made")
}

/// A phone of the person's, signed in with the ticket their laptop printed, once it lists the
/// workspace it joined: what every test here that drives a phone starts from.
pub struct Joined {
    /// The person's laptop, which printed the ticket the phone signed in with.
    pub laptop: support::Issuing,
    pub phone: tilo_runtime::in_process::Device,
    /// What the phone lists once it joined: the person's workspaces.
    pub devices: tilo_runtime::in_process::Devices,
}

/// A phone of the person's, signed in with the ticket their laptop printed, once it lists the
/// workspace it joined.
pub fn joined(server: &Server) -> Joined {
    let laptop = laptop(server);
    let mut phone =
        tilo_runtime::in_process::Device::start(&support::profile()).expect("the phone's daemon");
    phone
        .log_in(&laptop.ticket(), "Pixel")
        .expect("the phone redeems the ticket its person's laptop printed");
    let devices = support::until("the phone lists the workspace it joined", || {
        let devices = phone.devices().map_err(|error| format!("{error:#}"))?;
        if devices
            .workspaces
            .iter()
            .any(|workspace| workspace.key == server.workspace)
        {
            Ok(devices)
        } else {
            Err(format!("{devices:?}"))
        }
    });
    Joined {
        laptop,
        phone,
        devices,
    }
}

/// Run the language this build links on the person's server, as a computer's daemon does: a
/// record's writes wait on the reactor its records were registered on, the server's.
pub fn serving_tilolang(server: &Server) {
    let tilolang = tilolang_workspace::host();
    server
        .workspaces()
        .provide_tilolang(tilolang.clone())
        .expect("the build's tilolang apps declare their surfaces");
    let _entered = server.runtime.enter();
    tilolang.records.serve(&server.workspaces());
}

/// The package `tapp` holds, installed into this test's device store: what a phone's first
/// start does with a package its APK carried, through the one installer and the verification
/// any cached install goes through. A workspace founded here starts with it, and the device
/// opens it from the install it verified.
pub fn install_on_device(tapp: &Path) {
    let bytes = std::fs::read(tapp).unwrap();
    let read = tilo_app_package::tapp::read(
        std::io::BufReader::new(bytes.as_slice()),
        &mut tilo_app_package::blobs::DiscardBlobs,
    )
    .unwrap();
    let root = hex::encode(read.meta.id.0);
    let store = package_store::PackageStore::from_env().expect("this test's package store");
    let catalog = package_store::Catalog::from_env().expect("this test's package store");
    let request = package_store::installer::Request {
        trust: package_store::installer::Trust {
            require_package_root: Some(root.clone()),
            allow_self_signed: true,
            ..package_store::installer::Trust::default()
        },
        ignore_missing_runtime: true,
        ..package_store::installer::Request::default()
    };
    // A home kept from an earlier start already has it, which is fine.
    let installed = package_store::installer::install(
        &store,
        &catalog,
        &package_store::installer::Candidate::file(tapp),
        &request,
        None,
    );
    if let Err(error) = installed
        && !matches!(error, package_store::installer::Error::AlreadyInstalled(_))
    {
        panic!("the device takes the package {root}: {error}");
    }
}

/// The tree's tilolang apps.
pub fn tl_apps() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl")
}

/// Notes' packages, built into the build: what the person's server reads the workspace's Notes
/// record through, as a device that runs Notes reads it.
pub fn notes_packages() -> tilolang_workspace::records::Packages {
    tilolang_workspace::records::built_in("so.tilo.notes")
        .unwrap()
        .expect("Notes is built in")
}

/// Notes, `apps/tl/notes`, built into a signed `.tapp` under `scratch`: the file a person installs.
pub fn notes_tapp(scratch: &Path) -> PathBuf {
    built("notes", scratch).tapp
}

/// Notes as this build compiles it, and its bundle: the app's compiled package, the payload a
/// window runs, and the signed `.tapp` a person installs.
pub fn notes(
    scratch: &Path,
) -> (
    tilolang_cli::package::BuiltApp,
    std::sync::Arc<tilolang_tilo::bundle::Bundle>,
) {
    let built = built("notes", scratch);
    let bundle = tilolang_tilo::bundle::Bundle::read(&built.payload)
        .unwrap_or_else(|error| panic!("Notes' payload is a bundle: {error}"));
    (built, std::sync::Arc::new(bundle))
}

/// `apps/tl/<app>` as this build compiles it: the app's compiled package, its payload the bundle a
/// window runs, and the signed `.tapp` a person installs.
pub fn built(app: &str, scratch: &Path) -> tilolang_cli::package::BuiltApp {
    use tilolang_cli::package::{self, BuildOptions};
    // A build writes each package's ids lock and source catalogue: it builds a copy, never the
    // tree it runs from.
    let source = scratch.join("tl");
    let dirs = tilolang_cli::package_dirs(&tl_apps().join(app), &[tl_apps()]).unwrap();
    for dir in &dirs {
        copy_tree(dir, &source.join(dir.file_name().unwrap()));
    }
    let publisher = tilolang_cli::identity_at(&scratch.join("publisher.json")).unwrap();
    let built = package::build(
        &BuildOptions {
            dir: source.join(app),
            search: vec![source.clone(), tl_apps()],
            out: scratch.join("tapps"),
            tilo_runtime: package::DEFAULT_TILO_RUNTIME.to_owned(),
            tilolang_runtime: package::default_tilolang_runtime(),
            version: "0.1.0".to_owned(),
            locked: false,
        },
        &publisher,
    )
    .unwrap_or_else(|error| panic!("{app} builds: {error}"));
    // The build answers the packages the app is made with first and the app last: the app is
    // what a person installs.
    built.last().expect("the app is built").clone()
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
