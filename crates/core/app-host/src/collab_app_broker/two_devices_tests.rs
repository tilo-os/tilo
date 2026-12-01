//! Two of the person's devices, each its own broker: code on the laptop drives the desktop
//! through an app, as `actions.call(address:, arguments:, device:)` asks. The desktop decides each
//! call by the grant letting that app drive it, the laptop's caller is answered the desktop's
//! output or its refusal in words, and a caller going away stops the work on the desktop.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::collab_app_broker::AppBrokerState;
use crate::services::{OwnDeviceActions, OwnDeviceOutcome, ProcessServices};
use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree, WorkspaceTreeHandle};
use tilo_action_services::{device_offers, own_device};
use tilo_actions::remote::admitted::top_level;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Admitted, Caller, InvocationReceipt, InvokeArgument,
    InvokeRequest, Outcome, Pending, ReceiptStatus, RemoteActionMessage, RemoteActionTarget,
};
use tilo_actions::{
    ActionAddress, ActionContract, ActionDescriptor, ActionFailure, ExecutionLocus, ExecutionMode,
    OperationKind,
};
use tilo_workspace_service::workspaces::providers::{Providers, Reach};

/// The person whose devices these are, by the key their identity signs with.
fn person_key() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[41; 32])
}

/// The person's public key.
fn person() -> [u8; 32] {
    person_key().verifying_key().to_bytes()
}

/// The laptop's own key, which signs what it sends for its person.
fn laptop_key() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[7; 32])
}

/// The laptop's public key.
fn laptop() -> [u8; 32] {
    laptop_key().verifying_key().to_bytes()
}

/// The laptop's certificate, its person's signature on its key.
fn laptop_certificate() -> tilo_user_identity::DeviceCert {
    let now = tilo_clock::unix_now_ns();
    let mut cert = tilo_user_identity::DeviceCert {
        user_public_key: person(),
        device_public_key: laptop(),
        device_label: "Laptop".into(),
        capabilities: tilo_user_identity::DeviceCapabilities {
            can_own_workspaces: true,
            can_admit_devices: true,
            ..tilo_user_identity::DeviceCapabilities::nothing()
        },
        issued_at_ns: now.saturating_sub(1_000_000_000),
        expires_at_ns: Some(now.saturating_add(3_600_000_000_000)),
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, &person_key()).unwrap();
    cert
}
/// The desktop it drives.
const DESKTOP: [u8; 32] = [42; 32];
/// The app the code is.
const REMOTE: &str = tilo_app_id::apps::SETTINGS;
/// An action of the desktop that works until it is stopped.
const WAIT: &str = "wait";

/// The desktop's own resources: what only it has, and a step that waits until stopped, which
/// says when it was.
struct Desktop {
    stopped: Arc<AtomicBool>,
    /// How many times its sound was muted.
    muted: Arc<std::sync::atomic::AtomicUsize>,
}

/// The desktop's hardware action: muting its sound, a change of the device's own.
fn mute() -> ActionDescriptor {
    let mut mute = descriptor("mute", ExecutionMode::Immediate);
    mute.address = ActionAddress::new("sound", "mute");
    mute.kind = OperationKind::Effect;
    mute.contract.kind = tilo_actions::ActionKind::Undoable;
    mute.contract
        .tags
        .push(tilo_actions::contract::OWN_DEVICE_SCOPE.to_owned());
    mute
}

/// The desktop's other hardware action: suspending it, which reaches outside every document and
/// no Undo takes back.
fn suspend() -> ActionDescriptor {
    let mut suspend = descriptor("suspend", ExecutionMode::Immediate);
    suspend.address = ActionAddress::new("power", "suspend");
    suspend.kind = OperationKind::Effect;
    suspend.contract.kind = tilo_actions::ActionKind::Outside;
    suspend
        .contract
        .tags
        .push(tilo_actions::contract::OWN_DEVICE_SCOPE.to_owned());
    suspend
}

fn descriptor(action: &str, execution: ExecutionMode) -> ActionDescriptor {
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(device_offers::RESOURCE, action),
        resource_kind: device_offers::RESOURCE.into(),
        resource_label: "Device".into(),
        action_label: action.into(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: ExecutionLocus::default(),
        kind: OperationKind::View,
        contract: ActionContract {
            execution,
            ..ActionContract::view()
        },
        input: tilo_actions::InputSpec::None,
        params: Vec::new(),
        view: None,
    }
}

impl tilo_actions::remote::Admits for Desktop {
    const PROVIDER: &'static str = device_offers::PROVIDER;
    const APP: &'static str = device_offers::APP;

    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        top_level(vec![
            descriptor(device_offers::OFFERS, ExecutionMode::Immediate),
            descriptor(WAIT, ExecutionMode::Background { cancellable: true }),
            mute(),
            suspend(),
        ])
    }

    fn published(&self) -> Vec<tilo_actions::ResourceSpec> {
        served(self.rows())
    }

    fn start(
        &self,
        _caller: &Caller,
        request: &InvokeRequest,
        admitted: &Admitted,
    ) -> Result<Pending<Outcome>, String> {
        if request.target.address == mute().address {
            self.muted.fetch_add(1, Ordering::AcqRel);
            return Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())));
        }
        if request.target.address == suspend().address {
            SUSPENDED.fetch_add(1, Ordering::AcqRel);
            return Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())));
        }
        if request.target.address.action == device_offers::OFFERS {
            let offers = device_offers::Offers {
                programs: vec![device_offers::Program {
                    id: "org.gimp.GIMP".into(),
                    name: "GIMP".into(),
                    about: String::new(),
                }],
                actions: Vec::new(),
            };
            return Ok(Pending::ready(Ok(tilo_actions::ActionOutput {
                value: Some(serde_json::to_value(offers).unwrap()),
                resources: Vec::new(),
            })));
        }
        let (stop, stopped) = (Arc::clone(&admitted.stop), Arc::clone(&self.stopped));
        let (done, answer) = tilo_actions::remote::pending();
        drop(std::thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            stopped.store(true, Ordering::Release);
            done.complete(Err(Box::new(ActionFailure {
                code: "stopped".into(),
                message: "stopped on the desktop".into(),
                details: None,
                retryable: false,
            })));
        }));
        Ok(answer)
    }
}

/// What the device's dispatch publishes of a provider its session serves for the device: the
/// addresses its listing, `rows`, names.
fn served(rows: Vec<tilo_actions::api::PlacedAction>) -> Vec<tilo_actions::ResourceSpec> {
    let listing = tilo_actions::remote::CataloguePage {
        rows: rows
            .into_iter()
            .map(|placed| {
                tilo_actions::remote::CatalogueRow::for_placed_action(
                    device_offers::PROVIDER,
                    device_offers::APP,
                    placed,
                )
            })
            .collect(),
        ..tilo_actions::remote::CataloguePage::default()
    };
    listing.handed_on(device_offers::APP)
}

/// The desktop's offers as its session serves them to the device's dispatch.
struct Served(device_offers::DeviceOffers);

impl tilo_actions::remote::Admits for Served {
    const PROVIDER: &'static str = device_offers::PROVIDER;
    const APP: &'static str = device_offers::APP;

    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        self.0.rows()
    }

    fn published(&self) -> Vec<tilo_actions::ResourceSpec> {
        served(self.0.rows())
    }

    fn start(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        admitted: &Admitted,
    ) -> Result<Pending<Outcome>, String> {
        self.0.start(caller, request, admitted)
    }

    fn stop_call(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> bool {
        self.0.stop_call(caller, id)
    }
}

/// The person's workspace, letting Remote drive the desktop.
fn home() -> (WorkspaceTreeHandle, String) {
    let person = hex::encode(person());
    let mut workspace = Workspace::new(WorkspaceId::from_u128(61), "Home");
    workspace.policy.set_owner(person.clone());
    let id = workspace.id().to_string();
    workspace
        .policy
        .grant(tilo_action_policy::roles::drive_grant(
            &id,
            REMOTE,
            &DESKTOP,
            tilo_action_types::KindSet::ALL,
            tilo_action_policy::Grantee::person(person),
        ));
    let mut tree = WorkspaceTree::default();
    tree.workspaces.push(workspace);
    (tree.shared(), id)
}

/// How many times the desktop's sound was muted, by every desktop the test made.
static MUTED: std::sync::LazyLock<Arc<std::sync::atomic::AtomicUsize>> =
    std::sync::LazyLock::new(Arc::default);

/// How many times a desktop the test made was suspended.
static SUSPENDED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The desktop's broker: it runs on [`DESKTOP`] and serves its own resources.
struct Here;

impl crate::certificate_authority::CertificateAuthority for Here {
    fn authorize(&self, _: uuid::Uuid, _: &tilo_user_identity::DeviceCert) -> Result<(), String> {
        Ok(())
    }

    fn device(&self) -> Option<[u8; 32]> {
        Some(DESKTOP)
    }
}

/// The network between the two: what the laptop sends reaches the desktop's broker as the
/// person on the laptop through the app, and is followed to its end there.
struct Link {
    desktop: Arc<AppBrokerState>,
}

impl Link {
    fn there(caller: &Caller) -> Caller {
        let app = caller.acting().app().map(|app| app.as_str().to_owned());
        let there = Caller::authenticated(person(), laptop())
            .from_another_device()
            .in_workspace(caller.workspace().unwrap_or_default().to_owned());
        match app {
            Some(app) => there.through_app(app),
            None => there,
        }
    }
}

impl OwnDeviceActions for Link {
    fn invoke(
        &self,
        caller: &Caller,
        checked: &own_device::Checked,
        request: &InvokeRequest,
    ) -> Result<Pending<OwnDeviceOutcome>, ActionCallError> {
        let there = Self::there(caller);
        // Signed by the laptop for its person, as the device sends it.
        let workspace = caller.workspace().unwrap_or_default();
        let mut forwarded = checked.forwarded(workspace, request, caller.acting());
        let proof = tilo_server_protocol::invocation::sign_invocation_now(
            workspace,
            &forwarded,
            &laptop_certificate(),
            &laptop_key(),
            tilo_clock::unix_now_ns(),
        )
        .unwrap();
        forwarded.signed = Some(Box::new(proof));
        let receipt = self.desktop.action_invoke(&there, None, None, &forwarded);
        Ok(self
            .desktop
            .until_ended(there, forwarded.invocation, receipt)
            .map(|ended| {
                let failure = |code: &str, message: String| {
                    Box::new(ActionFailure {
                        code: code.into(),
                        message,
                        details: None,
                        retryable: true,
                    })
                };
                match ended.map(|receipt| receipt.status) {
                    Ok(ReceiptStatus::Completed { output }) => Ok(output),
                    Ok(ReceiptStatus::Failed { error }) => Err(Box::new(error)),
                    Ok(ReceiptStatus::Cancelled { message }) => {
                        Err(failure("cancelled", message.unwrap_or_default()))
                    }
                    Ok(ReceiptStatus::Rejected {
                        error: ActionCallError::Refused { reason },
                    })
                    | Err(ActionCallError::Refused { reason }) => {
                        Err(failure(own_device::REFUSED, reason))
                    }
                    Ok(other) => Err(failure("unsettled", format!("{other:?}"))),
                    Err(error) => Err(failure(own_device::REFUSED, error.to_string())),
                }
            }))
    }

    fn cancel(
        &self,
        caller: &Caller,
        _checked: &own_device::Checked,
        invocation: tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        self.desktop
            .action_cancel(&Self::there(caller), &invocation)
    }
}

/// The two devices: the desktop serving its own resources, and the laptop reaching it.
fn devices() -> (
    Arc<AppBrokerState>,
    WorkspaceTreeHandle,
    String,
    Arc<AtomicBool>,
    Arc<AppBrokerState>,
) {
    let stopped = Arc::new(AtomicBool::new(false));
    let (desktop, desktop_tree, workspace, laptop) = devices_serving(Arc::new(Desktop {
        stopped: Arc::clone(&stopped),
        muted: Arc::clone(&MUTED),
    }));
    (desktop, desktop_tree, workspace, stopped, laptop)
}

/// The two devices, the desktop's own resources served by `offers`.
fn devices_serving(
    offers: Arc<dyn ActionProvider + Send + Sync>,
) -> (
    Arc<AppBrokerState>,
    WorkspaceTreeHandle,
    String,
    Arc<AppBrokerState>,
) {
    let (desktop_tree, workspace) = home();
    let providers = Providers::default();
    providers.provide(
        device_offers::PROVIDER,
        device_offers::APP,
        Reach::Devices,
        offers,
    );
    let (desktop, _bridge) = AppBrokerState::test_state(
        Some(desktop_tree.authority()),
        ProcessServices {
            providers: Some(providers),
            ..Default::default()
        },
    );
    assert!(desktop.certificate_authority.set(Arc::new(Here)).is_ok());
    // What another device asks is kept by the invocation's owner, as each device keeps it.
    let kept: &'static tempfile::TempDir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
    *desktop.journal.lock().unwrap() = Ok(Some(
        tilo_invocation_journal::InvocationJournal::open(&kept.path().join("journal")).unwrap(),
    ));
    let (laptop_tree, _) = home();
    let (laptop, _bridge) = AppBrokerState::test_state(
        Some(laptop_tree.authority()),
        ProcessServices {
            own_device: Some(Arc::new(Link {
                desktop: Arc::clone(&desktop),
            })),
            ..Default::default()
        },
    );
    (desktop, desktop_tree, workspace, laptop)
}

/// What `actions.call(address: "so.tilo.device/device#<action>", arguments: {}, device:)` sends.
fn call(action: &str) -> InvokeRequest {
    call_at(device_offers::RESOURCE, action)
}

/// What `actions.call(address: "so.tilo.device/<resource>#<action>", arguments: {}, device:)`
/// sends.
fn call_at(resource: &str, action: &str) -> InvokeRequest {
    call_with(resource, action, &serde_json::json!({}))
}

/// What `actions.call(address: "so.tilo.device/<resource>#<action>", arguments:, device:)` sends.
fn call_with(resource: &str, action: &str, arguments: &serde_json::Value) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget {
            provider: tilo_actions::remote::ACTIONS_PROVIDER.into(),
            address: ActionAddress::new("tl:tilo.actions", "call"),
        },
        argument: InvokeArgument::Json(
            serde_json::json!({
                "address": format!("{}/{resource}#{action}", device_offers::APP),
                "arguments": arguments,
                "device": hex::encode(DESKTOP),
            })
            .as_object()
            .cloned()
            .unwrap(),
        ),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// Remote on the laptop, as its person there.
fn remote(laptop: &AppBrokerState, workspace: &str, asked: &InvokeRequest) -> Caller {
    let person = Caller::local_person(hex::encode(person())).in_workspace(workspace.to_owned());
    laptop
        .app_api(&person, REMOTE, &RemoteActionMessage::Invoke(asked.clone()))
        .expect("Remote's call is admitted as its person through it")
}

/// The person narrows the grant letting Remote drive the desktop to reads, in Settings › Access:
/// the desktop's copy of the workspace holds the narrower grant.
fn reads_only(tree: &WorkspaceTreeHandle, workspace: &str) {
    tree.write().desktop.workspaces[0]
        .policy
        .change_all_as_at(
            &hex::encode(person()),
            vec![tilo_action_policy::Change::Grant(
                tilo_action_policy::roles::drive_grant(
                    workspace,
                    REMOTE,
                    &DESKTOP,
                    tilo_action_types::KindSet::READ,
                    tilo_action_policy::Grantee::person(hex::encode(person())),
                ),
            )],
            tilo_clock::unix_now(),
        )
        .expect("the person narrows their grant to reads");
}

/// The laptop's call `asked`, refused by the desktop as soon as it arrives, in words naming the
/// grant the person would change.
fn refused_by_the_grant(laptop: &Arc<AppBrokerState>, workspace: &str, asked: &InvokeRequest) {
    let caller = remote(laptop, workspace, asked);
    match laptop
        .action_invoke(&caller, None, None, asked)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the call answers")
        .map(|receipt| receipt.status)
    {
        Ok(ReceiptStatus::Rejected {
            error: ActionCallError::Refused { reason },
        }) => assert_eq!(reason, own_device::missing_drive_grant("Settings", true)),
        other => panic!("the desktop refuses in words naming the grant: {other:?}"),
    }
}

fn answered(pending: Pending<Result<InvocationReceipt, ActionCallError>>) -> InvocationReceipt {
    pending
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the call answers")
        .expect("the call is admitted")
}

tilo_test_env::scenario! {
    fn code_on_one_device_drives_another_under_its_grant;

    phase the_desktop_answers_what_it_has_to_the_laptops_code;
    {
        let (_desktop, _tree, workspace, _stopped, laptop) = devices();
        let asked = call(device_offers::OFFERS);
        let caller = remote(&laptop, &workspace, &asked);
        let receipt = answered(laptop.action_invoke(&caller, None, None, &asked));
        let ReceiptStatus::Completed { output } = receipt.status else {
            panic!("the call answers what the desktop answered: {receipt:?}");
        };
        let record = output.value.expect("the invocation record");
        assert_eq!(record["status"], "ended", "{record}");
        assert_eq!(record["output"]["programs"][0]["name"], "GIMP", "{record}");
    }

    phase the_laptops_caller_going_away_stops_the_work_on_the_desktop;
    {
        let (_desktop, _tree, workspace, stopped, laptop) = devices();
        let asked = call(WAIT);
        let caller = remote(&laptop, &workspace, &asked);
        let Err(answer) = laptop
            .action_invoke(&caller, None, None, &asked)
            .wait_timeout(std::time::Duration::from_millis(50))
        else {
            panic!("the call waits while the desktop works");
        };
        assert!(!stopped.load(Ordering::Acquire), "the desktop works while it is waited for");
        drop(answer);
        tilo_test_env::wait_until("the desktop stops the work", || {
            stopped.load(Ordering::Acquire)
        });
    }

    phase once_the_grant_is_taken_back_the_desktop_refuses_in_words;
    {
        let (_desktop, tree, workspace, _stopped, laptop) = devices();
        // Taken back in Settings › Access: the desktop's copy of the workspace no longer holds it.
        tree.write().desktop.workspaces[0]
            .policy
            .change_all_as_at(
                &hex::encode(person()),
                vec![tilo_action_policy::Change::Revoke(
                    tilo_action_policy::roles::drive_grant_id(REMOTE, &DESKTOP),
                )],
                tilo_clock::unix_now(),
            )
            .expect("the person takes their grant back");
        let asked = call(device_offers::OFFERS);
        let caller = remote(&laptop, &workspace, &asked);
        match laptop
            .action_invoke(&caller, None, None, &asked)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the call answers")
            .map(|receipt| receipt.status)
        {
            Ok(ReceiptStatus::Rejected {
                error: ActionCallError::Refused { reason },
            }) => assert_eq!(reason, own_device::missing_drive_grant("Settings", true)),
            other => panic!("the desktop refuses in words naming the grant: {other:?}"),
        }
    }

    phase the_laptops_code_runs_a_hardware_action_the_grant_covers;
    // Muting the desktop's sound is a change: a grant of every kind lets Remote do it, one of
    // reads only does not, and nothing is muted then.
    {
        let (_desktop, tree, workspace, _stopped, laptop) = devices();
        let before = MUTED.load(Ordering::Acquire);
        let asked = call_at("sound", "mute");
        let caller = remote(&laptop, &workspace, &asked);
        let receipt = answered(laptop.action_invoke(&caller, None, None, &asked));
        let ReceiptStatus::Completed { output } = receipt.status else {
            panic!("the call answers what the desktop answered: {receipt:?}");
        };
        let record = output.value.expect("the invocation record");
        assert_eq!(record["status"], "ended", "{record}");
        assert_eq!(MUTED.load(Ordering::Acquire), before + 1, "the desktop muted its sound");

        reads_only(&tree, &workspace);
        refused_by_the_grant(&laptop, &workspace, &call_at("sound", "mute"));
        assert_eq!(MUTED.load(Ordering::Acquire), before + 1, "nothing more was muted");
    }

    phase a_grant_of_reads_refuses_an_outside_action_at_once_in_words;
    // Suspending the desktop reaches outside every document. On the desktop itself it is the
    // person's own device and needs no grant; driven from the laptop, the grant letting Remote
    // drive the desktop decides it as what it is, and one of reads refuses it as it arrives,
    // never leaving it waiting on an answer nobody gives.
    {
        let (_desktop, tree, workspace, _stopped, laptop) = devices();
        let before = SUSPENDED.load(Ordering::Acquire);
        reads_only(&tree, &workspace);
        refused_by_the_grant(&laptop, &workspace, &call_at("power", "suspend"));
        assert_eq!(SUSPENDED.load(Ordering::Acquire), before, "the desktop was not suspended");
    }
}

/// The desktop's session as the programs reach it: a program it opens waits for its window to
/// show, and the windows it opened are shared until one is closed.
#[derive(Default)]
struct DesktopSession {
    /// The programs being opened: each one's answer, and the flag its caller's cancel sets.
    opening: std::sync::Mutex<Vec<(tilo_actions::remote::Completer<Outcome>, Arc<AtomicBool>)>>,
    /// The windows it opened and shares, by id.
    shared: std::sync::Mutex<std::collections::BTreeSet<String>>,
}

impl DesktopSession {
    /// The desktop's offers, its programs opened and closed by this session.
    fn offers(self: &Arc<Self>) -> device_offers::DeviceOffers {
        let session = Arc::clone(self);
        device_offers::DeviceOffers {
            programs: Box::new(|| {
                vec![device_offers::Program {
                    id: "org.gimp.GIMP".into(),
                    name: "GIMP".into(),
                    about: String::new(),
                }]
            }),
            tilo_app: Box::new(|_| false),
            actions: Box::new(Vec::new),
            runs: Box::new(|_, _, _| Err("no hardware here".into())),
            runs_program: Box::new(move |_, call, _, admitted| match call {
                device_offers::ProgramCall::Open { .. } => {
                    let (done, answer) = tilo_actions::remote::pending();
                    session
                        .opening
                        .lock()
                        .unwrap()
                        .push((done, Arc::clone(&admitted.stop)));
                    Ok(answer)
                }
                device_offers::ProgramCall::Close { window } => session.close(&window),
            }),
            stops: Box::new(|_, _| false),
        }
    }

    /// The window of the program being opened shows as `window`: it is shared, and the open
    /// answers with it.
    fn shows(&self, window: &str) {
        let (done, _) = self
            .opening
            .lock()
            .unwrap()
            .pop()
            .expect("a program is opening");
        self.shared.lock().unwrap().insert(window.to_owned());
        done.complete(Ok(tilo_actions::ActionOutput {
            value: Some(
                serde_json::to_value(device_offers::Opened {
                    window: window.to_owned(),
                    node: format!("/w/so.tilo.window/{window}"),
                })
                .unwrap(),
            ),
            resources: Vec::new(),
        }));
    }

    /// Close `window`, the one path the desktop's own Close and the laptop's take.
    fn close(&self, window: &str) -> Result<Pending<Outcome>, String> {
        if !self.shared.lock().unwrap().remove(window) {
            return Err("That window wasn't opened from another device.".into());
        }
        Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())))
    }

    fn shares(&self, window: &str) -> bool {
        self.shared.lock().unwrap().contains(window)
    }
}

/// The record `actions.call` answers the laptop's code with, once the call ended.
fn record_of(
    laptop: &Arc<AppBrokerState>,
    workspace: &str,
    asked: &InvokeRequest,
) -> serde_json::Value {
    let caller = remote(laptop, workspace, asked);
    match answered(laptop.action_invoke(&caller, None, None, asked)).status {
        ReceiptStatus::Completed { output } => output.value.expect("the invocation record"),
        other => panic!("the call answers a record: {other:?}"),
    }
}

/// Whether the laptop's call `asked` was refused, in `words`.
fn refused_in(laptop: &Arc<AppBrokerState>, workspace: &str, asked: &InvokeRequest, words: &str) {
    let caller = remote(laptop, workspace, asked);
    let answer = laptop
        .action_invoke(&caller, None, None, asked)
        .wait_timeout(tilo_test_env::hang_bound())
        .ok()
        .flatten()
        .expect("the call answers");
    let said = format!("{answer:?}");
    assert!(
        said.contains(words),
        "refused in the words {words:?}: {said}"
    );
    let ended = matches!(
        &answer,
        Ok(InvocationReceipt { status: ReceiptStatus::Completed { output }, .. })
            if output.value.as_ref().is_some_and(|record| record["status"] == "ended")
    );
    assert!(!ended, "a refused call ends nothing: {said}");
}

tilo_test_env::scenario! {
    fn the_laptop_opens_a_program_of_the_desktop_and_closes_it;

    phase the_open_answers_with_the_window_once_it_shows_and_either_device_closes_it;
    {
        let session = Arc::new(DesktopSession::default());
        let (_desktop, _tree, workspace, laptop) = devices_serving(Arc::new(Served(session.offers())));
        let asked = call_with(
            device_offers::PROGRAMS,
            device_offers::OPEN,
            &serde_json::json!({ "program": "org.gimp.GIMP" }),
        );
        let caller = remote(&laptop, &workspace, &asked);
        let Err(answer) = laptop
            .action_invoke(&caller, None, None, &asked)
            .wait_timeout(std::time::Duration::from_millis(50))
        else {
            panic!("the open waits for the window to show");
        };
        tilo_test_env::wait_until("the desktop starts the program", || {
            !session.opening.lock().unwrap().is_empty()
        });
        session.shows("7");
        let receipt = answer
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the open answers")
            .expect("the open is admitted");
        let ReceiptStatus::Completed { output } = receipt.status else {
            panic!("the open answers what the desktop answered: {receipt:?}");
        };
        let record = output.value.expect("the invocation record");
        assert_eq!(record["status"], "ended", "{record}");
        assert_eq!(record["output"]["window"], "7", "{record}");
        assert_eq!(record["output"]["node"], "/w/so.tilo.window/7", "{record}");
        assert!(session.shares("7"), "the window is shared");

        // Closed from the laptop: the share ends.
        let record = record_of(
            &laptop,
            &workspace,
            &call_with(
                device_offers::PROGRAMS,
                device_offers::CLOSE,
                &serde_json::json!({ "window": "7" }),
            ),
        );
        assert_eq!(record["status"], "ended", "{record}");
        assert!(!session.shares("7"), "closing from the laptop ends the share");

        // Opened again, and closed on the desktop by its own Close: the same path.
        let asked = call_with(
            device_offers::PROGRAMS,
            device_offers::OPEN,
            &serde_json::json!({ "program": "org.gimp.GIMP" }),
        );
        let caller = remote(&laptop, &workspace, &asked);
        let answer = laptop.action_invoke(&caller, None, None, &asked);
        tilo_test_env::wait_until("the desktop starts the program again", || {
            !session.opening.lock().unwrap().is_empty()
        });
        session.shows("8");
        drop(answer.wait_timeout(tilo_test_env::hang_bound()));
        assert!(session.shares("8"));
        session.close("8").expect("the desktop's Close closes it");
        assert!(!session.shares("8"), "closing on the desktop ends the share");
        refused_in(
            &laptop,
            &workspace,
            &call_with(
                device_offers::PROGRAMS,
                device_offers::CLOSE,
                &serde_json::json!({ "window": "8" }),
            ),
            "That window wasn't opened from another device.",
        );
    }

    phase the_laptop_going_away_stops_the_open;
    {
        let session = Arc::new(DesktopSession::default());
        let (_desktop, _tree, workspace, laptop) = devices_serving(Arc::new(Served(session.offers())));
        let asked = call_with(
            device_offers::PROGRAMS,
            device_offers::OPEN,
            &serde_json::json!({ "program": "org.gimp.GIMP" }),
        );
        let caller = remote(&laptop, &workspace, &asked);
        let answer = laptop.action_invoke(&caller, None, None, &asked);
        tilo_test_env::wait_until("the desktop starts the program", || {
            !session.opening.lock().unwrap().is_empty()
        });
        drop(answer);
        tilo_test_env::wait_until("the desktop stops opening it", || {
            session
                .opening
                .lock()
                .unwrap()
                .iter()
                .all(|(_, stop)| stop.load(Ordering::Acquire))
        });
    }

    phase the_desktop_refuses_what_it_does_not_open_in_words;
    {
        let session = Arc::new(DesktopSession::default());
        let (_desktop, tree, workspace, laptop) = devices_serving(Arc::new(Served(session.offers())));
        let open = |program: &str| {
            call_with(
                device_offers::PROGRAMS,
                device_offers::OPEN,
                &serde_json::json!({ "program": program }),
            )
        };
        refused_in(&laptop, &workspace, &open("so.tilo.notes"), device_offers::TILO_APPS_SHOW_ANYWHERE);
        refused_in(&laptop, &workspace, &open("/usr/bin/gimp"), "is a path or a command line");
        refused_in(&laptop, &workspace, &open("gimp --batch"), "is a path or a command line");
        refused_in(&laptop, &workspace, &open("org.inkscape.Inkscape"), "isn't installed on this device");

        // A grant of reads alone opens nothing, and closes nothing: both are refused at once.
        reads_only(&tree, &workspace);
        refused_by_the_grant(&laptop, &workspace, &open("org.gimp.GIMP"));
        refused_by_the_grant(
            &laptop,
            &workspace,
            &call_with(
                device_offers::PROGRAMS,
                device_offers::CLOSE,
                &serde_json::json!({ "window": "7" }),
            ),
        );
        assert!(
            session.opening.lock().unwrap().is_empty(),
            "nothing was opened"
        );
    }
}
