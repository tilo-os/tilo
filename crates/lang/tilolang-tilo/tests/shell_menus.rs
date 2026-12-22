//! The workspaces a menu of the shell lists: the one in front is marked, and the others are
//! offered to switch to. A row that only says where the person already is takes no press, so the
//! menu never shows a command that does nothing.

#![cfg(target_os = "linux")]
use tilolang_runtime::{UiNode, Value};

use crate::shell_staged::{SHELL, StagedWindow, ada};

/// The shell with its bar's workspaces menu open: three workspaces, Studio in front.
fn shell() -> StagedWindow {
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    let mut shell = StagedWindow::staged("an afternoon of work", (1280, 800), theme);
    seed_bar(&mut shell);
    // The bar's chip opens the workspaces to switch between, in place.
    shell.press("Studio");
    shell
}

/// The bar a new shell starts with: a staged host makes the shell's document without running its
/// initial action, so the test runs the app's own — the one a new shell's bar and dock come from.
fn seed_bar(shell: &mut StagedWindow) {
    {
        let host = shell.instance.host().expect("the window runs a host");
        let meta = &host.package(SHELL).expect("the shell's package").meta;
        let document = meta
            .types
            .iter()
            .find(|ty| ty.name == "Shell")
            .expect("the shell's document type")
            .id
            .clone();
        let root = host
            .root_resource(SHELL, &document)
            .expect("the shell's document");
        let seed = meta
            .initial_of(&document)
            .expect("the shell's initial action")
            .id
            .clone();
        host.runtime()
            .invoke_action(&ada(), (seed.as_str(), vec![Value::resource(&root)]))
            .expect("the bar a new shell starts with");
    }
    shell.exchange();
}

/// What a node is called.
fn label_of(node: &UiNode) -> Option<&str> {
    match node.props.get("label") {
        Some(Value::Text(text)) => Some(text.as_str()),
        _ => None,
    }
}

/// The menu's row named `wanted`.
fn row<'a>(tree: &'a UiNode, wanted: &str) -> &'a UiNode {
    tree.of_kind("ui.MenuItem")
        .into_iter()
        .find(|node| label_of(node) == Some(wanted))
        .unwrap_or_else(|| {
            let rows: Vec<String> = tree
                .of_kind("ui.MenuItem")
                .into_iter()
                .filter_map(|node| label_of(node).map(str::to_owned))
                .collect();
            panic!("the menu lists {wanted:?}: {rows:?}")
        })
}

#[test]
fn the_workspace_in_front_is_marked_and_the_others_are_offered() {
    let shell = shell();
    let tree: UiNode = shell.instance.root_tree().expect("the window's tree");

    // The workspace in front: the row says so and has nothing to run.
    let current = row(&tree, "Studio");
    assert_eq!(
        current.props.get("checked"),
        Some(&Value::Bool(true)),
        "the workspace in front is the checked one: {:?}",
        current.props
    );
    assert!(
        !current.events.contains_key("choose"),
        "the workspace in front takes no press: there is nowhere to switch to"
    );

    // Another workspace: a press switches to it, through the session's own action.
    let other = row(&tree, "Home");
    assert!(
        other.events.contains_key("choose"),
        "another workspace is a command: {:?}",
        other.events
    );
}

#[test]
fn a_narrow_desktop_keeps_document_and_layout_edits_reachable() {
    for width in [390, 430, 520, 800, 1280] {
        let mut shell = StagedWindow::staged(
            "the macos preset",
            (width, 640),
            tilo_ui_base::Theme::light().with_reduce_motion(true),
        );
        let host = shell.instance.host().unwrap();
        let at =
            tilolang_runtime::ResourceRef::parse_id("session:windows", "so.tilo.device#Windows")
                .unwrap();
        let (mut windows, _) = host.runtime().reading(&at).unwrap();
        windows["all"][0]["origin_app"] = serde_json::json!("Research Notebook");
        crate::fixtures::set_reading(&host, "session:windows", &windows);
        shell.exchange();

        let tree = shell.instance.root_tree().unwrap();
        let menus = tree.of_kind("ui.MenuButton");
        // The breakpoint follows text size. Check both ends, and exercise
        // the commands in whichever arrangement the intermediate sizes use.
        let edit = menus.iter().find(|m| label_of(m) == Some("Edit"));
        if width == 390 {
            assert!(edit.is_none());
        } else if width >= 520 {
            assert!(
                edit.is_some(),
                "{width}: a wide desktop keeps Edit in the bar"
            );
        }
        let menu = edit.unwrap_or_else(|| {
            menus
                .iter()
                .find(|m| label_of(m) == Some("Window"))
                .expect("grouped menu")
        });
        for command in [
            "Undo",
            "Redo",
            "Copy",
            "Undo layout change",
            "Redo layout change",
        ] {
            assert!(
                row(menu, command).events.contains_key("choose"),
                "{width}: {command}"
            );
        }
    }
}
