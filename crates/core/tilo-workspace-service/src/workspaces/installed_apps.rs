//! The apps a workspace runs, kept as records of the store's `workspace.apps` kind
//! ([`tilo_resource_store::apps`]): installing an app writes its record, uninstalling removes
//! it, and undoing either takes it back as any change is taken back.
//!
//! The workspace's replica decides which surface a change of an app's records is decided under,
//! and whether the app may keep its own records, from the apps it last read from the store
//! ([`tilo_peer_state::WorkspaceApps`]). It reads them again whenever the store takes in a change
//! of them, once the store's lock is let go, and the link this device serves tells them to the
//! devices that keep no store of their own.

use std::collections::BTreeMap;
use std::sync::Arc;

use collab_types::store::wire::Command;
use collab_types::store::{Cell, Resource, Value};
use tilo_peer_state::workspace_membership::{AppPayload, AppRelease};
use tilo_peer_state::{InstalledApp, WorkspaceApps};
use tilo_resource_store::apps::{self, Fields};
use tilo_resource_store::{Stamp, Store};

use serde_json::json;
use tilo_action_policy::roles::governance;
use tilo_actions::remote::ActionCallError;
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::WorkspaceId;

use super::actions::{
    Args, GovernanceCall, IF_ABSENT, PIN_APP, UNDO_APPS, UNINSTALL_APP, UNPIN_APP,
};
use super::authority::WorkspaceOp;
use super::collaboration::request_digest;
use super::{HostedWorkspace, Workspaces, system_time};
use tilo_peer_state::signed_actions::named_app;

/// A root this device confirmed, by the release of the app it is the root of: what the bring-over
/// remembers so each release is checked once.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RootedRelease {
    /// The workspace the root is of.
    workspace: String,
    /// The app whose root it is.
    app: String,
    /// The version the workspace runs and that version's package: a newer package's root types
    /// are the newer package's to make.
    version: String,
    package: String,
}

impl HostedWorkspace {
    /// Read the apps the workspace runs from its store into its replica, and decide again every
    /// change the replica set aside for them. A store that never held a record of them leaves
    /// the replica reading the apps its governance kept before the store did.
    ///
    /// The apps the replica read now, with what reading them let in, or `None` when it read these
    /// already.
    pub(super) fn read_apps(&self) -> Option<(WorkspaceApps, tilo_peer_state::AdmissionReport)> {
        let apps = self.apps_in_store()?;
        let report = self.peer().read_apps(apps.clone(), tilo_clock::wall())?;
        Some((apps, report))
    }

    /// The apps the workspace runs as its store holds them, when it ever held a record of them.
    pub(super) fn apps_in_store(&self) -> Option<WorkspaceApps> {
        let mut store = self.resources.store_mut();
        if !apps::ever_written(&store) {
            return None;
        }
        in_store(&mut store)
            .inspect_err(|error| tracing::error!(workspace = %self.workspace(), %error, "the apps the workspace runs do not read"))
            .ok()
    }
}

/// What a workspace says, in its catalogue, when an app is not in it and could not be added for
/// what was about to write its records there.
#[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
const NOT_ADDED: &str = "app-import-not-added";

/// What the workspace says when a package file another key signed would replace the version it
/// runs.
const OTHER_PUBLISHER: &str = "app-install-other-publisher";

/// What the workspace says when a package file another key signed would replace the version it
/// runs: the app, the key that signed the file, and the key the running version was signed with.
fn other_publisher(app: &str, publisher: &str, installed: &str) -> ActionCallError {
    let mut words = tilo_history::FluentArgs::new();
    words.set(
        "app",
        tilo_actions::field_type::label_of(app.rsplit('.').next().unwrap_or(app)),
    );
    words.set("key", tilo_app_package::trust::short_fingerprint(publisher));
    words.set(
        "installed",
        tilo_app_package::trust::short_fingerprint(installed),
    );
    ActionCallError::refused(crate::i18n::message(None, OTHER_PUBLISHER, &words))
}

/// The arguments of the workspace's own install of `release`, leaving a version it already runs
/// alone ([`IF_ABSENT`]): the one install an app gets before it runs in a workspace, whoever asks
/// it, from an open, a session's own apps or the import of what an app kept on a device.
#[must_use]
pub fn install_arguments(release: &AppRelease) -> serde_json::Map<String, serde_json::Value> {
    let mut argument = serde_json::Map::new();
    argument.insert("app".into(), release.app.clone().into());
    argument.insert("version".into(), release.version.clone().into());
    argument.insert("package".into(), release.package.clone().into());
    argument.insert("publisher".into(), release.publisher.clone().into());
    if !release.surface.is_empty() {
        argument.insert("surface".into(), release.surface.clone().into());
    }
    if release.dev {
        argument.insert("dev".into(), true.into());
    }
    argument.insert(IF_ABSENT.into(), true.into());
    argument
}

/// The words of "this package file is not the package the workspace recorded", in the person's
/// language.
fn other_file_words() -> String {
    crate::i18n::message(
        None,
        "app-package-file-other",
        &tilo_history::FluentArgs::new(),
    )
}

/// The words of "this package file is signed by X, not Y", in the person's language and with
/// the two keys as short fingerprints.
fn other_publisher_file_words(signed: &str, publisher: &str) -> String {
    let mut words = tilo_history::FluentArgs::new();
    words.set("signed", tilo_app_package::trust::short_fingerprint(signed));
    words.set(
        "publisher",
        tilo_app_package::trust::short_fingerprint(publisher),
    );
    crate::i18n::message(None, "app-package-file-publisher", &words)
}

/// The words a refusal the package check names in its Fluent key is shown in, in the person's
/// language; any other error is shown as it came.
fn refusal_words(error: &str) -> String {
    if error == tilo_app_package::SIGNATURE_REFUSAL_KEY
        || error == tilo_app_package::UNSIGNED_REFUSAL_KEY
    {
        let words = tilo_history::FluentArgs::new();
        crate::i18n::message(None, error, &words)
    } else {
        error.to_owned()
    }
}

/// The package file `bytes` as the workspace's `apps#install` accepts it, before anything is
/// recorded: it reads, its signature is its own publisher's, it is the package `package` names,
/// and that publisher is the release's `publisher`.
fn verified_package_file(bytes: &[u8], package: &str, publisher: &str) -> Result<(), String> {
    let tapp = tilo_app_package::tapp::read(bytes, &mut tilo_app_package::DiscardBlobs)
        .map_err(|error| format!("the package file: {error}"))?;
    if tapp.meta.root.signature.is_none() {
        return Err(tilo_app_package::UNSIGNED_REFUSAL_KEY.to_owned());
    }
    if !tilo_app_package::signature_is_own(&tapp.meta) {
        return Err(tilo_app_package::SIGNATURE_REFUSAL_KEY.to_owned());
    }
    let root = hex::encode(tapp.meta.id.0);
    if !root.eq_ignore_ascii_case(package) {
        return Err(other_file_words());
    }
    let signed_hex = hex::encode(tapp.meta.root.publisher_identity);
    if !signed_hex.eq_ignore_ascii_case(publisher) {
        return Err(other_publisher_file_words(&signed_hex, publisher));
    }
    Ok(())
}

/// The surface the package `bytes` of the package root `package` carry, with its BLAKE3
/// address: none for a package that publishes none.
fn carried_surface(bytes: &[u8], package: &str) -> Result<Option<(String, Vec<u8>)>, String> {
    let mut blobs = BTreeMap::new();
    let tapp = tilo_app_package::tapp::read(bytes, &mut blobs)
        .map_err(|error| format!("the package file: {error}"))?;
    let root = hex::encode(tapp.meta.id.0);
    if root != package {
        return Err(other_file_words());
    }
    let Some(hash) = tapp.meta.collection.entries.get("surface.json") else {
        return Ok(None);
    };
    let file = blobs
        .remove(hash)
        .ok_or("the package file names a surface.json it does not carry")?;
    collab_types::surface::SurfaceFile::compiled(&file)
        .map_err(|error| format!("the package file's surface.json: {error}"))?;
    Ok(Some((blake3::hash(&file).to_hex().to_string(), file)))
}

mod defaults;
use defaults::{InstallDefaults, eligible};

/// Defaults from the signed copy this device holds. A pending package or Flatpak has none.
///
/// # Errors
/// The package asks to change every setting and the system does not list its publisher, or the
/// package this device holds under the release's root is another publisher's.
pub(super) fn held_defaults(release: &AppRelease) -> Result<InstallDefaults, String> {
    if release.package.is_empty() || !matches!(release.payload, AppPayload::Tapp) {
        return Ok(InstallDefaults::default());
    }
    let Some(root) = package_store::layout::parse_id_hex(&release.package) else {
        return Ok(InstallDefaults::default());
    };
    let Some(held) = package_store::Catalog::from_env()
        .ok()
        .and_then(|catalog| catalog.find_package(root).ok().flatten())
    else {
        return Ok(InstallDefaults::default());
    };
    if !held
        .publisher_key_hex
        .eq_ignore_ascii_case(&release.publisher)
    {
        return Err(format!(
            "the package {} this device holds is signed by {}, not {}",
            release.package, held.publisher_key_hex, release.publisher
        ));
    }
    let text = std::fs::read_to_string(&held.manifest_path)
        .map_err(|error| format!("{}: {error}", held.manifest_path.display()))?;
    let manifest =
        tilo_app_package::Manifest::from_toml_str(&text).map_err(|error| error.to_string())?;
    let mut publisher = [0_u8; 32];
    hex::decode_to_slice(&held.publisher_key_hex, &mut publisher)
        .map_err(|error| format!("the package {}'s publisher: {error}", release.package))?;
    let settings = changes_every_setting_by(&manifest, &publisher)?;
    let hosts = if eligible(release, &manifest, &publisher) {
        // A registry row and the installed TOML alone do not prove who signed them.
        let record = package_store::integrity::read_record(
            &package_store::integrity::record_dir(&held),
            &release.app,
            &release.package,
        )
        .map_err(|error| error.to_string())?;
        if record.root.publisher_identity != publisher || record.manifest_bytes != text.as_bytes() {
            return Err(format!("{} differs from the signed package", release.app));
        }
        manifest.sandbox.net.hosts
    } else {
        Vec::new()
    };
    Ok(InstallDefaults { settings, hosts })
}

/// [`package_store::system_settings::changes_every_setting`] of `manifest`, signed by `publisher`,
/// against the publishers this device's system store lists.
fn changes_every_setting_by(
    manifest: &tilo_app_package::Manifest,
    publisher: &[u8; 32],
) -> Result<bool, String> {
    if !package_store::system_settings::declares(manifest) {
        return Ok(false);
    }
    let listed = package_store::system_settings::system_app_publishers()
        .map_err(|error| error.to_string())?;
    package_store::system_settings::changes_every_setting(manifest, publisher, &listed)
}

impl Workspaces {
    /// Defaults the workspace can give the package signed by a system publisher.
    /// The package file this host keeps decides, checked against the release's root and
    /// publisher; a release with no file, by the package this device holds
    /// ([`held_defaults`]).
    ///
    /// # Errors
    /// The package asks to change every setting and is not the system's, or its file does not
    /// read, verify or match the release.
    fn package_defaults(
        &self,
        workspace: &str,
        release: &AppRelease,
    ) -> Result<InstallDefaults, String> {
        let Some(file) = &release.file else {
            return held_defaults(release);
        };
        let bytes = self
            .app_file(workspace, file)
            .ok_or("the workspace's host could not read this package file")?;
        let tapp =
            tilo_app_package::tapp::read(bytes.as_slice(), &mut tilo_app_package::DiscardBlobs)
                .map_err(|error| format!("the package file: {error}"))?;
        let publisher = tapp.meta.publisher();
        if hex::encode(publisher) != release.publisher.to_ascii_lowercase() {
            return Err(format!(
                "the package file is signed by {}, not {}",
                hex::encode(publisher),
                release.publisher
            ));
        }
        let verified = tilo_app_package::verify(&tapp.meta, &[]);
        let manifest = verified
            .manifest()
            .ok_or_else(|| format!("the package file's signature does not verify: {verified:?}"))?;
        let settings = changes_every_setting_by(manifest, &publisher)?;
        let hosts = if eligible(release, manifest, &publisher) {
            manifest.sandbox.net.hosts.clone()
        } else {
            Vec::new()
        };
        Ok(InstallDefaults { settings, hosts })
    }

    /// The Settings the system ships changes the system's settings too; a package that asks to
    /// and is not the system's is refused here, as its device's installer refuses it. A
    /// development build gets nothing, unless it is a development build of the system's Settings
    /// its own device signed, in a development state: then the system Settings' grant, to its own
    /// id.
    fn install_defaults(
        &self,
        workspace: &str,
        app: &str,
        release: &AppRelease,
    ) -> Result<InstallDefaults, String> {
        if release.dev {
            self.dev_build_changes_every_setting(workspace, app, release)
        } else {
            self.package_defaults(workspace, release)
        }
    }

    /// Whether the development build `release`, run as `app`, is one of the system's Settings in a
    /// development state: signed by this development state's own device key
    /// ([`package_store::system_settings::dev_device`]), run under the id that key's development
    /// builds run under, and asking, in its signed package, to change every setting. `false` for
    /// any other development build, which gets nothing.
    ///
    /// # Errors
    /// Its package file does not read, verify or match the release.
    fn dev_build_changes_every_setting(
        &self,
        workspace: &str,
        app: &str,
        release: &AppRelease,
    ) -> Result<InstallDefaults, String> {
        let Some(device) = package_store::system_settings::dev_device() else {
            return Ok(InstallDefaults::default());
        };
        if !collab_types::dev_built_by(app, &release.publisher, &device) || release.file.is_none() {
            return Ok(InstallDefaults::default());
        }
        self.package_defaults(workspace, release)
    }

    /// Follow a change of the apps `hosted` runs its store took in since this last asked: its
    /// replica reads them again, the link this device serves tells them to the devices that keep
    /// no store, and the writes reading them let in are taken in as the writes before them were.
    pub(super) fn follow_apps(&self, hosted: &mut HostedWorkspace) {
        if hosted.resources.take_apps_moved() {
            self.tell_apps_written(hosted);
        }
    }

    /// Read the apps `hosted`'s store now holds and tell them to the devices on this device's
    /// link: what a change of them taken in from another does ([`Self::follow_apps`]), and what
    /// this device's own install, pin or uninstall does too — a device that writes its store
    /// here tells the devices that keep none.
    fn tell_apps_written(&self, hosted: &HostedWorkspace) {
        let Some((apps, _)) = hosted.read_apps() else {
            return;
        };
        if let Some(link) = self.inner.direct.link(hosted.workspace_id()) {
            link.tell_apps(&apps);
        }
        // The store declares the types of the versions the workspace runs now, so what was kept
        // while it ran another, or none, is taken in again.
        self.replay_soon(hosted.workspace().to_owned());
    }

    /// Tell the devices on `workspace`'s link the apps it runs, as its store holds them: what a
    /// link that starts serving it tells first.
    pub(super) fn tell_apps(&self, hosted: &HostedWorkspace) {
        if let Some(link) = self.inner.direct.link(hosted.workspace_id())
            && let Some(apps) = hosted.apps_in_store()
        {
            link.tell_apps(&apps);
        }
    }

    /// The compiled surface of the version `workspace` runs of `app`, here: the one this device
    /// runs the app with, the bytes it keeps, the one its package store holds, or the workspace's
    /// answer — asked for when it is nowhere here and waited for as long as a call waits. `None`
    /// for an app the workspace runs no version of, or a version whose surface does not come.
    ///
    /// What the store declares the app's types from: a record of it written before its surface is
    /// here is refused as a kind no surface declares.
    pub async fn running_surface(&self, workspace: &str, app: &str) -> Option<Vec<u8>> {
        let state = self.workspace(workspace).await.ok()?;
        let hash = state
            .lock()
            .await
            .peer()
            .governance()
            .app_version(app)?
            .release
            .surface;
        if hash.is_empty() {
            // A version that names no surface leaves it unknown: the package installed here says
            // what it publishes.
            return collab_types::app_surface::bytes_of(app).map(<[u8]>::to_vec);
        }
        if let Some(bytes) = crate::surfaces::kept(app, &hash) {
            // Named here, so the store declares the version's types on its next look.
            crate::surfaces::keep(&hash, &bytes);
            return Some(bytes);
        }
        // A member that has the version answers with its surface; the wait is bounded, and one
        // that does not come leaves the app's types not readable here yet.
        let _ = self.ask_surface(workspace, app, &hash).await;
        for _ in 0..40 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if let Some(bytes) = crate::surfaces::read(&hash) {
                crate::surfaces::keep(&hash, &bytes);
                return Some(bytes);
            }
        }
        None
    }

    /// Whether `workspace` runs a version of `app` now, none of it still to come.
    ///
    /// # Errors
    /// This device does not keep the workspace.
    pub(super) async fn runs_app(&self, workspace: &str, app: &str) -> Result<bool, String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let runs = state
            .lock()
            .await
            .peer()
            .governance()
            .app_version(app)
            .is_some_and(|installed| installed.release.pending.is_none());
        Ok(runs)
    }

    /// Run `app` in `workspace` before anything of it is written there: where the workspace runs
    /// no version of it, the release this device can install it at (`releases`) goes in through
    /// the workspace's own install, as this device's person, if they may add apps. Otherwise
    /// nothing of the app is written, and the reason names it.
    #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
    pub(crate) async fn runs_or_installs(
        &self,
        workspace: &str,
        app: &str,
        releases: fn(&str) -> Option<AppRelease>,
    ) -> Result<(), String> {
        if self.runs_app(workspace, app).await? {
            return Ok(());
        }
        let not_added = || {
            let mut args = tilo_history::FluentArgs::new();
            args.set("app", app.to_owned());
            crate::i18n::message(None, NOT_ADDED, &args)
        };
        let release = releases(app).ok_or_else(not_added)?;
        let args = Args::of(&tilo_actions::remote::InvokeArgument::Json(
            install_arguments(&release),
        ))
        .map_err(|error| error.to_string())?;
        let device = self.signing_device().cert.clone();
        let call = GovernanceCall {
            workspace,
            device: &device,
            #[cfg(feature = "files")]
            caller: &own_caller(&device),
            request_id: rand::random(),
            args: &args,
        };
        match self.change_app(governance::INSTALL_APP, call).await {
            Ok(_) => Ok(()),
            Err(error) => {
                tracing::info!(workspace, app, %error, "the workspace did not install an app before its records moved in");
                Err(not_added())
            }
        }
    }

    /// The one path every change to an app the workspace runs takes: run a version of it
    /// (`install-app`), keep that version or let it update again (`app.pin`, `app.unpin`), run
    /// none (`uninstall-app`), or take one of these back by the invocation it answered
    /// (`apps.undo`). `action` names the change and `call` carries its arguments and the member
    /// asking for it.
    ///
    /// It carries every rule an app change has: the caller must be a member the workspace lets
    /// install apps; an install names its release (`version`, `package`, `publisher`, `file`),
    /// or a Flatpak by its reference, and the workspace's host must keep a package file it names;
    /// a pinned version refuses an install until it is unpinned; `if_absent` installs only where
    /// the workspace runs no version, as opening an app the device holds asks. It writes the
    /// app's record in the store, writes or revokes the records grant the oldest supported build
    /// still reads (61782b0f16a), roots a new install, and answers the change's own invocation,
    /// which undo takes back by. Undo leaves the records grant as the change left it. A
    /// development build is installed with no grant at all: its grants come only from the
    /// person's consent at its first use.
    ///
    /// A pending install (a phone's default app it has not fetched yet, named by a `pending`
    /// reason on the app's record) is an `install-app` whose release names no version, package
    /// or publisher; it is the same change, and its record is written as it is given.
    pub(super) async fn change_app(
        &self,
        action: &str,
        call: GovernanceCall<'_>,
    ) -> Result<serde_json::Value, ActionCallError> {
        use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand as Command;
        let GovernanceCall {
            workspace,
            device,
            request_id,
            args,
            ..
        } = call;
        let refused = |error: &dyn std::fmt::Display| ActionCallError::refused(error.to_string());
        let state = self.workspace(workspace).await.map_err(|e| refused(&e))?;
        let now = tilo_clock::unix_now_ns();
        let op = WorkspaceOp::Govern(governance::INSTALL_APP);
        self.authorize(device, Some(&*state.lock().await), op, now)
            .map_err(|e| refused(&e))?;
        if action == UNDO_APPS {
            let invocation = args.required_text("invocation")?;
            let undone = self.undo_apps_change(workspace, invocation).await;
            let undone = undone.map_err(|e| refused(&e))?;
            self.tell_apps_written(&*state.lock().await);
            return Ok(json!({ "invocation": undone }));
        }
        // A Flatpak is named by its reference; the record its app id.
        let flatpak = args.text("flatpak")?.map(str::to_owned);
        let app = named_app(args.text("app")?, flatpak.as_deref())
            .map_err(ActionCallError::invalid_request)?;
        // A pending app is one the workspace names but runs no version of: an install of a
        // version is one it waits for, and opening the app installs it as any absent app is.
        let running_now = state
            .lock()
            .await
            .peer()
            .governance()
            .app_version(&app)
            .filter(|installed| installed.release.pending.is_none());
        let was = running_now.clone().map(|running| running.release);
        let release = match action {
            PIN_APP | UNPIN_APP => {
                let mut release = running_now
                    .ok_or_else(|| refused(&"the workspace runs no version of this app"))?
                    .release;
                release.pinned = action == PIN_APP;
                Some(release)
            }
            UNINSTALL_APP => None,
            // Opening an app installs it only where the workspace runs no version of it: the
            // version the workspace chose stays.
            _ if args.flag(IF_ABSENT)? && running_now.is_some() => {
                return Ok(json!({ "running": running_now }));
            }
            _ => Some(self.release_asked(workspace, &app, flatpak, args, running_now)?),
        };
        judged_for_caller(was, release.as_ref(), &device.device_public_key)?;
        let command = match &release {
            Some(release) => Command::InstallApp(release.clone()),
            None => Command::UninstallApp { app: app.clone() },
        };
        command
            .validate()
            .map_err(ActionCallError::invalid_request)?;
        let digest = request_digest(&("app.version", &command)).map_err(|e| refused(&e))?;
        // An app the workspace runs keeps its own records in it. One it only names, pending,
        // keeps none until it is installed. A development build is an untrusted package: the
        // install hands it nothing, and what it may do comes only from the person's ordinary
        // consent when they first use it.
        let installs_a_version = release
            .as_ref()
            .is_some_and(|release| release.pending.is_none());
        let defaults = match &release {
            Some(release) if installs_a_version => self.install_defaults(workspace, &app, release),
            _ => Ok(InstallDefaults::default()),
        }
        .map_err(|error| refused(&error))?;
        let key = self.inner.host.key.clone();
        let done = self
            .administer(
                &mut *state.lock().await,
                request_id,
                digest,
                |peer| {
                    defaults.apply_install(
                        peer,
                        device,
                        &app,
                        release.as_ref(),
                        &key,
                        system_time(now),
                    )
                },
                now,
            )
            .await
            .map_err(|e| refused(&e))?;
        let installed = release.map(|release| InstalledApp {
            release,
            installed_by: hex::encode(device.user_public_key),
            installed_at_ns: now,
        });
        let invocation = self
            .write_app_records(workspace, vec![(app.clone(), installed)], false)
            .await
            .map_err(|e| refused(&e))?;
        self.tell_apps_written(&*state.lock().await);
        if installs_a_version {
            let _ = self.root_installed(workspace, &app, None).await;
        }
        let running = state.lock().await.peer().governance().app_version(&app);
        Ok(json!({ "generation": done.generation, "running": running, "invocation": invocation }))
    }

    /// Make the root of `app`, installed in `workspace`, through `package`, the app's package as
    /// this device has it (`None` for the one this build carries): the app's actions on its whole
    /// are offered from the install on, before anyone opened it. Whether the root was made:
    /// `false` for an app the workspace runs no version of, one this build carries no package of
    /// and none was given, which is rooted where a window of it opens, and for one it could not
    /// make.
    ///
    /// A record belongs to the version a workspace runs of its app: the store declares its
    /// types from that version's surface, and installing the version grants the app its records.
    /// One the workspace runs none of is installed first where its program needs it
    /// ([`Workspaces::runs_or_installs`]); a root written before that is refused as a kind no
    /// surface declares.
    pub(crate) async fn root_installed(
        &self,
        workspace: &str,
        app: &str,
        package: Option<&crate::tl_records::Package>,
    ) -> bool {
        if !matches!(self.runs_app(workspace, app).await, Ok(true)) {
            return false;
        }
        if package.is_none()
            && !self
                .tilolang()
                .is_some_and(|tilolang| tilolang.records.built_in(app))
        {
            return false;
        }
        if let Err(error) = self.root_app(workspace, app, package).await {
            tracing::warn!(%workspace, app, %error, "an installed app's root is not made");
            return false;
        }
        true
    }

    /// Make the root of each app `workspace` runs that has none, as the bring-over of its apps
    /// makes one: a bring-over is an install, so the apps it brings in are installed here, and
    /// each app the workspace runs has its actions on its whole offered (Clocks'
    /// `add_world_clock`, Contacts' `new_contact`) though no window of it was opened.
    ///
    /// A record starts at an install or a bring-over, never at a read: a device that does not
    /// keep `workspace` reads a read and makes nothing, and two devices making one root before
    /// they sync would add what the app's first setup adds twice. Each release of an app is
    /// confirmed once on this device, so a bring-over already made is not made again.
    pub(super) async fn root_brought_over(&self, workspace: &str) {
        let Some(workspace_id) = WorkspaceId::parse(workspace) else {
            return;
        };
        if !self.hosts_here(workspace_id).await {
            return;
        }
        let Ok(versions) = self.app_versions(workspace).await else {
            return;
        };
        for installed in versions {
            self.root_release(workspace, installed.release).await;
        }
    }

    /// Make the root of `release`'s app in `workspace`, once: a release this device confirmed
    /// keeps its root without the record opened again, and one the workspace names but runs no
    /// version of has nothing to root yet.
    async fn root_release(&self, workspace: &str, release: AppRelease) {
        if release.pending.is_some() {
            return;
        }
        let release_rooted = RootedRelease {
            workspace: workspace.to_owned(),
            app: release.app.clone(),
            version: release.version,
            package: release.package,
        };
        if self
            .inner
            .roots_confirmed
            .lock_recover()
            .contains(&release_rooted)
        {
            return;
        }
        if self
            .root_installed(workspace, &release_rooted.app, None)
            .await
        {
            self.inner
                .roots_confirmed
                .lock_recover()
                .insert(release_rooted);
        }
    }

    /// The version of `app` an install asks to run, `args` naming it (`flatpak` its reference,
    /// for a Flatpak): refused while the workspace keeps the version it `running` at, and for a
    /// package file the workspace's host does not have.
    fn release_asked(
        &self,
        workspace: &str,
        app: &str,
        flatpak: Option<String>,
        args: &Args,
        running: Option<InstalledApp>,
    ) -> Result<AppRelease, ActionCallError> {
        let refused = |error: &dyn std::fmt::Display| ActionCallError::refused(error.to_string());
        // The key the version the workspace runs was signed with: a package file another key
        // signed is another app under the same name.
        let installed_key = running
            .as_ref()
            .map(|running| &running.release)
            .filter(|release| release.pending.is_none() && !release.publisher.is_empty())
            .map(|release| release.publisher.clone());
        if let Some(kept) = running.filter(|running| running.release.pinned) {
            return Err(refused(&format!(
                "the workspace keeps version {} of this app: unpin it first",
                kept.release.version
            )));
        }
        // A pending install names no version, package or publisher: the reason stands where the
        // version would, and says why the workspace runs none of the app yet.
        if let Some(reason) = args.text("pending")? {
            return Ok(AppRelease {
                app: app.to_owned(),
                pending: Some(reason.to_owned()),
                ..AppRelease::default()
            });
        }
        // A Flatpak names neither a package nor a publisher: its reference is its payload.
        let (package, publisher, payload) = match flatpak {
            Some(reference) => (
                String::new(),
                String::new(),
                AppPayload::Flatpak { reference },
            ),
            None => (
                args.required_text("package")?.to_owned(),
                args.required_text("publisher")?.to_owned(),
                AppPayload::Tapp,
            ),
        };
        let file = args.text("file")?.map(str::to_owned);
        let dev = args.flag("dev")?;
        // A file someone was handed updates the app only when the key that signed the installed
        // version signed it too: anyone can sign a package naming any app. A registry's offer
        // (no file) answers for its own key changes, and a developer's `tilolang run` swap is
        // their own build, said so in every window.
        if file.is_some()
            && !dev
            && let Some(installed) = installed_key
            && !installed.eq_ignore_ascii_case(&publisher)
        {
            return Err(other_publisher(app, &publisher, &installed));
        }
        // Members fetch the file from this host: it must be here first.
        if file
            .as_ref()
            .is_some_and(|file| !self.keeps_app_file(workspace, file))
        {
            return Err(refused(
                &"the workspace's host does not have this package file: hand it over with `upload-app-file` first",
            ));
        }
        let named = args.text("surface")?.unwrap_or_default();
        let surface = match &file {
            // A version with a package file runs the surface that file carries: the workspace
            // judges the app's writes by it, so it is kept here before the version is recorded.
            Some(file) => {
                let bytes = self.app_file(workspace, file).ok_or_else(|| {
                    refused(&"the workspace's host could not read this package file")
                })?;
                verified_package_file(&bytes, &package, &publisher)
                    .map_err(|error| refused(&refusal_words(&error)))?;
                let carried = carried_surface(&bytes, &package).map_err(|error| refused(&error))?;
                let hash = carried
                    .as_ref()
                    .map(|(hash, _)| hash.as_str())
                    .unwrap_or_default();
                if !named.is_empty() && named != hash {
                    return Err(refused(&format!(
                        "the package file carries surface `{hash}`, not `{named}`"
                    )));
                }
                if let Some((hash, bytes)) = &carried {
                    crate::surfaces::keep(hash, bytes);
                }
                hash.to_owned()
            }
            // A version that publishes no surface names none. The release is safe without a file:
            // every device installs the package root and publisher it names from a registry and
            // checks both before running it, so a record naming another pair only fails to
            // install there.
            None => named.to_owned(),
        };
        Ok(AppRelease {
            app: app.to_owned(),
            version: args.required_text("version")?.to_owned(),
            surface,
            package,
            publisher,
            file,
            dev,
            payload,
            ..AppRelease::default()
        })
    }

    /// The apps `workspace` runs, as a person lists them: each one's name and version, the short
    /// fingerprint of the key that signed it, and whether that publisher is verified
    /// ([`publisher_verified`]). Judged now, on this device, against the workspace's trust list as
    /// it stands: a claim stored with the release would go stale while devices run different
    /// builds. A Flatpak names no key, and an app the workspace names without running it yet is
    /// left out.
    ///
    /// # Errors
    /// The workspace is not held here.
    pub(super) async fn installed_listing(
        &self,
        workspace: &str,
    ) -> Result<serde_json::Value, String> {
        let running = self
            .app_versions(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let (attestors, revoked) = self
            .package_trust(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let trust = Trust::of(attestors, revoked);
        let catalog = package_store::Catalog::from_env().ok();
        let mut apps: Vec<serde_json::Value> = running
            .into_iter()
            .filter(|installed| installed.release.pending.is_none())
            .map(|installed| {
                let release = installed.release;
                let held = catalog
                    .as_ref()
                    .and_then(|catalog| catalog.find(&release.app).ok().flatten());
                // The name its package gives itself, where this device holds it.
                let name = held
                    .as_ref()
                    .and_then(|held| std::fs::read_to_string(&held.manifest_path).ok())
                    .and_then(|text| {
                        tilo_failure::ignored!(
                            "a manifest this device cannot read gives no name: the app's id names it",
                            tilo_app_package::Manifest::from_toml_str(&text)
                        )
                        .ok()
                    })
                    .and_then(|manifest| manifest.package.name)
                    .unwrap_or_else(|| package_store::display_name_for_package_id(&release.app));
                let tapp = matches!(release.payload, AppPayload::Tapp);
                let verified = !tapp
                    || publisher_verified(&release, &trust, |file| self.app_file(workspace, file));
                json!({
                    "app": release.app,
                    "name": name,
                    "version": release.version,
                    "key": if tapp {
                        tilo_app_package::trust::short_fingerprint(&release.publisher)
                    } else {
                        String::new()
                    },
                    "verified": verified,
                    "pinned": release.pinned,
                    "dev": release.dev,
                })
            })
            .collect();
        apps.sort_by_key(|app| app["name"].as_str().unwrap_or_default().to_lowercase());
        Ok(json!({ "apps": apps }))
    }

    /// Write each of `apps` as the record of the app it names: the version it runs, or, with
    /// `None`, no version, which removes the record. Written as this device's person, in one
    /// action, as the workspace's `install-app` or `uninstall-app`. An app with no record is
    /// uninstalled already. Answers the invocation, which undo takes back by. With `only_absent`,
    /// a version is written only for an app the store holds no record of yet: what a founding
    /// writes, so an app someone installed while it waited for its keys keeps the version it runs.
    ///
    /// # Errors
    /// The workspace is not held here, or it or its store refused the write.
    pub(crate) async fn write_app_records(
        &self,
        workspace: &str,
        apps: Vec<(String, Option<InstalledApp>)>,
        only_absent: bool,
    ) -> Result<String, String> {
        self.keep_apps_change(workspace, |store, stamp| {
            apps_command(store, &apps, stamp, only_absent)
        })
        .await
    }

    /// Take back `invocation`, an install or uninstall of `workspace`'s apps, as this device's
    /// person: the apps it changed run as they did before it. Answers the undo's own invocation.
    ///
    /// # Errors
    /// The workspace is not held here, or it or its store refused the undo.
    pub(crate) async fn undo_apps_change(
        &self,
        workspace: &str,
        invocation: &str,
    ) -> Result<String, String> {
        self.keep_apps_change(workspace, |_, stamp| {
            Some(Command::Undo {
                invocation: invocation.to_owned(),
                stamp: Stamp {
                    undoes: Some(invocation.to_owned()),
                    ..stamp(apps::INSTALL)
                },
            })
        })
        .await
    }

    /// Keep the change of `workspace`'s apps `command_of` drafts against its store, stamped by
    /// the stamp it is handed for a verb, as this device's person: none where it drafts none.
    /// Answers its invocation.
    async fn keep_apps_change(
        &self,
        workspace: &str,
        command_of: impl Fn(&Store, &dyn Fn(&str) -> Stamp) -> Option<Command> + Send + Sync,
    ) -> Result<String, String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let device = self.signing_device();
        let invoker = hex::encode(device.cert.user_public_key);
        let invocation = uuid::Uuid::new_v4().to_string();
        let moment = tilo_clock::unix_now_ms();
        let stamp = |verb: &str| Stamp {
            verb: verb.to_owned(),
            invoker: invoker.clone(),
            invocation: invocation.clone(),
            moment,
            ..Stamp::default()
        };
        let (device, command_of, stamp) = (&device, &command_of, &stamp);
        super::wanted_keys::write_with_keys(&state, move |mut hosted| async move {
            let command = command_of(&self.store_of(&mut hosted), stamp);
            let Some(command) = command else {
                return Ok(());
            };
            let writes = tilo_resource_store::wire::draft(&mut self.store_of(&mut hosted), command)
                .map_err(|refused| refused.error.to_string())?;
            if writes.is_empty() {
                return Ok(());
            }
            self.keep_writes(hosted, Arc::clone(device), apps::APP, writes, None)
                .await
                .map(drop)
        })
        .await?;
        Ok(invocation)
    }
}

/// Whether the device whose key is `caller` may change an app's record from `was` to `release`:
/// a development build is its own device's to install or change, as every holder judges its
/// record by the device that writes it ([`apps::judge`]); the same rule, asked of the device that
/// called.
fn judged_for_caller(
    was: Option<AppRelease>,
    release: Option<&AppRelease>,
    caller: &[u8; 32],
) -> Result<(), ActionCallError> {
    let Some(release) = release else {
        return Ok(());
    };
    let record = |release: AppRelease| {
        fields_of(&InstalledApp {
            release,
            installed_by: String::new(),
            installed_at_ns: 0,
        })
    };
    apps::judge(
        was.map(record).as_ref(),
        Some(&record(release.clone())),
        caller,
    )
    .map_err(|refusal| ActionCallError::refused(super::resources::refused_words(&refusal)))
}

/// The one command that writes `apps` into `store`'s app records, each verb `stamp` notes, or
/// none when it writes nothing.
fn apps_command(
    store: &Store,
    apps: &[(String, Option<InstalledApp>)],
    stamp: &dyn Fn(&str) -> Stamp,
    only_absent: bool,
) -> Option<Command> {
    let commands: Vec<Command> = apps
        .iter()
        .filter_map(|(app, installed)| {
            let id = apps::id_of(app);
            let present = store.index().get(apps::KIND, &id).is_some();
            match installed {
                Some(_) if only_absent && present => None,
                Some(installed) => Some(Command::Put {
                    kind: apps::KIND.to_owned(),
                    id,
                    resource: Resource {
                        readers: collab_types::EVERY_MEMBER.to_owned(),
                        parent: None,
                        order: None,
                        fields: fields_of(installed),
                        read: None,
                    },
                    stamp: stamp(apps::INSTALL),
                }),
                None => present.then(|| Command::Remove {
                    kind: apps::KIND.to_owned(),
                    id,
                    stamp: stamp(apps::UNINSTALL),
                }),
            }
        })
        .collect();
    match <[Command; 1]>::try_from(commands) {
        Ok([command]) => Some(command),
        Err(commands) if commands.is_empty() => None,
        Err(commands) => Some(Command::Batch(commands)),
    }
}

/// The apps `store` holds the records of, at the heads it holds them at.
fn in_store(store: &mut Store) -> Result<WorkspaceApps, String> {
    let records = apps::read(store)?;
    let mut heads: Vec<[u8; 32]> = store
        .index()
        .documents()
        .filter(|doc| apps::holds_records(doc))
        .filter_map(|doc| store.index().heads(doc))
        .flatten()
        .map(|head| head.0)
        .collect();
    heads.sort_unstable();
    let mut running = BTreeMap::new();
    let mut ran: BTreeMap<String, Vec<AppRelease>> = BTreeMap::new();
    for (now, versions) in records.values() {
        // An app uninstalled since ran all the same: a change of its records is set aside, never
        // refused.
        for release in versions.iter().filter_map(installed_of) {
            let releases = ran.entry(release.release.app.clone()).or_default();
            releases.retain(|earlier| *earlier != release.release);
            releases.push(release.release);
        }
        if let Some(installed) = now.as_ref().and_then(installed_of) {
            running.insert(installed.release.app.clone(), installed);
        }
    }
    Ok(WorkspaceApps::new(running, ran).at(heads))
}

/// The app version `fields`, an app's record, names: none where it names no app.
fn installed_of(fields: &Fields) -> Option<InstalledApp> {
    let app = apps::text(fields, apps::ID);
    if app.is_empty() {
        return None;
    }
    let file = apps::text(fields, apps::FILE);
    let flatpak = apps::text(fields, apps::FLATPAK);
    let pending = apps::text(fields, apps::PENDING);
    Some(InstalledApp {
        release: AppRelease {
            app,
            version: apps::text(fields, apps::VERSION),
            surface: apps::text(fields, apps::SURFACE),
            package: apps::text(fields, apps::PACKAGE),
            publisher: apps::text(fields, apps::PUBLISHER),
            file: (!file.is_empty()).then_some(file),
            dev: apps::flag(fields, apps::DEV),
            pinned: apps::flag(fields, apps::PINNED),
            payload: if flatpak.is_empty() {
                AppPayload::Tapp
            } else {
                AppPayload::Flatpak { reference: flatpak }
            },
            pending: (!pending.is_empty()).then_some(pending),
        },
        installed_by: apps::text(fields, apps::INSTALLED_BY),
        installed_at_ns: u64::try_from(apps::number(fields, apps::INSTALLED_AT))
            .unwrap_or_default(),
    })
}

/// The record of `installed`.
fn fields_of(installed: &InstalledApp) -> Fields {
    let release = &installed.release;
    let text = |value: &str| Cell::from(Value::Text(value.to_owned()));
    let mut fields = BTreeMap::from([
        (apps::ID.to_owned(), text(&release.app)),
        (apps::VERSION.to_owned(), text(&release.version)),
        (apps::INSTALLED_BY.to_owned(), text(&installed.installed_by)),
        (
            apps::INSTALLED_AT.to_owned(),
            Cell::from(Value::Int(
                i64::try_from(installed.installed_at_ns).unwrap_or(i64::MAX),
            )),
        ),
    ]);
    for (field, value) in [
        (apps::SURFACE, release.surface.as_str()),
        (apps::PACKAGE, release.package.as_str()),
        (apps::PUBLISHER, release.publisher.as_str()),
        (apps::FILE, release.file.as_deref().unwrap_or_default()),
    ] {
        if !value.is_empty() {
            fields.insert(field.to_owned(), text(value));
        }
    }
    if let AppPayload::Flatpak { reference } = &release.payload {
        fields.insert(apps::FLATPAK.to_owned(), text(reference));
    }
    if let Some(reason) = &release.pending {
        fields.insert(apps::PENDING.to_owned(), text(reason));
    }
    for (field, set) in [(apps::DEV, release.dev), (apps::PINNED, release.pinned)] {
        if set {
            fields.insert(field.to_owned(), Cell::from(Value::Bool(true)));
        }
    }
    fields
}

/// The trust a workspace keeps for packages, as verifying a package takes it.
pub(super) struct Trust {
    attestors: Vec<tilo_app_package::trust::TrustedAttestor>,
    revoked: tilo_app_package::RevocationList,
    /// The publishers the system this device runs ships its own apps from.
    system: Vec<[u8; 32]>,
}

impl Trust {
    pub(super) fn of(
        attestors: Vec<tilo_peer_state::TrustAttestor>,
        revoked: Vec<tilo_peer_state::RevokedPublisher>,
    ) -> Self {
        Self {
            attestors: attestors
                .into_iter()
                .filter_map(|attestor| {
                    Some(tilo_app_package::trust::TrustedAttestor {
                        scope: tilo_app_package::trust::AttestorScope::parse(&attestor.scope)
                            .ok()?,
                        id: attestor.id,
                        pubkey_hex: attestor.pubkey_hex,
                    })
                })
                .collect(),
            revoked: tilo_app_package::RevocationList {
                revoked: revoked
                    .into_iter()
                    .map(|key| tilo_app_package::trust::RevokedKey {
                        pubkey_hex: key.pubkey_hex,
                        reason: key.reason,
                    })
                    .collect(),
            },
            system: package_store::system_settings::system_app_publishers().unwrap_or_default(),
        }
    }
}

/// Whether someone the workspace trusts vouches for the publisher of `release`, a package: a
/// version a registry offered (no file), which the registry reviewed; one signed by a publisher
/// the system ships its own apps from; or a file a trusted attestor signed for. A package file
/// nobody vouches for, as `app install FILE` installs one, is from an unverified publisher.
/// `file` reads the package file the workspace keeps, where this device keeps it; one it does
/// not keep is judged by what this device's install of it found.
pub(super) fn publisher_verified(
    release: &AppRelease,
    trust: &Trust,
    file: impl Fn(&str) -> Option<Vec<u8>>,
) -> bool {
    let Some(kept) = &release.file else {
        return true;
    };
    let Ok(key) = <[u8; 32]>::try_from(
        tilo_failure::ignored!(
            "a publisher whose key is not hex is nobody the workspace trusts",
            hex::decode(&release.publisher)
        )
        .unwrap_or_default(),
    ) else {
        return false;
    };
    if trust.system.contains(&key) {
        return true;
    }
    if let Some(bytes) = file(kept) {
        let Ok(tapp) = tilo_failure::ignored!(
            "a kept file that does not read as a package vouches for no publisher",
            tilo_app_package::tapp::read(
                bytes.as_slice(),
                &mut tilo_app_package::blobs::DiscardBlobs,
            )
        ) else {
            return false;
        };
        return tilo_app_package::verify::publisher_vouched(
            &tapp.meta,
            &trust.system,
            &trust.attestors,
            &trust.revoked,
        );
    }
    package_store::Catalog::from_env()
        .ok()
        .and_then(|catalog| catalog.find(&release.app).ok().flatten())
        .is_some_and(|held| {
            held.package_id_hex.eq_ignore_ascii_case(&release.package)
                && !held.attested_by.is_empty()
        })
}

/// The caller a call this host makes itself is asked as: its own person, on `device`.
#[cfg(feature = "files")]
fn own_caller(device: &tilo_user_identity::DeviceCert) -> tilo_actions::remote::Caller {
    tilo_actions::remote::Caller::authenticated(device.user_public_key, device.device_public_key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(app: &str, version: &str) -> AppRelease {
        AppRelease {
            app: app.into(),
            version: version.into(),
            surface: hex::encode(blake3::hash(version.as_bytes()).as_bytes()),
            package: "11".repeat(32),
            publisher: "22".repeat(32),
            file: Some("33".repeat(32)),
            dev: true,
            pinned: true,
            payload: AppPayload::Flatpak {
                reference: "app/org.example.App/x86_64/stable".into(),
            },
            ..AppRelease::default()
        }
    }

    /// A make answers with the workspace founded, and not with the records of the apps it runs:
    /// the records are sealed under keys this device's key service opens, and a make is no wait
    /// for that service. The records land once the keys are here, which the workspace's serving
    /// brings over.
    #[tokio::test]
    async fn a_make_answers_before_the_keys_its_app_records_wait_for() {
        use crate::workspaces::fixtures::{self, TestGroupKeys, test_host_holding};
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = fixtures::hosting_device();
        let keys = Arc::new(TestGroupKeys::default());
        let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
        let workspaces = server.workspaces().clone();
        keys.hold_openings();
        let made = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            workspaces.create_for("Applicant", None, cert.user_public_key),
        )
        .await
        .expect("a make answers without waiting for the workspace's keys")
        .unwrap();
        let state = workspaces.workspace(&made.workspace).await.unwrap();
        assert!(
            state.lock().await.apps_in_store().is_none(),
            "the app records wait for the keys that seal them"
        );
        // While the founding is held the wait has not ended; it ends after the keys are let go.
        let waiting = tokio::spawn({
            let workspaces = workspaces.clone();
            async move { fixtures::founding_apps_written(&workspaces, &made.workspace).await }
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished(), "the founding write is held");
        keys.let_openings_go();
        waiting
            .await
            .expect("the app records land once the keys are here");
        assert!(state.lock().await.apps_in_store().is_some());
        server.shutdown().await;
    }

    #[test]
    fn an_apps_record_reads_back_as_the_version_it_was_written_from() {
        let installed = InstalledApp {
            release: release("so.tilo.files", "2.0.0"),
            installed_by: "44".repeat(32),
            installed_at_ns: 1_770_000_000_000_000_000,
        };
        assert_eq!(installed_of(&fields_of(&installed)), Some(installed));
    }

    /// A founded workspace's app versions live in its store: after a restart it runs the same
    /// versions, and the store's history of a record is that app's version history.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_founded_workspace_keeps_its_app_versions_after_a_restart() {
        use crate::workspaces::fixtures;
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = fixtures::hosting_device();
        let member = || {
            Arc::new(crate::workspaces::MemberDevice {
                cert: cert.clone(),
                signer: Arc::new(key.clone()),
            })
        };
        let server = fixtures::test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces().clone();
        workspaces.set_member_device(member());
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let founded = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                let versions = workspaces
                    .app_versions(&workspace)
                    .await
                    .unwrap_or_default();
                if !versions.is_empty() {
                    return versions;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the founding apps are in its store");
        // A later install of one of them is a version the store keeps.
        let app = founded[0].release.app.clone();
        let earlier = founded[0].release.clone();
        let later = AppRelease {
            version: "2.0.0".into(),
            package: "11".repeat(32),
            pending: None,
            pinned: true,
            ..earlier.clone()
        };
        let installed = InstalledApp {
            release: later.clone(),
            installed_by: hex::encode(cert.user_public_key),
            installed_at_ns: 2,
        };
        workspaces
            .write_app_records(&workspace, vec![(app.clone(), Some(installed))], false)
            .await
            .expect("the version is installed");
        let running = workspaces.app_versions(&workspace).await.unwrap();
        let running_app = running
            .iter()
            .find(|installed| installed.release.app == app)
            .expect("the workspace runs the app");
        assert_eq!(running_app.release, later);
        assert_eq!(
            workspaces
                .earlier_app_versions_of(&workspace, &app)
                .await
                .unwrap(),
            vec![earlier.clone()]
        );
        server.shutdown().await;

        // The restart reads the records back from its store, with their history.
        let server = fixtures::test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces().clone();
        let running = workspaces.app_versions(&workspace).await.unwrap();
        let running_app = running
            .iter()
            .find(|installed| installed.release.app == app)
            .expect("the restart runs the app it stopped at");
        assert_eq!(
            running_app.release, later,
            "the restart runs the version it stopped at"
        );
        assert_eq!(
            workspaces
                .earlier_app_versions_of(&workspace, &app)
                .await
                .unwrap(),
            vec![earlier],
            "the restart keeps the version history"
        );
        let listing = workspaces.installed_listing(&workspace).await.unwrap();
        let listed = listing["apps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["app"] == app)
            .expect("the Store sees the running version");
        assert_eq!(listed["version"], "2.0.0");
        assert_eq!(listed["pinned"], true);
        server.shutdown().await;
    }

    /// `apps#install` verifies a package file's signature before it records anything: a file that
    /// names a publisher key with bytes that key never signed is refused in the shared words, and
    /// a correctly signed file is accepted unchanged.
    #[test]
    fn an_install_verifies_the_files_signature_before_anything_is_recorded() {
        let identity = tilo_app_package::pack::SigningIdentity::generate();
        let scratch = tempfile::tempdir().unwrap();
        let payload = scratch.path().join("payload");
        std::fs::create_dir_all(payload.join("bin")).unwrap();
        std::fs::write(payload.join("bin/app"), b"#!/bin/true\ntilo app\n").unwrap();
        let publisher = hex::encode(identity.public_key_bytes());
        let manifest = tilo_app_package::Manifest::from_toml_str(&format!(
            r#"
[package]
id = "so.tilo.install-test"
version = "1.0.0"
kind = "app"

[publisher]
identity = "ed25519:{publisher}"
signature = ""

[sandbox]
namespaces = ["user"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[entrypoint]
bin = "bin/app"
type = "gui"
"#
        ))
        .unwrap();
        let packed = tilo_app_package::pack::pack(&payload, &manifest, &identity).unwrap();
        let valid = tilo_app_package::tapp::to_bytes(&packed.meta, Some(&packed)).unwrap();
        let root = hex::encode(packed.meta.id.0);
        verified_package_file(&valid, &root, &publisher)
            .expect("a signed file is accepted unchanged");

        let mut forged_root = packed.meta.root.clone();
        forged_root.signature = Some([0x5a; 64]);
        let forged_meta = tilo_app_package::PackageMeta::from_root(
            forged_root,
            packed.meta.manifest_bytes.clone(),
            packed.meta.collection_bytes.clone(),
        )
        .unwrap();
        let forged = tilo_app_package::tapp::to_bytes(&forged_meta, Some(&packed)).unwrap();
        let error = verified_package_file(&forged, &root, &publisher)
            .expect_err("a forged signature is refused");
        assert_eq!(error, tilo_app_package::SIGNATURE_REFUSAL_KEY);
        let mut unsigned_root = packed.meta.root.clone();
        unsigned_root.signature = None;
        let unsigned_meta = tilo_app_package::PackageMeta::from_root(
            unsigned_root,
            packed.meta.manifest_bytes.clone(),
            packed.meta.collection_bytes.clone(),
        )
        .unwrap();
        let unsigned = tilo_app_package::tapp::to_bytes(&unsigned_meta, Some(&packed)).unwrap();
        assert_eq!(
            verified_package_file(&unsigned, &root, &publisher)
                .expect_err("an unsigned file is refused"),
            tilo_app_package::UNSIGNED_REFUSAL_KEY
        );
        let other = "11".repeat(32);
        assert_eq!(
            verified_package_file(&valid, &root, &other)
                .expect_err("another publisher's package is refused"),
            format!(
                "This package file is signed by {}, not {}.",
                tilo_app_package::trust::short_fingerprint(&publisher),
                tilo_app_package::trust::short_fingerprint(&other)
            )
        );
    }

    /// `apps#install` with a forged package file refuses it in the designed words and writes
    /// nothing: the action's own path, not the helper's.
    #[tokio::test]
    async fn the_install_action_refuses_a_forged_file_and_records_nothing() {
        use crate::workspaces::actions::{Args, GovernanceCall};
        use crate::workspaces::fixtures::{self, TestGroupKeys, test_host_holding};
        use tilo_actions::remote::InvokeArgument;
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = fixtures::hosting_device();
        let keys = Arc::new(TestGroupKeys::default());
        let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
        let workspaces = server.workspaces().clone();
        let made = workspaces
            .create_for("Applicant", None, cert.user_public_key)
            .await
            .unwrap();
        let workspace = made.workspace;
        fixtures::founding_apps_written(&workspaces, &workspace).await;
        let identity = tilo_app_package::pack::SigningIdentity::generate();
        let scratch = tempfile::tempdir().unwrap();
        let payload = scratch.path().join("payload");
        std::fs::create_dir_all(payload.join("bin")).unwrap();
        std::fs::write(payload.join("bin/app"), b"#!/bin/true\ntilo app\n").unwrap();
        let publisher = hex::encode(identity.public_key_bytes());
        let manifest = tilo_app_package::Manifest::from_toml_str(&format!(
            r#"
[package]
id = "so.tilo.passwords"
version = "1.0.0"
kind = "app"

[publisher]
identity = "ed25519:{publisher}"
signature = ""

[sandbox]
namespaces = ["user"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[entrypoint]
bin = "bin/app"
type = "gui"
"#
        ))
        .unwrap();
        let packed = tilo_app_package::pack::pack(&payload, &manifest, &identity).unwrap();
        let root = hex::encode(packed.meta.id.0);
        let mut forged_root = packed.meta.root.clone();
        forged_root.signature = Some([0x5a; 64]);
        let forged_meta = tilo_app_package::PackageMeta::from_root(
            forged_root,
            packed.meta.manifest_bytes.clone(),
            packed.meta.collection_bytes.clone(),
        )
        .unwrap();
        let forged = tilo_app_package::tapp::to_bytes(&forged_meta, Some(&packed)).unwrap();
        let file = workspaces.keep_app_file(&workspace, &forged).unwrap();
        // A workspace is founded with a pending record for each default app, this one among
        // them: the refusal must leave that record exactly as the founding wrote it.
        let before = workspaces
            .app_versions(&workspace)
            .await
            .unwrap()
            .into_iter()
            .find(|installed| installed.release.app == "so.tilo.passwords")
            .expect("the founding names the default apps");

        let argument = serde_json::json!({
            "app": "so.tilo.passwords",
            "version": "1.0.0",
            "package": root,
            "publisher": publisher,
            "file": file,
        });
        let args = Args::of(&InvokeArgument::Json(argument.as_object().unwrap().clone())).unwrap();
        let call = GovernanceCall {
            workspace: &workspace,
            device: &cert,
            #[cfg(feature = "files")]
            caller: &own_caller(&cert),
            request_id: [1; 32],
            args: &args,
        };
        let refusal = workspaces
            .change_app("install-app", call)
            .await
            .unwrap_err();
        let designed = crate::i18n::message(
            None,
            tilo_app_package::SIGNATURE_REFUSAL_KEY,
            &tilo_history::FluentArgs::new(),
        );
        assert_eq!(refusal.to_string(), format!("refused: {designed}"));
        let after = workspaces
            .app_versions(&workspace)
            .await
            .unwrap()
            .into_iter()
            .find(|installed| installed.release.app == "so.tilo.passwords")
            .expect("the founding's record stays");
        assert_eq!(after, before, "the forged install records nothing");
        assert!(
            after.release.pending.is_some(),
            "the workspace still runs no version of the app"
        );
        server.shutdown().await;
    }
}
