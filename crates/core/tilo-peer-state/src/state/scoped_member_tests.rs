//! A member given one app of a workspace reads that app's records, is handed the keys of them
//! alone, and keeps no change of another app a peer offers it: the one place a device's reach
//! comes from narrows to the parts its person holds.
use super::*;
use crate::fixture::{
    Founding, WORKSPACE, at, caught_up, certify, key, origin, record, relay, sealed,
};
use collab_types::CommitNamed as _;
use tilo_action_policy::Change;
use tilo_user_identity::DeviceCapabilities;

const FILES: &str = "so.tilo.files";
const NOTES: &str = "so.tilo.notes";
const TREE: &str = "tree";
const NOTE: &str = "minutes";
/// The folder's words, and the note's: the note's are what a device outside its part must never
/// keep.
const FILE_WORDS: &str = "Plan.md";
const NOTE_WORDS: &str = "minutes the member may not read";

/// What the owner offers the member's device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Offer {
    Folder,
    /// A note of another app, sealed under the note's own group.
    Note,
    /// A file written into the folder after the share was taken back.
    FileAfterTheShare,
}

/// What the member's device decides of an offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Keeps,
    Drops,
}

/// One case: whether the share has been taken back, what is offered, and what the device decides.
const CASES: [(bool, Offer, Verdict); 3] = [
    (false, Offer::Folder, Verdict::Keeps),
    (false, Offer::Note, Verdict::Drops),
    (true, Offer::FileAfterTheShare, Verdict::Drops),
];

/// The part of the workspace the Files are, as the share and its end both name it.
fn files_share() -> TreePath {
    TreePath::workspace(WORKSPACE).app(FILES).rest()
}

/// `grantee` given `role` over `scope`, or its role taken back.
fn grant(grantee: Grantee, scope: TreePath, role: Option<Role>) -> Change {
    Change::SetScopedRole {
        grantee,
        scope,
        role,
    }
}

/// The changes `doc` holds since `before`, encoded.
fn changes(doc: &mut AutoCommit, before: &[automerge::ChangeHash]) -> Vec<Vec<u8>> {
    doc.get_changes(before)
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

/// The owner's and the member's devices, holding the workspace and the folder, before or after
/// the share is taken back.
struct Scoped {
    host: StatePeer,
    editor: StatePeer,
    owner: SigningKey,
    editor_key: SigningKey,
    editor_cert: DeviceCert,
    now: SystemTime,
}

fn scoped(taken_back: bool) -> Scoped {
    let (owner, owner_cert) = certify(&key(1), 2, DeviceCapabilities::member());
    let (editor_key, editor_cert) = certify(&key(110), 111, DeviceCapabilities::member());
    let by = (owner.clone(), owner_cert.clone());
    let founding = Founding::by(&(owner.clone(), owner_cert.clone()))
        .named(WORKSPACE)
        .with([&editor_cert])
        .seeding_in(FILES, TREE, record(FILE_WORDS));
    // The workspace the share makes it, and, taken back, the change that ends it. The seed is
    // installed as production installs it, so the share depends on the hashes it has once
    // signed.
    let mut seeded = founding.empty();
    seeded
        .install_seed(founding.seed(), std::sync::Arc::new(owner.clone()), at())
        .unwrap();
    let mut workspace = workspace::candidate(None, &seeded.workspace_changes_since(&[])).unwrap();
    // The change writes as the device whose operation signs it, as production does.
    workspace.set_actor(automerge::ActorId::from(
        owner_cert.device_public_key.to_vec(),
    ));
    let person = hex::encode(editor_cert.user_public_key);
    let shares = files_share();
    // The share, and another app's part given to everyone: a share with everyone widens nobody.
    let parts = vec![
        grant(
            Grantee::person(person.clone()),
            shares.clone(),
            Some(Role::Editor),
        ),
        grant(
            Grantee::role(Role::Viewer),
            TreePath::workspace(WORKSPACE).app(NOTES).rest(),
            Some(Role::Editor),
        ),
    ];
    crate::members::op::tests_support::sign_into(&mut workspace, &by, 1_000, parts);
    // The share is the owner's signed change, as every change is.
    crate::fixture::sign_pending(&mut workspace, &owner);
    let mut seed = founding.seed();
    seed.workspace_changes = changes(&mut workspace, &[]);
    let removal = taken_back.then(|| {
        let before = workspace.get_heads();
        crate::members::op::tests_support::sign_into(
            &mut workspace,
            &by,
            2_000,
            vec![grant(Grantee::person(person), shares, None)],
        );
        // The owner's device signs the change that ends the share, as it signs every change.
        crate::fixture::sign_pending(&mut workspace, &owner);
        changes(&mut workspace, &before)
    });
    let mut host = founding.empty();
    let now = at();
    host.install_seed(seed, std::sync::Arc::new(owner.clone()), now)
        .expect("the workspace's host holds it");
    host.write_as_device(owner_cert.device_public_key);
    // The host takes the end of the share in before it publishes anything of its own: what it
    // hands a new device then already holds it.
    if let Some(changes) = removal {
        let taken = NeighbourMsg::SyncResp {
            changes,
            workspace: WORKSPACE.into(),
        };
        relay(&mut host, &owner, std::slice::from_ref(&taken), now);
    }
    let mut editor = caught_up(&mut host, &founding);
    editor.write_as_device(editor_cert.device_public_key);
    Scoped {
        host,
        editor,
        owner,
        editor_key,
        editor_cert,
        now,
    }
}

/// The note the owner writes, sealed under its own group: what a device outside the note's part
/// is offered, and drops before either opens it.
fn sealed_note(f: &Scoped) -> NeighbourMsg {
    let scope = neighbour_wire::KeyScope::document(
        collab_types::WorkspaceId::parse(WORKSPACE).unwrap(),
        NOTES,
        NOTE,
        None,
    )
    .unwrap();
    let group = key_group::KeyGroup::create(
        scope.group(),
        key_group::MemberKey::generate("owner").unwrap(),
    )
    .expect("the note's own group");
    sealed(
        &group.content_keys().unwrap(),
        (WORKSPACE, NOTES, NOTE),
        &f.owner,
        &record(NOTE_WORDS),
        1,
        f.now,
    )
}

/// The owner offers `offer` to the member's device, and answers what it decided.
fn offered(f: &mut Scoped, offer: Offer) -> AdmissionReport {
    let message = match offer {
        Offer::Note => sealed_note(f),
        Offer::Folder | Offer::FileAfterTheShare => {
            let mut document = AutoCommit::load(&f.host.document(FILES, TREE).unwrap()).unwrap();
            let heads = document.get_heads();
            document.put(ROOT, "also", FILE_WORDS).unwrap();
            document.commit_edit(
                "fixture",
                "also",
                &crate::fixture::person(&f.host, &f.owner),
            );
            f.host
                .publication_mut()
                .publish_incremental(FILES, TREE, document.save_after(&heads), &f.owner, f.now)
                .expect("the change is the owner's to make")
        }
    };
    f.editor
        .receive_from_report(origin(&f.owner), message, f.now)
        .expect("an offer is no error of the device's own")
}

/// Whether `bytes`, what a device keeps, holds `words` anywhere: an app document's content is
/// part of what a device persists once it keeps a change of it.
fn keeps(bytes: &[u8], words: &str) -> bool {
    bytes
        .windows(words.len())
        .any(|window| window == words.as_bytes())
}

#[test]
fn a_member_given_one_app_reads_and_is_handed_the_keys_of_that_app_alone() {
    let f = scoped(false);
    let editor = f.editor_key.verifying_key().to_bytes();
    let policy = f.host.governance().member_policy().unwrap();
    assert_eq!(
        policy.member_scope(&hex::encode(f.editor_cert.user_public_key)),
        Some(vec![&files_share()]),
        "the member holds the Files app alone of the workspace"
    );
    // Each record, and whether the member's device reads it and is handed its keys: its part's,
    // and neither for another app's record shared with everyone.
    for ((app, id), reads) in [((FILES, TREE), true), ((NOTES, NOTE), false)] {
        assert_eq!(
            f.host.check_document_read(editor, app, id, f.now).is_ok(),
            reads,
            "the member reads {app}/{id} or not, as its part says"
        );
        assert_eq!(
            f.host
                .document_key_holders(app, id, f.now)
                .unwrap()
                .contains(&editor),
            reads,
            "the member's device is handed {app}/{id}'s keys or not, as its part says"
        );
    }
}

#[test]
fn a_members_device_keeps_its_part_and_drops_a_change_outside_it() {
    for (taken_back, offer, verdict) in CASES {
        let mut f = scoped(taken_back);
        let report = offered(&mut f, offer);
        let kept = verdict == Verdict::Keeps;
        assert_eq!(
            matches!(report.primary(), crate::InputDisposition::Accepted(_)),
            kept,
            "{offer:?}: taken in only for the part it holds"
        );
        if kept {
            let held = f.editor.document(FILES, TREE).expect("the folder it holds");
            assert!(keeps(&held, FILE_WORDS), "{offer:?}: it keeps the file");
            continue;
        }
        assert_eq!(
            report.primary(),
            &crate::InputDisposition::OutsidePart,
            "{offer:?}: nothing of a record outside its person's part"
        );
        let [dropped] = report.summary().dropped.as_slice() else {
            panic!(
                "{offer:?}: the dropped change is named: {:?}",
                report.summary()
            );
        };
        assert_eq!(
            dropped.reason,
            crate::admission::DropReason::OutsidePart,
            "{offer:?}: it says why it kept none of it"
        );
        assert!(
            dropped.to_string().contains("does not read"),
            "{offer:?}: the reason as a person reads it: {dropped}"
        );
        if offer == Offer::Note {
            assert!(
                f.editor.document(NOTES, NOTE).is_none(),
                "{offer:?}: it keeps no record of a note"
            );
        }
        let kept_bytes = f.editor.durable().unwrap();
        assert!(
            !keeps(&kept_bytes, NOTE_WORDS),
            "{offer:?}: none of the note's words are among what it keeps"
        );
        assert!(
            keeps(&kept_bytes, FILE_WORDS),
            "{offer:?}: the folder's file is among what it keeps"
        );
    }
}

#[test]
fn taking_the_last_part_back_takes_the_members_device_out_of_the_keys() {
    let f = scoped(true);
    let editor = f.editor_key.verifying_key().to_bytes();
    let policy = f.host.governance().member_policy().unwrap();
    assert!(
        policy
            .member_scope(&hex::encode(f.editor_cert.user_public_key))
            .is_some_and(|scope| scope.is_empty()),
        "the member holds nothing once their last part is taken back"
    );
    // Losing the last part is leaving: the device leaves every group of the workspace, and the
    // commit that follows rotates the Files group's keys it was in.
    assert!(
        !f.host
            .governance()
            .key_holders(f.now)
            .unwrap()
            .contains(&editor),
        "the member's device holds none of the workspace's keys"
    );
    assert!(
        !f.host
            .document_key_holders(FILES, TREE, f.now)
            .unwrap()
            .contains(&editor),
        "the Files group's keys move past the member's device"
    );
    // Opening the folder is an error now, not a record it lacks.
    assert!(
        f.editor
            .document_opens(editor, (FILES, TREE), f.now, false)
            .is_err(),
        "the folder is no longer the member's to open"
    );
}

/// A page whose entry is in flight: a device this copy does not list yet keeps what it is
/// offered — the change that names it may be among what arrives, and a page that dropped it
/// would never be admitted. A member the workspace lists and gives one app still drops the same
/// offer.
#[test]
fn a_device_not_listed_yet_keeps_what_it_is_offered_while_a_scoped_member_drops_it() {
    let mut f = scoped(false);
    let (_, page_cert) = certify(&key(150), 151, DeviceCapabilities::member());
    let mut page = f.editor.clone();
    page.write_as_device(page_cert.device_public_key);
    // The owner's folder change, in the clear: what a device outside the Files part would drop.
    let person = crate::fixture::person(&f.host, &f.owner);
    let mut document = AutoCommit::load(&f.host.document(FILES, TREE).unwrap()).unwrap();
    let heads = document.get_heads();
    document.put(ROOT, "also", FILE_WORDS).unwrap();
    document.commit_edit("fixture", "also", &person);
    let folder = f
        .host
        .publication_mut()
        .publish_incremental(FILES, TREE, document.save_after(&heads), &f.owner, f.now)
        .unwrap();
    let offered = page
        .receive_from_report(origin(&f.owner), folder, f.now)
        .expect("an offer is no error of the device's own");
    assert_ne!(
        offered.primary(),
        &crate::InputDisposition::OutsidePart,
        "a device the workspace does not list yet keeps what it is offered: its own row is \
         among what arrives, and a page that dropped it would never be admitted"
    );
    let offered = f
        .editor
        .receive_from_report(origin(&f.owner), sealed_note(&f), f.now)
        .expect("an offer is no error of the device's own");
    assert_eq!(
        offered.primary(),
        &crate::InputDisposition::OutsidePart,
        "a member the workspace lists and gives one app drops another app's note"
    );
}

/// A write into the folder of `person`'s record, under `key`'s device.
fn the_write(
    peer: &mut StatePeer,
    key: &SigningKey,
    person: &[u8; 32],
    at: SystemTime,
    said: &str,
) -> crate::NeighbourMsg {
    let mut document = AutoCommit::load(&peer.document(FILES, TREE).unwrap()).unwrap();
    let heads = document.get_heads();
    document.put(ROOT, said, FILE_WORDS).unwrap();
    document.commit_edit("fixture", said, person);
    peer.publication_mut()
        .publish_incremental(FILES, TREE, document.save_after(&heads), key, at)
        .expect("the change is its writer's to make")
}

/// The workspace with one of the editor's writes already taken in — the approval that frame read —
/// and the editor's next write read after the change: the setup every kind of change shares.
fn warmed() -> Scoped {
    let mut f = scoped(false);
    f.host.select_exact_admissions().unwrap();
    let first = the_write(
        &mut f.editor,
        &f.editor_key,
        &f.editor_cert.user_public_key,
        f.now,
        "warm",
    );
    let taken = f
        .host
        .receive_from_report(origin(&f.editor_key), first, f.now)
        .expect("the editor's first write is decided");
    assert!(taken.changed, "the warm write lands");
    f
}

/// A workspace of its own, an agent admitted to it, and the first frame the agent writes taken
/// in: the copy, the device that governs it, and the agent's key and certificate.
fn agent_takes(seed: u8, now: SystemTime) -> (StatePeer, SigningKey, SigningKey, DeviceCert) {
    let (mut host, authority, _, _, _) = crate::admission_tests::seeded();
    let person = crate::fixture::key(1);
    let (key, cert) = super::delegates::tests::agent(&person, seed);
    let issued = now
        .checked_sub(std::time::Duration::from_secs(1))
        .expect("a delegation is issued before it is asked for");
    let expires = now
        .checked_add(std::time::Duration::from_secs(3600))
        .expect("a delegation outlasts the frame it is asked for");
    let granted = super::delegates::tests::delegation(
        &person,
        cert.device_public_key,
        host.workspace_id(),
        issued,
        expires,
    );
    host.governance_mut()
        .admit_agent(cert.clone(), granted, &key, now)
        .unwrap();
    let mut own = host.clone();
    let first = super::delegates::tests::edit(&mut own, (&key, &cert), now);
    assert!(
        host.receive_from(
            TransportOrigin::ServerDelta(key.verifying_key().to_bytes()),
            first,
            now
        )
        .unwrap()
        .changed,
        "the agent's write lands"
    );
    (host, authority, key, cert)
}

#[test]
fn a_change_the_workspace_makes_is_what_the_next_frame_is_decided_by() {
    use tilo_user_identity::{RevocationEntry, RevocationReason, sign_revocation_entry};
    // Revoked.
    let mut f = warmed();
    let mut entry = RevocationEntry {
        user_public_key: key(110).verifying_key().to_bytes(),
        revoked_device_public_key: f.editor_cert.device_public_key,
        revoked_at_ns: now_ns(f.now),
        reason: RevocationReason::Stolen,
        signature: [0; 64],
    };
    sign_revocation_entry(&mut entry, &key(110)).unwrap();
    f.host
        .governance_mut()
        .publish_member_revocations(std::slice::from_ref(&entry), &f.owner, f.now)
        .unwrap();
    let after = the_write(
        &mut f.editor,
        &f.editor_key,
        &f.editor_cert.user_public_key,
        f.now,
        "revoked",
    );
    let refused = f
        .host
        .receive_from_report(origin(&f.editor_key), after, f.now);
    assert!(refused.is_err(), "revoked: {refused:?}");

    // Member removed: forgetting the device alone leaves it writing, the member leaving refuses.
    let mut f = warmed();
    f.host
        .governance_mut()
        .remove_member(f.editor_cert.user_public_key, &f.owner, f.now)
        .unwrap();
    let after = the_write(
        &mut f.editor,
        &f.editor_key,
        &f.editor_cert.user_public_key,
        f.now,
        "removed",
    );
    let refused = f
        .host
        .receive_from_report(origin(&f.editor_key), after, f.now);
    assert!(refused.is_err(), "member removed: {refused:?}");

    // Grant taken back: the folder's share ends.
    let mut f = warmed();
    let taken = grant(
        Grantee::person(hex::encode(f.editor_cert.user_public_key)),
        files_share(),
        None,
    );
    f.host
        .governance_mut()
        .change_document_access(vec![taken], &f.owner, f.now)
        .unwrap();
    let after = the_write(
        &mut f.editor,
        &f.editor_key,
        &f.editor_cert.user_public_key,
        f.now,
        "taken back",
    );
    let refused = f
        .host
        .receive_from_report(origin(&f.editor_key), after, f.now);
    assert!(refused.is_err(), "grant taken back: {refused:?}");

    // Agent withdrawn: its write landed before, the next one does not.
    let now = crate::fixture::at();
    let (mut host, authority, agent_key, agent_cert) = agent_takes(8, now);
    // The device never hears of the withdrawal: it writes on from what it held.
    let mut own = host.clone();
    let withdrawn = now
        .checked_add(std::time::Duration::from_secs(5))
        .expect("the withdrawal is after the frame it answers");
    host.governance_mut()
        .withdraw_agent(agent_cert.device_public_key, &authority, withdrawn)
        .unwrap();
    let late = super::delegates::tests::edit(&mut own, (&agent_key, &agent_cert), withdrawn);
    let refused = host.receive_from(
        TransportOrigin::ServerDelta(agent_key.verifying_key().to_bytes()),
        late,
        withdrawn,
    );
    assert!(refused.is_err(), "agent withdrawn: {refused:?}");

    // A new agent is approved by the first frame it writes: [`agent_takes`] takes it in.
    agent_takes(9, now);
}
