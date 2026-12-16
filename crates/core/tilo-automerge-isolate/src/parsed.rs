//! The changes a write carries, read once for every check that reads them.
//!
//! A record write passes through several readers on its way in: the claims it
//! makes, the opened-mutation check, the decision on it, the cleartext it
//! carries, the draft it lands in and the resource changes it names each read
//! the same bytes as changes. Reading a change verifies its hash and decodes
//! its columns, so each reader paid that again for every write. The changes
//! read from some bytes are kept here with those bytes, and the next reader of
//! the same bytes takes a copy.
//!
//! Taking a copy skips the checks reading makes, each change's hash among
//! them, so a reading is handed out only for bytes equal to the ones it was
//! read from: a BLAKE3 digest finds the candidate and the bytes themselves are
//! compared. A peer cannot have its bytes taken for another write's verified
//! changes, and a reader only ever receives the changes the bytes it passed
//! carry, whichever workspace read them first.
//!
//! Reading is a pure function of the bytes, so a copy is what reading them
//! again gives. Only what read without a refusal is kept, and what is kept is
//! bounded by the bytes it was read from and the changes it was read as, whose
//! own memory is several times those bytes. A reading is kept for the write
//! being read, not for the history it belongs to: a device writing a record
//! would otherwise hold its recent writes decoded beside the bytes it stores of
//! them. The least recently used goes first.

use std::cell::Cell;
use std::sync::Mutex;

use automerge::Change;
use tilo_lock::MutexRecover as _;

/// Larger inputs are rare (whole documents) and are read again each time.
const MAX_INPUT_BYTES: usize = 1024 * 1024;

/// Most the kept readings stand for: the bytes they were read from and the
/// changes read from them, whose memory is several times that again.
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// Most readings kept: the readers of one write come within a few writes of
/// each other, so this holds what the writes being read now need, and no more
/// of a record's history. Every lookup compares against each reading kept.
const MAX_READINGS: usize = 16;

static KEPT: Mutex<Kept> = Mutex::new(Kept {
    readings: Vec::new(),
    bytes: 0,
    uses: 0,
});

thread_local! {
    /// How many inputs this thread read rather than took from [`KEPT`], so a
    /// test can count what reading the same write again costs.
    static READ: Cell<usize> = const { Cell::new(0) };
}

struct Kept {
    readings: Vec<Reading>,
    /// What the kept readings hold together.
    bytes: usize,
    uses: u64,
}

struct Reading {
    /// What it holds: the bytes it was read from and the changes read from them.
    held: usize,
    digest: [u8; 32],
    bytes: Box<[u8]>,
    changes: Vec<Change>,
    used: u64,
}

/// The changes `bytes` carry, read by `read` unless a reader already read them.
pub(crate) fn changes<E>(
    bytes: &[u8],
    read: impl FnOnce(&[u8]) -> Result<Vec<Change>, E>,
) -> Result<Vec<Change>, E> {
    if bytes.len() > MAX_INPUT_BYTES {
        note_read();
        return read(bytes);
    }
    let digest = *blake3::hash(bytes).as_bytes();
    let found = {
        let mut kept = KEPT.lock_recover();
        kept.uses = kept.uses.wrapping_add(1);
        let used = kept.uses;
        kept.readings
            .iter_mut()
            .find(|reading| reading.digest == digest && *reading.bytes == *bytes)
            .map(|reading| {
                reading.used = used;
                reading.changes.clone()
            })
    };
    if let Some(changes) = found {
        return Ok(changes);
    }
    note_read();
    let changes = read(bytes)?;
    keep(bytes, digest, changes.clone());
    Ok(changes)
}

fn keep(bytes: &[u8], digest: [u8; 32], changes: Vec<Change>) {
    let held = bytes.len().saturating_add(
        changes
            .iter()
            .map(|change| change.raw_bytes().len())
            .sum::<usize>(),
    );
    let bytes: Box<[u8]> = bytes.into();
    let mut gone = Vec::new();
    let mut kept = KEPT.lock_recover();
    kept.uses = kept.uses.wrapping_add(1);
    let used = kept.uses;
    if !kept
        .readings
        .iter()
        .any(|reading| reading.digest == digest && reading.bytes == bytes)
    {
        kept.readings.push(Reading {
            held,
            digest,
            bytes,
            changes,
            used,
        });
        kept.bytes = kept.bytes.saturating_add(held);
    }
    while kept.bytes > MAX_BYTES || kept.readings.len() > MAX_READINGS {
        let Some(oldest) = kept
            .readings
            .iter()
            .enumerate()
            .min_by_key(|(_, reading)| reading.used)
            .map(|(at, _)| at)
        else {
            break;
        };
        let reading = kept.readings.swap_remove(oldest);
        kept.bytes = kept.bytes.saturating_sub(reading.held);
        gone.push(reading);
    }
    drop(kept);
    drop(gone);
}

fn note_read() {
    READ.with(|read| read.set(read.get().saturating_add(1)));
}

/// How many inputs [`crate::parse_changes`] read on this thread, rather than
/// took from a reader that already read the same bytes.
#[must_use]
pub fn read() -> usize {
    READ.with(Cell::get)
}
