//! The app wire apps reach this session's services on: one published side for all of them, and the
//! keys, authority and turns the loop answers their calls with.

use std::cell::RefCell;
use std::rc::Rc;

use tilo_actions::{ActionAddress, ApiError, ResourceSpec};
use tilo_compositor::Error;
use tilo_service::Started;
use tilo_session_core::surfaces::{Published, Surfaces};
use tilo_ui_base::host_operation::ResourceOperationStart;

use tilo_app_host::collab_broker::FanoutState;

use crate::app_wire::AppWire;
use crate::{
    AppSocket, Options, Service, Services, activity, activity_provider, app_wire, surfaces,
};

/// What a service answered, as a caller of the action protocol reads it. Work that answers later
/// is taken: it goes on, and what it changes lands in the readings.
pub(crate) fn answered(started: Started) -> ResourceOperationStart {
    match started {
        Started::Done(output) => ResourceOperationStart::Completed(output),
        Started::Accepted | Started::Later(_) => ResourceOperationStart::Accepted,
    }
}

/// The system services' published side, on the app wire like every hosted surface: one action
/// host for all of them.
struct ServiceSurface {
    services: Rc<RefCell<Services>>,
    /// Where what the person pressed and was refused once its work ended is kept for them to see.
    served: std::sync::Arc<ServedServices>,
}

/// A surface app reaches the desktop's actions exactly as a person's palette does: through the app wire
/// over every surface it hosts.
impl surfaces::ActionApi for tilo_session_core::surfaces::Surfaces {
    fn resources(&mut self) -> Vec<ResourceSpec> {
        tilo_session_core::surfaces::Surfaces::resources(self)
    }

    fn invoke(
        &mut self,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<ResourceOperationStart, ApiError> {
        tilo_session_core::surfaces::Surfaces::invoke(
            self,
            address,
            arguments,
            &mut tilo_session_core::surfaces::Look::none(),
        )
    }
}

impl Published for ServiceSurface {
    fn resources(&mut self) -> Vec<ResourceSpec> {
        self.services.borrow().resources()
    }

    /// The lock screen asks the session through here while it is locked, so the services stay
    /// off the app wire; only the lock's own resource is offered then.
    fn serves_while_locked(&self) -> bool {
        true
    }

    fn locked_resources(&mut self) -> Vec<ResourceSpec> {
        self.services
            .borrow()
            .resources()
            .into_iter()
            .filter(|resource| resource.id.as_str() == crate::lock_service::LOCK)
            .collect()
    }

    fn revision(&self) -> Option<u64> {
        Some(self.services.borrow().revision())
    }

    fn invoke(
        &mut self,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        _look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> Result<ResourceOperationStart, ApiError> {
        // The person's own act on the session's surfaces, which this session draws and whose
        // input it reads: what the action's code calls of its own app runs as theirs, as a press
        // in the app's window does, and only a rule that asks them first still waits for them.
        let invoked = tilolang_tilo::page::answering((None, true), || {
            self.services
                .borrow_mut()
                .invoke(&address.resource, &address.action, arguments)
        });
        match invoked {
            // Its work goes on (a run that waits on what it called): a refusal once it ends is
            // theirs to see on the shell, in the words it came with.
            Some(Ok(Started::Later(later))) => {
                let served = std::sync::Arc::clone(&self.served);
                later.then(move |landed| {
                    if let Some(Err(error)) = landed {
                        served.refuse(&error.to_string());
                    }
                });
                Ok(ResourceOperationStart::Accepted)
            }
            Some(started) => started.map(answered),
            None => Err(ApiError::Unknown(address.clone())),
        }
    }

    /// An agent's or a script's invocation reaches the service as theirs, so the change a record's
    /// model makes is attributed to them, not to the person the service runs for.
    fn invoke_as(
        &mut self,
        actor: &tilo_actions::Actor,
        address: &ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        _look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> Result<ResourceOperationStart, ApiError> {
        let invoker = tilo_actions::ActionInvoker::admitted(&actor.clone().into());
        match self.services.borrow_mut().invoke_by(
            &invoker,
            "",
            &address.resource,
            &address.action,
            arguments,
        ) {
            Some(started) => started.map(answered),
            None => Err(ApiError::Unknown(address.clone())),
        }
    }

    fn accessible_labels(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// What the app wire decides against on the collaboration side: the client to the person's peer
/// network when there is one, and the device's daemon its apps are handed to.
pub(crate) struct Collaboration<'a> {
    pub sync: Option<&'a crate::sync::Client>,
    /// The shell link the device's daemon handed this session, or why it has none.
    pub daemon: tilo_app_host::services::DeviceDaemon,
    /// How the person's workspaces stand, as the device's daemon publishes them, and the actions
    /// that change them.
    pub view: Option<std::sync::Arc<crate::workspace_view::WorkspaceView>>,
    /// What the apps that have a record open are handed: the one this session hands a sibling's
    /// writes to, so those reach the apps on the route this device's own writes do.
    pub fanout: std::sync::Arc<FanoutState>,

    /// What notes the workspaces' records changing, for the roles that follow them.
    pub records: Option<std::sync::Arc<crate::resource_index::RecordChanges>>,
    /// The session's own actions, as the daemon's endpoint and its agents ask them.
    pub session_actions: Option<std::sync::Arc<crate::session_actions::SessionActions>>,
    /// The person's settings, offered where Settings' window invokes them: the provider its
    /// controls name, answered by the session's settings service.
    pub settings_steps: Option<std::sync::Arc<crate::settings_steps::SettingsSteps>>,
    /// What the session's loop answers the daemon's seat: the desktop's one search, which a
    /// program of the person's that this session hands the daemon finds through, and a level of
    /// the services' records, which the daemon lists them by.
    pub services: Option<std::sync::Arc<crate::session_services::SessionServices>>,
}

/// Where this session's apps reach its services, when it serves them: the
/// socket the launcher hands them, or the one it was told to serve.
///
/// # Errors
///
/// The services root the launcher hands apps could not be made this user's.
fn app_wire_path(options: &Options) -> Result<Option<std::path::PathBuf>, Error> {
    Ok(match &options.app_socket {
        AppSocket::Off => return Ok(None),
        AppSocket::Launcher => {
            // The launcher hands an app the socket under the services root,
            // which only its owner may reach.
            launcher::services::ensure_services_root()?;
            Some(launcher::services::collab_socket())
        }
        AppSocket::At(path) => Some(path.clone()),
    })
}

/// What the app wire takes from the session: who keeps its agents and the sessions they work in.
pub(crate) struct Knitted {
    pub(crate) agents: Option<std::sync::Arc<crate::agents::Roster>>,
    pub(crate) agent_sessions: Option<std::sync::Arc<crate::agent_sessions::AgentSessions>>,
}

/// The app wire the apps read and invoke this session's services on, when it serves one: the socket
/// the launcher hands its apps, each connection attested here and handed to the device's daemon,
/// and the link the loop answers their calls through. What only this seat answers is served to
/// the daemon on the shell's link. A session the daemon handed no shell link serves its apps
/// nothing, and says why.
pub(crate) fn start_app_wire(
    options: &Options,
    live_activities: &std::sync::Arc<runtime_collab::LiveActivities>,
    activity: &activity::Activity,
    services: &Knitted,
    collaboration: Collaboration<'_>,
    notices: &Rc<RefCell<crate::notifications::SessionNotifications>>,
) -> Result<Option<AppWire>, Error> {
    let Collaboration {
        sync,
        daemon,
        view,
        fanout,
        records,
        session_actions,
        settings_steps,
        services: session_services,
    } = collaboration;
    let Some(path) = app_wire_path(options)? else {
        return Ok(None);
    };
    let shell = match daemon {
        Ok(shell) => shell,
        Err(reason) => {
            tracing::error!(%reason, "this session serves its apps nothing");
            // What the person does here reaches no other device: the apps' collaboration and
            // their work with the people in the workspace are gone with the link, so they are
            // told why rather than finding an empty roster.
            crate::notifications::RoleNotices::of(notices)
                .show(&crate::notices::collab_unavailable_notice(&reason));
            return Ok(None);
        }
    };
    let link = app_wire::Link::new(options.wake.handle());
    link.runs_for(&options.person);
    // The workspace's activity as this session's apps read it: the shell's own model.
    let activity_wire = activity_provider::wire(activity.requests());
    activity.serve_apps(std::sync::Arc::clone(&activity_wire));
    // Calls run over the peer network: an app joins a channel through the service, the
    // session says the channel in its presence, and what the workspace says of its calls is what
    // the app's channels show.
    let calls = crate::calls::Calls::new();
    let calls_service = calls_service(sync, view.as_ref(), &calls, options);
    // Files' clipboard lives beside the link, its copies reaching the compositor's loop alike.
    let file_clipboard = std::sync::Arc::new(crate::file_clipboard::NativeFileClipboard::new(
        options.wake.handle(),
    ));
    // What Browser's asks for vault items are answered with: kept here as well, so a session
    // that holds a workspace's Browser can say so and name who asks its server.
    let item_lending = std::sync::Arc::new(crate::item_lending::ItemLending::default());
    // The device's one dispatch as this session's person, over the shell's link: what the
    // session's own callers (its automations, its agent servers, the palette's actions) and the
    // person's other devices reach the workspaces through.
    let dispatch = std::sync::Arc::new(shell.dispatch());
    // The Workspace package's own actions (`workspace/content`) run on that dispatch, where the
    // workspace's governance publishes them: an app's call on the package's roots goes there.
    link.dispatching(
        std::sync::Arc::clone(&dispatch) as std::sync::Arc<dyn crate::app_wire::WorkspaceActions>
    );
    // What only this seat answers is served on that dispatch under the ids apps call it by.
    let seat = crate::session_providers::serve_on(
        &shell,
        crate::session_providers::SeatProviders {
            activity: std::sync::Arc::clone(&activity_wire),
            machines: crate::machine_steps::MachineSteps::session(view.clone()),
            models: crate::model_steps::ModelSteps::session(view.clone()),
            settings: settings_steps,
            offers: crate::device_offers::session(
                session_actions.clone(),
                std::sync::Arc::clone(&options.launches),
            ),
        },
    );
    // The device's migrations read and write the person's own files: the steps run here, in their
    // session, where the device's daemon acts as another account.
    crate::migrations::serve(&shell, view.as_deref());
    // The device's daemon serves this session's apps: each connection is attested here and
    // handed to it, and what only this seat answers is served to it on the shell's link.
    link.admitting(std::sync::Arc::clone(&options.launches));
    options.launches.watching(options.lists.clone());
    crate::seat_services::serve_on(
        shell.clone(),
        seat_parts(SeatInputs {
            options,
            live_activities,
            link: &link,
            calls_service: calls_service.as_ref(),
            records,
            view: view.as_ref(),
            shell: &shell,
            file_clipboard: &file_clipboard,
            item_lending: &item_lending,
            agents: services
                .agents
                .clone()
                .zip(services.agent_sessions.clone())
                .map(|(roster, sessions)| crate::seat_services::SeatAgents {
                    roster,
                    sessions,
                    wake: options.wake.handle(),
                }),
            services: session_services,
        }),
    );
    // The session's own actions, as the daemon's endpoint and its agents ask them of the
    // layout, the windows and the notices.
    if let Some(actions) = &session_actions {
        actions.serve_on(shell.clone());
    }
    // The daemon decides every launch this session starts, over the same link, and orders it the
    // ones it decided for callers of its own.
    options.launches.link(shell.clone());
    options.launches.follow_orders();
    let socket = crate::app_socket::serve(&path, std::sync::Arc::clone(&options.launches), shell)?;
    // No call outlives the daemon that knew it: a lane a session that ended left behind would
    // let the next launch's app send without one.
    launcher::egress_proxy::forget_calls(
        &launcher::dbus_proxy::session_runtime_dir().join("tilo/net"),
    );
    Ok(Some(AppWire {
        call_lane: std::sync::Mutex::new(None),
        call_card: std::sync::Mutex::default(),
        dispatch: Some(dispatch),
        seat: Some(seat),
        link,
        path,
        _socket: socket,
        calls,
        calls_service,
        carets: crate::carets::Carets::new(fanout, options.wake.handle()),
        file_clipboard,
        item_lending,
    }))
}

/// What [`seat_parts`] builds the seat's services from.
struct SeatInputs<'a> {
    options: &'a Options,
    live_activities: &'a std::sync::Arc<runtime_collab::LiveActivities>,
    link: &'a std::sync::Arc<app_wire::Link>,
    calls_service: Option<&'a tilo_native_media::NativeMediaService>,
    records: Option<std::sync::Arc<crate::resource_index::RecordChanges>>,
    view: Option<&'a std::sync::Arc<crate::workspace_view::WorkspaceView>>,
    shell: &'a runtime_collab::ShellClient,
    file_clipboard: &'a std::sync::Arc<crate::file_clipboard::NativeFileClipboard>,
    item_lending: &'a std::sync::Arc<crate::item_lending::ItemLending>,
    agents: Option<crate::seat_services::SeatAgents>,
    services: Option<std::sync::Arc<crate::session_services::SessionServices>>,
}

/// What only this seat answers for the apps the device's daemon serves: the screen, the sound,
/// the calls, the person's settings and keys, the windows this session opened, and the person's
/// account credentials in the vault this session opens.
fn seat_parts(inputs: SeatInputs<'_>) -> crate::seat_services::SeatParts {
    let SeatInputs {
        options,
        live_activities,
        link,
        calls_service,
        records,
        view,
        shell,
        file_clipboard,
        item_lending,
        agents,
        services,
    } = inputs;
    // This person's settings on this device: each app reaches its own entries and the shared
    // sections, and a display change is written here too.
    let settings = settings_store::source();
    let display_control = settings.as_ref().map(|source| {
        std::sync::Arc::new(crate::display_control::DisplayControl::native(
            std::sync::Arc::clone(source),
        )) as std::sync::Arc<dyn tilo_app_host::services::DisplayControlServices>
    });
    crate::seat_services::SeatParts {
        #[cfg(target_os = "linux")]
        audio_output: Some(std::sync::Arc::new(
            crate::audio_output::AppAudioOutput::new(),
        )),
        #[cfg(not(target_os = "linux"))]
        audio_output: None,
        call_media: calls_service.map(|media| {
            std::sync::Arc::new(media.clone())
                as std::sync::Arc<dyn tilo_app_host::services::CallMediaServices>
        }),
        continuations: options.launches.notes(),
        records,
        published: std::sync::Arc::clone(link) as _,
        workspace_nodes: crate::workspace_nodes::WorkspaceNodes::service(view),
        settings,
        display_control,
        live_activities: std::sync::Arc::clone(live_activities),
        launches: Some(std::sync::Arc::clone(&options.launches)),
        keyboard_shortcuts: crate::keyboard_shortcuts::servable(),
        service_sessions: view.map(|view| {
            std::sync::Arc::new(crate::service_sessions::ServiceSessions::new(
                std::sync::Arc::clone(view),
                std::sync::Arc::clone(item_lending),
                tilo_session_client::daemon_documents::DaemonShell::new(
                    Ok(shell.clone()),
                    tilo_rt::app().handle().clone(),
                ),
            ))
                as std::sync::Arc<dyn tilo_app_host::services::BrowserServiceSessionServices>
        }),
        file_clipboard: Some(std::sync::Arc::clone(file_clipboard)),
        agents,
        services,
        home: options.search.home.clone(),
    }
}

/// The calls the apps reach on this session's peer network, or none when it has no endpoint.
fn calls_service(
    sync: Option<&crate::sync::Client>,
    view: Option<&std::sync::Arc<crate::workspace_view::WorkspaceView>>,
    calls: &std::sync::Arc<crate::calls::Calls>,
    options: &Options,
) -> Option<tilo_native_media::NativeMediaService> {
    let sync = sync?;
    calls.follow(sync, None);
    let service = tilo_native_media::NativeMediaService::new();
    // A call's stream runs on the workspace's live session, sealed with the workspace's channel
    // keys and admitted by the workspace's governance: what every member of the workspace needs to
    // be in the channel's call.
    let roster = view.map_or_else(
        || {
            std::sync::Arc::new(|_: &str| Vec::new())
                as std::sync::Arc<dyn Fn(&str) -> Vec<[u8; 32]> + Send + Sync>
        },
        |view| {
            let view = std::sync::Arc::clone(view);
            std::sync::Arc::new(move |workspace: &str| {
                view.roster_devices(workspace).unwrap_or_default()
            })
        },
    );
    let sources = crate::calls::Sources::carrier(
        std::sync::Arc::clone(calls),
        *sync.publisher().as_bytes(),
        // The channels' keys are the device daemon's: a call is carried once it seals through it.
        None,
        roster,
        options.asks.as_ref().map(|(asks, _)| asks.clone()),
        sync.own().user,
    );
    service.install_factory(std::sync::Arc::new(crate::calls::Factory::new(sources)));
    Some(service)
}

/// The services, published on the app wire.
pub(crate) fn mount_services(
    surfaces: &mut Surfaces,
    started: Vec<Box<dyn Service>>,
    served: &std::sync::Arc<ServedServices>,
) -> Rc<RefCell<Services>> {
    let mut services = Services::default();
    for service in started {
        services.add(service);
    }
    let services = Rc::new(RefCell::new(services));
    surfaces.add(Rc::new(RefCell::new(ServiceSurface {
        services: Rc::clone(&services),
        served: std::sync::Arc::clone(served),
    })));
    services
}

/// The provider the session's own services answer the device's dispatch under, over the shell
/// link: a press of one of their actions, and the person's answer to the question it asked.
pub(crate) const SERVICES_PROVIDER: &str = runtime_collab::wire::shell::SESSION_SERVICES;

/// One call of the session's services the device's dispatch made: what to run, as whom, and
/// where its answer goes.
/// How a service answered a call the dispatch made: at once, or once its work ends.
enum Answered {
    Now(tilo_actions::remote::InvocationReceipt),
    Later(tilo_actions::remote::Pending<Result<tilo_actions::ActionOutput, ApiError>>),
}

struct ServiceCall {
    /// Who the dispatch admitted the call from: the person, or an agent, a bot, an automation or
    /// an app acting for them. Never taken from the request.
    caller: tilo_actions::remote::Caller,
    request: tilo_actions::remote::InvokeRequest,
    reply: tokio::sync::oneshot::Sender<
        Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>,
    >,
}

/// Whether the device's dispatch serves the session's services ([`SERVICES_PROVIDER`]) yet. A
/// press of one of their actions made before it does waits for it, never dropped: the link to the
/// daemon is opened and the provider offered while the shell is already drawing, so a press can
/// reach the dispatch first.
#[derive(Clone, Debug)]
pub(crate) enum Registration {
    /// Offered no earlier than now: a press waits until it is.
    Pending,
    /// The dispatch serves them: a press goes through.
    Registered,
    /// They cannot be served this session: a press is told why rather than dropped.
    Failed(String),
}

/// The session's services as the device's dispatch calls them over the shell link. The dispatch
/// runs on the session's runtime, while the services live on its loop: a call is handed over
/// here, the loop answers it on its next pass, and the dispatch reads the answer.
pub(crate) struct ServedServices {
    calls: std::sync::Mutex<Vec<ServiceCall>>,
    wake: tilo_service::Wake,
    /// Who the person reads as asking when one of the services' actions waits for them.
    by: tilo_actions::remote::asked::AskedBy,
    /// Whether the device's dispatch serves these services, watched by a press that reached it
    /// before they were offered.
    registration: tokio::sync::watch::Sender<Registration>,
    /// What the dispatch refused of a press that was held for it, in its words, for the loop to
    /// show the person on its next pass.
    refused: std::sync::Mutex<Vec<String>>,
    /// What the services offer the dispatch, as the loop last listed them: the page the device's
    /// dispatch lists and admits calls of, offered again whenever it changes. `None` until the
    /// services are offered at all ([`serve_services`]).
    offered: tokio::sync::watch::Sender<Option<tilo_actions::remote::CataloguePage>>,
    /// How the page was last made: listed again only once the services' revision moved, and then
    /// only the rows of the services whose lists moved.
    listing: std::sync::Mutex<Option<Listing>>,
}

impl ServedServices {
    /// The services' calls answered on the loop, and who a question shows as asking.
    pub(crate) fn new(
        wake: tilo_service::Wake,
        by: tilo_actions::remote::asked::AskedBy,
    ) -> std::sync::Arc<Self> {
        let (registration, _) = tokio::sync::watch::channel(Registration::Pending);
        let (offered, _) = tokio::sync::watch::channel(None);
        std::sync::Arc::new(Self {
            calls: std::sync::Mutex::default(),
            wake,
            by,
            registration,
            refused: std::sync::Mutex::default(),
            offered,
            listing: std::sync::Mutex::default(),
        })
    }

    /// The device's dispatch serves these services from now on: a press waiting for them goes
    /// through.
    pub(crate) fn registered(&self) {
        // A press may wait before it subscribes: the value is kept for whoever asks next, even
        // with no watcher on it now.
        let _ = self.registration.send_replace(Registration::Registered);
    }

    /// The device's dispatch cannot serve these services this session, saying why: a press
    /// waiting for them is told instead of dropped.
    pub(crate) fn registration_failed(&self, reason: &str) {
        let _ = self
            .registration
            .send_replace(Registration::Failed(reason.to_owned()));
    }

    /// Wait until the device's dispatch serves these services, and say how that ended: what a
    /// press made before they were offered holds for.
    pub(crate) async fn await_registration(&self) -> Registration {
        let mut watched = self.registration.subscribe();
        loop {
            let state = watched.borrow_and_update().clone();
            match state {
                Registration::Pending => {
                    if watched.changed().await.is_err() {
                        return Registration::Failed(
                            "the session ended before its services reached the device's dispatch"
                                .to_owned(),
                        );
                    }
                }
                done => return done,
            }
        }
    }

    /// Send a press that waits for its person through `send` once the device's dispatch serves
    /// these services, and keep what it answered when it failed for the loop to show: a press
    /// made before they were offered waits, and a press the dispatch refuses is said, never
    /// dropped behind a log line.
    pub(crate) async fn deliver_press<F, Fut>(&self, send: F)
    where
        F: FnOnce() -> Fut + Send,
        Fut: std::future::Future<Output = Result<tilo_actions::remote::InvocationReceipt, String>>
            + Send,
    {
        match self.await_registration().await {
            Registration::Registered => {
                let receipt = send().await;
                // Accepted means the dispatch is holding the question for the person. Its
                // asked record shows how it ends, however long they take to answer.
                if receipt.as_ref().is_ok_and(|r| !r.status.is_terminal()) {
                    return;
                }
                if let Err(reason) = crate::followed_resource::went_by(receipt).result() {
                    self.refuse(&reason);
                }
            }
            Registration::Failed(reason) => self.refuse(&reason),
            Registration::Pending => {}
        }
    }

    /// Keep `reason`, what the dispatch refused of a held press, for the person to be told on the
    /// loop's next pass, and wake the loop to show it.
    pub(crate) fn refuse(&self, reason: &str) {
        self.refused
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(reason.to_owned());
        (self.wake)();
    }

    /// What the dispatch refused of a press it was held for since the last pass, in its words: what
    /// the loop tells the person.
    pub(crate) fn take_refused(&self) -> Vec<String> {
        std::mem::take(
            &mut *self
                .refused
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Answer every call the dispatch made since the last pass.
    pub(crate) fn serve(&self, services: &mut Services) {
        let calls = std::mem::take(
            &mut *self
                .calls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for call in calls {
            let invocation = call.request.invocation;
            match self.answer(services, &call.caller, &call.request) {
                // Its work goes on after the service answered (a run that waits on what it
                // called): the dispatch hears how it ended once it has, a refusal in its words.
                Ok(Answered::Later(later)) => later.then(move |landed| {
                    use tilo_actions::remote::{InvocationReceipt, ReceiptStatus};
                    let status = match landed {
                        Some(Ok(output)) => ReceiptStatus::Completed { output },
                        Some(Err(error)) => ReceiptStatus::Rejected {
                            error: tilo_actions::remote::ActionCallError::Refused {
                                reason: error.to_string(),
                            },
                        },
                        None => ReceiptStatus::Rejected {
                            error: tilo_actions::remote::ActionCallError::Unavailable {
                                reason: "the action's work was given up".to_owned(),
                            },
                        },
                    };
                    let _ = call
                        .reply
                        .send(Ok(InvocationReceipt { invocation, status }));
                }),
                Ok(Answered::Now(receipt)) => {
                    let _ = call.reply.send(Ok(receipt));
                }
                Err(error) => {
                    let _ = call.reply.send(Err(error));
                }
            }
        }
    }

    /// Offer the services' page again once what they publish moved and the page it makes is
    /// another: the services' revision moves with every reading, the page only with what it lists.
    /// A record a service publishes after the session started (an app's records, once they load)
    /// is listed through the dispatch as the first ones were.
    pub(crate) fn offer(&self, services: &Services) {
        let mut held = self
            .listing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(listing) = held.as_mut() else {
            return;
        };
        if listing.revision == services.revision() {
            return;
        }
        listing.revision = services.revision();
        let revision = listing.parts.list(services);
        let moved = self
            .offered
            .borrow()
            .as_ref()
            .is_none_or(|offered| offered.revision != revision);
        if !moved {
            return;
        }
        let page = listing.parts.page(revision);
        drop(held);
        self.offered.send_replace(Some(page));
    }

    /// Run `request` of the services, or say what the person is shown when it waits for them.
    /// `caller` is who the dispatch admitted it from: the person's own call runs as the person,
    /// and everything else as the caller itself, so an agent, a bot, an automation or an app
    /// never answers for the person.
    fn answer(
        &self,
        services: &mut Services,
        caller: &tilo_actions::remote::Caller,
        request: &tilo_actions::remote::InvokeRequest,
    ) -> Result<Answered, tilo_actions::remote::ActionCallError> {
        use tilo_actions::remote::{ActionCallError, InvocationReceipt, ReceiptStatus};
        let invocation = request.invocation;
        let address = &request.target.address;
        let arguments = match &request.argument {
            tilo_actions::remote::InvokeArgument::Json(arguments) => arguments.clone(),
            tilo_actions::remote::InvokeArgument::None => serde_json::Map::new(),
            tilo_actions::remote::InvokeArgument::Text(_) => {
                return Err(ActionCallError::InvalidRequest {
                    reason: "a service's action takes named arguments".to_owned(),
                });
            }
        };
        let resources = services.resources();
        let confirmed = request.approval().is_some();
        // The person's press that waits for their yes is kept as their asked record before
        // anything of it runs, as one whose contract asks is.
        if request.asks && !confirmed {
            return Err(ActionCallError::ConfirmationRequired(Box::new(
                self.facts(&resources, address),
            )));
        }
        // What the host that admitted the call attested of it: the person's approve it came back
        // with, and whether their own press made it. A tilolang service's run reads both as a
        // window's does, so what its code calls of its own runs as their act.
        let context = request.context.as_ref();
        let answering = (
            context.and_then(|context| context.approval.clone()),
            context.is_some_and(|context| context.pressed),
        );
        // The person's own call, made on their own account, is theirs, decided as theirs. Any
        // other caller is carried in as who it is — an agent, a bot, an automation, an app — with
        // the workspace the dispatch admitted it in, so a service that answers only the person
        // refuses them and an app's rows are its own there; an approval answers the same way.
        let acting = caller.acting();
        let person = acting.is_person_themselves()
            && !caller.is_session_delegated()
            && !acting.foreign_device;
        let invoker = tilo_actions::ActionInvoker::admitted(acting);
        let (resource, action) = (&address.resource, &address.action);
        let workspace = caller.workspace().unwrap_or_default();
        let started = tilolang_tilo::page::answering(answering, || match (person, confirmed) {
            (true, true) => services.invoke_confirmed(resource, action, &arguments),
            (true, false) => services.invoke(resource, action, &arguments),
            (false, true) => services.invoke_for(&invoker, workspace, resource, action, &arguments),
            (false, false) => services.invoke_by(&invoker, workspace, resource, action, &arguments),
        });
        let status = match started {
            Some(Ok(Started::Done(output))) => ReceiptStatus::Completed { output },
            // A service that queued work reports its outcome in its reading. This call ends at
            // submission. An Accepted receipt would tell the daemon to follow an invocation
            // the service does not keep, so even a successful submission would look lost.
            Some(Ok(Started::Accepted)) => ReceiptStatus::Completed {
                output: tilo_actions::ActionOutput::default(),
            },
            Some(Ok(Started::Later(later))) => return Ok(Answered::Later(later)),
            // Its contract waits for the person: the dispatch keeps the call as their asked
            // record, showing what it asks and, where Undo cannot take it back, that it cannot.
            Some(Err(ApiError::ConfirmationRequired)) if !confirmed => {
                return Err(ActionCallError::ConfirmationRequired(Box::new(
                    self.facts(&resources, address),
                )));
            }
            Some(Err(error)) => {
                return Err(ActionCallError::Refused {
                    reason: error.to_string(),
                });
            }
            None => return Err(ActionCallError::UnknownAction),
        };
        Ok(Answered::Now(InvocationReceipt { invocation, status }))
    }

    /// What the person reads before answering a call of `address`: the action by its own label,
    /// the resource it acts on, and whether Undo can take it back.
    fn facts(
        &self,
        resources: &[tilo_actions::ResourceSpec],
        address: &ActionAddress,
    ) -> tilo_actions::remote::asked::AskedFacts {
        let mut facts = tilo_actions::remote::asked::AskedFacts::by(self.by.clone());
        if let Some((owner, spec)) = tilo_actions::api::locate(resources, address) {
            facts.verb.clone_from(&spec.label);
            facts.on = Some(owner.label.trim().to_owned()).filter(|label| !label.is_empty());
            facts.destructive = !spec.contract.can_be_undone();
        }
        facts
    }
}

/// The services' calls, answered by the dispatch as the caller it admitted: what the shell
/// presses and the person approves as the person, and an agent's or an app's own call as itself.
pub(crate) struct ServicesOnDispatch {
    pub(crate) served: std::sync::Arc<ServedServices>,
    pub(crate) runtime: tokio::runtime::Handle,
}

impl tilo_actions::remote::ActionProvider for ServicesOnDispatch {
    fn serves(&self, provider: &str) -> bool {
        provider == SERVICES_PROVIDER
    }

    fn query(
        &self,
        _caller: &tilo_actions::remote::Caller,
        _query: tilo_actions::remote::CatalogueQuery,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::CataloguePage, tilo_actions::remote::ActionCallError>,
    > {
        let page = self.served.offered.borrow().clone().unwrap_or_default();
        tilo_actions::remote::Pending::ready(Ok(page))
    }

    fn invoke(
        &self,
        caller: &tilo_actions::remote::Caller,
        request: tilo_actions::remote::InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>,
    > {
        use tilo_actions::remote::ActionCallError;
        let (done, answer) = tilo_actions::remote::pending();
        let (reply, answered) = tokio::sync::oneshot::channel();
        self.served
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(ServiceCall {
                caller: caller.clone(),
                request,
                reply,
            });
        (self.served.wake)();
        self.runtime.spawn(async move {
            let served = answered.await.unwrap_or_else(|_| {
                Err(ActionCallError::Unavailable {
                    reason: "the session ended before it answered".to_owned(),
                })
            });
            done.complete(served);
        });
        answer
    }

    /// A call is answered in its receipt, so no invocation is kept to look at later.
    fn observe(
        &self,
        _caller: &tilo_actions::remote::Caller,
        _id: &tilo_actions::InvocationId,
    ) -> Option<tilo_actions::remote::InvocationState> {
        None
    }

    fn cancel(
        &self,
        _caller: &tilo_actions::remote::Caller,
        _id: &tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), tilo_actions::remote::ActionCallError>> {
        tilo_actions::remote::Pending::ready(Err(
            tilo_actions::remote::ActionCallError::UnknownInvocation,
        ))
    }
}

/// Serve the session's services on the device's dispatch over the shell link `daemon`, so the
/// shell's press of one of their actions reaches it and a call that waits for the person is kept
/// as their asked record. Without a link nothing here can be asked, and the press runs as before.
///
/// What another provider of this device answers is left out, and this one lists the rest: the
/// device's dispatch lists each address once. `seat_served` says the seat's providers are served
/// beside this one on the same link — the settings' sections ([`crate::settings_steps`]) and the
/// workspace's activity ([`crate::activity_provider`]) — and the device's nearby send is answered
/// by its daemon under `so.tilo.nearby` wherever there is a link at all. A press of any of theirs
/// still reaches the service through here, as every press does.
pub(crate) fn serve_services(
    served: std::sync::Arc<ServedServices>,
    services: &Services,
    daemon: &Result<runtime_collab::ShellClient, String>,
    seat_served: bool,
) {
    let Ok(link) = daemon else {
        // The press path is not taken without a link either, so nothing waits for one.
        return;
    };
    let Ok(runtime) = tilo_rt::try_app() else {
        tracing::warn!("the session's services reach no device dispatch");
        served.registration_failed("this session has no runtime to reach the device's dispatch");
        return;
    };
    let mut parts = PageParts::new(seat_served);
    let revision = parts.list(services);
    let page = parts.page(revision);
    *served
        .listing
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Listing {
        revision: services.revision(),
        parts,
    });
    served.offered.send_replace(Some(page.clone()));
    let mut changed = served.offered.subscribe();
    changed.mark_unchanged();
    let answering = std::sync::Arc::new(ServicesOnDispatch {
        served: std::sync::Arc::clone(&served),
        runtime: runtime.handle().clone(),
    });
    let link = link.clone();
    runtime.spawn(async move {
        let provided = match link
            .provide(
                SERVICES_PROVIDER,
                &page,
                answering as std::sync::Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>,
            )
            .await
        {
            Ok(provided) => provided,
            Err(error) => {
                tracing::warn!(
                    %error,
                    "the session's services reach no device dispatch"
                );
                served.registration_failed(&error.to_string());
                return;
            }
        };
        // A press made before now waited for this: it goes through.
        served.registered();
        drop(served);
        // Each page the loop lists from now on, in the order it listed them: the newest stands
        // for every one it took the place of before it was offered.
        while changed.changed().await.is_ok() {
            let Some(page) = changed.borrow_and_update().clone() else {
                continue;
            };
            if let Err(error) = provided.publish(&page).await {
                tracing::warn!(%error, "the device's dispatch refused what the session's services offer");
            }
        }
    });
}

/// The page the services were last offered at, and what it was made of.
struct Listing {
    /// The services' revision it was made at.
    revision: u64,
    parts: PageParts,
}

/// The rows of the page the session's services offer the device's dispatch, kept by service: a
/// reading moves the services' revision, and lists the one service it landed on again, so only
/// that service's rows are made again and the page is the same page unless they changed.
struct PageParts {
    /// Whether the page leaves the seat's own providers' resources out ([`serve_services`]).
    seat_served: bool,
    /// Per service, in the order they were added: its list's stamp
    /// ([`tilo_service::Services::each_listed`]), the rows made of it and their hash.
    services: Vec<(u64, Vec<tilo_actions::remote::CatalogueRow>, blake3::Hash)>,
}

impl PageParts {
    const fn new(seat_served: bool) -> Self {
        Self {
            seat_served,
            services: Vec::new(),
        }
    }

    /// Make again the rows of each service whose list moved since the last call, and say the
    /// page's revision: one hash of every service's rows, so a page that lists the same is the
    /// same page however often the services' readings moved.
    fn list(&mut self, services: &Services) -> String {
        let seat_served = self.seat_served;
        let kept = &mut self.services;
        let mut count = 0;
        services.each_listed(&mut |at, stamp, resources| {
            count = at.saturating_add(1);
            if kept.get(at).is_some_and(|(kept, _, _)| *kept == stamp) {
                return;
            }
            let rows = service_rows(services, resources, seat_served);
            let hash = blake3::hash(&serde_json::to_vec(&rows).unwrap_or_default());
            match kept.get_mut(at) {
                Some(slot) => *slot = (stamp, rows, hash),
                None => kept.push((stamp, rows, hash)),
            }
        });
        kept.truncate(count);
        let mut revision = blake3::Hasher::new();
        for (_, _, hash) in kept.iter() {
            revision.update(hash.as_bytes());
        }
        revision.finalize().to_hex().to_string()
    }

    /// The page of every service's rows, at `revision` ([`Self::list`]).
    fn page(&self, revision: String) -> tilo_actions::remote::CataloguePage {
        tilo_actions::remote::CataloguePage {
            revision,
            rows: self
                .services
                .iter()
                .flat_map(|(_, rows, _)| rows.iter().cloned())
                .collect(),
            exhausted: true,
            ..tilo_actions::remote::CataloguePage::default()
        }
    }
}

/// What the session's services offer the device's dispatch: every action they place, each in the
/// row of the resource it stands in, less what another provider of this device answers
/// ([`serve_services`]).
fn services_page(services: &Services, seat_served: bool) -> tilo_actions::remote::CataloguePage {
    let mut parts = PageParts::new(seat_served);
    let revision = parts.list(services);
    parts.page(revision)
}

/// The rows of one service's `resources` on the services' page ([`services_page`]).
fn service_rows(
    services: &Services,
    resources: &[tilo_actions::ResourceSpec],
    seat_served: bool,
) -> Vec<tilo_actions::remote::CatalogueRow> {
    let offered = |resource: &&tilo_actions::ResourceSpec| {
        let id = resource.id.as_str();
        // This session's mirror of a record the workspace keeps is no second owner: the
        // workspace's service publishes it, and lists it, as the app whose record it is.
        id != tilo_app_host::nearby_send::RESOURCE
            && id != crate::agents::RESOURCE
            && !(seat_served
                && (crate::settings_steps::SettingsSteps::offers(id)
                    || id == crate::activity_service::RESOURCE))
    };
    let mut rows = Vec::new();
    for resource in resources.iter().filter(offered) {
        // A record whose items its service keeps apart ([`tilo_service::Service::keeps_items`])
        // has a level below it, which a listing reads a level at a time: told without reading
        // the items, as these rows are made again whenever what the service publishes moves.
        tilo_actions::api::survey_placed_each(std::slice::from_ref(resource), &mut |mut placed| {
            placed.has_children |= services.keeps_items(&placed.action.address.resource);
            rows.push(tilo_actions::remote::CatalogueRow::for_placed_action(
                SERVICES_PROVIDER,
                SERVICES_PROVIDER,
                placed,
            ));
            true
        });
    }
    rows
}

/// The page `query` asks of the level under its parent: what the device's dispatch reads a level
/// of the session's services by, through the seat. A record whose items its service keeps apart
/// ([`tilo_service::Service::level`]) is read a level at a time; any other parent is listed from
/// the page the services offer, which holds all of it.
pub(crate) fn level_page(
    services: &mut Services,
    query: &tilo_actions::remote::CatalogueQuery,
) -> tilo_actions::remote::CataloguePage {
    use tilo_actions::remote::{CataloguePage, CatalogueRow};
    let row = |placed: &tilo_actions::api::PlacedAction| {
        CatalogueRow::for_placed_action(SERVICES_PROVIDER, SERVICES_PROVIDER, placed.clone())
    };
    let parent = query.parent_resource.as_deref().unwrap_or_default();
    let every =
        query.needle.is_empty() && query.resource_name.is_none() && query.view_resource.is_none();
    let Some((placed, more)) = services.level(
        parent,
        (query.offset(), query.page_size()),
        every,
        &mut |placed| query.admits(&row(placed)),
    ) else {
        // Only a seat's session is asked a level, so its page is the seat's.
        let offered = services_page(services, true);
        return CataloguePage::from_rows(offered.revision, offered.rows, query);
    };
    let rows = placed.iter().map(row).collect();
    CataloguePage::window(String::new(), rows, query, more)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    //! A press that reaches the device's dispatch before the session's services are offered waits
    //! for them and runs once they are; one the dispatch refuses is the person's to read.

    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Waker};

    use tilo_actions::remote::asked::AskedBy;
    use tilo_actions::remote::{ActionCallError, InvocationReceipt, ReceiptStatus};

    use super::ServedServices;

    /// The services as the session makes them, waking a loop that does nothing.
    fn serving() -> Arc<ServedServices> {
        ServedServices::new(Arc::new(|| ()), AskedBy::default())
    }

    /// The dispatch takes the press once and holds it for the person's answer.
    fn counting(
        runs: &Arc<AtomicUsize>,
    ) -> impl FnOnce() -> std::future::Ready<Result<InvocationReceipt, String>> {
        let runs = Arc::clone(runs);
        move || {
            runs.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Ok(InvocationReceipt {
                invocation: tilo_actions::InvocationId::new(),
                status: ReceiptStatus::Accepted,
            }))
        }
    }

    #[test]
    fn a_press_made_before_the_services_register_waits_and_runs_once() {
        let served = serving();
        let runs = Arc::new(AtomicUsize::new(0));
        let mut pressing = Box::pin(served.deliver_press(counting(&runs)));
        let waker = Waker::noop();
        let mut context = Context::from_waker(waker);

        assert!(
            pressing.as_mut().poll(&mut context).is_pending(),
            "the press waits for the services to be offered"
        );
        assert_eq!(
            runs.load(Ordering::SeqCst),
            0,
            "nothing runs before they are"
        );

        served.registered();
        assert!(
            pressing.as_mut().poll(&mut context).is_ready(),
            "the press goes through once they are"
        );
        assert_eq!(
            runs.load(Ordering::SeqCst),
            1,
            "the held press ran, and only once"
        );
        assert!(
            served.take_refused().is_empty(),
            "an unanswered question raises no failure notice"
        );
    }

    #[tokio::test]
    async fn a_delivered_press_reports_a_refusal_failure_or_cancellation_in_its_own_words() {
        let served = serving();
        served.registered();
        let refusal = ActionCallError::NotPermitted;
        for status in [
            ReceiptStatus::Completed {
                output: tilo_actions::ActionOutput::default(),
            },
            ReceiptStatus::Rejected {
                error: refusal.clone(),
            },
            ReceiptStatus::Failed {
                error: tilo_actions::ActionFailure {
                    code: "closed".into(),
                    message: "The window closed.".into(),
                    details: None,
                    retryable: false,
                },
            },
            ReceiptStatus::Cancelled {
                message: Some("Sharing stopped.".into()),
            },
        ] {
            let receipt = InvocationReceipt {
                invocation: tilo_actions::InvocationId::new(),
                status,
            };
            served
                .deliver_press(|| std::future::ready(Ok(receipt)))
                .await;
        }
        assert_eq!(
            served.take_refused(),
            [
                refusal.to_string(),
                "The window closed.".to_owned(),
                "Sharing stopped.".to_owned()
            ]
        );
    }

    #[test]
    fn a_press_the_dispatch_refuses_is_said_to_the_person() {
        let served = serving();
        served.registered();
        let refusal = "the dispatch did not take the call";
        let mut pressing = Box::pin(served.deliver_press(|| {
            let refusal = refusal.to_owned();
            async move { Err(refusal) }
        }));
        let waker = Waker::noop();
        let mut context = Context::from_waker(waker);
        assert!(pressing.as_mut().poll(&mut context).is_ready());

        assert_eq!(
            served.take_refused(),
            vec![refusal.to_owned()],
            "what the dispatch refused is kept for the person"
        );
        let notice = crate::notices::press_refused_notice(refusal);
        assert!(
            notice.body.contains(refusal),
            "the notice says what the dispatch did: {}",
            notice.body
        );
    }

    /// A service that records the acting of the last call it was asked in, so a test reads who a
    /// call through the app wire was decided as.
    #[derive(Default)]
    struct Recording {
        acting: Arc<std::sync::Mutex<Option<tilo_actions::Acting>>>,
    }

    impl tilo_service::Service for Recording {
        fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
            vec![
                tilo_actions::ResourceSpec::new("lamp", "test.lamp", "Lamp").with_action(
                    tilo_actions::ActionSpec::immediate_encoded(
                        "dim",
                        "Dim",
                        tilo_actions::ExecutionLocus::ClientLocal,
                        tilo_actions::EncodedAction {
                            type_id: "test.dim".into(),
                            payload: Vec::new(),
                        },
                    ),
                ),
            ]
        }

        fn read(&self, resource: &str) -> Option<serde_json::Value> {
            (resource == "lamp").then(|| serde_json::json!({}))
        }

        fn invoke(
            &mut self,
            _resource: &str,
            _action: &str,
            _arguments: &serde_json::Map<String, serde_json::Value>,
        ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
            *self
                .acting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            Ok(tilo_service::Started::Done(
                tilo_actions::ActionOutput::default(),
            ))
        }

        fn invoke_for(
            &mut self,
            invoker: &tilo_actions::ActionInvoker,
            _workspace: &str,
            _resource: &str,
            _action: &str,
            _arguments: &serde_json::Map<String, serde_json::Value>,
        ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
            *self
                .acting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(invoker.acting.clone());
            Ok(tilo_service::Started::Done(
                tilo_actions::ActionOutput::default(),
            ))
        }
    }

    /// Who a call on the app wire is decided as, reached as an app's call reaches the session
    /// in production, through the daemon's seat: the caller the host opened the instance for,
    /// else the person the session runs for, through the app the launcher named. A call that
    /// names no app is the caller the host attested: the person's own press is theirs, and an
    /// agent acting through no app stays the agent. An instance opened for the person's agent acts
    /// as it through its app, and one opened for another member reaches none of the services,
    /// which act as the person the session runs for.
    #[test]
    fn a_call_is_decided_as_the_caller_the_instance_was_opened_for_through_its_app() {
        let seat = crate::seat_services::tests::ThroughTheSeat::serving("ada");
        let decided = |app_id: &str, opened_for: Option<tilo_actions::remote::Caller>| {
            let mut services = tilo_service::Services::default();
            let acting = Arc::new(std::sync::Mutex::new(None));
            services.add(Box::new(Recording {
                acting: Arc::clone(&acting),
            }));
            let caller = tilo_app_host::services::Caller {
                app_id: app_id.to_owned(),
                workspace: "studio".to_owned(),
                opened_for,
            };
            let answered = seat.invoke(&mut services, &caller, "lamp", "dim", br"{}");
            assert!(
                matches!(answered, runtime_collab::wire::Receipt::Done(_)),
                "the call is answered: {answered:?}"
            );
            acting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
                .expect("the service saw who asked")
        };
        let app = |acting: &tilo_actions::Acting| acting.app().map(ToString::to_string);

        let person = decided(
            "",
            Some(tilo_actions::remote::Caller::authenticated(
                [7; 32], [8; 32],
            )),
        );
        assert!(person.is_person(), "the person's own press is theirs");
        assert_eq!(app(&person), None, "and names no app");

        let agent = decided(
            "",
            Some(tilo_actions::remote::Caller::local_agent("helper", "ada")),
        );
        assert!(
            agent.is_agent(),
            "an agent acting through no app stays the agent"
        );
        assert_eq!(app(&agent), None, "and names no app");

        let launched = decided("so.tilo.mail", None);
        assert_eq!(
            launched.person_id(),
            Some("ada"),
            "an app the person opened acts for the person the session runs for"
        );
        assert_eq!(
            app(&launched).as_deref(),
            Some("so.tilo.mail"),
            "through it"
        );

        let for_agent = decided(
            "so.tilo.mail",
            Some(tilo_actions::remote::Caller::local_agent("helper", "ada")),
        );
        assert!(
            for_agent.is_agent(),
            "an instance opened for an agent acts as the agent, never the person"
        );
        assert_eq!(
            app(&for_agent).as_deref(),
            Some("so.tilo.mail"),
            "through it"
        );

        let mut services = tilo_service::Services::default();
        let acting = Arc::new(std::sync::Mutex::new(None));
        services.add(Box::new(Recording {
            acting: Arc::clone(&acting),
        }));
        let for_member = tilo_app_host::services::Caller {
            app_id: "so.tilo.mail".to_owned(),
            workspace: "studio".to_owned(),
            opened_for: Some(tilo_actions::remote::Caller::authenticated(
                [9; 32], [10; 32],
            )),
        };
        let answered = seat.invoke(&mut services, &for_member, "lamp", "dim", br"{}");
        assert!(
            matches!(answered, runtime_collab::wire::Receipt::Refused { .. }),
            "an instance opened for another member never acts as the person here: {answered:?}"
        );
        assert!(
            acting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_none(),
            "and no service is asked"
        );
    }

    /// An app's call on the device's dispatch carries the workspace the dispatch admitted it in,
    /// as the app wire's does: a deadline it schedules is its own there, and the same app id
    /// admitted in another workspace cancels none of it.
    #[tokio::test]
    async fn an_apps_call_on_the_dispatch_is_its_own_in_the_workspace_it_was_admitted_in() {
        const STUDIO: &str = "8b0e8f5e-6c1f-4f4e-9d4a-1f2e3d4c5b6a";
        const HOME: &str = "2f4b8c1a-0d3e-4f5a-9b6c-7d8e9f0a1b2c";
        let notifications = tilo_notifications_service::Notifications::new();
        let mut services = tilo_service::Services::default();
        services.add(Box::new(notifications.clone()));
        let served = serving();
        let answering = super::ServicesOnDispatch {
            served: Arc::clone(&served),
            runtime: tokio::runtime::Handle::current(),
        };
        let mut ask = async |workspace: &str, resource: &str, action: &str, arguments| {
            let caller =
                tilo_actions::remote::Caller::local_app("org.example.Spy").in_workspace(workspace);
            let request = tilo_actions::remote::InvokeRequest::plain(
                tilo_actions::remote::RemoteActionTarget {
                    provider: super::SERVICES_PROVIDER.to_owned(),
                    address: tilo_actions::ActionAddress::new(resource, action),
                },
                arguments,
            );
            let answer = tilo_actions::remote::ActionProvider::invoke(&answering, &caller, request);
            served.serve(&mut services);
            answer.await.expect("the dispatch answers its call")
        };
        let serde_json::Value::Object(scheduling) = serde_json::json!({
            "app_id": "so.tilo.clocks",
            "tag": "wake",
            "title": "Wake up",
            "at_ms": 1_776_168_000_000_i64,
        }) else {
            panic!("an object");
        };
        let scheduled = ask(
            STUDIO,
            tilo_notifications_service::SCHEDULES_RESOURCE,
            "schedule",
            scheduling,
        )
        .await;
        assert!(scheduled.is_ok(), "{scheduled:?}");
        let [deadline] = notifications
            .schedules()
            .deadlines()
            .try_into()
            .expect("one deadline");
        assert_eq!(deadline.app_id, "org.example.Spy", "under the app's own id");
        assert_eq!(
            deadline.workspace, STUDIO,
            "in the workspace it was admitted in"
        );

        let row = tilo_notifications_service::schedule_resource(&deadline.token);
        let elsewhere = ask(HOME, &row, "cancel", serde_json::Map::new()).await;
        assert!(
            !matches!(
                elsewhere,
                Ok(tilo_actions::remote::InvocationReceipt {
                    status: tilo_actions::remote::ReceiptStatus::Completed { .. },
                    ..
                })
            ),
            "the same app id admitted in another workspace cancels nothing: {elsewhere:?}"
        );
        assert_eq!(
            notifications.schedules().deadlines().len(),
            1,
            "the deadline stays"
        );
    }

    /// A service publishing one resource with one action, whose label a test changes, that
    /// counts how often it is listed and says a reading landed on its next poll once told to.
    struct Lamp {
        id: &'static str,
        label: Arc<std::sync::Mutex<&'static str>>,
        listed: Arc<AtomicUsize>,
        moves: Arc<std::sync::atomic::AtomicBool>,
    }

    impl tilo_service::Service for Lamp {
        fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
            self.listed.fetch_add(1, Ordering::SeqCst);
            let label = *self
                .label
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            vec![
                tilo_actions::ResourceSpec::new(self.id, "test.lamp", label).with_action(
                    tilo_actions::ActionSpec::immediate_encoded(
                        "dim",
                        "Dim",
                        tilo_actions::ExecutionLocus::ClientLocal,
                        tilo_actions::EncodedAction {
                            type_id: "test.dim".into(),
                            payload: Vec::new(),
                        },
                    ),
                ),
            ]
        }

        fn read(&self, _resource: &str) -> Option<serde_json::Value> {
            None
        }

        fn invoke(
            &mut self,
            _resource: &str,
            _action: &str,
            _arguments: &serde_json::Map<String, serde_json::Value>,
        ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
            self.moves.store(true, Ordering::SeqCst);
            Ok(tilo_service::Started::Accepted)
        }

        fn poll(&mut self) -> bool {
            self.moves.swap(false, Ordering::SeqCst)
        }
    }

    /// A service whose answer lands in a reading has no invocation to follow over the shell
    /// link. Its receipt ends at submission, and only a call the service took reaches that point.
    #[tokio::test]
    async fn a_queued_command_is_answered_and_one_awaiting_consent_stays_unqueued() {
        use tilo_actions::remote::{
            ActionProvider as _, Caller, InvokeRequest, RemoteActionTarget,
        };

        let mut services = tilo_service::Services::default();
        services.add(Box::new(Lamp {
            id: "desk",
            label: Arc::new(std::sync::Mutex::new("Desk lamp")),
            listed: Arc::default(),
            moves: Arc::default(),
        }));
        let provider = super::ServicesOnDispatch {
            served: serving(),
            runtime: tokio::runtime::Handle::current(),
        };
        let mut ask = |action: &str, asks| {
            let target = RemoteActionTarget {
                provider: super::SERVICES_PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new("desk", action),
            };
            let mut request = InvokeRequest::plain(target, serde_json::Map::new());
            request.asks = asks;
            let answer = provider.invoke(&Caller::local_person("ada"), request);
            provider.served.serve(&mut services);
            (answer, services.poll())
        };
        let (question, moved) = ask("dim", true);
        assert!(!moved);
        assert!(matches!(
            question.await,
            Some(Err(ActionCallError::ConfirmationRequired(_)))
        ));
        let (missing, moved) = ask("gone", false);
        assert!(!moved);
        assert!(matches!(
            missing.await,
            Some(Err(ActionCallError::UnknownAction))
        ));
        let (queued, moved) = ask("dim", false);
        assert!(moved);
        assert!(matches!(
            queued.await,
            Some(Ok(InvocationReceipt {
                status: ReceiptStatus::Completed { .. },
                ..
            }))
        ));
    }

    /// The services' page is made again of the rows of the service a reading landed on only, and
    /// stays the same page while what it lists stands: a reading moves the services' revision at
    /// every pass a busy service takes one in, and every other service's rows are kept.
    #[test]
    fn a_reading_makes_again_only_its_services_rows_of_the_page() {
        let (busy_listed, still_listed) =
            (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (busy_label, moves) = (
            Arc::new(std::sync::Mutex::new("Desk lamp")),
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        let mut services = tilo_service::Services::default();
        services.add(Box::new(Lamp {
            id: "busy",
            label: Arc::clone(&busy_label),
            listed: Arc::clone(&busy_listed),
            moves: Arc::clone(&moves),
        }));
        services.add(Box::new(Lamp {
            id: "still",
            label: Arc::new(std::sync::Mutex::new("Hall lamp")),
            listed: Arc::clone(&still_listed),
            moves: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }));
        let mut parts = super::PageParts::new(false);
        let first = parts.list(&services);
        assert_eq!(
            parts.page(first.clone()).rows.len(),
            2,
            "each lamp's action is a row"
        );

        moves.store(true, Ordering::SeqCst);
        assert!(services.poll(), "the busy service took a reading in");
        assert_eq!(
            parts.list(&services),
            first,
            "a page that lists the same is the same page"
        );
        assert_eq!(
            (
                busy_listed.load(Ordering::SeqCst),
                still_listed.load(Ordering::SeqCst)
            ),
            (2, 1),
            "only the service the reading landed on is listed again"
        );

        *busy_label
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = "Reading lamp";
        moves.store(true, Ordering::SeqCst);
        assert!(services.poll());
        let relisted = parts.list(&services);
        assert_ne!(
            relisted, first,
            "a page that lists another resource is another page"
        );
        let page = parts.page(relisted);
        let fresh = super::services_page(&services, false);
        assert_eq!(
            page.revision, fresh.revision,
            "the kept page is the one made afresh"
        );
        assert_eq!(
            serde_json::to_value(&page.rows).ok(),
            serde_json::to_value(&fresh.rows).ok(),
            "and lists the same rows"
        );
        assert_eq!(
            still_listed.load(Ordering::SeqCst),
            1,
            "the still service was never listed again"
        );
    }
}
