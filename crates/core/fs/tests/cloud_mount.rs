//! Cloud accounts as mounted folders, end to end against an in-process
//! WebDAV/Nextcloud server (`cloud_source_dav::fake::FakeDav` on the shared
//! test responder).
//!
//! The volume tests drive the same inode operations the FUSE adapter calls;
//! the service tests run the account service over an explicit config root
//! (never the real user config); the last test mounts through the kernel
//! when FUSE is available.

#![cfg(target_os = "linux")]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cloud_source::{CloudSource, Credential, StaticCredential};
use cloud_source_dav::DavSource;
use cloud_source_dav::fake::{FakeDav, PASSWORD, USER};
use cloud_source_sftp::fake::{FakeSftp, PASSWORD as SFTP_PASSWORD, USER as SFTP_USER};
use cloud_source_sftp::{SftpConfig, SftpSource};
use tilo_fs::cloud::credential::{MountReply, ToMount, line};
use tilo_fs::cloud::service::dispatch;
use tilo_fs::cloud::volume::{DEFAULT_IDLE_POLL_MAX, ROOT_INO};
use tilo_fs::cloud::{CloudService, CloudVolume, InProcessLauncher, ServiceConfig, VolumeConfig};
use tilo_fs_client::cloud::{
    CloudClient, CloudMount, CloudRequest, CloudResponse, CloudSocket, FileReply, FileRequest,
    MountHealth,
};

fn credential() -> Credential {
    Credential::Basic {
        username: USER.into(),
        password: zeroize::Zeroizing::new(PASSWORD.into()),
    }
}

struct Mount {
    volume: Arc<CloudVolume>,
    health: Arc<Mutex<Vec<MountHealth>>>,
}

fn mount_volume(server: &FakeDav, dir: &Path) -> Mount {
    mount_polling(server, dir, Duration::from_secs(30), DEFAULT_IDLE_POLL_MAX)
}

fn mount_polling(
    server: &FakeDav,
    dir: &Path,
    poll_interval: Duration,
    idle_poll_max: Duration,
) -> Mount {
    let source = DavSource::new(server.config(), Arc::new(StaticCredential(credential()))).unwrap();
    let _ = source.probe();
    let health = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&health);
    let volume = CloudVolume::open(
        Arc::new(source) as Arc<dyn CloudSource>,
        VolumeConfig {
            dir: dir.to_path_buf(),
            cache_budget: 64 << 20,
            poll_interval,
            idle_poll_max,
        },
        Box::new(move |h| seen.lock().unwrap().push(h)),
    )
    .unwrap();
    Mount { volume, health }
}

fn names(volume: &CloudVolume, path: &str) -> Vec<String> {
    let ino = volume.resolve(path).unwrap();
    volume
        .readdir(ino)
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

fn read_all(volume: &CloudVolume, path: &str) -> Vec<u8> {
    let ino = volume.resolve(path).unwrap();
    let size = volume.getattr(ino).unwrap().size;
    volume
        .read_ino(ino, 0, u32::try_from(size).unwrap())
        .unwrap()
}

fn write_file(volume: &CloudVolume, path: &str, bytes: &[u8]) {
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    let parent_ino = volume.resolve(parent).unwrap();
    let fh = match volume.lookup(parent_ino, name) {
        Ok(attr) => volume.open_file(attr.ino, true, true, false).unwrap(),
        Err(_) => volume.create(parent_ino, name).unwrap().1,
    };
    volume.write(fh, 0, bytes).unwrap();
    volume.release(fh).unwrap();
}

fn oauth_volume(source: Arc<dyn CloudSource>, dir: &Path) -> Arc<CloudVolume> {
    CloudVolume::open(
        source,
        VolumeConfig {
            dir: dir.to_path_buf(),
            cache_budget: 64 << 20,
            poll_interval: Duration::from_secs(30),
            idle_poll_max: DEFAULT_IDLE_POLL_MAX,
        },
        Box::new(|_| {}),
    )
    .unwrap()
}

fn bearer(token: &str) -> Arc<StaticCredential> {
    Arc::new(StaticCredential(Credential::Bearer {
        token: zeroize::Zeroizing::new(token.to_owned()),
        expires: None,
    }))
}

#[test]
fn dropbox_mount_syncs_remote_edits_and_local_writes() {
    use cloud_source_dropbox::{
        DropboxSource,
        fake::{FakeDropbox, TOKEN},
    };
    let server = FakeDropbox::start();
    server.put("/document.txt", b"initial");
    let dir = tempfile::tempdir().unwrap();
    let source = DropboxSource::new(server.config(""), bearer(TOKEN)).unwrap();
    let volume = oauth_volume(Arc::new(source), dir.path());
    volume.sync_once().unwrap();
    assert_eq!(read_all(&volume, "document.txt"), b"initial");
    server.put("/document.txt", b"remote edit");
    volume.sync_once().unwrap();
    assert_eq!(read_all(&volume, "document.txt"), b"remote edit");
    write_file(&volume, "document.txt", b"local edit");
    volume.upload_pending().unwrap();
    assert_eq!(server.get("/document.txt").unwrap(), b"local edit");
    volume.sync_once().unwrap();
    assert_eq!(read_all(&volume, "document.txt"), b"local edit");
}

tilo_test_env::scenario! {
    fn oauth_drives_sync_both_ways_and_export_native_office_files;

    phase drive_mount_syncs_remote_edits_and_local_writes;
    {
        use cloud_source_gdrive::{
            GDrive,
            fake::{FakeDrive, SOURCE_TOKEN},
        };
        let server = FakeDrive::start();
        let id = server.put_file(&server.root_id(), "document.txt", b"initial");
        server.put_native(
            &server.root_id(),
            "Essay",
            "application/vnd.google-apps.document",
        );
        let dir = tempfile::tempdir().unwrap();
        let source = GDrive::new(server.config(), bearer(SOURCE_TOKEN)).unwrap();
        let volume = oauth_volume(Arc::new(source), dir.path());
        volume.sync_once().unwrap();
        assert_eq!(read_all(&volume, "document.txt"), b"initial");
        server.write_file(&id, b"remote edit");
        volume.sync_once().unwrap();
        assert_eq!(read_all(&volume, "document.txt"), b"remote edit");
        write_file(&volume, "document.txt", b"local edit");
        volume.upload_pending().unwrap();
        assert_eq!(server.bytes(&id).unwrap(), b"local edit");
        volume.sync_once().unwrap();
        assert_eq!(read_all(&volume, "document.txt"), b"local edit");
        assert_eq!(read_all(&volume, "Essay.docx"), OFFICE_DOCX);
        let attr = volume.lookup(ROOT_INO, "Essay.docx").unwrap();
        assert_eq!(attr.size, OFFICE_DOCX.len() as u64);
        assert_eq!(attr.perm, 0o444);
    }

    phase native_office_exports_are_read_only_but_can_be_renamed_and_deleted;
    {
        use cloud_source_gdrive::{
            GDrive,
            fake::{FakeDrive, SOURCE_TOKEN},
        };
        let server = FakeDrive::start();
        let dir = tempfile::tempdir().unwrap();
        let source = GDrive::new(server.config(), bearer(SOURCE_TOKEN)).unwrap();
        let volume = oauth_volume(Arc::new(source), dir.path());
        for (kind, extension, bytes) in [
            ("document", "docx", OFFICE_DOCX),
            ("spreadsheet", "xlsx", OFFICE_XLSX),
            ("presentation", "pptx", OFFICE_PPTX),
        ] {
            let id = server.put_native(
                &server.root_id(),
                "Native",
                &format!("application/vnd.google-apps.{kind}"),
            );
            volume.sync_once().unwrap();
            let name = format!("Native.{extension}");
            let attr = volume.lookup(ROOT_INO, &name).unwrap();
            assert_eq!(attr.size, bytes.len() as u64);
            assert_eq!(attr.perm, 0o444);
            assert!(bytes.starts_with(b"PK\x03\x04"));
            assert_eq!(read_all(&volume, &name), bytes);
            assert_eq!(volume.read_ino(attr.ino, 7, 19).unwrap(), bytes[7..26]);
            assert_eq!(volume.read_ino(attr.ino, attr.size, 19).unwrap(), b"");
            for (write, truncate) in [(true, false), (true, true), (false, true)] {
                assert_eq!(
                    volume.open_file(attr.ino, write, truncate, false),
                    Err(libc::EACCES)
                );
            }
            for size in [0, 1, attr.size + 1] {
                assert_eq!(volume.truncate(attr.ino, size), Err(libc::EACCES));
            }
            let fh = volume.open_file(attr.ino, false, false, false).unwrap();
            assert_eq!(volume.write(fh, 0, b"overwrite"), Err(libc::EBADF));
            volume.release(fh).unwrap();
            write_file(&volume, "safe-save.tmp", b"replacement");
            let pending = volume.pending();
            assert_eq!(
                volume.rename(ROOT_INO, "safe-save.tmp", ROOT_INO, &name),
                Err(libc::EACCES)
            );
            assert_eq!(volume.pending(), pending);
            assert_eq!(read_all(&volume, "safe-save.tmp"), b"replacement");
            assert_eq!(read_all(&volume, &name), bytes);
            volume.unlink(ROOT_INO, "safe-save.tmp").unwrap();
            let renamed = format!("Renamed.{extension}");
            volume.rename(ROOT_INO, &name, ROOT_INO, &renamed).unwrap();
            volume.upload_pending().unwrap();
            assert_eq!(volume.resolve(&renamed).unwrap(), attr.ino);
            assert_eq!(volume.resolve(&name), Err(libc::ENOENT));
            let provider = GDrive::new(server.config(), bearer(SOURCE_TOKEN)).unwrap();
            assert_eq!(
                provider.stat(&cloud_source::ItemId::new(&id)).unwrap().name,
                "Renamed"
            );
            volume.unlink(ROOT_INO, &renamed).unwrap();
            volume.upload_pending().unwrap();
            assert_eq!(server.is_trashed(&id), Some(true));
        }
    }
}

const OFFICE_DOCX: &[u8] = {
    mod fixture {
        include!("../../../integrations/cloud-source-gdrive/tests/fixtures/docx.rs");
    }
    fixture::BYTES
};
const OFFICE_XLSX: &[u8] = {
    mod fixture {
        include!("../../../integrations/cloud-source-gdrive/tests/fixtures/xlsx.rs");
    }
    fixture::BYTES
};
const OFFICE_PPTX: &[u8] = {
    mod fixture {
        include!("../../../integrations/cloud-source-gdrive/tests/fixtures/pptx.rs");
    }
    fixture::BYTES
};

#[path = "cloud_mount/native.rs"]
mod cloud_volume_native;

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| u8::try_from(i % 251).unwrap()).collect()
}

tilo_test_env::scenario! {
    fn a_webdav_volume_mirrors_reads_and_writes_through_its_cache;

    phase listing_mirrors_the_server_tree;
    {
        let server = FakeDav::nextcloud();
        server.put("Notes/plan.md", b"# plan");
        server.put("Photos/2024/beach.jpg", b"jpeg");
        server.put("readme.txt", b"hello");
        let dir = tempfile::tempdir().unwrap();
        let mount = mount_volume(&server, dir.path());
        mount.volume.sync_once().unwrap();
        assert_eq!(names(&mount.volume, ""), ["Notes", "Photos", "readme.txt"]);
        assert_eq!(names(&mount.volume, "Photos/2024"), ["beach.jpg"]);
        let attr = mount
            .volume
            .getattr(mount.volume.resolve("readme.txt").unwrap())
            .unwrap();
        assert_eq!(attr.size, 5);
        assert_eq!(
            mount.health.lock().unwrap().last(),
            Some(&MountHealth::Healthy)
        );

        server.put("Notes/todo.md", b"- ship");
        server.remove("readme.txt");
        let _ = server.requests();
        mount.volume.sync_once().unwrap();
        assert_eq!(names(&mount.volume, ""), ["Notes", "Photos"]);
        assert_eq!(names(&mount.volume, "Notes"), ["plan.md", "todo.md"]);
        let walked: Vec<String> = server
            .requests()
            .into_iter()
            .filter(|r| r.method == "PROPFIND")
            .map(|r| r.target)
            .collect();
        assert!(
            !walked.iter().any(|t| t.contains("/Photos/")),
            "the unchanged Photos subtree was walked again: {walked:?}"
        );
    }

    phase cold_and_ranged_reads_hydrate_only_what_is_read;
    {
        let server = FakeDav::generic();
        let big = pattern(8 << 20);
        server.put("video.bin", &big);
        server.put("small.txt", b"tiny");
        let dir = tempfile::tempdir().unwrap();
        let mount = mount_volume(&server, dir.path());
        mount.volume.sync_once().unwrap();
        assert_eq!(
            server.stats().bytes_served,
            0,
            "listing never reads content"
        );

        assert_eq!(read_all(&mount.volume, "small.txt"), b"tiny");

        let ino = mount.volume.resolve("video.bin").unwrap();
        let offset = 5 << 20;
        let chunk = mount.volume.read_ino(ino, offset, 4096).unwrap();
        assert_eq!(chunk, &big[5 << 20..(5 << 20) + 4096]);
        let stats = server.stats();
        assert!(stats.ranged_gets >= 1);
        assert!(
            stats.bytes_served <= (1 << 20) + 4,
            "a 4 KiB read fetched {} bytes",
            stats.bytes_served
        );

        let fetched_before = server.stats().bytes_served;
        assert_eq!(
            mount.volume.read_ino(ino, offset + 100, 100).unwrap(),
            &big[(5 << 20) + 100..(5 << 20) + 200]
        );
        assert_eq!(server.stats().bytes_served, fetched_before);

        let fh = mount.volume.open_file(ino, false, false, false).unwrap();
        let mut got = Vec::new();
        while got.len() < big.len() {
            let part = mount.volume.read(fh, got.len() as u64, 128 * 1024).unwrap();
            assert!(!part.is_empty());
            got.extend_from_slice(&part);
        }
        mount.volume.release(fh).unwrap();
        assert_eq!(got, big);
    }

    phase local_writes_upload_with_revision_preconditions;
    {
        let server = FakeDav::nextcloud();
        server.put("doc.txt", b"version one");
        let dir = tempfile::tempdir().unwrap();
        let mount = mount_volume(&server, dir.path());
        mount.volume.sync_once().unwrap();
        let _ = server.requests();

        write_file(&mount.volume, "doc.txt", b"version two, edited here");
        assert_eq!(mount.volume.pending(), 1);
        assert_eq!(
            read_all(&mount.volume, "doc.txt"),
            b"version two, edited here",
            "reads see local writes before they upload"
        );
        mount.volume.upload_pending().unwrap();
        assert_eq!(mount.volume.pending(), 0);
        assert_eq!(server.get("doc.txt").unwrap(), b"version two, edited here");
        let put = server
            .requests()
            .into_iter()
            .find(|r| r.method == "PUT")
            .expect("an upload");
        assert!(put.header("if-match").is_some(), "uploads are conditional");

        let root = ROOT_INO;
        mount.volume.mkdir(root, "Reports").unwrap();
        write_file(&mount.volume, "Reports/q3.txt", b"numbers");
        let big = pattern(200 * 1024);
        write_file(&mount.volume, "Reports/big.bin", &big);
        let reports = mount.volume.resolve("Reports").unwrap();
        mount
            .volume
            .rename(reports, "q3.txt", reports, "q3-final.txt")
            .unwrap();
        mount.volume.unlink(root, "doc.txt").unwrap();
        mount.volume.upload_pending().unwrap();
        assert_eq!(server.get("Reports/q3-final.txt").unwrap(), b"numbers");
        assert_eq!(
            server.get("Reports/big.bin").unwrap(),
            big,
            "chunked upload"
        );
        assert!(server.get("doc.txt").is_none());
        assert!(server.get("Reports/q3.txt").is_none());

        mount.volume.sync_once().unwrap();
        assert_eq!(names(&mount.volume, "Reports"), ["big.bin", "q3-final.txt"]);
        assert_eq!(read_all(&mount.volume, "Reports/big.bin"), big);
    }

    phase an_editor_save_by_rename_replaces_the_file_in_place;
    {
        let server = FakeDav::generic();
        server.put("essay.md", b"draft");
        let dir = tempfile::tempdir().unwrap();
        let mount = mount_volume(&server, dir.path());
        mount.volume.sync_once().unwrap();
        write_file(&mount.volume, ".essay.md.swp", b"final text");
        mount
            .volume
            .rename(ROOT_INO, ".essay.md.swp", ROOT_INO, "essay.md")
            .unwrap();
        mount.volume.upload_pending().unwrap();
        assert_eq!(server.get("essay.md").unwrap(), b"final text");
        assert_eq!(
            server.paths(),
            ["essay.md"],
            "no temp file or conflict copy"
        );
    }

    phase offline_reads_come_from_cache_and_writes_queue_across_restarts;
    {
        let server = FakeDav::nextcloud();
        server.put("cached.txt", b"read before going offline");
        server.put("cold.txt", b"never read");
        let dir = tempfile::tempdir().unwrap();
        {
            let mount = mount_volume(&server, dir.path());
            mount.volume.sync_once().unwrap();
            assert_eq!(
                read_all(&mount.volume, "cached.txt"),
                b"read before going offline"
            );
            mount.volume.shutdown();
        }

        server.set_offline(true);
        let mount = mount_volume(&server, dir.path());
        assert!(mount.volume.sync_once().is_err());
        assert_eq!(
            mount.health.lock().unwrap().last(),
            Some(&MountHealth::Offline)
        );
        assert_eq!(names(&mount.volume, ""), ["cached.txt", "cold.txt"]);
        assert_eq!(
            read_all(&mount.volume, "cached.txt"),
            b"read before going offline"
        );
        let cold = mount.volume.resolve("cold.txt").unwrap();
        assert_eq!(mount.volume.read_ino(cold, 0, 10), Err(libc::EIO));

        write_file(&mount.volume, "offline-note.txt", b"written offline");
        assert!(mount.volume.upload_pending().is_err());
        assert_eq!(mount.volume.pending(), 1);
        mount.volume.shutdown();
        drop(mount);

        server.set_offline(false);
        let mount = mount_volume(&server, dir.path());
        assert_eq!(mount.volume.pending(), 1);
        assert_eq!(
            read_all(&mount.volume, "offline-note.txt"),
            b"written offline"
        );
        mount.volume.upload_pending().unwrap();
        assert_eq!(server.get("offline-note.txt").unwrap(), b"written offline");
    }
}

#[test]
fn a_remote_edit_during_a_local_edit_keeps_both_versions() {
    let server = FakeDav::nextcloud();
    server.put("Shared/budget.csv", b"a,b\n1,2\n");
    let dir = tempfile::tempdir().unwrap();
    let mount = mount_volume(&server, dir.path());
    mount.volume.sync_once().unwrap();

    write_file(&mount.volume, "Shared/budget.csv", b"a,b\n1,3\n");
    server.put("Shared/budget.csv", b"a,b\n9,9\n");
    mount.volume.upload_pending().unwrap();

    let paths = server.paths();
    let copy = paths
        .iter()
        .find(|p| p.starts_with("Shared/budget.csv.sync-conflict-"))
        .unwrap_or_else(|| panic!("no conflict copy in {paths:?}"));
    assert_eq!(server.get("Shared/budget.csv").unwrap(), b"a,b\n9,9\n");
    assert_eq!(server.get(copy).unwrap(), b"a,b\n1,3\n");
    let suffix = copy.rsplit('-').next().unwrap();
    assert_eq!(suffix.len(), 32, "the storage daemon's conflict-copy name");

    mount.volume.sync_once().unwrap();
    let listed = names(&mount.volume, "Shared");
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert_eq!(read_all(&mount.volume, "Shared/budget.csv"), b"a,b\n9,9\n");
}

/// A reader and an appending writer opened while a conflict copy is made see the whole local file,
/// not a version whose bytes are nowhere yet; the writer keeps appending to the copy afterwards.
#[test]
fn a_read_and_an_append_during_a_conflict_copy_see_complete_bytes() {
    let server = FakeDav::nextcloud();
    server.put("Shared/budget.csv", b"a,b\n1,2\n");
    let dir = tempfile::tempdir().unwrap();
    let source = DuringUpload::new(&server);
    let volume = oauth_volume(Arc::clone(&source) as Arc<dyn CloudSource>, dir.path());
    volume.sync_once().unwrap();

    let local = b"a,b\n1,3\n";
    let while_open = b"a,b\n1,4\n";
    let after = b"a,b\n1,5\n";
    write_file(&volume, "Shared/budget.csv", local);
    server.put("Shared/budget.csv", b"a,b\n9,9\n");

    let mounted = Arc::downgrade(&volume);
    let open = Arc::new(Mutex::new(Vec::new()));
    let fhs = Arc::clone(&open);
    source.once_for(
        |target| {
            matches!(target, cloud_source::UploadTarget::Create { name, .. }
                if name.contains(".sync-conflict-"))
        },
        move || {
            let volume = mounted.upgrade().unwrap();
            let ino = volume.resolve("Shared/budget.csv").unwrap();
            let reader = volume.open_file(ino, false, false, false).unwrap();
            let writer = volume.open_file(ino, true, false, true).unwrap();
            assert_eq!(volume.read(reader, 0, 64).unwrap(), local);
            assert_eq!(
                volume.write(writer, 0, while_open).unwrap(),
                while_open.len()
            );
            fhs.lock().unwrap().extend([reader, writer]);
        },
    );
    assert_eq!(volume.upload_pending().unwrap(), 1);

    assert_eq!(read_all(&volume, "Shared/budget.csv"), b"a,b\n9,9\n");
    let [reader, writer] = open.lock().unwrap()[..] else {
        panic!("the hook opened both descriptors");
    };
    let mut expected = local.to_vec();
    expected.extend_from_slice(while_open);
    assert_eq!(volume.read(reader, 0, 64).unwrap(), expected);
    assert_eq!(volume.write(writer, 0, after).unwrap(), after.len());
    expected.extend_from_slice(after);
    assert_eq!(volume.read(reader, 0, 64).unwrap(), expected);

    volume.release(writer).unwrap();
    assert_eq!(volume.upload_pending().unwrap(), 1);
    assert_eq!(volume.pending(), 0);
    volume.release(reader).unwrap();

    let paths = server.paths();
    let copy = paths
        .iter()
        .find(|p| p.starts_with("Shared/budget.csv.sync-conflict-"))
        .unwrap_or_else(|| panic!("no conflict copy in {paths:?}"));
    assert_eq!(server.get(copy).unwrap(), expected);
    let name = copy.rsplit('/').next().unwrap();
    assert_eq!(read_all(&volume, &format!("Shared/{name}")), expected);
}

/// `>>` on the account folder: an `O_APPEND` descriptor writes at the end of
/// the file, whatever offset the kernel sends from its cached size, and the
/// other write modes keep their meaning.
#[test]
fn an_append_write_lands_at_the_end_and_truncation_still_empties() {
    let server = FakeDav::nextcloud();
    let original =
        b"Payment is due 30 days after the invoice.\n\nLate fees ...\n\n- Signed by both parties\n";
    server.put("invoice.txt", original);
    let dir = tempfile::tempdir().unwrap();
    let mount = mount_volume(&server, dir.path());
    mount.volume.sync_once().unwrap();

    let ino = mount.volume.resolve("invoice.txt").unwrap();
    let fh = mount.volume.open_file(ino, true, false, true).unwrap();
    let notice = b"\n- Notice period is 60 days\n";
    // The kernel believes the file still has the length it cached; after a
    // remote edit that can be 0, and appending must not overwrite the start.
    assert_eq!(mount.volume.write(fh, 0, notice).unwrap(), notice.len());
    mount.volume.release(fh).unwrap();

    let mut appended = original.to_vec();
    appended.extend_from_slice(notice);
    assert_eq!(read_all(&mount.volume, "invoice.txt"), appended);
    mount.volume.upload_pending().unwrap();
    assert_eq!(server.get("invoice.txt").unwrap(), appended);

    // A plain descriptor writes at the offset it was given.
    write_file(&mount.volume, "plain.txt", b"abcdef");
    let plain = mount.volume.resolve("plain.txt").unwrap();
    let fh = mount.volume.open_file(plain, true, false, false).unwrap();
    mount.volume.write(fh, 5, b"Z").unwrap();
    mount.volume.release(fh).unwrap();
    assert_eq!(read_all(&mount.volume, "plain.txt"), b"abcdeZ");

    // O_TRUNC still empties the file before anything is written.
    let fh = mount.volume.open_file(plain, true, true, false).unwrap();
    mount.volume.release(fh).unwrap();
    assert_eq!(read_all(&mount.volume, "plain.txt"), b"");
}

fn tree_json(dir: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(dir.join("tree.json"))
        .ok()
        .map(|m| m.ino())
}

#[test]
fn idle_sync_does_not_rewrite_tree_json() {
    for server in [FakeDav::generic(), FakeDav::generic_with_sync_collection()] {
        server.put("Notes/plan.md", b"# plan");
        server.put("readme.txt", b"hello");
        let dir = tempfile::tempdir().unwrap();
        let mount = mount_volume(&server, dir.path());
        mount.volume.sync_once().unwrap();
        let written = tree_json(dir.path()).expect("the first sync writes tree.json");

        mount.volume.sync_once().unwrap();
        mount.volume.sync_once().unwrap();
        assert_eq!(
            tree_json(dir.path()),
            Some(written),
            "a pass that changed nothing rewrote tree.json"
        );

        server.put("Notes/todo.md", b"- ship");
        mount.volume.sync_once().unwrap();
        assert_ne!(
            tree_json(dir.path()),
            Some(written),
            "a remote change was not persisted"
        );
        let saved = std::fs::read_to_string(dir.path().join("tree.json")).unwrap();
        assert!(saved.contains("todo.md"), "{saved}");

        mount.volume.shutdown();
        drop(mount);
        server.set_offline(true);
        let mount = mount_volume(&server, dir.path());
        assert_eq!(names(&mount.volume, "Notes"), ["plan.md", "todo.md"]);
    }
}

tilo_test_env::scenario! {
    fn sync_passes_pause_resume_and_keep_uploads_in_order;

    phase failed_sync_does_not_rewrite_tree_json;
    {
        let server = FakeDav::generic();
        server.put("readme.txt", b"hello");
        let dir = tempfile::tempdir().unwrap();
        let mount = mount_volume(&server, dir.path());

        server.set_offline(true);
        assert!(mount.volume.sync_once().is_err());
        assert_eq!(
            tree_json(dir.path()),
            None,
            "a failed first sync wrote tree.json"
        );

        server.set_offline(false);
        mount.volume.sync_once().unwrap();
        let written = tree_json(dir.path()).unwrap();
        server.set_offline(true);
        assert!(mount.volume.sync_once().is_err());
        assert_eq!(
            mount.health.lock().unwrap().last(),
            Some(&MountHealth::Offline)
        );
        assert_eq!(tree_json(dir.path()), Some(written));
    }

    phase sync_now_cuts_backoff_and_syncs_immediately;
    {
        let server = FakeDav::generic();
        server.put("readme.txt", b"hello");
        let dir = tempfile::tempdir().unwrap();
        let mount = mount_polling(
            &server,
            dir.path(),
            Duration::from_secs(300),
            DEFAULT_IDLE_POLL_MAX,
        );
        server.set_offline(true);
        let workers = mount.volume.spawn_workers();
        wait_until("the first failed pass", || {
            mount.health.lock().unwrap().contains(&MountHealth::Offline)
        });
        let _ = server.requests();
        dispatch(&mount.volume, ToMount::SyncNow, &no_reply());
        wait_until("the second failed pass", || !server.requests().is_empty());

        server.set_offline(false);
        dispatch(&mount.volume, ToMount::SyncNow, &no_reply());
        wait_until("sync now to cut the back-off short", || {
            mount.health.lock().unwrap().last() == Some(&MountHealth::Healthy)
        });
        assert_eq!(names(&mount.volume, ""), ["readme.txt"]);

        mount.volume.shutdown();
        for worker in workers {
            worker.join().unwrap();
        }
    }

    phase pause_stops_uploads_until_resume;
    {
        let server = FakeDav::generic();
        server.put("readme.txt", b"hello");
        let dir = tempfile::tempdir().unwrap();
        let mount = mount_volume(&server, dir.path());
        mount.volume.sync_once().unwrap();
        let workers = mount.volume.spawn_workers();

        dispatch(&mount.volume, ToMount::Pause, &no_reply());
        assert!(mount.volume.is_paused());
        write_file(&mount.volume, "new.txt", b"written while paused");
        assert_eq!(mount.volume.upload_pending_unless_paused().unwrap(), 0);
        assert_eq!(server.get("new.txt"), None, "a paused mount uploaded");
        assert_eq!(mount.volume.pending(), 1, "the edit is queued, not lost");
        assert_eq!(read_all(&mount.volume, "readme.txt"), b"hello");

        dispatch(&mount.volume, ToMount::Resume, &no_reply());
        assert!(!mount.volume.is_paused());
        wait_until("the queued upload", || server.get("new.txt").is_some());
        assert_eq!(server.get("new.txt").unwrap(), b"written while paused");

        mount.volume.shutdown();
        for worker in workers {
            worker.join().unwrap();
        }
    }

    phase a_pause_during_a_new_files_upload_leaves_the_volume_synced;
    {
        let server = FakeDav::nextcloud();
        let dir = tempfile::tempdir().unwrap();
        let source = DuringUpload::new(&server);
        let volume = oauth_volume(Arc::clone(&source) as Arc<dyn CloudSource>, dir.path());
        volume.sync_once().unwrap();

        write_file(&volume, "new.txt", b"written by a POSIX tool");
        let paused = Arc::downgrade(&volume);
        source.once(move || paused.upgrade().unwrap().pause());
        assert_eq!(volume.upload_pending_unless_paused().unwrap(), 1);
        assert_eq!(server.get("new.txt").unwrap(), b"written by a POSIX tool");
        assert_eq!(volume.pending(), 0, "the sent change is still queued");
    }

    phase a_write_closed_during_an_upload_is_sent_after_it;
    {
        let server = FakeDav::nextcloud();
        server.put("doc.txt", b"version one");
        let dir = tempfile::tempdir().unwrap();
        let source = DuringUpload::new(&server);
        let volume = oauth_volume(Arc::clone(&source) as Arc<dyn CloudSource>, dir.path());
        volume.sync_once().unwrap();

        write_file(&volume, "doc.txt", b"version two");
        let editor = Arc::downgrade(&volume);
        source.once(move || write_file(&editor.upgrade().unwrap(), "doc.txt", b"version three"));
        assert_eq!(volume.upload_pending().unwrap(), 2);
        assert_eq!(server.get("doc.txt").unwrap(), b"version three");
        assert_eq!(volume.pending(), 0);
    }
}

#[test]
fn idle_polls_back_off_and_reset_on_activity() {
    const POLL: Duration = Duration::from_millis(10);
    let server = FakeDav::generic();
    server.put("readme.txt", b"hello");
    let dir = tempfile::tempdir().unwrap();
    let mount = mount_polling(&server, dir.path(), POLL, Duration::from_secs(60));
    mount.volume.sync_once().unwrap();
    let before = server.stats().propfinds;
    mount.volume.sync_once().unwrap();
    let per_pass = server.stats().propfinds.saturating_sub(before);
    assert!(per_pass > 0);
    let base = server.stats().propfinds;
    let passes = || {
        server
            .stats()
            .propfinds
            .saturating_sub(base)
            .checked_div(per_pass)
            .unwrap()
    };
    let wait_for_passes = |count: usize| {
        let waiting = std::time::Instant::now();
        while passes() < count {
            assert!(
                waiting.elapsed() < tilo_test_env::hang_bound(),
                "only {} sync passes ran",
                passes()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    };

    let started = std::time::Instant::now();
    let workers = mount.volume.spawn_workers();
    wait_for_passes(7);
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(1100),
        "seven idle passes ran in {elapsed:?}: the poll did not back off"
    );

    let cut = mount.volume.idle_waits_cut();
    mount.volume.readdir(ROOT_INO).unwrap();
    wait_for_passes(8);
    assert!(
        mount.volume.idle_waits_cut() > cut,
        "local activity did not cut the idle wait short"
    );

    mount.volume.shutdown();
    for worker in workers {
        worker.join().unwrap();
    }
}

/// The stand-in daemon telling the accounts `root` keeps: one per root, for as long as the
/// tests run. It answers the app's own dispatch as the daemon of this computer does: the
/// workspaces, their cloud accounts, one account's sign-in whenever a mount asks, and the
/// reports a mount makes.
fn session(root: &Path) -> Arc<TestAsk> {
    static SESSIONS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Arc<TestAsk>>>,
    > = std::sync::OnceLock::new();
    let mut sessions = SESSIONS
        .get_or_init(std::sync::Mutex::default)
        .lock()
        .unwrap();
    Arc::clone(
        sessions
            .entry(root.to_path_buf())
            .or_insert_with(|| Arc::new(TestAsk::default())),
    )
}

/// The daemon's answers, as the tests change them.
#[derive(Default)]
struct TestAsk {
    state: std::sync::Mutex<TestState>,
}

#[derive(Default)]
struct TestState {
    accounts: Vec<accounts::Account>,
    secrets: std::collections::HashMap<String, String>,
    reports: Vec<(String, accounts::SyncHealth)>,
}

impl TestAsk {
    fn keep(&self, id: &str, password: &str) {
        self.state
            .lock()
            .unwrap()
            .secrets
            .insert(id.to_owned(), password.to_owned());
    }

    fn keep_account(&self, account: accounts::Account) {
        let mut state = self.state.lock().unwrap();
        state.accounts.retain(|held| held.id != account.id);
        state.accounts.push(account);
    }

    fn remove_account(&self, id: &str) {
        self.state
            .lock()
            .unwrap()
            .accounts
            .retain(|account| account.id.as_str() != id);
    }

    fn reported(&self) -> Vec<(String, accounts::SyncHealth)> {
        self.state.lock().unwrap().reports.clone()
    }
}

impl tilo_fs::cloud::Ask for TestAsk {
    fn invoke(
        &self,
        _: Option<&str>,
        target: tilo_actions::remote::RemoteActionTarget,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Value, tilo_fs::cloud::Asked> {
        use tilo_fs::cloud::Asked;
        let mut state = self.state.lock().unwrap();
        match (target.provider.as_str(), target.address.action.as_str()) {
            // The daemon lists a workspace it keeps here: only those it can enter are asked
            // for their accounts.
            ("tilo.account", "list") => Ok(serde_json::json!({
                "workspaces": [{"id": "workspace-1", "name": "Work", "kept_here": true}]
            })),
            ("tilo.accounts", "cloud-accounts") => Ok(serde_json::json!({
                "accounts": state
                    .accounts
                    .iter()
                    .filter(|account| tilo_fs::cloud::providers::is_file_account(account))
                    .filter_map(|account| {
                        Some(serde_json::json!({
                            "account": serde_json::to_value(account).ok()?,
                            "signedIn": false
                        }))
                    })
                    .collect::<Vec<_>>()
            })),
            ("tilo.accounts", "cloud-credential") => {
                let id = arguments
                    .get("account")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| Asked::Refused("an account is named".into()))?;
                let account = state
                    .accounts
                    .iter()
                    .find(|account| account.id.as_str() == id)
                    .ok_or_else(|| Asked::Refused("That account is not kept here".into()))?;
                let username = account
                    .config
                    .get("username")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let secret = state.secrets.get(id).cloned().unwrap_or_default();
                Ok(serde_json::json!({
                    "kind": "basic",
                    "username": username,
                    "secret": secret
                }))
            }
            ("tilo.accounts", "report-sync") => {
                let id = arguments
                    .get("account")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let health = arguments
                    .get("health")
                    .and_then(serde_json::Value::as_str)
                    .and_then(accounts::SyncHealth::from_word)
                    .unwrap_or_default();
                state.reports.push((id.to_owned(), health));
                drop(state);
                Ok(serde_json::Value::Null)
            }
            (_, action) => Err(Asked::Refused(format!("no such action: {action}"))),
        }
    }
}

/// Keep `password` in the vault entry account `id` signs in with.
fn publish(root: &Path, id: &str, password: &str) {
    session(root).keep(id, password);
}

fn service_config(root: &Path, home: &Path) -> ServiceConfig {
    ServiceConfig {
        mounts_root: home.join("Remote"),
        state_root: home.join("state"),
        accounts: Arc::new(tilo_fs::cloud::SessionAccounts::over(session(root))),
        control_socket: None,
        file_socket: None,
    }
}

fn account_store(root: &Path, url: &str, enabled: bool) {
    account_of_type(
        root,
        "webdav",
        serde_json::json!({"server_url": url, "username": USER}),
        enabled,
    );
}

fn account_of_type(root: &Path, type_id: &str, config: serde_json::Value, enabled: bool) {
    let mut account = accounts::Account::new("files-1", type_id);
    account.display_name = "Work files".into();
    account.enabled = enabled;
    account.config = config;
    session(root).keep_account(account);
}

struct Served {
    service: CloudService,
    launcher: InProcessLauncher,
    volume: Arc<CloudVolume>,
    config_root: tempfile::TempDir,
    home: tempfile::TempDir,
}

fn serve(server: &FakeDav) -> Served {
    let config_root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let root = config_root.path();
    let type_id = if server.is_nextcloud() {
        "nextcloud"
    } else {
        "webdav"
    };
    account_of_type(root, type_id, server.account_config(), true);
    publish(root, "files-1", PASSWORD);
    let launcher = InProcessLauncher::default();
    let mut service = CloudService::new(
        service_config(root, home.path()),
        Box::new(launcher.clone()),
    );
    service.reconcile();
    let volume = launcher.volume("files-1").expect("a running volume");
    volume.sync_once().unwrap();
    Served {
        service,
        launcher,
        volume,
        config_root,
        home,
    }
}

fn no_reply() -> Arc<dyn Fn(MountReply) + Send + Sync> {
    Arc::new(|_| {})
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let started = std::time::Instant::now();
    while !done() {
        assert!(
            started.elapsed() < tilo_test_env::hang_bound(),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

type UploadHook = (
    fn(&cloud_source::UploadTarget) -> bool,
    Box<dyn FnOnce() + Send>,
);

struct DuringUpload {
    dav: DavSource,
    hook: Mutex<Option<UploadHook>>,
}

impl DuringUpload {
    fn new(server: &FakeDav) -> Arc<Self> {
        Arc::new(Self {
            dav: DavSource::new(server.config(), Arc::new(StaticCredential(credential()))).unwrap(),
            hook: Mutex::new(None),
        })
    }

    fn once(&self, hook: impl FnOnce() + Send + 'static) {
        self.once_for(|_| true, hook);
    }

    fn once_for(
        &self,
        wanted: fn(&cloud_source::UploadTarget) -> bool,
        hook: impl FnOnce() + Send + 'static,
    ) {
        *self.hook.lock().unwrap() = Some((wanted, Box::new(hook)));
    }
}

impl CloudSource for DuringUpload {
    fn capabilities(&self) -> cloud_source::Capabilities {
        self.dav.capabilities()
    }
    fn root(&self) -> cloud_source::ItemId {
        self.dav.root()
    }
    fn stat(&self, id: &cloud_source::ItemId) -> cloud_source::Result<cloud_source::Item> {
        self.dav.stat(id)
    }
    fn list(&self, folder: &cloud_source::ItemId) -> cloud_source::Result<Vec<cloud_source::Item>> {
        self.dav.list(folder)
    }
    fn changes(
        &self,
        cursor: Option<&cloud_source::Cursor>,
    ) -> cloud_source::Result<cloud_source::ChangePage> {
        self.dav.changes(cursor)
    }
    fn read(
        &self,
        id: &cloud_source::ItemId,
        range: Option<std::ops::Range<u64>>,
        expect: Option<&cloud_source::Revision>,
    ) -> cloud_source::Result<cloud_source::Download> {
        self.dav.read(id, range, expect)
    }
    fn begin_upload(
        &self,
        target: cloud_source::UploadTarget,
        size: u64,
    ) -> cloud_source::Result<Box<dyn cloud_source::UploadSession>> {
        let next = {
            let mut armed = self.hook.lock().unwrap();
            match armed.as_ref() {
                Some((wanted, _)) if wanted(&target) => armed.take(),
                _ => None,
            }
        };
        if let Some((_, hook)) = next {
            hook();
        }
        self.dav.begin_upload(target, size)
    }
    fn create_folder(
        &self,
        parent: &cloud_source::ItemId,
        name: &str,
    ) -> cloud_source::Result<cloud_source::Item> {
        self.dav.create_folder(parent, name)
    }
    fn move_item(
        &self,
        id: &cloud_source::ItemId,
        new_parent: &cloud_source::ItemId,
        new_name: &str,
        expect: Option<&cloud_source::Revision>,
    ) -> cloud_source::Result<cloud_source::Item> {
        self.dav.move_item(id, new_parent, new_name, expect)
    }
    fn delete(
        &self,
        id: &cloud_source::ItemId,
        expect: Option<&cloud_source::Revision>,
    ) -> cloud_source::Result<()> {
        self.dav.delete(id, expect)
    }
}

tilo_test_env::scenario! {
    fn the_cloud_service_answers_requests_for_its_mounts;

    phase revision_request_resolves_path_and_returns_provider_revisions;
    {
        let server = FakeDav::nextcloud();
        server.put("Notes/plan.md", b"first draft");
        server.put("Notes/plan.md", b"second draft");
        let mut account = serve(&server);

        let CloudResponse::Mounts(mounts) = account
            .service
            .request(CloudRequest::List, tilo_test_env::hang_bound())
        else {
            panic!("a mount list");
        };
        assert_eq!(mounts.len(), 1);
        assert_eq!(mounts[0].account, "files-1");
        assert_eq!(
            mounts[0].mount_point,
            account.home.path().join("Remote/Work files")
        );
        assert!(mounts[0].capabilities.revisions);
        assert!(!mounts[0].capabilities.share_links);
        assert!(!mounts[0].paused);

        let response = account.service.request(
            CloudRequest::File {
                account: "files-1".into(),
                request: FileRequest::Revisions {
                    path: "Notes/plan.md".into(),
                },
            },
            tilo_test_env::hang_bound(),
        );
        let CloudResponse::File(FileReply::Revisions(revisions)) = response else {
            panic!("revisions, not {response:?}");
        };
        assert_eq!(revisions.len(), 1, "{revisions:?}");

        let restored = account.service.request(
            CloudRequest::File {
                account: "files-1".into(),
                request: FileRequest::RestoreRevision {
                    path: "Notes/plan.md".into(),
                    revision: revisions[0].revision.clone(),
                },
            },
            tilo_test_env::hang_bound(),
        );
        assert_eq!(restored, CloudResponse::File(FileReply::Restored));
        assert_eq!(server.get("Notes/plan.md").unwrap(), b"first draft");
        assert_eq!(read_all(&account.volume, "Notes/plan.md"), b"first draft");

        let link = account.service.request(
            CloudRequest::File {
                account: "files-1".into(),
                request: FileRequest::ShareLink {
                    path: "Notes/plan.md".into(),
                },
            },
            tilo_test_env::hang_bound(),
        );
        assert!(
            matches!(&link, CloudResponse::Error(error) if error.contains("not supported")),
            "{link:?}"
        );
        let missing = account.service.request(
            CloudRequest::File {
                account: "files-1".into(),
                request: FileRequest::Revisions {
                    path: "Notes/absent.md".into(),
                },
            },
            tilo_test_env::hang_bound(),
        );
        assert!(matches!(missing, CloudResponse::Error(_)), "{missing:?}");
        account.service.shutdown();
    }

    phase restore_revision_request_is_refused_when_capability_absent;
    {
        let server = FakeDav::generic();
        server.put("readme.txt", b"hello");
        let mut account = serve(&server);
        let _ = server.requests();
        for request in [
            FileRequest::Revisions {
                path: "readme.txt".into(),
            },
            FileRequest::RestoreRevision {
                path: "readme.txt".into(),
                revision: "1".into(),
            },
        ] {
            let response = account.service.request(
                CloudRequest::File {
                    account: "files-1".into(),
                    request,
                },
                tilo_test_env::hang_bound(),
            );
            assert!(
                matches!(&response, CloudResponse::Error(error) if error.contains("not supported")),
                "{response:?}"
            );
        }
        assert!(
            server.requests().is_empty(),
            "a refused request reached the server"
        );
        assert_eq!(server.get("readme.txt").unwrap(), b"hello");
        let CloudResponse::Mounts(mounts) = account
            .service
            .request(CloudRequest::List, tilo_test_env::hang_bound())
        else {
            panic!("a mount list");
        };
        assert!(!mounts[0].capabilities.revisions);
        account.service.shutdown();
    }

    phase pause_is_remembered_and_sync_now_reaches_the_mount;
    {
        let server = FakeDav::generic();
        server.put("readme.txt", b"hello");
        let mut account = serve(&server);
        let paused = account.service.request(
            CloudRequest::Pause {
                account: "files-1".into(),
            },
            tilo_test_env::hang_bound(),
        );
        assert_eq!(paused, CloudResponse::Done);
        assert!(account.volume.is_paused());
        let unknown = account.service.request(
            CloudRequest::SyncNow {
                account: "nobody".into(),
            },
            tilo_test_env::hang_bound(),
        );
        assert!(matches!(unknown, CloudResponse::Error(_)));

        account.service.shutdown();
        let mut service = CloudService::new(
            service_config(account.config_root.path(), account.home.path()),
            Box::new(account.launcher.clone()),
        );
        service.reconcile();
        let volume = account.launcher.volume("files-1").unwrap();
        assert!(volume.is_paused());
        let CloudResponse::Mounts(mounts) =
            service.request(CloudRequest::List, tilo_test_env::hang_bound())
        else {
            panic!("a mount list");
        };
        assert!(mounts[0].paused);

        let resumed = service.request(
            CloudRequest::Resume {
                account: "files-1".into(),
            },
            tilo_test_env::hang_bound(),
        );
        assert_eq!(resumed, CloudResponse::Done);
        assert!(!volume.is_paused());
        assert_eq!(
            service.request(
                CloudRequest::SyncNow {
                    account: "files-1".into(),
                },
                tilo_test_env::hang_bound(),
            ),
            CloudResponse::Done
        );
        service.shutdown();
    }

    phase the_control_socket_lists_mounts_without_credentials;
    {
        let server = FakeDav::nextcloud();
        server.put("a.txt", b"a");
        let mut account = serve(&server);
        let runtime = tempfile::tempdir().unwrap();
        let socket = tilo_fs_client::cloud::socket_in(runtime.path());
        let files_socket = tilo_fs_client::cloud::files_socket_in(runtime.path());
        account
            .service
            .serve_control(&socket, CloudSocket::Accounts)
            .unwrap();
        account
            .service
            .serve_control(&files_socket, CloudSocket::Files)
            .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&socket, &files_socket] {
                let mode = std::fs::metadata(path).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600);
            }
        }
        let client = std::thread::spawn(move || {
            let mut client = CloudClient::connect(&socket).unwrap();
            let mounts = client.mounts().unwrap();
            let raw = client.request(&CloudRequest::List).unwrap();
            client
                .control(&CloudRequest::SyncNow {
                    account: "files-1".into(),
                })
                .unwrap();
            let refused = [
                FileRequest::Revisions {
                    path: "a.txt".into(),
                },
                FileRequest::RestoreRevision {
                    path: "a.txt".into(),
                    revision: "1".into(),
                },
                FileRequest::ShareLink {
                    path: "a.txt".into(),
                },
            ]
            .map(|request| match client.file("files-1", request) {
                Err(error) => error.to_string(),
                Ok(reply) => format!("served: {reply:?}"),
            });
            let revisions = CloudClient::connect(&files_socket).unwrap().file(
                "files-1",
                FileRequest::Revisions {
                    path: "a.txt".into(),
                },
            );
            (mounts, raw, refused, revisions)
        });
        let started = std::time::Instant::now();
        while !client.is_finished() {
            assert!(
                started.elapsed() < tilo_test_env::hang_bound(),
                "the control client did not finish"
            );
            account.service.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
        let (mounts, raw, refused, revisions) = client.join().unwrap();
        let mounts: Vec<CloudMount> = mounts;
        for answer in &refused {
            assert_eq!(
                answer, "this socket does not serve that request",
                "the account socket served a file request"
            );
        }
        assert!(
            matches!(revisions, Ok(FileReply::Revisions(_))),
            "the file socket answers revisions: {revisions:?}"
        );
        assert_eq!(mounts.len(), 1);
        assert_eq!(mounts[0].account, "files-1");
        assert_eq!(mounts[0].health, Some(MountHealth::Healthy));
        let bytes = postcard::to_stdvec(&raw).unwrap();
        let json = serde_json::to_string(&raw).unwrap();
        let secret = PASSWORD.as_bytes();
        assert!(
            !bytes.windows(secret.len()).any(|window| window == secret),
            "the mount list carries a credential"
        );
        assert!(!json.contains(PASSWORD));
        assert!(!json.to_lowercase().contains("password"));
        assert!(!json.to_lowercase().contains("token"));
        account.service.shutdown();
    }

    phase accounts_mount_and_unmount_with_the_account_store;
    {
        let server = FakeDav::generic();
        server.put("hello.txt", b"from the server");
        let config_root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let root = config_root.path();
        account_store(root, server.root_url().as_str(), true);
        publish(root, "files-1", PASSWORD);

        let launcher = InProcessLauncher::default();
        let mut service = CloudService::new(
            service_config(root, home.path()),
            Box::new(launcher.clone()),
        );
        service.reconcile();
        let mounted = service.mounted();
        assert_eq!(mounted.len(), 1);
        assert_eq!(mounted[0].1, home.path().join("Remote/Work files"));
        assert!(mounted[0].1.is_dir());
        let volume = launcher.volume("files-1").expect("a running volume");
        volume.sync_once().unwrap();
        assert_eq!(read_all(&volume, "hello.txt"), b"from the server");
        service.pump();
        assert_eq!(
            session(root).reported().last(),
            Some(&("files-1".to_owned(), accounts::SyncHealth::Healthy)),
            "mount health is reported to the session"
        );

        account_store(root, server.root_url().as_str(), false);
        service.reconcile();
        assert!(service.mounted().is_empty());
        assert!(!home.path().join("Remote/Work files").exists());
        assert!(launcher.volume("files-1").is_none());
        assert!(
            home.path()
                .join("state")
                .read_dir()
                .unwrap()
                .next()
                .is_some()
        );

        account_store(root, server.root_url().as_str(), true);
        service.reconcile();
        assert_eq!(service.mounted().len(), 1);
        session(root).remove_account("files-1");
        service.reconcile();
        assert!(service.mounted().is_empty());
        assert!(
            home.path()
                .join("state")
                .read_dir()
                .unwrap()
                .next()
                .is_none()
        );
        assert!(!home.path().join("Remote/Work files").exists());
    }
}

#[test]
fn a_rejected_password_asks_the_service_for_a_fresh_one() {
    let server = FakeDav::generic();
    server.put("a.txt", b"a");
    let config_root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let root = config_root.path();
    account_store(root, server.root_url().as_str(), true);
    publish(root, "files-1", "stale password");

    let launcher = InProcessLauncher::default();
    let mut service = CloudService::new(
        service_config(root, home.path()),
        Box::new(launcher.clone()),
    );
    service.reconcile();
    let volume = launcher.volume("files-1").unwrap();
    assert!(volume.sync_once().is_err());
    publish(root, "files-1", PASSWORD);
    service.pump();
    volume.sync_once().unwrap();
    assert_eq!(read_all(&volume, "a.txt"), b"a");
}

fn fuse_available() -> bool {
    Path::new("/dev/fuse").exists()
}

/// A fresh mount whose account cannot be reached says so: its folder answers `EIO`, never that
/// it holds nothing, and the account's sync is reported offline, which Settings and Files show.
#[test]
fn an_account_that_cannot_be_reached_is_no_empty_folder() {
    tilo_test_env::require_capability!(
        Fuse,
        fuse_available(),
        "requires /dev/fuse and fusermount3"
    );
    let server = FakeDav::nextcloud();
    server.put("Docs/hello.txt", b"hello from the cloud");
    server.set_offline(true);
    let config_root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let root = config_root.path();
    let mut account = accounts::Account::new("cloud-1", "nextcloud");
    account.display_name = "Cloud".into();
    account.config =
        serde_json::json!({"server_url": server.server_url().as_str(), "username": USER});
    session(root).keep_account(account);
    publish(root, "cloud-1", PASSWORD);

    let mut service = CloudService::new(
        service_config(root, home.path()),
        Box::new(tilo_fs::cloud::ProcessLauncher {
            executable: tilo_test_env::package_binary!("fs"),
            ready_timeout: Duration::from_secs(30),
        }),
    );
    service.reconcile();
    let mount = home.path().join("Remote/Cloud");
    assert_eq!(service.mounted(), [("cloud-1".to_owned(), mount.clone())]);

    let listed = std::fs::read_dir(&mount).and_then(Iterator::collect::<Result<Vec<_>, _>>);
    assert_eq!(
        listed
            .map(|entries| entries.len())
            .map_err(|error| error.raw_os_error()),
        Err(Some(libc::EIO)),
        "a folder whose account could not be read is no empty folder"
    );
    assert_eq!(
        std::fs::read_to_string(mount.join("Docs/hello.txt")).map_err(|error| error.raw_os_error()),
        Err(Some(libc::EIO)),
        "nor does it say a file is missing"
    );
    assert!(
        service.wait_for_health("cloud-1", MountHealth::Offline, tilo_test_env::hang_bound()),
        "the mount says its account is offline"
    );
    assert_eq!(
        session(root).reported().last(),
        Some(&("cloud-1".to_owned(), accounts::SyncHealth::Offline)),
        "and the account's sync is reported offline, as Settings and Files show it"
    );

    // Back online, the next pass lists it and the folder holds the account's files.
    server.set_offline(false);
    service.request(
        CloudRequest::SyncNow {
            account: "cloud-1".into(),
        },
        tilo_test_env::hang_bound(),
    );
    assert!(service.wait_for_health("cloud-1", MountHealth::Healthy, tilo_test_env::hang_bound()));
    assert_eq!(
        std::fs::read_to_string(mount.join("Docs/hello.txt")).unwrap(),
        "hello from the cloud"
    );
}

#[test]
fn posix_tools_see_the_account_through_the_kernel_mount() {
    tilo_test_env::require_capability!(
        Fuse,
        fuse_available(),
        "requires /dev/fuse and fusermount3"
    );
    let server = FakeDav::nextcloud();
    server.put("Docs/hello.txt", b"first draft");
    server.put("Docs/hello.txt", b"hello from the cloud");
    let config_root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let root = config_root.path();
    let mut account = accounts::Account::new("cloud-1", "nextcloud");
    account.display_name = "Cloud".into();
    account.config =
        serde_json::json!({"server_url": server.server_url().as_str(), "username": USER});
    session(root).keep_account(account);
    publish(root, "cloud-1", PASSWORD);

    let mut service = CloudService::new(
        service_config(root, home.path()),
        Box::new(tilo_fs::cloud::ProcessLauncher {
            executable: tilo_test_env::package_binary!("fs"),
            ready_timeout: Duration::from_secs(30),
        }),
    );
    service.reconcile();
    let mount = home.path().join("Remote/Cloud");
    assert_eq!(service.mounted(), [("cloud-1".to_owned(), mount.clone())]);

    assert!(service.wait_for_health("cloud-1", MountHealth::Healthy, tilo_test_env::hang_bound()));
    assert_eq!(
        std::fs::read_to_string(mount.join("Docs/hello.txt")).unwrap(),
        "hello from the cloud"
    );
    std::fs::write(mount.join("Docs/new.txt"), b"written by a POSIX tool").unwrap();
    // The write may land as one PUT or as an upload the server assembles and moves into place, so
    // what is waited on is the file itself, never one of the requests that makes it.
    assert_eq!(
        tilo_test_env::wait_for("the page's file on the server", || server
            .get("Docs/new.txt")),
        b"written by a POSIX tool"
    );

    // `>>` appends: the bytes go after the content, never over its start.
    {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(mount.join("Docs/new.txt"))
            .unwrap();
        file.write_all(b" and appended").unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(mount.join("Docs/new.txt")).unwrap(),
        "written by a POSIX tool and appended"
    );
    // The upload is queued, so the file's arrival is what is waited on, never its bytes already
    // being there.
    wait_until("the appended file on the server", || {
        server
            .get("Docs/new.txt")
            .is_some_and(|bytes| bytes == b"written by a POSIX tool and appended")
    });

    let CloudResponse::Mounts(mounts) =
        service.request(CloudRequest::List, tilo_test_env::hang_bound())
    else {
        panic!("a mount list");
    };
    assert!(mounts[0].capabilities.revisions);
    let response = service.request(
        CloudRequest::File {
            account: "cloud-1".into(),
            request: FileRequest::Revisions {
                path: "Docs/hello.txt".into(),
            },
        },
        tilo_test_env::hang_bound(),
    );
    let CloudResponse::File(FileReply::Revisions(revisions)) = response else {
        panic!("revisions, not {response:?}");
    };
    assert_eq!(revisions.len(), 1);
    assert_eq!(
        service.request(
            CloudRequest::Pause {
                account: "cloud-1".into()
            },
            tilo_test_env::hang_bound()
        ),
        CloudResponse::Done
    );

    service.shutdown();
    assert!(!mount.exists());
}

/// An SFTP account as a mounted folder: the server's files list, a write
/// lands on the server, and a file that arrives there appears after a poll.
#[test]
fn an_sftp_volume_lists_writes_and_sees_a_change_from_the_server() {
    let server = FakeSftp::start();
    std::fs::write(server.root().join("hello.txt"), b"hi from the server").unwrap();
    let mut config = SftpConfig::new(server.url());
    config.host_key = Some(server.fingerprint().to_owned());
    let source = SftpSource::new(
        config,
        Arc::new(StaticCredential(Credential::Basic {
            username: SFTP_USER.into(),
            password: zeroize::Zeroizing::new(SFTP_PASSWORD.to_owned()),
        })),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let health = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&health);
    let volume = CloudVolume::open(
        Arc::new(source) as Arc<dyn CloudSource>,
        VolumeConfig {
            dir: dir.path().to_path_buf(),
            cache_budget: 64 << 20,
            poll_interval: Duration::from_secs(30),
            idle_poll_max: DEFAULT_IDLE_POLL_MAX,
        },
        Box::new(move |h| seen.lock().unwrap().push(h)),
    )
    .unwrap();

    volume.sync_once().unwrap();
    assert_eq!(names(&volume, ""), ["hello.txt"]);
    assert_eq!(read_all(&volume, "hello.txt"), b"hi from the server");

    write_file(&volume, "made.txt", b"from Tilo");
    volume.upload_pending().unwrap();
    assert_eq!(
        std::fs::read(server.root().join("made.txt")).unwrap(),
        b"from Tilo",
        "the write landed on the server"
    );

    std::fs::write(server.root().join("arrived.txt"), b"new on the server").unwrap();
    volume.sync_once().unwrap();
    let mut listed = names(&volume, "");
    listed.sort();
    assert_eq!(listed, ["arrived.txt", "hello.txt", "made.txt"]);
    assert_eq!(read_all(&volume, "arrived.txt"), b"new on the server");
    assert_eq!(health.lock().unwrap().last(), Some(&MountHealth::Healthy));
}

/// An account mounts from inside the confinement the person's session runs the files service in.
/// The mount, confined as the service and everything it starts is, cannot mount by itself: it
/// asks the session's mounter, which runs `fusermount3` for a folder under `~/Remote`, and the
/// account's files read through the kernel. Asked for a folder elsewhere, the mounter refuses, and
/// a mount whose state would be written outside what it is allowed does not start.
#[test]
fn a_confined_mount_serves_its_account_through_the_sessions_mounter() {
    use std::io::{BufRead as _, Write as _};
    use std::process::Stdio;
    use tilo_fs::cloud::confinement::Confinement;

    tilo_test_env::require_capability!(
        Fuse,
        fuse_available(),
        "requires /dev/fuse and fusermount3"
    );
    let server = FakeDav::nextcloud();
    server.put("Docs/hello.txt", b"hello from the cloud");
    let home = tempfile::tempdir().unwrap();
    let mut account = accounts::Account::new("cloud-1", "nextcloud");
    account.display_name = "Cloud".into();
    account.config =
        serde_json::json!({"server_url": server.server_url().as_str(), "username": USER});
    let spec = tilo_fs::cloud::providers::spec_for(&account).expect("a mountable account");
    let confinement = Confinement {
        shim: tilo_test_env::sibling_binary("launcher", "tilo-launcher"),
        program: tilo_test_env::package_binary!("fs"),
        mounts_root: home.path().join("Remote"),
        state_root: home.path().join("state"),
        sockets: Vec::new(),
    };
    let mount = confinement.mounts_root.join("Cloud");
    let start = |state: &Path| {
        std::fs::create_dir_all(&mount).unwrap();
        let confined = confinement
            .command([
                "mount-cloud".as_ref(),
                "--mount-point".as_ref(),
                mount.as_os_str(),
                "--state-dir".as_ref(),
                state.as_os_str(),
            ])
            .unwrap();
        let mut confined = confined;
        confined
            .command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        let (mut child, mounter) = confined.spawn().unwrap();
        std::thread::spawn(move || mounter.serve());
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all(&line(&ToMount::Start(spec.clone())))
            .unwrap();
        stdin
            .write_all(&line(&ToMount::Credential((&credential()).into())))
            .unwrap();
        stdin.flush().unwrap();
        (child, stdin)
    };

    // State outside what the mount may write: it does not start, and nothing is written there.
    let outside = home.path().join("Documents/cloud-1");
    let (mut refused, stdin) = start(&outside);
    let status = refused.wait().unwrap();
    drop(stdin);
    assert!(
        !status.success(),
        "a mount writing outside its state does not start"
    );
    assert!(!outside.exists(), "nothing is written outside its state");

    let (mut child, stdin) = start(&confinement.state_root.join("cloud-1"));
    let stdout = child.stdout.take().unwrap();
    let ready = std::io::BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .any(|said| said == tilo_fs::cloud::credential::READY_LINE);
    assert!(ready, "the confined mount is ready");
    // Read at once: a fresh mount's first listing may still be on its way, and the folder waits
    // for it instead of naming nothing.
    assert_eq!(
        std::fs::read_to_string(mount.join("Docs/hello.txt")).unwrap(),
        "hello from the cloud"
    );
    // Its stdin ending asks it to unmount through the mounter and end.
    drop(stdin);
    assert!(
        child.wait().unwrap().success(),
        "the mount unmounts and ends"
    );
    assert!(
        std::fs::read_dir(&mount).unwrap().next().is_none(),
        "the folder is unmounted"
    );
}
