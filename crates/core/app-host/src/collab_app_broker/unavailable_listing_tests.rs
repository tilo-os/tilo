//! A window's listing of what cannot run now: the rows an app published as unable to run, and no
//! other row.
use super::*;
use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree};
use tilo_actions::remote::{Caller, CatalogueQuery, PendingPoll};

/// The action `action` on `test:block-a`, unable to run when `unable` names why.
fn action(action: &str, unable: Option<&str>) -> ActionDescriptor {
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: tilo_actions::ActionAddress::new("test:block-a", action),
        resource_kind: "test.block".into(),
        resource_label: "Block".into(),
        action_label: action.into(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: tilo_actions::ExecutionLocus::ClientLocal,
        kind: tilo_actions::OperationKind::Effect,
        params: Vec::new(),
        contract: tilo_actions::ActionContract {
            availability: unable.map_or(tilo_actions::Availability::Available, |reason| {
                tilo_actions::Availability::Unavailable {
                    code: "locked".into(),
                    reason: reason.into(),
                }
            }),
            ..Default::default()
        },
        input: InputSpec::None,
        view: None,
    }
}

/// The actions `caller` is listed under `query`, by id.
fn listed(state: &Arc<AppBrokerState>, caller: &Caller, query: &CatalogueQuery) -> Vec<String> {
    let PendingPoll::Ready(Ok(page)) = state.action_query(caller, query).poll_ready() else {
        panic!("the listing was not answered at once");
    };
    let mut ids: Vec<String> = page
        .rows
        .into_iter()
        .filter(|row| row.app_id == "so.tilo.test")
        .filter_map(|row| row.action.map(|action| action.address.action))
        .collect();
    ids.sort();
    ids
}

#[test]
fn a_listing_of_what_cannot_run_now_lists_only_that() {
    let owner = "a1".repeat(32);
    let mut workspace = Workspace::new(WorkspaceId::from_u128(61), "Locked blocks");
    workspace.policy.set_owner(&owner);
    let workspace_id = workspace.id().to_string();
    let mut tree = WorkspaceTree::default();
    tree.desktop.workspaces.push(workspace);
    let membership = tree.shared();
    let broker =
        AppBrokerState::test_broker_with_authority(membership.authority(), membership.services());
    let state = Arc::clone(broker.state());
    state.replace_published_surfaces_for_test(vec![PublishedSurface {
        peer_id: 7,
        app_id: "so.tilo.test".into(),
        route: CrdtRoute {
            app_id: "so.tilo.test".into(),
            cluster_id: workspace_id.clone(),
            document_id: "record-a".into(),
        },
        actions: vec![
            action("rename", None),
            action("archive", Some("the block is locked")),
        ],
        live: true,
    }]);
    // A surface takes invocations while its app's stream is open: only then is it listed.
    let _stream = state.capture_invocations_for_test(7);
    let person = Caller::local_person(owner).in_workspace(workspace_id);

    assert_eq!(
        listed(&state, &person, &CatalogueQuery::default()),
        ["archive", "rename"],
        "a listing of everything lists both"
    );
    let unable = CatalogueQuery {
        unavailable_only: true,
        ..CatalogueQuery::default()
    };
    assert_eq!(listed(&state, &person, &unable), ["archive"]);
}
