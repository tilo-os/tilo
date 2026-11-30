//! CPU instructions of the session's share of an app's open. A test job shares its node, so an
//! open's wall time there mostly measures how long the session waited for a core; the work the
//! session does for an open is what a loaded machine makes it wait for twice, and instructions are
//! the same on any machine at any load.
//!
//! Run with:
//!
//!     cargo bench -p tilo-session --bench open
//!
//! (callgrind, and the `iai-callgrind-runner` of the version this crate pins, on the path.) Each
//! benchmark's fixture is built outside what is counted.

#![expect(
    clippy::exit,
    reason = "iai-callgrind's generated main propagates benchmark child status with process::exit"
)]

use iai_callgrind::{library_benchmark, library_benchmark_group, main};
use std::hint::black_box;
use tilo_session::shell::part::bench::ShellAtRest;

/// The shipped shell at rest with two windows: what a person's session shows when they open an
/// app.
fn shell_at_rest() -> ShellAtRest {
    ShellAtRest::new()
}

// The frames the shell draws once the session publishes the window an open just mapped: the
// shell's share of the turn between a window's map and its first presented frame.
#[library_benchmark]
#[bench::two_windows(shell_at_rest())]
fn shell_places_a_mapped_window(mut shell: ShellAtRest) -> (usize, ShellAtRest) {
    let frames = black_box(shell.place_window());
    (frames, shell)
}

/// The shipped shell as a session that just started shows it, with no window open yet.
fn shell_with_no_window() -> ShellAtRest {
    ShellAtRest::empty()
}

// The frames the shell draws for the first window of a session: the open a person makes first,
// and the one every open-time test measures.
#[library_benchmark]
#[bench::no_windows(shell_with_no_window())]
fn shell_places_the_first_window(mut shell: ShellAtRest) -> (usize, ShellAtRest) {
    let frames = black_box(shell.place_window());
    (frames, shell)
}

// A frame of the shell at rest, which every pass of the session's loop asks of it, an open's
// passes included.
#[library_benchmark]
#[bench::two_windows(shell_at_rest())]
fn shell_frame_at_rest(mut shell: ShellAtRest) -> (bool, ShellAtRest) {
    let drew = black_box(shell.idle_frame());
    (drew, shell)
}

library_benchmark_group!(
    name = shell;
    benchmarks = shell_places_a_mapped_window, shell_places_the_first_window, shell_frame_at_rest
);

main!(library_benchmark_groups = shell);
