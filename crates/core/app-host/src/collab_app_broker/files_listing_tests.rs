//! What the workspace's listing offers on its own folder is answered, each call made as its row
//! offers it.

#![allow(
    clippy::significant_drop_tightening,
    reason = "fixtures keep the recorder while asserting on it"
)]

use std::sync::Mutex;

use serde_json::{Map, Value, json};
use tilo_actions::remote::{
    APPLICATION_RESOURCE_PREFIX, Caller, InvokeArgument, InvokeRequest, RemoteActionTarget,
};
use tilo_actions::{InvocationId, InvocationUpdate};

use tilo_workspace_service::workspaces::{Asked, NamingResource, SentMessage};

use crate::services::{FilesEntry, FilesTreePuts};
use crate::test_support::{WorkspaceId, WorkspaceTree};

use super::*;

/// The person's root.
fn root() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[1; 32])
}

fn owner_id() -> String {
    hex::encode(root().verifying_key().to_bytes())
}

/// What reached the workspace's folder: the reads, each its action and arguments. The writer is
/// refused: no call here puts a file or changes the folder. Beside them, the messages the
/// workspace's records hold, each by its conversation and id, and the resources that name a
/// content ([`Named`]).
#[derive(Default)]
struct Recorder(
    Mutex<Vec<(String, Map<String, Value>)>>,
    Vec<(tilo_action_policy::turn::Turn, SentMessage)>,
    Mutex<Vec<Named>>,
);

/// A resource that names a content, as a workspace's index of what its resources name holds it:
/// the workspace, the content's address, the resource, and the people its readers are (`*` for
/// every member).
struct Named {
    workspace: String,
    address: String,
    resource: NamingResource,
    readers: Vec<String>,
}

/// What the recorder's workspace folder holds: a folder `Inbox` with one file in it.
const HELD: [(&str, bool); 2] = [("Inbox", true), ("Inbox/plan.md", false)];

impl FilesTreePuts for Recorder {
    fn put(
        &self,
        _workspace: WorkspaceId,
        _arguments: &Map<String, Value>,
        _call: Option<crate::services::FilesPutCall<'_>>,
        _confirm: &crate::services::FilesConfirm<'_>,
    ) -> Result<Value, String> {
        Err("no put reaches the folder here".to_owned())
    }

    fn entries(
        &self,
        _workspace: WorkspaceId,
        folder: &str,
        below: bool,
    ) -> Result<Vec<FilesEntry>, String> {
        Ok(HELD
            .into_iter()
            .filter(|(path, _)| {
                let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
                parent == folder || (below && path.starts_with(folder))
            })
            .map(|(path, folder)| FilesEntry {
                path: path.to_owned(),
                folder,
                id: path.to_owned(),
            })
            .collect())
    }

    fn read(
        &self,
        _workspace: WorkspaceId,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Value, String> {
        self.0
            .lock()
            .unwrap()
            .push((action.to_owned(), arguments.clone()));
        Ok(json!({"read": action}))
    }

    fn change(
        &self,
        _workspace: WorkspaceId,
        _verb: &str,
        _arguments: &Map<String, Value>,
        _call: Option<crate::services::FilesPutCall<'_>>,
        _confirm: &crate::services::FilesConfirm<'_>,
    ) -> Result<Value, String> {
        Err("no change reaches the folder here".to_owned())
    }

    fn sent_carrying(
        &self,
        _workspace: WorkspaceId,
        turn: &tilo_action_policy::turn::Turn,
        hash: &str,
    ) -> Option<SentMessage> {
        self.1
            .iter()
            .find(|(sent, _)| sent == turn)
            .map(|(_, message)| message.clone())
            .filter(|message| message.carries.iter().any(|carried| carried == hash))
    }

    fn reads_named_content(
        &self,
        workspace: WorkspaceId,
        reader: &str,
        address: &str,
        asked: Asked,
        reads: &mut (dyn FnMut(&str, &str, &str) -> bool + Send),
    ) -> bool {
        // A reader set that stays on this device reads nothing asked from another.
        let here = format!("{}{reader}", collab_types::DEVICE_READERS);
        self.2
            .lock()
            .unwrap()
            .iter()
            .filter(|named| named.workspace == workspace.to_string() && named.address == address)
            .filter(|named| {
                named.readers.iter().any(|one| {
                    one == "*" || one == reader || (asked == Asked::Here && *one == here)
                })
            })
            .any(|named| {
                reads(
                    &named.resource.app,
                    &named.resource.kind,
                    &named.resource.id,
                )
            })
    }
}

struct Fixture {
    state: Arc<AppBrokerState>,
    recorder: Arc<Recorder>,
    workspace: String,
    /// The broker's turn, where a call made as part of an admitted invocation is handed to be
    /// dispatched, as the live broker's loop takes it: kept only by a fixture whose test serves
    /// it ([`fixture_serving_turn`]). Every other drops it, so such a call fails at once rather
    /// than waiting on a turn nobody serves.
    turn: Option<
        Mutex<std::sync::mpsc::Receiver<crate::collab_app_broker::ActionDirectoryBridgeRequest>>,
    >,
    _home: tempfile::TempDir,
}

/// A workspace with an owner, holding a folder `Inbox` with one file in it.
fn fixture() -> Fixture {
    fixture_with(Recorder::default(), |_| {})
}

/// [`fixture`], its records `recorder`'s and its rules changed by `rules`.
fn fixture_with(recorder: Recorder, rules: impl FnOnce(&mut Workspace)) -> Fixture {
    Fixture {
        turn: None,
        ..fixture_serving_turn(recorder, rules)
    }
}

/// [`fixture_with`], keeping the broker's turn for its test to serve.
fn fixture_serving_turn(recorder: Recorder, rules: impl FnOnce(&mut Workspace)) -> Fixture {
    let home = tempfile::tempdir().unwrap();
    let mut workspace = Workspace::new(WorkspaceId::from_u128(71), "Files listing");
    workspace.policy.set_owner(owner_id());
    rules(&mut workspace);
    let id = workspace.id().to_string();
    let mut tree = WorkspaceTree::default();
    tree.desktop.workspaces.push(workspace);
    tree.persist_path = Some(home.path().join("state.json"));
    let membership = tree.shared();
    let recorder = Arc::new(recorder);
    let services = crate::services::ProcessServices {
        files_open: Some(Arc::clone(&recorder) as Arc<dyn FilesTreePuts>),
        ..membership.services()
    };
    let (state, turn) = AppBrokerState::test_state(Some(membership.authority()), services);
    Fixture {
        state,
        recorder,
        workspace: id,
        turn: Some(Mutex::new(turn)),
        _home: home,
    }
}

/// The owner, acting as themselves.
fn owner(workspace: &str) -> Caller {
    Caller::local_person(owner_id())
        .in_workspace(workspace)
        .in_new_execution()
}

/// Wait for `pending` with this test's thread.
async fn settled<T>(mut pending: tilo_actions::remote::Pending<T>) -> T {
    loop {
        match pending.poll_ready() {
            tilo_actions::remote::PendingPoll::Ready(value) => return value,
            tilo_actions::remote::PendingPoll::Waiting => tokio::task::yield_now().await,
            tilo_actions::remote::PendingPoll::Abandoned => panic!("the call was abandoned"),
        }
    }
}

/// The rows the workspace's listing offers `caller` beneath `parent`, the top when `None`.
fn listed(
    state: &Arc<AppBrokerState>,
    caller: &Caller,
    workspace: &str,
    parent: Option<&str>,
) -> Vec<tilo_actions::remote::CatalogueRow> {
    state
        .action_query(
            caller,
            &tilo_actions::remote::CatalogueQuery {
                provider: Some(tilo_actions::remote::workspace_provider(workspace)),
                parent_resource: parent.map(str::to_owned),
                max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
                ..tilo_actions::remote::CatalogueQuery::default()
            },
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the broker answers")
        .expect("the listing answers")
        .rows
}

/// The call of what `row` offers, as a caller going through the listing makes it.
fn offered(row: &tilo_actions::remote::CatalogueRow) -> InvokeRequest {
    let action = row.action.as_ref().expect("the row offers an action");
    InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: row.provider.clone(),
            address: action.address.clone(),
        },
        argument: InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// The output the read `request` ends with, once it ends.
async fn finished(state: &Arc<AppBrokerState>, caller: &Caller, request: &InvokeRequest) -> Value {
    loop {
        if let Some(seen) = state.action_observe(caller, &request.invocation) {
            match seen.update {
                InvocationUpdate::Succeeded { output, .. } => {
                    return output.value.unwrap_or_default();
                }
                InvocationUpdate::Failed { error, .. } => panic!("the read failed: {error:?}"),
                InvocationUpdate::Cancelled { .. } => panic!("the read was cancelled"),
                _ => {}
            }
        }
        tokio::task::yield_now().await;
    }
}

/// What the workspace's listing offers on its folder is answered, each called as its row offers
/// it: the folder's `list` reads what the workspace's own folder holds, a folder's `list` what
/// that folder does and a file's `read-text` what it says, the path named by the row's own
/// resource. A person who is no member of the workspace is refused, and nothing is read.
#[tokio::test]
async fn what_the_listing_offers_on_the_folder_is_answered_as_offered() {
    let fixture = fixture();
    let caller = owner(&fixture.workspace);
    let folder = format!(
        "{APPLICATION_RESOURCE_PREFIX}{}",
        fs_protocol::tree::FILES_APP
    );
    let top = listed(&fixture.state, &caller, &fixture.workspace, None);
    let files = top
        .iter()
        .find(|row| row.resource.id == folder)
        .unwrap_or_else(|| panic!("the top of the listing offers Files: {top:?}"));
    let beneath = listed(&fixture.state, &caller, &fixture.workspace, Some(&folder));
    let row = |path: &str| {
        beneath
            .iter()
            .find(|row| row.resource.label == path)
            .unwrap_or_else(|| panic!("the folder lists {path}: {beneath:?}"))
    };
    let calls = [
        (files, fs_protocol::tree::LIST, json!({})),
        (
            row("Inbox"),
            fs_protocol::tree::LIST,
            json!({"folder": "Inbox"}),
        ),
        (
            row("Inbox/plan.md"),
            fs_protocol::tree::READ_TEXT,
            json!({"file": "Inbox/plan.md"}),
        ),
    ];
    for (at, (row, action, arguments)) in calls.iter().enumerate() {
        let request = offered(row);
        assert_eq!(request.target.address.action, *action, "{row:?}");
        tilo_test_env::within(
            "the person's read of their folder is admitted",
            settled(fixture.state.action_invoke(&caller, None, None, &request)),
        )
        .await
        .unwrap_or_else(|error| panic!("{action} of {:?} is answered: {error:?}", row.resource));
        let answer = tilo_test_env::within(
            "the read of the workspace's folder completes",
            finished(&fixture.state, &caller, &request),
        )
        .await;
        assert_eq!(
            answer,
            json!({"read": action}),
            "the folder's answer is the call's"
        );
        assert!(
            fixture
                .state
                .action_observe(&caller, &request.invocation)
                .is_some_and(|seen| seen.untrusted),
            "names and what a file says are content from outside, and its observer is told"
        );
        let reads = fixture.recorder.0.lock().unwrap();
        assert_eq!(reads.len(), at + 1, "one read reached the folder");
        assert_eq!(reads[at].0, *action);
        assert_eq!(
            Value::Object(reads[at].1.clone()),
            *arguments,
            "the row's resource names what is read"
        );
    }

    // A person who is no member of the workspace reads none of its files.
    let stranger = Caller::local_person("b2".repeat(32))
        .in_workspace(&fixture.workspace)
        .in_new_execution();
    let request = offered(files);
    assert!(
        settled(fixture.state.action_invoke(&stranger, None, None, &request))
            .await
            .is_err(),
        "a person who is no member is refused"
    );
    assert_eq!(
        fixture.recorder.0.lock().unwrap().len(),
        calls.len(),
        "nothing was read for a refused caller"
    );
}

/// The file a message sends the agent, the version it names: what the turn may read.
const SENT: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
/// Another file of the workspace, which no message sends.
const OTHER: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
/// The version the sent file's path holds after it was sent: `Inbox/plan.md` edited.
const EDITED: &str = "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3";

/// The person whose read of the workspace ended before they sent a file.
const LAPSED: &str = "d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4";

/// The conversation the messages are in.
const CONVERSATION: &str = "so.tilo.chat/channel-1";

/// When the lapsed person's read of the workspace ended, in Unix seconds.
fn lapsed_at() -> u64 {
    tilo_clock::unix_now().saturating_sub(3_600)
}

/// A turn of the message `message` in `conversation`.
fn turn(conversation: &str, message: &str) -> tilo_action_policy::turn::Turn {
    tilo_action_policy::turn::Turn::new(conversation, message)
}

/// The messages the workspace holds: the owner's that sends [`SENT`], the owner's that sends
/// nothing, the lapsed person's that sends [`SENT`] after their read ended, and the lapsed
/// person's that sent it while they could still read it.
fn messages() -> Recorder {
    let sent = |by: &str, at_s: u64, carries: &[&str]| SentMessage {
        by: by.to_owned(),
        at: jiff::Timestamp::from_second(i64::try_from(at_s).unwrap())
            .unwrap()
            .to_string(),
        carries: carries.iter().map(|hash| (*hash).to_owned()).collect(),
    };
    let now = tilo_clock::unix_now();
    Recorder(
        Mutex::default(),
        vec![
            (
                turn(CONVERSATION, "sends"),
                sent(&owner_id(), now.saturating_sub(60), &[SENT]),
            ),
            (
                turn(CONVERSATION, "says"),
                sent(&owner_id(), now.saturating_sub(60), &[]),
            ),
            (
                turn(CONVERSATION, "lapsed"),
                sent(LAPSED, lapsed_at().saturating_add(60), &[SENT]),
            ),
            (
                turn(CONVERSATION, "before"),
                sent(LAPSED, lapsed_at().saturating_sub(60), &[SENT]),
            ),
            (
                turn(CONVERSATION, "untimed"),
                SentMessage {
                    at: String::new(),
                    ..sent(&owner_id(), now, &[SENT])
                },
            ),
        ],
        Mutex::default(),
    )
}

/// The workspace's rules: the owner refuses their agent Files, and the lapsed person read the
/// workspace until [`lapsed_at`].
fn rules(workspace: &mut Workspace) {
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    use tilo_action_types::{KindSet, Lifetime};
    let id = workspace.id().to_string();
    workspace.policy.grant(Grant::new(
        "scout-reads-no-files",
        Grantee::agent("scout", owner_id()),
        TreePath::workspace(&id).app(fs_protocol::tree::FILES_APP),
        KindSet::READ_UNDOABLE,
        Answer::Deny,
        Grantee::person(owner_id()),
    ));
    workspace.policy.grant(
        Grant::new(
            "lapsed-reads",
            Grantee::person(LAPSED),
            TreePath::workspace(&id),
            KindSet::READ,
            Answer::Allow,
            Grantee::person(owner_id()),
        )
        .with_lifetime(Lifetime::Until(lapsed_at().saturating_mul(1_000))),
    );
}

/// The owner's agent inside the turn of `message` in `conversation`, holding what its
/// certificate delegates to it, as a triggered turn's calls are made.
fn agent_turn(workspace: &str, conversation: &str, message: &str) -> Caller {
    Caller::agent_turn(
        ("scout", owner_id()),
        owner_id(),
        turn(conversation, message),
    )
    .in_workspace(workspace)
    .granting(tilo_action_policy::roles::certified_agent(
        workspace,
        ("scout", &owner_id()),
        &owner_id(),
    ))
}

/// [`agent_turn`] in [`CONVERSATION`], in a run of its own.
fn agent_in(workspace: &str, message: &str) -> Caller {
    agent_turn(workspace, CONVERSATION, message).in_new_execution()
}

/// Files' `read-text` of the workspace's folder with `arguments`.
fn read_text(workspace: &str, arguments: Value) -> InvokeRequest {
    let Value::Object(arguments) = arguments else {
        panic!("the arguments are an object")
    };
    InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: tilo_actions::remote::workspace_provider(workspace),
            address: tilo_actions::ActionAddress {
                resource: format!(
                    "{APPLICATION_RESOURCE_PREFIX}{}",
                    fs_protocol::tree::FILES_APP
                ),
                action: fs_protocol::tree::READ_TEXT.to_owned(),
            },
        },
        argument: InvokeArgument::Json(arguments),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// The address a message names `hash` by.
fn address(hash: &str) -> Value {
    json!({"content": format!("tilo.content:{hash}")})
}

/// `caller`'s read with `arguments` is refused as not permitted, and nothing reaches the folder.
async fn refused(fixture: &Fixture, caller: &Caller, arguments: Value, why: &str) {
    let before = fixture.recorder.0.lock().unwrap().len();
    let request = read_text(&fixture.workspace, arguments);
    let answer = tilo_test_env::within(
        "the broker answers the read",
        settled(fixture.state.action_invoke(caller, None, None, &request)),
    )
    .await;
    assert!(
        matches!(answer, Err(ActionCallError::NotPermitted)),
        "{why}: {answer:?}"
    );
    assert_eq!(
        fixture.recorder.0.lock().unwrap().len(),
        before,
        "{why}: nothing reached the folder"
    );
}

/// Once `caller`'s turn ended, its read with `arguments` is refused with the turn's run, and
/// nothing reaches the folder.
async fn refused_once_the_turn_ended(fixture: &Fixture, caller: &Caller, arguments: Value) {
    caller
        .execution_lease()
        .expect("the turn runs in a run of its own")
        .close();
    let reads = fixture.recorder.0.lock().unwrap().len();
    let request = read_text(&fixture.workspace, arguments);
    let answer = tilo_test_env::within(
        "the broker answers the read",
        settled(fixture.state.action_invoke(caller, None, None, &request)),
    )
    .await;
    assert!(
        matches!(answer, Err(ActionCallError::Unavailable { .. })),
        "a read after the turn ended is refused with the turn's run: {answer:?}"
    );
    assert_eq!(
        fixture.recorder.0.lock().unwrap().len(),
        reads,
        "nothing was read after the turn ended"
    );
}

/// A file a message sends the agent is shared with the turn the message started: that one
/// version, by its content hash, labelled as content from outside, while the turn goes. Another
/// file, another version of the same path and a message that sends none stay refused, as does
/// anything once the turn ended.
#[tokio::test]
async fn a_turn_reads_the_version_its_message_sends_and_nothing_else() {
    let fixture = fixture_with(messages(), rules);
    let workspace = fixture.workspace.clone();

    // The attached version is read, and its observer is told it is content from outside.
    let caller = agent_in(&workspace, "sends");
    let request = read_text(&workspace, address(SENT));
    tilo_test_env::within(
        "the turn's read of the file its message sends is admitted",
        settled(fixture.state.action_invoke(&caller, None, None, &request)),
    )
    .await
    .unwrap_or_else(|error| panic!("the turn reads the file its message sends: {error:?}"));
    let answer = tilo_test_env::within(
        "the read completes",
        finished(&fixture.state, &caller, &request),
    )
    .await;
    assert_eq!(answer, json!({"read": "read-text"}));
    assert!(
        fixture
            .state
            .action_observe(&caller, &request.invocation)
            .is_some_and(|seen| seen.untrusted),
        "what a sent file says reaches the turn labelled as content from outside"
    );
    {
        let reads = fixture.recorder.0.lock().unwrap();
        assert_eq!(reads.len(), 1, "one read reached the folder");
        assert_eq!(Value::Object(reads[0].1.clone()), address(SENT));
    }

    // Another file of the workspace, by its content or its path, is refused.
    refused(&fixture, &caller, address(OTHER), "another file").await;
    refused(
        &fixture,
        &caller,
        json!({"file": "Inbox/plan.md"}),
        "a file by its path",
    )
    .await;
    refused(&fixture, &caller, json!({"folder": "Inbox"}), "the folder").await;

    // The path's later version is another version, and is refused.
    refused(
        &fixture,
        &caller,
        address(EDITED),
        "the path's edited version",
    )
    .await;

    // A turn of a message that sends nothing claims the file in vain, as does a turn naming the
    // sending message in another conversation.
    let claims = agent_in(&workspace, "says");
    refused(
        &fixture,
        &claims,
        address(SENT),
        "a file the message does not send",
    )
    .await;
    let elsewhere = agent_turn(&workspace, "so.tilo.chat/channel-2", "sends").in_new_execution();
    refused(
        &fixture,
        &elsewhere,
        address(SENT),
        "the message, named in a conversation it is not in",
    )
    .await;

    // Once the turn ended, the file it read is refused.
    refused_once_the_turn_ended(&fixture, &caller, address(SENT)).await;
    // The agent holds no grant of the folder: without a turn, the same read is refused.
    let outside = agent_turn(&workspace, CONVERSATION, "sends");
    refused(
        &fixture,
        &outside,
        address(SENT),
        "a turn with no run of its own",
    )
    .await;
}

/// A file is shared as its sender stood when they sent it: one they sent while they could read
/// the workspace is read, one sent after their read ended is refused, and one whose message names
/// no time it was sent at is refused, whatever its sender may read now.
#[tokio::test]
async fn a_file_is_shared_as_its_sender_stood_when_they_sent_it() {
    let fixture = fixture_with(messages(), rules);
    let workspace = fixture.workspace.clone();

    // A file sent by someone who could no longer read it is refused; one they sent while they
    // could is read.
    let lapsed = agent_in(&workspace, "lapsed");
    refused(
        &fixture,
        &lapsed,
        address(SENT),
        "a file its sender could not read when they sent it",
    )
    .await;
    // A message that names no time it was sent at shares nothing, though its sender may read
    // the file now: what they could read when they sent it is not known.
    let untimed = agent_in(&workspace, "untimed");
    refused(
        &fixture,
        &untimed,
        address(SENT),
        "a file whose message names no time it was sent at",
    )
    .await;
    let before = agent_in(&workspace, "before");
    let request = read_text(&workspace, address(SENT));
    tilo_test_env::within(
        "a file sent while its sender could read it is read",
        settled(fixture.state.action_invoke(&before, None, None, &request)),
    )
    .await
    .unwrap_or_else(|error| panic!("the sender could read it when they sent it: {error:?}"));
    tilo_test_env::within(
        "the read completes",
        finished(&fixture.state, &before, &request),
    )
    .await;
}

/// A member who reads the workspace, and whom a rule refuses its secrets app.
const BO: &str = "e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5";
/// A person with no part in the workspace.
const CY: &str = "f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6";

/// The app whose message attachments name the content, and the one Bo is refused.
const CHAT: &str = "test.chat";
const SECRETS: &str = "test.secrets";

/// Contents the workspace's resources name: a file a message carries, read by every member; one
/// sealed to the owner; one sealed to Bo; one kept by the secrets app, read by every member; one
/// only another workspace names; one the owner reads on this device alone; and one nothing names.
const SHARED: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const OWNERS: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const BOS: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const SECRET: &str = "4444444444444444444444444444444444444444444444444444444444444444";
const ELSEWHERE: &str = "5555555555555555555555555555555555555555555555555555555555555555";
const UNKNOWN: &str = "6666666666666666666666666666666666666666666666666666666666666666";
/// Content only a resource the owner reads on this device alone names.
const KEPT_HERE: &str = "7777777777777777777777777777777777777777777777777777777777777777";

/// The resources of the workspace `workspace` (and one of another) that name content.
fn naming(workspace: &str) -> Vec<Named> {
    let named = |address: &str, (app, id): (&str, &str), readers: &[&str]| Named {
        workspace: workspace.to_owned(),
        address: address.to_owned(),
        resource: NamingResource {
            app: app.to_owned(),
            kind: format!("tl.{app}.Attached"),
            id: id.to_owned(),
        },
        readers: readers.iter().map(|one| (*one).to_owned()).collect(),
    };
    let mut elsewhere = named(ELSEWHERE, (CHAT, "there"), &["*"]);
    elsewhere.workspace = WorkspaceId::from_u128(72).to_string();
    vec![
        named(SHARED, (CHAT, "shared"), &["*"]),
        named(OWNERS, (CHAT, "owners"), &[&owner_id()]),
        named(BOS, (CHAT, "bos"), &[BO]),
        named(SECRET, (SECRETS, "secret"), &["*"]),
        named(
            KEPT_HERE,
            (CHAT, "kept-here"),
            &[&format!("{}{}", collab_types::DEVICE_READERS, owner_id())],
        ),
        elsewhere,
    ]
}

/// The workspace's rules: Bo reads the workspace, and is refused its secrets app.
fn bo_reads(workspace: &mut Workspace) {
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    use tilo_action_types::KindSet;
    let id = workspace.id().to_string();
    workspace.policy.grant(Grant::new(
        "bo-reads",
        Grantee::person(BO),
        TreePath::workspace(&id),
        KindSet::READ,
        Answer::Allow,
        Grantee::person(owner_id()),
    ));
    workspace.policy.grant(Grant::new(
        "bo-reads-no-secrets",
        Grantee::person(BO),
        TreePath::workspace(&id).app(SECRETS),
        KindSet::READ,
        Answer::Deny,
        Grantee::person(owner_id()),
    ));
}

/// `person`, acting as themselves in `workspace`.
fn person_in(person: &str, workspace: &str) -> Caller {
    Caller::local_person(person.to_owned())
        .in_workspace(workspace)
        .in_new_execution()
}

/// `caller` reads the content at `address` by it, and the read reaches the folder.
async fn reads(fixture: &Fixture, caller: &Caller, address: &str, why: &str) {
    let request = read_text(&fixture.workspace, self::address(address));
    tilo_test_env::within(
        "the broker answers the read",
        settled(fixture.state.action_invoke(caller, None, None, &request)),
    )
    .await
    .unwrap_or_else(|error| panic!("{why}: {error:?}"));
    tilo_test_env::within(
        "the read completes",
        finished(&fixture.state, caller, &request),
    )
    .await;
    let reads = fixture.recorder.0.lock().unwrap();
    assert_eq!(
        reads
            .last()
            .map(|(_, arguments)| Value::Object(arguments.clone())),
        Some(self::address(address)),
        "{why}: the read reached the folder"
    );
}

/// `caller`'s read of the content at `address` is refused exactly as their read of content
/// nothing names, and nothing reaches the folder.
async fn refused_as_unknown(fixture: &Fixture, caller: &Caller, address: &str, why: &str) {
    let before = fixture.recorder.0.lock().unwrap().len();
    let mut answers = Vec::new();
    for asked in [UNKNOWN, address] {
        let request = read_text(&fixture.workspace, self::address(asked));
        answers.push(
            tilo_test_env::within(
                "the broker answers the read",
                settled(fixture.state.action_invoke(caller, None, None, &request)),
            )
            .await,
        );
    }
    assert!(
        matches!(answers[0], Err(ActionCallError::NotPermitted)),
        "content nothing names is refused: {:?}",
        answers[0]
    );
    assert_eq!(
        answers[1], answers[0],
        "{why}: refused as content nothing names"
    );
    assert_eq!(
        fixture.recorder.0.lock().unwrap().len(),
        before,
        "{why}: nothing reached the folder"
    );
}

/// Content is read by its address by whoever may read a resource of this workspace that names
/// it, as they read that resource: the owner, and a member who reads it. Anyone else is refused
/// exactly as for content nothing names, which says nothing of whether the workspace keeps it: a
/// person with no part in the workspace, a member the content's only resource is sealed from or
/// whose rules refuse its app, an agent whose person may not read it, and anyone asking for what
/// only another workspace names. Once nothing names it any more, its former reader is refused.
#[tokio::test]
async fn content_is_read_by_its_address_only_through_a_resource_its_reader_reads() {
    let workspace = WorkspaceId::from_u128(71).to_string();
    let fixture = fixture_with(
        Recorder(Mutex::default(), Vec::new(), Mutex::new(naming(&workspace))),
        bo_reads,
    );
    assert_eq!(fixture.workspace, workspace);
    let (owner, bo, cy) = (
        owner(&workspace),
        person_in(BO, &workspace),
        person_in(CY, &workspace),
    );

    // The owner reads what a resource they read names, their sealed one too; nothing reads
    // every content, so not even the owner reads what nothing here names.
    reads(&fixture, &owner, SHARED, "the owner reads a message's file").await;
    reads(
        &fixture,
        &owner,
        OWNERS,
        "the owner reads the file sealed to them",
    )
    .await;
    refused_as_unknown(&fixture, &owner, BOS, "the owner, of a file sealed to Bo").await;
    refused_as_unknown(
        &fixture,
        &owner,
        ELSEWHERE,
        "the owner, of a file only another workspace names",
    )
    .await;

    // A member who reads the message reads its file.
    reads(&fixture, &bo, SHARED, "Bo reads a message's file").await;
    reads(&fixture, &bo, BOS, "Bo reads the file sealed to them").await;

    // Who may not read the resource is refused as for content nothing names.
    refused_as_unknown(
        &fixture,
        &cy,
        SHARED,
        "a person with no part in the workspace",
    )
    .await;
    refused_as_unknown(&fixture, &bo, OWNERS, "Bo, of the file sealed to the owner").await;
    refused_as_unknown(
        &fixture,
        &bo,
        SECRET,
        "Bo, of a file of an app refused them",
    )
    .await;

    // The owner's agent, holding its default preset, reads what its person reads of the
    // message, and is refused the file sealed to Bo, its only resource.
    let agent = agent_turn(&workspace, CONVERSATION, "says").in_new_execution();
    reads(&fixture, &agent, SHARED, "the agent reads a message's file").await;
    refused_as_unknown(&fixture, &agent, BOS, "the agent, of a file sealed to Bo").await;

    // The message drops the file: its former reader is refused it.
    fixture
        .recorder
        .2
        .lock()
        .unwrap()
        .retain(|named| named.address != SHARED);
    refused_as_unknown(&fixture, &bo, SHARED, "Bo, once nothing names the file").await;
}

/// Content a resource names that its person reads on this device alone is read by its address
/// on this device, and refused to that person's call from another of their devices exactly as
/// content nothing names, while what they read everywhere reaches them there too.
#[tokio::test]
async fn content_kept_on_this_device_alone_is_refused_to_a_call_from_another() {
    let workspace = WorkspaceId::from_u128(71).to_string();
    let fixture = fixture_serving_turn(
        Recorder(Mutex::default(), Vec::new(), Mutex::new(naming(&workspace))),
        |_| {},
    );
    let here = owner(&workspace);
    reads(&fixture, &here, KEPT_HERE, "the owner, on this device").await;

    let elsewhere = owner(&workspace).from_another_device();
    reads(
        &fixture,
        &elsewhere,
        SHARED,
        "the owner, from another device, of a message's file",
    )
    .await;
    refused_as_unknown(
        &fixture,
        &elsewhere,
        KEPT_HERE,
        "the owner, from another device, of a file kept on this one",
    )
    .await;

    // A read here that is part of what a call started (an app's action, an agent's run) is
    // asked from the device that call came from, though its own caller is one of this device's:
    // the call's certified origin names the device it was admitted from. Started on another
    // device, the file kept on this one is refused; started here, it is read.
    let (clock, _control) = crate::policy_clock::OwnerPolicyClock::for_test(1);
    // The policy time is live only while its origin is.
    let policy = clock.new_origin();
    let device = ed25519_dalek::SigningKey::from_bytes(&[43; 32]);
    let certificate = device_of_the_owner(&device);
    let authority = Arc::new(Device {
        time: policy.capture().unwrap(),
        here: Mutex::new(certificate.device_public_key),
    });
    assert!(
        fixture
            .state
            .certificate_authority
            .set(authority.clone())
            .is_ok()
    );
    let origin = InvocationCaller::Certified {
        caller: Box::new(
            fixture
                .state
                .verify_action_caller(
                    &workspace,
                    &crate::collab_app_broker::tests::presentation(
                        &workspace,
                        &certificate,
                        &device,
                    ),
                )
                .expect("the device's certificate is admitted"),
        ),
        foreign_restriction: false,
    };
    let caller = Caller::authenticated(certificate.user_public_key, certificate.device_public_key)
        .in_workspace(&workspace)
        .in_new_execution();
    read_within(&fixture, &caller, &origin, KEPT_HERE)
        .await
        .expect("a run this device started reads as this device");
    // The same certified origin, held by a device that is not the one it names.
    *authority.here.lock().unwrap() = [44; 32];
    assert_eq!(
        read_within(&fixture, &caller, &origin, KEPT_HERE).await,
        Err(ActionCallError::NotPermitted),
        "a run another device started reads as that device: refused as content nothing names"
    );
}

/// The device this broker runs on, as its certificate authority names it, which admits the
/// certificates the owner's root signed, at the policy time it keeps.
struct Device {
    time: crate::policy_clock::PolicyTime,
    here: Mutex<[u8; 32]>,
}

impl crate::certificate_authority::CertificateAuthority for Device {
    fn policy_time(&self) -> Result<Option<crate::policy_clock::PolicyTime>, String> {
        Ok(Some(self.time.clone()))
    }

    fn authorize(
        &self,
        _: uuid::Uuid,
        certificate: &tilo_user_identity::DeviceCert,
    ) -> Result<(), String> {
        tilo_user_identity::verify_device_cert(certificate).map_err(|error| error.to_string())
    }

    fn device(&self) -> Option<[u8; 32]> {
        Some(*self.here.lock().unwrap())
    }
}

/// `caller`'s read of `address`, part of the invocation `origin`, as the broker answers it once
/// the read is done.
async fn read_within(
    fixture: &Fixture,
    caller: &Caller,
    origin: &InvocationCaller,
    address: &str,
) -> Result<(), ActionCallError> {
    let request = read_text(&fixture.workspace, self::address(address));
    let pending =
        fixture
            .state
            .action_invoke_with_origin(caller, None, None, Some(origin), &request);
    // The broker's turn takes the call, as its loop does, and dispatches it.
    let crate::collab_app_broker::ActionDirectoryBridgeRequest::InvokeEager(invoke) = fixture
        .turn
        .as_ref()
        .expect("the fixture keeps the broker's turn for this test")
        .lock()
        .unwrap()
        .recv_timeout(tilo_test_env::hang_bound())
        .expect("the call reaches the broker's turn")
    else {
        panic!("a call made as part of an invocation is dispatched at the broker's turn");
    };
    let state = &fixture.state;
    std::thread::scope(|scope| {
        scope
            .spawn(|| state.invoke_bridged(*invoke))
            .join()
            .unwrap();
    });
    tilo_test_env::within("the broker answers the read", settled(pending)).await?;
    tilo_test_env::within(
        "the read completes",
        finished(&fixture.state, caller, &request),
    )
    .await;
    Ok(())
}

/// The certificate of `device`, one of the owner's devices, as the owner's root signs it.
fn device_of_the_owner(device: &ed25519_dalek::SigningKey) -> tilo_user_identity::DeviceCert {
    let mut certificate = tilo_user_identity::DeviceCert {
        user_public_key: root().verifying_key().to_bytes(),
        device_public_key: device.verifying_key().to_bytes(),
        device_label: "Desk".into(),
        capabilities: tilo_user_identity::DeviceCapabilities::nothing(),
        issued_at_ns: 0,
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut certificate, &root()).unwrap();
    certificate
}

/// A member whose role lets them read the whole workspace, denied one file of it, finds that
/// file missing from the workspace's listing: the folder's rows leave it out, and a read of it
/// made as the owner's row offers it never reaches the folder. The folder holding it still
/// lists.
#[tokio::test]
async fn a_role_member_denied_one_file_finds_it_missing_from_the_listing() {
    let fixture = fixture_with(Recorder::default(), |workspace| {
        use tilo_action_policy::{Answer, Grant, Grantee};
        let id = workspace.id().to_string();
        workspace
            .policy
            .members
            .insert(BO.to_owned(), tilo_action_policy::Role::Viewer.into());
        workspace.policy = workspace.policy.clone().with_current_roles();
        workspace.policy.grant(Grant::new(
            "bo-not-the-plan",
            Grantee::person(BO),
            fs_protocol::file_action::node_scope(&id, "Inbox/plan.md"),
            tilo_action_types::KindSet::ALL,
            Answer::Deny,
            Grantee::person(owner_id()),
        ));
    });
    let folder = format!(
        "{APPLICATION_RESOURCE_PREFIX}{}",
        fs_protocol::tree::FILES_APP
    );
    let bo = person_in(BO, &fixture.workspace);
    let labels = |caller: &Caller| -> Vec<String> {
        listed(&fixture.state, caller, &fixture.workspace, Some(&folder))
            .into_iter()
            .map(|row| row.resource.label)
            .collect()
    };
    assert!(
        labels(&owner(&fixture.workspace)).contains(&"Inbox/plan.md".to_owned()),
        "the owner's listing holds the file"
    );
    assert_eq!(labels(&bo), ["Inbox"], "Bo's listing leaves the file out");

    let owners = listed(
        &fixture.state,
        &owner(&fixture.workspace),
        &fixture.workspace,
        Some(&folder),
    );
    let plan = owners
        .iter()
        .find(|row| row.resource.label == "Inbox/plan.md")
        .expect("the owner's row of the file");
    let request = offered(plan);
    if settled(fixture.state.action_invoke(&bo, None, None, &request))
        .await
        .is_ok()
    {
        tilo_test_env::within("Bo's read of the file ends", async {
            loop {
                let ended = fixture
                    .state
                    .action_observe(&bo, &request.invocation)
                    .is_some_and(|seen| {
                        matches!(
                            seen.update,
                            InvocationUpdate::Succeeded { .. }
                                | InvocationUpdate::Failed { .. }
                                | InvocationUpdate::Cancelled { .. }
                        )
                    });
                if ended {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await;
    }
    let reads = fixture.recorder.0.lock().unwrap();
    assert!(
        !(reads.iter()).any(|(action, _)| action == fs_protocol::tree::READ_TEXT),
        "the denied file was not read for Bo: {reads:?}"
    );
}
