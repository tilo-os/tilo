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
    for (line, last) in [("fn main() {", false), ("    let x = 1;", false), ("}", true)] {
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
}
