//! A typed part filled from a template draws what the same children written inline draw: a menu
//! button's commands come from one `template view`, and its rows label and run the same actions
//! either way. One list of commands in one place, as the shell's menus need.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use tilolang::IdsLock;
use tilolang_runtime::{Actor, InvokeOutcome, UiNode, Value, ViewInstance};
use tilolang_tilo::host::Host;

const APP: &str = "test.menu_template";

const SOURCE: &str = r#"app test.menu_template "Menu template"

type Note {
    title: Text
    folder: Text = ""
}

root note: Note

action file(n: Note, folder: Text) (label: "File") {
    n.folder = folder
}

template view folder_commands(n: Note) {
    ui.MenuItem("Work", icon: .folder, checked: n.folder == "Work") {
        on choose: file(n, "Work")
    }
    ui.MenuSeparator()
    ui.MenuItem("Home", icon: .folder, checked: n.folder == "Home") {
        on choose: file(n, "Home")
    }
}

default view note_view for Note

view note_view(n: Note) {
    stack {
        ui.MenuButton("From a template", icon: .ellipsis) {
            folder_commands(n)
        }
        ui.MenuButton("Inline", icon: .ellipsis) {
            ui.MenuItem("Work", icon: .folder, checked: n.folder == "Work") {
                on choose: file(n, "Work")
            }
            ui.MenuSeparator()
            ui.MenuItem("Home", icon: .folder, checked: n.folder == "Home") {
                on choose: file(n, "Home")
            }
        }
    }
}
"#;

fn ada() -> Actor {
    Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"))
}

/// The fixture's note, its page drawn and nothing opened: the tree the view built.
fn opened() -> ViewInstance {
    let host = Host::new(ada(), || None).expect("a host");
    let built = tilolang::compile_package(SOURCE, &IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
    host.load_compiled(&built).expect("the fixture loads");
    let note = host
        .package(APP)
        .expect("the fixture's package")
        .meta
        .types
        .iter()
        .find(|ty| ty.name == "Note")
        .expect("the fixture declares a note")
        .id
        .clone();
    let root = host.root_resource(APP, &note).expect("the app's root note");
    host.open_resource(&root, None).expect("the note's page")
}

/// The menu button labelled `label`.
fn button<'a>(view: &'a ViewInstance, label: &str) -> &'a UiNode {
    view.tree()
        .of_kind("ui.MenuButton")
        .into_iter()
        .find(|node| node.props.get("label") == Some(&Value::text(label)))
        .unwrap_or_else(|| panic!("the menu button {label:?}"))
}

/// The rows of the menu button labelled `label`: each child's kind and the words it shows.
fn rows(view: &ViewInstance, label: &str) -> Vec<(String, Option<String>)> {
    button(view, label)
        .children
        .iter()
        .map(|child| {
            let shown = match child.props.get("label") {
                Some(Value::Text(text)) => Some(text.clone()),
                _ => None,
            };
            (child.kind.clone(), shown)
        })
        .collect()
}

#[test]
fn a_menu_filled_from_a_template_draws_the_rows_written_inline() {
    let view = opened();
    let templated = rows(&view, "From a template");
    let inline = rows(&view, "Inline");
    assert_eq!(
        templated,
        inline,
        "the template's rows are the inline rows: {:#?}",
        view.tree()
    );
    assert_eq!(
        templated
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        ["ui.MenuItem", "ui.MenuSeparator", "ui.MenuItem"]
    );
}

#[test]
fn a_rows_action_filled_from_a_template_is_invocable() {
    let view = opened();
    let templated = button(&view, "From a template");
    let inline = button(&view, "Inline");
    for (left, right) in templated.children.iter().zip(&inline.children) {
        if left.kind == "ui.MenuSeparator" {
            continue;
        }
        let run = |node: &UiNode| {
            let choose = view
                .event_action(&node.key, "choose")
                .unwrap_or_else(|| panic!("the row runs an action: {node:#?}"));
            (choose.action, choose.args)
        };
        assert_eq!(
            run(left),
            run(right),
            "the template's row runs the action its inline row runs"
        );
    }
    // Choosing the template's Home row runs the app's own action, as the inline row does.
    let home = templated
        .children
        .iter()
        .find(|child| child.props.get("label") == Some(&Value::text("Home")))
        .expect("the Home row");
    let outcome = view
        .fire_with(&home.key, "choose", None)
        .expect("the Home row runs");
    assert!(matches!(outcome, InvokeOutcome::Done(_)), "{outcome:?}");
}
