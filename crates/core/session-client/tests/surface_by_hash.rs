//! A page that holds a record's history written by an app version it does not
//! run asks its workspace for that version's surface by hash, on the same
//! content store it asks for a picture with, keeps it, and decides what waited
//! for it. The hold names the surface as the reason it waits, so a reader is
//! told what a record wants instead of being told it wants its keys.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::too_many_lines,
    clippy::significant_drop_tightening,
    reason = "in a test these are the assertion, not a hazard; one test is one transcript between a native member and a page"
)]

use std::sync::Arc;
use std::time::SystemTime;
use tilo_session_client::{Cmd, Link, Outbox};

use automerge::ReadDoc as _;
use automerge::transaction::Transactable as _;
use collab_types::{
    DocumentMutation, Ed25519PublicKey, OpKind, SignedOp, document_artifact_id,
    document_attestation_id,
};
use tilo_user_identity::{DeviceCapabilities, UserIdentity};
use tilo_workspace_service::workspaces::WorkspaceContent;

use crate::native::NativeDevice;
use crate::support::{
    WORKSPACE, commit_change, commit_edit, enrol, ready, start_host, start_peer, wait_for,
    wait_keyed, workspace,
};

/// The surface the laptop's write names: an app's own compiled surface, a version of it this
/// page does not run, which calls its issues `label`. Each test names a version of its own: the
/// surfaces a process keeps are kept by content for every session in it, so a version another
/// test fetched would be decided at once rather than waited for.
fn older_surface(label: &str) -> Vec<u8> {
    let file = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/surface.json"
    ))
    .unwrap();
    assert!(
        file.contains(r#""label":"Issues""#),
        "the fixture calls its issues Issues"
    );
    let file = file
        .replacen(r#""label":"Issues""#, &format!(r#""label":"{label}""#), 1)
        .into_bytes();
    collab_types::surface::SurfaceFile::compiled(&file).expect("the app's surface is compiled");
    file
}

/// A host that keeps app surfaces, as one that decided changes against them
/// does, answering only once this test lets it: the page's hold on the write,
/// and the request it makes for the surface, are the same while the host has
/// not answered.
struct Keeps {
    bytes: Vec<u8>,
    answers: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
}

impl Keeps {
    /// Let the host answer what it was asked.
    fn answer(&self) {
        let (open, answered) = &*self.answers;
        *open.lock().unwrap() = true;
        answered.notify_all();
    }
}

impl WorkspaceContent for Keeps {
    fn read(&self, _workspace: &str, app: &str, hash: &str) -> Option<Vec<u8>> {
        let (open, answered) = &*self.answers;
        let mut open = open.lock().unwrap();
        while !*open {
            open = answered.wait(open).unwrap();
        }
        (app == "so.tilo.tasks" && hash == blake3::hash(&self.bytes).to_hex().as_str())
            .then(|| self.bytes.clone())
    }
}

/// The tracker's issues record this test's history is written to.
fn issues_route() -> collab_types::DocumentRoute {
    collab_types::DocumentRoute {
        app_id: "so.tilo.tasks".into(),
        ..crate::support::route()
    }
}

/// Whether the page says it holds something for the note, and why.
fn held(peer: &Link) -> Option<String> {
    let note = issues_route();
    let held = format!("held {}/{}:", note.app_id, note.document);
    peer.status()
        .key_state
        .lines()
        .find(|line| line.starts_with(&held))
        .map(str::to_owned)
}

/// Write `note`'s history from the laptop as the tasks app starts one: its issues a unit each,
/// then three issue edits naming `surface`, each with the claim its executor makes, so every
/// edit is decided against that surface. Every write is sealed with the note's content key.
/// The document the history makes.
fn write_history(
    laptop: &NativeDevice,
    note: &collab_types::DocumentRoute,
    surface: &[u8],
) -> automerge::AutoCommit {
    let mut document = automerge::AutoCommit::new();
    let units = document
        .put_object(
            automerge::ROOT,
            collab_types::units::UNIT_INDEX,
            automerge::ObjType::List,
        )
        .unwrap();
    document.insert(&units, 0, "issues/*").unwrap();
    let issues = document
        .put_object(automerge::ROOT, "issues", automerge::ObjType::Map)
        .unwrap();
    commit_change(&mut document);
    let mut writes = vec![(
        DocumentMutation::Snapshot(document.save()),
        None,
        Vec::new(),
    )];
    for issue_number in 1..=3 {
        let issue = format!("issue-{issue_number}");
        let (mutation, claims) = edited(laptop, &mut document, (&issues, &issue), &issue);
        writes.push((mutation, Some(*blake3::hash(surface).as_bytes()), claims));
    }
    send(laptop, note, 1, writes);
    document
}

/// `document` with `key` of `under` set, committed by the laptop's person as the tasks app's
/// edit of `issue`, with the claims its executor makes: an edit the version's footprint covers
/// where `under` is the record's issues and `key` that issue, and one it does not otherwise.
/// The claims name the units an edit of `issue` itself writes, whatever the edit writes: a
/// device without the record's keys reads no more than the claims, and lets an edit outside the
/// footprint in that says it is inside; only a device that opens it sees what it writes.
fn edited(
    laptop: &NativeDevice,
    document: &mut automerge::AutoCommit,
    (under, key): (&automerge::ObjId, &str),
    issue: &str,
) -> (DocumentMutation, Vec<collab_types::ChangeClaim>) {
    let mut before = document.clone();
    let write = |document: &mut automerge::AutoCommit, (under, key): (&automerge::ObjId, &str)| {
        let heads = document.get_heads();
        document.put(under, key, format!("{issue} edited")).unwrap();
        commit_edit(
            document,
            laptop.device.cert.user_public_key,
            "tasks.issues",
            vec![
                tilo_actions::PathStep::Field("issues".to_owned()),
                tilo_actions::PathStep::Item(issue.to_owned()),
            ],
        );
        DocumentMutation::Incremental(document.save_after(&heads))
    };
    let changes =
        |mutation: &DocumentMutation| automerge::Automerge::parse_changes(mutation.data()).unwrap();
    let issues = before.get(automerge::ROOT, "issues").unwrap().unwrap().1;
    let mut scratch = before.fork();
    // The issues' unit, as the surface the write names declares it.
    let declared = [vec!["issues".to_owned(), "*".to_owned()]];
    let units = changes(&write(&mut scratch, (&issues, issue)))
        .iter()
        .map(|change| {
            collab_types::units::written(before.clone(), change, &declared)
                .unwrap()
                .units
        })
        .collect::<Vec<_>>();
    let mutation = write(document, (under, key));
    let claims = changes(&mutation)
        .iter()
        .zip(units)
        .map(|(change, units)| {
            collab_types::ChangeClaim::of_change(change.hash().0, change.message(), units).unwrap()
        })
        .collect();
    (mutation, claims)
}

/// Seal `writes` of `note` with its content key and send them from the laptop, numbered from
/// `first`, each naming the app version it was written under.
fn send(
    laptop: &NativeDevice,
    note: &collab_types::DocumentRoute,
    first: u64,
    writes: Vec<(
        DocumentMutation,
        Option<[u8; 32]>,
        Vec<collab_types::ChangeClaim>,
    )>,
) {
    let artifact = document_artifact_id(&note.app_id, &note.cluster_id, &note.document);
    let laptop_device = laptop.device.key.verifying_key().to_bytes();
    for (seq, (mutation, named, claims)) in (first..).zip(writes) {
        let frame = mutation.encode().unwrap();
        let (metadata, sealed) = laptop.seal(note, &frame);
        let op = SignedOp::new_unsigned_with_encryption(
            sealed,
            artifact,
            Ed25519PublicKey::from_bytes(laptop_device),
            document_attestation_id(&note.app_id, &note.cluster_id, &note.document),
            OpKind::Change,
            SystemTime::now(),
            seq,
            metadata,
        )
        .with_claims(claims)
        .with_surface(named);
        laptop.write(note, op);
    }
}

/// A workspace whose laptop joined, on a server whose content keeps the version of the app that
/// calls its issues `label` ([`older_surface`]), answering once the test lets it.
struct Started {
    root: ed25519_dalek::SigningKey,
    server_device: crate::support::Device,
    server: crate::support::TestHost,
    surface: Vec<u8>,
    keeps: Arc<Keeps>,
    _state: tempfile::TempDir,
}

async fn started(label: &str) -> Started {
    // The page uses no app of its own: every change it receives names a
    // surface it must fetch, the one this test's server keeps.
    tilo_peer_state::decide_with_surfaces(tilo_session_client::surfaces::surfaces(), |_| None);

    let (root, _) = UserIdentity::generate("Ada", 1);
    let server_device = enrol(&root, "home-server", DeviceCapabilities::member());
    let state = tempfile::tempdir().unwrap();
    let server = start_host(
        &root,
        &server_device,
        state.path(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await;
    let declaration = older_surface(label);
    let keeps = Arc::new(Keeps {
        bytes: declaration.clone(),
        answers: Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new())),
    });
    server
        .server
        .workspaces()
        .unwrap()
        .serve_content(keeps.clone());
    Started {
        root,
        server_device,
        server,
        surface: declaration,
        keeps,
        _state: state,
    }
}

/// `laptop` joined to the workspace's group, as its owner.
async fn joined(started: &Started, laptop: crate::support::Device) -> NativeDevice {
    crate::support::place(&started.server.server, (&laptop.cert, &laptop.key)).await;
    let mut laptop = NativeDevice::start(
        &started.server.server,
        started.root.verifying_key().to_bytes(),
        laptop,
        workspace(),
    )
    .await;
    laptop.join().await;
    laptop
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_page_fetches_the_surface_the_history_it_holds_was_written_with_and_decides_it() {
    let started = started("Issues").await;
    let Started {
        root,
        server_device,
        server,
        surface,
        keeps,
        ..
    } = &started;
    let laptop = enrol(root, "laptop", DeviceCapabilities::primary());
    let browser = enrol(root, "browser", DeviceCapabilities::member());

    // The laptop joins the group the host founded, announces itself and
    // writes the record's history, sealed and naming the other version's
    // surface.
    let note = issues_route();
    let laptop = Box::pin(joined(&started, laptop)).await;
    let document = write_history(&laptop, &note, surface);
    let issues = document.get(automerge::ROOT, "issues").unwrap().unwrap().1;

    // The page joins: it asks for the workspace's keys though it holds the
    // note's first write, undecided, and the host admits it.
    let page = start_peer(
        server.iroh(),
        browser.cert.clone(),
        server_device.cert.clone(),
        browser.key.clone(),
    );
    page.join_placed(WORKSPACE, "Workspace").unwrap();
    ready(&[&page]).await;
    wait_keyed(&page, &note).await;

    // The page holds the write for the surface it does not run, and says so:
    // it waits for the app surface alone, not for keys or governance.
    wait_for("the write held for its app surface", || {
        let held = held(&page);
        async move {
            held.is_some_and(|held| held.contains("for its app surface"))
                .then_some(())
        }
    })
    .await;
    let opened = crate::support::resource_of(&page, &note).expect("the record's start is opened");
    assert_eq!(
        opened.length(&issues),
        0,
        "no issue edit is opened before its surface arrives"
    );

    // The page asked its workspace for that surface. The host answers, and
    // what the page waited for is decided: it is the bytes hashed to the
    // address asked for that decide it, which the page keeps by that hash.
    keeps.answer();
    crate::support::holds(&page, &note, &document).await;
    wait_for("nothing held for the note", || async {
        held(&page).is_none().then_some(())
    })
    .await;
    assert_eq!(
        tilo_session_client::surfaces::read("so.tilo.tasks", &blake3::hash(surface).to_hex()),
        Some(surface.clone()),
        "the page keeps the surface it fetched, by its hash"
    );
}

/// A device of the person's joins a workspace on their server with nothing kept from before,
/// as one the server's agents run on does. A note an older version of its app wrote is decided
/// once that device has the version's compiled declaration, which the server's content keeps
/// and answers it with. The device dials under a key of its own: a session under the server's own key would dial
/// the server's own endpoint, which no device does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_of_the_persons_decides_what_an_older_version_wrote_once_the_servers_content_answers()
 {
    let started = started("Tasks").await;
    let laptop = enrol(&started.root, "laptop", DeviceCapabilities::primary());
    let laptop = Box::pin(joined(&started, laptop)).await;
    let notes: Vec<_> = ["note-1", "note-2"]
        .into_iter()
        .map(|document| collab_types::DocumentRoute {
            document: document.into(),
            ..issues_route()
        })
        .collect();
    let written: Vec<_> = notes
        .iter()
        .map(|note| write_history(&laptop, note, &started.surface))
        .collect();

    // The agents' device joins with an empty copy, handed the workspace's keys.
    let device = enrol(&started.root, "agents", DeviceCapabilities::member());
    let agents = start_peer(
        started.server.iroh(),
        device.cert.clone(),
        started.server_device.cert.clone(),
        device.key.clone(),
    );
    agents
        .engine()
        .hand_keys(workspace(), laptop.peer.content_keys().unwrap());
    agents.join_placed(WORKSPACE, "Workspace").unwrap();
    ready(&[&agents]).await;

    // Both notes wait for the one surface before the server answers.
    wait_for("both notes held for their app surface", || {
        let held = agents.status().key_state;
        let waiting = notes.iter().all(|note| {
            held.lines().any(|line| {
                line.starts_with(&format!("held {}/{}:", note.app_id, note.document))
                    && line.contains("for its app surface")
            })
        });
        async move { waiting.then_some(()) }
    })
    .await;
    started.keeps.answer();
    for (note, document) in notes.iter().zip(&written) {
        crate::support::holds(&agents, note, document).await;
    }
    wait_for("nothing held for either note", || {
        let held = agents.status().key_state;
        async move { (!held.contains("for its app surface")).then_some(()) }
    })
    .await;
}

/// A record sealed from its first write reads each edit its app version lets its writer make,
/// decided over the record the history before it opens to: the copy a device keeps of a sealed
/// record holds none of its writes. An edit outside the version's footprint is refused, kept as
/// the device's verdict where the shell shows refusals, and the edit after it, which does not
/// build on it, is decided without it. A device that receives the edit as it is written and one
/// that joins after it and opens it from the history read the same record, and each files its
/// own verdict on the edit: one already filed by another device does not stand in for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sealed_record_reads_the_edits_its_version_allows_and_names_the_one_it_does_not() {
    let started = started("Sealed issues").await;
    started.keeps.answer();
    let laptop = enrol(&started.root, "laptop", DeviceCapabilities::primary());
    let laptop = Box::pin(joined(&started, laptop)).await;
    let writer = laptop.device.key.verifying_key().to_bytes();
    let note = issues_route();
    let mut document = write_history(&laptop, &note, &started.surface);
    let issues = document.get(automerge::ROOT, "issues").unwrap().unwrap().1;
    let page_of = |label: &str| {
        let device = enrol(&started.root, label, DeviceCapabilities::member());
        let page = start_peer(
            started.server.iroh(),
            device.cert.clone(),
            started.server_device.cert.clone(),
            device.key,
        );
        page.join_placed(WORKSPACE, "Workspace").unwrap();
        page
    };
    let verdict = |page: &Link| {
        page.engine()
            .owner()
            .write_refusals(workspace())
            .into_iter()
            .filter(|refusal| {
                refusal.author == writer
                    && refusal.by == page.engine().identity().device_cert.device_public_key
            })
            .map(|refusal| refusal.seq)
            .collect::<Vec<_>>()
    };

    // A member's page reads all three edits.
    let page = page_of("browser");
    ready(&[&page]).await;
    page.send(Cmd::OpenRoute(note.clone())).unwrap();
    wait_keyed(&page, &note).await;
    crate::support::holds(&page, &note, &document).await;

    // The laptop edits the record's title, outside what editing an issue may write.
    let named = Some(*blake3::hash(&started.surface).as_bytes());
    let mut outside = document.fork();
    let refused = edited(
        &laptop,
        &mut outside,
        (&automerge::ROOT, "title"),
        "issue-1",
    );
    send(&laptop, &note, 5, vec![(refused.0, named, refused.1)]);

    // The page keeps its verdict on the title, which shows until the author's next write lands,
    // and reads nothing of it.
    wait_for("the page's verdict on the title edit", || {
        let refused = verdict(&page);
        async move { (refused == [5]).then_some(()) }
    })
    .await;
    let read = crate::support::resource_of(&page, &note).unwrap();
    assert!(
        read.get(automerge::ROOT, "title").unwrap().is_none(),
        "nothing of the refused edit reads"
    );

    // Another member's page joins after the edit, opens it from the history once its keys
    // arrive, and keeps the same verdict.
    let later = page_of("tablet");
    ready(&[&later]).await;
    later.send(Cmd::OpenRoute(note.clone())).unwrap();
    wait_keyed(&later, &note).await;
    crate::support::holds(&later, &note, &document).await;
    wait_for("the later page's verdict on the title edit", || {
        let refused = verdict(&later);
        async move { (refused == [5]).then_some(()) }
    })
    .await;
    // The later page sends the verdict it kept as it keeps it: the writer reads it with nothing
    // else of the workspace changed after it to carry it there.
    let by = later.engine().identity().device_cert.device_public_key;
    wait_for("the writer to read the later page's verdict", || {
        let read = laptop.link.read(|peer| {
            peer.workspace()
                .write_refusals()
                .iter()
                .any(|refusal| refusal.by == by && refusal.author == writer && refusal.seq == 5)
        });
        async move { read.then_some(()) }
    })
    .await;

    // A fourth issue on the record without the title is decided without it, alike on both.
    let fourth = edited(&laptop, &mut document, (&issues, "issue-4"), "issue-4");
    send(&laptop, &note, 6, vec![(fourth.0, named, fourth.1)]);
    let mut here = crate::support::holds(&page, &note, &document).await;
    let mut there = crate::support::holds(&later, &note, &document).await;
    assert_eq!(
        there.get_heads(),
        here.get_heads(),
        "both devices read the same record"
    );
    for read in [&here, &there] {
        assert!(read.get(automerge::ROOT, "title").unwrap().is_none());
    }
}
