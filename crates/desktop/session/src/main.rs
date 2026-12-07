//! The native session: `tilo-session [--backend drm|headless|nested] [--size WxH]
//! [--connector NAME] [--output [NAME=]WxH[@X,Y][:S]]... [--scale S|--panel-mm WxH]
//! [--host-desktop] [--agent-key FILE]
//! [--test-control PATH] [--admin-control PATH] [--seed-apps] [-- command args...]`.
//! It listens on a fresh `wayland-N` socket, serves X11 clients one display per
//! workspace (unless `--no-x11`), prints the socket and the agent socket it takes,
//! and starts `command` with `WAYLAND_DISPLAY` set to it; with a command, the
//! session lasts as long as it does. A session serves its desktop services on the
//! session bus its environment names, or on the one `--session-bus` names instead.
//! SIGTERM, SIGINT and SIGHUP end the session as ending on its own does.

#[cfg(target_os = "linux")]
use tilo_session::desktop_services::{Bus, Buses};
#[cfg(target_os = "linux")]
use tilo_session::{Backend, Reach, SessionEnvironment};

/// Byte string stamped into a session built with `--features dev-session`, so
/// the package's developer entry can tell a deliberately built session from
/// any other executable before it starts one as the login session. A release
/// build never carries it.
///
/// `main` reads it: `#[used]` alone keeps it in the object file, and the
/// linker's section collection still drops a static nothing refers to.
#[cfg(all(feature = "dev-session", debug_assertions))]
#[used]
static DEV_SESSION_BUILD_MARKER: [u8; 32] = *b"tilo-app-session-build-marker-v1";

/// Byte string stamped into a session built with `--features dev-overrides` in
/// a release profile: the dev image's session (os/Containerfile.dev, whose
/// components carry `dev-overrides`, os/components.toml), which opens the
/// test-control socket `tilo-vm` and the capture harnesses drive a desktop
/// through. The marker above is a debug build's and a release build never
/// carries it, so the dev image had nothing to prove that the session it ships
/// is the one it built rather than the base image's.
///
/// `main` reads it, as it does the marker above.
#[cfg(all(feature = "dev-overrides", not(debug_assertions)))]
#[used]
static DEV_IMAGE_SESSION_BUILD_MARKER: [u8; 27] = *b"tilo-dev-image-session-v1--";

#[cfg(target_os = "linux")]
#[expect(
    clippy::too_many_lines,
    reason = "the session's process reads its startup in one place, from the sign-in's link to its first screen"
)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;

    // Which build this is, before anything reads a store or starts a thread: an image's packing
    // reads back from the release session it ships whether it honours developer environment
    // overrides (`os/scripts/check-release-binaries.sh`).
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!(
            "{}",
            package_store::dev_env::version_line("tilo-session", env!("CARGO_PKG_VERSION"))
        );
        return ExitCode::SUCCESS;
    }

    // The build markers stay in the executable only while something refers to them.
    #[cfg(all(feature = "dev-session", debug_assertions))]
    let _ = std::hint::black_box(&DEV_SESSION_BUILD_MARKER);
    #[cfg(all(feature = "dev-overrides", not(debug_assertions)))]
    let _ = std::hint::black_box(&DEV_IMAGE_SESSION_BUILD_MARKER);

    // A workspace this session joins is decoded in a worker process started from this executable;
    // that worker is served here and exits. This comes before anything here starts a thread, as
    // serving one requires.
    if let Some(code) = tilo_automerge_isolate::dispatch_early() {
        return ExitCode::from(code);
    }
    // The link this computer's service handed this session when it started it, taken before
    // anything else here runs: the session reads and writes its person's workspaces over it, and
    // the variable naming it goes with it, so no program the session starts takes the descriptor
    // for a link of its own.
    let launch_link = tilo_session::shell_start::take_launch_link();
    // Every window the session shows holds descriptors here: the limit a process starts with
    // would end the desktop at a few dozen windows.
    tilo_process::raise_open_file_limit_to_hard();
    // The earliest point the process can measure itself from: what the session's own startup marks
    // are read against.
    tilo_startup_metrics::init();
    let _startup_metrics = tilo_startup_metrics::ScopedDumper;
    tilo_startup_metrics::mark("main-start");
    // Everything this process reports, and the panic that would end it, goes through the one log
    // from here on — including the render service, which is this binary in its own mode.
    tilo_session_logging::install();
    // Until this session has read the person's settings from their workspace, what it reads is
    // what the profile's previous session left for processes outside it: its shell starts in
    // their theme and language, and the watchers this startup installs have a source.
    settings_store::register_outside();
    // Every face that shows this session's person draws the picture their identity service holds.
    ui::own_photo::lend();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (ours, command) = split_command(&args);
    // `--firstboot` is the host package's wrapper hook, which goes on to the session it was
    // starting.
    let host_desktop = ours.iter().any(|arg| arg == "--host-desktop");
    if host_desktop {
        // A session installed on another distribution keeps its device identity where that login
        // can write, and every child it starts — the launcher, the brokers — reads the same tree.
        // This runs before anything here starts a thread, as it requires.
        match tilo_onboarding_session::identity_provisioning::configure_host_identity_root() {
            Ok(root) => eprintln!(
                "Tilo host session: device identity will be stored under {}",
                root.display()
            ),
            Err(error) => {
                eprintln!("tilo-session: cannot resolve host-session identity storage: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    // A session standing in for a shell its service starts hands its environment on, so the
    // development socket's path leaves this process with the strip below only when the session
    // stays. Decided here, before the pool, so the strip is one thread's.
    let handed = !matches!(
        &launch_link,
        tilo_session::shell_start::Launch::None | tilo_session::shell_start::Launch::Refused { .. }
    );
    let to_the_service = tilo_session::shell_start::asks_the_service(host_desktop, handed);
    // The development socket's path is for the tools that drive this session, not for the
    // programs it starts: it is read here once, before the session starts a thread or a program,
    // and taken out of the environment every program it starts would inherit. The session keeps
    // the path itself, in `test_control` below.
    let test_control = if to_the_service {
        None
    } else {
        test_control(ours)
    };
    // Libraries that parallelise on their own (message groups, text layout,
    // rendering) build rayon's process-wide pool on first use: build it here,
    // bounded, before a session thread reaches one.
    tilo_rt::bound_parallel_pool();
    // The code editor's device work — its files, its searches, its commands and its language
    // servers — answered for the one app that asks it (`engine.call`, `engine.start`).
    code_engine::register();
    // The speed test's device work: its one run measuring latency, download and upload.
    // The disk usage analyzer's device work, for the hosts this process runs itself.
    tilo_disk_usage::register();
    // The hex editor's device work: the bytes of a file, the edits typed into them and the
    // numbers they read as.
    hex_engine::register();

    // An app's workspace render service is this binary in its own mode: it opens no display and
    // starts no session (`tilo-render-service`).
    if let Some(code) = tilo_render_service::dispatch(&args) {
        return code;
    }
    // The heap by allocation site, for the compositor's memory report: a development build's
    // (`dev-overrides`), recording only while `TILO_ALLOC_SITES` asks. Before any thread starts,
    // and after the modes that exit early, so a render service records nothing.
    #[cfg(all(target_os = "linux", feature = "dev-overrides"))]
    tilo_session::dev_alloc_sites::install();
    // A flag the session does not read is refused, never skipped: one a caller misplaced (a
    // launcher's own option passed after its `--`) would otherwise start a session that quietly
    // ignores what it was asked.
    if let Err(said) = known_flags(ours) {
        eprintln!("tilo-session: {said}");
        return ExitCode::from(2);
    }
    // The desktop's tilolang surfaces run on the machine code the device's daemon compiled for
    // them, read from its cache; a module it did not compile runs on the interpreter. The
    // session compiles nothing.
    if let Some(data) = tilo_paths::data_dir() {
        tilolang_tilo::runtime::engine::compiled_from(data.join("tilolang-compiled"));
    }
    if let Some(done) = first_boot(ours, host_desktop) {
        return done;
    }
    match tilo_session::startup::command(ours) {
        Err(said) => {
            eprintln!("tilo-session: {said}");
            return ExitCode::from(2);
        }
        Ok(Some(command)) => return tilo_session::startup::run(command),
        Ok(None) => {}
    }
    // A session on a computer whose Tilo service is the person's own (a display manager's on a
    // distribution Tilo was added to, a development session beside the service it started) is
    // started as the person's shell by that service, which hands it the link it is admitted by;
    // this process only stands in for it.
    if to_the_service {
        return tilo_session::shell_start::through_the_service(&args);
    }
    // The shell placing, drawing and answering a window is what a person waits
    // on when they open something, so this session carries the session's own
    // CPU and IO weight. The image sets it on the compositor's logind scope
    // before the session starts; a session a host started without those units,
    // or from a terminal, carries it itself, and a cgroup already weighted at
    // or above it is left alone (see `launcher::priority::Tier::Session`).
    if let Err(error) = launcher::app_cgroup::claim_session_weight() {
        eprintln!("tilo-session: keeping the shell's CPU weight: {error}");
    }
    // A sign-in's founding link is this session's to redeem for the person's link, and that link
    // is answered once the person's services run: the person is made here and now, before it is
    // asked. Any other session takes its person up in front of the desktop, which shows the wait
    // for this computer's daemon rather than a blank screen while it starts.
    let founding = matches!(launch_link, tilo_session::shell_start::Launch::Founding);
    let identity = tilo_session::startup::identity(founding);
    tilo_startup_metrics::mark("identity-verified");
    match &identity {
        tilo_session::startup::Identity::Shell
        | tilo_session::startup::Identity::Starting { .. }
        | tilo_session::startup::Identity::WaitForClock { .. }
        | tilo_session::startup::Identity::NotStarted(_) => {}
        tilo_session::startup::Identity::Recovery(problem) => {
            eprintln!(
                "tilo-session: this device's Tilo identity needs its owner: {}",
                problem.as_str()
            );
        }
        tilo_session::startup::Identity::Refused(said) => {
            eprintln!("tilo-session: this device's identity did not verify: {said}");
            return ExitCode::FAILURE;
        }
    }
    // Every installed app's surface, named before the session serves anything:
    // the person records it keeps are what a service writing one of them is
    // admitted against, and the filesystem daemon joins the person's own as it
    // starts beside the session, before any window of the Files app opened.
    tilo_app_launch::name_installed_surfaces();
    let Some(line) = command_line(ours, test_control) else {
        return ExitCode::FAILURE;
    };
    // The sign-in answered this session a founding link, not a shell's: the person it made or
    // joined is here, so the session asks its service for their link before it starts; a service
    // that never answers leaves it reading no workspace, and its words go to the screen in front.
    let (launch_link, refusal) = session_link(launch_link);
    start(
        ours,
        command,
        line,
        host_desktop,
        founding,
        &identity,
        launch_link,
        refusal,
    )
}

/// The link this session reads and writes its person's workspaces on, and the service's words for
/// why it has none. A founding link is asked for the person's link the sign-in made or joined, a
/// shell's link is taken as it was handed, and a refusal keeps its words for the screen that says
/// this login keeps nothing.
#[cfg(target_os = "linux")]
fn session_link(
    launch: tilo_session::shell_start::Launch,
) -> (Option<std::os::fd::OwnedFd>, Option<String>) {
    use tilo_session::shell_start::Launch;
    match launch {
        Launch::Founding => match tilo_session::shell_start::founding_link() {
            Ok(linked) => (Some(linked), None),
            Err(why) => (None, Some(why)),
        },
        Launch::Shell(handed) => (Some(handed), None),
        Launch::None => (None, None),
        Launch::Refused { why } => (None, Some(why)),
    }
}

/// The flags the session reads that stand alone.
#[cfg(target_os = "linux")]
const SWITCHES: [&str; 8] = [
    "--host-desktop",
    "--firstboot",
    "--firstboot-only",
    "--provision-identity",
    "--verify-collaboration-identity",
    "--headless-owner-control",
    "--seed-apps",
    "--no-x11",
];

/// The flags the session reads that take the argument after them.
#[cfg(target_os = "linux")]
const VALUED: [&str; 11] = [
    "--backend",
    "--size",
    "--scale",
    "--panel-mm",
    "--connector",
    "--output",
    "--session-bus",
    "--system-bus",
    "--test-control",
    "--admin-control",
    "--agent-key",
];

/// Whether every one of `ours` is a flag the session reads, or the value of one.
///
/// # Errors
///
/// The first argument the session does not read, or a flag missing its value, named with the
/// flags it accepts.
#[cfg(target_os = "linux")]
fn known_flags(ours: &[String]) -> Result<(), String> {
    let accepted = || {
        let mut all: Vec<String> = SWITCHES.iter().map(|flag| (*flag).to_owned()).collect();
        all.extend(VALUED.iter().map(|flag| format!("{flag} VALUE")));
        all.join(", ")
    };
    let mut args = ours.iter();
    while let Some(arg) = args.next() {
        if SWITCHES.contains(&arg.as_str()) {
            continue;
        }
        if VALUED.contains(&arg.as_str()) {
            if args.next().is_none() {
                return Err(format!(
                    "{arg} needs a value; the session accepts {}",
                    accepted()
                ));
            }
            continue;
        }
        return Err(format!(
            "unknown argument {arg}; the session accepts {}, then `--` and the command it starts",
            accepted()
        ));
    }
    Ok(())
}

/// The session's own arguments and the command it starts, split at `--` .
#[cfg(target_os = "linux")]
fn split_command(args: &[String]) -> (&[String], &[String]) {
    match args.iter().position(|arg| arg == "--") {
        Some(split) => (
            args.get(..split).unwrap_or_default(),
            args.get(split.saturating_add(1)..).unwrap_or_default(),
        ),
        None => (args, &[][..]),
    }
}

/// The machine's first boot: setup runs and the process stops there, before any GPU, font or
/// session state is opened. What it returns is the code the process exits with when it stops here.
#[cfg(target_os = "linux")]
fn first_boot(ours: &[String], host_desktop: bool) -> Option<std::process::ExitCode> {
    use std::process::ExitCode;
    use tilo_session::firstboot::{self, OneShot};
    match firstboot::one_shot(ours) {
        Ok(Some(OneShot::SetupOnly)) => Some(match firstboot::run_setup(host_desktop) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("tilo-session: first boot setup failed: {error}");
                ExitCode::FAILURE
            }
        }),
        Ok(Some(OneShot::SetupThenSession)) => {
            if let Err(error) = firstboot::run_setup(host_desktop) {
                // A machine that cannot be prepared still boots: the person sees what is missing
                // rather than a login that never comes.
                eprintln!("tilo-session: first boot setup failed: {error}; starting anyway");
            }
            None
        }
        Ok(None) => None,
        Err(error) => {
            eprintln!("tilo-session: {error}");
            Some(ExitCode::from(2))
        }
    }
}

/// What the command line asked of the session: the backend it runs on, the size of a headless or
/// nested one, and what it reaches of the desktop it runs in.
#[cfg(target_os = "linux")]
struct CommandLine {
    backend: Backend,
    size: (u16, u16),
    /// The scale a headless output draws at (`--scale`), or the physical size of its panel
    /// (`--panel-mm`), which decides the scale ([`tilo_compositor::panel_scale`]). `None` draws at
    /// 1.
    headless: HeadlessPanel,
    /// The connector a headless session's first output carries (`--connector`).
    connector: String,
    /// The displays a headless session opens after the first (`--output`).
    outputs: Vec<NamedOutput>,
    reach: Reach,
    /// The agent key the person starts the session with (`--agent-key FILE`).
    agent_key: Option<std::path::PathBuf>,
    /// Where the development test-control socket opens, when the command line named one and this
    /// build opens it.
    test_control: Option<std::path::PathBuf>,
    /// Where the owner's control socket opens, when this session serves one: the path the command
    /// line named, else the seat's own (`--headless-owner-control` opts a headless session in).
    admin_control: Option<std::path::PathBuf>,
    /// Whether the session publishes the records of the tilolang apps installed in its app store
    /// (`--seed-apps`, in a development build).
    seed_apps: bool,
}

/// Whether this account's identity is the one that claimed this device at its first
/// login — the fact that, with `wheel`, makes the session the device's owner and its
/// control socket the person's own.
///
/// # Errors
///
/// When the claim or the identity exists but cannot be read: the answer is refused, never
/// guessed.
#[cfg(target_os = "linux")]
fn device_owner() -> std::io::Result<bool> {
    let identity_dir = tilo_identity::store::account_identity_dir_from_env()?;
    tilo_identity::provisioning::active_identity_owns_device(
        &identity_dir,
        &tilo_identity::provisioning::collaboration_identity_paths(),
    )
}

/// The density a headless output comes up at: a scale named outright, or the panel's physical size,
/// from which the scale is derived as a real connector's is.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq)]
enum HeadlessPanel {
    /// Physical pixels per logical pixel.
    Scale(f64),
    /// The panel's physical size across and down, in millimetres.
    Millimetres((u32, u32)),
}

/// The argument `flag` names on `ours`: the last one named, so a caller's own arguments, which a
/// launcher passes after its defaults, choose (a walk's phone-sized `--size` over the 1280x800 the
/// nested-session script names first).
#[cfg(target_os = "linux")]
fn value<'a>(ours: &'a [String], flag: &str) -> Option<&'a str> {
    ours.iter()
        .rposition(|arg| arg == flag)
        .and_then(|index| ours.get(index.saturating_add(1)))
        .map(String::as_str)
}

/// Every argument `flag` names on `ours` , in order.
#[cfg(target_os = "linux")]
fn values<'a>(ours: &'a [String], flag: &str) -> Vec<&'a str> {
    ours.iter()
        .enumerate()
        .filter(|(_, arg)| *arg == flag)
        .filter_map(|(index, _)| ours.get(index.saturating_add(1)))
        .map(String::as_str)
        .collect()
}

/// A headless display `--output` names: its connector, its size in pixels,
/// where its picture starts across and down the desktop, and the scale
/// it draws at where it names one of its own.
#[cfg(target_os = "linux")]
type NamedOutput = (String, (u16, u16), Option<(i32, i32)>, Option<f64>);

/// The headless display `value` names: `WxH` , `WxH@X,Y` , `WxH:SCALE` (after the place, where it
/// names one too), and `NAME=` before any of them to name the connector, which is
/// `HEADLESS-{index}` otherwise. A display that names no scale draws at the session's
/// ([`HeadlessPanel`]).
#[cfg(target_os = "linux")]
fn named_output(value: &str, index: usize) -> Option<NamedOutput> {
    let (name, rest) = match value.split_once('=') {
        Some((name, rest)) => (name.to_owned(), rest),
        None => (format!("HEADLESS-{index}"), value),
    };
    let (rest, scale) = match rest.rsplit_once(':') {
        Some((rest, scale)) => (rest, Some(scale.parse().ok()?)),
        None => (rest, None),
    };
    let (size, place) = match rest.split_once('@') {
        Some((size, place)) => {
            let (x, y) = place.split_once(',')?;
            (size, Some((x.parse().ok()?, y.parse().ok()?)))
        }
        None => (rest, None),
    };
    let (across, down) = size.split_once('x')?;
    Some((
        name,
        (across.parse().ok()?, down.parse().ok()?),
        place,
        scale,
    ))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{known_flags, named_output, parse_output};

    /// A flag the session does not read stops it with the flag named and the ones it accepts
    /// listed, as a launcher's own option passed after its `--` would; what the session's
    /// launchers pass starts it.
    #[test]
    fn an_unknown_flag_is_refused_by_name() {
        let line =
            |args: &[&str]| -> Vec<String> { args.iter().map(|arg| (*arg).to_owned()).collect() };
        let refused = known_flags(&line(&[
            "--backend",
            "headless",
            "--size",
            "1280x800",
            "--fresh",
        ]))
        .expect_err("--fresh is no flag of the session's");
        assert!(refused.contains("unknown argument --fresh"), "{refused}");
        assert!(
            refused.contains("--size VALUE") && refused.contains("--no-x11"),
            "{refused}"
        );
        let missing = known_flags(&line(&["--backend"])).expect_err("a flag with no value");
        assert!(missing.starts_with("--backend needs a value"), "{missing}");
        // What the image's login, a host desktop, the dev scripts and the tests start it with.
        for started in [
            &["--backend", "drm"][..],
            &["--host-desktop", "--firstboot", "--backend", "drm"],
            &[
                "--backend",
                "headless",
                "--size",
                "1280x800",
                "--output",
                "HDMI-A-1=1920x1080@1280,0",
                "--panel-mm",
                "300x190",
                "--connector",
                "eDP-1",
                "--no-x11",
                "--session-bus",
                "none",
                "--system-bus",
                "none",
                "--test-control",
                "/run/control.sock",
                "--seed-apps",
                "--agent-key",
                "/run/agent.key",
                "--headless-owner-control",
            ],
            &["--firstboot-only"],
            &["--verify-collaboration-identity"],
        ] {
            known_flags(&line(started)).unwrap_or_else(|said| panic!("{started:?}: {said}"));
        }
    }

    fn flags(extra: &[&str]) -> Vec<String> {
        std::iter::once("session")
            .chain(extra.iter().copied())
            .map(str::to_owned)
            .collect()
    }

    tilo_test_env::scenario! {
        fn a_headless_sessions_outputs_are_named_by_connector_size_and_place;

        phase a_headless_session_names_the_connector_of_its_first_output;
        {
            let output = parse_output(&flags(&[
                "--backend",
                "headless",
                "--connector",
                "eDP-1",
                "--output",
                "HDMI-A-1=1920x1080@1280,0",
            ]))
            .expect("parsed");
            assert_eq!(output.connector, "eDP-1");
            assert_eq!(
                output.outputs,
                vec![(
                    "HDMI-A-1".to_owned(),
                    (1920, 1080),
                    Some((1280, 0)),
                    None
                )]
            );

            assert_eq!(
                parse_output(&flags(&["--backend", "headless"])).map(|output| output.connector),
                Some("HEADLESS-1".to_owned()),
                "the default connector"
            );
            assert!(
                parse_output(&flags(&["--backend", "nested", "--connector", "eDP-1"])).is_none(),
                "only a headless session's outputs have connectors of their own"
            );

            // A display names its own scale after its place, or its size where it has no place:
            // two displays of one desktop draw at the densities the panels each want.
            let output = parse_output(&flags(&[
                "--backend",
                "headless",
                "--output",
                "HDMI-A-1=1920x1200@1280,0:2",
                "--output",
                "eDP-2=2560x1600:1.5",
            ]))
            .expect("parsed");
            assert_eq!(
                output.outputs,
                vec![
                    (
                        "HDMI-A-1".to_owned(),
                        (1920, 1200),
                        Some((1280, 0)),
                        Some(2.0)
                    ),
                    ("eDP-2".to_owned(), (2560, 1600), None, Some(1.5)),
                ]
            );
        }

        phase an_output_names_its_size_place_and_connector;
        {
            let named = |value: &str| named_output(value, 2);
            assert_eq!(
                named("1280x800"),
                Some(("HEADLESS-2".to_owned(), (1280, 800), None, None))
            );
            assert_eq!(
                named("1920x1080@1280,0"),
                Some(("HEADLESS-2".to_owned(), (1920, 1080), Some((1280, 0)), None))
            );
            assert_eq!(
                named("DP-2=2560x1440@-2560,0"),
                Some(("DP-2".to_owned(), (2560, 1440), Some((-2560, 0)), None)),
                "a connector named outright, left of the first display"
            );
            assert_eq!(
                named("1920x1200@1280,0:2"),
                Some(("HEADLESS-2".to_owned(), (1920, 1200), Some((1280, 0)), Some(2.0))),
                "a display at a scale of its own"
            );
            assert_eq!(
                named("2560x1600:1.5"),
                Some(("HEADLESS-2".to_owned(), (2560, 1600), None, Some(1.5)))
            );
            assert_eq!(named("wide"), None);
            assert_eq!(named("1280"), None);
            assert_eq!(named("1280x800@middle"), None);
        }

        phase the_size_a_caller_names_after_the_launchers_default_wins;
        {
            let output = parse_output(&flags(&[
                "--backend",
                "headless",
                "--size",
                "1280x800",
                "--size",
                "390x844",
            ]))
            .expect("parsed");
            assert_eq!(output.size, (390, 844));
        }
    }
}

/// The output `ours` asks for: its backend and the panel it draws.
#[cfg(target_os = "linux")]
struct Output {
    backend: Backend,
    /// The panel's size across and down: a headless output's mode in physical pixels (its logical
    /// size is that over its scale), a nested window's size in the host's logical pixels.
    size: (u16, u16),
    /// The density a headless output draws at.
    headless: HeadlessPanel,
    /// The connector a headless session's first output carries, so a shell can be posed as one whose
    /// panel is a named connector.
    connector: String,
    /// The displays a headless session opens after the first, each its own output where it is put.
    outputs: Vec<NamedOutput>,
}

#[cfg(target_os = "linux")]
fn parse_output(ours: &[String]) -> Option<Output> {
    let name = value(ours, "--backend").unwrap_or("drm");
    let Some(backend) = Backend::named(name) else {
        eprintln!("tilo-session: unknown backend {name} (drm, headless, nested)");
        return None;
    };
    let size: (u16, u16) = value(ours, "--size")
        .and_then(|size| size.split_once('x'))
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .unwrap_or((1280, 720));
    // A headless output's density, as DRM takes its own from the connector: a scale named outright,
    // or the panel's physical size, from which the scale is derived. Without either it draws at 1.
    let headless = match (value(ours, "--scale"), value(ours, "--panel-mm")) {
        (Some(scale), _) => match scale.parse::<f64>() {
            Ok(scale) if scale.is_finite() && scale > 0.0 => HeadlessPanel::Scale(scale),
            _ => {
                eprintln!("tilo-session: --scale takes a positive number");
                return None;
            }
        },
        (None, Some(mm)) => {
            let Some(size) = millimetres(mm) else {
                eprintln!("tilo-session: --panel-mm takes WxH in whole millimetres");
                return None;
            };
            HeadlessPanel::Millimetres(size)
        }
        (None, None) => HeadlessPanel::Scale(1.0),
    };
    if !matches!(backend, Backend::Headless) && headless != HeadlessPanel::Scale(1.0) {
        eprintln!("tilo-session: --scale and --panel-mm are for a headless session");
    }
    let connector = match value(ours, "--connector") {
        None => "HEADLESS-1".to_owned(),
        Some(_) if !matches!(backend, Backend::Headless) => {
            eprintln!("tilo-session: --connector is for a headless session");
            return None;
        }
        Some("") => {
            eprintln!("tilo-session: --connector takes a connector name");
            return None;
        }
        Some(connector) => connector.to_owned(),
    };
    let asked = values(ours, "--output");
    let mut outputs = Vec::with_capacity(asked.len());
    for (index, asked) in asked.into_iter().enumerate() {
        let Some(output) = named_output(asked, index.saturating_add(2)) else {
            eprintln!("tilo-session: --output takes WxH, WxH@X,Y or NAME=WxH@X,Y, not {asked}");
            return None;
        };
        outputs.push(output);
    }
    if !outputs.is_empty() && !matches!(backend, Backend::Headless) {
        eprintln!("tilo-session: --output is for a headless session");
        return None;
    }
    Some(Output {
        backend,
        size,
        headless,
        connector,
        outputs,
    })
}

/// The panel's physical size `--panel-mm` names: across and down, in whole millimetres.
#[cfg(target_os = "linux")]
fn millimetres(mm: &str) -> Option<(u32, u32)> {
    let (across, down) = mm.split_once('x')?;
    match (across.parse::<u32>(), down.parse::<u32>()) {
        (Ok(across), Ok(down)) if across > 0 && down > 0 => Some((across, down)),
        _ => None,
    }
}

/// The bus `flag` names, for the desktop this session runs in.
#[cfg(target_os = "linux")]
fn bus(ours: &[String], flag: &str) -> Bus {
    match value(ours, flag) {
        None => Bus::Default,
        Some("none") => Bus::None,
        Some(address) => Bus::Address(address.to_owned()),
    }
}

/// The buses `ours` names, and whether a session on `backend` exports its displays to the desktop
/// around it.
#[cfg(target_os = "linux")]
fn reach(ours: &[String], backend: Backend) -> Reach {
    Reach::of(
        backend,
        Buses {
            session: bus(ours, "--session-bus"),
            system: bus(ours, "--system-bus"),
        },
        tilo_machine::owns_the_machine(),
    )
}

/// Where the development test-control socket opens, when the command line named one and this build
/// opens it.
#[cfg(target_os = "linux")]
fn test_control(ours: &[String]) -> Option<std::path::PathBuf> {
    let named = value(ours, "--test-control");
    let control =
        tilo_session::test_control::path(tilo_session::test_control::OPENED_BY_THIS_BUILD, named);
    if named.is_some() && control.is_none() {
        eprintln!("tilo-session: --test-control is honoured by development builds only");
    }
    control
}

/// Where the owner's control socket opens, when this session serves one.
#[cfg(target_os = "linux")]
fn admin_control(ours: &[String], backend: Backend) -> Option<std::path::PathBuf> {
    // The owner's socket: this device's own for a session that owns the machine, the headless session's
    // own when it was asked to open one, and nothing for a session in another desktop's window.
    let named = ours
        .iter()
        .position(|arg| arg == "--admin-control")
        .and_then(|index| ours.get(index.saturating_add(1)))
        .map(std::path::PathBuf::from);
    let named = match named {
        Some(path) if !path.is_absolute() => {
            eprintln!("tilo-session: --admin-control takes an absolute path");
            None
        }
        named => named,
    };
    let headless_owner = ours.iter().any(|arg| arg == "--headless-owner-control");
    if headless_owner && backend != Backend::Headless {
        eprintln!("tilo-session: --headless-owner-control is for a headless session");
    }
    // The machine this session runs on, whether or not its account is the one that owns it.
    let this_machine = match backend {
        Backend::Headless => headless_owner,
        Backend::Nested => false,
        Backend::Drm => true,
    };
    // The owner's socket is the device owner's: an account in `wheel` whose identity claimed the
    // device at its first login. A path named on the command line is the person's own say-so,
    // and a session in another desktop's window, or one nobody asked for an owner's socket,
    // serves none.
    let owned = match named {
        Some(_) => this_machine,
        None if !this_machine => false,
        None => match tilo_session::test_control::owner_decision(
            os_actions::users::administers_this_device(),
            device_owner(),
        ) {
            Ok(()) => true,
            Err(refusal) => {
                eprintln!("tilo-session: serving no owner's control socket: {refusal}");
                false
            }
        },
    };
    tilo_session::test_control::admin_path(owned, backend == Backend::Headless, named)
}

/// Whether the session publishes the seeded tilolang apps: asked by `--seed-apps`, or by the
/// environment naming the apps a check photographs (`TILO_SEED_APPS`).
#[cfg(target_os = "linux")]
fn seed_apps(ours: &[String]) -> bool {
    let asked = ours.iter().any(|arg| arg == "--seed-apps")
        || std::env::var_os(tilo_session::seeded_apps::SEED_APPS_ENV).is_some();
    let seed = asked && tilo_session::seeded_apps::SEEDED_BY_THIS_BUILD;
    if asked && !seed {
        eprintln!("tilo-session: --seed-apps is honoured by development builds only");
    }
    seed
}

/// The command line `ours` parsed, or `None` when it names a backend there is not.
#[cfg(target_os = "linux")]
fn command_line(ours: &[String], test_control: Option<std::path::PathBuf>) -> Option<CommandLine> {
    let output = parse_output(ours)?;
    Some(CommandLine {
        backend: output.backend,
        size: output.size,
        headless: output.headless,
        connector: output.connector,
        outputs: output.outputs,
        reach: reach(ours, output.backend),
        agent_key: value(ours, "--agent-key").map(std::path::PathBuf::from),
        test_control,
        admin_control: admin_control(ours, output.backend),
        seed_apps: seed_apps(ours),
    })
}

/// The session `line` describes, run until `command` exits.
#[cfg(target_os = "linux")]
#[allow(
    clippy::too_many_lines,
    reason = "the session's startup reads in one place, from its services to the sockets it opens"
)]
fn start(
    ours: &[String],
    command: &[String],
    line: CommandLine,
    host_desktop: bool,
    first_use: bool,
    identity: &tilo_session::startup::Identity,
    launch_link: Option<std::os::fd::OwnedFd>,
    refusal: Option<String>,
) -> std::process::ExitCode {
    use std::process::ExitCode;
    use std::sync::Arc;
    use tilo_session::Options;

    let CommandLine {
        backend,
        size,
        headless,
        connector,
        outputs,
        reach,
        agent_key,
        test_control,
        admin_control,
        seed_apps,
    } = line;
    let buses = reach.buses.clone();
    // A mark never waits for the disk from here on: the session is several threads already, and the
    // file is written beside them.
    tilo_startup_metrics::start_writer();
    tilo_startup_metrics::mark("services-start");
    // A session in a workspace's VM is one of the VM daemon's shells: what it holds and the
    // workspace it serves are what its daemon set in its environment, and it asks the daemon what
    // to open (`docs/hosted-browser.md`).
    let hosted_browser = match tilo_session::hosted_browser::handed() {
        Ok(hosted) => hosted,
        Err(said) => {
            eprintln!("tilo-session: {said}");
            return ExitCode::FAILURE;
        }
    };
    let serves_an_environment = hosted_browser.is_some();
    // Who sits here, read now and kept current by workers: nothing the loop asks of the identity
    // directory waits on the disk.
    tilo_session::identity::install();
    tilo_startup_metrics::mark("identity-installed");
    // The font system every renderer shares is built on a thread from here: the services, the shell
    // build and the compositor's first frame run beside it, and what needs text finds it ready.
    // Building it on this thread instead put font discovery and face mapping (the font index alone
    // is a large read) in front of everything the session says to its first client.
    let _warmup = tilo_ui_base::warmup::spawn_warmup();
    let wake = tilo_service::LoopWake::default();
    // The person's settings, installed as this process's before anything reads or watches them:
    // the desktop services' portal follows the appearance in them, and the config below reads them.
    let settings = tilo_session::SessionSettings::install();
    // The person's settings, read once here: the power policy they resolve is part of them.
    let config = tilo_session::SessionConfig::load();
    tilo_startup_metrics::mark("settings-read");
    // The machine's power: that policy, applied by the session's loop and acted on over logind by
    // the service started beside the others. A headless session has no lid, keys or person at a
    // seat: it would act on the battery and idle of a machine whose own session does that.
    let power =
        (backend != Backend::Headless).then(|| tilo_session_power::PowerLink::new(config.power));
    // A session in a window of another desktop runs on that desktop's machine: its services stay
    // off the host's daemons, its device stays the host's, and no session action it takes reaches
    // the host. A headless session told it is hosted (`TILO_MACHINE=hosted`, which a test run
    // beside a live desktop declares) is the same: the daemons of the machine it runs on are that
    // desktop's.
    let machine = if matches!(backend, Backend::Nested) || !tilo_machine::owns_the_machine() {
        tilo_session::Machine::Window
    } else {
        tilo_session::Machine::Owned
    };
    // Where the connectivity service shares a saved network's password with the person's other
    // devices, which the session reaches once the device's daemon is linked.
    let wifi_sharing = tilo_session::wifi_continuity::WifiSharing::default();
    let (mut services, _following) = services(&wake, power.clone(), machine, &wifi_sharing);
    let (capture, captures) =
        tilo_session::capture::channel_to(tilo_session::capture::directory(), wake.handle());
    // The portal's side of the desktop, which the session answers.
    let (portal_side, portal_link) = tilo_session::portal_link::channel(wake.handle());
    let desktop = desktop_services(
        &buses,
        &wake,
        Arc::new(capture),
        &portal_side,
        &mut services,
        power
            .as_ref()
            .map(|power_link| power_link.registry().clone()),
    );
    // Where input captures and the shared screens are is the portal's: its capture broker tells
    // them what the session's seat and outputs are.
    let portal = desktop
        .as_ref()
        .and_then(|desktop| desktop.portal())
        .map(|serving| portal_link.with_captures(serving.input_captures().clone()));
    tell_the_person(backend, desktop.as_deref());
    // The apps this session opens start from its own displays and the person's variables, once the
    // compositor has bound its socket.
    let launch = std::rc::Rc::new(tilo_session::apps::Apps::new(
        tilo_app_launch::SessionEnvironment::from_process(),
        Some(wake.handle()),
    ));
    if let Some(desktop) = desktop.as_ref() {
        launch.hand_chosen(std::sync::Arc::clone(desktop.chosen()));
    }
    // A drive the person plugs in is announced like any other news, and the eject the notice offers
    // goes over the system bus the desktop services already hold.
    let drives = drives(backend, desktop.as_ref(), &wake);
    tilo_startup_metrics::mark("services-done");
    let mut options = Options {
        services,
        wake,
        // A session in a workspace's VM is not a first use of a computer: its identity is the
        // one the server handed it, so nothing is left to set up and nothing stands over the window
        // it was started for. With no layer to show a wait on, the person the wait takes up is
        // settled here, before its shell opens.
        setup: if serves_an_environment {
            drop(tilo_session::startup::settle_before_the_shell(identity));
            None
        } else {
            tilo_session::startup::before_shell(identity, host_desktop, first_use)
        },
        captures: Some(captures),
        asks: desktop.as_ref().map(|desktop| desktop.asks().clone()),
        apps: Some(std::rc::Rc::clone(&launch) as std::rc::Rc<dyn tilo_session::AppActions>),
        launch: Some(std::rc::Rc::clone(&launch)),
        drives,
        desktop,
        portal,
        power,
        machine,
        // Where this session runs, when it is in a window of a desktop it did not start: that
        // desktop names itself here, and the bar says so rather than nothing at all.
        hosted_at: std::env::var("TILO_HOSTED_AT")
            .ok()
            .filter(|name| !name.trim().is_empty()),
        agent_key,
        test_control,
        admin_control,
        hosted_browser,
        wifi_sharing,
        settings: Some(settings),
        ..device_options(machine, config)
    };
    options.host_desktop = host_desktop;
    // The link this computer's service handed this session, which its reads and writes go over;
    // when the service refused one, the words it refused with, for the screen that says this
    // login keeps nothing.
    options.shell_link = launch_link;
    options.shell_link_refusal = refusal;
    // The person's files: the files daemon mounts them as the Files app's endpoint, so the
    // session records its process before the daemon's connections arrive.
    // The login runs the daemon on a machine this session owns; a session anywhere else serves
    // one only when its run names the process that does — the session then attests that process
    // and nothing beside it.
    if machine.is_owned() || tilo_session::files_daemon::named_endpoint().is_some() {
        tilo_session::files_daemon::record(Arc::clone(&options.launches));
    }
    // A headless session has no input device: nothing the person does can ever reset its idle
    // timers, so they would only blank and lock it.
    if backend == Backend::Headless {
        options.config.idle = tilo_compositor::IdleConfig::never();
    }
    if seed_apps {
        let (person, device) = tilo_session::identity::own_ids(&options);
        match tilo_session::seeded_apps::seeded_from_env(&person, device.as_deref()) {
            Ok(apps) => options.services.extend(
                apps.into_iter()
                    .map(|app| Box::new(app) as Box<dyn tilo_service::Service>),
            ),
            Err(error) => eprintln!("tilo-session: the seeded apps did not load: {error}"),
        }
    }
    // A signal ends the loop rather than the process, so the session drops what it holds as it does
    // when it ends on its own.
    if let Err(error) = tilo_session::termination::install(options.wake.handle()) {
        eprintln!("tilo-session: a signal ends this session without its cleanup: {error}");
    }
    // The lock record is the login's, kept by the session that owns the machine: one in a window of
    // another desktop, or a headless one, keeps no record of its host's login. A record that cannot
    // be armed stops the login rather than start one that a crash would leave unlocked.
    if backend == Backend::Drm {
        match tilo_session::recovery::Recovery::from_environment() {
            Ok(recovery) => options.recovery = recovery,
            Err(error) => {
                eprintln!("tilo-session: cannot establish the login's lock recovery: {error}");
                return ExitCode::FAILURE;
            }
        }
        // Only the machine's own desktop is what the wrapper restarts in place.
        options.teardown = Box::new(tilo_session::restart::teardown);
    }
    // The wrapper announces an in-place restart in the login's private channel before it stops
    // the compositor; the login's own desktop reads the marker once, so it knows it continues the
    // login rather than starting one. Reading it consumes it, so only this run is the restart's. A
    // session in a window or a headless one inherits the login's environment but is not what the
    // wrapper restarts, so it leaves the channel alone.
    let restarting = backend == Backend::Drm && tilo_session::restart::following_restart();
    tracing::info!(
        restarting,
        "{}",
        if restarting {
            "the desktop starts again after an in-place restart"
        } else {
            "the desktop starts a login"
        }
    );
    let agent_socket = options.agent_socket.clone();
    let test_control = options.test_control.clone();
    let admin_control = options.admin_control.clone();
    tilo_startup_metrics::mark("session-open-start");
    let mut session = match start_session(
        backend, options, size, headless, &connector, &outputs, restarting,
    ) {
        Ok(session) => session,
        Err(error) => {
            eprintln!("tilo-session: {error}");
            return ExitCode::FAILURE;
        }
    };
    watch_the_loop(backend, &mut session);
    // The apps that are not Tilo's start behind a keeper, which this desktop attaches; after an
    // in-place restart the ones the run before left running are taken back.
    let connector = session.compositor().client_connector();
    if let Some(keeping) =
        tilo_app_launch::kept::Keeping::installed(std::sync::Arc::new(move |pid| {
            connector.connect_for(pid)
        }))
    {
        launch.keep_behind(keeping);
    }
    launch.take_up_kept(restarting);
    // The bus the session serves its desktop services on is the one its apps reach: a launch
    // starts with a cleared environment, and a sandboxed app without it has no accessibility tree
    // and no portals.
    let session_bus = match &buses.session {
        Bus::Address(address) => Some(address.clone()),
        Bus::Default => std::env::var("DBUS_SESSION_BUS_ADDRESS")
            .ok()
            .filter(|address| !address.is_empty()),
        Bus::None => None,
    };
    run(
        session,
        ours,
        command,
        session_bus.as_deref(),
        reach.export_displays,
        &Sockets {
            agent: agent_socket.as_deref(),
            test_control: test_control.as_deref(),
            admin: admin_control.as_deref(),
        },
    )
}

/// The sockets the session bound as it started, printed for what drives it.
#[cfg(target_os = "linux")]
struct Sockets<'a> {
    /// The MCP server (`TILO_MCP_SERVER=`).
    agent: Option<&'a std::path::Path>,
    /// The development test-control socket (`TILO_TEST_CONTROL=`).
    test_control: Option<&'a std::path::Path>,
    /// The owner's control socket (`TILO_ADMIN_CONTROL=`).
    admin: Option<&'a std::path::Path>,
}

/// The session on `backend` 's displays, at `size` where the backend runs in one. `restart` is
/// whether this run continues a login whose desktop the wrapper is restarting in place.
#[cfg(target_os = "linux")]
fn start_session(
    backend: Backend,
    options: tilo_session::Options,
    size: (u16, u16),
    headless: HeadlessPanel,
    connector: &str,
    outputs: &[NamedOutput],
    restart: bool,
) -> Result<tilo_session::Session, tilo_session::Error> {
    use tilo_compositor::{DisplayConfig, NestedConfig, OutputConfig};

    use tilo_session::Session;
    match backend {
        Backend::Headless => {
            let output = OutputConfig::new(connector, i32::from(size.0), i32::from(size.1));
            // The scale a real connector starts at: the one named, or the one its panel's density
            // argues for, as DRM derives it.
            let output = match headless {
                HeadlessPanel::Scale(scale) => output.with_scale(scale),
                HeadlessPanel::Millimetres(mm) => output.panel(mm),
            };
            let mut displays = vec![output];
            for (name, (across, down), place, scale) in outputs {
                let mut output =
                    OutputConfig::new(name.as_str(), i32::from(*across), i32::from(*down));
                output = match scale {
                    Some(scale) => output.with_scale(*scale),
                    None => match headless {
                        HeadlessPanel::Scale(scale) => output.with_scale(scale),
                        HeadlessPanel::Millimetres(mm) => output.panel(mm),
                    },
                };
                if let Some((x, y)) = place {
                    output = output.at(*x, *y);
                }
                displays.push(output);
            }
            Session::headless(options, &displays)
        }
        Backend::Drm => Session::drm(
            options,
            DisplayConfig {
                following_restart: restart,
                // The wrapper opens this and hands it to every run of the login's desktop: the run
                // that ends writes nothing, the one that follows says its first frame is up, and
                // the one that ended kept the old picture until then.
                restart_handover: restart_handover(),
                ..DisplayConfig::default()
            },
        ),
        Backend::Nested => Session::nested(
            options,
            // The window's size is in the host's logical pixels, the same apparent size on a
            // desktop at any scale, and the output draws at the desktop's own scale: the nested
            // backend reads it from the window (`wp_fractional_scale_v1` or `wl_surface`'s
            // preferred scale, as the desktop moved it between screens) rather than asking that
            // desktop's session bus. The shell is as crisp as the panel it shows on.
            &NestedConfig {
                size,
                logical: true,
                ..NestedConfig::default()
            },
        ),
    }
}

/// The descriptor the login's wrapper opened for the handover between a desktop that ends for an
/// in-place restart and the one that follows, when it named one.
#[cfg(target_os = "linux")]
fn restart_handover() -> Option<std::os::fd::RawFd> {
    let value = std::env::var_os("TILO_SESSION_RESTART_HANDOVER")?;
    let Some(text) = value.to_str() else {
        tracing::warn!(
            handover = %value.to_string_lossy(),
            "the login's restart handover is not a descriptor number"
        );
        return None;
    };
    match text.parse() {
        Ok(fd) => Some(fd),
        Err(error) => {
            tracing::warn!(
                %error,
                handover = %text,
                "the login's restart handover is not a descriptor number"
            );
            None
        }
    }
}

/// `session` running until `command` exits, its displays printed.
#[cfg(target_os = "linux")]
fn run(
    mut session: tilo_session::Session,
    ours: &[String],
    command: &[String],
    session_bus: Option<&str>,
    export_displays: bool,
    sockets: &Sockets<'_>,
) -> std::process::ExitCode {
    use std::process::ExitCode;

    let socket = match session.bind_display(session_bus.map(str::to_owned)) {
        Ok(socket) => socket,
        Err(error) => {
            eprintln!("tilo-session: {error}");
            return ExitCode::FAILURE;
        }
    };
    tilo_startup_metrics::mark("display-bound");
    println!("WAYLAND_DISPLAY={socket}");
    // The workspace in front, for a command started here that no launcher tells one: a program run
    // from a terminal, or `tilolang dev`. Published beside the display, for as long as the session
    // runs, when this session is the one the login's programs reach.
    session.publish_workspace(&socket);
    // Where a program of this login asks to work here as an agent. The session bound it as it
    // started.
    if let Some(agent) = sockets.agent.filter(|agent| agent.exists()) {
        println!("TILO_MCP_SERVER={}", agent.display());
    }
    // Where `tilo-control` drives it, in a development build started with one.
    if let Some(control) = sockets.test_control.filter(|control| control.exists()) {
        println!("{}={}", tilo_session::test_control::ENV, control.display());
    }
    // Where the owner's own programs drive this desktop, when it serves them.
    if let Some(admin) = sockets.admin.filter(|admin| admin.exists()) {
        println!(
            "{}={}",
            tilo_session::test_control::ADMIN_ENV,
            admin.display()
        );
    }
    // X11 is served per workspace: each gets a display when an app is launched into it, and its
    // server starts when that app connects. `--no-x11` serves none of them.
    let x11 = session.compositor().x11_displays();
    match &x11 {
        Some(displays) if ours.iter().any(|arg| arg == "--no-x11") => displays.disable(),
        Some(_) => {}
        None => tracing::warn!("the compositor serves no X11 display: no X11 apps"),
    }
    let environment = SessionEnvironment {
        wayland_display: socket,
    };
    if export_displays {
        environment.clone().export();
    }
    let mut child = command
        .split_first()
        .and_then(|(program, rest)| start_command(program, rest, &environment, session_bus));
    let ended = session.run(|_| {
        tilo_session::termination::asked()
            || child
                .as_mut()
                .is_some_and(|child| child.try_wait().is_ok_and(|status| status.is_some()))
    });
    // The login is over: the files service this session started ends with it, as a sign-out
    // ends everything the person's session ran.
    tilo_session::cloud_service::stop();
    match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tilo-session: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What this desktop knows of its own machine reaches the person through their notifications. Only
/// the session that owns the machine tells them: a session in a window of another desktop, or a
/// headless one, has that machine's storage, updates and history to leave alone.
#[cfg(target_os = "linux")]
fn tell_the_person(
    backend: Backend,
    desktop: Option<&tilo_session::desktop_services::DesktopServices>,
) {
    if backend == Backend::Drm
        && let Some(desktop) = desktop
    {
        tilo_session::notices::start(desktop.notifications());
    }
}

/// The drives this desktop announces, when it owns the machine and the desktop services hold a
/// system bus to ask udisks over: a session in a window of another desktop leaves that desktop's
/// drives to it.
#[cfg(target_os = "linux")]
fn drives(
    backend: Backend,
    desktop: Option<&std::rc::Rc<tilo_session::desktop_services::DesktopServices>>,
    wake: &tilo_service::LoopWake,
) -> Option<std::rc::Rc<tilo_session::drives::Drives>> {
    if backend != Backend::Drm {
        return None;
    }
    let desktop = desktop?;
    let connection = desktop.system_bus()?.clone();
    Some(std::rc::Rc::new(tilo_session::drives::Drives::new(
        tilo_session::drives::udisks(connection, wake.handle()),
        desktop.notifications().clone(),
    )))
}

/// A main loop that stops for good keeps the display frozen on its last frame and the keyboard
/// unread; the watchdog records why and ends the process, so the person comes back to the login
/// screen. Only the TTY backend owns the display; a window or a headless run leaves nothing to hand
/// back.
#[cfg(target_os = "linux")]
fn watch_the_loop(backend: Backend, session: &mut tilo_session::Session) {
    if backend == Backend::Drm
        && let Err(error) = session.guard_main_loop()
    {
        tracing::warn!(%error, "the main loop is not watched");
    }
}

/// The desktop services on `buses`, their resources added to `services`;
/// what keeps them running.
#[cfg(target_os = "linux")]
fn desktop_services(
    buses: &tilo_session::desktop_services::Buses,
    wake: &tilo_service::LoopWake,
    capture: std::sync::Arc<dyn tilo_portal::Capture>,
    side: &tilo_session::portal_link::PortalSide,
    services: &mut Vec<Box<dyn tilo_session::Service>>,
    inhibitors: Option<tilo_power_mgmt::InhibitRegistry>,
) -> Option<std::rc::Rc<tilo_session::desktop_services::DesktopServices>> {
    match tilo_session::desktop_services::DesktopServices::start(
        buses,
        &wake.handle(),
        capture,
        side,
        inhibitors,
    ) {
        Ok(desktop) => {
            services.extend(desktop.services());
            Some(std::rc::Rc::new(desktop))
        }
        Err(error) => {
            tracing::warn!(%error, "the desktop services did not start");
            None
        }
    }
}

/// What the session reads of this device: the person's `config` as read once at startup, their
/// search, quick settings over its own backends and the players, its session actions and who
/// unlocks it. A session in a window of another desktop ([`tilo_session::Machine::Window`]) reads
/// no device of its own and carries out no session action: the window's machine is the host's.
#[cfg(target_os = "linux")]
fn device_options(
    machine: tilo_session::Machine,
    config: tilo_session::SessionConfig,
) -> tilo_session::Options {
    use tilo_session::{
        AppSocket, Options, Vpn,
        displays::{Backlights, Screens},
    };
    let owned = machine.is_owned();
    Options {
        config,
        search: search_options(),
        // The workspaces' records, followed as they change once the session holds the engine.
        record_changes: Some(tilo_session::platform::records::Changes::default()),
        lists: tilo_session::Lists::of_device(),
        // The apps this session starts reach its services over the socket the launcher hands them,
        // in this session's runtime directory.
        app_socket: AppSocket::Launcher,
        // An agent program of this login reaches the device's daemon over MCP at the login's agent
        // socket, once the person says yes to it on the sheet. Every session takes one in its own
        // runtime directory, a nested one too: the agents are the person's, not the machine's.
        agent_socket: tilo_session::agent_socket::path(),
        // The person's own programs reach this desktop through Tilo's API in the login's private
        // directory: a nested session's is its own.
        api_socket: tilo_paths::login::session_dir(std::env::var_os("XDG_RUNTIME_DIR"))
            .map(|directory| directory.join(tilo_paths::login::API_SOCKET_FILE)),
        // A session in another desktop's window dims none of the window's machine: the display it
        // draws in is that desktop's.
        backlights: owned.then(|| Box::new(Screens) as Box<dyn Backlights>),
        // The controllers in the room drive the desktop of the session that owns the machine; a
        // session in another desktop's window leaves them to that desktop.
        controllers: owned.then_some(tilo_session::controllers::Source::Machine),
        session_actions: if owned {
            os_actions::perform_session_action
        } else {
            tilo_session::no_session_actions
        },
        user: tilo_session::unlock::login_user(),
        verifier: tilo_session::unlock::installed(),
        state: tilo_paths::state_dir(),
        // A session in a window of another desktop leaves the machine's traffic to the session that
        // owns it.
        vpn: owned.then(Vpn::machine),
        ..Options::default()
    }
}

/// `program` started with `rest` on `environment` 's displays and on the session's bus, when it
/// has one.
#[cfg(target_os = "linux")]
fn start_command(
    program: &str,
    rest: &[String],
    environment: &SessionEnvironment,
    session_bus: Option<&str>,
) -> Option<std::process::Child> {
    let mut started = std::process::Command::new(program);
    started
        .args(rest)
        .env("WAYLAND_DISPLAY", &environment.wayland_display);
    // A display belongs to a workspace: an app started with the session is in none, and gets the
    // display of the workspace it is launched into later.
    started.env_remove("DISPLAY");
    if let Some(address) = session_bus {
        started.env("DBUS_SESSION_BUS_ADDRESS", address);
    }
    started
        .spawn()
        .map_err(|error| eprintln!("tilo-session: {program}: {error}"))
        .ok()
}

/// What keeps the services' readings following the device while it lives.
#[cfg(target_os = "linux")]
type Following = Vec<Box<dyn std::any::Any>>;

/// The Database Client's engine, as the app asks it (`engine.call` and its jobs): one handle to
/// this device's databases, which the engine registry holds for the process's life.
#[cfg(target_os = "linux")]
struct Databases(tilo_db::Database);

#[cfg(target_os = "linux")]
impl tilolang_engine::Provider for Databases {
    fn call(&self, op: &str, input: &str) -> Result<String, String> {
        self.0.call(op, input)
    }

    fn jobs(&self) -> &'static [tilolang_engine::JobOp] {
        use tilolang_engine::{JobOp, Needs};
        // A connection holds the database's login, reaches it over the network, and is what the
        // app's calls read.
        const NEEDS: Needs = Needs {
            secret: true,
            network: true,
            app_state: true,
        };
        const JOBS: &[JobOp] = &[JobOp::new("open", NEEDS), JobOp::new("query", NEEDS)];
        JOBS
    }

    fn start(
        &self,
        job: &str,
        op: &str,
        input: &str,
        moved: tilolang_engine::JobSink,
    ) -> Result<(), String> {
        use tilolang_engine::State;
        self.0.start(
            job,
            op,
            input,
            std::sync::Arc::new(move |word: &str, detail| {
                moved.moved(State::from_word(word).unwrap_or(State::Running), detail);
            }),
        )
    }

    fn cancel(&self, job: &str) -> bool {
        self.0.cancel(job)
    }
}

/// The system services the session hosts, on this device's own daemons,
/// and what keeps their readings following the device. A session in a
/// window of another desktop hosts only the settings service: the machine's
/// connectivity, clock, time zone and audio routing are the host's, and
/// changing them from a window would change the host.
#[cfg(target_os = "linux")]
fn services(
    wake: &tilo_service::LoopWake,
    power: Option<tilo_session_power::PowerLink>,
    machine: tilo_session::Machine,
    wifi_sharing: &tilo_session::wifi_continuity::WifiSharing,
) -> (Vec<Box<dyn tilo_session::Service>>, Following) {
    use std::sync::Arc;
    use tilo_connectivity_service::{Connectivity, device::OsDevice};

    let mut services: Vec<Box<dyn tilo_session::Service>> = Vec::new();
    let mut following: Following = Vec::new();
    services.push(Box::new(settings_sections::service::SettingsService::new()));
    // The App Store's device work, which it asks the session for by name (`engine.call`): what
    // its sources offer and the changes a person asks for.
    tilo_store_engine::register();
    // Maps' device work: the areas a person keeps for offline use, listed and removed here.
    tilo_maps_engine::register();
    // The database engine the Database Client asks by name: its drivers stay off the app's side,
    // and the app reads the JSON answers into its own records.
    tilolang_engine::register(
        tilo_db::APP,
        std::sync::Arc::new(Databases(tilo_db::Database::new())),
    );
    // What this session ran into: the list as the resource's reading and each record's text as its
    // own, which Settings reads as an app does.
    services.push(Box::new(tilo_crash_reports::CrashReports::new()));
    if !machine.is_owned() {
        return (services, following);
    }
    let mut active_power = None;
    if let Some(link) = power {
        let live = link.clone();
        match tilo_session_power::SessionPower::start(link) {
            Ok(power) => {
                active_power = Some(live);
                services.push(Box::new(power));
            }
            Err(error) => tracing::warn!(%error, "the power service did not start"),
        }
    }
    match Connectivity::new(
        Arc::new(wifi_sharing.device(Arc::new(OsDevice))),
        Some(wake.handle()),
    ) {
        Ok(connectivity) => {
            match connectivity.follow() {
                Ok(follow) => following.push(Box::new(follow)),
                Err(error) => tracing::warn!(%error, "connectivity does not follow the device"),
            }
            services.push(Box::new(connectivity));
        }
        Err(error) => tracing::warn!(%error, "connectivity service not started"),
    }
    match tilo_session::system_service(
        Arc::new(tilo_system_service::device::OsSystem),
        Some(wake.handle()),
        active_power.as_ref(),
    ) {
        Ok(mut system) => {
            if let Err(error) = system.follow_location() {
                tracing::warn!(%error, "the time zone does not follow the device");
            }
            system.follow_update();
            services.push(Box::new(system));
        }
        Err(error) => tracing::warn!(%error, "system service not started"),
    }
    match audio_helper().map(|helper| {
        let mut command = std::process::Command::new(helper);
        command.arg("--serve");
        tilo_service::lines::Process::spawn(
            command,
            tilo_audio_service::publish,
            Some(wake.handle()),
        )
    }) {
        Some(Ok(audio)) => services.push(Box::new(audio)),
        Some(Err(error)) => tracing::warn!(%error, "the audio service did not start"),
        None => tracing::warn!("the audio service is not installed here"),
    }
    (services, following)
}

/// The audio service (`tilo-audio`): beside the session, else where the image installs it.
#[cfg(target_os = "linux")]
fn audio_helper() -> Option<std::path::PathBuf> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("tilo-audio")));
    beside
        .into_iter()
        .chain([std::path::PathBuf::from("/usr/libexec/tilo-audio")])
        .find(|path| path.exists())
}

/// What search reads of this device: the Tilo apps installed here and the machine's own and the
/// apps the person can get, each followed as it changes, what apps hold, the person's files, the
/// records the workspaces hold, and the search sources they switched off.
#[cfg(target_os = "linux")]
fn search_options() -> tilo_session::SearchOptions {
    // The person's home folder, kept by this session in their own cache: the device's search asks
    // it for what a caller's grant reaches, since only the person's session reads the folder.
    let home = tilo_paths::home().map(tilo_desktop_search::home_files::HomeFiles::open);
    // What the apps installed here declare, held where a launched app's surface is: the records an
    // app keeps of the person's are known before it runs, so its endpoint — the Files daemon, on
    // the record route — publishes its tree with the app never opened.
    match app_catalogue::apps::signed_surfaces_from_env() {
        Ok(surfaces) => {
            for (app, _name, surface) in surfaces {
                tilo_app_host::register_package_surface(&app, &surface);
            }
        }
        Err(error) => eprintln!("tilo-session: installed app surfaces: {error}"),
    }
    tilo_session::SearchOptions {
        home,
        // The device's one search index is its daemon's, which the session reaches once it holds
        // the daemon's link.
        index: None,
        // A desktop's files are its disk's, which the device's search reads through `home`.
        workspace_files: None,
        // A desktop holds every record of the workspaces it is in: its own records answer.
        host_search: None,
        preferences: tilo_desktop_search::SearchPreferences::from_values(
            &settings_store::load_section(tilo_desktop_search::preferences::SECTION),
        ),
        places: tilo_desktop_search::providers::places::RecentPlaces::default(),
        // No test source is mounted on a device: its search is over its own sources alone.
        extra_sources: Vec::new(),
        // References are read and written through the daemon's link, once the session holds it.
        references: None,
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
