//! Two of one person's devices on this machine: the second logged in with a ticket the first
//! issued, both holding one workspace, each with a content store of its own that the record
//! content a workspace's records name is kept on and handed between them through.

#![allow(
    clippy::expect_used,
    clippy::future_not_send,
    clippy::too_many_lines,
    reason = "test fixtures: a failed step is the assertion, the devices' futures run on the \
              test's own thread and are never spawned, and one test reads as one transcript"
)]

use std::sync::Arc;

use ed25519_dalek::SigningKey;
use iroh::protocol::Router;
use serde_json::json;
use tilo_actions::remote::asked::{AskedRecords as _, RESOLVE};
use tilo_actions::remote::{
    Caller, InvokeRequest, RemoteActionTarget, WORKSPACE_INVOCATIONS_PROVIDER,
};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_device_identity::login::{CERTIFY_KEY, ISSUE, LOG_IN, PROVIDER, Place, RESOURCE};
use tilo_invocations::Invocations;
use tilo_peer_state::actions::{ACTIONS_ALPN, ActionService, NoActions};
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::servers::person_workspace_id;
use tilo_user_identity::{DeviceCert, verify_device_cert};
use tilo_workspace_service::content::fixtures::Shelf;
use tilo_workspace_service::content::{ContentShelf, RouteContent};
use tilo_workspace_service::workspaces::person_workspace;
use tilo_workspace_service::workspaces::person_workspace::devices::{DEVICES, Devices};

use crate::device::asked::DeviceAsked;
use crate::device::ticket::{OnThisDevice, Tickets};
use crate::device::ticket_tests::{self, Issuing};
use crate::device::workspaces::ServiceWorkspaces;

/// Two of one person's devices on this machine, holding one workspace both are members of: the
/// second logged in with a ticket the first issued.
pub(in crate::device) struct TwoDevices {
    pub(in crate::device) person: [u8; 32],
    pub(in crate::device) first: Arc<ServiceWorkspaces>,
    pub(in crate::device) first_cert: DeviceCert,
    /// The first device's own actions, its root-only ones among them.
    pub(in crate::device) first_tickets: Tickets,
    pub(in crate::device) second: Arc<ServiceWorkspaces>,
    pub(in crate::device) second_cert: DeviceCert,
    /// Each device's content store, and the record content its workspaces route through it.
    pub(in crate::device) first_content: Content,
    pub(in crate::device) second_content: Content,
    /// The first device's action service, served by the daemon that issued the ticket.
    pub(in crate::device) first_router: iroh::protocol::Router,
    /// The second device's action service.
    pub(in crate::device) _second_router: iroh::protocol::Router,
    /// The key the second device's daemon holds, as it does until the device ends.
    pub(in crate::device) _second_daemon: tilo_device_identity::persist::DeviceKeyLock,
    pub(in crate::device) state: tempfile::TempDir,
}

/// One device's content store, in memory, and the record content its workspaces route: what a
/// record names is kept here, asked of the workspace's other devices when it is not, and handed
/// to them when they ask.
pub(in crate::device) struct Content {
    pub(in crate::device) shelf: Arc<Shelf>,
    pub(in crate::device) route: Arc<RouteContent>,
}

impl Content {
    fn of(workspaces: &Arc<ServiceWorkspaces>) -> Self {
        let shelf = Arc::new(Shelf::default());
        let route = crate::device::content::record_content_on(
            workspaces,
            Arc::clone(&shelf) as Arc<dyn ContentShelf>,
        );
        Self { shelf, route }
    }
}

pub(in crate::device) async fn two_devices() -> TwoDevices {
    let Issuing {
        workspace: _,
        issuer,
        state,
        issuer_cert: _,
        tickets,
        router,
    } = ticket_tests::issuing().await;
    let first_cert = issuer.device_cert();
    let first_content = Content::of(&issuer);
    let person = first_cert.user_public_key;
    let printed = ticket_tests::ask_device(&tickets, ISSUE, json!({}))
        .await
        .expect("the first device issues a ticket");
    let text = printed["ticket"].as_str().expect("a ticket").to_owned();

    // A second computer with no certificate of the person's logs in with it.
    let second_key = SigningKey::from_bytes(&[0x73; 32]);
    let (_, placeholder) = ticket_tests::enrol(
        &SigningKey::from_bytes(&[0x74; 32]),
        "the desk",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    let second_endpoint = ticket_tests::endpoint(&second_key).await;
    let place = Place::at(
        state.path().join("desk"),
        tilo_device_identity::IdentityPaths::under(state.path().join("desk-keys")),
    );
    let second_daemon = ticket_tests::the_daemons_key(place.keys(), &second_key);
    let desk = Tickets::new(
        (second_key.clone(), placeholder),
        second_endpoint.clone(),
        None,
        ticket_tests::no_root(),
        None,
        None,
        place,
        ActionService::new(second_key.clone(), Arc::new(NoActions)),
    );
    ticket_tests::ask_device(
        &desk,
        LOG_IN,
        json!({"ticket": text, "agent": "Codex", "label": "Desk"}),
    )
    .await
    .expect("the first device certifies the second");
    let login = desk
        .logged_in()
        .borrow()
        .clone()
        .expect("the second device starts again as the device it became");
    second_endpoint.close().await;

    // Its daemon starts again as that device, and holds the workspace the login entered.
    let second = ServiceWorkspaces::open_for_test(
        &state.path().join("desk-service"),
        &second_key,
        &login.cert,
        &tilo_api::daemon::enter::server_of(&login)
            .await
            .expect("the second device's server"),
    )
    .await
    .expect("the second device's service opens");
    let second_content = Content::of(&second);
    let entered = tilo_test_env::within(
        "the second device enters",
        tilo_api::daemon::enter::connect(&second_key, &login, Some(second.lent())),
    )
    .await
    .expect("the second device enters");
    tilo_test_env::within(
        "the second device holds the workspace",
        second.hold(&entered),
    )
    .await;
    let second_cert = second.device_cert();
    let second_router = iroh::protocol::Router::builder(second.endpoint())
        .accept(ACTIONS_ALPN, second.copies().action_service())
        .spawn();
    TwoDevices {
        person,
        first: issuer,
        first_cert,
        first_tickets: tickets,
        second,
        second_cert,
        first_content,
        second_content,
        first_router: router,
        _second_router: second_router,
        _second_daemon: second_daemon,
        state,
    }
}

/// Keep `cert` in the person's devices record `workspaces` holds.
pub(in crate::device) async fn keep(workspaces: &ServiceWorkspaces, cert: &DeviceCert) {
    let own = tilo_server_protocol::servers::person_workspace_id(&cert.user_public_key);
    person_workspace::apply_on(
        workspaces.copies(),
        &own,
        DEVICES,
        Devices::keeping(cert).expect("a device certificate encodes"),
    )
    .await
    .expect("the person's record takes a device");
}

/// The two devices: the first keeps the person's root, founded their own workspace and makes
/// their workspaces here, and its record lists the second, which holds the person's own workspace
/// as every other device of theirs does, as a member copy of the first's.
pub(in crate::device) async fn founding_and_desk() -> TwoDevices {
    let devices = two_devices().await;
    person_workspace::found_named_by_the_fixture(devices.first.copies())
        .await
        .expect("the person's own workspace");
    devices.first.offer_workspaces_here("Laptop");
    keep(&devices.first, &devices.second_cert).await;
    holds_person_workspace(&devices, &devices.second).await;
    devices
}

/// `device`, one of the person's that the founding device's record lists, holds the person's own
/// workspace as a member copy of the founding device's, as every other device of theirs does.
pub(in crate::device) async fn holds_person_workspace(
    devices: &TwoDevices,
    device: &ServiceWorkspaces,
) {
    let own = person_workspace_id(&devices.person);
    let hint = devices
        .first
        .copies()
        .hosts(&own)
        .await
        .expect("the founding device hosts the person's own workspace")
        .into_iter()
        .find(|hint| hint.host.device_public_key == devices.first_cert.device_public_key)
        .expect("it says where it serves it");
    tilo_test_env::within(
        "the device holds the person's own workspace",
        device
            .copies()
            .hold_as_member(WorkspaceId::parse(&own).unwrap(), &hint),
    )
    .await
    .expect("the device holds the person's own workspace");
}

/// A third device of the person's, logged in with a ticket the first device issued, holding the
/// person's own workspace over its link to the first as every other device of theirs does, and
/// answering its own actions.
struct Third {
    login: tilo_device_identity::login::Device,
    service: Arc<ServiceWorkspaces>,
    /// Its device actions, which hand what waits for the person's root on.
    tickets: Tickets,
    _daemon: tilo_device_identity::persist::DeviceKeyLock,
    _router: Router,
}

async fn third_device(devices: &TwoDevices, label: &str, seed: u8) -> Third {
    let printed = ticket_tests::ask_device(&devices.first_tickets, ISSUE, json!({}))
        .await
        .expect("the first device issues a ticket");
    let text = printed["ticket"].as_str().expect("a ticket").to_owned();
    let key = SigningKey::from_bytes(&[seed; 32]);
    let dir = devices.state.path().join(label);
    let (login, service, daemon) = ticket_tests::logged_in_computer(&text, &dir, &key).await;
    let entered = tilo_test_env::within(
        "the third device enters",
        tilo_api::daemon::enter::connect(&key, &login, Some(service.lent())),
    )
    .await
    .expect("the third device enters");
    tilo_test_env::within(
        "the third device holds the workspace",
        service.hold(&entered),
    )
    .await;
    holds_person_workspace(devices, &service).await;
    let router = Router::builder(service.endpoint())
        .accept(ACTIONS_ALPN, service.copies().action_service())
        .spawn();
    let tickets = Tickets::new(
        (key.clone(), login.cert.clone()),
        service.endpoint(),
        None,
        ticket_tests::no_root(),
        None,
        None,
        Place::at(
            dir.join("ask"),
            tilo_device_identity::IdentityPaths::under(dir.join("ask-keys")),
        ),
        ActionService::new(key.clone(), Arc::new(NoActions)),
    );
    Third {
        login,
        service,
        tickets,
        _daemon: daemon,
        _router: router,
    }
}

/// A press on a device that keeps none of the person's root, read from the listing of the calls
/// that wait, reaches the device that keeps the root over the link between them and runs there
/// under it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_press_on_a_device_that_keeps_no_root_reaches_the_one_that_keeps_it() {
    // The devices logged in with a ticket report Tilo OS, as a computer of the person's running
    // it does: only a device of theirs answers for them, never one their root took as foreign.
    let mut home = tilo_test_env::TestHome::new().expect("a home");
    home.env().set(
        tilo_identity::provisioning::TEST_PLATFORM_ENV,
        tilo_identity::provisioning::TILO_OS_PLATFORM,
    );
    let devices = founding_and_desk().await;
    let record = tilo_identity::store::resolve_active_identity(devices.state.path())
        .expect("the person's root is the active identity");
    let _root_kept_here = super::services::root_record_for_test(record);
    let person = devices.person;
    let own = person_workspace_id(&person);

    // The third device, holding the person's own workspace over its link to the first, where a
    // program asks.
    let writer = third_device(&devices, "writer", 0x75).await;
    // The device's own actions describe each of theirs, so what a key's ask takes secret is
    // read from its declaration, as the daemon reads it.
    writer
        .service
        .copies()
        .provide(PROVIDER, Arc::new(OnThisDevice(writer.tickets.clone())));
    let writer_invocations: Arc<Invocations> = Arc::default();
    let writer_asked = DeviceAsked::new(
        writer
            .service
            .copies()
            .asked_store()
            .expect("the third device keeps asked records"),
        Arc::clone(&writer_invocations),
        Box::new(|_| Err("nothing waits here to be sent again".to_owned())),
    );
    let follows = Arc::downgrade(&writer_asked);
    writer.service.copies().follow_asked_at_root(move |asks| {
        if let Some(asked) = follows.upgrade() {
            asked.kept_changed(asks);
        }
    });

    // The first device keeps the root and takes the calls kept for it up.
    let root_asked = DeviceAsked::new(
        devices
            .first
            .copies()
            .asked_store()
            .expect("the first device keeps asked records"),
        Arc::default(),
        Box::new(|_| Err("nothing waits here to be sent again".to_owned())),
    );
    root_asked.serve_at_root(&devices.first, devices.first_tickets.clone());
    let follows = Arc::downgrade(&root_asked);
    devices.first.copies().follow_asked_at_root(move |asks| {
        if let Some(asked) = follows.upgrade() {
            asked.kept_changed(asks);
        }
    });

    // The second device keeps none of it: its workspace reaches the person's other devices over
    // the links it holds, as the daemon's hosts do.
    let _hosts = super::hosts::Hosts::placed(&devices.second);

    // The program on the third device asks for a key to be certified, and waits.
    let key = SigningKey::from_bytes(&[0x29; 32]);
    let caller =
        Caller::authenticated(person, writer.login.cert.device_public_key).from_program("probe");
    let invocation = InvocationId::new();
    let request = InvokeRequest {
        invocation,
        ..InvokeRequest::plain(
            RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(RESOURCE, CERTIFY_KEY),
            },
            serde_json::Map::from_iter([(
                "key".to_owned(),
                json!(hex::encode(key.verifying_key().to_bytes())),
            )]),
        )
    };
    let receipt = super::services::device_action(
        (&writer_invocations, Some(&writer_asked)),
        &writer.tickets,
        (&caller, false),
        &caller,
        request,
        &own,
    )
    .await
    .expect("the device answers the call")
    .expect("the call is admitted");
    assert!(
        !matches!(
            receipt.status,
            tilo_actions::remote::ReceiptStatus::Completed { .. }
        ),
        "a program is not answered the root at once: {:?}",
        receipt.status
    );

    // The first device takes the call up, and the person reads it in the listing on the second,
    // which keeps none of the root; their yes there reaches the first over the link.
    let asked = tilo_test_env::within("the root's device takes the call up", async {
        loop {
            if let Some(asked) = root_asked
                .store()
                .asked_of(&person)
                .into_iter()
                .find(|asked| asked.record.record == invocation.0.to_string())
            {
                return asked;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    // The person presses in their shell on the second device, which keeps none of the root: a
    // press is the person's own act, never a key's.
    let presser = Caller::local_person(hex::encode(person)).in_workspace(own.clone());
    let resolve = InvokeRequest::plain(
        RemoteActionTarget {
            provider: WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(&asked.record.record, RESOLVE),
        },
        serde_json::Map::from_iter([("resolution".to_owned(), json!("approve"))]),
    );
    devices
        .second
        .copies()
        .resolve_asked(&presser, &resolve)
        .await
        .expect("the answer is decided at once")
        .expect("the person's yes is taken on the second device");

    // The third device reads how its call ended: the root signed the key.
    let ended = tilo_test_env::within("the third device reads how its call ended", async {
        loop {
            if let Some(state) = writer_invocations.observe(&caller, &invocation)
                && state.update.is_terminal()
            {
                return state.update;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    let InvocationUpdate::Succeeded { output, .. } = ended else {
        panic!("the root answered the program's call: {ended:?}");
    };
    let cert = output.value.unwrap_or_default()["cert"]
        .as_str()
        .expect("the certificate is answered")
        .to_owned();
    let cert: DeviceCert =
        tilo_user_identity::canonical::from_canonical_bytes(&hex::decode(cert).unwrap()).unwrap();
    verify_device_cert(&cert).expect("the person's root signed the certificate");
    assert_eq!(cert.device_public_key, key.verifying_key().to_bytes());
}

/// A creation belongs to the notebook, while the new record lives under
/// its own kind. The joining device must be able to send one back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_joined_device_can_reply_with_a_record_of_its_own() {
    use collab_types::store::wire::{Command, Reply};
    use collab_types::store::{Cell, Resource, Value};
    use tilo_workspace_service::workspaces::fixtures;

    const APP: &str = "org.example.notebook";
    const NOTE: &str = "tl.org.example.notebook.Note";
    let _home = tilo_test_env::TestHome::new().expect("a home");
    let devices = founding_and_desk().await;
    let workspace = person_workspace_id(&devices.person);
    let person = hex::encode(devices.person);
    let surface = collab_types::surface::canonical(&json!({
        "format": 2,
        "resources": [
            {"kind": "tl.org.example.notebook.Book", "label": "Notebook", "version": 1,
             "verbs": [{"id": "add", "kind": "undoable", "label": "Add",
                        "returns": {"type": {"resource": NOTE}}}]},
            {"kind": NOTE, "label": "Note", "version": 1,
             "fields": [{"path": "title", "type": "text", "stored": "value"}]}
        ]
    }));
    let laptop = devices.first.copies();
    let desk = devices.second.copies();
    for device in [laptop, desk] {
        device.declare_package_surface(APP, surface.as_bytes());
    }
    for (from, to, id) in [(laptop, desk, "question"), (desk, laptop, "reply")] {
        let title = Cell::One(Value::from(id.to_owned()));
        let put = Command::Put {
            kind: NOTE.to_owned(),
            id: id.to_owned(),
            resource: Resource {
                readers: collab_types::EVERY_MEMBER.to_owned(),
                parent: Some("book".to_owned()),
                order: None,
                fields: [("title".to_owned(), title.clone())].into(),
                read: None,
            },
            stamp: tilo_resource_store::Stamp {
                verb: "add".to_owned(),
                invoker: person.clone(),
                invocation: format!("add-{id}"),
                moment: tilo_clock::unix_now_ns(),
                ..tilo_resource_store::Stamp::default()
            },
        };
        fixtures::write_store(from, &workspace, APP, put)
            .await
            .expect("add a note");
        let get = Command::Get {
            kind: NOTE.to_owned(),
            id: id.to_owned(),
        };
        tilo_test_env::within(id, async {
            loop {
                if let Reply::Resource(Some(note)) = to
                    .read_store_as(&workspace, &person, &get)
                    .await
                    .expect("read a note")
                {
                    assert_eq!(note.fields.get("title"), Some(&title));
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        })
        .await;
    }
}
