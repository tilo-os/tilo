//! A row a catalogue lists is one an invocation admits: a caller that read an action from what an
//! app published calls it as it read it, even when the app published its next surface between
//! the two. A page that moves on — a window switching which place it shows — must not turn a row
//! a person or an agent just read into an unknown action.

use crate::collab_app_broker::{
    ActionDescriptor, AppBrokerState, BrokerChannels, FanoutState, PeerPublisher, PublishedSurface,
};
use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree};
use std::sync::{Arc, Mutex};
use tilo_actions::remote::{
    ActionCallError, Caller, CataloguePage, CatalogueQuery, InvocationReceipt, InvokeArgument,
    InvokeRequest, Pending,
};

const NOTES: &str = "so.tilo.notes";
const ARTICLE: &str = "notes.article";
const PEER: u64 = 9;

fn workspace() -> Workspace {
    let mut workspace = Workspace::new(WorkspaceId::from_u128(14), "Home");
    workspace.policy.set_owner("owner");
    workspace
}

/// A broker hosting `workspace` with no app installed: only the running app publishes.
fn broker(workspace: Workspace) -> Arc<AppBrokerState> {
    let mut tree = WorkspaceTree::default();
    tree.workspaces.push(workspace);
    let tree = tree.shared();
    let (state, _bridge) = AppBrokerState::new_configured(
        &Arc::new(FanoutState::new()),
        Arc::new(Mutex::new(BrokerChannels::default())),
        PeerPublisher::disabled(),
        Some(tree.authority()),
        None,
        None,
        crate::services::ProcessServices::default(),
    );
    state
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
fn invoked(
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

tilo_test_env::scenario! {
    fn a_row_a_listing_names_is_a_row_an_invocation_admits;

    phase a_row_the_app_published_again_is_still_delivered;
    {
        let workspace = workspace();
        let workspace_id = workspace.id().to_string();
        let state = broker(workspace);
        state.publish_surface_for_test(running(&workspace_id, vec![action("read_content")]));
        let _taken = state.capture_invocations_for_test(PEER);
        let owner = Caller::local_person("owner").in_workspace(&workspace_id);

        let page = listed(&state, &owner).expect("the catalogue answers");
        let row = page
            .rows
            .iter()
            .find(|row| {
                row.action
                    .as_ref()
                    .is_some_and(|action| action.address.action == "read_content")
            })
            .expect("the surface's action is listed");
        let provider = row.provider.clone();

        // While the surface stands, its row is delivered: the control for what follows.
        let delivered = invoked(&state, &owner, 31, &provider, "read_content")
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten();
        assert!(
            matches!(&delivered, Some(Ok(_))),
            "the row is delivered while its surface stands: {delivered:?}"
        );

        // The app published its next surface: the page moved on, and the action the listing a
        // moment ago named is not in it.
        state.publish_surface_for_test(running(&workspace_id, vec![action("show_outline")]));

        let answer = invoked(&state, &owner, 32, &provider, "read_content")
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten();
        assert!(
            matches!(&answer, Some(Ok(_))),
            "the row the catalogue listed is delivered, not unknown: {answer:?}"
        );
    }
}
