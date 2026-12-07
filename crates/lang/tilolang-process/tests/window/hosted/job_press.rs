//! What a press that waits on a job the device runs opens once it ended, by whether the person
//! moved on while it ran: a page the person's press made comes to the front only if they are
//! still where they pressed.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tilolang_runtime::host_work::{EngineHost, JobHandlers};

use super::{JOBPRESS, Session, root_id};

/// The field the desk's own page edits, and the words it shows when it is empty.
const SAID: &str = "said";
const SAID_PLACEHOLDER: &str = "Said";
/// What the person types into it while the work runs.
const TYPED: &str = "a letter";

/// The job the device runs, as the app names it.
const JOB: &str = "devices/this-device/jobs/paint";

/// The device's work in this process: one job, which runs until the test says it ended, and
/// whose record the window's instance reads to go on.
#[derive(Default)]
struct Painter {
    ended: AtomicBool,
}

impl Painter {
    /// The work ended, as the device records it.
    fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
    }

    /// The job's record as the device holds it now.
    fn record(&self) -> serde_json::Value {
        let state = if self.ended.load(Ordering::SeqCst) {
            "done"
        } else {
            "running"
        };
        serde_json::json!({
            "id": "paint",
            "app": JOBPRESS,
            "op": "page.paint",
            "state": state,
        })
    }
}

impl EngineHost for Painter {
    fn call(&self, _app: &str, op: &str, _input: &str) -> Result<String, String> {
        Err(format!("`{op}` is no call this device answers"))
    }

    fn start(
        &self,
        _app: &str,
        _op: &str,
        _input: &str,
        _handlers: &JobHandlers,
    ) -> Result<String, String> {
        Ok(JOB.to_owned())
    }

    fn job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
        Ok((job == JOB).then(|| self.record()))
    }

    fn cancel(&self, _job: &str) -> bool {
        false
    }
}

/// A person at the desk's window with no workspace, whose press runs the device's work, and the
/// device's work the test ends.
fn desk() -> (Session, Arc<Painter>) {
    let painter = Arc::new(Painter::default());
    let engine: Arc<dyn EngineHost> = painter.clone();
    Session::running_engines_with(&engine);
    (Session::local(JOBPRESS, "ada"), painter)
}

/// End the device's work, as the device records its end and wakes the window that follows it.
fn end(painter: &Painter, session: &mut Session) {
    painter.end();
    session.job_moved();
    session.settle();
}

/// What the desk's work made, as the app's store holds it.
fn made(session: &Session) -> Vec<tilolang_tilo::runtime::ResourceRef> {
    use tilolang_tilo::runtime::Value;
    let host = session.instance_host();
    let desk = host.root_of(JOBPRESS).expect("the desk");
    let Ok(Value::List(items)) = host.runtime().read(&desk, "made") else {
        panic!("the desk lists what it made");
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            Value::Ref(item) => Some(std::rc::Rc::unwrap_or_clone(item.target)),
            _ => None,
        })
        .collect()
}

/// The published address of the desk, the window's root level.
fn desk_address(session: &Session) -> String {
    format!("tl:{JOBPRESS}:{}", root_id(session, JOBPRESS))
}

// USER REQUIREMENT: a press that waits on the device's work leaves the page the person moved on
// in: what the work made is theirs to open, and does not come in front of them mid-typing.
#[test]
fn a_press_that_waits_opens_nothing_when_the_person_moved_on_while_it_ran() {
    let (mut session, painter) = desk();
    session.window.press_named("Make");
    session.settle();
    assert!(
        made(&session).is_empty(),
        "the work has not ended, so the desk holds nothing it made"
    );
    // The person moves on: they put the keyboard in the desk's field and type there.
    let said = session.field(SAID);
    session.window.click_at(said.0, said.1);
    session.settle();
    session.window.type_text(TYPED);
    session.settle();

    end(&painter, &mut session);

    let what_it_made = made(&session);
    assert_eq!(
        what_it_made.len(),
        1,
        "what the work made is on the desk: {what_it_made:?}"
    );
    let desk = desk_address(&session);
    let windows = &session.instance().instance();
    assert_eq!(
        windows.level_resources(),
        BTreeSet::from([desk.clone()]),
        "the page the work made did not open in front of the page they moved on in"
    );
    assert_eq!(
        windows.front_resource().as_deref(),
        Some(desk.as_str()),
        "the person is still where they were"
    );
    assert_eq!(
        session.window.keyboard_field().as_deref(),
        Some(SAID_PLACEHOLDER),
        "what they were typing in keeps the keyboard"
    );
    assert_eq!(
        session.field_value(SAID),
        Some(tilo_app_window::Value::Text(TYPED.to_owned())),
        "their typing is whole in the field they typed it in"
    );
}

// USER REQUIREMENT: a file opened into the app whose work waits leaves the page the person moved
// on in once it ends: what it made is on the desk, and their typing stays where they typed.
#[test]
fn a_file_whose_work_waits_opens_nothing_when_the_person_moved_on_while_it_ran() {
    let content = tilolang_process::hosted::memory_content();
    let hash = content.put(b"paint this").expect("the file is kept");
    Session::keeping_files_in(&content);
    let (mut session, painter) = desk();
    session
        .instance_mut()
        .open_file(runtime_portal::process_link::OpenedFile {
            hash,
            name: Some("plan.txt".to_owned()),
        });
    session.settle();
    assert!(
        made(&session).is_empty(),
        "the work has not ended, so the desk holds nothing it made"
    );
    let said = session.field(SAID);
    session.window.click_at(said.0, said.1);
    session.settle();
    session.window.type_text(TYPED);
    session.settle();

    end(&painter, &mut session);

    assert_eq!(made(&session).len(), 1, "what the work made is on the desk");
    let desk = desk_address(&session);
    let windows = &session.instance().instance();
    assert_eq!(
        windows.level_resources(),
        BTreeSet::from([desk]),
        "the page the work made did not open in front of the page they moved on in"
    );
    assert_eq!(
        session.window.keyboard_field().as_deref(),
        Some(SAID_PLACEHOLDER),
        "what they were typing in keeps the keyboard"
    );
    assert_eq!(
        session.field_value(SAID),
        Some(tilo_app_window::Value::Text(TYPED.to_owned())),
        "their typing is whole in the field they typed it in"
    );
}

// USER REQUIREMENT: a press that made something still opens it when the person stayed where
// they pressed: holding a press's page back changes nothing for them.
#[test]
fn a_press_that_waits_opens_what_it_made_when_the_person_stayed() {
    let (mut session, painter) = desk();
    session.window.press_named("Make");
    session.settle();

    end(&painter, &mut session);

    let what_it_made = made(&session);
    let [what_it_made] = what_it_made.as_slice() else {
        panic!("the work made one page: {what_it_made:?}");
    };
    let page = tilolang_tilo::naming::resource_id(JOBPRESS, &what_it_made.id_string());
    let windows = &session.instance().instance();
    assert_eq!(
        windows.level_resources(),
        BTreeSet::from([desk_address(&session), page.clone()]),
        "the page the work made opened in the window"
    );
    assert_eq!(
        windows.front_resource().as_deref(),
        Some(page.as_str()),
        "the page the work made is in front"
    );
}

// USER REQUIREMENT: a program's act on the desk's button is no press of the person's: what its
// waited work made is announced once it ended, and the page they read stays in front.
#[test]
fn a_programs_press_that_waits_announces_what_it_made_and_moves_nothing() {
    let (mut session, painter) = desk();
    let make = session.window.node_named("Make").expect("Make").0;
    session
        .window
        .a11y_action(make, &ui::a11y::Action::Activate);
    session.settle();

    end(&painter, &mut session);

    assert_eq!(made(&session).len(), 1, "what the work made is on the desk");
    let desk = desk_address(&session);
    assert_eq!(
        session.instance().instance().level_resources(),
        BTreeSet::from([desk]),
        "the page the work made did not open in front of the desk"
    );
    let notice = ui::window_toolbar::notice().expect("the window's bar says what opened");
    assert!(
        notice.text.starts_with("Opened"),
        "the bar says what the work made: {notice:?}"
    );
}

// USER REQUIREMENT: a press made after one that waits is the person moving on: what the first
// made stays on the desk and does not pull the window back to it.
#[test]
fn a_press_that_waits_opens_nothing_when_the_person_pressed_something_else_while_it_ran() {
    let (mut session, painter) = desk();
    session.window.press_named("Make");
    session.settle();
    session.window.press_named("Note");
    session.settle();

    end(&painter, &mut session);

    assert_eq!(made(&session).len(), 1, "what the work made is on the desk");
    let desk = desk_address(&session);
    assert_eq!(
        session.instance().instance().level_resources(),
        BTreeSet::from([desk]),
        "the page the work made did not open over where the person went on"
    );
}

// USER REQUIREMENT: opening the window's history while a press's work runs is the person moving
// on: what the work made leaves them reading the history.
#[test]
fn a_press_that_waits_opens_nothing_when_the_person_opened_the_history_while_it_ran() {
    let (mut session, painter) = desk();
    session.window.press_named("Make");
    session.settle();
    session.press_history();

    end(&painter, &mut session);

    assert_eq!(made(&session).len(), 1, "what the work made is on the desk");
    assert_eq!(
        session.instance().instance().level_resources(),
        BTreeSet::from([desk_address(&session)]),
        "the page the work made did not open over the history they opened"
    );
}
