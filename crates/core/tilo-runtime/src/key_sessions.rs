//! What a device's own workspace host answers a key of its person, beside its
//! governance: the record actions of the workspaces it hosts.
//!
//! Every Tilo host has one external surface. A key of the person (another of
//! their devices, an agent's grant, a server key of theirs) opens a session
//! with the host, enters a workspace there, and runs that workspace's actions
//! addressed to the host's own device. A server answers them with its app
//! workers; a person's device answers them with its own action broker, which
//! is what [`KeySessions`] puts behind the host
//! ([`ServiceConfig::apps`](tilo_workspace_service::service::ServiceConfig::apps)).
//!
//! Each key works in a run of its own ([`Sessions::open`]). Before every message the key is
//! checked against the person's devices, as their own workspace lists them
//! ([`PersonalDevices::admit`]: theirs, current, not revoked), and its grant's scope against
//! the workspace; a key that no longer holds loses its run. A device of the person's runs as
//! them, an agent's grant of theirs as the broker admits an agent at its MCP server.
//!
//! A device of another member of the workspace, which the workspace's roster admitted on the
//! link, runs as that member: what it asks is decided by the workspace's grants for them, and a
//! search answers what they may read, never what this device's person may. What is this
//! device's own ([`crate::personal_devices::this_device_only`]) stays its person's.

use std::collections::HashMap;
use std::sync::Arc;

use tilo_actions::remote::{ActionCallError, ActionProvider, Caller, Pending, RemoteActionMessage};
use tilo_lock::{MutexRecover as _, RwLockRecover as _};
use tilo_user_identity::{AgentScope, DeviceCert};
use tilo_workspace_service::app_serving::AppActionServer;

use crate::personal_devices::{PersonalDevices, Refusal, Whose};
use collab_types::WorkspaceId;

mod pages;
pub use pages::{CallAsked, OwnRecords, PagePresence, PageViews, Pages, PersonNotices, Present};

/// The most sessions one device keeps for its person's keys at once.
const MAX_SESSIONS: usize = 256;

/// An action host every call of one run goes through, as the caller it
/// admitted.
pub type SessionHost = Arc<dyn ActionProvider + Send + Sync>;

/// A device's action broker as a key's sessions reach it.
pub trait Sessions: Send + Sync {
    /// The workspace (its UUID) the host's session calls `workspace_id`, when
    /// this device answers its actions.
    fn workspace(&self, workspace_id: WorkspaceId) -> Option<String>;

    /// A session for `key`, `whose` it is, in `workspace`: the host its calls go through and
    /// the caller they go as. An agent's grant of the person's is admitted as the broker admits
    /// an agent at this device's MCP server; a device as its own person, its calls decided by
    /// the workspace's grants for them. A refusal says why.
    ///
    /// # Errors
    /// The workspace does not admit a session for the key.
    fn open(
        &self,
        workspace: &str,
        key: &DeviceCert,
        whose: Whose,
    ) -> Result<(SessionHost, Caller), String>;

    /// A named agent the workspace already admitted on this peer link. It can never be
    /// opened as a personal device or as an independent key.
    ///
    /// # Errors
    /// The host cannot verify the peer's admission.
    fn open_peer_agent(
        &self,
        _workspace: &str,
        _key: &DeviceCert,
        _peer: &Caller,
    ) -> Result<(SessionHost, Caller), String> {
        Err("this host does not serve agents on peer links".into())
    }
}

/// The record actions of the workspaces a device hosts, answered for its
/// person's keys by its own broker: the device's
/// [`AppActionServer`](tilo_workspace_service::app_serving::AppActionServer).
pub struct KeySessions {
    runs: Arc<Runs>,
    /// The workspaces' apps as web pages, each a view of the run of the key that opened it.
    pages: Pages,
}

/// The runs of the keys this device answers, by workspace and key: what a key's calls and the
/// pages its browser opens go through alike.
#[derive(Default)]
struct Runs {
    /// The person's devices and the sessions the keys run in, once they run: a host opens
    /// before the store and the broker it serves. Let go of as the part that served them ends,
    /// since what it serves reaches the part's app broker back.
    serving: std::sync::RwLock<Option<Serving>>,
    open: Arc<OpenSessions>,
}

struct Serving {
    devices: Arc<PersonalDevices>,
    sessions: Arc<dyn Sessions>,
}

struct Session {
    cert: DeviceCert,
    host: SessionHost,
    caller: Caller,
    peer: Option<Caller>,
}

/// Named agents on separate peer links have separate executions, even under the same key.
type SessionKey = (WorkspaceId, [u8; 32], Whose, Option<uuid::Uuid>);
type OpenSessions = std::sync::Mutex<HashMap<SessionKey, Session>>;

impl Session {
    /// A second frame can use only the caller and link that opened the run. New grants do not
    /// expand a live run. A narrower caller cannot borrow the run's older, wider grants.
    fn serves(&self, incoming: Option<&Caller>) -> bool {
        match (&self.peer, incoming) {
            (None, None) => true,
            (Some(held), Some(peer)) => {
                let now = peer.granted();
                held.execution_id() == peer.execution_id()
                    && peer.execution_is_live()
                    && held.kept() == peer.kept()
                    && held.forwarder() == peer.forwarder()
                    && held.granted().iter().all(|grant| now.contains(grant))
            }
            _ => false,
        }
    }
}

/// Check the key's scope before opening or reusing a session. A named grant admits the agent
/// the peer authenticated on this exact link. The peer cannot switch to an independent key or
/// a personal device's run by changing evidence.
fn peer_agent<'a>(
    caller: &'a Caller,
    key: &DeviceCert,
    workspace: &str,
    own_apps: bool,
) -> Result<Option<&'a Caller>, ActionCallError> {
    if key
        .capabilities
        .agent
        .as_ref()
        .is_some_and(|scope| !scope.reaches(workspace))
        || !key.capabilities.reaches_workspace(workspace)
    {
        return Err(ActionCallError::Refused {
            reason: Refusal::OutOfScope.reason(),
        });
    }
    match &key.capabilities.agent {
        Some(AgentScope::Agent(_))
            if own_apps && caller.is_from_another_device() && caller.execution_is_live() =>
        {
            Ok(Some(caller))
        }
        Some(AgentScope::Agent(_) | AgentScope::AgentHash { .. }) => {
            Err(ActionCallError::NotPermitted)
        }
        _ if caller.is_from_another_device()
            && caller.acting().agent_id().is_some_and(|id| {
                key.capabilities.agent.is_none()
                    || key.capabilities.server_key
                    || !tilo_member_types::is_key_agent(id, &key.device_public_key)
                    || caller.user_public_key() != Some(&key.user_public_key)
                    || caller.device_public_key() != Some(&key.device_public_key)
            }) =>
        {
            Err(ActionCallError::NotPermitted)
        }
        _ => Ok(None),
    }
}

/// What the session a key works in needs, to be opened: a key's first call, or its first under
/// a renewed certificate.
struct Opening {
    sessions: Arc<dyn Sessions>,
    workspace: String,
    at: SessionKey,
    key: DeviceCert,
    peer: Option<Caller>,
}

/// The session a key's call runs in: open, or opened on a thread of its own because the call
/// came on the app runtime's thread, which never waits on the workspaces it is admitted by.
enum Run {
    /// The open session and the caller it serves, boxed: the enum stays a pointer either way.
    Open(Box<(SessionHost, Caller)>),
    /// The session opening on its own thread, boxed with it.
    Opening(Box<Opening>),
}

impl Opening {
    /// Open the session and keep it in `open`: the one another call opened meanwhile, when one
    /// did, and this one retired.
    fn open(self, sessions: &Arc<OpenSessions>) -> Result<(SessionHost, Caller), ActionCallError> {
        let (host, caller) = match &self.peer {
            Some(peer) => self
                .sessions
                .open_peer_agent(&self.workspace, &self.key, peer),
            None => self.sessions.open(&self.workspace, &self.key, self.at.2),
        }
        .map_err(|reason| ActionCallError::Refused { reason })?;
        let mut open = sessions.lock_recover();
        if let Some(run) = open.get(&self.at)
            && run.cert == self.key
        {
            let kept = (run.serves(self.peer.as_ref())
                && (self.peer.is_none() || run.caller.execution_is_live()))
            .then(|| (Arc::clone(&run.host), run.caller.clone()));
            drop(open);
            host.retire_execution(&caller);
            return kept.ok_or(ActionCallError::NotPermitted);
        }
        let link = self.peer.as_ref().and_then(Caller::execution_lease);
        open.insert(
            self.at,
            Session {
                cert: self.key,
                host: Arc::clone(&host),
                caller: caller.clone(),
                peer: self.peer,
            },
        );
        drop(open);
        if let Some(link) = link {
            // The session key includes this exact transport execution. Closing the connection
            // retires its observation and cancellation rights even if nobody sends another frame.
            let sessions = Arc::downgrade(sessions);
            let at = self.at;
            tilo_rt::part().spawn(async move {
                link.closed().await;
                let ended = sessions
                    .upgrade()
                    .and_then(|open| open.lock_recover().remove(&at));
                if let Some(run) = ended {
                    run.host.retire_execution(&run.caller);
                }
            });
        }
        Ok((host, caller))
    }
}

impl KeySessions {
    /// Sessions nobody answers yet: every message is refused as not running
    /// until [`Self::serve`].
    #[must_use]
    pub fn new() -> Arc<Self> {
        let runs = Arc::new(Runs::default());
        Arc::new(Self {
            pages: Pages::over(Arc::clone(&runs)),
            runs,
        })
    }

    /// Answer the keys `devices` says are the person's through `sessions` from
    /// now on. A second call is ignored.
    pub fn serve(&self, devices: Arc<PersonalDevices>, sessions: Arc<dyn Sessions>) {
        *self.runs.serving.write_recover() = Some(Serving { devices, sessions });
    }

    /// Let go of what the keys run in, as the part that started it ends: the sessions they
    /// answer in, which reach this part's broker back, and the runs open now.
    pub fn end(&self) {
        *self.runs.serving.write_recover() = None;
        self.runs.open.lock_recover().clear();
    }

    /// The actual broker caller for the single agent link in a test.
    #[cfg(test)]
    pub(crate) fn admitted_peer(
        &self,
        workspace: WorkspaceId,
        key: [u8; 32],
    ) -> Option<(Caller, Caller)> {
        self.runs.open.lock_recover().iter().find_map(|(at, run)| {
            let peer = run.peer.as_ref()?;
            (at.0 == workspace && at.1 == key).then(|| (peer.clone(), run.caller.clone()))
        })
    }

    /// The workspaces' apps as web pages, which show apps' views through what
    /// [`Pages::show_through`] is handed.
    #[must_use]
    pub const fn pages_served(&self) -> &Pages {
        &self.pages
    }
}

impl Runs {
    /// The workspace `workspace_id` names on this device, when it answers its actions.
    fn workspace(&self, workspace_id: WorkspaceId) -> Option<String> {
        self.serving
            .read_recover()
            .as_ref()?
            .sessions
            .workspace(workspace_id)
    }

    /// The person's devices, once this device's actions run.
    fn devices(&self) -> Option<Arc<PersonalDevices>> {
        self.serving
            .read_recover()
            .as_ref()
            .map(|serving| Arc::clone(&serving.devices))
    }

    /// The session `key` works in on `workspace_id`, opened now if it has none, once its scope
    /// reaches the workspace and the key is the person's, or a member's asking for what is the
    /// workspace's (`own_only` says it asks for what is this device's own): `caller` is who the
    /// workspace's roster admitted it as on the link.
    ///
    /// A page (`page`) is its person at their browser, never an agent of theirs: its key runs as
    /// that person on that device, the workspace deciding for them as for any member's device,
    /// this device's own person included.
    fn run(
        &self,
        workspace_id: WorkspaceId,
        (caller, key): (&Caller, &DeviceCert),
        (own_only, page): (bool, bool),
    ) -> Result<Run, ActionCallError> {
        let taken = {
            let serving = self.serving.read_recover();
            serving
                .as_ref()
                .map(|serving| (Arc::clone(&serving.devices), Arc::clone(&serving.sessions)))
        };
        let (devices, sessions) = taken.ok_or_else(|| ActionCallError::Unavailable {
            reason: "this device's actions are not running yet".into(),
        })?;
        let workspace = sessions
            .workspace(workspace_id)
            .ok_or(ActionCallError::UnknownAction)?;
        let whose = match devices.admit(key.device_public_key, key) {
            Ok(_) if page => Whose::Member,
            Ok(whose) => whose,
            Err(refusal) => {
                self.end(workspace_id, &key.device_public_key);
                return Err(ActionCallError::Refused {
                    reason: refusal.reason(),
                });
            }
        };
        if whose == Whose::Member {
            if own_only {
                return Err(ActionCallError::Refused {
                    reason: Refusal::OtherPerson.reason(),
                });
            }
            // The member as the roster admitted their device: their person, on that device, and
            // never an agent or an app of theirs taken for them.
            let person = hex::encode(key.user_public_key);
            if !caller.acting().is_person()
                || caller.acting().app().is_some()
                || caller.acting().person_id() != Some(person.as_str())
                || caller.device_public_key() != Some(&key.device_public_key)
            {
                return Err(ActionCallError::Refused {
                    reason: "another person's agent or app acts on their own devices, not here"
                        .into(),
                });
            }
        }
        let peer = peer_agent(
            caller,
            key,
            &workspace,
            whose == Whose::Own && !own_only && !page,
        )?;
        let at = (
            workspace_id,
            key.device_public_key,
            whose,
            peer.and_then(Caller::execution_id),
        );
        let mut open = self.open.lock_recover();
        if let Some(run) = open.get(&at)
            && run.cert == *key
            && run.caller.execution_is_live()
        {
            if !run.serves(peer) {
                return Err(ActionCallError::NotPermitted);
            }
            return Ok(Run::Open(Box::new((
                Arc::clone(&run.host),
                run.caller.clone(),
            ))));
        }
        // A key that renewed its certificate starts its run again under the
        // one it shows now. A run that something else ended (its agent taken out of the
        // workspace) is let go of, and the key is told why: never served on.
        let renewed = open.remove(&at);
        if let Some(run) = renewed {
            run.host.retire_execution(&run.caller);
            let why = run
                .caller
                .execution_lease()
                .and_then(|lease| lease.ended_because().map(str::to_owned));
            if run.cert == *key
                && let Some(reason) = why
            {
                return Err(ActionCallError::Refused { reason });
            }
        }
        if open.len() >= MAX_SESSIONS {
            return Err(ActionCallError::Unavailable {
                reason: "this device sessions as many of its person's keys as it takes".into(),
            });
        }
        drop(open);
        let opening = Opening {
            sessions: Arc::clone(&sessions),
            workspace,
            at,
            key: key.clone(),
            peer: peer.cloned(),
        };
        // Opening admits the key in its workspace, which waits on the workspaces: never on the
        // part's runtime's own thread, whose every task would wait with it.
        if tilo_rt::part().is_runtime_thread() {
            return Ok(Run::Opening(Box::new(opening)));
        }
        let (host, caller) = opening.open(&self.open)?;
        Ok(Run::Open(Box::new((host, caller))))
    }

    /// The run of a page `key`'s browser opens ([`Self::run`]), opened here for a caller on a
    /// thread of its own, which may wait on the workspaces: the host the page's calls go through
    /// and the caller they go as.
    fn opened(
        &self,
        workspace_id: WorkspaceId,
        (caller, key): (&Caller, &DeviceCert),
    ) -> Result<(SessionHost, Caller), ActionCallError> {
        match self.run(workspace_id, (caller, key), (false, true))? {
            Run::Open(open) => Ok(*open),
            Run::Opening(opening) => opening.open(&self.open),
        }
    }

    /// End the runs `device` works in on `workspace_id`, if it has any.
    fn end(&self, workspace_id: WorkspaceId, device: &[u8; 32]) {
        let ended: Vec<Session> = {
            let mut open = self.open.lock_recover();
            let keys: Vec<_> = open
                .keys()
                .filter(|(workspace, key, ..)| *workspace == workspace_id && key == device)
                .copied()
                .collect();
            let ended = keys.iter().filter_map(|key| open.remove(key)).collect();
            drop(open);
            ended
        };
        for run in ended {
            run.host.retire_execution(&run.caller);
        }
    }
}

impl AppActionServer for KeySessions {
    fn pages(&self) -> Option<&dyn tilo_workspace_service::app_serving::AppPages> {
        Some(&self.pages)
    }

    /// Only a key's certified session reaches a run: without the certificate
    /// there is no key to hold to its scope.
    fn serve(
        &self,
        _workspace_id: WorkspaceId,
        _caller: &Caller,
        message: RemoteActionMessage,
    ) -> Option<Pending<RemoteActionMessage>> {
        tilo_actions::remote::refuse(&message, ActionCallError::NotPermitted).map(Pending::ready)
    }

    fn serve_certified(
        &self,
        workspace_id: WorkspaceId,
        caller: &Caller,
        certificate: &DeviceCert,
        message: RemoteActionMessage,
    ) -> Option<Pending<RemoteActionMessage>> {
        // Each invocation must also be signed by this exact agent key for this workspace.
        // The peer service checks signed frames and replay; an unsigned invoke is insufficient
        // even on a live link whose ordinary catalogue requests are authenticated.
        if let Some(AgentScope::Agent(grant)) = &certificate.capabilities.agent
            && let RemoteActionMessage::Invoke(request) = &message
        {
            let verified = self.runs.devices().is_some_and(|devices| {
                tilo_server_protocol::invocation::verify_agent_invocation(
                    &workspace_id.to_string(),
                    request,
                    (
                        &certificate.user_public_key,
                        &grant.agent,
                        &certificate.device_public_key,
                    ),
                    &devices.revocations(),
                    tilo_clock::unix_now_ns(),
                )
                .is_ok_and(|signer| signer == *certificate)
            });
            if !verified {
                return tilo_actions::remote::refuse(&message, ActionCallError::NotPermitted)
                    .map(Pending::ready);
            }
        }
        let own_only = crate::personal_devices::this_device_only(&message);
        match self
            .runs
            .run(workspace_id, (caller, certificate), (own_only, false))
        {
            Ok(Run::Open(open)) => {
                let (host, caller) = *open;
                tilo_action_calls::serve(&host, &caller, message)
            }
            Ok(Run::Opening(opening)) => {
                let opening = *opening;
                let open = Arc::clone(&self.runs.open);
                let replies = tilo_actions::remote::refuse(
                    &message,
                    ActionCallError::Unavailable {
                        reason: String::new(),
                    },
                )
                .is_some();
                let (done, answer) = tilo_actions::remote::pending();
                std::thread::spawn(move || {
                    let served = match opening.open(&open) {
                        Ok((host, caller)) => tilo_action_calls::serve(&host, &caller, message),
                        Err(refusal) => {
                            tilo_actions::remote::refuse(&message, refusal).map(Pending::ready)
                        }
                    };
                    if let Some(served) = served {
                        served.then(move |answered| {
                            if let Some(answered) = answered {
                                done.complete(answered);
                            }
                        });
                    }
                });
                replies.then_some(answer)
            }
            Err(refusal) => tilo_actions::remote::refuse(&message, refusal).map(Pending::ready),
        }
    }

    fn forget_workspace(&self, workspace_id: WorkspaceId) {
        let ended: Vec<Session> = {
            let mut open = self.runs.open.lock_recover();
            let keys: Vec<_> = open
                .keys()
                .filter(|(workspace, ..)| *workspace == workspace_id)
                .copied()
                .collect();
            let ended = keys.iter().filter_map(|key| open.remove(key)).collect();
            drop(open);
            ended
        };
        for run in ended {
            run.host.retire_execution(&run.caller);
        }
    }
}
