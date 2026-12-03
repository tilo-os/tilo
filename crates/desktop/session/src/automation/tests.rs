//! A trigger of this device fires the shortcuts that name it, once per switch, and never on the
//! first look, which only learns what is so.

use std::sync::Arc;

use super::*;
use serde_json::json;
use tilo_actions::remote::InvokeArgument;
use tilo_automation::Shortcut;

fn armed_with(trigger: &TriggerSpec) -> Armed {
    armed_with_inputs(
        trigger,
        &json!([{"name": "app_id", "ty": "text", "description": "The app"}]),
    )
}

fn armed_with_inputs(trigger: &TriggerSpec, inputs: &serde_json::Value) -> Armed {
    let shortcut: Shortcut = serde_json::from_value(json!({
        "id": "tidy",
        "name": "Tidy",
        "inputs": inputs,
        "steps": [],
        "triggers": [trigger],
    }))
    .expect("shortcut JSON");
    let workspace = tilo_desktop_model::WorkspaceId::new();
    Armed {
        workspace: workspace.to_string(),
        shortcut,
        saver: "person".into(),
        agent: None,
        starter: [1; 32],
        described: tilo_desktop_model::Workspace::new(workspace, "Home".to_owned()),
    }
}

#[test]
fn a_chord_fires_the_shortcuts_that_name_it() {
    let armed = [armed_with(&TriggerSpec::Keyboard {
        chord: "Super+Shift+N".into(),
    })];
    let pressed = KeyChord::parse("Super+Shift+N").expect("a chord");
    let other = KeyChord::parse("Super+Shift+M").expect("a chord");
    let fired = chord_pressed(&armed, &pressed);
    assert_eq!(fired.len(), 1, "{fired:?}");
    assert_eq!(fired[0].saver, "person", "it starts for its saver");
    assert!(chord_pressed(&armed, &other).is_empty());
}

/// The device's dispatch as a pressed chord reaches it: every call it is sent, and who sent it.
#[derive(Default)]
struct Dispatch(std::sync::Mutex<Vec<(tilo_actions::remote::Caller, InvokeRequest)>>);

impl ActionProvider for Dispatch {
    fn query(
        &self,
        _: &tilo_actions::remote::Caller,
        _: tilo_actions::remote::CatalogueQuery,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::CataloguePage, tilo_actions::remote::ActionCallError>,
    > {
        tilo_actions::remote::Pending::ready(Err(
            tilo_actions::remote::ActionCallError::UnknownAction,
        ))
    }

    fn invoke(
        &self,
        caller: &tilo_actions::remote::Caller,
        request: InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>,
    > {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((caller.clone(), request));
        tilo_actions::remote::Pending::ready(Err(
            tilo_actions::remote::ActionCallError::NotPermitted,
        ))
    }

    fn observe(
        &self,
        _: &tilo_actions::remote::Caller,
        _: &InvocationId,
    ) -> Option<tilo_actions::remote::InvocationState> {
        None
    }

    fn cancel(
        &self,
        _: &tilo_actions::remote::Caller,
        _: &InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), tilo_actions::remote::ActionCallError>> {
        tilo_actions::remote::Pending::ready(Ok(()))
    }
}

/// A pressed chord runs its shortcut through the device's dispatch, as the person who saved it
/// in its workspace, under the firing's id: the call the dispatch keeps as the shortcut's asked
/// record when a step needs their yes. It says the key started it, so its history does too.
#[test]
fn a_pressed_chord_runs_its_shortcut_through_the_dispatch_as_its_saver() {
    let pressed = TriggerSpec::Keyboard {
        chord: "Super+Shift+N".into(),
    };
    let armed = [armed_with(&pressed)];
    let fired = chord_pressed(&armed, &KeyChord::parse("Super+Shift+N").expect("a chord"));
    let dispatch = Dispatch::default();
    run_fired(&dispatch, &fired[0]);
    let calls = dispatch
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(calls.len(), 1, "one press, one call");
    let (caller, call) = &calls[0];
    assert_eq!(
        tilo_app_host::automation::run_target(&call.target.address),
        Some("tidy"),
        "the shortcut's run"
    );
    assert_eq!(
        call.invocation.0, fired[0].invocation.0,
        "under the firing's id"
    );
    assert_eq!(caller.workspace(), Some(armed[0].workspace.as_str()));
    assert_eq!(caller.acting().person_id(), Some("person"), "as its saver");
    let shortcut: Shortcut = serde_json::from_value(json!({
        "id": "tidy", "name": "Tidy", "steps": [], "triggers": [pressed],
    }))
    .expect("shortcut JSON");
    assert_eq!(
        tilo_app_host::automation::run_trigger(call.context.as_ref(), &shortcut),
        tilo_automation::InvocationTrigger::Fired(pressed),
        "the key that started it, chord and all"
    );
}

#[test]
fn an_app_opened_fires_once_and_never_on_the_first_look() {
    let armed = [armed_with(&TriggerSpec::AppOpened {
        app_id: "so.tilo.notes".into(),
    })];
    let notes: BTreeSet<String> = BTreeSet::from(["so.tilo.notes".to_owned()]);
    assert!(
        apps_opened(&armed, None, &notes).is_empty(),
        "an app running at the first look was not opened then"
    );
    let fired = apps_opened(&armed, Some(BTreeSet::new()), &notes);
    assert_eq!(fired.len(), 1, "{fired:?}");
    assert_eq!(fired[0].inputs.get("app_id"), Some(&json!("so.tilo.notes")));
    assert!(
        apps_opened(&armed, Some(notes.clone()), &notes).is_empty(),
        "still running"
    );
}

#[test]
fn a_focus_mode_fires_on_the_switch_it_names() {
    let armed = [armed_with(&TriggerSpec::FocusMode {
        mode: FOCUS_DO_NOT_DISTURB.into(),
        transition: FocusTransition::Enter,
    })];
    let off = FocusState::default();
    let on = FocusState {
        do_not_disturb: true,
        focus: false,
    };
    assert!(
        focus_switched(&armed, None, on).is_empty(),
        "the first look only learns"
    );
    assert_eq!(focus_switched(&armed, Some(off), on).len(), 1);
    assert!(
        focus_switched(&armed, Some(on), off).is_empty(),
        "leaving is not entering"
    );
    assert!(
        focus_switched(&armed, Some(on), on).is_empty(),
        "nothing switched"
    );
}

/// What the device's dispatch was sent, in order.
fn calls(dispatch: &Dispatch) -> Vec<(tilo_actions::remote::Caller, InvokeRequest)> {
    dispatch
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// What the session shows its automation besides its shell.
fn feeds(dispatch: Arc<Dispatch>) -> Feeds {
    Feeds {
        launches: Arc::new(crate::launches::Launches::default()),
        policy: Arc::new(std::sync::Mutex::new(
            settings_store::notification_policy::NotificationPolicy::default(),
        )),
        revocations: crate::engine::revocations_of(None),
        dispatch: Some(dispatch),
    }
}

/// An automation over `armed`, starting what fires through `dispatch`.
fn automation(armed: Vec<Armed>, dispatch: Arc<Dispatch>) -> Automation {
    let mut automation = Automation::new(
        tilo_session_core::desktop::state::DesktopHandle::new(
            tilo_desktop_model::Layout::default(),
            7,
        ),
        "person".to_owned(),
        feeds(dispatch),
    );
    automation.armed_now = armed;
    automation
}

/// An armed shortcut of `id` watching `network` and `connected`.
fn named(id: &str, network: Option<&str>, connected: Option<bool>) -> Armed {
    let mut armed = armed_with(&TriggerSpec::NetworkChanged {
        network: network.map(str::to_owned),
        connected,
    });
    armed.shortcut.id = id.to_owned();
    armed
}

/// A saved shortcut of `id` started by a chord and by the network changing.
fn shortcut(id: &str) -> Shortcut {
    serde_json::from_value(json!({
        "id": id,
        "name": id,
        "inputs": [{"name": "event", "ty": "object", "description": "The change"}],
        "steps": [],
        "triggers": [
            {"trigger": "keyboard", "chord": "Super+Shift+N"},
            {"trigger": "network_changed"},
        ],
    }))
    .expect("shortcut JSON")
}

/// The automation `arm()` makes of `shortcuts`, saved in `workspace` by the device `saver`.
fn armed_automation(
    workspace: tilo_desktop_model::WorkspaceId,
    shortcuts: &[Shortcut],
    saver: &str,
    dispatch: Arc<Dispatch>,
) -> Automation {
    let mut described = tilo_desktop_model::Workspace::new(workspace, "Home".to_owned());
    described.shortcuts = shortcuts
        .iter()
        .map(tilo_automation::SavedShortcut::encode)
        .collect();
    let mut tree = tilo_desktop_model::Layout::default();
    tree.workspaces.push(described);
    let mut automation = Automation::new(
        tilo_session_core::desktop::state::DesktopHandle::new(tree, 7),
        saver.to_owned(),
        feeds(dispatch),
    );
    automation.arm();
    automation
}

/// The connectivity service's reading of a device on `connectivity`, its traffic leaving on
/// `name` when it names one.
fn reading(connectivity: Connectivity, name: Option<&str>) -> Network {
    let link = tilo_connectivity_service::model::Link {
        kind: if name.is_some() {
            LinkKind::Wifi
        } else {
            LinkKind::Offline
        },
        name: name.map(str::to_owned),
        signal: 3,
    };
    Network {
        connectivity,
        link: Some(link),
        ..Network::default()
    }
}

/// A connectivity reading a test publishes and moves, as the real service reports one.
#[derive(Default)]
struct FakeNetwork {
    reading: std::sync::Mutex<Option<Network>>,
    moved: std::sync::Mutex<bool>,
}

struct FakeService(Arc<FakeNetwork>);

impl tilo_service::Service for FakeService {
    fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
        Vec::new()
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        _arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
        Err(tilo_actions::ApiError::Unknown(
            tilo_actions::ActionAddress::new(resource, action),
        ))
    }

    fn read(&self, resource: &str) -> Option<serde_json::Value> {
        if resource != tilo_connectivity_service::NETWORK {
            return None;
        }
        let reading = self.0.reading.lock().expect("the fake's reading").clone()?;
        serde_json::to_value(reading).ok()
    }

    fn poll(&mut self) -> bool {
        std::mem::take(&mut *self.0.moved.lock().expect("the fake's movement"))
    }
}

/// The session's services with the device's connection as their only reading: a switch is the
/// service landing a reading and moving, and the pass after that wake reads it.
struct Device {
    services: tilo_service::Services,
    fake: Arc<FakeNetwork>,
    dispatch: Arc<Dispatch>,
    automation: Automation,
}

impl Device {
    fn new(armed: Vec<Armed>) -> Self {
        let fake = Arc::new(FakeNetwork::default());
        let mut services = tilo_service::Services::default();
        services.add(Box::new(FakeService(Arc::clone(&fake))));
        let dispatch = Arc::new(Dispatch::default());
        Self {
            services,
            fake,
            dispatch: Arc::clone(&dispatch),
            automation: automation(armed, dispatch),
        }
    }

    fn switch(&mut self, connectivity: Connectivity, name: Option<&str>) {
        *self.fake.reading.lock().expect("the fake's reading") = Some(reading(connectivity, name));
        *self.fake.moved.lock().expect("the fake's movement") = true;
        self.services.poll();
        self.automation.follow_network(&self.services);
    }

    fn runs(&self) -> usize {
        calls(&self.dispatch).len()
    }
}

/// The `event` input of the `index`th run.
fn event(device: &Device, index: usize) -> serde_json::Value {
    let calls = calls(&device.dispatch);
    let InvokeArgument::Json(arguments) = &calls[index].1.argument else {
        panic!(
            "a triggered run's inputs, got {:?}",
            calls[index].1.argument
        );
    };
    arguments.get("event").cloned().expect("the event input")
}

/// What ran, by shortcut, in order.
fn ran(device: &Device) -> Vec<String> {
    calls(&device.dispatch)
        .iter()
        .filter_map(|(_, call)| {
            tilo_app_host::automation::run_target(&call.target.address).map(str::to_owned)
        })
        .collect()
}

/// A person's "when the network changes" shortcut runs off and back online, between networks, and
/// not for another reach of the same one, through the device's one dispatcher as its saver. A
/// connected reading that names nothing learns nothing, and the run keeps the dispatcher's id.
#[test]
fn a_network_switch_runs_offline_and_again_online_and_between_networks() {
    let trigger = TriggerSpec::NetworkChanged {
        network: None,
        connected: None,
    };
    let armed = vec![armed_with_inputs(
        &trigger,
        &json!([{"name": "event", "ty": "object", "description": "The change"}]),
    )];
    let mut device = Device::new(armed);

    // A check that has not answered yet falls back to the link, as the top bar draws it.
    device.switch(Connectivity::Unknown, Some("Home"));
    assert_eq!(device.runs(), 0, "the first reading only learns");

    device.switch(Connectivity::Offline, None);
    assert_eq!(device.runs(), 1, "one switch, one run");
    assert_eq!(event(&device, 0)["connected"], json!(false));
    assert_eq!(event(&device, 0)["left"], json!("Home"));

    // The id is derived from the event, so the same switch is the same run.
    let carried: tilo_automation::dispatch::NetworkEvent =
        serde_json::from_value(event(&device, 0)).expect("the event");
    let expected = tilo_automation::dispatch::invocation_id(
        &tilo_automation::dispatch::Firer {
            shortcut: "tidy",
            saver: "person",
        },
        0,
        tilo_automation::dispatch::Event::Network(&carried),
    );
    assert_eq!(calls(&device.dispatch)[0].1.invocation.0, expected.0);

    // A connected reading that names nothing is a read mid-transition: learn nothing.
    device.switch(Connectivity::Full, None);
    assert_eq!(device.runs(), 1, "a nameless connection is no arrival yet");
    device.switch(Connectivity::Full, Some("Home"));
    assert_eq!(device.runs(), 2, "the arrival that names it is the switch");

    device.switch(Connectivity::Limited, Some("Home"));
    assert_eq!(device.runs(), 2, "another reach is no switch");
    device.switch(Connectivity::Full, Some("Cafe"));
    assert_eq!(device.runs(), 3, "another network is a switch");
    assert_eq!(event(&device, 2)["left"], json!("Home"));
}

/// A named trigger matches the network come onto; `disconnected` matches the one left, also when
/// the device moves straight to another network.
#[test]
fn a_network_name_matches_the_one_come_onto() {
    let mut device = Device::new(vec![
        named("any", None, None),
        named("home", Some("Home"), Some(true)),
        named("cafe", Some("Cafe"), Some(true)),
        named("leaving", Some("Home"), Some(false)),
    ]);
    device.switch(Connectivity::Full, Some("Home"));
    device.switch(Connectivity::Full, Some("Cafe"));
    device.switch(Connectivity::Full, Some("Home"));
    device.switch(Connectivity::Offline, None);
    // An offline read that still names the link must not make the reconnect look like leaving it.
    device.switch(Connectivity::Offline, Some("Home"));
    device.switch(Connectivity::Full, Some("Home"));
    assert_eq!(
        ran(&device),
        [
            "any", "cafe", "leaving", "any", "home", "any", "leaving", "any", "home"
        ],
        "Home goes away on the direct switch, and Cafe is the one it came onto"
    );
}

/// Arming drops a paused shortcut for every trigger the session starts.
#[test]
fn arming_drops_a_paused_shortcut_for_every_trigger() {
    let (key, cert) = tilo_workspace_service::workspaces::fixtures::hosting_device();
    let workspace = tilo_desktop_model::WorkspaceId::new();
    let name = workspace.to_string();
    let mut paused = shortcut("paused");
    paused.paused = true;
    let mut live = shortcut("live");
    for saved in [&mut paused, &mut live] {
        tilo_peer_state::workspace::sign_saved_shortcut(&name, saved, &cert, &key)
            .expect("the shortcut is signed");
    }
    let dispatch = Arc::new(Dispatch::default());
    let automation = armed_automation(
        workspace,
        &[paused, live],
        &hex::encode(cert.user_public_key),
        Arc::clone(&dispatch),
    );
    assert_eq!(
        automation.armed_now.len(),
        1,
        "arming drops the paused shortcut"
    );
    automation.press(&KeyChord::parse("Super+Shift+N").expect("a chord"));
    assert_eq!(
        calls(&dispatch).len(),
        1,
        "the chord runs only the live one"
    );

    let mut device = Device::new(Vec::new());
    device.dispatch = Arc::clone(&dispatch);
    device.automation = automation;
    device.switch(Connectivity::Full, Some("Home"));
    device.switch(Connectivity::Offline, None);
    assert_eq!(
        calls(&dispatch).len(),
        2,
        "the switch runs only the live one"
    );
}
