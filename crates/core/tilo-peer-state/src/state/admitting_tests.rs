//! A device admits itself: an invitation's redemption is written by the
//! device redeeming it and checked by every receiver from the invitation
//! itself, and a device certified by a member's root writes its own row. No
//! other device writes either in its place.
use super::*;
use crate::join::{Role, VerifiedRedemption};
use tilo_user_identity::sign_device_cert;

/// A device of the root seeded `root`, its key seeded `device`.
fn device(root: u8, device: u8) -> (SigningKey, DeviceCert) {
    let root = SigningKey::from_bytes(&[root; 32]);
    let key = SigningKey::from_bytes(&[device; 32]);
    let cert = crate::fixture::cert(
        &root,
        &key,
        tilo_user_identity::DeviceCapabilities::member(),
    );
    (key, cert)
}

/// `joiner` redeeming an invitation `issuer` signed with `issuer_key`.
fn redemption(
    peer: &StatePeer,
    issuer: &DeviceCert,
    issuer_key: &SigningKey,
    (key, joiner): &(SigningKey, DeviceCert),
    role: Role,
    nonce: u8,
    now: SystemTime,
) -> VerifiedRedemption {
    let signed = crate::fixture::invitation(peer, issuer_key, now, |grant| {
        grant.issuer = issuer.clone();
        grant.role = role;
        grant.nonce = [nonce; 16];
    });
    crate::fixture::redeem(&signed, (key, joiner), nonce, now)
}

/// The workspace's governance, as a fresh replica of the owner's receives it
/// from `peer`'s document.
fn received(peer: &StatePeer) -> crate::workspace::WorkspaceGovernance {
    let NeighbourMsg::SyncResp { changes, .. } = peer.workspace_message() else {
        panic!("workspace message is a SyncResp")
    };
    crate::workspace::governance_of(Some(&crate::workspace::candidate(None, &changes).unwrap()))
}

tilo_test_env::scenario! {
    fn a_device_is_admitted_only_by_itself;

    phase a_device_redeems_its_own_invitation_and_no_other_device_writes_it;
    {
        let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
        let owner = peer.owner_certificates()[0].clone();
        let (editor, user) = crate::admission_tests::add_editor(&mut peer, &owner_key, now);
        let editor_key = SigningKey::from_bytes(&[6; 32]);
        let guest = device(70, 71);
        let invited = redemption(&peer, &owner, &owner_key, &guest, Role::Viewer, 72, now);

        peer.governance_mut()
            .declare_member(user, crate::join::Role::Editor, true, None, &owner_key, now)
            .unwrap();
        for (who, key) in [("an administrator", &editor_key), ("the owner", &owner_key)] {
            let refused = peer
                .clone()
                .governance_mut()
                .admit_invited_member(&invited, key, now)
                .unwrap_err();
            assert!(refused.to_string().contains("written by the device it admits"), "{who}: {refused}");
        }
        assert!(
            peer.governance_mut()
                .admit_invited_member(&invited, &guest.0, now)
                .unwrap()
        );
        assert_eq!(
            peer.role(&guest.1.device_public_key, now).unwrap(),
            Role::Viewer
        );
        let governance = received(&peer);
        let logged = crate::state::StoredReceipt::decode(
            &governance.invitation_receipts[&hex::encode(invited.join().invite_id())][0],
        )
        .unwrap();
        assert_eq!(
            logged
                .invitation(|digest| invitation_receipts::part_in(&governance.invitation_parts, digest))
                .as_deref(),
            Some(invited.join().signed_invitation()),
            "the log keeps the invitation, its issuer's certificate named once"
        );
        assert_eq!(editor.user_public_key, user);

        // Spent: no other device comes in with it.
        let other = device(73, 74);
        let replay = redemption(&peer, &owner, &owner_key, &other, Role::Viewer, 72, now);
        assert_eq!(replay.join().invite_id(), invited.join().invite_id());
        assert!(
            peer.governance_mut()
                .admit_invited_member(&replay, &other.0, now)
                .unwrap_err()
                .to_string().contains("already redeemed")
        );
    }

    phase an_invitation_admits_only_what_its_issuer_could_invite;
    {
        let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
        let (editor, _) = crate::admission_tests::add_editor(&mut peer, &owner_key, now);
        let editor_key = SigningKey::from_bytes(&[6; 32]);
        let guest = device(75, 76);
        // An editor holds no invite: what they sign admits no one.
        let invited = redemption(&peer, &editor, &editor_key, &guest, Role::Viewer, 77, now);
        let refused = peer
            .governance_mut()
            .admit_invited_member(&invited, &guest.0, now)
            .unwrap_err();
        assert!(refused.to_string().contains("issuer may not invite"), "{refused}");
        assert!(peer.permissions(guest.1.device_public_key, now).is_err());
    }

    phase a_members_further_device_lists_itself_and_no_other_device_writes_it;
    {
        let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
        let (_, user) = crate::admission_tests::add_editor(&mut peer, &owner_key, now);
        let editor_key = SigningKey::from_bytes(&[6; 32]);
        // A member's second device writes its own row, for its root certifies
        // it as a member's; another member's device does not write it.
        let owner = peer.owner_certificates()[0].clone();
        let guest = device(82, 83);
        let invited = redemption(&peer, &owner, &owner_key, &guest, Role::Viewer, 84, now);
        peer.governance_mut()
            .admit_invited_member(&invited, &guest.0, now)
            .unwrap();
        let (further_key, further) = device(82, 85);
        let refused = peer
            .clone()
            .governance_mut()
            .admit_member_device(&further, &editor_key, now)
            .unwrap_err();
        assert!(refused.contains("no other device writes it in"), "{refused}");
        assert!(
            peer.governance_mut()
                .admit_member_device(&further, &further_key, now)
                .unwrap()
        );
        assert_eq!(
            peer.role(&further.device_public_key, now).unwrap(),
            Role::Viewer
        );
        assert!(
            !peer
                .governance_mut()
                .admit_member_device(&further, &further_key, now)
                .unwrap(),
            "admitted once"
        );
        // A stranger's device is no member's.
        let (stranger_key, stranger) = device(86, 87);
        assert!(
            peer.governance_mut()
                .admit_member_device(&stranger, &stranger_key, now)
                .is_err()
        );
        assert_ne!(user, stranger.user_public_key);
    }

    phase the_owners_next_change_forgets_an_expired_page_devices_row_and_keeps_admitted_ones;
    // A page's device certificate lasts an hour and a page certifies a fresh one
    // on every load: the owner's next change forgets an expired row nothing keeps,
    // and keeps every row that records an admission.
    {
        let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
        let owner = peer.owner_certificates()[0].clone();
        crate::admission_tests::add_editor(&mut peer, &owner_key, now);
        let hour = 3_600_000_000_000;
        let expires = |cert: &mut DeviceCert, root: u8| {
            cert.expires_at_ns = Some(now_ns(now).checked_add(hour).unwrap());
            sign_device_cert(cert, &SigningKey::from_bytes(&[root; 32])).unwrap();
        };

        // A visitor's person joins as a member with the Viewer role the host gives
        // visitors; its member device and the page device it certifies for a visit.
        let member = device(80, 81);
        let invited = redemption(&peer, &owner, &owner_key, &member, Role::Viewer, 82, now);
        peer.governance_mut()
            .admit_invited_member(&invited, &member.0, now)
            .unwrap();
        let (page_key, mut page) = device(80, 83);
        expires(&mut page, 80);
        peer.governance_mut()
            .admit_member_device(&page, &page_key, now)
            .unwrap();
        // A person the invitation admitted with a certificate that also expires:
        // their row records the admission, so it stays.
        let (invited_key, mut expiring_invitee) = device(84, 85);
        expires(&mut expiring_invitee, 84);
        let invitee = (invited_key, expiring_invitee.clone());
        let admitted = redemption(&peer, &owner, &owner_key, &invitee, Role::Viewer, 86, now);
        peer.governance_mut()
            .admit_invited_member(&admitted, &invitee.0, now)
            .unwrap();

        let rows = |peer: &StatePeer| received(peer).identities;
        let page_row = hex::encode(page.device_public_key);
        assert!(rows(&peer).contains_key(&page_row));

        // Expired, the page's device is in nobody's access at once, while its row waits for
        // the next change a device of the owner's or an administrator's signs.
        let later = now + std::time::Duration::from_secs(2 * 60 * 60);
        let access = peer.governance().member_list_access(later).unwrap();
        assert!(
            !access.member_devices.contains(&page.device_public_key),
            "access leaves the expired page device out"
        );
        assert!(
            rows(&peer).contains_key(&page_row),
            "no device prunes on its own"
        );

        // The owner's next change takes the expired row out with it.
        assert!(
            peer.governance_mut()
                .set_member_role(member.1.user_public_key, Role::Editor, &owner_key, later)
                .unwrap()
        );
        let after = rows(&peer);
        assert!(
            !after.contains_key(&page_row),
            "an expired page device's row is gone"
        );
        for kept in [
            owner.device_public_key,
            member.1.device_public_key,
            expiring_invitee.device_public_key,
        ] {
            assert!(after.contains_key(&hex::encode(kept)));
        }
        assert_eq!(
            peer.role(&member.1.device_public_key, later).unwrap(),
            Role::Editor
        );
    }
}

/// How a test changes an admission's log: the document, the receipt's key, the receipt as
/// written, and another redemption.
type Tamper = fn(&mut AutoCommit, &str, crate::state::StoredReceipt, &VerifiedRedemption);

/// What a receiver says to an administrator's admission of a guest, its
/// log changed by `tamper` before it is sent, in a change of the administrator's own: one that
/// keeps no operation, or, `signed`, one its operation naming the member list signs. The guest is
/// admitted only by the admission as written.
fn refusal_of_tampered_admission(signed: bool, tamper: Tamper) -> String {
    let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
    let (editor, user) = crate::admission_tests::add_editor(&mut peer, &owner_key, now);
    let editor_key = SigningKey::from_bytes(&[6; 32]);
    peer.governance_mut()
        .declare_member(user, crate::join::Role::Editor, true, None, &owner_key, now)
        .unwrap();
    // The guest's device admits itself as every device does — the rows its
    // operation names beside the receipt — and the administrator's device
    // changes what the log holds in the batch it carries.
    let guest = device(78, 79);
    let owner = peer.owner_certificates()[0].clone();
    let invited = redemption(&peer, &owner, &owner_key, &guest, Role::Editor, 80, now);
    let other = redemption(&peer, &owner, &owner_key, &guest, Role::Editor, 81, now);
    let before = (**peer.core.workspace_doc.as_ref().unwrap())
        .clone()
        .get_heads();
    let mut writer = peer.clone();
    writer
        .governance_mut()
        .admit_invited_member(&invited, &guest.0, now)
        .unwrap();
    let mut doc = (**writer.core.workspace_doc.as_ref().unwrap()).clone();
    let key = hex::encode(invited.join().invite_id());
    let receipt = crate::state::StoredReceipt::decode(
        &crate::workspace::invitation_receipts(&doc).unwrap()[&key][0],
    )
    .unwrap();
    doc.set_actor(automerge::ActorId::from(
        editor_key.verifying_key().to_bytes().to_vec(),
    ));
    tamper(&mut doc, &key, receipt, &other);
    if signed {
        let op = crate::members::SignedMembershipOp::signed(
            peer.workspace_id(),
            &editor,
            &editor_key,
            crate::members::heads_of(&doc, peer.workspace_id()),
            crate::fixture::ns(now),
            crate::members::MembershipOpCommand::Governance {
                rows: vec![crate::workspace::GovernanceRow::Identities],
            },
        )
        .unwrap();
        crate::members::op::tests_support::put_signed(&mut doc, &op, &editor_key);
    }
    crate::fixture::sign_pending(&mut doc, &editor_key);
    let changes = doc
        .get_changes(&before)
        .into_iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect();
    let workspace = peer.workspace_id().to_owned();
    let refused = peer
        .receive_from(
            crate::fixture::origin(&editor_key),
            NeighbourMsg::SyncResp { changes, workspace },
            now,
        )
        .unwrap_err()
        .to_string();
    assert!(peer.permissions(guest.1.device_public_key, now).is_err());
    refused
}

fn put_receipt(doc: &mut AutoCommit, key: &str, receipt: &crate::state::StoredReceipt) {
    let log = doc.get(ROOT, "invitation_receipts_v1").unwrap().unwrap().1;
    doc.put(
        &log,
        key,
        automerge::ScalarValue::Bytes(receipt.encode().unwrap()),
    )
    .unwrap();
}

fn put_part(doc: &mut AutoCommit, key: &str, bytes: Vec<u8>) {
    let parts = doc.get(ROOT, "invitation_parts_v1").unwrap().unwrap().1;
    doc.put(&parts, key, automerge::ScalarValue::Bytes(bytes))
        .unwrap();
}

/// A receiver refuses a member's admission whose log another device changed in the batch that
/// carries it: written apart from any operation, as no operation of its writer's signed it, and
/// signed by that device's own operation, for what it changed. One case per change.
#[test]
fn a_receiver_refuses_a_members_admission_whose_log_was_changed() {
    let cases: [(&str, &str, Tamper); 4] = [
        (
            "a receipt filed under one invitation that spells another",
            "names no invitation",
            |doc, key, mut receipt, other| {
                receipt.invitation = vec![invitation_receipts::Piece::Own(
                    other.join().signed_invitation().to_vec(),
                )];
                put_receipt(doc, key, &receipt);
            },
        ),
        (
            "a receipt whose own bytes were changed",
            "names no invitation",
            |doc, key, mut receipt, _| {
                let own = receipt
                    .invitation
                    .iter_mut()
                    .rev()
                    .find_map(|piece| match piece {
                        invitation_receipts::Piece::Own(bytes) => Some(bytes),
                        invitation_receipts::Piece::Shared(_) => None,
                    })
                    .unwrap();
                // The invitation's signature, at its end.
                let last = own.len() - 1;
                own[last] ^= 1;
                put_receipt(doc, key, &receipt);
            },
        ),
        (
            "a part changed under its digest",
            "part under another key",
            |doc, _, receipt, _| {
                let digest = *receipt.shared().next().expect("the issuer is named once");
                let parts = invitation_receipts::parts(doc).unwrap();
                let mut forged = invitation_receipts::part_in(&parts, &digest)
                    .unwrap()
                    .to_vec();
                forged[0] ^= 1;
                put_part(doc, &invitation_receipts::part_key(&digest), forged);
            },
        ),
        (
            "a part no receipt names",
            "no receipt of the batch names",
            |doc, _, _, other| {
                let stray = other.join().signed_invitation().to_vec();
                put_part(
                    doc,
                    &invitation_receipts::part_key(blake3::hash(&stray).as_bytes()),
                    stray,
                );
            },
        ),
    ];
    for (case, reason, tamper) in cases {
        let refused = refusal_of_tampered_admission(false, tamper);
        assert!(
            refused.contains("no operation of its writer signed"),
            "{case}, unsigned: {refused}"
        );
        let refused = refusal_of_tampered_admission(true, tamper);
        assert!(refused.contains(reason), "{case}, signed: {refused}");
    }
}

/// A device of the owner's that redeems an invitation comes in on its certificate: every copy
/// admits the change that records it even when the invitation had expired by the time the
/// change was written. Anyone else's expired invitation still admits nobody.
#[test]
fn an_owners_device_comes_in_on_an_expired_invitation_and_nobody_else_does() {
    let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
    let owner = peer.owner_certificates()[0].clone();
    let later = now + std::time::Duration::from_secs(60);
    let own = device(1, 90);
    let invited = redemption(&peer, &owner, &owner_key, &own, Role::Viewer, 91, now);
    let mut writer = peer.clone();
    assert!(
        writer
            .governance_mut()
            .admit_invited_member(&invited, &own.0, later)
            .unwrap()
    );
    let NeighbourMsg::SyncResp { changes, workspace } = writer.workspace_message() else {
        panic!("workspace message is a SyncResp")
    };
    peer.receive_from(
        TransportOrigin::ServerDelta(owner.device_public_key),
        NeighbourMsg::SyncResp { changes, workspace },
        later,
    )
    .unwrap();
    assert!(peer.permissions(own.1.device_public_key, later).is_ok());

    let guest = device(92, 93);
    let invited = redemption(&peer, &owner, &owner_key, &guest, Role::Viewer, 94, now);
    let refused = peer
        .clone()
        .governance_mut()
        .admit_invited_member(&invited, &guest.0, later)
        .unwrap_err();
    assert!(refused.to_string().contains("expired"), "{refused}");
}

/// The batch `key`'s device signs writing `listed`'s row onto `peer`'s member
/// list, put there by hand as a device that skips its own checks would: the
/// row, and the operation naming it under `key`'s device, in one change.
fn row_written_by(
    peer: &StatePeer,
    listed: &DeviceCert,
    key: &SigningKey,
    now: SystemTime,
) -> Vec<Vec<u8>> {
    let mut doc = peer.core.workspace_doc.clone().unwrap();
    let before = doc.get_heads();
    doc.set_actor(peer.workspace_actor_of(key));
    let row = DeviceRow {
        device_cert: listed.clone(),
        revocations: Vec::new(),
        admission: None,
        admissions: Vec::new(),
        delegate: None,
        workspace_delegations: Vec::new(),
        removed: false,
        entry: None,
        backup_runner: None,
    };
    let identities = doc.get(ROOT, "peer_identities_v1").unwrap().unwrap().1;
    doc.put(
        &identities,
        hex::encode(listed.device_public_key),
        automerge::ScalarValue::Bytes(row.encode().unwrap()),
    )
    .unwrap();
    peer.record_governance(
        &mut doc,
        vec![crate::workspace::GovernanceRow::Identities],
        key,
        now,
    )
    .unwrap();
    super::governance_writes::commit_governance(&mut doc, super::now_secs(now), None, key).unwrap();
    doc.get_changes(&before)
        .into_iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

/// A member's device forges the row of a further device of its own person
/// and sends it on through another person's server that holds the
/// workspace: the holder refuses it, and so does a member's copy the holder
/// hands it to, with the refusal of a change its writer may not make.
/// The forged device reaches nothing. The same row its own device signs is
/// taken in everywhere.
#[test]
fn every_receiver_refuses_a_row_one_device_writes_for_another() {
    let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
    let (editor, user) = crate::admission_tests::add_editor(&mut peer, &owner_key, now);
    let editor_key = SigningKey::from_bytes(&[6; 32]);
    assert_eq!(
        editor.device_public_key,
        editor_key.verifying_key().to_bytes()
    );
    let (holder_key, holder) = device(90, 91);
    let hint = tilo_workspace_join::sign_transport_hint(
        "iroh",
        "an address",
        holder,
        [3; 32],
        &holder_key,
    )
    .unwrap();
    assert!(
        peer.governance_mut()
            .author_keeping_device(&hint, &owner_key, now)
            .unwrap()
    );
    // A further device of the editor's own person, root 5.
    let further_key = SigningKey::from_bytes(&[77; 32]);
    let mut further = editor.clone();
    further.device_public_key = further_key.verifying_key().to_bytes();
    further.device_label = "further".into();
    sign_device_cert(&mut further, &SigningKey::from_bytes(&[5; 32])).unwrap();
    assert_eq!(further.user_public_key, user);

    let forged = row_written_by(&peer, &further, &editor_key, now);
    let refused = |receiver: &mut StatePeer, from: TransportOrigin| {
        let refusal = receiver
            .receive_from(
                from,
                NeighbourMsg::SyncResp {
                    changes: forged.clone(),
                    workspace: receiver.workspace_id().to_owned(),
                },
                now,
            )
            .unwrap_err();
        assert!(
            matches!(
                &refusal,
                crate::AdmissionError::Rejected {
                    reason: neighbour_wire::RefusalReason::Forbidden,
                    detail,
                } if detail.contains("writes its own row")
            ),
            "{refusal:?}"
        );
        assert!(
            receiver
                .permissions(further.device_public_key, now)
                .is_err(),
            "the forged device reaches nothing"
        );
        assert!(!receiver.certificates().contains(&further));
    };
    // The holder takes it live from the editor's device, and a member's copy
    // as the holder hands on what it kept, under the device that wrote it.
    let editor_device = editor.device_public_key;
    let mut on_holder = peer.clone();
    refused(&mut on_holder, TransportOrigin::ServerDelta(editor_device));
    let mut on_member = peer.clone();
    refused(
        &mut on_member,
        TransportOrigin::RetainedServerDelta(editor_device),
    );

    // The device signing its own row is taken in, handed on by the holder too.
    let own = row_written_by(&peer, &further, &further_key, now);
    let mut on_member = peer.clone();
    on_member
        .receive_from(
            TransportOrigin::RetainedServerDelta(further.device_public_key),
            NeighbourMsg::SyncResp {
                changes: own,
                workspace: peer.workspace_id().to_owned(),
            },
            now,
        )
        .unwrap();
    assert_eq!(
        on_member.role(&further.device_public_key, now).unwrap(),
        Role::Editor
    );
}

/// The batch that marks `device`'s row on `peer`'s member list removed, put there by hand as a
/// device that skips its own checks would: the mark written under `writer`'s actor, and an
/// operation naming the member list signed by `signer`'s device, in the same change or, `apart`,
/// in one of its own under `signer`'s actor, as builds before 77 wrote them.
fn removal_mark(
    peer: &StatePeer,
    device: [u8; 32],
    (writer, signer): (&SigningKey, &SigningKey),
    apart: bool,
    now: SystemTime,
) -> Vec<Vec<u8>> {
    let mut doc = peer.core.workspace_doc.clone().unwrap();
    let before = doc.get_heads();
    let key = hex::encode(device);
    let mut row =
        DeviceRow::decode(&crate::workspace::governance_of(Some(&doc)).identities[&key]).unwrap();
    row.removed = true;
    doc.set_actor(peer.workspace_actor_of(writer));
    let identities = doc.get(ROOT, "peer_identities_v1").unwrap().unwrap().1;
    doc.put(
        &identities,
        key,
        automerge::ScalarValue::Bytes(row.encode().unwrap()),
    )
    .unwrap();
    if apart {
        super::governance_writes::commit_governance(&mut doc, super::now_secs(now), None, writer)
            .unwrap();
        doc.set_actor(peer.workspace_actor_of(signer));
    }
    peer.record_governance(
        &mut doc,
        vec![crate::workspace::GovernanceRow::Identities],
        signer,
        now,
    )
    .unwrap();
    let signing = if apart { signer } else { writer };
    super::governance_writes::commit_governance(&mut doc, super::now_secs(now), None, signing)
        .unwrap();
    doc.get_changes(&before)
        .into_iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

/// A removal mark is a change only someone who may remove members makes, and only in the change
/// the device's own operation signs: every receiver refuses a mark an editor writes on another
/// person's device, and a mark on a device's own row that a member's device relays written apart
/// from that device's operation. The marked device stays one of the workspace's either way. A mark the device
/// signs itself on its own row is taken in, whoever relays it and whichever actor wrote it.
#[test]
fn every_receiver_refuses_a_forged_removal_mark() {
    use neighbour_wire::RefusalReason;
    let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
    let (editor, _) = crate::admission_tests::add_editor(&mut peer, &owner_key, now);
    let editor_key = SigningKey::from_bytes(&[6; 32]);
    assert_eq!(
        editor.device_public_key,
        editor_key.verifying_key().to_bytes()
    );
    let owner_device = owner_key.verifying_key().to_bytes();
    let refused = |changes: Vec<Vec<u8>>, from: [u8; 32], why: RefusalReason, marked: [u8; 32]| {
        let mut receiver = peer.clone();
        let refusal = receiver
            .receive_from(
                TransportOrigin::ServerDelta(from),
                NeighbourMsg::SyncResp {
                    changes,
                    workspace: receiver.workspace_id().to_owned(),
                },
                now,
            )
            .unwrap_err();
        assert_eq!(refusal.reason(), why, "{refusal:?}");
        assert!(
            receiver.permissions(marked, now).is_ok(),
            "the device the mark names stays one of the workspace's"
        );
        refusal
    };

    // An editor may not remove members: its mark on the owner's device is refused.
    let refusal = refused(
        removal_mark(&peer, owner_device, (&editor_key, &editor_key), false, now),
        editor.device_public_key,
        RefusalReason::Forbidden,
        owner_device,
    );
    assert!(
        refusal
            .to_string()
            .contains("is not the writer's to remove"),
        "{refusal:?}"
    );

    // The editor's mark on its own row written apart from the operation the editor signed, in a
    // whole copy the owner's device relays: the change that writes the row keeps no operation,
    // and its actor, the editor's own, says nothing of who wrote it.
    refused(
        removal_mark(
            &peer,
            editor.device_public_key,
            (&editor_key, &editor_key),
            true,
            now,
        ),
        owner_device,
        RefusalReason::Unsigned,
        editor.device_public_key,
    );

    // The editor's device signs the mark itself, as itself, and the owner's device relays it:
    // its mark on its own row is taken in from whichever device handed it on.
    let mut receiver = peer.clone();
    receiver
        .receive_from(
            TransportOrigin::ServerDelta(owner_device),
            NeighbourMsg::SyncResp {
                changes: removal_mark(
                    &peer,
                    editor.device_public_key,
                    (&editor_key, &editor_key),
                    false,
                    now,
                ),
                workspace: receiver.workspace_id().to_owned(),
            },
            now,
        )
        .expect("the editor's own signed mark is taken in from whoever relays it");
    assert!(
        crate::workspace::governance_of(receiver.core.workspace_doc.as_deref())
            .identities
            .get(&hex::encode(editor.device_public_key))
            .and_then(|row| DeviceRow::decode(row).ok())
            .is_some_and(|row| row.removed),
        "its row is marked as it wrote it"
    );

    // The same mark, signed by the editor's device but written under another device's actor, is
    // refused: a change's actor is the device that signed its operation.
    let other_key = SigningKey::from_bytes(&[88; 32]);
    refused(
        removal_mark(
            &peer,
            editor.device_public_key,
            (&other_key, &editor_key),
            false,
            now,
        ),
        owner_device,
        RefusalReason::Forbidden,
        editor.device_public_key,
    );
}

/// A device's genuine operation, put by another device in a change of its own beside a row the
/// operation did not sign, is refused by every receiver: an operation signs what its own change
/// wrote, and nothing else.
#[test]
fn a_genuine_operation_carried_beside_a_row_it_did_not_sign_is_refused() {
    let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
    let (editor, _) = crate::admission_tests::add_editor(&mut peer, &owner_key, now);
    let editor_key = SigningKey::from_bytes(&[6; 32]);
    let owner_device = owner_key.verifying_key().to_bytes();
    // The editor's genuine operation, put by the owner's device in a change of its own beside a
    // further row: the operation signed what its own change wrote, and nothing else.
    let genuine = removal_mark(
        &peer,
        editor.device_public_key,
        (&editor_key, &editor_key),
        false,
        now,
    );
    let change = automerge::Change::try_from(genuine[0].as_slice()).unwrap();
    let (op, _) = crate::members::op::writes_of(&change)
        .unwrap()
        .ops
        .remove(0);
    let mut doc = peer.core.workspace_doc.clone().unwrap();
    let before = doc.get_heads();
    doc.set_actor(peer.workspace_actor_of(&owner_key));
    let identities = doc.get(ROOT, "peer_identities_v1").unwrap().unwrap().1;
    for (device, removed) in [(editor.device_public_key, true), (owner_device, false)] {
        let key = hex::encode(device);
        let mut row =
            DeviceRow::decode(&crate::workspace::governance_of(Some(&doc)).identities[&key])
                .unwrap();
        row.removed = removed;
        row.device_cert.device_label = "renamed on the way".into();
        doc.put(
            &identities,
            key,
            automerge::ScalarValue::Bytes(row.encode().unwrap()),
        )
        .unwrap();
    }
    crate::members::put_op(&mut doc, &op).unwrap();
    super::governance_writes::commit_governance(&mut doc, super::now_secs(now), None, &owner_key)
        .unwrap();
    let carried = doc
        .get_changes(&before)
        .into_iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect();
    let mut receiver = peer.clone();
    let refusal = receiver
        .receive_from(
            TransportOrigin::ServerDelta(owner_device),
            NeighbourMsg::SyncResp {
                changes: carried,
                workspace: receiver.workspace_id().to_owned(),
            },
            now,
        )
        .unwrap_err();
    assert_eq!(
        refusal.reason(),
        neighbour_wire::RefusalReason::Unsigned,
        "{refusal:?}"
    );
    assert!(receiver.permissions(owner_device, now).is_ok());
}

/// A member's device answers a copy that fell behind with every change since that copy's heads,
/// as a link does: two devices' admissions, each finding its own redemption, and the owner's role
/// change come with the operations that signed them, and the copy holds the members and roles the
/// workspace does.
#[test]
fn an_honest_whole_copy_brings_a_copy_that_is_behind_up_to_date() {
    let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
    let (editor, _) = crate::admission_tests::add_editor(&mut peer, &owner_key, now);
    let mut behind = peer.clone();
    let heads = behind.workspace_heads().unwrap();
    // Each membership write is one change on the workspace, its rows and its operations together.
    let one_change = |peer: &mut StatePeer, write: &dyn Fn(&mut StatePeer)| {
        let at = peer.workspace_heads().unwrap();
        write(peer);
        assert_eq!(peer.workspace_changes_since(&at).len(), 1);
    };
    let (second, third) = (crate::fixture::device(7, 8), crate::fixture::device(9, 10));
    for (seed, (key, cert)) in [(8, &second), (10, &third)] {
        one_change(&mut peer, &|peer| {
            assert!(crate::fixture::join(
                peer,
                &owner_key,
                (key, cert),
                seed,
                now
            ));
        });
    }
    let (second, third) = (second.1, third.1);
    one_change(&mut peer, &|peer| {
        peer.governance_mut()
            .set_member_role(editor.user_public_key, Role::Moderator, &owner_key, now)
            .unwrap();
    });
    behind
        .receive_from(
            TransportOrigin::ServerDelta(editor.device_public_key),
            NeighbourMsg::SyncResp {
                changes: peer.workspace_changes_since(&heads),
                workspace: peer.workspace_id().to_owned(),
            },
            now,
        )
        .expect("the copy takes in what it missed");
    assert_eq!(
        crate::workspace::governance_of(behind.core.workspace_doc.as_deref()).identities,
        crate::workspace::governance_of(peer.core.workspace_doc.as_deref()).identities,
        "it holds every member the workspace holds"
    );
    let owner = owner_key.verifying_key().to_bytes();
    assert_eq!(
        behind.role(&editor.device_public_key, now).unwrap(),
        Role::Moderator
    );
    for device in [owner, second.device_public_key, third.device_public_key] {
        assert_eq!(
            behind.role(&device, now).unwrap(),
            peer.role(&device, now).unwrap()
        );
    }
}

/// A copy that answers with its whole workspace hands on several devices'
/// own rows at once, each signed by the device it lists: every one is judged
/// under its own device's operation, and all are taken in. One operation in
/// such a batch writing another device's row is still refused, by name.
#[test]
fn a_batch_of_several_devices_own_rows_is_taken_in_and_a_forged_one_is_not() {
    let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
    let (editor, user) = crate::admission_tests::add_editor(&mut peer, &owner_key, now);
    let owner = peer.owner_certificates()[0].device_public_key;
    // Further devices of the editor's own person, root 5.
    let further = |seed: u8, label: &str| {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let mut cert = editor.clone();
        cert.device_public_key = key.verifying_key().to_bytes();
        cert.device_label = label.into();
        sign_device_cert(&mut cert, &SigningKey::from_bytes(&[5; 32])).unwrap();
        assert_eq!(cert.user_public_key, user);
        (key, cert)
    };
    let (first_key, first) = further(77, "first");
    let (second_key, second) = further(78, "second");
    // The batch of `second_writer`'s row for `second` written on top of
    // `first`'s own row, as one answer from the owner's whole copy.
    let batch = |second_writer: &SigningKey| {
        let mut changes = row_written_by(&peer, &first, &first_key, now);
        let mut writer = peer.clone();
        writer
            .receive_from(
                TransportOrigin::RetainedServerDelta(first.device_public_key),
                NeighbourMsg::SyncResp {
                    changes: changes.clone(),
                    workspace: peer.workspace_id().to_owned(),
                },
                now,
            )
            .unwrap();
        changes.extend(row_written_by(&writer, &second, second_writer, now));
        NeighbourMsg::SyncResp {
            changes,
            workspace: peer.workspace_id().to_owned(),
        }
    };

    let mut receiver = peer.clone();
    receiver
        .receive_from(
            TransportOrigin::RetainedServerDelta(owner),
            batch(&second_key),
            now,
        )
        .unwrap();
    for device in [&first, &second] {
        assert_eq!(
            receiver.role(&device.device_public_key, now).unwrap(),
            Role::Editor
        );
    }

    let mut receiver = peer.clone();
    let refusal = receiver
        .receive_from(
            TransportOrigin::RetainedServerDelta(owner),
            batch(&first_key),
            now,
        )
        .unwrap_err();
    let named = format!(
        "device {} writes its own row",
        hex::encode(second.device_public_key)
    );
    assert!(
        matches!(
            &refusal,
            crate::AdmissionError::Rejected {
                reason: neighbour_wire::RefusalReason::Forbidden,
                detail,
            } if detail.contains(&named)
        ),
        "{refusal:?}"
    );
    assert!(receiver.permissions(second.device_public_key, now).is_err());
    assert!(receiver.permissions(first.device_public_key, now).is_err());
}

/// An owner invitation's grant hands out the owner's place: only a device of the workspace's
/// owner admits one, and a build that predates them reads the same bytes as an invitation at a
/// role no admission hands out, refusing it from every issuer.
#[test]
fn only_an_owners_device_hands_the_workspace_over() {
    let (mut owner_copy, owner_key, _, _, now) = crate::admission_tests::seeded();
    let workspace = owner_copy.workspace_id().to_owned();
    let (admin_key, _, admin) =
        crate::admission_tests::add_member_with(&mut owner_copy, &owner_key, now, 51, 52);
    owner_copy
        .governance_mut()
        .declare_member(admin, Role::Editor, true, None, &owner_key, now)
        .unwrap();
    let stranger = device(53, 54);
    let admin_cert = crate::fixture::certificate_of(&owner_copy, &admin_key);
    let redemption = redemption(
        &owner_copy,
        &admin_cert,
        &admin_key,
        &stranger,
        Role::Owner,
        55,
        now,
    );
    let governance = vec![postcard::to_stdvec(&owner_copy.workspace_message()).unwrap()];
    let refused = crate::own_admission::own_admission(
        &workspace,
        &governance,
        &redemption,
        None,
        &stranger.0,
        now,
    )
    .expect_err("an administrator's device admits nobody as the workspace's owner");
    assert!(
        refused.to_string().contains("who is not its owner"),
        "an owner invitation is only the owner's: {refused}"
    );
    let policy = owner_copy.governance().member_policy().unwrap();
    let at = tilo_action_policy::Context::at_time(now);
    for issuer in [admin, owner_copy.owner()] {
        let authority = policy.person_on_device(&hex::encode(issuer), false);
        assert_eq!(
            policy.check_admission(&authority, Role::Owner, &at, false),
            Err(tilo_action_policy::Refusal::OwnerRole),
            "an owner-role grant admits nobody as a member"
        );
    }
}

/// The workspace the person's own device founds names that person its owner and a member, and the
/// founding device a device of theirs: what a further device of theirs is admitted by, the
/// layout's gate and the workspace's own alike.
#[test]
fn a_founded_workspace_names_its_owner_a_member_and_its_founder_their_device() {
    let (founder_key, founder) = device(7, 1);
    let person = hex::encode(founder.user_public_key);
    let workspace = uuid::Uuid::new_v4().to_string();
    let now = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let seed = crate::workspace_seed(
        &workspace,
        (&founder, &founder_key),
        std::slice::from_ref(&founder),
        "Studio",
        now,
    )
    .expect("a workspace seed");
    let mut peer = StatePeer::new(
        &workspace,
        founder.clone(),
        vec![founder.clone()],
        tilo_user_identity::RevocationList::new(),
        now,
    )
    .expect("the owner's replica");
    peer.install_seed(seed, std::sync::Arc::new(founder_key), now)
        .expect("the seed is taken in");
    let list = peer
        .governance()
        .member_list(now)
        .expect("the member list reads");
    assert!(
        list.members
            .iter()
            .any(|member| !member.removed && member.id.person_id() == Some(person.as_str())),
        "the owner is a member by their root: {list:?}"
    );
    let access = peer
        .governance()
        .member_list_access(now)
        .expect("the access reads");
    assert!(
        access.member_devices.contains(&founder.device_public_key),
        "the founding device is a device of theirs"
    );
}

/// A workspace whose history holds a device's row and its operation in two changes, as every
/// governance write was made before they were one, opens again with the members it had: what a
/// copy admitted when it arrived is not judged again when it opens. The same history arriving now
/// is refused, as no operation signed the row's change.
#[test]
fn a_workspace_whose_rows_and_operations_were_written_apart_opens_with_its_members() {
    let (mut peer, owner_key, _, _, now) = crate::admission_tests::seeded();
    let (editor, _) = crate::admission_tests::add_editor(&mut peer, &owner_key, now);
    let editor_key = SigningKey::from_bytes(&[6; 32]);
    // The editor's mark on its own row, and the operation naming it, each a change of its own.
    let written_apart = removal_mark(
        &peer,
        editor.device_public_key,
        (&editor_key, &editor_key),
        true,
        now,
    );
    assert_eq!(
        written_apart.len(),
        2,
        "the row and the operation are two changes"
    );
    let refusal = peer
        .clone()
        .receive_from(
            TransportOrigin::ServerDelta(editor.device_public_key),
            NeighbourMsg::SyncResp {
                changes: written_apart.clone(),
                workspace: peer.workspace_id().to_owned(),
            },
            now,
        )
        .unwrap_err();
    assert_eq!(refusal.reason(), neighbour_wire::RefusalReason::Unsigned);
    // Taken in as an older build took it.
    let taken =
        crate::workspace::candidate(peer.core.workspace_doc.as_deref(), &written_apart).unwrap();
    peer.core.workspace_doc = Some(taken.into());
    let had = crate::workspace::governance_of(peer.core.workspace_doc.as_deref());
    assert!(
        DeviceRow::decode(&had.identities[&hex::encode(editor.device_public_key)])
            .unwrap()
            .removed
    );
    let opened = crate::fixture::restored(&peer, now).expect("the workspace opens again");
    assert_eq!(
        crate::workspace::governance_of(opened.core.workspace_doc.as_deref()).identities,
        had.identities,
        "it has every member it had"
    );
    let owner = owner_key.verifying_key().to_bytes();
    assert_eq!(opened.role(&owner, now).unwrap(), Role::Owner);
}

/// A device at a peer protocol version before the oldest this one works with, which wrote a
/// device's row and the operation naming it as two changes, is admitted to nothing.
#[test]
fn a_device_below_the_oldest_peer_protocol_is_admitted_to_nothing() {
    let (mut receiver, _, _, _, now) = crate::admission_tests::seeded();
    let (_, stranger) = device(40, 41);
    let refusal = receiver
        .receive_from(
            TransportOrigin::ServerDelta(stranger.device_public_key),
            NeighbourMsg::IdentityHello {
                protocol: neighbour_wire::OLDEST_PEER_PROTOCOL_VERSION - 1,
                cert: Box::new(stranger.clone()),
                revocations: Vec::new(),
            },
            now,
        )
        .unwrap_err();
    assert!(
        refusal.to_string().contains("speaks peer protocol"),
        "{refusal:?}"
    );
    assert!(!receiver.certificates().contains(&stranger));
}
