//! A disk Windows ran from, for proofs and tests: laid out as Windows lays out a system drive,
//! with one person's home holding what a person keeps there.

use std::path::Path;

/// A disk Windows ran from: Ada's home with her documents, pictures, a `OneDrive` folder, an
/// Outlook archive, and Chrome's default profile; and the system's own accounts beside hers.
///
/// # Panics
/// When the disk cannot be written.
#[expect(
    clippy::unwrap_used,
    reason = "a fixture that cannot be written is a broken test setup"
)]
pub fn write_windows_disk(root: &Path) {
    let home = root.join("Users/ada");
    let write = |path: &str, bytes: &[u8]| {
        let path = home.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    std::fs::create_dir_all(root.join("Windows/System32")).unwrap();
    std::fs::create_dir_all(root.join("Users/Public/Documents")).unwrap();
    std::fs::create_dir_all(root.join("Users/Default/AppData")).unwrap();
    write("NTUSER.DAT", b"hive");
    write("Documents/Taxes/2025.pdf", b"taxes");
    write("Pictures/cat.jpg", b"cat");
    write("Desktop/todo.txt", b"todo");
    write("OneDrive/notes.txt", b"notes");
    write("Documents/Outlook Files/archive.pst", b"pst");
    write("AppData/Roaming/Microsoft/Windows/Start Menu/x.lnk", b"lnk");
    let chrome = "AppData/Local/Google/Chrome/User Data/Default";
    write(
        &format!("{chrome}/Bookmarks"),
        br#"{"roots":{"bookmark_bar":{"id":"1","type":"folder","name":"Bar","children":[{"id":"2","type":"url","url":"https://example.org/kept","name":"Kept"}]}}}"#,
    );
    let history = home.join(chrome).join("History");
    let db = rusqlite::Connection::open(&history).unwrap();
    db.execute_batch(
        "CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, \
         last_visit_time INTEGER); \
         INSERT INTO urls VALUES(1, 'https://example.org/visited', 'Visited', 3, 13300000000000000);",
    )
    .unwrap();
    drop(db);
    // Chrome on Windows seals what it saved with the account's own key.
    write(&format!("{chrome}/Login Data"), b"sealed by Windows");
}

/// The site whose sign-in Firefox kept on the disk.
pub const SAVED_SITE: &str = "https://shop.example.org";
/// The user name it kept for it.
pub const SAVED_USER: &str = "ada@example.org";

/// Firefox's default profile in the home of the disk at `root`, as Windows' Firefox keeps it,
/// holding one saved sign-in ([`SAVED_SITE`], [`SAVED_USER`]) under a key no primary password
/// guards: what a disk carries that the offline import can read.
///
/// # Panics
/// When the profile cannot be written.
#[expect(
    clippy::unwrap_used,
    reason = "a fixture that cannot be written is a broken test setup"
)]
pub fn write_firefox_profile(root: &Path) {
    let firefox = root.join("Users/ada/AppData/Roaming/Mozilla/Firefox");
    let profile = firefox.join("Profiles/ab12.default-release");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(
        firefox.join("profiles.ini"),
        "[Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/ab12.default-release\n",
    )
    .unwrap();
    crate::thunderbird::fixture::write_logins(
        &profile,
        &[(SAVED_SITE.to_owned(), SAVED_USER, "correct horse")],
    );
}

/// A disk Linux ran from: Ada's home with a document, her shell's and a program's settings, a
/// cache, an rclone remote of her `WebDAV` server, and VLC from Flathub; and an app the system
/// had installed for everyone that no repository offers any more.
///
/// # Panics
/// When the disk cannot be written.
#[expect(
    clippy::unwrap_used,
    reason = "a fixture that cannot be written is a broken test setup"
)]
pub fn write_linux_disk(root: &Path) {
    let write = |path: &str, bytes: &[u8]| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    write("etc/os-release", b"NAME=Fedora Linux\n");
    write("home/ada/Documents/notes.txt", b"notes");
    write("home/ada/.bashrc", b"alias l=ls\n");
    write("home/ada/.config/app/settings.ini", b"x=1\n");
    write("home/ada/.cache/big/blob", b"cache");
    write(
        "home/ada/.config/rclone/rclone.conf",
        b"[work]\ntype = webdav\nurl = https://dav.example.org/files\nuser = ada\n",
    );
    write(
        "home/ada/.local/share/flatpak/app/org.videolan.VLC/current/active/export/share/applications/org.videolan.VLC.desktop",
        b"[Desktop Entry]\nName=VLC\nExec=vlc\n",
    );
    std::fs::create_dir_all(root.join("var/lib/flatpak/app/com.example.Gone")).unwrap();
}
