//! One anonymous file that the original shell still holds after its daemon dies.
//! The signature is also the commit marker. Clear it before a store write, then
//! write the new projection and sign it last. A torn or copied slot opens nothing.

use std::fs::File;
use std::os::unix::fs::{FileExt as _, MetadataExt as _};

use ed25519_dalek::{Signature, VerifyingKey};
use rustix::fs::{OFlags, SealFlags, fcntl_get_seals, fcntl_getfl};
use serde::{Deserialize, Serialize};

use super::{MemberDevice, PageWindow, Reading};

pub const PAGE_MEMORY_BYTES: u64 = 65_536;
const EMPTY: &[u8; 65_536] = &[0; 65_536];
const SIGNATURE: u64 = 64;
const HEADER: u64 = SIGNATURE + 4;
const UNAVAILABLE: &str = "the window's page memory is unavailable";
const INVALID: &str = "the window has no confirmed page in memory";

#[derive(Serialize, Deserialize)]
pub(super) struct Saved {
    pub window: PageWindow,
    pub surface: [u8; 32],
    pub reading: Reading,
}

/// The daemon owns the contents. The shell keeps the descriptor, never
/// supplying a URL or naming a different item's fields.
pub(super) struct Memory {
    file: File,
    inode: u64,
    // Only this registration's last write may be cleared by a late close.
    signature: Option<[u8; 64]>,
    used: usize,
}

impl Memory {
    pub(super) fn same_file(&self, other: &Self) -> bool {
        self.inode == other.inode
    }

    pub(super) fn new(file: File) -> Result<Self, String> {
        let metadata = file.metadata().map_err(|_| UNAVAILABLE)?;
        let seals = fcntl_get_seals(&file).map_err(|_| UNAVAILABLE)?;
        let flags = fcntl_getfl(&file).map_err(|_| UNAVAILABLE)?;
        if metadata.len() != PAGE_MEMORY_BYTES
            || !metadata.is_file()
            || !seals.contains(SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL)
            || seals.intersects(SealFlags::WRITE | SealFlags::FUTURE_WRITE)
            || !flags.contains(OFlags::RDWR)
            || flags.contains(OFlags::APPEND)
        {
            return Err(UNAVAILABLE.into());
        }
        Ok(Self {
            file,
            inode: metadata.ino(),
            signature: None,
            used: EMPTY.len(),
        })
    }

    fn digest(&self, bytes: &[u8]) -> [u8; 32] {
        let mut hash = blake3::Hasher::new_derive_key("tilo.browser.local-window.v2");
        hash.update(&self.inode.to_le_bytes());
        hash.update(bytes);
        *hash.finalize().as_bytes()
    }

    fn marker(&self) -> Result<[u8; 64], String> {
        let mut signature = [0; 64];
        self.file
            .read_exact_at(&mut signature, 0)
            .map_err(|_| UNAVAILABLE)?;
        Ok(signature)
    }

    pub(super) fn current(&self) -> bool {
        self.signature
            .is_some_and(|signature| self.marker().ok() == Some(signature))
    }

    pub(super) fn read(&mut self, device: &MemberDevice) -> Result<Saved, String> {
        let signature = self.marker()?;
        let mut size = [0; 4];
        self.file
            .read_exact_at(&mut size, SIGNATURE)
            .map_err(|_| UNAVAILABLE)?;
        let len = u32::from_le_bytes(size);
        if len == 0 {
            return Err("the window's page memory is empty".into());
        }
        if u64::from(len) > PAGE_MEMORY_BYTES.saturating_sub(HEADER) {
            return Err("the window's page memory has an invalid size".into());
        }
        let mut bytes = vec![0; usize::try_from(len).map_err(|_| INVALID)?];
        self.file
            .read_exact_at(&mut bytes, HEADER)
            .map_err(|_| UNAVAILABLE)?;
        VerifyingKey::from_bytes(&device.device())
            .and_then(|key| {
                key.verify_strict(&self.digest(&bytes), &Signature::from_bytes(&signature))
            })
            .map_err(|_| "the window's page signature could not be verified")?;
        self.signature = Some(signature);
        postcard::from_bytes(&bytes).map_err(|_| "the window's page format is unavailable".into())
    }

    /// No write or close of an earlier registration clears a newer one.
    pub(super) fn clear(&mut self) -> Result<(), String> {
        if let Some(signature) = self.signature
            && self.marker()? != signature
        {
            return Err(INVALID.into());
        }
        if self.used != 0 {
            self.file
                .write_all_at(EMPTY.get(..self.used).ok_or(UNAVAILABLE)?, 0)
                .map_err(|_| UNAVAILABLE)?;
            self.used = 0;
        }
        self.signature = None;
        Ok(())
    }

    pub(super) fn publish(&mut self, page: &Saved, device: &MemberDevice) -> Result<(), String> {
        let bytes = postcard::to_stdvec(page).map_err(|_| INVALID)?;
        let len = u32::try_from(bytes.len()).map_err(|_| INVALID)?;
        if u64::from(len) > PAGE_MEMORY_BYTES.saturating_sub(HEADER) {
            return Err(INVALID.into());
        }
        let signature =
            collab_types::signer::sign_now(device.signer.as_ref(), self.digest(&bytes).to_vec())
                .map_err(|_| UNAVAILABLE)?;
        self.used = usize::try_from(HEADER)
            .map_err(|_| INVALID)?
            .saturating_add(bytes.len());
        self.file
            .write_all_at(&len.to_le_bytes(), SIGNATURE)
            .and_then(|()| self.file.write_all_at(&bytes, HEADER))
            .and_then(|()| self.file.write_all_at(&signature, 0))
            .map_err(|_| UNAVAILABLE)?;
        self.signature = Some(signature);
        Ok(())
    }
}
