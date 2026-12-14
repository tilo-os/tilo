//! An app's own call that waits for its person's yes, kept as its asked record.
//!
//! An app calls its own actions as the person using it: the Browser raises each prompt a page
//! waits on (a site asking for the camera, a download, a sign-in) as its own call of a page
//! action, which asks first. Nothing on the app's screen answers it: on a device whose workspaces
//! keep asked records ([`tilo_workspace_service::workspaces::Workspaces::asked_store`]), the call is kept as its
//! asked `tilo.invocations` record. A question on a device-local resource waits only in memory
//! on the device owning it, including the details shown to the person. The person answers
//! with `<record>#resolve`. Their approval hands the same call
//! back here, carrying it, and it is admitted again on the connection that made it, as the person
//! the connection was admitted for. A decline ends it cancelled, nothing of it run, and so does
//! a withdraw: the app's own cancel of the call, or the store's.
//!
//! Nothing is pushed to an app: it follows its call (`Observe`), and that answer waits here until
//! the call moves. A call that is admitted again is followed where it runs from then on.
//!
//! A host that keeps no asked records (no shell link, so not the device's daemon) answers the
//! call refused for want of the person's yes, as before.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use tilo_person_services::PersonServices;

use tilo_actions::remote::asked::{
    AskedBy, AskedDispatch, AskedFacts, AskedRecords, PressPoint, PressRect, Pressed, RecordRef,
};
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, InvocationReceipt, InvocationState,
    InvokeRequest, ReceiptStatus, RemoteActionMessage,
};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_lock::MutexRecover as _;

use super::AppBrokerState;
use super::action_provider::ConnectionActionProvider;

/// The name the asked store knows this broker's dispatch of apps' calls by.
const DISPATCH: &str = "apps";

/// How many calls that ended here are kept for their app to read how they ended.
const ENDED_KEPT: usize = 256;

/// What the app's cancel of a call that waits says on its record.
const NO_LONGER_ASKED: &str = "The app no longer asks";

/// A call kept here: who made it, on which app's connection, and how it stands.
struct Kept {
    app: String,
    /// Only the asking window can still act on a question about a device-local resource.
    local_peer: Option<u64>,
    caller: Caller,
    state: InvocationState,
    /// While it waits: the connection's provider an approve sends it again through, and its
    /// record.
    waiting: Option<(ConnectionActionProvider, RecordRef)>,
    /// Only a page approval in flight has this fence. A withdrawal raises it before the
    /// provider can deliver the call, even while its admission is still being written.
    admitting: Option<Arc<AtomicBool>>,
    /// The follows of it that wait for it to move.
    watching: Vec<tokio::sync::oneshot::Sender<()>>,
}

#[derive(Default)]
struct Calls {
    by_id: HashMap<InvocationId, Kept>,
    /// The calls that ended here, oldest first, so only the last [`ENDED_KEPT`] are kept.
    ended: VecDeque<InvocationId>,
}

impl Calls {
    /// The call `invocation` moved: it ends at `state`, or, with none, it left for the dispatch
    /// that runs it. Whoever follows it reads it again. What it waited with; `None`, and nothing
    /// changed, for a call that waits here no more.
    fn moved(
        &mut self,
        invocation: InvocationId,
        state: Option<InvocationState>,
    ) -> Option<(ConnectionActionProvider, RecordRef)> {
        let kept = self.by_id.get_mut(&invocation)?;
        let waiting = kept.waiting.take()?;
        for watcher in kept.watching.drain(..) {
            let _ = watcher.send(());
        }
        match state {
            Some(state) => {
                kept.state = state;
                self.ended.push_back(invocation);
                while self.ended.len() > ENDED_KEPT {
                    if let Some(oldest) = self.ended.pop_front() {
                        self.by_id.remove(&oldest);
                    }
                }
            }
            None => {
                self.by_id.remove(&invocation);
            }
        }
        Some(waiting)
    }
}

/// The workspace's usual questions (including notifications), and the underlying store that
/// also holds questions about resources which live on this device alone.
type Records = (
    Arc<dyn AskedRecords>,
    Arc<tilo_remote_actions::asked::AskedStore>,
);

/// The asked records of the apps' calls kept here, and the calls kept in them.
pub(super) struct AppAsks {
    /// The records and their store, once the device's workspaces keep one.
    records: OnceLock<Records>,
    calls: Mutex<Calls>,
    /// Where the person pressed each call that is being written as its asked record: what the
    /// store reads back while it writes it ([`AskedDispatch::pressed`]), and keeps with it.
    pressing: Mutex<HashMap<InvocationId, Pressed>>,
}

impl AppAsks {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            records: OnceLock::new(),
            calls: Mutex::default(),
            pressing: Mutex::default(),
        })
    }

    /// Where calls are kept: the store of the device's workspaces, as the shell's services
    /// reach them. `None` on a host that keeps none.
    fn records(self: &Arc<Self>, state: &AppBrokerState) -> Option<&Records> {
        if let Some(records) = self.records.get() {
            return Some(records);
        }
        let workspaces = &state.services.shell.as_ref()?.workspaces;
        let store = workspaces.asked_store()?;
        let dispatch: Weak<dyn AskedDispatch> = Arc::downgrade(self) as Weak<dyn AskedDispatch>;
        let records = PersonServices::of(workspaces).told(store.for_dispatch(DISPATCH, dispatch));
        Some(self.records.get_or_init(|| (records, store)))
    }

    /// Keep a page's observer on the same call while the provider admits the approval.
    /// Releasing it earlier lets a follow see a missing invocation while the admission is
    /// still being journaled, which the page correctly treats as a denial.
    fn admit_page(
        self: &Arc<Self>,
        provider: ConnectionActionProvider,
        caller: Caller,
        request: InvokeRequest,
    ) -> Result<(), ActionCallError> {
        let invocation = request.invocation;
        {
            let mut calls = self.calls.lock_recover();
            let kept = calls
                .by_id
                .get_mut(&invocation)
                .filter(|kept| kept.waiting.is_some() && kept.admitting.is_none())
                .ok_or_else(not_waiting)?;
            kept.admitting = Some(Arc::new(AtomicBool::new(false)));
            kept.state =
                InvocationState::new(invocation, InvocationUpdate::Accepted { invocation });
            drop(calls);
        }
        let asks = Arc::clone(self);
        let admission = provider.invoke(&caller, request);
        admission.then(move |answer| {
            let accepted = matches!(
                &answer,
                Some(Ok(InvocationReceipt {
                    status: ReceiptStatus::Accepted,
                    ..
                }))
            );
            // Only an admitted invocation has an observable provider. A rejection or a
            // dropped admission ends the original question without approving the page.
            let refused = match answer {
                Some(Ok(InvocationReceipt {
                    status:
                        ReceiptStatus::Accepted
                        | ReceiptStatus::Completed { .. }
                        | ReceiptStatus::Failed { .. }
                        | ReceiptStatus::Cancelled { .. },
                    ..
                })) => None,
                _ => Some(cancelled(invocation, NO_LONGER_ASKED)),
            };
            let transferred = asks
                .calls
                .lock_recover()
                .moved(invocation, refused)
                .is_some();
            if !transferred && accepted {
                // The page went away before the provider had a handle to cancel.
                provider.cancel(&caller, &invocation).then(|_| {});
            }
        });
        Ok(())
    }

    /// A page can withdraw during admission too, after its card has left the asked store.
    fn withdraw(&self, invocation: InvocationId, at: &RecordRef) {
        if let Some((_, store)) = self.records.get() {
            store.withdraw(at, NO_LONGER_ASKED);
        }
        let mut calls = self.calls.lock_recover();
        if let Some(kept) = calls.by_id.get(&invocation)
            && kept.local_peer.is_some()
            && kept.waiting.is_some()
        {
            if let Some(fence) = &kept.admitting {
                fence.store(true, Ordering::Release);
            }
            calls.moved(invocation, Some(cancelled(invocation, NO_LONGER_ASKED)));
        }
    }
}

/// A question an app raises on one of its own resources follows that resource's readers.
fn asked_here(app: &str, request: &InvokeRequest, facts: &AskedFacts) -> bool {
    let provider = &request.target.provider;
    let own = provider == tilo_actions::remote::OWN_PROVIDER
        || tilo_actions::remote::application_provider(provider)
            .is_some_and(|(_, target)| target == app);
    own && on_this_device(app, &facts.kind)
}

/// Whether the installed surface keeps this kind on its device. If the package is still
/// being loaded, a page window must still keep its prompts local.
pub(super) fn on_this_device(app: &str, kind: &str) -> bool {
    collab_types::app_surface::Surfaces::process()
        .kept_on_device(app, kind)
        .unwrap_or_else(|| {
            (kind == "Page" || kind.ends_with(".Page"))
                && tilo_desktop_model::window_share::page_window(app)
        })
}

/// How `invocation` ends without running: `message` says why.
fn cancelled(invocation: InvocationId, message: &str) -> InvocationState {
    InvocationState::new(
        invocation,
        InvocationUpdate::Cancelled {
            invocation,
            message: Some(message.to_owned()),
        },
    )
}

/// Whether `answer` refused its call for want of the person's yes: what is kept as its asked
/// record ([`AppBrokerState::keep_app_ask`]).
pub(super) fn waits_for_yes(answer: &RemoteActionMessage) -> bool {
    matches!(
        answer,
        RemoteActionMessage::Receipt(InvocationReceipt {
            status: ReceiptStatus::Rejected {
                error: ActionCallError::ConfirmationRequired(_),
            },
            ..
        })
    )
}

impl AppBrokerState {
    /// A page acting on its own approved prompt shares cancellation with that question.
    /// Direct actions and calls approved by a different dispatch have no such entry.
    pub(super) fn page_approval_fence(
        &self,
        peer: u64,
        invocation: &InvocationId,
    ) -> Option<Arc<AtomicBool>> {
        self.app_asks
            .get()?
            .calls
            .lock_recover()
            .by_id
            .get(invocation)
            .filter(|kept| kept.local_peer == Some(peer))
            .and_then(|kept| kept.admitting.clone())
    }

    /// The connection that sent a page question must itself publish the action at this
    /// address. A second window of the same app cannot put a question on its sibling's page.
    fn page_publisher(
        &self,
        peer: u64,
        app: &str,
        workspace: &str,
        request: &InvokeRequest,
    ) -> bool {
        let target = &request.target.address;
        self.publishers.surfaces.lock().is_ok_and(|surfaces| {
            surfaces.get(&peer).is_some_and(|surface| {
                surface.live
                    && surface.app_id == app
                    && surface.route.cluster_id == workspace
                    && surface
                        .current_resource(&target.resource, &target.action)
                        .is_some()
            })
        })
    }

    /// Place a question at the verified window of the page, the control or point that
    /// asked it, or the view serving its parent call.
    fn question_placement(
        &self,
        peer: u64,
        app: &str,
        request: &InvokeRequest,
        pressed: Option<(u64, Option<PressPoint>, Option<PressRect>)>,
        question_window: Option<u64>,
    ) -> Option<Pressed> {
        let device = self
            .services
            .shell
            .as_ref()?
            .workspaces
            .device_cert()
            .device_public_key;
        let in_window = |window: u64, at, control| Pressed {
            device: hex::encode(device),
            app: app.to_owned(),
            instance: window.to_string(),
            resource: request.target.address.resource.clone(),
            at,
            control,
        };
        // The daemon's launch ticket can name the first window of this process. The
        // seat has identified the particular connection asking. Only a press proved
        // for that very window supplies a point or the bounds of a control.
        if let Some(window) = question_window {
            return Some(match pressed {
                Some((at_window, at, control)) if window == at_window => {
                    in_window(window, at, control)
                }
                _ => in_window(window, None, None),
            });
        }
        match pressed {
            Some((window, at, control)) => Some(in_window(window, at, control)),
            None => self.parent_view(peer, &device, request).or_else(|| {
                self.window_of_peer(peer)
                    .map(|window| in_window(window, None, None))
            }),
        }
    }

    /// Keep `request`, which `caller` made on the connection of `app` and which `first`
    /// refused for want of the person's yes, as its asked record: answered waiting in it, and
    /// sent again through `provider` once the person approves. `pressed` is the window of this
    /// device the person pressed the call in, by its tab id, where in it, and the control the
    /// press answered, when their press there made it: the question stands at that press. Any
    /// other answer, a call that carries an approve already, and a host that keeps no asked
    /// records, answer `first`.
    pub(super) fn keep_app_ask(
        &self,
        (provider, app): (&ConnectionActionProvider, &str),
        caller: &Caller,
        request: &InvokeRequest,
        pressed: Option<(u64, Option<PressPoint>, Option<PressRect>)>,
        question_window: Option<u64>,
        first: RemoteActionMessage,
    ) -> RemoteActionMessage {
        let RemoteActionMessage::Receipt(InvocationReceipt {
            status:
                ReceiptStatus::Rejected {
                    error: ActionCallError::ConfirmationRequired(facts),
                },
            ..
        }) = &first
        else {
            return first;
        };
        if request.approval().is_some() {
            return first;
        }
        let Some(workspace) = caller.workspace().map(str::to_owned) else {
            return first;
        };
        let asks = self.app_asks.get_or_init(AppAsks::new);
        let Some((records, store)) = asks.records(self) else {
            return first;
        };
        let mut facts: AskedFacts = facts.as_ref().clone();
        // Who asks is the app whose code made the call, as the person using it, by its name.
        if matches!(facts.by, AskedBy::Device(_)) {
            facts.by = AskedBy::App {
                app: app.to_owned(),
                title: self.app_title(app),
                author: None,
            };
        }
        let invocation = request.invocation;
        let local = asked_here(app, request, &facts);
        if local
            && tilo_desktop_model::window_share::page_window(app)
            && !self.page_publisher(provider.own_peer, app, &workspace, request)
        {
            // The confirmation includes the requested page's title, so never return that
            // confirmation to a different page either.
            return RemoteActionMessage::Receipt(InvocationReceipt {
                invocation,
                status: ReceiptStatus::Rejected {
                    error: ActionCallError::UnknownAction,
                },
            });
        }
        if let Some(stands) = self.question_placement(
            provider.own_peer,
            app,
            request,
            pressed,
            question_window.filter(|_| local),
        ) {
            asks.pressing.lock_recover().insert(invocation, stands);
        }
        // Telling a question to the person's other devices would copy the page title even
        // if every argument were withheld. The window still shows the full confirmation.
        let written = if local {
            // A launchable action can ask before delivery reaches final admission. A tracked
            // call needs the same privacy while the person decides, including on decline.
            if let Some(tracked) = self.invocations.get() {
                tracked.keep_on_device(&workspace, &invocation);
            }
            store.ask_here(DISPATCH, &workspace, caller, request, &facts)
        } else {
            records.write_asked(&workspace, caller, request, &facts)
        };
        asks.pressing.lock_recover().remove(&invocation);
        let status = match written {
            Ok(record) => {
                let state = InvocationState::new(invocation, record.waiting(invocation));
                let status = state.receipt().status;
                asks.calls.lock_recover().by_id.insert(
                    invocation,
                    Kept {
                        app: app.to_owned(),
                        local_peer: local.then_some(provider.own_peer),
                        caller: caller.clone(),
                        state,
                        waiting: Some((provider.clone(), record)),
                        admitting: None,
                        watching: Vec::new(),
                    },
                );
                status
            }
            Err(why) => ReceiptStatus::Rejected {
                error: ActionCallError::Refused {
                    reason: format!(
                        "it waits for its person's yes, and could not be kept for them to \
                         answer: {why}"
                    ),
                },
            },
        };
        RemoteActionMessage::Receipt(InvocationReceipt { invocation, status })
    }

    /// A closing window normally withdraws its own questions. If its connection disappears
    /// first, the device must also take down the cards that only this window could answer.
    pub(super) fn withdraw_local_questions(&self, peer: u64) {
        let Some(asks) = self.app_asks.get() else {
            return;
        };
        // Withdrawing notifies this dispatch, which takes the calls lock again.
        let waiting: Vec<_> = asks
            .calls
            .lock_recover()
            .by_id
            .iter()
            .filter(|(_, call)| call.local_peer == Some(peer))
            .filter_map(|(id, call)| call.waiting.as_ref().map(|(_, at)| (*id, at.clone())))
            .collect();
        for (id, at) in waiting {
            asks.withdraw(id, &at);
        }
    }

    /// Where `request`, which connection `peer`'s app makes for an invocation delivered to it,
    /// waits for its person: over the window that connection is on `device` (its key), as a
    /// question a press there asked, on the resource the delivered invocation acts on. `None`
    /// for a call that continues no invocation delivered there, or a connection that is no
    /// window.
    pub(super) fn parent_view(
        &self,
        peer: u64,
        device: &[u8; 32],
        request: &InvokeRequest,
    ) -> Option<Pressed> {
        let parent = request.on_behalf_of?;
        let window = self.window_of_peer(peer)?;
        let original = self
            .pending_invocations
            .lock()
            .ok()?
            .values()
            .find(|pending| pending.peer_id == peer && pending.update.invocation() == parent)?
            .original
            .clone()?;
        let (app, resource) = original.acts_on();
        Some(Pressed {
            device: hex::encode(device),
            app: app.to_owned(),
            instance: window.to_string(),
            resource: resource.to_owned(),
            at: None,
            control: None,
        })
    }

    /// The name the person knows app `app` by: its installed manifest's, else the name the
    /// session's apps give it, else its id in words. Never the id: a question titled
    /// `so.tilo.contacts` names nothing a person knows, and an installed app whose catalogue
    /// entry names it by its id (a tilolang app's) has no name of its own there.
    pub(super) fn app_title(&self, app: &str) -> String {
        self.services
            .launcher
            .as_ref()
            .and_then(|launcher| launcher.applications_for(app).into_iter().next())
            .map(|installed| installed.display_name)
            .filter(|name| !name.trim().is_empty() && name != app)
            .unwrap_or_else(|| {
                let language = settings_store::appearance::preferred_language();
                collab_types::history::authors::app_name(
                    app,
                    language.as_deref().unwrap_or("en-US"),
                )
            })
    }

    /// Answer `message` of app `app`'s connection, made as `caller`, when it follows or cancels
    /// a call of theirs kept here: a follow is answered once the call moves, or as it stands
    /// after the wait it names; a cancel of a call that waits withdraws its record. `None` for
    /// anything else, which the dispatch answers.
    pub(super) fn answer_kept_app_call(
        &self,
        peer: u64,
        app: &str,
        caller: &Caller,
        message: &RemoteActionMessage,
    ) -> Option<super::wire::Answer<RemoteActionMessage>> {
        let asks = self.app_asks.get()?;
        // A press asks as the person through this app. Their later follow or withdrawal
        // carries no press, and must still come from the very same page connection.
        let ours = |kept: &Kept| {
            kept.app == app
                && match kept.local_peer {
                    Some(owner) => owner == peer && caller.follows(&kept.caller),
                    None => kept.caller == *caller,
                }
        };
        match message {
            RemoteActionMessage::Observe {
                correlation,
                invocation,
                wait_ms,
                ..
            } => {
                let (correlation, invocation) = (*correlation, *invocation);
                let mut calls = asks.calls.lock_recover();
                let kept = calls.by_id.get_mut(&invocation).filter(|kept| ours(kept))?;
                let answer = move |state: InvocationState| RemoteActionMessage::Update {
                    invocation,
                    state: Some(state),
                    correlation: (correlation != 0).then_some(correlation),
                };
                let wait = (*wait_ms).filter(|_| kept.waiting.is_some()).map(|wait| {
                    std::time::Duration::from_millis(u64::from(wait))
                        .min(tilo_actions::remote::MAX_REMOTE_WAIT)
                });
                let Some(wait) = wait else {
                    return Some(Box::pin(std::future::ready(Ok(answer(kept.state.clone())))));
                };
                let (moved, goes_on) = tokio::sync::oneshot::channel();
                kept.watching.push(moved);
                drop(calls);
                let asks = Arc::clone(asks);
                Some(Box::pin(async move {
                    let _ = tokio::time::timeout(wait, goes_on).await;
                    // Admitted again, it is no longer read here: it goes on where it runs.
                    let state = asks
                        .calls
                        .lock_recover()
                        .by_id
                        .get(&invocation)
                        .map_or_else(
                            || {
                                InvocationState::new(
                                    invocation,
                                    InvocationUpdate::Accepted { invocation },
                                )
                            },
                            |kept| kept.state.clone(),
                        );
                    Ok(answer(state))
                }))
            }
            RemoteActionMessage::Cancel { invocation } => {
                let at = asks
                    .calls
                    .lock_recover()
                    .by_id
                    .get(invocation)
                    .filter(|kept| ours(kept))?
                    .waiting
                    .as_ref()
                    .map(|(_, at)| at.clone());
                // The store ends the call cancelled through this dispatch's withdrawn.
                if let Some(at) = at {
                    asks.withdraw(*invocation, &at);
                }
                Some(Box::pin(std::future::ready(Ok(
                    RemoteActionMessage::CancelResponse {
                        invocation: *invocation,
                        result: Ok(()),
                    },
                ))))
            }
            _ => None,
        }
    }
}

/// What a call that no longer waits here is refused another answer with.
fn not_waiting() -> ActionCallError {
    ActionCallError::Refused {
        reason: "The call no longer waits for this answer".into(),
    }
}

impl AskedDispatch for AppAsks {
    fn context(&self, _: InvocationId) -> serde_json::Value {
        // The connection that made it is what sends it again: once it is gone, nothing here
        // admits it, after a restart included.
        serde_json::Value::Null
    }

    fn pressed(&self, invocation: InvocationId) -> Option<Pressed> {
        self.pressing.lock_recover().get(&invocation).cloned()
    }

    fn readmit(
        &self,
        _: &Caller,
        request: InvokeRequest,
        _: &serde_json::Value,
    ) -> Result<(), ActionCallError> {
        let invocation = request.invocation;
        let (caller, page) = {
            let calls = self.calls.lock_recover();
            let kept = calls.by_id.get(&invocation).ok_or_else(not_waiting)?;
            let page = kept.local_peer.and_then(|peer| {
                let (provider, at) = kept.waiting.as_ref()?;
                tilo_desktop_model::window_share::page_window(&kept.app).then(|| {
                    (
                        provider.clone(),
                        peer,
                        kept.app.clone(),
                        at.workspace.clone(),
                    )
                })
            });
            let caller = kept.caller.clone();
            drop(calls);
            (caller, page)
        };
        // The engine may have gone while the card was open. Never let an approval launch a
        // replacement or fall through to another window that happened to become active.
        if let Some((provider, peer, app, workspace)) = page {
            if provider
                .state
                .ready_delivery(&app, &workspace, None, &request.target.address)
                .is_none_or(|(publisher, _)| publisher != peer)
            {
                self.withdrawn(&caller, invocation, NO_LONGER_ASKED);
                return Err(not_waiting());
            }
            let asks = provider
                .state
                .app_asks
                .get()
                .cloned()
                .ok_or_else(not_waiting)?;
            return asks.admit_page(provider, caller, request);
        }
        let (provider, _) = self
            .calls
            .lock_recover()
            .moved(invocation, None)
            .ok_or_else(not_waiting)?;
        provider.invoke(&caller, request).then(move |answered| {
            if let Some(Err(error)) = answered {
                tracing::warn!(%error, ?invocation, "an app's approved call was not admitted again");
            }
        });
        Ok(())
    }

    fn declined(&self, _: &Caller, invocation: InvocationId) -> Result<(), ActionCallError> {
        self.calls.lock_recover().moved(
            invocation,
            Some(cancelled(invocation, tilo_actions::remote::asked::DECLINED)),
        );
        Ok(())
    }

    fn withdrawn(&self, _: &Caller, invocation: InvocationId, message: &str) {
        self.calls
            .lock_recover()
            .moved(invocation, Some(cancelled(invocation, message)));
    }
}
