use super::*;
use crate::StatePeer;
use crate::state::DeviceRow;
use crate::state::now_ns;
use crate::verified_certificate::VerifiedCertificate;

/// The app whose records keep a workspace's layout and each person's view of it.
const LAYOUT: &str = "so.tilo.browser-desktop";
use automerge::ROOT;
use automerge::ReadDoc;
use automerge::transaction::Transactable;
use ed25519_dalek::SigningKey;
use tilo_action_policy::Grant;
use tilo_action_policy::{Answer, Grantee, TreePath, roles};
use tilo_action_types::{ActionKind, KindSet};
use web_time::Duration;

/// The person tests name the workspace's owner, and the device they sign with.
fn owner() -> (SigningKey, tilo_user_identity::DeviceCert) {
    crate::members::op::tests_support::device(200)
}
/// Sign `change` into the workspace as its owner: the test owner's device, or
/// the seeded device of the person the owner row names instead.
fn sign_as_owner(peer: &mut StatePeer, change: tilo_action_policy::Change) {
    let named = peer
        .core
        .workspace_doc
        .as_deref()
        .and_then(|doc| doc.get(ROOT, "owner").ok().flatten())
        .and_then(|(value, _)| value.into_string().ok());
    let signer = if named.as_deref() == Some(hex::encode(owner().1.user_public_key).as_str()) {
        owner()
    } else {
        let key = SigningKey::from_bytes(&[2; 32]);
        let cert = peer.core.certificates[&key.verifying_key().to_bytes()]
            .as_ref()
            .clone();
        (key, cert)
    };
    let workspace = peer.core.workspace_doc.as_mut().unwrap();
    // The device writes as itself and signs what it writes, as every device does.
    let actor = automerge::ActorId::from(signer.1.device_public_key.to_vec());
    if workspace.get_actor() != &actor {
        workspace.set_actor(actor);
    }
    crate::members::op::tests_support::sign_into(workspace, &signer, 1_000, vec![change]);
    crate::fixture::sign_pending(workspace, &signer.0);
}
fn put_member(peer: &mut StatePeer, person: &str, role: Role) {
    let doc = peer.core.workspace_doc.as_deref().unwrap();
    let member = crate::members::replay_declared(doc)
        .members
        .contains_key(person);
    let person = person.to_owned();
    let change = if member {
        tilo_action_policy::Change::SetRole { person, role }
    } else {
        tilo_action_policy::Change::AddMember { person, role }
    };
    sign_as_owner(peer, change);
}
fn put_grant(peer: &mut StatePeer, grant: &Grant) {
    sign_as_owner(peer, tilo_action_policy::Change::Grant(grant.clone()));
}
fn fixture() -> (StatePeer, [u8; 32], SystemTime) {
    let (mut peer, _, _, cert, now) = crate::admission_tests::seeded();
    let workspace = peer.core.workspace_doc.as_mut().unwrap();
    workspace
        .put(ROOT, "owner", hex::encode(owner().1.user_public_key))
        .unwrap();
    workspace.commit();
    put_member(&mut peer, &hex::encode(cert.user_public_key), Role::Editor);
    (peer, cert.device_public_key, now)
}
tilo_test_env::scenario! {
    fn a_devices_current_membership_decides_what_it_may;

    phase current_member_rechecks_removal;
    {
        let (mut peer, source, now) = fixture();
        let expected = peer.permissions(source, now).unwrap();
        assert_eq!(peer.role(&source, now).unwrap(), Role::Editor);
        // A blocked member is no longer current.
        let block = expected.policy.block(
            expected.person_id().unwrap(),
            Grantee::person(hex::encode(owner().1.user_public_key)),
        );
        put_grant(&mut peer, &block);
        assert!(peer.permissions(source, now).is_err());
    }

    phase a_device_whose_row_does_not_prove_it_holds_no_role;
    {
        let (base, source, now) = fixture();
        let mut cases = Vec::new();
        let mut malformed = base.clone();
        replace_row(&mut malformed, &source, b"{bad json".to_vec());
        cases.push(malformed);
        let mut absent = base.clone();
        let workspace = absent.core.workspace_doc.as_mut().unwrap();
        let ids = workspace
            .get(ROOT, "peer_identities_v1")
            .unwrap()
            .unwrap()
            .1;
        workspace.delete(&ids, hex::encode(source)).unwrap();
        cases.push(absent);
        let mut mismatch = base.clone();
        let mut identity = row(&mismatch, &source);
        identity.device_cert.device_label.push_str("changed");
        replace_row(&mut mismatch, &source, identity.encode().unwrap());
        cases.push(mismatch);
        let root = SigningKey::from_bytes(&[1; 32]);
        let mut revoked = tilo_user_identity::RevocationEntry {
            user_public_key: base.owner(),
            revoked_device_public_key: source,
            revoked_at_ns: 1,
            reason: tilo_user_identity::RevocationReason::Compromised,
            signature: [0; 64],
        };
        tilo_user_identity::sign_revocation_entry(&mut revoked, &root).unwrap();
        for mode in 0..4 {
            let mut candidate = base.clone();
            let mut identity = row(&candidate, &source);
            identity.revocations = vec![revoked.clone()];
            if mode == 1 {
                identity.revocations[0].user_public_key = [88; 32];
            }
            if mode == 2 {
                identity.revocations[0].signature[0] ^= 1;
            }
            if mode == 3 {
                let mut bad = revoked.clone();
                bad.signature[0] ^= 1;
                identity.revocations.push(bad);
            }
            replace_row(&mut candidate, &source, identity.encode().unwrap());
            cases.push(candidate);
        }
        let mut missing = base;
        missing.core.workspace_doc = None;
        cases.push(missing);
        for peer in cases {
            assert!(peer.role(&source, now).is_err());
            assert!(peer.role(&[66; 32], now).is_err());
            assert!(peer.role(&source, SystemTime::UNIX_EPOCH).is_err());
        }
    }

    phase current_member_preserves_restriction_role_semantics_and_current_certificate_expiry;
    {
        let (mut restricted, source, now) = fixture();
        let person = hex::encode(row(&restricted, &source).device_cert.user_public_key);
        // A deny on one app narrows what the member may do there; it is no block.
        let deny = Grant::new(
            "denial",
            Grantee::person(person.as_str()),
            TreePath::workspace(restricted.workspace_id()).app("so.tilo.notes"),
            KindSet::ALL,
            Answer::Deny,
            Grantee::person(hex::encode(owner().1.user_public_key)),
        );
        put_grant(&mut restricted, &deny);
        assert_eq!(restricted.role(&source, now).unwrap(), Role::Editor);
        let (mut expiring, source, now) = fixture();
        let mut identity = row(&expiring, &source);
        identity.device_cert.expires_at_ns = Some(now_ns(now) + 1);
        tilo_user_identity::sign_device_cert(
            &mut identity.device_cert,
            &SigningKey::from_bytes(&[1; 32]),
        )
        .unwrap();
        expiring.core.certificates.insert(
            source,
            VerifiedCertificate::historical_typed(identity.device_cert.clone()).unwrap(),
        );
        replace_row(&mut expiring, &source, identity.encode().unwrap());
        assert_eq!(expiring.role(&source, now).unwrap(), Role::Editor);
        assert!(
            expiring
                .role(&source, now + Duration::from_secs(1))
                .is_err()
        );
    }

    phase a_device_certified_again_later_is_judged_by_the_certificate_its_workspace_knows;
    {
        // The device's person certified it again for another person after it wrote: the
        // certificate it carries now was issued after its writes, and the workspace still names it
        // by the one it joined with. A write it made then is its member's, not one made before the
        // device was certified.
        let (mut peer, source, now) = fixture();
        let known = row(&peer, &source).device_cert.user_public_key;
        let later = crate::fixture::labelled_with(
            &SigningKey::from_bytes(&[9; 32]),
            &crate::fixture::key(3),
            "certified again",
            tilo_user_identity::DeviceCapabilities::member(),
            now_ns(now + Duration::from_secs(3600)),
            None,
        );
        assert_eq!(later.device_public_key, source, "the same device");
        peer.core.certificates.insert(
            source,
            VerifiedCertificate::historical_typed(later).unwrap(),
        );
        assert_eq!(peer.role(&source, now).unwrap(), Role::Editor);
        assert_eq!(
            peer.permissions(source, now).unwrap().person_id(),
            Some(hex::encode(known).as_str()),
            "the write is the person the workspace knows the device as"
        );
    }

    phase a_foreign_device_acts_with_at_most_what_such_a_device_may;
    {
        let (mut peer, source, now) = fixture();
        let person = hex::encode(row(&peer, &source).device_cert.user_public_key);
        let workspace = peer.core.workspace_doc.as_mut().unwrap();
        workspace.put(ROOT, "owner", person.as_str()).unwrap();
        workspace.commit();
        assert_eq!(peer.role(&source, now).unwrap(), Role::Owner);

        make_foreign(&mut peer, &source);
        assert_foreign(&peer, source, now, Role::Owner);
        let content = TreePath::workspace(peer.workspace_id())
            .app("app")
            .resource("record");
        assert!(
            peer.permissions(source, now)
                .unwrap()
                .allows(&content, ActionKind::Undoable, now)
        );

        // Reaching outside the workspace still asks first, whoever holds it.
        assert!(
            !peer
                .permissions(source, now)
                .unwrap()
                .allows(&content, ActionKind::Outside, now)
        );
        assert!(
            peer.check_document_read(source, "app", "record", now)
                .is_ok()
        );
    }

    phase a_foreign_device_is_not_bounded_in_the_workspace_made_on_it;
    {
        let (mut peer, source, now) = fixture();
        let person = hex::encode(row(&peer, &source).device_cert.user_public_key);
        let workspace = peer.core.workspace_doc.as_mut().unwrap();
        workspace.put(ROOT, "owner", person.as_str()).unwrap();
        workspace.commit();
        make_foreign(&mut peer, &source);
        assert!(peer.permissions(source, now).unwrap().acting.foreign_device);

        peer.core.origin = source;
        let member = peer.permissions(source, now).unwrap();
        assert_eq!(peer.role(&source, now).unwrap(), Role::Owner);
        assert!(!member.acting.foreign_device);
    }

    phase a_read_deny_below_the_workspace_refuses_only_what_it_names;
    // Read is a kind like any other: a Deny on Read below the workspace answers Deny
    // for exactly the nodes under it, the most specific grant winning, while the
    // workspace and every other record stay readable.
    {
        let (mut peer, source, now) = fixture();
        let person = hex::encode(row(&peer, &source).device_cert.user_public_key);
        put_member(&mut peer, &person, Role::Viewer);
        let workspace_id = peer.workspace_id().to_owned();
        let read_grant = |id: &str, node: TreePath, answer: Answer| {
            Grant::new(
                id,
                Grantee::person(person.as_str()),
                node,
                KindSet::READ,
                answer,
                Grantee::person(hex::encode(owner().1.user_public_key)),
            )
        };
        for grant in [
            read_grant(
                "payroll-hidden",
                collab_types::document_node(&workspace_id, "app", "payroll"),
                Answer::Deny,
            ),
            read_grant(
                "finance-hidden",
                TreePath::workspace(&workspace_id).app("finance"),
                Answer::Deny,
            ),
            read_grant(
                "finance-summary",
                collab_types::document_node(&workspace_id, "finance", "summary"),
                Answer::Allow,
            ),
        ] {
            put_grant(&mut peer, &grant);
        }
        for (app, record, readable) in [
            ("app", "payroll", false),
            ("app", "notes", true),
            ("other.app", "payroll", true),
            ("finance", "log", false),
            ("finance", "summary", true),
        ] {
            assert_eq!(
                peer.check_document_read(source, app, record, now).is_ok(),
                readable,
                "{app}/{record}"
            );
        }
    }

    phase the_earlier_private_singletons_can_neither_be_read_nor_give_keys;
    {
        let (mut peer, source, now) = fixture();
        let person = hex::encode(row(&peer, &source).device_cert.user_public_key);
        let workspace = peer.core.workspace_doc.as_mut().unwrap();
        workspace.put(ROOT, "owner", person.as_str()).unwrap();
        workspace.commit();
        for earlier in collab_types::EARLIER_RECORDS {
            let (app, record) = (earlier.app, earlier.fixed.unwrap());
            assert!(
                peer.check_document_read(source, app, record, now).is_err(),
                "workspace ownership cannot disclose private data with no verifiable owner"
            );
            assert!(
                !peer.document_key_holders(app, record, now).unwrap().contains(&source),
                "an editing grant cannot restore the old group's read access"
            );
        }
    }

    phase a_sealed_record_has_keys_of_its_own_and_none_reach_a_member_it_refuses;
    // Mail declares its root's kind sealed: the record has keys of its own from its first write,
    // though every key holder still reads it, so a member a rule later refuses it never held what
    // opens it. A record of a kind nobody sealed is sealed by the workspace's key.
    {
        let (mut peer, source, now) = fixture();
        let person = hex::encode(row(&peer, &source).device_cert.user_public_key);
        let mail = tilo_app_id::apps::MAIL;
        // The package's own record, kept under the empty id.
        let root = "";
        assert!(peer.requires_document_keys(mail, root, now).unwrap());
        assert!(!peer
            .requires_document_keys(tilo_app_id::apps::TERMINAL, root, now)
            .unwrap());
        assert!(peer.check_document_read(source, mail, root, now).is_ok());
        let workspace_id = peer.workspace_id().to_owned();
        put_grant(&mut peer, &Grant::new(
            "mail-root-hidden",
            Grantee::person(person.as_str()),
            collab_types::document_node(&workspace_id, mail, root),
            KindSet::READ,
            Answer::Deny,
            Grantee::person(hex::encode(owner().1.user_public_key)),
        ));
        assert!(peer.check_document_read(source, mail, root, now).is_err());
        assert!(
            !peer.document_key_holders(mail, root, now).unwrap().contains(&source),
            "the member it refuses holds none of its keys"
        );
    }

    phase each_person_writes_their_own_view_of_the_layout_and_no_one_elses;
    // Each person's view of the workspace's layout is an ordinary record of the workspace that
    // every member reads; the workspace's policy lets its person change it whatever their role,
    // and nobody else, an agent acting for them as far as its person may.
    {
        let (mut peer, source, now) = fixture();
        let person = hex::encode(row(&peer, &source).device_cert.user_public_key);
        let other = "ad".repeat(32);
        put_member(&mut peer, &other, Role::Editor);
        let workspace_id = peer.workspace_id().to_owned();
        let view = |of: &str| {
            collab_types::document_node(&workspace_id, LAYOUT, &format!("view-of-{of}"))
        };
        let layout = collab_types::document_node(&workspace_id, LAYOUT, "desktop");
        let cx = tilo_action_policy::Context::at_time(now);
        for role in [Role::Editor, Role::Viewer] {
            put_member(&mut peer, &person, role);
            let me = peer.permissions(source, now).unwrap();
            assert_eq!(
                me.answer(&view(&person), ActionKind::Undoable, &cx),
                Answer::Allow,
                "{role:?}, on their own view"
            );
            assert_eq!(
                me.answer(&view(&other), ActionKind::Undoable, &cx),
                Answer::Deny,
                "{role:?}, on another member's view"
            );
            assert!(
                peer.check_document_read(source, LAYOUT, &format!("view-of-{other}"), now)
                .is_ok(),
                "every member reads every view"
            );
        }
        put_member(&mut peer, &person, Role::Editor);
        let me = peer.permissions(source, now).unwrap();
        assert_eq!(
            me.answer(&layout, ActionKind::Undoable, &cx),
            Answer::Allow,
            "the layout itself is every Editor's"
        );
        let granted = tilo_member_types::Acting::handed_agent("assistant", person.as_str())
            .handed_preset(&workspace_id);
        let agent = peer.permissions(source, now).unwrap().acting_as(
            tilo_member_types::Actor::Member(tilo_member_types::MemberId::agent("assistant", person.as_str())),
            granted,
        );
        assert_ne!(
            agent.answer(&view(&person), ActionKind::Undoable, &cx),
            Answer::Deny,
            "the person's agent, on its person's view"
        );
        assert_eq!(
            agent.answer(&view(&other), ActionKind::Undoable, &cx),
            Answer::Deny,
            "the person's agent, on another member's view"
        );
    }
}

/// The group the person's two devices read the record with, and the first device's keys.
fn group_for_two_devices(
    workspace: collab_types::WorkspaceId,
    first: &mut key_group::KeyGroup,
    second_device: [u8; 32],
) -> (key_group::KeyGroup, key_group::ContentKeys) {
    let second_key = key_group::MemberKey::generate(second_device).unwrap();
    let welcome = first
        .add_member(second_key.fresh_key_package().unwrap())
        .unwrap();
    let second_group =
        key_group::KeyGroup::process_welcome(workspace, &welcome, second_key).unwrap();
    (second_group, first.content_keys().unwrap())
}

/// Opens what `keys` sealed.
fn unseal_with(
    keys: &key_group::ContentKeys,
) -> impl FnMut(&collab_types::SignedOp) -> Result<Vec<u8>, String> + '_ {
    move |op| {
        let ciphertext = collab_types::sealed_ciphertext(op).map_err(|error| error.to_string())?;
        keys.open_content(op.artifact, op.encryption.as_ref().unwrap(), &ciphertext)
            .map(|bytes| bytes.to_vec())
            .map_err(|error| error.to_string())
    }
}

/// A record its type keeps for its author alone (`readers: author`, as Messages keeps a person's
/// unsent drafts) is placed by the workspace's store in a document of that person's reader set:
/// its id binds the set, and it is sealed to a group of its own whose keys only the person's
/// devices hold. The workspace's owner and its other members read every shared record, and none
/// of this one.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: who holds the keys, the write, each device's read, and a removal"
)]
fn an_authors_own_records_are_sealed_for_their_devices_alone() {
    use crate::state::document_capture::KeptDocument;
    use collab_types::{ContentRetention, DocumentMutation};

    const APP: &str = "so.tilo.messages";
    let (mut peer, owner_key, member_key, member, second, third, now) =
        crate::admission_tests::seeded_editor_with_second_device();
    put_member(&mut peer, &hex::encode(third.user_public_key), Role::Editor);
    peer.select_exact_admissions().unwrap();
    let owner = owner_key.verifying_key().to_bytes();
    let device = member.device_public_key;
    let readers = collab_types::Readers::people([member.user_public_key])
        .unwrap()
        .text();
    let drafts = format!(
        "{}/messages.Draft#0",
        collab_types::reader_set_name(&readers)
    );
    let route = (APP, drafts.as_str());
    let workspace = collab_types::WorkspaceId::parse(peer.workspace_id()).unwrap();
    assert!(
        neighbour_wire::KeyScope::document(workspace, APP, &drafts, None).is_none(),
        "the document's id names its readers: it has no group but theirs"
    );
    let group = neighbour_wire::KeyScope::document(workspace, APP, &drafts, Some(&readers))
        .unwrap()
        .group();
    assert_ne!(group, workspace, "not the workspace's own group");
    let shared = peer.document_key_holders(APP, &drafts, now).unwrap();
    assert!(
        shared.contains(&owner) && shared.contains(&third.device_public_key),
        "the owner and the other member read the workspace's records: {shared:?}"
    );
    assert_eq!(
        peer.document_key_holders_read_by(route, Some(&readers), now)
            .unwrap(),
        [device, second.device_public_key].into(),
        "the group follows the person to both devices and excludes the owner and the other member"
    );

    let mut first_group =
        key_group::KeyGroup::create(group, key_group::MemberKey::generate(device).unwrap())
            .unwrap();
    let (second_group, keys) =
        group_for_two_devices(group, &mut first_group, second.device_public_key);
    let mut written = automerge::AutoCommit::new();
    written.put(ROOT, "body", "see you at noon").unwrap();
    let frame = DocumentMutation::Snapshot(written.save()).encode().unwrap();
    assert!(
        peer.draft_write(route, Some(&readers), &frame, None, device, 0, now)
            .is_err(),
        "never kept in the clear"
    );
    let artifact = collab_types::document_artifact_id(APP, peer.workspace_id(), &drafts);
    let mut seal = |plaintext: &[u8]| {
        keys.seal_content(artifact, ContentRetention::of_frame(plaintext), plaintext)
            .map_err(|error| error.to_string())
    };
    let mut own = peer
        .draft_write(
            route,
            Some(&readers),
            &frame,
            Some(&mut seal),
            device,
            0,
            now,
        )
        .unwrap();
    collab_types::sign_op(&mut own, &member_key).unwrap();
    peer.admit_new_local_document_read_by(route, Some(&readers), own, now)
        .unwrap();

    let body = |doc: &automerge::Automerge| {
        doc.get(ROOT, "body")
            .unwrap()
            .and_then(|(value, _)| value.into_string().ok())
    };
    let second_keys = second_group.content_keys().unwrap();
    let mut unseal = unseal_with(&second_keys);
    let mut held = KeptDocument::default();
    let own_drafts = peer
        .open_document(
            second.device_public_key,
            route,
            now,
            usize::MAX,
            Some(&mut unseal),
            &mut held,
        )
        .expect("the person's second device reads what their first kept");
    assert_eq!(body(own_drafts).as_deref(), Some("see you at noon"));
    // What the owner and the other member hold are the workspace's keys, which open none of it.
    for (outsider, who) in [(owner, "the owner"), (third.device_public_key, "a member")] {
        let theirs = key_group::KeyGroup::create(
            workspace,
            key_group::MemberKey::generate(outsider).unwrap(),
        )
        .unwrap()
        .content_keys()
        .unwrap();
        let mut unseal = unseal_with(&theirs);
        let mut held = KeptDocument::default();
        let opened = peer.open_document(
            outsider,
            route,
            now,
            usize::MAX,
            Some(&mut unseal),
            &mut held,
        );
        assert!(
            !opened.is_ok_and(|doc| body(doc).is_some()),
            "{who} reads none of it"
        );
    }

    sign_as_owner(
        &mut peer,
        tilo_action_policy::Change::RemoveMember {
            person: hex::encode(member.user_public_key),
        },
    );
    assert!(
        peer.document_key_holders_read_by(route, Some(&readers), now)
            .unwrap()
            .is_empty(),
        "once the person leaves, no device takes the keys of what they kept, the owner's neither"
    );
}

/// A person's record of a kind no package declares any more — an id `member_record` derives, as
/// the old `DocumentId::of_member("messages.drafts")` — is read by no one and its keys kept by
/// no device: the workspace's owner, another member, and the device that wrote it are refused.
#[test]
fn an_undeclared_person_record_is_read_by_no_one_and_kept_by_no_device() {
    const APP: &str = "so.tilo.messages";
    let (mut peer, owner_key, _, member, second, third, now) =
        crate::admission_tests::seeded_editor_with_second_device();
    put_member(&mut peer, &hex::encode(third.user_public_key), Role::Editor);
    peer.select_exact_admissions().unwrap();
    let drafts = collab_types::document::DocumentId::of_member(
        &hex::encode(member.user_public_key),
        "messages.drafts",
    )
    .expect("a member record")
    .as_str()
    .to_owned();
    assert!(
        collab_types::is_person_record(&drafts),
        "an id member_record derives"
    );
    assert!(
        collab_types::workspace_document(APP, &drafts).is_none(),
        "the kind no package declares"
    );
    let holders = peer.document_key_holders(APP, &drafts, now).unwrap();
    for (asks, who) in [
        (owner_key.verifying_key().to_bytes(), "the owner's device"),
        (third.device_public_key, "an editor's device"),
        (member.device_public_key, "its writer's device"),
        (second.device_public_key, "the writer's other device"),
    ] {
        assert!(
            peer.check_document_read(asks, APP, &drafts, now).is_err(),
            "{who} reads none of a record no declaration names"
        );
        assert!(!holders.contains(&asks), "{who} holds none of its keys");
    }
    assert!(holders.is_empty(), "no device holds its keys: {holders:?}");
}

/// The workspace's owner, and a member who may act anywhere in the workspace's records, ask for
/// the keys of another member's private draft: each is given none of them. A record only its
/// author reads is sealed for the author's devices alone, whatever else a caller may do beside it.
#[test]
fn an_owner_and_a_member_are_given_none_of_an_authors_draft_keys() {
    const APP: &str = "so.tilo.messages";
    let (mut peer, owner_key, _, member, second, third, now) =
        crate::admission_tests::seeded_editor_with_second_device();
    put_member(&mut peer, &hex::encode(third.user_public_key), Role::Editor);
    peer.select_exact_admissions().unwrap();
    let readers = collab_types::Readers::people([member.user_public_key])
        .unwrap()
        .text();
    let drafts = format!(
        "{}/messages.Draft#0",
        collab_types::reader_set_name(&readers)
    );
    let route = (APP, drafts.as_str());
    let holders = peer
        .document_key_holders_read_by(route, Some(&readers), now)
        .unwrap();
    for (asks, who) in [
        (owner_key.verifying_key().to_bytes(), "the owner's device"),
        (third.device_public_key, "an editor's device"),
    ] {
        assert!(
            !holders.contains(&asks),
            "{who} asks for the keys of a draft it does not read and is given none of them"
        );
    }
    assert_eq!(
        holders,
        [member.device_public_key, second.device_public_key].into(),
        "the author's own devices hold the keys, and no one else's"
    );
}

fn row(peer: &StatePeer, source: &[u8; 32]) -> DeviceRow {
    let workspace = peer.admitted_workspace().unwrap();
    let identities = workspace
        .get(ROOT, "peer_identities_v1")
        .unwrap()
        .unwrap()
        .1;
    let raw = workspace
        .get(&identities, hex::encode(source))
        .unwrap()
        .unwrap()
        .0;
    DeviceRow::decode(raw.as_bytes().unwrap()).unwrap()
}
fn replace_row(peer: &mut StatePeer, source: &[u8; 32], bytes: Vec<u8>) {
    let workspace = peer.core.workspace_doc.as_mut().unwrap();
    let identities = workspace
        .get(ROOT, "peer_identities_v1")
        .unwrap()
        .unwrap()
        .1;
    workspace
        .put(
            &identities,
            hex::encode(source),
            automerge::ScalarValue::Bytes(bytes),
        )
        .unwrap();
    workspace.commit();
}
fn make_foreign(peer: &mut StatePeer, source: &[u8; 32]) {
    let mut identity = row(peer, source);
    identity.device_cert.capabilities.foreign = true;
    tilo_user_identity::sign_device_cert(
        &mut identity.device_cert,
        &SigningKey::from_bytes(&[1; 32]),
    )
    .unwrap();
    peer.core.certificates.insert(
        *source,
        VerifiedCertificate::historical_typed(identity.device_cert.clone()).unwrap(),
    );
    replace_row(peer, source, identity.encode().unwrap());
}
fn assert_foreign(peer: &StatePeer, source: [u8; 32], now: SystemTime, role: Role) {
    let permissions = peer.permissions(source, now).unwrap();
    assert_eq!(peer.role(&source, now).unwrap(), role);
    assert!(permissions.acting.foreign_device);
    let invite = roles::governance_action(peer.workspace_id(), roles::governance::ADD_MEMBER);
    assert!(!permissions.allows(&invite, ActionKind::Undoable, now));
}

/// A device's workspace service certified again after it wrote is judged by the certificate the
/// workspace knows it by, and that one is refused once its device is revoked: the service goes
/// with the device, though no revocation names it.
#[test]
fn a_service_judged_by_its_known_certificate_goes_with_its_revoked_device() {
    let (a, (b, bc)) = (crate::fixture::device(1, 2), crate::fixture::device(1, 3));
    let service_key = SigningKey::from_bytes(&[0x57; 32]);
    let service_of = |issued_at_ns| {
        let mut service = tilo_user_identity::prepare_service_cert(
            &bc,
            service_key.verifying_key().to_bytes(),
            "Desk's workspaces",
            issued_at_ns,
        );
        tilo_user_identity::sign_device_cert(&mut service, &b).unwrap();
        service
    };
    let known = service_of(bc.issued_at_ns);
    let source = known.device_public_key;
    let mut peer = crate::fixture::Founding::by(&a).with([&bc, &known]).peer();
    let now = crate::fixture::at();
    // The certificate it carries now was issued after the moment asked about.
    peer.core.certificates.insert(
        source,
        VerifiedCertificate::historical_typed(service_of(now_ns(now + Duration::from_secs(3600))))
            .unwrap(),
    );
    assert!(
        peer.permissions(source, now).is_ok(),
        "the workspace's certificate answers for it while the desk is the person's"
    );

    let mut revocation = tilo_user_identity::RevocationEntry {
        user_public_key: bc.user_public_key,
        revoked_device_public_key: bc.device_public_key,
        revoked_at_ns: bc.issued_at_ns + 1,
        reason: tilo_user_identity::RevocationReason::Compromised,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(&mut revocation, &SigningKey::from_bytes(&[1; 32]))
        .unwrap();
    peer.core.revocations.insert(revocation).unwrap();
    assert!(
        peer.permissions(source, now).is_err(),
        "the revoked desk's service is no one's"
    );
}

/// The backup runner `issuer`'s device certifies, signed with `signer`, and its key: a
/// workspace service of that device.
fn runner_of(
    issuer: &tilo_user_identity::DeviceCert,
    signer: &SigningKey,
    seed: u8,
) -> (SigningKey, tilo_user_identity::DeviceCert) {
    let key = SigningKey::from_bytes(&[seed; 32]);
    let mut runner = tilo_user_identity::prepare_service_cert(
        issuer,
        key.verifying_key().to_bytes(),
        "Backups",
        issuer.issued_at_ns,
    );
    tilo_user_identity::sign_device_cert(&mut runner, signer).unwrap();
    (key, runner)
}

/// `peer`'s runner `runner`, signing with `key`, writes its row, and the device `device` lists it.
fn listed(
    peer: &mut StatePeer,
    (key, runner): (&SigningKey, &tilo_user_identity::DeviceCert),
    device: &SigningKey,
) -> Result<bool, String> {
    let now = crate::fixture::at();
    peer.governance_mut()
        .admit_member_device(runner, key, now)?;
    peer.governance_mut()
        .list_backup_runner(Some(runner.device_public_key), device, now)
}

/// What `from` holds of the workspace's governance, taken in by `to` from the device `by`.
fn passed_on(to: &mut StatePeer, from: &StatePeer, by: &SigningKey) {
    let changes = from.workspace_changes_since(&[]);
    let workspace = from.workspace_id().to_owned();
    to.receive_from(
        crate::fixture::origin(by),
        neighbour_wire::NeighbourMsg::SyncResp { changes, workspace },
        crate::fixture::at(),
    )
    .expect("the governance is taken in");
}

/// The owner's device lists a workspace service it certified as its backup runner. A copy that
/// never links to the runner or its device learns it with the governance another device passes
/// on, and holds its certificate as it holds every member device's. Once the owner takes it out,
/// no copy lists it, its key acts as no one and holds none of the workspace's keys, and the row
/// it writes back for itself lists it nowhere.
#[test]
fn the_owner_s_backup_runner_is_known_on_every_copy() {
    let (a, host, copy) = (
        crate::fixture::device(1, 2),
        crate::fixture::device(1, 3),
        crate::fixture::device(1, 4),
    );
    let founding = crate::fixture::Founding::by(&a).with([&host.1, &copy.1]);
    let mut owner = founding.peer();
    let mut relay = crate::fixture::caught_up_as(&mut owner, &founding, &host);
    let mut far = crate::fixture::caught_up_as(&mut owner, &founding, &copy);
    let (key, runner) = runner_of(&a.1, &a.0, 0x5a);
    let source = runner.device_public_key;
    let now = crate::fixture::at();
    assert!(listed(&mut owner, (&key, &runner), &a.0).unwrap());
    passed_on(&mut relay, &owner, &a.0);
    passed_on(&mut far, &relay, &host.0);
    for (what, peer) in [("the owner's", &owner), ("a far", &far)] {
        assert!(
            peer.governance().lists_backup_runner(&source),
            "{what} copy lists the runner"
        );
        assert!(
            peer.certificates().contains(&runner),
            "{what} copy holds the runner's certificate, so its writes wait for nothing"
        );
        let acting = peer
            .permissions(source, now)
            .expect("the runner acts")
            .acting;
        assert_eq!(
            acting.by.member_id().and_then(|member| member.person_id()),
            Some(hex::encode(a.1.user_public_key).as_str()),
            "on {what} copy, it acts as the owner"
        );
    }

    // The owner takes it out: from then on it brings nothing back and acts as no one.
    assert!(
        owner
            .governance_mut()
            .forget_device(source, &a.0, now)
            .unwrap()
    );
    passed_on(&mut far, &owner, &a.0);
    for peer in [&owner, &far] {
        assert!(!peer.governance().lists_backup_runner(&source));
        assert!(peer.permissions(source, now).is_err());
        assert!(
            !peer
                .governance()
                .key_holders(now)
                .unwrap()
                .contains(&source)
        );
    }
    assert!(
        owner
            .governance_mut()
            .admit_member_device(&runner, &key, now)
            .is_err(),
        "a runner taken out cannot admit itself back in"
    );
    assert!(
        !owner.governance().lists_backup_runner(&source),
        "a runner taken out does not list itself again"
    );
}

/// A member who is not the workspace's owner lists a workspace service of their own device as
/// its backup runner: the listing is refused, so no copy lists it. The owner's runner lists no
/// runner of its own either, itself or another key.
#[test]
fn only_the_owner_s_device_lists_a_backup_runner() {
    let (a, member) = (crate::fixture::device(1, 2), crate::fixture::device(2, 4));
    let mut peer = crate::fixture::Founding::by(&a).peer();
    let now = crate::fixture::at();
    assert!(crate::fixture::join(
        &mut peer,
        &a.0,
        (&member.0, &member.1),
        7,
        now
    ));
    let (key, runner) = runner_of(&member.1, &member.0, 0x5b);
    let refused = listed(&mut peer, (&key, &runner), &member.0)
        .expect_err("a member's own runner is refused");
    assert!(refused.contains("only the owner's device"), "{refused}");
    assert!(
        !peer
            .governance()
            .lists_backup_runner(&runner.device_public_key)
    );

    let (owner_key, owner_runner) = runner_of(&a.1, &a.0, 0x5c);
    for listing in [owner_runner.device_public_key, runner.device_public_key] {
        let refused = listed(&mut peer, (&owner_key, &owner_runner), &owner_key)
            .and_then(|_| {
                peer.governance_mut()
                    .list_backup_runner(Some(listing), &owner_key, now)
            })
            .expect_err("a runner lists no runner");
        assert!(refused.contains("only the owner's device"), "{refused}");
        assert!(!peer.governance().lists_backup_runner(&listing));
    }
}

/// Someone the owner let add members, on a device that keeps their root, takes the owner's
/// removed backup runner back onto the member list: it comes back as a workspace service of the
/// owner's device that no device lists, so it brings nothing back.
#[test]
fn a_runner_taken_back_by_another_is_listed_by_no_one() {
    let (a, admin) = (crate::fixture::device(1, 2), crate::fixture::device(2, 4));
    let mut peer = crate::fixture::Founding::by(&a).peer();
    let now = crate::fixture::at();
    let signed = crate::fixture::invitation(&peer, &a.0, now, |grant| {
        grant.nonce = [7; 16];
        grant.recipient_user_public_key = Some(admin.1.user_public_key);
        grant.role = crate::join::Role::Moderator;
    });
    let redemption = crate::fixture::redeem(&signed, (&admin.0, &admin.1), 7, now);
    assert!(
        peer.governance_mut()
            .admit_invited_member(&redemption, &admin.0, now)
            .unwrap()
    );
    let moderator = crate::join::Role::Moderator;
    assert!(
        peer.set_member(admin.1.user_public_key, moderator, true, &a.0, now)
            .unwrap()
    );
    let (key, runner) = runner_of(&a.1, &a.0, 0x5d);
    let source = runner.device_public_key;
    assert!(listed(&mut peer, (&key, &runner), &a.0).unwrap());
    assert!(
        peer.governance_mut()
            .forget_device(source, &a.0, now)
            .unwrap()
    );
    let root = ed25519_dalek::Signer::sign(
        &crate::fixture::key(2),
        &tilo_user_identity::root_holder::root_holder_digest(&admin.1.device_public_key),
    )
    .to_bytes();
    assert!(
        peer.governance_mut()
            .readmit_device(&runner, root, &admin.0, now)
            .unwrap()
    );
    assert!(peer.governance().lists_device(&runner));
    assert!(!peer.governance().lists_backup_runner(&source));
}

/// A build that came before backup runners takes the governance that lists one, so a peer on it
/// keeps syncing: the runner's certificate is a workspace service's, which that build reads, and
/// the row that lists it is that build's row with the runner's key after it, past where that build
/// stops reading.
#[test]
fn a_previous_build_reads_the_rows_that_list_a_runner() {
    let a = crate::fixture::device(1, 2);
    let mut owner = crate::fixture::Founding::by(&a).peer();
    let (key, runner) = runner_of(&a.1, &a.0, 0x5e);
    assert!(listed(&mut owner, (&key, &runner), &a.0).unwrap());
    let rows = crate::workspace::governance_of(owner.core.workspace_doc.as_deref()).identities;
    for (device, bytes) in &rows {
        let row = DeviceRow::decode(bytes).unwrap();
        let capabilities = &row.device_cert.capabilities;
        assert!(
            *capabilities == tilo_user_identity::DeviceCapabilities::service_of(&a.1.capabilities)
                || row.device_cert.is_root_signed_device(),
            "{device} holds a certificate the previous build reads"
        );
        let known = DeviceRow {
            backup_runner: None,
            ..row.clone()
        }
        .encode()
        .unwrap();
        assert_eq!(
            bytes[known.len()..],
            *row.backup_runner.as_ref().map_or(&[][..], |key| &key[..]),
            "{device}'s row is the previous build's, and the listing after it"
        );
        assert_eq!(bytes[..known.len()], known);
    }
    assert!(rows.contains_key(&hex::encode(runner.device_public_key)));
}
