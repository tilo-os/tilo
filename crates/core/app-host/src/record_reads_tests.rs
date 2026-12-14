//! A record is read only as the workspace it is in grants its caller: never on another
//! workspace's grants, and where the caller acts for someone, the smaller of the two grants.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test failing is its assertion failing"
)]

use ed25519_dalek::SigningKey;
use tilo_action_policy::{Answer, Grant, Grantee, TreePath, roles};
use tilo_action_types::KindSet;
use tilo_actions::remote::{
    ActionCallError, Caller, CataloguePage, DEVICE_SETTINGS, RemoteActionMessage, ResourceAddress,
    ResourceCopy, ResourceReads, settings_resources,
};
use tilo_user_identity::DeviceCapabilities;

use tilo_workspace_service::workspaces::OwnWorkspaceOffer;
use tilo_workspace_service::workspaces::fixtures::{
    device_cert, entry_join_as, given, hosting_device, record_grants, taken_back, test_host,
};
use tilo_workspace_service::workspaces::providers::Reach;

const NOTES: &str = "tilo.notes";
/// The kind Notes' records here are of: the one the app manifests in these tests declare.
const NOTES_KIND: &str = "tilo.notes.Note";
/// The ordinary note needs a record id so its content document identifies its kind on admission.
const SHARED: &str = "shopping";
/// Someone no workspace here admitted.
const STRANGER: [u8; 32] = [9; 32];

/// `caller`'s read of a note in `workspace`, through the device's one reader.
async fn read(
    workspaces: &tilo_workspace_service::workspaces::Workspaces,
    caller: Caller,
    workspace: &str,
) -> Result<ResourceCopy, ActionCallError> {
    let reads = workspaces.resource_reads();
    let address = ResourceAddress {
        workspace: workspace.to_owned(),
        app: NOTES.to_owned(),
        record: "groceries".to_owned(),
    };
    reads.read(&caller, &address).await
}

fn refused(read: &Result<ResourceCopy, ActionCallError>) -> bool {
    matches!(read, Err(ActionCallError::Refused { .. }))
}

/// What a write decision on a record it may not change is answered: refused, saying why.
fn not_changed(write: &Result<(), ActionCallError>) -> bool {
    matches!(
        write,
        Err(ActionCallError::Refused { reason }) if reason.contains("change this record")
    )
}

/// A grant of `grantee` reading all of `workspace`, given by the person `by` names.
fn reads_all(id: &str, grantee: Grantee, workspace: &str, by: &str) -> Grant {
    Grant::new(
        id,
        grantee,
        TreePath::workspace(workspace),
        KindSet::READ_UNDOABLE,
        Answer::Allow,
        Grantee::person(by),
    )
}

/// The address of the device setting `record` in the person's own workspace `own`.
fn setting(own: &str, record: &str) -> ResourceAddress {
    ResourceAddress {
        workspace: own.to_owned(),
        app: DEVICE_SETTINGS.to_owned(),
        record: record.to_owned(),
    }
}

/// A grant of `grantee` reading all of `workspace` and changing nothing of it.
fn reads_only(id: &str, grantee: Grantee, workspace: &str, by: &str) -> Grant {
    Grant::new(
        id,
        grantee,
        TreePath::workspace(workspace),
        KindSet::READ,
        Answer::Allow,
        Grantee::person(by),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_foreign_workspace_grants_a_stranger_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    workspaces
        .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
        .unwrap();
    let workspace = workspaces.create("Kitchen").await.unwrap().workspace;

    let stranger = Caller::authenticated(STRANGER, [8; 32]).in_workspace(workspace.clone());
    assert!(
        refused(&read(workspaces, stranger, &workspace).await),
        "a device the workspace never admitted reads nothing of it"
    );
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_grant_in_one_workspace_reads_nothing_of_another() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    workspaces
        .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
        .unwrap();
    let granting = workspaces.create("Kitchen").await.unwrap().workspace;
    let other = workspaces.create("Garden").await.unwrap().workspace;
    let person = hex::encode(cert.user_public_key);
    given(
        workspaces,
        &granting,
        &cert,
        vec![reads_all(
            "bot:moderation",
            Grantee::bot("moderation"),
            &granting,
            &person,
        )],
    )
    .await;

    // Run in the kitchen, the bot reads the garden on the garden's grants alone: it has none.
    let bot = Caller::local_bot("moderation").in_workspace(granting.clone());
    assert!(
        refused(&read(workspaces, bot, &other).await),
        "the kitchen's grant reads nothing of the garden"
    );
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_acting_for_someone_reads_no_more_than_they_may() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    workspaces
        .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
        .unwrap();
    let workspace = workspaces.create("Kitchen").await.unwrap().workspace;
    let person = hex::encode(cert.user_public_key);
    given(
        workspaces,
        &workspace,
        &cert,
        vec![reads_all(
            "app:notes",
            Grantee::app(NOTES),
            &workspace,
            &person,
        )],
    )
    .await;

    // Notes may read the whole workspace, but the person it acts for here is no member: the
    // smaller grant, theirs, reads nothing.
    let notes = Caller::local_app(NOTES)
        .acting_for(hex::encode(STRANGER))
        .in_workspace(workspace.clone());
    assert!(
        refused(&read(workspaces, notes, &workspace).await),
        "an app reads no more than the person it acts for"
    );
    server.shutdown().await;
}

fn document(read: &Result<ResourceCopy, ActionCallError>) -> bool {
    matches!(read, Ok(ResourceCopy::Document(bytes)) if !bytes.is_empty())
}

/// What a read of a record it may not read is answered: refused, or not let in at all.
fn not_read(read: &Result<ResourceCopy, ActionCallError>) -> bool {
    matches!(
        read,
        Err(ActionCallError::Refused { .. } | ActionCallError::NotPermitted)
    )
}

/// A device holding two workspaces its person founded, Kitchen and Garden, each with a Notes
/// record and a private one.
struct Host {
    _dir: tempfile::TempDir,
    server: tilo_workspace_service::workspaces::fixtures::TestHost,
    cert: tilo_user_identity::DeviceCert,
    person: String,
    kitchen: String,
    garden: String,
}

async fn host() -> Host {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    workspaces
        .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
        .unwrap();
    let kitchen = workspaces.create("Kitchen").await.unwrap().workspace;
    let garden = workspaces.create("Garden").await.unwrap().workspace;
    let host = Host {
        _dir: dir,
        person: hex::encode(cert.user_public_key),
        server,
        cert,
        kitchen,
        garden,
    };
    for workspace in [host.kitchen.clone(), host.garden.clone()] {
        for record in [SHARED, "private"] {
            host.write(&workspace, record).await;
        }
    }
    host
}

impl Host {
    fn workspaces(&self) -> &tilo_workspace_service::workspaces::Workspaces {
        self.server.workspaces()
    }

    /// This device founds `record` of Notes in `workspace`, in the workspace's store, of the
    /// kind the app manifests here declare a read of, in a workspace that runs it.
    async fn write(&self, workspace: &str, record: &str) {
        self.write_of((NOTES, NOTES_KIND), workspace, record).await;
    }

    /// [`Self::write`] for `record` of `app`, of its kind `kind`.
    async fn write_of(&self, (app, kind): (&str, &str), workspace: &str, record: &str) {
        tilo_workspace_service::workspaces::fixtures::declare_record_kind_named(
            self.workspaces(),
            app,
            kind,
        );
        tilo_workspace_service::workspaces::fixtures::runs_app(self.workspaces(), workspace, app)
            .await
            .expect("the workspace runs the app, whose record it founds");
        let text = if workspace == self.kitchen {
            "milk"
        } else {
            "seeds"
        };
        self.workspaces()
            .author_record(workspace, (app, kind, record), |document| {
                use automerge::transaction::Transactable as _;
                document
                    .put(automerge::ROOT, "text", text)
                    .map(drop)
                    .map_err(|error| error.to_string())
            })
            .await
            .expect("the device writes its record");
    }

    /// `workspace` keeps `grants`, as its person decided.
    async fn grant(&self, workspace: &str, grants: Vec<Grant>) {
        given(self.workspaces(), workspace, &self.cert, grants).await;
    }

    /// Kitchen lets agent `scribe` read it, all but its private Notes record.
    async fn admit_scribe(&self) {
        self.grant(
            &self.kitchen,
            vec![
                reads_all(
                    "agent:scribe",
                    Grantee::agent("scribe", self.person.clone()),
                    &self.kitchen,
                    &self.person,
                ),
                Grant::new(
                    "agent:scribe:private",
                    Grantee::agent("scribe", &self.person),
                    TreePath::workspace(&self.kitchen)
                        .app(NOTES)
                        .resource("private"),
                    KindSet::READ,
                    Answer::Deny,
                    Grantee::person(&self.person),
                ),
            ],
        )
        .await;
    }

    /// The agent `agent` acting for the person, admitted in `workspace`.
    fn agent(&self, agent: &str, workspace: &str) -> Caller {
        Caller::local_agent(agent, self.person.clone())
            .in_workspace(workspace.to_owned())
            .in_new_execution()
    }

    /// The agent `agent` under a key of its own its person's device holds for it.
    fn own_key_agent(&self, agent: &str) -> Caller {
        Caller::delegated_agent(agent, self.cert.user_public_key, [9; 32])
            .in_workspace(self.kitchen.clone())
            .named(agent)
            .in_new_execution()
    }

    /// The person themself, as a connection admitted in Kitchen.
    fn person(&self) -> Caller {
        Caller::local_person(self.person.clone())
            .in_workspace(self.kitchen.clone())
            .in_new_execution()
    }

    /// `caller`'s read of Notes' `record` in `workspace`, through the device's one reader.
    async fn read(
        &self,
        caller: &Caller,
        workspace: &str,
        record: &str,
    ) -> Result<ResourceCopy, ActionCallError> {
        read_with(
            self.workspaces().resource_reads(),
            caller,
            workspace,
            record,
        )
        .await
    }
}

/// `caller`'s read of Notes' `record` in `workspace` through `reads`.
async fn read_with(
    reads: std::sync::Arc<dyn ResourceReads>,
    caller: &Caller,
    workspace: &str,
    record: &str,
) -> Result<ResourceCopy, ActionCallError> {
    let caller = caller.clone();
    let address = ResourceAddress {
        workspace: workspace.to_owned(),
        app: NOTES.to_owned(),
        record: record.to_owned(),
    };
    reads.read(&caller, &address).await
}

/// `caller`'s write decision for `app`'s `record` in `workspace` through `reads`.
async fn write_with(
    reads: std::sync::Arc<dyn ResourceReads>,
    caller: &Caller,
    workspace: &str,
    app: &str,
    record: &str,
) -> Result<(), ActionCallError> {
    let caller = caller.clone();
    let address = ResourceAddress {
        workspace: workspace.to_owned(),
        app: app.to_owned(),
        record: record.to_owned(),
    };
    reads.may_write(&caller, &address).await
}

/// The Notes records `caller`'s listing of `workspace` holds through `reads`, by record.
async fn listed_with(
    reads: std::sync::Arc<dyn ResourceReads>,
    caller: &Caller,
    workspace: &str,
) -> Result<Vec<String>, ActionCallError> {
    let caller = caller.clone();
    let mut records: Vec<String> = reads
        .list(&caller, workspace, NOTES)
        .await?
        .into_iter()
        .map(|listed| listed.address.record)
        .collect();
    records.sort();
    Ok(records)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_reads_the_workspace_records_its_grant_and_its_person_allow() {
    let h = host().await;
    h.admit_scribe().await;
    for caller in [h.agent("scribe", &h.kitchen), h.own_key_agent("scribe")] {
        let read = h.read(&caller, &h.kitchen, SHARED).await;
        assert!(document(&read), "{read:?}");
        // A record the workspace denies the agent: its person's authority does not widen it.
        let private = h.read(&caller, &h.kitchen, "private").await;
        assert!(not_read(&private), "{private:?}");
    }
    // An agent the workspace grants nothing reads nothing, whatever its person may.
    let idle = h
        .read(&h.agent("idle", &h.kitchen), &h.kitchen, SHARED)
        .await;
    assert!(not_read(&idle), "{idle:?}");
    h.server.shutdown().await;
}

/// A program its person gave a grant to holds no more than it: it reads the Notes record it was
/// given, while a Chat record beside it answers it exactly as one nobody wrote does, for a read
/// and for the decision search answers by. Its person, without it, still reads both.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_reads_only_what_its_person_granted_it() {
    const CHAT: &str = "tilo.chat";
    let h = host().await;
    h.write_of((CHAT, "tilo.chat.Message"), &h.kitchen, "lunch")
        .await;
    // A path its person's grant may name: a binary of the system, never a temporary one.
    let (path, sha256) = ("/bin/sleep", [3; 32]);
    h.grant(
        &h.kitchen,
        vec![Grant::new(
            "program:tool",
            Grantee::Program {
                path: path.to_owned(),
                sha256,
            },
            TreePath::workspace(&h.kitchen).app(NOTES),
            KindSet::READ,
            Answer::Allow,
            Grantee::person(&h.person),
        )],
    )
    .await;
    let program = h
        .person()
        .from_program("tool")
        .with_program_image(path, sha256);
    let reads = h.workspaces().resource_reads();
    let chat = |record: &str| ResourceAddress {
        workspace: h.kitchen.clone(),
        app: CHAT.to_owned(),
        record: record.to_owned(),
    };
    let notes = h.read(&program, &h.kitchen, SHARED).await;
    assert!(document(&notes), "within its grant it reads: {notes:?}");
    assert!(
        reads
            .may_read(&program, &notes_address(&h.kitchen))
            .await
            .is_ok()
    );
    let kept = reads.read(&program, &chat("lunch")).await;
    let made_up = reads.read(&program, &chat("never")).await;
    assert_eq!(
        format!("{kept:?}"),
        format!("{made_up:?}"),
        "a record outside its grant answers as one nobody wrote"
    );
    assert!(!document(&kept), "{kept:?}");
    assert!(
        reads.may_read(&program, &chat("lunch")).await.is_err(),
        "search finds nothing outside its grant"
    );
    let person = reads.read(&h.person(), &chat("lunch")).await;
    assert!(document(&person), "its person reads it: {person:?}");
    h.server.shutdown().await;
}

/// A program its person gave a grant in Kitchen is held to their grants in Garden too, as the
/// daemon admits it: there, where they gave it nothing, a Notes record answers it as one nobody
/// wrote, and search finds nothing of Garden for it. Its person, and a program they gave nothing,
/// read Garden as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_granted_in_one_workspace_reads_nothing_in_another() {
    let h = host().await;
    let (path, sha256) = ("/bin/sleep", [3; 32]);
    h.grant(
        &h.kitchen,
        vec![Grant::new(
            "program:tool",
            Grantee::Program {
                path: path.to_owned(),
                sha256,
            },
            TreePath::workspace(&h.kitchen).app(NOTES),
            KindSet::READ,
            Answer::Allow,
            Grantee::person(&h.person),
        )],
    )
    .await;
    // The program as the daemon takes its connection: by its image, and whether its person gave
    // that program a grant in any workspace this device holds.
    let program = |path: &str| {
        let granted = h.workspaces().grants_program(&h.person, path);
        h.person()
            .from_program("tool")
            .with_program_image(path, sha256)
            .granted_its_program(granted)
    };
    let (granted, ungranted) = (program(path), program("/bin/true"));
    let reads = h.workspaces().resource_reads();
    let garden_notes = |record: &str| ResourceAddress {
        record: record.to_owned(),
        ..notes_address(&h.garden)
    };
    let kitchen = h.read(&granted, &h.kitchen, SHARED).await;
    assert!(document(&kitchen), "within its grant it reads: {kitchen:?}");
    let kept = reads.read(&granted, &garden_notes(SHARED)).await;
    let made_up = reads.read(&granted, &garden_notes("never")).await;
    assert_eq!(
        format!("{kept:?}"),
        format!("{made_up:?}"),
        "a record of a workspace it was given nothing in answers as one nobody wrote"
    );
    assert!(!document(&kept), "{kept:?}");
    assert!(
        reads
            .may_read(&granted, &garden_notes(SHARED))
            .await
            .is_err(),
        "search finds nothing of that workspace"
    );
    for (who, caller) in [
        ("its person", h.person()),
        ("a program nobody granted", ungranted),
    ] {
        let read = h.read(&caller, &h.garden, SHARED).await;
        assert!(document(&read), "{who} reads Garden: {read:?}");
        assert!(
            reads.may_read(&caller, &garden_notes(SHARED)).await.is_ok(),
            "{who}"
        );
    }
    h.server.shutdown().await;
}

/// The address of the Notes record `workspace` founds.
fn notes_address(workspace: &str) -> ResourceAddress {
    ResourceAddress {
        workspace: workspace.to_owned(),
        app: NOTES.to_owned(),
        record: SHARED.to_owned(),
    }
}

/// A record nobody wrote reads as none yet, and one the workspace holds reads whole.
///
/// The broker's reader also answered a record whose writes this device held only in part
/// ("the writes this device holds of the record build on changes it does not hold"): it captured
/// records from a document owner that kept a sealed workspace's writes as they arrived. The one
/// reader reads the copy this device hosts instead (`Workspaces::resource_document`), which
/// holds a record only as the writes its governance took make it, so no such record exists to
/// read here.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_this_device_holds_nothing_of_reads_as_none_yet() {
    let h = host().await;
    let person = h.person();
    assert_eq!(
        h.read(&person, &h.kitchen, "never").await.unwrap(),
        ResourceCopy::Absent,
        "no app ever wrote the record: the workspace has none yet"
    );
    let read = h.read(&person, &h.kitchen, SHARED).await;
    assert!(
        document(&read),
        "a record the workspace holds is read: {read:?}"
    );
    h.server.shutdown().await;
}

/// A grant taken back between the decision to read and the copy being handed out cuts the copy,
/// decided again where the reader hands it out, and every read after it.
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_revoked_mid_read_cuts_the_copy_under_way_and_the_reads_that_follow() {
    let h = host().await;
    h.admit_scribe().await;
    let scribe = h.agent("scribe", &h.kitchen);
    assert!(document(&h.read(&scribe, &h.kitchen, SHARED).await));
    // The read was decided and the copy taken, as the reader takes it.
    let copy = h
        .workspaces()
        .resource_document(&h.kitchen, NOTES, SHARED)
        .await
        .expect("the record reads");
    assert!(copy.is_some());
    // The workspace takes the grant back before the copy is handed out.
    let grant = reads_all(
        "agent:scribe",
        Grantee::agent("scribe", "bo"),
        &h.kitchen,
        &h.person,
    )
    .id;
    taken_back(h.workspaces(), &h.kitchen, &h.cert, vec![grant]).await;
    let address = ResourceAddress {
        workspace: h.kitchen.clone(),
        app: NOTES.to_owned(),
        record: SHARED.to_owned(),
    };
    let handed = h
        .workspaces()
        .resource_reads()
        .hand_out(h.workspaces(), &scribe, &address, copy)
        .await;
    assert!(not_read(&handed), "the copy under way is cut: {handed:?}");
    let read = h.read(&scribe, &h.kitchen, SHARED).await;
    assert!(not_read(&read), "and every read after it: {read:?}");
    h.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_and_who_acts_for_them_read_here_and_nobody_acting_for_nobody() {
    let h = host().await;
    h.admit_scribe().await;
    let person = h.person();
    assert!(document(&h.read(&person, &h.kitchen, SHARED).await));
    // The device's reader of its workspaces knows no app's declared grant, so it reads nothing for
    // an app: an app reads through a reader that bounds it by what it declares.
    let messages = Caller::local_app("so.tilo.messages")
        .acting_for(h.person.clone())
        .in_workspace(h.kitchen.clone());
    assert!(not_read(&h.read(&messages, &h.kitchen, SHARED).await));
    // An agent the person's own device handed its session to reads as they do, narrowed by what
    // their answers deny it: `scribe` reads here, but not the record the workspace's answers deny
    // it. An agent the answers name nowhere, or an app acting for nobody, reads nothing.
    let scribe = person.clone().delegated_to("scribe");
    assert!(document(&h.read(&scribe, &h.kitchen, SHARED).await));
    assert!(not_read(&h.read(&scribe, &h.kitchen, "private").await));
    for caller in [
        Caller::local_agent("a-stranger", "bo")
            .in_workspace(h.kitchen.clone())
            .in_new_execution(),
        Caller::local_app("so.tilo.messages").in_workspace(h.kitchen.clone()),
    ] {
        let read = h.read(&caller, &h.kitchen, SHARED).await;
        assert!(not_read(&read), "{caller:?}: {read:?}");
    }
    h.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watched_record_wakes_its_reader_on_its_next_write_alone() {
    let h = host().await;
    let reads = h.workspaces().resource_reads();
    let address = ResourceAddress {
        workspace: h.kitchen.clone(),
        app: NOTES.to_owned(),
        record: "groceries".to_owned(),
    };
    let (wake, woken) = tilo_actions::remote::ResourceWake::new();
    reads
        .watch(&h.person(), &address, &wake)
        .await
        .expect("the person watches their record");
    h.write(&h.kitchen, "other").await;
    assert!(
        wake.waiting(),
        "a write to another record wakes nobody here"
    );
    h.write(&h.kitchen, "groceries").await;
    tilo_test_env::within("the write wakes the reader", woken).await;
    assert!(!wake.waiting());
    // Nobody acting for nobody watches it.
    let alone = Caller::local_agent("scribe", "bo")
        .in_workspace(h.kitchen.clone())
        .in_new_execution();
    let (stranger, _) = tilo_actions::remote::ResourceWake::new();
    let refused = reads.watch(&alone, &address, &stranger).await;
    assert!(refused.is_err());
    h.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_is_decided_in_the_workspace_its_address_names() {
    use automerge::ReadDoc as _;

    let h = host().await;
    h.admit_scribe().await;
    // Garden lets the person's agent read its private record, which Kitchen keeps from it.
    h.grant(
        &h.garden,
        vec![reads_all(
            "agent:scribe",
            Grantee::agent("scribe", h.person.clone()),
            &h.garden,
            &h.person,
        )],
    )
    .await;
    // Admitted in Kitchen, the agent reads Garden's private record as Garden allows, and
    // Kitchen's as Kitchen does: each decided there, not by the workspace it was admitted to.
    let scribe = h.agent("scribe", &h.kitchen);
    let garden = h.read(&scribe, &h.garden, "private").await.unwrap();
    let ResourceCopy::Document(bytes) = garden else {
        panic!("the agent must receive Garden's private note");
    };
    let note = automerge::Automerge::load(&bytes).unwrap();
    let (text, _) = note.get(automerge::ROOT, "text").unwrap().unwrap();
    assert_eq!(text.as_str(), Some("seeds"));
    assert!(not_read(&h.read(&scribe, &h.kitchen, "private").await));
    // Admitted in Garden, Kitchen still keeps it.
    let in_garden = h.agent("scribe", &h.garden);
    assert!(not_read(&h.read(&in_garden, &h.kitchen, "private").await));
    // The person reads both of their workspaces, and nothing of one this device does not hold.
    let person = h.person();
    assert!(document(&h.read(&person, &h.garden, SHARED).await));
    let elsewhere = uuid::Uuid::new_v4().to_string();
    assert!(not_read(&h.read(&person, &elsewhere, SHARED).await));
    h.server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_admitted_workspace_widens_nothing_for_an_agent() {
    let h = host().await;
    h.admit_scribe().await;
    // The agent reads its own workspace, and nothing of one its grants do not reach, though its
    // person may read there.
    let scribe = h.agent("scribe", &h.kitchen);
    assert!(document(&h.read(&scribe, &h.kitchen, SHARED).await));
    let garden = h.read(&scribe, &h.garden, SHARED).await;
    assert!(not_read(&garden), "{garden:?}");
    h.server.shutdown().await;
}

/// This device as its certificate authority names it before anyone signs in: it acts under its
/// The device's reader with nobody signed in on it: its person owns Kitchen, and in Garden is
/// a member whom someone else made neither owner nor administrator.
fn before_sign_in(
    h: &Host,
) -> (
    std::sync::Arc<dyn ResourceReads>,
    crate::collab_broker::AppActionBroker,
) {
    let mut tree = crate::test_support::WorkspaceTree::default();
    let held = |id: &str, name: &str| {
        crate::test_support::Workspace::new(
            crate::test_support::WorkspaceId::parse(id).unwrap(),
            name,
        )
    };
    let mut kitchen = held(&h.kitchen, "Kitchen");
    kitchen.policy.set_owner(h.person.clone());
    let mut garden = held(&h.garden, "Garden");
    garden.policy.set_owner(hex::encode([5; 32]));
    garden
        .policy
        .add_member(h.person.clone(), crate::test_support::Role::Editor);
    tree.workspaces.extend([kitchen, garden]);
    let membership = tree.shared();
    let services = crate::services::ProcessServices {
        native_certificates: Some(std::sync::Arc::new(
            crate::test_support::TestAuthority::accept_all().with_local_device(h.cert.clone()),
        )),
        ..membership.services()
    };
    let broker = crate::collab_app_broker::AppBrokerState::test_broker_with_authority(
        membership.authority(),
        services,
    );
    let reads = tilo_workspace_service::workspaces::RecordReads::with_apps(
        h.workspaces(),
        broker.state(),
        None,
    );
    (reads, broker)
}

#[tokio::test(flavor = "multi_thread")]
async fn before_sign_in_the_device_reads_only_where_its_person_governs() {
    let h = host().await;
    let (reads, _broker) = before_sign_in(&h);
    // Settings on this device, with nobody signed in to act for, reads the workspace its person
    // owns.
    let settings = Caller::local_app("so.tilo.settings")
        .in_workspace(h.kitchen.clone())
        .in_new_execution();
    let read = read_with(std::sync::Arc::clone(&reads), &settings, &h.kitchen, SHARED).await;
    assert!(document(&read), "{read:?}");
    let device = Caller::local_person(h.person.clone()).in_workspace(h.kitchen.clone());
    let read = read_with(std::sync::Arc::clone(&reads), &device, &h.kitchen, SHARED).await;
    assert!(document(&read), "{read:?}");
    // Garden's grants would allow its member's read, but an app that names nobody reads as the
    // device only where the signed member list makes its person owner or administrator. A caller
    // that names the person is decided by Garden's governance, as any other.
    let read = read_with(std::sync::Arc::clone(&reads), &settings, &h.garden, SHARED).await;
    assert!(not_read(&read), "{read:?}");
    // Nothing reads as this device but what runs on it: no agent, and no other person.
    let agent = Caller::local_agent("scribe", h.person.clone()).in_workspace(h.kitchen.clone());
    assert!(
        read_with(std::sync::Arc::clone(&reads), &agent, &h.kitchen, SHARED)
            .await
            .is_err()
    );
    let stranger = Caller::local_person("someone else").in_workspace(h.kitchen.clone());
    let read = read_with(reads, &stranger, &h.kitchen, SHARED).await;
    assert!(not_read(&read), "{read:?}");
    h.server.shutdown().await;
}

/// The reader of a device's dispatch, its apps declaring what `declared` says of each: Notes its
/// notes alone, every other app nothing of its own.
fn dispatch_reads(
    h: &Host,
) -> (
    std::sync::Arc<dyn ResourceReads>,
    crate::collab_broker::AppActionBroker,
) {
    let membership = crate::test_support::WorkspaceTree::default().shared();
    let declared: crate::app_actions::AppResourceKindsResolver =
        std::sync::Arc::new(|app: &str| {
            if app == NOTES {
                vec!["Note".to_owned()]
            } else {
                Vec::new()
            }
        });
    let services = crate::services::ProcessServices {
        app_resource_kinds: Some(declared),
        ..membership.services()
    };
    let broker = crate::collab_app_broker::AppBrokerState::test_broker_with_authority(
        membership.authority(),
        services,
    );
    let reads = tilo_workspace_service::workspaces::RecordReads::with_apps(
        h.workspaces(),
        broker.state(),
        None,
    );
    (reads, broker)
}

/// An app reads as the one actor the dispatch decides its calls as: its own records as its own,
/// a kind in its own node only where it declares it, and as the person it acts for elsewhere.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_reads_its_own_records_and_no_kind_it_did_not_declare() {
    let h = host().await;
    let (reads, _broker) = dispatch_reads(&h);
    let app = |app: &str| {
        Caller::local_app(app)
            .acting_for(h.person.clone())
            .in_workspace(h.kitchen.clone())
    };
    // Notes reads its own record, an ordinary one; another app reads it as its person.
    for caller in [app(NOTES), app("so.tilo.messages")] {
        let read = read_with(std::sync::Arc::clone(&reads), &caller, &h.kitchen, SHARED).await;
        assert!(document(&read), "{read:?}");
    }
    // Mail's mailbox is kept apart under its kind, which this Mail does not declare.
    let (mail, address) = (
        app("so.tilo.mail"),
        ResourceAddress {
            workspace: h.kitchen.clone(),
            app: "so.tilo.mail".to_owned(),
            record: String::new(),
        },
    );
    let read = reads.read(&mail, &address).await;
    assert!(not_read(&read));
    h.server.shutdown().await;
}

/// An app changes its own record as the person it acts for may change it there, and changes
/// nothing of a kind it did not declare.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_changes_its_own_records_and_no_kind_it_did_not_declare() {
    let h = host().await;
    let (reads, _broker) = dispatch_reads(&h);
    let app = |app: &str| {
        Caller::local_app(app)
            .acting_for(h.person.clone())
            .in_workspace(h.kitchen.clone())
    };
    // Notes changes its own ordinary record, the person it acts for owning the workspace.
    let write = write_with(
        std::sync::Arc::clone(&reads),
        &app(NOTES),
        &h.kitchen,
        NOTES,
        SHARED,
    )
    .await;
    assert!(write.is_ok(), "{write:?}");
    // Mail's mailbox is kept apart under its kind, which this Mail does not declare.
    let write = write_with(
        std::sync::Arc::clone(&reads),
        &app("so.tilo.mail"),
        &h.kitchen,
        "so.tilo.mail",
        "",
    )
    .await;
    assert!(not_changed(&write), "{write:?}");
    h.server.shutdown().await;
}

/// What an app keeps open of a record is bounded by what its manifest declares, whatever its
/// person may read: another app's record only where it declares that read, and that one never
/// changed; its own as its person may.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_keeps_open_only_the_records_its_manifest_declares() {
    let h = host().await;
    // The host already installed Notes' surface. Register only the reader so concurrent
    // workspaces keep seeing the very same declaration for Notes.
    let reads_notes = collab_types::surface::canonical(&serde_json::json!({
        "reads": [NOTES_KIND],
        "resources": [{"kind": "test.reader.Card", "label": "Card", "version": 1}],
    }));
    h.workspaces()
        .declare_package_surface("test.notes-reader", reads_notes.as_bytes());
    let (reads, _broker) = dispatch_reads(&h);
    let app = |app: &str| {
        Caller::local_app(app)
            .acting_for(h.person.clone())
            .in_workspace(h.kitchen.clone())
    };
    let decide_read = |caller: Caller| {
        let (reads, address) = (
            std::sync::Arc::clone(&reads),
            ResourceAddress {
                workspace: h.kitchen.clone(),
                app: NOTES.to_owned(),
                record: SHARED.to_owned(),
            },
        );
        async move { reads.may_read(&caller, &address).await }
    };
    // Notes reads and changes its own record.
    let read = decide_read(app(NOTES)).await;
    assert!(read.is_ok(), "{read:?}");
    let write = write_with(
        std::sync::Arc::clone(&reads),
        &app(NOTES),
        &h.kitchen,
        NOTES,
        SHARED,
    )
    .await;
    assert!(write.is_ok(), "{write:?}");
    // An app that declares it reads notes reads the record, and changes nothing of it.
    let read = decide_read(app("test.notes-reader")).await;
    assert!(read.is_ok(), "{read:?}");
    let write = write_with(
        std::sync::Arc::clone(&reads),
        &app("test.notes-reader"),
        &h.kitchen,
        NOTES,
        SHARED,
    )
    .await;
    assert!(not_changed(&write), "{write:?}");
    // An app that declares no read of notes keeps it open neither way, its person's grants
    // notwithstanding.
    let read = decide_read(app("so.tilo.messages")).await;
    assert!(
        matches!(&read, Err(ActionCallError::Refused { reason }) if reason.contains("declares no read")),
        "{read:?}"
    );
    let write = write_with(reads, &app("so.tilo.messages"), &h.kitchen, NOTES, SHARED).await;
    assert!(not_changed(&write), "{write:?}");
    h.server.shutdown().await;
}

/// A grant that reads a record alone changes nothing of it: a change needs the grant to allow one
/// at the record's node, whichever app asks.
#[tokio::test(flavor = "multi_thread")]
async fn a_grant_that_reads_a_record_alone_changes_nothing_of_it() {
    let h = host().await;
    let (reads, _broker) = dispatch_reads(&h);
    let bo = |app: &str| {
        Caller::local_app(app)
            .acting_for("bo")
            .in_workspace(h.kitchen.clone())
    };
    h.grant(
        &h.kitchen,
        vec![reads_only(
            "bo:reads",
            Grantee::person("bo"),
            &h.kitchen,
            &h.person,
        )],
    )
    .await;
    // Bo reads Notes' record through another app, and changes nothing of it, its own app's
    // included.
    for app in ["so.tilo.messages", NOTES] {
        let read = read_with(std::sync::Arc::clone(&reads), &bo(app), &h.kitchen, SHARED).await;
        assert!(document(&read), "{app}: {read:?}");
        let write = write_with(
            std::sync::Arc::clone(&reads),
            &bo(app),
            &h.kitchen,
            NOTES,
            SHARED,
        )
        .await;
        assert!(not_changed(&write), "{app}: {write:?}");
    }
    // The same grant allowing changes lets the app change the record.
    h.grant(
        &h.kitchen,
        vec![reads_all(
            "bo:changes",
            Grantee::person("bo"),
            &h.kitchen,
            &h.person,
        )],
    )
    .await;
    let write = write_with(reads, &bo(NOTES), &h.kitchen, NOTES, SHARED).await;
    assert!(write.is_ok(), "{write:?}");
    h.server.shutdown().await;
}

/// A list of the workspace's records holds what its reader may read, and nothing else: a record
/// the workspace keeps from the reader is simply missing, never shown as refused. The person
/// sees both of their records; the agent the workspace admits sees the ordinary one and not the
/// private one; and a computer that is not one of the person's own sees only the one record the
/// person granted it.
#[tokio::test(flavor = "multi_thread")]
async fn a_listing_holds_only_the_records_its_caller_may_read() {
    let h = host().await;
    h.admit_scribe().await;
    // Another person's computer, on an operating system Tilo does not control, which this
    // workspace never admitted: the owner grants its person read of the private record alone.
    let (_, notebook_cert) = device_cert(
        &SigningKey::from_bytes(&[6; 32]),
        "Notebook",
        DeviceCapabilities {
            foreign: true,
            ..DeviceCapabilities::member()
        },
    );
    let notebook_person = hex::encode(notebook_cert.user_public_key);
    h.grant(
        &h.kitchen,
        vec![Grant::new(
            "notebook:private",
            Grantee::person(notebook_person),
            TreePath::workspace(&h.kitchen)
                .app(NOTES)
                .resource("private"),
            KindSet::READ,
            Answer::Allow,
            Grantee::person(h.person.clone()),
        )],
    )
    .await;
    let notebook = Caller::authenticated(
        notebook_cert.user_public_key,
        notebook_cert.device_public_key,
    )
    .in_workspace(h.kitchen.clone())
    .from_foreign_device(true);
    let reads: std::sync::Arc<dyn ResourceReads> = h.workspaces().resource_reads();
    assert_eq!(
        listed_with(std::sync::Arc::clone(&reads), &h.person(), &h.kitchen)
            .await
            .expect("the person lists their workspace"),
        ["private", SHARED],
        "the person lists both records, so a list is not empty for everyone"
    );
    assert_eq!(
        listed_with(
            std::sync::Arc::clone(&reads),
            &h.agent("scribe", &h.kitchen),
            &h.kitchen
        )
        .await
        .expect("the agent lists the workspace it reads"),
        [SHARED],
        "the agent lists the record it reads, and the private one it may not is missing"
    );
    assert_eq!(
        listed_with(std::sync::Arc::clone(&reads), &notebook, &h.kitchen)
            .await
            .expect("the foreign computer lists the workspace it may read"),
        ["private"],
        "it lists the record its person is granted, and the other is missing"
    );
    h.server.shutdown().await;
}

/// A device's own settings, as the store answers them once the reader let its caller through.
struct Settings;

impl ResourceReads for Settings {
    fn answer_read(
        self: std::sync::Arc<Self>,
        caller: &Caller,
        correlation: u64,
        read: tilo_actions::remote::ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer
    where
        Self: 'static,
    {
        Box::pin(tilo_action_calls::answer_read(
            self,
            caller.clone(),
            correlation,
            read,
        ))
    }

    fn read<'a>(
        &'a self,
        _: &'a Caller,
        _: &'a ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ResourceCopy> {
        Box::pin(std::future::ready(Ok(ResourceCopy::reading(
            serde_json::json!({"layout": "us"}),
            None,
        ))))
    }
}

/// The device's person reads its settings from another device. Their agent needs a grant for
/// each setting, and administering a workspace this device serves gives no access to them.
#[tokio::test(flavor = "multi_thread")]
async fn a_devices_own_settings_stay_with_its_person_and_their_granted_agent() {
    let h = host().await;
    let workspaces = h.workspaces();
    let own = tilo_server_protocol::servers::person_workspace_id(&h.cert.user_public_key);
    if workspaces.summary(&own).await.is_err() {
        workspaces
            .create_workspace("Servers", Some(&own))
            .await
            .expect("the person's own workspace is founded");
    }
    workspaces.publish_own(
        DEVICE_SETTINGS,
        tilo_workspace_service::workspaces::OwnReaders::OwnRecords,
        std::sync::Arc::new(Settings),
    );
    let reads = workspaces.resource_reads();
    let laptop = Caller::authenticated(h.cert.user_public_key, [21; 32]).in_workspace(own.clone());
    for record in ["server", "displays"] {
        assert_eq!(
            reads.read(&laptop, &setting(&own, record)).await.unwrap(),
            ResourceCopy::reading(serde_json::json!({"layout": "us"}), None),
            "the person reads {record} from another of their devices"
        );
    }

    let agent = h.agent("helper", &own);
    let server = setting(&own, "server");
    assert_setting_refused(reads.read(&agent, &server).await);
    let grant = server_read(
        &h,
        &own,
        "helper-server",
        Grantee::agent("helper", &h.person),
    );
    let id = grant.id.clone();
    h.grant(&own, vec![grant]).await;
    administrators_cannot_read_device_settings(&h, &own).await;
    assert_eq!(
        reads.read(&agent, &server).await.unwrap(),
        reads.read(&laptop, &server).await.unwrap(),
        "the agent reads the granted setting"
    );
    assert_setting_refused(reads.read(&agent, &setting(&own, "displays")).await);
    taken_back(workspaces, &own, &h.cert, [id]).await;
    assert_setting_refused(reads.read(&agent, &server).await);
    assert!(matches!(
        reads.read(&laptop, &server).await,
        Ok(ResourceCopy::Reading { .. })
    ));

    what_the_session_publishes_is_read_by_the_person_here_alone(&h, &reads).await;
    h.server.shutdown().await;
}

fn server_read(h: &Host, own: &str, id: &str, grantee: Grantee) -> Grant {
    Grant::new(
        id,
        grantee,
        tilo_workspace_service::workspaces::server_controls::settings_node(
            own,
            &h.cert.device_public_key,
            "server",
        ),
        KindSet::READ,
        Answer::Allow,
        Grantee::person(&h.person),
    )
}

fn assert_setting_refused(read: Result<ResourceCopy, ActionCallError>) {
    let refusal = read.expect_err("the caller cannot read this setting");
    assert!(refusal.to_string().contains("Only this device's person"));
    assert_eq!(
        refusal,
        ActionCallError::Refused {
            reason: tilo_actions::remote::DEVICE_SETTINGS_REFUSED.into(),
        }
    );
}

/// Neither a grant to a person nor the controls requested for Kitchen's administrators can
/// extend this person's own workspace to someone else.
async fn administrators_cannot_read_device_settings(h: &Host, own: &str) {
    use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;
    use tilo_server_protocol::workspaces::Role;
    use tilo_workspace_service::workspaces::fixtures::made_as;

    let workspaces = h.workspaces();
    let join = async |seed, name, capabilities| {
        let root = SigningKey::from_bytes(&[seed; 32]);
        let (key, cert) = device_cert(&root, name, capabilities);
        entry_join_as(
            workspaces,
            &h.cert,
            &h.kitchen,
            (&key, &cert),
            seed,
            Role::Editor,
        )
        .await;
        cert
    };
    let bob = join(2, "Bob", DeviceCapabilities::primary()).await;
    let carol = join(3, "Carol", DeviceCapabilities::member()).await;
    let grants = [&bob, &carol].map(|cert| {
        roles::administrator_grant(
            &h.kitchen,
            &hex::encode(cert.user_public_key),
            Grantee::person(&h.person),
        )
    });
    record_grants(workspaces, &h.kitchen, &grants).await;
    let kitchen = workspaces.policy_of(&h.kitchen).await.unwrap();
    let before = workspaces.policy_of(own).await.unwrap();
    let grant = server_read(
        h,
        own,
        "carol-server",
        Grantee::person(hex::encode(carol.user_public_key)),
    );
    let refusal = made_as(
        workspaces,
        own,
        &h.cert,
        WorkspaceMembershipCommand::Grant { grant },
    )
    .await
    .expect_err("the person's own workspace refuses a grant to Carol");
    assert_eq!(refusal.code(), 403);
    assert_eq!(
        refusal.to_string(),
        "This is your own workspace. To work with someone, start a shared workspace."
    );
    assert_eq!(workspaces.policy_of(own).await.unwrap(), before);

    // The helper may skip ineligible administrators or report the same refusal.
    // Neither outcome may change either workspace's policy.
    if let Err(reason) = workspaces
        .grant_server_controls(&h.kitchen, h.cert.device_public_key)
        .await
    {
        assert_eq!(reason, refusal.to_string());
    }
    assert_eq!(workspaces.policy_of(own).await.unwrap(), before);
    assert_eq!(workspaces.policy_of(&h.kitchen).await.unwrap(), kitchen);

    let reads = workspaces.resource_reads();
    for cert in [bob, carol] {
        let person = hex::encode(cert.user_public_key);
        assert!(kitchen.is_administrator(&person));
        let admin = Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(h.kitchen.clone());
        // Even an agent with the same name as the owner's acts for a different person.
        let agent = Caller::local_agent("helper", person).in_workspace(h.kitchen.clone());
        for record in ["server", "displays"] {
            let address = setting(own, record);
            assert_setting_refused(reads.read(&admin, &address).await);
            assert_setting_refused(reads.read(&agent, &address).await);
        }
    }
    let stranger = Caller::authenticated(STRANGER, [22; 32]).in_workspace(own.to_owned());
    assert_setting_refused(reads.read(&stranger, &setting(own, "server")).await);
}

/// What the person's desktop session lists under Settings is read through its seat, by the person
/// here alone, at the address a view names by the device's key.
async fn what_the_session_publishes_is_read_by_the_person_here_alone(
    h: &Host,
    reads: &std::sync::Arc<tilo_workspace_service::workspaces::RecordReads>,
) {
    let here = hex::encode(h.workspaces().signing_device().device());
    let power = format!("devices/{here}/settings/power");
    let mut row = tilo_actions::remote::CatalogueRow::default();
    row.resource.id.clone_from(&power);
    let session = std::sync::Arc::new(seat_deciding_as_settings(row));
    let providers = h.workspaces().providers();
    session.reading(std::sync::Arc::new(crate::seat::SeatReads {
        seat: crate::seat::Seat::new(providers.clone(), tokio::runtime::Handle::current()),
        serving: Some(7),
    }));
    providers.serve_seat(session.clone(), None, None);
    let (provider, app) = (settings_resources::PROVIDER, settings_resources::APP);
    providers
        .serve(provider, app, Reach::ThisDevice, session.clone())
        .unwrap();
    let published = |caller: Caller| {
        let reads = std::sync::Arc::clone(reads);
        let read = tilo_actions::remote::ResourceReadRequest {
            workspace: h.kitchen.clone(),
            app: app.to_owned(),
            record: "devices/{device}/settings/power".to_owned(),
            joined: false,
            wait_ms: None,
            after: None,
            answer: tilo_actions::remote::ReadAnswer::Reading,
        };
        async move {
            let RemoteActionMessage::ResourceReading { result, .. } =
                reads.answer_read(&caller, 0, read).await
            else {
                unreachable!("the read is answered as a reading");
            };
            let read = serde_json::from_str::<serde_json::Value>(&result.ok()?).ok()?;
            read.pointer("/records/0/value").cloned()
        }
    };
    let person = Caller::authenticated(h.cert.user_public_key, h.cert.device_public_key)
        .in_workspace(h.kitchen.clone());
    assert_eq!(
        published(person).await,
        Some(serde_json::json!({"lock_minutes": 5})),
        "the person here reads the section"
    );
    // An app the person runs reads as itself: addressing Settings' section does not make it
    // Settings, so the seat is told the app and refuses it.
    let notes = Caller::authenticated(h.cert.user_public_key, h.cert.device_public_key)
        .in_workspace(h.kitchen.clone())
        .through_app(NOTES);
    assert_eq!(
        published(notes).await,
        None,
        "an app naming Settings as the reader is refused"
    );
    let told = session.take_asked();
    assert!(
        matches!(&told[..], [_, asked] if matches!(&asked.argument,
            tilo_actions::remote::InvokeArgument::Json(asked)
                if asked.get("caller").and_then(|caller| caller.get("app_id")) == Some(&serde_json::json!(NOTES)))),
        "the seat is told the app that reads: {told:?}"
    );
    // An agent, and a program another seat handed over, never reach the seat for it.
    let agent = h.agent("helper", &h.kitchen).handed_by_seat(7, "helper");
    for caller in [agent, h.person().handed_by_seat(8, "program")] {
        assert_eq!(
            published(caller).await,
            None,
            "only the person here reads it"
        );
    }
    assert!(
        matches!(&told[..], [once, _] if matches!(&once.argument,
            tilo_actions::remote::InvokeArgument::Json(asked) if asked["resource"] == power)),
        "the seat is asked at this device's address: {told:?}"
    );
    assert!(
        session.asked().is_empty(),
        "nobody else reaches the seat: {:?}",
        session.asked()
    );
}

/// The desktop session's seat as the daemon reaches it, listing `row` under Settings and
/// deciding a reading the person keeps as the session does: Settings, which it runs itself,
/// reads it, and any other app is told no.
fn seat_deciding_as_settings(
    row: tilo_actions::remote::CatalogueRow,
) -> tilo_actions::remote::TestProvider {
    tilo_actions::remote::TestProvider::new()
        .with_catalogue(move |_, query| {
            Ok(CataloguePage::from_rows(
                String::new(),
                vec![row.clone()],
                &query,
            ))
        })
        // As the session decides a reading the person keeps: Settings, which it runs itself,
        // reads it, and an app is told no.
        .answering(|_, request| {
            let tilo_actions::remote::InvokeArgument::Json(asked) = &request.argument else {
                unreachable!("the seat is asked with named arguments");
            };
            let settings = serde_json::json!(settings_resources::APP);
            let answer =
                if asked.get("caller").and_then(|caller| caller.get("app_id")) == Some(&settings) {
                    Ok(tilo_actions::remote::InvocationReceipt {
                        invocation: request.invocation,
                        status: tilo_actions::remote::ReceiptStatus::Completed {
                            output: tilo_actions::ActionOutput {
                                value: Some(serde_json::json!(
                                    {"revision": 1, "reading": {"lock_minutes": 5}}
                                )),
                                resources: Vec::new(),
                            },
                        },
                    })
                } else {
                    Err(ActionCallError::Refused {
                        reason: "caller does not declare reading power".to_owned(),
                    })
                };
            tilo_actions::remote::Pending::ready(answer)
        })
}

/// The person's shell lists the workspace's invocations through the device's own reader, as its
/// listing service reads them once a second: every read is answered, never refused, whichever
/// workspace the shell shows — one this device holds, or one it does not — and what it lists is
/// the person's own calls alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_persons_shell_lists_their_invocations_without_a_refusal() {
    use tilo_actions::remote::{ReadAnswer, ResourceReadRequest};
    let h = host().await;
    let reads = h.workspaces().resource_reads();
    let person = Caller::authenticated(h.cert.user_public_key, h.cert.device_public_key)
        .in_workspace(h.kitchen.clone());
    let listing = |workspace: &str| ResourceReadRequest {
        workspace: workspace.to_owned(),
        app: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
        record: String::new(),
        joined: false,
        wait_ms: Some(0),
        after: None,
        answer: ReadAnswer::Reading,
    };
    let reading = |answer: RemoteActionMessage| match answer {
        RemoteActionMessage::ResourceReading { result, .. } => {
            let reading = result.unwrap_or_else(|error| {
                panic!("the person's shell lists the workspace's invocations: {error}")
            });
            serde_json::from_str::<serde_json::Value>(&reading)
                .unwrap_or_else(|error| panic!("the listing is a reading: {error}"))
        }
        _ => panic!("the read is answered as a reading"),
    };
    // The items of a listing's reading: the page of calls it holds.
    let items = |reading: &serde_json::Value| {
        reading
            .pointer("/records/0/value/items")
            .and_then(serde_json::Value::as_array)
            .unwrap_or_else(|| panic!("the listing is a page: {reading}"))
            .clone()
    };
    // The workspace in front, which this device holds.
    let held = reading(
        std::sync::Arc::clone(&reads)
            .answer_read(&person, 0, listing(&h.kitchen))
            .await,
    );
    assert!(
        items(&held).is_empty(),
        "the person's page of waiting calls is read, and holds none yet: {held}"
    );
    // The workspace the shell shows after a switch to one this device keeps no copy of: the
    // listing still answers the person's own calls, instead of a policy refusing a record the
    // device keeps none of.
    let elsewhere = uuid::Uuid::new_v4().to_string();
    let moved = reading(
        std::sync::Arc::clone(&reads)
            .answer_read(&person, 0, listing(&elsewhere))
            .await,
    );
    assert!(
        items(&moved).is_empty(),
        "the page is read in a workspace this device keeps no copy of: {moved}"
    );
    // Nobody else's calls are in it: another person reads their own list, which holds none of
    // the person's.
    let stranger = Caller::local_person("someone else").in_workspace(h.kitchen.clone());
    let theirs = reading(reads.answer_read(&stranger, 0, listing(&h.kitchen)).await);
    assert!(
        items(&theirs).is_empty(),
        "another person's list holds none of the person's calls: {theirs}"
    );
    h.server.shutdown().await;
}

/// Keeps nothing: the dispatch a test's asked record is written for, which no answer reaches.
struct NoDispatch;

impl tilo_actions::remote::asked::AskedDispatch for NoDispatch {
    fn context(&self, _: tilo_actions::InvocationId) -> serde_json::Value {
        serde_json::Value::Null
    }

    fn readmit(
        &self,
        _: &Caller,
        _: tilo_actions::remote::InvokeRequest,
        _: &serde_json::Value,
    ) -> Result<(), ActionCallError> {
        Ok(())
    }

    fn declined(&self, _: &Caller, _: tilo_actions::InvocationId) -> Result<(), ActionCallError> {
        Ok(())
    }
}

/// A call that goes waiting for its person's yes wakes the shell's held read of the workspace's
/// invocations as its asked record is written: the question is in the next reading, within the
/// call's own round trip, with no listing pass of the dispatch's records in between.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_waiting_for_its_person_wakes_the_shells_read_of_the_invocations() {
    use tilo_actions::remote::asked::{AskedBy, AskedFacts};
    let h = host().await;
    let (_, broker) = before_sign_in(&h);
    // The device's dispatch keeps its record of the calls it was asked for: what the listing
    // reads, and what its readers' waits follow.
    broker.state().serve_invocations(std::sync::Arc::default());
    let reads = tilo_workspace_service::workspaces::RecordReads::with_apps(
        h.workspaces(),
        broker.state(),
        None,
    );
    let person = Caller::local_person(h.person.clone()).in_workspace(h.kitchen.clone());
    let address = ResourceAddress {
        workspace: h.kitchen.clone(),
        app: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
        record: String::new(),
    };
    let (wake, woken) = tilo_actions::remote::ResourceWake::new();
    reads
        .watch(&person, &address, &wake)
        .await
        .expect("the person's shell holds its read of the invocations");
    assert!(wake.waiting(), "nothing waits for the person yet");

    // Passwords' call waits for the person: it is kept as its asked record.
    let store = h
        .workspaces()
        .asked_store()
        .expect("the device keeps asked records");
    let dispatch: std::sync::Arc<dyn tilo_actions::remote::asked::AskedDispatch> =
        std::sync::Arc::new(NoDispatch);
    let records = store.for_dispatch("apps", std::sync::Arc::downgrade(&dispatch));
    let caller = Caller::local_person(h.person.clone())
        .in_workspace(h.kitchen.clone())
        .through_app("so.tilo.passwords");
    let request = tilo_actions::remote::InvokeRequest::plain(
        tilo_actions::remote::RemoteActionTarget {
            provider: "tilo.vault".to_owned(),
            address: tilo_actions::ActionAddress::new("vault", "add"),
        },
        serde_json::Map::new(),
    );
    let facts = AskedFacts::by(AskedBy::App {
        app: "so.tilo.passwords".to_owned(),
        title: "Passwords".to_owned(),
        author: None,
    });
    records
        .write_asked(&h.kitchen, &caller, &request, &facts)
        .expect("the call is kept for its person to answer");
    assert!(
        !wake.waiting(),
        "the read is woken as the call goes waiting, not on a later pass"
    );
    tilo_test_env::within("the woken read answers", woken).await;
    let reading = reads
        .read(&person, &address)
        .await
        .expect("the person reads the invocations");
    let ResourceCopy::Reading { value, .. } = reading else {
        panic!("the invocations read as a listing: {reading:?}");
    };
    let waiting = value["waiting"].as_u64();
    assert_eq!(waiting, Some(1), "the question is in the reading: {value}");
    h.server.shutdown().await;
}
