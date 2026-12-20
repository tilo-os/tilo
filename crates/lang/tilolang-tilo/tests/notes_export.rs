//! Export is the system's, on every resource's menu: an app publishes each format it writes as
//! an export action with a localized label, the one Export… folds them into a submenu, and
//! choosing a format saves the file the action answers where the person says. Notes publishes
//! the note's Markdown and the notebook's zip and one Markdown document, and keeps no export
//! menu of its own.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::fixtures::target;
use crate::window_reads::tell;
use crate::window_reads::told;
use tilo_render_protocol::patch::local::{End, pair};
use tilo_render_protocol::patch::{Level, ToApp};
use tilolang_runtime::blob::{FileValue, SaveRequest};
use tilolang_runtime::value::ResourceRef;
use tilolang_runtime::{Actor, InvokeOutcome, UiNode, Value};
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::runtime::ids::MemberId;

const NOTES_APP: &str = "so.tilo.notes";
use crate::common::{ExportDevice as Device, instance_call_as as call};

/// Ada's window of `app` on a device running `packages`.
fn window(
    app: &str,
    packages: &'static [(&'static str, &'static str)],
) -> (Instance, End, Rc<Device>) {
    Device::open_window(app, packages)
}

/// The formats the window lists under the system's one Export…, in the order the app declares
/// them: the rows of a bar's overflow, or the rows behind the title's "…", whichever the window
/// keeps its resource's actions in. The rows of one run fold into one Export….
fn window_export_formats(tree: &UiNode) -> Vec<String> {
    window_export_rows(tree)
        .into_iter()
        .map(|(label, ..)| label)
        .collect()
}

/// [`window_export_formats`], each with the key choosing it fires and the event that does.
fn window_export_rows(tree: &UiNode) -> Vec<(String, String, String)> {
    fn walk(node: &UiNode, out: &mut Vec<(String, String, String)>) {
        let event = match node.kind.as_str() {
            "ui.Button" => "press",
            "ui.MenuItem" => "choose",
            _ => "",
        };
        if !event.is_empty()
            && node.props.get("group") == Some(&Value::text("Export…"))
            && let Some(label) = node.props.get("label").and_then(Value::as_text)
        {
            out.push((label.to_owned(), node.key.clone(), event.to_owned()));
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    walk(tree, &mut out);
    out
}

/// Whether `node` presents `item`.
fn presents(node: &UiNode, item: &ResourceRef) -> bool {
    matches!(
        node.props.get("item"),
        Some(Value::Ref(r)) if r.target.id_string() == item.id_string()
    )
}

/// The rows of the menu on `item` under `node`: each one's label, the run it stands in and the
/// key choosing it fires. `None` for a tree that does not show the menu on `item`.
fn menu_rows(node: &UiNode, item: &ResourceRef) -> Option<Vec<(String, String, String)>> {
    if !presents(node, item) {
        return node
            .children
            .iter()
            .find_map(|child| menu_rows(child, item));
    }
    Some(
        node.of_kind("ui.MenuItem")
            .into_iter()
            .filter_map(|row| {
                let label = row.props.get("label")?.as_text()?.to_owned();
                let group = row
                    .props
                    .get("group")
                    .and_then(Value::as_text)
                    .unwrap_or_default()
                    .to_owned();
                Some((label, group, row.key.clone()))
            })
            .collect(),
    )
}

/// The rows of the menu on `item` as the tree row that shows it offers them, from whichever
/// list of the window's page holds it.
fn row_menu(instance: &Instance, item: &ResourceRef) -> Vec<(String, String, String)> {
    let view = instance.view(Level::Root).expect("the notebook's window");
    let tree = view.borrow().tree().clone();
    let lists: Vec<String> = ["ui.VirtualList", "ui.TreeView", "list"]
        .iter()
        .flat_map(|kind| tree.of_kind(kind).into_iter().map(|list| list.key.clone()))
        .collect();
    for list in lists {
        let len = view.borrow().list_len(&list).unwrap_or(0);
        for index in 0..len {
            let built = view.borrow_mut().row(&list, index).unwrap_or(None).cloned();
            if let Some(rows) = built.as_ref().and_then(|row| menu_rows(row, item)) {
                return rows;
            }
        }
    }
    panic!("no menu of {} is offered", item.id_string());
}

#[test]
fn a_notes_window_exports_each_format_its_app_publishes() {
    static PACKAGES: &[(&str, &str)] = &[crate::fixtures::DISCUSSION, crate::fixtures::NOTES];
    let (mut instance, mut far, device) = window(NOTES_APP, PACKAGES);
    let host = instance.host().expect("the host");
    let nb = Value::resource(&host.root_of(NOTES_APP).unwrap());
    let note = target(&call(
        &instance,
        NOTES_APP,
        "ada",
        "new_note",
        vec![nb, Value::text("Q3 plan")],
    ));
    let _ = call(
        &instance,
        NOTES_APP,
        "ada",
        "add_text",
        vec![Value::resource(&note), Value::text("Ship it.")],
    );
    instance.update();

    // The note's row lists the one format Notes publishes for a note, under the system's one
    // Export…, and no export row of the app's own.
    let rows = row_menu(&instance, &note);
    assert_eq!(
        rows.iter()
            .filter(|(_, group, _)| group == "Export…")
            .map(|(label, _, _)| label.clone())
            .collect::<Vec<_>>(),
        ["Markdown, 1 note"],
        "the note's menu lists the format Notes publishes for it: {rows:?}"
    );
    let key = rows
        .iter()
        .find(|(label, group, _)| label == "Markdown, 1 note" && group == "Export…")
        .map(|(_, _, key)| key.clone())
        .expect("the note's Markdown row");

    // Choosing it runs the export action and saves the file it answers where the person says,
    // under the file's own name.
    told(&mut far);
    tell(
        &mut instance,
        &mut far,
        ToApp::Fire {
            level: Level::Root,
            key,
            event: "choose".to_owned(),
            value: None,
            gesture: None,
        },
    );
    let mut saved = device.saved.borrow_mut();
    assert_eq!(saved.len(), 1, "one file is saved: {saved:?}");
    let file = saved.pop().unwrap();
    assert_eq!(file.name, "Q3 plan.md");
    assert_eq!(file.media, "text/markdown");
    assert_eq!(file.content, "# Q3 plan\n\nShip it.");
}

#[test]
fn a_notebooks_window_lists_the_formats_it_exports() {
    static PACKAGES: &[(&str, &str)] = &[crate::fixtures::DISCUSSION, crate::fixtures::NOTES];
    let (mut instance, _far, _device) = window(NOTES_APP, PACKAGES);
    let host = instance.host().expect("the host");
    host.root_of(NOTES_APP).expect("the notebook");
    instance.update();
    let view = instance.view(Level::Root).expect("the notebook's window");

    // The notebook's own window lists both formats it publishes, together under the system's
    // one Export…: the zip of Markdown files and one Markdown document.
    let tree = view.borrow().tree().clone();
    assert_eq!(
        window_export_formats(&tree),
        ["Zip of Markdown files", "One Markdown document"],
        "the notebook's window lists the formats Notes publishes for it"
    );
}

/// Whether a row of the notebook's window shows `item`, in whichever list of its page holds it.
fn shows(instance: &Instance, item: &ResourceRef) -> bool {
    fn any(node: &UiNode, item: &ResourceRef) -> bool {
        presents(node, item) || node.children.iter().any(|child| any(child, item))
    }
    let view = instance.view(Level::Root).expect("the notebook's window");
    let tree = view.borrow().tree().clone();
    let lists: Vec<String> = ["ui.VirtualList", "ui.TreeView", "list"]
        .iter()
        .flat_map(|kind| tree.of_kind(kind).into_iter().map(|list| list.key.clone()))
        .collect();
    lists.iter().any(|list| {
        let len = view.borrow().list_len(list).unwrap_or(0);
        (0..len).any(|index| {
            let row = view.borrow_mut().row(list, index).unwrap_or(None).cloned();
            row.is_some_and(|row| any(&row, item))
        })
    })
}

/// A note Ada may not read is missing from her open notebook window and from what it exports,
/// as if it were never written, from the moment the owner denies it to her. A note she reads
/// under it stands where its nearest note she reads would hold it, here at the top of the tree:
/// the tree and the export never name the note above it.
#[test]
fn a_note_its_person_may_not_read_is_missing_from_her_window_and_her_export() {
    use tilo_action_policy::{
        Answer, Grant, Grantee, MemberAccess, Role, TreePath, WorkspacePolicy,
    };
    use tilolang_tilo::meta::MetaExt as _;
    static PACKAGES: &[(&str, &str)] = &[crate::fixtures::DISCUSSION, crate::fixtures::NOTES];
    let (mut instance, mut far, device) = window(NOTES_APP, PACKAGES);
    let host = instance.host().expect("the host");
    let nb = Value::resource(&host.root_of(NOTES_APP).unwrap());
    let write = |title: &str, body: &str, parent: Value| {
        let args = vec![nb.clone(), Value::text(title), Value::text(body), parent];
        target(&call(&instance, NOTES_APP, "ada", "new_note", args))
    };
    let _plans = write("Plans", "Lunch at one.", Value::none());
    let secret = write("Secret", "The safe's code is 4711.", Value::none());
    let under = write(
        "Kid",
        "Under the safe.",
        Value::some(Value::resource(&secret)),
    );
    instance.update();
    assert!(
        shows(&instance, &secret),
        "the window shows the note before the Deny"
    );

    host.add_workspace_member(&Actor::from(MemberId::person("ada")))
        .expect("Ada is in the workspace");
    let package = host.package(NOTES_APP).expect("the package");
    let kind = package
        .meta
        .kind_of(&package.meta.type_named(&secret.ty).expect("Note").name);
    let mut policy = WorkspacePolicy::new("workspace", "sol");
    policy.members.insert("ada".to_owned(), Role::Editor.into());
    let node = TreePath::workspace("workspace").app(NOTES_APP).kind(kind);
    policy.grants.push(Grant::new(
        "ada-denied",
        Grantee::person("ada"),
        node.resource(secret.id_string()),
        tilo_action_types::KindSet::ALL,
        Answer::Deny,
        Grantee::person("sol"),
    ));
    instance.set_access(Rc::new(move || {
        Some(MemberAccess::person(policy.clone(), "ada"))
    }));
    instance.update();
    assert!(
        !shows(&instance, &secret),
        "her open window draws again without the note"
    );
    assert!(
        shows(&instance, &under),
        "the note she reads under it stays in her window"
    );

    let view = instance.view(Level::Root).expect("the notebook's window");
    let (_, key, event) = window_export_rows(&view.borrow().tree().clone())
        .into_iter()
        .find(|(label, ..)| label == "One Markdown document")
        .expect("the notebook's One Markdown document");
    told(&mut far);
    let press = ToApp::Fire {
        level: Level::Root,
        key,
        event,
        value: None,
        gesture: None,
    };
    tell(&mut instance, &mut far, press);
    let file = device
        .saved
        .borrow_mut()
        .pop()
        .expect("the notebook's document is saved");
    assert!(
        file.content.starts_with("# Plans\n\nLunch at one.")
            && file.content.contains("\n# Kid\n\nUnder the safe.")
            && !file.content.contains("Secret")
            && !file.content.contains("4711"),
        "her export holds what she reads, the note under the one she may not read at the top: {}",
        file.content
    );
}
