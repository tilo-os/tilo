//! The capture studio over the session: its actions are the bar's keys,
//! and what it takes is the compositor's own frames. What an app asks for
//! that only the person can name — a window, an area — is chosen here too.

use std::sync::Arc;

use super::shell::{capture, held_clock};
use super::*;

use tilo_portal::{Capture as _, CaptureError, CaptureTarget};
use tilo_session::capture::ScreenCapture;
use tilo_session_core::surface::Scroll;

/// The capture studio's published resource: its actions are the bar's keys.
const STUDIO: &str = tilo_session::captures::resource::RESOURCE;

/// A session with the capture studio over it, keeping what it captures in `pictures` .
fn studio_session(pictures: &std::path::Path) -> Session {
    crate::common::headless(Options {
        pictures: Some(pictures.to_path_buf()),
        ..Options::default()
    })
}

/// Invoke one of the studio's actions with `arguments` , as the key that takes a screenshot does.
#[track_caller]
fn ask_studio(session: &mut Session, action: &str, arguments: &serde_json::Value) {
    let arguments = arguments.as_object().cloned().unwrap_or_default();
    session
        .invoke(STUDIO, action, &arguments)
        .unwrap_or_else(|error| panic!("{STUDIO} {action}: {error:?}"));
}

/// The studio's resource, as the session publishes it behind its API.
fn studio_resource(session: &Session) -> Option<ResourceSpec> {
    fn find(resources: &[ResourceSpec]) -> Option<ResourceSpec> {
        resources.iter().find_map(|resource| {
            if resource.id.as_str() == STUDIO {
                Some(resource.clone())
            } else {
                find(&resource.children)
            }
        })
    }
    find(&session.resources())
}

/// The files under `directory` ending in `extension` , in name order.
fn kept(directory: &std::path::Path, extension: &str) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut paths: Vec<std::path::PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|end| end == extension))
        .collect();
    paths.sort();
    paths
}

/// A pixel of a frame the compositor read back, as R, G, B, A.
fn shown_at(frame: &tilo_compositor::Screenshot, x: i32, y: i32) -> [u8; 4] {
    let at = (usize::try_from(y).unwrap() * usize::try_from(frame.width).unwrap()
        + usize::try_from(x).unwrap())
        * 4;
    [
        frame.rgba[at],
        frame.rgba[at + 1],
        frame.rgba[at + 2],
        frame.rgba[at + 3],
    ]
}

/// Step the session for `time` , so the recorder is fed.
fn run_for(session: &mut Session, time: Duration) {
    let until = std::time::Instant::now() + time;
    while std::time::Instant::now() < until {
        session.step(Duration::from_millis(5)).expect("step");
    }
}

/// A screenshot's receipt is read and gone: the studio takes itself down once
/// it has been up long enough, without a press, and the desktop is back. The
/// compositor draws the studio only when something moved, so the receipt's end
/// is a frame the studio asks for.
#[test]
fn a_receipt_is_read_and_the_studio_goes_away_by_itself() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let open = |session: &Session| {
        session
            .read(STUDIO)
            .is_some_and(|read| read["open"] == serde_json::json!(true))
    };
    ask_studio(&mut session, "open", &serde_json::json!({}));
    until(&mut session, "the bar is up", |session| open(session));
    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({"source": "display"}),
    );
    until(&mut session, "the shot is kept", |session| {
        session.read(STUDIO).is_some_and(|read| {
            read["kept"]["path"]
                .as_str()
                .is_some_and(|path| !path.is_empty())
        })
    });
    until(&mut session, "the receipt has been read", |session| {
        session
            .read(STUDIO)
            .is_some_and(|read| read["open"] == serde_json::json!(false))
    });
}

/// The studio's reading says what its view shows: the shot it kept, as a path
/// and its size, and the failure it says nothing of, as a value rather than a
/// sentence.
#[test]
fn the_studio_publishes_the_reading_its_view_shows() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let reading = session.read(STUDIO).expect("the studio's reading");
    assert_eq!(
        reading["open"],
        serde_json::json!(false),
        "the bar is down until someone puts it up"
    );
    assert!(reading["kept"].is_null(), "nothing was kept yet");

    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({"source": "display"}),
    );
    until(&mut session, "the reading says what it kept", |session| {
        session.read(STUDIO).is_some_and(|read| {
            read["kept"]["path"]
                .as_str()
                .is_some_and(|path| !path.is_empty())
        })
    });
    let reading = session.read(STUDIO).expect("the studio's reading");
    assert_eq!(
        reading["kept"]["saved"],
        serde_json::json!(true),
        "the shot was written"
    );
    assert!(
        reading["kept"]["width"].as_u64().unwrap_or(0) > 0,
        "what the view draws is the shot's own size"
    );
    assert!(
        reading["failed"].is_null(),
        "a capture that came out says nothing failed"
    );
}

#[test]
fn the_studio_takes_a_screenshot_of_the_display_as_the_compositor_draws_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);

    // The bar is down, and its actions are offered anyway: the key takes the screenshot without the
    // studio coming up.
    let resource = studio_resource(&session).expect("the studio publishes its actions");
    let actions: Vec<&str> = resource
        .actions
        .iter()
        .map(|action| action.id.as_str())
        .collect();
    assert!(
        actions.contains(&"screenshot") && actions.contains(&"record"),
        "the studio publishes what it takes: {actions:?}"
    );

    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({ "source": "display" }),
    );
    pump(&mut session, &mut [], |_, _| {
        !kept(pictures.path(), "png").is_empty()
    });
    let path = kept(pictures.path(), "png").remove(0);
    let picture = image::open(&path).expect("a picture").to_rgba8();
    assert_eq!(
        picture.dimensions(),
        (
            u32::try_from(WIDTH).unwrap(),
            u32::try_from(HEIGHT).unwrap()
        ),
        "the whole display, at its size"
    );
    // What it kept is what the compositor shows, not a second rendering.
    let shown = session.compositor().screenshot("HEADLESS-1").expect("shot");
    assert_eq!(
        pixel_at(&picture, 20, HEIGHT - 20),
        shown_at(&shown, 20, HEIGHT - 20),
        "the studio reads the compositor's own frames"
    );
}

/// The key a person presses for Print, as the layout names it.
fn print_key(session: &mut Session) -> u32 {
    session
        .compositor()
        .keycode_for_keysym(0xff61) // `XK_Print`
        .expect("the layout has a Print key")
}

#[test]
fn the_print_key_brings_the_studio_up_to_choose_what_it_takes() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The shell is the frame the bar's arrival must change: with the clock held, a minute turning
    // over cannot pass for it.
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let print = print_key(&mut session);
    let shell = quiet_shell(&mut session, "HEADLESS-1");

    tap(&mut session, print);
    // The studio comes up over the shell, and takes nothing on its own: the person picks the screen,
    // a window or an area on it.
    bar_up(&mut session, "HEADLESS-1", &shell);
    assert!(
        kept(pictures.path(), "png").is_empty(),
        "the press alone keeps nothing"
    );
}

/// A control's place as a column or row of the frame: its logical pixels, never below zero.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a control's place, a few hundred pixels inside a display"
)]
fn pixels(value: f64) -> usize {
    value.max(0.0) as usize
}

/// The key's bar is drawn, not only its dimming of the desktop: the pixels under its own controls
/// are the bar's, and Enter on it takes the shot the bar offers — the whole way through with the
/// keyboard alone.
#[test]
fn the_bar_a_key_puts_up_is_drawn_and_enter_takes_the_shot() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The shell is the frame the bar's arrival must change, and its own minute cannot pass for it.
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let print = print_key(&mut session);
    let shell = quiet_shell(&mut session, "HEADLESS-1");

    tap(&mut session, print);
    bar_up(&mut session, "HEADLESS-1", &shell);
    // The bar draws where it says its controls stand: the takeover's own pixels are not the dimmed
    // shell under them, so the bar is a thing on the screen and not only a reading.
    let take = published_control(&session, "Take screenshot").expect("the bar's takeover");
    let frame = session
        .compositor()
        .screenshot("HEADLESS-1")
        .expect("a picture of the display");
    let width = usize::try_from(frame.width).unwrap();
    let (x, y, w, h) = (
        pixels(take.rect.0),
        pixels(take.rect.1),
        pixels(take.rect.2),
        pixels(take.rect.3),
    );
    let mut drawn = 0;
    let mut seen = 0;
    for row in y..(y + h).min(usize::try_from(frame.height).unwrap()) {
        for column in x..(x + w).min(width) {
            let at = (row * width + column) * 4;
            seen += 1;
            if frame.rgba[at..at + 3] != shell[at..at + 3] {
                drawn += 1;
            }
        }
    }
    // The bar stands centred along the foot, not off to one side: what it draws is the only
    // change to the shell's frame, so its own pixels say where it is.
    let height = usize::try_from(frame.height).unwrap();
    let (mut left, mut right, mut bottom) = (width, 0, 0);
    for row in 0..height {
        for column in 0..width {
            let at = (row * width + column) * 4;
            if frame.rgba[at..at + 3] != shell[at..at + 3] {
                left = left.min(column);
                right = right.max(column);
                bottom = bottom.max(row);
            }
        }
    }
    let centre = left.midpoint(right);
    assert!(
        centre.abs_diff(width / 2) <= 2,
        "the bar stands centred along the foot: its drawing runs {left}..{right}, centre {centre}"
    );
    // The shell's dock keeps the foot: the bar stands above it, as its own views do.
    let dock = published_control(&session, "Dock").expect("the shell's dock");
    assert!(
        bottom < pixels(dock.rect.1),
        "the bar stands above the dock: its drawing ends at {bottom}, the dock begins at {}",
        pixels(dock.rect.1)
    );
    capture(&mut session, "capture-bar-keyboard");
    assert!(seen > 100, "the takeover has pixels to show: {seen}");
    assert!(
        drawn * 2 > seen,
        "the bar draws where its takeover stands: {drawn} of {seen} pixels"
    );

    // Enter takes what the bar shows, with no pointer anywhere: the display, as the bar opens on it.
    tap(&mut session, super::keys::ENTER);
    until(&mut session, "Enter keeps the shot the bar shows", |_| {
        !kept(pictures.path(), "png").is_empty()
    });
    let shot = image::open(&kept(pictures.path(), "png")[0])
        .expect("a picture")
        .to_rgba8();
    assert_eq!(
        shot.dimensions(),
        (
            u32::try_from(WIDTH).unwrap(),
            u32::try_from(HEIGHT).unwrap()
        ),
        "the whole display, with nothing of the bar in it"
    );
}

#[test]
fn shift_and_the_print_key_take_the_whole_display_at_once() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The shell is the frame the card's arrival must change: with the clock held, a minute turning
    // over cannot pass for it.
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let print = print_key(&mut session);
    assert!(kept(pictures.path(), "png").is_empty(), "nothing yet");

    // The shell as the press leaves it: with the bar down, anything the shell shows after the press
    // is the shot's own card.
    let shell = quiet_shell(&mut session, "HEADLESS-1");

    // Shift takes the whole display without the studio coming up to ask.
    key(&mut session, super::keys::LEFT_SHIFT, true);
    tap(&mut session, print);
    key(&mut session, super::keys::LEFT_SHIFT, false);
    until(&mut session, "the screenshot is kept", |_| {
        !kept(pictures.path(), "png").is_empty()
    });
    // The shot answers at once: its card stands on the floating layer with the picture it caught,
    // without the studio's bar coming up.
    until(&mut session, "the shot's card shows", |session| {
        session
            .compositor()
            .screenshot("HEADLESS-1")
            .is_ok_and(|frame| frame.rgba != shell)
    });
    let kept = kept(pictures.path(), "png");
    assert_eq!(kept.len(), 1, "one press, one picture: {kept:?}");
    let picture = image::open(&kept[0]).expect("a picture").to_rgba8();
    assert_eq!(
        picture.dimensions(),
        (
            u32::try_from(WIDTH).unwrap(),
            u32::try_from(HEIGHT).unwrap()
        ),
        "the whole display, with the bar still down"
    );
}

#[test]
fn a_shot_answers_after_the_studio_was_up_and_put_away() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The shell is the frame the card's arrival must change: with the clock held, a minute turning
    // over cannot pass for it.
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let print = print_key(&mut session);
    let shell = quiet_shell(&mut session, "HEADLESS-1");

    // Print brings the studio up, and Escape puts it away again.
    tap(&mut session, print);
    bar_up(&mut session, "HEADLESS-1", &shell);
    tap(&mut session, super::keys::ESCAPE);
    bar_down(&mut session, "HEADLESS-1", &shell);

    // A shot from the shell afterwards still answers with its card: the studio having been up once
    // leaves no bar behind to say it instead.
    key(&mut session, super::keys::LEFT_SHIFT, true);
    tap(&mut session, print);
    key(&mut session, super::keys::LEFT_SHIFT, false);
    until(&mut session, "the screenshot is kept", |_| {
        !kept(pictures.path(), "png").is_empty()
    });
    until(&mut session, "the shot's card shows", |session| {
        session
            .compositor()
            .screenshot("HEADLESS-1")
            .is_ok_and(|frame| frame.rgba != shell)
    });
}

#[test]
fn the_shots_card_and_the_markup_editor_name_the_controls_a_screen_reader_reaches() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The card's arrival and the editor's are frames the test's clock decides.
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);

    // The studio's bar is down, so the shot it takes shows as a card on the
    // floating layer: the card's own controls are what assistive technology and
    // an agent reach, by name and where they stand.
    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({ "source": "display" }),
    );
    until(&mut session, "the shot's card offers to mark it up", |s| {
        published_control(s, "Mark up").is_some()
    });

    // Mark it up: the editor draws over the desktop, and its tools and Save are
    // controls the session publishes too.
    ask_studio(&mut session, "annotate", &serde_json::json!({}));
    until(&mut session, "the editor shows its toolbar", |s| {
        published_control(s, "Save copy").is_some() && published_control(s, "Pen tools").is_some()
    });
    // Each tool is a control by name a person reaches: choosing the pen from
    // assistive technology marks the picture in it.
    session
        .press_action(
            "Pen",
            ui::window_targets::TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
        .expect("the pen is chosen");
    until(&mut session, "the tools stay controls by name", |s| {
        published_control(s, "Rectangle").is_some() && published_control(s, "Redact").is_some()
    });
}

/// The control `name` the session publishes, where a screen reader or an
/// agent finds it.
fn published_control(session: &Session, name: &str) -> Option<ui::window_targets::WindowControl> {
    session
        .controls()
        .into_iter()
        .find(|control| control.name == name)
        .filter(|control| control.rect.2 > 0.0 && control.rect.3 > 0.0)
}

#[test]
fn the_studio_takes_a_screenshot_of_one_window_as_its_client_drew_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    let _client = mapped(&mut session, "org.example.Terminal");
    let window = session
        .compositor()
        .shareable_windows()
        .into_iter()
        .find(|(_, app_id, _)| app_id.as_deref() == Some("org.example.Terminal"))
        .map(|(identifier, _, _)| identifier)
        .expect("the compositor lists the window");

    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({ "source": "window", "window": window }),
    );
    pump(&mut session, &mut [], |_, _| {
        !kept(pictures.path(), "png").is_empty()
    });
    let path = kept(pictures.path(), "png").remove(0);
    let picture = image::open(&path).expect("a picture").to_rgba8();
    let (width, height) = picture.dimensions();
    assert!(width > 0 && height > 0, "the window has a picture");
    // The window alone: the colour its client drew, not the shell under it.
    #[allow(clippy::cast_possible_wrap, reason = "a window's pixels on a screen")]
    let (middle_x, middle_y) = ((width / 2) as i32, (height / 2) as i32);
    assert_eq!(pixel_at(&picture, middle_x, middle_y), [200, 40, 40, 255]);

    // A capture that names no window takes the one with focus.
    assert!(
        session.compositor().focused_shareable_window().is_some(),
        "the window has focus"
    );
    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({ "source": "window" }),
    );
    pump(&mut session, &mut [], |_, _| {
        kept(pictures.path(), "png").len() == 2
    });
    let path = kept(pictures.path(), "png").remove(1);
    let focused = image::open(&path).expect("a picture").to_rgba8();
    assert_eq!(
        focused.dimensions(),
        (width, height),
        "the focused window, not every window side by side"
    );
}

#[test]
fn a_region_capture_with_no_selection_is_refused() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);

    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({ "source": "region" }),
    );
    // A recording of a selection is refused before anything is started: the caller hears why.
    let refused = session.invoke(
        STUDIO,
        "record",
        &serde_json::json!({ "source": "region" })
            .as_object()
            .cloned()
            .unwrap_or_default(),
    );
    assert!(
        refused.is_err(),
        "a region recording needs a selection: {refused:?}"
    );
    run_for(&mut session, Duration::from_millis(100));
    assert!(
        kept(pictures.path(), "png").is_empty(),
        "no screenshot was taken"
    );
    assert!(
        kept(pictures.path(), "mp4").is_empty(),
        "no recording was started"
    );
}

#[test]
fn the_studio_records_the_display_into_a_file_until_it_is_stopped() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // Machines whose media stack cannot encode skip this, as the recorder's own tests do.
    if media::gst::init().is_err()
        || tilo_captures::Recorder::new(tilo_captures::Settings::for_size(
            u32::try_from(WIDTH).unwrap(),
            u32::try_from(HEIGHT).unwrap(),
        ))
        .is_err()
    {
        eprintln!("no encoder on this machine: skipped");
        return;
    }
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());

    ask_studio(
        &mut session,
        "record",
        &serde_json::json!({ "source": "display" }),
    );
    // The frames are read at the replay buffer's rate.
    run_for(&mut session, Duration::from_millis(400));
    ask_studio(&mut session, "stop-recording", &serde_json::json!({}));
    pump(&mut session, &mut [], |_, _| {
        !kept(pictures.path(), "mp4").is_empty()
    });
    let path = kept(pictures.path(), "mp4").remove(0);
    let file = std::fs::read(&path).expect("the recording is there");
    assert!(!file.is_empty(), "the recording has frames in it");
    // An MP4, as the muxer lays it out: its brand box first.
    assert_eq!(&file[4..8], b"ftyp", "the file is an MP4");
}

#[test]
fn the_studios_open_action_puts_the_bar_over_the_desktop() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The shell is the frame the bar's arrival must change: with the clock held, a minute turning
    // over cannot pass for it.
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let shell = quiet_shell(&mut session, "HEADLESS-1");

    ask_studio(&mut session, "open", &serde_json::json!({}));
    until(&mut session, "the bar shows", |session| {
        let frame = session.compositor().screenshot("HEADLESS-1").expect("shot");
        frame.rgba != shell
    });
    // The bar stands inside the display it works on, not below it: its controls are a person's
    // to press where the display ends.
    let take = published_control(&session, "Take screenshot").expect("the bar's primary action");
    assert!(
        take.rect.1 >= 0.0 && take.rect.1 + take.rect.3 <= f64::from(HEIGHT),
        "the bar's takeover stands inside the display, not at {:?}",
        take.rect
    );
    capture(&mut session, "capture-studio");
}

/// Two displays side by side with the portal's capture side asking for screenshots: what the person
/// keeps lands under `pictures` , what an app asks for under `directory` .
fn asking_session(
    pictures: &std::path::Path,
    directory: &std::path::Path,
) -> (Session, Arc<ScreenCapture>) {
    let wake = tilo_service::LoopWake::default();
    let (capture, captures) =
        tilo_session::capture::channel_to(directory.to_path_buf(), wake.handle());
    let external = OutputConfig::new("HDMI-A-1", WIDTH, HEIGHT).at(WIDTH, 0);
    let session = crate::common::headless_on(
        &[OutputConfig::new("eDP-1", WIDTH, HEIGHT).at(0, 0), external],
        Options {
            pictures: Some(pictures.to_path_buf()),
            wake,
            captures: Some(captures),
            ..Options::default()
        },
    );
    (session, Arc::new(capture))
}

/// Ask for `target` from another runtime, as an app does.
fn ask_in_background(
    capture: &Arc<ScreenCapture>,
    target: CaptureTarget,
) -> std::thread::JoinHandle<Result<std::path::PathBuf, CaptureError>> {
    let capture = Arc::clone(capture);
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(capture.screenshot(target))
    })
}

/// Step `session` until the ask answers; its answer. The person takes as long as they take, so
/// nothing but the answer ends this.
#[track_caller]
#[expect(
    clippy::panic_in_result_fn,
    reason = "a test fixture: a screenshot that never comes is the failure"
)]
fn answered(
    session: &mut Session,
    asking: std::thread::JoinHandle<Result<std::path::PathBuf, CaptureError>>,
) -> Result<std::path::PathBuf, CaptureError> {
    let started = std::time::Instant::now();
    while !asking.is_finished() {
        assert!(
            started.elapsed() < tilo_test_env::hang_bound(),
            "the screenshot was never answered"
        );
        frame(session, Duration::from_millis(5));
    }
    asking.join().unwrap()
}

thread_local! {
    /// Where the frames of one test stand: the toolkit's monotonic clock, from its first frame on.
    ///
    /// A test that runs a few seconds ahead of the real clock (past the chrome the shell fades by
    /// itself) and then steps at the real clock again leaves what it woke timed after the frames
    /// that follow it, and a loaded machine lands such a wake in a different frame than a quiet one
    /// does: the shell then shows chrome the frame it is compared against does not have, and the
    /// studio looks like it stayed behind. One clock for the whole test, moving only forward, has no
    /// frame ahead of another.
    static FRAMES: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// How far past the real clock a test's first frame stands: past everything the test did at that
/// clock before it, however long a loaded machine took over it.
const AHEAD: Duration = Duration::from_secs(60);

/// Step `session` one frame, `advance` after the frame before it, at the test's own clock.
#[track_caller]
fn frame(session: &mut Session, advance: Duration) {
    tilo_clock::testing::with_monotonic_time(next_frame(advance), || {
        session.step(Duration::from_millis(2)).expect("step");
    });
}

/// The test's clock `advance` after the frame before it.
fn next_frame(advance: Duration) -> std::time::Instant {
    FRAMES.with(|frames| {
        let at = frames.get().unwrap_or_else(|| tilo_clock::now() + AHEAD) + advance;
        frames.set(Some(at));
        at
    })
}

/// Hand `event` to the session as the person makes it, and step a frame, both at the test's clock:
/// a key pressed after the studio came up is pressed after it.
fn input(session: &mut Session, event: InputEvent) {
    tilo_clock::testing::with_monotonic_time(next_frame(Duration::from_millis(1)), || {
        session.compositor().input(event).expect("the input");
        session.step(Duration::from_millis(2)).expect("step");
    });
}

/// Step `session` a frame at a time until `done` holds: what the session waits for is often a frame
/// of its own app, so counting frames would not do.
#[track_caller]
fn until(session: &mut Session, what: &str, mut done: impl FnMut(&mut Session) -> bool) {
    let deadline = tilo_test_env::hang_deadline();
    while !done(session) {
        assert!(std::time::Instant::now() < deadline, "never came: {what}");
        frame(session, Duration::from_millis(1));
    }
}

/// Press or release `keycode` on the session's keyboard, as the person does, a frame of the test's
/// clock for it.
fn key(session: &mut Session, keycode: u32, pressed: bool) {
    input(session, InputEvent::Key { keycode, pressed });
}

/// Press and release `keycode`, as the person does.
fn tap(session: &mut Session, keycode: u32) {
    key(session, keycode, true);
    key(session, keycode, false);
}

/// Frames to run past the chrome the shell shows on activity: its overlay scroll bars stay fully up
/// for 0.9 s and fade over another 0.32 s, so the shell the bar is compared against is read past
/// that fade.
const QUIET_FRAMES: usize = 30;

/// The shell on `display` with nothing of the studio on it and nothing of its own moving: the frame
/// the bar arriving changes, and the one it must come back to.
#[track_caller]
fn quiet_shell(session: &mut Session, display: &str) -> Vec<u8> {
    // The test's frames start past the real clock, and run on past that fade here: the shell read is
    // the one with its own chrome gone, whatever a loaded machine timed the activity before it at.
    for _ in 0..QUIET_FRAMES {
        frame(session, Duration::from_millis(100));
    }
    session
        .compositor()
        .screenshot(display)
        .expect("a picture of the shell")
        .rgba
}

/// Step `session` until the studio's bar shows on `display` : the frame there is no longer `shell` .
#[track_caller]
fn bar_up(session: &mut Session, display: &str, shell: &[u8]) {
    until(session, "the bar shows", |session| {
        session
            .compositor()
            .screenshot(display)
            .is_ok_and(|frame| frame.rgba != shell)
    });
}

/// Step `session` until nothing of the studio is drawn on `display` any more: the shell shows again
/// as it was before the bar. The test holds its clock, so the bar's own minute is not a change to
/// wait out.
#[track_caller]
fn bar_down(session: &mut Session, display: &str, shell: &[u8]) {
    // What the studio says of the send stays up long enough to be read, and that time is the
    // clock's: every frame here is read a little later than the one before, on the test's own clock
    // (see [`FRAMES`]), so the wait is the same number of frames on a quiet machine and on a loaded
    // one.
    let deadline = tilo_test_env::hang_deadline();
    loop {
        frame(session, Duration::from_millis(100));
        let shot = session
            .compositor()
            .screenshot(display)
            .expect("a picture of the display");
        // A frame drawn again after the studio leaves re-rasterizes the soft shadows under it and
        // the chrome the pointer lit, a fraction of a per cent of it. What of the studio itself
        // would remain — its dimmed display, its card — covers the display.
        let off = |(now, was): (&[u8], &[u8])| {
            now.iter().zip(was).any(|(now, was)| now.abs_diff(*was) > 4)
        };
        let total = shot.rgba.len() / 4;
        let mismatches = shot
            .rgba
            .chunks_exact(4)
            .zip(shell.chunks_exact(4))
            .filter(|pair| off(*pair))
            .count();
        if mismatches * 100 <= total {
            return;
        }
        if std::time::Instant::now() >= deadline {
            let width = usize::try_from(shot.width).unwrap();
            let differing: Vec<(usize, usize)> = shot
                .rgba
                .chunks_exact(4)
                .zip(shell.chunks_exact(4))
                .enumerate()
                .filter(|(_, pair)| off(*pair))
                .map(|(at, _)| (at % width, at / width))
                .collect();
            let bounds = differing.iter().fold(
                (usize::MAX, usize::MAX, 0usize, 0usize),
                |(x0, y0, x1, y1), (x, y)| (x0.min(*x), y0.min(*y), x1.max(*x), y1.max(*y)),
            );
            let reading = session.read(STUDIO);
            let open = reading.as_ref().map(|read| read["open"].clone());
            let sample: Vec<([u8; 4], [u8; 4])> = differing
                .iter()
                .take(4)
                .map(|(x, y)| {
                    let at = (y * width + x) * 4;
                    let four =
                        |bytes: &[u8]| [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
                    (four(&shot.rgba), four(shell))
                })
                .collect();
            panic!(
                "the studio stayed on {display}: {} pixels differ, at {:?}, bounds {bounds:?}, \
                 open {open:?}, colours {sample:?}",
                differing.len(),
                &differing[..differing.len().min(8)]
            );
        }
    }
}

/// The person draws from `from` to `to` with the pointer, as they do on the shell.
fn draw(session: &mut Session, from: (f64, f64), to: (f64, f64)) {
    for event in [
        InputEvent::PointerMotion {
            x: from.0,
            y: from.1,
        },
        InputEvent::PointerButton {
            button: 0x110,
            pressed: true,
        },
        InputEvent::PointerMotion { x: to.0, y: to.1 },
        InputEvent::PointerButton {
            button: 0x110,
            pressed: false,
        },
    ] {
        input(session, event);
    }
}

/// The middle of what a picture of a window's client shows.
#[allow(clippy::cast_possible_wrap, reason = "a window's pixels on a screen")]
fn middle(picture: &image::RgbaImage) -> (i32, i32) {
    let (width, height) = picture.dimensions();
    ((width / 2) as i32, (height / 2) as i32)
}

#[test]
fn a_portal_area_request_is_the_rectangle_the_person_draws_on_that_display() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (mut session, capture) = asking_session(pictures.path(), directory.path());
    settle(&mut session, 4);
    // The person works on the second display, and a window is there.
    let other = session.handle().displays()[1];
    assert!(session.handle().focus_display(other));
    let _client = mapped(&mut session, "org.example.Terminal");
    settle(&mut session, 2);
    let (_, (x, y, _, _)) = window(session.compositor(), "org.example.Terminal")
        .expect("the compositor shows the window");
    assert!(x >= WIDTH, "the window stands on the second display");

    // The shell the picture is compared against is read with the pointer where the drag will
    // leave it, so what the pointer itself lights up is the same before and after.
    input(
        &mut session,
        InputEvent::PointerMotion {
            x: f64::from(x + 240),
            y: f64::from(y + 150),
        },
    );
    let shell = quiet_shell(&mut session, "HDMI-A-1");
    let asking = ask_in_background(&capture, CaptureTarget::Area);
    bar_up(&mut session, "HDMI-A-1", &shell);
    // A press, a drag and its release: the rectangle the person draws, on the display they are
    // working on.
    draw(
        &mut session,
        (f64::from(x + 40), f64::from(y + 30)),
        (f64::from(x + 240), f64::from(y + 150)),
    );
    tap(&mut session, super::keys::ENTER);

    let shown = answered(&mut session, asking).expect("the picture the app asked for");
    let picture = image::open(&shown).expect("a picture").to_rgba8();
    assert_eq!(
        picture.dimensions(),
        (200, 120),
        "the rectangle as it was drawn"
    );
    assert_eq!(
        pixel_at(&picture, 100, 60),
        [200, 40, 40, 255],
        "what the rectangle was drawn over"
    );
    assert!(
        shown.starts_with(directory.path()),
        "written where the app is handed it from, not in the person's folders: {}",
        shown.display()
    );
    assert!(
        kept(pictures.path(), "png").is_empty(),
        "nothing landed in the person's Pictures"
    );
    // The studio goes away once the app has its picture.
    bar_down(&mut session, "HDMI-A-1", &shell);
}

#[test]
fn a_portal_window_request_is_the_window_the_person_picks() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (mut session, capture) = asking_session(pictures.path(), directory.path());
    let _client = mapped(&mut session, "org.example.Terminal");
    settle(&mut session, 4);
    let (_, (x, y, width, height)) = window(session.compositor(), "org.example.Terminal")
        .expect("the compositor shows the window");
    let centre = (
        f64::from(x) + f64::from(width) / 2.0,
        f64::from(y) + f64::from(height) / 2.0,
    );

    // The shell the picture is compared against is read with the pointer where the press will
    // leave it, so what the pointer itself lights up is the same before and after.
    input(
        &mut session,
        InputEvent::PointerMotion {
            x: centre.0,
            y: centre.1,
        },
    );
    let shell = quiet_shell(&mut session, "eDP-1");
    let asking = ask_in_background(&capture, CaptureTarget::Window);
    bar_up(&mut session, "eDP-1", &shell);
    // The person picks the window with the pointer and takes it.
    draw(&mut session, centre, centre);
    tap(&mut session, super::keys::ENTER);

    let shown = answered(&mut session, asking).expect("the picture the app asked for");
    let picture = image::open(&shown).expect("a picture").to_rgba8();
    let (width, height) = picture.dimensions();
    assert!(
        width < u32::try_from(WIDTH).unwrap() && height < u32::try_from(HEIGHT).unwrap(),
        "the window, not the whole screen: {width}x{height}"
    );
    assert_eq!(
        pixel_at(&picture, middle(&picture).0, middle(&picture).1),
        [200, 40, 40, 255],
        "the colour its client drew"
    );
    assert!(
        shown.starts_with(directory.path()),
        "written for the app, not in the person's folders: {}",
        shown.display()
    );
    bar_down(&mut session, "eDP-1", &shell);
}

#[test]
fn a_selection_the_person_closes_is_cancelled_and_the_next_request_still_works() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (mut session, capture) = asking_session(pictures.path(), directory.path());
    let _client = mapped(&mut session, "org.example.Terminal");
    settle(&mut session, 4);

    let shell = quiet_shell(&mut session, "eDP-1");
    let asking = ask_in_background(&capture, CaptureTarget::Area);
    bar_up(&mut session, "eDP-1", &shell);
    // The person closes the bar instead of drawing.
    tap(&mut session, super::keys::ESCAPE);
    assert_eq!(
        answered(&mut session, asking),
        Err(CaptureError::Cancelled),
        "a selection nobody made is a cancel, not a failure"
    );
    // Nothing of the studio lingers over the shell.
    bar_down(&mut session, "eDP-1", &shell);

    // The next request is answered as usual.
    let quiet = quiet_shell(&mut session, "eDP-1");
    let asking = ask_in_background(&capture, CaptureTarget::Window);
    bar_up(&mut session, "eDP-1", &quiet);
    tap(&mut session, super::keys::ENTER);
    let next = answered(&mut session, asking).expect("the next request is answered");
    let picture = image::open(&next).expect("a picture").to_rgba8();
    let (width, height) = picture.dimensions();
    assert!(
        width < u32::try_from(WIDTH).unwrap() && height < u32::try_from(HEIGHT).unwrap(),
        "the window, not the whole screen: {width}x{height}"
    );
}

#[test]
fn a_request_the_app_closes_takes_the_studio_down_and_leaves_nothing_behind() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (mut session, capture) = asking_session(pictures.path(), directory.path());
    let _client = mapped(&mut session, "org.example.Terminal");
    settle(&mut session, 4);

    // The app asks, then stops waiting while the person is choosing.
    let shell = quiet_shell(&mut session, "eDP-1");
    let asking = capture.screenshot(CaptureTarget::Area);
    bar_up(&mut session, "eDP-1", &shell);
    drop(asking);
    bar_down(&mut session, "eDP-1", &shell);

    // The next request has the selector to itself.
    let quiet = quiet_shell(&mut session, "eDP-1");
    let asking = ask_in_background(&capture, CaptureTarget::Window);
    bar_up(&mut session, "eDP-1", &quiet);
    tap(&mut session, super::keys::ENTER);
    assert!(
        answered(&mut session, asking).is_ok(),
        "the next request is answered"
    );
}

/// The keys the person presses to adjust a selection, as the compositor names them.
fn keysym(session: &mut Session, keysym: u32) -> u32 {
    session
        .compositor()
        .keycode_for_keysym(keysym)
        .expect("the layout has the key")
}

/// The studio's selection, as its reading says what the view draws.
fn selection(session: &Session) -> serde_json::Value {
    session
        .read(STUDIO)
        .map_or(serde_json::Value::Null, |read| read["selection"].clone())
}

/// Two areas drawn one after another are both the selection, and the app that asked for an
/// area gets them side by side, as it got several from the bar this build drew itself.
#[test]
fn several_areas_drawn_are_one_picture_for_the_app() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let (mut session, capture) = asking_session(pictures.path(), directory.path());
    settle(&mut session, 4);
    let other = session.handle().displays()[1];
    assert!(session.handle().focus_display(other));
    let _client = mapped(&mut session, "org.example.Terminal");
    settle(&mut session, 2);
    let (_, (x, y, _, _)) = window(session.compositor(), "org.example.Terminal")
        .expect("the compositor shows the window");

    let shell = quiet_shell(&mut session, "HDMI-A-1");
    let asking = ask_in_background(&capture, CaptureTarget::Area);
    bar_up(&mut session, "HDMI-A-1", &shell);
    let x = f64::from(x);
    let y = f64::from(y);
    draw(&mut session, (x + 40.0, y + 30.0), (x + 140.0, y + 130.0));
    until(&mut session, "the first area is the selection", |session| {
        selection(session)
            .as_array()
            .is_some_and(|numbers| numbers.len() == 4)
    });
    draw(&mut session, (x + 200.0, y + 30.0), (x + 300.0, y + 130.0));
    until(&mut session, "both areas are the selection", |session| {
        selection(session)
            .as_array()
            .is_some_and(|numbers| numbers.len() == 8)
    });
    let numbers: Vec<i64> = selection(&session)
        .as_array()
        .expect("the selection")
        .iter()
        .filter_map(serde_json::Value::as_i64)
        .collect();
    assert_eq!(&numbers[2..4], [100, 100], "the first area's size");
    assert_eq!(&numbers[6..8], [100, 100], "the second area's size");
    assert_eq!(numbers[1], numbers[5], "both stand at the same height");
    assert_eq!(
        numbers[4] - numbers[0],
        160,
        "the second is 160 pixels to the first's right"
    );
    tap(&mut session, super::keys::ENTER);

    let shown = answered(&mut session, asking).expect("the picture the app asked for");
    let picture = image::open(&shown).expect("a picture").to_rgba8();
    assert_eq!(
        picture.dimensions(),
        (200, 100),
        "the two areas side by side"
    );
    bar_down(&mut session, "HDMI-A-1", &shell);
}

/// The arrow keys move the area the person drew, a held Shift by ten pixels, and Backspace
/// takes it away, as they did on the bar this build drew itself.
#[test]
fn the_arrow_keys_move_the_area_and_backspace_takes_it_away() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    ask_studio(&mut session, "open", &serde_json::json!({}));
    until(&mut session, "the bar is up", |session| {
        session
            .read(STUDIO)
            .is_some_and(|read| read["open"] == serde_json::json!(true))
    });
    ask_studio(
        &mut session,
        "choose",
        &serde_json::json!({ "source": "region", "regions": ["100,100,200,100"] }),
    );
    until(&mut session, "the area is the selection", |session| {
        selection(session) == serde_json::json!([100, 100, 200, 100])
    });

    let right = keysym(&mut session, 0xff53);
    tap(&mut session, right);
    until(&mut session, "right moves it one pixel", |session| {
        selection(session) == serde_json::json!([101, 100, 200, 100])
    });
    key(&mut session, super::keys::LEFT_SHIFT, true);
    tap(&mut session, right);
    key(&mut session, super::keys::LEFT_SHIFT, false);
    until(&mut session, "Shift and right move it ten", |session| {
        selection(session) == serde_json::json!([111, 100, 200, 100])
    });
    let down = keysym(&mut session, 0xff54);
    tap(&mut session, down);
    until(&mut session, "down moves it one pixel", |session| {
        selection(session) == serde_json::json!([111, 101, 200, 100])
    });
    let backspace = keysym(&mut session, 0xff08);
    tap(&mut session, backspace);
    until(&mut session, "Backspace takes it away", |session| {
        selection(session) == serde_json::json!([])
    });
}

/// Enter on the person's own bar takes the display, as it did before, whether or not the
/// person pressed a button.
#[test]
fn enter_takes_the_display_on_the_studios_own_bar() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    ask_studio(&mut session, "open", &serde_json::json!({}));
    until(&mut session, "the bar is up", |session| {
        session
            .read(STUDIO)
            .is_some_and(|read| read["open"] == serde_json::json!(true))
    });
    tap(&mut session, super::keys::ENTER);
    until(&mut session, "the screenshot is kept", |_| {
        !kept(pictures.path(), "png").is_empty()
    });
}

/// A screenshot's receipt stays while the person is choosing where it goes, and goes once
/// they have, as the bar this build drew itself kept it.
#[test]
fn the_receipt_waits_while_the_person_picks_where_it_goes() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    ask_studio(&mut session, "open", &serde_json::json!({}));
    until(&mut session, "the bar is up", |session| {
        session
            .read(STUDIO)
            .is_some_and(|read| read["open"] == serde_json::json!(true))
    });
    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({ "source": "display" }),
    );
    until(&mut session, "the shot is kept", |session| {
        session
            .read(STUDIO)
            .is_some_and(|read| !read["kept"].is_null())
    });
    ask_studio(&mut session, "choose", &serde_json::json!({ "busy": true }));
    // Long enough that a receipt nobody is choosing over would have gone.
    run_for(&mut session, Duration::from_secs(6));
    assert!(
        session
            .read(STUDIO)
            .is_some_and(|read| read["open"] == serde_json::json!(true)),
        "the receipt waits while the person picks where the shot goes"
    );
    ask_studio(
        &mut session,
        "choose",
        &serde_json::json!({ "busy": false }),
    );
    until(
        &mut session,
        "the studio goes once the receipt is read",
        |session| {
            session
                .read(STUDIO)
                .is_some_and(|read| read["open"] == serde_json::json!(false))
        },
    );
}

/// Taking a screenshot, marking it up and keeping the marked picture through the actions
/// leaves the desktop back, as the capture walk's last step asks: the marked receipt, and the
/// editor with it, are read and gone.
#[test]
fn keeping_a_marked_picture_takes_the_studio_away() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);

    // The shot is taken from the shell, so its card offers to mark it up.
    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({ "source": "display" }),
    );
    until(&mut session, "the shot's card offers to mark it up", |s| {
        published_control(s, "Mark up").is_some()
    });
    ask_studio(&mut session, "annotate", &serde_json::json!({}));
    until(&mut session, "the editor shows its toolbar", |s| {
        published_control(s, "Save copy").is_some() && published_control(s, "Pen tools").is_some()
    });
    ask_studio(
        &mut session,
        "annotate",
        &serde_json::json!({
            "shape": "pen",
            "color": "#ff0000",
            "width": 6,
            "points": ["40,40", "400,40"],
            "keep": true,
        }),
    );
    until(
        &mut session,
        "the studio goes once the marked picture is kept",
        |s| {
            s.read(STUDIO)
                .is_some_and(|read| read["open"] == serde_json::json!(false))
        },
    );
}

/// Choosing adds an area, replaces the last, or sets them all, as the bar's view says what the
/// person drew.
#[test]
fn choosing_adds_and_replaces_the_areas() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    ask_studio(&mut session, "open", &serde_json::json!({}));
    until(&mut session, "the bar is up", |session| {
        session
            .read(STUDIO)
            .is_some_and(|read| read["open"] == serde_json::json!(true))
    });
    ask_studio(
        &mut session,
        "choose",
        &serde_json::json!({ "source": "region", "regions": ["100,100,50,50"], "mode": "set" }),
    );
    until(&mut session, "one area is set", |session| {
        selection(session) == serde_json::json!([100, 100, 50, 50])
    });
    ask_studio(
        &mut session,
        "choose",
        &serde_json::json!({ "regions": ["200,100,50,50"], "mode": "add" }),
    );
    until(&mut session, "an area is added", |session| {
        selection(session) == serde_json::json!([100, 100, 50, 50, 200, 100, 50, 50])
    });
    ask_studio(
        &mut session,
        "choose",
        &serde_json::json!({ "regions": ["300,100,50,50"], "mode": "replace-last" }),
    );
    until(&mut session, "the last area is replaced", |session| {
        selection(session) == serde_json::json!([100, 100, 50, 50, 300, 100, 50, 50])
    });
}

/// One pixel of the picture `path` keeps, as R, G, B, A.
fn picture_at(path: &std::path::Path, x: u32, y: u32) -> [u8; 4] {
    let picture = image::open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .to_rgba8();
    picture.get_pixel(x, y).0
}

/// The kept picture that is none of `known`: the file a keep wrote.
fn kept_new(directory: &std::path::Path, known: &[std::path::PathBuf]) -> std::path::PathBuf {
    kept(directory, "png")
        .into_iter()
        .find(|path| !known.contains(path))
        .expect("a picture the keep wrote")
}

/// The studio's editor open on a fresh shot, its picture read back: the file the shot is, and
/// the controls that say the editor runs.
fn editing(session: &mut Session, pictures: &std::path::Path) -> std::path::PathBuf {
    ask_studio(
        session,
        "screenshot",
        &serde_json::json!({ "source": "display" }),
    );
    until(session, "the shot's card offers to mark it up", |s| {
        published_control(s, "Mark up").is_some()
    });
    let shot = kept(pictures, "png")
        .pop()
        .expect("the shot is written before it is marked up");
    ask_studio(session, "annotate", &serde_json::json!({}));
    until(session, "the editor shows its toolbar", |s| {
        published_control(s, "Save copy").is_some()
    });
    shot
}

/// Whether a picture none of `known` is has been kept.
fn kept_new_exists(pictures: &std::path::Path, known: &[std::path::PathBuf]) -> bool {
    kept(pictures, "png")
        .iter()
        .any(|path| !known.contains(path))
}

/// The editor's toolbar stands inside a phone's display: its rows wrap rather than run off the
/// screen's sides, so every tool a person reaches is where the display ends.
#[test]
fn the_editors_toolbar_stands_inside_a_phones_display() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = crate::common::headless_on(
        &[OutputConfig::new("HEADLESS-1", 390, 844)],
        Options {
            pictures: Some(pictures.path().to_path_buf()),
            ..Options::default()
        },
    );
    settle(&mut session, 4);
    // A shot taken on a phone says so on the one card the display has room for, as it does on a
    // wider one: the card's Mark up is what takes the person to the editor.
    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({ "source": "display" }),
    );
    until(
        &mut session,
        "the receipt offers to mark the shot up",
        |s| published_control(s, "Mark up").is_some(),
    );
    let card = published_control(&session, "Mark up").expect("the receipt's Mark up");
    assert!(
        card.rect.0 >= 0.0
            && card.rect.1 >= 0.0
            && card.rect.0 + card.rect.2 <= 390.0
            && card.rect.1 + card.rect.3 <= 844.0,
        "the receipt's Mark up stands inside the phone's display, not at {:?}",
        card.rect
    );
    session
        .press_action(
            "Mark up",
            ui::window_targets::TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
        .expect("a phone's receipt opens the editor");
    until(&mut session, "the editor shows its toolbar", |s| {
        published_control(s, "Save copy").is_some()
    });
    for name in ["Close", "Undo", "Redo", "Redact", "Fit", "Save copy"] {
        let control =
            published_control(&session, name).unwrap_or_else(|| panic!("the toolbar names {name}"));
        assert!(
            control.rect.0 >= 0.0
                && control.rect.1 >= 0.0
                && control.rect.0 + control.rect.2 <= 390.0
                && control.rect.1 + control.rect.3 <= 844.0,
            "{name} stands inside the phone's display, not at {:?}",
            control.rect
        );
    }
}

/// A mark the person drew is in the picture the editor keeps.
#[test]
fn a_mark_is_on_the_picture_the_editor_keeps() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let shot = editing(&mut session, pictures.path());

    // A redaction is opaque, so the pixel it covers says whether it is there at all.
    ask_studio(
        &mut session,
        "annotate",
        &serde_json::json!({ "shape": "redact", "points": ["40,40", "400,200"] }),
    );
    ask_studio(&mut session, "markup-keep", &serde_json::json!({}));
    until(&mut session, "the marked picture is written", |_| {
        kept_new_exists(pictures.path(), std::slice::from_ref(&shot))
    });
    let marked = kept_new(pictures.path(), std::slice::from_ref(&shot));
    assert_ne!(marked, shot);
    assert_eq!(
        picture_at(&marked, 200, 120),
        [18, 18, 22, 255],
        "the mark is on the picture the editor keeps"
    );
}

/// A mark the person undid is not in the picture the editor keeps: the store's own undo took the
/// change back.
#[test]
fn an_undone_mark_is_not_on_the_kept_picture() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let shot = editing(&mut session, pictures.path());

    ask_studio(
        &mut session,
        "annotate",
        &serde_json::json!({ "shape": "redact", "points": ["40,40", "400,200"] }),
    );
    ask_studio(&mut session, "markup-undo", &serde_json::json!({}));
    ask_studio(&mut session, "markup-keep", &serde_json::json!({}));
    until(&mut session, "the undone picture is written", |_| {
        kept_new_exists(pictures.path(), std::slice::from_ref(&shot))
    });
    let undone = kept_new(pictures.path(), std::slice::from_ref(&shot));
    assert_eq!(
        picture_at(&shot, 200, 120),
        picture_at(&undone, 200, 120),
        "the mark is undone: the picture is as the shot was"
    );
}

/// A mark the person undid and redid is in the picture the editor keeps.
#[test]
fn a_redone_mark_is_on_the_kept_picture() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let shot = editing(&mut session, pictures.path());

    ask_studio(
        &mut session,
        "annotate",
        &serde_json::json!({ "shape": "redact", "points": ["40,40", "400,200"] }),
    );
    ask_studio(&mut session, "markup-undo", &serde_json::json!({}));
    ask_studio(&mut session, "markup-redo", &serde_json::json!({}));
    ask_studio(&mut session, "markup-keep", &serde_json::json!({}));
    until(&mut session, "the redone picture is written", |_| {
        kept_new_exists(pictures.path(), std::slice::from_ref(&shot))
    });
    let redone = kept_new(pictures.path(), std::slice::from_ref(&shot));
    assert_eq!(
        picture_at(&redone, 200, 120),
        [18, 18, 22, 255],
        "the redo brought the mark back"
    );
}

/// A mark the person draws with the pointer is the editor's record's, and the editor's own Undo
/// control takes it back: the store's undo of the change the view made.
#[test]
fn a_drawn_mark_undoes_from_the_editors_own_control() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);

    let mut known: Vec<std::path::PathBuf> = Vec::new();
    let shot = editing(&mut session, pictures.path());
    known.push(shot.clone());
    session
        .press_action(
            "Redact",
            ui::window_targets::TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
        .expect("the redaction tool is chosen");
    draw(&mut session, (200.0, 120.0), (400.0, 200.0));
    session
        .press_action(
            "Undo",
            ui::window_targets::TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
        .expect("the mark is undone");
    ask_studio(&mut session, "markup-keep", &serde_json::json!({}));
    until(&mut session, "the picture is written", |_| {
        kept_new_exists(pictures.path(), &known)
    });
    let kept = kept_new(pictures.path(), &known);
    assert_eq!(
        picture_at(&shot, 200, 120),
        picture_at(&kept, 200, 120),
        "the drawn mark is undone: the picture is as the shot was"
    );
}

/// An agent marks, undoes and keeps through the studio's own actions, and gets the picture a
/// person's presses make: the same verbs, the same record, the same file.
#[test]
fn an_agent_marks_and_undoes_through_the_studios_own_actions() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    let shot = editing(&mut session, pictures.path());

    ask_studio(
        &mut session,
        "annotate",
        &serde_json::json!({ "shape": "pen", "color": "#ff0000", "width": 6, "points": ["100,300", "900,300"] }),
    );
    ask_studio(&mut session, "markup-undo", &serde_json::json!({}));
    ask_studio(&mut session, "markup-keep", &serde_json::json!({}));
    until(&mut session, "the agent's picture is written", |_| {
        kept(pictures.path(), "png").len() == 2
    });
    let marked = kept(pictures.path(), "png")
        .pop()
        .expect("the kept picture");
    assert_eq!(
        picture_at(&shot, 500, 300),
        picture_at(&marked, 500, 300),
        "the agent's undo took its stroke back, as a person's does"
    );
}

/// The wheel grows the picture about the pointer: the pixel a person points at stays under it,
/// while the rest of the picture moves. A zoom about the middle would carry the line away.
#[test]
fn the_wheel_zooms_about_the_pointer() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    editing(&mut session, pictures.path());

    // A bright outline on the picture gives the pointer a line to stand on.
    ask_studio(
        &mut session,
        "annotate",
        &serde_json::json!({
            "shape": "rectangle",
            "color": "#f4545c",
            "width": 6,
            "points": ["160,160", "520,420"],
        }),
    );
    settle(&mut session, 2);
    let before = session
        .compositor()
        .screenshot("HEADLESS-1")
        .expect("a picture of the editor");
    let width = usize::try_from(before.width).unwrap();
    let height = usize::try_from(before.height).unwrap();
    let red = |frame: &tilo_compositor::Screenshot, x: usize, y: usize| {
        let at = (y * width + x) * 4;
        frame.rgba[at] > 190 && frame.rgba[at + 1] < 130 && frame.rgba[at + 2] < 130
    };
    // The outline's top edge: the first row it draws a long run of, and the middle of it — a
    // little way in, where the line is solid rather than the blur of its edge.
    let mut anchor = None;
    for y in 0..height.saturating_sub(4) {
        let run: Vec<usize> = (0..width).filter(|&x| red(&before, x, y)).collect();
        if run.len() >= 20 {
            anchor = Some((run[run.len() / 2], y + 3));
            break;
        }
    }
    let (ax, ay) = anchor.expect("the outline draws on the picture");

    // Point at it and turn the wheel four notches up: the axis counts down as positive, and up
    // grows the picture.
    input(
        &mut session,
        InputEvent::PointerMotion {
            x: f64::from(u32::try_from(ax).unwrap()),
            y: f64::from(u32::try_from(ay).unwrap()),
        },
    );
    input(
        &mut session,
        InputEvent::PointerAxis(Scroll::Notches(0.0, -4.0)),
    );
    until(&mut session, "the wheel grows the picture", |s| {
        s.compositor()
            .screenshot("HEADLESS-1")
            .is_ok_and(|frame| frame.rgba != before.rgba)
    });
    let after = session
        .compositor()
        .screenshot("HEADLESS-1")
        .expect("a picture of the editor");
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for y in 0..height {
        for x in 0..width {
            if red(&after, x, y) {
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
            }
        }
    }
    let at = (ay * width + ax) * 4;
    assert!(
        red(&after, ax, ay),
        "the line stays under the pointer at {ax},{ay} while the picture grows: the red \
         between ({left},{top}) and ({right},{bottom}), and {:?} at the pointer",
        &after.rgba[at..at + 4]
    );
}

/// The editor a press opens arrives from the control pressed, as a view comes from the thing it
/// opened: its first frames stand small over the card, and it comes to the whole display.
#[test]
fn the_editor_arrives_from_the_control_that_opened_it() {
    // No `settled` scope: the arrival is what this test is about, so its frames are the test's
    // own.
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = studio_session(pictures.path());
    settle(&mut session, 4);
    ask_studio(
        &mut session,
        "screenshot",
        &serde_json::json!({ "source": "display" }),
    );
    until(&mut session, "the shot's card offers to mark it up", |s| {
        published_control(s, "Mark up").is_some()
    });
    let shell = quiet_shell(&mut session, "HEADLESS-1");
    let mark = published_control(&session, "Mark up").expect("the card's Mark up");
    input(
        &mut session,
        InputEvent::PointerMotion {
            x: mark.rect.0 + mark.rect.2 / 2.0,
            y: mark.rect.1 + mark.rect.3 / 2.0,
        },
    );
    session
        .press_action(
            "Mark up",
            ui::window_targets::TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
        .expect("the card's Mark up opens the editor");

    // The far corner of the display, measured in the frame the studio is compared against.
    let corner = |frame: &[u8]| {
        let at = (10 * usize::try_from(WIDTH).unwrap() + 10) * 4;
        frame[at..at + 3].to_vec()
    };
    let shell_corner = corner(&shell);
    until(&mut session, "the editor draws", |s| {
        s.compositor()
            .screenshot("HEADLESS-1")
            .is_ok_and(|frame| frame.rgba != shell)
    });
    let early = session
        .compositor()
        .screenshot("HEADLESS-1")
        .expect("a picture of the display")
        .rgba;
    assert_eq!(
        corner(&early),
        shell_corner,
        "the editor starts small over the card it opened from, not over the display"
    );
    until(&mut session, "the editor stands over the display", |s| {
        s.compositor()
            .screenshot("HEADLESS-1")
            .is_ok_and(|frame| corner(&frame.rgba) != shell_corner)
    });
}

/// The light look, as the fixture's inputs in the other appearance: a run that reads what a
/// person who chose light sees.
fn in_light() -> ui::application::ComponentRunnerInputs {
    let mut inputs = ui::headless::fixture_runner_inputs();
    inputs.theme = tilo_ui_base::Theme::light();
    inputs
}

/// The bar a key puts up stands where it says in the light look too: centred along the foot and
/// clear of the dock, as it does in the dark one. The other appearance draws it; the test's own
/// shell is the frame every part of it is read against.
#[test]
fn the_bar_stands_centred_along_the_foot_in_the_light_theme() {
    let _clock = held_clock();
    let pictures = tempfile::tempdir().unwrap();
    let mut session = crate::common::headless(Options {
        pictures: Some(pictures.path().to_path_buf()),
        presentation: in_light,
        ..Options::default()
    });
    settle(&mut session, 4);
    let print = print_key(&mut session);
    let shell = quiet_shell(&mut session, "HEADLESS-1");
    tap(&mut session, print);
    bar_up(&mut session, "HEADLESS-1", &shell);

    let take = published_control(&session, "Take screenshot").expect("the bar's takeover");
    let frame = session
        .compositor()
        .screenshot("HEADLESS-1")
        .expect("a picture of the display");
    let width = usize::try_from(frame.width).unwrap();
    let height = usize::try_from(frame.height).unwrap();
    let (mut left, mut right, mut bottom) = (width, 0, 0);
    for row in 0..height {
        for column in 0..width {
            let at = (row * width + column) * 4;
            if frame.rgba[at..at + 3] != shell[at..at + 3] {
                left = left.min(column);
                right = right.max(column);
                bottom = bottom.max(row);
            }
        }
    }
    assert!(
        left.midpoint(right).abs_diff(width / 2) <= 2,
        "the bar stands centred along the foot in the light look: its drawing runs {left}..{right}"
    );
    let dock = published_control(&session, "Dock").expect("the shell's dock");
    assert!(
        bottom < pixels(dock.rect.1),
        "the bar stands above the dock in the light look: it ends at {bottom}"
    );
    // The takeover is drawn, not only published, in the light look as well.
    let pixels_under = |x: usize, y: usize| {
        let at = (y * width + x) * 4;
        frame.rgba[at..at + 3].to_vec()
    };
    let x = pixels(take.rect.0);
    let y = pixels(take.rect.1);
    assert_ne!(
        pixels_under(x + 2, y + 2),
        shell[(y + 2) * width * 4 + (x + 2) * 4..][..3],
        "the takeover's own pixels are drawn in the light look"
    );
    capture(&mut session, "capture-bar-light");
}
