//! A job an app starts outlives its window and its process: the device runs it, records its
//! moves, and once it ends hands the end to a process of the app started with no window, which
//! runs the `done:` the app's start named.

use super::*;

use runtime_portal::process_link::FromProcess;
use tilolang_process::engines;

use crate::engine_host::{DEVICE, UNDER, device, said};

/// An instance numbered by how many `host` ran, of `bundle` on `route` over the workspace `bus`
/// holds, keeping its files in `content`: its window when it shows one, and the workspace.
fn opened(
    host: &mut TilolangProcess,
    bundle: Bundle,
    route: &RouteSpec,
    bus: &Rc<Bus>,
    content: tilo_content::ContentStore,
    shows: bool,
) -> (Option<Window>, Rc<tilolang_process::testing::Workspace>) {
    let broker = Broker::on(bus, route.clone(), "ada");
    let workspace = broker.workspace();
    let mut manager = CollaborationManager::with_peer_transport(broker);
    assert!(manager.send(CollabRequest::Hello {
        app_id: route.app_id.clone(),
        cluster_id: route.cluster_id,
        record: None,
        resource_type: None,
        handle: Some("ada".to_owned()),
    }));
    let _ = manager.poll();
    let connection = Connection::new(manager).expect("the connection joined its route");
    let store = ResourceStore::new(Rc::new(connection.port(None)));
    let number = u64::try_from(host.instances().count())
        .unwrap()
        .saturating_add(1);
    let spec = bus.launched(
        route,
        Spec::new(
            route.app_id.clone(),
            route.cluster_id.to_string(),
            number,
            "ada",
        ),
        &bundle,
    );
    let (spec, transport, window, watched): (
        Spec,
        Box<dyn tilo_render_protocol::patch::Transport>,
        _,
        _,
    ) = if shows {
        let (ours, theirs) = Channel::pair().unwrap();
        let watched = ours.as_fd().try_clone_to_owned().unwrap();
        (
            spec,
            Box::new(ChannelTransport::new(ours).unwrap()),
            Some(Window::over(ChannelTransport::new(theirs).unwrap())),
            Some(watched),
        )
    } else {
        (
            spec.showing(Shows::Nothing),
            Box::new(tilolang_process::hosted::NoView),
            None,
            None,
        )
    };
    let kept = tilolang_process::hosted::Kept {
        content: Some(content),
        ..tilolang_process::hosted::Kept::default()
    };
    let hosted = Hosted::new(
        spec,
        connection,
        (store, tilolang_process::hosted::memory_content()),
        Arc::new(bundle),
        &kept,
        transport,
        (&Rc::new(Phrases::new("en-US")), host.formats()),
        wake(),
    );
    host.add(hosted, watched);
    (window, workspace)
}

/// Invoke the app's own `action` on its root in the instance `host` runs, as `ada`.
fn invoke(host: &TilolangProcess, action: &str, args: Vec<Value>) {
    let hosted = super::sole_hosted(&host);
    let id = hosted
        .bundle()
        .meta
        .actions
        .iter()
        .find(|declared| declared.name == action)
        .unwrap_or_else(|| panic!("the app declares {action}"))
        .id
        .clone();
    let running = hosted.instance().host().expect("the instance runs");
    let root = running.root_of(&hosted.spec().app).expect("the app's root");
    let mut called = vec![Value::resource(&root)];
    called.extend(args);
    let actor =
        tilolang_tilo::runtime::Actor::Member(tilolang_tilo::runtime::ids::MemberId::person("ada"));
    running
        .runtime()
        .invoke_action(&actor, (id.as_str(), called))
        .unwrap_or_else(|error| panic!("{action} runs: {error}"));
}

/// The text field `field` of the app's root, as the instance `host` runs reads it.
fn root_text(host: &TilolangProcess, field: &str) -> String {
    let hosted = super::sole_hosted(&host);
    let running = hosted.instance().host().expect("the instance runs");
    let root = running.root_of(&hosted.spec().app).expect("the app's root");
    text_of(&running, &root, field)
}

/// The text field `field` of `at`, as `running` reads it.
fn text_of(
    running: &tilolang_tilo::host::Host,
    at: &tilolang_tilo::runtime::ResourceRef,
    field: &str,
) -> String {
    match running.runtime().read(at, field) {
        Ok(Value::Text(text)) => text,
        other => panic!("{field} reads {other:?}"),
    }
}

/// The text field `field` of the first of the root's `list`, as the instance `host` runs reads
/// it.
fn first_text(host: &TilolangProcess, list: &str, field: &str) -> String {
    let hosted = super::sole_hosted(&host);
    let running = hosted.instance().host().expect("the instance runs");
    let root = running.root_of(&hosted.spec().app).expect("the app's root");
    let Ok(Value::List(items)) = running.runtime().read(&root, list) else {
        panic!("{list} is a list");
    };
    let first = items
        .into_iter()
        .find_map(|item| match item {
            Value::Ref(r) => Some(std::rc::Rc::unwrap_or_clone(r.target)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{list} holds one"));
    text_of(&running, &first, field)
}

/// The moves the process said of its jobs, until one ended: the last.
fn ended(device: &runtime_portal::process_link::Descriptor) -> serde_json::Value {
    loop {
        match said(device) {
            FromProcess::Job { record, .. }
                if matches!(
                    record["state"].as_str(),
                    Some("done" | "failed" | "cancelled")
                ) =>
            {
                return record;
            }
            FromProcess::Job { .. } => {}
            other => panic!("only the job's moves are said: {other:?}"),
        }
    }
}

const COPIER: &str = "so.tilo.copier";

/// A file copied where the person asks, by the device: its window starts the copy and says how
/// it ended.
const COPIER_SOURCE: &str = r#"app so.tilo.copier "Copier" (icon: .hash, category: .utility)

op "file.copy"

type Copies {
    job: Text = ""
    said: Text = ""
}

root Copies

default view bar for Copies

/// What the device runs once the copy ended: what it said.
action copied(c: Copies, j: host.Job) {
    c.said = j.detail
}

/// Copy a file: the device runs it.
action copy(c: Copies, ask: Text) {
    match engine.start("file.copy", ask, done: j -> copied(c, j)) {
        .ok(job) => {
            c.job = job
        }
        .err(why) => {
            c.said = why
        }
    }
}

view bar(c: Copies) {
    std.page(c) {
        section("Copying") {
            ui.Text(c.said)
        }
    }
}
"#;

/// The copier's engine: its work needs nothing of the app's own, so the device's engine host
/// runs it, and the copy is made there.
struct Copier;

impl tilolang_engine::Provider for Copier {
    fn jobs(&self) -> &'static [tilolang_engine::JobOp] {
        const JOBS: &[tilolang_engine::JobOp] = &[tilolang_engine::JobOp::new(
            "file.copy",
            tilolang_engine::Needs::NOTHING,
        )];
        JOBS
    }

    fn call(&self, op: &str, _input: &str) -> Result<String, String> {
        Err(format!("no call `{op}`"))
    }

    fn start(
        &self,
        _job: &str,
        _op: &str,
        input: &str,
        moved: tilolang_engine::JobSink,
    ) -> Result<(), String> {
        let ask: serde_json::Value = serde_json::from_str(input).map_err(|e| e.to_string())?;
        let (from, to) = (
            ask["from"].as_str().unwrap_or_default(),
            ask["to"].as_str().unwrap_or_default(),
        );
        moved.moved(tilolang_engine::State::Running, serde_json::json!({}));
        match std::fs::copy(from, to) {
            Ok(bytes) => moved.moved(
                tilolang_engine::State::Done,
                serde_json::json!({ "bytes": bytes }),
            ),
            Err(error) => moved.moved(
                tilolang_engine::State::Failed,
                serde_json::json!({ "why": error.to_string() }),
            ),
        }
        Ok(())
    }

    fn cancel(&self, _job: &str) -> bool {
        false
    }
}

#[test]
fn a_device_job_runs_to_its_end_after_its_window_and_process_closed() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let device = device();
    tilolang_engine::register(COPIER, Arc::new(Copier));
    let folders = tempfile::tempdir().unwrap();
    let (source, destination) = (
        folders.path().join("beach.jpg"),
        folders.path().join("Kept beach.jpg"),
    );
    std::fs::write(&source, b"the sea").unwrap();
    let compiled = compile(COPIER_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the copier compiles: {diagnostics:?}"));
    let bundle = Bundle::new(&compiled, []);
    let bus = Rc::<Bus>::default();
    let route = RouteSpec::app(COPIER, uuid::Uuid::new_v4());

    // The person starts a copy in the app's window.
    let mut first = TilolangProcess::new(wake());
    let (mut window, _, _) = instance_on(
        &mut first,
        spec(1, "ada", &route),
        bundle,
        &route,
        Rc::default(),
        &bus,
    );
    settle(&mut first, &mut window);
    let ask = serde_json::json!({
        "from": source.display().to_string(),
        "to": destination.display().to_string(),
    });
    invoke(&first, "copy", vec![Value::text(ask.to_string())]);
    settle(&mut first, &mut window);
    // The device is asked to run it, with what the app runs once it ends.
    let FromProcess::EngineStart(job) = said(&device) else {
        panic!(
            "the device is asked to run the copy: {}",
            root_text(&first, "said")
        );
    };
    assert!(job.job.starts_with(UNDER), "{}", job.job);
    assert!(!job.here, "a copy needs nothing of the app's own");
    assert!(
        job.handlers.get("done").is_some_and(|done| !done.is_null()),
        "the start named its end: {}",
        job.handlers
    );
    assert_eq!(root_text(&first, "job"), job.job);
    assert!(
        !destination.exists(),
        "nothing is copied in the app's process"
    );

    // The window closes, and the app's process with it.
    drop(window);
    settle_with_no_view(&mut first);
    assert!(first.is_empty(), "the instance ended with its window");
    drop(first);

    // The device's engine host runs it to its end.
    engines::run(&job);
    let ended = ended(&device);
    drop(device);
    assert_eq!(ended["state"], "done", "the copy ran: {ended}");
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        b"the sea",
        "the copy was written"
    );
}

/// The instance runs each batch itself. Closing its window must leave it alive through
/// the final report, including when the start had no broker invocation to own that report.
#[test]
fn closing_contacts_during_an_import_keeps_the_job_and_its_report() {
    use std::fmt::Write as _;

    let device = device();
    let (app, bundle) = shipped(&shipped_dir().join("contacts"));
    let bus = Rc::<Bus>::default();
    let route = RouteSpec::app(&app, uuid::Uuid::new_v4());
    let content = tilolang_process::hosted::memory_content();
    let mut cards = String::new();
    for n in 1..=160 {
        write!(
            cards,
            "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Person {n}\r\n\
             EMAIL;TYPE=work:person{n}@example.org\r\nEND:VCARD\r\n"
        )
        .unwrap();
    }
    let file = tilolang_process::files::keep(&content, "Many.vcf", "text/vcard", cards.as_bytes())
        .unwrap();
    let mut process = TilolangProcess::new(wake());
    let (window, _) = opened(
        &mut process,
        bundle.clone(),
        &route,
        &bus,
        content.clone(),
        true,
    );
    let mut window = window.unwrap();
    settle(&mut process, &mut window);
    invoke(&process, "import_vcard", vec![Value::file(file)]);
    let FromProcess::EngineStart(job) = said(&device) else {
        panic!("the device records the import");
    };
    assert!(job.here && job.invocation.is_empty());
    process.turn();
    window.take();
    let running = tilolang_engine::job(&job.job).unwrap();
    assert_eq!(running["state"], "running");
    assert!((1..160).contains(&running["detail"]["cards"].as_u64().unwrap()));
    drop(window);
    settle_with_no_view(&mut process);
    assert!(process.is_empty());
    assert_eq!(tilolang_engine::job(&job.job).unwrap()["state"], "done");
    assert_eq!(ended(&device)["detail"]["imported"], 160);
    drop(process);

    // Reopen over the same workspace, with no view and none of the importing host's caches.
    let mut reader = TilolangProcess::new(wake());
    opened(&mut reader, bundle, &route, &bus, content, false);
    settle_with_no_view(&mut reader);
    let host = super::sole_hosted(&reader).instance().host().unwrap();
    let root = host.root_of(&app).unwrap();
    let read =
        |at: &tilolang_runtime::ResourceRef, field: &str| host.runtime().read(at, field).unwrap();
    assert_eq!(read(&root, "import"), Value::Opt(None));
    let Value::Ref(report) = read(&root, "last_import") else {
        panic!("the book keeps its report");
    };
    assert_eq!(read(&report.target, "imported"), Value::Int(160));
    let Value::List(contacts) = read(&root, "contacts") else {
        panic!("the book lists its contacts");
    };
    assert_eq!(contacts.len(), 160);
    for (n, contact) in (1..).zip(&contacts) {
        let Value::Ref(person) = contact else {
            panic!("a contact")
        };
        assert_eq!(
            read(&person.target, "name"),
            Value::text(format!("Person {n}"))
        );
        let Value::List(emails) = read(&person.target, "emails") else {
            panic!("a contact lists its mailboxes");
        };
        let [Value::Ref(mail)] = emails.as_slice() else {
            panic!("one mailbox")
        };
        assert_eq!(
            read(&mail.target, "value"),
            Value::text(format!("person{n}@example.org"))
        );
    }
}

#[test]
fn a_print_runs_to_its_end_after_its_window_closed() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let device = device();
    let (app, bundle) = shipped(&shipped_dir().join("print-centre"));
    let bus = Rc::<Bus>::default();
    let route = RouteSpec::app(&app, uuid::Uuid::new_v4());
    let content = tilolang_process::hosted::memory_content();
    let letter = tilolang_process::files::keep(&content, "letter.txt", "text/plain", b"Dear Bo,")
        .expect("the document is kept");

    // The person sends a document to a printer from Print Centre's window, on a computer whose
    // session says it prints.
    Published::install().publish(
        "printers",
        r#"{"serving":true,"queues":[],"jobs":[],"nearby":[]}"#,
    );
    let mut process = TilolangProcess::new(wake());
    let (window, _) = opened(&mut process, bundle, &route, &bus, content, true);
    let mut window = window.expect("a window");
    settle(&mut process, &mut window);
    invoke(&process, "absorb_document", vec![Value::file(letter)]);
    invoke(&process, "choose_printer", vec![Value::text("Office")]);
    invoke(&process, "send_to_printer", vec![]);
    settle(&mut process, &mut window);
    // A print reads what the app keeps, so it runs in the app's own process, which the device is
    // told of first and holds until it ends.
    let FromProcess::EngineStart(job) = said(&device) else {
        panic!("the device is told of the print");
    };
    assert!(job.here, "a print runs in the app's own process");
    assert!(
        job.handlers.get("done").is_some_and(|done| !done.is_null()),
        "the start named its end: {}",
        job.handlers
    );
    assert_eq!(
        first_text(&process, "documents", "job"),
        job.job,
        "the print started: {}",
        first_text(&process, "documents", "failed")
    );
    let ended = ended(&device);
    drop(device);
    assert_eq!(ended["id"], job.job);

    // The window closes; the process the device held for the print stays.
    drop(window);
    settle_with_no_view(&mut process);
    assert!(
        process.instances().next().is_none(),
        "no instance of the app runs"
    );
    if ended["state"] == "failed" {
        // This machine has no printer: the print says why it failed.
        assert!(ended["detail"].is_object(), "{ended}");
    }
}

const PAINTER: &str = "so.tilo.painter";

/// A page the device paints, and the window that shows how far it got.
const PAINTER_SOURCE: &str = r#"app so.tilo.painter "Painter" (icon: .hash, category: .utility)

op "page.paint"

type Page {
    job: Text = ""
    words: Text = ""
    painted: Int = 0
}

root Page

default view bar for Page

/// What the device runs once the page is painted.
action finished(p: Page, j: host.Job) {
    p.painted = j.done
}

/// Paint the page: the device runs it.
action paint(p: Page) {
    match engine.start("page.paint", "second", done: j -> finished(p, j)) {
        .ok(job) => {
            p.job = job
        }
        .err(why) => {
            p.words = why
        }
    }
}

/// The page names `job`, as a record kept from before Tilo restarted does.
action hold(p: Page, job: Text) {
    p.job = job
}

/// How far the job has got, as every window of the page shows it.
view bar(p: Page) {
    std.page(p) {
        section("Painting") {
            if let j = engine.job(p.job) {
                if j.state == .failed {
                    ui.Text("failed: {j.error}")
                } else if j.state == .done {
                    ui.Text("painted {j.done} of {j.total}")
                } else {
                    ui.Text("painting {j.done} of {j.total}")
                }
            } else {
                ui.Text("not started")
            }
        }
    }
}
"#;

/// The same page can paint on the device or use its own process's state.
struct Painter;

impl tilolang_engine::Provider for Painter {
    fn jobs(&self) -> &'static [tilolang_engine::JobOp] {
        use tilolang_engine::{JobOp, Needs};
        const JOBS: &[JobOp] = &[
            JobOp::new("page.paint", Needs::NOTHING),
            JobOp::new("page.local", Needs::APP_STATE),
        ];
        JOBS
    }

    fn call(&self, op: &str, _input: &str) -> Result<String, String> {
        Err(format!("no call `{op}`"))
    }

    fn start(
        &self,
        _job: &str,
        op: &str,
        _input: &str,
        moved: tilolang_engine::JobSink,
    ) -> Result<(), String> {
        if op != "page.local" {
            return Err("the device's engine host runs it".to_owned());
        }
        moved.moved(
            tilolang_engine::State::Done,
            serde_json::json!({ "done": 4, "total": 4 }),
        );
        Ok(())
    }

    fn cancel(&self, _job: &str) -> bool {
        false
    }
}

/// Opening a window runs without a broker invocation. Its job must finish even
/// when no view asks for progress, and later turns must not repeat the edit.
#[test]
fn opening_a_window_receives_its_job_result_once() {
    check_opened_job("page.paint");
}

#[test]
fn a_window_can_finish_its_own_job_before_the_device_has_a_record() {
    check_opened_job("page.local");
}

fn check_opened_job(op: &str) {
    let device = device();
    tilolang_engine::register(PAINTER, Arc::new(Painter));
    let source = r#"app so.tilo.painter "Painter" (icon: .hash, category: .utility)
op "page.paint"
type Page {
    words: Text = ""
}
root Page
default view painting for Page

/// Read the page once when it opens.
opened action load(p: Page) {
    if p.words == "" {
        match engine.start("page.paint", "second", progress: j -> moved(p, j), done: j -> finished(p, j)) {
            .ok(_) => { p.words = "Loading" }
            .err(why) => { p.words = why }
        }
    }
}

/// Report progress even if the first record already says done.
action moved(p: Page, j: host.Job) {
    p.words = "{p.words} {j.done}"
}

/// Each completion adds one mark.
action finished(p: Page, j: host.Job) {
    p.words = "{p.words} of {j.total}"
}

view painting(p: Page) {
    ui.Text(p.words)
}
"#;
    let source = source.replace("page.paint", op);
    let compiled = compile(&source, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the page compiles: {diagnostics:?}"));
    let bus = Rc::<Bus>::default();
    bus.wake_on_answers(wake());
    let route = RouteSpec::app(PAINTER, uuid::Uuid::new_v4());
    let mut host = TilolangProcess::new(wake());
    let (window, _) = opened(
        &mut host,
        Bundle::new(&compiled, []),
        &route,
        &bus,
        tilolang_process::hosted::memory_content(),
        true,
    );
    let mut window = window.expect("the page opens");
    settle(&mut host, &mut window);
    let FromProcess::EngineStart(job) = said(&device) else {
        panic!("the device is asked to paint");
    };
    assert!(job.invocation.is_empty());
    assert_eq!(job.here, op == "page.local");
    if job.here {
        assert_eq!(ended(&device)["id"], job.job);
    } else {
        assert_eq!(root_text(&host, "words"), "Loading");
        let (_, id) = tilo_actions::remote::parse_job_path(&job.job).expect("a job path");
        bus.publish_device_record(
            &tilo_actions::remote::device_record_space(&DEVICE),
            tilo_actions::remote::DEVICE_JOBS,
            &id,
            serde_json::json!({
                "id": id, "app": PAINTER, "op": "page.paint", "state": "done",
                "detail": { "done": 4, "total": 4 },
            }),
        );
    }
    settle(&mut host, &mut window);
    settle(&mut host, &mut window);
    assert_eq!(root_text(&host, "words"), "Loading 4 of 4");
}

#[test]
fn a_window_that_did_not_start_a_job_follows_it_from_the_devices_records() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let device = device();
    tilolang_engine::register(PAINTER, Arc::new(Painter));
    let compiled = compile(PAINTER_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the painter compiles: {diagnostics:?}"));
    let bundle = Bundle::new(&compiled, []);
    let bus = Rc::<Bus>::default();
    bus.wake_on_answers(wake());
    let route = RouteSpec::app(PAINTER, uuid::Uuid::new_v4());

    // Window A starts the job; window B, another window of the page in a process of its own,
    // started nothing.
    let mut first = TilolangProcess::new(wake());
    let (window, _) = opened(
        &mut first,
        bundle.clone(),
        &route,
        &bus,
        tilolang_process::hosted::memory_content(),
        true,
    );
    let mut a = window.expect("window A");
    settle(&mut first, &mut a);
    let mut second = TilolangProcess::new(wake());
    let (window, _) = opened(
        &mut second,
        bundle,
        &route,
        &bus,
        tilolang_process::hosted::memory_content(),
        true,
    );
    let mut b = window.expect("window B");
    settle(&mut second, &mut b);
    invoke(&first, "paint", vec![]);
    settle(&mut first, &mut a);
    let FromProcess::EngineStart(job) = said(&device) else {
        panic!("the device is asked to paint");
    };
    assert!(job.job.starts_with(UNDER), "{}", job.job);
    // What runs once it ends goes to the device as the app's own published action, the job's
    // record left for the device to fill in.
    let done = &job.handlers["done"];
    assert!(
        done["action"]
            .as_str()
            .is_some_and(|action| action.ends_with("finished")),
        "{done}"
    );
    assert!(
        done["resource"]
            .as_str()
            .is_some_and(|resource| resource.contains(PAINTER)),
        "{done}"
    );
    assert_eq!(
        done["arguments"]["j"],
        serde_json::json!({ "$job": null }),
        "{done}"
    );
    let (_, id) = tilo_actions::remote::parse_job_path(&job.job).expect("a job's path");
    let space = tilo_actions::remote::device_record_space(&DEVICE);
    let publish = |state: &str, done: u64| {
        bus.publish_device_record(
            &space,
            tilo_actions::remote::DEVICE_JOBS,
            &id,
            serde_json::json!({
                "id": id, "app": PAINTER, "op": "page.paint", "state": state,
                "detail": { "done": done, "total": 4 },
            }),
        );
    };

    // The device's record of the job moves, and window B, which never held it, shows each move.
    publish("running", 1);
    settle(&mut second, &mut b);
    assert!(shown(&b).contains("painting 1 of 4"), "{}", shown(&b));
    publish("running", 3);
    settle(&mut second, &mut b);
    assert!(shown(&b).contains("painting 3 of 4"), "{}", shown(&b));
    publish("done", 4);
    settle(&mut second, &mut b);
    assert!(shown(&b).contains("painted 4 of 4"), "{}", shown(&b));
    // Window A reads it from the same records.
    settle(&mut first, &mut a);
    assert!(shown(&a).contains("painted 4 of 4"), "{}", shown(&a));
}

/// A job a page names that the device holds no record of, and that this process did not start,
/// was lost when Tilo restarted while it ran: it reads failed, saying so, rather than as a job
/// whose record has not been read yet. One this process started that the device has not recorded
/// yet is still being made, and reads as not read yet.
#[test]
fn a_job_the_device_lost_when_tilo_restarted_reads_failed() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let device = device();
    tilolang_engine::register(PAINTER, Arc::new(Painter));
    let compiled = compile(PAINTER_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the painter compiles: {diagnostics:?}"));
    let bus = Rc::<Bus>::default();
    bus.wake_on_answers(wake());
    let route = RouteSpec::app(PAINTER, uuid::Uuid::new_v4());
    let mut process = TilolangProcess::new(wake());
    let (window, _) = opened(
        &mut process,
        Bundle::new(&compiled, []),
        &route,
        &bus,
        tilolang_process::hosted::memory_content(),
        true,
    );
    let mut window = window.expect("the window");
    settle(&mut process, &mut window);

    // A job this process starts reads as not read yet until the device records it.
    invoke(&process, "paint", vec![]);
    settle(&mut process, &mut window);
    let FromProcess::EngineStart(_) = said(&device) else {
        panic!("the device is asked to paint");
    };
    assert!(shown(&window).contains("not started"), "{}", shown(&window));

    // The page names one a Tilo that ran before this one started: the device holds none of it.
    let before = tilo_actions::remote::device_job_path(&DEVICE, "from-before-the-restart");
    invoke(&process, "hold", vec![Value::text(&before)]);
    settle(&mut process, &mut window);
    assert!(
        shown(&window).contains("failed: Tilo restarted before it finished"),
        "{}",
        shown(&window)
    );
}

const CLIPPER: &str = "so.tilo.clipper";

/// A clip an engine opened from a library makes, and what the app keeps once it is made.
const CLIPPER_SOURCE: &str = r#"app so.tilo.clipper "Clipper" (icon: .hash, category: .utility)

op "clip"

type Clips {
    job: Text = ""
    words: Text = ""
    kept: Text = ""
}

type Made {
    url: Text
}

root Clips

default view bar for Clips

/// What runs once the clip is made: the file it made.
action made(c: Clips, j: host.Job) {
    if j.state == .done {
        match json.decode<Made>(j.detail) {
            .ok(made) => {
                c.kept = made.url
            }
            .err(why) => {
                c.words = why
            }
        }
    }
}

/// Make a clip: the app's engine makes it in the app's own process.
action clip(c: Clips) {
    match engine.start("clip", "\{\}", done: j -> made(c, j)) {
        .ok(job) => {
            c.job = job
        }
        .err(why) => {
            c.words = why
        }
    }
}

view bar(c: Clips) {
    std.page(c) {
        section("Clips") {
            ui.Text(c.kept)
        }
    }
}
"#;

/// The clipper's engine, as a library exports it: each clip is made on a thread of its own after
/// `start` returned, kept through the device the job was handed, and told done with its file.
mod clipper {
    use tilo_engine_loader::{Device, EngineApi, Frames, JobOp, JobSink, Needs};

    fn jobs() -> &'static [JobOp] {
        const JOBS: &[JobOp] = &[JobOp::new("clip", Needs::APP_STATE)];
        JOBS
    }

    fn call(_device: &Device, op: &str, _input: &str) -> Result<String, String> {
        Err(format!("no call `{op}`"))
    }

    fn start(
        device: &Device,
        _job: &str,
        _op: &str,
        _input: &str,
        moved: &JobSink,
    ) -> Result<(), String> {
        let (device, moved) = (*device, *moved);
        std::thread::Builder::new()
            .name("clipper".to_owned())
            .spawn(move || {
                moved.moved("running", r#"{"done":1,"total":2}"#);
                match device.keep_content("clip.avi", "video/x-msvideo", b"a moving picture") {
                    Ok(kept) => moved.moved(
                        "done",
                        &serde_json::json!({ "url": format!("tilo-blob://{}", kept.hash) })
                            .to_string(),
                    ),
                    Err(why) => {
                        moved.moved("failed", &serde_json::json!({ "why": why }).to_string());
                    }
                }
            })
            .map_err(|error| format!("the clipper's thread: {error}"))?;
        Ok(())
    }

    fn status(_device: &Device, job: &str) -> Result<String, String> {
        Err(format!("the device records `{job}`"))
    }

    fn stream(
        _device: &Device,
        _op: &str,
        _input: &str,
        _frames: &Frames,
    ) -> Result<String, String> {
        Err("no streams".to_owned())
    }

    fn cancel(_device: &Device, _job: &str) -> bool {
        false
    }

    pub const API: EngineApi = EngineApi {
        app: super::CLIPPER,
        jobs,
        call,
        start,
        status,
        stream,
        cancel,
    };
}

#[test]
fn a_loaded_engines_job_reaches_its_done_after_its_window_closed() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let device = device();
    tilolang_process::loaded_engines::give(clipper::API);
    let compiled = compile(CLIPPER_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the clipper compiles: {diagnostics:?}"));
    let bundle = Bundle::new(&compiled, []);
    let bus = Rc::<Bus>::default();
    let route = RouteSpec::app(CLIPPER, uuid::Uuid::new_v4());
    let content = tilolang_process::hosted::memory_content();

    // The person starts a clip in the app's window.
    let mut process = TilolangProcess::new(wake());
    let (window, _) = opened(&mut process, bundle, &route, &bus, content.clone(), true);
    let mut window = window.expect("a window");
    settle(&mut process, &mut window);
    invoke(&process, "clip", vec![]);
    settle(&mut process, &mut window);

    // The device is told of it first, and the engine runs it in the app's own process.
    let FromProcess::EngineStart(job) = said(&device) else {
        panic!(
            "the device is told of the clip: {}",
            root_text(&process, "words")
        );
    };
    assert!(job.job.starts_with(UNDER), "{}", job.job);
    assert!(
        job.here,
        "a loaded engine's job runs in the app's own process"
    );
    assert!(
        job.handlers.get("done").is_some_and(|done| !done.is_null()),
        "the start named its end: {}",
        job.handlers
    );
    assert_eq!(root_text(&process, "job"), job.job);

    // The window closes; the engine's moves still reach the device's record, the last with the
    // file the clip made, kept in the app's store.
    drop(window);
    settle_with_no_view(&mut process);
    let ended = ended(&device);
    drop(device);
    assert_eq!(ended["id"], job.job, "{ended}");
    assert_eq!(ended["state"], "done", "the clip was made: {ended}");
    let url = ended["detail"]["url"].as_str().expect("the clip's file");
    let hash = url.strip_prefix("tilo-blob://").expect("a content address");
    assert_eq!(
        tilolang_process::files::read(&content, hash).as_deref(),
        Some(&b"a moving picture"[..]),
        "the clip is kept in the app's own store"
    );
}

const HELD: &str = "so.tilo.held";

/// An app whose action starts work in its own process, with the action that runs once it ends.
const HELD_SOURCE: &str = r#"app so.tilo.held "Held" (icon: .hash, category: .utility)

op "work"

type Kept {
    job: Text = ""
    said: Text = ""
}

root Kept

default view bar for Kept

/// What runs once the device's work ends: the detail it carried.
action finished(k: Kept, j: host.Job) {
    k.said = j.detail
}

/// Starts the device's work, naming what runs once it ends.
action begin(k: Kept) (label: "Begin") {
    match engine.start("work", "the input", done: j -> finished(k, j)) {
        .ok(job) => {
            k.job = job
        }
        .err(why) => {
            k.said = why
        }
    }
}

view bar(k: Kept) {
    std.page(k) {
        section("Work") {
            ui.Text(k.said)
        }
    }
}
"#;

/// The held app's engine: its work needs what the app's own process keeps, so it runs there.
struct HeldWork;

impl tilolang_engine::Provider for HeldWork {
    fn jobs(&self) -> &'static [tilolang_engine::JobOp] {
        const JOBS: &[tilolang_engine::JobOp] = &[tilolang_engine::JobOp::new(
            "work",
            tilolang_engine::Needs::APP_STATE,
        )];
        JOBS
    }

    fn call(&self, op: &str, _input: &str) -> Result<String, String> {
        Err(format!("no call `{op}`"))
    }

    fn start(
        &self,
        _job: &str,
        _op: &str,
        input: &str,
        moved: tilolang_engine::JobSink,
    ) -> Result<(), String> {
        // It ends before the action that started it returns, the worst case there is.
        moved.moved(tilolang_engine::State::Running, serde_json::json!({}));
        moved.moved(
            tilolang_engine::State::Done,
            serde_json::json!({ "answer": input }),
        );
        Ok(())
    }

    fn cancel(&self, _job: &str) -> bool {
        false
    }
}

/// A call that starts a job in the app's own process stays open until the job ends: the app does
/// not answer it, and the `done:` action its start named runs and keeps what the job carried.
#[test]
fn a_job_in_the_apps_process_answers_its_call_and_runs_its_done() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let device = device();
    tilolang_engine::register(HELD, Arc::new(HeldWork));
    let compiled = compile(HELD_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the held app compiles: {diagnostics:?}"));
    let bundle = Bundle::new(&compiled, []);
    let bus = Rc::<Bus>::default();
    let route = RouteSpec::app(HELD, uuid::Uuid::new_v4());

    // A call reaches the app, which starts its work in its own process.
    let mut process = TilolangProcess::new(wake());
    let (mut window, sent, inbox) = instance_on(
        &mut process,
        spec(1, "ada", &route),
        bundle,
        &route,
        Rc::default(),
        &bus,
    );
    settle(&mut process, &mut window);
    let begin = super::sole_hosted(&process)
        .published()
        .iter()
        .find(|action| action.action_label == "Begin")
        .unwrap_or_else(|| panic!("the app publishes Begin"))
        .address
        .clone();
    let served = tilo_actions::InvocationId::new();
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id: 7,
        invocation: served,
        resource: begin.resource,
        action: begin.action,
        argument: None,
        actor: tilo_actions::MemberId::person("ada").into(),
        context: None,
    });
    settle(&mut process, &mut window);

    // The device is told of the job, which runs in the app's own process and names its end.
    let FromProcess::EngineStart(job) = said(&device) else {
        panic!("the device is told of the work");
    };
    assert!(job.here, "the work runs in the app's own process");
    assert_eq!(job.invocation, served.to_string());
    let done = job.handlers["done"].clone();
    assert!(done.is_object(), "the start named its end: {done}");
    assert_eq!(root_text(&process, "job"), job.job);

    // It ends at once, and the app answers nothing: the call stays open for the device, which
    // runs the done action as its child and ends it with what that answers.
    let ended = ended(&device);
    assert_eq!(ended["state"], "done", "the work ran: {ended}");
    // The tests share the process's one device link: it is let go as soon as this one is done
    // hearing the job.
    drop(device);
    settle(&mut process, &mut window);
    assert!(
        answered(&sent, 7).is_none(),
        "the app leaves the call to the device: {:?}",
        sent.borrow()
    );

    // The device runs the done action as the call's child, at the address and action the app
    // published for it and with the job's record in the slot the app left: dispatched as an
    // invocation of the app's, as the device's dispatch delivers one.
    let done_resource = done["resource"]
        .as_str()
        .unwrap_or_else(|| panic!("the end names its resource: {done}"))
        .to_owned();
    let done_action = done["action"]
        .as_str()
        .unwrap_or_else(|| panic!("the end names its action: {done}"))
        .to_owned();
    let mut arguments = done["arguments"].as_object().cloned().unwrap_or_default();
    for argument in arguments.values_mut() {
        if argument.get("$job").is_some() {
            argument.clone_from(&ended);
        }
    }
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id: 8,
        invocation: tilo_actions::InvocationId::new(),
        resource: done_resource,
        action: done_action,
        argument: tilo_actions::remote::InvokeArgument::Json(arguments).to_slot(),
        actor: tilo_actions::MemberId::person("ada").into(),
        context: None,
    });
    settle(&mut process, &mut window);
    let said = root_text(&process, "said");
    assert!(
        said.contains("the input"),
        "the done action kept what the job carried: {said}"
    );
    assert!(
        answered(&sent, 7).is_none(),
        "and the app still leaves the call to the device"
    );
}

const TALLY: &str = "so.tilo.tally";

/// A desk whose work runs on the device, and what is kept once it ended: a record only its
/// author reads, made after the run waited on its job.
const TALLY_SOURCE: &str = r#"app so.tilo.tally "Tally" (icon: .hash, category: .utility)

op "page.paint"

/// What the work left, read by whoever it was made for alone.
type Kept (title: what, readers: author) {
    what: Text = ""
}

type Desk {
    kept: Collection<Kept>
    said: Text = ""
}

root Desk

default view desk for Desk

view desk(d: Desk) {
    std.page(d) {
        ui.Text("{d.kept.len()} kept")
    }
}

/// Keep what the work did, once its job ended.
action kept(d: Desk, j: host.Job) {
    require j.state == .done "{j.error}"
    d.kept.insert(Kept(what: "the work ended"))
}

/// Run the work on the device, and keep what it did once it ended.
action work(d: Desk) {
    match engine.start("page.paint", "") {
        .ok(job) => kept(d, engine.wait(job)),
        .err(why) => {
            d.said = why
        }
    }
}
"#;

/// The tally's window, as `ada`'s device opens it, and the agent `by` asking it to run its work
/// as invocation 7: the work starts on the device and the run waits on its job, which then ends.
/// What the connection sent, and the instance's host.
fn work_waited_on(
    by: (
        tilo_actions::Actor,
        Option<Box<tilo_actions::ActionContext>>,
    ),
) -> (TilolangProcess, Sent) {
    let device = device();
    tilolang_engine::register(TALLY, Arc::new(Painter));
    let compiled = compile(TALLY_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the tally compiles: {diagnostics:?}"));
    let bundle = Bundle::new(&compiled, []);
    let bus = Rc::<Bus>::default();
    bus.wake_on_answers(wake());
    let route = RouteSpec::app(TALLY, uuid::Uuid::new_v4());
    let mut process = TilolangProcess::new(wake());
    let (mut window, sent, inbox) = instance_on(
        &mut process,
        spec(1, "ada", &route),
        bundle,
        &route,
        Rc::default(),
        &bus,
    );
    settle(&mut process, &mut window);
    let work = super::sole_hosted(&process)
        .published()
        .iter()
        .find(|action| action.action_label == "Work")
        .unwrap_or_else(|| panic!("the app publishes Work"))
        .address
        .clone();
    let (actor, context) = by;
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id: 7,
        invocation: tilo_actions::InvocationId::new(),
        resource: work.resource,
        action: work.action,
        argument: None,
        actor,
        context,
    });
    settle(&mut process, &mut window);
    let FromProcess::EngineStart(job) = said(&device) else {
        panic!("the device is asked to run the work");
    };
    drop(device);
    assert!(
        answered(&sent, 7).is_none(),
        "the call waits on its job: {:?}",
        sent.borrow()
    );
    let (_, id) = tilo_actions::remote::parse_job_path(&job.job).expect("a job's path");
    bus.publish_device_record(
        &tilo_actions::remote::device_record_space(&DEVICE),
        tilo_actions::remote::DEVICE_JOBS,
        &id,
        serde_json::json!({ "id": id, "app": TALLY, "op": "page.paint", "state": "done" }),
    );
    settle(&mut process, &mut window);
    (process, sent)
}

/// An agent's run that waited on its job goes on acting for its person: what it keeps once the
/// job ended is that person's, read by them and nobody else, as what it wrote before it waited
/// would have been. An agent acting for nobody still makes no such record.
#[test]
fn an_agents_run_that_waited_on_its_job_keeps_its_record_for_its_person() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let (process, sent) = work_waited_on(agent_step("helper", "ada"));
    assert!(
        matches!(
            answered(&sent, 7),
            Some(tilo_actions::InvocationUpdate::Succeeded { .. })
        ),
        "the call ends with the run: {:?}",
        answered(&sent, 7)
    );
    let hosted = super::sole_hosted(&process);
    let running = hosted.instance().host().expect("the instance runs");
    let root = running.root_of(&hosted.spec().app).expect("the app's root");
    let Ok(Value::List(kept)) = running.runtime().read(&root, "kept") else {
        panic!("the desk keeps a list");
    };
    let [Value::Ref(kept)] = kept.as_slice() else {
        panic!("the run kept one record: {kept:?}");
    };
    let person = |who: &str| {
        tilolang_tilo::runtime::Actor::Member(tilolang_tilo::runtime::ids::MemberId::person(who))
    };
    assert!(
        running
            .runtime()
            .readers_admit(&person("ada"), &kept.target),
        "the agent's person reads what it kept"
    );
    assert!(
        !running
            .runtime()
            .readers_admit(&person("ben"), &kept.target),
        "another member does not"
    );

    // Acting for nobody, the same run's record is no person's: the store refuses it, and the
    // call ends saying so.
    let nobody = tilo_actions::ActionInvoker::agent("helper", "ada");
    let actor = tilo_actions::Actor::Member(
        nobody
            .acting
            .by
            .member_id()
            .cloned()
            .expect("an agent is a member"),
    );
    let context = tilo_actions::ActionContext {
        invoker: Some(nobody),
        ..tilo_actions::ActionContext::default()
    };
    let (_, sent) = work_waited_on((actor, Some(Box::new(context))));
    let refused = format!("{:?}", answered(&sent, 7));
    assert!(refused.contains("no person made it"), "{refused}");
}
