//! A member's renewed certificate keeps the device the same member: its
//! role stays, and only its person's root renews it.
use crate::StatePeer;
use crate::admission_tests::seeded;
use crate::join::Role;
use ed25519_dalek::SigningKey;
use tilo_user_identity::{DeviceCapabilities, DeviceCert, sign_device_cert};
use web_time::{Duration, SystemTime};

use crate::fixture::member_cert_with;
const SECOND: u64 = 1_000_000_000;

fn cert(root: &SigningKey, device: &SigningKey, issued: u64, expires: Option<u64>) -> DeviceCert {
    member_cert_with(root, device, "Editor", issued, expires)
}

/// Admit `member` into `peer` as an Editor, through the owner's
/// invitation, at `at`.
fn admit(
    peer: &mut StatePeer,
    authority: &SigningKey,
    member: &DeviceCert,
    device: &SigningKey,
    at: SystemTime,
) {
    assert!(crate::fixture::join(
        peer,
        authority,
        (device, member),
        53,
        at
    ));
}

/// A workspace with an Editor whose certificate lasted from 1000s to 1500s, now
/// at 2000s expired; and a renewal of it the person's root issued at 1900s.
struct Fixture {
    peer: StatePeer,
    authority: SigningKey,
    root: SigningKey,
    device: SigningKey,
    held: DeviceCert,
    renewed: DeviceCert,
    now: SystemTime,
}

fn fixture() -> Fixture {
    fixture_of(&DeviceCapabilities::member())
}

/// [`fixture`], its Editor's certificates granting `capabilities`.
fn fixture_of(capabilities: &DeviceCapabilities) -> Fixture {
    let (mut peer, authority, _, _, now) = seeded();
    let root = SigningKey::from_bytes(&[5; 32]);
    let device = SigningKey::from_bytes(&[6; 32]);
    let granting = |mut cert: DeviceCert| {
        cert.capabilities = capabilities.clone();
        sign_device_cert(&mut cert, &root).unwrap();
        cert
    };
    let held = granting(cert(&root, &device, 1000 * SECOND, Some(1500 * SECOND)));
    admit(
        &mut peer,
        &authority,
        &held,
        &device,
        SystemTime::UNIX_EPOCH
            .checked_add(Duration::from_secs(1200))
            .unwrap(),
    );
    let renewed = granting(cert(&root, &device, 1900 * SECOND, Some(2900 * SECOND)));
    Fixture {
        peer,
        authority,
        root,
        device,
        held,
        renewed,
        now,
    }
}

tilo_test_env::scenario! {
    fn a_certificate_is_renewed_only_by_a_later_one_of_its_root_and_role;

    phase a_renewed_certificate_takes_the_place_of_the_expired_one_and_keeps_the_role;
    {
        let Fixture {
            mut peer,
            authority,
            device,
            held,
            renewed,
            now,
            ..
        } = fixture();
        assert!(
            peer.permissions(held.device_public_key, now).is_err(),
            "an expired certificate acts in nothing"
        );
        assert_eq!(
            peer.governance().renewal_of(&renewed, now).unwrap(),
            Some(held.clone())
        );

        assert!(
            peer.governance_mut()
                .renew_member_certificate(&renewed, &authority, now)
                .is_err(),
            "no other device renews a device's certificate"
        );
        assert!(
            peer.governance_mut()
                .renew_member_certificate(&renewed, &device, now)
                .unwrap()
        );

        assert!(peer.certificates().contains(&renewed));
        assert!(!peer.certificates().contains(&held));
        assert_eq!(
            peer.role(&device.verifying_key().to_bytes(), now).unwrap(),
            Role::Editor,
            "the same member, with the same role"
        );
        assert_eq!(peer.governance().renewal_of(&renewed, now).unwrap(), None);
        assert!(
            !peer
                .governance_mut()
                .renew_member_certificate(&renewed, &device, now)
                .unwrap(),
            "renewing again changes nothing"
        );
    }

    phase a_copy_takes_in_the_renewal_its_device_signed;
    {
        // Another copy, holding the certificate that ran out, takes in the row the device signed
        // under its renewed one as the device serving the workspace sends it: the renewal is
        // judged by the row it writes.
        let Fixture {
            mut peer,
            authority,
            device,
            renewed,
            now,
            ..
        } = fixture();
        let mut copy = peer.clone();
        let heads = peer.workspace_heads().unwrap();
        assert!(
            peer.governance_mut()
                .renew_member_certificate(&renewed, &device, now)
                .unwrap()
        );
        let changes = peer.workspace_changes_since(&heads);
        copy.receive_from(
            crate::fixture::origin(&authority),
            neighbour_wire::NeighbourMsg::SyncResp {
                changes,
                workspace: crate::fixture::WORKSPACE.to_owned(),
            },
            now,
        )
        .expect("the renewal is taken in under the row it writes");
        assert!(copy.certificates().contains(&renewed));
    }

    phase a_certificate_from_another_root_is_not_a_renewal;
    {
        let Fixture {
            mut peer,
            device,
            now,
            ..
        } = fixture();
        let stranger = SigningKey::from_bytes(&[9; 32]);
        let forged = cert(&stranger, &device, 1900 * SECOND, Some(2900 * SECOND));
        assert!(peer.governance().renewal_of(&forged, now).is_err());
        assert!(
            peer.governance_mut()
                .renew_member_certificate(&forged, &device, now)
                .is_err()
        );
    }

    phase an_older_certificate_is_refused_after_a_newer_one;
    {
        let Fixture {
            mut peer,
            root,
            device,
            held,
            renewed,
            now,
            ..
        } = fixture();
        peer.governance_mut()
            .renew_member_certificate(&renewed, &device, now)
            .unwrap();
        // The certificate it replaced, and one issued between the two.
        let between = cert(&root, &device, 1800 * SECOND, Some(2800 * SECOND));
        for stale in [&held, &between] {
            let refused = peer.governance().renewal_of(stale, now).unwrap_err();
            assert!(refused.contains("newer"), "{refused}");
        }
        assert!(peer.certificates().contains(&renewed));
    }

    phase a_renewal_grants_no_more_than_the_certificate_it_replaces;
    {
        let Fixture {
            peer,
            root,
            device,
            now,
            ..
        } = fixture();
        let mut wider = cert(&root, &device, 1900 * SECOND, Some(2900 * SECOND));
        wider.capabilities.can_admit_devices = true;
        sign_device_cert(&mut wider, &root).unwrap();
        assert!(peer.governance().renewal_of(&wider, now).is_err());
    }

    phase the_root_lifts_the_cap_of_a_device_that_called_itself_foreign;
    {
        let Fixture {
            mut peer,
            root,
            device,
            now,
            ..
        } = fixture_of(&DeviceCapabilities {
            foreign: true,
            ..DeviceCapabilities::member()
        });
        // Its person's root certifies it again, as the device that holds the root does.
        let uncapped = cert(&root, &device, 1900 * SECOND, Some(2900 * SECOND));
        assert!(
            peer.governance_mut()
                .renew_member_certificate(&uncapped, &device, now)
                .unwrap()
        );
        assert!(peer.certificates().contains(&uncapped));
    }
}

/// The changes a device sends renewing its own row to `renewed`, with `edit` made to the row and
/// `grant` recorded beside it, signed by the device and judged by no check of its own copy: what a
/// device that writes its own renewal however it likes sends.
fn renewal_written(
    peer: &StatePeer,
    (renewed, key): (&DeviceCert, &SigningKey),
    edit: impl FnOnce(&mut crate::state::DeviceRow),
    grant: Option<&collab_types::workspace_grant::WorkspaceGrant>,
    now: SystemTime,
) -> Vec<Vec<u8>> {
    use automerge::ReadDoc as _;
    use automerge::transaction::Transactable as _;
    let mut doc = peer.core.workspace_doc.clone().unwrap();
    let before = doc.get_heads();
    let identities = doc
        .get(automerge::ROOT, "peer_identities_v1")
        .unwrap()
        .unwrap()
        .1;
    doc.set_actor(peer.workspace_actor_of(key));
    let id = hex::encode(renewed.device_public_key);
    let held = crate::workspace::governance_of(Some(&doc))
        .identities
        .get(&id)
        .cloned()
        .unwrap();
    let mut row = crate::state::DeviceRow::decode(&held).unwrap();
    row.device_cert = renewed.clone();
    edit(&mut row);
    doc.put(
        &identities,
        id,
        automerge::ScalarValue::Bytes(row.encode().unwrap()),
    )
    .unwrap();
    if let Some(grant) = grant {
        let grants =
            crate::state::workspace_map(&doc, collab_types::workspace_grant::WORKSPACE_GRANTS_KEY)
                .unwrap();
        doc.put(
            &grants,
            grant.id.as_str(),
            serde_json::to_string(grant).unwrap().as_str(),
        )
        .unwrap();
    }
    let secs = crate::state::now_secs(now);
    let mut rows_alone = doc.clone();
    crate::state::commit_governance(&mut rows_alone, secs, None, key).unwrap();
    let written = rows_alone.get_changes(&before);
    let rows = crate::workspace::changed_rows_by(
        peer.core.workspace_doc.as_deref().unwrap(),
        &rows_alone,
        &written,
        false,
    );
    peer.record_governance(&mut doc, rows, key, now).unwrap();
    crate::state::commit_governance(&mut doc, secs, None, key).unwrap();
    doc.get_changes(&before)
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

/// The root revoking the fixture's device, published by the workspace's authority on `peer`.
fn revoke(f: &Fixture, peer: &mut StatePeer) {
    let mut revocation = tilo_user_identity::RevocationEntry {
        user_public_key: f.root.verifying_key().to_bytes(),
        revoked_device_public_key: f.device.verifying_key().to_bytes(),
        revoked_at_ns: 1,
        reason: tilo_user_identity::RevocationReason::Lost,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(&mut revocation, &f.root).unwrap();
    assert!(
        peer.governance_mut()
            .publish_member_revocations(&[revocation], &f.authority, f.now)
            .unwrap()
    );
}

/// An ordinary write `key` signs on `peer`'s workspace as held: an empty projection.
fn projected(peer: &StatePeer, by: (&DeviceCert, &SigningKey)) -> Vec<Vec<u8>> {
    let doc = peer.admitted_workspace().unwrap().clone();
    edited(peer, doc, by, |_| {})
}

/// A write `key` signs on `doc`, a document of `peer`'s workspace, making `edit` and nothing else:
/// an edit an editor makes and a viewer may not.
fn edited(
    peer: &StatePeer,
    mut doc: automerge::AutoCommit,
    (cert, key): (&DeviceCert, &SigningKey),
    edit: impl FnOnce(&mut automerge::AutoCommit),
) -> Vec<Vec<u8>> {
    use crate::members::{MembershipOpCommand, SignedMembershipOp, heads, ops, put_op};
    let before = doc.get_heads();
    doc.set_actor(peer.workspace_actor_in(&cert.device_public_key, 0));
    edit(&mut doc);
    let signed = SignedMembershipOp::signed_writing(
        peer.workspace_id(),
        cert,
        key,
        (heads(&ops(&doc, peer.workspace_id())), 0),
        MembershipOpCommand::Project {
            changes: Vec::new(),
        },
        Some(crate::members::op::pending_writes(&doc).unwrap()),
    )
    .unwrap();
    put_op(&mut doc, &signed).unwrap();
    crate::workspace::signature::commit(
        &mut doc,
        key,
        &automerge::transaction::CommitOptions::default(),
    )
    .unwrap();
    doc.get_changes(&before)
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

/// A copy of `peer` taking in `changes`, carried by the workspace's host: the copy, or why not.
fn carried(peer: &StatePeer, f: &Fixture, changes: Vec<Vec<u8>>) -> Result<StatePeer, String> {
    let mut copy = peer.clone();
    copy.receive_from(
        crate::fixture::origin(&f.authority),
        neighbour_wire::NeighbourMsg::SyncResp {
            changes,
            workspace: crate::fixture::WORKSPACE.to_owned(),
        },
        f.now,
    )
    .map_err(|error| error.to_string())?;
    Ok(copy)
}

/// The grant the workspace records for the fixture's device key, ending as `ended` says.
fn device_grant(
    f: &Fixture,
    ended: impl FnOnce(&mut collab_types::workspace_grant::WorkspaceGrant),
) -> collab_types::workspace_grant::WorkspaceGrant {
    let device = f.device.verifying_key().to_bytes();
    let mut grant = collab_types::workspace_grant::WorkspaceGrant {
        id: collab_types::workspace_grant::WorkspaceGrant::id_of(&device),
        person: hex::encode(f.root.verifying_key().to_bytes()),
        device: hex::encode(device),
        name: "key".into(),
        scope: None,
        expires_ms: None,
        parent: None,
        created_ms: 1,
        revoked_ms: None,
    };
    ended(&mut grant);
    grant
}

/// The changes a device sends renewing its row on `peer`'s workspace, alone and with an edit an
/// editor makes under it.
fn renewed_and_edited(peer: &StatePeer, f: &Fixture) -> [(&'static str, Vec<Vec<u8>>); 2] {
    let renewal = renewal_written(peer, (&f.renewed, &f.device), |_| {}, None, f.now);
    let mut doc = peer.admitted_workspace().unwrap().clone();
    let changes = renewal
        .iter()
        .map(|bytes| automerge::Change::from_bytes(bytes.clone()).unwrap());
    tilo_automerge::ApplyIncoming::apply_incoming(&mut doc, changes).unwrap();
    let mut batch = renewal.clone();
    batch.extend(edited(peer, doc, (&f.renewed, &f.device), |doc| {
        use automerge::transaction::Transactable as _;
        doc.put(automerge::ROOT, "layout_v1", "personal").unwrap();
    }));
    [("renewal", renewal), ("renewal and edit", batch)]
}

tilo_test_env::scenario! {
    fn a_renewal_another_copy_takes_in_changes_nothing_but_the_certificate;

    phase a_renewal_writing_only_its_certificate_is_taken_in;
    {
        let f = fixture();
        let changes = renewal_written(&f.peer, (&f.renewed, &f.device), |_| {}, None, f.now);
        let copy = carried(&f.peer, &f, changes).expect("a renewal of the certificate alone");
        assert!(copy.certificates().contains(&f.renewed));
    }

    phase a_revoked_device_does_not_renew_itself_back_in;
    {
        let f = fixture();
        let mut peer = f.peer.clone();
        revoke(&f, &mut peer);
        // Whether or not its row still carries the revocation, the renewal check refuses it: the
        // row it renews is the revoked one, and a row dropping the revocation is not that row
        // with a new certificate.
        for dropped in [false, true] {
            let edit = |row: &mut crate::state::DeviceRow| {
                if dropped {
                    row.revocations.clear();
                }
            };
            let changes = renewal_written(&peer, (&f.renewed, &f.device), edit, None, f.now);
            let refused = carried(&peer, &f, changes)
                .err()
                .unwrap_or_else(|| panic!("a revoked device renews itself (revocations dropped: {dropped})"));
            assert!(refused.contains("forbidden"), "{refused}");
        }
    }

    phase a_renewal_and_a_revocation_it_had_not_seen_end_alike_in_either_order;
    {
        let f = fixture();
        let mut revoked = f.peer.clone();
        revoke(&f, &mut revoked);
        let revocation = revoked.workspace_changes_since(&f.peer.workspace_heads().unwrap());
        // Written on the history before the revocation, whose row carries none.
        let renewal = renewal_written(&f.peer, (&f.renewed, &f.device), |_| {}, None, f.now);
        let first = carried(&revoked, &f, renewal.clone())
            .expect("a renewal the revocation had not seen is taken in after it");
        let renewed = carried(&f.peer, &f, renewal).expect("the renewal");
        let second = carried(&renewed, &f, revocation)
            .expect("a revocation is taken in after a renewal it had not seen");
        assert_eq!(first.workspace_heads(), second.workspace_heads(), "one history");
        for copy in [&first, &second] {
            let row = crate::workspace::signer_row(
                copy.core.workspace_doc.as_deref().unwrap(),
                &f.device.verifying_key().to_bytes(),
            )
            .unwrap();
            assert_eq!(row.device_cert, f.renewed, "the renewal stands");
            assert_eq!(row.revocations.len(), 1, "and so does the revocation");
            let later = projected(copy, (&f.renewed, &f.device));
            let refused = carried(copy, &f, later)
                .err()
                .expect("the revoked device writes nothing later");
            assert!(refused.contains("forbidden"), "{refused}");
        }
    }

    phase a_removal_taken_in_after_a_renewal_it_had_not_seen_stands;
    {
        let f = fixture();
        let device = f.device.verifying_key().to_bytes();
        let mut removed = f.peer.clone();
        assert!(removed.governance_mut().forget_device(device, &f.authority, f.now).unwrap());
        let removal = removed.workspace_changes_since(&f.peer.workspace_heads().unwrap());
        let renewal = renewal_written(&f.peer, (&f.renewed, &f.device), |_| {}, None, f.now);
        let renewed = carried(&f.peer, &f, renewal.clone()).expect("the renewal");
        let after = carried(&renewed, &f, removal)
            .expect("a removal is taken in after a renewal it had not seen");
        assert!(after.governance().removed_from_member_list(&f.renewed));
        let later = projected(&after, (&f.renewed, &f.device));
        let refused = carried(&after, &f, later)
            .err()
            .expect("the removed device writes nothing later");
        assert!(refused.contains("removed"), "{refused}");
        // Taken the other way round, the renewal is a change of a removed device its removal had
        // not seen.
        let refused = carried(&removed, &f, renewal)
            .err()
            .expect("a removed device's renewal its removal had not seen");
        assert!(refused.contains("its removal had not seen"), "{refused}");
    }

    phase an_ended_grant_does_not_open_again_with_a_renewal;
    {
        let f = fixture();
        let mut peer = f.peer.clone();
        let ended = device_grant(&f, |grant| grant.revoked_ms = Some(2));
        assert!(
            peer.governance_mut()
                .author_workspace_grant(&ended, &f.authority, f.now)
                .unwrap()
        );
        let reopened = device_grant(&f, |_| {});
        let changes = renewal_written(&peer, (&f.renewed, &f.device), |_| {}, Some(&reopened), f.now);
        let refused = carried(&peer, &f, changes)
            .err()
            .expect("a renewal does not take its grant's end back");
        assert!(refused.contains("forbidden"), "{refused}");
    }

    phase a_renewal_widens_no_grant;
    {
        let f = fixture();
        let mut peer = f.peer.clone();
        let expired = device_grant(&f, |grant| grant.expires_ms = Some(2));
        assert!(
            peer.governance_mut()
                .author_workspace_grant(&expired, &f.authority, f.now)
                .unwrap()
        );
        let lasting = device_grant(&f, |_| {});
        let changes = renewal_written(&peer, (&f.renewed, &f.device), |_| {}, Some(&lasting), f.now);
        let refused = carried(&peer, &f, changes)
            .err()
            .expect("a renewal does not lift its grant's expiry");
        assert!(refused.contains("forbidden"), "{refused}");
    }

    phase a_certificate_that_renews_another_than_the_held_one_is_refused;
    {
        let f = fixture();
        // Both are valid now and are the device's own; neither is a later one of the held
        // certificate's root. Another root's is not of the member at all.
        let stranger = SigningKey::from_bytes(&[9; 32]);
        let others = [
            ("another root's", cert(&stranger, &f.device, 1900 * SECOND, Some(2900 * SECOND))),
            ("an earlier", cert(&f.root, &f.device, 900 * SECOND, Some(2900 * SECOND))),
        ];
        for (what, other) in others {
            let changes = renewal_written(&f.peer, (&other, &f.device), |_| {}, None, f.now);
            let refused = carried(&f.peer, &f, changes)
                .err()
                .unwrap_or_else(|| panic!("{what} certificate renews the held one"));
            let named = ["forbidden", "not of a member"];
            assert!(named.iter().any(|why| refused.contains(why)), "{what}: {refused}");
        }
    }

    phase a_renewal_beside_a_removal_it_had_not_seen_is_refused;
    {
        let f = fixture();
        let mut removed = f.peer.clone();
        let device = f.device.verifying_key().to_bytes();
        assert!(removed.governance_mut().forget_device(device, &f.authority, f.now).unwrap());
        let mut both = removed.workspace_changes_since(&f.peer.workspace_heads().unwrap());
        both.extend(renewal_written(&f.peer, (&f.renewed, &f.device), |_| {}, None, f.now));
        let refused = carried(&f.peer, &f, both)
            .err()
            .expect("a renewal sent with a removal it had not seen");
        assert!(refused.contains("removed"), "{refused}");
    }

    phase a_renewal_a_revoked_device_issued_is_refused;
    {
        // Another device of the person, revoked, signs the renewal as its issuer: the revocation
        // is in that device's row, never in the renewing device's own.
        let f = fixture();
        let mut peer = f.peer.clone();
        let issuer_key = SigningKey::from_bytes(&[7; 32]);
        let issuer = cert(&f.root, &issuer_key, 1000 * SECOND, Some(2900 * SECOND));
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1200);
        assert!(crate::fixture::join(&mut peer, &f.authority, (&issuer_key, &issuer), 54, at));
        let revocation = lost(&f.root, issuer_key.verifying_key().to_bytes());
        let governance = peer.governance_mut();
        assert!(governance.publish_member_revocations(&[revocation], &f.authority, f.now).unwrap());
        let mut issued = f.renewed.clone();
        issued.issuer = Some(Box::new(issuer));
        sign_device_cert(&mut issued, &issuer_key).unwrap();
        let changes = renewal_written(&peer, (&issued, &f.device), |_| {}, None, f.now);
        let refused = carried(&peer, &f, changes)
            .err()
            .expect("a renewal a revoked device issued");
        assert!(refused.contains("forbidden"), "{refused}");
    }

    phase a_device_whose_role_was_lowered_renews_itself_into_no_more;
    {
        let f = fixture();
        let mut demoted = f.peer.clone();
        let root = f.root.verifying_key().to_bytes();
        let governance = demoted.governance_mut();
        assert!(governance.set_member_role(root, Role::Viewer, &f.authority, f.now).unwrap());
        for (what, batch) in renewed_and_edited(&demoted, &f) {
            let refused = carried(&demoted, &f, batch)
                .err()
                .unwrap_or_else(|| panic!("a viewer's {what} is taken in"));
            assert!(refused.contains("forbidden"), "{what}: {refused}");
        }
    }

    phase a_grant_its_past_ended_stays_ended_through_a_renewal_that_does_not_write_it;
    {
        let f = fixture();
        let mut ended = f.peer.clone();
        let grant = device_grant(&f, |grant| grant.revoked_ms = Some(2));
        let governance = ended.governance_mut();
        assert!(governance.author_workspace_grant(&grant, &f.authority, f.now).unwrap());
        for (what, batch) in renewed_and_edited(&ended, &f) {
            let refused = carried(&ended, &f, batch)
                .err()
                .unwrap_or_else(|| panic!("an ended grant's {what} is taken in"));
            assert!(refused.contains("forbidden"), "{what}: {refused}");
        }
    }

    phase a_renewal_that_makes_its_device_a_delegate_is_refused;
    {
        let f = fixture();
        let device = f.device.verifying_key().to_bytes();
        let ago = f.now - Duration::from_secs(100);
        let delegation = crate::state::delegates::tests::delegation(
            &f.root,
            device,
            crate::fixture::WORKSPACE,
            ago,
            f.now + Duration::from_secs(1000),
        );
        let delegate = |row: &mut crate::state::DeviceRow| {
            row.delegate = Some(crate::state::DelegateRow {
                delegation: delegation.clone(),
                withdrawn_at_ns: None,
            });
        };
        let changes = renewal_written(&f.peer, (&f.renewed, &f.device), delegate, None, f.now);
        let refused = carried(&f.peer, &f, changes)
            .err()
            .expect("a renewal that writes a delegation into its row");
        assert!(refused.contains("forbidden"), "{refused}");
    }
}

/// A base a revoked or removed device makes is refused, whether it carries the revocation or the
/// removal or leaves it out.
#[test]
fn a_device_taken_out_makes_no_base() {
    let (peer, a_key, b_key, b_cert, now) = seeded();
    let root = crate::fixture::key(1);
    let b = b_key.verifying_key().to_bytes();
    let mut revoked = peer.clone();
    let mut entry = tilo_user_identity::RevocationEntry {
        user_public_key: root.verifying_key().to_bytes(),
        revoked_device_public_key: b,
        revoked_at_ns: 1,
        reason: tilo_user_identity::RevocationReason::Lost,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(&mut entry, &root).unwrap();
    assert!(
        revoked
            .governance_mut()
            .publish_member_revocations(&[entry], &a_key, now)
            .unwrap()
    );
    let mut removed = peer;
    assert!(
        removed
            .governance_mut()
            .forget_device(b, &a_key, now)
            .unwrap()
    );
    let standing = |copy: &StatePeer| {
        crate::workspace::signer_row(copy.core.workspace_doc.as_deref().unwrap(), &b)
            .map(|row| (row.revocations.len(), row.removed))
    };
    for held in [revoked, removed] {
        let marks = standing(&held);
        for left_out in [false, true] {
            let mut doc: automerge::AutoCommit =
                (*held.core.workspace_doc.clone().unwrap()).clone();
            if left_out {
                unmarked(&mut doc, &b);
            }
            let generation = crate::workspace::base::generation(&doc);
            let actor = held.workspace_actor_in(&b, generation + 1);
            let base = crate::workspace::compaction::compact(
                &doc,
                actor,
                (&b_cert, &b_key),
                crate::fixture::WORKSPACE,
                crate::fixture::ns(now),
            )
            .unwrap();
            let mut copy = held.clone();
            let answer = copy.receive_from(
                crate::fixture::origin(&a_key),
                neighbour_wire::NeighbourMsg::SyncResp {
                    changes: base
                        .clone()
                        .get_changes(&[])
                        .iter()
                        .map(|c| c.raw_bytes().to_vec())
                        .collect(),
                    workspace: crate::fixture::WORKSPACE.to_owned(),
                },
                now,
            );
            assert!(
                answer.is_err(),
                "a base by b, its mark left out: {left_out}"
            );
            assert_eq!(standing(&copy), marks, "the mark stays");
            assert_eq!(
                crate::workspace::base::generation(copy.admitted_workspace().unwrap()),
                generation
            );
        }
    }
}

/// `doc` with `b`'s row written without its marks, and every entry kept against it beside the
/// row dropped: what a base's maker leaving its own marks out writes.
fn unmarked(doc: &mut automerge::AutoCommit, b: &[u8; 32]) {
    use automerge::ReadDoc as _;
    use automerge::transaction::Transactable as _;
    let identities = doc
        .get(automerge::ROOT, "peer_identities_v1")
        .unwrap()
        .unwrap()
        .1;
    let mut row = crate::workspace::signer_row(doc, b).unwrap();
    row.revocations.clear();
    row.removed = false;
    doc.put(
        &identities,
        hex::encode(b),
        automerge::ScalarValue::Bytes(row.encode().unwrap()),
    )
    .unwrap();
    if let Ok(Some((_, marks))) = doc.get(automerge::ROOT, "device_marks_v1") {
        let prefix = format!("{}/", hex::encode(b));
        let keys: Vec<String> = doc
            .keys(&marks)
            .filter(|key| key.starts_with(&prefix))
            .collect();
        for key in keys {
            doc.delete(&marks, key.as_str()).unwrap();
        }
    }
    doc.commit();
    assert_eq!(
        crate::workspace::signer_row(doc, b).map(|row| (row.revocations.len(), row.removed)),
        Some((0, false)),
        "the base holds b unmarked"
    );
}

/// [`fixture`] with the device's certificate renewed on the copy, so the device still writes.
fn renewed() -> Fixture {
    let mut f = fixture();
    let renewal = renewal_written(&f.peer, (&f.renewed, &f.device), |_| {}, None, f.now);
    f.peer = carried(&f.peer, &f, renewal).unwrap();
    f.held = f.renewed.clone();
    f
}

/// Changes `key` signs on `peer`'s copy with `edit` made to its document, with an operation for
/// whatever governance rows that changes, as an honest copy records one.
fn written_with(
    peer: &StatePeer,
    key: &SigningKey,
    edit: impl FnOnce(&mut automerge::AutoCommit, &automerge::ObjId),
    now: SystemTime,
) -> Vec<Vec<u8>> {
    use automerge::ReadDoc as _;
    let mut doc = peer.core.workspace_doc.clone().unwrap();
    let before = doc.get_heads();
    doc.set_actor(peer.workspace_actor_of(key));
    let marks = doc
        .get(automerge::ROOT, "device_marks_v1")
        .unwrap()
        .unwrap()
        .1;
    edit(&mut doc, &marks);
    let secs = crate::state::now_secs(now);
    let mut rows_alone = doc.clone();
    crate::state::commit_governance(&mut rows_alone, secs, None, key).unwrap();
    let written = rows_alone.get_changes(&before);
    let rows = crate::workspace::changed_rows_by(
        peer.core.workspace_doc.as_deref().unwrap(),
        &rows_alone,
        &written,
        false,
    );
    if !rows.is_empty() {
        peer.record_governance(&mut doc, rows, key, now).unwrap();
    }
    crate::state::commit_governance(&mut doc, secs, None, key).unwrap();
    doc.get_changes(&before)
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

/// The fixture's device removed on a copy of `f`'s, and the changes that removed it.
fn removed_copy(f: &Fixture) -> (StatePeer, Vec<Vec<u8>>) {
    let mut removed = f.peer.clone();
    let device = f.device.verifying_key().to_bytes();
    assert!(
        removed
            .governance_mut()
            .forget_device(device, &f.authority, f.now)
            .unwrap()
    );
    let removal = removed.workspace_changes_since(&f.peer.workspace_heads().unwrap());
    (removed, removal)
}

/// Whether the copies `taken` stand at one history with the fixture's device removed on each,
/// writing nothing more.
fn removed_on_each(f: &Fixture, taken: [&StatePeer; 2]) {
    assert_eq!(
        taken[0].workspace_heads(),
        taken[1].workspace_heads(),
        "one history"
    );
    for copy in taken {
        assert!(copy.governance().removed_from_member_list(&f.held));
        let later = projected(copy, (&f.held, &f.device));
        let refused = carried(copy, f, later)
            .err()
            .expect("the removed device writes nothing later");
        assert!(refused.contains("removed"), "{refused}");
    }
}

/// `changes` refused on `peer`, and why.
fn refused(peer: &StatePeer, f: &Fixture, changes: Vec<Vec<u8>>, what: &str) -> String {
    carried(peer, f, changes)
        .err()
        .unwrap_or_else(|| panic!("{what} is taken in"))
}

/// A device that expects to be removed writes a readmission answering the removal it foresees,
/// whose id it can work out from the history it stands at. No copy takes it in, in either order
/// with the removal, and every copy holds the device removed.
#[test]
fn a_device_answers_no_removal_before_it_is_made() {
    use automerge::transaction::Transactable as _;
    let f = renewed();
    let d = hex::encode(f.device.verifying_key().to_bytes());
    let mut hasher = blake3::Hasher::new();
    for head in f.peer.workspace_heads().unwrap() {
        hasher.update(&head.0);
    }
    hasher.update(&f.device.verifying_key().to_bytes());
    let foreseen = hex::encode(&hasher.finalize().as_bytes()[..16]);
    let (removed, removal) = removed_copy(&f);
    let held = removed.core.workspace_doc.as_deref().unwrap();
    assert!(
        crate::marks::of(held, None, &d)
            .unanswered()
            .any(|(id, _)| *id == foreseen),
        "the removal takes the id the device foresaw"
    );
    let forged = written_with(
        &f.peer,
        &f.device,
        |doc, marks| {
            let answered = postcard::to_stdvec(&vec![foreseen.clone()]).unwrap();
            doc.put(
                marks,
                format!("{d}/readmitted/{foreseen}"),
                automerge::ScalarValue::Bytes(answered),
            )
            .unwrap();
        },
        f.now,
    );
    let first = refused(
        &f.peer,
        &f,
        forged.clone(),
        "a readmission before its removal",
    );
    assert!(
        first.contains("readmitted only by a readmission"),
        "{first}"
    );
    let other = carried(&f.peer, &f, removal).expect("the removal");
    refused(
        &removed,
        &f,
        forged,
        "a readmission its removal had not seen",
    );
    removed_on_each(&f, [&other, &removed]);
}

/// No member writes a mark against another person's device, nor one of a kind no mark has.
#[test]
fn a_member_marks_no_device_of_another_persons() {
    use automerge::transaction::Transactable as _;
    let f = renewed();
    let owner = hex::encode(f.authority.verifying_key().to_bytes());
    let id = "00".repeat(16);
    let answered = postcard::to_stdvec(&vec![id.clone()]).unwrap();
    for (kind, value) in [
        ("readmitted", answered.clone()),
        ("removed", Vec::new()),
        ("revoked", answered),
        ("kept", Vec::new()),
    ] {
        let changes = written_with(
            &f.peer,
            &f.device,
            |doc, marks| {
                doc.put(
                    marks,
                    format!("{owner}/{kind}/{id}"),
                    automerge::ScalarValue::Bytes(value),
                )
                .unwrap();
            },
            f.now,
        );
        let why = refused(&f.peer, &f, changes, kind);
        assert!(why.contains("a mark against a device"), "{kind}: {why}");
    }
}

/// A batch of many marks of no kind under the device's own key is refused whole.
#[test]
fn marks_of_no_kind_are_refused_however_many() {
    use automerge::transaction::Transactable as _;
    let f = renewed();
    let d = hex::encode(f.device.verifying_key().to_bytes());
    let changes = written_with(
        &f.peer,
        &f.device,
        |doc, marks| {
            for n in 0..20_000_u32 {
                doc.put(
                    marks,
                    format!("{d}/zz/{n:032x}"),
                    automerge::ScalarValue::Bytes(vec![1]),
                )
                .unwrap();
            }
        },
        f.now,
    );
    let why = refused(&f.peer, &f, changes, "twenty thousand marks of no kind");
    assert!(why.contains("a mark against a device"), "{why}");
}

/// The marks stay in the map the workspace was founded with: a write that deletes it, makes it
/// again or replaces it with a copy of itself is refused, so a removal written into it beside such
/// a write stands on every copy.
#[test]
fn the_marks_stay_in_the_map_the_workspace_was_founded_with() {
    use automerge::ReadDoc as _;
    use automerge::transaction::Transactable as _;
    let f = renewed();
    let (removed, removal) = removed_copy(&f);
    let copied = |doc: &mut automerge::AutoCommit, marks: &automerge::ObjId| {
        let held: Vec<(String, Vec<u8>)> = doc
            .map_range(marks, ..)
            .filter_map(|item| match item.value {
                automerge::ValueRef::Scalar(automerge::ScalarValueRef::Bytes(bytes)) => {
                    Some((item.key.to_string(), bytes.to_vec()))
                }
                _ => None,
            })
            .collect();
        let made = doc
            .put_object(automerge::ROOT, "device_marks_v1", automerge::ObjType::Map)
            .unwrap();
        for (key, bytes) in held {
            doc.put(&made, key, automerge::ScalarValue::Bytes(bytes))
                .unwrap();
        }
    };
    // Replaced with a copy of itself, beside the removal written into the map it replaces.
    let replaced = written_with(&f.peer, &f.device, copied, f.now);
    refused(
        &f.peer,
        &f,
        replaced.clone(),
        "a copy of the marks in place of them",
    );
    let other = carried(&f.peer, &f, removal).expect("the removal");
    refused(
        &removed,
        &f,
        replaced,
        "a copy of the marks in place of them",
    );
    removed_on_each(&f, [&other, &removed]);
    // Deleted while it holds nothing, and made again empty.
    let deleted = written_with(
        &f.peer,
        &f.device,
        |doc, _| doc.delete(automerge::ROOT, "device_marks_v1").unwrap(),
        f.now,
    );
    refused(&f.peer, &f, deleted, "the marks deleted");
    let made_again = written_with(
        &f.peer,
        &f.device,
        |doc, _| {
            doc.put_object(automerge::ROOT, "device_marks_v1", automerge::ObjType::Map)
                .unwrap();
        },
        f.now,
    );
    refused(&f.peer, &f, made_again, "the marks made again");
    // A copy that holds no map makes none to write a mark into.
    let mut doc: automerge::AutoCommit = (*f.peer.core.workspace_doc.clone().unwrap()).clone();
    doc.delete(automerge::ROOT, "device_marks_v1").unwrap();
    assert!(crate::marks::remove(&mut doc, &f.device.verifying_key().to_bytes()).is_err());
    assert!(
        doc.get(automerge::ROOT, "device_marks_v1")
            .unwrap()
            .is_none()
    );
}

/// A member with no right to readmit relays an honest readmission with a readmission of its own
/// beside it, answering a removal the honest one had not seen. The honest readmission vouches for
/// nothing another change writes: no copy takes the second in, and every copy holds the device
/// removed by the removal the honest one had not seen.
#[test]
fn a_readmission_vouches_only_for_its_own_change() {
    use automerge::transaction::Transactable as _;
    use ed25519_dalek::Signer as _;
    let mut f = renewed();
    let (e_key, e_cert, _) =
        crate::fixture::add_member_with(&mut f.peer, &f.authority, f.now, 80, 81);
    let d = f.device.verifying_key().to_bytes();
    let dh = hex::encode(d);
    let p0 = f.peer.clone();
    let (p1, _) = removed_copy(&f);
    let root = crate::fixture::key(1)
        .sign(&tilo_user_identity::root_holder::root_holder_digest(
            &f.authority.verifying_key().to_bytes(),
        ))
        .to_bytes();
    let mut pa = p1.clone();
    assert!(
        pa.governance_mut()
            .readmit_device(&f.held, root, &f.authority, f.now)
            .unwrap()
    );
    let readmission = pa.workspace_changes_since(&p1.workspace_heads().unwrap());
    // The member writes, and the owner's other device removes the device again on that, beside
    // the readmission.
    let wrote = projected(&p0, (&e_cert, &e_key));
    let p0w = carried(&p0, &f, wrote.clone()).unwrap();
    let mut pr = p0w.clone();
    assert!(
        pr.governance_mut()
            .forget_device(d, &crate::fixture::key(3), f.now)
            .unwrap()
    );
    let again = pr.workspace_changes_since(&p0w.workspace_heads().unwrap());
    let apart = carried(&carried(&p1, &f, wrote).unwrap(), &f, again).unwrap();
    let whole = carried(&apart, &f, readmission.clone()).unwrap();
    let unanswered: Vec<String> =
        crate::marks::of(whole.core.workspace_doc.as_deref().unwrap(), None, &dh)
            .unanswered()
            .map(|(id, _)| id.clone())
            .collect();
    assert_eq!(unanswered.len(), 1, "the later removal stands");
    // Keyed as a readmission written at the copy's heads is, so only what binds a readmission to
    // its own change tells it apart.
    let mut hasher = blake3::Hasher::new();
    for head in whole.workspace_heads().unwrap() {
        hasher.update(&head.0);
    }
    hasher.update(&d);
    let here = hex::encode(&hasher.finalize().as_bytes()[..16]);
    let mark = |doc: &mut automerge::AutoCommit, marks: &automerge::ObjId| {
        doc.put(
            marks,
            format!("{dh}/readmitted/{here}"),
            automerge::ScalarValue::Bytes(postcard::to_stdvec(&unanswered).unwrap()),
        )
        .unwrap();
    };
    let beside = |changes: Vec<Vec<u8>>| {
        let mut batch = readmission.clone();
        batch.extend(changes);
        batch
    };
    // The member's mark, which no right of its own covers.
    let riding = written_with(&whole, &e_key, mark, f.now);
    refused(
        &whole,
        &f,
        riding.clone(),
        "a readmission with no right to it",
    );
    refused(&apart, &f, beside(riding), "a readmission beside another's");
    // The owner's other device writes the same mark: it is refused for carrying no readmission
    // of its own, before anything else judges what the change writes.
    let owners = written_with(&whole, &crate::fixture::key(3), mark, f.now);
    let why = refused(
        &apart,
        &f,
        beside(owners),
        "a readmission's mark outside its readmission",
    );
    assert!(why.contains("readmitted only by a readmission"), "{why}");
    let apart = carried(&apart, &f, readmission).unwrap();
    removed_on_each(&f, [&apart, &whole]);
}

/// A device of the owner's removes the device while the owner's root revokes it: the removal was
/// its writer's to make where it wrote it, and every copy holds the device removed, whichever end
/// it took first.
#[test]
fn a_removal_stands_whichever_comes_first_of_it_and_its_writers_revocation() {
    let f = renewed();
    let d = f.device.verifying_key().to_bytes();
    let other = crate::fixture::key(3);
    let p0 = f.peer.clone();
    let mut pr = p0.clone();
    assert!(pr.governance_mut().forget_device(d, &other, f.now).unwrap());
    let removal = pr.workspace_changes_since(&p0.workspace_heads().unwrap());
    let mut pv = p0.clone();
    let mut entry = tilo_user_identity::RevocationEntry {
        user_public_key: crate::fixture::key(1).verifying_key().to_bytes(),
        revoked_device_public_key: other.verifying_key().to_bytes(),
        revoked_at_ns: 1,
        reason: tilo_user_identity::RevocationReason::Lost,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(&mut entry, &crate::fixture::key(1)).unwrap();
    assert!(
        pv.governance_mut()
            .publish_member_revocations(&[entry], &f.authority, f.now)
            .unwrap()
    );
    let revocation = pv.workspace_changes_since(&p0.workspace_heads().unwrap());
    let apart = carried(&pv, &f, removal).expect("the removal after the revocation");
    let whole = carried(&pr, &f, revocation).expect("the revocation after the removal");
    removed_on_each(&f, [&apart, &whole]);
}

/// A Moderator removes the device while the owner takes the role away: the removal stands on
/// every copy, whichever it took first. A removal the Moderator writes after it saw the role
/// taken is refused.
#[test]
fn a_removal_stands_by_the_role_its_writer_held_where_it_wrote() {
    let mut f = renewed();
    let (m_key, _, person) =
        crate::fixture::add_member_with(&mut f.peer, &f.authority, f.now, 80, 81);
    assert!(
        f.peer
            .governance_mut()
            .set_member_role(person, crate::join::Role::Moderator, &f.authority, f.now)
            .unwrap()
    );
    let d = f.device.verifying_key().to_bytes();
    let p0 = f.peer.clone();
    let mut pr = p0.clone();
    assert!(pr.governance_mut().forget_device(d, &m_key, f.now).unwrap());
    let removal = pr.workspace_changes_since(&p0.workspace_heads().unwrap());
    let mut pv = p0.clone();
    assert!(
        pv.governance_mut()
            .set_member_role(person, crate::join::Role::Editor, &f.authority, f.now)
            .unwrap()
    );
    let withdrawal = pv.workspace_changes_since(&p0.workspace_heads().unwrap());
    let later = written_with(
        &pv,
        &m_key,
        |doc, _| assert!(crate::marks::remove(doc, &d).unwrap()),
        f.now,
    );
    let why = refused(&pv, &f, later, "a removal by one whose role was taken");
    assert!(
        why.contains("removed only by one who may take it out"),
        "{why}"
    );
    let x = carried(&pv, &f, removal).expect("the removal after the role was taken");
    let y = carried(&pr, &f, withdrawal).expect("the role taken after the removal");
    removed_on_each(&f, [&x, &y]);
}

/// A removal is keyed by where its writer stood, so a change writes one against a device and no
/// writer picks ids of its own: twenty thousand under chosen ids are refused, as is a second one
/// beside the removal keyed where it was written, which is taken in alone.
#[test]
fn a_removal_is_keyed_by_where_its_writer_stood() {
    use automerge::transaction::Transactable as _;
    let f = renewed();
    let device = f.device.verifying_key().to_bytes();
    let d = hex::encode(device);
    let chosen = |count: u32| {
        let d = d.clone();
        move |doc: &mut automerge::AutoCommit, marks: &automerge::ObjId| {
            for n in 0..count {
                doc.put(
                    marks,
                    format!("{d}/removed/{n:032x}"),
                    automerge::ScalarValue::Bytes(Vec::new()),
                )
                .unwrap();
            }
        }
    };
    let many = written_with(&f.peer, &f.device, chosen(20_000), f.now);
    let why = refused(
        &f.peer,
        &f,
        many,
        "twenty thousand removals under chosen ids",
    );
    assert!(why.contains("keyed by where its writer stood"), "{why}");
    let own = |doc: &mut automerge::AutoCommit, _: &automerge::ObjId| {
        assert!(crate::marks::remove(doc, &device).unwrap());
    };
    let beside = written_with(
        &f.peer,
        &f.device,
        |doc, marks| {
            own(doc, marks);
            chosen(1)(doc, marks);
        },
        f.now,
    );
    let why = refused(&f.peer, &f, beside, "a second removal beside its own");
    assert!(why.contains("keyed by where its writer stood"), "{why}");
    let alone = written_with(&f.peer, &f.device, own, f.now);
    let taken = carried(&f.peer, &f, alone).expect("the removal keyed where it was written");
    let marks = crate::marks::of(taken.core.workspace_doc.as_deref().unwrap(), None, &d);
    assert_eq!(
        marks.unanswered().count(),
        1,
        "one removal against the device"
    );
}

/// The owner removes the device, readmits it, removes it again and compacts. Every copy adopts the
/// base, whichever of that history it held, and they stand at one history with the device removed:
/// a readmission in a base answers removals the base holds, not every one after it.
#[test]
fn a_base_after_a_readmission_and_a_second_removal_is_adopted_by_every_copy() {
    use ed25519_dalek::Signer as _;
    let f = renewed();
    let device = f.device.verifying_key().to_bytes();
    let (removed, _) = removed_copy(&f);
    let root = crate::fixture::key(1)
        .sign(&tilo_user_identity::root_holder::root_holder_digest(
            &f.authority.verifying_key().to_bytes(),
        ))
        .to_bytes();
    let mut held = removed.clone();
    assert!(
        held.governance_mut()
            .readmit_device(&f.held, root, &f.authority, f.now)
            .unwrap()
    );
    assert!(
        held.governance_mut()
            .forget_device(device, &f.authority, f.now)
            .unwrap()
    );
    let doc: automerge::AutoCommit = (*held.core.workspace_doc.clone().unwrap()).clone();
    let generation = crate::workspace::base::generation(&doc);
    let owner = crate::fixture::device(1, 2);
    let actor = held.workspace_actor_in(&owner.1.device_public_key, generation + 1);
    let mut base = crate::workspace::compaction::compact(
        &doc,
        actor,
        (&owner.1, &owner.0),
        crate::fixture::WORKSPACE,
        crate::fixture::ns(f.now),
    )
    .unwrap();
    let changes: Vec<Vec<u8>> = base
        .get_changes(&[])
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect();
    let adopted: Vec<StatePeer> = [f.peer.clone(), removed, held]
        .into_iter()
        .map(|mut copy| {
            copy.receive_from(
                crate::fixture::origin(&f.authority),
                neighbour_wire::NeighbourMsg::SyncResp {
                    changes: changes.clone(),
                    workspace: crate::fixture::WORKSPACE.to_owned(),
                },
                f.now,
            )
            .expect("the base is adopted");
            copy
        })
        .collect();
    for copy in &adopted {
        assert_eq!(
            crate::workspace::base::generation(copy.admitted_workspace().unwrap()),
            generation + 1
        );
        assert!(copy.governance().removed_from_member_list(&f.held));
    }
    assert_eq!(adopted[0].workspace_heads(), adopted[1].workspace_heads());
    assert_eq!(adopted[1].workspace_heads(), adopted[2].workspace_heads());
}

/// The owner's root signature marking the owner's device as the one keeping it: what a
/// readmission carries.
fn root_kept(f: &Fixture) -> [u8; 64] {
    use ed25519_dalek::Signer as _;
    crate::fixture::key(1)
        .sign(&tilo_user_identity::root_holder::root_holder_digest(
            &f.authority.verifying_key().to_bytes(),
        ))
        .to_bytes()
}

/// `doc` compacted by the owner's device into the next generation's base, as the changes a copy
/// is sent.
fn based(held: &StatePeer, doc: &automerge::AutoCommit, f: &Fixture) -> Vec<Vec<u8>> {
    let owner = crate::fixture::device(1, 2);
    let generation = crate::workspace::base::generation(doc);
    let actor = held.workspace_actor_in(
        &owner.1.device_public_key,
        generation.checked_add(1).unwrap(),
    );
    crate::workspace::compaction::compact(
        doc,
        actor,
        (&owner.1, &owner.0),
        crate::fixture::WORKSPACE,
        crate::fixture::ns(f.now),
    )
    .unwrap()
    .get_changes(&[])
    .iter()
    .map(|change| change.raw_bytes().to_vec())
    .collect()
}

/// Whether a copy of `peer` refuses the base `changes` and stays at its generation.
fn base_refused(peer: &StatePeer, f: &Fixture, changes: Vec<Vec<u8>>, what: &str) {
    let generation = crate::workspace::base::generation(peer.admitted_workspace().unwrap());
    let why = refused(peer, f, changes, what);
    assert!(
        why.contains("readmitted only by a readmission"),
        "{what}: {why}"
    );
    assert_eq!(
        crate::workspace::base::generation(peer.admitted_workspace().unwrap()),
        generation
    );
}

/// The owner removes the device, readmits it and removes it again. A base whose maker points the
/// old readmission at the later removal, with a mark its readmission never signed, is refused by
/// the copies behind the readmission: none of them takes the device back.
#[test]
fn a_base_answers_no_removal_its_readmission_did_not_sign() {
    use automerge::ReadDoc as _;
    use automerge::transaction::Transactable as _;
    let f = renewed();
    let device = f.device.verifying_key().to_bytes();
    let dh = hex::encode(device);
    let (removed, _) = removed_copy(&f);
    let mut held = removed.clone();
    assert!(
        held.governance_mut()
            .readmit_device(&f.held, root_kept(&f), &f.authority, f.now)
            .unwrap()
    );
    assert!(
        held.governance_mut()
            .forget_device(device, &f.authority, f.now)
            .unwrap()
    );
    let mut doc: automerge::AutoCommit = (*held.core.workspace_doc.clone().unwrap()).clone();
    let later: Vec<String> = crate::marks::of(&doc, None, &dh)
        .unanswered()
        .map(|(id, _)| id.clone())
        .collect();
    assert_eq!(later.len(), 1, "the later removal stands");
    doc.set_actor(held.workspace_actor_of(&f.authority));
    let marks = doc
        .get(automerge::ROOT, "device_marks_v1")
        .unwrap()
        .unwrap()
        .1;
    doc.put(
        &marks,
        format!("{dh}/readmitted/{}", "cd".repeat(16)),
        automerge::ScalarValue::Bytes(postcard::to_stdvec(&later).unwrap()),
    )
    .unwrap();
    crate::state::commit_governance(&mut doc, crate::state::now_secs(f.now), None, &f.authority)
        .unwrap();
    let base = based(&held, &doc, &f);
    for copy in [&f.peer, &removed] {
        base_refused(copy, &f, base.clone(), "a base answering a later removal");
    }
    assert!(removed.governance().removed_from_member_list(&f.held));
}

/// A base whose readmission, signed as it is, answers a removal the base does not hold is
/// refused: a readmission answers only removals the history it stands in made.
#[test]
fn a_base_readmission_answers_only_removals_the_base_holds() {
    use crate::members::{MembershipOpCommand, SignedMembershipOp, heads, ops, put_op};
    use automerge::ReadDoc as _;
    use automerge::transaction::Transactable as _;
    let f = renewed();
    let device = f.device.verifying_key().to_bytes();
    let dh = hex::encode(device);
    let (removed, _) = removed_copy(&f);
    let mut doc: automerge::AutoCommit = (*removed.core.workspace_doc.clone().unwrap()).clone();
    let mut answered: Vec<String> = crate::marks::of(&doc, None, &dh)
        .unanswered()
        .map(|(id, _)| id.clone())
        .collect();
    answered.push("ef".repeat(16));
    let mut hasher = blake3::Hasher::new();
    for head in doc.get_heads() {
        hasher.update(&head.0);
    }
    hasher.update(&device);
    let here = hex::encode(&hasher.finalize().as_bytes()[..16]);
    let owner = crate::fixture::device(1, 2);
    doc.set_actor(removed.workspace_actor_of(&f.authority));
    let marks = doc
        .get(automerge::ROOT, "device_marks_v1")
        .unwrap()
        .unwrap()
        .1;
    doc.put(
        &marks,
        format!("{dh}/readmitted/{here}"),
        automerge::ScalarValue::Bytes(postcard::to_stdvec(&answered).unwrap()),
    )
    .unwrap();
    let signed = SignedMembershipOp::signed_writing(
        crate::fixture::WORKSPACE,
        &owner.1,
        &owner.0,
        (
            heads(&ops(&doc, crate::fixture::WORKSPACE)),
            crate::fixture::ns(f.now),
        ),
        MembershipOpCommand::Readmit {
            device,
            root: root_kept(&f),
            answered,
        },
        Some(crate::members::op::pending_writes(&doc).unwrap()),
    )
    .unwrap();
    put_op(&mut doc, &signed).unwrap();
    crate::state::commit_governance(&mut doc, crate::state::now_secs(f.now), None, &f.authority)
        .unwrap();
    let base = based(&removed, &doc, &f);
    base_refused(
        &f.peer,
        &f,
        base,
        "a base answering a removal it does not hold",
    );
}

/// No device writes another device's row removed: a removal is a mark, which a readmission
/// answers, so the device can always be taken back.
#[test]
fn a_removal_is_written_as_a_mark_never_into_the_row() {
    let f = renewed();
    let written = renewal_written(
        &f.peer,
        (&f.held, &f.authority),
        |row| row.removed = true,
        None,
        f.now,
    );
    let why = refused(&f.peer, &f, written, "another device's row written removed");
    assert!(why.contains("by a mark beside its row"), "{why}");
    assert!(!f.peer.governance().removed_from_member_list(&f.held));
}

/// A device writes no removal into its own row either: a removal stored in the row is one no
/// readmission answers, so once a copy took it in, the owner could never take the device back.
#[test]
fn a_device_writes_no_removal_into_its_own_row() {
    let f = renewed();
    let own = renewal_written(
        &f.peer,
        (&f.held, &f.device),
        |row| row.removed = true,
        None,
        f.now,
    );
    let why = refused(&f.peer, &f, own, "a device's own row written removed");
    assert!(
        why.contains(&format!(
            "device {} is removed by a mark beside its row, never in it",
            hex::encode(f.device.verifying_key().to_bytes())
        )),
        "{why}"
    );
    assert!(!f.peer.governance().removed_from_member_list(&f.held));
}

/// A member who may not remove anyone writes a removed device's row removed, where a mark already
/// removes it: the row reads as it did, but the removal written into it would outlast the device's
/// readmission. No copy takes it in, and the owner takes the device back.
#[test]
fn a_row_written_removed_under_a_removal_mark_is_refused() {
    let f = fixture();
    let mut peer = f.peer.clone();
    let device = f.device.verifying_key().to_bytes();
    assert!(
        peer.governance_mut()
            .forget_device(device, &f.authority, f.now)
            .unwrap()
    );
    let other_root = SigningKey::from_bytes(&[7; 32]);
    let other_device = SigningKey::from_bytes(&[8; 32]);
    let other = cert(&other_root, &other_device, 1000 * SECOND, None);
    admit(&mut peer, &f.authority, &other, &other_device, f.now);
    let written = renewal_written(
        &peer,
        (&f.held, &other_device),
        |row| row.removed = true,
        None,
        f.now,
    );
    let why = refused(
        &peer,
        &f,
        written,
        "a removed device's row written removed by an editor",
    );
    assert!(
        why.contains(&format!(
            "device {} is not the writer's to remove",
            hex::encode(device)
        )),
        "{why}"
    );
    assert!(
        peer.governance_mut()
            .readmit_device(&f.renewed, root_kept(&f), &f.authority, f.now)
            .unwrap()
    );
    assert!(!peer.governance().removed_from_member_list(&f.held));
}

/// The owner, who may remove any device, writes a removed device's row removed, where a mark
/// already removes it: the row reads as it did, but the removal it stores is refused all the same.
#[test]
fn the_owner_writes_no_removal_into_a_row_a_mark_removes() {
    let f = fixture();
    let mut peer = f.peer.clone();
    let device = f.device.verifying_key().to_bytes();
    assert!(
        peer.governance_mut()
            .forget_device(device, &f.authority, f.now)
            .unwrap()
    );
    let written = renewal_written(
        &peer,
        (&f.held, &f.authority),
        |row| row.removed = true,
        None,
        f.now,
    );
    let why = refused(
        &peer,
        &f,
        written,
        "a removed device's row written removed by the owner",
    );
    assert!(
        why.contains(&format!(
            "device {} is removed by a mark beside its row, never in it",
            hex::encode(device)
        )),
        "{why}"
    );
}

/// A readmission written in the form an older build wrote, without the removals it answers, is
/// refused in words a person reads: this version of Tilo can't read it, whether it comes in a batch
/// or held in a whole copy. So is an operation with one byte too many after it.
#[test]
fn a_readmission_written_without_its_answers_is_refused_by_name() {
    use crate::members::{MembershipOpCommand, SignedMembershipOp};
    use automerge::transaction::Transactable as _;
    let f = renewed();
    let owner = crate::fixture::device(1, 2);
    let root = root_kept(&f);
    let op = SignedMembershipOp::signed(
        crate::fixture::WORKSPACE,
        &owner.1,
        &owner.0,
        Vec::new(),
        1,
        MembershipOpCommand::Readmit {
            device: f.device.verifying_key().to_bytes(),
            root,
            answered: Vec::new(),
        },
    )
    .unwrap();
    // The empty list of answers is the one byte after the root's signature.
    let mut longer = op.to_bytes().unwrap();
    longer.push(0);
    assert_eq!(
        SignedMembershipOp::from_bytes(&longer).err().as_deref(),
        Some(crate::members::op::UNREAD)
    );
    let mut older = op.to_bytes().unwrap();
    let at = older
        .windows(root.len())
        .position(|window| window == root)
        .unwrap()
        .checked_add(root.len())
        .unwrap();
    assert_eq!(older.remove(at), 0);
    let id = hex::encode(blake3::hash(&older).as_bytes());
    let mut doc: automerge::AutoCommit = (*f.peer.core.workspace_doc.clone().unwrap()).clone();
    let before = doc.get_heads();
    doc.set_actor(f.peer.workspace_actor_of(&f.authority));
    doc.put(
        automerge::ROOT,
        format!("{}/{id}", crate::members::MEMBERS_KEY),
        automerge::ScalarValue::Bytes(older),
    )
    .unwrap();
    crate::state::commit_governance(&mut doc, crate::state::now_secs(f.now), None, &f.authority)
        .unwrap();
    let changes = doc
        .get_changes(&before)
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect();
    let why = refused(&f.peer, &f, changes, "a readmission in an older form");
    assert!(why.contains(crate::members::op::UNREAD), "{why}");
    assert!(!why.contains(&id), "{why}");
    // A copy that holds it, taken in as an older build took it, is refused whole in the same words.
    let mut kept = f.peer.clone();
    kept.keep_unjudged(doc);
    assert_eq!(
        kept.holds_unsigned_member_writes().as_deref(),
        Some(crate::members::op::UNREAD)
    );
}

/// `revoked`, by the root `root`, signed: lost.
fn lost(root: &SigningKey, revoked: [u8; 32]) -> tilo_user_identity::RevocationEntry {
    let mut entry = tilo_user_identity::RevocationEntry {
        user_public_key: root.verifying_key().to_bytes(),
        revoked_device_public_key: revoked,
        revoked_at_ns: 1,
        reason: tilo_user_identity::RevocationReason::Lost,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(&mut entry, root).unwrap();
    entry
}

/// A device taken out of the workspace is then revoked by its root: the host carries the
/// revocation in, and every copy holds the device removed and revoked.
#[test]
fn a_removed_devices_revocation_is_carried() {
    let f = renewed();
    let device = f.device.verifying_key().to_bytes();
    let (mut removed, removal) = removed_copy(&f);
    let before = removed.workspace_heads().unwrap();
    let entry = lost(&f.root, device);
    assert!(
        removed
            .governance_mut()
            .publish_member_revocations(std::slice::from_ref(&entry), &f.authority, f.now)
            .expect("the revocation of a removed device is carried")
    );
    let revocation = removed.workspace_changes_since(&before);
    let other = carried(&carried(&f.peer, &f, removal).unwrap(), &f, revocation).unwrap();
    for copy in [&removed, &other] {
        let row =
            crate::workspace::signer_row(copy.core.workspace_doc.as_deref().unwrap(), &device)
                .unwrap();
        assert!(row.removed && row.revocations.contains(&entry));
    }
    assert_eq!(removed.workspace_heads(), other.workspace_heads());
}

/// The owner takes one of its devices out, then its root revokes another it lost: every owner
/// row carries the owner's revocations, the removed device's row among them, and the revocation
/// is carried all the same.
#[test]
fn an_owner_with_a_removed_device_still_revokes_another() {
    let f = renewed();
    let other_device = crate::fixture::key(3).verifying_key().to_bytes();
    let mut held = f.peer.clone();
    assert!(
        held.governance_mut()
            .forget_device(other_device, &f.authority, f.now)
            .unwrap()
    );
    let before = held.workspace_heads().unwrap();
    let lost_phone = crate::fixture::device(1, 9).1.device_public_key;
    let entry = lost(&crate::fixture::key(1), lost_phone);
    assert!(
        held.governance_mut()
            .publish_member_revocations(std::slice::from_ref(&entry), &f.authority, f.now)
            .expect("the owner's revocation is carried beside its removed device")
    );
    let revocation = held.workspace_changes_since(&before);
    let removal = held.workspace_changes_since(&f.peer.workspace_heads().unwrap());
    let copy = carried(&f.peer, &f, removal).unwrap();
    assert_eq!(copy.workspace_heads(), held.workspace_heads());
    assert!(!revocation.is_empty());
    let row =
        crate::workspace::signer_row(copy.core.workspace_doc.as_deref().unwrap(), &other_device)
            .unwrap();
    assert!(row.removed && row.revocations.contains(&entry));
}
