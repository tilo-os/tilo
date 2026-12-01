//! Device revocation helpers for the certified peer: detecting revoked
//! snapshots, normalizing them to `device-revoked`, freezing state, and
//! halting further retries immediately.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use tilo_session_client::{EntryHealth, Link, PeerSnapshot};

fn is_revoked_code(code: Option<&str>) -> bool {
    matches!(code, Some("device-revoked" | "device_revoked"))
}

fn is_revoked_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "authenticated device was revoked",
        "device was revoked",
        "device is revoked",
        "device-revoked",
        "device_revoked",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
}

pub(crate) fn snapshot_is_revoked(snapshot: &PeerSnapshot) -> bool {
    is_revoked_code(snapshot.error_code)
        || snapshot.error.as_deref().is_some_and(is_revoked_text)
        || matches!(
            &snapshot.entry,
            Some(EntryHealth::Refused { code, message, .. })
                if is_revoked_code(Some(code)) || is_revoked_text(message)
        )
        || snapshot
            .health
            .failures
            .iter()
            .any(|failure| is_revoked_code(Some(failure.code)) || is_revoked_text(&failure.message))
}

fn revoked_snapshot_json(mut snapshot: PeerSnapshot) -> String {
    snapshot.phase = "failed";
    snapshot.error_code = Some("device-revoked");
    if snapshot.error.is_none() {
        snapshot.error = Some("This device was removed from your devices.".to_owned());
    }
    serde_json::to_string(&snapshot).unwrap_or_default()
}

/// Latched revocation state for one certified peer: once the server reports
/// this device was revoked, the session handle is closed at once, the
/// normalized `device-revoked` snapshot is frozen, and subsequent reconnect,
/// retry, and refresh calls are rejected.
#[derive(Clone, Default)]
pub(crate) struct RevocationState {
    revoked: Rc<Cell<bool>>,
    revoked_snapshot: Rc<RefCell<Option<String>>>,
}

impl RevocationState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn check_and_freeze(&self, handle: &Link) -> Result<String, Box<PeerSnapshot>> {
        if let Some(frozen) = self.revoked_snapshot.borrow().as_ref() {
            return Ok(frozen.clone());
        }
        let snapshot = handle.snapshot();
        if snapshot_is_revoked(&snapshot) {
            self.revoked.set(true);
            let frozen = revoked_snapshot_json(snapshot);
            *self.revoked_snapshot.borrow_mut() = Some(frozen.clone());
            handle.close();
            return Ok(frozen);
        }
        Err(Box::new(snapshot))
    }

    pub(crate) fn observe(&self, handle: &Link) {
        if !self.revoked.get() {
            let _ = self.check_and_freeze(handle);
        }
    }

    pub(crate) fn snapshot_json(&self, handle: &Link) -> String {
        self.check_and_freeze(handle)
            .unwrap_or_else(|snapshot| serde_json::to_string(&snapshot).unwrap_or_default())
    }

    pub(crate) fn ensure_active(&self) -> Result<(), &'static str> {
        if self.revoked.get() {
            Err("authenticated device was revoked")
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "in a test these are the assertion")]

    use super::*;
    use tilo_session_client::health::{
        AdmissionHealth, Capabilities, Retry, SessionFailure, SessionHealth, TransportHealth,
    };

    fn sample_snapshot() -> PeerSnapshot {
        PeerSnapshot {
            phase: "authenticating",
            device_id: "aa".repeat(32),
            error: None,
            error_code: None,
            outgoing_pending: 0,
            synchronization: "acknowledged",
            health: SessionHealth {
                version: 1,
                generation: "1".into(),
                transport: TransportHealth {
                    phase: "connecting",
                    authenticated: false,
                    last_server_contact_at_ms: None,
                    last_session_peer_contact_at_ms: None,
                    retry: Retry {
                        attempt: 0,
                        next_attempt_at_ms: None,
                        in_flight: false,
                    },
                },
                admission: AdmissionHealth {
                    phase: "waiting",
                    pending_prerequisites: 0,
                },
                records: Vec::new(),
                capabilities: Capabilities {
                    automatic_recovery: true,
                    retry_saving: false,
                    recover_renderer: false,
                    durable_peer_acknowledgement: true,
                },
                failures: Vec::new(),
            },
            entry: None,
        }
    }

    #[test]
    fn detects_revocation_in_code_message_entry_and_failures() {
        let base = sample_snapshot();
        assert!(!snapshot_is_revoked(&base));

        let mut by_code = base.clone();
        by_code.error_code = Some("device_revoked");
        assert!(snapshot_is_revoked(&by_code));

        let mut by_text = base.clone();
        by_text.error = Some("handshake refused: authenticated device was revoked".into());
        assert!(snapshot_is_revoked(&by_text));

        let mut by_entry = base.clone();
        by_entry.entry = Some(EntryHealth::Refused {
            code: "refused",
            message: "Device is revoked".into(),
            retry_after_secs: None,
            entry: None,
        });
        assert!(snapshot_is_revoked(&by_entry));

        let mut by_failure = base;
        by_failure.health.failures.push(SessionFailure {
            id: "1".into(),
            code: "device-revoked",
            scope: "identity",
            surface_id: None,
            asset_id: None,
            severity: "error",
            message: "revoked".into(),
            recovery: Vec::new(),
            occurred_at_ms: 0,
        });
        assert!(snapshot_is_revoked(&by_failure));
    }

    #[test]
    fn normalizes_revoked_snapshot_to_failed_device_revoked() {
        let mut snap = sample_snapshot();
        snap.phase = "admitting";
        snap.error_code = Some("device_revoked");
        let parsed: serde_json::Value = serde_json::from_str(&revoked_snapshot_json(snap)).unwrap();
        assert_eq!(parsed["phase"], "failed");
        assert_eq!(parsed["errorCode"], "device-revoked");
        assert_eq!(
            parsed["error"],
            "This device was removed from your devices."
        );
    }
}
