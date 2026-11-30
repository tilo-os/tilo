//! Linq Partner API v3 integration: iMessage / RCS / SMS bridge for Tilo Assistant.

pub mod bridge;
pub mod client;
pub mod markdown;
pub mod webhook;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

pub use bridge::{
    LinqBridge, OutboundArtifact, OutboundMessage, OutboundQuestion, OutboundQuestionOption,
    PersonBinding, WebhookOutcome,
};
pub use client::{BearerToken, LinqClient, LinqError};

/// Webhook route served under [`tilo_server_protocol::web::API_PREFIX`].
pub const WEBHOOK_ROUTE: &str = "/linq/webhook";

/// One static person <-> phone binding passed via server startup configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticBinding {
    pub person: [u8; 32],
    pub workspace: String,
    pub phone_number: String,
}

/// Server startup configuration for the Linq integration.
#[derive(Clone, Debug)]
pub struct LinqSetup {
    pub api_key_file: PathBuf,
    pub webhook_secret_file: Option<PathBuf>,
    pub from_number: Option<String>,
    pub api_base: Option<String>,
    pub site_origin: Option<String>,
    pub bindings: Vec<StaticBinding>,
}

/// Canonical deep-link target for opening a live Tilo artifact or conversation item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArtifactTarget {
    Record {
        workspace: String,
        app: String,
        record: String,
    },
    View {
        workspace: String,
        message: String,
        conversation: String,
    },
    Item {
        workspace: String,
        item: String,
    },
}

impl ArtifactTarget {
    #[must_use]
    pub fn key(&self) -> String {
        match self {
            Self::Record {
                workspace,
                app,
                record,
            } => format!("record:{workspace}:{app}:{record}"),
            Self::View {
                workspace,
                message,
                conversation,
            } => {
                format!("view:{workspace}:{message}:{conversation}")
            }
            Self::Item { workspace, item } => format!("item:{workspace}:{item}"),
        }
    }

    /// Build the canonical HTTPS Universal Link carrying only opaque identifiers.
    #[must_use]
    pub fn universal_url(&self, site_origin: &str) -> String {
        let base = site_origin.trim().trim_end_matches('/');
        match self {
            Self::Record {
                workspace,
                app,
                record,
            } => format!(
                "{base}/open/v1?w={}&app={}&record={}",
                encode_query(workspace),
                encode_query(app),
                encode_query(record),
            ),
            Self::View {
                workspace,
                message,
                conversation,
            } => format!(
                "{base}/open/v1?w={}&view={}&conv={}",
                encode_query(workspace),
                encode_query(message),
                encode_query(conversation),
            ),
            Self::Item { workspace, item } => {
                format!(
                    "{base}/open/v1?w={}&item={}",
                    encode_query(workspace),
                    encode_query(item)
                )
            }
        }
    }
}

/// Read a secret from a single-line owner-only (`0600`) file without logging its content.
pub(crate) fn read_secret_file(path: &Path) -> Result<String, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.mode() & 0o077 != 0 {
            return Err(format!(
                "{} can be read by others than its owner: give it mode 600",
                path.display()
            ));
        }
    }
    let raw = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let trimmed = raw.trim().to_owned();
    if trimmed.is_empty() {
        return Err(format!("{} is empty", path.display()));
    }
    Ok(trimmed)
}

/// Parse a CLI binding specification `PERSON_HEX:WORKSPACE:E164_PHONE`.
///
/// # Errors
/// Returns a descriptive error when any segment is missing or invalid.
pub fn parse_static_binding(raw: &str) -> Result<StaticBinding, String> {
    let bad = || "binding must be PERSON_HEX:WORKSPACE:E164_PHONE".to_owned();
    let mut parts = raw.splitn(3, ':');
    let person_hex = parts.next().ok_or_else(bad)?;
    let workspace = parts.next().ok_or_else(bad)?.trim();
    let phone = parts.next().ok_or_else(bad)?.trim();
    let person_bytes = hex::decode(person_hex.trim())
        .map_err(|_| "binding person must be 64 hex chars".to_owned())?;
    let person: [u8; 32] = person_bytes
        .try_into()
        .map_err(|_| "binding person must be 64 hex chars".to_owned())?;
    if workspace.is_empty() {
        return Err("binding workspace cannot be empty".to_owned());
    }
    if !is_e164(phone) {
        return Err(format!(
            "binding phone must be E.164 (e.g. +14155551234): {phone}"
        ));
    }
    Ok(StaticBinding {
        person,
        workspace: workspace.to_owned(),
        phone_number: phone.to_owned(),
    })
}

/// Validate a phone number in E.164 format (`+` followed by 7-15 ASCII digits).
#[must_use]
pub fn is_e164(phone: &str) -> bool {
    phone
        .strip_prefix('+')
        .is_some_and(|d| (7..=15).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()))
}

pub(crate) fn encode_query(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}
