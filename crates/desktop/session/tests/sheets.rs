//! The wireless display sheet: Super+P puts it up over the desktop with the layouts the attached
//! displays allow and the receivers the projector service found, and moves a highlight through the
//! layouts while it is up; a receiver that asks for a PIN is chosen first, the PIN is typed into
//! its field, and Enter streams to it through the projector. The sheet shows the stream while it
//! runs, and the receiver's own button stops it.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::collections::BTreeSet;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tilo_compositor::{InputEvent, OutputConfig, Screenshot};
use tilo_projector::control::{self, ConnectStage, ProjectorEvent, ProjectorRequest};
use tilo_projector::{ProjectionDevice, ProjectionMode, ProjectionProtocol};
use tilo_session::{Options, Session};

const WIDTH: i32 = 1000;
const HEIGHT: i32 = 700;

/// What a key sends, evdev codes.
const KEY_ESCAPE: u32 = 1;
const KEY_1: u32 = 2;
const KEY_2: u32 = 3;
const KEY_4: u32 = 5;
const KEY_8: u32 = 9;
const KEY_P: u32 = 25;
const KEY_ENTER: u32 = 28;
const KEY_UP: u32 = 103;
const KEY_LEFT_META: u32 = 125;

/// A session on `outputs` , its wireless display sheet speaking to the projector on `projector`
/// (`None`: the service's own socket).
fn session(outputs: &[OutputConfig], projector: Option<PathBuf>) -> Session {
    let mut session = crate::common::headless_on(
        outputs,
        Options {
            collab: false,
            projector,
            ..Options::default()
        },
    );
    session.step(Duration::from_millis(1)).expect("step");
    session
}

/// Two displays side by side.
fn docked() -> Vec<OutputConfig> {
    vec![OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT), {
        let mut right = OutputConfig::new("HEADLESS-2", WIDTH, HEIGHT);
        right.position = Some((WIDTH, 0));
        right
    }]
}

/// Press or release `keycode` and let the session carry it out.
fn key(session: &mut Session, keycode: u32, pressed: bool) {
    session
        .compositor()
        .input(InputEvent::Key { keycode, pressed })
        .expect("the key");
    session.step(Duration::from_millis(1)).expect("step");
}

fn tap(session: &mut Session, keycode: u32) {
    key(session, keycode, true);
    key(session, keycode, false);
}

/// Press `keys` together, then let go of them in reverse.
fn chord(session: &mut Session, keys: &[u32]) {
    for keycode in keys {
        key(session, *keycode, true);
    }
    for keycode in keys.iter().rev() {
        key(session, *keycode, false);
    }
}

/// Step the session until `done` holds.
/// Counting steps would not do: the projector answers on its own socket and thread, and a busy
/// machine can take many steps' worth of time to get to it.
#[track_caller]
fn until(session: &mut Session, mut done: impl FnMut(&mut Session) -> bool) {
    let at = std::panic::Location::caller();
    crate::common::wait_for(session, format!("the condition at {at}"), |session| {
        done(session).then_some(())
    });
}

/// The sheet as the session publishes it: whether it is up and what it shows.
fn shown(session: &Session) -> Value {
    session
        .read("desktop:display-sheet")
        .expect("the session publishes the display sheet")
}

fn up(session: &Session) -> bool {
    shown(session)["open"] == true
}

/// Whether the shell draws the sheet: its layouts are on screen.
fn drawn(session: &Session) -> bool {
    !session.shell_controls("Extend").is_empty()
}

/// Whether the shell draws the PIN field: until it does, the sheet's number keys choose layouts,
/// as what the person sees says.
fn pin_field_drawn(session: &Session) -> bool {
    session
        .accessible_labels()
        .iter()
        .any(|label| label.contains("PIN or receiver password"))
}

/// The layouts the sheet offers, by name, and the one `field` marks.
fn layouts(session: &Session, field: &str) -> (Vec<String>, Option<String>) {
    let sheet = shown(session);
    let rows = sheet["layouts"].as_array().cloned().unwrap_or_default();
    let named = |row: &Value| row["key"].as_str().unwrap_or_default().to_owned();
    (
        rows.iter().map(named).collect(),
        rows.iter().find(|row| row[field] == true).map(named),
    )
}

/// The first receiver the sheet lists.
fn receiver(session: &Session) -> Value {
    shown(session)["receivers"][0].clone()
}

/// Make the choice `action` on the sheet, as a press of it in the shell does.
fn choose(session: &mut Session, action: &str, arguments: &Value) {
    let Value::Object(arguments) = arguments else {
        panic!("arguments by name");
    };
    session
        .invoke("desktop:display-sheet", action, arguments)
        .unwrap_or_else(|error| panic!("the sheet takes {action}: {error}"));
}

/// A stand-in for the projector service on a real socket: it answers the one connection the session
/// holds with a receiver, and records what crossed.
struct Broker {
    socket: PathBuf,
    log: Arc<Mutex<Vec<String>>>,
    _runtime: tempfile::TempDir,
}

impl Broker {
    /// A broker that finds `receiver` , streams it once it is asked to, and stops when it is told
    /// to.
    fn answering(receiver: ProjectionDevice) -> Self {
        let runtime = tempfile::tempdir().expect("runtime dir");
        let socket = runtime.path().join("control.sock");
        let listener = UnixListener::bind(&socket).expect("broker socket");
        let log = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&log);
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let id = receiver.id.clone();
            while let Ok(Some(request)) = control::read_request(&mut stream) {
                let answer = match request {
                    ProjectorRequest::Discover { .. } => {
                        recorded_push(&recorded, "discover");
                        ProjectorEvent::Devices(vec![receiver.clone()])
                    }
                    ProjectorRequest::Connect { credential, .. } => {
                        let pin = credential.map_or_else(String::new, |c| c.expose().to_owned());
                        recorded_push(&recorded, &format!("connect:{pin}"));
                        let starting = ProjectorEvent::Connecting {
                            device_id: id.clone(),
                            stage: ConnectStage::Starting,
                        };
                        if control::write_event(&mut stream, &starting).is_err() {
                            return;
                        }
                        ProjectorEvent::Connected {
                            device_id: id.clone(),
                        }
                    }
                    ProjectorRequest::Disconnect => {
                        recorded_push(&recorded, "stop");
                        ProjectorEvent::Idle
                    }
                };
                if control::write_event(&mut stream, &answer).is_err() {
                    return;
                }
            }
        });
        Self {
            socket,
            log,
            _runtime: runtime,
        }
    }

    /// What the session asked of the broker since it started, oldest first.
    fn log(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

fn recorded_push(log: &Arc<Mutex<Vec<String>>>, what: &str) {
    log.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(what.to_owned());
}

/// A living room television that asks for its PIN.
fn television() -> ProjectionDevice {
    ProjectionDevice {
        id: "AirPlay:living-room".to_owned(),
        name: "Living room".to_owned(),
        protocol: ProjectionProtocol::AirPlay,
        detail: "Living room".to_owned(),
        modes: ProjectionMode::ALL.to_vec(),
        addresses: vec!["192.0.2.10".to_owned()],
        port: 7000,
    }
}

#[test]
fn super_p_opens_the_wireless_display_sheet() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session(&docked(), None);
    assert!(!up(&session), "nothing is showing yet");

    chord(&mut session, &[KEY_LEFT_META, KEY_P]);
    until(&mut session, |session| up(session) && drawn(session));

    // Two displays can be arranged every way the sheet offers, and the one they show now is marked.
    let (offered, current) = layouts(&session, "current");
    assert_eq!(
        offered,
        ["extend", "mirror", "builtin-only", "external-only"],
        "every layout, in the order 1 to 4 choose them"
    );
    assert!(
        shown(&session)["layouts"]
            .as_array()
            .expect("layouts")
            .iter()
            .all(|row| row["enabled"] == true)
    );
    assert_eq!(
        current.as_deref(),
        Some("extend"),
        "the desktop is extended across both displays"
    );

    // Super+P again moves the highlight to the next layout rather than opening anything, and Up
    // moves it back.
    chord(&mut session, &[KEY_LEFT_META, KEY_P]);
    until(&mut session, |session| {
        layouts(session, "highlighted").1.as_deref() == Some("mirror")
    });
    tap(&mut session, KEY_UP);
    until(&mut session, |session| {
        layouts(session, "highlighted").1.as_deref() == Some("extend")
    });
    assert!(up(&session), "the sheet stays up while the highlight moves");

    tap(&mut session, KEY_ESCAPE);
    until(&mut session, |session| !up(session) && !drawn(session));
}

#[test]
fn a_chosen_receiver_is_asked_for_its_pin_and_projected_to() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let broker = Broker::answering(television());
    let mut session = session(&docked(), Some(broker.socket.clone()));

    chord(&mut session, &[KEY_LEFT_META, KEY_P]);
    until(&mut session, |session| up(session));
    // The sheet looks for receivers each time it opens.
    until(&mut session, |session| {
        !shown(session)["receivers"]
            .as_array()
            .is_none_or(Vec::is_empty)
    });

    let found = receiver(&session);
    assert_eq!(found["name"], "Living room");
    assert!(
        found["line"]
            .as_str()
            .is_some_and(|line| line.contains("AirPlay")),
        "the receiver says how it is reached: {found}"
    );
    // The shell's sheet lists it where the person can see and choose it.
    until(&mut session, |session| {
        session
            .accessible_labels()
            .iter()
            .any(|label| label.contains("Living room"))
    });
    assert_eq!(
        found["asks_pin"], true,
        "an AirPlay receiver asks for its PIN"
    );
    assert_eq!(found["link"], "idle");

    // Its button chooses it: nothing connects until its PIN is typed.
    choose(&mut session, "choose", &json!({ "receiver": found["id"] }));
    until(&mut session, |session| {
        shown(session)["asks_pin"] == true && pin_field_drawn(session)
    });
    assert_eq!(
        receiver(&session)["chosen"],
        true,
        "the receiver is the one to stream"
    );
    assert_eq!(receiver(&session)["link"], "idle");
    assert_eq!(
        broker.log(),
        vec!["discover"],
        "no session starts before the PIN is given"
    );

    // The PIN field holds the keyboard now: what is typed is what the receiver is given, and Enter
    // connects with it.
    for digit in [KEY_4, KEY_8, KEY_2, KEY_1] {
        tap(&mut session, digit);
    }
    tap(&mut session, KEY_ENTER);
    until(&mut session, |session| {
        receiver(session)["link"] == "connected"
    });
    assert_eq!(broker.log(), vec!["discover", "connect:4821"]);
    // The sheet shows the running stream's options beside the receiver.
    let stream = shown(&session)["stream"].clone();
    assert_eq!(stream["resolution"], "Native");
    assert_eq!(
        stream["adaptive"], true,
        "the stream fits the link by itself"
    );
    assert_eq!(stream["fps"], 60);
    assert_eq!(stream["audio"], true, "the sound goes with the picture");

    // The receiver's button stops the stream.
    choose(&mut session, "stop", &json!({}));
    until(&mut session, |session| receiver(session)["link"] == "idle");
    assert_eq!(broker.log(), vec!["discover", "connect:4821", "stop"]);
}

/// What a copy of the whole display shows: what a screenshot, a recording,
/// a share or a remote viewer gets.
#[track_caller]
fn copied(session: &mut Session) -> Screenshot {
    session
        .compositor()
        .read_back_region("HEADLESS-1", (0, 0, WIDTH, HEIGHT))
        .unwrap_or_else(|error| panic!("a copy of HEADLESS-1: {error}"))
}

/// What the person's own display shows.
#[track_caller]
fn displayed(session: &mut Session) -> Screenshot {
    session
        .compositor()
        .screenshot("HEADLESS-1")
        .unwrap_or_else(|error| panic!("a frame of HEADLESS-1: {error}"))
}

/// The colours in `frame` inside `rect` , inset by `margin` pixels.
fn colours_in(frame: &Screenshot, rect: (u32, u32, u32, u32), margin: u32) -> BTreeSet<[u8; 4]> {
    let (x0, y0, x1, y1) = rect;
    ((y0 + margin)..=(y1 - margin))
        .flat_map(|y| ((x0 + margin)..=(x1 - margin)).map(move |x| (x, y)))
        .filter_map(|(x, y)| frame.pixel(x, y))
        .collect()
}

/// The rectangle `(x0, y0, x1, y1)` inside which `after` differs from `before` : what a capture of
/// the same display changed.
#[track_caller]
fn differed(before: &Screenshot, after: &Screenshot) -> (u32, u32, u32, u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..after.height {
        for x in 0..after.width {
            if before.pixel(x, y) != after.pixel(x, y) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    assert!(
        x1 > x0 && y1 > y0,
        "the sheet the PIN is in changed in the copy"
    );
    (x0, y0, x1, y1)
}

/// A capture taken while a receiver's PIN sheet is up never shows what the person typed into it:
/// the sheet is one flat placeholder in the copy, and the display in front of them shows it as it
/// is.
#[test]
fn a_capture_of_the_pin_sheet_withholds_the_pin_and_the_display_shows_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The two captures this test compares are of the same display: the bar's own minute turning
    // over between them is not a change the sheet made.
    let _clock = tilo_test_env::held_wall_clock();
    let broker = Broker::answering(television());
    let mut session = session(&docked(), Some(broker.socket));

    chord(&mut session, &[KEY_LEFT_META, KEY_P]);
    until(&mut session, |session| up(session) && drawn(session));
    until(&mut session, |session| {
        !shown(session)["receivers"]
            .as_array()
            .is_none_or(Vec::is_empty)
    });

    // Nothing secret is on screen yet: the copy is the sheet as it stands.
    let asking = copied(&mut session);
    let chosen = receiver(&session)["id"].clone();
    choose(&mut session, "choose", &json!({ "receiver": chosen }));
    until(&mut session, |session| {
        shown(session)["asks_pin"] == true && pin_field_drawn(session)
    });
    for digit in [KEY_4, KEY_8, KEY_2, KEY_1] {
        tap(&mut session, digit);
    }

    let copy = copied(&mut session);
    let display = displayed(&mut session);
    let (x0, y0, x1, y1) = differed(&asking, &copy);
    assert!(
        x1 - x0 > 100 && y1 - y0 > 100,
        "the sheet's own panel left the copy, not a sliver of it: {:?}",
        (x0, y0, x1, y1)
    );
    // Inside the sheet the copy carries nothing but the one placeholder.
    let withheld = colours_in(&copy, (x0, y0, x1, y1), 8);
    assert_eq!(
        withheld.len(),
        1,
        "one flat placeholder where the sheet was: {withheld:?}"
    );
    // The person's own display still shows the sheet, its label and the field the PIN went into.
    let shown_to_the_person = colours_in(&display, (x0, y0, x1, y1), 8);
    assert!(
        shown_to_the_person.len() > 8,
        "the sheet is on the display with its content: {shown_to_the_person:?}"
    );
    assert!(
        !shown_to_the_person.contains(&withheld.iter().next().copied().unwrap()),
        "and is not the placeholder the copy shows"
    );
    assert!(
        up(&session) && drawn(&session),
        "the sheet is still up for the person"
    );
}
