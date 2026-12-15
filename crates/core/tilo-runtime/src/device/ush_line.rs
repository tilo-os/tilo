//! The daemon's one connection to the shell runtime ([`ush::control_line`]): every shell an app's
//! process opens and every question about the workspace's environments is asked on it.
//!
//! The runtime is a login's user service, so where it listens depends on which login the daemon
//! serves. A daemon of the person's own runs in their login, where this process's services bind.
//! The computer's daemon ([`Admission::system`]) runs as the device's account, outside every
//! login: the runtime it asks is the device person's login's, on a listener shared only with
//! the device daemon. Its service cannot traverse anyone’s private runtime directory.

use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tilo_api::daemon::admission::{Admission, installed};
use ush::control_line::ControlLine;

/// The login's shell runtime, as this daemon reaches it.
pub(crate) fn here() -> &'static ControlLine {
    static HERE: OnceLock<ControlLine> = OnceLock::new();
    HERE.get_or_init(|| ControlLine::connecting(|| endpoint().connect()))
}

/// The daemon may start before first login founds the device person.
pub(super) fn endpoint() -> Endpoint {
    socket_of(
        installed(),
        &launcher::services::socket_for(launcher::services::USH_SERVICE),
    )
}

pub(super) struct Endpoint {
    pub(super) path: PathBuf,
    login: Option<u32>,
}

impl Endpoint {
    pub(super) fn local(path: PathBuf) -> Self {
        Self { path, login: None }
    }

    pub(super) fn connect(&self) -> io::Result<UnixStream> {
        let stream = tilo_files::native::socket::connect(&self.path)?;
        // The socket directory belongs to the login. Even a substituted
        // socket must never receive another account's requests.
        if let Some(uid) = self.login
            && rustix::net::sockopt::socket_peercred(&stream)?.uid.as_raw() != uid
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the shell runtime belongs to another login",
            ));
        }
        Ok(stream)
    }
}

fn socket_of(admission: Option<&Admission>, own: &Path) -> Endpoint {
    if let Some(uid) = admission
        .filter(|admission| admission.system())
        .and_then(Admission::device_person_uid)
    {
        return Endpoint {
            path: PathBuf::from(format!("/run/tilo-ush/{uid}/ush.sock")),
            login: Some(uid),
        };
    }
    Endpoint::local(own.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "/run/tilo-runtime/tilo/services/ush.sock";

    #[test]
    fn a_persons_own_daemon_asks_the_runtime_its_own_login_binds() {
        let admission = Admission::new(1000, false);
        assert_eq!(
            socket_of(Some(&admission), Path::new(OWN)).path,
            Path::new(OWN)
        );
    }

    #[test]
    fn a_computers_daemon_asks_the_device_persons_login() {
        let admission = Admission::new(0, true);
        admission.founded_by(1000, [7; 32]).unwrap();
        assert_eq!(
            socket_of(Some(&admission), Path::new(OWN)).path,
            Path::new("/run/tilo-ush/1000/ush.sock")
        );
    }

    #[test]
    fn a_socket_replaced_by_another_login_never_receives_a_request() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ush.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let uid = std::os::unix::fs::MetadataExt::uid(&path.metadata().unwrap());
        let mut endpoint = Endpoint {
            path,
            login: Some(uid ^ 1),
        };
        assert_eq!(
            endpoint.connect().unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        endpoint.login = Some(uid);
        endpoint.connect().unwrap();
    }

    #[test]
    fn a_computer_no_account_made_a_person_on_asks_the_runtime_in_its_own_directory() {
        let admission = Admission::new(0, true);
        assert_eq!(
            socket_of(Some(&admission), Path::new(OWN)).path,
            Path::new(OWN)
        );
    }
}
