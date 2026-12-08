//! Close, fsync and release never report success for bytes that were not
//! persisted, and never discard bytes that were not committed.

use super::*;
use collab_types::Ed25519PublicKey;
use ed25519_dalek::SigningKey;
use fs_protocol::FileActor;
use std::sync::MutexGuard;

struct Fixture {
    namespace: Arc<Mutex<Namespace>>,
    hydrator: Arc<Hydrator>,
    actor: FileActor,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tilo_test_env::memory_tempdir().unwrap();
        let store = Arc::new(crate::store::ContentStore::memory());
        let hydrator = Arc::new(Hydrator::new(store));
        let namespace = Arc::new(Mutex::new(Namespace::new("host").unwrap()));
        let person = SigningKey::from_bytes(&[0x41; 32]);
        let device = SigningKey::from_bytes(&[0x52; 32]);
        let actor = FileActor {
            person: Ed25519PublicKey(person.verifying_key().to_bytes()),
            device: Ed25519PublicKey(device.verifying_key().to_bytes()),
        };
        Self {
            namespace,
            hydrator,
            actor,
            dir,
        }
    }

    fn mount(&self, staging: bool) -> QuickFS {
        let fs =
            QuickFS::over(self.namespace.clone(), self.hydrator.clone()).with_actor(self.actor);
        if staging {
            fs.with_unsaved_store(crate::unsaved::UnsavedStore::open(self.staging_dir()).unwrap())
        } else {
            fs
        }
    }

    fn staging_dir(&self) -> std::path::PathBuf {
        self.dir.path().join("unsaved")
    }

    fn staged(&self) -> Vec<crate::unsaved::LoadedUnsaved> {
        let (loaded, damaged) = crate::unsaved::UnsavedStore::open(self.staging_dir())
            .unwrap()
            .load_all();
        assert!(damaged.is_empty());
        loaded
    }
}

fn create_open(fs: &QuickFS, name: &str) -> (u64, u64) {
    let ino = fs
        .create_empty_file(crate::namespace::ROOT_INO, name)
        .unwrap();
    fs.publish();
    fs.install_stage(ino, Vec::new());
    fs.buffer_states().insert(
        ino,
        BufferState {
            committed: Some(0),
            ..BufferState::default()
        },
    );
    (ino, open_handle(fs, ino, true))
}

fn open_handle(fs: &QuickFS, ino: u64, writable: bool) -> u64 {
    insert_handle(fs, ino, writable, false)
}

fn open_append_fh(fs: &QuickFS, ino: u64) -> u64 {
    insert_handle(fs, ino, true, true)
}

fn insert_handle(fs: &QuickFS, ino: u64, writable: bool, append: bool) -> u64 {
    let handle = fs.next_file_handle.fetch_add(1, Ordering::Relaxed);
    let opened_path = fs.ns().path_for(ino).unwrap();
    fs.open_file_handles.lock().unwrap().insert(
        handle,
        OpenFileHandleState {
            ino,
            opened_path,
            writable,
            append,
        },
    );
    handle
}

/// The namespace a start reads from what is kept at `kept_at`: each document's changes, then the
/// file actions the journals hold that no change does, written again.
fn restarted(kept_at: &std::path::Path) -> Namespace {
    let (kept, documents) = crate::kept_documents::KeptDocuments::open(kept_at).unwrap();
    let (mut namespace, read) = Namespace::from_documents_read("restarted", documents).unwrap();
    kept.opened(&mut namespace, read).unwrap();
    namespace
}

async fn committed_bytes(fs: &QuickFS, ino: u64) -> Vec<u8> {
    let hash = fs.ns().hash_for(ino);
    match hash {
        Some(hash) => fs.hydrator.read(hash, 0, u64::MAX).await.unwrap(),
        None => Vec::new(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_or_unstaged_fsync_commits_or_reports_without_discarding_bytes() {
    {
        let fixture = Fixture::new();
        let fs = fixture.mount(true);
        let (ino, fh) = create_open(&fs, "notes.txt");
        fs.write_buffer(ino, 0, b"precious bytes").unwrap();

        *fs.commit_fault.lock().unwrap() = Some((ino, EIO));

        assert_eq!(
            fs.flush_inode(ino),
            Err(EIO),
            "close must report the failure"
        );
        assert_eq!(fs.fsync_inode(ino), Ok(()), "fsync stages durably instead");
        fs.write_buffer(ino, 8, b"BYTES").unwrap();
        assert_eq!(fs.release_handle(ino, fh), Err(EIO));
        assert_eq!(
            fs.staged_bytes(ino).as_deref(),
            Some(b"preciousBYTESs".as_slice()),
            "the last close must not drop bytes that were never committed"
        );
        let staged = fixture.staged();
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].bytes, b"preciousBYTESs");
        assert!(staged[0].entry.error.is_some());
        assert!(committed_bytes(&fs, ino).await.is_empty());

        *fs.commit_fault.lock().unwrap() = None;

        let reader = open_handle(&fs, ino, false);
        assert_eq!(fs.flush_inode(ino), Ok(()));
        assert_eq!(fs.release_handle(ino, reader), Ok(()));
        assert!(!fs.buffers().contains_key(&ino));
        assert_eq!(committed_bytes(&fs, ino).await, b"preciousBYTESs");
        assert!(fixture.staged().is_empty());
    }
    {
        let fixture = Fixture::new();
        let fs = fixture.mount(false);
        let (ino, fh) = create_open(&fs, "plain.bin");
        fs.write_buffer(ino, 0, b"abc").unwrap();
        *fs.commit_fault.lock().unwrap() = Some((ino, EIO));
        assert_eq!(fs.fsync_inode(ino), Err(EIO));
        assert_eq!(fs.release_handle(ino, fh), Err(EIO));
        assert!(fs.buffers().contains_key(&ino));
        *fs.commit_fault.lock().unwrap() = None;
        assert_eq!(fs.fsync_inode(ino), Ok(()));
        assert_eq!(committed_bytes(&fs, ino).await, b"abc");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unacceptable_or_uncommitted_bytes_survive_as_copies_and_across_crashes() {
    {
        let fixture = Fixture::new();
        let fs = fixture.mount(true);
        let (ino, fh) = create_open(&fs, "journal.log");
        fs.write_buffer(ino, 0, b"entry that must survive").unwrap();
        *fs.commit_fault.lock().unwrap() = Some((ino, EDQUOT));
        assert_eq!(fs.flush_inode(ino), Err(EDQUOT));
        assert_eq!(fs.release_handle(ino, fh), Err(EDQUOT));

        let copy_name = unsaved_copy_name(b"journal.log", b"entry that must survive");
        let copy = fs
            .ns()
            .lookup(crate::namespace::ROOT_INO, &copy_name)
            .expect("the bytes are preserved as a visible sibling")
            .ino
            .0;
        assert_eq!(committed_bytes(&fs, copy).await, b"entry that must survive");
        assert!(committed_bytes(&fs, ino).await.is_empty());
        assert!(!fs.buffers().contains_key(&ino));
        assert!(fixture.staged().is_empty());
    }
    {
        let fixture = Fixture::new();
        let (ino, moved_on) = {
            let fs = fixture.mount(true);
            let (ino, _fh) = create_open(&fs, "wal.db");
            fs.write_buffer(ino, 0, b"committed transaction").unwrap();
            assert_eq!(fs.fsync_inode(ino), Ok(()));
            let (other, _fh) = create_open(&fs, "other.db");
            fs.write_buffer(other, 0, b"synced before a later edit")
                .unwrap();
            assert_eq!(fs.fsync_inode(other), Ok(()));
            fs.commit_content(other, b"later edit").unwrap();
            (ino, other)
        };
        let fs = fixture.mount(true);
        assert_eq!(fs.recover_unsaved_writes(), 2);
        assert_eq!(committed_bytes(&fs, ino).await, b"committed transaction");
        assert_eq!(
            committed_bytes(&fs, moved_on).await,
            b"later edit",
            "replay never overwrites content that moved on"
        );
        let copy_name = unsaved_copy_name(b"other.db", b"synced before a later edit");
        let copy = fs
            .ns()
            .lookup(crate::namespace::ROOT_INO, &copy_name)
            .unwrap()
            .ino
            .0;
        assert_eq!(
            committed_bytes(&fs, copy).await,
            b"synced before a later edit"
        );
        assert!(fixture.staged().is_empty());
        assert_eq!(fs.recover_unsaved_writes(), 0);
    }
}

/// A commit can land while the staged copy of its bytes survives: recovery must then drop
/// them, not copy them beside their own file. A file copied in is new — there is no base to
/// compare against — and that first commit behaves the same way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_commit_that_landed_despite_a_reported_failure_is_not_copied_beside_itself() {
    {
        let fixture = Fixture::new();
        let ino = {
            let fs = fixture.mount(true);
            let (ino, fh) = create_open(&fs, "accounts.db");
            fs.write_buffer(ino, 0, b"before").unwrap();
            assert_eq!(fs.release_handle(ino, fh), Ok(()));
            let fh = open_handle(&fs, ino, true);
            fs.write_buffer(ino, 0, b"after!").unwrap();
            // A sync stages; the close would commit. This one never closes, as a stop leaves it.
            assert_eq!(fs.fsync_inode(ino), Ok(()));
            let _ = fh;
            ino
        };
        assert_eq!(
            fixture.staged().len(),
            1,
            "the synced bytes were staged for the next commit"
        );
        {
            // The version reached the file after all, and the staged entry outlived it: what a
            // cancellation between the commit and its cleanup leaves behind.
            let fs = fixture.mount(true);
            fs.commit_content(ino, b"after!").unwrap();
        }
        let fs = fixture.mount(true);
        assert_eq!(fs.recover_unsaved_writes(), 0, "nothing needed restoring");
        assert_eq!(committed_bytes(&fs, ino).await, b"after!");
        let copy_name = unsaved_copy_name(b"accounts.db", b"after!");
        assert!(
            fs.ns()
                .lookup(crate::namespace::ROOT_INO, &copy_name)
                .is_none(),
            "the file already held those bytes, so no copy sits beside it"
        );
        assert!(fixture.staged().is_empty(), "the staged entry is gone");
    }
    {
        let fixture = Fixture::new();
        let ino = {
            let fs = fixture.mount(true);
            let (ino, fh) = create_open(&fs, "photo.jpg");
            fs.write_buffer(ino, 0, b"the photo's bytes").unwrap();
            assert_eq!(fs.fsync_inode(ino), Ok(()), "a sync stages the bytes");
            let _ = fh;
            ino
        };
        assert_eq!(fixture.staged().len(), 1);
        {
            // The first commit reached the file after the sync, and the staged entry outlived it.
            let fs = fixture.mount(true);
            fs.commit_content(ino, b"the photo's bytes").unwrap();
        }
        let fs = fixture.mount(true);
        assert_eq!(
            fs.recover_unsaved_writes(),
            0,
            "the file already held those bytes"
        );
        assert_eq!(committed_bytes(&fs, ino).await, b"the photo's bytes");
        let copy_name = unsaved_copy_name(b"photo.jpg", b"the photo's bytes");
        assert!(
            fs.ns()
                .lookup(crate::namespace::ROOT_INO, &copy_name)
                .is_none(),
            "no copy sits beside the file that already holds them"
        );
        assert!(fixture.staged().is_empty(), "the staged entry is gone");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_backed_stage_syncs_commits_and_preserves_from_its_file() {
    let bytes: Vec<u8> = (0..2_500_000_u32).map(|i| (i % 253) as u8).collect();
    {
        let fixture = Fixture::new();
        let fs = fixture
            .mount(true)
            .with_write_stage_dir(fixture.dir.path().join("stage"));
        let ino = fs
            .create_empty_file(crate::namespace::ROOT_INO, "db.sqlite")
            .unwrap();
        fs.publish();
        let fh = open_handle(&fs, ino, true);
        fs.write_buffer(ino, 0, &bytes).unwrap();
        assert!(fs.stage(ino).unwrap().lock().is_file_backed());
        assert_eq!(fs.fsync_inode(ino), Ok(()));
        assert_eq!(fixture.staged()[0].bytes, bytes);
        assert_eq!(
            fs.ns().hash_for(ino),
            None,
            "fsync keeps the bytes, it commits nothing"
        );
        assert_eq!(fs.flush_inode(ino), Ok(()));
        assert_eq!(fs.release_handle(ino, fh), Ok(()));
        assert_eq!(committed_bytes(&fs, ino).await, bytes);
        assert!(fixture.staged().is_empty());
    }
    {
        let fixture = Fixture::new();
        let fs = fixture
            .mount(true)
            .with_write_stage_dir(fixture.dir.path().join("stage"));
        let ino = fs
            .create_empty_file(crate::namespace::ROOT_INO, "capture.raw")
            .unwrap();
        fs.publish();
        let fh = open_handle(&fs, ino, true);
        fs.write_buffer(ino, 0, &bytes).unwrap();
        *fs.commit_fault.lock().unwrap() = Some((ino, EDQUOT));
        assert_eq!(fs.flush_inode(ino), Err(EDQUOT));
        assert!(
            fixture.staged()[0].bytes == bytes,
            "a failed commit stages the file"
        );
        assert_eq!(fs.release_handle(ino, fh), Err(EDQUOT));
        let copy_name = unsaved_copy_name(b"capture.raw", &bytes);
        let copy = fs
            .ns()
            .lookup(crate::namespace::ROOT_INO, &copy_name)
            .expect("the bytes are preserved under the name derived from them")
            .ino
            .0;
        assert_eq!(committed_bytes(&fs, copy).await, bytes);
        assert!(!fs.buffers().contains_key(&ino));
        assert!(fixture.staged().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fsync_makes_the_name_durable_with_the_bytes_and_reports_when_it_cannot() {
    let mut fixture = Fixture::new();
    let on_disk = Arc::new(Mutex::new(fixture.namespace.lock().unwrap().save()));
    let refuse = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let document_id = {
        let fs = fixture.mount(true);
        fs.set_durability_hook({
            let namespace = Arc::clone(&fixture.namespace);
            let on_disk = Arc::clone(&on_disk);
            let refuse = Arc::clone(&refuse);
            Arc::new(move || {
                if refuse.load(Ordering::SeqCst) {
                    return Err(io::Error::other("the namespace volume is full"));
                }
                *on_disk.lock().unwrap() = namespace.lock().unwrap().save();
                Ok(())
            })
        });
        let (ino, _fh) = create_open(&fs, "wal.db");
        fs.write_buffer(ino, 0, b"committed transaction").unwrap();
        assert_eq!(fs.fsync_inode(ino), Ok(()));

        let (other, _fh) = create_open(&fs, "unsynced.db");
        fs.write_buffer(other, 0, b"never synced").unwrap();
        refuse.store(true, Ordering::SeqCst);
        assert_eq!(
            fs.fsync_inode(other),
            Err(EIO),
            "a sync whose namespace was not written must fail"
        );
        assert_eq!(
            fs.staged_bytes(other).as_deref(),
            Some(b"never synced".as_slice())
        );
        fs.ns().document_id_for(ino).unwrap()
    };

    let bytes = on_disk.lock().unwrap().clone();
    fixture.namespace = Arc::new(Mutex::new(
        Namespace::from_bytes("restarted", &bytes).unwrap(),
    ));
    let fs = fixture.mount(true);
    let ino = fs
        .ns()
        .lookup(crate::namespace::ROOT_INO, b"wal.db")
        .expect("a synced file keeps its name across a crash")
        .ino
        .0;
    assert_eq!(fs.ns().document_id_for(ino), Some(document_id));
    assert!(fs.recover_unsaved_writes() >= 1);
    assert_eq!(committed_bytes(&fs, ino).await, b"committed transaction");
    assert!(
        fs.ns()
            .lookup(
                crate::namespace::ROOT_INO,
                unsaved_copy_name(b"wal.db", b"committed transaction")
            )
            .is_none(),
        "the synced bytes went back into their file, not into a copy beside it"
    );
}

/// `>>` through the kernel: an `O_APPEND` descriptor writes at the end of
/// the staged file, not at the offset the request carries. The kernel
/// computes that offset from its cached inode size, which is stale after a
/// remote edit or hydration; using it overwrote the file's start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_append_lands_at_the_staged_end_and_keeps_offset_writes_and_truncation() {
    let fixture = Fixture::new();
    let fs = fixture.mount(true);
    let (ino, _fh) = create_open(&fs, "invoice.txt");
    let original =
        b"Payment is due 30 days after the invoice.\n\nLate fees ...\n\n- Signed by both parties\n";
    fs.write_buffer(ino, 0, original).unwrap();

    let appended = b"\n- Notice period is 60 days\n";
    let append_fh = open_append_fh(&fs, ino);
    // The request carries the kernel's cached size: here 0, as it is after an
    // edit the kernel has not seen.
    assert_eq!(
        fs.write_handle(ino, append_fh, 0, appended).unwrap(),
        u32::try_from(appended.len()).unwrap()
    );
    let mut expected = original.to_vec();
    expected.extend_from_slice(appended);
    assert_eq!(fs.staged_bytes(ino).as_deref(), Some(expected.as_slice()));

    // A write without `O_APPEND` still lands exactly at its offset.
    let plain = open_handle(&fs, ino, true);
    fs.write_handle(ino, plain, 8, b"IS").unwrap();
    expected.splice(8..10, *b"IS");
    assert_eq!(fs.staged_bytes(ino).as_deref(), Some(expected.as_slice()));

    // Appending after a truncation goes to the truncated end.
    fs.truncate_inode(ino, 20).unwrap();
    fs.write_handle(ino, append_fh, 0, b"tail").unwrap();
    let mut truncated = expected.get(..20).unwrap().to_vec();
    truncated.extend_from_slice(b"tail");
    assert_eq!(fs.staged_bytes(ino).as_deref(), Some(truncated.as_slice()));
}

/// What the mount answered for is on disk the moment it answered, saved or not: files created,
/// written and closed (no `fsync`) and a folder made, the process then killed before anything
/// saved the namespace, are all there when it starts again from what is kept on disk.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_change_the_mount_answered_for_outlives_a_kill() {
    let mut fixture = Fixture::new();
    let kept_at = fixture.dir.path().join("tree");
    let (kept, _) = crate::kept_documents::KeptDocuments::open(&kept_at).unwrap();
    kept.opened(
        &mut fixture.namespace.lock().unwrap(),
        std::collections::BTreeMap::new(),
    )
    .unwrap();
    let kept = Arc::new(kept);
    {
        let fs = fixture.mount(true).with_change_journal({
            let kept = Arc::clone(&kept);
            Arc::new(
                move |namespace: &Mutex<Namespace>, held: Option<MutexGuard<'_, Namespace>>| {
                    kept.journal(namespace, held)
                },
            )
        });
        for n in 0..1_500 {
            let (ino, fh) = create_open(&fs, &format!("object-{n}"));
            fs.write_buffer(ino, 0, format!("pack {n}").as_bytes())
                .unwrap();
            assert_eq!(fs.release_handle(ino, fh), Ok(()));
        }
        fs.ns()
            .create_dir(crate::namespace::ROOT_INO, "refs", 1)
            .unwrap();
    }
    // Killed: nothing saved the namespace; only what the journal kept is on disk.
    fixture.namespace = Arc::new(Mutex::new(restarted(&kept_at)));
    let fs = fixture.mount(true);
    for n in [0, 1_023, 1_024, 1_499] {
        let ino = fs
            .ns()
            .lookup(crate::namespace::ROOT_INO, format!("object-{n}"))
            .unwrap_or_else(|| panic!("object-{n} outlived the kill"))
            .ino
            .0;
        assert_eq!(
            committed_bytes(&fs, ino).await,
            format!("pack {n}").as_bytes()
        );
    }
    assert!(fs.ns().lookup(crate::namespace::ROOT_INO, "refs").is_some());
}

/// A file `cp` makes is kept with its close: each file created, written in parts and closed
/// through the requests a mount answers is journaled once, as the close answers, and every file
/// closed, the folder made and a file created and kept by `fsyncdir` before it was closed are
/// all there after a kill.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copied_file_is_journaled_once_and_outlives_a_kill_once_closed() {
    let mut fixture = Fixture::new();
    let kept_at = fixture.dir.path().join("tree");
    let (kept, _) = crate::kept_documents::KeptDocuments::open(&kept_at).unwrap();
    kept.opened(
        &mut fixture.namespace.lock().unwrap(),
        std::collections::BTreeMap::new(),
    )
    .unwrap();
    let kept = Arc::new(kept);
    let journals = Arc::new(AtomicU64::new(0));
    let pid = std::process::id();
    let bytes_of = |n: u32| format!("copied bytes of file {n}, ").repeat(50);
    {
        let fs = fixture.mount(true).with_change_journal({
            let (kept, journals) = (Arc::clone(&kept), Arc::clone(&journals));
            Arc::new(
                move |namespace: &Mutex<Namespace>, held: Option<MutexGuard<'_, Namespace>>| {
                    journals.fetch_add(1, Ordering::Relaxed);
                    kept.journal(namespace, held)
                },
            )
        });
        let folder = fs
            .mkdir_request(pid, crate::namespace::ROOT_INO, b"copied", 0o755)
            .unwrap()
            .ino
            .0;
        let before = journals.load(Ordering::Relaxed);
        for n in 0..300_u32 {
            let name = format!("file-{n}");
            let (attr, fh) = fs
                .create_request(pid, folder, name.as_bytes(), 0o644, libc::O_WRONLY)
                .unwrap();
            let ino = attr.ino.0;
            let mut offset = 0_u64;
            for part in bytes_of(n).as_bytes().chunks(512) {
                let written = fs.write_request(ino, fh, offset, part).unwrap();
                offset += u64::from(written);
            }
            assert_eq!(fs.flush_request(pid, ino), Ok(()));
            assert_eq!(fs.release_request(ino, fh), Ok(()));
        }
        assert_eq!(
            journals.load(Ordering::Relaxed) - before,
            300,
            "each copied file is journaled once, as its close answers"
        );
        // Created and kept by `fsyncdir`, never closed.
        let _open = fs
            .create_request(pid, folder, b"synced-open", 0o644, libc::O_WRONLY)
            .unwrap();
        assert_eq!(fs.sync_namespace(), Ok(()));
    }

    // Killed: nothing saved the namespace; only what the journal kept is on disk.
    fixture.namespace = Arc::new(Mutex::new(restarted(&kept_at)));
    let fs = fixture.mount(true);
    let folder = fs
        .ns()
        .lookup(crate::namespace::ROOT_INO, "copied")
        .expect("the folder outlived the kill")
        .ino
        .0;
    for n in [0_u32, 1, 150, 299] {
        let ino = fs
            .ns()
            .lookup(folder, format!("file-{n}"))
            .unwrap_or_else(|| panic!("file-{n} outlived the kill"))
            .ino
            .0;
        assert_eq!(committed_bytes(&fs, ino).await, bytes_of(n).as_bytes());
    }
    assert!(
        fs.ns().lookup(folder, "synced-open").is_some(),
        "a file kept by fsyncdir outlived the kill"
    );
}

/// Five hundred files copied in, each answered as its close returns, and the process killed with
/// no change of the tree made since the copy began: what kept them is each file's actions in the
/// journal, and every file is there again with its bytes. With the journal cut in the middle of
/// a frame, as a kill while writing one leaves it, every file whose close was kept before that
/// frame is whole, and nothing after it comes back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closes_kept_as_their_actions_outlive_a_kill_and_a_cut_journal() {
    const FILES: u32 = 500;
    let bytes_of = |n: u32| format!("file {n} of the copy, ").repeat(20);
    for cut in [false, true] {
        let mut fixture = Fixture::new();
        let kept_at = fixture.dir.path().join("tree");
        let (kept, _) = crate::kept_documents::KeptDocuments::open(&kept_at).unwrap();
        kept.opened(
            &mut fixture.namespace.lock().unwrap(),
            std::collections::BTreeMap::new(),
        )
        .unwrap();
        let kept = Arc::new(kept);
        let pid = std::process::id();
        let chunk = {
            let fs = fixture.mount(true).with_change_journal({
                let kept = Arc::clone(&kept);
                Arc::new(
                    move |namespace: &Mutex<Namespace>, held: Option<MutexGuard<'_, Namespace>>| {
                        kept.journal(namespace, held)
                    },
                )
            });
            let folder = fs
                .mkdir_request(pid, crate::namespace::ROOT_INO, b"copied", 0o755)
                .unwrap()
                .ino
                .0;
            let mut chunk = None;
            for n in 0..FILES {
                let name = format!("file-{n}");
                let (attr, fh) = fs
                    .create_request(pid, folder, name.as_bytes(), 0o644, libc::O_WRONLY)
                    .unwrap();
                let ino = attr.ino.0;
                chunk.get_or_insert_with(|| fs.ns().document_id_for(ino).unwrap().chunk());
                fs.write_request(ino, fh, 0, bytes_of(n).as_bytes())
                    .unwrap();
                assert_eq!(fs.flush_request(pid, ino), Ok(()));
                assert_eq!(fs.release_request(ino, fh), Ok(()));
            }
            chunk.unwrap()
        };
        drop(kept);
        if cut {
            // Killed while writing a frame halfway through the copy.
            let journal = kept_at.join(format!("{chunk}.changes"));
            let bytes = std::fs::read(&journal).unwrap();
            let mut starts = Vec::new();
            let mut at = 0_usize;
            while let Some(length) = bytes.get(at..at + 4) {
                starts.push(at);
                let length = u32::from_le_bytes(length.try_into().unwrap()) & !(1 << 31);
                at += 4 + length as usize;
            }
            let middle = starts[starts.len() / 2];
            std::fs::OpenOptions::new()
                .write(true)
                .open(&journal)
                .unwrap()
                .set_len((middle + 6) as u64)
                .unwrap();
        }

        fixture.namespace = Arc::new(Mutex::new(restarted(&kept_at)));
        let fs = fixture.mount(true);
        let folder = fs
            .ns()
            .lookup(crate::namespace::ROOT_INO, "copied")
            .expect("the folder outlived the kill")
            .ino
            .0;
        let (mut whole, mut ended) = (0_u32, false);
        for n in 0..FILES {
            let found = fs.ns().lookup(folder, format!("file-{n}"));
            let held = match found {
                Some(attr) => committed_bytes(&fs, attr.ino.0).await,
                None => Vec::new(),
            };
            if held == bytes_of(n).as_bytes() {
                assert!(!ended, "file-{n} came back after a file the cut lost");
                whole += 1;
            } else {
                assert!(cut, "file-{n} did not outlive the kill whole");
                assert!(held.is_empty(), "file-{n} came back holding other bytes");
                ended = true;
            }
        }
        if cut {
            assert!(
                (FILES / 3..FILES).contains(&whole),
                "{whole} files whole with the journal cut halfway"
            );
        } else {
            assert_eq!(whole, FILES);
        }
    }
}

/// A copied file's close is answered before its record is written: right after it, a lookup and
/// a stat give the size it was closed with and a read gives its bytes, a rename and a remove of
/// it end as they do for any file, and a kill before the record is written loses none of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_file_reads_moves_and_outlives_a_kill_before_its_record_is_written() {
    let mut fixture = Fixture::new();
    let kept_at = fixture.dir.path().join("tree");
    let (kept, _) = crate::kept_documents::KeptDocuments::open(&kept_at).unwrap();
    kept.opened(
        &mut fixture.namespace.lock().unwrap(),
        std::collections::BTreeMap::new(),
    )
    .unwrap();
    let kept = Arc::new(kept);
    let pid = std::process::id();
    let bytes_of = |name: &str| format!("the bytes of {name}, ").repeat(30);
    {
        let fs = fixture.mount(true).with_change_journal({
            let kept = Arc::clone(&kept);
            Arc::new(
                move |namespace: &Mutex<Namespace>, held: Option<MutexGuard<'_, Namespace>>| {
                    kept.journal(namespace, held)
                },
            )
        });
        let folder = fs
            .mkdir_request(pid, crate::namespace::ROOT_INO, b"copied", 0o755)
            .unwrap()
            .ino
            .0;
        for name in ["kept", "renamed", "removed"] {
            let (attr, fh) = fs
                .create_request(pid, folder, name.as_bytes(), 0o644, libc::O_WRONLY)
                .unwrap();
            let ino = attr.ino.0;
            fs.write_request(ino, fh, 0, bytes_of(name).as_bytes())
                .unwrap();
            assert_eq!(fs.flush_request(pid, ino), Ok(()));
            assert_eq!(fs.release_request(ino, fh), Ok(()));
        }
        assert!(
            fs.ns().holds_closed(),
            "the closes were answered before their records were written"
        );
        for name in ["kept", "renamed", "removed"] {
            let bytes = bytes_of(name);
            let size = u64::try_from(bytes.len()).unwrap();
            let (attr, _) = fs.lookup_entry(folder, name.as_bytes()).unwrap();
            assert_eq!(attr.size, size, "{name}: a lookup");
            let ino = attr.ino.0;
            assert_eq!(
                fs.attr_for_request(ino, None).unwrap().size,
                size,
                "{name}: a stat"
            );
            let fh = open_handle(&fs, ino, false);
            let super::read::ReadPlan::Local(read) = fs.plan_read(ino, fh, 0, 1 << 20) else {
                panic!("{name}: its bytes are local");
            };
            assert_eq!(read, bytes.as_bytes(), "{name}: a read");
        }
        assert!(fs.ns().holds_closed(), "reading wrote no record");
        fs.rename_named(folder, b"renamed", folder, b"moved")
            .unwrap();
        fs.delete_named(folder, b"removed", false).unwrap();
        assert!(fs.lookup_entry(folder, b"renamed").is_none());
        assert!(fs.lookup_entry(folder, b"removed").is_none());
        assert!(fs.lookup_entry(folder, b"moved").is_some());
    }

    // Killed: nothing saved the namespace; only what the journal kept is on disk.
    fixture.namespace = Arc::new(Mutex::new(restarted(&kept_at)));
    let fs = fixture.mount(true);
    let folder = fs
        .ns()
        .lookup(crate::namespace::ROOT_INO, "copied")
        .expect("the folder outlived the kill")
        .ino
        .0;
    for (name, from) in [("kept", "kept"), ("moved", "renamed")] {
        let ino = fs
            .ns()
            .lookup(folder, name)
            .unwrap_or_else(|| panic!("{name} outlived the kill"))
            .ino
            .0;
        assert_eq!(committed_bytes(&fs, ino).await, bytes_of(from).as_bytes());
    }
    for gone in ["renamed", "removed"] {
        assert!(fs.ns().lookup(folder, gone).is_none(), "{gone}");
    }
}

/// Once a sync of the content under the mount failed, the mount takes no change: a folder made
/// then would be answered as made and lost at the restart that checks the store.
#[cfg(feature = "filesystem")]
#[tokio::test]
async fn after_a_failed_sync_the_mount_refuses_changes() {
    let dir = tempfile::tempdir().unwrap();
    let files = dir.path().join("files");
    let store = crate::store::ContentStore::open_with_files(dir.path().join("cache"), &files)
        .await
        .unwrap();
    store.set_sync_writes(false);
    store
        .write_new_content_inline(&crate::store::VersionBytes::Borrowed(
            &crate::test_bytes::pseudo(16 * 1024, 1),
        ))
        .unwrap();
    let store = Arc::new(store);
    let namespace = Arc::new(Mutex::new(Namespace::new("host").unwrap()));
    let fs = QuickFS::over(namespace, Arc::new(Hydrator::new(Arc::clone(&store))));
    let root = crate::namespace::ROOT_INO;
    fs.mkdir_request(1, root, b"before", 0o755)
        .expect("a folder made before the failure");
    // The write began a pack, whose name the sync puts on the disk: with the directory moved
    // away meanwhile, that sync fails.
    let (packs, aside) = (files.join("packs"), dir.path().join("aside"));
    std::fs::rename(&packs, &aside).unwrap();
    assert!(store.sync_pending().is_err(), "the sync fails");
    std::fs::rename(&aside, &packs).unwrap();
    assert_eq!(
        fs.mkdir_request(1, root, b"after", 0o755).map(drop),
        Err(EIO),
        "a folder made after a failed sync was answered as made"
    );
    assert!(
        fs.ns().lookup(root, "after").is_none(),
        "the folder was made"
    );
}
