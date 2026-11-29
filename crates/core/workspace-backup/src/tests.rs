//! A backup kept on an in-memory place, run, read back, attacked and pruned.

use std::sync::Arc;

use tilo_seal::SecretKey;

use crate::memory::Memory;
use crate::{
    BackupKey, Error, Item, Listed, ProblemKind, Repository, Retention, Snapshot, Stop, Store, What,
};

const HOUR_MS: i64 = 3_600_000;

fn place() -> (Memory, Arc<dyn Store>, String) {
    let memory = Memory::new();
    let folder = memory.folder("Backups/Team");
    let source: Arc<dyn Store> = Arc::new(memory.clone());
    (memory, source, folder)
}

fn device() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[7; 32])
}

fn owner(seed: u8) -> (String, SecretKey) {
    let secret = SecretKey::from_bytes([seed; 32]);
    (hex::encode([seed; 32]), secret)
}

fn repository(source: &Arc<dyn Store>, folder: &str, key: &BackupKey) -> Repository {
    let (person, secret) = owner(1);
    Repository::create(
        source,
        folder,
        key.clone(),
        &[(person, secret.public_key().unwrap())],
    )
    .unwrap()
}

/// A workspace of `notes` documents, the last one `edited` into another text, and a large file
/// whose middle changes with `edited`.
fn workspace(at_ms: i64, notes: usize, edited: &str) -> Snapshot {
    let mut items: Vec<Item> = (0..notes)
        .map(|n| {
            let text = if n.saturating_add(1) == notes {
                format!("note {n}: {edited}")
            } else {
                format!("note {n}: unchanged")
            };
            Item::bytes(
                What::Document {
                    app: "so.tilo.notes".into(),
                    kind: "note".into(),
                    record: format!("note-{n}"),
                    title: format!("Note {n}"),
                    heads: vec![hex::encode(blake3::hash(text.as_bytes()).as_bytes())],
                    row: String::new(),
                },
                text.into_bytes(),
            )
        })
        .collect();
    // Noise, so the chunker finds its cuts in the content and not at its largest size.
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut big: Vec<u8> = (0..3_000_000)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 56) as u8
        })
        .collect();
    big.splice(1_500_000..1_500_000, edited.bytes());
    items.push(Item::bytes(
        What::Content {
            app: "so.tilo.file-explorer".into(),
            hash: "film".into(),
        },
        big,
    ));
    items.push(Item::bytes(
        What::Governance {
            name: "members".into(),
        },
        b"{\"owner\":\"01\"}".to_vec(),
    ));
    Snapshot {
        plan: "plan-1".into(),
        workspace: "ws-1".into(),
        workspace_name: "Team".into(),
        label: String::new(),
        keep: false,
        by_hand: false,
        at_ms,
        items,
        files: vec![Listed {
            path: "Films/holiday.mkv".into(),
            size: 3_000_000,
            folder: false,
            content: "film".into(),
        }],
    }
}

fn back_up(repository: &Repository, snapshot: Snapshot) -> crate::Run {
    repository
        .back_up(snapshot, &device(), &Stop::new(), &mut |_| {})
        .unwrap()
}

#[test]
fn a_second_run_sends_only_what_changed_and_both_read_back_whole() {
    let (memory, source, folder) = place();
    let key = BackupKey::generate().unwrap();
    let repository = repository(&source, &folder, &key);

    let first = back_up(&repository, workspace(HOUR_MS, 200, "first"));
    let (_, first_bytes) = memory.sent();
    assert_eq!(first.summary.totals.documents, 200);
    assert_eq!(first.summary.totals.files, 1);
    assert!(first.summary.totals.sent_bytes >= 3_000_000);

    let second = back_up(&repository, workspace(2 * HOUR_MS, 200, "second edit"));
    let (_, both_bytes) = memory.sent();
    let sent_second = both_bytes - first_bytes;
    // One note and the film's chunk around the edit changed; the listing is small.
    assert!(
        second.summary.totals.sent_chunks < 12,
        "{:?}",
        second.summary.totals
    );
    assert!(
        sent_second < 600_000,
        "the second run sent {sent_second} bytes"
    );

    // Reopened from the place with the key alone, both runs read back as they were.
    let reopened = Repository::open(&source, &folder, key).unwrap();
    let listing = reopened.runs().unwrap();
    assert!(listing.problems.is_empty());
    assert_eq!(
        listing
            .runs
            .iter()
            .map(|run| run.summary.run.clone())
            .collect::<Vec<_>>(),
        vec![second.summary.run, first.summary.run]
    );
    assert_eq!(
        listing.runs[0].summary.device,
        hex::encode(device().verifying_key().to_bytes())
    );
    for (run, edited) in [
        (&listing.runs[0], "second edit"),
        (&listing.runs[1], "first"),
    ] {
        let body = reopened.body(run).unwrap();
        let expected = workspace(0, 200, edited);
        assert_eq!(body.files, expected.files);
        assert_eq!(body.entries.len(), expected.items.len());
        for (entry, item) in body.entries.iter().zip(expected.items) {
            assert_eq!(entry.what, item.what);
            let mut want = Vec::new();
            std::io::Read::read_to_end(&mut (item.open)().unwrap(), &mut want).unwrap();
            assert_eq!(reopened.read_entry(entry).unwrap(), want);
        }
        assert!(
            reopened
                .verify(run, &Stop::new(), &mut |_| {})
                .unwrap()
                .problems
                .is_empty()
        );
    }
    // The place holds no name that says what is kept.
    for object in memory.objects("Backups/Team/chunks") {
        assert!(!object.contains("note") && !object.contains("film"));
    }
}

#[test]
fn an_altered_or_missing_chunk_is_named_and_never_read_back() {
    let (memory, source, folder) = place();
    let key = BackupKey::generate().unwrap();
    let repository = repository(&source, &folder, &key);
    let run = back_up(&repository, workspace(HOUR_MS, 3, "x"));
    let body = repository.body(&run).unwrap();
    let note = body
        .entries
        .iter()
        .find(|entry| matches!(&entry.what, What::Document { record, .. } if record == "note-0"))
        .unwrap();
    let film = body
        .entries
        .iter()
        .find(|entry| matches!(entry.what, What::Content { .. }))
        .unwrap();

    let object = |hash: &[u8; 32]| {
        let name = key.chunk_name(hash);
        format!("Backups/Team/chunks/{}/{name}", name.get(..2).unwrap())
    };
    let note_object = object(&note.chunks[0].hash);
    let film_object = object(&film.chunks[film.chunks.len() / 2].hash);
    memory.alter(&note_object);
    memory.take(&film_object);

    let reopened = Repository::open(&source, &folder, key).unwrap();
    match reopened.read_entry(note) {
        Err(Error::Damaged(problems)) => {
            assert_eq!(problems.len(), 1);
            assert_eq!(problems[0].kind, ProblemKind::Altered);
            assert_eq!(problems[0].holds, "the record note-0 of so.tilo.notes");
            assert!(note_object.ends_with(&problems[0].object));
        }
        other => panic!("an altered chunk read back: {other:?}"),
    }
    let verified = reopened.verify(&run, &Stop::new(), &mut |_| {}).unwrap();
    let mut kinds: Vec<_> = verified
        .problems
        .iter()
        .map(|problem| (problem.kind, problem.object.clone()))
        .collect();
    kinds.sort();
    assert_eq!(kinds.len(), 2, "{verified:?}");
    assert!(
        kinds
            .iter()
            .any(|(kind, object)| *kind == ProblemKind::Missing
                && film_object.ends_with(object.as_str()))
    );
    assert!(
        kinds
            .iter()
            .any(|(kind, object)| *kind == ProblemKind::Altered
                && note_object.ends_with(object.as_str()))
    );
}

#[test]
fn an_altered_or_swapped_run_manifest_is_named_and_not_listed() {
    let (memory, source, folder) = place();
    let key = BackupKey::generate().unwrap();
    let repository = repository(&source, &folder, &key);
    back_up(&repository, workspace(HOUR_MS, 2, "a"));
    back_up(&repository, workspace(2 * HOUR_MS, 2, "b"));
    let runs = memory.objects("Backups/Team/runs");
    assert_eq!(runs.len(), 2);
    // One run's manifest stored under the other's name.
    let other = memory.bytes(&runs[1]).unwrap();
    memory.replace(&runs[0], other);
    let listing = repository.runs().unwrap();
    assert_eq!(listing.runs.len(), 1);
    assert_eq!(listing.problems.len(), 1);
    assert_eq!(listing.problems[0].kind, ProblemKind::Altered);
    assert!(runs[0].ends_with(&listing.problems[0].object));
}

#[test]
fn a_stopped_run_leaves_no_run_and_the_next_prune_collects_what_it_sent() {
    let (memory, source, folder) = place();
    let key = BackupKey::generate().unwrap();
    let repository = repository(&source, &folder, &key);
    let kept = back_up(&repository, workspace(HOUR_MS, 5, "kept"));
    let held = memory.objects("Backups/Team/chunks").len();

    let stop = Stop::new();
    let mut seen = 0;
    let stopped = repository.back_up(
        workspace(2 * HOUR_MS, 400, "stopped"),
        &device(),
        &stop,
        &mut |progress| {
            seen += 1;
            if progress.items_done >= 100 {
                stop.stop();
            }
        },
    );
    assert!(matches!(stopped, Err(Error::Stopped)), "{stopped:?}");
    assert!(seen > 0);
    assert!(memory.objects("Backups/Team/chunks").len() > held);
    let listing = repository.runs().unwrap();
    assert_eq!(listing.runs.len(), 1);
    assert_eq!(listing.runs[0].summary.run, kept.summary.run);

    let pruned = repository
        .prune(&Retention::default(), &Stop::new())
        .unwrap();
    assert!(pruned.runs.is_empty());
    assert!(pruned.chunks > 0);
    assert_eq!(memory.objects("Backups/Team/chunks").len(), held);
    assert!(
        repository
            .verify(&kept, &Stop::new(), &mut |_| {})
            .unwrap()
            .problems
            .is_empty()
    );
}

#[test]
fn retention_keeps_the_newest_of_each_period_and_collects_the_rest() {
    let (memory, source, folder) = place();
    let key = BackupKey::generate().unwrap();
    let repository = repository(&source, &folder, &key);
    // Four runs in one day, two hours apart, each with its own edit; then one a day later.
    let day_ms = 24 * HOUR_MS;
    let mut runs = Vec::new();
    for n in 0..4 {
        runs.push(back_up(
            &repository,
            workspace(10 * day_ms + n * 2 * HOUR_MS, 4, &format!("edit {n}")),
        ));
    }
    let mut kept_by_hand = workspace(10 * day_ms + 7 * HOUR_MS, 4, "before the move");
    kept_by_hand.keep = true;
    kept_by_hand.label = "Before the move".into();
    let pinned = back_up(&repository, kept_by_hand);
    let newest = back_up(&repository, workspace(11 * day_ms, 4, "next day"));
    let before = memory.objects("Backups/Team/chunks").len();

    let policy = Retention {
        hourly: 0,
        daily: 2,
        weekly: 0,
        monthly: 0,
    };
    let pruned = repository.prune(&policy, &Stop::new()).unwrap();
    // Day 10 keeps its newest run and the one kept until removed; day 11 its one.
    let mut removed = pruned.runs.clone();
    removed.sort();
    let mut expected: Vec<String> = runs[..3]
        .iter()
        .map(|run| run.summary.run.clone())
        .collect();
    expected.sort();
    assert_eq!(removed, expected);
    assert!(pruned.chunks > 0 && pruned.freed_bytes > 0);
    assert_eq!(
        memory.objects("Backups/Team/chunks").len() as u64,
        before as u64 - pruned.chunks
    );
    let listing = repository.runs().unwrap();
    let left: Vec<String> = listing
        .runs
        .iter()
        .map(|run| run.summary.run.clone())
        .collect();
    assert_eq!(
        left,
        vec![
            newest.summary.run,
            pinned.summary.run,
            runs[3].summary.run.clone()
        ]
    );
    for run in &listing.runs {
        assert!(
            repository
                .verify(run, &Stop::new(), &mut |_| {})
                .unwrap()
                .problems
                .is_empty()
        );
    }
}

#[test]
fn any_owner_opens_the_backup_with_their_secret_sync_key_and_nobody_else_does() {
    let (_, source, folder) = place();
    let key = BackupKey::generate().unwrap();
    let (alice, alice_secret) = owner(1);
    let (bob, bob_secret) = owner(2);
    let (_, mallory_secret) = owner(3);
    let repository = Repository::create(
        &source,
        &folder,
        key.clone(),
        &[
            (alice.clone(), alice_secret.public_key().unwrap()),
            (bob.clone(), bob_secret.public_key().unwrap()),
        ],
    )
    .unwrap();
    let run = back_up(&repository, workspace(HOUR_MS, 2, "shared"));

    for (person, secret) in [(&alice, &alice_secret), (&bob, &bob_secret)] {
        let opened = Repository::unlock(&source, &folder, person, secret).unwrap();
        assert_eq!(opened.runs().unwrap().runs[0].summary.run, run.summary.run);
    }
    assert!(matches!(
        Repository::unlock(&source, &folder, &alice, &mallory_secret),
        Err(Error::WrongKey)
    ));
    assert!(matches!(
        Repository::open(&source, &folder, BackupKey::generate().unwrap()),
        Err(Error::WrongKey)
    ));

    // Bob is no owner any more: his slot goes, and his key no longer opens it.
    repository
        .set_owners(&[(alice.clone(), alice_secret.public_key().unwrap())])
        .unwrap();
    assert!(matches!(
        Repository::unlock(&source, &folder, &bob, &bob_secret),
        Err(Error::WrongKey)
    ));
    assert!(Repository::unlock(&source, &folder, &alice, &alice_secret).is_ok());

    // A slot carried into another backup opens nothing there.
    let description = repository.description();
    let slot = &description.slots[0];
    assert!(BackupKey::open_slot("another backup", slot, &alice_secret).is_err());
    assert_eq!(
        BackupKey::open_slot(&description.id, slot, &alice_secret).unwrap(),
        key
    );
}

/// Run twice onto `source`, reopen it with the key alone, and read every entry of the newest run
/// back as it was written.
fn back_up_and_read_back(source: &Arc<dyn Store>) {
    let folder = crate::Folder::root(source)
        .child("Tilo backups")
        .unwrap()
        .id();
    let key = BackupKey::generate().unwrap();
    let repository = repository(source, &folder, &key);
    back_up(&repository, workspace(HOUR_MS, 20, "first"));
    let second = back_up(&repository, workspace(2 * HOUR_MS, 20, "second"));
    assert!(
        second.summary.totals.sent_chunks < 12,
        "{:?}",
        second.summary.totals
    );

    let reopened = Repository::open(source, &folder, key).unwrap();
    let listing = reopened.runs().unwrap();
    assert!(listing.problems.is_empty(), "{:?}", listing.problems);
    assert_eq!(listing.runs.len(), 2);
    let body = reopened.body(&listing.runs[0]).unwrap();
    let expected = workspace(0, 20, "second");
    assert_eq!(body.entries.len(), expected.items.len());
    for (entry, item) in body.entries.iter().zip(expected.items) {
        let mut want = Vec::new();
        std::io::Read::read_to_end(&mut (item.open)().unwrap(), &mut want).unwrap();
        assert_eq!(reopened.read_entry(entry).unwrap(), want);
    }
    assert!(
        reopened
            .verify(&listing.runs[0], &Stop::new(), &mut |_| {})
            .unwrap()
            .problems
            .is_empty()
    );
}

#[test]
fn a_backup_on_a_folder_of_the_disk_reads_back_whole() {
    let root = tempfile::tempdir().unwrap();
    let disk: Arc<dyn Store> = Arc::new(crate::disk::Disk::new(root.path()).unwrap());
    back_up_and_read_back(&disk);
    // What a stopped write leaves is no object.
    let leftovers = walk(root.path())
        .into_iter()
        .filter(|path| path.contains(".tilo-part-"))
        .collect::<Vec<_>>();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// A disk another process opens, every step carried as the text a link carries.
#[test]
fn a_backup_asked_of_another_process_disk_reads_back_whole() {
    use crate::disk::remote::{Answer, Ask, Asked, Steps};
    let root = tempfile::tempdir().unwrap();
    let disk = crate::disk::Disk::new(root.path()).unwrap();
    let steps = Steps::new();
    let asked: Arc<dyn Store> = Arc::new(Asked::new(Arc::new(move |ask: Ask| {
        let sent: Ask = serde_json::from_str(&serde_json::to_string(&ask).unwrap()).unwrap();
        let answered = steps.answer(&disk, sent);
        Ok(serde_json::from_str::<Answer>(&serde_json::to_string(&answered).unwrap()).unwrap())
    })));
    back_up_and_read_back(&asked);
    // A step that leaves the folder is refused on the disk's side.
    let outside = asked.list("../etc");
    assert!(outside.is_err(), "{outside:?}");
}

fn walk(root: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(walk(&path));
        }
        found.push(path.display().to_string());
    }
    found
}
