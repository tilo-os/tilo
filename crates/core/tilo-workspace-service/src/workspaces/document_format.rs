//! A hosted workspace record: one postcard struct whose field order is the
//! format, its workspace named by its id as a UUID ([`WorkspaceId`]) throughout.
//!
//! The record ([`StoredResource`]) is the workspace file, written whole as the
//! change log's compaction; a change of its join log between two such writes is
//! a record of the log ([`LoggedReceipts::change`]), its join receipts those
//! added since the change before.

use crate::join_log::{
    AdministrationRecord, InvitationEntry, JoinChallengeRecord, JoinCompletionRecord, JoinLog,
    MembershipChallengeRecord,
};
use serde::{Deserialize, Serialize};
use tilo_files::native::migration::Format;
use tilo_server_protocol::WorkspaceId;
use tilo_user_identity::DeviceCert;

use super::{DOCUMENT_VERSION, WorkspaceDocumentEntry};

/// The record's layout. A record another build wrote is refused with the version it names, and
/// left as it is; one of version 5 is brought up ([`without_what_it_sent`]).
pub(super) const FORMAT: Format = Format {
    name: "hosted workspace document",
    version: DOCUMENT_VERSION,
    oldest: 5,
    steps: &[without_what_it_sent],
};

/// Version 5 of the record, which kept the changes the workspace's host published in its own
/// name, and how far it had sent them.
#[derive(Deserialize)]
struct Version5 {
    workspace: String,
    workspace_id: WorkspaceId,
    owner: DeviceCert,
    peer: Vec<super::peer_parts::PeerPart>,
    _generation: u64,
    _outgoing: Vec<(Vec<u8>, bool)>,
    _published: usize,
    collaboration: JoinLog,
    _filed_sends: u64,
    filed_receipts: u64,
}

/// Version 5 brought up to 6: the host's own publication of its members' changes goes, as it
/// went from the host. Each member's change is kept in the workspace's state and its store as its
/// member's device signed it, and a host sends only what its own device wrote.
fn without_what_it_sent(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let stored = read_version_five(&bytes)?;
    drop(bytes);
    postcard::to_stdvec(&stored).map_err(|error| error.to_string())
}

/// Decode the old record for read-only inspection and for the backed-up opening step.
pub(super) fn read_version_five(bytes: &[u8]) -> Result<StoredResource, String> {
    let (_, rest) = postcard::take_from_bytes::<u32>(bytes).map_err(|error| error.to_string())?;
    let kept: Version5 = postcard::from_bytes(rest).map_err(|error| error.to_string())?;
    Ok(StoredResource {
        version: 6,
        workspace: kept.workspace,
        workspace_id: kept.workspace_id,
        owner: kept.owner,
        peer: kept.peer,
        collaboration: kept.collaboration,
        filed_receipts: kept.filed_receipts,
    })
}

/// The record as it is written.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct StoredResource {
    pub(super) version: u32,
    pub(super) workspace: String,
    pub(super) workspace_id: WorkspaceId,
    pub(super) owner: DeviceCert,
    pub(super) peer: Vec<super::peer_parts::PeerPart>,
    pub(super) collaboration: JoinLog,
    /// How many join receipts the file beside the record holds ([`RECEIPTS`]), the first of the
    /// log's, as builds that kept them there wrote: this build writes 0, and reads the receipts
    /// a record names there before those it holds itself.
    pub(super) filed_receipts: u64,
}

/// The extension of the file beside a workspace record in which builds before the change log
/// kept the record's first join receipts: each a frame of its length (four bytes,
/// little-endian) and its postcard bytes, the record naming how many of them are its own.
pub(super) const RECEIPTS: &str = "joins";

impl WorkspaceDocumentEntry {
    /// The record `stored`, kept at `path`, names: the join receipts the file beside it holds
    /// ([`RECEIPTS`]) before those it holds itself.
    ///
    /// # Errors
    /// The file beside it does not hold the receipts the record names there.
    pub(super) fn read(stored: StoredResource, path: &std::path::Path) -> Result<Self, String> {
        let mut collaboration = stored.collaboration;
        if stored.filed_receipts != 0 {
            let mut filed = filed_receipts(path, stored.filed_receipts)?;
            filed.append(&mut collaboration.join_completions);
            collaboration.join_completions = filed;
        }
        Ok(Self {
            version: DOCUMENT_VERSION,
            workspace: stored.workspace,
            workspace_id: stored.workspace_id,
            owner: stored.owner,
            peer: stored.peer,
            collaboration,
        })
    }
}

/// The first `count` join receipts of the file beside the record at `path` ([`RECEIPTS`]):
/// those the record names there. Frames after them were appended for a write of the record
/// that did not happen, and are not the record's.
fn filed_receipts(path: &std::path::Path, count: u64) -> Result<Vec<JoinCompletionRecord>, String> {
    let file = path.with_extension(RECEIPTS);
    let at = |error: &dyn std::fmt::Display| format!("{}: {error}", file.display());
    let count = usize::try_from(count).map_err(|error| at(&error))?;
    let bytes = std::fs::read(&file).map_err(|error| at(&error))?;
    let mut rest = bytes.as_slice();
    let mut receipts = Vec::with_capacity(count);
    while receipts.len() < count {
        let (len, tail) = rest
            .split_first_chunk::<4>()
            .ok_or_else(|| at(&"fewer join receipts than its record names"))?;
        let len = usize::try_from(u32::from_le_bytes(*len)).map_err(|error| at(&error))?;
        let (frame, tail) = tail
            .split_at_checked(len)
            .ok_or_else(|| at(&"a join receipt is cut short"))?;
        receipts.push(postcard::from_bytes(frame).map_err(|error| at(&error))?);
        rest = tail;
    }
    Ok(receipts)
}

/// A change of the record's join log as the change log keeps it: the log whole but its join
/// receipts, of which those from `receipts_from` on.
#[derive(Serialize, Deserialize)]
struct LogChange<L> {
    receipts_from: u64,
    log: L,
}

/// How far the change log holds the record's join receipts: how many, and the last of them.
#[derive(Default)]
pub(super) struct LoggedReceipts {
    count: usize,
    last: Option<JoinCompletionRecord>,
}

impl LoggedReceipts {
    /// The change log, or the workspace file, holds every receipt of `log`.
    pub(super) fn of(log: &JoinLog) -> Self {
        Self {
            count: log.join_completions.len(),
            last: log.join_completions.last().cloned(),
        }
    }

    /// `log` as a change of the record: its receipts since those the change log holds, every
    /// one of them when the list was changed otherwise than added to.
    pub(super) fn change(&mut self, log: &JoinLog) -> Result<Vec<u8>, String> {
        let receipts = &log.join_completions;
        let from =
            if self.count > 0 && receipts.get(self.count.wrapping_sub(1)) == self.last.as_ref() {
                self.count
            } else {
                0
            };
        let change = postcard::to_stdvec(&LogChange {
            receipts_from: from as u64,
            log: LogRef::of(log, from),
        })
        .map_err(|error| error.to_string())?;
        *self = Self::of(log);
        Ok(change)
    }

    /// Forget what the change log was known to hold: a change appended may not have reached it.
    pub(super) fn unsure(&mut self) {
        *self = Self::default();
    }
}

/// Take `change`, a change of the record's join log ([`LoggedReceipts::change`]), into `log`.
pub(super) fn take_change(log: &mut JoinLog, change: &[u8]) -> Result<(), String> {
    let LogChange {
        receipts_from,
        log: mut changed,
    } = postcard::from_bytes::<LogChange<JoinLog>>(change).map_err(|error| error.to_string())?;
    let mut receipts = std::mem::take(&mut log.join_completions);
    let from = usize::try_from(receipts_from)
        .ok()
        .filter(|from| *from <= receipts.len())
        .ok_or("a change of the join log follows receipts the log does not hold")?;
    receipts.truncate(from);
    receipts.append(&mut changed.join_completions);
    changed.join_completions = receipts;
    *log = changed;
    Ok(())
}

/// [`StoredResource`] borrowed from the record held, as it is written.
#[derive(Serialize)]
pub(super) struct StoredDocumentRef<'a> {
    pub(super) version: u32,
    pub(super) workspace: &'a str,
    pub(super) workspace_id: WorkspaceId,
    pub(super) owner: &'a DeviceCert,
    pub(super) peer: &'a [super::peer_parts::PeerPart],
    pub(super) collaboration: LogRef<'a>,
    pub(super) filed_receipts: u64,
}

/// The join log as a written record holds it, borrowed: its receipts from one on. The log's
/// own layout.
#[derive(Serialize)]
pub(super) struct LogRef<'a> {
    pub(super) invitations: &'a [InvitationEntry],
    pub(super) join_challenges: &'a [JoinChallengeRecord],
    pub(super) join_completions: &'a [JoinCompletionRecord],
    pub(super) membership_challenges: &'a [MembershipChallengeRecord],
    pub(super) administration: &'a [AdministrationRecord],
}

impl<'a> LogRef<'a> {
    /// `log`, its receipts from the one at `from` on.
    pub(super) fn of(log: &'a JoinLog, from: usize) -> Self {
        Self {
            invitations: &log.invitations,
            join_challenges: &log.join_challenges,
            join_completions: log.join_completions.get(from..).unwrap_or_default(),
            membership_challenges: &log.membership_challenges,
            administration: &log.administration,
        }
    }
}

/// Why the workspace kept at `path` under the state directory `dir` does not open: its own words,
/// which say what to do with the directory when the state is of a format this build does not read,
/// and the directory they mean.
pub(super) fn unopened(path: &std::path::Path, dir: &std::path::Path, error: &str) -> String {
    format!(
        "{}: record: {error} (the state directory is {})",
        path.display(),
        dir.display()
    )
}

#[cfg(test)]
mod tests;
