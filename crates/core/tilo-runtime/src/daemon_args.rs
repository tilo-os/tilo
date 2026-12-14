//! The runtime executable's command line and its private profile, shared by
//! every host that runs one: the modes an executable is started in, and the
//! profile each one holds.
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    /// This computer's daemon, which plain `tilo-runtime` runs: in the person's own environment
    /// over the default profile, or, over a profile named apart (`--profile`,
    /// `TILO_RUNTIME_PROFILE`), in an environment kept inside it: a VM host's, a test's.
    Daemon,
    /// Serve an existing private profile while its owner reviews page sign-ins at the terminal.
    #[cfg(target_os = "linux")]
    PairDevices,
    Connect,
    RunApp {
        app_id: String,
        /// A workspace this profile joined; the profile's own workspace when `None`.
        workspace: Option<String>,
    },
}
#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub profile: PathBuf,
    pub mode: Mode,
    /// The client chose a standalone profile itself (`--standalone`,
    /// `--profile` or `TILO_RUNTIME_PROFILE`), so `--connect` attaches to
    /// that profile even inside a Tilo login, where it otherwise relays to
    /// the desktop's MCP server ([`crate::session_api`]).
    pub standalone: bool,
    /// `--device NAME [--workspace ID]`, for `--connect` only: carry the
    /// client to that device instead of working here ([`crate::other_devices`]).
    pub forward: Option<tilo_mcp::devices::Forward>,
    /// `--workspace ID` without `--device`, for `--connect` only: the
    /// workspace the client asks this desktop's MCP server to let it work in,
    /// rather than the one in front of the person. The person decides; it is
    /// never authority.
    pub workspace: Option<String>,
}
pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

/// Validate the private profile before any startup side effects.
///
/// # Errors
/// As [`open_profile`], judged as this computer's [`tilo_machine::SystemProfile::here`].
pub fn validate_profile(profile: &Path) -> io::Result<()> {
    open_profile(profile, &tilo_machine::SystemProfile::here()).map(drop)
}

/// Validate the private profile before any startup side effects, and whether the daemon serving it
/// as this process is the computer's (`computers` says what that is). The computer's profile is
/// judged before anything is made or changed in it, so a process that may not serve it never
/// makes it, and is refused rather than serving it as one account's.
///
/// # Errors
/// The profile is not absolute; it is the computer's and this process may not serve it
/// ([`tilo_machine::SystemProfile::serves`]); or it is not this account's private directory.
pub(crate) fn open_profile(
    profile: &Path,
    computers: &tilo_machine::SystemProfile,
) -> io::Result<bool> {
    if !profile.is_absolute() {
        return Err(invalid("runtime profile must be absolute"));
    }
    let computers = judge_profile(profile, computers)?;
    crate::host::check_private_profile(profile)?;
    Ok(computers)
}

/// Whether the daemon serving `profile` as this process is the computer's
/// ([`tilo_machine::SystemProfile::serves`]), read before anything is made in it.
///
/// # Errors
/// The profile is the computer's and this process may not serve it.
pub(crate) fn judge_profile(
    profile: &Path,
    computers: &tilo_machine::SystemProfile,
) -> io::Result<bool> {
    computers
        .serves(profile)
        .map_err(|refused| io::Error::new(io::ErrorKind::PermissionDenied, refused))
}

/// Whether the daemon serving `profile` as this process is the computer's: Tilo OS's own, serving
/// every account of it. A daemon started over any other profile, there too, is one account's, and
/// one refused the computer's profile ([`open_profile`]) is never started to ask.
#[must_use]
pub(crate) fn serves_the_computer(profile: &Path) -> bool {
    tilo_machine::SystemProfile::here().serves(profile) == Ok(true)
}

/// The same persistent profile is used by daemon, app attachment and MCP proxy.
pub fn default_profile() -> io::Result<PathBuf> {
    let path = match std::env::var_os("TILO_RUNTIME_PROFILE") {
        Some(value) => PathBuf::from(value),
        None => own_profile()?,
    };
    if !path.is_absolute() {
        return Err(invalid("runtime profile must be absolute"));
    }
    Ok(path)
}

/// This computer's own profile, whatever a process names: the system unit's, or its account's.
pub(crate) fn own_profile() -> io::Result<PathBuf> {
    // Tilo OS: the system unit's daemon is this computer's, for every account of it.
    #[cfg(target_os = "linux")]
    if tilo_api::daemon::system_daemon() {
        return Ok(PathBuf::from(tilo_api::daemon::SYSTEM_PROFILE));
    }
    tilo_machine::account_daemon_profile()
        .ok_or_else(|| invalid("HOME is missing; set TILO_RUNTIME_PROFILE"))
}

/// Parse native modes while preserving opaque application arguments.
pub fn parse_args(arguments: impl IntoIterator<Item = OsString>) -> io::Result<Args> {
    let mut arguments = arguments.into_iter();
    let mut profile = None;
    let mut mode = None;
    let mut standalone = false;
    let mut device = None;
    let mut workspace = None;
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--device") if device.is_none() => device = Some(device_named(arguments.next())?),
            Some("--workspace") if workspace.is_none() => {
                workspace = Some(workspace_named(arguments.next())?);
            }
            Some("--standalone") if !standalone => standalone = true,
            Some("--profile") if profile.is_none() => {
                profile = Some(PathBuf::from(
                    arguments
                        .next()
                        .ok_or_else(|| invalid("--profile requires a path"))?,
                ));
            }
            Some("--connect") if mode.is_none() => mode = Some(Mode::Connect),
            #[cfg(target_os = "linux")]
            Some("--pair-devices") if mode.is_none() => mode = Some(Mode::PairDevices),
            Some("--run-app") if mode.is_none() => {
                mode = Some(parse_run_app(&mut arguments)?);
                break;
            }
            _ => {
                return Err(invalid(format!(
                    "unexpected argument: {}",
                    argument.to_string_lossy()
                )));
            }
        }
    }
    let explicit_profile = profile.is_some() || std::env::var_os("TILO_RUNTIME_PROFILE").is_some();
    let profile = match profile {
        Some(path) => path,
        None => default_profile()?,
    };
    if !profile.is_absolute() {
        return Err(invalid("runtime profile must be absolute"));
    }
    let mode = mode.unwrap_or(Mode::Daemon);
    #[cfg(target_os = "linux")]
    if mode == Mode::PairDevices && !explicit_profile {
        return Err(invalid(
            "--pair-devices needs the server's private --profile",
        ));
    }
    if standalone && mode != Mode::Connect {
        return Err(invalid(
            "--standalone chooses where --connect goes: use it with --connect",
        ));
    }
    let local = device.is_none();
    let forward = forward_of(&mode, device, workspace.clone())?;
    let workspace = workspace.filter(|_| local);
    if workspace.is_some() && (standalone || explicit_profile) {
        return Err(invalid(
            "--workspace asks the desktop's MCP server for a workspace, not a standalone runtime",
        ));
    }
    Ok(Args {
        profile,
        mode,
        standalone: standalone || explicit_profile,
        forward,
        workspace,
    })
}

/// Where `--connect --device NAME [--workspace ID]` goes: `None` without a
/// device, where `--workspace` asks this desktop's own server for the workspace.
fn forward_of(
    mode: &Mode,
    device: Option<String>,
    workspace: Option<String>,
) -> io::Result<Option<tilo_mcp::devices::Forward>> {
    if (device.is_some() || workspace.is_some()) && *mode != Mode::Connect {
        return Err(invalid(
            "--device and --workspace choose where --connect goes: use them with --connect",
        ));
    }
    Ok(device.map(|device| tilo_mcp::devices::Forward { device, workspace }))
}

/// The device `--device` names, by its name or its endpoint id.
fn device_named(argument: Option<OsString>) -> io::Result<String> {
    argument
        .and_then(|arg| arg.into_string().ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty() && name.len() <= 256)
        .ok_or_else(|| invalid("--device requires a device's name or endpoint id"))
}

/// The workspace `--workspace` names, by its id.
fn workspace_named(argument: Option<OsString>) -> io::Result<String> {
    argument
        .and_then(|arg| arg.into_string().ok())
        .filter(|workspace| uuid::Uuid::parse_str(workspace).is_ok())
        .ok_or_else(|| invalid("--workspace requires a workspace id"))
}

/// `--run-app APP_ID [--workspace WORKSPACE]`, after `--run-app`: the app this computer has
/// installed, and no program of the caller's.
fn parse_run_app(arguments: &mut impl Iterator<Item = OsString>) -> io::Result<Mode> {
    let app_id = arguments
        .next()
        .and_then(|arg| arg.into_string().ok())
        .ok_or_else(|| invalid("--run-app requires an application ID"))?;
    if app_id.trim().is_empty() || app_id.len() > 4096 {
        return Err(invalid("invalid application ID"));
    }
    let mut workspace = None;
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--workspace") if workspace.is_none() => {
                workspace = Some(
                    arguments
                        .next()
                        .and_then(|arg| arg.into_string().ok())
                        .filter(|workspace| uuid::Uuid::parse_str(workspace).is_ok())
                        .ok_or_else(|| invalid("--workspace requires a workspace id"))?,
                );
            }
            _ => {
                return Err(invalid(
                    "--run-app APP_ID [--workspace WORKSPACE] starts an app this computer has \
                     installed; it takes no program",
                ));
            }
        }
    }
    Ok(Mode::RunApp { app_id, workspace })
}

#[cfg(all(test, unix))]
mod tests {
    use super::open_profile;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    use std::path::Path;
    use tilo_machine::SystemProfile;

    /// A private directory standing in for the computer's profile, and who owns it.
    fn profile_in(dir: &Path) -> std::io::Result<(std::path::PathBuf, u32)> {
        let profile = dir.join("state");
        std::fs::create_dir(&profile)?;
        std::fs::set_permissions(&profile, std::fs::Permissions::from_mode(0o700))?;
        let owner = std::fs::metadata(&profile)?.uid();
        Ok((profile, owner))
    }

    /// The daemon running as the device daemon's account over the computer's profile that account
    /// owns is the computer's: what its admission trusts with root's actions.
    #[test]
    fn the_owner_of_the_computers_profile_serves_it_as_the_computers_daemon() {
        let dir = tempfile::tempdir().unwrap();
        let (profile, owner) = profile_in(dir.path()).unwrap();
        let computers = SystemProfile::new(profile.clone(), Some(owner), owner);
        assert!(open_profile(&profile, &computers).unwrap());
        // Any other profile is one account's, whoever runs it.
        let (other, _) = profile_in(&made(dir.path().join("elsewhere")).unwrap()).unwrap();
        assert!(!open_profile(&other, &computers).unwrap());
    }

    /// The computer's profile owned by an account that is neither root nor the device daemon's is
    /// refused, naming the owner found, and the daemon never serves it as that account's.
    #[test]
    fn the_computers_profile_owned_by_a_person_is_refused_by_owner() {
        let dir = tempfile::tempdir().unwrap();
        let (profile, mut owner) = profile_in(dir.path()).unwrap();
        if owner == 0 {
            // Root, which may own it, hands it to a person's account.
            std::os::unix::fs::chown(&profile, Some(1000), None).unwrap();
            owner = 1000;
        }
        let daemon = owner.wrapping_add(1);
        let computers = SystemProfile::new(profile.clone(), Some(daemon), daemon);
        let refused = open_profile(&profile, &computers).expect_err("a person's profile");
        assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
        let said = refused.to_string();
        assert!(
            said.starts_with(&format!("{} is owned by uid {owner}", profile.display())),
            "{said}"
        );
        assert!(said.contains("not by root or tilo"), "{said}");
        // Refused before anything changed it.
        let kept = std::fs::metadata(&profile).unwrap();
        assert_eq!((kept.uid(), kept.mode() & 0o7777), (owner, 0o700));
    }

    /// A daemon running as another account than the one that owns the computer's profile is
    /// refused, even when the owner may own it: it would serve the computer's state as itself.
    #[test]
    fn a_daemon_of_another_account_than_the_owner_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (profile, owner) = profile_in(dir.path()).unwrap();
        let other = owner.wrapping_add(1);
        let computers = SystemProfile::new(profile.clone(), Some(owner), other);
        let said = open_profile(&profile, &computers)
            .expect_err("not the owner")
            .to_string();
        assert!(said.contains(&format!("is owned by uid {owner}")), "{said}");
        assert!(said.contains(&format!("runs as uid {other}")), "{said}");
    }

    /// A missing computer's profile is refused and never made, whoever could make it; a link to
    /// the owner's own directory is not the computer's profile either.
    #[test]
    fn a_missing_or_linked_computers_profile_is_refused_and_never_made() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("state");
        let me = std::fs::metadata(dir.path()).unwrap().uid();
        let computers = SystemProfile::new(missing.clone(), Some(me), me);
        let said = open_profile(&missing, &computers)
            .expect_err("a missing profile")
            .to_string();
        assert!(said.contains("does not exist"), "{said}");
        assert!(!missing.exists(), "the refused profile was made");

        let (real, owner) = profile_in(&made(dir.path().join("real")).unwrap()).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let linked = SystemProfile::new(link.clone(), Some(owner), owner);
        let said = open_profile(&link, &linked)
            .expect_err("a link")
            .to_string();
        assert!(said.contains("cannot be opened as a directory"), "{said}");
    }

    /// The directory `path`, made.
    fn made(path: std::path::PathBuf) -> std::io::Result<std::path::PathBuf> {
        std::fs::create_dir_all(&path)?;
        Ok(path)
    }
}
