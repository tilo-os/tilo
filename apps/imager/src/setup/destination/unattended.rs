//! Unattended installation from a private recipe: the same wizard, driven by one
//! document.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Map, Value};
use zeroize::{Zeroize, Zeroizing};

use crate::backend::destination::disks::Disk;
use crate::backend::destination::private_io;
use crate::backend::destination::probes::{ProtectionReport, SystemProtection};
use crate::setup::destination::installer_app::{InstallerApp, validate_startup_secret_for};
use crate::setup::destination::{InstallState, Step, installer_app};
use install_profile_model::plan::Plan;
use ui::tilo_actions::remote::Confirmation;

pub const SCHEMA: u32 = 1;

/// A recipe is a small control document, not a payload.
pub use private_io::MAX_RECIPE_BYTES;

#[derive(Clone, Debug, PartialEq, Eq)]
enum RecipeSource {
    File(PathBuf),
    Fd(i32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RecoveryDestination {
    File(PathBuf),
    Fd(i32),
    Tty,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    recipe: RecipeSource,
    recovery: RecoveryDestination,
}

impl Invocation {
    pub fn from_args<I>(args: I) -> Result<Option<Self>, String>
    where
        I: IntoIterator<Item = OsString>,
    {
        let words: Vec<OsString> = args.into_iter().collect();
        if !words
            .iter()
            .any(|arg| arg.as_encoded_bytes().starts_with(b"--unattended"))
        {
            return Ok(None);
        }
        let mut recipe = None;
        let mut recovery_file = None;
        let mut recovery_fd = None;
        let mut index = 0;
        while let Some(arg) = words.get(index) {
            let flag = arg.to_string_lossy();
            match flag.as_ref() {
                "--unattended-file" => {
                    if recipe.is_some() {
                        return Err("give exactly one unattended recipe source".into());
                    }
                    recipe = Some(RecipeSource::File(private_path(
                        &next_value(&words, &mut index, &flag)?,
                        "recipe",
                    )?));
                }
                "--unattended-fd" => {
                    if recipe.is_some() {
                        return Err("give exactly one unattended recipe source".into());
                    }
                    recipe = Some(RecipeSource::Fd(private_fd(
                        &next_value(&words, &mut index, &flag)?,
                        "recipe",
                    )?));
                }
                "--unattended-recovery-file" => {
                    if recovery_file.is_some() || recovery_fd.is_some() {
                        return Err("give exactly one recovery-key destination".into());
                    }
                    recovery_file = Some(private_path(
                        &next_value(&words, &mut index, &flag)?,
                        "recovery key",
                    )?);
                }
                "--unattended-recovery-fd" => {
                    if recovery_file.is_some() || recovery_fd.is_some() {
                        return Err("give exactly one recovery-key destination".into());
                    }
                    recovery_fd = Some(private_fd(
                        &next_value(&words, &mut index, &flag)?,
                        "recovery key",
                    )?);
                }
                "--help" | "-h" => {
                    return Err(
                        "usage: tilo-installer --unattended-file PATH|--unattended-fd N \
                         [--unattended-recovery-file PATH|--unattended-recovery-fd N]"
                            .into(),
                    );
                }
                other => {
                    return Err(format!(
                        "unknown unattended argument {other:?}; give the recipe through \
                         --unattended-file or --unattended-fd, never as a command-line value"
                    ));
                }
            }
            index = index.saturating_add(1);
        }
        let recipe = recipe.ok_or("no unattended recipe source was given")?;
        let recovery = match (recovery_fd, recovery_file) {
            (Some(fd), None) => RecoveryDestination::Fd(fd),
            (None, Some(path)) => RecoveryDestination::File(path),
            (None, None) => RecoveryDestination::Tty,
            (Some(_), Some(_)) => {
                return Err("give exactly one recovery-key destination".into());
            }
        };
        Ok(Some(Self { recipe, recovery }))
    }

    pub fn run(self) -> Result<(), Box<dyn std::error::Error>> {
        let console = start_console(
            crate::setup::destination::effects::PROVIDER,
            crate::backend::destination::console::Endpoint::discover(
                crate::setup::destination::effects::PROVIDER,
            ),
            private_io::stderr_is_terminal(),
            None,
        )
        .map_err(io::Error::other)?;

        let mut app = InstallerApp::for_unattended().with_console(console.server.clone());
        app.enable_unattended_mode();

        let recipe = match self.recipe.read() {
            Ok(recipe) => recipe,
            Err(error) => return stay_with_error(&mut app, &console, &error),
        };
        let mut sink = match self.recovery.open() {
            Ok(sink) => sink,
            Err(error) => return stay_with_error(&mut app, &console, &error),
        };
        let mut probe = SystemProtection;
        match execute(&mut app, &recipe, &mut probe, &mut sink) {
            Ok(()) => {
                eprintln!(
                    "Unattended installation finished. The recovery key was delivered to its \
                     private destination."
                );
                Ok(())
            }
            Err(error) => {
                let reason = recipe.redact(&error);
                stay_with_error(&mut app, &console, &reason)
            }
        }
    }
}

/// The staged install a carried plan decides: the same wizard, driven by the
/// plan the Imager staged, with no person and no recipe file.
pub struct PlannedInvocation {
    plan: Plan,
}

impl PlannedInvocation {
    /// The complete plan the live installer's own staging handoff carries, if
    /// it carries one. A manual installation carries none and shows the
    /// wizard, which reports a handoff that does not read.
    pub fn find() -> Option<Self> {
        crate::backend::destination::internal_handoff::load()
            .ok()
            .flatten()
            .and_then(|handoff| handoff.plan)
            .map(|plan| Self { plan })
    }

    /// Install `plan` without asking: the plan stands in for the person's
    /// confirmation.
    ///
    /// # Errors
    ///
    /// An install step refused. When a hypervisor console port is attached
    /// (`org.tilo.console.0`), the wizard stays available on its console so a
    /// person or test harness can inspect it; on bare metal with no console
    /// port, it reboots back into the retained OS instead of stranding the
    /// headless machine in the live installer.
    pub fn install(self) -> Result<(), Box<dyn std::error::Error>> {
        let console = match start_console(
            crate::setup::destination::effects::PROVIDER,
            crate::backend::destination::console::Endpoint::discover(
                crate::setup::destination::effects::PROVIDER,
            ),
            private_io::stderr_is_terminal(),
            None,
        ) {
            Ok(console) => Some(console),
            Err(error) => {
                eprintln!("Planned installation continuing without console socket: {error}");
                None
            }
        };
        let mut app = InstallerApp::new();
        if let Some(console) = &console {
            app = app.with_console(console.server.clone());
        }
        app.enable_unattended_mode();
        if let Err(error) = app.apply_install_plan(&self.plan) {
            return handle_planned_error(&mut app, console.as_ref(), &error);
        }
        match execute_plan(&mut app, &self.plan) {
            Ok(()) => {
                eprintln!(
                    "Unattended installation finished. The disk's recovery key went to the \
                     person's devices."
                );
                Ok(())
            }
            Err(error) => handle_planned_error(&mut app, console.as_ref(), &error),
        }
    }
}

/// The install, with every step the plan already answered. The disk's
/// recovery key is not written anywhere here: the installer hands it to the
/// person's devices with the enrollment, and the machine keeps no copy.
fn execute_plan(app: &mut InstallerApp, plan: &Plan) -> Result<(), String> {
    drive(app, plan)?;
    installed(app)?;
    invoke(app, "reboot@installer", serde_json::json!({}))?;
    Ok(())
}

/// What one wizard step needs answered: the `action@resource` calls a person's
/// clicks would make, in the order the step's contract asks them.
trait StepAnswers {
    /// `app` is what the machine reports right now, for an answer that must be
    /// checked against it before anything is written.
    fn answers(&self, step: Step, app: &InstallerApp) -> Result<Vec<(String, Value)>, String>;
}

impl StepAnswers for Plan {
    fn answers(&self, step: Step, _app: &InstallerApp) -> Result<Vec<(String, Value)>, String> {
        Ok(match step {
            // The plan decides these; the machine's own connection is what
            // the install and its first start use.
            Step::Keyboard | Step::Network | Step::Disk | Step::Media => Vec::new(),
            // A server's one secret opens its disk; it is generated here and
            // never kept once the volume holds it. The ways in that outlive
            // this meeting are the owner's devices and the recovery key.
            Step::Account => {
                let secret = plan_startup_secret();
                vec![(
                    "set-disk-passphrase@installer".into(),
                    serde_json::json!({
                        "passphrase": secret,
                        "confirmation": secret,
                        "mode": "passphrase",
                    }),
                )]
            }
            Step::Options => vec![(
                "set-hostname@installer".into(),
                serde_json::json!({"hostname": self.name}),
            )],
            Step::Review => vec![(
                "set-recovery-promise@installer".into(),
                serde_json::json!({"acknowledged": true}),
            )],
            Step::Install => unreachable!("the driver refuses the install step before asking"),
        })
    }
}

/// A strong startup secret nobody needs to remember: the volume's ways in that
/// outlive this boot are the owner's devices and the recovery key.
fn plan_startup_secret() -> String {
    format!("{}-{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4())
}

fn next_value(words: &[OsString], index: &mut usize, flag: &str) -> Result<OsString, String> {
    *index = index.saturating_add(1);
    words
        .get(*index)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

fn private_path(value: &OsString, what: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(value.as_os_str());
    if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(format!("the {what} path must be absolute"));
    }
    Ok(path)
}

fn private_fd(value: &OsString, what: &str) -> Result<i32, String> {
    let text = value
        .to_str()
        .ok_or_else(|| format!("the {what} descriptor is not text"))?;
    let fd: i32 = text
        .parse()
        .map_err(|_| format!("the {what} descriptor is not a number"))?;
    if fd < 3 {
        return Err(format!(
            "the {what} descriptor must be 3 or higher; standard streams are not recipe channels"
        ));
    }
    Ok(fd)
}

struct Console {
    server: crate::backend::destination::console::ConsoleServer,
    endpoints: Vec<crate::backend::destination::console::Endpoint>,
    wake: mpsc::Receiver<()>,
    _fallback: Option<tempfile::TempDir>,
}

impl Console {
    fn has_port(&self) -> bool {
        self.endpoints.iter().any(|endpoint| {
            matches!(
                endpoint,
                crate::backend::destination::console::Endpoint::Port(_)
            )
        })
    }

    #[cfg(test)]
    fn socket_path(&self) -> Option<&Path> {
        self.endpoints.iter().find_map(|endpoint| match endpoint {
            crate::backend::destination::console::Endpoint::Socket(path) => Some(path.as_path()),
            crate::backend::destination::console::Endpoint::Port(_) => None,
        })
    }

    fn instructions(&self) -> Vec<String> {
        self.endpoints
            .iter()
            .map(|endpoint| match endpoint {
                crate::backend::destination::console::Endpoint::Socket(path) => {
                    format!("TILO_TEST_CONTROL={} tilo action list", path.display())
                }
                crate::backend::destination::console::Endpoint::Port(path) => {
                    format!("the console channel at {}", path.display())
                }
            })
            .collect()
    }
}

fn endpoint_path(endpoint: &crate::backend::destination::console::Endpoint) -> &Path {
    match endpoint {
        crate::backend::destination::console::Endpoint::Socket(path)
        | crate::backend::destination::console::Endpoint::Port(path) => path,
    }
}

fn start_console(
    app: &'static str,
    discovered: Vec<crate::backend::destination::console::Endpoint>,
    terminal_available: bool,
    fallback_root: Option<PathBuf>,
) -> Result<Console, String> {
    let console = crate::backend::destination::console::ConsoleServer::new(app);
    let (wake_tx, wake) = mpsc::channel();
    console.set_waker(Arc::new(move || {
        let _ = wake_tx.send(());
    }));
    let mut endpoints = Vec::new();
    let mut failures = Vec::new();
    for endpoint in discovered {
        match console.serve(&endpoint) {
            Ok(()) => endpoints.push(endpoint),
            Err(error) => failures.push(format!("{}: {error}", endpoint_path(&endpoint).display())),
        }
    }
    let mut fallback = None;
    if endpoints.is_empty() {
        if !terminal_available {
            let attempts = if failures.is_empty() {
                "no console socket was discovered".to_owned()
            } else {
                format!(
                    "the console endpoint(s) could not be opened: {}",
                    failures.join("; ")
                )
            };
            return Err(format!(
                "No console socket is available, so an unattended failure could not be \
                 continued interactively ({attempts}). Run this in the installer's session, \
                 attach its console channel, or run it from a terminal so a private fallback \
                 socket can be opened."
            ));
        }
        let root = fallback_root.unwrap_or_else(private_io::session_runtime_dir);
        let directory = tempfile::Builder::new()
            .prefix("tilo-console-")
            .tempdir_in(&root)
            .map_err(|error| {
                format!(
                    "No console endpoint could be bound and a private fallback directory in {} \
                     could not be created: {error}",
                    root.display()
                )
            })?;
        private_io::restrict_to_owner(directory.path()).map_err(|error| {
            format!("A private fallback console directory could not be secured: {error}")
        })?;
        let endpoint = crate::backend::destination::console::Endpoint::Socket(
            directory.path().join(format!("{app}.sock")),
        );
        console.serve(&endpoint).map_err(|error| {
            format!(
                "No console endpoint could be bound and the fallback socket {} could not be \
                     opened: {error}",
                endpoint_path(&endpoint).display()
            )
        })?;
        endpoints.push(endpoint);
        fallback = Some(directory);
    }
    Ok(Console {
        server: console,
        endpoints,
        wake,
        _fallback: fallback,
    })
}

fn drain_console(
    app: &mut InstallerApp,
    console: &crate::backend::destination::console::ConsoleServer,
) -> usize {
    let pending = console.take_pending();
    let answered = pending.len();
    for asked in pending {
        asked.answer(&mut installer_app::Console(app));
    }
    answered
}

fn handle_planned_error(
    app: &mut InstallerApp,
    console: Option<&Console>,
    error: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(console) = console.filter(|console| console.has_port()) {
        return stay_with_error(app, console, error);
    }
    app.note_unattended_error(error.to_owned());
    record_plan_failure_diagnostic(app, error);
    eprintln!(
        "Planned installation failed on headless machine: {error}; rebooting back to the previous OS."
    );
    app.reboot_after_plan_failure();
    Err(io::Error::other(error.to_owned()).into())
}

const PLAN_FAILURE_LOG_RELATIVE: &str = "EFI/tilo-staging/last-failure.txt";
const PLAN_FAILURE_JOURNAL_LINES: usize = 80;
const PLAN_FAILURE_INSTALLER_MARKER: &str = "===TILO-INSTALLER-JOURNAL===";
const PLAN_FAILURE_RUNTIME_MARKER: &str = "===TILO-RUNTIME-JOURNAL===";
const PLAN_FAILURE_HELPER_OUTPUT_LIMIT: usize = 512 * 1024;
const PLAN_FAILURE_HELPER_TIMEOUT: Duration = Duration::from_secs(15);
const PLAN_FAILURE_JOURNAL_TIMEOUT: Duration = Duration::from_secs(5);

fn format_utc_timestamp(unix_secs: u64) -> String {
    format!("unix:{unix_secs}")
}

fn contains_hex_secret(line: &str) -> bool {
    let mut run = 0usize;
    for byte in line.bytes() {
        if byte.is_ascii_hexdigit() {
            run = run.saturating_add(1);
            if run >= 64 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

fn redact_diagnostic_line(line: &str) -> String {
    let Some(cleaned) = installer_app::redact_recovery_material(line) else {
        return "[redacted]".to_owned();
    };
    let lower = cleaned.to_ascii_lowercase();
    if lower.contains("recovery-key")
        || lower.contains("recovery_key")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("passphrase")
        || contains_hex_secret(&cleaned)
    {
        return "[redacted]".to_owned();
    }
    cleaned
}

fn sanitize_journal_lines(raw: &str, max_lines: usize) -> Vec<String> {
    let filtered: Vec<&str> = raw
        .lines()
        .filter(|line| !line.contains("noq_proto"))
        .collect();
    let skip = filtered.len().saturating_sub(max_lines);
    filtered
        .into_iter()
        .skip(skip)
        .map(redact_diagnostic_line)
        .collect()
}

fn format_plan_failure_diagnostic(
    timestamp_utc: &str,
    error: &str,
    installer_journal: &str,
    runtime_journal: &str,
) -> String {
    let mut out = String::new();
    let _ = std::fmt::Write::write_fmt(
        &mut out,
        format_args!(
            "timestamp_utc: {timestamp_utc}\nerror: {}\n",
            redact_diagnostic_line(error)
        ),
    );
    let sections = [
        (
            "journalctl -b 0 -t tilo-installer -t tilo-install",
            sanitize_journal_lines(installer_journal, PLAN_FAILURE_JOURNAL_LINES),
        ),
        (
            "journalctl -b 0 -u tilo-runtime.service",
            sanitize_journal_lines(runtime_journal, PLAN_FAILURE_JOURNAL_LINES),
        ),
    ];
    for (header, lines) in sections {
        out.push_str("\n=== ");
        out.push_str(header);
        out.push_str(" ===\n");
        if lines.is_empty() {
            out.push_str("(no log entries)\n");
        } else {
            for line in lines {
                out.push_str(&line);
                out.push('\n');
            }
        }
    }
    if out.len() > bounded_command::MAX_INPUT_BYTES {
        let mut limit = bounded_command::MAX_INPUT_BYTES;
        while limit > 0 && !out.is_char_boundary(limit) {
            limit = limit.saturating_sub(1);
        }
        out.truncate(limit);
    }
    out
}

fn write_plan_failure_diagnostic_to(esp_root: &Path, content: &str) -> io::Result<PathBuf> {
    let path = esp_root.join(PLAN_FAILURE_LOG_RELATIVE);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::File::create(&path)?;
    file.write_all(content.as_bytes())?;
    file.flush()?;
    file.sync_all()?;
    Ok(path)
}

fn split_helper_journals(output: &str) -> (String, String) {
    let mut installer = String::new();
    let mut runtime = String::new();
    let mut section = 0u8;
    for line in output.lines() {
        if line == PLAN_FAILURE_INSTALLER_MARKER {
            section = 1;
            continue;
        }
        if line == PLAN_FAILURE_RUNTIME_MARKER {
            section = 2;
            continue;
        }
        match section {
            1 => {
                installer.push_str(line);
                installer.push('\n');
            }
            2 => {
                runtime.push_str(line);
                runtime.push('\n');
            }
            _ => {}
        }
    }
    (installer, runtime)
}

fn collect_plan_failure_journals() -> (String, String) {
    let helper = crate::backend::destination::install::INSTALL_BIN;
    if Path::new(helper).is_file()
        && let Ok(output) = bounded_command::run(
            helper,
            &["--plan-failure-journals"],
            None,
            PLAN_FAILURE_HELPER_OUTPUT_LIMIT,
            PLAN_FAILURE_HELPER_TIMEOUT,
        )
        && output.status.success()
    {
        return split_helper_journals(&String::from_utf8_lossy(&output.stdout));
    }
    let run_journal = |args: &[&str]| -> String {
        bounded_command::run(
            "journalctl",
            args,
            None,
            PLAN_FAILURE_HELPER_OUTPUT_LIMIT,
            PLAN_FAILURE_JOURNAL_TIMEOUT,
        )
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default()
    };
    let installer = run_journal(&[
        "-b",
        "0",
        "-t",
        "tilo-installer",
        "-t",
        "tilo-install",
        "--no-pager",
    ]);
    let runtime = run_journal(&["-b", "0", "-u", "tilo-runtime.service", "--no-pager"]);
    (installer, runtime)
}

fn mounted_staging_esp(partuuid: &str) -> Option<PathBuf> {
    if !crate::backend::destination::internal_handoff::is_guid(partuuid) {
        return None;
    }
    let source = format!("PARTUUID={partuuid}");
    let output = bounded_command::run(
        "findmnt",
        &["-rn", "-o", "TARGET", "-S", &source],
        None,
        4096,
        PLAN_FAILURE_JOURNAL_TIMEOUT,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let target = String::from_utf8_lossy(&output.stdout);
    let line = target.lines().next()?.trim();
    (!line.is_empty()).then(|| PathBuf::from(line))
}

fn record_plan_failure_diagnostic(app: &InstallerApp, error: &str) {
    let helper = crate::backend::destination::install::INSTALL_BIN;
    let helper_available = Path::new(helper).is_file();
    if !helper_available && rustix::process::geteuid().as_raw() != 0 {
        eprintln!(
            "Warning: could not write {PLAN_FAILURE_LOG_RELATIVE} to staging ESP: \
             {helper} is unavailable."
        );
        return;
    }
    let partuuid = app.staging_esp_partuuid().map(str::to_owned).or_else(|| {
        crate::backend::destination::internal_handoff::load()
            .ok()
            .flatten()
            .map(|handoff| handoff.staging_esp.partuuid)
    });
    let (installer_journal, runtime_journal) = collect_plan_failure_journals();
    let timestamp = format_utc_timestamp(tilo_clock::unix_now());
    let diagnostic =
        format_plan_failure_diagnostic(&timestamp, error, &installer_journal, &runtime_journal);
    if helper_available {
        let mut args = vec!["--write-plan-failure"];
        if let Some(uuid) = partuuid.as_deref() {
            args.push("--staging-esp-partuuid");
            args.push(uuid);
        }
        match bounded_command::run(
            helper,
            &args,
            Some(diagnostic.as_bytes()),
            PLAN_FAILURE_HELPER_OUTPUT_LIMIT,
            PLAN_FAILURE_HELPER_TIMEOUT,
        ) {
            Ok(output) if output.status.success() => return,
            Ok(output) => {
                let detail = output.stderr_diagnostic();
                eprintln!(
                    "Warning: could not write {PLAN_FAILURE_LOG_RELATIVE} to staging ESP \
                     (status {}): {detail}",
                    output.status,
                );
                return;
            }
            Err(err) => {
                eprintln!(
                    "Warning: could not write {PLAN_FAILURE_LOG_RELATIVE} to staging ESP: {err}"
                );
                return;
            }
        }
    }
    if let Some(esp_root) = partuuid.as_deref().and_then(mounted_staging_esp) {
        if let Err(err) = write_plan_failure_diagnostic_to(&esp_root, &diagnostic) {
            eprintln!(
                "Warning: could not write {PLAN_FAILURE_LOG_RELATIVE} under {}: {err}",
                esp_root.display()
            );
        }
    } else {
        eprintln!(
            "Warning: could not locate mounted staging ESP to write {PLAN_FAILURE_LOG_RELATIVE}."
        );
    }
}

fn stay_with_error(
    app: &mut InstallerApp,
    console: &Console,
    error: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    app.note_unattended_error(error.to_owned());
    eprintln!("Unattended installation stopped: {error}");
    eprintln!("The installer is still available through its console:");
    for instruction in console.instructions() {
        eprintln!("  {instruction}");
    }
    eprintln!("Invoke the action for the step this report names.");
    serve_forever(app, console);
}

fn serve_forever(app: &mut InstallerApp, console: &Console) -> ! {
    loop {
        drain_console(app, &console.server);
        let _ = console.wake.recv_timeout(Duration::from_secs(1));
    }
}

/// A fully validated unattended recipe. Not `Debug`: it holds credentials.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    schema: u32,
    account: AccountRecipe,
    disk: DiskRecipe,
    #[serde(default)]
    protection: Option<ProtectionRecipe>,
    data_source: String,
    acknowledge_recovery_key: bool,
    #[serde(default)]
    preferences: Preferences,
    finish: Finish,
}

impl Drop for Recipe {
    fn drop(&mut self) {
        self.account.zeroize();
        if let Some(protection) = self.protection.as_mut() {
            protection.zeroize();
        }
    }
}

impl Recipe {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        let recipe: Self = serde_json::from_slice(bytes).map_err(|_| {
            "The unattended recipe is malformed or has unsupported fields".to_string()
        })?;
        recipe.validate()?;
        Ok(recipe)
    }

    fn validate(&self) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err(format!(
                "The unattended recipe uses schema {}; this installer understands {SCHEMA}",
                self.schema
            ));
        }
        self.account.validate()?;
        self.disk.validate()?;
        match &self.protection {
            Some(protection) => protection.validate()?,
            None if self.account.password.is_none() => {
                return Err(
                    "Without `protection` the account password is also the disk's startup \
                     secret, so the account needs its plaintext `password`, not a hash"
                        .into(),
                );
            }
            None => {}
        }
        if self.data_source != "none" {
            return Err(format!(
                "Unattended data source {:?} is not implemented. Leave the data source out or set \
                 it to \"none\"; choose data interactively if it must be transferred.",
                self.data_source
            ));
        }
        if !self.acknowledge_recovery_key {
            return Err(
                "The unattended recipe must acknowledge that its operator will take over \
                 the one-time recovery key"
                    .into(),
            );
        }
        self.preferences.validate()
    }

    fn redact(&self, message: &str) -> String {
        let mut output = message.to_owned();
        for secret in self.secrets() {
            if !secret.is_empty() {
                output = output.replace(secret, "[redacted]");
            }
        }
        output
    }

    fn secrets(&self) -> Vec<&str> {
        let mut secrets: Vec<&str> = self
            .protection
            .iter()
            .map(|protection| protection.secret.as_str())
            .collect();
        if let Some(password) = self.account.password.as_deref() {
            secrets.push(password);
        }
        if let Some(hash) = self.account.password_sha512_crypt.as_deref() {
            secrets.push(hash);
        }
        secrets
    }
}

impl StepAnswers for Recipe {
    fn answers(&self, step: Step, app: &InstallerApp) -> Result<Vec<(String, Value)>, String> {
        Ok(match step {
            Step::Keyboard => vec![(
                "set-layout@installer".into(),
                serde_json::json!({"layout": self.preferences.keyboard_display_name()?}),
            )],
            Step::Network => Vec::new(),
            Step::Disk => {
                // The reviewed disk has to be attached before it can be
                // selected; `refresh-disks` answers from the same live
                // inventory this reads.
                let disk = reviewed_disk(&app.probe_disks(), &self.disk)?.to_owned();
                vec![
                    ("refresh-disks@installer".into(), serde_json::json!({})),
                    (
                        "set-method@installer".into(),
                        serde_json::json!({"method": "erase"}),
                    ),
                    (
                        crate::setup::destination::effects::DestinationEffect::SelectDisk {
                            device: disk,
                        }
                        .console_id(),
                        serde_json::json!({}),
                    ),
                ]
            }
            Step::Account => {
                let mut actions = Vec::new();
                if let Some(protection) = &self.protection {
                    actions.push((
                        "set-disk-passphrase@installer".into(),
                        serde_json::json!({
                            "passphrase": protection.secret,
                            "confirmation": protection.secret,
                            "mode": protection.kind,
                        }),
                    ));
                }
                if let Some(hash) = self.account.password_sha512_crypt.as_deref() {
                    actions.push((
                        "set-password-hash@installer".into(),
                        serde_json::json!({"hash": hash}),
                    ));
                } else if let Some(password) = self.account.password.as_deref() {
                    actions.push((
                        "set-passphrase@installer".into(),
                        serde_json::json!({
                            "passphrase": password,
                            "confirmation": password,
                        }),
                    ));
                }
                actions.push((
                    "set-identity@installer".into(),
                    serde_json::json!({
                        "username": self.account.username,
                        "full_name": self.account.full_name,
                    }),
                ));
                actions
            }
            Step::Options => {
                let preferences = &self.preferences;
                vec![
                    (
                        "set-hostname@installer".into(),
                        serde_json::json!({"hostname": preferences.hostname}),
                    ),
                    (
                        "set-locale@installer".into(),
                        serde_json::json!({"locale": preferences.locale}),
                    ),
                    (
                        "set-timezone@installer".into(),
                        serde_json::json!({"timezone": preferences.timezone}),
                    ),
                    (
                        "set-filesystem@installer".into(),
                        serde_json::json!({"filesystem": preferences.filesystem}),
                    ),
                    (
                        "set-security-key@installer".into(),
                        serde_json::json!({"enabled": preferences.fido2}),
                    ),
                ]
            }
            Step::Media => {
                if self.preferences.codecs {
                    vec![(
                        "set-media-codecs@installer".into(),
                        serde_json::json!({"enabled": true}),
                    )]
                } else {
                    Vec::new()
                }
            }
            Step::Review => {
                // The final authority is a fresh probe of the actual block
                // device immediately before the destructive action.
                reviewed_disk(&app.probe_disks(), &self.disk)?;
                vec![(
                    "set-recovery-promise@installer".into(),
                    serde_json::json!({"acknowledged": true}),
                )]
            }
            Step::Install => unreachable!("the driver refuses the install step before asking"),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountRecipe {
    username: String,
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    password_sha512_crypt: Option<String>,
}

impl AccountRecipe {
    fn validate(&self) -> Result<(), String> {
        if !install_profile_model::valid_username(&self.username) {
            return Err(
                "The unattended account name must be a portable, non-reserved account name".into(),
            );
        }
        if !install_profile_model::valid_full_name(&self.full_name) {
            return Err("The unattended account's full name is not valid".into());
        }
        match (&self.password, &self.password_sha512_crypt) {
            (Some(password), None) => {
                if password.is_empty()
                    || password.len() > 4096
                    || password
                        .bytes()
                        .any(|byte| matches!(byte, b'\n' | b'\r' | 0))
                {
                    return Err(
                        "The unattended account password is empty or contains a line break".into(),
                    );
                }
            }
            (None, Some(hash)) if valid_sha512_crypt(hash) => {}
            (None, Some(_)) => {
                return Err(
                    "The unattended account credential is not a canonical SHA-512 crypt hash"
                        .into(),
                );
            }
            _ => {
                return Err(
                    "The unattended account needs exactly one credential: `password` or \
                     `password_sha512_crypt`"
                        .into(),
                );
            }
        }
        Ok(())
    }

    fn zeroize(&mut self) {
        if let Some(password) = self.password.as_mut() {
            password.zeroize();
        }
        if let Some(hash) = self.password_sha512_crypt.as_mut() {
            hash.zeroize();
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiskRecipe {
    device: String,
    method: String,
    size_bytes: u64,
    major_minor: String,
    #[serde(default)]
    wwn: String,
    #[serde(default)]
    serial: String,
    partition_table: String,
    partition_table_uuid: String,
    logical_sector_size: u64,
}

impl DiskRecipe {
    fn validate(&self) -> Result<(), String> {
        if self.method != "erase" {
            return Err(format!(
                "Unattended installation supports only the explicit `erase` disk plan, not {:?}; \
                 continue interactively to review an alongside allocation",
                self.method
            ));
        }
        if !private_io::is_device_path(&self.device)
            || self.device.len() > 256
            || self
                .device
                .bytes()
                .any(|byte| byte.is_ascii_control() || byte == b' ')
        {
            return Err("The unattended destination is not a concrete /dev device".into());
        }
        if self.size_bytes == 0 || self.logical_sector_size == 0 {
            return Err(
                "The unattended disk entry needs its exact size and logical sector size".into(),
            );
        }
        if !valid_major_minor(&self.major_minor) {
            return Err(
                "The unattended disk entry needs the reviewed MAJ:MIN kernel device number".into(),
            );
        }
        if !matches!(self.partition_table.as_str(), "" | "gpt") {
            return Err(format!(
                "Unsupported reviewed partition table {:?}",
                self.partition_table
            ));
        }
        if self.partition_table == "gpt"
            && !crate::backend::destination::internal_handoff::is_guid(&self.partition_table_uuid)
        {
            return Err("A reviewed GPT destination needs its exact partition-table UUID".into());
        }
        if self.partition_table != "gpt" && !self.partition_table_uuid.is_empty() {
            return Err("A non-GPT destination cannot carry a GPT partition-table UUID".into());
        }
        Ok(())
    }
}

fn valid_major_minor(value: &str) -> bool {
    let Some((major, minor)) = value.split_once(':') else {
        return false;
    };
    !major.is_empty()
        && !minor.is_empty()
        && major.bytes().all(|byte| byte.is_ascii_digit())
        && minor.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtectionRecipe {
    kind: String,
    secret: String,
}

impl ProtectionRecipe {
    fn validate(&self) -> Result<(), String> {
        let tpm_pin = match self.kind.as_str() {
            "tpm2" => true,
            "passphrase" => false,
            other => {
                return Err(format!(
                    "Unattended protection must be `tpm2` or `passphrase`, not {other:?}"
                ));
            }
        };
        validate_startup_secret_for(&self.secret, tpm_pin).map_err(str::to_owned)
    }

    fn zeroize(&mut self) {
        self.secret.zeroize();
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    #[serde(default = "default_hostname")]
    hostname: String,
    #[serde(default = "default_locale")]
    locale: String,
    #[serde(default = "default_timezone")]
    timezone: String,
    #[serde(default = "default_keyboard")]
    keyboard: String,
    #[serde(default = "default_filesystem")]
    filesystem: String,
    #[serde(default)]
    codecs: bool,
    #[serde(default)]
    fido2: bool,
}

impl Preferences {
    fn validate(&self) -> Result<(), String> {
        if !install_profile_model::valid_hostname(&self.hostname) {
            return Err("The unattended hostname is not valid".into());
        }
        if !install_profile_model::valid_locale(&self.locale) {
            return Err("The unattended locale is not in the installer's catalog".into());
        }
        if !install_profile_model::valid_timezone_name(&self.timezone) {
            return Err("The unattended time zone is not a relative IANA name".into());
        }
        if !tilo_keyboard_map::offered(&self.keyboard) {
            return Err("The unattended keyboard layout is not offered by the installer".into());
        }
        if !install_profile_model::FILESYSTEMS.contains(&self.filesystem.as_str()) {
            return Err("The unattended filesystem is not offered by the installer".into());
        }
        Ok(())
    }

    fn keyboard_display_name(&self) -> Result<&'static str, String> {
        tilo_keyboard_map::label_of(&self.keyboard)
            .ok_or_else(|| "The unattended keyboard layout is not offered by the installer".into())
    }
}

fn default_hostname() -> String {
    "tilo".into()
}
fn default_locale() -> String {
    "en_US.UTF-8".into()
}
fn default_timezone() -> String {
    "UTC".into()
}
fn default_keyboard() -> String {
    "us".into()
}
fn default_filesystem() -> String {
    "btrfs".into()
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Finish {
    Stay,
    Reboot,
    PowerOff,
}

impl Finish {
    fn power_action(self) -> Option<&'static str> {
        match self {
            Self::Stay => None,
            Self::Reboot => Some("reboot@installer"),
            Self::PowerOff => Some("power-off@installer"),
        }
    }
}

/// A canonical SHA-512 crypt hash: the same form `tilo-firstboot-user` installs
/// through `chpasswd --encrypted` and the privileged installer already records.
pub(crate) fn valid_sha512_crypt(hash: &str) -> bool {
    fn crypt_b64(byte: u8) -> bool {
        matches!(byte, b'.' | b'/' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z')
    }
    let Some(rest) = hash.strip_prefix("$6$") else {
        return false;
    };
    let rest = if let Some(rounds) = rest.strip_prefix("rounds=") {
        let Some((value, rest)) = rounds.split_once('$') else {
            return false;
        };
        if value.is_empty()
            || value.len() > 9
            || value.starts_with('0')
            || !value.bytes().all(|byte| byte.is_ascii_digit())
        {
            return false;
        }
        let Ok(rounds) = value.parse::<u32>() else {
            return false;
        };
        if !(1000..=999_999_999).contains(&rounds) {
            return false;
        }
        rest
    } else {
        rest
    };
    let Some((salt, digest)) = rest.split_once('$') else {
        return false;
    };
    !salt.is_empty()
        && salt.len() <= 16
        && salt.bytes().all(crypt_b64)
        && digest.len() == 86
        && digest.bytes().all(crypt_b64)
}

impl RecipeSource {
    fn read(&self) -> Result<Recipe, String> {
        let bytes = match self {
            Self::File(path) => private_io::read_private_file(path)?,
            Self::Fd(fd) => private_io::read_private_fd(*fd)?,
        };
        if bytes.len() as u64 > MAX_RECIPE_BYTES {
            return Err("The unattended recipe is larger than the accepted bound".into());
        }
        Recipe::parse(bytes.as_slice())
    }
}

trait ProtectionProbe {
    fn probe(&mut self) -> Result<ProtectionReport, String>;
}

impl ProtectionProbe for SystemProtection {
    fn probe(&mut self) -> Result<ProtectionReport, String> {
        SystemProtection::probe(self)
    }
}

fn execute(
    app: &mut InstallerApp,
    recipe: &Recipe,
    probe: &mut dyn ProtectionProbe,
    sink: &mut RecoverySink,
) -> Result<(), String> {
    if recipe
        .protection
        .as_ref()
        .is_some_and(|protection| protection.kind == "tpm2")
    {
        let report = probe.probe()?;
        if !report.tpm2 || !report.target_verified_boot {
            return Err("The destination did not prove a usable hardware-backed unlock".into());
        }
        if !app.tpm_pin_policy() {
            return Err(
                "The installer's own target preflight did not accept the measured-boot boundary; \
                 install the same reviewed target and retry, or choose the passphrase form"
                    .into(),
            );
        }
        if !report.pin_defensible {
            eprintln!(
                "Unattended installation: the destination TPM2 dictionary-attack reset \
                 authorisation was not set at review time. {} Without that, a short PIN is not \
                 a defensible unlock.",
                if report.shared_with_windows {
                    "This TPM is shared with Windows, which sets it the next time it starts."
                } else {
                    "The installed system hardens it on first boot."
                }
            );
        }
    }

    drive(app, recipe)?;
    installed(app)?;

    let key = app
        .recovery_key()
        .ok_or("The installed system reported success without a recovery key")?
        .to_owned();
    sink.write(&key)?;
    drop(Zeroizing::new(key));
    invoke(
        app,
        "confirm-recovery-saved@installer",
        serde_json::json!({"saved": true}),
    )?;
    if let Some(action) = recipe.finish.power_action() {
        invoke(app, action, serde_json::json!({}))?;
    }
    Ok(())
}

/// Answer each step as `answers` decides, then begin the install that the
/// reviewed target names.
fn drive(app: &mut InstallerApp, answers: &dyn StepAnswers) -> Result<(), String> {
    for _ in 0..32 {
        let step = app.step();
        if step == Step::Install {
            return Err("The installer reached Install before Review could be approved".into());
        }
        for (id, args) in answers.answers(step, app)? {
            invoke(app, &id, args)?;
        }
        if step == Step::Review {
            let target = app
                .console_state()
                .pointer("/storage/confirmation_target")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| "The installer names no reviewed target".to_string())?;
            begin(app, target)?;
            return Ok(());
        }
        advance(app, step)?;
    }
    Err("The installer did not reach Review after 32 reviewed actions".into())
}

/// The install's own report, once the driver has begun it.
fn installed(app: &InstallerApp) -> Result<(), String> {
    if app.install_state() == InstallState::Done {
        return Ok(());
    }
    let tail = app
        .console_state()
        .pointer("/install/log_tail")
        .and_then(Value::as_array)
        .and_then(|lines| lines.last())
        .and_then(Value::as_str)
        .unwrap_or("the privileged helper did not report success")
        .to_owned();
    Err(format!("The installation failed: {tail}"))
}

fn advance(app: &mut InstallerApp, step: Step) -> Result<(), String> {
    invoke(app, "next@installer", serde_json::json!({}))?;
    if app.step() == step {
        return Err(step_error(app, step));
    }
    Ok(())
}

fn step_error(app: &InstallerApp, step: Step) -> String {
    let state = app.console_state();
    let status = state
        .get("status")
        .and_then(Value::as_str)
        .filter(|status| !status.trim().is_empty())
        .unwrap_or("the installer did not advance");
    format!("The {} step could not continue: {status}", step_label(step))
}

fn step_label(step: Step) -> &'static str {
    match step {
        Step::Keyboard => "keyboard",
        Step::Network => "network",
        Step::Disk => "disk",
        Step::Account => "account",
        Step::Options => "options",
        Step::Media => "media",
        Step::Review => "review",
        Step::Install => "install",
    }
}

/// Invoke the installer's `action@resource` with `args`, as its console admits it.
fn invoke(app: &mut InstallerApp, id: &str, args: Value) -> Result<(), String> {
    invoke_confirmed(app, id, args, None)
}

/// Begin the install onto `target`, typing the reviewed target as the phrase its contract asks.
fn begin(app: &mut InstallerApp, target: String) -> Result<(), String> {
    invoke_confirmed(
        app,
        "begin@installer.review",
        serde_json::json!({}),
        Some(Confirmation::Phrase(target)),
    )
}

fn invoke_confirmed(
    app: &mut InstallerApp,
    id: &str,
    args: Value,
    confirmation: Option<Confirmation>,
) -> Result<(), String> {
    let args: Map<String, Value> = match args {
        Value::Object(args) => args,
        _ => Map::new(),
    };
    let (action, resource) = id.split_once('@').unwrap_or((id, ""));
    let published: Vec<_> = app
        .published()
        .iter()
        .map(|row| ui::tilo_actions::Exports::exported(row).clone())
        .collect();
    let address = ui::tilo_actions::api::published(&published, resource, action)
        .ok_or_else(|| format!("{resource} publishes no {action}"))?;
    app.invoke_published(&address, &args, confirmation.as_ref())
        .map(|_| ())
}

#[allow(
    clippy::suspicious_operation_groupings,
    reason = "each line compares one independent reviewed identity field"
)]
fn reviewed_disk<'a>(disks: &'a [Disk], recipe: &DiskRecipe) -> Result<&'a str, String> {
    let matching: Vec<&Disk> = disks
        .iter()
        .filter(|disk| {
            disk.name == recipe.device
                && disk.size_bytes == recipe.size_bytes
                && disk.major_minor == recipe.major_minor
                && disk.wwn == recipe.wwn
                && disk.serial == recipe.serial
                && disk.partition_table == recipe.partition_table
                && disk.partition_table_uuid == recipe.partition_table_uuid
                && disk.logical_sector_size == recipe.logical_sector_size
        })
        .collect();
    match matching.as_slice() {
        [disk] if disk.blocks_install() || disk.read_only => Err(format!(
            "The reviewed destination {} is the running installer medium or is read-only",
            recipe.device
        )),
        [disk] => Ok(disk.name.as_str()),
        [] => Err(format!(
            "The reviewed destination {} no longer matches the actual block device: expected \
             {} bytes, MAJ:MIN {}, {:?} table{}, but that exact identity is not attached. No disk \
             was changed.",
            recipe.device,
            recipe.size_bytes,
            recipe.major_minor,
            recipe.partition_table,
            if recipe.wwn.is_empty() && recipe.serial.is_empty() {
                String::new()
            } else {
                format!(" and identifiers {}/{}", recipe.wwn, recipe.serial)
            }
        )),
        _ => Err(format!(
            "More than one attached disk matches the reviewed destination {}; attach only the \
             reviewed disk and retry",
            recipe.device
        )),
    }
}

struct RecoverySink {
    inner: SinkInner,
}

enum SinkInner {
    File(std::fs::File),
    Tty,
}

impl RecoveryDestination {
    fn open(self) -> Result<RecoverySink, String> {
        let inner = match self {
            Self::File(path) => SinkInner::File(private_io::open_private_output(&path)?),
            Self::Fd(fd) => SinkInner::File(private_io::writable_fd(fd)?),
            Self::Tty => {
                if !private_io::stderr_is_terminal() {
                    return Err(
                        "No private recovery-key destination was supplied and standard error is \
                         not a terminal. Pass --unattended-recovery-fd or \
                         --unattended-recovery-file; the installer will not start an install \
                         whose only unlock fallback would be lost."
                            .into(),
                    );
                }
                SinkInner::Tty
            }
        };
        Ok(RecoverySink { inner })
    }
}

impl RecoverySink {
    fn write(&mut self, key: &str) -> Result<(), String> {
        match &mut self.inner {
            SinkInner::File(file) => writeln!(file, "{key}")
                .and_then(|()| file.flush())
                .and_then(|()| {
                    if file.metadata().is_ok_and(|metadata| metadata.is_file()) {
                        file.sync_all()
                    } else {
                        Ok(())
                    }
                })
                .map_err(|error| format!("The recovery key could not be written: {error}")),
            SinkInner::Tty => {
                eprintln!("Recovery key (store this off this computer): {key}");
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::too_many_lines,
        reason = "in a test these are the assertion, not a hazard"
    )]

    use super::*;
    use crate::setup::destination::installer_app::Protection;
    use crate::setup::destination::testing::{FakeBackend, KEY};
    use serde_json::json;
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;

    const DISK_SECRET: &str = "correct horse battery staple";
    const PIN: &str = "739184";

    fn account_hash() -> String {
        format!("$6$salt${}", "A".repeat(86))
    }

    fn disk() -> Disk {
        Disk {
            size: "40G".into(),
            model: "QEMU HARDDISK".into(),
            major_minor: "252:16".into(),
            serial: "tilo-install-target".into(),
            ..Disk::blank("/dev/vdb", 40 * 1024 * 1024 * 1024)
        }
    }

    struct Refuse;

    impl ProtectionProbe for Refuse {
        fn probe(&mut self) -> Result<ProtectionReport, String> {
            Err("the actual TPM2 did not answer".into())
        }
    }

    struct Probe(ProtectionReport);

    impl ProtectionProbe for Probe {
        fn probe(&mut self) -> Result<ProtectionReport, String> {
            Ok(self.0.clone())
        }
    }

    fn recipe(hash: bool) -> serde_json::Value {
        let mut account = json!({
            "username": "ada",
            "full_name": "Ada Lovelace",
        });
        if hash {
            account["password_sha512_crypt"] = json!(account_hash());
        } else {
            account["password"] = json!("ordinary typed password");
        }
        json!({
            "schema": SCHEMA,
            "account": account,
            "disk": {
                "device": "/dev/vdb",
                "method": "erase",
                "size_bytes": 40u64 * 1024 * 1024 * 1024,
                "major_minor": "252:16",
                "serial": "tilo-install-target",
                "partition_table": "",
                "partition_table_uuid": "",
                "logical_sector_size": 512,
            },
            "protection": {"kind": "passphrase", "secret": DISK_SECRET},
            "data_source": "none",
            "acknowledge_recovery_key": true,
            "preferences": {
                "hostname": "lab-1",
                "locale": "en_US.UTF-8",
                "timezone": "UTC",
                "keyboard": "us",
                "filesystem": "xfs",
            },
            "finish": "stay",
        })
    }

    fn build_app(fake: &Arc<FakeBackend>, protection: Protection) -> InstallerApp {
        let mut app = InstallerApp::with_disks(Vec::new())
            .with_backend(fake.clone())
            .with_protection_for_test(protection);
        app.enable_unattended_mode();
        app
    }

    fn parse(value: &serde_json::Value) -> Recipe {
        Recipe::parse(serde_json::to_vec(value).unwrap().as_slice()).unwrap()
    }

    tilo_test_env::scenario! {
        fn an_unattended_recipe_installs_with_the_protection_it_reviewed;

        phase a_private_hash_recipe_installs_through_published_actions;
        {
            let fake = FakeBackend::with_disks(vec![disk()]);
            let mut app = build_app(
                &fake,
                Protection {
                    tpm2: false,
                    secure_boot: false,
                    kernel_lockdown: false,
                    target_verified_boot: false,
                },
            );
            let recipe = parse(&recipe(true));
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("recovery-key");
            let mut sink = RecoveryDestination::File(path.clone()).open().unwrap();
            let mut probe = Probe(ProtectionReport {
                tpm2: false,
                pin_defensible: false,
                lockout_auth_set: false,
                shared_with_windows: false,
                target_verified_boot: false,
            });

            execute(&mut app, &recipe, &mut probe, &mut sink).unwrap();

            let installs = fake.installs.lock().unwrap().clone();
            assert_eq!(installs.len(), 1);
            let (target, user, password, options) = &installs[0];
            assert_eq!((target.as_str(), user.as_str()), ("/dev/vdb", "ada"));
            assert_eq!(password, &account_hash());
            assert!(options.password_is_hash);
            assert!(options.force_startup_passphrase);
            assert_eq!(options.filesystem, "xfs");
            assert_eq!(options.hostname, "lab-1");
            assert_eq!(options.pin.as_str(), DISK_SECRET);
            assert_eq!(app.install_state(), InstallState::Done);

            let delivered = std::fs::read_to_string(&path).unwrap();
            assert_eq!(delivered.trim(), KEY);
            let state = app.console_state().to_string();
            assert!(
                !state.contains(&account_hash()),
                "the hash reached state: {state}"
            );
            assert!(
                !state.contains(DISK_SECRET),
                "the disk secret reached state"
            );
            assert!(!state.contains(KEY), "the recovery key reached state");
            assert_eq!(app.console_state()["unattended"]["active"], true);
        }

        phase without_protection_the_account_password_is_the_startup_secret;
        {
            let fake = FakeBackend::with_disks(vec![disk()]);
            let mut app = build_app(
                &fake,
                Protection {
                    tpm2: false,
                    secure_boot: false,
                    kernel_lockdown: false,
                    target_verified_boot: false,
                },
            );
            let mut value = recipe(false);
            value.as_object_mut().unwrap().remove("protection");
            let recipe = parse(&value);
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("recovery-key");
            let mut sink = RecoveryDestination::File(path.clone()).open().unwrap();
            let mut probe = Probe(ProtectionReport {
                tpm2: false,
                pin_defensible: false,
                lockout_auth_set: false,
                shared_with_windows: false,
                target_verified_boot: false,
            });

            execute(&mut app, &recipe, &mut probe, &mut sink).unwrap();

            let installs = fake.installs.lock().unwrap().clone();
            assert_eq!(installs.len(), 1);
            let (_, _, password, options) = &installs[0];
            assert_eq!(password, "ordinary typed password");
            assert_eq!(options.pin.as_str(), "ordinary typed password");
            assert!(!options.password_is_hash);
            assert_eq!(app.install_state(), InstallState::Done);
            assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), KEY);
        }

        phase tpm2_requires_the_actual_probe_and_uses_the_reviewed_pin;
        {
            let fake = FakeBackend::with_disks(vec![disk()]);
            let mut app = build_app(
                &fake,
                Protection {
                    tpm2: true,
                    secure_boot: true,
                    kernel_lockdown: true,
                    target_verified_boot: true,
                },
            );
            let mut value = recipe(false);
            value["protection"] = json!({"kind": "tpm2", "secret": PIN});
            let recipe = parse(&value);
            let mut sink =
                RecoveryDestination::File(tempfile::tempdir().unwrap().path().join("recovery-key"))
                    .open()
                    .unwrap();
            let mut probe = Probe(ProtectionReport {
                tpm2: true,
                pin_defensible: false,
                lockout_auth_set: false,
                shared_with_windows: false,
                target_verified_boot: true,
            });

            execute(&mut app, &recipe, &mut probe, &mut sink).unwrap();
            let installs = fake.installs.lock().unwrap().clone();
            assert_eq!(installs.len(), 1);
            assert_eq!(installs[0].3.pin.as_str(), PIN);
            assert!(!installs[0].3.force_startup_passphrase);
            assert!(!installs[0].3.password_is_hash);
        }

        phase an_explicit_passphrase_plan_survives_a_tpm_verified_target;
        {
            let fake = FakeBackend::with_disks(vec![disk()]);
            let mut app = build_app(
                &fake,
                Protection {
                    tpm2: true,
                    secure_boot: true,
                    kernel_lockdown: true,
                    target_verified_boot: true,
                },
            );
            let recipe = parse(&recipe(false));
            let mut sink =
                RecoveryDestination::File(tempfile::tempdir().unwrap().path().join("recovery-key"))
                    .open()
                    .unwrap();
            let mut probe = Probe(ProtectionReport {
                tpm2: true,
                pin_defensible: false,
                lockout_auth_set: false,
                shared_with_windows: false,
                target_verified_boot: true,
            });

            execute(&mut app, &recipe, &mut probe, &mut sink).unwrap();
            let installs = fake.installs.lock().unwrap().clone();
            assert_eq!(installs.len(), 1);
            assert_eq!(installs[0].3.pin.as_str(), DISK_SECRET);
            assert!(installs[0].3.force_startup_passphrase);
            assert_eq!(
                app.console_state()["account"]["secret_policy"],
                "passphrase"
            );
        }
    }

    tilo_test_env::scenario! {
        fn an_unattended_install_refuses_before_any_mutation;

        phase a_failed_hardware_probe_refuses_before_disk_mutation_and_leaves_the_wizard;
        {
            let fake = FakeBackend::with_disks(vec![disk()]);
            let mut app = build_app(
                &fake,
                Protection {
                    tpm2: true,
                    secure_boot: true,
                    kernel_lockdown: true,
                    target_verified_boot: true,
                },
            );
            let mut value = recipe(false);
            value["protection"] = json!({"kind": "tpm2", "secret": PIN});
            let recipe = parse(&value);
            let mut sink =
                RecoveryDestination::File(tempfile::tempdir().unwrap().path().join("recovery-key"))
                    .open()
                    .unwrap();
            let error = execute(&mut app, &recipe, &mut Refuse, &mut sink).unwrap_err();
            assert!(error.contains("actual TPM2"));
            assert!(fake.installs.lock().unwrap().is_empty());

            app.note_unattended_error(error);
            let state = app.console_state();
            assert_eq!(state["unattended"]["active"], true);
            assert_eq!(
                state["unattended"]["error"],
                "the actual TPM2 did not answer"
            );
            assert_eq!(state["step"], "keyboard");
            let console = crate::backend::destination::console::ConsoleServer::new(
                crate::setup::destination::effects::PROVIDER,
            );
            let dump: Value = serde_json::from_str(
                &console.exchange(&mut installer_app::Console(&mut app), r#"{"op":"state_dump"}"#),
            )
            .unwrap();
            assert_eq!(
                dump["state"]["unattended"]["error"],
                "the actual TPM2 did not answer"
            );
            let asked = tilo_action_line::frame_line(
                ui::tilo_actions::remote::RemoteActionMessage::CatalogueRequest {
                    correlation: 1,
                    query: ui::tilo_actions::remote::CatalogueQuery::default(),
                },
            );
            let listed: Value =
                serde_json::from_str(&console.exchange(&mut installer_app::Console(&mut app), &asked)).unwrap();
            assert!(
                listed["message"]["CatalogueResponse"]["result"]["Ok"]["rows"]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty()),
                "the recoverable console stays live: {listed}"
            );
        }

        phase a_changed_disk_identity_refuses_and_names_the_reviewed_target;
        {
            let fake = FakeBackend::with_disks(vec![disk()]);
            let mut app = build_app(
                &fake,
                Protection {
                    tpm2: false,
                    secure_boot: false,
                    kernel_lockdown: false,
                    target_verified_boot: false,
                },
            );
            let mut value = recipe(false);
            value["disk"]["size_bytes"] = json!(41u64 * 1024 * 1024 * 1024);
            let recipe = parse(&value);
            let mut sink =
                RecoveryDestination::File(tempfile::tempdir().unwrap().path().join("recovery-key"))
                    .open()
                    .unwrap();
            let mut probe = Probe(ProtectionReport {
                tpm2: false,
                pin_defensible: false,
                lockout_auth_set: false,
                shared_with_windows: false,
                target_verified_boot: false,
            });

            let error = execute(&mut app, &recipe, &mut probe, &mut sink).unwrap_err();
            assert!(
                error.contains("no longer matches the actual block device"),
                "{error}"
            );
            assert!(error.contains("/dev/vdb"), "{error}");
            assert!(fake.installs.lock().unwrap().is_empty());

            app.note_unattended_error(error);
            assert_eq!(app.console_state()["step"], "disk");
            assert!(
                app.console_state()["unattended"]["error"]
                    .as_str()
                    .is_some()
            );
        }

        phase malformed_or_incomplete_recipes_are_refused_without_guessing;
        {
            for mutate in [
                |value: &mut serde_json::Value| value["uid"] = json!(1000),
                |value: &mut serde_json::Value| {
                    value["account"]["password"] = json!("also a password");
                },
                |value: &mut serde_json::Value| {
                    value["account"]["password_sha512_crypt"] = json!("not-a-hash");
                    value["account"].as_object_mut().unwrap().remove("password");
                },
                |value: &mut serde_json::Value| value["data_source"] = json!("this_computer"),
                |value: &mut serde_json::Value| value["acknowledge_recovery_key"] = json!(false),
                |value: &mut serde_json::Value| value["disk"]["method"] = json!("alongside"),
                |value: &mut serde_json::Value| value["disk"]["partition_table"] = json!("dos"),
                |value: &mut serde_json::Value| value["protection"]["kind"] = json!("auto"),
                |value: &mut serde_json::Value| {
                    value.as_object_mut().unwrap().remove("protection");
                },
                |value: &mut serde_json::Value| value["schema"] = json!(2),
            ] {
                let mut value = recipe(true);
                mutate(&mut value);
                assert!(
                    Recipe::parse(serde_json::to_vec(&value).unwrap().as_slice()).is_err(),
                    "accepted {value}"
                );
            }
        }

        phase a_console_bind_failure_is_a_clear_refusal_before_any_mutation;
        {
            use std::os::unix::fs::PermissionsExt as _;
            let directory = tempfile::tempdir().unwrap();
            let shared = directory.path().join("shared");
            std::fs::create_dir(&shared).unwrap();
            std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
            let endpoint =
                crate::backend::destination::console::Endpoint::Socket(shared.join("installer.sock"));
            let error = start_console(
                crate::setup::destination::effects::PROVIDER,
                vec![endpoint],
                false,
                None,
            )
            .err()
            .expect("a shared socket directory must be refused, not served empty");
            assert!(error.contains("No console socket is available"), "{error}");
            assert!(
                error.contains("installer.sock"),
                "the failure names the path: {error}"
            );
            assert!(
                error.contains("closed to everyone else") || error.contains("Permission denied"),
                "the failure carries the bind reason: {error}"
            );
            assert!(
                !shared.join("installer.sock").exists(),
                "a refused bind must not leave a socket behind"
            );

            let error = start_console(
                crate::setup::destination::effects::PROVIDER,
                Vec::new(),
                false,
                None,
            )
            .err()
            .expect("no endpoint and no terminal has no interactive continuation");
            assert!(error.contains("No console socket is available"), "{error}");
            assert!(error.contains("terminal"), "{error}");
        }
    }

    tilo_test_env::scenario! {
        fn unattended_input_and_output_stay_private;

        phase invocation_reads_descriptors_and_never_takes_recipe_content_from_argv;
        {
            assert!(
                Invocation::from_args(Vec::<OsString>::new())
                    .unwrap()
                    .is_none()
            );
            assert!(
                Invocation::from_args([OsString::from("--shots"), OsString::from("x")])
                    .unwrap()
                    .is_none()
            );
            let invocation = Invocation::from_args([
                OsString::from("--unattended-fd"),
                OsString::from("3"),
                OsString::from("--unattended-recovery-fd"),
                OsString::from("4"),
            ])
            .unwrap()
            .unwrap();
            assert_eq!(invocation.recipe, RecipeSource::Fd(3));
            assert_eq!(invocation.recovery, RecoveryDestination::Fd(4));
            for bad in [
                vec!["--unattended-fd", "2"],
                vec!["--unattended-fd", "3", "--unattended-file", "/x"],
                vec!["--unattended-file", "relative.json"],
                vec![
                    "--unattended-fd",
                    "3",
                    "--unattended-recovery-fd",
                    "4",
                    "--unattended-recovery-file",
                    "/x",
                ],
                vec!["--unattended-fd", "3", "--password", "secret"],
            ] {
                assert!(
                    Invocation::from_args(bad.iter().map(OsString::from)).is_err(),
                    "accepted {bad:?}"
                );
            }
        }

        phase private_recipe_input_is_no_follow_and_owner_only;
        {
            use std::os::unix::fs::PermissionsExt as _;
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("recipe.json");
            std::fs::write(&path, serde_json::to_vec(&recipe(true)).unwrap()).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            let error = RecipeSource::File(path.clone())
                .read()
                .err()
                .expect("a shared recipe must be refused");
            assert!(error.contains("readable by another account"), "{error}");

            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(
                RecipeSource::File(path.clone()).read().unwrap().schema,
                SCHEMA
            );

            let link = directory.path().join("recipe-link.json");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            let error = RecipeSource::File(link)
                .read()
                .err()
                .expect("a linked recipe must be refused");
            assert!(error.contains("without following a link"), "{error}");
        }

        phase recovery_output_refuses_to_overwrite_an_existing_path;
        {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("recovery-key");
            std::fs::write(&path, b"sentinel").unwrap();
            let error = RecoveryDestination::File(path.clone())
                .open()
                .err()
                .expect("an existing recovery-key path must be refused");
            assert!(error.contains("could not be created privately"), "{error}");
            assert_eq!(std::fs::read(&path).unwrap(), b"sentinel");
        }

        phase sha512_crypt_accepts_the_canonical_shape_and_refuses_lookalikes;
        {
            assert!(valid_sha512_crypt(&account_hash()));
            assert!(valid_sha512_crypt(&format!(
                "$6$rounds=5000$salt${}",
                "A".repeat(86)
            )));
            for bad in [
                "",
                "$6$salt$short",
                "$6$salt$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                "$5$salt$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                "$6$rounds=099$salt$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                "$6$salt$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA!",
            ] {
                assert!(!valid_sha512_crypt(bad), "accepted {bad}");
            }
        }

        phase recipe_errors_redact_every_secret_they_are_given;
        {
            let plaintext = parse(&recipe(false));
            let message = format!(
                "password {} disk {}",
                "ordinary typed password", DISK_SECRET
            );
            let redacted = plaintext.redact(&message);
            assert!(!redacted.contains("ordinary typed password"));
            assert!(!redacted.contains(DISK_SECRET));
            assert!(redacted.contains("[redacted]"));

            let hashed = parse(&recipe(true));
            let message = format!("hash {} disk {}", account_hash(), DISK_SECRET);
            let redacted = hashed.redact(&message);
            assert!(!redacted.contains(&account_hash()));
            assert!(!redacted.contains(DISK_SECRET));
            assert!(redacted.contains("[redacted]"));
        }
    }

    #[test]
    fn no_discovered_endpoint_with_a_terminal_binds_an_owned_fallback_and_stays_controllable() {
        let fake = FakeBackend::with_disks(vec![disk()]);
        let mut app = build_app(
            &fake,
            Protection {
                tpm2: false,
                secure_boot: false,
                kernel_lockdown: false,
                target_verified_boot: false,
            },
        );
        let directory = tempfile::tempdir().unwrap();
        let console = start_console(
            crate::setup::destination::effects::PROVIDER,
            Vec::new(),
            true,
            Some(directory.path().to_path_buf()),
        )
        .unwrap();
        let socket = console
            .socket_path()
            .expect("fallback socket")
            .to_path_buf();
        assert!(socket.exists(), "the reported socket must be the bound one");
        assert!(
            console
                .instructions()
                .iter()
                .any(|line| line.contains(socket.to_string_lossy().as_ref())),
            "the continuation names the actual socket: {:?}",
            console.instructions()
        );

        let invalid = Recipe::parse(br#"{"schema":1,"account":{}}"#)
            .err()
            .expect("an incomplete recipe is refused");
        app.note_unattended_error(invalid);
        let mut client = UnixStream::connect(&socket).unwrap();
        writeln!(client, r#"{{"op":"state_dump"}}"#).unwrap();
        tilo_test_env::recv(
            "the wake a queued request gives the owner instead of leaving it to a poll",
            &console.wake,
        );
        assert_eq!(drain_console(&mut app, &console.server), 1);
        client
            .set_read_timeout(Some(tilo_test_env::hang_bound()))
            .unwrap();
        let mut reply = String::new();
        BufReader::new(client).read_line(&mut reply).unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        assert!(reply.get("state").is_some(), "{reply}");
        assert_eq!(reply["state"]["unattended"]["active"], true);
        assert!(
            reply["state"]["unattended"]["error"]
                .as_str()
                .is_some_and(|error| !error.is_empty())
        );
    }

    #[test]
    fn planned_failure_without_console_port_reboots_to_retained_os() {
        use crate::backend::destination::install::PowerAction;

        let fake = FakeBackend::with_disks(vec![disk()]);
        let mut app = build_app(
            &fake,
            Protection {
                tpm2: false,
                secure_boot: false,
                kernel_lockdown: false,
                target_verified_boot: false,
            },
        );
        app.enable_unattended_mode();

        // No console at all (bare metal without XDG_RUNTIME_DIR or virtio port):
        // must reboot back to the retained OS rather than stranding the server.
        let err = handle_planned_error(&mut app, None, "enrollment timed out").unwrap_err();
        assert!(err.to_string().contains("enrollment timed out"));
        assert_eq!(*fake.power.lock().unwrap(), vec![PowerAction::Reboot]);
        assert_eq!(
            app.console_state()["unattended"]["error"].as_str(),
            Some("enrollment timed out")
        );

        // Socket-only console (bare metal with XDG_RUNTIME_DIR but no hypervisor
        // virtio-serial port): still reboots back to the retained OS.
        fake.power.lock().unwrap().clear();
        let directory = tempfile::tempdir().unwrap();
        let socket_only = start_console(
            crate::setup::destination::effects::PROVIDER,
            Vec::new(),
            true,
            Some(directory.path().to_path_buf()),
        )
        .unwrap();
        assert!(!socket_only.has_port());
        let err =
            handle_planned_error(&mut app, Some(&socket_only), "network unreachable").unwrap_err();
        assert!(err.to_string().contains("network unreachable"));
        assert_eq!(*fake.power.lock().unwrap(), vec![PowerAction::Reboot]);
    }

    #[test]
    fn plan_failure_diagnostic_formats_redacts_filters_and_writes_to_esp_path() {
        assert_eq!(format_utc_timestamp(0), "unix:0");
        assert_eq!(format_utc_timestamp(1_796_538_506), "unix:1796538506");

        let hex_secret = "a1b2c3d4".repeat(8);
        assert_eq!(hex_secret.len(), 64);

        let mut installer_lines = Vec::new();
        for idx in 0..95 {
            installer_lines.push(format!("installer line {idx}"));
            installer_lines.push(format!("DEBUG noq_proto::connection noise {idx}"));
        }
        installer_lines.push("recovery-key: ABCD-1234-EFGH-5678-IJKL-9012".into());
        installer_lines.push("::tilo-recovery-key::raw-key-material".into());
        installer_lines.push("auth Token=topsecretvalue".into());
        installer_lines.push("disk passphrase=my-disk-pass".into());
        installer_lines.push("client SECRET value".into());
        installer_lines.push(format!("key material {hex_secret} end"));
        let installer_raw = installer_lines.join("\n");

        let runtime_raw = [
            "INFO tilo_runtime: starting",
            "TRACE noq_proto::frame dropped packet",
            "WARN tilo_runtime: enrollment timed out",
            "bearer token: xyz-123",
        ]
        .join("\n");

        let formatted = format_plan_failure_diagnostic(
            "2026-12-06T06:28:26Z",
            "The installation failed: enrollment timed out",
            &installer_raw,
            &runtime_raw,
        );

        assert!(formatted.contains("timestamp_utc: 2026-12-06T06:28:26Z\n"));
        assert!(formatted.contains("error: The installation failed: enrollment timed out\n"));
        assert!(formatted.contains("=== journalctl -b 0 -t tilo-installer -t tilo-install ==="));
        assert!(formatted.contains("=== journalctl -b 0 -u tilo-runtime.service ==="));
        assert!(formatted.contains("INFO tilo_runtime: starting"));
        assert!(formatted.contains("WARN tilo_runtime: enrollment timed out"));
        assert!(formatted.contains("installer line 94"));
        assert!(
            !formatted.contains("installer line 0\n"),
            "older lines beyond the 80-line cap must be trimmed"
        );
        assert!(!formatted.contains("noq_proto"));
        assert!(!formatted.contains("ABCD-1234"));
        assert!(!formatted.contains("raw-key-material"));
        assert!(!formatted.contains("topsecretvalue"));
        assert!(!formatted.contains("my-disk-pass"));
        assert!(!formatted.contains("client SECRET"));
        assert!(!formatted.contains(&hex_secret));
        assert!(!formatted.contains("xyz-123"));
        assert!(formatted.contains("[redacted]"));

        let esp_dir = tempfile::tempdir().unwrap();
        let written = write_plan_failure_diagnostic_to(esp_dir.path(), &formatted).unwrap();
        assert_eq!(written, esp_dir.path().join(PLAN_FAILURE_LOG_RELATIVE));
        assert_eq!(std::fs::read_to_string(&written).unwrap(), formatted);

        let helper_out = format!(
            "{PLAN_FAILURE_INSTALLER_MARKER}\nline a\n{PLAN_FAILURE_RUNTIME_MARKER}\nline b\n"
        );
        let (inst, rt) = split_helper_journals(&helper_out);
        assert_eq!(inst, "line a\n");
        assert_eq!(rt, "line b\n");
    }
}
