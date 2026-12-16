//! A replica built from a join's answer takes the workspace's roster as the
//! workspace's evidence: a guest whose certificate expired since is still in it,
//! and is still refused whenever it acts.
use super::*;
use tilo_user_identity::{DeviceCapabilities, sign_device_cert};

const WORKSPACE: &str = "6f1c2b9e-0d4a-4c1e-9b7a-2f3d1e5c8a90";

fn certificate(root: &SigningKey, device: &SigningKey, expires_at_ns: Option<u64>) -> DeviceCert {
    let mut certificate = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: device.verifying_key().to_bytes(),
        device_label: "device".into(),
        capabilities: DeviceCapabilities::member(),
        issued_at_ns: 1,
        expires_at_ns,
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut certificate, root).unwrap();
    certificate
}

tilo_test_env::scenario! {
    fn a_joined_replica_decides_by_the_governance_it_was_given;

    phase a_joined_replica_keeps_a_guest_whose_certificate_expired_and_refuses_it_still;
    {
        let now = SystemTime::now();
        let host_root = SigningKey::from_bytes(&[1; 32]);
        let authority = certificate(&host_root, &SigningKey::from_bytes(&[2; 32]), None);
        // A guest's device, certified for an hour that has passed.
        let guest_device = SigningKey::from_bytes(&[4; 32]);
        let guest = certificate(
            &SigningKey::from_bytes(&[3; 32]),
            &guest_device,
            Some(now_ns(now) - 1),
        );
        let member = certificate(
            &SigningKey::from_bytes(&[5; 32]),
            &SigningKey::from_bytes(&[6; 32]),
            None,
        );
        let roster = vec![authority.clone(), guest.clone(), member.clone()];

        assert!(
            StatePeer::new(
                WORKSPACE,
                authority.clone(),
                roster.clone(),
                RevocationList::new(),
                now
            )
            .is_err(),
            "a replica the device builds itself admits only current certificates"
        );
        let peer = StatePeer::joined(WORKSPACE, authority, roster, RevocationList::new(), now)
            .expect("the workspace's roster is its evidence, an expired guest included");
        assert!(
            peer.certificate(&guest.device_public_key, now).is_err(),
            "the expired guest's expiry is still checked when it is used"
        );
        assert!(matches!(
            peer.certificate(&member.device_public_key, now),
            Ok(cert) if cert == &member
        ));
    }

    phase a_joined_replica_refuses_an_expired_authority_or_a_forged_roster_certificate;
    {
        let now = SystemTime::now();
        let host_root = SigningKey::from_bytes(&[1; 32]);
        let host_device = SigningKey::from_bytes(&[2; 32]);
        let expired_authority = certificate(&host_root, &host_device, Some(now_ns(now) - 1));
        assert!(
            StatePeer::joined(
                WORKSPACE,
                expired_authority.clone(),
                vec![expired_authority],
                RevocationList::new(),
                now,
            )
            .is_err(),
            "the governing authority must be valid now"
        );

        let authority = certificate(&host_root, &host_device, None);
        let mut forged = certificate(
            &SigningKey::from_bytes(&[3; 32]),
            &SigningKey::from_bytes(&[4; 32]),
            Some(now_ns(now) - 1),
        );
        forged.device_label = "someone else".into();
        assert!(
            StatePeer::joined(
                WORKSPACE,
                authority.clone(),
                vec![authority, forged],
                RevocationList::new(),
                now,
            )
            .is_err(),
            "a roster certificate's signature is checked"
        );
    }

    phase a_joined_replica_takes_the_workspaces_owner_from_its_governance;
    // The device that answers a join need not be a device of the owner's: the
    // workspace's governance names who owns it, and every device that holds
    // the workspace settles it there.
    {
        let now = SystemTime::now();
        let owner = certificate(
            &SigningKey::from_bytes(&[11; 32]),
            &SigningKey::from_bytes(&[12; 32]),
            None,
        );
        let member = certificate(
            &SigningKey::from_bytes(&[13; 32]),
            &SigningKey::from_bytes(&[14; 32]),
            None,
        );
        let roster = vec![owner.clone(), member.clone()];
        // The owner lets the member in: the governance lists the device that
        // takes it in under a person holding a role.
        let owner_key = SigningKey::from_bytes(&[12; 32]);
        let mut owner_copy = StatePeer::new(
            WORKSPACE,
            owner.clone(),
            roster.clone(),
            RevocationList::new(),
            now,
        )
        .unwrap();
        crate::fixture::found(
            &mut owner_copy,
            (&owner_key, &owner),
            std::slice::from_ref(&owner),
            Vec::new(),
            now,
        );
        owner_copy
            .governance_mut()
            .declare_member(
                member.user_public_key,
                crate::join::Role::Editor,
                false,
                None,
                &owner_key,
                now,
            )
            .unwrap();
        // The member's device signs its own row on the governance it was let into: what the
        // device a newcomer joins through signed there is what anchors the workspace on it.
        let own_row = crate::own_admission::further_device_row(
            WORKSPACE,
            &[postcard::to_stdvec(&owner_copy.workspace_message()).unwrap()],
            &member,
            &SigningKey::from_bytes(&[14; 32]),
            now,
        )
        .unwrap();
        owner_copy
            .receive_from(
                TransportOrigin::RetainedServerDelta(member.device_public_key),
                NeighbourMsg::SyncResp {
                    changes: own_row,
                    workspace: WORKSPACE.into(),
                },
                now,
            )
            .unwrap();
        let NeighbourMsg::SyncResp { changes, .. } = owner_copy.workspace_message() else {
            panic!("the workspace's governance is a SyncResp")
        };
        let mut peer = StatePeer::joined(
            WORKSPACE,
            member.clone(),
            roster,
            RevocationList::new(),
            now,
        )
        .unwrap();
        peer.receive_from(
            TransportOrigin::RetainedServerDelta(member.device_public_key),
            NeighbourMsg::SyncResp {
                changes,
                workspace: WORKSPACE.into(),
            },
            now,
        )
        .unwrap();
        assert_eq!(
            peer.governance().owner_user_public_key(),
            owner.user_public_key,
            "the workspace's owner is the one its governance names"
        );
    }

    phase a_relayed_document_is_decided_by_the_workspaces_governance_without_being_taken_in;
    {
        let (mut peer, _, member, _, now) = crate::admission_tests::seeded();
        let held = peer.document("test.app", "tab:1").unwrap();
        let message = peer
            .publication_mut()
            .publish_document("test.app", "tab:1", held.clone(), &member, now)
            .unwrap();
        let author = member.verifying_key().to_bytes();
        assert_eq!(
            peer.decide_relayed_document(TransportOrigin::ServerDelta(author), &message, now),
            Ok(true)
        );
        assert_eq!(
            peer.document("test.app", "tab:1"),
            Some(held),
            "deciding takes nothing in"
        );
        assert!(
            peer.decide_relayed_document(TransportOrigin::ServerDelta([9; 32]), &message, now)
                .is_err(),
            "a write is its relaying device's own"
        );
        let mut tampered = message;
        if let NeighbourMsg::AppDocument { envelope, .. } = &mut tampered {
            envelope.payload.push(0);
        }
        assert!(
            peer.decide_relayed_document(TransportOrigin::ServerDelta(author), &tampered, now)
                .is_err(),
            "its signature is checked"
        );
    }
}
