//! What a window draws through its view (`show`) is published: the resource is in the surface the
//! window offers callers while it draws it, its own actions with it, and it is removed when the
//! window stops drawing it or closes — so an agent never reaches an action on what a person can no
//! longer see.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use tilolang_process::testing::Sent;

use super::*;

/// The resources the window published to the workspace, by the id the app publishes: every
/// surface delta applied in order, as the broker holds them.
fn published(sent: &Sent) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for request in sent.borrow().iter() {
        if let CollabRequest::PublishActionSurface { delta } = request {
            if delta.reset {
                out.clear();
            }
            for resource in &delta.resources {
                out.insert(resource.resource.clone());
            }
            for removed in &delta.removed {
                out.remove(removed);
            }
        }
    }
    out
}

/// The items published under the app's root (`tl:<app>:root-…`), by the ids the app publishes.
fn items_under(sent: &Sent, app: &str) -> Vec<String> {
    let root = format!("tl:{app}:root-");
    published(sent)
        .into_iter()
        .filter(|id| id.starts_with(&root) && id.contains('/'))
        .collect()
}

/// The one button of the window whose words are `label`: its key, and the event a press fires.
fn button(window: &Window, label: &str) -> (String, String) {
    fn visit<'a>(node: &'a patch::Node, label: &str, out: &mut Vec<&'a patch::Node>) {
        if node.kind == "ui.Button"
            && node
                .props
                .get("label")
                .is_some_and(|value| matches!(value, patch::Value::Text(text) if text == label))
        {
            out.push(node);
        }
        for child in &node.children {
            visit(child, label, out);
        }
    }
    let mut found = Vec::new();
    visit(
        window.root.as_ref().expect("the window shows"),
        label,
        &mut found,
    );
    let pressed = found
        .first()
        .unwrap_or_else(|| panic!("the window shows {label}"));
    let event = pressed
        .events
        .keys()
        .next()
        .expect("the button fires")
        .clone();
    (pressed.key.clone(), event)
}

/// Press the window's button `label`, as a person does.
fn press(host: &mut TilolangProcess, window: &mut Window, label: &str) {
    let (key, event) = button(window, label);
    window.send(&[ToApp::Fire {
        level: Level::Root,
        key,
        event,
        value: None,
        gesture: None,
    }]);
    settle(host, window);
}

#[test]
fn an_item_a_view_draws_through_show_is_published_while_drawn_and_let_go_when_it_is_not() {
    let directory = Rc::new(RefCell::new(tilolang_process::testing::Directory::default()));
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/window/shown");
    let (app, bundle) = shipped(&fixture);
    let (mut host, mut window, sent, _inbox, _route) = running_with("ada", &app, bundle, directory);
    settle(&mut host, &mut window);
    eprintln!(
        "DEBUG drawn shown_resources {:?}",
        host.instances()
            .next()
            .unwrap()
            .instance()
            .shown_resources()
    );
    assert_eq!(
        items_under(&sent, &app).len(),
        1,
        "the item the view draws is in the surface the window offers: {:?}",
        published(&sent)
    );
    // Put it away: the view stops drawing it, and the resource leaves the surface.
    press(&mut host, &mut window, "Put it away");
    assert!(
        items_under(&sent, &app).is_empty(),
        "an item no longer drawn is no longer published: {:?}",
        published(&sent)
    );
    // Bring it back: it comes with the drawing.
    press(&mut host, &mut window, "Bring it back");
    assert_eq!(
        items_under(&sent, &app).len(),
        1,
        "drawn again, it is published again: {:?}",
        published(&sent)
    );
}

/// A record a control the view draws acts on is shown by that control: the window publishes the
/// record with its own actions while it draws it, though the view shows no page of it. A press at
/// the control runs that action on that record, so the dispatch must be offered it.
#[test]
fn a_record_a_drawn_control_acts_on_is_published_with_its_action() {
    let directory = Rc::new(RefCell::new(tilolang_process::testing::Directory::default()));
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/window/drawn");
    let (app, bundle) = shipped(&fixture);
    let (mut host, mut window, sent, _inbox, _route) = running_with("ada", &app, bundle, directory);
    settle(&mut host, &mut window);
    let item = items_under(&sent, &app)
        .into_iter()
        .next()
        .unwrap_or_else(|| {
            panic!(
                "the record the drawn control acts on is in the surface the window offers: {:?}",
                published(&sent)
            )
        });
    let hosted = host.instances().next().expect("the instance runs");
    let offered: Vec<&ui::tilo_actions::ActionAddress> = hosted
        .published()
        .iter()
        .map(|descriptor| &descriptor.address)
        .filter(|address| address.resource == item)
        .collect();
    assert!(
        offered.iter().any(|address| address.action == "touch"),
        "the record the drawn control acts on offers the action its press runs, by its own \
         address: {offered:?}"
    );
}

#[test]
fn a_shown_resources_row_is_still_a_call_the_workspace_may_refuse() {
    let directory = Rc::new(RefCell::new(tilolang_process::testing::Directory::default()));
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/window/shown");
    let (app, bundle) = shipped(&fixture);
    let (mut host, mut window, sent, _inbox, _route) = running_with("ada", &app, bundle, directory);
    settle(&mut host, &mut window);
    let item = items_under(&sent, &app)
        .into_iter()
        .next()
        .expect("the item the view draws is published");
    let resource = item
        .strip_prefix(&format!("tl:{app}:"))
        .expect("a published id names its app")
        .to_owned();
    // Published or not, a call is admitted as any call is: this action the workspace does not
    // allow answers with its reason and runs nothing.
    window.send(&[ToApp::Invoke {
        address: tilo_actions::ActionAddress::new(&resource, "secret"),
        argument: None,
        by: tilo_render_protocol::patch::InvokedBy::Pressed(1),
    }]);
    settle(&mut host, &mut window);
    assert!(
        window
            .notices
            .iter()
            .any(|words| format!("{words:?}").contains("secret")),
        "the call on a shown resource the workspace does not allow is refused, and runs nothing: {:?}",
        window.notices
    );
}

#[test]
fn the_page_a_browser_window_draws_is_published_until_the_window_closes() {
    let directory = Rc::new(RefCell::new(tilolang_process::testing::Directory::default()));
    let (app, bundle) = shipped(&shipped_dir().join("browser"));
    let (mut host, mut window, sent, _inbox, _route) = running_with("ada", &app, bundle, directory);
    settle(&mut host, &mut window);
    assert!(
        !items_under(&sent, &app).is_empty(),
        "the page the browser window draws is in the surface it offers, with its actions: {:?}",
        published(&sent)
    );
    // The window closes: the instance ends with it, so the page and the surface it published go
    // with it, and nothing is left for an agent to call.
    drop(window);
    host.turn();
    assert!(
        host.is_empty(),
        "the page's provider ends with its window, and nothing is left to call"
    );
}
