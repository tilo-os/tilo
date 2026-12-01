//! A package whose type, actions and view are written in Rust: the `--rust` template, whose
//! crate's `#[tilolang_rust::package]` module declares the `Tally` type, the actions on it and the
//! board that shows it. What it declares is the package's own (`rust.tl`, which `tilolang build`
//! writes from the crate's module), so a Rust action runs through the runtime as a tilolang action
//! does: it changes the tally as recorded changes, it is in history and undo takes it back, a
//! refusal changes nothing, the window's press runs it, an agent's call through the published
//! surface runs it, and the surface publishes it with a tilolang action's contract. The board is a
//! view of the package: its field is bound to the tally's words, it follows the tally, and its
//! words read in the person's language.
//!
//! The crate is the template's own source, built for this machine and registered as the package's
//! engine as the runtime registers the wasm module it carries; `carried.rs` runs that module.

use std::sync::{Arc, Once};

use tilo_actions::ActionKind;
use tilolang_runtime::{InvokeOutcome, ResourceRef, SourceWords, Value};
use tilolang_rust::Package as _;
use tilolang_tilo::action::DynAction;
use tilolang_tilo::meta::MetaExt as _;
use tilolang_tilo::publish::{ActionTypes, PlanRequest, Planner, publish_resource};

use crate::fixtures::{
    Replica, Workspace, action_id, bound_key, button, field_id, person, texts_props_held,
};

#[path = "../../tilo-app-builder/templates/tl/rust/rust/src/lib.rs"]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "the template is written as a package's author writes Rust, not to this workspace's lints"
)]
mod template;

const APP_TL: &str = include_str!("../../tilo-app-builder/templates/tl/rust/app.tl");
const RUST_TL: &str = include_str!("../../tilo-app-builder/templates/tl/rust/rust.tl");
const APP: &str = "so.tilo.template.rust";

/// The crate, as the package's engine: what the runtime's wasm host answers with the module.
struct Crate;

impl tilolang_engine::Provider for Crate {
    fn call(&self, op: &str, input: &str) -> Result<String, String> {
        template::tally::Answers.call(op, input)
    }

    fn view(&self, name: &str, input: &str) -> Result<String, String> {
        template::tally::Answers
            .view(name, input)
            .map(|node| node.to_json())
    }
}

/// The device's engine work as an app's process answers it: from the engines registered with
/// [`tilolang_engine`], where the runtime registers the Rust a package carries.
struct Registered;

impl tilolang_runtime::host_work::EngineHost for Registered {
    fn call(&self, app: &str, op: &str, input: &str) -> Result<String, String> {
        tilolang_engine::answer(app, op, input)
    }

    fn start(
        &self,
        _: &str,
        op: &str,
        _: &str,
        _: &tilolang_runtime::host_work::JobHandlers,
    ) -> Result<String, String> {
        Err(format!("`{op}` is no job of this package"))
    }

    fn job(&self, _: &str) -> Result<Option<serde_json::Value>, String> {
        Ok(None)
    }

    fn cancel(&self, _: &str) -> bool {
        false
    }
}

/// The package's sources: its own file and the declarations its crate's module carries.
fn source() -> String {
    format!("{APP_TL}\n{RUST_TL}")
}

/// Ada's tally, in a workspace of its own.
fn tally() -> (Replica, ResourceRef) {
    static CARRIED: Once = Once::new();
    CARRIED.call_once(|| {
        tilolang_engine::register_carried(APP, Arc::new(Crate)).expect("the crate registers");
    });
    let source = source();
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(source.as_str(), "")]);
    ada.host.runtime().set_engine(Registered);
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

fn words(r: &Replica, at: &ResourceRef) -> String {
    match r.read(at, "words") {
        Value::Text(text) => text,
        other => panic!("words: {other:?}"),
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

/// What `tilolang build` writes from the crate's module is the file the template ships: a
/// package made from it checks before its first build, and that build changes nothing.
#[test]
fn the_template_ships_what_its_crate_declares() {
    let mut module = b"\0asm\x01\0\0\0".to_vec();
    let mut payload = Vec::new();
    let name = tilolang::carried_rust::SURFACE_SECTION;
    payload.push(u8::try_from(name.len()).unwrap());
    payload.extend_from_slice(name.as_bytes());
    payload.extend_from_slice(template::tally::SURFACE.as_bytes());
    module.push(0);
    let mut len = payload.len();
    loop {
        let byte = u8::try_from(len & 0x7f).unwrap();
        len >>= 7;
        if len == 0 {
            module.push(byte);
            break;
        }
        module.push(byte | 0x80);
    }
    module.extend_from_slice(&payload);
    let declared = tilolang::carried_rust::declarations(&module, "rust")
        .unwrap()
        .expect("the crate declares its surface");
    assert_eq!(
        declared, RUST_TL,
        "templates/tl/rust/rust.tl is what the crate declares; write this:\n{declared}"
    );
}

/// A Rust action changes the tally through the store, each run is a version of it in history,
/// undo takes the last back, and a refusal changes nothing.
#[test]
fn rust_actions_change_the_record_and_undo_takes_them_back() {
    let (ada, at) = tally();
    assert!(done(&invoke(&ada, "increment", vec![Value::resource(&at)])));
    assert!(done(&invoke(
        &ada,
        "add",
        vec![Value::resource(&at), Value::Int(41)]
    )));
    assert_eq!(count(&ada, &at), 42);
    assert!(done(&invoke(&ada, "spell", vec![Value::resource(&at)])));
    assert_eq!(words(&ada, &at), "forty-two");

    let meta = ada.host.package(APP).unwrap().meta;
    let actions: Vec<String> = ada
        .versions(&at)
        .iter()
        .map(|version| version.action.clone())
        .collect();
    for name in ["increment", "add", "spell"] {
        assert!(
            actions.contains(&action_id(&meta, name)),
            "{name} is in the tally's history: {actions:?}"
        );
    }

    assert!(ada.undo_last(), "the spelling is one undo step");
    assert_eq!(words(&ada, &at), "", "undo takes the words back");
    assert_eq!(count(&ada, &at), 42, "and nothing before them");

    // The crate refuses an addition past what a count keeps: the action is refused with its
    // words and writes nothing.
    let refused = invoke(&ada, "add", vec![Value::resource(&at), Value::Int(i64::MAX)]);
    assert!(!done(&refused), "{refused:?}");
    assert_eq!(count(&ada, &at), 42, "a refusal changes nothing");

    assert!(done(&invoke(&ada, "reset", vec![Value::resource(&at)])));
    assert_eq!(count(&ada, &at), 0);
    assert!(
        !done(&invoke(&ada, "reset", vec![Value::resource(&at)])),
        "a count of zero is not reset again"
    );
    assert!(ada.undo_last(), "the reset is one undo step");
    assert_eq!(count(&ada, &at), 42, "undo brings the count back");
}

/// The window's board is the crate's, and its button runs the Rust action: the press is the
/// action's, and the count follows.
#[test]
fn a_press_in_the_window_runs_the_rust_action() {
    let (ada, at) = tally();
    let mut view = ada.view(APP);
    view.press(&button(view.tree(), "Add one")).unwrap();
    ada.commit();
    view.press(&button(view.tree(), "Spell it")).unwrap();
    ada.commit();
    view.poll_patches().unwrap();
    assert_eq!(count(&ada, &at), 1);
    assert_eq!(words(&ada, &at), "one");
    assert!(
        crate::fixtures::texts(&view).iter().any(|text| text == "one"),
        "the window shows what the action wrote: {:?}",
        crate::fixtures::texts(&view)
    );
    assert!(ada.undo_last());
    assert_eq!(words(&ada, &at), "", "a press is one undo step");
}

struct NoPlanner;

impl Planner for NoPlanner {
    fn plan(&self, _: &PlanRequest<'_>) -> Result<DynAction, String> {
        Err("this test reads what is published".to_owned())
    }
}

/// The surface publishes each Rust action as it publishes a tilolang one: its parameters, its
/// role, and an undoable contract, which an agent calls by its id.
#[test]
fn the_surface_publishes_rust_actions_and_an_agent_calls_them() {
    let (ada, at) = tally();
    let meta = ada.host.package(APP).unwrap().meta;
    let planner: Arc<dyn Planner> = Arc::new(NoPlanner);
    let types = ActionTypes::new(&meta, &planner, &SourceWords);
    let published = publish_resource(&types, "Tally", "t", "Tally");
    for id in ["increment", "add", "reset", "spell"] {
        let action = published
            .actions
            .iter()
            .find(|action| action.id == id)
            .unwrap_or_else(|| panic!("{id} is published"));
        assert_eq!(action.contract.kind, ActionKind::Undoable, "{id}");
    }
    let add = published
        .actions
        .iter()
        .find(|action| action.id == "add")
        .unwrap();
    let params: Vec<&str> = add.params().iter().map(|p| p.name.as_ref()).collect();
    assert_eq!(params, ["amount"]);
    let reset = meta.actions.iter().find(|a| a.name == "reset").unwrap();
    assert_eq!(reset.role.as_deref(), Some("destructive"));

    // An agent calls `add` through the published surface, as `tilo do` and MCP do.
    let kind = meta.kind_of("Tally");
    let resource = at.id_string();
    let args = serde_json::Map::from_iter([("amount".to_owned(), serde_json::json!(5))]);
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
}

/// The board's field is bound to the tally's words: what the person writes there is the tally's,
/// one undo step, and the board follows a change made elsewhere.
#[test]
fn the_board_s_field_writes_the_tally_s_words() {
    let (ada, at) = tally();
    let mut view = ada.view(APP);
    let meta = ada.host.package(APP).unwrap().meta;
    let field = bound_key(&view, &field_id(&meta, "Tally", "words"));
    view.edit(&field, &Value::text("plenty")).unwrap();
    ada.commit();
    assert_eq!(words(&ada, &at), "plenty");
    assert!(ada.undo_last(), "the edit is one undo step");
    assert_eq!(words(&ada, &at), "");

    assert!(done(&invoke(
        &ada,
        "add",
        vec![Value::resource(&at), Value::Int(41)]
    )));
    view.poll_patches().unwrap();
    assert!(
        crate::fixtures::texts(&view).iter().any(|text| text == "41"),
        "the board draws the count it is handed now: {:?}",
        crate::fixtures::texts(&view)
    );
}

/// What the board says is the package's own words, read in the person's language as a tilolang
/// view's literals are: a translation names them under the board's message.
#[test]
fn the_board_s_words_read_in_the_person_s_language() {
    use tilo_ui_base::i18n::I18nManager;

    let (ada, _) = tally();
    let board = tilolang::messages::key_of(&ada.view_id(APP, "board"));
    let german = tilolang::messages::module_catalogue(&format!(
        "{board} = Tafel\n    .w-add-one = Eins dazu\n    .w-spell-it = Ausschreiben\n"
    ));
    I18nManager::install("en-US", "de-DE", &[("en-US", ""), ("de-DE", german.as_str())])
        .expect("the words");
    ada.host.set_words(crate::words::Toolkit);
    let view = ada.view(APP);
    let shown = texts_props_held(&view, &["label", "placeholder", "title"], true);
    for words in ["Eins dazu", "Ausschreiben", "Reset", "The count in words"] {
        assert!(
            shown.iter().any(|text| text == words),
            "the board reads {words:?}, untranslated words as written: {shown:?}"
        );
    }
    I18nManager::install("en-US", "en-US", &[("en-US", "")]).expect("the words");
}
