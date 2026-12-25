//! `tilolang`: the one command an app's author types, for an app written in tilolang (a package:
//! a directory of `.tl` files) and for one written in Rust (a Cargo package on the `tilo-app`
//! crate) alike.
//!
//! Two halves answer it. This file's answers what only a package has (`profile`, `repl`,
//! the compiler's `fmt` and `ids`) and `describe`; [`cli`] answers what only a
//! Rust app has (`new`, `add`, `test`, `shot`, the platforms' builds, ...) and what every app shares
//! (`guide`, `keys`, `publish`, ...). A command both have (`build`, `package`, `run`, `dev`,
//! `check`) goes by the app it is given: a directory holding `.tl` files is a package, any other
//! is in a Rust app, which [`cli`] finds from there up to its `Cargo.toml`.

mod cli;

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tilolang_cli::dev::{self, DevOptions};
use tilolang_cli::package::{self, BuildOptions};
#[cfg(feature = "window")]
use tilolang_cli::profile::{self, ProfileOptions};
use tilolang_cli::repl::{self, ReplOptions};
use tilolang_cli::run::{self, RunOptions};

/// What each command the tilolang half answers takes, as `tilolang VERB --help` prints it.
const USAGE: &[(&str, &str)] = &[
    (
        "build",
        "\
  tilolang build|package [DIR] [--search DIR]... [--out DIR] [--identity FILE]
                         [--tilo-runtime tilo-runtime/<release>] [--tilolang-runtime tilolang/<version>]
                         [--version V] [--locked] [--dev]
      compile the package in DIR (default: .) and the packages it uses, and write each as a
      signed Tilo app: OUT/<name>.tapp (default OUT: DIR/target). --tilolang-runtime names the
      tilolang runtime it runs on in place of the one this tool builds for. A build writes a package's
      ids lock and source catalogue when its sources changed them; --locked refuses instead,
      as a check does, so it builds only what is committed.
      --dev stages the package instead as this device's development build of it, in
      OUT/dev/<name>, compiled as the id the device installs it under: install it with
      `app install OUT/dev/<name> --dev`.",
    ),
    (
        "run",
        "\
  tilolang run [DIR] [--search DIR]... [--headless] [--software] [--state DIR]
               [--repo DIR]
      build the package, install it into a locally built nested Tilo session
      (dist/dev/nested-session-build.sh target/nested-session) and open it there; from then on
      as `tilolang dev`. Needs a Tilo checkout: DIR's, the current directory's, --repo's or
      $TILO_REPO's. --software renders with lavapipe only and never opens this machine's
      GPU.",
    ),
    (
        "dev",
        "\
  tilolang dev [DIR] [--search DIR]... [--headless] [--software] [--state DIR] [--repo DIR]
  tilolang dev [DIR] --session SESSION [--search DIR]... [--repo DIR]
      develop the package in a Tilo session: the one the tool starts, or the one --session names
      (its --ready file, runtime directory, control socket or state directory). Every saved .tl
      file is compiled and installed as this device's own development build by the session's
      daemon, without a publisher key, and taken over by the app with its state: the same window,
      its records, scroll and selection. A compile error is printed and the app keeps running.
      Without --session the tool starts the session, and --headless (no window), --software
      (lavapipe only) and --state DIR (the session's identity, apps and workspace) are its.
      Needs a Tilo checkout: DIR's, the current directory's, --repo's or $TILO_REPO's. See
      docs/tilolang-dev.md.",
    ),
    (
        "shot",
        "\
  tilolang shot [DIR] [--search DIR]... [--viewport WxH]... [--scenario NAME] [--theme NAME]...
                [-o|--output DIR]
      picture the package in DIR (default: .) as a person sees it: each of its scenarios' windows
      at each --viewport (default 390x844 and 1280x800), in light and dark for each --theme
      (default: stock). Custom sizes preview the staged scenario at 1 to 8192 pixels per side.
      Pictures are written as PNGs to OUTPUT/<W>x<H>/ (default OUTPUT: DIR/target/shots). --scenario
      pictures that scenario alone. A package anywhere is pictured the same way, its Rust (`rust:`)
      built first as a build builds it.",
    ),
    (
        "profile",
        "\
  tilolang profile [DIR] [--search DIR]... [--scenario NAME] [--seed N] [--size WxH] [--scale S]
                   [--root NAME] [--then INTERACTION]... [--times]
      count what the app in DIR (default: .) costs to open and to use, in the language's own
      terms: each unit of its code by source line, with the calls it ran, the fuel it spent and
      what it read from the host, sorted by fuel. --seed N opens a workspace of N items (as
      `tilolang bench` seeds one); --scenario stages that scenario of the app (the app's first
      by default); --then runs an interaction after the app is open and counts that alone:
      key:Tab, click:X,Y, type:TEXT, scroll:DX,DY, press:NAME (a click on the widget the window
      names so), drag:X0,Y0,X1,Y1 or hover:X,Y (the pointer moved there), in logical pixels,
      or resize:WxH (the window resized, as maximizing it does).
      --size is the window's size (default 1280x800), --scale the display's scale (default 1;
      1.25 or 2 as a laptop's panel), --root the layer of a package with more
      than one root. The counts are the same
      on any machine at any load; --times adds what each step took in the framework's named
      scopes, which depends on the machine.",
    ),
    (
        "describe",
        "\
  tilolang describe [DIR] [--search DIR]... [--fleet] [--write|--check]
      print what the app in DIR publishes as tilolang: its resources' types, enums and actions,
      a native app (its committed surface.toml) and a tilolang package alike
      --fleet prints it as the catalogue fleet reads it instead (JSON): the id, name, category,
      tag line, other-language names and keywords, the kinds of record it declares, the actions
      it offers while closed and the surface it ships, or null for a package that declares no app
      --write writes the app in DIR's catalogue entry beside it instead, as fleet.json, or every
      app's when DIR is the root of a checkout (with apps/), and --check says whether the
      committed one is current",
    ),
    (
        "repl",
        "\
  tilolang repl [--workspace NAME] [--key-file FILE] [--color always|never]
  tilolang repl --session [SESSION] [--workspace NAME] [--color always|never]
      tilolang typed in one of your workspaces, as you: the one this computer's Tilo login is
      in, or NAME, or the one you pick when your key reaches several. Sign in first with
      `tilo login` (or act as a key file). With --session, work in
      a nested session open on this computer instead (dist/dev/nested-session.sh): the
      only one, the one you pick, or SESSION (its state directory, --ready file, runtime
      directory or control socket). Each entry is a program
      run as one step: lets are kept, refs (n3) name what answers showed, `undo` takes a
      step back.",
    ),
    (
        "check|fmt|ids",
        "\
  tilolang check|fmt|ids [DIR] [--json] [--watch] [--write-ids] [--checkout DIR] [--path DIR]... [--check] [--rename OLD NEW] [--help]
      the package's errors, its canonical form and its ids lock (check, fmt, ids); `use` also
      finds native apps and the platform's packages in --path",
    ),
    (
        "catalogue",
        "\
  tilolang catalogue [DIR] [--path DIR]...
      print the source catalogue the build writes from the package's sources: every word it shows
      in its source language, under the key its translations use, with the doc line saying what
      each is for. Nothing is written.",
    ),
];

/// The commands only a package has: this half answers them whatever the directory holds.
const PACKAGE_COMMANDS: [&str; 6] = ["describe", "profile", "repl", "fmt", "ids", "catalogue"];

/// The commands a package and a Rust app both have, each its own way: the app named decides.
const SHARED_COMMANDS: [&str; 6] = ["build", "package", "run", "dev", "check", "shot"];

/// How `tilolang --help` lists the commands: a heading, then each command with a line of what it
/// does. A command of [`cli`]'s that no group names is listed with the Rust apps, in its order,
/// with its own line; a line here is for a command [`cli`] does not have, or says what it does
/// for both kinds of app.
const GROUPS: &[(&str, &[(&str, &str)])] = &[
    (
        "Every app",
        &[
            ("guide", ""),
            ("examples", ""),
            (
                "check",
                "A package's errors; a Rust app's lints, structure, tests and audited scenarios.",
            ),
            (
                "dev",
                "Run the app and take every saved change into the running window, with its state.",
            ),
            (
                "run",
                "A package in a nested Tilo session; a Rust app natively or for a --target.",
            ),
            (
                "build",
                "A package into a signed .tapp; a Rust app into its artifact for a --target.",
            ),
            (
                "package",
                "Build, sign and verify the installable package (.tapp).",
            ),
            (
                "describe",
                "Print the resources' types, enums and actions an app publishes, as tilolang.",
            ),
            (
                "shot",
                "Picture the app: a package's scenarios at each size, in light and dark.",
            ),
            ("keys", ""),
            ("apply", ""),
            ("publish", ""),
            ("push", ""),
        ],
    ),
    (
        "tilolang packages",
        &[
            (
                "profile",
                "Count what the app costs to open and to use, by source line, calls and fuel.",
            ),
            ("repl", "Type tilolang in one of your workspaces, as you."),
            ("fmt", "Write the package in its canonical form."),
            ("ids", "Check or write the package's ids lock (app.ids)."),
            (
                "catalogue",
                "Print the source catalogue the build writes from the package's sources.",
            ),
        ],
    ),
    ("Rust apps", &[]),
];

fn main() -> ExitCode {
    // Settings this process's host installed none of are what the profile's session left
    // for processes outside it.
    settings_store::register_outside();
    // `dev` runs this binary again as the compiler's wrapper and as the linker (a Rust app's hot
    // reload): those runs are not command lines.
    tilo_app_builder::run_as_build_tool_if_requested();
    let argv: Vec<OsString> = std::env::args_os().collect();
    let verb = argv
        .get(1)
        .and_then(|verb| verb.to_str())
        .unwrap_or("--help");
    // What follows `--` is the app's own (`tilolang run -- --help`), never this command's.
    let asks_help = |args: &[OsString]| {
        args.iter()
            .take_while(|arg| *arg != "--")
            .any(|arg| arg == "--help" || arg == "-h")
    };
    match verb {
        "-h" | "--help" => {
            print!("{}", overview());
            ExitCode::SUCCESS
        }
        // `tilolang help VERB` is `tilolang VERB --help`.
        "help" => match argv.get(2) {
            None => {
                print!("{}", overview());
                ExitCode::SUCCESS
            }
            Some(asked) => {
                let mut again = vec![argv.first().cloned().unwrap_or_default(), asked.clone()];
                again.push("--help".into());
                dispatch(asked.to_str().unwrap_or_default(), again, true)
            }
        },
        _ => {
            let help = asks_help(argv.get(2..).unwrap_or_default());
            dispatch(verb, argv.clone(), help)
        }
    }
}

/// Hand `argv` (`verb` its first argument after the program's name) to the half that answers it.
fn dispatch(verb: &str, argv: Vec<OsString>, help: bool) -> ExitCode {
    let shared = SHARED_COMMANDS.contains(&verb);
    if !(PACKAGE_COMMANDS.contains(&verb) || shared) {
        return cli::main(argv);
    }
    let words: Vec<String> = match argv
        .into_iter()
        .skip(1)
        .map(OsString::into_string)
        .collect()
    {
        Ok(words) => words,
        Err(arg) => {
            eprintln!("tilolang: {} is not UTF-8 text", arg.display());
            return ExitCode::from(2);
        }
    };
    if help && shared {
        // Both halves' flags: the package's first, then clap's own help for a Rust app.
        println!(
            "For a tilolang package (a directory of .tl files):\n{}\n\nFor a Rust app:",
            usage(verb)
        );
        let _ = std::io::stdout().flush();
        return cli::main(
            std::iter::once("tilolang".to_owned())
                .chain(words)
                .map(OsString::from)
                .collect(),
        );
    }
    if help && !matches!(verb, "fmt" | "ids") {
        println!("{}", usage(verb));
        return ExitCode::SUCCESS;
    }
    if shared && !names_package(words.get(1..).unwrap_or_default()) {
        return cli::main(
            std::iter::once("tilolang".to_owned())
                .chain(words)
                .map(OsString::from)
                .collect(),
        );
    }
    // `check --lint`: the lints of any app, a package's code type-checked or a Rust app's
    // contract read, answered by the half that knows both. A package's own `check` builds it.
    if verb == "check"
        && words
            .get(1..)
            .unwrap_or_default()
            .iter()
            .any(|word| word == "--lint")
    {
        return cli::main(
            std::iter::once("tilolang".to_owned())
                .chain(words)
                .map(OsString::from)
                .collect(),
        );
    }
    tilolang_command(&words)
}

/// Whether the app a command line of a shared command names is a package: its directory (the
/// first argument that is no flag nor a flag's value, else the working directory) holds `.tl`
/// files. A Rust app's command line reads the same way: no flag of its names a package.
fn names_package(args: &[String]) -> bool {
    const VALUE_FLAGS: [&str; 16] = [
        "--search",
        "-o",
        "--viewport",
        "--scenario",
        "--theme",
        "--output",
        "--path",
        "--out",
        "--identity",
        "--tilo-runtime",
        "--tilolang-runtime",
        "--version",
        "--state",
        "--repo",
        "--session",
        "--allow",
    ];
    let mut dir = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--rename" {
            iter.nth(1);
        } else if VALUE_FLAGS.contains(&arg.as_str()) {
            iter.next();
        } else if !arg.starts_with('-') {
            dir = Some(arg.as_str());
            break;
        }
    }
    is_package(Path::new(dir.unwrap_or(".")))
}

/// Whether `dir` is a tilolang package: a directory with `.tl` files directly in it.
fn is_package(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext == tilolang::source::EXTENSION)
                && entry.file_type().is_ok_and(|kind| kind.is_file())
        })
    })
}

/// `tilolang --help`: what the command is for, and every command of both halves by group.
fn overview() -> String {
    let rust: Vec<(String, String)> = cli::commands();
    let about = |name: &str| {
        rust.iter()
            .find(|(command, _)| command == name)
            .map(|(_, about)| about.clone())
            .unwrap_or_default()
    };
    let listed: Vec<&str> = GROUPS
        .iter()
        .flat_map(|(_, commands)| commands.iter().map(|(name, _)| *name))
        .collect();
    let mut text = String::from(
        "tilolang: write a Tilo app, run it while you work on it, check, package and publish it.\n\n\
         An app is written in tilolang (a package: a directory of .tl files), in Rust (a Cargo\n\
         package), or in both: a package can carry Rust parts, `rust:` (a crate built to wasm\n\
         that runs in the package's sandbox) and `native:` (a program of its own on the\n\
         device). A command given an app reads which from its directory (default: the working\n\
         directory): one holding .tl files is a package; any other is a Rust app, found from\n\
         there up to its Cargo.toml.\n\n\
         usage: tilolang [--json] <COMMAND> [ARGS]...\n",
    );
    for (heading, commands) in GROUPS {
        let mut rows: Vec<(String, String)> = commands
            .iter()
            .map(|(name, line)| {
                let line = if line.is_empty() {
                    about(name)
                } else {
                    (*line).to_owned()
                };
                ((*name).to_owned(), line)
            })
            .collect();
        if commands.is_empty() {
            rows = rust
                .iter()
                .filter(|(name, _)| !listed.contains(&name.as_str()))
                .cloned()
                .collect();
        }
        let _ = write!(text, "\n{heading}:\n");
        for (name, line) in rows {
            let _ = writeln!(text, "  {name:<13} {line}");
        }
    }
    text.push_str(
        "\n`tilolang <COMMAND> --help` tells what one command takes; `tilolang guide` lists short\n\
         workflows. --json (Rust apps' commands, and `guide`, `keys`, `publish`, ...) writes one JSON\n\
         document of the result to stdout.\n",
    );
    text
}

/// The usage of `verb`'s tilolang half: its section of [`USAGE`].
fn usage(verb: &str) -> &'static str {
    let verb = match verb {
        "package" => "build",
        "check" | "fmt" | "ids" => "check|fmt|ids",
        other => other,
    };
    USAGE
        .iter()
        .find(|(name, _)| *name == verb)
        .map_or("", |(_, text)| *text)
}

/// Run a command line of the tilolang half (`args`: the verb first).
fn tilolang_command(args: &[String]) -> ExitCode {
    if let Err(error) = tilolang_cli::load_checkout_stdlib() {
        eprintln!("tilolang: {error}");
        return ExitCode::FAILURE;
    }
    let rest = args.get(1..).unwrap_or_default();
    // A window sets its text in Tilo's fonts: prepared once on this machine before the first.
    if matches!(args.first().map(String::as_str), Some("run" | "dev"))
        && let Err(error) = tilolang_cli::fonts::ensure()
    {
        eprintln!("tilolang: {error:#}");
        return ExitCode::FAILURE;
    }
    let result = match args.first().map(String::as_str) {
        Some("build" | "package") => build(rest),
        Some("run") => run_command(rest),
        Some("dev") => dev_command(rest),
        Some("describe") => describe_command(rest),
        Some("profile") => profile_command(rest),
        Some("shot") => shot_command(rest),
        Some("repl") => repl_command(rest),
        // A package may `use` a native app or the platform's (the device, Settings): their
        // published types are found as `build` finds them.
        Some(_) | None => {
            return tilolang::cli::main_with(args, tilolang_tilo::platform::published_packages);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tilolang: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The flags both `build` and `run` take.
struct Common {
    dir: PathBuf,
    search: Vec<PathBuf>,
}

fn value(args: &mut std::slice::Iter<'_, String>, flag: &str) -> Result<String, String> {
    args.next()
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

#[cfg(not(feature = "window"))]
fn profile_command(_args: &[String]) -> Result<(), String> {
    Err("`tilolang profile` requires the `window` feature".to_owned())
}

#[cfg(feature = "window")]
fn profile_command(args: &[String]) -> Result<(), String> {
    let mut dir = PathBuf::from(".");
    let mut options = ProfileOptions {
        dir: PathBuf::new(),
        search: Vec::new(),
        scenario: None,
        seed: None,
        size: (1280, 800),
        scale: 1.0,
        root: None,
        then: Vec::new(),
        times: false,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--search" => options.search.push(value(&mut iter, arg)?.into()),
            "--scenario" => options.scenario = Some(value(&mut iter, arg)?),
            "--seed" => {
                let n = value(&mut iter, arg)?;
                options.seed = Some(
                    n.parse()
                        .map_err(|_| format!("--seed {n}: not a number of items"))?,
                );
            }
            "--size" => {
                let size = value(&mut iter, arg)?;
                let (w, h) = size
                    .split_once(['x', 'X'])
                    .ok_or_else(|| format!("--size {size}: expected WxH"))?;
                let number = |text: &str| {
                    text.parse::<u32>()
                        .map_err(|_| format!("--size {size}: {text:?} is not a size"))
                };
                options.size = (number(w)?, number(h)?);
            }
            "--scale" => {
                let scale = value(&mut iter, arg)?;
                options.scale = scale
                    .parse::<f64>()
                    .ok()
                    .filter(|scale| *scale > 0.0)
                    .ok_or_else(|| format!("--scale {scale}: not a display scale"))?;
            }
            "--root" => options.root = Some(value(&mut iter, arg)?),
            "--then" => options.then.push(value(&mut iter, arg)?),
            "--times" => options.times = true,
            flag if flag.starts_with("--") => return Err(format!("profile: no flag {flag}")),
            dir_arg => dir = PathBuf::from(dir_arg),
        }
    }
    options.dir = dir;
    profile::profile(&options)
}

/// `tilolang shot` of a package: the layout check's pictures of each of its scenarios' windows at
/// the sizes asked for, in light and dark, and nothing else of the check.
#[cfg(not(feature = "window"))]
fn shot_command(_args: &[String]) -> Result<(), String> {
    Err("`tilolang shot` requires the `window` feature".to_owned())
}

#[cfg(feature = "window")]
fn shot_command(args: &[String]) -> Result<(), String> {
    use tilolang_cli::layout_check::{self, Dump, SIZES};
    let mut dir = PathBuf::from(".");
    let mut options = layout_check::Options::default();
    let mut sizes = Vec::new();
    let mut output = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--search" => options.search.push(value(&mut iter, arg)?.into()),
            "--scenario" => options.scenario = Some(value(&mut iter, arg)?),
            "--theme" => options.themes.push(value(&mut iter, arg)?),
            "-o" | "--output" => output = Some(PathBuf::from(value(&mut iter, arg)?)),
            "--viewport" => {
                let size = value(&mut iter, arg)?;
                let parsed = size
                    .split_once(['x', 'X'])
                    .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)));
                let size =
                    parsed.ok_or_else(|| format!("--viewport {size}: expected WIDTHxHEIGHT"))?;
                sizes.push(size);
            }
            flag if flag.starts_with('-') => return Err(format!("shot: no flag {flag}")),
            dir_arg => dir = PathBuf::from(dir_arg),
        }
    }
    if sizes.is_empty() {
        sizes = vec![(390, 844), (1280, 800)];
    }
    let output = output.unwrap_or_else(|| dir.join("target").join("shots"));
    let shots: Vec<PathBuf> = sizes
        .iter()
        .map(|(w, h)| output.join(format!("{w}x{h}")))
        .collect();
    options.dirs = vec![dir];
    // The audit exercises transitions across the standard sizes in one pass.
    // Other windows use the same single-frame path as an interactive preview.
    let mut audit = options.clone();
    let mut runs = Vec::new();
    for ((width, height), shot) in sizes.into_iter().zip(&shots) {
        let dump = Dump::Findings((width, height));
        if SIZES.iter().any(|s| (s.width, s.height) == (width, height)) {
            audit.dumps.push(dump);
            audit.shots.push(shot.clone());
        } else {
            let mut preview = options.clone();
            preview.dumps.push(dump);
            preview.shots.push(shot.clone());
            preview.preview = Some(layout_check::command::preview_layout(&preview)?);
            preview.no_opens = true;
            runs.push(preview);
        }
    }
    if !audit.dumps.is_empty() {
        runs.push(audit);
    }
    for shot in &shots {
        std::fs::create_dir_all(shot).map_err(|e| format!("{}: {e}", shot.display()))?;
    }
    for run in runs {
        let report = layout_check::check(&run)?;
        if !report.findings.is_empty() {
            eprint!("{}", layout_check::render(&report));
        }
    }
    for shot in &shots {
        let mut taken: Vec<PathBuf> = std::fs::read_dir(shot)
            .map_err(|e| format!("{}: {e}", shot.display()))?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
            .collect();
        taken.sort();
        for path in taken {
            println!("{}", path.display());
        }
    }
    Ok(())
}

fn build(args: &[String]) -> Result<(), String> {
    let mut common = Common {
        dir: PathBuf::from("."),
        search: Vec::new(),
    };
    let mut out = None;
    let mut identity = None;
    let mut tilo_runtime = package::DEFAULT_TILO_RUNTIME.to_owned();
    let mut tilolang_runtime = None;
    let mut version = "0.1.0".to_owned();
    let mut locked = false;
    let mut dev = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--search" => common.search.push(value(&mut iter, arg)?.into()),
            "--locked" => locked = true,
            "--dev" => dev = true,
            "--out" => out = Some(PathBuf::from(value(&mut iter, arg)?)),
            "--identity" => identity = Some(PathBuf::from(value(&mut iter, arg)?)),
            "--tilo-runtime" => tilo_runtime = value(&mut iter, arg)?,
            "--tilolang-runtime" => tilolang_runtime = Some(value(&mut iter, arg)?),
            "--version" => version = value(&mut iter, arg)?,
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option {flag}\n{}", usage("build")));
            }
            dir => common.dir = dir.into(),
        }
    }
    let options = BuildOptions {
        out: out.unwrap_or_else(|| common.dir.join("target")),
        dir: common.dir,
        search: common.search,
        // The tilolang runtime built against the Tilo runtime the apps name: its binary links
        // that build's libraries, so a package names the pair it runs on.
        tilolang_runtime: tilolang_runtime.unwrap_or_else(|| {
            runtime_bundle::linked_for(&package::default_tilolang_runtime(), &tilo_runtime)
        }),
        tilo_runtime,
        version,
        locked,
    };
    if dev {
        if identity.is_some() {
            return Err(
                "a development build is this device's own: it is never signed with --identity"
                    .into(),
            );
        }
        // The modules are compiled as the ids the device installs them under, which only the
        // device names: they are derived from the key its daemon keeps.
        let compile_as = dev::dev_ids(&options.dir, &options.search)?;
        for app in package::stage_dev(&options, &compile_as)? {
            println!("{} ({}): {}", app.app, app.title, app.dir.display());
        }
        return Ok(());
    }
    let identity = match identity {
        Some(path) => tilolang_cli::identity_at(&path)?,
        None => tilolang_cli::publisher_identity()?,
    };
    for app in package::build(&options, &identity)? {
        println!("{} ({}): {}", app.app, app.title, app.tapp.display());
    }
    Ok(())
}

fn describe_command(args: &[String]) -> Result<(), String> {
    let mut dir = PathBuf::from(".");
    let mut search = Vec::new();
    let mut fleet = false;
    let mut write = false;
    let mut check = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--search" | "--path" => search.push(value(&mut iter, arg)?.into()),
            "--fleet" => fleet = true,
            "--write" => write = true,
            "--check" => check = true,
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option {flag}\n{}", usage("describe")));
            }
            other => dir = other.into(),
        }
    }
    if write || check {
        // Each app's entry beside it, rather than one printed here: a change to an app writes
        // the one file of that app, never a file every app shares. DIR names that app; a
        // checkout root writes all of them, for an app added or removed.
        if write && check {
            return Err(format!(
                "--write and --check are one or the other\n{}",
                usage("describe")
            ));
        }
        let dir = dir
            .canonicalize()
            .map_err(|error| format!("{}: {error}", dir.display()))?;
        if dir.join("apps").is_dir() {
            if check {
                tilolang_cli::describe::check_fleet(&dir, &search)?;
            } else {
                let written = tilolang_cli::describe::write_fleet(&dir, &search)?;
                println!("{written} apps' catalogue entries written");
            }
        } else {
            let root = tilolang_cli::describe::checkout_root(&dir).ok_or_else(|| {
                format!(
                    "{}: no apps/ directory above it to be an app of",
                    dir.display()
                )
            })?;
            if check {
                tilolang_cli::describe::check_fleet_app(&root, &dir, &search)?;
            } else {
                tilolang_cli::describe::write_fleet_app(&root, &dir, &search)?;
                println!("{}'s catalogue entry written", dir.display());
            }
        }
        return Ok(());
    }
    if fleet {
        let entry = tilolang_cli::describe::fleet_entry(&dir, &search)?;
        println!(
            "{}",
            serde_json::to_string(&entry).map_err(|error| error.to_string())?
        );
    } else {
        print!("{}", tilolang_cli::describe::describe(&dir, &search)?);
    }
    Ok(())
}

fn run_command(args: &[String]) -> Result<(), String> {
    let mut options = RunOptions {
        dir: PathBuf::from("."),
        search: Vec::new(),
        headless: false,
        software: false,
        state: None,
        repo: None,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--search" => options.search.push(value(&mut iter, arg)?.into()),
            "--headless" => options.headless = true,
            "--software" => options.software = true,
            "--state" => options.state = Some(value(&mut iter, arg)?.into()),
            "--repo" => options.repo = Some(value(&mut iter, arg)?.into()),
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option {flag}\n{}", usage("run")));
            }
            dir => options.dir = dir.into(),
        }
    }
    run::run(&options)
}

fn dev_command(args: &[String]) -> Result<(), String> {
    let mut dir = PathBuf::from(".");
    let mut search = Vec::new();
    let mut session: Option<PathBuf> = None;
    let mut headless = false;
    let mut software = false;
    let mut state = None;
    let mut repo = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--search" => search.push(value(&mut iter, arg)?.into()),
            "--session" => session = Some(PathBuf::from(value(&mut iter, arg)?)),
            "--headless" => headless = true,
            "--software" => software = true,
            "--state" => state = Some(PathBuf::from(value(&mut iter, arg)?)),
            "--repo" => repo = Some(PathBuf::from(value(&mut iter, arg)?)),
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option {flag}\n{}", usage("dev")));
            }
            named => dir = named.into(),
        }
    }
    if session.is_some() && (headless || software || state.is_some()) {
        return Err(format!(
            "--headless, --software and --state are the session `tilolang dev` starts; a session \
             given with --session decides its own\n{}",
            usage("dev")
        ));
    }
    dev::dev(&DevOptions {
        dir,
        search,
        session,
        headless,
        software,
        state,
        repo,
    })
}

fn repl_command(args: &[String]) -> Result<(), String> {
    let mut options = ReplOptions::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--workspace" | "-w" => options.workspace = Some(value(&mut iter, arg)?),
            "--key-file" => options.key_file = Some(PathBuf::from(value(&mut iter, arg)?)),
            "--session" => {
                let named = iter
                    .as_slice()
                    .first()
                    .filter(|next| !next.starts_with('-'));
                options.session = Some(named.map(PathBuf::from));
                if named.is_some() {
                    iter.next();
                }
            }
            "--color" => {
                options.color = match value(&mut iter, arg)?.as_str() {
                    "always" => Some(true),
                    "never" => Some(false),
                    "auto" => None,
                    other => return Err(format!("--color is always, never or auto, not {other}")),
                }
            }
            other => return Err(format!("unknown option {other}\n{}", usage("repl"))),
        }
    }
    repl::repl(&options)
}
