//! A copy of a person's workspace that arrives by join, on another device of theirs: the device
//! that made the workspace founded the group their own records seal under, and the copy joins
//! that group rather than founding a second one, which would leave each device's private records
//! sealed where the other cannot open them.
#![allow(
    clippy::large_futures,
    reason = "a fixture failing is its test failing, and each test keeps both devices to the end"
)]

use std::collections::BTreeMap;
use std::sync::Arc;

use collab_types::store::wire::Command;
use collab_types::store::{Cell, Resource, Value};

use super::*;
use crate::workspaces::GroupKeys;
use crate::workspaces::fixtures::{
    TestGroupKeys, TestHost, declare_app, device_cert, runs_app, test_host_holding,
    test_host_holding_as_member,
};
use crate::workspaces::remake::Remade;
use crate::workspaces::resources::Restored;
use crate::workspaces::still_arriving::WaitingFor;

/// The app and type of the person's own notes the tests write.
const APP: &str = "test.own";
const NOTE: &str = "tl.test.own.Note";

/// Three more kinds of the person's own records, each kept in a document of its own.
const MEMO: &str = "tl.test.own.Memo";
const TASK: &str = "tl.test.own.Task";
const IDEA: &str = "tl.test.own.Idea";

/// The compiled surface of notes, memos, tasks and ideas, whose writes name who reads them.
fn surface() -> Vec<u8> {
    let kind = |kind: &str| {
        serde_json::json!({
            "kind": kind,
            "label": kind.rsplit('.').next(),
            "version": 1,
            "fields": [{"path": "text", "type": "text"}],
            "verbs": [{"id": "type", "kind": "undoable"}],
        })
    };
    let file = serde_json::json!({"resources": [kind(NOTE), kind(MEMO), kind(TASK), kind(IDEA)]});
    collab_types::surface::canonical(&file).into_bytes()
}

/// The reader set of `workspaces`' person alone.
fn own_readers(workspaces: &Workspaces) -> String {
    collab_types::Readers::people([workspaces.signing_device().cert.user_public_key])
        .expect("a person")
        .text()
}

/// Write the note `id` saying `text`, read by its author alone, as `workspaces`' device: held
/// until the keys it seals under are here.
async fn write_note(workspaces: &Workspaces, workspace: &str, id: &str, text: &str) {
    write_record(workspaces, workspace, (NOTE, id), text).await;
}

/// Write the record `id` of `kind` saying `text`, read by its author alone, as `workspaces`'
/// device: held until the keys it seals under are here.
async fn write_record(
    workspaces: &Workspaces,
    workspace: &str,
    (kind, id): (&str, &str),
    text: &str,
) {
    let command = Command::Put {
        kind: kind.to_owned(),
        id: id.to_owned(),
        resource: Resource {
            readers: own_readers(workspaces),
            parent: None,
            order: None,
            fields: BTreeMap::from([("text".to_owned(), Cell::One(Value::from(text)))]),
            read: None,
        },
        stamp: typed_by(workspaces),
    };
    write(workspaces, workspace, &command).await;
}

/// Write the record `id` of `kind` saying `text` under the record `parent`, as `app`'s device: a
/// resource in the document that holds the parent's children, which a copy may hold already.
async fn write_child_of(
    workspaces: &Workspaces,
    workspace: &str,
    app: &str,
    (kind, id): (&str, &str),
    parent: &str,
    text: &str,
) {
    let state = workspaces
        .workspace(workspace)
        .await
        .expect("the workspace");
    let command = Command::Put {
        kind: kind.to_owned(),
        id: id.to_owned(),
        resource: Resource {
            readers: own_readers(workspaces),
            parent: Some(parent.to_owned()),
            order: None,
            fields: BTreeMap::from([("text".to_owned(), Cell::One(Value::from(text)))]),
            read: None,
        },
        stamp: typed_by(workspaces),
    };
    let command = &command;
    crate::workspaces::wanted_keys::write_with_keys(&state, move |mut hosted| async move {
        let writes = tilo_resource_store::wire::draft(
            &mut workspaces.store_of(&mut hosted),
            command.clone(),
        )
        .map_err(|refused| refused.error.to_string())?;
        workspaces
            .keep_writes(hosted, workspaces.signing_device(), app, writes, None)
            .await
            .map(|_| ())
    })
    .await
    .expect("the child record is written");
}

/// Declare every type `surface`, a compiled surface file, declares for `app` on `workspaces`'
/// own store, beside what the versions the workspace ran declare: a device writing past its
/// workspace's versions, as one misbehaving or out of step with the workspace does.
async fn declare_surface_beyond_versions(
    workspaces: &Workspaces,
    workspace: &str,
    app: &str,
    surface: &[u8],
) {
    let state = workspaces
        .workspace(workspace)
        .await
        .expect("the workspace");
    let mut hosted = state.lock().await;
    let file = collab_types::surface::SurfaceFile::compiled(surface).expect("the surface reads");
    let mut store = workspaces.store_of(&mut hosted);
    for resource in &file.resources {
        store
            .declare(tilo_resource_store::Schema::of_app(app, resource))
            .expect("the store takes the kind");
    }
}

/// The signature and sequence number of the last frame `workspaces` keeps of `document` in
/// `workspace`.
async fn last_frame_of(
    workspaces: &Workspaces,
    workspace: &str,
    document: &str,
) -> (collab_types::Signature, u64) {
    let id = WorkspaceId::parse(workspace).expect("a workspace id");
    let frames = workspaces
        .workspace_documents()
        .retained(id)
        .await
        .expect("the writer keeps what it wrote");
    frames
        .iter()
        .rev()
        .find_map(
            |frame| match neighbour_wire::NeighbourMsg::decode(&frame.body) {
                Ok(neighbour_wire::NeighbourMsg::AppDocument {
                    document_id,
                    envelope,
                    ..
                }) if document_id == document => Some((envelope.signature, envelope.seq)),
                _ => None,
            },
        )
        .expect("the writer keeps a frame of the record")
}

/// Whether `workspaces` keeps the frame signed `signature` of `workspace`.
async fn retains_signature(
    workspaces: &Workspaces,
    workspace: &str,
    signature: collab_types::Signature,
) -> bool {
    let Some(id) = WorkspaceId::parse(workspace) else {
        return false;
    };
    workspaces
        .workspace_documents()
        .retained(id)
        .await
        .is_ok_and(|frames| {
            frames.iter().any(|frame| {
                matches!(
                    neighbour_wire::NeighbourMsg::decode(&frame.body),
                    Ok(neighbour_wire::NeighbourMsg::AppDocument { envelope, .. })
                        if envelope.signature == signature
                )
            })
        })
}

/// Type `key` at `at` in the content of the note `id`, as `workspaces`' device: one keystroke, a
/// write of its own, each building on the one before.
async fn type_key(workspaces: &Workspaces, workspace: &str, id: &str, (at, key): (usize, char)) {
    let command = Command::Edit {
        kind: NOTE.to_owned(),
        id: id.to_owned(),
        edits: vec![collab_types::store::wire::Edit::Splice {
            field: "text".to_owned(),
            at,
            delete: 0,
            insert: key.to_string(),
        }],
        stamp: typed_by(workspaces),
    };
    write(workspaces, workspace, &command).await;
}

/// The stamp of what `workspaces`' person types.
fn typed_by(workspaces: &Workspaces) -> tilo_resource_store::Stamp {
    tilo_resource_store::Stamp {
        verb: "type".to_owned(),
        invoker: hex::encode(workspaces.signing_device().cert.user_public_key),
        ..tilo_resource_store::Stamp::default()
    }
}

/// Write `command` as `workspaces`' device: held until the keys it seals under are here.
async fn write(workspaces: &Workspaces, workspace: &str, command: &Command) {
    let state = workspaces
        .workspace(workspace)
        .await
        .expect("the workspace");
    crate::workspaces::wanted_keys::write_with_keys(&state, move |mut hosted| async move {
        let writes = tilo_resource_store::wire::draft(
            &mut workspaces.store_of(&mut hosted),
            command.clone(),
        )
        .map_err(|refused| refused.error.to_string())?;
        workspaces
            .keep_writes(hosted, workspaces.signing_device(), APP, writes, None)
            .await
            .map(|_| ())
    })
    .await
    .expect("the note is written");
}

/// Whether `workspaces` reads the note `id` as its person.
async fn reads_note(workspaces: &Workspaces, workspace: &str, id: &str) -> bool {
    reads_record(workspaces, workspace, (NOTE, id)).await
}

/// Whether `workspaces` reads the record `id` of `kind` as its person.
async fn reads_record(workspaces: &Workspaces, workspace: &str, (kind, id): (&str, &str)) -> bool {
    let Ok(state) = workspaces.workspace(workspace).await else {
        return false;
    };
    let mut hosted = state.lock().await;
    let who = hex::encode(workspaces.signing_device().cert.user_public_key);
    let store = workspaces.store_of(&mut hosted);
    let get = Command::Get {
        kind: kind.to_owned(),
        id: id.to_owned(),
    };
    matches!(
        tilo_resource_store::wire::read(&store, &get, &tilo_resource_store::wire::reads_as(&who)),
        Some(collab_types::store::wire::Reply::Resource(Some(_)))
    )
}

/// What `workspaces` reads typed into the content of the note `id`, as its person: `None` while it
/// reads none.
async fn typed_text(workspaces: &Workspaces, workspace: &str, id: &str) -> Option<String> {
    content_text(workspaces, workspace, (NOTE, id)).await
}

/// [`typed_text`] of the record `id` of `kind`.
async fn content_text(
    workspaces: &Workspaces,
    workspace: &str,
    (kind, id): (&str, &str),
) -> Option<String> {
    let state = workspaces.workspace(workspace).await.ok()?;
    let mut hosted = state.lock().await;
    let who = hex::encode(workspaces.signing_device().cert.user_public_key);
    let store = workspaces.store_of(&mut hosted);
    let content = Command::Content {
        kind: kind.to_owned(),
        id: id.to_owned(),
    };
    let reads = tilo_resource_store::wire::reads_as(&who);
    let Some(collab_types::store::wire::Reply::Content(Some(content))) =
        tilo_resource_store::wire::read(&store, &content, &reads)
    else {
        return None;
    };
    content["text"].as_str().map(str::to_owned)
}

/// Ada's home device, which made her workspace and wrote a note of her own there, and the
/// workspace.
pub(crate) async fn home(dir: &std::path::Path, keys: Arc<TestGroupKeys>) -> (TestHost, String) {
    let (key, cert) = hosting_device();
    let home = test_host_holding(dir, &key, &cert, keys).await;
    let created = home
        .workspaces()
        .create("Ada's")
        .await
        .expect("a workspace");
    declare_app(&home, APP, &surface());
    runs_app(home.workspaces(), &created.workspace, APP)
        .await
        .expect("the workspace runs the app");
    write_note(home.workspaces(), &created.workspace, "home", "from home").await;
    (home, created.workspace)
}

/// Ada's desk, another device of hers, holding `workspace` as a copy `home` serves, once that
/// copy runs the app.
pub(crate) async fn desk_joins(
    dir: &std::path::Path,
    home: &TestHost,
    workspace: &str,
    keys: Arc<TestGroupKeys>,
) -> TestHost {
    device_joins(dir, home, workspace, keys, "desk").await
}

/// [`desk_joins`] for another device of Ada's, named `name`.
async fn device_joins(
    dir: &std::path::Path,
    home: &TestHost,
    workspace: &str,
    keys: Arc<TestGroupKeys>,
    name: &str,
) -> TestHost {
    let (key, cert) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        name,
        DeviceCapabilities::member(),
    );
    let desk = test_host_holding_as_member(dir, &key, &cert, keys).await;
    declare_app(&desk, APP, &surface());
    let hint = {
        let state = home.workspaces().workspace(workspace).await.unwrap();
        let hosted = state.lock().await;
        home.workspaces()
            .transport_hint(&hosted)
            .expect("the home device's address")
    };
    desk.workspaces()
        .hold_as_member(WorkspaceId::parse(workspace).unwrap(), &hint)
        .await
        .expect("the desk holds the workspace");
    // The person writes in the app once the desk's copy runs it, as it shows it to them only then.
    tilo_test_env::within("the desk runs the app", async {
        while !desk
            .workspaces()
            .runs_app(workspace, APP)
            .await
            .unwrap_or(false)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    desk
}

/// Ada's desk joins the workspace her home device made, which founded her own reader group as it
/// wrote her note. The desk asks to be let into that group and founds none; while it waits it says
/// it waits on the home device for keys, and a note it writes meanwhile is held. Once the group
/// lets it in, the held note lands where the home device reads it, the desk reads the home
/// device's note, and the group has one genesis.
#[tokio::test]
async fn a_joined_copy_founds_no_reader_group_and_its_held_write_lands_once_let_in() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    assert_eq!(home_keys.founded(&workspace, &readers), 1);

    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    let home_device = hex::encode(home.workspaces().signing_device().cert.device_public_key);
    tilo_test_env::within("the desk waits on the home device for its keys", async {
        loop {
            let waiting = desk.workspaces().still_arriving().waits.iter().any(|wait| {
                wait.workspace == workspace
                    && wait.device == home_device
                    && wait.what == WaitingFor::Keys
                    && wait.label == "home"
            });
            if desk_keys.joins(&workspace, &readers) && waiting {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;

    // A note the person writes on the desk right away is held for the keys, not founded under.
    let writing = {
        let (desk, workspace) = (desk.workspaces().clone(), workspace.clone());
        tokio::spawn(async move { write_note(&desk, &workspace, "desk", "from the desk").await })
    };
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert!(!writing.is_finished(), "the note waits for the keys");
    assert_eq!(desk_keys.founded(&workspace, &readers), 0);

    // The group lets the desk in.
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    tilo_test_env::within("the held note is written", writing)
        .await
        .expect("the write's task");
    tilo_test_env::within("each device reads the other's note", async {
        loop {
            if reads_note(home.workspaces(), &workspace, "desk").await
                && reads_note(desk.workspaces(), &workspace, "home").await
                && desk.workspaces().still_arriving().waits.is_empty()
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    assert_eq!(
        home_keys.founded(&workspace, &readers) + desk_keys.founded(&workspace, &readers),
        1,
        "one genesis of the person's own reader group"
    );
    assert_eq!(desk.workspaces().remakes(), (0, 0), "nothing to make again");
    assert_eq!(home.workspaces().remakes(), (0, 0), "nothing to make again");
    desk.shutdown().await;
    home.shutdown().await;
}

/// Ada types a word into her note on her home device, a key at a time, and stops. Her last key
/// lands on her desk while the desk's key service is in a pass of its own: the keys that open it
/// were there all along, so no change of them comes, and nothing more is typed to come after it.
/// The desk takes the key in once the pass is over: it reads the whole word.
#[tokio::test]
async fn a_key_that_lands_while_the_copys_key_service_is_busy_is_taken_in_after_the_pass() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    tilo_test_env::within("the desk reads the home device's note", async {
        while !reads_note(desk.workspaces(), &workspace, "home").await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;

    let typed = "later";
    for (at, key) in typed.chars().enumerate() {
        let busy = at + 1 == typed.len();
        if busy {
            desk_keys.key_service_in_a_pass(1);
        }
        type_key(home.workspaces(), &workspace, "home", (at, key)).await;
        if busy {
            // The key lands on the desk while its service is in the pass: the desk's look for
            // the keys that open it answers busy.
            tilo_test_env::within("the desk looks for the key's keys in the pass", async {
                while desk_keys.in_a_pass() {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            })
            .await;
        }
    }
    assert_eq!(
        typed_text(home.workspaces(), &workspace, "home")
            .await
            .as_deref(),
        Some(typed)
    );
    tilo_test_env::within("the desk reads every key typed", async {
        while typed_text(desk.workspaces(), &workspace, "home")
            .await
            .as_deref()
            != Some(typed)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    desk.shutdown().await;
    home.shutdown().await;
}

/// Ada's own reader group founded twice: her home device founded it as it wrote her records, and
/// another device of hers founded it too before either heard of the other. The group settled on
/// the other genesis, so the home device holds the winner's keys now, and the records it wrote
/// before are sealed under keys no device holds any more. `more` are the records it wrote besides
/// its note.
async fn home_whose_genesis_lost(
    dir: &std::path::Path,
    more: &[(&str, &str)],
) -> (TestHost, String, Arc<TestGroupKeys>, String) {
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(dir, Arc::clone(&home_keys)).await;
    for record in more {
        write_record(home.workspaces(), &workspace, *record, "from home").await;
    }
    let readers = own_readers(home.workspaces());
    let winner = TestGroupKeys::of_reader_sets();
    GroupKeys::group_keys(&winner, &workspace, &readers, true)
        .await
        .expect("an answer")
        .expect("the other genesis");
    assert_eq!(home_keys.founded(&workspace, &readers), 1);
    assert_eq!(
        winner.founded(&workspace, &readers),
        1,
        "two geneses of one group"
    );
    home_keys.hand_group_of(&winner, &workspace, &readers);
    (home, workspace, home_keys, readers)
}

/// The desk joins after the group settled on the genesis the home device's records were not sealed
/// under: a note, a memo, a task and an idea, each kept in a document of its own. It holds them
/// and opens none, and asks the home device to make each again under the keys that won: once for
/// each write, and the home device makes each again once. Then the desk reads them all.
#[tokio::test]
async fn writes_sealed_under_a_genesis_that_lost_are_made_again_once_by_their_author() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let more = [(MEMO, "memo"), (TASK, "task"), (IDEA, "idea")];
    let (home, workspace, home_keys, readers) =
        home_whose_genesis_lost(home_dir.path(), &more).await;
    let records = [
        (NOTE, "home"),
        (MEMO, "memo"),
        (TASK, "task"),
        (IDEA, "idea"),
    ];

    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let mut read = Vec::new();
        for record in records {
            read.push(reads_record(desk.workspaces(), &workspace, record).await);
        }
        let waits = desk.workspaces().still_arriving().waits;
        if read.iter().all(|read| *read) && waits.is_empty() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the desk reads every record, made again: read {read:?}, waits {waits:?}, desk {:?}, home {:?} {:?}",
            desk.workspaces().remakes(),
            home.workspaces().remakes(),
            home.workspaces().remake_answers(),
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
        desk.workspaces().remakes(),
        (4, 0),
        "the desk asked once for each write"
    );
    assert_eq!(
        home.workspaces().remakes(),
        (0, 4),
        "the home device made each again once"
    );
    assert_eq!(desk_keys.founded(&workspace, &readers), 0);
    desk.shutdown().await;
    home.shutdown().await;
}

/// The home device's genesis of Ada's own reader group loses, but the keys that won reach it only
/// after the desk asked for its note: what it makes again then is sealed under the keys that lost,
/// which the desk cannot open either, and asked again it has made it already. Once the winner's
/// keys reach it, it makes the note again under them, and the desk reads it.
#[tokio::test]
async fn a_write_made_again_before_its_author_holds_the_keys_that_won_is_made_again_once_it_does() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let winner = TestGroupKeys::of_reader_sets();
    GroupKeys::group_keys(&winner, &workspace, &readers, true)
        .await
        .expect("an answer")
        .expect("the other genesis");

    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&winner, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    // The desk cannot open what the home device made again either, and asks for that too: the
    // home device made the note already under the keys it holds.
    tilo_test_env::within(
        "the home device made the note again under its own keys",
        async {
            while home.workspaces().remake_answers() != [Remade::Made, Remade::Already] {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        },
    )
    .await;
    assert!(
        !reads_note(desk.workspaces(), &workspace, "home").await,
        "the note made again under keys that lost does not open on the desk"
    );

    home_keys.hand_group_of(&winner, &workspace, &readers);
    tilo_test_env::within("the desk reads the note made again", async {
        while !reads_note(desk.workspaces(), &workspace, "home").await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    desk.shutdown().await;
    home.shutdown().await;
}

/// The note as a window of `workspaces`' device whose changes are `window`'s has it: started from
/// the first change every device derives for it, then saying `text`. Each change is typed by the
/// device's person.
fn window_note(workspaces: &Workspaces, window: &[u8], text: &str) -> Vec<u8> {
    use automerge::transaction::{CommitOptions, Transactable as _};
    let typed = tilo_resource_store::Stamp {
        verb: "type".to_owned(),
        invoker: hex::encode(workspaces.signing_device().cert.user_public_key),
        invocation: "typing".to_owned(),
        ..tilo_resource_store::Stamp::default()
    };
    let mut note =
        automerge::AutoCommit::new().with_actor(automerge::ActorId::from(b"genesis".to_vec()));
    note.put(automerge::ROOT, "text", "").unwrap();
    note.commit_with(
        CommitOptions::default()
            .with_message(typed.message())
            .with_time(0),
    );
    note.set_actor(automerge::ActorId::from(window.to_vec()));
    note.put(automerge::ROOT, "text", text).unwrap();
    note.commit_with(CommitOptions::default().with_message(typed.message()));
    note.save()
}

/// Write `changes` of the record `id` of `kind` as a window of `workspaces`' device sends them.
async fn window_writes(
    workspaces: &Workspaces,
    workspace: &str,
    (kind, id): (&str, &str),
    changes: Vec<u8>,
) -> Result<collab_types::store::wire::Reply, String> {
    let device = workspaces.signing_device();
    let caller = tilo_actions::remote::Caller::authenticated(
        device.cert.user_public_key,
        device.cert.device_public_key,
    )
    .in_workspace(workspace);
    let context =
        tilo_broker_core::services::ResourceRequestContext::authenticated(APP, workspace, caller)
            .on_record(id)
            .of_kind(Some(kind.to_owned()));
    workspaces
        .resource_command(tilo_broker_core::services::Decided::by_the_test_device(
            context,
            Command::RecordChange {
                record: Some(id.to_owned()),
                changes: collab_types::store::wire::Bytes(changes),
                more: false,
                commit: None,
            },
        ))
        .await
}

/// A window on Ada's desk founds a note from the first change every device derives for it.
/// Another window, which started the note from that same first change, writes it in turn: the
/// store holds that change already, so only the window's own is written, and the write is
/// answered rather than drafted again for good.
#[tokio::test]
async fn a_write_carrying_the_first_change_the_copy_holds_already_writes_only_its_own() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;

    window_writes(
        desk.workspaces(),
        &workspace,
        (NOTE, "shared"),
        window_note(desk.workspaces(), b"first window", "first"),
    )
    .await
    .expect("the first window founds the note");
    let written = tilo_test_env::within(
        "the second window's write is answered",
        window_writes(
            desk.workspaces(),
            &workspace,
            (NOTE, "shared"),
            window_note(desk.workspaces(), b"second window", "second"),
        ),
    )
    .await;
    written.expect("the second window's change of the note is kept");
    desk.shutdown().await;
    home.shutdown().await;
}

/// The desk joins before the group lets it in, so it keeps the home device's note unopened. Its
/// first pass reads the whole history; once the keys arrive, a pass tries only what it could not
/// open, and a pass after it took that in tries nothing.
#[tokio::test]
async fn a_change_of_keys_tries_only_what_the_copy_could_not_open() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    let home_device = hex::encode(home.workspaces().signing_device().cert.device_public_key);
    let tried = || crate::workspaces::member::recalls::tried_of(&workspace);
    tilo_test_env::within(
        "the desk keeps the home device's note for its keys",
        async {
            loop {
                let waiting = desk.workspaces().still_arriving().waits.iter().any(|wait| {
                    wait.workspace == workspace
                        && wait.device == home_device
                        && wait.what == WaitingFor::Keys
                        && wait.label == "home"
                });
                if waiting && !tried().is_empty() {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        },
    )
    .await;
    // With the source offline only a replay of the retained write can open the note.
    // A second delivery over the live link could otherwise race the key change.
    home.shutdown().await;
    let before_the_keys = tried().len();

    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    tilo_test_env::within("the desk reads the home device's note", async {
        while !reads_note(desk.workspaces(), &workspace, "home").await
            || !tried()[before_the_keys..].iter().any(|frames| *frames > 0)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    desk.workspaces().take_in_what_keys_open(&workspace).await;

    let workspaces = desk.workspaces();
    let workspace_id = workspaces
        .workspace(&workspace)
        .await
        .expect("the desk's copy")
        .lock()
        .await
        .workspace_id();
    let history = workspaces
        .inner
        .records
        .retained_after(workspace_id, &[])
        .await
        .expect("the history the desk keeps")
        .len();
    let since = tried().split_off(before_the_keys);
    assert!(
        since.iter().any(|frames| *frames > 0),
        "a pass as the keys arrived tried the note: {since:?}"
    );
    assert!(
        since.iter().all(|frames| *frames < history),
        "no pass after the first read the whole history of {history}: {since:?}"
    );
    assert_eq!(
        since.last(),
        Some(&0),
        "a pass after the note was taken in tries nothing: {since:?}"
    );
    desk.shutdown().await;
}

/// The ask the home device would be sent for its note `note`, by the device `requester`, naming
/// `author` as the note's writer.
async fn ask_for(
    home: &TestHost,
    workspace: &str,
    note: &str,
    requester: [u8; 32],
    author: [u8; 32],
) -> neighbour_wire::NeighbourMsg {
    let state = home.workspaces().workspace(workspace).await.unwrap();
    let mut hosted = state.lock().await;
    let document = home
        .workspaces()
        .store_of(&mut hosted)
        .content_doc(NOTE, note)
        .expect("the note's document");
    neighbour_wire::NeighbourMsg::WriteRemakeWanted {
        requester: neighbour_wire::peer_handle(&requester),
        cluster_id: workspace.to_owned(),
        app_id: APP.to_owned(),
        document_id: document,
        author,
        seq: 1,
        epoch: 0,
    }
}

/// A device that is none of the workspace's asks the home device to make its note again: the ask
/// is refused, and nothing is made.
#[tokio::test]
async fn an_ask_from_a_device_of_no_reader_is_refused_and_makes_nothing() {
    let home_dir = tempfile::tempdir().unwrap();
    let (home, workspace, _, _) = home_whose_genesis_lost(home_dir.path(), &[]).await;
    let author = home.workspaces().signing_device().cert.device_public_key;
    let stranger = ed25519_dalek::SigningKey::from_bytes(&[9; 32])
        .verifying_key()
        .to_bytes();
    let ask = ask_for(&home, &workspace, "home", stranger, author).await;
    let answer = home
        .workspaces()
        .answer_remake(&workspace, stranger, &ask)
        .await;
    assert!(matches!(answer, Remade::Refused(_)), "{answer:?}");
    assert_eq!(home.workspaces().remakes(), (0, 0));
    home.shutdown().await;
}

/// The home device is asked to make again a write another device wrote: it never seals another
/// device's write, so it makes nothing.
#[tokio::test]
async fn an_ask_for_a_write_this_device_did_not_author_makes_nothing() {
    let home_dir = tempfile::tempdir().unwrap();
    let (home, workspace, _, _) = home_whose_genesis_lost(home_dir.path(), &[]).await;
    let own = home.workspaces().signing_device().cert.device_public_key;
    let another = ed25519_dalek::SigningKey::from_bytes(&[1; 32])
        .verifying_key()
        .to_bytes();
    let ask = ask_for(&home, &workspace, "home", own, another).await;
    let answer = home.workspaces().answer_remake(&workspace, own, &ask).await;
    assert_eq!(answer, Remade::NotTheAuthor);
    assert_eq!(home.workspaces().remakes(), (0, 0));
    home.shutdown().await;
}

/// A recall of the desk's copy, as a write that finds a document the copy does not hold makes
/// one: how many frames it read.
async fn recalled(desk: &TestHost, workspace: &str) -> usize {
    let state = desk.workspaces().workspace(workspace).await.unwrap();
    let mut hosted = state.lock().await;
    desk.workspaces()
        .recall_member_resources(&mut hosted, None)
        .await
        .expect("the copy recalls what its store keeps");
    *crate::workspaces::member::recalls::of(workspace)
        .last()
        .expect("the recall was counted")
}

/// The desk's copy recalls what its store keeps when it starts and whenever a write finds a
/// document it does not hold. Each recall reads only what the store kept since the one before:
/// none when nothing arrived, and the home device's next note when that arrived, never the whole
/// history again.
#[tokio::test]
async fn a_recall_reads_only_what_arrived_since_the_last() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    tilo_test_env::within("the desk reads the home device's note", async {
        while !reads_note(desk.workspaces(), &workspace, "home").await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    let history: usize = crate::workspaces::member::recalls::of(&workspace)
        .iter()
        .sum::<usize>()
        + recalled(&desk, &workspace).await;
    assert!(
        history > 0,
        "the copy's store keeps the home device's writes"
    );
    assert_eq!(
        recalled(&desk, &workspace).await,
        0,
        "a recall after one that took everything in reads nothing"
    );

    write_note(home.workspaces(), &workspace, "later", "from home, later").await;
    tilo_test_env::within("the desk reads the later note", async {
        while !reads_note(desk.workspaces(), &workspace, "later").await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    let since = recalled(&desk, &workspace).await;
    assert!(
        since < history,
        "the recall after the later note reads what arrived since, not all {history} frames again: {since}"
    );
    assert_eq!(recalled(&desk, &workspace).await, 0);
    assert!(reads_note(desk.workspaces(), &workspace, "home").await);
    desk.shutdown().await;
    home.shutdown().await;
}

/// A joined device reads the app versions its workspace runs from its own store, once the
/// records reach it by sync: the apps it was founded with and the one installed since.
#[tokio::test]
async fn a_joined_device_sees_the_workspaces_app_versions_by_sync() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, desk_keys).await;
    let home_versions = home
        .workspaces()
        .app_versions(&workspace)
        .await
        .expect("the home device's app versions");
    assert!(
        home_versions
            .iter()
            .any(|installed| installed.release.app == APP),
        "the home device runs the app it installed"
    );
    tilo_test_env::within("the joined device reads the app versions", async {
        while desk
            .workspaces()
            .app_versions(&workspace)
            .await
            .unwrap_or_default()
            != home_versions
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(
        desk.workspaces()
            .earlier_app_versions_of(&workspace, APP)
            .await
            .expect("the joined device's history"),
        home.workspaces()
            .earlier_app_versions_of(&workspace, APP)
            .await
            .expect("the home device's history")
    );
    desk.shutdown().await;
    home.shutdown().await;
}

/// A compiled surface declaring the one kind `kind` of `app`, whose records say `text`.
fn surface_of(kind: &str) -> Vec<u8> {
    let file = serde_json::json!({
        "format": 2,
        "resources": [{
            "kind": kind,
            "label": kind.rsplit('.').next(),
            "version": 1,
            "fields": [{"path": "text", "type": "text"}],
            "verbs": [{"id": "type", "kind": "undoable"}],
        }],
    });
    collab_types::surface::canonical(&file).into_bytes()
}

/// Write the record `id` of `kind` as `app` writes it, read by its author alone: what a record
/// whose kind the writing device declared reaches the workspace as.
async fn write_record_of(
    workspaces: &Workspaces,
    workspace: &str,
    app: &str,
    (kind, id): (&str, &str),
    text: &str,
) {
    let state = workspaces
        .workspace(workspace)
        .await
        .expect("the workspace");
    let command = Command::Put {
        kind: kind.to_owned(),
        id: id.to_owned(),
        resource: Resource {
            readers: own_readers(workspaces),
            parent: None,
            order: None,
            fields: BTreeMap::from([("text".to_owned(), Cell::One(Value::from(text)))]),
            read: None,
        },
        stamp: tilo_resource_store::Stamp {
            verb: "type".to_owned(),
            invoker: hex::encode(workspaces.signing_device().cert.user_public_key),
            ..tilo_resource_store::Stamp::default()
        },
    };
    let command = &command;
    crate::workspaces::wanted_keys::write_with_keys(&state, move |mut hosted| async move {
        let writes = tilo_resource_store::wire::draft(
            &mut workspaces.store_of(&mut hosted),
            command.clone(),
        )
        .map_err(|refused| refused.error.to_string())?;
        workspaces
            .keep_writes(hosted, workspaces.signing_device(), app, writes, None)
            .await
            .map(|_| ())
    })
    .await
    .expect("the record is written");
}

/// Whether `workspaces` keeps a frame of `app`'s records in `workspace`: a record it holds for
/// the app record that has not arrived here.
async fn retains_app(workspaces: &Workspaces, workspace: &str, app: &str) -> bool {
    let Some(id) = WorkspaceId::parse(workspace) else {
        return false;
    };
    workspaces
        .workspace_documents()
        .retained(id)
        .await
        .is_ok_and(|frames| {
            frames.iter().any(|frame| {
                matches!(
                    neighbour_wire::NeighbourMsg::decode(&frame.body),
                    Ok(neighbour_wire::NeighbourMsg::AppDocument { app_id, .. }) if app_id == app
                )
            })
        })
}

/// A record whose kind the joined device has not been told yet waits for the workspace's app
/// record of its app: it is kept and applied once that arrives, never dropped.
#[tokio::test]
async fn a_joined_device_holds_a_record_until_its_app_record_arrives() {
    const WAITING: &str = "test.waits";
    const KEPT: &str = "tl.test.waits.Kept";
    const LATER: &str = "tl.test.waits.Later";
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    // The workspace ran the app when the record was written, then the person uninstalled it: the
    // record stays, and the workspace names no app record of it.
    declare_app(&home, WAITING, &surface_of(KEPT));
    let written = crate::workspaces::fixtures::release(WAITING).expect("the app has a release");
    crate::workspaces::fixtures::install_release(
        home.workspaces(),
        &workspace,
        WAITING,
        written.clone(),
    )
    .await
    .expect("the person installs the app");
    write_record_of(
        home.workspaces(),
        &workspace,
        WAITING,
        (KEPT, "early"),
        "early",
    )
    .await;
    crate::workspaces::fixtures::uninstall_app(home.workspaces(), &workspace, WAITING)
        .await
        .expect("the person uninstalls the app");
    // The version the record was written with is the one the person installs again; the writing
    // device runs a later one from now on. The desk shares this process's surfaces with it, so
    // only then is the record's version one the desk has nowhere until it runs it.
    declare_app(&home, WAITING, &surface_of(LATER));
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    // The copy keeps the frame, and reads none of it: nothing here declares its kind.
    tilo_test_env::within("the copy keeps the record it cannot read yet", async {
        while !retains_app(desk.workspaces(), &workspace, WAITING).await {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        !reads_record(desk.workspaces(), &workspace, (KEPT, "early")).await,
        "the copy reads no record whose app record has not arrived"
    );
    // The app record arrives: the workspace installs the app again, and the copy runs it.
    crate::workspaces::fixtures::install_release(home.workspaces(), &workspace, WAITING, written)
        .await
        .expect("the person installs the app");
    tilo_test_env::within("the copy runs the app its app record names", async {
        while !desk
            .workspaces()
            .app_versions(&workspace)
            .await
            .unwrap_or_default()
            .iter()
            .any(|installed| installed.release.app == WAITING)
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        !reads_record(desk.workspaces(), &workspace, (KEPT, "early")).await,
        "the app record alone declares nothing: the copy still reads none of it"
    );
    // The copy runs the version the app record names, and its declaration arrives: the record
    // written before either is applied, not dropped. The surface's arrival replays the writes it
    // declares; the same replay is asked for here, so the wait does not depend on its watch.
    declare_app(&desk, WAITING, &surface_of(KEPT));
    desk.workspaces().replay_soon(workspace.clone());
    tilo_test_env::within(
        "the copy applies the record once its app is declared",
        async {
            while !reads_record(desk.workspaces(), &workspace, (KEPT, "early")).await {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    desk.shutdown().await;
    home.shutdown().await;
}

/// A record written under a version the workspace ran before is read on a copy that joins after
/// the workspace moved to a version without its kind: every copy judges a record by the version
/// its history names, so the copy reads what the writing device reads, whichever version it runs
/// when the record reaches it.
#[tokio::test]
async fn a_joined_device_reads_a_record_its_earlier_version_declared() {
    const EARLIER: &str = "test.earlier";
    const GONE: &str = "tl.test.earlier.Gone";
    const ITS: &str = "tl.test.earlier.Its";
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    // The version the workspace ran when the record was written declares its kind, and the
    // devices that ran it keep its declaration.
    let earlier = surface_of(GONE);
    assert!(crate::surfaces::keep(
        &blake3::hash(&earlier).to_hex(),
        &earlier
    ));
    declare_app(&home, EARLIER, &earlier);
    crate::workspaces::fixtures::install_app(home.workspaces(), &workspace, EARLIER)
        .await
        .expect("the person installs the version that writes the record");
    write_record_of(
        home.workspaces(),
        &workspace,
        EARLIER,
        (GONE, "gone"),
        "gone",
    )
    .await;
    // The workspace moves to a version that declares its own kind alone.
    let its = collab_types::app_surface::Surfaces::default();
    its.register_package(EARLIER, &surface_of(ITS));
    let mut release = crate::workspaces::fixtures::release(EARLIER).expect("a release of the app");
    release.surface = hex::encode(its.hash_of(EARLIER).expect("the version's surface"));
    crate::workspaces::fixtures::install_release(home.workspaces(), &workspace, EARLIER, release)
        .await
        .expect("the person moves to the later version");
    assert!(
        reads_record(home.workspaces(), &workspace, (GONE, "gone")).await,
        "the writing device reads the record after the move"
    );
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    // Opening the desk replaced the process-wide surface cache. Keep the writing host's
    // declaration there again before the desk replaces the process's running version.
    // Otherwise only a replay that happens to run before that replacement can find it.
    let hash = blake3::hash(&earlier).to_hex();
    let written = home
        .workspaces()
        .inner
        .host
        .surfaces
        .bytes_of(EARLIER)
        .expect("the writing device keeps the earlier version");
    crate::surfaces::keep(&hash, written);
    declare_app(&desk, EARLIER, &surface_of(ITS));
    assert_eq!(crate::surfaces::read(&hash).as_deref(), Some(written));
    tilo_test_env::within(
        "the copy reads the record as the writing device does",
        async {
            while !reads_record(desk.workspaces(), &workspace, (GONE, "gone")).await {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    desk.shutdown().await;
    home.shutdown().await;
}

/// Declare `kind` as the app's on `workspaces`' own store, beside what the versions the workspace
/// ran declare: a device that writes past its workspace's versions, as one misbehaving or out of
/// step with the workspace does. Its writer's own check then lets a record of the kind out, and
/// the record reaches the workspace's other copies as any write of its does.
async fn declare_beyond_its_versions(workspaces: &Workspaces, workspace: &str, kind: &str) {
    let state = workspaces
        .workspace(workspace)
        .await
        .expect("the workspace");
    let mut hosted = state.lock().await;
    let file =
        collab_types::surface::SurfaceFile::compiled(&surface_of(kind)).expect("the surface reads");
    let mut store = workspaces.store_of(&mut hosted);
    for resource in &file.resources {
        store
            .declare(tilo_resource_store::Schema::of_app(APP, resource))
            .expect("the store takes the kind");
    }
}

/// The document `workspaces`, the device that wrote the record `id` of `kind`, placed it in:
/// what every copy's frames of the record name.
async fn document_of(workspaces: &Workspaces, workspace: &str, (kind, id): (&str, &str)) -> String {
    let state = workspaces
        .workspace(workspace)
        .await
        .expect("the workspace");
    let mut hosted = state.lock().await;
    workspaces
        .store_of(&mut hosted)
        .index()
        .get(kind, id)
        .expect("the writing device holds the record")
        .doc
        .clone()
}

/// Whether `workspaces` keeps a frame of `document` in `workspace`: what it holds of a record
/// whether or not it reads it.
async fn retains_document(workspaces: &Workspaces, workspace: &str, document: &str) -> bool {
    let Some(workspace_id) = WorkspaceId::parse(workspace) else {
        return false;
    };
    workspaces
        .workspace_documents()
        .retained(workspace_id)
        .await
        .is_ok_and(|frames| {
            frames.iter().any(|frame| {
                matches!(
                    neighbour_wire::NeighbourMsg::decode(&frame.body),
                    Ok(neighbour_wire::NeighbourMsg::AppDocument { document_id, .. })
                        if document_id == document
                )
            })
        })
}

/// The frame of `document` `workspaces` keeps in `workspace`, with its author, if it keeps one.
async fn retained_frame(
    workspaces: &Workspaces,
    workspace: &str,
    document: &str,
) -> Option<([u8; 32], neighbour_wire::NeighbourMsg)> {
    let frames = workspaces
        .workspace_documents()
        .retained(WorkspaceId::parse(workspace)?)
        .await
        .ok()?;
    frames.into_iter().find_map(|frame| {
        let message = neighbour_wire::NeighbourMsg::decode(&frame.body).ok()?;
        matches!(&message, neighbour_wire::NeighbourMsg::AppDocument { document_id, .. }
            if document_id == document)
        .then_some((frame.author, message))
    })
}

/// A replay of what the desk's store keeps, as an app surface that arrives or a write that lands
/// asks for one: how many writes it read.
async fn replay_read(desk: &TestHost, workspace: &str) -> usize {
    replayed(desk.workspaces(), workspace).await;
    *crate::workspaces::replays::of(workspace)
        .last()
        .expect("the replay was counted")
}

/// Every app surface that arrives and every write a replay lands asks for another replay. Each
/// reads only what the store kept since the one before: none when nothing arrived, and the home
/// device's next note when that arrived, never the whole history again.
#[tokio::test]
async fn a_replay_reads_only_what_arrived_since_the_last() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    tilo_test_env::within("the desk reads the home device's note", async {
        while !reads_note(desk.workspaces(), &workspace, "home").await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    let history: usize = crate::workspaces::replays::of(&workspace)
        .iter()
        .sum::<usize>()
        + replay_read(&desk, &workspace).await;
    assert!(
        history > 0,
        "the desk's store keeps the home device's writes"
    );
    assert_eq!(
        replay_read(&desk, &workspace).await,
        0,
        "a replay after one that settled everything reads nothing"
    );

    write_note(home.workspaces(), &workspace, "later", "from home, later").await;
    tilo_test_env::within("the desk reads the later note", async {
        while !reads_note(desk.workspaces(), &workspace, "later").await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    let since = replay_read(&desk, &workspace).await;
    assert!(
        since < history,
        "the replay after the later note reads what arrived since, not all {history} writes again: {since}"
    );
    assert_eq!(replay_read(&desk, &workspace).await, 0);
    desk.shutdown().await;
    home.shutdown().await;
}

/// A write a replay cannot settle yet (here the home device's note, sealed under a reader group
/// the desk is not let into yet) is read again by every replay after it, and lands once what it
/// waits for arrives; a replay then reads nothing more of it.
#[tokio::test]
async fn a_write_waiting_for_its_keys_is_replayed_until_it_lands() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    tilo_test_env::within("the desk waits for the group's keys", async {
        while !desk_keys.joins(&workspace, &readers) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(!reads_note(desk.workspaces(), &workspace, "home").await);
    let waiting = replay_read(&desk, &workspace).await;
    assert!(waiting > 0, "the note waiting for its keys is replayed");
    assert_eq!(
        replay_read(&desk, &workspace).await,
        waiting,
        "a replay while it waits reads it again"
    );

    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    tilo_test_env::within("the desk reads the home device's note", async {
        while !reads_note(desk.workspaces(), &workspace, "home").await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    replay_read(&desk, &workspace).await;
    assert_eq!(
        replay_read(&desk, &workspace).await,
        0,
        "once the note landed, a replay reads nothing of it again"
    );
    desk.shutdown().await;
    home.shutdown().await;
}

/// Replay what `workspaces` keeps for `workspace`, and answer once that replay ended: woken by
/// each replay's start and end, never by a clock.
async fn replayed(workspaces: &Workspaces, workspace: &str) {
    use std::sync::atomic::Ordering;
    use tilo_lock::MutexRecover as _;
    let mut moved = workspaces.inner.replays_moved.subscribe();
    let before = workspaces.inner.replays.load(Ordering::Relaxed);
    workspaces.replay_soon(workspace.to_owned());
    tilo_test_env::within("the replay ends", async {
        loop {
            let idle = !workspaces
                .inner
                .replaying
                .lock_recover()
                .contains_key(workspace);
            if idle && workspaces.inner.replays.load(Ordering::Relaxed) > before {
                return;
            }
            moved.changed().await.expect("the service runs");
        }
    })
    .await;
}

/// A record of a kind no version the workspace ever ran declares reaches the desk from a device
/// that wrote it past its workspace's versions. The desk keeps its frame and never reads it: not
/// as it arrives, and not when the workspace's apps move and the desk replays what it keeps. A
/// record of a declared kind the same device sent the same way, after it, is read.
#[tokio::test]
async fn a_joined_device_never_reads_a_record_no_version_declares() {
    const STRAY: &str = "tl.test.own.Stray";
    const OTHER: &str = "test.never";
    const OTHERS: &str = "tl.test.never.Its";
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;

    declare_beyond_its_versions(home.workspaces(), &workspace, STRAY).await;
    write_record(home.workspaces(), &workspace, (STRAY, "stray"), "stray").await;
    write_record(home.workspaces(), &workspace, (MEMO, "sibling"), "sibling").await;
    let stray = document_of(home.workspaces(), &workspace, (STRAY, "stray")).await;
    tilo_test_env::within(
        "the desk reads the declared record and keeps the other's frame",
        async {
            while !(reads_record(desk.workspaces(), &workspace, (MEMO, "sibling")).await
                && retains_document(desk.workspaces(), &workspace, &stray).await)
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    assert!(
        !reads_record(desk.workspaces(), &workspace, (STRAY, "stray")).await,
        "the desk reads no record of a kind no version declares"
    );

    // The workspace's apps move, and the desk replays what it keeps.
    declare_app(&home, OTHER, &surface_of(OTHERS));
    crate::workspaces::fixtures::install_app(home.workspaces(), &workspace, OTHER)
        .await
        .expect("the person installs another app");
    tilo_test_env::within("the desk runs the other app", async {
        while !desk
            .workspaces()
            .app_versions(&workspace)
            .await
            .unwrap_or_default()
            .iter()
            .any(|installed| installed.release.app == OTHER)
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    replayed(desk.workspaces(), &workspace).await;
    assert!(
        retains_document(desk.workspaces(), &workspace, &stray).await,
        "the desk still keeps the record's frame"
    );
    assert!(
        !reads_record(desk.workspaces(), &workspace, (STRAY, "stray")).await,
        "a replay after the apps moved reads no record of a kind no version declares"
    );
    assert!(reads_record(desk.workspaces(), &workspace, (MEMO, "sibling")).await);
    desk.shutdown().await;
    home.shutdown().await;
}

/// Wait until `device` runs the version of [`APP`] whose surface is `hash`.
async fn runs_version(device: &TestHost, workspace: &str, hash: &str) {
    tilo_test_env::within("the device runs the version declaring the kind", async {
        while !device
            .workspaces()
            .app_versions(workspace)
            .await
            .unwrap_or_default()
            .iter()
            .any(|installed| installed.release.app == APP && installed.release.surface == hash)
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// A record reaches the desk before the app record of the version that declares its kind: the
/// desk keeps it and reads none of it, and once the app record arrives and the desk replays what
/// it keeps, it reads the record.
#[tokio::test]
async fn a_joined_device_reads_a_record_that_came_before_its_version() {
    const EARLY: &str = "tl.test.own.Early";
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;

    // The home device writes the record before the workspace runs the version declaring it.
    declare_beyond_its_versions(home.workspaces(), &workspace, EARLY).await;
    write_record(home.workspaces(), &workspace, (EARLY, "early"), "early").await;
    let early = document_of(home.workspaces(), &workspace, (EARLY, "early")).await;
    tilo_test_env::within("the desk keeps the record", async {
        while !retains_document(desk.workspaces(), &workspace, &early).await {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        !reads_record(desk.workspaces(), &workspace, (EARLY, "early")).await,
        "the desk reads no record of a kind no version it was told of declares"
    );

    // The workspace moves to the version declaring the kind, whose surface every device keeps.
    let later = surface_of(EARLY);
    let hash = blake3::hash(&later).to_hex();
    assert!(crate::surfaces::keep(&hash, &later));
    let mut release = crate::workspaces::fixtures::release(APP).expect("a release of the app");
    release.surface = hash.to_string();
    crate::workspaces::fixtures::install_release(home.workspaces(), &workspace, APP, release)
        .await
        .expect("the person moves to the version declaring the kind");
    runs_version(&desk, &workspace, &hash).await;
    replayed(desk.workspaces(), &workspace).await;
    assert!(
        reads_record(desk.workspaces(), &workspace, (EARLY, "early")).await,
        "the record that came first is read once its version arrived"
    );
    assert!(retains_document(desk.workspaces(), &workspace, &early).await);
    desk.shutdown().await;
    home.shutdown().await;
}

/// A follower takes in a write of an app surface it has not declared: the record is kept and
/// read by nothing, and once the surface's declaration arrives the replay takes the write in and
/// the follower reads it. What the write came back as when it was taken in is said when it is
/// not read, since a write the follower does not hold for good must stay behind its replay's
/// cursor rather than be settled with no way back to it.
#[tokio::test]
async fn a_joined_device_reads_a_record_when_its_surface_is_declared_after() {
    const LATER: &str = "tl.test.own.Later";
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;

    // The home device moves the app to a surface declaring LATER, and keeps that surface on its
    // own store alone: the follower runs the version and has not been told the surface it names.
    let later = surface_of(LATER);
    let hash = blake3::hash(&later).to_hex();
    home.workspaces()
        .inner
        .host
        .surfaces
        .register_package(APP, &later);
    let mut release = crate::workspaces::fixtures::release(APP).expect("a release of the app");
    release.surface = hash.to_string();
    crate::workspaces::fixtures::install_release(home.workspaces(), &workspace, APP, release)
        .await
        .expect("the person moves to the version declaring the kind");
    write_record_of(
        home.workspaces(),
        &workspace,
        APP,
        (LATER, "later"),
        "later",
    )
    .await;
    let document = document_of(home.workspaces(), &workspace, (LATER, "later")).await;

    // The follower is handed the host's writes as a link hands them: the version that declares
    // the kind, then the record, whose surface it neither runs nor keeps.
    let home_id = WorkspaceId::parse(&workspace).expect("a workspace id");
    let frames = home
        .workspaces()
        .workspace_documents()
        .retained(home_id)
        .await
        .expect("the host's store keeps what it wrote");
    for frame in &frames {
        desk.workspaces()
            .absorb(&workspace, frame.author, &frame.body)
            .await
            .expect("the follower takes the host's write in");
    }
    assert!(
        !reads_record(desk.workspaces(), &workspace, (LATER, "later")).await,
        "the follower reads no record of a kind its store has not declared"
    );
    let record = frames
        .iter()
        .find(|frame| {
            matches!(
                neighbour_wire::NeighbourMsg::decode(&frame.body),
                Ok(neighbour_wire::NeighbourMsg::AppDocument { document_id, .. })
                    if document_id == document
            )
        })
        .expect("the host keeps a frame of the record");
    let message = neighbour_wire::NeighbourMsg::decode(&record.body).expect("a frame");
    let restored = {
        let state = desk
            .workspaces()
            .workspace(&workspace)
            .await
            .expect("the follower's copy");
        let mut hosted = state.lock().await;
        desk.workspaces()
            .replay_resource_write(&mut hosted, record.author, &message)
            .await
    };
    assert!(
        !matches!(restored, Restored::Taken | Restored::Held),
        "a record whose app's surface the follower has not declared came back as {restored:?}: \
         it was settled with no way back to it, so the replay after the surface cannot read it"
    );
    replayed(desk.workspaces(), &workspace).await;
    assert!(
        !reads_record(desk.workspaces(), &workspace, (LATER, "later")).await,
        "the follower reads no record of a kind its store has not declared, after a replay too"
    );

    // The surface's declaration arrives on the follower: the write it kept must be read.
    declare_app(&desk, APP, &later);
    replayed(desk.workspaces(), &workspace).await;
    let delivered = reads_record(desk.workspaces(), &workspace, (LATER, "later")).await;
    assert!(
        delivered,
        "the follower reads no record after the surface its write names arrived: the write came \
         back as {restored:?} when it was taken in, and a write the follower does not hold for \
         good must stay behind the replay's cursor until it does; the follower's store names \
         {:?} for the app and keeps the surface's bytes: {}",
        desk.workspaces().inner.host.surfaces.hash_of(APP),
        crate::surfaces::kept(APP, &hash).is_some(),
    );
    desk.shutdown().await;
    home.shutdown().await;
}

/// The home device writes a record of a kind only its later version declares into a document the
/// desk holds, and the desk's store, at the version before, refuses it, live and on a replay: the
/// store lacks it, so a verdict on it would stay. The desk files none, as only the device holding
/// the workspace judges a member's write.
#[tokio::test]
async fn a_joined_copy_files_no_verdict_on_what_its_store_refused() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (home, desk, workspace, children) =
        nested_app_and_children(home_dir.path(), desk_dir.path()).await;
    declare_surface_beyond_versions(
        home.workspaces(),
        &workspace,
        NESTED_APP,
        &nested_surface(true),
    )
    .await;

    // The desk's copy is held while the home device writes, so it takes the write in only below.
    let copy = desk.workspaces().workspace(&workspace).await.unwrap();
    let held = copy.lock().await;
    let later = (LATER, "later");
    write_child_of(
        home.workspaces(),
        &workspace,
        NESTED_APP,
        later,
        "parent",
        "later",
    )
    .await;
    drop(held);
    let home_id = WorkspaceId::parse(&workspace).expect("a workspace id");
    let frames = (home
        .workspaces()
        .workspace_documents()
        .retained(home_id)
        .await)
        .expect("the home device keeps what it wrote");
    let write = (frames.iter().rev())
        .find(|frame| {
            matches!(
                neighbour_wire::NeighbourMsg::decode(&frame.body),
                Ok(neighbour_wire::NeighbourMsg::AppDocument { document_id, .. })
                    if document_id == children
            )
        })
        .expect("the home device's write");
    let heads = async |at: &TestHost| {
        let state = at.workspaces().workspace(&workspace).await.unwrap();
        (at.workspaces().store_of(&mut *state.lock().await)).heads_of(&children)
    };
    let written = heads(&home).await;
    // The home device is gone before the desk files anything, as it would answer the desk's
    // verdict and withdraw it before the desk is read.
    home.shutdown().await;
    let filed = async |what: &str| {
        let filed = copy.lock().await.peer().workspace().write_refusals();
        assert!(
            filed.is_empty(),
            "the desk files {filed:?} on what its store refused {what}"
        );
    };
    desk.workspaces()
        .absorb_member_write(&workspace, write.author, &write.body)
        .await
        .expect("the desk takes the write in");
    assert_ne!(
        heads(&desk).await,
        written,
        "the desk's store lacks the later record"
    );
    filed("live").await;
    let whole = crate::workspaces::follow::Replayed::Whole;
    let retained = crate::workspace_documents::RetainedBody {
        author: write.author,
        body: write.body.clone(),
    };
    let mut hosted = copy.lock().await;
    (desk
        .workspaces()
        .recall_retained(&mut hosted, vec![retained], whole))
    .await;
    drop(hosted);
    filed("on a replay").await;
    assert_ne!(heads(&desk).await, written, "and after a replay");
    assert!(reads_record(desk.workspaces(), &workspace, (CHILD, "child")).await);
    assert!(!reads_record(desk.workspaces(), &workspace, later).await);
    desk.shutdown().await;
}

/// The desk writes a record of a kind only its later version declares, and the home device,
/// holding the workspace at the version before, takes the write by the rules while its store
/// refuses the record for good. The verdict reaches the desk by the workspace's governance, after
/// the write's answer: the record's reach moves then, and reads the refused change.
#[tokio::test]
async fn a_store_verdict_reaching_its_writer_moves_the_records_reach() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (home, desk, workspace, children) =
        nested_app_and_children(home_dir.path(), desk_dir.path()).await;
    let surface = nested_surface(true);
    declare_surface_beyond_versions(desk.workspaces(), &workspace, NESTED_APP, &surface).await;
    let mut moved = desk.workspaces().reach_moved();
    let later = (LATER, "later");
    write_child_of(
        desk.workspaces(),
        &workspace,
        NESTED_APP,
        later,
        "parent",
        "later",
    )
    .await;
    let own = desk
        .workspaces()
        .member_device_key()
        .expect("the desk is a member");
    let copy = desk.workspaces().workspace(&workspace).await.unwrap();
    let reaches = async |for_good: bool, step: &str| {
        tilo_test_env::within(step, async {
            loop {
                let filed = copy.lock().await.peer().workspace().write_refusals();
                if let Some(verdict) = filed.into_iter().find(|verdict| {
                    verdict.author == own
                        && verdict.record == children
                        && verdict.reason.permanent() == for_good
                }) {
                    return verdict;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
    };
    let verdict = reaches(false, "the home device's verdict reaches the desk").await;
    // A move that names no item and no connection says anything of the record may have moved:
    // the verdict's, as the write's own note and answer each name what they moved.
    let reach_moves = async |moved: &mut tokio::sync::broadcast::Receiver<_>, step: &str| {
        tilo_test_env::within(step, async {
            loop {
                let at: tilo_peer_state::reach::ReachMoved = moved.recv().await.unwrap();
                if at.record == children && at.items.is_none() && at.by.is_none() {
                    return;
                }
            }
        })
        .await;
    };
    reach_moves(&mut moved, "the record's reach moves with the verdict").await;
    // The home device's verdict on the write comes to be for good, as its store's is on a write
    // it may not take: the desk's reach moves again and reads the write's change as refused.
    let state = home.workspaces().workspace(&workspace).await.unwrap();
    let mut hosted = state.lock().await;
    let host = &home.workspaces().inner.host;
    let now = tilo_clock::wall();
    let mut for_good = neighbour_wire::WriteRefusal {
        reason: neighbour_wire::RefusalReason::Forbidden,
        ..verdict.clone()
    };
    for_good.sign(&host.key).unwrap();
    let filed = hosted.change(
        &host.key,
        now,
        |_, candidate| {
            let filed = (candidate.workspace_mut())
                .record_own_write_refusal(&host.cert, &for_good, &host.key, now)?;
            Ok((filed, filed))
        },
        |record, _| Ok(record.collaboration.clone()),
    );
    assert!(filed.unwrap(), "the home device files its verdict for good");
    let mut staged = Vec::new();
    (home
        .workspaces()
        .settle_staged(&mut hosted, &mut staged)
        .await)
        .unwrap();
    drop(hosted);
    home.workspaces().inner.records.finish(staged).unwrap();
    reaches(true, "the verdict for good reaches the desk").await;
    reach_moves(
        &mut moved,
        "the record's reach moves with the verdict for good",
    )
    .await;
    let reach = (desk.workspaces())
        .record_reach(&workspace, NESTED_APP, &children)
        .await;
    for change in &verdict.changes {
        assert!(reach.refused.contains(&hex::encode(change)), "{reach:?}");
    }
    home.shutdown().await;
    desk.shutdown().await;
}

/// A follower takes in one write that founds a record of an app surface it has not declared and
/// writes the record's content on that founding. The founding is refused for its kind and the
/// content waits behind it: the write is not taken in while it lacks its founding, so once the
/// surface arrives at the follower, the replay its arrival asks for takes the write in, and the
/// follower reads what the write says.
#[tokio::test]
async fn a_joined_device_reads_a_record_founded_in_one_write_with_its_content_once_declared() {
    const LATER: &str = "tl.test.own.Later";
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(dirs[0].path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let joined_keys = || {
        let keys = Arc::new(TestGroupKeys::of_reader_sets());
        keys.hand_every_member_of(&home_keys, &workspace);
        keys.hand_group_of(&home_keys, &workspace, &readers);
        keys
    };
    let desk = desk_joins(dirs[1].path(), &home, &workspace, joined_keys()).await;
    let laptop = device_joins(dirs[2].path(), &home, &workspace, joined_keys(), "laptop").await;

    // The workspace moves the app to a surface declaring LATER, which the home device and the
    // desk keep and the laptop has not been told. A window on the desk founds a record of it in
    // one write together with what the window says.
    let later = surface_of(LATER);
    let hash = blake3::hash(&later).to_hex();
    for device in [&home, &desk] {
        device
            .workspaces()
            .inner
            .host
            .surfaces
            .register_package(APP, &later);
    }
    let mut release = crate::workspaces::fixtures::release(APP).expect("a release of the app");
    release.surface = hash.to_string();
    crate::workspaces::fixtures::install_release(home.workspaces(), &workspace, APP, release)
        .await
        .expect("the person moves to the version declaring the kind");
    runs_version(&desk, &workspace, &hash).await;
    window_writes(
        desk.workspaces(),
        &workspace,
        (LATER, "later"),
        window_note(desk.workspaces(), b"window", "said"),
    )
    .await
    .expect("the window founds the record");
    let document = {
        let state = desk.workspaces().workspace(&workspace).await.unwrap();
        let mut hosted = state.lock().await;
        desk.workspaces()
            .store_of(&mut hosted)
            .content_doc(LATER, "later")
            .expect("the record's content document")
    };

    // The laptop is handed the write over its link, and keeps it; taken in now, it reads nothing
    // of the record, whose kind it cannot judge.
    tilo_test_env::within("the laptop keeps the record's frame", async {
        while retained_frame(laptop.workspaces(), &workspace, &document)
            .await
            .is_none()
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    replayed(laptop.workspaces(), &workspace).await;
    assert_eq!(
        content_text(laptop.workspaces(), &workspace, (LATER, "later")).await,
        None,
        "the laptop reads a record of a kind no surface it holds declares"
    );

    // The surface's bytes arrive at the laptop, as they do from the devices that hold them: that
    // is all that takes the write in again, nothing here asks for it.
    assert!(
        crate::surfaces::keep(&hash, &later),
        "the surface is new here"
    );
    tilo_test_env::within(
        "the laptop reads what the write founding the record says once its kind is declared",
        async {
            while content_text(laptop.workspaces(), &workspace, (LATER, "later"))
                .await
                .as_deref()
                != Some("said")
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    laptop.shutdown().await;
    desk.shutdown().await;
    home.shutdown().await;
}

/// The app whose parent record holds children, and the kind its later version adds.
const NESTED_APP: &str = "test.nested";
const PARENT: &str = "tl.test.nested.Parent";
const CHILD: &str = "tl.test.nested.Child";
const LATER: &str = "tl.test.nested.Later";

/// The app's surface: a parent holding children of two kinds, one of which only a later version
/// declares. The parent's type is the same in both, so the later version adds a kind beside the
/// one the first declares rather than changing a type the workspace ran before.
fn nested_surface(later: bool) -> Vec<u8> {
    let verbs = || serde_json::json!([{"id": "type", "kind": "undoable"}]);
    let children =
        serde_json::json!({"collection": {"union": [{"resource": CHILD}, {"resource": LATER}]}});
    let mut resources = vec![
        serde_json::json!({
            "kind": PARENT, "label": "Parent", "version": 1, "verbs": verbs(),
            "fields": [
                {"path": "text", "type": "text"},
                {"path": "children", "stored": "collection", "type": children},
            ],
        }),
        serde_json::json!({
            "kind": CHILD, "label": "Child", "version": 1, "verbs": verbs(),
            "fields": [{"path": "text", "type": "text"}],
        }),
    ];
    if later {
        resources.push(serde_json::json!({
            "kind": LATER, "label": "Later", "version": 1, "verbs": verbs(),
            "fields": [{"path": "text", "type": "text"}],
        }));
    }
    collab_types::surface::canonical(&serde_json::json!({"resources": resources})).into_bytes()
}

/// Both devices run [`NESTED_APP`] at the surface that declares the parent and its first child,
/// and the home device writes a parent and a child under it that the desk reads.
async fn nested_app_and_children(
    home_dir: &std::path::Path,
    desk_dir: &std::path::Path,
) -> (TestHost, TestHost, String, String) {
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir, Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir, &home, &workspace, Arc::clone(&desk_keys)).await;
    declare_app(&home, NESTED_APP, &nested_surface(false));
    runs_app(home.workspaces(), &workspace, NESTED_APP)
        .await
        .expect("the workspace runs the app");
    declare_app(&desk, NESTED_APP, &nested_surface(false));
    tilo_test_env::within("the desk runs the app", async {
        while !desk
            .workspaces()
            .runs_app(&workspace, NESTED_APP)
            .await
            .unwrap_or(false)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    write_record_of(
        home.workspaces(),
        &workspace,
        NESTED_APP,
        (PARENT, "parent"),
        "parent",
    )
    .await;
    write_child_of(
        home.workspaces(),
        &workspace,
        NESTED_APP,
        (CHILD, "child"),
        "parent",
        "child",
    )
    .await;
    tilo_test_env::within("the desk reads the parent's child", async {
        while !reads_record(desk.workspaces(), &workspace, (CHILD, "child")).await {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    let children = document_of(home.workspaces(), &workspace, (CHILD, "child")).await;
    (home, desk, workspace, children)
}

/// Where `desk` stands in replaying `document` of [`NESTED_APP`], written by `author`.
async fn nested_cursor(desk: &TestHost, workspace: &str, document: &str, author: [u8; 32]) -> u64 {
    let state = desk
        .workspaces()
        .workspace(workspace)
        .await
        .expect("the desk's copy");
    let hosted = state.lock().await;
    let lineage = tilo_peer_state::store::Lineage::of(NESTED_APP, document, author);
    hosted
        .replayed
        .iter()
        .find(|cursor| cursor.lineage == lineage)
        .map_or(0, |cursor| cursor.after_seq)
}

/// The surface declaring the later kind arrives on the desk, and the workspace moves to the
/// version that names it.
async fn deliver_nested_surface(home: &TestHost, desk: &TestHost, workspace: &str) {
    let later = nested_surface(true);
    let hash = blake3::hash(&later).to_hex();
    assert!(crate::surfaces::keep(&hash, &later));
    declare_app(desk, NESTED_APP, &later);
    let mut release =
        crate::workspaces::fixtures::release(NESTED_APP).expect("a release of the app");
    release.surface = hash.to_string();
    crate::workspaces::fixtures::install_release(home.workspaces(), workspace, NESTED_APP, release)
        .await
        .expect("the person moves to the version declaring the kind");
    tilo_test_env::within("the desk runs the version declaring the kind", async {
        while !desk
            .workspaces()
            .app_versions(workspace)
            .await
            .unwrap_or_default()
            .iter()
            .any(|installed| {
                installed.release.app == NESTED_APP && installed.release.surface == hash.as_str()
            })
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// The desk holds a parent's children document already, and the home device then writes into
/// that same document a record of a kind no version the desk was told of declares. The later
/// write comes back as one the store cannot place, not as one the copy has: every replay reads
/// it until the surface arrives, and the replay then takes it. A write into a document the copy
/// has is no more settled than a write that founds one, while its kind is not declared.
#[tokio::test]
async fn a_later_write_into_a_document_the_copy_has_waits_for_its_surface() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (home, desk, workspace, children) =
        nested_app_and_children(home_dir.path(), desk_dir.path()).await;

    // The home device runs a later version whose parent holds one more kind, and writes it under
    // the same parent: a later write into the document the desk already holds.
    declare_surface_beyond_versions(
        home.workspaces(),
        &workspace,
        NESTED_APP,
        &nested_surface(true),
    )
    .await;
    write_child_of(
        home.workspaces(),
        &workspace,
        NESTED_APP,
        (LATER, "later"),
        "parent",
        "later",
    )
    .await;
    let later_document = document_of(home.workspaces(), &workspace, (LATER, "later")).await;
    assert_eq!(
        later_document, children,
        "the later child lands in the document the desk already holds"
    );
    let (later_frame, later_seq) =
        last_frame_of(home.workspaces(), &workspace, &later_document).await;
    tilo_test_env::within("the desk keeps the later write", async {
        while !retains_signature(desk.workspaces(), &workspace, later_frame).await {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        !reads_record(desk.workspaces(), &workspace, (LATER, "later")).await,
        "the desk reads no record of a kind its store has not declared"
    );

    // The later write's line stays behind the desk's replay cursor: the earlier writes of the
    // document it joins are settled, and it is not.
    let author = home.workspaces().signing_device().cert.device_public_key;
    let cursor = async || nested_cursor(&desk, &workspace, &later_document, author).await;
    assert!(
        replay_read(&desk, &workspace).await > 0,
        "the later write into the document the desk holds is read by a replay"
    );
    assert!(
        cursor().await < later_seq,
        "the replay that read the later write did not mark its line past it: the cursor stands \
         at {} against the write's {later_seq}",
        cursor().await
    );
    assert!(
        replay_read(&desk, &workspace).await > 0,
        "a replay reads the later write again rather than settling it with the document it joins"
    );
    assert!(
        cursor().await < later_seq,
        "the line stays behind the later write while the kind's surface is not declared"
    );

    // The surface declaring the later kind arrives on the desk, and the replay takes the later
    // write in.
    deliver_nested_surface(&home, &desk, &workspace).await;
    replayed(desk.workspaces(), &workspace).await;
    assert!(
        reads_record(desk.workspaces(), &workspace, (LATER, "later")).await,
        "the later write is read once its surface arrives"
    );
    assert!(
        cursor().await >= later_seq,
        "the replay that took the later write marked its line past it"
    );
    assert!(reads_record(desk.workspaces(), &workspace, (CHILD, "child")).await);
    desk.shutdown().await;
    home.shutdown().await;
}

/// The shared layout is written whole each time, so every write of it carries the change that
/// founded its document. On the desk, a copy whose store holds that document after its first
/// write, the next write is kept and answered as any other: it is not drafted again and again for
/// a record it is behind on, holding the workspace's writes for as long.
#[tokio::test]
async fn a_layout_written_whole_again_on_a_joined_copy_is_answered() {
    use automerge::transaction::CommitOptions;
    use tilo_desktop_model::ownership::{DESKTOP_APP, DESKTOP_DOCUMENT, DESKTOP_KIND};

    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;

    let person = hex::encode(desk.workspaces().signing_device().cert.user_public_key);
    let mut layout = tilo_desktop_model::record::founded(&workspace).unwrap();
    for (asked, kind) in [("files", Some(DESKTOP_KIND)), ("notes", None)] {
        let view = tilo_desktop_model::asked::AskedView {
            app_id: format!("so.tilo.{asked}"),
            title: asked.to_owned(),
            document: String::new(),
            person: person.clone(),
            opened_by: None,
        };
        tilo_desktop_model::asked::ask(&mut layout, &format!("{person}:{asked}:"), &view).unwrap();
        layout.commit_with(CommitOptions::default().with_message(
            tilo_desktop_model::shared_resource::housekeeping_message(&person, &layout),
        ));
        let written = tilo_test_env::within(
            "the layout's write is answered",
            desk.workspaces().own_record_write(
                &workspace,
                (DESKTOP_APP, kind, DESKTOP_DOCUMENT),
                &layout.save(),
                None,
            ),
        )
        .await;
        assert!(
            written.is_ok(),
            "the desk keeps the layout asking for {asked}: {:?}",
            written.err().map(|refused| refused.to_string())
        );
    }
    desk.shutdown().await;
    home.shutdown().await;
}

/// How long the home device may take to hold a surface once a device that keeps it links: one
/// ask and its answer on a link that just started. A host that asked again only once its earlier
/// ask lapsed would hold it a minute later.
#[cfg(feature = "agents")]
const ASKED_ON_LINK: std::time::Duration = std::time::Duration::from_secs(20);

/// The app whose surface the home device lacks until the laptop links.
#[cfg(feature = "agents")]
const OTHER: &str = "test.other";

/// The home device lacks the surface a change names. It asks the desk, which keeps none of it and
/// says so. Then the laptop, which runs that version, links: the home device asks again as that
/// link starts, and holds the surface from the answer, without waiting out the ask the desk
/// answered.
#[cfg(feature = "agents")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_asks_again_for_a_surface_it_lacks_when_a_device_links() {
    // The surfaces a device keeps are the process's: no other test runs here.
    if !tilo_test_env::in_own_process_here(
        module_path!(),
        "a_host_asks_again_for_a_surface_it_lacks_when_a_device_links",
    ) {
        return;
    }
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(dirs[0].path(), Arc::clone(&home_keys)).await;
    let joined_keys = || {
        let keys = Arc::new(TestGroupKeys::of_reader_sets());
        keys.hand_every_member_of(&home_keys, &workspace);
        keys
    };
    let desk = desk_joins(dirs[1].path(), &home, &workspace, joined_keys()).await;
    let other = surface_of("tl.test.other.Thing");
    let hash = blake3::hash(&other).to_hex().to_string();

    // A change names a surface nothing here keeps: the desk is asked, and says it keeps none.
    home.workspaces()
        .note_missing_surface(&workspace, OTHER, "notes", &hash);
    tilo_test_env::within("the desk to say it keeps none of the surface", async {
        while !home
            .workspaces()
            .inner
            .content
            .surfaces_lacked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&hash)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(!crate::surfaces::holds(&hash), "nobody answered with it");

    // The laptop runs the version that names it, and links.
    collab_types::app_surface::register_package(OTHER, &other);
    let laptop = device_joins(dirs[2].path(), &home, &workspace, joined_keys(), "laptop").await;

    let held = tokio::time::timeout(ASKED_ON_LINK, async {
        while !crate::surfaces::holds(&hash) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        held.is_ok(),
        "the home device holds the surface once the laptop, which keeps it, linked"
    );
    laptop.shutdown().await;
    desk.shutdown().await;
    home.shutdown().await;
}

/// How long a member may take to hear what it asked the workspace for, once the answer can be
/// made: one exchange over a link that is already up.
fn told_soon() -> std::time::Duration {
    std::time::Duration::from_secs(10)
}

/// What a device is answered with, as its own device hears it.
struct Answers(tokio::sync::mpsc::UnboundedSender<neighbour_wire::NeighbourMsg>);

impl crate::workspaces::ContentKeeper for Answers {
    fn take(
        &self,
        _workspace: &str,
        _from: [u8; 32],
        message: neighbour_wire::NeighbourMsg,
    ) -> Result<(), Box<neighbour_wire::NeighbourMsg>> {
        if matches!(
            message,
            neighbour_wire::NeighbourMsg::DocumentContentLacks { .. }
                | neighbour_wire::NeighbourMsg::DocumentContentPieces { .. }
        ) {
            let _ = self.0.send(message);
            return Ok(());
        }
        Err(Box::new(message))
    }
}

/// A member asks the workspace for a version's description the host lacks, as the change naming
/// it makes the host ask. The host says it keeps none of it. The version's description then
/// arrives from a member that keeps it, and the member that asked is answered with it at once:
/// nothing asks again, and nothing waits on a clock.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_description_arriving_answers_the_member_that_was_told_the_host_kept_none() {
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(dirs[0].path(), Arc::clone(&home_keys)).await;
    let joined_keys = || {
        let keys = Arc::new(TestGroupKeys::of_reader_sets());
        keys.hand_every_member_of(&home_keys, &workspace);
        keys
    };
    let desk = desk_joins(dirs[1].path(), &home, &workspace, joined_keys()).await;

    // A change names a version the host does not run: it notes the version missing and asks its
    // members for it.
    let description = b"a version the host does not run".to_vec();
    let hash = blake3::hash(&description).to_hex().to_string();
    home.workspaces()
        .note_missing_surface(&workspace, APP, "notes", &hash);

    // What the desk is answered with, as its own device hears it.
    let (answers, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let keeper: Arc<dyn crate::workspaces::ContentKeeper> = Arc::new(Answers(answers));
    desk.workspaces().keep_content(&keeper);
    let asker = desk.workspaces().signing_device().cert.device_public_key;
    let ask = neighbour_wire::NeighbourMsg::DocumentContentWants {
        requester: tilo_peer_state::peer_handle(&asker),
        cluster_id: workspace.clone(),
        wants: vec![neighbour_wire::content::Wanted {
            app_id: APP.into(),
            hash: hash.clone(),
            have: Vec::new(),
        }],
    };
    assert!(
        desk.workspaces().send_member(
            WorkspaceId::parse(&workspace).expect("the workspace's id"),
            ask
        ),
        "the desk asks its host for the version"
    );
    let told = tokio::time::timeout(told_soon(), heard.recv())
        .await
        .expect("the host answers the desk")
        .expect("the host answers the desk");
    assert!(
        matches!(
            told,
            neighbour_wire::NeighbourMsg::DocumentContentLacks { .. }
        ),
        "the host keeps none of it: {told:?}"
    );

    // A member answers the host's own ask with it: the desk is answered with it, unasked.
    let member = [9; 32];
    let answer = neighbour_wire::NeighbourMsg::DocumentContentPieces {
        responder: tilo_peer_state::peer_handle(&member),
        requester: tilo_peer_state::peer_handle(
            &home.workspaces().signing_device().cert.device_public_key,
        ),
        cluster_id: workspace.clone(),
        pieces: vec![neighbour_wire::content::Piece {
            app_id: APP.into(),
            hash: hash.clone(),
            total: u64::try_from(description.len()).expect("its size"),
            offset: 0,
            bytes: description.clone(),
        }],
    };
    home.workspaces().content_for_host(
        &workspace,
        member,
        &postcard::to_allocvec(&answer).expect("the answer encodes"),
    );
    let mut arrived = Vec::new();
    tokio::time::timeout(told_soon(), async {
        while let Some(message) = heard.recv().await {
            if let neighbour_wire::NeighbourMsg::DocumentContentPieces { pieces, .. } = message {
                for piece in pieces {
                    arrived.extend_from_slice(&piece.bytes);
                }
                return;
            }
        }
    })
    .await
    .expect("the desk is answered with it, unasked");
    assert_eq!(
        arrived, description,
        "the member that was told none was kept is answered with it, unasked"
    );
    desk.shutdown().await;
    home.shutdown().await;
}

/// What `workspaces` answers `reader`'s read `command` of `workspace`, within the hang budget:
/// `what` names the wait.
async fn answered(
    workspaces: &Workspaces,
    (workspace, reader): (&str, &str),
    command: &Command,
    what: &str,
) -> collab_types::store::wire::Reply {
    tilo_test_env::within(what, workspaces.resource_read(workspace, reader, command))
        .await
        .expect("the read is answered")
}

/// `desk` takes in `workspace`, which `home` serves, as a copy synced with it, running the app
/// the tests write in: the moment it holds the copy, before the copy caught up.
async fn takes_in(desk: &TestHost, home: &TestHost, workspace: &str) -> WorkspaceId {
    declare_app(desk, APP, &surface());
    let hint = {
        let state = home.workspaces().workspace(workspace).await.unwrap();
        let hosted = state.lock().await;
        home.workspaces()
            .transport_hint(&hosted)
            .expect("the home device's address")
    };
    let workspace_id = WorkspaceId::parse(workspace).unwrap();
    desk.workspaces()
        .hold_as_member(workspace_id, &hint)
        .await
        .expect("the desk holds the workspace");
    workspace_id
}

/// A member's saved workspace changes can outnumber the live frames a link buffers. After
/// a restart its host still receives the last change, and new writes travel both ways.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_members_saved_changes_after_restart_leave_the_link_live() {
    use tilo_peer_state::workspace_membership::{SettingsChange, WorkspaceMembershipCommand};

    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &own_readers(home.workspaces()));
    let (key, cert) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        "desk",
        DeviceCapabilities::member(),
    );
    let desk =
        test_host_holding_as_member(desk_dir.path(), &key, &cert, Arc::clone(&desk_keys)).await;
    let id = takes_in(&desk, &home, &workspace).await;
    tilo_test_env::within("the desk receives the first note", async {
        while !reads_note(desk.workspaces(), &workspace, "home").await {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;

    desk.workspaces().set_member_link(id, false);
    for revision in 1..=300 {
        desk.workspaces()
            .commit_own_change(
                &workspace,
                WorkspaceMembershipCommand::Settings(SettingsChange::Rename {
                    name: format!("Studio {revision}"),
                }),
                None,
            )
            .await
            .unwrap();
    }
    write_note(desk.workspaces(), &workspace, "away", "while offline").await;
    assert!(!reads_note(home.workspaces(), &workspace, "away").await);
    desk.shutdown().await;
    let state = home.workspaces().workspace(&workspace).await.unwrap();
    let name = || async { state.lock().await.peer().governance().workspace_name() };
    assert_ne!(name().await.as_deref(), Some("Studio 300"));

    let desk = test_host_holding_as_member(desk_dir.path(), &key, &cert, desk_keys).await;
    declare_app(&desk, APP, &surface());
    tilo_test_env::within("the home device receives all the saved changes", async {
        while name().await.as_deref() != Some("Studio 300")
            || !reads_note(home.workspaces(), &workspace, "away").await
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    write_note(home.workspaces(), &workspace, "later", "from home").await;
    write_note(desk.workspaces(), &workspace, "back", "from the desk").await;
    tilo_test_env::within("both devices receive new notes", async {
        while !reads_note(desk.workspaces(), &workspace, "later").await
            || !reads_note(home.workspaces(), &workspace, "back").await
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    desk.shutdown().await;
    home.shutdown().await;
}

/// A part's own thread asks whether `workspace`'s copy caught up, as the first to ask: the watch
/// starts on the service's runtime, not the asker's, which has none.
fn watches_from_a_plain_thread(workspaces: &Workspaces, workspace: WorkspaceId) {
    let asking = workspaces.clone();
    let asked = std::thread::spawn(move || asking.member_caught_up(workspace).is_some())
        .join()
        .expect("asking from a thread no runtime drives answers");
    assert!(
        asked,
        "the copy's watch starts for a thread no runtime drives"
    );
}

/// `desk`, as its own session (through the shell, as `key`'s device) and as an app's window
/// (through its reads), the moment it holds its copy: both read the note `get` names, and the
/// session lists it, never that none is there.
async fn reads_the_note_at_once(
    desk: &TestHost,
    key: &ed25519_dalek::SigningKey,
    (workspace, reader): (&str, &str),
    get: &Command,
) {
    let itself = tilo_broker_core::services::DeviceSelf::of_the_device_key(key.clone());
    let listed = Command::Query(collab_types::store::Query::of(NOTE, 10));
    let (own, listing, read) = tokio::join!(
        tilo_test_env::within(
            "the desk's own session answers the read",
            desk.workspaces().own_resource_command(
                &itself,
                workspace,
                APP,
                get.clone(),
                Vec::new(),
            ),
        ),
        tilo_test_env::within(
            "the desk's own session lists the notes",
            desk.workspaces()
                .own_resource_command(&itself, workspace, APP, listed, Vec::new(),),
        ),
        answered(
            desk.workspaces(),
            (workspace, reader),
            get,
            "the desk answers the read",
        ),
    );
    let own = own.expect("the desk's own read is answered");
    let listing = listing.expect("the desk's own listing is answered");
    assert!(
        matches!(&listing, collab_types::store::wire::Reply::Page(page) if page.ids().any(|id| id == "home")),
        "the desk's own session listed {listing:?} of the notes the workspace holds"
    );
    assert!(
        matches!(own, collab_types::store::wire::Reply::Resource(Some(_))),
        "the desk's own session read {own:?} of a note the workspace holds"
    );
    assert!(
        matches!(read, collab_types::store::wire::Reply::Resource(Some(_))),
        "the desk read {read:?} of a note the workspace holds"
    );
}

/// Ada's desk asks for her note the moment it takes her workspace in, before its copy caught up
/// with her home device: the answer waits for the copy and is the note, never a none an app would
/// make a second note on. (Tasks opening on a phone that just joined makes its root on a none,
/// and every change her other devices write of it then waits behind that second first change.)
/// Once the copy caught up, the desk away from her home device (on a plane) answers from what it
/// holds at once, and so it does when it starts again there.
#[tokio::test]
async fn a_joined_copy_answers_a_read_once_it_caught_up_and_at_once_offline() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let (key, cert) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        "desk",
        DeviceCapabilities::member(),
    );
    let desk =
        test_host_holding_as_member(desk_dir.path(), &key, &cert, Arc::clone(&desk_keys)).await;
    let workspace_id = takes_in(&desk, &home, &workspace).await;
    assert!(
        !desk.workspaces().caught_up_once(workspace_id),
        "a copy just taken in has caught up with nothing"
    );
    watches_from_a_plain_thread(desk.workspaces(), workspace_id);
    let reader = hex::encode(desk.workspaces().signing_device().cert.user_public_key);
    let get = Command::Get {
        kind: NOTE.to_owned(),
        id: "home".to_owned(),
    };
    reads_the_note_at_once(&desk, &key, (&workspace, &reader), &get).await;
    assert!(
        desk.workspaces().caught_up_once(workspace_id),
        "the copy keeps that it caught up"
    );
    // Away from the home device, the desk catches up with nothing: it answers from what it holds
    // at once, and an app opening there makes what it holds none of.
    let nowhere = Command::Get {
        kind: NOTE.to_owned(),
        id: "nowhere".to_owned(),
    };
    desk.workspaces().set_member_link(workspace_id, false);
    let read = tilo_test_env::within(
        "the desk answers away from its home device",
        desk.workspaces()
            .resource_read(&workspace, &reader, &nowhere),
    )
    .await
    .expect("the read is answered");
    assert!(
        matches!(read, collab_types::store::wire::Reply::Resource(None)),
        "away from its home device the desk read {read:?} of a note nobody wrote"
    );
    // The desk starts again with the home device gone: its copy has not caught up since it
    // started, and answers at once all the same, as it caught up before.
    desk.shutdown().await;
    home.shutdown().await;
    let desk = test_host_holding_as_member(desk_dir.path(), &key, &cert, desk_keys).await;
    declare_app(&desk, APP, &surface());
    let caught_up = desk
        .workspaces()
        .member_caught_up(workspace_id)
        .expect("the copy started again with its link");
    assert!(
        !*caught_up.borrow(),
        "the copy reached no home device since it started"
    );
    let read = tilo_test_env::within(
        "the desk started again answers away from its home device",
        desk.workspaces()
            .resource_read(&workspace, &reader, &nowhere),
    )
    .await
    .expect("the read is answered");
    assert!(
        matches!(read, collab_types::store::wire::Reply::Resource(None)),
        "started again away from its home device the desk read {read:?}"
    );
    let read = answered(
        desk.workspaces(),
        (&workspace, &reader),
        &get,
        "the desk started again reads what it holds",
    )
    .await;
    assert!(
        matches!(read, collab_types::store::wire::Reply::Resource(Some(_))),
        "started again the desk read {read:?} of the note it holds"
    );
    desk.shutdown().await;
}

/// Ada's desk, joined and caught up, reads her workspace while it is busy: her home device writes
/// note after note, and the desk replays what it keeps over and over, as frames that wait for
/// what they build on ask it to. A read waits for what was told by the time it was asked, never
/// for a quiet moment: what is written after it does not make it wait longer, so the read is
/// answered within the bound however long the writing goes on, of a note and of none alike.
#[tokio::test(flavor = "multi_thread")]
async fn a_joined_copy_answers_a_read_while_its_workspace_keeps_moving() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    let (key, cert) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        "desk",
        DeviceCapabilities::member(),
    );
    let desk = test_host_holding_as_member(desk_dir.path(), &key, &cert, desk_keys).await;
    takes_in(&desk, &home, &workspace).await;
    let reader = hex::encode(desk.workspaces().signing_device().cert.user_public_key);
    let get = |id: &str| Command::Get {
        kind: NOTE.to_owned(),
        id: id.to_owned(),
    };
    reads_the_note_at_once(&desk, &key, (&workspace, &reader), &get("home")).await;
    // The workspace keeps moving from here on, until the reads below are answered.
    let (stop, mut stopped) = tokio::sync::watch::channel(false);
    let writing = {
        let (home, workspace, mut stopped) = (
            home.workspaces().clone(),
            workspace.clone(),
            stopped.clone(),
        );
        tokio::spawn(async move {
            for n in 0_u32.. {
                if *stopped.borrow_and_update() {
                    return;
                }
                write_note(&home, &workspace, &format!("busy-{n}"), "busy").await;
            }
        })
    };
    let replaying = {
        let (desk, workspace) = (desk.workspaces().clone(), workspace.clone());
        tokio::spawn(async move {
            let mut moved = desk.inner.replays_moved.subscribe();
            while !*stopped.borrow_and_update() {
                desk.replay_soon(workspace.clone());
                tokio::select! {
                    _ = moved.changed() => {}
                    _ = stopped.changed() => {}
                }
            }
        })
    };
    let itself = tilo_broker_core::services::DeviceSelf::of_the_device_key(key.clone());
    for id in ["home", "nowhere"] {
        let own = tilo_test_env::within(
            "the desk's own session answers while the workspace moves",
            desk.workspaces()
                .own_resource_command(&itself, &workspace, APP, get(id), Vec::new()),
        )
        .await
        .expect("the desk's own read is answered");
        let read = answered(
            desk.workspaces(),
            (&workspace, &reader),
            &get(id),
            "the desk answers while the workspace moves",
        )
        .await;
        let found = id == "home";
        for (how, answer) in [("its own session", &own), ("an app", &read)] {
            assert_eq!(
                matches!(answer, collab_types::store::wire::Reply::Resource(Some(_))),
                found,
                "{how} read {answer:?} of note {id} while the workspace moved"
            );
        }
    }
    stop.send_replace(true);
    writing.await.expect("the writes end");
    replaying.await.expect("the replays end");
    desk.shutdown().await;
    home.shutdown().await;
}

/// A member device's own copy writes the workspace's installed-apps records straight into its
/// store, as a device that skips the `install-app` action would: Notes swapped for another key's
/// package with no `dev`, and the home device's development build with its mark cleared, in one
/// write. The store's rule on an app's record before and after the change refuses it, so neither
/// reaches the home device, which every member follows.
#[tokio::test]
async fn a_synced_apps_record_cannot_swap_a_key_or_clear_a_development_build() {
    use tilo_peer_state::InstalledApp;
    const NOTES: &str = "so.tilo.notes";
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let original = |publisher: &str, app: &str, dev: bool| InstalledApp {
        release: tilo_peer_state::workspace_membership::AppRelease {
            app: app.into(),
            version: "1.0.0".into(),
            package: "11".repeat(32),
            publisher: publisher.into(),
            file: Some("22".repeat(32)),
            dev,
            ..Default::default()
        },
        installed_by: hex::encode(home.workspaces().signing_device().cert.user_public_key),
        installed_at_ns: tilo_clock::unix_now_ns(),
    };
    let real = "aa".repeat(32);
    let home_device = home.workspaces().signing_device().cert.device_public_key;
    let dev_device = hex::encode(home_device);
    let dev_id = tilo_app_package::dev_app_id(NOTES, &home_device);
    home.workspaces()
        .write_app_records(
            &workspace,
            vec![
                (NOTES.to_owned(), Some(original(&real, NOTES, false))),
                (dev_id.clone(), Some(original(&dev_device, &dev_id, true))),
            ],
            false,
        )
        .await
        .expect("the home device records Notes and a development build");
    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, desk_keys).await;
    tilo_test_env::within("the desk reads the apps", async {
        while !desk
            .workspaces()
            .app_versions(&workspace)
            .await
            .unwrap_or_default()
            .iter()
            .any(|installed| installed.release.app == dev_id)
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    let mallory = "cc".repeat(32);
    let mut swapped = original(&mallory, NOTES, false);
    swapped.release.package = "33".repeat(32);
    swapped.release.file = Some("44".repeat(32));
    let cleared = original(&dev_device, &dev_id, false);
    let written = desk
        .workspaces()
        .write_app_records(
            &workspace,
            vec![
                (NOTES.to_owned(), Some(swapped)),
                (dev_id.clone(), Some(cleared)),
            ],
            false,
        )
        .await;
    // Give the host time to take the synced record in, then read what every member follows.
    let mut taken = None;
    for _ in 0..150 {
        let versions = home
            .workspaces()
            .app_versions(&workspace)
            .await
            .unwrap_or_default();
        let notes = versions.iter().find(|i| i.release.app == NOTES).cloned();
        let dev = versions.iter().find(|i| i.release.app == dev_id).cloned();
        if notes
            .as_ref()
            .is_some_and(|n| n.release.publisher == mallory)
            || dev.as_ref().is_some_and(|d| !d.release.dev)
        {
            taken = Some((notes, dev));
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        taken.is_none(),
        "the home device took in a member's synced apps record that swaps a key or clears a \
         development build: {taken:#?}"
    );
    assert!(
        written.is_err(),
        "the desk's own store took the write: {written:?}"
    );
    desk.shutdown().await;
    home.shutdown().await;
}
