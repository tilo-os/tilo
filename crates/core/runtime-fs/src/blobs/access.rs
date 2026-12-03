//! Which workspaces' media the account at a connection's other end may open.
//!
//! The socket is reached by every account in its directory's group, and a connection names the
//! scope it wants in its own first frame: the kernel's word for the account at its other end is what
//! decides whether it gets it. This server's own account, root and the computer's daemon open every
//! workspace's media, as the daemon keeps every person's. Any other account opens a workspace only
//! while the daemon says that account holds it ([`tilo_fs_client::blobs::holds`]), asked each time a
//! connection opens a workspace: an account that left a workspace opens it no more. When the daemon
//! does not answer, nothing is opened.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::BlobFuture;

/// How long the daemon has to take the ask and answer it: it reads what it holds now, and never
/// waits.
const ASKING: Duration = Duration::from_secs(5);
/// The longest answer read.
const ANSWER_MAX: u64 = 4096;

/// Who may open which workspace's media.
pub trait BlobAccess: Send + Sync + 'static {
    /// Whether the account `uid` opens every workspace's media.
    fn every_workspace(&self, uid: u32) -> bool;

    /// Whether the account `uid` holds `workspace` on this computer.
    ///
    /// # Errors
    /// Nobody could say, which refuses as a `false` does.
    fn holds(self: Arc<Self>, uid: u32, workspace: String) -> BlobFuture<Result<bool, String>>;
}

/// The account at a connection's other end, as the kernel says: `None` where the connection is one
/// only this server's own account can make (a named pipe).
pub type PeerOf = fn(&tilo_socket::tokio::Stream) -> io::Result<Option<u32>>;

/// The kernel's word for the account at `stream`'s other end.
///
/// # Errors
/// The kernel does not say.
pub fn peer_account(stream: &tilo_socket::tokio::Stream) -> io::Result<Option<u32>> {
    #[cfg(unix)]
    {
        Ok(Some(stream.peer_cred()?.uid()))
    }
    // A pipe of this login's admits this account's processes alone.
    #[cfg(windows)]
    {
        let _ = stream;
        Ok(None)
    }
}

/// The accounts of this computer, as its daemon knows them.
pub struct DeviceAccounts {
    /// The daemon's native endpoint.
    native: PathBuf,
}

impl DeviceAccounts {
    /// Asking the daemon whose native endpoint is `native`: nowhere when it is `None`, which
    /// refuses every account but this server's own, root's and the daemon's.
    #[must_use]
    pub fn at(native: Option<PathBuf>) -> Self {
        Self {
            native: native.unwrap_or_default(),
        }
    }

    /// The daemon's own account: whoever owns the directory its endpoint is in, when that directory
    /// is in one only root makes entries in (Tilo OS's `/run/tilo-runtime`, made for the daemon's
    /// account by its unit). A directory any account could have made says nobody is the daemon.
    fn daemon(&self) -> Option<u32> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            let sockets = self.native.parent()?;
            let made_by_root = std::fs::symlink_metadata(sockets.parent()?)
                .is_ok_and(|above| above.uid() == 0 && above.mode() & 0o022 == 0);
            let sockets = std::fs::symlink_metadata(sockets).ok()?;
            (made_by_root && sockets.is_dir()).then(|| sockets.uid())
        }
        #[cfg(windows)]
        {
            None
        }
    }
}

impl BlobAccess for DeviceAccounts {
    fn every_workspace(&self, uid: u32) -> bool {
        #[cfg(unix)]
        let own = rustix::process::geteuid().as_raw();
        #[cfg(windows)]
        let own = u32::MAX;
        uid == own || uid == 0 || self.daemon() == Some(uid)
    }

    fn holds(self: Arc<Self>, uid: u32, workspace: String) -> BlobFuture<Result<bool, String>> {
        Box::pin(async move {
            tokio::time::timeout(ASKING, self.ask(uid, &workspace))
                .await
                .unwrap_or_else(|_| Err("this computer's daemon did not answer in time".to_owned()))
        })
    }
}

impl DeviceAccounts {
    /// Ask the daemon at the endpoint whether `uid` holds `workspace`: answered only by a process
    /// of root's, this server's own or the daemon's account, since whoever else listens there is
    /// not the daemon.
    #[cfg(unix)]
    async fn ask(&self, uid: u32, workspace: &str) -> Result<bool, String> {
        use tilo_fs_client::blobs::holds;
        use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _};
        let mut stream = tokio::net::UnixStream::connect(&self.native)
            .await
            .map_err(|error| {
                format!(
                    "this computer's daemon is not answering at {}: {error}",
                    self.native.display()
                )
            })?;
        let answering = stream.peer_cred().map_err(|error| error.to_string())?.uid();
        if answering != 0
            && answering != rustix::process::geteuid().as_raw()
            && self.daemon() != Some(answering)
        {
            return Err(format!(
                "account {answering} listens at {}, which is not this computer's daemon",
                self.native.display()
            ));
        }
        stream
            .write_all(holds::request(uid, workspace).as_bytes())
            .await
            .map_err(|error| error.to_string())?;
        let mut line = String::new();
        tokio::io::BufReader::new(stream.take(ANSWER_MAX))
            .read_line(&mut line)
            .await
            .map_err(|error| format!("this computer's daemon did not answer: {error}"))?;
        holds::answer(&line)
    }

    /// No daemon answers on a computer whose connections are this account's alone.
    #[cfg(windows)]
    #[expect(clippy::unused_async, reason = "the Unix ask awaits its answer")]
    async fn ask(&self, _: u32, _: &str) -> Result<bool, String> {
        Err("no other account reaches this server".to_owned())
    }
}
