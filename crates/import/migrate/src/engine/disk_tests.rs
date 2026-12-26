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

/// One run of what `review` chose, as `start` makes it, its files copied into `into`: what the
/// workspace was asked, and the journal the run left.
fn landed(
    place: &Place,
    here: &Path,
    review: &super::state::Review,
    into: &Path,
) -> anyhow::Result<(Recorded, super::state::Journal)> {
    let row = registry::named("disk").unwrap();
    let mut workspace = Recorded::default();
    // As in setup, only a stopped or interrupted run keeps its History id.
    let invocation = super::begin(
        place,
        row.key,
        &mut place.journal(row.key)?,
        Disk.summary(row, review),
    )?;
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
    )?;
    Ok((workspace, journal))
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
    let (workspace, journal) = landed(&place, &here, &review, &into).unwrap();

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
    assert!(!into.join("Documents/Outlook Files/archive.pst").exists());
    // Four files and one import each of bookmarks and history.
    let landed = with_cx(&place, &here, |cx| Disk.landed(cx, row, &journal).unwrap());
    assert_eq!(landed, 6, "{journal:#?}");
}

#[test]
fn an_archive_under_documents_has_its_own_choice_even_on_retry() {
    let dir = tempfile::tempdir().unwrap();
    let disk = dir.path().join("disk");
    crate::old_system::fixture::write_windows_disk(&disk);
    let here = dir.path().join("here");
    let into = dir.path().join("workspace");
    std::fs::create_dir_all(&here).unwrap();
    std::fs::create_dir_all(&into).unwrap();
    let place = Place::at(&dir.path().join("state"));
    let row = registry::named("disk").unwrap();
    let mut review = with_cx(&place, &here, |cx| {
        Disk.review(cx, row, disk.to_str()).unwrap()
    });
    let documents = disk.join("Users/ada/Documents");
    let archive = documents.join("Outlook Files").display().to_string();
    let target = into.join("Documents/Outlook Files/archive.pst");
    let docs = review
        .items
        .iter()
        .find(|i| i.title == "Documents")
        .unwrap();
    assert_eq!(docs.count, 1, "the archive has a separate count");
    review
        .choose(&[documents.display().to_string()], true, true)
        .unwrap();
    for _ in 0..2 {
        landed(&place, &here, &review, &into).unwrap();
        assert!(into.join("Documents/Taxes/2025.pdf").is_file());
        assert!(!target.exists());
    }
    review.choose(&[archive], true, false).unwrap();
    let (_, journal) = landed(&place, &here, &review, &into).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"pst");
    assert_eq!(
        journal.already_there, 1,
        "only the earlier document was skipped"
    );
    review.choose(&[], true, true).unwrap();
    assert!(review.chosen().is_empty());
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

#[test]
fn the_first_start_keeps_the_installers_system_and_offers_only_the_folders_carried() {
    use crate::old_system::{BROUGHT, BROUGHT_FROM, find};
    for (system, homes, familiar, extra) in [
        ("Windows", "Users", "Documents", "AppData"),
        ("macOS", "Users", "Movies", "Public"),
        ("Linux", "home", "Downloads", "snap"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path().join("here");
        let transfer = here.join(BROUGHT);
        let home = transfer.join(homes).join("Guest");
        for name in [familiar, extra] {
            std::fs::create_dir_all(home.join(name)).unwrap();
            std::fs::write(home.join(name).join("notes"), name).unwrap();
        }
        let marker = transfer.join(BROUGHT_FROM);
        std::fs::write(&marker, format!("{system}\n")).unwrap();
        let found = find(std::slice::from_ref(&transfer));
        assert_eq!(found.len(), 1);
        let place = Place::at(&dir.path().join("state"));
        let row = registry::named("disk").unwrap();
        let review = with_cx(&place, &here, |cx| {
            Disk.connect(
                cx,
                row,
                super::Connecting {
                    url: found[0].home.to_str(),
                    ..Default::default()
                },
            )
            .unwrap();
            let mut review = Disk.review(cx, row, None).unwrap();
            assert!(review.title.contains(system), "{}", review.title);
            assert!(review.live.is_empty());
            assert_eq!(review.items.len(), 2);
            assert_eq!(review.chosen().len(), 1);
            assert_eq!(review.chosen()[0].title, familiar);
            review
                .choose(&[home.join(extra).display().to_string()], true, true)
                .unwrap();
            place.keep_review(&review).unwrap();
            Disk.review(cx, row, None).unwrap()
        });
        let into = dir.path().join("workspace");
        std::fs::create_dir_all(&into).unwrap();
        landed(&place, &here, &review, &into).unwrap();
        assert_eq!(
            std::fs::read_to_string(into.join(extra).join("notes")).unwrap(),
            extra
        );
        assert!(!into.join(familiar).exists());
        std::fs::remove_file(marker).unwrap();
        assert!(landed(&place, &here, &review, &into).is_err());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn choosing_a_folder_never_selects_a_different_spelling_alongside_it() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    for name in ["Notes", "notes"] {
        std::fs::create_dir(home.join(name)).unwrap();
    }
    let mut review = super::disk::review_of(&crate::old_system::OldHome::at(home).unwrap(), "disk");
    let key = |name: &str| home.join(name).display().to_string();
    review.choose(&[key("Notes")], true, true).unwrap();
    assert!(review.choose(&[key("NOTES")], true, true).is_err());
    assert_eq!(review.chosen().len(), 1);
    assert_eq!(review.chosen()[0].title, "Notes");
}

#[test]
fn a_linux_drive_uses_its_own_folder_settings_and_keeps_nested_choices_separate() {
    let dir = tempfile::tempdir().unwrap();
    let disk = dir.path().join("disk");
    let home = disk.join("home/ada");
    for name in ["etc", "home/ada/.config"] {
        std::fs::create_dir_all(disk.join(name)).unwrap();
    }
    std::fs::write(disk.join("etc/os-release"), "NAME=Linux").unwrap();
    for folder in [
        "Documents",
        "Dokumente",
        "Desktop",
        "Downloads",
        "Work/Notes",
        "Work/Private",
    ] {
        std::fs::create_dir_all(home.join(folder)).unwrap();
        std::fs::write(home.join(folder).join("file"), folder).unwrap();
    }
    std::fs::write(
        home.join(".config/user-dirs.dirs"),
        r#"
XDG_DOCUMENTS_DIR="$HOME/Dokumente"
XDG_DESKTOP_DIR="$HOME/"
XDG_MUSIC_DIR="/home/ada/Work/Notes"
XDG_PICTURES_DIR="$HOME/Work/Notes"
XDG_VIDEOS_DIR="$HOME/../ada/Work/Private"
"#,
    )
    .unwrap();
    let place = Place::at(&dir.path().join("state"));
    let here = dir.path().join("here");
    let into = dir.path().join("workspace");
    std::fs::create_dir_all(&here).unwrap();
    std::fs::create_dir_all(&into).unwrap();
    let mut review = with_cx(&place, &here, |cx| {
        Disk.review(
            cx,
            registry::named("disk").unwrap(),
            Some(disk.to_str().unwrap()),
        )
        .unwrap()
    });
    let choices: Vec<_> = review
        .chosen()
        .into_iter()
        .map(|item| item.title.as_str())
        .collect();
    assert_eq!(choices, ["Dokumente", "Downloads", "Work/Notes"]);
    // A changed setting must not redirect a previously reviewed selection.
    std::fs::write(
        home.join(".config/user-dirs.dirs"),
        r#"XDG_MUSIC_DIR="$HOME/Work/Private""#,
    )
    .unwrap();
    for _ in 0..2 {
        landed(&place, &here, &review, &into).unwrap();
        for name in ["Dokumente", "Downloads", "Work/Notes"] {
            assert_eq!(
                std::fs::read_to_string(into.join(name).join("file")).unwrap(),
                name
            );
        }
        for skipped in ["Desktop", "Documents", "Work/Private", "Notes"] {
            assert!(!into.join(skipped).exists());
        }
    }
    review
        .items
        .iter_mut()
        .find(|item| item.title == "Work")
        .unwrap()
        .chosen = true;
    let (_, journal) = landed(&place, &here, &review, &into).unwrap();
    assert_eq!(journal.already_there, 3);
    assert!(into.join("Work/Private/file").is_file());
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
    let (workspace, journal) = landed(&place, &here, &review, &into).unwrap();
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

#[test]
fn same_named_books_in_different_profiles_are_chosen_and_resumed_separately() {
    let dir = tempfile::tempdir().unwrap();
    let disk = dir.path().join("disk");
    crate::old_system::fixture::write_windows_disk(&disk);
    let (index, first) = two_profiles(&disk.join("Users/ada"), &dir.path().join("second"));
    let place = Place::at(&dir.path().join("state"));
    let row = registry::named("disk").unwrap();
    let here = dir.path().join("here");
    let into = dir.path().join("into");
    let scan = || {
        with_cx(&place, &here, |cx| {
            Disk.review(cx, row, Some(disk.to_str().unwrap())).unwrap()
        })
    };
    let mut review = scan();
    let books: Vec<_> = review
        .items
        .iter()
        .filter(|item| item.kind == "contacts")
        .collect();
    assert_eq!(books.len(), 2);
    assert!(books.iter().all(|book| !book.chosen));
    let work = books
        .iter()
        .find(|book| book.title.contains("Work"))
        .unwrap()
        .key
        .clone();
    let personal = books
        .iter()
        .find(|book| book.title.contains("Default"))
        .unwrap()
        .key
        .clone();
    review.choose(&[work], true, true).unwrap();
    place.keep_review(&review).unwrap();
    let (workspace, _) = landed(&place, &here, &review, &into).unwrap();
    assert_eq!(workspace.of("contacts#import_vcard").len(), 1);
    assert!(workspace.of("calendar#import_ics").is_empty());
    assert!(workspace.added.is_empty());
    let work_cards = std::str::from_utf8(&workspace.puts[0]).unwrap();
    assert!(work_cards.contains("grace@example.org"));
    assert!(!work_cards.contains("ada@example.com"));

    let mut both = scan();
    assert_eq!(both.chosen().len(), 1);
    both.choose(&[personal], true, false).unwrap();
    let (more, _) = landed(&place, &here, &both, &into).unwrap();
    assert_eq!(more.of("contacts#import_vcard").len(), 1);
    assert!(
        std::str::from_utf8(&more.puts[0])
            .unwrap()
            .contains("ada@example.com")
    );
    let (again, _) = landed(&place, &here, &both, &into).unwrap();
    assert!(again.of("contacts#import_vcard").is_empty());

    std::fs::write(&index, first).unwrap();
    let error = landed(&place, &here, &review, &into).err().unwrap();
    assert!(error.to_string().contains("Thunderbird"));
    assert!(scan().chosen().is_empty());
    std::fs::write(index, [0xff]).unwrap();
    assert!(
        scan()
            .unreadable
            .iter()
            .any(|why| why.contains("Thunderbird"))
    );
}

fn two_profiles(home: &Path, second: &Path) -> (std::path::PathBuf, String) {
    crate::thunderbird::fixture::write_sample_profile(home);
    crate::thunderbird::fixture::write_sample_profile(second);
    let root = home.join("AppData/Roaming/Thunderbird");
    std::fs::create_dir_all(root.parent().unwrap()).unwrap();
    std::fs::rename(home.join(".thunderbird"), &root).unwrap();
    rusqlite::Connection::open(second.join(".thunderbird/fx8r2l9p.default-release/abook.sqlite"))
        .unwrap()
        .execute("DELETE FROM cards WHERE uid = 'ada-lovelace'", [])
        .unwrap();
    std::fs::rename(
        second.join(".thunderbird/fx8r2l9p.default-release"),
        root.join("work.default"),
    )
    .unwrap();
    let index = root.join("profiles.ini");
    let first = std::fs::read_to_string(&index).unwrap();
    std::fs::write(
        &index,
        format!("{first}\n[Profile1]\nName=Work\nIsRelative=1\nPath=work.default\n"),
    )
    .unwrap();

    (index, first)
}

#[test]
fn automatic_discovery_never_chooses_between_people_or_identical_drives() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first/Backup");
    let second = dir.path().join("second/Backup");
    crate::old_system::fixture::write_windows_disk(&first);
    let found = crate::old_system::find(std::slice::from_ref(&first));
    assert_eq!(
        super::disk::profiles(&found)[0]["location"],
        "Windows · Backup"
    );
    assert_eq!(
        super::disk::only_home(found).unwrap().home,
        first.join("Users/ada")
    );

    crate::old_system::fixture::write_windows_disk(&second);
    std::fs::create_dir_all(first.join("Users/bea/Documents")).unwrap();
    let found = crate::old_system::find(&[first.clone(), second.clone()]);
    let choices = super::disk::profiles(&found);
    assert_eq!(choices.len(), 3);
    for disk in [&first, &second] {
        let path = disk.join("Users/ada");
        assert!(choices.iter().any(|item| item["person"] == "ada"
            && item["location"] == path.to_str().unwrap()
            && item["path"] == path.to_str().unwrap()));
    }
    assert!(super::disk::only_home(found).is_err());
}

#[test]
fn switching_or_losing_a_drive_cannot_reuse_another_review() {
    let dir = tempfile::tempdir().unwrap();
    let disk = dir.path().join("disk");
    crate::old_system::fixture::write_windows_disk(&disk);
    let bea = disk.join("Users/bea");
    std::fs::create_dir_all(bea.join("Documents")).unwrap();
    let place = Place::at(&dir.path().join("state"));
    with_cx(&place, dir.path(), |cx| {
        let ada = disk.join("Users/ada");
        super::review(cx, "disk", ada.to_str()).unwrap();
        assert!(super::review(cx, "disk", Some("bea")).is_err());
        super::connect(
            cx,
            "disk",
            super::Connecting {
                url: bea.to_str(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(super::reviewed_for_start(cx, "disk").is_err());
        super::review(cx, "disk", None).unwrap();
        assert_eq!(
            super::reviewed_for_start(cx, "disk").unwrap().handle,
            bea.display().to_string()
        );
        std::fs::rename(&bea, dir.path().join("disconnected")).unwrap();
        let why = super::review(cx, "disk", None).unwrap_err();
        assert!(why.to_string().contains("Reconnect"));
    });
}

#[test]
fn a_disk_without_familiar_folders_does_not_opt_in_to_every_account() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("ada");
    crate::thunderbird::fixture::write_sample_profile(&home);
    let place = Place::at(&dir.path().join("state"));
    with_cx(&place, dir.path(), |cx| {
        super::connect(
            cx,
            "disk",
            super::Connecting {
                url: home.to_str(),
                ..Default::default()
            },
        )
        .unwrap();
        let review = super::reviewed_for_start(cx, "disk").unwrap();
        assert!(review.items.iter().any(|item| item.kind == "contacts"));
        assert!(review.chosen().is_empty());
    });
}
