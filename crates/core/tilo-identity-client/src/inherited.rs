use std::io;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::{BrokerSigningIdentity, IDENTITY_SERVICE, IdentityMetadata, NotAvailable};

/// Uses only the launcher-supplied identity service descriptor, never an
/// identity record or a secret store.
pub fn load() -> Result<Arc<BrokerSigningIdentity>, NotAvailable> {
    let Some(fd) = runtime_portal::service_fd(IDENTITY_SERVICE) else {
        return Err(NotAvailable::ServiceFdMissing);
    };
    // SAFETY: the launcher retains this inherited service descriptor.
    connect_service(unsafe { BorrowedFd::borrow_raw(fd) })
}

/// Who the person is, for showing them: the public record the workspace
/// identity service answers over its inherited descriptor.
pub fn load_metadata() -> Result<IdentityMetadata, NotAvailable> {
    let identity = load()?;
    Ok(identity.metadata().clone())
}

pub use load_metadata as load_bound_metadata;

type ConnectionId = (std::os::fd::RawFd, u64, u64);
type IdentityConnections =
    Mutex<std::collections::HashMap<ConnectionId, Weak<BrokerSigningIdentity>>>;

/// Shares the framing lock across consumers of one inherited service, and
/// marks the launcher's descriptor close-on-exec.
pub fn connect_service(fd: BorrowedFd<'_>) -> Result<Arc<BrokerSigningIdentity>, NotAvailable> {
    static CONNECTIONS: OnceLock<IdentityConnections> = OnceLock::new();
    let mut connections = CONNECTIONS
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|_| {
            NotAvailable::ConnectionFailed(io::Error::other(
                "identity connection registry poisoned",
            ))
        })?;
    let raw = fd.as_raw_fd();
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fd is live and fstat initializes stat on success.
    if unsafe { libc::fstat(raw, stat.as_mut_ptr()) } < 0 {
        return Err(NotAvailable::ConnectionFailed(io::Error::last_os_error()));
    }
    // SAFETY: fstat succeeded.
    let stat = unsafe { stat.assume_init() };
    #[allow(
        clippy::useless_conversion,
        reason = "dev_t and ino_t are u32 on 32-bit Android targets"
    )]
    let id = (raw, u64::from(stat.st_dev), u64::from(stat.st_ino));
    connections.retain(|_, connection| connection.strong_count() > 0);
    if let Some(connection) = connections.get(&id).and_then(Weak::upgrade) {
        return Ok(connection);
    }
    // SAFETY: fcntl operates only on the borrowed, live descriptor.
    unsafe {
        let flags = libc::fcntl(raw, libc::F_GETFD);
        if flags < 0 || libc::fcntl(raw, libc::F_SETFD, flags | libc::FD_CLOEXEC) < 0 {
            return Err(NotAvailable::ConnectionFailed(io::Error::last_os_error()));
        }
    }
    let owned = fd.try_clone_to_owned()?;
    let identity = Arc::new(BrokerSigningIdentity::from_connected_io(UnixStream::from(
        owned,
    ))?);
    connections.insert(id, Arc::downgrade(&identity));
    Ok(identity)
}
