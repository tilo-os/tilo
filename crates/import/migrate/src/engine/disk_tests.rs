//! A Windows system left on a disk, read with nothing of it running: the person's folders, the
//! folders Windows keeps elsewhere, and a browser's bookmarks and history reach the workspace as
//! a running computer's do, and what Windows locks to its own sign-in is said, not guessed at.

use std::path::Path;

use super::Source as _;
use super::disk::Disk;
use super::files::Sink;
use super::registry;
use super::state::Place;
use super::tests::test_env::{Recorded, Told, land_as, with_cx};
use super::writer::Invocation;

/// One run of what `review` chose, as `start` makes it, its files copied into `into`: what the
/// workspace was asked, and the journal the run left.
fn landed(
    place: &Place,
    here: &Path,
    review: &super::state::Review,
    into: &Path,
) -> (Recorded, super::state::Journal) {
    let row = registry::named("disk").unwrap();
    let mut workspace = Recorded::default();
    let invocation = Invocation {
        id: "run-disk".into(),
        title: Disk.summary(row, review),
    };
    let journal = land_as(
        place,
        row.key,
        &invocation,
        &mut workspace,
        &mut Told::default(),
        |lander| {
            with_cx(place, here, |cx| {
                Disk.land(
                    cx,
                    row,
                    review,
                    Some(&Sink::Folder(into.to_path_buf())),
                    lander,
                )
            })
        },
    )
    .unwrap();
    (workspace, journal)
}

/// Chrome's bookmarks and history reached Browser, one import each, and no password was saved.
fn browser_data_came_over(workspace: &Recorded) {
    let called = |action: &str| -> Vec<String> {
        workspace
            .of(action)
            .into_iter()
            .map(|args| args["bundle"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    let bookmarks = called("browser#import_bookmarks");
    assert!(
        bookmarks.len() == 1 && bookmarks[0].contains("https://example.org/kept"),
        "{bookmarks:?}"
    );
    let history = called("browser#import_history");
    assert!(
        history.len() == 1 && history[0].contains("https://example.org/visited"),
        "{history:?}"
    );
    assert!(workspace.of("workspace/vault#add").is_empty());
}

#[test]
fn a_windows_disk_brings_its_folders_and_browser_data_over_offline() {
    let dir = tempfile::tempdir().unwrap();
    let disk = dir.path().join("disk");
    crate::old_system::fixture::write_windows_disk(&disk);
    let place = Place::at(&dir.path().join("state"));
    let row = registry::named("disk").unwrap();
    let here = dir.path().join("here");
    std::fs::create_dir_all(&here).unwrap();

    // The top of the system is named; its one person's home is read.
    let mut review = with_cx(&place, &here, |cx| {
        Disk.review(cx, row, Some(disk.to_str().unwrap())).unwrap()
    });
    assert_eq!(review.handle, disk.join("Users/ada").display().to_string());
    let title = |key: &str| {
        review
            .items
            .iter()
            .find(|item| item.key == key)
            .map(|item| (item.title.clone(), item.chosen))
    };
    let at = |path: &str| disk.join("Users/ada").join(path).display().to_string();
    assert_eq!(title(&at("Documents")), Some(("Documents".into(), true)));
    assert_eq!(title(&at("Pictures")), Some(("Pictures".into(), true)));
    assert_eq!(
        title(&at("Documents/Outlook Files")),
        Some(("Outlook archives".into(), false))
    );
    assert_eq!(
        title(&at("OneDrive")),
        Some(("OneDrive (OneDrive)".into(), false)),
        "listed once, as what Windows keeps it as: {review:#?}"
    );
    assert!(
        !review.items.iter().any(|item| item.key.contains("AppData")),
        "the system's own folders are not the person's: {review:#?}"
    );
    // Chrome's passwords are Windows' to open: the review says so in one line, which the
    // migration started on Windows answers.
    assert_eq!(
        review.live,
        [
            "Windows keeps Google Chrome's saved passwords locked to its own sign-in: start the \
          migration on Windows while it runs to bring them"
        ],
        "{review:#?}"
    );
    assert!(
        !review
            .unreadable
            .iter()
            .any(|why| why.contains("passwords")),
        "{:?}",
        review.unreadable
    );
    let chrome = "browsers:google-chrome/Default";
    assert!(review.items.iter().any(|item| item.key == chrome));

    // The person takes the familiar folders, OneDrive and Chrome's bookmarks and history.
    review
        .choose(
            &[
                at("OneDrive"),
                format!("{chrome}/bookmarks"),
                format!("{chrome}/history"),
            ],
            true,
            false,
        )
        .unwrap();
    place.keep_review(&review).unwrap();
    assert!(
        Disk.acts(&review),
        "browser data is landed by Browser's actions"
    );

    let into = dir.path().join("workspace");
    std::fs::create_dir_all(&into).unwrap();
    let (workspace, journal) = landed(&place, &here, &review, &into);

    for (path, bytes) in [
        ("Documents/Taxes/2025.pdf", &b"taxes"[..]),
        ("Pictures/cat.jpg", b"cat"),
        ("Desktop/todo.txt", b"todo"),
        ("OneDrive/notes.txt", b"notes"),
    ] {
        assert_eq!(
            std::fs::read(into.join(path)).unwrap_or_default(),
            bytes,
            "{path} came over"
        );
    }
    assert!(
        !into.join("Outlook Files").exists(),
        "what was not chosen stays"
    );
    browser_data_came_over(&workspace);
    // Five files (the archive inside Documents with it) and one import each of bookmarks and
    // history.
    let landed = with_cx(&place, &here, |cx| Disk.landed(cx, row, &journal).unwrap());
    assert_eq!(landed, 7, "{journal:#?}");
}

#[test]
fn a_disk_with_several_peoples_homes_asks_which() {
    let dir = tempfile::tempdir().unwrap();
    let disk = dir.path().join("disk");
    crate::old_system::fixture::write_windows_disk(&disk);
    std::fs::create_dir_all(disk.join("Users/bea/Documents")).unwrap();
    let place = Place::at(&dir.path().join("state"));
    let row = registry::named("disk").unwrap();
    let refused = with_cx(&place, dir.path(), |cx| {
        Disk.review(cx, row, Some(disk.to_str().unwrap()))
            .unwrap_err()
            .to_string()
    });
    assert!(
        refused.contains("Users/ada") && refused.contains("Users/bea"),
        "{refused}"
    );
    // Named by their home, Bea's is read, and kept for the steps after.
    let bea = disk.join("Users/bea");
    with_cx(&place, dir.path(), |cx| {
        Disk.review(cx, row, Some(bea.to_str().unwrap())).unwrap();
        assert_eq!(
            Disk.review(cx, row, None).unwrap().handle,
            bea.display().to_string()
        );
    });
}

/// A Linux left on a disk brings what a running one does: the person's settings and hidden files
/// (its caches left out) into Home settings, the accounts it was signed in to, and its Flatpak
/// apps, which the Store gets again where it has them; those it has none of are said by name.
#[test]
fn a_linux_disk_brings_its_settings_accounts_and_apps_over_offline() {
    let dir = tempfile::tempdir().unwrap();
    let disk = dir.path().join("disk");
    crate::old_system::fixture::write_linux_disk(&disk);
    let place = Place::at(&dir.path().join("state"));
    let row = registry::named("disk").unwrap();
    let here = dir.path().join("here");
    std::fs::create_dir_all(&here).unwrap();

    let mut review = with_cx(&place, &here, |cx| {
        Disk.review(cx, row, Some(disk.to_str().unwrap())).unwrap()
    });
    let keys: Vec<&str> = review.items.iter().map(|item| item.key.as_str()).collect();
    for wanted in [
        "settings:.bashrc",
        "settings:.config",
        "flatpaks:org.videolan.VLC",
    ] {
        assert!(keys.contains(&wanted), "{wanted} is offered: {keys:?}");
    }
    assert!(
        !keys.contains(&"settings:.cache"),
        "a cache is no setting: {keys:?}"
    );
    let title = |key: &str| {
        review
            .items
            .iter()
            .find(|item| item.key == key)
            .map(|item| item.title.clone())
    };
    assert_eq!(title("flatpaks:org.videolan.VLC").as_deref(), Some("VLC"));
    assert_eq!(
        title("flatpaks:com.example.Gone").as_deref(),
        Some("com.example.Gone"),
        "the system's apps are the person's too"
    );
    let account = review
        .items
        .iter()
        .find(|item| item.key.starts_with("accounts:"))
        .expect("rclone's server is offered");
    assert!(account.title.contains("dav.example.org"), "{account:?}");
    assert!(
        review
            .chosen()
            .iter()
            .all(|item| !item.key.starts_with("settings:")),
        "settings hold keys: nothing of them is chosen until the person chooses"
    );

    review
        .choose(
            &[
                "settings:.bashrc".to_owned(),
                "settings:.config".to_owned(),
                "flatpaks:org.videolan.VLC".to_owned(),
                "flatpaks:com.example.Gone".to_owned(),
            ],
            true,
            true,
        )
        .unwrap();
    place.keep_review(&review).unwrap();
    assert!(Disk.acts(&review), "the Store gets the apps");
    assert_eq!(Disk.files_under(row, &review), Some(""));
    let into = dir.path().join("workspace");
    std::fs::create_dir_all(&into).unwrap();
    let (workspace, journal) = landed(&place, &here, &review, &into);
    assert_eq!(
        std::fs::read(into.join("Home settings/.config/app/settings.ini")).unwrap(),
        b"x=1\n"
    );
    assert_eq!(
        std::fs::read(into.join("Home settings/.bashrc")).unwrap(),
        b"alias l=ls\n"
    );
    let asked = workspace.of("store#get_flatpaks");
    assert_eq!(
        asked.len(),
        1,
        "one ask of the Store: {:?}",
        workspace.actions
    );
    assert_eq!(
        asked[0]["ids"],
        serde_json::json!(["com.example.Gone", "org.videolan.VLC"])
    );
    assert_eq!(
        journal.brought.get("apps"),
        Some(&1),
        "the app the Store has none of is not counted: {journal:#?}"
    );
}
