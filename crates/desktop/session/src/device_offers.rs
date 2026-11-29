//! What only this device has, as it answers another of the person's devices
//! ([`tilo_action_services::device_offers`]): the programs installed here that are no Tilo app,
//! and the actions this session offers on the device's own hardware, which it runs as well, at
//! their own addresses under this provider, as the session runs them for the person here.
//!
//! The device's dispatch decides who reads it: the person here, or the person on another of their
//! devices through an app this device's workspace lets drive it. This only answers.

use std::sync::Arc;

use tilo_action_services::device_offers::{self as wire, HardwareAction, Offers, Program};
use tilo_actions::remote::admitted::top_level;
use tilo_actions::remote::{Admitted, Caller, InvokeRequest, Outcome, Pending};
use tilo_actions::{
    ActionAddress, ActionContract, ActionDescriptor, ExecutionLocus, InputSpec, OperationKind,
};

/// How a hardware action this device offers runs, as the session runs it.
type Runs = Box<
    dyn Fn(&Caller, &InvokeRequest, &Admitted) -> Result<Pending<Outcome>, String> + Send + Sync,
>;

/// This device's offers: its programs from its desktop entries, its hardware actions from the
/// rows `actions` offers, which `runs` carries out.
pub(crate) struct DeviceOffers {
    programs: Box<dyn Fn() -> Vec<Program> + Send + Sync>,
    actions: Box<dyn Fn() -> Vec<tilo_actions::api::PlacedAction> + Send + Sync>,
    runs: Runs,
}

impl DeviceOffers {
    /// The offers of the device this session runs on: the programs its desktop entries name, in
    /// the person's language, and the hardware actions among the session's own.
    pub(crate) fn session(
        actions: Option<Arc<crate::session_actions::SessionActions>>,
    ) -> Arc<Self> {
        let running = actions.clone();
        Arc::new(Self {
            runs: Box::new(move |caller, request, admitted| {
                use tilo_actions::remote::Admits as _;
                running
                    .as_ref()
                    .ok_or_else(|| "this session runs none of its own actions".to_owned())?
                    .start(caller, request, admitted)
            }),
            programs: Box::new(|| {
                programs_of(
                    desktop_entry::cache::cached_scan(&crate::app_names::entry_locales()).entries,
                )
            }),
            actions: Box::new(move || {
                actions
                    .as_ref()
                    .map(|actions| actions.offered())
                    .unwrap_or_default()
            }),
        })
    }

    /// The hardware actions it offers now, as the session describes them.
    fn hardware(&self) -> Vec<tilo_actions::api::PlacedAction> {
        (self.actions)()
            .into_iter()
            .filter(|row| row.action.contract.is_own_device())
            .collect()
    }

    /// What it offers now.
    fn read(&self) -> Offers {
        Offers {
            programs: (self.programs)(),
            actions: hardware_actions(&(self.actions)()),
        }
    }
}

/// The programs `entries` launch, by name: an application a person opens, not a Tilo app, which
/// is the workspace's and opens on any device.
fn programs_of(entries: Vec<desktop_entry::DesktopEntry>) -> Vec<Program> {
    let mut programs: Vec<Program> = entries
        .into_iter()
        .filter(|entry| entry.entry_type == desktop_entry::EntryType::Application)
        .filter(|entry| !entry.id.starts_with("so.tilo."))
        .map(|entry| Program {
            id: entry.id,
            name: entry.name,
            about: entry.comment.unwrap_or_default(),
        })
        .collect();
    programs.sort_by_key(|program| program.name.to_lowercase());
    programs
}

/// The actions among `rows` whose whole scope is this device's own hardware.
fn hardware_actions(rows: &[tilo_actions::api::PlacedAction]) -> Vec<HardwareAction> {
    rows.iter()
        .filter(|row| row.action.contract.is_own_device())
        .map(|row| HardwareAction {
            resource: row.action.address.resource.clone(),
            step: row.action.address.action.clone(),
            label: row.action.action_label.clone(),
        })
        .collect()
}

fn descriptor() -> ActionDescriptor {
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(wire::RESOURCE, wire::OFFERS),
        resource_kind: wire::RESOURCE.into(),
        resource_label: "Device".into(),
        action_label: "What this device has".into(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: ExecutionLocus::default(),
        kind: OperationKind::View,
        contract: ActionContract::view(),
        input: InputSpec::None,
        params: Vec::new(),
        view: None,
    }
}

impl tilo_actions::remote::Admits for DeviceOffers {
    const PROVIDER: &'static str = wire::PROVIDER;
    const APP: &'static str = wire::APP;

    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        let mut rows = top_level(vec![descriptor()]);
        rows.extend(self.hardware());
        rows
    }

    /// Read the offers, or run one of the hardware actions among them, as the session runs it
    /// for the person here: the device's dispatch admitted the call by the action's own kind.
    fn start(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        admitted: &Admitted,
    ) -> Result<Pending<Outcome>, String> {
        let address = &request.target.address;
        if address.resource != wire::RESOURCE || address.action != wire::OFFERS {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entry a desktop file `id` of type `kind` named `name` is.
    fn entry(id: &str, name: &str, kind: &str) -> desktop_entry::DesktopEntry {
        let contents = format!("[Desktop Entry]\nType={kind}\nName={name}\nExec=true\nURL=x\n");
        desktop_entry::entry::parse(&contents, id, std::path::Path::new("/x.desktop"), &[])
            .expect("the entry parses")
    }

    /// A device offers its programs by name, never a Tilo app or a link, and the actions it
    /// offers on its own hardware, never one on what the workspace shares.
    #[test]
    fn a_device_offers_its_programs_and_its_hardware_actions() {
        let programs = programs_of(vec![
            entry("org.gimp.GIMP", "GIMP", "Application"),
            entry("so.tilo.notes", "Notes", "Application"),
            entry("site", "A site", "Link"),
            entry("org.blender.Blender", "blender", "Application"),
        ]);
        let names: Vec<&str> = programs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["blender", "GIMP"]);

        let mut mute = descriptor();
        mute.address = ActionAddress::new("sound", "mute");
        mute.action_label = "Mute".into();
        mute.contract
            .tags
            .push(tilo_actions::contract::OWN_DEVICE_SCOPE.to_owned());
        let mut place = descriptor();
        place.address = ActionAddress::new("shell:layout", "place");
        let rows = top_level(vec![mute, place]);
        assert_eq!(
            hardware_actions(&rows),
            [HardwareAction {
                resource: "sound".into(),
                step: "mute".into(),
                label: "Mute".into(),
            }]
        );
    }

    /// A hardware action the device offers runs as the session runs it, at its own address under
    /// the device's provider; any other step of the session's is no step of the device's.
    #[test]
    fn a_hardware_action_it_offers_runs_and_nothing_else_does() {
        use tilo_actions::remote::Admits as _;
        let mut mute = descriptor();
        mute.address = ActionAddress::new("sound", "mute");
        mute.contract
            .tags
            .push(tilo_actions::contract::OWN_DEVICE_SCOPE.to_owned());
        let mut place = descriptor();
        place.address = ActionAddress::new("shell:layout", "place");
        let ran = Arc::new(std::sync::Mutex::new(Vec::new()));
        let offers = DeviceOffers {
            programs: Box::new(Vec::new),
            actions: Box::new(move || top_level(vec![mute.clone(), place.clone()])),
            runs: Box::new({
                let ran = Arc::clone(&ran);
                move |_, request, _| {
                    ran.lock().unwrap().push(request.target.address.clone());
                    Ok(Pending::ready(Ok(tilo_actions::ActionOutput::default())))
                }
            }),
        };
        let addresses: Vec<ActionAddress> = offers
            .rows()
            .into_iter()
            .map(|row| row.action.address)
            .collect();
        assert_eq!(
            addresses,
            [
                ActionAddress::new(wire::RESOURCE, wire::OFFERS),
                ActionAddress::new("sound", "mute"),
            ]
        );
        let call = |resource: &str, action: &str| {
            let request = InvokeRequest {
                asks: false,
                invocation: tilo_actions::InvocationId::new(),
                target: tilo_actions::remote::RemoteActionTarget {
                    provider: wire::PROVIDER.into(),
                    address: ActionAddress::new(resource, action),
                },
                argument: tilo_actions::remote::InvokeArgument::None,
                context: None,
                confirmation: None,
                revision: None,
                on_behalf_of: None,
                wait_ms: None,
                appearance: None,
                signed: None,
            };
            offers
                .start(
                    &Caller::own_person(hex::encode([1; 32])),
                    &request,
                    &Admitted::default(),
                )
                .map(|_| ())
        };
        call("sound", "mute").expect("the device runs its hardware action");
        assert!(
            call("shell:layout", "place").is_err(),
            "the layout is no step of the device's"
        );
        assert_eq!(*ran.lock().unwrap(), [ActionAddress::new("sound", "mute")]);
    }
}
