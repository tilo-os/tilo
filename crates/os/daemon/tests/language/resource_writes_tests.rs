//! A member's resource writes reach the host's store over the path every member write
//! takes, are queryable there, and are read back from what the store kept after a restart.
//! The service here has the language mounted, as the daemon's program mounts it: the types and
//! verbs of the apps these records are of are declared on it, as a device that runs them declares
//! them.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::significant_drop_tightening,
    clippy::too_many_lines,
    reason = "a test failing is its assertion failing"
)]

use std::collections::BTreeMap;
use std::sync::Arc;

use collab_types::ContentRetention;
use collab_types::store::wire::{Command, Reply};
use collab_types::store::{Cell, Query, Resource, Value};
use ed25519_dalek::SigningKey;
use neighbour_wire::NeighbourMsg;
use tilo_resource_store::{Stamp, Store};
use tilo_workspace_service::workspaces::fixtures::ContentKeys;

use tilo_actions::remote::CatalogueQuery;
use tilo_app_host::services::ResourceRequestContext;
use tilo_workspace_service::workspaces::fixtures::{
    TestGroupKeys, TestHost, declare_app, given, guest_device, hosting_device_with, install_app,
    install_app_rooted, invitation_text, member_device, runs_app,
};
use tilo_workspace_service::workspaces::{MemberDevice, Workspaces};

/// The reader a route in these tests is decided with: it lets what the request's own decision
/// admits through so the store is asked, which is the store path these tests prove. Whether the
/// caller may read or change a record is the record reader's own decision, tested where it lives.
struct Allowing;

impl tilo_actions::remote::ResourceReads for Allowing {
    fn may_write<'a>(
        &'a self,
        _caller: &'a tilo_actions::remote::Caller,
        _address: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn may_read<'a>(
        &'a self,
        _caller: &'a tilo_actions::remote::Caller,
        _address: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn answer_read(
        self: std::sync::Arc<Self>,
        _caller: &tilo_actions::remote::Caller,
        correlation: u64,
        _read: tilo_actions::remote::ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer
    where
        Self: 'static,
    {
        Box::pin(std::future::ready(
            tilo_actions::remote::RemoteActionMessage::ResourceReading {
                correlation,
                result: Err(tilo_actions::remote::ActionCallError::Unavailable {
                    reason: "these routes answer no read asked over the API".into(),
                }),
            },
        ))
    }
}

/// Why a decision refused a command, in words.
fn refused_because(refusal: tilo_actions::remote::ActionCallError) -> String {
    match refusal {
        tilo_actions::remote::ActionCallError::Refused { reason }
        | tilo_actions::remote::ActionCallError::Unavailable { reason } => reason,
        other => other.to_string(),
    }
}

/// `context`'s route as the transport decides it for `command`: what the store answers, or why
/// the route may not carry the command.
async fn decided(
    context: &ResourceRequestContext,
    command: Command,
) -> Result<tilo_app_host::services::Decided, String> {
    context
        .clone()
        .decide(command)
        .await
        .map_err(|refusal| match refusal {
            tilo_actions::remote::ActionCallError::Refused { reason }
            | tilo_actions::remote::ActionCallError::Unavailable { reason } => reason,
            other => other.to_string(),
        })
}

/// A host whose service opened with the language runtime mounted, as the daemon's opens: the
/// types and verbs of the apps the build carries are declared on it.
///
/// # Panics
///
/// The endpoint cannot bind or the host cannot open.
async fn test_host_holding(
    state_root: &std::path::Path,
    key: &SigningKey,
    cert: &tilo_user_identity::DeviceCert,
    keys: Arc<TestGroupKeys>,
) -> TestHost {
    mounted(
        tilo_workspace_service::workspaces::fixtures::test_host_holding_mounting(
            state_root,
            key,
            cert,
            keys,
            tilolang_workspace::host(),
        )
        .await,
    )
}

/// [`test_host_holding`] opened as the device `key`/`cert` acts as, as every device's service is
/// opened ([`tilo_workspace_service::own_device::open`]): what a start replays of its store is
/// judged as the device it is, from the moment it opens, and never before it is known.
async fn test_host_holding_as_member(
    state_root: &std::path::Path,
    key: &SigningKey,
    cert: &tilo_user_identity::DeviceCert,
    keys: Arc<TestGroupKeys>,
) -> TestHost {
    mounted(
        tilo_workspace_service::workspaces::fixtures::test_host_holding_mounting_as_member(
            state_root,
            key,
            cert,
            keys,
            tilolang_workspace::host(),
        )
        .await,
    )
}

/// `host` with its mounted records serving their workspace's reads, decided by the device's one
/// record reader, as the daemon's program has them.
fn mounted(host: TestHost) -> TestHost {
    if let Some(tilolang) = host.workspaces().tilolang() {
        tilolang.records.serve(host.workspaces());
    }
    tilo_app_host::test_support::decide_record_reads(host.workspaces());
    host
}

const APP: &str = "so.tilo.tasks";
const KIND: &str = "tl.so.tilo.tasks.Task";

/// What a write of a task claims: the host's verb for a tilolang package's root, as the app's
/// own program writes a record it makes.
fn create() -> Stamp {
    Stamp {
        invoked: String::new(),
        verb: "$create".to_owned(),
        ..Stamp::default()
    }
}

/// The entry's surface: the address a visitor leaves and the verbs the workspace's entry opens
/// to any key. The entry is the workspace's own setting rather than a package this build carries,
/// so a test declares it as an installed app's surface is declared.
const ENTRY_SURFACE: &str = "{\"format\":2,\"resources\":[{\"fields\":[{\"path\":\"title\",\"type\":\"text\"}],\"kind\":\"entry.request\",\"label\":\"Request\",\"verbs\":[{\"id\":\"join\",\"kind\":\"undoable\",\"label\":\"Ask to join\"},{\"id\":\"confirm\",\"kind\":\"undoable\",\"label\":\"Confirm the address\"},{\"id\":\"leave\",\"kind\":\"undoable\",\"label\":\"Take the address off\"},{\"id\":\"remove\",\"kind\":\"undoable\",\"label\":\"Remove\"}],\"version\":1}]}";

fn context(workspace: &str, cert: &tilo_user_identity::DeviceCert) -> ResourceRequestContext {
    ResourceRequestContext::authenticated(
        APP,
        workspace,
        tilo_actions::remote::Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace),
    )
}

/// A member device writing a workspace's resources through a store of its own, sealing each
/// document's change under the workspace's keys as its engine does. Its changes name `of`, the
/// member whose device it is, as who made them: every change says who made it, and one that
/// names no one is refused.
struct Writer {
    key: SigningKey,
    keys: ContentKeys,
    store: Store,
    seq: u64,
    of: Option<tilo_member_types::PersonId>,
}

impl Writer {
    /// A writer whose device is not a member names no one.
    async fn new(workspaces: &Workspaces, workspace: &str, key: SigningKey) -> Self {
        Self::naming(workspaces, workspace, key, None).await
    }

    /// A writer whose device is `member`'s, its changes that person's.
    async fn for_member(
        workspaces: &Workspaces,
        workspace: &str,
        key: SigningKey,
        member: &tilo_user_identity::DeviceCert,
    ) -> Self {
        let of = Some(tilo_member_types::PersonId::from_root(
            member.user_public_key,
        ));
        Self::naming(workspaces, workspace, key, of).await
    }

    async fn naming(
        workspaces: &Workspaces,
        workspace: &str,
        key: SigningKey,
        of: Option<tilo_member_types::PersonId>,
    ) -> Self {
        let route = super::record_route(workspace, APP);
        let keys = workspaces
            .own_route_keys(&route, true)
            .await
            .unwrap()
            .unwrap();
        Self {
            key,
            keys,
            store: Store::new(workspace),
            seq: 0,
            of,
        }
    }

    /// Writes the issue `id` titled `title` and hands each document's change to the workspace,
    /// as the server hands it every member write.
    async fn put(&mut self, workspaces: &Workspaces, workspace: &str, id: &str, title: &str) {
        let fields = BTreeMap::from([("title".to_owned(), Cell::One(Value::Text(title.into())))]);
        self.put_fields(workspaces, workspace, id, fields).await;
    }

    /// Writes the record `id` whose title is `reference`: what an app keeps when its record
    /// names a file's bytes by address, and none of them.
    async fn put_content(
        &mut self,
        workspaces: &Workspaces,
        workspace: &str,
        id: &str,
        reference: &str,
    ) -> String {
        let fields = BTreeMap::from([(
            "title".to_owned(),
            Cell::One(Value::Text(reference.to_owned())),
        )]);
        self.put_fields(workspaces, workspace, id, fields).await
    }

    /// Writes `fields` as the resource `id` of [`KIND`] and hands each document's change to
    /// `workspace`; the document the store placed it in.
    async fn put_fields(
        &mut self,
        workspaces: &Workspaces,
        workspace: &str,
        id: &str,
        fields: BTreeMap<String, Cell>,
    ) -> String {
        let (placed, bodies) = self.draft(workspace, id, fields);
        for body in bodies {
            workspaces
                .absorb_member_write(workspace, self.key.verifying_key().to_bytes(), &body)
                .await
                .unwrap();
        }
        placed
    }

    /// Names the version the resource `id` of [`KIND`] stands at `name`, and hands the change, which
    /// writes nothing, to `workspace`: what the workspace answered.
    async fn checkpoint(
        &mut self,
        workspaces: &Workspaces,
        workspace: &str,
        id: &str,
        name: &str,
    ) -> Result<(), String> {
        let person = self.of.clone();
        self.mark(
            workspaces,
            workspace,
            id,
            "checkpoint",
            name,
            person.as_ref(),
        )
        .await
    }

    /// Writes the history mark `verb` (`checkpoint`, `describe`, `link`) on the resource `id`,
    /// stamped `name` and, where one is given, naming `person` as its invoker: what a device
    /// that forges a mark writes.
    async fn mark(
        &mut self,
        workspaces: &Workspaces,
        workspace: &str,
        id: &str,
        verb: &str,
        name: &str,
        person: Option<&tilo_member_types::PersonId>,
    ) -> Result<(), String> {
        let mut stamp = create();
        stamp.verb = verb.to_owned();
        // Each mark is a write of its own: a write repeating an invocation the workspace already
        // took is that same write.
        stamp.invocation = uuid::Uuid::new_v4().to_string();
        stamp.args = vec![name.into(), id.into()];
        if let Some(person) = person {
            stamp.invoker = Stamp::by(&tilo_member_types::Actor::Member(
                tilo_member_types::MemberId::person(person.clone()),
            ));
        }
        let written = self.store.mark(KIND, id, &stamp).unwrap();
        let mutation =
            collab_types::DocumentMutation::Incremental(written.change.raw_bytes().to_vec());
        let body = self.seal(workspace, &written.doc, &mutation.encode().unwrap());
        workspaces
            .absorb_member_write(workspace, self.key.verifying_key().to_bytes(), &body)
            .await
    }

    fn draft(
        &mut self,
        workspace: &str,
        id: &str,
        fields: BTreeMap<String, Cell>,
    ) -> (String, Vec<Vec<u8>>) {
        let resource = Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields,
            read: None,
        };
        let mut stamp = create();
        // Each write is a write of its own: a write repeating an invocation the workspace already
        // took is that same write.
        stamp.invocation = uuid::Uuid::new_v4().to_string();
        if let Some(person) = &self.of {
            stamp.invoker = Stamp::by(&tilo_member_types::Actor::Member(
                tilo_member_types::MemberId::person(person.clone()),
            ));
        }
        let written = self.store.put(KIND, id, resource, &stamp).unwrap();
        let mut placed = String::new();
        let mut bodies = Vec::new();
        for write in written {
            let mutation = if self.seq == 0 {
                let whole = self.store.document(&write.doc).unwrap().save();
                collab_types::DocumentMutation::Snapshot(whole)
            } else {
                collab_types::DocumentMutation::Incremental(write.change.raw_bytes().to_vec())
            };
            bodies.push(self.seal(workspace, &write.doc, &mutation.encode().unwrap()));
            placed = write.doc;
        }
        (placed, bodies)
    }

    /// Seal `plaintext` as this device's write of `doc`, naming the surface the workspace runs the
    /// app at: a change that names none is set aside until the workspace runs a version it names.
    fn seal(&mut self, workspace: &str, doc: &str, plaintext: &[u8]) -> Vec<u8> {
        self.seq = self.seq.saturating_add(1);
        let artifact = collab_types::document_artifact_id(APP, workspace, doc);
        let retention = ContentRetention::of_frame(plaintext);
        let (encryption, mut payload) = self
            .keys
            .seal_content(artifact, retention, plaintext)
            .unwrap();
        if retention == ContentRetention::Checkpoint {
            payload = collab_types::SealedCheckpoint::new([], payload)
                .encode()
                .unwrap();
        }
        let author =
            collab_types::Ed25519PublicKey::from_bytes(self.key.verifying_key().to_bytes());
        let mut envelope = collab_types::SignedOp::new_unsigned_with_encryption(
            payload,
            artifact,
            author,
            collab_types::document_attestation_id(APP, workspace, doc),
            collab_types::OpKind::Change,
            tilo_clock::wall(),
            self.seq,
            encryption,
        )
        .with_surface(collab_types::app_surface::hash_of(APP));
        collab_types::sign_op(&mut envelope, &self.key).unwrap();
        neighbour_wire::NeighbourMsg::AppDocument {
            peer: tilo_peer_state::peer_handle(author.as_bytes()),
            app_id: APP.into(),
            cluster_id: workspace.into(),
            document_id: doc.into(),
            envelope: Box::new(envelope),
            readers: None,
        }
        .encode()
        .unwrap()
    }
}

/// The title of issue `id` as the host's store holds it.
async fn title(workspaces: &Workspaces, workspace: &str, id: &str) -> Option<Value> {
    workspaces
        .store_held(workspace, KIND, id)
        .await
        .map(|held| held.scalar("title"))
}

/// How many issues `person`, their root in hex, reads of `workspace`'s store.
async fn counted(workspaces: &Workspaces, workspace: &str, person: &str) -> usize {
    let count = workspaces
        .read_store_as(
            workspace,
            person,
            &Command::Count {
                kind: KIND.to_owned(),
                filters: Vec::new(),
            },
        )
        .await
        .unwrap();
    match count {
        Reply::Count(count) => count,
        reply => panic!("a count answers a count: {reply:?}"),
    }
}

/// Whether the store of this device's copy of `workspace` holds the issue `id`, whoever reads it.
async fn holds(workspaces: &Workspaces, workspace: &str, id: &str) -> bool {
    workspaces.store_held(workspace, KIND, id).await.is_some()
}

/// The title of the issue `id` of `workspace`, as an app reads it through the service.
async fn title_through_service(
    workspaces: &Workspaces,
    context: &ResourceRequestContext,
    id: &str,
) -> Option<Value> {
    let get = Command::Get {
        kind: KIND.to_owned(),
        id: id.to_owned(),
    };
    match workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            get,
        ))
        .await
        .unwrap()
    {
        Reply::Resource(held) => held.map(|held| held.scalar("title")),
        _ => None,
    }
}

async fn assert_delegated_write_refused(
    workspaces: &Workspaces,
    context: &ResourceRequestContext,
    cert: &tilo_user_identity::DeviceCert,
    resource: Resource,
    stamp: Stamp,
) {
    let delegated = ResourceRequestContext::authenticated(
        APP,
        context.workspace_id(),
        tilo_actions::remote::Caller::delegated_agent(
            "scribe",
            cert.user_public_key,
            cert.device_public_key,
        )
        .in_workspace(context.workspace_id()),
    );
    let denied = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            delegated.clone(),
            Command::Put {
                kind: KIND.into(),
                id: "denied".into(),
                resource,
                stamp,
            },
        ))
        .await
        .unwrap_err();
    assert!(denied.contains("no caller-scoped signer"));
    assert!(
        title_through_service(workspaces, context, "denied")
            .await
            .is_none()
    );
}

/// The versions of issue `i-1`, oldest first, are by `authors`: whoever the service named on each
/// write, whatever its stamp claimed.
async fn assert_certified_history(
    workspaces: &Workspaces,
    context: &ResourceRequestContext,
    authors: &[tilo_actions::Actor],
) {
    let Reply::Versions(versions) = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            Command::Versions {
                kind: KIND.into(),
                id: "i-1".into(),
            },
        ))
        .await
        .unwrap()
    else {
        panic!("the resource has a history");
    };
    let by: Vec<_> = versions
        .iter()
        .map(|version| version.stamp.as_ref().and_then(Stamp::invoked_by))
        .collect();
    let expected: Vec<_> = authors.iter().cloned().map(Some).collect();
    assert_eq!(by, expected, "each version names who made it");
}

/// The replica follows the document placed by the store so other members hear its changes.
async fn assert_peer_holds_issue(workspaces: &Workspaces, workspace: &str) {
    let doc = workspaces
        .store_held(workspace, KIND, "i-1")
        .await
        .expect("the store holds the issue")
        .doc;
    assert_eq!(
        workspaces
            .store_found(workspace, Query::of(KIND, 10))
            .await
            .unwrap()
            .len(),
        1,
        "the store indexes the issue"
    );
    assert!(
        workspaces.peer_holds(workspace, APP, &doc).await,
        "the workspace's replica holds the document the store placed"
    );
}

/// The sealed writes the replica keeps of the document the store placed name the kinds of the
/// records they write, read from the store: what a member without the document's key decides the
/// edit after the first write by.
async fn assert_sealed_claims_the_issue(workspaces: &Workspaces, workspace: &str) {
    let doc = workspaces
        .store_held(workspace, KIND, "i-1")
        .await
        .expect("the store holds the issue")
        .doc;
    let claims = workspaces.sealed_claims(workspace, APP, &doc).await;
    assert!(
        claims
            .iter()
            .any(|kinds| kinds == &std::collections::BTreeSet::from([KIND.to_owned()])),
        "the sealed writes claim the issue's kind"
    );
}

/// A write the app makes while serving an invocation the workspace service delivered to it is
/// that invocation's invoker's: an agent acting for the person is named as the agent. Answers the
/// agent the write names.
async fn assert_scribed_as_agent(
    workspaces: &Workspaces,
    context: &ResourceRequestContext,
    cert: &tilo_user_identity::DeviceCert,
    title: &str,
    stamp: &Stamp,
) -> tilo_actions::Actor {
    // The agent works for the person whose device carried the write: what every receiver
    // decides it as, never as a bare name.
    let acted_for = hex::encode(
        context
            .caller()
            .user_public_key()
            .expect("the device's person"),
    );
    // An agent's member is the pair of its id and the person its certificate chains to: this
    // device's person, whose own device handed it the session.
    let agent =
        tilo_actions::Actor::Member(tilo_actions::MemberId::agent("scribe", acted_for.clone()));
    let delivered = tilo_actions::InvocationId(uuid::Uuid::new_v4());
    // An agent writes what its person handed it: the delegation this workspace's member list
    // holds for `scribe`, as the person gives it from their own device.
    let grant = tilo_action_policy::Grant::new(
        "scribe-writes-the-issues",
        tilo_action_policy::Grantee::agent("scribe", acted_for.clone()),
        tilo_action_policy::TreePath::workspace(context.workspace_id()),
        tilo_action_types::KindSet::UNDOABLE,
        tilo_action_policy::Answer::Allow,
        tilo_action_policy::Grantee::person(acted_for.clone()),
    );
    given(workspaces, context.workspace_id(), cert, vec![grant]).await;
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context
                .clone()
                .serving(vec![(
                    delivered,
                    tilo_actions::Acting::from(agent.clone())
                        .handed()
                        .acting_for(tilo_actions::Acting::person(acted_for.as_str())),
                )])
                .clone(),
            Command::Put {
                kind: KIND.to_owned(),
                id: "i-1".to_owned(),
                resource: signed_issue(title),
                stamp: Stamp {
                    verb: tilo_resource_store::FIELD_EDIT.to_owned(),
                    invocation: delivered.0.to_string(),
                    acted_for: Some(acted_for),
                    ..stamp.clone()
                },
            },
        ))
        .await
        .unwrap();
    agent
}

/// The service writes its device's resources through its own store, as the device's signed and
/// sealed document writes the workspace's other members follow, and reads them back at once.
#[tokio::test]
async fn a_device_writes_its_resources_through_the_service_and_reads_them_back() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    // The service acts as this device, as a desktop's does: what it writes is the device's.
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let created = workspaces.create("Tasks").await.unwrap();
    let workspace = created.workspace;
    // The workspace runs Tasks: its store takes only the kinds an installed app declares.
    install_app(&workspaces, &workspace, APP).await.unwrap();
    let context = context(&workspace, &cert);
    // The workspace's content keys are here before an app writes in it.
    let route = super::record_route(&workspace, APP);
    let _ = workspaces.own_route_keys(&route, true).await.unwrap();

    let stamp = Stamp {
        verb: "$create".to_owned(),
        invoker: "ada".to_owned(),
        invocation: "i1".to_owned(),
        ..Stamp::default()
    };
    let issue = |title: &str| Resource {
        readers: "*".into(),
        parent: None,
        order: None,
        fields: BTreeMap::from([("title".to_owned(), Cell::One(Value::Text(title.into())))]),
        read: None,
    };
    assert_delegated_write_refused(&workspaces, &context, &cert, issue("Denied"), stamp.clone())
        .await;
    // The first write makes the issue; the second changes it by its kind's field edit, each a
    // write of its own.
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            Command::Put {
                kind: KIND.to_owned(),
                id: "i-1".to_owned(),
                resource: issue("First"),
                stamp: Stamp {
                    invocation: "i1".to_owned(),
                    ..stamp.clone()
                },
            },
        ))
        .await
        .unwrap();
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        Some(Value::Text("First".into())),
        "the write is read back at once"
    );
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            Command::Put {
                kind: KIND.to_owned(),
                id: "i-1".to_owned(),
                resource: issue("Renamed"),
                stamp: Stamp {
                    verb: tilo_resource_store::FIELD_EDIT.to_owned(),
                    invocation: "i2".to_owned(),
                    ..stamp.clone()
                },
            },
        ))
        .await
        .unwrap();
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        Some(Value::Text("Renamed".into())),
        "the write is read back at once"
    );
    assert_sealed_claims_the_issue(&workspaces, &workspace).await;
    let agent = assert_scribed_as_agent(&workspaces, &context, &cert, "Scribed", &stamp).await;
    assert_peer_holds_issue(&workspaces, &workspace).await;
    // A reader the issue's set leaves out reads nothing of it.
    assert!(
        title_through_service(&workspaces, &context, "i-2")
            .await
            .is_none(),
        "an issue nobody wrote is not there"
    );
    drop(workspaces);
    server.shutdown().await;
    let server = test_host_holding(dir.path(), &key, &cert, keys).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key),
    }));
    let person = tilo_actions::Actor::Member(tilo_actions::MemberId::person(hex::encode(
        cert.user_public_key,
    )));
    assert_certified_history(&workspaces, &context, &[person.clone(), person, agent]).await;
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        Some(Value::Text("Scribed".into())),
        "a restart reads the store back"
    );
    assert!(
        title_through_service(&workspaces, &context, "denied")
            .await
            .is_none()
    );
    drop(workspaces);
    server.shutdown().await;
}

/// A write of issue `id` titled `title` in `app`'s resource type `kind`, as the verb `verb`,
/// made by the app for a caller: what a view's own press writes. A caller with a device signs
/// the invocation the change keeps, as the view executor carries it; a visitor, who has none,
/// leaves the call to the entry's own opening.
fn viewed_put(
    (workspace, app): (&str, &str),
    (kind, id, title): (&str, &str, &str),
    verb: &str,
    signer: Option<(&SigningKey, &tilo_user_identity::DeviceCert)>,
) -> Command {
    let invocation = uuid::Uuid::new_v4().to_string();
    let signed = signer.map(|(key, cert)| {
        let mut request = tilo_actions::remote::InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId(uuid::Uuid::parse_str(&invocation).unwrap()),
            // The call names the kind of record the press writes: what keeps the change inside
            // the call the person signed.
            target: tilo_actions::remote::RemoteActionTarget {
                provider: app.to_owned(),
                address: tilo_actions::ActionAddress::new(kind, verb),
            },
            argument: tilo_actions::remote::InvokeArgument::Json(serde_json::Map::new()),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        request.signed = Some(Box::new(
            tilo_server_protocol::invocation::sign_invocation_now(
                workspace,
                &request,
                cert,
                key,
                tilo_clock::unix_now_ns(),
            )
            .expect("the caller's invocation is signed"),
        ));
        Box::new(
            tilo_actions::remote::SignedCall::of(&request)
                .expect("a signed request is the call the change keeps"),
        )
    });
    Command::Put {
        kind: kind.to_owned(),
        id: id.to_owned(),
        resource: Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields: BTreeMap::from([("title".to_owned(), Cell::One(Value::Text(title.into())))]),
            read: None,
        },
        stamp: Stamp {
            verb: verb.to_owned(),
            // What the app claims is replaced by who the view was opened for.
            invoker: "the app's own claim".to_owned(),
            invocation,
            signed,
            ..Stamp::default()
        },
    }
}

/// Who made each version of `id` of `kind` in `app`, oldest first, as the device reads them.
async fn made_by(
    workspaces: &Workspaces,
    device: &ResourceRequestContext,
    (app, kind, id): (&str, &str, &str),
) -> Vec<Option<tilo_actions::Actor>> {
    let device =
        ResourceRequestContext::authenticated(app, device.workspace_id(), device.caller().clone());
    let Reply::Versions(versions) = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            device.clone(),
            Command::Versions {
                kind: kind.into(),
                id: id.into(),
            },
        ))
        .await
        .unwrap()
    else {
        panic!("a resource's versions");
    };
    versions
        .iter()
        .map(|version| version.stamp.as_ref().and_then(Stamp::invoked_by))
        .collect()
}

/// A view the device opened for a caller of its dispatch writes as that caller and reads as
/// them, whatever the app claims and although the connection is the device's own: an editor's
/// write is the editor's, a visitor's is the visitor's where the workspace's entry opens that verb
/// to any key, and a write the caller may not make (a viewer's, a visitor's other verb) is
/// refused before the store keeps anything of it. A visitor reads none of the members'
/// resources through the view.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[expect(
    clippy::too_many_lines,
    reason = "one flow through an editor, a viewer and a visitor at the same view, which is what it proves"
)]
async fn a_views_writes_are_its_callers_and_limited_to_what_they_may_do() {
    use tilo_actions::remote::Caller;
    use tilo_server_protocol::workspaces::Role;
    const ENTRY: &str = tilo_action_policy::VISITOR_ENTRY_APP;
    const REQUEST: &str = "entry.request";
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    declare_app(&server, ENTRY, ENTRY_SURFACE.as_bytes());
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let workspace = workspaces.create("Tasks").await.unwrap().workspace;
    // The workspace runs both apps whose records the views write: its store declares their kinds.
    for app in [APP, ENTRY] {
        runs_app(&workspaces, &workspace, app).await.unwrap();
        let route = super::record_route(&workspace, app);
        let _ = workspaces.own_route_keys(&route, true).await.unwrap();
    }
    let (editor_key, editor) = guest_device();
    let (viewer_key, viewer) = guest_device();
    for (seed, (device_key, device), role) in [
        (61, (&editor_key, &editor), Role::Editor),
        (62, (&viewer_key, &viewer), Role::Viewer),
    ] {
        tilo_workspace_service::workspaces::fixtures::entry_join_as(
            &workspaces,
            &cert,
            &workspace,
            (device_key, device),
            seed,
            role,
        )
        .await;
    }
    // The entry keeps requests: it opens leaving one to any key.
    workspaces
        .found_entry(&workspace, &cert, |entry| entry.invitation_only = true)
        .await
        .unwrap();
    workspaces
        .found_entry(&workspace, &cert, |entry| entry.wait_list_max = 8)
        .await
        .unwrap();
    let device = context(&workspace, &cert);
    let view = |app: &str, caller: Caller| {
        ResourceRequestContext::authenticated(app, &workspace, device.caller().clone())
            .opened_for(Some(caller.in_workspace(&workspace)))
    };
    let member = |cert: &tilo_user_identity::DeviceCert| {
        Caller::authenticated(cert.user_public_key, cert.device_public_key)
    };

    // An editor's press in the view is the editor's.
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            view(APP, member(&editor)).clone(),
            viewed_put(
                (&workspace, APP),
                (KIND, "i-1", "Edited"),
                "$create",
                Some((&editor_key, &editor)),
            ),
        ))
        .await
        .unwrap();
    let editor_is = tilo_actions::Actor::Member(tilo_actions::MemberId::person(hex::encode(
        editor.user_public_key,
    )));
    assert_eq!(
        made_by(&workspaces, &device, (APP, KIND, "i-1")).await,
        vec![Some(editor_is)],
        "the editor made it, not the device whose connection carried it"
    );

    // A viewer may change nothing: the write is refused and nothing of it is kept.
    let refused = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            view(APP, member(&viewer)).clone(),
            viewed_put(
                (&workspace, APP),
                (KIND, "i-2", "Viewed"),
                "$create",
                Some((&viewer_key, &viewer)),
            ),
        ))
        .await
        .unwrap_err();
    // Admission refuses the change as the caller's: the person the view writes for is not
    // granted the action there, whatever the device serving the view is granted.
    assert!(
        refused.contains("the view's caller may not $create"),
        "the viewer's own person is refused, not the device: {refused}"
    );
    assert!(
        title_through_service(&workspaces, &device, "i-2")
            .await
            .is_none()
    );

    // A visitor leaves a request at the entry: theirs, and only what the entry opens to them.
    let visitor = [9; 32];
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            view(ENTRY, Caller::visitor(visitor)).clone(),
            viewed_put(
                (&workspace, ENTRY),
                (REQUEST, "r-1", "ada@example.com"),
                "join",
                None,
            ),
        ))
        .await
        .unwrap();
    assert_eq!(
        made_by(&workspaces, &device, (ENTRY, REQUEST, "r-1")).await,
        vec![Some(tilo_actions::Actor::Visitor(hex::encode(visitor)))],
        "the visitor left it"
    );
    let refused = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            view(ENTRY, Caller::visitor(visitor)).clone(),
            viewed_put(
                (&workspace, ENTRY),
                (REQUEST, "r-2", "everyone"),
                "remove",
                None,
            ),
        ))
        .await
        .unwrap_err();
    assert!(refused.contains("may not remove"), "{refused}");
    // Nor does a visitor read the members' resources through the view.
    assert!(
        title_through_service(&workspaces, &view(APP, Caller::visitor(visitor)), "i-1")
            .await
            .is_none(),
        "a visitor reads no member's issue"
    );
    assert_eq!(
        title_through_service(&workspaces, &view(APP, member(&editor)), "i-1").await,
        Some(Value::Text("Edited".into())),
        "the editor reads what every member reads"
    );
    drop(workspaces);
    server.shutdown().await;
}

#[tokio::test]
async fn a_members_resource_writes_are_queryable_on_the_host_and_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    let created = workspaces.create("Tasks").await.unwrap();
    let workspace = created.workspace;
    // The workspace runs Tasks: its store takes only the kinds an installed app declares.
    install_app(&workspaces, &workspace, APP).await.unwrap();
    let (member_key, member) = member_device(&workspaces, &workspace, &cert, 3).await;
    let mut writer = Writer::for_member(&workspaces, &workspace, member_key, &member).await;

    let mut woken = workspaces.document_writes();
    writer.put(&workspaces, &workspace, "i-1", "First").await;
    // The workspace's own document may still be told of the install and the member's enrolment
    // first: the write wakes the bots of its app, among whatever else was written.
    let write = std::iter::from_fn(|| woken.try_recv().ok())
        .find(|write| write.app == APP)
        .expect("the workspace's bots are woken");
    assert_eq!(write.workspace, workspace);
    assert!(collab_types::is_store_document(&write.record));
    assert_eq!(
        title(&workspaces, &workspace, "i-1").await,
        Some(Value::Text("First".into())),
        "the write that founds a document is indexed"
    );
    writer.put(&workspaces, &workspace, "i-1", "Renamed").await;
    writer.put(&workspaces, &workspace, "i-2", "Second").await;
    assert_eq!(
        title(&workspaces, &workspace, "i-1").await,
        Some(Value::Text("Renamed".into())),
        "a later change of the document is indexed"
    );
    assert_eq!(
        counted(&workspaces, &workspace, &hex::encode(cert.user_public_key)).await,
        2
    );
    assert_eq!(
        counted(&workspaces, &workspace, "").await,
        0,
        "a reader the reader set leaves out is shown nothing"
    );

    drop(workspaces);
    server.shutdown().await;

    // The store writes its documents into files apart from the writes, on its own schedule: a
    // stop before a compaction is due leaves the write in the workspace's change log, which the
    // start reads it back from.
    let server = test_host_holding(dir.path(), &key, &cert, keys).await;
    let workspaces = server.workspaces().clone();
    assert_eq!(
        title(&workspaces, &workspace, "i-1").await,
        Some(Value::Text("Renamed".into())),
        "a restart reads the store back"
    );
    assert_eq!(
        counted(&workspaces, &workspace, &hex::encode(cert.user_public_key)).await,
        2,
        "the restart's index lists the two issues the member's writes placed"
    );
    drop(workspaces);
    server.shutdown().await;
}

#[tokio::test]
async fn a_write_by_a_device_the_workspace_never_admitted_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::default()).await;
    let workspaces = server.workspaces().clone();
    let workspace = workspaces.create("Tasks").await.unwrap().workspace;
    // A device holding the workspace's keys, as a removed member's may, that no member is.
    let stranger = SigningKey::from_bytes(&[9; 32]);
    let mut stranger = Writer::new(&workspaces, &workspace, stranger).await;

    stranger
        .put(&workspaces, &workspace, "i-1", "Planted")
        .await;
    assert_eq!(title(&workspaces, &workspace, "i-1").await, None);
    drop(workspaces);
    server.shutdown().await;
}

/// A query an app holds open is sent its page again when a write changes what it shows, nothing
/// when a write leaves that as it was, and is let go once the app drops it.
#[tokio::test]
async fn an_open_query_is_sent_each_page_a_write_makes_different() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let workspace = workspaces.create("Tasks").await.unwrap().workspace;
    // The workspace runs Tasks: its store takes only the kinds an installed app declares.
    install_app(&workspaces, &workspace, APP).await.unwrap();
    let context = context(&workspace, &cert);
    let route = super::record_route(&workspace, APP);
    let _ = workspaces.own_route_keys(&route, true).await.unwrap();
    let put = |title: &str, invocation: &str| Command::Put {
        kind: KIND.to_owned(),
        id: "i-1".to_owned(),
        resource: Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields: BTreeMap::from([("title".to_owned(), Cell::One(Value::Text(title.into())))]),
            read: None,
        },
        stamp: Stamp {
            verb: "$create".to_owned(),
            invocation: invocation.to_owned(),
            ..Stamp::default()
        },
    };
    // A later write changes the issue by its kind's field edit: a making of a record the
    // workspace holds already is the same write, and changes nothing.
    let edit = |title: &str, invocation: &str| Command::Put {
        kind: KIND.to_owned(),
        id: "i-1".to_owned(),
        resource: Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields: BTreeMap::from([("title".to_owned(), Cell::One(Value::Text(title.into())))]),
            read: None,
        },
        stamp: Stamp {
            verb: tilo_resource_store::FIELD_EDIT.to_owned(),
            invocation: invocation.to_owned(),
            ..Stamp::default()
        },
    };
    let titles = |page: collab_types::store::Page| -> Vec<Value> {
        page.resources
            .iter()
            .map(|(_, held)| held.scalar("title"))
            .collect()
    };

    let mut pages = workspaces
        .open_resource_query(&context, Query::of(KIND, 10))
        .await
        .unwrap();
    assert!(titles(pages.try_recv().expect("the first page")).is_empty());
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            put("First", "i1"),
        ))
        .await
        .unwrap();
    assert_eq!(
        titles(
            pages
                .try_recv()
                .expect("a write sends the page it changed at once")
        ),
        [Value::Text("First".into())]
    );
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            edit("First", "i2"),
        ))
        .await
        .unwrap();
    assert!(
        pages.try_recv().is_err(),
        "a write that changes nothing shown sends nothing"
    );
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            edit("Renamed", "i3"),
        ))
        .await
        .unwrap();
    assert_eq!(
        titles(pages.try_recv().expect("the next page")),
        [Value::Text("Renamed".into())]
    );

    drop(pages);
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            edit("Again", "i4"),
        ))
        .await
        .unwrap();
    assert_eq!(
        workspaces.store_queries_opened(&workspace).await,
        0,
        "a query its app let go of is no longer read"
    );
}

/// An app keeps a record whose field names a file's bytes as a resource of the workspace's store:
/// the document names the bytes by reference, and the server reads the document back from the
/// store — the replica does not hold a document the store placed.
#[tokio::test]
async fn a_members_store_document_reads_back_the_content_its_cells_name() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    let created = workspaces.create("Photos").await.unwrap();
    let workspace = created.workspace;
    // The workspace runs Tasks: its store takes only the kinds an installed app declares.
    install_app(&workspaces, &workspace, APP).await.unwrap();
    let (member_key, member) = member_device(&workspaces, &workspace, &cert, 3).await;
    let mut writer = Writer::for_member(&workspaces, &workspace, member_key, &member).await;
    let hash = "ab".repeat(32);
    let reference = format!("blake3:{hash}:4096");
    let document = writer
        .put_content(&workspaces, &workspace, "p-1", &reference)
        .await;
    assert!(
        collab_types::is_store_document(&document),
        "the store placed the record: {document}"
    );
    let read = workspaces
        .resource_document(&workspace, APP, &document)
        .await
        .unwrap()
        .expect("the record a member wrote reads back from the store");
    assert!(
        String::from_utf8_lossy(&read).contains(&hash),
        "the document names the picture's bytes, which the workspace keeps for it"
    );
    server.shutdown().await;
}

/// Simulate shutdown after indexing a signed checkpoint but before the host
/// followed it.
async fn index_retained_checkpoint(
    workspaces: &Workspaces,
    workspace: &str,
    workspace_id: tilo_server_protocol::WorkspaceId,
    member_key: SigningKey,
    member: &tilo_user_identity::DeviceCert,
    cert: &tilo_user_identity::DeviceCert,
) -> String {
    let author = member_key.verifying_key().to_bytes();
    let mut writer = Writer::for_member(workspaces, workspace, member_key, member).await;
    let (document, bodies) = writer.draft(
        workspace,
        "i-1",
        BTreeMap::from([("title".into(), Cell::One(Value::Text("First".into())))]),
    );
    let [body]: [Vec<u8>; 1] = bodies.try_into().unwrap();
    let message = NeighbourMsg::decode(&body).unwrap();
    let NeighbourMsg::AppDocument { envelope, .. } = &message else {
        panic!("a store document checkpoint");
    };
    let retention = envelope
        .encryption
        .as_ref()
        .and_then(collab_types::EncryptionMetadata::retention);
    assert_eq!(retention, Some(ContentRetention::Checkpoint));
    // The store judges the change by the app surfaces this device knows, as a received one finds
    // them declared; the replica has kept nothing of it yet.
    assert!(
        workspaces
            .take_member_write(workspace, (APP, document.as_str()), author, envelope)
            .await
            .unwrap()
    );
    assert!(!workspaces.peer_holds(workspace, APP, &document).await);

    let context = context(workspace, cert);
    let records = workspaces.workspace_documents();
    // What this device keeps of the app's store documents: the checkpoint taken above, and never
    // a frame of a write the store refused.
    let before = whole_writes(&records, workspace_id).await;
    let mut watches = workspaces.document_writes();
    let refused = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            edit_signed_issue("i-1", "No signed base"),
        ))
        .await
        .unwrap_err();
    assert!(refused.contains("has not opened this resource's signed history"));
    let refused = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            Command::Batch(vec![edit_signed_issue("i-1", "Unsigned")]),
        ))
        .await
        .unwrap_err();
    assert!(refused.contains("has not opened this resource's signed history"));
    assert_eq!(
        whole_writes(&records, workspace_id).await,
        before,
        "a write refused for the signed history it has not opened retains no frame"
    );
    assert!(
        std::iter::from_fn(|| watches.try_recv().ok()).all(|write| write.app != APP),
        "a refused write wakes no follower of its app"
    );
    assert_eq!(
        title_through_service(workspaces, &context, "i-1").await,
        Some(Value::Text("First".into()))
    );

    workspaces
        .carry_document(
            workspace_id,
            author,
            &tilo_workspace_service::workspace_documents::HostCommit { body },
        )
        .unwrap();
    document
}

fn signed_issue(title: &str) -> Resource {
    Resource {
        readers: "*".into(),
        parent: None,
        order: None,
        fields: BTreeMap::from([("title".into(), Cell::One(Value::Text(title.into())))]),
        read: None,
    }
}

/// The making of issue `id` titled `title`, a write of its own: the workspace takes a making it
/// holds already as the same write, so each is named by an invocation of its own.
fn put_signed_issue(id: &str, title: &str) -> Command {
    Command::Put {
        kind: KIND.into(),
        id: id.into(),
        resource: signed_issue(title),
        stamp: Stamp {
            invocation: uuid::Uuid::new_v4().to_string(),
            ..create()
        },
    }
}

/// The issue `id` retitled `title` by the store's field edit, a write of its own: a record the
/// workspace holds is changed by its fields, never by making it again.
fn edit_signed_issue(id: &str, title: &str) -> Command {
    Command::Put {
        kind: KIND.into(),
        id: id.into(),
        resource: signed_issue(title),
        stamp: Stamp {
            verb: tilo_resource_store::FIELD_EDIT.to_owned(),
            invocation: uuid::Uuid::new_v4().to_string(),
            ..Stamp::default()
        },
    }
}

/// The frames of Tasks among `frames`: the workspace's own document may still be keeping the
/// app's install while a test writes, which is no frame of the write.
fn of_tasks(
    frames: &[tilo_workspace_service::workspace_documents::RetainedBody],
) -> Vec<tilo_workspace_service::workspace_documents::RetainedBody> {
    frames
        .iter()
        .filter(|frame| {
            matches!(
                neighbour_wire::NeighbourMsg::decode(&frame.body),
                Ok(neighbour_wire::NeighbourMsg::AppDocument { app_id, .. }) if app_id == APP
            )
        })
        .cloned()
        .collect()
}

/// A write cancelled before the workspace admits it releases the workspace and
/// keeps nothing of it: no retained frame and no row.
async fn a_cancelled_write_keeps_nothing(
    workspaces: &Workspaces,
    workspace: &str,
    workspace_id: collab_types::WorkspaceId,
    context: &ResourceRequestContext,
    id: &str,
) {
    let records = workspaces.workspace_documents();
    let before = records.retained(workspace_id).await.unwrap();
    // The workspace held, the write waits for it before admission: cancelling
    // it there keeps nothing.
    let held = workspaces.hold_workspace(workspace).await.unwrap();
    let cancelled = tokio::spawn({
        let workspaces = workspaces.clone();
        let context = context.clone();
        let id = id.to_owned();
        async move {
            workspaces
                .resource_command(tilo_app_host::services::Decided::by_the_test_device(
                    context.clone(),
                    put_signed_issue(&id, "Cancelled"),
                ))
                .await
        }
    });
    // Let the write run until it waits for the workspace this test holds.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    cancelled.abort();
    assert!(cancelled.await.unwrap_err().is_cancelled());
    drop(held);
    assert_eq!(
        of_tasks(&records.retained(workspace_id).await.unwrap()),
        of_tasks(&before)
    );
    assert_eq!(title_through_service(workspaces, context, id).await, None);
}

/// The frames this device keeps of `app`'s store documents in `workspace`: its writes of the
/// app's records, and never the workspace's own commits.
async fn whole_writes(
    records: &tilo_workspace_service::workspace_documents::WorkspaceDocuments,
    workspace: collab_types::WorkspaceId,
) -> usize {
    records
        .retained(workspace)
        .await
        .unwrap()
        .iter()
        .filter(|frame| {
            matches!(
                NeighbourMsg::decode(&frame.body),
                Ok(NeighbourMsg::AppDocument {
                    app_id,
                    document_id,
                    ..
                }) if app_id == APP && collab_types::is_store_document(&document_id)
            )
        })
        .count()
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the refusals before a batch, the batch refused whole, and the batches kept whole"
)]
async fn a_first_resource_write_refused_by_retention_leaves_no_row() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let created = workspaces.create("Tasks").await.unwrap();
    let workspace = created.workspace;
    // The workspace runs Tasks: its store takes only the kinds an installed app declares.
    install_app(&workspaces, &workspace, APP).await.unwrap();
    let route = super::record_route(&workspace, APP);
    let context = context(&workspace, &cert);
    let records = workspaces.workspace_documents();
    let before = records.retained(created.workspace_id).await.unwrap();
    // A device that takes part in the record's group opens it as it writes; this one is not let
    // into it yet and cannot open it itself, so the first write is refused: nothing is
    // retained, nothing reads, and whoever follows the workspace's records is not woken.
    keys.hold_nothing();
    let mut watches = workspaces.document_writes();
    let refused = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            put_signed_issue("i-1", "Refused"),
        ))
        .await;
    assert_eq!(refused.unwrap_err(), "this channel has no keys yet");
    // Nothing of Tasks is retained for the refused write. The workspace's own document may still
    // be keeping the install meanwhile, which is no frame of the write.
    assert_eq!(
        of_tasks(&records.retained(created.workspace_id).await.unwrap()),
        of_tasks(&before)
    );
    let title = title_through_service(&workspaces, &context, "i-1").await;
    assert_eq!(
        title, None,
        "a first write without a durable frame is invisible"
    );
    assert!(
        std::iter::from_fn(|| watches.try_recv().ok()).all(|write| write.app != APP),
        "a refused write wakes no follower of its app"
    );
    // Let in, the device holds the group's keys and the next writes are admission's to take.
    let_in(&keys, &workspace).await;
    workspaces
        .own_route_keys(&route, false)
        .await
        .unwrap()
        .unwrap();

    a_cancelled_write_keeps_nothing(
        &workspaces,
        &workspace,
        created.workspace_id,
        &context,
        "i-1",
    )
    .await;

    // A batch the store refuses a step of keeps none of its steps: the writes drafted before
    // the refused one are neither retained nor applied.
    let frames = whole_writes(&records, created.workspace_id).await;
    let batch = Command::Batch(vec![
        put_signed_issue("i-1", "First"),
        edit_signed_issue("i-1", "Second"),
        Command::Remove {
            kind: KIND.into(),
            id: "missing".into(),
            stamp: create(),
        },
    ]);
    let refused = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            batch,
        ))
        .await
        .unwrap_err();
    assert!(
        refused.contains(&format!("there is no {KIND} `missing`")),
        "the refusal names the step that failed, the remove of the missing issue: {refused}"
    );
    assert_eq!(
        whole_writes(&records, created.workspace_id).await,
        frames,
        "a refused batch retains no frame: {refused}"
    );
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        None,
        "a refused action keeps none of its steps: {refused}"
    );

    // Neither does a restart bring one back.
    drop(workspaces);
    server.shutdown().await;
    let server = test_host_holding(dir.path(), &key, &cert, keys).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key),
    }));
    let records = workspaces.workspace_documents();
    assert_eq!(
        whole_writes(&records, created.workspace_id).await,
        frames,
        "a refused batch keeps no frame across a restart"
    );
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        None,
        "a refused action's steps do not come back after a restart"
    );

    // A batch whose every step the store admits is kept whole.
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            Command::Batch(vec![
                put_signed_issue("i-1", "First"),
                edit_signed_issue("i-1", "Second"),
            ]),
        ))
        .await
        .unwrap();
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        Some(Value::Text("Second".into())),
        "an admitted batch keeps every step"
    );

    // A batch whose later step builds on the change its first makes is judged against the
    // record as it will stand with both, not as it stood before either.
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            Command::Batch(vec![
                edit_signed_issue("i-1", "Third"),
                edit_signed_issue("i-1", "Fourth"),
            ]),
        ))
        .await
        .unwrap();
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        Some(Value::Text("Fourth".into())),
        "a batch's later step is judged against the record its first made"
    );

    // A step the store judges only once the batch is kept — a field its kind does not declare —
    // refuses the batch, and the steps before it are neither retained nor applied.
    let frames = whole_writes(&records, created.workspace_id).await;
    let refused = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            Command::Batch(vec![
                edit_signed_issue("i-1", "Fifth"),
                Command::Put {
                    kind: KIND.into(),
                    id: "i-1".into(),
                    resource: Resource {
                        readers: "*".into(),
                        parent: None,
                        order: None,
                        fields: BTreeMap::from([
                            ("title".to_owned(), Cell::One(Value::Text("Fifth".into()))),
                            ("undeclared".to_owned(), Cell::One(Value::Text("x".into()))),
                        ]),
                        read: None,
                    },
                    stamp: Stamp {
                        verb: tilo_resource_store::FIELD_EDIT.to_owned(),
                        invocation: uuid::Uuid::new_v4().to_string(),
                        ..Stamp::default()
                    },
                },
            ]),
        ))
        .await
        .unwrap_err();
    // The store names the field its kind does not declare in its log; the person is told what a
    // write the app's types do not allow means for them, as every undeclared write is.
    assert_eq!(
        refused,
        "This version of the app can't save this change. Update or reinstall the app, then try \
         again.",
        "a write of a field its kind does not declare is refused as the app's"
    );
    assert_eq!(
        whole_writes(&records, created.workspace_id).await,
        frames,
        "a batch refused of a step retains no frame: {refused}"
    );
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        Some(Value::Text("Fourth".into())),
        "a refused batch leaves the record as it was: {refused}"
    );
    drop(workspaces);
    server.shutdown().await;
}

#[tokio::test]
async fn a_member_copy_retains_and_forwards_its_first_resource_write() {
    use tilo_workspace_service::workspaces::fixtures::{device_cert, signed_pre_admission};

    let owner_dir = tempfile::tempdir().unwrap();
    let member_dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (owner_key, owner_cert) =
        hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let owner = test_host_holding(owner_dir.path(), &owner_key, &owner_cert, keys.clone()).await;
    let created = owner.workspaces().create("Tasks").await.unwrap();
    let workspace = created.workspace;
    // The workspace runs the app whose records the member writes, so the stores of both its
    // devices declare the app's kinds.
    runs_app(owner.workspaces(), &workspace, APP).await.unwrap();
    let route = super::record_route(&workspace, APP);
    owner
        .workspaces()
        .own_route_keys(&route, true)
        .await
        .unwrap()
        .unwrap();
    let (key, cert) = device_cert(
        &SigningKey::from_bytes(&[37; 32]),
        "member",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    let invite = owner
        .workspaces()
        .pre_admit(
            &owner_cert,
            tilo_workspace_service::workspaces::PreAdmitRequest {
                request_id: [37; 32],
                grant: signed_pre_admission(&workspace, b"resource-writer"),
                recipient_user_public_key: Some(cert.user_public_key),
                inviter_name: None,
            },
        )
        .await
        .unwrap();
    let member = test_host_holding(member_dir.path(), &key, &cert, keys).await;
    member
        .workspaces()
        .set_member_device(Arc::new(MemberDevice {
            cert: cert.clone(),
            signer: Arc::new(key),
        }));
    let invite = invitation_text(&invite.signed_invitation);
    assert_eq!(
        member.workspaces().join_member(&invite).await.unwrap(),
        created.workspace_id
    );
    // The member device runs the app once the install reaches it: the person writes only then.
    tilo_test_env::within("the member device runs the app", async {
        while !member
            .workspaces()
            .app_versions(&workspace)
            .await
            .is_ok_and(|running| running.iter().any(|installed| installed.release.app == APP))
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    let context = context(&workspace, &cert);
    member
        .workspaces()
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            put_signed_issue("i-1", "Member"),
        ))
        .await
        .unwrap();
    let retained = member
        .workspace_documents()
        .retained(created.workspace_id)
        .await
        .unwrap();
    assert!(retained.iter().any(|frame| {
        frame.author == cert.device_public_key
            && matches!(NeighbourMsg::decode(&frame.body), Ok(NeighbourMsg::AppDocument {
                app_id, envelope, ..
            }) if app_id == APP && envelope.is_whole_resource())
    }));
    let expected = Some(Value::Text("Member".into()));
    assert_eq!(
        title_through_service(member.workspaces(), &context, "i-1").await,
        expected
    );
    tilo_test_env::within("the serving device projects the member's resource", async {
        while title(owner.workspaces(), &workspace, "i-1").await != expected {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    member.shutdown().await;
    owner.shutdown().await;
}

/// A device that joins a workspace reads the resources written there before it arrived, though
/// their writes reach its copy before the group's keys reach the device: once the keys do, the
/// copy opens what it kept, with nothing written since. A resource sealed to its author alone
/// never reaches the device, as no write of a record a device does not read does.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the write before the join, the join, and the keys that come after both"
)]
async fn a_member_copy_reads_resources_that_reached_it_before_its_keys() {
    use tilo_workspace_service::workspaces::fixtures::{device_cert, signed_pre_admission};

    let owner_dir = tempfile::tempdir().unwrap();
    let member_dir = tempfile::tempdir().unwrap();
    let owner_keys = Arc::new(TestGroupKeys::default());
    let (owner_key, owner_cert) =
        hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let owner = test_host_holding(
        owner_dir.path(),
        &owner_key,
        &owner_cert,
        Arc::clone(&owner_keys),
    )
    .await;
    owner.workspaces().set_member_device(Arc::new(MemberDevice {
        cert: owner_cert.clone(),
        signer: Arc::new(owner_key.clone()),
    }));
    let created = owner.workspaces().create("Tasks").await.unwrap();
    let workspace = created.workspace;
    // The workspace runs Tasks: its store takes only the kinds an installed app declares.
    install_app(owner.workspaces(), &workspace, APP)
        .await
        .unwrap();
    let route = super::record_route(&workspace, APP);
    owner
        .workspaces()
        .own_route_keys(&route, true)
        .await
        .unwrap()
        .unwrap();
    owner
        .workspaces()
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context(&workspace, &owner_cert).clone(),
            put_signed_issue("i-1", "Written before"),
        ))
        .await
        .unwrap();
    // A draft of the owner's that only they read: its own document, sealed to their group.
    let author = hex::encode(owner_cert.user_public_key);
    owner
        .workspaces()
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context(&workspace, &owner_cert).clone(),
            Command::Put {
                kind: KIND.into(),
                id: "draft-1".into(),
                resource: Resource {
                    readers: author.clone(),
                    ..signed_issue("Only mine")
                },
                stamp: create(),
            },
        ))
        .await
        .unwrap();
    let private = |document_id: &str| {
        collab_types::store_document_readers(document_id)
            == Some(collab_types::reader_set_name(&author).as_str())
    };

    let (key, cert) = device_cert(
        &SigningKey::from_bytes(&[41; 32]),
        "member",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    let invite = owner
        .workspaces()
        .pre_admit(
            &owner_cert,
            tilo_workspace_service::workspaces::PreAdmitRequest {
                request_id: [41; 32],
                grant: signed_pre_admission(&workspace, b"joins-later"),
                recipient_user_public_key: Some(cert.user_public_key),
                inviter_name: None,
            },
        )
        .await
        .unwrap();
    // The joining device holds none of the group's keys until the group lets it in.
    let member_keys = Arc::new(TestGroupKeys::admitted_only());
    let member = test_host_holding(member_dir.path(), &key, &cert, Arc::clone(&member_keys)).await;
    member
        .workspaces()
        .set_member_device(Arc::new(MemberDevice {
            cert,
            signer: Arc::new(key),
        }));
    // What the device's apps are handed of it, from the start.
    let mut shown = member.workspaces().admitted_writes();
    // Whoever follows the copy's records hears of each write that changes one.
    let mut woke = member.workspaces().document_writes();
    let invite = invitation_text(&invite.signed_invitation);
    member.workspaces().join_member(&invite).await.unwrap();
    let kept = |shared: bool| {
        let documents = member.workspace_documents();
        async move {
            documents
                .retained(created.workspace_id)
                .await
                .unwrap()
                .iter()
                .any(|frame| {
                    matches!(NeighbourMsg::decode(&frame.body), Ok(NeighbourMsg::AppDocument {
                    app_id, document_id, ..
                }) if app_id == APP
                    && collab_types::is_store_document(&document_id)
                    && private(&document_id) != shared)
                })
        }
    };
    tilo_test_env::within("the copy keeps the issue it cannot open yet", async {
        while !kept(true).await {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(
        title(member.workspaces(), &workspace, "i-1").await,
        None,
        "the copy reads no sealed issue before the device holds the group's keys"
    );

    // The keys make the kept write readable: the copy tells its followers so again.
    while woke.try_recv().is_ok() {}
    // A window opened now missed the frame's arrival and found no issue to show.
    let mut window = shown.resubscribe();
    member_keys.hand_every_member_of(&owner_keys, &workspace);
    let expected = Some(Value::Text("Written before".into()));
    tilo_test_env::within("the copy reads the issue once the keys are here", async {
        while title(member.workspaces(), &workspace, "i-1").await != expected {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    // The owner's draft never reaches the member's device: it is not one of its readers.
    assert!(
        !kept(false).await,
        "a device that does not read the draft keeps none of it"
    );
    assert!(
        holds(owner.workspaces(), &workspace, "draft-1").await,
        "the owner reads their draft"
    );
    assert!(
        !holds(member.workspaces(), &workspace, "draft-1").await,
        "another member's device holds the draft and cannot open it"
    );
    tilo_test_env::within(
        "the copy tells its followers the record it restored",
        async { while woke.recv().await.is_ok_and(|write| write.app != APP) {} },
    )
    .await;
    // Written long before the apps here could see it, the issue reaches them as history, which
    // no clock window applies to, never as a write made just now.
    let mut handed = 0;
    while let Ok(write) = shown.try_recv() {
        if matches!(write.message.as_ref(), NeighbourMsg::AppDocument { app_id, .. } if app_id == APP)
        {
            assert!(
                write.history,
                "a write from before the device joined is history"
            );
            handed += 1;
        }
    }
    assert!(handed > 0, "the apps here are handed the issue");
    assert!(
        std::iter::from_fn(|| window.try_recv().ok()).any(|write| {
            matches!(write.message.as_ref(), NeighbourMsg::AppDocument { app_id, .. } if app_id == APP)
        }),
        "a window opened before the keys arrived hears the newly readable issue"
    );
    member.shutdown().await;
    owner.shutdown().await;
}

#[tokio::test]
async fn retained_store_checkpoint_restores_signed_history_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let created = workspaces.create("Tasks").await.unwrap();
    let workspace = created.workspace;
    // The workspace runs Tasks: its store takes only the kinds an installed app declares.
    install_app(&workspaces, &workspace, APP).await.unwrap();
    let (member_key, member) = member_device(&workspaces, &workspace, &cert, 3).await;
    let document = index_retained_checkpoint(
        &workspaces,
        &workspace,
        created.workspace_id,
        member_key,
        &member,
        &cert,
    )
    .await;
    drop(workspaces);
    server.shutdown().await;

    // Opened as its device, as every device's service is: what it replays of the store it kept
    // is judged as the device it is from the moment it opens.
    let server = test_host_holding_as_member(dir.path(), &key, &cert, keys).await;
    let workspaces = server.workspaces().clone();
    let history = workspaces
        .document_history(&workspace, APP, &document)
        .await
        .unwrap()
        .expect("the writer's checkpoint restores the signed history");
    assert_eq!(history.writes.len(), 1);
    assert_eq!(history.writes[0].author, member.device_public_key);
    assert!(history.writes[0].mutation.is_ok());

    let context = context(&workspace, &cert);
    let records = workspaces.workspace_documents();
    let before_cancel = records.retained(created.workspace_id).await.unwrap();
    let mut watches = workspaces.document_writes();
    a_cancelled_write_keeps_nothing(
        &workspaces,
        &workspace,
        created.workspace_id,
        &context,
        "i-cancelled",
    )
    .await;
    assert!(
        std::iter::from_fn(|| watches.try_recv().ok()).all(|write| write.app != APP),
        "a cancelled write wakes no follower of its app"
    );
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        Some(Value::Text("First".into()))
    );
    assert_eq!(
        records.retained(created.workspace_id).await.unwrap(),
        before_cancel,
        "a cancelled write leaves retained history untouched"
    );

    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            edit_signed_issue("i-1", "Edited"),
        ))
        .await
        .unwrap();
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        Some(Value::Text("Edited".into()))
    );
    drop(workspaces);
    server.shutdown().await;
}

/// A write this device cannot seal, the group of its readers not having let it in yet, is
/// refused, and nothing of it stays readable: the app never shows what no member will receive.
/// Once the keys are here, the same write goes through.
#[tokio::test]
async fn a_write_this_device_cannot_send_is_not_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let created = workspaces.create("Tasks").await.unwrap();
    let workspace = created.workspace;
    // The workspace runs the app whose record is written, so the store declares its kind.
    runs_app(&workspaces, &workspace, APP).await.unwrap();
    let context = context(&workspace, &cert);
    // Not let into the readers' group, the device cannot open it to write.
    keys.hold_nothing();
    let put = |title: &str, invocation: &str| Command::Put {
        kind: KIND.to_owned(),
        id: "i-1".to_owned(),
        resource: Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields: BTreeMap::from([("title".to_owned(), Cell::One(Value::Text(title.into())))]),
            read: None,
        },
        stamp: Stamp {
            verb: "$create".to_owned(),
            invoker: "ada".to_owned(),
            invocation: invocation.to_owned(),
            ..Stamp::default()
        },
    };

    let mut watches = workspaces.document_writes();
    let error = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            put("Unsent", "i1"),
        ))
        .await
        .expect_err("no keys of the readers are here yet");
    assert_eq!(error, "this channel has no keys yet");
    assert!(
        std::iter::from_fn(|| watches.try_recv().ok()).all(|write| write.app != APP),
        "a write this device cannot seal wakes no follower of its app"
    );
    assert!(
        title_through_service(&workspaces, &context, "i-1")
            .await
            .is_none(),
        "the refused write is not read back"
    );
    drop(workspaces);
    server.shutdown().await;

    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert,
        signer: Arc::new(key),
    }));
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        None,
        "a refused first write must not leave a readable row on disk"
    );
    let retained = workspaces
        .workspace_documents()
        .retained(created.workspace_id)
        .await
        .unwrap();
    assert!(
        !retained.iter().any(|frame| matches!(
            NeighbourMsg::decode(&frame.body),
            Ok(NeighbourMsg::AppDocument { app_id, document_id, .. })
                if app_id == APP && collab_types::is_store_document(&document_id)
        )),
        "the refusal must not leave a retained frame"
    );

    let_in(&keys, &workspace).await;
    // The restarted workspace runs the app whose record is written, so the store declares its kind.
    runs_app(&workspaces, &workspace, APP).await.unwrap();
    workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            context.clone(),
            put("Sent", "i2"),
        ))
        .await
        .unwrap();
    assert_eq!(
        title_through_service(&workspaces, &context, "i-1").await,
        Some(Value::Text("Sent".into())),
        "with the keys here, the write goes through"
    );
    drop(workspaces);
    server.shutdown().await;
}

/// Let the device holding `keys` into `workspace`'s every-member group, as the group lets a
/// device in: the keys another device of the group opened handed to it.
async fn let_in(keys: &TestGroupKeys, workspace: &str) {
    use tilo_workspace_service::workspaces::GroupKeys as _;
    let group = TestGroupKeys::default();
    group
        .group_keys(workspace, collab_types::EVERY_MEMBER, true)
        .await
        .expect("the group takes part")
        .expect("the group opens");
    keys.hand_every_member_of(&group, workspace);
}

/// A workspace holding `tasks` tasks of `APP`'s record: the server, the directory it keeps the
/// workspace in, the workspaces, the workspace's id and the person whose device holds it.
async fn workspace_of_tasks(
    tasks: usize,
) -> (TestHost, tempfile::TempDir, Workspaces, String, String) {
    // The server keeps the workspace's documents there: the directory lives as long as the
    // caller keeps it.
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, keys).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let created = workspaces.create("Tasks").await.unwrap();
    let workspace = created.workspace;
    let mut writer = Writer::for_member(&workspaces, &workspace, key.clone(), &cert).await;
    for at in 0..tasks {
        writer
            .put(
                &workspaces,
                &workspace,
                &format!("t-{at}"),
                &format!("Task {at}"),
            )
            .await;
    }
    let person = hex::encode(cert.user_public_key);
    (server, dir, workspaces, workspace, person)
}

/// A page of a record answers while the workspace's own lock is held, as a write holds it while
/// it waits for this device's keys or for a link: a record's reads take the store the workspace
/// reads through without its lock, so one write in flight never stops the pages an app reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_page_read_answers_while_a_write_holds_the_workspace() {
    let (server, _dir, workspaces, workspace, person) = workspace_of_tasks(40).await;
    let route = super::record_route(&workspace, APP);
    let listed = workspaces
        .record_page(&workspace, &route, &person, &CatalogueQuery::default())
        .expect("the record publishes a page")
        .rows
        .len();
    assert!(listed >= 40, "the record lists every task: {listed}");
    // The lock a write holds from the moment it is drafted until its change is kept.
    let held = workspaces.hold_workspace(&workspace).await.unwrap();
    let (answered, page) = std::sync::mpsc::channel();
    let reader = workspaces.clone();
    let (workspace, route, person) = (workspace.clone(), route.clone(), person.clone());
    std::thread::spawn(move || {
        let page = reader.record_page(&workspace, &route, &person, &CatalogueQuery::default());
        let _ = answered.send(page.map(|page| page.rows.len()));
    });
    let read = page.recv_timeout(std::time::Duration::from_secs(5));
    drop(held);
    assert_eq!(
        read.expect("a page of the record answers while the workspace's lock is held"),
        Some(listed),
        "the page read lists every task"
    );
    drop(workspaces);
    server.shutdown().await;
}

/// A page of a record answers while the record's index reads every resource of it: the pass and
/// the page read share the workspace's one store a command at a time, never whole passes, so a
/// page answers within a bound a pass over the whole record cannot set.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn page_reads_answer_while_the_records_index_reads_it() {
    let (server, _dir, workspaces, workspace, person) = workspace_of_tasks(400).await;
    let route = super::record_route(&workspace, APP);
    // What one page costs with nothing else reading the record.
    let mut quiet = Vec::new();
    for _ in 0..5 {
        let started = std::time::Instant::now();
        workspaces
            .record_page(&workspace, &route, &person, &CatalogueQuery::default())
            .expect("the record publishes a page");
        quiet.push(started.elapsed());
    }
    quiet.sort();
    let quiet = quiet[quiet.len() / 2];
    // The index's pass over every resource of the record, over and over, beside the pages.
    let indexing = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let passes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let indexer = {
        let workspaces = workspaces.clone();
        let (workspace, person) = (workspace.clone(), person.clone());
        let indexing = Arc::clone(&indexing);
        let passes = Arc::clone(&passes);
        std::thread::spawn(move || {
            while indexing.load(std::sync::atomic::Ordering::Relaxed) {
                workspaces
                    .record_entries(&workspace, APP, None, &person)
                    .expect("the record's entries read");
                passes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        })
    };
    let mut took = Vec::new();
    for _ in 0..20 {
        let started = std::time::Instant::now();
        workspaces
            .record_page(&workspace, &route, &person, &CatalogueQuery::default())
            .expect("the record publishes a page");
        took.push(started.elapsed());
    }
    indexing.store(false, std::sync::atomic::Ordering::Relaxed);
    indexer.join().unwrap();
    assert!(
        passes.load(std::sync::atomic::Ordering::Relaxed) > 0,
        "the index read the record while the pages were read"
    );
    let slowest = took.iter().max().copied().unwrap_or_default();
    println!(
        "a page read: {:?} quiet, {:?} slowest beside the index; {} passes",
        quiet,
        slowest,
        passes.load(std::sync::atomic::Ordering::Relaxed)
    );
    // Every page answers in the time one page takes, plus what one command of the pass may hold
    // the store for: a page never waits for a pass to finish.
    assert!(
        slowest <= quiet * 20 + std::time::Duration::from_millis(100),
        "a page read waits for the index's pass: {slowest:?} beside a quiet {quiet:?}"
    );
    drop(workspaces);
    server.shutdown().await;
}

/// A run admitted while its person is an Editor writes as them, and once the owner makes them a
/// Viewer the same open run's next write is refused: the workspace decides each write by the role
/// its person holds when it is made, never by the one the run started with.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_open_runs_next_write_is_refused_once_its_person_is_made_a_viewer() {
    use tilo_actions::remote::Caller;
    use tilo_server_protocol::workspaces::Role;
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let workspace = workspaces.create("Tasks").await.unwrap().workspace;
    runs_app(&workspaces, &workspace, APP).await.unwrap();
    let route = super::record_route(&workspace, APP);
    let _ = workspaces.own_route_keys(&route, true).await.unwrap();
    let (editor_key, editor) = guest_device();
    tilo_workspace_service::workspaces::fixtures::entry_join_as(
        &workspaces,
        &cert,
        &workspace,
        (&editor_key, &editor),
        63,
        Role::Editor,
    )
    .await;
    // The run: one execution of the editor's, whose every write the view carries as theirs.
    let run = Caller::authenticated(editor.user_public_key, editor.device_public_key)
        .in_workspace(&workspace)
        .in_new_execution();
    let device = context(&workspace, &cert);
    let write = |id: &str, title: &str| {
        workspaces.resource_command(tilo_app_host::services::Decided::by_the_test_device(
            ResourceRequestContext::authenticated(APP, &workspace, device.caller().clone())
                .opened_for(Some(run.clone())),
            viewed_put(
                (&workspace, APP),
                (KIND, id, title),
                "$create",
                Some((&editor_key, &editor)),
            ),
        ))
    };
    write("i-1", "Before")
        .await
        .expect("the run writes while its person is an editor");

    workspaces
        .change(
            &workspace,
            (&cert, rand::random()),
            tilo_action_policy::Change::SetRole {
                person: hex::encode(editor.user_public_key),
                role: Role::Viewer,
            },
        )
        .await
        .unwrap();
    let refused = write("i-2", "After")
        .await
        .expect_err("the demoted person's open run writes nothing more");
    assert!(
        refused.contains("the view's caller may not $create"),
        "the run's person is refused as the viewer they are now: {refused}"
    );
    assert!(
        title_through_service(&workspaces, &device, "i-2")
            .await
            .is_none(),
        "nothing of the refused write is kept"
    );
    drop(workspaces);
    server.shutdown().await;
}

/// A person admitted to `workspace` through its owner `owner`, then made a Viewer: their
/// device's key, which reads the workspace's records and writes none.
async fn viewer(
    workspaces: &Workspaces,
    workspace: &str,
    owner: &tilo_user_identity::DeviceCert,
) -> (SigningKey, tilo_user_identity::DeviceCert) {
    use tilo_server_protocol::workspaces::JoinReply;
    let token = [7_u8; 8];
    let issued = workspaces
        .pre_admit(
            owner,
            tilo_workspace_service::workspaces::PreAdmitRequest {
                request_id: [7; 32],
                grant: tilo_workspace_service::workspaces::fixtures::signed_pre_admission(
                    workspace, &token,
                ),
                recipient_user_public_key: None,
                inviter_name: None,
            },
        )
        .await
        .unwrap();
    let (key, cert) = guest_device();
    let reply = workspaces
        .admit_proven(
            issued.signed_invitation,
            (cert.clone(), &key),
            rand::random(),
            "Viv",
            Some(token.as_slice()),
        )
        .await;
    assert!(matches!(reply, JoinReply::Admitted { .. }), "{reply:?}");
    workspaces
        .change(
            workspace,
            (owner, rand::random()),
            tilo_action_policy::Change::SetRole {
                person: hex::encode(cert.user_public_key),
                role: tilo_server_protocol::workspaces::Role::Viewer,
            },
        )
        .await
        .unwrap();
    (key, cert)
}

/// The checkpoints the workspace's store holds of `document`, by name.
async fn checkpoints(workspaces: &Workspaces, workspace: &str, document: &str) -> Vec<String> {
    let bytes = workspaces
        .resource_document(workspace, APP, document)
        .await
        .unwrap()
        .expect("the store holds the document");
    let mut store = Store::new(workspace);
    store.load(document, &bytes).unwrap();
    store
        .document(document)
        .unwrap()
        .get_changes(&[])
        .into_iter()
        .filter_map(|change| Stamp::of(&change))
        .filter(|stamp| stamp.verb == Stamp::CHECKPOINT_VERB)
        .filter_map(|stamp| stamp.args.first()?.as_str().map(str::to_owned))
        .collect()
}

/// A checkpoint writes nothing, yet it is a write of the document it names: a Viewer's is refused
/// by the workspace's own write check, as any write of theirs is, and an editor's is taken.
#[tokio::test]
async fn a_viewers_checkpoint_is_refused_by_the_workspaces_write_check() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    let workspace = workspaces.create("Tasks").await.unwrap().workspace;
    // The workspace runs Tasks: its store takes only the kinds an installed app declares.
    install_app(&workspaces, &workspace, APP).await.unwrap();
    let (editor_key, editor_cert) = member_device(&workspaces, &workspace, &cert, 3).await;
    let mut editor = Writer::for_member(&workspaces, &workspace, editor_key, &editor_cert).await;
    let fields = BTreeMap::from([("title".to_owned(), Cell::One(Value::Text("First".into())))]);
    let document = editor
        .put_fields(&workspaces, &workspace, "i-1", fields)
        .await;

    // The viewer's device holds the document as the editor wrote it, and names a version of it.
    let (viewer_key, viewer_cert) = viewer(&workspaces, &workspace, &cert).await;
    let mut reader = Writer::for_member(&workspaces, &workspace, viewer_key, &viewer_cert).await;
    let held = editor.store.document(&document).unwrap().save();
    reader.store.load(&document, &held).unwrap();
    reader.seq = 1;
    let answered = reader
        .checkpoint(&workspaces, &workspace, "i-1", "Viv's")
        .await;
    assert!(
        checkpoints(&workspaces, &workspace, &document)
            .await
            .is_empty(),
        "a Viewer may not write the document, a version's name included: {answered:?}"
    );

    editor
        .checkpoint(&workspaces, &workspace, "i-1", "Reviewed")
        .await
        .unwrap();
    assert_eq!(
        checkpoints(&workspaces, &workspace, &document).await,
        ["Reviewed"],
        "an editor's checkpoint is taken"
    );
    drop(workspaces);
    server.shutdown().await;
}

/// The history marks the workspace's store holds of `document`, by verb and the name each says.
async fn marks(workspaces: &Workspaces, workspace: &str, document: &str) -> Vec<(String, String)> {
    let bytes = workspaces
        .resource_document(workspace, APP, document)
        .await
        .unwrap()
        .expect("the store holds the document");
    let mut store = Store::new(workspace);
    store.load(document, &bytes).unwrap();
    store
        .document(document)
        .unwrap()
        .get_changes(&[])
        .into_iter()
        .filter_map(|change| Stamp::of(&change))
        .filter(|stamp| tilo_resource_store::HISTORY_VERBS.contains(&stamp.verb.as_str()))
        .map(|stamp| {
            let name = stamp
                .args
                .first()
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned();
            (stamp.verb, name)
        })
        .collect()
}

/// A history mark is its author's: a device writing a checkpoint, a describe or a link stamped
/// as another person is refused, while the same mark stamped as its own person is taken. The
/// marks write nothing, so this is the only author check they have.
#[tokio::test]
async fn a_history_mark_naming_another_person_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    let workspace = workspaces.create("Tasks").await.unwrap().workspace;
    // The workspace runs Tasks: its store takes only the kinds an installed app declares.
    install_app(&workspaces, &workspace, APP).await.unwrap();
    let (member_key, member) = member_device(&workspaces, &workspace, &cert, 3).await;
    let mut writer = Writer::for_member(&workspaces, &workspace, member_key, &member).await;
    let fields = BTreeMap::from([("title".to_owned(), Cell::One(Value::Text("First".into())))]);
    let document = writer
        .put_fields(&workspaces, &workspace, "i-1", fields)
        .await;
    let against = tilo_member_types::PersonId::from_root([9; 32]);
    let own = tilo_member_types::PersonId::from_root(member.user_public_key);
    for verb in ["checkpoint", "describe", "link"] {
        // Each attempt starts from the document the workspace kept, never from the writer's own
        // copy: a mark built on the one the workspace refused could be refused for that alone.
        let kept = workspaces
            .resource_document(&workspace, APP, &document)
            .await
            .unwrap()
            .expect("the store holds the document");
        writer.store = Store::new(workspace.as_str());
        writer.store.load(&document, &kept).unwrap();
        let _ = writer
            .mark(
                &workspaces,
                &workspace,
                "i-1",
                verb,
                "Forged",
                Some(&against),
            )
            .await;
        assert!(
            !marks(&workspaces, &workspace, &document)
                .await
                .iter()
                .any(|(written, name)| written == verb && name == "Forged"),
            "a {verb} naming another person is refused"
        );
        let kept = workspaces
            .resource_document(&workspace, APP, &document)
            .await
            .unwrap()
            .expect("the store holds the document");
        writer.store = Store::new(workspace.as_str());
        writer.store.load(&document, &kept).unwrap();
        writer
            .mark(&workspaces, &workspace, "i-1", verb, "Mine", Some(&own))
            .await
            .unwrap_or_else(|error| panic!("a {verb} naming its own person is taken: {error}"));
        assert!(
            marks(&workspaces, &workspace, &document)
                .await
                .iter()
                .any(|(written, name)| written == verb && name == "Mine"),
            "a {verb} naming its own person is taken"
        );
    }
    drop(workspaces);
    server.shutdown().await;
}
// The kind a person's own state of an app's windows is kept as: each app's process keeps its
// own resources of it, whose placements are the store's one document of the kind.
const PERSONAL: &str = "tilolang.personal";

// USER REQUIREMENT: two processes of one app on one device (a window, and the process that runs
// its actions with no window) keep every change both make of one resource.
#[tokio::test]
async fn two_processes_of_one_app_keep_every_change_of_one_resource() {
    use collab_types::store::wire::Edit;
    use serde_json::json;
    use tilo_resource_store::Stamp;

    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let workspace = workspaces.create("Two processes").await.unwrap().workspace;
    let app = "so.tilo.pdf-viewer";
    // The state's kind as the app's package declares it: read by its author alone, written
    // under the verb keeping a view's state. An app's own process founds records only of a kind
    // its own surface declares, in a workspace that runs the app.
    let surface = serde_json::json!({
        "format": 2,
        "resources": [{
            "kind": PERSONAL,
            "label": "Your place in the app",
            "version": 1,
            "readers": {"author": {}},
            "verbs": [{
                "id": "view-state",
                "kind": "undoable",
                "label": "Keep a view's state",
                "writes": ["record"],
            }],
        }],
    });
    let surface = collab_types::surface::canonical_json(&surface.to_string()).expect("a surface");
    declare_app(&server, app, surface.as_bytes());
    install_app_rooted(&workspaces, &workspace, app)
        .await
        .unwrap_or_else(|error| panic!("{app} is installed: {error}"));
    // The app's own process on the device, each on its connection.
    let process = |connection: u64| {
        let caller = tilo_actions::remote::Caller::authenticated(
            cert.user_public_key,
            cert.device_public_key,
        )
        .in_workspace(workspace.clone());
        ResourceRequestContext::authenticated(app, workspace.clone(), caller.clone())
            .of_app_process()
            .on_connection(connection)
            .deciding_with(std::sync::Arc::new(Allowing), caller.through_app(app))
    };
    let (window, actions) = (process(1), process(2));
    // A write of the person's own state names the app that made it and the person it acted for,
    // as the app's process writes it.
    let person = tilo_member_types::PersonId::from_root(cert.user_public_key).to_string();
    let stamp = |verb: &str, invocation: &str| {
        let acting = tilo_actions::Acting::by_app(app)
            .acting_for(tilo_actions::Acting::person(person.clone()));
        Stamp {
            verb: verb.to_owned(),
            invoker: Stamp::by(&acting.by),
            acted_for: Some(person.clone()),
            invocation: invocation.to_owned(),
            ..Stamp::default()
        }
    };
    // The state is the resource made the first time, then an entry of its map: two processes
    // open at once and both write the one resource.
    let keep = |view: &str| {
        Command::Batch(vec![
            Command::Put {
                kind: PERSONAL.to_owned(),
                id: "so.tilo.pdf-viewer@ada".to_owned(),
                resource: Resource::default(),
                stamp: stamp("view-state", &format!("make-{view}")),
            },
            Command::Edit {
                kind: PERSONAL.to_owned(),
                id: "so.tilo.pdf-viewer@ada".to_owned(),
                edits: vec![Edit::MapPut {
                    field: "views".to_owned(),
                    key: view.to_owned(),
                    value: json!(true),
                }],
                stamp: stamp("view-state", &format!("view-{view}")),
            },
        ])
    };
    let (first, second) = tokio::join!(
        decided(&window, keep("window")),
        decided(&actions, keep("actions")),
    );
    let first = first.unwrap_or_else(|error| panic!("the window's state is decided: {error}"));
    let second = second.unwrap_or_else(|error| panic!("the actions' state is decided: {error}"));
    workspaces
        .resource_command(first)
        .await
        .unwrap_or_else(|error| panic!("the window's state is kept: {error}"));
    workspaces
        .resource_command(second)
        .await
        .unwrap_or_else(|error| panic!("the actions' state is kept: {error}"));
    let held = workspaces
        .resource_command(
            decided(
                &window,
                Command::Content {
                    kind: PERSONAL.to_owned(),
                    id: "so.tilo.pdf-viewer@ada".to_owned(),
                },
            )
            .await
            .unwrap(),
        )
        .await
        .unwrap();
    let Reply::Content(Some(content)) = held else {
        panic!("the state reads back: {held:?}");
    };
    assert_eq!(
        content["views"]["window"],
        json!(true),
        "the window's entry reads back: {content}"
    );
    assert_eq!(
        content["views"]["actions"],
        json!(true),
        "the actions' entry reads back: {content}"
    );
    drop(workspaces);
    server.shutdown().await;
}

// USER REQUIREMENT: the apps' processes on one device keep the host's own state of their own
// apps in the one store document of the kind: each app's write is decided in its own tree,
// whatever app the document's route was first made under.
#[tokio::test]
async fn two_apps_keep_each_its_state_in_one_shared_document() {
    use serde_json::json;
    use tilo_resource_store::Stamp;

    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let workspace = workspaces.create("Shared state").await.unwrap().workspace;
    let (pdf, word) = ("so.tilo.pdf-viewer", "so.tilo.word-processor");
    let surface = serde_json::json!({
        "format": 2,
        "resources": [{
            "kind": PERSONAL,
            "label": "Your place in the app",
            "version": 1,
            "readers": {"author": {}},
            "verbs": [{
                "id": "view-state",
                "kind": "undoable",
                "label": "Keep a view's state",
                "writes": ["record"],
            }],
        }],
    });
    let surface = collab_types::surface::canonical_json(&surface.to_string()).expect("a surface");
    for app in [pdf, word] {
        declare_app(&server, app, surface.as_bytes());
        install_app_rooted(&workspaces, &workspace, app)
            .await
            .unwrap_or_else(|error| panic!("{app} is installed: {error}"));
    }
    let process = |app: &str| {
        let caller = tilo_actions::remote::Caller::authenticated(
            cert.user_public_key,
            cert.device_public_key,
        )
        .in_workspace(workspace.clone());
        ResourceRequestContext::authenticated(app, workspace.clone(), caller.clone())
            .of_app_process()
            .deciding_with(std::sync::Arc::new(Allowing), caller.through_app(app))
    };
    let (theirs, ours) = (process(pdf), process(word));
    let person = tilo_member_types::PersonId::from_root(cert.user_public_key).to_string();
    let stamp = |app: &str, invocation: &str| {
        let acting = tilo_actions::Acting::by_app(app)
            .acting_for(tilo_actions::Acting::person(person.clone()));
        Stamp {
            verb: "view-state".to_owned(),
            invoker: Stamp::by(&acting.by),
            acted_for: Some(person.clone()),
            invocation: invocation.to_owned(),
            ..Stamp::default()
        }
    };
    let record = |app: &str| format!("{app}@ada");
    let keep = |app: &str| {
        Command::Batch(vec![
            Command::Put {
                kind: PERSONAL.to_owned(),
                id: record(app),
                resource: Resource::default(),
                stamp: stamp(app, &format!("make-{app}")),
            },
            Command::Edit {
                kind: PERSONAL.to_owned(),
                id: record(app),
                edits: vec![collab_types::store::wire::Edit::MapPut {
                    field: "views".to_owned(),
                    key: "start".to_owned(),
                    value: json!(true),
                }],
                stamp: stamp(app, &format!("view-{app}")),
            },
        ])
    };
    // The app that writes first makes the document's route; the other writes it after, and both
    // keep what each wrote.
    let theirs_write = decided(&theirs, keep(pdf))
        .await
        .unwrap_or_else(|error| panic!("{pdf}'s state is decided: {error}"));
    workspaces
        .resource_command(theirs_write)
        .await
        .unwrap_or_else(|error| panic!("{pdf} keeps its state: {error}"));
    let ours_write = decided(&ours, keep(word))
        .await
        .unwrap_or_else(|error| panic!("{word}'s state is decided: {error}"));
    workspaces
        .resource_command(ours_write)
        .await
        .unwrap_or_else(|error| panic!("{word} keeps its state: {error}"));
    for (app, view) in [(pdf, &&theirs), (word, &&ours)] {
        let held = workspaces
            .resource_command(
                decided(
                    view,
                    Command::Content {
                        kind: PERSONAL.to_owned(),
                        id: record(app),
                    },
                )
                .await
                .unwrap(),
            )
            .await
            .unwrap();
        let Reply::Content(Some(content)) = held else {
            panic!("{app}'s state reads back: {held:?}");
        };
        assert_eq!(
            content["views"]["start"],
            json!(true),
            "{app}'s state reads back: {content}"
        );
    }
    drop(workspaces);
    server.shutdown().await;
}

/// The store port an app's process holds, carrying each command into the workspace as `context`,
/// the process's own view, decides it: what tilolang's own writers write through.
struct Through {
    context: ResourceRequestContext,
    workspaces: Workspaces,
}

impl tilo_resource_store::Port for Through {
    fn command(&self, command: Command) -> Result<Reply, String> {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                let decided = self
                    .context
                    .clone()
                    .decide(command)
                    .await
                    .map_err(|refusal| refusal.to_string())?;
                self.workspaces.resource_command(decided).await
            })
        })
    }
}

// USER REQUIREMENT: an app's own process writes the records of the kinds its surface declares or
// imports, and no other app's: a store document holds the placements of many apps' kinds, so a
// write aimed at another app's kind there is refused. A person acting through an app writes the
// kinds it declares as their own write, under the app's attribution; the app acting by itself
// with no grant naming it writes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_writes_no_kind_of_another() {
    use serde_json::json;
    use tilo_resource_store::Stamp;

    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let workspace = workspaces.create("Two apps").await.unwrap().workspace;
    let (pdf, word) = ("so.tilo.pdf-viewer", "so.tilo.word-processor");
    let page = "tl.so.tilo.pdf-viewer.Page";
    // Each app's package declares its own kinds, the host's own state every app keeps, and the
    // kinds of other apps it imports. The page is one the whole workspace reads (no readers
    // rule), so the app that imports it writes it as itself.
    let surface = |kinds: &[&str], reads: &[&str]| {
        let resources: Vec<_> = kinds
            .iter()
            .map(|kind| {
                let mut resource = json!({
                    "kind": kind,
                    "label": kind,
                    "version": 1,
                    "verbs": [{
                        "id": "view-state",
                        "kind": "undoable",
                        "label": "Keep a view's state",
                        "writes": ["record"],
                    }],
                });
                if *kind != page {
                    resource["readers"] = json!({"author": {}});
                }
                resource
            })
            .collect();
        let surface = json!({"format": 2, "resources": resources, "reads": reads});
        collab_types::surface::canonical_json(&surface.to_string()).expect("a surface")
    };
    let reader = "so.tilo.lang.today";
    declare_app(&server, pdf, surface(&[PERSONAL, page], &[]).as_bytes());
    declare_app(&server, word, surface(&[PERSONAL], &[]).as_bytes());
    declare_app(&server, reader, surface(&[PERSONAL], &[page]).as_bytes());
    for app in [pdf, word, reader] {
        install_app_rooted(&workspaces, &workspace, app)
            .await
            .unwrap_or_else(|error| panic!("{app} is installed: {error}"));
    }
    // A route of the app's process on this device, as both transports build it: its caller, and
    // the kinds its signed surface lets it write. The reader that decides the caller's grants is
    // the device's record reader, whose own decision this test does not exercise.
    let process = |app: &str, kinds: &[&str]| {
        let caller = tilo_actions::remote::Caller::authenticated(
            cert.user_public_key,
            cert.device_public_key,
        )
        .in_workspace(workspace.clone());
        ResourceRequestContext::authenticated(app, workspace.clone(), caller.clone())
            .of_app_process()
            .writing_kinds(kinds.iter().map(|kind| (*kind).to_owned()))
            .deciding_with(std::sync::Arc::new(Allowing), caller.through_app(app))
    };
    let (theirs, ours) = (process(pdf, &[PERSONAL, page]), process(word, &[PERSONAL]));
    let reading = process(reader, &[PERSONAL, page]);
    // The device decides an app's kinds before any store is asked: a kind its signed surface
    // neither declares nor imports is refused there, naming the kind and the app.
    let refused_because = |refusal: tilo_actions::remote::ActionCallError| match refusal {
        tilo_actions::remote::ActionCallError::Refused { reason }
        | tilo_actions::remote::ActionCallError::Unavailable { reason } => reason,
        other => other.to_string(),
    };
    let person = tilo_member_types::PersonId::from_root(cert.user_public_key).to_string();
    let stamp = |app: &str, invocation: &str| {
        let acting = tilo_actions::Acting::by_app(app)
            .acting_for(tilo_actions::Acting::person(person.clone()));
        Stamp {
            verb: "view-state".to_owned(),
            invoker: Stamp::by(&acting.by),
            acted_for: Some(person.clone()),
            invocation: invocation.to_owned(),
            ..Stamp::default()
        }
    };
    // A page is the workspace's to read, so an app's own process writes it as itself: only a
    // kind its author alone reads is written for a person.
    let page_record = |app: &str, id: &str| {
        let acting = tilo_actions::Acting::by_app(app);
        Command::Put {
            kind: page.to_owned(),
            id: id.to_owned(),
            resource: Resource {
                readers: "*".to_owned(),
                ..Resource::default()
            },
            stamp: Stamp {
                verb: "view-state".to_owned(),
                invoker: Stamp::by(&acting.by),
                invocation: format!("page-{id}"),
                ..Stamp::default()
            },
        }
    };
    // The app that declares the kind keeps its record.
    let own = theirs
        .clone()
        .decide(page_record(pdf, "p-1"))
        .await
        .unwrap_or_else(|refusal| {
            panic!("{pdf} writes its own kind: {}", refused_because(refusal))
        });
    workspaces
        .resource_command(own)
        .await
        .unwrap_or_else(|error| panic!("{pdf} keeps its own page: {error}"));
    // Another app's process may not write that kind: neither its record nor a new one of it.
    let kept = refused_because(
        ours.clone()
            .decide(page_record(word, "p-1"))
            .await
            .expect_err("another app overwrites no record of it"),
    );
    assert!(
        kept.contains(page) && kept.contains(word),
        "the refusal names the kind and the app: {kept}"
    );
    let made = ours.clone().decide(page_record(word, "p-2")).await;
    assert!(
        made.is_err(),
        "another app founds no record of it either: {made:?}"
    );
    // A kind an app imports is its own to write: it declares the join, and the workspace runs it.
    let imported = reading
        .clone()
        .decide(page_record(reader, "p-3"))
        .await
        .unwrap_or_else(|refusal| panic!("{reader} imports {page}: {}", refused_because(refusal)));
    workspaces
        .resource_command(imported)
        .await
        .unwrap_or_else(|error| panic!("{reader} imports {page} and writes it: {error}"));
    // The host's own state is every app's to keep.
    let personal = Command::Put {
        kind: PERSONAL.to_owned(),
        id: "so.tilo.word-processor@ada".to_owned(),
        resource: Resource::default(),
        stamp: stamp(word, "personal"),
    };
    let personal = ours
        .clone()
        .decide(personal)
        .await
        .unwrap_or_else(|refusal| {
            panic!("{word} keeps its own kind: {}", refused_because(refusal))
        });
    workspaces
        .resource_command(personal)
        .await
        .unwrap_or_else(|error| panic!("{word} keeps its own state: {error}"));
    // A real view-state write: the scroll position a person left in Writer's window, kept as
    // tilolang keeps every view's state, by the app's process writing for the person. It lands,
    // and the kept version says the app wrote it for them.
    let scroll = tilolang_tilo::personal::Keep::View {
        person: person.clone(),
        window: "1/document".to_owned(),
        state: "scroll".to_owned(),
        value: json!(420),
    };
    tilolang_tilo::personal::keep(
        &Through {
            context: ours.clone(),
            workspaces: workspaces.clone(),
        },
        word,
        &person,
        &[scroll],
    )
    .unwrap_or_else(|error| panic!("{word} keeps where the person scrolled: {error}"));
    let kept = tilolang_tilo::personal::id_of(word, &person);
    let Reply::Content(Some(content)) = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            ResourceRequestContext::authenticated(word, workspace.clone(), ours.caller().clone()),
            Command::Content {
                kind: PERSONAL.to_owned(),
                id: kept.clone(),
            },
        ))
        .await
        .unwrap()
    else {
        panic!("the person's state of {word} reads back");
    };
    assert_eq!(
        content["views"][r#"["1/document","scroll"]"#],
        json!(420),
        "the scroll position reads back: {content}"
    );
    let Reply::Versions(versions) = workspaces
        .resource_command(tilo_app_host::services::Decided::by_the_test_device(
            ResourceRequestContext::authenticated(word, workspace.clone(), ours.caller().clone()),
            Command::Versions {
                kind: PERSONAL.to_owned(),
                id: kept,
            },
        ))
        .await
        .unwrap()
    else {
        panic!("the person's state of {word} has versions");
    };
    let last = versions
        .last()
        .and_then(|version| version.stamp.clone())
        .expect("the scroll is a kept version");
    assert_eq!(
        (last.verb.as_str(), last.acted_for.as_deref()),
        ("view-state", Some(person.as_str())),
        "the scroll is kept as a view's state, for the person: {last:?}"
    );
    assert_eq!(
        last.invoked_by(),
        Some(tilo_member_types::Actor::App(
            tilo_member_types::AppId::new(word)
        )),
        "the app's process wrote it, for the person: {last:?}"
    );
    // A person acting through the app writes the kinds the app declares as their own write: the
    // person's grants decide it, in the app's tree, and the row names the person, not the app.
    // The person's call names exactly the action it carries: the view-state step of the app's
    // personal kind, in the app's tree. A signed call grants nothing beyond it.
    let signed_call = |provider: &str| {
        let invocation = uuid::Uuid::new_v4().to_string();
        let mut request = tilo_actions::remote::InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId(uuid::Uuid::parse_str(&invocation).unwrap()),
            target: tilo_actions::remote::RemoteActionTarget {
                provider: provider.to_owned(),
                address: tilo_actions::ActionAddress::new(PERSONAL, "view-state"),
            },
            argument: tilo_actions::remote::InvokeArgument::Json(serde_json::Map::new()),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        request.signed = Some(Box::new(
            tilo_server_protocol::invocation::sign_invocation_now(
                &workspace,
                &request,
                &cert,
                &key,
                tilo_clock::unix_now_ns(),
            )
            .expect("the person's invocation is signed"),
        ));
        (
            invocation,
            Box::new(
                tilo_actions::remote::SignedCall::of(&request)
                    .expect("a signed request is the call"),
            ),
        )
    };
    let as_the_person = |id: &str, provider: &str| {
        let (invocation, signed) = signed_call(provider);
        Command::Put {
            kind: PERSONAL.to_owned(),
            id: id.to_owned(),
            resource: Resource::default(),
            stamp: Stamp {
                verb: "view-state".to_owned(),
                invoker: Stamp::by(&tilo_actions::Actor::Member(
                    tilo_actions::MemberId::person(person.clone()),
                )),
                acted_for: Some(person.clone()),
                invocation,
                signed: Some(signed),
                ..Stamp::default()
            },
        }
    };
    // The view the device opens for the person in the app's window: the write is theirs, made
    // through the app, so their grants decide it.
    let person_view =
        ResourceRequestContext::authenticated(word, workspace.clone(), ours.caller().clone())
            .opened_for(Some(ours.caller().clone().in_workspace(&workspace)))
            .deciding_with(
                std::sync::Arc::new(Allowing),
                ours.caller().clone().through_app(word),
            );
    let of_the_person = person_view
        .clone()
        .decide(as_the_person("so.tilo.word-processor@grace", word))
        .await
        .unwrap_or_else(|refusal| {
            panic!(
                "{word}: the person's write is its kind: {}",
                refused_because(refusal)
            )
        });
    workspaces
        .resource_command(of_the_person)
        .await
        .unwrap_or_else(|error| panic!("{word}: the person's write through it is kept: {error}"));
    let made = made_by(
        &workspaces,
        &ours,
        (word, PERSONAL, "so.tilo.word-processor@grace"),
    )
    .await;
    assert_eq!(
        made.last().cloned().flatten(),
        Some(tilo_actions::Actor::Member(tilo_actions::MemberId::person(
            person.clone()
        ))),
        "the row names the person the write was made for, not the app: {made:?}"
    );
    // A call the person signed for another app's view state carries no write of this app's: the
    // authority it carries is for the action it names, in the app it names. The write is to a
    // record not yet kept, so it is a change to check rather than the same content again.
    let elsewhere = match person_view
        .clone()
        .decide(as_the_person("so.tilo.word-processor@hal", pdf))
        .await
    {
        Ok(decided) => workspaces.resource_command(decided).await.map(drop),
        Err(refusal) => Err(refused_because(refusal)),
    };
    let refused = elsewhere.expect_err(&format!(
        "a call for {pdf}'s view state writes nothing of {word}'s"
    ));
    assert!(
        refused.contains("names another action"),
        "refused as outside the call it carries: {refused}"
    );
    // The same app acting by itself, with its own grant taken back, writes nothing: its writes
    // are no person's and no grant names it.
    tilo_workspace_service::workspaces::fixtures::revoke_grant(
        &workspaces,
        &workspace,
        tilo_action_policy::roles::app_records_grant_id(word),
    )
    .await
    .expect("the app's own grant is taken back");
    let alone = Command::Put {
        kind: PERSONAL.to_owned(),
        id: "so.tilo.word-processor@bo".to_owned(),
        resource: Resource::default(),
        stamp: stamp(word, "by-itself"),
    };
    // Its kind is its own; what it lacks is a grant naming it.
    let alone = ours.clone().decide(alone).await.unwrap_or_else(|refusal| {
        panic!("{word} writes its own kind: {}", refused_because(refusal))
    });
    let by_itself = workspaces.resource_command(alone).await;
    assert!(
        by_itself.is_err(),
        "an app no grant names writes nothing by itself: {by_itself:?}"
    );
    drop(workspaces);
    server.shutdown().await;
}

// USER REQUIREMENT: a kind an app imports only narrows what it may write; it is never a grant on
// its own. An app that imports a kind still needs a grant over the declarer's records before it
// writes one, and the write is refused by the device's change decision, not by the kinds it
// writes — for the app acting by itself and for a person acting through it alike.
#[tokio::test]
async fn importing_a_kind_is_no_grant_over_the_declarer_records() {
    use tilo_actions::remote::Caller;
    use tilo_resource_store::Stamp;

    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let workspace = workspaces.create("Imports").await.unwrap().workspace;
    let (pdf, reader) = ("so.tilo.pdf-viewer", "so.tilo.lang.today");
    let page = "tl.so.tilo.pdf-viewer.Page";
    // The declarer's kind is the workspace's to read; the importing app declares its own state
    // and imports the page.
    let surface = |kinds: &[&str], reads: &[&str]| {
        let resources: Vec<_> = kinds
            .iter()
            .map(|kind| {
                let mut resource = serde_json::json!({
                    "kind": kind,
                    "label": kind,
                    "version": 1,
                    "verbs": [{
                        "id": "view-state",
                        "kind": "undoable",
                        "label": "Keep a view's state",
                        "writes": ["record"],
                    }],
                });
                if *kind != page {
                    resource["readers"] = serde_json::json!({"author": {}});
                }
                resource
            })
            .collect();
        let surface = serde_json::json!({"format": 2, "resources": resources, "reads": reads});
        collab_types::surface::canonical_json(&surface.to_string()).expect("a surface")
    };
    let pdf_surface = surface(&[page], &[]);
    let reader_surface = surface(&[PERSONAL], &[page]);
    declare_app(&server, pdf, pdf_surface.as_bytes());
    declare_app(&server, reader, reader_surface.as_bytes());
    // What each app declares and imports, as this device knows it: the reach a write is decided
    // by before the kinds are looked at.
    collab_types::app_surface::register_package(pdf, pdf_surface.as_bytes());
    collab_types::app_surface::register_package(reader, reader_surface.as_bytes());
    for app in [pdf, reader] {
        install_app_rooted(&workspaces, &workspace, app)
            .await
            .unwrap_or_else(|error| panic!("{app} is installed: {error}"));
    }
    // A viewer of the workspace: a person with no grant over the declarer's records.
    let (viewer_key, viewer) = guest_device();
    tilo_workspace_service::workspaces::fixtures::entry_join_as(
        &workspaces,
        &cert,
        &workspace,
        (&viewer_key, &viewer),
        71,
        tilo_server_protocol::workspaces::Role::Viewer,
    )
    .await;
    let reads: Arc<dyn tilo_actions::remote::ResourceReads> = workspaces.resource_reads();
    // The device's one reader decides each route's caller, whatever the app imports: at the
    // record the write names, as the transports decide one.
    let process = |app: &str, caller: Caller, record: &str| {
        let address = tilo_actions::remote::ResourceAddress {
            workspace: workspace.clone(),
            app: app.to_owned(),
            record: record.to_owned(),
        };
        ResourceRequestContext::authenticated(app, workspace.clone(), caller.clone())
            .of_app_process()
            .decided_at(address)
            .writing_kinds(collab_types::app_surface::Surfaces::process().writes_kinds_of(app))
            .deciding_with(reads.clone(), caller.through_app(app))
    };
    let owned = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .in_workspace(workspace.clone());
    let page_record = |app: &str, id: &str| {
        let acting = tilo_actions::Acting::by_app(app);
        Command::Put {
            kind: page.to_owned(),
            id: id.to_owned(),
            resource: Resource {
                readers: "*".to_owned(),
                ..Resource::default()
            },
            stamp: Stamp {
                verb: "view-state".to_owned(),
                invoker: Stamp::by(&acting.by),
                invocation: format!("page-{id}"),
                ..Stamp::default()
            },
        }
    };
    // The importing app by itself, with no grant over the declarer's records: refused for the
    // change, not for the kind it imports.
    let refused = refused_because(
        process(reader, owned.clone(), "p-2")
            .decide(page_record(reader, "p-2"))
            .await
            .expect_err("an import is no grant"),
    );
    assert!(
        refused.contains("may not change this record"),
        "the refusal is the change decision's: {refused}"
    );
    assert!(
        !refused.contains("declares or imports"),
        "the kinds it imports are not what refused it: {refused}"
    );
    // A person acting through the importing app, without a grant over those records: refused the
    // same way, though the app imports the kind.
    let by_the_viewer = Caller::authenticated(viewer.user_public_key, viewer.device_public_key)
        .in_workspace(workspace.clone());
    let refused = refused_because(
        process(reader, by_the_viewer, "p-3")
            .decide(page_record(reader, "p-3"))
            .await
            .expect_err("an import and no grant"),
    );
    assert!(
        refused.contains("may not change this record"),
        "the person's missing grant is what refused it: {refused}"
    );
    assert!(
        !refused.contains("declares or imports"),
        "the kinds it imports are not what refused it: {refused}"
    );
    // Neither refused write is kept.
    for id in ["p-2", "p-3"] {
        let held = workspaces
            .resource_command(
                decided(
                    &process(pdf, owned.clone(), id),
                    Command::Content {
                        kind: page.to_owned(),
                        id: id.to_owned(),
                    },
                )
                .await
                .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            matches!(held, Reply::Content(None)),
            "{id} was not kept: {held:?}"
        );
    }
    drop(workspaces);
    server.shutdown().await;
}
