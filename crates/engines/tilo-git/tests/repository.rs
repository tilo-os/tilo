use std::fs;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::json;
use tilo_git::{load, run};

#[test]
fn reading_stale_index_entries_is_read_only_until_a_hunk_is_staged() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    let repo = git2::Repository::init(path).unwrap();
    let mut config = repo.config().unwrap();
    config.set_str("user.name", "Fixture").unwrap();
    config
        .set_str("user.email", "fixture@example.invalid")
        .unwrap();
    let file = path.join("note.txt");
    fs::write(&file, "first\n").unwrap();
    run(
        "stage_file",
        &json!({"path": path, "file": "note.txt"}).to_string(),
    )
    .unwrap();
    run(
        "commit",
        &json!({"path": path, "message": "First"}).to_string(),
    )
    .unwrap();

    // The file still matches its blob, but libgit2 could refresh the cached modification time.
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1))
        .unwrap();
    let index = repo.path().join("index");
    let before = fs::read(&index).unwrap();
    let (clean, _) = load(path).unwrap();
    assert!(clean.all_changes().is_empty());
    assert!(clean.branches.iter().any(|branch| branch.is_head));
    assert_eq!(fs::read(&index).unwrap(), before);

    fs::write(&file, "second\n").unwrap();
    let stage = |hunk: usize| {
        run(
            "apply_hunk",
            &json!({"path": path, "file": "note.txt", "hunk": hunk}).to_string(),
        )
    };
    assert!(stage(1).is_err());
    let (unchanged, _) = load(path).unwrap();
    assert!(unchanged.staged.is_empty());
    assert_eq!(unchanged.unstaged[0].path, "note.txt");
    stage(0).unwrap();
    let (staged, _) = load(path).unwrap();
    assert_eq!(staged.staged[0].path, "note.txt");
    assert!(staged.unstaged.is_empty());
}
