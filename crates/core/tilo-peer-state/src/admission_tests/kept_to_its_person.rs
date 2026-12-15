//! A person's own workspace gives no one else a grant, whichever way the grant comes in and
//! whomever it names.
use super::editor::owner_signs;
use super::*;
use tilo_action_policy::{Answer, Grant, Grantee, Role, TreePath};
use tilo_action_types::KindSet;

/// The owner's device of a person's own workspace, and a copy of it holding nothing else.
fn own() -> (crate::fixture::Founding, (SigningKey, DeviceCert), String) {
    let (now, owner) = (crate::fixture::at(), crate::fixture::device(1, 2));
    let ws = tilo_action_policy::roles::person_workspace_id(&owner.1.user_public_key);
    let founding = crate::fixture::Founding::by(&owner).named(&ws).at(now);
    (founding, owner, ws)
}

/// A grant over the whole of `ws` to `to`, given by `owner`'s person.
fn grant(ws: &str, id: &str, to: Grantee, owner: &DeviceCert) -> Grant {
    let by = Grantee::person(hex::encode(owner.user_public_key));
    let node = TreePath::workspace(ws);
    Grant::new(id, to, node, KindSet::READ, Answer::Allow, by)
}

/// Whether `peer`'s workspace holds `grant`.
fn holds(peer: &StatePeer, grant: &Grant) -> bool {
    let policy = peer.governance().member_policy();
    policy.is_ok_and(|policy| policy.grants.contains(grant))
}

/// A compacted base carrying a grant to someone else, which a build that skips the check wrote
/// on the owner's own device, is refused by a copy that holds the workspace. A joining device's
/// first copy holds nothing to compare with: it takes what the owner signed, as an older build let
/// them give it ([`a_first_copy_judges_a_grant_by_who_signed_it`] for what anyone else signed).
#[test]
fn a_base_or_a_first_copy_giving_another_a_grant_is_refused() {
    let (founding, owner, ws) = own();
    let now = crate::fixture::at();
    let (_, stranger) = crate::fixture::device(63, 64);
    let to = Grantee::person(hex::encode(stranger.user_public_key));
    let based = |given: &Grant| {
        let mut held = founding.peer();
        let mut maker = held.clone();
        let mut doc = maker.admitted_workspace().unwrap().clone();
        owner_signs(&mut doc, &owner, now, vec![Change::Grant(given.clone())]);
        maker.keep_unjudged(doc);
        assert!(maker.compact_workspace(&owner.1, &owner.0, now).unwrap());
        assert!(holds(&maker, given));
        let base = maker.workspace_message();
        let from = TransportOrigin::ServerDelta(owner.1.device_public_key);
        let held_took = held.receive_from(from, base.clone(), now);
        let mut first = founding.empty();
        let first_took = first.receive_from(from, base, now);
        let took = (holds(&held, given), holds(&first, given));
        (took, format!("{held_took:?} {first_took:?}"))
    };
    let by_owner = grant(&ws, "given", to, &owner.1);
    let (took, said) = based(&by_owner);
    assert_eq!(took, (false, true), "given by the owner: {said}");
}

/// A grant reaching someone else is refused whatever it names: another person's device, a role
/// or a custom role a guest an older build let in holds. A grant to an app, which runs as the
/// person, is still written.
#[test]
fn a_grant_reaching_another_is_refused_whatever_it_names() {
    let (founding, owner, ws) = own();
    let now = crate::fixture::at();
    let mut legacy = founding.peer();
    let (_, guest) = crate::fixture::device(61, 62);
    let (_, stranger) = crate::fixture::device(63, 64);
    let person = hex::encode(guest.user_public_key);
    let mut doc = legacy.admitted_workspace().unwrap().clone();
    let let_in = vec![
        Change::AddMember {
            person: person.clone(),
            role: Role::Viewer,
        },
        Change::DefineRole {
            id: "helpers".into(),
            name: "Helpers".into(),
        },
        Change::SetMemberCustomRole {
            person,
            role: "helpers".into(),
            assigned: true,
        },
    ];
    owner_signs(&mut doc, &owner, now, let_in);
    legacy.keep_unjudged(doc);
    let gives = |to: Grantee| {
        let mut copy = legacy.clone();
        let given = grant(&ws, "given", to, &owner.1);
        let written =
            copy.governance_mut()
                .put_member_grants(std::slice::from_ref(&given), &owner.0, now);
        written.is_ok() && holds(&copy, &given)
    };
    let kinds = [
        ("device", Grantee::Device(stranger.device_public_key)),
        ("role", Grantee::Role(Role::Viewer)),
        ("custom role", Grantee::CustomRole("helpers".into())),
    ];
    let reached: Vec<_> = kinds
        .into_iter()
        .filter(|(_, to)| gives(to.clone()))
        .map(|(kind, _)| kind)
        .collect();
    assert!(reached.is_empty(), "given to someone else by: {reached:?}");
    assert!(gives(Grantee::App("files".into())), "an app's grant");
}

/// A site that founded a person's own workspace and handed it to them on their root's word acts
/// in it while the word stands, not once they take it back, and again on a later word of theirs,
/// which the site itself carries in.
#[test]
fn a_site_acts_in_a_persons_workspace_only_while_their_word_stands() {
    use ed25519_dalek::Signer as _;
    let now = crate::fixture::at();
    let (site, (person_key, person)) = (crate::fixture::device(5, 6), crate::fixture::device(1, 2));
    let (root, owner) = (crate::fixture::key(1), person.user_public_key);
    let ws = tilo_action_policy::roles::person_workspace_id(&owner);
    let founding = crate::fixture::Founding::by(&site).named(&ws).at(now);
    let mut peer = founding.with([&person]).peer();
    let host = hex::encode(site.1.device_public_key);
    let word = |generation| {
        let said =
            tilo_action_policy::kept_for_statement(&hex::encode(owner), &host, &ws, generation);
        Some(hex::encode(root.sign(&said).to_bytes()))
    };
    let kept = |generation, word| Change::SetKeptFor {
        host: host.clone(),
        generation,
        word,
    };
    assert!(
        peer.governance_mut()
            .transfer_ownership(owner, &site.0, now)
            .unwrap()
    );
    let given = peer
        .governance_mut()
        .change_member_list(kept(1, word(1)), &site.0, now);
    assert!(given.unwrap());
    assert!(
        peer.role(&site.1.device_public_key, now).is_ok(),
        "the site keeps it for them"
    );
    let back = peer
        .governance_mut()
        .change_member_list(kept(1, None), &person_key, now);
    assert!(back.unwrap());
    let role = peer.role(&site.1.device_public_key, now);
    assert!(
        role.is_err(),
        "the site acts once its word is taken back: {role:?}"
    );
    let mut persons = peer.clone();
    let had = persons.workspace_heads().unwrap();
    let again = peer
        .governance_mut()
        .change_member_list(kept(2, word(2)), &site.0, now);
    assert!(again.unwrap(), "the site carries a later word in");
    assert!(
        peer.role(&site.1.device_public_key, now).is_ok(),
        "and keeps it for them again"
    );
    let from = TransportOrigin::ServerDelta(site.1.device_public_key);
    let changes = peer.workspace_changes_since(&had);
    let workspace = ws.clone();
    let took = persons.receive_from(from, NeighbourMsg::SyncResp { changes, workspace }, now);
    let role = persons.role(&site.1.device_public_key, now);
    assert!(
        role.is_ok(),
        "a copy of theirs takes the word from it: {took:?} {role:?}"
    );
}

/// Taking back the word a site that founded a person's own workspace kept it on takes the site's
/// person out with it, in the same signed change: they are listed nowhere, hold no role, and a
/// device of the person starting afresh takes a first copy of the workspace in, whether the site's
/// device row stays or is forgotten after.
#[test]
fn a_word_taken_back_takes_the_sites_person_out_and_their_devices_still_join() {
    use ed25519_dalek::Signer as _;
    let now = crate::fixture::at();
    let (site, (person_key, person)) = (crate::fixture::device(5, 6), crate::fixture::device(1, 2));
    let (root, owner) = (crate::fixture::key(1), person.user_public_key);
    let ws = tilo_action_policy::roles::person_workspace_id(&owner);
    let founding = crate::fixture::Founding::by(&site)
        .named(&ws)
        .at(now)
        .with([&person]);
    let mut peer = founding.peer();
    let host = hex::encode(site.1.device_public_key);
    let said = tilo_action_policy::kept_for_statement(&hex::encode(owner), &host, &ws, 1);
    let word = Change::SetKeptFor {
        host,
        generation: 1,
        word: Some(hex::encode(root.sign(&said).to_bytes())),
    };
    assert!(
        peer.governance_mut()
            .transfer_ownership(owner, &site.0, now)
            .unwrap()
    );
    assert!(
        peer.governance_mut()
            .change_member_list(word, &site.0, now)
            .unwrap()
    );
    let device = site.1.device_public_key;
    let took = peer
        .governance_mut()
        .take_back_word(&device, &person_key, now);
    assert!(took.unwrap(), "the person takes their word back");
    let site_person = hex::encode(site.1.user_public_key);
    let mut wrong = Vec::new();
    for forgotten in [false, true] {
        let mut held = peer.clone();
        if forgotten {
            let forgot = held
                .governance_mut()
                .forget_device(device, &person_key, now);
            assert!(forgot.unwrap(), "the site's row is forgotten");
        }
        let policy = held.governance().member_policy().unwrap();
        let list = held.governance().member_list(now).unwrap();
        let listed = format!("{:?}", list.members).contains(&site_person);
        // A device of theirs holding nothing of it yet, as one that starts afresh.
        let mut first = founding.empty();
        first.write_as_device(person.device_public_key);
        let from = TransportOrigin::ServerDelta(person.device_public_key);
        let joined = first.receive_from(from, held.workspace_message(), now);
        let joined = joined.is_ok()
            && (first.governance().member_policy()).is_ok_and(|p| p.is_owner(&hex::encode(owner)));
        let found = [
            (
                "its person a member",
                policy.members.contains_key(&site_person),
            ),
            ("its person listed", listed),
            ("the site acting", held.role(&device, now).is_ok()),
            ("a device of theirs refused", !joined),
        ];
        wrong.extend(
            (found.into_iter())
                .filter(|(_, found)| *found)
                .map(|(what, _)| (forgotten, what)),
        );
    }
    assert!(wrong.is_empty(), "(row forgotten, what stays): {wrong:?}");
}

/// A device and the key it signs with.
type Keyed = (SigningKey, DeviceCert);

/// Two sites of one person keeping another person's own workspace on their word, founded by the
/// first, a copy holding it, and the person's device.
fn site_kept() -> (crate::fixture::Founding, StatePeer, [Keyed; 2], Keyed) {
    use ed25519_dalek::Signer as _;
    let now = crate::fixture::at();
    let (site, other_site) = (crate::fixture::device(5, 6), crate::fixture::device(5, 7));
    let person = crate::fixture::device(1, 2);
    let (root, owner) = (crate::fixture::key(1), person.1.user_public_key);
    let ws = tilo_action_policy::roles::person_workspace_id(&owner);
    let founding =
        (crate::fixture::Founding::by(&site).named(&ws).at(now)).with([&person.1, &other_site.1]);
    let mut peer = founding.peer();
    assert!(
        peer.governance_mut()
            .transfer_ownership(owner, &site.0, now)
            .unwrap()
    );
    for (key, device) in [&site, &other_site] {
        let host = hex::encode(device.device_public_key);
        let said = tilo_action_policy::kept_for_statement(&hex::encode(owner), &host, &ws, 1);
        let word = Change::SetKeptFor {
            host,
            generation: 1,
            word: Some(hex::encode(root.sign(&said).to_bytes())),
        };
        assert!(
            peer.governance_mut()
                .change_member_list(word, key, now)
                .unwrap()
        );
    }
    (founding, peer, [site, other_site], person)
}

/// A grant someone else signs is theirs, whatever it says gave it: a site naming the owner as
/// its giver gives a first copy of the person's device nothing.
#[test]
fn a_first_copy_judges_a_grant_by_who_signed_it() {
    let now = crate::fixture::at();
    let (founding, mut peer, [site, _], person) = site_kept();
    let (_, stranger) = crate::fixture::device(63, 64);
    let ws = tilo_action_policy::roles::person_workspace_id(&person.1.user_public_key);
    let said_by_owner = grant(
        &ws,
        "said",
        Grantee::person(hex::encode(stranger.user_public_key)),
        &person.1,
    );
    let mut doc = peer.admitted_workspace().unwrap().clone();
    owner_signs(
        &mut doc,
        &site,
        now,
        vec![Change::Grant(said_by_owner.clone())],
    );
    peer.keep_unjudged(doc);
    let mut first = founding.empty();
    first.write_as_device(person.1.device_public_key);
    let from = TransportOrigin::ServerDelta(person.1.device_public_key);
    let took = first.receive_from(from, peer.workspace_message(), now);
    assert!(
        !holds(&first, &said_by_owner),
        "a first copy took the site's grant as the owner's: {took:?}"
    );
}

/// A person with two sites keeping their own workspace keeps their place while the word for one
/// of them stands, and loses it with the last.
#[test]
fn a_persons_place_goes_with_the_last_word_for_their_sites() {
    let now = crate::fixture::at();
    let (_, mut peer, [site, other_site], person) = site_kept();
    let keeper = hex::encode(site.1.user_public_key);
    let member = |peer: &StatePeer| {
        let policy = peer.governance().member_policy().unwrap();
        policy.members.contains_key(&keeper)
    };
    assert!(member(&peer), "the sites' person holds a place");
    let back = |peer: &mut StatePeer, device: &DeviceCert| {
        let device = device.device_public_key;
        peer.governance_mut()
            .take_back_word(&device, &person.0, now)
    };
    assert!(back(&mut peer, &site.1).unwrap());
    assert!(member(&peer), "the word for the other site still stands");
    assert!(back(&mut peer, &other_site.1).unwrap());
    assert!(!member(&peer), "their place goes with the last word");
}
