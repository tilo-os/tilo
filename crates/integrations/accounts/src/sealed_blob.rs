//! Encrypted per-person blob storage backed by [`secret_vault`] (XChaCha20-Poly1305).
//!
//! The store keeps no key of its own: every caller supplies one, derived from the person's device
//! key ([`VaultKey`]), so no key file ever sits beside the ciphertext. A blob cannot be opened
//! without that key, and the same directory under another device's key reads as empty rather than
//! as data.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use secret_vault::VaultFormat;

pub use secret_vault::VaultKey;

const FORMAT: VaultFormat = VaultFormat {
    name: "device-context",
    magic: b"TDCX",
    secret_service_label: "Tilo device context store",
    secret_service_attributes: &[("application", "Tilo"), ("purpose", "device-context")],
    dpapi_entropy: b"Tilo Device Context key v1",
};
const ENVELOPE_OVERHEAD_BYTES: usize = 4096;

fn is_enc(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some("enc")
}

fn blob_path(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let safe = !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !safe {
        return Err("invalid sealed blob identifier".to_owned());
    }
    Ok(dir.join(format!("{name}.enc")))
}

pub fn read(
    dir: &Path,
    key: &VaultKey,
    name: &str,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, String> {
    let path = blob_path(dir, name)?;
    let max_file =
        u64::try_from(max_bytes.saturating_add(ENVELOPE_OVERHEAD_BYTES)).unwrap_or(u64::MAX);
    match std::fs::metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(m) if m.len() > max_file => {
            return Err("sealed blob exceeds maximum allowed size".to_owned());
        }
        Ok(_) => {}
    }
    let ciphertext = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let plaintext = FORMAT
        .open(key, &ciphertext)
        .ok_or_else(|| "sealed blob failed authentication".to_owned())?;
    if plaintext.len() > max_bytes {
        return Err("sealed blob exceeds maximum allowed size".to_owned());
    }
    Ok(Some(plaintext.to_vec()))
}

pub fn write(
    dir: &Path,
    key: &VaultKey,
    name: &str,
    plaintext: &[u8],
    max_bytes: usize,
) -> Result<(), String> {
    if plaintext.len() > max_bytes {
        return Err("sealed blob exceeds maximum allowed size".to_owned());
    }
    let path = blob_path(dir, name)?;
    let ct = FORMAT
        .seal(key, plaintext)
        .ok_or_else(|| "sealed blob encryption failed".to_owned())?;
    tilo_files::native::atomic::write_private(&path, &ct).map_err(|e| e.to_string())
}

pub fn remove(dir: &Path, name: &str) -> Result<(), String> {
    match std::fs::remove_file(blob_path(dir, name)?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn remove_all(dir: &Path) -> Result<(), String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    for path in entries.flatten().map(|e| e.path()).filter(|p| is_enc(p)) {
        if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != ErrorKind::NotFound
        {
            return Err(e.to_string());
        }
    }
    Ok(())
}

/// The key a sealed store is opened and written with, from the 32 bytes its caller derived.
#[must_use]
pub fn key_from_bytes(bytes: &[u8; 32]) -> VaultKey {
    VaultKey::from_bytes(*bytes)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "in tests panicking is the assertion")]
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("tilo-sealed-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn round_trip_fail_closed_and_bounds() {
        let tmp = TempDir::new();
        let dir = tmp.0.join("ctx");
        let key = key_from_bytes(&[7; 32]);
        let other = key_from_bytes(&[8; 32]);
        let plain = b"{\"mail\":[{\"subject\":\"Top Secret Merger Plan\"}]}";
        write(&dir, &key, "mac-1", plain, 1024 * 1024).unwrap();
        let raw = std::fs::read(dir.join("mac-1.enc")).unwrap();
        assert!(!raw.windows(10).any(|w| w == b"Top Secret"));
        assert_eq!(
            read(&dir, &key, "mac-1", 1024 * 1024).unwrap().unwrap(),
            plain
        );
        // Another device's key opens nothing, and the store writes no key of its own.
        assert!(read(&dir, &other, "mac-1", 1024 * 1024).is_err());
        assert!(!dir.join(secret_vault::KEY_FILE).exists());
        assert!(read(&dir, &key, "mac-1", 8).is_err());
        assert!(write(&dir, &key, "mac-2", plain, 8).is_err());
        assert!(
            write(&dir, &key, "../escape", b"{}", 1024).is_err()
                && read(&dir, &key, "../escape", 1024).is_err()
        );
        remove(&dir, "missing").unwrap();
        remove_all(&dir).unwrap();
        assert!(!dir.join("mac-1.enc").exists());
    }
}
