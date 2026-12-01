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

/// Press the control named `name` through its own accessibility click, as a reader does: an
/// icon-only control of a narrow toolbar stands nowhere a pointer reaches, and still clicks.
fn press_anywhere(session: &mut Session, name: &str) {
    let node = session
        .window
        .a11y()
        .into_iter()
        .find(|(_, node)| {
            node.label().map(str::trim) == Some(name)
                && node.supports_action(ui::accesskit::Action::Click)
        })
        .unwrap_or_else(|| {
            let shown: Vec<String> = session
                .window
                .a11y()
                .iter()
                .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
                .collect();
            panic!("the window shows no {name:?} that clicks; it shows {shown:?}")
        })
        .0;
    session
        .window
        .a11y_action(node, &ui::a11y::Action::Activate);
}

/// Every label the window's tree says to a reader.
fn said(session: &mut Session) -> Vec<String> {
    session
        .window
        .a11y()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
        .collect()
}

#[test]
fn a_heading_typed_into_a_document_is_listed_in_its_outline() {
    let _settled = ui::motion::testing::settled();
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
    session.window.type_text("Hello from Typst.");
    session.settle();
    // The document typesets as its source moves, as the app's own trigger does: asked here so
    // the test reads the answer rather than waiting a second for it.
    let host = session.instance_host();
    let library = host.root_of(TYPST).expect("the library");
    let documents = host
        .runtime()
        .read(&library, "documents")
        .expect("the documents");
    let tilolang_tilo::runtime::Value::List(documents) = documents else {
        panic!("the library lists its documents: {documents:?}");
    };
    let document = documents
        .into_iter()
        .find_map(|document| match document {
            tilolang_tilo::runtime::Value::Ref(document) => {
                Some(std::rc::Rc::unwrap_or_clone(document.target))
            }
            _ => None,
        })
        .expect("the document the person started");
    let action = super::package(super::package_of(TYPST))
        .meta
        .actions
        .iter()
        .find(|action| action.name == "typeset_if_stale")
        .map(|action| action.id.clone())
        .expect("the app declares the typeset");
    // The document typesets as its source moves, as the app's own trigger does: the action runs
    // on the instance's runtime so the test reads its answer rather than waiting a second for the
    // trigger, and its engine calls reach the host the session handed this window.
    host.runtime()
        .invoke_action(
            &tilolang_runtime::Actor::from(tilolang_runtime::ids::MemberId::person("ada")),
            (
                action.as_str(),
                vec![tilolang_runtime::Value::resource(&document)],
            ),
        )
        .unwrap_or_else(|why| panic!("the document typeset: {why}"));
    session.settle();
    press_anywhere(&mut session, "Outline");
    session.settle();
    let said = said(&mut session);
    assert!(
        said.iter().any(|label| label == "A letter"),
        "the outline lists the heading the source holds: {said:?}"
    );
}
