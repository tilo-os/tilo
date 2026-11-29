//! The counter example (`examples/apps/counter`): a number that changes only through its
//! actions. Its rules hold for every caller, each press is one undo step, a reset runs at once
//! and undo brings the count back, and a viewer is refused.

use std::sync::Arc;

use tilolang_runtime::{Actor, InvokeOutcome, ResourceRef, SourceWords, Value};
use tilolang_tilo::action::DynAction;
use tilolang_tilo::meta::MetaExt as _;
use tilolang_tilo::publish::{ActionTypes, PlanRequest, Planner, publish_resource};

use crate::fixtures::{Pane, Replica, Workspace, action_id, button, person};

const COUNTER: (&str, &str) = (
    include_str!("../../../../examples/apps/counter/app.tl"),
    include_str!("../../../../examples/apps/counter/app.ids"),
);
const APP: &str = "so.tilo.example.counter";
const LIMIT: i64 = 1_000_000;

/// Ada's counter, in a workspace of its own.
fn counter() -> (Replica, ResourceRef) {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[COUNTER]);
    let root = ada.root(APP);
    ada.commit();
    (ada, root)
}

fn count(r: &Replica, at: &ResourceRef) -> i64 {
    match r.read(at, "count") {
        Value::Int(n) => n,
        other => panic!("a count: {other:?}"),
    }
}

/// Run the action `name` as `who`, as any caller does: what the runtime answered.
fn invoke(r: &Replica, who: &str, name: &str, args: Vec<Value>) -> Result<InvokeOutcome, String> {
    let meta = r.host.package(APP).unwrap().meta;
    let outcome = r
        .host
        .runtime()
        .invoke_action(&person(who), (action_id(&meta, name).as_str(), args))
        .map_err(|e| e.to_string());
    r.commit();
    outcome
}

fn add(r: &Replica, at: &ResourceRef, amount: i64) -> Result<InvokeOutcome, String> {
    invoke(
        r,
        "ada",
        "add",
        vec![Value::resource(at), Value::Int(amount)],
    )
}

fn done(outcome: &Result<InvokeOutcome, String>) -> bool {
    matches!(outcome, Ok(InvokeOutcome::Done(_)))
}

/// An agent setting the count through the field edit every resource publishes.
fn field_edit(r: &Replica, at: &ResourceRef, value: i64) -> Result<DynAction, String> {
    let meta = r.host.package(APP).unwrap().meta;
    let kind = meta.kind_of("Counter");
    let resource = at.id_string();
    let args = serde_json::Map::from_iter([
        ("field".to_owned(), serde_json::json!("count")),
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

/// The action's rules are checked for every caller, and a refused call changes nothing.
#[test]
fn actions_validate_and_a_refusal_changes_nothing() {
    let (ada, at) = counter();
    assert!(done(&add(&ada, &at, 10)), "add ten");
    assert!(done(&add(&ada, &at, -3)), "subtract three");
    assert_eq!(count(&ada, &at), 7);

    assert!(done(&add(&ada, &at, LIMIT - 7)), "up to the limit");
    assert_eq!(count(&ada, &at), LIMIT);
    assert!(!done(&add(&ada, &at, 1)), "past the limit is refused");
    assert!(!done(&add(&ada, &at, i64::MIN)), "so is a huge subtraction");
    assert!(!done(&add(&ada, &at, i64::MAX)), "and a huge addition");
    assert_eq!(count(&ada, &at), LIMIT, "a refusal changes nothing");

    // An agent's edit of the field is no way around the rules: the count changes only through
    // the actions, so the generic field edit leaves it as it was.
    assert!(field_edit(&ada, &at, LIMIT + 1).is_err());
    assert_eq!(
        count(&ada, &at),
        LIMIT,
        "a field edit past the limit changes nothing"
    );
}

struct NoPlanner;

impl Planner for NoPlanner {
    fn plan(&self, _: &PlanRequest<'_>) -> Result<DynAction, String> {
        Err("this test reads what is published".to_owned())
    }
}

/// The published surface is what the palette, agents and scripts see: each action with its label
/// and typed parameters, and the reset marked as losing the count.
#[test]
fn every_action_is_published_with_its_parameters() {
    let (ada, _) = counter();
    let meta = ada.host.package(APP).unwrap().meta;
    let planner: Arc<dyn Planner> = Arc::new(NoPlanner);
    let types = ActionTypes::new(&meta, &planner, &SourceWords);
    let published = publish_resource(&types, "Counter", "c", "Counter");
    let ids: Vec<&str> = published
        .actions
        .iter()
        .map(|action| action.id.as_str())
        .collect();
    // The system's own actions come first, among them `edit-text`, the field edit an agent sets
    // a field with; the app's follow, in the order it declares them.
    assert_eq!(ids[ids.len() - 2..], ["add", "reset"], "{ids:?}");
    assert!(
        ids.contains(&tilolang_tilo::action::EDIT_TEXT_ACTION),
        "{ids:?}"
    );
    let add = published
        .actions
        .iter()
        .find(|action| action.id == "add")
        .unwrap();
    // An action that asks for an argument says so after its label, as a menu item that opens a
    // form does.
    assert_eq!(add.label, "Add to the count…");
    let params: Vec<&str> = add
        .params()
        .iter()
        .map(|param| param.name.as_ref())
        .collect();
    assert_eq!(params, ["amount"]);
    let reset = meta
        .actions
        .iter()
        .find(|action| action.name == "reset")
        .unwrap();
    assert_eq!(reset.role.as_deref(), Some("destructive"));
}

/// Buttons run the action with their own arguments; the count follows; each press is one undo
/// step, and redo brings it back.
#[test]
fn buttons_invoke_the_action_and_undo_reverts_each_press() {
    let (ada, at) = counter();
    let mut view = ada.view(APP);
    for label in ["−1", "+1", "+10", "Reset"] {
        let _ = button(view.tree(), label);
    }
    view.press(&button(view.tree(), "+10")).unwrap();
    ada.commit();
    view.press(&button(view.tree(), "−1")).unwrap();
    ada.commit();
    view.poll_patches().unwrap();
    assert_eq!(count(&ada, &at), 9);
    assert!(
        crate::fixtures::texts(&view).iter().any(|text| text == "9"),
        "the count follows the resource: {:?}",
        crate::fixtures::texts(&view)
    );
    assert!(ada.undo_last());
    assert_eq!(count(&ada, &at), 10, "one press is one undo step");
    assert!(
        ada.host
            .store()
            .redo_last(Some(&tilolang_tilo::personal::actor("ada")))
            .unwrap()
    );
    assert_eq!(count(&ada, &at), 9);
}

/// Undo takes a reset back, so the API runs it at once and asks nobody; one undo brings the
/// count back.
#[test]
fn reset_runs_at_once_and_undo_brings_the_count_back() {
    let (ada, at) = counter();
    assert!(done(&add(&ada, &at, 5)));
    let reset = invoke(&ada, "ada", "reset", vec![Value::resource(&at)]);
    assert!(done(&reset), "an undoable reset runs at once: {reset:?}");
    assert_eq!(count(&ada, &at), 0);
    assert!(ada.undo_last(), "the reset is one undo step");
    assert_eq!(count(&ada, &at), 5);
}

/// `who`'s access to a workspace ada owns, where bo reads and nothing more.
fn access(who: &str) -> tilo_action_policy::MemberAccess {
    use tilo_action_policy::{MemberAccess, Role, WorkspacePolicy};
    let mut policy = WorkspacePolicy::new("workspace", "ada");
    policy.members.insert("bo".to_owned(), Role::Viewer.into());
    MemberAccess::person(policy, who)
}

/// Permissions are enforced on every action: a viewer reads the count but cannot change it.
#[test]
fn a_viewer_cannot_count() {
    let base = Workspace::new();
    let (bo, _) = Replica::access("bo", base.fork(), &[COUNTER], Some(access("bo")));
    let at = bo.root(APP);
    bo.commit();
    assert!(!done(&invoke(
        &bo,
        "bo",
        "add",
        vec![Value::resource(&at), Value::Int(1)]
    )));
    assert_eq!(count(&bo, &at), 0);
}

/// The scenario stages its count through the same action a person uses.
#[test]
fn the_counted_scenario_stages_through_actions() {
    let (ada, at) = counter();
    let meta = ada.host.package(APP).unwrap().meta;
    let scenario = meta
        .scenarios
        .iter()
        .find(|scenario| scenario.name == "counted")
        .expect("the counted scenario");
    ada.host
        .runtime()
        .invoke_action(&person("ada"), (scenario.action.as_str(), vec![]))
        .unwrap();
    ada.commit();
    assert_eq!(count(&ada, &at), 42);
    assert_eq!(
        ada.versions(&at)
            .last()
            .map(|version| version.action.clone()),
        Some(action_id(&meta, "add")),
        "the count is staged by an addition"
    );
}

/// History says what each action did, in its own words, after who did it.
#[test]
fn history_says_what_each_action_did() {
    let ada: Actor = person("ada");
    let app = Pane::install_with_ids(&ada, COUNTER.0, COUNTER.1).rooted("Counter");
    let c = app.root_value();
    app.call("add", vec![c.clone(), Value::Int(10)]);
    app.call("reset", vec![c]);
    let said = app.history(app.root(), "en-US", "");
    let last: Vec<&String> = said.iter().rev().take(2).rev().collect();
    assert!(last[0].starts_with("Added 10"), "{said:?}");
    assert!(last[1].starts_with("Reset the count"), "{said:?}");
}
