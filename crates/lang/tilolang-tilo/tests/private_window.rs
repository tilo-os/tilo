//! A live Browser page belongs to one window. Saved resources follow their own permissions.
//! A private download, a child tab and a page's actions never become shared library entries.

use std::rc::Rc;
use std::sync::Arc;

use tilo_render_protocol::patch::local::{End, pair};
use tilolang_runtime::Actor;
use tilolang_runtime::value::{ResourceRef, Value};
use tilolang_tilo::OpenEffect;
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::meta::MetaExt as _;
use tilolang_tilo::runtime::NameHost;
use tilolang_tilo::runtime::ids::MemberId;

use crate::browser::cases::attach_engines;
use crate::fixtures::{Replica, Workspace, person, target};

const APP: &str = "so.tilo.browser";
const BROWSER: (&str, &str) = (
    include_str!("../../../../apps/tl/browser/app.tl"),
    include_str!("../../../../apps/tl/browser/app.ids"),
);
const FILES: &str = include_str!("../../tilolang/tests/fixtures/file_explorer.tl");
const PRINT_CENTRE: &str = include_str!("../../tilolang/tests/fixtures/print_centre.tl");

/// What Ada's window loads: the packages the Browser uses, then the Browser, each under the ids
/// every device runs it with.
struct Browsing(Vec<(String, String)>);

impl Platform for Browsing {
    fn load(&self, host: &Host) -> u64 {
        for (source, ids) in &self.0 {
            host.load_builtin(source, ids).unwrap();
        }
        0
    }

    fn phrase(&self, id: &str, _args: &[(String, String)]) -> String {
        id.to_owned()
    }

    fn now(&self) -> String {
        "2026-11-28T12:00:00Z".to_owned()
    }

    fn waker(&self) -> Waker {
        Arc::new(|| {})
    }
}

use crate::common::Alone;

/// What `replica`'s store answers of the page `page`: how many pages it lists and counts, and
/// whether it reads this one.
fn found(replica: &Replica, kind: &str, page: &ResourceRef) -> (usize, usize, bool) {
    use collab_types::store::Query;
    use collab_types::store::wire::{Command, Reply};
    let kind = kind.to_owned();
    let listed = match replica.doc.command(Command::Query(Query::of(&kind, 10))) {
        Reply::Page(page) => page.resources.len(),
        other => panic!("a query answered {other:?}"),
    };
    let counted = match replica.doc.command(Command::Count {
        kind: kind.clone(),
        filters: Vec::new(),
    }) {
        Reply::Count(count) => count,
        other => panic!("a count answered {other:?}"),
    };
    let read = match replica.doc.command(Command::Get {
        kind,
        id: page.id_string(),
    }) {
        Reply::Resource(found) => found.is_some(),
        other => panic!("a read answered {other:?}"),
    };
    (listed, counted, read)
}

/// The pages the Browser's root lists on `replica`.
fn pages(replica: &Replica) -> usize {
    match replica.read(&replica.root(APP), "pages") {
        Value::List(pages) => pages.len(),
        other => panic!("a browser's pages are a list, got {other:?}"),
    }
}

/// A real window connected to the local store, awaiting the page its caller selected.
fn browser_window(desktop: &Workspace, loaded: Vec<(String, String)>) -> (Instance, End) {
    let (app_end, ui) = pair();
    let mut window = Instance::new(
        Config {
            app: APP.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            store: desktop.store(),
            root: RootView::default(),
            sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
            link_home: None,
        },
        Rc::new(Browsing(loaded)),
        Rc::new(Alone),
        Box::new(app_end),
    );
    window.defer_page();
    window.sync();
    let host = window.host().expect("the window opened");
    attach_engines(host.runtime());
    (window, ui)
}

struct BrowserDevices {
    owner: Replica,
    laptop: Replica,
    ben: Replica,
    window: Instance,
    page: ResourceRef,
    loaded: Vec<(String, String)>,
    ui: End,
}

fn browser_devices(open: &str) -> BrowserDevices {
    // Ben's device and Ada's laptop run the same build of every package.
    let (ben, packages) = Replica::new(
        "ben",
        Workspace::new(),
        &[(FILES, ""), (PRINT_CENTRE, ""), BROWSER],
    );
    let sources = [FILES, PRINT_CENTRE, BROWSER.0];
    let loaded: Vec<(String, String)> = sources
        .iter()
        .zip(&packages)
        .map(|(source, package)| ((*source).to_owned(), package.ids.clone()))
        .collect();
    let as_loaded: Vec<(&str, &str)> = loaded
        .iter()
        .map(|(source, ids)| (source.as_str(), ids.as_str()))
        .collect();
    let laptop = Replica::new("ada", Workspace::new(), &as_loaded).0;

    // Ada's window of the Browser, on her desktop.
    let desktop = Workspace::new();
    let (mut window, ui) = browser_window(&desktop, loaded.clone());
    let host = window.host().expect("the window opened");
    // Send from the window's live store. A Workspace clone is a separate snapshot.
    let owner = Replica::with_host("ada", desktop, host);
    let page = target(&owner.call(APP, open, vec![Value::resource(&owner.root(APP))]));
    window.open_requests().borrow_mut().push(OpenEffect::Open {
        anchor: page.id_string(),
    });
    window.update();
    window.sync();
    assert!(
        window
            .page_resource()
            .is_some_and(|resource| resource.ends_with(&page.id_string()))
    );
    BrowserDevices {
        owner,
        laptop,
        ben,
        window,
        page,
        loaded,
        ui,
    }
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one walk of a private window across three devices"
)]
fn a_private_window_leaves_nothing_anyone_else_reads_and_nothing_once_it_closes() {
    let BrowserDevices {
        owner,
        laptop,
        ben,
        mut window,
        page: private,
        loaded,
        ui: _ui,
    } = browser_devices("new_private_page");
    let host = owner.host.clone();
    let meta = host.package(APP).unwrap().meta;
    let kind = meta.kind_of("Page");
    let root = owner.root(APP);
    let page = Value::resource(&private);
    owner.call(
        APP,
        "went_to",
        vec![page.clone(), Value::text("https://example.org/private")],
    );
    owner.call(
        APP,
        "download",
        vec![
            page.clone(),
            Value::text("https://example.org/only-here"),
            Value::text("local.txt"),
            Value::text(""),
            Value::text(""),
        ],
    );
    owner.call(
        APP,
        "note_extension_download",
        vec![
            page.clone(),
            Value::Int(42),
            Value::text("complete"),
            Value::text("also-local.txt"),
            Value::text("https://example.org/only-here-too"),
            Value::text("/Downloads/also-local.txt"),
            Value::Int(77),
            Value::Int(77),
            Value::text(""),
        ],
    );
    let Value::List(downloads) = owner.read(&private, "downloads") else {
        panic!("the window's downloads")
    };
    assert_eq!(downloads.len(), 2);
    assert_eq!(owner.read(&root, "downloads"), Value::List(vec![]));
    let child = target(&owner.call(
        APP,
        "open_from_page",
        vec![
            page,
            Value::text("https://example.org/child"),
            Value::Bool(false),
        ],
    ));
    assert_eq!(owner.read(&child, "private_window"), Value::Bool(true));
    owner.commit();
    for item in &downloads {
        assert_eq!(
            found(&owner, &meta.kind_of("Download"), &target(item)),
            (2, 2, true)
        );
        assert!(!owner.versions(&target(item)).is_empty());
    }
    for other in [&ben, &laptop] {
        owner.send_to(other);
        for item in [&private, &child] {
            assert_eq!(found(other, &kind, item), (0, 0, false));
        }
        assert_eq!(pages(other), 0);
        for item in &downloads {
            assert_eq!(
                found(other, &meta.kind_of("Download"), &target(item)),
                (0, 0, false)
            );
        }
    }
    assert!(
        matches!(
            owner.doc.command(collab_types::store::wire::Command::Get {
                kind: kind.clone(),
                id: private.id_string(),
            }),
            collab_types::store::wire::Reply::Resource(Some(_))
        ),
        "the desktop holds the private page while its window is open"
    );

    // No member but Ada, and no agent acting for another member, may read the private page.
    crate::fixtures::stage_members(
        &host,
        vec![
            tilolang_runtime::members::Member::person("ada", tilo_actions::policy::Role::Owner),
            tilolang_runtime::members::Member::person("ben", tilo_actions::policy::Role::Editor),
            tilolang_runtime::members::Member::agent("helper", "ben"),
        ],
        None,
    );
    let bens_agent = Actor::from(MemberId::agent("helper", "ben"));
    assert!(host.runtime().may_read(&person("ada"), &private));
    assert!(!host.runtime().may_read(&person("ben"), &private));
    assert!(
        !host.runtime().may_read(&bens_agent, &private),
        "an agent acting for Ben reads none of Ada's private page"
    );

    assert_eq!(owner.read(&root, "visits"), Value::List(vec![]));
    window.window_closed();
    window.sync();
    assert_eq!(
        pages(&owner),
        1,
        "closing the parent leaves the child alone"
    );
    assert_eq!(
        owner.read(&child, "url"),
        Value::text("https://example.org/child")
    );
    for entry in std::iter::once(private).chain(downloads.iter().map(target)) {
        assert!(
            !found(
                &owner,
                &meta.kind_of(if entry.ty == child.ty {
                    "Page"
                } else {
                    "Download"
                }),
                &entry
            )
            .2
        );
        assert!(
            host.runtime()
                .versions(&entry)
                .unwrap_or_default()
                .is_empty(),
            "a closed window left a history"
        );
    }
    // Close the child with its own window. There is no retained private state even locally.
    let (mut child_window, _child_ui) = browser_window(&owner.doc, loaded);
    child_window
        .open_requests()
        .borrow_mut()
        .push(OpenEffect::Open {
            anchor: child.id_string(),
        });
    child_window.update();
    child_window.sync();
    child_window.window_closed();
    child_window.sync();
    assert!(
        !owner
            .doc
            .documents()
            .iter()
            .any(|doc| collab_types::stays_on_device(doc)),
        "local documents remaining: {:?}",
        owner.doc.documents()
    );
    assert_eq!(found(&owner, &kind, &child), (0, 0, false));
    for other in [&ben, &laptop] {
        owner.send_to(other);
        assert_eq!(found(other, &kind, &child), (0, 0, false));
    }
}

fn only_download(owner: &Replica, at: &ResourceRef) -> ResourceRef {
    let Value::List(downloads) = owner.read(at, "downloads") else {
        panic!("the downloads are a collection")
    };
    let [download] = downloads.as_slice() else {
        panic!("expected one download, got {downloads:?}")
    };
    target(download)
}

/// Even a direct request to the local store cannot give an author a record under
/// someone else's device-only page.
#[test]
fn a_download_cannot_be_written_for_another_author_under_a_local_page() {
    use collab_types::store::Resource;
    use collab_types::store::wire::{Command, Reply};
    use tilo_resource_store::{Port as _, Stamp};

    let devices = browser_devices("new_private_page");
    let store = devices.owner.doc.port();
    let kind = devices
        .owner
        .host
        .package(APP)
        .unwrap()
        .meta
        .kind_of("Download");
    let put = |person: &str| {
        store.command(Command::Put {
            kind: kind.clone(),
            id: format!("{}/download", devices.page.doc),
            resource: Resource {
                readers: String::new(),
                parent: Some(devices.page.id_string()),
                order: Some("a".into()),
                fields: std::collections::BTreeMap::new(),
                read: None,
            },
            stamp: Stamp {
                invoker: person.into(),
                ..Stamp::default()
            },
        })
    };
    assert!(put("ben").is_err());
    assert!(matches!(put("ada"), Ok(Reply::Written)));
}

fn absent_from_search_and_history(device: &Replica, download: &ResourceRef, markers: &[&str]) {
    let meta = device.host.package(APP).unwrap().meta;
    assert_eq!(
        found(device, &meta.kind_of("Download"), download),
        (0, 0, false)
    );
    assert!(device.versions(download).is_empty());
    assert!(
        tilolang_tilo::search::index_entries_at(&device.host, &meta, &download.id_string())
            .is_empty()
    );
    let index = tilolang_tilo::search::every_hit(&device.host);
    let history = serde_json::to_string(&device.versions(&device.root(APP))).unwrap();
    for &word in markers {
        assert!(
            !index
                .iter()
                .flat_map(|hit| &hit.texts)
                .any(|text| text.contains(word))
        );
        assert!(!history.contains(word));
    }
}

/// The window receives progress before and after the system chooser. A file's own
/// permissions are independent of the Browser's record.
#[test]
fn a_transfer_stays_in_its_window_and_only_its_author_receives_the_finished_download() {
    const NAME: &str = "Jasmine notes.txt";
    const SUGGESTED: &str = "Suggested garden file.txt";
    const URL: &str = "https://example.org/garden?item=jasmine";
    const RECEIPT: &str = "transfer-opaque-marker";
    const PATH: &str = "chosen/garden-file-reference";
    let BrowserDevices {
        owner,
        laptop,
        ben,
        mut window,
        page,
        ui: _ui,
        ..
    } = browser_devices("new_page");
    let root = owner.root(APP);
    let meta = owner.host.package(APP).unwrap().meta;
    let kind = meta.kind_of("Download");
    let note = |state: &str, name: &str, path: &str, receipt: &str| {
        owner.call(
            APP,
            "note_extension_download",
            vec![
                Value::resource(&page),
                Value::Int(42),
                Value::text(state),
                Value::text(name),
                Value::text(URL),
                Value::text(path),
                Value::Int(88),
                Value::Int(88),
                Value::text(""),
                Value::text(receipt),
            ],
        );
        owner.commit();
        owner.send_to(&laptop);
        owner.send_to(&ben);
    };
    let markers = [SUGGESTED, NAME, URL, RECEIPT, PATH];
    let ongoing = |phase| {
        note(phase, SUGGESTED, "", RECEIPT);
        let pending = only_download(&owner, &page);
        assert_eq!(found(&owner, &kind, &pending), (1, 1, true));
        assert!(!owner.versions(&pending).is_empty());
        assert_eq!(owner.read(&root, "downloads"), Value::List(vec![]));
        absent_from_search_and_history(&laptop, &pending, &markers);
        absent_from_search_and_history(&ben, &pending, &markers);
        pending
    };
    let pending = ongoing("progress");
    assert_eq!(ongoing("choosing"), pending);
    note("complete", NAME, PATH, RECEIPT);
    let saved = only_download(&owner, &root);
    assert_ne!(saved, pending);
    assert!(owner.versions(&pending).is_empty());
    assert_eq!(owner.read(&page, "downloads"), Value::List(vec![]));
    absent_from_search_and_history(&ben, &saved, &markers);

    // Another chooser is still open when the window closes. Its partial row vanishes
    // while the previous save remains available to Ada on both devices.
    note("choosing", "unfinished.txt", "", "unfinished-transfer");
    let unfinished = only_download(&owner, &page);
    window.window_closed();
    window.sync();
    owner.commit();
    assert!(owner.versions(&unfinished).is_empty());
    for device in [&laptop, &ben] {
        owner.send_to(device);
        assert!(!found(device, &kind, &unfinished).2);
        assert!(device.versions(&unfinished).is_empty());
    }
    absent_from_search_and_history(&ben, &saved, &markers);
    for device in [&owner, &laptop] {
        assert_eq!(found(device, &kind, &saved), (1, 1, true));
        assert_eq!(only_download(device, &device.root(APP)), saved);
        for (field, expected) in [("name", NAME), ("url", URL), ("transfer", RECEIPT)] {
            assert_eq!(device.read(&saved, field), Value::text(expected));
        }
        let Value::Opt(Some(job)) = device.read(&saved, "seen") else {
            panic!("no saved download")
        };
        let Value::Rec(job) = *job else {
            panic!("no job record")
        };
        let path = crate::fixtures::field_id(&meta, "DownloadJob", "path");
        assert_eq!(job.fields.get(&path), Some(&Value::text(PATH)));
        assert!(
            tilolang_tilo::search::every_hit(&device.host)
                .iter()
                .any(|hit| hit.title == NAME)
        );
        let history = device.versions(&saved);
        assert!(!history.is_empty());
        assert!(!serde_json::to_string(&history).unwrap().contains(SUGGESTED));
    }
}

#[test]
fn each_device_navigates_its_own_page_and_shares_only_the_intended_library_items() {
    let (desktop, loaded) = Replica::on_device(
        "ada",
        "desktop",
        Workspace::new(),
        &[(FILES, ""), (PRINT_CENTRE, ""), BROWSER],
    );
    let packages = [
        (FILES, loaded[0].ids.as_str()),
        (PRINT_CENTRE, loaded[1].ids.as_str()),
        BROWSER,
    ];
    let laptop = Replica::on_device("ada", "laptop", Workspace::new(), &packages).0;
    let member = Replica::on_device("ben", "tablet", Workspace::new(), &packages).0;
    let create =
        |r: &Replica| target(&r.call(APP, "new_page", vec![Value::resource(&r.root(APP))]));
    let first = create(&desktop);
    let second = create(&laptop);
    let third = create(&member);
    let read = |r: &Replica, p: &ResourceRef, url: &str| {
        r.call(APP, "went_to", vec![Value::resource(p), Value::text(url)]);
        r.commit();
    };
    read(&desktop, &first, "https://read.example/one");
    read(&laptop, &second, "https://read.example/two");
    read(&member, &third, "https://read.example/three");
    desktop.call(
        APP,
        "bookmark",
        vec![
            Value::resource(&desktop.root(APP)),
            Value::text("https://read.example/shared"),
            Value::Opt(None),
        ],
    );
    desktop.commit();
    desktop.sync_with(&laptop);
    desktop.sync_with(&member);
    laptop.sync_with(&member);
    desktop.call(
        APP,
        "toggle_pause",
        vec![Value::resource(&first), Value::Bool(true)],
    );
    read(&desktop, &first, "https://read.example/paused");
    desktop.send_to(&member);
    desktop.send_to(&laptop);
    let urls = |r: &Replica, k: &str| {
        let Value::List(entries) = r.read(&r.root(APP), k) else {
            panic!("a collection")
        };
        let mut urls: Vec<_> = entries
            .iter()
            .map(|e| r.read(&target(e), "url").as_text().unwrap().to_owned())
            .collect();
        urls.sort();
        urls
    };
    assert_eq!(urls(&desktop, "pages"), ["https://read.example/paused"]);
    assert_eq!(urls(&laptop, "pages"), ["https://read.example/two"]);
    assert_eq!(urls(&member, "pages"), ["https://read.example/three"]);
    assert_eq!(urls(&member, "visits"), ["https://read.example/three"]);
    assert_eq!(
        urls(&laptop, "visits"),
        ["https://read.example/one", "https://read.example/two"]
    );
    for device in [&desktop, &laptop, &member] {
        assert_eq!(urls(device, "bookmarks"), ["https://read.example/shared"]);
    }
}
