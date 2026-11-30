//! What only one of the person's devices has, as that device answers it: the programs installed
//! on it that are no Tilo app (a native app is the workspace's, and opens on any of its devices),
//! and the actions it offers on its own hardware.
//!
//! The device answers [`OFFERS`] under [`PROVIDER`], as an action of the app [`APP`] on the
//! resource [`RESOURCE`]. Another of the person's devices reads it through the own-device path
//! ([`crate::own_device`]), as the app the person uses there: the device decides it by the grant
//! letting that app drive it, and refuses it in words without one. Each [`HardwareAction`] it lists
//! is called the same way, at its own address under [`APP`] (`so.tilo.device/sound#mute`), and
//! decided by that grant for the action's kind.
//!
//! A [`Program`] it lists is opened there the same way ([`OPEN`]): the device starts it in a
//! window of the caller's workspace and shares that window with the workspace, so the caller's
//! own device shows it; [`CLOSE`] closes it again. Both change the device, so only a grant of
//! every kind lets an app do them. Only a program the device lists opens: never a path, a command
//! line or a Tilo app, whose views show on any device of the workspace already.

use serde::{Deserialize, Serialize};
use tilo_actions::api::PlacedAction;
use tilo_actions::remote::admitted::top_level;
use tilo_actions::remote::{
    Admits, Admitted, Caller, InvokeArgument, InvokeRequest, Outcome, Pending,
};
use tilo_actions::{
    ActionAddress, ActionContract, ActionDescriptor, ActionParam, ExecutionLocus, InputSpec,
    InvocationId, OperationKind,
};

/// The app the offers are an action of: the device's own resources.
pub use tilo_actions::remote::DEVICE_APP as APP;
/// The provider a device answers its offers under.
pub use tilo_actions::remote::DEVICE_OFFERS_PROVIDER as PROVIDER;
/// The resource they are an action of: the device itself.
pub const RESOURCE: &str = "device";
/// Read what only this device has ([`Offers`]).
pub const OFFERS: &str = "offers";

/// What [`OFFERS`] answers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offers {
    /// The programs installed on the device that are no Tilo app, by name.
    pub programs: Vec<Program>,
    /// The actions the device offers on its own hardware, by label.
    pub actions: Vec<HardwareAction>,
}

/// One program installed on the device.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    /// Its desktop-file id, which names it on the device.
    #[serde(rename = "program_id")]
    pub id: String,
    /// What a person knows it by, in the device's language.
    pub name: String,
    /// What it is, when it says.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
}

/// One action the device offers on its own hardware.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareAction {
    /// The resource it is an action of, on the device.
    pub resource: String,
    /// Its id there.
    pub step: String,
    /// What a person calls it.
    pub label: String,
}

/// The programs installed on the device, as another of the person's devices opens one there:
/// [`OPEN`] and [`CLOSE`] are actions of this resource under [`APP`].
pub const PROGRAMS: &str = "programs";
/// Open one of the device's [`Program`]s by its id, in a window of the caller's workspace shared
/// with it: answers [`Opened`] once the window shows, or why it did not.
pub const OPEN: &str = "open";
/// Close a window [`OPEN`] showed, by the [`Opened::window`] it answered: the share ends with it.
pub const CLOSE: &str = "close";
/// Why a Tilo app is never opened on another device: its views show on the caller's own.
pub const TILO_APPS_SHOW_ANYWHERE: &str = "Open it on your device; Tilo apps show anywhere.";

/// What [`OPEN`] answers: the window the program showed, shared with the caller's workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opened {
    /// The window, by the decimal id of the tab the device shows it in: what [`CLOSE`] takes.
    pub window: String,
    /// The node the share of it grants on, which every device of the workspace shows it by.
    pub node: String,
}

/// What another device asks of the device's programs, as [`DeviceOffers`] checked it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProgramCall {
    /// Open the program `program` (one the device lists) in `workspace`, the caller's.
    Open { program: String, workspace: String },
    /// Close the window `window` an open showed.
    Close { window: String },
}

/// How the device runs a call it was handed, as its session runs it.
pub type Runs = Box<
    dyn Fn(&Caller, &InvokeRequest, &Admitted) -> Result<Pending<Outcome>, String> + Send + Sync,
>;

/// How the device carries out a [`ProgramCall`] another device made: its session opens the
/// program, or closes its window, and answers once that happened.
pub type RunsProgram = Box<
    dyn Fn(&Caller, ProgramCall, &InvokeRequest, &Admitted) -> Result<Pending<Outcome>, String>
        + Send
        + Sync,
>;

/// How the device stops a call its session still carries out: whether it was one.
pub type Stops = Box<dyn Fn(&Caller, &InvocationId) -> bool + Send + Sync>;

/// What only the device has, as it answers another of the person's devices under [`PROVIDER`]:
/// its offers ([`OFFERS`]), its hardware actions at their own addresses, and its programs to
/// open ([`OPEN`], [`CLOSE`]). The device's dispatch decided the call by the grant letting the
/// calling app drive the device, for the action's kind: this checks what was asked and hands it
/// to the device's session.
pub struct DeviceOffers {
    /// The programs installed on the device that are no Tilo app.
    pub programs: Box<dyn Fn() -> Vec<Program> + Send + Sync>,
    /// Whether an id names a Tilo app installed on the device.
    pub tilo_app: Box<dyn Fn(&str) -> bool + Send + Sync>,
    /// The actions the device's session offers now; the ones on its own hardware are listed.
    pub actions: Box<dyn Fn() -> Vec<PlacedAction> + Send + Sync>,
    /// How the session runs one of its hardware actions.
    pub runs: Runs,
    /// How the session opens a program, and closes the window it showed.
    pub runs_program: RunsProgram,
    /// Stop a call the session still carries out: whether it was one.
    pub stops: Stops,
}

impl DeviceOffers {
    /// The hardware actions it offers now, as the session describes them.
    fn hardware(&self) -> Vec<PlacedAction> {
        (self.actions)()
            .into_iter()
            .filter(|row| row.action.contract.is_own_device())
            .collect()
    }

    /// What it offers now.
    #[must_use]
    pub fn read(&self) -> Offers {
        Offers {
            programs: (self.programs)(),
            actions: hardware_actions(&(self.actions)()),
        }
    }

    /// What `request`, a call of [`PROGRAMS`] from `caller`, asks, or why it is refused.
    fn program_call(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<ProgramCall, String> {
        let named = |name: &str| text_named(&request.argument, name);
        match request.target.address.action.as_str() {
            OPEN => {
                let program = named("program");
                if let Some(why) = program_refusal(&program, &(self.programs)(), &*self.tilo_app) {
                    return Err(why);
                }
                let workspace = caller
                    .workspace()
                    .filter(|workspace| !workspace.is_empty())
                    .ok_or("Open it from a workspace: its window shows there.")?;
                Ok(ProgramCall::Open {
                    program,
                    workspace: workspace.to_owned(),
                })
            }
            CLOSE => {
                let window = named("window");
                if window.is_empty() || !window.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(format!("“{window}” names no window this device showed."));
                }
                Ok(ProgramCall::Close { window })
            }
            _ => Err("this device offers no such step".into()),
        }
    }
}

/// Why `program` names nothing this device opens for another of its person's devices, in words:
/// `None` for one of the programs it lists (`installed`). A Tilo app (`tilo_app`, or any
/// `so.tilo.` id) shows anywhere, and is opened on the caller's own device; a path or a command
/// line is never run, whatever it names.
#[must_use]
pub fn program_refusal(
    program: &str,
    installed: &[Program],
    tilo_app: &dyn Fn(&str) -> bool,
) -> Option<String> {
    if program.is_empty() {
        return Some("Name the program to open, as this device lists it.".into());
    }
    if program.contains('/') || program.chars().any(char::is_whitespace) {
        return Some(format!(
            "“{program}” is a path or a command line, not a program: name one this device lists."
        ));
    }
    if program.starts_with("so.tilo.") || tilo_app(program) {
        return Some(TILO_APPS_SHOW_ANYWHERE.into());
    }
    if !installed.iter().any(|listed| listed.id == program) {
        return Some(format!("“{program}” isn't installed on this device."));
    }
    None
}

/// The text argument `name` of `argument`, empty when it has none.
fn text_named(argument: &InvokeArgument, name: &str) -> String {
    let text = |arguments: &serde_json::Map<String, serde_json::Value>| {
        arguments
            .get(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    match argument {
        InvokeArgument::Json(arguments) => text(arguments),
        InvokeArgument::Text(slot) => slot
            .strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX)
            .and_then(|json| serde_json::from_str(json).ok())
            .map(|arguments: serde_json::Map<String, serde_json::Value>| text(&arguments))
            .unwrap_or_default(),
        InvokeArgument::None => String::new(),
    }
}

/// The actions among `rows` whose whole scope is the device's own hardware.
#[must_use]
pub fn hardware_actions(rows: &[PlacedAction]) -> Vec<HardwareAction> {
    rows.iter()
        .filter(|row| row.action.contract.is_own_device())
        .map(|row| HardwareAction {
            resource: row.action.address.resource.clone(),
            step: row.action.address.action.clone(),
            label: row.action.action_label.clone(),
        })
        .collect()
}

/// An action of the device's own, described for its listing.
fn described(
    resource: &str,
    action: &str,
    label: &str,
    contract: ActionContract,
    params: Vec<ActionParam>,
) -> ActionDescriptor {
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(resource, action),
        resource_kind: resource.into(),
        resource_label: if resource == PROGRAMS {
            "Programs"
        } else {
            "Device"
        }
        .into(),
        action_label: label.into(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: ExecutionLocus::default(),
        kind: if contract.kind == tilo_actions::ActionKind::Read {
            OperationKind::View
        } else {
            OperationKind::Effect
        },
        input: InputSpec::None,
        params,
        contract,
        view: None,
    }
}

/// What a program call changes: something outside any document, on the device itself, which no
/// Undo takes back (closing the window is a call of its own, and what the program did meanwhile
/// stays done), so only a grant of every kind lets an app do it.
fn program_contract(execution: tilo_actions::ExecutionMode) -> ActionContract {
    let mut contract = ActionContract {
        execution,
        kind: tilo_actions::ActionKind::Outside,
        ..ActionContract::view()
    };
    contract
        .tags
        .push(tilo_actions::contract::OWN_DEVICE_SCOPE.to_owned());
    contract
}

/// The actions the device offers of its own: reading what it has, opening one of its programs and
/// closing the window that showed.
#[must_use]
pub fn own_rows() -> Vec<PlacedAction> {
    top_level(vec![
        described(
            RESOURCE,
            OFFERS,
            "What this device has",
            ActionContract::view(),
            Vec::new(),
        ),
        described(
            PROGRAMS,
            OPEN,
            "Open a program of this device",
            // Its caller may stop it while the program starts.
            program_contract(tilo_actions::ExecutionMode::Background { cancellable: true }),
            vec![ActionParam::required(
                "program",
                tilo_actions::ParamType::Text,
                "The program, by the id this device lists it under.",
            )],
        ),
        described(
            PROGRAMS,
            CLOSE,
            "Close a program's window",
            program_contract(tilo_actions::ExecutionMode::Immediate),
            vec![ActionParam::required(
                "window",
                tilo_actions::ParamType::Text,
                "The window, as opening the program answered it.",
            )],
        ),
    ])
}

impl Admits for DeviceOffers {
    const PROVIDER: &'static str = PROVIDER;
    const APP: &'static str = APP;

    fn rows(&self) -> Vec<PlacedAction> {
        let mut rows = own_rows();
        rows.extend(self.hardware());
        rows
    }

    /// Read the offers, open or close a program, or run one of the hardware actions, as the
    /// session runs it for the person here: the device's dispatch admitted the call by the
    /// action's own kind.
    fn start(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        admitted: &Admitted,
    ) -> Result<Pending<Outcome>, String> {
        let address = &request.target.address;
        if address.resource == PROGRAMS {
            let call = self.program_call(caller, request)?;
            return (self.runs_program)(caller, call, request, admitted);
        }
        if address.resource != RESOURCE || address.action != OFFERS {
            if !self
                .hardware()
                .iter()
                .any(|row| &row.action.address == address)
            {
                return Err("this device offers no such step".into());
            }
            return (self.runs)(caller, request, admitted);
        }
        let offers = serde_json::to_value(self.read())
            .map_err(|error| format!("this device's offers do not read: {error}"))?;
        Ok(Pending::ready(Ok(tilo_actions::ActionOutput {
            value: Some(offers),
            resources: Vec::new(),
        })))
    }

    fn stop_call(&self, caller: &Caller, id: &InvocationId) -> bool {
        (self.stops)(caller, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A device listing GIMP, whose session hands every call it is given to `ran`.
    fn device(ran: &Arc<Mutex<Vec<String>>>) -> DeviceOffers {
        let (hardware, programs) = (Arc::clone(ran), Arc::clone(ran));
        let mut mute = own_rows().remove(0).action;
        mute.address = ActionAddress::new("sound", "mute");
        mute.contract
            .tags
            .push(tilo_actions::contract::OWN_DEVICE_SCOPE.to_owned());
        let mut place = own_rows().remove(0).action;
        place.address = ActionAddress::new("shell:layout", "place");
        DeviceOffers {
            programs: Box::new(|| {
                vec![Program {
                    id: "org.gimp.GIMP".into(),
                    name: "GIMP".into(),
                    about: String::new(),
                }]
            }),
            tilo_app: Box::new(|id| id == "com.example.tilo-app"),
            actions: Box::new(move || top_level(vec![mute.clone(), place.clone()])),
            runs: Box::new(move |_, request, _| {
                let address = &request.target.address;
                hardware
                    .lock()
                    .unwrap()
                    .push(format!("{}#{}", address.resource, address.action));
                Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())))
            }),
            runs_program: Box::new(move |_, call, _, _| {
                programs.lock().unwrap().push(format!("{call:?}"));
                Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())))
            }),
            stops: Box::new(|_, _| false),
        }
    }

    /// `resource#action` with `arguments`, asked of `device` by the person on another device in
    /// their workspace `w`.
    fn call(
        device: &DeviceOffers,
        (resource, action): (&str, &str),
        arguments: &serde_json::Value,
    ) -> Result<(), String> {
        let request = InvokeRequest {
            asks: false,
            invocation: InvocationId::new(),
            target: tilo_actions::remote::RemoteActionTarget {
                provider: PROVIDER.into(),
                address: ActionAddress::new(resource, action),
            },
            argument: InvokeArgument::Json(arguments.as_object().cloned().unwrap_or_default()),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let caller = Caller::authenticated([1; 32], [2; 32])
            .from_another_device()
            .in_workspace("w".to_owned());
        device
            .start(&caller, &request, &Admitted::default())
            .map(drop)
    }

    /// A device opens a program it lists, and closes the window that showed, for another of its
    /// person's devices; it refuses in words a Tilo app, a path, a command line and a program it
    /// does not list, and runs nothing for them.
    #[test]
    fn a_device_opens_only_a_program_it_lists() {
        let ran = Arc::new(Mutex::new(Vec::new()));
        let device = device(&ran);
        let open = |program: &str| {
            call(
                &device,
                (PROGRAMS, OPEN),
                &serde_json::json!({ "program": program }),
            )
        };

        open("org.gimp.GIMP").expect("a listed program opens");
        call(
            &device,
            (PROGRAMS, CLOSE),
            &serde_json::json!({ "window": "42" }),
        )
        .expect("its window closes");
        assert_eq!(
            *ran.lock().unwrap(),
            [
                format!(
                    "{:?}",
                    ProgramCall::Open {
                        program: "org.gimp.GIMP".into(),
                        workspace: "w".into()
                    }
                ),
                format!(
                    "{:?}",
                    ProgramCall::Close {
                        window: "42".into()
                    }
                ),
            ]
        );

        for tilo_app in ["so.tilo.notes", "com.example.tilo-app"] {
            assert_eq!(open(tilo_app), Err(TILO_APPS_SHOW_ANYWHERE.to_owned()));
        }
        assert_eq!(
            open("/usr/bin/gimp"),
            Err("“/usr/bin/gimp” is a path or a command line, not a program: name one this device lists.".into())
        );
        assert_eq!(
            open("gimp --batch-interpreter"),
            Err("“gimp --batch-interpreter” is a path or a command line, not a program: name one this device lists.".into())
        );
        assert_eq!(
            open("org.inkscape.Inkscape"),
            Err("“org.inkscape.Inkscape” isn't installed on this device.".into())
        );
        assert_eq!(
            open(""),
            Err("Name the program to open, as this device lists it.".into())
        );
        assert!(
            call(
                &device,
                (PROGRAMS, CLOSE),
                &serde_json::json!({ "window": "rm -rf" })
            )
            .is_err(),
            "a window is named by its id alone"
        );
        assert_eq!(ran.lock().unwrap().len(), 2, "nothing refused ran");
    }

    /// A hardware action the device offers runs as the session runs it, at its own address under
    /// the device's provider; any other step of the session's is no step of the device's.
    #[test]
    fn a_hardware_action_it_offers_runs_and_nothing_else_does() {
        let ran = Arc::new(Mutex::new(Vec::new()));
        let device = device(&ran);
        let addresses: Vec<ActionAddress> = device
            .rows()
            .into_iter()
            .map(|row| row.action.address)
            .collect();
        assert_eq!(
            addresses,
            [
                ActionAddress::new(RESOURCE, OFFERS),
                ActionAddress::new(PROGRAMS, OPEN),
                ActionAddress::new(PROGRAMS, CLOSE),
                ActionAddress::new("sound", "mute"),
            ]
        );
        assert_eq!(
            device.read().actions,
            [HardwareAction {
                resource: "sound".into(),
                step: "mute".into(),
                label: "What this device has".into(),
            }],
            "the programs' own actions are no hardware it lists"
        );
        call(&device, ("sound", "mute"), &serde_json::json!({}))
            .expect("the device runs its hardware action");
        assert!(
            call(&device, ("shell:layout", "place"), &serde_json::json!({})).is_err(),
            "the layout is no step of the device's"
        );
        assert_eq!(*ran.lock().unwrap(), ["sound#mute"]);
    }

    /// The answer reads as a view of another language reads it: field for field, an empty
    /// description left out.
    #[test]
    fn offers_read_field_for_field() {
        let offers = Offers {
            programs: vec![Program {
                id: "org.gimp.GIMP".into(),
                name: "GIMP".into(),
                about: String::new(),
            }],
            actions: vec![HardwareAction {
                resource: "sound".into(),
                step: "mute".into(),
                label: "Mute".into(),
            }],
        };
        let json = serde_json::to_value(&offers).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "programs": [{"program_id": "org.gimp.GIMP", "name": "GIMP"}],
                "actions": [{"resource": "sound", "step": "mute", "label": "Mute"}],
            })
        );
        assert_eq!(serde_json::from_value::<Offers>(json).unwrap(), offers);
    }
}
