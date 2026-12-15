//! Where this device of the person's goes: the server it enters their workspaces through.
//!
//! A device that keeps a copy of its person's workspace writes none of it down. The ticket a computer logs in with names that server, which the
//! daemon keeps in memory while it takes the person's own workspace in from there; from then on,
//! and after every later start, the device's copy of that workspace names it: the host that keeps
//! the workspace's keys and is not this device. A device placed for records of one workspace keeps
//! no copy: its host is the one its ticket's login names on this start ([`super::confined`]). The device and its
//! person are its certificate's,
//! and so is the agent that runs on it, which its label names first ([`agent_of`]).

use std::sync::{Arc, Mutex};

use tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1;
use tilo_device_identity::login::{Device, ServerAddress};
use tilo_lock::MutexRecover as _;
use tilo_user_identity::DeviceCert;

use super::workspaces::{ServiceWorkspaces, block_on_owned};
use tilo_desktop_model::WorkspaceId;
use tilo_workspace_service::workspaces::MemberDevice;

/// The site a device names whose server names none of its own.
const SITE: &str = "https://tilo.sh/";

/// How long a device that could not be taken into its person's own workspace waits before it is
/// asked for again: a server that is away is not asked on every call the daemon answers.
const ENTER_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);

/// How long a device the person's own workspace admitted waits for the copy it brings: the copy
/// comes over the link the admission named, never from entering again.
const KEPT_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

/// How long one attempt at entering the workspace a login named waits for its copy, once its host
/// has answered: a host that answers hands the copy over with its answer, so an attempt that
/// waits longer waits on a host that is away. The enter gives up within it and asks again, so a
/// host that answers again is reached within seconds rather than a call's deadline.
const ENTER_WITHIN: std::time::Duration = super::services::ENTER_WITHIN;

/// How long the device keeping the person's own workspace has to let this device in: the reach
/// the protocol gives entering that workspace, which a first join over a relay may take. A device
/// that has gone away, as one does once it handed the workspace a login named to this one, is said
/// to be away after it rather than waited on for as long as reaching it takes.
const LET_IN_WITHIN: std::time::Duration = tilo_server_protocol::entering::ENTERING_DEADLINE;

/// The server this device enters its person's workspaces through, once it knows one.
pub(crate) struct Home {
    workspaces: Arc<ServiceWorkspaces>,
    cert: DeviceCert,
    /// The device the ticket this computer logged in with made of it, while this daemon runs.
    entered: Option<Device>,
    found: Mutex<Option<Device>>,
    /// Set once this device wrote the person's list from what it knows of their workspaces: held
    /// while it writes, so one write runs at a time.
    listed: Arc<tokio::sync::Mutex<bool>>,
    /// What this device's home knows of the person's own workspace here.
    taken: tokio::sync::Mutex<Taken>,
}

/// What this device's home knows of the person's own workspace, and when it last asked for it.
#[derive(Default)]
struct Taken {
    /// The copy is kept here.
    held: bool,
    /// The server has taken this device in for the workspace: a second entry repeats what it
    /// answered, and a host that holds no record of the device issues another invitation for it.
    admitted: bool,
    /// When the entry was last asked for, so an away server is not asked on every call.
    asked: Option<std::time::Instant>,
    /// What watches for the copy a session that is in brings, while one does.
    watching: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Taken {
    /// The watch for the copy ends with the home that started it.
    fn drop(&mut self) {
        if let Some(watching) = self.watching.take() {
            watching.abort();
        }
    }
}

impl Home {
    /// The home of the device `cert` certifies, kept in `workspaces`, entered through `entered`
    /// when this computer just logged in with a ticket.
    pub(crate) fn new(
        workspaces: Arc<ServiceWorkspaces>,
        cert: DeviceCert,
        entered: Option<Device>,
    ) -> Self {
        let entered = entered.filter(|device| {
            device.cert.device_public_key == cert.device_public_key
                && device.cert.user_public_key == cert.user_public_key
        });
        Self {
            workspaces,
            cert,
            entered,
            found: Mutex::new(None),
            listed: Arc::default(),
            taken: tokio::sync::Mutex::default(),
        }
    }

    /// The device this computer is, as it enters its person's workspaces: through the server
    /// the ticket named while this daemon runs, else through the one its copy of the person's
    /// workspace names. `None` while neither names one: asked again, it is there once the copy
    /// arrives. Awaited: the copy is read on the runtime this device's programs run on, so a
    /// program of the person's asking through the daemon waits here without waiting on itself.
    ///
    /// A device that holds no copy of the person's own workspace is taken into it here, at the
    /// server it enters through: where their list of workspaces is read, and what their other
    /// devices read it from. It cannot come from the list, which names where each workspace is
    /// kept: a device that holds none of their own workspace reads none of the list.
    pub(crate) async fn get(&self) -> Option<Device> {
        let found = if let Some(found) = self.known() {
            found
        } else {
            let found = match &self.entered {
                Some(entered) => entered.clone(),
                None => self.named().await?,
            };
            self.found.lock_recover().get_or_insert(found).clone()
        };
        self.list_after_entry(&found).await;
        Some(found)
    }

    /// Write the person's list once their own workspace is here, taking it in through the one
    /// gate that does ([`Self::enter_person_workspace`]): what [`Self::get`] and a login's entry
    /// ([`entered_while_running`]) both ask, so neither takes it in beside the other.
    pub(crate) async fn list_after_entry(&self, device: &Device) {
        if self.enter_person_workspace(device).await {
            self.list_here(device);
        }
    }

    /// Take this device into its person's own workspace at the server its login names, once it
    /// is not held here: the server admits a device of theirs by the certificate their root
    /// signed for its key, and answers where the workspace is kept. Whether it is held here now.
    /// A device confined to one workspace keeps none of it, and asks for none.
    ///
    /// A device the server admitted already is not entered again, whatever became of the copy:
    /// what a device waits for then is the copy the admission brings, over the link it named.
    /// A device whose session is in enters its workspaces through it, and is not entered again
    /// beside it: one connection per key, so a second would cut the one it has.
    async fn enter_person_workspace(&self, device: &Device) -> bool {
        let mut taken = self.taken.lock().await;
        if taken.held {
            return true;
        }
        if self
            .workspaces
            .copies()
            .state(&self.person())
            .await
            .is_some()
        {
            taken.held = true;
            return true;
        }
        if self.workspaces.session().is_some() && self.workspaces.confined().is_none() {
            self.await_over_session(&mut taken, device);
            return false;
        }
        if self.workspaces.confined().is_some()
            || taken.admitted
            || taken
                .asked
                .is_some_and(|asked| asked.elapsed() < ENTER_AGAIN)
        {
            return false;
        }
        taken.asked = Some(std::time::Instant::now());
        let candidates = candidates_for(&self.workspaces, &self.cert, device).await;
        let (admitted, held, entered_via) =
            taken_in(&self.workspaces, &candidates, &self.person()).await;
        if let Some(fallback) = entered_via
            && fallback.server_cert.device_public_key != device.server_cert.device_public_key
        {
            *self.found.lock_recover() = Some(fallback);
        }
        taken.admitted |= admitted;
        taken.held = held;
        held
    }

    /// A device whose session is in takes the person's own workspace in over that session, never
    /// by entering beside it: the copy it brings is watched for, once at a time, and the device
    /// keeping the workspace is away when it is not here within [`LET_IN_WITHIN`]. Said so in the
    /// person's words, and cleared when the copy arrives.
    fn await_over_session(&self, taken: &mut Taken, device: &Device) {
        if taken
            .watching
            .as_ref()
            .is_some_and(|watching| !watching.is_finished())
        {
            return;
        }
        // Held weakly: the watch is no part of the device's workspaces, and ends with them and
        // with this home rather than keeping a stopped part's service alive.
        let workspaces = Arc::downgrade(&self.workspaces);
        let own = self.person();
        let away = device.server_cert.device_label.clone();
        let key = hex::encode(&device.server_cert.device_public_key[..4]);
        taken.watching = Some(tokio::spawn(async move {
            let arrived = if let Ok(arrived) =
                tokio::time::timeout(LET_IN_WITHIN, arrives(&workspaces, &own)).await
            {
                arrived
            } else {
                tracing::warn!(
                    workspace = %own,
                    device = %key,
                    within_s = LET_IN_WITHIN.as_secs(),
                    "the person's own workspace did not arrive over this device's session in time"
                );
                refused(&own, Some(Refusal::Away { device: away }));
                arrives(&workspaces, &own).await
            };
            if arrived {
                refused(&own, None);
            }
        }));
    }

    /// Write the person's list of their workspaces here, once it is written, when this device
    /// keeps their root and so is the one that writes it: the workspace its login named, as the
    /// server keeps it, and every workspace its copy records them in. A server that keeps their
    /// own workspace cannot write the list, so their other devices would read none.
    ///
    /// The list is kept in the person's own workspace, which [`Self::get`] has taken in before
    /// this runs: writing it is one change to a copy, so it runs beside the answer this home gives
    /// and a caller waiting on this device is never held behind it. A write that did not happen is
    /// asked again by the next [`Self::get`].
    fn list_here(&self, device: &Device) {
        let listed = Arc::clone(&self.listed);
        let workspaces = Arc::clone(&self.workspaces);
        let cert = self.cert.clone();
        let device = device.clone();
        tokio::spawn(async move { list_unless_listed(&listed, workspaces, cert, device).await });
    }

    /// [`Self::get`] for a thread that does not drive the app runtime: it waits on the copy's
    /// read there instead of yielding to it, which a task of that runtime cannot do.
    pub(crate) fn get_blocking(&self) -> Option<Device> {
        if let Some(found) = self.known() {
            return Some(found);
        }
        if let Ok(app) = tilo_rt::try_part() {
            debug_assert!(
                !app.is_runtime_thread(),
                "a task of the part's runtime asks Home::get instead: this read waits on it"
            );
        }
        let found = self.entered.clone().or_else(|| self.in_copy())?;
        Some(self.found.lock_recover().get_or_insert(found).clone())
    }

    /// Enter through `device` from now on: the server the person's workspace names now
    /// ([`Self::moved`]). A server this device did not enter through yet holds no record of it,
    /// so it is entered there once more: what it asked the last one is no answer about this one.
    pub(crate) fn enter_through(&self, device: Device) {
        *self.found.lock_recover() = Some(device);
        if let Ok(mut taken) = self.taken.try_lock() {
            *taken = Taken::default();
        }
    }

    /// The device this home knows it enters through, without reading the copy for it.
    pub(crate) fn known(&self) -> Option<Device> {
        self.found.lock_recover().clone()
    }

    /// A server the copy names that this home does not enter through yet, once the copy names
    /// one: the device as it enters through it. Waits on the copy's governance changes, so a
    /// server named after this daemon started is entered through as soon as it keeps the
    /// person's workspace: one this device is still handing it to is not gone to yet.
    pub(crate) async fn moved(&self) -> Device {
        let person = self.person();
        let mut governance = self.workspaces.copies().governance_changes();
        // What this home enters through as it starts following the copy: what it entered through
        // before, else what the copy named then, else none.
        let found = self.found.lock_recover().clone();
        let current = match found {
            Some(found) => Some(found),
            None => self.entered.clone().or(self.named().await),
        };
        let entering = current.map(|current| current.server_cert.device_public_key);
        loop {
            if let Some(named) = self.named().await
                && Some(named.server_cert.device_public_key) != entering
            {
                return named;
            }
            loop {
                match governance.recv().await {
                    Ok(changed) if changed != person => {}
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return std::future::pending().await;
                    }
                }
            }
        }
    }

    /// The person's own workspace, where their servers are named.
    fn person(&self) -> String {
        tilo_server_protocol::servers::person_workspace_id(&self.cert.user_public_key)
    }

    /// The device as this device's copy of the person's workspace names its server.
    fn in_copy(&self) -> Option<Device> {
        let own = Arc::clone(&self.workspaces);
        let cert = self.cert.clone();
        block_on_owned(async move { named_in(&own, &cert).await })
    }

    /// [`Self::in_copy`], asked from a task.
    async fn named(&self) -> Option<Device> {
        named_in(&self.workspaces, &self.cert).await
    }
}

/// The person's services take a login in while they run: `device`'s workspaces are entered and
/// held here, as the start that first entered through it holds them, and the person's list is
/// written from what it brought. A login answered by the device's own actions while their part
/// runs is taken in here, so no part has to start again for it to be kept.
pub(crate) async fn entered_while_running(home: &Home, device: &Device) -> Result<(), String> {
    let workspaces = &home.workspaces;
    // The workspace the entry names is entered here now, by the path a start enters through: the
    // session this device's service lent has it entered at its host, and the host's address is
    // kept with it, which the member copy is taken in by. A copy its host does not take in is the
    // login's to say, not one to pass over: the person's list reads what the part keeps.
    // The part acts as the device this login made from now on: the host that lists this
    // computer knows the certificate the login filed, and a member copy proves with that one,
    // not the certificate the part started with.
    workspaces
        .copies()
        .set_member_device(Arc::new(MemberDevice {
            cert: device.cert.clone(),
            signer: workspaces.signer(),
        }));
    let workspace = WorkspaceId::parse(&device.workspace)
        .ok_or_else(|| format!("the login names no workspace: {}", device.workspace))?;
    let candidates = if device.workspace == home.person() {
        candidates_for(workspaces, &home.cert, device).await
    } else {
        vec![device.clone()]
    };
    let within = ENTER_WITHIN.as_secs();
    // The session this device's service lent takes the workspace in as its host answers the
    // address it keeps it at, which is told here as it is kept. A copy the host does not take in
    // is the login's to say, not one to pass over: the person's list reads what the part keeps.
    let entering = async {
        let mut failures = Vec::new();
        for (index, candidate) in candidates.iter().enumerate() {
            let deadline = tokio::time::sleep(ENTER_WITHIN).deadline();
            let server = short_host_id(candidate);
            let entered = match tokio::time::timeout_at(
                deadline,
                entered_here(workspaces, candidate),
            )
            .await
            {
                Ok(Ok(entered)) => entered,
                Ok(Err(error)) => {
                    failures.push(format!("{server}: {error:#}"));
                    if index.saturating_add(1) < candidates.len() {
                        tracing::warn!(
                            %workspace,
                            host = %server,
                            why = format!("{error:#}"),
                            "the server did not take this device into the workspace; trying next host"
                        );
                    }
                    continue;
                }
                Err(_) => {
                    failures.push(format!(
                        "{server}: did not let this device in within {within} s"
                    ));
                    if index.saturating_add(1) < candidates.len() {
                        tracing::warn!(
                            %workspace,
                            host = %server,
                            within_s = within,
                            "the server did not let this device into the workspace in time; trying next host"
                        );
                    }
                    continue;
                }
            };
            let kept = workspaces
                .kept_within(
                    workspace,
                    deadline.saturating_duration_since(tokio::time::Instant::now()),
                )
                .await;
            entered.close();
            if kept {
                return Ok(());
            }
            failures.push(format!(
                "{server}: let this device in, but this device's service did not take the workspace in within {within} s"
            ));
        }
        Err(format!(
            "the workspace {workspace} this computer logged into is not here: {}",
            failures.join("; ")
        ))
    };
    // The device the login names may have handed the workspace to this one, before this entry
    // or while it waits: that device serves it no more, and this one serves it itself. Its
    // answer says nothing of what this device holds, so the entry ends there, as
    // [`taken_in`] ends its wait.
    tokio::select! {
        entered = entering => entered?,
        () = served_here(workspaces, workspace) => {}
    }
    // The workspace is entered: writing the person's list from it is no step of the entry, and
    // is bounded by its own steps' deadlines, not the entry's. Failing the entry there would have
    // it entered again and again while this device already serves the workspace.
    home.list_after_entry(device).await;
    Ok(())
}

/// The device `workspaces` enters the workspaces the login `device` names through: at the address
/// its entry gives, admitted as this device, or why it could not.
async fn entered_here(
    workspaces: &Arc<ServiceWorkspaces>,
    device: &Device,
) -> anyhow::Result<tilo_session_client::device::Device> {
    tilo_api::daemon::enter::connect_signed(workspaces.signer(), device, Some(workspaces.lent()))
        .await
}

/// Write the person's list of their workspaces here, once this device holds a copy of their own
/// workspace: the workspace its login named, as the server keeps it, and every workspace its copy
/// records them in. Whether it was written: not while their own workspace is not here, nor when a
/// write failed.
async fn list_the_persons_workspaces(
    workspaces: Arc<ServiceWorkspaces>,
    cert: DeviceCert,
    device: Device,
) -> bool {
    let copies = workspaces.copies();
    let person = cert.user_public_key;
    let own = tilo_server_protocol::servers::person_workspace_id(&person);
    if copies.state(&own).await.is_none() {
        return false;
    }
    let name = device
        .workspace_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    // Written only where no write failed: one that did is written again by the next listing.
    let named = match name {
        Some(name) => copies
            .listing_landed(&person, &device.workspace, name)
            .await
            .is_some(),
        None => true,
    };
    let known = copies.list_known_for(&person).await;
    named && known
}

/// Write the person's list unless `listed` says it was written: held while it writes, and set
/// only once every write landed, so a write that failed is written by the next look.
async fn list_unless_listed(
    listed: &tokio::sync::Mutex<bool>,
    workspaces: Arc<ServiceWorkspaces>,
    cert: DeviceCert,
    device: Device,
) {
    let mut listed = listed.lock().await;
    if !*listed {
        *listed = list_the_persons_workspaces(workspaces, cert, device).await;
    }
}

/// Why the person's own workspace, by its key, did not take this device in, the last time it was
/// asked: what a device's view shows while it waits for that workspace. Gone once it is taken in.
static REFUSED: Mutex<std::collections::BTreeMap<String, Refusal>> =
    Mutex::new(std::collections::BTreeMap::new());

/// Why the person's own workspace did not take this device in: each worded for the person by
/// what they can do about it, while what was answered goes to the log.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum Refusal {
    /// The device keeping it did not answer within [`LET_IN_WITHIN`]: named as its certificate
    /// names it, which is how the person named it.
    Away { device: String },
    /// It could not be entered from here: no answer that this device reads came back.
    Unreached,
    /// The device keeping it answered, and did not let this one in.
    NotLetIn,
    /// This device's login ended, or does not read: it signs in again.
    SignInAgain,
    /// This device speaks an older protocol than the device keeping it.
    TooOld,
}

impl Refusal {
    /// Why entering failed, from its error, whose chain goes to the log.
    fn entering(error: &anyhow::Error) -> Self {
        use tilo_api::daemon::enter::NotEntered;
        match tilo_api::daemon::enter::not_entered(error) {
            NotEntered::Unreached => Self::Unreached,
            NotEntered::Refused(_) | NotEntered::NotLetIn | NotEntered::Confined => Self::NotLetIn,
            NotEntered::LoginEnded | NotEntered::LoginDamaged => Self::SignInAgain,
            NotEntered::TooOld => Self::TooOld,
        }
    }

    /// Why joining failed: a host that answered no did not let it in; a host that could not be
    /// reached for the copy refused nothing and is said to be unreached; anything else is read
    /// from the error as entering's is.
    fn joining(error: tilo_server_client::CertifyError) -> Self {
        match error {
            // The host that keeps the workspace could not be reached for the copy: the device
            // keeping it is unreached, and refused nothing.
            tilo_server_client::CertifyError::Transport(
                tilo_server_client::LinkError::Unavailable(_),
            ) => Self::Unreached,
            tilo_server_client::CertifyError::Denied(_) => Self::NotLetIn,
            other => Self::entering(&other.into()),
        }
    }

    /// The refusal in the person's words, as a `kind` of device shows it about itself.
    pub(crate) fn worded(
        &self,
        kind: crate::in_process::DeviceKind,
    ) -> crate::in_process::OwnRefused {
        let kind = [("kind", kind.name().into())];
        let (title, words) = match self {
            Self::Away { device } if device.trim().is_empty() => (
                crate::i18n::t("own-workspace-device-away-title"),
                crate::i18n::t("own-workspace-device-away-unnamed"),
            ),
            Self::Away { device } => (
                crate::i18n::t("own-workspace-device-away-title"),
                crate::i18n::t_args(
                    "own-workspace-device-away",
                    &[("device", device.as_str().into())],
                ),
            ),
            Self::Unreached => (
                crate::i18n::t("own-workspace-unreached-title"),
                crate::i18n::t_args("own-workspace-unreached", &kind),
            ),
            Self::NotLetIn => (
                crate::i18n::t_args("own-workspace-refused-title", &kind),
                crate::i18n::t_args("own-workspace-not-let-in", &kind),
            ),
            Self::SignInAgain => (
                crate::i18n::t_args("own-workspace-refused-title", &kind),
                crate::i18n::t_args("own-workspace-sign-in-again", &kind),
            ),
            Self::TooOld => (
                crate::i18n::t_args("own-workspace-refused-title", &kind),
                crate::i18n::t_args("own-workspace-too-old", &kind),
            ),
        };
        crate::in_process::OwnRefused { title, words }
    }
}

/// Why the person's own workspace `own` did not take this device in the last time it was asked,
/// when it did not, in the person's words.
pub(crate) fn refusal(own: &str) -> Option<Refusal> {
    REFUSED.lock_recover().get(own).cloned()
}

fn refused(own: &str, why: Option<Refusal>) {
    let mut refused = REFUSED.lock_recover();
    match why {
        Some(why) => refused.insert(own.to_owned(), why),
        None => refused.remove(own),
    };
}

/// Outcome of attempting to take the person's own workspace in from one candidate host.
enum JoinOutcome {
    Admitted,
    HandedOver,
    Rejected { reason: String, refusal: Refusal },
    TimedOut,
}

enum TakeInAttempt {
    /// Admitted by this host (or handed over while waiting); `bool` is whether the copy is held.
    Admitted(bool),
    /// This host did not admit us.
    Failed {
        host: String,
        reason: String,
        refusal: Refusal,
    },
}

/// Short hex identifier of a candidate host's device public key for logs and diagnostics.
fn short_host_id(device: &Device) -> String {
    hex::encode(&device.server_cert.device_public_key[..4])
}

/// Ordered candidate hosts starting with `primary`, followed by any other key-holding hosts of the
/// person's workspace, deduplicated by host device key.
async fn candidates_for(
    workspaces: &ServiceWorkspaces,
    cert: &DeviceCert,
    primary: &Device,
) -> Vec<Device> {
    let mut candidates = vec![primary.clone()];
    let mut seen = std::collections::BTreeSet::from([primary.server_cert.device_public_key]);
    for fallback in keeping_devices(workspaces, cert).await {
        if seen.insert(fallback.server_cert.device_public_key) {
            candidates.push(fallback);
        }
    }
    candidates
}

/// Attempt to take the person's own workspace `own` in from one candidate `device`.
async fn try_take_in_from(
    workspaces: &Arc<ServiceWorkspaces>,
    device: &Device,
    own: &str,
) -> TakeInAttempt {
    let deadline = tokio::time::sleep(LET_IN_WITHIN).deadline();
    let host = short_host_id(device);
    let entered = match tokio::time::timeout_at(deadline, entered_here(workspaces, device)).await {
        Ok(Ok(entered)) => entered,
        Ok(Err(why)) => {
            return TakeInAttempt::Failed {
                host,
                reason: format!("{why:#}"),
                refusal: Refusal::entering(&why),
            };
        }
        Err(_) => {
            return TakeInAttempt::Failed {
                host,
                reason: format!("timed out after {} s", LET_IN_WITHIN.as_secs()),
                refusal: Refusal::Away {
                    device: device.server_cert.device_label.clone(),
                },
            };
        }
    };
    // Entered by its id at the device the login names, which admits this device as its person's:
    // the address its host keeps it at is what the member copy is taken in by. Only the entry's
    // own answer is an admission: a connection that came up without it leaves the workspace to be
    // entered again.
    //
    // The wait ends two ways, and both are answers. The device that serves the workspace may let
    // this one in; or the workspace arrives here to keep, because the device that served it handed
    // it over while this one waited on it. The copy that arrived is this device's to serve, so
    // waiting on the device that let go of it says nothing about what this one holds: that wait is
    // over, and it enters nothing. A device that answers neither way within the deadline is away.
    let outcome = tokio::select! {
        answer = entered.join(own) => match answer {
            Ok(_) => JoinOutcome::Admitted,
            Err(error) => JoinOutcome::Rejected {
                reason: error.to_string(),
                refusal: Refusal::joining(error),
            },
        },
        () = kept_here(workspaces, own) => JoinOutcome::HandedOver,
        () = tokio::time::sleep_until(deadline) => JoinOutcome::TimedOut,
    };
    match outcome {
        JoinOutcome::Admitted => {
            refused(own, None);
            workspaces.hold(&entered).await;
            // The copy its entry brings is taken in over the link the admission named, so it is
            // here a moment after the admission and never by entering again.
            let held = match WorkspaceId::parse(own) {
                Some(id) => workspaces.kept_within(id, KEPT_WITHIN).await,
                None => false,
            };
            entered.close();
            TakeInAttempt::Admitted(held)
        }
        JoinOutcome::HandedOver => {
            tracing::info!(
                workspace = %own,
                "the person's own workspace was handed to this device while it waited to join it"
            );
            refused(own, None);
            workspaces.hold(&entered).await;
            entered.close();
            TakeInAttempt::Admitted(true)
        }
        JoinOutcome::Rejected { reason, refusal } => {
            entered.close();
            TakeInAttempt::Failed {
                host,
                reason,
                refusal,
            }
        }
        JoinOutcome::TimedOut => {
            entered.close();
            TakeInAttempt::Failed {
                host,
                reason: format!(
                    "did not let this device in within {} s",
                    LET_IN_WITHIN.as_secs()
                ),
                refusal: Refusal::Away {
                    device: device.server_cert.device_label.clone(),
                },
            }
        }
    }
}

/// Take the person's own workspace `own` in from the first reachable host in `candidates`, where
/// this device holds no copy of it: the one that keeps their root writes their list there, and a
/// server that keeps the workspace without that root writes none of it itself. The copy is a
/// member copy, synced with the server as the copy of any workspace its login entered is.
///
/// Answers whether a host took this device in, whether the copy it brings is here, and which host
/// admitted it: a device a host admitted is not entered again for the copy, which comes over the
/// link the admission names.
///
/// Each host has [`LET_IN_WITHIN`] to let this one in, else the next candidate is tried. If every
/// candidate fails, the failure is logged with every attempted host and the refusal is recorded in
/// the person's words.
async fn taken_in(
    workspaces: &Arc<ServiceWorkspaces>,
    candidates: &[Device],
    own: &str,
) -> (bool, bool, Option<Device>) {
    let mut failures = Vec::new();
    let mut last_refusal = None;
    for (index, candidate) in candidates.iter().enumerate() {
        match try_take_in_from(workspaces, candidate, own).await {
            TakeInAttempt::Admitted(held) => {
                if index > 0 {
                    tracing::info!(
                        workspace = %own,
                        host = %short_host_id(candidate),
                        "the person's own workspace was taken in from a fallback host"
                    );
                }
                return (true, held, Some(candidate.clone()));
            }
            TakeInAttempt::Failed {
                host,
                reason,
                refusal,
            } => {
                if index.saturating_add(1) < candidates.len() {
                    tracing::warn!(
                        workspace = %own,
                        host = %host,
                        why = %reason,
                        "the person's own workspace was not taken in from this host; trying next host"
                    );
                }
                failures.push(format!("{host}: {reason}"));
                last_refusal = Some(refusal);
            }
        }
    }
    if !failures.is_empty() {
        tracing::warn!(
            workspace = %own,
            tried = failures.len(),
            hosts = %failures.join("; "),
            "the person's own workspace was not taken in from any host"
        );
    }
    if let Some(why) = last_refusal {
        refused(own, Some(why));
    }
    (false, false, None)
}

/// Answer once this device serves `workspace` itself, which it may already: it was handed here,
/// and keeps it as its own rather than as a member copy synced with another device. Told by the
/// workspaces this device holds, so a hand-over between two reads wakes it.
async fn served_here(workspaces: &Arc<ServiceWorkspaces>, workspace: WorkspaceId) {
    let mut holds = workspaces.holds_changed();
    loop {
        // Subscribed before the read: a hand-over between the two is not missed.
        if workspaces.keeps_now(workspace) && !workspaces.holds(workspace) {
            return;
        }
        if holds.changed().await.is_err() {
            return std::future::pending().await;
        }
    }
}

/// [`kept_here`] for a watch that keeps nothing alive: whether this device came to keep `own`
/// before its workspaces went.
async fn arrives(workspaces: &std::sync::Weak<ServiceWorkspaces>, own: &str) -> bool {
    let Some(mut holds) = workspaces.upgrade().map(|open| open.holds_changed()) else {
        return false;
    };
    loop {
        let Some(open) = workspaces.upgrade() else {
            return false;
        };
        // Subscribed before the read: a copy taken in between the two is not missed.
        if open.copies().state(own).await.is_some() {
            return true;
        }
        drop(open);
        if holds.changed().await.is_err() {
            return false;
        }
    }
}

/// Answer once this device keeps `own`, which it may already: what ends a wait on a device that
/// stopped serving the workspace it handed here. Told by the workspaces this device holds, so a
/// copy taken in between two reads wakes it rather than waiting out a period.
async fn kept_here(workspaces: &Arc<ServiceWorkspaces>, own: &str) {
    let mut holds = workspaces.holds_changed();
    loop {
        // Subscribed before the read: a copy taken in between the two is not missed.
        if workspaces.copies().state(own).await.is_some() {
            return;
        }
        if holds.changed().await.is_err() {
            return std::future::pending().await;
        }
    }
}

/// Build a [`Device`] login record targeting `server` for `cert` in the person's workspace `person`.
fn device_for_hint(person: &str, cert: &DeviceCert, server: WorkspaceDeviceHintV1) -> Device {
    let relay_url = server
        .endpoint_addr
        .relay_urls()
        .next()
        .map(ToString::to_string);
    // The site the server answers at is the one its signed address names; one reached over
    // iroh alone names none.
    let origin = server.origin.clone();
    Device {
        site: origin
            .as_ref()
            .map_or_else(|| SITE.to_owned(), |origin| format!("{origin}/")),
        host_origin: origin.unwrap_or_else(|| {
            format!(
                "{}{}",
                tilo_api::daemon::enter::IROH_ONLY,
                server.endpoint_addr.id
            )
        }),
        workspace: person.to_owned(),
        workspace_name: None,
        agent: agent_of(&cert.device_label).to_owned(),
        cert: cert.clone(),
        server_cert: server.device_certificate,
        server_address: Some(ServerAddress {
            relay_url,
            endpoint_addr: server.endpoint_addr,
            web: None,
        }),
    }
}

/// All candidate hosts that keep the person's workspace and are not this device, ordered with
/// hosts that run work first and deduplicated by device key.
pub(crate) async fn keeping_devices(own: &ServiceWorkspaces, cert: &DeviceCert) -> Vec<Device> {
    let person = tilo_server_protocol::servers::person_workspace_id(&cert.user_public_key);
    // This device's workspace service serves as the device's own key, which is a host of the
    // workspace too, and never this device's server. A server this device is handing the
    // workspace to is named before it keeps it, and named no more if the hand-over fails: it is
    // gone to once it says it keeps all of it.
    let copies = own.copies();
    let service = copies.device_cert().device_public_key;
    let Ok(raw_hosts) = copies.hosts(&person).await else {
        return Vec::new();
    };
    let hosts: Vec<_> = raw_hosts
        .into_iter()
        .filter(|hint| hint.host.device_public_key != service)
        .filter(|hint| !copies.handing_to(&person, &hint.host.device_public_key))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    servers_among(&hosts, &cert.device_public_key)
        .into_iter()
        .filter(|server| seen.insert(server.device_certificate.device_public_key))
        .map(|server| device_for_hint(&person, cert, server))
        .collect()
}

/// The device `cert` certifies as `own`'s copy of the person's workspace names its server: a
/// host that keeps the workspace's keys and is not this device.
async fn named_in(own: &ServiceWorkspaces, cert: &DeviceCert) -> Option<Device> {
    keeping_devices(own, cert).await.into_iter().next()
}

/// All candidate servers among the signed addresses `hosts` of the person's workspace, for the
/// device `this`: hosts that keep the workspace's keys and are not this device, ordered with
/// hosts that run work first and remaining key-holding hosts as fallbacks.
pub(crate) fn servers_among(
    hosts: &[tilo_workspace_join::TransportHint],
    this: &[u8; 32],
) -> Vec<WorkspaceDeviceHintV1> {
    let mut candidates: Vec<_> = hosts
        .iter()
        .filter_map(|hint| WorkspaceDeviceHintV1::from_transport_hint(hint).ok())
        .filter(|host| host.holds_keys && host.device_certificate.device_public_key != *this)
        .collect();
    candidates.sort_by_key(|host| std::cmp::Reverse(host.runs_work));
    candidates
}

/// The server among the signed addresses `hosts` of the person's workspace, for the device
/// `this`: a host that keeps the workspace's keys and is not this device, one that runs the
/// workspace's work first.
#[cfg(test)]
pub(crate) fn server_among(
    hosts: &[tilo_workspace_join::TransportHint],
    this: &[u8; 32],
) -> Option<WorkspaceDeviceHintV1> {
    servers_among(hosts, this).into_iter().next()
}

/// The agent that runs on a device labelled `label`: what a login labels it first, as
/// `"Reviewer on build-box"` names the agent Reviewer, else the whole label.
#[must_use]
pub(crate) fn agent_of(label: &str) -> &str {
    tilo_device_identity::login::agent_of(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device waiting to be let into a workspace stops waiting when that workspace is taken in
    /// here: the device that was to serve it let go of it, and the copy that arrived is this one's
    /// to serve.
    #[tokio::test]
    async fn a_workspace_kept_here_ends_the_wait_to_be_let_in() {
        use tilo_desktop_model::WorkspaceId;
        let own = WorkspaceId::new();
        let (workspaces, _directory) = ServiceWorkspaces::test_hosting(own).await;
        let name = own.to_string();
        let waiting = kept_here(&workspaces, &name);
        let founding = async {
            workspaces
                .found(own, "Servers")
                .await
                .expect("the workspace is founded here");
        };
        let ended = tilo_test_env::within(
            "the wait to be let in to end once the workspace is kept here",
            async {
                tokio::join!(waiting, founding);
            },
        );
        ended.await;
    }

    /// What a host answered goes to the log, never to the person: they read what happened and
    /// what to do, about the kind of device they hold.
    #[test]
    fn a_refusal_is_worded_for_the_device_never_as_answered() {
        use crate::in_process::DeviceKind;
        let answered = "member 3f2a9c removed at 1712";
        let denied = Refusal::joining(tilo_server_client::CertifyError::Denied(answered.into()));
        let phone = denied.worded(DeviceKind::Phone);
        assert_eq!(phone.title, "Your workspace didn’t let this phone in");
        assert!(
            !phone.words.contains(answered) && phone.words.contains("this phone"),
            "the words say what to do, not what the host answered: {}",
            phone.words
        );
        let computer = denied.worded(DeviceKind::Computer);
        assert_eq!(computer.title, "Your workspace didn’t let this computer in");

        let unreached = Refusal::entering(&anyhow::anyhow!("connection refused (os error 111)"));
        assert_eq!(unreached, Refusal::Unreached);
        let phone = unreached.worded(DeviceKind::Phone);
        assert_eq!(phone.title, "Can’t reach your workspace");
        assert!(!phone.words.contains("os error"), "{}", phone.words);

        // A host that could not be reached for the copy of a workspace is unreached, not a
        // workspace that refused the device.
        let away = Refusal::joining(tilo_server_client::CertifyError::Transport(
            tilo_server_client::LinkError::Unavailable(
                "The workspace could not be reached at the host that keeps it".to_owned(),
            ),
        ));
        assert_eq!(away, Refusal::Unreached);
        let not_let_in = Refusal::joining(tilo_server_client::CertifyError::Denied(
            "not in".to_owned(),
        ));
        assert_eq!(not_let_in, Refusal::NotLetIn);
    }

    /// A list write that failed leaves the list unwritten, and the next look writes it: the person's
    /// list is never counted as written while a workspace is missing from it.
    #[tokio::test]
    async fn a_list_write_that_failed_is_written_by_the_next_look() {
        use tilo_desktop_model::WorkspaceId;
        let workspace = WorkspaceId::new();
        let (workspaces, _directory) = ServiceWorkspaces::test_hosting(workspace).await;
        let cert = workspaces.device_cert().clone();
        let login = |name: &str| Device {
            site: SITE.to_owned(),
            host_origin: String::new(),
            workspace: workspace.to_string(),
            workspace_name: Some(name.to_owned()),
            agent: String::new(),
            cert: cert.clone(),
            server_cert: cert.clone(),
            server_address: None,
        };
        let listed = tokio::sync::Mutex::new(false);

        // A name the person's list refuses fails its write.
        list_unless_listed(
            &listed,
            Arc::clone(&workspaces),
            cert.clone(),
            login("Home\nand more"),
        )
        .await;
        assert!(
            !*listed.lock().await,
            "a write that failed leaves the list unwritten"
        );

        list_unless_listed(
            &listed,
            Arc::clone(&workspaces),
            cert.clone(),
            login("Home"),
        )
        .await;
        assert!(*listed.lock().await, "the next look writes it");
    }

    /// `servers_among` prefers hosts that run work, keeps remaining key-holding hosts as
    /// fallbacks, and excludes this device and hosts without keys; `server_among` picks the first.
    #[test]
    fn servers_among_orders_runs_work_first_retains_fallbacks_and_excludes_self() {
        use ed25519_dalek::SigningKey;
        use tilo_user_identity::{DeviceCapabilities, sign_device_cert};

        let root = SigningKey::from_bytes(&[7; 32]);
        let person = root.verifying_key().to_bytes();
        let workspace_id = tilo_workspace_join::WorkspaceId::parse(
            &tilo_server_protocol::servers::person_workspace_id(&person),
        )
        .expect("person workspace id parses");

        let make_hint = |seed: u8, label: &str, holds_keys: bool, runs_work: bool| {
            let key = SigningKey::from_bytes(&[seed; 32]);
            let pubkey = key.verifying_key().to_bytes();
            let mut cert = DeviceCert {
                user_public_key: person,
                device_public_key: pubkey,
                device_label: label.to_owned(),
                capabilities: DeviceCapabilities::member(),
                issued_at_ns: 1,
                expires_at_ns: None,
                signature: [0; 64],
                issuer: None,
            };
            sign_device_cert(&mut cert, &root).expect("root signs test cert");
            let hint = WorkspaceDeviceHintV1 {
                version: 1,
                holds_keys,
                runs_work,
                takes_members_work: false,
                label: label.to_owned(),
                cloud: false,
                origin: None,
                workspace_id,
                endpoint_addr: iroh::EndpointAddr::new(
                    iroh::EndpointId::from_bytes(&pubkey).expect("valid endpoint id"),
                ),
                user_public_key: person,
                device_certificate: cert,
                packet_relay_url: "iroh:direct".into(),
            }
            .transport_hint(&key)
            .expect("hint signs");
            (pubkey, hint)
        };

        let (this_key, self_hint) = make_hint(1, "self", true, true);
        let (_no_keys_key, no_keys_hint) = make_hint(2, "no-keys", false, false);
        let (laptop_key, laptop_hint) = make_hint(3, "laptop", true, false);
        let (primary_worker_key, primary_worker_hint) = make_hint(4, "server-a", true, true);
        let (backup_worker_key, backup_worker_hint) = make_hint(5, "server-b", true, true);

        let hosts = vec![
            self_hint,
            no_keys_hint,
            laptop_hint,
            primary_worker_hint,
            backup_worker_hint,
        ];
        let ordered = servers_among(&hosts, &this_key);
        let ordered_keys: Vec<[u8; 32]> = ordered
            .iter()
            .map(|h| h.device_certificate.device_public_key)
            .collect();
        assert_eq!(
            ordered_keys,
            vec![primary_worker_key, backup_worker_key, laptop_key],
            "runs_work hosts come first, key-holding fallbacks follow, self and non-key hosts are excluded"
        );
        assert_eq!(
            server_among(&hosts, &this_key).map(|h| h.device_certificate.device_public_key),
            Some(primary_worker_key),
            "server_among delegates to the first candidate of servers_among"
        );
    }
}
