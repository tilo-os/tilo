//! Two desktops of one person holding the same freshly seeded workspace, with
//! no server between them: the shape the workspace state's tests need to prove
//! something works in an ad-hoc group.

use crate::owner::testing::receive;
use crate::{NeighbourMsg, SeedState, StatePeer, seed_workspace};
use ed25519_dalek::SigningKey;
use tilo_user_identity::{DeviceCert, RevocationList};

use crate::fixture::{at, primary_cert};
pub(crate) const WORKSPACE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

/// Two desktops, their keys and the fixture instant.
pub(crate) fn desktops() -> (StatePeer, SigningKey, StatePeer, SigningKey) {
    let root = SigningKey::from_bytes(&[1; 32]);
    let left_key = SigningKey::from_bytes(&[2; 32]);
    let right_key = SigningKey::from_bytes(&[3; 32]);
    let left_cert = primary_cert(&root, &left_key, "left");
    let right_cert = primary_cert(&root, &right_key, "right");
    let roster = vec![left_cert.clone(), right_cert.clone()];
    let seed = seed_workspace(
        WORKSPACE,
        (&left_cert, &left_key),
        std::slice::from_ref(&left_cert),
    )
    .unwrap();
    let mut left = StatePeer::new(
        WORKSPACE,
        left_cert,
        roster.clone(),
        RevocationList::new(),
        at(),
    )
    .unwrap();
    left.install_seed(
        SeedState {
            workspace_changes: seed,
            documents: Vec::new(),
        },
        std::sync::Arc::new(left_key.clone()),
        at(),
    )
    .unwrap();
    // The second desktop signs its own row on the signed founding, as a further device of its
    // person does: what it signed there is what anchors the workspace on it.
    let row = crate::own_admission::further_device_row(
        WORKSPACE,
        &[postcard::to_stdvec(&left.workspace_message()).unwrap()],
        &right_cert,
        &right_key,
        at(),
    )
    .unwrap();
    receive(
        &mut left,
        &right_cert,
        NeighbourMsg::SyncResp {
            changes: row,
            workspace: WORKSPACE.into(),
        },
    )
    .unwrap();
    let mut right =
        StatePeer::new(WORKSPACE, right_cert, roster, RevocationList::new(), at()).unwrap();
    // The founding device's seed, signed by it, as the second desktop takes the
    // workspace in: it writes no change of its own to install it.
    right
        .install_seed(
            SeedState {
                workspace_changes: left.workspace_changes_since(&[]),
                documents: Vec::new(),
            },
            std::sync::Arc::new(right_key.clone()),
            at(),
        )
        .unwrap();
    (left, left_key, right, right_key)
}

/// The certificate `peer`'s own device presents.
pub(crate) fn cert_of(peer: &StatePeer) -> DeviceCert {
    peer.certificate(&peer.core.origin, at()).unwrap().clone()
}

/// Hand `from`'s workspace changes since what `to` holds to `to`.
pub(crate) fn sync(from: &StatePeer, to: &mut StatePeer) {
    let from_cert = cert_of(from);
    let changes = from.workspace_changes_since(&to.workspace_heads().unwrap_or_default());
    receive(
        to,
        &from_cert,
        NeighbourMsg::SyncResp {
            changes,
            workspace: WORKSPACE.into(),
        },
    )
    .unwrap();
}
