//! A handler's last step may be a control statement: an `if` or a `match` whose arms each name
//! an action, and the arm the person's state picks is the action the press applies. The step
//! before it stays a step the code performs where it stands.

use tilolang_runtime::{ResourceRef, Value, ViewInstance};

use crate::fixtures::{Replica, Workspace, nodes};

const APP: &str = "t.handler_steps";

const SOURCE: &str = r#"app t.handler_steps "Handlers"

type Slide {
    title: Text
    marked: Int merge counter
    others: Int merge counter
}

root Slide

action bump(s: Slide) {
    s.marked += 1
}

action other(s: Slide) {
    s.others += 1
}

default view editor for Slide

view editor(s: Slide) {
    state choose: Bool = true
    state picked: Option<Text> = .none
    page {
        ui.Button("Conditional") {
            on press: if choose { bump(s) } else { other(s) }
        }
        ui.Button("Matched") {
            on press: match picked {
                .some(_) => other(s),
                .none => bump(s),
            }
        }
        ui.Button("Flip") {
            on press: set(choose, false)
        }
        ui.Button("Pick") {
            on press: set(picked, .some("why"))
        }
    }
}
"#;

fn opened() -> (Replica, ViewInstance, ResourceRef) {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(SOURCE, "")]);
    ada.commit();
    let view = ada.view(APP);
    let root = ada.root(APP);
    (ada, view, root)
}

/// The key of the button the view draws with `label`.
fn button(view: &ViewInstance, label: &str) -> String {
    nodes(view.tree())
        .into_iter()
        .find(|node| {
            node.kind == "ui.Button" && node.props.get("label") == Some(&Value::text(label))
        })
        .unwrap_or_else(|| panic!("the `{label}` button"))
        .key
        .clone()
}

#[test]
fn a_conditional_last_step_applies_the_arm_its_state_picks() {
    let (ada, mut view, root) = opened();
    view.press(&button(&view, "Conditional")).unwrap();
    assert_eq!(ada.read(&root, "marked"), Value::Int(1), "the `if` arm ran");
    assert_eq!(ada.read(&root, "others"), Value::Int(0));

    view.press(&button(&view, "Flip")).unwrap();
    view.poll_patches().unwrap();
    view.press(&button(&view, "Conditional")).unwrap();
    assert_eq!(
        ada.read(&root, "marked"),
        Value::Int(1),
        "the `else` arm ran"
    );
    assert_eq!(ada.read(&root, "others"), Value::Int(1));
}

#[test]
fn a_matched_last_step_applies_the_arm_its_state_picks() {
    let (ada, mut view, root) = opened();
    view.press(&button(&view, "Matched")).unwrap();
    assert_eq!(
        ada.read(&root, "marked"),
        Value::Int(1),
        "`.none` ran its arm"
    );
    assert_eq!(ada.read(&root, "others"), Value::Int(0));

    view.press(&button(&view, "Pick")).unwrap();
    view.poll_patches().unwrap();
    view.press(&button(&view, "Matched")).unwrap();
    assert_eq!(
        ada.read(&root, "marked"),
        Value::Int(1),
        "`.some` ran its arm"
    );
    assert_eq!(ada.read(&root, "others"), Value::Int(1));
}
