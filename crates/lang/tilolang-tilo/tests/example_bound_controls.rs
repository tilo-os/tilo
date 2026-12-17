//! The bound-controls example (`examples/apps/bound-controls`): every standard control bound to
//! a field. A value out of range is refused however it is written, each control edits its own
//! field, controls follow changes made elsewhere, and a viewer can change nothing.

use tilolang_runtime::{ResourceRef, Value, ViewInstance};
use tilolang_tilo::action::DynAction;
use tilolang_tilo::meta::MetaExt as _;
use tilolang_tilo::publish::PlanRequest;

use crate::fixtures::{Replica, Workspace, bound_key, field_id, person};

const BOUND_CONTROLS: (&str, &str) = (
    include_str!("../../../../examples/apps/bound-controls/app.tl"),
    include_str!("../../../../examples/apps/bound-controls/app.ids"),
);
const APP: &str = "so.tilo.example.bound-controls";

/// Ada's preferences, in a workspace of its own.
fn preferences() -> (Replica, ResourceRef) {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[BOUND_CONTROLS]);
    let root = ada.root(APP);
    ada.commit();
    (ada, root)
}

/// What the preferences hold, field by field, as a test compares them.
fn held(r: &Replica, at: &ResourceRef) -> (String, bool, Value, Value, String) {
    let text = |value: Value| match value {
        Value::Text(text) => text,
        other => panic!("a text: {other:?}"),
    };
    // A number as the field holds it, a whole one read as the float it stands for.
    let float = |value: Value| match value {
        Value::Float(_) => value,
        Value::Int(n) => Value::Float(f64::from(i32::try_from(n).expect("a small number"))),
        other => panic!("a number: {other:?}"),
    };
    let case = |value: Value| match value {
        Value::Enum(case) => {
            let meta = r.host.package(APP).unwrap().meta;
            meta.enums
                .iter()
                .flat_map(|en| en.variants.iter())
                .find(|variant| variant.id == case.variant)
                .map_or_else(|| case.variant.clone(), |variant| variant.name.clone())
        }
        other => panic!("a case: {other:?}"),
    };
    (
        text(r.read(at, "name")),
        r.read(at, "updates") == Value::Bool(true),
        float(r.read(at, "refresh_minutes")),
        float(r.read(at, "volume")),
        case(r.read(at, "region")),
    )
}

fn defaults() -> (String, bool, Value, Value, String) {
    (
        String::new(),
        true,
        Value::Float(15.0),
        Value::Float(0.5),
        "berlin".to_owned(),
    )
}

/// An agent's or a script's edit of `field`, through the field edit every resource publishes.
fn field_edit(
    r: &Replica,
    at: &ResourceRef,
    field: &str,
    value: serde_json::Value,
) -> Result<DynAction, String> {
    let meta = r.host.package(APP).unwrap().meta;
    let kind = meta.kind_of("Preferences");
    let resource = at.id_string();
    let args = serde_json::Map::from_iter([
        ("field".to_owned(), serde_json::json!(field)),
        ("value".to_owned(), value),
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

/// The key of the window's Restore defaults button.
fn restore(view: &ViewInstance) -> String {
    fn find(node: &tilolang_runtime::UiNode) -> Option<String> {
        if node.kind == "ui.Button"
            && node.props.get("label") == Some(&Value::text("Restore defaults"))
        {
            return Some(node.key.clone());
        }
        node.children.iter().find_map(find)
    }
    find(view.tree()).expect("the window has Restore defaults")
}

/// `field_edit` as an agent acting for the replica's person calls it.
fn agent_field_edit(
    r: &Replica,
    at: &ResourceRef,
    field: &str,
    value: serde_json::Value,
) -> Result<DynAction, String> {
    let meta = r.host.package(APP).unwrap().meta;
    let kind = meta.kind_of("Preferences");
    let resource = at.id_string();
    let args = serde_json::Map::from_iter([
        ("field".to_owned(), serde_json::json!(field)),
        ("value".to_owned(), value),
    ]);
    let caller = tilolang_tilo::publish::Caller {
        actor: tilolang_tilo::runtime::ids::MemberId::agent("helper", &r.name).into(),
        agent: true,
        on_behalf_of: Some(r.name.clone()),
        handed: false,
        app: None,
        holds_connection: false,
        run: None,
        acting: None,
    };
    let done = r.carry_out(&PlanRequest {
        app: APP,
        kind: &kind,
        action_id: tilolang_tilo::action::EDIT_TEXT_ACTION,
        resource: Some(&resource),
        args: &args,
        caller: Some(&caller),
        from: None,
    });
    r.commit();
    done
}

/// The key of the control in `view` bound to the preferences' field `field`.
fn control(r: &Replica, view: &ViewInstance, field: &str) -> String {
    let meta = r.host.package(APP).unwrap().meta;
    bound_key(view, &field_id(&meta, "Preferences", field))
}

/// The rules are the settling actions' own, so they hold for callers with no control: an agent's
/// edit, a script. A refused edit changes nothing.
#[test]
fn edits_out_of_range_are_refused() {
    let (ada, at) = preferences();
    assert!(field_edit(&ada, &at, "volume", serde_json::json!(2.0)).is_err());
    assert!(field_edit(&ada, &at, "refresh_minutes", serde_json::json!(0.0)).is_err());
    assert!(field_edit(&ada, &at, "region", serde_json::json!("Mars")).is_err());
    assert_eq!(held(&ada, &at), defaults());

    // The window's controls are refused the same way.
    let view = ada.view(APP);
    let _ = view.edit(&control(&ada, &view, "volume"), &Value::Float(2.0));
    ada.commit();
    assert_eq!(
        held(&ada, &at),
        defaults(),
        "the slider is no way around it"
    );
}

/// Each control edits its own field, the resource holds what was chosen, and each edit is one
/// undo step.
#[test]
fn every_control_edits_its_field() {
    let (ada, at) = preferences();
    let view = ada.view(APP);
    for (field, value) in [
        ("name", Value::text("Ada")),
        ("updates", Value::Bool(false)),
        ("refresh_minutes", Value::Float(30.0)),
        ("volume", Value::Float(0.75)),
        ("region", Value::text("tokyo")),
    ] {
        view.edit(&control(&ada, &view, field), &value)
            .unwrap_or_else(|e| panic!("{field}: {e}"));
        ada.commit();
    }
    assert_eq!(
        held(&ada, &at),
        (
            "Ada".to_owned(),
            false,
            Value::Float(30.0),
            Value::Float(0.75),
            "tokyo".to_owned()
        )
    );
    assert!(ada.undo_last(), "every edit is one undo step");
    assert_eq!(held(&ada, &at).4, "berlin");
    assert_eq!(
        held(&ada, &at).3,
        Value::Float(0.75),
        "and only the last one is taken back"
    );
}

/// Controls follow the resource: a change made through the action API, as an agent makes it,
/// shows in the control with nothing in the view to notice it.
#[test]
fn controls_follow_edits_from_elsewhere() {
    let (ada, at) = preferences();
    let mut view = ada.view(APP);
    let refresh = control(&ada, &view, "refresh_minutes");
    let updates = control(&ada, &view, "updates");
    assert!(field_edit(&ada, &at, "refresh_minutes", serde_json::json!(45.0)).is_ok());
    assert!(field_edit(&ada, &at, "updates", serde_json::json!(false)).is_ok());
    view.poll_patches().unwrap();
    assert_eq!(view.bound_value(&refresh), Some(Value::Float(45.0)));
    assert_eq!(view.bound_value(&updates), Some(Value::Bool(false)));
    let node = view.find(&refresh).unwrap();
    assert_eq!(node.kind, "ui.NumberInput");
    assert_eq!(node.props.get("suffix"), Some(&Value::text("min")));
    assert_eq!(view.find(&updates).unwrap().kind, "ui.Checkbox");
}

/// `who`'s access to a workspace ada owns, where bo reads and nothing more.
fn access(who: &str) -> tilo_action_policy::MemberAccess {
    use tilo_action_policy::{MemberAccess, Role, WorkspacePolicy};
    let mut policy = WorkspacePolicy::new("workspace", "ada");
    policy.members.insert("bo".to_owned(), Role::Viewer.into());
    MemberAccess::person(policy, who)
}

/// A viewer's controls are disabled, and what they would write is refused.
#[test]
fn a_viewer_cannot_change_preferences() {
    let (bo, _) = Replica::access(
        "bo",
        Workspace::new(),
        &[BOUND_CONTROLS],
        Some(access("bo")),
    );
    let at = bo.root(APP);
    bo.commit();
    let view = bo.view(APP);
    let name = control(&bo, &view, "name");
    assert_eq!(
        view.find(&name).unwrap().props.get("enabled"),
        Some(&Value::Bool(false)),
        "the input disables itself"
    );
    // The control's edit is refused by the system, not only by the control: an edit that
    // arrives anyway is answered as refused, which the window's bar says in words.
    assert_eq!(
        view.edit(&name, &Value::text("Eve")).unwrap(),
        tilolang_runtime::EditOutcome::Denied,
        "the text input writes nothing"
    );
    assert_eq!(
        view.edit(&control(&bo, &view, "volume"), &Value::Float(0.75))
            .unwrap(),
        tilolang_runtime::EditOutcome::Denied,
        "nor does a control whose field an action settles"
    );
    bo.commit();
    assert!(field_edit(&bo, &at, "name", serde_json::json!("Eve")).is_err());
    assert!(
        agent_field_edit(&bo, &at, "name", serde_json::json!("Eve")).is_err(),
        "an agent acting for the viewer holds no more than they do"
    );
    assert!(
        !matches!(
            view.press(&restore(&view)),
            Ok(tilolang_runtime::InvokeOutcome::Done(_))
        ),
        "the window's button runs nothing"
    );
    bo.commit();
    let meta = bo.host.package(APP).unwrap().meta;
    let reset = bo.host.runtime().invoke_action(
        &person("bo"),
        (
            crate::fixtures::action_id(&meta, "reset").as_str(),
            vec![Value::resource(&at)],
        ),
    );
    assert!(
        !matches!(reset, Ok(tilolang_runtime::InvokeOutcome::Done(_))),
        "{reset:?}"
    );
    assert_eq!(held(&bo, &at), defaults());
}

/// Every control that causes an effect is bound: to a field or to an action.
#[test]
fn every_control_is_bound() {
    let (ada, _) = preferences();
    crate::fixtures::every_control_is_bound(&ada.view(APP));
}
