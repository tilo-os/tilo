//! The single check for developer-only environment overrides in the
//! packaging stack: the store, the launcher, the app host and `app`.

use std::ffi::OsString;
use std::sync::Mutex;
use tilo_lock::MutexRecover as _;

/// Whether this build honours developer environment overrides.
pub const DEV_ENV_OVERRIDES: bool = cfg!(any(debug_assertions, feature = "dev-overrides"));

/// How a program reports this build's [`DEV_ENV_OVERRIDES`] in its `--version` output, and the
/// token it therefore carries as data: what an image's composition reads from the release daemon
/// and session it lays in (`os/scripts/check-release-binaries.sh`). An image may ship only
/// `dev-overrides=false`: a development daemon lists its own device key beside the system's app
/// publishers, which is the state the system's Settings' grant rests on.
pub const VERSION_TAG: &str = if DEV_ENV_OVERRIDES {
    "dev-overrides=true"
} else {
    "dev-overrides=false"
};
pub const DEV_SEAT_TAG: &str = if DEV_ENV_OVERRIDES {
    "daemon-dev-seat=true"
} else {
    "daemon-dev-seat=false"
};

/// The line a program prints for `--version`, as the image's packing reads it: the program, its
/// version, and [`VERSION_TAG`].
#[must_use]
pub fn version_line(program: &str, version: &str) -> String {
    format!("{program} {version} {VERSION_TAG}")
}

/// Read the developer override `name`, honouring it only when this build's
/// check is open.
pub fn dev_override(name: &'static str) -> Option<OsString> {
    dev_override_from(DEV_ENV_OVERRIDES, name, std::env::var_os(name))
}

/// [`dev_override`] as a function of the check and the raw value, so the
/// release behaviour is assertable from a debug test run. When the check is
/// closed and the variable is set, warns once per variable and returns
/// `None`.
pub fn dev_override_from(
    enabled: bool,
    name: &'static str,
    value: Option<OsString>,
) -> Option<OsString> {
    if enabled {
        return value;
    }
    if value.is_some() {
        warn_ignored_once(name);
    }
    None
}

/// The warning printed for an ignored override. Takes only the name, so the
/// value (a path that may be sensitive) cannot end up in the log.
pub fn ignored_warning(name: &str) -> String {
    format!(
        "tilo: ignoring {name}: developer environment overrides are disabled in this \
         release build (use a debug build, build with `--features dev-overrides`, or a \
         dev VM image)"
    )
}

static WARNED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn first_ignore(name: &'static str) -> bool {
    let mut warned = WARNED.lock_recover();
    if warned.contains(&name) {
        return false;
    }
    warned.push(name);
    true
}

#[allow(
    clippy::print_stderr,
    reason = "a one-time operator warning; tracing may not be initialised yet"
)]
fn warn_ignored_once(name: &'static str) {
    if first_ignore(name) {
        eprintln!("{}", ignored_warning(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_line_names_the_program_and_reports_whether_overrides_are_open() {
        let line = version_line("tilo-runtime", "0.1.0");
        let mut fields = line.split(' ');
        assert_eq!(fields.next(), Some("tilo-runtime"));
        assert_eq!(fields.next(), Some("0.1.0"));
        // What the image's packing reads: `name=value`, one token after the version.
        assert_eq!(
            fields.next(),
            Some(if DEV_ENV_OVERRIDES {
                "dev-overrides=true"
            } else {
                "dev-overrides=false"
            })
        );
        assert_eq!(fields.next(), None);
    }

    #[test]
    fn the_state_is_data_in_the_binary_an_image_reads() {
        // `os/scripts/check-release-binaries.sh` reads the state from the bytes an image lays
        // in, so the token must survive compilation into the binary, not only the `--version`
        // call.
        let binary = std::env::current_exe().expect("this test's own executable");
        let bytes = std::fs::read(binary).expect("the test binary reads");
        assert!(
            bytes
                .windows(VERSION_TAG.len())
                .any(|window| window == VERSION_TAG.as_bytes()),
            "the binary carries {VERSION_TAG} as data"
        );
    }

    #[test]
    fn dev_overrides_pass_only_through_an_open_check_and_warn_once() {
        {
            assert_eq!(
                DEV_ENV_OVERRIDES,
                cfg!(any(debug_assertions, feature = "dev-overrides"))
            );
        }
        {
            assert_eq!(
                dev_override_from(true, "TILO_X", Some("/dev/store".into())),
                Some(OsString::from("/dev/store"))
            );
            assert_eq!(dev_override_from(true, "TILO_X", None), None);
        }
        {
            assert_eq!(
                dev_override_from(false, "TILO_X", Some("/attacker/controlled".into())),
                None
            );
        }
        {
            let warning = ignored_warning("TILO_X");
            assert!(warning.contains("TILO_X"));
            assert!(warning.contains("--features dev-overrides"));
            assert!(warning.contains("debug build"));
            assert!(warning.contains("dev VM image"));
        }
        {
            const NAME: &str = "TILO_DEV_ENV_WARN_ONCE_TEST";
            assert!(first_ignore(NAME));
            assert!(!first_ignore(NAME));
        }
    }
}
