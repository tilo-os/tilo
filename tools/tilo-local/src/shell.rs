//! `cargo shell`: run the tilolang shell headlessly (`dist/dev/shell-run.sh`), or in a window
//! with `--window`, with the tree's apps installed and seeded.

use std::process::ExitCode;

use crate::{bash, repo_root, session};

const HELP: &str = "\
cargo shell: open the tilolang shell headlessly (lavapipe, no GPU, no window),
with the tree's apps installed and seeded, ready for `tilo-control` screenshots
and `tilo` actions.

Usage: cargo shell [OPTIONS]

Options:
  --no-build          reuse existing binaries (default when target/nested-session
                      is already built and --profile is omitted)
  --build             force rebuilding before starting
  --profile P         `nested` (optimised dev build) or `debug`
  --size WxH          headless output size in pixels (default: 1280x800)
  --scale S           headless output scale (default: 1)
  --no-apps           start without seeded apps
  --ready FILE        write {control, runtime, bin, mcp, pid} to FILE once up
  --agent-key FILE    admit an MCP client presenting FILE without a click
  --window            show the shell in a window on this Wayland desktop instead

Examples:
  cargo shell                                   # headless 1280x800 shell
  cargo shell --size 2560x1600 --scale 2        # headless HiDPI shell
  cargo shell --ready /tmp/shell-ready.json     # scripted startup
";

pub fn main(args: Vec<String>) -> Result<ExitCode, String> {
    if matches!(
        args.first().map(String::as_str),
        Some("-h" | "--help" | "help")
    ) {
        print!("{HELP}");
        return Ok(ExitCode::SUCCESS);
    }
    let repo = repo_root()?;
    let mut forwarded = Vec::with_capacity(args.len().saturating_add(3));
    let mut saw_profile = false;
    let mut saw_build_flag = false;
    let mut force_build = false;

    for arg in args {
        match arg.as_str() {
            "--build" => {
                saw_build_flag = true;
                force_build = true;
            }
            "--no-build" => {
                saw_build_flag = true;
                forwarded.push(arg);
            }
            "--profile" => {
                saw_profile = true;
                forwarded.push(arg);
            }
            _ => forwarded.push(arg),
        }
    }

    // If a staged nested-session build with provenance is already present and the caller didn't
    // explicitly ask for `--build` or `--profile debug`, reuse it so `cargo shell` starts fast.
    let nested = session::build_dir(&repo);
    if !saw_profile
        && nested.join("bin/tilo-session").is_file()
        && nested.join("bin/.tilo-build-provenance").is_file()
        && nested.join("thin-app/.tilo-build-provenance").is_file()
    {
        forwarded.insert(0, "nested".into());
        forwarded.insert(0, "--profile".into());
        if !saw_build_flag && !force_build {
            forwarded.insert(0, "--no-build".into());
        }
    }

    let status = bash()
        .arg(repo.join("dist/dev/shell-run.sh"))
        .args(&forwarded)
        .status()
        .map_err(|error| format!("dist/dev/shell-run.sh: {error}"))?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from))
}
