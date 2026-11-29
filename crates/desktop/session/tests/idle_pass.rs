//! An idle session waits: no pass runs while nothing changes, and no layout record is read.
//!
//! With the shell up and nothing typed, arriving or moving, the session's loop parks until
//! something does: a pass runs only for a deadline the session set itself or a change it was
//! woken for. It also reads no workspace's layout record again for what the shell already shows.
//! This runs the session's own loop over an idle second and counts the turns it took and the
//! records it read, so a follow that used to run every pass — the window in front, the windows'
//! records, the members' roster — shows here as work with nothing to do.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use tilo_compositor::OutputConfig;
use tilo_session::{AppSocket, Options, Session};

/// How long the shell is given to settle after it opens: the workspace's enrolment, the shell's
/// first frames and the session's own services finish first.
const SETTLE: Duration = Duration::from_secs(2);
/// The idle window the session's own loop is run over, with nothing typed and nothing arriving.
const WINDOW: Duration = Duration::from_secs(1);
/// The turns the loop may take in that second. The clocks of its own are long — the half minute
/// the model is looked for, the minute a reading is said again — so what turns it sooner is a
/// frame the live session brings; a session that follows, draws or asks with nothing changed
/// shows here as many more.
const TURNS: usize = 24;

/// A session as a computer starts one: a device daemon of its own holding the person's workspace,
/// the shell showing it, and the development apps' records kept where the daemon serves them.
fn session(root: &std::path::Path) -> Session {
    let mut session = crate::common::on_its_daemon_with(
        &[OutputConfig::new(
            "HEADLESS-1",
            crate::common::WIDTH,
            crate::common::HEIGHT,
        )],
        |device| Options {
            collab: true,
            state: Some(root.join("state")),
            services: crate::common::seeded_apps_of(device),
            asks: Some(tilo_service::asks::channel()),
            app_socket: AppSocket::At(root.join("app_wire.sock")),
            agent_socket: Some(root.join("agent.sock")),
            api_socket: Some(root.join("api.sock")),
            launches: Arc::new(tilo_session::Launches::default()),
            ..Options::default()
        },
    );
    // The shell shows its workspace, and the session's sockets and services are up with it.
    crate::common::wait_for(&mut session, "the workspace the shell shows", |session| {
        session.handle().read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
    });
    // The apps' records stand in the workspace the daemon serves before the shell reads them.
    crate::common::kept_in_workspace(&mut session);
    session
}

#[test]
fn an_idle_second_reads_no_layout_record_again() {
    tilo_test_env::in_own_process(
        module_path!(),
        "an_idle_second_reads_no_layout_record_again",
        || {
            let _settled = tilo_ui_base::motion::testing::settled();
            let root = crate::common::private_home();
            // The apps this computer installed, before its daemon starts: the daemon serves an
            // app's records from the package it reads there.
            crate::common::app_store();
            let mut session = session(root.path());
            let settling = Instant::now();
            while settling.elapsed() < SETTLE {
                session.step(Duration::from_millis(5)).expect("a frame");
            }
            let reads = session.layout_reads();
            // The session's own loop, as a login runs it: it waits for the next thing it is due
            // or is woken for, and the turns it takes over the window are counted from the frame
            // trace. One wake at the end of the window makes sure the loop looks at the stop it
            // is given even if nothing of its own is due in the second. It comes only once the
            // first turn has begun: a wake sent before the loop waits is spent, and a turn that
            // takes longer than the window on a loaded node would then leave it waiting for the
            // next thing it is due, which is no part of what this measures.
            let deadline = Instant::now() + WINDOW;
            let waker = session.compositor().waker();
            let (turns_began, first_turn) = std::sync::mpsc::channel();
            let backstop = std::thread::spawn(move || {
                if first_turn.recv().is_ok() {
                    std::thread::sleep(WINDOW + Duration::from_millis(200));
                    waker.wake_by_ref();
                }
            });
            let mut turns_began = Some(turns_began);
            session.compositor().record_frames();
            session
                .run(|_| {
                    if let Some(turns_began) = turns_began.take() {
                        let _ = turns_began.send(());
                    }
                    Instant::now() >= deadline
                })
                .expect("the session's loop runs");
            backstop.join().expect("the backstop wake");
            let turns = session.compositor().recorded_frames().len();
            eprintln!(
                "an idle second: {turns} turns, {} layout records read",
                session.layout_reads().saturating_sub(reads)
            );
            assert!(
                turns <= TURNS,
                "the loop took {turns} turns in an idle second, where at most {TURNS} are due"
            );
            assert_eq!(
                session.layout_reads(),
                reads,
                "an idle pass read a layout record again for what the shell already shows"
            );
        },
    );
}
