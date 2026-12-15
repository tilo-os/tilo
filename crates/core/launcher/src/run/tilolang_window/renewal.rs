//! The launcher that opened Browser's native service is the only process
//! that can open it again. The session keeps the control socket and asks
//! once after the new daemon has admitted that same launch.

use std::io;
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::time::Duration;

use runtime_portal::packet::{self, Packet as _};
use runtime_portal::process_link::{close, hung_up};
use rustix::fs::{Mode, OFlags};
use rustix::net::sockopt::{Timeout, set_socket_timeout, socket_peercred, socket_type};
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, UCred};

use crate::manifest::ManifestView;
use crate::services::{NATIVE_SERVICE, ResolvedService, socket_for};

// The launcher opens a local socket. It waits on no daemon response.
const WAIT: Duration = Duration::from_secs(1);

#[derive(serde::Serialize, serde::Deserialize)]
struct Request {
    #[serde(with = "runtime_portal::packet::fd")]
    reply: OwnedFd,
}

impl packet::Packet for Request {}

#[derive(serde::Serialize, serde::Deserialize)]
struct Answer {
    #[serde(with = "runtime_portal::packet::optional_fd")]
    line: Option<OwnedFd>,
}

impl packet::Packet for Answer {}

/// Ask the original launcher for a new Browser service connection. This
/// blocks only the requesting worker. Each request owns its reply socket,
/// so cancelling it also discards any answer still on its way.
///
/// # Errors
/// The launcher is gone, it did not answer in time or the service was unavailable.
pub fn renew_page_connection(control: &OwnedFd) -> io::Result<OwnedFd> {
    request(control, WAIT)
}

fn request(control: &OwnedFd, wait: Duration) -> io::Result<OwnedFd> {
    if socket_type(control)? != SocketType::SEQPACKET {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let (answer, reply) = packet::pair()?;
    set_socket_timeout(control, Timeout::Send, Some(wait))?;
    set_socket_timeout(&answer, Timeout::Recv, Some(wait))?;
    Request { reply }.send(control)?;
    let answer = Answer::receive(&answer)?.ok_or(io::ErrorKind::UnexpectedEof)?;
    let line = answer.line.ok_or(io::ErrorKind::NotConnected)?;
    if socket_type(&line)? != SocketType::STREAM
        || socket_peercred(&line)? != socket_peercred(control)?
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(line)
}

/// Keep the directory of the original session's native service open.
/// A request names no service, path, app or workspace. The session's own
/// peer credentials must match on the control, the reply and the new line.
struct Service {
    _directory: OwnedFd,
    address: SocketAddrUnix,
    session: UCred,
}

impl Service {
    fn original(
        control: &OwnedFd,
        app: Option<&ManifestView>,
        page: Option<&ResolvedService>,
        no_services: bool,
    ) -> io::Result<Self> {
        let page = page
            .filter(|page| {
                page.name == NATIVE_SERVICE && !no_services && super::browser_window(app)
            })
            .ok_or(io::ErrorKind::PermissionDenied)?;
        let session = socket_peercred(&page.host)?;
        if socket_type(&page.host)? != SocketType::STREAM
            || socket_type(control)? != SocketType::SEQPACKET
            || socket_peercred(control)? != session
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        // As in tilo_socket, use the open directory so a long service path fits.
        let path = socket_for(NATIVE_SERVICE);
        let directory = rustix::fs::open(
            path.parent().ok_or(io::ErrorKind::InvalidInput)?,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let path = std::path::Path::new("/proc/self/fd")
            .join(directory.as_raw_fd().to_string())
            .join(name);
        Ok(Self {
            _directory: directory,
            address: SocketAddrUnix::new(path)?,
            session,
        })
    }

    fn connect(&self) -> io::Result<OwnedFd> {
        // A full listen queue must never hold up the launcher on exit.
        let socket = rustix::net::socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )?;
        rustix::net::connect(&socket, &self.address)?;
        if socket_peercred(&socket)? != self.session {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let stream = tilo_socket::Stream::from(socket);
        stream.set_nonblocking(false)?;
        Ok(stream.into())
    }

    fn serve(&self, control: &OwnedFd) -> io::Result<()> {
        while let Some(Request { reply }) = Request::receive(control)? {
            if hung_up(control) {
                break;
            }
            if socket_type(&reply)? != SocketType::SEQPACKET
                || socket_peercred(&reply)? != self.session
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if hung_up(&reply) {
                continue;
            }
            set_socket_timeout(&reply, Timeout::Send, Some(WAIT))?;
            let line = self
                .connect()
                .inspect_err(|error| {
                    tracing::warn!(%error, "Browser's native service is unavailable");
                })
                .ok();
            // A timed-out caller has dropped its reply socket. Its connection
            // goes with this answer, even if the next request is already here.
            if let Err(error) = (Answer { line }).send(&reply) {
                tracing::debug!(%error, "the session no longer waits for this page connection");
            }
        }
        Ok(())
    }
}

struct Renewals {
    control: OwnedFd,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Renewals {
    fn drop(&mut self) {
        let _ = close(&self.control);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// The control descriptor was received close-on-exec and the window has
/// already started. Its initial services stand even if renewal is unavailable.
fn start(
    control: Option<OwnedFd>,
    app: Option<&ManifestView>,
    page: Option<&ResolvedService>,
    no_services: bool,
) -> Option<Renewals> {
    let control = control?;
    let launch = || {
        let service = Service::original(&control, app, page, no_services)?;
        let channel = control.try_clone()?;
        tilo_rt::spawn_thread("browser-native", move || {
            if let Err(error) = service.serve(&channel) {
                tracing::warn!(%error, "the Browser launcher stopped taking requests");
            }
            let _ = close(&channel);
        })
    };
    let worker = launch()
        .inspect_err(|error| {
            tracing::warn!(%error, "this window cannot renew a native service connection");
        })
        .ok()?;
    Some(Renewals {
        control,
        worker: Some(worker),
    })
}

/// The optional second descriptor stays in the launcher. The session
/// alone can ask it for a fresh page connection after readmission.
pub(super) fn run(
    command: &mut std::process::Command,
    app: Option<&ManifestView>,
    page: Option<&ResolvedService>,
    opts: &super::LaunchOptions,
) -> io::Result<std::process::ExitStatus> {
    let mut child = command.spawn()?;
    let _renewals = start(
        crate::launch_hold::take_window_link(),
        app,
        page,
        opts.no_services,
    );
    child.wait()
}

#[cfg(test)]
mod tests;
