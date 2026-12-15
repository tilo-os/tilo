#![expect(
    clippy::future_not_send,
    reason = "real wire connections and the broker registry run on the test LocalSet"
)]
use super::*;
use ed25519_dalek::SigningKey;
use tilo_actions::{ActionContract, OperationKind};

use tilo_peer_state::fixture::member_cert;
struct Person {
    root: SigningKey,
    certificate: tilo_user_identity::DeviceCert,
}
impl Person {
    fn new(root_seed: u8, device_seed: u8) -> Self {
        let root = SigningKey::from_bytes(&[root_seed; 32]);
        let device = SigningKey::from_bytes(&[device_seed; 32]);
        let certificate = member_cert(&root, &device, "Directory regression device");
        Self { root, certificate }
    }
    fn id(&self) -> String {
        person_id_for_root(self.root.verifying_key().to_bytes())
    }
}

type Directory<'a> = (
    &'a Arc<AppBrokerState>,
    &'a Rc<LocalActionDirectoryRegistry>,
);

struct Connection {
    channel: runtime_collab::RecordHandle,
    cluster: String,
    actor: BrokerActor,
}
impl Connection {
    async fn join(
        state: &Arc<AppBrokerState>,
        directories: &Rc<LocalActionDirectoryRegistry>,
        route: &CrdtRoute,
        person: &Person,
    ) -> Self {
        let (client, _server, _client) = tests::certified_rpc(
            state,
            directories,
            state.next_peer_id(),
            person.certificate.clone(),
            None,
        );
        let channel = tests::opened(&client, &route.channel_key()).await.unwrap();
        Self {
            channel,
            cluster: route.cluster_id.clone(),
            actor: BrokerActor::person(person.id()),
        }
    }
    async fn publish(&self, rows: Vec<runtime_collab::ActionDirectoryRow>) {
        self.channel
            .publish_action_directory(wire_answerer(Rc::new(CachedDirectory(rows))))
            .await
            .unwrap();
    }
    async fn query(
        &self,
        directory: Directory<'_>,
        peer: u64,
        needle: &str,
    ) -> runtime_collab::ActionDirectoryPage {
        self.query_page(directory, peer, needle, "", &[])
            .await
            .unwrap()
    }
    /// One page of `peer`'s directory as this connection's person sees it
    /// through the broker's directory bridge.
    async fn query_page(
        &self,
        (state, directories): Directory<'_>,
        peer: u64,
        needle: &str,
        revision: &str,
        cursor: &[u8],
    ) -> Result<runtime_collab::ActionDirectoryPage, String> {
        state
            .query_action_directory_for_actor(
                directories,
                &self.actor,
                &self.cluster,
                &runtime_collab::ActionDirectoryQuery {
                    peer_id: peer,
                    revision: revision.into(),
                    cursor: cursor.to_vec(),
                    needle: needle.into(),
                    parent_resource: String::new(),
                    max_results: 32,
                    max_bytes: AppBrokerState::DIRECTORY_MAX_BYTES,
                    max_work: 128,
                    max_depth: 4,
                    resource_name: String::new(),
                },
            )
            .await
    }
}

struct CachedDirectory(Vec<runtime_collab::ActionDirectoryRow>);
impl wire::DirectorySource for CachedDirectory {
    fn query(
        &self,
        query: runtime_collab::ActionDirectoryQuery,
        _max_bytes: u32,
    ) -> wire::Asked<runtime_collab::ActionDirectoryPage> {
        // This models a publisher's owner-scoped cached SDK snapshot. It
        // deliberately does not know which person the broker is serving.
        let needle = query.needle.as_str();
        let paged = needle == "paged";
        let tail = !query.cursor.is_empty();
        let rows = self
            .0
            .iter()
            .enumerate()
            .filter(|(index, row)| {
                if paged {
                    if tail { *index >= 4 } else { *index < 4 }
                } else {
                    row.resource_label.contains(needle)
                }
            })
            .map(|(_, row)| row.clone())
            .collect();
        Box::pin(std::future::ready(Ok(
            runtime_collab::ActionDirectoryPage {
                revision: "cached-r1".into(),
                rows,
                next_cursor: if paged && !tail {
                    b"Secret account label:offset:4".to_vec()
                } else {
                    Vec::new()
                },
                exhausted: !paged || tail,
                stale_cursor: false,
                budget_exhausted: false,
            },
        )))
    }
    fn resolve(
        &self,
        _target: (&str, &str, &str),
        _max_bytes: u32,
    ) -> wire::Asked<runtime_collab::ActionDirectoryResolution> {
        Box::pin(std::future::ready(Ok(
            runtime_collab::ActionDirectoryResolution::NotFound,
        )))
    }
}

fn rows() -> Vec<runtime_collab::ActionDirectoryRow> {
    let mut rows = Vec::new();
    for (id, label, kind, presence) in [
        (
            "account:secret",
            "Secret account label",
            OperationKind::View,
            false,
        ),
        (
            "document:public",
            "Public document",
            OperationKind::Document,
            false,
        ),
        (
            "navigation:public",
            "Public navigation",
            OperationKind::View,
            true,
        ),
    ] {
        let mut contract = ActionContract::view();
        if presence {
            contract.tags.push(tilo_actions::PRESENCE_VIEW_TAG.into());
        }
        let descriptor = runtime_collab::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new(id, "read"),
            resource_kind: "test.record".into(),
            resource_label: label.into(),
            action_label: format!("Read {label}"),
            keywords: Vec::new(),
            icon: None,
            description: Some(label.into()),
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            kind,
            params: Vec::new(),
            contract: contract.clone(),
            input: runtime_collab::InputSpec::None,
            view: None,
        };
        let row = runtime_collab::ActionDirectoryRow {
            parent_resource: String::new(),
            resource: id.into(),
            resource_kind: "test.record".into(),
            resource_label: label.into(),
            presentation: Some(tilo_actions::ResourcePresentation {
                detail: Some(label.into()),
                badge: None,
                preview: None,
            }),
            action: Some("read".into()),
            descriptor: Some(descriptor),
            has_children: false,
            visibility: Some(runtime_collab::RowVisibility {
                action: "read".into(),
                contract,
                governing_kind: Some(kind),
            }),
        };
        rows.push(row.clone());
        rows.push(runtime_collab::ActionDirectoryRow {
            action: None,
            descriptor: None,
            has_children: true,
            ..row
        });
    }
    rows
}

const RECORD_APP: &str = "so.tilo.directory-test";

/// The owner and two of their agents all see the same publisher. Only one
/// agent loses access while the publisher keeps the same records and revision.
fn catalogue_tree() -> (crate::test_support::WorkspaceTreeHandle, String) {
    use crate::test_support::{
        Grantee, Grants as _, KindSet, TreePath, Workspace, WorkspaceId, WorkspaceTree,
    };
    let mut workspace = Workspace::new(WorkspaceId::from_u128(83), "Catalogue");
    workspace.policy.set_owner("owner");
    workspace.allow(
        Grantee::agent("reader", "owner"),
        &TreePath::root().app(RECORD_APP),
        KindSet::READ,
    );
    let id = workspace.id().to_string();
    let mut tree = WorkspaceTree::default();
    tree.workspaces.push(workspace);
    (tree.shared(), id)
}

fn revoke_records(tree: &crate::test_support::WorkspaceTreeHandle) {
    use tilo_action_policy::agent_answers::{self, AnswerScope};
    // The three answers the owner sets in Settings can be narrowed per record.
    // A workspace governance denial instead holds above every such answer.
    {
        let mut held = tree.write();
        let policy = &mut held.workspaces[0].policy;
        for kind in tilo_action_types::ActionKind::ALL {
            policy.grant(agent_answers::grant(
                &policy.workspace,
                ("scribe", "owner"),
                (&AnswerScope::app(RECORD_APP), kind),
                tilo_action_policy::Answer::Deny,
                tilo_action_policy::Grantee::person("owner"),
            ));
        }
        drop(held);
    }
    tilo_identity::policy_change::announce();
}

#[test]
fn record_disclosure_checks_live_directory_rows_and_containers_individually() {
    use crate::test_support::{Grantee, Grants as _, KindSet, TreePath};
    use tilo_action_policy::agent_answers::{self, AnswerScope};
    use tilo_actions::remote::Caller;
    let (tree, workspace) = catalogue_tree();
    let state = AppBrokerState::test_state_only(
        Some(tree.authority()),
        crate::services::ProcessServices::default(),
    );
    let owner = Caller::local_person("owner").in_workspace(&workspace);
    let listed = |caller: &Caller| {
        let page = runtime_collab::ActionDirectoryPage {
            rows: rows(),
            revision: "unchanged".into(),
            next_cursor: Vec::new(),
            exhausted: true,
            stale_cursor: false,
            budget_exhausted: false,
        };
        filter_directory_page(
            &state,
            &workspace,
            &state.caller_actor(caller),
            RECORD_APP,
            Some("owner"),
            page,
            32,
        )
        .unwrap()
        .rows
    };
    let scribe = owner.clone().delegated_to("scribe");
    let reader = owner.clone().delegated_to("reader");
    assert_eq!(listed(&scribe).len(), 4);
    revoke_records(&tree);
    assert!(listed(&scribe).is_empty(), "no labels on refused rows");
    assert_eq!(listed(&reader).len(), 4);
    assert_eq!(listed(&owner).len(), 6);
    let read = AnswerScope::resource(RECORD_APP, "test.record", "document:public", "read");
    tree.write().workspaces[0]
        .policy
        .grant(agent_answers::grant(
            &workspace,
            ("scribe", "owner"),
            (&read, tilo_action_types::ActionKind::Read),
            tilo_action_policy::Answer::Allow,
            Grantee::person("owner"),
        ));
    let visible = listed(&scribe);
    assert_eq!(visible.len(), 2, "the read and its container");
    assert!(visible.iter().all(|row| row.resource == "document:public"));
    tree.write().workspaces[0].deny(
        Grantee::agent("scribe", "owner"),
        &TreePath::root().app(RECORD_APP),
        KindSet::READ,
    );
    assert!(
        listed(&scribe).is_empty(),
        "the workspace can still withhold the record"
    );
}

#[test]
fn record_disclosure_blocks_eager_named_and_registered_rows_after_revocation() {
    use tilo_actions::remote::{Caller, CataloguePage, CatalogueQuery, CatalogueRow, TestProvider};
    use tilo_workspace_service::workspaces::providers::{Providers, Reach};
    let (tree, workspace) = catalogue_tree();
    let actions: Vec<_> = rows()
        .into_iter()
        .skip(2)
        .filter_map(|row| row.descriptor)
        .collect();
    let providers = Providers::default();
    let service = actions.clone();
    providers.provide(
        "records",
        RECORD_APP,
        Reach::Devices,
        Arc::new(TestProvider::new().with_catalogue(move |_, query| {
            let rows = service
                .iter()
                .cloned()
                .map(|action| CatalogueRow::for_action("records", RECORD_APP, action))
                .collect();
            Ok(CataloguePage::from_rows("fixed".into(), rows, &query))
        })),
    );
    let state = AppBrokerState::test_state_only(
        Some(tree.authority()),
        crate::services::ProcessServices {
            providers: Some(providers),
            ..Default::default()
        },
    );
    state.replace_published_surfaces_for_test(vec![PublishedSurface {
        peer_id: 73,
        app_id: RECORD_APP.into(),
        route: CrdtRoute::record(RECORD_APP, &workspace, "document"),
        actions,
        live: true,
    }]);
    let _invocations = state.capture_invocations_for_test(73);
    let owner = Caller::local_person("owner").in_workspace(&workspace);
    let scribe = owner.clone().delegated_to("scribe");
    let reader = owner.clone().delegated_to("reader");
    let list = |caller: &Caller, query: &CatalogueQuery| {
        state
            .action_query(caller, query)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the catalogue answered")
            .unwrap()
    };
    let first = CatalogueQuery {
        provider: Some("73".into()),
        max_results: 1,
        ..CatalogueQuery::default()
    };
    let page = list(&scribe, &first);
    assert_eq!(page.rows.len(), 1);
    assert!(!page.next_cursor.is_empty());
    let next = CatalogueQuery {
        cursor: page.next_cursor,
        revision: Some(page.revision),
        ..first.clone()
    };
    let named = CatalogueQuery {
        action: Some("read".into()),
        ..first.clone()
    };
    let compact = CatalogueQuery {
        provider: Some("records".into()),
        by_resource: true,
        max_results: 10,
        ..CatalogueQuery::default()
    };
    assert_eq!(list(&scribe, &named).rows.len(), 2);
    assert_eq!(list(&scribe, &compact).rows.len(), 2);
    revoke_records(&tree);
    assert!(
        list(&scribe, &next).rows.is_empty(),
        "the old cursor grants no access"
    );
    for query in [&first, &named, &compact] {
        assert!(list(&scribe, query).rows.is_empty());
        assert!(!list(&reader, query).rows.is_empty());
        assert!(!list(&owner, query).rows.is_empty());
    }
}

fn assert_disclosure(rows: &[runtime_collab::ActionDirectoryRow], private: bool, needle: &str) {
    assert_eq!(
        rows.iter()
            .filter(|row| row.resource == "account:secret")
            .count(),
        if private { 2 } else { 0 }
    );
    if needle.is_empty() {
        assert_eq!(
            rows.iter()
                .filter(|row| row.resource == "document:public")
                .count(),
            2
        );
        assert_eq!(
            rows.iter()
                .filter(|row| row.resource == "navigation:public")
                .count(),
            2
        );
    }
    for row in rows {
        assert!(row.visibility.as_ref().unwrap().governing_kind.is_some());
    }
    if !private {
        assert!(!format!("{rows:?}").contains("Secret"));
    }
}

async fn bridge_query(
    state: &Arc<AppBrokerState>,
    directories: &Rc<LocalActionDirectoryRegistry>,
    route: &CrdtRoute,
    person: &Person,
    peer: u64,
    needle: &str,
) -> tilo_actions::remote::CataloguePage {
    use tilo_actions::remote::{Caller, CatalogueQuery, PendingPoll};
    let caller = Caller::local_person(person.id())
        .in_workspace(&route.cluster_id)
        .in_new_execution();
    let mut pending = state.action_query(
        &caller,
        &CatalogueQuery {
            provider: Some(peer.to_string()),
            needle: needle.into(),
            max_results: 32,
            ..CatalogueQuery::default()
        },
    );
    tilo_test_env::within("the directory disclosure", async {
        loop {
            state.take_turn(directories);
            match pending.poll_ready() {
                PendingPoll::Ready(page) => break page.unwrap(),
                PendingPoll::Abandoned => panic!("bridge query abandoned"),
                PendingPoll::Waiting => tokio::task::yield_now().await,
            }
        }
    })
    .await
}

struct Fixture {
    owner: Person,
    editor: Person,
    viewer: Person,
    other_device: Person,
    state: Arc<AppBrokerState>,
    directories: Rc<LocalActionDirectoryRegistry>,
    route: CrdtRoute,
    publisher: Connection,
    peer: u64,
    _fanout: Arc<FanoutState>,
}
impl Fixture {
    async fn new() -> Self {
        let owner = Person::new(101, 102);
        let editor = Person::new(103, 104);
        let viewer = Person::new(105, 106);
        let other_device = Person::new(101, 107);
        let mut workspace = crate::test_support::Workspace::new(
            crate::test_support::WorkspaceId::from_u128(71),
            "Directory disclosure workspace",
        );
        workspace.policy.set_owner(owner.id());
        workspace.policy.add_member(editor.id(), CapRole::Editor);
        workspace.policy.add_member(viewer.id(), CapRole::Viewer);
        let route = CrdtRoute::record(
            "so.tilo.directory-test",
            workspace.id().to_string(),
            "record",
        );
        let mut tree = crate::test_support::WorkspaceTree::default();
        tree.workspaces.push(workspace);
        tree.set_active(crate::test_support::WorkspaceId::from_u128(71));
        let fanout = Arc::new(FanoutState::new());
        let devices = [&owner, &editor, &viewer, &other_device]
            .map(|p| p.certificate.device_public_key)
            .to_vec();
        let (state, rx) = AppBrokerState::new(
            &fanout,
            PeerPublisher::disabled(),
            Some(tree.shared()),
            Some(Arc::new(devices)),
        );
        let directories = Rc::new(LocalActionDirectoryRegistry::new(rx));
        let publisher = Connection::join(&state, &directories, &route, &owner).await;
        publisher.publish(rows()).await;
        let peer = *directories.directories.borrow().keys().next().unwrap();
        assert_eq!(
            directories
                .registered(peer, &route.cluster_id)
                .unwrap()
                .publishing_person,
            Some(owner.id())
        );
        Self {
            owner,
            editor,
            viewer,
            other_device,
            state,
            directories,
            route,
            publisher,
            peer,
            _fanout: fanout,
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn cached_private_metadata_is_filtered_on_wire_and_bridge_for_authenticated_people() {
    tokio::task::LocalSet::new()
        .run_until(Box::pin(async {
            let Fixture {
                owner,
                editor,
                viewer,
                other_device,
                state,
                directories,
                route,
                publisher,
                peer,
                _fanout,
            } = Fixture::new().await;
            for (person, private) in [
                (&owner, true),
                (&editor, false),
                (&viewer, false),
                (&other_device, true),
            ] {
                // Every foreign person claims the owner's presence name. The
                // certified root, not this wire label, must decide disclosure.
                let client = Connection::join(&state, &directories, &route, person).await;
                for needle in ["", "Secret"] {
                    let page = client.query((&state, &directories), peer, needle).await;
                    assert_disclosure(&page.rows, private, needle);
                    let page =
                        bridge_query(&state, &directories, &route, person, peer, needle).await;
                    assert_eq!(
                        page.rows.len(),
                        if private {
                            if needle.is_empty() { 6 } else { 2 }
                        } else if needle.is_empty() {
                            4
                        } else {
                            0
                        }
                    );
                    if !private {
                        assert!(!serde_json::to_string(&page).unwrap().contains("Secret"));
                    }
                }
            }
            // Even the workspace's Owner cannot inspect another person's private view.
            let foreign_publisher = Connection::join(&state, &directories, &route, &editor).await;
            foreign_publisher.publish(rows()).await;
            let foreign_peer = *directories
                .directories
                .borrow()
                .iter()
                .find(|(_, entry)| entry.publishing_person == Some(editor.id()))
                .unwrap()
                .0;
            assert_disclosure(
                &publisher
                    .query((&state, &directories), foreign_peer, "")
                    .await
                    .rows,
                false,
                "",
            );
            // Legacy registrations do not acquire the workspace owner's identity.
            directories
                .directories
                .borrow_mut()
                .get_mut(&peer)
                .unwrap()
                .publishing_person = None;
            assert_disclosure(
                &publisher.query((&state, &directories), peer, "").await.rows,
                false,
                "",
            );
        }))
        .await;
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct DocumentReadAction;
impl tilo_actions::Action for DocumentReadAction {
    fn apply(&self, _: &mut automerge::AutoCommit) -> Result<(), tilo_actions::ActionError> {
        Ok(())
    }
}
struct PublicDocument;
#[cfg(test)]
impl tilo_resource::Resource for PublicDocument {
    const KIND: &'static str = "test.public-document";
    const LABEL: &'static str = "Public document";
    const READABLE: bool = true;
    type State = ();
    type Action = DocumentReadAction;
    fn read(_: &tilo_resource::Doc) -> Result<(), tilo_resource::ModelError> {
        Ok(())
    }
    fn children((): &()) -> Vec<tilo_actions::ResourceSpec> {
        vec![
            tilo_actions::ResourceSpec::new("public-child", "text", "Public child"),
            tilo_actions::ResourceSpec::new("private-child", "account", "Secret account")
                .with_action(
                    tilo_actions::ActionSpec::operation(
                        "render",
                        "Private view",
                        OperationKind::View,
                        "test.private-view",
                        &DocumentReadAction,
                    )
                    .unwrap(),
                ),
        ]
    }
    fn document_child((): &(), id: &str) -> bool {
        id == "public-child"
    }
    fn read_content(
        (): &(),
        _: &tilo_resource::Doc,
        item: Option<&str>,
    ) -> Result<serde_json::Value, String> {
        if item.is_some_and(|id| id != "public-child") {
            return Err("not part of the document".into());
        }
        Ok(serde_json::json!({"text": "Public content"}))
    }
}
#[tokio::test(flavor = "current_thread")]
async fn document_projection_keeps_private_child_metadata_off_signed_wire_and_bridge() {
    tokio::task::LocalSet::new()
        .run_until(Box::pin(async {
            let fixture = Fixture::new().await;
            // The resource's own declaration publishes its governing actions, not a hand-written
            // assertion about what a readable parent ought to publish.
            let mut root = tilo_resource::publish::<PublicDocument>(
                "test.public-document",
                "Public document",
                &(),
            );
            // The record and its document children publish the read of what they hold, as a
            // record in a window does; the private child publishes only its own view.
            root.actions.push(tilo_resource::read::spec(None));
            for child in &mut root.children {
                if <PublicDocument as tilo_resource::Resource>::document_child(
                    &(),
                    child.id.as_str(),
                ) {
                    child
                        .actions
                        .push(tilo_resource::read::spec(Some(child.id.as_str())));
                }
            }
            let descriptors = tilo_actions::api::survey(&[root]);
            let mut published = Vec::new();
            for id in ["test.public-document", "public-child", "private-child"] {
                let descriptor = descriptors
                    .iter()
                    .find(|d| d.address.resource == id && d.contract.reads_document())
                    .or_else(|| {
                        descriptors
                            .iter()
                            .find(|d| d.address.resource == id && d.address.action == "render")
                    })
                    .expect("the record's governing action");
                let descriptor = descriptor.clone();
                let visibility = runtime_collab::RowVisibility {
                    action: descriptor.address.action.clone(),
                    contract: descriptor.contract.clone(),
                    governing_kind: Some(descriptor.kind),
                };
                let row = runtime_collab::ActionDirectoryRow {
                    parent_resource: if id == "test.public-document" {
                        String::new()
                    } else {
                        "test.public-document".into()
                    },
                    resource: descriptor.address.resource.clone(),
                    resource_kind: descriptor.resource_kind.clone(),
                    resource_label: descriptor.resource_label.clone(),
                    presentation: None,
                    action: Some(descriptor.address.action.clone()),
                    descriptor: Some(descriptor),
                    has_children: false,
                    visibility: Some(visibility),
                };
                published.push(runtime_collab::ActionDirectoryRow {
                    action: None,
                    descriptor: None,
                    ..row.clone()
                });
                published.push(row);
            }
            fixture.publisher.publish(published).await;
            let reader = Connection::join(
                &fixture.state,
                &fixture.directories,
                &fixture.route,
                &fixture.viewer,
            )
            .await;
            let wire = reader
                .query((&fixture.state, &fixture.directories), fixture.peer, "")
                .await;
            assert_eq!(
                wire.rows.len(),
                4,
                "public root and child, with their read actions"
            );
            assert!(wire.rows.iter().any(|r| r.resource == "public-child"));
            assert!(!format!("{:?}", wire.rows).contains("Secret"));
            assert!(!wire.rows.iter().any(|r| r.resource == "private-child"));
            let bridge = bridge_query(
                &fixture.state,
                &fixture.directories,
                &fixture.route,
                &fixture.viewer,
                fixture.peer,
                "",
            )
            .await;
            assert_eq!(bridge.rows.len(), 4);
            assert!(!serde_json::to_string(&bridge).unwrap().contains("Secret"));
            drop(fixture);
        }))
        .await;
}

fn document_read_rows() -> Vec<runtime_collab::ActionDirectoryRow> {
    let mut published = rows();
    // Like a record in a window's `read`: a View that reads the
    // document, not the publishing person's private UI state.
    let mut document_reads = published[2..4].to_vec();
    for row in &mut document_reads {
        row.resource = "document:readable".into();
        let visibility = row.visibility.as_mut().unwrap();
        visibility.governing_kind = Some(OperationKind::View);
        visibility
            .contract
            .tags
            .push(tilo_actions::DOCUMENT_READ_TAG.into());
        if let Some(descriptor) = &mut row.descriptor {
            descriptor.address.resource = row.resource.clone();
            descriptor.kind = OperationKind::View;
            descriptor.contract = visibility.contract.clone();
        }
    }
    // A legacy resource-only row must not turn public merely by
    // claiming the document-read tag without a known governing kind.
    let mut unknown = document_reads[1].clone();
    unknown.resource = "document:unknown-kind".into();
    unknown.resource_label = "Secret unknown-kind document".into();
    unknown.visibility.as_mut().unwrap().governing_kind = None;
    published.push(unknown.clone());
    unknown.parent_resource = unknown.resource.clone();
    unknown.resource = "document:unknown-kind/child".into();
    unknown.resource_label = "Secret unknown-kind child".into();
    unknown.has_children = false;
    published.push(unknown);
    // Private view metadata stays private at both the root and child
    // levels, even beside a public document-read view.
    let mut private_child = published[1].clone();
    private_child.parent_resource = "account:secret".into();
    private_child.resource = "account:secret/child".into();
    private_child.resource_label = "Secret private child".into();
    private_child.has_children = false;
    published.push(private_child);
    published.extend(document_reads);
    published
}

#[tokio::test(flavor = "current_thread")]
async fn document_read_views_are_disclosed_without_exposing_the_publishers_private_view() {
    tokio::task::LocalSet::new()
        .run_until(Box::pin(async {
            let fixture = Fixture::new().await;
            let published = document_read_rows();
            let expected_resources = [
                "document:public",
                "document:public",
                "navigation:public",
                "navigation:public",
                "document:readable",
                "document:readable",
            ];
            fixture.publisher.publish(published).await;
            let reader = Connection::join(
                &fixture.state,
                &fixture.directories,
                &fixture.route,
                &fixture.viewer,
            )
            .await;
            for authenticated_publisher in [true, false] {
                if !authenticated_publisher {
                    // No publisher certificate must not turn the workspace owner
                    // or a caller-supplied presence label into its identity.
                    fixture
                        .directories
                        .directories
                        .borrow_mut()
                        .get_mut(&fixture.peer)
                        .unwrap()
                        .publishing_person = None;
                }
                let page = reader
                    .query((&fixture.state, &fixture.directories), fixture.peer, "")
                    .await;
                assert_eq!(
                    page.rows
                        .iter()
                        .map(|row| row.resource.as_str())
                        .collect::<Vec<_>>(),
                    expected_resources,
                    "wire must omit unknown-kind document rows and private root/child metadata"
                );
                assert!(!format!("{:?}", page.rows).contains("Secret"));
                assert_disclosure(&page.rows, false, "");
                assert_eq!(
                    page.rows
                        .iter()
                        .filter(|row| row.resource == "document:readable")
                        .count(),
                    2
                );
                let page = bridge_query(
                    &fixture.state,
                    &fixture.directories,
                    &fixture.route,
                    &fixture.viewer,
                    fixture.peer,
                    "",
                )
                .await;
                assert_eq!(
                    page.rows
                        .iter()
                        .map(|row| row.resource.id.as_str())
                        .collect::<Vec<_>>(),
                    expected_resources,
                    "bridge must omit unknown-kind document rows and private root/child metadata"
                );
                assert!(!serde_json::to_string(&page).unwrap().contains("Secret"));
            }
            drop(fixture);
        }))
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn private_directory_continuations_hide_source_metadata_and_bind_the_querying_person() {
    tokio::task::LocalSet::new()
        .run_until(Box::pin(async {
            let fixture = Fixture::new().await;
            let editor = Connection::join(
                &fixture.state,
                &fixture.directories,
                &fixture.route,
                &fixture.editor,
            )
            .await;
            let page = editor
                .query(
                    (&fixture.state, &fixture.directories),
                    fixture.peer,
                    "paged",
                )
                .await;
            assert_eq!(
                page.rows.len(),
                2,
                "denied rows do not contribute to the returned count"
            );
            assert!(
                page.rows
                    .iter()
                    .all(|row| row.resource == "document:public")
            );
            assert_eq!(
                page.next_cursor.len(),
                b"continuation-v1:".len().saturating_add(16),
                "a fixed-size broker token, not an offset or id"
            );
            assert!(!page.next_cursor.windows(6).any(|word| word == b"Secret"));
            let tail = editor
                .query_page(
                    (&fixture.state, &fixture.directories),
                    fixture.peer,
                    "paged",
                    &page.revision,
                    &page.next_cursor,
                )
                .await
                .unwrap();
            assert_eq!(tail.rows.len(), 2);
            assert!(
                tail.rows
                    .iter()
                    .all(|row| row.resource == "navigation:public")
            );
            assert!(tail.exhausted && tail.next_cursor.is_empty());
            assert!(
                fixture
                    .publisher
                    .query_page(
                        (&fixture.state, &fixture.directories),
                        fixture.peer,
                        "paged",
                        &page.revision,
                        &page.next_cursor
                    )
                    .await
                    .is_err()
            );
            assert!(
                editor
                    .query_page(
                        (&fixture.state, &fixture.directories),
                        fixture.peer,
                        "Secret",
                        &page.revision,
                        &page.next_cursor
                    )
                    .await
                    .is_err()
            );
            assert!(
                editor
                    .query_page(
                        (&fixture.state, &fixture.directories),
                        fixture.peer,
                        "paged",
                        &page.revision,
                        b"Secret account label:offset:4"
                    )
                    .await
                    .is_err()
            );
            drop(editor);
            drop(fixture);
        }))
        .await;
}

/// A resource row the publisher's directory discloses through a read of the
/// record (History's `review-restore`, on a record with no document read, as
/// Terminal's session) is shown to an agent, under its policy; one disclosed
/// through a window's own view is the publisher's alone.
#[test]
fn a_read_of_the_record_discloses_it_to_agents_and_a_private_view_does_not() {
    let row = |tags: &[&str]| {
        let mut contract = ActionContract::view();
        contract.tags = tags.iter().map(|tag| (*tag).to_owned()).collect();
        runtime_collab::ActionDirectoryRow {
            parent_resource: String::new(),
            resource: "session".into(),
            resource_kind: "tl.so.tilo.terminal.Session".into(),
            resource_label: "Terminal".into(),
            presentation: None,
            action: None,
            descriptor: None,
            has_children: true,
            visibility: Some(tilo_actions::remote::RowVisibility {
                action: "review-restore".into(),
                contract,
                governing_kind: Some(OperationKind::View),
            }),
        }
    };
    let agent = BrokerActor::agent("claude-code", "ada");
    let read = row(&[tilo_actions::RESOURCE_READ_TAG]);
    let question = directory_row_question(&read).unwrap();
    assert!(question.disclosed_to(&agent, Some("publisher")));
    let private = row(&[]);
    let question = directory_row_question(&private).unwrap();
    assert!(!question.disclosed_to(&agent, Some("publisher")));
    assert!(
        question.disclosed_to(&BrokerActor::person("publisher"), Some("publisher")),
        "the publisher still sees what its own view discloses"
    );
}

/// A control the window draws is its person's pointer and keyboard: an agent is never listed it,
/// whatever its contract. An effect that only changes what the publisher's screen shows is not
/// listed to it either; an agent naming it is told it is the publisher's.
#[test]
fn an_agent_is_never_offered_a_drawn_control_and_hears_whose_a_shown_effect_is() {
    let row = |kind: &str, contract: ActionContract, governing: OperationKind| {
        runtime_collab::ActionDirectoryRow {
            parent_resource: String::new(),
            resource: "row".into(),
            resource_kind: kind.into(),
            resource_label: "New scanned document".into(),
            presentation: None,
            action: None,
            descriptor: None,
            has_children: false,
            visibility: Some(tilo_actions::remote::RowVisibility {
                action: "invoke".into(),
                contract,
                governing_kind: Some(governing),
            }),
        }
    };
    let agent = BrokerActor::agent("claude-code", "ada");
    let publisher = BrokerActor::person("publisher");
    let write = ActionContract {
        kind: tilo_actions::ActionKind::Undoable,
        ..ActionContract::default()
    };
    let control = row("tilo.control", write.clone(), OperationKind::Effect);
    let question = directory_row_question(&control).unwrap();
    assert!(!question.disclosed_to(&agent, Some("publisher")));
    assert!(!question.refused_by_name_to(&agent), "never named either");
    assert!(question.disclosed_to(&publisher, Some("publisher")));
    let shown = row(
        "tasks.tracker",
        ActionContract::screen(),
        OperationKind::Effect,
    );
    let question = directory_row_question(&shown).unwrap();
    assert!(!question.disclosed_to(&agent, Some("publisher")));
    assert!(
        question.refused_by_name_to(&agent),
        "named, it is the publisher's"
    );
    // A read that answers nothing but is not declared screen-only is the agent's like any read:
    // what it answers says nothing of whose it is.
    let undeclared = row(
        "tasks.tracker",
        ActionContract::view(),
        OperationKind::Effect,
    );
    let question = directory_row_question(&undeclared).unwrap();
    assert!(question.disclosed_to(&agent, Some("publisher")));
    assert!(!question.refused_by_name_to(&agent));
    let real = row("tasks.tracker", write, OperationKind::Effect);
    assert!(
        directory_row_question(&real)
            .unwrap()
            .disclosed_to(&agent, Some("publisher"))
    );
}
