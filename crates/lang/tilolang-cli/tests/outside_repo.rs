//! The top of the ladder outside any checkout: `tilolang new --rust` writes a tilolang package
//! carrying a Rust crate of its own, `tilolang build` compiles the crate to wasm and signs it into
//! the package's `.tapp`, and the installed package opens a window whose board the crate draws
//! from Tilo's components, whose buttons run the package's actions, and whose steps are in the
//! resource's history and taken back by undo. `tilolang new --native` does the same for the rung
//! beside it: a native part of the package's own, built for this machine and carried in the
//! package as a program a device runs beside its windows.
//!
//! The release then takes the journey an external developer takes: `tilolang package --out dist`
//! signs the release beside the package, `apply` proves the namespace, the registry owner approves
//! it, `publish` puts it in the review queue, and a device installs the package the registry
//! serves once the owner has reviewed it. The registry is a real `registry-server` on loopback,
//! so the only parts of publishing to `apps.tilo.so` this does not exercise are the public DNS
//! lookup and the owner's review itself.
//!
//! The package's Rust crate is a Cargo workspace of its own, so the checkout's SDK must carry
//! everything Cargo only reads from the root workspace (the SDK's `[patch.crates-io]`, the
//! toolchain, a lock file with tested versions).
//!
//! It is a cold build of the whole SDK graph in a fresh directory, so it is ignored by default.
//! CI's SDK jobs run it:
//!
//! ```sh
//! cargo test -p tilolang-cli --test it outside_repo -- --ignored --nocapture
//! ```
//!
//! `TILO_SDK_SOURCE=git` takes the SDK from this checkout as a git repository (`file://`, pinned
//! to `HEAD`) instead of by path: the form a developer without a checkout uses. `HEAD` must be
//! committed.

use std::path::{Path, PathBuf};
#[cfg(test)]
use std::process::Command;
#[cfg(test)]
use tilo_test_env::SpawnUnderEnvLock as _;

/// A throwaway publisher key file, which `tilolang` reads from
/// `$TILO_PUBLISHER_KEY`, so no machine secret store is touched.
#[cfg(test)]
const PUBLISHER_KEY: &str =
    r#"{"secret_key_hex":"0909090909090909090909090909090909090909090909090909090909090909"}"#;

#[cfg(test)]
const RUST_APP_ID: &str = "com.example.tally";

/// The top of the ladder: `tilolang new --rust` writes a tilolang package carrying a Rust crate of
/// its own, outside any checkout. `tilolang build` compiles the crate to wasm and signs it into
/// the package's `.tapp`; the package installed from that `.tapp` opens in a window whose board the
/// crate draws from Tilo's own components, its buttons run the package's actions (one asking the
/// crate's op), each step is in the tally's history, and undo takes the steps back. The release
/// then publishes to a registry and installs from what the registry serves.
#[test]
#[ignore = "builds a package's Rust crate for wasm outside the workspace; the sdk-linux check runs it"]
fn a_package_carrying_rust_builds_releases_publishes_and_installs() {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("checkout root")
        .canonicalize()
        .expect("canonical checkout");
    let parent = OutsideDir::create(&checkout, "-rust");
    let parent_path = parent.path.canonicalize().expect("canonical temp dir");
    let app = parent_path.join("tally");
    let mut new = tilo_app(&parent_path);
    new.args([
        "new",
        "tally",
        "--id",
        RUST_APP_ID,
        "--title",
        "Tally",
        "--rust",
    ])
    .arg("--directory")
    .arg(&app);
    // The SDK source is a checkout path or, where the check asks for it, this tree as a git
    // repository, the form a developer without a checkout uses.
    if std::env::var("TILO_SDK_SOURCE").as_deref() == Ok("git") {
        new.arg("--sdk-git")
            .arg(format!("file://{}", checkout.display()));
    } else {
        new.arg("--ui-path").arg(checkout.join("crates/ui/ui-core"));
    }
    run(&mut new, "tilolang new --rust");
    for file in [
        "app.tl",
        "rust.tl",
        "rust/Cargo.toml",
        "rust/src/lib.rs",
        "rust/rust-toolchain.toml",
    ] {
        assert!(
            app.join(file).is_file(),
            "tilolang new --rust writes {file}"
        );
    }
    // The package checks before its first build: `rust.tl` declares what its crate does.
    run(tilo_app(&app).arg("check").arg(&app), "tilolang check");
    let declared = std::fs::read_to_string(app.join("rust.tl")).expect("rust.tl");

    run(tilo_app(&app).arg("build").arg(&app), "tilolang build");
    assert_eq!(
        std::fs::read_to_string(app.join("rust.tl")).expect("rust.tl"),
        declared,
        "the build declares what the template ships"
    );
    let bundle = installed(&app, &app.join("target/tally.tapp"));
    assert!(
        tilolang_tilo::tilolang::meta::rust_from_wasm(&bundle.wasm).is_some(),
        "the package's module carries its Rust"
    );

    its_steps_undo(bundle);

    // The release: `tilolang package --out dist` signs the package into `dist/`, where `publish`
    // uploads it from.
    let release = release(&app);
    let public_key = verify_package(&app, &release);
    let registry = publish_for_review(&app, &release, &public_key);

    // The owner approves the release; the registry serves it, and a device installs the package
    // from what it served.
    let served = registry.serve_approved(
        RUST_APP_ID,
        &std::fs::read(&release).expect("the release bytes"),
    );
    let installed_from_registry = installed_from_bytes(&app, &served);
    assert!(
        tilolang_tilo::tilolang::meta::rust_from_wasm(&installed_from_registry.wasm).is_some(),
        "the package the registry served carries the crate"
    );
}

/// A standalone Rust app, outside any checkout: `tilolang new --rust-app` writes the package
/// `--rust` writes, whose crate is also the program that runs it on this machine. The program
/// built with Cargo opens the package's window with the crate's Rust linked in: its board's
/// presses run the crate's actions, the tally is kept in its data directory from one run to the
/// next, an agent's call runs an action the package publishes, and undo takes the last step
/// back. `tilolang build` publishes the same package, with the crate built for wasm.
#[test]
#[ignore = "builds the tilolang runtime into a program outside the workspace; the sdk-linux check runs it"]
fn a_rust_app_runs_as_a_program_keeps_its_tally_and_undoes() {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("checkout root")
        .canonicalize()
        .expect("canonical checkout");
    let parent = OutsideDir::create(&checkout, "-rust-app");
    let parent_path = parent.path.canonicalize().expect("canonical temp dir");
    let app = parent_path.join("tally");
    let mut new = tilo_app(&parent_path);
    new.args([
        "new",
        "tally",
        "--id",
        RUST_APP_ID,
        "--title",
        "Tally",
        "--rust-app",
    ])
    .arg("--directory")
    .arg(&app);
    if std::env::var("TILO_SDK_SOURCE").as_deref() == Ok("git") {
        new.arg("--sdk-git")
            .arg(format!("file://{}", checkout.display()));
    } else {
        new.arg("--ui-path").arg(checkout.join("crates/ui/ui-core"));
    }
    run(&mut new, "tilolang new --rust-app");
    assert!(
        app.join("rust/src/main.rs").is_file(),
        "the crate has its program"
    );

    // The program, built for this machine as any Cargo program is.
    let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    build
        .current_dir(app.join("rust"))
        .env_remove("CARGO_TARGET_DIR")
        .args(["build", "--bin", "tally"]);
    run(&mut build, "cargo build --bin tally");
    let program = app.join("rust/target/debug/tally");
    let data = app.join("target/data");
    let drive = |actions: serde_json::Value, inspect: &Path| {
        let spec = serde_json::json!({
            "actions": actions,
            "inspect": inspect,
            "resources": inspect.with_extension("resources.json"),
        });
        let mut command = Command::new(&program);
        command
            .current_dir(&app)
            .arg("--data-dir")
            .arg(&data)
            .arg("--headless-drive")
            .arg(spec.to_string());
        run(&mut command, "the program's drive");
        std::fs::read_to_string(inspect).expect("the drive's inspection")
    };
    let says = |inspection: &str, text: &str| inspection.contains(&format!("{text:?}"));

    // The board the crate draws: its presses run the crate's actions.
    let first = drive(
        serde_json::json!([
            {"press": "Add one"}, {"press": "Add one"}, {"press": "Add one"},
            {"press": "Spell it"},
        ]),
        &app.join("target/first.json"),
    );
    assert!(
        says(&first, "three"),
        "the crate spelled the count: {first}"
    );
    let published: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(app.join("target/first.resources.json"))
            .expect("the resources the window published"),
    )
    .expect("the resources read");
    let tally = published_with(published.as_array().expect("a list"), "add")
        .unwrap_or_else(|| panic!("the tally publishes `add`: {published}"));

    // The next run opens the tally the first kept; an agent's call adds to it, and undo takes
    // the person's last step back.
    let second = drive(
        serde_json::json!([
            {"invoke": {"resource": tally, "action": "add", "args": {"amount": 39}}},
            {"press": "Spell it"},
            {"modifiers": ["command"]}, {"key": "z"}, {"modifiers": []},
        ]),
        &app.join("target/second.json"),
    );
    assert!(
        says(&second, "42"),
        "the agent's addition is shown: {second}"
    );
    assert!(
        says(&second, "three") && !says(&second, "forty-two"),
        "undo took the spelling back: {second}"
    );

    // The same package publishes with the crate built for wasm: the library alone.
    run(tilo_app(&app).arg("build").arg(&app), "tilolang build");
    let bundle = installed(&app, &app.join("target/tally.tapp"));
    assert!(
        tilolang_tilo::tilolang::meta::rust_from_wasm(&bundle.wasm).is_some(),
        "the package's module carries its Rust"
    );
}

/// The resource among `resources` (and the ones under them) that publishes `action`: what an
/// agent calls it on.
#[cfg(test)]
fn published_with(resources: &[serde_json::Value], action: &str) -> Option<String> {
    resources.iter().find_map(|resource| {
        let publishes = resource["actions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|a| a["action"] == action));
        if publishes {
            return resource["resource"].as_str().map(str::to_owned);
        }
        published_with(resource["children"].as_array()?, action)
    })
}

/// The installed package `bundle` in a window: the crate's board runs the package's actions,
/// each step is in the tally's history, and undo takes the steps back.
#[cfg(test)]
fn its_steps_undo(bundle: tilolang_tilo::bundle::Bundle) {
    use tilolang_tilo::runtime::Value;
    use tilolang_tilo::runtime::store::Store as _;

    let compiled = tilolang_tilo::tilolang::Compiled {
        ids: tilolang_tilo::tilolang::ids::IdsLock::parse(&bundle.ids).expect("the ids lock"),
        wasm: bundle.wasm,
        meta: bundle.meta,
    };
    let platform =
        tilolang_tilo::platform::published_packages(&[]).expect("the platform's packages");
    let packages = std::rc::Rc::new(tilolang_window::Packages::new(
        std::rc::Rc::new(vec![compiled]),
        platform,
    ));
    tilo_app_window::i18n::ensure();
    let mut window = tilolang_window::Window::open(
        RUST_APP_ID,
        &packages,
        tilolang_window::Opening::new((960, 720), tilo_ui_base::Theme::light()),
    )
    .expect("the window opens");
    window.harness.relayout();
    settle(&mut window);
    let host = window.instance.host().expect("the window runs an instance");
    let tally = host.root_of(RUST_APP_ID).expect("the tally");
    let count = |window: &tilolang_window::Window| {
        let host = window.instance.host().expect("the window runs an instance");
        match host.runtime().read(&tally, "count") {
            Ok(Value::Int(count)) => count,
            other => panic!("the tally's count: {other:?}"),
        }
    };
    let words = |window: &tilolang_window::Window| {
        let host = window.instance.host().expect("the window runs an instance");
        match host.runtime().read(&tally, "words") {
            Ok(Value::Text(words)) => words,
            other => panic!("the tally's words: {other:?}"),
        }
    };
    assert_eq!(count(&window), 0);

    // The crate's board: its buttons run the package's actions.
    press(&mut window, "Add one");
    assert_eq!(count(&window), 1, "{:?}", said(&window));
    press(&mut window, "Spell it");
    assert_eq!(words(&window), "one", "the crate's op spelled the count");
    assert!(
        said(&window).iter().any(|text| text == "one"),
        "{:?}",
        said(&window)
    );

    // Each press is a step of the person's in the tally's history, under the action it ran.
    let actions = &host.package(RUST_APP_ID).expect("the package").meta.actions;
    let id_of = |name: &str| {
        actions
            .iter()
            .find(|action| action.name == name)
            .map_or_else(
                || panic!("the package declares `{name}`"),
                |action| action.id.clone(),
            )
    };
    let history = host.store().versions(&tally).expect("the tally's history");
    for name in ["increment", "spell"] {
        assert!(
            history
                .iter()
                .any(|version| version.action == id_of(name) && version.who.is_some()),
            "`{name}` is in the history: {history:?}"
        );
    }

    // Undo takes the steps back, the last first, and the window shows each.
    let opening = tilolang_window::Opening::new((960, 720), tilo_ui_base::Theme::light());
    let me = tilolang_tilo::runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person(
        opening.me.0,
    ));
    assert!(host.store().undo_last(Some(&me)).expect("undo"));
    settle(&mut window);
    assert_eq!(words(&window), "");
    assert_eq!(count(&window), 1);
    assert!(host.store().undo_last(Some(&me)).expect("undo"));
    settle(&mut window);
    assert_eq!(count(&window), 0);
    assert!(
        host.store()
            .versions(&tally)
            .expect("the tally's history")
            .len()
            > history.len(),
        "the undos are in the history too"
    );
}

#[cfg(test)]
const NATIVE_APP_ID: &str = "com.example.shapes";

/// A package with a native part, outside any checkout: `tilolang new --native` writes a tilolang
/// package carrying a native crate of its own, `tilolang build` compiles it for this machine and
/// signs its program into the package's `.tapp`, and the installed package carries the program
/// where a device runs it from. The program run on its own, with no device's link, says so and
/// ends; the package's window changes the shape's colour with the action a press on the part's
/// surface runs, the change is in the shape's history, and undo takes it back.
#[test]
#[ignore = "builds a package's native part outside the workspace; the sdk-linux check runs it"]
fn a_package_carrying_a_native_part_builds_installs_and_its_colour_undoes() {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("checkout root")
        .canonicalize()
        .expect("canonical checkout");
    let parent = OutsideDir::create(&checkout, "-native");
    let parent_path = parent.path.canonicalize().expect("canonical temp dir");
    let app = parent_path.join("shapes");
    let mut new = tilo_app(&parent_path);
    new.args([
        "new",
        "shapes",
        "--id",
        NATIVE_APP_ID,
        "--title",
        "Shapes",
        "--native",
    ])
    .arg("--directory")
    .arg(&app);
    if std::env::var("TILO_SDK_SOURCE").as_deref() == Ok("git") {
        new.arg("--sdk-git")
            .arg(format!("file://{}", checkout.display()));
    } else {
        new.arg("--ui-path").arg(checkout.join("crates/ui/ui-core"));
    }
    run(&mut new, "tilolang new --native");
    for file in [
        "app.tl",
        "native/Cargo.toml",
        "native/src/main.rs",
        "native/rust-toolchain.toml",
    ] {
        assert!(
            app.join(file).is_file(),
            "tilolang new --native writes {file}"
        );
    }

    run(tilo_app(&app).arg("build").arg(&app), "tilolang build");
    let tapp = std::fs::read(app.join("target/shapes.tapp")).expect("read the package");
    let (bundle, unpacked) = installed_as(&app, &tapp, NATIVE_APP_ID);

    // The package carries its native part for this machine, where a device's launcher runs it.
    let target =
        tilo_app_package::manifest::Native::host_target().expect("Linux runs native parts");
    let programs: Vec<PathBuf> = std::fs::read_dir(unpacked.join("native").join(&target))
        .expect("the package carries a native part for this machine")
        .map(|entry| entry.expect("a payload entry").path())
        .collect();
    let [program] = programs.as_slice() else {
        panic!("one program for {target}: {programs:?}");
    };
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(program)
            .expect("the program")
            .permissions()
            .mode();
        assert!(mode & 0o111 != 0, "the program runs: {mode:o}");
    }
    // Started on its own, with no device's link, it says what it is and ends.
    let alone = Command::new(program)
        // No link to a device, as a process the launcher started has.
        .env_remove("TILO_SVC_NATIVE_FD")
        .output_locked()
        .expect("the program starts");
    assert!(!alone.status.success());
    let said = String::from_utf8_lossy(&alone.stderr);
    assert!(said.contains("started on its own"), "{said}");

    its_colour_undoes(bundle);
}

/// The installed package `bundle` in a window: the action the native part's surface runs turns
/// the shape's colour, the step is in the shape's history, and undo takes it back.
#[cfg(test)]
fn its_colour_undoes(bundle: tilolang_tilo::bundle::Bundle) {
    use tilolang_tilo::runtime::Value;
    use tilolang_tilo::runtime::store::Store as _;

    let compiled = tilolang_tilo::tilolang::Compiled {
        ids: tilolang_tilo::tilolang::ids::IdsLock::parse(&bundle.ids).expect("the ids lock"),
        wasm: bundle.wasm,
        meta: bundle.meta,
    };
    let platform =
        tilolang_tilo::platform::published_packages(&[]).expect("the platform's packages");
    let packages = std::rc::Rc::new(tilolang_window::Packages::new(
        std::rc::Rc::new(vec![compiled]),
        platform,
    ));
    tilo_app_window::i18n::ensure();
    let opening = tilolang_window::Opening::new((960, 720), tilo_ui_base::Theme::light());
    let me = tilolang_tilo::runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person(
        opening.me.0,
    ));
    let mut window =
        tilolang_window::Window::open(NATIVE_APP_ID, &packages, opening).expect("the window opens");
    window.harness.relayout();
    settle(&mut window);
    let host = window.instance.host().expect("the window runs an instance");
    let shape = host.root_of(NATIVE_APP_ID).expect("the shape");
    let hue = |window: &tilolang_window::Window| {
        let host = window.instance.host().expect("the window runs an instance");
        match host.runtime().read(&shape, "hue") {
            Ok(Value::Int(hue)) => hue,
            other => panic!("the shape's hue: {other:?}"),
        }
    };
    assert_eq!(hue(&window), 0);
    press(&mut window, "Change colour");
    assert_eq!(hue(&window), 67, "{:?}", said(&window));
    let change = host
        .package(NATIVE_APP_ID)
        .expect("the package")
        .meta
        .actions
        .iter()
        .find(|action| action.name == "change_colour")
        .expect("the package declares `change_colour`")
        .id
        .clone();
    let history = host.store().versions(&shape).expect("the shape's history");
    assert!(
        history
            .iter()
            .any(|version| version.action == change && version.who.is_some()),
        "`change_colour` is in the history: {history:?}"
    );
    assert!(host.store().undo_last(Some(&me)).expect("undo"));
    settle(&mut window);
    assert_eq!(hue(&window), 0, "undo took the colour back");
}

/// The package in the signed `.tapp` at `tapp`, verified under the publisher key and unpacked as
/// an install unpacks it, read back as the bundle a tilolang host runs.
#[cfg(test)]
fn installed(app: &Path, tapp: &Path) -> tilolang_tilo::bundle::Bundle {
    installed_from_bytes(app, &std::fs::read(tapp).expect("read the package"))
}

/// [`installed`], from the bytes a registry serves: the same verification and unpack an install
/// does, whatever the package came in.
#[cfg(test)]
fn installed_from_bytes(app: &Path, tapp: &[u8]) -> tilolang_tilo::bundle::Bundle {
    installed_as(app, tapp, RUST_APP_ID).0
}

/// [`installed_from_bytes`] for the app `id`, and the directory its payload was unpacked to.
#[cfg(test)]
fn installed_as(app: &Path, tapp: &[u8], id: &str) -> (tilolang_tilo::bundle::Bundle, PathBuf) {
    let public_key = publisher_key(app);
    let mut blobs = std::collections::BTreeMap::new();
    let package = tilo_app_package::tapp::read(std::io::Cursor::new(tapp), &mut blobs)
        .expect("the package decodes and its hashes hold");
    let key: [u8; 32] = hex::decode(&public_key)
        .expect("hex key")
        .try_into()
        .expect("32-byte key");
    match tilo_app_package::verify(&package.meta, &[key]) {
        tilo_app_package::Verification::Trusted { manifest } => {
            assert_eq!(manifest.package.id, id);
        }
        other => panic!("the package does not verify under its publisher key: {other:?}"),
    }
    let unpacked = app.join("target/installed");
    let _ = std::fs::remove_dir_all(&unpacked);
    tilo_app_package::unpack(&package.meta, &blobs, &unpacked).expect("unpack the payload");
    (
        tilolang_tilo::bundle::Bundle::read(&unpacked).expect("the payload is a tilolang package"),
        unpacked,
    )
}

/// The public half of the throwaway key the app signs with.
#[cfg(test)]
fn publisher_key(app: &Path) -> String {
    json_result(
        tilo_app(app).args(["keys", "show", "--json"]),
        "tilolang keys show",
    )["public_key"]
        .as_str()
        .expect("public key")
        .to_owned()
}

/// `tilolang package APP --out dist`: the signed release, beside the package's sources, that
/// `tilolang publish` uploads.
#[cfg(test)]
fn release(app: &Path) -> PathBuf {
    run(
        tilo_app(app)
            .arg("package")
            .arg(app)
            .arg("--out")
            .arg(app.join("dist")),
        "tilolang package --out dist",
    );
    let mut packages: Vec<PathBuf> = std::fs::read_dir(app.join("dist"))
        .expect("the release lands in dist/")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "tapp")
        })
        .collect();
    assert_eq!(packages.len(), 1, "one release in dist/: {packages:?}");
    packages.pop().expect("the release")
}

/// The release decodes whole, carries every payload blob, and is signed by the publisher key under
/// the package's id. Returns the key's public half.
#[cfg(test)]
fn verify_package(app: &Path, package: &Path) -> String {
    let public_key = publisher_key(app);
    let file = std::fs::File::open(package).expect("open the package");
    let mut blobs = std::collections::BTreeMap::new();
    let tapp = tilo_app_package::tapp::read(std::io::BufReader::new(file), &mut blobs)
        .expect("the package decodes and its hashes hold");
    assert!(
        tapp.missing().is_empty(),
        "a full package carries its payload"
    );
    let key: [u8; 32] = hex::decode(&public_key)
        .expect("hex key")
        .try_into()
        .expect("32-byte key");
    match tilo_app_package::verify(&tapp.meta, &[key]) {
        tilo_app_package::Verification::Trusted { manifest } => {
            assert_eq!(manifest.package.id, RUST_APP_ID);
        }
        other => panic!("the package does not verify under its publisher key: {other:?}"),
    }
    public_key
}

/// `apply`, the owner's approval of the publisher, `publish`: the release reaches the registry's
/// review queue and nothing is public yet. Returns the registry that holds it.
#[cfg(test)]
fn publish_for_review(app: &Path, package: &Path, public_key: &str) -> registry::Local {
    let registry = registry::Local::start(&app.join("target/registry"));
    let url = registry.url();
    let publish = || {
        let mut publish = tilo_app(app);
        // The package runs on every architecture the manifest names, so a release names the one
        // this computer is publishing for.
        publish
            .args(["publish", "--json", "--registry", &url])
            .arg("--arch")
            .arg(std::env::consts::ARCH);
        publish
    };

    let refused = publish().output_locked().expect("run tilolang publish");
    assert!(
        !refused.status.success(),
        "a key with no approved namespace published"
    );

    registry.prove("_tilo-publisher.example.com", public_key);
    let applied = json_result(
        tilo_app(app).args([
            "apply",
            "--json",
            "--domain",
            "example.com",
            "--contact",
            "dev@example.com",
            "--registry",
            &url,
        ]),
        "tilolang apply",
    );
    assert_eq!(applied["status"], "pending", "{applied}");
    registry.approve(public_key);
    let status = json_result(
        tilo_app(app).args(["apply", "--status", "--json", "--registry", &url]),
        "tilolang apply --status",
    );
    assert_eq!(status["status"], "approved", "{status}");

    let published = json_result(&mut publish(), "tilolang publish");
    let builds = published["published"].as_array().expect("published builds");
    let [build] = builds.as_slice() else {
        panic!("one build published: {published}");
    };
    assert_eq!(build["package_id"], RUST_APP_ID, "{published}");
    assert!(
        build["entry"]
            .as_str()
            .is_some_and(|entry| !entry.is_empty()),
        "the release names what it opens: {published}"
    );
    assert_eq!(
        build["package"].as_str().map(Path::new),
        Some(package),
        "publish takes what dist/ holds: {published}"
    );
    registry.awaits_review(RUST_APP_ID, &std::fs::read(package).expect("package bytes"));
    registry
}

/// The window and its instance answer each other and the layouts that follow, as a live window
/// does after an input.
#[cfg(test)]
fn settle(window: &mut tilolang_window::Window) {
    window.exchange();
    window.harness.relayout();
    window.exchange();
}

/// Every word the window shows, as a screen reader reads them.
#[cfg(test)]
fn said(window: &tilolang_window::Window) -> Vec<String> {
    tilo_ui_base::a11y::texts(window.harness.root_widget())
}

/// Press the control named `name` where it stands, as a person does.
#[cfg(test)]
fn press(window: &mut tilolang_window::Window, name: &str) {
    let snapshot = window.harness.inspection();
    let nodes: Vec<tilo_ui_base::a11y::AccessNode> = snapshot
        .root
        .nodes()
        .into_iter()
        .filter_map(|node| node.semantics.as_ref())
        .flat_map(tilo_ui_base::a11y::AccessNode::nodes)
        .cloned()
        .collect();
    let at = nodes
        .iter()
        .find(|node| node.name.as_deref() == Some(name) && node.bounds.is_some())
        .and_then(|node| node.bounds)
        .unwrap_or_else(|| {
            let names: Vec<&str> = nodes
                .iter()
                .filter_map(|node| node.name.as_deref())
                .collect();
            panic!("the window offers `{name}`: {names:?}")
        });
    window
        .harness
        .click_at(f64::midpoint(at.x0, at.x1), f64::midpoint(at.y0, at.y1));
    settle(window);
}

/// `tilolang new` from the checkout, by path or as a git repository.
#[cfg(test)]
fn tilo_app(dir: &Path) -> Command {
    let mut command = Command::new(tilo_test_env::package_binary!("tilolang"));
    command
        .current_dir(dir)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("TILO_REGISTRY")
        .env("TILO_PUBLISHER_KEY", PUBLISHER_KEY);
    command
}

#[cfg(test)]
fn run(command: &mut Command, what: &str) {
    eprintln!("[outside-repo] {what}: {command:?}");
    let status = command.status_locked().expect(what);
    assert!(status.success(), "{what} failed with {status}");
}

/// The `result` of a `--json` command that must succeed; stdout holds only
/// that one document.
#[cfg(test)]
fn json_result(command: &mut Command, what: &str) -> serde_json::Value {
    eprintln!("[outside-repo] {what}: {command:?}");
    let output = command.output_locked().expect(what);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{what} failed with {}:\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let mut document: serde_json::Value = serde_json::from_str(&stdout).unwrap_or_else(|error| {
        panic!("{what}: stdout is not one JSON document ({error}):\n{stdout}")
    });
    assert_eq!(document["ok"], true, "{document}");
    document["result"].take()
}

/// The checkout's directory outside it, removed before use and when the test
/// ends, held under an exclusive lock meanwhile.
///
/// It is `/tmp/tilo-outside-repo-<checkout hash>`, not under `$TMPDIR`: the
/// test environment (tools/with-test-environment.sh) gives every run a new
/// random `$TMPDIR`. The same checkout always gets the same directory, two
/// checkouts on one machine get two, and the lock makes a second run of the
/// same checkout wait instead of deleting the first one's project.
#[cfg(test)]
struct OutsideDir {
    path: PathBuf,
    _lock: advisory_lock::FileLock,
}

#[cfg(test)]
impl OutsideDir {
    /// The directory of `checkout`, of the journey `journey` names (`-rust`; empty for the
    /// first): each journey keeps its own, so neither removes what the other built.
    fn create(checkout: &Path, journey: &str) -> Self {
        let digest = blake3::hash(checkout.as_os_str().as_encoded_bytes()).to_hex();
        let short = digest.get(..16).expect("a hex digest outlasts 16 digits");
        let path = PathBuf::from(format!("/tmp/tilo-outside-repo-{short}{journey}"));
        let lock = std::fs::File::create(path.with_extension("lock")).expect("lock file");
        let lock = advisory_lock::FileLock::exclusive(lock).expect("lock the outside directory");
        match std::fs::remove_dir_all(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("remove {}: {error}", path.display()),
        }
        std::fs::create_dir_all(&path).expect("outside directory");
        Self { path, _lock: lock }
    }
}

#[cfg(test)]
impl Drop for OutsideDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod registry {
    use std::collections::BTreeMap;
    use std::io::{Read as _, Write as _};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use registry_server::applications::{self, ProofSource};
    use registry_server::serve::ServeOptions;
    use registry_server::{AppState, ServerIdentity, Storage, bind_and_run};

    /// The DNS TXT records a namespace proof reads, as the owner of `example.com` would publish
    /// them.
    #[derive(Clone, Default)]
    struct Records(Arc<Mutex<BTreeMap<String, Vec<String>>>>);

    impl ProofSource for Records {
        fn txt_records(&self, name: &str) -> Result<Vec<String>, String> {
            Ok(self
                .0
                .lock()
                .map_err(|_| "poisoned".to_owned())?
                .get(name)
                .cloned()
                .unwrap_or_default())
        }

        fn https_text(&self, _url: &str) -> Result<String, String> {
            Err("404".into())
        }
    }

    /// A registry on loopback, served from a thread of its own until the test process ends.
    pub struct Local {
        address: SocketAddr,
        storage: Storage,
        records: Records,
    }

    impl Local {
        pub fn start(dir: &Path) -> Self {
            let _ = std::fs::remove_dir_all(dir);
            let storage = Storage::open(dir).expect("registry storage");
            let records = Records::default();
            let state = AppState::with_proof_source(
                storage.clone(),
                ServerIdentity {
                    // The owner's key only signs what review approves.
                    owner_pubkey_hex: "01".repeat(32),
                    name: "journey registry".into(),
                    description: "a registry the developer journey publishes to".into(),
                    base_url: "https://apps.example".into(),
                },
                ServeOptions::default(),
                Arc::new(records.clone()),
            );
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("registry runtime");
                runtime.block_on(async move {
                    let bound =
                        bind_and_run(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0), state)
                            .await
                            .expect("bind the registry");
                    sender.send(bound).expect("report the address");
                    std::future::pending::<()>().await;
                });
            });
            let address = receiver.recv().expect("the registry starts");
            Self {
                address,
                storage,
                records,
            }
        }

        pub fn url(&self) -> String {
            format!("http://{}", self.address)
        }

        /// Publish `tilo-publisher=<key>` at the TXT record `name`.
        pub fn prove(&self, name: &str, public_key: &str) {
            self.records.0.lock().expect("records").insert(
                name.to_owned(),
                vec![registry_types::application::proof_token(public_key)],
            );
        }

        pub fn approve(&self, public_key: &str) {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_secs();
            applications::approve(&self.storage, public_key, "owner", now, &self.records)
                .expect("the owner approves the application");
        }

        /// One request waits for review, naming exactly `package`; the catalogue does not list the
        /// app and the upload is not served.
        pub fn awaits_review(&self, package_id: &str, package: &[u8]) {
            let pending = self.storage.load_pending_submissions().expect("pending");
            let [submission] = pending.as_slice() else {
                panic!("expected one request awaiting review, got {pending:?}");
            };
            assert_eq!(submission.change.entry.package_id, package_id);
            let reviewed = registry_server::review_entry_bytes(
                &self.storage,
                &submission.change.entry,
                registry_server::InspectionPolicy::default(),
            )
            .expect("review reads the uploaded package");
            assert!(
                reviewed
                    .iter()
                    .any(|(_, bytes)| bytes.as_slice() == package),
                "review reads the exact package dist/ holds"
            );
            let client = app_registry::publisher::RegistryClient::new(&self.url()).expect("client");
            assert!(
                client
                    .entry(package_id)
                    .expect("read the catalogue")
                    .is_none(),
                "nothing is public before the owner reviews it"
            );
            let digest = blake3::hash(package).to_hex();
            assert_eq!(
                self.get(&format!("/artifacts/{digest}.tapp")).0,
                404,
                "the upload is not served before review"
            );
        }

        /// The owner approves the release awaiting review, naming `package_id`; then the registry
        /// serves exactly the bytes it was handed, which a device installs from.
        pub fn serve_approved(&self, package_id: &str, package: &[u8]) -> Vec<u8> {
            let pending = self.storage.load_pending_submissions().expect("pending");
            let [submission] = pending.as_slice() else {
                panic!("expected one request awaiting review, got {pending:?}");
            };
            assert_eq!(submission.change.entry.package_id, package_id);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_secs();
            registry_server::submission_review::approve(
                &self.storage,
                submission,
                "owner",
                "the journey's release",
                now,
                registry_server::InspectionPolicy::default(),
            )
            .expect("the owner approves the release");
            let digest = blake3::hash(package).to_hex();
            let (status, served) = self.get(&format!("/artifacts/{digest}.tapp"));
            assert_eq!(
                status, 200,
                "the approved release is served at its content address"
            );
            assert_eq!(served, package, "the registry serves the exact release");
            served
        }

        /// The HTTP status and body an anonymous GET of `path` answers with.
        fn get(&self, path: &str) -> (u16, Vec<u8>) {
            let mut stream = TcpStream::connect(self.address).expect("connect");
            write!(
                stream,
                "GET {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
                self.address
            )
            .expect("request");
            let mut response = Vec::new();
            let _ = stream.read_to_end(&mut response);
            let split = response
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .unwrap_or_else(|| panic!("no HTTP headers in {response:?}"));
            let head = String::from_utf8_lossy(&response[..split]);
            let status = head
                .split_whitespace()
                .nth(1)
                .and_then(|code| code.parse().ok())
                .unwrap_or_else(|| panic!("no HTTP status in {head:?}"));
            (status, response[split.saturating_add(4)..].to_vec())
        }
    }
}
