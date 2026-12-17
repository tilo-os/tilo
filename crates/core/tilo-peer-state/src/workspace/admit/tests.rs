//! One case per check of [`admit_workspace_changes`], each admitted and refused on
//! the production function — the same call both receivers make.
use super::*;
use crate::workspace::GovernanceRow;
use automerge::transaction::Transactable;
use automerge::{ROOT, ReadDoc, ScalarValue};
use std::collections::BTreeMap;
use tilo_action_policy::Change;
use tilo_action_policy::{Grantee, Role, roles};
use tilo_user_identity::{DeviceCapabilities, DeviceCert};

use crate::StatePeer;
use crate::fixture::{
    Founding, add_member_with, caught_up, labelled_with, list_identities, now_ns,
};
use crate::members::{
    MembershipOpCommand, SignedMembershipOp, heads, op::pending_writes, ops, put_op,
};
const WORKSPACE: &str = "0b5c3f1e-7d2a-4c1b-9e8f-6a5d4c3b2a19";
const NOW: u64 = 1_000;

fn key(byte: u8) -> String {
    hex::encode([byte; 32])
}

fn person_id(root: [u8; 32]) -> String {
    hex::encode(root)
}

/// The device of each person the tests name: the workspace's owner, an editor,
/// a viewer, an administrator and a newcomer.
fn owner_device() -> (ed25519_dalek::SigningKey, DeviceCert) {
    rooted(0x11)
}
fn editor_device() -> (ed25519_dalek::SigningKey, DeviceCert) {
    rooted(0x23)
}
fn viewer_device() -> (ed25519_dalek::SigningKey, DeviceCert) {
    rooted(0x35)
}
fn admin_device() -> (ed25519_dalek::SigningKey, DeviceCert) {
    rooted(0x57)
}
fn owner_root() -> [u8; 32] {
    owner_device().1.user_public_key
}
fn editor_root() -> [u8; 32] {
    editor_device().1.user_public_key
}
fn viewer_root() -> [u8; 32] {
    viewer_device().1.user_public_key
}
fn admin_root() -> [u8; 32] {
    admin_device().1.user_public_key
}
fn newcomer_root() -> [u8; 32] {
    rooted(0x69).1.user_public_key
}

/// Sign `changes` into `doc` as `by`, on top of every operation it holds.
fn sign(doc: &mut AutoCommit, by: &(ed25519_dalek::SigningKey, DeviceCert), changes: Vec<Change>) {
    crate::members::op::tests_support::sign_into(
        doc,
        by,
        crate::workspace::saved_shortcut::ns_at(NOW),
        changes,
    );
}

/// Sign, as `by`, that `person` holds `role`.
fn put_role(
    doc: &mut AutoCommit,
    by: &(ed25519_dalek::SigningKey, DeviceCert),
    person: [u8; 32],
    role: Role,
) {
    // The change writes as the device whose operation signs it, as production does.
    doc.set_actor(automerge::ActorId::from(by.1.device_public_key.to_vec()));
    crate::members::op::tests_support::set_member(doc, by, &person_id(person), role);
}

/// The maps a founded workspace holds, which its devices write their own rows
/// into before any of them writes.
fn founded_maps(doc: &mut AutoCommit) {
    use automerge::ObjType;
    for key in [
        crate::coverage::FIELD_V2,
        crate::durability::FIELD_V2,
        crate::removals::FIELD_V1,
        crate::marks::FIELD_V1,
        crate::standing::FIELD_V1,
        crate::state::invitation_receipts::RECEIPTS_KEY,
        crate::state::invitation_receipts::PARTS_KEY,
        tilo_desktop_model::projection::WORKSPACE_AUTOMATIONS_KEY,
        tilo_desktop_model::projection::WORKSPACE_PRESETS_KEY,
        tilo_desktop_model::projection::WORKSPACE_SANDBOX_KEY,
        tilo_desktop_model::projection::WORKSPACE_EFFECT_RECEIPTS_KEY,
        tilo_desktop_model::projection::WORKSPACE_EFFECT_HISTORY_KEY,
        tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY,
        crate::CHECKPOINT_CHECKS_KEY,
    ] {
        doc.put_object(ROOT, key, ObjType::Map).unwrap();
    }
}

/// A workspace of the owner's, with an editor and a viewer.
fn hosted() -> AutoCommit {
    let mut doc = AutoCommit::new();
    // The founding writes as the device that signs it, as production does.
    doc.set_actor(automerge::ActorId::from(
        owner_device().1.device_public_key.to_vec(),
    ));
    doc.put(ROOT, "workspace", WORKSPACE).unwrap();
    doc.put(ROOT, "name", "Workspace").unwrap();
    doc.put(ROOT, "owner", person_id(owner_root())).unwrap();
    founded_maps(&mut doc);
    list_identities(
        &mut doc,
        &[&owner_device().1, &editor_device().1, &viewer_device().1],
    );
    sign(
        &mut doc,
        &owner_device(),
        vec![
            Change::AddMember {
                person: person_id(editor_root()),
                role: Role::Editor,
            },
            Change::AddMember {
                person: person_id(viewer_root()),
                role: Role::Viewer,
            },
        ],
    );
    crate::fixture::sign_pending(&mut doc, &owner_device().0);
    doc
}

fn changes_after_by(
    before: &AutoCommit,
    (cert, key): (&DeviceCert, &ed25519_dalek::SigningKey),
    edit: impl FnOnce(&mut AutoCommit),
) -> Vec<Vec<u8>> {
    let mut after = before.clone();
    after.set_actor(crate::workspace_device_actor_at(
        &cert.device_public_key,
        super::super::base::generation(before),
    ));
    let heads = after.get_heads();
    edit(&mut after);
    crate::fixture::sign_pending(&mut after, key);
    after
        .get_changes(&heads)
        .into_iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

fn changes_after(before: &AutoCommit, edit: impl FnOnce(&mut AutoCommit)) -> Vec<Vec<u8>> {
    changes_after_by(before, (&owner_device().1, &owner_device().0), edit)
}

/// [`changes_after_by`] written under the device's host actor: what a device keeping the
/// workspace writes as the host its signed address names.
fn changes_after_as_host(
    before: &AutoCommit,
    (cert, key): (&DeviceCert, &ed25519_dalek::SigningKey),
    edit: impl FnOnce(&mut AutoCommit),
) -> Vec<Vec<u8>> {
    let mut after = before.clone();
    after.set_actor(crate::workspace_host_actor_at(
        &cert.device_public_key,
        super::super::base::generation(before),
    ));
    let heads = after.get_heads();
    edit(&mut after);
    crate::fixture::sign_pending(&mut after, key);
    after
        .get_changes(&heads)
        .into_iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

/// `doc` naming `cert`'s device a host of the workspace, by the address the device signed for
/// itself, as the governance records it.
fn keep_as_host(doc: &mut AutoCommit, (key, cert): (&ed25519_dalek::SigningKey, &DeviceCert)) {
    use automerge::ObjType;
    let workspace = tilo_server_protocol::WorkspaceId::parse(WORKSPACE).unwrap();
    let hint = tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1 {
        version: 1,
        holds_keys: true,
        runs_work: true,
        takes_members_work: false,
        label: String::new(),
        cloud: false,
        origin: None,
        workspace_id: workspace,
        endpoint_addr: iroh_base::EndpointAddr::new(
            iroh_base::EndpointId::from_bytes(&cert.device_public_key).unwrap(),
        ),
        user_public_key: cert.user_public_key,
        device_certificate: cert.clone(),
        packet_relay_url: "iroh:direct".into(),
    };
    let hint = tilo_workspace_join::sign_transport_hint(
        tilo_workspace_join::TRANSPORT_IROH_WORKSPACE_HOST_ENDPOINT_ADDR_V1,
        serde_json::to_string(&hint).unwrap(),
        cert.clone(),
        cert.device_public_key,
        key,
    )
    .unwrap();
    let hosts = match doc
        .get(ROOT, crate::state::WORKSPACE_KEEPING_DEVICES_KEY)
        .unwrap()
    {
        Some((_, hosts)) => hosts,
        None => doc
            .put_object(
                ROOT,
                crate::state::WORKSPACE_KEEPING_DEVICES_KEY,
                ObjType::Map,
            )
            .unwrap(),
    };
    doc.put(
        &hosts,
        hex::encode(cert.device_public_key),
        serde_json::to_string(&hint).unwrap(),
    )
    .unwrap();
    doc.commit();
}

fn all_changes(doc: &AutoCommit) -> Vec<Vec<u8>> {
    doc.clone()
        .get_changes(&[])
        .into_iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

fn member(writer_key: &str, root: [u8; 32]) -> Writer<'_> {
    Writer {
        key: writer_key,
        access: SenderAccess::Member {
            person: root,
            foreign: false,
        },
    }
}

fn admit(
    before: Option<&AutoCommit>,
    source: Writer<'_>,
    owner: &[u8; 32],
    changes: &[Vec<u8>],
) -> Result<AdmittedWorkspace, WorkspaceRefusal> {
    admit_anchored(before, source, owner, &[], changes)
}

/// [`admit`] on a replica whose own device, and the device it joined
/// through, are `anchors`.
fn admit_anchored(
    before: Option<&AutoCommit>,
    source: Writer<'_>,
    owner: &[u8; 32],
    anchors: &[[u8; 32]],
    changes: &[Vec<u8>],
) -> Result<AdmittedWorkspace, WorkspaceRefusal> {
    let held = before.map(|before| super::super::policy_of(before, WORKSPACE));
    admit_workspace_changes(
        WorkspaceAdmission {
            before,
            held: held.as_ref(),
            workspace: WORKSPACE,
            source,
            owner,
            administrators: &[],
            anchors,
            now_ns: crate::workspace::saved_shortcut::ns_at(NOW),
            signed_here: &[],
        },
        changes,
    )
    .map_err(|failure| match failure {
        AdmissionFailure::Refused(refusal) => refusal,
        // These changes are decided in this test's own process; a worker
        // failure would be the test failing, not a case to assert.
        AdmissionFailure::Device(reason) => WorkspaceRefusal::Malformed(reason),
    })
}

/// A record the workspace holds, as any member writes it.
fn hold_document(doc: &mut AutoCommit, record: &str) {
    tilo_desktop_model::projection::project_workspace_documents(
        doc,
        &BTreeMap::from([(record.to_owned(), "document".to_owned())]),
    )
    .unwrap();
}

fn take_ownership(doc: &mut AutoCommit, root: [u8; 32]) {
    doc.put(ROOT, "owner", person_id(root)).unwrap();
}

tilo_test_env::scenario! {
    fn a_batch_is_admitted_only_under_the_workspaces_authority;

    phase a_first_member_list_is_taken_in_where_the_device_it_joined_through_signed_on_it;
    // With nothing held, whoever sends the workspace's governance, it is taken in only where
    // the device this replica joined through signed its founding or an operation written on top
    // of it. A row listing a device anyone can write: no sender becomes the workspace's host by
    // answering first, nor by listing a device the replica trusts.
    {
        let mut listed = hosted();
        let (_, editor) = editor_device();
        list_device(&mut listed, &editor);
        let stranger = key(0xB0);
        let through = |anchor: &DeviceCert, doc: &AutoCommit| {
            admit_anchored(
                None,
                member(&stranger, newcomer_root()),
                &[0; 32],
                &[anchor.device_public_key],
                &all_changes(doc),
            )
        };
        let admitted = through(&owner_device().1, &listed)
            .expect("the owner's device signed the member list's root");
        assert_eq!(
            super::super::governance_of(Some(&admitted.candidate)).owner,
            Some(person_id(owner_root()))
        );
        let (_, newcomer) = rooted(0x69);
        for (anchor, what) in [(&editor, "listed"), (&newcomer, "named nowhere")] {
            assert_eq!(
                through(anchor, &listed).unwrap_err(),
                WorkspaceRefusal::WriteForbidden,
                "a device {what}, which signed nothing on the workspace, anchors nothing"
            );
        }
        listed.set_actor(crate::workspace_device_actor_at(
            &editor.device_public_key,
            0,
        ));
        sign(&mut listed, &editor_device(), Vec::new());
        crate::fixture::sign_pending(&mut listed, &editor_device().0);
        through(&editor, &listed).expect("the editor's device signed on the owner's founding");
    }

    phase a_base_keeps_the_workspace_s_authority_and_an_editor_writes_on_it;
    // A workspace started over from a base holds the authority it held, so a member
    // writes on the base as before it.
    {
        let workspace = hosted();
        let based = super::super::base::rebase(&workspace, automerge::ActorId::random(), &crate::fixture::key(7)).unwrap();
        assert_eq!(
            crate::workspace::policy_of(&based, WORKSPACE),
            crate::workspace::policy_of(&workspace, WORKSPACE)
        );
        let writer = key(0x02);
        let edit = changes_after(&based, |doc| hold_document(doc, "file:/plan.md"));
        assert!(
            admit(
                Some(&based),
                member(&writer, editor_root()),
                &owner_root(),
                &edit,
            )
            .is_ok()
        );
    }

    phase sender_needs_write_on_the_workspace_it_already_hosts;
    {
        let before = hosted();
        let edit = changes_after(&before, |doc| hold_document(doc, "file:/plan.md"));
        let writer = key(0x02);
        // The change is its signer's: a viewer's own, and one of a device no member holds.
        let (viewer_key, viewer) = viewer_device();
        let viewers = changes_after_by(&before, (&viewer, &viewer_key), |doc| {
            hold_document(doc, "file:/plan.md");
        });
        assert_eq!(
            admit(
                Some(&before),
                member(&hex::encode(viewer.device_public_key), viewer_root()),
                &owner_root(),
                &viewers,
            )
            .unwrap_err(),
            WorkspaceRefusal::WriteForbidden,
            "a viewer cannot rewrite workspace contents"
        );
        let stranger_key = ed25519_dalek::SigningKey::from_bytes(&[0x45; 32]);
        let stranger = crate::fixture::cert(
            &ed25519_dalek::SigningKey::from_bytes(&[0x44; 32]),
            &stranger_key,
            DeviceCapabilities::member(),
        );
        let strangers = changes_after_by(&before, (&stranger, &stranger_key), |doc| {
            hold_document(doc, "file:/plan.md");
        });
        assert_eq!(
            admit(
                Some(&before),
                member(&hex::encode(stranger.device_public_key), stranger.user_public_key),
                &owner_root(),
                &strangers,
            )
            .unwrap_err(),
            WorkspaceRefusal::WriteForbidden,
            "nor can someone who is not a member"
        );
        assert!(
            admit(
                Some(&before),
                member(&writer, editor_root()),
                &owner_root(),
                &edit,
            )
            .is_ok()
        );
        let added = changes_after(&before, |doc| hold_document(doc, "file:/notes.md"));
        assert!(
            admit(
                Some(&before),
                Writer {
                    key: &writer,
                    access: SenderAccess::TransportAuthorized,
                },
                &owner_root(),
                &added,
            )
            .is_ok(),
            "a transport that already decided Write is not asked again"
        );
    }

    phase malformed_batch_and_foreign_workspace_are_refused;
    {
        let before = hosted();
        let authority = key(0xA0);
        assert!(matches!(
            admit(
                Some(&before),
                member(&authority, owner_root()),
                &owner_root(),
                &[vec![0x85, 0x6f, 0x4a, 0x83, 0xff]],
            ),
            Err(WorkspaceRefusal::Malformed(_))
        ));
        let moved = changes_after(&before, |doc| {
            doc.put(ROOT, "workspace", "5b0e8c47-26a1-4f3e-8d9c-1a2b3c4d5e6f")
                .unwrap();
        });
        assert_eq!(
            admit(
                Some(&before),
                member(&authority, owner_root()),
                &owner_root(),
                &moved,
            )
            .unwrap_err(),
            WorkspaceRefusal::DeclaredWorkspaceMismatch
        );
    }

    phase the_member_list_changes_only_through_operations;
    // The owner writes governance as everyone does: through an operation its
    // role permits. A batch that moves governance without one is refused from
    // the owner's devices too.
    {
        let before = hosted();
        let seize = changes_after(&before, |doc| take_ownership(doc, editor_root()));
        let editor = key(0x02);
        let as_editor = member(&editor, editor_root());
        assert_eq!(
            admit(Some(&before), as_editor, &owner_root(), &seize).unwrap_err(),
            WorkspaceRefusal::GovernanceWriter,
            "an editor's governance change is refused"
        );
        for device in [0xA0, 0x05] {
            assert_eq!(
                admit(
                    Some(&before),
                    member(&key(device), owner_root()),
                    &owner_root(),
                    &seize
                )
                .unwrap_err(),
                WorkspaceRefusal::GovernanceWriter,
                "no device of the owner writes governance without an operation"
            );
        }
        // An echo re-states held governance under the sender's own actor.
        let echo = changes_after(&before, |doc| {
            doc.put(ROOT, "owner", person_id(owner_root())).unwrap();
        });
        assert!(admit(Some(&before), as_editor, &owner_root(), &echo).is_ok());
    }

    phase a_stored_layout_scope_is_no_governance;
    // A workspace made while the layout could be one member's own stores
    // the scope it was given (`layout_v1`). This build reads no scope: the value
    // is no longer governance, so a member's batch that carries it is admitted as
    // any other change, and the layout a workspace holds is its members'.
    {
        let before = hosted();
        let edit = changes_after(&before, |doc| {
            doc.put(ROOT, "layout_v1", "personal").unwrap();
            hold_document(doc, "file:/plan.md");
        });
        assert!(
            admit(
                Some(&before),
                member(&key(0x02), editor_root()),
                &owner_root(),
                &edit
            )
            .is_ok()
        );
    }

    phase a_first_answer_listing_no_device_here_is_refused;
    {
        let snapshot = all_changes(&hosted());
        let first = key(0xB0);
        assert_eq!(
            admit(
                None,
                Writer {
                    key: &first,
                    access: SenderAccess::TransportAuthorized,
                },
                &owner_root(),
                &snapshot,
            )
            .unwrap_err(),
            WorkspaceRefusal::WriteForbidden,
            "answering first does not make a peer the workspace's host"
        );
    }

    phase durable_and_import_governance_count_as_governance;
    {
        let before = hosted();
        let receipts = changes_after_by(&before, (&editor_device().1, &editor_device().0), |doc| {
            crate::durability::put(
                doc,
                BTreeMap::from([(
                    crate::coverage::route_key("app", "note"),
                    durable_receipt(1),
                )]),
            )
            .unwrap();
        });
        let editor = key(0x02);
        assert_eq!(
            admit(
                Some(&before),
                member(&editor, editor_root()),
                &owner_root(),
                &receipts,
            )
            .unwrap_err(),
            WorkspaceRefusal::GovernanceWriter
        );
    }

    phase refusals_keep_the_peer_state_messages;
    {
        for (refusal, message) in [
            (
                WorkspaceRefusal::RulesMissing,
                "the workspace's rules are not here yet",
            ),
            (
                WorkspaceRefusal::WriteForbidden,
                "workspace write forbidden",
            ),
            (
                WorkspaceRefusal::DeclaredWorkspaceMismatch,
                "declared workspace mismatch",
            ),
            (
                WorkspaceRefusal::GovernanceWriter,
                "governance is not this writer's to change",
            ),
            (
                WorkspaceRefusal::ReceiptImmutable,
                "effect receipt is immutable",
            ),
            (
                WorkspaceRefusal::ReceiptWriter,
                "effect receipt is not its writer's own",
            ),
        ] {
            assert_eq!(refusal.to_string(), message);
        }
    }
}

/// A receipt `actor` recorded for invocation `invocation`, as a member's
/// device records it.
fn effect(
    invocation: u128,
    actor: &tilo_actions::Actor,
) -> tilo_actions::receipt::WorkspaceEffectReceipt {
    tilo_actions::receipt::WorkspaceEffectReceipt::redacted(
        tilo_actions::InvocationId(uuid::Uuid::from_u128(invocation)),
        actor,
        tilo_actions::ActionContext::for_resource("resource", "kind", "Resource"),
        tilo_actions::EffectReceiptStatus::Succeeded,
        1,
    )
}

/// The changes recording `receipts` in `person`'s slice make on `before`.
fn device_of(person: [u8; 32]) -> (ed25519_dalek::SigningKey, DeviceCert) {
    if person == editor_root() {
        editor_device()
    } else if person == viewer_root() {
        viewer_device()
    } else {
        owner_device()
    }
}

fn recording(
    before: &AutoCommit,
    person: [u8; 32],
    receipts: &[tilo_actions::receipt::WorkspaceEffectReceipt],
) -> Vec<Vec<u8>> {
    let (key, cert) = device_of(person);
    changes_after_by(before, (&cert, &key), |doc| {
        tilo_desktop_model::projection::project_effect_receipts(doc, &person_id(person), receipts)
            .unwrap();
    })
}

tilo_test_env::scenario! {
    fn a_member_writes_only_their_own_receipts_shares_and_shortcuts;

    phase a_member_records_only_their_own_effect_receipts;
    {
        let before = hosted();
        let editor = key(0x02);
        let own = recording(
            &before,
            editor_root(),
            &[
                effect(1, &tilo_actions::MemberId::person(person_id(editor_root())).into()),
                effect(
                    2,
                    &tilo_actions::MemberId::agent("scribe", person_id(editor_root())).into(),
                ),
                // An app on their device that acted by itself is the author of its own effect.
                effect(6, &tilo_actions::Actor::App("so.tilo.discord".into())),
            ],
        );
        assert!(
            admit(
                Some(&before),
                member(&editor, editor_root()),
                &owner_root(),
                &own
            )
            .is_ok(),
            "their own receipts, their agents' and their apps', in their own slice"
        );
        for (slice, actor) in [
            (viewer_root(), person_id(editor_root())),
            (editor_root(), person_id(viewer_root())),
        ] {
            let foreign = {
                let (signer, cert) = editor_device();
                changes_after_by(&before, (&cert, &signer), |doc| {
                    tilo_desktop_model::projection::project_effect_receipts(
                        doc,
                        &person_id(slice),
                        &[effect(3, &tilo_actions::MemberId::person(actor).into())],
                    )
                    .unwrap();
                })
            };
            assert_eq!(
                admit(
                    Some(&before),
                    member(&editor, editor_root()),
                    &owner_root(),
                    &foreign
                )
                .unwrap_err(),
                WorkspaceRefusal::ReceiptWriter,
                "another's slice, or another's actor"
            );
        }
        // The editor's device writes an archive anchor into `slice`'s row: another person's row
        // is not its to write, whoever carries the change.
        let anchor = |slice: [u8; 32]| {
            let (signer, cert) = editor_device();
            changes_after_by(&before, (&cert, &signer), |doc| {
                let history = doc
                    .get(ROOT, "effect_history_root_v1")
                    .unwrap()
                    .unwrap()
                    .1;
                doc.put(
                    &history,
                    format!("{}/{}", person_id(slice), key(0x02)),
                    ScalarValue::Bytes(vec![7; 32]),
                )
                .unwrap();
            })
        };
        assert!(
            admit(
                Some(&before),
                member(&editor, editor_root()),
                &owner_root(),
                &anchor(editor_root())
            )
            .is_ok()
        );
        assert_eq!(
            admit(
                Some(&before),
                member(&editor, editor_root()),
                &owner_root(),
                &anchor(viewer_root())
            )
            .unwrap_err(),
            WorkspaceRefusal::ReceiptWriter,
            "only their own archive's anchor"
        );
        let viewer = key(0x03);
        assert!(
            admit(
                Some(&before),
                member(&viewer, viewer_root()),
                &owner_root(),
                &recording(
                    &before,
                    viewer_root(),
                    &[effect(5, &tilo_actions::MemberId::person(person_id(viewer_root())).into())]
                ),
            )
            .is_ok(),
            "one who only reads the workspace records their own receipts"
        );
        let relayed = recording(
            &before,
            editor_root(),
            &[effect(4, &tilo_actions::MemberId::person(person_id(editor_root())).into())],
        );
        let authority = key(0xA0);
        assert!(
            admit(
                Some(&before),
                member(&authority, owner_root()),
                &owner_root(),
                &relayed
            )
            .is_ok(),
            "the owner's devices relay what members recorded"
        );
    }

    phase a_member_shares_only_what_they_hold_and_ends_only_their_own_shares;
    // A share is its sharer's operation: one they may give takes effect, and one
    // they may not is kept and changes nothing.
    {
        use tilo_action_policy::Role;
        let before = hosted();
        let (editor_key, viewer_key) = (key(0x02), key(0x03));
        let (editor_signs, viewer_signs) = (editor_device(), viewer_device());
        let (editor, viewer) = (person_id(editor_root()), person_id(viewer_root()));
        let editing = writing(&before, &editor_signs, Some(Role::Editor));
        assert!(
            holds(&before, member(&editor_key, editor_root()), &editing, &editor, Role::Editor),
            "an Editor shares a note to edit as theirs"
        );
        let viewer_editing = writing(&before, &viewer_signs, Some(Role::Editor));
        assert!(
            !holds(&before, member(&viewer_key, viewer_root()), &viewer_editing, &viewer, Role::Editor),
            "a Viewer hands out no edit"
        );
        let viewing = writing(&before, &viewer_signs, Some(Role::Viewer));
        assert!(
            holds(&before, member(&viewer_key, viewer_root()), &viewing, &viewer, Role::Viewer),
            "but shares what they see"
        );

        let mut shared = before;
        let changes: Vec<_> = editing
            .into_iter()
            .map(|bytes| automerge::Change::from_bytes(bytes).unwrap())
            .collect();
        tilo_automerge::ApplyIncoming::apply_incoming(&mut shared, changes).unwrap();
        assert!(
            holds(
                &shared,
                member(&viewer_key, viewer_root()),
                &writing(&shared, &viewer_signs, None),
                &editor,
                Role::Editor
            ),
            "only its sharer ends a share"
        );
        assert!(
            !holds(
                &shared,
                member(&editor_key, editor_root()),
                &writing(&shared, &editor_signs, None),
                &editor,
                Role::Editor
            ),
            "its sharer ends it"
        );
    }

    phase a_shortcut_saved_with_a_certificate_issued_this_second_is_proven;
    // A shortcut saved from a device whose certificate was issued earlier in
    // the second it arrives in is proven: admission judges at the instant, not
    // at the start of its second.
    {
        use crate::workspace::saved_shortcut::tests::{NOW_NS, device, shortcut};
        let before = hosted();
        let writer = key(0x02);
        let mut editor = device(0x22, 0x02);
        editor.cert.issued_at_ns = NOW_NS + 400_000_000;
        tilo_user_identity::sign_device_cert(&mut editor.cert, &editor.root).unwrap();
        let batch = saving(&before, &editor.saves(WORKSPACE, shortcut("water")));
        admit_workspace_changes(
            WorkspaceAdmission {
                before: Some(&before),
                held: Some(&super::super::policy_of(&before, WORKSPACE)),
                workspace: WORKSPACE,
                source: member(&writer, editor_root()),
                owner: &owner_root(),
                administrators: &[],
                anchors: &[],
                now_ns: NOW_NS + 700_000_000,
                signed_here: &[],
                },
            &batch,
        )
        .expect("the certificate is valid at the instant the save arrives");
    }

    phase a_shortcut_names_as_its_saver_only_whose_device_signed_it;
    {
        use crate::workspace::saved_shortcut::tests::{device, shortcut};
        assert_eq!(
            crate::workspace::saved_shortcut::ns_at(NOW),
            crate::workspace::saved_shortcut::tests::NOW_NS
        );
        let before = hosted();
        let authority = key(0xA0);
        let writer = key(0x02);
        let owner = device(0x11, 0xA0);
        let editor = device(0x22, 0x02);
        let owner_copy = &owner_root();
        let as_editor = || member(&writer, editor_root());
        let as_owner = || member(&authority, owner_root());

        // The editor's device names the owner as who saved it.
        let mut forged = editor.saves(WORKSPACE, shortcut("water"));
        forged.saved_by = Some(owner.person());
        let mut unproven = shortcut("water");
        unproven.saved_by = Some(owner.person());
        for batch in [saving(&before, &forged), saving(&before, &unproven)] {
            assert_eq!(
                admit(Some(&before), as_editor(), owner_copy, &batch).unwrap_err(),
                WorkspaceRefusal::ShortcutAuthorship("water".into()),
                "a member cannot save a shortcut as another person"
            );
        }

        // The host is no exception: it names the editor without the
        // editor's device having signed.
        let mut forged = owner.saves(WORKSPACE, shortcut("ferns"));
        forged.saved_by = Some(editor.person());
        let mut unproven = shortcut("ferns");
        unproven.saved_by = Some(editor.person());
        for batch in [saving(&before, &forged), saving(&before, &unproven)] {
            assert_eq!(
                admit(Some(&before), as_owner(), owner_copy, &batch).unwrap_err(),
                WorkspaceRefusal::ShortcutAuthorship("ferns".into()),
                "the host cannot save a shortcut as a member"
            );
        }

        // A proof from another workspace does not move with the shortcut.
        let copied = saving(
            &before,
            &editor.saves("5e1d9a40-3c2b-4f6e-8a7d-1b2c3d4e5f60", shortcut("lamp")),
        );
        assert_eq!(
            admit(Some(&before), as_editor(), owner_copy, &copied).unwrap_err(),
            WorkspaceRefusal::ShortcutAuthorship("lamp".into()),
        );

        // The person's own device saves it; the host relaying that change is
        // judged by the device that signed it, not by itself.
        let own = saving(&before, &editor.saves(WORKSPACE, shortcut("water")));
        admit(Some(&before), as_editor(), owner_copy, &own)
            .expect("the editor's own device saves as the editor");
        let relayed = admit(Some(&before), as_owner(), owner_copy, &own)
            .expect("a relayed member change is judged by its signer")
            .candidate;
        assert!(
            admit(
                Some(&before),
                as_editor(),
                owner_copy,
                &saving(&before, &shortcut("nobody")),
            )
            .is_ok(),
            "a shortcut that names no saver arms nowhere"
        );

        // A shortcut held unchanged, even one saved before proofs existed, is
        // not written by an unrelated edit.
        let mut legacy = shortcut("lights");
        legacy.saved_by = Some(owner.person());
        let mut held = relayed;
        tilo_desktop_model::projection::project_workspace_shortcuts(
            &mut held,
            &[
                tilo_automation::SavedShortcut::encode(&editor.saves(WORKSPACE, shortcut("water"))),
                tilo_automation::SavedShortcut::encode(&legacy),
            ],
        )
        .unwrap();
        held.commit();
        let edit = changes_after(&held, |doc| hold_document(doc, "file:/plan.md"));
        assert!(
            admit(Some(&held), as_editor(), owner_copy, &edit).is_ok(),
            "a shortcut held unchanged is not a write"
        );
    }
}

/// The note every member is given a role over in the tests.
fn note() -> tilo_action_policy::TreePath {
    tilo_action_policy::TreePath::workspace(WORKSPACE)
        .app("so.tilo.notes")
        .kind("notes.notebook")
        .resource("p1")
}

/// The changes `by` sharing the note with everyone at `role`, or ending their share (`None`),
/// make on `before`.
fn writing(
    before: &AutoCommit,
    by: &(ed25519_dalek::SigningKey, DeviceCert),
    role: Option<tilo_action_policy::Role>,
) -> Vec<Vec<u8>> {
    changes_after_by(before, (&by.1, &by.0), |doc| {
        let changes = vec![Change::SetScopedRole {
            grantee: tilo_action_policy::Grantee::role(tilo_action_policy::Role::Viewer),
            scope: note(),
            role,
        }];
        sign(doc, by, changes);
    })
}

/// Whether the workspace `changes` make of `before` shares the note with everyone at `role`, as
/// `by` gave it.
fn holds(
    before: &AutoCommit,
    writer: Writer<'_>,
    changes: &[Vec<u8>],
    by: &str,
    role: tilo_action_policy::Role,
) -> bool {
    let admitted = admit(Some(before), writer, &owner_root(), changes)
        .expect("an operation that proves its writer is kept");
    let policy = crate::workspace::policy_of(&admitted.candidate, WORKSPACE);
    policy
        .everyone
        .iter()
        .any(|entry| entry.scope == note() && entry.by == by && entry.role == role)
}

fn coverage(sequence: u64) -> crate::coverage::Coverage {
    crate::coverage::Coverage {
        workspace: WORKSPACE.into(),
        app: "app".into(),
        record: "note".into(),
        payload_hash: [3; 32],
        heads: vec!["head".into()],
        author: [1; 32],
        sequence,
        watermarks: BTreeMap::new(),
    }
}

fn durable_receipt(generation: u64) -> crate::durability::DurableReceipt {
    crate::durability::DurableReceipt::new(coverage(2), generation).unwrap()
}

/// What a batch itself forbids is refused whoever wrote it, the host's own
/// device included: one row per such check, with the refusal it gives.
#[test]
fn a_forbidden_change_is_refused_even_from_the_owner() {
    let mut covered = hosted();
    crate::coverage::put(&mut covered, coverage(5)).unwrap();
    covered.commit();
    let coverage_rewind = changes_after(&covered, |doc| {
        crate::coverage::put(doc, coverage(4)).unwrap();
    });

    let route = crate::coverage::route_key("app", "note");
    let mut durable = hosted();
    crate::durability::put(
        &mut durable,
        BTreeMap::from([(route.clone(), durable_receipt(7))]),
    )
    .unwrap();
    durable.commit();
    let durability_rewind = changes_after(&durable, |doc| {
        crate::durability::put(doc, BTreeMap::from([(route, durable_receipt(6))])).unwrap();
    });

    let mut recorded = hosted();
    tilo_desktop_model::projection::project_effect_receipts(
        &mut recorded,
        &person_id(owner_root()),
        &[effect(
            1,
            &tilo_actions::MemberId::person(person_id(owner_root())).into(),
        )],
    )
    .unwrap();
    recorded.commit();
    let mut rewritten = effect(
        1,
        &tilo_actions::MemberId::person(person_id(owner_root())).into(),
    );
    rewritten.status = tilo_actions::EffectReceiptStatus::Cancelled;
    let receipt_rewrite = recording(&recorded, owner_root(), &[rewritten]);

    let authority = key(0xA0);
    for (case, before, changes, expected) in [
        ("coverage rewound", &covered, &coverage_rewind, "Coverage"),
        (
            "durability rewound",
            &durable,
            &durability_rewind,
            "Durability",
        ),
        (
            "an effect receipt rewritten",
            &recorded,
            &receipt_rewrite,
            "ReceiptImmutable",
        ),
    ] {
        let refusal = admit(
            Some(before),
            member(&authority, owner_root()),
            &owner_root(),
            changes,
        )
        .unwrap_err();
        let refused_as = match &refusal {
            WorkspaceRefusal::Coverage(_) => "Coverage",
            WorkspaceRefusal::Durability(_) => "Durability",
            WorkspaceRefusal::ReceiptImmutable => "ReceiptImmutable",
            _ => "another refusal",
        };
        assert_eq!(refused_as, expected, "{case}: {refusal:?}");
    }
}

/// The changes saving `shortcut` makes on top of `before`.
fn saving(before: &AutoCommit, shortcut: &tilo_automation::Shortcut) -> Vec<Vec<u8>> {
    changes_after(before, |doc| {
        tilo_desktop_model::projection::project_workspace_shortcuts(
            doc,
            &[tilo_automation::SavedShortcut::encode(shortcut)],
        )
        .unwrap();
    })
}

/// A hosted workspace with an editor the owner made an administrator.
fn with_administrator() -> AutoCommit {
    let mut doc = hosted();
    list_identities(&mut doc, &[&admin_device().1]);
    sign(
        &mut doc,
        &owner_device(),
        vec![
            Change::AddMember {
                person: person_id(admin_root()),
                role: Role::Editor,
            },
            Change::Grant(roles::administrator_grant(
                WORKSPACE,
                &person_id(admin_root()),
                Grantee::person(person_id(owner_root())),
            )),
        ],
    );
    doc.commit();
    doc
}

/// The role `changes` leave `person` in, admitted on `before` from `writer`.
fn role_after(
    before: &AutoCommit,
    writer: Writer<'_>,
    changes: &[Vec<u8>],
    person: [u8; 32],
) -> Option<Role> {
    let admitted = admit(Some(before), writer, &owner_root(), changes)
        .expect("an operation that proves its writer is kept");
    crate::workspace::policy_of(&admitted.candidate, WORKSPACE).role_of(&person_id(person))
}

tilo_test_env::scenario! {
    fn a_membership_operation_changes_what_its_writers_role_permits;

    phase an_administrator_admits_a_member_and_an_editors_admission_changes_nothing;
    {
        let before = with_administrator();
        let by_admin = changes_after_by(&before, (&admin_device().1, &admin_device().0), |doc| {
            put_role(doc, &admin_device(), newcomer_root(), Role::Commenter);
        });
        assert_eq!(
            role_after(
                &before,
                member(&key(0x05), admin_root()),
                &by_admin,
                newcomer_root()
            ),
            Some(Role::Commenter),
            "an administrator admits a member"
        );
        let by_editor = changes_after_by(&before, (&editor_device().1, &editor_device().0), |doc| {
            put_role(doc, &editor_device(), newcomer_root(), Role::Commenter);
        });
        assert_eq!(
            role_after(
                &before,
                member(&key(0x02), editor_root()),
                &by_editor,
                newcomer_root()
            ),
            None,
            "an editor admits no one"
        );
    }

    phase an_administrator_writes_membership_only;
    {
        let before = with_administrator();
        let rename = changes_after(&before, |doc| take_ownership(doc, admin_root()));
        assert_eq!(
            admit(
                Some(&before),
                member(&key(0x05), admin_root()),
                &owner_root(),
                &rename
            )
            .unwrap_err(),
            WorkspaceRefusal::GovernanceWriter
        );
        let above = changes_after_by(&before, (&admin_device().1, &admin_device().0), |doc| {
            put_role(doc, &admin_device(), newcomer_root(), Role::Owner);
        });
        assert_eq!(
            role_after(
                &before,
                member(&key(0x05), admin_root()),
                &above,
                newcomer_root()
            ),
            None,
            "an administrator hands out no owner's role"
        );
    }

    phase a_membership_change_stands_where_its_writer_held_the_grant;
    // A change stands when the revocation of its writer's grant was written on
    // top of it; one written after the revocation, or beside it, does not: the
    // owner's operation goes first.
    {
        let mut base = with_administrator();
        let revoke = |doc: &mut AutoCommit| {
            sign(
                doc,
                &owner_device(),
                vec![Change::Revoke(roles::administrator_grant_id(&person_id(
                    admin_root(),
                )))],
            );
            doc.commit();
        };
        let admits = |doc: &mut AutoCommit| {
            put_role(doc, &admin_device(), newcomer_root(), Role::Viewer);
            doc.commit();
        };
        let replayed = |doc: &AutoCommit| {
            crate::workspace::policy_of(doc, WORKSPACE).role_of(&person_id(newcomer_root()))
        };
        let mut earlier = base.fork();
        admits(&mut earlier);
        revoke(&mut earlier);
        assert_eq!(
            replayed(&earlier),
            Some(Role::Viewer),
            "made while the writer held the grant"
        );

        let mut later = base.fork();
        revoke(&mut later);
        admits(&mut later);
        assert_eq!(
            replayed(&later),
            None,
            "made after the revocation reached the writer"
        );

        let mut beside = base.fork();
        revoke(&mut beside);
        let mut concurrent = base.fork();
        admits(&mut concurrent);
        tilo_automerge::ApplyIncoming::merge_incoming(&mut beside, &mut concurrent).unwrap();
        assert_eq!(replayed(&beside), None, "the owner's revocation goes first");
    }

    phase a_role_permits_the_governance_a_members_operation_names;
    // A governance part is changed by a device whose role holds its action: an
    // administrator holds every governance action, so its device renames the
    // workspace with the operation that names the row it changed. Every receiver
    // shares this admission path.
    {
        let workspace = started();
        let before = &workspace.doc;
        let reached = crate::members::heads(&crate::members::op::tests_support::held_ops(before));
        let op = governing(
            &workspace.admin,
            &workspace.admin_key,
            reached,
            &[GovernanceRow::Settings],
        );
        let batch = changes_after_by(before, (&workspace.admin, &workspace.admin_key), |doc| {
            doc.put(ROOT, "name", "Renamed").unwrap();
            crate::members::op::tests_support::put_signed(doc, &op, &workspace.admin_key);
        });
        let admin = hex::encode(workspace.admin.device_public_key);
        let admitted = admit(
            Some(before),
            member_of(&admin, &workspace.admin),
            &workspace.owner.user_public_key,
            &batch,
        )
        .expect("an administrator holds the settings action");
        assert_eq!(name_of(&admitted.candidate).as_deref(), Some("Renamed"));

        let reached = crate::members::heads(&crate::members::op::tests_support::held_ops(&admitted.candidate));
        let op = governing(
            &workspace.admin,
            &workspace.admin_key,
            reached,
            &[GovernanceRow::Checkpoints],
        );
        let batch = changes_after_by(&admitted.candidate, (&workspace.admin, &workspace.admin_key), |doc| {
            crate::coverage::put(doc, coverage(1)).unwrap();
            crate::members::op::tests_support::put_signed(doc, &op, &workspace.admin_key);
        });
        let admitted = admit(
            Some(&admitted.candidate),
            member_of(&admin, &workspace.admin),
            &workspace.owner.user_public_key,
            &batch,
        )
        .expect("an administrator holds the action its checkpoints take");
        assert_eq!(
            crate::coverage::entries(&admitted.candidate).unwrap().len(),
            1
        );
    }

    phase a_governance_row_its_writers_role_does_not_permit_is_refused;
    // The same operation from a role that does not hold the row's action is
    // refused, and the refusal names the row and the action: an editor holds no
    // governance action, so its coverage write changes nothing.
    {
        let workspace = started();
        let before = &workspace.doc;
        let reached = crate::members::heads(&crate::members::op::tests_support::held_ops(before));
        let op = governing(
            &workspace.editor,
            &workspace.editor_key,
            reached,
            &[GovernanceRow::Checkpoints],
        );
        let batch = changes_after_by(before, (&workspace.editor, &workspace.editor_key), |doc| {
            crate::coverage::put(doc, coverage(1)).unwrap();
            crate::members::op::tests_support::put_signed(doc, &op, &workspace.editor_key);
        });
        let editor = hex::encode(workspace.editor.device_public_key);
        match admit(
            Some(before),
            member_of(&editor, &workspace.editor),
            &workspace.owner.user_public_key,
            &batch,
        ) {
            Err(WorkspaceRefusal::Membership(refusal)) => {
                for named in ["the workspace's checkpoints", "settings"] {
                    assert!(
                        refusal.contains(named),
                        "the refusal names {named}: {refusal}"
                    );
                }
            }
            other => panic!("an editor writes no checkpoints: {other:?}"),
        }
    }

    phase an_operation_names_exactly_the_governance_its_batch_changes;
    // The operation names what its batch changed and nothing else: a change no
    // operation names, or a row an operation names that no change of the batch
    // wrote, is refused.
    {
        let workspace = started();
        let before = &workspace.doc;
        let reached = crate::members::heads(&crate::members::op::tests_support::held_ops(before));
        let admin = hex::encode(workspace.admin.device_public_key);
        let unnamed = governing(&workspace.admin, &workspace.admin_key, reached.clone(), &[]);
        let batch = changes_after_by(before, (&workspace.admin, &workspace.admin_key), |doc| {
            doc.put(ROOT, "name", "Renamed").unwrap();
            crate::members::op::tests_support::put_signed(doc, &unnamed, &workspace.admin_key);
        });
        assert_eq!(
            admit(
                Some(before),
                member_of(&admin, &workspace.admin),
                &workspace.owner.user_public_key,
                &batch,
            )
            .unwrap_err(),
            WorkspaceRefusal::GovernanceWriter,
            "no operation names the change"
        );
        let spare = governing(
            &workspace.admin,
            &workspace.admin_key,
            reached,
            &[GovernanceRow::Settings, GovernanceRow::Versions],
        );
        let batch = changes_after_by(before, (&workspace.admin, &workspace.admin_key), |doc| {
            doc.put(ROOT, "name", "Renamed").unwrap();
            crate::members::op::tests_support::put_signed(doc, &spare, &workspace.admin_key);
        });
        assert_eq!(
            admit(
                Some(before),
                member_of(&admin, &workspace.admin),
                &workspace.owner.user_public_key,
                &batch,
            )
            .unwrap_err(),
            WorkspaceRefusal::GovernanceWriter,
            "an operation names a row the batch did not change"
        );
        // A batch that writes a row and puts it back as it was, as a server
        // detached and named again among the holders, still names it.
        let reached = crate::members::heads(&crate::members::op::tests_support::held_ops(before));
        let put_back = governing(
            &workspace.admin,
            &workspace.admin_key,
            reached,
            &[GovernanceRow::Settings],
        );
        let batch = changes_after_by(before, (&workspace.admin, &workspace.admin_key), |doc| {
            doc.put(ROOT, "name", "Renamed").unwrap();
            doc.put(ROOT, "name", "Workspace").unwrap();
            crate::members::op::tests_support::put_signed(doc, &put_back, &workspace.admin_key);
        });
        let admitted = admit(
            Some(before),
            member_of(&admin, &workspace.admin),
            &workspace.owner.user_public_key,
            &batch,
        )
        .expect("an operation names a row its batch wrote and put back");
        assert_eq!(name_of(&admitted.candidate).as_deref(), Some("Workspace"));
    }

    phase a_reader_relays_an_operation_that_proves_its_writer;
    // A device that only reads the workspace relays the operations it holds: the
    // operation proves its writer, so who sent it says nothing about who wrote it.
    {
        let workspace = started();
        let before = &workspace.doc;
        let guest = rooted(0x53).1;
        let reached = crate::members::heads(&crate::members::op::tests_support::held_ops(before));
        let op = admitting(&workspace.admin, &workspace.admin_key, reached, &guest);
        let batch = changes_after_by(before, (&workspace.admin, &workspace.admin_key), |doc| {
            crate::members::op::tests_support::put_signed(doc, &op, &workspace.admin_key);
        });
        let server = hex::encode(workspace.viewer.device_public_key);
        let admitted = admit(
            Some(before),
            member_of(&server, &workspace.viewer),
            &workspace.owner.user_public_key,
            &batch,
        )
        .expect("the operation is the administrator's, whoever relayed it");
        assert_eq!(
            crate::members::replay(&admitted.candidate, WORKSPACE).role_of(&person_of(&guest)),
            Some(Role::Commenter)
        );
    }
}

/// A device whose person root `seed` names: its certificate is signed by that
/// root, so a workspace document can name its person in its rows.
fn rooted(seed: u8) -> (ed25519_dalek::SigningKey, DeviceCert) {
    let root = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
    let key = ed25519_dalek::SigningKey::from_bytes(&[seed.wrapping_add(1); 32]);
    let cert = crate::fixture::cert(&root, &key, DeviceCapabilities::member());
    (key, cert)
}

/// Put `cert`'s device among `doc`'s device rows.
fn list_device(doc: &mut AutoCommit, cert: &DeviceCert) {
    let rows = match doc.get(ROOT, "peer_identities_v1").unwrap() {
        Some((_, rows)) => rows,
        None => doc
            .put_object(ROOT, "peer_identities_v1", automerge::ObjType::Map)
            .unwrap(),
    };
    let identity = crate::state::DeviceRow {
        device_cert: cert.clone(),
        revocations: Vec::new(),
        admission: None,
        admissions: Vec::new(),
        delegate: None,
        workspace_delegations: Vec::new(),
        removed: false,
        entry: None,
        backup_runner: None,
    };
    doc.put(
        &rows,
        hex::encode(cert.device_public_key),
        ScalarValue::Bytes(identity.encode().unwrap()),
    )
    .unwrap();
    crate::fixture::sign_pending(doc, &owner_device().0);
}

fn person_of(cert: &DeviceCert) -> String {
    hex::encode(cert.user_public_key)
}

fn member_of<'a>(key: &'a str, cert: &DeviceCert) -> Writer<'a> {
    Writer {
        key,
        access: SenderAccess::Member {
            person: cert.user_public_key,
            foreign: false,
        },
    }
}

/// An operation `cert` writes on top of `parents`, admitting `who` as a
/// commenter.
fn admitting(
    cert: &DeviceCert,
    key: &ed25519_dalek::SigningKey,
    parents: Vec<crate::members::OpId>,
    who: &DeviceCert,
) -> crate::members::SignedMembershipOp {
    crate::members::SignedMembershipOp::signed(
        WORKSPACE,
        cert,
        key,
        parents,
        crate::workspace::saved_shortcut::ns_at(NOW),
        crate::members::MembershipOpCommand::Project {
            changes: vec![tilo_action_policy::Change::AddMember {
                person: person_of(who),
                role: Role::Commenter,
            }],
        },
    )
    .unwrap()
}

/// A workspace its owner filled with an administrator, an editor and a viewer.
struct Started {
    doc: AutoCommit,
    owner: DeviceCert,
    admin_key: ed25519_dalek::SigningKey,
    admin: DeviceCert,
    editor_key: ed25519_dalek::SigningKey,
    editor: DeviceCert,
    viewer: DeviceCert,
}

fn started() -> Started {
    let (owner_key, owner) = owner_device();
    let (admin_key, admin) = rooted(0x21);
    let (editor_key, editor) = rooted(0x31);
    let (_, viewer) = rooted(0x41);
    let mut doc = AutoCommit::new();
    // The founding writes as the device that signs it, as production does.
    doc.set_actor(automerge::ActorId::from(owner.device_public_key.to_vec()));
    doc.put(ROOT, "workspace", WORKSPACE).unwrap();
    doc.put(ROOT, "owner", person_of(&owner)).unwrap();
    founded_maps(&mut doc);
    list_identities(&mut doc, &[&owner, &admin, &editor, &viewer]);
    let mut changes: Vec<Change> = [
        (&admin, Role::Moderator),
        (&editor, Role::Editor),
        (&viewer, Role::Viewer),
    ]
    .into_iter()
    .map(|(who, role)| Change::AddMember {
        person: person_of(who),
        role,
    })
    .collect();
    changes.push(Change::Grant(roles::administrator_grant(
        WORKSPACE,
        &person_of(&admin),
        Grantee::person(person_of(&owner)),
    )));
    sign(&mut doc, &(owner_key, owner.clone()), changes);
    doc.commit();
    Started {
        doc,
        owner,
        admin_key,
        admin,
        editor_key,
        editor,
        viewer,
    }
}

/// An operation `cert` writes on top of `parents`, naming the governance rows
/// its batch changes.
fn governing(
    cert: &DeviceCert,
    key: &ed25519_dalek::SigningKey,
    parents: Vec<crate::members::OpId>,
    rows: &[GovernanceRow],
) -> crate::members::SignedMembershipOp {
    crate::members::SignedMembershipOp::signed(
        WORKSPACE,
        cert,
        key,
        parents,
        crate::workspace::saved_shortcut::ns_at(NOW),
        crate::members::MembershipOpCommand::Governance {
            rows: rows.to_vec(),
        },
    )
    .unwrap()
}

fn name_of(doc: &AutoCommit) -> Option<String> {
    match doc.get(ROOT, "name").ok().flatten() {
        Some((automerge::Value::Scalar(value), _)) => match value.as_ref() {
            ScalarValue::Str(name) => Some(name.to_string()),
            _ => None,
        },
        _ => None,
    }
}

/// Two devices holding the workspace document its founder seeded: the founder
/// seeds it once, and every other device starts from the changes it sent.
fn two_devices_founded_by_seed() -> (AutoCommit, AutoCommit) {
    let (key, cert) = owner_device();
    let seed =
        crate::seed_workspace(WORKSPACE, (&cert, &key), std::slice::from_ref(&cert)).unwrap();
    let mut a = crate::workspace::candidate(None, &seed).unwrap();
    a.set_actor(automerge::ActorId::from(vec![0x51; 32]));
    let mut b = crate::workspace::candidate(None, &seed).unwrap();
    b.set_actor(automerge::ActorId::from(vec![0x52; 32]));
    (a, b)
}

/// Two devices writing their first checkpoint coverage without seeing each
/// other keep both routes after a merge: they write into the map the workspace
/// is founded with.
#[test]
fn two_devices_first_checkpoint_coverage_both_survive_a_merge() {
    let mut first = coverage(1);
    first.app = "first.app".into();
    let mut second = coverage(1);
    second.app = "second.app".into();
    let (mut a, mut b) = two_devices_founded_by_seed();
    crate::coverage::put(&mut a, first).unwrap();
    crate::coverage::put(&mut b, second).unwrap();
    a.commit();
    b.commit();
    tilo_automerge::ApplyIncoming::merge_incoming(&mut a, &mut b).unwrap();
    let held = crate::coverage::entries(&a).unwrap();
    assert_eq!(held.len(), 2, "both routes' coverage keeps: {held:?}");
}

/// Two devices writing their first durability receipts without seeing each
/// other keep both routes after a merge.
#[test]
fn two_devices_first_durability_receipts_both_survive_a_merge() {
    let mut first = coverage(1);
    first.app = "first.app".into();
    let mut second = coverage(1);
    second.app = "second.app".into();
    let first = crate::durability::DurableReceipt::new(first, 2).unwrap();
    let second = crate::durability::DurableReceipt::new(second, 2).unwrap();
    let (mut a, mut b) = two_devices_founded_by_seed();
    crate::durability::put(
        &mut a,
        BTreeMap::from([(crate::coverage::route_key("first.app", "note"), first)]),
    )
    .unwrap();
    crate::durability::put(
        &mut b,
        BTreeMap::from([(crate::coverage::route_key("second.app", "note"), second)]),
    )
    .unwrap();
    a.commit();
    b.commit();
    tilo_automerge::ApplyIncoming::merge_incoming(&mut a, &mut b).unwrap();
    let held = crate::durability::entries(&a).unwrap();
    assert_eq!(held.len(), 2, "both routes' receipts keep: {held:?}");
}

/// Another device of the owner's: the owner's root certifies a key of its own.
fn owners_other_device(seed: u8) -> (ed25519_dalek::SigningKey, DeviceCert) {
    let root = ed25519_dalek::SigningKey::from_bytes(&[0x11; 32]);
    let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
    let cert = crate::fixture::cert(&root, &key, DeviceCapabilities::member());
    (key, cert)
}

/// The workspace document `founder` seeds, started over from a base `bases` times, as a
/// host does at each admission.
fn founded_by((key, founder): &(ed25519_dalek::SigningKey, DeviceCert), bases: u64) -> AutoCommit {
    let seed =
        crate::seed_workspace(WORKSPACE, (founder, key), std::slice::from_ref(founder)).unwrap();
    let mut doc = crate::workspace::candidate(None, &seed).unwrap();
    for _ in 0..bases {
        doc =
            super::super::base::rebase(&doc, automerge::ActorId::random(), &crate::fixture::key(7))
                .unwrap();
    }
    doc
}

/// The owner's restored computer, which never held the workspace, founds one of its own under
/// the workspace's id. Neither its founding nor any base of it, however many admissions it went
/// through, replaces what the host holds or merges beside it; the host's own next base still
/// replaces the document as before.
#[test]
fn a_workspace_founded_again_under_its_id_replaces_nothing_its_host_holds() {
    let host = owner_device();
    let mut held = founded_by(&host, 1);
    hold_document(&mut held, "file:/plan.md");
    held.commit();
    let restored = owners_other_device(0x77);
    let restored_key = hex::encode(restored.1.device_public_key);
    for (bases, what) in [
        (0, "its founding"),
        (1, "a base as old as the host's"),
        (5, "a newer base"),
    ] {
        let refounded = all_changes(&founded_by(&restored, bases));
        assert_eq!(
            admit(
                Some(&held),
                member(&restored_key, owner_root()),
                &owner_root(),
                &refounded,
            )
            .map(|admitted| admitted.rebased),
            Err(WorkspaceRefusal::Refounded),
            "{what} of another founding is refused"
        );
        // A receiver refusing it does not take itself for behind its host.
        assert!(!matches!(
            super::super::base::lineage(Some(&held), &refounded),
            super::super::base::Lineage::Newer { .. }
        ));
    }
    // A base its maker wrote under its own actor of the next generation, with no compaction
    // signing it.
    let maker = crate::fixture::key(7);
    let unsigned = all_changes(
        &super::super::base::rebase(
            &held,
            crate::workspace_device_actor_at(&maker.verifying_key().to_bytes(), 2),
            &maker,
        )
        .unwrap(),
    );
    assert_eq!(
        admit(
            Some(&held),
            member(&restored_key, owner_root()),
            &owner_root(),
            &unsigned,
        )
        .map(|admitted| admitted.rebased),
        Err(WorkspaceRefusal::Compaction(
            super::super::compaction::CompactionRefusal::Unsigned
        )),
        "a base no device signed replaces nothing"
    );
    let next = all_changes(
        &super::super::compaction::compact(
            &held,
            crate::workspace_device_actor_at(&host.1.device_public_key, 2),
            (&host.1, &host.0),
            WORKSPACE,
            1,
        )
        .unwrap(),
    );
    let admitted = admit(
        Some(&held),
        member(&restored_key, owner_root()),
        &owner_root(),
        &next,
    )
    .expect("the compaction the owner's device signed is the workspace's next base");
    assert!(
        admitted.rebased,
        "a newer base of the same founding replaces the document"
    );
    assert_eq!(
        crate::workspace::policy_of(&admitted.candidate, WORKSPACE),
        crate::workspace::policy_of(&held, WORKSPACE),
        "the base holds the workspace's authority as the document held it"
    );
}

/// The workspace its owner founded and made `admin_root` an administrator of, and the device
/// that keeps its history: `admin_device()`.
fn administrator_keeps() -> (AutoCommit, (ed25519_dalek::SigningKey, DeviceCert), String) {
    let mut held = founded_by(&owner_device(), 1);
    let (_, admin_cert) = admin_device();
    list_identities(&mut held, &[&admin_cert]);
    sign(
        &mut held,
        &owner_device(),
        vec![
            Change::AddMember {
                person: person_id(admin_root()),
                role: Role::Editor,
            },
            Change::Grant(roles::administrator_grant(
                WORKSPACE,
                &person_id(admin_root()),
                Grantee::person(person_id(owner_root())),
            )),
        ],
    );
    held.commit();
    let admin = admin_device();
    let admin_key = hex::encode(admin.1.device_public_key);
    (held, admin, admin_key)
}

/// An administrator keeping the workspace's history makes someone else an administrator, then
/// the workspace's next base: a device keeping it adopts that base, whose governance the
/// operation it adds says it changes, as it would take the operation in a batch. Handing the
/// workspace to someone, which only its owner does, changes nothing in a base as in a batch.
#[test]
fn a_newer_base_an_administrator_made_carries_the_administrators_it_made() {
    let (held, admin, admin_key) = administrator_keeps();
    let rebased_after = |edit: &dyn Fn(&mut AutoCommit)| {
        let mut made = held.clone();
        edit(&mut made);
        made.commit();
        all_changes(
            &super::super::compaction::compact(
                &made,
                crate::workspace_device_actor_at(&admin.1.device_public_key, 2),
                (&admin.1, &admin.0),
                WORKSPACE,
                1,
            )
            .unwrap(),
        )
    };
    let based = |changes: Vec<Change>| {
        rebased_after(&|made: &mut AutoCommit| sign(made, &admin, changes.clone()))
    };
    let adopted = |changes: &[Vec<u8>]| {
        admit_workspace_changes(
            WorkspaceAdmission {
                before: Some(&held),
                held: Some(&super::super::policy_of(&held, WORKSPACE)),
                workspace: WORKSPACE,
                source: member(&admin_key, admin_root()),
                owner: &owner_root(),
                administrators: &[admin_root()],
                now_ns: crate::workspace::saved_shortcut::ns_at(NOW),
                signed_here: &[],
                anchors: &[],
            },
            changes,
        )
    };

    let made = adopted(&based(vec![
        Change::AddMember {
            person: person_id(newcomer_root()),
            role: Role::Editor,
        },
        Change::Grant(roles::administrator_grant(
            WORKSPACE,
            &person_id(newcomer_root()),
            Grantee::person(person_id(admin_root())),
        )),
    ]))
    .unwrap_or_else(|failure| panic!("the administrator's base is adopted: {failure:?}"));
    assert!(made.rebased, "the base replaces the document");
    assert!(
        crate::workspace::policy_of(&made.candidate, WORKSPACE)
            .is_administrator(&person_id(newcomer_root())),
        "the base carries the administrator it made"
    );

    let handed = adopted(&based(vec![Change::TransferOwnership {
        person: person_id(newcomer_root()),
    }]))
    .unwrap_or_else(|failure| panic!("the administrator's base is kept: {failure:?}"));
    let policy = crate::workspace::policy_of(&handed.candidate, WORKSPACE);
    assert!(
        policy.is_owner(&person_id(owner_root())) && !policy.is_owner(&person_id(newcomer_root())),
        "an administrator's base does not hand the workspace to anyone"
    );

    refuses_a_base_whose_changes_its_author_may_not_make(&held, rebased_after, adopted);
}

/// A base whose operation names a change its author has no grant for is refused whole, as is one
/// changing the workspace's governance with no operation naming the change.
fn refuses_a_base_whose_changes_its_author_may_not_make(
    held: &AutoCommit,
    rebased_after: impl Fn(&dyn Fn(&mut AutoCommit)) -> Vec<Vec<u8>>,
    adopted: impl Fn(&[Vec<u8>]) -> Result<AdmittedWorkspace, AdmissionFailure>,
) {
    let (stranger_key, stranger) = rooted(0x71);
    let reached = crate::members::heads(&crate::members::op::tests_support::held_ops(held));
    let renamed_by_stranger = rebased_after(&|made: &mut AutoCommit| {
        made.put(ROOT, "name", "Renamed").unwrap();
        let op = governing(
            &stranger,
            &stranger_key,
            reached.clone(),
            &[GovernanceRow::Settings],
        );
        crate::members::op::tests_support::put_signed(made, &op, &stranger_key);
    });
    match adopted(&renamed_by_stranger) {
        Err(AdmissionFailure::Refused(WorkspaceRefusal::Membership(refusal))) => assert!(
            refusal.contains("is not the writer's"),
            "the refusal names what the stranger changed: {refusal}"
        ),
        other => {
            panic!("a base renamed by someone the workspace grants nothing is refused: {other:?}")
        }
    }
    let renamed_unnamed = rebased_after(&|made: &mut AutoCommit| {
        made.put(ROOT, "name", "Renamed").unwrap();
    });
    assert!(
        matches!(
            adopted(&renamed_unnamed),
            Err(AdmissionFailure::Refused(
                WorkspaceRefusal::GovernanceWriter
            ))
        ),
        "a base renaming the workspace with no operation naming it is refused"
    );
}

/// The key a Viewer made for an agent, scoped to this workspace and expiring at `expires_ns`.
fn viewers_agent_key(expires_ns: u64) -> (ed25519_dalek::SigningKey, DeviceCert) {
    let root = ed25519_dalek::SigningKey::from_bytes(&[0x35; 32]);
    let key = ed25519_dalek::SigningKey::from_bytes(&[0x3a; 32]);
    let workspace = *uuid::Uuid::parse_str(WORKSPACE).unwrap().as_bytes();
    let cert = labelled_with(
        &root,
        &key,
        "Scribe",
        DeviceCapabilities::agent_grant(tilo_user_identity::AgentScope::agent_in(
            workspace, "scribe",
        )),
        2_000_000,
        Some(expires_ns),
    );
    assert_eq!(cert.user_public_key, viewer_root());
    (key, cert)
}

/// The grant `cert`'s key is admitted under, as its own admission writes it.
fn own_grant_of(cert: &DeviceCert) -> collab_types::workspace_grant::WorkspaceGrant {
    collab_types::workspace_grant::WorkspaceGrant {
        id: collab_types::workspace_grant::WorkspaceGrant::id_of(&cert.device_public_key),
        person: hex::encode(cert.user_public_key),
        device: hex::encode(cert.device_public_key),
        name: "Scribe".to_owned(),
        scope: cert
            .capabilities
            .agent
            .as_ref()
            .and_then(tilo_user_identity::AgentScope::workspace_name),
        expires_ms: cert.expires_at_ns.map(|expiry| expiry / 1_000_000),
        parent: None,
        created_ms: cert.issued_at_ns / 1_000_000,
        revoked_ms: None,
    }
}

/// The changes `signer` signs writing `grant` among `before`'s grants, under its id.
fn granting(
    before: &AutoCommit,
    signer: (&DeviceCert, &ed25519_dalek::SigningKey),
    grant: &collab_types::workspace_grant::WorkspaceGrant,
) -> Vec<Vec<u8>> {
    use collab_types::workspace_grant::WORKSPACE_GRANTS_KEY;
    changes_after_by(before, signer, |doc| {
        let grants = match doc.get(ROOT, WORKSPACE_GRANTS_KEY).unwrap() {
            Some((_, grants)) => grants,
            None => doc
                .put_object(ROOT, WORKSPACE_GRANTS_KEY, automerge::ObjType::Map)
                .unwrap(),
        };
        doc.put(
            &grants,
            grant.id.as_str(),
            serde_json::to_string(grant).unwrap(),
        )
        .unwrap();
    })
}

/// [`granting`] as a device commits it with no key's signature: the change a device that cannot
/// sign its own governance writes.
fn unsigned_granting(
    before: &AutoCommit,
    device: &DeviceCert,
    grant: &collab_types::workspace_grant::WorkspaceGrant,
) -> Vec<Vec<u8>> {
    use collab_types::workspace_grant::WORKSPACE_GRANTS_KEY;
    let mut after = before.clone();
    after.set_actor(crate::workspace_device_actor_at(
        &device.device_public_key,
        super::super::base::generation(before),
    ));
    let heads = after.get_heads();
    let grants = match after.get(ROOT, WORKSPACE_GRANTS_KEY).unwrap() {
        Some((_, grants)) => grants,
        None => after
            .put_object(ROOT, WORKSPACE_GRANTS_KEY, automerge::ObjType::Map)
            .unwrap(),
    };
    after
        .put(
            &grants,
            grant.id.as_str(),
            serde_json::to_string(grant).unwrap(),
        )
        .unwrap();
    after.commit();
    after
        .get_changes(&heads)
        .into_iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

/// A Viewer's agent key, listed in the workspace, records only the grant its certificate gives
/// it beside its row: never one reaching further, lasting longer or hung under another key's.
/// Recording its own leaves its person a Viewer, as no grant names a role.
#[test]
fn a_viewers_agent_key_records_only_the_grant_its_certificate_gives() {
    use collab_types::workspace_grant::WorkspaceGrant;
    let expires_ns = 9_000_000_000;
    let (agent_key, agent) = viewers_agent_key(expires_ns);
    let mut before = hosted();
    list_device(&mut before, &agent);
    let sender = hex::encode(agent.device_public_key);
    let own = own_grant_of(&agent);
    let written = |grant: &WorkspaceGrant| {
        admit(
            Some(&before),
            Writer {
                key: &sender,
                access: SenderAccess::Enrolling,
            },
            &owner_root(),
            &granting(&before, (&agent, &agent_key), grant),
        )
    };
    let viewers_device = viewer_device().1.device_public_key;
    let wider = [
        (
            "reaching every workspace of its person's",
            WorkspaceGrant {
                scope: None,
                ..own.clone()
            },
        ),
        (
            "never ending",
            WorkspaceGrant {
                expires_ms: None,
                ..own.clone()
            },
        ),
        (
            "ending after its certificate",
            WorkspaceGrant {
                expires_ms: Some(expires_ns / 100_000),
                ..own.clone()
            },
        ),
        (
            "hung under another key's grant",
            WorkspaceGrant {
                parent: Some(WorkspaceGrant::id_of(&editor_device().1.device_public_key)),
                ..own.clone()
            },
        ),
        (
            "made before its certificate",
            WorkspaceGrant {
                created_ms: 0,
                ..own.clone()
            },
        ),
        (
            "of its person's own device",
            WorkspaceGrant {
                id: WorkspaceGrant::id_of(&viewers_device),
                device: hex::encode(viewers_device),
                ..own.clone()
            },
        ),
    ];
    for (what, grant) in wider {
        assert!(
            matches!(written(&grant), Err(WorkspaceRefusal::WriteForbidden)),
            "a grant {what} is refused"
        );
    }
    let admitted = written(&own).expect("its own grant is recorded");
    assert_eq!(
        crate::workspace::policy_of(&admitted.candidate, WORKSPACE)
            .active_role(&person_id(viewer_root())),
        Some(Role::Viewer),
        "recording its grant leaves its person a Viewer"
    );
}

/// `doc` started over from the base the owner's device signed.
fn signed_base(doc: &AutoCommit) -> AutoCommit {
    let (key, owner) = owner_device();
    let next = super::super::base::generation(doc).saturating_add(1);
    let actor = crate::workspace_device_actor_at(&owner.device_public_key, next);
    super::super::compaction::compact(doc, actor, (&owner, &key), WORKSPACE, 1).unwrap()
}

const BASE_WRITER: Result<(), WorkspaceRefusal> = Err(WorkspaceRefusal::GovernanceWriter);

/// A change on `next`'s base alone writing `value` as its compaction signature, signed by `signer`.
fn signed_compaction_copy(
    next: &AutoCommit,
    signer: &(ed25519_dalek::SigningKey, DeviceCert),
    value: Vec<u8>,
) -> Vec<u8> {
    let base = super::super::base::root(&mut next.clone()).unwrap();
    let mut signing = next.clone().fork_at(&[base]).unwrap();
    let generation = super::super::base::generation(next);
    signing.set_actor(crate::workspace_device_actor_at(
        &signer.1.device_public_key,
        generation,
    ));
    signing
        .put(ROOT, super::super::compaction::COMPACTION_KEY, value)
        .unwrap();
    crate::fixture::sign_pending(&mut signing, &signer.0);
    signing
        .get_last_local_change()
        .unwrap()
        .raw_bytes()
        .to_vec()
}

/// What a base says of itself is the state its maker signed, so no change after it rewrites it,
/// the owner's included: its generation, which every device signs its governance under, its
/// coverage, the heads it replaced, which `lineage` drops waiting changes by, the history it kept
/// and its signature. That holds in a batch on the base, beside a newer base and in a newcomer's
/// first copy. A signed compaction enters as before, and another device's copy of its signature
/// does not stand for the maker's own.
#[test]
fn what_a_base_says_of_itself_is_written_by_its_maker_alone() {
    use super::super::{base::*, compaction::COMPACTION_KEY};
    let mut listed = hosted();
    list_device(&mut listed, &owner_device().1);
    let based = signed_base(&listed);
    let next = signed_base(&based);
    let anchors = [owner_device().1.device_public_key];
    let (editor, owner) = (("02", editor_root()), ("a0", owner_root()));
    let admitted =
        |before: Option<&AutoCommit>, (key, root): (&str, [u8; 32]), batch: &[Vec<u8>]| {
            admit_anchored(before, member(key, root), &owner_root(), &anchors, batch)
        };
    for field in [
        BASE_KEY,
        COVERS_KEY,
        HELD_KEY,
        REPLACED_KEY,
        EARLIER_KEY,
        KEPT_KEY,
        COMPACTION_KEY,
    ] {
        let on_base = changes_after(&based, |doc| doc.put(ROOT, field, 7_u64).unwrap());
        let refused = admitted(Some(&based), editor, &on_base).map(|_| ());
        assert_eq!(refused, BASE_WRITER, "{field} on the base");
        let written = changes_after(&next, |doc| doc.put(ROOT, field, 7_u64).unwrap());
        let beside = [all_changes(&next), written].concat();
        for before in [Some(&based), None] {
            let refused = admitted(before, editor, &beside).map(|_| ());
            // A newer base's generation and signature are judged with the base, before this rule.
            let first = [BASE_KEY, COMPACTION_KEY].contains(&field) && refused.is_err();
            assert!(
                first || refused == BASE_WRITER,
                "{field} beside a newer base"
            );
        }
    }
    // The editor's delete or overwrite of the signature, its dependencies pointed at the base
    // alone: its op still names the signature it takes the place of.
    let repointed = |edit: fn(&mut AutoCommit)| {
        let change = changes_after_by(&based, (&editor_device().1, &editor_device().0), edit)
            .pop()
            .unwrap();
        let mut change = automerge::Change::try_from(&change[..]).unwrap().decode();
        change.deps = vec![root(&mut based.clone()).unwrap()];
        change.hash = None;
        automerge::Change::from(change).raw_bytes().to_vec()
    };
    let batches = [
        vec![repointed(|doc| doc.delete(ROOT, COMPACTION_KEY).unwrap())],
        vec![repointed(|doc| {
            doc.put(ROOT, COMPACTION_KEY, vec![1_u8, 2, 3]).unwrap();
        })],
        changes_after(&based, |doc| {
            let (_, covers) = doc.get(ROOT, COVERS_KEY).unwrap().unwrap();
            doc.put(&covers, "ff", 99_u64).unwrap();
        }),
        changes_after(&based, |doc| doc.delete(ROOT, EARLIER_KEY).unwrap()),
        changes_after(&based, |doc| doc.delete(ROOT, REPLACED_KEY).unwrap()),
    ];
    for batch in batches {
        assert_eq!(
            admitted(Some(&based), editor, &batch).map(|_| ()),
            BASE_WRITER
        );
    }
    let Some((automerge::Value::Scalar(real), _)) = next.get(ROOT, COMPACTION_KEY).unwrap() else {
        panic!("the newer base is signed")
    };
    let ScalarValue::Bytes(real) = real.into_owned() else {
        panic!("a signature is bytes")
    };
    let base_alone: Vec<Vec<u8>> = all_changes(&next).into_iter().take(1).collect();
    let bad_copy = signed_compaction_copy(&next, &viewer_device(), vec![1, 2, 3]);
    let real_copy = signed_compaction_copy(&next, &editor_device(), real);
    for before in [Some(&based), None] {
        admitted(before, owner, &all_changes(&next)).expect("the newer base and its signature");
        let unsigned = [all_changes(&next), vec![bad_copy.clone()]].concat();
        assert_eq!(admitted(before, editor, &unsigned).map(|_| ()), BASE_WRITER);
        let copied = [base_alone.clone(), vec![real_copy.clone()]].concat();
        assert!(matches!(
            admitted(before, editor, &copied),
            Err(WorkspaceRefusal::Compaction(
                super::super::compaction::CompactionRefusal::Unproven(_)
            ))
        ));
    }
}

/// A key the workspace took off its member list records no grant of its own.
#[test]
fn a_removed_key_records_no_grant_of_its_own() {
    let (agent_key, agent) = viewers_agent_key(9_000_000_000);
    let mut before = hosted();
    let rows = before.get(ROOT, "peer_identities_v1").unwrap().unwrap().1;
    let mut row = crate::state::DeviceRow::bare(agent.clone());
    row.removed = true;
    before
        .put(
            &rows,
            hex::encode(agent.device_public_key),
            ScalarValue::Bytes(row.encode().unwrap()),
        )
        .unwrap();
    before.commit();
    let sender = hex::encode(agent.device_public_key);
    let written = admit(
        Some(&before),
        Writer {
            key: &sender,
            access: SenderAccess::Enrolling,
        },
        &owner_root(),
        &granting(&before, (&agent, &agent_key), &own_grant_of(&agent)),
    );
    assert!(
        matches!(written, Err(WorkspaceRefusal::WriteForbidden)),
        "{:?}",
        written.map(|_| ())
    );
}

#[test]
fn an_enrolling_batch_answers_for_the_row_write_it_releases_from_waiting() {
    // A key's change that marks the Editor's device removed waits for the key's own grant record
    // it stands on; the grant, sent later as the key enrolling, releases it.
    let (agent_key, agent) = viewers_agent_key(9_000_000_000);
    let mut before = hosted();
    list_device(&mut before, &agent);
    let grant = granting(&before, (&agent, &agent_key), &own_grant_of(&agent));
    let mut on_grant = before.clone();
    let editor = hex::encode(editor_device().1.device_public_key);
    let apply = |doc: &mut AutoCommit, changes: &[Vec<u8>]| {
        tilo_automerge::ApplyIncoming::apply_incoming(
            doc,
            changes
                .iter()
                .map(|bytes| automerge::Change::from_bytes(bytes.clone()).unwrap()),
        )
        .unwrap();
    };
    apply(&mut on_grant, &grant);
    let takes_out = changes_after_by(&on_grant, (&agent, &agent_key), |doc| {
        let rows = doc.get(ROOT, "peer_identities_v1").unwrap().unwrap().1;
        let Some((automerge::Value::Scalar(value), _)) = doc.get(&rows, editor.as_str()).unwrap()
        else {
            panic!("the Editor's device is listed");
        };
        let ScalarValue::Bytes(bytes) = value.as_ref() else {
            panic!("a device row is bytes");
        };
        let mut row = crate::state::DeviceRow::decode(bytes).unwrap();
        row.removed = true;
        doc.put(
            &rows,
            editor.as_str(),
            ScalarValue::Bytes(row.encode().unwrap()),
        )
        .unwrap();
    });
    let mut waiting = before.clone();
    apply(&mut waiting, &takes_out);
    let sender = hex::encode(agent.device_public_key);
    let enrolling = Writer {
        key: &sender,
        access: SenderAccess::Enrolling,
    };
    assert!(
        admit(Some(&waiting), enrolling, &owner_root(), &grant).is_err(),
        "the Editor's row the released change rewrites is the batch's to answer for"
    );
}

/// The delegation the owner's root signed for `cert`'s device, withdrawn before `NOW`.
fn withdrawn_delegation(cert: &DeviceCert) -> crate::state::DelegateRow {
    crate::state::DelegateRow {
        delegation: tilo_workspace_join::delegation::Delegation {
            user_public_key: cert.user_public_key,
            device_public_key: cert.device_public_key,
            delegate: tilo_workspace_join::delegation::Delegate::Agent {
                agent_id: "scribe".to_owned(),
            },
            label: "Scribe".to_owned(),
            color: [0; 3],
            scope: tilo_workspace_join::delegation::DelegateScope {
                workspaces: vec![crate::join::WorkspaceId::parse(WORKSPACE).unwrap()],
                apps: Vec::new(),
            },
            issued_at_ns: 1,
            expires_at_ns: 2_000_000_000_000_000,
            signature: [0; 64],
        },
        withdrawn_at_ns: Some(1),
    }
}

/// A hosted workspace listing `cert`'s device with `delegate` as the delegation it holds.
fn held_with_delegation(cert: &DeviceCert, delegate: crate::state::DelegateRow) -> AutoCommit {
    let mut doc = hosted();
    let rows = doc.get(ROOT, "peer_identities_v1").unwrap().unwrap().1;
    let row = crate::state::DeviceRow {
        device_cert: cert.clone(),
        revocations: Vec::new(),
        admission: None,
        admissions: Vec::new(),
        delegate: Some(delegate),
        workspace_delegations: Vec::new(),
        removed: false,
        backup_runner: None,
        entry: None,
    };
    doc.put(
        &rows,
        hex::encode(cert.device_public_key),
        ScalarValue::Bytes(row.encode().unwrap()),
    )
    .unwrap();
    crate::fixture::sign_pending(&mut doc, &owner_device().0);
    doc.commit();
    doc
}

/// A hosted workspace listing `cert`'s device among its rows too.
fn held_with_agent(cert: &DeviceCert) -> AutoCommit {
    let mut doc = hosted();
    list_identities(&mut doc, &[cert]);
    crate::fixture::sign_pending(&mut doc, &owner_device().0);
    doc.commit();
    doc
}

/// The owner's agent, rooted at the fixture owner's root.
fn owners_agent_key() -> (ed25519_dalek::SigningKey, DeviceCert) {
    crate::fixture::owners_agent(
        &ed25519_dalek::SigningKey::from_bytes(&[0x11; 32]),
        WORKSPACE,
    )
}

/// That the workspace ended the key `cert`'s grant: revoked, or with an expiry already passed.
fn ended_grant(mut doc: AutoCommit, cert: &DeviceCert) -> AutoCommit {
    use collab_types::workspace_grant::{WORKSPACE_GRANTS_KEY, WorkspaceGrant};
    let grants = match doc.get(ROOT, WORKSPACE_GRANTS_KEY).unwrap() {
        Some((_, grants)) => grants,
        None => doc
            .put_object(ROOT, WORKSPACE_GRANTS_KEY, automerge::ObjType::Map)
            .unwrap(),
    };
    let grant = WorkspaceGrant {
        id: WorkspaceGrant::id_of(&cert.device_public_key),
        person: hex::encode(cert.user_public_key),
        device: hex::encode(cert.device_public_key),
        name: "Scribe".to_owned(),
        scope: cert
            .capabilities
            .agent
            .as_ref()
            .and_then(tilo_user_identity::AgentScope::workspace_name),
        expires_ms: None,
        parent: None,
        created_ms: 1,
        revoked_ms: Some(1),
    };
    doc.put(
        &grants,
        grant.id.as_str(),
        serde_json::to_string(&grant).unwrap(),
    )
    .unwrap();
    crate::fixture::sign_pending(&mut doc, &owner_device().0);
    doc.commit();
    doc
}

/// The changes `doc` holds past `base`'s heads, to apply to another copy.
fn changes_of(doc: &AutoCommit, base: &AutoCommit) -> Vec<automerge::Change> {
    doc.clone()
        .get_changes(&base.clone().get_heads())
        .into_iter()
        .map(|change| automerge::Change::try_from(change.raw_bytes()).unwrap())
        .collect()
}

/// The row key `<person>/<device>` of `cert`'s device.
fn row_of(cert: &DeviceCert) -> String {
    format!(
        "{}/{}",
        hex::encode(cert.user_public_key),
        hex::encode(cert.device_public_key)
    )
}

/// A change `signer` writes putting `bytes` in `entry` of `row` among the map under `key`.
fn row_edit(
    before: &AutoCommit,
    signer: (&DeviceCert, &ed25519_dalek::SigningKey),
    key: &str,
    row: &str,
    entry: &str,
    bytes: Vec<u8>,
) -> Vec<Vec<u8>> {
    changes_after_by(before, signer, |doc| {
        let rows = match doc.get(ROOT, key).unwrap() {
            Some((_, rows)) => rows,
            None => doc.put_object(ROOT, key, automerge::ObjType::Map).unwrap(),
        };
        let entries = match doc.get(&rows, row).unwrap() {
            Some((_, entries)) => entries,
            None => doc.put_object(&rows, row, automerge::ObjType::Map).unwrap(),
        };
        doc.put(&entries, entry, ScalarValue::Bytes(bytes)).unwrap();
    })
}

/// A verdict `device` signs over its own refusal, as its device files it.
fn verdict(device: &(ed25519_dalek::SigningKey, DeviceCert)) -> Vec<u8> {
    let mut refusal = neighbour_wire::WriteRefusal {
        workspace: WORKSPACE.to_owned(),
        app: "so.tilo.notes".to_owned(),
        record: "note".to_owned(),
        author: [9; 32],
        seq: 1,
        operation: String::new(),
        changes: Vec::new(),
        reason: neighbour_wire::RefusalReason::Forbidden,
        detail: "test".to_owned(),
        by: device.1.device_public_key,
        at_ns: 1,
        signature: Vec::new(),
    };
    refusal.sign(&device.0).unwrap();
    postcard::to_allocvec(&refusal).unwrap()
}

/// The owner's founded workspace and its key, and a member's key and certificate, as the
/// phases that write and relay forged changes use them.
fn founding_with_member() -> (
    Founding,
    StatePeer,
    (ed25519_dalek::SigningKey, DeviceCert),
    (ed25519_dalek::SigningKey, DeviceCert),
) {
    let (owner_key, owner_cert) = crate::fixture::device(1, 2);
    let founding = Founding::by(&(owner_key.clone(), owner_cert.clone()));
    let mut owner = founding.peer();
    let (member_key, member_cert, _) =
        add_member_with(&mut owner, &owner_key, crate::fixture::at(), 2, 4);
    (
        founding,
        owner,
        (owner_key, owner_cert),
        (member_key, member_cert),
    )
}

/// The change `cert`/`key` writes on `peer`'s workspace under `actor`'s device actor: a change
/// any device may write.
fn project_change(
    peer: &StatePeer,
    signer: (&DeviceCert, &ed25519_dalek::SigningKey),
    actor: &DeviceCert,
) -> Vec<Vec<u8>> {
    projecting(peer, signer, actor, (Vec::new(), 0))
}

/// [`project_change`] projecting `changes`, signed at `at_ns`.
fn projecting(
    peer: &StatePeer,
    (cert, key): (&DeviceCert, &ed25519_dalek::SigningKey),
    actor: &DeviceCert,
    (changes, at_ns): (Vec<Change>, u64),
) -> Vec<Vec<u8>> {
    let mut doc = peer.admitted_workspace().unwrap().clone();
    let before = doc.get_heads();
    doc.set_actor(peer.workspace_actor_in(&actor.device_public_key, 0));
    let signed = SignedMembershipOp::signed_writing(
        peer.workspace_id(),
        cert,
        key,
        (heads(&ops(&doc, peer.workspace_id())), at_ns),
        MembershipOpCommand::Project { changes },
        Some(pending_writes(&doc).unwrap()),
    )
    .unwrap();
    put_op(&mut doc, &signed).unwrap();
    crate::workspace::signature::commit(
        &mut doc,
        key,
        &automerge::transaction::CommitOptions::default(),
    )
    .unwrap();
    doc.get_changes(&before)
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

/// The device that signed `bytes`, when it carries a signature footer.
fn signature_bytes(bytes: &[u8]) -> [u8; 32] {
    automerge::Change::try_from(bytes)
        .ok()
        .and_then(|change| crate::workspace::signature::signer_of(&change))
        .unwrap()
}

/// `changes` relayed by `from`'s device into a fresh copy: the copy, or why not.
fn relay(
    owner: &mut StatePeer,
    founding: &Founding,
    from: &dyn collab_types::signer::DeviceSigner,
    changes: Vec<Vec<u8>>,
) -> Result<StatePeer, (neighbour_wire::RefusalReason, String)> {
    let mut receiver = caught_up(owner, founding);
    receiver
        .receive_from(
            crate::TransportOrigin::ServerDelta(from.device_public_key()),
            neighbour_wire::NeighbourMsg::SyncResp {
                changes,
                workspace: crate::fixture::WORKSPACE.to_owned(),
            },
            crate::fixture::at(),
        )
        .map_err(|error| match error {
            crate::AdmissionError::Rejected { reason, detail } => (reason, detail),
            other => (neighbour_wire::RefusalReason::Malformed, other.to_string()),
        })
        .map(|_| receiver)
}

/// A device key whose public key begins with `prefix`: at generation zero a change's actor is
/// the device key itself, so the two devices' actors share it.
fn key_sharing(prefix: &[u8]) -> ed25519_dalek::SigningKey {
    loop {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let seed = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut bytes = [0u8; 32];
        bytes[..4].copy_from_slice(&seed.to_le_bytes());
        let key = ed25519_dalek::SigningKey::from_bytes(&bytes);
        if key.verifying_key().to_bytes().starts_with(prefix) {
            return key;
        }
    }
}

/// The refusal admitting `changes` on `before`, carried by `source`, gets in the owner's
/// workspace: the shape every phase below judges a change in.
fn refused_by(before: &AutoCommit, source: Writer<'_>, changes: &[Vec<u8>]) -> WorkspaceRefusal {
    admit(Some(before), source, &owner_root(), changes).unwrap_err()
}

/// Whether admitting `changes` on `before`, carried by `source`, is taken in.
fn taken_in(before: &AutoCommit, source: Writer<'_>, changes: &[Vec<u8>]) -> bool {
    admit(Some(before), source, &owner_root(), changes).is_ok()
}

/// The bytes of a check `device` signs over `checkpoint`, as its row keeps it.
fn signed_check(
    (key, cert): (&ed25519_dalek::SigningKey, &DeviceCert),
    checkpoint: [u8; 32],
) -> Vec<u8> {
    let mut check = crate::state::CheckpointCheck {
        workspace: WORKSPACE.to_owned(),
        app: "so.tilo.notes".to_owned(),
        record: "note".to_owned(),
        checkpoint: checkpoint.to_vec(),
        through: Vec::new(),
        by: cert.device_public_key,
        at_ns: 1,
        signature: Vec::new(),
    };
    let unsigned = postcard::to_allocvec(&check).unwrap();
    check.signature = collab_types::signer::sign_now(key, unsigned)
        .unwrap()
        .to_vec();
    postcard::to_allocvec(&check).unwrap()
}

tilo_test_env::scenario! {
    fn a_change_is_taken_in_only_under_the_actor_its_signer_writes_as;

    phase a_change_relayed_by_an_editor_is_judged_by_its_signer;
    {
        let before = hosted();
        // A viewer's write, relayed by an editor, is the viewer's: its role decides.
        let viewer = changes_after_by(&before, (&viewer_device().1, &viewer_device().0), |doc| {
            doc.put(ROOT, "scratch", "viewer's").unwrap();
        });
        let refusal = refused_by(&before, member(&key(0x02), editor_root()), &viewer);
        assert_eq!(refusal, WorkspaceRefusal::WriteForbidden);
        assert_eq!(refusal.to_string(), "workspace write forbidden");
        // A member's coverage write, relayed by a keeper, is the member's: no checkpoint is its.
        let coverage = changes_after_by(&before, (&editor_device().1, &editor_device().0), |doc| {
            crate::coverage::put(doc, coverage(1)).unwrap();
        });
        assert_eq!(
            refused_by(&before, member(&key(0xA0), owner_root()), &coverage),
            WorkspaceRefusal::GovernanceWriter,
            "a keeper's carrier carries a member's change to no checkpoint"
        );
    }

    phase a_relayed_change_is_judged_by_its_signers_standing;
    {
        // The same change written into the owner's rows: a receipt, a verdict and a check the
        // editor's device signs belong to the editor's own rows, and each is refused by the slice
        // it writes, whichever device carries it.
        let before = hosted();
        let (editor_key, editor) = editor_device();
        let owner_row = row_of(&owner_device().1);
        let receipt = changes_after_by(&before, (&editor, &editor_key), |doc| {
            tilo_desktop_model::projection::project_effect_receipts(
                doc,
                &person_id(owner_root()),
                &[effect(
                    7,
                    &tilo_actions::MemberId::person(person_id(owner_root())).into(),
                )],
            )
            .unwrap();
        });
        let verdict_row = row_edit(
            &before,
            (&editor, &editor_key),
            tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY,
            &owner_row,
            "entry",
            vec![1],
        );
        let check = row_edit(
            &before,
            (&editor, &editor_key),
            crate::CHECKPOINT_CHECKS_KEY,
            &owner_row,
            "entry",
            vec![1],
        );
        for (what, edit, expected) in [
            ("a receipt", receipt, WorkspaceRefusal::ReceiptWriter),
            ("a verdict", verdict_row, WorkspaceRefusal::RefusalWriter),
            ("a check", check, WorkspaceRefusal::CheckpointCheckWriter),
        ] {
            let refusal = admit(
                Some(&before),
                member(&key(0xA0), owner_root()),
                &owner_root(),
                &edit,
            )
            .expect_err(what); let _ = what;
            assert_eq!(
                refusal, expected,
                "another person's {what} is not the signer's, whoever carries it"
            );
        }
        // An administrator's own change into an editor's row: no exemption.
        let with_admin = with_administrator();
        let (admin_key, admin_cert) = admin_device();
        let theirs = row_edit(
            &with_admin,
            (&admin_cert, &admin_key),
            tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY,
            &row_of(&editor),
            "entry",
            verdict(&(admin_key.clone(), admin_cert.clone())),
        );
        assert_eq!(
            refused_by(&with_admin, member(&key(0x04), admin_root()), &theirs),
            WorkspaceRefusal::RefusalWriter,
            "no owner or administrator writes another device's row"
        );
        // The same row the editor wrote and signed itself, carried by an administrator.
        let own = row_edit(
            &with_admin,
            (&editor, &editor_key),
            tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY,
            &row_of(&editor),
            "entry",
            verdict(&(editor_key.clone(), editor.clone())),
        );
        assert!(
            taken_in(&with_admin, member(&key(0xA0), owner_root()), &own),
            "a member's own signed verdict is the member's, though an administrator relays it"
        );
        // A key the workspace lists nowhere signs another person's receipts: whatever device
        // carried it, it writes nothing but the admission a held member judges.
        let (fresh_key, fresh) = rooted(0x77);
        let unlisted = changes_after_by(&before, (&fresh, &fresh_key), |doc| {
            tilo_desktop_model::projection::project_effect_receipts(
                doc,
                &person_id(owner_root()),
                &[effect(
                    8,
                    &tilo_actions::MemberId::person(person_id(owner_root())).into(),
                )],
            )
            .unwrap();
        });
        assert_eq!(
            refused_by(&before, member(&key(0xA0), owner_root()), &unlisted),
            WorkspaceRefusal::WriteForbidden,
            "an unlisted device writes its own admission only"
        );
    }

    phase an_agents_row_is_judged_as_the_agent_not_its_person;
    {
        let agent = owners_agent_key();
        let before = held_with_agent(&agent.1);
        // A durability receipt is the owner's to publish; its agent's is not.
        let receipt = changes_after_by(&before, (&agent.1, &agent.0), |doc| {
            crate::durability::put(
                doc,
                BTreeMap::from([(crate::coverage::route_key("app", "note"), durable_receipt(1))]),
            )
            .unwrap();
        });
        assert_eq!(
            refused_by(&before, member(&key(0xA0), owner_root()), &receipt),
            WorkspaceRefusal::GovernanceWriter,
            "an agent writes no checkpoint its person keeps"
        );
        // Its delegation withdrawn: it stands as no one, though its certificate still runs.
        let withdrawn = held_with_delegation(&agent.1, withdrawn_delegation(&agent.1));
        let edit = changes_after_by(&withdrawn, (&agent.1, &agent.0), |doc| {
            doc.put(ROOT, "scratch", "withdrawn agent").unwrap();
        });
        assert_eq!(
            refused_by(&withdrawn, member(&key(0xA0), owner_root()), &edit),
            WorkspaceRefusal::WriteForbidden,
            "a withdrawn delegation is no one's, though its certificate still runs"
        );
        // The workspace ended its grant: the same, with a certificate still valid.
        let ended = ended_grant(held_with_agent(&agent.1), &agent.1);
        let edit = changes_after_by(&ended, (&agent.1, &agent.0), |doc| {
            doc.put(ROOT, "scratch", "ended agent").unwrap();
        });
        assert_eq!(
            refused_by(&ended, member(&key(0xA0), owner_root()), &edit),
            WorkspaceRefusal::WriteForbidden,
            "a key its workspace ended stands as no one, though its certificate still runs"
        );
    }

    phase a_hosts_actor_and_a_publishers_own_rows_are_their_devices;
    {
        // The editor's device keeps the workspace: under its host actor it writes no other
        // person's receipts, and as itself it writes its own.
        let mut before = hosted();
        let (editor_key, editor) = editor_device();
        keep_as_host(&mut before, (&editor_key, &editor));
        let other = changes_after_as_host(&before, (&editor, &editor_key), |doc| {
            tilo_desktop_model::projection::project_effect_receipts(
                doc,
                &person_id(owner_root()),
                &[effect(
                    7,
                    &tilo_actions::MemberId::person(person_id(owner_root())).into(),
                )],
            )
            .unwrap();
        });
        assert_eq!(
            refused_by(&before, member(&key(0x03), editor_root()), &other),
            WorkspaceRefusal::ReceiptWriter,
            "a host's actor writes no other person's receipts"
        );
        let own = changes_after_by(&before, (&editor, &editor_key), |doc| {
            tilo_desktop_model::projection::project_effect_receipts(
                doc,
                &person_id(editor_root()),
                &[effect(
                    31,
                    &tilo_actions::MemberId::person(person_id(editor_root())).into(),
                )],
            )
            .unwrap();
        });
        assert!(
            taken_in(&before, member(&key(0xA0), owner_root()), &own),
            "a keeper's own receipts are its own, though the owner relays them"
        );
    }

    phase a_keys_first_check_is_taken_in_and_anothers_row_is_not;
    {
        // Two key holders' first checks in one batch: each creates its own row in the map, and
        // each is judged on its own row alone. The same check written into another device's row
        // is refused.
        let before = hosted();
        let (editor_key, editor) = editor_device();
        let (owner_key, owner) = owner_device();
        let mut batch = row_edit(
            &before,
            (&editor, &editor_key),
            crate::CHECKPOINT_CHECKS_KEY,
            &row_of(&editor),
            "first",
            signed_check((&editor_key, &editor), [7; 32]),
        );
        batch.extend(row_edit(
            &before,
            (&owner, &owner_key),
            crate::CHECKPOINT_CHECKS_KEY,
            &row_of(&owner),
            "first",
            signed_check((&owner_key, &owner), [8; 32]),
        ));
        assert!(
            taken_in(&before, member(&key(0xA0), owner_root()), &batch),
            "two key holders' first checks are taken in together"
        );
        let theirs = row_edit(
            &before,
            (&editor, &editor_key),
            crate::CHECKPOINT_CHECKS_KEY,
            &row_of(&owner),
            "second",
            signed_check((&editor_key, &editor), [9; 32]),
        );
        assert_eq!(
            refused_by(&before, member(&key(0xA0), owner_root()), &theirs),
            WorkspaceRefusal::CheckpointCheckWriter,
            "the same map, another device's row, is refused"
        );
    }

    phase an_editors_checkpoint_write_is_refused;
    {
        // A checkpoint row is a keeper's, in a project's change and on its own.
        let before = hosted();
        let (editor_key, editor) = editor_device();
        let project = changes_after_by(&before, (&editor, &editor_key), |doc| {
            crate::coverage::put(doc, coverage(1)).unwrap();
            crate::members::op::tests_support::sign_into(
                doc,
                &(editor_key.clone(), editor.clone()),
                crate::workspace::saved_shortcut::ns_at(NOW),
                Vec::new(),
            );
        });
        assert_eq!(
            refused_by(&before, member(&key(0xA0), owner_root()), &project),
            WorkspaceRefusal::GovernanceWriter,
            "an editor publishes no checkpoint"
        );
        let root = changes_after_by(&before, (&editor, &editor_key), |doc| {
            doc.put(ROOT, "native_checkpoint_root_v1", "root").unwrap();
        });
        assert_eq!(
            refused_by(&before, member(&key(0x03), editor_root()), &root),
            WorkspaceRefusal::GovernanceWriter,
            "an editor writes no checkpoint root"
        );
    }

    phase a_change_is_refused_under_another_devices_actor;
    {
        let (founding, mut owner, (owner_key, owner_cert), (member_key, member_cert)) =
            founding_with_member();
        // A relayed change keeps its writer's signature; signing it again as the relayer is
        // refused.
        let written = project_change(&owner, (&member_cert, &member_key), &member_cert);
        let change = automerge::Change::try_from(written[0].as_slice()).unwrap();
        let received = relay(&mut owner, &founding, &member_key, written).unwrap();
        assert!(
            received
                .workspace_changes_since(&[])
                .iter()
                .any(|bytes| signature_bytes(bytes) == member_cert.device_public_key),
            "the change keeps the signature of the device that wrote it"
        );
        let again = crate::workspace::signature::sign_stored(&change, &owner_key).unwrap();
        let refused = relay(
            &mut owner,
            &founding,
            &owner_key,
            vec![again.raw_bytes().to_vec()],
        );
        assert_eq!(
            refused.err().map(|(reason, _)| reason),
            Some(neighbour_wire::RefusalReason::Forbidden),
            "a change signed again by its relayer is refused"
        );
        // A change the member signs under the owner's actor is refused.
        let written = project_change(&owner, (&member_cert, &member_key), &owner_cert);
        let refused = relay(&mut owner, &founding, &member_key, written);
        assert_eq!(
            refused.err().map(|(reason, _)| reason),
            Some(neighbour_wire::RefusalReason::Forbidden),
            "the owner's actor is not the member's to write under"
        );
        // An actor sharing a prefix with another's is not that device.
        let ground = key_sharing(&member_cert.device_public_key[..2]);
        let ground_cert = crate::fixture::cert(
            &owner_key,
            &ground,
            tilo_user_identity::DeviceCapabilities::member(),
        );
        let written = project_change(&owner, (&ground_cert, &ground), &member_cert);
        let refused = relay(&mut owner, &founding, &owner_key, written);
        assert_eq!(
            refused.err().map(|(reason, _)| reason),
            Some(neighbour_wire::RefusalReason::Forbidden),
            "an actor is the signing device's whole, never its first bytes"
        );
    }

    phase a_change_a_device_takes_in_as_its_own_still_answers_for_its_actor;
    {
        // Only the signature of a change this copy signed itself goes unchecked: one under
        // another device's actor is refused all the same.
        let (founding, mut owner, (_, owner_cert), (member_key, member_cert)) =
            founding_with_member();
        let written = project_change(&owner, (&member_cert, &member_key), &owner_cert);
        let mut receiver = caught_up(&mut owner, &founding);
        receiver.signed_here = written
            .iter()
            .map(|bytes| automerge::Change::try_from(bytes.as_slice()).unwrap().hash())
            .collect();
        let refused = receiver.receive_from(
            crate::TransportOrigin::ServerDelta(member_cert.device_public_key),
            neighbour_wire::NeighbourMsg::SyncResp {
                changes: written,
                workspace: crate::fixture::WORKSPACE.to_owned(),
            },
            crate::fixture::at(),
        );
        assert!(
            matches!(
                refused,
                Err(crate::AdmissionError::Rejected {
                    reason: neighbour_wire::RefusalReason::Forbidden,
                    ..
                })
            ),
            "the owner's actor is not the member's to write under: {refused:?}"
        );
    }

    phase a_change_whose_signature_does_not_match_it_is_refused;
    {
        let (founding, mut owner, (_, _), (member_key, member_cert)) = founding_with_member();
        let written = project_change(&owner, (&member_cert, &member_key), &member_cert);
        let mut tampered = automerge::Change::try_from(written[0].as_slice())
            .unwrap()
            .decode();
        let last = tampered.extra_bytes.len() - 1;
        tampered.extra_bytes[last] ^= 1;
        let tampered = automerge::Change::from(tampered);
        let refused = relay(
            &mut owner,
            &founding,
            &member_key,
            vec![tampered.raw_bytes().to_vec()],
        );
        assert_eq!(
            refused.err().map(|(reason, _)| reason),
            Some(neighbour_wire::RefusalReason::Unsigned),
            "a signature that is not over this change is refused"
        );
    }

    phase a_change_carrying_another_devices_operation_is_refused_on_every_route;
    {
        let (_, owner, (owner_key, owner_cert), (member_key, member_cert)) =
            founding_with_member();

        // The owner's own operation over a write, put into a change the member signs: the
        // operation is the owner's, the change the member's.
        let mut forged = owner.admitted_workspace().unwrap().clone();
        forged.set_actor(owner.workspace_actor_in(&member_cert.device_public_key, 0));
        forged.put(automerge::ROOT, "scratch", "carried").unwrap();
        let signed = SignedMembershipOp::signed_writing(
            owner.workspace_id(),
            &owner_cert,
            &owner_key,
            (heads(&ops(&forged, owner.workspace_id())), now_ns()),
            MembershipOpCommand::Project {
                changes: Vec::new(),
            },
            Some(pending_writes(&forged).unwrap()),
        )
        .unwrap();
        put_op(&mut forged, &signed).unwrap();
        crate::fixture::sign_pending(&mut forged, &member_key);
        let held = owner.workspace_heads().unwrap();
        let batch: Vec<Vec<u8>> = forged
            .get_changes(&held)
            .iter()
            .map(|change| change.raw_bytes().to_vec())
            .collect();
        let source = member_cert.device_public_key;

        for (route, origin) in [
            ("live", crate::TransportOrigin::ServerDelta(source)),
            ("replayed", crate::TransportOrigin::RetainedServerDelta(source)),
        ] {
            let mut receiver = owner.clone();
            let refused = receiver.receive_from(
                origin,
                neighbour_wire::NeighbourMsg::SyncResp {
                    changes: batch.clone(),
                    workspace: crate::fixture::WORKSPACE.to_owned(),
                },
                crate::fixture::at(),
            );
            assert!(
                matches!(
                    refused,
                    Err(crate::AdmissionError::Rejected {
                        reason: neighbour_wire::RefusalReason::Forbidden,
                        ..
                    })
                ),
                "a change carried by its signer for another device's operation is refused: {route}"
            );
        }

        // The workspace's first list: a copy that holds nothing takes the whole history in.
        let mut fresh = StatePeer::new(
            crate::fixture::WORKSPACE,
            member_cert.clone(),
            vec![owner_cert, member_cert],
            tilo_user_identity::RevocationList::new(),
            crate::fixture::at(),
        )
        .unwrap();
        let mut whole = owner.workspace_changes_since(&[]);
        whole.extend(batch);
        let refused = fresh.receive_from(
            crate::TransportOrigin::ServerDelta(source),
            neighbour_wire::NeighbourMsg::SyncResp {
                changes: whole,
                workspace: crate::fixture::WORKSPACE.to_owned(),
            },
            crate::fixture::at(),
        );
        assert!(
            matches!(
                refused,
                Err(crate::AdmissionError::Rejected {
                    reason: neighbour_wire::RefusalReason::Forbidden,
                    ..
                })
            ),
            "a first list refuses a change another device's operation rides in"
        );
    }

    phase another_devices_existing_row_is_neither_rewritten_nor_cleared;
    {
        // The owner's device keeps an entry in its own row of verdicts and of checks. The editor's
        // device rewrites that entry, and clears it: both are refused. The owner's next entry in
        // its own row is taken in.
        let held = hosted();
        let (owner_key, owner) = owner_device();
        let (editor_key, editor) = editor_device();
        for (slice, mine, theirs, refusal) in [
            (
                tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY,
                verdict(&owner_device()),
                verdict(&editor_device()),
                WorkspaceRefusal::RefusalWriter,
            ),
            (
                crate::CHECKPOINT_CHECKS_KEY,
                signed_check((&owner_key, &owner), [8; 32]),
                signed_check((&editor_key, &editor), [9; 32]),
                WorkspaceRefusal::CheckpointCheckWriter,
            ),
        ] {
            let own = row_edit(&held, (&owner, &owner_key), slice, &row_of(&owner), "mine", mine.clone());
            let before = admit(Some(&held), member(&key(0xA0), owner_root()), &owner_root(), &own)
                .expect("a device's own row is its own")
                .candidate;
            let rewritten =
                row_edit(&before, (&editor, &editor_key), slice, &row_of(&owner), "mine", theirs);
            assert_eq!(
                refused_by(&before, member(&key(0x02), editor_root()), &rewritten),
                refusal,
                "another device's entry in {slice} is not rewritten"
            );
            let cleared = changes_after_by(&before, (&editor, &editor_key), |doc| {
                let rows = doc.get(ROOT, slice).unwrap().unwrap().1;
                let entries = doc.get(&rows, row_of(&owner).as_str()).unwrap().unwrap().1;
                doc.delete(&entries, "mine").unwrap();
            });
            assert_eq!(
                refused_by(&before, member(&key(0x02), editor_root()), &cleared),
                refusal,
                "another device's entry in {slice} is not cleared"
            );
            let next = row_edit(&before, (&owner, &owner_key), slice, &row_of(&owner), "next", mine);
            assert!(
                taken_in(&before, member(&key(0xA0), owner_root()), &next),
                "the device's own row takes its next entry in {slice}"
            );
        }
    }

    phase no_change_but_a_base_moves_the_generation;
    {
        // The editor writes the generation a base writes, under the actor of the generation it
        // names and under its own. The owner's change in flight at the generation the workspace
        // holds is still taken in wherever the editor's change went.
        let before = hosted();
        let (editor_key, editor) = editor_device();
        let moving = |generation: u64| {
            let mut after = before.clone();
            after.set_actor(crate::workspace_device_actor_at(&editor.device_public_key, generation));
            let heads = after.get_heads();
            after
                .put(ROOT, crate::workspace::base::BASE_KEY, ScalarValue::Uint(5))
                .unwrap();
            crate::fixture::sign_pending(&mut after, &editor_key);
            after
                .get_changes(&heads)
                .into_iter()
                .map(|change| change.raw_bytes().to_vec())
                .collect::<Vec<_>>()
        };
        let in_flight = changes_after(&before, |doc| {
            doc.put(ROOT, "scratch", "the owner's").unwrap();
        });
        for generation in [5, 0] {
            let moved = admit(
                Some(&before),
                member(&key(0x02), editor_root()),
                &owner_root(),
                &moving(generation),
            );
            let copy = moved
                .as_ref()
                .map_or_else(|_| before.clone(), |admitted| admitted.candidate.clone());
            assert!(
                taken_in(&copy, member(&key(0xA0), owner_root()), &in_flight),
                "a change in flight at the held generation is taken in, the editor's written at \
                 generation {generation}"
            );
            assert!(moved.is_err(), "an editor moves no generation, written at {generation}");
        }
    }

    phase a_row_whose_certificate_no_root_signed_stands_for_no_one;
    {
        // A device of the editor's whose row holds a certificate the editor's root did not sign:
        // its change is refused, whoever carries it.
        let mut before = hosted();
        let root = ed25519_dalek::SigningKey::from_bytes(&[0x23; 32]);
        let device = ed25519_dalek::SigningKey::from_bytes(&[0x7c; 32]);
        let mut cert = crate::fixture::cert(&root, &device, DeviceCapabilities::member());
        assert_eq!(cert.user_public_key, editor_root());
        cert.signature[0] ^= 1;
        list_device(&mut before, &cert);
        let edit = changes_after_by(&before, (&cert, &device), |doc| {
            doc.put(ROOT, "scratch", "an unsigned certificate's").unwrap();
        });
        assert_eq!(
            refused_by(&before, member(&key(0xA0), owner_root()), &edit),
            WorkspaceRefusal::WriteForbidden,
            "a certificate no root signed names no one"
        );
    }

    phase coverage_and_an_operation_go_together;
    {
        // The owner's device keeps no workspace here: its coverage and an operation it signs, in
        // one batch, are taken in as each is alone.
        let before = hosted();
        let (owner_key, owner) = owner_device();
        let mut after = before.clone();
        after.set_actor(crate::workspace_device_actor_at(&owner.device_public_key, 0));
        let heads = after.get_heads();
        crate::coverage::put(&mut after, coverage(1)).unwrap();
        crate::fixture::sign_pending(&mut after, &owner_key);
        sign(
            &mut after,
            &owner_device(),
            vec![Change::AddMember {
                person: person_id(newcomer_root()),
                role: Role::Viewer,
            }],
        );
        crate::fixture::sign_pending(&mut after, &owner_key);
        let batch: Vec<Vec<u8>> = after
            .get_changes(&heads)
            .into_iter()
            .map(|change| change.raw_bytes().to_vec())
            .collect();
        let both = admit(Some(&before), member(&key(0xA0), owner_root()), &owner_root(), &batch);
        assert!(both.is_ok(), "coverage and an operation in one batch: {both:?}");
    }

    phase a_slice_map_is_never_made_again_over_its_rows;
    {
        // The owner's anchor and verdict are held. The editor makes either map again: refused.
        let held = hosted();
        let (owner_key, owner) = owner_device();
        let (editor_key, editor) = editor_device();
        let history = tilo_desktop_model::projection::WORKSPACE_EFFECT_HISTORY_KEY;
        let verdicts = tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY;
        let mut own = changes_after_by(&held, (&owner, &owner_key), |doc| {
            let rows = doc.get(ROOT, history).unwrap().unwrap().1;
            doc.put(&rows, row_of(&owner).as_str(), ScalarValue::Bytes(vec![7; 32]))
                .unwrap();
        });
        let mut anchored = held.clone();
        let anchor = own.iter().map(|bytes| automerge::Change::from_bytes(bytes.clone()).unwrap());
        tilo_automerge::ApplyIncoming::apply_incoming(&mut anchored, anchor).unwrap();
        own.extend(row_edit(
            &anchored,
            (&owner, &owner_key),
            verdicts,
            &row_of(&owner),
            "mine",
            verdict(&owner_device()),
        ));
        let before = admit(Some(&held), member(&key(0xA0), owner_root()), &owner_root(), &own)
            .expect("the owner's own anchor and verdict")
            .candidate;
        for slice in [history, verdicts] {
            let again = changes_after_by(&before, (&editor, &editor_key), |doc| {
                doc.put_object(ROOT, slice, automerge::ObjType::Map).unwrap();
            });
            assert!(
                admit(Some(&before), member(&key(0x02), editor_root()), &owner_root(), &again)
                    .is_err(),
                "{slice} made again over every device's rows is refused"
            );
        }
    }

    phase a_reader_relays_what_an_editor_wrote;
    {
        // The viewer's device carries the editor's change: it is the editor's, and taken in.
        let before = hosted();
        let edit = changes_after_by(&before, (&editor_device().1, &editor_device().0), |doc| {
            doc.put(ROOT, "scratch", "the editor's").unwrap();
        });
        let viewer = hex::encode(viewer_device().1.device_public_key);
        assert!(
            taken_in(&before, member(&viewer, viewer_root()), &edit),
            "an editor's change is the editor's, though a reader relays it"
        );
    }

    phase a_signer_holding_no_role_writes_only_its_own_way_in;
    {
        // The owner takes the viewer off the member list; the viewer's device row stays. What
        // that device writes, relayed by the editor, is refused.
        let mut before = hosted();
        before.set_actor(crate::workspace_device_actor_at(&owner_device().1.device_public_key, 0));
        sign(
            &mut before,
            &owner_device(),
            vec![Change::RemoveMember {
                person: person_id(viewer_root()),
            }],
        );
        crate::fixture::sign_pending(&mut before, &owner_device().0);
        let edit = changes_after_by(&before, (&viewer_device().1, &viewer_device().0), |doc| {
            doc.put(ROOT, "scratch", "no member's").unwrap();
        });
        assert_eq!(
            refused_by(&before, member(&key(0x02), editor_root()), &edit),
            WorkspaceRefusal::WriteForbidden,
            "a device whose person holds no role writes only its own way in"
        );
    }

    phase an_enrolling_batch_is_the_enrolling_devices_alone;
    {
        // The viewer's agent key records its own grant, signed by itself: taken in. The same
        // grant signed by the viewer's device and carried by the agent key: refused.
        let (agent_key, agent) = viewers_agent_key(9_000_000_000);
        let mut before = hosted();
        list_device(&mut before, &agent);
        let sender = hex::encode(agent.device_public_key);
        let grant = own_grant_of(&agent);
        let recorded = |signer: (&DeviceCert, &ed25519_dalek::SigningKey)| {
            let edit = changes_after_by(&before, signer, |doc| {
                let key = collab_types::workspace_grant::WORKSPACE_GRANTS_KEY;
                let grants = match doc.get(ROOT, key).unwrap() {
                    Some((_, grants)) => grants,
                    None => doc.put_object(ROOT, key, automerge::ObjType::Map).unwrap(),
                };
                doc.put(&grants, grant.id.as_str(), serde_json::to_string(&grant).unwrap())
                    .unwrap();
            });
            admit(
                Some(&before),
                Writer {
                    key: &sender,
                    access: SenderAccess::Enrolling,
                },
                &owner_root(),
                &edit,
            )
        };
        let own = recorded((&agent, &agent_key));
        assert!(own.is_ok(), "its own grant, signed by itself: {own:?}");
        assert_eq!(
            recorded((&viewer_device().1, &viewer_device().0)).unwrap_err(),
            WorkspaceRefusal::WriteForbidden,
            "a batch enrolling a device is that device's own"
        );
    }

    phase a_checkpoint_publisher_writes_by_its_role;
    {
        // The viewer's device keeps the workspace: what it writes beyond its address is judged by
        // its role, whoever carries it.
        let mut before = hosted();
        let (viewer_key, viewer) = viewer_device();
        keep_as_host(&mut before, (&viewer_key, &viewer));
        let edit = changes_after_by(&before, (&viewer, &viewer_key), |doc| {
            doc.put(ROOT, "scratch", "a reader's").unwrap();
        });
        assert_eq!(
            refused_by(&before, member(&key(0x02), editor_root()), &edit),
            WorkspaceRefusal::WriteForbidden,
            "a keeper who only reads writes what a reader writes"
        );
    }

    phase only_the_removal_clears_a_removed_devices_rows;
    {
        // The editor's device keeps a verdict and is marked removed; the verdict outlived the
        // removal. A later change of the owner's clears it: refused, as only the removal clears.
        let held = hosted();
        let (editor_key, editor) = editor_device();
        let own = row_edit(
            &held,
            (&editor, &editor_key),
            tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY,
            &row_of(&editor),
            "mine",
            verdict(&editor_device()),
        );
        let mut before = admit(Some(&held), member(&key(0xA0), owner_root()), &owner_root(), &own)
            .expect("the editor's own verdict")
            .candidate;
        before.set_actor(crate::workspace_device_actor_at(&owner_device().1.device_public_key, 0));
        let mut row = crate::workspace::signer_row(&before, &editor.device_public_key).unwrap();
        row.removed = true;
        let rows = before.get(ROOT, "peer_identities_v1").unwrap().unwrap().1;
        before
            .put(
                &rows,
                hex::encode(editor.device_public_key),
                ScalarValue::Bytes(row.encode().unwrap()),
            )
            .unwrap();
        crate::fixture::sign_pending(&mut before, &owner_device().0);
        let cleared = changes_after(&before, |doc| {
            let rows = doc
                .get(ROOT, tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY)
                .unwrap()
                .unwrap()
                .1;
            doc.delete(&rows, row_of(&editor).as_str()).unwrap();
        });
        assert_eq!(
            refused_by(&before, member(&key(0xA0), owner_root()), &cleared),
            WorkspaceRefusal::RefusalWriter,
            "a removed device's rows are cleared by its removal alone"
        );
    }
}

tilo_test_env::scenario! {
    fn a_copy_catches_up_only_with_the_changes_their_writers_made;

phase a_first_member_list_judges_each_devices_rows;
    {
        // A first copy: a verdict forged into the owner's row is refused, and two devices' own
        // receipts are each judged with the change that writes them.
        let listed = hosted();
        let forged = row_edit(
            &listed,
            (&editor_device().1, &editor_device().0),
            tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY,
            &row_of(&owner_device().1),
            "entry",
            vec![1],
        );
        let mut whole = all_changes(&listed);
        whole.extend(forged);
        let (_, editor) = editor_device();
        assert_eq!(
            admit_anchored(
                None,
                member(&key(0xB0), editor_root()),
                &owner_root(),
                &[editor.device_public_key],
                &whole,
            )
            .unwrap_err(),
            WorkspaceRefusal::RefusalWriter,
            "a first list judges the rows its changes write as any list does"
        );

        let mut both = hosted();
        both.set_actor(crate::workspace_device_actor_at(
            &owner_device().1.device_public_key,
            0,
        ));
        tilo_desktop_model::projection::project_effect_receipts(
            &mut both,
            &person_id(owner_root()),
            &[effect(
                21,
                &tilo_actions::MemberId::person(person_id(owner_root())).into(),
            )],
        )
        .unwrap();
        crate::fixture::sign_pending(&mut both, &owner_device().0);
        both.set_actor(crate::workspace_device_actor_at(
            &editor_device().1.device_public_key,
            0,
        ));
        tilo_desktop_model::projection::project_effect_receipts(
            &mut both,
            &person_id(editor_root()),
            &[effect(
                22,
                &tilo_actions::MemberId::person(person_id(editor_root())).into(),
            )],
        )
        .unwrap();
        crate::fixture::sign_pending(&mut both, &editor_device().0);
        let whole = all_changes(&both);
        assert!(
            admit_anchored(
                None,
                member(&key(0xB0), editor_root()),
                &owner_root(),
                &[owner_device().1.device_public_key],
                &whole,
            )
            .is_ok(),
            "a first copy judges each device's rows with its own change"
        );
    }

    phase forged_actor_numbers_do_not_mark_the_owners_real_change_as_held;
    {
        let (owner_key, owner_cert) = crate::fixture::device(1, 2);
        let (admin_key, admin_cert) = crate::fixture::device(1, 3);
        let mut owner = Founding::by(&(owner_key.clone(), owner_cert.clone()))
            .with([&admin_cert])
            .peer();
        owner.write_as_device(owner_cert.device_public_key);
        let mut maker = owner.clone();
        let lease = std::time::Duration::from_secs(600);

        // The other device takes a lease under the owner's actor at the owner's next number,
        // which the owner never wrote.
        let before = maker.workspace_heads().unwrap();
        maker
            .workspace_mut()
            .take_lease(
                &owner_cert,
                "forged",
                lease,
                crate::unranked(),
                crate::fixture::at(),
            )
            .unwrap()
            .expect("the lease is taken");
        let forged: Vec<Vec<u8>> = maker.workspace_changes_since(&before);
        assert_eq!(forged.len(), 1);
        let forged = automerge::Change::try_from(forged[0].as_slice()).unwrap();
        assert_eq!(forged.seq(), 2);
        owner
            .receive_from(
                crate::fixture::origin(&owner_key),
                neighbour_wire::NeighbourMsg::SyncResp {
                    changes: vec![forged.raw_bytes().to_vec()],
                    workspace: crate::fixture::WORKSPACE.to_owned(),
                },
                crate::fixture::at(),
            )
            .expect("a lease under the owner's own actor is taken in");

        // The owner's own lease, written at the number after the forged one and never sent.
        let before = owner.workspace_heads().unwrap();
        owner
            .workspace_mut()
            .take_lease(
                &owner_cert,
                "real",
                lease,
                crate::unranked(),
                crate::fixture::at(),
            )
            .unwrap()
            .expect("the lease is taken");
        let real: Vec<Vec<u8>> = owner.workspace_changes_since(&before);
        assert_eq!(real.len(), 1);
        let real_change = automerge::Change::try_from(real[0].as_slice()).unwrap();
        assert_eq!(
            real_change.seq(),
            3,
            "the owner's lease is the next number after the forged one"
        );

        // The other device compacts the history it holds, up to the forged lease.
        assert!(
            maker
                .compact_workspace(&admin_cert, &admin_key, crate::fixture::at())
                .unwrap()
        );

        // The owner adopts the base: its own lease is past the numbers the base covers for its
        // actor, so the base does not hold it, and adoption writes it again on the base.
        let neighbour_wire::NeighbourMsg::SyncResp { changes, workspace } =
            maker.workspace_message()
        else {
            panic!("the maker answers with its workspace")
        };
        owner
            .receive_from(
                crate::fixture::origin(&admin_key),
                neighbour_wire::NeighbourMsg::SyncResp { changes, workspace },
                crate::fixture::at(),
            )
            .expect("the base is taken in");
        assert!(
            owner
                .workspace()
                .lease("real", crate::fixture::at())
                .claims
                .iter()
                .any(|claim| claim.device == owner_cert.device_public_key),
            "a device's own lease written before the base reached it survives adoption"
        );
        assert_eq!(
            owner.base_coverage(&owner_cert.device_public_key, &real_change),
            crate::BaseCoverage::NotCovered,
            "a base that names the number with another change does not hold the owner's"
        );
    }

    phase a_member_carries_its_own_change_onto_a_base_and_never_anothers;
    {
        let (owner_key, owner_cert) = crate::fixture::device(1, 2);
        let founding = Founding::by(&(owner_key.clone(), owner_cert.clone()));
        let mut owner = founding.peer();
        let (member_key, member_cert, _) =
            add_member_with(&mut owner, &owner_key, crate::fixture::at(), 2, 4);
        // The member writes a change on the history the base replaces.
        let mut member = caught_up(&mut owner, &founding);
        member.write_as_device(member_cert.device_public_key);
        member
            .hold_device_signer(std::sync::Arc::new(member_key.clone()))
            .unwrap();
        member
            .workspace_mut()
            .report_copy(&member_cert, &crate::HeldCopy::default(), crate::fixture::at())
            .unwrap();
        // A base the owner makes without it.
        assert!(
            owner
                .compact_workspace(&owner_cert, &owner_key, crate::fixture::at())
                .unwrap()
        );
        member
            .receive_from(
                crate::TransportOrigin::ServerDelta(owner_key.verifying_key().to_bytes()),
                neighbour_wire::NeighbourMsg::SyncResp {
                    changes: owner.workspace_changes_since(&[]),
                    workspace: crate::fixture::WORKSPACE.to_owned(),
                },
                crate::fixture::at(),
            )
            .unwrap();
        let adopted = member.workspace_changes_since(&[]);
        let mine: Vec<automerge::Change> = adopted
            .iter()
            .map(|bytes| automerge::Change::try_from(bytes.as_slice()).unwrap())
            .filter(|change| {
                crate::workspace::signature::signer_of(change)
                    == Some(member_key.verifying_key().to_bytes())
            })
            .collect();
        assert_eq!(
            mine.len(),
            1,
            "the member signs its own carried change once, and no other device's"
        );
        assert_eq!(
            *mine[0].actor_id(),
            crate::workspace_device_actor_at(&member_cert.device_public_key, 1),
            "carried as the member's own change of the base's generation"
        );
    }

    phase a_newcomers_first_copy_holds_what_a_signer_wrote_before_its_end;
    {
        // The owner's agent writes while its grant holds, then the owner ends the grant. A
        // newcomer's first copy of that history is taken in, as it was before the end.
        let agent = owners_agent_key();
        let base = held_with_agent(&agent.1);
        let edit = changes_after_by(&base, (&agent.1, &agent.0), |doc| {
            doc.put(ROOT, "scratch", "written while the grant held").unwrap();
        });
        let held = admit(Some(&base), member(&key(0xA0), owner_root()), &owner_root(), &edit)
            .expect("taken in while the grant holds")
            .candidate;
        let anchors = [owner_device().1.device_public_key];
        let first = |doc: &AutoCommit| {
            admit_anchored(
                None,
                member(&key(0xA0), owner_root()),
                &owner_root(),
                &anchors,
                &all_changes(doc),
            )
        };
        assert!(first(&held).is_ok(), "a first copy before the end");
        let ended = first(&ended_grant(held, &agent.1));
        assert!(ended.is_ok(), "a first copy after the agent's grant ended: {ended:?}");
    }

    phase a_copy_holding_an_end_catches_up_with_what_was_written_before_it;
    {
        // Copy A takes the agent's change while its grant holds, then the owner's end of it and a
        // later change of the owner's. Copy B took the end first: it catches up with A.
        let agent = owners_agent_key();
        let base = held_with_agent(&agent.1);
        let edit = changes_after_by(&base, (&agent.1, &agent.0), |doc| {
            doc.put(ROOT, "scratch", "written while the grant held").unwrap();
        });
        let mut a = admit(Some(&base), member(&key(0xA0), owner_root()), &owner_root(), &edit)
            .expect("taken in while the grant holds")
            .candidate;
        let ended = ended_grant(base.clone(), &agent.1);
        tilo_automerge::ApplyIncoming::apply_incoming(&mut a, changes_of(&ended, &base)).unwrap();
        let later = changes_after(&a, |doc| {
            doc.put(ROOT, "later", "the owner's").unwrap();
        });
        let later = later.iter().map(|bytes| automerge::Change::from_bytes(bytes.clone()).unwrap());
        tilo_automerge::ApplyIncoming::apply_incoming(&mut a, later).unwrap();
        let caught = admit(
            Some(&ended),
            member(&key(0xA0), owner_root()),
            &owner_root(),
            &a.get_changes(&ended.clone().get_heads())
                .into_iter()
                .map(|change| change.raw_bytes().to_vec())
                .collect::<Vec<_>>(),
        );
        assert!(caught.is_ok(), "B catches up with A: {caught:?}");
    }

    phase a_copy_holding_a_demotion_catches_up_with_what_was_written_before_it;
    {
        // The editor writes; the owner makes the editor a viewer on another copy, which then
        // catches up with the editor's change and a later change of the owner's.
        let base = hosted();
        let edit = changes_after_by(&base, (&editor_device().1, &editor_device().0), |doc| {
            doc.put(ROOT, "scratch", "written as an editor").unwrap();
        });
        let mut a = admit(Some(&base), member(&key(0xA0), owner_root()), &owner_root(), &edit)
            .expect("taken in while an editor")
            .candidate;
        let mut demoted = base.clone();
        demoted.set_actor(crate::workspace_device_actor_at(&owner_device().1.device_public_key, 0));
        sign(
            &mut demoted,
            &owner_device(),
            vec![Change::SetRole {
                person: person_id(editor_root()),
                role: Role::Viewer,
            }],
        );
        crate::fixture::sign_pending(&mut demoted, &owner_device().0);
        tilo_automerge::ApplyIncoming::apply_incoming(&mut a, changes_of(&demoted, &base)).unwrap();
        let later = changes_after(&a, |doc| {
            doc.put(ROOT, "later", "the owner's").unwrap();
        });
        let later = later.iter().map(|bytes| automerge::Change::from_bytes(bytes.clone()).unwrap());
        tilo_automerge::ApplyIncoming::apply_incoming(&mut a, later).unwrap();
        let caught = admit(
            Some(&demoted),
            member(&key(0xA0), owner_root()),
            &owner_root(),
            &a.get_changes(&demoted.clone().get_heads())
                .into_iter()
                .map(|change| change.raw_bytes().to_vec())
                .collect::<Vec<_>>(),
        );
        assert!(caught.is_ok(), "the demoted copy catches up: {caught:?}");
    }

    phase an_administrators_device_carries_a_copy_up_to_what_others_wrote;
    {
        // The editor writes; the owner makes the editor a viewer and writes again. A copy holding
        // the demotion takes both changes in from an administrator's device, which wrote neither:
        // each is judged as its own signer's, never as the carrier's.
        let base = with_administrator();
        let edit = changes_after_by(&base, (&editor_device().1, &editor_device().0), |doc| {
            doc.put(ROOT, "scratch", "written as an editor").unwrap();
        });
        let carrier = key(0xC0);
        let admin = || member(&carrier, admin_root());
        let mut a = admit(Some(&base), admin(), &owner_root(), &edit)
            .expect("an administrator carries the editor's change")
            .candidate;
        let mut demoted = base.clone();
        demoted.set_actor(crate::workspace_device_actor_at(&owner_device().1.device_public_key, 0));
        sign(
            &mut demoted,
            &owner_device(),
            vec![Change::SetRole {
                person: person_id(editor_root()),
                role: Role::Viewer,
            }],
        );
        crate::fixture::sign_pending(&mut demoted, &owner_device().0);
        tilo_automerge::ApplyIncoming::apply_incoming(&mut a, changes_of(&demoted, &base)).unwrap();
        let later = changes_after(&a, |doc| {
            doc.put(ROOT, "later", "the owner's").unwrap();
        });
        let later = later.iter().map(|bytes| automerge::Change::from_bytes(bytes.clone()).unwrap());
        tilo_automerge::ApplyIncoming::apply_incoming(&mut a, later).unwrap();
        let caught = admit(
            Some(&demoted),
            admin(),
            &owner_root(),
            &a.get_changes(&demoted.clone().get_heads())
                .into_iter()
                .map(|change| change.raw_bytes().to_vec())
                .collect::<Vec<_>>(),
        );
        assert!(caught.is_ok(), "the administrator catches the copy up: {caught:?}");

        // What the editor writes once a viewer is refused whoever carries it: the carrier's role
        // lends the signer nothing.
        let after = changes_after_by(&demoted, (&editor_device().1, &editor_device().0), |doc| {
            doc.put(ROOT, "scratch", "written as a viewer").unwrap();
        });
        assert!(
            !taken_in(&demoted, admin(), &after),
            "a viewer's write is refused when an administrator carries it"
        );
    }

    phase a_removed_devices_change_its_removal_had_not_seen_is_refused;
    {
        // The member writes on the history before its removal; the owner, never having seen it,
        // removes the member's device. The removed device, and then the owner, relay the change to
        // a copy holding the removal.
        let (founding, mut owner, (owner_key, owner_cert), (member_key, member_cert)) =
            founding_with_member();
        let unseen = project_change(&owner, (&member_cert, &member_key), &member_cert);
        assert!(
            owner
                .governance_mut()
                .forget_device(member_cert.device_public_key, &owner_key, crate::fixture::at())
                .unwrap()
        );
        assert!(
            crate::workspace::signer_row(
                owner.admitted_workspace().unwrap(),
                &member_cert.device_public_key
            )
            .is_some_and(|row| row.removed),
            "the member's device is marked removed"
        );
        // The removed device is no member to take anything from; the owner's relay is refused for
        // the change's own signer.
        for (carrier, why) in [
            (&member_key, "absent from the member list"),
            (&owner_key, "removed"),
        ] {
            let mut receiver = caught_up(&mut owner, &founding);
            let message = neighbour_wire::NeighbourMsg::SyncResp {
                changes: unseen.clone(),
                workspace: crate::fixture::WORKSPACE.to_owned(),
            };
            let refused = receiver
                .receive_from(crate::fixture::origin(carrier), message.clone(), crate::fixture::at())
                .expect_err("a removed device's change its removal had not seen is refused");
            assert_eq!(refused.reason(), neighbour_wire::RefusalReason::Forbidden);
            assert!(refused.to_string().contains(why), "the refusal says why: {refused}");
            // The receiver files its verdict where the removed device's person reads why.
            assert!(
                receiver
                    .workspace_mut()
                    .refuse_write(&owner_cert, &message, &refused, &owner_key, crate::fixture::at())
                    .unwrap()
            );
            let filed = receiver.workspace().write_refusals();
            assert!(
                filed.iter().any(|verdict| verdict.author == member_cert.device_public_key
                    && verdict.reason == neighbour_wire::RefusalReason::Forbidden
                    && verdict.changes
                        == [automerge::Change::try_from(unseen[0].as_slice()).unwrap().hash().0]),
                "the refusal is in the feed: {filed:?}"
            );
        }
    }

    phase what_a_removed_device_wrote_before_its_removal_is_history;
    {
        // The owner takes the member's change in, then removes the member's device: a newcomer's
        // first copy holds the change.
        let (founding, mut owner, (owner_key, _), (member_key, member_cert)) =
            founding_with_member();
        let seen = project_change(&owner, (&member_cert, &member_key), &member_cert);
        let hash = automerge::Change::try_from(seen[0].as_slice()).unwrap().hash();
        owner
            .receive_from(
                crate::fixture::origin(&member_key),
                neighbour_wire::NeighbourMsg::SyncResp {
                    changes: seen,
                    workspace: crate::fixture::WORKSPACE.to_owned(),
                },
                crate::fixture::at(),
            )
            .expect("the owner takes the member's change in");
        assert!(
            owner
                .governance_mut()
                .forget_device(member_cert.device_public_key, &owner_key, crate::fixture::at())
                .unwrap()
        );
        let fresh = caught_up(&mut owner, &founding);
        assert!(
            fresh
                .workspace_changes_since(&[])
                .iter()
                .any(|bytes| automerge::Change::try_from(bytes.as_slice()).unwrap().hash() == hash),
            "the removal had seen it: it is the device's history"
        );
    }
}

#[test]
fn a_grant_is_recorded_only_by_the_device_that_signs_it() {
    // A grant-only batch writes no operation, and its grant is still only its signer's: a
    // change it signs with no key is refused before the grant is read.
    let mut before = hosted();
    let expires_ns = 9_000_000_000;
    let (_, agent) = viewers_agent_key(expires_ns);
    list_device(&mut before, &agent);
    let sender = hex::encode(agent.device_public_key);
    let edit = unsigned_granting(&before, &agent, &own_grant_of(&agent));
    assert!(
        matches!(
            admit(
                Some(&before),
                Writer {
                    key: &sender,
                    access: SenderAccess::Enrolling,
                },
                &owner_root(),
                &edit,
            ),
            Err(WorkspaceRefusal::ChangeSignature(_))
        ),
        "a grant's record is its signer's, though it writes no operation"
    );
}

#[test]
fn a_batch_of_two_signers_rows_is_each_signers_own() {
    // The owner's and the editor's receipts relayed together: each device's row is judged
    // against its own changes, not the batch's whole.
    let before = hosted();
    let mut batch = changes_after(&before, |doc| {
        tilo_desktop_model::projection::project_effect_receipts(
            doc,
            &person_id(owner_root()),
            &[effect(
                11,
                &tilo_actions::MemberId::person(person_id(owner_root())).into(),
            )],
        )
        .unwrap();
    });
    batch.extend(changes_after_by(
        &before,
        (&editor_device().1, &editor_device().0),
        |doc| {
            tilo_desktop_model::projection::project_effect_receipts(
                doc,
                &person_id(editor_root()),
                &[effect(
                    12,
                    &tilo_actions::MemberId::person(person_id(editor_root())).into(),
                )],
            )
            .unwrap();
        },
    ));
    assert!(
        admit(
            Some(&before),
            member(&key(0xA0), owner_root()),
            &owner_root(),
            &batch,
        )
        .is_ok(),
        "each device's row in one batch is its own"
    );
}

#[test]
fn a_member_list_write_a_batch_releases_from_waiting_is_judged_with_the_batch() {
    // The editor's second change seizes the workspace with no operation; it arrives first and
    // waits for the change it stands on, which a later batch brings.
    let before = hosted();
    let (editor_key, editor) = editor_device();
    let receipt = |doc: &mut AutoCommit| {
        tilo_desktop_model::projection::project_effect_receipts(
            doc,
            &person_id(editor_root()),
            &[effect(
                21,
                &tilo_actions::MemberId::person(person_id(editor_root())).into(),
            )],
        )
        .unwrap();
    };
    let first = changes_after_by(&before, (&editor, &editor_key), receipt);
    let mut on_first = before.clone();
    tilo_automerge::ApplyIncoming::apply_incoming(
        &mut on_first,
        first
            .iter()
            .map(|bytes| automerge::Change::from_bytes(bytes.clone()).unwrap()),
    )
    .unwrap();
    let seize = changes_after_by(&on_first, (&editor, &editor_key), |doc| {
        take_ownership(doc, editor_root());
    });
    let sender = key(0x02);
    let as_editor = member(&sender, editor_root());
    let waiting = admit(Some(&before), as_editor, &owner_root(), &seize)
        .expect("a change whose past has not arrived waits")
        .candidate;
    assert_eq!(
        admit(Some(&waiting), as_editor, &owner_root(), &first).unwrap_err(),
        WorkspaceRefusal::GovernanceWriter,
        "the governance write the batch releases is the batch's to answer for"
    );
}

/// `changes` carried into `peer` by `carrier`'s device: whether taken in, or why not.
fn sent(
    peer: &mut StatePeer,
    carrier: &ed25519_dalek::SigningKey,
    changes: Vec<Vec<u8>>,
) -> Result<(), String> {
    peer.receive_from(
        crate::fixture::origin(carrier),
        neighbour_wire::NeighbourMsg::SyncResp {
            changes,
            workspace: crate::fixture::WORKSPACE.to_owned(),
        },
        crate::fixture::at(),
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

/// Whether `peer` holds the change `bytes` is.
fn holds_change(peer: &StatePeer, bytes: &[u8]) -> bool {
    let hash = automerge::Change::try_from(bytes).unwrap().hash();
    peer.workspace_changes_since(&[])
        .iter()
        .any(|held| automerge::Change::try_from(held.as_slice()).unwrap().hash() == hash)
}

/// The operation `changes` add to what `peer` holds.
fn added_op(peer: &StatePeer, changes: &[Vec<u8>]) -> SignedMembershipOp {
    let held = ops(peer.admitted_workspace().unwrap(), peer.workspace_id());
    let mut with = peer.admitted_workspace().unwrap().clone();
    tilo_automerge::ApplyIncoming::apply_incoming(
        &mut with,
        changes
            .iter()
            .map(|bytes| automerge::Change::from_bytes(bytes.clone()).unwrap()),
    )
    .unwrap();
    ops(&with, peer.workspace_id())
        .into_iter()
        .find(|(id, _)| !held.contains_key(id))
        .map(|(_, op)| std::sync::Arc::unwrap_or_clone(op))
        .unwrap()
}

#[test]
fn a_removal_and_a_change_it_had_not_seen_decide_alike_in_one_batch_or_two() {
    let (founding, mut owner, (owner_key, _), (member_key, member_cert)) = founding_with_member();
    let unseen = project_change(&owner, (&member_cert, &member_key), &member_cert);
    let mut x = caught_up(&mut owner, &founding);
    let heads = x.workspace_heads().unwrap();
    assert!(
        owner
            .governance_mut()
            .forget_device(
                member_cert.device_public_key,
                &owner_key,
                crate::fixture::at()
            )
            .unwrap()
    );
    let removal = owner.workspace_changes_since(&heads);
    let mut y = x.clone();
    // X is sent the removal and the change it had not seen together; Y the removal, then the
    // change.
    let mut both = removal.clone();
    both.extend(unseen.clone());
    let together = sent(&mut x, &owner_key, both);
    assert!(
        together.as_ref().is_err_and(|why| why.contains("removed")),
        "a change its removal had not seen is refused beside the removal: {together:?}"
    );
    sent(&mut x, &owner_key, removal.clone()).expect("the removal alone is taken in");
    sent(&mut y, &owner_key, removal).expect("the removal is taken in");
    let after = sent(&mut y, &owner_key, unseen.clone());
    assert!(after.is_err_and(|why| why.contains("removed")));
    assert!(!holds_change(&x, &unseen[0]) && !holds_change(&y, &unseen[0]));
    assert_eq!(
        x.workspace_heads().unwrap(),
        y.workspace_heads().unwrap(),
        "both copies hold one history"
    );
}

tilo_test_env::scenario! {
    fn a_removal_that_takes_a_row_out_is_a_removal_still;

    phase a_forgotten_devices_operation_its_removal_had_not_seen_is_refused;
    {
        // The owner's second device holds a bare row, which forgetting it takes out.
        let (mut peer, a_key, b_key, b_cert, now) = crate::fixture::seeded();
        let unseen = project_change(&peer, (&b_cert, &b_key), &b_cert);
        assert!(
            peer.governance_mut()
                .forget_device(b_cert.device_public_key, &a_key, now)
                .unwrap()
        );
        let refused = sent(&mut peer, &a_key, unseen);
        assert!(
            refused.as_ref().is_err_and(|why| why.contains("removed")),
            "{refused:?}"
        );
    }

    phase a_left_persons_operation_their_leaving_had_not_seen_is_taken_by_a_member;
    {
        // The member lists a second device of theirs, which writes while the first one leaves:
        // leaving takes both devices' rows out, so the relayed change's author is a device the
        // workspace no longer lists. An unlisted device's operation is judged by the certificate
        // its operation names, so a member relaying it is taken in, as a removal's is refused.
        let (_, mut owner, (owner_key, _), (member_key, member_cert)) = founding_with_member();
        let (second_key, second_cert) = crate::fixture::device(2, 5);
        let row = crate::own_admission::further_device_row(
            owner.workspace_id(),
            &[postcard::to_stdvec(&owner.workspace_message()).unwrap()],
            &second_cert,
            &second_key,
            crate::fixture::at(),
        )
        .unwrap();
        assert!(
            owner
                .admit_own(&second_cert, row, crate::fixture::at())
                .unwrap()
        );
        let unseen = project_change(&owner, (&second_cert, &second_key), &second_cert);
        let heads = owner.workspace_heads().unwrap();
        let mut leaving = owner.clone();
        assert!(
            leaving
                .governance_mut()
                .remove_member(member_cert.user_public_key, &member_key, crate::fixture::at())
                .unwrap(),
            "the member leaves"
        );
        let leave = leaving.workspace_changes_since(&heads);
        sent(&mut owner, &member_key, leave).expect("the owner takes the leave in");
        // Relayed by a member, not by the device that left.
        let taken = sent(&mut owner, &owner_key, unseen.clone());
        assert!(taken.is_ok(), "{taken:?}");
        assert!(
            holds_change(&owner, &unseen[0]),
            "the leaver's earlier operation lands"
        );
    }

    phase replay_counts_a_forgotten_devices_operation_only_where_its_removal_had_seen_it;
    {
        let (mut peer, a_key, b_key, b_cert, now) = crate::fixture::seeded();
        // One operation the removal had seen, taken in first, and one it had not, which a copy
        // took in before the removal reached it.
        let added = |person: u8| {
            let change = Change::AddMember {
                person: hex::encode([person; 32]),
                role: Role::Viewer,
            };
            (vec![change], crate::fixture::ns(now))
        };
        let seen = projecting(&peer, (&b_cert, &b_key), &b_cert, added(0x71));
        let seen_op = added_op(&peer, &seen);
        // Each is judged on the membership before either was written.
        let policy = crate::members::replay_declared(peer.admitted_workspace().unwrap());
        sent(&mut peer, &b_key, seen).expect("the device's operation is taken in");
        let mut copy = peer.clone();
        let unseen = projecting(&peer, (&b_cert, &b_key), &b_cert, added(0x72));
        let unseen_op = added_op(&peer, &unseen);
        sent(&mut copy, &b_key, unseen).expect("taken in before the removal reached the copy");
        let heads = peer.workspace_heads().unwrap();
        assert!(
            peer.governance_mut()
                .forget_device(b_cert.device_public_key, &a_key, now)
                .unwrap()
        );
        sent(&mut copy, &a_key, peer.workspace_changes_since(&heads))
            .expect("the removal is taken in");
        let doc = copy.admitted_workspace().unwrap();
        assert_eq!(crate::members::refused(doc, &policy, &seen_op), None);
        assert!(
            crate::members::refused(doc, &policy, &unseen_op).is_some(),
            "an operation the removal had not seen moves nothing"
        );
    }
}
