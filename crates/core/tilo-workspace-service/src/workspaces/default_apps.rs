//! The apps a workspace made on this device starts with.
//!
//! A new workspace runs the default collection: the apps `dist/apps/app-collections.toml`
//! names, compiled into [`fleet_catalogue::default_apps`] from that one list, so a workspace made on
//! any host, in the OS image or not, starts with the same apps. Each is recorded as the release
//! the configured registries offer now — its version, the surface its changes are decided
//! against, the package root and the publisher — and never as a file the workspace keeps. A
//! device whose image already carries that package opens it without fetching; one that does not
//! fetches it by root from the workspace's registries.
//!
//! The catalogue each registry last answered with is read here, so founding a workspace asks no
//! registry over the network and waits on none: the Store asks when a person opens it, and this
//! device's updater on its own schedule. A default app no catalogue offers — a device fresh from
//! its install, or one that has listed none yet — is recorded as the release the device's package
//! cache already holds of it: its version, surface, package root and publisher are all known
//! there. Creating a workspace downloads no package. A default app neither offers is recorded
//! pending, with the reason the workspace's app list shows, until a registry or the device's
//! cache can resolve it and it is installed.

use app_cli::config::RegistriesFile;
use tilo_app_package::version::ReleaseChannel;
use tilo_lock::MutexRecover as _;
use tilo_peer_state::PackageRegistry;
use tilo_peer_state::workspace_membership::AppRelease;

/// One accepted registry entry, the registry it came from and that registry's channel.
type Offered = (app_cli::VerifiedEntry, String, ReleaseChannel);

/// `registries` as the rows `workspace/registries` keeps.
pub(super) fn registry_rows(registries: &RegistriesFile) -> Vec<PackageRegistry> {
    registries
        .registries
        .iter()
        .map(|registry| PackageRegistry {
            name: registry.name.clone(),
            base_url: registry.base_url.clone(),
            owner_pubkey_hex: registry.owner_pubkey_hex.clone(),
            enabled: registry.enabled,
            channel: match registry.channel {
                ReleaseChannel::Stable => "stable",
                ReleaseChannel::Development => "development",
            }
            .into(),
        })
        .collect()
}

/// The apps a workspace created on this device with `registries` starts with.
///
/// Private: this reads each registry's catalogue with a client that blocks, so it is only ever
/// reached from [`on_this_device_awaited`]'s thread, never from a task of the app runtime.
fn on_this_device(registries: &RegistriesFile) -> Vec<AppRelease> {
    resolve_in(
        fleet_catalogue::default_apps(),
        &offered(registries),
        package_store::Catalog::from_env().ok().as_ref(),
    )
}

/// [`resolve`] in one [`package_store::Catalog`] for every app, when there is one: a founding
/// looks up every default app, and a read of the store per app re-reads the registry that names
/// them each time.
fn resolve_in(
    defaults: &[&str],
    offered: &[Offered],
    catalog: Option<&package_store::Catalog>,
) -> Vec<AppRelease> {
    let held = catalog
        .map(|catalog| held_releases(catalog, defaults))
        .unwrap_or_default();
    resolve(defaults, offered, &|app| held.get(app).cloned())
}

/// The release of each default app this device can run, by the id the stores list it under: one
/// read of the user store's registry, rather than one per app a founding looks up.
fn held_releases(
    catalog: &package_store::Catalog,
    defaults: &[&str],
) -> std::collections::BTreeMap<String, AppRelease> {
    match catalog.list() {
        Ok(rows) => rows
            .into_iter()
            .filter(|package| defaults.contains(&package.id.as_str()))
            .filter_map(|package| {
                let release = release_of_held(catalog, &package)?;
                Some((package.id, release))
            })
            .collect(),
        Err(error) => {
            tracing::warn!(%error, "the package store's apps did not read; a workspace founds with the releases its cache answers");
            std::collections::BTreeMap::new()
        }
    }
}

/// [`on_this_device`] on a thread of its own, its answer awaited.
///
/// A workspace is founded from a host operation that runs on the app runtime's one thread: every
/// registry's kept catalogue is read and verified off the disk there, and that thread does not
/// stop to do the disk's work while the daemon's tasks go on.
pub(super) async fn on_this_device_awaited(registries: &RegistriesFile) -> Vec<AppRelease> {
    let asking = registries.clone();
    let (answered, heard) = tokio::sync::oneshot::channel();
    let started = std::thread::Builder::new()
        .name("tilo-registries".to_owned())
        .spawn(move || {
            let _ = answered.send(on_this_device(&asking));
        });
    let unasked = || {
        // No thread to ask on: the workspace starts with the releases this device's cache holds.
        resolve_in(
            fleet_catalogue::default_apps(),
            &[],
            package_store::Catalog::from_env().ok().as_ref(),
        )
    };
    match started {
        Ok(_) => heard.await.unwrap_or_else(|_| unasked()),
        Err(error) => {
            tracing::warn!(%error, "the registries are asked on no thread of their own");
            unasked()
        }
    }
}

/// Every entry the `registries`' catalogues carry, in their order: the catalogue each last
/// answered with, read from this device and verified here. Nothing is asked over the network:
/// founding a workspace must not resolve a registry's name or wait on one, as a device that
/// cannot reach it would on every start.
fn offered(registries: &RegistriesFile) -> Vec<Offered> {
    let mut offered = Vec::new();
    for registry in registries.enabled() {
        let Ok(entries) = app_cli::client::last_verified_entries(registry) else {
            // A registry never listed, or whose kept catalogue no longer verifies, offers
            // nothing here; the device's cache may still hold the app.
            continue;
        };
        for entry in entries {
            offered.push((entry, registry.name.clone(), registry.channel));
        }
    }
    offered
}

/// The releases of `defaults` the `offered` entries resolve to, in the order `defaults` names:
/// each app's newest version this machine runs, or the release `cached` answers. An app neither
/// offers is recorded pending, with the reason the workspace's app list shows.
fn resolve(
    defaults: &[&str],
    offered: &[Offered],
    cached: &dyn Fn(&str) -> Option<AppRelease>,
) -> Vec<AppRelease> {
    defaults
        .iter()
        .map(|app| match release_of(app, offered) {
            Some(release) => with_known_surface(release, cached),
            None => from_cache(app, cached).unwrap_or_else(|| pending(app)),
        })
        .collect()
}

/// Why a default app no registry offered and this device holds no copy of is recorded pending:
/// what the workspace's app list and the Store show of it, in a person's words.
const PENDING_REASON: &str = "No app source offers it yet, and this computer has no copy of it.";

/// [`PENDING_REASON`] as the release the workspace records: the app, and no version.
fn pending(app: &str) -> AppRelease {
    AppRelease {
        app: app.to_owned(),
        pending: Some(PENDING_REASON.to_owned()),
        ..AppRelease::default()
    }
}

/// `release` with the surface the device's cache knows of it, when the offer named none and the
/// cache holds that same package: its signed payload says what it publishes. An offer that names
/// none otherwise leaves it unknown, for the device that installs it to read from the bytes.
fn with_known_surface(
    mut release: AppRelease,
    cached: &dyn Fn(&str) -> Option<AppRelease>,
) -> AppRelease {
    if release.surface.is_empty()
        && let Some(held) = cached(&release.app)
        && held.package == release.package
    {
        release.surface = held.surface;
    }
    release
}

/// The release of `app` the device's package cache holds, when `cached` has one that validates.
fn from_cache(app: &str, cached: &dyn Fn(&str) -> Option<AppRelease>) -> Option<AppRelease> {
    let release = cached(app)?;
    match release.validate() {
        Ok(()) => Some(release),
        Err(error) => {
            tracing::warn!(app, %error, "the cached release cannot be a default app");
            None
        }
    }
}

/// The release of `app` this device's package store holds, as the workspace's `install` records
/// one: what opening an app the device has but the workspace does not run yet installs. `None`
/// when the store holds no compatible signed package of it.
#[must_use]
pub fn held_release(app: &str) -> Option<AppRelease> {
    let catalog = package_store::Catalog::from_env().ok()?;
    from_cache(app, &|app| {
        release_of_held(&catalog, &catalog.find(app).ok()??)
    })
}

/// The release of one app this device's package cache holds: the version installed, its signed
/// package root and publisher, and the compiled surface its signed payload ships.
///
/// A device may still hold an older app after a system update. The catalogue lists it
/// even when it cannot run, so check it before adopting its surface for the workspace.
#[must_use]
pub fn release_of_held(
    catalog: &package_store::Catalog,
    package: &package_store::InstalledPackage,
) -> Option<AppRelease> {
    if !catalog.unmet(package).is_empty() {
        return None;
    }
    if package.package_id_hex.is_empty() || package.publisher_key_hex.is_empty() {
        // A development fixture names no signed root: nothing a workspace can bind to.
        return None;
    }
    let surface = match package_store::integrity::signed_surface(package) {
        Some(bytes) => {
            let hash = blake3::hash(&bytes).to_hex().to_string();
            // The bytes a surface's hash names are the same bytes at every founding, so each is
            // parsed as a compiled surface once here rather than once per workspace founded.
            {
                let mut validated = VALIDATED.lock_recover();
                if !validated.contains(&hash) {
                    collab_types::surface::SurfaceFile::compiled(&bytes).ok()?;
                    validated.push(hash.clone());
                }
            }
            // A workspace founded with this release runs the app from its first frame, before any
            // member could answer for the surface: keep the bytes here, so the store that judges
            // the app's records declares its types rather than refusing them as undeclared. A
            // page keeps no surfaces of its own.
            #[cfg(not(target_arch = "wasm32"))]
            crate::surfaces::keep(&hash, &bytes);
            hash
        }
        None => String::new(),
    };
    Some(AppRelease {
        app: package.id.to_ascii_lowercase(),
        version: package.version.clone(),
        surface,
        package: package.package_id_hex.to_ascii_lowercase(),
        publisher: package.publisher_key_hex.to_ascii_lowercase(),
        ..AppRelease::default()
    })
}

/// The surfaces this process parsed as compiled surfaces, by hash: a founding looks up every
/// default app, and a surface's bytes do not change between foundings.
static VALIDATED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The release `app` resolves to among `offered`, or `None` when no registry offers it.
fn release_of(app: &str, offered: &[Offered]) -> Option<AppRelease> {
    for (entry, registry, channel) in offered {
        if entry.entry.package_id != app {
            continue;
        }
        let Some(running) = app_cli::entry_to_app_for_channel(entry, registry, *channel) else {
            continue;
        };
        let release = AppRelease {
            app: running.package_id.to_ascii_lowercase(),
            version: running.version,
            surface: running.tapp_surface_hex.to_ascii_lowercase(),
            package: running.tapp_root_hash_hex.to_ascii_lowercase(),
            publisher: running.publisher_pubkey_hex.to_ascii_lowercase(),
            ..AppRelease::default()
        };
        if let Err(error) = release.validate() {
            tracing::warn!(app, %error, "the registry's release cannot be a default app");
            continue;
        }
        return Some(release);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The verified entry `id` at `version`, running the package root `root` and signed by
    /// `publisher`, its version's surface `surface` (empty for a package that publishes none).
    fn entry(id: &str, version: &str, root: &str, publisher: &str, surface: &str) -> Offered {
        let json = format!(
            r#"{{"entry":{{"package_id":"{id}","name":{{"en":"An app"}},
            "description":{{"en":"d"}},"tagline":{{"en":"t"}},"images":{{}},
            "supported_languages":["en"],"categories":[],"source_url":null,"homepage":null,
            "publisher_pubkey_hex":"{publisher}","updated_at_unix":2,"signature_hex":"",
            "versions":[{{"version":"{version}","tapp_url":"https://registry.test/{id}.tapp",
            "tapp_root_hash_hex":"{root}","tapp_size_bytes":1,"released_at_unix":1,
            "tapp_blake3_hex":"{root}","tapp_surface_hex":"{surface}",
            "target":{{"platform":"tilo-os","architecture":"any","isa":"baseline"}}}}]}},
            "trust":"PublisherSigned","version_index":null}}"#
        );
        let verified: app_cli::VerifiedEntry = serde_json::from_str(&json).unwrap();
        (verified, "Tilo main".into(), ReleaseChannel::Stable)
    }

    #[test]
    fn a_default_app_resolves_to_the_release_a_registry_offers() {
        let root = "a".repeat(64);
        let publisher = "b".repeat(64);
        let surface = "c".repeat(64);
        let offered = vec![entry("so.tilo.files", "2.1.0", &root, &publisher, &surface)];
        let releases = resolve(&["so.tilo.files"], &offered, &|_| None);
        assert_eq!(
            releases,
            vec![AppRelease {
                app: "so.tilo.files".into(),
                version: "2.1.0".into(),
                surface,
                package: root,
                publisher,
                ..AppRelease::default()
            }]
        );
    }

    #[tokio::test]
    async fn a_default_app_no_registry_offers_yet_is_recorded_pending() {
        let root = "a".repeat(64);
        let surface = "c".repeat(64);
        let offered = vec![entry(
            "so.tilo.files",
            "2.1.0",
            &root,
            &"b".repeat(64),
            &surface,
        )];
        assert_eq!(
            resolve(&["so.tilo.notes"], &offered, &|_| None),
            vec![pending("so.tilo.notes")],
            "a default app the catalogue does not carry yet is recorded pending, with its reason"
        );
        // Founding a workspace with it records it, and the reason, as the founder's install: on
        // a device no registry answers and whose cache holds nothing, every default is pending.
        let dir = tempfile::tempdir().unwrap();
        let (store, config) = (dir.path().join("apps"), dir.path().join("store-config"));
        std::fs::create_dir_all(&store).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.remove("TILO_APPS_SYSTEM_DIR")
            .set("TILO_APPS_DATA_DIR", &store)
            .set("TILO_STORE_CONFIG_DIR", &config)
            .set("TILO_WORKSPACE_REGISTRIES", r#"{"registries": []}"#);
        let (key, cert) = crate::workspaces::fixtures::hosting_device();
        let server =
            crate::workspaces::fixtures::test_host(&dir.path().join("host"), &key, &cert).await;
        let workspaces = server.workspaces();
        let made = workspaces.create_workspace("Studio", None).await.unwrap();
        let app = fleet_catalogue::default_apps()[0];
        let recorded = tilo_test_env::within("the founding records the default app", async {
            loop {
                if let Some(recorded) = workspaces
                    .app_versions(&made.workspace)
                    .await
                    .unwrap()
                    .into_iter()
                    .find(|installed| installed.release.app == app)
                {
                    return recorded;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await;
        assert_eq!(recorded.release.pending.as_deref(), Some(PENDING_REASON));
        assert!(recorded.release.version.is_empty(), "no version runs yet");
        assert_eq!(
            recorded.installed_by,
            hex::encode(cert.user_public_key),
            "the founder installed it"
        );
        server.shutdown().await;
    }

    #[test]
    fn an_offer_naming_no_surface_takes_the_one_the_cache_holds_of_that_package() {
        let root = "a".repeat(64);
        let held = |package: String| {
            move |app: &str| {
                (app == "so.tilo.files").then(|| AppRelease {
                    app: app.into(),
                    version: "2.1.0".into(),
                    surface: "c".repeat(64),
                    package: package.clone(),
                    publisher: "b".repeat(64),
                    ..AppRelease::default()
                })
            }
        };
        let offered = vec![entry("so.tilo.files", "2.1.0", &root, &"b".repeat(64), "")];
        assert_eq!(
            resolve(&["so.tilo.files"], &offered, &held(root))[0].surface,
            "c".repeat(64),
            "the package's own signed surface, read where the device holds it"
        );
        assert_eq!(
            resolve(&["so.tilo.files"], &offered, &held("d".repeat(64)))[0].surface,
            "",
            "another package's surface is never this one's: it stays unknown"
        );
    }

    #[test]
    fn a_release_with_no_surface_is_still_a_default_app() {
        let root = "a".repeat(64);
        let offered = vec![entry("so.tilo.files", "2.1.0", &root, &"b".repeat(64), "")];
        let releases = resolve(&["so.tilo.files"], &offered, &|_| None);
        assert_eq!(releases.len(), 1);
        assert_eq!(
            releases[0].surface, "",
            "a package that publishes no surface names none"
        );
    }

    #[test]
    fn a_new_workspace_leaves_an_incompatible_cached_app_pending() {
        let dir = tempfile::tempdir().unwrap();
        let store = package_store::Layout::new(dir.path());
        let manifest = dir.path().join("app.toml");
        let app = "so.tilo.chat";
        std::fs::write(
            store.registry(),
            format!(
                r#"
[[entry]]
id = "{app}"
version = "1.0.0"
package_id_hex = "{}"
publisher_key_hex = "{}"
payload_root = "{}"
manifest_path = "{}"
"#,
                "a".repeat(64),
                "b".repeat(64),
                dir.path().display(),
                manifest.display()
            ),
        )
        .unwrap();
        std::fs::write(
            &manifest,
            format!(
                r#"
[package]
id = "{app}"
version = "1.0.0"
kind = "app"
[publisher]
identity = "ed25519:{}"
signature = ""
[sandbox]
namespaces = ["user"]
seccomp = "tilo-default"
landlock = "strict"
[sandbox.net]
mode = "off"
[sandbox.services]
collab = "required@70"
"#,
                "0".repeat(64)
            ),
        )
        .unwrap();
        let found = |runtime: u32| {
            let interfaces = package_store::interfaces::parse_interfaces(&format!(
                "[interfaces]\nruntime = {runtime}\n[runtime]\nservices = [\"collab\"]\n"
            ))
            .unwrap();
            let system = package_store::SystemStore {
                data_dir: dir.path().join("system"),
                payload_dir: dir.path().join("payloads"),
                interfaces: Some(interfaces),
            };
            let catalog = package_store::Catalog::at(dir.path(), Some(system));
            resolve_in(&[app], &[], Some(&catalog))
        };
        assert_eq!(found(70)[0].version, "1.0.0");
        assert_eq!(found(73), vec![pending(app)]);
    }

    #[test]
    fn with_no_catalogue_a_default_app_is_the_release_the_cache_holds() {
        let cached_release = AppRelease {
            app: "so.tilo.files".into(),
            version: "2.0.0".into(),
            surface: "c".repeat(64),
            package: "a".repeat(64),
            publisher: "b".repeat(64),
            ..AppRelease::default()
        };
        let cache = |app: &str| (app == "so.tilo.files").then(|| cached_release.clone());
        assert_eq!(
            resolve(&["so.tilo.files", "so.tilo.notes"], &[], &cache),
            vec![cached_release.clone(), pending("so.tilo.notes")],
            "a device no registry answered yet records the apps its cache holds, and the rest pending"
        );
        let newer = entry(
            "so.tilo.files",
            "2.1.0",
            &"d".repeat(64),
            &"b".repeat(64),
            "",
        );
        assert_eq!(
            resolve(&["so.tilo.files"], &[newer], &cache)[0].version,
            "2.1.0",
            "a catalogue that answers decides over the cache"
        );
    }

    /// A workspace is founded from a host operation that runs on the app runtime's one thread,
    /// and the catalogues it reads are read off that thread: the daemon's tasks never hold a
    /// registry's kept catalogue being read and verified. A registry with no catalogue to offer
    /// leaves the releases the device's cache holds.
    #[test]
    fn the_registries_are_asked_off_the_runtime_that_founds_a_workspace() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let registries = RegistriesFile {
            registries: vec![app_cli::config::RegistryConfig {
                name: "unreachable".to_owned(),
                // A port nothing listens on: the read is answered at once, as no registry.
                base_url: "http://127.0.0.1:1".to_owned(),
                owner_pubkey_hex: "d".repeat(64),
                enabled: true,
                channel: ReleaseChannel::Stable,
            }],
        };
        let asked = runtime.block_on(on_this_device_awaited(&registries));
        assert_eq!(
            asked,
            resolve_in(
                fleet_catalogue::default_apps(),
                &[],
                package_store::Catalog::from_env().ok().as_ref(),
            ),
            "with no catalogue answering, a workspace starts with the releases the cache holds"
        );
    }

    /// A default app is a release this device can run: a repository's newer build for another
    /// machine is no release, so founding takes the one the device holds instead.
    #[test]
    fn a_default_app_is_a_release_this_device_can_run() {
        let (root, publisher) = ("a".repeat(64), "b".repeat(64));
        let (mut offer, registry, channel) = entry("so.tilo.files", "2.1.0", &root, &publisher, "");
        let mut target = offer.entry.versions[0].tapp_mut().unwrap().target.clone();
        target.architecture = "other".into();
        offer.entry.versions[0].tapp_mut().unwrap().target = target;
        assert_eq!(
            release_of("so.tilo.files", &[(offer, registry, channel)]),
            None
        );
    }
}
