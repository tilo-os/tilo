//! The host side of the collaboration wire (`runtime_collab::wire`): one
//! dispatcher over its requests, with what a connection holds on each record its
//! calls named kept here by record and its subscriptions pumped onto the one
//! outgoing frame queue.

#![allow(
    clippy::future_not_send,
    reason = "connections, channels and their calls live on the broker's `LocalSet` and never cross a thread"
)]
#![allow(
    clippy::wildcard_imports,
    reason = "the wire's dispatcher is the broker's channel core seen from another transport, and uses most of it"
)]

use crate::BrokerError;
use std::cell::Cell;
use std::rc::Weak;

use runtime_collab::wire::{
    Answer as Answered, Ask, Call, Changes, ContextUpdate, Event, FRAMING, Handle, HostFrame,
    InvocationCall, LiveActivityCall, Operation, Publication, Read, Record, Reply, Report, Service,
    SettingsCall, Topic,
};
use tokio::io::{AsyncRead, AsyncWrite};

use super::*;

mod record;

/// What a subscription receives from the broker's fanout. A host worker's
/// feed ends with an error once that worker is no longer current, and a
/// native window's once its workspace or document ownership ended, checked on
/// both sides of every wait.
pub(super) struct Feed<T> {
    native_guard: Option<NativeContextReadGuard>,
    rx: mpsc::UnboundedReceiver<T>,
}

impl<T> Feed<T> {
    pub(super) fn new(rx: mpsc::UnboundedReceiver<T>) -> Self {
        Self {
            native_guard: None,
            rx,
        }
    }

    pub(super) fn with_native_guard(mut self, guard: Option<NativeContextReadGuard>) -> Self {
        self.native_guard = guard;
        self
    }

    fn check(&self) -> Result<(), BrokerError> {
        NativeContextReadGuard::check(self.native_guard.as_ref())
    }

    /// The next item, or `None` when the fanout closed.
    pub(super) async fn next(&mut self) -> Result<Option<T>, BrokerError> {
        self.check()?;
        let Some(next) = self.rx.recv().await else {
            return Ok(None);
        };
        self.check()?;
        Ok(Some(next))
    }
}

/// What a connection holds on one record its calls named.
pub(super) struct ChannelSession {
    channel: Rc<JoinedChannel>,
    /// The app's settings, opened on its first call.
    settings: RefCell<Option<Rc<super::session::AppSettings>>>,
    /// The app's live activity, opened on its first call; it ends when the
    /// app leaves the record.
    live_activity: RefCell<Option<Rc<super::session::AppLiveActivity>>>,
    /// The runs of a change of the channel's record that came before its last.
    record_runs: super::record_changes::RecordRuns,
}

impl ChannelSession {
    pub(super) fn new(channel: Rc<JoinedChannel>) -> Self {
        Self {
            channel,
            settings: RefCell::default(),
            live_activity: RefCell::default(),
            record_runs: RefCell::default(),
        }
    }

    fn settings(&self) -> Result<Rc<super::session::AppSettings>, String> {
        self.speaks_for_route().map_err(Refusal::refusal)?;
        let route = self.route();
        self.state
            .revalidate_admission(&route, &self.verified_identity)
            .map_err(Refusal::refusal)?;
        if let Some(settings) = self.settings.borrow().as_ref() {
            return Ok(Rc::clone(settings));
        }
        let settings = Rc::new(
            app_settings_capability(&self.state, &route, &self.verified_identity)
                .map_err(Refusal::refusal)?,
        );
        *self.settings.borrow_mut() = Some(Rc::clone(&settings));
        Ok(settings)
    }

    fn live_activity(&self) -> Result<Rc<super::session::AppLiveActivity>, String> {
        self.speaks_for_route().map_err(Refusal::refusal)?;
        let route = self.route();
        self.state
            .revalidate_admission(&route, &self.verified_identity)
            .map_err(Refusal::refusal)?;
        if let Some(activity) = self.live_activity.borrow().as_ref() {
            return Ok(Rc::clone(activity));
        }
        let activity = Rc::new(
            live_activity_capability(&self.state, route, self.verified_identity.clone())
                .map_err(Refusal::refusal)?,
        );
        *self.live_activity.borrow_mut() = Some(Rc::clone(&activity));
        Ok(activity)
    }

    /// Answer a call on the app's settings.
    fn settings_call(&self, call: SettingsCall) -> Answer<Reply> {
        let settings = match self.settings() {
            Ok(settings) => settings,
            Err(error) => return Box::pin(std::future::ready(Err(BrokerError::failed(error)))),
        };
        let view = |(revision, document)| Reply::Settings { revision, document };
        match call {
            SettingsCall::Read { after } => Box::pin(async move {
                settings
                    .read(after)
                    .await
                    .map(view)
                    .map_err(BrokerError::failed)
            }),
            SettingsCall::Update {
                section,
                values,
                action,
            } => Box::pin(async move {
                settings
                    .update(&section, &values, action.as_deref())
                    .await
                    .map(view)
                    .map_err(BrokerError::failed)
            }),
            SettingsCall::Display { command, origin } => Box::pin(async move {
                settings
                    .display(&command, origin)
                    .await
                    .map(Reply::Answer)
                    .map_err(BrokerError::failed)
            }),
        }
    }

    /// Answer a call on the app's live activity.
    fn live_activity_call(&self, call: LiveActivityCall) -> Answer<Reply> {
        let activity = match self.live_activity() {
            Ok(activity) => activity,
            Err(error) => return Box::pin(std::future::ready(Err(BrokerError::failed(error)))),
        };
        match call {
            LiveActivityCall::Show(shown) => Box::pin(std::future::ready(
                activity
                    .show(&shown)
                    .map(|()| Reply::Done)
                    .map_err(BrokerError::failed),
            )),
            LiveActivityCall::Controls { after } => Box::pin(async move {
                activity
                    .controls(after)
                    .await
                    .map(|(serial, controls)| Reply::Controls { serial, controls })
                    .map_err(BrokerError::failed)
            }),
        }
    }
}

/// A local-file command's answer on its way.
pub(super) type FileAnswer = std::pin::Pin<Box<dyn Future<Output = Result<Vec<u8>, BrokerError>>>>;

impl JoinedChannel {
    /// Answer a command about the person's local files, JSON both ways:
    /// external moderation or the file clipboard, told
    /// apart by their envelopes.
    pub(super) fn local_file_dispatch(
        self: Rc<Self>,
        bytes: &[u8],
        on_behalf_of: &[u8],
    ) -> Result<FileAnswer, BrokerError> {
        if external_moderation::is_envelope(bytes) {
            let receive = external_moderation::start(&self, bytes, on_behalf_of)
                .map_err(BrokerError::failed)?;
            return Ok(Box::pin(async move {
                let reply = receive
                    .await
                    .map_err(|_| {
                        BrokerError::failed("external moderation outcome unobserved".into())
                    })?
                    .map_err(BrokerError::failed)?;
                serde_json::to_vec(&reply).map_err(|error| BrokerError::failed(error.to_string()))
            }));
        }
        self.file_clipboard_dispatch(bytes, on_behalf_of)
    }
}

/// A local effect's record on its way into workspace activity.
pub(super) type Recording = std::pin::Pin<Box<dyn Future<Output = Result<(), BrokerError>>>>;

/// What the broker answers once its work is done.
pub(super) type Answer<T> = std::pin::Pin<Box<dyn Future<Output = Result<T, BrokerError>>>>;

type Answering = std::pin::Pin<Box<dyn Future<Output = Result<Vec<u8>, String>>>>;

/// Whether `message` only asks: what it is answered changes nothing the connection's later calls
/// depend on, so it may be answered on another thread, beside them.
fn asks_only(message: &tilo_actions::remote::RemoteActionMessage) -> bool {
    use tilo_actions::remote::RemoteActionMessage;
    matches!(
        message,
        RemoteActionMessage::CatalogueRequest { .. }
            | RemoteActionMessage::ShownActionsRequest { .. }
            | RemoteActionMessage::ResourceRead { .. }
            | RemoteActionMessage::ChangesRequest { .. }
            | RemoteActionMessage::ChangedRequest { .. }
            | RemoteActionMessage::SurfaceRequest { .. }
    )
}

/// What `request` asks, as the broker's slow calls name it.
fn asked_of(request: &Operation) -> &'static str {
    match request {
        Operation::Workspace { .. } => "workspace",
        Operation::Changed { .. } => "changed",
        Operation::Command {
            service: Service::Resources,
            ..
        } => "store",
        Operation::Command { .. } => "command",
        Operation::Invocation { .. } => "invocation",
        Operation::Publish { .. } => "publish",
        Operation::Subscribe { .. } => "subscribe",
        Operation::Read { .. } => "read",
        Operation::Settings { .. } => "settings",
        Operation::LiveActivity { .. } => "live activity",
        Operation::Admit { .. } => "admit",
        Operation::Answer { .. } => "answer",
        Operation::Snapshot { .. } => "snapshot",
        Operation::Watch { .. } => "watch",
        Operation::Invoke { .. } => "invoke",
        _ => "other",
    }
}

/// What `request` asks, as the broker counts the time it takes ([`super::load`]): what it asks
/// (`asked`), and for a command which one.
fn kind_of(asked: &'static str, request: &Operation) -> String {
    match request {
        Operation::Command {
            service: Service::Resources,
            body,
            ..
        } => format!("{asked} {}", super::load::store_command(body)),
        Operation::Command { service, .. } => format!("{asked} {}", super::load::variant(service)),
        _ => asked.to_owned(),
    }
}

/// How long the broker may take over a call before it says which one it was: a call still
/// unanswered is found by its id along the way.
const SLOW_CALL: std::time::Duration = std::time::Duration::from_secs(1);

impl ChannelSession {
    /// Answer a command to one of the host's services on this channel.
    fn command(
        &self,
        service: Service,
        body: &[u8],
        on_behalf_of: &[u8],
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Reply, String>>>> {
        let channel = Rc::clone(&self.channel);
        let failed = Refusal::refusal;
        let answer = match service {
            // The secret answer moves onto the wire without a copy left
            // behind. An item's use is waited for here, by the answer, and
            // never by the dispatch that started it.
            Service::BrowserServiceSession => channel
                .browser_service_session_dispatch(body)
                .map_err(failed)
                .map(|reply| -> Answering {
                    Box::pin(async move {
                        reply
                            .await
                            .map(|mut reply| std::mem::take(&mut *reply))
                            .map_err(Refusal::refusal)
                    })
                }),
            Service::Connection => runtime_collab::connection::ConnectionRequest::decode(body)
                .map_err(Into::into)
                .map(|request| -> Answering {
                    Box::pin(async move {
                        channel
                            .connection_answer(request)?
                            .encode()
                            .map_err(Into::into)
                    })
                }),
            Service::RetiredCommittedDocument => {
                Err("a committed read belongs to an older build; this route reads the store".into())
            }
            Service::LocalFile => channel
                .local_file_dispatch(body, on_behalf_of)
                .map_err(failed)
                .map(|reply| -> Answering {
                    Box::pin(async move { reply.await.map_err(Refusal::refusal) })
                }),
            Service::RemoteAction => {
                let reply = channel.remote_action_dispatch(body);
                Ok(Box::pin(async move { reply.await.map_err(Refusal::refusal) }) as Answering)
            }
            Service::Resources => {
                // Keep the continuation reference so the broker can refuse unsupported writes.
                channel
                    .resources_dispatch(body, on_behalf_of, &self.record_runs)
                    .map_err(failed)
                    .map(|reply| -> Answering {
                        Box::pin(async move {
                            let reply = reply.await.map_err(failed)?;
                            serde_json::to_vec(&reply)
                                .map_err(|_| "the store's answer cannot be encoded".to_owned())
                        })
                    })
            }
        };
        Box::pin(async move { Ok(Reply::Answer(answer?.await?)) })
    }
}

impl std::ops::Deref for ChannelSession {
    type Target = JoinedChannel;

    fn deref(&self) -> &JoinedChannel {
        &self.channel
    }
}

impl JoinedChannel {
    /// The device's record-content service, for a route still admitted.
    fn document_content(
        &self,
    ) -> Result<
        (
            CrdtRoute,
            Arc<tilo_workspace_service::content::RouteContent>,
        ),
        BrokerError,
    > {
        self.state
            .revalidate_admission(&self.route(), &self.verified_identity)?;
        let route = self.resource_route();
        if route.app_id.is_empty() || route.cluster_id.is_empty() {
            return Err(BrokerError::failed(
                "record content belongs to a certified app route".into(),
            ));
        }
        let content = self
            .state
            .services
            .document_content
            .clone()
            .ok_or_else(|| {
                BrokerError::unimplemented("this provider keeps no record content".into())
            })?;
        Ok((route, content))
    }

    /// Keep content the record references, which the app stored.
    pub(super) fn offer_content(&self, hash: &str, bytes: &[u8]) -> Result<(), BrokerError> {
        self.writable()?;
        self.launch_lives()?;
        let (route, content) = self.document_content()?;
        content
            .offer(&route, hash, bytes)
            .map_err(BrokerError::failed)
    }

    /// Fetch content the record references and the app lacks; it arrives on
    /// the content feed.
    pub(super) fn want_content(&self, hash: &str) -> Result<(), BrokerError> {
        let (route, content) = self.document_content()?;
        content.want(&route, hash);
        Ok(())
    }

    /// The route's context from now on, starting with its current
    /// roster.
    pub(super) fn context_feed(&self) -> Result<Feed<ContextUpdate>, BrokerError> {
        let route = self.resource_route();
        self.state
            .revalidate_admission(&route, &self.verified_identity)?;
        let native = self
            .state
            .native_roster_for_subscriber(&route, &self.verified_identity)
            .map_err(BrokerError::failed)?;
        let rx = self
            .state
            .subscribe_context(&self.channel_id, self.connection_id, native.clone());
        let native_guard = native.map(|native| NativeContextReadGuard {
            state: self.state.clone(),
            route,
            identity: native.admitted,
        });
        Ok(Feed::new(rx).with_native_guard(native_guard))
    }

    /// Take a report about this route's own instance or record from the
    /// app `claimed_app`, which must be the route's: no app reports for
    /// another, and a channel held to read reports nothing.
    pub(super) fn report(&self, claimed_app: &str, report: Report) -> Result<(), BrokerError> {
        let verb = match &report {
            Report::Continuation { .. } => "reportContinuation",
            Report::ClearContinuation => "clearContinuation",
            Report::Handoff(_) => "handoff",
            Report::SearchIndex(_) => "publishSearchIndex",
        };
        self.writable()?;
        self.speaks_for_route()?;
        let route = self.route();
        self.state
            .revalidate_admission(&route, &self.verified_identity)?;
        if route.app_id.is_empty() || claimed_app != route.app_id {
            return Err(BrokerError::failed(format!(
                "{verb} appId must match the certified connection route"
            )));
        }
        // A continuation report or a handoff step speaks only for this
        // instance; a search index for the record the route names.
        let instance = match report {
            Report::SearchIndex(_) => None,
            _ => Some(self.continuation_instance().map_err(BrokerError::failed)?),
        };
        let workspace = tilo_desktop_model::WorkspaceId::parse(&route.cluster_id)
            .ok_or_else(|| BrokerError::failed(format!("{verb} route has no durable workspace")))?;
        let services = &self.state.services;
        let continuations = |unsupported: &str| {
            services
                .continuations
                .as_ref()
                .ok_or_else(|| unsupported.to_owned())
        };
        let app_id = route.app_id.clone();
        let instance = instance.unwrap_or_default();
        match report {
            Report::Continuation {
                schema_version,
                metadata,
            } => continuations("continuation reporting unsupported").and_then(|service| {
                service.report(workspace, app_id, instance, schema_version, metadata)
            }),
            Report::ClearContinuation => continuations("continuation clearing unsupported")
                .and_then(|service| service.clear(workspace, &app_id, instance)),
            Report::Handoff(message) => self.state.answered_save(&route, &message),
            Report::SearchIndex(delta) => {
                if delta.len() > crate::services::MAX_SEARCH_INDEX_DELTA_BYTES {
                    return Err(BrokerError::failed(
                        "publishSearchIndex delta exceeds its bound".into(),
                    ));
                }
                services
                    .search_index
                    .as_ref()
                    .ok_or_else(|| "search index publication unsupported".to_owned())
                    .and_then(|service| {
                        service.publish(workspace, &app_id, &route.document_id, &delta)
                    })
            }
        }
        .map_err(BrokerError::failed)
    }

    /// Record a terminal effect this app ran itself on one of the actions
    /// it publishes, as workspace activity: committed by the workspace's owner
    /// where one keeps effect receipts, else left to the app's own record.
    pub(super) fn record_local_effect_dispatch(
        &self,
        resource: &str,
        action: &str,
        update: &tilo_actions::InvocationUpdate,
    ) -> Result<Recording, BrokerError> {
        // No app changes another app's route: a channel held to read refuses.
        self.writable()?;
        self.speaks_for_route()?;
        let current = self
            .state
            .revalidate_admission(&self.route(), &self.verified_identity)?;
        let Some(mut status) = tilo_actions::EffectReceiptStatus::from_terminal(update) else {
            return Err(BrokerError::failed(
                "only a terminal effect may enter workspace activity".into(),
            ));
        };
        let Some((surface, offered)) = self
            .state
            .publishers
            .surfaces
            .lock()
            .ok()
            .and_then(|surfaces| surfaces.get(&self.peer_id).cloned())
            .and_then(|surface| {
                let offered = surface
                    .actions
                    .iter()
                    .find(|candidate| {
                        candidate.address.resource == resource && candidate.address.action == action
                    })
                    .cloned()?;
                Some((surface, offered))
            })
        else {
            return Err(BrokerError::failed(
                "the application no longer publishes that action".into(),
            ));
        };
        if offered.kind != tilo_actions::OperationKind::Effect {
            return Err(BrokerError::failed(
                "only Effects produce durable invocation receipts".into(),
            ));
        }
        let label = if super::app_asks::on_this_device(&surface.app_id, &offered.resource_kind) {
            status = tilo_actions::EffectReceiptStatus::from_terminal(
                &tilo_invocation_journal::device_status(update),
            )
            .ok_or_else(|| BrokerError::failed("a terminal effect is required".to_owned()))?;
            String::new()
        } else {
            offered.resource_label
        };
        let what = tilo_actions::Did::verb(
            tilo_actions::ActionKey::new(
                &surface.app_id,
                &offered.resource_kind,
                &offered.address.action,
            ),
            [],
        );
        let mut context = tilo_actions::ActionContext::for_resource(
            offered.address.resource,
            offered.resource_kind,
            label,
        )
        .with_app(&surface.app_id, &surface.app_id)
        .with_described(tilo_actions::Described::new(what));
        let actor = current.broker_actor().actor().clone();
        if self.state.durable_owner_required
            || self
                .state
                .publisher
                .records_effects_for(&surface.route.cluster_id)
        {
            context.purpose = None;
            let receipt = tilo_actions::receipt::WorkspaceEffectReceipt::redacted(
                update.invocation(),
                &actor,
                context,
                status,
                tilo_clock::unix_now_i64(),
            );
            let state = self.state.clone();
            let route = self.route();
            let identity = self.verified_identity.clone();
            let redacted =
                serde_json::to_vec(&receipt).map_err(|e| BrokerError::failed(e.to_string()))?;
            let workspace = surface.route.cluster_id;
            return Ok(Box::pin(async move {
                let _order = state.owner_commit_order.lock().await;
                state.revalidate_admission(&route, &identity)?;
                state.record_effect(workspace, redacted).await?;
                state.revalidate_admission(&route, &identity)?;
                Ok(())
            }));
        }
        // No owner keeps effect receipts for this workspace: the app's effect
        // leaves no record beyond its own.
        Ok(Box::pin(std::future::ready(Ok(()))))
    }

    /// The wait for `of`'s next change past `after`, which resolves to the
    /// revision to wait from next. It says only that something changed;
    /// the endpoint reads again, checked as always.
    pub(super) fn change(
        &self,
        of: Changes,
        after: u64,
    ) -> Result<crate::services::ChangeWait, BrokerError> {
        let route = self.route();
        self.state
            .revalidate_admission(&route, &self.verified_identity)?;
        let services = &self.state.services;
        match of {
            Changes::GroupKeys => {
                let route = self.resource_route();
                if route.app_id.is_empty() || route.cluster_id.is_empty() {
                    return Err(BrokerError::failed(
                        "channel keys belong to a certified app route".into(),
                    ));
                }
                let keys = services.group_keys.clone().ok_or_else(|| {
                    BrokerError::unimplemented(
                        "this provider has no channel service to follow".into(),
                    )
                })?;
                let workspace = tilo_desktop_model::WorkspaceId::parse(&route.cluster_id)
                    .ok_or_else(|| BrokerError::failed("the route names no workspace".into()))?;
                Ok(Box::pin(async move {
                    keys.workspace_changed(workspace, after).await
                }))
            }
        }
    }

    /// Answer a private service-session command from an app's own route:
    /// the Browser's website sessions, an account secret for the app the
    /// owner releases it to, or a vault item's text for one of Browser's
    /// page actions. Only the last is waited for: it comes from outside this
    /// process, so this hands back its answer and returns.
    pub(super) fn browser_service_session_dispatch(
        &self,
        bytes: &[u8],
    ) -> Result<Answer<zeroize::Zeroizing<Vec<u8>>>, BrokerError> {
        let refused = || BrokerError::failed("private service-session request refused".into());
        // Only the person's own app connection: never an agent's. Which app
        // may ask what is decided per request.
        if self.verified_identity.agent_id.is_some() {
            return Err(refused());
        }
        self.speaks_for_route()?;
        let read = self.document_read_context().map_err(|_| refused())?;
        let asker = self.vault_asker(&read)?;
        let context = crate::services::BrowserServiceSessionRequestContext::authenticated(
            self.connection_id,
            self.verified_identity.actor_key.clone(),
            read,
            asker.kept(),
        );
        if let Some(awaited) = item_use::delegate_item_use(
            self.state.services.browser_service_sessions.as_ref(),
            &context,
            bytes,
        ) {
            return awaited;
        }
        // The service may be the seat's to ask, over a link this event loop carries: awaited,
        // so the loop keeps carrying it.
        let services = self.state.services.clone();
        let bytes = zeroize::Zeroizing::new(bytes.to_vec());
        Ok(Box::pin(async move {
            delegate_browser_service_session_command(&services, &context, &bytes).await
        }))
    }

    /// Who this connection's ask of an account's password is decided as: the caller a view the
    /// device opened for one acts as; else whoever the invocations delivered to it and still
    /// running were asked by, a run or an agent among them, where one is not its person acting
    /// themselves; else its person, on the device its certificate names. An app working for two
    /// such callers at once could be asking for either, so it is refused.
    fn vault_asker(
        &self,
        read: &super::NativeDocumentReadContext,
    ) -> Result<tilo_actions::remote::Caller, BrokerError> {
        if let Some(viewer) = self.opened_for() {
            return Ok(viewer);
        }
        let person = &self.verified_identity.actor_key;
        let mut serving: Vec<tilo_actions::remote::Caller> = Vec::new();
        for caller in self
            .state
            .serving_callers(self.peer_id, &self.route().app_id)
            .ok_or_else(|| BrokerError::failed(SERVING_NOBODY.to_owned()))?
        {
            let themselves = caller.acting().direct_person() == Some(person.as_str());
            if !themselves && !serving.iter().any(|kept| kept.kept() == caller.kept()) {
                serving.push(caller);
            }
        }
        match serving.len() {
            0 => Ok(tilo_actions::remote::Caller::authenticated(
                read.certificate().user_public_key,
                read.certificate().device_public_key,
            )),
            1 => Ok(serving.swap_remove(0)),
            _ => Err(BrokerError::failed(SERVING_SEVERAL.to_owned())),
        }
    }

    /// Answer the app's remote-action `frame` with the frame its caller,
    /// api, grants and the person decide.
    pub(super) fn remote_action_dispatch(&self, frame: &[u8]) -> Answer<Vec<u8>> {
        use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};
        let encode = |message: RemoteActionMessage| {
            RemoteActionFrame::new(message)
                .encode()
                .map_err(|error| BrokerError::failed(error.to_string()))
        };
        let answer = match self.remote_action_answer(frame) {
            Ok(answer) => answer,
            Err(error) => return Box::pin(std::future::ready(Err(error))),
        };
        Box::pin(async move { encode(answer.await?) })
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one remote message's routing: an agent session's and the device's own"
    )]
    fn remote_action_answer(
        &self,
        frame: &[u8],
    ) -> Result<Answer<tilo_actions::remote::RemoteActionMessage>, BrokerError> {
        use tilo_actions::remote::RemoteActionFrame;
        self.speaks_for_route()?;
        let original_time = self
            .state
            .registered_policy_time()
            .map_err(BrokerError::failed)?;
        let current = self
            .state
            .revalidate_admission(&self.route(), &self.verified_identity)?;
        let mut request = RemoteActionFrame::decode(frame)
            .map_err(|error| BrokerError::failed(error.to_string()))?;
        // The proof a call carries is the dispatch's to attach: the invocation an agent signed,
        // while the app runs it ([`AppBrokerState::with_served_proof`]). One an app put on its
        // call itself, an invocation it saw, is dropped, so its call is decided as what it is.
        if current.agent_id.is_none()
            && let tilo_actions::remote::RemoteActionMessage::Invoke(invoke) = &mut request.message
        {
            invoke.signed = None;
        }
        // A person's approve reaches a call only from the store that kept it, handed to the
        // dispatch that admits it again in this process: never on a connection's frame, where an
        // app would confirm by its own word what its person was asked.
        if let tilo_actions::remote::RemoteActionMessage::Invoke(invoke) = &request.message
            && let Err(forged) = tilo_actions::remote::asked::admit_frame(None, invoke)
        {
            return refusal(&request.message, forged);
        }
        let route = self.route();
        // A view the device opened for a caller of its dispatch acts as that caller, never as
        // the device's own person: what a press in it asks is theirs, within what they may do.
        let viewed = self.opened_for().filter(|_| current.agent_id.is_none());
        let a_view = viewed.is_some();
        // A view a page opened carries the certificate its person's link verified: its calls are
        // that person's on that key, decided on their grants, never this connection's own
        // admission, which is the host's.
        let evidence = viewed.as_ref().and_then(|_| self.opened_with());
        let person = viewed.unwrap_or_else(|| current.caller(&route.cluster_id));
        let press = request.press;
        // Where the control the press answered stands, as the app's window says: its word places
        // a question beside that control only in its own window, for a press the compositor
        // attested there.
        let press_control = request.press_control;
        // A step the action of an invocation delivered to this very connection declares is that
        // invocation's: its provider is told which one, as it was delivered, never as the call
        // says.
        let serving = self.serving(&request.message);
        // A page's shell lists the apps its person may open, from the session's catalogue as a
        // device's shell does: only its launch record says it is that view, never a connection's
        // word ([`crate::services::AuthenticatedApplicationLaunch`]).
        let page_shell = a_view
            && evidence.is_some()
            && route.app_id == crate::shell::SHELL_APP
            && matches!(
                &request.message,
                tilo_actions::remote::RemoteActionMessage::CatalogueRequest { .. }
            );
        // A prompt may arrive before this route subscribes to invocations. Its lifetime
        // follows the channel's actual route hold, independent of that subscription.
        let Self { _hold: hold, .. } = self;
        let asking_route = hold.as_ref().map(Rc::downgrade);
        let question_window = self
            .lease
            .as_ref()
            .and_then(|lease| lease.local_media.as_ref())
            .filter(|app| (&app.app_id, &app.workspace_id) == (&route.app_id, &route.cluster_id))
            .and_then(|app| {
                app.question_window
                    .map(|window| (window, Arc::downgrade(app)))
            });
        let state = Arc::clone(&self.state);
        let peer_id = self.peer_id;
        // The reminder waits for the person's press's attestation when the shell link still
        // carries it: the call may reach the broker before the compositor's note does.
        Ok(Box::pin(async move {
            // An app's request continuing an invocation someone asked of it (an
            // edit its effect submits, another app's action its effect calls) is
            // decided as that invocation's caller, under its ownership; its open
            // of an application, else as the person whose press it follows.
            // Anything else, including what continues an invocation the app made
            // of itself, is the app's own API's to decide.
            let steps_into = matches!(
                &request.message,
                tilo_actions::remote::RemoteActionMessage::Invoke(invoke)
                    if invoke.on_behalf_of.is_some()
            );
            // Whether the call continues an invocation someone else asked of this app, and is
            // decided as them.
            let mut asked_of_app = false;
            let (decided, continued_origin) = if let Some(made_as) =
                state.child_call(peer_id, &request.message)
            {
                // A call this connection made inside an invocation delivered to it is followed
                // and cancelled as the caller it was made as.
                asked_of_app = true;
                (Some(Ok(made_as)), None)
            } else if page_shell {
                // The page's person's catalogue, decided by this device as them: every other app
                // is answered its own, or refused one it declares no access to.
                (Some(Ok(person.clone())), None)
            } else if current.agent_id.is_none() {
                match state
                    .app_request_caller(peer_id, &route.app_id, &person, &request.message, press)
                    .await
                {
                    Some(Ok((caller, origin))) => {
                        asked_of_app = steps_into;
                        (Some(Ok(caller)), origin)
                    }
                    Some(Err(refused)) => (Some(Err(refused)), None),
                    None => (None, None),
                }
            } else {
                (state.continued_caller(peer_id, &request.message), None)
            };
            // What an app calls as its person that waits for their yes is kept for them to answer
            // ([`super::app_asks`]); an agent's waits through its own dispatch.
            let keeps = current.agent_id.is_none();
            let app_id = route.app_id.clone();
            // The call the person's press in the app's window made is theirs: its own action,
            // whose code's calls while it runs are decided as them, or another app's action the
            // window's code called for the press. Decided before the app's own api is asked, which
            // the person's call does not go through.
            let pressed_by =
                if continued_origin.is_none() && keeps && !matches!(decided, Some(Err(_))) {
                    state
                        .pressed_app_call(peer_id, &route.app_id, &request.message, press)
                        .await
                } else {
                    None
                };
            // A press a member signed on a page is decided as them, on the device they signed it
            // on, under that device's certificate: never as the page's link, nor as whoever this
            // device is. One whose key no longer admits them is no press of theirs, and the call
            // is the app's own, asked as that is.
            let signed_press = match &pressed_by {
                Some(super::presses::Pressed::Signed(certificate, act)) => state
                    .signed_press(&route.cluster_id, &app_id, (certificate, act.as_ref()))
                    .ok(),
                _ => None,
            };
            let pressed = match &pressed_by {
                Some(super::presses::Pressed::Here) => true,
                Some(super::presses::Pressed::Signed(..)) => signed_press.is_some(),
                // The member signed the press for another call than this one: the press is spent,
                // and this call is refused rather than run as theirs or asked as the app's.
                Some(super::presses::Pressed::Elsewhere) => {
                    return match refusal(
                        &request.message,
                        tilo_actions::remote::ActionCallError::Refused {
                            reason: "the press was for another action".to_owned(),
                        },
                    ) {
                        Ok(answer) => answer.await,
                        Err(error) => Err(error),
                    };
                }
                // The compositor pressed past the serial in this window: the press this call says
                // made it will never be attested, so the call is refused rather than held open.
                Some(super::presses::Pressed::Never) => {
                    return match refusal(
                        &request.message,
                        tilo_actions::remote::ActionCallError::Refused {
                            reason: "the press never reached this window".to_owned(),
                        },
                    ) {
                        Ok(answer) => answer.await,
                        Err(error) => Err(error),
                    };
                }
                None => false,
            };
            let caller = match decided {
                Some(Ok(caller)) => {
                    if let tilo_actions::remote::RemoteActionMessage::Invoke(invoke) =
                        &request.message
                        && invoke.on_behalf_of.is_some()
                    {
                        state.made_child_call(peer_id, invoke.invocation, &caller);
                    }
                    caller
                }
                Some(Err(refused)) => return Ok(*refused),
                None if current.agent_id.is_some() => person.clone(),
                // A step of an app's call with no press: only one of its own provider's
                // (`OriginalInvocationData::steps_to`), which the app reaches as its person.
                None if serving.is_some() => person.clone(),
                // Decided as the person who pressed below, never as the app.
                None if pressed => person.clone(),
                None => match state.app_api(&person, &route.app_id, &request.message) {
                    Ok(caller) => caller,
                    Err(refusal) => return Ok(*refusal),
                },
            };
            // Acting as the shell can shed the original device certificate. An invocation
            // listing read over a page or another device's link still came from elsewhere,
            // so the store must keep this device's private confirmations out of it.
            let caller = if (evidence.is_some()
                || person.is_from_another_device()
                || person.forwarder().is_some())
                && matches!(
                    &request.message,
                    tilo_actions::remote::RemoteActionMessage::ResourceRead { read, .. }
                        if read.app == tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER
                ) {
                caller.from_another_device()
            } else {
                caller
            };
            // A call of the app's own kept for its person is followed and cancelled where it waits.
            if let Some(answer) =
                state.answer_kept_app_call(peer_id, &route.app_id, &caller, &request.message)
            {
                return answer.await;
            }
            if tilo_actions::remote::refuse(
                &request.message,
                tilo_actions::remote::ActionCallError::UnknownAction,
            )
            .is_none()
            {
                return Err(BrokerError::failed(
                    "only remote-action requests are answered".into(),
                ));
            }
            // An application reaching for another app's action it holds no grant for waits for the
            // person using it, or is refused. A step the action of an invocation delivered to it
            // declares is not asked again: the yes that invocation was given covers it. A call the
            // person's own press made is the person's, the app only the means, and it is admitted
            // on their grants as their own call is: the proof of the press is what lifts the ask,
            // so an app reaching out without one is asked as it always was. A request continuing
            // the invocation that press made keeps that standing too: it is a call the person's
            // code makes while their press's action runs, not the app reaching out by itself.
            let their_press = pressed
                || continued_origin
                    .as_ref()
                    .is_some_and(InvocationCaller::the_persons_press);
            // An agent's step through the app is not the app reaching out by itself either: it is
            // decided where it lands as the agent through the app, reaching only what both of
            // them may, on the proof of the invocation the agent signed.
            let agent_steps = asked_of_app && caller.acting().is_agent();
            if let (Some(app_id), tilo_actions::remote::RemoteActionMessage::Invoke(invoke)) =
                (caller.acting().app(), &request.message)
                && !their_press
                && !agent_steps
                && serving.is_none()
                && let Err(refused) = state.app_action_consent(&person, app_id, invoke)
            {
                return match refusal(&request.message, refused) {
                    Ok(answer) => answer.await,
                    Err(error) => Err(error),
                };
            }
            let (signed_caller, signed_origin) = signed_press.unzip();
            let origin = match (continued_origin, signed_origin, &evidence) {
                (Some(continued), _, _) => continued,
                (None, Some(signed), _) => signed,
                // Checked again as the call is made: a certificate revoked, or a person no
                // longer in the workspace, since the page opened makes nothing here.
                (None, None, Some(certificate)) => {
                    match state.certified_origin(&person, certificate, pressed) {
                        Ok(origin) => origin,
                        Err(reason) => {
                            return match refusal(
                                &request.message,
                                tilo_actions::remote::ActionCallError::Refused { reason },
                            ) {
                                Ok(answer) => answer.await,
                                Err(error) => Err(error),
                            };
                        }
                    }
                }
                (None, None, None) => InvocationCaller::Local {
                    route,
                    time: original_time,
                    admitted: Box::new(current),
                    pressed,
                },
            };
            // A call the person's own press made is the person's: it runs as them, never as the
            // app they pressed in, so the record it changes is a step of theirs, with their undo.
            // The app stays the means the press went through, so history reads "you, in it". The
            // press is the one the compositor issued to this window and proved here, so an app
            // carries no standing of theirs without it.
            let caller = match signed_caller {
                Some(signed) => signed,
                None if pressed => person.clone().through_app(app_id.clone()),
                None => caller,
            };
            // The call the person's device signed for their press goes with each call the press
            // makes, as the proof that they pressed, wherever that call is decided: kept as the
            // press is attested here, and carried by the calls that continue it.
            let caller = match &request.message {
                tilo_actions::remote::RemoteActionMessage::Invoke(invoke) if their_press => {
                    // The act comes whole, its argument with it, as the call's context. The
                    // frame's own proof was dropped where it entered, as every app's is: the act
                    // is kept only where it is the one this device signed for this very press,
                    // making this very call ([`super::presses::Presses::keep_signed`]).
                    if pressed
                        && let Some(act) = invoke
                            .context
                            .as_ref()
                            .and_then(|context| context.signed.as_deref())
                    {
                        state.presses.keep_signed(invoke, act.clone());
                    }
                    match invoke
                        .on_behalf_of
                        .and_then(|press| state.presses.signed_for(press))
                    {
                        Some(act) => caller.pressed_with(act),
                        None => caller,
                    }
                }
                _ => caller,
            };
            let provider = action_provider::ConnectionActionProvider {
                state: Arc::clone(&state),
                own_peer: peer_id,
                serving,
                origin,
            };
            let asking = match &request.message {
                tilo_actions::remote::RemoteActionMessage::Invoke(invoke) if keeps => {
                    Some((provider.clone(), caller.clone(), invoke.clone()))
                }
                _ => None,
            };
            // A question (a catalogue, the actions shown, a record's reading) is answered off
            // this thread: deciding one reads stores and asks other apps, and every app and
            // shell of the device stood behind it here. A call, its observation and its cancel
            // stay here, in the order the connection sent them.
            let answer = if asks_only(&request.message) {
                let message = request.message;
                let (provider, caller) = (provider.clone(), caller.clone());
                crate::off_loop::off_loop(move || {
                    tilo_action_calls::serve(&provider, &caller, message).map_or_else(
                        || {
                            tilo_actions::remote::Pending::ready(Err(
                                tilo_actions::remote::ActionCallError::Unavailable {
                                    reason: "the action provider dropped the request".into(),
                                },
                            ))
                        },
                        |answer| answer.map(Ok),
                    )
                })
                .await
                .and_then(Result::ok)
            } else {
                // Awaited on this local set, which is also where an application's
                // directory answers; the connection's other calls keep flowing.
                match tilo_action_calls::serve(&provider, &caller, request.message) {
                    Some(answer) => answer.await,
                    None => None,
                }
            }
            .ok_or_else(|| BrokerError::failed("the action provider dropped the request".into()))?;
            Ok(match asking {
                // If the route ended while the dispatcher was deciding the call, there is
                // no longer a page that could receive its person's answer.
                Some(_) if asking_route.is_some_and(|route| route.upgrade().is_none()) => answer,
                Some((provider, caller, invoke)) => {
                    // A call the person's press in this connection's window made asks there.
                    let pressed = if super::app_asks::waits_for_yes(&answer) {
                        state
                            .pressed_in_window(peer_id, press)
                            .map(|(window, at)| (window, at, press_control))
                    } else {
                        None
                    };
                    let window = match question_window {
                        Some((instance, app)) if app.upgrade().is_some_and(|app| app.current()) => {
                            Some(instance)
                        }
                        Some(_) => return Ok(answer),
                        None => None,
                    };
                    state.keep_app_ask(
                        (&provider, &app_id),
                        &caller,
                        &invoke,
                        pressed,
                        window,
                        answer,
                    )
                }
                None => answer,
            })
        }))
    }

    /// The invocation `message` is a step of: one delivered to this very connection that still
    /// runs, whose app the provider the call reaches is the own provider of
    /// ([`Registered::is_own_provider_of`]), the app the connection was verified as when the
    /// invocation was delivered, never one the call names; or whose action declares the device's
    /// own provider the call reaches, unless it is an app's call with no press
    /// (`OriginalInvocationData::steps_to`). `None` for any other call, which is decided as
    /// every call is.
    ///
    /// [`Registered::is_own_provider_of`]: tilo_workspace_service::workspaces::providers::Registered::is_own_provider_of
    fn serving(
        &self,
        message: &tilo_actions::remote::RemoteActionMessage,
    ) -> Option<Arc<dyn tilo_actions::remote::Serving>> {
        let tilo_actions::remote::RemoteActionMessage::Invoke(invoke) = message else {
            return None;
        };
        let parent = invoke.on_behalf_of?;
        let served = tilo_failure::ignored!(
            "a call naming no live invocation delivered here is no step of one: it is decided \
             as any call, and refused there when it continues nothing",
            super::published_invocation::OriginalInvocation::served(self, parent)
        )
        .ok()?;
        // A call by address through the registry is the call it makes of the action it names.
        let target = self
            .state
            .relayed_target(invoke)
            .unwrap_or_else(|| invoke.target.clone());
        served
            .steps_to(&self.state, &target)
            .then_some(served as Arc<dyn tilo_actions::remote::Serving>)
    }

    /// Start handing this app the invocations of its published actions,
    /// replacing any stream it held; `stable` asks for stable invocation ids.
    /// The stream comes with what ends it once the app asks for no more
    /// ([`InvocationFeedEnd`]).
    pub(super) fn invocation_feed(
        &self,
        stable: bool,
    ) -> Result<(InvocationStreamServer, InvocationFeedEnd), BrokerError> {
        self.speaks_for_route()?;
        self.state
            .revalidate_admission(&self.route(), &self.verified_identity)?;
        // Stream replacement and resolved dispatch share the admission boundary:
        // an admitted old token must never dispatch to a replacement stream.
        let Ok(admission) = self.state.admission_lock.lock() else {
            return Err(BrokerError::failed(
                "invocation admission registry unavailable".into(),
            ));
        };
        self.state
            .revalidate_admission(&self.route(), &self.verified_identity)?;
        if let Ok(mut directories) = self.state.canonical_directories.lock() {
            directories.stream_replaced(self.peer_id);
        } else {
            return Err(BrokerError::failed(
                "canonical stream registry unavailable".into(),
            ));
        }
        if let Ok(mut capabilities) = self.state.stable_invocation_subscribers.lock() {
            if stable {
                capabilities.insert(self.peer_id);
            } else {
                capabilities.remove(&self.peer_id);
            }
        } else {
            return Err(BrokerError::failed(
                "application capability registry unavailable".into(),
            ));
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let end = InvocationFeedEnd {
            state: Arc::clone(&self.state),
            peer_id: self.peer_id,
            sender: tx.downgrade(),
        };
        if let Ok(mut subscribers) = self.state.publishers.streams.lock() {
            subscribers.insert(self.peer_id, tx);
        } else {
            return Err(BrokerError::failed(
                "invocation subscriber registry unavailable".into(),
            ));
        }
        drop(admission);
        self.state.publishers.streams_changed();
        let (app, workspace) = self.attested_app();
        let delivered = invocation_delivery_notice(&self.state.services, app, workspace);
        Ok((
            InvocationStreamServer {
                rx: invocation_queue(self.peer_id, rx),
                delivered,
            },
            end,
        ))
    }

    /// The app the launcher attested this connection as, else the one its channel names, and
    /// the workspace it runs in.
    fn attested_app(&self) -> (String, String) {
        self.lease
            .as_ref()
            .and_then(|lease| lease.local_media.as_ref())
            .map_or_else(
                || {
                    let route = self.route();
                    (route.app_id, route.cluster_id)
                },
                |app| (app.app_id.clone(), app.workspace_id.clone()),
            )
    }

    /// What the app says, or asks, of the invocation `id` it was handed.
    pub(super) fn invocation_call(&self, id: u64, call: InvocationCall) -> Answer<Reply> {
        if let Err(refused) = self.speaks_for_route() {
            return Box::pin(std::future::ready(Err(refused)));
        }
        match call {
            InvocationCall::Complete { code, message } => {
                self.complete_invocation(id, code, message)
            }
            InvocationCall::Update(update) => {
                let state = self.state.clone();
                let peer_id = self.peer_id;
                let admission = Some((self.route(), self.verified_identity.clone()));
                let (app, workspace) = self.attested_app();
                Box::pin(async move {
                    let update = serde_json::from_str(&update).map_err(|error| {
                        BrokerError::failed(format!("invalid invocation update: {error}"))
                    })?;
                    let update = state.hand_over_answered(&app, &workspace, update).await;
                    state
                        .apply_invocation_update(peer_id, id, update, admission)
                        .await?;
                    Ok(Reply::Done)
                })
            }
            InvocationCall::Cancelled => self.invocation_cancellation(id),
        }
    }

    #[expect(
        clippy::significant_drop_tightening,
        reason = "the pending entry borrows the registry until it is staged; the lint misreads the borrow"
    )]
    fn complete_invocation(&self, id: u64, code: String, message: String) -> Answer<Reply> {
        let state = self.state.clone();
        let peer_id = self.peer_id;
        let route = self.route();
        let identity = self.verified_identity.clone();
        Box::pin(async move {
            let _owner_order = if state.durable_owner_required || state.publisher.has_commits() {
                Some(state.owner_commit_order.lock().await)
            } else {
                None
            };
            if state.durable_owner_required || state.publisher.has_commits() {
                state.revalidate_admission(&route, &identity)?;
            }
            let completion = InvocationCompletion { code, message };
            if !completion.code.is_empty() && completion.message.trim().is_empty() {
                return Err(BrokerError::failed(
                    "failed invocation completion requires a message".into(),
                ));
            }
            let (staged, update) = {
                let registry = state
                    .pending_invocations
                    .lock()
                    .map_err(|_| BrokerError::failed("invocation registry unavailable".into()))?;
                let pending = registry
                    .get(&id)
                    .filter(|pending| pending.peer_id == peer_id)
                    .ok_or_else(|| {
                        BrokerError::failed(
                            "an application may complete only its own invocation".into(),
                        )
                    })?;
                if completion.code.is_empty() {
                    pending
                        .result
                        .validate(&tilo_actions::ActionOutput::default())
                        .map_err(|error| {
                            BrokerError::failed(format!(
                                "legacy completion violated its published result contract: {error}"
                            ))
                        })?;
                }
                let invocation = pending.update.invocation();
                let update = if completion.code.is_empty() {
                    tilo_actions::InvocationUpdate::Succeeded {
                        invocation,
                        output: tilo_actions::ActionOutput::default(),
                    }
                } else {
                    // The app's code is its own: one only this device's check of the caller
                    // answers with fails as the app's refusal.
                    let mut failed = tilo_actions::InvocationUpdate::Failed {
                        invocation,
                        error: tilo_actions::ActionFailure {
                            code: completion.code.clone(),
                            message: completion.message.clone(),
                            details: None,
                            retryable: false,
                        },
                    };
                    failed.as_providers();
                    failed
                };
                (pending.clone(), update)
            };
            // What the app's caller hears is what the broker made of its code.
            let completion = match &update {
                tilo_actions::InvocationUpdate::Failed { error, .. } => InvocationCompletion {
                    code: error.code.clone(),
                    message: error.message.clone(),
                },
                _ => completion,
            };
            state
                .commit_effect_before_terminal(&staged, &update)
                .await?;
            if state.durable_owner_required || state.publisher.has_commits() {
                state.revalidate_admission(&route, &identity)?;
            }
            state
                .settle_definite_outcome(peer_id, id, &staged.update, &update)
                .await?;
            let pending = state
                .pending_invocations
                .lock()
                .map_err(|_| BrokerError::failed("invocation registry unavailable".into()))?
                .remove(&id)
                .ok_or_else(|| BrokerError::failed("unknown invocation id".into()))?;
            state.publish_activity(pending.activity.as_ref(), &update);
            state.record_completion(id, pending.completion_owner(), update.clone());
            // What the app wrote for it may still be on its way: an app saves what an action
            // changed after it answers, and that save is this invocation's change. Its route may
            // name it until those changes land, or the route closes.
            state.keep_served(
                pending.peer_id,
                pending.update.invocation(),
                super::acting_of(&pending),
            );
            if let Ok(mut requests) = state.cancellation_requests.lock() {
                requests.remove(&id);
            }
            let _ = pending.tx.send(completion);
            Ok(Reply::Done)
        })
    }

    fn invocation_cancellation(&self, id: u64) -> Answer<Reply> {
        let owns = self
            .state
            .pending_invocations
            .lock()
            .ok()
            .and_then(|pending| pending.get(&id).map(|job| job.peer_id == self.peer_id))
            .unwrap_or(false);
        if !owns {
            return Box::pin(std::future::ready(Err(BrokerError::failed(
                "unknown invocation id".into(),
            ))));
        }
        let cancelled = self
            .state
            .cancellation_requests
            .lock()
            .is_ok_and(|requests| requests.contains(&id));
        if !cancelled {
            return ready(Reply::Cancelled(false));
        }
        // The application hears of the request once it is durable.
        let durable = self.state.invocation_in_flight(id);
        Box::pin(async move {
            durable.wait().await.map_err(BrokerError::failed)?;
            Ok(Reply::Cancelled(true))
        })
    }

    /// Change the app's action surface on this channel (a reset delta
    /// replaces it whole), applied all or not at all.
    pub(super) fn publish_surface(
        &self,
        claimed_app: &str,
        delta: &runtime_collab::SurfaceDelta,
    ) -> Result<(), BrokerError> {
        // No app changes another app's route: a channel held to read refuses.
        self.writable()?;
        self.speaks_for_route()?;
        let route = self.route();
        self.state
            .revalidate_admission(&route, &self.verified_identity)?;
        if route.app_id.is_empty() || claimed_app != route.app_id {
            return Err(BrokerError::failed(
                "a published surface's appId must match the certified connection route".into(),
            ));
        }
        let peer_id = self.peer_id;
        let unavailable = || BrokerError::failed("action surface registry unavailable".into());
        // Apply to a copy: a delta that does not apply, or whose result is
        // not a valid surface, changes nothing.
        let mut table = self
            .state
            .surface_tables
            .lock()
            .map_err(|_| unavailable())?
            .get(&peer_id)
            .cloned()
            .unwrap_or_default();
        table.apply(delta).map_err(|reason| {
            BrokerError::failed(format!("action surface delta refused: {reason}"))
        })?;
        let valid = validate_published_surface(table.actions()).map_err(BrokerError::failed)?;
        // A row left out is the app's own to fix; the rest of what it offers is offered.
        for refused in &valid.refused {
            tracing::warn!(app = %route.app_id, refused, "a published action is not offered");
        }
        let actions = valid.actions;
        let surface = PublishedSurface {
            peer_id,
            app_id: route.app_id.clone(),
            route,
            actions,
            live: true,
        };
        self.state
            .surface_tables
            .lock()
            .map_err(|_| unavailable())?
            .insert(peer_id, table);
        self.state.launchable.retain(&surface);
        let previous = self
            .state
            .publishers
            .surfaces
            .lock()
            .map_err(|_| unavailable())?
            .insert(peer_id, surface.clone());
        self.state
            .surface_republished(peer_id, &surface, previous.as_ref());
        // A catalogue offering its record is what an `open` of it waits for:
        // a directory alone is offered before the app is ready.
        self.state
            .launch_published(&surface, self.resource_type.as_deref());
        Ok(())
    }

    /// News of the record's content from now on.
    pub(super) fn subscribe_content(
        &self,
    ) -> Result<Feed<tilo_workspace_service::content::ContentNews>, BrokerError> {
        let (route, content) = self.document_content()?;
        Ok(Feed::new(content.subscribe(&route)))
    }
}

impl JoinedChannel {
    /// Register `directory` as this app's action directory, which the host
    /// asks instead of keeping its rows.
    pub(super) fn publish_directory(
        &self,
        directory: Rc<dyn DirectorySource>,
    ) -> Result<(), BrokerError> {
        // No app changes another app's route: a channel held to read refuses.
        self.writable()?;
        self.speaks_for_route()?;
        let route = self.route();
        self.state
            .revalidate_admission(&route, &self.verified_identity)?;
        validate_directory_identifier(
            &route.app_id,
            "app id",
            DIRECTORY_MAX_IDENTIFIER_BYTES,
            true,
        )?;
        let app_id = route.app_id.clone();
        let registration = Rc::new(uuid::Uuid::new_v4());
        let Ok(_admission) = self.state.admission_lock.lock() else {
            return Err(BrokerError::failed(
                "directory admission unavailable".into(),
            ));
        };
        self.state
            .register_canonical_directory(self.peer_id, &route, *registration)
            .map_err(BrokerError::failed)?;
        self.directories.directories.borrow_mut().insert(
            self.peer_id,
            RegisteredActionDirectory {
                registration,
                pagination: directory_pagination::DirectoryPagination::default(),
                publishing_person: self
                    .verified_identity
                    .certificate
                    .as_ref()
                    .map(|cert| person_id_for_root(cert.user_public_key)),
                app_id: app_id.clone(),
                route: route.clone(),
                directory,
            },
        );
        self.directories.note_published();
        if let Ok(mut roots) = self.state.action_directory_roots.lock() {
            roots.insert(
                self.peer_id,
                ActionDirectoryRoot {
                    peer_id: self.peer_id,
                    app_id,
                    cluster_id: route.cluster_id.clone(),
                    document_id: route.document_id,
                },
            );
        }
        self.state.refresh_action_directory_root_snapshot();
        Ok(())
    }
}

/// What an action directory a connection published answers.
pub(super) type Asked<T> = std::pin::Pin<Box<dyn Future<Output = Result<T, String>>>>;

/// An app's action directory, which the app answers for: the host keeps no
/// copy of its rows and asks it for each page and resolution.
pub(super) trait DirectorySource {
    /// A page for `query`, whose rows' size stays within `max_bytes`.
    fn query(
        &self,
        query: runtime_collab::ActionDirectoryQuery,
        max_bytes: u32,
    ) -> Asked<runtime_collab::ActionDirectoryPage>;

    /// The action `resource`/`action` at `revision` (empty: now).
    fn resolve(
        &self,
        target: (&str, &str, &str),
        max_bytes: u32,
    ) -> Asked<runtime_collab::ActionDirectoryResolution>;
}

/// The directory an endpoint published about one of its records, asked over
/// its connection.
pub(super) struct WireDirectory {
    connection: Weak<WireConnection>,
    record: String,
}

/// An ask of an app that has no live connection to answer it: it closed, or
/// a replacement took its place and is publishing its directory again.
pub(super) const CONNECTION_CLOSED: &str = "the application's connection closed";

impl WireDirectory {
    fn ask(&self, ask: Ask) -> Asked<Answered> {
        let asked = self
            .connection
            .upgrade()
            .ok_or_else(|| CONNECTION_CLOSED.to_owned())
            .map(|connection| connection.ask(ask));
        Box::pin(async move {
            // An app's own word for why it cannot answer yet is passed on
            // as it gave it: it is what tells a republish from a refusal.
            asked?.await.map_err(|_| CONNECTION_CLOSED.to_owned())?
        })
    }
}

impl DirectorySource for WireDirectory {
    fn query(
        &self,
        query: runtime_collab::ActionDirectoryQuery,
        max_bytes: u32,
    ) -> Asked<runtime_collab::ActionDirectoryPage> {
        let asked = self.ask(Ask::Query {
            record: self.record.clone(),
            query,
        });
        Box::pin(async move {
            let Answered::Page(page) = asked.await? else {
                return Err("the application answered a page with something else".into());
            };
            runtime_collab::read_directory_answer(
                &page,
                u64::from(max_bytes),
                |page: &runtime_collab::ActionDirectoryPage| page.rows.iter().collect(),
            )
        })
    }

    fn resolve(
        &self,
        (revision, resource, action): (&str, &str, &str),
        max_bytes: u32,
    ) -> Asked<runtime_collab::ActionDirectoryResolution> {
        let asked = self.ask(Ask::Resolve {
            record: self.record.clone(),
            revision: revision.to_owned(),
            resource: resource.to_owned(),
            action: action.to_owned(),
            local_document: false,
        });
        Box::pin(async move {
            let Answered::Resolution(resolution) = asked.await? else {
                return Err("the application answered a resolution with something else".into());
            };
            runtime_collab::read_directory_answer(
                &resolution,
                u64::from(max_bytes),
                |resolution: &runtime_collab::ActionDirectoryResolution| match resolution {
                    runtime_collab::ActionDirectoryResolution::Found { row, .. } => {
                        vec![row.as_ref()]
                    }
                    _ => Vec::new(),
                },
            )
        })
    }
}

/// What a connection holds on a record, once the first call naming it decided it.
type Opened = Rc<tokio::sync::OnceCell<Rc<ChannelSession>>>;

/// What a subscription is about: a record, or a handle this connection holds.
#[derive(Clone, PartialEq, Eq)]
enum About {
    Record(String),
    Handle(Handle),
}

/// One endpoint's connection: what it holds on the records it named, its live subscriptions,
/// and the queue every outgoing frame takes.
pub(super) struct WireConnection {
    /// The app this connection was admitted as, which opens the records it names. A connection
    /// without one holds only the records opened for it.
    service: Option<Rc<AppConnection>>,
    /// What the connection holds on each record its calls named, by the record's key.
    records: RefCell<HashMap<String, Opened>>,
    /// The handle this connection opened on the session's published
    /// resources, once it asked for them.
    published: Cell<Option<Handle>>,
    next_handle: Cell<u64>,
    subscriptions: RefCell<HashMap<u64, (About, tokio::task::AbortHandle)>>,
    /// What ends each invocation subscription once its app asks for no more.
    invocation_ends: RefCell<HashMap<u64, InvocationFeedEnd>>,
    /// The broker's asks of the endpoint waiting for its answer.
    asks: RefCell<HashMap<u64, tokio::sync::oneshot::Sender<Result<Answered, String>>>>,
    next_ask: Cell<u64>,
    frames: mpsc::UnboundedSender<HostFrame>,
}

impl Drop for WireConnection {
    fn drop(&mut self) {
        for (_, (_, task)) in self.subscriptions.get_mut().drain() {
            task.abort();
        }
    }
}

/// What a connection reaches of the session's published resources: the
/// provider and the caller it reads them for.
struct Publishing {
    published: Arc<dyn crate::services::PublishedResources>,
    caller: crate::services::Caller,
}

impl WireConnection {
    /// A connection and the queue of the frames it sends.
    pub(super) fn new(
        service: Option<Rc<AppConnection>>,
    ) -> (Rc<Self>, mpsc::UnboundedReceiver<HostFrame>) {
        Self::opened(service)
    }

    fn opened(
        service: Option<Rc<AppConnection>>,
    ) -> (Rc<Self>, mpsc::UnboundedReceiver<HostFrame>) {
        let (frames, outgoing) = mpsc::unbounded_channel();
        let connection = Rc::new(Self {
            service,
            records: RefCell::default(),
            published: Cell::default(),
            next_handle: Cell::new(1),
            subscriptions: RefCell::default(),
            invocation_ends: RefCell::default(),
            asks: RefCell::default(),
            next_ask: Cell::new(1),
            frames,
        });
        (connection, outgoing)
    }

    /// Ask the endpoint `ask`; its answer arrives as a
    /// [`Operation::Answer`], or never if the connection closes first.
    fn ask(&self, ask: Ask) -> tokio::sync::oneshot::Receiver<Result<Answered, String>> {
        let id = self.next_ask.get();
        self.next_ask.set(id.wrapping_add(1));
        let (answer, answered) = tokio::sync::oneshot::channel();
        self.asks.borrow_mut().insert(id, answer);
        if self.frames.send(HostFrame::Ask { id, ask }).is_err() {
            self.asks.borrow_mut().remove(&id);
        }
        answered
    }

    /// Hold `session` for this connection: the record it is about, which this connection's calls
    /// name from now on.
    pub(super) fn open(&self, session: ChannelSession) -> String {
        let key = session.channel_id.clone();
        let opened = Rc::new(tokio::sync::OnceCell::new_with(Some(Rc::new(session))));
        self.records.borrow_mut().insert(key.clone(), opened);
        key
    }

    /// What this connection holds on `record`, once a call opened it.
    fn channel(&self, record: &Record) -> Result<Rc<ChannelSession>, String> {
        self.records
            .borrow()
            .get(&record.key)
            .and_then(|opened| opened.get().cloned())
            .ok_or_else(|| "this connection left the record its call names".to_owned())
    }

    /// The record the call `request` is about and this connection has yet to open: where its
    /// first call is decided before it is answered.
    fn unopened(&self, request: &Operation) -> Option<(Record, Opened)> {
        let (Operation::Publish { record, .. }
        | Operation::Subscribe { record, .. }
        | Operation::Read { record, .. }
        | Operation::Command { record, .. }
        | Operation::Changed { record, .. }
        | Operation::Invocation { record, .. }
        | Operation::Settings { record, .. }
        | Operation::LiveActivity { record, .. }
        | Operation::Admit { record, .. }) = request
        else {
            return None;
        };
        let opened = Rc::clone(
            self.records
                .borrow_mut()
                .entry(record.key.clone())
                .or_default(),
        );
        (!opened.initialized()).then(|| (record.clone(), opened))
    }

    /// What this connection holds on `record`, decided for the app it was admitted as.
    async fn open_record(&self, record: Record) -> Result<Rc<ChannelSession>, String> {
        let service = self
            .service
            .clone()
            .ok_or("this connection names no record")?;
        let channel = service
            .open_record(record)
            .await
            .map_err(Refusal::refusal)?;
        Ok(Rc::new(ChannelSession::new(Rc::new(channel))))
    }

    /// Let go of what this connection holds on the record `key`, and of the subscriptions about it.
    fn leave(&self, key: &str) {
        let left = self.records.borrow_mut().remove(key);
        let about = About::Record(key.to_owned());
        let mut ends = self.invocation_ends.borrow_mut();
        self.subscriptions
            .borrow_mut()
            .retain(|subscription, (of, task)| {
                let keep = *of != about;
                if !keep {
                    task.abort();
                    ends.remove(subscription);
                }
                keep
            });
        drop(ends);
        drop(left);
    }

    /// What this connection reaches of the session's published resources,
    /// and for whom: the app and workspace its launcher named, when this
    /// host publishes anything at all, and the broker state a granted
    /// reading is decided from.
    fn publishing(&self) -> Result<Publishing, String> {
        let unlaunched = || "this connection speaks for no launched app".to_owned();
        let service = self.service.as_ref().ok_or_else(unlaunched)?;
        let published = service
            .state
            .services
            .published
            .clone()
            .ok_or_else(|| "this provider publishes no resources".to_owned())?;
        let launch = service.lease.local_media.as_ref().ok_or_else(unlaunched)?;
        // An app launched as a workspace agent reads as that agent, admitted as its records are
        // and by its own grants, whoever its view was opened for: never as the device's person
        // whose window it runs in. An agent this device can't admit reads nothing.
        let opened_for = match &launch.member {
            Some(agent) => {
                let workspace = launch.workspace_id.as_str();
                let no_person =
                    || "the agent this app was launched as has no person on this device".to_owned();
                let identity = service.identity.as_ref().ok_or_else(no_person)?;
                let route = CrdtRoute::app(launch.app_id.as_str(), workspace);
                let mut admitted = record::admitted_in(&service.state, identity, &route)
                    .map_err(|error| format!("{}: {error}", no_person()))?;
                record::admit_launch_agent(&service.state, workspace, &mut admitted, agent)?;
                Some(admitted.certified_caller(workspace, false))
            }
            None => launch.opened_for.clone(),
        };
        Ok(Publishing {
            published,
            caller: crate::services::Caller {
                app_id: launch.app_id.clone(),
                workspace: launch.workspace_id.clone(),
                opened_for,
            },
        })
    }

    /// This connection's hold on the session's published resources: one
    /// handle per connection, the same one every time it asks.
    fn open_published(&self) -> Handle {
        if let Some(handle) = self.published.get() {
            return handle;
        }
        let handle = Handle(self.next_handle.get());
        self.next_handle.set(handle.0.wrapping_add(1));
        self.published.set(Some(handle));
        handle
    }

    /// Refuse a call that names a handle this connection does not hold on the
    /// session's published resources.
    fn holds_published(&self, handle: Handle) -> Result<(), String> {
        (self.published.get() == Some(handle))
            .then_some(())
            .ok_or_else(|| "this connection does not hold the session's published resources".into())
    }

    /// Let go of what this connection held on the published resources: the
    /// handle it opened, and the reads of them it watched through it.
    fn close_published(&self) {
        let Some(handle) = self.published.take() else {
            return;
        };
        self.subscriptions.borrow_mut().retain(|_, (of, task)| {
            let held = *of == About::Handle(handle);
            if held {
                task.abort();
            }
            !held
        });
    }

    /// Answer one call. The first call naming a record waits while this connection's hold on
    /// it is decided, and is refused with why if it is not; then it is answered as any other.
    pub(super) fn call(self: &Rc<Self>, call: Call) {
        let Some((record, opened)) = self.unopened(&call.request) else {
            return self.answer(call);
        };
        let connection = Rc::clone(self);
        tokio::task::spawn_local(super::load::named(super::load::Running::Wire, async move {
            match opened
                .get_or_try_init(|| connection.open_record(record))
                .await
            {
                Ok(_) => connection.answer(call),
                Err(error) => {
                    let _ = connection.frames.send(HostFrame::Reply {
                        id: call.id,
                        result: Err(error),
                    });
                }
            }
        }));
    }

    /// Answer one call on what this connection holds. A reply, and the events a subscription it
    /// starts delivers, take the outgoing queue in that order; a call that waits (a workspace's
    /// change) answers when done.
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per request answered once its work is done"
    )]
    fn answer(self: &Rc<Self>, Call { id, request }: Call) {
        let started = tilo_clock::now();
        let asked = asked_of(&request);
        let kind = kind_of(asked, &request);
        let answer: std::pin::Pin<Box<dyn Future<Output = Result<Reply, String>>>> = match request {
            Operation::Workspace { record, seen } => {
                let memberships = self
                    .service
                    .as_ref()
                    .and_then(|service| service.state.services.workspace_memberships.clone());
                let workspace = CrdtRoute::from_channel_key(&record).cluster_id;
                Box::pin(async move {
                    Ok(Reply::Workspace(match (memberships, seen) {
                        (Some(memberships), Some(seen)) => {
                            memberships.workspace_status_change(&workspace, seen).await
                        }
                        (Some(memberships), None) => memberships.workspace_status(&workspace),
                        (None, _) => runtime_collab::WorkspaceStatus::default(),
                    }))
                })
            }
            Operation::Publish {
                record,
                publication:
                    Publication::Effect {
                        resource,
                        action,
                        update,
                    },
            } => {
                let recorded = self.channel(&record).and_then(|session| {
                    let update = serde_json::from_str(&update).map_err(|e| e.to_string())?;
                    session
                        .record_local_effect_dispatch(&resource, &action, &update)
                        .map_err(|e| e.to_string())
                });
                Box::pin(async move {
                    recorded?.await.map_err(Refusal::refusal)?;
                    Ok(Reply::Done)
                })
            }
            Operation::Changed { record, of, after } => {
                let change = self
                    .channel(&record)
                    .and_then(|session| session.change(of, after).map_err(|e| e.to_string()));
                Box::pin(async move { Ok(Reply::Changed(change?.await)) })
            }
            Operation::Command {
                record,
                service,
                body,
                on_behalf_of,
            } => match self.channel(&record) {
                Ok(session) => session.command(service, &body, &on_behalf_of),
                Err(error) => Box::pin(std::future::ready(Err(error))),
            },
            Operation::Invocation {
                record,
                id: invocation,
                call,
            } => {
                let answer = self
                    .channel(&record)
                    .map(|session| session.invocation_call(invocation, call));
                Box::pin(async move { answer?.await.map_err(Refusal::refusal) })
            }
            Operation::Settings { record, call } => {
                let answer = self
                    .channel(&record)
                    .map(|session| session.settings_call(call));
                Box::pin(async move { answer?.await.map_err(Refusal::refusal) })
            }
            Operation::LiveActivity { record, call } => {
                let answer = self
                    .channel(&record)
                    .map(|session| session.live_activity_call(call));
                Box::pin(async move { answer?.await.map_err(Refusal::refusal) })
            }
            Operation::Admit { .. } => Box::pin(async {
                Err(Refusal::refusal(
                    "local document action admission is not supported".to_owned(),
                ))
            }),
            Operation::Snapshot { services, resource } => {
                let asking = self
                    .holds_published(services)
                    .and_then(|()| self.publishing());
                Box::pin(async move {
                    let publishing = asking?;
                    super::published::read(Ok(publishing
                        .published
                        .snapshot(&publishing.caller, &resource)))
                    .await
                })
            }
            Operation::Invoke {
                services,
                resource,
                action,
                arguments,
            } => Box::pin(super::published::invoke(
                self.holds_published(services)
                    .and_then(|()| self.publishing())
                    .map(|publishing| {
                        publishing.published.invoke(
                            &publishing.caller,
                            &resource,
                            &action,
                            arguments,
                        )
                    }),
            )),
            request => {
                let result = self.dispatch(id, request);
                super::load::noted(&kind, tilo_clock::now().saturating_duration_since(started));
                let _ = self.frames.send(HostFrame::Reply { id, result });
                return;
            }
        };
        let frames = self.frames.clone();
        let before = tilo_clock::now().saturating_duration_since(started);
        tokio::task::spawn_local(super::load::named(super::load::Running::Wire, async move {
            let began = tilo_clock::now();
            let result = super::load::timed(kind.clone(), before, answer).await;
            let took = tilo_clock::now().saturating_duration_since(began);
            // A wait for what changes answers when it changes, however long that takes.
            if took >= SLOW_CALL && !matches!(asked, "changed" | "workspace") {
                // Which command it was ([`kind_of`]): the service a slow command waited on.
                tracing::info!(
                    id,
                    asked,
                    %kind,
                    took_ms = took.as_millis(),
                    "the broker took long over a call"
                );
            }
            if frames.send(HostFrame::Reply { id, result }).is_err() {
                tracing::warn!(id, "a call's answer found its connection gone");
            }
        }));
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm per request the provider answers at once"
    )]
    #[allow(
        clippy::significant_drop_tightening,
        reason = "a subscription's channel is held while its feed is opened"
    )]
    fn dispatch(self: &Rc<Self>, id: u64, request: Operation) -> Result<Reply, String> {
        match request {
            // An app's word of its person is said on the connection its launcher handed it,
            // never here: a call of an earlier build says so.
            Operation::RetiredSay { .. } => {
                Err("an app's presence is said on the connection its launcher hands it".into())
            }
            Operation::Publish {
                publication: Publication::Effect { .. },
                ..
            }
            | Operation::Workspace { .. }
            | Operation::Command { .. }
            | Operation::Changed { .. }
            | Operation::Invocation { .. }
            | Operation::Settings { .. }
            | Operation::LiveActivity { .. }
            | Operation::Admit { .. } => Err("answered when done".into()),
            // Both are answered by `call`, which waits for the session.
            Operation::Snapshot { .. } | Operation::Invoke { .. } => {
                Err("answered when done".into())
            }
            Operation::Publish {
                record,
                publication: Publication::Report(report),
            } => {
                let session = self.channel(&record)?;
                let reported = session.report(&session.route().app_id, report);
                drop(session);
                reported.map_err(Refusal::refusal)?;
                Ok(Reply::Done)
            }
            Operation::Publish {
                record,
                publication: Publication::Surface(delta),
            } => {
                let delta = serde_json::from_str(&delta)
                    .map_err(|error| format!("invalid surface change: {error}"))?;
                let session = self.channel(&record)?;
                let published = session.publish_surface(&session.route().app_id, &delta);
                drop(session);
                published.map_err(Refusal::refusal)?;
                Ok(Reply::Done)
            }
            Operation::Publish {
                record,
                publication: Publication::Content { hash, bytes },
            } => {
                self.channel(&record)?
                    .offer_content(&hash, &bytes)
                    .map_err(Refusal::refusal)?;
                Ok(Reply::Done)
            }
            Operation::Read {
                record,
                read: Read::Content { hash },
            } => {
                self.channel(&record)?
                    .want_content(&hash)
                    .map_err(Refusal::refusal)?;
                Ok(Reply::Done)
            }
            Operation::Subscribe { record, topic } => {
                if self.subscriptions.borrow().contains_key(&id) {
                    return Err(format!("subscription {id} is already live"));
                }
                let session = self.channel(&record)?;
                let frames = self.frames.clone();
                let failed = Refusal::refusal;
                let task = match topic {
                    Topic::Context => {
                        let feed = session.context_feed().map_err(failed)?;
                        tokio::task::spawn_local(super::load::named(
                            super::load::Running::Pump,
                            pump(feed, id, frames, |update| Some(Event::Context(update))),
                        ))
                    }
                    Topic::Invocations { stable_ids } => {
                        let (stream, end) = session.invocation_feed(stable_ids).map_err(failed)?;
                        self.invocation_ends.borrow_mut().insert(id, end);
                        tokio::task::spawn_local(super::load::named(
                            super::load::Running::Pump,
                            pump_pulled(stream, id, frames, Event::Invocation),
                        ))
                    }
                    Topic::Content => {
                        let feed = session.subscribe_content().map_err(failed)?;
                        tokio::task::spawn_local(super::load::named(
                            super::load::Running::Pump,
                            pump(
                                feed,
                                id,
                                frames,
                                |news: tilo_workspace_service::content::ContentNews| {
                                    Some(Event::Content {
                                        hash: news.hash,
                                        state: news.state,
                                        bytes: news.bytes,
                                    })
                                },
                            ),
                        ))
                    }
                };
                self.subscriptions
                    .borrow_mut()
                    .insert(id, (About::Record(record.key), task.abort_handle()));
                Ok(Reply::Subscribed)
            }
            Operation::Answer { ask, answer } => {
                let waiting = self
                    .asks
                    .borrow_mut()
                    .remove(&ask)
                    .ok_or_else(|| format!("no ask {ask} is waiting"))?;
                let _ = waiting.send(answer);
                Ok(Reply::Done)
            }
            Operation::Publish {
                record,
                publication: Publication::Directory,
            } => {
                self.channel(&record)?
                    .publish_directory(Rc::new(WireDirectory {
                        connection: Rc::downgrade(self),
                        record: record.key,
                    }))
                    .map_err(Refusal::refusal)?;
                Ok(Reply::Done)
            }
            Operation::Unsubscribe { subscription } => {
                // An app that asks for no more invocations is still handed every one already
                // addressed to it, then told the stream ended: it answers them before it goes,
                // so none is left with an outcome nobody knows.
                let ended = self.invocation_ends.borrow_mut().remove(&subscription);
                if let Some(end) = ended {
                    end.finish();
                    self.subscriptions.borrow_mut().remove(&subscription);
                    return Ok(Reply::Done);
                }
                let (_, task) = self
                    .subscriptions
                    .borrow_mut()
                    .remove(&subscription)
                    .ok_or_else(|| format!("no subscription {subscription}"))?;
                task.abort();
                Ok(Reply::Done)
            }
            Operation::Services => {
                self.publishing()?;
                Ok(Reply::Opened(self.open_published()))
            }
            Operation::Watch { services, resource } => {
                self.holds_published(services)?;
                let publishing = self.publishing()?;
                if self.subscriptions.borrow().contains_key(&id) {
                    return Err(format!("subscription {id} is already live"));
                }
                let (readings, deliveries) = mpsc::unbounded_channel();
                let watch = publishing
                    .published
                    .watch(&publishing.caller, &resource, readings)?;
                let task = super::published::serving(
                    publishing.published,
                    watch,
                    deliveries,
                    self.frames.clone(),
                    id,
                );
                self.subscriptions
                    .borrow_mut()
                    .insert(id, (About::Handle(services), task));
                Ok(Reply::Subscribed)
            }
            Operation::Close { handle } => {
                if self.published.get() == Some(handle) {
                    self.close_published();
                    return Ok(Reply::Done);
                }
                Err(format!("no handle {} on this connection", handle.0))
            }
            Operation::Leave { record } => {
                self.leave(&record);
                Ok(Reply::Done)
            }
        }
    }
}

/// Deliver `feed` as the subscription `subscription`'s events until it
/// ends, then say why.
async fn pump<T>(
    mut feed: Feed<T>,
    subscription: u64,
    frames: mpsc::UnboundedSender<HostFrame>,
    event: impl Fn(T) -> Option<Event>,
) {
    let reason = loop {
        match feed.next().await {
            Ok(Some(item)) => {
                let Some(event) = event(item) else {
                    continue;
                };
                if frames
                    .send(HostFrame::Event {
                        subscription,
                        event,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Ok(None) => break "the channel's fanout closed".to_owned(),
            Err(error) => break error.refusal(),
        }
    };
    let _ = frames.send(HostFrame::Ended {
        subscription,
        reason,
    });
}

/// A stream the broker pulls one item at a time.
trait Pulled {
    type Item;
    async fn pull(&self) -> Result<Self::Item, BrokerError>;
}

impl Pulled for InvocationStreamServer {
    type Item = runtime_collab::wire::Invocation;
    async fn pull(&self) -> Result<Self::Item, BrokerError> {
        self.next().await?.on_wire()
    }
}

async fn pump_pulled<S: Pulled>(
    stream: S,
    subscription: u64,
    frames: mpsc::UnboundedSender<HostFrame>,
    event: impl Fn(S::Item) -> Event,
) {
    let reason = loop {
        match stream.pull().await {
            Ok(item) => {
                let event = event(item);
                if frames
                    .send(HostFrame::Event {
                        subscription,
                        event,
                    })
                    .is_err()
                {
                    return;
                }
            }
            Err(error) => break error.refusal(),
        }
    };
    let _ = frames.send(HostFrame::Ended {
        subscription,
        reason,
    });
}

type NextCall<R> = (R, Result<Option<Call>, wire_frame::FrameError>);

async fn next_call<R: AsyncRead + Unpin>(mut reader: R) -> NextCall<R> {
    let call = FRAMING.read_value_async(&mut reader).await;
    (reader, call)
}

/// Serve `connection` until the endpoint hangs up. Must run on a
/// `LocalSet`; dropping the future ends the connection's subscriptions.
pub(super) async fn serve<R, W>(
    connection: Rc<WireConnection>,
    mut outgoing: mpsc::UnboundedReceiver<HostFrame>,
    reader: R,
    mut writer: W,
) -> Result<(), wire_frame::FrameError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    use tokio::io::AsyncWriteExt as _;
    let mut next = Box::pin(next_call(reader));
    loop {
        tokio::select! {
            (reader, call) = &mut next => {
                let Some(call) = call? else {
                    return Ok(());
                };
                connection.call(call);
                next = Box::pin(next_call(reader));
            }
            Some(frame) = outgoing.recv() => {
                FRAMING.write_value_async(&mut writer, &frame).await?;
                writer.flush().await?;
            }
        }
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod wire_tests;

/// What an endpoint is told of a refusal: its reason, without the kind of
/// error the broker carried it as.
pub(super) trait Refusal {
    fn refusal(self) -> String;
}

impl Refusal for BrokerError {
    fn refusal(self) -> String {
        self.reason
    }
}

impl Refusal for String {
    fn refusal(self) -> String {
        self
    }
}

/// An answer already given.
fn ready<T: 'static>(answer: T) -> Answer<T> {
    Box::pin(std::future::ready(Ok(answer)))
}

/// The app's remote-action `message` refused with `error`.
fn refusal(
    message: &tilo_actions::remote::RemoteActionMessage,
    error: tilo_actions::remote::ActionCallError,
) -> Result<Answer<tilo_actions::remote::RemoteActionMessage>, BrokerError> {
    tilo_actions::remote::refuse(message, error)
        .map(ready)
        .ok_or_else(|| BrokerError::failed("only remote-action requests are answered".into()))
}

/// What an app is told when a call it was working on names nobody any more, so no password is
/// released for it.
const SERVING_NOBODY: &str =
    "This app was working on a call whose sender left, so no password was released.";

/// What an app working for more than one run or agent at once is told when it asks for a
/// password: either could be asking.
const SERVING_SEVERAL: &str =
    "This app is working for more than one run or agent, so no password was released.";
