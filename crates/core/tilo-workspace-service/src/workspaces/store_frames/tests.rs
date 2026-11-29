//! A workspace's frames at the device's store, kept in the workspace's change log.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test failing is its assertion failing"
)]

use std::sync::Arc;

use tilo_peer_state::store::{Appetite, Budget, Frame, Store, advance};
use tilo_server_protocol::WorkspaceId;

use super::{ChangeLog, StoreFiles, take_into_segments};

const WORKSPACE: &str = "00000000-0000-4000-8000-000000000001";

/// `count` writes of one record by one device, sealed and signed as a member writes them.
fn writes(count: u64) -> Vec<Frame> {
    let keys = tilo_peer_state::sealed_records::members_keys(WORKSPACE);
    let key = tilo_peer_state::fixture::key(7);
    (1..=count)
        .map(|seq| {
            let message = tilo_peer_state::fixture::sealed(
                &keys,
                (WORKSPACE, "so.tilo.notes", "plan"),
                &key,
                format!("write {seq}").as_bytes(),
                seq,
                tilo_peer_state::fixture::at(),
            );
            Frame::of(&message).unwrap()
        })
        .collect()
}

/// How many frames `store` serves of the workspace.
fn served(store: &Store) -> usize {
    let id = WorkspaceId::parse(WORKSPACE).unwrap();
    let mut cursors = Vec::new();
    let mut served = 0_usize;
    loop {
        let replay = store
            .replay(
                id,
                &cursors,
                Budget {
                    max_frames: 100_000,
                    max_bytes: u64::MAX,
                },
            )
            .unwrap();
        advance(&mut cursors, &replay.frames);
        served = served.saturating_add(replay.frames.len());
        if !replay.more {
            return served;
        }
    }
}

/// The store's segment files of the workspace under `store`.
fn segments(store: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(store.join("workspaces").join(WORKSPACE))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "pack")
        })
        .collect()
}

/// A frame the store keeps through a workspace's change log is answered once the log is
/// flushed, before the store's segment is synced. A stop that loses what the segment's file was
/// not synced with starts with every frame answered all the same, taken from the log into the
/// segment before the store reads it.
#[test]
fn a_frame_answered_through_the_change_log_is_there_after_a_stop_that_lost_its_segment() {
    let dir = tempfile::tempdir().unwrap();
    let workspaces = dir.path().join("workspaces");
    let store_root = dir.path().join("store");
    std::fs::create_dir_all(&workspaces).unwrap();
    let id = WorkspaceId::parse(WORKSPACE).unwrap();
    let log = ChangeLog::open(workspaces.join("plan.changes")).unwrap();
    let files = Arc::new(StoreFiles::new(&store_root));
    files.keep_in(id, log.clone());
    let store = Store::open_on(
        Arc::clone(&files) as Arc<dyn tilo_peer_state::store::Backend>,
        Appetite::StoreAll,
    )
    .unwrap();
    let kept = writes(20);
    store.retain_all(id, &kept[..10]).unwrap();
    store.retain_all(id, &kept[10..]).unwrap();
    assert_eq!(served(&store), 20);
    assert!(
        log.records().unwrap().len() >= 20,
        "each frame is a record of the change log"
    );
    // The process is killed, and the disk lost what the segments' files were not synced with:
    // every byte of them, as no segment of the log went.
    std::mem::forget(store);
    for segment in segments(&store_root) {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&segment)
            .unwrap()
            .set_len(0)
            .unwrap();
    }
    let lost = Store::open(&store_root, Appetite::StoreAll).unwrap();
    assert_eq!(served(&lost), 0, "the segments alone hold none of them");
    drop(lost);

    take_into_segments(&workspaces, &store_root).unwrap();
    let reopened = Store::open(&store_root, Appetite::StoreAll).unwrap();
    assert_eq!(
        served(&reopened),
        20,
        "every frame answered is there after the start"
    );
    drop(reopened);
    take_into_segments(&workspaces, &store_root).unwrap();
    assert_eq!(
        served(&Store::open(&store_root, Appetite::StoreAll).unwrap()),
        20,
        "a second start takes nothing in twice"
    );
}

/// A segment the store opened before the workspace's change log was there to append through
/// appends through it from then on, and what it was appended before is synced first: the log
/// never names bytes of a segment its file may not hold.
#[test]
fn a_segment_opened_before_the_change_log_appends_through_it_once_it_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let workspaces = dir.path().join("workspaces");
    let store_root = dir.path().join("store");
    std::fs::create_dir_all(&workspaces).unwrap();
    let id = WorkspaceId::parse(WORKSPACE).unwrap();
    let files = Arc::new(StoreFiles::new(&store_root));
    let store = Store::open_on(
        Arc::clone(&files) as Arc<dyn tilo_peer_state::store::Backend>,
        Appetite::StoreAll,
    )
    .unwrap();
    let kept = writes(4);
    store.retain_all(id, &kept[..2]).unwrap();
    let log = ChangeLog::open(workspaces.join("plan.changes")).unwrap();
    files.keep_in(id, log.clone());
    store.retain_all(id, &kept[2..]).unwrap();
    assert_eq!(
        log.records().unwrap().len(),
        2,
        "the writes since the log is there are its records"
    );
    std::mem::forget(store);
    // What was kept before the log was synced to the segment; what came after is the log's.
    let segment = segments(&store_root).pop().unwrap();
    let bytes = std::fs::read(&segment).unwrap();
    let (path, at, _) = super::change_log::frames(&workspaces.join("plan.changes"))
        .unwrap()
        .remove(0);
    assert!(segment.ends_with(&path));
    std::fs::OpenOptions::new()
        .write(true)
        .open(&segment)
        .unwrap()
        .set_len(at)
        .unwrap();
    assert!(at > 0 && at < bytes.len() as u64);
    take_into_segments(&workspaces, &store_root).unwrap();
    assert_eq!(std::fs::read(&segment).unwrap(), bytes);
    assert_eq!(
        served(&Store::open(&store_root, Appetite::StoreAll).unwrap()),
        4
    );
}
