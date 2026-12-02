//! What an application asks on its own connection: who it is decided as.
//!
//! A request the app makes while running an invocation the broker delivered
//! to it (`on_behalf_of`) continues that invocation: an edit its effect
//! submits, or another app's published action its effect calls. It is
//! decided as that invocation's caller (the person at one of the host's own
//! apis: the palette, search, a Shortcut, the control socket; an agent; or
//! another member), by their own grants, and admitted under the ownership the
//! broker kept for them, so the child's history names them and their undo
//! takes it back. The app's own identity adds nothing, and its own grants
//! are not used. It reaches no further than that invocation was admitted
//! to ([`tilo_action_policy::Reach`]): a reading invocation's edit, say, is
//! put to the person as its own request first.
//!
//! An invocation the app made of its own action through this same api is a
//! press of the person's when their own press reached one of its windows
//! ([`AppBrokerState::pressed_app_call`]): a request continuing it is decided
//! as that person's, like any invocation they asked for. With no press behind
//! it, it speaks for the app, not for the person: a request continuing it is
//! decided as the app's own, as if it named no invocation. A call of another
//! app's action the window's code makes for the person's press is theirs the
//! same way, and uses that press up.
//!
//! Opening an application (another app by its workspace `open`
//! (`ApplicationLaunch`), a resource in its app (`application:<workspace>:<app>`
//! `open`), or an installed app through the published-application launch the
//! Store uses) is no one's just because the app sent it. It is decided as
//! the caller of the invocation it continues, as above, or as the person
//! using the app, when the call names the input serial the compositor issued
//! to one of its windows with the person's own press (a click, a key or a tap,
//! never input an agent or a remote member sends through the shared device),
//! which this open uses up; else it is refused.

use tilo_actions::remote::{
    APPLICATION_OPEN_ACTION, APPLICATION_RESOURCE_PREFIX, ActionCallError, Caller,
    InvocationReceipt, InvokeRequest, ReceiptStatus, RemoteActionMessage, application_provider,
};

use super::{AppBrokerState, InvocationCaller};

/// What lets an application's connection open an application.
pub(super) enum OpenAuthority {
    /// The running invocation the open continues.
    Invocation(Box<Continued>),
    /// The person's own press in one of the app's windows, now used up.
    Press,
}

/// The running invocation a request continues: decided as its caller, with
/// that invocation's own ownership.
pub(super) struct Continued {
    caller: Caller,
    original: Option<std::sync::Arc<super::OriginalInvocationData>>,
}

/// Who an app's request is decided as, and the ownership it is admitted
/// under when that is not the app's connection's own.
pub(super) type RequestCaller = (Caller, Option<InvocationCaller>);

/// What a request names as the invocation it continues.
pub(super) enum Continuing {
    /// Someone else's invocation, delivered to this connection and still
    /// running: the request is decided as its caller, under its ownership.
    Invocation(Box<Continued>),
    /// An invocation the app made of its own action through its own api:
    /// nobody's authority but the app's.
    OwnApi,
}

impl AppBrokerState {
    /// Who application `app_id`'s `message` on connection `peer_id` is
    /// decided as, and the ownership it is admitted under, when it opens an
    /// application or continues an invocation; `None` for a request the
    /// app's own api decides. `person` is who admitted the connection.
    pub(super) async fn app_request_caller(
        &self,
        peer_id: u64,
        app_id: &str,
        person: &Caller,
        message: &RemoteActionMessage,
        press: Option<u32>,
    ) -> Option<Result<RequestCaller, Box<RemoteActionMessage>>> {
        if let RemoteActionMessage::ResourceRead {
            on_behalf_of: Some(parent),
            ..
        } = message
        {
            // A read continuing an invocation is its caller's read.
            return match self.continuing(peer_id, app_id, *parent) {
                Some(Continuing::Invocation(continued)) => Some(Ok((continued.caller, None))),
                Some(Continuing::OwnApi) => None,
                None => tilo_actions::remote::refuse(message, ActionCallError::NotPermitted)
                    .map(|refused| Err(Box::new(refused))),
            };
        }
        let RemoteActionMessage::Invoke(invoke) = message else {
            return None;
        };
        let refused = || {
            Box::new(RemoteActionMessage::Receipt(InvocationReceipt {
                invocation: invoke.invocation,
                status: ReceiptStatus::Rejected {
                    error: ActionCallError::NotPermitted,
                },
            }))
        };
        if opens_application(invoke, app_id) {
            return Some(
                match self
                    .app_open_authority(peer_id, app_id, invoke.on_behalf_of, press)
                    .await
                {
                    Some(OpenAuthority::Invocation(continued)) => {
                        Ok(continued.child(invoke.invocation))
                    }
                    Some(OpenAuthority::Press) => Ok((person.clone(), None)),
                    None => {
                        tracing::info!(app = %app_id, target = ?invoke.target, "app's open with nothing behind it refused");
                        Err(refused())
                    }
                },
            );
        }
        let parent = invoke.on_behalf_of?;
        // A child is an invocation of its own: reusing the one it continues
        // (or none) would make the two one at-most-once entry.
        if invoke.invocation == parent || invoke.invocation.0.is_nil() {
            return Some(Err(refused()));
        }
        match self.continuing(peer_id, app_id, parent) {
            Some(Continuing::Invocation(continued)) => Some(Ok(continued.child(invoke.invocation))),
            Some(Continuing::OwnApi) => None,
            None => {
                tracing::info!(app = %app_id, target = ?invoke.target, "app's request continuing nothing running refused");
                Some(Err(refused()))
            }
        }
    }

    /// What `parent`, an invocation application `app_id`'s connection
    /// `peer_id` names, is: one the broker delivered to it that still runs,
    /// for someone else or for the app itself. `None` when it runs no such
    /// invocation, two share the id, or its caller no longer stands.
    pub(super) fn continuing(
        &self,
        peer_id: u64,
        app_id: &str,
        parent: tilo_actions::InvocationId,
    ) -> Option<Continuing> {
        let mut running = self
            .pending_invocations
            .lock()
            .ok()?
            .values()
            .filter(|entry| {
                entry.peer_id == peer_id
                    && entry.update.invocation() == parent
                    && !entry.update.is_terminal()
            })
            .map(|entry| entry.original.clone())
            .take(2)
            .collect::<Vec<_>>();
        let original = running.pop().filter(|_| running.is_empty())?;
        if original
            .as_ref()
            .is_some_and(|original| original.through_api_of(app_id))
        {
            return Some(Continuing::OwnApi);
        }
        self.step_caller(peer_id, parent, app_id)
            .map(|caller| Continuing::Invocation(Box::new(Continued { caller, original })))
    }

    /// Who the invocations delivered to application `app_id`'s connection `peer_id` and still
    /// running were asked by, as a call the app makes for each is decided ([`Self::continuing`]);
    /// one the app made of its own action is nobody's. `None` when one of them names nobody any
    /// more: whoever it was asked by no longer stands.
    pub(super) fn serving_callers(
        &self,
        peer_id: u64,
        app_id: &str,
    ) -> Option<Vec<tilo_actions::remote::Caller>> {
        let running: Vec<tilo_actions::InvocationId> = self
            .pending_invocations
            .lock()
            .ok()?
            .values()
            .filter(|entry| entry.peer_id == peer_id && !entry.update.is_terminal())
            .map(|entry| entry.update.invocation())
            .collect();
        let mut callers = Vec::new();
        for invocation in running {
            match self.continuing(peer_id, app_id, invocation)? {
                Continuing::Invocation(continued) => callers.push(continued.caller),
                Continuing::OwnApi => {}
            }
        }
        Some(callers)
    }

    /// What lets application `app_id`, on connection `peer_id`, open an
    /// application for `parent`, the invocation it names, if any: that
    /// invocation's caller when the broker delivered it to this connection
    /// and it is still running (unless the app invoked it itself), else the
    /// person's press in the window this connection is, which `press` names
    /// the compositor's serial of. `None` when neither is behind it.
    pub(super) async fn app_open_authority(
        &self,
        peer_id: u64,
        app_id: &str,
        parent: Option<tilo_actions::InvocationId>,
        press: Option<u32>,
    ) -> Option<OpenAuthority> {
        if let Some(authority) = self.open_authority_continuing(peer_id, app_id, parent) {
            return Some(authority);
        }
        // Only a press at this device's own screen opens an application: a press a member
        // signed on a page is for the one call they signed it for.
        self.presses
            .take(self.window_of_peer(peer_id), press)
            .await
            .then_some(OpenAuthority::Press)
    }

    /// The authority an invocation `parent` this connection still runs gives an open, if any.
    fn open_authority_continuing(
        &self,
        peer_id: u64,
        app_id: &str,
        parent: Option<tilo_actions::InvocationId>,
    ) -> Option<OpenAuthority> {
        match parent.and_then(|parent| self.continuing(peer_id, app_id, parent)) {
            Some(Continuing::Invocation(continued)) => Some(OpenAuthority::Invocation(continued)),
            Some(Continuing::OwnApi) | None => None,
        }
    }
}

impl AppBrokerState {
    /// Who pressed, when application `app_id`'s `message` is a call, naming no
    /// invocation it continues, that a person's own press in one of its windows
    /// made: its own action, or another app's the window's code calls for the
    /// press (the Assistant's sign-in asking the workspace's model providers).
    /// The serial `press` the call names is attested for the window of
    /// `peer_id` and used up here ([`Self::person_pressed`]), so one press
    /// makes one call, admitted as whoever made it. An app cannot make one by
    /// itself: its call with no attested press behind it is its own.
    pub(super) async fn pressed_app_call(
        &self,
        peer_id: u64,
        app_id: &str,
        message: &RemoteActionMessage,
        press: Option<u32>,
    ) -> Option<super::presses::Pressed> {
        let RemoteActionMessage::Invoke(invoke) = message else {
            return None;
        };
        if press.is_none() || invoke.on_behalf_of.is_some() || opens_application(invoke, app_id) {
            return None;
        }
        let call = tilo_actions::remote::press_call(&invoke.target.address, &invoke.argument);
        self.person_pressed(peer_id, press, &call).await
    }
}

impl Continued {
    /// The caller a child request `child` of this invocation is decided
    /// as, and the ownership kept for them it is admitted under.
    fn child(self, child: tilo_actions::InvocationId) -> RequestCaller {
        let Self { caller, original } = self;
        (
            caller,
            original.map(|original| original.launch_child_caller(child)),
        )
    }
}

/// Whether `invoke` opens an application: the workspace's or an app's `open`
/// of the application, or a resource's `open` in another app, which launches
/// that app on the place. An app's `open` of one of its own resources opens no
/// application and shows a place in a window of its own: it is admitted as the
/// person it runs for, as a reference is (`resources.md` §3.5), and starts the
/// window that shows the place.
fn opens_application(invoke: &InvokeRequest, calling: &str) -> bool {
    let target = &invoke.target;
    if target.address.action != APPLICATION_OPEN_ACTION {
        return false;
    }
    if target
        .address
        .resource
        .starts_with(APPLICATION_RESOURCE_PREFIX)
    {
        return true;
    }
    application_provider(&target.provider).is_some_and(|(_, app)| app != calling)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What asks `target` with no arguments.
    fn asking(target: tilo_actions::remote::RemoteActionTarget) -> InvokeRequest {
        InvokeRequest::plain(target, serde_json::Map::new())
    }

    /// An app's `open` of one of its own resources shows a place in its own window, not an
    /// application: the host admits it as the person, and the window that shows the place opens
    /// for it. Another app's place, and opening an application itself, are the app's to be given.
    #[test]
    fn an_apps_open_of_its_own_place_opens_no_application() {
        let app = "so.tilo.settings";
        let own = asking(tilo_actions::remote::application_action_target(
            "ws-1",
            app,
            "settings-root",
            APPLICATION_OPEN_ACTION,
        ));
        assert!(
            !opens_application(&own, app),
            "an app's own place is shown in a window of its own"
        );
        assert!(
            opens_application(&own, "so.tilo.notes"),
            "another app's place launches it"
        );
        let launch = asking(tilo_actions::remote::application_open_target("ws-1", app));
        assert!(
            opens_application(&launch, app),
            "the workspace's open of an app launches it"
        );
    }
}
