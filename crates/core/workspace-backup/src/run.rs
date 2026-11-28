//! What one run keeps: the snapshot a device hands it, and the manifest it leaves.

use std::fmt;
use std::io::Read;

use fs_content::ChunkRef;
use serde::{Deserialize, Serialize};

/// What a run is asked to keep of one workspace, as the device that holds it reads it.
pub struct Snapshot {
    /// The plan the run is of.
    pub plan: String,
    /// The workspace, by its id, and the name it went by.
    pub workspace: String,
    pub workspace_name: String,
    /// A name a person gave the run; empty for a scheduled one.
    pub label: String,
    /// Whether retention keeps it until a person removes it.
    pub keep: bool,
    /// Whether a person asked for it, rather than the schedule.
    pub by_hand: bool,
    /// When the workspace was read, ms since the epoch.
    pub at_ms: i64,
    /// Every item it keeps.
    pub items: Vec<Item>,
    /// The files a person sees in the workspace's folder, to browse the run by.
    pub files: Vec<Listed>,
}

/// One item of a snapshot: what it is, its size, and how to read it.
pub struct Item {
    pub what: What,
    pub size: u64,
    pub open: Box<dyn FnOnce() -> std::io::Result<Box<dyn Read + Send>> + Send>,
}

impl Item {
    /// An item whose bytes are in memory already.
    #[must_use]
    pub fn bytes(what: What, bytes: Vec<u8>) -> Self {
        Self {
            what,
            size: bytes.len() as u64,
            open: Box::new(move || Ok(Box::new(std::io::Cursor::new(bytes)))),
        }
    }
}

/// What an item of a run is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum What {
    /// A record of the workspace: its content document, saved with its whole history (empty for
    /// a record that has none), and its row, at the heads both were read at.
    Document {
        app: String,
        kind: String,
        record: String,
        /// The name it went by, when it holds one: what a person browsing the run reads.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        title: String,
        heads: Vec<String>,
        /// Its row as the workspace's store holds it, as JSON: its reader set, parent, place and
        /// fields. Empty for a document that is no store row.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        row: String,
    },
    /// A piece of content the workspace's documents name, by its address, as stored.
    Content { app: String, hash: String },
    /// One of the workspace's membership and governance records.
    Governance { name: String },
}

impl fmt::Display for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document { app, record, .. } => write!(f, "the record {record} of {app}"),
            Self::Content { hash, .. } => {
                write!(f, "the content {}", hash.get(..12).unwrap_or(hash))
            }
            Self::Governance { name } => write!(f, "the workspace's {name}"),
        }
    }
}

/// One item as a run keeps it: what it is and the chunks it is made of, in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(flatten)]
    pub what: What,
    pub size: u64,
    #[serde(with = "chunks")]
    pub chunks: Vec<ChunkRef>,
}

/// A file in the workspace's folder when the run was made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    /// Its path in the folder, `/` between its parts.
    pub path: String,
    pub size: u64,
    pub folder: bool,
    /// The content it held, by its address; empty for a folder.
    pub content: String,
}

/// How much a run kept and how much of it was new.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Totals {
    pub documents: u64,
    pub files: u64,
    pub bytes: u64,
    pub chunks: u64,
    /// What this run sent: chunks the place did not hold yet.
    pub sent_bytes: u64,
    pub sent_chunks: u64,
}

/// The manifest a finished run leaves: what it is of and when, who ran it, what it holds in sum,
/// and where its full listing ([`RunBody`]) is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSummary {
    pub format: u32,
    /// The run, by an id unique in its backup.
    pub run: String,
    pub plan: String,
    pub workspace: String,
    pub workspace_name: String,
    pub label: String,
    pub keep: bool,
    pub by_hand: bool,
    pub at_ms: i64,
    pub finished_ms: i64,
    /// The device that ran it and signed this (hex).
    pub device: String,
    pub totals: Totals,
    /// The chunks its [`RunBody`] is made of.
    #[serde(with = "chunks")]
    pub body: Vec<ChunkRef>,
}

/// Everything a run keeps, item by item.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunBody {
    pub entries: Vec<Entry>,
    pub files: Vec<Listed>,
}

/// A run as the backup holds it: the name it is stored under, and its signed summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub name: String,
    pub summary: RunSummary,
}

/// What a run's object holds before it is sealed: its summary as written, and the signature of
/// the device that wrote it over that text.
#[derive(Serialize, Deserialize)]
pub(crate) struct Signed {
    pub summary: String,
    pub device: String,
    pub signature: String,
}

/// What a device signs for a run: the summary's text, under a context of its own.
pub(crate) fn signed_bytes(summary: &str) -> Vec<u8> {
    [
        b"tilo workspace backup run v1\0".as_slice(),
        summary.as_bytes(),
    ]
    .concat()
}

/// Chunk lists as `hash:len` text, compact and readable.
mod chunks {
    use fs_content::ChunkRef;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(chunks: &[ChunkRef], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(
            chunks
                .iter()
                .map(|chunk| format!("{}:{}", hex::encode(chunk.hash), chunk.len)),
        )
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<ChunkRef>, D::Error> {
        let texts = Vec::<String>::deserialize(d)?;
        texts
            .iter()
            .map(|text| {
                let (hash, len) = text
                    .split_once(':')
                    .ok_or_else(|| serde::de::Error::custom("a chunk is hash:len"))?;
                let mut bytes = [0_u8; 32];
                hex::decode_to_slice(hash, &mut bytes).map_err(serde::de::Error::custom)?;
                Ok(ChunkRef {
                    hash: bytes,
                    len: len.parse().map_err(serde::de::Error::custom)?,
                })
            })
            .collect()
    }
}
