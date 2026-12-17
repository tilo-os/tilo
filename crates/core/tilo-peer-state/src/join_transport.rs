//! The owner-neutral iroh transport for the shared workspace join contract.
//! The client half reaches a host over its iroh endpoint. The server half,
//! [`WorkspaceJoinProtocol`], is how every host answers on its iroh endpoint: a
//! server for the workspaces it hosts and a device for its own.
//! The messages are `tilo_workspace_join`'s and the decisions are the
//! workspace service's, so a device answers and asks with what it already
//! holds.

use std::sync::Arc;
use std::time::Duration;
use tilo_delivery_protocol::workspace_join::{
    MAX_WORKSPACE_JOIN_REQUEST_BYTES, MAX_WORKSPACE_JOIN_RESPONSE_BYTES, WORKSPACE_JOIN_ALPN,
    WorkspaceDeviceHintV1, WorkspaceJoinAdmission, WorkspaceJoinError, WorkspaceJoinService,
};
use tilo_user_identity::DeviceCert;
use tilo_workspace_join::native::{
    InvitationLink, InvitationRef, MAX_DIRECT_ADDRESSES, MAX_RELAY_CHARS,
};
use tilo_workspace_join::{
    JoinBootstrap, JoinChallengeRequest, JoinTransportRequest, JoinTransportResponse,
    TRANSPORT_IROH_WORKSPACE_HOST_ENDPOINT_ADDR_V1, TransportHint, VerifiedJoin, sign_join_proof,
};

/// How long a join exchange waits for a slot in the host's join service. A bound on the host's
/// queue only, never the person's join: an exchange that started runs until the link answers or
/// ends, and a device waits for its link's own answer or end.
pub const WORKSPACE_JOIN_EXCHANGE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the peer has to open the join stream and finish its request. These phases hold no
/// slot; the clock only reclaims the task and its buffers from a peer that keeps its link up
/// and sends a byte at a time.
const JOIN_PEER_WITHIN: Duration = Duration::from_secs(10);

/// How long the peer has to take its answer. The answer is committed once the host's work
/// answers, so this clock only reclaims the task: the slot is given back as soon as the peer
/// acknowledged the answer, and this is the longest a peer that never does can hold it.
const JOIN_ANSWER_WITHIN: Duration = Duration::from_secs(60);

/// The unique signed Iroh address that serves this exact workspace and issued the invitation.
pub(crate) fn invitation_host(
    join: &VerifiedJoin,
) -> Result<(&TransportHint, WorkspaceDeviceHintV1), String> {
    let mut hints = join
        .grant()
        .transport
        .iter()
        .filter(|hint| hint.kind == TRANSPORT_IROH_WORKSPACE_HOST_ENDPOINT_ADDR_V1);
    let hint = hints
        .next()
        .ok_or("invitation has no authenticated native Iroh route")?;
    if hints.next().is_some() {
        return Err("invitation has ambiguous native Iroh routes".into());
    }
    let host =
        WorkspaceDeviceHintV1::from_transport_hint(hint).map_err(|error| error.to_string())?;
    host.validate_invitation(join.grant())
        .map_err(|error| error.to_string())?;
    Ok((hint, host))
}

/// Make a bounded handoff using only routes the issuer signed for this invitation.
#[must_use]
pub fn retained_invitation_link(signed: &[u8], now: u64) -> Option<String> {
    let invitation = tilo_workspace_join::decode_and_verify_invitation(
        signed,
        None,
        &tilo_user_identity::RevocationList::new(),
        now,
    )
    .ok()?;
    let (_, host) = invitation_host(&invitation).ok()?;
    let endpoint = host.endpoint_addr;
    let relay = endpoint
        .relay_urls()
        .map(ToString::to_string)
        .find(|relay| relay.len() <= MAX_RELAY_CHARS);
    // Keep both address families when the signed hint offers them.
    let v6 = endpoint
        .ip_addrs()
        .find(|address| address.is_ipv6())
        .copied();
    let direct = v6
        .into_iter()
        .chain(
            endpoint
                .ip_addrs()
                .copied()
                .filter(|address| Some(*address) != v6),
        )
        .take(MAX_DIRECT_ADDRESSES)
        .collect();
    InvitationLink {
        reference: InvitationRef::of(&invitation),
        service: *endpoint.id.as_bytes(),
        relay,
        direct,
    }
    .to_link()
}

/// The next record of the exchange, at most `max` bytes.
async fn record<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> Result<bytes::Bytes, WorkspaceJoinError> {
    crate::frames::read_frame(reader, max)
        .await
        .map_err(WorkspaceJoinError::Transport)?
        .ok_or_else(|| WorkspaceJoinError::Transport("the join exchange closed early".into()))
}

/// Typed client for the shared invitation and membership exchange.
#[derive(Clone, Debug)]
pub struct WorkspaceJoinClient {
    carrier: Carrier,
}

/// A host's join service, callable in-process: what another host in the same
/// process answers, as [`WorkspaceJoinService`] is on its iroh endpoint,
/// behind a handle the client can hold.
pub trait LocalJoinService: Send + Sync + std::fmt::Debug + 'static {
    /// Answer `request` as from the endpoint `remote_endpoint`.
    fn handle_local(
        &self,
        remote_endpoint: [u8; 32],
        request: JoinTransportRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = JoinTransportResponse> + Send + '_>>;
}

impl<T: WorkspaceJoinService> LocalJoinService for T {
    fn handle_local(
        &self,
        remote_endpoint: [u8; 32],
        request: JoinTransportRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = JoinTransportResponse> + Send + '_>>
    {
        Box::pin(self.handle(remote_endpoint, request))
    }
}

#[derive(Clone)]
enum Carrier {
    /// The host's iroh endpoint, dialled from an identity-bound endpoint.
    Iroh(iroh::Endpoint),
    /// A host in the same process, called directly as from `caller`'s
    /// endpoint key, with the wire's size limits and encoding.
    Local {
        service: Arc<dyn LocalJoinService>,
        caller: [u8; 32],
    },
}

impl std::fmt::Debug for Carrier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Iroh(endpoint) => f.debug_tuple("Iroh").field(&endpoint.id()).finish(),
            Self::Local { caller, .. } => f
                .debug_struct("Local")
                .field("caller", &&caller[..4])
                .finish(),
        }
    }
}

impl WorkspaceJoinClient {
    /// Use an existing identity-bound Iroh endpoint.
    #[must_use]
    pub fn new(endpoint: iroh::Endpoint) -> Self {
        Self {
            carrier: Carrier::Iroh(endpoint),
        }
    }

    /// Call `service`, a host in the same process, as the device whose
    /// endpoint key is `caller_endpoint`: the same exchange as over iroh,
    /// each request and answer encoded and held to the wire's limits, with
    /// no connection.
    #[must_use]
    pub fn local(service: Arc<dyn LocalJoinService>, caller_endpoint: [u8; 32]) -> Self {
        Self {
            carrier: Carrier::Local {
                service,
                caller: caller_endpoint,
            },
        }
    }

    /// Fetch the exact signed invitation over the endpoint named by the link.
    pub async fn resolve_invitation(
        &self,
        locator: &InvitationLink,
        device_cert: DeviceCert,
    ) -> Result<Vec<u8>, WorkspaceJoinError> {
        let invalid = |message: &str| WorkspaceJoinError::Protocol(message.to_owned());
        let service = iroh::EndpointId::from_bytes(&locator.service)
            .map_err(|_| invalid("invalid invitation endpoint"))?;
        let mut address = iroh::EndpointAddr::new(service);
        if let Some(relay) = &locator.relay {
            let relay = relay
                .parse()
                .map_err(|_| invalid("invalid invitation relay"))?;
            address = address.with_relay_url(relay);
        }
        for direct in &locator.direct {
            address = address.with_ip_addr(*direct);
        }
        match self
            .request(
                address,
                JoinTransportRequest::ResolveInvitation {
                    reference: locator.reference.clone(),
                    device_cert,
                },
            )
            .await?
        {
            JoinTransportResponse::ResolvedInvitation { signed_invitation }
                if locator.reference.matches(&signed_invitation) =>
            {
                Ok(signed_invitation)
            }
            JoinTransportResponse::ResolvedInvitation { .. } => {
                Err(invalid("pinned host returned a different invitation"))
            }
            response => Err(response_error(response)),
        }
    }

    /// The key the host sees this client's requests from: the endpoint's own
    /// key, or the caller's for a host in the same process.
    #[must_use]
    pub fn endpoint_public_key(&self) -> [u8; 32] {
        match &self.carrier {
            Carrier::Iroh(endpoint) => *endpoint.id().as_bytes(),
            Carrier::Local { caller, .. } => *caller,
        }
    }

    /// Send one bounded typed request over a fresh bidirectional stream and wait for its answer
    /// on the link itself: the frame that comes back is the link coming up, and the connection's
    /// own end is the link failing. No bound of the exchange decides the outcome; a link that
    /// stays open and silent is ended by the transport's own idle end, part of the link.
    ///
    /// # Errors
    ///
    /// Returns `WorkspaceJoinError` if the request cannot be sent, its reply is rejected, or the
    /// link ends before the workspace answers.
    pub async fn request(
        &self,
        address: iroh::EndpointAddr,
        request: JoinTransportRequest,
    ) -> Result<JoinTransportResponse, WorkspaceJoinError> {
        self.request_inner(address, request).await
    }

    async fn request_inner(
        &self,
        address: iroh::EndpointAddr,
        request: JoinTransportRequest,
    ) -> Result<JoinTransportResponse, WorkspaceJoinError> {
        let bytes = postcard::to_stdvec(&request)
            .map_err(|error| WorkspaceJoinError::Encode(error.to_string()))?;
        if bytes.len() > MAX_WORKSPACE_JOIN_REQUEST_BYTES {
            return Err(WorkspaceJoinError::Protocol(
                "workspace join request exceeds the wire limit".into(),
            ));
        }
        let endpoint = match &self.carrier {
            Carrier::Iroh(endpoint) => endpoint,
            Carrier::Local { service, caller } => {
                // The host decodes what a remote device would send it, and
                // its answer goes back through the same encoding.
                let request: JoinTransportRequest = postcard::from_bytes(&bytes)
                    .map_err(|error| WorkspaceJoinError::Encode(error.to_string()))?;
                let response = service.handle_local(*caller, request).await;
                let response = postcard::to_stdvec(&response)
                    .map_err(|error| WorkspaceJoinError::Decode(error.to_string()))?;
                if response.len() > MAX_WORKSPACE_JOIN_RESPONSE_BYTES {
                    return Err(WorkspaceJoinError::Protocol(
                        "workspace join response exceeds the wire limit".into(),
                    ));
                }
                return postcard::from_bytes(&response)
                    .map_err(|error| WorkspaceJoinError::Decode(error.to_string()));
            }
        };
        tracing::debug!(
            host = %hex::encode(&address.id.as_bytes()[..4]),
            addrs = ?address.addrs,
            "a workspace join dials its host where its hint says"
        );
        let connection = endpoint
            .connect(address, WORKSPACE_JOIN_ALPN)
            .await
            .map_err(|error| WorkspaceJoinError::Transport(error.to_string()))?;
        let (mut send, mut recv) = connection
            .open_bi()
            .await
            .map_err(|error| WorkspaceJoinError::Transport(error.to_string()))?;
        crate::frames::write_frame(&mut send, &bytes)
            .await
            .map_err(WorkspaceJoinError::Transport)?;
        send.finish()
            .map_err(|error| WorkspaceJoinError::Transport(error.to_string()))?;
        // The answer is the link coming up: the read fails as a transport failure the moment
        // the link ends, so a host that closes without answering is a link ending, not a
        // refusal, and no clock decides the person's join.
        let response = record(&mut recv, MAX_WORKSPACE_JOIN_RESPONSE_BYTES).await?;
        postcard::from_bytes(&response)
            .map_err(|error| WorkspaceJoinError::Decode(error.to_string()))
    }

    /// Verify and inspect an invitation through its issuing host without consuming it.
    ///
    /// # Errors
    ///
    /// Returns `WorkspaceJoinError` if the request cannot be sent or its reply is rejected.
    pub async fn inspect(
        &self,
        address: iroh::EndpointAddr,
        signed_invitation: Vec<u8>,
    ) -> Result<tilo_workspace_join::JoinInspection, WorkspaceJoinError> {
        match self
            .request(address, JoinTransportRequest::Inspect { signed_invitation })
            .await?
        {
            JoinTransportResponse::Inspection(inspection) => Ok(inspection),
            response => Err(response_error(response)),
        }
    }

    /// Run challenge, device proof of possession, and invitation redemption.
    ///
    /// # Errors
    ///
    /// Returns `WorkspaceJoinError` if the request cannot be sent or its reply is rejected.
    pub async fn redeem(
        &self,
        address: iroh::EndpointAddr,
        signed_invitation: Vec<u8>,
        device_cert: DeviceCert,
        device_key: &ed25519_dalek::SigningKey,
        request_id: [u8; 32],
    ) -> Result<JoinBootstrap, WorkspaceJoinError> {
        // The host binds the request to the dialling endpoint.
        let endpoint_disagrees = match &self.carrier {
            Carrier::Iroh(endpoint) => *endpoint.id().as_bytes() != device_cert.device_public_key,
            Carrier::Local { caller, .. } => *caller != device_cert.device_public_key,
        };
        if endpoint_disagrees
            || device_key.verifying_key().to_bytes() != device_cert.device_public_key
        {
            return Err(WorkspaceJoinError::Protocol(
                "join client endpoint, certificate, and proof key disagree".into(),
            ));
        }
        let response = match self
            .request(
                address.clone(),
                JoinTransportRequest::Challenge(JoinChallengeRequest {
                    signed_invitation: signed_invitation.clone(),
                    device_cert: device_cert.clone(),
                    request_id,
                }),
            )
            .await?
        {
            JoinTransportResponse::Challenge(response) => response,
            response => return Err(response_error(response)),
        };
        // The device signs its own admission, the invitation its authority.
        let now = tilo_clock::wall();
        let redemption = tilo_workspace_join::verify_connection_redemption(
            &signed_invitation,
            &device_cert,
            request_id,
            &tilo_user_identity::RevocationList::new(),
            crate::enrollment::ns(now).map_err(WorkspaceJoinError::Protocol)?,
        )
        .map_err(WorkspaceJoinError::Protocol)?;
        let admission = crate::own_admission::sign_own_admission(
            &redemption.join().grant().workspace_id.to_string(),
            (&response.governance, &[]),
            &redemption,
            None,
            device_key,
            now,
        )
        .await
        .map_err(|error| WorkspaceJoinError::Protocol(error.to_string()))?;
        let proof = sign_join_proof(response.challenge, device_key)
            .map_err(WorkspaceJoinError::Protocol)?;
        match self
            .request(
                address,
                JoinTransportRequest::Complete(tilo_workspace_join::JoinCompleteRequest {
                    proof,
                    admission,
                }),
            )
            .await?
        {
            JoinTransportResponse::Complete(bootstrap) => Ok(bootstrap),
            response => Err(response_error(response)),
        }
    }

    /// Verify the signed host/service binding and redeem through its exact pinned address.
    ///
    /// # Errors
    ///
    /// Returns `WorkspaceJoinError` if the request cannot be sent or its reply is rejected.
    pub async fn redeem_hint(
        &self,
        hint: &TransportHint,
        signed_invitation: Vec<u8>,
        device_cert: DeviceCert,
        device_key: &ed25519_dalek::SigningKey,
        request_id: [u8; 32],
    ) -> Result<WorkspaceJoinAdmission, WorkspaceJoinError> {
        let host = WorkspaceDeviceHintV1::from_transport_hint(hint)?;
        let inspection = self
            .inspect(host.endpoint_addr.clone(), signed_invitation.clone())
            .await?;
        let invitation_served = host.validate_invitation(&inspection.grant)?;
        let bootstrap = self
            .redeem(
                host.endpoint_addr.clone(),
                signed_invitation,
                device_cert,
                device_key,
                request_id,
            )
            .await?;
        let served = host.validate_bootstrap(&bootstrap)?;
        if served != invitation_served {
            return Err(WorkspaceJoinError::Protocol(
                "the invitation and the bootstrap name different devices".into(),
            ));
        }
        Ok(WorkspaceJoinAdmission { bootstrap, served })
    }
}

fn response_error(response: JoinTransportResponse) -> WorkspaceJoinError {
    match response {
        JoinTransportResponse::Error { code, message } => {
            WorkspaceJoinError::Remote { code, message }
        }
        _ => WorkspaceJoinError::Protocol("workspace join response variant mismatch".into()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use server::WorkspaceJoinProtocol;

/// The server half: one bounded postcard request and reply per
/// bidirectional stream, bound to the authenticated remote endpoint.
#[cfg(not(target_arch = "wasm32"))]
mod server {
    use iroh::protocol::{AcceptError, ProtocolHandler};
    use std::sync::Arc;
    use tilo_delivery_protocol::workspace_join::{
        MAX_WORKSPACE_JOIN_REQUEST_BYTES, MAX_WORKSPACE_JOIN_RESPONSE_BYTES, WorkspaceJoinError,
        WorkspaceJoinService,
    };

    use super::{JOIN_ANSWER_WITHIN, JOIN_PEER_WITHIN, WORKSPACE_JOIN_EXCHANGE_TIMEOUT};

    const MAX_CONCURRENT_EXCHANGES: usize = 64;

    /// Iroh protocol handler that provides bounded postcard request/response framing.
    #[derive(Clone, Debug)]
    pub struct WorkspaceJoinProtocol<S> {
        service: S,
        exchanges: Arc<tokio::sync::Semaphore>,
    }

    impl<S> WorkspaceJoinProtocol<S> {
        /// Wrap a semantic service without taking ownership of its persistence model.
        #[must_use]
        pub fn new(service: S) -> Self {
            Self {
                service,
                exchanges: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_EXCHANGES)),
            }
        }
    }

    impl<S: WorkspaceJoinService> ProtocolHandler for WorkspaceJoinProtocol<S> {
        async fn accept(&self, connection: iroh::endpoint::Connection) -> Result<(), AcceptError> {
            self.exchange(&connection)
                .await
                .map_err(|error| AcceptError::from_err(std::io::Error::other(error.to_string())))
        }
    }

    impl<S: WorkspaceJoinService> WorkspaceJoinProtocol<S> {
        async fn exchange(
            &self,
            connection: &iroh::endpoint::Connection,
        ) -> Result<(), WorkspaceJoinError> {
            let remote_endpoint = *connection.remote_id().as_bytes();
            // What the peer controls holds no slot: the stream opening, the request, the
            // answer's flow control and the close. A clock only reclaims the task and its
            // buffers from a peer that keeps its link up and sends nothing.
            let (mut send, mut recv) =
                tokio::time::timeout(JOIN_PEER_WITHIN, connection.accept_bi())
                    .await
                    .map_err(|_| {
                        WorkspaceJoinError::Transport(
                            "the peer did not open its join stream".into(),
                        )
                    })?
                    .map_err(|error| WorkspaceJoinError::Transport(error.to_string()))?;
            let bytes = tokio::time::timeout(
                JOIN_PEER_WITHIN,
                super::record(&mut recv, MAX_WORKSPACE_JOIN_REQUEST_BYTES),
            )
            .await
            .map_err(|_| {
                WorkspaceJoinError::Transport("the peer did not finish its join request".into())
            })??;
            let request = postcard::from_bytes(&bytes)
                .map_err(|error| WorkspaceJoinError::Decode(error.to_string()))?;
            // The request is complete: the host's work is what a slot bounds, and no longer.
            let slot = tokio::time::timeout(
                WORKSPACE_JOIN_EXCHANGE_TIMEOUT,
                self.exchanges.clone().acquire_owned(),
            )
            .await
            .map_err(|_| {
                WorkspaceJoinError::Transport(
                    "the join exchange waited out the queue for a slot".into(),
                )
            })?
            .map_err(|_| WorkspaceJoinError::Transport("the join service stopped".into()))?;
            let response = self.service.handle(remote_endpoint, request).await;
            // The host has answered: the slot goes before the answer is written, so a peer
            // that takes none of it, or reads it slowly, holds no slot. The answer is committed
            // then, and only devices that proved themselves reach this path.
            drop(slot);
            let bytes = postcard::to_stdvec(&response)
                .map_err(|error| WorkspaceJoinError::Encode(error.to_string()))?;
            if bytes.len() > MAX_WORKSPACE_JOIN_RESPONSE_BYTES {
                return Err(WorkspaceJoinError::Protocol(
                    "workspace join response exceeds the wire limit".into(),
                ));
            }
            // The answer is handed over outside any slot: the clock here only reclaims the
            // task and the buffer from a peer that never takes it.
            let answered = tokio::time::timeout(JOIN_ANSWER_WITHIN, async {
                crate::frames::write_frame(&mut send, &bytes)
                    .await
                    .map_err(WorkspaceJoinError::Transport)?;
                send.finish()
                    .map_err(|error| WorkspaceJoinError::Transport(error.to_string()))?;
                // The peer acknowledged the answer, or stopped: either ends this task.
                if let Err(stopped) = send.stopped().await {
                    tracing::warn!(%stopped, "the peer stopped taking its answer");
                }
                Ok::<(), WorkspaceJoinError>(())
            })
            .await;
            match answered {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return Err(error),
                Err(elapsed) => {
                    tracing::warn!(
                        ?elapsed,
                        "the peer did not take its answer; the host lets the exchange go"
                    );
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tilo_delivery_protocol::workspace_join::WORKSPACE_JOIN_ALPN;
    use tilo_delivery_protocol::workspace_join::WorkspaceJoinService;
    use tilo_workspace_join::{JoinTransportRequest, JoinTransportResponse};

    type CapturedRequest = ([u8; 32], JoinTransportRequest);

    #[derive(Clone, Debug, Default)]
    struct Capture {
        requests: Arc<Mutex<Vec<CapturedRequest>>>,
    }

    impl WorkspaceJoinService for Capture {
        async fn handle(
            &self,
            remote_endpoint: [u8; 32],
            request: JoinTransportRequest,
        ) -> JoinTransportResponse {
            self.requests
                .lock()
                .unwrap()
                .push((remote_endpoint, request));
            JoinTransportResponse::Error {
                code: 409,
                message: "captured".into(),
            }
        }
    }

    #[tokio::test]
    async fn typed_exchange_binds_request_to_authenticated_remote_endpoint() {
        let service = Capture::default();
        let server = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        )
        .await;
        let router = iroh::protocol::Router::builder(server.clone())
            .accept(
                WORKSPACE_JOIN_ALPN,
                WorkspaceJoinProtocol::new(service.clone()),
            )
            .spawn();
        let client_endpoint = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[2; 32]),
        )
        .await;
        let client = WorkspaceJoinClient::new(client_endpoint.clone());
        let request = JoinTransportRequest::Inspect {
            signed_invitation: vec![3, 1, 4, 1, 5],
        };

        let response = client
            .request(
                tilo_workspace_service::workspaces::fixtures::loopback_addr(&server),
                request.clone(),
            )
            .await
            .unwrap();
        assert_eq!(
            response,
            JoinTransportResponse::Error {
                code: 409,
                message: "captured".into(),
            }
        );
        assert_eq!(
            service.requests.lock().unwrap().as_slice(),
            &[(*client_endpoint.id().as_bytes(), request)]
        );

        router.shutdown().await.unwrap();
        client_endpoint.close().await;
    }

    /// A host that is slow but alive still answers: no bound of the join cuts an exchange that
    /// started, and the device waits on its link's own answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_host_slower_than_a_join_bound_still_answers() {
        #[derive(Clone, Debug)]
        struct Slow;

        impl WorkspaceJoinService for Slow {
            async fn handle(
                &self,
                _remote_endpoint: [u8; 32],
                _request: JoinTransportRequest,
            ) -> JoinTransportResponse {
                tokio::time::sleep(std::time::Duration::from_secs(31)).await;
                JoinTransportResponse::Error {
                    code: 409,
                    message: "answered at last".into(),
                }
            }
        }

        let server = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[3; 32]),
        )
        .await;
        let router = iroh::protocol::Router::builder(server.clone())
            .accept(WORKSPACE_JOIN_ALPN, WorkspaceJoinProtocol::new(Slow))
            .spawn();
        let client_endpoint = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[4; 32]),
        )
        .await;
        let client = WorkspaceJoinClient::new(client_endpoint.clone());
        let response = client
            .request(
                tilo_workspace_service::workspaces::fixtures::loopback_addr(&server),
                JoinTransportRequest::Inspect {
                    signed_invitation: vec![1, 1, 2, 3],
                },
            )
            .await
            .expect("a slow host still answers");
        assert_eq!(
            response,
            JoinTransportResponse::Error {
                code: 409,
                message: "answered at last".into(),
            }
        );
        router.shutdown().await.unwrap();
        client_endpoint.close().await;
    }

    /// A link the host ends without answering is this device's link failing, not a refusal and
    /// not a clock: the request ends when the link does.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_link_the_host_ends_fails_the_request_as_a_link_ending() {
        #[derive(Clone, Debug)]
        struct Ends;

        impl iroh::protocol::ProtocolHandler for Ends {
            async fn accept(
                &self,
                connection: iroh::endpoint::Connection,
            ) -> Result<(), iroh::protocol::AcceptError> {
                connection.close(0u32.into(), b"gone");
                Ok(())
            }
        }

        let server = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[5; 32]),
        )
        .await;
        let router = iroh::protocol::Router::builder(server.clone())
            .accept(WORKSPACE_JOIN_ALPN, Ends)
            .spawn();
        let client_endpoint = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[6; 32]),
        )
        .await;
        let client = WorkspaceJoinClient::new(client_endpoint.clone());
        let error = client
            .request(
                tilo_workspace_service::workspaces::fixtures::loopback_addr(&server),
                JoinTransportRequest::Inspect {
                    signed_invitation: vec![9, 9, 9],
                },
            )
            .await
            .expect_err("the host ended the link without an answer");
        assert!(
            matches!(error, WorkspaceJoinError::Transport(_)),
            "a link ending is this device's transport failing: {error:?}"
        );
        router.shutdown().await.unwrap();
        client_endpoint.close().await;
    }

    /// A peer that opens the join exchange and never finishes its request holds no slot: the
    /// host ends the exchange within its bound, whichever side stops sending.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_peer_that_sends_nothing_is_cut_and_frees_its_slot() {
        #[derive(Clone, Debug)]
        struct Answers;

        impl WorkspaceJoinService for Answers {
            async fn handle(
                &self,
                _remote_endpoint: [u8; 32],
                _request: JoinTransportRequest,
            ) -> JoinTransportResponse {
                JoinTransportResponse::Error {
                    code: 409,
                    message: "answered".into(),
                }
            }
        }

        let server = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[9; 32]),
        )
        .await;
        let router = iroh::protocol::Router::builder(server.clone())
            .accept(WORKSPACE_JOIN_ALPN, WorkspaceJoinProtocol::new(Answers))
            .spawn();
        let client_endpoint = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[10; 32]),
        )
        .await;
        let connection = client_endpoint
            .connect(
                tilo_workspace_service::workspaces::fixtures::loopback_addr(&server),
                WORKSPACE_JOIN_ALPN,
            )
            .await
            .expect("the peer dials the host");
        let (mut send, _recv) = connection
            .open_bi()
            .await
            .expect("the peer opens the exchange");
        // A length prefix promising a request larger than the bytes that follow, then a byte
        // every few seconds so the connection never falls idle: a peer that keeps its link up
        // without ever sending the request (or the four bytes of its length) it announced.
        let pinging = tokio::spawn(async move {
            if send.write_all(&[64_u8, 0, 0, 0]).await.is_ok() {
                for _ in 0..8 {
                    if send.write_all(&[0_u8]).await.is_err() {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                }
            }
        });
        let ended =
            tokio::time::timeout(std::time::Duration::from_secs(35), connection.closed()).await;
        assert!(
            ended.is_ok(),
            "the host ends an exchange that never sends its request"
        );
        pinging.abort();
        router.shutdown().await.unwrap();
        client_endpoint.close().await;
    }

    /// A peer that never reads, with a receive window of a single byte, takes none of its
    /// answer and cannot take a slot with it: sixty-four of them, and an honest exchange still
    /// lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn peers_that_never_read_hold_no_slots() {
        #[derive(Clone, Debug)]
        struct Answers;

        impl WorkspaceJoinService for Answers {
            async fn handle(
                &self,
                _remote_endpoint: [u8; 32],
                _request: JoinTransportRequest,
            ) -> JoinTransportResponse {
                JoinTransportResponse::Error {
                    code: 409,
                    message: "answered".into(),
                }
            }
        }

        let server = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[11; 32]),
        )
        .await;
        let router = iroh::protocol::Router::builder(server.clone())
            .accept(WORKSPACE_JOIN_ALPN, WorkspaceJoinProtocol::new(Answers))
            .spawn();
        // The peer that never reads says so on its transport: one byte of stream receive
        // window, so the host's answer cannot be written to it.
        let transport = iroh::endpoint::QuicTransportConfig::builder()
            .stream_receive_window(iroh::endpoint::VarInt::from_u32(1))
            .build();
        let stalled_endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&[12; 32]))
            .transport_config(transport)
            .bind()
            .await
            .expect("a loopback endpoint binds");
        let client_endpoint = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[15; 32]),
        )
        .await;
        let addr = tilo_workspace_service::workspaces::fixtures::loopback_addr(&server);
        let bytes = postcard::to_stdvec(&JoinTransportRequest::Inspect {
            signed_invitation: vec![1, 2, 3],
        })
        .unwrap();
        // Every exchange in the host's budget is taken by a peer that sends its request and
        // keeps its stream open without reading a byte of the answer.
        let mut unread = Vec::new();
        for _ in 0..64 {
            let connection = stalled_endpoint
                .connect(addr.clone(), WORKSPACE_JOIN_ALPN)
                .await
                .unwrap();
            let (mut send, recv) = connection.open_bi().await.unwrap();
            crate::frames::write_frame(&mut send, &bytes).await.unwrap();
            send.finish().unwrap();
            unread.push((connection, recv));
        }
        // An honest exchange lands while none of them reads: the slot bounded the host's work,
        // not the peer's window.
        let client = WorkspaceJoinClient::new(client_endpoint.clone());
        let answered = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            client.request(
                addr,
                JoinTransportRequest::Inspect {
                    signed_invitation: vec![4, 5, 6],
                },
            ),
        )
        .await
        .expect("a peer that never reads holds no slot")
        .expect("the honest exchange is answered");
        assert_eq!(
            answered,
            JoinTransportResponse::Error {
                code: 409,
                message: "answered".into(),
            }
        );
        drop(unread);
        router.shutdown().await.unwrap();
        client_endpoint.close().await;
        stalled_endpoint.close().await;
    }

    /// A peer that connects, asks and closes in a loop is answered each time: an exchange that
    /// ends gives its slot back, and nothing is kept of the one before it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_peer_that_reconnects_in_a_loop_is_answered_each_time() {
        #[derive(Clone, Debug)]
        struct Answers;

        impl WorkspaceJoinService for Answers {
            async fn handle(
                &self,
                _remote_endpoint: [u8; 32],
                _request: JoinTransportRequest,
            ) -> JoinTransportResponse {
                JoinTransportResponse::Error {
                    code: 409,
                    message: "answered".into(),
                }
            }
        }

        let server = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[13; 32]),
        )
        .await;
        let router = iroh::protocol::Router::builder(server.clone())
            .accept(WORKSPACE_JOIN_ALPN, WorkspaceJoinProtocol::new(Answers))
            .spawn();
        let client_endpoint = tilo_workspace_service::workspaces::fixtures::loopback_endpoint(
            &ed25519_dalek::SigningKey::from_bytes(&[14; 32]),
        )
        .await;
        let client = WorkspaceJoinClient::new(client_endpoint.clone());
        let addr = tilo_workspace_service::workspaces::fixtures::loopback_addr(&server);
        for round in 0..64_u8 {
            let response = client
                .request(
                    addr.clone(),
                    JoinTransportRequest::Inspect {
                        signed_invitation: vec![round],
                    },
                )
                .await
                .expect("each exchange in a loop is answered");
            assert_eq!(
                response,
                JoinTransportResponse::Error {
                    code: 409,
                    message: "answered".into(),
                }
            );
        }
        router.shutdown().await.unwrap();
        client_endpoint.close().await;
    }
}
