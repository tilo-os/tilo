//! The host's revocation log: every root-signed revocation it is bound to
//! refuse, kept across restarts.
//!
//! The log is appended to: a header (`MAGIC`, then the format's version, four
//! bytes little-endian), then frames, each its length (four bytes,
//! little-endian), the postcard [`RevocationEntry`] and the first eight bytes
//! of the entry's BLAKE3 digest. A write appends the entries the log does not
//! hold as early and syncs its data, so the log grows with the revocations
//! themselves and nothing else. What a root may put here is bounded where
//! entries are taken in: only a root the host serves has its entries kept.
//!
//! A frame whose length or digest does not hold was cut short by a crash: a
//! read stops before it, and the next write cuts it off before appending. An
//! entry whose root's signature does not hold counts for nothing. A
//! log holding more than twice the frames it has distinct entries (a root
//! that revoked a key again, earlier) is written anew, whole. A log of another
//! version is refused, naming the version it holds.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;

use tilo_files::native::migration::Format;
use tilo_lock::MutexRecover as _;
use tilo_user_identity::RevocationEntry;

use super::{FilesError, atomic_write};

/// Root-signed device revocations enforced during server authentication.
pub const REVOCATIONS_FILE: &str = "revocations.log";
/// What every revocation log starts with, before its version.
const MAGIC: &[u8; 8] = b"tilorev\0";
const HEADER: usize = MAGIC.len() + 4;
/// The bytes of a frame beside its entry: its length and its digest.
const FRAMING: usize = 4 + 8;

/// The log this build writes and reads.
pub(crate) const FORMAT: Format = Format {
    name: "server revocation log",
    version: 2,
    oldest: 2,
    steps: &[],
};

/// One writer at a time in this process: a write reads where the log's last
/// whole frame ends, and another write landing between that read and its own
/// would be cut off with a torn tail.
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn header() -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(&FORMAT.version.to_le_bytes());
    bytes
}

fn frame(entry: &RevocationEntry) -> Result<Vec<u8>, FilesError> {
    let body = postcard::to_stdvec(entry).map_err(|error| FilesError::Json(error.to_string()))?;
    let len = u32::try_from(body.len()).map_err(|error| FilesError::Json(error.to_string()))?;
    let mut bytes = Vec::with_capacity(body.len().saturating_add(FRAMING));
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend_from_slice(&body);
    bytes.extend_from_slice(&blake3::hash(&body).as_bytes()[..8]);
    Ok(bytes)
}

fn whole(entries: &[RevocationEntry]) -> Result<Vec<u8>, FilesError> {
    let mut bytes = header();
    for entry in entries {
        bytes.extend(frame(entry)?);
    }
    Ok(bytes)
}

/// What stands of one root's revocations of one key: the earliest, and the later one reporting a
/// stronger reason when there is one.
type Standing = (RevocationEntry, Option<RevocationEntry>);

/// The entries a log holds: for each root and key, the earliest revocation, and beside it the
/// later one reporting a stronger reason ([`tilo_user_identity::standing_revocations`]).
#[derive(Default)]
struct Held {
    /// What stands of each root's revocations of each key.
    standing: HashMap<([u8; 32], [u8; 32]), Standing>,
    /// The roots and keys in the order the log first held them.
    order: Vec<([u8; 32], [u8; 32])>,
    /// Frames read, distinct or not.
    frames: usize,
}

impl Held {
    /// What would stand of `entry`'s key once it is held.
    fn with(&self, entry: &RevocationEntry) -> Standing {
        let key = (entry.user_public_key, entry.revoked_device_public_key);
        let held = self
            .standing
            .get(&key)
            .into_iter()
            .flat_map(|(earliest, raised)| std::iter::once(earliest).chain(raised));
        tilo_user_identity::standing_with(entry.clone(), held.cloned())
    }

    /// Whether `entry` changes what is held: a key its root had not revoked, an earlier time,
    /// or a later report of a stronger reason.
    fn takes(&self, entry: &RevocationEntry) -> bool {
        let key = (entry.user_public_key, entry.revoked_device_public_key);
        self.standing.get(&key) != Some(&self.with(entry))
    }

    fn add(&mut self, entry: &RevocationEntry) {
        self.frames = self.frames.saturating_add(1);
        let key = (entry.user_public_key, entry.revoked_device_public_key);
        let standing = self.with(entry);
        if self.standing.insert(key, standing).is_none() {
            self.order.push(key);
        }
    }

    /// The entries that stand, in the order the log first held their keys.
    fn entries(&self) -> Vec<RevocationEntry> {
        self.order
            .iter()
            .filter_map(|key| self.standing.get(key))
            .flat_map(|(earliest, raised)| std::iter::once(earliest).chain(raised))
            .cloned()
            .collect()
    }
}

/// The version a log's header names.
fn stored_version(bytes: &[u8]) -> Result<u32, FilesError> {
    let refused = |reason: &str| FilesError::Json(format!("revocation log: {reason}"));
    let (magic, rest) = bytes
        .split_first_chunk::<8>()
        .ok_or_else(|| refused("no header"))?;
    let (version, _) = rest
        .split_first_chunk::<4>()
        .ok_or_else(|| refused("no version"))?;
    if magic != MAGIC {
        return Err(refused("not a revocation log"));
    }
    Ok(u32::from_le_bytes(*version))
}

/// What a log's `bytes` hold, and the length of their frames that hold
/// together: a frame a crash cut short ends the log.
fn read(bytes: &[u8]) -> Result<(Held, usize), FilesError> {
    let version = stored_version(bytes)?;
    if version != FORMAT.version {
        return Err(FilesError::Json(format!(
            "revocation log: version {version}, not {}",
            FORMAT.version
        )));
    }
    let mut rest = bytes.get(HEADER..).unwrap_or_default();
    let mut held = Held::default();
    let mut valid = HEADER;
    while let Some((len, tail)) = rest.split_first_chunk::<4>() {
        let Some(len) = usize::try_from(u32::from_le_bytes(*len)).ok() else {
            break;
        };
        let Some((body, tail)) = tail.split_at_checked(len) else {
            break;
        };
        let Some((digest, tail)) = tail.split_first_chunk::<8>() else {
            break;
        };
        if digest != &blake3::hash(body).as_bytes()[..8] {
            break;
        }
        let Ok(entry) = postcard::from_bytes::<RevocationEntry>(body) else {
            break;
        };
        // Whole, but not signed by the root it names: nothing a crash leaves, as the digest
        // holds, so it was written by hand into the state directory, which could as well have
        // lost the log. It counts for nothing, and the host opens as it would without it.
        if let Err(error) = tilo_user_identity::verify_revocation_entry(&entry) {
            tracing::error!(%error, "the revocation log holds an entry its root did not sign: it counts for nothing");
        } else {
            held.add(&entry);
        }
        valid = valid.saturating_add(len).saturating_add(FRAMING);
        rest = tail;
    }
    Ok((held, valid))
}

/// The log's bytes, `None` when the state root holds none.
fn log_bytes(state_root: &Path) -> Result<Option<Vec<u8>>, FilesError> {
    let path = state_root.join(REVOCATIONS_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let stored = stored_version(&bytes)?;
    FORMAT
        .bring_up(&path, bytes, stored)
        .map(Some)
        .map_err(|error| FilesError::Json(error.to_string()))
}

/// Load the root-signed revocation entries the server's log holds: for each
/// root and key it revoked, the earliest entry, and the later one reporting a
/// stronger reason beside it.
///
/// # Errors
///
/// Returns an error if the log exists but can't be read, or is not a
/// revocation log of this version.
pub fn load_revocations(state_root: &Path) -> Result<Vec<RevocationEntry>, FilesError> {
    let Some(bytes) = log_bytes(state_root)? else {
        return Ok(Vec::new());
    };
    Ok(read(&bytes)?.0.entries())
}

/// Atomically replace the server's root-signed revocation entries.
///
/// # Errors
///
/// Returns an error if the state root can't be created, an entry can't be
/// encoded, or the atomic write fails.
pub fn save_revocations(state_root: &Path, entries: &[RevocationEntry]) -> Result<(), FilesError> {
    let _writing = WRITING.lock_recover();
    fs::create_dir_all(state_root)?;
    atomic_write(&state_root.join(REVOCATIONS_FILE), &whole(entries)?)?;
    Ok(())
}

/// Add `entries` to the server's revocation log, each unless the log already
/// holds its root's revocation of its device as early and for as strong a
/// reason. How many it added.
/// Each root's entries are its own: another root's entry naming the same key
/// neither replaces nor is replaced by it.
///
/// # Errors
///
/// Returns an error if the log can't be read or written.
pub fn append_revocations(
    state_root: &Path,
    entries: &[RevocationEntry],
) -> Result<usize, FilesError> {
    let _writing = WRITING.lock_recover();
    fs::create_dir_all(state_root)?;
    let path = state_root.join(REVOCATIONS_FILE);
    let (mut held, valid, len) = match log_bytes(state_root)? {
        Some(bytes) => {
            let (held, valid) = read(&bytes)?;
            (held, valid, bytes.len())
        }
        None => (Held::default(), 0, 0),
    };
    let mut appended = Vec::new();
    let mut added = 0_usize;
    for entry in entries {
        if held.takes(entry) {
            appended.extend(frame(entry)?);
            held.add(entry);
            added = added.saturating_add(1);
        }
    }
    if added == 0 {
        return Ok(0);
    }
    let standing = held.entries();
    if len == 0 || held.frames > standing.len().saturating_mul(2) {
        atomic_write(&path, &whole(&standing)?)?;
        return Ok(added);
    }
    let mut file = fs::OpenOptions::new().append(true).open(&path)?;
    if valid < len {
        // A frame a crash cut short: what follows it would never be read.
        file.set_len(u64::try_from(valid).unwrap_or(u64::MAX))?;
    }
    file.write_all(&appended)?;
    file.sync_data()?;
    Ok(added)
}

/// Add `entry` to the server's revocation log unless the log already holds
/// its root's revocation of its device as early. Whether the log changed.
///
/// # Errors
///
/// Returns an error if the log can't be read or written.
pub fn append_revocation(state_root: &Path, entry: &RevocationEntry) -> Result<bool, FilesError> {
    Ok(append_revocations(state_root, std::slice::from_ref(entry))? > 0)
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::SigningKey;
    use tilo_user_identity::{RevocationEntry, RevocationReason, sign_revocation_entry};

    use super::*;

    fn revocation(root: &SigningKey, device: u8, at: u64) -> RevocationEntry {
        let mut entry = RevocationEntry {
            user_public_key: root.verifying_key().to_bytes(),
            revoked_device_public_key: [device; 32],
            revoked_at_ns: at,
            reason: RevocationReason::Lost,
            signature: [0; 64],
        };
        sign_revocation_entry(&mut entry, root).unwrap();
        entry
    }

    /// The log this build writes: one root's revocation of two of its
    /// devices. Kept so a server's log goes on reading the same way; a field
    /// added, removed or reordered changes these bytes.
    const GOLDEN: &str = include_str!("../../golden/server-revocation-log/v2.hex");

    fn golden() -> Vec<u8> {
        hex::decode(GOLDEN.split_whitespace().collect::<String>()).unwrap()
    }

    #[test]
    fn the_log_kept_here_reads_and_writes_as_it_is() {
        let root = SigningKey::from_bytes(&[1; 32]);
        let entries = vec![revocation(&root, 2, 10), revocation(&root, 3, 20)];
        tilo_files::native::migration::assert_golden_bytes(
            FORMAT.name,
            &golden(),
            |bytes| {
                let (held, valid) = read(bytes).unwrap();
                assert_eq!(valid, bytes.len(), "every frame of the kept log is whole");
                assert_eq!(held.entries(), entries);
            },
            || whole(&entries).unwrap(),
        );
    }

    /// An entry appends only what the log does not hold as early, and an
    /// earlier one of the same root and key takes its place.
    #[test]
    fn an_append_keeps_each_roots_earliest_entry() {
        let dir = tempfile::tempdir().unwrap();
        let ada = SigningKey::from_bytes(&[1; 32]);
        let bob = SigningKey::from_bytes(&[2; 32]);
        assert!(append_revocation(dir.path(), &revocation(&ada, 7, 20)).unwrap());
        assert!(!append_revocation(dir.path(), &revocation(&ada, 7, 30)).unwrap());
        assert!(append_revocation(dir.path(), &revocation(&bob, 7, 30)).unwrap());
        assert!(append_revocation(dir.path(), &revocation(&ada, 7, 10)).unwrap());
        assert_eq!(
            load_revocations(dir.path()).unwrap(),
            vec![revocation(&ada, 7, 10), revocation(&bob, 7, 30)]
        );
    }

    /// A later report of a stronger reason is kept beside the earliest entry, across a reread,
    /// and a weaker one after it is not.
    #[test]
    fn an_append_keeps_a_later_stronger_report() {
        let dir = tempfile::tempdir().unwrap();
        let ada = SigningKey::from_bytes(&[1; 32]);
        let reported = |reason: RevocationReason, at: u64| {
            let mut entry = RevocationEntry {
                reason,
                ..revocation(&ada, 7, at)
            };
            sign_revocation_entry(&mut entry, &ada).unwrap();
            entry
        };
        let retired = reported(RevocationReason::Retired, 10);
        let stolen = reported(RevocationReason::Stolen, 50);
        assert!(append_revocation(dir.path(), &retired).unwrap());
        assert!(append_revocation(dir.path(), &stolen).unwrap());
        assert!(!append_revocation(dir.path(), &reported(RevocationReason::Lost, 60)).unwrap());
        assert!(!append_revocation(dir.path(), &retired).unwrap());
        assert_eq!(load_revocations(dir.path()).unwrap(), vec![retired, stolen]);
    }

    /// An entry written into the log by hand, whole but not signed by the root it names, counts
    /// for nothing: not even an earlier time pushes the signed entry's cut-off aside.
    #[test]
    fn an_entry_its_root_did_not_sign_counts_for_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let ada = SigningKey::from_bytes(&[1; 32]);
        let signed = revocation(&ada, 7, 20);
        let forged = RevocationEntry {
            revoked_at_ns: 10,
            ..revocation(&ada, 7, 20)
        };
        save_revocations(dir.path(), &[forged, revocation(&ada, 7, 20)]).unwrap();
        let errors = Errors::default();
        let loaded = tracing::subscriber::with_default(errors.clone(), || {
            load_revocations(dir.path()).unwrap()
        });
        assert_eq!(loaded, vec![signed]);
        assert_eq!(
            errors.0.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "the dropped entry is logged as an error"
        );
    }

    /// Counts the error events logged while it is the subscriber.
    #[derive(Clone, Default)]
    struct Errors(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    impl tracing::Subscriber for Errors {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            if *event.metadata().level() == tracing::Level::ERROR {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// A frame a crash cut short is dropped as the log is read, and the next
    /// append lands after the last whole frame.
    #[test]
    fn a_torn_frame_is_cut_off_before_the_next_append() {
        let dir = tempfile::tempdir().unwrap();
        let root = SigningKey::from_bytes(&[1; 32]);
        append_revocation(dir.path(), &revocation(&root, 1, 10)).unwrap();
        let path = dir.path().join(REVOCATIONS_FILE);
        let whole_len = fs::metadata(&path).unwrap().len();
        let torn = frame(&revocation(&root, 2, 10)).unwrap();
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(&torn[..torn.len() / 2]).unwrap();
        drop(file);
        assert_eq!(
            load_revocations(dir.path()).unwrap(),
            vec![revocation(&root, 1, 10)]
        );
        assert_eq!(
            fs::metadata(&path).unwrap().len(),
            whole_len + u64::try_from(torn.len() / 2).unwrap(),
            "a read leaves the file alone"
        );

        append_revocation(dir.path(), &revocation(&root, 3, 10)).unwrap();
        assert_eq!(
            load_revocations(dir.path()).unwrap(),
            vec![revocation(&root, 1, 10), revocation(&root, 3, 10)]
        );
    }

    /// One more revocation appends one frame: the log grows with what it
    /// holds, not with what it held before.
    #[test]
    fn an_append_writes_one_frame() {
        let dir = tempfile::tempdir().unwrap();
        let root = SigningKey::from_bytes(&[1; 32]);
        let path = dir.path().join(REVOCATIONS_FILE);
        append_revocation(dir.path(), &revocation(&root, 1, 10)).unwrap();
        let before = fs::metadata(&path).unwrap().len();
        let next = revocation(&root, 2, 10);
        append_revocation(dir.path(), &next).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().len(),
            before + u64::try_from(frame(&next).unwrap().len()).unwrap()
        );
    }
}
