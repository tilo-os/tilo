//! A device whose certificate expires while it runs keeps its membership:
//! its person's root renews the certificate, the device proves its
//! membership with the renewal, and the host and the device's own record take
//! it in place of the expired one.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]
use ed25519_dalek::SigningKey;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1;
use tilo_desktop_model::WorkspaceId;
use tilo_peer_state::StatePeer;
use tilo_peer_state::join_answer::{JoinAnswer, JoinWorkspaces, WorkspaceTxn};
use tilo_peer_state::join_log::{GovernanceMessages, JoinError, JoinLog, Listed, Signer};
use tilo_peer_state::owner::testing::{self, WORKSPACE};
use tilo_peer_state::owner::{VerifiedNativeEnrollmentIntent, open_file};
use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList, sign_device_cert};
use tilo_workspace_join::invitations::{IssueInvitationRequest, IssuedInvitation};
use tilo_workspace_join::{self, JoinTransportRequest, JoinTransportResponse, Role, TransportHint};

use tilo_peer_state::fixture::primary_cert;
/// The workspace's admitted state, which also gives the governance a joining
/// member admits.
struct Admitted(StatePeer);

impl GovernanceMessages for Admitted {
    fn governance_messages(&self) -> Result<Vec<Vec<u8>>, String> {
        self.0.governance_messages()
    }
}

/// One workspace as its host keeps it in memory.
struct HeldWorkspace {
    peer: Admitted,
    /// The device answering the join: the host's own.
    host: DeviceCert,
    log: JoinLog,
    generation: u64,
}

impl HeldWorkspace {
    fn hosted(&self) -> Listed<'_> {
        Listed {
            peer: (&self.peer.0).into(),
            host: &self.host,
            workspace_id: tilo_workspace_join::WorkspaceId::parse(WORKSPACE).unwrap(),
            generation: self.generation,
            governance_messages: None,
        }
    }
}

impl WorkspaceTxn for HeldWorkspace {
    fn workspace(&self) -> &str {
        WORKSPACE
    }

    fn hosted(&self) -> Listed<'_> {
        HeldWorkspace::hosted(self)
    }

    fn log(&self) -> &JoinLog {
        &self.log
    }

    fn stage_log(&mut self, log: JoinLog) {
        self.log = log;
    }

    fn commit_governance(
        &mut self,
        peer: StatePeer,
        _now: u64,
        log: &mut dyn FnMut(&Listed<'_>) -> Result<JoinLog, JoinError>,
    ) -> Result<(), JoinError> {
        let next = HeldWorkspace {
            peer: Admitted(peer),
            host: self.host.clone(),
            log: JoinLog::default(),
            generation: self.generation.saturating_add(1),
        };
        let answered = log(&next.hosted())?;
        *self = HeldWorkspace {
            log: answered,
            ..next
        };
        Ok(())
    }
}

/// A host of one workspace, kept in memory: the exchange a host answers
/// ([`JoinAnswer`]) over the simplest store.
struct MemoryWorkspaces {
    key: SigningKey,
    nonce: Mutex<u8>,
    workspace: Mutex<HeldWorkspace>,
}

impl JoinWorkspaces for MemoryWorkspaces {
    fn signer(&self) -> &dyn collab_types::signer::DeviceSigner {
        &self.key
    }

    fn nonce(&self) -> Result<[u8; 32], JoinError> {
        let mut nonce = self.nonce.lock().unwrap();
        *nonce = nonce.wrapping_add(1);
        Ok([*nonce; 32])
    }

    fn with_workspace<T: Send>(
        &self,
        workspace: &str,
        decide: impl FnOnce(&mut dyn WorkspaceTxn) -> Result<T, JoinError> + Send,
    ) -> impl std::future::Future<Output = Result<T, JoinError>> + Send {
        std::future::ready(if workspace == WORKSPACE {
            decide(&mut *self.workspace.lock().unwrap())
        } else {
            Err(JoinError::new("this host holds no such workspace"))
        })
    }
}

impl MemoryWorkspaces {
    /// A host of `WORKSPACE` signing as `device`, whose key `key` is.
    fn new(device: &DeviceCert, key: &SigningKey, now: SystemTime) -> Self {
        let mut peer = StatePeer::new(
            WORKSPACE,
            device.clone(),
            vec![device.clone()],
            RevocationList::new(),
            now,
        )
        .unwrap();
        peer.select_exact_admissions().unwrap();
        tilo_peer_state::fixture::found(
            &mut peer,
            (key, device),
            std::slice::from_ref(device),
            Vec::new(),
            now,
        );
        Self {
            key: key.clone(),
            nonce: Mutex::new(0),
            workspace: Mutex::new(HeldWorkspace {
                peer: Admitted(peer),
                host: device.clone(),
                log: JoinLog::default(),
                generation: 1,
            }),
        }
    }

    fn issue(
        &self,
        request: IssueInvitationRequest,
        transport: TransportHint,
        now: SystemTime,
    ) -> IssuedInvitation {
        let mut workspace = self.workspace.lock().unwrap();
        let mut log = workspace.log.clone();
        let administrator = workspace
            .peer
            .0
            .owner_certificates()
            .into_iter()
            .next()
            .unwrap();
        let issued = log
            .issue(
                &workspace.hosted(),
                &administrator,
                request,
                vec![transport],
                Signer {
                    key: &self.key,
                    nonce: [1; 16],
                },
                tilo_peer_state::fixture::ns(now),
            )
            .unwrap();
        workspace.log = log;
        issued
    }

    fn with_peer<T>(&self, read: impl FnOnce(&StatePeer) -> T) -> T {
        read(&self.workspace.lock().unwrap().peer.0)
    }
}

/// The host's answer to `request` from `remote` at `now`. Every step of a
/// memory host is decided before its future is first polled.
fn answer(
    owner_copy: &JoinAnswer<MemoryWorkspaces>,
    remote: [u8; 32],
    request: JoinTransportRequest,
    now: SystemTime,
) -> JoinTransportResponse {
    let answer =
        std::pin::pin!(owner_copy.answer(remote, request, tilo_peer_state::fixture::ns(now)));
    match answer.poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(answer) => answer,
        std::task::Poll::Pending => panic!("a memory host answers at once"),
    }
}

const HOUR: Duration = Duration::from_secs(60 * 60);

/// A certificate of `key` from `root`, valid from `issued` for `lifetime`.
fn expiring(
    root: &SigningKey,
    key: &SigningKey,
    issued: SystemTime,
    lifetime: Duration,
) -> DeviceCert {
    let issued_at_ns = tilo_peer_state::fixture::ns(issued);
    let mut cert = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "Test slot".into(),
        capabilities: DeviceCapabilities::primary(),
        issued_at_ns,
        expires_at_ns: Some(
            issued_at_ns.saturating_add(u64::try_from(lifetime.as_nanos()).unwrap()),
        ),
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, root).unwrap();
    cert
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one device's life read top to bottom: join, expiry, renewal, restart"
)]
fn a_device_whose_certificate_expires_while_it_runs_keeps_its_membership() {
    let directory = tempfile::tempdir().unwrap();
    let person = SigningKey::from_bytes(&[91; 32]);
    let key = SigningKey::from_bytes(&[92; 32]);
    let device = primary_cert(&person, &key, "Desktop");
    let workspace = WorkspaceId::parse(WORKSPACE).unwrap();
    let joined_at = SystemTime::now();
    let joined_ns = tilo_peer_state::fixture::ns(joined_at);
    let owner_copy = JoinAnswer(MemoryWorkspaces::new(&device, &key, joined_at));
    let workspace_id = tilo_workspace_join::WorkspaceId::parse(WORKSPACE).unwrap();
    let hint = WorkspaceDeviceHintV1 {
        version: 1,
        holds_keys: true,
        runs_work: false,
        label: String::new(),
        cloud: false,
        origin: None,
        workspace_id,
        endpoint_addr: iroh_base::EndpointAddr::new(
            iroh_base::EndpointId::from_bytes(&device.device_public_key).unwrap(),
        ),
        user_public_key: device.user_public_key,
        device_certificate: device.clone(),
        packet_relay_url: "iroh:direct".into(),
    }
    .transport_hint(&key)
    .unwrap();

    // A test slot: its throwaway root certifies its device for a day.
    let slot_root = SigningKey::from_bytes(&[81; 32]);
    let slot_key = SigningKey::from_bytes(&[82; 32]);
    let first = expiring(
        &slot_root,
        &slot_key,
        joined_at.checked_sub(HOUR).unwrap(),
        24 * HOUR,
    );
    let issued = owner_copy.0.issue(
        IssueInvitationRequest {
            request_id: [1; 32],
            role: Role::Editor,
            recipient_user_public_key: Some(first.user_public_key),
            invitee_name: None,
            expires_at_ns: joined_ns.saturating_add(60_000_000_000),
            inviter_name: None,
        },
        hint.clone(),
        joined_at,
    );
    let verified = tilo_workspace_join::decode_and_verify_invitation(
        &issued.signed_invitation,
        Some(first.user_public_key),
        &RevocationList::new(),
        joined_ns,
    )
    .unwrap();
    let JoinTransportResponse::Challenge(challenge) = answer(
        &owner_copy,
        first.device_public_key,
        JoinTransportRequest::Challenge(tilo_workspace_join::JoinChallengeRequest {
            signed_invitation: issued.signed_invitation.clone(),
            device_cert: first.clone(),
            request_id: [95; 32],
        }),
        joined_at,
    ) else {
        panic!("the host challenges the slot");
    };
    let redemption = tilo_workspace_join::verify_connection_redemption(
        &issued.signed_invitation,
        &first,
        [95; 32],
        &RevocationList::new(),
        joined_ns,
    )
    .unwrap();
    let admission = tilo_peer_state::own_admission::own_admission(
        WORKSPACE,
        &challenge.governance,
        &redemption,
        None,
        &slot_key,
        joined_at,
    )
    .unwrap();
    let complete = tilo_workspace_join::JoinCompleteRequest {
        proof: tilo_workspace_join::sign_join_proof(challenge.challenge, &slot_key).unwrap(),
        admission,
    };
    let member_path = directory.path().join("member.json");
    let member = open_file(&member_path).unwrap();
    let intent = VerifiedNativeEnrollmentIntent::from_proof(
        verified,
        complete.clone(),
        first.clone(),
        hint,
        joined_at,
    )
    .unwrap();
    let pending = member
        .prepare_enrollment_into(&intent, None, joined_at)
        .unwrap();
    let JoinTransportResponse::Complete(bootstrap) = answer(
        &owner_copy,
        first.device_public_key,
        JoinTransportRequest::Complete(complete),
        joined_at,
    ) else {
        panic!("the host admits the slot");
    };
    member
        .install(
            &testing::finalize(intent, pending, bootstrap).unwrap(),
            joined_at,
        )
        .unwrap();

    // Two days on, the first certificate has expired; the slot's root
    // renewed it when it was due.
    let later = joined_at.checked_add(48 * HOUR).unwrap();
    let later_ns = tilo_peer_state::fixture::ns(later);
    let renewed = expiring(
        &slot_root,
        &slot_key,
        later.checked_sub(HOUR).unwrap(),
        24 * HOUR,
    );
    assert!(first.is_expired_at(later_ns));
    let membership = |device_cert: &DeviceCert, seed: u8| {
        answer(
            &owner_copy,
            slot_key.verifying_key().to_bytes(),
            JoinTransportRequest::MembershipChallenge(
                tilo_workspace_join::MembershipChallengeRequest {
                    workspace_id,
                    device_cert: device_cert.clone(),
                    request_id: [seed; 32],
                    delegation: None,
                },
            ),
            later,
        )
    };
    assert!(
        matches!(membership(&first, 10), JoinTransportResponse::Error { .. }),
        "the expired certificate proves nothing"
    );
    let JoinTransportResponse::MembershipChallenge(challenge) = membership(&renewed, 11) else {
        panic!("the host challenges the renewed certificate as the device it renews");
    };
    let JoinTransportResponse::MembershipComplete(renewal) = answer(
        &owner_copy,
        slot_key.verifying_key().to_bytes(),
        JoinTransportRequest::MembershipComplete(tilo_workspace_join::MembershipCompleteRequest {
            proof: collab_types::signer::answered_now(tilo_workspace_join::sign_membership_proof(
                challenge.challenge,
                &slot_key,
            ))
            .unwrap()
            .unwrap(),
            // The device signs its own row under the renewed certificate: no
            // answering device writes it in its place.
            admission: tilo_peer_state::own_admission::further_device_row(
                WORKSPACE,
                &challenge.governance,
                &renewed,
                &slot_key,
                later,
            )
            .unwrap(),
        }),
        later,
    ) else {
        panic!("the host answers the slot's renewed membership");
    };
    assert_eq!(renewal.device_cert, renewed);
    assert_eq!(renewal.role, Role::Editor, "the same member, with its role");
    member
        .renew_membership(workspace, &renewed, &renewal, later)
        .unwrap();

    owner_copy
        .0
        .with_peer(|peer| {
            assert!(peer.certificates().contains(&renewed));
            assert!(!peer.certificates().contains(&first));
            peer.permissions(renewed.device_public_key, later)
                .map(|_| ())
        })
        .unwrap();
    member
        .with_current(workspace, |view| {
            assert_eq!(view.device(), &renewed);
            assert!(view.peer().certificates().contains(&renewed));
            Ok(())
        })
        .unwrap();
    // A stale certificate is refused after the renewal.
    assert!(matches!(
        membership(&first, 13),
        JoinTransportResponse::Error { .. }
    ));

    // The renewed membership is what the device starts with next time.
    drop(member);
    let member = open_file(&member_path).unwrap();
    member
        .with_current(workspace, |view| {
            assert_eq!(view.device(), &renewed);
            Ok(())
        })
        .unwrap();
}
