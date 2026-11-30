//! A device whose certificate expires while it runs keeps its membership:
//! its person's root renews the certificate, the device proves its
//! membership with the renewal, and the host and the device's own record take
//! it in place of the expired one.

use super::*;
use std::time::{Duration, SystemTime};

use ed25519_dalek::SigningKey;
use tilo_peer_state::owner::{VerifiedNativeEnrollmentIntent, open_file, testing};
use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList, sign_device_cert};
use tilo_workspace_join::{
    JoinChallengeRequest, JoinCompleteRequest, JoinTransportRequest, JoinTransportResponse,
    MembershipChallengeRequest, MembershipCompleteRequest, Role, decode_and_verify_invitation,
    sign_join_proof, sign_membership_proof, verify_connection_redemption,
};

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
        capabilities: DeviceCapabilities::member(),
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

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one device's life read top to bottom: join, expiry, renewal, restart"
)]
async fn a_device_whose_certificate_expires_while_it_runs_keeps_its_membership() {
    let dir = tempfile::tempdir().unwrap();
    let (host_key, host_cert) = hosting_device();
    let server = test_host(dir.path(), &host_key, &host_cert).await;
    let workspaces = server.workspaces();
    let created = workspaces.create("Lounge").await.unwrap();
    let service = workspaces.join_service();
    let workspace = created.workspace.as_str();
    let workspace_id = created.workspace_id;

    let joined_at = SystemTime::now();
    let joined_ns = tilo_peer_state::fixture::ns(joined_at);

    // A test slot: its throwaway root certifies its device for a day.
    let slot_root = SigningKey::from_bytes(&[81; 32]);
    let slot_key = SigningKey::from_bytes(&[82; 32]);
    let first = expiring(
        &slot_root,
        &slot_key,
        joined_at.checked_sub(HOUR).unwrap(),
        24 * HOUR,
    );

    let issued = workspaces
        .issue(
            workspace,
            &host_cert,
            IssueInvitationRequest {
                request_id: [1; 32],
                role: Role::Editor,
                recipient_user_public_key: Some(first.user_public_key),
                invitee_name: None,
                expires_at_ns: joined_ns.saturating_add(60_000_000_000),
                inviter_name: None,
            },
        )
        .await
        .unwrap();
    let verified = decode_and_verify_invitation(
        &issued.signed_invitation,
        Some(first.user_public_key),
        &RevocationList::new(),
        joined_ns,
    )
    .unwrap();
    let hint = verified
        .grant()
        .transport
        .first()
        .cloned()
        .expect("the invitation names where the workspace is");

    let endpoint = first.device_public_key;
    let request_id = [95; 32];
    let JoinTransportResponse::Challenge(challenge) = service
        .answer(
            endpoint,
            JoinTransportRequest::Challenge(JoinChallengeRequest {
                signed_invitation: issued.signed_invitation.clone(),
                device_cert: first.clone(),
                request_id,
            }),
            joined_ns,
        )
        .await
    else {
        panic!("the host challenges the slot");
    };
    let redemption = verify_connection_redemption(
        &issued.signed_invitation,
        &first,
        request_id,
        &RevocationList::new(),
        joined_ns,
    )
    .unwrap();
    let admission = tilo_peer_state::own_admission::own_admission(
        workspace,
        &challenge.governance,
        &redemption,
        None,
        &slot_key,
        joined_at,
    )
    .unwrap();
    let complete = JoinCompleteRequest {
        proof: sign_join_proof(challenge.challenge, &slot_key).unwrap(),
        admission,
    };
    let member_path = dir.path().join("member.json");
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
    let JoinTransportResponse::Complete(bootstrap) = service
        .answer(
            endpoint,
            JoinTransportRequest::Complete(complete),
            joined_ns,
        )
        .await
    else {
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
        service.answer(
            endpoint,
            JoinTransportRequest::MembershipChallenge(MembershipChallengeRequest {
                workspace_id,
                device_cert: device_cert.clone(),
                request_id: [seed; 32],
                delegation: None,
            }),
            later_ns,
        )
    };
    assert!(
        matches!(
            membership(&first, 10).await,
            JoinTransportResponse::Error { .. }
        ),
        "the expired certificate proves nothing"
    );
    let JoinTransportResponse::MembershipChallenge(challenge) = membership(&renewed, 11).await
    else {
        panic!("the host challenges the renewed certificate as the device it renews");
    };
    let proof = sign_membership_proof(challenge.challenge, &slot_key)
        .await
        .unwrap();
    // The device signs its own row under the renewed certificate: no
    // answering device writes it in its place.
    let renewal = tilo_peer_state::own_admission::further_device_row(
        workspace,
        &challenge.governance,
        &renewed,
        &slot_key,
        later,
    )
    .unwrap();
    let JoinTransportResponse::MembershipComplete(renewal) = service
        .answer(
            endpoint,
            JoinTransportRequest::MembershipComplete(MembershipCompleteRequest {
                proof,
                admission: renewal,
            }),
            later_ns,
        )
        .await
    else {
        panic!("the host answers the slot's renewed membership");
    };
    assert_eq!(renewal.device_cert, renewed);
    assert_eq!(
        renewal.role,
        Role::Editor,
        "the same member, with its role"
    );
    member
        .renew_membership(workspace_id, &renewed, &renewal, later)
        .unwrap();

    {
        let hosted = workspaces.workspace(workspace).await.unwrap();
        let hosted = hosted.lock().await;
        let peer = hosted.peer();
        assert!(peer.certificates().contains(&renewed));
        assert!(!peer.certificates().contains(&first));
        peer.permissions(renewed.device_public_key, later)
            .map(|_| ())
            .unwrap();
    }
    member
        .with_current(workspace_id, |view| {
            assert_eq!(view.device(), &renewed);
            assert!(view.peer().certificates().contains(&renewed));
            Ok(())
        })
        .unwrap();
    // A stale certificate is refused after the renewal.
    assert!(matches!(
        membership(&first, 13).await,
        JoinTransportResponse::Error { .. }
    ));

    // The renewed membership is what the device starts with next time.
    drop(member);
    let member = open_file(&member_path).unwrap();
    member
        .with_current(workspace_id, |view| {
            assert_eq!(view.device(), &renewed);
            Ok(())
        })
        .unwrap();
    drop(member);
    server.shutdown().await;
}
