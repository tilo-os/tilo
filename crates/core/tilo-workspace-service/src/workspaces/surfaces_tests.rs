//! A host decides the changes members make against the app surfaces those
//! changes name, and the workspace is where a surface it lacks comes from: the
//! member that wrote the change answers the host's ask for it, or any other
//! member that has it. What arrived is the workspace's content from then on —
//! a start after this one reads it beside the workspace's state, and a member
//! reading a record an older version of the app started is answered with it.
//!
//! No registry is on this path: a version no registry serves reads as well as
//! one it does.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::significant_drop_tightening,
    reason = "in a test these are the assertion, not a hazard; the host stays live for the whole test"
)]

use neighbour_wire::NeighbourMsg;

use super::fixtures::{hosting_device, test_host};

const APP: &str = "so.tilo.chat";

/// A surface of a version of the app this host does not run: nothing in it
/// matters but its bytes, which no registry has.
fn unserved_surface() -> Vec<u8> {
    b"kind = \"chat.workspace\"\nversion = 1\n# written by a version no registry serves\n".to_vec()
}

/// What the member device `asker` asks the workspace for.
fn want(workspace: &str, asker: &[u8; 32], hash: &str) -> Vec<u8> {
    postcard::to_allocvec(&NeighbourMsg::DocumentContentWants {
        requester: tilo_peer_state::peer_handle(asker),
        cluster_id: workspace.into(),
        wants: vec![neighbour_wire::content::Wanted {
            app_id: APP.into(),
            hash: hash.into(),
            have: Vec::new(),
        }],
    })
    .unwrap()
}

/// What device `member` answers the host with: the surface `bytes`, whole.
fn answer(host: &[u8; 32], member: [u8; 32], workspace: &str, bytes: &[u8]) -> Vec<u8> {
    postcard::to_allocvec(&NeighbourMsg::DocumentContentPieces {
        responder: neighbour_wire::peer_handle(&member),
        requester: neighbour_wire::peer_handle(host),
        cluster_id: workspace.into(),
        pieces: vec![neighbour_wire::content::Piece {
            app_id: APP.into(),
            hash: blake3::hash(bytes).to_hex().to_string(),
            total: u64::try_from(bytes.len()).unwrap(),
            offset: 0,
            bytes: bytes.to_vec(),
        }],
    })
    .unwrap()
}

/// The content the host answers `frames` with to `asker`, or `None` when it keeps none.
fn gathered(frames: &[Vec<u8>], asker: &[u8; 32]) -> Option<Vec<u8>> {
    let mut whole = Vec::new();
    let mut total = None;
    for frame in frames {
        match postcard::from_bytes(frame).unwrap() {
            NeighbourMsg::DocumentContentPieces {
                requester, pieces, ..
            } => {
                assert_eq!(
                    requester,
                    tilo_peer_state::peer_handle(asker),
                    "addressed to whoever asked"
                );
                for piece in pieces {
                    assert_eq!(piece.offset, u64::try_from(whole.len()).unwrap());
                    assert_eq!(*total.get_or_insert(piece.total), piece.total);
                    whole.extend(piece.bytes);
                }
            }
            NeighbourMsg::DocumentContentLacks { .. } => return None,
            other => panic!("pieces of content, or word that the host keeps none: {other:?}"),
        }
    }
    if let Some(total) = total {
        assert_eq!(
            total,
            u64::try_from(whole.len()).unwrap(),
            "every piece of the content arrived"
        );
    }
    Some(whole)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_surface_a_member_answers_with_is_the_workspaces_from_then_on() {
    // The content store it installs is the process's: no other test runs here.
    if !tilo_test_env::in_own_process_here(
        module_path!(),
        "a_surface_a_member_answers_with_is_the_workspaces_from_then_on",
    ) {
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    let content_store = scratch.path().join("surfaces");
    let (key, cert) = hosting_device();
    let host = test_host(scratch.path(), &key, &cert).await;
    let workspaces = host.workspaces().clone();
    let workspace = workspaces.create("Lounge").await.unwrap().workspace;
    // The host's own device is a member of the workspace it founded: an app's code is read by
    // every member that runs the app.
    let asker = cert.device_public_key;
    let surface = unserved_surface();
    let hash = blake3::hash(&surface).to_hex().to_string();

    // Nothing has it: a member asking is told so, not left waiting.
    assert_eq!(
        gathered(
            &workspaces.content_answer(&workspace, &asker, &want(&workspace, &asker, &hash)),
            &asker,
        ),
        None
    );

    // A member's change names it: the host asks the workspace for it, and the
    // member answers the host with its bytes.
    let reached = workspaces.ask_surface(&workspace, APP, &hash).await;
    assert!(reached <= 1, "no members are in a workspace made just now");
    let member = [9; 32];
    workspaces.content_for_host(
        &workspace,
        member,
        &answer(&cert.device_public_key, member, &workspace, &surface),
    );

    // It is the workspace's content now: the host decides with it
    // ([`tilo_workspace_service::surfaces`]) and answers members reading the record it
    // was written with.
    assert_eq!(
        gathered(
            &workspaces.content_answer(&workspace, &asker, &want(&workspace, &asker, &hash)),
            &asker,
        ),
        Some(surface.clone()),
        "the surface the member answered with, whole"
    );

    // Kept beside the workspace's state: a start after this one has it without
    // asking anybody.
    assert_eq!(std::fs::read(content_store.join(&hash)).unwrap(), surface);
    crate::surfaces::keep_in(&content_store);
    assert_eq!(
        gathered(
            &workspaces.content_answer(&workspace, &asker, &want(&workspace, &asker, &hash)),
            &asker,
        ),
        Some(surface),
        "answered after a start that asked nobody"
    );
    assert_eq!(
        gathered(
            &workspaces.content_answer(
                &workspace,
                &asker,
                &want(&workspace, &asker, &"0".repeat(64))
            ),
            &asker,
        ),
        None,
        "a surface nobody answered with is still not kept"
    );

    // Bytes that do not hash to the address they came under are not the
    // surface asked for.
    let other = blake3::hash(b"a version the workspace asked for")
        .to_hex()
        .to_string();
    workspaces.ask_surface(&workspace, APP, &other).await;
    workspaces.content_for_host(
        &workspace,
        member,
        &answer(
            &cert.device_public_key,
            member,
            &workspace,
            b"not those bytes",
        ),
    );
    assert_eq!(
        gathered(
            &workspaces.content_answer(&workspace, &asker, &want(&workspace, &asker, &other)),
            &asker,
        ),
        None
    );

    host.shutdown().await;
}

/// An offer's asks and an agent's principal are the records' actions' alone: the store refuses a
/// direct edit of who an agent acts for, as it refuses any read-only field, and an agent's name
/// still edits.
#[test]
fn an_offer_and_an_agent_keep_what_their_actions_set() {
    use automerge::transaction::{CommitOptions, Transactable as _};
    use automerge::{AutoCommit, ObjType, ROOT};
    use tilo_resource_store::{Proposal, Received, Schema, Stamp, Store, content_id};
    // Why the store refuses a direct edit of the record of `kind` that sets the text at `path`.
    let edit = |kind: &str, path: &[&str]| -> String {
        let surface = super::system_records::records()
            .iter()
            .map(|record| (record.surface)())
            .find(|surface| surface.kind == kind)
            .unwrap_or_else(|| panic!("the system keeps `{kind}`"));
        let (last, above) = path.split_last().unwrap();
        let mut body = AutoCommit::new();
        let mut at = ROOT;
        for key in above {
            at = body.put_object(&at, *key, ObjType::Map).unwrap();
        }
        body.put(&at, *last, "seed").unwrap();
        body.commit_with(
            CommitOptions::default()
                .with_message(tilo_actions::FrameworkChange::Genesis.change_message()),
        );
        let doc_id = content_id("*", kind, "r");
        let mut store = Store::new("5d2e7c1a-9b3f-4e8d-a6c4-1f0b2e3d4c5a");
        store
            .declare(Schema::of_app("so.tilo.workspace", &surface))
            .unwrap();
        store.load(&doc_id, &body.save()).unwrap();
        let mut fork = body.fork();
        fork.put(&at, *last, "forged").unwrap();
        let stamp = Stamp {
            verb: "type".to_owned(),
            invoker: "ada".to_owned(),
            invocation: "a direct edit".to_owned(),
            ..Stamp::default()
        };
        let hash = fork
            .commit_with(CommitOptions::default().with_message(stamp.message()))
            .unwrap();
        let change = fork.get_change_by_hash(&hash).unwrap();
        let received = Received {
            change,
            author: [7; 32],
            claimed: None,
        };
        let refused = store.receive(&doc_id, "*", vec![received], &|_: &Proposal<'_>| true);
        format!("{:?}", refused.unwrap())
    };
    // The asks offer no direct edit at all, and a peer judges an edit a change claims of them by
    // the field: neither writes them.
    let offers = edit(super::record_offers::KIND, &["offers", "o1", "state"]);
    assert!(
        offers.contains("Undeclared"),
        "a viewer's direct edit of the asks: {offers}"
    );
    let surface = super::system_records::records()
        .iter()
        .map(|record| (record.surface)())
        .find(|surface| surface.kind == super::record_offers::KIND)
        .unwrap();
    let asks = [tilo_actions::PathStep::Field("offers".into())];
    assert!(
        !surface.editable(&asks),
        "an edit a change claims of the asks"
    );
    let acts_for = edit("tilo.workspace.agent", &["agents", "a", "acts_for"]);
    assert!(
        acts_for.contains("read-only field agents.a.acts_for"),
        "an editor's direct edit of who an agent acts for: {acts_for}"
    );
    let name = edit("tilo.workspace.agent", &["agents", "a", "name"]);
    assert_eq!(name, "[]", "an agent's name offers an edit");
}
