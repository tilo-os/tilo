//! The sockets this session serves, and the loop's wait on them.
//! Every listener the session serves is drained on its own pass: nothing of the shell is read from
//! another thread. What arrives must therefore end the loop's wait, or a client that connects to an
//! idle shell — every app window's first ask — would sit in the socket's backlog until something
//! else happened.

use std::io;
use std::os::fd::{AsFd, OwnedFd};

use tilo_compositor::{Compositor, ReadableWatch};

/// End the loop's wait when `listener` has a connection waiting, so the pass
/// that follows takes it.
///
/// The subscription reads nothing itself: the service that owns the socket
/// takes what is waiting on its own pass, as it takes it without this.
///
/// # Errors
/// The descriptor could not be duplicated for the loop, or the loop took no
/// more sources.
pub(crate) fn watch(
    compositor: &mut Compositor,
    listener: &impl AsFd,
) -> io::Result<ReadableWatch> {
    let fd: OwnedFd = listener.as_fd().try_clone_to_owned()?;
    compositor.watch_readable(fd).map_err(io::Error::other)
}

/// Bind `path` for this account alone: 0600 in a 0700 directory, staged and renamed into place so
/// nothing sees a socket it cannot connect to. A path that is something else, or that a live
/// session answers on, is refused.
pub(crate) fn bind_private(path: &std::path::Path) -> io::Result<std::os::unix::net::UnixListener> {
    use std::os::unix::fs::{DirBuilderExt, FileTypeExt as _, PermissionsExt};
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    if path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a private socket path names no file",
        ));
    }
    if !parent.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    tilo_failure::ignored!(
        "a path with no live listener is the path to bind",
        match std::fs::symlink_metadata(path) {
            Ok(existing) if !existing.file_type().is_socket() => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} exists and is not a socket", path.display()),
                ));
            }
            Ok(_) if tilo_files::native::socket::connect(path).is_ok() => {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("{} already has a live listener", path.display()),
                ));
            }
            // Nothing is there, or what is there is not a socket: bind it
            // below, where a socket that answers proves itself live.
            Ok(_) | Err(_) => {}
        }
    );
    // Short on purpose: a Unix socket path is capped near 108 bytes, and the staged path has to fit
    // wherever the final one does.
    let staging = parent.join(format!(".t{:08x}", uuid::Uuid::new_v4().as_fields().0));
    std::fs::DirBuilder::new().mode(0o700).create(&staging)?;
    let staged = staging.join("s");
    let bound = tilo_files::native::socket::bind(&staged).and_then(|listener| {
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&staged, path)?;
        Ok(listener)
    });
    let _ = std::fs::remove_file(&staged);
    let _ = std::fs::remove_dir(&staging);
    bound
}
