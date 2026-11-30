//! The daemon's one connection to the shell runtime ([`ush::control_line`]): every shell an app's
//! process opens and every question about the workspace's environments is asked on it.
//!
//! The runtime is a login's user service, so where it listens depends on which login the daemon
//! serves. A daemon of the person's own runs in their login, where this process's services bind.
//! The computer's daemon ([`Admission::system`]) runs as the device's account, outside every
//! login: the runtime it asks is the device person's login's, in the runtime directory of the
//! account that made them.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tilo_api::daemon::admission::{Admission, installed};
use ush::control_line::ControlLine;

/// The login's shell runtime, as this daemon reaches it.
pub(crate) fn here() -> &'static ControlLine {
    static HERE: OnceLock<ControlLine> = OnceLock::new();
    HERE.get_or_init(|| ControlLine::at(socket()))
}

/// Where this daemon asks the shell runtime: the device person's login's when this daemon serves
/// the computer, its own login's otherwise.
pub(crate) fn socket() -> PathBuf {
    socket_of(
        installed(),
        &launcher::services::socket_for(launcher::services::USH_SERVICE),
    )
}

/// [`socket`] as `admission` says it, with `own` the socket this login's services bind.
fn socket_of(admission: Option<&Admission>, own: &Path) -> PathBuf {
    let Some(admission) = admission.filter(|admission| admission.system()) else {
        return own.to_owned();
    };
    // A login keeps its runtime directory at `/run/user/<uid>` (systemd-logind), and its user
    // services, the shell runtime among them, bind in it.
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(uid) = admission.device_person_uid() {
        return tilo_paths::xdg::service_socket_in(
            PathBuf::from(format!("/run/user/{uid}")),
            launcher::services::USH_SERVICE,
        );
    }
    let _ = admission;
    own.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "/run/tilo-runtime/tilo/services/ush.sock";

    #[test]
    fn a_persons_own_daemon_asks_the_runtime_its_own_login_binds() {
        let admission = Admission::new(1000, false);
        assert_eq!(socket_of(Some(&admission), Path::new(OWN)), Path::new(OWN));
    }

    #[test]
    fn a_computers_daemon_asks_the_device_persons_login() {
        let admission = Admission::new(0, true);
        admission.founded_by(1000, [7; 32]).unwrap();
        assert_eq!(
            socket_of(Some(&admission), Path::new(OWN)),
            Path::new("/run/user/1000/tilo/services/ush.sock")
        );
    }

    #[test]
    fn a_computer_no_account_made_a_person_on_asks_the_runtime_in_its_own_directory() {
        let admission = Admission::new(0, true);
        assert_eq!(socket_of(Some(&admission), Path::new(OWN)), Path::new(OWN));
    }
}
