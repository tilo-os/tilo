//! A membership operation counts only in the workspace it was written in. The same person owns
//! two workspaces and the same people are members of both, so an operation of one, its signature
//! intact, names a change the other would allow its author: handed to the other, by a host
//! telling a device it was removed or by a member writing it into the log, it changes nothing
//! there.
use super::*;
use crate::fixture::{Founding, add_member_with, at, device};
use crate::members::{MembershipOpCommand, SignedMembershipOp};
use crate::{NeighbourMsg, TransportOrigin};
use tilo_action_policy::Change;

const A: &str = "3d0c1f5e-8a2b-4c6d-9e1f-a0b1c2d3e4f5";
const B: &str = "7e4a2b9c-1d3f-4a5b-8c6d-e7f8091a2b3c";

/// The owner's device, and a workspace of theirs named `workspace`.
fn owned(owner: &(SigningKey, DeviceCert), workspace: &str) -> StatePeer {
    Founding::by(owner).named(workspace).peer()
}

/// The operation `peer`'s workspace holds that makes `change`, as its bytes are stored.
fn stored_op(peer: &StatePeer, change: impl Fn(&Change) -> bool) -> Vec<u8> {
    crate::members::replay::raw(peer.admitted_workspace().unwrap())
        .into_values()
        .find(|bytes| {
            SignedMembershipOp::from_bytes(bytes).is_ok_and(|op| {
                matches!(&op.command, MembershipOpCommand::Project { changes }
                    if changes.iter().any(&change))
            })
        })
        .expect("the workspace holds the operation")
}

fn is_member(peer: &StatePeer, person: &[u8; 32]) -> bool {
    peer.governance()
        .member_policy()
        .unwrap()
        .is_member(&hex::encode(person))
}

tilo_test_env::scenario! {
    fn an_operation_counts_only_in_the_workspace_it_was_written_in;

    phase a_removal_from_another_workspace_ends_nothing_here;
    // A host hands a device that was away its person's removal, and the device lets its copy go
    // only once the removal verifies against the membership it holds. The owner removed X from
    // A: that removal, handed on as B's, keeps X in B. B's own removal of X is honoured.
    {
        let now = at();
        let owner = device(1, 2);
        let mut a = owned(&owner, A);
        let mut b = owned(&owner, B);
        let (_, x, _) = add_member_with(&mut a, &owner.0, now, 40, 41);
        assert_eq!(add_member_with(&mut b, &owner.0, now, 40, 41).1, x, "one device in both");
        assert!(a.governance_mut().remove_member(x.user_public_key, &owner.0, now).unwrap());
        let from_a = a.governance().removal_of(&x.user_public_key).expect("A removed X");
        assert!(
            b.governance().removal_verifies(&from_a, &x.user_public_key).is_err(),
            "A's removal of X does not remove X from B"
        );
        assert!(is_member(&b, &x.user_public_key), "X keeps B");

        assert!(b.governance_mut().remove_member(x.user_public_key, &owner.0, now).unwrap());
        let from_b = b.governance().removal_of(&x.user_public_key).expect("B removed X");
        assert_eq!(b.governance().removal_verifies(&from_b, &x.user_public_key), Ok(()));
        assert!(
            b.governance().removal_verifies(&from_a, &x.user_public_key).is_err(),
            "A's removal still names nothing of B's"
        );
    }

    phase an_operation_written_into_another_workspaces_log_is_refused;
    // An editor of B writes the owner's first membership change in A, AddMember{bob}, into B's
    // log as it stands, and sends it as B's. B refuses the batch and bob is no member of B.
    {
        let now = at();
        let owner = device(1, 2);
        let (_, bob) = device(42, 43);
        let mut a = owned(&owner, A);
        let mut b = owned(&owner, B);
        let (_, editor, _) = add_member_with(&mut b, &owner.0, now, 50, 51);
        assert!(
            a.governance_mut()
                .declare_member(bob.user_public_key, crate::join::Role::Editor, false, None, &owner.0, now)
                .unwrap()
        );
        let bob_hex = hex::encode(bob.user_public_key);
        let from_a = SignedMembershipOp::from_bytes(&stored_op(&a, |change| {
            matches!(change, Change::AddMember { person, .. } if *person == bob_hex)
        }))
        .unwrap();

        let mut doc = b.admitted_workspace().unwrap().clone();
        doc.set_actor(automerge::ActorId::from(editor.device_public_key.to_vec()));
        let heads = doc.get_heads();
        crate::members::put_op(&mut doc, &from_a).unwrap();
        doc.commit();
        let changes = doc
            .get_changes(&heads)
            .into_iter()
            .map(|change| change.raw_bytes().to_vec())
            .collect();
        let taken = b.receive_from(
            TransportOrigin::ServerDelta(editor.device_public_key),
            NeighbourMsg::SyncResp {
                changes,
                workspace: B.into(),
            },
            now,
        );
        assert!(!is_member(&b, &bob.user_public_key), "bob is no member of B");
        let refused = match taken {
            Err(error) => error.to_string(),
            Ok(report) => {
                assert!(report.rejected > 0, "B takes A's operation in: {report:?}");
                format!("{report:?}")
            }
        };
        assert!(
            refused.contains("not signed by its author's device"),
            "B refuses A's operation as unsigned here: {refused}"
        );
    }
}
