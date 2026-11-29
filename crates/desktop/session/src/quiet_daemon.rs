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
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, PoisonError};

use runtime_collab::wire::shell::ShellCall;
use runtime_collab::wire::{Call, FRAMING, HostFrame, Operation};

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
    /// The session's ids of the calls asked while they went unanswered.
    asked: HashSet<u64>,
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

        // The session's calls, each passed on to the daemon as it was framed; a call the test
        // names is noted, so its answer is kept back.
        let (mut asks, mut asked, noting) = (
            relay,
            to_daemon.try_clone().expect("the daemon's end"),
            Arc::clone(&state),
        );
        std::thread::Builder::new()
            .name("quiet-daemon-asks".into())
            .spawn(move || {
                while let Ok(Some(frame)) = FRAMING.read(&mut asks) {
                    if let Ok(call) = tilo_failure::ignored!(
                        "a frame that does not read as a call is passed on as it came",
                        wire_frame::decode_value::<Call>(&frame)
                    ) {
                        note(&noting, &call);
                    }
                    if FRAMING.write(&mut asked, &frame).is_err() {
                        return;
                    }
                }
            })
            .expect("the relay's thread starts");

        // The daemon's frames, each passed on to the session as it was framed, but for the
        // answers to the calls noted above: those wait for the test.
        let (mut answers, answering, keeping) =
            (to_daemon, Arc::clone(&to_session), Arc::clone(&state));
        std::thread::Builder::new()
            .name("quiet-daemon-answers".into())
            .spawn(move || {
                while let Ok(Some(frame)) = FRAMING.read(&mut answers) {
                    let answered = match tilo_failure::ignored!(
                        "a frame that does not read as an answer is passed on as it came",
                        wire_frame::decode_value::<HostFrame>(&frame)
                    ) {
                        Ok(HostFrame::Reply { id, .. }) => Some(id),
                        _ => None,
                    };
                    if answered.is_some_and(|id| keep_back(&keeping, id, &frame)) {
                        continue;
                    }
                    let written = FRAMING.write(
                        &mut *answering.lock().unwrap_or_else(PoisonError::into_inner),
                        &frame,
                    );
                    if written.is_err() {
                        return;
                    }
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
            if FRAMING.write(&mut *session, &frame).is_err() {
                return;
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Quiet> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Note `call` as one whose answer is kept back, when the test names it.
fn note(state: &Mutex<Quiet>, call: &Call) {
    let mut quiet = state.lock().unwrap_or_else(PoisonError::into_inner);
    let named = match (&quiet.unanswered, &call.request) {
        (Some(unanswered), Operation::Shell(shell)) => unanswered(shell),
        _ => false,
    };
    if named {
        quiet.asked.insert(call.id);
        quiet.count = quiet.count.saturating_add(1);
    }
}

/// Keep back `frame`, the daemon's answer to the call `id`, when that call was asked while it went
/// unanswered. Whether it was.
fn keep_back(state: &Mutex<Quiet>, id: u64, frame: &[u8]) -> bool {
    let mut quiet = state.lock().unwrap_or_else(PoisonError::into_inner);
    if !quiet.asked.remove(&id) {
        return false;
    }
    quiet.kept.push(frame.to_vec());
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
