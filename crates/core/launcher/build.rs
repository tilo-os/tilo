//! The launcher's build: a digest of the sources it is built from, which every program that
//! starts `tilo-launcher` is built with too ([`launcher::BUILD`]). The launcher and the daemon
//! that starts it agree on its arguments and on the descriptors it is handed beside them, and
//! nothing else says which launcher speaks which; so a daemon starts only a launcher built from
//! the sources it was.

use std::path::{Path, PathBuf};

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    println!("cargo::rerun-if-changed=src");
    let mut files = Vec::new();
    sources(&root.join("src"), &mut files);
    files.sort();
    // FNV-1a over each file's path and bytes: the same on every toolchain, and two launchers
    // share it only when they were built from the same sources.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut take = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for file in files {
        let relative = file.strip_prefix(root).unwrap_or(&file);
        take(relative.to_string_lossy().as_bytes());
        take(&[0]);
        take(&std::fs::read(&file).unwrap_or_default());
        take(&[0]);
    }
    println!("cargo::rustc-env=TILO_LAUNCHER_BUILD={hash:016x}");
}

fn sources(dir: &Path, into: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, into);
        } else {
            into.push(path);
        }
    }
}
