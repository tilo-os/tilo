//! A Linux service listener whose lifetime belongs to its owner.

use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use nix::sys::socket::{Shutdown, shutdown};

/// Keeps a socket-accepting thread alive while its service is held and stops it on drop: sets the
/// stop flag, shuts the listener down, which ends the blocking `accept` with an error, and joins
/// the thread so sessions do not leak background threads across tests.
///
/// The listener is reached through its own socket, never through its path: another session of
/// the same login (two devices in one test process) binds the same path after this one, and a
/// connection made to the path would go to that session's listener, leaving this one's `accept`
/// waiting for good.
pub struct SocketAcceptor {
    listener: OwnedFd,
    stopped: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SocketAcceptor {
    /// Run a listener loop on its own thread. The loop must check the stop flag
    /// after each accept, including failed accepts, and return when it is set.
    ///
    /// # Errors
    /// Returns the OS error if the socket cannot be cloned or the thread cannot start.
    #[allow(
        clippy::disallowed_methods,
        reason = "session helper: each session socket accepts connections on its own thread"
    )]
    pub fn spawn(
        name: &str,
        listener: UnixListener,
        f: impl FnOnce(&UnixListener, &AtomicBool) + Send + 'static,
    ) -> std::io::Result<Self> {
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopped);
        let shut = OwnedFd::from(listener.try_clone()?);
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || f(&listener, &stop))?;
        Ok(Self {
            listener: shut,
            stopped,
            thread: Some(thread),
        })
    }
}

impl Drop for SocketAcceptor {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // A listening socket shut down for reading answers every `accept`, the one waiting now
        // and any after it, with an error: the thread sees the flag on its next turn and returns.
        // Linux refuses the shutdown only for a descriptor that is no socket, which this one is
        // from `spawn` on; were it refused, the thread would never return, so it is left to end
        // with the process rather than waited for.
        if let Err(error) = shutdown(self.listener.as_raw_fd(), Shutdown::Read) {
            eprintln!("a service's listener did not shut down: {error}");
            return;
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
