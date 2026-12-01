//! The shell package (`apps/tl/shell`) compiles over the session's actions as
//! `apps/tl/session/surface.json` declares them, the same compile a session starting it runs.
//! A shell calling an action the session no longer declares fails here, by its diagnostic,
//! instead of as every session test and walk dying at startup.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed unwrap or expect in a test is its assertion"
)]

#[test]
fn the_shell_compiles_over_the_session_s_declared_actions() {
    tilolang_tilo::shell::compile()
        .unwrap_or_else(|why| panic!("the shell does not compile:\n{why}"));
}

/// Every file of the shell's package ships with the session, its scenarios aside (each in a
/// `*.scenario.tl` file of its own, and the helpers they call in `scenarios.tl`): a view written
/// in a file the session leaves out is one no session can draw.
#[test]
fn the_session_runs_every_file_of_the_shell_package() {
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/shell");
    let mut on_disk: Vec<String> = std::fs::read_dir(&package)
        .expect("the shell's package")
        .map(|entry| {
            entry
                .expect("a file of the package")
                .file_name()
                .into_string()
                .expect("a name")
        })
        .filter(|name| {
            std::path::Path::new(name)
                .extension()
                .is_some_and(|extension| extension == "tl")
                && name != "scenarios.tl"
                && !name.ends_with(".scenario.tl")
        })
        .collect();
    on_disk.sort();
    let shipped: Vec<String> = tilolang_tilo::shell::SHELL_FILES
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    assert_eq!(
        shipped, on_disk,
        "the session ships the shell's files, in path order"
    );
}
