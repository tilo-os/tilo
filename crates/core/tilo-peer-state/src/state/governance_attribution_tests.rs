//! A governance change says who wrote it and when by itself: its actor is the writing device, whose
//! certificate among the workspace's own rows names the person it belongs to, and its time is the
//! second it was made. Nothing writes either again as a change message.
use super::*;
use automerge::Change;

const WORKSPACE: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
/// The second the workspace is made and named at, so a stamp of 0 is the clock rather than
/// the caller's time.
const MADE_AT: u64 = 1_800_000_000;

fn device(root: &SigningKey, seed: u8) -> (SigningKey, DeviceCert) {
    let key = SigningKey::from_bytes(&[seed; 32]);
    let cert = crate::fixture::cert(root, &key, tilo_user_identity::DeviceCapabilities::member());
    (key, cert)
}

/// Each change's time, and the person the workspace's rows certify its actor for.
fn stamps(peer: &StatePeer, changes: &[Vec<u8>]) -> Vec<(i64, Option<String>)> {
    let now = SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_secs(MADE_AT))
        .unwrap();
    changes
        .iter()
        .map(|bytes| {
            let change = Change::from_bytes(bytes.clone()).unwrap();
            assert_eq!(
                change.message(),
                None,
                "a governance change writes no message"
            );
            let actor = change.actor_id().to_bytes().try_into().unwrap();
            let person = peer
                .certificate(&actor, now)
                .ok()
                .map(|cert| hex::encode(cert.user_public_key));
            (change.timestamp(), person)
        })
        .collect()
}

tilo_test_env::scenario! {
    fn governance_changes_name_their_writer_and_their_time;

    phase a_founded_workspace_and_its_rename_carry_both;
    {
        let root = SigningKey::from_bytes(&[1; 32]);
        let made = SystemTime::UNIX_EPOCH
            .checked_add(Duration::from_secs(MADE_AT))
            .unwrap();
        let (key, cert) = device(&root, 2);
        let roster = vec![cert.clone()];
        let founder = hex::encode(cert.user_public_key);
        let mut peer = StatePeer::new(
            WORKSPACE,
            cert.clone(),
            roster.clone(),
            RevocationList::new(),
            made,
        )
        .unwrap();
        peer.install_seed(
            workspace_seed(WORKSPACE, (&cert, &key), &roster, "Workspace", made).unwrap(),
            std::sync::Arc::new(key.clone()),
            made,
        )
        .unwrap();
        // The workspace the seed made: its creation and its naming are someone's changes too.
        let seeded = peer.workspace_changes_since(&[]);
        assert!(!seeded.is_empty(), "the seed wrote the workspace");
        for (time, person) in stamps(&peer, &seeded) {
            assert_eq!(time, i64::try_from(MADE_AT).unwrap(), "a governance change is stamped when it is made");
            assert_eq!(person.as_deref(), Some(founder.as_str()), "the founder's device is certified for them");
        }
        let heads = peer.workspace_heads().unwrap();
        let renaming = SystemTime::UNIX_EPOCH
            .checked_add(Duration::from_secs(MADE_AT + 60))
            .unwrap();
        peer.governance_mut()
            .author_workspace_name("Named", &key, renaming)
            .unwrap();
        let written = peer.workspace_changes_since(&heads);
        assert_eq!(
            written.len(),
            1,
            "the rename and the operation recording what it moved are one change"
        );
        let renamed_at = i64::try_from(MADE_AT + 60).unwrap();
        for (time, person) in stamps(&peer, &written) {
            assert_eq!(time, renamed_at, "the rename's own time");
            assert_eq!(person.as_deref(), Some(founder.as_str()), "the renamer's device is certified for them");
        }
    }
}

/// An action an app runs writes its governance change as, and signed by, the device that ran it,
/// its attribution untouched: its message names the action, its actor the device.
#[test]
fn an_apps_action_is_signed_as_the_device_and_keeps_its_attribution() {
    let (mut peer, authority, ..) = crate::fixture::seeded();
    let person =
        crate::admission_tests::add_member_with(&mut peer, &authority, crate::fixture::at(), 7, 8)
            .2;
    let heads = peer.workspace_heads().unwrap();
    let ban = tilo_action_policy::roles::governance::BAN;
    peer.stamp_action(
        ban,
        tilo_member_types::Actor::Member(tilo_member_types::MemberId::person(hex::encode(person))),
    );
    peer.governance_mut()
        .ban_member(person, &authority, crate::fixture::at())
        .unwrap();
    peer.clear_action_stamp();

    let written = peer.workspace_changes_since(&heads);
    let last = Change::try_from(written.last().unwrap().as_slice()).unwrap();
    let device = authority.verifying_key().to_bytes();
    assert_eq!(
        (
            crate::workspace::signature::signer_of(&last),
            last.actor_id().clone(),
        ),
        (Some(device), crate::workspace_device_actor_at(&device, 0)),
        "the device that ran the action signed its change, under its own actor"
    );
    assert!(
        last.message().is_some_and(|message| {
            collab_types::Stamp::of_message(message).is_some_and(|stamp| stamp.verb == ban)
        }),
        "the change still names the action it carries out"
    );
}
