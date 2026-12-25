//! Shared provenance authority, bounded private JSON I/O, and per-person cached JSON stores.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, RwLock};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tilo_lock::{MutexRecover as _, RwLockRecover as _};

/// Who authored a stored assistant record or rule, ranked from lowest to highest authority.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum ProvenanceAuthority {
    DecisionModel,
    #[default]
    LargeModel,
    Person,
}

impl ProvenanceAuthority {
    #[must_use]
    pub const fn may_overwrite(self, existing: Self) -> bool {
        self.rank() >= existing.rank()
    }

    #[must_use]
    pub const fn is_person(self) -> bool {
        matches!(self, Self::Person)
    }

    #[must_use]
    pub const fn may_promote_contact_group(self) -> bool {
        matches!(self, Self::Person)
    }

    const fn rank(self) -> u8 {
        match self {
            Self::DecisionModel => 0,
            Self::LargeModel => 1,
            Self::Person => 2,
        }
    }
}

/// Mint a short random id with `prefix` and `len` hex characters.
pub(crate) fn short_id(prefix: &str, len: usize) -> String {
    let raw = uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}{}", raw.get(..len).unwrap_or(&raw))
}

/// Read a bounded JSON file, returning `Ok(None)` when absent.
pub(crate) fn read_json_bounded<T: DeserializeOwned>(
    path: &Path,
    max_bytes: u64,
    err_too_large: &str,
) -> Result<Option<T>, String> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(m) if m.len() > max_bytes => return Err(err_too_large.to_owned()),
        Ok(_) => {}
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| format!("invalid JSON at line {}, column {}", e.line(), e.column()))
}

/// For metadata that authorizes access to separate blobs, only a genuinely
/// absent file can mean a new store. Never substitute a cached copy on failure.
pub(crate) fn read_json_strict<T: DeserializeOwned>(
    path: &Path,
    max_bytes: u64,
    err_too_large: &str,
) -> Result<Option<T>, String> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(meta) if !meta.is_file() => return Err("Invalid metadata file.".to_owned()),
        Ok(_) => {}
    }
    read_json_bounded(path, max_bytes, err_too_large)?
        .map(Some)
        .ok_or_else(|| "The metadata disappeared while it was being read.".to_owned())
}

/// Write a bounded JSON file atomically with private (`0600`) permissions.
pub(crate) fn write_json_bounded<T: Serialize + ?Sized>(
    path: &Path,
    value: &T,
    max_bytes: u64,
    err_too_large: &str,
) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(err_too_large.to_owned());
    }
    tilo_files::native::atomic::write_private(path, &bytes).map_err(|e| e.to_string())
}

/// Thread-safe per-person cache backed by private bounded JSON files on disk,
/// with a change-counter watch channel for live followers.
pub(crate) struct PersonJsonCache<S> {
    writing: Mutex<()>,
    entries: RwLock<HashMap<[u8; 32], S>>,
    moved: tokio::sync::watch::Sender<u64>,
}

impl<S> Default for PersonJsonCache<S> {
    fn default() -> Self {
        Self {
            writing: Mutex::default(),
            entries: RwLock::default(),
            moved: tokio::sync::watch::Sender::new(0),
        }
    }
}

impl<S> PersonJsonCache<S> {
    #[must_use]
    pub(crate) fn changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.moved.subscribe()
    }

    pub(crate) fn notify(&self) {
        self.moved.send_modify(|c| *c = c.wrapping_add(1));
    }
}

impl<S: Clone + Default + Serialize + DeserializeOwned> PersonJsonCache<S> {
    pub(crate) fn read_or_load(
        &self,
        person: &[u8; 32],
        path: &Path,
        max_bytes: u64,
        tag: &str,
    ) -> S {
        let cached = self.entries.read_recover().get(person).cloned();
        if let Some(cached) = cached {
            return cached;
        }
        let loaded = match read_json_bounded::<S>(path, max_bytes, "store exceeds size limit") {
            Ok(Some(state)) => state,
            Ok(None) => S::default(),
            Err(error) => {
                tracing::warn!(store = tag, %error, "person store could not be read; using default");
                S::default()
            }
        };
        let mut entries = self.entries.write_recover();
        let state = entries.entry(*person).or_insert(loaded).clone();
        drop(entries);
        state
    }

    pub(crate) fn mutate<R>(
        &self,
        person: &[u8; 32],
        path: &Path,
        max_bytes: u64,
        (tag, err_too_large): (&str, &str),
        change: impl FnOnce(&mut S) -> Result<(R, bool), String>,
    ) -> Result<(R, S, bool), String> {
        let load = || {
            let cached = self.entries.read_recover().get(person).cloned();
            if let Some(cached) = cached {
                return Ok(cached);
            }
            match read_json_bounded::<S>(path, max_bytes, err_too_large) {
                Ok(state) => Ok(state.unwrap_or_default()),
                Err(error) => {
                    tracing::warn!(store = tag, %error, "person store could not be read before mutation");
                    Ok(S::default())
                }
            }
        };
        let result = self.mutate_from(person, path, max_bytes, err_too_large, load, change)?;
        if result.2 {
            self.notify();
        }
        Ok(result)
    }

    /// Recheck the persisted revision under the writer lock even on a cache hit.
    pub(crate) fn mutate_strict<R>(
        &self,
        person: &[u8; 32],
        path: &Path,
        max_bytes: u64,
        err_too_large: &str,
        change: impl FnOnce(&mut S) -> Result<(R, bool), String>,
    ) -> Result<(R, S, bool), String> {
        let result = self.mutate_strict_quiet(person, path, max_bytes, err_too_large, change)?;
        if result.2 {
            self.notify();
        }
        Ok(result)
    }

    /// A private decision that must never trigger a background pass.
    /// Uses the same strict reload, writer and cache publication.
    pub(crate) fn mutate_strict_quiet<R>(
        &self,
        person: &[u8; 32],
        path: &Path,
        max_bytes: u64,
        err_too_large: &str,
        change: impl FnOnce(&mut S) -> Result<(R, bool), String>,
    ) -> Result<(R, S, bool), String> {
        let load =
            || Ok(read_json_strict::<S>(path, max_bytes, err_too_large)?.unwrap_or_default());
        self.mutate_from(person, path, max_bytes, err_too_large, load, change)
    }

    fn mutate_from<R>(
        &self,
        person: &[u8; 32],
        path: &Path,
        max_bytes: u64,
        err_too_large: &str,
        load: impl FnOnce() -> Result<S, String>,
        change: impl FnOnce(&mut S) -> Result<(R, bool), String>,
    ) -> Result<(R, S, bool), String> {
        let write_guard = self.writing.lock_recover();
        let mut current = load()?;
        let (result, changed) = change(&mut current)?;
        if changed {
            write_json_bounded(path, &current, max_bytes, err_too_large)?;
        }
        self.entries
            .write_recover()
            .insert(*person, current.clone());
        drop(write_guard);
        Ok((result, current, changed))
    }
}
