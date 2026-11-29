//! The QR code example (`examples/apps/qr-code`): a code drawn from a resource's text. It starts
//! empty and says what to do, the code follows the payload and names it in its alternative text,
//! clearing is undoable, and the scenario shows a code.

use tilolang_runtime::{InvokeOutcome, ResourceRef, UiNode, Value, ViewInstance};

use crate::fixtures::{Replica, Workspace, action_id, bound_key, field_id, nodes, person, texts};

const QR_CODE: (&str, &str) = (
    include_str!("../../../../examples/apps/qr-code/app.tl"),
    include_str!("../../../../examples/apps/qr-code/app.ids"),
);
const APP: &str = "so.tilo.example.qr-code";

/// Ada's code, in a workspace of its own.
fn code() -> (Replica, ResourceRef) {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[QR_CODE]);
    let root = ada.root(APP);
    ada.commit();
    (ada, root)
}

/// The code the window draws, if it draws one.
fn drawn_code(view: &ViewInstance) -> Option<UiNode> {
    nodes(view.tree())
        .into_iter()
        .find(|node| node.kind == "ui.QrCode")
        .cloned()
}

fn alt(node: &UiNode) -> String {
    match node.props.get("alt") {
        Some(Value::Text(alt)) => alt.clone(),
        Some(Value::Opt(Some(alt))) => match &**alt {
            Value::Text(alt) => alt.clone(),
            other => panic!("alternative text: {other:?}"),
        },
        other => panic!("the code has alternative text: {other:?}"),
    }
}

/// The app opens empty, saying what to do instead of encoding a sample.
#[test]
fn the_app_starts_empty() {
    let (ada, at) = code();
    assert_eq!(ada.read(&at, "payload"), Value::text(""));
    let view = ada.view(APP);
    assert!(drawn_code(&view).is_none(), "no code is drawn");
    assert!(
        texts(&view)
            .iter()
            .any(|text| text == "Nothing to encode yet"),
        "the empty state explains: {:?}",
        texts(&view)
    );
}

/// Typed text becomes a code whose alternative text names the payload; clearing takes it away
/// and undo brings it back.
#[test]
fn the_code_follows_the_payload_and_is_described() {
    let (ada, at) = code();
    let mut view = ada.view(APP);
    let meta = ada.host.package(APP).unwrap().meta;
    let input = bound_key(&view, &field_id(&meta, "Code", "payload"));
    assert_eq!(view.find(&input).unwrap().kind, "ui.TextInput");
    view.edit(&input, &Value::text("你好 Rust GUI")).unwrap();
    ada.commit();
    view.poll_patches().unwrap();
    let shown = drawn_code(&view).expect("a code is drawn");
    assert_eq!(
        shown.props.get("payload"),
        Some(&Value::text("你好 Rust GUI"))
    );
    assert!(
        alt(&shown).contains("你好 Rust GUI"),
        "the image has payload-specific alternative text: {}",
        alt(&shown)
    );

    let cleared = ada.host.runtime().invoke_action(
        &person("ada"),
        (
            action_id(&meta, "clear").as_str(),
            vec![Value::resource(&at)],
        ),
    );
    assert!(matches!(cleared, Ok(InvokeOutcome::Done(_))), "{cleared:?}");
    ada.commit();
    view.poll_patches().unwrap();
    assert!(
        drawn_code(&view).is_none(),
        "a cleared payload draws no code"
    );
    assert!(ada.undo_last(), "clearing is undoable");
    assert_eq!(ada.read(&at, "payload"), Value::text("你好 Rust GUI"));
}

/// The staged scenario draws a code for a link.
#[test]
fn the_staged_scenario_shows_a_code() {
    let (ada, _) = code();
    let meta = ada.host.package(APP).unwrap().meta;
    let scenario = meta
        .scenarios
        .iter()
        .find(|scenario| scenario.name == "encoded")
        .expect("the encoded scenario");
    ada.host
        .runtime()
        .invoke_action(&person("ada"), (scenario.action.as_str(), vec![]))
        .unwrap();
    ada.commit();
    let view = ada.view(APP);
    let shown = drawn_code(&view).expect("the scenario draws a code");
    assert!(alt(&shown).contains("tilo.dev"), "{}", alt(&shown));
}

/// Every control that causes an effect is bound: to a field or to an action.
#[test]
fn every_control_is_bound() {
    let (ada, _) = code();
    crate::fixtures::every_control_is_bound(&ada.view(APP));
}
