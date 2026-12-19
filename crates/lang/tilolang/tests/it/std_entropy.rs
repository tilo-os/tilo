//! The standard library's two compilers end at one id for a declaration its lock lacks: the one
//! that writes `tilo.std.wasm` for a runtime bundle and the one that compiles an app against the
//! library, each in its own process here. The library draws from its digest, so the two agree,
//! and a draw from seed 0 is another id: the library does not reuse an app's sequence.

use std::collections::BTreeSet;

use tilo_test_env::SpawnUnderEnvLock as _;
use tilolang::{IdsLock, SeededEntropy};

#[test]
fn both_compilers_draw_one_id_for_a_new_library_fn() {
    let scratch = std::env::temp_dir().join(format!("tilolang-std-entropy-{}", std::process::id()));
    let std_dir = scratch.join(tilolang::stdlib::IN_TREE);
    std::fs::create_dir_all(&std_dir).unwrap();
    let text = format!(
        "{}\n\nfn hello() -> Text {{\n    \"hello\"\n}}\n",
        tilolang::stdlib::SOURCE
    );
    std::fs::write(std_dir.join("app.tl"), &text).unwrap();
    std::fs::write(std_dir.join("app.ids"), tilolang::stdlib::IDS).unwrap();
    let lock = IdsLock::parse(tilolang::stdlib::IDS).unwrap();
    let known: BTreeSet<&str> = lock
        .entries()
        .chain(lock.retired())
        .map(|(_, id)| id)
        .collect();

    // The id the library draws for `hello` from the seed its digest gives it.
    let seed = tilolang::stdlib::digest_of(&text, tilolang::stdlib::IDS)
        .get(..tilolang::stdlib::DIGEST_LEN)
        .and_then(|digits| u64::from_str_radix(digits, 16).ok())
        .expect("the library's digest seeds it");
    let drawn = drawn_id(&text, &lock, &known, seed);

    let out = scratch.join("tilo.std.wasm");
    let built = std::process::Command::new(env!("CARGO_BIN_EXE_tilolang-std"))
        .arg(&std_dir)
        .args(["--out"])
        .arg(&out)
        .output_locked()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let bundle = tilolang::meta::lines_from_wasm(&std::fs::read(&out).unwrap())
        .into_iter()
        .filter_map(|line| line.export.strip_prefix("n_").map(str::to_owned))
        .find(|id| !known.contains(id.as_str()))
        .expect("the new function has an export");
    assert_eq!(bundle, drawn, "the bundle draws the id the digest seeds");

    let app = scratch.join("hello");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        app.join("app.tl"),
        "app so.tilo.hello \"Hello\"\n\naction greet() {\n    let said = std.hello()\n}\n",
    )
    .unwrap();
    tilolang::stdlib::load_from(&std_dir).unwrap();
    let packages =
        tilolang::source::compile_package(&app, &[], &[], &mut SeededEntropy(0)).unwrap();
    let wasm = &packages[0].compiled.wasm;
    assert!(
        wasm.windows(bundle.len())
            .any(|window| window == bundle.as_bytes()),
        "the app compiler calls `hello` by the id `{bundle}`, the one the bundle's library exports"
    );
    assert_ne!(
        drawn,
        drawn_id(&text, &lock, &known, 0),
        "the library does not reuse an id seed 0 drew for an app"
    );
    let _ = std::fs::remove_dir_all(&scratch);
}

/// The first id `text` draws with `seed` that no id of `lock` holds: the library's id for a
/// declaration its lock lacks, drawn by either of its compilers.
fn drawn_id(text: &str, lock: &IdsLock, known: &BTreeSet<&str>, seed: u64) -> String {
    let compiled = tilolang::compile_package_source_with(
        &tilolang::PackageSource::single(text),
        lock,
        &[],
        &mut SeededEntropy(seed),
    )
    .unwrap();
    tilolang::meta::lines_from_wasm(&compiled.wasm)
        .into_iter()
        .filter_map(|line| line.export.strip_prefix("n_").map(str::to_owned))
        .find(|id| !known.contains(id.as_str()))
        .expect("the new function has an export")
}
