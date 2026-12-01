//! A peer decides every received change by its claim against the record
//! app's surface: the action must be granted to its author, and the change
//! must write only units that action may write.
use std::sync::Arc;

use automerge::transaction::{CommitOptions, Transactable};
use automerge::{AutoCommit, ObjType, ROOT};
use collab_types::claim::ClaimedAction;
use collab_types::{ReceiptSurface, SurfaceSource, Surfaces, UnitPath, WrittenDocument};
use ed25519_dalek::SigningKey;
use tilo_action_types::ActionKind;
use tilo_actions::{
    ActionContext, ActionItem, ActionKey, Did, EditOp, FieldEdit, PathStep, VerbCall,
};
use tilo_user_identity::{DeviceCert, RevocationList};

use crate::join::Role;
use crate::owner::testing::receive;
use crate::{NeighbourMsg, StatePeer, TransportOrigin};

use crate::fixture::{at, member_cert};
const WORKSPACE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const APP: &str = "test.app";
const RECORD: &str = "tab:1";
const KIND: &str = "test";
/// The surface the test record's identity names.
const PINNED: [u8; 32] = [7; 32];

/// The test app's surface: `comment` sits under the comments, writes the
/// record and the comment it names; every field offers edits, an edit of
/// the notes writing the notes' unit alone and any other the record.
struct App;

impl ReceiptSurface for App {
    fn kind(&self) -> &str {
        KIND
    }
    fn verb(&self, action: &str) -> Option<(ActionKind, Option<String>)> {
        match action {
            "comment" => Some((ActionKind::Undoable, Some("comments".into()))),
            // Moderation is the workspace's, not an editor's, as in every app
            // whose surface fields its verbs under `moderation`.
            "moderate" => Some((ActionKind::Undoable, Some("moderation".into()))),
            _ => None,
        }
    }
    fn editable(&self, _: &[PathStep]) -> bool {
        true
    }
    fn footprint(&self, action: &ClaimedAction) -> Vec<UnitPath> {
        match action {
            ClaimedAction::Verb {
                item: Some(item), ..
            } => vec![
                Vec::new(),
                vec![
                    PathStep::Field("comments".into()),
                    PathStep::Item(item.clone()),
                ],
            ],
            ClaimedAction::Edit { path, .. }
                if path.first() == Some(&PathStep::Field("notes".into())) =>
            {
                vec![vec![PathStep::Field("notes".into())]]
            }
            _ => vec![Vec::new()],
        }
    }
}

/// Finds the test app's surface, or none at all (it has not arrived).
struct Source(bool);

impl SurfaceSource for Source {
    fn surface(
        &self,
        _: &WrittenDocument<'_>,
        _: Option<&str>,
        _: Option<&[u8; 32]>,
    ) -> Option<Arc<dyn ReceiptSurface>> {
        self.0.then(|| Arc::new(App) as Arc<dyn ReceiptSurface>)
    }
}

/// A surface like a mailbox's: a send queues work for a device in the
/// outbox, and a device of the workspace settles the entries it carries out.
struct Mailbox;

impl ReceiptSurface for Mailbox {
    fn kind(&self) -> &str {
        KIND
    }
    fn verb(&self, action: &str) -> Option<(ActionKind, Option<String>)> {
        (action == "send").then_some((ActionKind::Outside, None))
    }
    fn editable(&self, _: &[PathStep]) -> bool {
        true
    }
    fn footprint(&self, _: &ClaimedAction) -> Vec<UnitPath> {
        vec![Vec::new()]
    }
    fn outboxes(&self) -> Vec<UnitPath> {
        vec![vec![PathStep::Field("outbox".into())]]
    }
}

/// Finds the mailbox's surface.
struct MailboxSource;

impl SurfaceSource for MailboxSource {
    fn surface(
        &self,
        _: &WrittenDocument<'_>,
        _: Option<&str>,
        _: Option<&[u8; 32]>,
    ) -> Option<Arc<dyn ReceiptSurface>> {
        Some(Arc::new(Mailbox))
    }
}

/// A workspace whose record keeps its comments as units, and a member of
/// another person holding `role` in it.
fn workspace_with(role: Role) -> (StatePeer, SigningKey, DeviceCert) {
    workspace_keeping(role, &["comments/*"])
}

/// A workspace whose record keeps the units `units` (an index only when there
/// are any), and a member of another person holding `role` in it.
fn workspace_keeping(role: Role, units: &[&str]) -> (StatePeer, SigningKey, DeviceCert) {
    let owner_key = SigningKey::from_bytes(&[2; 32]);
    let owner = member_cert(&SigningKey::from_bytes(&[1; 32]), &owner_key, "owner");
    let mut peer = StatePeer::new(
        WORKSPACE,
        owner.clone(),
        vec![owner.clone()],
        RevocationList::new(),
        at(),
    )
    .unwrap();
    let mut body = AutoCommit::new();
    if !units.is_empty() {
        let index = body
            .put_object(ROOT, collab_types::units::UNIT_INDEX, ObjType::List)
            .unwrap();
        for (at, unit) in units.iter().enumerate() {
            body.insert(&index, at, *unit).unwrap();
        }
    }
    body.put_object(ROOT, "comments", ObjType::Map).unwrap();
    if units.contains(&"outbox") {
        // A resource that queues work for a device: one entry waiting to be
        // carried out.
        let outbox = body.put_object(ROOT, "outbox", ObjType::Map).unwrap();
        let entry = body.put_object(&outbox, "m1", ObjType::Map).unwrap();
        let value = body.put_object(&entry, "v", ObjType::Map).unwrap();
        body.put(&value, "to", "ada@example.test").unwrap();
    }
    body.put(ROOT, "value", "seed").unwrap();
    let meta = body.put_object(ROOT, "tilo:record", ObjType::Map).unwrap();
    body.put(&meta, "surface", hex::encode(PINNED)).unwrap();
    body.commit_with(
        CommitOptions::default()
            .with_message(tilo_actions::FrameworkChange::Genesis.change_message()),
    );
    crate::fixture::found(
        &mut peer,
        (&owner_key, &owner),
        std::slice::from_ref(&owner),
        vec![crate::fixture::document(APP, RECORD, KIND, body.save())],
        at(),
    );

    let guest_key = SigningKey::from_bytes(&[42; 32]);
    let guest = member_cert(&SigningKey::from_bytes(&[41; 32]), &guest_key, "guest");
    let signed = crate::fixture::invitation(&peer, &owner_key, at(), |grant| {
        grant.role = role;
        grant.nonce = [43; 16];
        grant.recipient_user_public_key = Some(guest.user_public_key);
    });
    let redemption = crate::fixture::redeem(&signed, (&guest_key, &guest), 44, at());
    assert!(
        peer.governance_mut()
            .admit_invited_member(&redemption, &guest_key, at())
            .unwrap()
    );
    peer.set_surfaces(Surfaces::from_source(Arc::new(Source(true))));
    (peer, guest_key, guest)
}

/// Commit what `write` does as the step `what` on the item `item`, made by
/// the person whose root key is `person`.
fn step(doc: &mut AutoCommit, what: Did, item: Option<&str>, person: [u8; 32]) {
    let context = ActionContext {
        what: Some(what),
        item: item.map(|id| ActionItem {
            id: id.into(),
            label: id.into(),
        }),
        ..ActionContext::for_resource("tab:1", KIND, "Test")
    }
    .with_invoker(tilo_actions::ActionInvoker::person(
        tilo_actions::PersonId::from_root(person),
    ));
    doc.commit_with(CommitOptions::default().with_message(context.entry_in(&*doc).unwrap()));
}

fn edit_value() -> Did {
    Did::Edit(FieldEdit {
        ty: KIND.into(),
        field: "value".into(),
        path: vec![PathStep::Field("value".into())],
        op: EditOp::Set,
        old: None,
        new: None,
        args: std::collections::BTreeMap::new(),
    })
}

fn comment() -> Did {
    Did::Verb(VerbCall::new(ActionKey::new(APP, KIND, "comment"), []))
}

use crate::fixture::person as person_of;

/// The guest's signed write: what `write` does to the record, committed as
/// `what` on `item`.
fn guest_write(
    peer: &StatePeer,
    key: &SigningKey,
    write: impl FnOnce(&mut AutoCommit),
    what: Did,
    item: Option<&str>,
) -> NeighbourMsg {
    guest_write_at(peer, key, write, what, item, 1)
}

/// [`guest_write`] as the guest's `seq`th write of the record.
fn guest_write_at(
    peer: &StatePeer,
    key: &SigningKey,
    write: impl FnOnce(&mut AutoCommit),
    what: Did,
    item: Option<&str>,
    seq: u64,
) -> NeighbourMsg {
    let mut doc = AutoCommit::load(&peer.document(APP, RECORD).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    let heads = doc.get_heads();
    write(&mut doc);
    step(&mut doc, what, item, person_of(peer, key));
    signed_write_at(&mut doc, &heads, key, seq)
}

/// The heads of the record as `peer` holds it now.
/// The value the fixture's document holds on `peer`.
fn value(peer: &StatePeer) -> String {
    AutoCommit::load(&peer.document(APP, RECORD).unwrap())
        .unwrap()
        .get(ROOT, "value")
        .unwrap()
        .unwrap()
        .0
        .to_string()
}

fn recorded_heads(peer: &StatePeer) -> Vec<automerge::ChangeHash> {
    AutoCommit::load(&peer.document(APP, RECORD).unwrap())
        .unwrap()
        .get_heads()
}

/// [`guest_write_at`] of `write` made on the record as it stood at `heads`:
/// a page that continued the writer from a copy that went another way writes
/// the writer's sequence a second time.
fn guest_write_from(
    peer: &StatePeer,
    key: &SigningKey,
    heads: &[automerge::ChangeHash],
    write: impl FnOnce(&mut AutoCommit),
    what: Did,
    item: Option<&str>,
    seq: u64,
) -> NeighbourMsg {
    let mut doc = AutoCommit::load(&peer.document(APP, RECORD).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    let actor = doc.get_actor().clone();
    let mut forked = doc.fork_at(heads).unwrap();
    forked.set_actor(actor);
    write(&mut forked);
    step(&mut forked, what, item, person_of(peer, key));
    signed_write_at(&mut forked, heads, key, seq)
}

/// The guest's signed write, committed as `what` by `invoker`.
fn guest_write_by(
    peer: &StatePeer,
    key: &SigningKey,
    write: impl FnOnce(&mut AutoCommit),
    what: Did,
    invoker: tilo_actions::ActionInvoker,
) -> NeighbourMsg {
    let mut doc = AutoCommit::load(&peer.document(APP, RECORD).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    let heads = doc.get_heads();
    write(&mut doc);
    let context = ActionContext {
        what: Some(what),
        ..ActionContext::for_resource("tab:1", KIND, "Test")
    }
    .with_invoker(invoker);
    doc.commit_with(CommitOptions::default().with_message(context.entry_in(&doc).unwrap()));
    signed_write(&mut doc, &heads, key)
}

/// What `doc` changed since `heads`, signed as the author's device signs
/// it, which a receiver does not trust to have checked its own grants.
fn signed_write(
    doc: &mut AutoCommit,
    heads: &[automerge::ChangeHash],
    key: &SigningKey,
) -> NeighbourMsg {
    signed_write_at(doc, heads, key, 1)
}

/// [`signed_write`] as the author's `seq`th write of the record.
fn signed_write_at(
    doc: &mut AutoCommit,
    heads: &[automerge::ChangeHash],
    key: &SigningKey,
    seq: u64,
) -> NeighbourMsg {
    signed_write_stamped(doc, heads, key, seq, at())
}

/// [`signed_write_at`] naming `at` as its time: a write's time is whatever
/// its author stamps.
fn signed_write_stamped(
    doc: &mut AutoCommit,
    heads: &[automerge::ChangeHash],
    key: &SigningKey,
    seq: u64,
    at: std::time::SystemTime,
) -> NeighbourMsg {
    let mutation = collab_types::DocumentMutation::Incremental(doc.save_after(heads));
    let author = collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
    let mut envelope = collab_types::SignedOp::new_unsigned(
        mutation.encode().unwrap(),
        collab_types::document_artifact_id(APP, WORKSPACE, RECORD),
        author,
        collab_types::document_attestation_id(APP, WORKSPACE, RECORD),
        collab_types::OpKind::Change,
        at,
        seq,
    )
    .with_surface(Some(PINNED));
    collab_types::sign_op(&mut envelope, key).unwrap();
    NeighbourMsg::AppDocument {
        peer: crate::peer_handle(author.as_bytes()),
        app_id: APP.into(),
        cluster_id: WORKSPACE.into(),
        document_id: RECORD.into(),
        envelope: Box::new(envelope),
        readers: None,
    }
}

/// The write `message` carries, sealed: its claims name `units`, what its
/// action may write as the app's surface declares it, and no receiver reads
/// its changes, as a receiver that holds no key for them decides it.
fn sealed(message: NeighbourMsg, key: &SigningKey, units: &[UnitPath]) -> NeighbourMsg {
    let NeighbourMsg::AppDocument {
        peer,
        app_id,
        cluster_id,
        document_id,
        mut envelope,
        readers,
    } = message
    else {
        panic!("a document write")
    };
    let payload = envelope.payload.clone();
    let changes = collab_admission::parse_changes(
        collab_types::DocumentMutation::decode(&payload)
            .unwrap()
            .data(),
    )
    .unwrap();
    envelope.claims = collab_types::claim::claims_of(&changes, |_| units.to_vec()).unwrap();
    envelope.encryption = Some(collab_types::op::EncryptionMetadata::content_key(
        1,
        collab_types::ContentRetention::of_frame(&payload),
    ));
    envelope.payload = vec![0; 16];
    // Signed by hand: a debug build will not sign such an op.
    let signature = ed25519_dalek::Signer::sign(key, &envelope.signing_bytes().unwrap());
    envelope.signature = collab_types::Signature::from_bytes(signature.to_bytes());
    NeighbourMsg::AppDocument {
        peer,
        app_id,
        cluster_id,
        document_id,
        envelope,
        readers,
    }
}

/// What a device writes settling the entry it carried out: its state, inside
/// the entry.
fn settled_entry() -> impl FnOnce(&mut AutoCommit) {
    |doc| {
        let Some((_, outbox)) = doc.get(ROOT, "outbox").unwrap() else {
            panic!("the resource queues work")
        };
        let Some((_, entry)) = doc.get(&outbox, "m1").unwrap() else {
            panic!("the outbox holds m1")
        };
        let Some((_, value)) = doc.get(&entry, "v").unwrap() else {
            panic!("m1 keeps its value")
        };
        doc.put(&value, "settled", "done").unwrap();
    }
}

/// The edit [`settled_entry`] commits as.
fn settle_entry() -> Did {
    Did::Edit(FieldEdit {
        ty: KIND.into(),
        field: "outbox".into(),
        path: vec![
            PathStep::Field("outbox".into()),
            PathStep::Item("m1".into()),
        ],
        op: EditOp::Settle,
        old: None,
        new: None,
        args: std::collections::BTreeMap::new(),
    })
}

fn comment_on(id: &'static str) -> impl FnOnce(&mut AutoCommit) {
    move |doc| {
        let Some((_, comments)) = doc.get(ROOT, "comments").unwrap() else {
            panic!("the record keeps comments")
        };
        let entry = doc.put_object(&comments, id, ObjType::Map).unwrap();
        let value = doc.put_object(&entry, "v", ObjType::Map).unwrap();
        doc.put(&value, "text", "looks good").unwrap();
    }
}

use automerge::ReadDoc as _;

fn moderation() -> Did {
    Did::Verb(VerbCall::new(ActionKey::new(APP, KIND, "moderate"), []))
}

tilo_test_env::scenario! {
    fn a_change_is_decided_by_the_units_its_author_may_write;

    phase a_refused_change_leaves_the_rest_of_the_record;
    // One record carries a writer's repeated sequence and a change the
    // workspace refuses. Both are dropped on their own: the writer's other
    // changes, before and after them, are read. A page
    // ([`StatePeer::decide_relayed_document`]) and a host
    // ([`StatePeer::receive_from`]) refuse the same change the same way.
    {
        let (mut peer, key, guest) = workspace_with(Role::Editor);
        let first = guest_write_at(&peer, &key, comment_on("c1"), comment(), Some("c1"), 1);
        receive(&mut peer, &guest, first).expect("an editor may comment");
        let after_first = recorded_heads(&peer);
        let kept = guest_write_at(&peer, &key, comment_on("c9"), comment(), Some("c9"), 2);
        receive(&mut peer, &guest, kept).expect("the second change of the sequence");
        // A page that continued the writer from the record as it stood before
        // that change writes the same sequence again.
        let repeated = guest_write_from(
            &peer,
            &key,
            &after_first,
            comment_on("c8"),
            comment(),
            Some("c8"),
            3,
        );
        let moderation_write = guest_write_at(
            &peer,
            &key,
            |doc| {
                let moderation = doc.put_object(ROOT, "moderation", ObjType::Map).unwrap();
                doc.put(&moderation, "category", "rules").unwrap();
            },
            moderation(),
            None,
            4,
        );
        let later = guest_write_at(&peer, &key, comment_on("c2"), comment(), Some("c2"), 5);
        let page = peer.clone();
        // A record holds one change under each writer's sequence, so the one the
        // page wrote under a sequence the record holds is refused.
        let refused = receive(&mut peer, &guest, repeated).unwrap_err();
        assert!(refused.contains("duplicate seq"), "{refused}");
        let refused = page
            .decide_relayed_document(
                TransportOrigin::ServerDelta(guest.device_public_key),
                &moderation_write,
                at(),
            )
            .unwrap_err();
        assert!(refused.contains("not granted"), "{refused}");
        let refused = receive(&mut peer, &guest, moderation_write).unwrap_err();
        assert!(refused.contains("not granted"), "{refused}");
        page.decide_relayed_document(
            TransportOrigin::ServerDelta(guest.device_public_key),
            &later,
            at(),
        )
        .expect("a page reads the record on past the refused changes");
        receive(&mut peer, &guest, later)
            .expect("the host reads the record on past the refused changes");

        let doc = AutoCommit::load(&peer.document(APP, RECORD).unwrap()).unwrap();
        let Some((_, comments)) = doc.get(ROOT, "comments").unwrap() else {
            panic!("the record keeps its comments");
        };
        for id in ["c1", "c9", "c2"] {
            assert!(doc.get(&comments, id).unwrap().is_some(), "{id} is read");
        }
        assert!(
            doc.get(&comments, "c8").unwrap().is_none(),
            "the change under a sequence the record holds is refused"
        );
        assert!(
            doc.get(ROOT, "moderation").unwrap().is_none(),
            "the refused change wrote nothing"
        );
    }

    phase a_change_is_refused_when_its_action_is_not_granted_to_its_author;
    // A commenter's comment is granted; their edit of the record is not.
    {
        let (mut peer, key, guest) = workspace_with(Role::Commenter);
        let commented = guest_write(&peer, &key, comment_on("c1"), comment(), Some("c1"));
        receive(&mut peer, &guest, commented).expect("a commenter may comment");
        let edited = guest_write(
            &peer,
            &key,
            |doc| doc.put(ROOT, "value", "x").unwrap(),
            edit_value(),
            None,
        );
        let refused = receive(&mut peer, &guest, edited).unwrap_err();
        assert!(refused.contains("not granted"), "{refused}");

        let (mut peer, key, guest) = workspace_with(Role::Editor);
        let edited = guest_write(
            &peer,
            &key,
            |doc| doc.put(ROOT, "value", "x").unwrap(),
            edit_value(),
            None,
        );
        receive(&mut peer, &guest, edited).expect("an editor may edit");
    }

    phase a_granted_action_writing_another_unit_is_refused;
    // A granted action that writes a unit it may not write is refused: a
    // comment on one item that writes another, whether the claim names the
    // unit it wrote or hides it.
    {
        let (mut peer, key, guest) = workspace_with(Role::Commenter);
        // The change itself says what it wrote: c2, which commenting on c1 may
        // not write.
        let wrote_other = guest_write(&peer, &key, comment_on("c2"), comment(), Some("c1"));
        let refused = receive(&mut peer.clone(), &guest, wrote_other.clone()).unwrap_err();
        assert!(refused.contains("may not write"), "{refused}");

        // A cleartext op that brings its own claims (naming c1) is refused: its
        // changes are the one account of what it did.
        let NeighbourMsg::AppDocument {
            peer: handle,
            app_id,
            cluster_id,
            document_id,
            mut envelope,
            readers,
        } = wrote_other
        else {
            panic!("a document write")
        };
        let changes = collab_admission::parse_changes(
            collab_types::DocumentMutation::decode(&envelope.payload)
                .unwrap()
                .data(),
        )
        .unwrap();
        envelope.claims = collab_types::claims_of(&changes, |_| {
            vec![
                Vec::new(),
                vec![
                    PathStep::Field("comments".into()),
                    PathStep::Item("c1".into()),
                ],
            ]
        })
        .unwrap();
        // Signed by hand: a debug build will not sign such an op.
        let signature = ed25519_dalek::Signer::sign(&key, &envelope.signing_bytes().unwrap());
        envelope.signature = collab_types::Signature::from_bytes(signature.to_bytes());
        let lying = NeighbourMsg::AppDocument {
            peer: handle,
            app_id,
            cluster_id,
            document_id,
            envelope,
            readers,
        };
        let refused = receive(&mut peer, &guest, lying).unwrap_err();
        assert!(refused.contains("do not name exactly"), "{refused}");
    }

    phase changes_after_the_first_unit_index_are_read_by_it;
    // A record that had no units until a change gave it its index (its app
    // gained a unit after it was made) has what the changes after it wrote
    // read by that index: an edit of the notes that follows writes the notes'
    // unit, not the whole record its claim could not name.
    {
        let (mut peer, key, guest) = workspace_keeping(Role::Editor, &[]);
        let mut doc = AutoCommit::load(&peer.document(APP, RECORD).unwrap()).unwrap();
        doc.set_actor(automerge::ActorId::from(
            key.verifying_key().to_bytes().to_vec(),
        ));
        let heads = doc.get_heads();
        let index = doc
            .put_object(ROOT, collab_types::units::UNIT_INDEX, ObjType::List)
            .unwrap();
        doc.insert(&index, 0, "notes").unwrap();
        doc.put(ROOT, "value", "indexed").unwrap();
        step(&mut doc, edit_value(), None, guest.user_public_key);
        let notes = doc.put_object(ROOT, "notes", ObjType::Map).unwrap();
        doc.put(&notes, "n1", "first").unwrap();
        step(
            &mut doc,
            Did::Edit(FieldEdit {
                ty: KIND.into(),
                field: "notes".into(),
                path: vec![PathStep::Field("notes".into())],
                op: EditOp::Set,
                old: None,
                new: None,
                args: std::collections::BTreeMap::new(),
            }),
            None,
            guest.user_public_key,
        );
        let written = signed_write(&mut doc, &heads, &key);
        receive(&mut peer, &guest, written).expect("the notes edit wrote the notes alone");
    }

    phase a_settled_outbox_entry_is_no_reach_outside;
    // A resource the workspace owns that queues work for a device: only what
    // a change queued reaches outside it. A device settling the entry it
    // carried out writes inside it, not a new one, so its edit is what its
    // author may make of the resource, not a reach outside.
    {
        let (mut peer, key, guest) = workspace_keeping(Role::Editor, &["outbox"]);
        peer.set_surfaces(Surfaces::from_source(Arc::new(MailboxSource)));
        let recorded = guest_write(&peer, &key, settled_entry(), settle_entry(), None);
        receive(&mut peer, &guest, recorded).expect("settling an entry queues nothing");
    }

    phase a_sealed_settled_outbox_entry_is_no_reach_outside;
    // A receiver that holds no key for the change decides it by its claim, which
    // names what its action may write: the outbox is one unit, so a claim
    // naming it cannot tell an entry settled from one put in. The edit names
    // where it wrote, inside the entry, and that queued nothing.
    {
        let (mut peer, key, guest) = workspace_keeping(Role::Editor, &["outbox"]);
        peer.set_surfaces(Surfaces::from_source(Arc::new(MailboxSource)));
        let recorded = sealed(
            guest_write(&peer, &key, settled_entry(), settle_entry(), None),
            &key,
            &[vec![PathStep::Field("outbox".into())]],
        );
        receive(&mut peer, &guest, recorded).expect("a settled entry is no reach outside");
    }

    phase an_item_stored_as_its_order_key_writes_its_own_unit;
    // An item kept as its order key alone (a list of plain ids, rows of a
    // grid) is the scalar under its id: writing it writes that item's unit,
    // exactly as writing an entry map does.
    {
        let order_key = |id: &'static str| {
            move |doc: &mut AutoCommit| {
                let Some((_, comments)) = doc.get(ROOT, "comments").unwrap() else {
                    panic!("the record keeps comments")
                };
                doc.put(&comments, id, "a0").unwrap();
            }
        };
        let (mut peer, key, guest) = workspace_with(Role::Commenter);
        let own = guest_write(&peer, &key, order_key("c1"), comment(), Some("c1"));
        receive(&mut peer, &guest, own).expect("commenting on c1 may write c1");
        let other = guest_write(&peer, &key, order_key("c2"), comment(), Some("c1"));
        let refused = receive(&mut peer, &guest, other).unwrap_err();
        assert!(refused.contains("may not write"), "{refused}");
    }
}

tilo_test_env::scenario! {
    fn a_change_is_held_or_refused_by_its_surface_its_version_and_the_name_it_shows;

    phase a_change_whose_app_surface_has_not_arrived_is_held_until_it_has;
    // Without the app's surface a change is held, never merged on trust, and
    // decided once the surface is here.
    {
        let (mut peer, key, guest) = workspace_with(Role::Editor);
        peer.set_surfaces(Surfaces::from_source(Arc::new(Source(false))));
        let edited = guest_write(
            &peer,
            &key,
            |doc| doc.put(ROOT, "value", "x").unwrap(),
            edit_value(),
            None,
        );
        let value = |peer: &StatePeer| {
            AutoCommit::load(&peer.document(APP, RECORD).unwrap())
                .unwrap()
                .get(ROOT, "value")
                .unwrap()
                .unwrap()
                .0
                .to_string()
        };
        let held = peer
            .receive_from(
                TransportOrigin::ServerDelta(guest.device_public_key),
                edited.clone(),
                at(),
            )
            .unwrap();
        assert!(held.deferred, "kept for later");
        assert_eq!(value(&peer), "\"seed\"", "nothing merged");
        peer.set_surfaces(Surfaces::from_source(Arc::new(Source(true))));
        receive(&mut peer, &guest, edited).expect("decided once the surface is here");
        assert_eq!(value(&peer), "\"x\"");
    }

    phase an_op_naming_another_surface_than_its_record_is_refused;
    // An op naming another surface than its record's identity is refused, but
    // the change naming a newer one for the record is decided as an upgrade.
    {
        let (mut peer, key, guest) = workspace_with(Role::Editor);
        let resurfaced = |message: NeighbourMsg| {
            let NeighbourMsg::AppDocument {
                peer: handle,
                app_id,
                cluster_id,
                document_id,
                mut envelope,
                readers,
            } = message
            else {
                panic!("a document write")
            };
            envelope.surface = Some([8; 32]);
            collab_types::sign_op(&mut envelope, &key).unwrap();
            NeighbourMsg::AppDocument {
                peer: handle,
                app_id,
                cluster_id,
                document_id,
                envelope,
                readers,
            }
        };
        let edited = guest_write(
            &peer,
            &key,
            |doc| doc.put(ROOT, "value", "x").unwrap(),
            edit_value(),
            None,
        );
        let refused = receive(&mut peer.clone(), &guest, resurfaced(edited)).unwrap_err();
        assert!(refused.contains("another app surface"), "{refused}");

        let mut doc = AutoCommit::load(&peer.document(APP, RECORD).unwrap()).unwrap();
        doc.set_actor(automerge::ActorId::from(
            key.verifying_key().to_bytes().to_vec(),
        ));
        let heads = doc.get_heads();
        let meta = doc.get(ROOT, "tilo:record").unwrap().unwrap().1;
        doc.put(&meta, "surface", hex::encode([8; 32])).unwrap();
        doc.commit_with(
            CommitOptions::default()
                .with_message(tilo_actions::FrameworkChange::Upgrade.change_message()),
        );
        let mutation = collab_types::DocumentMutation::Incremental(doc.save_after(&heads));
        let author = collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
        let mut envelope = collab_types::SignedOp::new_unsigned(
            mutation.encode().unwrap(),
            collab_types::document_artifact_id(APP, WORKSPACE, RECORD),
            author,
            collab_types::document_attestation_id(APP, WORKSPACE, RECORD),
            collab_types::OpKind::Change,
            at(),
            2,
        )
        .with_surface(Some([8; 32]));
        collab_types::sign_op(&mut envelope, &key).unwrap();
        receive(
            &mut peer,
            &guest,
            NeighbourMsg::AppDocument {
                peer: crate::peer_handle(author.as_bytes()),
                app_id: APP.into(),
                cluster_id: WORKSPACE.into(),
                document_id: RECORD.into(),
                envelope: Box::new(envelope),
                readers: None,
            },
        )
        .expect("an editor names the newer surface");
    }

    phase a_persons_change_showing_another_name_is_refused;
    // A device that writes a change showing another name is refused by every
    // receiver: no author may show one.
    {
        let (mut peer, key, guest) = workspace_with(Role::Editor);
        // The change names the person whose device signed it: an invoker this
        // one verified, which is what lets a receiver decide the change as
        // that person's.
        let guest_person = hex::encode(guest.user_public_key);
        let impostor = tilo_actions::ActionInvoker::person(guest_person.clone()).with_appearance(
            Some(tilo_actions::Appearance::new("Owner", None, None).unwrap()),
        );
        let edited = guest_write_by(
            &peer,
            &key,
            |doc| doc.put(ROOT, "value", "x").unwrap(),
            edit_value(),
            impostor,
        );
        let refused = receive(&mut peer, &guest, edited).unwrap_err();
        assert!(refused.contains("appearance"), "{refused}");
        let plain = guest_write_by(
            &peer,
            &key,
            |doc| doc.put(ROOT, "value", "y").unwrap(),
            edit_value(),
            tilo_actions::ActionInvoker::person(guest_person),
        );
        receive(&mut peer, &guest, plain).expect("an editor's own edit is admitted");
    }

    phase a_change_made_with_another_version_than_the_workspace_runs_waits_for_its_author_to_update;
    // The workspace runs one version of an app: a change made with another is held,
    // not merged, until its author runs the workspace's version and sends the same
    // changes naming that version's surface, with the record upgraded to it.
    {
        use crate::workspace_membership::AppRelease;
        const NEWER: [u8; 32] = [8; 32];
        let (mut peer, key, guest) = workspace_with(Role::Editor);
        let owner_key = SigningKey::from_bytes(&[2; 32]);
        let owner = member_cert(&SigningKey::from_bytes(&[1; 32]), &owner_key, "owner");
        let release = AppRelease {                        app: APP.into(),
            version: "2.0.0-dev.1".into(),
            surface: hex::encode(NEWER),
            package: hex::encode([9; 32]),
            publisher: hex::encode([10; 32]),
            dev: true,
            payload: crate::workspace_membership::AppPayload::Tapp,
            ..crate::workspace_membership::AppRelease::default()
        };
        let refused = peer
            .clone()
            .grant_app_records(&guest, APP, &owner_key, at())
            .unwrap_err();
        assert!(
            refused.contains("Not allowed"),
            "an editor installs no app: {refused}"
        );
        run_version(&mut peer, Some(release.clone()));
        let installed = peer
            .governance()
            .app_version(APP)
            .expect("the workspace runs v2");
        assert_eq!(installed.release, release);
        assert_eq!(installed.installed_by, hex::encode(owner.user_public_key));

        // The guest still runs v1: its edit names v1's surface.
        let mut doc = AutoCommit::load(&peer.document(APP, RECORD).unwrap()).unwrap();
        doc.set_actor(automerge::ActorId::from(
            key.verifying_key().to_bytes().to_vec(),
        ));
        let heads = doc.get_heads();
        doc.put(ROOT, "value", "x").unwrap();
        step(&mut doc, edit_value(), None, guest.user_public_key);
        let old = signed_write(&mut doc, &heads, &key);
        let held = peer
            .receive_from(
                TransportOrigin::ServerDelta(guest.device_public_key),
                old,
                at(),
            )
            .unwrap();
        assert!(held.deferred, "held, not refused");
        assert_eq!(value(&peer), "\"seed\"", "nothing merged");

        // Its desktop switches to v2: the record names v2's surface, and the
        // same edit goes out again under it.
        let upgraded = upgraded_write(&mut doc, &heads, &key, NEWER);
        receive(&mut peer, &guest, upgraded).expect("the updated guest's edit is decided against v2");
        assert_eq!(value(&peer), "\"x\"", "the guest's edit is kept");

        // Uninstalling takes the choice back.
        run_version(&mut peer, None);
        assert!(peer.governance().app_versions().is_empty());
    }
}

/// The changes since `heads`, sent again after the record is upgraded to the
/// version whose surface hashes to `surface`, naming that surface.
fn upgraded_write(
    doc: &mut AutoCommit,
    heads: &[automerge::ChangeHash],
    key: &SigningKey,
    surface: [u8; 32],
) -> NeighbourMsg {
    let meta = doc.get(ROOT, "tilo:record").unwrap().unwrap().1;
    doc.put(&meta, "surface", hex::encode(surface)).unwrap();
    doc.commit_with(
        CommitOptions::default()
            .with_message(tilo_actions::FrameworkChange::Upgrade.change_message()),
    );
    let mutation = collab_types::DocumentMutation::Incremental(doc.save_after(heads));
    let author = collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
    let mut envelope = collab_types::SignedOp::new_unsigned(
        mutation.encode().unwrap(),
        collab_types::document_artifact_id(APP, WORKSPACE, RECORD),
        author,
        collab_types::document_attestation_id(APP, WORKSPACE, RECORD),
        collab_types::OpKind::Change,
        at(),
        2,
    )
    .with_surface(Some(surface));
    collab_types::sign_op(&mut envelope, key).unwrap();
    NeighbourMsg::AppDocument {
        peer: crate::peer_handle(author.as_bytes()),
        app_id: APP.into(),
        cluster_id: WORKSPACE.into(),
        document_id: RECORD.into(),
        envelope: Box::new(envelope),
        readers: None,
    }
}

/// A write this device drafted, not signed yet, under a write the same device
/// sent meanwhile on another of its connections: numbered past that write to
/// be signed then, never refused for the signature it does not carry yet.
#[test]
fn an_unsigned_draft_under_a_write_its_device_sent_meanwhile_is_numbered_past_it() {
    let (mut peer, guest_key, guest) = workspace_with(Role::Editor);
    let drafted = guest_write(
        &peer,
        &guest_key,
        |doc| doc.put(ROOT, "value", "drafted").unwrap(),
        edit_value(),
        None,
    );
    let sent = guest_write(
        &peer,
        &guest_key,
        |doc| doc.put(ROOT, "value", "sent").unwrap(),
        edit_value(),
        None,
    );
    receive(&mut peer, &guest, sent).expect("the other connection's write");
    let NeighbourMsg::AppDocument {
        app_id,
        document_id,
        mut envelope,
        ..
    } = drafted
    else {
        panic!("a document write")
    };
    envelope.signature = collab_types::Signature::from_bytes([0; 64]);
    let (numbered, again) = peer
        .sequenced_local_document(&app_id, &document_id, *envelope, at())
        .expect("numbered past, not refused");
    assert!(again, "signed again under its new number");
    assert!(numbered.seq > 1, "past the write sent meanwhile");
}

/// The guest's write of `value`, written under the governance whose heads
/// are `governance`, as its page drafts it.
fn guest_write_under(
    peer: &StatePeer,
    key: &SigningKey,
    value: &str,
    governance: &[[u8; 32]],
) -> NeighbourMsg {
    let mut message = guest_write(
        peer,
        key,
        |doc| doc.put(ROOT, "value", value).unwrap(),
        edit_value(),
        None,
    );
    let NeighbourMsg::AppDocument { envelope, .. } = &mut message else {
        panic!("the guest's write is a document write")
    };
    envelope.governance = governance
        .iter()
        .map(collab_types::governance_head)
        .collect();
    collab_types::sign_op(envelope, key).unwrap();
    message
}

/// The owner's device, which hosts the test workspace.
fn owner() -> (SigningKey, DeviceCert) {
    let owner_key = SigningKey::from_bytes(&[2; 32]);
    let owner = member_cert(&SigningKey::from_bytes(&[1; 32]), &owner_key, "owner");
    (owner_key, owner)
}

/// A viewer made an editor a moment ago writes at once: a peer that has not
/// heard of the role yet holds the write rather than refusing it, and takes
/// it in once the role arrives.
/// A viewer's write names the viewer who made it, and their role refuses it: what keeps a
/// viewer from writing is the grant, never a missing name. An editor's same write is taken in.
#[test]
fn a_viewers_write_naming_them_is_refused_by_their_role_and_an_editors_is_taken() {
    for (role, taken) in [(Role::Viewer, false), (Role::Editor, true)] {
        let (mut peer, key, guest) = workspace_with(role);
        let before = value(&peer);
        let write = guest_write(
            &peer,
            &key,
            |doc| doc.put(ROOT, "value", "written").unwrap(),
            edit_value(),
            None,
        );
        let received = receive(&mut peer, &guest, write);
        if taken {
            received.expect("an editor writes the record");
            assert!(value(&peer).contains("written"));
        } else {
            let refused = received.unwrap_err();
            assert!(refused.contains("not granted"), "{refused}");
            assert_eq!(value(&peer), before, "nothing of it is taken in");
        }
    }
}

#[test]
fn a_write_under_a_role_given_a_moment_ago_waits_for_it_then_applies() {
    let (mut peer, guest_key, guest) = workspace_with(Role::Viewer);
    let (owner_key, owner) = owner();
    let mut owner_copy = peer.clone();
    owner_copy
        .governance_mut()
        .set_member_role(guest.user_public_key, Role::Editor, &owner_key, at())
        .unwrap();
    let before = value(&peer);
    let write = guest_write_under(
        &owner_copy,
        &guest_key,
        "edited",
        &owner_copy.governance().heads(),
    );
    receive(&mut peer, &guest, write).expect("held, not refused");
    assert_eq!(value(&peer), before, "nothing of it is taken in yet");

    peer.receive_from(
        TransportOrigin::ServerDelta(owner.device_public_key),
        owner_copy.workspace_message(),
        at(),
    )
    .unwrap();
    assert_ne!(value(&peer), before, "taken in once the role arrived");
    assert!(value(&peer).contains("edited"));
}

/// A write naming governance its receiver holds is decided at once against
/// all of it: an editor removed after the governance its write names (while
/// it wrote) is refused, the earlier heads bringing back nothing it lost.
#[test]
fn a_write_citing_governance_from_before_its_writers_removal_is_refused() {
    let (mut peer, guest_key, guest) = workspace_with(Role::Editor);
    let (owner_key, _) = owner();
    let before_removal = peer.governance().heads();
    let write = guest_write_under(&peer, &guest_key, "edited", &before_removal);
    peer.governance_mut()
        .remove_member(guest.user_public_key, &owner_key, at())
        .unwrap();
    assert!(
        receive(&mut peer, &guest, write).is_err(),
        "a removed writer's write is refused, whatever governance it names"
    );
}

/// A replay reaching a peer ahead of the role change its writes were made
/// under (a server's session that just started, caught up by its server)
/// holds a writer's first writes and lets the rest go: none of them is
/// refused, and once the role arrives the held ones apply and the server is
/// asked to replay the ones let go, which apply then too.
#[test]
fn writes_ahead_of_their_role_change_are_asked_for_again_once_it_arrives() {
    let (mut peer, guest_key, guest) = workspace_with(Role::Viewer);
    let (owner_key, owner) = owner();
    let mut owner_copy = peer.clone();
    owner_copy
        .governance_mut()
        .set_member_role(guest.user_public_key, Role::Editor, &owner_key, at())
        .unwrap();
    let named: Vec<[u8; 4]> = owner_copy
        .governance()
        .heads()
        .iter()
        .map(collab_types::governance_head)
        .collect();
    let count = u64::try_from(crate::MAX_HELD_FOR_GOVERNANCE_PER_WRITER).unwrap() + 4;
    // One after the other, as a page writes them: the host, which has the
    // role, takes each in, and the next is written on top of it.
    let writes: Vec<NeighbourMsg> = (1..=count)
        .map(|seq| {
            let edit = format!("edit {seq}");
            let mut message = guest_write_at(
                &owner_copy,
                &guest_key,
                |doc| doc.put(ROOT, "value", edit).unwrap(),
                edit_value(),
                None,
                seq,
            );
            let NeighbourMsg::AppDocument { envelope, .. } = &mut message else {
                panic!("a document write")
            };
            envelope.governance.clone_from(&named);
            collab_types::sign_op(envelope, &guest_key).unwrap();
            receive(&mut owner_copy, &guest, message.clone()).expect("the host takes it in");
            message
        })
        .collect();
    let origin = TransportOrigin::ServerDelta(guest.device_public_key);
    let mut let_go = Vec::new();
    for write in &writes {
        let report = peer
            .receive_from(origin, write.clone(), at())
            .expect("a write ahead of its role change is not refused");
        for dropped in &report.dropped {
            assert!(
                !matches!(dropped.reason, crate::DropReason::Refused(_)),
                "let go to be asked for again, never refused: {dropped}"
            );
        }
        let_go.extend(report.dropped);
    }
    assert!(
        !let_go.is_empty(),
        "past its share of the queue a write is let go"
    );

    let arrived = peer
        .receive_from(
            TransportOrigin::ServerDelta(owner.device_public_key),
            owner_copy.workspace_message(),
            at(),
        )
        .unwrap();
    assert!(
        arrived.replay_wanted,
        "the role arrived: what was let go waiting for it is asked for again"
    );
    for dropped in &let_go {
        let replayed = &writes[usize::try_from(dropped.sequence).unwrap() - 1];
        let report = peer.receive_from(origin, replayed.clone(), at()).unwrap();
        assert!(
            !report.deferred && report.dropped.is_empty(),
            "write {} applies once replayed",
            dropped.sequence
        );
    }
    assert_eq!(
        value(&peer),
        format!("\"edit {count}\""),
        "every write of the replay is taken in"
    );
}

#[path = "written_under_tests.rs"]
mod written_under;

#[path = "compaction_tests.rs"]
mod compaction;

/// What the machine copied from the guest's writes: the record as it stood when the disk was
/// copied, changed under the copy's own Automerge writer, and signed with the key both machines
/// carry as the `seq`th write of the record, the number the original gave a write of its own.
fn copied_machine_write(
    copied_from: &StatePeer,
    key: &SigningKey,
    write: impl FnOnce(&mut AutoCommit),
    item: &str,
    seq: u64,
) -> NeighbourMsg {
    let mut doc = AutoCommit::load(&copied_from.document(APP, RECORD).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(b"the copied machine".to_vec()));
    let heads = doc.get_heads();
    write(&mut doc);
    step(&mut doc, comment(), Some(item), person_of(copied_from, key));
    signed_write_at(&mut doc, &heads, key, seq)
}

/// One device key on two machines: each signs a change of its own under the same number. The
/// workspace takes the first, refuses the second naming the device, and takes nothing more under
/// the key while its other members write on. Once the person re-adds one machine with a ticket,
/// a device of theirs certified after the clash, the original's writes are taken again.
#[test]
fn a_device_running_on_two_machines_is_refused_by_name_until_one_is_readded() {
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    peer.select_exact_admissions().unwrap();
    let origin = TransportOrigin::ServerDelta(guest.device_public_key);
    let copied_from = peer.clone();

    let original = guest_write_at(&peer, &key, comment_on("c1"), comment(), Some("c1"), 1);
    peer.receive_from_report(origin, original, at())
        .expect("the original machine's write");
    let clash = copied_machine_write(&copied_from, &key, comment_on("c2"), "c2", 1);
    let refused = peer
        .receive_from_report(origin, clash, at())
        .expect_err("two changes under one number");
    assert!(
        matches!(&refused, crate::AdmissionError::CopiedDevice(copied)
            if copied.device == guest.device_public_key && copied.name == "guest"),
        "{refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        "guest is running on two machines; its changes clash. Re-add one of them with a ticket"
    );
    assert_eq!(refused.reason(), neighbour_wire::RefusalReason::Conflict);
    assert_eq!(peer.copied_devices().len(), 1);

    // Nothing more under the key, from either machine.
    let next = guest_write_at(&peer, &key, comment_on("c3"), comment(), Some("c3"), 2);
    assert!(matches!(
        peer.receive_from_report(origin, next.clone(), at()),
        Err(crate::AdmissionError::CopiedDevice(_))
    ));
    assert!(!value_has_comment(&peer, "c3"));

    // The owner writes on meanwhile.
    let owner_key = SigningKey::from_bytes(&[2; 32]);
    let owner_origin = crate::fixture::origin(&owner_key);
    let mut doc = AutoCommit::load(&peer.document(APP, RECORD).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(b"the owner".to_vec()));
    let heads = doc.get_heads();
    comment_on("o1")(&mut doc);
    step(
        &mut doc,
        comment(),
        Some("o1"),
        person_of(&peer, &owner_key),
    );
    // Past every number the owner's seeding gave its writes.
    let owners = signed_write_at(
        &mut doc,
        &heads,
        &owner_key,
        collab_types::next_unordered_document_sequence(at()),
    );
    let report = peer
        .receive_from_report(owner_origin, owners, at())
        .expect("another device's write is taken");
    assert!(
        matches!(report.primary(), crate::InputDisposition::Accepted(_)),
        "{:?}",
        report.primary()
    );
    assert!(value_has_comment(&peer, "o1"));

    // The person re-adds the copy with a ticket: it is certified under a key of its own.
    let later = at() + std::time::Duration::from_secs(1);
    let readded_key = SigningKey::from_bytes(&[46; 32]);
    let mut readded = member_cert(&SigningKey::from_bytes(&[41; 32]), &readded_key, "guest");
    readded.issued_at_ns = crate::fixture::ns(later);
    tilo_user_identity::sign_device_cert(&mut readded, &SigningKey::from_bytes(&[41; 32])).unwrap();
    assert!(
        peer.governance_mut()
            .admit_member_device(&readded, &readded_key, later)
            .unwrap()
    );
    peer.receive_from_report(origin, next, later)
        .expect("the original's write is taken once the copy was re-added");
    assert!(value_has_comment(&peer, "c3"));
    assert!(peer.copied_devices().is_empty());
}

/// Whether the record on `peer` has the comment `id`.
fn value_has_comment(peer: &StatePeer, id: &str) -> bool {
    let doc = AutoCommit::load(&peer.document(APP, RECORD).unwrap()).unwrap();
    let Some((_, comments)) = doc.get(ROOT, "comments").unwrap() else {
        return false;
    };
    doc.get(&comments, id).unwrap().is_some()
}

/// The test app's release whose surface hashes to `surface`: an ordinary package, which the
/// workspace gives an app's own records for. A development build keeps none, so a test that
/// writes an app's records installs this.
fn release_of(surface: [u8; 32], version: &str) -> crate::workspace_membership::AppRelease {
    crate::workspace_membership::AppRelease {
        app: APP.into(),
        version: version.into(),
        surface: hex::encode(surface),
        package: hex::encode([9; 32]),
        publisher: hex::encode([10; 32]),
        dev: false,
        payload: crate::workspace_membership::AppPayload::Tapp,
        ..crate::workspace_membership::AppRelease::default()
    }
}

/// The workspace runs `release` of the test app from now on, as its owner chose; `None`
/// uninstalls the app. The apps resource says so, and the copy reads it; the grant the oldest
/// supported build reads is written or revoked beside it, as installing does.
fn run_version(peer: &mut StatePeer, release: Option<crate::workspace_membership::AppRelease>) {
    let (owner_key, owner) = owner();
    let installed = release.map(|release| crate::state::InstalledApp {
        release,
        installed_by: hex::encode(owner.user_public_key),
        installed_at_ns: 0,
    });
    match installed {
        Some(_) => peer.grant_app_records(&owner, APP, &owner_key, at()),
        None => peer.revoke_app_records(&owner, APP, &owner_key, at()),
    }
    .unwrap();
    let apps = peer.apps().installing(APP, installed);
    let _report = peer.read_apps(apps, at());
}

/// `message`, naming the surface `surface` instead, signed again by its author.
fn naming(message: NeighbourMsg, surface: [u8; 32], key: &SigningKey) -> NeighbourMsg {
    let NeighbourMsg::AppDocument {
        peer,
        app_id,
        cluster_id,
        document_id,
        mut envelope,
        readers,
    } = message
    else {
        panic!("a document write")
    };
    envelope.surface = Some(surface);
    collab_types::sign_op(&mut envelope, key).unwrap();
    NeighbourMsg::AppDocument {
        peer,
        app_id,
        cluster_id,
        document_id,
        envelope,
        readers,
    }
}

/// The guest's edit of the record's value to `to`, as the `seq`th write of theirs, naming the
/// record's own surface.
fn edit_to(peer: &StatePeer, key: &SigningKey, to: &'static str, seq: u64) -> NeighbourMsg {
    guest_write_at(
        peer,
        key,
        |doc| doc.put(ROOT, "value", to).unwrap(),
        edit_value(),
        None,
        seq,
    )
}

const NEWER: [u8; 32] = [8; 32];
const NEWEST: [u8; 32] = [11; 32];

/// A change naming a surface the workspace never ran its app with is set aside, and stays set
/// aside whatever version the workspace moves to, goes back to or uninstalls: it is taken in
/// only once the workspace runs the surface it names.
#[test]
fn a_change_naming_a_surface_the_workspace_never_ran_waits_through_every_version_and_uninstall() {
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    run_version(&mut peer, Some(release_of(NEWER, "2.0.0")));
    let held = peer
        .receive_from(
            TransportOrigin::ServerDelta(guest.device_public_key),
            edit_to(&peer, &key, "x", 1),
            at(),
        )
        .unwrap();
    assert!(held.deferred, "set aside, not refused");
    for (change, what) in [
        (Some(release_of(NEWEST, "3.0.0")), "a newer version"),
        (Some(release_of(NEWER, "2.0.0")), "going back a version"),
        (None, "uninstalling the app"),
    ] {
        run_version(&mut peer, change);
        let report = peer.redecide_set_aside(at());
        assert!(
            report.deferred,
            "{what} lets in no surface the workspace never ran"
        );
        assert_eq!(value(&peer), "\"seed\"", "{what} merged nothing");
    }
    run_version(&mut peer, Some(release_of(PINNED, "1.0.0")));
    peer.redecide_set_aside(at());
    assert_eq!(
        value(&peer),
        "\"x\"",
        "once the workspace runs the surface it names, the change is taken in"
    );
}

/// A change is decided under the surface it names, never the one the workspace happens to run:
/// one naming a version the workspace ran before is taken in under that version, and one the
/// newer version refused stays refused once the workspace goes back a version or uninstalls the
/// app.
#[test]
fn a_change_is_decided_under_the_surface_it_names_and_a_refusal_stays_through_a_downgrade() {
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    run_version(&mut peer, Some(release_of(PINNED, "1.0.0")));
    run_version(&mut peer, Some(release_of(NEWER, "2.0.0")));
    let edit = edit_to(&peer, &key, "x", 1);
    receive(&mut peer, &guest, edit)
        .expect("a change naming a version the workspace ran is decided under it");
    assert_eq!(value(&peer), "\"x\"");

    // Naming the newer surface without the record moving to it: the newer surface refuses it.
    let refused = edit_to(&peer, &key, "y", 2);
    let refused = naming(refused, NEWER, &key);
    receive(&mut peer, &guest, refused.clone()).expect_err("the newer surface refuses it");
    run_version(&mut peer, Some(release_of(PINNED, "1.0.0")));
    peer.redecide_set_aside(at());
    receive(&mut peer, &guest, refused.clone())
        .expect_err("going back a version lets in nothing the newer surface refused");
    assert_eq!(value(&peer), "\"x\"", "going back a version merged nothing");
    // An app the workspace runs no more has its changes set aside: whether one was written
    // while it ran is not something the change says.
    run_version(&mut peer, None);
    peer.redecide_set_aside(at());
    let again = peer
        .receive_from(
            TransportOrigin::ServerDelta(guest.device_public_key),
            refused,
            at(),
        )
        .expect("set aside, not refused");
    assert!(again.deferred, "uninstalling sets the change aside");
    assert_eq!(value(&peer), "\"x\"", "uninstalling merged nothing");
}

/// Two copies of a workspace take in the same changes whatever order the changes and the
/// workspace's version changes reach them in: one that set a change aside and decided it again
/// at each version change ends where one that received the change last does.
#[test]
fn two_copies_take_in_the_same_set_aside_changes_whatever_order_they_come_in() {
    let (mut early, key, guest) = workspace_with(Role::Editor);
    let mut late = early.clone();
    let first = edit_to(&early, &key, "x", 1);
    let never_ran = naming(
        guest_write_at(
            &early,
            &key,
            |doc| doc.put(ROOT, "other", "z").unwrap(),
            edit_value(),
            None,
            1,
        ),
        NEWEST,
        &key,
    );
    let versions = [
        Some(release_of(NEWER, "2.0.0")),
        Some(release_of(PINNED, "1.0.0")),
        Some(release_of(NEWER, "2.0.0")),
    ];

    // The early copy has both changes before the workspace runs the record's version, and
    // decides them again at each version change.
    run_version(&mut early, versions[0].clone());
    for message in [never_ran.clone(), first.clone()] {
        let held = early
            .receive_from(
                TransportOrigin::ServerDelta(guest.device_public_key),
                message,
                at(),
            )
            .unwrap();
        assert!(held.deferred, "set aside, not refused");
    }
    for version in versions.iter().skip(1) {
        run_version(&mut early, version.clone());
        early.redecide_set_aside(at());
    }

    // The late copy has every version change first, then the changes, the other way round.
    for version in versions {
        run_version(&mut late, version);
    }
    for message in [first, never_ran] {
        let _ = late.receive_from(
            TransportOrigin::ServerDelta(guest.device_public_key),
            message,
            at(),
        );
    }

    assert_eq!(
        value(&early),
        "\"x\"",
        "the workspace ran the surface it names"
    );
    assert_eq!(
        value(&late),
        value(&early),
        "both copies took in the same change"
    );
    let other = |peer: &StatePeer| {
        AutoCommit::load(&peer.document(APP, RECORD).unwrap())
            .unwrap()
            .get(ROOT, "other")
            .unwrap()
            .is_some()
    };
    assert!(
        !other(&early) && !other(&late),
        "neither copy took in the change naming a surface the workspace never ran"
    );
}

/// An installed app's right to its own records is whether the workspace runs it and its grant
/// stands: installing gives it, uninstalling or a member taking the grant back takes it away, an
/// app the workspace only names pending has none, and a grant of that id the workspace kept from
/// before decides nothing.
#[test]
fn an_apps_own_records_are_its_while_it_is_installed() {
    use tilo_action_policy::{Answer, Authority, Context, TreePath};
    let (mut peer, _, _) = workspace_with(Role::Editor);
    let may_change = |peer: &StatePeer| {
        let policy = peer.governance().member_policy().unwrap();
        Authority::of_acting(&tilo_member_types::Acting::by_app(APP), &policy, &[])
            .decide(
                &TreePath::workspace(WORKSPACE).app(APP),
                ActionKind::Undoable,
                &Context::at_time(at()),
            )
            .answer
    };
    assert_eq!(
        may_change(&peer),
        Answer::Deny,
        "an app nobody installed keeps nothing"
    );
    let (owner_key, owner) = owner();
    assert!(
        peer.grant_app_records(&owner, APP, &owner_key, at())
            .unwrap()
    );
    assert_eq!(
        may_change(&peer),
        Answer::Deny,
        "a grant the workspace keeps without the app installed gives it nothing"
    );
    run_version(&mut peer, Some(release_of(PINNED, "1.0.0")));
    assert_eq!(
        may_change(&peer),
        Answer::Allow,
        "installing gives it its own records"
    );
    let stored = |peer: &StatePeer| {
        crate::members::stored(peer.admitted_workspace().unwrap(), WORKSPACE)
            .grants
            .iter()
            .any(|grant| grant.id == tilo_action_policy::roles::app_records_grant_id(APP))
    };
    assert!(
        stored(&peer),
        "installing still writes the grant an older build reads"
    );
    // A member taking it back takes its records away, while the app still runs.
    peer.revoke_app_records(&owner, APP, &owner_key, at())
        .unwrap();
    assert_eq!(
        may_change(&peer),
        Answer::Deny,
        "a grant its member took back stays taken back"
    );
    run_version(&mut peer, None);
    assert_eq!(
        may_change(&peer),
        Answer::Deny,
        "uninstalling takes its own records away"
    );
    assert!(
        !stored(&peer),
        "uninstalling still revokes the grant an older build reads"
    );
    // An app the workspace names but runs no version of keeps nothing, even with a grant.
    run_version(
        &mut peer,
        Some(crate::workspace_membership::AppRelease {
            app: APP.into(),
            pending: Some("No app source offers it yet".into()),
            ..crate::workspace_membership::AppRelease::default()
        }),
    );
    assert_eq!(
        may_change(&peer),
        Answer::Deny,
        "a pending app runs no version, so it keeps no records"
    );
}

/// The guest's `seq`th write of the record's value as `to`, made by the test app itself.
fn app_write(peer: &StatePeer, key: &SigningKey, to: &'static str, seq: u64) -> NeighbourMsg {
    let mut doc = AutoCommit::load(&peer.document(APP, RECORD).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    let heads = doc.get_heads();
    doc.put(ROOT, "value", to).unwrap();
    let context = ActionContext {
        what: Some(edit_value()),
        ..ActionContext::for_resource("tab:1", KIND, "Test")
    }
    .with_invoker(tilo_actions::ActionInvoker::admitted(
        &tilo_member_types::Acting::by_app(APP),
    ));
    doc.commit_with(CommitOptions::default().with_message(context.entry_in(&doc).unwrap()));
    signed_write_at(&mut doc, &heads, key, seq)
}

/// The test app's release installed by the owner, in `apps`.
fn installed_in(apps: &crate::WorkspaceApps) -> crate::WorkspaceApps {
    let (_, owner) = owner();
    apps.installing(
        APP,
        Some(crate::state::InstalledApp {
            release: release_of(PINNED, "1.0.0"),
            installed_by: hex::encode(owner.user_public_key),
            installed_at_ns: 0,
        }),
    )
}

/// Install the test app as the workspace's own install action does: the grant of its own records,
/// then the apps a copy reads. Answers the apps read and what reading them decided.
fn install(peer: &mut StatePeer) -> (crate::WorkspaceApps, crate::AdmissionReport) {
    let (owner_key, owner) = owner();
    peer.grant_app_records(&owner, APP, &owner_key, at())
        .expect("the owner installs the app");
    let installed = installed_in(&peer.apps());
    let read = peer
        .read_apps(installed.clone(), at())
        .expect("the install is news to the copy");
    (installed, read)
}

/// A copy that keeps no store decides an app's own writes by the apps its host last told it: it
/// takes in one the app made while installed, and sets the next one aside once the uninstall
/// reaches it, never refusing it, as it cannot tell whether the app wrote it before.
#[test]
fn a_copy_takes_an_installed_apps_write_and_sets_one_aside_once_the_uninstall_reaches_it() {
    // An app writes no more than the member whose device runs it may, and only while installed.
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    let (installed, _read) = install(&mut peer);
    let write = app_write(&peer, &key, "x", 1);
    receive(&mut peer, &guest, write).expect("an installed app keeps its own records");
    assert_eq!(value(&peer), "\"x\"");

    let _read = peer.read_apps(installed.installing(APP, None), at());
    let write = app_write(&peer, &key, "y", 2);
    let held = peer
        .receive_from(
            TransportOrigin::ServerDelta(guest.device_public_key),
            write,
            at(),
        )
        .expect("set aside, not refused");
    assert!(held.deferred, "the uninstall sets the app's write aside");
    assert_eq!(value(&peer), "\"x\"", "and merges nothing of it");
}

/// A copy whose apps trail the install sets the app's own write aside rather than refusing it,
/// and takes it in once the apps it reads show the app installed.
#[test]
fn an_apps_own_write_waits_for_the_install_a_copy_has_not_read() {
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    let write = app_write(&peer, &key, "x", 1);
    let held = peer
        .receive_from(
            TransportOrigin::ServerDelta(guest.device_public_key),
            write,
            at(),
        )
        .expect("set aside, not refused");
    assert!(held.deferred, "the copy has not read the install yet");
    assert_eq!(value(&peer), "\"seed\"");
    let _install = install(&mut peer);
    assert_eq!(value(&peer), "\"x\"", "reading the install takes it in");
}

/// An op names no heads of the apps it was written under, so a copy cannot tell an install it
/// has not read from an app id the workspace never installed: a writer naming one fills no more
/// than its share of what waits, the rest is let go, never refused, and asked for again once the
/// copy reads other apps.
#[test]
fn an_app_the_copy_never_read_installed_fills_no_more_than_its_writers_share() {
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    let count = u64::try_from(crate::MAX_HELD_FOR_GOVERNANCE_PER_WRITER).unwrap() + 4;
    let writes: Vec<_> = (1..=count)
        .map(|seq| app_write(&peer, &key, "x", seq))
        .collect();
    let origin = TransportOrigin::ServerDelta(guest.device_public_key);
    let mut let_go = Vec::new();
    for write in &writes {
        let report = peer
            .receive_from(origin, write.clone(), at())
            .expect("never refused");
        assert!(
            report
                .dropped
                .iter()
                .all(|dropped| !matches!(dropped.reason, crate::DropReason::Refused(_))),
            "let go to be asked for again, never refused"
        );
        let_go.extend(report.dropped.clone());
    }
    assert!(!let_go.is_empty(), "past its share a write is let go");
    let (_, read) = install(&mut peer);
    assert!(
        read.replay_wanted,
        "reading other apps asks for what was let go"
    );
    assert_eq!(value(&peer), "\"x\"", "what waited is taken in");
    for dropped in &let_go {
        let replayed = &writes[usize::try_from(dropped.sequence).unwrap() - 1];
        let report = peer.receive_from(origin, replayed.clone(), at()).unwrap();
        assert!(
            !report.deferred && report.dropped.is_empty(),
            "applies once replayed"
        );
    }
}

/// Only the app's own writes wait for its install: a member writing the app's records without
/// the right to is refused, installed or not.
#[test]
fn a_members_write_without_the_right_is_refused_whatever_the_apps() {
    let (mut peer, key, guest) = workspace_with(Role::Viewer);
    let write = edit_to(&peer, &key, "x", 1);
    receive(&mut peer, &guest, write).expect_err("a viewer edits nothing");
    let installed = installed_in(&peer.apps());
    let _read = peer.read_apps(installed, at());
    let write = edit_to(&peer, &key, "y", 2);
    receive(&mut peer, &guest, write).expect_err("installing the app gives the viewer nothing");
    assert_eq!(value(&peer), "\"seed\"");
}

/// The test app's surface after a version that took its title away: everything else as before.
struct WithoutTitle;

impl ReceiptSurface for WithoutTitle {
    fn kind(&self) -> &str {
        App.kind()
    }
    fn verb(&self, action: &str) -> Option<(ActionKind, Option<String>)> {
        App.verb(action)
    }
    fn editable(&self, path: &[PathStep]) -> bool {
        path.first() != Some(&PathStep::Field("title".into()))
    }
    fn footprint(&self, action: &ClaimedAction) -> Vec<UnitPath> {
        App.footprint(action)
    }
}

/// The test app's surfaces by version: the newer one has no title.
struct Versioned;

impl SurfaceSource for Versioned {
    fn surface(
        &self,
        _: &WrittenDocument<'_>,
        _: Option<&str>,
        named: Option<&[u8; 32]>,
    ) -> Option<Arc<dyn ReceiptSurface>> {
        Some(if named == Some(&NEWER) {
            Arc::new(WithoutTitle) as Arc<dyn ReceiptSurface>
        } else {
            Arc::new(App)
        })
    }
}

fn edit_title() -> Did {
    Did::Edit(FieldEdit {
        ty: KIND.into(),
        field: "title".into(),
        path: vec![PathStep::Field("title".into())],
        op: EditOp::Set,
        old: None,
        new: None,
        args: std::collections::BTreeMap::new(),
    })
}

/// A change an earlier version made is taken in only where the version the workspace runs
/// admits it too: a field the newer version removed is set aside while it runs, never refused,
/// and comes back once the workspace runs the earlier version again; a field both declare is
/// taken in at once.
#[test]
fn an_earlier_versions_change_is_decided_under_both_versions() {
    let (mut peer, key, guest) = workspace_with(Role::Editor);
    peer.set_surfaces(Surfaces::from_source(Arc::new(Versioned)));
    run_version(&mut peer, Some(release_of(PINNED, "1.0.0")));
    run_version(&mut peer, Some(release_of(NEWER, "2.0.0")));

    let both = edit_to(&peer, &key, "x", 1);
    receive(&mut peer, &guest, both).expect("a field both versions declare is taken in");
    assert_eq!(value(&peer), "\"x\"");

    let title = guest_write_at(
        &peer,
        &key,
        |doc| doc.put(ROOT, "title", "t").unwrap(),
        edit_title(),
        None,
        2,
    );
    let title_kept = |peer: &StatePeer| {
        AutoCommit::load(&peer.document(APP, RECORD).unwrap())
            .unwrap()
            .get(ROOT, "title")
            .unwrap()
            .is_some()
    };
    let held = peer
        .receive_from(
            TransportOrigin::ServerDelta(guest.device_public_key),
            title,
            at(),
        )
        .expect("set aside, not refused");
    assert!(held.deferred, "the running version removed the field");
    assert!(!title_kept(&peer));

    run_version(&mut peer, Some(release_of(PINNED, "1.0.0")));
    peer.redecide_set_aside(at());
    assert!(
        title_kept(&peer),
        "running the earlier version again takes the change in"
    );
}

/// While a version runs, a change naming another surface is decided under the running one too,
/// even on a copy that reads nothing of what the workspace ran: an earlier surface never gets its
/// change in alone, whatever this copy has taken in yet.
#[test]
fn a_change_naming_another_surface_is_never_decided_under_it_alone_while_one_runs() {
    use crate::state::{SurfaceGate, surface_gate};
    use std::collections::BTreeSet;
    let ran = |surfaces: &[[u8; 32]]| {
        let ran: BTreeSet<[u8; 32]> = surfaces.iter().copied().collect();
        move || ran
    };
    for (named, running, ran_before, gate, what) in [
        (
            Some(PINNED),
            Some(NEWER),
            ran(&[]),
            SurfaceGate::AlsoUnder(NEWER),
            "ran reads as nothing",
        ),
        (
            Some(PINNED),
            Some(NEWER),
            ran(&[PINNED, NEWER]),
            SurfaceGate::AlsoUnder(NEWER),
            "ran it",
        ),
        (
            Some(NEWEST),
            Some(NEWER),
            ran(&[PINNED, NEWER]),
            SurfaceGate::SetAside,
            "never ran it",
        ),
        (
            Some(NEWER),
            Some(NEWER),
            ran(&[]),
            SurfaceGate::Decide,
            "the running one",
        ),
        (
            None,
            Some(NEWER),
            ran(&[]),
            SurfaceGate::SetAside,
            "no surface, one running",
        ),
        (
            Some(PINNED),
            None,
            ran(&[]),
            SurfaceGate::Decide,
            "the app never ran",
        ),
        (
            Some(NEWEST),
            None,
            ran(&[PINNED]),
            SurfaceGate::SetAside,
            "uninstalled, never ran it",
        ),
        (
            None,
            None,
            ran(&[]),
            SurfaceGate::Decide,
            "nothing named, nothing running",
        ),
    ] {
        assert_eq!(surface_gate(named, running, ran_before), gate, "{what}");
    }
}

/// The one decision about a surface the workspace has not run sets a change aside, to be decided
/// again: it has no refusal to give, whatever the workspace runs, ran or uninstalled.
#[test]
fn a_surface_the_workspace_has_not_run_sets_a_change_aside() {
    use crate::state::SurfaceGate;
    let (mut peer, _, _) = workspace_with(Role::Editor);
    assert_eq!(
        peer.surface_gate(APP, Some(NEWEST)),
        SurfaceGate::Decide,
        "an app the workspace never ran is decided under the surface it names"
    );
    run_version(&mut peer, Some(release_of(NEWER, "2.0.0")));
    for (named, what) in [(None, "no surface"), (Some(NEWEST), "a surface never run")] {
        assert_eq!(
            peer.surface_gate(APP, named),
            SurfaceGate::SetAside,
            "{what}"
        );
    }
    assert_eq!(peer.surface_gate(APP, Some(NEWER)), SurfaceGate::Decide);
    run_version(&mut peer, Some(release_of(PINNED, "1.0.0")));
    run_version(&mut peer, Some(release_of(NEWER, "2.0.0")));
    assert_eq!(
        peer.surface_gate(APP, Some(PINNED)),
        SurfaceGate::AlsoUnder(NEWER),
        "an earlier version is decided under the running one too"
    );
    run_version(&mut peer, None);
    assert_eq!(peer.surface_gate(APP, Some(NEWEST)), SurfaceGate::SetAside);
    assert_eq!(peer.surface_gate(APP, Some(PINNED)), SurfaceGate::Decide);
    assert_eq!(peer.surface_gate(APP, None), SurfaceGate::Decide);
}
