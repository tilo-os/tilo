//! This device's package cache: the packages, runtimes and environment images its apps run from,
//! which the daemon alone writes while it runs. Its changes are the actions of provider
//! `so.tilo.packages` on resource `devices/<device>/packages` ([`package_actions::published`]),
//! answered before anyone logs the device in and after, as the device's own resource.
//!
//! Nothing here decides who may call: before a login only the device's own accounts reach the
//! daemon, and after it the device action service admits each caller against the person's grants
//! before a request reaches this provider. A file an action names is bytes the caller put first,
//! `tilo.content:<hash>`, into the device's content: the one place a device keeps what callers
//! hand its own resources, which its steps (`so.tilo.devices`) read too.
//!
//! What the cache holds reads as rows ([`package_actions::PackageRow`]), through the one record
//! read every view follows (app `so.tilo.packages`): the resource reads as the list of them,
//! `<resource>/<app>` as one, and a reader is woken when one moves, so every view of an app's
//! package (the Store's Installing, its Open) shows it arriving.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use ed25519_dalek::SigningKey;
use package_actions::{PackageRow, RowState};
use tilo_action_calls::{InvocationLog, Reservation};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, ContentPuts,
    InvocationReceipt, InvocationState, InvokeArgument, InvokeRequest, Pending, ReadsAnswer,
    ResourceAddress, ResourceCopy, ResourceReads, ResourceWake, reads_answer,
};
use tilo_actions::{ActionFailure, ActionOutput, InvocationId, InvocationUpdate, ResourceSpec};
use tilo_lock::MutexRecover as _;

use super::control::DeviceContent;

/// The provider the cache's actions are published under.
pub use package_actions::PROVIDER;

/// The device's package cache as an [`ActionProvider`].
pub struct PackageCache {
    resource: String,
    writer: Writer,
    log: Mutex<InvocationLog<Arc<Mutex<InvocationState>>>>,
}

/// What makes one change: the cache's root, and where the files it names are.
#[derive(Clone)]
struct Writer {
    /// The cache's root, which every package, runtime and image of the device's is under.
    root: PathBuf,
    /// The device's own signing identity: what it marks, packs and signs a development build
    /// with, and the only one whose builds it installs.
    device: tilo_app_package::SigningIdentity,
    /// Whether this is a computer's own daemon, run by its account, rather than a system's: its
    /// account reaches it alone, and it answers for the device before its person's services run.
    personal: bool,
    content: Arc<DeviceContent>,
    rows: Arc<Rows>,
    /// One Flatpak change at a time: the state of what this device installed is read, changed and
    /// written under it, so two changes never lose each other's entry. Flatpak is Linux's.
    #[cfg(target_os = "linux")]
    flatpaks: Arc<Mutex<()>>,
    /// One change to the record of the apps the follower installed at a time.
    followed: Arc<Mutex<()>>,
    /// The package each app's workspace named last, by app: an install of a version named
    /// before it is set aside rather than land over it.
    named: Arc<Mutex<BTreeMap<String, String>>>,
    /// One install of a workspace's version at a time: installs run off the reactor side by
    /// side, and one that started earlier for an older version must not finish last.
    installing: Arc<Mutex<()>>,
    /// Where a development build this device installs is installed too: the workspace its
    /// person's services serve, once they run ([`PackageCache::install_dev_builds_in`]), kept
    /// weakly there: the cache answers for the process, and never keeps a part alive into the
    /// next.
    dev_builds: Arc<Mutex<DevBuildsIn>>,
    /// The packages (their roots, hex) a workspace named that this device cannot run, each with the
    /// repositories it was tried against: it is not tried again until those change.
    cannot_run: Arc<tokio::sync::watch::Sender<BTreeMap<String, String>>>,
    /// Moves on with every package installed here: the follower reads the workspaces again, and
    /// moves one to the package the person installed here since it chose its version.
    held: Arc<tokio::sync::watch::Sender<u64>>,
    /// `(workspace, app, package)` moves currently queued or running on the install pool: each
    /// move is queued once while in flight, so a governance change from one completed move does
    /// not re-queue every still-pending move in an exponential cascade.
    moving_to_held: Arc<Mutex<std::collections::BTreeSet<(String, String, String)>>>,
}

/// Where the device's development builds are installed beside it: the workspace its person's
/// services serve once they run, and until then each build installed meanwhile, by its id.
#[derive(Default)]
struct DevBuildsIn {
    workspace: Option<std::sync::Weak<super::dev_builds::DevBuilds>>,
    waiting: BTreeMap<String, Vec<u8>>,
}

/// The cache's rows: what its catalog has installed, and the packages on their way.
struct Rows {
    resource: String,
    root: PathBuf,
    /// The rows the cache publishes beyond its catalog, by app: a package on its way, or one this
    /// device could not install, and why.
    fetching: Mutex<BTreeMap<String, PackageRow>>,
    /// Why an app's connection did not come up and this device stopped starting it
    /// ([`crate::apps::Failures`]): what its row says beyond being installed.
    failures: Mutex<Option<Arc<crate::apps::Failures>>>,
    /// Moves on with every change to the rows.
    revision: tokio::sync::watch::Sender<u64>,
}

impl Rows {
    /// The rows as they are now.
    fn now(&self) -> Result<Vec<PackageRow>, ActionCallError> {
        let catalog =
            package_store::Catalog::at(&self.root, package_store::SystemStore::from_env());
        let fetching: Vec<PackageRow> = self.fetching.lock_recover().values().cloned().collect();
        let failed = self
            .failures
            .lock_recover()
            .as_ref()
            .map_or_else(Vec::new, |failures| failures.stopped_rows());
        package_actions::rows::rows(&catalog, fetching, failed)
            .map_err(|reason| ActionCallError::Unavailable { reason })
    }

    /// `app`'s row says this device could not install it, and why, rather than missing.
    fn failed(&self, app: &str, reason: String) {
        self.fetching.lock_recover().insert(
            app.to_owned(),
            PackageRow {
                app: app.to_owned(),
                version: String::new(),
                root: String::new(),
                publisher: String::new(),
                state: RowState::Failed { reason },
                about: None,
                size_bytes: 0,
            },
        );
        self.moved();
    }

    /// Read the rows `app`'s connection failures as this device keeps them from now on.
    fn watch_failures(&self, failures: Arc<crate::apps::Failures>) {
        *self.failures.lock_recover() = Some(failures);
        self.moved();
    }

    /// Wake every watch of the rows.
    fn moved(&self) {
        self.revision
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    /// `release`'s package is on its way, `bytes` of it here, of `total`.
    fn fetching(
        &self,
        release: &tilo_peer_state::workspace_membership::AppRelease,
        bytes: u64,
        total: Option<u64>,
    ) {
        self.fetching.lock_recover().insert(
            release.app.clone(),
            PackageRow {
                app: release.app.clone(),
                version: release.version.clone(),
                root: release.package.clone(),
                publisher: release.publisher.clone(),
                state: RowState::Fetching { bytes, total },
                about: None,
                size_bytes: 0,
            },
        );
        self.moved();
    }

    /// `app`'s package is no longer on its way: installed, or not to be had.
    fn arrived(&self, app: &str) {
        self.fetching.lock_recover().remove(app);
        self.moved();
    }
}

impl Rows {
    /// The app `address` names, `Some("")` for the rows themselves; `None` for no resource of
    /// the cache's.
    fn named<'a>(&self, address: &'a ResourceAddress) -> Option<&'a str> {
        if address.app != PROVIDER {
            return None;
        }
        let rest = address.record.strip_prefix(self.resource.as_str())?;
        if rest.is_empty() {
            Some("")
        } else {
            rest.strip_prefix('/')
        }
    }
}

impl ResourceReads for Rows {
    fn answer_read(
        self: std::sync::Arc<Self>,
        caller: &Caller,
        correlation: u64,
        read: tilo_actions::remote::ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer
    where
        Self: 'static,
    {
        Box::pin(tilo_action_calls::answer_read(
            self,
            caller.clone(),
            correlation,
            read,
        ))
    }

    fn read<'a>(
        &'a self,
        _caller: &'a Caller,
        address: &'a ResourceAddress,
    ) -> ReadsAnswer<'a, ResourceCopy> {
        reads_answer(async move {
            let Some(app) = self.named(address) else {
                return Ok(ResourceCopy::Absent);
            };
            // The revision first: a row that changes while they are read moves it past this one,
            // so a follow reads again.
            let revision = self.revision.borrow().to_string();
            let rows = self.now()?;
            let reading = if app.is_empty() {
                serde_json::to_value(rows)
            } else {
                match rows.into_iter().find(|row| row.app == app) {
                    Some(row) => serde_json::to_value(row),
                    None => return Ok(ResourceCopy::Absent),
                }
            };
            reading
                .map(|value| ResourceCopy::reading(value, Some(revision)))
                .map_err(|error| ActionCallError::Unavailable {
                    reason: error.to_string(),
                })
        })
    }

    fn watch<'a>(
        &'a self,
        _caller: &'a Caller,
        address: &'a ResourceAddress,
        wake: &'a ResourceWake,
    ) -> ReadsAnswer<'a, ()> {
        reads_answer(async move {
            if self.named(address).is_none() {
                return Ok(());
            }
            let mut seen = self.revision.subscribe();
            let mut failed = self
                .failures
                .lock_recover()
                .as_ref()
                .map(|failures| failures.watch());
            let wake = wake.clone();
            tilo_rt::part().spawn(async move {
                if let Some(failed) = failed.as_mut() {
                    tokio::select! {
                        _ = seen.changed() => {}
                        _ = failed.changed() => {}
                    }
                } else {
                    let _ = seen.changed().await;
                }
                wake.wake();
            });
            Ok(())
        })
    }
}

/// The resource the cache of the device whose key is `device` is published as.
#[must_use]
pub fn resource(device: &[u8; 32]) -> String {
    format!("devices/{}/packages", hex::encode(device))
}

/// The cache as a declared type: the device's packages, runtimes and environment images.
#[derive(tilo_resource::Row)]
#[row(kind = "devices.packages", label = "Packages")]
struct Packages;

/// The changes a caller asks the cache for: each one action of the daemon's
/// (`devices/<device>/packages#<id>`), with its parameters, and the [`Change`](package_actions::Change)
/// it makes.
#[derive(Clone, Debug, PartialEq, tilo_resource::Effect)]
// The operation is the provider's own, as [`PROVIDER`] names it: a declaration cannot name a
// constant.
#[effect(operation = "so.tilo.packages")]
pub enum PackageChanges {
    /// Reclaim what nothing needs: apps past the size cap, orphaned trees, runtime builds no
    /// package runs on.
    #[effect(kind = "outside")]
    Collect {
        #[param("List what would go, removing nothing.")]
        dry_run: Option<bool>,
        #[param("How long a runtime no app names yet is kept, in seconds.")]
        grace_secs: Option<u64>,
        #[param("The cache's size cap in bytes; 0 evicts no app for size.")]
        max_store_bytes: Option<u64>,
    },
    /// Check the installed apps against their packages.
    #[effect(kind = "outside")]
    Verify {
        #[param("The app whose installed tree is checked; every installed app's when absent.")]
        app: Option<String>,
    },
    /// Build a runtime bundle from the host root's files `from` and install it.
    #[effect(kind = "outside")]
    RuntimeInstall {
        #[param("The runtime build, as `tilo-runtime/<version>` names it.")]
        version: String,
        #[param(
            "The host root's files the bundle takes, each `{\"path\": \"/lib64/…\", \"file\": \
             {\"source\": \"tilo.content:<hash>\"}}`; the device's own host root when absent."
        )]
        from: Option<Vec<serde_json::Value>>,
        #[param("The architecture it is built for.")]
        arch: Option<String>,
        #[param("The identity that signs it: `{\"source\": \"tilo.content:<hash>\"}`.")]
        identity: Option<serde_json::Value>,
        #[param("Replace a bundle of that version.")]
        force: Option<bool>,
    },
    /// Fetch and install a runtime a repository offers.
    #[effect(kind = "outside")]
    RuntimeFetch {
        #[param("The repository, by the name the workspace's registries give it.")]
        registry: String,
        #[param("The runtime build, as `tilo-runtime/<version>` names it.")]
        runtime: String,
        #[param(
            "The package root the offer names, 64 hex characters: another package is refused."
        )]
        package: String,
        #[param("The publisher key the offer names, 64 hex characters.")]
        publisher: String,
    },
    /// Remove a runtime.
    #[effect(kind = "outside")]
    RuntimeRemove {
        #[param("The runtime build, as `tilo-runtime/<version>` names it.")]
        version: String,
    },
    /// Keep a runtime.
    #[effect(kind = "outside")]
    RuntimePin {
        #[param("The runtime build, as `tilo-runtime/<version>` names it.")]
        version: String,
    },
    /// Let a runtime go when nothing runs on it.
    #[effect(kind = "outside")]
    RuntimeUnpin {
        #[param("The runtime build, as `tilo-runtime/<version>` names it.")]
        version: String,
    },
    /// Add an environment image.
    #[effect(kind = "outside")]
    ImageAdd {
        #[param(
            "The image's .tapp: `{\"source\": \"tilo.content:<hash>\"}`, its bytes put first."
        )]
        file: serde_json::Value,
        #[param("A publisher key, in hex, this image may be signed by.")]
        publisher: Option<String>,
        #[param("The registry its payload blobs are fetched from.")]
        payload_from: Option<String>,
        #[param(
            "The workspace's trust: `{attestors: [{id, pubkey_hex, scope}], revoked: \
             [{pubkey_hex, reason}]}`."
        )]
        trust: Option<serde_json::Value>,
    },
    /// Remove an environment image.
    #[effect(kind = "outside")]
    ImageRemove {
        #[param("The image's package id, `tapp:<hex>`.")]
        id: String,
    },
    /// Fetch an environment image.
    #[effect(kind = "outside")]
    ImageFetch {
        #[param("The image's package id, `tapp:<hex>`.")]
        id: String,
        #[param("The registry to fetch it from when no store holds it.")]
        registry: String,
        #[param(
            "The workspace's trust: `{attestors: [{id, pubkey_hex, scope}], revoked: \
             [{pubkey_hex, reason}]}`."
        )]
        trust: Option<serde_json::Value>,
    },
    /// Add a Flatpak repository.
    #[effect(kind = "outside")]
    FlatpakRemoteAdd {
        #[param("The remote's name on this device, such as flathub.")]
        name: String,
        #[param("The repository URL to read it from.")]
        url: String,
    },
    /// Remove a Flatpak repository.
    #[effect(kind = "outside")]
    FlatpakRemoteRemove {
        #[param("The remote's name on this device.")]
        name: String,
    },
    /// Enable a Flatpak repository.
    #[effect(kind = "outside")]
    FlatpakRemoteEnable {
        #[param("The remote's name on this device.")]
        name: String,
    },
    /// Disable a Flatpak repository.
    #[effect(kind = "outside")]
    FlatpakRemoteDisable {
        #[param("The remote's name on this device.")]
        name: String,
    },
    /// Add Flathub.
    #[effect(kind = "outside")]
    FlatpakFlathub,
    /// Install the app whose built directory is handed over as this device's development build
    /// of it: it marks it, packs it, signs it with its own key, and it runs under its own id.
    /// It is this device's own: typing `tilo app install --dev`, or `tilolang dev` building it
    /// here, is the person's decision, and no one else's connection installs one
    /// ([`tilo_actions::OWN_DEVICE_SCOPE`]). It is installed in the workspace the device serves
    /// too, as the person, where the workspace lets them install apps.
    #[effect(kind = "outside", own_device)]
    InstallDev {
        #[param("The app's authored manifest: `{\"source\": \"tilo.content:<hash>\"}`.")]
        manifest: serde_json::Value,
        #[param(
            "The package's files, each `{\"path\": \"bin/app\", \"file\": \
             {\"source\": \"tilo.content:<hash>\"}}`; each file's bytes are put first."
        )]
        payload: Vec<serde_json::Value>,
    },
}

/// What the cache answers about the device, changing nothing: its Flatpak installation, the apps a
/// configured Flatpak or Tilo repository offers, and a repository's runtime builds.
#[derive(Clone, Debug, PartialEq, tilo_resource::Effect)]
#[effect(operation = "so.tilo.packages")]
pub enum PackageReadings {
    /// What this device's Flatpak installation has.
    #[effect(kind = "read")]
    Flatpak,
    /// The apps a Flatpak repository offers.
    #[effect(kind = "read")]
    FlatpakCatalogue {
        #[param("The remote's name on this device.")]
        name: String,
    },
    /// The apps a Tilo repository offers.
    #[effect(kind = "read")]
    Catalogue {
        #[param("The repository, by the name the workspace's registries give it.")]
        registry: String,
        #[param(
            "Ask the repository now (the default); false reads the catalogue this device last \
             accepted from it, without the network."
        )]
        fresh: Option<bool>,
    },
    /// The build of a runtime a Tilo repository offers.
    #[effect(kind = "read")]
    RuntimeOffer {
        #[param("The repository, by the name the workspace's registries give it.")]
        registry: String,
        #[param("The runtime build, as `tilo-runtime/<version>` names it.")]
        runtime: String,
    },
}

impl PackageCache {
    /// The cache of the device whose key is `device`, rooted at `root`, reading what callers put
    /// from `content`. The key stays here: a development build is marked, packed and signed with
    /// it, and it never leaves the daemon.
    #[must_use]
    pub fn new(
        device: &SigningKey,
        personal: bool,
        root: &Path,
        content: Arc<DeviceContent>,
    ) -> Self {
        let public = device.verifying_key().to_bytes();
        let resource = resource(&public);
        let rows = Arc::new(Rows {
            resource: resource.clone(),
            root: root.to_owned(),
            fetching: Mutex::default(),
            failures: Mutex::default(),
            revision: tokio::sync::watch::Sender::new(0),
        });
        Self {
            resource,
            writer: Writer {
                root: root.to_owned(),
                device: tilo_app_package::SigningIdentity::from_signing_key(device.clone()),
                personal,
                content,
                rows,
                #[cfg(target_os = "linux")]
                flatpaks: Arc::default(),
                followed: Arc::default(),
                named: Arc::default(),
                installing: Arc::default(),
                dev_builds: Arc::default(),
                cannot_run: Arc::new(tokio::sync::watch::Sender::new(BTreeMap::new())),
                held: Arc::new(tokio::sync::watch::Sender::new(0)),
                moving_to_held: Arc::default(),
            },
            log: Mutex::default(),
        }
    }

    /// The cache this computer's daemon keeps, one for the daemon's life, before a login and
    /// after it: where its apps are installed, reading what callers put from the device's content.
    ///
    /// # Errors
    /// This account has no data directory to keep packages in.
    pub fn this_device(device: &SigningKey) -> Result<Arc<Self>, String> {
        if let Some(cache) = CACHE.get() {
            return Ok(Arc::clone(cache));
        }
        let root = cache_root().ok_or("this account has no data directory to keep packages in")?;
        let content = Arc::new(DeviceContent::at(&device_content(&root)));
        let personal = !tilo_api::daemon::system_daemon();
        let cache = Arc::clone(CACHE.get_or_init(|| {
            Arc::new(Self::new(device, personal, &root, content))
        }));
        // The packages installed here before this daemon ran are compiled now, on a thread of
        // their own: an app a test device or another process installed opens on machine code,
        // as one this daemon installed does, and the start waits for no compile.
        if COMPILED_AT_START.set(()).is_ok() {
            let installed = Arc::clone(&cache);
            if let Err(error) = std::thread::Builder::new()
                .name("tilolang-installed".into())
                .spawn(move || super::compiled::compile_installed(&installed.writer.root))
            {
                tracing::warn!(%error, "no thread compiles the packages installed before this start");
            }
        }
        Ok(cache)
    }

    /// Install each development build this device installs from now on in the workspace
    /// `builds` names too, as its person: the person's services hand it over once they serve it.
    /// The builds the device installed before then are installed there now.
    /// What installs them, when there are any: it runs on, and is joined only by a test.
    pub(crate) fn install_dev_builds_in(
        &self,
        builds: Arc<super::dev_builds::DevBuilds>,
    ) -> Option<std::thread::JoinHandle<()>> {
        let waiting = {
            let mut dev_builds = self.writer.dev_builds.lock_recover();
            dev_builds.workspace = Some(Arc::downgrade(&builds));
            std::mem::take(&mut dev_builds.waiting)
        };
        if waiting.is_empty() {
            return None;
        }
        // The workspace's install waits on the workspace's own service, which is starting with
        // the person's services: it is asked off their start.
        let started = std::thread::Builder::new()
            .name("dev-builds".into())
            .spawn(move || {
                for (app, package) in waiting {
                    if let Err(error) = builds.install(&package) {
                        tracing::warn!(app, %error, "a development build is not installed in the workspace");
                    }
                }
            });
        started
            .inspect_err(|error| {
                tracing::warn!(%error, "the development builds are not installed in the workspace");
            })
            .ok()
    }

    /// Read the failures of the apps' connections this device keeps into its rows from now on:
    /// an app that stopped coming up says why in its row, and reads as installed still.
    pub(crate) fn watch_app_failures(&self, failures: Arc<crate::apps::Failures>) {
        self.writer.rows.watch_failures(failures);
    }

    /// Whether a workspace named the package `package` (its root, hex) and this device found it
    /// cannot run it: no repository the workspace reads offers the runtime it runs on.
    pub(crate) fn cannot_run(&self, package: &str) -> bool {
        self.writer
            .cannot_run
            .borrow()
            .contains_key(&package.to_ascii_lowercase())
    }

    /// Whether this device found it cannot run `package` with the repositories `listed`.
    fn cannot_run_under(&self, package: &str, listed: &str) -> bool {
        self.writer
            .cannot_run
            .borrow()
            .get(&package.to_ascii_lowercase())
            .is_some_and(|tried| tried == listed)
    }

    /// A watch that moves when this device finds a package a workspace named that it cannot run.
    pub(crate) fn watch_cannot_run(
        &self,
    ) -> tokio::sync::watch::Receiver<std::collections::BTreeMap<String, String>> {
        self.writer.cannot_run.subscribe()
    }

    /// The rows as every view of them reads them, for a test that must see what an app's row
    /// says.
    #[cfg(test)]
    pub(crate) fn rows_for_test(&self) -> Result<Vec<PackageRow>, String> {
        self.writer
            .rows
            .now()
            .map_err(|_| "the cache's rows cannot be read now".to_owned())
    }

    /// Record that `app` was opened, as the cache's `opened` change does: what was used last is
    /// evicted last.
    fn opened(&self, app: &str) {
        let opened = package_actions::Change::Opened {
            app: app.to_owned(),
        };
        if let Err(error) = self.writer.apply(opened) {
            tracing::warn!(app, %error, "the cache did not record that an app was opened");
        }
    }

    /// Whether `request` names this cache.
    fn names(&self, request: &InvokeRequest) -> bool {
        request.target.provider == PROVIDER && request.target.address.resource == self.resource
    }
}

/// Where this computer's daemon keeps its packages: the account's app store on Linux, where the
/// launcher and every app sandbox find them; on macOS, beside the rest of the daemon's state.
fn cache_root() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    return tilo_machine::account_daemon_profile().map(|profile| profile.join("packages"));
    #[cfg(not(target_os = "macos"))]
    return package_store::layout::default_user_root();
}

/// Compile every package the store at `root` holds into the cache under `data_home`, as an
/// install does: what a test device does when it installs an app, so its first open reads the
/// machine code, also after the daemon starts again.
#[cfg(feature = "test-support")]
pub fn compile_installed_at(root: &Path, data_home: &Path) {
    let Some(compiler) = super::compiled::compiler_in(data_home) else {
        return;
    };
    let catalog = package_store::Catalog::at(root, None);
    let Ok(packages) = catalog.list() else {
        return;
    };
    // The runtime bundles the store keeps, beside its packages: the store handed here is the
    // one the device will run from, which is not always this process's own.
    let runtimes = runtime_bundle::bundles_in_store(root);
    for package in packages {
        super::compiled::compile_package(
            &compiler,
            &package.id,
            &package.manifest_path,
            &package.payload_root,
            &runtimes,
        );
    }
}

/// The cache this computer's daemon keeps ([`PackageCache::this_device`]).
static CACHE: OnceLock<Arc<PackageCache>> = OnceLock::new();

/// Whether the packages installed here before this daemon started were compiled for it: once
/// the cache exists, every caller shares the one pass.
static COMPILED_AT_START: OnceLock<()> = OnceLock::new();

/// Record in this daemon's cache that `app` was opened: the one place last use is recorded. A
/// daemon that keeps no cache records nothing.
pub(crate) fn opened(app: &str) {
    if let Some(cache) = CACHE.get() {
        cache.opened(app);
    }
}

/// Where the device keeps what callers put for its own resources: beside its steps' on a device
/// that runs them (Tilo OS), else beside the cache at `root`.
fn device_content(root: &Path) -> PathBuf {
    if Path::new(super::control::STEP_PROGRAM).is_file() {
        PathBuf::from(super::control::CONTENT_DIR)
    } else {
        root.join("content")
    }
}

impl Writer {
    /// Make `change` to the cache, to its end.
    ///
    /// A change that installs leaves the package in the store; the modules it runs are compiled
    /// here, by the device's one compiler, so the app's first open finds the machine code it
    /// runs on instead of compiling it then, and its signed surface is named here, so its types
    /// and actions are known before anything opens it.
    fn apply(&self, change: package_actions::Change) -> Result<package_actions::Report, String> {
        // What was installed before the change, so what the change installs is compiled and
        // named; a reading that failed is no reason to compile everything.
        let before = if Self::installs(&change) {
            self.installed().ok()
        } else {
            None
        };
        let applied = self.make(change);
        if let Some(before) = before
            && applied.is_ok()
        {
            self.compile_installed(&before);
            self.name_installed_surfaces(&before);
            self.held
                .send_modify(|count| *count = count.wrapping_add(1));
        }
        applied
    }

    /// Run every package installed since `before` with the surface its signed package ships, so
    /// its types and actions are known here from now on: an install does this, whatever installed
    /// the package (the Store, a command, or the workspace's own follower), and a daemon's start
    /// names every package it already holds the same way.
    fn name_installed_surfaces(&self, before: &std::collections::BTreeSet<String>) {
        let catalog =
            package_store::Catalog::at(&self.root, package_store::SystemStore::from_env());
        let Ok(packages) = catalog.list() else {
            return;
        };
        for package in packages {
            if before.contains(&format!("{}:{}", package.id, package.package_id_hex)) {
                continue;
            }
            let Some(surface) = package_store::integrity::signed_surface(&package) else {
                continue;
            };
            tilo_app_host::register_package_surface(&package.id, &surface);
        }
    }

    /// Make `change` to the cache.
    fn make(&self, change: package_actions::Change) -> Result<package_actions::Report, String> {
        let store = package_store::PackageStore::at(&self.root);
        let catalog =
            package_store::Catalog::at(&self.root, package_store::SystemStore::from_env());
        let files = |source: &str| self.file(source);
        package_actions::apply(
            &package_actions::Target {
                store: &store,
                catalog: &catalog,
                max_store_bytes: package_store::DEFAULT_MAX_STORE_BYTES,
                device: Some(&self.device),
            },
            change,
            &package_actions::Entry::Device(&files),
        )
    }

    /// `report` of a development build, the build installed in the workspace this device serves
    /// too ([`super::dev_builds::DevBuilds`]): a build it runs there keeps its records there, as
    /// any app the workspace installed does, and only when its person may install apps there.
    fn in_workspace(
        &self,
        mut report: package_actions::Report,
    ) -> Result<package_actions::Report, String> {
        let Some(package) = report.package.take() else {
            return Ok(report);
        };
        let mut dev_builds = self.dev_builds.lock_recover();
        let Some(builds) = dev_builds
            .workspace
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
        else {
            // The person's services are starting: the build is installed in the workspace they
            // serve once they serve it.
            if let Some(app) = report.installed.clone() {
                dev_builds.waiting.insert(app, package);
                report
                    .lines
                    .push("installed in the workspace once this device serves it".to_owned());
            }
            return Ok(report);
        };
        drop(dev_builds);
        report.lines.push(builds.install(&package)?);
        Ok(report)
    }

    /// Whether `change` leaves a package installed, and so brings modules this device runs.
    fn installs(change: &package_actions::Change) -> bool {
        use package_actions::Change;
        match change {
            Change::Install { dry_run, .. } | Change::Update { dry_run, .. } => !dry_run,
            Change::InstallDev { .. }
            | Change::InstallRuntime { .. }
            | Change::FetchRuntime { .. } => true,
            Change::Uninstall { .. }
            | Change::SetPinned { .. }
            | Change::Opened { .. }
            | Change::Collect { .. }
            | Change::AddImage { .. }
            | Change::RemoveImage { .. }
            | Change::FetchImage { .. }
            | Change::RemoveRuntime { .. }
            | Change::PinRuntime { .. }
            | Change::AddAttestor { .. }
            | Change::RemoveAttestor { .. }
            | Change::Revoke { .. }
            | Change::Verify { .. }
            | Change::FlatpakRemoteAdd { .. }
            | Change::FlatpakFlathub
            | Change::FlatpakRemoteSetEnabled { .. }
            | Change::FlatpakRemoteRemove { .. } => false,
        }
    }

    /// What is installed in the cache now, by app and the package root it was installed from.
    fn installed(&self) -> Result<std::collections::BTreeSet<String>, String> {
        let catalog =
            package_store::Catalog::at(&self.root, package_store::SystemStore::from_env());
        Ok(catalog
            .list()
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|package| format!("{}:{}", package.id, package.package_id_hex))
            .collect())
    }

    /// Compile the modules of every package installed since `before`: the machine code the
    /// device runs them as, on the one compiler, so a process deserializes it instead of
    /// compiling anything itself, and the app opens without a compile. How many of them the
    /// cache did not hold is said with the time each package took.
    fn compile_installed(&self, before: &std::collections::BTreeSet<String>) {
        let Some(compiler) = super::compiled::compiler() else {
            return;
        };
        let catalog =
            package_store::Catalog::at(&self.root, package_store::SystemStore::from_env());
        let Ok(packages) = catalog.list() else {
            return;
        };
        // The runtime bundles this device keeps, whose standard library each package's code
        // runs beside.
        let runtimes = runtime_bundle::bundle_root().unwrap_or_default();
        for package in packages {
            if before.contains(&format!("{}:{}", package.id, package.package_id_hex)) {
                continue;
            }
            super::compiled::compile_package(
                &compiler,
                &package.id,
                &package.manifest_path,
                &package.payload_root,
                &runtimes,
            );
        }
    }

    /// Where the device keeps the bytes `source` names.
    fn file(&self, source: &str) -> Option<PathBuf> {
        let hash = tilo_actions::content_hash(source)?;
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        Some(self.content.dir().join(hash)).filter(|path| path.is_file())
    }

    /// Make the change `request` asks for, to its end.
    fn run(&self, request: &InvokeRequest) -> InvocationUpdate {
        let invocation = request.invocation;
        let failed = |message: String| InvocationUpdate::Failed {
            invocation,
            error: ActionFailure {
                code: "package_cache".into(),
                message,
                details: None,
                retryable: false,
            },
        };
        let arguments = match &request.argument {
            InvokeArgument::Json(arguments) => arguments.clone(),
            InvokeArgument::None | InvokeArgument::Text(_) => serde_json::Map::new(),
        };
        let action = request.target.address.action.as_str();
        if let Some(answer) = package_actions::reading(action, &arguments) {
            return match answer {
                Ok(value) => InvocationUpdate::Succeeded {
                    invocation,
                    output: ActionOutput {
                        value: Some(value),
                        resources: Vec::new(),
                    },
                },
                Err(error) => failed(error),
            };
        }
        let Some(published) = package_actions::published()
            .iter()
            .find(|published| published.id == action)
        else {
            return failed(format!("{action} is no action of the cache"));
        };
        let change = match published.change(arguments) {
            Ok(change) => change,
            Err(error) => return failed(error),
        };
        match self
            .apply(change)
            .and_then(|report| self.in_workspace(report))
        {
            Ok(report) => InvocationUpdate::Succeeded {
                invocation,
                output: ActionOutput {
                    value: serde_json::to_value(report).ok(),
                    resources: Vec::new(),
                },
            },
            Err(error) => failed(error),
        }
    }
}

impl ActionProvider for PackageCache {
    fn serves(&self, provider: &str) -> bool {
        provider == PROVIDER
    }

    fn query(
        &self,
        _caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Ok(CataloguePage::published(
            PROVIDER,
            &self.resources(),
            &query,
        )))
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if !self.names(&request) {
            return Pending::ready(Err(ActionCallError::UnknownAction));
        }
        // A development build is the device person's own act: the daemon signs it with the key
        // this device keeps, and only the person whose computer this is may ask for one.
        if request.target.address.action == "install-dev"
            && let Err(reason) = package_actions::dev_build_admitted(caller, self.writer.personal)
        {
            return Pending::ready(Err(ActionCallError::Refused { reason }));
        }
        let arguments = match &request.argument {
            InvokeArgument::Json(arguments) => arguments.clone(),
            InvokeArgument::None | InvokeArgument::Text(_) => serde_json::Map::new(),
        };
        if let Err(error) = tilo_actions::api::admit(
            &self.resources(),
            &request.target.address,
            &arguments,
            request.confirmation.as_ref(),
        ) {
            return Pending::ready(Err(ActionCallError::from_api(&error)));
        }
        let id = request.invocation;
        let reserved = self.log.lock_recover().reserve(caller, &request);
        match reserved {
            Err(error) => return Pending::ready(Err(error)),
            Ok(Reservation::Admitted) => {
                let run = self.log.lock_recover().get(caller, &id).cloned();
                return Pending::ready(
                    run.map(|run| run.lock_recover().receipt())
                        .ok_or(ActionCallError::UnknownInvocation),
                );
            }
            Ok(Reservation::Reserved) => {}
        }
        let state = Arc::new(Mutex::new(InvocationState::new(
            id,
            InvocationUpdate::Accepted { invocation: id },
        )));
        let receipt = state.lock_recover().receipt();
        self.log.lock_recover().complete(&id, Arc::clone(&state));
        // A change can take minutes (a runtime built, a registry fetched): it runs on its own
        // thread, and its caller follows it.
        let writer = self.writer.clone();
        let started = std::thread::Builder::new()
            .name("package-cache".into())
            .spawn(move || {
                let update = writer.run(&request);
                writer.rows.moved();
                *state.lock_recover() = InvocationState::new(id, update);
            });
        if let Err(error) = started {
            self.log.lock_recover().abandon(&id);
            return Pending::ready(Err(ActionCallError::Unavailable {
                reason: format!("the device could not make the change: {error}"),
            }));
        }
        Pending::ready(Ok(receipt))
    }

    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.log
            .lock_recover()
            .get(caller, id)
            .map(|state| state.lock_recover().clone())
    }

    fn cancel(&self, caller: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(match self.log.lock_recover().get(caller, id) {
            None => Err(ActionCallError::UnknownInvocation),
            Some(_) => Err(ActionCallError::NotCancellable {
                reason: "a change to the device's packages runs to its end once it began".into(),
            }),
        })
    }

    fn content_puts(&self) -> Option<Arc<dyn ContentPuts>> {
        Some(Arc::clone(&self.writer.content) as Arc<dyn ContentPuts>)
    }

    fn resource_reads(&self) -> Option<Arc<dyn ResourceReads>> {
        Some(Arc::clone(&self.writer.rows) as Arc<dyn ResourceReads>)
    }
}

/// The trust a workspace keeps for packages, as the installer takes it: the
/// attestors it accepts and the publisher keys it refuses.
type TrustLists = (
    Vec<tilo_app_package::trust::TrustedAttestor>,
    Vec<tilo_app_package::trust::RevokedKey>,
);

/// The workspace's trust list, converted to the installer's own rows.
fn trust_lists(
    (attestors, revoked): (
        Vec<tilo_peer_state::TrustAttestor>,
        Vec<tilo_peer_state::RevokedPublisher>,
    ),
) -> TrustLists {
    (
        attestors
            .into_iter()
            .filter_map(|attestor| {
                Some(tilo_app_package::trust::TrustedAttestor {
                    scope: tilo_app_package::trust::AttestorScope::parse(&attestor.scope).ok()?,
                    id: attestor.id,
                    pubkey_hex: attestor.pubkey_hex,
                })
            })
            .collect(),
        revoked
            .into_iter()
            .map(|key| tilo_app_package::trust::RevokedKey {
                pubkey_hex: key.pubkey_hex,
                reason: key.reason,
            })
            .collect(),
    )
}

/// Where the follower stands, for the test that proves a start answers its person's calls before
/// it installs the apps their workspace runs.
#[cfg(test)]
pub(crate) mod watched {
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Whether the follower has begun reading what a workspace runs, to install it.
    static INSTALLING: AtomicBool = AtomicBool::new(false);

    /// The follower's installs began.
    pub(crate) fn installing_began() {
        INSTALLING.store(true, Ordering::Release);
    }

    /// Whether the follower's installs began.
    pub(crate) fn installing() -> bool {
        INSTALLING.load(Ordering::Acquire)
    }
}

/// Threads the installs run on, at most: each is a fetch or an install that may take minutes, and
/// a host keeping many workspaces names the same apps many times over on every change.
const INSTALL_THREADS: usize = 4;

/// Run `install` on the installs' own threads, below the threads a person waits on: fetching a
/// version a workspace runs and installing it takes minutes, and the app runtime's blocking pool
/// is where this daemon's answers to its person are opened ([`super::unclaimed`]): an install
/// there would queue every answer behind it. They are a fixed few, never one per install: a
/// thread each, for every app every workspace a host keeps names, ran the process out of threads,
/// and the step that could not start one ended it.
fn installing_aside(name: &str, install: impl FnOnce() + Send + 'static) {
    static INSTALLS: std::sync::OnceLock<Result<tilo_rt::JobPool, String>> =
        std::sync::OnceLock::new();
    let pool = INSTALLS.get_or_init(|| {
        tilo_rt::JobPool::start("app-install", INSTALL_THREADS).map_err(|error| error.to_string())
    });
    match pool {
        Ok(pool) if pool.submit(install) => {}
        Ok(_) => tracing::warn!(name, "an app install was not queued: its threads ended"),
        Err(error) => tracing::warn!(%error, name, "an app install did not start a thread"),
    }
}

/// Keep the apps the workspaces this device keeps (`workspaces`) run in the cache, from now on:
/// each version a workspace's tree names (`workspace/apps`) is installed once its package
/// file is here,
/// fetched from the workspace when this device has none, and bound to the package root and
/// publisher the tree names. A Flatpak a tree names is installed into the device's system Flatpak
/// installation, and one this device installed and no workspace names any more is removed. A
/// package the follower installed that no workspace names any more is removed too, and what it
/// ran on collected; one installed some other way (the image, an offline store, a developer's
/// install) stays. What the tree names again after a change is looked at again.
///
/// Nothing is fetched or installed until `serves` says the person's part answers their calls:
/// installing a version fetches a runtime and compiles it on the runtime's blocking pool, and a
/// start that is still founding and serving the person — a first sign-in, whose tickets are
/// issued as their part comes up — would wait behind that work for as long as it takes.
pub(crate) fn follow(
    cache: &Arc<PackageCache>,
    workspaces: Arc<super::workspaces::ServiceWorkspaces>,
    mut serves: tokio::sync::watch::Receiver<bool>,
) {
    let cache = Arc::clone(cache);
    tilo_rt::part().spawn(async move {
        while !*serves.borrow_and_update() {
            if serves.changed().await.is_err() {
                return;
            }
        }
        let mut changes = workspaces.copies().governance_changes();
        // A workspace this device enters after it started is read as soon as it is held: what it
        // installs is fetched then, as any later change to what it names is.
        let mut holds = workspaces.copies().holds_changed();
        let mut installed_here = cache.writer.held.subscribe();
        loop {
            let mut flatpaks = std::collections::BTreeSet::new();
            let mut apps = std::collections::BTreeSet::new();
            for summary in workspaces.copies().list().await {
                let named = cache.keep_named(&workspaces, &summary.workspace).await;
                flatpaks.extend(named.flatpaks);
                apps.extend(named.apps);
            }
            {
                let cache = Arc::clone(&cache);
                installing_aside("app-uninstall", move || {
                    #[cfg(target_os = "linux")]
                    cache.drop_flatpaks_not_named(&flatpaks);
                    #[cfg(not(target_os = "linux"))]
                    drop(flatpaks);
                    cache.drop_followed_not_named(&apps);
                });
            }
            tokio::select! {
                closed = async {
                    if matches!(
                        changes.recv().await,
                        Err(tokio::sync::broadcast::error::RecvError::Closed)
                    ) {
                        return true;
                    }
                    loop {
                        match changes.try_recv() {
                            Ok(_) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
                            Err(tokio::sync::broadcast::error::TryRecvError::Empty) => return false,
                            Err(tokio::sync::broadcast::error::TryRecvError::Closed) => return true,
                        }
                    }
                } => {
                    if closed {
                        return;
                    }
                }
                held = holds.changed() => {
                    if held.is_err() {
                        return;
                    }
                }
                // A package installed here may be one a workspace moves to.
                _ = installed_here.changed() => {}
            }
        }
    });
}

/// Move `workspace` to `held`, the package of an app the person installed on this device, through
/// the workspace's own install asked as them: the workspace decides whether they may, as for any
/// install. Blocking.
fn move_to_held(
    workspaces: &super::workspaces::ServiceWorkspaces,
    workspace: &str,
    held: &tilo_peer_state::workspace_membership::AppRelease,
) {
    let mut arguments = tilo_workspace_service::workspaces::install_arguments(held);
    // The person's install replaces the version the workspace runs; it is no first install
    // that leaves a running version alone.
    arguments.remove(tilo_workspace_service::workspaces::IF_ABSENT);
    match super::dev_builds::ask_as_person(
        workspaces,
        workspace,
        tilo_action_policy::roles::governance::INSTALL_APP,
        serde_json::Value::Object(arguments),
    ) {
        Ok(tilo_actions::remote::ReceiptStatus::Completed { .. }) => {
            tracing::info!(app = %held.app, version = %held.version, workspace, "the workspace runs the package installed here");
        }
        Ok(status) => {
            tracing::warn!(app = %held.app, workspace, ?status, "the workspace did not move to the package installed here");
        }
        Err(unasked) => {
            tracing::warn!(app = %held.app, workspace, ?unasked, "the workspace did not move to the package installed here");
        }
    }
}

/// Declare the runtime builds this host carries in itself, as the signed manifest it was packaged
/// with names them: the exact Tilo runtime build it links and the runtimes it was built against
/// (`optional-runtimes`). A phone calls this with the manifest the APK it runs from carries,
/// before its daemon starts. The follower then installs an app that names one of those builds
/// without fetching it, and refuses one that names another: the device starts no process a
/// fetched runtime bundle could run in.
///
/// # Errors
/// The manifest names no exact build for the Tilo runtime it links, or the host declared its
/// carried runtimes already.
pub fn carry_runtimes(manifest: &tilo_app_package::Manifest) -> Result<(), String> {
    // The builds are the host's because its own signed manifest names them: an unsigned or
    // rewritten manifest claims nothing this device may run an app on.
    manifest
        .verify_signature()
        .map_err(|error| format!("this host's manifest is not its publisher's: {error}"))?;
    let mut builds: Vec<String> = Vec::new();
    if let Some(runtime) = manifest
        .package
        .runtime
        .as_deref()
        .filter(|runtime| !runtime.is_empty())
    {
        let version = runtime
            .split_once('/')
            .map_or(runtime, |(_, version)| version);
        if runtime_bundle::split_abi_version(version).is_none() {
            return Err(format!(
                "the app's manifest names {runtime}, and a host must declare the exact Tilo runtime \
                 build it carries (`tilo-runtime/<release>+native.<digest>`)"
            ));
        }
        builds.push(runtime.to_owned());
    }
    builds.extend(
        manifest
            .package
            .required_runtimes
            .iter()
            .filter(|runtime| !runtime.is_empty())
            .cloned(),
    );
    runtime_bundle::carry_in_host(builds).map_err(|error| error.to_string())
}

/// The runtime builds this device carries, for the words a refusal says.
fn carried_list() -> String {
    let builds = runtime_bundle::carried_builds();
    if builds.is_empty() {
        "no runtime in itself".to_owned()
    } else {
        builds.join(", ")
    }
}

/// Install the signed packages `folder` carries (`<root>.tapp` each) into this device's store,
/// through the one installer: what a phone's first start does with the packages its APK carried,
/// so a workspace it founds runs them and it opens them as any verified install. Answers each
/// package the store refused, with why in words; a refused one is not cached.
#[must_use]
pub fn install_carried_apps(folder: &std::path::Path) -> Vec<(String, String)> {
    crate::apps::carried_install::install_carried_apps(folder)
}

/// Where the cache keeps the Flatpak references its daemon installed.
#[cfg(target_os = "linux")]
const FLATPAKS_FILE: &str = "flatpaks.json";

/// Where the cache keeps the apps the follower installed: the only ones it removes.
const FOLLOWED_FILE: &str = "followed.json";

/// What one workspace's tree names: its Flatpak references and its apps.
#[derive(Default)]
struct Named {
    flatpaks: Vec<String>,
    apps: Vec<String>,
}

/// The apps the follower installed, by id.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Followed {
    #[serde(default)]
    apps: std::collections::BTreeSet<String>,
}

impl Followed {
    fn read(path: &Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        tilo_files::native::atomic::write(path, &bytes)
            .map_err(|error| format!("{}: {error}", path.display()))
    }
}

impl PackageCache {
    /// What the cache publishes, named in the language read now: built for each answer.
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![tilo_resource::offer::<PackageReadings>(
            tilo_resource::offer::<PackageChanges>(tilo_resource::typed_resource::<Packages>(
                &self.resource,
                "Packages",
            )),
        )]
    }

    /// Install each version `workspace` names that the cache lacks, answering what it named.
    async fn keep_named(
        self: &Arc<Self>,
        workspaces: &Arc<super::workspaces::ServiceWorkspaces>,
        workspace: &str,
    ) -> Named {
        #[cfg(test)]
        watched::installing_began();
        let Ok(versions) = workspaces.copies().app_versions(workspace).await else {
            // A tree this device cannot read now names nothing it may remove: keep every app.
            return Named {
                apps: self.followed().apps.into_iter().collect(),
                ..Named::default()
            };
        };
        let mut named = Named::default();
        // The registries this workspace fetches from, read once for its apps.
        let registries = Arc::new(
            app_cli::config::registries_from_rows(&serde_json::json!({
                "registries": workspaces.copies().registries(workspace).await.unwrap_or_default(),
            }))
            .unwrap_or_default(),
        );
        let listed = serde_json::to_string(&registries).unwrap_or_default();
        // Whose packages this workspace trusts, read once for its apps.
        let lists = trust_lists(
            workspaces
                .copies()
                .package_trust(workspace)
                .await
                .unwrap_or_default(),
        );
        for installed in versions {
            // A package the person installed here since the workspace chose its version, from a
            // file, a registry or a build of theirs, is the version they asked for: the
            // workspace moves to it, through its own install, as an install from the Store
            // moves it. Fetching the version it ran before would put the old one back over the
            // person's install, and the store would judge the app's changes by a surface it no
            // longer runs.
            if self.move_to_held_aside(workspaces, workspace, &installed, &mut named) {
                continue;
            }
            let release = installed.release;
            named.apps.push(release.app.clone());
            // A pending app names no version: there is nothing to fetch until it is installed.
            if release.pending.is_some() {
                continue;
            }
            if let Some(reference) = release.payload.flatpak_reference() {
                // Flatpak is Linux's: elsewhere the record syncs, and another device runs it.
                #[cfg(target_os = "linux")]
                {
                    // Flatpak takes minutes to fetch an app; it is no work for the reactor.
                    let cache = Arc::clone(self);
                    let wanted = reference.to_owned();
                    installing_aside("app-flatpak", move || cache.keep_flatpak(&wanted));
                }
                named.flatpaks.push(reference.to_owned());
                continue;
            }
            self.writer
                .named
                .lock_recover()
                .insert(release.app.clone(), release.package.clone());
            if self.runs(&release.package) || self.cannot_run_under(&release.package, &listed) {
                // Installed, or refused under these repositories and not retried.
                continue;
            }
            // A version from a registry names no file: the registries offer it.
            let Some(file) = release.file.clone() else {
                let cache = Arc::clone(self);
                let lists = lists.clone();
                let registries = Arc::clone(&registries);
                installing_aside("app-fetch", move || {
                    cache.fetch_offered(&release, &lists, &registries);
                });
                continue;
            };
            if let Some(bytes) = workspaces
                .copies()
                .installed_package(workspace, &release.app)
                .await
            {
                self.install_named_aside(release, bytes, &lists, &registries);
                continue;
            }
            let Some(content) = workspaces.record_content_service() else {
                continue;
            };
            let route = tilo_workspace_service::content::CrdtRoute::app(
                release.app.clone(),
                workspace.to_owned(),
            );
            if let Some(bytes) = content.kept(&route, &file) {
                self.install_named_aside(release, bytes, &lists, &registries);
                continue;
            }
            // Asked of the workspace; installed when its bytes arrive.
            self.writer.rows.fetching(&release, 0, None);
            let mut news = content.subscribe(&route);
            content.want(&route, &file);
            let cache = Arc::clone(self);
            let lists = lists.clone();
            let registries = Arc::clone(&registries);
            tilo_rt::part().spawn(async move {
                while let Some(arrived) = news.recv().await {
                    if arrived.hash == file
                        && arrived.state == tilo_workspace_service::content::ContentState::Resolved
                    {
                        let cache = Arc::clone(&cache);
                        installing_aside("app-install", move || {
                            cache.install_named(&release, &arrived.bytes, &lists, &registries);
                        });
                        return;
                    }
                }
            });
        }
        named
    }

    /// The release of `installed`'s app this device holds, when the person installed it here
    /// after the workspace chose the version it runs and it is another package: what the
    /// workspace moves to. `None` where the workspace keeps its version: the device holds the
    /// same package, an older install, none that is signed, or the workspace pins its version.
    fn held_since(
        &self,
        installed: &tilo_peer_state::InstalledApp,
    ) -> Option<tilo_peer_state::workspace_membership::AppRelease> {
        let release = &installed.release;
        if release.pending.is_some() || release.pinned || release.dev {
            return None;
        }
        let catalog =
            package_store::Catalog::at(&self.writer.root, package_store::SystemStore::from_env());
        let package = catalog.find(&release.app).ok()??;
        // Seconds against nanoseconds: an install in the same second as the workspace's choice
        // counts as after it, and is the same package where the choice was its own install.
        let chosen_secs = installed.installed_at_ns / 1_000_000_000;
        if package
            .package_id_hex
            .eq_ignore_ascii_case(&release.package)
            || package.installed_at < chosen_secs
        {
            return None;
        }
        tilo_workspace_service::workspaces::release_of_held(&package)
    }

    /// Move `workspace` to the package of `installed`'s app this device holds, on the install
    /// pool, when [`Self::held_since`] names one, the app named as one the workspace runs:
    /// whether it moves.
    fn move_to_held_aside(
        &self,
        workspaces: &Arc<super::workspaces::ServiceWorkspaces>,
        workspace: &str,
        installed: &tilo_peer_state::InstalledApp,
        named: &mut Named,
    ) -> bool {
        let Some(held) = self.held_since(installed) else {
            return false;
        };
        named.apps.push(held.app.clone());
        let key = (workspace.to_owned(), held.app.clone(), held.package.clone());
        if !self
            .writer
            .moving_to_held
            .lock_recover()
            .insert(key.clone())
        {
            return true;
        }
        let workspaces = Arc::clone(workspaces);
        let workspace = workspace.to_owned();
        let moving_to_held = Arc::clone(&self.writer.moving_to_held);
        installing_aside("app-held", move || {
            struct Guard(
                Arc<Mutex<std::collections::BTreeSet<(String, String, String)>>>,
                (String, String, String),
            );
            impl Drop for Guard {
                fn drop(&mut self) {
                    self.0.lock_recover().remove(&self.1);
                }
            }
            let _guard = Guard(moving_to_held, key);
            move_to_held(&workspaces, &workspace, &held);
        });
        true
    }

    /// The apps the follower installed.
    fn followed(&self) -> Followed {
        let path = self.writer.root.join(FOLLOWED_FILE);
        Followed::read(&path).unwrap_or_else(|error| {
            tracing::warn!(%error, "the apps this device's follower installed are not read");
            Followed::default()
        })
    }

    /// Mark `app` as one the follower installed.
    fn mark_followed(&self, app: &str) {
        let _serial = self.writer.followed.lock_recover();
        let path = self.writer.root.join(FOLLOWED_FILE);
        let mut followed = self.followed();
        if followed.apps.insert(app.to_owned())
            && let Err(error) = followed.save(&path)
        {
            tracing::warn!(%error, "the apps this device's follower installed are not kept");
        }
    }

    /// Remove each app the follower installed that no workspace names any more, then collect
    /// what nothing runs on now. An app installed some other way is never removed here.
    fn drop_followed_not_named(&self, named: &std::collections::BTreeSet<String>) {
        let _serial = self.writer.followed.lock_recover();
        let path = self.writer.root.join(FOLLOWED_FILE);
        let mut followed = self.followed();
        let going: Vec<String> = followed
            .apps
            .iter()
            .filter(|app| !named.contains(*app))
            .cloned()
            .collect();
        if going.is_empty() {
            return;
        }
        for app in going {
            let removed = self.writer.apply(package_actions::Change::Uninstall {
                app: app.clone(),
                // What the person made with it stays: the workspace may name the app again.
                saved_data: package_actions::SavedData::Keep,
                dry_run: false,
            });
            match removed {
                Ok(_) => {
                    followed.apps.remove(&app);
                    tracing::info!(%app, "removed the app no workspace names");
                }
                Err(error) => {
                    tracing::warn!(%app, %error, "the app no workspace names did not remove");
                }
            }
        }
        if let Err(error) = followed.save(&path) {
            tracing::warn!(%error, "the apps this device's follower installed are not kept");
        }
        if let Err(error) = self.writer.apply(package_actions::Change::Collect {
            dry_run: false,
            grace_secs: runtime_bundle::gc::DEFAULT_GRACE_SECS,
            max_store_bytes: package_store::DEFAULT_MAX_STORE_BYTES,
        }) {
            tracing::warn!(%error, "what no app runs on was not collected");
        }
    }

    /// Install the Flatpak `reference` into the device's system installation, unless this device
    /// already installed it or it is already there.
    #[cfg(target_os = "linux")]
    fn keep_flatpak(&self, reference: &str) {
        let flatpak = package_actions::flatpak::Flatpak::from_env();
        if !flatpak.available() {
            // The record syncs all the same: another of the person's devices runs it.
            return;
        }
        let _serial = self.writer.flatpaks.lock_recover();
        let path = self.writer.root.join(FLATPAKS_FILE);
        let mut kept = match package_actions::flatpak::Kept::read(&path) {
            Ok(kept) => kept,
            Err(error) => {
                tracing::warn!(%error, "the Flatpaks this device installed are not read");
                return;
            }
        };
        if kept.references.iter().any(|kept| kept == reference) {
            return;
        }
        // Flathub is where the apps a workspace names come from; adding it is best effort, as a
        // device that already reads it keeps its own configuration.
        if let Err(error) = flatpak.flathub_add() {
            tracing::warn!(%error, "Flathub is not a Flatpak remote on this device");
        }
        match flatpak.install(reference) {
            Ok(()) => {
                kept.references.push(reference.to_owned());
                kept.references.sort();
                kept.references.dedup();
                if let Err(error) = kept.save(&path) {
                    tracing::warn!(%error, "the Flatpaks this device installed are not kept");
                }
                tracing::info!(%reference, "installed the Flatpak a workspace runs");
            }
            Err(error) => {
                tracing::warn!(%reference, %error, "the Flatpak a workspace runs did not install");
            }
        }
    }

    /// Remove the Flatpaks this device installed that no workspace names any more.
    #[cfg(target_os = "linux")]
    fn drop_flatpaks_not_named(&self, named: &std::collections::BTreeSet<String>) {
        let flatpak = package_actions::flatpak::Flatpak::from_env();
        if !flatpak.available() {
            return;
        }
        let _serial = self.writer.flatpaks.lock_recover();
        let path = self.writer.root.join(FLATPAKS_FILE);
        let Ok(mut kept) = package_actions::flatpak::Kept::read(&path) else {
            return;
        };
        let still_named: std::collections::BTreeSet<&str> = named
            .iter()
            .filter_map(|reference| reference.split('/').nth(1))
            .collect();
        let going: Vec<String> = kept
            .references
            .iter()
            .filter(|reference| !named.contains(*reference))
            .filter(|reference| {
                // A different branch of an app another workspace still names stays.
                !reference
                    .split('/')
                    .nth(1)
                    .is_some_and(|app| still_named.contains(app))
            })
            .cloned()
            .collect();
        for reference in going {
            let app = reference.split('/').nth(1).unwrap_or_default();
            match flatpak.remove(app) {
                Ok(()) => {
                    kept.references.retain(|kept| kept != &reference);
                    tracing::info!(%reference, "removed the Flatpak no workspace names");
                }
                Err(error) => {
                    tracing::warn!(%reference, %error, "the Flatpak no workspace names did not remove");
                }
            }
        }
        if let Err(error) = kept.save(&path) {
            tracing::warn!(%error, "the Flatpaks this device installed are not kept");
        }
    }

    /// Fetch `release` from the workspace's `registries` that offer it, checked against the root,
    /// publisher and surface it names, and install it.
    fn fetch_offered(
        &self,
        release: &tilo_peer_state::workspace_membership::AppRelease,
        lists: &TrustLists,
        registries: &app_cli::config::RegistriesFile,
    ) {
        if self.superseded(release) {
            return;
        }
        self.writer.rows.fetching(release, 0, None);
        let fetched = app_cli::config::with_registries(registries.clone(), || {
            for registry in registries.enabled() {
                let Ok(offers) = app_cli::version_offers(&release.app, &registry.name) else {
                    continue;
                };
                let Some(offer) = offers.into_iter().find(|offer| {
                    offer
                        .tapp_root_hash_hex
                        .eq_ignore_ascii_case(&release.package)
                        && offer
                            .publisher_pubkey_hex
                            .eq_ignore_ascii_case(&release.publisher)
                }) else {
                    continue;
                };
                // An offer that names another surface than the release is not that version. One
                // of them naming none says nothing: the bytes are checked as they arrive.
                if !release.surface.is_empty()
                    && !offer.tapp_surface_hex.is_empty()
                    && !offer
                        .tapp_surface_hex
                        .eq_ignore_ascii_case(&release.surface)
                {
                    return Err(format!(
                        "{} offers version {} with another surface than the workspace records",
                        registry.name, release.version
                    ));
                }
                let staged = self.staging()?;
                let rows = &self.writer.rows;
                app_cli::install::fetch_verified(&offer, staged.path(), &mut |progress| {
                    rows.fetching(release, progress.received, progress.total);
                })
                .map_err(|error| error.to_string())?;
                let bytes = std::fs::read(staged.path()).map_err(|error| error.to_string())?;
                return Ok((bytes, registry.base_url.clone()));
            }
            Err(format!(
                "no repository offers version {} of {}",
                release.version, release.app
            ))
        });
        match fetched {
            Ok((bytes, registry)) => {
                self.install_bytes(release, &bytes, lists, registries, Some(registry));
            }
            Err(error) => {
                self.writer.rows.arrived(&release.app);
                tracing::warn!(app = %release.app, %error, "the version a workspace runs is not here");
            }
        }
    }

    /// A file to download a package into, beside the content it is kept with once it checks: the
    /// directory is made on a device's first fetch.
    fn staging(&self) -> Result<tempfile::NamedTempFile, String> {
        let dir = self.writer.content.dir();
        std::fs::create_dir_all(dir)
            .and_then(|()| tempfile::NamedTempFile::new_in(dir))
            .map_err(|error| format!("{}: {error}", dir.display()))
    }

    /// Whether the cache has the package `package` (its root, hex).
    /// Whether the workspace has named another version of `release`'s app since, or this one is
    /// installed already: an install started for it is set aside.
    fn superseded(&self, release: &tilo_peer_state::workspace_membership::AppRelease) -> bool {
        let newer = self
            .writer
            .named
            .lock_recover()
            .get(&release.app)
            .is_some_and(|named| !named.eq_ignore_ascii_case(&release.package));
        if newer {
            // The newer version's own install reports its progress and its arrival.
            return true;
        }
        if self.runs(&release.package) {
            self.writer.rows.arrived(&release.app);
            return true;
        }
        false
    }

    fn runs(&self, package: &str) -> bool {
        let Ok(id) = package_actions::image_id(package) else {
            return false;
        };
        package_store::Catalog::at(&self.writer.root, package_store::SystemStore::from_env())
            .find_package(id)
            .is_ok_and(|found| found.is_some())
    }

    /// [`Self::install_named`] off the reactor: installing fetches the runtime and engines the
    /// app needs from the registries over blocking HTTP, which must never run on an async task.
    fn install_named_aside(
        self: &Arc<Self>,
        release: tilo_peer_state::workspace_membership::AppRelease,
        bytes: Vec<u8>,
        lists: &TrustLists,
        registries: &Arc<app_cli::config::RegistriesFile>,
    ) {
        let cache = Arc::clone(self);
        let lists = lists.clone();
        let registries = Arc::clone(registries);
        installing_aside("app-install", move || {
            cache.install_named(&release, &bytes, &lists, &registries);
        });
    }

    /// Install `bytes`, the package file the workspace keeps of `release`, bound to the package
    /// root and publisher it names.
    fn install_named(
        &self,
        release: &tilo_peer_state::workspace_membership::AppRelease,
        bytes: &[u8],
        lists: &TrustLists,
        registries: &app_cli::config::RegistriesFile,
    ) {
        if release.check_file(bytes).is_err() {
            self.writer.rows.arrived(&release.app);
            tracing::warn!(app = %release.app, "a workspace's package file is not the version it names");
            return;
        }
        self.install_bytes(release, bytes, lists, registries, None);
    }

    /// Install `bytes`, a package file of `release`, bound to the package root and publisher it
    /// names: first the runtime it runs on and the engines it requires, from the workspace's
    /// `registries`, so the app never lands without them.
    fn install_bytes(
        &self,
        release: &tilo_peer_state::workspace_membership::AppRelease,
        bytes: &[u8],
        lists: &TrustLists,
        registries: &app_cli::config::RegistriesFile,
        payload_from: Option<String>,
    ) {
        let _one_at_a_time = self.writer.installing.lock_recover();
        let listed = serde_json::to_string(registries).unwrap_or_default();
        if self.superseded(release) || self.cannot_run_under(&release.package, &listed) {
            return;
        }
        if let Err(error) = self.keep_runtimes(release, bytes, lists, registries) {
            self.writer.rows.arrived(&release.app);
            // Said once under these repositories: only their change tries the package again.
            self.writer.cannot_run.send_modify(|packages| {
                packages.insert(release.package.to_ascii_lowercase(), listed.clone());
            });
            self.writer.rows.failed(&release.app, error.clone());
            tracing::warn!(app = %release.app, %error, "what the version a workspace runs runs on is not here");
            return;
        }
        if self.install_package(release, bytes, lists, payload_from) {
            self.writer.cannot_run.send_if_modified(|packages| {
                packages
                    .remove(&release.package.to_ascii_lowercase())
                    .is_some()
            });
            self.mark_followed(&release.app);
        }
    }

    /// Install the runtime `bytes`' app runs on and the engines its manifest requires, each that
    /// this device lacks, from the first of `registries` that offers it.
    fn keep_runtimes(
        &self,
        release: &tilo_peer_state::workspace_membership::AppRelease,
        bytes: &[u8],
        lists: &TrustLists,
        registries: &app_cli::config::RegistriesFile,
    ) -> Result<(), String> {
        let tapp = tilo_app_package::tapp::read(
            std::io::Cursor::new(bytes),
            &mut tilo_app_package::DiscardBlobs,
        )
        .map_err(|error| error.to_string())?;
        let manifest = &tapp.meta.manifest;
        // The interfaces it speaks are the first thing it runs on: a version built against ones
        // this Tilo no longer serves never installs, so the device says so once and the updater
        // moves the workspace to a release that runs here.
        let unmet = package_store::interfaces::unmet(
            package_store::interfaces::system_interfaces().as_ref(),
            manifest,
        );
        if !unmet.is_empty() {
            return Err(format!(
                "{} {} was built for another version of Tilo: it needs system interfaces this \
                 Tilo does not provide: {}",
                release.app,
                release.version,
                registry_types::interfaces::describe_unmet(&unmet)
            ));
        }
        for runtime in app_cli::install::named_runtimes(manifest) {
            if package_store::runtime_installed(&runtime) {
                continue;
            }
            // A host that carries its runtimes in itself (a phone's APK) runs the app on the
            // exact builds its own signed manifest names; one it does not carry is never fetched
            // for it, since the device starts no process to run a fetched bundle in.
            if runtime_bundle::carried(&runtime).is_some() {
                continue;
            }
            // A Mac's or a Windows computer's Tilo runtime is the program it installed, not a
            // bundle a repository offers: a build it does not run is refused here, by name.
            if let Some(reason) = app_cli::install::host_refusal(&runtime, app_cli::install::HOST) {
                return Err(reason);
            }
            if !runtime_bundle::carried_builds().is_empty() {
                return Err(format!(
                    "this app needs the runtime {runtime}, and this device carries {}",
                    carried_list()
                ));
            }
            let offer = app_cli::config::with_registries(registries.clone(), || {
                app_cli::runtime_offer_from_enabled(&runtime)
            })?
            .ok_or_else(|| format!("no repository offers the runtime {runtime}"))?;
            let staged = self.staging()?;
            let rows = &self.writer.rows;
            app_cli::install::fetch_verified(&offer, staged.path(), &mut |progress| {
                rows.fetching(release, progress.received, progress.total);
            })
            .map_err(|error| error.to_string())?;
            let runtime_bytes = std::fs::read(staged.path()).map_err(|error| error.to_string())?;
            // The runtime is held to the surface its own bytes carry: an offer may name none.
            let needed = tilo_peer_state::workspace_membership::AppRelease {
                app: offer.package_id.clone(),
                version: offer.version.clone(),
                surface: app_registry::publisher::entry::surface_hex(&runtime_bytes)
                    .map_err(|error| format!("the runtime {runtime}'s surface: {error:#}"))?,
                package: offer.tapp_root_hash_hex.clone(),
                publisher: offer.publisher_pubkey_hex.clone(),
                payload: tilo_peer_state::workspace_membership::AppPayload::Tapp,
                ..tilo_peer_state::workspace_membership::AppRelease::default()
            };
            let payload_from = registries
                .enabled()
                .find(|registry| registry.name == offer.registry)
                .map(|registry| registry.base_url.clone());
            if !self.install_package(&needed, &runtime_bytes, lists, payload_from) {
                return Err(format!("the runtime {runtime} did not install"));
            }
        }
        Ok(())
    }

    /// Install `bytes`, a package file of `release`, bound to the package root and publisher it
    /// names; whether it installed.
    fn install_package(
        &self,
        release: &tilo_peer_state::workspace_membership::AppRelease,
        bytes: &[u8],
        lists: &TrustLists,
        payload_from: Option<String>,
    ) -> bool {
        // The surface the package's own bytes carry is the one it publishes. The workspace's
        // release names it, and a package that carries another is not that version. A release
        // that names none (one recorded before releases named their surface) leaves it unknown:
        // the bytes say what the package publishes.
        let surface = match package_surface(bytes) {
            Ok(surface) => surface,
            Err(error) => {
                self.writer.rows.arrived(&release.app);
                tracing::warn!(app = %release.app, %error, "the package's surface does not read: it is not installed");
                return false;
            }
        };
        let carried = surface.as_ref().map_or("", |(hash, _)| hash.as_str());
        if !release.surface.is_empty() && !carried.eq_ignore_ascii_case(&release.surface) {
            self.writer.rows.arrived(&release.app);
            tracing::warn!(
                app = %release.app,
                version = %release.version,
                recorded = %release.surface,
                carried,
                "the package carries another surface than the version the workspace runs: it is not installed"
            );
            return false;
        }
        let hash = blake3::hash(bytes).to_hex();
        let hash = hash.as_str();
        let kept = std::fs::create_dir_all(self.writer.content.dir()).and_then(|()| {
            tilo_files::native::atomic::write(&self.writer.content.dir().join(hash), bytes)
        });
        if let Err(error) = kept {
            self.writer.rows.arrived(&release.app);
            tracing::warn!(app = %release.app, %error, "the device could not keep a workspace's package file");
            return false;
        }
        let change = package_actions::Change::Install {
            file: package_actions::Uploaded {
                source: format!("tilo.content:{hash}"),
            },
            trust: package_actions::Trust {
                require_package_root: Some(release.package.clone()),
                require_publisher: Some(release.publisher.clone()),
                require_attestor: None,
                allow_self_signed: release.dev,
                attestors: lists.0.clone(),
                revoked: lists.1.clone(),
            },
            pinned: false,
            replacement: package_actions::Replacement::Replace,
            ignore_missing_runtime: false,
            dry_run: false,
            payload_from,
        };
        let applied = self.writer.apply(change);
        self.writer.rows.arrived(&release.app);
        match applied {
            Ok(_) => {
                tracing::info!(app = %release.app, version = %release.version, "installed the version a workspace runs");
                true
            }
            Err(error) => {
                tracing::warn!(app = %release.app, %error, "the version a workspace runs did not install");
                false
            }
        }
    }
}

/// The compiled surface the package `bytes` carries: its hash, as a release names it, and its
/// bytes. `None` for a package that publishes none.
fn package_surface(bytes: &[u8]) -> Result<Option<(String, Vec<u8>)>, String> {
    let mut blobs = std::collections::BTreeMap::new();
    let tapp =
        tilo_app_package::tapp::read(bytes, &mut blobs).map_err(|error| error.to_string())?;
    let Some(hash) = tapp.meta.collection.entries.get("surface.json") else {
        return Ok(None);
    };
    let file = blobs
        .remove(hash)
        .ok_or("the package names a surface.json it does not carry")?;
    collab_types::surface::SurfaceFile::compiled(&file)
        .map_err(|error| format!("the package's surface.json: {error}"))?;
    Ok(Some((blake3::hash(&file).to_hex().to_string(), file)))
}

#[cfg(test)]
#[path = "packages_follower_tests.rs"]
mod follower_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// However many installs are asked at once, they run on the installs' few threads: a host
    /// that names hundreds of apps across its workspaces keeps threads for its answers.
    #[test]
    fn many_installs_run_on_a_few_threads() {
        let (ran, runs) = std::sync::mpsc::channel();
        for _ in 0..200 {
            let ran = ran.clone();
            installing_aside("app-fetch", move || {
                let thread = std::thread::current().name().map(str::to_owned);
                ran.send(thread).ok();
            });
        }
        drop(ran);
        let threads: std::collections::BTreeSet<_> = runs.iter().collect();
        assert!(
            threads.len() <= INSTALL_THREADS,
            "the installs ran on {} threads: {threads:?}",
            threads.len()
        );
        assert!(
            threads.iter().all(|name| name
                .as_deref()
                .is_some_and(|name| name.starts_with("app-install"))),
            "{threads:?}"
        );
    }

    /// A cache whose store has the one package `installed`, named by its root.
    fn cache_with_installed(installed: [u8; 32], root: &Path) -> PackageCache {
        std::fs::write(
            root.join("registry.toml"),
            format!(
                "[[entry]]\nid = \"so.tilo.files\"\nversion = \"1.0.0\"\n\
                 package_id_hex = \"{}\"\npublisher_key_hex = \"{}\"\n\
                 payload_root = \"{}\"\nmanifest_path = \"{}\"\n",
                hex::encode(installed),
                hex::encode([2; 32]),
                root.join("payloads").join(hex::encode(installed)).display(),
                root.join("pkgs")
                    .join(hex::encode(installed))
                    .join("manifest.toml")
                    .display(),
            ),
        )
        .unwrap();
        PackageCache::new(
            &SigningKey::from_bytes(&[7; 32]),
            true,
            root,
            Arc::new(DeviceContent::at(root)),
        )
    }

    /// A development build the device installed while its person's services were starting is
    /// installed in the workspace they serve once they serve it, as one installed after is.
    #[test]
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the workspaces and their service stay up until the test ends"
    )]
    fn a_development_build_installed_before_the_workspace_is_served_reaches_it() {
        let directory = tempfile::tempdir().unwrap();
        let key = SigningKey::from_bytes(&[5; 32]);
        let cache = PackageCache::new(
            &key,
            true,
            &directory.path().join("packages"),
            Arc::new(DeviceContent::at(&directory.path().join("content"))),
        );
        let device = tilo_app_package::SigningIdentity::from_signing_key(key);
        let id = tilo_app_package::dev_app_id(
            super::super::dev_builds::tests::OF,
            &device.public_key_bytes(),
        );
        let report = cache
            .writer
            .in_workspace(package_actions::Report {
                installed: Some(id.clone()),
                package: Some(super::super::dev_builds::tests::dev_build(&device)),
                ..package_actions::Report::default()
            })
            .unwrap();
        assert_eq!(
            report.lines,
            ["installed in the workspace once this device serves it"],
            "the person is told where it goes"
        );
        let placed = tilo_desktop_model::WorkspaceId::new();
        let (workspaces, _home) = tilo_rt::part()
            .block_on(super::super::workspaces::ServiceWorkspaces::test_hosting(
                placed,
            ))
            .unwrap();
        cache
            .install_dev_builds_in(Arc::new(super::super::dev_builds::DevBuilds::new(
                Arc::clone(&workspaces),
                placed.to_string(),
            )))
            .expect("the waiting build is installed")
            .join()
            .unwrap();
        assert!(
            tilo_rt::part()
                .block_on(workspaces.copies().app_versions(&placed.to_string()))
                .unwrap()
                .unwrap()
                .iter()
                .any(|installed| installed.release.app == id && installed.release.dev),
            "the workspace runs the build it was handed once it served"
        );
    }

    #[test]
    fn a_version_the_cache_has_is_run_without_fetching_it() {
        let store = tempfile::tempdir().unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        // The store is this test's whole answer: the image's own is not read over it.
        env.remove("TILO_APPS_SYSTEM_DIR")
            .set("TILO_APPS_DATA_DIR", store.path());
        let installed = [9; 32];
        let cache = cache_with_installed(installed, store.path());
        assert!(
            cache.runs(&hex::encode(installed)),
            "a package the cache has is installed, so the follower never fetches it"
        );
        assert!(
            !cache.runs(&hex::encode([4; 32])),
            "a package the cache lacks is the follower's to fetch"
        );
    }

    /// This device answers a development build only to the person's own program: a link caller,
    /// the system, and an agent's session handed over by a seat each read why they install none.
    #[test]
    fn only_the_persons_own_program_is_answered_a_development_build() {
        let directory = tempfile::tempdir().unwrap();
        let key = SigningKey::from_bytes(&[6; 32]);
        let cache = PackageCache::new(
            &key,
            true,
            &directory.path().join("packages"),
            Arc::new(DeviceContent::at(&directory.path().join("content"))),
        );
        let target = tilo_actions::remote::RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(
                resource(&key.verifying_key().to_bytes()),
                "install-dev",
            ),
        };
        let request = || InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation: InvocationId::new(),
            target: target.clone(),
            argument: InvokeArgument::Json(serde_json::Map::new()),
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        for (who, refused) in [
            (
                "a link caller",
                Caller::authenticated([7; 32], [8; 32]).in_workspace("w"),
            ),
            ("the system", Caller::local_system()),
            (
                "an agent's session",
                Caller::local_agent(String::from("an-agent"), String::from("person"))
                    .handed_by_seat(3, "an-agent"),
            ),
            (
                "a plain program of the account",
                Caller::local_person(String::from("person"))
                    .from_program("npm")
                    .with_program_image("/usr/bin/npm".to_owned(), [4; 32]),
            ),
        ] {
            let answer = cache
                .invoke(&refused, request())
                .wait_timeout(std::time::Duration::from_secs(10))
                .ok()
                .flatten()
                .expect("the device answers")
                .expect_err("no development build is installed for it");
            let ActionCallError::Refused { reason } = answer else {
                panic!("{who} is refused: {answer:?}");
            };
            assert!(
                reason.contains("never by a key, a visitor, an agent, the system or a plain")
                    || reason.contains("never by an agent's session"),
                "{who} reads why: {reason}"
            );
        }
        // A program the person's shell handed over after their yes still installs: it is not
        // refused at the admission, and the change is its own to make.
        let handed = Caller::local_person(String::from("person"))
            .from_program("app")
            .handed_by_seat(3, "app");
        let answer = cache
            .invoke(&handed, request())
            .wait_timeout(std::time::Duration::from_secs(10))
            .ok()
            .flatten()
            .expect("the device answers");
        assert!(
            !matches!(
                &answer,
                Err(ActionCallError::Refused { reason }) if reason.contains("never by")
            ),
            "a program the shell handed over is admitted: {answer:?}"
        );
    }
}
