#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]

//! An app the person's shell launched, on the connection the shell attests and hands the device's
//! daemon over its link: served by the daemon as that app from then on.

use super::seat;
use super::*;
use crate::services::{Caller, PublishedResources, Reading, ResourceWatch};
use crate::shell::{ShellActions, ShellCaller, ShellDispatch, ShellLinks, ShellServices};
use ed25519_dalek::SigningKey;
use runtime_collab::wire::{
    Call, Event, FRAMING, HostFrame, InvocationCall, Operation, Publication, Receipt, Record,
    Reply, Service, Topic,
};
use tilo_actions::remote::asked::{PressPoint, PressRect, Pressed};
use tilo_peer_state::workspace_documents::{
    DeviceWrites, DocumentPort, DocumentRead, DocumentServing, DocumentWrite, DocumentWriting,
};
use tilo_workspace_service::workspaces::Workspaces;

/// Files: the person's app list is its only, and the shell's host keeps that list.
const APP: &str = tilo_app_id::apps::FILE_EXPLORER;
const RECORD: &str = "the-shelf";
/// What the daemon keeps of the app's record.
const KEPT: &[u8] = b"the record as the daemon keeps it";
/// The Browser app's id, and the page whose prompts it raises.
const BROWSER: &str = "so.tilo.browser";
const PAGE: &str = "tl:so.tilo.browser:page-1";
/// The window the Browser runs in.
const WINDOW: u64 = 42;
/// A second tab of the process whose launch ticket names WINDOW.
const CHILD_WINDOW: u64 = 43;

fn device(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed.wrapping_add(100); 32])
}

fn root(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

/// A launch a host's launcher recorded: its process, the app, its workspace, and the window it
/// runs in, if one.
type Launch = (u32, String, String, Option<u64>);

/// The processes a host launched, as its launcher recorded them, each with the window it runs
/// in, if one.
#[derive(Default)]
struct Launched(Mutex<Vec<Launch>>, Mutex<Vec<u64>>);

impl Launched {
    fn record(&self, pid: u32, app: &str, workspace: &str) {
        self.record_in(pid, app, workspace, None);
    }

    /// `app` launched as `pid` in `workspace`, into the shell's window `window`.
    fn record_in(&self, pid: u32, app: &str, workspace: &str, window: Option<u64>) {
        self.0
            .lock()
            .unwrap()
            .push((pid, app.to_owned(), workspace.to_owned(), window));
    }

    /// The most recent window the seat just connected. The process's ticket below still
    /// names its first window, as it does when the Browser opens a tab in the same process.
    fn window_of(&self, pid: u32, app: &str, workspace: &str) -> Option<u64> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(at, a, w, _)| *at == pid && a == app && w == workspace)
            .and_then(|(.., window)| *window)
    }

    /// The ticket the device's launcher recorded the launch of `app` as `pid` in `workspace`
    /// under: its place in the record, counted from one.
    fn ticket_of(&self, pid: u32, app: &str, workspace: &str) -> Option<u64> {
        let at = self
            .0
            .lock()
            .unwrap()
            .iter()
            .position(|(at, a, w, _)| *at == pid && a == app && w == workspace)?;
        u64::try_from(at).ok()?.checked_add(1)
    }
}

/// The device's launcher, which decided each launch these tests record: what a connection the
/// shell vouches for by its ticket is admitted as.
impl crate::shell::ShellLauncher for Launched {
    /// Decides a launch of [`APP`] as the order with ticket 70, and refuses every other.
    fn launch(
        &self,
        ask: runtime_collab::wire::shell::LaunchAsk,
    ) -> Result<runtime_collab::wire::shell::LaunchOrder, String> {
        if ask.app != APP {
            return Err("this device launches nothing else for its shell".into());
        }
        Ok(runtime_collab::wire::shell::LaunchOrder {
            ticket: 70,
            app: ask.app.clone(),
            title: ask.app,
            workspace: ask.workspace,
            window: ask.window,
            windowless: ask.windowless,
            command: runtime_collab::wire::shell::OrderCommand::Hosted,
        })
    }

    /// Keeps the launches a link that ended left unstarted.
    fn link_ended(&self, tickets: &[u64]) {
        self.1.lock().unwrap().extend_from_slice(tickets);
    }

    fn orders(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Vec<runtime_collab::wire::shell::LaunchOrder>> + Send>,
    > {
        Box::pin(std::future::pending())
    }

    fn started(
        &self,
        ticket: u64,
        _: u32,
        _: Option<u64>,
        _: runtime_portal::descriptors::Owned,
    ) -> Result<(), String> {
        Err(format!("no launch {ticket} was ordered of this shell"))
    }

    fn event(
        &self,
        ticket: u64,
        _: runtime_collab::wire::shell::LaunchEvent,
    ) -> Result<(), String> {
        Err(format!("no launch {ticket} was ordered of this shell"))
    }

    fn adopt(
        &self,
        adopt: runtime_collab::wire::shell::Adopt,
        _: runtime_portal::descriptors::Owned,
    ) -> Result<u64, String> {
        Err(format!("{} is adopted by no launcher here", adopt.app))
    }

    fn admitted(&self, ticket: u64) -> Option<crate::shell::AdmittedLaunch> {
        let (_, app, workspace, window) = self
            .0
            .lock()
            .unwrap()
            .get(usize::try_from(ticket).ok()?.checked_sub(1)?)?
            .clone();
        Some(crate::shell::AdmittedLaunch {
            app,
            workspace,
            window,
            windowless: false,
            member: None,
        })
    }
}

impl crate::services::LauncherServices for Launched {
    /// The Browser is installed, under the name its manifest gives it.
    fn applications(&self) -> Vec<crate::services::LaunchableApplication> {
        vec![crate::services::LaunchableApplication {
            package_id: "so.tilo.browser".into(),
            display_name: "Browser".into(),
            unconfined: false,
            offers: Vec::new(),
            capabilities: Vec::new(),
            surface: None,
        }]
    }
    fn launch(
        &self,
        _: &str,
        _: &tilo_desktop_model::Workspace,
        _: Option<&str>,
        _: &crate::services::LaunchPlace,
    ) -> Result<(), String> {
        Err("this host launches nothing".into())
    }
    fn attest_process(&self, pid: u32, app: &str, workspace: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .iter()
            .any(|(at, a, w, _)| *at == pid && a == app && w == workspace)
    }
    fn authenticated_launch(
        &self,
        pid: u32,
        app: &str,
        workspace: &str,
        _window_instance: Option<u64>,
    ) -> Result<Option<crate::services::AuthenticatedApplicationLaunch>, String> {
        Ok(self.attest_process(pid, app, workspace).then_some(
            crate::services::AuthenticatedApplicationLaunch {
                continuation_instance: self.window_of(pid, app, workspace),
                launch_ticket: self.ticket_of(pid, app, workspace),
                windowless: false,
                opened_for: None,
                opened_with: None,
            },
        ))
    }
}

/// The daemon's own documents, which these tests read only through an app's channel.
struct NoDocuments;

impl DocumentPort for NoDocuments {
    fn read(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: Option<&[[u8; 32]]>,
    ) -> Result<DocumentRead, String> {
        Ok(DocumentRead::Absent)
    }
    fn listing(&self, _: &str) -> Result<Vec<tilo_actions::remote::ListedResource>, String> {
        Ok(Vec::new())
    }
    fn holds(&self, _: &str, _: &str, _: &str) -> bool {
        false
    }
    fn workspaces(&self) -> Vec<String> {
        Vec::new()
    }
}

impl DeviceWrites for NoDocuments {
    fn write(&self, _: &str, _: &[u8], _: DocumentWriting<'_>) -> DocumentWrite {
        Box::pin(std::future::ready(Err(
            tilo_peer_state::owner::WriteRefusal::HistoryFull {
                app: String::new(),
                record: String::new(),
            },
        )))
    }
    fn served(&self, _: &str, _: &[(&str, &str)]) -> Option<DocumentServing> {
        None
    }
}

impl ShellActions for NoDocuments {
    fn dispatch(
        &self,
        _: &ShellCaller,
        _: Option<String>,
        _: Option<runtime_collab::wire::shell::ShellPress>,
    ) -> ShellDispatch {
        Box::pin(std::future::ready(Err("no actions here".to_owned())))
    }
}

/// The resources a host publishes: Quick Settings' changes taken, nothing to read.
struct Published;

impl PublishedResources for Published {
    fn snapshot(
        &self,
        _: &Caller,
        _: &str,
    ) -> tokio::sync::oneshot::Receiver<Result<Reading, String>> {
        let (reply, answered) = tokio::sync::oneshot::channel();
        let _ = reply.send(Ok((0, None)));
        answered
    }
    fn watch(
        &self,
        _: &Caller,
        _: &str,
        _: tokio::sync::mpsc::UnboundedSender<Event>,
    ) -> Result<ResourceWatch, String> {
        Err("nothing is watched here".to_owned())
    }
    fn unwatch(&self, _: ResourceWatch) {}
    fn invoke(
        &self,
        _: &Caller,
        resource: &str,
        action: &str,
        _: Vec<u8>,
    ) -> tokio::sync::oneshot::Receiver<Receipt> {
        let (reply, answered) = tokio::sync::oneshot::channel();
        let _ = reply.send(if (resource, action) == ("sound", "set-volume") {
            Receipt::Accepted
        } else {
            Receipt::Refused {
                code: "unknown_action".to_owned(),
                message: format!("{resource}#{action}"),
            }
        });
        answered
    }
}

/// The app's record as the daemon's store keeps it.
struct DaemonReads;

/// The device's reader of records, as a device decides them: the shell tests' apps read their
/// own records and no other app's, which each join already admitted.
struct ReadsAsTheDevice;

impl tilo_actions::remote::ResourceReads for ReadsAsTheDevice {
    fn may_read<'a>(
        &'a self,
        _: &'a tilo_actions::remote::Caller,
        _: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn may_write<'a>(
        &'a self,
        _: &'a tilo_actions::remote::Caller,
        _: &'a tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn answer_read(
        self: std::sync::Arc<Self>,
        _: &tilo_actions::remote::Caller,
        correlation: u64,
        _: tilo_actions::remote::ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer {
        Box::pin(std::future::ready(
            tilo_actions::remote::RemoteActionMessage::ResourceReading {
                correlation,
                result: Err(tilo_actions::remote::ActionCallError::Unavailable {
                    reason: "the shell fixture answers records on their routes".into(),
                }),
            },
        ))
    }
}

impl crate::services::ResourceServices for DaemonReads {
    fn command(&self, decided: crate::services::Decided) -> crate::services::ResourceAnswer {
        use collab_types::store::wire::{Command, Reply};
        let command = decided.into_parts().1;
        match command {
            Command::RecordChanges { from, .. } => Box::pin(async move {
                Reply::record_page(KEPT, Vec::new(), from)
                    .ok_or_else(|| "the page starts past the record".to_owned())
            }),
            Command::RecordSealed => Box::pin(async { Ok(Reply::Sealed { sealed: true }) }),
            _ => Box::pin(async { Err("the daemon fixture answers record reads".to_owned()) }),
        }
    }
}

/// The device's daemon, its shell linked to it, and the shell's app socket with the launches the
/// shell recorded.
struct Device {
    dir: tempfile::TempDir,
    /// The host holding the person's record, kept for the run of the tests that use it.
    record_host: tilo_workspace_service::workspaces::fixtures::TestHost,
    /// The device's daemon, kept for the run of the tests that use it and served records by
    /// [`Device::serve_records_as_the_device`].
    daemon: crate::collab_broker::BrokerHandle,
    daemon_socket: PathBuf,
    workspace: String,
    links: Arc<ShellLinks>,
    shell: runtime_collab::ShellClient,
    seat: seat::AppSocket,
    seat_socket: PathBuf,
    launched: Arc<Launched>,
    /// How many connections reached the device's processes.
    reached_processes: Arc<std::sync::atomic::AtomicUsize>,
}

async fn device_with_shell() -> Device {
    device_carrying(Some(echoed_live()), None).await
}

/// A device whose daemon carries no live session and serves the shell's link what `published`
/// publishes.
async fn device_publishing(published: Arc<dyn PublishedResources>) -> Device {
    device_serving(None, None, Some(published)).await
}

/// The device's live session as the daemon carries a shell's link into it: each byte the link
/// sends comes back on it, until the shell closes it.
fn echoed_live() -> crate::shell::LiveLinks {
    Arc::new(|stream: tilo_socket::tokio::Stream| {
        Box::pin(async move {
            let (mut read, mut write) = stream.into_split();
            let _ = tokio::io::copy(&mut read, &mut write).await;
        })
    })
}

/// A device whose daemon carries its shell's live links with `live`, or runs no live session, and
/// serves its packages' native parts with `native_parts`, or none.
async fn device_carrying(
    live: Option<crate::shell::LiveLinks>,
    native_parts: Option<crate::shell::ShellNativeParts>,
) -> Device {
    device_serving(live, native_parts, None).await
}

/// [`device_carrying`], with the shell's link served what `published` publishes, or nothing.
async fn device_serving(
    live: Option<crate::shell::LiveLinks>,
    native_parts: Option<crate::shell::ShellNativeParts>,
    published: Option<Arc<dyn PublishedResources>>,
) -> Device {
    device_serving_by(live, native_parts, published, false).await
}

/// [`device_serving`], its tree announcing its writes when `announces` says a shell's host does.
async fn device_serving_by(
    live: Option<crate::shell::LiveLinks>,
    native_parts: Option<crate::shell::ShellNativeParts>,
    published: Option<Arc<dyn PublishedResources>>,
    announces: bool,
) -> Device {
    let dir = tempfile::tempdir().unwrap();
    super::tests::secure_socket_parent(dir.path()).unwrap();
    let (key, cert) = tilo_workspace_service::workspaces::fixtures::hosting_device();
    let host = tilo_workspace_service::workspaces::fixtures::test_host(
        &dir.path().join("host"),
        &key,
        &cert,
    )
    .await;
    // The workspace the device keeps, as its daemon keeps the ones its person is in: a call
    // that waits for them is kept in the workspace's own record of the calls that wait.
    let id = host.workspaces().create("Shelves").await.unwrap().workspace;
    let mut workspace = crate::test_support::Workspace::new(
        crate::test_support::WorkspaceId::parse(&id).unwrap(),
        "Shelves",
    );
    workspace.policy.add_member(
        person_id_for_root(root(3).verifying_key().to_bytes()),
        crate::test_support::Role::Editor,
    );
    let mut tree = crate::test_support::WorkspaceTree::default();
    tree.workspaces.push(workspace);
    let membership = tree.shared();
    let authority: crate::services::WorkspaceAuthorityHandle = if announces {
        Arc::new(crate::test_support::Announcing(membership.clone()))
    } else {
        membership.authority()
    };
    let trusted = || Some(Arc::new(vec![device(3).verifying_key().to_bytes()]));

    let daemon_socket = dir.path().join("daemon.sock");
    let links = Arc::new(ShellLinks::default());
    let reached_processes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    links.serve_processes(processes_fake(Arc::clone(&reached_processes)));
    let launched = Arc::new(Launched::default());
    let daemon = crate::collab_broker::spawn_with_test_services(
        daemon_socket.clone(),
        Some(authority),
        PeerPublisher::disabled(),
        None,
        ProcessServices {
            resources: Some(Arc::new(DaemonReads)),
            published: Some(Arc::new(Published)),
            shell: Some(Arc::new(ShellServices {
                links: Arc::clone(&links),
                socket: daemon_socket.clone(),
                documents: Arc::new(NoDocuments),
                writes: Arc::new(NoDocuments),
                document_writes: Arc::new(|| tokio::sync::broadcast::channel(1).1),
                actions: Arc::new(NoDocuments),
                standing: Arc::new(Published),
                published,
                workspaces: host.workspaces().clone(),
                device_itself: crate::services::DeviceSelf::of_the_device_key(
                    ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
                ),
                identity: None,
                api: None,
                native_parts,
                live,
                vpn: None,
                speakers: None,
                speaking: None,
                launcher: Some(Arc::clone(&launched) as _),
                agent_sessions: None,
            })),
            // A person's call an app makes is admitted with its evidence, as on a device.
            journal_root: Some(dir.path().join("invocations")),
            // What is installed here, as the device's launcher knows it.
            launcher: Some(Arc::clone(&launched) as _),
            ..membership.services()
        },
        trusted(),
        Arc::new(FanoutState::new()),
    )
    .unwrap();
    acting_as_the_person(&daemon);

    // The link the daemon makes for the shell it starts.
    let secret = links.make(ShellCaller {
        person: root(3).verifying_key().to_bytes(),
    });
    let mut opening = runtime_collab::wire::shell::SHELL_MAGIC.to_vec();
    opening.extend_from_slice(&secret);
    let shell = runtime_collab::ShellClient::open(
        Endpoint::connect(&daemon_socket, &opening).await.stream,
        tilo_action_calls::serve,
    )
    .0;
    let seat_socket = dir.path().join("seat.sock");
    let seat = seat::AppSocket::bind(&seat_socket).unwrap();
    Device {
        dir,
        record_host: host,
        daemon,
        daemon_socket,
        workspace: id,
        links,
        shell,
        seat,
        seat_socket,
        launched,
        reached_processes,
    }
}

/// The device's person, whom every app `daemon` launched acts as.
fn acting_as_the_person(daemon: &crate::collab_broker::BrokerHandle) {
    assert!(
        daemon
            .fanout
            .app_broker()
            .unwrap()
            .certificate_authority
            .set(Arc::new(
                crate::test_support::TestAuthority::for_device_cert(
                    super::tests::device_certificate(&root(3), &device(3)),
                )
            ))
            .is_ok()
    );
}

impl Device {
    /// The device's reader of records, served only where a test reads a record through the store.
    fn serve_records_as_the_device(&self) {
        self.daemon
            .fanout
            .app_broker()
            .unwrap()
            .serve_records(Arc::new(ReadsAsTheDevice));
    }

    /// An app connecting to the shell's app socket with its launcher's `opening`: the app's
    /// end, and the shell's taking of it, attested by its launches and handed to the daemon as
    /// the seat does.
    async fn app(
        &self,
        opening: &[u8],
    ) -> (Endpoint, std::pin::Pin<Box<dyn Future<Output = ()> + '_>>) {
        let listener = self.seat.listener().unwrap();
        let app = Endpoint::connect(&self.seat_socket, opening).await;
        (app, Box::pin(self.take(listener)))
    }

    async fn take(&self, listener: tokio::net::UnixListener) {
        let (stream, _) = listener.accept().await.unwrap();
        let launcher: Arc<dyn crate::services::LauncherServices> = Arc::clone(&self.launched) as _;
        match seat::attest(stream, launcher).await {
            seat::Attested::App {
                connection,
                app: vouched,
                process,
            } => self
                .shell
                .vouch(connection, Some((vouched, process)))
                .await
                .unwrap(),
            seat::Attested::Unnamed(connection) => {
                self.shell.vouch(connection, None).await.unwrap();
            }
            seat::Attested::Refused => {}
        }
    }
}

/// The device's tilolang processes as the dispatch reaches them: each connection counted in
/// `reached`, and its one ask answered as no process running.
fn processes_fake(reached: Arc<std::sync::atomic::AtomicUsize>) -> crate::shell::ShellProcesses {
    use runtime_portal::device_processes::{FromDevice, ToDevice};
    use runtime_portal::packet::Packet as _;
    Arc::new(move |connection, _seat| {
        reached.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::thread::spawn(move || {
            if matches!(ToDevice::receive(&connection), Ok(Some(ToDevice::Running))) {
                FromDevice::Running(Vec::new()).send(&connection).unwrap();
            }
        });
    })
}

/// An endpoint speaking the wire on its connection.
struct Endpoint {
    stream: tokio::net::UnixStream,
    next: u64,
}

impl Endpoint {
    /// Connected at `socket`, opening with `opening`: what its launcher or its shell wrote first.
    async fn connect(socket: &Path, opening: &[u8]) -> Self {
        use tokio::io::AsyncWriteExt as _;
        let mut stream = tokio::net::UnixStream::connect(socket).await.unwrap();
        stream.write_all(opening).await.unwrap();
        Self { stream, next: 1 }
    }

    async fn call(&mut self, request: Operation) -> Result<Reply, String> {
        use tokio::io::AsyncWriteExt as _;
        let id = self.next;
        self.next = self.next.wrapping_add(1);
        FRAMING
            .write_value_async(&mut self.stream, &Call { id, request })
            .await
            .unwrap();
        self.stream.flush().await.unwrap();
        loop {
            let frame = tilo_test_env::within("the host's answer", async {
                FRAMING
                    .read_value_async::<_, HostFrame>(&mut self.stream)
                    .await
            })
            .await
            .unwrap()
            .expect("the host keeps the connection open");
            if let HostFrame::Reply {
                id: answered,
                result,
            } = frame
                && answered == id
            {
                return result;
            }
        }
    }

    /// The next frame the host sends this endpoint.
    async fn frame(&mut self) -> HostFrame {
        tilo_test_env::within("the host's next frame", async {
            FRAMING
                .read_value_async::<_, HostFrame>(&mut self.stream)
                .await
        })
        .await
        .unwrap()
        .expect("the host keeps the connection open")
    }

    /// The app's record in `workspace`, which its first call naming it opens.
    async fn open(&mut self, workspace: &str) -> Result<Record, String> {
        self.open_as(APP, workspace).await
    }

    /// `app`'s record in `workspace`, as the app the endpoint's launch named: its first call
    /// naming the record opens it.
    async fn open_as(&mut self, app: &str, workspace: &str) -> Result<Record, String> {
        let record = Record::new(CrdtRoute::record(app, workspace, RECORD).channel_key(), "");
        self.call(Operation::Command {
            record: record.clone(),
            service: Service::Resources,
            body: serde_json::to_vec(&collab_types::store::wire::Command::RecordSealed).unwrap(),
            on_behalf_of: Vec::new(),
        })
        .await
        .map(|_| record)
    }
}

/// What tilo-launcher writes first for `app` in `workspace`.
fn launch_opening(app: &str, workspace: &str) -> Vec<u8> {
    let handoff = serde_json::to_vec(&serde_json::json!({
        "protocol": launcher::services::COLLAB_LAUNCH_PROTOCOL_VERSION,
        "app_id": app,
        "workspace_id": workspace,
    }))
    .unwrap();
    let mut opening = launcher::services::COLLAB_LAUNCH_MAGIC.to_vec();
    opening.extend(
        launcher::services::COLLAB_LAUNCH_FRAMING
            .encode(&handoff)
            .unwrap(),
    );
    opening
}

/// An app the shell launched is attested by the shell and handed to the daemon, which answers it
/// as that app from then on: its record as the daemon keeps it, and the device's published
/// resources.
#[tokio::test(flavor = "current_thread")]
async fn an_app_the_shell_launched_is_served_by_the_daemon() {
    let device = device_with_shell().await;
    device.serve_records_as_the_device();
    device
        .launched
        .record(std::process::id(), APP, &device.workspace);
    let (mut app, taken) = device.app(&launch_opening(APP, &device.workspace)).await;
    taken.await;
    let opened = app.open(&device.workspace).await;
    let Ok(record) = opened else {
        panic!("the app opens its record: {opened:?}");
    };
    let open = serde_json::to_vec(&collab_types::store::wire::Command::RecordChanges {
        record: None,
        after: Vec::new(),
        from: 0,
    })
    .unwrap();
    let read = app
        .call(Operation::Command {
            record,
            service: Service::Resources,
            body: open,
            on_behalf_of: Vec::new(),
        })
        .await;
    let Ok(Reply::Answer(answer)) = read else {
        panic!("the record reads: {read:?}");
    };
    match serde_json::from_slice::<collab_types::store::wire::Reply>(&answer).unwrap() {
        collab_types::store::wire::Reply::RecordChanges { changes, .. } => {
            assert_eq!(changes.0, KEPT);
        }
        other => panic!("the daemon's record, not {other:?}"),
    }
    let Ok(Reply::Opened(services)) = app.call(Operation::Services).await else {
        panic!("the device's published resources open");
    };
    assert_eq!(
        app.call(Operation::Invoke {
            services,
            resource: "sound".into(),
            action: "set-volume".into(),
            arguments: br#"{"level":0.4}"#.to_vec(),
        })
        .await,
        Ok(Reply::Receipt(Receipt::Accepted))
    );
}

/// A process the shell never launched is refused at the shell's socket, saying why, and nothing
/// of it reaches the daemon.
#[tokio::test(flavor = "current_thread")]
async fn a_launch_the_shell_never_recorded_is_refused() {
    let device = device_with_shell().await;
    let (mut app, taken) = device.app(&launch_opening(APP, &device.workspace)).await;
    let ((), joined) = tokio::join!(taken, app.open(&device.workspace));
    let refused = joined.unwrap_err();
    assert!(
        refused.contains("is not one this computer made"),
        "{refused}"
    );
}

/// A vouch is for a connection the shell handed over on its own link: one naming a descriptor the
/// link never carried admits nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_vouch_for_a_connection_never_handed_over_is_refused() {
    let device = device_with_shell().await;
    let refused = device
        .shell
        .call(runtime_collab::wire::shell::ShellCall::Vouch(
            runtime_collab::wire::shell::Vouch {
                connection: 40,
                app: Some(runtime_collab::wire::shell::VouchedApp {
                    ticket: 1,
                    process: 41,
                    question_window: None,
                }),
                to: runtime_collab::wire::shell::HandedTo::Collaboration,
                program: None,
            },
        ))
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("handed no connection"),
        "{refused}"
    );
}

/// Knowing another window's number and ticket gives an unseated shell
/// no attachment. Refusal also closes the descriptor it handed over.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "current_thread")]
async fn a_browser_page_cannot_be_retained_on_another_shell_link() {
    use std::io::Read as _;
    let device = device_with_shell().await;
    let pid = std::process::id();
    device
        .launched
        .record_in(pid, BROWSER, &device.workspace, Some(WINDOW));
    let ticket = device
        .launched
        .ticket_of(pid, BROWSER, &device.workspace)
        .unwrap();
    for restore in [false, true] {
        let (mut held, other) = tilo_socket::pair().unwrap();
        held.set_read_timeout(Some(tilo_test_env::hang_bound()))
            .unwrap();
        let refusal = device
            .shell
            .retain_page(
                ticket,
                CHILD_WINDOW,
                "root-pages/one",
                other.into(),
                restore,
            )
            .await
            .unwrap_err();
        assert!(
            refusal
                .to_string()
                .contains("no matching live Browser window"),
            "{refusal}"
        );
        assert_eq!(held.read(&mut [0]).unwrap(), 0);
        assert!(
            device
                .shell
                .confirm_page(ticket, CHILD_WINDOW, "root-pages/one")
                .await
                .is_err()
        );
        assert!(
            device
                .shell
                .release_page(ticket, CHILD_WINDOW)
                .await
                .is_err()
        );
    }
}

/// A link of the shell's live session is one end of a pair the shell hands over on its own link:
/// the daemon carries the other into the device's live session, and what the shell sends on its
/// end comes back from there.
#[tokio::test(flavor = "current_thread")]
async fn the_daemon_carries_a_live_link_the_shell_hands_over() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let device = device_with_shell().await;
    let mut link = device.shell.live().await.unwrap();
    link.write_all(b"voice before video").await.unwrap();
    let mut heard = [0_u8; 18];
    link.read_exact(&mut heard).await.unwrap();
    assert_eq!(&heard, b"voice before video");
}

/// A link the shell hands over to the device's live session is carried off the broker's own
/// loop, on a runtime of the services: one that waits on a clock of its own — as the live
/// session's do — never wakes the broker while it waits.
///
/// What is counted is the broker's thread coming back from a rest, not turns: a task's own timer
/// wakes the thread without a turn, so a count of turns would not see it. The device's tree
/// announces its writes, as a shell's host does, so no re-check runs on a clock: an idle app host
/// has nothing to wake it, and the one wake the budget allows is the link's own settling.
///
/// The service's sleeps are counted too, so the test shows a clock-driven service ran: a quiet
/// broker proves nothing if the carry never started.
#[tokio::test(flavor = "current_thread")]
async fn a_handed_service_waiting_on_a_clock_does_not_wake_the_idle_app_host() {
    /// Sets the wait's flag on drop, so a failing test stops the service it started.
    struct Stop(Arc<std::sync::atomic::AtomicBool>);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Relaxed);
        }
    }
    // In a process of its own: another test's announcement moves the policy epoch, which would
    // wake the broker this test says stays asleep.
    if !tilo_test_env::in_own_process_here(
        module_path!(),
        "a_handed_service_waiting_on_a_clock_does_not_wake_the_idle_app_host",
    ) {
        return;
    }
    let polling = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let sleeps = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let _stop = Stop(Arc::clone(&polling));
    let live: crate::shell::LiveLinks = Arc::new({
        let polling = Arc::clone(&polling);
        let sleeps = Arc::clone(&sleeps);
        move |_stream| {
            let (polling, sleeps) = (Arc::clone(&polling), Arc::clone(&sleeps));
            Box::pin(async move {
                while polling.load(Ordering::Relaxed) {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                    sleeps.fetch_add(1, Ordering::Relaxed);
                }
            })
        }
    });
    let device = device_serving_by(Some(live), None, None, true).await;
    // The shell's link announces policy as it arrives, and the turn re-checks on it: waited for
    // here, until a check has read the epoch the link announced and left nothing to re-check on
    // a clock — the state this test says an idle broker is in. What the two seconds below count
    // is then the carried service's clock alone, however long a loaded machine takes at it.
    let broker = device.daemon.fanout.app_broker().expect("the broker runs");
    let _link = device.shell.live().await.unwrap();
    tilo_test_env::wait_until("a policy check of the epoch the link announced", || {
        broker.policy_checks() >= 1
            && broker.policy_epoch() == tilo_identity::policy_change::epoch()
            && !broker.policy_clocked()
    });
    let settled = (wakes(), sleeps.load(Ordering::Relaxed));
    let checks = broker.policy_checks();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let woke = wakes().saturating_sub(settled.0);
    let slept = sleeps.load(Ordering::Relaxed).saturating_sub(settled.1);
    assert!(
        slept >= 200,
        "the carried service slept {slept} times in two seconds: it was not the clock-driven \
         service this test carries"
    );
    assert!(
        woke <= 1,
        "the idle app host woke {woke} times in two seconds while a handed service waited on a \
         clock of its own ({} policy checks ran meanwhile)",
        broker.policy_checks().saturating_sub(checks)
    );
}

/// A handover that lands after the part the device's services ran in ended is refused, and the
/// shell hears why: a link given the app runtime would outlive every service it serves.
#[tokio::test(flavor = "current_thread")]
async fn a_live_link_handed_over_after_the_services_ended_is_refused() {
    // In a process of its own: the part this test ends is the process's.
    if !tilo_test_env::in_own_process_here(
        module_path!(),
        "a_live_link_handed_over_after_the_services_ended_is_refused",
    ) {
        return;
    }
    let device = device_with_shell().await;
    tilo_rt::Part::begin()
        .expect("a part for this test")
        .end(Duration::ZERO);
    let refused = device.shell.live().await.unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("the device's services have ended"),
        "{refused}"
    );
}

/// A device that serves no live session refuses a live link, saying so.
#[tokio::test(flavor = "current_thread")]
async fn a_live_link_is_refused_where_no_live_session_runs() {
    let device = device_carrying(None, None).await;
    let refused = device.shell.live().await.unwrap_err();
    assert!(
        refused.to_string().contains("serves no live session"),
        "{refused}"
    );
}

/// A linked shell asks for a hand-over to the device's processes on its link, and is answered a
/// secret for the account of the seat the link was made for: the hand-over itself is made on the
/// daemon's native endpoint, where the kernel names the account (`tilo_runtime::seats`), and the
/// secret admits that account alone, once. A link made for no seat is answered none.
#[tokio::test(flavor = "current_thread")]
async fn a_shells_hand_over_secret_admits_its_seats_account_alone() {
    use runtime_collab::wire::shell::{ShellCall, ShellReply};
    use runtime_portal::device_processes::{FromDevice, ToDevice};
    use runtime_portal::packet::Packet as _;
    const ACCOUNT: u32 = 1000;
    let device = device_with_shell().await;
    let caller = ShellCaller {
        person: root(3).verifying_key().to_bytes(),
    };
    let linked = |secret: [u8; 32]| {
        let socket = device.daemon_socket.clone();
        async move {
            let mut opening = runtime_collab::wire::shell::SHELL_MAGIC.to_vec();
            opening.extend_from_slice(&secret);
            runtime_collab::ShellClient::open(
                Endpoint::connect(&socket, &opening).await.stream,
                tilo_action_calls::serve,
            )
            .0
        }
    };
    let refused = linked(device.links.make(caller))
        .await
        .call(ShellCall::Processes)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("no seat"), "{refused}");

    let shell = linked(
        device
            .links
            .make_for(caller, Some((u64::from(ACCOUNT) << 32) | 0x4d)),
    )
    .await;
    let (shell, daemon_socket) = (&shell, &device.daemon_socket);
    let asked = || async move {
        match shell.call(ShellCall::Processes).await.unwrap() {
            ShellReply::Processes { socket, secret } => {
                assert_eq!(&socket, daemon_socket, "where the hand-over is made");
                secret
            }
            other => panic!("a hand-over's secret, not {other:?}"),
        }
    };
    let secret = asked().await;
    let (_, theirs) = runtime_portal::packet::pair().unwrap();
    let refused = device
        .links
        .hand_processes(ACCOUNT + 1, &secret, theirs)
        .unwrap_err();
    assert!(refused.contains("another account"), "{refused}");
    let (_, theirs) = runtime_portal::packet::pair().unwrap();
    let refused = device
        .links
        .hand_processes(ACCOUNT, &secret, theirs)
        .unwrap_err();
    assert!(
        refused.contains("spent"),
        "presenting a secret spends it: {refused}"
    );

    let secret = asked().await;
    let (ours, theirs) = runtime_portal::packet::pair().unwrap();
    device
        .links
        .hand_processes(ACCOUNT, &secret, theirs)
        .unwrap();
    let answered = tokio::task::spawn_blocking(move || {
        ToDevice::Running.send(&ours)?;
        FromDevice::receive(&ours)
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(answered, Some(FromDevice::Running(Vec::new())));
    assert_eq!(
        device
            .reached_processes
            .load(std::sync::atomic::Ordering::SeqCst),
        1,
        "only the seat's own account reached the processes"
    );
}

/// The Browser's page action a site's request for the camera, microphone, location or
/// notifications raises, as its declaration publishes it: destructive, asking first, and showing
/// the site and what it wants.
fn allow_permission(page: &str) -> tilo_actions::ActionDescriptor {
    use tilo_actions::remote::asked::{Shown, ShownAs};
    tilo_actions::ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: tilo_actions::ActionAddress::new(page, "allow_permission"),
        resource_kind: "tl.so.tilo.browser.Page".into(),
        resource_label: "private-title-4c18".into(),
        action_label: "Allow the site".into(),
        keywords: Vec::new(),
        icon: Some("shield".into()),
        description: None,
        locus: tilo_actions::ExecutionLocus::ClientLocal,
        kind: tilo_actions::OperationKind::Effect,
        params: Vec::new(),
        contract: tilo_actions::ActionContract {
            kind: tilo_actions::ActionKind::Outside,
            risk: tilo_actions::RiskLevel::Destructive,
            confirmation: tilo_actions::ConfirmationPolicy::Confirm,
            shows: ["origin", "wants"]
                .map(|param| Shown {
                    param: param.into(),
                    field: None,
                    render: ShownAs::Text,
                })
                .into(),
            ..Default::default()
        },
        input: tilo_actions::InputSpec::None,
        view: None,
    }
}

/// What the daemon answers `message`, sent on the Browser's connection about `record`.
async fn remote_action(
    browser: &mut Endpoint,
    record: &Record,
    message: tilo_actions::remote::RemoteActionMessage,
) -> tilo_actions::remote::RemoteActionMessage {
    pressed_action(browser, record, message, (None, None)).await
}

/// What the daemon answers `message`, sent on the Browser's connection about `record`, naming
/// the input serial `press` of the person's press that made it.
async fn pressed_action(
    browser: &mut Endpoint,
    record: &Record,
    message: tilo_actions::remote::RemoteActionMessage,
    (press, control): (Option<u32>, Option<tilo_actions::remote::asked::PressRect>),
) -> tilo_actions::remote::RemoteActionMessage {
    use tilo_actions::remote::RemoteActionFrame;
    let mut frame = RemoteActionFrame::new(message);
    frame.press = press;
    frame.press_control = control;
    let answered = browser
        .call(Operation::Command {
            record: record.clone(),
            service: Service::RemoteAction,
            body: frame.encode().unwrap(),
            on_behalf_of: Vec::new(),
        })
        .await;
    let Ok(Reply::Answer(frame)) = answered else {
        panic!("the daemon answers the Browser: {answered:?}");
    };
    RemoteActionFrame::decode(&frame).unwrap().message
}

/// The Browser's own call of `allow_permission` on `page` in `workspace`, for the page's prompt
/// `id`: `origin` asks for `wants`.
fn asking_for(
    workspace: &str,
    page: &str,
    (id, origin, wants): (u32, &str, &str),
) -> tilo_actions::remote::InvokeRequest {
    tilo_actions::remote::InvokeRequest {
        asks: true,
        invocation: tilo_actions::InvocationId::new(),
        target: tilo_actions::remote::application_action_target(
            workspace,
            "so.tilo.browser",
            page,
            "allow_permission",
        ),
        argument: tilo_actions::remote::InvokeArgument::Json(serde_json::Map::from_iter([
            ("id".to_owned(), serde_json::Value::from(id)),
            ("origin".to_owned(), serde_json::Value::from(origin)),
            ("wants".to_owned(), serde_json::Value::from(wants)),
        ])),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// The person's `resolution` of the asked record `at`, as `tilo.invocations#resolve` reads it.
fn resolving(
    at: &tilo_actions::remote::asked::RecordRef,
    resolution: &str,
) -> tilo_actions::remote::InvokeRequest {
    tilo_actions::remote::InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        target: tilo_actions::remote::RemoteActionTarget {
            provider: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(
                at.record.clone(),
                tilo_actions::remote::asked::RESOLVE,
            ),
        },
        argument: tilo_actions::remote::InvokeArgument::Json(serde_json::Map::from_iter([(
            "resolution".to_owned(),
            serde_json::Value::from(resolution),
        )])),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// The Browser's follow of its call `invocation`, waiting up to the longest a follow waits.
fn following(invocation: tilo_actions::InvocationId) -> tilo_actions::remote::RemoteActionMessage {
    tilo_actions::remote::RemoteActionMessage::Observe {
        correlation: 0,
        invocation,
        wait_ms: Some(10_000),
        seen: None,
    }
}

/// How the call an `Update` answers stands, as its caller reads it.
fn stands(
    update: &tilo_actions::remote::RemoteActionMessage,
) -> tilo_actions::remote::ReceiptStatus {
    let tilo_actions::remote::RemoteActionMessage::Update {
        state: Some(state), ..
    } = update
    else {
        panic!("the call's state answers its follow: {update:?}");
    };
    state.receipt().status
}

/// The device's own identity, which signs what it admits for its person, set up in a home of its
/// own, kept for the test that made it. An account's identity opens only in the process whose
/// device service took the key, so the test takes it before it opens the identity.
fn device_identity() -> crate::test_support::ProvisionedHome {
    crate::test_support::ProvisionedHome::new()
}

/// What a test's step answers, driven on the test's one thread.
type Driven<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + 'a>>;

/// A page's prompt the Browser raises as its own call of a page action that asks first (a site
/// asking for the camera) waits for the person in its asked record at the device's daemon, naming
/// the Browser by its name and the site: nobody's screen answers it in the Browser's place. The
/// Browser follows the call; the person's decline of its record ends it cancelled, which is the
/// page's no, and so does the Browser's own withdraw when the page stops asking. Their approve,
/// through `tilo.invocations#resolve`, hands the Browser the very call, carrying their approve,
/// and its action answers the page.
#[tokio::test(flavor = "current_thread")]
async fn a_page_prompt_the_browser_raises_waits_for_its_person_in_an_asked_record() {
    // The device key, taken as its daemon takes it, is held for as long as the test runs.
    let (mut asking, _home) = page_asking().await;
    // The other window has the same app, user and original ticket. It cannot raise a card
    // for the child's page, whose action only that child's connection publishes.
    let forged = asking_for(
        &asking.host.workspace,
        PAGE,
        (6, "https://wrong.example", "camera"),
    );
    let denied = remote_action(
        &mut asking.other_window,
        &asking.other_channel,
        tilo_actions::remote::RemoteActionMessage::Invoke(forged),
    )
    .await;
    assert!(
        matches!(
            denied,
            tilo_actions::remote::RemoteActionMessage::Receipt(
                tilo_actions::remote::InvocationReceipt {
                    status: tilo_actions::remote::ReceiptStatus::Rejected {
                        error: tilo_actions::remote::ActionCallError::UnknownAction
                    },
                    ..
                }
            )
        ),
        "{denied:?}"
    );
    assert!(
        asking
            .store
            .waiting_for_caller(&asking.host.workspace, &asking.person)
            .is_empty()
    );
    declining_a_sites_prompt(&mut asking).await;
    withdrawing_a_stopped_prompts_call(&mut asking).await;
    approving_a_sites_prompt(&mut asking).await;

    // A process that disappears before sending its own Cancel must leave no prompt behind.
    let (_, pending) = raise_prompt(&mut asking, (10, "https://hidden.example", "camera")).await;
    let changed = tilo_actions::remote::asked::AskedRecords::changed(&*asking.store);
    drop(asking.browser);
    tokio::time::timeout(std::time::Duration::from_secs(10), changed)
        .await
        .expect("the closing connection withdraws its question")
        .expect("the store still serves the shell");
    assert!(
        asking
            .store
            .waiting_for_caller(&asking.host.workspace, &asking.person)
            .is_empty()
    );
    assert!(
        asking
            .workspaces
            .resolve_asked(&asking.person, &resolving(&pending.asked.record, "approve"))
            .await
            .expect("a late answer is refused")
            .is_err()
    );
}

/// The device's identity, its key taken as its daemon takes it and the person's devices listed;
/// the Browser connected with its record opened and its page's prompt published; the daemon's
/// asked records; and the person using the Browser: what a page's prompt the Browser raises is
/// driven through.
struct PageAsking {
    host: Device,
    workspaces: Workspaces,
    browser: Endpoint,
    channel: Record,
    other_window: Endpoint,
    other_channel: Record,
    store: Arc<tilo_remote_actions::asked::AskedStore>,
    records: Arc<tilo_invocations::Invocations>,
    person: tilo_actions::remote::Caller,
}

/// Set the device's identity up, connect the Browser and publish its page's prompt, and read the
/// person using it. The device key, taken as its daemon takes it, answers beside it, for the test
/// to keep while it runs.
fn page_asking() -> Driven<'static, (PageAsking, crate::test_support::ProvisionedHome)> {
    Box::pin(async move {
        // The device's own identity, which signs what it admits for its person.
        let home = device_identity();
        // The person's devices, as the host holding their record answers: this one is listed.
        let host = device_with_shell().await;
        let workspaces = host.record_host.workspaces().clone();
        let broker = host.daemon.fanout.app_broker().unwrap();
        broker.serve_invocations(Arc::default());
        let records = Arc::clone(broker.invocations.get().unwrap());
        let (other_window, other_channel) =
            connect_page(&host, WINDOW, "tl:so.tilo.browser:first").await;
        let (browser, channel) = connect_page(&host, CHILD_WINDOW, PAGE).await;
        let store = workspaces
            .asked_store()
            .expect("the daemon keeps asked records");
        let person = tilo_actions::remote::Caller::local_person(hex::encode(
            root(3).verifying_key().to_bytes(),
        ));
        (
            PageAsking {
                host,
                workspaces,
                browser,
                channel,
                other_window,
                other_channel,
                store,
                records,
                person,
            },
            home,
        )
    })
}

fn connect_page<'a>(
    host: &'a Device,
    instance: u64,
    page: &'a str,
) -> Driven<'a, (Endpoint, Record)> {
    connect_publisher(host, instance, BROWSER, [allow_permission(page)])
}

fn connect_publisher<'a, const N: usize>(
    host: &'a Device,
    instance: u64,
    app: &'a str,
    actions: [tilo_actions::ActionDescriptor; N],
) -> Driven<'a, (Endpoint, Record)> {
    Box::pin(async move {
        host.launched
            .record_in(std::process::id(), app, &host.workspace, Some(instance));
        let (mut endpoint, taken) = host.app(&launch_opening(app, &host.workspace)).await;
        taken.await;
        let channel = endpoint
            .open_as(app, &host.workspace)
            .await
            .expect("the app opens its record");
        assert_eq!(
            endpoint
                .call(Operation::Subscribe {
                    record: channel.clone(),
                    topic: Topic::Invocations { stable_ids: true },
                })
                .await,
            Ok(Reply::Subscribed)
        );
        let (surface, _) = runtime_collab::SurfacePublication::next(None, &actions);
        assert_eq!(
            endpoint
                .call(Operation::Publish {
                    record: channel.clone(),
                    publication: Publication::Surface(serde_json::to_string(&surface).unwrap()),
                })
                .await,
            Ok(Reply::Done)
        );
        (endpoint, channel)
    })
}

/// Raise the Browser's call for the page's prompt `prompt` (`id`, `origin`, `wants`): answered as
/// going on, kept as its one asked record.
fn raise_prompt<'a>(
    asking: &'a mut PageAsking,
    prompt: (u32, &'a str, &'a str),
) -> Driven<
    'a,
    (
        tilo_actions::InvocationId,
        tilo_remote_actions::asked::Waiting,
    ),
> {
    Box::pin(async move {
        use tilo_actions::remote::{ReceiptStatus, RemoteActionMessage};
        let request = asking_for(&asking.host.workspace, PAGE, prompt);
        let invocation = request.invocation;
        // A dispatch may already be tracking this call before an app resolves its target.
        asking.records.record_waiting(
            &asking.person,
            &request,
            Some(&asking.host.workspace),
            tilo_action_services::workspace_invocations::WaitingReason::NoAllowedDevice,
        );
        assert_eq!(
            remote_action(
                &mut asking.browser,
                &asking.channel,
                RemoteActionMessage::Invoke(request)
            )
            .await,
            RemoteActionMessage::Receipt(tilo_actions::remote::InvocationReceipt {
                invocation,
                status: ReceiptStatus::Accepted,
            }),
            "the call goes on, waiting for its person, rather than refused for want of their \
         yes"
        );
        let workspace = &asking.host.workspace;
        assert!(
            asking
                .records
                .listed(workspace)
                .iter()
                .all(|call| call.request.invocation != invocation),
            "the broker removed the resolved page call from the workspace's activity"
        );
        assert!(asking.store.waiting_in(workspace).is_empty());
        assert!(asking.store.kept_in(workspace).is_empty());
        let elsewhere = tilo_actions::remote::Caller::authenticated(
            root(3).verifying_key().to_bytes(),
            device(3).verifying_key().to_bytes(),
        )
        .from_another_device();
        assert!(
            asking
                .store
                .waiting_for_caller(workspace, &elsewhere)
                .is_empty()
        );
        let waiting = asking.store.waiting_for_caller(workspace, &asking.person);
        let [asked] = waiting.as_slice() else {
            panic!("the Browser's call is kept as its one asked record: {waiting:?}");
        };
        assert_eq!(asked.invocation, invocation);
        assert_eq!(asked.asked.record.device.as_deref(), asking.store.here());
        let placement = asked.asked.pressed.as_ref().unwrap();
        assert_eq!(placement.instance, CHILD_WINDOW.to_string());
        assert_eq!(placement.resource, PAGE);
        assert_eq!(placement.at, None);
        (invocation, asked.clone())
    })
}

/// A site asks for the camera; the person turns it down while the Browser follows its call.
fn declining_a_sites_prompt(asking: &mut PageAsking) -> Driven<'_, ()> {
    Box::pin(async move {
        use tilo_actions::remote::ReceiptStatus;
        use tilo_actions::remote::asked::AskedBy;
        let (invocation, asked) = raise_prompt(asking, (7, "https://meet.example", "camera")).await;
        assert_eq!(
            asked.person,
            hex::encode(root(3).verifying_key().to_bytes()),
            "the person using the Browser is asked"
        );
        assert_eq!(
            asked.asked.facts.by,
            AskedBy::App {
                app: BROWSER.to_owned(),
                title: "Browser".to_owned(),
                author: None,
            },
            "the Browser asks, by the name its manifest gives it"
        );
        assert_eq!(
            asked.asked.facts.fact("origin"),
            Some("https://meet.example"),
            "the card reads the site from the call: {:?}",
            asked.asked.facts
        );
        assert_eq!(asked.asked.facts.fact("wants"), Some("camera"));
        let (followed, declined) = tokio::join!(
            remote_action(&mut asking.browser, &asking.channel, following(invocation)),
            asking
                .workspaces
                .resolve_asked(&asking.person, &resolving(&asked.asked.record, "decline")),
        );
        assert!(
            matches!(
                declined.expect("the resolve answers"),
                Ok(tilo_actions::remote::InvocationReceipt {
                    status: ReceiptStatus::Completed { .. },
                    ..
                })
            ),
            "the decline is taken"
        );
        assert_eq!(
            stands(&followed),
            ReceiptStatus::Cancelled {
                message: Some(tilo_actions::remote::asked::DECLINED.to_owned()),
            },
            "the Browser's follow hears the call ended unrun: the page's no"
        );
        assert!(
            asking
                .store
                .waiting_for_caller(&asking.host.workspace, &asking.person)
                .is_empty()
        );
    })
}

/// A site asks for the microphone, and stops asking before anyone answers: the Browser withdraws
/// its call, which ends it unrun too.
fn withdrawing_a_stopped_prompts_call(asking: &mut PageAsking) -> Driven<'_, ()> {
    Box::pin(async move {
        use tilo_actions::remote::{ReceiptStatus, RemoteActionMessage};
        let (invocation, _) = raise_prompt(asking, (8, "https://meet.example", "microphone")).await;
        assert_eq!(
            remote_action(
                &mut asking.browser,
                &asking.channel,
                RemoteActionMessage::Cancel { invocation }
            )
            .await,
            RemoteActionMessage::CancelResponse {
                invocation,
                result: Ok(()),
            }
        );
        assert!(
            asking
                .store
                .waiting_for_caller(&asking.host.workspace, &asking.person)
                .is_empty(),
            "nothing is asked of the person any more"
        );
        assert!(
            matches!(
                stands(
                    &remote_action(&mut asking.browser, &asking.channel, following(invocation))
                        .await
                ),
                ReceiptStatus::Cancelled { .. }
            ),
            "the withdrawn call ended unrun"
        );
    })
}

/// Hold just the next journal write, so the app can follow its approved call between
/// the person's answer and the provider actually admitting it.
fn hold_admission(
    host: &Device,
) -> (
    tokio::sync::oneshot::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let broker = host.daemon.fanout.app_broker().unwrap();
    let (writing, started) = tokio::sync::oneshot::channel();
    let writing = Mutex::new(Some(writing));
    let (release, released) = std::sync::mpsc::channel();
    let released = Mutex::new(released);
    broker
        .journal
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .as_mut()
        .unwrap()
        .hold_writes = Some(Arc::new(move || {
        let Some(writing) = writing.lock().unwrap().take() else {
            return;
        };
        let _ = writing.send(());
        let _ = released
            .lock()
            .unwrap()
            .recv_timeout(tilo_test_env::hang_bound());
    }));
    (started, release)
}

fn calendar_edit() -> tilo_actions::published::Offer<'static> {
    tilo_actions::published::Offer {
        resource: "tl:so.tilo.calendar:root",
        resource_kind: "tl.so.tilo.calendar.Calendars",
        action: "new_event",
        label: "New event",
        description: None,
        kind: tilo_actions::ActionKind::Outside,
        operation: tilo_actions::OperationKind::Document,
        confirm: true,
        asks: vec![],
        keywords: vec![],
        icon: None,
    }
}

/// The person invokes an action in a live window. Its document step has
/// its own confirmation, even when the parent needed none.
fn calendar_call<'a>(
    host: &'a Device,
    person: &'a tilo_actions::remote::Caller,
) -> Driven<'a, (Endpoint, Record, tilo_actions::InvocationId, u64)> {
    Box::pin(async move {
        use tilo_actions::remote::{InvokeRequest, ReceiptStatus, RemoteActionTarget};

        let broker = host.daemon.fanout.app_broker().unwrap();
        let app = "so.tilo.calendar";
        let edit = calendar_edit();
        let outer = tilo_actions::published::Offer {
            action: "new_between",
            label: "New block",
            kind: tilo_actions::ActionKind::Undoable,
            operation: tilo_actions::OperationKind::Effect,
            confirm: false,
            ..calendar_edit()
        };
        let actions =
            [&outer, &edit].map(|offer| tilo_actions::ActionDescriptor::offered(offer, "Calendar"));
        let address = actions[0].address.clone();
        let (mut window, channel) = connect_publisher(host, WINDOW, app, actions).await;
        let (peer, address) = broker
            .ready_delivery(app, &host.workspace, None, &address)
            .unwrap();
        let parent = InvokeRequest::plain(
            RemoteActionTarget {
                provider: peer.to_string(),
                address,
            },
            serde_json::Map::new(),
        );
        let receipt = broker
            .action_invoke(person, None, None, &parent)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt.status, ReceiptStatus::Accepted);
        let delivered = loop {
            if let HostFrame::Event {
                event: Event::Invocation(call),
                ..
            } = window.frame().await
            {
                break call;
            }
        };
        assert_eq!(delivered.invocation, *parent.invocation.0.as_bytes());

        (window, channel, parent.invocation, delivered.id)
    })
}

/// A document action asks for a second action while serving the person's call.
/// Its window and the workspace must see the same cancellation, even when
/// nobody admitted the child to run.
#[tokio::test(flavor = "current_thread")]
async fn declining_a_document_step_ends_the_child_in_the_workspace() {
    use tilo_action_services::workspace_invocations::{InvocationStatus, InvocationsQuery};
    use tilo_actions::remote::{
        Caller, InvokeRequest, ReceiptStatus, RemoteActionMessage, application_action_target,
    };

    let _home = device_identity();
    let host = device_with_shell().await;
    let workspaces = host.record_host.workspaces();
    let broker = host.daemon.fanout.app_broker().unwrap();
    broker.serve_invocations(Arc::default());
    let records = broker.invocations.get().unwrap();
    let app = "so.tilo.calendar";
    let person = Caller::local_person(hex::encode(root(3).verifying_key().to_bytes()))
        .in_workspace(host.workspace.clone());
    let (mut window, channel, parent, job) = calendar_call(&host, &person).await;
    let edit = calendar_edit();
    let store = workspaces.asked_store().unwrap();
    for withdraw in [true, false] {
        let target = application_action_target(&host.workspace, app, edit.resource, edit.action);
        let mut child = InvokeRequest::plain(target, serde_json::Map::new());
        child.asks = true;
        child.on_behalf_of = Some(parent);
        let id = child.invocation;
        let answer = remote_action(&mut window, &channel, RemoteActionMessage::Invoke(child)).await;
        assert_eq!(
            answer,
            RemoteActionMessage::Receipt(tilo_actions::remote::InvocationReceipt {
                invocation: id,
                status: ReceiptStatus::Accepted,
            })
        );
        let questions = store.waiting_in(&host.workspace);
        let [asked] = questions.as_slice() else {
            panic!("one question: {questions:?}");
        };
        assert_eq!(asked.invocation, id);
        let tracked = records.listed_one(&host.workspace, &id).unwrap();
        assert_eq!(tracked.request.on_behalf_of, Some(parent));
        assert!(tracked.ended_ms.is_none());

        if withdraw {
            assert_eq!(
                remote_action(
                    &mut window,
                    &channel,
                    RemoteActionMessage::Cancel { invocation: id }
                )
                .await,
                RemoteActionMessage::CancelResponse {
                    invocation: id,
                    result: Ok(())
                }
            );
        } else {
            let decline = resolving(&asked.asked.record, "decline");
            workspaces
                .resolve_asked(&person, &decline)
                .await
                .unwrap()
                .unwrap();
        }
        assert!(store.waiting_in(&host.workspace).is_empty());
        let observed = remote_action(&mut window, &channel, following(id)).await;
        let ReceiptStatus::Cancelled { message } = stands(&observed) else {
            panic!("the window should see cancellation: {observed:?}");
        };
        if !withdraw {
            assert_eq!(
                message.as_deref(),
                Some(tilo_actions::remote::asked::DECLINED)
            );
        }
        let query = InvocationsQuery {
            invocation: Some(id.0.to_string()),
            ..Default::default()
        };
        let listing = broker
            .invocation_listing(&host.workspace, &person, &query)
            .unwrap();
        let [row] = listing.items.as_slice() else {
            panic!("one child: {listing:?}");
        };
        assert_eq!(row.status, InvocationStatus::Cancelled);
        let recorded = records.get(&tracked.caller, &id).unwrap();
        assert!(recorded.ended_ms.is_some());
        assert_eq!(recorded.state.unwrap().receipt().status, stands(&observed));
        assert!(broker.remote_job(&tracked.caller, &id).is_none());
    }
    assert_eq!(
        window
            .call(Operation::Invocation {
                record: channel,
                id: job,
                call: InvocationCall::Complete {
                    code: "denied".into(),
                    message: "declined".into(),
                },
            })
            .await,
        Ok(Reply::Done)
    );
}

/// A workspace question, unlike a page's, is held on the shared invocation record.
#[tokio::test(flavor = "current_thread")]
async fn an_approved_document_call_stays_observable_until_admission() {
    use tilo_actions::remote::{
        InvokeRequest, ReceiptStatus, RemoteActionMessage, application_action_target,
    };

    let _home = device_identity();
    let host = device_with_shell().await;
    let workspaces = host.record_host.workspaces();
    let app = "so.tilo.calendar";
    let offer = calendar_edit();
    let action = tilo_actions::ActionDescriptor::offered(&offer, "Calendar");
    let (mut window, channel) = connect_publisher(&host, WINDOW, app, [action]).await;
    let target = application_action_target(&host.workspace, app, offer.resource, offer.action);
    let mut request = InvokeRequest::plain(target, serde_json::Map::new());
    request.asks = true;
    let invocation = request.invocation;
    let answer = remote_action(&mut window, &channel, RemoteActionMessage::Invoke(request)).await;
    assert!(
        matches!(
            answer,
            RemoteActionMessage::Receipt(tilo_actions::remote::InvocationReceipt {
                status: ReceiptStatus::Accepted,
                ..
            })
        ),
        "{answer:?}"
    );
    let person =
        tilo_actions::remote::Caller::local_person(hex::encode(root(3).verifying_key().to_bytes()));
    let questions = workspaces
        .asked_store()
        .unwrap()
        .waiting_in(&host.workspace);
    let [asked] = questions.as_slice() else {
        panic!("one workspace question: {questions:?}");
    };
    assert_eq!(asked.invocation, invocation);
    let (writing, release) = hold_admission(&host);
    let approve = resolving(&asked.asked.record, "approve");
    workspaces
        .resolve_asked(&person, &approve)
        .await
        .unwrap()
        .unwrap();
    tilo_test_env::within("the approved document edit to reach the journal", writing)
        .await
        .unwrap();
    let observed = remote_action(
        &mut window,
        &channel,
        RemoteActionMessage::Observe {
            invocation,
            correlation: 7,
            wait_ms: None,
            seen: None,
        },
    )
    .await;
    release.send(()).unwrap();
    assert_eq!(stands(&observed), ReceiptStatus::Accepted);
}

/// A website can withdraw a request while the person is answering it. Hold the provider
/// at the journal barrier so the withdrawal definitely precedes delivery to the page.
#[tokio::test(flavor = "current_thread")]
async fn a_page_prompt_withdrawn_during_admission_never_reaches_the_window() {
    use tilo_actions::remote::{ReceiptStatus, RemoteActionMessage};
    let (mut asking, _home) = page_asking().await;
    let (invocation, asked) =
        raise_prompt(&mut asking, (11, "https://meet.example", "camera")).await;
    let (writing, release) = hold_admission(&asking.host);
    let accepted = asking
        .workspaces
        .resolve_asked(&asking.person, &resolving(&asked.asked.record, "approve"))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(accepted.status, ReceiptStatus::Completed { .. }));
    tilo_test_env::within("the approved call to reach the journal", writing)
        .await
        .unwrap();
    assert_eq!(
        remote_action(
            &mut asking.browser,
            &asking.channel,
            RemoteActionMessage::Cancel { invocation }
        )
        .await,
        RemoteActionMessage::CancelResponse {
            invocation,
            result: Ok(())
        }
    );
    let followed = remote_action(&mut asking.browser, &asking.channel, following(invocation)).await;
    assert!(matches!(stands(&followed), ReceiptStatus::Cancelled { .. }));
    let broker = asking.host.daemon.fanout.app_broker().unwrap();
    let mut changed = broker.invocation_changes();
    release.send(()).unwrap();
    // A window receives the action as soon as its job becomes pending. No app in this
    // fixture consumes or answers the event, so a delivery remains there until teardown.
    tilo_test_env::within(
        "the broker to finish admitting the withdrawn question",
        async {
            loop {
                assert!(
                    !broker
                        .pending_invocations
                        .lock()
                        .unwrap()
                        .values()
                        .any(|call| call.update.invocation() == invocation),
                    "the withdrawn question was still sent to the page"
                );
                if broker
                    .completed_invocations
                    .lock()
                    .unwrap()
                    .values()
                    .any(|(_, result)| result.invocation() == invocation)
                {
                    break;
                }
                changed.changed().await.unwrap();
            }
        },
    )
    .await;
}

/// The site asks for the camera again, and this time the person allows it: the Browser is handed
/// its own call, carrying the approve, and its action answers the page.
fn approving_a_sites_prompt(asking: &mut PageAsking) -> Driven<'_, ()> {
    Box::pin(async move {
        use tilo_actions::remote::ReceiptStatus;
        let (invocation, asked) = raise_prompt(asking, (9, "https://meet.example", "camera")).await;
        let (writing, release) = hold_admission(&asking.host);
        let at = asked.asked.record.clone();
        let resolve = resolving(&at, "approve");
        let resolved = asking
            .workspaces
            .resolve_asked(&asking.person, &resolve)
            .await
            .expect("the resolve answers");
        assert!(
            matches!(
                resolved,
                Ok(tilo_actions::remote::InvocationReceipt {
                    status: ReceiptStatus::Completed { .. },
                    ..
                })
            ),
            "the approve is taken: {resolved:?}"
        );
        assert!(
            asking
                .store
                .waiting_for_caller(&asking.host.workspace, &asking.person)
                .is_empty(),
            "nothing waits for the person any more"
        );

        tilo_test_env::within("the approved call to reach the journal", writing)
            .await
            .unwrap();
        // The window can arrive over another socket before this call is delivered.
        // A waiter sees the announcement without granting the window early access.
        let broker = asking.host.daemon.fanout.app_broker().unwrap();
        let mut delivered = std::pin::pin!(broker.wait_for_invocation(invocation));
        tokio::select! {
            biased;
            () = &mut delivered => panic!("the journal still holds this call"),
            () = tokio::task::yield_now() => {}
        }
        let observed = remote_action(
            &mut asking.browser,
            &asking.channel,
            tilo_actions::remote::RemoteActionMessage::Observe {
                invocation,
                correlation: 7,
                wait_ms: None,
                seen: None,
            },
        )
        .await;
        release.send(()).unwrap();
        tilo_test_env::within("the window to see its call", delivered).await;
        assert_eq!(
            stands(&observed),
            ReceiptStatus::Accepted,
            "approving the card must not give the page a missing invocation"
        );

        // The Browser is handed its own call, carrying the approve: its action answers the page.
        let handed = loop {
            if let HostFrame::Event {
                event: Event::Invocation(handed),
                ..
            } = asking.browser.frame().await
            {
                break handed;
            }
        };
        assert_eq!(handed.invocation, *invocation.0.as_bytes());
        assert_eq!(
            (handed.resource.as_str(), handed.action.as_str()),
            (PAGE, "allow_permission")
        );
        let context: tilo_actions::ActionContext =
            serde_json::from_str(handed.context.as_deref().expect("the call's context")).unwrap();
        assert_eq!(
            context.approval.map(|approval| approval.record),
            Some(at),
            "the call carries the person's approve of its record"
        );
        assert_eq!(
            asking
                .browser
                .call(Operation::Invocation {
                    record: asking.channel.clone(),
                    id: handed.id,
                    call: InvocationCall::Complete {
                        code: String::new(),
                        message: String::new(),
                    },
                })
                .await,
            Ok(Reply::Done),
            "the Browser answers the page and ends its call"
        );
        check_private_receipt(&asking.host, invocation);
    })
}

fn check_private_receipt(host: &Device, invocation: tilo_actions::InvocationId) {
    let journal =
        std::fs::read_to_string(host.dir.path().join("invocations/records.json")).unwrap();
    assert!(
        journal.contains(&invocation.0.to_string()),
        "the admission is durable"
    );
    assert!(journal.contains("request_digest"));
    assert!(!journal.contains("private-title-4c18"));
    assert!(!journal.contains("meet.example"));
}

/// The device, its shell linked to it, the Browser connected with window `window` and its surface
/// published, and the presses the compositor attested there: what a pressed prompt is raised
/// through.
struct PressedAsking {
    _home: crate::test_support::ProvisionedHome,
    host: Device,
    workspaces: Workspaces,
    browser: Endpoint,
    channel: Record,
    store: Arc<tilo_remote_actions::asked::AskedStore>,
    window: u64,
    point: PressPoint,
}

/// Set the device's identity up, connect the Browser with window `window`, and attest the
/// presses its window and another saw.
fn pressed_asking(window: u64) -> Driven<'static, PressedAsking> {
    Box::pin(async move {
        let home = device_identity();
        let host = device_with_shell().await;
        let workspaces = host.record_host.workspaces().clone();
        host.launched
            .record_in(std::process::id(), BROWSER, &host.workspace, Some(window));
        let (mut browser, taken) = host.app(&launch_opening(BROWSER, &host.workspace)).await;
        taken.await;
        let channel = browser
            .open_as(BROWSER, &host.workspace)
            .await
            .expect("the Browser opens its record");
        let (surface, _) = runtime_collab::SurfacePublication::next(
            None,
            std::slice::from_ref(&allow_permission(PAGE)),
        );
        assert_eq!(
            browser
                .call(Operation::Publish {
                    record: channel.clone(),
                    publication: Publication::Surface(serde_json::to_string(&surface).unwrap()),
                })
                .await,
            Ok(Reply::Done)
        );
        let store = workspaces
            .asked_store()
            .expect("the daemon keeps asked records");
        // The compositor saw the person press the Browser's window at (140, 62).
        let point = PressPoint { x: 140, y: 62 };
        attest(&host, (window, 5), Some(point)).await;
        PressedAsking {
            _home: home,
            host,
            workspaces,
            browser,
            channel,
            store,
            window,
            point,
        }
    })
}

/// The compositor attests the person's press of `serial` in `window`, at `at` in it.
async fn attest(host: &Device, (window, serial): (u64, u32), at: Option<PressPoint>) {
    use runtime_collab::wire::shell::{ShellCall, ShellReply};
    let call = ShellCall::Press { window, serial, at };
    let reply = host.shell.call(call).await;
    assert_eq!(reply.expect("the link takes it"), ShellReply::Pressed);
}

/// Raise the Browser's call for the page's prompt `prompt` naming the press `press`, its window
/// saying the control the press answered: the press its asked record keeps, which is withdrawn
/// once read.
fn pressed_prompt<'a>(
    browser: &'a mut Endpoint,
    channel: &'a Record,
    host: &'a Device,
    store: &'a tilo_remote_actions::asked::AskedStore,
    prompt: (u32, &'a str, &'a str),
    press: (Option<u32>, Option<PressRect>),
) -> Driven<'a, (Option<Pressed>, tilo_actions::remote::asked::AskedBy)> {
    Box::pin(async move {
        use tilo_actions::remote::{InvocationReceipt, ReceiptStatus, RemoteActionMessage};
        let request = asking_for(&host.workspace, PAGE, prompt);
        let invocation = request.invocation;
        assert_eq!(
            pressed_action(
                browser,
                channel,
                RemoteActionMessage::Invoke(request),
                press
            )
            .await,
            RemoteActionMessage::Receipt(InvocationReceipt {
                invocation,
                status: ReceiptStatus::Accepted,
            }),
            "the call waits for its person"
        );
        let shell = tilo_actions::remote::Caller::local_app(tilo_app_id::apps::SHELL)
            .acting_for(hex::encode(root(3).verifying_key().to_bytes()));
        let waiting = store.waiting_for_caller(&host.workspace, &shell);
        let asked = waiting
            .iter()
            .find(|waiting| waiting.invocation == invocation)
            .expect("the call is kept as its asked record");
        // The Browser withdraws without another press when the page stops asking.
        assert_eq!(
            remote_action(browser, channel, RemoteActionMessage::Cancel { invocation }).await,
            RemoteActionMessage::CancelResponse {
                invocation,
                result: Ok(())
            },
        );
        assert!(store.waiting_for_caller(&host.workspace, &shell).is_empty());
        (asked.asked.pressed.clone(), asked.asked.facts.by.clone())
    })
}

/// Each prompt the Browser raises keeps where the compositor says its press was and the control
/// the press answered, which its window says; one with no press stands at the person's latest
/// press in the Browser's window. Once they press elsewhere, a call no press proved, or one naming
/// another window's press, stands in the Browser's window with no point of its own.
fn assert_pressed_prompts(asking: &mut PressedAsking) -> Driven<'_, ()> {
    Box::pin(async move {
        let in_window = |at, control| {
            Some(Pressed {
                device: hex::encode(asking.workspaces.device_cert().device_public_key),
                app: BROWSER.to_owned(),
                instance: asking.window.to_string(),
                resource: PAGE.to_owned(),
                at,
                control,
            })
        };
        // Where the Browser's window says the control a press answered stands, which the
        // compositor never saw.
        let control = PressRect {
            x: 610,
            y: 400,
            w: 120,
            h: 32,
        };
        assert_eq!(
            pressed_prompt(
                &mut asking.browser,
                &asking.channel,
                &asking.host,
                &asking.store,
                (7, "https://meet.example", "camera"),
                (Some(5), None),
            )
            .await
            .0,
            in_window(Some(asking.point), None),
            "the question keeps the press in the Browser's window"
        );
        // The page asks again under the same click: the press went with the first call, so this
        // one carries none, and still stands where the person pressed, as the app's own call.
        let (stands, by) = pressed_prompt(
            &mut asking.browser,
            &asking.channel,
            &asking.host,
            &asking.store,
            (10, "https://meet.example", "microphone"),
            (None, Some(control)),
        )
        .await;
        assert_eq!(
            stands,
            in_window(Some(asking.point), Some(control)),
            "a second prompt of one click stands where it landed, by the control it answered"
        );
        assert!(matches!(
            &by,
            tilo_actions::remote::asked::AskedBy::App { .. }
        ));
        attest(&asking.host, (asking.window, 7), None).await;
        assert_eq!(
            pressed_prompt(
                &mut asking.browser,
                &asking.channel,
                &asking.host,
                &asking.store,
                (11, "https://meet.example", "microphone"),
                (Some(7), Some(control)),
            )
            .await
            .0,
            in_window(None, Some(control)),
            "a key press has no point: it keeps the control its window says the key answered"
        );
        // The person presses in another window: a call with no press stands at none of theirs.
        attest(&asking.host, (asking.window.saturating_add(1), 6), None).await;
        let (stands, by) = pressed_prompt(
            &mut asking.browser,
            &asking.channel,
            &asking.host,
            &asking.store,
            (8, "https://meet.example", "microphone"),
            (None, Some(control)),
        )
        .await;
        assert_eq!(
            stands,
            in_window(None, None),
            "a call no press proved stands in the window its connection is"
        );
        assert!(
            matches!(&by, tilo_actions::remote::asked::AskedBy::App { app, .. } if app == BROWSER),
            "the app asks it as its own call, never the person: {by:?}"
        );
        assert_eq!(
            pressed_prompt(
                &mut asking.browser,
                &asking.channel,
                &asking.host,
                &asking.store,
                (9, "https://meet.example", "camera"),
                (Some(6), Some(control)),
            )
            .await
            .0,
            in_window(None, None),
            "a press in another window is not this one's: the call asks where its connection is"
        );
    })
}

/// A call the person's press in an app's window made, and that asks first, is kept with where
/// they pressed it: this device, the app, the window's tab key as the session publishes it, the
/// point the compositor attested over the shell link and the control the window says the press
/// answered. The shell stands the question beside that control. A call no press proved, or one
/// naming a press in another window, asks in the window its connection is.
#[tokio::test(flavor = "current_thread")]
async fn a_press_that_asks_first_is_kept_where_it_was_pressed() {
    let mut asking = pressed_asking(WINDOW).await;
    assert_pressed_prompts(&mut asking).await;
}

/// A window an app's instance serves announces its press to the dispatch as its own call of its
/// own action, on `self`. The dispatch admits it — the person pressed it, so it is the yes it
/// runs on — and hands it back for the app to run and answer. It is never refused as an action
/// nothing offers, which would leave the app's press waiting with nothing to run it.
#[tokio::test(flavor = "current_thread")]
async fn a_press_the_app_announces_is_admitted_not_refused() {
    use tilo_actions::remote::{ReceiptStatus, RemoteActionMessage};
    let mut asking = pressed_asking(WINDOW).await;
    let mut request = asking_for(
        &asking.host.workspace,
        PAGE,
        (12, "https://meet.example", "camera"),
    );
    request.target.provider = tilo_actions::remote::OWN_PROVIDER.to_owned();
    request.asks = false;
    let answered = pressed_action(
        &mut asking.browser,
        &asking.channel,
        RemoteActionMessage::Invoke(request),
        (Some(5), None),
    )
    .await;
    let RemoteActionMessage::Receipt(receipt) = &answered else {
        panic!("the dispatch answers the press: {answered:?}");
    };
    assert!(
        !matches!(
            &receipt.status,
            ReceiptStatus::Rejected {
                error: tilo_actions::remote::ActionCallError::UnknownAction,
            }
        ),
        "the app's own press is a call the dispatch offers: {receipt:?}"
    );
}

/// A session's shell link that ends takes the presses its compositor attested with it, before its
/// seat takes the next session's link: that session's compositor counts its serials from the
/// start, in windows it shows again under the same ids, and none of the one before it stands in
/// their way.
#[tokio::test(flavor = "current_thread")]
async fn a_sessions_presses_end_with_its_shell_link() {
    use runtime_collab::wire::shell::{ShellCall, ShellReply};
    const SEAT: u64 = 1000;
    let host = device_with_shell().await;
    let state = host
        .daemon
        .fanout
        .app_broker()
        .expect("the daemon serves apps");
    let (ended, mut seat_ended) = tokio::sync::mpsc::unbounded_channel();
    host.links.when_seat_ends(Arc::new(move |seat| {
        let _ = ended.send(seat);
    }));
    let secret = host.links.make_for(
        ShellCaller {
            person: root(3).verifying_key().to_bytes(),
        },
        Some(SEAT),
    );
    let mut opening = runtime_collab::wire::shell::SHELL_MAGIC.to_vec();
    opening.extend_from_slice(&secret);
    let session = runtime_collab::ShellClient::open(
        Endpoint::connect(&host.daemon_socket, &opening)
            .await
            .stream,
        tilo_action_calls::serve,
    )
    .0;
    assert_eq!(
        session
            .call(ShellCall::Press {
                window: WINDOW,
                serial: 30,
                at: None,
            })
            .await
            .expect("the shell link takes the press"),
        ShellReply::Pressed
    );
    assert!(
        state.presses.find(Some(WINDOW), Some(30)).is_some(),
        "the session's press is kept while its link stands"
    );
    drop(session);
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(30), seat_ended.recv())
            .await
            .expect("the daemon sees the session's link end"),
        Some(SEAT)
    );
    assert!(
        state.presses.find(Some(WINDOW), Some(30)).is_none(),
        "the ended session's press proves nothing, and orders no serial of the next one's"
    );
}

/// A published resource that never moves: its watch holds the reading as it stands.
#[derive(Default)]
struct Still {
    sinks: std::sync::Mutex<Vec<tokio::sync::mpsc::UnboundedSender<Event>>>,
}

impl PublishedResources for Still {
    fn snapshot(
        &self,
        _: &Caller,
        _: &str,
    ) -> tokio::sync::oneshot::Receiver<Result<Reading, String>> {
        let (reply, answered) = tokio::sync::oneshot::channel();
        let _ = reply.send(Ok((7, Some(br#"{"volume":0.4}"#.to_vec()))));
        answered
    }
    fn watch(
        &self,
        _: &Caller,
        resource: &str,
        sink: tokio::sync::mpsc::UnboundedSender<Event>,
    ) -> Result<ResourceWatch, String> {
        let _ = sink.send(Event::Reading {
            resource: resource.into(),
            revision: 7,
            reading: Some(br#"{"volume":0.4}"#.to_vec()),
        });
        self.sinks.lock().unwrap().push(sink);
        Ok(ResourceWatch::new(0))
    }
    fn unwatch(&self, _: ResourceWatch) {}
    fn invoke(
        &self,
        _: &Caller,
        _: &str,
        _: &str,
        _: Vec<u8>,
    ) -> tokio::sync::oneshot::Receiver<Receipt> {
        let (reply, answered) = tokio::sync::oneshot::channel();
        let _ = reply.send(Receipt::Accepted);
        answered
    }
}

/// What the device publishes for Settings alone, as its server settings are: read and changed by
/// Settings and by the person's own press, which names no app (or names the caller the session
/// opened it for), and refused to every other app, naming the app it refused.
struct SettingsOnly;

impl PublishedResources for SettingsOnly {
    fn snapshot(
        &self,
        caller: &Caller,
        _: &str,
    ) -> tokio::sync::oneshot::Receiver<Result<Reading, String>> {
        let (reply, answered) = tokio::sync::oneshot::channel();
        let _ = reply.send(
            if caller.app_id == "so.tilo.settings"
                || caller.app_id.is_empty()
                || caller.opened_for.is_some()
            {
                Ok((3, Some(br#"{"listening":true}"#.to_vec())))
            } else {
                Err(format!("{} does not read Settings' own", caller.app_id))
            },
        );
        answered
    }
    fn watch(
        &self,
        _: &Caller,
        _: &str,
        _: tokio::sync::mpsc::UnboundedSender<Event>,
    ) -> Result<ResourceWatch, String> {
        Err("not followed here".to_owned())
    }
    fn unwatch(&self, _: ResourceWatch) {}
    fn invoke(
        &self,
        caller: &Caller,
        _: &str,
        _: &str,
        _: Vec<u8>,
    ) -> tokio::sync::oneshot::Receiver<Receipt> {
        let (reply, answered) = tokio::sync::oneshot::channel();
        let _ = reply.send(
            if caller.app_id == "so.tilo.settings"
                || caller.app_id.is_empty()
                || caller.opened_for.is_some()
            {
                Receipt::Accepted
            } else {
                Receipt::Refused {
                    code: "not_permitted".to_owned(),
                    message: format!("{} does not change Settings' own", caller.app_id),
                }
            },
        );
        answered
    }
}

/// The shell link the daemon makes for the person whose device `host` is, and that device's
/// certificate.
async fn own_shell(host: &Device) -> (runtime_collab::ShellClient, tilo_user_identity::DeviceCert) {
    let own = host.record_host.workspaces().device_cert().clone();
    let secret = host.links.make(ShellCaller {
        person: own.user_public_key,
    });
    let mut opening = runtime_collab::wire::shell::SHELL_MAGIC.to_vec();
    opening.extend_from_slice(&secret);
    let shell = runtime_collab::ShellClient::open(
        Endpoint::connect(&host.daemon_socket, &opening)
            .await
            .stream,
        tilo_action_calls::serve,
    )
    .0;
    (shell, own)
}

/// An action the session relays on the shell's link, of a resource the device publishes, is
/// decided as the app it relays it for: an app invoking it on Settings' reading, or on any other
/// app's, is refused as itself, while Settings changes it. A press that names nobody is the
/// person's own, and is decided as them, never as the shell's package.
#[tokio::test(flavor = "current_thread")]
async fn an_action_relayed_for_an_app_is_decided_as_that_app_whatever_app_it_names() {
    use tilo_actions::remote::ActionProvider as _;
    let host = device_publishing(Arc::new(SettingsOnly)).await;
    let (shell, own) = own_shell(&host).await;
    let dispatch = shell.dispatch();
    let workspace = host.workspace.clone();
    let invoke = |app: &str| tilo_actions::remote::InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        // A published resource's action names the app whose resource it is as its provider.
        target: tilo_actions::remote::RemoteActionTarget {
            provider: app.to_owned(),
            address: tilo_actions::ActionAddress::new("server", "set_listening"),
        },
        argument: tilo_actions::remote::InvokeArgument::Json(serde_json::Map::from_iter([(
            "listening".to_owned(),
            serde_json::Value::from(false),
        )])),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let through = |app: &str| {
        tilo_actions::remote::Caller::authenticated(own.user_public_key, [21; 32])
            .in_workspace(workspace.clone())
            .through_app(app)
    };
    // Refused as the app it is: its receipt, or the call itself, names it.
    let refused_as =
        |answer: &Result<tilo_actions::remote::InvocationReceipt, _>, app: &str| match answer {
            Ok(receipt) => matches!(&receipt.status,
                tilo_actions::remote::ReceiptStatus::Rejected { error }
                    if error.to_string().contains(app)),
            Err(error) => tilo_actions::remote::ActionCallError::to_string(error).contains(app),
        };
    for named in ["so.tilo.settings", "so.tilo.vault"] {
        let answer = dispatch
            .invoke(&through("so.tilo.notes"), invoke(named))
            .await
            .expect("the dispatch answers");
        assert!(
            refused_as(&answer, "so.tilo.notes"),
            "Notes invoking an action of {named} is refused as Notes: {answer:?}"
        );
    }
    let settings = dispatch
        .invoke(&through("so.tilo.settings"), invoke("so.tilo.settings"))
        .await
        .expect("the dispatch answers");
    assert!(
        settings.as_ref().is_ok_and(|receipt| !matches!(
            receipt.status,
            tilo_actions::remote::ReceiptStatus::Rejected { .. }
        )),
        "Settings changes its own: {settings:?}"
    );
    let person =
        tilo_actions::remote::Caller::authenticated(own.user_public_key, own.device_public_key)
            .in_workspace(workspace.clone());
    // The person's own press names nobody: it is theirs, so Settings changes its own for them,
    // and no app's standing was borrowed to do it.
    let answer = dispatch
        .invoke(&person, invoke("so.tilo.settings"))
        .await
        .expect("the dispatch answers");
    assert!(
        answer.as_ref().is_ok_and(|receipt| !matches!(
            receipt.status,
            tilo_actions::remote::ReceiptStatus::Rejected { .. }
        )),
        "the person's own press changes Settings: {answer:?}"
    );
}

/// A read the session relays on the shell's link is decided as the app it relays it for, as the
/// session names it on the link: an app that names Settings, or any other app, as the one whose
/// reading it reads is refused, while Settings reads it. A read that names nobody is the shell's
/// own: it is decided as the shell, never as Vault or Settings, whichever it claims.
#[tokio::test(flavor = "current_thread")]
async fn a_read_relayed_for_an_app_is_decided_as_that_app_whatever_app_it_names() {
    use tilo_actions::remote::{RemoteActionMessage, ResourceReads as _};
    let host = device_publishing(Arc::new(SettingsOnly)).await;
    let (shell, own) = own_shell(&host).await;
    let dispatch = Arc::new(shell.dispatch());
    let workspace = host.workspace.clone();
    let read = |app: &str| tilo_actions::remote::ResourceReadRequest {
        workspace: workspace.clone(),
        app: app.to_owned(),
        record: "mcp.server".to_owned(),
        joined: false,
        wait_ms: None,
        after: None,
        answer: tilo_actions::remote::ReadAnswer::Reading,
    };
    let person =
        tilo_actions::remote::Caller::authenticated(own.user_public_key, own.device_public_key)
            .in_workspace(workspace.clone());
    let through = |app: &str| {
        tilo_actions::remote::Caller::authenticated(own.user_public_key, [21; 32])
            .in_workspace(workspace.clone())
            .through_app(app)
    };
    let answered = |caller: tilo_actions::remote::Caller, named: &str| {
        let dispatch = Arc::clone(&dispatch);
        let read = read(named);
        async move {
            let RemoteActionMessage::ResourceReading { result, .. } =
                dispatch.answer_read(&caller, 0, read).await
            else {
                panic!("the read is answered as a reading");
            };
            result
        }
    };
    for (app, named) in [
        ("so.tilo.notes", "so.tilo.settings"),
        ("so.tilo.notes", "so.tilo.vault"),
    ] {
        let refused = answered(through(app), named).await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.to_string().contains("so.tilo.notes does not read")),
            "{app} naming {named} is refused as itself: {refused:?}"
        );
    }
    let settings = answered(through("so.tilo.settings"), "so.tilo.settings").await;
    assert!(
        settings
            .as_deref()
            .is_ok_and(|read| read.contains("listening")),
        "Settings reads its own: {settings:?}"
    );
    for named in ["so.tilo.vault", "so.tilo.settings"] {
        let shell = answered(person.clone(), named).await;
        assert!(
            shell.as_ref().is_err_and(|error| error
                .to_string()
                .contains(&format!("{} does not read", crate::shell::SHELL_APP))),
            "a read naming nobody that claims {named} is decided as the shell: {shell:?}"
        );
    }
}

/// A folder of the workspace's files, read for the device's own person alone: whom else it was
/// read for is refused, as a person's files are to an agent the workspace grants nothing.
struct PersonsFolder;

impl PublishedResources for PersonsFolder {
    fn snapshot(
        &self,
        caller: &Caller,
        _: &str,
    ) -> tokio::sync::oneshot::Receiver<Result<Reading, String>> {
        let (reply, answered) = tokio::sync::oneshot::channel();
        let _ = reply.send(match &caller.opened_for {
            None => Ok((1, Some(br#"{"entries":[]}"#.to_vec()))),
            Some(other) => Err(format!(
                "{} reads none of the person's files",
                other.acting().by
            )),
        });
        answered
    }
    fn watch(
        &self,
        _: &Caller,
        _: &str,
        _: tokio::sync::mpsc::UnboundedSender<Event>,
    ) -> Result<ResourceWatch, String> {
        Err("not followed here".to_owned())
    }
    fn unwatch(&self, _: ResourceWatch) {}
    fn invoke(
        &self,
        _: &Caller,
        _: &str,
        _: &str,
        _: Vec<u8>,
    ) -> tokio::sync::oneshot::Receiver<Receipt> {
        let (reply, answered) = tokio::sync::oneshot::channel();
        let _ = reply.send(Receipt::Accepted);
        answered
    }
}

/// An agent the session names on the shell's link reads a folder the device publishes as
/// itself, never as the device's person: it is refused what only the person reads, which the
/// person reads.
#[tokio::test(flavor = "current_thread")]
async fn an_agent_named_on_the_shell_link_reads_no_folder_as_the_devices_person() {
    use tilo_actions::remote::{RemoteActionMessage, ResourceReads as _};
    let host = device_publishing(Arc::new(PersonsFolder)).await;
    let (shell, own) = own_shell(&host).await;
    let dispatch = Arc::new(shell.dispatch());
    let workspace = host.workspace.clone();
    let read = || tilo_actions::remote::ResourceReadRequest {
        workspace: workspace.clone(),
        app: APP.to_owned(),
        record: "files/folder~".to_owned(),
        joined: false,
        wait_ms: None,
        after: None,
        answer: tilo_actions::remote::ReadAnswer::Reading,
    };
    let agent =
        tilo_actions::remote::Caller::delegated_agent("scribe", own.user_public_key, [21; 32]);
    let person =
        tilo_actions::remote::Caller::authenticated(own.user_public_key, own.device_public_key);
    let mut answers = Vec::new();
    for caller in [agent, person] {
        let RemoteActionMessage::ResourceReading { result, .. } = Arc::clone(&dispatch)
            .answer_read(&caller.in_workspace(workspace.clone()), 0, read())
            .await
        else {
            panic!("the read is answered as a reading");
        };
        answers.push(result);
    }
    assert!(
        answers[0]
            .as_ref()
            .is_err_and(|error| error.to_string().contains("scribe")),
        "{answers:?}"
    );
    assert!(
        answers[1].is_ok(),
        "the person reads their folder: {answers:?}"
    );
}

/// A follow of a resource the device publishes that asks to wait longer than any provider holds
/// a read is answered within that limit with the reading as it stands, so its caller asks again
/// rather than a call held open past the limit everything else keeps.
#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn a_follow_that_asks_to_wait_long_is_answered_within_the_remote_wait() {
    let published: Arc<dyn PublishedResources> = Arc::new(Still::default());
    let follow = tilo_actions::remote::ResourceReadRequest {
        workspace: "the-workspace".to_owned(),
        app: "so.tilo.settings".to_owned(),
        record: "sound".to_owned(),
        joined: false,
        wait_ms: Some(25_000),
        after: Some("7".to_owned()),
        answer: tilo_actions::remote::ReadAnswer::Reading,
    };
    let asked = tokio::time::Instant::now();
    let reader = Caller {
        app_id: "so.tilo.settings".to_owned(),
        workspace: "the-workspace".to_owned(),
        opened_for: None,
    };
    let reading = super::shell::published_read(&published, &reader, &follow, 7).await;
    assert!(
        asked.elapsed() <= tilo_actions::remote::MAX_REMOTE_WAIT,
        "the follow was held {:?}, past {:?}",
        asked.elapsed(),
        tilo_actions::remote::MAX_REMOTE_WAIT,
    );
    assert!(
        reading
            .as_deref()
            .is_ok_and(|reading| reading.contains("0.4")),
        "the follow is answered with the reading as it stands: {reading:?}"
    );
}

/// A connection the shell vouches for by a ticket no launch the daemon decided holds is refused:
/// the daemon admits an app's connection from its own record of the launch alone, whatever the
/// shell says.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "current_thread")]
async fn a_connection_vouched_for_by_no_decided_launch_is_refused() {
    use std::os::fd::FromRawFd as _;
    let device = device_with_shell().await;
    let (ours, _theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor or -1; this process
    // is alive.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, std::process::id(), 0) };
    let fd = i32::try_from(raw)
        .ok()
        .filter(|fd| *fd >= 0)
        .expect("pidfd_open");
    // SAFETY: pidfd_open returned a new descriptor nothing else owns.
    let pinned = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
    let refused = device
        .shell
        .vouch(
            std::os::fd::OwnedFd::from(ours),
            Some((
                runtime_collab::wire::shell::VouchedApp {
                    ticket: 999,
                    process: 0,
                    question_window: None,
                },
                pinned,
            )),
        )
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("no launch with ticket 999"),
        "{refused}"
    );
}

/// A shell decides launches ahead of the opens that take them: when its link ends, the device's
/// launcher hears which of the launches it answered on that link the shell never started, so none
/// stays recorded for a shell that is gone.
#[tokio::test(flavor = "current_thread")]
async fn a_link_that_ends_leaves_no_launch_it_never_started() {
    let device = device_with_shell().await;
    let (shell, launched) = (&device.shell, &device.launched);
    let order = shell
        .launch(runtime_collab::wire::shell::LaunchAsk::package(APP, ""))
        .await
        .unwrap();
    assert!(launched.1.lock().unwrap().is_empty(), "the link still runs");
    shell.end();
    let ended = std::time::Instant::now();
    while launched.1.lock().unwrap().is_empty() {
        assert!(
            ended.elapsed() < std::time::Duration::from_secs(10),
            "the launcher heard of the ended link's launches"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(*launched.1.lock().unwrap(), vec![order.ticket]);
}

/// A ticket for the Browser is no authority to place a question in another app or workspace.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "current_thread")]
async fn a_page_prompt_must_match_the_launch_its_connection_belongs_to() {
    use runtime_collab::wire::shell::{QuestionWindow, VouchedApp};
    let host = device_with_shell().await;
    let pid = std::process::id();
    host.launched
        .record_in(pid, BROWSER, &host.workspace, Some(WINDOW));
    let ticket = host
        .launched
        .ticket_of(pid, BROWSER, &host.workspace)
        .unwrap();
    for (app, workspace, instance) in [
        (APP, host.workspace.as_str(), CHILD_WINDOW),
        (BROWSER, "another workspace", CHILD_WINDOW),
        (BROWSER, host.workspace.as_str(), 0),
    ] {
        let (connection, _client) = std::os::unix::net::UnixStream::pair().unwrap();
        let app = VouchedApp {
            ticket,
            process: 0,
            question_window: Some(QuestionWindow {
                app: app.to_owned(),
                workspace: workspace.to_owned(),
                instance,
            }),
        };
        let error = host
            .shell
            .vouch(connection.into(), Some((app, own_pidfd())))
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("does not belong to this launch"),
            "{error}"
        );
    }
}

/// A pidfd of this test's own process: what the session hands with a process it attested.
#[cfg(target_os = "linux")]
fn own_pidfd() -> std::os::fd::OwnedFd {
    use std::os::fd::FromRawFd as _;
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor or -1; this process
    // is alive.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, std::process::id(), 0) };
    let fd = i32::try_from(raw)
        .ok()
        .filter(|fd| *fd >= 0)
        .expect("pidfd_open");
    // SAFETY: pidfd_open returned a new descriptor nothing else owns.
    unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) }
}

/// The native parts a device serves, as the launches it served each as: each link answered with
/// what it was sent, so a test hears it reached the part's server.
#[cfg(target_os = "linux")]
fn echoed_parts(served: Arc<Mutex<Vec<(String, String)>>>) -> crate::shell::ShellNativeParts {
    Arc::new(move |_, launch, stream| {
        served
            .lock()
            .unwrap()
            .push((launch.app.clone(), launch.workspace.clone()));
        std::thread::spawn(move || {
            let mut stream = stream;
            let _ = stream.set_nonblocking(false);
            let mut read = stream.try_clone().unwrap();
            let _ = std::io::copy(&mut read, &mut stream);
        });
        Ok(())
    })
}

/// A package's native part, started by the shell as a launch the daemon decided, has its link
/// served by the daemon as that launch's package: the app and workspace the daemon recorded for
/// the ticket, whatever else the part's process says.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "current_thread")]
async fn a_native_part_the_shell_started_is_served_as_its_launchs_package() {
    use std::io::{Read as _, Write as _};
    let served = Arc::new(Mutex::new(Vec::new()));
    let device = device_carrying(None, Some(echoed_parts(Arc::clone(&served)))).await;
    device
        .launched
        .record(std::process::id(), APP, &device.workspace);
    let ticket = device
        .launched
        .ticket_of(std::process::id(), APP, &device.workspace)
        .unwrap();
    let (mut part, link) = std::os::unix::net::UnixStream::pair().unwrap();
    device
        .shell
        .hand_native(
            std::os::fd::OwnedFd::from(link),
            (
                runtime_collab::wire::shell::VouchedApp {
                    ticket,
                    process: 0,
                    question_window: None,
                },
                own_pidfd(),
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        *served.lock().unwrap(),
        vec![(APP.to_owned(), device.workspace.clone())],
        "served as the launch's package, in its workspace"
    );
    part.write_all(b"read the shape").unwrap();
    let mut heard = [0_u8; 14];
    part.read_exact(&mut heard).unwrap();
    assert_eq!(
        &heard, b"read the shape",
        "the link reaches the part's server"
    );
}

/// A native part's link vouched for by a ticket no launch the daemon decided holds is refused, and
/// nothing serves it: a process the device never started is no package's part.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "current_thread")]
async fn a_native_part_of_no_decided_launch_is_refused() {
    let served = Arc::new(Mutex::new(Vec::new()));
    let device = device_carrying(None, Some(echoed_parts(Arc::clone(&served)))).await;
    let (_part, link) = std::os::unix::net::UnixStream::pair().unwrap();
    let refused = device
        .shell
        .hand_native(
            std::os::fd::OwnedFd::from(link),
            (
                runtime_collab::wire::shell::VouchedApp {
                    ticket: 999,
                    process: 0,
                    question_window: None,
                },
                own_pidfd(),
            ),
        )
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("no launch with ticket 999"),
        "{refused}"
    );
    assert!(served.lock().unwrap().is_empty(), "nothing serves it");
}

/// A device that serves no native part refuses a part's link, saying so.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "current_thread")]
async fn a_device_serving_no_native_part_refuses_its_link() {
    let device = device_carrying(None, None).await;
    device
        .launched
        .record(std::process::id(), APP, &device.workspace);
    let ticket = device
        .launched
        .ticket_of(std::process::id(), APP, &device.workspace)
        .unwrap();
    let (_part, link) = std::os::unix::net::UnixStream::pair().unwrap();
    let refused = device
        .shell
        .hand_native(
            std::os::fd::OwnedFd::from(link),
            (
                runtime_collab::wire::shell::VouchedApp {
                    ticket,
                    process: 0,
                    question_window: None,
                },
                own_pidfd(),
            ),
        )
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("serves no native part"),
        "{refused}"
    );
}
