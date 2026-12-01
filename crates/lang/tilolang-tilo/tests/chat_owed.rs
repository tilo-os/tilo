//! Actions Chat's Rust surface had that its tilolang one reaches through its own verbs: a view
//! sent and written again, a conversation's summary, a channel's place, and a file on a draft
//! that rides its message.

use std::rc::Rc;

use tilolang_runtime::blob::FileValue;
use tilolang_runtime::{Actor, InvokeOutcome, ResourceRef, Value};

use crate::fixtures::{Replica, Workspace, open_at, rich, target};

const CHAT: (&str, &str) = (
    include_str!("../../../../apps/tl/chat/app.tl"),
    include_str!("../../../../apps/tl/chat/app.ids"),
);

const APP: &str = "so.tilo.chat";

fn call(r: &Replica, action: &str, args: Vec<Value>) -> Value {
    r.call(APP, action, args)
}

/// A channel called `name`, made by ada.
fn channel(r: &Replica, name: &str) -> Value {
    let all = Value::resource(&r.host.root_of(APP).unwrap());
    r.commit();
    call(r, "new_channel", vec![all, Value::text(name)])
}

/// The drafts of the workspace's conversations, as the root keeps them.
fn drafts(r: &Replica) -> Vec<ResourceRef> {
    match r.read(&r.root(APP), "drafts") {
        Value::List(items) => items.iter().map(target).collect(),
        other => panic!("the app's drafts: {other:?}"),
    }
}

/// A sent view shows its title and carries its definition; its author writes it again, and the
/// same message then carries the new writing. A message with no view is refused.
#[test]
fn a_sent_view_is_written_again_by_its_author() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[CHAT]);
    let design = channel(&ada, "design");
    ada.commit();
    let message = call(
        &ada,
        "send_view",
        vec![
            design.clone(),
            Value::text("Build status"),
            Value::text("view builds() { text(\"green\") }"),
        ],
    );
    ada.commit();
    let at = target(&message);
    assert!(
        matches!(ada.read(&at, "sent_view"), Value::Text(view) if view.contains("green")),
        "the message carries the view it sent"
    );

    call(
        &ada,
        "rewrite_view",
        vec![
            message.clone(),
            Value::text("Build status now"),
            Value::text("view builds() { text(\"red\") }"),
        ],
    );
    ada.commit();
    assert!(
        matches!(ada.read(&at, "sent_view"), Value::Text(view) if view.contains("red")),
        "the same message carries the new writing"
    );

    // A message that carries no view is not one to write again.
    let said = call(
        &ada,
        "send",
        vec![design, rich("Just words."), Value::none()],
    );
    ada.commit();
    let meta = ada.host.package(APP).expect("Chat runs").meta;
    let id = crate::fixtures::action_id(&meta, "rewrite_view");
    let who = Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"));
    let refused = ada.host.runtime().invoke_action(
        &who,
        (
            id.as_str(),
            vec![said, Value::text("x"), Value::text("view v() { }")],
        ),
    );
    assert!(
        !matches!(refused, Ok(InvokeOutcome::Done(_))),
        "a message with no view is refused: {refused:?}"
    );
}

/// A conversation keeps the summary an agent wrote of what it holds, and a channel moves under a
/// category, both read back from the record.
#[test]
fn a_conversation_keeps_its_summary_and_a_channel_moves_to_its_category() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[CHAT]);
    let all = Value::resource(&ada.host.root_of(APP).unwrap());
    ada.commit();
    let design = channel(&ada, "design");
    ada.commit();
    call(
        &ada,
        "summarize",
        vec![design.clone(), Value::text("Two questions are open.")],
    );
    ada.commit();
    assert!(
        matches!(ada.read(&target(&design), "summary"), Value::Text(summary) if summary == "Two questions are open."),
    );

    let team = call(&ada, "new_category", vec![all.clone(), Value::text("Team")]);
    ada.commit();
    call(
        &ada,
        "move_channel",
        vec![
            all.clone(),
            design.clone(),
            Value::some(team.clone()),
            Value::Int(0),
        ],
    );
    ada.commit();
    let held = match ada.read(&target(&team), "channels") {
        Value::List(items) => items.iter().map(target).collect::<Vec<_>>(),
        other => panic!("the category's channels: {other:?}"),
    };
    assert!(
        held.iter()
            .any(|c| c.id_string() == target(&design).id_string()),
        "the channel stands in the category it was filed under"
    );

    // A category moves among the sidebar's places, its channels with it.
    let later = call(
        &ada,
        "new_category",
        vec![all.clone(), Value::text("Later")],
    );
    ada.commit();
    call(
        &ada,
        "move_category",
        vec![all, team.clone(), Value::Int(1)],
    );
    ada.commit();
    let places = match ada.read(&ada.root(APP), "channels") {
        Value::List(items) => items
            .iter()
            .map(target)
            .map(|p| p.id_string())
            .collect::<Vec<_>>(),
        other => panic!("the sidebar's places: {other:?}"),
    };
    assert_eq!(
        places,
        [target(&later).id_string(), target(&team).id_string(),],
        "the category moved after the one that was there"
    );
}

/// A file attached to a draft is the message's when the draft sends: the same change carries what
/// the person chose with what they wrote.
#[test]
fn a_file_attached_to_a_draft_rides_the_message_it_sends() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[CHAT]);
    let design = channel(&ada, "design");
    ada.commit();
    // Opening the channel makes ada's draft, the place a file is chosen onto; the composer is
    // bound to it, so what she types is what it holds.
    let mut view = open_at(&ada, &target(&design));
    ada.commit();
    let input = view
        .tree()
        .first_of_kind("ui.RichInput")
        .expect("the composer")
        .key
        .clone();
    view.edit(&input, &rich("Here it is.")).unwrap();
    ada.commit();
    let draft = drafts(&ada).pop().expect("ada's draft");
    let file = Value::File(Rc::new(FileValue::new(
        "Plan.md",
        "text/markdown",
        12,
        "ab".repeat(32),
    )));
    call(
        &ada,
        "attach",
        vec![Value::resource(&draft), Value::List(vec![file])],
    );
    ada.commit();
    let message = call(
        &ada,
        "send",
        vec![
            design,
            rich("Here it is."),
            Value::none(),
            Value::List(vec![]),
            Value::text(""),
            Value::some(Value::resource(&draft)),
        ],
    );
    ada.commit();
    let carried = match ada.read(&target(&message), "attachments") {
        Value::List(items) => items.len(),
        other => panic!("the message's attachments: {other:?}"),
    };
    assert_eq!(carried, 1, "the file the draft carried rides the message");
}
