//! Native browser helper launch boundary.
//!
//! Every helper, including dedicated service profiles, excludes the reviewed
//! migration projection before exec. The UI owns the protocol, not OS read
//! authority; session cleanup stays with its existing lease-holding owner.
use std::path::{Path, PathBuf};
use std::process::Command;

/// Construct a helper command without the app's allocator or loader overrides.
/// On Linux only standard streams and descriptors explicitly handed to the
/// returned command can reach the helper.
///
/// # Errors
/// Refuses malformed projections and unavailable mandatory read confinement.
pub fn command(host: &Path) -> std::io::Result<Command> {
    let mut command = Command::new(host);
    command.env_remove("LD_LIBRARY_PATH");
    command.env_remove("LD_PRELOAD");
    #[cfg(target_os = "linux")]
    restrict_descriptors(&mut command);
    exclude_migration_from_engine(&mut command, Path::new(crate::PROJECTION_DIRECTORY))?;
    Ok(command)
}

#[cfg(target_os = "linux")]
fn restrict_descriptors(command: &mut Command) {
    use std::os::unix::process::CommandExt as _;

    // The window's service numbers may be reused for unrelated files in the host.
    for (key, _) in std::env::vars_os() {
        let name = key.as_encoded_bytes();
        if name.starts_with(b"TILO_") && name.ends_with(b"_FD") {
            command.env_remove(key);
        }
    }
    command.env_remove("TILO_TILOLANG_PAGE");
    command.env_remove("WAYLAND_SOCKET");

    // Do this in the child, even for services the window has not opened yet.
    // Deferring closure until exec keeps the error pipe and the migration
    // policy usable. The profile lock and frame memory clear their own flags
    // in the pre_exec callbacks the caller registers after this one.
    // SAFETY: the child makes one pointer-free syscall, without locks or allocation.
    unsafe {
        command.pre_exec(|| {
            if libc::syscall(
                libc::SYS_close_range,
                3_u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Attach the read exclusion used by the helper command factory.
///
/// A missing projection grants nothing and needs no policy. A present invalid
/// projection fails closed. The caller still owns spawning/reaping the child.
#[cfg(target_os = "linux")]
pub fn exclude_migration_from_engine(
    command: &mut Command,
    projection: &Path,
) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    match std::fs::symlink_metadata(projection) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => {
            return Err(std::io::Error::other(
                "Invalid browser migration projection",
            ));
        }
    }
    let policy = sandbox_core::read_exclusion::PreparedReadExclusion::prepare(projection)?;
    // SAFETY: all policy construction happens above. The callback performs only
    // integer-only kernel calls; no allocations, locks, paths or shared state.
    unsafe {
        command.pre_exec(move || policy.install_before_exec());
    }
    Ok(())
}

/// Other hosts never receive the Linux launcher's migration projection.
///
/// # Errors
/// Refuses an unexpected projection rather than launching without confinement.
#[cfg(not(target_os = "linux"))]
pub fn exclude_migration_from_engine(
    _command: &mut Command,
    projection: &Path,
) -> std::io::Result<()> {
    match std::fs::symlink_metadata(projection) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(_) => Err(std::io::Error::other(
            "Browser migration confinement is unavailable",
        )),
    }
}

/// The engine shipped in a macOS app bundle, if this host uses that layout.
pub fn bundled_host(executable: Option<&Path>) -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let contents = executable?.parent()?.parent()?;
    Some(
        contents
            .join("Frameworks")
            .join("Browser Engine.app/Contents/MacOS/tilo-chromium-host"),
    )
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    use tilo_process::rendezvous::{Joined, Rendezvous};
    use tilo_process::shared_memory::SharedMemory;
    use tilo_test_env::{SpawnUnderEnvLock as _, TestHome};

    #[test]
    fn only_the_engine_descriptors_survive_exec() {
        // Other tests must never spawn with these deliberately inheritable sockets.
        if !tilo_test_env::in_own_process_here(
            module_path!(),
            "only_the_engine_descriptors_survive_exec",
        ) {
            return;
        }
        let mut home = TestHome::new().unwrap();
        let (vault, clipboard) = UnixStream::pair().unwrap();
        let unnamed = vault.try_clone().unwrap();
        let fds = [
            vault.as_raw_fd(),
            clipboard.as_raw_fd(),
            unnamed.as_raw_fd(),
        ];
        for fd in fds {
            // SAFETY: the test owns each live socket, and only changes its descriptor flags.
            assert_eq!(unsafe { libc::fcntl(fd, libc::F_SETFD, 0) }, 0);
        }
        home.env()
            .set("TILO_SVC_NATIVE_FD", vault.as_raw_fd().to_string())
            .set("TILO_SVC_CLIPBOARD_FD", clipboard.as_raw_fd().to_string())
            .set("TILO_TILOLANG_PAGE", "36,37")
            .set("WAYLAND_SOCKET", "38");

        let profile = Rendezvous::beside(home.home()).unwrap();
        let Joined::Owner(owner) = profile.join(Duration::ZERO, |_| Ok(())).unwrap() else {
            panic!("a fresh profile already had an owner");
        };
        let memory = SharedMemory::create("tilo-chromium-frames", 4096).unwrap();
        let probe = |mut child: Command| {
            child.args(["-c", r#"
                for fd in "$2" "$3" "$4"; do
                    if [ -S "/proc/self/fd/$fd" ]; then echo socket; fi
                done
                if [ -n "${TILO_SVC_NATIVE_FD-}${TILO_SVC_CLIPBOARD_FD-}${TILO_TILOLANG_PAGE-}${WAYLAND_SOCKET-}" ]; then
                    echo names
                fi
                for fd in /proc/self/fd/*; do
                    if [ "$fd" -ef "$1" ]; then echo lock; fi
                done
                if [ -s "/proc/self/fd/${5#--frame-memory-fd=}" ]; then echo frames; fi
            "#, "helper"])
                .arg(home.root().join("home.lock"))
                .args(fds.map(|fd| fd.to_string()));
            owner.hold_with(&mut child);
            memory.hand_to(&mut child, "--frame-memory-fd=");
            let result = child.output_locked().unwrap();
            assert!(result.status.success(), "{result:?}");
            String::from_utf8(result.stdout).unwrap()
        };
        let host = Path::new("/bin/sh");
        assert_eq!(probe(command(host).unwrap()), "lock\nframes\n");
        // The sockets are still inheritable in the parent after the helper exits.
        assert_eq!(
            probe(Command::new(host)),
            "socket\nsocket\nsocket\nnames\nlock\nframes\n"
        );
    }
}
