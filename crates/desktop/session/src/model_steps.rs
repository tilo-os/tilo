//! The models a workspace's work runs on, answered by this session's broker for the person at
//! this device ([`tilo_workspace_records::models`]).
//!
//! A workspace keeps its model providers and the model each kind of its work runs on itself,
//! wherever it is held: a host keeps them for a page, and a person's computer keeps them for
//! the workspaces it holds. A window here (Settings, the Model providers window, an assistant's
//! first minute) and a command of the person's ask for them as they would ask a host; the broker
//! admits the ask under Settings' app id and the device's daemon answers it in that workspace,
//! as the action of the workspace's own tree it is (`workspace/models`, [`WorkspaceView::ask_in`]):
//! where it keeps the workspace, or of the device keeping it. The tree is where the workspace's
//! services answer the providers, so the ask never comes back here. The agents of the workspace
//! answer on what is chosen here.
//!
//! A key typed in the person's own window is carried here to the workspace's host, which seals
//! it in the workspace's vault: a reading never says what it is, and no other app of the
//! workspace is shown it. A key the vault already keeps is named by its item instead
//! ([`model_providers::SET_KEY_FROM_ITEM`]), which the workspace answers as a use of its vault.

use std::sync::Arc;

use serde_json::{Map, Value};
use tilo_actions::remote::admitted::top_level;
use tilo_actions::remote::{Admitted, Caller, InvokeArgument, InvokeRequest, Outcome, Pending};
use tilo_actions::{
    ActionAddress, ActionContract, ActionDescriptor, ActionFailure, ActionOutput, ActionState,
    ExecutionLocus, InputSpec, OperationKind,
};
use tilo_desktop_model::WorkspaceId;
use tilo_resource::Effect as _;
use tilo_workspace_records::models::{self as model_providers, ModelsAction};

use crate::workspace_view::WorkspaceView;

/// The steps the holder answers for this device: each action the providers declare but a turn
/// of the model, which a window asks of the workspace's host itself.
fn steps() -> impl Iterator<Item = tilo_resource::EffectDecl> {
    ModelsAction::declarations()
        .into_iter()
        .filter(|decl| decl.id != model_providers::ASK)
}

/// The workspace's models, answered by its holder for the person at this device.
pub(crate) struct ModelSteps {
    view: Option<Arc<WorkspaceView>>,
}

impl ModelSteps {
    /// The steps of a session reaching the device's daemon through `view`, or of one that reaches
    /// none and so no workspace.
    pub(crate) fn session(view: Option<Arc<WorkspaceView>>) -> Arc<Self> {
        Arc::new(Self { view })
    }
}

/// The step `decl` declares, described for the broker's catalogue: its kind, the arguments it
/// takes, and what its own declaration says an invocation answers with, so the dispatch checks
/// the call and its answer against the action the action really keeps.
fn descriptor(decl: &tilo_resource::EffectDecl) -> ActionDescriptor {
    let (kind, mut contract) = if decl.action_kind == tilo_actions::ActionKind::Read {
        (OperationKind::View, ActionContract::view())
    } else {
        (OperationKind::Effect, ActionContract::default())
    };
    contract.result = decl.result_contract();
    ActionDescriptor {
        did: None,
        state: ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(model_providers::RESOURCE, decl.id),
        resource_kind: model_providers::RESOURCE.into(),
        resource_label: "Agent models".into(),
        action_label: decl.label.read(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: ExecutionLocus::default(),
        kind,
        contract,
        input: InputSpec::None,
        params: decl.params.clone(),
        view: None,
    }
}

/// The arguments the step carries.
fn arguments(argument: &InvokeArgument) -> Result<Map<String, Value>, String> {
    match argument {
        InvokeArgument::None => Ok(Map::new()),
        InvokeArgument::Json(object) => Ok(object.clone()),
        InvokeArgument::Text(_) => Err("a model step takes typed arguments".to_owned()),
    }
}

/// What the holder answered, as the step's outcome.
fn outcome(asked: Result<Value, String>) -> Outcome {
    asked
        .map(|value| ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        })
        .map_err(|message| {
            Box::new(ActionFailure {
                code: "models_refused".into(),
                message,
                details: None,
                retryable: false,
            })
        })
}

impl tilo_actions::remote::Admits for ModelSteps {
    const PROVIDER: &'static str = model_providers::PROVIDER;
    const APP: &'static str = settings_sections::APP_ID;

    fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
        top_level(steps().map(|decl| descriptor(&decl)).collect())
    }

    /// Carry out an invocation the device's dispatch admitted for `caller`.
    fn start(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        _admitted: &Admitted,
    ) -> Result<Pending<Outcome>, String> {
        let action = steps()
            .map(|decl| decl.id)
            .find(|action| {
                request.target.address.resource == model_providers::RESOURCE
                    && request.target.address.action == *action
            })
            .ok_or("unknown model step")?;
        // Who chooses here is the person at this device: their press in a window, or the call
        // they typed through the control socket, which the daemon lands on this seat. The reach
        // a call is narrowed to (its action's own kind, kept by the dispatch that admitted it)
        // bounds what it may do, never who it is, so the person's call is theirs whatever reach
        // it carries. An app's own call, an agent's, or a program's acts for no person here, and
        // is refused.
        if !caller.acting().is_person() || caller.handed_program().is_some() {
            return Err("only you choose the models your workspace runs on".to_owned());
        }
        let workspace = caller
            .workspace()
            .ok_or("the models were asked in no workspace of this device")?;
        let workspace = WorkspaceId::parse(workspace)
            .ok_or("the models were asked in no workspace of this device")?;
        let view = self
            .view
            .as_ref()
            .ok_or("this session reaches no device daemon, so it reaches no workspace's models")?;
        let mut arguments = arguments(&request.argument)?;
        // A host that keeps the workspace elsewhere reads what this computer runs from here, as
        // its own settings are the person's and not the host's: the choice the pane made goes
        // with the ask, and the host registers it as this device's.
        if action == model_providers::LINK_THIS_COMPUTER && !arguments.contains_key("computer") {
            let choice = tilo_person_services::this_computer::computer_choice(
                &agent_provider_config::ProviderConfig::load(),
            );
            arguments.insert(
                "computer".to_owned(),
                serde_json::to_value(choice).map_err(|error| error.to_string())?,
            );
        }
        // The step as the workspace's tree names it: the services that answer the providers
        // there, never this seat, which serves the same provider's id on this device.
        let target = tilo_actions::remote::RemoteActionTarget {
            provider: tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER.to_owned(),
            address: ActionAddress::new(
                tilo_actions::remote::workspace_governance_child(
                    &workspace.to_string(),
                    Some(tilo_actions::remote::WORKSPACE_MODELS),
                ),
                action,
            ),
        };
        Ok(crate::landing::off_loop(view.ask_in(workspace, target, arguments)).map(outcome))
    }
}

#[cfg(test)]
mod tests {
    use tilo_actions::remote::{Admits as _, RemoteActionTarget};

    use super::*;

    const ASSISTANT: &str = "so.tilo.assistant";
    const WORKSPACE: &str = "0b5e6f3a-58f4-4c55-9a31-6f1d2c0e7a10";

    /// A call of the providers' first step, as an app's window sends it.
    fn step() -> InvokeRequest {
        let action = steps().next().expect("the providers declare a step").id;
        InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: model_providers::PROVIDER.to_owned(),
                address: ActionAddress::new(model_providers::RESOURCE, action),
            },
            argument: InvokeArgument::Json(Map::new()),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }

    /// Why the seat would not carry `caller`'s call out, with no daemon behind it.
    fn refusal(caller: &Caller) -> String {
        match ModelSteps::session(None).start(caller, &step(), &Admitted::default()) {
            Ok(_) => panic!("a seat with no daemon carries no step out"),
            Err(why) => why,
        }
    }

    /// The person's press in an app's window is theirs, the app only the means: the seat takes
    /// the step as theirs. The app calling by itself chooses no model.
    #[test]
    fn a_persons_press_in_an_app_chooses_the_model_and_the_app_alone_does_not() {
        let person = Caller::authenticated([1; 32], [2; 32])
            .in_workspace(WORKSPACE)
            .through_app(ASSISTANT);
        let why = refusal(&person);
        assert!(
            why.contains("reaches no device daemon"),
            "the person's press passes the seat's check: {why}"
        );
        let app = Caller::launched(ASSISTANT).in_workspace(WORKSPACE);
        assert_eq!(
            refusal(&app),
            "only you choose the models your workspace runs on",
            "the app on its own is refused"
        );
    }

    /// The call a person types through the control socket reaches the seat as theirs, carried
    /// with the reach its action has: that reach bounds what the call may do, never who makes
    /// it. A program's call is not the person's own and is refused, as an agent's is.
    #[test]
    fn a_person_through_the_control_socket_chooses_the_model_and_a_program_does_not() {
        use tilo_action_policy::Reach;
        use tilo_actions::ActionKind;

        // The caller the walk's `tilo-control` invocation arrives as: the person at this device,
        // carried over the shell's link, narrowed to the reach its action has.
        let typed = Caller::authenticated([1; 32], [2; 32])
            .in_workspace(WORKSPACE)
            .in_new_execution()
            .within(Reach {
                kind: ActionKind::Undoable,
                privileged: false,
            })
            .kept()
            .carried();
        let why = refusal(&typed);
        assert!(
            why.contains("reaches no device daemon"),
            "the person's typed call passes the seat's check: {why}"
        );
        let program = Caller::authenticated([1; 32], [2; 32])
            .in_workspace(WORKSPACE)
            .from_program("tilo-control");
        assert_eq!(
            refusal(&program),
            "only you choose the models your workspace runs on",
            "a program's call is refused"
        );
    }
}
