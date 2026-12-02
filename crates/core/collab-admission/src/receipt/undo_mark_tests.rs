//! A step through history that marks a step taken back is decided by whose step it is: a member
//! takes back their own, and the steps an agent took for them, and someone else's only where they
//! may moderate the record.

use automerge::transaction::{CommitOptions, Transactable};
use automerge::{AutoCommit, ROOT};
use tilo_action_policy::{Answer, Context, Role, WorkspacePolicy};
use tilo_actions::{ActionContext, ActionInvoker, ActionKey, Did, HistoryOp, VerbCall};
use tilo_member_types::Acting;

use super::invoker_tests::{FILES, TREE, Tree, WORKSPACE, person, tree};
use super::*;

/// Ada edits the files and Bob too; Mo moderates.
fn members() -> WorkspacePolicy {
    let mut policy = WorkspacePolicy::new(WORKSPACE, "owner");
    policy.members.insert("ada".into(), Role::Editor.into());
    policy.members.insert("bob".into(), Role::Editor.into());
    policy.members.insert("mo".into(), Role::Moderator.into());
    policy
}

/// Write `file` into the tree as `by`.
fn write(doc: &mut AutoCommit, by: &Acting, file: &str) {
    doc.put(ROOT, file, "written").unwrap();
    let entry = ActionContext {
        what: Some(Did::Verb(VerbCall::new(
            ActionKey::new(FILES, TREE, "write"),
            [],
        ))),
        ..ActionContext::for_resource("tree", TREE, "Files")
    }
    .with_invoker(ActionInvoker::admitted(by));
    doc.commit_with(CommitOptions::default().with_message(entry.entry_in(&*doc).unwrap()));
}

/// `by`'s undo of the newest change of `doc`, which wrote `file`, as a cleartext op of that undo
/// alone: it takes the file back and marks the change undone.
fn undo_by(doc: &AutoCommit, by: &Acting, file: &str) -> collab_types::op::SignedOp {
    let mut doc = doc.clone();
    let heads = doc.get_heads();
    doc.delete(ROOT, file).unwrap();
    doc.put(
        ROOT,
        format!("{}{}", tilo_actions::UNDONE_KEY, heads[0]),
        true,
    )
    .unwrap();
    let entry = ActionContext {
        what: Some(Did::history(HistoryOp::Undo, 1, None)),
        ..ActionContext::for_resource("tree", TREE, "Files")
    }
    .with_invoker(ActionInvoker::admitted(by));
    doc.commit_with(CommitOptions::default().with_message(entry.entry_in(&doc).unwrap()));
    let payload = collab_types::op::DocumentMutation::Incremental(doc.save_after(&heads))
        .encode()
        .unwrap();
    collab_types::op::SignedOp::new_unsigned(
        payload,
        collab_types::document_artifact_id(FILES, WORKSPACE, "tree"),
        collab_types::Ed25519PublicKey::from_bytes([7; 32]),
        collab_types::document_attestation_id(FILES, WORKSPACE, "tree"),
        collab_types::role::OpKind::Change,
        std::time::SystemTime::UNIX_EPOCH,
        2,
    )
    .with_surface(Some([1; 32]))
}

/// How a receiver holding `holding` decides `op`, signed by `signer`'s device.
fn decided(
    op: &collab_types::op::SignedOp,
    holding: Option<&AutoCommit>,
    signer: &str,
) -> Result<Receipt, ReceiptRefusal> {
    let signer = person(&members(), signer);
    let cx = Context::at_secs(1);
    let allows = |invoker: Option<&Acting>, node: &TreePath, kind: ActionKind| {
        ChangeAuthor::answer(&signer, invoker, node, kind, &cx) == Answer::Allow
    };
    let surfaces = Surfaces::from_source(std::sync::Arc::new(Tree));
    decide_opened(
        (op, None),
        &tree(),
        (None, None, None),
        holding.map(AutoCommit::committed_document),
        &surfaces,
        &allows,
        (None, None),
    )
}

tilo_test_env::scenario! {
    fn an_undo_is_decided_by_whose_step_it_marks;

    phase another_members_step_is_moderation;
    {
        let ada = Acting::person("ada");
        let mut doc = AutoCommit::new();
        write(&mut doc, &ada, "notes.md");
        let bobs = undo_by(&doc, &Acting::person("bob"), "notes.md");
        assert_eq!(
            decided(&bobs, Some(&doc), "bob"),
            Err(ReceiptRefusal::NotYourStep),
            "an Editor may not take back Ada's step"
        );
        assert_eq!(
            ReceiptRefusal::NotYourStep.to_string(),
            "You can only undo your own changes here."
        );
        let mos = undo_by(&doc, &Acting::person("mo"), "notes.md");
        assert_eq!(
            decided(&mos, Some(&doc), "mo"),
            Ok(Receipt::Admit),
            "a Moderator may"
        );
        let hers = undo_by(&doc, &ada, "notes.md");
        assert_eq!(decided(&hers, Some(&doc), "ada"), Ok(Receipt::Admit), "and Ada herself");
    }

    phase the_person_takes_back_what_their_agent_did_for_them;
    {
        let agent = Acting::agent("claude", "ada").acting_for(Acting::person("ada"));
        let mut doc = AutoCommit::new();
        write(&mut doc, &agent, "draft.md");
        let hers = undo_by(&doc, &Acting::person("ada"), "draft.md");
        assert_eq!(decided(&hers, Some(&doc), "ada"), Ok(Receipt::Admit));
        let bobs = undo_by(&doc, &Acting::person("bob"), "draft.md");
        assert_eq!(decided(&bobs, Some(&doc), "bob"), Err(ReceiptRefusal::NotYourStep));
    }

    phase a_mark_of_a_step_not_held_yet_waits_for_it;
    {
        let mut doc = AutoCommit::new();
        write(&mut doc, &Acting::person("ada"), "notes.md");
        let bobs = undo_by(&doc, &Acting::person("bob"), "notes.md");
        assert_eq!(decided(&bobs, Some(&AutoCommit::new()), "bob"), Ok(Receipt::Hold));
    }
}
