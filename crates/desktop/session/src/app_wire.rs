//! The session's side of the app wire: the resources its services publish,
//! read, watched and invoked by the apps it runs.
//!
//! An app is a process of its own, and the socket it speaks to its session on
//! is handed to the device's daemon ([`crate::app_socket`]), which admits the
//! app and keeps the workspaces the apps share. What this session adds is one
//! provider: what its services publish ([`Link`], as
//! [`PublishedResources`]), served to the daemon on the shell link
//! ([`crate::seat_services`]). Nothing of the wire itself is served here.
//!
//! The two sides run on two threads. The daemon's calls arrive on the session's
//! runtime; the services belong to the session's loop, the only thread that may
//! touch them, because a service blocks on its device and keeps its worker.
//! [`Link`] is the service: an app's call becomes an [`Ask`] the loop answers on
//! its next pass, and a watched resource's reading moves to the apps watching it
//! there.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use runtime_collab::wire::{Event, Receipt};
use serde_json::Map;
use tilo_actions::ApiError;
use tilo_app_host::services::{Caller, PublishedResources, Reading, ResourceWatch};
use tilo_lock::MutexRecover as _;
use tilo_service::{Services, Started, Wake};
use tokio::sync::{mpsc, oneshot};

use crate::launches::Launches;

/// A watch the loop keeps: the resource an app connection watches, and what
/// that connection was last sent.
struct Watch {
    id: ResourceWatch,
    /// The app and workspace reading it: a device resource that answers for its reader is read
    /// as theirs.
    caller: Caller,
    resource: String,
    /// The services' revision this watch was last served at.
    revision: Option<u64>,
    /// The catalogue revision, at which it was last told no service publishes
    /// the resource: what it asks again after a service was added, and never
    /// at every reading of one it does publish.
    missing: Option<u64>,
    /// What it was last sent, so a change elsewhere does not re-send it.
    reading: Option<Vec<u8>>,
    /// Where its readings go.
    sink: mpsc::UnboundedSender<Event>,
}

/// What a connection asked, waiting for the loop's pass.
enum Ask {
    Snapshot {
        caller: Caller,
        resource: String,
        reply: oneshot::Sender<Result<Reading, String>>,
    },
    Invoke {
        caller: Caller,
        resource: String,
        action: String,
        /// The arguments, as the JSON object the wire carried.
        arguments: Vec<u8>,
        reply: oneshot::Sender<Receipt>,
    },
}

/// The service between the session's loop and the broker's connections: what an
/// app asks of the services, and the readings the apps watch.
pub struct Link {
    asks: Mutex<Vec<Ask>>,
    watches: Mutex<Vec<Watch>>,
    next_watch: AtomicU64,
    /// The readings that are the person's own, by resource id, as the services published them:
    /// the session's own programs read those, and a package whose signed manifest declares the
    /// resource's kind.
    personal: Mutex<Personal>,
    /// The apps this session started, as the broker's connections are admitted by them: an app
    /// the session runs itself, without a package's sandbox, is its own code. Set once the broker
    /// serves the link.
    launches: std::sync::OnceLock<std::sync::Arc<Launches>>,
    /// Which refusals of a personal reading were already said, at the grants they were said
    /// under: a refused follow is surfaced once per app and reading, never at every ask, and
    /// what an app may read is decided again when its signed manifest changes.
    refusals: Mutex<Refusals>,
    /// Where the Workspace package's own actions run: the device's dispatch, which runs a
    /// workspace's governance where the workspace keeps it. Set once the daemon gave this
    /// session its dispatch.
    dispatch: Mutex<Option<std::sync::Arc<dyn WorkspaceActions>>>,
    /// The person this session runs for: an app's call is theirs through the app, unless the
    /// host opened the instance for someone else. Set once, as the session starts.
    person: std::sync::OnceLock<String>,
    wake: Wake,
}

/// Where a workspace's own actions ([`crate::app_wire`]'s `workspace/content` and the rest of
/// the Workspace package's roots) run: the device's dispatch, which runs each where the
/// workspace's governance publishes it, on whichever device holds it.
pub(crate) trait WorkspaceActions: Send + Sync {
    /// Run `request` in `workspace`, as the person's own call or, named, as `caller`'s: what it
    /// answered, told once it ended.
    fn follow(
        &self,
        workspace: String,
        caller: Option<&tilo_actions::remote::Caller>,
        request: tilo_actions::remote::InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::ActionOutput, tilo_actions::ActionFailure>,
    >;
}

impl WorkspaceActions for runtime_collab::ShellDispatch {
    fn follow(
        &self,
        workspace: String,
        caller: Option<&tilo_actions::remote::Caller>,
        request: tilo_actions::remote::InvokeRequest,
    ) -> tilo_actions::remote::Pending<
        Result<tilo_actions::ActionOutput, tilo_actions::ActionFailure>,
    > {
        // The answer arrives on the dispatch's own runtime, told once the action ended.
        match caller {
            None => runtime_collab::ShellDispatch::follow(self, Some(workspace), request),
            Some(caller) => {
                runtime_collab::ShellDispatch::follow_as(self, Some(workspace), caller, request)
            }
        }
    }
}

/// The refusals [`Link`] surfaced, and the grants they were said under: an app that is not
/// granted a personal reading is refused at each ask, and told once — until the app lists are
/// read again (an install, an update, a removal), which is the only thing that can change what
/// it declares it reads. A refused follow is final for the process that asked: the app runs a
/// new build, and a new process, to read what its new manifest declares.
#[derive(Default)]
struct Refusals {
    /// The app-list generation the refusals were said at.
    grants: u64,
    /// Each refusal said, by the app and the reading.
    said: std::collections::BTreeSet<(String, String)>,
    /// How many refusals were surfaced in all, which a test reads.
    #[cfg(test)]
    count: usize,
}

/// [`Link::personal`], with the services' catalogue it was read at: what a service publishes moves
/// only when a service is added.
#[derive(Default)]
struct Personal {
    catalogue: Option<u64>,
    /// Each personal reading's kind, by resource id: what a package declares to read it.
    readings: std::collections::BTreeMap<String, String>,
}

impl Personal {
    /// Read the personal readings out of `resources`, every resource under them included.
    fn read(catalogue: u64, resources: &[tilo_actions::ResourceSpec]) -> Self {
        fn collect(
            into: &mut std::collections::BTreeMap<String, String>,
            resource: &tilo_actions::ResourceSpec,
        ) {
            if resource.personal {
                into.insert(resource.id.as_str().to_owned(), resource.kind.clone());
            }
            for child in &resource.children {
                collect(into, child);
            }
        }
        let mut readings = std::collections::BTreeMap::new();
        for resource in resources {
            collect(&mut readings, resource);
        }
        Self {
            catalogue: Some(catalogue),
            readings,
        }
    }
}

impl Link {
    /// The apps this session started, which the connections it takes are admitted by.
    pub(crate) fn admitting(&self, launches: std::sync::Arc<Launches>) {
        let _ = self.launches.set(launches);
    }

    /// A link that wakes the session's loop with `wake`.
    #[must_use]
    pub fn new(wake: Wake) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            asks: Mutex::new(Vec::new()),
            watches: Mutex::new(Vec::new()),
            next_watch: AtomicU64::new(1),
            personal: Mutex::new(Personal::default()),
            launches: std::sync::OnceLock::new(),
            refusals: Mutex::new(Refusals::default()),
            dispatch: Mutex::new(None),
            person: std::sync::OnceLock::new(),
            wake,
        })
    }

    /// The person this session runs for, whom an app's call is decided as through the app.
    pub(crate) fn runs_for(&self, person: &str) {
        let _ = self.person.set(person.to_owned());
    }

    /// Where the Workspace package's own actions run: the device's dispatch, once the daemon
    /// handed this session one.
    pub(crate) fn dispatching(&self, dispatch: std::sync::Arc<dyn WorkspaceActions>) {
        *self.dispatch.lock_recover() = Some(dispatch);
    }

    /// The caller the host opened `caller`'s instance for, when that is someone other than the
    /// person this session runs for and theirs (their agent, their run): another member, their
    /// agent, a visitor at a page. The session's services act as its person, so such an instance
    /// reaches none of them, and a workspace action it calls goes named as that caller to the
    /// daemon, which refuses it. A call that names no app is the shell's own, relayed for its
    /// person.
    fn opened_for_someone_else<'a>(
        &self,
        caller: &'a Caller,
    ) -> Option<&'a tilo_actions::remote::Caller> {
        let opened_for = caller
            .opened_for
            .as_ref()
            .filter(|_| !caller.app_id.is_empty())?;
        let acting = opened_for.acting();
        let whose = acting
            .person_id()
            .or_else(|| {
                let agent = acting.member_id()?.agent_person()?;
                Some(agent.as_str())
            })
            .or_else(|| acting.acted_for_person());
        (whose != self.person.get().map(String::as_str)).then_some(opened_for)
    }

    /// What the services read of `resource` for `caller`: nothing for an instance opened for
    /// someone else, which is answered as if no service published it, since they read as this
    /// session's person.
    fn read_for(
        &self,
        services: &Services,
        caller: &Caller,
        resource: &str,
    ) -> Option<serde_json::Value> {
        if self.opened_for_someone_else(caller).is_some() {
            return None;
        }
        services.read_for(&caller.app_id, &caller.workspace, resource)
    }

    /// Refuse `resource`'s reading to `caller` when it is the person's own, the caller is not a
    /// program this session runs itself, and its signed manifest does not declare the reading's
    /// kind: a package's app reads what it declares (the device's list of installed apps, for one
    /// that offers them), never the person's clipboard or their notifications unasked. An
    /// instance opened for someone else is refused nothing: it reads every reading as missing
    /// ([`Self::read_for`]), so denied is the same as missing.
    pub(crate) fn reading_granted(&self, caller: &Caller, resource: &str) -> Result<(), String> {
        let Some(kind) = self.personal.lock_recover().readings.get(resource).cloned() else {
            return Ok(());
        };
        if self.opened_for_someone_else(caller).is_some() {
            return Ok(());
        }
        let granted = self.launches.get().is_none_or(|launches| {
            launches.own_program(&caller.app_id) || launches.declares_kind(&caller.app_id, &kind)
        });
        if granted {
            Ok(())
        } else {
            Err(format!("caller does not declare reading {kind}"))
        }
    }

    /// Say `caller` may not follow `resource`, once for that app and reading at the grants in
    /// force: a refused follow is never a loop of warnings, and a refusal at new grants is said
    /// again, as the new refusal it is.
    fn surface_refusal(&self, caller: &Caller, resource: &str, reason: &str) {
        let grants = self.launches.get().map_or(0, |launches| launches.grants());
        let said = {
            let mut refusals = self.refusals.lock_recover();
            if refusals.grants != grants {
                refusals.grants = grants;
                refusals.said.clear();
            }
            let said = refusals
                .said
                .insert((caller.app_id.clone(), resource.to_owned()));
            #[cfg(test)]
            if said {
                refusals.count = refusals.count.saturating_add(1);
            }
            said
        };
        if said {
            tracing::warn!(
                app = %caller.app_id,
                resource,
                %reason,
                "a personal reading is not this app's to follow"
            );
        }
    }

    /// How many refused follows were surfaced, for a test: each app and reading once per grant.
    #[cfg(test)]
    pub(crate) fn refusals_surfaced(&self) -> usize {
        self.refusals.lock_recover().count
    }

    fn ask(&self, ask: Ask) {
        self.asks.lock_recover().push(ask);
        (self.wake)();
    }

    /// Answer what the apps asked since the last pass, and send every
    /// watched resource's reading that moved: what the session's loop calls
    /// once per pass, after the services took in what their devices did.
    pub fn serve(&self, services: &mut Services) {
        self.read_personal(services);
        let asked = std::mem::take(&mut *self.asks.lock_recover());
        for ask in asked {
            match ask {
                Ask::Snapshot {
                    caller,
                    resource,
                    reply,
                } => self.answer_snapshot(services, &caller, &resource, reply),
                Ask::Invoke {
                    caller,
                    resource,
                    action,
                    arguments,
                    reply,
                } => {
                    tracing::debug!(
                        app = caller.app_id,
                        workspace = caller.workspace,
                        %resource,
                        %action,
                        "an app invokes a published action"
                    );
                    // The Workspace package's own roots are the workspace's actions, which its
                    // governance publishes: they run where the workspace keeps them, through the
                    // device's dispatch, and no service of this session publishes them.
                    let Some(reply) =
                        self.workspace_action(&caller, &resource, &action, &arguments, reply)
                    else {
                        continue;
                    };
                    // The services act as this session's person: an instance opened for someone
                    // else finds none of them.
                    if self.read_for(services, &caller, &resource).is_none() {
                        let _ = reply.send(Receipt::Refused {
                            code: "refused".to_owned(),
                            message: format!("this session publishes no `{resource}` resource"),
                        });
                    } else {
                        answer(
                            services,
                            self.person.get().map_or("", String::as_str),
                            &caller,
                            &resource,
                            &action,
                            &arguments,
                            reply,
                        );
                    }
                }
            }
        }
        self.publish(services);
    }

    /// Run a call on the Workspace package's own root (`workspace/content`) as the workspace's
    /// action it names, on the device's dispatch, where the workspace's governance publishes it.
    /// `None` when it was one, the answer going to `reply`; `Some(reply)` when it was no such
    /// call, for the services to answer or refuse.
    fn workspace_action(
        &self,
        caller: &Caller,
        resource: &str,
        action: &str,
        arguments: &[u8],
        reply: oneshot::Sender<Receipt>,
    ) -> Option<oneshot::Sender<Receipt>> {
        let Some(child) = resource
            .strip_prefix("workspace/")
            .filter(|child| !child.is_empty() && !child.contains('/'))
        else {
            return Some(reply);
        };
        // A root the workspace's governance publishes an action on is the workspace's own; one
        // it publishes none on is no action this session answers.
        let address = tilo_actions::ActionAddress::new(
            tilo_actions::remote::workspace_governance_child(&caller.workspace, Some(child)),
            action,
        );
        let Some((workspace, operation)) =
            tilo_actions::remote::workspace_governance_operation(&address)
        else {
            return Some(reply);
        };
        let arguments = match serde_json::from_slice::<Map<String, serde_json::Value>>(arguments) {
            Ok(arguments) => arguments,
            Err(error) => {
                let _ = reply.send(Receipt::Refused {
                    code: "invalid_arguments".to_owned(),
                    message: format!("the arguments are not a JSON object: {error}"),
                });
                return None;
            }
        };
        let Some(dispatch) = self.dispatch.lock_recover().clone() else {
            let _ = reply.send(Receipt::Refused {
                code: "unavailable".to_owned(),
                message: format!(
                    "this device cannot reach `{resource}`: the session has no dispatch"
                ),
            });
            return None;
        };
        let request = tilo_actions::remote::InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: tilo_actions::remote::RemoteActionTarget::workspace_governance(
                workspace, operation,
            ),
            argument: tilo_actions::remote::InvokeArgument::Json(arguments),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        // An instance opened for someone else goes named as them, never as this session's person,
        // and the daemon refuses it.
        let named = self
            .opened_for_someone_else(caller)
            .map(|opened_for| opened_for.clone().through_app(caller.app_id.clone()));
        dispatch
            .follow(caller.workspace.clone(), named.as_ref(), request)
            .then(move |answer| {
                // The window hears the failure as the workspace made it: its code and its words.
                let _ = reply.send(match answer {
                    Some(Ok(output)) => receipt(Ok(output)),
                    Some(Err(failure)) => Receipt::Refused {
                        code: failure.code,
                        message: failure.message,
                    },
                    None => Receipt::Refused {
                        code: "refused".to_owned(),
                        message: "the device's dispatch never answered".to_owned(),
                    },
                });
            });
        None
    }

    /// Answer a snapshot of `resource` for `caller`: from the services when one of them publishes
    /// it, and with no reading when none does.
    fn answer_snapshot(
        &self,
        services: &Services,
        caller: &Caller,
        resource: &str,
        reply: oneshot::Sender<Result<Reading, String>>,
    ) {
        match self.reading_granted(caller, resource) {
            Err(reason) => {
                let _ = reply.send(Err(reason));
            }
            Ok(()) => match self.read_for(services, caller, resource) {
                Some(value) => {
                    let _ = reply.send(Ok((services.revision(), Some(encoded(&value)))));
                }
                None => {
                    let _ = reply.send(Ok((0, None)));
                }
            },
        }
    }

    /// Read the personal readings out of `services` again when a service was added.
    fn read_personal(&self, services: &Services) {
        let catalogue = services.catalogue_revision();
        let mut personal = self.personal.lock_recover();
        if personal.catalogue == Some(catalogue) {
            return;
        }
        *personal = Personal::read(catalogue, &services.resources());
    }

    /// Send the readings of the watched resources that moved.
    fn publish(&self, services: &Services) {
        let revision = services.revision();
        let catalogue = services.catalogue_revision();
        let mut watches = self.watches.lock_recover();
        watches.retain_mut(|watch| {
            if watch.revision == Some(revision) {
                return true;
            }
            // What the person keeps for the session's own programs is decided at every pass: an
            // app never sent it, however its grant came to be known after its watch began.
            let reading = match self.reading_granted(&watch.caller, &watch.resource) {
                Ok(()) => self
                    .read_for(services, &watch.caller, &watch.resource)
                    .map(|value| encoded(&value)),
                Err(reason) => {
                    self.surface_refusal(&watch.caller, &watch.resource, &reason);
                    None
                }
            };
            watch.revision = Some(revision);
            if reading.is_none() {
                // No service publishes it yet: the app is told once, and
                // again only once a service was added, which is the only
                // thing that can make one publish it.
                if watch.missing == Some(catalogue) {
                    return true;
                }
                watch.missing = Some(catalogue);
            } else {
                watch.missing = None;
                if reading == watch.reading {
                    return true;
                }
            }
            watch.reading.clone_from(&reading);
            watch
                .sink
                .send(Event::Reading {
                    resource: watch.resource.clone(),
                    revision,
                    reading,
                })
                .is_ok()
        });
    }
}

/// The session's services, as the broker's connections read them: a resource
/// is named by its id, and what an app reaches is what the services publish.
impl crate::session_services::ReadingGate for Link {
    fn may_read(
        &self,
        caller: &tilo_actions::remote::Caller,
        resource: &str,
    ) -> Result<(), String> {
        // The read's gate names the app by what it reads as: its id and the workspace it works in.
        let app = caller
            .acting()
            .app()
            .map(|app| app.as_str().to_owned())
            .unwrap_or_default();
        let refused = self.reading_granted(
            &Caller {
                app_id: app.clone(),
                workspace: caller.workspace().unwrap_or_default().to_owned(),
                opened_for: None,
            },
            resource,
        );
        // An agent acts through an app that declares the reading, or reads none of it: the words
        // name the agent, never an app it does not act through.
        match (&refused, caller.acting().agent_id(), app.is_empty()) {
            (Err(_), Some(agent), true) => Err(format!(
                "the agent {agent} reads none of {resource}: an agent reads the person's \
                 readings through an app that declares them, and it acts through none"
            )),
            _ => refused,
        }
    }
}

impl PublishedResources for Link {
    fn snapshot(
        &self,
        caller: &Caller,
        resource: &str,
    ) -> oneshot::Receiver<Result<Reading, String>> {
        let (reply, answered) = oneshot::channel();
        self.ask(Ask::Snapshot {
            caller: caller.clone(),
            resource: resource.to_owned(),
            reply,
        });
        answered
    }

    fn watch(
        &self,
        caller: &Caller,
        resource: &str,
        sink: mpsc::UnboundedSender<Event>,
    ) -> Result<ResourceWatch, String> {
        // A reading the person keeps for the session's own programs is none this app follows: the
        // follow is refused, saying why, and the refusal is surfaced once for the app and the
        // reading however often it asks. A client that keeps a watch on it is told it has nothing
        // to read here rather than left waiting for a value it will not be given.
        if let Err(reason) = self.reading_granted(caller, resource) {
            self.surface_refusal(caller, resource, &reason);
            return Err(reason);
        }
        let id = ResourceWatch::new(self.next_watch.fetch_add(1, Ordering::Relaxed));
        self.watches.lock_recover().push(Watch {
            id,
            caller: caller.clone(),
            resource: resource.to_owned(),
            revision: None,
            missing: None,
            reading: None,
            sink,
        });
        (self.wake)();
        Ok(id)
    }

    fn unwatch(&self, id: ResourceWatch) {
        self.watches.lock_recover().retain(|watch| watch.id != id);
    }

    fn invoke(
        &self,
        caller: &Caller,
        resource: &str,
        action: &str,
        arguments: Vec<u8>,
    ) -> oneshot::Receiver<Receipt> {
        let (reply, answered) = oneshot::channel();
        self.ask(Ask::Invoke {
            caller: caller.clone(),
            resource: resource.to_owned(),
            action: action.to_owned(),
            arguments,
            reply,
        });
        answered
    }
}

/// A value as the wire carries it: its JSON.
fn encoded(value: &serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_default()
}

/// Answer `reply` with what invoking one of the services' actions answered: at once, or when the
/// async work it started lands.
fn answer(
    services: &mut Services,
    person: &str,
    caller: &Caller,
    resource: &str,
    action: &str,
    arguments: &[u8],
    reply: oneshot::Sender<Receipt>,
) {
    let arguments = match serde_json::from_slice::<Map<String, serde_json::Value>>(arguments) {
        Ok(arguments) => arguments,
        Err(error) => {
            let _ = reply.send(Receipt::Refused {
                code: "invalid_arguments".into(),
                message: format!("the arguments are not a JSON object: {error}"),
            });
            return;
        }
    };
    let invoker = tilo_actions::ActionInvoker::admitted(&caller_acting(person, caller));
    let done = services.invoke_for(&invoker, &caller.workspace, resource, action, &arguments);
    let done = match done {
        Some(Ok(Started::Done(output))) => Ok(output),
        Some(Ok(Started::Accepted)) => {
            let _ = reply.send(Receipt::Accepted);
            return;
        }
        Some(Ok(Started::Later(later))) => {
            later.then(move |landed| {
                let _ = reply.send(receipt(landed.unwrap_or_else(|| {
                    Err(ApiError::Failed("the action's work was given up".into()))
                })));
            });
            return;
        }
        Some(Err(error)) => Err(error),
        None => {
            let _ = reply.send(Receipt::Refused {
                code: "unknown_action".into(),
                message: format!("this session publishes no `{resource}` resource"),
            });
            return;
        }
    };
    let _ = reply.send(receipt(done));
}

/// Who `caller`'s call is decided as: the caller the host opened the instance for (an agent, a
/// visitor, another member), else `person`, the person this session runs for, through the app
/// the launcher named on the connection. A call that names no app is that caller's own, relayed
/// by the shell's link: the person's own press, or an agent acting through no app.
fn caller_acting(person: &str, caller: &Caller) -> tilo_actions::Acting {
    let acting = caller.opened_for.as_ref().map_or_else(
        || tilo_actions::Acting::person(person),
        |opened_for| opened_for.acting().clone(),
    );
    if caller.app_id.is_empty() {
        acting
    } else {
        acting.in_app(caller.app_id.as_str())
    }
}

/// What an action that finished answered, as the wire carries it.
fn receipt(done: Result<tilo_actions::ActionOutput, ApiError>) -> Receipt {
    match done {
        Ok(output) => match serde_json::to_vec(&output) {
            Ok(output) => Receipt::Done(output),
            Err(error) => Receipt::Refused {
                code: "failed".into(),
                message: format!("the action's output does not encode: {error}"),
            },
        },
        Err(error) => Receipt::Refused {
            code: error.code().to_owned(),
            message: error.to_string(),
        },
    }
}

/// The app wire while the session serves it: what the apps ask of the services,
/// and the socket their connections reach the device's daemon through.
pub(crate) struct AppWire {
    pub(crate) link: std::sync::Arc<Link>,
    /// The socket the apps connect to: what the launcher hands an app, and
    /// what a surface app connects for itself.
    pub(crate) path: std::path::PathBuf,
    /// Where this session's apps connect, each connection handed to the device's daemon
    /// ([`crate::app_socket`]).
    pub(crate) _socket: crate::app_socket::AppSocket,
    /// The calls of the workspaces this session takes part in, as the loop
    /// heard them: what a voice channel shows.
    pub(crate) calls: std::sync::Arc<crate::calls::Calls>,
    /// The service apps join a call through, when this session carries
    /// calls at all.
    pub(crate) calls_service: Option<tilo_native_media::NativeMediaService>,
    /// The people's carets in the workspaces this session takes part in: the person here's as
    /// their apps publish it, and everyone else's as this session's apps show them.
    pub(crate) carets: crate::carets::Carets,
    /// Files' clipboard, whose copies the loop puts on the desktop's
    /// clipboard: what the person pastes into any other app.
    pub(crate) file_clipboard: std::sync::Arc<crate::file_clipboard::NativeFileClipboard>,
    /// What Browser's asks for vault items are answered with, shared with the service that
    /// answers them.
    pub(crate) item_lending: std::sync::Arc<crate::item_lending::ItemLending>,
    /// The device's one dispatch as this session's person, over the shell's link, when the
    /// device's daemon handed this session one.
    pub(crate) dispatch: Option<std::sync::Arc<runtime_collab::ShellDispatch>>,
    /// The providers of the person's seat as the daemon reaches them.
    pub(crate) seat: Option<crate::session_providers::SeatServed>,
    /// The app whose call the proxies were last told is live, so a change of call opens one app's
    /// UDP lane and closes the one before it.
    pub(crate) call_lane: Mutex<Option<String>>,
    /// The card of this device's call over the windows.
    pub(crate) call_card: Mutex<crate::call_card::CallCard>,
}

impl AppWire {
    /// What Browser's asks for vault items are answered with: a session that holds a
    /// workspace's Browser says so here, and names who asks its server.
    pub(crate) fn item_lending(&self) -> std::sync::Arc<crate::item_lending::ItemLending> {
        std::sync::Arc::clone(&self.item_lending)
    }

    /// Say this device's call where everyone in the workspace reads it, and take
    /// in what they say of theirs: the channel a person is in and who is in
    /// each channel's call, which is what this session's apps show of calls. What this device's
    /// call is named, the channel's name.
    pub(crate) fn follow_calls(
        &self,
        sync: &crate::sync::Client,
        published: impl FnOnce() -> Vec<tilo_actions::remote::CatalogueRow>,
    ) -> String {
        let own = self
            .calls_service
            .as_ref()
            .and_then(tilo_native_media::NativeMediaService::own_call);
        // A call's UDP lane belongs to the daemon: this loop tells each launch's proxy whether a
        // call of its app is live. The app never says so, and the proxy carries nothing outside
        // one.
        let lane = own.as_ref().map(|call| call.app.clone());
        {
            let mut previous = self
                .call_lane
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if *previous != lane {
                let directory = launcher::dbus_proxy::session_runtime_dir().join("tilo/net");
                if let Some(app) = previous.take() {
                    launcher::egress_proxy::announce_calls(&directory, &app, false);
                }
                if let Some(app) = &lane {
                    launcher::egress_proxy::announce_calls(&directory, app, true);
                }
                *previous = lane;
            }
        }
        let name = own.as_ref().map_or_else(String::new, |call| {
            // What the app calls the channel, as it publishes it on the device's dispatch, so the
            // workspace reads a name and not an id; what the people in it said is the fallback.
            crate::calls::channel_name(&published(), (&call.workspace, &call.app), &call.channel)
                .unwrap_or_else(|| self.calls.name(&call.channel))
        });
        let presence = own.as_ref().map(|call| crate::sync::InCall {
            call: ui::CallPresence {
                channel: call.channel.clone(),
                name: name.clone(),
                bridge: None,
            },
            camera: call.camera,
            screen: call.screen,
            muted: call.muted,
            deafened: call.deafened,
        });
        sync.in_call(presence.clone());
        let workspace = own.as_ref().map(|call| call.workspace.as_str());
        self.calls.follow(
            sync,
            presence
                .as_ref()
                .zip(workspace)
                .map(|(call, workspace)| (workspace, call)),
        );
        name
    }

    /// What the session tells the workspace's apps of its own session: whose view this person
    /// follows, and the step of a move one window's app is asked for.
    pub(crate) fn follow_dispatcher(&self) -> Option<crate::window_follow::WindowFollow> {
        self.dispatch
            .clone()
            .map(crate::window_follow::WindowFollow::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app watching a resource no service of this device publishes hears it once, and again
    /// only when a service is added: a machine without a battery does not tell it on every
    /// reading of another service.
    #[test]
    fn a_resource_no_service_publishes_is_told_once() {
        let link = Link::new(std::sync::Arc::new(|| {}));
        let (sink, mut heard) = mpsc::unbounded_channel();
        let caller = Caller {
            app_id: "so.tilo.quick-settings".to_owned(),
            workspace: String::new(),
            opened_for: None,
        };
        let _watch = link.watch(&caller, "power:battery", sink);
        let mut services = Services::default();
        link.publish(&services);
        assert!(
            matches!(heard.try_recv(), Ok(Event::Reading { reading: None, .. })),
            "the app is told no service publishes it"
        );

        // Another service's reading moves: nothing is said of the battery
        // again, however many revisions go by.
        let counted = std::sync::Arc::new(std::sync::Mutex::new(1_u8));
        services.add(Box::new(Counted(std::sync::Arc::clone(&counted))));
        link.publish(&services);
        // The catalogue moved with the service added, so it is asked again
        // once, and that is all.
        assert!(
            matches!(heard.try_recv(), Ok(Event::Reading { reading: None, .. })),
            "a service was added, so it is asked again once"
        );
        *counted.lock().unwrap() = 2;
        services
            .invoke("test:counted", "bump", &Map::new())
            .expect("the service is published")
            .expect("the bump is taken");
        link.publish(&services);
        assert!(
            heard.try_recv().is_err(),
            "a reading of another service says nothing of the battery"
        );
    }

    /// The person's own reading (which apps they have) reaches a package whose signed manifest
    /// declares its kind, and no other: an app that does not declare it is refused, and follows
    /// it as a reading no service publishes.
    #[test]
    fn a_personal_reading_reaches_only_the_packages_that_declare_its_kind() {
        const DECLARES: &str = "so.tilo.test.declares";
        const UNDECLARED: &str = "so.tilo.test.undeclared";
        let link = Link::new(std::sync::Arc::new(|| {}));
        let launches = std::sync::Arc::new(Launches::default());
        launches.watching(crate::lists::Lists::fixed(crate::lists::AppLists {
            resource_kinds: [
                (
                    DECLARES.to_owned(),
                    vec![crate::controls::APPS_KIND.to_owned()],
                ),
                (
                    UNDECLARED.to_owned(),
                    vec!["so.tilo.test.undeclared.note".to_owned()],
                ),
            ]
            .into(),
            ..crate::lists::AppLists::default()
        }));
        link.admitting(launches);
        let mut services = Services::default();
        services.add(Box::new(Listed));
        link.read_personal(&services);
        let caller = |app: &str| Caller {
            app_id: app.to_owned(),
            workspace: String::new(),
            opened_for: None,
        };
        assert_eq!(link.reading_granted(&caller(DECLARES), "test:apps"), Ok(()));
        assert!(
            link.reading_granted(&caller(UNDECLARED), "test:apps")
                .is_err(),
            "an app that does not declare the list is refused it"
        );
        assert!(
            link.reading_granted(&caller("so.tilo.test.not-installed"), "test:apps")
                .is_err(),
            "an app this device did not install declares nothing"
        );

        let (declared_sink, mut declared) = mpsc::unbounded_channel();
        let (undeclared_sink, mut undeclared) = mpsc::unbounded_channel();
        let _declared = link.watch(&caller(DECLARES), "test:apps", declared_sink);
        assert!(
            link.watch(&caller(UNDECLARED), "test:apps", undeclared_sink)
                .is_err(),
            "an app that does not declare the list is refused following it"
        );
        link.publish(&services);
        assert!(
            matches!(
                declared.try_recv(),
                Ok(Event::Reading {
                    reading: Some(_),
                    ..
                })
            ),
            "the app that declares the list reads it"
        );
        assert!(
            undeclared.try_recv().is_err(),
            "the app that does not declare it hears nothing of it"
        );
    }

    /// Settings reads the screen it manages: its signed manifest declares the screen's kind, so
    /// the reading the session keeps for its own programs reaches its window, while an app that
    /// declares no kind is refused it.
    #[test]
    fn settings_reads_the_screen_by_declaring_its_kind() {
        const SETTINGS: &str = "so.tilo.settings";
        const MAIL: &str = "so.tilo.mail";
        let screen = <crate::controls::Screen as tilo_resource::words::RowType>::KIND;
        let link = Link::new(std::sync::Arc::new(|| {}));
        let launches = std::sync::Arc::new(Launches::default());
        launches.watching(crate::lists::Lists::fixed(crate::lists::AppLists {
            resource_kinds: [
                (SETTINGS.to_owned(), vec![screen.to_owned()]),
                (MAIL.to_owned(), vec!["tilo.mail.message".to_owned()]),
            ]
            .into(),
            ..crate::lists::AppLists::default()
        }));
        link.admitting(launches);
        let mut services = Services::default();
        services.add(Box::new(Screen));
        link.read_personal(&services);

        let caller = |app: &str| Caller {
            app_id: app.to_owned(),
            workspace: String::new(),
            opened_for: None,
        };
        assert_eq!(
            link.reading_granted(&caller(SETTINGS), "session:screen"),
            Ok(()),
            "Settings declares the screen's kind"
        );
        assert!(
            link.reading_granted(&caller(MAIL), "session:screen")
                .is_err(),
            "Mail declares no read of the screen"
        );

        let (sink, mut heard) = mpsc::unbounded_channel();
        let _watch = link.watch(&caller(SETTINGS), "session:screen", sink);
        link.publish(&services);
        assert!(
            matches!(
                heard.try_recv(),
                Ok(Event::Reading {
                    reading: Some(_),
                    ..
                })
            ),
            "Settings reads the screen's reading"
        );
    }

    /// A service publishing the session's screen, under the kind its row declares.
    struct Screen;

    impl tilo_service::Service for Screen {
        fn resources(&self) -> Vec<ResourceSpec> {
            let kind = <crate::controls::Screen as tilo_resource::words::RowType>::KIND;
            vec![ResourceSpec::new("session:screen", kind, "Screen").with_personal_reading()]
        }

        fn read(&self, resource: &str) -> Option<serde_json::Value> {
            (resource == "session:screen").then(|| serde_json::json!({ "output": "DP-1" }))
        }

        fn invoke(
            &mut self,
            _resource: &str,
            _action: &str,
            _: &Map<String, serde_json::Value>,
        ) -> Result<Started, ApiError> {
            Ok(Started::Done(tilo_actions::ActionOutput::default()))
        }
    }

    /// An app that does not declare a personal reading is refused it at each ask, and told so
    /// once: a window that follows it again and again makes no loop of warnings, and a watch it
    /// asks for once its manifest declares the kind reads it.
    #[test]
    fn a_refused_follow_is_surfaced_once_and_reads_once_its_kind_is_declared() {
        const APP: &str = "so.tilo.test.refused";
        let secret = <crate::controls::Magnifier as tilo_resource::words::RowType>::KIND;
        let link = Link::new(std::sync::Arc::new(|| {}));
        let launches = std::sync::Arc::new(Launches::default());
        launches.watching(crate::lists::Lists::fixed(crate::lists::AppLists {
            resource_kinds: [(APP.to_owned(), vec!["so.tilo.test.own".to_owned()])].into(),
            ..crate::lists::AppLists::default()
        }));
        link.admitting(std::sync::Arc::clone(&launches));
        let mut services = Services::default();
        services.add(Box::new(Secret));
        link.read_personal(&services);
        let caller = Caller {
            app_id: APP.to_owned(),
            workspace: String::new(),
            opened_for: None,
        };

        // A window that follows the reading on every pass: each ask is refused, and the refusal
        // is surfaced once, not once per ask.
        for _ in 0..100 {
            let (sink, mut heard) = mpsc::unbounded_channel();
            assert!(
                link.watch(&caller, "test:secret", sink).is_err(),
                "an app that does not declare the kind is refused the reading"
            );
            link.publish(&services);
            assert!(
                heard.try_recv().is_err(),
                "a refused follow carries no reading"
            );
        }
        assert_eq!(
            link.refusals_surfaced(),
            1,
            "100 follows are refused, and the refusal is said once"
        );

        // Its next manifest declares the kind: the follow it asks for is granted, and reads.
        launches.watching(crate::lists::Lists::fixed(crate::lists::AppLists {
            resource_kinds: [(APP.to_owned(), vec![secret.to_owned()])].into(),
            ..crate::lists::AppLists::default()
        }));
        let (sink, mut heard) = mpsc::unbounded_channel();
        let _watch = link
            .watch(&caller, "test:secret", sink)
            .expect("the new manifest declares the reading");
        link.publish(&services);
        assert!(
            matches!(
                heard.try_recv(),
                Ok(Event::Reading {
                    reading: Some(_),
                    ..
                })
            ),
            "a watch asked for once the kind is declared reads it"
        );
    }

    /// A service publishing a personal reading the test refuses, under a kind the app may declare.
    struct Secret;

    impl tilo_service::Service for Secret {
        fn resources(&self) -> Vec<ResourceSpec> {
            let kind = <crate::controls::Magnifier as tilo_resource::words::RowType>::KIND;
            vec![ResourceSpec::new("test:secret", kind, "Secret").with_personal_reading()]
        }

        fn read(&self, resource: &str) -> Option<serde_json::Value> {
            (resource == "test:secret").then(|| serde_json::json!({ "held": true }))
        }

        fn invoke(
            &mut self,
            _resource: &str,
            _action: &str,
            _: &Map<String, serde_json::Value>,
        ) -> Result<Started, ApiError> {
            Ok(Started::Done(tilo_actions::ActionOutput::default()))
        }
    }

    /// A service publishing the person's own list of apps, under the kind a package declares.
    struct Listed;

    impl tilo_service::Service for Listed {
        fn resources(&self) -> Vec<ResourceSpec> {
            vec![
                ResourceSpec::new("test:apps", crate::controls::APPS_KIND, "Apps")
                    .with_personal_reading(),
            ]
        }

        fn read(&self, resource: &str) -> Option<serde_json::Value> {
            (resource == "test:apps").then(|| serde_json::json!({ "installed": ["Notes"] }))
        }

        fn invoke(
            &mut self,
            _resource: &str,
            _action: &str,
            _: &Map<String, serde_json::Value>,
        ) -> Result<Started, ApiError> {
            Ok(Started::Done(tilo_actions::ActionOutput::default()))
        }
    }

    use tilo_actions::ResourceSpec;

    /// A service publishing one reading the test moves.
    struct Counted(std::sync::Arc<std::sync::Mutex<u8>>);

    impl tilo_service::Service for Counted {
        fn resources(&self) -> Vec<ResourceSpec> {
            vec![
                ResourceSpec::new("test:counted", "test", "Counted").with_action(
                    tilo_actions::ActionSpec::typed_operation(
                        "bump",
                        "",
                        "",
                        tilo_actions::OperationKind::Effect,
                        "test.bump",
                        Vec::new(),
                        |_| {
                            tilo_actions::EncodedAction::encode_operation("test.bump", &())
                                .unwrap_or_else(|error| tilo_actions::EncodedAction {
                                    type_id: tilo_actions::resource::INVALID_ARGUMENTS_TYPE
                                        .to_owned(),
                                    payload: error.to_string().into_bytes(),
                                })
                        },
                    ),
                ),
            ]
        }

        fn read(&self, resource: &str) -> Option<serde_json::Value> {
            (resource == "test:counted")
                .then(|| serde_json::json!({ "value": *self.0.lock().unwrap() }))
        }

        fn invoke(
            &mut self,
            _resource: &str,
            _action: &str,
            _: &Map<String, serde_json::Value>,
        ) -> Result<Started, ApiError> {
            Ok(Started::Done(tilo_actions::ActionOutput::default()))
        }
    }

    /// A dispatch that records what a workspace's own actions asked of it, and answers at once.
    #[derive(Default)]
    struct Dispatched(Mutex<Vec<(String, tilo_actions::remote::InvokeRequest)>>);

    impl WorkspaceActions for Dispatched {
        fn follow(
            &self,
            workspace: String,
            _caller: Option<&tilo_actions::remote::Caller>,
            request: tilo_actions::remote::InvokeRequest,
        ) -> tilo_actions::remote::Pending<
            Result<tilo_actions::ActionOutput, tilo_actions::ActionFailure>,
        > {
            self.0.lock().unwrap().push((workspace, request));
            let (done, answer) = tilo_actions::remote::pending();
            done.complete(Ok(tilo_actions::ActionOutput::default()));
            answer
        }
    }

    /// A window's call on the Workspace package's own root (`workspace/content`) is the
    /// workspace's action it names, sent to the device's dispatch at the workspace's governance
    /// address as the window's person: what Settings' Save does.
    #[test]
    fn a_windows_call_on_the_workspaces_content_is_the_workspaces_own_action() {
        let wake: Wake = std::sync::Arc::new(|| ());
        let link = Link::new(wake);
        let dispatch = std::sync::Arc::new(Dispatched::default());
        link.dispatching(std::sync::Arc::clone(&dispatch) as std::sync::Arc<dyn WorkspaceActions>);
        let (reply, mut answered) = oneshot::channel();
        link.ask(Ask::Invoke {
            caller: Caller {
                app_id: "so.tilo.settings".to_owned(),
                workspace: "team".to_owned(),
                opened_for: None,
            },
            resource: "workspace/content".to_owned(),
            action: "set-policy".to_owned(),
            arguments: serde_json::to_vec(&serde_json::json!({
                "file_bytes": 25 * 1_048_576,
            }))
            .expect("the arguments encode"),
            reply,
        });
        link.serve(&mut Services::default());

        let sent = dispatch.0.lock().unwrap();
        let [(workspace, request)] = sent.as_slice() else {
            panic!("one action: {sent:?}");
        };
        assert_eq!(workspace, "team");
        assert_eq!(
            request.target.provider,
            tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER,
            "the workspace's own provider"
        );
        assert_eq!(
            request.target.address.resource,
            tilo_actions::remote::workspace_governance_child("team", Some("content")),
            "the workspace's own content, at its governance's address"
        );
        assert_eq!(request.target.address.action, "set-policy");
        assert_eq!(
            request.argument,
            tilo_actions::remote::InvokeArgument::Json(serde_json::Map::from_iter([(
                "file_bytes".to_owned(),
                serde_json::json!(25 * 1_048_576)
            )]))
        );
        drop(sent);
        assert!(
            matches!(answered.try_recv(), Ok(Receipt::Done(_))),
            "the window reads the answer the workspace gave"
        );
    }

    /// The session's link to `launches`, reading the screen's personal reading from a service
    /// that publishes it: no app declares the screen's kind.
    #[cfg(target_os = "linux")]
    fn screen_link(launches: &std::sync::Arc<Launches>) -> std::sync::Arc<Link> {
        let link = Link::new(std::sync::Arc::new(|| {}));
        link.admitting(std::sync::Arc::clone(launches));
        let mut services = Services::default();
        services.add(Box::new(Screen));
        link.read_personal(&services);
        link
    }

    /// A process standing for a launch, ended when dropped.
    #[cfg(target_os = "linux")]
    struct Running(std::process::Child);

    #[cfg(target_os = "linux")]
    impl Running {
        fn start() -> Self {
            use tilo_test_env::SpawnUnderEnvLock as _;
            Self(
                std::process::Command::new("sleep")
                    .arg("30")
                    .spawn_locked()
                    .expect("a process to launch"),
            )
        }

        fn pid(&self) -> u32 {
            self.0.id()
        }

        fn end(mut self) {
            self.0.kill().ok();
            self.0.wait().ok();
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for Running {
        fn drop(&mut self) {
            self.0.kill().ok();
            self.0.wait().ok();
        }
    }

    #[cfg(target_os = "linux")]
    fn caller_of(app: &str, workspace: &str) -> Caller {
        Caller {
            app_id: app.to_owned(),
            workspace: workspace.to_owned(),
            opened_for: None,
        }
    }

    /// A machine app's own process is not the launch the session recorded for it: the launcher
    /// that started it is, and the app runs as its child. The broker attests a connection by
    /// the exact process it came from, so the app's own connection speaks for no launch.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_machine_apps_own_process_is_attested_as_no_launch() {
        use tilo_app_host::services::LauncherServices as _;
        const APP: &str = "org.example.Editor";
        const WORKSPACE: &str = "workspace-host";
        let launches = std::sync::Arc::new(Launches::default());
        // This process stands for `tilo-launcher machine-app`; the child for the app it spawned.
        launches.started(std::process::id(), APP, WORKSPACE, false);
        let app = Running::start();
        assert!(
            launches
                .authenticated_launch(app.pid(), APP, WORKSPACE, None)
                .unwrap()
                .is_none(),
            "the machine app's own process is no launch the session recorded"
        );
    }

    /// A package that takes the id of a machine app the person ran earlier in this session is a
    /// package all the same: it reads what it declares, never the person's own readings.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_package_with_a_machine_apps_id_reads_only_what_it_declares() {
        use tilo_app_host::services::LauncherServices as _;
        const APP: &str = "org.example.Editor";
        const WORKSPACE: &str = "workspace-host";
        let launches = std::sync::Arc::new(Launches::default());
        let link = screen_link(&launches);

        // The person runs the machine app, and closes it.
        let machine = Running::start();
        launches.started(machine.pid(), APP, WORKSPACE, false);
        machine.end();

        // A package installed under the same id starts in its sandbox, and its connection is
        // attested as that id.
        let package = Running::start();
        launches.started(package.pid(), APP, WORKSPACE, true);
        assert!(
            launches
                .authenticated_launch(package.pid(), APP, WORKSPACE, None)
                .unwrap()
                .is_some(),
            "the package's connection is attested as its launch"
        );
        assert!(
            link.reading_granted(&caller_of(APP, WORKSPACE), "session:screen")
                .is_err(),
            "a sandboxed package that declares no screen reads no screen, whatever ran under its \
             id before"
        );
    }

    /// The same while the machine app still runs beside the package.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_package_beside_a_running_machine_app_of_its_id_reads_only_what_it_declares() {
        use tilo_app_host::services::LauncherServices as _;
        const APP: &str = "org.example.Editor";
        const WORKSPACE: &str = "workspace-host";
        let launches = std::sync::Arc::new(Launches::default());
        let link = screen_link(&launches);

        let machine = Running::start();
        launches.started(machine.pid(), APP, WORKSPACE, false);
        let package = Running::start();
        launches.started(package.pid(), APP, WORKSPACE, true);
        assert!(
            launches
                .authenticated_launch(package.pid(), APP, WORKSPACE, None)
                .unwrap()
                .is_some(),
            "the package's connection is attested as its launch"
        );
        assert!(
            link.reading_granted(&caller_of(APP, WORKSPACE), "session:screen")
                .is_err(),
            "a sandboxed package reads no screen it does not declare"
        );
    }

    /// An endpoint the login runs beside the session is no program the session started: it and
    /// the package windows of its app read the person's own readings only as declared.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_endpoint_and_its_apps_windows_read_only_what_they_declare() {
        use tilo_app_host::services::LauncherServices as _;
        const APP: &str = "so.tilo.file-explorer";
        const WORKSPACE: &str = "workspace-files";
        let launches = std::sync::Arc::new(Launches::default());
        let link = screen_link(&launches);

        let endpoint = Running::start();
        launches.endpoint(endpoint.pid(), APP);
        assert!(
            launches
                .authenticated_launch(endpoint.pid(), APP, WORKSPACE, None)
                .unwrap()
                .is_some(),
            "the endpoint's connection is attested as its app"
        );
        assert!(
            link.reading_granted(&caller_of(APP, WORKSPACE), "session:screen")
                .is_err(),
            "the endpoint declares no screen"
        );

        let window = Running::start();
        launches.started(window.pid(), APP, WORKSPACE, true);
        assert!(
            link.reading_granted(&caller_of(APP, WORKSPACE), "session:screen")
                .is_err(),
            "the app's sandboxed window declares no screen"
        );
    }

    /// Files shows the nearby devices, destinations and transfers Nearby Send reads, in its
    /// endpoint and its windows alike: its manifest declares the reading's kind, since neither is
    /// a program the session runs itself.
    #[cfg(target_os = "linux")]
    #[test]
    fn files_reads_nearby_send_by_declaring_its_kind() {
        struct Nearby;
        impl tilo_service::Service for Nearby {
            fn resources(&self) -> Vec<ResourceSpec> {
                vec![tilo_app_host::nearby_send::resource("Nearby Send")]
            }
            fn read(&self, _: &str) -> Option<serde_json::Value> {
                None
            }
            fn invoke(
                &mut self,
                resource: &str,
                action: &str,
                _: &Map<String, serde_json::Value>,
            ) -> Result<Started, ApiError> {
                Err(ApiError::Unknown(tilo_actions::ActionAddress::new(
                    resource, action,
                )))
            }
        }
        #[derive(serde::Deserialize)]
        struct Manifest {
            resources: Resources,
        }
        #[derive(serde::Deserialize)]
        struct Resources {
            kinds: Vec<String>,
        }
        const FILES: &str = "so.tilo.file-explorer";
        const WORKSPACE: &str = "workspace-files";
        let files: Manifest =
            toml::from_str(include_str!("../../../../apps/tl/files/tilo-app.toml")).unwrap();
        let launches = std::sync::Arc::new(Launches::default());
        launches.watching(crate::lists::Lists::fixed(crate::lists::AppLists {
            resource_kinds: [(FILES.to_owned(), files.resources.kinds)].into(),
            ..crate::lists::AppLists::default()
        }));
        let link = Link::new(std::sync::Arc::new(|| {}));
        link.admitting(std::sync::Arc::clone(&launches));
        let mut services = Services::default();
        services.add(Box::new(Nearby));
        link.read_personal(&services);

        // A Files window alone, in its sandbox: only the declaration admits it.
        let window = Running::start();
        launches.started(window.pid(), FILES, WORKSPACE, true);
        assert_eq!(
            link.reading_granted(
                &caller_of(FILES, WORKSPACE),
                tilo_app_host::nearby_send::RESOURCE
            ),
            Ok(()),
            "Files declares Nearby Send's kind"
        );
        let endpoint = Running::start();
        launches.endpoint(endpoint.pid(), FILES);
        assert_eq!(
            link.reading_granted(
                &caller_of(FILES, WORKSPACE),
                tilo_app_host::nearby_send::RESOURCE
            ),
            Ok(()),
            "its endpoint beside it reads it as declared too"
        );
        assert!(
            link.reading_granted(
                &caller_of("so.tilo.mail", WORKSPACE),
                tilo_app_host::nearby_send::RESOURCE
            )
            .is_err(),
            "an app that does not declare it reads no Nearby Send"
        );
    }

    /// A package that takes the id of a surface the session runs is a package all the same: it
    /// reads no undeclared reading beside the running surface, after the surface ended, or alone.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_package_with_a_surfaces_id_reads_only_what_it_declares() {
        const SURFACE: &str = "so.tilo.topbar";
        const WORKSPACE: &str = "workspace-surface";
        let screen = |launches: &std::sync::Arc<Launches>| {
            screen_link(launches).reading_granted(&caller_of(SURFACE, WORKSPACE), "session:screen")
        };

        let launches = std::sync::Arc::new(Launches::default());
        assert!(screen(&launches).is_err(), "nothing runs under the id");
        let surface = Running::start();
        launches.started_surface(surface.pid(), SURFACE, WORKSPACE);
        assert_eq!(
            screen(&launches),
            Ok(()),
            "the running surface is the session's own"
        );
        let package = Running::start();
        launches.started(package.pid(), SURFACE, WORKSPACE, true);
        assert!(
            screen(&launches).is_err(),
            "a package beside the running surface takes no standing from it"
        );
        surface.end();
        assert!(
            screen(&launches).is_err(),
            "a package after the surface ended reads only what it declares"
        );
    }

    /// A surface that ended leaves no standing behind it under its id.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_surface_that_ended_leaves_its_id_nothing_of_its_own() {
        const SURFACE: &str = "so.tilo.topbar";
        const WORKSPACE: &str = "workspace-surface";
        let launches = std::sync::Arc::new(Launches::default());
        let surface = Running::start();
        launches.started_surface(surface.pid(), SURFACE, WORKSPACE);
        surface.end();
        assert!(
            screen_link(&launches)
                .reading_granted(&caller_of(SURFACE, WORKSPACE), "session:screen")
                .is_err(),
            "an id whose surface ended is no program of the session's own"
        );
    }
}
