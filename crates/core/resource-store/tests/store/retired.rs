//! A named Undo can leave a step alone when the workspace dropped its fields.
use super::*;
use automerge::ReadDoc as _;
use automerge::transaction::Transactable as _;
use collab_types::store::wire::{Command, Edit};
use tilo_resource_store::wire::{draft, retire, write};

const APP: &str = "so.tilo.board";
const NOTE: &str = "Note";

fn board_store() -> Store {
    let mut store = Store::new(crate::WORKSPACE);
    store
        .declare(Schema {
            types: vec![record_type(ISSUE), record_type(NOTE)],
            owners: BTreeMap::from([(ISSUE.into(), BTreeSet::from([APP.into()]))]),
            ..Schema::default()
        })
        .unwrap();
    store
}

fn call(invocation: &str) -> Stamp {
    Stamp {
        invoker: "09".repeat(32),
        ..stamp("edit", invocation)
    }
}

fn undo(step: &str, request: &str) -> Command {
    undo_as(step, call(request))
}

fn undo_as(step: &str, request: Stamp) -> Command {
    Command::Undo {
        invocation: step.into(),
        stamp: Stamp {
            verb: Stamp::UNDO_VERB.into(),
            undoes: Some(step.into()),
            ..request
        },
    }
}

fn gesture_edit(step: &str, gesture: tilo_actions::ActionId) -> Stamp {
    Stamp {
        context: Some(Box::new(tilo_actions::ActionContext {
            gesture: Some(gesture),
            ..Default::default()
        })),
        ..call(step)
    }
}

fn issue_at(store: &mut Store, title: &str, state: &str, edit: &Stamp) {
    store
        .put(ISSUE, "a", resource("board", "a0", title, state), edit)
        .unwrap();
}

fn started() -> Store {
    let mut store = board_store();
    issue_at(&mut store, "Draft", "open", &call("make"));
    store
}

fn migrate(store: &mut Store, expected: usize) {
    let retired = [
        ("Issue.title".into(), "old-title".into()),
        ("Issue.body".into(), "old-body".into()),
    ];
    let (writes, dropped, waiting) = retire(
        store,
        APP,
        (&[], &[], &retired),
        Some([3; 32]),
        Some([3; 32]),
        &call("migration").invoker,
    )
    .unwrap();
    assert!(!waiting);
    assert_eq!(dropped, expected);
    assert_eq!(writes.is_empty(), expected == 0);
    send(&writes, store);
}

fn reopen(source: &Store) -> Store {
    let mut store = board_store();
    for id in source.index().documents() {
        store
            .load(id, &source.document(id).unwrap().save())
            .unwrap();
    }
    store
}

fn heads(store: &Store) -> BTreeMap<String, Vec<automerge::ChangeHash>> {
    store
        .index()
        .documents()
        .map(|id| (id.to_owned(), store.document(id).unwrap().get_heads()))
        .collect()
}

fn fields_after(store: &Store) -> &BTreeMap<String, Cell> {
    &store.get(ISSUE, "a", &anyone).unwrap().fields
}

fn refused(store: &mut Store, step: &str) {
    let before = heads(store);
    let refusal = write(store, undo(step, "refused")).unwrap_err();
    assert!(refusal.written.is_empty());
    assert!(matches!(refusal.error, StoreError::History(ref why) if why == "nothing to undo"));
    assert_eq!(heads(store), before);
}

#[test]
fn a_retired_step_stays_inert_without_an_inverse_or_redo_after_reopening() {
    let mut store = started();
    issue_at(&mut store, "Final", "open", &call("rename"));
    migrate(&mut store, 1);
    for _ in 0..2 {
        let before = heads(&store);
        let by = call("rename").invoker;
        let history = store.steps(10, &by, &[]);
        assert!(history.0.iter().any(|step| step == "rename"));
        assert!(history.1.is_empty());
        assert!(
            draft(&mut store, undo("rename", "plan"))
                .unwrap()
                .is_empty()
        );
        for request in ["back", "again"] {
            assert!(
                write(&mut store, undo("rename", request))
                    .unwrap()
                    .is_empty()
            );
            assert!(!fields_after(&store).contains_key("title"));
            refused(&mut store, request);
        }
        refused(&mut store, "unknown");
        assert!(
            write(&mut store, undo("", "missing"))
                .unwrap_err()
                .written
                .is_empty()
        );
        let other = Stamp {
            invoker: "10".repeat(32),
            ..call("other")
        };
        assert!(
            write(&mut store, undo_as("rename", other))
                .unwrap_err()
                .written
                .is_empty()
        );
        migrate(&mut store, 0);
        assert_eq!(heads(&store), before);
        assert_eq!(store.steps(10, &by, &[]), history);
        store = reopen(&store);
    }
}

#[test]
fn a_mixed_step_reverses_only_the_live_field_once() {
    let mut store = started();
    issue_at(&mut store, "Final", "closed", &call("finish"));
    migrate(&mut store, 1);
    let mut store = reopen(&store);
    let writes = write(&mut store, undo("finish", "back")).unwrap();
    assert_eq!(writes.len(), 1);
    let inverse = Stamp::of(&writes[0].change).unwrap();
    assert_eq!(inverse.undoes.as_deref(), Some("finish"));
    assert_eq!(inverse.invocation, "back");
    for _ in 0..2 {
        assert_eq!(fields_after(&store)["state"], Cell::One("open".into()));
        assert!(!fields_after(&store).contains_key("title"));
        refused(&mut store, "finish");
        migrate(&mut store, 0);
        store = reopen(&store);
    }
}

#[test]
fn retirement_does_not_excuse_an_earlier_reversal() {
    let mut store = started();
    issue_at(&mut store, "Final", "open", &call("rename"));
    assert_eq!(write(&mut store, undo("rename", "back")).unwrap().len(), 1);
    assert_eq!(fields_after(&store)["title"], Cell::One("Draft".into()));
    refused(&mut store, "rename");
    migrate(&mut store, 1);
    for _ in 0..2 {
        refused(&mut store, "rename");
        refused(&mut store, "back");
        assert!(!fields_after(&store).contains_key("title"));
        migrate(&mut store, 0);
        store = reopen(&store);
    }
}

#[test]
fn another_members_recorded_inverse_also_counts_after_retirement() {
    let mut store = started();
    issue_at(&mut store, "Final", "open", &call("rename"));
    let other = Stamp {
        invoker: "10".repeat(32),
        ..call("back")
    };
    assert_eq!(
        write(&mut store, undo_as("rename", other)).unwrap().len(),
        1
    );
    assert_eq!(fields_after(&store)["title"], Cell::One("Draft".into()));
    migrate(&mut store, 1);
    let mut store = reopen(&store);
    refused(&mut store, "rename");
    assert!(!fields_after(&store).contains_key("title"));
}

#[test]
fn a_redone_field_is_an_active_original_when_it_retires() {
    let mut store = started();
    issue_at(&mut store, "Final", "open", &call("rename"));
    assert_eq!(write(&mut store, undo("rename", "back")).unwrap().len(), 1);
    assert_eq!(write(&mut store, undo("back", "redo")).unwrap().len(), 1);
    assert_eq!(fields_after(&store)["title"], Cell::One("Final".into()));
    migrate(&mut store, 1);
    let mut store = reopen(&store);
    let before = heads(&store);
    assert!(
        write(&mut store, undo("rename", "again"))
            .unwrap()
            .is_empty()
    );
    assert!(!fields_after(&store).contains_key("title"));
    assert_eq!(heads(&store), before);
}

#[test]
fn another_field_with_a_nested_title_keeps_its_own_inverse() {
    let mut store = started();
    let (heading, _) = store
        .edit_content(ISSUE, "a", &call("heading"), |tx, root| {
            let map = tx.put_object(root, "heading", automerge::ObjType::Map)?;
            tx.put(&map, "title", "Before")?;
            Ok(map)
        })
        .unwrap();
    store
        .edit_content(ISSUE, "a", &call("revise"), |tx, _| {
            tx.put(&heading, "title", "After")
        })
        .unwrap();
    migrate(&mut store, 1);
    let mut store = reopen(&store);
    assert_eq!(write(&mut store, undo("revise", "back")).unwrap().len(), 1);
    let (doc, _) = store.content(ISSUE, "a").unwrap().unwrap();
    assert_eq!(
        doc.get(heading, "title").unwrap().unwrap().0.as_str(),
        Some("Before")
    );
    assert!(!fields_after(&store).contains_key("title"));
}

#[test]
fn an_earlier_batch_write_cannot_answer_for_a_missing_invocation() {
    let mut store = started();
    migrate(&mut store, 1);
    let batch = || {
        Command::Batch(vec![
            Command::Put {
                kind: NOTE.into(),
                id: "b".into(),
                resource: resource("board", "a1", "Note", "open"),
                stamp: call("add-note"),
            },
            undo("missing", "back"),
        ])
    };
    let before = heads(&store);
    let refusal = draft(&mut store, batch()).unwrap_err();
    assert_eq!(refusal.written.len(), 1);
    assert_eq!(heads(&store), before);
    assert!(store.get(NOTE, "b", &anyone).is_none());
    let refusal = write(&mut store, batch()).unwrap_err();
    assert_eq!(refusal.written.len(), 1);
    assert_eq!(
        Stamp::of(&refusal.written[0].change).unwrap().invocation,
        "add-note"
    );
    assert!(store.get(NOTE, "b", &anyone).is_some());
    assert!(!fields_after(&store).contains_key("title"));
}

#[test]
fn another_records_retired_title_leaves_a_live_title_undoable_in_the_same_document() {
    let mut store = started();
    for (title, step) in [("Earlier", "new-note"), ("Later", "rename-note")] {
        store
            .put(
                NOTE,
                "b",
                resource("board", "a1", title, "open"),
                &call(step),
            )
            .unwrap();
    }
    let note = |s: &Store| s.get(NOTE, "b", &anyone).unwrap().clone();
    assert_eq!(
        note(&store).doc,
        store.get(ISSUE, "a", &anyone).unwrap().doc
    );
    migrate(&mut store, 1);
    let mut store = reopen(&store);
    assert_eq!(
        write(&mut store, undo("rename-note", "back"))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(note(&store).fields["title"], Cell::One("Earlier".into()));
    assert!(!fields_after(&store).contains_key("title"));
    refused(&mut store, "rename-note");
    refused(&mut store, "missing");
}

#[test]
fn retired_content_and_fields_of_one_gesture_leave_no_history_move() {
    let mut store = started();
    let gesture = tilo_actions::ActionId::new();
    issue_at(
        &mut store,
        "Final",
        "open",
        &gesture_edit("rename", gesture),
    );
    write(
        &mut store,
        Command::Edit {
            kind: ISSUE.into(),
            id: "a".into(),
            edits: vec![Edit::Splice {
                field: "body".into(),
                at: 0,
                delete: 0,
                insert: "Hello".into(),
            }],
            stamp: gesture_edit("type", gesture),
        },
    )
    .unwrap();
    migrate(&mut store, 1);
    let mut store = reopen(&store);
    let before = heads(&store);
    for step in ["rename", "type"] {
        assert!(write(&mut store, undo(step, "back")).unwrap().is_empty());
        let (doc, root) = store.content(ISSUE, "a").unwrap().unwrap();
        assert!(doc.get(root, "body").unwrap().is_none());
        assert!(!fields_after(&store).contains_key("title"));
    }
    assert_eq!(heads(&store), before);
}

#[test]
fn naming_a_retired_gesture_member_still_reverses_its_live_peer_only() {
    let mut store = started();
    let gesture = tilo_actions::ActionId::new();
    issue_at(
        &mut store,
        "Final",
        "open",
        &gesture_edit("rename", gesture),
    );
    issue_at(
        &mut store,
        "Final",
        "closed",
        &gesture_edit("finish", gesture),
    );
    let other = Stamp {
        invoker: "10".repeat(32),
        ..gesture_edit("other", gesture)
    };
    store
        .put(NOTE, "b", resource("board", "a1", "Note", "open"), &other)
        .unwrap();
    migrate(&mut store, 1);
    let mut store = reopen(&store);
    let writes = write(&mut store, undo("rename", "back")).unwrap();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        Stamp::of(&writes[0].change).unwrap().undoes.as_deref(),
        Some("rename")
    );
    assert_eq!(fields_after(&store)["state"], Cell::One("open".into()));
    assert!(!fields_after(&store).contains_key("title"));
    assert!(store.get(NOTE, "b", &anyone).is_some());
    refused(&mut store, "finish");
    refused(&mut store, "rename");
}

#[test]
fn a_missing_retirement_document_cannot_answer_a_named_undo() {
    let mut store = started();
    issue_at(&mut store, "Final", "open", &call("rename"));
    migrate(&mut store, 1);
    let before = heads(&store);
    let content = store.content_doc(ISSUE, "a").unwrap();
    let saved = store.evict(&content).unwrap();
    let refusal = write(&mut store, undo("rename", "back")).unwrap_err();
    assert!(refusal.written.is_empty());
    assert!(matches!(refusal.error, StoreError::History(ref why) if why != "nothing to undo"));
    assert!(!fields_after(&store).contains_key("title"));
    store.load(&content, &saved).unwrap();
    assert_eq!(heads(&store), before);
    assert!(
        write(&mut store, undo("rename", "retry"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(heads(&store), before);
}
