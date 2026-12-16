//! What the operation log promises: a workspace starts as its owner's, every
//! device holding the same operations holds the same membership, and an
//! operation its author could not make changes nothing.
use automerge::{AutoCommit, ROOT, transaction::Transactable};
use ed25519_dalek::SigningKey;
use tilo_action_policy::{Change, Role, WorkspacePolicy, roles};
use tilo_user_identity::DeviceCert;

use super::op::tests_support::device;
use super::*;

const WORKSPACE: &str = "5f0e5f1e-6a6c-4f2a-9f9e-2b0a2d5f4c31";
const AT_NS: u64 = 1_700_000_000_000_000_000;

fn person(cert: &DeviceCert) -> String {
    hex::encode(cert.user_public_key)
}

/// Another device of the person whose root `seed` names: a key of its own, and a certificate that
/// root signed, as every device of one person holds.
fn sibling(seed: u8, device_seed: u8) -> (SigningKey, DeviceCert) {
    let root = SigningKey::from_bytes(&[seed; 32]);
    let key = SigningKey::from_bytes(&[device_seed; 32]);
    let mut cert = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: format!("device {device_seed}"),
        capabilities: tilo_user_identity::DeviceCapabilities::member(),
        issued_at_ns: 1,
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, &root).unwrap();
    (key, cert)
}

/// A workspace document naming `owner` its owner, and nothing else.
fn workspace(owner: &DeviceCert) -> AutoCommit {
    let mut doc = AutoCommit::new();
    doc.put(ROOT, "workspace", WORKSPACE).unwrap();
    doc.put(ROOT, "owner", person(owner)).unwrap();
    doc
}

/// `changes`, written by `by` on top of `parents`, `step` nanoseconds in.
fn op(
    by: &(SigningKey, DeviceCert),
    parents: Vec<OpId>,
    step: u64,
    changes: Vec<Change>,
) -> SignedMembershipOp {
    SignedMembershipOp::signed(
        WORKSPACE,
        &by.1,
        &by.0,
        parents,
        AT_NS.saturating_add(step),
        MembershipOpCommand::Project { changes },
    )
    .unwrap()
}

fn id(op: &SignedMembershipOp) -> OpId {
    op.id().unwrap()
}

fn adding(who: &DeviceCert, role: Role) -> Change {
    Change::AddMember {
        person: person(who),
        role,
    }
}

/// `doc` holding `ops`, put in the order given.
fn holding(doc: &AutoCommit, ops: &[&SignedMembershipOp]) -> AutoCommit {
    let mut doc = doc.clone();
    for op in ops {
        put_op(&mut doc, op).unwrap();
    }
    doc.commit();
    doc
}

tilo_test_env::scenario! {
    fn membership_is_what_the_held_operations_make_it;

    phase a_workspace_with_no_operations_is_its_owners_alone;
    {
        let owner = device(1);
        let policy = replay(&workspace(&owner.1), WORKSPACE);
        let mut expected = WorkspacePolicy::new(WORKSPACE, person(&owner.1)).with_current_roles();
        expected
            .grants
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        assert_eq!(policy, expected);
        assert!(policy.members.is_empty());
        assert_eq!(
            people(&workspace(&owner.1)),
            Some([person(&owner.1)].into())
        );
    }

    phase every_device_reaches_the_same_membership_from_the_same_operations;
    {
        let (owner, ada, bo, cy) = (device(1), device(3), device(5), device(7));
        let doc = workspace(&owner.1);
        let first = op(
            &owner,
            Vec::new(),
            1,
            vec![adding(&ada.1, Role::Editor), adding(&bo.1, Role::Viewer)],
        );
        // Written at once on top of the same membership: the owner promotes bo
        // while ada removes them.
        let promote = op(
            &owner,
            vec![id(&first)],
            2,
            vec![Change::SetRole {
                person: person(&bo.1),
                role: Role::Editor,
            }],
        );
        let remove = op(
            &ada,
            vec![id(&first)],
            3,
            vec![Change::RemoveMember {
                person: person(&bo.1),
            }],
        );
        let add = op(
            &owner,
            vec![id(&promote)],
            4,
            vec![adding(&cy.1, Role::Viewer)],
        );
        let all = [&first, &promote, &remove, &add];
        let reached = replay(&holding(&doc, &all), WORKSPACE);
        for order in [[3, 2, 1, 0], [0, 2, 1, 3], [1, 3, 0, 2]] {
            let ops: Vec<&SignedMembershipOp> = order.iter().map(|at| all[*at]).collect();
            assert_eq!(replay(&holding(&doc, &ops), WORKSPACE), reached);
        }
        assert_eq!(reached.role_of(&person(&ada.1)), Some(Role::Editor));
        assert_eq!(reached.role_of(&person(&cy.1)), Some(Role::Viewer));
        assert_eq!(heads(&ops(&holding(&doc, &all), WORKSPACE)), {
            let mut heads = vec![id(&remove), id(&add)];
            heads.sort();
            heads
        });
    }

    phase an_operation_its_author_could_not_make_changes_nothing;
    {
        let (owner, viewer, stranger) = (device(1), device(3), device(5));
        let doc = workspace(&owner.1);
        let first = op(&owner, Vec::new(), 1, vec![adding(&viewer.1, Role::Viewer)]);
        // A viewer may not add anyone: the allowed half of their operation goes
        // with the refused one.
        let refused_op = op(
            &viewer,
            vec![id(&first)],
            2,
            vec![adding(&stranger.1, Role::Viewer)],
        );
        let held = replay(&holding(&doc, &[&first]), WORKSPACE);
        assert!(refused(&holding(&doc, &[&first]), &held, &refused_op).is_some());
        assert_eq!(
            replay(&holding(&doc, &[&first, &refused_op]), WORKSPACE),
            held
        );
        // And someone who is no member's operation changes nothing either.
        let outsider = op(
            &stranger,
            Vec::new(),
            3,
            vec![adding(&stranger.1, Role::Editor)],
        );
        assert_eq!(
            replay(&holding(&doc, &[&first, &refused_op, &outsider]), WORKSPACE),
            held
        );
    }

    phase grants_and_roles_are_the_operations_they_name;
    {
        let (owner, ada) = (device(1), device(3));
        let doc = workspace(&owner.1);
        let ada_person = person(&ada.1);
        let granted = roles::administrator_grant(
            WORKSPACE,
            &ada_person,
            tilo_action_policy::Grantee::person(person(&owner.1)),
        );
        let first = op(
            &owner,
            Vec::new(),
            1,
            vec![adding(&ada.1, Role::Editor), Change::Grant(granted.clone())],
        );
        let policy = replay(&holding(&doc, &[&first]), WORKSPACE);
        assert!(policy.grants.contains(&granted));
        // The operation's time is when the grant was given, which a view listing what the
        // workspace shares out says.
        assert_eq!(
            grant_times(&holding(&doc, &[&first]), WORKSPACE).get(&granted.id),
            Some(&(AT_NS + 1))
        );
        let joined = policy.joined.get(&ada_person).copied();
        assert_eq!(joined, Some(AT_NS / 1_000_000));
        // Removing them takes their grants and their admission time with them;
        // inviting them back admits them anew.
        let removed = op(
            &owner,
            vec![id(&first)],
            2_000_000,
            vec![Change::RemoveMember {
                person: ada_person.clone(),
            }],
        );
        let policy = replay(&holding(&doc, &[&first, &removed]), WORKSPACE);
        assert!(!policy.members.contains_key(&ada_person));
        assert!(!policy.grants.iter().any(|grant| grant.id == granted.id));
        let back = op(
            &owner,
            vec![id(&removed)],
            4_000_000,
            vec![adding(&ada.1, Role::Viewer)],
        );
        let policy = replay(&holding(&doc, &[&first, &removed, &back]), WORKSPACE);
        assert_eq!(policy.role_of(&ada_person), Some(Role::Viewer));
        assert_eq!(
            policy.joined.get(&ada_person),
            Some(&(AT_NS / 1_000_000 + 4))
        );
    }

    phase held_operations_are_kept_and_new_ones_prove_their_writer;
    {
        let owner = device(1);
        let doc = workspace(&owner.1);
        let first = op(
            &owner,
            Vec::new(),
            1,
            vec![adding(&device(3).1, Role::Viewer)],
        );
        let before = holding(&doc, &[&first]);
        let second = op(
            &owner,
            vec![id(&first)],
            2,
            vec![adding(&device(5).1, Role::Viewer)],
        );
        assert_eq!(growth(Some(&before), &holding(&before, &[&second]), WORKSPACE), Ok(1));
        let mut removed = before.clone();
        removed
            .delete(ROOT, op::op_key(id(&first)).as_str())
            .unwrap();
        assert!(growth(Some(&before), &removed, WORKSPACE).is_err());
        let mut forged = before.clone();
        let mut bytes = second.to_bytes().unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        forged
            .put(
                ROOT,
                op::op_key(id(&second)).as_str(),
                automerge::ScalarValue::Bytes(bytes),
            )
            .unwrap();
        assert!(growth(Some(&before), &forged, WORKSPACE).is_err());
    }

    phase an_operation_on_every_head_is_carried_onto_the_remembered_membership;
    // A write on top of every head is applied to the membership remembered for
    // the state before it; the carried membership is checked against a fresh
    // replay inside [`replay::carry`] in every test.
    {
        let (owner, ada) = (device(1), device(3));
        let mut doc = workspace(&owner.1);
        doc.commit();
        let _ = replay(&doc, WORKSPACE);
        let before = doc.get_heads();
        let granted = roles::administrator_grant(
            WORKSPACE,
            &person(&ada.1),
            tilo_action_policy::Grantee::person(person(&owner.1)),
        );
        let first = op(
            &owner,
            Vec::new(),
            1,
            vec![adding(&ada.1, Role::Editor), Change::Grant(granted.clone())],
        );
        put_op(&mut doc, &first).unwrap();
        let written = doc.get_changes(&before);
        replay::carry(&before, &doc, &written, WORKSPACE);
        let carried = replay(&doc, WORKSPACE);
        assert_eq!(carried.role_of(&person(&ada.1)), Some(Role::Editor));
        assert_eq!(
            grant_times(&doc, WORKSPACE).get(&granted.id),
            Some(&(AT_NS + 1)),
            "a carried membership names the times of the grants its operations wrote"
        );
    }
}

tilo_test_env::scenario! {
    fn a_take_back_wins_over_a_grant_written_beside_it;

    phase a_grant_written_on_a_copy_that_had_not_heard_the_take_back_is_not_given_again;
    // The person's server takes an administrator's grant back while one of their own devices,
    // whose copy of the workspace had not heard of it, gives that same grant again. The two
    // operations are written on the same membership, so neither came first: the take-back wins,
    // whichever copy either came from.
    {
        let owner = device(1);
        let elsewhere = sibling(1, 21);
        let ada = device(3);
        let doc = workspace(&owner.1);
        let granted = roles::administrator_grant(
            WORKSPACE,
            &person(&ada.1),
            tilo_action_policy::Grantee::person(person(&owner.1)),
        );
        let given = op(&owner, Vec::new(), 1, vec![Change::Grant(granted.clone())]);
        let taken_back = op(
            &owner,
            vec![id(&given)],
            2,
            vec![Change::Revoke(granted.id.clone())],
        );
        let again = op(
            &elsewhere,
            vec![id(&given)],
            3,
            vec![Change::Grant(granted)],
        );
        let policy = replay(&holding(&doc, &[&given, &taken_back, &again]), WORKSPACE);
        assert!(
            !policy.is_administrator(&person(&ada.1)),
            "a grant written beside the take-back is not given again: {:?}",
            policy.grants
        );
    }

    phase a_grant_written_after_the_take_back_is_given;
    {
        let owner = device(1);
        let elsewhere = sibling(1, 21);
        let ada = device(3);
        let doc = workspace(&owner.1);
        let granted = roles::administrator_grant(
            WORKSPACE,
            &person(&ada.1),
            tilo_action_policy::Grantee::person(person(&owner.1)),
        );
        let given = op(&owner, Vec::new(), 1, vec![Change::Grant(granted.clone())]);
        let taken_back = op(
            &owner,
            vec![id(&given)],
            2,
            vec![Change::Revoke(granted.id.clone())],
        );
        let again = op(
            &elsewhere,
            vec![id(&taken_back)],
            3,
            vec![Change::Grant(granted)],
        );
        let policy = replay(&holding(&doc, &[&given, &taken_back, &again]), WORKSPACE);
        assert!(
            policy.is_administrator(&person(&ada.1)),
            "a grant written on top of the take-back is given: {:?}",
            policy.grants
        );
    }
}

/// `doc` listing `certs`' devices among its rows, as a founding writes them.
fn listing(mut doc: AutoCommit, certs: &[&DeviceCert]) -> AutoCommit {
    crate::fixture::list_identities(&mut doc, certs);
    doc.commit();
    doc
}

/// The key the owner made for an agent of theirs in this workspace.
fn owners_agent() -> (SigningKey, DeviceCert) {
    crate::fixture::owners_agent(&SigningKey::from_bytes(&[1; 32]), WORKSPACE)
}

/// The owner's workspace listing Ada, Ada joined as an editor, and Ada's own write saying
/// where its work runs, made after the join.
fn joined_places() -> (AutoCommit, SignedMembershipOp, (SigningKey, DeviceCert)) {
    let owner = device(1);
    let ada = device(3);
    let doc = listing(workspace(&owner.1), &[&owner.1, &ada.1]);
    let joined = op(&owner, Vec::new(), 1, vec![adding(&ada.1, Role::Editor)]);
    let places = op(
        &ada,
        vec![id(&joined)],
        2,
        vec![Change::SetDeviceWork {
            person: person(&ada.1),
            device: hex::encode(ada.1.device_public_key),
            runs: false,
        }],
    );
    (holding(&doc, &[&joined]), places, ada)
}

tilo_test_env::scenario! {
    fn a_replayed_operation_is_judged_as_its_signer_stood_when_it_wrote;

    phase an_agents_operation_grants_nothing_its_person_could;
    {
        let owner = device(1);
        let agent = owners_agent();
        let newcomer = device(5);
        let doc = listing(workspace(&owner.1), &[&owner.1, &agent.1]);
        let first = op(&owner, Vec::new(), 1, vec![adding(&device(3).1, Role::Viewer)]);
        let held = replay(&holding(&doc, &[&first]), WORKSPACE);
        // The owner may add a member; its agent, acting as the agent, may not.
        let theirs = op(
            &agent,
            vec![id(&first)],
            2,
            vec![adding(&newcomer.1, Role::Editor)],
        );
        assert!(
            refused(&holding(&doc, &[&first]), &held, &theirs).is_some(),
            "an agent's operation is the agent's, not its person's"
        );
        assert_eq!(
            replay(&holding(&doc, &[&first, &theirs]), WORKSPACE),
            held,
            "and changes nothing on replay"
        );
        // The same change, made by the owner's own device, applies.
        let owners = op(
            &owner,
            vec![id(&first)],
            3,
            vec![adding(&newcomer.1, Role::Editor)],
        );
        assert!(
            refused(&holding(&doc, &[&first]), &held, &owners).is_none(),
            "the owner makes the change its agent may not"
        );
    }


    phase a_device_revoked_after_its_write_still_holds_on_replay;
    {
        let (before, places, ada) = joined_places();
        assert!(
            refused(&before, &replay(&before, WORKSPACE), &places).is_none(),
            "a member says where its own work runs"
        );
        // Its person revokes it afterwards: the write was made before that and stands.
        let revoked = revoking(
            before,
            3,
            &ada,
            revocation_of(&ada.1, AT_NS.saturating_add(10)),
        );
        assert!(
            refused(&revoked, &replay(&revoked, WORKSPACE), &places).is_none(),
            "a write made before its device's revocation holds on replay"
        );
    }

    phase a_grant_revoked_after_its_write_still_holds_on_replay;
    {
        use collab_types::workspace_grant::{WORKSPACE_GRANTS_KEY, WorkspaceGrant};
        use automerge::{ObjType, ReadDoc as _};
        let (mut revoked, places, ada) = joined_places();
        let grants = match revoked.get(ROOT, WORKSPACE_GRANTS_KEY).unwrap() {
            Some((_, grants)) => grants,
            None => revoked
                .put_object(ROOT, WORKSPACE_GRANTS_KEY, ObjType::Map)
                .unwrap(),
        };
        let grant = WorkspaceGrant {
            id: WorkspaceGrant::id_of(&ada.1.device_public_key),
            person: person(&ada.1),
            device: hex::encode(ada.1.device_public_key),
            name: "Scribe".to_owned(),
            scope: None,
            expires_ms: None,
            parent: None,
            created_ms: 0,
            revoked_ms: Some(AT_NS / 1_000_000 + 10),
        };
        revoked
            .put(
                &grants,
                grant.id.as_str(),
                serde_json::to_string(&grant).unwrap(),
            )
            .unwrap();
        revoked.commit();
        assert!(
            refused(&revoked, &replay(&revoked, WORKSPACE), &places).is_none(),
            "a grant revoked after the write is not read against it"
        );
    }

    phase an_unproven_revocation_entry_stands_for_nothing;
    {
        use automerge::ReadDoc as _;
        let (before, places, ada) = joined_places();
        // An entry no root signed proves nothing, whatever time it names.
        let forged = revoking(
            before,
            3,
            &ada,
            tilo_user_identity::RevocationEntry {
                signature: [0; 64],
                ..revocation_of(&ada.1, AT_NS.saturating_add(10))
            },
        );
        let mut forged = forged;
        // Undo the signing `revoking` gives every entry: this one's signature is not its root's.
        let signature = forged
            .get(ROOT, "peer_identities_v1")
            .unwrap()
            .unwrap()
            .1;
        let bytes = match forged
            .get(&signature, hex::encode(ada.1.device_public_key))
            .unwrap()
        {
            Some((automerge::Value::Scalar(value), _)) => match value.as_ref() {
                automerge::ScalarValue::Bytes(bytes) => bytes.clone(),
                _ => panic!("a row is bytes"),
            },
            _ => panic!("the device is listed"),
        };
        let mut row = crate::state::DeviceRow::decode(&bytes).unwrap();
        if let Some(entry) = row.revocations.first_mut() {
            entry.signature = [0; 64];
        }
        forged
            .put(
                &signature,
                hex::encode(ada.1.device_public_key),
                automerge::ScalarValue::Bytes(row.encode().unwrap()),
            )
            .unwrap();
        forged.commit();
        assert!(
            refused(&forged, &replay(&forged, WORKSPACE), &places).is_some(),
            "a revocation entry that does not verify stands for nothing"
        );
    }

    phase an_agents_grant_is_judged_by_the_agents_own_grants;
    {
        let owner = device(1);
        let agent = owners_agent();
        let newcomer = device(5);
        let doc = listing(workspace(&owner.1), &[&owner.1, &agent.1]);
        let first = op(&owner, Vec::new(), 1, vec![adding(&device(3).1, Role::Viewer)]);
        let held = replay(&holding(&doc, &[&first]), WORKSPACE);
        let grant = roles::administrator_grant(
            WORKSPACE,
            &person(&newcomer.1),
            tilo_action_policy::Grantee::person(person(&owner.1)),
        );
        let theirs = op(&agent, vec![id(&first)], 2, vec![Change::Grant(grant.clone())]);
        assert!(
            refused(&holding(&doc, &[&first]), &held, &theirs).is_some(),
            "an agent's grant is its own grants' to make, never its person's"
        );
        assert_eq!(
            replay(&holding(&doc, &[&first, &theirs]), WORKSPACE),
            held,
            "and changes nothing on replay"
        );
        // The owner's own device, whose grants reach governance, makes the same grant.
        let owners = op(&owner, vec![id(&first)], 3, vec![Change::Grant(grant)]);
        assert!(
            refused(&holding(&doc, &[&first]), &held, &owners).is_none(),
            "the owner grants what its agent may not"
        );
    }
}

/// `doc` carrying `entry` among the revocations of `device`'s identity row, as the device's
/// person root signed it.
fn revoking(
    mut doc: AutoCommit,
    seed: u8,
    (_, cert): &(SigningKey, DeviceCert),
    mut entry: tilo_user_identity::RevocationEntry,
) -> AutoCommit {
    use automerge::{ObjType, ReadDoc as _};
    let rows = match doc.get(ROOT, "peer_identities_v1").unwrap() {
        Some((_, rows)) => rows,
        None => doc
            .put_object(ROOT, "peer_identities_v1", ObjType::Map)
            .unwrap(),
    };
    let bytes = match doc.get(&rows, hex::encode(cert.device_public_key)).unwrap() {
        Some((automerge::Value::Scalar(value), _)) => match value.as_ref() {
            automerge::ScalarValue::Bytes(bytes) => bytes.clone(),
            _ => panic!("a row is bytes"),
        },
        _ => panic!("the device is listed"),
    };
    let mut row = crate::state::DeviceRow::decode(&bytes).unwrap();
    let root = SigningKey::from_bytes(&[seed; 32]);
    entry.user_public_key = cert.user_public_key;
    entry.revoked_device_public_key = cert.device_public_key;
    tilo_user_identity::sign_revocation_entry(&mut entry, &root).unwrap();
    row.revocations.push(entry);
    doc.put(
        &rows,
        hex::encode(cert.device_public_key),
        automerge::ScalarValue::Bytes(row.encode().unwrap()),
    )
    .unwrap();
    doc.commit();
    doc
}

/// The revocation entry `device`'s person signed for it at `at_ns`.
fn revocation_of(device: &DeviceCert, at_ns: u64) -> tilo_user_identity::RevocationEntry {
    tilo_user_identity::RevocationEntry {
        user_public_key: device.user_public_key,
        revoked_device_public_key: device.device_public_key,
        revoked_at_ns: at_ns,
        reason: tilo_user_identity::RevocationReason::Retired,
        signature: [0; 64],
    }
}
