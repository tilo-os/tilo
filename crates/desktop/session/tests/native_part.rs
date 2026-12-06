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

/// The package whose native part runs here: a tilolang app whose window draws its shape, whose
/// part follows the shape's colour, and whose record also names another workspace to try.
const PART_APP: &str = "so.tilo.part-reads";

const PART_APP_TL: &str = r#"app so.tilo.part-reads "Part reads" (icon: .circle, category: .utility, native: "native")

type Shape {
    hue: Int
    elsewhere: Text
}

root Shape

default view shape for Shape

primary action change_colour(s: Shape) (icon: .palette, did: "changed the colour") {
    s.hue = (s.hue + 67) % 360
}

action point_at(s: Shape, w: Text) {
    s.elsewhere = w
}

view shape(s: Shape) {
    std.page(s) {
        ui.Text("Part reads", role: .title) as title
        ui.Text("Hue {s.hue}°") as hue
        button(label: "Change colour", on: change_colour(s)) as change_colour_button
    }
}
"#;

/// What the package's native part does: it speaks its one link by hand, as the launcher handed it
/// (the frame lines are the wire's own JSON), and reports each answer on its error stream, which
/// the session's log keeps. It is the app's own program, so what it may do is what the app may.
const PART_PROGRAM: &str = r#"use std::io::{BufRead as _, BufReader, Write as _};

fn value_after(after: &str) -> Option<String> {
    let after = &after[after.find(':')? + 1..];
    let after = after.trim_start_matches('\\');
    let after = after.strip_prefix('"')?;
    let end = after.find(['\\', '"'])?;
    Some(after[..end].to_owned())
}

fn value(line: &str, key: &str) -> Option<String> {
    value_after(&line[line.find(key)? + key.len()..])
}

fn values(line: &str, key: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find(key) {
        let after = &rest[at + key.len()..];
        if let Some(value) = value_after(after) {
            found.push(value);
        }
        rest = after;
    }
    found
}

struct Part {
    reader: BufReader<std::os::unix::net::UnixStream>,
    writer: std::os::unix::net::UnixStream,
    next: u64,
}

impl Part {
    fn ask(&mut self, read: &str) -> String {
        self.next += 1;
        let correlation = self.next;
        let line = format!(
            "{{\"version\":5,\"message\":{{\"ResourceRead\":{{\"correlation\":{correlation},\"read\":{read}}}}}}}"
        );
        writeln!(self.writer, "{line}").expect("the link writes");
        self.writer.flush().expect("the link flushes");
        let marker = format!("\"correlation\":{correlation}");
        loop {
            let mut answer = String::new();
            if self.reader.read_line(&mut answer).expect("the link reads") == 0 {
                return "closed".to_owned();
            }
            if answer.contains(&marker) || answer.contains(&format!("\"correlation\": {correlation}")) {
                return answer.trim().to_owned();
            }
        }
    }
}

fn main() {
    eprintln!("part starting");
    let Ok(fd) = std::env::var("TILO_SVC_NATIVE_FD") else {
        eprintln!("part no link");
        return;
    };
    let fd: i32 = fd.parse().expect("the link is a descriptor");
    let Ok(workspace) = std::env::var("TILO_WORKSPACE_ID") else {
        eprintln!("part no workspace");
        return;
    };
    // SAFETY: the launcher opened this descriptor for this process alone.
    let stream = unsafe {
        <std::os::unix::net::UnixStream as std::os::fd::FromRawFd>::from_raw_fd(fd)
    };
    let mut part = Part {
        reader: BufReader::new(stream.try_clone().expect("the link is shared")),
        writer: stream,
        next: 0,
    };
    let listed = part.ask(&format!(
        "{{\"workspace\":\"{workspace}\",\"app\":\"$APP\",\"record\":\"\",\"answer\":\"listing\"}}"
    ));
    let record = values(&listed, "record")
        .into_iter()
        .find(|record| !record.is_empty())
        .unwrap_or_default();
    let own = part.ask(&format!(
        "{{\"workspace\":\"{workspace}\",\"app\":\"$APP\",\"record\":\"{record}\"}}"
    ));
    eprintln!("part own {own}");
    let notes = part.ask(&format!(
        "{{\"workspace\":\"{workspace}\",\"app\":\"so.tilo.notes\",\"record\":\"\"}}"
    ));
    eprintln!("part notes {notes}");
    if let Some(elsewhere) = value(&own, "elsewhere") {
        let other = part.ask(&format!(
            "{{\"workspace\":\"{elsewhere}\",\"app\":\"$APP\",\"record\":\"\"}}"
        ));
        eprintln!("part elsewhere {other}");
    }
    if let Some(revision) = value(&own, "revision") {
        eprintln!("part waiting {revision}");
        let changed = part.ask(&format!(
            "{{\"workspace\":\"{workspace}\",\"app\":\"$APP\",\"record\":\"{record}\",\"after\":\"{revision}\",\"wait_ms\":60000}}"
        ));
        eprintln!("part changed {changed}");
    }
}
"#;

/// Write [`PART_APP`] into `source` and install it in `store`, its part [`PART_PROGRAM`].
fn installed_probe_part(source: &Path, store: &Path) {
    fs::create_dir_all(source.join("native/src")).unwrap();
    fs::write(source.join("app.tl"), PART_APP_TL).unwrap();
    fs::write(
        source.join("native/Cargo.toml"),
        "[package]\nname = \"part\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .unwrap();
    fs::write(
        source.join("native/src/main.rs"),
        PART_PROGRAM.replace("$APP", PART_APP),
    )
    .unwrap();
    let installed = crate::common::dev_apps::install_package(source, store);
    assert_eq!(installed, PART_APP, "the package is installed");
}

/// The action `name` `device` publishes, as the target a call of it names: waited for, as the
/// app publishes its actions once its process is up.
fn part_action(
    device: &crate::common::people::Device,
    name: &str,
) -> tilo_actions::remote::RemoteActionTarget {
    let row = tilo_test_env::wait_for(format!("the app publishing {name}"), || {
        device.actions().into_iter().find(|row| {
            row.action
                .as_ref()
                .is_some_and(|action| action.address.action == name)
        })
    });
    crate::common::people::target(&row)
}

/// Whether `target` is drawn anywhere, as a control a person can press.
fn part_drawn(target: &serde_json::Value) -> bool {
    target["rect"].as_array().is_some_and(|rect| {
        rect.len() == 4
            && rect[2].as_f64().is_some_and(|width| width > 0.0)
            && rect[3].as_f64().is_some_and(|height| height > 0.0)
    })
}

/// Answer the question about `app`'s native part: press the sheet's Allow wherever it stands,
/// until the sheet is gone. The sheet stands as soon as the question is asked, and the answer
/// reaches the call a moment after the device's dispatch has raised it: a press before then
/// leaves the sheet up, so the test presses again while it does.
fn part_answer(device: &crate::common::people::Device) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let mut pressed = 0;
    let mut seen = std::collections::BTreeSet::new();
    // The sheet goes once the call behind it has been answered, which is a moment after the
    // question stands: it is pressed while it does, not once.
    let mut absent: Option<std::time::Instant> = None;
    loop {
        match part_allow(device) {
            Some(target) => {
                pressed += 1;
                absent = None;
                seen.insert(format!(
                    "{}|{}|{}",
                    target["name"], target["role"], target["description"]
                ));
                part_click(device, &target);
            }
            None if pressed > 0 => {
                let since = absent.get_or_insert_with(std::time::Instant::now);
                if since.elapsed() >= std::time::Duration::from_secs(3) {
                    return;
                }
            }
            None => {}
        }
        if std::time::Instant::now() >= deadline {
            let log = device.log();
            let said: Vec<&str> = log
                .lines()
                .filter(|line| {
                    line.contains("question")
                        || line.contains("session.asks")
                        || line.contains("program")
                })
                .take(40)
                .collect();
            panic!(
                "{} never answered the question about the part; pressed {pressed} controls:\n{seen:#?}\n{}\nthe session said:\n{}",
                device.label,
                device.diagnostic(),
                said.join("\n")
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// The drawn Allow of the question on `device`, once it stands still.
fn part_allow(device: &crate::common::people::Device) -> Option<serde_json::Value> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let mut last: Option<serde_json::Value> = None;
    loop {
        let target = device.ask(&serde_json::json!({"op": "list_targets", "prefixes": ["Allow"]}))
            ["targets"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .find(part_drawn)?;
        let rect = target.get("rect").cloned();
        if last.is_some() && last == rect {
            return Some(target);
        }
        last = rect;
        assert!(
            std::time::Instant::now() < deadline,
            "{} never held Allow still\n{}",
            device.label,
            device.diagnostic()
        );
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
}

/// Press `target` on `device`, as the person at it does: the control's own action, which the
/// shell publishes wherever it draws it; a control its name no longer reaches, by the point it
/// stands at.
fn part_click(device: &crate::common::people::Device, target: &serde_json::Value) {
    let name = target["name"].as_str().expect("a control's name");
    let named = device.ask(&serde_json::json!({"op": "click_named", "name": name}));
    if named.get("error").is_none() {
        return;
    }
    let rect = target["rect"].as_array().expect("a rect");
    let at = |index: usize| rect[index].as_f64().expect("a number");
    let pointed = device.ask(&serde_json::json!({
        "op": "click_at",
        "x": at(0) + at(2) / 2.0,
        "y": at(1) + at(3) / 2.0,
    }));
    assert!(
        pointed.get("error").is_none(),
        "{} presses {name:?}: {named} and {pointed}\n{}",
        device.label,
        device.diagnostic()
    );
}

/// Where the apps started by `device` write their streams, as the device's session was told: every
/// file below it, so the test finds the part's own log whichever name the device's log directory
/// carries.
fn part_logs(log_dir: &Path) -> String {
    let mut said = String::new();
    let Ok(entries) = fs::read_dir(log_dir) else {
        return said;
    };
    for entry in entries.flatten() {
        let Ok(entries) = fs::read_dir(entry.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().ends_with(".log")
                && let Ok(text) = fs::read_to_string(entry.path())
            {
                said.push_str(&text);
            }
        }
    }
    said
}

/// The part's line `prefix` once it said it: from the apps' own log files, or the session's log
/// where the relay carried it.
#[track_caller]
fn part_said(device: &crate::common::people::Device, log_dir: &Path, prefix: &str) -> String {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        let mut said = part_logs(log_dir);
        said.push_str(&device.log());
        if let Some(line) = said
            .lines()
            .find(|line| line.contains(&format!("part {prefix}")))
        {
            return line.to_owned();
        }
        if std::time::Instant::now() >= deadline {
            let log = device.log();
            let mut tail: Vec<&str> = log.lines().rev().take(160).collect();
            tail.reverse();
            let native: Vec<&str> = log
                .lines()
                .filter(|line| {
                    line.contains("native part")
                        || line.contains("Vulkan")
                        || line.contains("app.native")
                })
                .take(40)
                .collect();
            panic!(
                "the part never said `{prefix}`\n{}\nwhat the apps wrote:\n{}\nwhat the session said of parts:\n{}\nthe session's last lines:\n{}",
                device.diagnostic(),
                part_logs(log_dir),
                native.join("\n"),
                tail.join("\n")
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// A package's native part, started through the production launch path on a real session, reads
/// as the app it runs from for the person whose launch it serves: its own app's record, and no
/// other app's, no another workspace's, however far that person reaches. A colour its app changes
/// shows to it as the write lands, through the held read it follows with.
#[test]
fn a_launched_native_parts_reads_are_its_apps_and_the_persons() {
    use crate::common::people::{Person, at};
    use serde_json::json;

    let _settled = tilo_ui_base::motion::testing::settled();
    // The session says at debug why it asks, or starts nothing: what a failed step reads.
    crate::common::people::log_sessions_at("info,tilo_session::apps=debug");

    let source = tempfile::tempdir().expect("a package directory");
    let logs = tempfile::tempdir().expect("a directory for the apps' logs");
    let mut environment = tilo_test_env::ScopedEnv::new();
    environment.set("TILO_APP_LOG_DIR", logs.path());
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    installed_probe_part(source.path(), &device.store());
    crate::common::dev_apps::install_runtimes(&device.store().join("runtimes"));
    // The package the session reads is the one installed here, and it carries its part for this
    // machine: what the session asks the person about when its window opens.
    environment.set("TILO_APPS_DATA_DIR", device.store());
    let installed = app_catalogue::apps::read_one_from_env(PART_APP)
        .expect("the device's catalogue reads")
        .expect("the package is installed");
    let target = tilo_app_package::manifest::Native::host_target().expect("a Linux machine");
    assert!(
        installed.manifest.native.program_for(&target).is_some(),
        "the package carries a native program for {target}: {:?}",
        installed.manifest.native
    );
    device.start();
    tilo_test_env::wait_for("the device showing a workspace", || device.showing());
    let first = device.showing().expect("the workspace in front");

    // A second workspace of the person's, which they govern: the part must not reach it.
    let made = device.act_wait(
        &at("so.tilo.session", "desktop:chrome", "new-workspace"),
        &json!({"name": "Research"}),
    );
    assert!(made.get("error").is_none(), "the second workspace: {made}");
    let elsewhere = tilo_test_env::wait_for("Research in front", || {
        device.showing().filter(|shown| *shown != first)
    });

    // The part is launched in the person's own workspace, the first one: the app opens there and
    // its window asks about its part before it runs.
    let shown = device.act(
        &at("so.tilo.session", "desktop:chrome", "switch-workspace"),
        &json!({"workspace": first}),
    );
    assert!(shown.get("error").is_none(), "the first workspace: {shown}");
    // The device's workspace host comes up after its person's services: an open asked before it
    // is refused, and asked again once it serves.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        match device
            .open_meanwhile(PART_APP)
            .join()
            .expect("the open's thread ends")
        {
            Ok(()) => break,
            Err(why) if why.contains("unavailable") || why.contains("workspace") => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "{} opens {PART_APP}: {why}\n{}",
                    device.label,
                    device.diagnostic()
                );
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Err(why) => panic!(
                "{} opens {PART_APP}: {why}\n{}",
                device.label,
                device.diagnostic()
            ),
        }
    }
    device.wait_for_window(PART_APP);
    // The app's own action names the other workspace on its record, which its part follows.
    let pointed = device.act_wait(&part_action(&device, "point_at"), &json!({"w": elsewhere}));
    assert!(
        pointed.get("error").is_none(),
        "the record names it: {pointed}"
    );
    part_answer(&device);

    // The part starts, and reads: its own app's record is its own, another app's is refused in
    // words, and a workspace its launch is not of is refused.
    let own = part_said(&device, logs.path(), "own");
    assert!(
        own.contains("\"Ok\""),
        "the part reads its own app's record: {own}"
    );
    let notes = part_said(&device, logs.path(), "notes");
    assert!(
        notes.contains("declares no read"),
        "another app's record is refused, saying the package declares no read of it: {notes}"
    );
    let other = part_said(&device, logs.path(), "elsewhere");
    assert!(
        other.contains("not allowed to read this record"),
        "a workspace its launch is not of is refused: {other}"
    );

    // The part holds a read of its own record until it moves; the person changes the shape's
    // colour, and the write reaches the part as it lands.
    let waiting = part_said(&device, logs.path(), "waiting");
    // The part said `part waiting <revision>`: the revision it holds the read past.
    let revision = waiting
        .split("part waiting ")
        .nth(1)
        .and_then(|said| said.split_whitespace().next())
        .expect("the part named the revision it waits past")
        .to_owned();
    // The person presses the app's own button, as they would: the app's view runs its action.
    let button = tilo_test_env::wait_for("the app's Change colour", || {
        device
            .ask(&serde_json::json!({"op": "list_targets", "prefixes": ["Change colour"]}))["targets"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .find(part_drawn)
    });
    part_click(&device, &button);
    let changed = part_said(&device, logs.path(), "changed");
    assert!(
        changed.contains("\"Ok\"") && !changed.contains(&revision),
        "the part sees the colour change when it lands: {changed}"
    );
}
