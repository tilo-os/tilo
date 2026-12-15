//! A workspace five desktops hold with no server in it: three of one person,
//! who made the workspace, and two of a coworker, who joined from an
//! invitation. Every desktop opens its own workspace service in process, as
//! each desktop does; the workspace is placed on the service of the desktop it
//! was made on, and every other desktop's service holds it as a member of it,
//! as a desktop holds every workspace it joins: one device writes from the one
//! place that signs as it, sealed with the keys its own key service holds. What any
//! one writes reaches all five, a lease-held job is done on one device at a time and moves when its device goes, and a device that
//! leaves takes nothing of the rest with it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    reason = "in a test these are the assertion, not a hazard"
)]

use crate::common::localhost_endpoint;

use automerge::{AutoCommit, ObjType, ROOT, ReadDoc as _, transaction::Transactable};
use ed25519_dalek::SigningKey;
use iroh::Endpoint;
use iroh::protocol::Router;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tilo_identity::identity_store::DeviceIdentity;
use tilo_peer_state::direct::DirectSync;
use tilo_peer_state::join_transport::WorkspaceJoinClient;
use tilo_peer_state::owner::enroll::prepare_and_complete;
use tilo_peer_state::owner::session::{
    CannotDial, Connect, Holder, Link, Linked, OwnHost, Reach, Scope,
};
use tilo_peer_state::owner::{DeviceWorkspaces, open_file};
use tilo_peer_state::{CLOCK_SKEW_NS, CopyRole, unranked};
use tilo_user_identity::{DeviceCapabilities, DeviceCert};
use tilo_workspace_join::{self, Role, TransportHint};
use tilo_workspace_service::Reaching;
use tilo_workspace_service::own_device::{self, KeyService, Opened};
use tilo_workspace_service::service::{ServiceConfig, WorkspaceService};
use tilo_workspace_service::workspaces::IssueInvitationRequest;
use tilo_workspace_service::workspaces::fixtures::{declare_record_kind, write_record};
use web_time::SystemTime;

use tilo_peer_state::fixture::certify;
const WORKSPACE: &str = "a0a0a0a0-a0a0-4a0a-8a0a-a0a0a0a0a0a0";
const APP: &str = "test.app";
const DOCUMENT: &str = "tab:1";

/// The job whose side effects only one device at a time may do.
const JOB: &str = "bot:ticker";
const JOB_TTL: Duration = Duration::from_secs(5);

fn workspace() -> tilo_desktop_model::WorkspaceId {
    tilo_desktop_model::WorkspaceId::parse(WORKSPACE).unwrap()
}

/// One desktop: its key and certificate, its own workspace service on its
/// endpoint (as every desktop opens one, taking no one else's work), and the
/// owner its enrollment in the workspace it made is installed in.
struct Desktop {
    cert: DeviceCert,
    key: SigningKey,
    owner: DeviceWorkspaces,
    endpoint: Endpoint,
    service: Arc<WorkspaceService>,
    /// The device's key service, kept open beside its workspace service.
    _keys: KeyService,
    router: Router,
    /// How many times this device did the leased job: the side effect the
    /// lease makes happen once.
    done: AtomicU32,
}

impl Desktop {
    /// The desktop `name`, with its workspace service open on an endpoint
    /// bound to its own key, and its owner kept in `directory`.
    async fn start(directory: &Path, name: &str, key: SigningKey, cert: DeviceCert) -> Self {
        Self::start_taking(directory, name, key, cert, None).await
    }

    /// [`Self::start`], taking the work `work` names from others where it names any: a server
    /// someone runs to keep other people's workspaces.
    async fn start_taking(
        directory: &Path,
        name: &str,
        key: SigningKey,
        cert: DeviceCert,
        work: Option<tilo_server_protocol::WorkSetting>,
    ) -> Self {
        let endpoint = localhost_endpoint(&key).await;
        // The service and the key service beside it open as every device's do, and write as the
        // desktop, whose key its endpoint is bound with: one device, one key. Its key service
        // holds the keys the workspaces it founds and takes part in seal their records with.
        let signer: Arc<dyn collab_types::signer::DeviceSigner> = Arc::new(key.clone());
        let Opened { service, keys } = own_device::open_in(
            &directory.join(name),
            own_device::Device {
                cert: &cert,
                signer: &signer,
                itself: None,
            },
            own_device::vault_key(&key),
            endpoint.clone(),
            |config| ServiceConfig {
                // The group's endpoints reach each other on this machine alone: no other
                // machine names where they are reached.
                reaching: Reaching::OnItsOwn,
                founding_registries: tilo_workspace_service::service::RegistriesFile::default(),
                work: work.unwrap_or(config.work),
                ..config
            },
        )
        .await
        .expect("this desktop's workspace service opens");
        // The app the group writes with runs on every desktop: its records' kind is declared.
        declare_record_kind(service.workspaces(), APP);
        let mut router = Router::builder(endpoint.clone());
        for (alpn, handler) in service.protocols() {
            router = router.accept(alpn, handler);
        }
        Self {
            owner: open_file(&directory.join(format!("{name}.json"))).expect("this device's owner"),
            cert,
            key,
            endpoint,
            service: Arc::new(service),
            _keys: keys,
            router: router.spawn(),
            done: AtomicU32::new(0),
        }
    }

    fn id(&self) -> [u8; 32] {
        self.cert.device_public_key
    }

    fn identity(&self) -> DeviceIdentity {
        DeviceIdentity::kept(self.cert.clone(), self.key.clone())
    }

    /// Make the workspace on this desktop: its own service places it and
    /// invites this device, which redeems the invitation in process, as a
    /// desktop founds every workspace it makes. A desktop founds its person's
    /// own workspace first: that is the one whose governance names the device
    /// that founds the rest of theirs, and without it a make waits for a
    /// founder it never hears of.
    async fn founds(&self) {
        tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(
            self.service.workspaces(),
        )
        .await
        .expect("this desktop founds its person's own workspace");
        let invitation = self
            .service
            .place_own_workspace(WORKSPACE, "Shared", &self.cert)
            .await
            .expect("this desktop's service places the workspace");
        let enrollment = prepare_and_complete(
            WorkspaceJoinClient::local(self.service.join_service(), self.id()),
            self.identity(),
            workspace(),
            None,
            invitation,
            self.owner.clone(),
        )
        .await
        .expect("this desktop's service admits it");
        self.owner
            .install(&enrollment, SystemTime::now())
            .expect("the founding installs here");
    }

    /// Whether this desktop founds the workspace's key group.
    fn founds_group(&self) -> bool {
        self.owner
            .with_current(workspace(), |view| Ok(view.founded_here()))
            .expect("this desktop holds the workspace")
    }

    /// Where the workspace is held: the signed address of each of its holders.
    async fn holders(&self) -> Vec<TransportHint> {
        self.service
            .workspaces()
            .hosts(WORKSPACE)
            .await
            .expect("this desktop's service holds the workspace")
    }

    /// Where this desktop's own service holds the workspace.
    async fn own_address(&self) -> TransportHint {
        self.holders()
            .await
            .into_iter()
            .find(|hint| hint.host.is_of_device(&self.id()))
            .expect("this desktop holds the workspace")
    }

    /// The invitation this desktop's service issues for the workspace, as the
    /// text a person hands their coworker.
    async fn invitation(&self, request_id: [u8; 32]) -> String {
        let issued = self
            .service
            .workspaces()
            .issue(
                WORKSPACE,
                &self.cert,
                IssueInvitationRequest {
                    request_id,
                    role: Role::Editor,
                    recipient_user_public_key: None,
                    invitee_name: None,
                    expires_at_ns: tilo_clock::unix_now_ns().saturating_add(600_000_000_000),
                    inviter_name: None,
                },
            )
            .await
            .expect("the workspace's holder issues an invitation");
        tilo_workspace_join::encode_invitation_text(&issued.signed_invitation)
    }

    /// Redeem `invitation` with the desktop that issued it over the network and
    /// hold the workspace in this desktop's service: what a device does with a
    /// link a person hands it, and nothing else.
    async fn joins(&self, invitation: String) {
        self.service
            .workspaces()
            .join_member(&invitation)
            .await
            .expect("the desktop that issued the invitation admits this device");
    }

    /// Hold the workspace in this desktop's service as one of its person's
    /// further devices, served by the desktop `at` names: no invitation, and no server
    /// to ask. Asked again, the workspace is served by `at` from then on.
    async fn enters_as_member(&self, at: &TransportHint) {
        let started = tokio::time::Instant::now();
        loop {
            match self
                .service
                .workspaces()
                .hold_as_member(workspace(), at)
                .await
            {
                Ok(_) => return,
                Err(error)
                    if error.contains("it signs once that copy holds it")
                        && started.elapsed() < Duration::from_secs(120) =>
                {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => {
                    panic!("the workspace admits this person's further device: {error}")
                }
            }
        }
    }

    /// This device's end of the workspace: the link its service keeps it on,
    /// the one place that signs as this device.
    fn link(&self) -> DirectSync {
        let workspaces = self.service.workspaces();
        (Arc::clone(&self.service) as Arc<dyn OwnHost>)
            .direct(workspace())
            .or_else(|| workspaces.member_link(workspace()))
            .expect("this device takes part in the workspace")
    }

    /// The resource `resource` as this device's service reads it, opened with
    /// the keys its key service holds.
    fn loaded(&self, resource: &str) -> Option<AutoCommit> {
        let doc = self
            .service
            .workspaces()
            .stored_record(WORKSPACE, APP, resource)
            .ok()??;
        Some(AutoCommit::load(&doc).unwrap())
    }

    /// What this device's copy of the document holds under `field`.
    fn value(&self, field: &str) -> Option<String> {
        let doc = self.loaded(DOCUMENT)?;
        let (_, values) = doc.get(ROOT, "value").unwrap()?;
        doc.get(values, field)
            .unwrap()
            .map(|(value, _)| value.into_string().unwrap_or_default())
    }

    /// The epochs this device's copies of the app's records hold writes sealed under.
    fn sealed_epochs(&self) -> std::collections::BTreeSet<u64> {
        self.link().read(|peer| {
            peer.sealed_routes()
                .into_iter()
                .filter(|(app, _)| app == APP)
                .flat_map(|(app, record)| peer.publication().sealed_epochs(&app, &record))
                .collect()
        })
    }

    /// Every change of the resource `resource` this device has, each as its
    /// bytes: the resource as it stands, byte for byte.
    fn changes_of(&self, resource: &str) -> Option<std::collections::BTreeSet<Vec<u8>>> {
        let mut doc = self.loaded(resource)?;
        Some(
            doc.get_changes(&[])
                .into_iter()
                .map(|change| change.raw_bytes().to_vec())
                .collect(),
        )
    }

    /// Start the resource `resource`, as this device: the map its fields are
    /// written into.
    async fn starts(&self, resource: &str) {
        write_record(
            self.service.workspaces(),
            WORKSPACE,
            (APP, resource),
            |doc| {
                doc.put_object(ROOT, "value", ObjType::Map)
                    .map(drop)
                    .map_err(|error| error.to_string())
            },
        )
        .await
        .expect("this device starts the resource");
    }

    /// Write `value` under `field` as this device.
    async fn write(&self, field: &str, value: &str) {
        self.writes(DOCUMENT, field, value).await;
    }

    /// Write `value` under `field` of the resource `resource` as this device,
    /// as an app on it writes its records: its service seals the write with
    /// the keys its key service holds, and carries it to the workspace.
    async fn writes(&self, resource: &str, field: &str, value: &str) {
        write_record(
            self.service.workspaces(),
            WORKSPACE,
            (APP, resource),
            |doc| {
                let (_, values) = doc
                    .get(ROOT, "value")
                    .map_err(|error| error.to_string())?
                    .ok_or("the resource was started")?;
                doc.put(values, field, value)
                    .map_err(|error| error.to_string())
            },
        )
        .await
        .expect("this device writes the resource");
    }

    /// Take the job's lease here at `now`, answering whether this device holds
    /// it and so does the job. The claim is workspace state this device signs,
    /// published on its link as any of its changes to the workspace.
    fn takes_job(&self, now: SystemTime) -> bool {
        let before = self
            .link()
            .read(|peer| peer.workspace_heads().unwrap_or_default());
        let claimed = self
            .link()
            .replica()
            .write(|peer| {
                peer.workspace_mut()
                    .take_lease(&self.cert, JOB, JOB_TTL, unranked(), now)
            })
            .unwrap();
        let changes = self
            .link()
            .read(|peer| peer.workspace_changes_since(&before));
        if !changes.is_empty() {
            self.link()
                .send(neighbour_wire::NeighbourMsg::SyncResp {
                    changes,
                    workspace: WORKSPACE.to_owned(),
                })
                .unwrap();
        }
        if claimed.is_some() {
            self.done.fetch_add(1, Ordering::Relaxed);
        }
        claimed.is_some()
    }

    /// Who holds the job's lease, as this device's copy reads it at `now`.
    fn job_holder(&self, now: SystemTime) -> Option<[u8; 32]> {
        self.link()
            .read(|peer| peer.workspace().lease(JOB, now).holder)
            .map(|claim| claim.device)
    }

    /// Stop its service and endpoint: what a device going away looks like to
    /// the rest of the group.
    async fn leaves(self) {
        self.router.shutdown().await.unwrap();
        if let Ok(service) = Arc::try_unwrap(self.service) {
            service.shutdown().await;
        }
        self.endpoint.close().await;
    }
}

/// Wait until `done` holds of every desktop in `desktops`.
async fn until(desktops: &[&Desktop], step: &str, done: impl Fn(&Desktop) -> bool + Sync) {
    let left = || -> Vec<usize> {
        (0..desktops.len())
            .filter(|&position| !done(desktops[position]))
            .collect()
    };
    let converged = tokio::time::timeout(Duration::from_secs(30), async {
        while !left().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        converged.is_ok(),
        "every device converges: {step} (waiting on {:?})",
        left()
    );
}

/// Five desktops of two people in one workspace, made on `a1`, each linked to
/// the service it is held on and holding the document the group writes to.
async fn held_by_five(directory: &Path) -> [Desktop; 5] {
    let root_a = SigningKey::from_bytes(&[0x51; 32]);
    let root_b = SigningKey::from_bytes(&[0x61; 32]);
    let (a1_key, a1_cert) = certify(&root_a, 0x52, DeviceCapabilities::member());
    let (a2_key, a2_cert) = certify(&root_a, 0x53, DeviceCapabilities::member());
    let (a3_key, a3_cert) = certify(&root_a, 0x54, DeviceCapabilities::member());
    let (b1_key, b1_cert) = certify(&root_b, 0x62, DeviceCapabilities::member());
    let (b2_key, b2_cert) = certify(&root_b, 0x63, DeviceCapabilities::member());
    let a1 = Desktop::start(directory, "a1", a1_key, a1_cert).await;
    let a2 = Desktop::start(directory, "a2", a2_key, a2_cert).await;
    let a3 = Desktop::start(directory, "a3", a3_key, a3_cert).await;
    let b1 = Desktop::start(directory, "b1", b1_key, b1_cert).await;
    let b2 = Desktop::start(directory, "b2", b2_key, b2_cert).await;

    // A's first desktop makes the workspace on its own service and starts the
    // document its apps write to. No server and no admin workspace is made for
    // any of this.
    a1.founds().await;
    a1.starts(DOCUMENT).await;
    let at_a1 = a1.own_address().await;
    // A's other desktops are A's own devices: the workspace admits them as
    // such, with no invitation.
    a2.enters_as_member(&at_a1).await;
    a3.enters_as_member(&at_a1).await;
    // B joins from the invitation with nothing else to do, and B's second
    // desktop enters as B's further device.
    b1.joins(a1.invitation([1; 32]).await).await;
    b2.enters_as_member(&at_a1).await;
    let desktops = [a1, a2, a3, b1, b2];
    until(
        &desktops.each_ref(),
        "every desktop opens the document",
        |desktop| desktop.loaded(DOCUMENT).is_some(),
    )
    .await;
    desktops
}

#[tokio::test(flavor = "multi_thread")]
async fn five_desktops_hold_one_workspace_with_no_server_in_it() {
    let directory = tempfile::tempdir().unwrap();
    let [a1, a2, a3, b1, b2] = Box::pin(held_by_five(directory.path())).await;
    let all: [&Desktop; 5] = [&a1, &a2, &a3, &b1, &b2];
    for desktop in &all {
        assert!(
            desktop
                .service
                .workspaces()
                .records(WORKSPACE)
                .await
                .is_some(),
            "every desktop of the group holds the workspace"
        );
    }

    // A write on any of the desktops that joined reaches the other four: each
    // writes under its own field, and every copy ends with all of them.
    let writers = [("a2", &a2), ("a3", &a3), ("b1", &b1), ("b2", &b2)];
    for (name, desktop) in writers {
        desktop.write(name, name).await;
    }
    until(&all, "every write reaches all five", |desktop| {
        writers
            .iter()
            .all(|(name, _)| desktop.value(name).as_deref() == Some(*name))
    })
    .await;

    // The job is leased: one device does it, and a device that does not hold
    // the lease does nothing. The claim is workspace state, so every desktop
    // reads the same holder.
    let now = SystemTime::now();
    assert!(a2.takes_job(now), "the first claimant takes the free lease");
    let a2_id = a2.id();
    until(&all, "every desktop reads the claimant", |desktop| {
        desktop.job_holder(now) == Some(a2_id)
    })
    .await;
    assert!(
        !b1.takes_job(now) && !b2.takes_job(now),
        "a device that finds the lease held does nothing"
    );
    assert_eq!(
        a2.done.load(Ordering::Relaxed),
        1,
        "the job was done once, on the lease's holder"
    );

    // The holder's device goes away without a goodbye: its deadline passes,
    // and one of the others takes the work on from there.
    a2.leaves().await;
    let later = now + JOB_TTL + Duration::from_nanos(CLOCK_SKEW_NS) + Duration::from_secs(1);
    let remaining: [&Desktop; 4] = [&a1, &a3, &b1, &b2];
    assert!(
        a3.takes_job(later),
        "the first device to see the deadline passed takes the work"
    );
    let new_holder = a3.id();
    until(
        &remaining,
        "every desktop reads the new lease holder",
        |desktop| desktop.job_holder(later) == Some(new_holder),
    )
    .await;
    assert!(
        !b1.takes_job(later) && !b2.takes_job(later),
        "once one device took the work over, the others do nothing"
    );
    assert_eq!(
        (
            a3.done.load(Ordering::Relaxed),
            a1.done.load(Ordering::Relaxed),
            b1.done.load(Ordering::Relaxed),
            b2.done.load(Ordering::Relaxed),
        ),
        (1, 0, 0, 0),
        "the job is done once per term and nowhere else"
    );

    // A device leaving takes nothing of the rest with it: what the others
    // write still reaches each of them.
    b2.write("after-a2", "written with a2 gone").await;
    until(&remaining, "the rest keep carrying writes", |desktop| {
        desktop.value("after-a2").as_deref() == Some("written with a2 gone")
    })
    .await;

    for desktop in [a1, a3, b1, b2] {
        desktop.leaves().await;
    }
}

/// The desktop a workspace was made on founds its key group, though its own
/// service created the workspace: nobody else would, and the desktop could
/// seal nothing. A further desktop of the same person does not.
#[tokio::test(flavor = "multi_thread")]
async fn the_desktop_a_workspace_was_made_on_founds_its_key_group() {
    let directory = tempfile::tempdir().unwrap();
    let root = SigningKey::from_bytes(&[0x71; 32]);
    let (a1_key, a1_cert) = certify(&root, 0x72, DeviceCapabilities::member());
    let (a2_key, a2_cert) = certify(&root, 0x73, DeviceCapabilities::member());
    let desktops = [
        Desktop::start(directory.path(), "a1", a1_key, a1_cert).await,
        Desktop::start(directory.path(), "a2", a2_key, a2_cert).await,
    ];
    let [a1, a2] = &desktops;
    a1.founds().await;
    a2.enters_as_member(&a1.own_address().await).await;
    assert!(
        a1.founds_group(),
        "the desktop it was made on founds the group"
    );
    assert!(
        !a2.service.workspaces().hosts_here(workspace()).await,
        "a further desktop joins the group, served by the desktop it was made on"
    );
    for desktop in desktops {
        desktop.leaves().await;
    }
}

/// The desktop the workspace was made on writes to it once the others linked,
/// and its write reaches them, as every other desktop's does.
#[tokio::test(flavor = "multi_thread")]
async fn the_desktop_a_workspace_was_made_on_writes_to_it_after_the_others_linked() {
    let directory = tempfile::tempdir().unwrap();
    let desktops = Box::pin(held_by_five(directory.path())).await;
    let [a1, ..] = &desktops;
    a1.write("a1", "from the desktop the workspace was made on")
        .await;
    until(
        &desktops.each_ref(),
        "the write reaches all five",
        |desktop| {
            desktop.value("a1").as_deref() == Some("from the desktop the workspace was made on")
        },
    )
    .await;
    for desktop in desktops {
        desktop.leaves().await;
    }
}

/// The desktop the workspace was made on leaves, and the rest keep it: the
/// workspace is its person's, so that person's other desktops hold it too,
/// each on its own service, and every desktop whose link was to the one that
/// left links to a holder still up. A desktop of the coworker, who does not
/// govern the workspace, holds none of it, and still has every write.
#[tokio::test(flavor = "multi_thread")]
async fn the_rest_keep_the_workspace_when_the_desktop_it_was_made_on_leaves() {
    let directory = tempfile::tempdir().unwrap();
    let [a1, a2, a3, b1, b2] = Box::pin(held_by_five(directory.path())).await;

    // The workspace's person has their other desktops hold it too.
    for holder in [&a2, &a3] {
        a1.service
            .workspaces()
            .attach_server(
                WORKSPACE,
                holder.service.workspaces().device_cert().device_public_key,
                holder.service.node_addr(),
                CopyRole::KeyHolder,
            )
            .await
            .expect("another desktop of the workspace's person holds it too");
    }
    // The coworker does not govern the workspace: their desktop holds none of
    // it.
    assert!(
        a1.service
            .workspaces()
            .attach_server(
                WORKSPACE,
                b1.service.workspaces().device_cert().device_public_key,
                b1.service.node_addr(),
                CopyRole::KeyHolder,
            )
            .await
            .is_err(),
        "a desktop of someone who does not govern the workspace holds none of it"
    );
    a2.write("before", "written while every desktop was up")
        .await;
    let all: [&Desktop; 5] = [&a1, &a2, &a3, &b1, &b2];
    until(&all, "every desktop has the first write", |desktop| {
        desktop.value("before").as_deref() == Some("written while every desktop was up")
    })
    .await;

    // The desktop the workspace was made on goes away. A's desktops hold it
    // themselves; B's are served by one of A's from then on.
    a1.leaves().await;
    b1.enters_as_member(&a2.own_address().await).await;
    b2.enters_as_member(&a3.own_address().await).await;

    a3.write("after-a1", "written with the founder gone").await;
    b2.write("from-b2", "through another desktop").await;
    let rest: [&Desktop; 4] = [&a2, &a3, &b1, &b2];
    until(&rest, "the rest keep carrying writes", |desktop| {
        desktop.value("after-a1").as_deref() == Some("written with the founder gone")
            && desktop.value("from-b2").as_deref() == Some("through another desktop")
    })
    .await;

    for desktop in [a2, a3, b1, b2] {
        desktop.leaves().await;
    }
}

/// The desktop a workspace was made on hands it to another desktop of its
/// person and goes away at once, with no other copy of the workspace up. The
/// desktop it was handed to has every resource as it stood: a desktop that
/// enters the workspace after reads each of them, change for change, from it
/// alone, and still does once that desktop starts again from its files.
#[tokio::test(flavor = "multi_thread")]
async fn a_desktop_handed_the_workspace_keeps_all_of_it_when_the_one_that_handed_it_leaves_at_once()
{
    const RESOURCES: [&str; 3] = [DOCUMENT, "tab:2", "tab:3"];
    let directory = tempfile::tempdir().unwrap();
    let root = SigningKey::from_bytes(&[0x81; 32]);
    let (a1_key, a1_cert) = certify(&root, 0x82, DeviceCapabilities::member());
    let (a2_key, a2_cert) = certify(&root, 0x83, DeviceCapabilities::member());
    let a1 = Desktop::start(directory.path(), "a1", a1_key, a1_cert).await;
    let a2 = Desktop::start(directory.path(), "a2", a2_key.clone(), a2_cert.clone()).await;
    a1.founds().await;
    for (at, resource) in RESOURCES.iter().enumerate() {
        a1.starts(resource).await;
        a1.writes(resource, "title", &format!("resource {at}"))
            .await;
        a1.writes(resource, "body", &format!("what resource {at} says"))
            .await;
    }
    let made: Vec<_> = RESOURCES
        .iter()
        .map(|resource| a1.changes_of(resource).expect("the resource is written"))
        .collect();
    let has_all = |desktop: &Desktop| {
        RESOURCES
            .iter()
            .zip(&made)
            .all(|(resource, made)| desktop.changes_of(resource).as_ref() == Some(made))
    };

    // Another desktop of the person reads every resource from the desktop it
    // was made on, whose service has them all. It goes away then.
    let (seen_key, seen_cert) = certify(&root, 0x84, DeviceCapabilities::member());
    let seen = Desktop::start(directory.path(), "seen", seen_key, seen_cert).await;
    seen.enters_as_member(&a1.own_address().await).await;
    until(
        &[&seen],
        "the desktop it was made on serves all of it",
        has_all,
    )
    .await;
    seen.leaves().await;

    // The desktop it was made on hands it to the person's other desktop and
    // goes away straight after: no copy of the workspace but the one handed
    // over is up.
    a1.service
        .workspaces()
        .attach_server(
            WORKSPACE,
            a2.service.workspaces().device_cert().device_public_key,
            a2.service.node_addr(),
            CopyRole::KeyHolder,
        )
        .await
        .expect("the person's other desktop takes the workspace");
    a1.leaves().await;

    // What a page reads from the desktop handed the workspace, its service's
    // own copy, is all of it too, before it ever starts again.
    let served = a2.service.workspaces();
    let mut writes = served.document_writes();
    tilo_test_env::within(
        "the copy of the desktop handed the workspace holds all of it",
        async {
            loop {
                let mut all = true;
                for (resource, made) in RESOURCES.iter().zip(&made) {
                    let changes = served
                        .resource_document(WORKSPACE, APP, resource)
                        .await
                        .ok()
                        .flatten()
                        .map(|doc| {
                            AutoCommit::load(&doc)
                                .unwrap()
                                .get_changes(&[])
                                .into_iter()
                                .map(|change| change.raw_bytes().to_vec())
                                .collect::<std::collections::BTreeSet<_>>()
                        });
                    all &= changes.as_ref() == Some(made);
                }
                if all {
                    return;
                }
                // A write missed while this read is in the copy: read again.
                assert!(
                    writes.recv().await != Err(tokio::sync::broadcast::error::RecvError::Closed),
                    "the service stays up"
                );
            }
        },
    )
    .await;

    let (later_key, later_cert) = certify(&root, 0x85, DeviceCapabilities::member());
    let later = Desktop::start(directory.path(), "later", later_key, later_cert).await;
    later.enters_as_member(&a2.own_address().await).await;
    until(
        &[&later],
        "the desktop handed the workspace serves all of it",
        has_all,
    )
    .await;
    later.leaves().await;

    // From its files alone, after a restart, it serves all of it still.
    a2.leaves().await;
    let a2 = Desktop::start(directory.path(), "a2", a2_key, a2_cert).await;
    let (after_key, after_cert) = certify(&root, 0x86, DeviceCapabilities::member());
    let after = Desktop::start(directory.path(), "after", after_key, after_cert).await;
    after.enters_as_member(&a2.own_address().await).await;
    until(&[&after], "the restarted desktop serves all of it", has_all).await;
    after.leaves().await;
    a2.leaves().await;
}

/// The reader set of `desktop`'s person alone: what their own records seal under.
fn own_readers(desktop: &Desktop) -> String {
    collab_types::Readers::people([desktop.cert.user_public_key])
        .expect("a person")
        .text()
}

/// Whether `desktop`'s key service holds the keys of `readers`' group in `workspace` now.
async fn holds_keys_of(desktop: &Desktop, workspace: &str, readers: &str) -> bool {
    let keys = desktop
        .service
        .workspaces()
        .device_keys()
        .expect("the desktop keeps keys");
    // A lookup alone: it founds nothing and asks no one.
    matches!(
        keys.group_keys(workspace, readers, false).await,
        Some(Ok(_))
    )
}

/// The keys `desktop` writes the group of `readers` in `workspace` under, when it holds them: a
/// lookup alone, as [`holds_keys_of`].
async fn write_keys_of(
    desktop: &Desktop,
    workspace: &str,
    readers: &str,
) -> Option<collab_types::content_keys::ContentKeys> {
    let keys = desktop
        .service
        .workspaces()
        .device_keys()
        .expect("the desktop keeps keys");
    keys.group_keys(workspace, readers, false).await?.ok()
}

/// A copy a device keeps of a workspace made on another device founds no group of its own
/// beside the one the person's devices hold: asked to, it refuses in words. The device the
/// workspace was made on founds it.
#[tokio::test(flavor = "multi_thread")]
async fn a_kept_copy_of_a_workspace_made_elsewhere_refuses_to_found_its_persons_group() {
    let directory = tempfile::tempdir().unwrap();
    let root = SigningKey::from_bytes(&[0x91; 32]);
    let (a1_key, a1_cert) = certify(&root, 0x92, DeviceCapabilities::member());
    let (a2_key, a2_cert) = certify(&root, 0x93, DeviceCapabilities::member());
    let a1 = Desktop::start(directory.path(), "a1", a1_key, a1_cert).await;
    let a2 = Desktop::start(directory.path(), "a2", a2_key, a2_cert).await;
    a1.founds().await;
    a1.service
        .workspaces()
        .attach_server(
            WORKSPACE,
            a2.id(),
            a2.service.node_addr(),
            CopyRole::KeyHolder,
        )
        .await
        .expect("the person's other desktop keeps the workspace");
    assert!(
        a2.service.workspaces().hosts_here(workspace()).await,
        "the desktop handed the workspace keeps a copy of it"
    );
    let refused = a2
        .service
        .workspaces()
        .found_own_group(WORKSPACE)
        .await
        .expect_err("a kept copy of a workspace made elsewhere founds no group");
    assert!(
        refused.contains("never founds a second one"),
        "the refusal says why: {refused}"
    );
    a1.service
        .workspaces()
        .found_own_group(WORKSPACE)
        .await
        .expect("the desktop the workspace was made on founds its person's group");
    let readers = own_readers(&a1);
    tilo_test_env::within("the kept copy is let into the person's group", async {
        while !holds_keys_of(&a2, WORKSPACE, &readers).await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    a1.leaves().await;
    a2.leaves().await;
}

/// A server someone else runs keeps the person's workspace: its certificate is signed by no root
/// of the person's, so it is no device of theirs. It keeps the workspace's sealed records, and
/// never asks for, founds or holds the keys of the group the person's own record seals under,
/// nor is that record handed to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_another_root_certified_keeps_the_workspace_and_reads_none_of_the_persons() {
    const OWN: &str = "test.own";
    let directory = tempfile::tempdir().unwrap();
    let root = SigningKey::from_bytes(&[0xa1; 32]);
    let operator = SigningKey::from_bytes(&[0xb1; 32]);
    let (a1_key, a1_cert) = certify(&root, 0xa2, DeviceCapabilities::member());
    let (site_key, site_cert) = certify(&operator, 0xb2, DeviceCapabilities::member());
    let a1 = Desktop::start(directory.path(), "a1", a1_key, a1_cert).await;
    let site = Desktop::start_taking(
        directory.path(),
        "site",
        site_key,
        site_cert,
        Some(tilo_server_protocol::WorkSetting {
            from: tilo_server_protocol::WorkFrom::Anyone,
            ..tilo_server_protocol::WorkSetting::own_person()
        }),
    )
    .await;
    a1.founds().await;
    let readers = own_readers(&a1);
    let workspaces = a1.service.workspaces();
    let kind = tilo_workspace_service::workspaces::fixtures::declare_naming_kind(workspaces, OWN);
    tilo_workspace_service::workspaces::fixtures::write_store(
        workspaces,
        WORKSPACE,
        OWN,
        tilo_workspace_service::workspaces::fixtures::names_content(
            &kind,
            "private",
            "blob",
            &"ab".repeat(32),
            &readers,
            &hex::encode(a1.cert.user_public_key),
        ),
    )
    .await
    .expect("the person writes a record only they read");
    assert!(
        holds_keys_of(&a1, WORKSPACE, &readers).await,
        "the device the workspace was made on holds its person's group"
    );
    a1.service
        .workspaces()
        .attach_server(
            WORKSPACE,
            site.id(),
            site.service.node_addr(),
            CopyRole::KeyHolder,
        )
        .await
        .expect("the server someone else runs keeps the workspace");

    // What a copy keeps sealed, by app and document; the person's own record is filed under
    // their reader set.
    let sealed = |desktop: &Desktop| {
        let workspaces = desktop.service.workspaces().clone();
        async move {
            workspaces
                .state(WORKSPACE)
                .await
                .map(|peer| peer.sealed_routes())
                .unwrap_or_default()
        }
    };
    let filed = format!("{}/", collab_types::reader_set_name(&readers));
    let persons_own = |routes: &[(String, String)]| {
        routes
            .iter()
            .any(|(app, document)| app == OWN && document.starts_with(&filed))
    };
    let written = sealed(&a1).await;
    assert!(persons_own(&written), "the person's record is sealed");
    let workspace_own: Vec<_> = written
        .iter()
        .filter(|(app, _)| app == "tilo.workspace")
        .cloned()
        .collect();
    assert!(
        !workspace_own.is_empty(),
        "the workspace keeps sealed records of its own"
    );
    let kept = site.service.workspaces();
    tilo_test_env::within("the server keeps the workspace's sealed records", async {
        loop {
            let routes = sealed(&site).await;
            if workspace_own.iter().all(|route| routes.contains(route)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        !persons_own(&sealed(&site).await),
        "the person's own record is not handed to a server that is no device of theirs"
    );
    assert!(
        !holds_keys_of(&site, WORKSPACE, &readers).await,
        "the server holds no keys of the person's own group"
    );
    assert!(
        kept.still_arriving().waits.is_empty(),
        "the server waits on no device for the person's keys: it never asks for them"
    );
    let refused = kept
        .found_own_group(WORKSPACE)
        .await
        .expect_err("the server founds no group in the person's workspace");
    assert!(refused.contains("never founds"), "{refused}");
    a1.leaves().await;
    site.leaves().await;
}

/// A server someone else runs keeps the person's own workspace on their root's word: the
/// workspace certifies it under no root of the person's, so it never asks for, founds or holds
/// the keys of the group the person's own records seal under there.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_another_root_certified_reads_none_of_the_persons_workspace() {
    let directory = tempfile::tempdir().unwrap();
    let root = SigningKey::from_bytes(&[0xc1; 32]);
    let operator = SigningKey::from_bytes(&[0xd1; 32]);
    let (a1_key, a1_cert) = certify(&root, 0xc2, DeviceCapabilities::member());
    let (site_key, site_cert) = certify(&operator, 0xd2, DeviceCapabilities::member());
    let a1 = Desktop::start(directory.path(), "a1", a1_key, a1_cert).await;
    let site = Desktop::start_taking(
        directory.path(),
        "site",
        site_key,
        site_cert,
        Some(tilo_server_protocol::WorkSetting {
            from: tilo_server_protocol::WorkFrom::Anyone,
            ..tilo_server_protocol::WorkSetting::own_person()
        }),
    )
    .await;
    a1.founds().await;
    let own = tilo_server_protocol::servers::person_workspace_id(&a1.cert.user_public_key);
    let readers = own_readers(&a1);
    tilo_test_env::within("the person's device holds their own group", async {
        while !holds_keys_of(&a1, &own, &readers).await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let (person, host) = (hex::encode(a1.cert.user_public_key), hex::encode(site.id()));
    let said = tilo_action_policy::kept_for_statement(&person, &host, &own, 1);
    let word = ed25519_dalek::Signer::sign(&root, &said).to_bytes();
    let change = tilo_action_policy::Change::SetKeptFor {
        host,
        generation: 1,
        word: Some(hex::encode(word)),
    };
    let command =
        tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Member { change };
    (a1.service
        .workspaces()
        .change(&own, (&a1.cert, [7; 32]), command)
        .await)
        .expect("the person's root has the server keep it for them");
    a1.service
        .workspaces()
        .attach_server(
            &own,
            site.id(),
            site.service.node_addr(),
            CopyRole::KeyHolder,
        )
        .await
        .expect("the server someone else runs keeps the person's own workspace");
    let kept = site.service.workspaces();
    assert!(
        kept.state(&own).await.is_some(),
        "the server keeps the person's own workspace"
    );
    assert!(
        !holds_keys_of(&site, &own, &readers).await,
        "the server holds no keys of the person's own group"
    );
    assert!(
        kept.still_arriving().waits.is_empty(),
        "the server waits on no device for the person's keys: it never asks for them"
    );
    let refused = kept
        .found_own_group(&own)
        .await
        .expect_err("the server founds no group in the person's own workspace");
    assert!(refused.contains("never founds"), "{refused}");
    a1.leaves().await;
    site.leaves().await;
}

/// Two devices of a coworker, in a workspace another person made, each write a record only the
/// coworker reads at the same moment: no device of theirs made the workspace, so each may found
/// the group their own records seal under, and both do. They settle on one group: both write
/// under its keys.
#[tokio::test(flavor = "multi_thread")]
async fn a_coworkers_two_devices_writing_privately_at_once_settle_on_one_group() {
    const OWN: &str = "test.own";
    let directory = tempfile::tempdir().unwrap();
    let root_a = SigningKey::from_bytes(&[0xe1; 32]);
    let root_b = SigningKey::from_bytes(&[0xf1; 32]);
    let (a1_key, a1_cert) = certify(&root_a, 0xe2, DeviceCapabilities::member());
    let (b1_key, b1_cert) = certify(&root_b, 0xf2, DeviceCapabilities::member());
    let (b2_key, b2_cert) = certify(&root_b, 0xf3, DeviceCapabilities::member());
    let a1 = Desktop::start(directory.path(), "a1", a1_key, a1_cert).await;
    let b1 = Desktop::start(directory.path(), "b1", b1_key, b1_cert).await;
    let b2 = Desktop::start(directory.path(), "b2", b2_key, b2_cert).await;
    a1.founds().await;
    b1.joins(a1.invitation([2; 32]).await).await;
    b2.enters_as_member(&a1.own_address().await).await;
    let readers = own_readers(&b1);
    let invoker = hex::encode(b1.cert.user_public_key);
    let mut kinds = Vec::new();
    for desktop in [&a1, &b1, &b2] {
        kinds.push(
            tilo_workspace_service::workspaces::fixtures::declare_naming_kind(
                desktop.service.workspaces(),
                OWN,
            ),
        );
    }
    // The person who made the workspace has it run the app; the coworker's devices write into it
    // once they read that it does.
    tilo_workspace_service::workspaces::fixtures::runs_app(a1.service.workspaces(), WORKSPACE, OWN)
        .await
        .expect("the workspace runs the app");
    for desktop in [&b1, &b2] {
        let workspaces = desktop.service.workspaces();
        let runs = tokio::time::timeout(Duration::from_secs(30), async {
            while !workspaces
                .app_versions(WORKSPACE)
                .await
                .unwrap_or_default()
                .iter()
                .any(|installed| installed.release.app == OWN)
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(
            runs.is_ok(),
            "the coworker's devices read the app the workspace runs"
        );
    }
    let write = |desktop: &Desktop, id: &'static str| {
        let workspaces = desktop.service.workspaces().clone();
        let command = tilo_workspace_service::workspaces::fixtures::names_content(
            &kinds[0],
            id,
            "blob",
            &"cd".repeat(32),
            &readers,
            &invoker,
        );
        async move {
            tilo_workspace_service::workspaces::fixtures::write_store(
                &workspaces,
                WORKSPACE,
                OWN,
                command,
            )
            .await
            .expect("the coworker writes a record only they read");
        }
    };
    tokio::join!(write(&b1, "from-b1"), write(&b2, "from-b2"));
    // Both geneses met: the devices write under the keys of one group, never each under its own.
    let one_group = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let (first, second) = tokio::join!(
                write_keys_of(&b1, WORKSPACE, &readers),
                write_keys_of(&b2, WORKSPACE, &readers)
            );
            if let (Some(first), Some(second)) = (first, second)
                && first.same_write_key(&second)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        one_group.is_ok(),
        "the coworker's two devices settle on one group their own records seal under"
    );
    for desktop in [a1, b1, b2] {
        desktop.leaves().await;
    }
}

/// A holder that hears why its hold dials no holder of the workspace, and
/// nothing else.
struct Causes {
    reach: Reach,
    heard: Arc<(std::sync::Mutex<Vec<CannotDial>>, tokio::sync::Notify)>,
}

impl Holder for Causes {
    fn reach(&self) -> Reach {
        self.reach.clone()
    }

    fn dial_failed(
        &self,
        _via: TransportHint,
        reason: tilo_server_protocol::refusal::Refusal,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        panic!("the hold dialled a holder: {reason}");
    }

    fn cannot_dial(
        &self,
        cause: CannotDial,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        self.heard.0.lock().unwrap().push(cause);
        self.heard.1.notify_one();
        Box::pin(std::future::ready(()))
    }

    fn run(
        &self,
        _linked: Linked,
        _scope: Arc<Scope>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        panic!("the hold linked to a holder");
    }
}

/// Why the hold of `desktop`'s workspace, as `identity`, with its own
/// service running or not (`own_host`), dials none of its holders: the first
/// cause it reports, and the one it reports again once retried.
async fn why_no_dial(
    desktop: &Desktop,
    identity: Option<DeviceIdentity>,
    own_host: bool,
) -> (CannotDial, CannotDial) {
    let heard = Arc::new((
        std::sync::Mutex::new(Vec::new()),
        tokio::sync::Notify::new(),
    ));
    let hearing = Arc::clone(&heard);
    let holder = Causes {
        reach: Reach {
            endpoint: desktop.endpoint.clone(),
            own_host: own_host.then(|| Arc::clone(&desktop.service) as Arc<dyn OwnHost>),
        },
        heard,
    };
    let connect = Connect::new(desktop.owner.clone(), workspace()).expect("enrolled here");
    let link = Arc::new(Link::default());
    let holding = tokio::spawn({
        let link = Arc::clone(&link);
        async move {
            tilo_peer_state::owner::session::hold(connect, identity, &holder, &link).await;
        }
    });
    let said = |index: usize| {
        let hearing = Arc::clone(&hearing);
        async move {
            loop {
                let notified = hearing.1.notified();
                if let Some(cause) = hearing.0.lock().unwrap().get(index) {
                    return *cause;
                }
                notified.await;
            }
        }
    };
    let first = tokio::time::timeout(Duration::from_secs(30), said(0))
        .await
        .expect("the hold says why it dials nothing");
    link.retry();
    let again = tokio::time::timeout(Duration::from_secs(30), said(1))
        .await
        .expect("a retried hold says why again");
    holding.abort();
    (first, again)
}

async fn founded(directory: &Path) -> Desktop {
    let root = SigningKey::from_bytes(&[0x71; 32]);
    let (key, cert) = certify(&root, 0x72, DeviceCapabilities::member());
    let desktop = Desktop::start(directory, "founder", key, cert).await;
    desktop.founds().await;
    desktop
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hold_with_no_identity_says_so_each_time_it_is_retried() {
    let directory = tempfile::tempdir().unwrap();
    let desktop = founded(directory.path()).await;
    let heard = why_no_dial(&desktop, None, true).await;
    drop(desktop);
    assert_eq!(heard, (CannotDial::NoIdentity, CannotDial::NoIdentity));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_workspace_on_this_device_whose_service_is_not_open_says_so() {
    let directory = tempfile::tempdir().unwrap();
    let desktop = founded(directory.path()).await;
    let heard = why_no_dial(&desktop, Some(desktop.identity()), false).await;
    drop(desktop);
    assert_eq!(
        heard,
        (CannotDial::OwnServiceStopped, CannotDial::OwnServiceStopped)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_the_workspace_does_not_take_and_cannot_renew_says_so() {
    let directory = tempfile::tempdir().unwrap();
    let desktop = founded(directory.path()).await;
    // Another device of another person holds this copy: its certificate is
    // not the one the workspace enrolled, and nothing renews it.
    let (key, cert) = certify(
        &SigningKey::from_bytes(&[0x73; 32]),
        0x74,
        DeviceCapabilities::member(),
    );
    let stranger = DeviceIdentity::kept(cert, key);
    let heard = why_no_dial(&desktop, Some(stranger), true).await;
    drop(desktop);
    assert_eq!(heard, (CannotDial::NotRenewed, CannotDial::NotRenewed));
}

/// Wait until `desktop` writes the workspace's own group under an epoch past `past`.
async fn epoch_past(desktop: &Desktop, past: u64) {
    tilo_test_env::within("the desktop holds keys of an epoch past the first", async {
        loop {
            if let Some(keys) = write_keys_of(desktop, WORKSPACE, collab_types::EVERY_MEMBER).await
                && keys.epoch() > past
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// A write sealed before anyone else joined the workspace is read by every device that joins
/// after: each joining device rotates the workspace's group past the epoch the write was sealed
/// under, and the keys a newcomer is let in with open that older epoch through the group's chain
/// of epochs, never by having the write sealed again.
#[tokio::test(flavor = "multi_thread")]
async fn a_desktop_that_joins_after_a_rotation_reads_what_was_sealed_under_the_epoch_before() {
    let directory = tempfile::tempdir().unwrap();
    let root_a = SigningKey::from_bytes(&[0xc1; 32]);
    let root_b = SigningKey::from_bytes(&[0xd1; 32]);
    let (a1_key, a1_cert) = certify(&root_a, 0xc2, DeviceCapabilities::member());
    let (a2_key, a2_cert) = certify(&root_a, 0xc3, DeviceCapabilities::member());
    let (b1_key, b1_cert) = certify(&root_b, 0xd2, DeviceCapabilities::member());
    let a1 = Desktop::start(directory.path(), "a1", a1_key, a1_cert).await;
    a1.founds().await;
    a1.starts(DOCUMENT).await;
    a1.write("before", "sealed before anyone joined").await;
    let first = write_keys_of(&a1, WORKSPACE, collab_types::EVERY_MEMBER)
        .await
        .expect("the desktop the workspace was made on holds its group's keys")
        .epoch();
    assert_eq!(
        a1.sealed_epochs(),
        std::collections::BTreeSet::from([first]),
        "the record is sealed under the group's first epoch alone"
    );

    // The person's other desktop enters, and a coworker joins from an invitation.
    let a2 = Desktop::start(directory.path(), "a2", a2_key, a2_cert).await;
    a2.enters_as_member(&a1.own_address().await).await;
    let b1 = Desktop::start(directory.path(), "b1", b1_key, b1_cert).await;
    b1.joins(a1.invitation([2; 32]).await).await;
    until(
        &[&a2, &b1],
        "each newcomer reads the earlier write",
        |desktop| desktop.value("before").as_deref() == Some("sealed before anyone joined"),
    )
    .await;
    // Joining rotated the group: every device writes under an epoch past the first.
    for desktop in [&a1, &a2, &b1] {
        epoch_past(desktop, first).await;
    }
    for newcomer in [&a2, &b1] {
        assert!(
            newcomer.sealed_epochs().contains(&first),
            "the newcomer reads the write as it was sealed, under the epoch before it joined"
        );
    }
    for desktop in [a1, a2, b1] {
        desktop.leaves().await;
    }
}
