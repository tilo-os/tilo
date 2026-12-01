//! A shell whose read of the person's own record the device's daemon has not answered, or failed.
//!
//! The read comes off the session's loop, so the shell keeps answering either way, and the one
//! preference the screen reads from that record, the style, falls back to the strips.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::time::{Duration, Instant};

use tilo_compositor::OutputConfig;
use tilo_session::{Options, Session};
use tilo_session_client::daemon_documents::holds;

use crate::common::{HEIGHT, WIDTH};

/// The shell's screen, as its display names it.
const OUTPUT: &str = "HEADLESS-1";

/// The app the shell's own record is kept by.
const SHELL: &str = "so.tilo.shell";

/// What the daemon is told when it cannot serve the shell's record: the words the failed state
/// shows under its title.
const WHY: &str = "the person's workspace could not be read here";

/// A hold of every read and write the daemon is asked for the shell's own record, failed as a
/// device that cannot serve it: the record never answers.
fn hold_shell_record_failing() -> holds::Hold {
    let held = holds::hold(|call| {
        let runtime_collab::wire::shell::ShellCall::Resources { app, .. } = call else {
            return false;
        };
        app == SHELL
    });
    held.fail(WHY);
    held
}

/// A hold of the daemon's answer to the shell's read of its `Viewing` root, the record its whole
/// screen draws the style through. Writes pass: only the read is held back.
fn hold_viewing() -> holds::Hold {
    holds::hold(|call| {
        let runtime_collab::wire::shell::ShellCall::Resources { command, .. } = call else {
            return false;
        };
        command.contains("\"Get\"") && command.contains("Viewing") && command.contains("root-")
    })
}

/// A headless session on this computer's daemon, its shell and windows wearing the theme
/// `presentation` makes: the shell the daemon runs, whose record is kept in the person's own
/// workspace there; and the socket its daemon's liveness report answers at, so a step that gives
/// up says where the daemon's threads wait.
fn session(
    presentation: fn() -> ui::application::ComponentRunnerInputs,
) -> (Session, std::path::PathBuf) {
    let outputs = [OutputConfig::new(OUTPUT, WIDTH, HEIGHT)];
    let control = std::rc::Rc::new(std::cell::RefCell::new(std::path::PathBuf::new()));
    let held = std::rc::Rc::clone(&control);
    let session =
        crate::common::on_its_daemon_with_presentation(&outputs, presentation, move |device| {
            *held.borrow_mut() = device.daemon.native_socket().to_path_buf();
            Options {
                services: vec![Box::new(settings_sections::service::SettingsService::new())],
                ..Options::default()
            }
        });
    let control = control.borrow().clone();
    (session, control)
}

/// Step `session` until `done`, and where it never is, say what the session shows and where its
/// daemon's threads wait: what a step that gives up is for.
fn until(
    session: &mut Session,
    control: &std::path::Path,
    what: &str,
    mut done: impl FnMut(&mut Session) -> bool,
) {
    if crate::common::steps_within(session, tilo_test_env::hang_bound(), |session| {
        // A service's action is queued on its host, as the session's loop settles it: a test that
        // steps the session itself settles it here, before it reads what the service holds.
        session.settle_services();
        done(session).then_some(())
    })
    .is_some()
    {
        return;
    }
    panic!(
        "{what}: not reached in {:?}\nthe shell's record kept: {}\nthe shell's refusals: {:?}\n\
         the session says: {:?}\nwhat its daemon's threads are in:\n{}",
        tilo_test_env::hang_bound(),
        session.shell_record_kept(),
        session.shell_refusals(),
        words(session),
        crate::common::people::threads_of(control),
    );
}

/// Whether the shell draws a screen from the readings it has, whatever its own record answers:
/// the words it lays out now, waiting state included, never an empty frame.
fn drawn(session: &Session) -> bool {
    !words(session).is_empty()
}

/// The words the shell's screen shows now, as its composition says them.
fn words(session: &Session) -> Vec<String> {
    fn walk(node: &ui::composition::Composed, out: &mut Vec<String>) {
        if let Some(semantics) = &node.semantics {
            for said in semantics.nodes() {
                out.extend(said.name.iter().cloned());
                out.extend(said.value.iter().cloned());
                out.extend(said.description.iter().cloned());
            }
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    if let Some(composition) = session.shell_composition(OUTPUT) {
        walk(&composition.root, &mut out);
    }
    out
}

#[test]
fn the_shell_keeps_answering_while_its_records_read_is_on_its_way() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // The hold stands for the test's whole length: every read of that root is held back, and
    // nothing waits on it.
    let held = hold_viewing();
    let (mut session, control) = session(ui::headless::fixture_runner_inputs);
    // The read is on its way: the shell is drawn from the session's readings, and a pass comes
    // back at once. Hundreds of other checks run beside this one, so one starved pass is no
    // read's wait: no pass may wait the daemon's thirty seconds.
    until(&mut session, &control, "the shell drawn", |session| {
        drawn(session)
    });
    let before = session.shell_work().map_or(0, |work| work.turns);
    let mut passes: Vec<Duration> = Vec::new();
    for _ in 0..5 {
        let began = Instant::now();
        session.step(Duration::from_millis(1)).expect("a pass");
        passes.push(began.elapsed());
    }
    assert!(
        passes
            .iter()
            .min()
            .is_some_and(|quick| *quick < Duration::from_secs(1)),
        "a pass comes back at once: {passes:?}"
    );
    assert!(
        passes
            .iter()
            .max()
            .is_some_and(|slow| *slow < Duration::from_secs(10)),
        "no pass waits the daemon's deadline: {passes:?}"
    );
    let after = session.shell_work().map_or(0, |work| work.turns);
    assert!(
        after > before,
        "the shell keeps turning: {before} to {after}"
    );
    // The shell keeps answering while its record is on its way: the screen it draws is built
    // from the readings the session has, never a stale frame held from before.
    assert!(
        drawn(&session),
        "the shell keeps drawing while its record is on its way: {:?}",
        words(&session)
    );
    // The read is on its way: the record does not answer, however many passes the daemon is
    // given; the answer finishes it only once it comes.
    for _ in 0..200 {
        session.step(Duration::from_millis(1)).expect("a pass");
    }
    assert!(
        !session.shell_record_answered(),
        "the record is on its way: kept {}, words {:?}",
        session.shell_record_kept(),
        words(&session)
    );
    held.release();
    until(&mut session, &control, "the record answered", |session| {
        session.shell_record_answered()
    });
}

#[test]
fn a_read_of_the_shells_record_that_fails_leaves_the_shell_drawn() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // Light and dark, as a person reads them: the light frame must be the lighter one.
    let light = shot_of_a_failed_record("shell-record-failed-light", light_inputs);
    let dark = shot_of_a_failed_record(
        "shell-record-failed-dark",
        ui::headless::fixture_runner_inputs,
    );
    assert!(
        luminance(&light) > luminance(&dark) + 20.0,
        "the light theme reaches the shell: {:.1} against {:.1}",
        luminance(&light),
        luminance(&dark)
    );
}

/// A session whose shell and windows wear the theme `presentation` makes, its own record the one
/// the device's daemon cannot serve: the screen it draws, kept as `name.png` where
/// `TL_SHELL_SHOTS` names.
fn shot_of_a_failed_record(
    name: &str,
    presentation: fn() -> ui::application::ComponentRunnerInputs,
) -> tilo_compositor::Screenshot {
    // The daemon cannot serve the record: every ask of it fails, and nothing waits.
    let _held = hold_shell_record_failing();
    let (mut session, control) = session(presentation);
    until(&mut session, &control, "the shell drawn", |session| {
        drawn(session)
    });
    // The failing read is answered as far as the session knows, and the roots it never made leave
    // the shell's own bar: nothing of the record is made.
    until(
        &mut session,
        &control,
        "the record answered as far as the session knows",
        |session| session.shell_record_answered(),
    );
    assert!(
        session.shell_control("Notifications").is_none(),
        "a failed read leaves the shell's own bar: {:?}",
        session.accessible_labels()
    );
    // A preference this device cannot read never takes the person's way out.
    assert!(
        session.notices().log().active().is_empty(),
        "a failed read raises no notice: {:?}",
        session.notices().log().active()
    );
    crate::common::shot(&mut session, name)
}

/// The light look a person's appearance makes, as a session's presentation: the failed state read
/// in the light theme, where the dark one is the fixture's own.
fn light_inputs() -> ui::application::ComponentRunnerInputs {
    ui::application::ComponentRunnerInputs {
        theme: tilo_ui_base::Theme::light(),
        ..ui::headless::fixture_runner_inputs()
    }
}

/// The mean luminance of a capture, 0 to 255: the theme a person reads is its light.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    reason = "a capture's own mean, over its pixels"
)]
fn luminance(shot: &tilo_compositor::Screenshot) -> f64 {
    let (mut sum, mut count) = (0.0_f64, 0.0_f64);
    for pixel in shot.rgba.chunks_exact(4) {
        let [r, g, b, ..] = pixel else { continue };
        sum += 0.2126 * f64::from(*r) + 0.7152 * f64::from(*g) + 0.0722 * f64::from(*b);
        count += 1.0;
    }
    sum / count.max(1.0)
}
