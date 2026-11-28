use super::*;
use crate::sources::MAX_DATABASE_BYTES;
use std::os::unix::fs::{PermissionsExt, symlink};

fn granted(path: &std::path::Path) -> GrantedProfile {
    GrantedProfile::from_directory(File::open(path).unwrap()).unwrap()
}

tilo_test_env::scenario! {
    fn a_granted_source_is_read_as_granted_or_refused;

    phase held_grant_is_not_redirected_by_replacing_the_directory_path;
    {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("profile");
        let retained = root.path().join("retained");
        std::fs::create_dir(&original).unwrap();
        let bookmarks = br#"{"roots":{"bar":{"id":"1","type":"folder","children":[{"id":"2","type":"url","url":"https://EXAMPLE.org","name":"Retained"}]}}}"#;
        std::fs::write(original.join("Bookmarks"), bookmarks).unwrap();
        let profile = granted(&original);
        std::fs::rename(&original, &retained).unwrap();
        std::fs::create_dir(&original).unwrap();
        std::fs::write(original.join("Bookmarks"), b"not the granted source").unwrap();

        let bundle = parse_chromium_bookmarks_bundle(&profile).unwrap();
        bundle.validate().unwrap();
        assert_eq!(bundle.chunks.len(), 1);
        assert_eq!(
            bundle.chunks[0].bookmarks,
            vec![BookmarkImport {
                url: "https://example.org/".into(),
                title: "Retained".into(),
            }]
        );
        let tree = bundle.imported_tree.as_ref().unwrap();
        assert_eq!(tree.nodes.len(), 2);
        assert_eq!(tree.nodes[1].parent.as_deref(), Some("root:bar:chromium:1"));
        assert_eq!(
            std::fs::read(retained.join("Bookmarks")).unwrap(),
            bookmarks
        );
        assert_eq!(parse_chromium_bookmarks_bundle(&profile).unwrap(), bundle);
    }

    phase source_links_corrupt_databases_and_uncontrolled_namespaces_are_refused;
    {
        let source = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let target = elsewhere.path().join("Bookmarks");
        std::fs::write(&target, b"{}").unwrap();
        symlink(&target, source.path().join("Bookmarks")).unwrap();
        let profile = granted(source.path());
        assert!(parse_chromium_bookmarks(&profile).is_err());
        std::fs::write(source.path().join("History"), b"not a database").unwrap();
        assert!(parse_chromium_history(&profile).is_err());
        let oversized = File::create(source.path().join("places.sqlite")).unwrap();
        oversized
            .set_len(MAX_DATABASE_BYTES.saturating_add(1))
            .unwrap();
        assert!(parse_firefox_places(&profile).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"{}");
        std::fs::set_permissions(source.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(GrantedProfile::from_directory(File::open(source.path()).unwrap()).is_err());
        std::fs::set_permissions(source.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    phase selected_firefox_wal_capture_never_reads_unselected_tables_or_changes_source;
    {
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("places.sqlite");
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE moz_places(id INTEGER PRIMARY KEY,url TEXT,title TEXT,last_visit_date INTEGER,visit_count INTEGER); INSERT INTO moz_places VALUES(1,'https://EXAMPLE.org','Visited',19000000,4);").unwrap();
        let db_before = std::fs::read(&path).unwrap();
        let wal_path = source.path().join("places.sqlite-wal");
        let wal_before = std::fs::read(&wal_path).unwrap();
        let profile = granted(source.path());
        let bundle = parse_firefox_places_selected_bundle(&profile, false, true).unwrap();
        bundle.validate().unwrap();
        assert!(bundle.imported_tree.is_none());
        assert_eq!(bundle.chunks.len(), 1);
        assert!(bundle.chunks[0].bookmarks.is_empty());
        assert_eq!(
            bundle.chunks[0].history,
            vec![HistoryImport {
                url: "https://example.org/".into(),
                title: "Visited".into(),
                last_visit: 19,
                visit_count: 4,
            }]
        );
        assert!(parse_firefox_places_selected_bundle(&profile, true, false).is_err());
        assert!(parse_firefox_places_selected_bundle(&profile, false, false).is_err());
        assert_eq!(
            parse_firefox_places_selected_bundle(&profile, false, true).unwrap(),
            bundle
        );
        assert_eq!(std::fs::read(&path).unwrap(), db_before);
        assert_eq!(std::fs::read(&wal_path).unwrap(), wal_before);
    }
}

/// Safari's bookmarks come with the folders they were filed in, its Reading List left out, and
/// its history with each page's latest title and its times moved from 2001 to the Unix epoch.
#[test]
fn safari_brings_its_folders_and_history() {
    let source = tempfile::tempdir().unwrap();
    let leaf = |uuid: &str, url: &str, title: &str| {
        format!(
            "<dict><key>WebBookmarkType</key><string>WebBookmarkTypeLeaf</string>\
             <key>WebBookmarkUUID</key><string>{uuid}</string>\
             <key>URLString</key><string>{url}</string>\
             <key>URIDictionary</key><dict><key>title</key><string>{title}</string></dict></dict>"
        )
    };
    let list = |uuid: &str, title: &str, children: &str| {
        format!(
            "<dict><key>WebBookmarkType</key><string>WebBookmarkTypeList</string>\
             <key>WebBookmarkUUID</key><string>{uuid}</string>\
             <key>Title</key><string>{title}</string>\
             <key>Children</key><array>{children}</array></dict>"
        )
    };
    let bar = list(
        "bar",
        "BookmarksBar",
        &format!(
            "{}{}",
            leaf("top", "https://EXAMPLE.org", "Top"),
            list(
                "work",
                "Work",
                &leaf("kept", "https://example.org/kept", "Kept")
            )
        ),
    );
    let reading = list(
        "reading",
        "com.apple.ReadingList",
        &leaf("later", "https://example.org/later", "Later"),
    );
    let history = "<dict><key>WebBookmarkType</key><string>WebBookmarkTypeProxy</string>\
                   <key>Title</key><string>History</string></dict>";
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
         <key>WebBookmarkType</key><string>WebBookmarkTypeList</string>\
         <key>Children</key><array>{history}{bar}{reading}</array></dict></plist>"
    );
    std::fs::write(source.path().join("Bookmarks.plist"), plist).unwrap();
    let writer = Connection::open(source.path().join("History.db")).unwrap();
    writer
        .execute_batch(
            "CREATE TABLE history_items(id INTEGER PRIMARY KEY, url TEXT, visit_count INTEGER);
             CREATE TABLE history_visits(id INTEGER PRIMARY KEY, history_item INTEGER, \
                 visit_time REAL, title TEXT);
             INSERT INTO history_items VALUES(1, 'https://example.org/visited', 3);
             INSERT INTO history_visits VALUES(1, 1, 10.0, 'Old title');
             INSERT INTO history_visits VALUES(2, 1, 20.5, 'Visited');",
        )
        .unwrap();
    drop(writer);
    let profile = granted(source.path());

    let bookmarks = parse_safari_bookmarks_bundle(&profile).unwrap();
    let urls: Vec<&str> = bookmarks.chunks[0]
        .bookmarks
        .iter()
        .map(|bookmark| bookmark.url.as_str())
        .collect();
    assert_eq!(
        urls.len(),
        2,
        "the Reading List is no bookmark folder: {urls:?}"
    );
    assert!(urls.contains(&"https://example.org/kept"), "{urls:?}");
    let tree = bookmarks.imported_tree.as_ref().unwrap();
    let node = |id: &str| tree.nodes.iter().find(|node| node.id == id).unwrap();
    assert_eq!(node("safari:kept").parent.as_deref(), Some("safari:work"));
    assert_eq!(node("safari:work").title, "Work");
    assert_eq!(node("safari:work").parent.as_deref(), Some("safari:bar"));
    assert_eq!(node("safari:bar").parent, None);

    let visited = parse_safari_history_bundle(&profile).unwrap();
    assert_eq!(
        visited.chunks[0].history,
        vec![HistoryImport {
            url: "https://example.org/visited".into(),
            title: "Visited".into(),
            last_visit: 978_307_220,
            visit_count: 3,
        }]
    );
}
