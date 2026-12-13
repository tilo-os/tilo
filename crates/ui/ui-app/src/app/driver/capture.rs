//! What a framework app's host reads of an app shown by the driver: the record its window shows,
//! calls made within a caller's context (an agent's run), the jobs they start and how they end,
//! and the items a collection leaves past its page.

#[cfg(feature = "model")]
use tilo_actions::{ActionAddress, ApiError, InvocationId, InvocationUpdate};

use super::Driver;
#[cfg(feature = "model")]
use tilo_ui_base::widget::ResourceOperationStart;

impl Driver {
    /// The record the hosted component shows now: the one it was launched on, or one it opened in
    /// that one's place.
    #[cfg(feature = "model")]
    #[must_use]
    pub fn component_checkout(&self) -> Option<&crate::resource::DocumentCheckout> {
        None
    }

    /// [`Self::invoke_action`] as the person at the surface within `ambient`, the context a
    /// caller's connection gives every invocation it makes (an agent's run, its purpose): what
    /// the action changes is recorded with it.
    ///
    /// # Errors
    /// As [`Self::invoke_action`].
    #[cfg(feature = "model")]
    pub fn invoke_action_within(
        &mut self,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        approval: Option<&tilo_actions::remote::asked::Approval>,
        ambient: &tilo_actions::ActionContext,
    ) -> Result<ResourceOperationStart, ApiError> {
        let actor = tilo_actions::Actor::Member(self.app.local_author.clone());
        let argument = format!(
            "{}{}",
            tilo_actions::ARGUMENTS_JSON_PREFIX,
            serde_json::Value::Object(arguments.clone())
        );
        let started = self.decided(|driver| {
            driver.app.invoke_resource_action(
                crate::app_core::ResourceInvocation::new(address, &actor)
                    .argument(Some(&argument))
                    .approval(approval)
                    .ambient_context(Some(ambient)),
            )
        });
        self.run_frame();
        started
    }

    #[cfg(feature = "model")]
    pub(super) fn start_job_within(
        &mut self,
        invoker: Option<tilo_actions::ActionInvoker>,
        ambient: Option<&tilo_actions::ActionContext>,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        approval: Option<&tilo_actions::remote::asked::Approval>,
        instance: Option<crate::application::InstanceId>,
    ) -> Result<(InvocationId, ResourceOperationStart), ApiError> {
        self.decided(|driver| {
            driver.start_job_once(
                invoker.clone(),
                ambient,
                address,
                arguments,
                approval,
                instance,
            )
        })
    }

    #[cfg(feature = "model")]
    #[allow(
        clippy::too_many_lines,
        reason = "the admission, the delivered call and its answer are one host call"
    )]
    fn start_job_once(
        &mut self,
        invoker: Option<tilo_actions::ActionInvoker>,
        ambient: Option<&tilo_actions::ActionContext>,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        approval: Option<&tilo_actions::remote::asked::Approval>,
        instance: Option<crate::application::InstanceId>,
    ) -> Result<(InvocationId, ResourceOperationStart), ApiError> {
        let resources = match instance {
            Some(instance) => {
                let scoped = self
                    .bound_resources_of(Some(instance), Some(&address.resource))
                    .unwrap_or_default();
                if scoped.is_empty() {
                    self.resources()
                } else {
                    scoped
                }
            }
            None => self.resources(),
        };
        let spec = tilo_actions::api::resolve(&resources, address);
        let policy = spec.map(|spec| spec.confirmation_for_json(arguments));
        // A call that asks first and comes without the person's approve is refused for it before
        // anything else is said of it; the approve answers whatever the action asks, as the
        // broker takes the call sent again with it.
        if approval.is_none()
            && policy.is_some_and(|policy| policy != tilo_actions::ConfirmationPolicy::None)
        {
            return Err(ApiError::ConfirmationRequired);
        }
        let (actor, context) = match invoker {
            Some(invoker) => (
                invoker.acting.by.clone(),
                Some(ambient.cloned().unwrap_or_default().with_invoker(invoker)),
            ),
            None => (
                tilo_actions::Actor::Member(self.app.local_author.clone()),
                ambient.cloned(),
            ),
        };
        // The handler reads the person's yes from the call it runs, as the host that admitted
        // it sets it.
        let context = match approval {
            Some(approval) => {
                let mut context = context.unwrap_or_default();
                context.approval = Some(approval.clone());
                Some(context)
            }
            None => context,
        };
        let _ = (spec, &self.app.local_author);
        let approved = approval
            .cloned()
            .map(tilo_actions::remote::Confirmation::Asked);
        let admitted = tilo_actions::api::admit(&resources, address, arguments, approved.as_ref());
        // An action the window's member may not take is left out of what it publishes, or listed
        // to it as not allowed; either way the caller is told their permissions refuse it, saying
        // why, as the workspace's API says it, and an action nothing publishes stays unknown.
        admitted?;
        // The broker answers a call of an action published to run on (a job, a stream) as
        // accepted once it admitted it: whatever the app answers after is the job's end, however
        // soon it comes.
        let job = tilo_actions::api::resolve(&resources, address).is_some_and(|spec| {
            !matches!(
                spec.contract.execution,
                tilo_actions::ExecutionMode::Immediate
            )
        });
        let invocation = self.deliver_call(
            &address.resource,
            &address.action,
            &serde_json::Value::Object(arguments.clone()),
            actor,
            context,
        );
        if job {
            // A call that ended the moment it was delivered started no job: its caller hears
            // what refused it now, as one refused before it started does, rather than a progress
            // that lasts no longer than the call.
            match self.job_end(invocation) {
                Some(InvocationUpdate::Failed { error, .. }) if error.code == "unknown_action" => {
                    return Err(instance.map_or_else(
                        || super::jobs::failure_refusal(address, error),
                        |instance| self.unoffered(address, instance),
                    ));
                }
                Some(InvocationUpdate::Failed { error, .. }) => {
                    return Err(super::jobs::failure_refusal(address, error));
                }
                Some(InvocationUpdate::Cancelled { message, .. }) => {
                    return Err(ApiError::Failed(
                        message.unwrap_or_else(|| "cancelled".to_owned()),
                    ));
                }
                _ => return Ok((invocation, ResourceOperationStart::Accepted)),
            }
        }
        let started = match self.job_end(invocation) {
            Some(InvocationUpdate::Succeeded { output, .. }) => {
                ResourceOperationStart::Completed(output)
            }
            Some(InvocationUpdate::Failed { error, .. }) if error.code == "unknown_action" => {
                return Err(instance.map_or_else(
                    || super::jobs::failure_refusal(address, error),
                    |instance| self.unoffered(address, instance),
                ));
            }
            Some(InvocationUpdate::Failed { error, .. }) => {
                return Err(super::jobs::failure_refusal(address, error));
            }
            Some(InvocationUpdate::Cancelled { message, .. }) => {
                return Err(ApiError::Failed(
                    message.unwrap_or_else(|| "cancelled".to_owned()),
                ));
            }
            _ => ResourceOperationStart::Accepted,
        };
        Ok((invocation, started))
    }

    #[cfg(feature = "model")]
    fn unoffered(
        &self,
        address: &ActionAddress,
        _instance: crate::application::InstanceId,
    ) -> ApiError {
        ApiError::Unknown(address.clone())
    }

    /// Run frames as an idle window does until the job `invocation` ended or `timeout` passed on
    /// the current [`tilo_process_services::background::Background`]'s clock: what it ended as, `None` while it
    /// still runs.
    #[cfg(feature = "model")]
    pub fn await_job(
        &mut self,
        invocation: InvocationId,
        timeout: tilo_process_services::time::Duration,
    ) -> Option<InvocationUpdate> {
        self.wait_until(timeout, |driver| driver.job_end(invocation).is_some());
        self.job_end(invocation)
    }

    /// What the job `invocation` ended as, if it has.
    #[cfg(feature = "model")]
    fn job_end(&self, invocation: InvocationId) -> Option<InvocationUpdate> {
        self.call_updates(invocation)
            .into_iter()
            .find(InvocationUpdate::is_terminal)
    }

    /// Take up everything the app's widgets read, also what was written where no pass would take
    /// it up until something else asked for one (local state a test or a host set from outside):
    /// the model is synchronized now, as a hosted worker's pump synchronizes it when told to, and
    /// the frame that shows it follows. The sync does not advance the widgets' update — the frame's
    /// own pump does that, once — so a frame nothing else moved stays quiet. What a capture, an
    /// audit or a settled test reads is then never a stale snapshot.
    pub fn refresh_model(&mut self) {
        let _ = self.app.sync_model(true);
        self.run_frame();
    }
}
