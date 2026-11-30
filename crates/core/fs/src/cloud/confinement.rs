//! The confinement the cloud files service runs in, and the one thing it still asks of the
//! person's session: a FUSE mount.
//!
//! The person's session starts `fs cloud-service` through the launcher's Landlock shim
//! (`__sandbox-exec`), the same shim every app's sandbox ends in. Under it the service and every
//! `fs mount-cloud` it starts read the system and nothing of the person's home but what is
//! theirs: they write their state and their sockets, open `/dev/fuse`, and only make and remove
//! the account folders under `~/Remote`. The network stays open, for the cloud providers.
//!
//! A confined process cannot mount: Landlock refuses `mount(2)`, and the `no_new_privs` it sets
//! keeps `fusermount3`'s setuid bit from helping. So the service mounts through a stand-in for
//! `fusermount3` ([`dispatch_early`], the `fs` program itself, named by fuser's
//! `FUSERMOUNT_PATH`), which hands the request and its `_FUSE_COMMFD` socket over a descriptor
//! to a [`Mounter`] in the session. The mounter runs the real `fusermount3` for a folder under the
//! mounts root and nowhere else, and the helper sends the `/dev/fuse` descriptor straight back
//! to the confined mount.
//!
//! The folder is checked without following a link, and the confinement lets the service make
//! only folders under the mounts root, never a link nor anything moved in from elsewhere: the
//! path `fusermount3` resolves after the check still names a folder under that root.
//!
//! The FUSE control entries (`/sys/fs/fuse/connections`) are not the service's to write: one
//! ends any connection of the person's. A busy mount's connection is ended by the mounter too
//! ([`relay_abort`]), and only one it mounted for the service, while that is mounted under the
//! mounts root.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::{AsFd as _, AsRawFd as _, FromRawFd as _, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use sandbox_core::shim_args::{SANDBOX_EXEC_SUBCOMMAND, ShimArgs};

/// The descriptor a confined service asks its session for mounts on, by number.
pub const RELAY_FD_ENV: &str = "TILO_FUSERMOUNT_RELAY_FD";
/// The mount helper fuser runs in place of `fusermount3`.
const FUSERMOUNT_PATH_ENV: &str = "FUSERMOUNT_PATH";
/// The socket a mount helper sends the `/dev/fuse` descriptor back on, by number.
const COMM_FD_ENV: &str = "_FUSE_COMMFD";
/// The most a request or an answer carries: a helper's arguments, or what it said.
const MESSAGE_MOST: usize = 64 * 1024;

/// The system the service reads and runs from. Nothing of a home is in it: on Tilo the homes are
/// under `/var`, which is not.
const SYSTEM: &[&str] = &[
    "/usr", "/etc", "/bin", "/sbin", "/lib", "/lib64", "/proc", "/sys", "/run", "/dev",
];
/// What it writes beyond its own folders: the FUSE device its mounts serve on, and the null
/// device.
const DEVICES: &[&str] = &["/dev/fuse", "/dev/null"];
/// Where each FUSE connection is ended, by its number: the mounter's alone to write.
const CONNECTIONS: &str = "/sys/fs/fuse/connections";
/// The request that ends a connection, named by its number.
const ABORT: &str = "--abort";

/// What the service is allowed, and the programs that confine and serve it.
#[derive(Clone, Debug)]
pub struct Confinement {
    /// The launcher's program, which runs the shim.
    pub shim: PathBuf,
    /// The `fs` program that serves the service, its mounts and the mount helper's stand-in.
    pub program: PathBuf,
    /// Where account folders appear (`~/Remote`).
    pub mounts_root: PathBuf,
    /// The state of each account: metadata, queued uploads and the content cache.
    pub state_root: PathBuf,
    /// The directories it serves its control and file sockets in.
    pub sockets: Vec<PathBuf>,
}

/// The service's command, ready to start, and the mounter that answers its mounts.
pub struct Confined {
    /// The command: the shim, its rules and the service's own arguments. The caller adds what
    /// it decides itself (a process group, a priority) before spawning.
    pub command: Command,
    /// The service's end of the relay, held until the service has it.
    relay: OwnedFd,
    mounter: Mounter,
}

impl Confined {
    /// Start the service, handing back its process and the mounter for its mounts, which the
    /// caller serves ([`Mounter::serve`]) while the service runs.
    pub fn spawn(mut self) -> io::Result<(Child, Mounter)> {
        let child = self.command.spawn();
        // The service holds its end now: the mounter's requests end when it and its mounts do.
        drop(self.relay);
        Ok((child?, self.mounter))
    }
}

impl Confinement {
    /// The rules the shim installs for `args` run by [`Self::program`].
    ///
    /// # Errors
    /// A path that is not UTF-8, which the shim's command line cannot carry.
    pub fn shim_args(&self, relay: RawFd, args: &[OsString]) -> io::Result<Vec<String>> {
        let utf8 = |what: &OsStr| {
            what.to_str().map(str::to_owned).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is not UTF-8", what.to_string_lossy()),
                )
            })
        };
        let mut ro: Vec<PathBuf> = SYSTEM.iter().map(PathBuf::from).collect();
        // A development build's program is beside the session's, outside the system.
        if let Some(dir) = self.program.parent() {
            ro.push(dir.to_path_buf());
        }
        let mut rw_noexec = vec![self.state_root.clone()];
        rw_noexec.extend(self.sockets.iter().cloned());
        rw_noexec.extend(DEVICES.iter().map(PathBuf::from));
        let mut command = vec![utf8(self.program.as_os_str())?];
        for arg in args {
            command.push(utf8(arg)?);
        }
        ShimArgs {
            ro,
            rw_noexec,
            dirs: vec![self.mounts_root.clone()],
            keep_fds: vec![relay],
            command,
            ..ShimArgs::default()
        }
        .to_args()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a path is not UTF-8"))
    }

    /// The command that runs [`Self::program`] with `args` in this confinement, after making the
    /// folders it is given: the shim refuses a rule whose folder is missing, and a confined
    /// service could not make its own sockets' directories.
    pub fn command<I, S>(&self, args: I) -> io::Result<Confined>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        use std::os::unix::process::CommandExt as _;
        std::fs::create_dir_all(&self.mounts_root)?;
        for private in std::iter::once(&self.state_root).chain(&self.sockets) {
            private_dir(private)?;
        }
        let (relay, mounter_end) = seqpacket_pair()?;
        let mounter = Mounter::new(mounter_end, &self.mounts_root)?;
        let args: Vec<OsString> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
        let number = relay.as_raw_fd();
        let mut command = Command::new(&self.shim);
        command
            .arg(SANDBOX_EXEC_SUBCOMMAND)
            .args(self.shim_args(number, &args)?)
            .env(RELAY_FD_ENV, number.to_string())
            .env(FUSERMOUNT_PATH_ENV, &self.program);
        // SAFETY: `fcntl` is async-signal-safe; it clears close-on-exec on the relay's own
        // descriptor in the child, so the service and its mounts inherit it.
        unsafe {
            command.pre_exec(move || inherit(number));
        }
        Ok(Confined {
            command,
            relay,
            mounter,
        })
    }
}

/// Make `dir` and keep it the person's alone.
fn private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// Clear close-on-exec on `fd`, in a child about to exec.
fn inherit(fd: RawFd) -> io::Result<()> {
    // SAFETY: plain integer arguments; `fd` is open in this process.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// A connected pair of packet sockets, each closed on exec.
fn seqpacket_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: `fds` is a two-integer array the kernel fills.
    let made = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    if made < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both descriptors were just made and are owned here alone.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// Send `bytes` with `fds` on `socket` as one packet.
fn send(socket: RawFd, bytes: &[u8], fds: &[RawFd]) -> io::Result<()> {
    let fd_bytes = std::mem::size_of_val(fds);
    // SAFETY: CMSG_SPACE computes a size from an integer.
    let space = unsafe { libc::CMSG_SPACE(u32::try_from(fd_bytes).unwrap_or(u32::MAX)) } as usize;
    let mut control = vec![0u8; space];
    let mut iov = libc::iovec {
        iov_base: bytes.as_ptr().cast_mut().cast(),
        iov_len: bytes.len(),
    };
    // SAFETY: zeroed is a valid msghdr; every pointer set below outlives the call.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &raw mut iov;
    message.msg_iovlen = 1;
    if !fds.is_empty() {
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = space as _;
        // SAFETY: the control buffer is CMSG_SPACE bytes for `fds`, so the first header and its
        // data fit in it.
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&raw const message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(u32::try_from(fd_bytes).unwrap_or(u32::MAX)) as _;
            std::ptr::copy_nonoverlapping(
                fds.as_ptr().cast::<u8>(),
                libc::CMSG_DATA(header),
                fd_bytes,
            );
        }
    }
    loop {
        // SAFETY: `message` points at live buffers.
        let sent = unsafe { libc::sendmsg(socket, &raw const message, libc::MSG_NOSIGNAL) };
        if sent >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Receive one packet on `socket` with the descriptors it carries; `None` once every sender is
/// gone.
fn receive(socket: RawFd) -> io::Result<Option<(Vec<u8>, Vec<OwnedFd>)>> {
    let mut bytes = vec![0u8; MESSAGE_MOST];
    // Room for the two descriptors a request carries.
    let two = u32::try_from(std::mem::size_of::<[RawFd; 2]>()).unwrap_or(u32::MAX);
    // SAFETY: CMSG_SPACE computes a size from an integer.
    let space = unsafe { libc::CMSG_SPACE(two) } as usize;
    let mut control = vec![0u8; space];
    let mut iov = libc::iovec {
        iov_base: bytes.as_mut_ptr().cast(),
        iov_len: bytes.len(),
    };
    // SAFETY: zeroed is a valid msghdr; every pointer set below outlives the call.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &raw mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = space as _;
    let got = loop {
        // SAFETY: `message` points at live buffers.
        let got = unsafe { libc::recvmsg(socket, &raw mut message, libc::MSG_CMSG_CLOEXEC) };
        if got >= 0 {
            break got.unsigned_abs();
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    };
    let mut fds = Vec::new();
    // SAFETY: the kernel filled the control buffer; the headers are walked within its length.
    unsafe {
        let mut header = libc::CMSG_FIRSTHDR(&raw const message);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(header).cast::<RawFd>();
                #[allow(
                    clippy::useless_conversion,
                    reason = "`cmsg_len` is a `size_t` on glibc and a `socklen_t` on musl"
                )]
                let len = usize::try_from((*header).cmsg_len)
                    .unwrap_or(0)
                    .saturating_sub(libc::CMSG_LEN(0) as usize)
                    .checked_div(std::mem::size_of::<RawFd>())
                    .unwrap_or(0);
                for index in 0..len {
                    fds.push(OwnedFd::from_raw_fd(data.add(index).read_unaligned()));
                }
            }
            header = libc::CMSG_NXTHDR(&raw const message, header);
        }
    }
    if got == 0 && fds.is_empty() {
        return Ok(None);
    }
    if message.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a mount request did not fit",
        ));
    }
    bytes.truncate(got);
    Ok(Some((bytes, fds)))
}

/// The session's side of the relay: it runs `fusermount3` for the confined service, for folders
/// under the mounts root alone.
pub struct Mounter {
    socket: OwnedFd,
    root: Arc<Root>,
}

/// The mounts root, by its resolved path and by a descriptor every check starts from, and the
/// connections of the mounts made there for the service.
struct Root {
    path: PathBuf,
    fd: OwnedFd,
    made: Mutex<HashSet<u32>>,
}

impl Mounter {
    fn new(socket: OwnedFd, mounts_root: &Path) -> io::Result<Self> {
        use rustix::fs::{Mode, OFlags};
        // fuser hands the helper the mount point resolved, so the root is compared resolved.
        let path = std::fs::canonicalize(mounts_root)?;
        let fd = rustix::fs::open(
            &path,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        Ok(Self {
            socket,
            root: Arc::new(Root {
                path,
                fd,
                made: Mutex::default(),
            }),
        })
    }

    /// Answer the service's mount requests until it and every mount it started are gone.
    pub fn serve(self) {
        loop {
            match receive(self.socket.as_raw_fd()) {
                Ok(None) => return,
                Ok(Some((bytes, mut fds))) => {
                    if fds.is_empty() {
                        continue;
                    }
                    let reply = fds.remove(0);
                    let comm = fds.into_iter().next();
                    let root = Arc::clone(&self.root);
                    // A mount helper keeps running while its mount does when asked to unmount
                    // it on its own: each request is answered by itself.
                    let spawned = std::thread::Builder::new()
                        .name("fusermount-relay".into())
                        .spawn(move || {
                            let (code, said) = root.answer(&split(&bytes), comm);
                            let mut answer = code.to_le_bytes().to_vec();
                            answer.extend_from_slice(said.as_bytes());
                            answer.truncate(MESSAGE_MOST);
                            let _ = send(reply.as_raw_fd(), &answer, &[]);
                        });
                    if let Err(error) = spawned {
                        tracing::warn!(%error, "a mount request was not answered");
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "the files service's mount requests ended");
                    return;
                }
            }
        }
    }
}

/// A request's arguments, as the helper was given them.
fn split(bytes: &[u8]) -> Vec<OsString> {
    if bytes.is_empty() {
        return Vec::new();
    }
    bytes
        .split(|byte| *byte == 0)
        .map(|arg| OsStr::from_bytes(arg).to_owned())
        .collect()
}

/// What a request asks of `fusermount3`.
#[derive(Debug, PartialEq, Eq)]
struct Asked {
    unmount: bool,
    /// The flags an unmount passes on (`-q`, `-z`).
    flags: Vec<OsString>,
    options: Option<OsString>,
    point: PathBuf,
}

/// Read the arguments fuser and the files service give the mount helper:
/// `[-o OPTIONS] -- POINT` to mount, `-u [-q] [-z] -- POINT` to unmount. Anything else is refused.
fn asked(args: &[OsString]) -> Result<Asked, String> {
    let mut unmount = false;
    let mut flags = Vec::new();
    let mut options = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.to_str() {
            Some("-u") => unmount = true,
            Some("-q" | "-z") => flags.push(arg.clone()),
            Some("-o") => {
                options = Some(
                    rest.next()
                        .ok_or_else(|| "-o names no options".to_owned())?
                        .clone(),
                );
            }
            Some("--") => {
                let point = rest.next().ok_or_else(|| "no folder is named".to_owned())?;
                if rest.next().is_some() {
                    return Err("one folder is named".into());
                }
                if unmount && options.is_some() || !unmount && !flags.is_empty() {
                    return Err("those arguments do not go together".into());
                }
                return Ok(Asked {
                    unmount,
                    flags,
                    options,
                    point: PathBuf::from(point),
                });
            }
            _ => return Err(format!("{} is not asked here", arg.to_string_lossy())),
        }
    }
    Err("no folder is named".into())
}

impl Root {
    /// Run `fusermount3` as `args` ask, for a folder under this root: its exit code and what it
    /// said.
    fn answer(&self, args: &[OsString], comm: Option<OwnedFd>) -> (i32, String) {
        match self.run(args, comm) {
            Ok(answer) => answer,
            Err(refused) => (1, format!("fusermount3: {refused}\n")),
        }
    }

    fn run(&self, args: &[OsString], comm: Option<OwnedFd>) -> Result<(i32, String), String> {
        use std::os::unix::process::CommandExt as _;
        if let [abort, connection] = args
            && abort == ABORT
        {
            let connection = connection
                .to_str()
                .and_then(|number| number.parse().ok())
                .ok_or_else(|| "a connection is named by its number".to_owned())?;
            return self
                .abort(connection, &mountinfo()?)
                .map(|()| (0, String::new()));
        }
        let asked = asked(args)?;
        self.beneath(&asked.point)?;
        // The connection of a folder about to be unmounted, read while it is mounted.
        let unmounting = asked
            .unmount
            .then(|| mountinfo().ok())
            .flatten()
            .and_then(|listed| crate::fuse_session::fuse_connection_at(&listed, &asked.point))
            .map(|(_, connection)| connection)
            .filter(|connection| self.made().contains(connection))
            .map(|connection| (connection, crate::fuse_session::held_abort(connection)));
        let mut command = Command::new(crate::fuse_session::FUSERMOUNT);
        command.stdin(Stdio::null());
        if asked.unmount {
            command.arg("-u").args(&asked.flags);
        } else {
            let comm =
                comm.ok_or_else(|| "a mount sends its device back on a socket".to_owned())?;
            if let Some(options) = &asked.options {
                command.arg("-o").arg(options);
            }
            let number = comm.as_raw_fd();
            command.env(COMM_FD_ENV, number.to_string());
            // SAFETY: `fcntl` is async-signal-safe; it clears close-on-exec on the socket the
            // helper sends the device back on, which this closure keeps open until the exec.
            unsafe {
                command.pre_exec(move || {
                    let _held = comm.as_fd();
                    inherit(number)
                });
            }
        }
        command.arg("--").arg(&asked.point);
        let output = command
            .output()
            .map_err(|error| format!("{} did not run: {error}", crate::fuse_session::FUSERMOUNT))?;
        let code = output.status.code().unwrap_or(1);
        if code == 0 {
            if asked.unmount {
                if let Some((connection, held)) = unmounting {
                    self.unmounted(connection, held);
                }
            } else if let Some((_, connection)) = mountinfo()
                .ok()
                .and_then(|listed| crate::fuse_session::fuse_connection_at(&listed, &asked.point))
            {
                self.made().insert(connection);
            }
        }
        Ok((code, String::from_utf8_lossy(&output.stderr).into_owned()))
    }

    /// The connections of the mounts made for the service.
    fn made(&self) -> std::sync::MutexGuard<'_, HashSet<u32>> {
        self.made.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The service's mount at `connection` was unmounted: a connection it leaves behind (the
    /// folder still in use, or mounted on elsewhere the mount reached) is ended through `held`,
    /// its abort entry opened while the mount pinned it, since the number may already name the
    /// next mount's. The number is no longer the service's.
    fn unmounted(&self, connection: u32, held: Option<std::fs::File>) {
        let listed = mountinfo().unwrap_or_default();
        let still = crate::fuse_session::fuse_mounts(&listed).any(|(_, at)| at == connection);
        if let Some(held) = held.filter(|_| !still) {
            let _ = crate::fuse_session::end_held(held);
        }
        self.made().remove(&connection);
    }

    /// End `connection`, which must be one this mounter made for the service and which
    /// `mountinfo` lists mounted under the root alone. One already gone is ended.
    fn abort(&self, connection: u32, mountinfo: &str) -> Result<(), String> {
        let refused = || format!("connection {connection} is no mount of the files service's");
        if !self.made().contains(&connection) {
            return Err(refused());
        }
        let points: Vec<PathBuf> = crate::fuse_session::fuse_mounts(mountinfo)
            .filter(|(_, at)| *at == connection)
            .map(|(point, _)| point)
            .collect();
        let control = Path::new(CONNECTIONS).join(connection.to_string());
        if points.is_empty() {
            // Its number is still the service's while its entry is gone with it; an entry with no
            // mount here is no longer known to be.
            return if control.exists() {
                Err(refused())
            } else {
                Ok(())
            };
        }
        if !points.iter().all(|point| self.beneath(point).is_ok()) {
            return Err(refused());
        }
        write_abort(&control).map_err(|error| format!("connection {connection}: {error}"))
    }

    /// Whether `point` is a folder under this root, reached without a link.
    fn beneath(&self, point: &Path) -> Result<(), String> {
        use rustix::fs::{Mode, OFlags, ResolveFlags};
        let refused = || {
            format!(
                "{} is not a folder under {}",
                point.display(),
                self.path.display()
            )
        };
        let inside = point.strip_prefix(&self.path).map_err(|_| refused())?;
        if inside.as_os_str().is_empty()
            || !inside
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(refused());
        }
        rustix::fs::openat2(
            &self.fd,
            inside,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )
        .map(drop)
        .map_err(|_| refused())
    }
}

/// The session's own mounts, as the kernel lists them now.
fn mountinfo() -> Result<String, String> {
    std::fs::read_to_string("/proc/self/mountinfo")
        .map_err(|error| format!("the mounts are not listed: {error}"))
}

/// End the connection whose control entry is `control`. One already gone is ended.
fn write_abort(control: &Path) -> io::Result<()> {
    match std::fs::write(control.join("abort"), b"1") {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// End the FUSE connection whose control entry is `control` through the session's mounter, when
/// this is a confined files service or a mount of one: `None` otherwise, where the caller writes
/// the entry itself.
#[must_use]
pub fn relay_abort(control: &Path) -> Option<io::Result<()>> {
    let relay: RawFd = std::env::var(RELAY_FD_ENV).ok()?.parse().ok()?;
    let connection = control.file_name()?.to_owned();
    Some(
        relay_request(relay, &[ABORT.into(), connection], None).and_then(|(code, said)| {
            if code == 0 {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    said.trim_end().to_owned(),
                ))
            }
        }),
    )
}

/// Serve as `fusermount3` when this program was started as the mount helper of a confined
/// service: hand the request to the session's mounter and answer as it does. `None` when this is
/// no such start, and the program goes on as itself.
#[must_use]
pub fn dispatch_early() -> Option<i32> {
    let relay: RawFd = std::env::var(RELAY_FD_ENV).ok()?.parse().ok()?;
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // fuser starts the helper with these first, and no `fs` subcommand starts so.
    if !matches!(
        args.first().and_then(|first| first.to_str()),
        Some("-o" | "-u" | "--")
    ) {
        return None;
    }
    let comm: Option<RawFd> = std::env::var(COMM_FD_ENV)
        .ok()
        .and_then(|fd| fd.parse().ok());
    Some(match relay_request(relay, &args, comm) {
        Ok((code, said)) => {
            eprint!("{said}");
            code
        }
        Err(error) => {
            eprintln!("fusermount3: the session that mounts cloud folders did not answer: {error}");
            1
        }
    })
}

/// Hand `args` and a mount's device socket `comm` to the mounter on `relay`, and wait for its
/// answer.
fn relay_request(
    relay: RawFd,
    args: &[OsString],
    comm: Option<RawFd>,
) -> io::Result<(i32, String)> {
    let (ours, theirs) = seqpacket_pair()?;
    let mut bytes = Vec::new();
    for (index, arg) in args.iter().enumerate() {
        if index > 0 {
            bytes.push(0);
        }
        bytes.extend_from_slice(arg.as_bytes());
    }
    let mut fds = vec![theirs.as_raw_fd()];
    fds.extend(comm);
    send(relay, &bytes, &fds)?;
    drop(theirs);
    let (answer, _) = receive(ours.as_raw_fd())?.ok_or_else(|| {
        io::Error::new(io::ErrorKind::UnexpectedEof, "it ended before it answered")
    })?;
    let (code, said) = answer
        .split_at_checked(4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "its answer was cut short"))?;
    let code = i32::from_le_bytes(code.try_into().map_err(io::Error::other)?);
    Ok((code, String::from_utf8_lossy(said).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    /// The helper's two shapes are read; anything else is refused before any helper runs.
    #[test]
    fn only_a_mount_or_an_unmount_of_one_folder_is_asked() {
        assert_eq!(
            asked(&args(&["-o", "fsname=tilo-cloud,nodev", "--", "/r/Cloud"])),
            Ok(Asked {
                unmount: false,
                flags: Vec::new(),
                options: Some("fsname=tilo-cloud,nodev".into()),
                point: "/r/Cloud".into(),
            })
        );
        assert_eq!(
            asked(&args(&["-u", "-q", "-z", "--", "/r/Cloud"])).map(|a| (a.unmount, a.flags)),
            Ok((true, args(&["-q", "-z"])))
        );
        for refused in [
            &["--", "/r/a", "/r/b"][..],
            &["-u", "-o", "x", "--", "/r/a"],
            &["-z", "--", "/r/a"],
            &["--help"],
            &["-o", "x"],
        ] {
            assert!(asked(&args(refused)).is_err(), "{refused:?} is refused");
        }
    }

    /// A folder under the root is allowed; the root itself, a folder beside it, a climb out and
    /// a link out are not.
    #[test]
    fn only_a_folder_under_the_mounts_root_reached_without_a_link_is_mounted() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path().join("Remote");
        std::fs::create_dir_all(root_path.join("Cloud")).unwrap();
        std::fs::create_dir_all(dir.path().join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("elsewhere"), root_path.join("Link")).unwrap();
        let (_, end) = seqpacket_pair().unwrap();
        let mounter = Mounter::new(end, &root_path).unwrap();
        let root = &mounter.root;
        assert_eq!(root.beneath(&root.path.join("Cloud")), Ok(()));
        for refused in [
            root.path.clone(),
            root.path.join("Link"),
            root.path.join("Cloud/../../elsewhere"),
            root.path.join("Missing"),
            root.path.parent().unwrap().join("elsewhere"),
        ] {
            assert!(
                root.beneath(&refused).is_err(),
                "{} is refused",
                refused.display()
            );
        }
    }

    /// The mounter ends a connection it mounted for the service while that is mounted under the
    /// root alone: one it did not mount, or one also mounted elsewhere, is refused, and so is one
    /// no longer mounted whose entry is still there.
    #[test]
    fn only_a_connection_of_the_services_own_mount_under_the_root_is_ended() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path().join("Remote");
        std::fs::create_dir_all(root_path.join("Cloud")).unwrap();
        let (_, end) = seqpacket_pair().unwrap();
        let mounter = Mounter::new(end, &root_path).unwrap();
        let root = &mounter.root;
        let line = |id: u32, point: &Path| {
            format!(
                "60 25 0:{id} / {} rw,nosuid,nodev - fuse.tilo-cloud tilo-cloud rw\n",
                point.display()
            )
        };
        let cloud = root.path.join("Cloud");
        let elsewhere = dir.path().join("elsewhere");
        // A connection the mounter never made, though it is mounted under the root.
        let not_made = 4_000_001;
        assert!(root.abort(not_made, &line(not_made, &cloud)).is_err());
        // One it made, also mounted outside the root.
        let made = 4_000_002;
        root.made().insert(made);
        let both = format!("{}{}", line(made, &cloud), line(made, &elsewhere));
        assert!(root.abort(made, &both).is_err());
        // One it made, mounted under the root alone: its entry is gone here, so it is ended.
        assert_eq!(root.abort(made, &line(made, &cloud)), Ok(()));
        // An existing connection's number it never made, asked over the relay as the service
        // asks it, is refused there too.
        let existing = std::fs::read_dir(CONNECTIONS)
            .into_iter()
            .flatten()
            .flatten()
            .find_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok());
        let asked = existing.unwrap_or(not_made).to_string();
        let (service, mounter_end) = seqpacket_pair().unwrap();
        let serving = Mounter::new(mounter_end, &root_path).unwrap();
        let served = std::thread::spawn(move || serving.serve());
        let (code, said) =
            relay_request(service.as_raw_fd(), &args(&[ABORT, asked.as_str()]), None).unwrap();
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("no mount of the files service"), "{said}");
        drop(service);
        served.join().unwrap();
    }

    /// A request travels with its descriptors, and every sender gone ends the mounter's reads.
    #[test]
    fn a_request_and_its_sockets_reach_the_mounter() {
        let (service, mounter) = seqpacket_pair().unwrap();
        let (reply, _kept) = seqpacket_pair().unwrap();
        send(
            service.as_raw_fd(),
            b"-u\0--\0/r/Cloud",
            &[reply.as_raw_fd()],
        )
        .unwrap();
        let (bytes, fds) = receive(mounter.as_raw_fd()).unwrap().unwrap();
        assert_eq!(split(&bytes), args(&["-u", "--", "/r/Cloud"]));
        assert_eq!(fds.len(), 1);
        drop(service);
        assert!(receive(mounter.as_raw_fd()).unwrap().is_none());
    }
}
