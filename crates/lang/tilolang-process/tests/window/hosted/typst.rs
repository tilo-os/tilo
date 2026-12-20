//! Typst Editor's outline, over the real typesetting: a heading typed into a document is read
//! from its syntax and listed, and a document that stops typesetting keeps the headings it had.

use std::sync::Arc;

use tilolang_runtime::host_work::{EngineHost, JobHandlers};

use super::{Session, Window};

use super::TYPST;

/// The day every answer reads as today, and the instant its offset dates stand at.
fn clock() -> tilo_typst::Clock {
    tilo_typst::Clock::at("2024-01-02", 1_704_153_600).expect("a fixed date this engine reads")
}

/// One pixel, drawn: what a page the person has not looked at is shown as.
const ONE_PIXEL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

/// The device's typesetting in this process: the real engine, answering the ops the app asks as
/// the device's engine service does over a linked engine.
struct Typesetting;

impl EngineHost for Typesetting {
    fn call(&self, _app: &str, op: &str, input: &str) -> Result<String, String> {
        let ask: serde_json::Value = serde_json::from_str(input)
            .map_err(|why| format!("an ask this engine does not read: {why}"))?;
        let source = ask
            .get("source")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let engine = tilo_typst::Engine::shared();
        let answer = match op {
            "compile" => {
                let compiled = engine.compile(source, clock());
                serde_json::json!({
                    "ok": compiled.ok,
                    "elapsed_ms": compiled.elapsed_ms,
                })
            }
            "pages" => serde_json::json!(engine.page_sizes(source, clock())?),
            "problems" => serde_json::json!(engine.problems(source, clock())),
            "outline" => serde_json::json!(engine.outline(source)),
            "picture" => serde_json::json!({
                "url": ONE_PIXEL,
                "name": "page-1.png",
                "media": "image/png",
                "size": 3,
            }),
            other => return Err(format!("`{other}` is no op this app's typesetting runs")),
        };
        Ok(answer.to_string())
    }

    fn start(
        &self,
        _app: &str,
        op: &str,
        _input: &str,
        _handlers: &JobHandlers,
    ) -> Result<String, String> {
        Err(format!("`{op}` is no job this typesetting runs"))
    }

    fn stream(
        &self,
        _app: &str,
        _op: &str,
        _input: &str,
        _push: Arc<dyn tilolang_engine::Push>,
    ) -> Result<String, String> {
        Err("this typesetting runs no streams".to_owned())
    }

    fn job(&self, _job: &str) -> Result<Option<serde_json::Value>, String> {
        Ok(None)
    }

    fn cancel(&self, _job: &str) -> bool {
        false
    }
}

/// The editor's own Outline button, as the window exports it to a reader.
fn outline_button(session: &mut Session) -> ui::accesskit::NodeId {
    let mut buttons = session.window.a11y().into_iter().filter(|(_, node)| {
        node.label().map(str::trim) == Some("Outline")
            && node.role() == ui::accesskit::Role::Button
            && node.supports_action(ui::accesskit::Action::Click)
    });
    let (id, _) = buttons.next().expect("the editor offers Outline");
    assert!(buttons.next().is_none(), "one Outline button");
    id
}

/// An accessibility action carries no compositor press. The workspace asks
/// before running it, and the only question must be for this document.
fn pending_outline(session: &mut Session, document: &str) {
    session.settle();
    assert_eq!(session.asked(), ["outline"]);
    let call = &session.asks.last().expect("the Outline call").request;
    assert!(call.asks);
    assert_eq!(call.target.address.resource, document);
    assert!(!session.says("A letter"), "Outline waits for the answer");
}

fn open_outline(session: &mut Session) {
    let document = session
        .instance()
        .instance()
        .front_resource()
        .expect("the open document");
    assert!(session.asked().is_empty());
    let button = outline_button(session);
    session
        .window
        .a11y_action(button, &ui::a11y::Action::Activate);
    pending_outline(session, &document);
    assert_eq!(session.decline_asked(), 1);
    assert!(session.asked().is_empty());
    assert!(
        !session.says("A letter"),
        "declining leaves the editor open"
    );

    // A fresh click through the session's accessibility export, on the current tree.
    let button = outline_button(session);
    session.deliver_host_message(
        ui::floating_surface::FloatingSurfaceHostMessage::AccessibilityAction {
            request: ui::accesskit::ActionRequest {
                action: ui::accesskit::Action::Click,
                target_tree: ui::accesskit::TreeId::ROOT,
                target_node: button,
                data: None,
            },
            after_input: None,
        },
    );
    pending_outline(session, &document);
    assert_eq!(session.allow_asked(), 1);
    assert!(session.asked().is_empty());
    assert!(
        session.says("A letter"),
        "the approved accessibility click opens Outline"
    );

    // A pointer press on the same toggle closes and reopens it directly.
    session.window.press_named("Outline");
    session.settle();
    assert!(!session.says("A letter"));
    session.window.press_named("Outline");
    session.settle();
    assert!(session.asked().is_empty());
}

/// Every label the window's tree says to a reader.
fn said(session: &mut Session) -> Vec<String> {
    session.a11y_labels()
}

/// A new document whose source holds the heading `= A letter` over `body`, typeset as the
/// app's own trigger would, its window showing the outline.
fn a_document_with_a_heading(body: &str) -> Session {
    let engine: Arc<dyn EngineHost> = Arc::new(Typesetting);
    Session::running_engines_with(&engine);
    let mut session = Session::open(TYPST, "ada", Window::in_harness);
    session.window.press_named("New document");
    session.settle();
    session.window.press_named("Untitled.typ");
    session.settle();
    let at = session.field("source");
    session.window.click_at(at.0, at.1);
    session.settle();
    // A field takes a key at a time: a line break is its Enter, as a person types it.
    session.window.type_text("= A letter");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.window.type_text(body);
    session.settle();
    // The app's own trigger fires: the next second its `typeset_on_change` covers comes, and the
    // app typesets as it does in a window, rather than the test asking for the action. The
    // engine calls it makes reach the host the session handed this window.
    let host = session.instance_host();
    let at =
        i64::try_from(tilo_clock::unix_now().saturating_add(2)).expect("a time this test reads");
    assert!(
        host.run_triggers(at) > 0,
        "the app's typeset_on_change trigger ran for its document"
    );
    session.settle();
    open_outline(&mut session);
    session
}

#[test]
fn a_heading_typed_into_a_document_is_listed_in_its_outline() {
    let _settled = ui::motion::testing::settled();
    let mut session = a_document_with_a_heading("Hello from Typst.");
    let said = said(&mut session);
    assert!(
        said.iter().any(|label| label == "A letter"),
        "the outline lists the heading the source holds: {said:?}"
    );
}

/// The outline is read from the source's syntax, not from the pages a compile made: a heading
/// above an undefined name is still a heading.
#[test]
fn a_document_that_does_not_typeset_still_lists_its_headings() {
    let _settled = ui::motion::testing::settled();
    let mut session = a_document_with_a_heading("#undefined_thing");
    let said = said(&mut session);
    assert!(
        said.iter().any(|label| label == "A letter"),
        "the outline lists the heading though the document does not typeset: {said:?}"
    );
}
