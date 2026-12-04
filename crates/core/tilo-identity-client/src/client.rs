//! The workspace identity service's client, over any connected stream.

use std::io::{self, ErrorKind, Read, Write};
use std::sync::Mutex;

use wire_frame::FrameError;

use crate::{NotAvailable, wire};

const CLOSED: &str = "the identity service closed the connection before it answered";

trait BrokerIo: Read + Write + Send {}
impl<T: Read + Write + Send> BrokerIo for T {}

/// Public identity metadata and a live capability to ask the host for
/// signatures. It owns no private key and has no app-local key store; a
/// successful metadata exchange authenticates neither the peer nor its
/// certificate, which host handoff and route admission still decide. `Debug`
/// never prints the stream or the certificate.
pub struct BrokerSigningIdentity {
    metadata: crate::IdentityMetadata,
    signing_public_key: [u8; 32],
    /// The host's certificate for this device, opaque here: receiving it
    /// authenticates nothing.
    device_certificate: Option<Vec<u8>>,
    stream: Mutex<Box<dyn BrokerIo>>,
}

impl std::fmt::Debug for BrokerSigningIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrokerSigningIdentity")
            .finish_non_exhaustive()
    }
}

impl BrokerSigningIdentity {
    /// Exchange metadata over a caller-owned, connected stream: a Unix socket or
    /// a synchronous Windows pipe or file adapter, with blocking `Read`/`Write`
    /// and any I/O deadline set by the caller. Call it on the SDK signing worker,
    /// not the UI thread.
    pub fn from_connected_io<S>(mut stream: S) -> Result<Self, NotAvailable>
    where
        S: Read + Write + Send + 'static,
    {
        // A service that refuses from the handshake alone writes its answer and
        // closes before the request arrives: that answer is still there to read.
        let reply = match write_frame(&mut stream, &wire::Request::Metadata) {
            Err(NotAvailable::ConnectionFailed(error)) if error.kind() == ErrorKind::BrokenPipe => {
                read_frame(&mut stream)
                    .map_err(|_| io::Error::new(ErrorKind::BrokenPipe, CLOSED).into())
            }
            written => written.and_then(|()| read_frame(&mut stream)),
        }?;
        let answer = metadata_from_reply(reply)?;
        Ok(Self {
            metadata: answer.metadata,
            signing_public_key: answer.signing_public_key,
            device_certificate: answer.device_certificate,
            stream: Mutex::new(Box::new(stream)),
        })
    }

    /// Who the person is, as the host reports them.
    pub fn metadata(&self) -> &crate::IdentityMetadata {
        &self.metadata
    }

    /// The key the host signs with for this device.
    pub fn signing_public_key(&self) -> [u8; 32] {
        self.signing_public_key
    }

    /// Opaque certificate bytes; receiving them does not validate the chain.
    pub fn device_certificate(&self) -> Option<&[u8]> {
        self.device_certificate.as_deref()
    }

    pub fn sign_collaboration_join(&self, workspace_id: &str) -> Result<[u8; 64], NotAvailable> {
        self.signature(&wire::Request::CollaborationJoin {
            workspace_id: workspace_id.to_owned(),
        })
    }

    /// Ask the host to sign a typed operation, keeping every route field. The host
    /// validates the envelope and the live role; this client cannot grant it.
    pub fn sign_collaboration_op(
        &self,
        workspace_id: &str,
        app_id: &str,
        document_id: &str,
        unsigned_op: &[u8],
    ) -> Result<[u8; 64], NotAvailable> {
        self.signature(&wire::Request::CollaborationOp {
            workspace_id: workspace_id.to_owned(),
            app_id: app_id.to_owned(),
            document_id: document_id.to_owned(),
            unsigned_op: unsigned_op.to_vec(),
        })
    }

    /// The content keys of one document route. The host checks the route against
    /// the connection's launch binding and the caller's live role, and never hands
    /// out the keys of another app or workspace.
    pub fn group_keys(
        &self,
        workspace_id: &str,
        app_id: &str,
        document_id: &str,
        known_generation: u64,
    ) -> Result<wire::ChannelKeysReply, NotAvailable> {
        channel_keys_reply(self.exchange(&wire::Request::GroupKeys {
            workspace_id: workspace_id.to_owned(),
            app_id: app_id.to_owned(),
            document_id: document_id.to_owned(),
            known_generation,
        })?)
    }

    fn signature(&self, request: &wire::Request) -> Result<[u8; 64], NotAvailable> {
        signature_reply(self.exchange(request)?)
    }

    fn exchange(&self, request: &wire::Request) -> Result<wire::Response, NotAvailable> {
        let mut stream = self.stream.lock().map_err(|_| {
            NotAvailable::ConnectionFailed(io::Error::other("identity broker lock poisoned"))
        })?;
        write_frame(&mut **stream, request)?;
        read_frame(&mut **stream)
    }
}

/// The person's public metadata and the device material the host reports,
/// from one [`wire::Response::Metadata`] answer.
struct HostMetadata {
    metadata: crate::IdentityMetadata,
    signing_public_key: [u8; 32],
    device_certificate: Option<Vec<u8>>,
}

fn metadata_from_reply(response: wire::Response) -> Result<HostMetadata, NotAvailable> {
    match response {
        wire::Response::Metadata {
            display_name,
            avatar_color,
            group_public_key,
            signing_public_key,
            device_certificate,
            single_device,
            photo,
        } => Ok(HostMetadata {
            metadata: crate::IdentityMetadata {
                profile_photo: photo,
                display_name,
                avatar_color,
                group_public_key,
                single_device,
                // A record read over the broker is read on this device: the
                // host certifies the key it signs with.
                device_public_key: device_certificate.is_some().then_some(signing_public_key),
            },
            signing_public_key,
            device_certificate,
        }),
        wire::Response::Denied(reason) | wire::Response::Error(reason) => {
            Err(permission_denied(reason))
        }
        wire::Response::Signature(_) | wire::Response::GroupKeys { .. } => Err(invalid_data(
            "identity broker returned an invalid metadata response",
        )),
    }
}

pub(super) fn channel_keys_reply(
    response: wire::Response,
) -> Result<wire::ChannelKeysReply, NotAvailable> {
    match response {
        wire::Response::GroupKeys {
            access,
            generation,
            keys,
        } => Ok(wire::ChannelKeysReply {
            access,
            generation,
            keys: (!keys.is_empty()).then_some(keys),
        }),
        wire::Response::Denied(reason) => Err(permission_denied(reason)),
        wire::Response::Error(reason) => {
            Err(NotAvailable::ConnectionFailed(io::Error::other(reason)))
        }
        _ => Err(invalid_data(
            "identity broker returned an invalid channel-keys response",
        )),
    }
}

pub(super) fn signature_reply(response: wire::Response) -> Result<[u8; 64], NotAvailable> {
    match response {
        wire::Response::Signature(bytes) => <[u8; 64]>::try_from(bytes.as_slice())
            .map_err(|_| invalid_data("identity broker returned an invalid signature response")),
        wire::Response::Denied(reason) => Err(permission_denied(reason)),
        wire::Response::Error(reason) => {
            Err(NotAvailable::ConnectionFailed(io::Error::other(reason)))
        }
        _ => Err(invalid_data(
            "identity broker returned an invalid signature response",
        )),
    }
}

pub(super) fn write_frame<T: serde::Serialize>(
    stream: &mut (impl Read + Write + ?Sized),
    value: &T,
) -> Result<(), NotAvailable> {
    wire::FRAMING
        .write_value(stream, value)
        .map_err(connection_failed)?;
    stream.flush()?;
    Ok(())
}

pub(super) fn read_frame<T: serde::de::DeserializeOwned>(
    stream: &mut (impl Read + Write + ?Sized),
) -> Result<T, NotAvailable> {
    wire::FRAMING
        .read_value(stream)
        .map_err(connection_failed)?
        .ok_or_else(|| connection_failed(FrameError::Closed))
}

pub(super) fn connection_failed(error: FrameError) -> NotAvailable {
    NotAvailable::ConnectionFailed(error.into())
}

pub(super) fn permission_denied(reason: String) -> NotAvailable {
    NotAvailable::ConnectionFailed(io::Error::new(io::ErrorKind::PermissionDenied, reason))
}

pub(super) fn invalid_data(message: &'static str) -> NotAvailable {
    NotAvailable::ConnectionFailed(io::Error::new(io::ErrorKind::InvalidData, message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::Arc;

    /// Not a Unix socket: it exercises the public constructor with the short
    /// reads and writes a synchronous Windows pipe adapter gives.
    struct FragmentedIo {
        input: Cursor<Vec<u8>>,
        output: Arc<Mutex<Vec<u8>>>,
    }

    impl Read for FragmentedIo {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            let count = bytes.len().min(3);
            self.input.read(&mut bytes[..count])
        }
    }

    impl Write for FragmentedIo {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let count = bytes.len().min(2);
            self.output
                .lock()
                .expect("output")
                .extend_from_slice(&bytes[..count]);
            Ok(count)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn metadata() -> wire::Response {
        wire::Response::Metadata {
            display_name: "Fixture".into(),
            avatar_color: [1, 2, 3],
            group_public_key: [4; 32],
            signing_public_key: [5; 32],
            device_certificate: Some(b"opaque fixture certificate".to_vec()),
            single_device: true,
            photo: None,
        }
    }

    fn channel(responses: &[wire::Response]) -> (FragmentedIo, Arc<Mutex<Vec<u8>>>) {
        let mut input = Cursor::new(Vec::new());
        for response in responses {
            write_frame(&mut input, response).expect("fixture frame");
        }
        let output = Arc::new(Mutex::new(Vec::new()));
        (
            FragmentedIo {
                input: Cursor::new(input.into_inner()),
                output: output.clone(),
            },
            output,
        )
    }

    fn error_kind<T>(result: Result<T, NotAvailable>) -> io::ErrorKind {
        match result {
            Err(NotAvailable::ConnectionFailed(error)) => error.kind(),
            _ => panic!("expected connection failure"),
        }
    }

    #[test]
    fn a_refusal_reads_as_the_service_wrote_it() {
        let refused = "no identity selected for this workspace";
        let (stream, _) = channel(&[wire::Response::Denied(refused.to_owned())]);
        let error = BrokerSigningIdentity::from_connected_io(stream).expect_err("refused");
        assert_eq!(
            error.to_string(),
            format!("service connection failed: {refused}"),
            "the message reads as it did"
        );
        assert_eq!(
            error_kind::<()>(Err(error)),
            io::ErrorKind::PermissionDenied
        );

        let (stream, _) = channel(&[wire::Response::Error("registry unreadable".into())]);
        let error = BrokerSigningIdentity::from_connected_io(stream).expect_err("failed");
        assert_eq!(
            error.to_string(),
            "service connection failed: registry unreadable"
        );
    }

    /// The far end of a real socket pair, as a service that writes `answer`, if
    /// any, and closes before the app has sent its request.
    #[cfg(unix)]
    fn closed_after(answer: Option<wire::Response>) -> std::os::unix::net::UnixStream {
        let (app, mut service) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        let (closed, waited) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Some(answer) = answer {
                write_frame(&mut service, &answer).expect("answer");
            }
            drop(service);
            closed.send(()).expect("closed");
        });
        waited.recv().expect("the service closed");
        app
    }

    #[cfg(unix)]
    #[test]
    fn a_refusal_written_before_the_close_is_read_not_the_write_error() {
        for (answer, words) in [
            (
                wire::Response::Denied("no identity selected for this workspace".into()),
                "no identity selected for this workspace",
            ),
            (
                wire::Response::Error("registry unreadable".into()),
                "registry unreadable",
            ),
        ] {
            let error = BrokerSigningIdentity::from_connected_io(closed_after(Some(answer)))
                .expect_err("refused");
            assert_eq!(
                error.to_string(),
                format!("service connection failed: {words}")
            );
            assert_eq!(
                error_kind::<()>(Err(error)),
                io::ErrorKind::PermissionDenied
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_service_that_closes_with_no_answer_is_said_so() {
        let error =
            BrokerSigningIdentity::from_connected_io(closed_after(None)).expect_err("closed");
        assert_eq!(
            error.to_string(),
            "service connection failed: the identity service closed the connection before it answered"
        );
        assert_eq!(error_kind::<()>(Err(error)), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn channel_keys_carry_the_route_and_report_every_access_state() {
        let (stream, output) = channel(&[
            metadata(),
            wire::Response::GroupKeys {
                access: wire::KeyAccess::Ready,
                generation: 4,
                keys: vec![1, 2, 3],
            },
            wire::Response::GroupKeys {
                access: wire::KeyAccess::Ready,
                generation: 4,
                keys: Vec::new(),
            },
            wire::Response::GroupKeys {
                access: wire::KeyAccess::Waiting,
                generation: 5,
                keys: Vec::new(),
            },
            wire::Response::Denied("not a member".into()),
            wire::Response::Signature(vec![1; 64]),
        ]);
        let identity = BrokerSigningIdentity::from_connected_io(stream).expect("metadata");
        let ready = identity
            .group_keys("workspace", "so.tilo.notes", "record", 0)
            .unwrap();
        assert_eq!(ready.access, wire::KeyAccess::Ready);
        assert_eq!(ready.keys.as_deref(), Some([1, 2, 3].as_slice()));
        let unchanged = identity
            .group_keys("workspace", "so.tilo.notes", "record", 4)
            .unwrap();
        assert_eq!(unchanged.keys, None);
        let waiting = identity
            .group_keys("workspace", "so.tilo.notes", "record", 4)
            .unwrap();
        assert_eq!(waiting.access, wire::KeyAccess::Waiting);
        assert_eq!(
            error_kind(identity.group_keys("workspace", "so.tilo.notes", "record", 5)),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            error_kind(identity.group_keys("workspace", "so.tilo.notes", "record", 5)),
            io::ErrorKind::InvalidData
        );
        let captured = output.lock().expect("output").clone();
        let mut requests = Cursor::new(captured);
        let _ = read_frame::<wire::Request>(&mut requests).expect("metadata request");
        match read_frame::<wire::Request>(&mut requests).expect("keys request") {
            wire::Request::GroupKeys {
                workspace_id,
                app_id,
                document_id,
                known_generation,
            } => {
                assert_eq!(
                    (
                        workspace_id.as_str(),
                        app_id.as_str(),
                        document_id.as_str(),
                        known_generation
                    ),
                    ("workspace", "so.tilo.notes", "record", 0)
                );
            }
            _ => panic!("wrong channel-keys request"),
        }
    }

    tilo_test_env::scenario! {
        fn the_client_preserves_routes_and_maps_every_broker_error;

        phase connected_io_metadata_and_signatures_preserve_all_route_fields;
        {
            let (stream, output) = channel(&[
                metadata(),
                wire::Response::Signature(vec![12; 64]),
                wire::Response::Signature(vec![13; 64]),
            ]);
            let identity = BrokerSigningIdentity::from_connected_io(stream).expect("metadata");
            assert_eq!(identity.metadata().display_name, "Fixture");
            assert_eq!(identity.metadata().avatar_color, [1, 2, 3]);
            assert_eq!(identity.metadata().group_public_key, [4; 32]);
            assert_eq!(identity.signing_public_key(), [5; 32]);
            assert_eq!(
                identity.metadata().device_public_key,
                Some([5; 32]),
                "a certified device key names this device"
            );
            assert_eq!(
                identity.device_certificate(),
                Some(b"opaque fixture certificate".as_slice())
            );
            assert!(identity.metadata().single_device);
            assert_eq!(
                identity.sign_collaboration_join("workspace").expect("join"),
                [12; 64]
            );
            assert_eq!(
                identity
                    .sign_collaboration_op("workspace", "so.tilo.notes", "record", b"op")
                    .expect("op"),
                [13; 64]
            );
            let captured = output.lock().expect("output").clone();
            let mut requests = Cursor::new(captured);
            assert!(matches!(
                read_frame::<wire::Request>(&mut requests).expect("metadata request"),
                wire::Request::Metadata
            ));
            match read_frame::<wire::Request>(&mut requests).expect("join request") {
                wire::Request::CollaborationJoin { workspace_id } => {
                    assert_eq!(workspace_id, "workspace");
                }
                _ => panic!("wrong join request"),
            }
            match read_frame::<wire::Request>(&mut requests).expect("operation request") {
                wire::Request::CollaborationOp {
                    workspace_id,
                    app_id,
                    document_id,
                    unsigned_op,
                } => {
                    assert_eq!(workspace_id, "workspace");
                    assert_eq!(app_id, "so.tilo.notes");
                    assert_eq!(document_id, "record");
                    assert_eq!(unsigned_op, b"op");
                }
                _ => panic!("wrong operation request"),
            }
            assert_eq!(requests.position(), requests.get_ref().len() as u64);
            assert!(!format!("{identity:?}").contains("opaque fixture certificate"));
        }

        phase metadata_errors_keep_existing_permission_denied_mapping;
        {
            for response in [
                wire::Response::Denied("denied".into()),
                wire::Response::Error("error".into()),
            ] {
                let (stream, _) = channel(&[response]);
                assert_eq!(
                    error_kind(BrokerSigningIdentity::from_connected_io(stream)),
                    io::ErrorKind::PermissionDenied
                );
            }
            let (stream, _) = channel(&[wire::Response::Signature(vec![0; 64])]);
            assert_eq!(
                error_kind(BrokerSigningIdentity::from_connected_io(stream)),
                io::ErrorKind::InvalidData
            );
        }

        phase signing_errors_remain_distinct_and_never_fall_back_to_local_keys;
        {
            for (response, expected) in [
                (
                    wire::Response::Denied("role revoked".into()),
                    io::ErrorKind::PermissionDenied,
                ),
                (
                    wire::Response::Error("host unavailable".into()),
                    io::ErrorKind::Other,
                ),
                (
                    wire::Response::Signature(vec![1; 63]),
                    io::ErrorKind::InvalidData,
                ),
                (
                    wire::Response::Signature(vec![1; 65]),
                    io::ErrorKind::InvalidData,
                ),
                (metadata(), io::ErrorKind::InvalidData),
            ] {
                let (stream, _) = channel(&[metadata(), response]);
                let identity = BrokerSigningIdentity::from_connected_io(stream).expect("metadata");
                assert_eq!(
                    error_kind(identity.sign_collaboration_join("workspace")),
                    expected
                );
            }
        }

        phase peer_close_is_an_error_at_bootstrap_and_after_metadata;
        {
            let (stream, _) = channel(&[]);
            assert_eq!(
                error_kind(BrokerSigningIdentity::from_connected_io(stream)),
                io::ErrorKind::UnexpectedEof
            );
            let (stream, _) = channel(&[metadata()]);
            let identity = BrokerSigningIdentity::from_connected_io(stream).expect("metadata");
            assert_eq!(
                error_kind(identity.sign_collaboration_join("workspace")),
                io::ErrorKind::UnexpectedEof
            );
        }
    }

    tilo_test_env::scenario! {
        fn the_wire_is_pinned_bounded_and_fails_closed;

        phase wire_bytes_are_pinned;
        // The identity service's bytes: a little-endian `u32` length, then
        // postcard. The service and every packaged app must agree.
        {
            let mut output = Cursor::new(Vec::new());
            write_frame(
                &mut output,
                &wire::Request::CollaborationJoin {
                    workspace_id: "a".into(),
                },
            )
            .unwrap();
            assert_eq!(output.into_inner(), [3, 0, 0, 0, 1, 1, b'a']);
            let mut input = Cursor::new(vec![4, 0, 0, 0, 2, 2, b'n', b'o']);
            assert!(matches!(
                read_frame::<wire::Response>(&mut input).unwrap(),
                wire::Response::Denied(reason) if reason == "no"
            ));
        }

        phase join_signing_domain_is_the_canonical_digest;
        {
            let digest = crate::collaboration_join_digest("workspace").unwrap();
            assert_eq!(digest.len(), 32);
            assert_ne!(
                digest,
                wire_frame::canonical::signing_digest(
                    b"tilo-collaboration-join-v2\0",
                    &"other"
                )
                .unwrap()
            );
        }

        phase oversized_frame_is_rejected_before_reading_its_body;
        {
            let len = u32::try_from(wire::FRAMING.max_len() + 1).expect("length");
            let mut bytes = Cursor::new(len.to_le_bytes().to_vec());
            assert_eq!(
                error_kind(read_frame::<wire::Response>(&mut bytes)),
                io::ErrorKind::InvalidData
            );
            assert_eq!(bytes.position(), 4);
        }

        phase malformed_and_truncated_frames_preserve_error_kinds;
        {
            let mut malformed = Cursor::new(vec![1, 0, 0, 0, 255]);
            assert_eq!(
                error_kind(read_frame::<wire::Response>(&mut malformed)),
                io::ErrorKind::InvalidData
            );
            let mut truncated = Cursor::new(vec![2, 0, 0, 0, 1]);
            assert_eq!(
                error_kind(read_frame::<wire::Response>(&mut truncated)),
                io::ErrorKind::UnexpectedEof
            );
        }

        phase outbound_limit_rejects_without_writing_partial_frame;
        {
            let request = wire::Request::CollaborationJoin {
                workspace_id: "x".repeat(wire::FRAMING.max_len()),
            };
            let mut output = Cursor::new(Vec::new());
            assert_eq!(
                error_kind(write_frame(&mut output, &request)),
                io::ErrorKind::InvalidInput
            );
            assert!(output.into_inner().is_empty());
        }

        phase poisoned_stream_mutex_fails_closed;
        {
            let (stream, _) = channel(&[metadata()]);
            let identity =
                Arc::new(BrokerSigningIdentity::from_connected_io(stream).expect("metadata"));
            let child = identity.clone();
            assert!(
                std::thread::spawn(move || {
                    let _guard = child.stream.lock().expect("lock");
                    panic!("fixture poison");
                })
                .join()
                .is_err()
            );
            assert_eq!(
                error_kind(identity.sign_collaboration_join("workspace")),
                io::ErrorKind::Other
            );
        }

        phase client_can_cross_the_sdk_worker_boundary;
        {
            fn assert_send_sync<T: Send + Sync>() {}
            assert_send_sync::<BrokerSigningIdentity>();
        }
    }
}
