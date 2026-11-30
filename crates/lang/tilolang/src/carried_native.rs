//! The native part a package carries (`app hello "Hello" (native: "native")`): a program of the
//! package's own, built from the Rust crate in that directory for each target the build supports
//! and carried in the package's payload, signed and hashed with it.
//!
//! What it may do is decided where it runs, not here. It runs only once the person gives the
//! package its own process on their device, as a process of its own in the package's sandbox,
//! with only what that answer gives it; it never shares the runtime's memory, and its actions are
//! the package's.
//!
//! What builds where: a build on Linux compiles it for that machine's own Linux target, which is
//! the one a Tilo device on Linux runs. A build on any other system refuses the package: macOS
//! would build an `-apple-darwin` program, but no macOS device starts a package's native part yet,
//! and Android lets an app run no program it did not ship inside its own APK.

use std::path::{Path, PathBuf};

/// Where a target's program sits in a package's payload: `native/<target>/<program>`.
pub const PAYLOAD_DIR: &str = "native";

/// The Rust target a package's native part is compiled for on this machine, `None` where none is
/// built ([`self`]).
#[must_use]
pub fn host_target() -> Option<String> {
    cfg!(target_os = "linux").then(|| format!("{}-unknown-linux-gnu", std::env::consts::ARCH))
}

/// One build of a native part: the target it runs on and its program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Built {
    /// The Rust target triple it was compiled for.
    pub target: String,
    /// The program, as Cargo left it.
    pub program: PathBuf,
}

impl Built {
    /// Where the program sits in the package's payload.
    #[must_use]
    pub fn payload_path(&self) -> PathBuf {
        let name = self
            .program
            .file_name()
            .map_or_else(|| "native".into(), std::ffi::OsStr::to_os_string);
        Path::new(PAYLOAD_DIR).join(&self.target).join(name)
    }
}

/// Build the crate in `crate_dir` for this machine's target ([`host_target`]) and answer its
/// program.
///
/// # Errors
///
/// This machine builds no native part, Cargo could not be run, the crate did not build (Cargo's
/// own diagnostics go to stderr), or it built no one program.
#[cfg(not(target_arch = "wasm32"))]
pub fn build(crate_dir: &Path) -> Result<Built, String> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};

    let target = host_target().ok_or_else(|| {
        format!(
            "the package's native part at {} is built on Linux, for the Tilo devices that run \
             one; this system builds none",
            crate_dir.display()
        )
    })?;
    let manifest = crate_dir.join("Cargo.toml");
    if !manifest.is_file() {
        return Err(format!(
            "the package's native part is the Rust crate at {}, which has no Cargo.toml",
            crate_dir.display()
        ));
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut child = Command::new(&cargo)
        .current_dir(crate_dir)
        .args(["build", "--release", "--bins", "--target", &target])
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--message-format=json-render-diagnostics")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| {
            format!(
                "the package's native part is built with Cargo, which did not start ({}): {error}",
                Path::new(&cargo).display()
            )
        })?;
    let mut said = String::new();
    child
        .stdout
        .take()
        .ok_or("Cargo's output could not be read")?
        .read_to_string(&mut said)
        .map_err(|error| format!("Cargo's output could not be read: {error}"))?;
    let status = child
        .wait()
        .map_err(|error| format!("Cargo did not finish: {error}"))?;
    if !status.success() {
        return Err(format!(
            "the package's native part at {} did not build for {target} (Cargo's errors are above)",
            crate_dir.display()
        ));
    }
    let programs: Vec<PathBuf> = said
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["reason"] == "compiler-artifact")
        .filter(|message| {
            message["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
        })
        .filter_map(|message| message["executable"].as_str().map(PathBuf::from))
        .collect();
    match programs.as_slice() {
        [program] => Ok(Built {
            target,
            program: program.clone(),
        }),
        [] => Err(format!(
            "the package's native part at {} built no program: its crate has one `[[bin]]` (a \
             `src/main.rs`)",
            crate_dir.display()
        )),
        many => Err(format!(
            "the package's native part at {} built {} programs; it is one",
            crate_dir.display(),
            many.len()
        )),
    }
}

/// A page builds no native part: its packages arrive built.
///
/// # Errors
///
/// Always.
#[cfg(target_arch = "wasm32")]
pub fn build(crate_dir: &Path) -> Result<Built, String> {
    Err(format!(
        "the native part at {} is built where Cargo runs, not on a page",
        crate_dir.display()
    ))
}

#[cfg(test)]
mod tests {
    use crate::parser::parse_file_at;

    /// The header names the crate of the package's native part beside its sources, prints it back
    /// as written, and refuses a directory outside the package.
    #[test]
    fn the_header_names_a_native_crate_of_the_package() {
        let source = "app shapes \"Shapes\" (native: \"native\")\n";
        let (parsed, diagnostics) = parse_file_at(source, 0, 0);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let header = parsed.header.expect("the app header");
        assert_eq!(header.native.as_deref(), Some("native"));
        assert_eq!(header.rust, None);
        assert!(
            crate::print::print_file(Some(&header), &[], &[]).contains("native: \"native\""),
            "the printer keeps it"
        );

        for outside in ["../native", "/native", ""] {
            let source = format!("app shapes \"Shapes\" (native: {outside:?})\n");
            let (_, diagnostics) = parse_file_at(&source, 0, 0);
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.message.contains("is no directory of the package")),
                "{outside:?}: {diagnostics:?}"
            );
        }
        let (_, diagnostics) = parse_file_at(
            "app shapes \"Shapes\" (native: \"a\", native: \"b\")\n",
            0,
            0,
        );
        assert!(
            diagnostics
                .iter()
                .any(|d| d.message.contains("`native:` is given twice")),
            "{diagnostics:?}"
        );
    }
}
