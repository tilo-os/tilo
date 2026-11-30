//! A workspace record's large state: what leaves the workspace file for a
//! file of its own, and when those files are written.

use super::*;

/// The app whose record the test writes: a record is published only under an application id.
const APP: &str = "so.tilo.notes";

/// A record's large state is stored in files of its own, written as the change log's
/// compaction: a governance change appends what it changed to the log, the large record only
/// when it changed, and the workspace opens to what it committed.
#[test]
fn a_large_record_is_stored_apart_and_logged_only_when_it_changes() {
    use automerge::transaction::Transactable as _;
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let mut workspace = HostedWorkspace::create(
        dir.path(),
        "Team",
        &cert,
        &key,
        Some(&crate::workspaces::fixtures::founding_device()),
        (&[], &[]),
        SystemTime::now(),
    )
    .unwrap();
    // Incompressible text, so the saved record stays large.
    let mut text = vec![0u8; 48 * 1024];
    blake3::Hasher::new()
        .update(b"large record")
        .finalize_xof()
        .fill(&mut text);
    let large = || the_large_record(&text);
    let state = workspace.collaboration().clone();
    let keep = |workspace: &mut HostedWorkspace, candidate| {
        let before = logged(workspace);
        workspace
            .keep(candidate, &key, SystemTime::now(), |_, _| Ok(state.clone()))
            .unwrap();
        logged(workspace) - before
    };
    let mut candidate = workspace.peer().clone();
    candidate
        .publication_mut()
        .publish_document(APP, "plan", large(), &key, SystemTime::now())
        .unwrap();
    assert!(
        keep(&mut workspace, candidate) > text.len() as u64,
        "the change holds the large record"
    );
    let first = stored(&workspace);
    assert!(
        !first.is_empty(),
        "the large record is named apart from the workspace file"
    );

    // A change that leaves the record alone does not log it again.
    let candidate = workspace.peer().clone();
    assert!(keep(&mut workspace, candidate) < text.len() as u64 / 4);
    assert_eq!(stored(&workspace), first);

    // Changing it logs it anew.
    let mut candidate = workspace.peer().clone();
    let mut edited =
        automerge::AutoCommit::load(&workspace.peer().document(APP, "plan").unwrap()).unwrap();
    edited.put(automerge::ROOT, "edited", true).unwrap();
    candidate
        .publication_mut()
        .publish_document(APP, "plan", edited.save(), &key, SystemTime::now())
        .unwrap();
    assert!(keep(&mut workspace, candidate) > text.len() as u64);
    let second = stored(&workspace);
    assert_eq!(second.len(), first.len());
    assert_ne!(second, first);

    // The start reads the large parts from the log and writes nothing; the next whole write
    // puts every large part it names in a file of its own.
    let mut restored = HostedWorkspace::open(workspace.path.clone(), None).unwrap();
    assert_eq!(
        restored.peer().document(APP, "plan"),
        workspace.peer().document(APP, "plan")
    );
    assert_eq!(
        restored.peer().governance().generation(),
        workspace.peer().governance().generation()
    );
    assert_eq!(stored(&restored), second);
    restored.write_whole().unwrap();
    assert_eq!(
        restored.parts.file_count(),
        second.len(),
        "every large part of the record has a file of its own, and only those"
    );

    // A stored part that does not match its hash refuses to open.
    a_part_whose_hash_no_longer_matches_refuses_to_open(&restored, &second);
}

/// The bytes `workspace`'s change log holds.
fn logged(workspace: &HostedWorkspace) -> u64 {
    std::fs::read_dir(workspace.path.with_extension("changes"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.metadata().unwrap().len())
                .sum()
        })
        .unwrap_or_default()
}

/// The record's `text` as a large document: text no compression makes small.
fn the_large_record(text: &[u8]) -> Vec<u8> {
    use automerge::transaction::Transactable as _;
    let mut doc = automerge::AutoCommit::new();
    doc.put(automerge::ROOT, "text", hex::encode(text)).unwrap();
    doc.save()
}

/// Every part of `workspace`'s record that is stored in a file of its own.
fn stored(workspace: &HostedWorkspace) -> Vec<peer_parts::PeerPart> {
    workspace
        .record
        .peer
        .iter()
        .filter(|part| matches!(part, peer_parts::PeerPart::Stored { .. }))
        .cloned()
        .collect()
}

/// A stored part whose bytes no longer match its hash keeps `workspace` from opening.
fn a_part_whose_hash_no_longer_matches_refuses_to_open(
    workspace: &HostedWorkspace,
    parts: &[peer_parts::PeerPart],
) {
    let Some(peer_parts::PeerPart::Stored { digest, .. }) = parts.first() else {
        unreachable!("the record is stored in parts")
    };
    let path = workspace
        .path
        .with_extension("parts")
        .join(hex::encode(digest));
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[0] ^= 1;
    std::fs::write(&path, bytes).unwrap();
    assert!(HostedWorkspace::open(workspace.path.clone(), None).is_err());
}
