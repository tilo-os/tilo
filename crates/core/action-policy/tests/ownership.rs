//! A workspace's owner hands it to another person, and nobody else does: the
//! person becomes its owner, and the owner they replace stays in it as an
//! Editor and one of its administrators.

use tilo_action_policy::{
    Answer, Authority, Change, Context, Grant, Grantee, Refusal, Role, TreePath, WorkspacePolicy,
    roles,
};
use tilo_action_types::{ActionKind, KindSet};

const NOW: u64 = 1_000_000;
const OWNER: &str = "a11ce";
const BOB: &str = "b0b";
const CAROL: &str = "ca401";

fn cx() -> Context<'static> {
    Context::at(NOW)
}

fn hand(workspace: &mut WorkspacePolicy, actor: &str, person: &str) -> Result<(), Refusal> {
    let authority = workspace.clone();
    let authority = Authority::person(authority.party(actor));
    workspace.apply(
        actor,
        &authority,
        Change::TransferOwnership {
            person: person.to_owned(),
        },
        &cx(),
        false,
    )
}

tilo_test_env::scenario! {
    fn an_owner_hands_the_workspace_over;

    phase the_owner_hands_it_over_and_stays_as_an_administrator;
    {
        let mut workspace = WorkspacePolicy::new("r", OWNER);
        workspace.members.insert(BOB.to_owned(), Role::Editor.into());
        workspace.grants.push(roles::administrator_grant(
            "r",
            BOB,
            Grantee::person(OWNER),
        ));
        hand(&mut workspace, OWNER, BOB).unwrap();
        assert_eq!(workspace.owner(), Some(BOB));
        assert_eq!(workspace.role_of(BOB), Some(Role::Owner));
        assert!(!workspace.members.contains_key(BOB), "an owner is no member");
        assert!(!workspace.is_administrator(BOB), "the owner administers by being owner");
        assert_eq!(workspace.role_of(OWNER), Some(Role::Editor));
        assert!(workspace.is_administrator(OWNER));
        assert_eq!(workspace.joined.get(OWNER), Some(&NOW));
        // The new owner unmakes the administrator they replaced.
        let bob = Authority::person(workspace.party(BOB));
        assert!(workspace.may_unmake_administrators(BOB, &bob, &cx()));
        let held = workspace.clone();
        let owner = Authority::person(held.party(OWNER));
        assert!(!held.may_unmake_administrators(OWNER, &owner, &cx()));
    }

    phase a_workspace_goes_to_someone_not_yet_in_it;
    {
        let mut workspace = WorkspacePolicy::new("r", OWNER);
        hand(&mut workspace, OWNER, CAROL).unwrap();
        assert_eq!(workspace.owner(), Some(CAROL));
        assert!(workspace.is_administrator(OWNER));
    }

    phase nobody_else_hands_it_over;
    {
        let mut workspace = WorkspacePolicy::new("r", OWNER);
        workspace.members.insert(BOB.to_owned(), Role::Editor.into());
        workspace.grants.push(roles::administrator_grant(
            "r",
            BOB,
            Grantee::person(OWNER),
        ));
        workspace.grants.push(roles::administrator_moderation_grant(
            "r",
            BOB,
            Grantee::person(OWNER),
        ));
        let before = workspace.clone();
        assert_eq!(
            hand(&mut workspace, BOB, BOB),
            Err(Refusal::OwnershipByOwner),
            "an administrator does not take it"
        );
        assert_eq!(
            hand(&mut workspace, BOB, CAROL),
            Err(Refusal::OwnershipByOwner),
            "nor hand it to anyone"
        );
        assert_eq!(hand(&mut workspace, OWNER, OWNER), Err(Refusal::Owner));
        assert_eq!(workspace, before, "a refused transfer changes nothing");
    }

    phase a_banned_person_is_handed_nothing;
    {
        let mut workspace = WorkspacePolicy::new("r", OWNER);
        workspace.members.insert(BOB.to_owned(), Role::Editor.into());
        let owner = workspace.clone();
        workspace
            .apply(
                OWNER,
                &Authority::person(owner.party(OWNER)),
                Change::Ban {
                    person: BOB.to_owned(),
                },
                &cx(),
                false,
            )
            .unwrap();
        assert_eq!(
            hand(&mut workspace, OWNER, BOB),
            Err(Refusal::Banned(BOB.to_owned()))
        );
    }
}

/// A device's settings (`settings/devices/<device>/settings/<name>`) are its owner's: kept in the
/// person's own workspace, written there by them or by someone they granted, and never by a person
/// who administers the workspace the device is in.
fn displays(workspace: &str, device: &[u8; 32]) -> TreePath {
    TreePath::workspace(workspace)
        .app(tilo_app_id::apps::SETTINGS)
        .kind("settings.display")
        .resource(format!("devices/{}/settings/display", hex::encode(device)))
}

tilo_test_env::scenario! {
    fn a_devices_settings_are_its_owners_alone;

    phase the_persons_workspace_admits_them;
    {
        let root = [3u8; 32];
        let owner = hex::encode(root);
        let workspace = WorkspacePolicy::new(roles::person_workspace_id(&root), owner.clone());
        let authority = Authority::person(workspace.party(&owner));
        assert_eq!(
            authority
                .decide(&displays(&workspace.workspace, &root), ActionKind::Undoable, &cx())
                .answer,
            Answer::Allow,
            "the person writes their own device's settings"
        );
    }

    phase a_governing_role_in_a_shared_workspace_reaches_no_other_persons_device;
    {
        let root = [3u8; 32];
        let founder = [4u8; 32];
        let mut workspace = WorkspacePolicy::new("shared", hex::encode(founder));
        workspace.members.insert(hex::encode(root), Role::Editor.into());
        let node = displays("shared", &root);
        let owner = Authority::person(workspace.party(&hex::encode(founder)));
        assert_eq!(
            owner.decide(&node, ActionKind::Undoable, &cx()).answer,
            Answer::Deny,
            "the workspace's owner writes no other person's device"
        );
        let editor = Authority::person(workspace.party(&hex::encode(root)));
        assert_eq!(
            editor.decide(&node, ActionKind::Undoable, &cx()).answer,
            Answer::Deny,
            "nor does the role a member holds"
        );
    }

    phase a_grant_naming_the_person_admits_them;
    {
        let root = [3u8; 32];
        let guest = [5u8; 32];
        let mut workspace = WorkspacePolicy::new(roles::person_workspace_id(&root), hex::encode(root));
        let node = displays(&workspace.workspace, &root);
        workspace.grant(Grant::new(
            "displays-for-a-guest",
            Grantee::person(hex::encode(guest)),
            node.clone(),
            KindSet::UNDOABLE,
            Answer::Allow,
            Grantee::person(hex::encode(root)),
        ));
        let guest = Authority::person(workspace.party(&hex::encode(guest)));
        assert_eq!(
            guest.decide(&node, ActionKind::Undoable, &cx()).answer,
            Answer::Allow,
            "someone the device's person granted writes them"
        );
    }
}

tilo_test_env::scenario! {
    fn a_device_keeps_a_workspace_for_its_owner_only_on_their_roots_word;

    phase a_word_that_stands_holds_and_only_a_later_one_stands_after_it_is_taken_back;
    {
        use ed25519_dalek::{Signer as _, SigningKey};
        let (root, site, other) = ([3u8; 32], [7u8; 32], [8u8; 32]);
        let root = SigningKey::from_bytes(&root);
        let owner = hex::encode(root.verifying_key().to_bytes());
        let id = roles::person_workspace_id(&root.verifying_key().to_bytes());
        let mut workspace = WorkspacePolicy::new(id.clone(), owner.clone());
        let word = |host: &[u8; 32], workspace: &str, generation| {
            let host = hex::encode(host);
            let said = tilo_action_policy::kept_for_statement(&owner, &host, workspace, generation);
            Some(hex::encode(root.sign(&said).to_bytes()))
        };
        let mut say = |actor: &str, generation, word: Option<String>| {
            let authority = workspace.clone();
            let authority = Authority::person(authority.party(actor));
            let change = Change::SetKeptFor { host: hex::encode(site), generation, word };
            let said = workspace.apply(actor, &authority, change, &cx(), false);
            (said, workspace.kept_for_owner(&site))
        };
        // Its word for another device, for another workspace or another generation, keeps
        // nothing for the site.
        assert!(say(BOB, 1, word(&other, &id, 1)).0.is_err(), "a word copied from another device");
        assert!(say(BOB, 1, word(&site, "elsewhere", 1)).0.is_err(), "nor one for elsewhere");
        assert!(say(BOB, 2, word(&site, &id, 1)).0.is_err(), "nor one of another generation");
        assert!(matches!(say(BOB, 1, word(&site, &id, 1)), (Ok(()), true)), "its own word holds");
        assert!(say(BOB, 1, None).0.is_err(), "only the owner takes it back");
        assert!(say(&owner, 0, None).0.is_err(), "and only the word that stands");
        assert!(matches!(say(&owner, 1, None), (Ok(()), false)), "taken back, it holds no more");
        assert!(say(BOB, 1, word(&site, &id, 1)).0.is_err(), "the same word is not taken again");
        assert!(say(BOB, 0, word(&site, &id, 0)).0.is_err(), "nor an earlier one");
        assert!(matches!(say(BOB, 2, word(&site, &id, 2)), (Ok(()), true)), "a later word holds");
    }
}
