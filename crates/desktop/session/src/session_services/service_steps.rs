//! The session's services' steps, as the session's API answers them on its pass: an action a
//! service publishes, invoked as the agent or person that asked and as a step of the run it names,
//! and a change of a record a service keeps for a package the session runs itself.

use tilo_actions::remote::ActionCallError;

/// The typed arguments a step's slot carries: none for none. A slot that is not a typed object
/// names no argument of a session action, which all take their arguments by name.
pub(super) fn arguments_of(
    slot: Option<&str>,
) -> Result<serde_json::Map<String, serde_json::Value>, ActionCallError> {
    let Some(slot) = slot else {
        return Ok(serde_json::Map::new());
    };
    let invalid = |reason: String| ActionCallError::InvalidRequest { reason };
    let json = slot
        .strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX)
        .ok_or_else(|| invalid("a session action takes its arguments by name".into()))?;
    serde_json::from_str(json)
        .map_err(|error| invalid(format!("the step's arguments do not read: {error}")))
}

/// What an agent's step in `turn` stands what it opens beside: that turn, by the message that
/// asked it (`<conversation>/messages/<message>`), never its conversation's latest — a turn asked
/// on the canvas keeps its own room for every step taken in it. Empty outside a turn.
pub(crate) fn turn_beside(turn: Option<&tilo_action_policy::turn::Turn>) -> String {
    turn.map(|turn| tilo_session_core::layout::turn_key(&turn.conversation, &turn.message))
        .unwrap_or_default()
}

/// `arguments` of the system's `open` and `place`, with the place the asking turn is in filled in
/// when they name none: a place they make stands beside the conversation of the turn
/// (`docs/designs/app-language/one-app-model.md` §3) — a `place` only when it names no point of its
/// own, which the layout reads. Every other action's arguments stand as they were.
pub(crate) fn with_turn_beside(
    address: &tilo_actions::ActionAddress,
    arguments: &serde_json::Map<String, serde_json::Value>,
    beside: &str,
) -> serde_json::Map<String, serde_json::Value> {
    let anchored = address.resource == tilo_session_core::layout::RESOURCE
        && matches!(address.action.as_str(), "open" | "place");
    if !anchored || beside.is_empty() || arguments.contains_key("beside") {
        return arguments.clone();
    }
    let mut arguments = arguments.clone();
    arguments.insert("beside".into(), beside.into());
    arguments
}

/// A step the session's services carry out ([`invoke_service_step`]).
pub(crate) struct ServiceStep<'a> {
    /// Who runs it.
    pub actor: &'a tilo_actions::Actor,
    /// Another of the person's devices the call came from, when it came from one.
    pub device: Option<tilo_actions::InvokerDevice>,
    /// The run it is a step of: a step of a `run` is that run's, as an app's action is.
    pub run: Option<&'a tilo_actions::WorkGroup>,
    /// What it runs.
    pub address: &'a tilo_actions::ActionAddress,
    /// Its arguments, by name.
    pub arguments: &'a serde_json::Map<String, serde_json::Value>,
    /// The place the ask is in — the conversation of the turn an agent asks in — or empty for
    /// the place in front: a resource the step opens stands beside it
    /// (`docs/designs/app-language/one-app-model.md` §3).
    pub beside: &'a str,
    /// Set once its caller cancelled it.
    pub stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// Run `step` through the session's services, which publish the actions its own APIs do not:
/// what a service keeps (Chat's `record-work` on a turn's summons, the layout's place read from a
/// service) is invoked on the same pass, on the record the service writes, and attributed to the
/// step's actor as it is at an app's record origin. `done` hears what it ran: at once, or when
/// what its service waits for happened (async work it started landed, a window it opened showed).
/// A step its caller cancels meanwhile is no longer wanted: its service sees its answer abandoned
/// ([`tilo_actions::remote::Completer::is_abandoned`]), stops, and the step answers as given up.
pub(crate) fn invoke_service_step(
    services: &std::rc::Rc<std::cell::RefCell<tilo_service::Services>>,
    step: ServiceStep<'_>,
    done: tilo_actions::remote::Completer<
        Result<Option<tilo_actions::ActionOutput>, ActionCallError>,
    >,
) {
    use tilo_service::Started;
    let mut invoker = tilo_actions::ActionInvoker::admitted(&step.actor.clone().into());
    invoker.device = step.device;
    let started = services.borrow_mut().invoke_as_beside(
        &invoker,
        step.run,
        &step.address.resource,
        &step.address.action,
        step.arguments,
        step.beside,
    );
    match started {
        Ok(Started::Done(output)) => done.complete(Ok(Some(output))),
        Ok(Started::Accepted) => done.complete(Ok(None)),
        Ok(Started::Later(later)) => {
            let given_up = step.stop;
            later.then_while_wanted(
                move |landed| {
                    done.complete(match landed {
                        Some(ran) => ran.map(Some).map_err(|error| {
                            tilo_actions::remote::ActionCallError::from_api(&error)
                        }),
                        None => Err(ActionCallError::Unavailable {
                            reason: "the step's work was given up".to_owned(),
                        }),
                    });
                },
                move || !given_up.load(std::sync::atomic::Ordering::Acquire),
            );
        }
        Err(error) => done.complete(Err(tilo_actions::remote::ActionCallError::from_api(&error))),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use tilo_actions::remote::{ActionCallError, Completer, PendingPoll, pending};
    use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
    use tilo_service::{Service, Services, Started};

    use super::{ServiceStep, invoke_service_step};

    type Owed = Completer<Result<ActionOutput, ApiError>>;

    /// A service whose one action answers once what it waits for happened: it keeps the answer
    /// it owes, and the device it was asked from.
    struct Waits {
        owed: Rc<RefCell<Vec<Owed>>>,
        asked_from: Rc<RefCell<Vec<String>>>,
    }

    /// Any declared action stands in for the one that waits.
    fn resource() -> ResourceSpec {
        tilo_resource::offer::<tilo_device_surfaces::shares::ShareEffect>(ResourceSpec::new(
            "test:waits",
            "waits",
            "Waits",
        ))
    }

    impl Service for Waits {
        fn resources(&self) -> Vec<ResourceSpec> {
            vec![resource()]
        }

        fn read(&self, _resource: &str) -> Option<serde_json::Value> {
            None
        }

        fn invoke(
            &mut self,
            _resource: &str,
            _action: &str,
            _arguments: &serde_json::Map<String, serde_json::Value>,
        ) -> Result<Started, ApiError> {
            Err(ApiError::Failed("every step names who asks it".into()))
        }

        fn invoke_for(
            &mut self,
            invoker: &tilo_actions::ActionInvoker,
            _workspace: &str,
            _resource: &str,
            _action: &str,
            _arguments: &serde_json::Map<String, serde_json::Value>,
        ) -> Result<Started, ApiError> {
            if let Some(device) = &invoker.device {
                self.asked_from.borrow_mut().push(device.id.clone());
            }
            let (owed, later) = pending();
            self.owed.borrow_mut().push(owed);
            Ok(Started::Later(later))
        }
    }

    type Answer = tilo_actions::remote::Pending<Result<Option<ActionOutput>, ActionCallError>>;

    /// Ask the service's step of `services` as the person, from `device`, stopped by `stop`.
    fn ask(services: &Rc<RefCell<Services>>, stop: &Arc<AtomicBool>, device: [u8; 32]) -> Answer {
        let (done, answer) = pending();
        let actor: tilo_actions::Actor = tilo_actions::MemberId::person("ada").into();
        invoke_service_step(
            services,
            ServiceStep {
                actor: &actor,
                device: Some(tilo_actions::InvokerDevice::certified(device, "")),
                run: None,
                address: &ActionAddress::new("test:waits", "stop"),
                arguments: &serde_json::Map::new(),
                beside: "",
                stop: Arc::clone(stop),
            },
            done,
        );
        answer
    }

    /// A step answers when what it waits for happens, not before; one its caller cancels first is
    /// given up: its service sees nobody wants the answer, stops, and the step says so.
    #[test]
    fn a_step_answers_when_its_event_arrives_and_a_cancel_before_it_gives_it_up() {
        let owed = Rc::new(RefCell::new(Vec::new()));
        let asked_from = Rc::new(RefCell::new(Vec::new()));
        let services = Rc::new(RefCell::new(Services::default()));
        services.borrow_mut().add(Box::new(Waits {
            owed: Rc::clone(&owed),
            asked_from: Rc::clone(&asked_from),
        }));

        let stop = Arc::new(AtomicBool::new(false));
        let mut answer = ask(&services, &stop, [7; 32]);
        assert_eq!(
            answer.poll_ready(),
            PendingPoll::Waiting,
            "nothing happened yet"
        );
        assert_eq!(
            *asked_from.borrow(),
            [hex::encode([7; 32])],
            "the service hears whence"
        );
        let event = owed
            .borrow_mut()
            .pop()
            .expect("the service owes the answer");
        assert!(!event.is_abandoned(), "its caller still wants it");
        event.complete(Ok(ActionOutput {
            value: Some(serde_json::json!({"window": "1"})),
            resources: Vec::new(),
        }));
        match answer.poll_ready() {
            PendingPoll::Ready(Ok(Some(output))) => {
                assert_eq!(output.value, Some(serde_json::json!({"window": "1"})));
            }
            other => panic!("the step answers what its event brought: {other:?}"),
        }

        let stop = Arc::new(AtomicBool::new(false));
        let mut answer = ask(&services, &stop, [8; 32]);
        let event = owed
            .borrow_mut()
            .pop()
            .expect("the service owes the answer");
        stop.store(true, Ordering::Release);
        assert!(event.is_abandoned(), "the service sees its caller went");
        drop(event);
        assert!(
            matches!(
                answer.poll_ready(),
                PendingPoll::Ready(Err(ActionCallError::Unavailable { .. }))
            ),
            "the step answers it was given up"
        );
    }
}
