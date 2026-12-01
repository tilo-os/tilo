//! The Code Editor's file: what a person types into its code is the text the app keeps, not only
//! what the window draws, so the file says it changed here and saving it writes the words.

use super::*;
use tilolang_tilo::runtime::Value;

/// The app whose file a person types into.
const CODE_EDITOR: &str = "so.tilo.code-editor";

/// What the person types into the new file.
const TYPED: &str = "fn main() {\n    let x = 1;\n}";

/// Type `TYPED` into the focused code editor, a line at a time: the field's own Enter, which the
/// editor takes as a line break rather than a submit.
fn type_the_file(session: &mut Session) {
    for (line, last) in [
        ("fn main() {", false),
        ("    let x = 1;", false),
        ("}", true),
    ] {
        session.window.type_text(line);
        if !last {
            session
                .window
                .press_key(ui::winit::keyboard::NamedKey::Enter);
        }
    }
}

/// The text the project's first file holds, as the app keeps it: what the workspace reads, not
/// what the window draws.
fn first_file_text(session: &Session) -> String {
    read_field(session, "text")
}

/// The field `field` of the project's first file, as the app keeps it.
fn read_field(session: &Session, field: &str) -> String {
    let host = session.instance_host();
    let project = host.root_of(CODE_EDITOR).expect("the project");
    let files = host.runtime().read(&project, "files").expect("files");
    let Value::List(items) = files else {
        panic!("a list of entries: {files:?}")
    };
    let entry = items
        .into_iter()
        .find_map(|item| match item {
            Value::Ref(target) => Some(std::rc::Rc::unwrap_or_clone(target.target)),
            _ => None,
        })
        .expect("a file");
    match host.runtime().read(&entry, field).expect(field) {
        Value::Text(text) => text,
        other => panic!("a text: {other:?}"),
    }
}

/// A new file's code is typed into: the entry holds every character the person typed, so the file
/// is one they changed here and saving it writes their words.
#[test]
fn typing_into_a_new_files_code_reaches_the_file_the_app_keeps() {
    let mut session = Session::open(CODE_EDITOR, "ada", Window::live);
    session.settle();
    session.window.press_named("New file");
    session.settle();
    session.window.press_named("Write the file");
    session.settle();
    type_the_file(&mut session);
    session.settle();
    assert_eq!(
        first_file_text(&session),
        TYPED,
        "the app keeps every character the person typed"
    );
    assert_eq!(
        read_field(&session, "written"),
        "",
        "the file stands nowhere on the device yet"
    );
    // The window says so: the file's head offers the change as unsaved, drawn beside its name.
    let said: Vec<String> = session
        .window
        .a11y()
        .iter()
        .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
        .collect();
    assert!(
        said.iter().any(|said| said == "Unsaved"),
        "the file's head says it has unsaved changes: {said:?}"
    );
}

/// Code typed key by key, a frame after each key as a person's typing comes, reaches the file the
/// app keeps, and words written into the file from elsewhere while the person types stay beside
/// theirs: each key goes to the app as the change it made, never as the whole text.
fn key_by_key_typing_around_an_edit_from_elsewhere(mut session: Session) {
    session.settle();
    session.window.press_named("New file");
    session.settle();
    session.window.press_named("Write the file");
    session.settle();
    let type_key_by_key = |session: &mut Session, text: &str| {
        for key in text.chars() {
            if key == '\n' {
                session
                    .window
                    .press_key(ui::winit::keyboard::NamedKey::Enter);
            } else {
                session.window.type_text(&key.to_string());
            }
            session.window.frame();
        }
    };
    type_key_by_key(&mut session, "fn main() {");
    session.settle();
    assert_eq!(
        first_file_text(&session),
        "fn main() {",
        "every key reached the file the app keeps"
    );
    // Another member, or an agent, puts a line at the top of the file the person types into.
    let replace = session.identity_doing("Entry", "replace_range");
    let answered = session.invoke_doing(
        &replace,
        &serde_json::json!({ "at": 0, "count": 0, "text": "// shared\n" }),
    );
    assert!(
        matches!(
            answered,
            ui::tilo_actions::InvocationUpdate::Succeeded { .. }
        ),
        "the call wrote into the file: {answered:?}"
    );
    type_key_by_key(&mut session, "\n    let x = 1;\n}");
    session.settle();
    assert_eq!(
        first_file_text(&session),
        format!("// shared\n{TYPED}"),
        "the file holds every key the person typed, in order, and the line written from elsewhere"
    );
}

#[test]
fn key_by_key_typing_into_a_files_code_reaches_the_file_around_an_edit_from_elsewhere() {
    key_by_key_typing_around_an_edit_from_elsewhere(Session::open(
        CODE_EDITOR,
        "ada",
        Window::in_harness,
    ));
}

#[test]
fn key_by_key_typing_into_a_files_code_reaches_the_file_around_an_edit_from_elsewhere_in_the_live_window()
 {
    key_by_key_typing_around_an_edit_from_elsewhere(Session::open(
        CODE_EDITOR,
        "ada",
        Window::live,
    ));
}
