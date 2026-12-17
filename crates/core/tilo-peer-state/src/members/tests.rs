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
