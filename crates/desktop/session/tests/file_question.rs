//! A program asks the person for a file, in a real session start: the session reads the folder
//! the question opened in and publishes it as `desktop:browse`, the shell draws the system's file
//! picker from that reading, the person's way back up stops at the question's own folder (above
//! it, the reading says why and stays where it was), and the question the program takes back
//! clears the reading and the picker with it.
//!
//! The app that asks reaches no disk here: the folder is the session's to read, and the card's is
//! to draw.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session outlives every call"
)]

use std::time::Duration;

use serde_json::{Map, Value, json};
use tilo_compositor::OutputConfig;
use tilo_portal::file_chooser::FileChooserQuestion;
use tilo_service::{AskReceiver, AskSender, Question};
use tilo_session::{Options, Session};

/// One display's refresh: how often the session asks its clients for their next frame.
const REFRESH: Duration = Duration::from_millis(16);
const WIDTH: i32 = 1280;
const HEIGHT: i32 = 800;
/// The resource the shell's card reads the question's folder from.
const BROWSE: &str = "desktop:browse";
/// A control only the file picker draws: the card's own way into what it lists.
const PICKER: &str = "Hidden files";

/// A headless session at the test's display, its shell the whole screen, with the channel its
/// programs ask their questions on.
fn session() -> (Session, AskSender, AskReceiver) {
    let (asks, questions) = tilo_service::asks::channel();
    let session = crate::common::on_its_daemon(
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
        Options {
            asks: Some((asks.clone(), questions.clone())),
            collab: false,
            ..Options::default()
        },
    );
    (session, asks, questions)
}

/// The question an app asks when the person picks a file for it: the kind the portal asks in, the
/// app it is asked for, and the title it gave.
fn file_question(handle: &str) -> Question {
    Question {
        handle: handle.to_owned(),
        kind: tilo_portal::file_chooser::FILE_CHOOSER_QUESTION.to_owned(),
        app_id: Some("so.tilo.notes".to_owned()),
        label: "Notes".to_owned(),
        details: serde_json::to_value(FileChooserQuestion {
            parent_window: None,
            title: "Import Markdown".to_owned(),
            save: false,
            directory: false,
            writable_directory: false,
            multiple: false,
            accept_label: None,
            current_name: None,
            filters: Vec::new(),
        })
        .expect("the question's details"),
    }
}

/// Run frames until `probe` answers.
fn until<T>(
    session: &mut Session,
    what: &str,
    mut probe: impl FnMut(&mut Session) -> Option<T>,
) -> T {
    crate::common::wait_for(session, what, |session| {
        session.settle_services();
        session.step(REFRESH).expect("step");
        probe(session)
    })
}

/// Run frames until the session publishes the folder of the question now asked.
fn asked_folder(session: &mut Session) -> Value {
    until(session, "the question's folder", |session| {
        session
            .read(BROWSE)
            .filter(|read| read["question"] != json!(""))
    })
}

/// Ask the session to show `folder` in the file question.
fn browse_to(session: &mut Session, folder: &str) {
    let mut arguments = Map::new();
    arguments.insert("folder".to_owned(), json!(folder));
    session
        .invoke(BROWSE, "browse-to", &arguments)
        .unwrap_or_else(|error| panic!("show {folder}: {error:?}"));
}

#[test]
fn a_file_question_shows_its_folder_in_the_shell_and_clears_when_it_is_taken_back() {
    let _home = tilo_test_env::TestHome::new().expect("a home of the test's own");
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, asks, _raised) = session();
    // The shell is up, with the start cards a person sees on an empty shell.
    until(&mut session, "the shell", |session| {
        crate::common::on_screen_at(session, "Open an app", WIDTH, HEIGHT).map(|_| ())
    });
    let workspace = session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
        .expect("a workspace is in front");

    // The app asks for a file: the session raises the question, reads the folder it opened in,
    // and publishes that folder for the card.
    let handle = "portal-files:1";
    let _asked = asks.in_workspace(&workspace).ask(file_question(handle));
    let read = asked_folder(&mut session);
    let folder = read["folder"]
        .as_str()
        .unwrap_or_else(|| panic!("the question's folder: {read}"))
        .to_owned();
    assert!(!folder.is_empty(), "the question opens in a folder: {read}");
    assert_eq!(
        read["root"],
        json!(folder),
        "the folder the question opened in bounds it: {read}"
    );
    assert!(
        read["question"]
            .as_str()
            .is_some_and(|question| question.starts_with(&format!("{workspace}/"))),
        "the reading is of the question asked in the workspace in front: {read}"
    );

    // The shell draws the system's file picker from that reading: the card lists what the
    // session read, never a button that would have to reach the disk itself.
    until(&mut session, "the picker", |session| {
        crate::common::on_screen_at(session, PICKER, WIDTH, HEIGHT).map(|_| ())
    });

    // Going above the folder the question opened in is refused: the reading says why, and the
    // list stays where it was.
    let above = std::path::Path::new(&folder)
        .parent()
        .expect("a parent folder")
        .display()
        .to_string();
    browse_to(&mut session, &above);
    let refused = until(&mut session, "the refusal", |session| {
        session
            .read(BROWSE)
            .filter(|read| read["notice"] != json!(""))
    });
    assert_eq!(
        refused["folder"],
        json!(folder),
        "a refused folder leaves the list where it was: {refused}"
    );
    // The folder itself opens again, and the notice goes with the person's next step.
    browse_to(&mut session, &folder);
    until(&mut session, "the notice to go", |session| {
        session
            .read(BROWSE)
            .filter(|read| read["notice"] == json!(""))
    });

    // The program takes its question back: the reading clears, and the picker goes with it.
    asks.withdraw(handle);
    until(&mut session, "the reading to clear", |session| {
        session
            .read(BROWSE)
            .filter(|read| read["question"] == json!(""))
    });
    let after = session.read(BROWSE).expect("the resource stays published");
    assert_eq!(after["folder"], json!(""), "no folder is shown: {after}");
    assert_eq!(
        after["entries"],
        json!([]),
        "and nothing is listed: {after}"
    );
    until(&mut session, "the picker to go", |session| {
        crate::common::on_screen_at(session, PICKER, WIDTH, HEIGHT)
            .is_none()
            .then_some(())
    });
}
