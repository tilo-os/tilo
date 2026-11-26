//! What devices and servers send each other. The same messages serve a phone talking to a
//! server, a server following another, and two laptops on one network.

use serde::{Deserialize, Serialize};

use crate::batch::{Batch, EpochCertificate, Head};
use crate::entry::Entry;
use crate::id::{DeviceKey, Hash, LogId, Position, ResourceId, Signature};
use crate::log::{Covers, Keeps};
use crate::state::Resource;
use crate::value::BlobRef;

/// Which resources of a log a `Fetch` asks for.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Want {
    Ids(Vec<ResourceId>),
    /// A parent and its children in `field`, from the `skip`-th, at most `limit`.
    Children {
        parent: ResourceId,
        field: String,
        skip: u32,
        limit: u32,
    },
    All,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Message {
    /// Entries for their log's origin.
    Submit {
        entries: Vec<Entry>,
    },
    Accepted {
        log: LogId,
        entries: Vec<(Hash, Position)>,
    },
    Refused {
        log: LogId,
        entry: Hash,
        reason: String,
    },
    /// This server is not the log's origin; that one is.
    Redirect {
        log: LogId,
        origin: DeviceKey,
        entries: Vec<Entry>,
    },
    /// Send this log's batches from `from` on, as they come. `keeps` says which entry
    /// bodies to send.
    /// Follows a log from `from`. `stamps_from` is where the follower's copy of the
    /// workspace's grants begins: a batch stamped before it cannot be checked there, so the
    /// answer covers that stretch as resources instead.
    Follow {
        log: LogId,
        from: Position,
        keeps: Keeps,
        stamps_from: Position,
    },
    Unfollow {
        log: LogId,
    },
    Fetch {
        log: LogId,
        want: Want,
    },
    /// Batches with the entries the follower gets (`None` for the ones it does not).
    Batches {
        log: LogId,
        batches: Vec<(Batch, Vec<Option<Entry>>)>,
    },
    /// Resources at a head, signed by the server that answers, with which of them it holds.
    State {
        log: LogId,
        head: Head,
        resources: Vec<Resource>,
        covers: Covers,
        server: DeviceKey,
        signature: Signature,
    },
    Epoch {
        cert: EpochCertificate,
    },
    History {
        log: LogId,
        from: Position,
        to: Position,
    },
    HistoryAnswer {
        log: LogId,
        batches: Vec<(Batch, Vec<Entry>)>,
    },
    /// The logs this device follows that moved since `since`.
    Feed {
        since: u64,
    },
    FeedAnswer {
        cursor: u64,
        logs: Vec<(LogId, Position)>,
    },
    /// Asks for ranges of a blob, as range boundaries in 1 KiB chunks.
    BlobGet {
        blob: BlobRef,
        ranges: Vec<u64>,
    },
    /// Ranges of a blob with the hashes that prove them.
    BlobData {
        blob: BlobRef,
        ranges: Vec<u64>,
        encoded: Vec<u8>,
    },
    /// The answering device does not hold these ranges.
    BlobMissing {
        blob: BlobRef,
        ranges: Vec<u64>,
    },
}

impl Message {
    pub fn bytes(&self) -> Vec<u8> {
        postcard::to_allocvec(self).unwrap_or_default()
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        postcard::from_bytes(bytes).ok()
    }

    pub fn log(&self) -> Option<LogId> {
        match self {
            Self::Submit { entries } => entries.first().map(|e| e.envelope.log),
            Self::Accepted { log, .. }
            | Self::Refused { log, .. }
            | Self::Redirect { log, .. }
            | Self::Follow { log, .. }
            | Self::Unfollow { log }
            | Self::Fetch { log, .. }
            | Self::Batches { log, .. }
            | Self::State { log, .. }
            | Self::History { log, .. }
            | Self::HistoryAnswer { log, .. } => Some(*log),
            Self::Epoch { cert } => Some(cert.log),
            Self::Feed { .. }
            | Self::FeedAnswer { .. }
            | Self::BlobGet { .. }
            | Self::BlobData { .. }
            | Self::BlobMissing { .. } => None,
        }
    }
}

/// The hash a `State` answer's signature covers.
pub fn resources_hash(resources: &[Resource]) -> Hash {
    Hash::of(
        "tilo resource-log state resources",
        &postcard::to_allocvec(resources).unwrap_or_default(),
    )
}
