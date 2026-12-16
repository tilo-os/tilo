#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test fixture: a failed step is the assertion"
)]

//! A mounted folder answers like a filesystem: a name removed can be made again at once, and a
//! tree removed reports nothing left behind.

use super::*;
use crate::store::ContentStore;
use std::path::Path;
use tilo_test_env::SpawnUnderEnvLock as _;

/// These tests mount a real FUSE filesystem. A machine that cannot (a test sandbox without
/// `/dev/fuse` or the helper that mounts it) leaves them out; the real-fuse check requires
/// them, and fails rather than skips when the capability is missing there.
macro_rules! require_fuse {
    () => {
        tilo_test_env::require_capability!(
            Fuse,
            crate::fuse_session::mountable(
                Path::new("/dev/fuse"),
                std::env::var_os("PATH").as_deref()
            ),
            "requires /dev/fuse and fusermount3"
        );
    };
}

/// A filesystem over an empty namespace, with the runtime it runs on, built as the
/// peer's own mount is: with version history, writer names, pinned hydration and staged writes.
fn mounted(state: &Path) -> (QuickFS, tokio::runtime::Runtime) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    // The store and the mount start tasks on the runtime this test keeps.
    let _entered = runtime.enter();
    let hydrator = Arc::new(Hydrator::new(Arc::new(ContentStore::memory())));
    let namespace = Arc::new(Mutex::new(Namespace::new("mount-tests").unwrap()));
    let fs = QuickFS::over(namespace, hydrator)
        .with_actor(fs_protocol::FileActor {
            person: fs_protocol::Ed25519PublicKey::from_bytes([3; 32]),
            device: fs_protocol::Ed25519PublicKey::from_bytes([4; 32]),
        })
        .with_writers(Arc::new(crate::writer::WriterResolver::default()))
        .with_pinned_hydration()
        .with_unsaved_store(crate::unsaved::UnsavedStore::open(state.join("unsaved")).unwrap())
        .with_write_stage_dir(state.join("stage"));
    (fs, runtime)
}

/// Mount `fs` at `at`, keeping its session alive while the returned guard lives.
fn mount(fs: QuickFS, at: &Path) -> fuser::BackgroundSession {
    let mut config = fuser::Config::default();
    config.mount_options = vec![fuser::MountOption::FSName("quickfs-test".to_owned())];
    config.n_threads = Some(2);
    config.clone_fd = true;
    config.acl = fuser::SessionACL::Owner;
    fuser::spawn_mount(fs.serve(), at, &config).unwrap()
}

fn unmount(session: fuser::BackgroundSession, at: &Path) {
    let _ = crate::fuse_session::unmount_and_join(session, at);
}

/// A name taken by a directory, a file, a directory again, each removed before the next is
/// made: the mount answers like any filesystem, however often a name is made and taken. A
/// directory made where one was removed is empty.
#[test]
fn a_name_can_be_made_and_taken_again_and_again() {
    require_fuse!();
    let tmp = tempfile::tempdir().unwrap();
    let at = tmp.path().join("mnt");
    std::fs::create_dir(&at).unwrap();
    let (fs, runtime) = mounted(tmp.path());
    let session = mount(fs, &at);

    for round in 0..20 {
        std::fs::create_dir(at.join("x")).unwrap();
        std::fs::write(at.join("x/a.txt"), b"a").unwrap();
        std::fs::create_dir(at.join("x/y")).unwrap();
        std::fs::remove_dir_all(at.join("x")).unwrap();
        assert!(
            !at.join("x").exists(),
            "round {round}: the directory is gone"
        );
        std::fs::write(at.join("x"), b"file").unwrap();
        std::fs::remove_file(at.join("x")).unwrap();
        std::fs::create_dir(at.join("x")).unwrap();
        assert_eq!(
            std::fs::read_dir(at.join("x")).unwrap().count(),
            0,
            "round {round}: a directory made again where one was removed is empty"
        );
        std::fs::remove_dir(at.join("x")).unwrap();
    }

    unmount(session, &at);
    drop(runtime);
}

/// A folder still in use when it is unmounted: a file held open in it, and a process standing
/// in it. Unmounting ends its connection whatever holds it, so the session's thread returns and
/// the filesystem it served is let go; the file held answers that the connection is gone.
#[test]
fn a_folder_in_use_is_unmounted_and_its_session_ends() {
    require_fuse!();
    let tmp = tempfile::tempdir().unwrap();
    let at = tmp.path().join("mnt");
    std::fs::create_dir(&at).unwrap();
    let (fs, runtime) = mounted(tmp.path());
    let session = mount(fs, &at);

    std::fs::write(at.join("held.txt"), b"held").unwrap();
    let held = std::fs::File::open(at.join("held.txt")).unwrap();
    let mut standing = std::process::Command::new("sleep")
        .arg("600")
        .current_dir(&at)
        .spawn_locked()
        .unwrap();

    let (ended, unmounted) = std::sync::mpsc::channel();
    let mount_point = at.clone();
    std::thread::spawn(move || {
        let _ = ended.send(crate::fuse_session::unmount_and_join(session, &mount_point));
    });
    let unmounted = unmounted.recv_timeout(std::time::Duration::from_secs(30));
    standing.kill().unwrap();
    standing.wait().unwrap();
    unmounted
        .expect("the session of a folder in use did not end when it was unmounted")
        .expect("the folder in use unmounts");

    let mut read = Vec::new();
    let error = std::io::Read::read_to_end(&mut &held, &mut read)
        .expect_err("a file held in the folder reads nothing once its connection ended");
    assert_eq!(
        error.raw_os_error(),
        Some(libc::ENOTCONN),
        "the file held answers that its connection is gone: {error}"
    );
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap();
    assert!(
        crate::fuse_session::fuse_mount_at(&mounts, &at).is_none(),
        "the folder is not mounted any more: {mounts}"
    );
    drop(runtime);
}

/// A folder whose mount another mount namespace holds a copy of (one made after it was
/// mounted, as a sandbox or a container is): unmounting it here succeeds, yet its filesystem
/// stays mounted there. Its connection is ended all the same, so the session's thread returns
/// rather than serving the copy for as long as that namespace lives.
#[test]
fn a_folder_mounted_in_another_namespace_too_is_unmounted_and_its_session_ends() {
    require_fuse!();
    let tmp = tempfile::tempdir().unwrap();
    let at = tmp.path().join("mnt");
    std::fs::create_dir(&at).unwrap();
    let (fs, runtime) = mounted(tmp.path());
    let session = mount(fs, &at);
    std::fs::write(at.join("kept.txt"), b"kept").unwrap();

    // A namespace of its own, with a copy of every mount here, this one among them.
    let mut elsewhere = std::process::Command::new("unshare")
        .args(["--user", "--map-root-user", "--mount", "--", "sleep", "600"])
        .stdin(std::process::Stdio::null())
        .spawn_locked()
        .expect("unshare makes a namespace of its own");
    let copied = elsewhere.id();
    let started = std::time::Instant::now();
    while !std::fs::read_to_string(format!("/proc/{copied}/mountinfo"))
        .is_ok_and(|mounts| mounts.contains(at.file_name().unwrap().to_str().unwrap()))
        || std::fs::read_link(format!("/proc/{copied}/ns/mnt")).ok()
            == std::fs::read_link("/proc/self/ns/mnt").ok()
    {
        assert!(
            elsewhere.try_wait().unwrap().is_none(),
            "unshare could not make a namespace of its own"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the namespace never held a copy of the mount"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    let (ended, unmounted) = std::sync::mpsc::channel();
    let mount_point = at.clone();
    std::thread::spawn(move || {
        let _ = ended.send(crate::fuse_session::unmount_and_join(session, &mount_point));
    });
    let unmounted = unmounted.recv_timeout(std::time::Duration::from_secs(30));
    elsewhere.kill().unwrap();
    elsewhere.wait().unwrap();
    unmounted
        .expect("the session of a folder mounted elsewhere too did not end when it was unmounted")
        .expect("the folder unmounts");
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap();
    assert!(
        crate::fuse_session::fuse_mount_at(&mounts, &at).is_none(),
        "the folder is not mounted here any more: {mounts}"
    );
    drop(runtime);
}

/// `rm -rf` of a tree of directories and files: every name in it goes, and the whole removal
/// reports nothing left.
#[test]
fn a_tree_removed_takes_every_name_with_it() {
    require_fuse!();
    let tmp = tempfile::tempdir().unwrap();
    let at = tmp.path().join("mnt");
    std::fs::create_dir(&at).unwrap();
    let (fs, runtime) = mounted(tmp.path());
    let session = mount(fs, &at);

    std::fs::create_dir_all(at.join("a/b/c")).unwrap();
    std::fs::write(at.join("a/b/c/one.txt"), b"one").unwrap();
    std::fs::write(at.join("a/b/two.txt"), b"two").unwrap();
    std::fs::remove_dir_all(at.join("a")).unwrap();
    assert!(!at.join("a").exists(), "the removed tree is gone");
    std::fs::create_dir_all(at.join("a/b/c")).unwrap();
    assert!(at.join("a/b/c").is_dir(), "and can be made again");

    unmount(session, &at);
    drop(runtime);
}

/// A process table naming this test's own thread as a desktop program (a text editor launched
/// from the desktop, as its scope names it), so every request the kernel hands the mount from
/// this thread comes from that program.
fn editor_procs(dir: &Path) -> crate::writer::WriterResolver {
    procs_as(dir, "app-gnome-org.gnome.TextEditor-4242.scope")
}

/// A process table naming this test's own thread as the program the systemd unit `scope`
/// holds.
fn procs_as(dir: &Path, scope: &str) -> crate::writer::WriterResolver {
    let proc = dir.join("proc");
    let pid = std::process::id();
    let tid = rustix::thread::gettid()
        .as_raw_nonzero()
        .get()
        .unsigned_abs();
    let uid = rustix::process::geteuid().as_raw();
    std::fs::create_dir_all(proc.join(pid.to_string())).unwrap();
    std::fs::create_dir_all(proc.join(tid.to_string())).unwrap();
    std::fs::write(proc.join("stat"), "cpu 1 2 3\nbtime 1700000000\n").unwrap();
    std::fs::write(
        proc.join(tid.to_string()).join("status"),
        format!("Tgid:\t{pid}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
    )
    .unwrap();
    std::fs::write(
        proc.join(pid.to_string()).join("stat"),
        format!(
            "{pid} (gnome-text-edit) S 1 {pid} {pid} 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 7 0 0"
        ),
    )
    .unwrap();
    std::fs::write(proc.join(pid.to_string()).join("environ"), b"").unwrap();
    std::fs::write(
        proc.join(pid.to_string()).join("cgroup"),
        format!("0::/user.slice/user-1000.slice/user@1000.service/app.slice/{scope}\n"),
    )
    .unwrap();
    let applications = dir.join("applications");
    std::fs::create_dir_all(&applications).unwrap();
    std::fs::write(
        applications.join("org.gnome.TextEditor.desktop"),
        "[Desktop Entry]\nName=Text Editor\n",
    )
    .unwrap();
    crate::writer::WriterResolver::new(proc, vec![applications])
}

/// The workspace `w`, owned by someone else, where the person at this device (key `[3; 32]`,
/// as [`mounted`] names them) holds `role`.
fn policy_with(role: tilo_action_policy::Role) -> tilo_action_policy::WorkspacePolicy {
    let mut policy = tilo_action_policy::WorkspacePolicy::new("w", "11".repeat(32));
    policy.members.insert("03".repeat(32), role.into());
    policy
}

/// An editor saving a file the way desktop editors do (a new file beside it, then renamed over
/// it), from a program the desktop launched: the person's own access decides it, so an editor's
/// save lands and a viewer's is refused as a read-only file system.
#[test]
fn a_desktop_editor_saves_with_its_person_s_access() {
    require_fuse!();
    for (role, saves) in [
        (tilo_action_policy::Role::Editor, true),
        (tilo_action_policy::Role::Viewer, false),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let at = tmp.path().join("mnt");
        std::fs::create_dir(&at).unwrap();
        let (fs, runtime) = mounted(tmp.path());
        // The file the person opens was already there.
        fs.apply_local_file(Path::new("note.txt"), b"before", 1_000)
            .unwrap();
        let admission = crate::admission::FileAdmission::new(
            &"03".repeat(32),
            Box::new(move || Some(policy_with(role))),
            crate::admission::tests::invoked_by(),
        )
        .unwrap();
        let fs = fs
            .with_writers(Arc::new(editor_procs(tmp.path())))
            .with_admission(Arc::new(admission));
        let session = mount(fs, &at);

        let save = (|| {
            let staged = at.join(".goutputstream-ABC123");
            let mut file = std::fs::File::create(&staged)?;
            std::io::Write::write_all(&mut file, b"after")?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&staged, at.join("note.txt"))
        })();
        let now = std::fs::read(at.join("note.txt")).unwrap();
        unmount(session, &at);
        drop(runtime);

        if saves {
            save.unwrap();
            assert_eq!(now, b"after", "{role:?}: the save lands");
        } else {
            let refused = save.unwrap_err();
            assert_eq!(
                refused.raw_os_error(),
                Some(EROFS),
                "{role:?}: refused as a read-only file system, not lost: {refused}"
            );
            assert_eq!(now, b"before", "{role:?}: the file is as it was");
        }
    }
}

/// A Tilo app the workspace refuses its files reads none of them through the folder, though
/// the person reads them there: the app's grant decides what it reads as it decides what it
/// writes. Its sandbox holds the folder only as long as the grant does; the mount is what
/// refuses a process that reached it anyway.
#[test]
fn an_app_refused_the_workspaces_files_reads_none_of_them() {
    const APP: &str = "so.example.reader";
    require_fuse!();
    let tmp = tempfile::tempdir().unwrap();
    let at = tmp.path().join("mnt");
    std::fs::create_dir(&at).unwrap();
    let (fs, runtime) = mounted(tmp.path());
    fs.apply_local_file(Path::new("diary.txt"), b"secret", 1_000)
        .unwrap();
    let mut policy = policy_with(tilo_action_policy::Role::Editor);
    policy.grants.push(tilo_action_policy::Grant::new(
        "no-reads-for-the-reader",
        tilo_action_policy::Grantee::app(APP),
        tilo_action_policy::TreePath::workspace("w").joined(&fs_protocol::file_action::tree_node()),
        tilo_action_types::KindSet::ALL,
        tilo_action_policy::Answer::Deny,
        tilo_action_policy::Grantee::person("11".repeat(32)),
    ));
    let admission = crate::admission::FileAdmission::new(
        &"03".repeat(32),
        Box::new(move || Some(policy.clone())),
        crate::admission::tests::invoked_by(),
    )
    .unwrap();
    let fs = fs
        .with_writers(Arc::new(procs_as(
            tmp.path(),
            &format!("app-tilo-{APP}-4243.scope"),
        )))
        .with_admission(Arc::new(admission));
    let session = mount(fs, &at);

    let read = std::fs::read(at.join("diary.txt"));
    let listed = std::fs::read_dir(&at).map(|entries| {
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .collect::<Vec<_>>()
    });
    unmount(session, &at);
    drop(runtime);

    assert!(
        read.is_err(),
        "the refused app read the person's file: {:?}",
        read.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    );
    assert!(
        !listed.as_ref().is_ok_and(|names| !names.is_empty()),
        "the refused app was shown the folder: {listed:?}"
    );
}

/// A device's mount shows the workspace it serves at `.workspaces/<id>`, as the device lays
/// workspaces out, while the tree holds the workspace's files at its root: a file written at
/// `.workspaces/<id>/a.md` is the tree's `a.md`. The root and `.workspaces` are the device's,
/// read-only, and another workspace's folder is not there.
#[test]
fn the_tree_is_shown_at_its_workspace_folder() {
    use std::os::unix::fs::MetadataExt as _;
    const ID: &str = "207953f8-1cd4-47a9-9b7e-c0c49d69934d";
    require_fuse!();
    let tmp = tempfile::tempdir().unwrap();
    let at = tmp.path().join("mnt");
    std::fs::create_dir(&at).unwrap();
    let (fs, runtime) = mounted(tmp.path());
    let layout = layout::Layout::default();
    layout.serve(ID).unwrap();
    let namespace = Arc::clone(&fs.namespace);
    let session = mount(fs.with_layout(layout), &at);

    let names = |dir: &Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let trees = at.join(".workspaces");
    let folder = trees.join(ID);
    assert_eq!(names(&at), [".workspaces"]);
    assert_eq!(names(&trees), [ID]);
    assert!(folder.is_dir());
    assert_eq!(
        std::fs::metadata(trees.join("another"))
            .unwrap_err()
            .raw_os_error(),
        Some(ENOENT),
        "another workspace's folder is not there"
    );

    std::fs::write(folder.join("a.md"), b"# a").unwrap();
    std::fs::create_dir(folder.join("brief")).unwrap();
    assert_eq!(std::fs::read(folder.join("a.md")).unwrap(), b"# a");
    assert_eq!(names(&folder), ["a.md", "brief"]);
    let held = |path: &str| namespace.lock().unwrap().entry_at(path).is_some();
    assert!(held("a.md"), "the tree holds a.md at its root");
    assert!(held("brief"));
    assert!(!held(".workspaces"), "the tree holds no device folder");
    // `..` of the workspace's folder is `.workspaces`, and of that the mount's root.
    assert_eq!(
        std::fs::metadata(folder.join("..")).unwrap().ino(),
        std::fs::metadata(&trees).unwrap().ino()
    );
    assert_eq!(
        std::fs::metadata(trees.join("..")).unwrap().ino(),
        std::fs::metadata(&at).unwrap().ino()
    );
    // The device's folders are no one's to write.
    for refused in [
        std::fs::write(at.join("b.md"), b"b").unwrap_err(),
        std::fs::create_dir(trees.join("another")).unwrap_err(),
        std::fs::remove_dir(&folder).unwrap_err(),
        std::fs::rename(folder.join("a.md"), at.join("a.md")).unwrap_err(),
    ] {
        assert_eq!(refused.raw_os_error(), Some(EROFS), "{refused}");
    }

    unmount(session, &at);
    drop(runtime);
}
