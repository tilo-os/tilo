//! The Rust Tally example (`examples/rust-tally`): a package whose tally, preferences, actions and
//! board are written in Rust. Its Rust actions change the tally as recorded changes that undo takes
//! back, the board's presses and an agent's call run them, the board draws the count over time as a
//! chart, and its preferences are the person's own, kept by the settings service and changed
//! through each field's setter, as a tilolang package's `prefs` are.

use std::cell::RefCell;
use std::rc::Rc;

use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_runtime::{EditOutcome, InvokeOutcome, ResourceRef, Value};
use tilolang_tilo::meta::MetaExt as _;
use tilolang_tilo::platform;
use tilolang_tilo::platform_apps;
use tilolang_tilo::publish::PlanRequest;

use crate::fixtures::{
    Registered, Replica, Workspace, action_id, bound_key, button, carry_rust, field_id, nodes,
    person, texts,
};

#[path = "../../../../examples/rust-tally/rust/src/lib.rs"]
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "the example is written as a package's author writes Rust, not to this workspace's lints"
)]
mod example;

const APP_TL: &str = include_str!("../../../../examples/rust-tally/app.tl");
const RUST_TL: &str = include_str!("../../../../examples/rust-tally/rust.tl");
const APP: &str = "so.tilo.example.rust-tally";

/// The setters the board's preference controls sent, as the app process sends them to the
/// settings service: the verb and its arguments.
type Sent = Rc<RefCell<Vec<(String, serde_json::Map<String, serde_json::Value>)>>>;

/// The settings service, as the app's runtime reaches it: a bound control's edit of a preference
/// is that field's setter.
struct Setters {
    sent: Sent,
}

impl Invoker for Setters {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        let Invocation::Edit {
            target,
            field,
            value,
            ..
        } = invocation
        else {
            return Invoked::Failed("the app sends only its preferences' edits".to_owned());
        };
        if let Some(refusal) = platform_apps::refuse_foreign_prefs(&target.id_string(), APP) {
            return Invoked::Refused(refusal);
        }
        self.sent
            .borrow_mut()
            .push(platform_apps::prefs_setter(field, value));
        Invoked::Done(Value::Unit)
    }
}

/// The person's preferences for the app, as its view names them.
fn preferences() -> ResourceRef {
    ResourceRef::parse_id(
        &platform::prefs_address(APP),
        format!("{APP}#Preferences").as_str(),
    )
    .expect("a resource id")
}

/// Ada's tally, its preferences read as the settings service publishes them, and the setters
/// the board sent.
fn tally() -> (Replica, ResourceRef, Sent) {
    carry_rust(APP, example::tally::Answers);
    let source = format!("{APP_TL}\n{RUST_TL}");
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(source.as_str(), "")]);
    ada.host.runtime().set_engine(Registered);
    let sent = Sent::default();
    ada.host.runtime().set_foreign_invoker(Setters {
        sent: Rc::clone(&sent),
    });
    publish(&ada, serde_json::json!({ "in_tens": false }));
    let root = ada.root(APP);
    ada.commit();
    (ada, root, sent)
}

/// The settings service publishes the app's preferences.
fn publish(r: &Replica, reading: serde_json::Value) {
    r.host
        .runtime()
        .set_reading(&preferences(), &reading.to_string())
        .expect("the preferences are read");
}

fn count(r: &Replica, at: &ResourceRef) -> i64 {
    match r.read(at, "count") {
        Value::Int(n) => n,
        other => panic!("a count: {other:?}"),
    }
}

fn invoke(r: &Replica, name: &str, args: Vec<Value>) -> Result<InvokeOutcome, String> {
    let meta = r.host.package(APP).unwrap().meta;
    let outcome = r
        .host
        .runtime()
        .invoke_action(&person("ada"), (action_id(&meta, name).as_str(), args))
        .map_err(|e| e.to_string());
    r.commit();
    outcome
}

fn done(outcome: &Result<InvokeOutcome, String>) -> bool {
    matches!(outcome, Ok(InvokeOutcome::Done(_)))
}

/// What `tilolang build` writes from the crate's module is the file the example ships.
#[test]
fn the_example_ships_what_its_crate_declares() {
    let declared = crate::rust_actions::declared(example::tally::SURFACE);
    assert_eq!(
        declared, RUST_TL,
        "examples/rust-tally/rust.tl is what the crate declares; write this:\n{declared}"
    );
}

/// The Rust record marked `#[prefs]` is the package's preferences: the settings service keeps
/// them, the board reads them, and its switch changes one through the field's setter.
#[test]
fn the_rust_preferences_are_the_person_s_and_change_through_their_setters() {
    let (ada, at, sent) = tally();
    let meta = ada.host.package(APP).unwrap().meta;
    assert_eq!(meta.prefs, vec![format!("{APP}#Preferences")]);

    let mut view = ada.view(APP);
    assert!(texts(&view).iter().any(|text| text == "Add one"));
    let switch = bound_key(&view, &field_id(&meta, "Preferences", "in_tens"));
    assert!(matches!(
        view.edit(&switch, &Value::Bool(true)),
        Ok(EditOutcome::Applied)
    ));
    assert_eq!(
        *sent.borrow(),
        vec![(
            "set-in-tens".to_owned(),
            serde_json::Map::from_iter([("value".to_owned(), serde_json::json!(true))])
        )],
        "the switch is the field's own setter"
    );

    // The settings service publishes the change: the board steps in tens.
    publish(&ada, serde_json::json!({ "in_tens": true }));
    view.poll_patches().unwrap();
    view.press(&button(view.tree(), "Add ten")).unwrap();
    ada.commit();
    assert_eq!(count(&ada, &at), 10);
}

/// A Rust action changes the tally, history holds each run, undo takes the last back, a refusal
/// changes nothing, and the board's press and an agent's call run the same action.
#[test]
fn the_tally_s_actions_run_from_a_press_and_an_agent_and_undo_takes_them_back() {
    let (ada, at, _) = tally();
    let mut view = ada.view(APP);
    view.press(&button(view.tree(), "Add one")).unwrap();
    ada.commit();
    assert!(done(&invoke(
        &ada,
        "add",
        vec![Value::resource(&at), Value::Int(41)]
    )));
    assert_eq!(count(&ada, &at), 42);
    let meta = ada.host.package(APP).unwrap().meta;
    let actions: Vec<String> = ada.versions(&at).iter().map(|v| v.action.clone()).collect();
    assert!(actions.contains(&action_id(&meta, "add")), "{actions:?}");
    assert!(ada.undo_last());
    assert_eq!(count(&ada, &at), 1, "undo takes the last addition back");

    let refused = invoke(
        &ada,
        "add",
        vec![Value::resource(&at), Value::Int(i64::MAX)],
    );
    assert!(!done(&refused), "{refused:?}");
    assert_eq!(count(&ada, &at), 1, "a refusal changes nothing");

    // An agent adds through the published surface, as `tilo do` and MCP do.
    let kind = meta.kind_of("Tally");
    let resource = at.id_string();
    let args = serde_json::Map::from_iter([("amount".to_owned(), serde_json::json!(4))]);
    let add = action_id(&meta, "add");
    ada.carry_out(&PlanRequest {
        app: APP,
        kind: &kind,
        action_id: &add,
        resource: Some(&resource),
        args: &args,
        caller: None,
        from: None,
    })
    .expect("the agent's call runs");
    ada.commit();
    assert_eq!(count(&ada, &at), 5);

    // The board draws where the count stood after each addition.
    view.poll_patches().unwrap();
    let chart = nodes(view.tree())
        .into_iter()
        .find(|node| node.kind == "ui.Chart")
        .expect("the board draws a chart");
    let series = format!("{:?}", chart.props.get("series"));
    assert!(
        series.contains("Float(1.0)") && series.contains("Float(5.0)"),
        "the chart's series is the count after each addition: {series}"
    );
}
