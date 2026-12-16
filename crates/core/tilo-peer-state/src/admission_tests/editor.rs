//! A workspace owned by another person, with the fixture's person its editor.
use super::*;

/// Sign `changes` into `doc` as the owner's device `by`.
pub(super) fn owner_signs(
    doc: &mut AutoCommit,
    by: &(SigningKey, DeviceCert),
    now: SystemTime,
    changes: Vec<Change>,
) {
    let at = crate::state::now_ns(now);
    // The change writes as the device whose operation signs it: the caller's rows join it.
    let actor = automerge::ActorId::from(by.1.device_public_key.to_vec());
    if doc.get_actor() != &actor {
        doc.set_actor(actor);
    }
    crate::members::op::tests_support::sign_into(doc, by, at, changes);
    crate::fixture::sign_pending(doc, &by.0);
}
/// The device of the person [`seeded_editor_with_second_device`]'s workspace is owned by.
pub(crate) fn other_owner() -> (SigningKey, DeviceCert) {
    crate::members::op::tests_support::device(200)
}
/// [`seeded`], with the workspace owned by another person ([`other_owner`],
/// whose device the returned key belongs to) and the fixture's person an
/// Editor of it, a member whose grants an owner can narrow, with a second
/// certified device of that member in the initial workspace, and the device of a
/// third person, certified there and no member yet.
pub(crate) fn seeded_editor_with_second_device() -> (
    StatePeer,
    SigningKey,
    SigningKey,
    DeviceCert,
    DeviceCert,
    DeviceCert,
    SystemTime,
) {
    let (_, other_device, _, _, _) = fixtures();
    let (_, third_person) = crate::fixture::device(70, 71);
    let (peer, owner, signer, device, now) =
        editor_with_devices([other_device.clone(), third_person.clone()]);
    (peer, owner, signer, device, other_device, third_person, now)
}

fn editor_with_devices(
    extra: impl IntoIterator<Item = DeviceCert>,
) -> (StatePeer, SigningKey, SigningKey, DeviceCert, SystemTime) {
    let (_, _, b, bc, now) = fixtures();
    let (owner_key, owner) = other_owner();
    let workspace = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let mut certificates = vec![owner.clone(), bc.clone()];
    certificates.extend(extra);
    // The seed installed as production installs it, so a change written on it depends on the
    // hashes the seed has once signed.
    let mut seeded = StatePeer::new(
        workspace,
        owner.clone(),
        certificates.clone(),
        RevocationList::new(),
        now,
    )
    .unwrap();
    seeded
        .install_seed(
            SeedState {
                workspace_changes: seed_workspace(workspace, (&owner, &owner_key), &certificates)
                    .unwrap(),
                documents: vec![],
            },
            std::sync::Arc::new(owner_key.clone()),
            now,
        )
        .unwrap();
    let mut doc = crate::workspace::candidate(None, &seeded.workspace_changes_since(&[])).unwrap();
    // The change writes as the device whose operation signs it, as production does.
    doc.set_actor(automerge::ActorId::from(owner.device_public_key.to_vec()));
    let person = hex::encode(bc.user_public_key);
    let role = collab_types::Role::Editor;
    let signer = (owner_key.clone(), owner.clone());
    owner_signs(
        &mut doc,
        &signer,
        now,
        vec![Change::AddMember { person, role }],
    );
    let workspace_changes = doc
        .get_changes(&[])
        .into_iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect();
    let mut native =
        StatePeer::new(workspace, owner, certificates, RevocationList::new(), now).unwrap();
    native
        .install_seed(
            SeedState {
                workspace_changes,
                documents: vec![],
            },
            std::sync::Arc::new(owner_key.clone()),
            now,
        )
        .unwrap();
    (native, owner_key, b, bc, now)
}
