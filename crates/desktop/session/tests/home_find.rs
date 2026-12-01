//! The person's home folder, found through the device's one search. The daemon runs kept out of
//! home folders, so the session, the person's own, keeps the index of theirs and answers the
//! daemon's `find` with the files a caller's grant reaches: the person finds their files by name,
//! by what they hold and as they are made, and by what a file holds now as it is written, edited
//! and removed. (What a caller with no grant to the home folder finds,
//! and that the session is not asked for it, is the daemon's own test of its search.)

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::path::Path;
use std::sync::mpsc;

use tilo_desktop_search::home_files::HomeFiles;
use tilo_session::Session;
use tilo_session_client::daemon_documents::DaemonSearch;
use tilo_workspace_records::search::{
    Answers as _, FOUND_HOME_FILE, FOUND_HOME_FOLDER, Found, Within,
};

use crate::common::{
    HEIGHT, WIDTH, kept_in_workspace, on_its_daemon_with, person_asked, person_shell, private_home,
    seeded_apps_of, wait_for,
};

/// A word only the plan's contents hold.
const IN_THE_PLAN: &str = "quokka";
/// A word at the head of the long ledger, inside what the index reads of a large file.
const AT_THE_HEAD: &str = "marmalade";
/// A word past the head of the long ledger, which the index never reads.
const PAST_THE_HEAD: &str = "kumquat";

fn home_rows(found: &[Found]) -> Vec<&Found> {
    found
        .iter()
        .filter(|found| found.kind == FOUND_HOME_FILE || found.kind == FOUND_HOME_FOLDER)
        .collect()
}

fn named<'a>(found: &'a [Found], name: &str) -> Option<&'a Found> {
    home_rows(found)
        .into_iter()
        .find(|found| found.label == name)
}

/// What the daemon's `find` answers `needle` with now, over the person's own link, the session
/// running while it asks the person's home folder.
fn looked(session: &mut Session, search: &DaemonSearch, needle: &str) -> Vec<Found> {
    let (sent, answered) = mpsc::channel();
    let pending = search.find_within(
        &tilo_actions::remote::Caller::local_system(),
        needle,
        &Within::default(),
    );
    let runtime = tilo_rt::app().handle().clone();
    std::thread::spawn(move || {
        let _ = sent.send(runtime.block_on(pending));
    });
    wait_for(session, "the daemon's find", |_| answered.try_recv().ok())
        .and_then(Result::ok)
        .unwrap_or_default()
}

/// Ask `needle` until `done` holds of what is found.
fn found_once(
    session: &mut Session,
    search: &DaemonSearch,
    needle: &str,
    done: impl Fn(&[Found]) -> bool,
) -> Vec<Found> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let found = looked(session, search, needle);
        if done(&found) {
            return found;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{needle:?} never found what it should: {found:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn a_home(at: &Path) {
    std::fs::create_dir_all(at.join("Documents")).unwrap();
    std::fs::write(
        at.join("Documents/zephyr-plan.txt"),
        format!("The {IN_THE_PLAN} migration starts in spring.\n"),
    )
    .unwrap();
    // Far past the 16 KiB of a file its index reads.
    let mut ledger = format!("{AT_THE_HEAD} accounts, the first page\n");
    while ledger.len() < 64 * 1024 {
        ledger.push_str("an ordinary line of the ledger, nothing to find in it\n");
    }
    ledger.push_str(PAST_THE_HEAD);
    std::fs::write(at.join("Documents/long-ledger.txt"), ledger).unwrap();
}

/// A session on its own daemon, its state under `root`, whose search reaches the home folder
/// `home` holds, and the person's own link to the daemon's search.
fn home_session(root: &Path, home: &Path) -> (Session, DaemonSearch) {
    let mut shell = None;
    let mut session = on_its_daemon_with(
        &[tilo_compositor::OutputConfig::new(
            "HEADLESS-1",
            WIDTH,
            HEIGHT,
        )],
        |device| {
            shell = Some(person_shell(device));
            tilo_session::Options {
                services: seeded_apps_of(device),
                state: Some(root.join("state")),
                asks: Some(person_asked()),
                app_socket: tilo_session::AppSocket::At(root.join("app_wire.sock")),
                api_socket: Some(root.join("api.sock")),
                search: tilo_session::search::SearchOptions {
                    home: Some(HomeFiles::open_in(
                        home.to_owned(),
                        &root.join("files-index"),
                    )),
                    ..tilo_session::search::SearchOptions::default()
                },
                ..tilo_session::Options::default()
            }
        },
    );
    kept_in_workspace(&mut session);
    (session, DaemonSearch(shell.expect("the person's link")))
}

/// The device's own person finds a home file through the daemon by its name, by its contents, a
/// large file by its head and not by what lies past it, and a file made while the session runs.
#[test]
fn the_person_finds_their_home_files_through_the_daemon_by_name_contents_and_as_they_are_made() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let home = tempfile::tempdir().unwrap();
    a_home(home.path());
    let (mut session, search) = home_session(root.path(), home.path());

    // By name.
    let by_name = found_once(&mut session, &search, "zephyr", |found| {
        named(found, "zephyr-plan.txt").is_some()
    });
    let plan = named(&by_name, "zephyr-plan.txt").unwrap();
    assert_eq!(plan.kind, FOUND_HOME_FILE, "{plan:?}");
    assert_eq!(
        plan.subtitle.as_deref(),
        Some("Documents"),
        "the folder it is in, from the home folder: {plan:?}"
    );
    assert!(
        plan.resource.starts_with("file://"),
        "it opens by its path: {plan:?}"
    );

    // By what it holds.
    found_once(&mut session, &search, IN_THE_PLAN, |found| {
        named(found, "zephyr-plan.txt").is_some()
    });

    // A large file by its head, never by what lies past it.
    found_once(&mut session, &search, AT_THE_HEAD, |found| {
        named(found, "long-ledger.txt").is_some()
    });
    let past = looked(&mut session, &search, PAST_THE_HEAD);
    assert!(
        named(&past, "long-ledger.txt").is_none(),
        "past the head of a large file is not read: {past:?}"
    );

    // A file made while the session runs.
    std::fs::write(
        home.path().join("Documents/xylophone-tuning.txt"),
        "made now",
    )
    .unwrap();
    found_once(&mut session, &search, "xylophone", |found| {
        named(found, "xylophone-tuning.txt").is_some()
    });
}

/// Words a file is written with while the session runs, then edited to: neither is in its name.
const FIRST_WRITTEN: &str = "ocelot";
const EDITED_TO: &str = "pangolin";

/// A file written while the session runs is found through the daemon by what it holds, without
/// the session starting again; edited, by its new words and not its old; removed, not at all.
#[test]
fn a_file_written_edited_and_removed_while_the_session_runs_is_found_by_what_it_holds_now() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join("Documents")).unwrap();
    let (mut session, search) = home_session(root.path(), home.path());
    let journal = home.path().join("Documents/journal.txt");
    let the_journal = |found: &[Found]| named(found, "journal.txt").is_some();

    // Written: found by what it holds.
    std::fs::write(&journal, format!("The {FIRST_WRITTEN} sleeps all day.\n")).unwrap();
    found_once(&mut session, &search, FIRST_WRITTEN, the_journal);

    // Edited in place: found by its new words, and no longer by its old.
    std::fs::write(&journal, format!("The {EDITED_TO} wakes at night.\n")).unwrap();
    found_once(&mut session, &search, EDITED_TO, the_journal);
    let old = looked(&mut session, &search, FIRST_WRITTEN);
    assert!(
        !the_journal(&old),
        "what the file held before its edit no longer finds it: {old:?}"
    );

    // Removed: found by neither its name nor what it held.
    std::fs::remove_file(&journal).unwrap();
    found_once(&mut session, &search, EDITED_TO, |found| {
        !the_journal(found)
    });
    let by_name = looked(&mut session, &search, "journal");
    assert!(
        !the_journal(&by_name),
        "a removed file is not found: {by_name:?}"
    );
}
