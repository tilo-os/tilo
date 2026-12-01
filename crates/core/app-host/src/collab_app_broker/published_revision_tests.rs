//! A row a catalogue lists is one an invocation admits: a caller that read an action from what an
//! app published calls it as it read it, even when the app published its next surface between
//! the two. A page that moves on — a window switching which place it shows — must not turn a row
//! a person or an agent just read into an unknown action: the app is asked what it offers now,
//! and its answer is the row the call is admitted from.

use crate::collab_app_broker::{
    ActionDescriptor, AppBrokerState, BrokerChannels, FanoutState, InvocationEnvelope,
    LocalActionDirectoryRegistry, PeerPublisher, PublishedSurface, RegisteredActionDirectory,
    directory_pagination, wire,
};
use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use tilo_actions::remote::{
    ActionCallError, Caller, CataloguePage, CatalogueQuery, InvocationReceipt, InvokeArgument,
    InvokeRequest, Pending, PendingPoll,
};

const NOTES: &str = "so.tilo.notes";
const ARTICLE: &str = "notes.article";
const PEER: u64 = 9;

/// What the app at [`PEER`] answers a describe with: the row it offers, or that it offers none.
#[derive(Clone, Copy)]
enum StubAnswer {
    Found,
    NotFound,
    /// The app's turn never comes: the ask waits, as one waits for a live connection.
    Silent,
}

/// The app at [`PEER`] answering for its own directory, as a live connection's answers.
struct StubPeer {
    answer: RefCell<StubAnswer>,
}

impl StubPeer {
    fn row(named: &str) -> runtime_collab::ActionDirectoryRow {
        let descriptor = action(named);
        runtime_collab::ActionDirectoryRow {
            parent_resource: String::new(),
            resource: descriptor.address.resource.clone(),
            resource_kind: descriptor.resource_kind.clone(),
            resource_label: descriptor.resource_label.clone(),
            presentation: None,
            action: Some(descriptor.address.action.clone()),
            descriptor: Some(descriptor),
            has_children: false,
            visibility: None,
        }
    }
}

impl wire::DirectorySource for StubPeer {
    fn query(
        &self,
        _query: runtime_collab::ActionDirectoryQuery,
        _max_bytes: u32,
    ) -> wire::Asked<runtime_collab::ActionDirectoryPage> {
        let page = runtime_collab::ActionDirectoryPage {
            revision: "stub".into(),
            rows: vec![Self::row("read_content")],
            next_cursor: Vec::new(),
            exhausted: true,
            stale_cursor: false,
            budget_exhausted: false,
        };
        Box::pin(std::future::ready(Ok(page)))
    }

    fn resolve(
        &self,
        _target: (&str, &str, &str),
        _local_document: bool,
        _max_bytes: u32,
    ) -> wire::Asked<runtime_collab::ActionDirectoryResolution> {
        match *self.answer.borrow() {
            StubAnswer::Found => Box::pin(std::future::ready(Ok(
                runtime_collab::ActionDirectoryResolution::Found {
                    row: Box::new(StubPeer::row("read_content")),
                    revision: Some("stub".into()),
                },
            ))),
            StubAnswer::NotFound => Box::pin(std::future::ready(Ok(
                runtime_collab::ActionDirectoryResolution::NotFound,
            ))),
            StubAnswer::Silent => Box::pin(std::future::pending()),
        }
    }
}

fn workspace() -> Workspace {
    let mut workspace = Workspace::new(WorkspaceId::from_u128(14), "Home");
    workspace.policy.set_owner("owner");
    workspace
}

/// The action `named` on a note, as a window publishes it.
fn action(named: &str) -> ActionDescriptor {
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: tilo_actions::ActionAddress::new(ARTICLE, named),
        resource_kind: ARTICLE.into(),
        resource_label: "Article".into(),
        action_label: named.into(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: tilo_actions::ExecutionLocus::ClientLocal,
        kind: tilo_actions::OperationKind::Effect,
        params: Vec::new(),
        contract: tilo_actions::ActionContract::screen(),
        view: None,
        input: crate::collab_app_broker::InputSpec::None,
    }
}

/// The app running as [`PEER`] in `workspace`, publishing `actions`.
fn running(workspace: &str, actions: Vec<ActionDescriptor>) -> PublishedSurface {
    PublishedSurface {
        peer_id: PEER,
        app_id: NOTES.into(),
        route: tilo_broker_core::CrdtRoute::record(NOTES, workspace, "notes"),
        actions,
        live: true,
    }
}

/// A broker hosting `workspace` with no app installed — only the running app publishes — the
/// directory bridge its apps' connections answer through, and the stream its invocations go to.
fn broker(
    workspace: Workspace,
    answer: StubAnswer,
) -> (
    Arc<AppBrokerState>,
    Rc<LocalActionDirectoryRegistry>,
    tokio::sync::mpsc::UnboundedReceiver<InvocationEnvelope>,
) {
    let workspace_id = workspace.id().to_string();
    let mut tree = WorkspaceTree::default();
    tree.workspaces.push(workspace);
    let tree = tree.shared();
    let (state, bridge) = AppBrokerState::new_configured(
        &Arc::new(FanoutState::new()),
        Arc::new(Mutex::new(BrokerChannels::default())),
        PeerPublisher::disabled(),
        Some(tree.authority()),
        None,
        None,
        crate::services::ProcessServices::default(),
    );
    let directories = Rc::new(LocalActionDirectoryRegistry::new(bridge));
    directories.directories.borrow_mut().insert(
        PEER,
        RegisteredActionDirectory {
            registration: Rc::new(uuid::Uuid::new_v4()),
            pagination: directory_pagination::DirectoryPagination::default(),
            publishing_person: None,
            app_id: NOTES.into(),
            route: tilo_broker_core::CrdtRoute::record(NOTES, &workspace_id, "notes"),
            directory: Rc::new(StubPeer {
                answer: RefCell::new(answer),
            }),
        },
    );
    let invocations = state.capture_invocations_for_test(PEER);
    (state, directories, invocations)
}

/// Everything the catalogue lists for `caller` in one page.
fn listed(state: &Arc<AppBrokerState>, caller: &Caller) -> Result<CataloguePage, ActionCallError> {
    state
        .action_query(
            caller,
            &CatalogueQuery {
                max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
                ..CatalogueQuery::default()
            },
        )
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the catalogue answers")
}

/// Invoke `action` of `provider`, as a caller that read it from a listing does.
fn invoke(
    state: &Arc<AppBrokerState>,
    caller: &Caller,
    invocation: u128,
    provider: &str,
    action: &str,
) -> Pending<Result<InvocationReceipt, ActionCallError>> {
    state.action_invoke(
        caller,
        None,
        None,
        &InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId(uuid::Uuid::from_u128(invocation)),
            target: tilo_actions::remote::RemoteActionTarget {
                provider: provider.to_owned(),
                address: tilo_actions::ActionAddress::new(ARTICLE, action),
            },
            argument: InvokeArgument::None,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            appearance: None,
            wait_ms: None,
            signed: None,
        },
    )
}

/// `pending`'s answer, with the broker's turn taken until it comes: what an app's directory
/// answers is read on the broker's `LocalSet`, as the daemon's loop does.
#[allow(
    clippy::future_not_send,
    reason = "the directory registry is Rc-backed and driven on the test's LocalSet, like production"
)]
async fn answered<T>(
    state: &Arc<AppBrokerState>,
    directories: &Rc<LocalActionDirectoryRegistry>,
    mut pending: Pending<T>,
) -> Option<T> {
    tilo_test_env::within("the broker answers", async {
        loop {
            match pending.poll_ready() {
                PendingPoll::Ready(value) => return Some(value),
                PendingPoll::Abandoned => return None,
                PendingPoll::Waiting => {
                    state.take_turn(directories);
                    tokio::task::yield_now().await;
                }
            }
        }
    })
    .await
}

/// The `provider` of the row `action` on a listing, as a caller that read it would name it.
fn provider_of(state: &Arc<AppBrokerState>, caller: &Caller, action: &str) -> String {
    listed(state, caller)
        .expect("the catalogue answers")
        .rows
        .into_iter()
        .find(|row| {
            row.action
                .as_ref()
                .is_some_and(|listed| listed.address.action == action)
        })
        .expect("the surface's action is listed")
        .provider
}

#[tokio::test(flavor = "current_thread")]
#[allow(
    clippy::future_not_send,
    reason = "the directories are Rc-backed and driven on the test's LocalSet, like production"
)]
#[allow(
    clippy::too_many_lines,
    reason = "one test walks the race's outcomes: delivered, refused, and ended with its app"
)]
async fn a_row_a_listing_names_is_a_row_an_invocation_admits() {
    tokio::task::LocalSet::new()
        .run_until(async {
            // A row the app still offers is delivered after two republishes.
            {
                let workspace_id = workspace().id().to_string();
                let (state, directories, mut invocations) = broker(workspace(), StubAnswer::Found);
                state
                    .publish_surface_for_test(running(&workspace_id, vec![action("read_content")]));
                let owner = Caller::local_person("owner").in_workspace(&workspace_id);
                let provider = provider_of(&state, &owner, "read_content");

                // The app published its next surfaces: the page moved on twice, and the action
                // the listing a moment ago named is not in either.
                state
                    .publish_surface_for_test(running(&workspace_id, vec![action("show_outline")]));
                state
                    .publish_surface_for_test(running(&workspace_id, vec![action("search_notes")]));

                // The app itself says it still offers the row: what it answers is delivered, and
                // the call reaches it.
                let answer = answered(
                    &state,
                    &directories,
                    invoke(&state, &owner, 32, &provider, "read_content"),
                )
                .await;
                assert!(
                    matches!(&answer, Some(Ok(_))),
                    "the row the catalogue listed is delivered, not unknown: {answer:?}"
                );
                let delivered = tilo_test_env::within("the app is handed it", async {
                    loop {
                        if let Ok(delivered) = invocations.try_recv() {
                            return delivered;
                        }
                        tokio::task::yield_now().await;
                    }
                })
                .await;
                assert_eq!(delivered.action, "read_content");
            }

            // A row the app no longer offers is the unknown action it was.
            {
                let workspace_id = workspace().id().to_string();
                let (state, directories, _invocations) = broker(workspace(), StubAnswer::NotFound);
                state
                    .publish_surface_for_test(running(&workspace_id, vec![action("read_content")]));
                let owner = Caller::local_person("owner").in_workspace(&workspace_id);
                let provider = provider_of(&state, &owner, "read_content");
                state
                    .publish_surface_for_test(running(&workspace_id, vec![action("show_outline")]));

                let answer = answered(
                    &state,
                    &directories,
                    invoke(&state, &owner, 33, &provider, "read_content"),
                )
                .await;
                assert!(
                    matches!(&answer, Some(Err(ActionCallError::UnknownAction))),
                    "a row the app no longer offers is unknown, in today's words: {answer:?}"
                );
            }

            // An app that goes while it is asked ends the call rather than holding it.
            {
                let workspace_id = workspace().id().to_string();
                let (state, directories, _invocations) = broker(workspace(), StubAnswer::Silent);
                state
                    .publish_surface_for_test(running(&workspace_id, vec![action("read_content")]));
                let owner = Caller::local_person("owner").in_workspace(&workspace_id);
                let provider = provider_of(&state, &owner, "read_content");
                state
                    .publish_surface_for_test(running(&workspace_id, vec![action("show_outline")]));

                let mut asked = invoke(&state, &owner, 34, &provider, "read_content");
                // The ask is registered with the broker, and the app's turn never comes.
                state.take_turn(&directories);
                tokio::task::yield_now().await;
                assert!(
                    matches!(asked.poll_ready(), PendingPoll::Waiting),
                    "the call waits for the app, as one waits on a live connection"
                );
                // The connection goes: the call ends as unknown rather than waiting for an app
                // that is no longer there.
                state.end_invocations(PEER);
                directories.remove(PEER);
                let answer =
                    tilo_test_env::within("a connection's end answers its waiters", async {
                        loop {
                            match asked.poll_ready() {
                                PendingPoll::Ready(value) => return value,
                                PendingPoll::Abandoned => panic!("the call was abandoned"),
                                PendingPoll::Waiting => tokio::task::yield_now().await,
                            }
                        }
                    })
                    .await;
                assert!(
                    matches!(answer, Err(ActionCallError::UnknownAction)),
                    "a call the app can no longer be asked is unknown: {answer:?}"
                );
            }
        })
        .await;
}
