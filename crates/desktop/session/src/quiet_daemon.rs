//! A device's daemon that does not answer: the session's shell link to a [`TestDaemon`], carried
//! through a relay that keeps back the daemon's answers to the calls a test names, until the test
//! lets them through. What a busy or stuck daemon looks like from the session, with the daemon
//! itself unchanged: every call still reaches it, and what it answers is what the session reads
//! once the test lets it.
//!
//! The session's own ask gives up after its deadline as it does against a real daemon
//! ([`crate::Options::daemon_answers_within`] shortens it for a test), so a test sees both the
//! session going on while it waits and what it shows once it stops waiting.

// A fixture only tests compile.
#![cfg(all(any(test, feature = "test-support"), target_os = "linux"))]
#![allow(
    clippy::expect_used,
    reason = "a relay that cannot start is its test's failure"
)]

use std::collections::HashSet;
use std::io::{BufRead as _, Write as _};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, PoisonError};

use runtime_collab::wire::shell::{SHELL_ACTIONS, ShellCall, call_of};
use tilo_actions::InvocationId;
use tilo_actions::remote::{InvokeArgument, RemoteActionFrame, RemoteActionMessage};

use crate::daemon_fixture::TestDaemon;

/// Which of the session's calls go unanswered.
type Unanswered = Box<dyn Fn(&ShellCall) -> bool + Send>;

/// The relay between the session and its daemon, as the test steers it.
pub struct QuietDaemon {
    state: Arc<Mutex<Quiet>>,
    /// The session's end of the relay, written by both the relay and [`Self::answer`].
    to_session: Arc<Mutex<UnixStream>>,
}

#[derive(Default)]
struct Quiet {
    /// The calls that go unanswered from now on: `None` while every call is answered.
    unanswered: Option<Unanswered>,
    /// The session's calls asked while they went unanswered.
    asked: HashSet<InvocationId>,
    /// The daemon's answers to those calls, each as it framed it, in the order it gave them.
    kept: Vec<Vec<u8>>,
    /// How many calls went unanswered in all.
    count: usize,
}

impl QuietDaemon {
    /// A shell link to `daemon` for a session to take ([`crate::Options::shell_link`]), carried
    /// through a relay that answers every call until the test says otherwise.
    ///
    /// # Panics
    /// The relay could not be made: the test cannot go on.
    #[must_use]
    pub fn link(daemon: &TestDaemon) -> (Self, std::os::fd::OwnedFd) {
        let (session, relay) = UnixStream::pair().expect("a socket pair for the relay");
        let to_daemon = UnixStream::from(daemon.shell_link());
        let state: Arc<Mutex<Quiet>> = Arc::default();
        let to_session = Arc::new(Mutex::new(relay.try_clone().expect("the relay's end")));

        // The session's frames, each passed on to the daemon as it was written; a call the test
        // names is noted, so its answer is kept back.
        let (asks, mut asked, noting) = (
            relay,
            to_daemon.try_clone().expect("the daemon's end"),
            Arc::clone(&state),
        );
        std::thread::Builder::new()
            .name("quiet-daemon-asks".into())
            .spawn(move || {
                let mut asks = std::io::BufReader::new(asks);
                let mut line = Vec::new();
                while matches!(asks.read_until(b'\n', &mut line), Ok(read) if read > 0) {
                    note(&noting, &line);
                    if asked.write_all(&line).is_err() {
                        return;
                    }
                    line.clear();
                }
            })
            .expect("the relay's thread starts");

        // The daemon's frames, each passed on to the session as it was written, but for the
        // answers to the calls noted above: those wait for the test.
        let (answers, answering, keeping) =
            (to_daemon, Arc::clone(&to_session), Arc::clone(&state));
        std::thread::Builder::new()
            .name("quiet-daemon-answers".into())
            .spawn(move || {
                let mut answers = std::io::BufReader::new(answers);
                let mut line = Vec::new();
                while matches!(answers.read_until(b'\n', &mut line), Ok(read) if read > 0) {
                    if !keep_back(&keeping, &line) {
                        let written = answering
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .write_all(&line);
                        if written.is_err() {
                            return;
                        }
                    }
                    line.clear();
                }
            })
            .expect("the relay's thread starts");

        (Self { state, to_session }, session.into())
    }

    /// From now on the daemon's answers to the calls `which` names are kept back.
    pub fn quiet_on(&self, which: impl Fn(&ShellCall) -> bool + Send + 'static) {
        self.lock().unanswered = Some(Box::new(which));
    }

    /// From now on the daemon's answer to every call is kept back.
    pub fn quiet(&self) {
        self.quiet_on(|_| true);
    }

    /// How many calls went unanswered since the link was made.
    #[must_use]
    pub fn unanswered(&self) -> usize {
        self.lock().count
    }

    /// Let through every answer kept back, in the order the daemon gave them, and answer every
    /// call from now on.
    pub fn answer(&self) {
        // The session's end is taken before the state, as the relay takes them, so an answer the
        // daemon gives meanwhile is written after the ones kept back.
        let mut session = self
            .to_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let kept = {
            let mut quiet = self.lock();
            quiet.unanswered = None;
            quiet.asked.clear();
            std::mem::take(&mut quiet.kept)
        };
        for frame in kept {
            if session.write_all(&frame).is_err() {
                return;
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Quiet> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The frame `line` carries, where it reads as one.
fn frame_of(line: &[u8]) -> Option<RemoteActionFrame> {
    tilo_failure::ignored!(
        "a line that does not read as a frame is passed on as it came",
        RemoteActionFrame::decode(line.strip_suffix(b"\n").unwrap_or(line))
    )
    .ok()
}

/// Note the call `line` asks as one whose answer is kept back, when the test names it.
fn note(state: &Mutex<Quiet>, line: &[u8]) {
    let Some(RemoteActionMessage::Invoke(request)) = frame_of(line).map(|frame| frame.message)
    else {
        return;
    };
    if request.target.provider != SHELL_ACTIONS {
        return;
    }
    let input = match request.argument {
        InvokeArgument::Json(input) => input,
        _ => serde_json::Map::new(),
    };
    let Ok(call) = call_of(&request.target.address.action, input) else {
        return;
    };
    let mut quiet = state.lock().unwrap_or_else(PoisonError::into_inner);
    if quiet
        .unanswered
        .as_ref()
        .is_some_and(|unanswered| unanswered(&call))
    {
        quiet.asked.insert(request.invocation);
        quiet.count = quiet.count.saturating_add(1);
    }
}

/// Keep back `line`, the daemon's answer to a call, when that call was asked while it went
/// unanswered. Whether it was.
fn keep_back(state: &Mutex<Quiet>, line: &[u8]) -> bool {
    let Some(RemoteActionMessage::Receipt(receipt)) = frame_of(line).map(|frame| frame.message)
    else {
        return false;
    };
    let mut quiet = state.lock().unwrap_or_else(PoisonError::into_inner);
    if !quiet.asked.remove(&receipt.invocation) {
        return false;
    }
    quiet.kept.push(line.to_vec());
    true
}

/// Whether `call` is a resource command of the person's settings: what the session's settings
/// read, write and take back in the store.
#[must_use]
pub fn settings_command(call: &ShellCall) -> bool {
    matches!(
        call,
        ShellCall::Resources { app, .. } if app == settings_store::workspace::SURFACE_APP
    )
}
