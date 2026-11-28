//! Writer's recorded changes over the device's one resource store: a person's writing is kept as
//! a change stamped with who made it, and accepting one is a step their window's undo takes back.

use tilolang_runtime::Actor;
use tilolang_runtime::Value;
use tilolang_tilo::host::Host;
use tilolang_tilo::runtime::ids::MemberId;

const SOURCE: &str = concat!(
    include_str!("../../../../apps/tl/word-processor/app.tl"),
    "\n",
    include_str!("../../../../apps/tl/word-processor/views.tl"),
);
const IDS: &str = include_str!("../../../../apps/tl/word-processor/app.ids");
const DISCUSSION: &str = include_str!("../../../../apps/tl/discussion/app.tl");
const DISCUSSION_IDS: &str = include_str!("../../../../apps/tl/discussion/app.ids");

fn ada() -> Actor {
    Actor::from(MemberId::person("ada"))
}

/// One paragraph of `words`, as a rich-text editor reports the value its gesture made.
fn paragraphs(words: &[&str]) -> tilo_ui_graph::rich::RichText {
    tilo_ui_graph::rich::RichText {
        blocks: words
            .iter()
            .map(|text| tilo_ui_graph::rich::Block {
                kind: "paragraph".to_owned(),
                text: (*text).to_owned(),
                ..tilo_ui_graph::rich::Block::default()
            })
            .collect(),
        embeds: Vec::new(),
        styles: std::collections::BTreeMap::new(),
    }
}

/// What the document's body says now.
fn body(host: &Host, doc: &tilolang_runtime::ResourceRef) -> Value {
    host.runtime().read(doc, "body").unwrap()
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one recording, one accept and one undo read as the flow they are"
)]
fn accepting_a_recorded_change_is_one_step_the_window_takes_back() {
    let host = Host::new(ada(), || None).expect("a host");
    host.set_clock(|| "2026-11-28T10:00:00Z".to_owned());
    host.load_builtin(DISCUSSION, DISCUSSION_IDS)
        .expect("the discussion loads");
    host.runtime()
        .create_root("Comments")
        .expect("the discussion's root is the workspace's comments");
    let writer = host.load_builtin(SOURCE, IDS).expect("the writer loads");
    let action = |name: &str| {
        writer
            .meta
            .actions
            .iter()
            .find(|action| action.name == name)
            .unwrap_or_else(|| panic!("the writer publishes `{name}`"))
            .id
            .clone()
    };
    let call = |name: &str, args: Vec<Value>| {
        host.runtime()
            .invoke_action(&ada(), (action(name).as_str(), args))
            .unwrap_or_else(|error| panic!("{name}: {error:?}"))
    };
    let doc = host
        .runtime()
        .create_root("Document")
        .expect("the document");
    call(
        "set_recording",
        vec![Value::resource(&doc), Value::Bool(true)],
    );
    let view = writer
        .meta
        .views
        .iter()
        .find(|view| view.name == "writer")
        .expect("the window's view")
        .id
        .clone();
    let mut window = host
        .runtime()
        .open_view(&ada(), &view, vec![Value::resource(&doc)])
        .expect("the window opens");
    let editor = window.tree().of_kind("ui.BlockEditor")[0].key.clone();
    let held = match body(&host, &doc) {
        Value::Rich(rich) => rich,
        other => panic!("the body reads {other:?}"),
    };
    let base = tilolang_runtime::rich::wire_of(&held);
    window
        .edit_rich(
            &editor,
            &tilo_ui_graph::rich::RichEdits {
                base,
                now: paragraphs(&["The cat sat."]),
                record: true,
                accepted: false,
            },
        )
        .expect("the words are written");
    window.poll_patches().expect("the window draws again");
    window
        .edit_rich(
            &editor,
            &tilo_ui_graph::rich::RichEdits {
                base: paragraphs(&["The cat sat."]),
                now: paragraphs(&["The dog sat."]),
                record: true,
                accepted: false,
            },
        )
        .expect("the change is recorded");
    let written = match body(&host, &doc) {
        Value::Rich(rich) => rich,
        other => panic!("the body reads {other:?}"),
    };
    assert!(
        written.blocks[0].text.contains("cat"),
        "the words removed are kept as a change: {written:?}"
    );
    assert!(
        written.blocks[0]
            .marks
            .iter()
            .any(|mark| (mark.name == "ins" || mark.name == "del") && mark.value.as_str().is_some()),
        "the change is stamped: {written:?}"
    );

    // Accepting every change is a step of the person's: their window's undo takes it back.
    call("accept_change", vec![Value::resource(&doc)]);
    let accepted = match body(&host, &doc) {
        Value::Rich(rich) => rich,
        other => panic!("the body reads {other:?}"),
    };
    assert!(accepted.blocks[0].text.contains("dog"), "{accepted:?}");
    assert!(accepted.blocks[0].marks.is_empty(), "{accepted:?}");
    assert!(
        host.store()
            .undo_last(Some(&ada()))
            .expect("the store takes it back"),
        "accepting was a step the person takes back"
    );
    let undone = match body(&host, &doc) {
        Value::Rich(rich) => rich,
        other => panic!("the body reads {other:?}"),
    };
    assert!(
        undone.blocks[0].text.contains("cat"),
        "the change stands again after the undo: {undone:?}"
    );
    assert!(
        undone.blocks[0]
            .marks
            .iter()
            .any(|mark| mark.name == "ins" || mark.name == "del"),
        "and so does its stamp: {undone:?}"
    );
}
