use crate::StatePeer;
use crate::certified::{IntentRecord, now_ns};
use crate::join::{self, InviteGrant, JoinChallenge, JoinCompleteRequest, Role};
use crate::join::{JoinBootstrap, JoinTransportRequest, TransportHint, VerifiedJoin};
use crate::owner::VerifiedNativeEnrollmentIntent;
use ed25519_dalek::SigningKey;
use std::time::{Duration, SystemTime};
use tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1;
use tilo_desktop_model::WorkspaceId;
use tilo_user_identity::DeviceCert;
use tilo_user_identity::RevocationList;

use crate::fixture::member_cert;
fn actual_redemption() -> (
    VerifiedJoin,
    JoinCompleteRequest,
    JoinBootstrap,
    DeviceCert,
    TransportHint,
    SystemTime,
) {
    actual_redemption_at(SystemTime::now())
}

#[allow(
    clippy::too_many_lines,
    reason = "one linear invite-to-bootstrap redemption fixture; splitting it would scatter the \
              protocol steps each assertion depends on"
)]
fn actual_redemption_at(
    now: SystemTime,
) -> (
    VerifiedJoin,
    JoinCompleteRequest,
    JoinBootstrap,
    DeviceCert,
    TransportHint,
    SystemTime,
) {
    let ns = crate::fixture::ns(now);
    let owner_copy_key = SigningKey::from_bytes(&[71; 32]);
    let owner_copy = member_cert(&SigningKey::from_bytes(&[72; 32]), &owner_copy_key, "Host");
    let device_key = SigningKey::from_bytes(&[73; 32]);
    let device = member_cert(
        &SigningKey::from_bytes(&[74; 32]),
        &device_key,
        "Joining device",
    );
    let workspace = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let workspace_id = tilo_server_protocol::WorkspaceId::parse(workspace).unwrap();
    let hint = WorkspaceDeviceHintV1 {
        version: 1,
        holds_keys: true,
        runs_work: false,
        takes_members_work: false,
        label: String::new(),
        cloud: false,
        origin: None,
        workspace_id,
        endpoint_addr: iroh_base::EndpointAddr::new(
            iroh_base::EndpointId::from_bytes(&owner_copy.device_public_key).unwrap(),
        ),
        user_public_key: owner_copy.user_public_key,
        device_certificate: owner_copy.clone(),
        packet_relay_url: "https://relay.invalid".into(),
    }
    .transport_hint(&owner_copy_key)
    .unwrap();
    let signed = join::issue_invitation(
        InviteGrant {
            workspace_id,
            issuer: owner_copy.clone(),
            role: Role::Editor,
            nonce: [75; 16],
            recipient_user_public_key: Some(device.user_public_key),
            invitee_name: Some("Guest".into()),
            expires_at_ns: ns.checked_add(60_000_000_000).unwrap(),
            transport: vec![hint.clone()],
        },
        &owner_copy_key,
    )
    .unwrap();
    let join = join::decode_and_verify_invitation(
        &signed,
        Some(device.user_public_key),
        &RevocationList::new(),
        ns,
    )
    .unwrap();
    let challenge = JoinChallenge::new(
        &join,
        &device,
        [76; 32],
        [77; 32],
        ns.checked_add(30_000_000_000).unwrap(),
        ns,
    )
    .unwrap();
    let proof = join::sign_join_proof(challenge.clone(), &device_key).unwrap();
    let redemption =
        join::verify_join_proof(&proof, &challenge, &device, &RevocationList::new(), ns).unwrap();
    let mut peer = StatePeer::new(
        workspace,
        owner_copy.clone(),
        vec![owner_copy.clone()],
        RevocationList::new(),
        now,
    )
    .unwrap();
    crate::fixture::found(
        &mut peer,
        (&owner_copy_key, &owner_copy),
        std::slice::from_ref(&owner_copy),
        vec![],
        now,
    );
    assert!(
        peer.governance_mut()
            .admit_invited_member(&redemption, &device_key, now)
            .unwrap()
    );
    let bootstrap = JoinBootstrap {
        version: 1,
        invite_id: join.invite_id(),
        device_cert: device.clone(),
        role: Role::Editor,
        workspace_id,
        host: owner_copy,
        certified_roster: peer.certificates(),
        revocations: peer.revocations(),
        records: peer.rows(),
        governance_messages: vec![postcard::to_stdvec(&peer.workspace_message()).unwrap()],
        generation: 1,
    };
    (
        join,
        // The test admits the device itself and builds the bootstrap.
        JoinCompleteRequest {
            proof,
            admission: Vec::new(),
        },
        bootstrap,
        device,
        hint,
        now,
    )
}

tilo_test_env::scenario! {
    fn native_enrollment_retains_exactly_what_it_verified;

    phase native_enrollment_retains_actual_verified_redemption_and_governance;
    {
        let (join, complete, bootstrap, device, hint, now) = actual_redemption();
        let intent = VerifiedNativeEnrollmentIntent::from_proof(
            join.clone(),
            complete,
            device.clone(),
            hint.clone(),
            now,
        )
        .unwrap();
        let (_directory, owner) = pending_owner();
        let id = owner.prepare_enrollment_into(&intent, None, now).unwrap();
        let enrolled = crate::owner::testing::finalize(intent, id, bootstrap.clone()).unwrap();
        assert_eq!(enrolled.verified_join(), &join);
        assert_eq!(enrolled.bootstrap(), &bootstrap);
        assert_eq!(enrolled.local_device(), &device);
        assert_eq!(enrolled.transport_hint(), &hint);
    }

    phase native_enrollment_refuses_bootstrap_scope_and_identity_substitution;
    {
        for change in 0..6 {
            let (join, complete, mut bootstrap, device, hint, now) = actual_redemption();
            match change {
                0 => bootstrap.invite_id[0] ^= 1,
                1 => bootstrap.workspace_id = WorkspaceId::from_u128(1),
                2 => bootstrap.host = bootstrap.device_cert.clone(),
                3 => bootstrap.device_cert = bootstrap.host.clone(),
                4 => bootstrap.role = Role::Viewer,
                _ => bootstrap.generation = 0,
            }
            let intent =
                VerifiedNativeEnrollmentIntent::from_proof(join, complete, device, hint, now).unwrap();
            let (_directory, owner) = pending_owner();
            let id = owner.prepare_enrollment_into(&intent, None, now).unwrap();
            assert!(crate::owner::testing::finalize(intent, id, bootstrap).is_err());
        }
    }

    phase native_enrollment_retains_exact_complete_bytes_and_rejects_tampering;
    {
        let (join, complete, _, device, hint, now) = actual_redemption();
        let exact = postcard::to_stdvec(&JoinTransportRequest::Complete(complete.clone())).unwrap();
        let intent =
            VerifiedNativeEnrollmentIntent::from_proof(join, complete, device, hint, now).unwrap();
        let saved = intent.durable_bytes().unwrap();
        let restored = VerifiedNativeEnrollmentIntent::restore(&saved).unwrap();
        assert_eq!(restored.complete_bytes(), exact);
        assert_eq!(restored.proof_digest(), intent.proof_digest());
        let (_directory, owner) = pending_owner();
        let id = owner.prepare_enrollment_into(&intent, None, now).unwrap();
        let stored = owner
            .pending_enrollment(intent.workspace())
            .unwrap()
            .unwrap();
        assert_eq!(stored.id(), &id);
        assert_eq!(stored.intent_bytes(), saved);
        let mut record: IntentRecord = postcard::from_bytes(&saved).unwrap();
        let mut request: JoinTransportRequest = postcard::from_bytes(&record.complete).unwrap();
        if let JoinTransportRequest::Complete(value) = &mut request {
            value.proof.signature[0] ^= 1;
        }
        record.complete = postcard::to_stdvec(&request).unwrap();
        assert!(
            VerifiedNativeEnrollmentIntent::restore(&postcard::to_stdvec(&record).unwrap()).is_err()
        );
    }

    phase native_enrollment_uncertain_complete_survives_challenge_expiry_exactly;
    {
        let prepared = SystemTime::now() - Duration::from_secs(120);
        let (join, complete, _, device, hint, _) = actual_redemption_at(prepared);
        assert!(complete.proof.challenge.expires_at_ns < now_ns(SystemTime::now()).unwrap());
        let intent =
            VerifiedNativeEnrollmentIntent::from_proof(join, complete, device, hint, prepared).unwrap();
        let saved = intent.durable_bytes().unwrap();
        let restored = VerifiedNativeEnrollmentIntent::restore(&saved).unwrap();
        assert_eq!(restored.complete_bytes(), intent.complete_bytes());
        assert_eq!(restored.durable_bytes().unwrap(), saved);
    }

    phase a_device_address_signed_with_the_retired_moderation_field_still_reads;
    {
        // A workspace's device said whether it ran the workspace's moderation bot until the bot
        // was retired; the addresses devices signed then are kept in its membership.
        let (_, _, _, _, hint, _) = actual_redemption();
        let mut fields: serde_json::Value = serde_json::from_str(&hint.opaque_json).unwrap();
        fields["moderates"] = serde_json::Value::Bool(false);
        let host_key = SigningKey::from_bytes(&[71; 32]);
        let signed = tilo_workspace_join::sign_transport_hint(
            hint.kind.clone(),
            fields.to_string(),
            hint.host.clone(),
            hint.service_public_key,
            &host_key,
        )
        .unwrap();
        let read = WorkspaceDeviceHintV1::from_transport_hint(&signed).unwrap();
        assert_eq!(
            read,
            WorkspaceDeviceHintV1::from_transport_hint(&hint).unwrap()
        );
    }
}

fn pending_owner() -> (tempfile::TempDir, crate::owner::DeviceWorkspaces) {
    let directory = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let owner = crate::owner::open_file(&directory.path().join("joined-workspaces.json")).unwrap();
    (directory, owner)
}
