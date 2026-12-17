//! What the host keeps of each workspace's content, by the member whose push
//! brought it and the hour it came, and who holds it, in a file beside the
//! content it counts.
//!
//! The limits count bytes per member, per workspace and per hour. A host that
//! kept its ledgers in memory alone forgot, on a restart, that a member had
//! already filled their share or their hour: the next write passed. So each
//! kept item is noted here as it lands, and a workspace the host opens is
//! counted back from here — what its store still holds, and nothing else — and
//! kept current as further writes land.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tilo_lock::MutexRecover as _;

/// The directory, under the content store's, the ledgers sit in.
pub(super) const DIRECTORY: &str = "kept";

/// What a line of a ledger takes at least, its address and member hex and its fields: the
/// buffer a batch's lines are written into starts roomy enough that it fills once.
const LINE_BYTES: usize = 384;

/// One piece of content the host kept: its address, the member whose answer it
/// came from, how many bytes it is, and when it came, milliseconds since the
/// Unix epoch.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Entry {
    pub(super) hash: String,
    /// The member that answered with it, lowercase hex: the person the device
    /// belongs to, or the device itself for one that belongs to nobody.
    pub(super) member: String,
    pub(super) bytes: u64,
    pub(super) at: u64,
    /// The app whose record pushed it.
    #[serde(default)]
    pub(super) app: String,
    /// Who holds it: members, lowercase hex, and the manifests of the files
    /// it is a chunk of. Each change of them is a line of its own, the last
    /// one standing.
    #[serde(default)]
    pub(super) held: Vec<String>,
}

/// The ledger of each workspace the host keeps content for.
pub(super) struct Ledger {
    dir: PathBuf,
    /// Each ledger noted in, open to append to: a workspace's files are noted a line each as
    /// they land, and opening the file for each line cost more than writing it.
    open: Mutex<BTreeMap<PathBuf, std::fs::File>>,
}

impl Ledger {
    /// The ledgers under `dir`, beside the content they count.
    pub(super) fn in_dir(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            open: Mutex::default(),
        }
    }

    /// Every piece the host kept for `workspace` that `holds` says it keeps
    /// still, one per address.
    pub(super) fn read(&self, workspace: &str, holds: impl Fn(&str) -> bool) -> Vec<Entry> {
        let Some(path) = self.path(workspace) else {
            return Vec::new();
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Vec::new();
        };
        let mut kept: BTreeMap<String, Entry> = BTreeMap::new();
        for line in text.lines() {
            if let Ok(entry) = serde_json::from_str::<Entry>(line) {
                kept.insert(entry.hash.clone(), entry);
            }
        }
        let written = kept.len();
        kept.retain(|hash, _| holds(hash));
        // What the store let go of is no longer counted: a ledger much longer
        // than what stands is written again, so it stays the size of the
        // content it counts.
        if kept.len().saturating_mul(2).saturating_add(32) < written {
            self.rewrite(&path, &kept);
        }
        kept.into_values().collect()
    }

    /// Note that the host kept each of `entries` for `workspace`, in one write.
    pub(super) fn note_all(&self, workspace: &str, entries: &[Entry]) {
        if entries.is_empty() {
            return;
        }
        let Some(path) = self.path(workspace) else {
            return;
        };
        // Each piece is a line of its own, as every line of a ledger is one piece, written
        // straight into the batch's buffer: a build that reads a line a piece reads what this
        // one noted, and a batch's lines are one write.
        let mut lines = Vec::with_capacity(entries.len().saturating_mul(LINE_BYTES));
        for entry in entries {
            let at = lines.len();
            if serde_json::to_writer(&mut lines, entry).is_err() {
                // A line cut short would be read as a piece that was never kept: the bytes it
                // wrote stand no line.
                lines.truncate(at);
                continue;
            }
            lines.push(b'\n');
        }
        let mut open = self.open.lock_recover();
        if !open.contains_key(&path) {
            if let Some(dir) = path.parent()
                && let Err(error) = std::fs::create_dir_all(dir)
            {
                tracing::warn!(%error, path = %path.display(), "a workspace's ledger was not made");
                return;
            }
            match std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                Ok(file) => {
                    open.insert(path.clone(), file);
                }
                Err(error) => {
                    tracing::warn!(%error, path = %path.display(), "what the host kept was not noted");
                    return;
                }
            }
        }
        let Some(file) = open.get_mut(&path) else {
            return;
        };
        // One write for the lines, whole: a host that stops mid-burst leaves every line it wrote.
        if let Err(error) = file.write_all(&lines) {
            tracing::warn!(%error, path = %path.display(), "what the host kept was not noted");
            open.remove(&path);
        }
    }

    /// Write the ledger again, holding only what `kept` counts. The file noted in until now is
    /// let go of: the next line goes to the one written here.
    fn rewrite(&self, path: &Path, kept: &BTreeMap<String, Entry>) {
        let mut open = self.open.lock_recover();
        open.remove(path);
        let mut text = String::new();
        for entry in kept.values() {
            if let Ok(line) = serde_json::to_string(entry) {
                text.push_str(&line);
                text.push('\n');
            }
        }
        let partial = path.with_extension("partial");
        let written = std::fs::write(&partial, text).and_then(|()| std::fs::rename(&partial, path));
        // Held until the file is replaced: a line noted meanwhile would go to the one replaced.
        drop(open);
        if let Err(error) = written {
            tracing::warn!(%error, path = %path.display(), "a workspace's ledger was not written again");
        }
    }

    /// The file `workspace`'s ledger is kept in; `None` for an id that names no
    /// workspace (every ledger is under this directory, never another's).
    fn path(&self, workspace: &str) -> Option<PathBuf> {
        let named = !workspace.is_empty()
            && workspace
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        named.then(|| self.dir.join(format!("{workspace}.jsonl")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(hash: u8) -> Entry {
        Entry {
            hash: format!("{hash:02x}").repeat(32),
            member: "ab".repeat(32),
            bytes: 1024,
            at: 1_700_000_000_000,
            app: "so.tilo.files".to_owned(),
            held: vec!["cd".repeat(32)],
        }
    }

    /// A batch of pieces is noted as one line each, so a build that reads a line as a piece —
    /// the one this was rolled back to — reads every piece the batch noted.
    #[test]
    fn every_line_of_a_noted_batch_stands_for_one_piece() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::in_dir(dir.path());
        let entries = [entry(1), entry(2), entry(3)];
        ledger.note_all("test-workspace", &entries);
        let text = std::fs::read_to_string(dir.path().join("test-workspace.jsonl")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), entries.len(), "a line a piece");
        for line in lines {
            let read: Entry = serde_json::from_str(line).expect("a line stands for a piece alone");
            assert_eq!(read.bytes, 1024);
        }
        let kept = ledger.read("test-workspace", |_| true);
        assert_eq!(kept.len(), entries.len());
    }

    /// A line that holds a batch, or one a crash cut short, is passed over by a reader that
    /// takes a line for a piece: what a batch line would cost a build rolled back to is a
    /// piece not counted, silently. The ledger notes a piece a line for that reason.
    #[test]
    fn a_batch_line_is_passed_over_as_a_missing_piece() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test-workspace.jsonl");
        let piece = serde_json::to_string(&entry(1)).unwrap();
        let batch = serde_json::to_string(&vec![entry(2), entry(3)]).unwrap();
        let torn = &serde_json::to_string(&entry(4)).unwrap()[..40];
        std::fs::write(&path, format!("{piece}\n{batch}\n{torn}\n")).unwrap();
        let ledger = Ledger::in_dir(dir.path());
        let kept = ledger.read("test-workspace", |_| true);
        assert_eq!(kept.len(), 1, "a batch line and a torn line count no piece");
        assert_eq!(kept[0].hash, entry(1).hash);
    }
}
