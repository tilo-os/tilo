//! The command line of the Landlock shim (`__sandbox-exec`): the rules a starter hands the
//! shim, written by the program that starts a confined process and read back by the shim before
//! it restricts itself and runs the program.

use std::path::PathBuf;

/// Hidden subcommand token.
pub const SANDBOX_EXEC_SUBCOMMAND: &str = "__sandbox-exec";

/// Parsed form of the shim argv.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShimArgs {
    /// Read-only paths (read + exec) — sandbox-side.
    pub ro: Vec<PathBuf>,
    /// Read-only data projections that never permit execution.
    pub ro_noexec: Vec<PathBuf>,
    /// Read-write paths (full FS access) — sandbox-side.
    pub rw: Vec<PathBuf>,
    /// Writable data projections that never permit execution.
    pub rw_noexec: Vec<PathBuf>,
    /// Folders in which only folders are made and removed: everything beneath reads, nothing
    /// beneath runs, and no file, link or socket is made there, nor anything renamed in from
    /// elsewhere. Every path under one stays a folder under it.
    pub dirs: Vec<PathBuf>,
    /// Deny all TCP bind/connect (ABI ≥ 4).
    pub net_restricted: bool,
    /// egress proxy socket, sandbox-side — when set, the shim starts the loopback relay before
    /// restricting itself.
    pub egress_proxy: Option<PathBuf>,
    /// Loopback port the relay listens on, and the only TCP port the app is permitted to connect to.
    pub egress_proxy_port: Option<u16>,
    /// The sandbox end of a calling app's datagram pair: when set, the shim starts the UDP relay
    /// with it, and no app process keeps the descriptor.
    pub egress_udp_fd: Option<i32>,
    /// Skip Landlock entirely.
    pub no_landlock: bool,
    /// Accept Landlock not, or only partially, enforced: a system-store app on a provider-sandboxed
    /// machine.
    pub landlock_best_effort: bool,
    /// Connected broker descriptors intentionally handed to the app.
    pub keep_fds: Vec<i32>,
    /// The app argv passed to `execvp` after restricting.
    pub command: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ShimParseError {
    DanglingValue(String),
    UnknownFlag(String),
    MissingSeparator,
    EmptyCommand,
}

impl std::fmt::Display for ShimParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ShimParseError::DanglingValue(flag) => {
                write!(f, "flag `{flag}` expects a path argument")
            }
            ShimParseError::UnknownFlag(flag) => write!(f, "unknown sandbox flag `{flag}`"),
            ShimParseError::MissingSeparator => write!(f, "missing `--` separator"),
            ShimParseError::EmptyCommand => write!(f, "no command after `--`"),
        }
    }
}

impl std::error::Error for ShimParseError {}

impl ShimArgs {
    /// Parse the slice AFTER the `__sandbox-exec` token.
    pub fn parse(args: &[String]) -> Result<ShimArgs, ShimParseError> {
        let mut parsed = ShimArgs::default();
        let mut i: usize = 0;
        let mut saw_separator = false;

        while i < args.len() {
            let Some(arg) = args.get(i) else { break };
            match arg.as_str() {
                "--" => {
                    saw_separator = true;
                    let rest_start = i.saturating_add(1);
                    parsed
                        .command
                        .extend_from_slice(args.get(rest_start..).unwrap_or(&[]));
                    break;
                }
                "--net-restricted" => parsed.net_restricted = true,
                "--no-landlock" => parsed.no_landlock = true,
                "--landlock-best-effort" => parsed.landlock_best_effort = true,
                "--ro" | "--ro-noexec" | "--rw" | "--rw-noexec" | "--dirs" | "--net-proxy"
                | "--net-proxy-port" | "--net-udp-fd" | "--keep-fd" => {
                    let value = args
                        .get(i.saturating_add(1))
                        .ok_or_else(|| ShimParseError::DanglingValue(arg.clone()))?;
                    match arg.as_str() {
                        "--ro" => parsed.ro.push(PathBuf::from(value)),
                        "--ro-noexec" => parsed.ro_noexec.push(PathBuf::from(value)),
                        "--rw" => parsed.rw.push(PathBuf::from(value)),
                        "--rw-noexec" => parsed.rw_noexec.push(PathBuf::from(value)),
                        "--dirs" => parsed.dirs.push(PathBuf::from(value)),
                        "--net-proxy" => parsed.egress_proxy = Some(PathBuf::from(value)),
                        "--net-udp-fd" => {
                            parsed.egress_udp_fd = Some(
                                value
                                    .parse()
                                    .map_err(|_| ShimParseError::DanglingValue(arg.clone()))?,
                            );
                        }
                        "--keep-fd" => {
                            let fd: i32 = value
                                .parse()
                                .map_err(|_| ShimParseError::DanglingValue(arg.clone()))?;
                            if !(3..=1024).contains(&fd) {
                                return Err(ShimParseError::DanglingValue(arg.clone()));
                            }
                            parsed.keep_fds.push(fd);
                        }
                        // A port we can't parse must not silently become "no port", which would leave
                        // the app pinned by Landlock to nothing, unable to reach the relay at all.
                        _ => {
                            parsed.egress_proxy_port = Some(
                                value
                                    .parse()
                                    .map_err(|_| ShimParseError::DanglingValue(arg.clone()))?,
                            );
                        }
                    }
                    i = i.saturating_add(1);
                }
                _ => return Err(ShimParseError::UnknownFlag(arg.clone())),
            }
            i = i.saturating_add(1);
        }

        if !saw_separator {
            return Err(ShimParseError::MissingSeparator);
        }
        if parsed.command.is_empty() {
            return Err(ShimParseError::EmptyCommand);
        }
        Ok(parsed)
    }

    /// The shim command line that [`ShimArgs::parse`] reads back as `self`: what a starter puts
    /// after [`SANDBOX_EXEC_SUBCOMMAND`]. `None` when a path is not UTF-8, which the shim's
    /// command line cannot carry.
    #[must_use]
    pub fn to_args(&self) -> Option<Vec<String>> {
        let mut args = Vec::new();
        let flag = |args: &mut Vec<String>, name: &str, value: String| {
            args.push(name.to_owned());
            args.push(value);
        };
        let path = |path: &PathBuf| path.to_str().map(str::to_owned);
        for (name, paths) in [
            ("--ro", &self.ro),
            ("--ro-noexec", &self.ro_noexec),
            ("--rw", &self.rw),
            ("--rw-noexec", &self.rw_noexec),
            ("--dirs", &self.dirs),
        ] {
            for each in paths {
                flag(&mut args, name, path(each)?);
            }
        }
        if self.net_restricted {
            args.push("--net-restricted".to_owned());
        }
        if let Some(proxy) = &self.egress_proxy {
            flag(&mut args, "--net-proxy", path(proxy)?);
        }
        if let Some(port) = self.egress_proxy_port {
            flag(&mut args, "--net-proxy-port", port.to_string());
        }
        if let Some(fd) = self.egress_udp_fd {
            flag(&mut args, "--net-udp-fd", fd.to_string());
        }
        if self.no_landlock {
            args.push("--no-landlock".to_owned());
        }
        if self.landlock_best_effort {
            args.push("--landlock-best-effort".to_owned());
        }
        for fd in &self.keep_fds {
            flag(&mut args, "--keep-fd", fd.to_string());
        }
        args.push("--".to_owned());
        args.extend(self.command.iter().cloned());
        Some(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a starter writes is what the shim reads: every rule, descriptor and the command.
    #[test]
    fn a_written_command_line_reads_back_as_written() {
        let args = ShimArgs {
            ro: vec!["/usr".into(), "/etc".into()],
            ro_noexec: vec!["/srv/data".into()],
            rw: vec!["/home/ada/.local/state/tilo".into()],
            rw_noexec: vec!["/dev/fuse".into()],
            dirs: vec!["/home/ada/Remote".into()],
            net_restricted: true,
            egress_proxy: Some("/run/proxy.sock".into()),
            egress_proxy_port: Some(8080),
            egress_udp_fd: Some(9),
            no_landlock: false,
            landlock_best_effort: true,
            keep_fds: vec![5, 7],
            command: vec!["/usr/bin/fs".into(), "cloud-service".into(), "--".into()],
        };
        let written = args.to_args().expect("UTF-8 paths are written");
        assert_eq!(ShimArgs::parse(&written), Ok(args));
    }

    /// A path the command line cannot carry is not written at all, never written changed.
    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_is_not_written() {
        use std::os::unix::ffi::OsStrExt as _;
        let args = ShimArgs {
            rw: vec!["/home/ada".into()],
            command: vec!["/bin/true".into()],
            ..ShimArgs::default()
        };
        let odd = ShimArgs {
            rw: vec![PathBuf::from(std::ffi::OsStr::from_bytes(&[b'/', 0xff]))],
            ..args.clone()
        };
        assert!(args.to_args().is_some());
        assert_eq!(odd.to_args(), None);
    }
}
