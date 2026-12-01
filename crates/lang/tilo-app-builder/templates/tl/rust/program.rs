//! The package, run on this machine: `cargo run` opens its window, with this crate's Rust linked
//! into the program instead of built for wasm. The window, the tally's history and undo, and the
//! actions agents call are the package's own, as on every device: `tilolang build` and `tilolang
//! package` publish the same package, with the crate built for wasm.
//!
//! `cargo run -- --shots shots/` pictures the package's scenarios instead, and `cargo run --
//! --data-dir DIR` keeps the tally in `DIR` from one run to the next.

fn main() -> std::process::ExitCode {
    tilolang_process::window::rust_app::run(
        concat!(env!("CARGO_MANIFEST_DIR"), "/.."),
        tally_rust::tally::SURFACE,
        tally_rust::tally::Answers,
    )
}
