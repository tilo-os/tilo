//! A running Browser's workspace store dies. Only its original shell, memory
//! file and window survive. Use the shipped Browser schema on both starts.

use std::fs::File;
use std::os::unix::fs::FileExt as _;
use std::sync::Arc;

use collab_types::store::{Cell, Resource, Value};
use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, memfd_create};
use tilo_actions::remote::{
    Caller, ReadingAnswer, ReadsAnswer, ResourceAddress, ResourceReadRequest, ResourceReads,
};
use tilo_app_id::apps::BROWSER;

use super::{
    Command, Reply, Stamp, TestHost, Workspaces, app_for, caller_of, held_in, kept_on_disk,
    kitchen_kept, started, write_as_app_process,
};
use crate::workspaces::{PAGE_MEMORY_BYTES, PageWindow, RetainedPage, fixtures};

const ROOT: &str = "root-hh26i3w2";
const KIND: &str = "tl.so.tilo.browser.Page";
const FIRST: &str = "https://example.test/first-document";
const CURRENT: &str = "https://example.test/reading?topic=local#next";
const INPUT: &str = "unsent words in the page's find box";

/// Stand in for the broker that owns the app connection. A request on a
/// different route is a test failure even when its caller is the same person.
struct WindowReads {
    writable: bool,
}

impl ResourceReads for WindowReads {
    fn may_read<'a>(&'a self, caller: &'a Caller, at: &'a ResourceAddress) -> ReadsAnswer<'a, ()> {
        assert_eq!(caller.workspace(), Some(at.workspace.as_str()));
        assert!(
            caller
                .acting()
                .app()
                .is_some_and(|app| app.as_str() == BROWSER)
        );
        assert_eq!(at.app, BROWSER);
        assert!(at.record == ROOT || at.record.starts_with(&format!("{ROOT}/")));
        Box::pin(std::future::ready(Ok(())))
    }

    fn may_write<'a>(&'a self, caller: &'a Caller, at: &'a ResourceAddress) -> ReadsAnswer<'a, ()> {
        assert_ne!(at.record, ROOT);
        if !self.writable {
            return Box::pin(std::future::ready(Err(super::refusal(at))));
        }
        self.may_read(caller, at)
    }

    fn answer_read(self: Arc<Self>, _: &Caller, _: u64, _: ResourceReadRequest) -> ReadingAnswer {
        panic!("the page is read from the store")
    }
}

fn memory() -> File {
    let file = File::from(
        memfd_create("window", MemfdFlags::ALLOW_SEALING | MemfdFlags::CLOEXEC).unwrap(),
    );
    file.set_len(PAGE_MEMORY_BYTES).unwrap();
    fcntl_add_seals(&file, SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL).unwrap();
    file
}

fn bytes(file: &File) -> Vec<u8> {
    let mut bytes = vec![0; usize::try_from(PAGE_MEMORY_BYTES).unwrap()];
    file.read_exact_at(&mut bytes, 0).unwrap();
    bytes
}

fn declare(host: &TestHost) {
    fixtures::declare_app(
        host,
        BROWSER,
        fleet_catalogue::surface(BROWSER).unwrap().as_bytes(),
    );
}

async fn installed(host: &TestHost, workspace: &str) -> PageWindow {
    declare(host);
    let service = host.workspaces();
    fixtures::install_app(service, workspace, BROWSER)
        .await
        .unwrap();
    let person = service.signing_device().cert.user_public_key;
    let root = Command::Put {
        kind: "tl.so.tilo.browser.Browser".into(),
        id: ROOT.into(),
        resource: Resource {
            readers: collab_types::EVERY_MEMBER.into(),
            fields: [(
                "homepage".into(),
                Cell::One(Value::from("https://example.test/")),
            )]
            .into(),
            ..Resource::default()
        },
        stamp: Stamp {
            verb: tilo_actions::CREATE_ACTION.into(),
            ..Stamp::default()
        },
    };
    write_as_app_process(service, workspace, BROWSER, root)
        .await
        .unwrap();
    PageWindow {
        workspace: workspace.into(),
        item: format!("{ROOT}/item-1"),
        instance: 31,
        launcher: 731,
        started: 91,
        person,
        epoch: 11,
    }
}

fn page(window: &PageWindow, url: &str, verb: &str) -> Command {
    let values = [
        ("url", Value::from(url)),
        ("title", Value::from("Reading")),
        ("muted", Value::Bool(true)),
        ("zoom_level", Value::Float(1.25)),
        ("private_window", Value::Bool(false)),
        ("paused", Value::Bool(false)),
        ("visitor", Value::Bool(false)),
        ("account", Value::from("")),
        ("find_text", Value::from(INPUT)),
    ];
    Command::Put {
        kind: KIND.into(),
        id: window.item.clone(),
        resource: Resource {
            parent: Some(ROOT.into()),
            order: Some("a".into()),
            fields: values
                .into_iter()
                .map(|(name, value)| (name.into(), Cell::One(value)))
                .collect(),
            ..Resource::default()
        },
        stamp: Stamp {
            verb: verb.into(),
            ..app_for(BROWSER, &hex::encode(window.person))
        },
    }
}

async fn write(service: &Workspaces, window: &PageWindow, command: Command) {
    let reply = write_as_app_process(service, &window.workspace, BROWSER, command)
        .await
        .unwrap();
    assert!(matches!(reply, Reply::Written));
}

async fn attach(
    service: &Workspaces,
    window: &PageWindow,
    file: &File,
    restore: bool,
) -> Result<Arc<RetainedPage>, String> {
    service
        .retain_page(
            window.clone(),
            file.try_clone().unwrap(),
            restore,
            Arc::new(WindowReads { writable: true }),
        )
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn retained_page_rebinds_only_the_committed_document_after_the_store_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let (host, workspace, device) = kitchen_kept(dir.path()).await;
    let mut window = installed(&host, &workspace).await;
    let service = host.workspaces();
    let file = memory();
    // The shell learned the item before the first commit reached the service.
    let first = attach(service, &window, &file, false).await.unwrap();
    assert!(bytes(&file).iter().all(|b| *b == 0));
    write(
        service,
        &window,
        page(&window, FIRST, tilo_actions::CREATE_ACTION),
    )
    .await;
    let rebound = attach(service, &window, &file, true).await.unwrap();
    first.closed();
    // The shell link ends. The launcher and the active page keep running.
    rebound.failed();
    drop(rebound);
    write(service, &window, page(&window, CURRENT, "edit-text")).await;
    let kept = bytes(&file);
    assert!(kept.windows(CURRENT.len()).any(|w| w == CURRENT.as_bytes()));
    for absent in [INPUT, FIRST] {
        assert!(!kept.windows(absent.len()).any(|w| w == absent.as_bytes()));
    }
    host.shutdown().await;
    assert!(kept_on_disk(dir.path(), CURRENT.as_bytes()).is_empty());

    let host = started(dir.path(), &device).await;
    declare(&host);
    let service = host.workspaces();
    assert!(
        held_in(service, &workspace, KIND, &window.item)
            .await
            .is_none()
    );
    window.epoch = 12;
    let mut wrong = window.clone();
    wrong.instance = 90;
    assert!(attach(service, &wrong, &file, true).await.is_err());
    let no_reader: Arc<dyn ResourceReads> = service.resource_reads();
    for denied in [no_reader, Arc::new(WindowReads { writable: false })] {
        assert!(
            service
                .retain_page(window.clone(), file.try_clone().unwrap(), true, denied)
                .await
                .is_err(),
            "neither an unavailable reader nor a write denial may be bypassed"
        );
    }
    assert!(
        held_in(service, &workspace, KIND, &window.item)
            .await
            .is_none()
    );
    let id = service
        .workspace(&workspace)
        .await
        .unwrap()
        .lock()
        .await
        .workspace_id();
    let before = host.workspace_documents().retained(id).await.unwrap().len();
    let held = attach(service, &window, &file, true).await.unwrap();
    let doc = held_in(service, &workspace, KIND, &window.item)
        .await
        .unwrap();
    assert!(collab_types::stays_on_device(&doc));
    let get = Command::Get {
        kind: KIND.into(),
        id: window.item.clone(),
    };
    let Reply::Resource(Some(row)) = write_as_app_process(service, &workspace, BROWSER, get)
        .await
        .unwrap()
    else {
        panic!("the same item reads in Browser");
    };
    assert_eq!(row.parent.as_deref(), Some(ROOT));
    assert_eq!(row.scalar("url"), Value::from(CURRENT));
    assert_eq!(row.scalar("title"), Value::from("Reading"));
    assert!(matches!(row.scalar("muted"), Value::Bool(true)));
    assert!(matches!(row.scalar("zoom_level"), Value::Float(1.25)));
    assert_eq!(row.scalar("find_text"), Value::Null);
    assert_eq!(
        host.workspace_documents().retained(id).await.unwrap().len(),
        before
    );
    assert!(held.confirmed());
    held.failed();
    held.closed();
    assert!(
        held_in(service, &workspace, KIND, &window.item)
            .await
            .is_some()
    );
    assert!(bytes(&file).iter().all(|b| *b == 0));
    host.shutdown().await;
    assert!(kept_on_disk(dir.path(), CURRENT.as_bytes()).is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn retained_page_follows_privacy_and_removal_and_rejects_untrusted_memory() {
    let dir = tempfile::tempdir().unwrap();
    let (host, workspace, _) = kitchen_kept(dir.path()).await;
    let window = installed(&host, &workspace).await;
    let service = host.workspaces();
    let file = memory();
    let disk = tempfile::tempfile().unwrap();
    disk.set_len(PAGE_MEMORY_BYTES).unwrap();
    assert!(attach(service, &window, &disk, false).await.is_err());
    let held = attach(service, &window, &file, false).await.unwrap();
    drop(held);
    for url in [
        "about:blank",
        "https://name:secret@example.test/",
        "https:malformed",
    ] {
        write(service, &window, page(&window, url, "edit-text")).await;
        assert!(bytes(&file).iter().all(|b| *b == 0));
    }
    for (name, value) in [
        ("private_window", Value::Bool(true)),
        ("visitor", Value::Bool(true)),
        ("account", Value::from("a website account")),
        ("paused", Value::Bool(true)),
        ("zoom_level", Value::Float(0.0)),
        ("zoom_level", Value::Float(10.0)),
    ] {
        let mut flagged = page(&window, FIRST, "edit-flag");
        if let Command::Put { resource, .. } = &mut flagged {
            resource.fields.insert(name.into(), Cell::One(value));
        }
        write(service, &window, flagged).await;
        assert!(bytes(&file).iter().all(|b| *b == 0), "{name}");
    }
    write(service, &window, page(&window, CURRENT, "edit-text")).await;
    let copy = memory();
    copy.write_all_at(&bytes(&file), 0).unwrap();
    assert!(attach(service, &window, &copy, true).await.is_err());
    let mut changed = page(&window, CURRENT, "edit-flag");
    if let Command::Put { resource, .. } = &mut changed {
        resource
            .fields
            .insert("paused".into(), Cell::One(Value::Bool(true)));
    }
    write(service, &window, changed).await;
    assert!(bytes(&file).iter().all(|b| *b == 0));
    write(service, &window, page(&window, CURRENT, "edit-flag")).await;
    assert!(bytes(&file).iter().any(|b| *b != 0));
    let person = caller_of(service, &workspace)
        .acting()
        .person_id()
        .unwrap()
        .to_owned();
    write(
        service,
        &window,
        Command::Remove {
            kind: KIND.into(),
            id: window.item.clone(),
            stamp: Stamp {
                verb: "$closed".into(),
                ..app_for(BROWSER, &person)
            },
        },
    )
    .await;
    assert!(bytes(&file).iter().all(|b| *b == 0));
    assert!(attach(service, &window, &file, true).await.is_err());
    host.shutdown().await;
}

/// The original shell may still have several mapped windows. A late
/// refusal for one may roll back only its own unconfirmed creation.
#[tokio::test(flavor = "current_thread")]
async fn retained_page_discards_only_an_unchanged_tentative_adoption() {
    let dir = tempfile::tempdir().unwrap();
    let (host, workspace, device) = kitchen_kept(dir.path()).await;
    let window = installed(&host, &workspace).await;
    let mut kept = Vec::new();
    for instance in 1..=4 {
        let slot = memory();
        let page_window = PageWindow {
            instance,
            item: format!("{ROOT}/local-{instance}"),
            ..window.clone()
        };
        write(
            host.workspaces(),
            &page_window,
            page(&page_window, FIRST, tilo_actions::CREATE_ACTION),
        )
        .await;
        let original = attach(host.workspaces(), &page_window, &slot, false)
            .await
            .unwrap();
        drop(original);
        kept.push((page_window, slot));
    }
    host.shutdown().await;
    let host = started(dir.path(), &device).await;
    declare(&host);
    let service = host.workspaces();
    let mut windows = kept.into_iter();
    let (mut missing, file) = windows.next().unwrap();
    // A link to the same daemon found no row. That memory may not
    // come back to life during a later, genuine service restart.
    assert!(attach(service, &missing, &file, true).await.is_err());
    assert!(bytes(&file).iter().all(|b| *b == 0));
    missing.epoch = 12;
    assert!(attach(service, &missing, &file, true).await.is_err());

    let mut restored = Vec::new();
    for (mut page_window, file) in windows {
        page_window.epoch = 12;
        let attachment = attach(service, &page_window, &file, true).await.unwrap();
        restored.push((page_window, file, attachment));
    }
    let mut restored = restored.into_iter();
    let (cancel, cancelled, failed) = restored.next().unwrap();
    let (edit, _, edited) = restored.next().unwrap();
    let (replace, slot, previous) = restored.next().unwrap();

    let current = attach(service, &replace, &slot, true).await.unwrap();
    assert!(!previous.confirmed());
    previous.failed();
    previous.closed();
    assert!(bytes(&slot).iter().any(|b| *b != 0));
    write(service, &edit, page(&edit, CURRENT, "edit-text")).await;
    edited.failed();
    failed.failed();
    assert!(bytes(&cancelled).iter().all(|b| *b == 0));
    assert!(
        held_in(service, &workspace, KIND, &cancel.item)
            .await
            .is_none()
    );
    assert!(
        held_in(service, &workspace, KIND, &edit.item)
            .await
            .is_some()
    );
    assert!(
        held_in(service, &workspace, KIND, &replace.item)
            .await
            .is_some()
    );
    // A subsequent provisional attempt inherits the outstanding
    // confirmation. Only its own refusal may retire that page.
    current.closed();
    assert!(
        held_in(service, &workspace, KIND, &replace.item)
            .await
            .is_none()
    );
    host.shutdown().await;
}
