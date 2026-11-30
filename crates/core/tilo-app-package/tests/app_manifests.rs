//! The native manifests the tree holds, checked against the production `pkg` schema, so a schema
//! change that breaks an install breaks this suite first, and the tilolang packages the default
//! collection ships. Every app needs a valid `tilo-app.toml` to be packable, installable, and
//! launchable at all. The phone is the native app that still ships; the native-chat and poker
//! fixtures are the native paths the tests drive.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tilo_app_package::id::Kind;
use tilo_app_package::manifest::{EntrypointType, Manifest, NetMode};
use tilo_app_package::validate::validate_manifest;

/// Repo root, derived from this crate's path at `<root>/crates/core/tilo-app-package`.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("crates/core/tilo-app-package is three levels below the repo root")
        .to_path_buf()
}

/// The native manifests the tree holds: the phone, the native app that still ships, and the
/// native-chat and poker fixtures the native paths are tested with. Each is a directory with its
/// manifest, checked after the packages the default collection ships
/// (`dist/apps/app-collections.toml`, which `os/scripts/pack-apps.sh`, `os/image/compile.sh` and
/// the release read): each `tl-<name>` is the tilolang package in `apps/tl/<name>`, and one the
/// collection names must exist.
fn app_dirs() -> Vec<PathBuf> {
    let collection = std::fs::read_to_string(repo_root().join("dist/apps/app-collections.toml"))
        .expect("the app collections read");
    let include = collection
        .lines()
        .skip_while(|line| line.trim() != "[collections.default]")
        .skip(1)
        .find_map(|line| line.trim().strip_prefix("include = "))
        .unwrap_or_else(|| panic!("dist/apps/app-collections.toml names no default include"));
    for entry in include
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|entry| entry.trim().trim_matches('"'))
        .filter(|entry| !entry.is_empty())
    {
        let name = entry
            .strip_prefix("tl-")
            .unwrap_or_else(|| panic!("{entry} is not a tilolang package"));
        let package = repo_root().join("apps/tl").join(name);
        let source = std::fs::read_to_string(package.join("app.tl")).unwrap_or_else(|e| {
            panic!(
                "{entry} is shipped but {}: {e}",
                package.join("app.tl").display()
            )
        });
        assert!(
            source.lines().any(|line| line.starts_with("app so.tilo.")),
            "{entry} names no `so.tilo.` app id"
        );
    }
    let native: Vec<PathBuf> = vec![
        repo_root().join("crates/desktop/phone"),
        repo_root().join("crates/lang/tilolang-tilo/tests/native-chat"),
        repo_root().join("os/tests/fixtures/poker"),
    ];
    for dir in &native {
        assert!(
            dir.join("tilo-app.toml").is_file(),
            "{} has no native manifest",
            dir.display()
        );
    }
    native
}

fn manifest_path(app_dir: &Path) -> PathBuf {
    app_dir.join("tilo-app.toml")
}

fn load(app_dir: &Path) -> Manifest {
    let path = manifest_path(app_dir);
    let src =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    Manifest::from_toml_str(&src)
        .unwrap_or_else(|e| panic!("{} does not decode: {e}", path.display()))
}

/// Every app with its manifest: one read per app for all the checks.
fn fleet() -> Vec<(PathBuf, Manifest)> {
    app_dirs()
        .into_iter()
        .map(|dir| {
            let manifest = load(&dir);
            (dir, manifest)
        })
        .collect()
}

tilo_test_env::scenario! {
    fn native_manifests_validate_and_declare_consistent_policy;

    phase every_native_manifest_validates_round_trips_and_has_its_own_id;
    {
        let mut seen: BTreeMap<String, PathBuf> = BTreeMap::new();
        for (dir, m) in fleet() {
            validate_manifest(&m)
                .unwrap_or_else(|e| panic!("{} fails validation: {e}", dir.display()));
            let re = m
                .to_toml_string()
                .unwrap_or_else(|e| panic!("{} does not re-encode: {e}", dir.display()));
            let back = Manifest::from_toml_str(&re)
                .unwrap_or_else(|e| panic!("{} does not re-decode: {e}", dir.display()));
            assert_eq!(
                m,
                back,
                "{} changes shape across a pack round-trip",
                dir.display()
            );

            let id = m.package.id.clone();
            assert!(
                id.starts_with("so.tilo."),
                "{}: id {id:?} is not in the fleet's reverse-DNS namespace",
                dir.display()
            );
            assert!(
                id.len() > "so.tilo.".len(),
                "{}: id {id:?} has an empty trailing component",
                dir.display()
            );
            if let Some(prev) = seen.insert(id.clone(), dir.clone()) {
                panic!(
                    "package id {id:?} is claimed by both {} and {}",
                    prev.display(),
                    dir.display()
                );
            }
        }
    }

    phase shipped_packages_carry_their_names_and_taglines;
    // What a person types a name to find an app by, and what a row shows: every app is named and
    // described in both languages.
    {
        // A tilolang package's manifest is written when the package is built;
        // the catalogue entry it commits (`fleet.json`) is what the Store and
        // the palette read its words from, in every language it ships.
        for (app, german) in [("settings", "Einstellungen"), ("calendar", "Kalender")] {
            let path = repo_root()
                .join("apps/tl")
                .join(app)
                .join("fleet.json");
            let entry: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display())),
            )
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(
                entry
                    .get("names")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|names| names.iter().any(|name| name.as_str() == Some(german))),
                "{app} is not named {german:?} in the catalogue people read"
            );
            assert!(
                entry
                    .get("tagline")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|tagline| !tagline.is_empty()),
                "{app} carries no tagline"
            );
        }

    }

    phase windows_that_run_on_one_device_say_so_in_their_entrypoint;
    // An app says its windows run only on the device that opened them with one word of its
    // entrypoint, and one that says nothing has windows that are views of records. A kind of window
    // no build knows is refused, never taken for a view. Browser is the one shipped app whose
    // window's page lives in its engine, so its device-bound windows and no other app's.
    {
        let app = repo_root().join("crates/lang/tilolang-tilo/tests/native-chat");
        assert!(
            !load(&app).window_runs_on_its_device(),
            "a chat's window is a view of a record"
        );
        let src = std::fs::read_to_string(manifest_path(&app)).expect("the chat's manifest");
        let said = src.replacen("[entrypoint]", "[entrypoint]\nwindow = \"device\"", 1);
        assert_ne!(said, src, "the manifest has an entrypoint to say it in");
        let manifest = Manifest::from_toml_str(&said).expect("the manifest decodes");
        assert!(manifest.window_runs_on_its_device());
        validate_manifest(&manifest).expect("and is a valid manifest");
        let unknown = src.replacen("[entrypoint]", "[entrypoint]\nwindow = \"elsewhere\"", 1);
        assert!(
            Manifest::from_toml_str(&unknown).is_err(),
            "a kind of window no build knows is refused"
        );

        let bound: Vec<String> = fleet()
            .into_iter()
            .map(|(_, manifest)| manifest)
            .filter(Manifest::window_runs_on_its_device)
            .map(|manifest| manifest.package.id)
            .collect();
        // No Rust app's window is bound to its device: the one that was, a page shown by the
        // engine, is a package the language builds, and its manifest says so where it is built
        // (`crates/lang/tilolang-cli`, `packages_showing_a_page_bind_their_window_to_the_device`).
        assert!(bound.is_empty(), "{bound:?}");
    }

    phase native_manifests_declare_consistent_sandbox_policy;
    // A tilolang package's manifest is written when it is built, so this checks the native ones.
    {
        for (dir, m) in fleet() {
            let ep = m
                .entrypoint
                .as_ref()
                .unwrap_or_else(|| panic!("{}: no [entrypoint]", dir.display()));
            let bin = ep.bin.to_string_lossy().into_owned();
            assert!(!bin.is_empty(), "{}: empty entrypoint.bin", dir.display());
            assert!(
                !bin.starts_with('/'),
                "{}: entrypoint.bin {bin:?} is absolute; it must be relative to the payload root",
                dir.display()
            );
            assert!(
                bin.starts_with("bin/"),
                "{}: entrypoint.bin {bin:?} is not under the payload's bin/ dir",
                dir.display()
            );

            let has_net_ns = m.sandbox.namespaces.iter().any(|n| n == "net");
            match m.sandbox.net.mode {
                // Off applies no network at all, and Host shares the host's namespace: neither
                // keeps a network namespace of its own. Every other mode isolates the app's
                // network, so its manifest must carry one.
                NetMode::Off | NetMode::Host => assert!(
                    !has_net_ns,
                    "{}: net.mode={} but `net` is in namespaces — the manifest claims a \
                     namespace of its own it does not apply",
                    dir.display(),
                    m.sandbox.net.mode.as_str()
                ),
                _ => assert!(
                    has_net_ns,
                    "{}: net.mode is not off but `net` is missing from namespaces",
                    dir.display()
                ),
            }
            if matches!(m.sandbox.net.mode, NetMode::Allowlist) {
                let hosts = m.sandbox.net.allowlist_hosts().unwrap_or(&[]);
                assert!(
                    !hosts.is_empty(),
                    "{}: net.mode=allowlist with an empty host list",
                    dir.display()
                );
                for h in hosts {
                    assert!(
                        !h.contains('/') && !h.contains(':'),
                        "{}: allowlist entry {h:?} should be a bare hostname",
                        dir.display()
                    );
                }
            }

            // `[sandbox.fs]` is retired: apps get the launcher's system read
            // profile and one writable directory, and anything else is a
            // capability the user grants at runtime. Nothing reads the block
            // any more, so a manifest that spells one out would decode and be
            // quietly ignored.
            let path = manifest_path(&dir);
            let src = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
            assert!(
                !src.contains("[sandbox.fs]"),
                "{}: declares a retired [sandbox.fs] block",
                dir.display()
            );

            if m.package.kind == Kind::Service {
                let draws = matches!(ep.r#type, EntrypointType::Gui | EntrypointType::Both);
                assert_eq!(
                    ep.gui_bin_path().is_some(),
                    draws,
                    "{}: entrypoint type {:?} and the presence of a GUI binary disagree \
                     about whether this service draws",
                    dir.display(),
                    ep.r#type,
                );
            }
        }
    }
}

/// An app's actions reach the person's shell only over the collaboration service: its running
/// window publishes them to the workspace's broker (`CollabRequest::PublishActionSurface`), which lists
/// them in the desktop's catalogue and routes their invocations back. An app whose surface
/// declares verbs but whose sandbox has no `collab` service joins nothing
/// (`CollaborationManager::join_native` disables itself), so none of its actions is ever listed
/// or invocable — not by a palette, an agent or a script.
#[test]
fn an_app_that_publishes_actions_declares_the_service_it_publishes_them_over() {
    let mut checked = 0usize;
    let mut unreachable = Vec::new();
    for (dir, m) in fleet() {
        if m.package.kind != Kind::App {
            continue;
        }
        let surface = std::fs::read_to_string(dir.join("surface.toml")).unwrap_or_default();
        if !surface
            .lines()
            .any(|line| line.trim() == "[[resources.verbs]]")
        {
            continue;
        }
        checked += 1;
        if !m.sandbox.services.contains_key("collab") {
            unreachable.push(dir.display().to_string());
        }
    }
    // A tilolang package's surface is written by `tilolang build` and compared by `tilolang check`.
    assert!(
        checked >= 1,
        "expected a native acting app, found {checked}"
    );
    assert!(
        unreachable.is_empty(),
        "these apps declare actions in surface.toml but no `collab` service in \
         [sandbox.services], so a running window of theirs publishes none: {unreachable:?}"
    );
}
