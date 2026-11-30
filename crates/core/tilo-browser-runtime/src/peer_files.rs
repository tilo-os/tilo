//! What a page keeps in its profile's store, by name: its peer's files under `peer/<user>/`
//! (its certified record and channel state, and the workspaces it holds with their parts), and
//! the page's own values under `page/`. The files are its database's
//! ([`crate::page_files`]), a [`Backend`] the peer keeps them in.

use std::sync::Arc;

use tilo_peer_state::store::{Backend, Store, StoreError};
use tilo_session_client::PeerFiles;

/// The certificate and server pin (JSON, `{cert, hostCert}`) the saved peer record for
/// `user_hex` is bound to, if any.
///
/// # Errors
///
/// The record does not read, or the pin does not encode.
pub(crate) fn saved_certificate<B: Backend + 'static>(
    backend: &Arc<B>,
    user_hex: &str,
) -> Result<Option<String>, String> {
    let files = PeerFiles::new(
        Arc::clone(backend) as Arc<dyn Backend>,
        format!("state/peer/{}", user_hex.to_ascii_lowercase()),
    );
    let Some(entry) = files.record() else {
        return Ok(None);
    };
    let Some(cert) = entry.cert else {
        return Ok(None);
    };
    let held = tilo_session_client::device::Held {
        cert,
        server_cert: entry.server_cert,
    };
    serde_json::to_string(&held)
        .map(Some)
        .map_err(|error| error.to_string())
}

/// Remove the saved peer record for `user_hex` and the page's kept certificate so
/// a revoked device cannot reuse a stale binding.
///
/// # Errors
///
/// The backend or store refused the deletion.
pub(crate) fn clear_certificate<B: Backend + 'static>(
    backend: &Arc<B>,
    store: &Store,
    user_hex: &str,
) -> Result<(), String> {
    let record = std::path::PathBuf::from(format!(
        "state/peer/{}/record",
        user_hex.to_ascii_lowercase()
    ));
    if let Err(error) = backend.remove(&record)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.to_string());
    }
    keep_value(store, "certificate", None).map_err(|error| error.to_string())
}

/// Where the page keeps its value `name`.
fn page_value(name: &str) -> String {
    format!("page/{name}")
}

/// The page's value `name` in `store`, or `None` when absent.
///
/// # Errors
///
/// The name is refused, or the value does not read.
pub(crate) fn value(store: &Store, name: &str) -> Result<Option<Vec<u8>>, StoreError> {
    store.state(&page_value(name))
}

/// Keep the page's value `name` in `store`, or with `None` let it go.
///
/// # Errors
///
/// The name is refused, or the store refused the write.
pub(crate) fn keep_value(
    store: &Store,
    name: &str,
    bytes: Option<&[u8]>,
) -> Result<(), StoreError> {
    match bytes {
        Some(bytes) => store.keep_state(&page_value(name), bytes),
        None => store.forget_state(&page_value(name)),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "in a test these are the assertion")]

    use super::*;
    use crate::page_files::tests::{Database, now, store};
    use tilo_session_client::PeerEntry;

    fn certificate(device: u8) -> tilo_user_identity::DeviceCert {
        tilo_user_identity::DeviceCert {
            user_public_key: [0xab; 32],
            device_public_key: [device; 32],
            device_label: "page".into(),
            capabilities: tilo_user_identity::DeviceCapabilities::member(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [device; 64],
            issuer: None,
        }
    }

    /// Everything a page's peer keeps is read back by a peer started again over what its store
    /// committed: its record (and the certificate the page asks for by the person's key), its
    /// channel state, and another person's peer keeps its own record.
    #[test]
    fn a_page_peer_reads_back_what_it_kept() {
        let database = Database::default();
        let (backend, _kept) = store(&database);
        let user = [0xab; 32];
        let peer = PeerFiles::with_vault(
            Arc::clone(&backend) as Arc<dyn Backend>,
            format!("state/peer/{}", hex::encode(user)),
            [7; 32],
        );
        assert_eq!(peer.record(), None);
        let record = PeerEntry {
            cert: Some(certificate(1)),
            server_cert: Some(certificate(3)),
        };
        peer.save_record(&record).unwrap();
        peer.save_channels(b"channels").unwrap();
        now(backend.durable()).unwrap();
        drop(peer);

        let (reopened_backend, _) = store(&database);
        let peer = PeerFiles::new(
            Arc::clone(&reopened_backend) as Arc<dyn Backend>,
            format!("state/peer/{}", hex::encode(user)),
        );
        assert_eq!(peer.record(), Some(record.clone()));
        assert_eq!(peer.channels(), Some(b"channels".to_vec()));

        let saved = saved_certificate(&reopened_backend, &hex::encode_upper(user))
            .unwrap()
            .unwrap();
        let held: tilo_session_client::device::Held = serde_json::from_str(&saved).unwrap();
        assert_eq!(Some(held.cert), record.cert);
        assert_eq!(held.server_cert, record.server_cert);
        assert_eq!(
            saved_certificate(&reopened_backend, &hex::encode([0xcd; 32])).unwrap(),
            None
        );
        let other = PeerFiles::new(
            Arc::clone(&reopened_backend) as Arc<dyn Backend>,
            format!("state/peer/{}", hex::encode([0xcd; 32])),
        );
        assert_eq!(
            other.record(),
            None,
            "another person's peer keeps its own record"
        );
    }

    #[test]
    fn page_values_are_kept_and_let_go() {
        let database = Database::default();
        let (backend, kept) = store(&database);
        assert_eq!(value(&kept, "greeting").unwrap(), None);
        keep_value(&kept, "greeting", Some(b"hello")).unwrap();
        keep_value(&kept, "gone", Some(b"soon")).unwrap();
        keep_value(&kept, "gone", None).unwrap();
        assert!(keep_value(&kept, "../outside", Some(b"x")).is_err());
        now(backend.durable()).unwrap();
        let (_, reopened) = store(&database);
        assert_eq!(
            value(&reopened, "greeting").unwrap(),
            Some(b"hello".to_vec())
        );
        assert_eq!(value(&reopened, "gone").unwrap(), None);
    }

    #[test]
    fn clear_certificate_removes_record_and_page_certificate() {
        let database = Database::default();
        let (backend, kept) = store(&database);
        let user = [0xab; 32];
        let peer = PeerFiles::new(
            Arc::clone(&backend) as Arc<dyn Backend>,
            format!("state/peer/{}", hex::encode(user)),
        );
        let record = PeerEntry {
            cert: Some(certificate(1)),
            server_cert: Some(certificate(3)),
        };
        peer.save_record(&record).unwrap();
        keep_value(&kept, "certificate", Some(br#"{"cert":1}"#)).unwrap();
        now(backend.durable()).unwrap();

        clear_certificate(&backend, &kept, &hex::encode_upper(user)).unwrap();
        now(backend.durable()).unwrap();

        let (reopened_backend, reopened_store) = store(&database);
        assert_eq!(
            saved_certificate(&reopened_backend, &hex::encode(user)).unwrap(),
            None
        );
        assert_eq!(value(&reopened_store, "certificate").unwrap(), None);
        // Clearing when already absent is a no-op.
        clear_certificate(&reopened_backend, &reopened_store, &hex::encode(user)).unwrap();
    }
}
