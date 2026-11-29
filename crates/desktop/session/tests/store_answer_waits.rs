//! A read of the shell's own record the device's daemon has not answered yet.
//!
//! The store answers a read it has not answered as on its way, never as a failure: the views
//! that read it draw the toolkit's waiting state, and draw the answer on the pass after it comes,
//! with nothing pressed in between. The pass that asked goes on at once either way.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::time::Duration;

use tilo_compositor::OutputConfig;
use tilo_session::{Options, Session};
use tilo_session_client::daemon_documents::holds;

/// The shell's screen, as its display names it.
const OUTPUT: &str = "HEADLESS-1";
/// The app the shell's own record is kept by.
const SHELL: &str = "so.tilo.shell";
/// One display's refresh: how often the test asks the session for its next frame.
const REFRESH: Duration = Duration::from_millis(16);

/// The device's daemon, holding back every read of the shell's own record that its screen draws:
/// the style the shell's root view reads of it, which no other step of the session asks for.
fn hold_shell_reads() -> holds::Hold {
    holds::hold(|call| {
        let runtime_collab::wire::shell::ShellCall::Resources { app, command, .. } = call else {
            return false;
        };
        app == SHELL && command.contains("\"Get\"") && command.contains("Viewing")
    })
}

/// A headless session on this computer's daemon, its shell the whole screen.
fn session() -> Session {
    crate::common::on_its_daemon(
        &[OutputConfig::new(
            OUTPUT,
            crate::common::WIDTH,
            crate::common::HEIGHT,
        )],
        Options::default(),
    )
}

/// Whether the shell shows a widget of `kind` anywhere now: the toolkit's waiting state is a
/// skeleton, and nothing else the shell draws is one. A widget is named by its own name or by the
/// package's (`Skeleton`, `ui.Skeleton`).
fn shows(session: &Session, kind: &str) -> bool {
    fn walk(node: &ui::composition::Composed, kind: &str) -> bool {
        let named = node.widget == kind
            || node
                .widget
                .strip_suffix(kind)
                .is_some_and(|prefix| prefix == "ui.");
        named || node.children.iter().any(|child| walk(child, kind))
    }
    session
        .shell_composition(OUTPUT)
        .is_some_and(|composition| walk(&composition.root, kind))
}

/// Step the session a frame at a time, as its loop runs with nothing of the person's arriving.
fn frame(session: &mut Session) {
    session.settle_services();
    session.step(REFRESH).expect("a pass");
}

#[test]
fn a_read_the_device_has_not_answered_leaves_the_shell_waiting_and_is_drawn_when_it_comes() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let held = hold_shell_reads();
    let mut session = session();
    // The read is on its way: the views that read the record draw their waiting state, and no
    // view failed (a view that fails stops a debug build).
    crate::common::wait_for(&mut session, "the shell waiting on its record", |session| {
        frame(session);
        shows(session, "Skeleton").then_some(())
    });
    // The daemon answers. Nothing of the person's arrives: the shell runs again on the answer and
    // draws the screen it read, with its bar and the launcher it keeps.
    held.release();
    crate::common::wait_for(
        &mut session,
        "the shell drawn once its record answered",
        |session| {
            frame(session);
            (!shows(session, "Skeleton")
                && crate::common::on_screen_at(
                    session,
                    "Open an app",
                    crate::common::WIDTH,
                    crate::common::HEIGHT,
                )
                .is_some())
            .then_some(())
        },
    );
}
