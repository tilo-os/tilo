//! The original launch binding of an admitted channel: who the connection acts as, and the exact
//! route it opened. Inert recovery provenance, never an application's claimed invoker or
//! authority to execute or publish.

use serde::{Deserialize, Serialize};

/// What the host says an admitted channel is, as its record names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionSnapshot {
    pub root: [u8; 32],
    pub device: [u8; 32],
    pub agent: Option<String>,
    pub app_id: String,
    /// This workspace's id.
    pub workspace: String,
    pub document: String,
}

impl ConnectionSnapshot {
    #[must_use]
    pub fn valid(&self) -> bool {
        self.root != [0; 32]
            && self.device != [0; 32]
            && [&self.app_id, &self.workspace]
                .into_iter()
                .all(|s| !s.is_empty() && valid_snapshot_text(s))
            && valid_snapshot_text(&self.document)
            && self
                .agent
                .as_ref()
                .is_none_or(|s| !s.is_empty() && valid_snapshot_text(s))
    }
}

fn valid_snapshot_text(text: &str) -> bool {
    text.len() <= 4096 && !text.chars().any(char::is_control)
}

/// What an app asks about the connection it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionRequest {
    /// The original authenticated actor and the exact channel route.
    Snapshot,
}

/// What the host answers about the connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionReply {
    Snapshot(ConnectionSnapshot),
}

impl ConnectionRequest {
    /// Encode a request for the wire.
    ///
    /// # Errors
    /// The request does not encode.
    pub fn encode(&self) -> Result<Vec<u8>, &'static str> {
        postcard::to_stdvec(self).map_err(|_| "connection request encoding")
    }

    /// Decode exactly one request.
    ///
    /// # Errors
    /// `bytes` is no request.
    pub fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        postcard::from_bytes(bytes).map_err(|_| "connection request encoding")
    }
}

impl ConnectionReply {
    /// Encode an answer for the wire.
    ///
    /// # Errors
    /// The answer does not encode.
    pub fn encode(&self) -> Result<Vec<u8>, &'static str> {
        postcard::to_stdvec(self).map_err(|_| "connection reply encoding")
    }

    /// Decode exactly one answer.
    ///
    /// # Errors
    /// `bytes` is no answer.
    pub fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        postcard::from_bytes(bytes).map_err(|_| "connection reply encoding")
    }
}
