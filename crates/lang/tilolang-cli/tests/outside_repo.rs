//! The top of the ladder outside any checkout: `tilolang new --rust` writes a tilolang package
//! carrying a Rust crate of its own, `tilolang build` compiles the crate to wasm and signs it into
//! the package's `.tapp`, and the installed package opens a window whose board the crate draws
//! from Tilo's components, whose buttons run the package's actions, and whose steps are in the
//! resource's history and taken back by undo.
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
/// crate's op), each step is in the tally's history, and undo takes the steps back.
#[test]
#[ignore = "builds a package's Rust crate for wasm outside the workspace; the sdk-linux check runs it"]
fn a_package_carrying_rust_builds_installs_and_its_steps_undo() {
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
        "rust/Cargo.toml",
        "rust/src/lib.rs",
        "rust/rust-toolchain.toml",
    ] {
        assert!(
            app.join(file).is_file(),
            "tilolang new --rust writes {file}"
        );
    }

    run(tilo_app(&app).arg("build").arg(&app), "tilolang build");
    let bundle = installed(&app, &app.join("target/tally.tapp"));
    assert!(
        tilolang_tilo::tilolang::meta::rust_from_wasm(&bundle.wasm).is_some(),
        "the package's module carries its Rust"
    );

    its_steps_undo(bundle);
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

/// The package in the signed `.tapp` at `tapp`, verified under the publisher key and unpacked as
/// an install unpacks it, read back as the bundle a tilolang host runs.
#[cfg(test)]
fn installed(app: &Path, tapp: &Path) -> tilolang_tilo::bundle::Bundle {
    let public_key = json_result(
        tilo_app(app).args(["keys", "show", "--json"]),
        "tilolang keys show",
    )["public_key"]
        .as_str()
        .expect("public key")
        .to_owned();
    let file = std::fs::File::open(tapp).expect("open the package");
    let mut blobs = std::collections::BTreeMap::new();
    let package = tilo_app_package::tapp::read(std::io::BufReader::new(file), &mut blobs)
        .expect("the package decodes and its hashes hold");
    let key: [u8; 32] = hex::decode(&public_key)
        .expect("hex key")
        .try_into()
        .expect("32-byte key");
    match tilo_app_package::verify(&package.meta, &[key]) {
        tilo_app_package::Verification::Trusted { manifest } => {
            assert_eq!(manifest.package.id, RUST_APP_ID);
        }
        other => panic!("the package does not verify under its publisher key: {other:?}"),
    }
    let unpacked = app.join("target/installed");
    let _ = std::fs::remove_dir_all(&unpacked);
    tilo_app_package::unpack(&package.meta, &blobs, &unpacked).expect("unpack the payload");
    tilolang_tilo::bundle::Bundle::read(&unpacked).expect("the payload is a tilolang package")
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
