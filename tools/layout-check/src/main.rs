//! The layout check Tilo's own checks run over the apps in `apps/tl`
//! (`tools/ci/layout-check.sh`), with what their windows stand on registered first: the sample
//! data of the outside services the Mail and Tube apps read, and the session's settings service
//! ([`tilo_layout_check::register`]). It reads the apps from this repository and stays here; the
//! published `tilolang` has no `layout-check`.
//!
//!   tilo-layout-check [DIR]... [OPTION]... (`--help` lists them)

use std::process::ExitCode;

fn main() -> ExitCode {
    if let Err(error) = tilolang_cli::load_checkout_stdlib() {
        eprintln!("tilo-layout-check: {error}");
        return ExitCode::FAILURE;
    }
    tilo_layout_check::register();
    let args: Vec<String> = std::env::args().skip(1).collect();
    tilolang_cli::layout_check::command::run(&args)
}
