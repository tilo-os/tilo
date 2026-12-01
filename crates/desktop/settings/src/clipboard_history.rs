//! The person's clipboard history: each copy one record in their own workspace, which every
//! device of theirs takes part in, so a copy made on one device is there to paste on the next.
//!
//! A record holds what describes the copy and the reference of its bytes, never the bytes: those
//! are content of the record, sealed on the device's content shelf under a key the record carries
//! and handed to the person's other devices on the record's route, as any record's pictures are. One copy
//! written is one record changed, so a history near its bounds never crosses as one frame.
//!
//! A copy its source marks secret (a password manager's hint, a secret field) is never a record:
//! the session keeps none of it, so nothing of it is in the workspace's history or reaches
//! another device.
//!
//! The one setting left in the section is whether this device keeps what the person copies.

use serde::{Deserialize, Serialize};

use crate::Key;

pub const SECTION: &str = "clipboard";

/// The kind of one copy's record.
pub const KIND: &str = "clipboard.copy";
/// What every copy's record id is under: `clipboard/<key>`, the key its bytes name.
pub const WITHIN: &str = "clipboard";
/// The verb that keeps a copy, and writes it again when it is copied once more.
pub const KEEP: &str = "keep";
/// The verb that pins or unpins a copy.
pub const PIN: &str = "pin";
/// The verb that forgets a copy.
pub const FORGET: &str = "forget";

/// The most copies the history keeps, pinned ones beside.
pub const MAX_COPIES: usize = 50;
/// The most bytes one copy carries.
pub const MAX_COPY_BYTES: usize = 256 * 1024;
/// The most bytes the copies carry together, pinned ones beside.
pub const MAX_HISTORY_BYTES: usize = 4 * 1024 * 1024;

/// One copy as its record holds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyRecord {
    /// The format its bytes are in.
    pub mime: String,
    /// Its bytes as a record names data it keeps outside itself: their hash, their size and the
    /// sealed reference they are kept under, which the workspace reads as content the record
    /// names and hands to the person's other devices.
    pub content: String,
    /// How many bytes it carries.
    pub size: u64,
    /// When it was copied, in Unix milliseconds.
    pub created_ms: u64,
    /// Whether the person keeps it when the history is cleared or full.
    #[serde(default)]
    pub pinned: bool,
    /// The device it was copied on, by its public key in lower-case hex.
    pub device: String,
}

/// The id of the record of the copy `key` names.
#[must_use]
pub fn record_id(key: &str) -> String {
    format!("{WITHIN}/{key}")
}

/// The key of the copy whose record is `id`, when it is one.
#[must_use]
pub fn key_of(id: &str) -> Option<&str> {
    id.strip_prefix(WITHIN)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|key| !key.is_empty())
}

/// The copies to forget so `records` (each with its record id) keep within the bounds: the oldest
/// unpinned ones, past [`MAX_COPIES`] copies or [`MAX_HISTORY_BYTES`] bytes of unpinned ones.
/// What the person pinned is never forgotten for room.
#[must_use]
pub fn over_bounds(records: &[(String, CopyRecord)]) -> Vec<String> {
    let mut unpinned: Vec<&(String, CopyRecord)> =
        records.iter().filter(|(_, copy)| !copy.pinned).collect();
    // Newest first: what stays is what was copied last.
    unpinned.sort_by(|(left_id, left), (right_id, right)| {
        (right.created_ms, right_id).cmp(&(left.created_ms, left_id))
    });
    let mut count = 0usize;
    let mut bytes = 0u64;
    let room = u64::try_from(MAX_HISTORY_BYTES).unwrap_or(u64::MAX);
    let mut forgotten = Vec::new();
    for (id, copy) in unpinned {
        count = count.saturating_add(1);
        bytes = bytes.saturating_add(copy.size);
        if count > MAX_COPIES || bytes > room {
            forgotten.push(id.clone());
        }
    }
    forgotten
}

/// Whether this device keeps what the person copies, to paste again later. Turning it off stops
/// new copies being kept; the copies already kept stay until they are forgotten.
pub const ENABLED: Key<bool> = Key::new(SECTION, "enabled", || true);

#[cfg(test)]
mod tests {
    use super::*;

    fn record(created_ms: u64, size: u64, pinned: bool) -> (String, CopyRecord) {
        (
            record_id(&format!("{created_ms:064x}")),
            CopyRecord {
                mime: "image/png".to_owned(),
                content: format!("{created_ms:064x}"),
                size,
                created_ms,
                pinned,
                device: "ab".repeat(32),
            },
        )
    }

    tilo_test_env::scenario! {
        fn the_history_keeps_within_its_bounds_and_never_forgets_a_pin;

        phase the_oldest_unpinned_copies_go_past_the_count;
        {
            let mut records: Vec<_> = (0..u64::try_from(MAX_COPIES).unwrap_or(0) + 3)
                .map(|at| record(at, 10, false))
                .collect();
            records.push(record(0, 10, true));
            let forgotten = over_bounds(&records);
            assert_eq!(
                forgotten,
                [record(2, 0, false).0, record(1, 0, false).0, record(0, 0, false).0],
                "the three oldest unpinned copies go, and the pinned one as old stays"
            );
        }

        phase the_oldest_unpinned_copies_go_past_the_bytes;
        {
            let big = u64::try_from(MAX_COPY_BYTES).unwrap_or(0);
            let records: Vec<_> = (0..20).map(|at| record(at, big, at == 0)).collect();
            let forgotten = over_bounds(&records);
            let kept = u64::try_from(MAX_HISTORY_BYTES).unwrap_or(0) / big;
            assert_eq!(
                forgotten.len(),
                usize::try_from(19 - kept).unwrap_or(0),
                "unpinned copies past the bytes go: {forgotten:?}"
            );
            assert!(
                !forgotten.contains(&record(0, 0, true).0),
                "a pinned copy stays whatever the bytes"
            );
        }

        phase a_record_id_names_its_copy;
        {
            assert_eq!(key_of(&record_id("cafe")), Some("cafe"));
            assert_eq!(key_of("clipboard/"), None);
            assert_eq!(key_of("settings/clipboard"), None);
        }
    }
}
