//! The binaries Cargo built for a test, and the ones a run's harness built
//! beside them: the apps and tools of other packages that a test starts as
//! processes of their own.

#![allow(
    clippy::panic,
    clippy::expect_used,
    reason = "test support: failing the calling test is the point"
)]

use std::env;
use std::path::PathBuf;

/// A binary of another package that the run's harness built.
///
/// Cargo hands a test only the binaries of its own package
/// ([`package_binary!`](crate::package_binary)), so a test that starts an app
/// of another package — the session's lock screen, the on-screen keyboard — has
/// no path to it, and only the harness can build it. A test that built it
/// itself would run Cargo inside a run that Cargo is already driving: a second
/// workspace resolution, and a compile into the run's target directory with
/// features unified another way, so nearly the whole graph is compiled twice.
/// The harness builds every such binary before the first test starts
/// (`tools/build-sibling-binaries.sh`, started by a nextest setup script,
/// `.config/nextest.toml`) and hands each one's path to the run's tests as
/// `TILO_SIBLING_BIN_<bin>` (`-` as `_`). `package` names a package of the
/// workspace and `bin` a binary target of it.
///
/// A run that moved its binaries somewhere else (a nextest archive) answers
/// with where they were moved to, and a binary of the package under test
/// answers with the path Cargo built it at, as the run's own binaries do. A
/// binary that only lies in the target directory is never taken: a target
/// directory a build server keeps warm holds the binaries of whichever tree
/// built there last, and a daemon from another tree speaks another protocol to
/// the session under test. A plain `cargo test` hands them as the script
/// prints them: `eval "$(bash tools/build-sibling-binaries.sh PACKAGE:BIN)"`.
///
/// ```ignore
/// // The program a session runs tilolang in is another package's binary, so no
/// // `CARGO_BIN_EXE_*` names it.
/// let process = tilo_test_env::sibling_binary("tilolang-process", "tilolang-process");
/// ```
///
/// # Panics
///
/// Panics when no run handed the binary: the message names the harness command
/// that builds and hands it.
#[must_use]
pub fn sibling_binary(package: &str, bin: &str) -> PathBuf {
    built_by_the_run(package, bin).unwrap_or_else(|| {
        panic!(
            "no run handed this test {package}'s `{bin}`: a test starts only programs its run \
             built from this tree. nextest's setup builds and hands it (`t test`, `cargo nextest \
             run`, .config/nextest.toml); for a plain `cargo test`, hand it first with \
             `eval \"$(bash tools/build-sibling-binaries.sh {package}:{bin})\"`"
        )
    })
}

/// [`sibling_binary`] when this run handed the binary, and `None` when it handed none: for a test
/// that hands a program what the run built when it is there, and works without it otherwise.
#[must_use]
pub fn binary_if_built(package: &str, bin: &str) -> Option<PathBuf> {
    built_by_the_run(package, bin).filter(|at| at.is_file())
}

/// Where the run built this binary already: `NEXTEST_BIN_EXE_<bin>` when the
/// run moved its binaries, `TILO_SIBLING_BIN_<bin>` (`-` as `_`) when the run's setup
/// built it before any test started (`tools/build-sibling-binaries.sh`),
/// else `CARGO_BIN_EXE_<bin>` when `package` is the package under test.
fn built_by_the_run(package: &str, bin: &str) -> Option<PathBuf> {
    for name in [
        format!("NEXTEST_BIN_EXE_{bin}"),
        // An environment file's keys are letters, digits and underscores.
        format!("TILO_SIBLING_BIN_{}", bin.replace('-', "_")),
    ] {
        if let Some(built) = env::var_os(name) {
            return Some(PathBuf::from(built));
        }
    }
    if env::var("CARGO_PKG_NAME").as_deref() != Ok(package) {
        return None;
    }
    env::var_os(format!("CARGO_BIN_EXE_{bin}")).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::scenario;

    /// The environment name the run's setup hands a binary it built, as
    /// [`built_by_the_run`](super::built_by_the_run) reads it.
    fn handed(bin: &str) -> String {
        format!("TILO_SIBLING_BIN_{}", bin.replace('-', "_"))
    }

    scenario! {
        fn a_run_is_read_from_its_test_binary;

        phase a_binary_left_in_the_target_directory_is_not_the_runs;
        {
            // A build server keeps one target directory warm for every tree: a daemon another
            // tree built lies beside this test binary, and starting it would test that tree.
            let profile = env::current_exe()
                .expect("the test binary's own path")
                .parent()
                .and_then(Path::parent)
                .expect("a test binary is <target>/<profile>/deps/<test>")
                .to_path_buf();
            let left = profile.join(format!("left-by-another-tree{}", env::consts::EXE_SUFFIX));
            std::fs::write(&left, b"").expect("a binary another tree left");
            let mut environment = crate::ScopedEnv::new();
            environment
                .remove("NEXTEST_BIN_EXE_left-by-another-tree")
                .remove(&handed("left-by-another-tree"));
            let started = std::panic::catch_unwind(|| {
                sibling_binary("another-package", "left-by-another-tree")
            });
            let built = binary_if_built("another-package", "left-by-another-tree");
            drop(environment);
            std::fs::remove_file(&left).expect("the left binary goes");
            let refused = started.expect_err("a binary no run handed is not started");
            let said = refused
                .downcast_ref::<String>()
                .map(String::as_str)
                .unwrap_or_default();
            assert!(said.contains("build-sibling-binaries.sh"), "{said}");
            assert_eq!(built, None);
        }

        phase a_handed_binary_is_the_one_started;
        {
            let mut environment = crate::ScopedEnv::new();
            environment.set(&handed("handed-binary"), "/built/handed-binary");
            assert_eq!(
                sibling_binary("another-package", "handed-binary"),
                PathBuf::from("/built/handed-binary")
            );
        }

        phase a_test_binaries_own_package_is_the_one_the_run_built;
        {
            // Cargo names the binaries of the package under test, and no other
            // package's, so only that package's answer is taken as built.
            let own = env::var("CARGO_PKG_NAME").expect("the package under test");
            let mut environment = crate::ScopedEnv::new();
            environment
                .set("CARGO_BIN_EXE_own-package-binary", "/built/own-package-binary");
            assert_eq!(
                built_by_the_run(&own, "own-package-binary"),
                Some(PathBuf::from("/built/own-package-binary")),
                "the package under test's own binary is the run's"
            );
            assert_eq!(
                built_by_the_run("another-package", "own-package-binary"),
                None,
                "another package's binary is not the run's"
            );
        }
    }
}
