//! A Terminal window's shell, as a person's device runs it: the app's process holds no route of
//! its own to the shell runtime, so it asks the daemon for each shell on its own line, and the
//! daemon opens it on its one connection to the runtime's supervisor and carries it back. Here
//! the supervisor is the real one and the daemon's end of the line is the daemon's own lane; the
//! window is the app's window, typed into as a person types.

use std::io::{BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value as Json, json};
use tilo_action_line::LineClient;
use tilo_action_line_serve::serve_lines_with;
use tilo_actions::InvocationId;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, HostedContentPuts,
    InvocationReceipt, InvocationState, InvokeRequest, Pending,
};
use tilolang_tilo::host::RootView;
use ush::control_line::ControlLine;

use crate::change_marks::{Driven as _, action_id};

const TERMINAL: &str = "so.tilo.terminal";

/// What the window says when its shell could not start: its card, whose one action ("Try
/// again") opens the shell again, and is addressed by the card.
const CLIPBOARD: &str = "Let programs set the clipboard";
const REFUSED: &str = "The shell couldn't start";

/// What an agent is answered of a shell it may not act in: a device that runs no shell of that
/// id, the same words a missing id is answered with, so the answer tells it nothing of the
/// device's own shell.
fn not_live(shell: &str) -> String {
    format!("no session `{shell}` is live on this device")
}

/// How long the shell may take to do what the person asked of it.
const PATIENCE: Duration = Duration::from_secs(30);

/// The daemon's dispatch, which nothing here asks: the app's line carries its shells beside it.
#[derive(Clone)]
struct NoActions;

impl ActionProvider for NoActions {
    fn query(
        &self,
        _caller: &Caller,
        _query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownAction))
    }

    fn invoke(
        &self,
        _caller: &Caller,
        _request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownAction))
    }

    fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
        None
    }

    fn cancel(&self, _caller: &Caller, _id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownInvocation))
    }
}

/// The person's settings, as the session's settings service keeps them for this process: an
/// app's preferences (`settings/apps/<app>`), each changed only through its field's setter and
/// published again whole. Nothing else of the platform is read here.
#[derive(Clone, Default)]
struct Settings {
    /// Each app's preferences, as their setters wrote them, and their newest reading not yet
    /// taken.
    apps: Arc<Mutex<std::collections::BTreeMap<String, Preferences>>>,
}

#[derive(Default)]
struct Preferences {
    stored: Map<String, Json>,
    fresh: Arc<Mutex<Option<String>>>,
}

use super::FollowedReading as Followed;

const NOTHING_READ: &str = "nothing reads the platform's resources here";

impl tilolang_tilo::platform_apps::PublishedSource for Settings {
    fn follow(
        &self,
        resource: &str,
        _wake: tilo_rt::wake::WakeHandle,
    ) -> Result<Box<dyn tilolang_tilo::platform_apps::Reading>, String> {
        if !resource.starts_with("settings/apps/") {
            return Err(NOTHING_READ.to_owned());
        }
        let (stored, fresh) = {
            let mut apps = self.apps.lock().unwrap();
            let app = apps.entry(resource.to_owned()).or_default();
            let section = (app.stored.clone(), Arc::clone(&app.fresh));
            drop(apps);
            section
        };
        // A section nobody set yet reads as its defaults.
        *fresh.lock().unwrap() = Some(Json::Object(stored).to_string());
        Ok(Box::new(Followed(fresh)))
    }

    fn invoke(
        &self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Json>,
    ) -> Result<(), String> {
        if !resource.starts_with("settings/apps/") {
            return Err(NOTHING_READ.to_owned());
        }
        let field = action
            .strip_prefix("set-")
            .ok_or_else(|| format!("`{action}` is no preference's setter"))?
            .replace('-', "_");
        let value = arguments
            .get("value")
            .cloned()
            .ok_or_else(|| format!("`{action}` takes the preference's value"))?;
        let mut apps = self.apps.lock().unwrap();
        let app = apps.entry(resource.to_owned()).or_default();
        app.stored.insert(field, value);
        *app.fresh.lock().unwrap() = Some(Json::Object(app.stored.clone()).to_string());
        drop(apps);
        Ok(())
    }
}

/// The settings service this test binary reads through: a process installs its source once.
fn settings() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        tilolang_tilo::platform_apps::install(Box::new(Settings::default()));
    });
}

/// The signed-in person owns this device, as the files sign-in and provisioning write say: the
/// device's own shell is theirs to open once they allow it.
fn signed_in_owner(dir: &Path, env: &mut tilo_test_env::ScopedEnv) {
    let key = [7_u8; 32];
    let root = dir.join("identity-root");
    std::fs::create_dir_all(root.join("user-identity")).unwrap();
    std::fs::write(root.join("user-identity/pubkey.bin"), key).unwrap();
    let config = dir.join("config");
    std::fs::create_dir_all(config.join("tilo/identity")).unwrap();
    std::fs::write(
        config.join("tilo/identity/primary.json"),
        json!({"group_public_key": key}).to_string(),
    )
    .unwrap();
    env.set("TILO_IDENTITY_ROOT", &root);
    env.set("XDG_CONFIG_HOME", &config);
}

/// The device's shell runtime's supervisor, serving at a socket under `dir`.
fn supervisor(dir: &Path) -> PathBuf {
    let socket = dir.join("ush.sock");
    let store = ush::Store::at(dir.join("ush"));
    let serving = socket.clone();
    std::thread::spawn(move || ush::supervisor::serve(&serving, &store, Path::new("/")));
    let until = Instant::now() + PATIENCE;
    while !socket.exists() {
        assert!(Instant::now() < until, "the supervisor never listens");
        std::thread::sleep(Duration::from_millis(10));
    }
    socket
}

/// The app's line to its daemon, the daemon's end carrying its shells on `control`: what the
/// daemon hands an app's own process.
fn line_to(control: &'static ControlLine) -> LineClient {
    let (app, daemon) = UnixStream::pair().unwrap();
    let writer = Mutex::new(daemon.try_clone().unwrap());
    let out: tilo_action_line_serve::shells::Out = Arc::new(move |line: String| {
        let _ = writeln!(writer.lock().unwrap(), "{line}");
    });
    let shells = tilo_action_line_serve::shells::AppShells::new(
        "",
        tilo_action_line_serve::shells::Asker::Person,
        Arc::new(|| Ok(())),
        Arc::new(ush::app_shells::Runtime(control)),
        out,
    );
    let input = BufReader::new(daemon.try_clone().unwrap());
    std::thread::spawn(move || {
        serve_lines_with(
            |_| Ok((NoActions, Caller::local_system())),
            &HostedContentPuts::default(),
            None,
            input,
            daemon,
            None,
            Some(&shells),
        );
    });
    LineClient::of_stream(app).unwrap()
}

/// The window's session record.
fn session_of(app: &super::Session) -> tilolang_tilo::runtime::ResourceRef {
    app.instance_host()
        .root_of_layer(
            TERMINAL,
            &RootView {
                root: Some("session".to_owned()),
                view: None,
            },
        )
        .expect("the window shows its session")
}

/// What the window's session says of itself: `field` of its record, as text.
fn said(app: &super::Session, field: &str) -> String {
    let session = session_of(app);
    match app.instance_host().runtime().read(&session, field) {
        Ok(tilolang_tilo::runtime::Value::Text(text)) => text,
        Ok(other) => format!("{other:?}"),
        Err(error) => panic!("the session reads its {field}: {error:?}"),
    }
}

/// The address the window publishes its session at: the resource offering its "Inspect session".
fn session_address(app: &mut super::Session) -> String {
    let resources = app.harness().resources();
    let published = crate::change_marks::flattened(&resources);
    published
        .iter()
        .find(|resource| {
            resource
                .actions
                .iter()
                .any(|action| action.label == "Inspect session")
        })
        .map_or_else(
            || {
                let ids: Vec<_> = published.iter().map(|r| r.id.as_str()).collect();
                panic!("the window publishes no session, only {ids:?}")
            },
            |resource| resource.id.as_str().to_owned(),
        )
}

/// How the window's session stands, in its own words (`failed: This device, why`), as its
/// "Inspect session" action says it.
fn standing(app: &mut super::Session) -> String {
    let session = session_address(app);
    let inspect = action_id(app, &session, "Inspect session");
    let answer = app
        .invoke(None, None, &session, &inspect, &Map::new())
        .expect("the session says how it stands");
    match answer.value {
        Some(Json::String(text)) => text,
        other => format!("{other:?}"),
    }
}

/// A few of the host's turns and the window's frames: a window with a live shell never rests,
/// since what the shell prints keeps arriving, so it is turned rather than settled.
fn pump(app: &mut super::Session) {
    for _ in 0..4 {
        let changed = app.host.turn();
        let framed = app.window.frame();
        let _ = app.dispatch();
        if !changed && !framed && !app.host.owes_work() {
            break;
        }
    }
}

/// Settle the window until `done` says it is where the person waits for it.
fn wait_for(app: &mut super::Session, what: &str, done: impl Fn(&mut super::Session) -> bool) {
    let until = Instant::now() + PATIENCE;
    loop {
        pump(app);
        if done(app) {
            return;
        }
        assert!(
            Instant::now() < until,
            "{what}: the session's trouble is {:?}, its screen {:?}",
            said(app, "trouble"),
            screen(app)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The engine's answer to `op` on the window's shell, as the person at the window asks: a
/// host shell is only read by its person.
fn asked(app: &super::Session, op: &str) -> Result<String, String> {
    tilo_terminal::ops::call_as(
        op,
        &json!({ "shell": said(app, "shell") }).to_string(),
        &tilo_terminal::ops::NoOpener,
        tilolang_engine::Caller::Person,
    )
}

/// Whether the window's session holds a shell its device runs now, as the engine says: read
/// without the window, which a live shell never lets rest.
fn live(app: &mut super::Session) -> bool {
    !said(app, "shell").is_empty()
        && asked(app, "inspect")
            .ok()
            .and_then(|inspect| serde_json::from_str::<Json>(&inspect).ok())
            .is_some_and(|inspect| inspect["ended"] == false)
}

/// What the engine says of the window's shell now.
fn inspected(app: &super::Session) -> Json {
    let inspect = asked(app, "inspect").expect("the window's shell is the engine's");
    serde_json::from_str(&inspect).unwrap()
}

/// Where the window draws its grid: x, y, width and height.
fn grid_rect(app: &mut super::Session) -> [f64; 4] {
    app.harness().relayout();
    let inspection = app.harness().inspection();
    let nodes = inspection.root.nodes();
    nodes
        .iter()
        .find(|node| node.widget == "Terminal")
        .map_or_else(
            || {
                let shown: Vec<_> = nodes.iter().map(|node| node.widget.clone()).collect();
                panic!("the window shows no shell: {shown:?}")
            },
            |node| node.rect,
        )
}

/// Open the grid's menu, as a person does with a secondary click on it.
fn open_grid_menu(app: &mut super::Session) {
    let [x, y, width, height] = grid_rect(app);
    app.harness()
        .right_click_at(x + width / 2.0, y + height / 2.0);
    pump(app);
}

/// How the grid's menu shows the clipboard setting, read with the menu open, then closed again.
fn menu_check(app: &mut super::Session) -> Option<ui::accesskit::Toggled> {
    open_grid_menu(app);
    let (_, row) = app
        .window
        .menu_item(CLIPBOARD)
        .expect("the setting in the menu");
    app.harness().key("Escape");
    pump(app);
    row.toggled()
}

/// Choose `name` in the grid's menu, pressed where it is drawn.
fn choose_in_grid_menu(app: &mut super::Session, name: &str) {
    open_grid_menu(app);
    let rect = app
        .window
        .menu_item(name)
        .unwrap_or_else(|| panic!("{name:?} in the grid's menu"))
        .1
        .bounds()
        .expect("the row is laid out");
    app.window.click_at(
        f64::midpoint(rect.x0, rect.x1),
        f64::midpoint(rect.y0, rect.y1),
    );
    pump(app);
}

/// The text the window's shell shows now.
fn screen(app: &super::Session) -> String {
    let read = asked(app, "read_screen").unwrap_or_default();
    serde_json::from_str::<Json>(&read).unwrap_or_default()["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The id of the control the window names `name`, when it shows one.
fn control_named(app: &mut super::Session, name: &str) -> Option<String> {
    app.harness().relayout();
    let inspection = app.harness().inspection();
    let nodes = inspection.root.nodes();
    let found = nodes
        .iter()
        .filter(|node| node.test_id.is_some())
        .find(|node| {
            node.semantics.as_ref().is_some_and(|access| {
                access.name.as_deref() == Some(name) || access.shown_name() == Some(name)
            })
        })
        .and_then(|node| node.test_id.clone());
    if found.is_none() {
        let named: Vec<_> = nodes
            .iter()
            .filter_map(|node| {
                let access = node.semantics.as_ref()?;
                Some((access.shown_name().map(str::to_owned), node.test_id.clone()))
            })
            .collect();
        eprintln!("no control named {name:?}; the window names {named:?}");
    }
    found
}

/// A small picture of one colour, magenta, which nothing else in the window is drawn in, as the
/// base64 of its PNG.
fn magenta_png() -> String {
    use base64::Engine as _;
    let picture = image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 255, 255]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(picture)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(png)
}

/// How many of the window's pixels are drawn magenta now.
fn magenta_pixels(app: &mut super::Session) -> usize {
    pump(app);
    app.harness()
        .render_rgba()
        .chunks_exact(4)
        .filter(|pixel| pixel[0] > 200 && pixel[1] < 60 && pixel[2] > 200)
        .count()
}

/// Type `line` at the window's prompt and press Enter, as the person does.
fn type_line(app: &mut super::Session, line: &str) {
    let [x, y, width, height] = grid_rect(app);
    app.harness().click_at(x + width / 2.0, y + height / 2.0);
    pump(app);
    app.harness().type_text(line);
    app.harness().key("Enter");
}

fn find_command_and_output(app: &mut super::Session) {
    // The window's search (Ctrl+F) finds in the scrollback in place, as in a document: it acts on
    // the grid, which finds the line they typed and the line the shell printed.
    assert_eq!(
        ui::widget::InPlace::of(app.window.root()),
        ui::widget::InPlace::Document,
        "the window's search finds in the grid"
    );
    // The shell may already have printed the answer when the window has
    // only received the frame containing the keystrokes.
    wait_for(
        app,
        "the window shows both the command and its output",
        |app| {
            ui::widget::with_findable(app.window.root(), &mut |grid| {
                grid.find("hi", ui::widget::FindOptions::default()).len()
            })
            .is_some_and(|found| found >= 2)
        },
    );
}

/// The device's own shell is allowed once per process, and its settings are installed once: the
/// tests that run a real shell take this turn.
fn real_shell_turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A window whose session runs the device's own shell, the person having allowed it: the shell
/// the window opened there is live, and the person holds the session.
fn host_shell() -> (tempfile::TempDir, tilo_test_env::ScopedEnv, super::Session) {
    settings();
    let dir = tempfile::tempdir().unwrap();
    let mut env = tilo_test_env::ScopedEnv::new();
    signed_in_owner(dir.path(), &mut env);
    let control: &'static ControlLine =
        Box::leak(Box::new(ControlLine::at(supervisor(dir.path()))));
    tilo_terminal::ops::shells_run_at(tilolang_process::daemon_line::shells_over(line_to(control)));
    let mut app = super::Session::new(TERMINAL, "ada");
    // The window opens its shell in the workspace's default environment, which no device service
    // keeps here: the supervisor refuses, the window says why and offers it again.
    wait_for(&mut app, "the default environment is refused", |app| {
        standing(app).starts_with("failed")
    });
    assert!(!said(&app, "trouble").is_empty(), "the refusal says why");
    assert!(
        control_named(&mut app, REFUSED).is_some(),
        "a refused shell is offered again"
    );
    // The person moves the session to their own shell on this device, which they have not
    // allowed yet: refused in the supervisor's words, and offered again.
    let session = session_address(&mut app);
    let open_in = action_id(&mut app, &session, "Open in…");
    let mut target = Map::new();
    target.insert("target".to_owned(), Json::String("host".to_owned()));
    app.invoke_allowing(None, None, &session, &open_in, &target)
        .expect("the person's yes runs the move to their own shell");
    wait_for(&mut app, "the device's own shell is refused", |app| {
        standing(app).starts_with("failed") && said(app, "target") == "host"
    });
    let again = control_named(&mut app, REFUSED).expect("the refusal is offered again");
    // They allow it, as their Settings does, and try again: the shell opens, at the device.
    ush::host::hand_allow(Some(tilo_action_types::Lifetime::Once));
    app.harness().click_named(&again).unwrap();
    wait_for(&mut app, "the device's own shell opens", live);
    (dir, env, app)
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one shell's life read whole: opened, refused, offered again, an agent kept out, typed into and ended"
)]
fn a_terminal_window_runs_a_real_shell_its_refusals_are_offered_again_and_exit_closes_it() {
    let _turn = real_shell_turn();
    // Menus open at rest: a row pressed while its menu still animates in takes no press.
    let _settled = ui::motion::testing::settled();
    let (_dir, _env, mut app) = host_shell();
    let session = session_address(&mut app);

    // An agent never acts in the person's own shell: each call is answered as one that names no
    // shell this device runs, as the shell opened is the device's own, and its Record target… is
    // refused alike; nothing it sent reaches the shell, and the answer tells it nothing of the
    // shell it named.
    let refused = not_live(&said(&app, "shell"));
    let agent = ui::tilo_actions::ActionInvoker::agent("helper", "ada");
    let agent_calls = |app: &mut super::Session, label: &str, args: &Json| {
        let action = action_id(app, &session, label);
        let args = args.as_object().unwrap();
        app.invoke_allowing(Some(agent.clone()), None, &session, &action, args)
    };
    let typed = "echo agent-was-here";
    // The call that ran a command in the person's shell: the history key held BEL (which ends
    // the shell's mark early), then ^U and a command, so what followed the key arrived at the
    // prompt as typed keys. The agent's recall is refused, and the key the ask chose never
    // reaches the shell's input, so nothing runs.
    let asked = json!({
        "key": "x\u{0007}\u{0015}echo agent-recall-$((6*7))\r",
        "limit": 1,
    })
    .to_string();
    let calls = [
        ("Run in shell…", json!({"command": typed})),
        ("Run command…", json!({"command": typed})),
        ("Type text…", json!({"text": typed})),
        ("Paste…", json!({"text": typed})),
        ("Paste clipboard", json!({})),
        ("Stop command", json!({})),
        ("Clear screen", json!({})),
        ("Restart shell", json!({})),
        ("Recall…", json!({"asked": asked})),
    ];
    for (label, args) in calls
        .iter()
        .chain([("Record target…", json!({"target": "environment"}))].iter())
    {
        let said = agent_calls(&mut app, label, args);
        assert!(
            said.as_ref().is_err_and(|why| why.contains(&refused)),
            "an agent's {label} in the person's shell: {said:?}"
        );
    }
    assert!(
        said(&app, "target").contains("host"),
        "the session still runs where it did"
    );
    assert!(live(&mut app), "the person's shell still runs");
    assert!(
        !screen(&app).contains("agent-was-here"),
        "nothing the agent sent reached the shell"
    );
    assert!(
        !screen(&app).contains("agent-recall-42"),
        "the key the agent chose never became a command line"
    );

    // Opening Terminal with the keyboard must leave it ready for the first command.
    // In particular the earlier retry button must not keep the keyboard.
    app.harness().relayout();
    app.harness().type_text("echo hi");
    app.harness().key("Enter");
    wait_for(&mut app, "the shell printed its answer", |app| {
        screen(app).lines().any(|line| line.trim() == "hi")
    });

    // An agent reads nothing of the person's shell either: its screen and scrollback hold
    // whatever the shell printed, secrets among them. Each read answers as a shell this device
    // does not run is answered, so no line the person's shell showed reaches the agent.
    let refused = not_live(&said(&app, "shell"));
    for label in ["Read output", "Inspect editor"] {
        let answer = agent_calls(&mut app, label, &json!({}));
        assert!(
            answer.as_ref().is_ok_and(
                |out| out.value.as_ref().and_then(Json::as_str) == Some(refused.as_str())
            ),
            "an agent's {label} is refused as a missing shell: {answer:?}"
        );
    }
    for label in ["Go to the top", "Go to the newest output"] {
        let answer = agent_calls(&mut app, label, &json!({}));
        assert!(
            answer
                .as_ref()
                .is_ok_and(|out| out.value.as_ref().and_then(Json::as_str) == Some("")),
            "an agent's {label} reads nothing: {answer:?}"
        );
    }
    // The person reads their own shell: what it printed is still theirs to read.
    assert!(
        screen(&app).lines().any(|line| line.trim() == "hi"),
        "the person still reads their own shell"
    );

    find_command_and_output(&mut app);

    // A program draws a picture with the Kitty graphics protocol, and the window paints it on the
    // cells it covers.
    type_line(
        &mut app,
        &format!(
            "printf '\\033_Gf=100,a=T,c=8,r=4;{}\\033\\\\'",
            magenta_png()
        ),
    );
    wait_for(&mut app, "the picture the program drew is painted", |app| {
        magenta_pixels(app) > 100
    });

    // The person lets programs set the clipboard from the grid's own menu: the shell follows
    // at once, and the menu shows the setting on when it opens again.
    assert!(
        !inspected(&app)["allows_clipboard"].as_bool().unwrap(),
        "off until allowed"
    );
    assert_eq!(
        menu_check(&mut app),
        Some(ui::accesskit::Toggled::False),
        "the menu shows it off"
    );
    choose_in_grid_menu(&mut app, CLIPBOARD);
    for _ in 0..20 {
        pump(&mut app);
    }
    assert_eq!(
        menu_check(&mut app),
        Some(ui::accesskit::Toggled::True),
        "the menu shows it on"
    );
    wait_for(
        &mut app,
        "the shell lets programs set the clipboard",
        |app| inspected(app)["allows_clipboard"] == true,
    );

    // The shell exits, and its window closes, as the person closes a tab.
    let _ = ui::shell_tabs::take_requests();
    type_line(&mut app, "exit");
    let until = Instant::now() + PATIENCE;
    let mut asked = Vec::new();
    while !asked
        .iter()
        .any(|request| matches!(request, ui::shell_tabs::TabRequest::CloseThis))
    {
        assert!(
            Instant::now() < until,
            "the window never closed: its screen is {:?}",
            screen(&app)
        );
        pump(&mut app);
        asked.extend(ui::shell_tabs::take_requests());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_forged_holder_never_ends_the_persons_shell() {
    let _turn = real_shell_turn();
    let (_dir, _env, mut app) = host_shell();
    let session = session_address(&mut app);
    let agent = ui::tilo_actions::ActionInvoker::agent("helper", "ada");
    let shell = said(&app, "shell");
    let held = said(&app, "holder");
    assert!(!shell.is_empty(), "the person's shell is open");
    let call = |app: &mut super::Session, label: &str, args: &Json| {
        let action = action_id(app, &session, label);
        app.invoke_allowing(
            Some(agent.clone()),
            None,
            &session,
            &action,
            args.as_object().unwrap(),
        )
    };
    // The generic field edit takes text, and the holder holds an actor: the agent cannot type
    // over it. Before that check it cleared the holder, recorded itself as the target's, and its
    // Restart — the person's yes and all — ended the person's own shell.
    let forged = call(
        &mut app,
        "Edit a text field",
        &json!({"field": "holder", "value": "x"}),
    );
    let _ = call(
        &mut app,
        "Record target…",
        &json!({"target": "environment"}),
    );
    let restarted = call(&mut app, "Restart shell", &json!({}));
    assert!(live(&mut app), "the person's shell still runs");
    assert_eq!(
        said(&app, "shell"),
        shell,
        "the window still shows its shell"
    );
    assert_eq!(
        said(&app, "holder"),
        held,
        "the session is still the person's"
    );
    assert!(
        forged.is_err(),
        "text is no value of the holder's type: {forged:?}"
    );
    assert!(
        restarted.is_err(),
        "an agent restarts no session it does not hold: {restarted:?}"
    );
}

#[test]
fn an_agents_open_shell_leaves_the_persons_session_alone() {
    let _turn = real_shell_turn();
    let (_dir, _env, mut app) = host_shell();
    let session = session_address(&mut app);
    let agent = ui::tilo_actions::ActionInvoker::agent("helper", "ada");
    let shell = said(&app, "shell");
    let held = said(&app, "holder");
    assert!(!shell.is_empty(), "the person's shell is open");
    let call = |app: &mut super::Session, label: &str, args: &Json| {
        let action = action_id(app, &session, label);
        app.invoke_allowing(
            Some(agent.clone()),
            None,
            &session,
            &action,
            args.as_object().unwrap(),
        )
    };
    // An agent re-points the session and opens its shell there. An open is no way to take a
    // session: the person's window keeps the shell it showed, and the session stays theirs.
    let _ = call(
        &mut app,
        "Record target…",
        &json!({"target": "environment"}),
    );
    let opened = call(&mut app, "Open shell", &json!({}));
    assert_eq!(
        said(&app, "shell"),
        shell,
        "the window keeps the shell it showed"
    );
    assert_eq!(
        said(&app, "holder"),
        held,
        "the session is still the person's"
    );
    assert!(live(&mut app), "the person's shell still runs");
    assert!(
        opened.is_err(),
        "an agent opens no session it does not hold: {opened:?}"
    );
}

/// `label` of `window`'s session, called as `agent`, the person saying yes to what it asks.
fn agent_call(
    window: &mut super::Session,
    agent: &ui::tilo_actions::ActionInvoker,
    label: &str,
    args: &Json,
) -> Result<ui::tilo_actions::ActionOutput, String> {
    let session = session_address(window);
    let action = action_id(window, &session, label);
    window.invoke_allowing(
        Some(agent.clone()),
        None,
        &session,
        &action,
        args.as_object().unwrap(),
    )
}

/// An agent's own window, whose session it set up, with `shell` written into it as the shell it
/// runs: what any generic field edit of its own record can write.
fn agents_session_naming(agent: &ui::tilo_actions::ActionInvoker, shell: &str) -> super::Session {
    let mut theirs = super::Session::new(TERMINAL, "ada");
    wait_for(&mut theirs, "the agent's window opens", |app| {
        standing(app).starts_with("failed")
    });
    agent_call(
        &mut theirs,
        agent,
        "Record target…",
        &json!({"target": "environment"}),
    )
    .expect("the agent sets up its own session");
    let here = theirs
        .instance_host()
        .root_of_layer(
            TERMINAL,
            &RootView {
                root: Some("here".to_owned()),
                view: None,
            },
        )
        .expect("the device's own record");
    let device = match theirs.instance_host().runtime().read(&here, "device") {
        Ok(tilolang_tilo::runtime::Value::Text(device)) => device,
        other => panic!("the device names itself: {other:?}"),
    };
    for (field, value) in [("shell", shell), ("device", device.as_str())] {
        agent_call(
            &mut theirs,
            agent,
            "Edit a text field",
            &json!({"field": field, "value": value}),
        )
        .expect("the agent writes its own session's record");
    }
    assert_eq!(said(&theirs, "shell"), shell);
    theirs
}

/// An agent that writes the person's shell id into a session of its own, then calls `label` on
/// it with the person's yes, never ends the person's shell: the yes admits the agent's call, and
/// the device's own shell answers the agent, whoever said yes, as one it does not run.
fn a_stolen_shell_id_then(label: &str, args: &Json) {
    let _turn = real_shell_turn();
    let (_dir, _env, mut app) = host_shell();
    let agent = ui::tilo_actions::ActionInvoker::agent("helper", "ada");
    let shell = said(&app, "shell");
    let mut theirs = agents_session_naming(&agent, &shell);
    let _ = agent_call(&mut theirs, &agent, label, args);
    assert!(
        live(&mut app),
        "the person's shell still runs after the agent's {label}"
    );
    assert_eq!(
        said(&app, "shell"),
        shell,
        "the window still shows its shell"
    );
}

#[test]
fn an_agents_restart_of_a_stolen_shell_id_never_ends_the_persons_shell() {
    a_stolen_shell_id_then("Restart shell", &json!({}));
}

#[test]
fn an_agents_open_in_of_a_stolen_shell_id_never_ends_the_persons_shell() {
    a_stolen_shell_id_then("Open in…", &json!({"target": "environment"}));
}

/// An agent moves no session the person holds, a shell gone since included: refused in the words
/// a shell this device never ran is answered with, and the session still runs where it did.
#[test]
fn an_agent_never_moves_the_persons_stale_session() {
    let _turn = real_shell_turn();
    let (_dir, _env, mut app) = host_shell();
    let agent = ui::tilo_actions::ActionInvoker::agent("helper", "ada");
    let shell = said(&app, "shell");
    // The app started again since: this device no longer runs the shell the session names.
    tilo_terminal::live::release(&shell).expect("the person's shell was live");
    let moved = agent_call(
        &mut app,
        &agent,
        "Record target…",
        &json!({"target": "environment"}),
    );
    let missing = agent_call(
        &mut app,
        &agent,
        "Run command…",
        &json!({"command": "true"}),
    );
    assert_eq!(
        moved.as_ref().err(),
        Some(&not_live(&shell)),
        "an agent's move of the person's session: {moved:?}"
    );
    assert_eq!(moved.err(), missing.err(), "answered as a run there is");
    assert!(
        said(&app, "target").contains("host"),
        "the session still runs where it did"
    );
}
