//! An agent changes one paragraph of a note's rich text by the address block search names it
//! with (`tl:<app>:<id>#<field>.<place>`): the paragraph is spliced, the paragraphs beside it
//! keep their ids and marks, and the change is one version of the note.

use crate::args;
use serde_json::json;
use tilo_service::Service as _;
use tilolang_runtime::store::{Store as _, VersionKind};
use tilolang_runtime::{ResourceRef, Value};
use tilolang_service::ResourceService;
use tilolang_tilo::naming::resource_id;

use crate::IntoService as _;
use crate::fixtures::call;
use crate::fixtures::{Replica, Workspace, field_id, target};

use tilolang_tilo::fixtures::{DISCUSSION, NOTES};
const APP: &str = "so.tilo.notes";

/// Ada's notebook, published, and a note of three paragraphs whose first and last carry a mark:
/// the note, its published id (what a caller names it by) and the id of its body field (what an
/// address names its text by).
fn notebook() -> (ResourceService, ResourceRef, String, String) {
    let (ada, packages) = Replica::new("ada", Workspace::new(), &[DISCUSSION, NOTES]);
    let meta = packages.last().unwrap().meta.clone();
    let notebook = ada.host.root_of(APP).expect("the notebook");
    ada.commit();
    let note = target(&call(
        &ada,
        "ada",
        APP,
        "new_note",
        vec![
            Value::resource(&notebook),
            Value::text("Offsite"),
            Value::text("**First** paragraph.\n\nSecond paragraph.\n\nThe **third** paragraph."),
        ],
    ));
    ada.commit();
    let mut service = ada.into_service("ada");
    service.settle();
    let body = field_id(&meta, "Note", "body");
    let label = resource_id(APP, &note.id_string());
    (service, note, label, body)
}

/// The body of `note`, as the runtime reads it now.
fn body(service: &ResourceService, note: &ResourceRef) -> tilolang_runtime::rich::RichValue {
    match service.host().runtime().read(note, "body").unwrap() {
        Value::Rich(rich) => rich,
        other => panic!("a note's body is rich text: {other:?}"),
    }
}

/// The words of the paragraphs of `note`, in order.
fn paragraphs(service: &ResourceService, note: &ResourceRef) -> Vec<String> {
    body(service, note)
        .blocks
        .iter()
        .map(|block| block.text.clone())
        .collect()
}

/// The agent that edits the notes: a task acting for Ada.
fn agent() -> tilo_actions::ActionInvoker {
    tilo_actions::ActionInvoker::agent("task-1", "ada").acting_for("ada")
}

#[test]
fn an_agent_sets_one_paragraph_by_the_address_block_search_gives_it() {
    let (mut service, note, label, body_field) = notebook();
    let before = body(&service, &note);
    let marked = |at: usize| {
        before.blocks[at]
            .marks
            .iter()
            .any(|mark| mark.name == "strong")
    };
    assert!(marked(0) && marked(2), "the note's own marks: {before:?}");
    let versions = service.host().store().versions(&note).unwrap().len();

    // The second paragraph is set, by the address block search gives: the note, its body field
    // (by the id the document stores it under) and the paragraph's place.
    let started = service
        .invoke_for(
            &agent(),
            "",
            &label,
            "edit-block",
            &args(json!({
                "block": format!("{label}#{body_field}.1"),
                "text": "The budget is for bread, with **bold**.",
            })),
        )
        .expect("the paragraph is set");
    assert!(
        matches!(started, tilo_service::Started::Done(_)),
        "{started:?}"
    );

    let after = body(&service, &note);
    assert_eq!(
        paragraphs(&service, &note),
        [
            "First paragraph.",
            "The budget is for bread, with bold.",
            "The third paragraph.",
        ],
        "one paragraph changed, the others as they were"
    );
    assert_eq!(
        after.blocks[0], before.blocks[0],
        "the paragraph before keeps its id, its marks and its text"
    );
    assert_eq!(
        after.blocks[2], before.blocks[2],
        "the paragraph after keeps its id, its marks and its text"
    );
    assert!(
        after.blocks[1]
            .marks
            .iter()
            .any(|mark| mark.name == "strong"),
        "the paragraph set reads with the mark its Markdown gives it: {after:?}"
    );

    // History keeps the change as one version of the note, of the action it was made by.
    let versions_after = service.host().store().versions(&note).unwrap();
    assert_eq!(
        versions_after.len(),
        versions + 1,
        "one change, one version: {versions_after:?}"
    );
    let last = versions_after.last().unwrap();
    assert_eq!(last.action, "edit-block");
    assert_eq!(last.kind, VersionKind::Changed);
}

/// A note started from the notebook says nothing yet, and an agent writes its first paragraph:
/// the paragraph every text holds, which a new note's empty text stands for.
#[test]
fn an_agent_writes_the_first_paragraph_of_a_new_notes_empty_text() {
    let (ada, packages) = Replica::new("ada", Workspace::new(), &[DISCUSSION, NOTES]);
    let meta = packages.last().unwrap().meta.clone();
    let notebook = ada.host.root_of(APP).expect("the notebook");
    ada.commit();
    let made = |title: &str| {
        target(&call(
            &ada,
            "ada",
            APP,
            "new_note",
            vec![Value::resource(&notebook), Value::text(title)],
        ))
    };
    let note = made("Offsite");
    let other = made("Packing");
    ada.commit();
    let mut service = ada.into_service("ada");
    service.settle();
    let body_field = field_id(&meta, "Note", "body");
    let label = resource_id(APP, &note.id_string());
    let other_label = resource_id(APP, &other.id_string());
    assert!(
        body(&service, &note).blocks.is_empty(),
        "a note started from the notebook says nothing"
    );

    // Its heading is paragraph 0: written before the note said anything, the paragraph is the
    // only one the text then holds.
    service
        .invoke_for(
            &agent(),
            "",
            &label,
            "edit-block",
            &args(json!({
                "block": format!("{label}#{body_field}.0"),
                "text": "## Packing list",
            })),
        )
        .expect("a new note's first paragraph is written");
    assert_eq!(paragraphs(&service, &note), ["Packing list"]);

    // A paragraph put before an empty text's first one is the whole of what that text says.
    service
        .invoke_for(
            &agent(),
            "",
            &other_label,
            "insert-block",
            &args(json!({
                "block": format!("{other_label}#{body_field}.0"),
                "text": "passport",
            })),
        )
        .expect("a paragraph is put into an empty text");
    assert_eq!(paragraphs(&service, &other), ["passport"]);
}

#[test]
fn an_agent_puts_a_paragraph_in_and_removes_one_by_their_addresses() {
    let (mut service, note, label, body_field) = notebook();
    // A paragraph is put in by its place, named with the field's own name and no resource: the
    // address is the action's resource when it names none.
    service
        .invoke_for(
            &agent(),
            "",
            &label,
            "insert-block",
            &args(json!({ "block": "body.1", "text": "A line put before it." })),
        )
        .expect("a paragraph is put in");
    assert_eq!(
        paragraphs(&service, &note),
        [
            "First paragraph.",
            "A line put before it.",
            "Second paragraph.",
            "The third paragraph.",
        ]
    );

    // And one is taken out.
    service
        .invoke_for(
            &agent(),
            "",
            &label,
            "delete-block",
            &args(json!({ "block": format!("{label}#{body_field}.0") })),
        )
        .expect("the paragraph is removed");
    assert_eq!(
        paragraphs(&service, &note),
        [
            "A line put before it.",
            "Second paragraph.",
            "The third paragraph.",
        ]
    );

    // A place the text does not hold is refused with what it holds.
    let refused = service
        .invoke_for(
            &agent(),
            "",
            &label,
            "delete-block",
            &args(json!({ "block": format!("{label}#{body_field}.9") })),
        )
        .expect_err("there is no paragraph 9");
    assert!(
        format!("{refused:?}").contains("paragraph 9"),
        "the refusal says which place the text does not hold: {refused:?}"
    );
}

#[test]
fn note_search_lines_and_block_addresses_target_the_same_paragraph() {
    let (mut service, note, label, _) = notebook();
    let edit = |service: &mut ResourceService, block: &str, before: &str, text: &str| {
        service.invoke_for(
            &agent(),
            "",
            &label,
            "edit-block",
            &args(json!({
                "block": block, "before": before, "text": text
            })),
        )
    };
    for (i, words) in ["Crates", "Labels", "Badges"].iter().enumerate() {
        service
            .invoke_for(
                &agent(),
                "",
                &label,
                "edit-block",
                &args(json!({"block": format!("body.{i}"), "text": words})),
            )
            .unwrap();
        service.settle();
    }
    let tilo_service::Started::Done(found) = service
        .invoke_for(
            &agent(),
            "",
            &label,
            "find_text",
            &args(json!({"text":"s"})),
        )
        .unwrap()
    else {
        panic!("the search completes")
    };
    let matches = found.value.unwrap();
    let hits = matches.as_array().unwrap();
    assert_eq!(hits.len(), 3);
    for (i, words) in ["Crates", "Labels", "Badges"].iter().enumerate() {
        assert_eq!(hits[i]["at"], i + 1);
        assert_eq!(hits[i]["words"], *words);
        assert_eq!(hits[i]["block"], format!("{label}#body.{i}"));
    }
    let original = body(&service, &note);
    for wrong in ["body.1", "body.3", "another#body.0"] {
        assert!(
            edit(&mut service, wrong, "Crates", "Crates packed").is_err(),
            "{wrong}"
        );
        assert_eq!(body(&service, &note), original);
    }
    for hit in hits {
        let words = hit["words"].as_str().unwrap();
        let block = hit["block"].as_str().unwrap();
        edit(&mut service, block, words, &format!("{words} ready")).unwrap();
        service.settle();
    }
    assert_eq!(
        paragraphs(&service, &note),
        ["Crates ready", "Labels ready", "Badges ready"]
    );
    // An insertion moves the hit. The new paragraph at its old address has
    // the same length and final word, so the text diff alone could rebase.
    service
        .invoke_for(
            &agent(),
            "",
            &label,
            "insert-block",
            &args(json!({"block":"body.0","text":"Lights ready"})),
        )
        .unwrap();
    service.settle();
    let moved = body(&service, &note);
    assert!(
        edit(
            &mut service,
            "body.0",
            "Crates ready",
            "Crates ready packed"
        )
        .is_err()
    );
    assert_eq!(body(&service, &note), moved);

    // Two appends based on the same earlier reading still compose.
    edit(&mut service, "body.1", "Crates", "Crates packed").unwrap();
    service.settle();
    assert_eq!(
        paragraphs(&service, &note),
        [
            "Lights ready",
            "Crates ready packed",
            "Labels ready",
            "Badges ready"
        ]
    );
}

#[test]
fn retrying_a_displayed_paragraph_edit_never_inserts_the_same_text_twice() {
    let (mut service, note, label, _) = notebook();
    let edit = |service: &mut ResourceService, before: &str, text: &str| {
        service.invoke_for(
            &agent(),
            "",
            &label,
            "edit-block",
            &args(json!({
                "block": format!("{label}#body.0"), "before": before, "text": text
            })),
        )
    };
    for wanted in ["Crates ready today", "Crates now ready"] {
        service
            .invoke_for(
                &agent(),
                "",
                &label,
                "edit-block",
                &args(json!({"block":"body.0","text":"Crates ready"})),
            )
            .unwrap();
        service.settle();
        edit(&mut service, "Crates ready", wanted).unwrap();
        service.settle();
        let saved = body(&service, &note);
        assert_eq!(saved.blocks[0].text, wanted);
        let versions = service.host().store().versions(&note).unwrap().len();
        let retry = edit(&mut service, "Crates ready", wanted);
        service.settle();
        assert_eq!(body(&service, &note).blocks[0].text, wanted);
        assert!(retry.is_err());
        assert_eq!(body(&service, &note), saved);
        assert_eq!(
            service.host().store().versions(&note).unwrap().len(),
            versions
        );
    }
    // The same words can still be inserted intentionally from a fresh reading.
    edit(&mut service, "Crates now ready", "Crates now now ready").unwrap();
    service.settle();
    let fresh = "Crates now now ready";
    assert_eq!(paragraphs(&service, &note)[0], fresh);

    // Two independent replacements from that same reading still compose.
    edit(&mut service, fresh, "Boxes now now ready").unwrap();
    service.settle();
    edit(&mut service, fresh, "Crates now now shipped").unwrap();
    service.settle();
    assert_eq!(paragraphs(&service, &note)[0], "Boxes now now shipped");
}

#[test]
fn two_people_can_append_the_same_words_to_a_note() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[DISCUSSION, NOTES]);
    let root = ada.root(APP);
    ada.commit();
    let note = target(&ada.call(
        APP,
        "new_note",
        vec![
            Value::resource(&root),
            Value::text("Dispatch"),
            Value::text("Crates"),
        ],
    ));
    ada.commit();
    let ben = ada.fork("ben", &[DISCUSSION, NOTES]);
    assert_eq!(
        ada.host.runtime().read(&note, "body").unwrap(),
        ben.host.runtime().read(&note, "body").unwrap()
    );
    for writer in [&ada, &ben] {
        writer.call(
            APP,
            "append_to_note",
            vec![
                Value::resource(&root),
                Value::text("Dispatch"),
                Value::text("Ready"),
            ],
        );
        writer.commit();
    }
    ada.sync_with(&ben);
    for replica in [ada.into_service("ada"), ben.into_service("ben")] {
        assert_eq!(paragraphs(&replica, &note), ["Crates", "Ready", "Ready"]);
    }
}

#[test]
fn a_heading_keeps_the_paragraph_identity_and_inline_marks() {
    let (mut service, note, label, body_field) = notebook();
    let original = body(&service, &note);
    for level in [2, 0] {
        service
            .invoke_for(
                &agent(),
                "",
                &label,
                "edit-block",
                &args(json!({
                    "block": format!("{label}#{body_field}.0"),
                    "before":"First paragraph.", "text":"First paragraph.", "heading":level,
                })),
            )
            .unwrap();
        service.settle();
        let after = body(&service, &note);
        assert_eq!(after.blocks[0].id, original.blocks[0].id);
        assert_eq!(after.blocks[0].marks, original.blocks[0].marks);
        assert_eq!(after.blocks[1..], original.blocks[1..]);
        if level == 0 {
            assert_eq!(after.blocks, original.blocks);
        } else {
            assert!(after.markdown().starts_with("## **First** paragraph."));
        }
    }
}
