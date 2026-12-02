//! The cores a run may use.
//!
//! Sizing a pool by the CPUs a process sees (`std::thread::available_parallelism`) sizes it by the
//! machine, not by the job: a build server gives a job a share of its cores, and a pool of the
//! machine's CPUs then keeps far more busy than the job was granted, starving every other job on
//! the machine. A layout check hands its work to as many threads as its scenario has units, and a
//! job granted a tenth of a machine that starts a tenth of a machine's threads takes a tenth of
//! the whole machine's time from everyone else.
//!
//! The server that runs a job says its share the same way cargo and every test harness read it:
//! `RUST_TEST_THREADS` and `NEXTEST_TEST_THREADS` on every job, and `CARGO_BUILD_JOBS`,
//! `RAYON_NUM_THREADS`, `TOKIO_WORKER_THREADS`, `MOLD_JOBS`, `GOMAXPROCS` and `OMP_NUM_THREADS` on
//! one that runs no compile graph. The smallest of those a job was given is its width; unset (a
//! machine running the tool by hand) leaves the machine's own parallelism.

use std::num::NonZeroUsize;

/// The variables through which a job is told the width it was granted.
const WIDTH_VARS: [&str; 8] = [
    "CARGO_BUILD_JOBS",
    "RUST_TEST_THREADS",
    "NEXTEST_TEST_THREADS",
    "RAYON_NUM_THREADS",
    "MOLD_JOBS",
    "GOMAXPROCS",
    "OMP_NUM_THREADS",
    "TOKIO_WORKER_THREADS",
];

/// The cores this run may keep busy: the narrowest width its environment names, else the
/// machine's parallelism.
#[must_use]
pub fn granted() -> usize {
    narrowest(WIDTH_VARS.iter().filter_map(|var| std::env::var(var).ok())).unwrap_or_else(machine)
}

/// The machine's own parallelism.
#[must_use]
pub fn machine() -> usize {
    std::thread::available_parallelism().map_or(1, NonZeroUsize::get)
}

/// The narrowest of the widths `values` name, if any names one: a value that is not a positive
/// number is not a width and is skipped, so a stray setting cannot make a run start no worker.
fn narrowest(values: impl IntoIterator<Item = String>) -> Option<usize> {
    values
        .into_iter()
        .filter_map(|value| value.trim().parse::<usize>().ok())
        .filter(|width| *width > 0)
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_narrowest_width_among_the_variables_wins() {
        let widths = ["8", " 4 ", "not a number", "0", "12"].map(str::to_owned);
        assert_eq!(narrowest(widths), Some(4));
    }

    #[test]
    fn no_width_leaves_the_machine_to_size_the_pool() {
        assert_eq!(narrowest(std::iter::empty()), None);
        assert_eq!(
            narrowest(["0", "", "  ", "-3", "x"].map(str::to_owned)),
            None
        );
    }
}
