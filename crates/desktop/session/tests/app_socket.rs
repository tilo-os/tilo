//! An app process reads, watches and invokes what the session's services publish, over the one wire
//! it already speaks to the session: the socket the launcher names the app on, for the sound
//! service's `sound` resource and the crash records Settings lists.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              lives until the app it serves is done"
)]

use crate::common::audio::Card;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use media::audio::{AudioDevice, AudioGraph};
use runtime_collab::CollabClient;
use runtime_collab::wire::Receipt;
use serde_json::{Map, Value, json};
use tilo_audio_service::sound::{Graph, SoundService};
use tilo_compositor::OutputConfig;
use tilo_crash_reports::CrashReports;
use tilo_crash_reports::reports::{self as wire, CrashKind, CrashReport, CrashReportText};
use tilo_service::LoopWake;
use tilo_session::daemon_fixture::TestDaemon;
use tilo_session::{AppSocket, Options, Service, Session};

use crate::common::held::WORKSPACE;
use crate::common::played_app::Played;

/// The app the tests play, as the launcher names it.
const APP: &str = "so.tilo.settings";

/// The workspace the app is started in.
fn workspace() -> uuid::Uuid {
    uuid::Uuid::parse_str(WORKSPACE).expect("a workspace id")
}

/// The session the app talks to, and the app this test plays on it: headless, hosting the services
/// `services` makes for its loop, and the app wire on `socket` of its own. The device's daemon
/// decides the app's launch, and serves the connection the session attests for it.
struct Room {
    session: Session,
    played: Played,
}

/// [`Room`] hosting the services `services` makes for the session's loop.
fn started(
    root: &std::path::Path,
    socket: &std::path::Path,
    services: impl FnOnce(&LoopWake) -> Vec<Box<dyn Service>>,
) -> Room {
    let wake = LoopWake::default();
    let services = services(&wake);
    let daemon = TestDaemon::deciding();
    let launches = Arc::new(tilo_session::Launches::default());
    let played = Played::new(root, Arc::clone(&launches), socket);
    let session = crate::common::headless_on(
        &[OutputConfig::new("HEADLESS-1", 1280, 720)],
        played.starting(Options {
            services,
            collab: false,
            wake,
            shell_link: Some(daemon.shell_link()),
            shell_daemon: Some(Box::new(daemon)),
            app_socket: AppSocket::At(socket.to_path_buf()),
            ..Options::default()
        }),
    );
    Room { session, played }
}

/// The session the app talks to: hosting the sound service, over a card in memory.
fn started_with_sound(root: &std::path::Path, socket: &std::path::Path) -> Room {
    started(root, socket, |wake| {
        let card: Arc<dyn Graph> = Arc::new(Card::new(AudioGraph {
            sinks: vec![AudioDevice {
                id: 40,
                serial: 40,
                name: "node-40".into(),
                description: "Speakers".into(),
                is_default: true,
                volume: Some(0.4),
                muted: Some(false),
                channels: 2,
                codec: None,
                form_factor: None,
            }],
            ..AudioGraph::default()
        }));
        let sound = SoundService::new(card, Some(wake.handle())).expect("a sound service");
        vec![Box::new(sound)]
    })
}

/// The app's end of the connection the session admitted, on the wire `stream` ; called inside the
/// runtime the app's side of the wire runs on.
fn client(stream: UnixStream) -> CollabClient {
    stream
        .set_nonblocking(true)
        .expect("the connection is ready for the runtime");
    let stream = tokio::net::UnixStream::from_std(stream).expect("a runtime stream");
    let (reader, writer) = stream.into_split();
    let (client, carrying) = CollabClient::over(reader, writer);
    tokio::spawn(carrying);
    client
}

/// The runtime the app's side of the wire runs on.
fn app_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime for the app")
}

/// Start the app in the workspace and take the connection the session admits for it, as the
/// launcher hands the app its wire.
fn connect(stage: &mut Room) -> UnixStream {
    let Room { session, played } = stage;
    played.start(session, APP, WORKSPACE);
    played
        .open(APP, workspace())
        .expect("the app the session launched connects")
        .0
}

/// What the app saw, in the order it saw it.
struct Seen {
    snapshot: Option<String>,
    watched: Option<String>,
    receipt: Receipt,
    changed: String,
}

/// What the app reads, watches and invokes of the session's sound, on the connection the session
/// admitted for its launch.
fn app(stream: UnixStream, seen: &std::sync::mpsc::Sender<Seen>) {
    let runtime = app_runtime();
    runtime.block_on(async {
        let client = client(stream);
        let services = client.services();

        let snapshot = services
            .snapshot("sound")
            .await
            .expect("the session reads its sound")
            .reading;
        let readings = services
            .watch("sound")
            .await
            .expect("the session watches it");
        let watched = readings
            .read()
            .await
            .expect("the reading the watch begins at")
            .reading;
        let mut arguments = Map::new();
        arguments.insert("level".into(), json!(0.7));
        let receipt = services
            .invoke("sound", "set-volume", &arguments)
            .await
            .expect("the session invokes the action");
        // The reading moves when the action is taken and again when the device has landed it: the
        // app reads until the card is at 70%.
        let mut changed = None;
        for _ in 0..500 {
            let reading = readings
                .read()
                .await
                .expect("the readings the change lands in")
                .reading;
            let volume = reading
                .as_deref()
                .map(|reading| reading_of(reading)["volume"].clone());
            if volume == Some(json!(0.7_f32)) {
                changed = reading;
                break;
            }
        }
        let _ = seen.send(Seen {
            snapshot,
            watched,
            receipt,
            changed: changed.expect("the volume change reaches the app"),
        });
    });
}

/// The session's pass until the app is done, as the session runs its loop.
fn until_the_app_is_done<T>(session: &mut Session, seen: &std::sync::mpsc::Receiver<T>) -> T {
    crate::common::wait_for(session, "the app to finish its calls", |session| {
        session.settle_services();
        session.step(std::time::Duration::from_millis(1)).unwrap();
        seen.try_recv().ok()
    })
}

fn reading_of(reading: &str) -> Value {
    serde_json::from_str(reading).expect("a reading is JSON")
}

#[test]
fn an_app_reads_watches_and_invokes_the_sound_the_session_publishes() {
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let mut stage = started_with_sound(root.path(), &socket);
    let wire = connect(&mut stage);

    let (seen, received) = std::sync::mpsc::channel();
    let app = std::thread::spawn(move || app(wire, &seen));
    let seen = until_the_app_is_done(&mut stage.session, &received);
    app.join().expect("the app's thread");

    let snapshot = reading_of(seen.snapshot.as_deref().expect("a reading"));
    assert_eq!(snapshot["output"], json!(40), "the card the session hosts");
    assert_eq!(snapshot["volume"], json!(0.4_f32), "as the card stands");
    assert_eq!(
        reading_of(seen.watched.as_deref().expect("the watch's first reading")),
        snapshot,
        "a watch begins where the resource stands"
    );
    assert!(
        matches!(seen.receipt, Receipt::Accepted),
        "the action is taken on the device: {:?}",
        seen.receipt
    );
    let changed = reading_of(&seen.changed);
    assert_eq!(
        changed["volume"],
        json!(0.7_f32),
        "the change reaches the app"
    );
    let published = stage
        .session
        .read("sound")
        .expect("the session publishes sound");
    assert_eq!(
        published["volume"],
        json!(0.7_f32),
        "and it is the device's change, not the wire's"
    );
}

#[test]
fn an_app_reads_what_the_session_does_not_publish_as_nothing() {
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let mut stage = started_with_sound(root.path(), &socket);
    let wire = connect(&mut stage);

    let (seen, received) = std::sync::mpsc::channel();
    let app = std::thread::spawn(move || {
        app_runtime().block_on(async {
            let client = client(wire);
            let snapshot = client
                .services()
                .snapshot("nowhere")
                .await
                .expect("the session answers a read of what it does not publish");
            let _ = seen.send(Seen {
                snapshot: snapshot.reading.is_none().then(String::new),
                watched: None,
                receipt: Receipt::Accepted,
                changed: String::new(),
            });
        });
    });
    let seen = until_the_app_is_done(&mut stage.session, &received);
    app.join().expect("the app's thread");

    assert_eq!(
        seen.snapshot.as_deref(),
        Some(""),
        "a resource the session does not publish reads as nothing"
    );
}

#[test]
fn an_app_that_invokes_what_the_session_cannot_do_is_told_why() {
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let mut stage = started_with_sound(root.path(), &socket);
    let wire = connect(&mut stage);

    let (seen, received) = std::sync::mpsc::channel();
    let app = std::thread::spawn(move || {
        app_runtime().block_on(async {
            let client = client(wire);
            let mut arguments = Map::new();
            arguments.insert("level".into(), json!("loud"));
            let receipt = client
                .services()
                .invoke("sound", "set-volume", &arguments)
                .await
                .expect("the session answers the invocation");
            let _ = seen.send(Seen {
                snapshot: None,
                watched: None,
                receipt,
                changed: String::new(),
            });
        });
    });
    let seen = until_the_app_is_done(&mut stage.session, &received);
    app.join().expect("the app's thread");

    match seen.receipt {
        Receipt::Refused { code, message } => {
            assert!(!code.is_empty(), "a refusal names what it refused with");
            assert!(!message.is_empty(), "and says why: {code}");
        }
        other => panic!("a volume of \"loud\" is refused: {other:?}"),
    }
}

/// An app of the person's cannot remove one of their apps: the session's apps action is the
/// person's own press, and a program's call of it is refused in the words they read.
#[test]
fn an_app_cannot_uninstall_an_app_from_its_persons_list() {
    let root = crate::common::private_home();
    let mut stage = started_with_sound(root.path(), &root.path().join("collab.sock"));
    let wire = connect(&mut stage);

    let (seen, received) = std::sync::mpsc::channel();
    let app = std::thread::spawn(move || {
        app_runtime().block_on(async {
            let client = client(wire);
            let arguments = json!({ "app": "so.tilo.tasks" });
            let receipt = client
                .services()
                .invoke("session:apps", "uninstall", arguments.as_object().unwrap())
                .await
                .expect("the session answers the invocation");
            let _ = seen.send(receipt);
        });
    });
    let receipt = until_the_app_is_done(&mut stage.session, &received);
    app.join().expect("the app's thread");

    assert!(
        matches!(&receipt, Receipt::Refused { .. }),
        "a program does not remove the person's app: {receipt:?}"
    );
}

/// The record of a desktop that stopped responding, as the crash log writes it.
const FREEZE: &str = "2026-10-24-225201-412-freeze.log";
const FREEZE_STACK: &str = "Mutex::lock_contended";
const FREEZE_RECORD: &str = "tilo session freeze\n===================\n\
    version:   0.1.0\nbuild-id:  9f2c41d07be3a65e\nthread:    412\n\n\
    thread 415 stack marker: Mutex::lock_contended\n";

/// A private crash directory holding one record.
fn crash_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a directory to keep the records in");
    tilo_files::native::private::directory(dir.path()).expect("a private crash directory");
    tilo_crash_reports::write_report(dir.path(), FREEZE, FREEZE_RECORD)
        .expect("the record is written");
    dir
}

/// Settings lists the records the session publishes and reads one, over the session's own broker:
/// what each is without its stack, and the stack of the record it names.
#[test]
fn the_settings_app_lists_and_reads_a_crash_report_the_session_publishes() {
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let records = crash_dir();
    let dir = records.path().to_path_buf();
    let mut hosting = started(root.path(), &socket, move |_| {
        vec![Box::new(CrashReports::in_dir(&dir))]
    });
    let wire = connect(&mut hosting);

    let (seen, received) = std::sync::mpsc::channel();
    let app = std::thread::spawn(move || {
        let (listed, read) = app_runtime().block_on(async {
            let client = client(wire);
            let services = client.services();
            let listed = services
                .snapshot(wire::RESOURCE)
                .await
                .expect("the session answers a read of the records")
                .reading
                .expect("the session publishes the records");
            let document: serde_json::Value =
                serde_json::from_str(&listed).expect("the reading is a document");
            let record: Vec<CrashReport> =
                serde_json::from_value(document["reports"].clone()).expect("the list is records");
            let read = services
                .snapshot(&wire::report(&record[0].id))
                .await
                .expect("the session answers a read of one record")
                .reading
                .expect("the session publishes each record");
            (listed, read)
        });
        let _ = seen.send((listed, read));
    });
    let (listed, read) = until_the_app_is_done(&mut hosting.session, &received);
    app.join().expect("the app's thread");

    let document: serde_json::Value =
        serde_json::from_str(&listed).expect("the reading is a document");
    let listed: Vec<CrashReport> =
        serde_json::from_value(document["reports"].clone()).expect("the list is records");
    assert_eq!(listed.len(), 1, "{listed:#?}");
    assert_eq!(listed[0].id, FREEZE);
    assert_eq!(listed[0].kind, CrashKind::Froze);
    assert_eq!(
        listed[0].build.as_deref(),
        Some("9f2c41d07be3a65e"),
        "the list names the build that wrote the record"
    );

    let text: CrashReportText = serde_json::from_str(&read).expect("a record reads as its text");
    assert_eq!(text.report, listed[0]);
    assert!(
        text.text.contains(FREEZE_STACK),
        "every thread's stack, on the read of the record it names: {}",
        text.text
    );
    let published = hosting
        .session
        .read(wire::RESOURCE)
        .expect("the session publishes the records");
    assert_eq!(
        serde_json::from_value::<Vec<CrashReport>>(published["reports"].clone())
            .expect("the list is records"),
        listed,
        "and the app read what the session's service publishes"
    );
}
