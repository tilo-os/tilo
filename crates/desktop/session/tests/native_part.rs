//! A package's native part, as the session runs it beside the package's windows: the first window
//! of a package that carries one asks the person on the system's sheet; a yes starts the part
//! through the launcher as the package's own launch (`--native`), and taking the answer back ends
//! it, the app's next window asking again; a no leaves the app's window and says its own program is off.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion, and a session outlives every call"
)]

use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use tilo_app_launch::{Launch, SessionEnvironment};
use tilo_capabilities::DeviceCap;
use tilo_session::apps::Apps;
use tilo_session::{AppActions, AppSocket, Launches, Options, Session};

use crate::common::PERSON;

/// The tilolang app whose package carries a native part in these tests: `tilolang new --native`'s
/// own package.
const APP: &str = "com.example.shapes";

/// What the question about a native part is asked as.
const NATIVE_KIND: &str = "app.native";

/// Build and install [`APP`] in `home`'s own app store, as a person installs one: the package
/// `tilolang new --native` writes, its native part a program of its own crate built for this
/// machine and signed into the package with it.
fn installed_with_native_part(home: &mut tilo_test_env::TestHome) {
    let source = home.home().join("shapes");
    fs::create_dir_all(source.join("native/src")).unwrap();
    let app = include_str!("../../../lang/tilo-app-builder/templates/tl/native/app.tl")
        .replace("so.tilo.template.native", APP);
    fs::write(source.join("app.tl"), app).unwrap();
    // The part's program does nothing here: the launcher that would run it stands in for it.
    fs::write(
        source.join("native/Cargo.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .unwrap();
    fs::write(source.join("native/src/main.rs"), "fn main() {}\n").unwrap();
    let store = home.data().join("tilo-apps");
    let installed = crate::common::dev_apps::install_package(&source, &store);
    assert_eq!(installed, APP, "the package is installed");
    home.env().set("TILO_APPS_DATA_DIR", &store);
}

/// A launcher that starts each spare window process the session asks for as the hosted window
/// tests' recording spare, and records each native part it is asked to run (its pid and its
/// arguments, a line each) in `native`, running as the part would until it is ended.
fn launcher(home: &tilo_test_env::TestHome, told: &Path, native: &Path) -> tilo_test_env::StandIn {
    let test = std::env::current_exe().expect("this test's program");
    tilo_test_env::stand_in(
        home.home().join("tilo-launcher"),
        &format!(
            "case \" $* \" in\n\
             *\" --native \"*) printf '%s %s\\n' \"$$\" \"$*\" >> '{native}'; hold ;;\n\
             esac\n\
             export TILO_TEST_SPARE_TOLD='{told}'\n\
             exec '{test}' --exact hosted_windows::recording_spare --nocapture --test-threads 1 \
             >/dev/null 2>>'{told}.stderr'\n",
            native = native.display(),
            told = told.display(),
            test = test.display(),
        ),
    )
    .unwrap()
}

/// The native parts the launcher was asked to start: each one's pid and what it was handed.
fn native_starts(native: &Path) -> Vec<(u32, String)> {
    fs::read_to_string(native)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (pid, args) = line.split_once(' ')?;
            Some((pid.parse().ok()?, args.to_owned()))
        })
        .collect()
}

/// Whether the process `pid` still runs.
fn runs(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
        && !fs::read_to_string(format!("/proc/{pid}/stat"))
            .is_ok_and(|stat| stat.split_whitespace().nth(2) == Some("Z"))
}

/// A headless session that asks the person on this thread, its apps started through `launcher`
/// and answering devices with `grants`.
fn session(
    home: &tilo_test_env::TestHome,
    launcher: &tilo_test_env::StandIn,
    grants: &tilo_capabilities::device_answers::DeviceGrants,
) -> (Session, Rc<Apps>) {
    let mut environment = SessionEnvironment::from_process();
    environment.wayland_socket = Some(home.runtime().join("wayland-7"));
    let apps = Rc::new(Apps::with_launcher(
        environment,
        None,
        Some(launcher.path().to_owned()),
    ));
    apps.answer_devices_with(grants.clone());
    let session = crate::common::headless(Options {
        person: PERSON.to_owned(),
        collab: false,
        apps: Some(Rc::clone(&apps) as Rc<dyn AppActions>),
        launch: Some(Rc::clone(&apps)),
        launches: Arc::<Launches>::default(),
        app_socket: AppSocket::Launcher,
        asks: Some(crate::common::person_asked()),
        ..Options::default()
    });
    (session, apps)
}

/// The workspace's collaboration socket, which a hosted window's instance reaches its host by.
fn collaboration_socket() -> std::os::unix::net::UnixListener {
    launcher::services::ensure_services_root().unwrap();
    let path = launcher::services::collab_socket();
    let _ = fs::remove_file(&path);
    std::os::unix::net::UnixListener::bind(path).unwrap()
}

/// The tabs of [`APP`]'s windows on the session.
fn tabs_of(session: &Session) -> Vec<u64> {
    session.handle().read(|tree| {
        tree.workspaces
            .iter()
            .flat_map(tilo_desktop_model::Workspace::tabs)
            .filter(|tab| {
                tilo_desktop_model::apps::canonical_app_id(&tab.tile).is_some_and(|id| id == APP)
            })
            .map(|tab| tab.id)
            .collect()
    })
}

/// Open [`APP`]'s window and wait for the question about its native part: the question asked.
fn opened_and_asked(session: &mut Session, apps: &Apps) -> tilo_service::Question {
    apps.open(&Launch::Package {
        app: APP.to_owned(),
        open: None,
    })
    .expect("the app is opened");
    let question = crate::common::person_asked_next(session);
    assert_eq!(
        question.kind, NATIVE_KIND,
        "the person is asked about the part"
    );
    assert_eq!(question.app_id.as_deref(), Some(APP));
    question
}

#[test]
fn a_native_part_starts_once_the_person_allows_it_and_ends_when_they_take_it_back() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut home = tilo_test_env::TestHome::new().unwrap();
    installed_with_native_part(&mut home);
    let (told, native) = (home.home().join("told"), home.home().join("native"));
    let launcher = launcher(&home, &told, &native);
    let _collaboration = collaboration_socket();
    let grants = tilo_capabilities::device_answers::DeviceGrants::unkept();
    let (mut session, apps) = session(&home, &launcher, &grants);

    let question = opened_and_asked(&mut session, &apps);
    assert!(
        native_starts(&native).is_empty(),
        "nothing of the part runs before the person answers"
    );
    // "Always allow", which Settings › Permissions lists and takes back.
    assert!(crate::common::person_answers_to(
        &question.handle,
        tilo_service::Answer {
            remember: true,
            ..tilo_service::Answer::default()
        }
    ));
    let (pid, args) = crate::common::wait_for(&mut session, "the part starts", |_| {
        native_starts(&native).into_iter().next()
    });
    assert!(
        args.split_whitespace().any(|arg| arg == "--native") && args.contains(APP),
        "the part is the package's own launch, run as its native part: {args}"
    );
    assert!(runs(pid), "the part runs");

    // Taken back, as Settings › Permissions takes it back: the part ends, and is not started
    // again while the window stays.
    assert!(grants.revoke_here(APP, DeviceCap::Native));
    crate::common::wait_for(&mut session, "the part ends", |_| {
        (!runs(pid)).then_some(())
    });
    assert_eq!(native_starts(&native).len(), 1, "it is not started again");

    // The person closes the window and opens the app again: the new window asks again, the
    // answer that let the part run being gone.
    let [window] = tabs_of(&session)[..] else {
        panic!("one window of the app: {:?}", tabs_of(&session));
    };
    session
        .invoke(
            &tilo_session_core::desktop::verbs::tab_resource_id(window),
            "close-tab",
            &serde_json::Map::new(),
        )
        .expect("the window closes");
    crate::common::wait_for(&mut session, "the window closed", |session| {
        tabs_of(session).is_empty().then_some(())
    });
    let again = opened_and_asked(&mut session, &apps);
    assert_eq!(again.app_id.as_deref(), Some(APP));
    assert_eq!(
        native_starts(&native).len(),
        1,
        "nothing runs before the answer"
    );
}

#[test]
fn a_no_leaves_the_app_and_says_its_own_program_is_off() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut home = tilo_test_env::TestHome::new().unwrap();
    installed_with_native_part(&mut home);
    let (told, native) = (home.home().join("told"), home.home().join("native"));
    let launcher = launcher(&home, &told, &native);
    let _collaboration = collaboration_socket();
    let grants = tilo_capabilities::device_answers::DeviceGrants::unkept();
    let (mut session, apps) = session(&home, &launcher, &grants);

    let question = opened_and_asked(&mut session, &apps);
    assert!(crate::common::person_declines(&question.handle));
    let (title, body) = crate::common::wait_for(&mut session, "the person is told", |session| {
        session
            .notifications()
            .log()
            .active()
            .iter()
            .find(|notice| notice.title.contains("runs without its own program"))
            .map(|notice| (notice.title.clone(), notice.body.clone()))
    });
    assert!(
        title.contains("Shapes"),
        "the notice names the app: {title}"
    );
    assert!(
        body.contains("The rest of the app works"),
        "and says the app goes on: {body}"
    );
    assert!(
        native_starts(&native).is_empty(),
        "no part of it runs: {:?}",
        native_starts(&native)
    );
    assert!(
        crate::common::person_asked_now().is_empty(),
        "and it is not asked again"
    );
}
