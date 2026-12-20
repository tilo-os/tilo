use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};

fn field<'a>(entry: &'a Value, name: &str) -> Option<&'a str> {
    entry.get(name)?.as_str()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    release_catalog()
}

/// The catalogue of media the installer offers: the reviewed one beside the crate, or a release
/// tag's, which names the media that tag built and signed (`TILO_RELEASE_CATALOG`).
fn release_catalog() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=TILO_RELEASE_CATALOG");
    let source = env::var_os("TILO_RELEASE_CATALOG").map_or_else(
        || {
            Ok::<_, env::VarError>(
                PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).join("release-catalog.json"),
            )
        },
        |path| Ok(PathBuf::from(path)),
    )?;
    println!("cargo:rerun-if-changed={}", source.display());
    let out = PathBuf::from(env::var("OUT_DIR")?);
    let bytes = fs::read(&source)?;
    let catalog: Value = serde_json::from_slice(&bytes)?;
    let entries = catalog
        .get("releases")
        .and_then(Value::as_array)
        .ok_or("missing releases")?;
    fs::write(out.join("release-catalog.json"), bytes)?;

    // The running host can differ from the build target (e.g. Windows on ARM).
    // Never leave a stale manifest behind when switching to a media-only build.
    for arch in ["x86_64", "aarch64"] {
        let name = format!("tilo-internal-installer-{arch}.json");
        let mut manifest = Vec::new();
        if let Some(entry) = entries.iter().find(|entry| {
            field(entry, "purpose") == Some("tilo-internal-installer")
                && field(entry, "arch") == Some(arch)
        }) {
            let path = source.with_file_name(&name);
            println!("cargo:rerun-if-changed={}", path.display());
            manifest = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let digest = hex::encode(Sha256::digest(&manifest));
            if entry.get("manifest_size").and_then(Value::as_u64) != Some(manifest.len() as u64)
                || field(entry, "manifest_sha256") != Some(digest.as_str())
            {
                return Err(format!("{name} does not match the installer catalog").into());
            }
        }
        fs::write(out.join(name), manifest)?;
    }
    Ok(())
}
