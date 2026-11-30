//! The Rust crate a package carries (`app hello "Hello" (rust: "rust")`), built as part of the
//! package: compiled to `wasm32-unknown-unknown` by Cargo and carried in the package's module
//! ([`crate::meta::RUST_SECTION`]), so it travels wherever the module does — a `.tapp`, the host
//! that runs the app's instances, a web page — and is signed and hashed with it.
//!
//! The crate is built against the `tilolang-rust` SDK, whose `export!` gives the module the one
//! interface the runtime reads. What it may do is decided where it runs, not here: the runtime
//! loads it in the package's own wasm sandbox and links it nothing, so it computes and answers and
//! reaches nothing at all.

use std::path::Path;

/// The target a package's Rust is compiled for: one module for every platform the runtime runs on.
pub const TARGET: &str = "wasm32-unknown-unknown";

/// Build the crate in `crate_dir` for [`TARGET`] and answer the module it compiled to.
///
/// # Errors
///
/// Cargo could not be run, the crate did not build (Cargo's own diagnostics go to stderr), or it
/// built no `cdylib` module.
#[cfg(not(target_arch = "wasm32"))]
pub fn build(crate_dir: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};

    let manifest = crate_dir.join("Cargo.toml");
    if !manifest.is_file() {
        return Err(format!(
            "the package carries the Rust crate at {}, which has no Cargo.toml",
            crate_dir.display()
        ));
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut child = Command::new(&cargo)
        .current_dir(crate_dir)
        // Run in the crate's directory, which its toolchain file and Cargo's config are read
        // from: the manifest is named from there, so a package named by a relative path builds.
        .args(["build", "--release", "--target", TARGET, "--manifest-path"])
        .arg("Cargo.toml")
        .arg("--message-format=json-render-diagnostics")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| {
            format!(
                "the package's Rust crate is built with Cargo, which did not start ({}): {error}",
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
            "the package's Rust crate at {} did not build for {TARGET} (Cargo's errors are above; \
             `rustup target add {TARGET}` installs the target)",
            crate_dir.display()
        ));
    }
    let module = said
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["reason"] == "compiler-artifact")
        .filter(|message| {
            message["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "cdylib"))
        })
        .filter_map(|message| {
            message["filenames"].as_array().and_then(|files| {
                files
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .find(|file| {
                        Path::new(file)
                            .extension()
                            .is_some_and(|extension| extension.eq_ignore_ascii_case("wasm"))
                    })
                    .map(str::to_owned)
            })
        })
        .next_back()
        .ok_or_else(|| {
            format!(
                "the package's Rust crate at {} built no wasm module: its `[lib]` is \
                 `crate-type = [\"cdylib\"]`",
                crate_dir.display()
            )
        })?;
    let bytes = std::fs::read(&module).map_err(|error| format!("{module}: {error}"))?;
    if !bytes.starts_with(b"\0asm") {
        return Err(format!("{module} is no wasm module"));
    }
    Ok(bytes)
}

/// A page builds no Rust: its packages arrive built.
///
/// # Errors
///
/// Always.
#[cfg(target_arch = "wasm32")]
pub fn build(crate_dir: &Path) -> Result<Vec<u8>, String> {
    Err(format!(
        "the Rust crate at {} is built where Cargo runs, not on a page",
        crate_dir.display()
    ))
}
