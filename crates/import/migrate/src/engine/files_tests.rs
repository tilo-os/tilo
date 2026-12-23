use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use serde_json::Value;

use super::files::{self, Sink};
use super::state::{Item, Journal, Place, Review};
use super::tests::test_env::{Recorded, Told, land_as};
use super::writer::{Invocation, Workspace};
use super::{Lander, clouds, registry};

/// Call `land` as one invocation of `source`, as `start` does; the journal it leaves.
fn bring(
    place: &Place,
    source: &str,
    id: &str,
    workspace: &mut dyn Workspace,
    land: impl FnOnce(&mut Lander<'_>) -> Result<()>,
) -> Journal {
    let mut told = Told {
        yes: true,
        ..Told::default()
    };
    land_as(
        place,
        source,
        &Invocation {
            id: id.into(),
            title: "Bring files".into(),
        },
        workspace,
        &mut told,
        land,
    )
    .unwrap()
}

/// A home with a `Documents` tree of `count` files spread over folders.
fn home_with(dir: &Path, count: usize) -> PathBuf {
    let home = dir.join("home");
    for index in 0..count {
        let path = home.join(format!(
            "Documents/{}/{}/note-{index}.txt",
            index % 7,
            index % 3
        ));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("note {index}\n")).unwrap();
    }
    std::fs::create_dir_all(home.join("Projects/site")).unwrap();
    std::fs::write(home.join("Projects/site/index.html"), "<h1>hi</h1>").unwrap();
    home
}

fn chosen(source: &str, keys: &[&str], count: usize) -> Review {
    Review {
        source: source.into(),
        title: source.into(),
        handle: source.into(),
        items: keys
            .iter()
            .map(|key| Item {
                key: (*key).into(),
                kind: "folder".into(),
                title: (*key).into(),
                count,
                counts: "files".into(),
                within: None,
                chosen: true,
                note: None,
            })
            .collect(),
        unreadable: Vec::new(),
        live: Vec::new(),
    }
}

fn files_under(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut walking = vec![root.to_path_buf()];
    while let Some(dir) = walking.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if entry.file_type().unwrap().is_dir() {
                walking.push(entry.path());
            } else {
                found.push(
                    entry
                        .path()
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    }
    found.sort();
    found
}

#[test]
fn a_chosen_folder_is_copied_once_resumes_and_its_undo_takes_back_only_what_it_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_with(dir.path(), 500);
    let place = Place::at(&dir.path().join("state"));
    let folder = dir.path().join("Acme");
    std::fs::create_dir_all(&folder).unwrap();
    let local = files::Local { home: home.clone() };

    // The review lists the folders of the home; Documents and a folder chosen by its path
    // come over.
    let mut review = files::review(&home, None, &std::collections::BTreeMap::new());
    let documents = review
        .items
        .iter()
        .find(|item| item.key == "Documents")
        .unwrap();
    assert_eq!(documents.count, 500, "{review:#?}");
    let mut keys = vec![
        "Documents".to_owned(),
        format!("{}", home.join("Projects/site").display()),
    ];
    files::add_paths(&home, &mut review, &mut keys).unwrap();
    review.choose(&keys, true, true).unwrap();
    assert_eq!(review.chosen().len(), 2);

    let sink = Sink::Folder(folder.clone());
    let first = bring(
        &place,
        "home",
        "first",
        &mut Recorded::default(),
        |lander| files::land(&local, &review, &sink, &place, lander),
    );
    assert_eq!(first.brought.get("files"), Some(&501));
    let copied = files_under(&folder);
    assert_eq!(copied.len(), 501);
    assert!(copied.contains(&"site/index.html".to_owned()), "{copied:?}");
    assert_eq!(
        std::fs::read_to_string(folder.join("Documents/3/1/note-10.txt")).unwrap(),
        "note 10\n"
    );

    // Starting again finds everything there; a file lost on the way comes again.
    std::fs::remove_file(folder.join("Documents/3/1/note-10.txt")).unwrap();
    let second = bring(
        &place,
        "home",
        "second",
        &mut Recorded::default(),
        |lander| files::land(&local, &review, &sink, &place, lander),
    );
    assert_eq!(second.brought.get("files"), Some(&1));
    assert_eq!(second.already_there, 500);

    // Undo of the first: what it wrote goes, a file the person changed since stays, and what
    // the second brought stays.
    // The edit has exactly the original byte count.
    std::fs::write(folder.join("Documents/0/0/note-0.txt"), "edited\n").unwrap();
    std::fs::write(folder.join("mine.txt"), "the person's own").unwrap();
    let removed = files::undo_written(&place, "home", "first").unwrap();
    assert_eq!(removed, Some(499));
    let left = files_under(&folder);
    assert_eq!(
        left,
        [
            "Documents/0/0/note-0.txt",
            "Documents/3/1/note-10.txt",
            "mine.txt"
        ]
    );
    assert!(
        !folder.join("site").exists(),
        "a folder the undo emptied goes"
    );
    assert_eq!(files::undo_written(&place, "home", "first").unwrap(), None);
}

fn import_documents(
    place: &Place,
    local: &files::Local,
    review: &Review,
    folder: &Path,
    id: &str,
) -> Result<Journal> {
    let sink = Sink::Folder(folder.to_owned());
    land_as(
        place,
        "home",
        &Invocation {
            id: id.into(),
            title: "Import".into(),
        },
        &mut Recorded::default(),
        &mut Told::default(),
        |lander| files::land(local, review, &sink, place, lander),
    )
}

#[test]
fn stopping_during_the_last_file_leaves_a_clean_retry() {
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Interrupted {
        local: files::Local,
        stop: Arc<AtomicBool>,
    }

    impl files::Tree for Interrupted {
        fn files(&self, key: &str) -> Result<(Vec<files::Entry>, Vec<super::state::Problem>)> {
            self.local.files(key)
        }

        fn write_to(&self, entry: &files::Entry, to: &mut dyn std::io::Write) -> Result<()> {
            if entry.path.starts_with("Projects/") {
                return self.local.write_to(entry, to);
            }
            to.write_all(b"note")?;
            self.stop.store(true, Ordering::Relaxed);
            let error = tilo_test_env::wait_for("the copy to stop accepting bytes", || {
                to.write_all(b".").err()
            });
            Err(error.into())
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let place = Place::at(&dir.path().join("state"));
    let folder = dir.path().join("Acme");
    let review = chosen("home", &["Projects", "Documents"], 1);
    let mut told = Told::default();
    let tree = Interrupted {
        local: files::Local {
            home: home_with(dir.path(), 1),
        },
        stop: told.stop.clone(),
    };
    // One project is already in the workspace. The other arrives before
    // stopping in Documents. Only the latter two files belong to this run.
    let existing = "Projects/mine.txt";
    std::fs::create_dir_all(folder.join("Projects")).unwrap();
    for root in [&folder, &tree.local.home] {
        std::fs::write(root.join(existing), "mine").unwrap();
    }
    let begin = || {
        super::begin(
            &place,
            "home",
            &mut place.journal("home").unwrap(),
            "Import".into(),
        )
        .unwrap()
    };
    let first = begin();
    let stopped = land_as(
        &place,
        "home",
        &first,
        &mut Recorded::default(),
        &mut told,
        |lander| {
            files::land(
                &tree,
                &review,
                &Sink::Folder(folder.clone()),
                &place,
                lander,
            )
        },
    );
    assert!(stopped.unwrap_err().is::<super::Stopped>());
    assert_eq!(files_under(&folder), [existing, "Projects/site/index.html"]);
    let partial = place.journal("home").unwrap();
    assert_eq!(partial.brought.get("files"), Some(&1));
    assert_eq!(partial.already_there, 1);
    let resumed = begin();
    assert_eq!(resumed.id, first.id);
    let retry = import_documents(&place, &tree.local, &review, &folder, &resumed.id).unwrap();
    assert_eq!(retry.brought.get("files"), Some(&2));
    assert_eq!(retry.already_there, 1);
    assert_eq!(
        std::fs::read(folder.join("Documents/0/0/note-0.txt")).unwrap(),
        b"note 0\n"
    );
    assert_eq!(
        files::undo_written(&place, "home", &first.id).unwrap(),
        Some(2)
    );
    assert_eq!(files_under(&folder), [existing]);
}

#[test]
fn a_conflict_preserves_both_versions_and_a_retry_brings_only_the_missing_files() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_with(dir.path(), 3);
    let local = files::Local { home: home.clone() };
    let place = Place::at(&dir.path().join("state"));
    let folder = dir.path().join("workspace");
    let review = chosen("home", &["Documents"], 3);
    let run = |id: &str| import_documents(&place, &local, &review, &folder, id);
    let conflicts = [
        ("Documents/0/0/note-0.txt", "mine 0\n"),
        ("Documents/1/1/note-1.txt", "longer text"),
    ];
    for (name, text) in conflicts {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    assert!(run("first").is_err());
    let journal = place.journal("home").unwrap();
    assert_eq!(journal.failed.len(), 2);
    assert_eq!(journal.already_there, 0);
    assert_eq!(journal.brought.get("files"), Some(&1));
    for (name, text) in conflicts {
        let path = folder.join(name);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        std::fs::rename(&path, path.with_extension("mine")).unwrap();
    }
    let retry = run("retry").unwrap();
    assert_eq!(retry.already_there, 1);
    assert_eq!(retry.brought.get("files"), Some(&2));
    for (name, _) in conflicts {
        assert_eq!(
            std::fs::read(folder.join(name)).unwrap(),
            std::fs::read(home.join(name)).unwrap()
        );
    }
}

#[cfg(unix)]
#[test]
fn a_folder_link_cannot_redirect_copy_or_undo() {
    let dir = tempfile::tempdir().unwrap();
    let local = files::Local {
        home: home_with(dir.path(), 1),
    };
    let place = Place::at(&dir.path().join("state"));
    let folder = dir.path().join("workspace");
    let review = chosen("home", &["Documents"], 1);
    let run = |id: &str| import_documents(&place, &local, &review, &folder, id);
    run("first").unwrap();
    let elsewhere = dir.path().join("elsewhere");
    let docs = folder.join("Documents");
    std::fs::rename(&docs, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &docs).unwrap();
    assert_eq!(
        files::undo_written(&place, "home", "first").unwrap(),
        Some(0)
    );
    assert_eq!(files_under(&elsewhere), ["0/0/note-0.txt"]);
    std::fs::create_dir_all(local.home.join("Documents/new")).unwrap();
    std::fs::write(local.home.join("Documents/new/file"), "new").unwrap();
    assert!(run("second").is_err());
    assert!(!elsewhere.join("new").exists());
}

#[test]
fn a_size_only_undo_record_keeps_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let place = Place::at(&dir.path().join("state"));
    let path = dir.path().join("notes");
    std::fs::write(&path, "mine").unwrap();
    place
        .keep_field(
            "home",
            "written-old",
            &serde_json::json!({
                "root": dir.path(), "files": [[4, path]]
            }),
        )
        .unwrap();
    assert_eq!(files::undo_written(&place, "home", "old").unwrap(), Some(0));
    assert_eq!(std::fs::read(path).unwrap(), b"mine");
}

#[cfg(unix)]
#[test]
fn an_unrepresentable_name_cannot_be_mistaken_for_its_lossy_spelling() {
    use files::Tree as _;
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    let docs = home.join("Documents");
    std::fs::create_dir(&docs).unwrap();
    std::fs::write(docs.join(std::ffi::OsStr::from_bytes(b"a\xff")), "one").unwrap();
    std::fs::write(docs.join("a�"), "two").unwrap();
    let (found, unread) = files::Local { home }.files("Documents").unwrap();
    assert_eq!(unread.len(), 1);
    assert_eq!(found.len(), 1);
    assert_eq!(std::fs::read(&found[0].id).unwrap(), b"two");
}

#[test]
fn without_a_folder_here_the_files_go_up_and_into_the_tree_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_with(dir.path(), 12);
    let place = Place::at(&dir.path().join("state"));
    let local = files::Local { home };
    let review = chosen("home", &["Documents"], 12);
    let mut workspace = Recorded::default();
    let journal = bring(&place, "home", "first", &mut workspace, |lander| {
        files::land(
            &local,
            &review,
            &Sink::Upload(String::new()),
            &place,
            lander,
        )
    });
    assert_eq!(journal.brought.get("files"), Some(&12));
    let opens: Vec<&Value> = workspace
        .actions
        .iter()
        .filter(|(_, action, _)| action == "files#open")
        .map(|(_, _, args)| args)
        .collect();
    assert_eq!(opens.len(), 1, "one step puts the folder in the tree");
    let list: Vec<Value> = serde_json::from_slice(workspace.puts.last().unwrap()).unwrap();
    assert_eq!(list.len(), 12);
    assert!(
        list.iter()
            .any(|file| file["dir"] == "Documents/3/1" && file["name"] == "note-10.txt"),
        "{list:?}"
    );
    assert_eq!(
        opens[0]["files"],
        format!(
            "tilo.content:{}",
            blake3::hash(workspace.puts.last().unwrap()).to_hex()
        )
    );
}

/// The line a folder migration ends with: its files, the size through the toolkit's one size
/// formatter (decimal units, rounded down) and the rate through the same toolkit.
#[test]
fn the_transfer_line_reads_its_size_and_rate_through_the_shared_formatter() {
    let dir = tempfile::tempdir().unwrap();
    let home = home_with(dir.path(), 3);
    // 999,978 B of file beside the three 7 B notes: 999,999 B together, a fraction under a
    // megabyte, which reads `999.9 kB`: a size never reads as more than it is.
    std::fs::write(home.join("Documents/big.bin"), vec![0_u8; 999_978]).unwrap();
    let place = Place::at(&dir.path().join("state"));
    let local = files::Local { home };
    let review = chosen("home", &["Documents"], 4);
    let mut workspace = Recorded::default();
    let mut told = Told {
        yes: true,
        ..Told::default()
    };
    land_as(
        &place,
        "home",
        &Invocation {
            id: "first".into(),
            title: "Bring files".into(),
        },
        &mut workspace,
        &mut told,
        |lander| {
            files::land(
                &local,
                &review,
                &Sink::Upload(String::new()),
                &place,
                lander,
            )
        },
    )
    .unwrap();
    let line = told
        .lines
        .iter()
        .find(|line| line.contains(" files, "))
        .expect("the transfer line");
    assert!(line.starts_with("4 files, 999.9 kB in "), "{line}");
    assert!(
        line.ends_with("B/s)"),
        "the rate reads through the one formatter: {line}"
    );
}

/// A folder's counted line reads its size through the toolkit's one formatter, rounded down so
/// what a person has never reads as more than it is (`999,999 B` and `999,940 B` read `999.9 kB`,
/// never `1 MB`), and whole bytes and megabytes read as before.
#[test]
fn a_counted_folder_reads_its_size_through_the_one_formatter() {
    for (bytes, want) in [
        (0_usize, "files, 0 B"),
        (1_500_000, "files, 1.5 MB"),
        (999_940, "files, 999.9 kB"),
        (999_999, "files, 999.9 kB"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(home.join("Documents")).unwrap();
        if bytes > 0 {
            std::fs::write(home.join("Documents/big.bin"), vec![0_u8; bytes]).unwrap();
        }
        let documents = files::item(&home, "Documents", "Documents", true);
        assert_eq!(documents.count, usize::from(bytes > 0), "bytes={bytes}");
        assert_eq!(documents.counts, want, "bytes={bytes}");
    }
}

#[test]
fn a_webdav_drive_comes_over_through_the_provider_files_mounts_it_with() {
    use cloud_source_dav::fake::{FakeDav, PASSWORD, USER};
    let server = FakeDav::nextcloud();
    for (path, body) in [
        ("Photos/2026/beach.jpg", "jpeg"),
        ("Photos/2026/hill.jpg", "jpeg too"),
        ("Notes/todo.md", "- [ ] move"),
    ] {
        server.put(path, body.as_bytes());
    }
    let mut account = accounts::Account::new("nc", accounts::cloud_types::NEXTCLOUD);
    account.config = server.account_config();
    account.config["use_files"] = true.into();
    let source = clouds::open_with(
        &account,
        Arc::new(cloud_source::StaticCredential(
            cloud_source::Credential::Basic {
                username: USER.into(),
                password: zeroize::Zeroizing::new(PASSWORD.into()),
            },
        )),
    )
    .unwrap();
    let named = registry::named("nextcloud").unwrap();
    let photos = key_named(&*source, "Photos");
    let drive = clouds::Drive::of(source, named).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let place = Place::at(&dir.path().join("state"));
    let folder = dir.path().join("Acme/Nextcloud");
    let review = chosen("nextcloud", &[photos.as_str()], 2);
    let journal = bring(
        &place,
        "nextcloud",
        "first",
        &mut Recorded::default(),
        |lander| {
            files::land(
                &drive,
                &review,
                &Sink::Folder(folder.clone()),
                &place,
                lander,
            )
        },
    );
    assert_eq!(journal.brought.get("files"), Some(&2));
    assert_eq!(
        files_under(&folder),
        ["Photos/2026/beach.jpg", "Photos/2026/hill.jpg"]
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("Photos/2026/hill.jpg")).unwrap(),
        "jpeg too"
    );
}

#[test]
fn a_google_doc_comes_over_as_the_office_file_drive_exports() {
    use cloud_source_gdrive::fake::{FakeDrive, SOURCE_TOKEN};
    let server = FakeDrive::start();
    let root = server.root_id();
    let budget = server.put_file(&root, "budget.csv", b"a,b\n1,2\n");
    let plan = server.put_native(&root, "Plan", "application/vnd.google-apps.document");
    let mut account = accounts::Account::new("drive", accounts::cloud_types::GOOGLE_DRIVE);
    account.config = serde_json::json!({
        accounts::cloud_types::MOUNT_CONFIG_KEY: server.config(),
    });
    let source = clouds::open_with(
        &account,
        Arc::new(cloud_source::StaticCredential(
            cloud_source::Credential::Bearer {
                token: zeroize::Zeroizing::new(SOURCE_TOKEN.into()),
                expires: None,
            },
        )),
    )
    .unwrap();
    let drive = clouds::Drive::of(source, registry::named("gdrive").unwrap()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let place = Place::at(&dir.path().join("state"));
    let folder = dir.path().join("Acme/Google Drive");
    let review = chosen("gdrive", &[budget.as_str(), plan.as_str()], 1);
    bring(
        &place,
        "gdrive",
        "first",
        &mut Recorded::default(),
        |lander| {
            files::land(
                &drive,
                &review,
                &Sink::Folder(folder.clone()),
                &place,
                lander,
            )
        },
    );
    assert_eq!(files_under(&folder), ["Plan.docx", "budget.csv"]);
    assert_eq!(
        std::fs::read(folder.join("budget.csv")).unwrap(),
        b"a,b\n1,2\n"
    );
    // A native document's listing has no Office export size. Undo recognises the
    // bytes actually written, even though that size was unknown at review time.
    assert_eq!(
        files::undo_written(&place, "gdrive", "first").unwrap(),
        Some(2)
    );
    assert!(files_under(&folder).is_empty());
}

/// The key of the item named `name` at the top of `source`.
fn key_named(source: &dyn cloud_source::CloudSource, name: &str) -> String {
    source
        .list(&source.root())
        .unwrap()
        .into_iter()
        .find(|item| item.name == name)
        .map_or_else(
            || panic!("the drive holds no {name}"),
            |item| item.id.as_str().to_owned(),
        )
}

/// A Nextcloud drive holding `files`, read as the connected account `account`.
fn nextcloud(account: &str, files: &[(&str, &str)]) -> cloud_source_dav::fake::FakeDav {
    use cloud_source_dav::fake::{FakeDav, PASSWORD, USER};
    let server = FakeDav::nextcloud();
    for (path, body) in files {
        server.put(path, body.as_bytes());
    }
    let mut kept = accounts::Account::new(account, accounts::cloud_types::NEXTCLOUD);
    kept.config = server.account_config();
    kept.config["use_files"] = true.into();
    let source = clouds::open_with(
        &kept,
        Arc::new(cloud_source::StaticCredential(
            cloud_source::Credential::Basic {
                username: USER.into(),
                password: zeroize::Zeroizing::new(PASSWORD.into()),
            },
        )),
    )
    .unwrap();
    clouds::FAKES
        .lock()
        .unwrap()
        .insert(account.to_owned(), source);
    server
}

/// The keys and names a review's page lists.
fn listed(page: &Value) -> Vec<(String, String)> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["key"].as_str().unwrap().to_owned(),
                item["name"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn key_of(page: &Value, name: &str) -> String {
    listed(page)
        .into_iter()
        .find(|(_, named)| named == name)
        .map_or_else(|| panic!("{name} is not listed: {page}"), |(key, _)| key)
}

#[test]
fn cloud_review_shows_unchosen_files_and_never_transfers_choices_between_accounts() {
    let _work = nextcloud(
        "nc-work",
        &[("Notes/todo.md", "work"), ("budget.txt", "private")],
    );
    let _home = nextcloud("nc-home", &[("Notes/todo.md", "home")]);
    let dir = tempfile::tempdir().unwrap();
    let place = Place::at(&dir.path().join("state"));
    let named = registry::named("nextcloud").unwrap();
    super::tests::test_env::with_cx(&place, dir.path(), |cx| {
        let review = |account, cursor| {
            clouds::review(
                cx,
                named,
                clouds::Page {
                    account,
                    cursor,
                    ..Default::default()
                },
            )
        };
        let top = review(Some("nc-work"), None).unwrap();
        let kept = || place.review(named.key).unwrap().unwrap();
        let offered = kept();
        assert_eq!(offered.items.len(), 2);
        assert!(offered.chosen().is_empty());
        let notes = key_of(&top, "Notes");
        assert_eq!(offered.items[0].key, notes);
        clouds::choose(cx, named, std::slice::from_ref(&notes), false, true).unwrap();
        assert!(review(Some("nc-home"), Some("invalid")).is_err());
        review(None, None).unwrap();
        let work = kept();
        assert_eq!(work.chosen()[0].key, notes);
        assert_eq!(work.items.len(), 2);

        let home = review(Some("nc-home"), None).unwrap();
        assert_eq!(key_of(&home, "Notes"), notes);
        assert_eq!(kept().items.len(), 1);
        assert!(kept().chosen().is_empty());
        assert_eq!(kept().handle, "nc-home");
        assert_eq!(home["chosen"], serde_json::json!([]));

        // A caller holding the old review cannot use its keys on the new drive.
        let dest = dir.path().join("landing");
        let result = land_as(
            &place,
            named.key,
            &Invocation {
                id: "stale".into(),
                title: "Bring files".into(),
            },
            &mut Recorded::default(),
            &mut Told::default(),
            |lander| clouds::land(cx, named, &work, &Sink::Folder(dest.clone()), lander),
        );
        assert!(result.is_err());
        assert!(!dest.exists());
    });
}

#[test]
fn a_drive_is_reviewed_a_folder_and_a_page_at_a_time() {
    let _server = nextcloud(
        "nc-pages",
        &[
            ("readme.txt", "hello"),
            ("Notes/todo.md", "- [ ] move"),
            ("Photos/2026/a.jpg", "a"),
            ("Photos/2026/b.jpg", "b"),
            ("Photos/2026/c.jpg", "c"),
            ("Photos/2026/d.jpg", "d"),
            ("Photos/2026/e.jpg", "e"),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    let place = Place::at(&dir.path().join("state"));
    let named = registry::named("nextcloud").unwrap();
    super::tests::test_env::with_cx(&place, dir.path(), |cx| {
        let page = |within: Option<&str>, cursor: Option<&str>, limit: Option<usize>| {
            clouds::review(
                cx,
                named,
                clouds::Page {
                    account: Some("nc-pages"),
                    within,
                    cursor,
                    limit,
                },
            )
            .unwrap()
        };
        let top = page(None, None, None);
        let titles: Vec<String> = listed(&top).into_iter().map(|(_, name)| name).collect();
        assert_eq!(titles, ["Notes", "Photos", "readme.txt"], "folders first");
        assert_eq!(top["path"].as_array().unwrap().len(), 1, "{top}");
        assert_eq!(top["path"][0]["name"], named.title);
        assert_eq!(top["items"][2]["kind"], "file");
        assert_eq!(top["items"][2]["size"], 5);
        assert!(top["next"].is_null());

        let photos = page(Some(&key_of(&top, "Photos")), None, None);
        let year = key_of(&photos, "2026");
        let crumbs: Vec<&str> = photos["path"]
            .as_array()
            .unwrap()
            .iter()
            .map(|crumb| crumb["name"].as_str().unwrap())
            .collect();
        assert_eq!(crumbs, [named.title, "Photos"]);

        let mut seen = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let at = page(Some(&year), cursor.as_deref(), Some(2));
            assert!(listed(&at).len() <= 2, "{at}");
            seen.extend(listed(&at).into_iter().map(|(_, name)| name));
            match at["next"].as_str() {
                Some(next) => cursor = Some(next.to_owned()),
                None => break,
            }
        }
        assert_eq!(seen, ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"]);
        let refused = clouds::review(
            cx,
            named,
            clouds::Page {
                cursor: Some("later"),
                ..clouds::Page::default()
            },
        );
        assert!(refused.is_err(), "a cursor no page answered is refused");
    });
}

#[test]
fn a_nested_choice_lands_in_its_destination_and_a_second_start_copies_only_what_failed() {
    let _server = nextcloud(
        "nc-choice",
        &[
            ("readme.txt", "hello"),
            ("Notes/todo.md", "- [ ] move"),
            ("Photos/2026/beach.jpg", "jpeg"),
            ("Photos/2026/hill.jpg", "jpeg too"),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    let place = Place::at(&dir.path().join("state"));
    let named = registry::named("nextcloud").unwrap();
    let workspace = dir.path().join("Acme");
    let landing = workspace.join("Trips/Imported");
    super::tests::test_env::with_cx(&place, dir.path(), |cx| {
        let page = |within: Option<&str>| {
            clouds::review(
                cx,
                named,
                clouds::Page {
                    account: Some("nc-choice"),
                    within,
                    ..clouds::Page::default()
                },
            )
            .unwrap()
        };
        let top = page(None);
        let notes = key_of(&top, "Notes");
        let year = key_of(&page(Some(&key_of(&top, "Photos"))), "2026");
        let hill = key_of(&page(Some(&year)), "hill.jpg");
        let chosen =
            clouds::choose(cx, named, &[notes.clone(), hill.clone()], false, true).unwrap();
        assert_eq!(
            chosen["chosen"],
            serde_json::json!([notes.as_str(), hill.as_str()])
        );
        let destination = clouds::destination(named, Some("/Trips/Imported/")).unwrap();
        assert_eq!(destination, "Trips/Imported");
        assert!(clouds::destination(named, Some("Trips/../..")).is_err());
        clouds::keep_destination(&place, named, &destination).unwrap();

        // The hill cannot be written where it goes: it fails alone, and the notes come over.
        std::fs::create_dir_all(landing.join("hill.jpg/in-the-way")).unwrap();
        let review = place.review("nextcloud").unwrap().unwrap();
        let land = |id: &str| {
            let mut told = Told::default();
            land_as(
                &place,
                "nextcloud",
                &Invocation {
                    id: id.into(),
                    title: "Bring files".into(),
                },
                &mut Recorded::default(),
                &mut told,
                |lander| {
                    clouds::land(
                        cx,
                        named,
                        &review,
                        &Sink::Folder(workspace.join(named.title)),
                        lander,
                    )
                },
            )
        };
        assert!(land("first").is_err());
        let journal = place.journal("nextcloud").unwrap();
        assert_eq!(journal.destination.as_deref(), Some("Trips/Imported"));
        assert_eq!(journal.failed.len(), 1, "{:?}", journal.failed);
        assert_eq!(journal.failed[0].key, hill);
        assert_eq!(journal.failed[0].name, "hill.jpg");
        assert_eq!(files_under(&landing), ["Notes/todo.md"]);

        std::fs::remove_dir_all(landing.join("hill.jpg")).unwrap();
        let again = land("second").unwrap();
        assert_eq!(
            again.brought.get("files"),
            Some(&1),
            "only the hill is copied"
        );
        assert_eq!(again.already_there, 1, "the notes are there already");
        assert!(again.failed.is_empty());
        assert_eq!(files_under(&landing), ["Notes/todo.md", "hill.jpg"]);
        assert!(
            !workspace.join(named.title).exists(),
            "nothing lands in the folder named after the drive"
        );
    });
}
