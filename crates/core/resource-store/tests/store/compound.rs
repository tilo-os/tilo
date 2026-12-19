use super::*;
use automerge::transaction::Transactable as _;
use std::sync::{Arc, Mutex};

fn call(verb: &str, invocation: &str) -> Stamp {
    Stamp {
        invoker: "09".repeat(32),
        ..stamp(verb, invocation)
    }
}

fn typed(verb: &str, id: &str) -> Stamp {
    Stamp {
        context: Some(Box::new(tilo_actions::ActionContext::for_resource(
            id, ISSUE, "Issue",
        ))),
        ..call(verb, "split")
    }
}

fn pair(second: &Stamp) -> (Store, String) {
    let mut store = issues();
    store
        .put(
            ISSUE,
            "a",
            resource("board", "a0", "Draft", "open"),
            &call("make", "start"),
        )
        .unwrap();
    let made = store
        .put(
            ISSUE,
            "b",
            resource("board", "a1", "Follow up", "open"),
            &typed("make", "b"),
        )
        .unwrap();
    store
        .put(ISSUE, "a", resource("board", "a0", "Final", "open"), second)
        .unwrap();
    (store, made[0].doc.clone())
}

#[test]
fn ambiguous_targets_leave_both_records_alone() {
    let mut other = typed("rename", "a");
    other.invoker = "10".repeat(32);
    let mut different_kind = typed("rename", "a");
    different_kind.context = Some(Box::new(tilo_actions::ActionContext::for_resource(
        "a", "Other", "Other",
    )));
    for second in [
        call("rename", "split"),
        typed("rename", "b"),
        other,
        different_kind,
    ] {
        let (mut store, doc) = pair(&second);
        let before = store.document(&doc).unwrap().save();
        let index = store.snapshot(&doc).unwrap();
        assert!(store.undo("split", &call("$undo", "back")).is_err());
        assert_eq!(store.document(&doc).unwrap().save(), before);
        assert_eq!(store.snapshot(&doc).unwrap(), index);
    }
}

#[test]
fn unreadable_content_keeps_placement_until_recovery() {
    let bytes = Arc::new(Mutex::new(None::<Vec<u8>>));
    let source = Arc::clone(&bytes);
    let mut store = Store::with_source(
        crate::WORKSPACE,
        Box::new(move |_| source.lock().unwrap().clone()),
    );
    store
        .declare(Schema {
            types: vec![record_type(ISSUE)],
            ..Schema::default()
        })
        .unwrap();
    let made = call("make", "start");
    let placed = store
        .put(ISSUE, "a", resource("board", "a0", "Trail", "open"), &made)
        .unwrap();
    let doc = &placed[0].doc;
    store
        .edit_content(ISSUE, "a", &made, |tx, root| tx.put(root, "note", "Lunch"))
        .unwrap();
    let content = store.content_doc(ISSUE, "a").unwrap();
    let saved = store.evict(&content).unwrap();
    let before = store.document(doc).unwrap().save();
    let index = store.snapshot(doc).unwrap();
    let undo = call("$undo", "back");
    *bytes.lock().unwrap() = Some(vec![0, 1, 2]);
    assert!(store.undo("start", &undo).is_err());
    assert!(store.get(ISSUE, "a", &|_| true).is_some(), "lost placement");
    assert_eq!(store.document(doc).unwrap().save(), before);
    assert_eq!(store.snapshot(doc).unwrap(), index);
    *bytes.lock().unwrap() = Some(automerge::Automerge::new().save());
    assert!(store.undo("start", &undo).is_err());
    assert_eq!(store.document(doc).unwrap().save(), before);
    assert_eq!(store.snapshot(doc).unwrap(), index);
    *bytes.lock().unwrap() = Some(saved);
    assert_eq!(store.undo("start", &undo).unwrap().len(), 2);
    assert!(store.get(ISSUE, "a", &|_| true).is_none());
    assert_eq!(
        store.undo("back", &call("$redo", "again")).unwrap().len(),
        2
    );
    assert_eq!(
        store.get(ISSUE, "a", &|_| true).unwrap().parent.as_deref(),
        Some("board")
    );
}

fn image(store: &Store, ids: &[String]) -> Vec<(Vec<u8>, Vec<u8>)> {
    ids.iter()
        .map(|id| {
            (
                store.document(id).unwrap().save(),
                store.snapshot(id).unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_late_refusal_keeps_the_entire_move_and_waiting_input_intact() {
    use collab_types::store::wire::Command;
    let (mut store, doc) = pair(&typed("rename", "a"));
    let mut docs = vec![doc.clone()];
    for n in 0..32 {
        let id = format!("item-{n}");
        let board = format!("board-{n}");
        let writes = store
            .put(
                ISSUE,
                &id,
                resource(&board, "a0", "Keep", "open"),
                &typed("make", &id),
            )
            .unwrap();
        docs.push(writes[0].doc.clone());
    }
    store
        .put(
            ISSUE,
            "a",
            resource("board", "a0", "Newer", "done"),
            &call("rename", "new"),
        )
        .unwrap();
    let mut sender = issues();
    sender
        .load(&doc, &store.document(&doc).unwrap().save())
        .unwrap();
    let first = sender
        .put(
            ISSUE,
            "a",
            resource("board", "a0", "News", "done"),
            &call("rename", "one"),
        )
        .unwrap();
    let second = sender
        .put(
            ISSUE,
            "a",
            resource("board", "a0", "Latest", "done"),
            &call("rename", "two"),
        )
        .unwrap();
    let admit = |_: &Proposal<'_>| true;
    assert!(deliver(&second, &mut store, &admit).is_empty());
    let before = image(&store, &docs);
    let steps = store.steps(10, &"09".repeat(32), &[]);
    assert!(store.undo("split", &call("$undo", "stale")).is_err());
    assert_eq!(image(&store, &docs), before);
    // The first step succeeds privately. The next one must not publish that prefix.
    let command = Command::UndoMany {
        invocations: vec!["new".into(), "split".into()],
        stamp: call("$undo", "all"),
    };
    let refused = tilo_resource_store::wire::write(&mut store, command).unwrap_err();
    assert!(refused.written.is_empty());
    assert_eq!(image(&store, &docs), before);
    assert_eq!(store.steps(10, &"09".repeat(32), &[]), steps);
    assert!(deliver(&first, &mut store, &admit).is_empty());
    assert_eq!(
        store.get(ISSUE, "a", &|_| true).unwrap().fields["title"],
        Cell::One("Latest".into())
    );
}

#[test]
fn split_step_survives_reload_and_leaves_other_documents_and_fields_alone() {
    let (mut store, doc) = pair(&typed("rename", "a"));
    let mut docs = vec![doc.clone()];
    for n in 0..64 {
        let id = format!("item-{n}");
        let board = format!("board-{n}");
        let writes = store
            .put(
                ISSUE,
                &id,
                resource(&board, "a0", "Keep", "open"),
                &typed("make", &id),
            )
            .unwrap();
        docs.push(writes[0].doc.clone());
    }
    let mut peer = issues();
    peer.load(&doc, &store.document(&doc).unwrap().save())
        .unwrap();
    let later = peer
        .put(
            ISSUE,
            "a",
            resource("board", "a0", "Final", "done"),
            &call("close", "later"),
        )
        .unwrap();
    assert!(deliver(&later, &mut store, &|_: &Proposal<'_>| true).is_empty());
    let load = |source: &Store| {
        let mut loaded = issues();
        for id in &docs {
            loaded
                .load(id, &source.document(id).unwrap().save())
                .unwrap();
        }
        loaded
    };
    let mut store = load(&store);
    let undo = store.undo("split", &call("$undo", "back")).unwrap();
    assert_eq!(undo.len(), 66);
    let read = |_: &str| true;
    for n in 0..64 {
        assert!(store.get(ISSUE, &format!("item-{n}"), &read).is_none());
    }
    let a = store.get(ISSUE, "a", &read).unwrap();
    assert_eq!(a.fields["title"], Cell::One("Draft".into()));
    assert_eq!(a.fields["state"], Cell::One("done".into()));
    let mut store = load(&store);
    let before = image(&store, &docs);
    let repeat = store.undo("split", &call("$undo", "repeat"));
    assert!(repeat.is_err() || repeat.unwrap().is_empty());
    assert_eq!(image(&store, &docs), before);
    let redo = store.undo("back", &call("$redo", "again")).unwrap();
    assert_eq!(redo.len(), 66);
    let store = load(&store);
    for n in 0..64 {
        let row = store.get(ISSUE, &format!("item-{n}"), &read).unwrap();
        assert_eq!(row.parent, Some(format!("board-{n}")));
    }
    assert!(store.get(ISSUE, "b", &read).is_some());
    let a = store.get(ISSUE, "a", &read).unwrap();
    assert_eq!(a.fields["title"], Cell::One("Final".into()));
    assert_eq!(a.fields["state"], Cell::One("done".into()));
}

#[test]
fn undo_disjoint_verbs_keeps_each_target_in_one_step() {
    let actor = "09".repeat(32);
    let (mut store, _) = pair(&typed("rename", "a"));
    let read = |_: &str| true;
    store
        .put(
            ISSUE,
            "a",
            resource("board", "a0", "Final", "done"),
            &call("close", "later"),
        )
        .unwrap();
    let undo = Stamp {
        undoes: Some("split".to_owned()),
        ..call("$undo", "back")
    };
    assert!(store.undo("missing", &undo).unwrap().is_empty());
    let writes = store.undo("split", &undo).unwrap();
    assert_eq!(writes.len(), 2);
    assert_eq!(writes[0].doc, writes[1].doc);
    for (write, (verb, id)) in writes.iter().zip([("rename", "a"), ("make", "b")]) {
        let applied = Stamp::of(&write.change).unwrap();
        assert_eq!(applied.invoker, actor);
        assert_eq!(applied.invocation, "back");
        assert_eq!(applied.undoes.as_deref(), Some("split"));
        assert_eq!(applied.verb, verb);
        let target = applied.context.unwrap().resource.unwrap();
        assert_eq!(target.id, id);
        assert_eq!(target.kind, ISSUE);
    }
    assert!(store.get(ISSUE, "b", &read).is_none());
    let a = store.get(ISSUE, "a", &read).unwrap();
    assert_eq!(a.fields["title"], Cell::One("Draft".into()));
    assert_eq!(a.fields["state"], Cell::One("done".into()));
    let redo = Stamp {
        undoes: Some("back".to_owned()),
        ..call("$redo", "again")
    };
    assert_eq!(store.undo("back", &redo).unwrap().len(), 2);
    assert!(store.get(ISSUE, "b", &read).is_some());
    assert_eq!(
        store.get(ISSUE, "a", &read).unwrap().fields["title"],
        Cell::One("Final".into())
    );
    store
        .put(
            ISSUE,
            "a",
            resource("board", "a0", "Changed", "done"),
            &call("rename", "new"),
        )
        .unwrap();
    assert!(
        store
            .undo(
                "again",
                &Stamp {
                    undoes: Some("again".to_owned()),
                    ..call("$undo", "stale")
                }
            )
            .is_err()
    );
    assert!(store.get(ISSUE, "b", &read).is_some());
    assert_eq!(
        store.get(ISSUE, "a", &read).unwrap().fields["title"],
        Cell::One("Changed".into())
    );
}

#[test]
fn peer_changes_on_an_independent_head_are_compared_by_field() {
    for overlap in [false, true] {
        let mut store = issues();
        let initial = store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Draft", "open"),
                &call("make", "start"),
            )
            .unwrap();
        let doc = &initial[0].doc;
        let mut peer = issues();
        assert!(deliver(&initial, &mut peer, &|_: &Proposal<'_>| true).is_empty());
        store
            .put(
                ISSUE,
                "b",
                resource("board", "a1", "Follow up", "open"),
                &typed("make", "b"),
            )
            .unwrap();
        store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", "Final", "open"),
                &typed("rename", "a"),
            )
            .unwrap();
        let mut by_peer = call("edit", "peer");
        by_peer.invoker = "10".repeat(32);
        let remote = peer
            .put(
                ISSUE,
                "a",
                resource(
                    "board",
                    "a0",
                    if overlap { "Peer" } else { "Draft" },
                    "done",
                ),
                &by_peer,
            )
            .unwrap();
        assert!(deliver(&remote, &mut store, &|_: &Proposal<'_>| true).is_empty());
        assert_eq!(store.heads_of(doc).len(), 2);
        let before = store.document(doc).unwrap().save();
        let result = store.undo("split", &call("$undo", "back"));
        if overlap {
            assert!(result.is_err());
            assert_eq!(store.document(doc).unwrap().save(), before);
            assert!(store.get(ISSUE, "b", &|_| true).is_some());
        } else {
            assert_eq!(result.unwrap().len(), 2);
            assert_eq!(
                store.get(ISSUE, "a", &|_| true).unwrap().fields["title"],
                Cell::One("Draft".into())
            );
        }
        assert_eq!(
            store.get(ISSUE, "a", &|_| true).unwrap().fields["state"],
            Cell::One("done".into())
        );
    }
}

#[test]
fn a_split_step_requires_the_other_documents_to_match_too() {
    for different_actor in [true, false] {
        let (mut store, doc) = pair(&typed("rename", "a"));
        let mut third = typed("make", "c");
        if different_actor {
            third.invoker = "10".repeat(32);
        }
        let other = store
            .put(ISSUE, "c", resource("other", "a0", "Keep", "open"), &third)
            .unwrap();
        if !different_actor {
            store
                .put(
                    ISSUE,
                    "c",
                    resource("other", "a0", "Later", "open"),
                    &call("rename", "later"),
                )
                .unwrap();
        }
        let docs = [doc, other[0].doc.clone()];
        let before = image(&store, &docs);
        assert!(store.undo("split", &call("$undo", "back")).is_err());
        assert_eq!(image(&store, &docs), before);
    }
}

fn history_steps(
    store: &mut Store,
    ids: &[&str],
    name: &str,
) -> Result<Vec<Written>, Box<tilo_resource_store::wire::Refused>> {
    tilo_resource_store::wire::write(
        store,
        collab_types::store::wire::Command::UndoMany {
            invocations: ids.iter().map(|id| (*id).to_owned()).collect(),
            stamp: call("$undo", name),
        },
    )
}

fn grouped() -> (Store, Vec<String>) {
    let mut store = issues();
    let mut docs = Vec::new();
    for n in 0..65 {
        let written = store
            .put(
                ISSUE,
                &format!("item-{n}"),
                resource(&format!("board-{n}"), "a0", "Cedar", "open"),
                &call("make", &format!("make-{n}")),
            )
            .unwrap();
        docs.push(written[0].doc.clone());
    }
    assert_eq!(docs.iter().collect::<BTreeSet<_>>().len(), 65);
    store
        .edit_content(ISSUE, "item-0", &call("write", "content"), |tx, root| {
            tx.put(root, "note", "Lunch")
        })
        .unwrap();
    docs.push(store.content_doc(ISSUE, "item-0").unwrap());
    store
        .put(
            ISSUE,
            "item-0",
            resource("board-0", "a0", "Maple", "open"),
            &call("rename", "one"),
        )
        .unwrap();
    store
        .put(
            ISSUE,
            "item-0",
            resource("board-0", "a0", "Maple", "done"),
            &call("close", "two"),
        )
        .unwrap();
    let before = image(&store, &docs);
    let command = collab_types::store::wire::Command::UndoMany {
        invocations: vec!["two".into(), "one".into()],
        stamp: call("$undo", "back"),
    };
    let draft = tilo_resource_store::wire::draft(&mut store, command).unwrap();
    assert_eq!(draft.len(), 2);
    assert_eq!(image(&store, &docs), before);
    let undo = history_steps(&mut store, &["two", "one"], "back").unwrap();
    assert_eq!(undo.len(), 2);
    assert!(undo.iter().all(|w| w.doc == docs[0]));
    let row = store.get(ISSUE, "item-0", &|_| true).unwrap();
    assert_eq!(row.fields["title"], Cell::One("Cedar".into()));
    assert_eq!(row.fields["state"], Cell::One("open".into()));
    assert_eq!(image(&store, &docs)[1..], before[1..]);
    (store, docs)
}

fn reopen(source: &Store, docs: &[String]) -> Store {
    let mut store = issues();
    for id in docs {
        store
            .load(id, &source.document(id).unwrap().save())
            .unwrap();
    }
    store
}

#[test]
fn grouped_redo_keeps_order_and_is_consumed_once_after_reload() {
    let (source, docs) = grouped();
    let mut store = reopen(&source, &docs);
    let before = image(&store, &docs);
    let actor = "09".repeat(32);
    let (_, redo) = store.steps(1, &actor, &[]);
    assert_eq!(redo, ["back"]);
    let writes = history_steps(&mut store, &[&redo[0]], "again").unwrap();
    assert_eq!(writes.len(), 2);
    for (write, verb) in writes.iter().zip(["rename", "close"]) {
        let s = Stamp::of(&write.change).unwrap();
        assert_eq!(s.verb, verb);
        assert_eq!(s.invoker, actor);
        assert_eq!(s.invocation, "again");
        assert_eq!(s.undoes.as_deref(), Some("back"));
        assert_eq!(write.doc, docs[0]);
    }
    let mut store = reopen(&store, &docs);
    let row = store.get(ISSUE, "item-0", &|_| true).unwrap();
    assert_eq!(row.parent.as_deref(), Some("board-0"));
    assert_eq!(row.fields["title"], Cell::One("Maple".into()));
    assert_eq!(row.fields["state"], Cell::One("done".into()));
    let final_image = image(&store, &docs);
    assert_eq!(final_image[1..], before[1..]);
    let repeated = history_steps(&mut store, &["back"], "repeat").unwrap_err();
    assert!(repeated.written.is_empty());
    assert_eq!(image(&store, &docs), final_image);
    assert!(
        store.steps(1, &actor, &[]).1.is_empty(),
        "consumed redo offered again"
    );
}

#[test]
fn grouped_redo_refuses_a_later_conflict_before_writing_either_field() {
    let (mut store, docs) = grouped();
    store
        .put(
            ISSUE,
            "item-0",
            resource("board-0", "a0", "Cedar", "review"),
            &call("review", "later"),
        )
        .unwrap();
    let before = image(&store, &docs);
    let err = history_steps(&mut store, &["back"], "again").unwrap_err();
    assert!(err.written.is_empty());
    assert_eq!(image(&store, &docs), before);
    let row = store.get(ISSUE, "item-0", &|_| true).unwrap();
    assert_eq!(row.fields["title"], Cell::One("Cedar".into()));
    assert_eq!(row.fields["state"], Cell::One("review".into()));
}

#[test]
fn grouped_redo_requires_a_unique_original_for_each_link() {
    // Two changes under one original call cannot be associated by verb alone.
    let mut store = issues();
    let made = store
        .put(
            ISSUE,
            "a",
            resource("board", "a0", "Draft", "open"),
            &call("make", "start"),
        )
        .unwrap();
    for title in ["Plan", "Maple"] {
        store
            .put(
                ISSUE,
                "a",
                resource("board", "a0", title, "open"),
                &call("rename", "one"),
            )
            .unwrap();
    }
    store
        .put(
            ISSUE,
            "a",
            resource("board", "a0", "Maple", "done"),
            &call("close", "two"),
        )
        .unwrap();
    assert_eq!(
        history_steps(&mut store, &["two", "one"], "back")
            .unwrap()
            .len(),
        2
    );
    let docs = [made[0].doc.clone()];
    let before = image(&store, &docs);
    let refused = history_steps(&mut store, &["back"], "again").unwrap_err();
    assert!(refused.written.is_empty());
    assert_eq!(image(&store, &docs), before);
}
