//! What only the person's root signs, asked by a program on a computer with no screen: the call
//! waits in an at-root asked record for a second device of theirs that keeps the root, the person
//! answers it there, and it runs under that root. A call another device carried to the one that
//! keeps the root is never signed there on the carrier's word.
//!
//! The two devices are the person's desk, on its own endpoint, which keeps none of their root and
//! has no shell, and their laptop, which keeps the root and is where the person answers. A program
//! of the account on the desk asks each operation through the desk's one dispatch
//! (`device_action`), as it does on a screenless computer; the laptop takes the record up and runs
//! it under the root it keeps.
//!
//! Both devices run over one workspace service: the desk enters the person's workspace on the
//! laptop's copies, so what these tests read crosses no link, and the laptop answers the record
//! in its own store. Two separate workspace services, the hosts that carry a press between them
//! over the device link, and the root that answers it there are covered by the three-device test
//! in `two_devices_tests`.

#![allow(
    clippy::future_not_send,
    clippy::too_many_lines,
    reason = "the devices' futures run on the test's own thread and are never spawned, and one \
              test is one transcript between two devices, read in the order it happened"
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use tilo_actions::InvocationId;
use tilo_actions::remote::asked::{Asked, AskedBy, AskedKeeping, AskedRecords as _, Resolve};
use tilo_actions::remote::{Caller, InvokeArgument, InvokeRequest, RemoteActionTarget};
use tilo_device_identity::login::{ANSWER_SIGN_IN, CERTIFY_KEY, ISSUE, PROVIDER, RESOURCE};
use tilo_invocations::Invocations;
use tilo_peer_state::actions::{ActionService, NoActions};
use tilo_remote_actions::asked::AskedStore;
use tilo_user_identity::{DeviceCapabilities, DeviceCert, sign_device_cert, verify_device_cert};
use tilo_workspace_service::workspaces::person_workspace::{self, devices};

use super::asked::DeviceAsked;
use super::first_workspace::{self, FirstWorkspace};
use super::ticket::{OnThisDevice, Tickets};
use super::ticket_tests::{endpoint, no_root, root_in, serve};
use super::workspaces::ServiceWorkspaces;

/// How long a step the devices take between them is given.
const WITHIN: Duration = Duration::from_secs(30);

/// One device's dispatch of the person's device actions, keeping what waits in their workspace
/// and holding back what the actions it knows of take secret, as a device's daemon does.
fn dispatch(
    copies: &tilo_workspace_service::workspaces::Workspaces,
    key: [u8; 32],
) -> (Arc<AskedStore>, Arc<Invocations>, Arc<DeviceAsked>) {
    let keeping: Arc<dyn AskedKeeping> = copies.asked_keeping();
    let store = AskedStore::opened(None, Some(keeping), Vec::new()).unwrap();
    store.asks_on(&key);
    store.keep_no_secrets(copies.secret_parameters());
    let invocations: Arc<Invocations> = Arc::default();
    let asked = DeviceAsked::new(
        Arc::clone(&store),
        Arc::clone(&invocations),
        Box::new(|_| Err("nothing waits here to be sent again".to_owned())),
    );
    (store, invocations, asked)
}

/// The person's desk and laptop: the desk keeps no root of theirs and has no shell, the laptop
/// keeps it and is where they answer. Both dispatch the person's device actions over their own
/// workspace, and each follows the at-root records the other's write.
struct Screenless {
    /// The home the test runs in, and the account's device key, kept taken while it lives.
    _home: tilo_test_env::TestHome,
    /// The workspace service's state, kept while the devices run.
    _state: tempfile::TempDir,
    _taken: tilo_device_identity::persist::DeviceKeyLock,
    person: [u8; 32],
    laptop_cert: DeviceCert,
    laptop: Tickets,
    laptop_asks: Arc<AskedStore>,
    laptop_invocations: Arc<Invocations>,
    laptop_asked: Arc<DeviceAsked>,
    desk_cert: DeviceCert,
    desk_tickets: Tickets,
    desk_invocations: Arc<Invocations>,
    desk_asked: Arc<DeviceAsked>,
    _router: iroh::protocol::Router,
}

/// The desk's certificate, the person's root signing it: a computer of theirs that keeps none of
/// their root.
fn desk_cert(
    root: &tilo_identity::store::SigningIdentity,
    person: [u8; 32],
) -> (SigningKey, DeviceCert) {
    let key = SigningKey::generate(&mut getrandom::rand_core::UnwrapErr(getrandom::SysRng));
    let mut cert = DeviceCert {
        user_public_key: person,
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "The desk".into(),
        capabilities: DeviceCapabilities::member(),
        issued_at_ns: tilo_clock::unix_now_ns().saturating_sub(60 * 1_000_000_000),
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, root).unwrap();
    (key, cert)
}

impl Screenless {
    async fn start() -> Self {
        let mut home = tilo_test_env::TestHome::new().unwrap();
        home.env()
            .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1");
        let account = rustix::process::geteuid().as_raw();
        let (laptop_service, state, laptop_key, laptop_cert, taken) =
            ServiceWorkspaces::test_of_account_person(account).await;
        let account_dir = super::services::account_identity_dir(account).unwrap();
        let person = laptop_cert.user_public_key;
        let copies = laptop_service.copies();
        person_workspace::found_named_by_the_fixture(copies)
            .await
            .expect("the person's own workspace is founded here");
        laptop_service
            .found(
                first_workspace::own_workspace(&person),
                first_workspace::FOUNDED_NAME,
            )
            .await
            .expect("the person's workspace is founded");
        let root = root_in(account_dir.clone())().unwrap().unwrap();

        // The desk: a computer of theirs, certified by their root, on its own endpoint, keeping
        // none of their root and no shell.
        let (desk_key, desk) = desk_cert(&root, person);
        devices::keep(copies, &laptop_cert)
            .await
            .expect("the laptop is in the person's devices");
        laptop_service
            .service()
            .workspaces()
            .say_endpoint()
            .await
            .expect("the laptop says where its endpoint answers");
        devices::keep(copies, &desk)
            .await
            .expect("the desk is in the person's devices");
        copies
            .enter(
                &tilo_server_protocol::servers::person_workspace_id(&person),
                (&desk, &desk_key),
            )
            .await
            .expect("the desk enters the person's workspace");
        let desk_device = desk.device_public_key;

        // The laptop's daemon: the person's device actions under their root, run here, and the
        // calls that wait for that root taken up here. It holds the account's device key and
        // certificate, so it can answer a sign-in as the device it is.
        let laptop = Tickets::new(
            (laptop_key, laptop_cert.clone()),
            laptop_service.endpoint(),
            None,
            root_in(account_dir),
            Some(FirstWorkspace::founded(
                Arc::clone(&laptop_service),
                first_workspace::own_workspace(&person),
            )),
            Some(Arc::clone(&laptop_service)),
            tilo_device_identity::login::Place::at(
                home.root().join("laptop"),
                tilo_api::calls::device_keys(),
            ),
            copies.action_service(),
        );
        copies.provide(PROVIDER, Arc::new(OnThisDevice(laptop.clone())));
        let (laptop_asks, laptop_invocations, laptop_asked) =
            dispatch(copies, laptop_cert.device_public_key);
        laptop_asked.serve_at_root(&laptop_service, laptop.clone());

        // The desk's daemon, which keeps no root of the person's and answers only its own
        // actions; what it asks beyond them waits in the record.
        let desk_endpoint = endpoint(&desk_key).await;
        let desk_tickets = Tickets::new(
            (desk_key.clone(), desk.clone()),
            desk_endpoint,
            None,
            no_root(),
            Some(FirstWorkspace::founded(
                Arc::clone(&laptop_service),
                first_workspace::own_workspace(&person),
            )),
            Some(Arc::clone(&laptop_service)),
            tilo_device_identity::login::Place::at(
                home.root().join("desk"),
                tilo_device_identity::IdentityPaths::under(home.root().join("desk-keys")),
            ),
            ActionService::new(desk_key, Arc::new(NoActions)),
        );
        desk_tickets.reach_at(
            laptop_cert.device_public_key,
            laptop_service.endpoint().addr(),
        );
        let (_, desk_invocations, desk_asked) = dispatch(copies, desk_device);
        for asked in [&laptop_asked, &desk_asked] {
            let follows = Arc::downgrade(asked);
            copies.follow_asked_at_root(move |asks| {
                if let Some(asked) = follows.upgrade() {
                    asked.kept_changed(asks);
                }
            });
        }
        let router = serve(&laptop_service, copies.action_service());
        assert!(copies.serves_at_root(), "the laptop keeps the root");

        Self {
            _home: home,
            _state: state,
            _taken: taken,
            person,
            laptop_cert,
            laptop,
            laptop_asks,
            laptop_invocations,
            laptop_asked,
            desk_cert: desk,
            desk_tickets,
            desk_invocations,
            desk_asked,
            _router: router,
        }
    }

    /// The program on the desk that asks the person's root: a process of their account that
    /// dialled this computer's daemon socket itself, on a computer with no seat of theirs.
    fn program(&self) -> Caller {
        Caller::authenticated(self.person, self.desk_cert.device_public_key).from_program("probe")
    }

    /// The person on the laptop, where they answer.
    fn person_on_the_laptop(&self) -> Caller {
        Caller::authenticated(self.person, self.laptop_cert.device_public_key)
    }

    /// Ask `action` with `args` as the program on the desk, through the desk's one dispatch: what
    /// waits for the person's root waits in its at-root record, and the desk follows it there.
    async fn ask(&self, action: &str, args: Value) -> InvocationId {
        let Value::Object(arguments) = args else {
            panic!("the arguments are an object")
        };
        let caller = self.program();
        let request = InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation: InvocationId::new(),
            target: RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(RESOURCE, action),
            },
            argument: InvokeArgument::Json(arguments),
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let invocation = request.invocation;
        let receipt = super::services::device_action(
            (&self.desk_invocations, Some(&self.desk_asked)),
            &self.desk_tickets,
            (&caller, false),
            &caller,
            request,
            &tilo_server_protocol::servers::person_workspace_id(&self.person),
        )
        .await
        .expect("the device answers the call")
        .expect("the call is admitted");
        assert!(
            !matches!(
                receipt.status,
                tilo_actions::remote::ReceiptStatus::Completed { .. }
            ),
            "a program is not answered the person's root at once: {:?}",
            receipt.status
        );
        invocation
    }

    /// The person answers on the laptop the ask the desk wrote, as they do from the invocation
    /// they read there.
    async fn answer_on_the_laptop(&self) -> Asked {
        let asked = self.asked_on_the_laptop().await;
        self.laptop_asks
            .resolve(
                &asked.record,
                &self.person_on_the_laptop(),
                &Resolve::default(),
            )
            .await
            .expect("the answer is decided at once")
            .expect("the person's yes is taken on the laptop");
        asked
    }

    /// The ask the desk's record carries, once the laptop took it up.
    async fn asked_on_the_laptop(&self) -> Asked {
        let started = Instant::now();
        loop {
            if let Some(asked) = self.laptop_asks.asked_of(&self.person).into_iter().next() {
                return asked;
            }
            assert!(
                started.elapsed() < WITHIN,
                "the person is never asked on the laptop"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// How the desk reads the call ended.
    async fn ended(&self, invocation: InvocationId) -> tilo_actions::InvocationUpdate {
        let caller = self.program();
        let started = Instant::now();
        loop {
            if let Some(state) = self.desk_invocations.observe(&caller, &invocation)
                && state.update.is_terminal()
            {
                return state.update;
            }
            assert!(
                started.elapsed() < WITHIN,
                "the desk never reads how its call ended"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// The output of a call that succeeded, or the failure it ended with.
fn succeeded(ended: tilo_actions::InvocationUpdate) -> Value {
    match ended {
        tilo_actions::InvocationUpdate::Succeeded { output, .. } => {
            output.value.unwrap_or(Value::Null)
        }
        other => panic!("the call did not succeed: {other:?}"),
    }
}

/// A program on a computer with no seat asks the person's root to certify a key: the laptop
/// takes the ask up, the person answers there, and their root signs the certificate.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_programs_certify_key_runs_under_the_root_a_second_device_keeps() {
    let screenless = Box::pin(Screenless::start()).await;
    let key = SigningKey::generate(&mut getrandom::rand_core::UnwrapErr(getrandom::SysRng));
    let invocation = screenless
        .ask(
            CERTIFY_KEY,
            json!({ "key": hex::encode(key.verifying_key().to_bytes()) }),
        )
        .await;
    let asked = screenless.answer_on_the_laptop().await;
    assert_eq!(
        asked.facts.name,
        crate::i18n::t("device-certifyKey"),
        "the card names the operation the program asked"
    );
    assert!(
        matches!(asked.facts.by, AskedBy::Program { .. }),
        "the card says a program asks"
    );
    let answer = succeeded(screenless.ended(invocation).await);
    let cert = answer["cert"]
        .as_str()
        .expect("the certificate is answered");
    let cert: DeviceCert =
        tilo_user_identity::canonical::from_canonical_bytes(&hex::decode(cert).unwrap()).unwrap();
    verify_device_cert(&cert).expect("the person's root signed the certificate");
    assert_eq!(cert.user_public_key, screenless.person);
    assert_eq!(cert.device_public_key, key.verifying_key().to_bytes());
}

/// A program on a computer with no seat asks for a server ticket: the laptop takes the ask up,
/// the person answers there, and the ticket is issued by the device that keeps the root.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_programs_issue_runs_under_the_root_a_second_device_keeps() {
    let screenless = Box::pin(Screenless::start()).await;
    let invocation = screenless.ask(ISSUE, json!({})).await;
    let asked = screenless.answer_on_the_laptop().await;
    assert_eq!(
        asked.facts.verb,
        crate::i18n::t("devices-add-always-verb"),
        "the card says the program asks to add a computer"
    );
    let answer = succeeded(screenless.ended(invocation).await);
    let ticket = answer["ticket"].as_str().expect("a ticket is issued");
    let ticket = tilo_device_identity::login::Ticket::parse(ticket).expect("the ticket reads");
    assert_eq!(
        ticket.issuer.endpoint,
        screenless.laptop_cert.device_public_key
    );
}

/// A program on a computer with no seat asks the person's root to answer a site's sign-in: the
/// laptop takes the ask up, the person answers there, and the proof is signed with the root and
/// the laptop's own device key.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_programs_answer_sign_in_runs_under_the_root_a_second_device_keeps() {
    let screenless = Box::pin(Screenless::start()).await;
    let challenge = [0x2a; 32];
    let invocation = screenless
        .ask(
            ANSWER_SIGN_IN,
            json!({
                "challenge": hex::encode(challenge),
                "audience": "https://tilo.test/",
                "client": "browser",
            }),
        )
        .await;
    screenless.answer_on_the_laptop().await;
    let answer = succeeded(screenless.ended(invocation).await);
    assert!(
        answer["proof"]
            .as_str()
            .is_some_and(|proof| !proof.is_empty()),
        "the root answers the sign-in with a proof: {answer}"
    );
}

/// A call another device carried to a computer that keeps the person's root is never signed
/// there: it waits in that computer's record as a program's ask does, so the root does not act
/// on the carried caller's word. The call is taken where the device's one dispatch takes a
/// carried one, past the device's own actions, which today answer the person's root-signed calls
/// with `UnknownAction`; the dispatch itself is what holds if that changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_another_device_carried_is_not_signed_with_the_root_here() {
    let screenless = Box::pin(Screenless::start()).await;
    let key = SigningKey::generate(&mut getrandom::rand_core::UnwrapErr(getrandom::SysRng));
    let caller = Caller::authenticated(screenless.person, screenless.laptop_cert.device_public_key)
        .from_another_device();
    let request = InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(RESOURCE, CERTIFY_KEY),
        },
        argument: InvokeArgument::Json(serde_json::Map::from_iter([(
            "key".to_owned(),
            json!(hex::encode(key.verifying_key().to_bytes())),
        )])),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let receipt = super::services::device_action(
        (
            &screenless.laptop_invocations,
            Some(&screenless.laptop_asked),
        ),
        &screenless.laptop,
        (&caller, false),
        &caller,
        request,
        &tilo_server_protocol::servers::person_workspace_id(&screenless.person),
    )
    .await
    .expect("the device answers the call")
    .expect("the call is admitted");
    assert!(
        !matches!(
            receipt.status,
            tilo_actions::remote::ReceiptStatus::Completed { .. }
        ),
        "a carried caller is not answered the person's root: {:?}",
        receipt.status
    );
}
