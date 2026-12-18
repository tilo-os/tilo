//! Flow 3 of `docs/architecture/flows.md`: a laptop, an Android phone and the person's own
//! server, with no tilo.sh at all.
//!
//! The server is a real Tilo host on this machine's loopback and every device reaches it
//! directly; each test is one step of the flow, and a step the system does not do yet fails on
//! the assertion that names what is missing.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::similar_names,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    dead_code,
    reason = "in a test these are the assertion, not a hazard; a flow's steps set up more than one reads; each device and its own computer and sessions are named alike"
)]

use automerge::AutoCommit;
use collab_types::DocumentMutation;
use collab_types::DocumentRoute;
use ed25519_dalek::SigningKey;
use serde_json::json;
use tilo_peer_state::CopyRole;
use tilo_server_client::https::HttpClient as _;
use tilo_server_protocol::WorkspaceId as ServerWorkspaceId;
use tilo_server_protocol::servers::person_workspace_id;
use tilo_server_protocol::workspaces::{
    CREATE_WORKSPACE, HOST_ACTIONS_PROVIDER, HOST_WORKSPACES_RESOURCE, WorkspaceLabels,
};
use tilo_session_client::Link;
use tilo_user_identity::{DeviceCapabilities, UserIdentity};

use crate::support::flow;
// The phone's calls block, as they do on the phone's own worker thread.
use tokio::task::block_in_place;

/// The phone's own part, as the phone's tests drive it: its home and the laptop that prints its
/// ticket.
#[path = "../../../../crates/desktop/phone/tests/support/mod.rs"]
mod phone;
use crate::support::{
    DaemonHost, Device, HostSettings, TestHost, commit_change, enrol, entry_grant, record_of,
    redeem, start_host_serving, start_peer, start_server_daemon_admitting,
    start_workspace_host_relaying, wait_for,
};

/// The laptop, the Android phone and the person's server, with no tilo.sh: every address here
/// is this machine's loopback, and the host looks up no relay.
struct Rig {
    root: SigningKey,
    person: [u8; 32],
    server_device: Device,
    laptop: Device,
    phone: Device,
    host: DaemonHost,
    work: String,
    second: String,
    person_workspace: String,
    /// Each device's session in each workspace: a session enters one workspace through its
    /// entry, which is what hands it that workspace's records.
    laptop_session: Link,
    laptop_person: Link,
    phone_session: Link,
    phone_person: Link,
    /// The person's own computer, holding the workspaces they found themselves: it founds their
    /// own workspace and hands it to the server.
    desk: TestHost,
    _desk_state: tempfile::TempDir,
}

impl Rig {
    fn work_id(&self) -> ServerWorkspaceId {
        ServerWorkspaceId::parse(&self.work).unwrap()
    }

    fn home_id(&self) -> ServerWorkspaceId {
        ServerWorkspaceId::parse(&self.second).unwrap()
    }

    fn person_id(&self) -> ServerWorkspaceId {
        ServerWorkspaceId::parse(&self.person_workspace).unwrap()
    }
}

impl Rig {
    fn client(
        &self,
        session: &Link,
        device: &Device,
        label: &str,
    ) -> tilo_session_client::device::Device {
        flow::client(session, device, &self.server_device.cert, label)
    }
}

async fn rig() -> Rig {
    Box::pin(rig_admitting(&[], &["chat"])).await
}

/// [`rig`], whose server also lets the people `guests` (their roots) connect: someone the
/// workspace holds as a member of their own reaches it as their own devices do.
async fn rig_admitting(guests: &[[u8; 32]], apps: &[&str]) -> Rig {
    let (root, _) = UserIdentity::generate("Ada", 1);
    let laptop = enrol(&root, "laptop", DeviceCapabilities::primary());
    let phone = enrol(&root, "android-phone", DeviceCapabilities::member());
    let person = root.verifying_key().to_bytes();
    // The person's own workspace is founded on their own computer, as founding is signed on the
    // founder's own device and never by a server, and that computer hands it to the server: the
    // server keeps the copy beside it, answers the person's list from it, and founds nothing.
    let desk = enrol(&root, "desk", DeviceCapabilities::primary());
    let desk_state = tempfile::tempdir().unwrap();
    let desk_host =
        start_workspace_host_relaying(&root, &desk, desk_state.path(), false, true).await;
    let desk_workspaces = desk_host.server.workspaces().unwrap();
    let person_workspace =
        tilo_workspace_service::workspaces::person_workspace::found_named_by_the_fixture(
            desk_workspaces,
        )
        .await
        .unwrap();
    assert_eq!(person_workspace, person_workspace_id(&person));
    // It keeps the person's root, so it makes the workspaces their other devices ask for.
    desk_workspaces
        .serve_at_root(std::sync::Arc::new(
            tilo_workspace_service::workspaces::fixtures::RootIn(root.clone()),
        ))
        .unwrap();
    let host = start_server_daemon_admitting(
        &root,
        &desk_host,
        &desk,
        &person_workspace,
        ("the-server", apps),
        None,
        guests,
    );
    let server_device = host.device();
    // The person's computer lists their server among theirs, as `server add` does before it
    // hands a workspace over: the server's own choices over what it keeps (its entry) are kept
    // there, and every device of the person reads them.
    tilo_workspace_service::workspaces::servers::admit(
        desk_workspaces,
        &server_device.cert,
        &host.node_addr(),
    )
    .await
    .expect("the person's computer lists their server among theirs");
    desk_workspaces
        .attach_server(
            &person_workspace,
            server_device.cert.device_public_key,
            host.node_addr(),
            CopyRole::KeyHolder,
        )
        .await
        .expect("the server keeps the person's own workspace their computer hands it");
    let laptop_session = flow::session(&host, &laptop, &server_device.cert);
    let phone_session = flow::session(&host, &phone, &server_device.cert);
    for session in [&laptop_session, &phone_session] {
        flow::join(session, &person_workspace, "Ada").await;
    }
    // The person's workspaces are theirs: their laptop makes them on the server through its
    // published action, and every device of theirs takes part in each as a device of the
    // person whose workspace it is.
    let maker = flow::client(&laptop_session, &laptop, &server_device.cert, "laptop");
    let in_person = ServerWorkspaceId::parse(&person_workspace).unwrap();
    let work = flow::create_workspace(&maker, in_person, "Work").await;
    let home = flow::create_workspace(&maker, in_person, "Home").await;
    for session in [&laptop_session, &phone_session] {
        flow::join(session, &work, "Work").await;
        flow::join(session, &home, "Home").await;
    }
    let laptop_person = laptop_session.clone();
    let phone_person = phone_session.clone();
    Rig {
        root,
        person,
        server_device,
        laptop,
        phone,
        host,
        work,
        second: home,
        person_workspace,
        laptop_session,
        laptop_person,
        phone_session,
        phone_person,
        desk: desk_host,
        _desk_state: desk_state,
    }
}

/// The person signs in and controls all their workspaces on the server, and no request
/// leaves this machine's loopback for a tilo.sh or relay name.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_signs_in_and_controls_all_workspaces_without_tilosh() {
    let f = Box::pin(rig()).await;
    let laptop = f.client(&f.laptop_session, &f.laptop, "laptop");

    // Both workspaces of the person are listed, and the laptop's own device is theirs.
    let listed = laptop
        .person_workspaces(&WorkspaceLabels::new(), None)
        .await
        .expect("the server answers the person's list");
    let ids: Vec<&str> = listed
        .workspaces
        .iter()
        .map(|listed| listed.workspace.as_str())
        .collect();
    assert!(
        ids.contains(&f.work.as_str()) && ids.contains(&f.second.as_str()),
        "the laptop controls every workspace on the server: {ids:?}"
    );

    // It makes a workspace of its own through the host's published action: the server, a
    // member device of theirs, has their own computer found it, which lists it with the rest.
    let made = flow::ask(
        &laptop,
        f.work_id(),
        HOST_ACTIONS_PROVIDER,
        HOST_WORKSPACES_RESOURCE,
        CREATE_WORKSPACE,
        json!({"name": "Garden"}),
    )
    .await;
    let made = made
        .unwrap_or_else(|error| panic!("the laptop makes a workspace on the server: {error:?}"));
    let garden = made["workspace"]
        .as_str()
        .expect("the new workspace's id")
        .to_owned();
    // The make is answered once the workspace is founded and placed here; the person's list is
    // their own computer's, which writes it with the placement and reaches this server after:
    // what every device of theirs reads there a moment later.
    crate::support::wait_for(
        "the person lists the workspace their laptop made on their member server",
        || async {
            let listed = laptop
                .person_workspaces(&WorkspaceLabels::new(), None)
                .await
                .ok()?;
            listed
                .workspaces
                .iter()
                .any(|listed| listed.workspace == garden)
                .then_some(listed)
        },
    )
    .await;
}

/// Nothing of a server's reaches tilo.sh or a public relay: it is its devices' relay, and they
/// relay through the person's relays (number 0's by default) only while it is unreachable.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_reaches_tilo_sh_or_a_public_relay() {
    // The person's relays stand in for number 0's: a loopback address nothing answers on.
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("TILO_RELAY", "http://127.0.0.1:9/");
    let mut f = Box::pin(rig()).await;
    let addr = f.host.node_addr();
    let loopback = test_server::loopback_url();
    assert!(
        addr.relay_urls().all(|relay| relay.to_string() == loopback),
        "the server is reached through this machine's loopback relay alone: {addr:?}"
    );
    assert!(
        f.host.daemon.web().ip().is_loopback(),
        "the server's web UI listens on this machine's loopback: {}",
        f.host.daemon.web()
    );
    let origin = f.host.origin();
    assert!(
        !origin.contains("tilo.sh"),
        "nothing the server serves names tilo.sh: {origin}"
    );
    // Every address the devices dial is this machine's.
    assert!(
        f.host
            .iroh()
            .addr()
            .ip_addrs()
            .all(|addr| addr.ip().is_loopback()),
        "the laptop and the phone dial the server on this machine: {:?}",
        f.host.iroh().addr()
    );

    let fallback = |want: bool, why: &'static str| {
        let session = f.laptop_session.clone();
        crate::support::wait_for(why, move || {
            let status = session.status();
            let settled = status.fallback_relays == want
                && (want || status.phase == tilo_session_client::TransportPhase::Connected);
            async move { settled.then_some(()) }
        })
    };
    fallback(false, "no fallback relay while the server is reachable").await;
    f.host.daemon.stop();
    fallback(true, "the person's relays once the server is unreachable").await;
    tokio::task::block_in_place(|| f.host.daemon.start_again());
    fallback(false, "no fallback relay once the server answers again").await;
}

/// The server serves its own web UI by default, and a device setting turns it off.
///
/// There is no published action or setting that turns the server's web UI off yet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_server_serves_its_web_ui_by_default_and_a_setting_turns_it_off() {
    let f = Box::pin(rig()).await;
    let web = crate::support::https::DevHttps::new(f.host.daemon.web(), f.person);

    // On by default: the server answers on its own address over TLS a device of the person's
    // trusts, which is how its pages and the page protocol are reached.
    let served = web.post_answer("/", Vec::new()).await;
    assert!(
        served.is_ok(),
        "the server serves its web UI on its own address by default: {:?}",
        served.err()
    );

    // A setting of the server's, changed by one of its person's devices, turns it off.
    let laptop = f.client(&f.laptop_session, &f.laptop, "laptop");
    let turned_off = flow::ask(
        &laptop,
        f.work_id(),
        HOST_ACTIONS_PROVIDER,
        HOST_WORKSPACES_RESOURCE,
        "web.serve",
        json!({"serving": false}),
    )
    .await;
    assert!(
        turned_off.is_ok(),
        "the server has a published setting that stops it serving its web UI, which a \
         device of the person's turns off: {turned_off:?}"
    );
    // The listener stops as the setting is taken: a page asked while it lets go is answered
    // once more, and none is after.
    crate::support::wait_for("the server's web UI off", || async {
        web.post_answer("/", Vec::new()).await.err().map(|_| ())
    })
    .await;
}

/// The phone joins like any other device: the person's laptop prints a ticket, and the phone's
/// own device (the daemon the Android app runs in its process, driven by the app's code) redeems
/// it, enters the person's workspace on their server, lists it, and reads what the laptop wrote.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_phone_joins_like_any_other_device() {
    // The phone's daemon reads its places from the process's environment: set before it starts.
    let _home = phone::Home::new();
    let f = Box::pin(rig()).await;
    // The server the person's ticket signed in answers their devices as the person: what the
    // workspace's host keeps for them is theirs to read, with no root of theirs on the server.
    let providers = flow::ask(
        &f.client(&f.laptop_session, &f.laptop, "laptop"),
        f.work_id(),
        tilo_workspace_records::models::PROVIDER,
        tilo_workspace_records::models::RESOURCE,
        "list",
        json!({}),
    )
    .await;
    assert!(
        providers.is_ok(),
        "the server answers the laptop's person: {providers:?}"
    );
    let entry = tilo_device_identity::login::Entry {
        workspace: f.work.clone(),
        workspace_name: Some("Work".into()),
        server_cert: f.server_device.cert.clone(),
        server: tilo_api::daemon::enter::reached_of(&f.host.node_addr()),
        site: f.host.origin(),
        host_origin: f.host.origin(),
    };
    let runtime = tokio::runtime::Handle::current();
    // The record of the person's devices, which the computer that founded their own workspace
    // holds and the server keeps a copy of.
    let workspaces = f.desk.server.workspaces().unwrap().clone();
    let laptop = block_in_place(|| phone::Issuing::start(&runtime, &f.root, entry, workspaces))
        .expect("the laptop's ticket and endpoint are made");
    let mut device = block_in_place(|| tilo_runtime::in_process::Device::start(&phone::profile()))
        .expect("the phone's daemon starts");
    let before = block_in_place(|| phone::shown(&device));
    assert!(
        !before.signed_in,
        "a phone nobody signed in to shows where a ticket goes: {before:?}"
    );
    block_in_place(|| device.log_in(&laptop.ticket(), "Pixel"))
        .expect("the phone redeems the ticket the person's laptop printed");
    let devices = block_in_place(|| {
        phone::until("the phone lists the person's workspace", || {
            let devices = device.devices().map_err(|error| format!("{error:#}"))?;
            if devices
                .workspaces
                .iter()
                .any(|workspace| workspace.key == f.work)
            {
                Ok(devices)
            } else {
                Err(format!("{devices:?}"))
            }
        })
    });
    assert!(
        devices.signed_in,
        "the ticket signed the phone in: {devices:?}"
    );
    assert!(
        devices
            .workspaces
            .iter()
            .any(|workspace| workspace.key == f.work && workspace.name == "Work"),
        "the phone names the workspace as the person does: {devices:?}"
    );

    // A file the laptop writes into the workspace's folder reaches the phone: a real entry of
    // the workspace's file tree, written as a computer's folder writes it, listed by the phone's
    // daemon as `tilo ls files` lists the workspace's folder.
    let put = flow::put_file(&f.laptop_session, &f.work, "notes.txt", b"from the laptop").await;
    assert!(
        put.is_ok(),
        "the laptop's file is one of the person's workspace's folder: {put:?}"
    );
    let calls = tilo_api::calls::Calls::open(tilo_api::calls::Reach::default())
        .await
        .expect("the phone's daemon is this process's computer");
    let the_file = |row: &serde_json::Value| row["id"] == "file:notes.txt";
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let listed = loop {
        let answer = calls
            .list(Some(&f.work), Some("files"), None)
            .await
            .map_err(|error| format!("{error:#}"));
        let has_it = answer.as_ref().is_ok_and(|listed| {
            listed["rows"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(the_file))
        });
        match answer {
            Ok(listed) if has_it => break listed,
            last if std::time::Instant::now() > deadline => {
                panic!("the phone lists the laptop's file in the workspace's folder: {last:?}")
            }
            _ => tokio::time::sleep(std::time::Duration::from_millis(200)).await,
        }
    };
    assert_eq!(
        listed["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| the_file(row))
            .count(),
        1,
        "the phone lists the one file the laptop put in the workspace's folder: {listed}"
    );
    block_in_place(|| device.stop()).expect("the phone's daemon stops");
    drop(laptop);
}

/// The laptop's person lays the workspace out as a canvas, and it is their layout: the phone
/// reads the same canvas for the workspace.
///
/// The layout is the workspace's `workspace:layout`, which the server keeps: `place` puts a
/// window of an app on it, and `position` sets where on the canvas it stands.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_laptop_picks_the_canvas_shell_and_it_is_their_layout() {
    let f = Box::pin(rig()).await;
    let laptop = f.client(&f.laptop_session, &f.laptop, "laptop");
    let layout = |device, action, arguments| {
        flow::ask(
            device,
            f.work_id(),
            "tilo.layout",
            "workspace:layout",
            action,
            arguments,
        )
    };
    layout(&laptop, "place", json!({"app": "so.tilo.clocks"}))
        .await
        .unwrap_or_else(|error| panic!("the laptop places Clocks on the layout: {error:?}"));
    let read = layout(&laptop, "read", json!({}))
        .await
        .unwrap_or_else(|error| panic!("the laptop reads the layout: {error:?}"));
    let window = read["windows"]
        .as_array()
        .and_then(|windows| {
            windows
                .iter()
                .find(|window| window["app"] == "so.tilo.clocks")
        })
        .and_then(|window| window["key"].as_str())
        .unwrap_or_else(|| panic!("the layout shows the window the laptop placed: {read}"))
        .to_owned();
    layout(
        &laptop,
        "position",
        json!({"window": window, "x": 120, "y": 80}),
    )
    .await
    .unwrap_or_else(|error| panic!("the laptop stands the window on the canvas: {error:?}"));

    // The phone reads the same layout, with the laptop's window on it: the laptop's change
    // reaches the phone's copy of the layout a moment after it answers.
    let phone = f.client(&f.phone_session, &f.phone, "android-phone");
    crate::support::wait_for("the phone reads the laptop's canvas", || async {
        let seen = layout(&phone, "read", json!({})).await.ok()?;
        seen["windows"]
            .as_array()
            .is_some_and(|windows| windows.iter().any(|shown| shown["key"] == window.as_str()))
            .then_some(seen)
    })
    .await;
}

/// A chat turn writes a view: the person writes to their agent in Chat from the laptop, as any
/// device or agent of theirs does, and the agent answers "Child mortality in Africa by country
/// since 2000" with a view of that data, backed by a dataset resource of the workspace that
/// reaches every device.
///
/// What starts the turn is Chat's `write_to`: a message in the one direct conversation with the
/// agent, which is the agent's trigger. The turn runs on the server, where the workspace's agents
/// run, not on the laptop that wrote, and its answer is a message in that conversation, which the
/// phone reads.
///
/// The model asks to show the workbook by its app path. Only the live card sent by Chat
/// carries its resource reference, which the phone follows even after reconnecting.
///
/// The turn answers on the server, and the reading device is sent the conversation's documents,
/// sealed for the conversation's readers (the person and their agent): that device's session
/// takes the keys of the set its records name, and reads the answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_chat_turn_writes_a_view_backed_by_a_dataset() {
    const QUESTION: &str = "Child mortality in Africa by country since 2000";
    const SHEETS: &str = "so.tilo.sheets";
    const BOOK: &str = "tl:so.tilo.sheets:root-lpy3iqko";
    const TITLE: &str = "Child mortality per 1,000 live births (fictional sample)";

    let f = Box::pin(rig_admitting(&[], &["chat", "sheets"])).await;
    let fake = fake_model_providers::FakeProviders::start().await.unwrap();
    let laptop = f.client(&f.laptop_session, &f.laptop, "laptop");
    flow::run_work_on(&laptop, f.work_id(), &fake.openai_api_url(), "custom-model").await;
    // The person leaves their server their workspaces' compute, as they do on a device of
    // theirs that keeps their root: its agents' turns run there while none of their own devices
    // does, and the desk's root certifies the key it signs as the agent.
    flow::offer_compute(f.desk.server.workspaces().unwrap(), &f.host).await;
    flow::make_agent(&laptop, &f.work, "Scout", "scout").await;
    flow::wait_for_agent_approved(
        f.desk.server.workspaces().unwrap(),
        &f.work,
        &flow::key_of(&f.server_device.cert),
    )
    .await;
    let chat = f
        .host
        .app_tapp("so.tilo.chat")
        .expect("the server has Chat installed");
    flow::start_app(&laptop, &f.work, "so.tilo.chat", Some(&chat)).await;

    // The source data is fictional. Put it in the workspace through Sheets, outside
    // the conversation, so an echo of the question cannot supply the result.
    let cells = [
        "Country", "2000", "2020", "Luma", "71", "35", "Neri", "83", "46",
    ];
    let sheets = f
        .host
        .app_tapp(SHEETS)
        .expect("the server has Sheets installed");
    flow::start_app(&laptop, &f.work, SHEETS, Some(&sheets)).await;
    flow::ask(
        &laptop,
        f.work_id(),
        SHEETS,
        BOOK,
        "write_cells",
        json!({
            "sheet": "Sheet1",
            "refs": ["A1","B1","C1","A2","B2","C2","A3","B3","C3"],
            "inputs": cells,
        }),
    )
    .await
    .expect("the laptop writes the sample dataset");
    fake.reply_with_tool(
        QUESTION,
        "answer_with_document",
        json!({"path":"sheets","title":TITLE}),
    );

    let sent = flow::write_to(&laptop, f.work_id(), f.person, "scout", QUESTION)
        .await
        .unwrap_or_else(|error| panic!("the laptop writes to the person's agent: {error:?}"));
    assert_eq!(
        (&sent["kind"], &sent["label"]),
        (&json!("tl.so.tilo.chat.Message"), &json!(QUESTION)),
        "the server's Chat answers the message it wrote to the agent: {sent}"
    );
    eprintln!("dataset written, question accepted");
    let card = received_workbook(&f.phone_session, &f.work, TITLE, &fake, "first delivery").await;
    assert!(
        fake.requests()
            .iter()
            .any(|request| request.json.to_string().contains(QUESTION)),
        "the agent's turn asked the workspace's model what the laptop wrote: {sent}"
    );

    assert_eq!(card.app, SHEETS);
    assert_eq!(card.reference.kind, "tilo.window");
    assert_eq!(workbook_address(&card), Some(BOOK));
    eprintln!("first delivery verified the workspace workbook reference");

    // Reopen Chat from a fresh phone session. Resolve the received window in the
    // recipient's workspace and read the grid through the app it actually names.
    let reopened = flow::session(&f.host, &f.phone, &f.server_device.cert);
    flow::join(&reopened, &f.work, "Work").await;
    let again = received_workbook(&reopened, &f.work, TITLE, &fake, "reopened conversation").await;
    assert_eq!(again, card);
    let phone = f.client(&reopened, &f.phone, "android-phone");
    let target = workbook_address(&again).expect("the reopened card names its workbook");
    let read = flow::ask(
        &phone,
        f.work_id(),
        &again.app,
        target,
        "read_cells",
        json!({"sheet":"Sheet1", "range":"A1:C3"}),
    )
    .await
    .expect("the phone reads the shared workbook");
    assert_eq!(read, json!(cells));
    eprintln!("reopened workbook grid verified");
}

/// Report only bounded phase changes. A tool result or a title in plain text
/// does not stand in for the resource reference on the recipient's copy.
async fn received_workbook(
    session: &Link,
    workspace: &str,
    title: &str,
    fake: &fake_model_providers::FakeProviders,
    phase: &str,
) -> tilo_reference::ResourceAt {
    let mut last = None;
    let mut remaining = 8_u8;
    flow::chat_matching(session, None, workspace, phase, |docs, text| {
        let card = docs.iter().find_map(|doc| workbook_card(doc, title));
        let outcome = [
            ("installed but not running", "not running"),
            ("no completed workspace resource", "no resource"),
            ("before the read", "provider mismatch"),
            ("changed documents during the read", "document changed"),
            ("no read action", "no reader"),
            ("not_permitted", "refused"),
            ("The document was not shown", "share failed"),
            ("It is shown live", "posted"),
            ("Done: ", "answered"),
        ]
        .into_iter()
        .find_map(|(part, state)| text.contains(part).then_some(state))
        .unwrap_or("pending");
        let now = (
            fake.tool_progress(),
            outcome,
            text.contains(title),
            card.is_some(),
        );
        if last != Some(now) && remaining > 0 {
            eprintln!(
                "{phase} tool={:?} reply={} title={} resource={}",
                now.0, now.1, now.2, now.3
            );
            remaining -= 1;
            last = Some(now);
        }
        card
    })
    .await
}

/// A window on a workbook must identify the same record in its published
/// address and its record field. A window on the app alone names no workbook.
fn workbook_address(card: &tilo_reference::ResourceAt) -> Option<&str> {
    let record = card.record.as_deref().filter(|id| !id.is_empty())?;
    let address = card.reference.id.as_str();
    (address == format!("tl:{}:{record}", card.app)).then_some(address)
}

/// Read the reference on the visible title, not an app name in a message's text.
fn workbook_card(doc: &AutoCommit, title: &str) -> Option<tilo_reference::ResourceAt> {
    use automerge::{ObjType, ReadDoc as _, Value};
    let mut pending = vec![automerge::ROOT];
    while let Some(parent) = pending.pop() {
        for (value, id) in doc.values(&parent) {
            match value {
                Value::Object(ObjType::Text) if doc.text(&id).ok()? == title => {
                    for mark in doc.marks(&id).ok()? {
                        if mark.start == 0
                            && mark.end == title.chars().count()
                            && tilo_resource_store::wire::mark_name(mark.name())
                                == tilo_reference::embed::MARK
                            && let Some(tilo_reference::Embed::Resource(at)) = mark
                                .value()
                                .as_str()
                                .and_then(tilo_reference::Embed::of_mark)
                        {
                            return Some(at);
                        }
                    }
                }
                Value::Object(ObjType::Text) | Value::Scalar(_) => {}
                Value::Object(_) => pending.push(id),
            }
        }
    }
    None
}

/// An alarm the person sets on the laptop through their agent rings on the phone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_alarm_set_on_laptop_through_the_agent_rings_on_the_phone() {
    let f = Box::pin(rig()).await;
    let laptop = f.client(&f.laptop_session, &f.laptop, "laptop");
    let rung = flow::ask(
        &laptop,
        f.work_id(),
        "so.tilo.clocks",
        "tl:so.tilo.clocks",
        "add_alarm",
        json!({"label": "Standup", "hour": 7, "minute": 0}),
    )
    .await;
    let set = rung.unwrap_or_else(|error| {
        panic!(
            "an alarm set on the laptop is a resource every device of the person's rings: {error:?}"
        )
    });
    assert!(
        set["made"][0]["address"]
            .as_str()
            .is_some_and(|made| made.starts_with("tl:so.tilo.clocks:")),
        "the alarm is one resource of the person's workspace, which the phone watches: {set}"
    );
}

/// Someone who has never used Tilo joins on the web through an invitation: they open one app
/// as a page, and the workspace's canvas as HTML.
///
/// The browser's first page is the static web entry's, on a host of its own; it hands a
/// workspace's page addresses (`/w/<workspace>/<app>`) to the server, as this test asks the
/// server for them. What the page then renders over its link is the holding device's
/// (`tilo-runtime`'s `key_sessions::pages`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_newcomer_joins_on_the_web_and_opens_an_app_as_a_page() {
    let (root, _) = UserIdentity::generate("Ada", 1);
    let server_device = enrol(&root, "the-server", DeviceCapabilities::member());
    let guest = SigningKey::generate(&mut getrandom::rand_core::UnwrapErr(getrandom::SysRng));
    let guest_key = guest.verifying_key().to_bytes();
    let state = tempfile::tempdir().unwrap();
    let guests = [guest_key];
    let host = start_host_serving(
        &root,
        &server_device,
        state.path(),
        "127.0.0.1:0".parse().unwrap(),
        HostSettings {
            plain_listen: Some("127.0.0.1:0".parse().unwrap()),
            guests: &guests,
            ..HostSettings::default()
        },
    )
    .await;
    let workspace = host
        .server
        .workspaces()
        .unwrap()
        .create("Garden")
        .await
        .unwrap();

    // The newcomer's browser takes the invitation and opens one app of the workspace.
    let tab = enrol(&guest, "firefox", DeviceCapabilities::member());
    let invitation = entry_grant(
        &host,
        &root,
        &server_device,
        &workspace.workspace,
        guest_key,
    )
    .await;
    redeem(&host, invitation, &tab.cert, &tab.key).await;
    let page = start_peer(
        host.iroh(),
        tab.cert.clone(),
        server_device.cert.clone(),
        tab.key.clone(),
    );
    // The newcomer entered through a link, so it joins through its entry, not as one of the
    // workspace's own person's devices.
    flow::join_entered(&page, &workspace.workspace).await;
    // One app of the workspace, opened as a page: the person's view of its layout, which a
    // page writes and reads as `layout_views`' pages do.
    let person = hex::encode(guest_key);
    let view = DocumentRoute {
        app_id: flow::DESKTOP_APP.into(),
        cluster_id: workspace.workspace.clone(),
        document: tilo_desktop_model::person_view::resource_of(&person),
    };
    let mut doc = AutoCommit::new();
    tilo_desktop_model::person_view::PersonView::default()
        .write(&mut doc)
        .unwrap();
    commit_change(&mut doc);
    let opened =
        flow::try_written_entered(&page, &view, &DocumentMutation::Snapshot(doc.save())).await;
    assert!(
        opened.is_ok() && record_of(&page, &view).is_some(),
        "the newcomer opens an app of the workspace as a page: {opened:?}"
    );

    // And the workspace's canvas, as HTML a browser renders: the page the web entry forwards
    // to the server, whose script dials the server's page link and proves the newcomer's
    // device there.
    let origin = host.web.plain_origin.clone().unwrap();
    let canvas = tilo_server_protocol::page::PageAddress {
        workspace: workspace.workspace.clone(),
        app: tilo_server_protocol::page::DESKTOP.into(),
        show: None,
    };
    let (status, body) =
        flow::get(flow::address_of(&origin), &canvas.path()).unwrap_or((0, String::new()));
    assert!(
        status == 200
            && body.contains(&workspace.workspace)
            && body.contains(&host.web.link.origin)
            && body.contains(tilo_server_protocol::web::LINK_PAGE_PATH),
        "the workspace's 2D canvas is served as HTML to a browser that joined on the web, \
         dialling the server's page link (status {status}): {body}"
    );
}

/// Their brother uses the Android app only to sync his files through Tilo: his device reaches
/// the files, and nothing else of the workspace.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_brothers_device_syncs_only_files() {
    // Their brother is a person of their own, with his own identity and phone.
    let (brother, _) = UserIdentity::generate("Bram", 1);
    let bram_root = brother.verifying_key().to_bytes();
    let bram = hex::encode(bram_root);
    let f = Box::pin(rig_admitting(&[bram_root], &["chat"])).await;
    let laptop = f.client(&f.laptop_session, &f.laptop, "laptop");
    // The workspace's Files are shared with him, and nothing else of it.
    let shared = flow::ask_permissions(
        &laptop,
        f.work_id(),
        &f.work,
        "grant.set",
        json!({
            "person": bram,
            "address": format!("{}/files/**", f.work),
            "role": "editor",
        }),
    )
    .await;
    let shared =
        shared.unwrap_or_else(|error| panic!("the laptop shares Files with Bram: {error:?}"));
    assert_eq!(
        shared["scope"],
        json!(format!(
            "workspace:{}/app:{}/**",
            f.work,
            fs_protocol::tree::FILES_APP
        )),
        "`<workspace>/files/**` names the workspace's Files"
    );

    // His phone, certified by his own root, takes part in the workspace as his device.
    let phone = enrol(&brother, "bram-phone", DeviceCapabilities::member());
    let session = flow::session_entered(
        &f.host,
        &brother,
        &phone,
        &f.server_device.cert,
        &f.work,
        "bram-phone",
    )
    .await;
    let put = flow::put_file(&session, &f.work, "holiday.txt", b"from Bram's phone").await;
    assert!(
        put.is_ok(),
        "Bram's phone writes in the workspace's Files: {put:?}"
    );
    // The owner sees what he wrote.
    flow::folder_index(&f.laptop_session, &f.work, "the owner's folder").await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while flow::file_count(&f.laptop_session, &f.work) == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the owner's laptop sees the file Bram's phone wrote"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // Seam: what his devices hold, the keys they are given and the frames refused to them.
    brother_holds_only_files(&session, &f.work);
    let index = flow::tree_route(&f.work, 0);
    let folder_before = route_epoch(&f.laptop_session, &index)
        .expect("the owner holds the keys the folder is sealed with");

    // Notes are not his: a note his phone writes is refused.
    let note = DocumentRoute {
        app_id: "so.tilo.notes".into(),
        cluster_id: f.work.clone(),
        document: "note-1".into(),
    };
    let mut doc = AutoCommit::new();
    automerge::transaction::Transactable::put(&mut doc, automerge::ROOT, "title", "Bram's")
        .unwrap();
    commit_change(&mut doc);
    let written = flow::try_written(&session, &note, &DocumentMutation::Snapshot(doc.save())).await;
    assert!(written.is_err(), "Bram's phone writes no note");

    // He gives no more than he holds.
    let device = f.client(&session, &phone, "bram-phone");
    let beyond = flow::ask_permissions(
        &device,
        f.work_id(),
        &f.work,
        "grant.set",
        json!({
            "person": "everyone",
            "address": format!("{}/files/**", f.work),
            "role": "moderator",
        }),
    )
    .await;
    // The workspace refuses what he asks for before the host asks who signs it.
    assert!(
        beyond
            .as_ref()
            .is_err_and(|error| !format!("{error:?}").contains("from their own device")),
        "Bram gives nobody more than his own role over Files: {beyond:?}"
    );

    // He lists who is in the workspace, himself among them, from the workspace he holds.
    let listed = members_held(&session, &f.work);
    assert!(
        listed.role_of(&bram).is_some(),
        "Bram is one of them: {:?}",
        listed.members.keys().collect::<Vec<_>>()
    );

    // Seam: taking Files back from him, and the key epoch that ends his reach.
    brother_is_refused_the_note(&session, &note);
    the_owner_takes_the_share_back(&f, &bram).await;
    let owner = f.laptop_session.clone();
    let sealed = index.clone();
    let folder_after = wait_for(
        "the folder's group epoch to move when the share is taken back",
        move || {
            let owner = owner.clone();
            let sealed = sealed.clone();
            async move { route_epoch(&owner, &sealed).filter(|epoch| *epoch > folder_before) }
        },
    )
    .await;
    assert!(
        folder_after > folder_before,
        "the folder's group epoch moves when the share is taken back: {folder_before} -> \
         {folder_after}"
    );
    a_file_written_after_it_is_out_of_his_reach(&f, &session, &f.laptop_session, folder_after)
        .await;
}

/// The workspace's member list as `phone`'s session holds it: the governance the replica it
/// holds keeps, which every member reads.
fn members_held(phone: &Link, workspace: &str) -> tilo_action_policy::WorkspacePolicy {
    let id = tilo_desktop_model::WorkspaceId::parse(workspace).expect("a workspace's id");
    let replica = phone
        .engine()
        .owner()
        .replica(id)
        .expect("the workspace it holds");
    replica
        .read(|peer| peer.governance().member_policy().ok())
        .expect("its governance reads")
}

/// The part of the workspace the Files are: `<workspace>/files/**`, named by the app's own id,
/// as the share and its end both write it.
fn files_share(workspace: &str) -> tilo_action_policy::TreePath {
    tilo_action_policy::TreePath::workspace(workspace)
        .app(fs_protocol::tree::FILES_APP)
        .rest()
}

/// The state of `route`'s keys as `phone`'s session gives it: `ready at epoch N` once it holds
/// the keys the record is sealed with, at the group's epoch, `waiting` while it holds none.
fn route_keys(phone: &Link, route: &DocumentRoute) -> Option<String> {
    let prefix = format!("route {}/{}: ", route.app_id, route.document);
    phone.status().key_state.lines().find_map(|line| {
        line.strip_prefix(&prefix)
            .map(|state| state.trim_end_matches(';').to_owned())
    })
}

/// The epoch of the group whose keys `route` is sealed with, as `phone`'s session holds them:
/// `None` while it holds none. A group's epoch moves whenever its membership does, so a device
/// the share left out is handed nothing of the epoch after it.
fn route_epoch(phone: &Link, route: &DocumentRoute) -> Option<u64> {
    route_keys(phone, route)?
        .strip_prefix("ready at epoch ")?
        .parse()
        .ok()
}

/// What the brother's phone holds of the workspace: the folder and its file, whose keys it has,
/// and no other app's record.
fn brother_holds_only_files(phone: &Link, workspace: &str) {
    let index = flow::tree_route(workspace, 0);
    assert!(
        route_epoch(phone, &index).is_some(),
        "the brother's phone holds the keys the folder is sealed with: {}",
        phone.status().key_state
    );
    assert_eq!(
        flow::file_count(phone, workspace),
        1,
        "the brother's phone holds the workspace's file tree and the file written in it"
    );
}

/// The brother's phone is handed no keys of a note and keeps none of it: the key service
/// answers his device nothing for a record outside the part it holds.
fn brother_is_refused_the_note(phone: &Link, note: &DocumentRoute) {
    assert!(
        route_epoch(phone, note).is_none(),
        "the brother's phone is handed no keys of a note: {}",
        phone.status().key_state
    );
    assert!(
        record_of(phone, note).is_none(),
        "the brother's phone keeps no change of a note"
    );
}

/// The owner takes the share back, as the one who gave it: the member's last part is gone, and
/// with it he leaves the workspace's members.
async fn the_owner_takes_the_share_back(f: &Rig, bram: &str) {
    let membership =
        tilo_session_client::membership::Membership::of(f.laptop_session.engine(), f.work_id());
    let taken = membership
        .set_scoped_role(
            tilo_action_policy::Grantee::person(bram.to_owned()),
            files_share(&f.work),
            None,
        )
        .await;
    taken.unwrap_or_else(|error| {
        panic!("the owner takes back the share they gave, and the brother leaves with it: {error}")
    });
    membership
        .settled(&f.laptop_session)
        .await
        .expect("the host holds the share taken back");
    // Losing the last part is leaving: the workspace's member list no longer names him.
    let listed = members_held(&f.laptop_session, &f.work);
    assert!(
        !listed.members.contains_key(bram),
        "the brother is no member of the workspace once the last part is taken back: {:?}",
        listed.members.keys().collect::<Vec<_>>()
    );
}

/// A file the owner writes after the share was taken back is out of the brother's reach: the
/// folder's group moved past his device, so his phone keeps no change of it.
async fn a_file_written_after_it_is_out_of_his_reach(
    f: &Rig,
    phone: &Link,
    laptop: &Link,
    epoch: u64,
) {
    let index = flow::tree_route(&f.work, 0);
    let held = route_epoch(phone, &index);
    let kept = flow::file_count(phone, &f.work);
    let after = flow::put_file(laptop, &f.work, "After.md", b"what he no longer reads").await;
    assert!(
        after.is_ok(),
        "the owner writes another file into the folder: {after:?}"
    );
    // The folder's keys are decided without his device now: the commit that follows the
    // removal moves the group's epoch past him, and his phone never reaches the one after it.
    assert!(
        held.is_none_or(|held| held < epoch),
        "the brother's phone holds the folder's keys at no epoch past his removal: {held:?} \
         against {epoch}"
    );
    assert!(
        flow::file_count(phone, &f.work) <= kept,
        "the file written after it never reaches the brother's phone"
    );
}

/// Every device manages every other: from the phone, the laptop and the server are renamed in
/// the person's record of their devices, and every list shows the new name.
///
/// Updating another device is a call from one daemon to the other's, so it is asserted where
/// both run one: tilo-runtime's `device::flow_laptop_phone_server`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_every_device_manages_every_other() {
    let f = Box::pin(rig()).await;
    let phone = f.client(&f.phone_session, &f.phone, "android-phone");
    let laptop_key = flow::key_of(&f.laptop.cert);

    // The person's devices are a record of their own workspace, written by the computer that
    // certifies them, which founded it, and kept by the server with them.
    let workspaces = f.desk.server.workspaces().unwrap();
    for device in [&f.laptop, &f.phone, &f.server_device] {
        workspaces.keep_issued_device(&device.cert, "").await;
    }
    // The phone renames the laptop and the server there, as any record's action.
    for (key, name) in [
        (laptop_key.as_str(), "Ada's laptop"),
        (
            flow::key_of(&f.server_device.cert).as_str(),
            "Hallway server",
        ),
    ] {
        flow::ask(
            &phone,
            f.person_id(),
            "so.tilo.devices",
            "tilo.devices",
            "name-device",
            json!({"device": key, "name": name}),
        )
        .await
        .unwrap_or_else(|error| panic!("the phone names the device {key}: {error:?}"));
    }
    // Every list shows the phone's name for the laptop: the person's own computer reads it in
    // its copy of their record.
    crate::support::wait_for(
        "the phone's name for the laptop reaches every list",
        || async {
            let record = tilo_workspace_service::workspaces::person_workspace::read::<
                tilo_workspace_service::workspaces::person_workspace::devices::Devices,
            >(
                workspaces,
                tilo_workspace_service::workspaces::person_workspace::devices::DEVICES,
            )
            .await
            .ok()?;
            record
                .devices
                .iter()
                .any(|(key, device)| {
                    key.as_str() == laptop_key && device.name.as_deref() == Some("Ada's laptop")
                })
                .then_some(())
        },
    )
    .await;
}

/// The offer of a window the laptop has, made to the phone, as the record of the person's devices
/// keeps it on the computer that holds it.
async fn offered_to_the_phone(
    f: &Rig,
    laptop_key: &str,
) -> Option<tilo_workspace_service::workspaces::person_workspace::devices::ContinuityOffer> {
    use tilo_workspace_service::workspaces::person_workspace::{self, devices};
    let workspaces = f.desk.server.workspaces().unwrap();
    person_workspace::read::<devices::Devices>(workspaces, devices::DEVICES)
        .await
        .ok()?
        .continuity
        .iter()
        .find(|(from, _)| from.as_str() == laptop_key)
        .map(|(_, offer)| offer.clone())
}

/// One device moves a window onto another device's monitor: the laptop's Files window, on the
/// Work record it shows, is offered to the phone alone, at the phone's screen. The phone opens the
/// same app on the same record there and says it did, which is what closes the laptop's window. A
/// phone that cannot open it says why, and the window stays on the laptop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_window_moves_onto_another_devices_monitor() {
    let f = Box::pin(rig()).await;
    let laptop = f.client(&f.laptop_session, &f.laptop, "laptop");
    let phone = f.client(&f.phone_session, &f.phone, "android-phone");
    let workspaces = f.desk.server.workspaces().unwrap();
    for device in [&f.laptop, &f.phone, &f.server_device] {
        workspaces.keep_issued_device(&device.cert, "").await;
    }
    let (laptop_key, phone_key) = (flow::key_of(&f.laptop.cert), flow::key_of(&f.phone.cert));
    let window = json!({"workspace": f.work, "app": "so.tilo.files", "record": "home/welcome.txt"});
    let show = |output: &str| {
        json!({
            "from": laptop_key,
            "device": phone_key,
            "window": window,
            "output": output,
        })
    };

    // The laptop shows its window on the phone's screen.
    flow::ask(
        &laptop,
        f.person_id(),
        "so.tilo.devices",
        "tilo.devices",
        "show-window-on-device",
        show("phone-screen"),
    )
    .await
    .unwrap_or_else(|error| panic!("the laptop shows its window on the phone: {error:?}"));
    // The offers and answers are the devices' writes on their copies of the record; the read
    // here is the person's own computer's copy, which takes them a moment to reach.
    let offer = crate::support::wait_for("the phone is offered the window", || async {
        offered_to_the_phone(&f, &laptop_key).await
    })
    .await;
    assert_eq!(
        (
            offer.to.as_str(),
            offer.output.as_str(),
            offer.workspace.as_str(),
            offer.app_id.as_str(),
            offer.resource.as_str(),
        ),
        (
            phone_key.as_str(),
            "phone-screen",
            f.work.as_str(),
            "so.tilo.files",
            "home/welcome.txt",
        ),
        "the phone is asked to open the same app on the same record, at its screen"
    );

    // The phone opened it and says so: the laptop reads that, which closes its own window.
    flow::ask(
        &phone,
        f.person_id(),
        "so.tilo.devices",
        "tilo.devices",
        "answer-continuity",
        json!({"from": laptop_key, "at_ms": offer.shown_ms, "device": phone_key, "taken": true}),
    )
    .await
    .unwrap_or_else(|error| panic!("the phone says it opened the window: {error:?}"));
    let answered = crate::support::wait_for("the phone's answer reaches the laptop", || async {
        offered_to_the_phone(&f, &laptop_key)
            .await
            .and_then(|seen| seen.answer_of(&phone_key))
    })
    .await;
    assert!(answered, "the laptop reads that the phone shows the window");

    // Shown again, the phone cannot open it, and says why: the window stays on the laptop.
    flow::ask(
        &laptop,
        f.person_id(),
        "so.tilo.devices",
        "tilo.devices",
        "show-window-on-device",
        json!({
            "from": laptop_key,
            "device": phone_key,
            "window": window,
            "at_ms": offer.shown_ms + 1,
        }),
    )
    .await
    .unwrap_or_else(|error| panic!("the laptop shows its window on the phone again: {error:?}"));
    flow::ask(
        &phone,
        f.person_id(),
        "so.tilo.devices",
        "tilo.devices",
        "answer-continuity",
        json!({
            "from": laptop_key,
            "at_ms": offer.shown_ms + 1,
            "device": phone_key,
            "taken": false,
            "reason": "Files isn't installed on android-phone",
        }),
    )
    .await
    .unwrap_or_else(|error| panic!("the phone says why it could not open it: {error:?}"));
    let answer = crate::support::wait_for("the phone's refusal reaches the laptop", || async {
        let seen = offered_to_the_phone(&f, &laptop_key).await?;
        (seen.shown_ms > offer.shown_ms)
            .then(|| seen.answered_by(&phone_key).cloned())
            .flatten()
    })
    .await;
    assert!(!answer.taken, "the window stays on the laptop");
    assert_eq!(answer.reason, "Files isn't installed on android-phone");

    // A window is shown on another of the person's devices, never on the one it is on.
    assert!(
        flow::ask(
            &laptop,
            f.person_id(),
            "so.tilo.devices",
            "tilo.devices",
            "show-window-on-device",
            json!({"from": laptop_key, "device": laptop_key, "window": window}),
        )
        .await
        .is_err(),
        "a window shown on the device it is on is refused"
    );
}

/// A newcomer's browser joins through the static web entry page while the server has no
/// domain name: the browser reaches the server peer-to-peer over iroh through a relay that
/// carries only sealed traffic, and the certificate, with no name set, comes from a local CA
/// under the person's root.
///
/// The entry page is the static web entry's, on a host of its own: it hands its page the line
/// the server keeps in its state (`web-host.json`, `TILO_WEB_HOME_HOST_INFO`), and the page
/// dials the server as that names it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_newcomer_browser_joins_through_the_static_entry_with_no_domain_name() {
    let (root, _) = UserIdentity::generate("Ada", 1);
    let server_device = enrol(&root, "the-server", DeviceCapabilities::member());
    let state = tempfile::tempdir().unwrap();
    let host = start_host_serving(
        &root,
        &server_device,
        state.path(),
        "127.0.0.1:0".parse().unwrap(),
        HostSettings {
            plain_listen: Some("127.0.0.1:0".parse().unwrap()),
            ..HostSettings::default()
        },
    )
    .await;
    assert!(
        host.server.node_addr().relay_urls().next().is_some(),
        "the server is reached through a relay, so a browser behind any network finds it"
    );
    // Found in the server's state as its deployment finds it there, wherever below it is kept.
    let body = kept_below(state.path(), "web-host.json").unwrap_or_else(|| {
        panic!("the server keeps what a static entry page hands a browser before it holds anything")
    });

    // The page hands the browser the server's own address, to reach it peer-to-peer: no site
    // name, and the relay it dials.
    let relay = host
        .server
        .node_addr()
        .relay_urls()
        .next()
        .map(ToString::to_string)
        .unwrap_or_default();
    assert!(
        !relay.is_empty() && body.contains(&relay),
        "the entry page hands the browser the server's relay address ({relay}), through which \
         the browser reaches the server itself: {body}"
    );
    assert!(
        !body.contains("tilo.sh"),
        "the entry page names no tilo.sh site: the browser reaches the server itself"
    );

    // With no domain name, the certificate comes from a local CA under the person's root: Ada's
    // devices trust it, and another person's do not.
    let adas = crate::support::https::DevHttps::new(host.web.addr, root.verifying_key().to_bytes());
    let answer = adas.post_answer("/", Vec::new()).await;
    assert!(
        answer.is_ok(),
        "Ada's device trusts the certificate her server's local CA issued: {:?}",
        answer.err()
    );
    let (bob, _) = UserIdentity::generate("Bob", 1);
    let bobs = crate::support::https::DevHttps::new(host.web.addr, bob.verifying_key().to_bytes());
    let refused = bobs
        .post_answer("/", Vec::new())
        .await
        .expect_err("another person's device does not trust Ada's local CA");
    assert!(
        refused.contains("UnknownIssuer"),
        "the certificate is refused for its issuer: {refused}"
    );
}

/// The text of the file `name` somewhere below `dir`, as a deployment finds what its server
/// keeps in its state.
fn kept_below(dir: &std::path::Path, name: &str) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    entries.filter_map(Result::ok).find_map(|entry| {
        let path = entry.path();
        if path.is_dir() {
            kept_below(&path, name)
        } else if entry.file_name() == name {
            std::fs::read_to_string(path).ok()
        } else {
            None
        }
    })
}
/// The end of the laptop's model served to a workspace a server holds: the laptop (a device of
/// the person) registers the model it runs through the workspace's own action, from its session;
/// the phone asks the workspace's model and the model answers from the laptop, over the laptop's
/// connection to the host. When the laptop's session ends, the same ask is refused with the
/// laptop named as offline.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flow_a_devices_model_serves_a_workspace_a_server_holds_and_its_offline_refusal() {
    use tilo_person_services::PersonServices;
    use tilo_person_services::device_models::DeviceModels;
    use tilo_person_services::model_answers::scripted::{Reply, ScriptedProvider};

    let f = Box::pin(rig()).await;
    // The laptop's model, as its own computer runs it: a model service on its loopback, answered
    // here by a script so the test reads what it said.
    let scripted = ScriptedProvider::answering([Reply::text("the plan is ready")]);
    let laptop_services = PersonServices::of(f.desk.server.workspaces().unwrap());
    laptop_services.answer_models_with(scripted.clone());
    let served = tilo_peer_state::actions::ActionService::new(
        f.laptop.key.clone(),
        std::sync::Arc::new(DeviceModels::new(laptop_services))
            as std::sync::Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
    );
    // The laptop holds the workspace it serves, its person's other devices in its group: what
    // admits the host's call here, as the workspace's membership does in production.
    served.hold(tilo_peer_state::direct::Replica::new(
        tilo_peer_state::fixture::Founding::by(&(f.laptop.key.clone(), f.laptop.cert.clone()))
            .named(&f.work)
            .with([&f.phone.cert, &f.server_device.cert])
            .at(tilo_clock::wall())
            .exact(),
    ));
    f.laptop_session.answer_with(served);

    // The laptop links its model into the workspace the server holds, as Settings on it does: the ask goes
    // over its session, and the workspace keeps the laptop's key as the provider's device.
    let laptop = f.client(&f.laptop_session, &f.laptop, "laptop");
    let linked = flow::ask(
        &laptop,
        f.work_id(),
        tilo_workspace_records::models::PROVIDER,
        tilo_workspace_records::models::RESOURCE,
        "link-this-computer",
        json!({"computer": {
            "providers": [{
                "id": "ollama",
                "name": "The laptop's model",
                "protocol": "open-ai-compatible",
                "endpoint": "http://127.0.0.1:11434/v1",
                "models": ["llama3.2"],
                "defaultModel": "llama3.2"
            }],
            "default": {"provider": "ollama", "model": "llama3.2"}
        }}),
    )
    .await
    .unwrap_or_else(|error| panic!("the laptop links its model: {error:?}"));
    let served_by = linked["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|provider| provider["id"] == "ollama")
        .and_then(|provider| provider["servedBy"].as_object())
        .expect("the provider says which device serves it");
    assert_eq!(served_by["name"], "laptop");
    assert_eq!(
        served_by["online"], true,
        "the host reaches the laptop that asked: {linked}"
    );

    // The phone asks the workspace's model: the host asks the laptop, which answers.
    let phone = f.client(&f.phone_session, &f.phone, "phone");
    let request = json!({
        "messages": [{"role": "user", "content": [{"type": "text", "text": "what is planned?"}]}],
        "tools": [],
        "tool_choice": "auto",
        "max_output_tokens": 64
    });
    let answered = flow::ask(
        &phone,
        f.work_id(),
        tilo_workspace_records::models::PROVIDER,
        tilo_workspace_records::models::RESOURCE,
        "ask",
        request.clone(),
    )
    .await
    .expect("the phone asks the workspace's model");
    assert_eq!(
        answered["Ok"]["message"]["content"][0]["text"], "the plan is ready",
        "the laptop's model answered: {answered}"
    );
    let asked = scripted.asked();
    assert_eq!(asked.len(), 1, "the laptop asked its own model once");
    assert_eq!(asked[0].endpoint, "http://127.0.0.1:11434/v1");

    // The laptop goes: the host reaches it no more, so the workspace's own listing says the model
    // it served reads offline — the line a page shows under the provider — and it asks no other
    // model. The refusal in words that names the device is the person services' own
    // (`model_answers::tests`), where the host's reachability is the thing held.
    f.laptop_session.close();
    let work = f.work_id();
    let offline = wait_for("the laptop's model to read offline", || {
        let phone = &phone;
        async move {
            let reading = flow::ask(
                phone,
                work,
                tilo_workspace_records::models::PROVIDER,
                tilo_workspace_records::models::RESOURCE,
                "list",
                json!({}),
            )
            .await
            .ok()?;
            let online = reading
                .get("providers")?
                .as_array()?
                .iter()
                .find(|provider| provider.get("id").and_then(|id| id.as_str()) == Some("ollama"))?
                .get("servedBy")?
                .get("online")?
                .as_bool()?;
            (!online).then_some(reading)
        }
    })
    .await;
    let online = offline["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|provider| provider["id"] == "ollama")
        .and_then(|provider| provider["servedBy"]["online"].as_bool());
    assert_eq!(
        online,
        Some(false),
        "the served-by line reads offline: {offline}"
    );
    assert_eq!(
        scripted.asked().len(),
        1,
        "no other model answered after the laptop went"
    );
}
