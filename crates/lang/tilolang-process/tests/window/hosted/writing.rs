//! A person writes in the Writer's live window: the words they type, the marks they make and the
//! headings they set are the document the app keeps, not only what the window draws.

use super::*;

/// The document the window shows, as its app keeps it: what the workspace reads, not what the
/// window draws.
fn document_body(session: &mut Session) -> tilolang_tilo::runtime::rich::RichValue {
    let target = session
        .hosted()
        .view()
        .expect("the window is connected")
        .root_target()
        .expect("the window shows a document")
        .clone();
    let resource = tilolang_tilo::instance::wire::runtime_resource(&target)
        .expect("the document is a resource");
    let host = session.instance_host();
    match host
        .runtime()
        .read(&resource, "body")
        .expect("the document reads")
    {
        tilolang_tilo::runtime::Value::Rich(body) => body,
        other => panic!("a body reads {other:?}"),
    }
}

/// The open document's first paragraph, as what a test checks of it: its kind, its words and the
/// marks on its runs.
fn first_paragraph(session: &mut Session) -> (String, String, Vec<(String, usize, usize)>) {
    let paragraph = document_body(session)
        .blocks
        .into_iter()
        .next()
        .expect("the document has a paragraph");
    (
        paragraph.kind,
        paragraph.text,
        paragraph
            .marks
            .iter()
            .map(|mark| (mark.name.clone(), mark.start, mark.end))
            .collect(),
    )
}

/// A Writer window composes: the formatting toolbar the app puts in its bar stands in the row, and
/// the window settles rather than asking for another layout pass on every frame.
#[test]
fn the_writer_window_composes_with_its_toolbar_in_the_bar() {
    let mut session = Session::open("so.tilo.word-processor", "ada", Window::live);
    session.settle();
    let Window::Live(app) = &mut session.window else {
        panic!("the live window");
    };
    let controls = app.window_controls();
    assert!(
        controls.iter().any(|control| control.name == "Bold"),
        "the Writer's formatting stands in its bar: {:?}",
        controls
            .iter()
            .map(|control| &control.name)
            .collect::<Vec<_>>()
    );
    assert!(
        controls.iter().any(|control| control.name == "File"),
        "the bar keeps its own menus beside the toolbar"
    );
}

/// A change the workspace refuses says so in the window's bar, and moves nothing of the window:
/// the formatting and the File menu stand where they stood, and the page where it was, however
/// long the workspace's words for why.
#[test]
fn a_refused_change_says_so_and_keeps_the_bar_and_the_page() {
    let bus = std::rc::Rc::new(tilolang_process::testing::Bus::default());
    let route = collaboration::RouteSpec::app("so.tilo.word-processor", uuid::Uuid::new_v4());
    let spec =
        Spec::new(&route.app_id, route.cluster_id.to_string(), 1, "ada").in_language("en-US");
    let mut session = Session::on_bus_window(&bus, &route, spec, Window::live);
    session.settle();
    let stands = |session: &mut Session| {
        let Window::Live(app) = &mut session.window else {
            panic!("the live window");
        };
        let mut controls: Vec<(String, (f64, f64, f64, f64))> = app
            .window_controls()
            .into_iter()
            .filter(|control| control.name == "Bold" || control.name == "File")
            .map(|control| (control.name, control.rect))
            .collect();
        controls.sort_by(|a, b| a.0.cmp(&b.0));
        controls
    };
    let bar = stands(&mut session);
    assert_eq!(bar.len(), 2, "Bold and File stand in the bar: {bar:?}");
    let page = session.body();
    let why = "document change forbidden: the invocation a change made for a caller does not \
               check: the signed invocation names another action than the one the change was \
               made by, so the workspace keeps the document as it stood before it";
    bus.workspace().refusing_writes(Some(why));
    let (x, y) = page;
    session.window.click_at(x, y);
    session.settle();
    session.window.type_text("Q3 Planning");
    session.settle();
    let said = ui::window_toolbar::notice().expect("the bar says the change was refused");
    assert_eq!(
        said.text, "Save failed: This workspace blocked the change.",
        "admission details stay out of the toolbar"
    );
    assert_eq!(
        stands(&mut session),
        bar,
        "the formatting and the File menu stand where they stood"
    );
    assert_eq!(session.body(), page, "the page stays where it was");
}

/// A person selects a paragraph and presses Bold: the app's ask marks it, and the document keeps
/// the marks. A change of how the text reads is no change of its paragraphs or their words, so
/// the editor has to say it changed.
#[test]
fn bold_pressed_marks_the_document() {
    let mut session = Session::open("so.tilo.word-processor", "ada", Window::live);
    session.settle();
    let (x, y) = session.body();
    session.window.click_at(x, y);
    session.settle();
    session.window.type_text("Book the venue");
    session.settle();
    session.window.chord(&["ctrl"], "a");
    session.settle();
    session.window.press_named("Bold");
    session.settle();
    let (kind, text, marks) = first_paragraph(&mut session);
    let bold = marks.iter().any(|(name, start, end)| {
        (name == "strong" || name == "bold") && *start == 0 && *end == text.chars().count()
    });
    assert!(
        bold,
        "the document keeps the words bold: {kind:?} {text:?} {marks:?}"
    );
}

/// Ctrl+Alt+1 makes the paragraph a heading, and the document the app keeps holds the level.
#[test]
fn a_heading_made_with_the_keyboard_reaches_the_document() {
    let mut session = Session::open("so.tilo.word-processor", "ada", Window::live);
    session.settle();
    let (x, y) = session.body();
    session.window.click_at(x, y);
    session.settle();
    session.window.type_text("Q3 Planning");
    session.settle();
    session.window.chord(&["ctrl", "alt"], "1");
    session.settle();
    let (kind, text, _) = first_paragraph(&mut session);
    assert_eq!(
        (kind.as_str(), text.as_str()),
        ("heading", "Q3 Planning"),
        "the document holds the heading"
    );
}

/// A change of the document's paragraphs made while a press the app has not run is unanswered:
/// the editor's value waits for the press to land, and what lands is the same rich text — the
/// paragraphs it holds — not a text splice of it, which says only the words.
#[test]
fn a_paragraph_split_made_while_a_press_is_unanswered_keeps_its_paragraphs() {
    let mut session = Session::open("so.tilo.word-processor", "ada", Window::live);
    session.settle();
    let (x, y) = session.body();
    session.window.click_at(x, y);
    session.settle();
    session.window.type_text("Q3 Planning");
    session.settle();
    // A press the app has not run yet, which takes no keyboard: the person began typing while
    // the window was telling the app about the desktop.
    session
        .hosted_mut()
        .view_mut()
        .expect("the window is connected")
        .hand_desktop("a desktop the app has not seen".to_owned());
    assert!(
        session
            .hosted()
            .view()
            .expect("the window is connected")
            .presses_unanswered(),
        "the desktop's press is unanswered while the paragraph is split"
    );
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    // The window's own frames, which take the editor's change into what it holds.
    while session.window.frame() {}
    // The next press takes the one before it, as the app answers the window: what was held goes.
    session
        .hosted_mut()
        .view_mut()
        .expect("the window is connected")
        .hand_desktop("the desktop after it".to_owned());
    session.settle();
    let body = document_body(&mut session);
    assert_eq!(
        body.blocks
            .iter()
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>(),
        ["Q3 Planning", ""],
        "the document keeps the two paragraphs the person made"
    );
}

/// A linked Writer view can be narrower than the original window. Opening the published
/// document there keeps its heading editable and leaves the underlying text alone.
#[test]
fn a_linked_writer_document_keeps_its_heading_at_phone_width() {
    use tilolang_process::window::shown_on_page::{ShownOnPage, resize};

    let mut session = Session::open("so.tilo.word-processor", "ada", Window::in_harness);
    session.settle();
    let replace = session.identity_doing("Document", "replace_body");
    session.invoke_doing_ok(&replace, &serde_json::json!({"markdown":"# Q3 Planning"}));
    session.settle();
    let before = first_paragraph(&mut session);
    let (id, _) = super::offers::document_actions(session.instance())
        .into_iter()
        .find(|(_, action)| action == "read_content")
        .expect("Writer publishes the open document");
    resize(session.window.harness(), 390, 720);
    session.settle();
    let shown = ShownOnPage::new().open(session.window.harness(), Some(&id));
    assert!(shown.body.contains("data-paragraph=\"h1\""));
    assert!(shown.body.contains("Q3 Planning"));
    assert!(shown.body.contains("data-a=\"edit\""));
    assert_eq!(first_paragraph(&mut session), before);
}
