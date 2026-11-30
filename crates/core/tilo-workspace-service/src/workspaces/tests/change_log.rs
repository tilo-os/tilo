//! A workspace's changes kept in its change log: appended as they are made, read back over the
//! workspace file at a start whichever step of writing the file whole a part ended in.

use super::*;

/// The app whose records the test writes.
const APP: &str = "so.tilo.notes";

/// A workspace made in `dir`, as its host makes one.
fn made(dir: &std::path::Path) -> (HostedWorkspace, SigningKey) {
    let (key, cert) = hosting_device();
    let workspace = HostedWorkspace::create(
        dir,
        "Team",
        &cert,
        &key,
        Some(&crate::workspaces::fixtures::founding_device()),
        (&[], &[]),
        SystemTime::now(),
    )
    .unwrap();
    (workspace, key)
}

/// Write `record` into `workspace`'s copy as a member's write lands there, and keep it as such
/// a write is kept before it is answered. `large` makes it a record stored in a part of its own.
fn write(
    workspace: &mut HostedWorkspace,
    key: &SigningKey,
    record: &str,
    large: bool,
) -> Result<(), String> {
    publish(workspace, key, record, large);
    workspace.unkept = true;
    workspace.keep_followed()
}

/// Write `record` into `workspace`'s copy, in memory.
fn publish(workspace: &HostedWorkspace, key: &SigningKey, record: &str, large: bool) {
    use automerge::transaction::Transactable as _;
    let mut doc = automerge::AutoCommit::new();
    let text = if large {
        let mut text = vec![0u8; 24 * 1024];
        blake3::Hasher::new()
            .update(record.as_bytes())
            .finalize_xof()
            .fill(&mut text);
        hex::encode(text)
    } else {
        record.to_owned()
    };
    doc.put(automerge::ROOT, "text", text).unwrap();
    workspace
        .peer()
        .publication_mut()
        .publish_document(APP, record, doc.save(), key, SystemTime::now())
        .unwrap();
}

/// The records `path`'s workspace holds once it opens again.
fn opened(path: &std::path::Path, records: &[&str]) -> HostedWorkspace {
    let opened = HostedWorkspace::open(path.to_owned(), None).unwrap();
    for record in records {
        assert!(
            opened.peer().document(APP, record).is_some(),
            "{record} is held after the workspace opens again"
        );
    }
    opened
}

/// The segments in `path`'s change log, by number.
fn segments(path: &std::path::Path) -> Vec<u64> {
    let mut found: Vec<u64> = std::fs::read_dir(path.with_extension("changes"))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    found.sort_unstable();
    found
}

/// A member's write leaves the workspace file as it was and appends to its change log; a start
/// reads the changes over the file, large records' parts with them, and writes nothing: the
/// changes stay in the log, and what is written after the start follows them.
#[test]
fn a_write_is_appended_and_read_back_over_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workspace, key) = made(dir.path());
    let path = workspace.path.clone();
    let file = std::fs::read(&path).unwrap();
    write(&mut workspace, &key, "first", false).unwrap();
    write(&mut workspace, &key, "large", true).unwrap();
    write(&mut workspace, &key, "second", false).unwrap();
    assert_eq!(
        std::fs::read(&path).unwrap(),
        file,
        "a write leaves the workspace file as it was"
    );
    assert_eq!(
        segments(&path).len(),
        1,
        "the writes are in one segment of the log"
    );
    // The part ends as a killed process does.
    drop(workspace);

    let mut reopened = opened(&path, &["first", "large", "second"]);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        file,
        "a start leaves the workspace file as it was"
    );
    write(&mut reopened, &key, "third", false).unwrap();
    assert_eq!(
        segments(&path).len(),
        2,
        "the write after the start is in a segment after the ones it read"
    );
    drop(reopened);
    opened(&path, &["first", "large", "second", "third"]);
}

/// A part that ended as the file was written whole starts on everything it answered: before the
/// file was replaced, the log is read over the file before it; after, the segments the new file
/// holds are skipped by its mark.
#[test]
fn a_part_ending_inside_a_whole_write_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workspace, key) = made(dir.path());
    let path = workspace.path.clone();
    write(&mut workspace, &key, "first", false).unwrap();
    write(&mut workspace, &key, "second", false).unwrap();
    let log = path.with_extension("changes");
    let [segment] = segments(&path)[..] else {
        panic!("the writes are in one segment of the log")
    };

    // Ended after marking the segment, before the file was replaced: the mark names a file that
    // is not there, so the segment is read over the file that is.
    std::fs::write(log.join(format!("{segment}.done")), [7u8; 32]).unwrap();
    let mut reopened = opened(&path, &["first", "second"]);

    // Ended after the file was replaced, before its segments went: the mark names the file, so
    // its segments are not read again, and the change logged after them is.
    write(&mut reopened, &key, "third", false).unwrap();
    let read = |segment: u64| std::fs::read(log.join(segment.to_string())).unwrap();
    let held: Vec<(u64, Vec<u8>)> = segments(&path).into_iter().map(|n| (n, read(n))).collect();
    let written = reopened.file_write().unwrap();
    let holds = written.holds;
    assert_eq!(
        Some(holds),
        held.last().map(|(segment, _)| *segment),
        "the file written whole holds every segment"
    );
    reopened.parts.files().write(&written).unwrap();
    write(&mut reopened, &key, "fourth", false).unwrap();
    for (segment, bytes) in held {
        std::fs::write(log.join(segment.to_string()), bytes).unwrap();
    }
    std::fs::write(
        log.join(format!("{holds}.done")),
        blake3::hash(&std::fs::read(&path).unwrap()).as_bytes(),
    )
    .unwrap();
    drop(reopened);
    opened(&path, &["first", "second", "third", "fourth"]);
}

/// A whole write of a copy opened before the workspace was opened again is refused: the later
/// opening read the file and log as they were, and the older copy's file would replace what
/// it writes from then on.
#[test]
fn a_copy_opened_earlier_does_not_replace_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workspace, key) = made(dir.path());
    let path = workspace.path.clone();
    write(&mut workspace, &key, "first", false).unwrap();
    let late = workspace.file_write().unwrap();

    let mut reopened = opened(&path, &["first"]);
    write(&mut reopened, &key, "second", false).unwrap();
    let file = std::fs::read(&path).unwrap();
    assert!(
        workspace.parts.files().write(&late).is_err(),
        "the earlier copy's whole write is refused"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        file,
        "the file is the later opening's"
    );
    drop((workspace, reopened));
    opened(&path, &["first", "second"]);
}

/// A change cut short as the part ended was never answered: the start reads every change before
/// it.
#[test]
fn a_change_cut_short_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workspace, key) = made(dir.path());
    let path = workspace.path.clone();
    write(&mut workspace, &key, "first", false).unwrap();
    write(&mut workspace, &key, "second", false).unwrap();
    drop(workspace);
    let [segment] = segments(&path)[..] else {
        panic!("the writes are in one segment of the log")
    };
    let segment = path.with_extension("changes").join(segment.to_string());
    let mut bytes = std::fs::read(&segment).unwrap();
    bytes.truncate(bytes.len() - 3);
    std::fs::write(&segment, bytes).unwrap();
    let reopened = opened(&path, &["first"]);
    assert!(reopened.peer().document(APP, "second").is_none());
}

/// A copy this device let go writes nothing after: a write that reached it still fails to its
/// writer, and the next opening reads what was answered before.
#[test]
fn a_copy_let_go_writes_nothing_and_its_writer_hears_so() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workspace, key) = made(dir.path());
    write(&mut workspace, &key, "kept", false).unwrap();
    workspace.parts.files().close().unwrap();
    assert!(write(&mut workspace, &key, "late", false).is_err());
    let opened = opened(&workspace.path, &["kept"]);
    assert!(opened.peer().document(APP, "late").is_none());
}

/// A change of the record, of its copy and its join log at once, is one change of the log: a
/// part stopped at any step of keeping it opens with all of it or none of it, and with all of it
/// when it was answered.
#[test]
fn a_change_of_the_record_opens_whole_or_not_at_all_wherever_it_stopped() {
    use crate::workspaces::change_log::stops;
    for stop in 0u8.. {
        let dir = tempfile::tempdir().unwrap();
        let (mut workspace, key) = made(dir.path());
        let path = workspace.path.clone();
        write(&mut workspace, &key, "first", false).unwrap();
        publish(&workspace, &key, "second", false);
        let mut state = workspace.collaboration().clone();
        state.record_administration([stop; 32], [1; 32], 7);
        stops::after(usize::from(stop));
        let kept = workspace.commit_state(state);
        let stopped = stops::release();
        // The part ends as a killed process does.
        drop(workspace);

        let opened = opened(&path, &["first"]);
        let logged = opened
            .collaboration()
            .administration
            .iter()
            .any(|record| record.request_id == [stop; 32]);
        let copied = opened.peer().document(APP, "second").is_some();
        assert_eq!(
            logged, copied,
            "stopped at step {stop}: the change opens whole or not at all"
        );
        assert!(
            kept.is_err() || logged,
            "stopped at step {stop}: an answered change is kept"
        );
        if !stopped {
            kept.unwrap();
            break;
        }
    }
}
