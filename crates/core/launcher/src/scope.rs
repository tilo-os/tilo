//! Asking the systemd user manager for a scope.
//!
//! Every launch runs in a cgroup of its own, in `app.slice` and part of the graphical
//! session target, and of the service that started it: a launch the device's daemon makes ends
//! when that daemon stops or restarts, as everything else the daemon runs does, instead of
//! living on beside the next daemon.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The systemd user manager's D-Bus front end.
pub const BUSCTL: &str = "/usr/bin/busctl";

/// Stopping this target at logout stops every app's scope.
const SESSION_TARGET: &str = "tilo-graphical-session.target";

/// The slice every app scope lives in, per the desktop-environment convention
/// (<https://systemd.io/DESKTOP_ENVIRONMENTS>).
pub const APP_SLICE: &str = "app.slice";

/// Unit name prefix of a launch's own scope ([`unit_name`]).
pub const UNIT_PREFIX: &str = "app-tilo-";

/// What the kernel's OOM killer ends in a launch's scope. systemd writes the scope's
/// `memory.oom.group` from its `OOMPolicy`, and writes it again whenever it applies the scope's
/// settings, so the policy is the one place it is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Oom {
    /// A Tilo app is one program: when the kernel picks any of it, all of it ends (`kill`), and the
    /// session says it ran out of memory.
    WholeApp,
    /// A machine's own app may start programs of the person's (a language server in a terminal):
    /// only the process picked ends, and the app sees its child end like any crash (`continue`).
    OneProcess,
}

impl Oom {
    const fn policy(self) -> &'static str {
        match self {
            Self::WholeApp => "kill",
            Self::OneProcess => "continue",
        }
    }
}

/// The longest unit name systemd accepts.
const UNIT_NAME_MAX: usize = 255;

/// How long the manager gets to move this process once it accepted the scope.
pub const JOIN_TIMEOUT: Duration = Duration::from_secs(1);

/// `app-tilo-<app id>-<pid>.scope`, with the id escaped as a unit name must be: `-` separates the
/// name's fields, so it and anything else outside `[A-Za-z0-9:_.]` becomes `\xNN`.
#[must_use]
pub fn unit_name(app_id: &str, pid: u32) -> Option<String> {
    let escaped = escape_name(app_id)?;
    let unit = format!("{UNIT_PREFIX}{escaped}-{pid}.scope");
    (unit.len() <= UNIT_NAME_MAX).then_some(unit)
}

/// `name` escaped as systemd escapes a unit name's field: `-` separates fields, so it and anything else
/// outside `[A-Za-z0-9:_.]` becomes `\xNN`.
#[must_use]
pub fn escape_name(name: &str) -> Option<String> {
    use std::fmt::Write as _;
    let mut escaped = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'.') {
            escaped.push(char::from(byte));
        } else {
            let _ = write!(escaped, "\\x{byte:02x}");
        }
    }
    (!escaped.is_empty()).then_some(escaped)
}

/// The inverse of [`escape_name`].
#[must_use]
pub fn unescape_name(escaped: &str) -> String {
    let bytes = escaped.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let hex = bytes
            .get(at..at.saturating_add(4))
            .filter(|run| run.starts_with(b"\\x"))
            .and_then(|run| std::str::from_utf8(run.get(2..)?).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        if let Some(decoded) = hex {
            out.push(decoded);
            at = at.saturating_add(4);
        } else {
            out.push(byte);
            at = at.saturating_add(1);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether this machine has a systemd user manager for a launch to join a scope of: the `busctl`
/// that asks it over the user bus, and the manager itself listening on the private socket it makes
/// in this account's runtime directory.
///
/// A server and a container have neither: no login's user manager, and no bus of a person's to
/// reach one over. A launch there is a launch with no session to join, which runs in the cgroup it
/// shares, and it must take that path rather than ask a bus that is not there.
#[must_use]
pub fn user_manager() -> bool {
    Path::new(BUSCTL).is_file()
        && tilo_paths::xdg::runtime_dir_or_default()
            .join("systemd/private")
            .exists()
}

/// Move this process into a new scope for `app_id` through the system's `busctl`, waiting until the
/// move is visible in `/proc/self/cgroup`.
///
/// # Errors
///
/// [`user_manager`] is false, or the manager refused the scope or did not move this process in it
/// within [`JOIN_TIMEOUT`]. A launch takes the first as the no-session path; see [`user_manager`].
pub fn join(app_id: &str, description: &str, oom: Oom) -> Result<String, String> {
    let busctl = Path::new(BUSCTL);
    if !user_manager() {
        return Err(format!(
            "no {BUSCTL} or systemd user manager to join a scope of"
        ));
    }
    join_with(busctl, app_id, description, oom, JOIN_TIMEOUT)
}

/// [`join`] with the manager's front end and the join wait supplied.
pub fn join_with(
    busctl: &Path,
    app_id: &str,
    description: &str,
    oom: Oom,
    timeout: Duration,
) -> Result<String, String> {
    let pid = std::process::id();
    let unit = unit_name(app_id, pid).ok_or_else(|| "its id cannot name a unit".to_string())?;
    let started_by = started_by();
    join_unit(
        busctl,
        &unit,
        &request_args(&unit, pid, description, oom, started_by.as_deref()),
        timeout,
    )
}

/// Where a launch the device's app host starts of `app_id` runs, as this process (`pid`) whose
/// `/proc/self/cgroup` text is `cgroup` lays it out: a cgroup of its own named as a scope of
/// the app ([`unit_name`]) below the host's service, which systemd delegates to the account the
/// apps run as (`tilo-app-host@.service`). The files mount names the app's requests by it, as it
/// names a launch in a person's session by its scope; the app's sandbox has no cgroup tree to
/// move itself by.
#[must_use]
pub fn delegated_scope(cgroup: &str, app_id: &str, pid: u32) -> Option<std::path::PathBuf> {
    let own = cgroup
        .lines()
        .find_map(|line| line.strip_prefix("0::"))?
        .trim_end();
    let service = own.rsplit('/').next()?;
    if !service.ends_with(".service") {
        return None;
    }
    let below = own.trim_start_matches('/');
    Some(
        Path::new(crate::app_cgroup::CGROUP_ROOT)
            .join(below)
            .join(unit_name(app_id, pid)?),
    )
}

/// Move this process into its launch's own cgroup below the app host's service
/// ([`delegated_scope`]), and return where it is.
///
/// # Errors
/// This process is in no service's cgroup, or the cgroup could not be made or entered.
pub fn join_delegated(app_id: &str) -> Result<std::path::PathBuf, String> {
    let cgroup = std::fs::read_to_string("/proc/self/cgroup")
        .map_err(|error| format!("the process's cgroup is unreadable: {error}"))?;
    let pid = std::process::id();
    let dir = delegated_scope(&cgroup, app_id, pid)
        .ok_or_else(|| format!("{app_id} is started by no service a cgroup can be made under"))?;
    match std::fs::create_dir(&dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    }
    std::fs::write(dir.join("cgroup.procs"), pid.to_string())
        .map_err(|error| format!("{}: {error}", dir.display()))?;
    Ok(dir)
}

/// The service this process runs in before it joins a scope of its own: the unit that started it,
/// which its scope is part of ([`request_args`]).
#[must_use]
pub fn started_by() -> Option<String> {
    let cgroup = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    service_of(&cgroup).map(str::to_owned)
}

/// The service a `/proc/<pid>/cgroup` text places a process in directly; never the user manager
/// itself (`user@<uid>.service`), whose stop is the login's end.
#[must_use]
pub fn service_of(cgroup: &str) -> Option<&str> {
    let unit = cgroup
        .lines()
        .find_map(|line| line.strip_prefix("0::"))?
        .trim_end()
        .rsplit('/')
        .next()?;
    (unit.ends_with(".service") && !unit.starts_with("user@")).then_some(unit)
}

/// Run one `StartTransientUnit` call of a scope that holds this process and wait until the move into
/// `unit` is visible in `/proc/self/cgroup`.
fn join_unit(
    busctl: &Path,
    unit: &str,
    args: &[String],
    timeout: Duration,
) -> Result<String, String> {
    // `StartTransientUnit` answers once the start job is queued, before the move, hence the wait on
    // this process's own cgroup below.
    let output = Command::new(busctl)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("running {}: {error}", busctl.display()))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let deadline = Instant::now().checked_add(timeout);
    loop {
        let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        if cgroup_is_unit(&cgroup, unit) {
            return Ok(unit.to_string());
        }
        if deadline.is_none_or(|deadline| Instant::now() >= deadline) {
            return Err(format!(
                "{unit} was accepted but not joined within {timeout:?}"
            ));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// `busctl` arguments for `StartTransientUnit` of a scope holding `pid`, part of the session target
/// and of `started_by`, the service that started it, where a service did.
#[must_use]
pub fn request_args(
    unit: &str,
    pid: u32,
    description: &str,
    oom: Oom,
    started_by: Option<&str>,
) -> Vec<String> {
    let part_of: Vec<String> = std::iter::once(SESSION_TARGET)
        .chain(started_by)
        .map(str::to_owned)
        .collect();
    let mut properties: Vec<Vec<String>> = vec![
        vec!["PIDs".into(), "au".into(), "1".into(), pid.to_string()],
        vec!["Slice".into(), "s".into(), APP_SLICE.into()],
        vec![
            "CollectMode".into(),
            "s".into(),
            "inactive-or-failed".into(),
        ],
        [
            vec!["PartOf".into(), "as".into(), part_of.len().to_string()],
            part_of,
        ]
        .concat(),
        vec!["OOMPolicy".into(), "s".into(), oom.policy().into()],
    ];
    // The person just asked for this app: it is born in the startup tier and served before everything
    // else while it opens, then the session moves it to the tier of what the person can see (see
    // `priority`).
    let tier = crate::priority::tier_properties(
        crate::priority::Tier::Startup,
        crate::priority::mem_total_bytes(),
    );
    properties.extend(
        tier.iter()
            .map(|p| crate::priority::dbus_property_args(p).to_vec()),
    );
    let description: String = description.chars().filter(|c| !c.is_control()).collect();
    if !description.trim().is_empty() {
        properties.push(vec!["Description".into(), "s".into(), description]);
    }
    start_args(unit, properties)
}

/// `busctl --user call … StartTransientUnit` of `unit` with `properties`, each a `name signature
/// value…` run.
fn start_args(unit: &str, properties: Vec<Vec<String>>) -> Vec<String> {
    let mut args: Vec<String> = [
        "--user",
        "--timeout=2",
        "call",
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
        "StartTransientUnit",
        "ssa(sv)a(sa(sv))",
    ]
    .map(String::from)
    .to_vec();
    args.push(unit.to_string());
    args.push("fail".into());
    args.push(properties.len().to_string());
    args.extend(properties.into_iter().flatten());
    args.push("0".into());
    args
}

/// Whether a `/proc/<pid>/cgroup` text places the process in `unit`.
#[must_use]
pub fn cgroup_is_unit(cgroup: &str, unit: &str) -> bool {
    cgroup
        .lines()
        .any(|line| line.rsplit('/').next() == Some(unit))
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn a_scope_request_is_exact_and_a_refusal_is_a_reason;

        phase a_scope_request_names_its_unit_slice_session_and_process;
        {
            let request = request_args(
                "app-tilo-com.spotify.Client-42.scope",
                42,
                "Spo\ntify",
                Oom::OneProcess,
                None,
            );
            let tier = crate::priority::tier_properties(
                crate::priority::Tier::Startup,
                crate::priority::mem_total_bytes(),
            );
            let mut request = request;
            let at = request
                .iter()
                .position(|a| a == "Description")
                .expect("description");
            let tier_args: Vec<String> = tier
                .iter()
                .flat_map(crate::priority::dbus_property_args)
                .collect();
            assert_eq!(request[at - tier_args.len()..at], tier_args[..]);
            request.drain(at - tier_args.len()..at);
            assert_eq!(request[10], (6 + tier.len()).to_string());
            request[10] = "6".into();
            assert_eq!(
                request,
                [
                    "--user",
                    "--timeout=2",
                    "call",
                    "org.freedesktop.systemd1",
                    "/org/freedesktop/systemd1",
                    "org.freedesktop.systemd1.Manager",
                    "StartTransientUnit",
                    "ssa(sv)a(sa(sv))",
                    "app-tilo-com.spotify.Client-42.scope",
                    "fail",
                    "6",
                    "PIDs",
                    "au",
                    "1",
                    "42",
                    "Slice",
                    "s",
                    "app.slice",
                    "CollectMode",
                    "s",
                    "inactive-or-failed",
                    "PartOf",
                    "as",
                    "1",
                    "tilo-graphical-session.target",
                    // One process killed for memory must not take down the app.
                    "OOMPolicy",
                    "s",
                    "continue",
                    "Description",
                    "s",
                    "Spotify",
                    "0",
                ]
            );
            assert_eq!(
                unit_name("com.spotify.Client", 42).as_deref(),
                Some("app-tilo-com.spotify.Client-42.scope")
            );
            assert_eq!(
                unit_name("so.tilo.terminal", 7).as_deref(),
                Some("app-tilo-so.tilo.terminal-7.scope")
            );
            assert_eq!(
                unit_name("org.gnome.Text-Editor", 1).as_deref(),
                Some("app-tilo-org.gnome.Text\\x2dEditor-1.scope")
            );
            assert_eq!(
                unit_name("a b/c", 1).as_deref(),
                Some("app-tilo-a\\x20b\\x2fc-1.scope")
            );
            // A launch the daemon made stops with the daemon, so a restart leaves none behind.
            let request = request_args(
                "app-tilo-so.tilo.mail-7.scope",
                7,
                "Mail",
                Oom::WholeApp,
                Some("tilo-peer.service"),
            );
            let part_of = request
                .iter()
                .position(|a| a == "PartOf")
                .expect("part of");
            assert_eq!(
                request[part_of..part_of + 5],
                [
                    "PartOf",
                    "as",
                    "2",
                    "tilo-graphical-session.target",
                    "tilo-peer.service"
                ]
            );
            assert_eq!(
                service_of(
                    "0::/user.slice/user-1000.slice/user@1000.service/app.slice/tilo-peer.service\n"
                ),
                Some("tilo-peer.service")
            );
            assert_eq!(
                service_of("0::/user.slice/user-1000.slice/user@1000.service\n"),
                None,
                "the user manager is the login, not a service that started the app"
            );
            assert_eq!(
                service_of(
                    "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-tilo-a-7.scope\n"
                ),
                None
            );
            assert_eq!(service_of("1:name=systemd:/x.service\n"), None);
            assert_eq!(unit_name("", 1), None);
            assert_eq!(unit_name(&"x".repeat(250), 1), None);
            assert!(cgroup_is_unit(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-tilo-a\\x2db-7.scope\n",
                "app-tilo-a\\x2db-7.scope"
            ));
            assert!(!cgroup_is_unit(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-cursor-1.scope\n",
                "app-tilo-a\\x2db-7.scope"
            ));
        }

        phase an_unreachable_or_refusing_manager_is_a_reason_not_a_panic;
        {
            use std::os::unix::fs::PermissionsExt as _;

            let dir = tempfile::tempdir().expect("scratch directory");
            let stand_in = |name: &str, status: u8| {
                let path = dir.path().join(name);
                std::fs::write(
                    &path,
                    format!(
                        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.argv\"\n\
                     echo 'Failed to connect to user scope bus' >&2\nexit {status}\n"
                    ),
                )
                .expect("write the stand-in busctl");
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                    .expect("make the stand-in executable");
                path
            };
            let pid = std::process::id();
            {
                let busctl = stand_in("refusing-busctl", 1);
                let error = join_with(&busctl, "so.tilo.notes", "Notes", Oom::WholeApp, Duration::from_millis(20))
                    .expect_err("a refusal is reported");
                assert!(error.contains("user scope bus"), "{error}");
                let argv = std::fs::read_to_string(dir.path().join("refusing-busctl.argv"))
                    .expect("the manager was asked");
                assert_eq!(
                    argv.lines().map(str::to_string).collect::<Vec<_>>(),
                    request_args(
                        &format!("app-tilo-so.tilo.notes-{pid}.scope"),
                        pid,
                        "Notes",
                        Oom::WholeApp,
                        started_by().as_deref(),
                    )
                );
                // A Tilo app ends whole when the kernel picks any of it.
                assert!(argv.contains("OOMPolicy\ns\nkill\n"), "{argv}");
            }
            {
                let busctl = stand_in("accepting-busctl", 0);
                let error = join_with(&busctl, "so.tilo.notes", "Notes", Oom::WholeApp, Duration::from_millis(20))
                    .expect_err("the process never moved");
                assert!(error.contains("not joined"), "{error}");
            }
            {
                let error = join_with(
                    &dir.path().join("absent-busctl"),
                    "so.tilo.notes",
                    "Notes",
                    Oom::WholeApp,
                    Duration::from_millis(20),
                )
                .expect_err("no busctl to run");
                assert!(error.contains("absent-busctl"), "{error}");
            }
        }
    }

    /// A launch the device's app host starts runs in a cgroup of its own below the host's
    /// service, named as the app's scope, which the files mount names its requests by; a
    /// process in no service's cgroup has none.
    #[test]
    fn a_hosted_launch_runs_in_its_apps_cgroup_below_the_hosts_service() {
        assert_eq!(
            delegated_scope(
                "0::/system.slice/system-tilo\\x2dapp\\x2dhost.slice/tilo-app-host@3.service\n",
                "so.tilo.discord",
                41,
            ),
            Some(std::path::PathBuf::from(
                "/sys/fs/cgroup/system.slice/system-tilo\\x2dapp\\x2dhost.slice/\
                 tilo-app-host@3.service/app-tilo-so.tilo.discord-41.scope"
            ))
        );
        assert_eq!(
            delegated_scope(
                "0::/user.slice/user-1000.slice/session-3.scope\n",
                "so.tilo.discord",
                41
            ),
            None
        );
    }
}
