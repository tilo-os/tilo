//! The shared checklist example (`examples/apps/shared-checklist`): two devices of one checklist,
//! changed at once and then synced, as two members' machines would be. Each test is one rule of
//! the merge: concurrent adds keep both items, typing in one title merges, different fields of
//! one item never conflict and a register settles on one value, history says who did what, undo
//! takes back only the person's own steps, and the next item's title is nobody's change until it
//! is added.

use tilolang_runtime::{InvokeOutcome, ResourceRef, UiNode, Value, ViewInstance};
use tilolang_tilo::action::DynAction;
use tilolang_tilo::meta::MetaExt as _;
use tilolang_tilo::publish::PlanRequest;

use crate::fixtures::{
    Replica, Workspace, action_id, bound_key, button, field_id, nodes, person, target, texts,
};

const CHECKLIST: (&str, &str) = (
    include_str!("../../../../examples/apps/shared-checklist/app.tl"),
    include_str!("../../../../examples/apps/shared-checklist/app.ids"),
);
const APP: &str = "so.tilo.example.shared-checklist";

/// Ada's checklist, in a workspace of its own.
fn checklist() -> (Replica, ResourceRef) {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[CHECKLIST]);
    let root = ada.root(APP);
    ada.commit();
    (ada, root)
}

/// A second member's device holding everything `r` holds now.
fn fork(r: &Replica, name: &str) -> Replica {
    let other = r.fork(name, &[CHECKLIST]);
    other.root(APP);
    other.commit();
    other
}

/// Run the action `name` as the replica's person.
fn invoke(r: &Replica, name: &str, args: Vec<Value>) -> Result<InvokeOutcome, String> {
    let meta = r.host.package(APP).unwrap().meta;
    let outcome = r
        .host
        .runtime()
        .invoke_action(&person(&r.name), (action_id(&meta, name).as_str(), args))
        .map_err(|e| e.to_string());
    r.commit();
    outcome
}

/// Add an item titled `title`, and the item.
fn add(r: &Replica, at: &ResourceRef, title: &str) -> ResourceRef {
    match invoke(r, "add", vec![Value::resource(at), Value::text(title)]) {
        Ok(InvokeOutcome::Done(item)) => target(&item),
        other => panic!("add {title}: {other:?}"),
    }
}

fn items(r: &Replica, at: &ResourceRef) -> Vec<ResourceRef> {
    match r.read(at, "items") {
        Value::List(items) => items.iter().map(target).collect(),
        other => panic!("the items: {other:?}"),
    }
}

fn title(r: &Replica, item: &ResourceRef) -> String {
    match r.read(item, "title") {
        Value::Text(title) => title,
        other => panic!("a title: {other:?}"),
    }
}

fn done(r: &Replica, item: &ResourceRef) -> bool {
    r.read(item, "done") == Value::Bool(true)
}

/// The titles of the items, sorted.
fn titles(r: &Replica, at: &ResourceRef) -> Vec<String> {
    let mut titles: Vec<String> = items(r, at).iter().map(|item| title(r, item)).collect();
    titles.sort();
    titles
}

/// How many items are done, of how many.
fn progress(r: &Replica, at: &ResourceRef) -> (usize, usize) {
    let items = items(r, at);
    (
        items.iter().filter(|item| done(r, item)).count(),
        items.len(),
    )
}

/// Everything the checklist holds, as a test compares two devices' copies.
fn state(r: &Replica, at: &ResourceRef) -> (Value, Vec<(String, bool)>) {
    let mut held: Vec<(String, bool)> = items(r, at)
        .iter()
        .map(|item| (title(r, item), done(r, item)))
        .collect();
    held.sort();
    (r.read(at, "name"), held)
}

fn meta(r: &Replica) -> tilolang_runtime::meta::Meta {
    r.host.package(APP).unwrap().meta
}

/// Edit `field` of `ty` in `view`'s control bound to it, as the person typing does: the control
/// hands over its whole text and the store records what changed.
fn type_into(r: &Replica, view: &ViewInstance, ty: &str, field: &str, value: &str) {
    let key = bound_key(view, &field_id(&meta(r), ty, field));
    let outcome = view.edit(&key, &Value::text(value)).unwrap();
    assert!(
        matches!(outcome, tilolang_runtime::EditOutcome::Applied),
        "{field}: {outcome:?}"
    );
    r.commit();
}

/// Items have ids of their own, so two people adding at once keep both items.
#[test]
fn concurrent_adds_keep_both_items() {
    let (ada, at) = checklist();
    let grace = fork(&ada, "grace");
    add(&ada, &at, "Milk");
    add(&grace, &at, "Bread");
    ada.sync_with(&grace);
    assert_eq!(titles(&ada, &at), ["Bread", "Milk"]);
    assert_eq!(state(&ada, &at), state(&grace, &at));
}

/// Titles are collaborative text: typing in the same title at once merges.
#[test]
fn concurrent_typing_in_one_title_merges() {
    let (ada, at) = checklist();
    add(&ada, &at, "Buy milk");
    let grace = fork(&ada, "grace");
    type_into(&ada, &ada.view(APP), "Item", "title", "Buy oat milk");
    type_into(&grace, &grace.view(APP), "Item", "title", "Buy milk today");
    assert_eq!(titles(&ada, &at), ["Buy oat milk"]);
    assert_eq!(titles(&grace, &at), ["Buy milk today"]);
    ada.sync_with(&grace);
    assert_eq!(titles(&ada, &at), ["Buy oat milk today"]);
    assert_eq!(titles(&grace, &at), ["Buy oat milk today"]);
}

/// Two members typing at once in one title, each at their own end: the other's words reach a
/// device's store while its window still shows the title without them, as they do while a
/// person is mid-word, and the next letter typed there is made against what the window showed.
/// Both runs of letters stay, on both devices, and so does a check made meanwhile.
#[test]
fn typing_at_both_ends_keeps_both_while_the_others_words_arrive() {
    let (ada, at) = checklist();
    let item = add(&ada, &at, "Buy milk and bread");
    let grace = fork(&ada, "grace");
    let ada_view = ada.view(APP);
    let grace_view = grace.view(APP);
    type_into(&ada, &ada_view, "Item", "title", "Buy milk and bread t");
    type_into(&grace, &grace_view, "Item", "title", "OBuy milk and bread");
    let outcome = invoke(
        &ada,
        "check",
        vec![Value::resource(&item), Value::Bool(true)],
    );
    assert!(matches!(outcome, Ok(InvokeOutcome::Done(_))), "{outcome:?}");
    // Each one's last letter goes out; the other's store takes it in before its host hears.
    assert!(grace.doc.take_in(&ada.doc));
    assert!(ada.doc.take_in(&grace.doc));
    type_into(&ada, &ada_view, "Item", "title", "Buy milk and bread to");
    type_into(&grace, &grace_view, "Item", "title", "OaBuy milk and bread");
    ada.sync_with(&grace);
    assert_eq!(title(&ada, &item), "OaBuy milk and bread to");
    assert_eq!(title(&grace, &item), "OaBuy milk and bread to");
    assert!(done(&grace, &item), "ada's check stays");
    assert_eq!(state(&ada, &at), state(&grace, &at));
}

/// A run of typing is one step of the person's even while another member types in the same
/// title: the other's letters reach this device's store between two of the person's own, and
/// the window shows them by the next letter typed. One undo takes back the whole of the
/// person's run, and leaves the other member's word.
#[test]
fn a_run_of_typing_is_one_undo_while_the_others_letters_arrive() {
    let (ada, at) = checklist();
    let item = add(&ada, &at, "Buy milk and bread");
    let grace = fork(&ada, "grace");
    let ada_view = ada.view(APP);
    let grace_view = grace.view(APP);
    // Ada types her word at the title's end, and grace hers at its start.
    type_into(&ada, &ada_view, "Item", "title", "Buy milk and bread ");
    type_into(&ada, &ada_view, "Item", "title", "Buy milk and bread t");
    type_into(&grace, &grace_view, "Item", "title", "OBuy milk and bread");
    // Grace's word reaches Ada's store while Ada is mid-word, and the window shows it by the
    // next letter typed there.
    grace.send_to(&ada);
    type_into(&ada, &ada_view, "Item", "title", "OBuy milk and bread to");
    type_into(&ada, &ada_view, "Item", "title", "OBuy milk and bread tod");
    type_into(&ada, &ada_view, "Item", "title", "OBuy milk and bread toda");
    type_into(
        &ada,
        &ada_view,
        "Item",
        "title",
        "OBuy milk and bread today",
    );
    ada.sync_with(&grace);
    assert_eq!(title(&ada, &item), "OBuy milk and bread today");
    // One undo takes back Ada's whole run, and only that: grace's word stays.
    assert!(ada.undo_last());
    assert_eq!(title(&ada, &item), "OBuy milk and bread");
    ada.sync_with(&grace);
    assert_eq!(title(&grace, &item), "OBuy milk and bread");
}

/// A store that takes longer than the pause to write each letter does not end the burst the
/// person is in: each keystroke says when the person's window took it, and the run is timed by
/// that, never by when the store comes to write it. One undo takes the whole run back.
#[test]
fn a_slow_write_between_two_letters_does_not_end_the_burst() {
    let (ada, at) = checklist();
    let item = add(&ada, &at, "Buy milk");
    let view = ada.view(APP);
    // The pause is a pause in the person's typing, and the person here types a letter each
    // millisecond: a store that spends longer than the pause on each write is no pause of theirs.
    ada.host
        .store()
        .set_edit_pause(std::time::Duration::from_millis(5));
    let key = bound_key(&view, &field_id(&meta(&ada), "Item", "title"));
    let taken_at = 1_700_000_000_000;
    let mut text = String::from("Buy milk");
    for (n, letter) in " today".chars().enumerate() {
        text.push(letter);
        let outcome = view
            .edit_in(
                &key,
                &Value::text(text.as_str()),
                None,
                Some(taken_at + u64::try_from(n).unwrap()),
            )
            .unwrap();
        assert!(matches!(outcome, tilolang_runtime::EditOutcome::Applied));
        ada.commit();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(title(&ada, &item), "Buy milk today");
    assert!(ada.undo_last());
    assert_eq!(
        title(&ada, &item),
        "Buy milk",
        "one undo takes back the run the person typed, not the store's delays between its writes"
    );
}

/// A window that signs each of the person's keys sends every letter as a press of its own, and
/// the store writes each under that call, which the workspace checks it against. The letters are
/// still one burst: one undo takes the whole run back, and a redo brings it all back.
#[test]
fn a_run_of_signed_keystrokes_is_one_undo() {
    let (ada, at) = checklist();
    let item = add(&ada, &at, "Buy milk");
    let view = ada.view(APP);
    let store = ada.host.store();
    let before = ada.versions(&item).len();
    let mut text = String::from("Buy milk");
    for letter in " today".chars() {
        text.push(letter);
        store.serve(Some(uuid::Uuid::new_v4().to_string()));
        type_into(&ada, &view, "Item", "title", &text);
        store.serve(None);
    }
    assert_eq!(title(&ada, &item), "Buy milk today");
    let versions = ada.versions(&item);
    let keys = &versions[before..];
    assert_eq!(keys.len(), " today".len());
    assert!(keys[0].gesture.is_some());
    for pair in keys.windows(2) {
        assert_ne!(pair[0].invocation, pair[1].invocation);
        assert_eq!(pair[0].gesture, pair[1].gesture, "one entry in History");
    }
    assert!(ada.undo_last());
    assert_eq!(
        title(&ada, &item),
        "Buy milk",
        "one undo takes back every letter of the run, each a call of its own"
    );
    assert_eq!(
        store
            .redo_steps(1, Some(&tilolang_tilo::personal::actor("ada")))
            .unwrap(),
        1
    );
    assert_eq!(title(&ada, &item), "Buy milk today");
}

/// Different fields of one item never conflict, and a register written on both sides settles on
/// the same value everywhere.
#[test]
fn concurrent_edits_to_one_item_converge() {
    let (ada, at) = checklist();
    let milk = add(&ada, &at, "Milk");
    let grace = fork(&ada, "grace");
    let check = |r: &Replica, on: bool| {
        let outcome = invoke(r, "check", vec![Value::resource(&milk), Value::Bool(on)]);
        assert!(matches!(outcome, Ok(InvokeOutcome::Done(_))), "{outcome:?}");
    };
    check(&ada, true);
    type_into(&grace, &grace.view(APP), "Item", "title", "Oat milk");
    ada.sync_with(&grace);
    assert!(done(&ada, &milk), "ada's check stays");
    assert_eq!(title(&ada, &milk), "Oat milk", "and grace's title");
    assert_eq!(state(&ada, &at), state(&grace, &at));

    check(&ada, false);
    check(&grace, true);
    ada.sync_with(&grace);
    assert_eq!(
        state(&ada, &at),
        state(&grace, &at),
        "both devices settle on one value"
    );
}

/// Every edit and every action is a version attributed to whoever made it: ada's rename is an
/// edit of the name, grace's item is her `add`.
#[test]
fn history_is_attributed() {
    let (ada, at) = checklist();
    let grace = fork(&ada, "grace");
    type_into(&ada, &ada.view(APP), "Checklist", "name", "Groceries");
    add(&grace, &at, "Bread");
    ada.sync_with(&grace);
    let versions = ada.versions(&at);
    let name = field_id(&meta(&ada), "Checklist", "name");
    let added = action_id(&meta(&ada), "add");
    assert!(
        versions
            .iter()
            .any(|version| version.who.as_ref() == Some(&person("ada"))
                && version.fields.iter().any(|field| field.as_str() == name)
                && version.action != added),
        "ada edited the name: {versions:#?}"
    );
    assert!(
        versions.iter().any(
            |version| version.who.as_ref() == Some(&person("grace")) && version.action == added
        ),
        "grace added an item: {versions:#?}"
    );
}

/// History says each change in the words its action declares, after who made it.
#[test]
fn history_says_what_each_change_did() {
    let ada = person("ada");
    let app =
        crate::fixtures::Pane::install_with_ids(&ada, CHECKLIST.0, CHECKLIST.1).rooted("Checklist");
    let list = app.root_value();
    let milk = app.call("add", vec![list.clone(), Value::text("Milk")]);
    app.call("check", vec![milk.clone(), Value::Bool(true)]);
    app.call("clear_done", vec![list]);
    let said = app.history(app.root(), "en-US", "");
    let joined = said.join(" | ");
    for words in ["Added Milk", "Removed the checked items"] {
        assert!(
            said.iter().any(|s| s.starts_with(words)),
            "{words:?} in {joined}"
        );
    }
    let item = app.history(&target(&milk), "en-US", "");
    assert!(
        item.iter().any(|s| s.starts_with("Checked")),
        "the item's history says it was checked: {item:?}"
    );
}

/// Undo takes back my last step, not the member's that arrived after it.
#[test]
fn undo_takes_back_only_my_own_actions() {
    let (ada, at) = checklist();
    let grace = fork(&ada, "grace");
    let mut view = ada.view(APP);
    type_into(&ada, &view, "Checklist", "name", "Groceries");
    add(&grace, &at, "Bread");
    grace.send_to(&ada);
    view.poll_patches().unwrap();
    assert!(
        texts(&view).iter().any(|text| text == "0 of 1 done"),
        "the member's item shows: {:?}",
        texts(&view)
    );

    assert!(ada.undo_last());
    assert_eq!(
        ada.read(&at, "name"),
        Value::text(""),
        "my rename is undone"
    );
    assert_eq!(items(&ada, &at).len(), 1, "grace's item stays");
    assert!(
        ada.host
            .store()
            .redo_last(Some(&tilolang_tilo::personal::actor("ada")))
            .unwrap()
    );
    assert_eq!(ada.read(&at, "name"), Value::text("Groceries"));
}

/// Removing every checked item is one action, so one undo brings them back. The rows' boxes check
/// items through the action that settles `done`.
#[test]
fn clearing_checked_items_is_one_undo_step() {
    let (ada, at) = checklist();
    for title in ["Milk", "Bread", "Eggs"] {
        add(&ada, &at, title);
    }
    let mut view = ada.view(APP);
    let boxes: Vec<String> = nodes(view.tree())
        .into_iter()
        .filter(|node| node.kind == "ui.Checkbox")
        .map(|node| node.key.clone())
        .collect();
    assert_eq!(boxes.len(), 3, "a box on each row");
    for key in boxes.iter().take(2) {
        view.edit(key, &Value::Bool(true)).unwrap();
        ada.commit();
        view.poll_patches().unwrap();
    }
    assert_eq!(progress(&ada, &at), (2, 3));
    let cleared = invoke(&ada, "clear_done", vec![Value::resource(&at)]);
    assert!(
        matches!(cleared, Ok(InvokeOutcome::Done(_))),
        "an undoable clear runs at once and asks nothing: {cleared:?}"
    );
    assert_eq!(items(&ada, &at).len(), 1);
    assert!(ada.undo_last());
    assert_eq!(progress(&ada, &at), (2, 3));

    // With nothing checked there is nothing to clear: the action is refused, and says why.
    let (fresh, list) = checklist();
    add(&fresh, &list, "Milk");
    assert!(!matches!(
        invoke(&fresh, "clear_done", vec![Value::resource(&list)]),
        Ok(InvokeOutcome::Done(_))
    ));
}

/// An item needs a title: an empty one is refused, and the title is kept as typed, trimmed.
#[test]
fn an_item_needs_a_title() {
    let (ada, at) = checklist();
    assert!(!matches!(
        invoke(&ada, "add", vec![Value::resource(&at), Value::text("   ")]),
        Ok(InvokeOutcome::Done(_))
    ));
    assert!(items(&ada, &at).is_empty());
    add(&ada, &at, "  Milk ");
    assert_eq!(titles(&ada, &at), ["Milk"]);
}

/// `who`'s access to a workspace ada owns, where bo reads and nothing more.
fn access(who: &str) -> tilo_action_policy::MemberAccess {
    use tilo_action_policy::{MemberAccess, Role, WorkspacePolicy};
    let mut policy = WorkspacePolicy::new("workspace", "ada");
    policy.members.insert("bo".to_owned(), Role::Viewer.into());
    MemberAccess::person(policy, who)
}

/// An agent's or a script's edit of `field`, through the field edit every resource publishes.
fn field_edit(
    r: &Replica,
    at: &ResourceRef,
    field: &str,
    value: &str,
) -> Result<DynAction, String> {
    let kind = meta(r).kind_of("Checklist");
    let resource = at.id_string();
    let args = serde_json::Map::from_iter([
        ("field".to_owned(), serde_json::json!(field)),
        ("value".to_owned(), serde_json::json!(value)),
    ]);
    let done = r.carry_out(&PlanRequest {
        app: APP,
        kind: &kind,
        action_id: tilolang_tilo::action::EDIT_TEXT_ACTION,
        resource: Some(&resource),
        args: &args,
        caller: None,
        from: None,
    });
    r.commit();
    done
}

/// A viewer follows the checklist but cannot change it.
#[test]
fn a_viewer_follows_but_cannot_edit() {
    let (bo, _) = Replica::access("bo", Workspace::new(), &[CHECKLIST], Some(access("bo")));
    let at = bo.root(APP);
    bo.commit();
    assert!(field_edit(&bo, &at, "name", "Mine").is_err());
    assert_eq!(bo.read(&at, "name"), Value::text(""));
    let view = bo.view(APP);
    let name = bound_key(&view, &field_id(&meta(&bo), "Checklist", "name"));
    assert_eq!(
        view.find(&name).unwrap().props.get("enabled"),
        Some(&Value::Bool(false)),
        "the input disables itself"
    );
}

/// Every control that causes an effect is bound: to a field or to an action.
#[test]
fn every_control_is_bound() {
    let (ada, at) = checklist();
    add(&ada, &at, "Milk");
    crate::fixtures::every_control_is_bound(&ada.view(APP));
}

/// The text field the next item's title is typed into.
fn draft_input(view: &ViewInstance) -> String {
    nodes(view.tree())
        .into_iter()
        .find(|node: &&UiNode| {
            node.kind == "ui.TextInput"
                && node.props.get("placeholder") == Some(&Value::text("What needs doing?"))
        })
        .map(|node| node.key.clone())
        .expect("the field for the next item")
}

/// The next item's title is the window's own: nothing is written or synced until it is added,
/// and then it is one call of `add`.
#[test]
fn typing_the_next_item_writes_nothing_until_it_is_added() {
    let (ada, at) = checklist();
    let mut view = ada.view(APP);
    let versions = ada.versions(&at).len();
    view.edit(&draft_input(&view), &Value::text("Milk"))
        .unwrap();
    assert_eq!(ada.commit(), 0, "a draft is no change");
    assert_eq!(ada.versions(&at).len(), versions, "a draft is no version");
    view.poll_patches().unwrap();
    view.press(&button(view.tree(), "Add")).unwrap();
    ada.commit();
    assert_eq!(progress(&ada, &at), (0, 1));
    assert_eq!(titles(&ada, &at), ["Milk"]);
    assert_eq!(ada.versions(&at).len(), versions + 1, "one call of add");
    view.poll_patches().unwrap();
    assert_eq!(
        view.bound_value(&draft_input(&view)),
        Some(Value::text("")),
        "the field is empty for the next one"
    );
}
