//! What the last pass left both sides as, kept durably so a restart tells
//! a change made while nothing ran from a path that was always there.

use std::collections::BTreeMap;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::local::Stamp;

/// One version of a workspace path, as far as the folder is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    Dir,
    Empty,
    /// Opaque content by its content id.
    Content {
        hash: [u8; 32],
        size: u64,
    },
    /// What a baseline wrote for a file the tree once kept as a document. No file is one
    /// now, so no path reads as it: the next pass sees such a path as changed and takes the
    /// file as it is.
    Document {
        digest: [u8; 32],
    },
}

/// A path both sides agreed on at the end of the last pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Synced {
    pub dir: bool,
    /// The workspace document id, which a rename keeps.
    pub record: Option<[u8; 16]>,
    pub remote: Mark,
    pub local: Stamp,
}

impl Synced {
    /// Half-open lexicographical range matching every key `k` where `k` sits strictly beneath
    /// `dir` (`"{dir}/..."`): `"{dir}/"` through `"{dir}0"` (exclusive), since `b'/' + 1 == b'0'`.
    pub fn below_range(dir: &str) -> Range<String> {
        let mut start = String::with_capacity(dir.len().saturating_add(1));
        start.push_str(dir);
        start.push('/');
        let mut end = String::with_capacity(dir.len().saturating_add(1));
        end.push_str(dir);
        end.push('0');
        start..end
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    entries: BTreeMap<String, Synced>,
}

pub struct Baseline {
    path: PathBuf,
    pub entries: BTreeMap<String, Synced>,
}

impl Baseline {
    /// The baseline kept at `path`; empty when there is none yet.
    pub fn open(path: &Path) -> io::Result<Self> {
        let stored = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<Stored>(&bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Stored::default(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            path: path.to_path_buf(),
            entries: stored.entries,
        })
    }

    pub fn save(&self) -> io::Result<()> {
        let stored = Stored {
            entries: self.entries.clone(),
        };
        let bytes = serde_json::to_vec(&stored).map_err(io::Error::other)?;
        tilo_files::native::atomic::write_creating_parent_with_mode(&self.path, &bytes, 0o600)
    }

    pub fn rename(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        let mut moved: Vec<String> = Vec::new();
        if self.entries.contains_key(from) {
            moved.push(from.to_owned());
        }
        moved.extend(
            self.entries
                .range(Synced::below_range(from))
                .map(|(path, _)| path.clone()),
        );
        for path in moved {
            if let Some(synced) = self.entries.remove(&path) {
                let rest = path.get(from.len()..).unwrap_or_default();
                self.entries.insert(format!("{to}{rest}"), synced);
            }
        }
    }
}
