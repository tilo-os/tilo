//! A folder the person chose is read through the descriptor the app was handed, and read from
//! its first entry: a descriptor that was looked at before it was handed on lists the folder the
//! person chose, never nothing.

#![cfg(unix)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::os::fd::AsRawFd as _;

use tilo_dialogs::portal::chosen_folder_entries;

/// The names `folder` holds, sorted.
fn names(folder: &std::fs::File) -> Vec<String> {
    let mut names: Vec<String> = chosen_folder_entries(folder.as_raw_fd())
        .expect("the folder reads")
        .into_iter()
        .map(|entry| entry.name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_folder_descriptor_read_before_lists_from_its_first_entry() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("a.png"), b"a").unwrap();
    std::fs::write(directory.path().join("b.png"), b"b").unwrap();
    let folder = std::fs::File::open(directory.path()).unwrap();

    // A host that looked at the folder before handing it on, as the session may: the descriptor
    // it hands the app is the same open folder, and the app reads what it holds.
    let before = names(&folder);
    assert_eq!(before, ["a.png", "b.png"], "the folder reads once");

    assert_eq!(
        names(&folder),
        ["a.png", "b.png"],
        "and again from its first entry, never an empty folder"
    );
}
