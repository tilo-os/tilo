//! A model one of the person's devices runs, served to the workspace over the device's own
//! connection.
//!
//! A device that runs a model is a model provider like any other: the workspace's model
//! configuration names the device by its identity key, and every call to that provider is made
//! here, on the device, where the model listens — never at an address the workspace's host
//! would have to reach. The host asks [`PROVIDER`]'s [`ASK`] over the device action service the
//! same way it asks any device's actions, and follows the answer as the model writes it:
//!
//! - each [`InvocationUpdate::Item`](tilo_actions::InvocationUpdate) carries one piece of what
//!   the model says or calls, `{"kind": "text" | "reasoning" | "tool", ...}`;
//! - the output is the finished [`ModelResponse`], as `agent_provider_config` writes one;
//! - a cancel stops the call: the model's stream is dropped, and the invocation ends cancelled.
//!
//! The workspace's own policy decides who may call it, as it decides a model's ask anywhere
//! ([`tilo_workspace_records::models`]); a caller that is no person of the workspace is refused
//! here as well.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_provider_config::protocol::{ErrorKind, ModelError, ModelRequest, StreamEvent};
use agent_provider_config::{ModelDescriptor, ProviderProfile};
use serde::{Deserialize, Serialize};
use tilo_action_calls::{InvocationLog, Reservation};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeRequest, Pending, RemoteActionTarget,
};
use tilo_actions::{
    ActionAddress, ActionContract, ActionDescriptor, ActionFailure, ActionOutput, ActionState,
    ExecutionLocus, InputSpec, InvocationId, InvocationUpdate, OperationKind,
};
use tilo_lock::MutexRecover as _;

use crate::PersonServices;

/// The provider a device serves its model's turns under.
pub const PROVIDER: &str = "tilo.models.device";
/// The resource those actions are of, as the workspace's model store names it: what the
/// workspace's grants for model use decide.
pub const RESOURCE: &str = "models";
/// Ask the device's model one turn.
pub const ASK: &str = "ask";
/// The application whose grants decide a call of [`ASK`]: the workspace's models, kept in
/// Settings under the models provider.
pub const APP: &str = tilo_actions::remote::MODELS_PROVIDER;

/// The address one turn is asked at.
#[must_use]
pub fn target() -> RemoteActionTarget {
    RemoteActionTarget {
        provider: PROVIDER.to_owned(),
        address: ActionAddress::new(RESOURCE, ASK),
    }
}

/// One turn of the model, as the host asks the device that serves it: the provider's own
/// description (its address on that device and how it is asked), the model, and the
/// conversation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    /// The workspace the call is made in: what the workspace's grants decided before the device
    /// action service handed it here.
    pub workspace: String,
    pub profile: ProviderProfile,
    pub model: ModelDescriptor,
    pub request: ModelRequest,
}

/// What one piece of the answer says, as an item carries it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Piece {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    Tool {
        index: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        arguments: String,
    },
}

impl Piece {
    fn of(event: &StreamEvent) -> Option<Self> {
        match event {
            StreamEvent::TextDelta { text } => Some(Self::Text { text: text.clone() }),
            StreamEvent::ReasoningDelta { text } => Some(Self::Reasoning { text: text.clone() }),
            StreamEvent::ToolCallDelta {
                index,
                id,
                name,
                arguments,
            } => Some(Self::Tool {
                index: *index,
                id: id.clone(),
                name: name.clone(),
                arguments: arguments.clone(),
            }),
            StreamEvent::Finished { .. } | StreamEvent::Failed { .. } => None,
        }
    }
}

/// The longest one turn may take.
const TURN: std::time::Duration = std::time::Duration::from_secs(180);
/// How long a follower of a call waits for it to move before it looks again.
const CHANGE_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// The models the person's device serves to its workspaces.
#[derive(Clone)]
pub struct DeviceModels(Arc<Inner>);

struct Inner {
    services: PersonServices,
    runs: std::sync::Mutex<InvocationLog<Arc<Run>>>,
    /// Every call started here, with the caller that asked it: what a test follows without
    /// knowing the host's invocation ids.
    #[cfg(any(test, feature = "test-support"))]
    started: std::sync::Mutex<Vec<(Caller, InvocationId)>>,
    /// Moves whenever a run does, so a follower looks again then.
    moved: tokio::sync::watch::Sender<u64>,
}

/// One call under way: what it has said so far, and how to stop it.
struct Run {
    state: std::sync::Mutex<InvocationState>,
    stopped: AtomicBool,
    /// Wakes the call when it is stopped: dropping the model's stream stops generation.
    stop: tokio::sync::Notify,
}

impl Run {
    fn state(&self) -> InvocationState {
        self.state.lock_recover().clone()
    }

    fn set(&self, update: InvocationUpdate) {
        let invocation = update.invocation();
        *self.state.lock_recover() = InvocationState::new(invocation, update);
    }

    fn receipt(&self) -> InvocationReceipt {
        self.state().receipt()
    }
}

impl DeviceModels {
    /// The models `services`' device serves to its workspaces.
    #[must_use]
    pub fn new(services: PersonServices) -> Self {
        Self(Arc::new(Inner {
            services,
            runs: std::sync::Mutex::default(),
            #[cfg(any(test, feature = "test-support"))]
            started: std::sync::Mutex::default(),
            moved: tokio::sync::watch::channel(0).0,
        }))
    }
}

impl Inner {
    fn moved(&self) {
        self.moved
            .send_modify(|moved| *moved = moved.wrapping_add(1));
    }

    fn stopped(&self, run: &Run, invocation: InvocationId) {
        run.set(InvocationUpdate::Cancelled {
            invocation,
            message: Some("the model's call was stopped".to_owned()),
        });
        self.moved();
    }

    /// Answer `asked`, a turn of the device's model, under `invocation`.
    #[expect(
        clippy::too_many_lines,
        clippy::significant_drop_tightening,
        reason = "one turn's whole life on the device: what admitted it, how it streams and how it ends, and the log taken once for all of it"
    )]
    fn start(
        self: &Arc<Self>,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<InvocationReceipt, ActionCallError> {
        if request.target.provider != PROVIDER
            || request.target.address.resource != RESOURCE
            || request.target.address.action != ASK
        {
            return Err(ActionCallError::UnknownAction);
        }
        let asked: Ask = match &request.argument {
            tilo_actions::remote::InvokeArgument::Json(arguments) => serde_json::from_value(
                serde_json::Value::Object(arguments.clone()),
            )
            .map_err(|error| {
                ActionCallError::invalid_request(format!("the turn is not readable: {error}"))
            })?,
            _ => {
                return Err(ActionCallError::invalid_request(
                    "a model turn asks with its arguments",
                ));
            }
        };
        // A turn of a person's model is a call of the workspace's, admitted by its grants for
        // model use where the device action service admits it: a call the workspace holds
        // nothing for never reaches here, and one that names no workspace asks nothing.
        if asked.workspace.is_empty() {
            return Err(ActionCallError::NotPermitted);
        }
        let invocation = request.invocation;
        {
            let mut runs = self.runs.lock_recover();
            match runs.reserve(caller, request)? {
                Reservation::Admitted => {
                    let receipt = runs
                        .get(caller, &invocation)
                        .map(|run| run.receipt())
                        .ok_or(ActionCallError::UnknownInvocation)?;
                    return Ok(receipt);
                }
                Reservation::Reserved => {}
            }
        }
        let run = Arc::new(Run {
            state: std::sync::Mutex::new(InvocationState::new(
                invocation,
                InvocationUpdate::Accepted { invocation },
            )),
            stopped: AtomicBool::new(false),
            stop: tokio::sync::Notify::new(),
        });
        self.runs
            .lock_recover()
            .complete(&invocation, Arc::clone(&run));
        #[cfg(any(test, feature = "test-support"))]
        self.started
            .lock_recover()
            .push((caller.clone(), invocation));
        let receipt = run.receipt();
        let services = self.services.clone();
        let inner = Arc::clone(self);
        tokio::spawn(async move {
            let sequence = std::sync::atomic::AtomicU64::new(0);
            let mut seen = |event: StreamEvent| {
                if let Some(piece) = Piece::of(&event) {
                    let sequence = sequence.fetch_add(1, Ordering::Relaxed);
                    run.set(InvocationUpdate::Item {
                        invocation,
                        sequence,
                        value: serde_json::to_value(piece).unwrap_or_default(),
                    });
                    inner.moved();
                }
            };
            let deadline = tilo_clock::now()
                .checked_add(TURN)
                .unwrap_or_else(tilo_clock::now);
            let answered = tokio::select! {
                answered = services.answer_on_device(
                    &asked.profile,
                    &asked.model,
                    &asked.request,
                    deadline,
                    &mut seen,
                ) => answered,
                () = run.stop.notified() => Err(ModelError::new(ErrorKind::Cancelled)),
            };
            if run.stopped.load(Ordering::SeqCst) {
                inner.stopped(&run, invocation);
                return;
            }
            let update = match answered {
                Ok(response) => InvocationUpdate::Succeeded {
                    invocation,
                    output: ActionOutput {
                        value: serde_json::to_value(response).ok(),
                        resources: Vec::new(),
                    },
                },
                Err(error) if error.kind == ErrorKind::Cancelled => InvocationUpdate::Cancelled {
                    invocation,
                    message: Some("the model's call was stopped".to_owned()),
                },
                Err(error) => InvocationUpdate::Failed {
                    invocation,
                    error: ActionFailure {
                        code: "model_call_failed".to_owned(),
                        message: error.message.clone(),
                        details: serde_json::to_value(&error).ok(),
                        retryable: matches!(
                            error.kind,
                            ErrorKind::Unavailable | ErrorKind::RateLimited
                        ),
                    },
                },
            };
            run.set(update);
            inner.moved();
        });
        Ok(receipt)
    }
}

impl DeviceModels {
    /// Every call this device's model was asked, oldest first, with the caller that asked it:
    /// what a test follows to its end.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn started(&self) -> Vec<(Caller, InvocationId)> {
        self.0.started.lock_recover().clone()
    }

    /// What the call `id` stands at, as a test reads it.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn state(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.0
            .runs
            .lock_recover()
            .get(caller, id)
            .map(|run| run.state())
    }
}

impl ActionProvider for DeviceModels {
    fn serves(&self, provider: &str) -> bool {
        provider == PROVIDER
    }

    fn query(
        &self,
        _caller: &Caller,
        _query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Ok(CataloguePage {
            revision: "models.device:1".to_owned(),
            rows: Vec::new(),
            exhausted: true,
            ..CataloguePage::default()
        }))
    }

    fn invocation(
        &self,
        address: &ActionAddress,
        _argument: Option<&str>,
    ) -> Option<ActionDescriptor> {
        (address.resource == RESOURCE && address.action == ASK).then(descriptor)
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        Pending::ready(self.0.start(caller, &request))
    }

    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.0
            .runs
            .lock_recover()
            .get(caller, id)
            .map(|run| run.state())
    }

    fn next_change(&self, caller: &Caller, id: &InvocationId) -> Option<Pending<()>> {
        self.observe(caller, id)?;
        let mut moved = self.0.moved.subscribe();
        let (changed, change) = tilo_actions::remote::pending();
        tokio::spawn(async move {
            let _ = tokio::time::timeout(CHANGE_WAIT, moved.changed()).await;
            changed.complete(());
        });
        Some(change)
    }

    fn cancel(&self, caller: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        let run = self.0.runs.lock_recover().get(caller, id).cloned();
        let Some(run) = run else {
            return Pending::ready(Err(ActionCallError::UnknownInvocation));
        };
        if run.state().is_terminal() {
            return Pending::ready(Err(ActionCallError::NotCancellable {
                reason: "the model's answer already ended".into(),
            }));
        }
        run.stopped.store(true, Ordering::SeqCst);
        run.stop.notify_one();
        self.0.stopped(&run, *id);
        Pending::ready(Ok(()))
    }
}

/// The turn as a catalogue lists it: a read of the workspace's model, so the workspace's grants
/// for model use decide it.
fn descriptor() -> ActionDescriptor {
    ActionDescriptor {
        did: None,
        state: ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(RESOURCE, ASK),
        resource_kind: RESOURCE.into(),
        resource_label: "Models".into(),
        action_label: "Ask this device's model".into(),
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
