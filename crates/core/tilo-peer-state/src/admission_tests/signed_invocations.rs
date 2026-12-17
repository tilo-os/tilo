//! A change a host made for a caller on another device carries the invocation
//! that caller signed, and every device that takes the change in checks it.
use super::*;
use automerge::transaction::CommitOptions;
use tilo_actions::remote::{InvokeArgument, InvokeRequest, RemoteActionTarget, SignedCall};
use tilo_actions::{
    Acting, ActionAddress, ActionContext, Did, EditOp, FieldEdit, InvocationId, PathStep,
};
use tilo_server_protocol::invocation::sign_invocation_now;
use tilo_user_identity::{
    DeviceCapabilities, RevocationEntry, RevocationList, RevocationReason, sign_revocation_entry,
};

use crate::fixture::labelled_with;
const WORKSPACE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const APP: &str = "test.app";
const RECORD: &str = "tab:1";
const KIND: &str = "test";
/// The app that keeps the workspace's record of its agents, which its host writes for the
/// person who asks.
const AGENTS_APP: &str = tilo_actions::remote::WORKSPACE_AGENTS_APP;

/// The workspace's record of its agents: its (app, record).
fn agents() -> (&'static str, String) {
    (
        AGENTS_APP,
        collab_types::workspace_document_id(tilo_actions::remote::WORKSPACE_AGENTS_KIND),
    )
}

use crate::fixture::ns as now_ns;

/// The fixture's workspace, its devices' keys and certificates, and its clock:
/// the copy returned is device `a`'s.
type Seeded = (
    StatePeer,
    SigningKey,
    DeviceCert,
    SigningKey,
    DeviceCert,
    SystemTime,
);

fn seeded_with(revocations: RevocationList) -> Seeded {
    seeded_holding(revocations, false)
}

/// [`seeded_with`], the workspace's record of its agents seeded beside the record when
/// `with_agents`.
fn seeded_holding(revocations: RevocationList, with_agents: bool) -> Seeded {
    seeded_records(revocations, with_agents, &[])
}

/// [`seeded_holding`], with the records `empty` of the app kept as well, empty yet.
fn seeded_records(revocations: RevocationList, with_agents: bool, empty: &[&str]) -> Seeded {
    let (a, ac, b, bc, now) = fixtures();
    let mut peer = StatePeer::new(
        WORKSPACE,
        ac.clone(),
        vec![ac.clone(), bc.clone()],
        revocations,
        now,
    )
    .unwrap();
    let mut doc = AutoCommit::new();
    doc.put(ROOT, "value", "seed").unwrap();
    doc.commit_edit("fixture", "value", &ac.user_public_key);
    peer.install_seed(
        SeedState {
            workspace_changes: seed_workspace(WORKSPACE, (&ac, &a), &[ac.clone(), bc.clone()])
                .unwrap(),
            documents: [
                Some(SeedDocument {
                    app_id: APP.into(),
                    document_id: RECORD.into(),
                    kind: KIND.into(),
                    bytes: doc.save(),
                }),
                with_agents.then(|| SeedDocument {
                    app_id: AGENTS_APP.into(),
                    document_id: agents().1,
                    kind: tilo_actions::remote::WORKSPACE_AGENTS_KIND.into(),
                    bytes: doc.save(),
                }),
            ]
            .into_iter()
            .flatten()
            .chain(empty.iter().map(|record| SeedDocument {
                app_id: APP.into(),
                document_id: (*record).into(),
                kind: KIND.into(),
                bytes: AutoCommit::new().save(),
            }))
            .collect(),
        },
        std::sync::Arc::new(a.clone()),
        now,
    )
    .unwrap();
    (peer, a, ac, b, bc, now)
}

/// The invoker a change names for the caller whose device is `cert`: the
/// caller's person, on the device that asked.
fn caller_invoker(cert: &DeviceCert) -> tilo_actions::ActionInvoker {
    tilo_actions::ActionInvoker::person(hex::encode(cert.user_public_key)).from_device(Some(
        tilo_actions::InvokerDevice::certified(cert.device_public_key, "the caller's device"),
    ))
}

/// The history entry a host stamps on what it ran for `invoker`, as `cert`'s
/// device signed it.
fn caller_context(
    invoker: tilo_actions::ActionInvoker,
    cert: &DeviceCert,
    key: &SigningKey,
    now: SystemTime,
) -> ActionContext {
    called_in(APP, invoker, cert, key, now)
}

/// [`caller_context`] for a call the caller made to the app `provider`.
fn called_in(
    provider: &str,
    invoker: tilo_actions::ActionInvoker,
    cert: &DeviceCert,
    key: &SigningKey,
    now: SystemTime,
) -> ActionContext {
    let invocation = InvocationId::new();
    let mut request = InvokeRequest {
        asks: false,
        invocation,
        target: RemoteActionTarget {
            provider: provider.into(),
            address: ActionAddress::new(RECORD, "field-edit"),
        },
        argument: InvokeArgument::Text("from the caller".into()),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    request.signed = Some(Box::new(
        sign_invocation_now(WORKSPACE, &request, cert, key, now_ns(now)).unwrap(),
    ));
    ActionContext {
        what: Some(Did::Edit(FieldEdit {
            ty: KIND.into(),
            field: "value".into(),
            path: vec![PathStep::Field("value".into())],
            op: EditOp::Set,
            old: None,
            new: None,
            args: std::collections::BTreeMap::new(),
        })),
        invoker: Some(invoker),
        source_invocation: Some(invocation),
        signed: SignedCall::of(&request).map(Box::new),
        ..ActionContext::for_resource(RECORD, KIND, "Test")
    }
}

/// The step `verb` a host takes in the workspace's record of its agents for the
/// `workspace/agents#create` that `cert`'s person signed on their device: the history entry it
/// writes there.
fn agents_step(cert: &DeviceCert, key: &SigningKey, verb: &str, now: SystemTime) -> ActionContext {
    let kind = tilo_actions::remote::WORKSPACE_AGENTS_KIND;
    let invocation = InvocationId::new();
    let mut request = InvokeRequest {
        asks: false,
        invocation,
        target: RemoteActionTarget::workspace_governance(
            WORKSPACE,
            tilo_actions::remote::WORKSPACE_AGENT_CREATE,
        ),
        argument: InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    request.signed = Some(Box::new(
        sign_invocation_now(WORKSPACE, &request, cert, key, now_ns(now)).unwrap(),
    ));
    ActionContext {
        what: Some(Did::Verb(tilo_actions::VerbCall::new(
            tilo_actions::ActionKey::new(AGENTS_APP, kind, verb),
            [],
        ))),
        invoker: Some(caller_invoker(cert)),
        source_invocation: Some(invocation),
        signed: SignedCall::of(&request).map(Box::new),
        ..ActionContext::for_resource(agents().1, kind, "Agents")
    }
}

/// The write of `context` to the workspace's record of its agents by `signer`'s device, as a
/// peer sends it.
fn agents_written(
    copy: &StatePeer,
    signer: &SigningKey,
    context: &ActionContext,
    now: SystemTime,
) -> NeighbourMsg {
    let message = context.entry_in(&automerge::AutoCommit::new()).unwrap();
    let (app, record) = agents();
    let mut envelope = unsigned_commit_at(copy, (app, &record), signer, &message, "made", now);
    collab_types::sign_op(&mut envelope, signer).unwrap();
    document_message_at((app, &record), envelope)
}

/// [`agents_written`], as a resource store writes it: the history entry kept in the change's
/// stamp.
fn agents_stamped(
    copy: &StatePeer,
    signer: &SigningKey,
    context: &ActionContext,
    now: SystemTime,
) -> NeighbourMsg {
    let stamp =
        collab_types::Stamp::of_message(&context.entry_in(&automerge::AutoCommit::new()).unwrap())
            .unwrap();
    let (app, record) = agents();
    let mut envelope = unsigned_commit_at(
        copy,
        (app, &record),
        signer,
        &stamp.message(),
        "stamped",
        now,
    );
    collab_types::sign_op(&mut envelope, signer).unwrap();
    document_message_at((app, &record), envelope)
}

/// One write of the changes `messages` to the workspace's record of its agents by `signer`'s
/// device, in order, as a resource store writes several changes of one call there. Signed
/// without the producer's own check that each change names its call when not `checked`: a
/// misbehaving device sends such a write.
fn agents_stamped_together(
    copy: &StatePeer,
    signer: &SigningKey,
    (messages, checked): (&[String], bool),
    now: SystemTime,
) -> NeighbourMsg {
    let (app, record) = agents();
    let mut doc = AutoCommit::load(&copy.document(app, &record).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        signer.verifying_key().to_bytes().to_vec(),
    ));
    let heads = doc.get_heads();
    for (at, message) in messages.iter().enumerate() {
        doc.put(ROOT, "value", format!("stamped {at}")).unwrap();
        doc.commit_with(CommitOptions::default().with_message(message.as_str()));
    }
    let author = collab_types::Ed25519PublicKey::from_bytes(signer.verifying_key().to_bytes());
    let mut envelope = collab_types::SignedOp::new_unsigned(
        collab_types::DocumentMutation::Incremental(doc.save_after(&heads))
            .encode()
            .unwrap(),
        collab_types::document_artifact_id(app, WORKSPACE, &record),
        author,
        collab_types::document_attestation_id(app, WORKSPACE, &record),
        collab_types::OpKind::Change,
        now,
        1,
    );
    if checked {
        collab_types::sign_op(&mut envelope, signer).unwrap();
    } else {
        let bytes = envelope.signing_bytes().unwrap();
        let signature = collab_types::signer::sign_now(signer, bytes).unwrap();
        envelope.signature = collab_types::Signature(signature);
    }
    document_message_at((app, &record), envelope)
}

/// The write of `context` by `signer`'s device, as a peer sends it.
fn written(
    copy: &StatePeer,
    signer: &SigningKey,
    context: &ActionContext,
    value: &str,
    now: SystemTime,
) -> NeighbourMsg {
    committed(
        copy,
        signer,
        &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
        value,
        now,
    )
}

/// The write of the change `message` by `signer`'s device, as a peer sends it.
fn committed(
    copy: &StatePeer,
    signer: &SigningKey,
    message: &str,
    value: &str,
    now: SystemTime,
) -> NeighbourMsg {
    let mut envelope = unsigned_commit(copy, signer, message, value, now);
    collab_types::sign_op(&mut envelope, signer).unwrap();
    document_message(envelope)
}

/// The write of the change `message`, signed without the producer's own check
/// that every change names its invoker: a misbehaving device sends such a
/// change, and what admission does with it is the receiver's to decide.
fn committed_unclaimed(
    copy: &StatePeer,
    signer: &SigningKey,
    message: &str,
    value: &str,
    now: SystemTime,
) -> NeighbourMsg {
    committed_unclaimed_at(copy, (APP, RECORD), signer, message, value, now)
}

/// [`committed_unclaimed`] to `record` of `app`.
fn committed_unclaimed_at(
    copy: &StatePeer,
    (app, record): (&str, &str),
    signer: &SigningKey,
    message: &str,
    value: &str,
    now: SystemTime,
) -> NeighbourMsg {
    let mut envelope = unsigned_commit_at(copy, (app, record), signer, message, value, now);
    let bytes = envelope.signing_bytes().unwrap();
    let signature = collab_types::signer::sign_now(signer, bytes).unwrap();
    envelope.signature = collab_types::Signature(signature);
    document_message_at((app, record), envelope)
}

/// The unsigned write of the change `message` by `signer`'s device.
fn unsigned_commit(
    copy: &StatePeer,
    signer: &SigningKey,
    message: &str,
    value: &str,
    now: SystemTime,
) -> collab_types::SignedOp {
    unsigned_commit_at(copy, (APP, RECORD), signer, message, value, now)
}

/// The unsigned write of the change `message` to `record` of `app` by `signer`'s device.
fn unsigned_commit_at(
    copy: &StatePeer,
    (app, record): (&str, &str),
    signer: &SigningKey,
    message: &str,
    value: &str,
    now: SystemTime,
) -> collab_types::SignedOp {
    let mut doc = AutoCommit::load(&copy.document(app, record).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        signer.verifying_key().to_bytes().to_vec(),
    ));
    let heads = doc.get_heads();
    doc.put(ROOT, "value", value).unwrap();
    doc.commit_with(CommitOptions::default().with_message(message));
    let author = collab_types::Ed25519PublicKey::from_bytes(signer.verifying_key().to_bytes());
    collab_types::SignedOp::new_unsigned(
        collab_types::DocumentMutation::Incremental(doc.save_after(&heads))
            .encode()
            .unwrap(),
        collab_types::document_artifact_id(app, WORKSPACE, record),
        author,
        collab_types::document_attestation_id(app, WORKSPACE, record),
        collab_types::OpKind::Change,
        now,
        1,
    )
}

/// `envelope` as the document frame a peer sends.
fn document_message(envelope: collab_types::SignedOp) -> NeighbourMsg {
    document_message_at((APP, RECORD), envelope)
}

/// `envelope`, a write of `record` of `app`, as the document frame a peer sends.
fn document_message_at(
    (app, record): (&str, &str),
    envelope: collab_types::SignedOp,
) -> NeighbourMsg {
    NeighbourMsg::AppDocument {
        peer: crate::peer_handle(envelope.author.as_bytes()),
        app_id: app.into(),
        cluster_id: WORKSPACE.into(),
        document_id: record.into(),
        envelope: Box::new(envelope),
        readers: None,
    }
}

/// The write of the change `message` by `signer`'s device as a device that
/// keeps no record keys sends it: its claims carry the call the change was
/// made for, outside the ciphertext, and its payload is a sealed frame this
/// receiver cannot open. The plaintext it seals is returned beside it, as a
/// reader that does hold the keys opens it.
fn sealed_commit(
    copy: &StatePeer,
    signer: &SigningKey,
    message: &str,
    value: &str,
    now: SystemTime,
) -> (collab_types::SignedOp, collab_types::DocumentMutation) {
    let mut envelope = unsigned_commit(copy, signer, message, value, now);
    let mutation =
        collab_types::DocumentMutation::decode(&envelope.payload).expect("an incremental write");
    let collab_types::DocumentMutation::Incremental(bytes) = &mutation else {
        panic!("an incremental write");
    };
    let changes = collab_admission::parse_changes(bytes).expect("the changes parse");
    envelope.claims =
        collab_types::claim::claims_of(&changes, |_| Vec::new()).expect("every change is claimed");
    envelope.encryption = Some(collab_types::EncryptionMetadata::content_key(
        1,
        collab_types::ContentRetention::Delta,
    ));
    envelope.payload = b"a sealed change this device cannot open".to_vec();
    collab_types::sign_op(&mut envelope, signer).expect("the device signs what it sends");
    (envelope, mutation)
}

/// The write of the change `message` by `signer`'s device, sealed, as the
/// document frame a key-less device keeps and forwards.
fn sealed(
    copy: &StatePeer,
    signer: &SigningKey,
    message: &str,
    value: &str,
    now: SystemTime,
) -> (NeighbourMsg, collab_types::DocumentMutation) {
    let (envelope, mutation) = sealed_commit(copy, signer, message, value, now);
    (document_message(envelope), mutation)
}

/// `receiver` takes `message` in: `Ok` admitted, `Err` refused.
#[expect(
    clippy::result_large_err,
    clippy::panic_in_result_fn,
    reason = "a test helper: the refusal is the whole answer, and a wrong shape fails the test"
)]
fn take(
    receiver: &mut StatePeer,
    message: NeighbourMsg,
    now: SystemTime,
) -> Result<(), crate::ChangeRefused> {
    let source = match &message {
        NeighbourMsg::AppDocument { envelope, .. } => *envelope.author.as_bytes(),
        _ => panic!("a write"),
    };
    receiver
        .receive_from(TransportOrigin::ServerDelta(source), message, now)
        .map(|_| ())
        .map_err(|error| match error {
            crate::AdmissionError::ChangeRefused(refused) => *refused,
            other => panic!("the change is refused as a change: {other:?}"),
        })
}

fn value(peer: &StatePeer) -> String {
    value_at(peer, RECORD)
}

fn value_at(peer: &StatePeer, record: &str) -> String {
    AutoCommit::load(&peer.document(APP, record).unwrap())
        .unwrap()
        .get(ROOT, "value")
        .unwrap()
        .unwrap()
        .0
        .to_string()
}

/// A device of a person who is no member: its root's key, device key and cert.
fn stranger() -> (SigningKey, SigningKey, DeviceCert) {
    let root = SigningKey::from_bytes(&[41; 32]);
    let key = SigningKey::from_bytes(&[42; 32]);
    let cert = crate::fixture::cert(&root, &key, DeviceCapabilities::member());
    (root, key, cert)
}

fn revoking(root: &SigningKey, cert: &DeviceCert) -> RevocationList {
    let mut entry = RevocationEntry {
        user_public_key: cert.user_public_key,
        revoked_device_public_key: cert.device_public_key,
        revoked_at_ns: 500,
        reason: RevocationReason::Compromised,
        signature: [0; 64],
    };
    sign_revocation_entry(&mut entry, root).unwrap();
    let mut revocations = RevocationList::new();
    revocations.insert(entry).unwrap();
    revocations
}

tilo_test_env::scenario! {
    fn a_received_change_made_for_a_caller_proves_it_was_asked_for;

    phase a_change_the_caller_signed_is_admitted;
    {
        let (mut receiver, a, ac, b, _bc, now) = seeded_with(RevocationList::new());
        let context = caller_context(caller_invoker(&ac), &ac, &a, now);
        let message = written(&receiver, &b, &context, "asked for", now);
        take(&mut receiver, message, now)
            .expect("the caller signed the invocation the change keeps");
        assert!(value(&receiver).contains("asked for"));
    }

    phase a_change_made_for_a_caller_without_a_signature_is_refused;
    {
        let (mut receiver, a, ac, b, _bc, now) = seeded_with(RevocationList::new());
        let mut context = caller_context(caller_invoker(&ac), &ac, &a, now);
        context.signed = None;
        let message = written(&receiver, &b, &context, "unsigned", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(
            refused.reason.contains("carries no invocation") && refused.reason.contains("caller"),
            "{}",
            refused.reason
        );
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase another_invocations_id_arguments_or_invoker_are_refused;
    {
        let (mut receiver, a, ac, b, _bc, now) = seeded_with(RevocationList::new());
        let mut moved = caller_context(caller_invoker(&ac), &ac, &a, now);
        moved.source_invocation = Some(InvocationId::new());
        let message = written(&receiver, &b, &moved, "moved", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("another invocation"), "{}", refused.reason);

        let mut reargued = caller_context(caller_invoker(&ac), &ac, &a, now);
        reargued.signed.as_mut().unwrap().argument = Some(InvokeArgument::Text("other".into()));
        let message = written(&receiver, &b, &reargued, "reargued", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("arguments"), "{}", refused.reason);

        let mut misnamed = caller_context(caller_invoker(&ac), &ac, &a, now);
        misnamed.invoker = Some(tilo_actions::ActionInvoker::person(hex::encode([9; 32])));
        let message = written(&receiver, &b, &misnamed, "misnamed", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("someone it does not name"), "{}", refused.reason);

        // The caller asked another app for the action on a record of that name: the record of
        // this app is not what they asked for.
        let elsewhere = called_in("so.tilo.other", caller_invoker(&ac), &ac, &a, now);
        let message = written(&receiver, &b, &elsewhere, "elsewhere", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("another action"), "{}", refused.reason);

        let mut unnamed = caller_context(caller_invoker(&ac), &ac, &a, now);
        unnamed.invoker = None;
        unnamed.signed = None;
        let message = written(&receiver, &b, &unnamed, "unnamed", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("names no invoker"), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_change_naming_a_member_its_device_may_not_write_for_is_refused;
    {
        let (mut receiver, a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let (key, cert, person) = add_member_with(&mut receiver, &a, now, 31, 32);
        // A device of the owner's writes a change naming another member, who
        // asked for nothing: the named member is not one that device runs.
        let mut context = caller_context(
            tilo_actions::ActionInvoker::person(hex::encode(person)),
            &cert,
            &key,
            now,
        );
        context.signed = None;
        let message = written(&receiver, &b, &context, "for another member", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("not granted"), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_change_outside_the_callers_grants_is_refused;
    {
        let (mut receiver, a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let (key, cert, person) = add_member_with(&mut receiver, &a, now, 31, 32);
        receiver
            .governance_mut()
            .set_member_role(person, crate::join::Role::Viewer, &a, now)
            .unwrap();
        // The caller signed the invocation, and reads the record: a field
        // edit is outside what they are granted.
        let context = caller_context(caller_invoker(&cert), &cert, &key, now);
        let message = written(&receiver, &b, &context, "outside the grants", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("not granted"), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_carried_call_signed_by_another_key_is_refused;
    {
        let (mut receiver, a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let (key, cert, _person) = add_member_with(&mut receiver, &a, now, 31, 32);
        // The change names the owner, and the invocation kept beside it is
        // another member's, signed with that member's key.
        let context = caller_context(
            tilo_actions::ActionInvoker::person(hex::encode(receiver.owner())).from_device(Some(
                tilo_actions::InvokerDevice::certified(cert.device_public_key, "their device"),
            )),
            &cert,
            &key,
            now,
        );
        let message = written(&receiver, &b, &context, "not the caller", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("does not check"), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_change_wider_than_its_carried_call_is_refused;
    {
        let (mut receiver, a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let (key, cert, _person) = add_member_with(&mut receiver, &a, now, 31, 32);
        // The call names one record, and the change writes another.
        let mut context = caller_context(caller_invoker(&cert), &cert, &key, now);
        context.resource = Some(tilo_actions::ActionResource {
            id: "tab:2".into(),
            kind: KIND.into(),
            label: String::new(),
        });
        let message = written(&receiver, &b, &context, "wider", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("another action"), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_declared_step_counts_only_from_the_device_that_keeps_the_record;
    {
        let (mut receiver, a, _ac, b, _bc, now) = seeded_holding(RevocationList::new(), true);
        let (key, cert, _person) = add_member_with(&mut receiver, &a, now, 31, 32);
        // A member asked the workspace to make an agent, and the step `create` declares is
        // written in the workspace's record of its agents. Sent by a device that does not keep
        // the workspace's records, the same carried call is refused: a member's device takes no
        // step for a call but the call's own.
        let making = agents_step(&cert, &key, "create-agent", now);
        let message = agents_written(&receiver, &key, &making, now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("another action"), "{}", refused.reason);
        // From a device of the owner's, which keeps them, a step `create` does not declare is
        // refused too.
        let retiring = agents_step(&cert, &key, "retire-agent", now);
        let message = agents_written(&receiver, &b, &retiring, now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("another action"), "{}", refused.reason);
        // A resource store keeps the call in the change's stamp, and the change is held to the
        // same declaration: from the device that keeps the record, a step `create` does not
        // declare is refused, and the one it declares is admitted.
        let retiring = agents_step(&cert, &key, "retire-agent", now);
        let message = agents_stamped(&receiver, &b, &retiring, now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("another action"), "{}", refused.reason);
        let making = agents_step(&cert, &key, "create-agent", now);
        let message = agents_stamped(&receiver, &b, &making, now);
        take(&mut receiver, message, now).expect("the step the called action declares");
    }

    phase a_store_change_reads_the_call_it_names_from_its_write;
    {
        let (mut receiver, a, _ac, b, _bc, now) = seeded_holding(RevocationList::new(), true);
        let (key, cert, _person) = add_member_with(&mut receiver, &a, now, 31, 32);
        // A resource store's call that writes several changes of one record keeps itself in
        // the first, and the others name it by digest.
        let making = agents_step(&cert, &key, "create-agent", now);
        let mut keeping =
            collab_types::Stamp::of_message(&making.entry_in(&automerge::AutoCommit::new()).unwrap()).unwrap();
        if let Some(context) = keeping.context.as_mut() {
            context.signed = None;
        }
        let mut naming = keeping.clone();
        keeping.name_call(false);
        naming.name_call(true);
        assert!(naming.signed.is_none() && naming.call == keeping.call);
        // Sent without the change that keeps it, the call it names is missing: refused.
        let message = agents_stamped_together(&receiver, &b, (&[naming.message()], false), now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("not kept"), "{}", refused.reason);
        // A change that keeps another call than the one it names is refused.
        let mut forged = keeping.clone();
        forged.signed.as_mut().unwrap().argument = Some(InvokeArgument::Text("other".into()));
        let message = agents_stamped_together(&receiver, &b, (&[forged.message()], false), now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("not the one"), "{}", refused.reason);
        // With the change that keeps it, in the same write: both are the call's, and admitted.
        let message = agents_stamped_together(
            &receiver,
            &b,
            (&[keeping.message(), naming.message()], true),
            now,
        );
        take(&mut receiver, message, now).expect("the call the write keeps");
    }

    phase an_undo_outside_what_its_call_declares_is_refused;
    {
        let (mut receiver, a, ac, b, _bc, now) = seeded_with(RevocationList::new());
        // A person asked to take changes back as moderation does, which declares an undo in the
        // chat's record only. The device that keeps the records writes that undo in another
        // app's record: it is outside what the call declares, refused, and the record keeps
        // what it held.
        let mut undoing = caller_context(caller_invoker(&ac), &ac, &a, now);
        let invocation = InvocationId::new();
        let mut request = InvokeRequest {
            asks: false,
            invocation,
            target: RemoteActionTarget {
                provider: tilo_actions::remote::MODERATION_PROVIDER.into(),
                address: ActionAddress::new(
                    tilo_actions::remote::MODERATION_HISTORY,
                    tilo_actions::remote::MODERATION_UNDO,
                ),
            },
            argument: InvokeArgument::None,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        request.signed = Some(Box::new(
            sign_invocation_now(WORKSPACE, &request, &ac, &a, now_ns(now)).unwrap(),
        ));
        undoing.source_invocation = Some(invocation);
        undoing.signed = SignedCall::of(&request).map(Box::new);
        undoing.what = Some(Did::History(tilo_actions::HistoryStep {
            op: tilo_actions::HistoryOp::Undo,
            steps: 1,
            of: None,
            undoes: Some("a post".into()),
            verb: "send".into(),
        }));
        let message = written(&receiver, &b, &undoing, "taken back", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("another action"), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase an_agent_its_device_runs_is_admitted;
    {
        let (mut receiver, _a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let owner = hex::encode(bc.user_public_key);
        // The owner's device ran the agent it handed the session to, and
        // signed what it changed: the member is one the device runs, so it
        // needs no carried call.
        let mut context = caller_context(
            tilo_actions::ActionInvoker::admitted(
                &tilo_member_types::Acting::handed_agent("scribe", owner),
            ),
            &bc,
            &b,
            now,
        );
        context.signed = None;
        let message = written(&receiver, &b, &context, "her agent's", now);
        take(&mut receiver, message, now).expect("the device writes for the agent it runs");
        assert!(value(&receiver).contains("her agent's"), "{}", value(&receiver));
    }

    phase an_agents_store_write_is_admitted_on_how_it_says_the_agent_acted;
    {
        let (mut receiver, _a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let owner = hex::encode(bc.user_public_key);
        let scribe = tilo_member_types::Actor::Member(tilo_member_types::MemberId::agent("scribe", owner.as_str()));
        let stamp = |acting: Option<tilo_member_types::Acting>| collab_types::Stamp {
            verb: "set".into(),
            invoker: collab_types::Stamp::by(&scribe),
            acted_for: Some(owner.clone()),
            invocation: InvocationId::new().to_string(),
            context: acting.map(|acting| {
                Box::new(ActionContext {
                    invoker: Some(tilo_actions::ActionInvoker::admitted(&acting)),
                    ..ActionContext::default()
                })
            }),
            ..collab_types::Stamp::default()
        };
        // A store write naming an agent beside its person, keeping no call, that records nothing
        // of how the agent acted: nothing shows the agent asked, so it is refused.
        let unsaid = committed(&receiver, &b, &stamp(None).message(), "unsaid", now);
        let refused = take(&mut receiver, unsaid, now).unwrap_err();
        assert!(refused.reason.contains("own certified key"), "{}", refused.reason);
        // One recording an agent with a key of its own, keeping no call it signed: refused.
        let own_key = tilo_member_types::Acting::agent("scribe", owner.as_str())
            .acting_for(tilo_member_types::Acting::person(owner.as_str()));
        let unsigned = committed(&receiver, &b, &stamp(Some(own_key)).message(), "unsigned", now);
        let refused = take(&mut receiver, unsigned, now).unwrap_err();
        assert!(refused.reason.contains("own certified key"), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
        // One recording the agent its person's device handed its session to: the device answers
        // for it, and it is admitted.
        let handed = tilo_member_types::Acting::handed_agent("scribe", owner.clone());
        let message = committed(&receiver, &b, &stamp(Some(handed)).message(), "handed", now);
        take(&mut receiver, message, now).expect("the device writes for the agent it runs");
        assert!(value(&receiver).contains("handed"), "{}", value(&receiver));
    }

    phase a_revoked_signer_or_a_non_member_or_a_removed_member_is_refused;
    {
        let (root, key, cert) = stranger();
        let (mut receiver, _a, _ac, b, _bc, now) = seeded_with(revoking(&root, &cert));
        let context = caller_context(caller_invoker(&cert), &cert, &key, now);
        let message = written(&receiver, &b, &context, "revoked", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("revoked"), "{}", refused.reason);

        let (_root, key, cert) = stranger();
        let (mut receiver, _a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let context = caller_context(caller_invoker(&cert), &cert, &key, now);
        let message = written(&receiver, &b, &context, "stranger", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("not granted"), "{}", refused.reason);

        let (mut receiver, a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let (key, cert, person) = add_member_with(&mut receiver, &a, now, 31, 32);
        let context = caller_context(caller_invoker(&cert), &cert, &key, now);
        receiver.governance_mut().remove_member(person, &a, now).unwrap();
        let message = written(&receiver, &b, &context, "removed", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("not granted"), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase an_action_write_with_an_empty_stamp_is_refused;
    {
        let (mut receiver, _a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let empty = collab_types::Stamp {
            verb: "set".into(),
            invocation: "i1".into(),
            ..collab_types::Stamp::default()
        };
        let message = committed_unclaimed(&receiver, &b, &empty.message(), "stampless", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(
            refused.reason.contains("names no invoker"),
            "{}",
            refused.reason
        );
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_platform_write_stamped_as_the_devices_person_is_admitted;
    {
        let (mut receiver, _a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        // The device writes `$create`, `$settle` and `$settle-block` itself,
        // with no action anyone invoked: its person is their invoker, so the
        // change names who made it and admission keeps it.
        let platform = collab_types::Stamp {
            verb: "$create".into(),
            invoker: collab_types::Stamp::by(&tilo_member_types::Actor::Member(
                tilo_member_types::MemberId::person(hex::encode(bc.user_public_key)),
            )),
            invocation: "i1".into(),
            ..collab_types::Stamp::default()
        };
        let message = committed(&receiver, &b, &platform.message(), "founded", now);
        take(&mut receiver, message, now).expect("the platform write names the device's person");
        assert!(value(&receiver).contains("founded"), "{}", value(&receiver));
    }

    phase a_refused_change_is_a_verdict_its_author_reads;
    {
        let (mut receiver, a, ac, b, _bc, now) = seeded_with(RevocationList::new());
        let mut context = caller_context(caller_invoker(&ac), &ac, &a, now);
        context.signed = None;
        let message = written(&receiver, &b, &context, "unsigned", now);
        let source = b.verifying_key().to_bytes();
        let error = receiver
            .receive_from(TransportOrigin::ServerDelta(source), message.clone(), now)
            .unwrap_err();
        let crate::AdmissionError::ChangeRefused(refused) = &error else {
            panic!("the change is refused as a change: {error:?}");
        };
        assert_eq!((refused.app_id.as_str(), refused.document_id.as_str()), (APP, RECORD));
        assert!(receiver.workspace_mut().refuse_write(&ac, &message, &error, &a, now).unwrap());
        let held = receiver.workspace().write_refusals();
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0].author, b.verifying_key().to_bytes());
        assert!(held[0].detail.contains("invocation"));
        assert_eq!(held[0].changes, refused.changes);
    }

    phase a_keyless_device_admits_a_sealed_change_made_for_a_caller;
    {
        // A device that keeps the sealed op without opening it cannot see the
        // call the change keeps in its ciphertext: the claim carries it too.
        let (mut receiver, a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let (key, cert, _person) = add_member_with(&mut receiver, &a, now, 31, 32);
        let context = caller_context(caller_invoker(&cert), &cert, &key, now);
        let (message, _) = sealed(
            &receiver,
            &b,
            &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
            "asked for",
            now,
        );
        take(&mut receiver, message, now).expect("the carried call proves who asked");
    }

    phase a_sealed_change_whose_carried_call_another_key_signed_is_refused;
    {
        let (mut receiver, a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let (key, cert, _person) = add_member_with(&mut receiver, &a, now, 31, 32);
        // The change names the owner, and the call carried beside it is
        // another member's, signed with that member's key.
        let context = caller_context(
            tilo_actions::ActionInvoker::person(hex::encode(receiver.owner())).from_device(Some(
                tilo_actions::InvokerDevice::certified(cert.device_public_key, "their device"),
            )),
            &cert,
            &key,
            now,
        );
        let (message, _) = sealed(
            &receiver,
            &b,
            &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
            "not the caller",
            now,
        );
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("does not check"), "{}", refused.reason);
    }

    phase a_sealed_change_naming_another_member_without_a_call_is_refused;
    {
        let (mut receiver, a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let (key, cert, _person) = add_member_with(&mut receiver, &a, now, 31, 32);
        let mut context = caller_context(caller_invoker(&cert), &cert, &key, now);
        context.signed = None;
        let (message, _) = sealed(
            &receiver,
            &b,
            &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
            "unproven",
            now,
        );
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(
            refused.reason.contains("carries no invocation"),
            "{}",
            refused.reason
        );
    }

    phase a_sealed_change_naming_the_signers_own_person_without_a_call_is_admitted;
    {
        // The device's own sync writes for its person with no invocation it signed: background
        // work the device does as they are, admitted as theirs.
        let (mut receiver, _a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let stamp = collab_types::Stamp {
            verb: "set".into(),
            invoker: collab_types::Stamp::by(&tilo_member_types::Actor::Member(
                tilo_member_types::MemberId::person(hex::encode(bc.user_public_key)),
            )),
            invocation: "i1".into(),
            ..collab_types::Stamp::default()
        };
        let (message, _) = sealed(&receiver, &b, &stamp.message(), "own", now);
        // The write is kept, not opened here: what is decided is whose it is.
        take(&mut receiver, message, now).expect("the device's own write names its person");
    }

    phase a_devices_person_is_the_one_each_workspace_names_it_as;
    {
        // A server's device carries one certificate; each workspace it keeps names it as the
        // server it joined there, under the person it joined as. Where a copy holds no row for
        // the device, that signed address decides, not the certificate the device carries; a
        // member's row decides for the device it names.
        let (mut peer, owner, _member_key, _member, now) = crate::admission_tests::seeded();
        let founder = crate::fixture::key(1).verifying_key().to_bytes();
        let owners_device = owner.verifying_key().to_bytes();
        let server = crate::fixture::key(50);
        let address = server.verifying_key().to_bytes();
        assert_eq!(
            peer.person_of_device(&owners_device),
            Some(founder),
            "the founder's device is the founder, as its member row names it"
        );
        assert_eq!(
            peer.person_of_device(&address),
            None,
            "before the workspace names the server, it is no one's there"
        );
        let names_it_as = |peer: &mut StatePeer, seed: u8| {
            let person = SigningKey::from_bytes(&[seed; 32]);
            let recert = crate::fixture::labelled_with(
                &person,
                &server,
                "certified again",
                DeviceCapabilities::member(),
                1,
                None,
            );
            let hint = tilo_workspace_join::sign_transport_hint(
                "iroh",
                "here",
                recert,
                [3; 32],
                &server,
            )
            .expect("the device signs where it answers");
            peer.governance_mut()
                .author_keeping_device(&hint, &owner, now)
                .expect("the owner names its server");
            person.verifying_key().to_bytes()
        };
        // Two workspaces, the same device named as two people.
        let first = names_it_as(&mut peer, 9);
        let (mut elsewhere, _owner, _member_key, _member, _now) = crate::admission_tests::seeded();
        let second = names_it_as(&mut elsewhere, 8);
        assert_ne!(first, second);
        assert_eq!(peer.person_of_device(&address), Some(first));
        assert_eq!(elsewhere.person_of_device(&address), Some(second));
        assert_eq!(
            peer.person_of_device(&owners_device),
            Some(founder),
            "naming a server leaves the founder's device theirs"
        );
    }

    phase placed_work_syncs_through_a_device_without_the_records_keys;
    {
        // A host device runs a caller's action and writes the change; a server
        // that holds none of the record's keys keeps and forwards it; a device
        // that holds them opens it and finds the call the claim carried.
        let (mut server, a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let (key, cert, _person) = add_member_with(&mut server, &a, now, 31, 32);
        let context = caller_context(caller_invoker(&cert), &cert, &key, now);
        let (envelope, mutation) = sealed_commit(
            &server,
            &b,
            &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
            "placed",
            now,
        );
        take(
            &mut server,
            document_message(envelope.clone()),
            now,
        )
        .expect("a server without the keys keeps the sealed write");

        let (mut reader, reader_authority, _reader_cert, _b, _bc, now) =
            seeded_with(RevocationList::new());
        add_member_with(&mut reader, &reader_authority, now, 31, 32);
        take(&mut reader, document_message(envelope.clone()), now)
            .expect("a reader takes the sealed write in");
        collab_admission::check_opened_mutation(&envelope, &mutation)
            .expect("the call opened to is the one the claim carried");
    }
}

/// A change that keeps no history entry, no stamp and no framework name says nothing of who made
/// it, and is refused as every change that names no one. So is a window's direct edit that names
/// no one; one naming its maker is theirs.
#[test]
fn a_change_naming_nothing_is_refused_and_a_native_edit_names_its_maker() {
    let (mut receiver, _a, _ac, b, bc, now) = seeded_with(RevocationList::new());
    let plain = committed_unclaimed(&receiver, &b, "an edit", "plain", now);
    let refused = take(&mut receiver, plain, now).unwrap_err();
    assert!(
        refused.reason.contains("names no invoker"),
        "{}",
        refused.reason
    );
    assert_eq!(value(&receiver), "\"seed\"", "never applied");

    let native = committed_unclaimed(
        &receiver,
        &b,
        &tilo_actions::FrameworkChange::Native.change_message(),
        "native",
        now,
    );
    let refused = take(&mut receiver, native, now).unwrap_err();
    assert!(
        refused.reason.contains("names no invoker"),
        "{}",
        refused.reason
    );
    assert_eq!(value(&receiver), "\"seed\"", "never applied");

    // The same edit naming who made it is theirs.
    let named = ActionContext::whole_edit_by(
        &Acting::person(hex::encode(bc.user_public_key)),
        &automerge::AutoCommit::new(),
    );
    let message = committed_unclaimed(&receiver, &b, &named, "named", now);
    take(&mut receiver, message, now).expect("an edit naming its maker is theirs");
    assert_eq!(value(&receiver), "\"named\"");
}

/// A record's step to its storage version is one every holder derives alike: it names no one,
/// and is taken in as the step its kind and id derive. A change that names nothing else is
/// still refused.
#[test]
fn a_records_derived_version_step_names_no_one_and_is_taken_in() {
    let (mut receiver, _a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
    let step = ActionContext::for_resource(RECORD, KIND, "Seed").with_described(
        tilo_actions::Described::new(tilo_actions::Did::history(
            tilo_actions::HistoryOp::Migrate {
                to: 1,
                rewrite: false,
            },
            0,
            None,
        )),
    );
    let message = committed_unclaimed(
        &receiver,
        &b,
        &step.entry_in(&automerge::AutoCommit::new()).unwrap(),
        "stepped",
        now,
    );
    take(&mut receiver, message, now).expect("a derived version step is every holder's");
    assert_eq!(value(&receiver), "\"stepped\"");
}

/// A change named the record's genesis that is not the founding every holder derives names no
/// one, so it is decided as its signer's person: a record's first content taken from an editor,
/// refused from a member the workspace lets only read.
#[test]
fn a_genesis_that_is_not_the_derived_founding_is_decided_as_its_signers_person() {
    let (mut receiver, a, _ac, b, _bc, now) =
        seeded_records(RevocationList::new(), false, &["tab:2", "tab:3"]);
    let genesis = tilo_actions::FrameworkChange::Genesis.change_message();
    let edited =
        committed_unclaimed_at(&receiver, (APP, "tab:2"), &b, &genesis, "by an editor", now);
    take(&mut receiver, edited, now).expect("an editor's first content is theirs");
    assert_eq!(value_at(&receiver, "tab:2"), "\"by an editor\"");

    let (key, _cert, person) = add_member_with(&mut receiver, &a, now, 41, 42);
    assert!(
        receiver
            .governance_mut()
            .set_member_role(person, crate::join::Role::Viewer, &a, now)
            .unwrap()
    );
    let dressed = committed_unclaimed_at(
        &receiver,
        (APP, "tab:3"),
        &key,
        &genesis,
        "by a viewer",
        now,
    );
    let refused = take(&mut receiver, dressed, now).unwrap_err();
    assert!(refused.reason.contains("not granted"), "{}", refused.reason);
    assert!(
        AutoCommit::load(&receiver.document(APP, "tab:3").unwrap())
            .unwrap()
            .get_heads()
            .is_empty(),
        "never applied"
    );
}

/// A record's genesis is its first change. Named on a later edit of a record that has what
/// someone made, it would be decided by the grant to create the record rather than against the
/// edits the record's app publishes, and let any writer rewrite the record whole: refused, from
/// an editor too, while the record's first content and a later edit of it named as an edit are
/// taken.
#[test]
fn a_genesis_is_taken_only_as_a_records_first_change() {
    let (mut receiver, _a, _ac, b, bc, now) =
        seeded_records(RevocationList::new(), false, &["tab:2"]);
    let genesis = tilo_actions::FrameworkChange::Genesis.change_message();
    let rewrite = committed_unclaimed(&receiver, &b, &genesis, "rewritten", now);
    let refused = take(&mut receiver, rewrite, now).unwrap_err();
    assert!(
        refused.reason.contains("genesis is its first change"),
        "{}",
        refused.reason
    );
    assert_eq!(value(&receiver), "\"seed\"", "never applied");

    let first = committed_unclaimed_at(&receiver, (APP, "tab:2"), &b, &genesis, "first", now);
    take(&mut receiver, first, now).expect("a record's first content may be its genesis");
    assert_eq!(value_at(&receiver, "tab:2"), "\"first\"");

    let again = committed_unclaimed_at(&receiver, (APP, "tab:2"), &b, &genesis, "again", now);
    let refused = take(&mut receiver, again, now).unwrap_err();
    assert!(
        refused.reason.contains("genesis is its first change"),
        "{}",
        refused.reason
    );
    assert_eq!(value_at(&receiver, "tab:2"), "\"first\"", "never applied");

    let native = ActionContext::whole_edit_by(
        &Acting::person(hex::encode(bc.user_public_key)),
        &automerge::AutoCommit::new(),
    );
    let mut edited = unsigned_commit_at(&receiver, (APP, "tab:2"), &b, &native, "edited", now);
    edited.seq = 2;
    collab_types::sign_op(&mut edited, &b).unwrap();
    take(
        &mut receiver,
        document_message_at((APP, "tab:2"), edited),
        now,
    )
    .expect("a later edit named as one is taken");
    assert_eq!(value_at(&receiver, "tab:2"), "\"edited\"");
}

/// A write of `signer`'s device at `seq` whose change names no one: a resource store's stamp with
/// no invoker, as a history kept before every change named who made it holds.
fn nameless_at(
    copy: &StatePeer,
    signer: &SigningKey,
    value: &str,
    seq: u64,
    now: SystemTime,
) -> NeighbourMsg {
    let nameless = collab_types::Stamp {
        verb: "set".into(),
        invocation: format!("i{seq}"),
        ..collab_types::Stamp::default()
    };
    let mut envelope = unsigned_commit(copy, signer, &nameless.message(), value, now);
    envelope.seq = seq;
    let bytes = envelope.signing_bytes().unwrap();
    envelope.signature =
        collab_types::Signature(collab_types::signer::sign_now(signer, bytes).unwrap());
    document_message(envelope)
}

/// A history one of the person's own devices kept before every change named who made it comes
/// in with one import step: what it made naming no one is the person's, the step that said so is
/// kept in the workspace's governance, and a later write naming no one is refused as any is.
#[test]
fn an_imported_historys_nameless_changes_are_the_persons_and_a_later_one_is_refused() {
    let (mut receiver, a, ac, b, bc, now) = seeded_with(RevocationList::new());
    let person = ac.user_public_key;
    let record = neighbour_wire::app_document_group(APP, RECORD);
    let through = |seq| {
        vec![crate::Imported {
            device: bc.device_public_key,
            record,
            seq,
        }]
    };
    let kept = nameless_at(&receiver, &b, "kept", 1, now);
    let refused = take(&mut receiver, kept, now).unwrap_err();
    assert!(
        refused.reason.contains("names no invoker"),
        "{}",
        refused.reason
    );

    // Device a imports what device b kept, through b's third write.
    let step = crate::ImportedHistory::signed(WORKSPACE, person, through(3), &a);
    assert!(
        receiver
            .governance_mut()
            .author_imported_history(&step, &a, now)
            .unwrap()
    );
    assert_eq!(
        receiver.governance().imported_histories(),
        vec![step.clone()]
    );
    assert!(
        !receiver
            .governance_mut()
            .author_imported_history(&step, &a, now)
            .unwrap(),
        "one import is one step"
    );

    let imported = nameless_at(&receiver, &b, "imported", 2, now);
    take(&mut receiver, imported, now).unwrap();
    assert_eq!(value(&receiver), "\"imported\"");
    assert_eq!(
        receiver
            .governance()
            .imported_as(&bc.device_public_key, &record, 2),
        Some(person),
        "what the imported write made naming no one is the person's"
    );

    // A later write that names no one is no part of the import.
    let later = nameless_at(&receiver, &b, "later", 4, now);
    let refused = take(&mut receiver, later, now).unwrap_err();
    assert!(
        refused.reason.contains("names no invoker"),
        "{}",
        refused.reason
    );
    assert_eq!(value(&receiver), "\"imported\"");

    // Only a device of the person signs a step for them.
    let (_root, key, _cert) = stranger();
    let forged = crate::ImportedHistory::signed(WORKSPACE, person, through(9), &key);
    assert!(
        receiver
            .governance_mut()
            .author_imported_history(&forged, &a, now)
            .is_err()
    );
    let mut widened = step;
    widened.through = through(9);
    assert!(
        receiver
            .governance_mut()
            .author_imported_history(&widened, &a, now)
            .is_err(),
        "a step changed after it was signed is not one"
    );
}

/// The frame `signer`'s device sends with `step` written into the workspace's governance: the
/// workspace as the receiver holds it, one change of the member's on it, sent alone.
fn import_step_frame(
    receiver: &StatePeer,
    signer: &SigningKey,
    step: &crate::ImportedHistory,
) -> NeighbourMsg {
    let mut doc = receiver
        .admitted_workspace()
        .expect("the workspace's governance is held")
        .clone();
    doc.set_actor(automerge::ActorId::from(
        signer.verifying_key().to_bytes().to_vec(),
    ));
    let heads = doc.get_heads();
    let json = serde_json::to_string(step).unwrap();
    let key = format!(
        "{}{}",
        crate::IMPORTED_HISTORY_PREFIX,
        hex::encode(&step.signature[..16])
    );
    doc.put(ROOT, key.as_str(), json.as_str()).unwrap();
    crate::fixture::sign_pending(&mut doc, signer);
    NeighbourMsg::SyncResp {
        changes: doc
            .get_changes(&heads)
            .into_iter()
            .map(|change| change.raw_bytes().to_vec())
            .collect(),
        workspace: receiver.workspace_id().to_owned(),
    }
}

/// A step for `person`'s history of `cert`'s writes on [`RECORD`] through its third write.
fn step_through_three(
    person: [u8; 32],
    cert: &tilo_user_identity::DeviceCert,
    key: &SigningKey,
) -> crate::ImportedHistory {
    crate::ImportedHistory::signed(
        WORKSPACE,
        person,
        vec![crate::Imported {
            device: cert.device_public_key,
            record: neighbour_wire::app_document_group(APP, RECORD),
            seq: 3,
        }],
        key,
    )
}

/// An import step says which of a person's writes that name no one are theirs, and every
/// receiver admits those as the person's: the workspace's administrators alone decide the
/// steps it keeps, so a member who is no administrator writes none.
#[test]
fn an_import_step_is_admitted_only_from_an_administrator() {
    let (mut receiver, a, _ac, _b, _bc, now) = seeded_with(RevocationList::new());
    let (key, cert, person) = add_member_with(&mut receiver, &a, now, 31, 32);
    let step = step_through_three(person, &cert, &key);
    let refused = receiver
        .receive_from(
            crate::fixture::origin(&key),
            import_step_frame(&receiver, &key, &step),
            now,
        )
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("governance is not this writer's to change"),
        "{refused}"
    );
    assert!(
        receiver.governance().imported_histories().is_empty(),
        "no step is kept"
    );

    // Made one of the workspace's administrators, the same member writes the same step, and it
    // is kept: a step is the administrators' to write, not any member's.
    receiver
        .governance_mut()
        .place_member(
            person,
            crate::workspace_membership::MemberPlace::Administrator,
            None,
            &a,
            now,
        )
        .unwrap();
    receiver
        .receive_from(
            crate::fixture::origin(&key),
            import_step_frame(&receiver, &key, &step),
            now,
        )
        .unwrap_or_else(|error| panic!("an administrator's import step is kept: {error}"));
    assert_eq!(receiver.governance().imported_histories(), vec![step]);
}

/// A step a member wrote covers writes by their own device that name no one, and a receiver
/// takes those as the member's: a build that admits a member's step lets the member write a
/// change that names nobody, which is refused of every write without one. Neither is admitted.
#[test]
fn an_import_step_a_member_wrote_admits_no_write_that_names_no_one() {
    let (mut receiver, a, _ac, _b, _bc, now) = seeded_with(RevocationList::new());
    let (key, cert, person) = add_member_with(&mut receiver, &a, now, 31, 32);
    let step = step_through_three(person, &cert, &key);
    let _ = receiver.receive_from(
        crate::fixture::origin(&key),
        import_step_frame(&receiver, &key, &step),
        now,
    );
    let nameless = nameless_at(&receiver, &key, "imported", 2, now);
    let refused = take(&mut receiver, nameless, now).unwrap_err();
    assert!(
        refused.reason.contains("names no invoker"),
        "{}",
        refused.reason
    );
    assert!(
        value(&receiver).contains("seed"),
        "nothing the member wrote naming no one is admitted: {}",
        value(&receiver)
    );
}

/// A stamp naming the placeholder a window runs as before anyone signed in, unrewritten, is
/// refused where the workspace admits it: no change passes as a person by that name.
#[test]
fn a_change_naming_the_signed_out_placeholder_is_refused() {
    let (mut receiver, _a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
    // The invoker a window that runs before anyone signed in writes: the platform's reserved
    // name, which is no person's id.
    let placeholder = collab_types::Stamp {
        verb: "set".into(),
        invoker: format!(
            "{{\"member\":{{\"person\":\"{}\"}}}}",
            tilo_actions::PersonId::PLACEHOLDER
        ),
        invocation: "i1".into(),
        ..collab_types::Stamp::default()
    };
    let mut envelope = unsigned_commit(&receiver, &b, &placeholder.message(), "kept", now);
    envelope.seq = 1;
    let bytes = envelope.signing_bytes().unwrap();
    envelope.signature =
        collab_types::Signature(collab_types::signer::sign_now(&b, bytes).unwrap());
    let refused = take(&mut receiver, document_message(envelope), now)
        .expect_err("a change naming the placeholder names no invoker");
    assert!(
        refused.reason.contains("names no invoker"),
        "{}",
        refused.reason
    );
}

/// The change of the record's value to `value`, committed with `message` (none when `None`), as
/// the bytes a device's own writer is handed.
fn edit_of(copy: &StatePeer, message: Option<&str>, value: &str) -> Vec<u8> {
    let mut doc = AutoCommit::load(&copy.document(APP, RECORD).unwrap()).unwrap();
    let heads = doc.get_heads();
    doc.put(ROOT, "value", value).unwrap();
    let options = CommitOptions::default();
    doc.commit_with(match message {
        Some(message) => options.with_message(message),
        None => options,
    });
    doc.save_after(&heads)
}

/// The keys the workspace's members seal its records under.
static KEYS: std::sync::LazyLock<key_group::ContentKeys> =
    std::sync::LazyLock::new(|| crate::sealed_records::members_keys(WORKSPACE));

/// The record's value as a member reads it, its sealed writes opened with [`KEYS`].
fn opened_value(peer: &StatePeer) -> String {
    let record = crate::sealed_records::opened(peer, &KEYS, (APP, RECORD)).unwrap();
    AutoCommit::load(&record)
        .unwrap()
        .get(ROOT, "value")
        .unwrap()
        .unwrap()
        .0
        .to_string()
}

/// `changes` as the device `cert` writes them through its own writer, sealed under the members'
/// [`KEYS`] and signed by its key.
fn upkeep(
    copy: &StatePeer,
    key: &SigningKey,
    cert: &DeviceCert,
    changes: &[u8],
    now: SystemTime,
) -> Result<NeighbourMsg, crate::owner::WriteRefusal> {
    let (envelopes, _) = crate::owner::draft_local_write(
        copy,
        WORKSPACE,
        &cert.device_public_key,
        crate::owner::LocalWrite {
            app: APP,
            document: RECORD,
            readers: None,
            changes,
            founding: false,
            snapshot: false,
            sealed: Some(&KEYS),
            commit: None,
            running_version: false,
            now,
        },
    )?;
    let [mut envelope] = <[_; 1]>::try_from(envelopes).expect("one frame");
    collab_types::sign_op(&mut envelope, key).unwrap();
    Ok(document_message(envelope))
}

/// A server keeping a workspace writes its upkeep as the person whose device it is, signed by the
/// device's key: its own writer never signs a change that names no one, what it signs is decided
/// with that person's role, and a change that names the bare device key as who made it is refused,
/// for a device is no member.
#[test]
fn a_servers_upkeep_is_its_persons_and_signed_by_its_device() {
    let (mut receiver, a, _ac, _b, _bc, now) = seeded_with(RevocationList::new());
    let (server_key, server_cert, person) = add_member_with(&mut receiver, &a, now, 51, 52);
    // A device that keeps a record's sealed writes keeps the exact evidence it took them on.
    receiver.select_exact_admissions().unwrap();

    let refused = upkeep(
        &receiver,
        &server_key,
        &server_cert,
        &edit_of(&receiver, None, "bare"),
        now,
    )
    .expect_err("the writer signs no change that names no one");
    assert!(
        matches!(&refused, crate::owner::WriteRefusal::Refused(why) if why.contains("names no one")),
        "{refused:?}"
    );

    let native = ActionContext::whole_edit_by(
        &Acting::person(hex::encode(person)),
        &automerge::AutoCommit::new(),
    );
    let kept = upkeep(
        &receiver,
        &server_key,
        &server_cert,
        &edit_of(&receiver, Some(&native), "kept"),
        now,
    )
    .expect("the server's upkeep is drafted");
    take(&mut receiver, kept, now).expect("the upkeep is its person's, an editor");
    assert_eq!(opened_value(&receiver), "\"kept\"");

    // Named as the bare device key, the change names no member at all.
    let as_device = ActionContext {
        invoker: Some(tilo_actions::ActionInvoker::person(hex::encode(
            server_cert.device_public_key,
        ))),
        ..ActionContext::for_resource(RECORD, KIND, "Test")
    };
    // Its writer refuses to sign it, and a receiver handed it anyway refuses it.
    let named_device = upkeep(
        &receiver,
        &server_key,
        &server_cert,
        &edit_of(
            &receiver,
            Some(&as_device.entry_in(&automerge::AutoCommit::new()).unwrap()),
            "as the device",
        ),
        now,
    );
    let refused = match named_device {
        Ok(message) => take(&mut receiver, message, now).unwrap_err().reason,
        Err(refusal) => format!("{refusal:?}"),
    };
    assert!(
        refused.contains("not granted"),
        "a device is no member: {refused}"
    );
    assert_eq!(opened_value(&receiver), "\"kept\"", "never applied");

    // The person reads only now: the same upkeep is decided with the person's role.
    assert!(
        receiver
            .governance_mut()
            .set_member_role(person, crate::join::Role::Viewer, &a, now)
            .unwrap()
    );
    let read_only = upkeep(
        &receiver,
        &server_key,
        &server_cert,
        &edit_of(&receiver, Some(&native), "after"),
        now,
    );
    let refused = match read_only {
        Ok(message) => take(&mut receiver, message, now).unwrap_err().reason,
        Err(refusal) => format!("{refusal:?}"),
    };
    assert!(refused.contains("not granted"), "{refused}");
    assert_eq!(opened_value(&receiver), "\"kept\"", "never applied");
}

/// The app whose records are the workspace's folder, and the record of its tree.
const FILES: &str = tilo_app_id::apps::FILE_EXPLORER;
const FILES_RECORD: &str = "files-tree";

/// The fixture's workspace, its folder's tree kept beside the test record.
fn seeded_with_files() -> Seeded {
    seeded_with_files_holding(&[])
}

/// [`seeded_with_files`], with `more` devices on the workspace's roster too.
fn seeded_with_files_holding(more: &[DeviceCert]) -> Seeded {
    let (a, ac, b, bc, now) = fixtures();
    let roster: Vec<_> = [ac.clone(), bc.clone()]
        .into_iter()
        .chain(more.iter().cloned())
        .collect();
    let mut peer = StatePeer::new(
        WORKSPACE,
        ac.clone(),
        roster.clone(),
        RevocationList::new(),
        now,
    )
    .unwrap();
    let mut doc = AutoCommit::new();
    doc.put(ROOT, "value", "seed").unwrap();
    doc.commit_edit("fixture", "value", &ac.user_public_key);
    crate::fixture::found(
        &mut peer,
        (&a, &ac),
        &roster,
        vec![crate::fixture::document(
            FILES,
            FILES_RECORD,
            collab_types::FILES_TREE_KIND,
            doc.save(),
        )],
        now,
    );
    (peer, a, ac, b, bc, now)
}

/// The workspace's `open` of Files given `argument`, as `cert`'s device signed it.
fn files_open(
    argument: &serde_json::Value,
    cert: &DeviceCert,
    key: &SigningKey,
    now: SystemTime,
) -> InvokeRequest {
    let mut request = InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: tilo_actions::remote::workspace_provider(WORKSPACE),
            address: ActionAddress::new(
                format!(
                    "{}{FILES}",
                    tilo_actions::remote::APPLICATION_RESOURCE_PREFIX
                ),
                tilo_actions::remote::APPLICATION_OPEN_ACTION,
            ),
        },
        argument: InvokeArgument::Json(argument.as_object().cloned().unwrap()),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    request.signed = Some(Box::new(
        sign_invocation_now(WORKSPACE, &request, cert, key, now_ns(now)).unwrap(),
    ));
    request
}

/// The change of the workspace's tree a host makes for `request`: the tree's verbs `verbs`,
/// done for `invoker`, keeping the request as its caller signed it.
fn tree_change(
    request: &InvokeRequest,
    invoker: tilo_actions::ActionInvoker,
    verbs: &[&'static str],
) -> ActionContext {
    let kind = collab_types::FILES_TREE_KIND;
    let did = |verb: &str| {
        Did::Verb(tilo_actions::VerbCall::new(
            tilo_actions::ActionKey::new(FILES, kind, verb),
            [],
        ))
    };
    let what = match verbs {
        [verb] => did(verb),
        verbs => Did::Group(tilo_actions::GroupOf {
            members: verbs.iter().map(|verb| did(verb)).collect(),
            count: u32::try_from(verbs.len()).unwrap(),
            distinct: verbs.iter().map(|verb| did(verb)).collect(),
        }),
    };
    ActionContext {
        what: Some(what),
        invoker: Some(invoker),
        source_invocation: Some(request.invocation),
        signed: SignedCall::of(request).map(Box::new),
        ..ActionContext::for_resource(FILES_RECORD, kind, "Files")
    }
}

/// The write of the tree change `context` by `signer`'s device, as a peer sends it.
fn tree_written(
    copy: &StatePeer,
    signer: &SigningKey,
    context: &ActionContext,
    value: &str,
    now: SystemTime,
) -> NeighbourMsg {
    let mut envelope = unsigned_commit_at(
        copy,
        (FILES, FILES_RECORD),
        signer,
        &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
        value,
        now,
    );
    collab_types::sign_op(&mut envelope, signer).unwrap();
    document_message_at((FILES, FILES_RECORD), envelope)
}

fn tree_value(peer: &StatePeer) -> String {
    AutoCommit::load(&peer.document(FILES, FILES_RECORD).unwrap())
        .unwrap()
        .get(ROOT, "value")
        .unwrap()
        .unwrap()
        .0
        .to_string()
}

/// The workspace's lasting grant letting the agent `id` of `person` write the folder's files,
/// written by the owner's device `authority`.
fn grant_agent_files(
    peer: &mut StatePeer,
    authority: &SigningKey,
    id: &str,
    person: &str,
    now: SystemTime,
) {
    peer.governance_mut()
        .put_member_grants(
            &[tilo_action_policy::Grant::new(
                format!("{id}-files"),
                tilo_action_policy::Grantee::agent(id, person),
                tilo_action_policy::TreePath::workspace(WORKSPACE).app(FILES),
                tilo_action_types::KindSet::READ_UNDOABLE,
                tilo_action_policy::Answer::Allow,
                tilo_action_policy::Grantee::person(person),
            )],
            authority,
            now,
        )
        .unwrap();
}

tilo_test_env::scenario! {
    fn a_put_into_the_workspaces_folder_carries_the_open_its_caller_signed;

    phase the_tree_change_of_a_signed_open_given_content_is_admitted;
    {
        let (mut receiver, a, ac, b, _bc, now) = seeded_with_files();
        // The person asked their device to put two files into a new folder; the device that
        // keeps the tree made it as one change of the tree, and another replica takes it in.
        let request = files_open(
            &serde_json::json!({"files": [
                {"content": "tilo.content:aa", "name": "a.md", "dir": "Inbox"},
                {"content": "tilo.content:bb", "name": "b.md", "dir": "Inbox"},
            ]}),
            &ac,
            &a,
            now,
        );
        let context = tree_change(&request, caller_invoker(&ac), &["new-folder", "new-file"]);
        let message = tree_written(&receiver, &b, &context, "put", now);
        take(&mut receiver, message, now).expect("the person signed the open the change keeps");
        assert!(tree_value(&receiver).contains("put"), "{}", tree_value(&receiver));
    }

    phase a_tampered_argument_or_another_signer_is_refused;
    {
        let (mut receiver, a, ac, b, _bc, now) = seeded_with_files();
        let request = files_open(
            &serde_json::json!({"content": "tilo.content:aa", "name": "a.md"}),
            &ac,
            &a,
            now,
        );
        // The host kept other content than the person signed for.
        let mut tampered = tree_change(&request, caller_invoker(&ac), &["new-file"]);
        tampered.signed.as_mut().unwrap().argument = Some(InvokeArgument::Json(
            serde_json::json!({"content": "tilo.content:ff", "name": "a.md"})
                .as_object()
                .cloned()
                .unwrap(),
        ));
        let message = tree_written(&receiver, &b, &tampered, "tampered", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("arguments"), "{}", refused.reason);

        // Another member signed the open, and the change names the owner as having asked.
        let (key, cert, _person) = add_member_with(&mut receiver, &a, now, 31, 32);
        let request = files_open(
            &serde_json::json!({"content": "tilo.content:aa", "name": "a.md"}),
            &cert,
            &key,
            now,
        );
        let misnamed = tree_change(&request, caller_invoker(&ac), &["new-file"]);
        let message = tree_written(&receiver, &b, &misnamed, "misnamed", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("does not name"), "{}", refused.reason);
        assert!(tree_value(&receiver).contains("seed"), "never applied: {}", tree_value(&receiver));
    }

    phase an_open_naming_no_content_or_a_verb_no_put_takes_is_refused;
    {
        let (mut receiver, a, ac, b, _bc, now) = seeded_with_files();
        // A plain open of the app, which starts it, changes no file.
        let plain = files_open(&serde_json::json!({}), &ac, &a, now);
        let context = tree_change(&plain, caller_invoker(&ac), &["new-file"]);
        let message = tree_written(&receiver, &b, &context, "plain", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("another action"), "{}", refused.reason);
        // A put moves nothing to the trash.
        let put = files_open(
            &serde_json::json!({"content": "tilo.content:aa", "name": "a.md"}),
            &ac,
            &a,
            now,
        );
        let context = tree_change(&put, caller_invoker(&ac), &["new-file", "trash"]);
        let message = tree_written(&receiver, &b, &context, "trashed", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("another action"), "{}", refused.reason);
        assert!(tree_value(&receiver).contains("seed"), "never applied: {}", tree_value(&receiver));
    }

    phase an_agents_put_is_the_call_its_own_key_signed;
    {
        let (_, _, _, _, now) = fixtures();
        let root = SigningKey::from_bytes(&[1; 32]);
        let workspace_id = *crate::join::WorkspaceId::parse(WORKSPACE)
            .unwrap()
            .as_uuid()
            .as_bytes();
        // A key of the person's agent, certified by their root for that agent by its id.
        let agent_key = |seed: u8, id: &str| {
            let key = SigningKey::from_bytes(&[seed; 32]);
            let cert = labelled_with(
                &root,
                &key,
                id,
                DeviceCapabilities::agent_grant(tilo_user_identity::AgentScope::agent_in(
                    workspace_id,
                    id,
                )),
                now_ns(now) - 1,
                Some(now_ns(now) + 3_600_000_000_000),
            );
            (key, cert)
        };
        let (scribe_key, scribe) = agent_key(41, "scribe");
        let (stray_key, stray) = agent_key(42, "stray");
        let (mut receiver, a, _ac, b, bc, now) =
            seeded_with_files_holding(&[scribe.clone(), stray.clone()]);
        let owner = hex::encode(bc.user_public_key);
        // The workspace lets the scribe write the folder's files, as it grants an agent any
        // action, and keeps the stray from them.
        grant_agent_files(&mut receiver, &a, "scribe", &owner, now);
        receiver
            .governance_mut()
            .put_member_grants(
                &[tilo_action_policy::Grant::new(
                    "stray-files",
                    tilo_action_policy::Grantee::agent("stray", owner.as_str()),
                    tilo_action_policy::TreePath::workspace(WORKSPACE).app(FILES),
                    tilo_action_types::KindSet::UNDOABLE,
                    tilo_action_policy::Answer::Deny,
                    tilo_action_policy::Grantee::person(owner.as_str()),
                )],
                &a,
                now,
            )
            .unwrap();
        let agent = |id: &str| {
            tilo_actions::ActionInvoker::admitted(
                &tilo_member_types::Acting::agent(id, owner.as_str())
                    .acting_for(tilo_member_types::Acting::person(owner.as_str())),
            )
        };
        let put = |cert: &DeviceCert, key: &SigningKey| {
            files_open(
                &serde_json::json!({"content": "tilo.content:aa", "name": "a.md"}),
                cert,
                key,
                now,
            )
        };
        // The agent signed the open with its own key; the device that keeps the tree made the
        // change, and every replica decides it by that agent's grants.
        let own = tree_change(&put(&scribe, &scribe_key), agent("scribe"), &["new-file"]);
        let message = tree_written(&receiver, &b, &own, "own", now);
        take(&mut receiver, message, now).expect("the agent signed the open with its own key");
        assert!(tree_value(&receiver).contains("own"), "{}", tree_value(&receiver));
        // Another agent of the same person, which the workspace never let write its files, is
        // refused though it signed its own open.
        let ungranted = tree_change(&put(&stray, &stray_key), agent("stray"), &["new-file"]);
        let message = tree_written(&receiver, &b, &ungranted, "stray", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("not granted"), "{}", refused.reason);
        // The other agent's key signs no call of the granted agent's.
        let borrowed = tree_change(&put(&stray, &stray_key), agent("scribe"), &["new-file"]);
        let message = tree_written(&receiver, &b, &borrowed, "borrowed", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("does not name"), "{}", refused.reason);
        // The host kept other content than the agent signed for.
        let mut tampered = own;
        tampered.signed.as_mut().unwrap().argument = Some(InvokeArgument::Json(
            serde_json::json!({"content": "tilo.content:ff", "name": "a.md"})
                .as_object()
                .cloned()
                .unwrap(),
        ));
        let message = tree_written(&receiver, &b, &tampered, "tampered", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("arguments"), "{}", refused.reason);
        // The device that keeps the records signs no agent's put for it: an agent asking under
        // no key of its own puts nothing.
        let mut carried = tree_change(&put(&bc, &b), agent("scribe"), &["new-file"]);
        carried.signed.as_mut().unwrap().argument = None;
        let message = tree_written(&receiver, &b, &carried, "carried", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(
            refused.reason.contains("without its own certified key"),
            "{}",
            refused.reason
        );
        assert!(tree_value(&receiver).contains("own"), "{}", tree_value(&receiver));
    }

    phase a_put_outside_the_callers_grants_is_refused;
    {
        let (mut receiver, a, _ac, b, _bc, now) = seeded_with_files();
        let (key, cert, person) = add_member_with(&mut receiver, &a, now, 31, 32);
        receiver
            .governance_mut()
            .set_member_role(person, crate::join::Role::Viewer, &a, now)
            .unwrap();
        // A member who may only read the workspace signed the open: the change is decided by
        // their own grants on the tree's verbs, and they may make no file.
        let request = files_open(
            &serde_json::json!({"content": "tilo.content:aa", "name": "a.md"}),
            &cert,
            &key,
            now,
        );
        let context = tree_change(&request, caller_invoker(&cert), &["new-file"]);
        let message = tree_written(&receiver, &b, &context, "viewer's", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains("not granted"), "{}", refused.reason);
        assert!(tree_value(&receiver).contains("seed"), "never applied: {}", tree_value(&receiver));
    }
}

/// What a person's press in `APP`'s window keeps on a write of the app's records: the act their
/// device `cert` signed at `at`, with no verb, as a store's write keeps it.
fn pressed(cert: &DeviceCert, key: &SigningKey, at: SystemTime) -> ActionContext {
    let act = serde_json::json!({"key": "save", "event": "press"});
    let call = tilo_server_protocol::invocation::sign_act_now(
        (WORKSPACE, APP),
        act.as_object().unwrap().clone(),
        cert,
        key,
        now_ns(at),
    )
    .unwrap();
    ActionContext {
        invoker: Some(caller_invoker(cert)),
        source_invocation: Some(call.signed.statement().invocation),
        signed: Some(Box::new(call)),
        ..ActionContext::default()
    }
}

/// A press covers a change written within thirty minutes of it, by the time the change's own
/// envelope says it was written, not the time it arrives: one dated two minutes ahead of the
/// receiver's clock, thirty-one minutes after the press, is refused, though the press is only
/// twenty-nine minutes old where it arrives.
#[test]
fn a_press_covers_what_its_envelope_dates_within_thirty_minutes() {
    let minute = std::time::Duration::from_secs(60);
    {
        let (mut receiver, a, ac, b, _bc, now) = seeded_with(RevocationList::new());
        let context = pressed(&ac, &a, now - 29 * minute);
        let message = written(&receiver, &b, &context, "in time", now);
        take(&mut receiver, message, now).expect("written twenty-nine minutes after the press");
        assert!(value(&receiver).contains("in time"));
    }
    {
        let (mut receiver, a, ac, b, _bc, now) = seeded_with(RevocationList::new());
        let context = pressed(&ac, &a, now - 29 * minute);
        let message = written(&receiver, &b, &context, "late", now + 2 * minute);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(
            refused.reason.contains("freshness window"),
            "{}",
            refused.reason
        );
        assert!(
            value(&receiver).contains("seed"),
            "never applied: {}",
            value(&receiver)
        );
    }
}

/// The history entry a device stamps for `acting` (its own device `cert` and `key`), with no
/// call anyone signed for it: what a run its device started by itself, or a scheduled one,
/// writes.
fn unasked(
    (cert, key): (&DeviceCert, &SigningKey),
    acting: &Acting,
    now: SystemTime,
) -> ActionContext {
    let mut context = caller_context(
        tilo_actions::ActionInvoker::admitted(acting),
        cert,
        key,
        now,
    );
    context.signed = None;
    context
}

/// The workspace's files, as their tree's app and kind name them.
const FILES_APP_ID: &str = tilo_app_id::apps::FILE_EXPLORER;
const FILES_TREE_KIND: &str = collab_types::FILES_TREE_KIND;

/// The verb `nightly`'s one step takes on the record.
const STEP_VERB: &str = "stamp";

/// The rules a shortcut saved with them runs within: anything in `app`.
fn rules_of(app: &str) -> Vec<tilo_action_policy::Rule> {
    vec![tilo_action_policy::Rule::new(
        tilo_action_policy::TreePath::workspace(WORKSPACE).app(app),
        tilo_action_types::KindSet::ALL,
        tilo_action_policy::Answer::Allow,
    )]
}

/// `nightly`, a shortcut whose one step takes the verb `step` on the record, run within
/// `grant`.
fn nightly(
    step: tilo_actions::ActionKey,
    grant: Vec<tilo_action_policy::Rule>,
) -> tilo_automation::Shortcut {
    let mut nightly = crate::owner::testing::shortcut("nightly");
    nightly.steps = vec![tilo_automation::Step {
        id: "stamp".into(),
        on_error: tilo_automation::StepPolicy::default(),
        kind: tilo_automation::StepKind::Invoke {
            action: step,
            resource: tilo_automation::Selector::Fixed(RECORD.into()),
            args: std::collections::BTreeMap::new(),
            appearance: None,
        },
    }];
    nightly.grant = grant;
    nightly
}

/// The verb of [`STEP_VERB`] on the record's kind.
fn step_verb() -> tilo_actions::ActionKey {
    tilo_actions::ActionKey::new(APP, KIND, STEP_VERB)
}

/// The owner's `nightly`, a shortcut whose one step takes [`STEP_VERB`] on the record within
/// the app, saved from the owner's device `cert` (`key`).
fn save_nightly(
    receiver: &mut StatePeer,
    (cert, key): (&DeviceCert, &SigningKey),
    now: SystemTime,
) {
    let workspace = receiver.workspace_id().to_owned();
    let mut shortcut = nightly(step_verb(), rules_of(APP));
    crate::workspace::sign_saved_shortcut(&workspace, &mut shortcut, cert, key).unwrap();
    save(receiver, (cert, key), shortcut, now);
}

/// `shortcut`, signed already, saved in the workspace from the device `cert` (`key`).
fn save(
    receiver: &mut StatePeer,
    (cert, key): (&DeviceCert, &SigningKey),
    shortcut: tilo_automation::Shortcut,
    now: SystemTime,
) {
    assert_eq!(
        receiver.workspace_mut().apply_shortcut_change(
            cert,
            &tilo_automation::ShortcutChange::Save(Box::new(shortcut)),
            key,
            now,
        ),
        Ok(true)
    );
}

/// A run of `nightly` for the person whose device `cert` is.
fn nightly_for(cert: &DeviceCert) -> Acting {
    Acting::automation("nightly").acting_for(Acting::person(hex::encode(cert.user_public_key)))
}

/// `context` taking the verb `verb` of the record.
fn run_step(mut context: ActionContext, verb: &str) -> ActionContext {
    context.what = Some(Did::Verb(tilo_actions::VerbCall::new(
        tilo_actions::ActionKey::new(APP, KIND, verb),
        [],
    )));
    context
}

/// `context` taking a field edit of the record and nothing beside it.
fn run_editing(mut context: ActionContext) -> ActionContext {
    context.what = Some(Did::Edit(FieldEdit {
        ty: KIND.into(),
        field: "value".into(),
        path: vec![PathStep::Field("value".into())],
        op: EditOp::Set,
        old: None,
        new: None,
        args: std::collections::BTreeMap::new(),
    }));
    context
}

/// `context` taking the verb `step` and, in the same change, a field edit of the record: what
/// an action that records the fields it sets writes.
fn run_step_editing(mut context: ActionContext, step: tilo_actions::ActionKey) -> ActionContext {
    let verb = Did::Verb(tilo_actions::VerbCall::new(step, []));
    let edit = Did::Edit(FieldEdit {
        ty: KIND.into(),
        field: "value".into(),
        path: vec![PathStep::Field("value".into())],
        op: EditOp::Set,
        old: None,
        new: None,
        args: std::collections::BTreeMap::new(),
    });
    context.what = Some(Did::Group(tilo_actions::GroupOf {
        members: vec![verb.clone(), edit.clone()],
        count: 2,
        distinct: vec![verb, edit],
    }));
    context
}

/// The write of `context` by `signer`'s device, naming the governance `heads` it was made
/// under, as every device's write names it.
fn written_under(
    copy: &StatePeer,
    signer: &SigningKey,
    context: &ActionContext,
    (value, heads): (&str, &[[u8; 32]]),
    now: SystemTime,
) -> NeighbourMsg {
    let message = context.entry_in(&automerge::AutoCommit::new()).unwrap();
    let mut envelope = unsigned_commit(copy, signer, &message, value, now).with_governance(heads);
    collab_types::sign_op(&mut envelope, signer).unwrap();
    document_message(envelope)
}

/// Another member's device, which the workspace's governance (the owner's device `owner`, by
/// the founder's `founder`) names as keeping it and running its members' work.
fn allowed_host(
    receiver: &mut StatePeer,
    (founder, owner): (&SigningKey, &SigningKey),
    now: SystemTime,
) -> (SigningKey, DeviceCert) {
    let (key, cert, _) = add_member_with(receiver, founder, now, 31, 32);
    name_host(receiver, (&key, &cert), owner, true, now);
    (key, cert)
}

/// The address the host `cert` signs with `key`, saying it runs the workspace's work and, when
/// `members`, its members' too, as the owner's device `owner` names it in the governance.
fn name_host(
    receiver: &mut StatePeer,
    (key, cert): (&SigningKey, &DeviceCert),
    owner: &SigningKey,
    members: bool,
    now: SystemTime,
) {
    let hint = address((key, cert), members);
    assert!(
        receiver
            .governance_mut()
            .author_keeping_device(&hint, owner, now)
            .unwrap()
    );
}

/// The address the host `cert` signs with `key`, saying it runs the workspace's work and, when
/// `members`, its members' too. Signed as the host signed it while its certificate was current,
/// whatever the clock of the test reads.
fn address(host: (&SigningKey, &DeviceCert), members: bool) -> crate::join::TransportHint {
    address_with(host, |hint| hint.takes_members_work = members)
}

/// [`address`], `edit`ed before it is signed.
fn address_with(
    (key, cert): (&SigningKey, &DeviceCert),
    edit: impl FnOnce(&mut tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1),
) -> crate::join::TransportHint {
    let workspace = tilo_server_protocol::WorkspaceId::parse(WORKSPACE).unwrap();
    let mut hint = tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1 {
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
    edit(&mut hint);
    tilo_workspace_join::sign_transport_hint(
        tilo_workspace_join::TRANSPORT_IROH_WORKSPACE_HOST_ENDPOINT_ADDR_V1,
        serde_json::to_string(&hint).unwrap(),
        cert.clone(),
        cert.device_public_key,
        key,
    )
    .unwrap()
}

tilo_test_env::scenario! {
    fn software_names_another_person_only_by_their_call_or_their_saved_automation;

    phase another_members_device_signing_a_bot_for_the_owner_is_refused;
    {
        let (mut receiver, a, _ac, _b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert, _) = add_member_with(&mut receiver, &a, now, 31, 32);
        let owner = hex::encode(bc.user_public_key);
        for acting in [
            Acting::bot("b").acting_for(Acting::person(owner.clone())),
            Acting::automation("never-saved").acting_for(Acting::person(owner)),
        ] {
            let context = unasked((&cert, &key), &acting, now);
            let message = written(&receiver, &key, &context, "as the owner", now);
            let taken = take(&mut receiver, message, now);
            let refused = taken.expect_err(&format!("{acting:?} is refused"));
            assert!(
                refused.reason.contains("not granted")
                    || refused.reason.contains(crate::RunRefused::NotSaved.reason()),
                "{acting:?}: {}",
                refused.reason
            );
            assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
        }
    }

    phase another_members_device_stamping_the_owners_shortcut_is_refused;
    {
        // A device that merely keeps the workspace runs none of the owner's shortcuts.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert, _) = add_member_with(&mut receiver, &a, now, 31, 32);
        save_nightly(&mut receiver, (&bc, &b), now);
        let run = nightly_for(&bc);
        let context = run_step(unasked((&cert, &key), &run, now), STEP_VERB);
        let message = written(&receiver, &key, &context, "nightly ran", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::WrongDevice.reason()), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase the_scheduled_run_on_an_allowed_host_is_admitted;
    {
        // A device the workspace names as running its work runs the owner's `nightly` on its
        // schedule, with no call anyone signed.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        save_nightly(&mut receiver, (&bc, &b), now);
        let run = nightly_for(&bc);
        let context = run_step(unasked((&cert, &key), &run, now), STEP_VERB);
        let message = written(&receiver, &key, &context, "nightly ran", now);
        take(&mut receiver, message, now).expect("the run is its saver's own");
        assert!(value(&receiver).contains("nightly ran"), "{}", value(&receiver));
        // Sealed, the run is decided by its claims alike.
        let (message, _) = sealed(
            &receiver,
            &key,
            &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
            "nightly sealed",
            now,
        );
        take(&mut receiver, message, now).expect("the sealed run is its saver's own");
        // The same run named for a person who did not save it is refused.
        let (_, _, third) = add_member_with(&mut receiver, &a, now, 33, 34);
        let other = Acting::automation("nightly").acting_for(Acting::person(hex::encode(third)));
        let context = run_step(unasked((&cert, &key), &other, now), STEP_VERB);
        let message = written(&receiver, &key, &context, "for a third", now);
        assert!(take(&mut receiver, message, now).is_err());
    }

    phase the_owners_host_writing_a_verb_outside_the_shortcuts_steps_is_refused;
    {
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        save_nightly(&mut receiver, (&bc, &b), now);
        let run = nightly_for(&bc);
        for context in [
            run_step(unasked((&cert, &key), &run, now), "wipe"),
            // An edit naming no verb takes no step.
            unasked((&cert, &key), &run, now),
        ] {
            let message = written(&receiver, &key, &context, "outside", now);
            let refused = take(&mut receiver, message, now).unwrap_err();
            assert!(refused.reason.contains(crate::RunRefused::OutsideSteps.reason()), "{}", refused.reason);
        }
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_host_the_owner_excluded_is_refused;
    {
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        save_nightly(&mut receiver, (&bc, &b), now);
        let exclude = crate::workspace_membership::WorkspaceMembershipCommand::Member {
            change: tilo_action_policy::Change::SetDeviceWork {
                person: hex::encode(bc.user_public_key),
                device: hex::encode(cert.device_public_key),
                runs: false,
            },
        };
        receiver
            .workspace_mut()
            .apply_workspace_membership_command(&bc, &exclude, &b, now)
            .unwrap();
        let run = nightly_for(&bc);
        let context = run_step(unasked((&cert, &key), &run, now), STEP_VERB);
        let message = written(&receiver, &key, &context, "nightly ran", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::Excluded.reason()), "{}", refused.reason);
    }

    phase a_host_whose_person_stopped_taking_members_work_is_refused;
    {
        // The host's person switches its work setting to their own devices: it signs its address
        // again without the members' work, and the owner's next run from it is refused.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        save_nightly(&mut receiver, (&bc, &b), now);
        let run = nightly_for(&bc);
        let context = run_step(unasked((&cert, &key), &run, now), STEP_VERB);
        let message = written(&receiver, &key, &context, "nightly ran", now);
        take(&mut receiver, message, now).expect("a host that takes members' work runs it");
        name_host(&mut receiver, (&key, &cert), &b, false, now);
        let message = written(&receiver, &key, &context, "nightly again", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::WrongDevice.reason()), "{}", refused.reason);
        assert!(!value(&receiver).contains("nightly again"), "{}", value(&receiver));
    }

    phase a_shortcut_an_agent_saved_runs_only_through_that_agent;
    {
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        let workspace = *uuid::Uuid::parse_str(WORKSPACE).unwrap().as_bytes();
        let grant_key = SigningKey::from_bytes(&[41; 32]);
        let grant = labelled_with(
            &crate::fixture::key(1),
            &grant_key,
            "An agent's grant",
            DeviceCapabilities::agent_grant(tilo_user_identity::AgentScope::agent_in(
                workspace, "scout",
            )),
            now_ns(now),
            Some(now_ns(now) + tilo_user_identity::MAX_AGENT_GRANT_LIFETIME_NS),
        );
        let mut shortcut = nightly(step_verb(), rules_of(APP));
        crate::workspace::sign_saved_shortcut_as_agent(
            WORKSPACE, &mut shortcut, "scout", &grant, &grant_key,
        )
        .unwrap();
        save(&mut receiver, (&bc, &b), shortcut, now);
        // The run names its saver's person but not the agent that saved it.
        let context = run_step(unasked((&cert, &key), &nightly_for(&bc), now), STEP_VERB);
        let message = written(&receiver, &key, &context, "without the agent", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::NoAgent.reason()), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_run_beyond_its_shortcuts_rules_is_refused_in_the_clear_and_sealed;
    {
        // The shortcut's saved rules reach another app only: its own step is beyond them.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        let mut shortcut = nightly(step_verb(), rules_of("elsewhere.app"));
        crate::workspace::sign_saved_shortcut(WORKSPACE, &mut shortcut, &bc, &b).unwrap();
        save(&mut receiver, (&bc, &b), shortcut, now);
        let context = run_step(unasked((&cert, &key), &nightly_for(&bc), now), STEP_VERB);
        let message = written(&receiver, &key, &context, "beyond the rules", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::BeyondRules.reason()), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
        let (message, _) = sealed(
            &receiver,
            &key,
            &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
            "beyond sealed",
            now,
        );
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::BeyondRules.reason()), "{}", refused.reason);
    }

    phase a_runs_field_edits_of_a_record_its_rules_do_not_reach_are_refused_in_the_clear_and_sealed;
    {
        // The shortcut's saved rules reach one other record of the kind: field edits of this
        // one, with no verb beside them, are beyond them.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        let other = vec![tilo_action_policy::Rule::new(
            tilo_action_policy::TreePath::workspace(WORKSPACE)
                .app(APP)
                .kind(KIND)
                .resource("another-record"),
            tilo_action_types::KindSet::ALL,
            tilo_action_policy::Answer::Allow,
        )];
        let mut shortcut = nightly(step_verb(), other);
        crate::workspace::sign_saved_shortcut(WORKSPACE, &mut shortcut, &bc, &b).unwrap();
        save(&mut receiver, (&bc, &b), shortcut, now);
        let context = run_editing(unasked((&cert, &key), &nightly_for(&bc), now));
        let message = written(&receiver, &key, &context, "edited elsewhere", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::BeyondRules.reason()), "{}", refused.reason);
        let (message, _) = sealed(
            &receiver,
            &key,
            &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
            "edited elsewhere sealed",
            now,
        );
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::BeyondRules.reason()), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_runs_field_edits_with_no_step_verb_beside_them_are_refused;
    {
        // Within the rules and on the step's own record, field edits alone take no step.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        save_nightly(&mut receiver, (&bc, &b), now);
        let context = run_editing(unasked((&cert, &key), &nightly_for(&bc), now));
        let message = written(&receiver, &key, &context, "edited alone", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::OutsideSteps.reason()), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_run_editing_what_no_step_takes_is_refused_in_the_clear_and_sealed;
    {
        // The step's verb is on another kind than the record's: the run's field edit of the
        // record is a step of nothing, beside a verb that is one.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        let step = tilo_actions::ActionKey::new(APP, "stamps", STEP_VERB);
        let mut shortcut = nightly(step.clone(), rules_of(APP));
        crate::workspace::sign_saved_shortcut(WORKSPACE, &mut shortcut, &bc, &b).unwrap();
        save(&mut receiver, (&bc, &b), shortcut, now);
        let context = run_step_editing(unasked((&cert, &key), &nightly_for(&bc), now), step);
        let message = written(&receiver, &key, &context, "edited too", now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::OutsideSteps.reason()), "{}", refused.reason);
        let (message, _) = sealed(
            &receiver,
            &key,
            &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
            "edited sealed",
            now,
        );
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::OutsideSteps.reason()), "{}", refused.reason);
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }

    phase a_step_whose_action_records_its_field_edits_runs_in_the_clear_and_sealed;
    {
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        save_nightly(&mut receiver, (&bc, &b), now);
        let context = run_step_editing(unasked((&cert, &key), &nightly_for(&bc), now), step_verb());
        let message = written(&receiver, &key, &context, "stamped and set", now);
        take(&mut receiver, message, now).expect("the step's own edits are the step");
        assert!(value(&receiver).contains("stamped and set"), "{}", value(&receiver));
        // A server keeping the workspace sealed decides it by the claims alike.
        let (message, _) = sealed(
            &receiver,
            &key,
            &context.entry_in(&automerge::AutoCommit::new()).unwrap(),
            "sealed set",
            now,
        );
        take(&mut receiver, message, now).expect("the sealed step's edits are the step");
    }

    phase a_run_arriving_before_its_shortcut_waits_for_it;
    {
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        let had = receiver.workspace_heads().unwrap();
        let mut host = receiver.clone();
        save_nightly(&mut host, (&bc, &b), now);
        let context = run_step(unasked((&cert, &key), &nightly_for(&bc), now), STEP_VERB);
        let heads = host.governance_heads().unwrap();
        let message = written_under(&host, &key, &context, ("ran early", &heads), now);
        take(&mut receiver, message, now).expect("a run of a shortcut on its way waits");
        assert!(value(&receiver).contains("seed"), "not yet: {}", value(&receiver));
        receiver
            .receive_from(
                TransportOrigin::ServerDelta(bc.device_public_key),
                NeighbourMsg::SyncResp {
                    changes: host.workspace_changes_since(&had),
                    workspace: receiver.workspace_id().to_owned(),
                },
                now,
            )
            .unwrap();
        assert!(value(&receiver).contains("ran early"), "{}", value(&receiver));
    }

    phase a_shortcut_deleted_later_refuses_no_run_made_before;
    {
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        save_nightly(&mut receiver, (&bc, &b), now);
        let saved = receiver.governance_heads().unwrap();
        assert_eq!(
            receiver.workspace_mut().apply_shortcut_change(
                &bc,
                &tilo_automation::ShortcutChange::Delete("nightly".into()),
                &b,
                now,
            ),
            Ok(true)
        );
        let context = run_step(unasked((&cert, &key), &nightly_for(&bc), now), STEP_VERB);
        let message = written_under(&receiver, &key, &context, ("ran before", &saved), now);
        take(&mut receiver, message, now).expect("a run made while it was saved stands");
        assert!(value(&receiver).contains("ran before"), "{}", value(&receiver));
        let deleted = receiver.governance_heads().unwrap();
        let message = written_under(&receiver, &key, &context, ("ran after", &deleted), now);
        let refused = take(&mut receiver, message, now).unwrap_err();
        assert!(refused.reason.contains(crate::RunRefused::NotSaved.reason()), "{}", refused.reason);
    }

    phase a_hosts_address_is_judged_at_the_time_of_the_run;
    {
        // The host's certificate lasts an hour past the run's time, and is long expired by the
        // clock of whoever reads the run now: the address it signed is judged at the run's
        // time, as every device judging that run judges it.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let key = crate::fixture::key(32);
        let hour = std::time::Duration::from_secs(3600);
        let cert = labelled_with(
            &crate::fixture::key(31),
            &key,
            "host",
            DeviceCapabilities::member(),
            1,
            Some(now_ns(now + hour)),
        );
        assert!(crate::fixture::join(&mut receiver, &a, (&key, &cert), 32, now));
        name_host(&mut receiver, (&key, &cert), &b, true, now);
        save_nightly(&mut receiver, (&bc, &b), now);
        let context = run_step(unasked((&cert, &key), &nightly_for(&bc), now), STEP_VERB);
        let message = written(&receiver, &key, &context, "within the hour", now);
        take(&mut receiver, message, now).expect("a host the run's time finds certified");
        assert!(value(&receiver).contains("within the hour"), "{}", value(&receiver));
        // Written after the certificate expired, the run is refused.
        let later = now + hour * 2;
        let context = run_step(unasked((&cert, &key), &nightly_for(&bc), later), STEP_VERB);
        let message = written(&receiver, &key, &context, "past the hour", later);
        assert!(
            receiver
                .receive_from(TransportOrigin::ServerDelta(*key.verifying_key().as_bytes()), message, later)
                .is_err()
        );
        assert!(!value(&receiver).contains("past the hour"), "{}", value(&receiver));
    }

    phase a_file_shortcut_within_its_rules_runs;
    {
        // A shortcut whose step writes to the workspace's files, saved with rules over the file
        // tree as the published tree names it: a file action its host signs, on the record every
        // receiver judges it on, is the step.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (_key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        let tree = collab_types::receipt::published_resource(&collab_types::person_document_id(
            FILES_TREE_KIND,
        ));
        let write = tilo_actions::ActionKey::new(FILES_APP_ID, FILES_TREE_KIND, "write");
        let mut shortcut = nightly(
            write.clone(),
            vec![tilo_action_policy::Rule::new(
                tilo_action_policy::TreePath::workspace(WORKSPACE)
                    .app(FILES_APP_ID)
                    .kind(FILES_TREE_KIND)
                    .resource(tree.as_str()),
                tilo_action_types::KindSet::ALL,
                tilo_action_policy::Answer::Allow,
            )],
        );
        if let tilo_automation::StepKind::Invoke { resource, .. } = &mut shortcut.steps[0].kind {
            *resource = tilo_automation::Selector::Fixed(tree.clone());
        }
        crate::workspace::sign_saved_shortcut(WORKSPACE, &mut shortcut, &bc, &b).unwrap();
        save(&mut receiver, (&bc, &b), shortcut, now);
        let takes = [crate::Taken::on_record(
            write,
            &collab_types::person_document_id(FILES_TREE_KIND),
        )];
        let node = tilo_action_policy::TreePath::workspace(WORKSPACE)
            .app(FILES_APP_ID)
            .kind(FILES_TREE_KIND)
            .resource(tree.as_str())
            .action("write");
        let access = receiver.permissions(cert.device_public_key, now).unwrap();
        assert!(receiver.decides_invoked(
            &nightly_for(&bc),
            (&cert.device_public_key, &access),
            &takes,
            (&node, tilo_action_types::ActionKind::Undoable),
            now,
        ) == tilo_action_policy::Answer::Allow);
    }

    phase a_claims_edit_borrows_no_verb_of_another_claim;
    {
        // A signer decides each claim of a write by what it takes alone, as receivers decide
        // each change: a claim of field edits only is no step, beside whatever verb another
        // claim of the same write takes.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (_key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        save_nightly(&mut receiver, (&bc, &b), now);
        let claim = |action| collab_types::claim::ChangeClaim {
            change: [0; 32],
            action,
            units: Vec::new(),
            invoker: None,
            call: None,
        };
        let verb = collab_types::claim::ClaimedAction::Verb {
            action: step_verb(),
            item: None,
        };
        let edit = collab_types::claim::ClaimedAction::Edit {
            kind: KIND.into(),
            path: vec![PathStep::Field("value".into())],
        };
        let node = tilo_action_policy::TreePath::workspace(WORKSPACE)
            .app(APP)
            .kind(KIND)
            .resource(RECORD)
            .action(STEP_VERB);
        let access = receiver.permissions(cert.device_public_key, now).unwrap();
        let decided = |claims: &[&collab_types::claim::ChangeClaim]| {
            receiver.decides_claims_invoked(
                &nightly_for(&bc),
                (&cert.device_public_key, &access),
                (APP, RECORD, claims),
                (&node, tilo_action_types::ActionKind::Undoable),
                now,
            ) == tilo_action_policy::Answer::Allow
        };
        let (verb_claim, edit_claim) = (claim(verb.clone()), claim(edit.clone()));
        let both = claim(collab_types::claim::ClaimedAction::Group(vec![verb, edit]));
        assert!(decided(&[&verb_claim]), "the step's verb");
        assert!(decided(&[&both]), "its verb with the edits it records");
        assert!(
            !decided(&[&verb_claim, &edit_claim]),
            "edits alone in a claim of their own borrow no verb"
        );
    }

    phase a_run_is_decided_within_its_rules_and_its_hosts_own_access;
    {
        // What a file write or an identity's key decides a run by is what admission decides it
        // by: the host's own person may write nothing, so it runs no one's shortcut.
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert) = allowed_host(&mut receiver, (&a, &b), now);
        save_nightly(&mut receiver, (&bc, &b), now);
        let run = nightly_for(&bc);
        let takes = [crate::Taken::Verb {
            action: step_verb(),
            record: Some(RECORD.into()),
        }];
        let node = tilo_action_policy::TreePath::workspace(WORKSPACE)
            .app(APP)
            .kind(KIND)
            .resource(RECORD)
            .action(STEP_VERB);
        let decided = |receiver: &StatePeer| {
            let access = receiver.permissions(cert.device_public_key, now).unwrap();
            receiver.decides_invoked(
                &run,
                (&cert.device_public_key, &access),
                &takes,
                (&node, tilo_action_types::ActionKind::Undoable),
                now,
            ) == tilo_action_policy::Answer::Allow
        };
        assert!(decided(&receiver), "an editor's host runs the owner's step");
        // The shortcut saved again with rules reaching another app only: its step is beyond
        // them.
        let mut narrowed = nightly(step_verb(), rules_of("elsewhere.app"));
        crate::workspace::sign_saved_shortcut(WORKSPACE, &mut narrowed, &bc, &b).unwrap();
        save(&mut receiver, (&bc, &b), narrowed, now);
        assert!(!decided(&receiver), "a run beyond its shortcut's rules is not");
        save_nightly(&mut receiver, (&bc, &b), now);
        assert!(decided(&receiver));
        receiver
            .governance_mut()
            .set_member_role(cert.user_public_key, crate::join::Role::Viewer, &a, now)
            .unwrap();
        assert!(!decided(&receiver), "a viewer's host does not");
        let context = run_step(unasked((&cert, &key), &run, now), STEP_VERB);
        let message = written(&receiver, &key, &context, "as a viewer", now);
        assert!(take(&mut receiver, message, now).is_err());
        assert!(value(&receiver).contains("seed"), "never applied: {}", value(&receiver));
    }
}

tilo_test_env::scenario! {
    fn a_host_signs_its_own_address_again_only_where_its_entry_answers;

    phase a_host_says_where_it_answers_now_and_no_more_whatever_its_role;
    {
        // Its role and work stay as the owner named them: it may run less, and answer elsewhere
        // where every member's device may be sent, until its person revokes it.
        let (mut receiver, a, _ac, b, _bc, now) = seeded_with(RevocationList::new());
        let (key, cert, _) = add_member_with(&mut receiver, &a, now, 31, 32);
        let (other_key, other, _) = add_member_with(&mut receiver, &a, now, 33, 34);
        for host in [(&key, &cert), (&other_key, &other)] {
            name_host(&mut receiver, host, &b, false, now);
        }
        receiver
            .governance_mut()
            .set_member_role(cert.user_public_key, crate::join::Role::Viewer, &a, now)
            .unwrap();
        let at = |relay: &str, packets: &str, socket: &str| {
            address_with((&key, &cert), |hint| {
                let addrs = &mut hint.endpoint_addr.addrs;
                addrs.insert(iroh_base::TransportAddr::Relay(relay.parse().unwrap()));
                addrs.insert(iroh_base::TransportAddr::Ip(socket.parse().unwrap()));
                hint.packet_relay_url = packets.into();
            })
        };
        let (https, plain) = ("https://moved.relay.invalid/", "http://plain.relay.invalid/");
        for (what, word, taken) in [
            ("less work", address_with((&key, &cert), |hint| hint.runs_work = false), true),
            ("its relay and an address anyone dials", at(https, https, "203.0.114.7:7"), true),
            ("another role", address_with((&key, &cert), |hint| (hint.holds_keys, hint.runs_work) = (false, false)), false),
            ("more work", address((&key, &cert), true), false),
            ("another host's entry", address_with((&other_key, &other), |hint| hint.runs_work = false), false),
            ("a loopback address beside its relay", at(https, https, "127.0.0.1:7"), false),
            ("an unspecified address", at(https, https, "0.0.0.0:7"), false),
            ("a relay over plain http", at(plain, plain, "203.0.114.7:7"), false),
            ("a relay none of its own", at(https, plain, "203.0.114.7:7"), false),
        ] {
            let said = receiver.governance_mut().author_own_address(&word, &key, now);
            assert_eq!(said.is_ok(), taken, "{what}: {said:?}");
            // Refused before it is written, but for another device's word its signer cannot say.
            let before = said.is_err_and(|why| why.ends_with("than the workspace names it by"));
            assert!(taken || before || what.starts_with("another host"), "{what}");
            assert_eq!(receiver.governance().keeping_devices().contains(&word), taken, "{what}");
        }
        // Named at a relay over plain http, a host still takes less where it was named.
        let plain_at = |hint: &mut tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1| {
            let relay = iroh_base::TransportAddr::Relay(plain.parse().unwrap());
            hint.endpoint_addr.addrs.insert(relay);
            hint.packet_relay_url = plain.into();
        };
        let entry = address_with((&other_key, &other), plain_at);
        assert!(receiver.governance_mut().author_keeping_device(&entry, &b, now).unwrap());
        let less = address_with((&other_key, &other), |hint| { plain_at(hint); hint.runs_work = false; });
        let said = receiver.governance_mut().author_own_address(&less, &other_key, now);
        assert!(said.is_ok() && receiver.governance().keeping_devices().contains(&less), "{said:?}");
        let mut revoked = RevocationEntry {
            user_public_key: cert.user_public_key,
            revoked_device_public_key: cert.device_public_key,
            revoked_at_ns: cert.issued_at_ns + 1,
            reason: RevocationReason::Compromised,
            signature: [0; 64],
        };
        sign_revocation_entry(&mut revoked, &crate::fixture::key(31)).unwrap();
        assert!(receiver.governance_mut().publish_member_revocations(&[revoked], &b, now).unwrap());
        let again = at(https, https, "203.0.114.8:7");
        assert!(receiver.governance_mut().author_own_address(&again, &key, now).is_err(), "revoked");
    }

    phase a_hosts_word_does_not_undo_its_administrators;
    {
        // Whichever a member's device takes in first: the word, or the owner taking the host out,
        // naming it as a store or renaming it. An address under the host's name that another
        // device signed names no host.
        use automerge::{ReadDoc as _, transaction::Transactable as _};
        let (mut receiver, a, _ac, b, bc, now) = seeded_with(RevocationList::new());
        let (key, cert, _) = add_member_with(&mut receiver, &a, now, 31, 32);
        name_host(&mut receiver, (&key, &cert), &b, false, now);
        let host = cert.device_public_key;
        let since = |from: &StatePeer| -> Vec<Vec<u8>> {
            let heads = receiver.admitted_workspace().unwrap().clone().get_heads();
            let changes = from.admitted_workspace().unwrap().clone().get_changes(&heads);
            changes.into_iter().map(|change| change.raw_bytes().to_vec()).collect()
        };
        let take = |peer: &mut StatePeer, changes: &[Vec<u8>]| {
            let changes = changes.to_vec();
            let message = NeighbourMsg::SyncResp { changes, workspace: WORKSPACE.into() };
            peer.receive_from(crate::fixture::origin(&b), message, now).ok();
        };
        let read = |peer: &StatePeer| {
            let named = peer.governance().keeping_devices();
            named.into_iter().find(|hint| hint.host.device_public_key == host)
        };
        let mut moved = receiver.clone();
        let said = address_with((&key, &cert), |hint| hint.runs_work = false);
        assert_eq!(moved.governance_mut().author_own_address(&said, &key, now), Ok(true));
        let (word, mut taken) = (since(&moved), receiver.clone());
        take(&mut taken, &word);
        assert_eq!(read(&taken), Some(said), "a member's device takes the word in");
        let store = address_with((&key, &cert), |hint| hint.holds_keys = false);
        let renamed = address_with((&key, &cert), |hint| hint.label = "renamed".into());
        let elsewhere = address_with((&key, &cert), |hint| hint.packet_relay_url = "https://named.relay.invalid/".into());
        for (what, kept) in [("taken out", None), ("a store", Some(&store)), ("renamed", Some(&renamed)), ("named elsewhere", Some(&elsewhere))] {
            let mut administrator = receiver.clone();
            let governance = administrator.governance_mut();
            assert!(match kept {
                Some(entry) => governance.author_keeping_device(entry, &b, now),
                None => governance.author_keeping_device_removed(&host, &b, now),
            }
            .unwrap());
            let theirs = since(&administrator);
            let heads = [[&theirs, &word], [&word, &theirs]].map(|order| {
                let mut peer = receiver.clone();
                for changes in order {
                    take(&mut peer, changes);
                }
                assert_eq!(read(&peer).as_ref(), kept, "{what}, in either order");
                peer.admitted_workspace().unwrap().clone().get_heads()
            });
            assert_eq!(heads[0], heads[1], "{what}: two devices hold the same, whatever came first");
        }
        let mut doc = receiver.admitted_workspace().unwrap().clone();
        let hosts = doc.get(automerge::ROOT, crate::state::WORKSPACE_KEEPING_DEVICES_KEY);
        let Some((_, hosts)) = hosts.unwrap() else { panic!("the workspace names its hosts") };
        let forged = address((&b, &bc), false);
        doc.put(&hosts, hex::encode(host), serde_json::to_string(&forged).unwrap()).unwrap();
        assert!(!crate::state::keeping_devices_of(&doc).contains(&forged));
    }
}
