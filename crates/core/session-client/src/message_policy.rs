//! The workspace check: which action in a workspace a message from another member is, and whether
//! the workspace's policy lets them do it.
//! One exhaustive match decides the action, with no default arm. Appending a variant to the wire
//! vocabulary therefore fails to compile here until someone states what the new message demands, so
//! a message that changes what members see can never ride on read access because its author forgot
//! this table.
//! The action is then answered by the workspace's own policy
//! ([`tilo_desktop_model::Workspace::answer_at`], the model the broker decides an app's actions
//! with): a member the workspace narrowed to reading keeps sending what reading covers — asking to
//! view a shared window, their presence — and nothing else.

use neighbour_wire::NeighbourMsg;
use tilo_action_policy::{Answer, TreePath, roles::COMMENTS_FIELD};
use tilo_action_types::ActionKind;
use tilo_desktop_model::Layout;

/// What a workspace message is: the node below the workspace it acts at, and the kind of action it
/// is.
pub type WorkspaceAction = (TreePath, ActionKind);

/// Whether the workspace `workspace` of `tree` lets `person` do `required`,
/// at `now` (Unix seconds). A layout that holds no such workspace admits
/// nothing: there is no policy here to ask.
pub fn allows(
    tree: &Layout,
    workspace: &str,
    person: &str,
    required: &WorkspaceAction,
    now: u64,
) -> bool {
    let (node, kind) = required;
    tree.workspaces
        .iter()
        .find(|held| held.id().to_string() == workspace)
        .is_some_and(|workspace| {
            let policy = &workspace.policy;
            policy.answer_at(person, &policy.node().join(node), *kind, now) == Answer::Allow
        })
}

/// The action `msg` is, which its sender must be allowed in the workspace it arrived in, or `None`
/// when it is never admitted as a workspace's traffic.
/// Publishing media, injecting input, granting control, writing documents and changing the
/// workspace are active collaboration actions and never ride on read access. `None` covers retired
/// generations and the messages settled before the check (identity, codec adverts, the person's own
/// list): one of those reaching it means that earlier path was bypassed, and it is refused rather
/// than admitted on some default.
pub fn required_workspace_action(msg: &NeighbourMsg) -> Option<WorkspaceAction> {
    match msg {
        // The workspace's state, published media, injected input and control consent change what
        // other members see or run.
        NeighbourMsg::SyncResp { .. }
        | NeighbourMsg::PermissionGrant { .. } => Some((TreePath::root(), ActionKind::Undoable)),
        // A document op: the least any op is (a comment). What each envelope changes is decided
        // again against the author's member access by the broker.
        NeighbourMsg::AppDocument { .. } => {
            Some((TreePath::root().field(COMMENTS_FIELD), ActionKind::Undoable))
        }
        // Asking for state the sender may read, or answering with content each piece of which is
        // verified on its own (signed ops, content hashes).
        NeighbourMsg::SyncReq { .. }
        | NeighbourMsg::ScrollbackRequest { .. }
        | NeighbourMsg::ScrollbackResponse { .. }
        | NeighbourMsg::DocumentContentWants { .. }
        | NeighbourMsg::DocumentContentPieces { .. }
        | NeighbourMsg::DocumentContentLacks { .. }
        | NeighbourMsg::DocumentContentRefused { .. }
        | NeighbourMsg::DocumentContentKept { .. }
        | NeighbourMsg::DocumentContentKeptMany { .. }
        | NeighbourMsg::DocumentContentReleased { .. }
        // Asking the device that wrote a record to write it again under the keys its readers
        // hold: it changes nothing the asker may not read, and only that device answers.
        | NeighbourMsg::WriteRemakeWanted { .. }
        // Ephemeral liveness of a member who can see the workspace; nothing is written to its
        // state.
        | NeighbourMsg::Heartbeat { .. }
        | NeighbourMsg::LivePresence { .. }
        // The sender's own device certificate, which only the workspace's host may promote into
        // its governance.
        | NeighbourMsg::IdentityAnnouncementV2 { .. }
        // Each remote action is authorized per call against its own declared permission.
        | NeighbourMsg::RemoteAction { .. }
        // Channel governance is signed by a member and checked against the membership; access
        // requests are how a reader obtains keys.
        | NeighbourMsg::MlsGovernance { .. }
        | NeighbourMsg::MlsAccessRequest { .. } => {
            Some((TreePath::root(), ActionKind::Read))
        }
        // Settled before the check: identity is how a sender becomes known at all; a device's
        // verdicts on its siblings' writes and its ask for a group's frames travel only between
        // the person's own devices, never in a workspace.
        NeighbourMsg::IdentityHello { .. }
        | NeighbourMsg::MlsGovernanceWanted { .. }
        | NeighbourMsg::WriteRefusals { .. }
        // The apps a workspace runs are read only from the host a copy is linked to, over that
        // link, never from a member.
        | NeighbourMsg::WorkspaceApps { .. }
        // Retired generations, refused where they enter (`NeighbourMsg::is_retired`): a shared
        // window's messages travel the workspace's live session (`tilo_live::share`), and content
        // is asked for and answered many at a time.
        | NeighbourMsg::IdentityAnnouncement { .. }
        | NeighbourMsg::PermissionRequest { .. }
        | NeighbourMsg::SurfaceFrame { .. }
        | NeighbourMsg::SurfaceStreamStart { .. }
        | NeighbourMsg::SurfaceStreamEnd { .. }
        | NeighbourMsg::RemoteInput { .. }
        | NeighbourMsg::MediaCapabilities { .. }
        | NeighbourMsg::SurfaceKeyframeRequest { .. }
        | NeighbourMsg::SurfaceViewRequest { .. }
        | NeighbourMsg::DocumentContentWant { .. }
        | NeighbourMsg::DocumentContentPiece { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_user_identity::{DeviceCapabilities, DeviceCert};

    fn read() -> WorkspaceAction {
        (TreePath::root(), ActionKind::Read)
    }

    /// Changing the workspace.
    fn change() -> WorkspaceAction {
        (TreePath::root(), ActionKind::Undoable)
    }

    /// The least change of a document: a comment.
    fn comment() -> WorkspaceAction {
        (TreePath::root().field(COMMENTS_FIELD), ActionKind::Undoable)
    }

    const WORKSPACE: &str = "6b3f9a10-0000-4000-8000-00000000000c";

    fn cert(user: [u8; 32], device: [u8; 32]) -> DeviceCert {
        DeviceCert {
            user_public_key: user,
            device_public_key: device,
            device_label: "Laptop".into(),
            capabilities: DeviceCapabilities::member(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        }
    }

    fn envelope() -> Box<collab_types::SignedOp> {
        Box::new(collab_types::SignedOp::new_unsigned(
            b"change".to_vec(),
            collab_types::document_artifact_id("so.tilo.notes", WORKSPACE, "notes"),
            collab_types::Ed25519PublicKey::from_bytes([2; 32]),
            collab_types::document_attestation_id("so.tilo.notes", WORKSPACE, "notes"),
            collab_types::OpKind::Change,
            web_time::SystemTime::UNIX_EPOCH,
            1,
        ))
    }

    /// One message of every variant with the action the check must decide it as. The check's own
    /// match is exhaustive; this table pins each decision.
    #[allow(
        clippy::too_many_lines,
        reason = "one entry per wire variant keeps the whole admission table in one place"
    )]
    fn every_variant() -> Vec<(NeighbourMsg, Option<WorkspaceAction>)> {
        use collab_types::{
            Ed25519PublicKey, MlsAccessRequestV1, MlsGovernanceAction, MlsGovernanceFrame,
            Signature, WorkspaceId,
        };
        let workspace = WorkspaceId::from_u128(0x5555_5555_5555_5555_5555_5555_5555_5555);
        let artifact = collab_types::document_artifact_id("so.tilo.notes", WORKSPACE, "notes");
        let device_cert = || Box::new(cert([1; 32], [2; 32]));
        vec![
            (
                NeighbourMsg::SyncReq {
                    since: Vec::new(),
                    workspace: WORKSPACE.into(),
                    invite_id: None,
                    nonce: 0,
                },
                Some(read()),
            ),
            (
                NeighbourMsg::SyncResp {
                    changes: Vec::new(),
                    workspace: WORKSPACE.into(),
                },
                Some(change()),
            ),
            (
                NeighbourMsg::SurfaceFrame {
                    surface: 7,
                    source_peer: 1,
                    encoded_h264: Vec::new(),
                    ts: 0,
                    seq: 0,
                },
                None,
            ),
            (
                NeighbourMsg::SurfaceStreamStart {
                    surface: 7,
                    source_peer: 1,
                    width: 1,
                    height: 1,
                    codec: "h264".into(),
                    ts: 0,
                    sender_monotonic_ns_at_send: 0,
                    colorimetry: None,
                    hdr_static_metadata: None,
                    bit_depth: 0,
                    app_id: String::new(),
                    tab: 0,
                },
                None,
            ),
            (
                NeighbourMsg::SurfaceStreamEnd {
                    surface: 7,
                    source_peer: 1,
                    ts: 0,
                },
                None,
            ),
            (
                NeighbourMsg::RemoteInput {
                    peer: 1,
                    surface: 7,
                    event: Vec::new(),
                },
                None,
            ),
            (
                NeighbourMsg::PermissionRequest {
                    peer: 1,
                    capability: "workspace-control:7:granted".into(),
                },
                None,
            ),
            (
                NeighbourMsg::PermissionGrant {
                    peer: 1,
                    capability: "workspace-control:7:granted".into(),
                },
                Some(change()),
            ),
            (NeighbourMsg::Heartbeat { peer: 1, ts: 0 }, Some(read())),
            (
                NeighbourMsg::IdentityHello {
                    protocol: neighbour_wire::PEER_PROTOCOL_VERSION,
                    cert: device_cert(),
                    revocations: Vec::new(),
                },
                None,
            ),
            (
                NeighbourMsg::AppDocument {
                    peer: 1,
                    app_id: "so.tilo.notes".into(),
                    cluster_id: WORKSPACE.into(),
                    document_id: "notes".into(),
                    envelope: envelope(),
                    readers: None,
                },
                Some(comment()),
            ),
            (
                NeighbourMsg::ScrollbackRequest {
                    artifact,
                    before_seq: 1,
                    max: 1,
                    requester: 1,
                },
                Some(read()),
            ),
            (
                NeighbourMsg::ScrollbackResponse {
                    artifact,
                    ops: vec![envelope()],
                    responder: 1,
                },
                Some(read()),
            ),
            (
                NeighbourMsg::IdentityAnnouncement {
                    workspace: WORKSPACE.into(),
                    device_cert: device_cert(),
                },
                None,
            ),
            (
                NeighbourMsg::IdentityAnnouncementV2 {
                    workspace: WORKSPACE.into(),
                    device_cert: device_cert(),
                    revocations: Vec::new(),
                },
                Some(read()),
            ),
            (
                NeighbourMsg::RemoteAction { frame: Vec::new() },
                Some(read()),
            ),
            (
                NeighbourMsg::MediaCapabilities {
                    peer: 1,
                    hardware_decode: Vec::new(),
                    software_decode: Vec::new(),
                    hardware_encode: Vec::new(),
                    software_encode: Vec::new(),
                },
                None,
            ),
            (
                NeighbourMsg::MlsGovernance {
                    workspace: WORKSPACE.into(),
                    frame: Box::new(MlsGovernanceFrame {
                        version: 2,
                        workspace,
                        previous_frame_digest: [7; 32],
                        epoch: 1,
                        action: MlsGovernanceAction::Commit {
                            removed: vec![Ed25519PublicKey::from_bytes([8; 32])],
                            added: Vec::new(),
                            commit: Vec::new(),
                            joining: None,
                            history: None,
                        },
                        signed_by: Ed25519PublicKey::from_bytes([9; 32]),
                        signature: Signature::from_bytes([0xAB; 64]),
                    }),
                    delivery: 0,
                },
                Some(read()),
            ),
            (
                NeighbourMsg::MlsAccessRequest {
                    workspace: WORKSPACE.into(),
                    request: Box::new(MlsAccessRequestV1 {
                        version: 1,
                        workspace,
                        device: Ed25519PublicKey::from_bytes([2; 32]),
                        key_package: Vec::new(),
                        issued_at: 0,
                        signature: Signature::from_bytes([0xCD; 64]),
                    }),
                    delivery: 0,
                },
                Some(read()),
            ),
            (
                NeighbourMsg::DocumentContentWants {
                    requester: 1,
                    cluster_id: WORKSPACE.into(),
                    wants: vec![neighbour_wire::content::Wanted {
                        app_id: "so.tilo.notes".into(),
                        hash: "ab".into(),
                        have: Vec::new(),
                    }],
                },
                Some(read()),
            ),
            (
                NeighbourMsg::DocumentContentPieces {
                    responder: 1,
                    requester: 2,
                    cluster_id: WORKSPACE.into(),
                    pieces: vec![neighbour_wire::content::Piece {
                        app_id: "so.tilo.notes".into(),
                        hash: "ab".into(),
                        total: 1,
                        offset: 0,
                        bytes: vec![1],
                    }],
                },
                Some(read()),
            ),
            (
                NeighbourMsg::DocumentContentWant {
                    requester: 1,
                    app_id: "so.tilo.notes".into(),
                    cluster_id: WORKSPACE.into(),
                    hash: "ab".into(),
                    have: Vec::new(),
                },
                None,
            ),
            (
                NeighbourMsg::DocumentContentPiece {
                    responder: 1,
                    requester: 2,
                    app_id: "so.tilo.notes".into(),
                    cluster_id: WORKSPACE.into(),
                    hash: "ab".into(),
                    total: 1,
                    offset: 0,
                    bytes: vec![1],
                },
                None,
            ),
            (
                NeighbourMsg::DocumentContentLacks {
                    responder: 1,
                    requester: 2,
                    app_id: "so.tilo.notes".into(),
                    cluster_id: WORKSPACE.into(),
                    hash: "ab".into(),
                },
                Some(read()),
            ),
            (
                NeighbourMsg::DocumentContentRefused {
                    responder: 1,
                    requester: 2,
                    app_id: "so.tilo.notes".into(),
                    cluster_id: WORKSPACE.into(),
                    hash: "ab".into(),
                },
                Some(read()),
            ),
            (
                NeighbourMsg::SurfaceKeyframeRequest {
                    peer: 1,
                    surface: 7,
                    seq: 3,
                },
                None,
            ),
            (
                NeighbourMsg::LivePresence {
                    peer: 1,
                    frame: vec![1],
                },
                Some(read()),
            ),
            (
                NeighbourMsg::SurfaceViewRequest {
                    peer: 1,
                    workspace: WORKSPACE.into(),
                    views: vec![neighbour_wire::SurfaceView {
                        tab: 1,
                        width: 16,
                        height: 16,
                    }],
                    decode: Vec::new(),
                },
                None,
            ),
            (
                NeighbourMsg::WriteRefusals {
                    refusals: Vec::new(),
                },
                None,
            ),
            (
                NeighbourMsg::MlsGovernanceWanted {
                    workspace: WORKSPACE.into(),
                    from_epoch: 0,
                },
                None,
            ),
        ]
    }

    #[test]
    fn required_workspace_action_is_explicit_for_every_variant() {
        let table = every_variant();
        let covered: std::collections::HashSet<_> = table
            .iter()
            .map(|(message, _)| std::mem::discriminant(message))
            .collect();
        assert_eq!(
            covered.len(),
            table.len(),
            "one message per variant, none repeated"
        );
        assert_eq!(table.len(), 30, "every NeighbourMsg variant has an entry");
        for (message, expected) in &table {
            assert_eq!(required_workspace_action(message), *expected, "{message:?}");
            // A retired generation is never admitted as a workspace's traffic.
            if message.is_retired() {
                assert_eq!(*expected, None, "{message:?}");
            }
        }
    }
}
