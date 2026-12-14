//! Which device takes a turn of work: the one placement rule of where work
//! runs, decided here and nowhere else.
//!
//! A turn is work that has to run on one device of a workspace: an offloaded
//! action another device asked for, a saved automation's trigger firing, or an
//! action that runs once in the workspace (a package's migration of a
//! resource, a tilolang trigger's run).
//! Each device that may take it calls [`takes_turn`], and the turn goes, in
//! this order, to the device that started it if that device qualifies,
//! otherwise to an always-on server of the person, otherwise to any other
//! eligible device:
//!
//! - the starting device ([`Turn::starter`]) claims at once, and every device
//!   that asks for an action that runs once ([`Turn::Once`]) is its starter;
//! - an always-on server (its entry among the person's servers,
//!   [`crate::workspaces::servers`]) claims at once when the starter asked it
//!   to take the turn, which a device does only when it cannot run the work
//!   itself (`tilo.work#take` on the device action service, [`WORK_PROVIDER`]),
//!   and otherwise once [`Order::server_grace`] passed since the turn came up,
//!   time for the starter's claim to sync;
//! - any other eligible device claims once [`Order::other_grace`] passed.
//!
//! A claim is an ordinary change, a lease of the workspace named after the
//! turn. A device never claims over another device's live claim; a claim that
//! is not renewed for a minute ([`tilo_peer_state::CLOCK_SKEW_NS`]) is over,
//! and the next device in the order takes the turn over. The device that won
//! runs the turn and renews its claim while it does. Work that must never run
//! twice is kept done when it ran ([`keep_done`]), and no device takes a turn
//! kept done again.
//!
//! An agent's turn and an automation's firing are actions that run once too
//! ([`Turn::Once`] acting as an [`Actor`]): every device that reads what
//! started one calls [`takes_turn`] before it acts, and the one whose claim
//! wins acts.
//!
//! Whether a device may take a turn is decided in one place
//! ([`eligibility`]). For an offloaded action's work: the person's entry for
//! this device among their servers offers compute and is not retired, this
//! device's dispatch answers the action (a tilolang app or an engine alike), it
//! keeps every content input the action reads already, the workspace lets this
//! device open the record the work is about, and it lets the device that asked
//! run the action. For an action that runs once: the workspace lets this device
//! open the record it is about, and the device can act as whoever it acts as:
//! for an agent, its engine holds the agent's approved key or can make it; for a
//! person (an automation's saver), it acts for them. Who started the turn does
//! not decide where it runs: any member may start any agent's turn. An action
//! that acts as nobody named runs where the workspace lets this device open
//! the resource it acts on and run the action on it. No caller checks any of
//! this itself.
//!
//! A run that needs Linux (a workspace's shell command, its terminal, its
//! machine, its Browser) is asked the same way ([`Turn::Linux`], on
//! [`LINUX_RESOURCE`]). A device takes it when it runs Linux machines
//! ([`HostLinux`]) and has room for one more, unless the workspace's machine
//! is kept on another device already: a machine stays where its disk is.
//!
//! An app that keeps a long-lived connection to an outside service (a chat
//! bridge's gateway, a mail account's fetching) runs on exactly one device of
//! the workspace at a time ([`Turn::Connection`]). A device takes it when it
//! has what the app needs ([`HostConnections`]): the app installed, every
//! capability the app declares given to it, power, and the workspace letting
//! the device read the sealed records the app keeps. An always-on server
//! claims it at once; any other device once [`Order::server_grace`] passed
//! since it saw the turn free. The device that holds the lease runs the app's
//! process with no window and renews its claim while the connection runs; it
//! stops the process as soon as it cannot write its claim, another device
//! holds the lease, or it went longer without renewing than the claim stays
//! live (asleep, suspended), so it never runs the connection beside the device
//! that took over. That device takes the turn once the claim it no longer
//! renews is over. A call to the app's actions runs on the device that has
//! the lease ([`connection_call`]): every other device sends it there as its
//! caller signed it, and none starts the app for it.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[cfg(feature = "agents")]
use tilo_actions::remote::Pending;
use tilo_actions::remote::{ActionProvider, InvokeArgument, InvokeRequest, RemoteActionTarget};
use tilo_actions::{ActionAddress, InvocationId, Offload};

use crate::workspaces::Workspaces;
use crate::workspaces::servers;
use tilo_server_protocol::servers::person_workspace_id;

/// The provider a turn of work is asked under on the device action service.
pub const WORK_PROVIDER: &str = "tilo.work";
/// The resource a turn of work is asked on.
pub const WORK_RESOURCE: &str = "work";
/// The resource a run that needs Linux is asked on.
pub const LINUX_RESOURCE: &str = "linux";
/// The action that asks a device to take a turn.
pub const TAKE: &str = "take";

/// The ask that a device take `run`, an action of the Linux machine a
/// workspace's devices run its shells and Browser in, as the turn `run` names.
#[must_use]
pub fn linux_take_request(run: &InvokeRequest) -> InvokeRequest {
    let argument = match serde_json::json!(run) {
        serde_json::Value::Object(run) => InvokeArgument::Json(run),
        _ => InvokeArgument::None,
    };
    InvokeRequest {
        asks: false,
        invocation: run.invocation,
        target: RemoteActionTarget {
            provider: WORK_PROVIDER.to_owned(),
            address: ActionAddress::new(LINUX_RESOURCE, TAKE),
        },
        argument,
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// How long a turn's claim lasts past its last write, before the minute every
/// claim is given for clocks that differ: none, so a claim is live for exactly
/// that minute after its holder last renewed it.
const CLAIM_TTL_MS: u64 = 1;

/// How long after a turn came up each device that did not start it waits
/// before it claims: the starter's claim syncs in that time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order {
    /// An always-on server of the person, for a turn its starter did not ask
    /// it to take: a few seconds.
    pub server_grace: std::time::Duration,
    /// Any other eligible device.
    pub other_grace: std::time::Duration,
}

impl Order {
    /// The order every device of a workspace keeps.
    pub const WORKSPACE: Self = Self {
        server_grace: std::time::Duration::from_secs(5),
        other_grace: std::time::Duration::from_secs(30),
    };
}

/// An app's offloadable action, as a device is asked to take it: the action
/// itself, with what the device that takes it needs to dispatch it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    /// The app whose action it is, and whose content the inputs and outputs are.
    pub app: String,
    /// The resource the action was invoked on.
    pub resource: String,
    /// The action.
    pub action: String,
    /// What the action is invoked with, as the device that asked it was given.
    pub argument: InvokeArgument,
    /// What the action needs of the device that runs it.
    pub offload: Offload,
    /// The content it reads, by digest, each once.
    pub inputs: Vec<[u8; 32]>,
}

impl Job {
    /// The ask that a device take this job as the turn `invocation`: what the
    /// device that wants it done sends each device it reaches.
    #[must_use]
    pub fn take_request(&self, invocation: InvocationId) -> InvokeRequest {
        let argument = match serde_json::json!(self) {
            serde_json::Value::Object(job) => InvokeArgument::Json(job),
            _ => InvokeArgument::None,
        };
        InvokeRequest {
            asks: false,
            invocation,
            target: RemoteActionTarget {
                provider: WORK_PROVIDER.to_owned(),
                address: ActionAddress::new(WORK_RESOURCE, TAKE),
            },
            argument,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }
    }
}

/// One turn of work a device may take.
#[derive(Clone, Debug, PartialEq)]
pub enum Turn {
    /// An offloaded invocation of an app's action, asked by the device
    /// `requester`.
    Invocation {
        /// The invocation, which names the turn.
        id: InvocationId,
        /// The device that asked.
        requester: [u8; 32],
        /// What runs.
        job: Job,
    },
    /// A run on the workspace's Linux machine, asked by the device
    /// `requester`: the action of the machine it invokes there.
    Linux {
        /// The invocation, which names the turn.
        id: InvocationId,
        /// The device that asked.
        requester: [u8; 32],
        /// What runs.
        run: Box<InvokeRequest>,
    },
    /// An action that runs once in the workspace, whichever device runs it:
    /// the same action on the same inputs is the same turn on every device.
    Once {
        /// The action and the resource it acts on, `<app>/<resource>#<action>`.
        address: String,
        /// What it is invoked with.
        inputs: serde_json::Value,
        /// Who it acts as; `None` for an action the device runs under its own
        /// grants, which it may take where it opens the resource and may run
        /// the action.
        actor: Option<Actor>,
        /// The app and record it is about: only a device that opens it takes it.
        about: Option<(String, String)>,
        /// The device it started on, which takes it at once; `None` where
        /// every device that asks for it is its starter.
        starter: Option<[u8; 32]>,
        /// When it came up, ms since the epoch: the fire time, or when the
        /// change that started it was seen.
        came_up_ms: Option<i64>,
    },
    /// An app's long-lived connection to an outside service: its process,
    /// run with no window on exactly one device of the workspace for as long
    /// as that device renews its claim.
    Connection {
        /// The app whose process keeps the connection.
        app: String,
        /// The capabilities the app declares it needs (`network.http`,
        /// `secrets`): only a device that gives it every one takes the turn.
        needs: Vec<String>,
        /// When this device saw the turn free, ms since the epoch: a device
        /// that is not an always-on server claims [`Order::server_grace`]
        /// after it.
        came_up_ms: Option<i64>,
    },
}

/// The lease `app`'s connection turn in a workspace is claimed under ([`Turn::Connection`]).
#[must_use]
pub fn connection_lease(app: &str) -> String {
    tilo_action_policy::roles::connection_id(app)
}

/// What a person reads where an app's connection has no holder ([`Ineligible::NobodyHolds`]).
pub const NOBODY_HOLDS: &str = "nobody holds this connection";

/// The person who holds `app`'s connection in `workspace`, by person id: the holder of its live
/// delegation ([`tilo_action_policy::Change::SetDelegation`]), which they recorded themselves as
/// they connected it. Its program acts as them, wherever it runs. `None` while nobody holds it.
pub async fn connection_delegate(
    workspaces: &Workspaces,
    workspace: &str,
    app: &str,
) -> Option<String> {
    let connection = tilo_action_policy::roles::connection_id(app);
    workspaces.policy_of(workspace).await.and_then(|policy| {
        policy
            .delegations()
            .find(|delegation| delegation.app == app && delegation.connection == connection)
            .map(|delegation| delegation.holder.clone())
    })
}

/// The device that holds `app`'s connection in `workspace` now, as this device reads the
/// workspace: where the app's long-lived connection runs, and where a call to the app goes.
/// `None` while no device holds it.
///
/// # Errors
/// The workspace is not kept here.
pub async fn connection_holder(
    workspaces: &Workspaces,
    workspace: &str,
    app: &str,
) -> Result<Option<[u8; 32]>, crate::workspaces::CollaborationError> {
    workspaces
        .lease_holder(workspace, &connection_lease(app))
        .await
}

/// Record that the person of this device holds `app`'s connection in `workspace`, or let it go
/// (`live: false`): the delegation its program acts as them by, a change this device signs as
/// theirs ([`tilo_action_policy::Change::SetDelegation`]). What a person's own connect of the app
/// asks, never the app: the workspace takes a delegation from its holder alone, and one person
/// holds a connection at a time.
///
/// # Errors
/// The workspace is not kept here, or it refused the change (another person holds the
/// connection, or this device's person is no member).
pub async fn hold_connection(
    workspaces: &Workspaces,
    workspace: &str,
    app: &str,
    live: bool,
) -> Result<(), crate::workspaces::CollaborationError> {
    let device = workspaces.device_cert();
    let mut arguments = serde_json::Map::new();
    arguments.insert(
        "person".to_owned(),
        hex::encode(device.user_public_key).into(),
    );
    arguments.insert("app".to_owned(), app.into());
    arguments.insert("live".to_owned(), live.into());
    let command = tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::of_action(
        tilo_peer_state::signed_actions::DELEGATE,
        &arguments,
    )
    .map_err(crate::workspaces::CollaborationError::new)?
    .ok_or_else(|| {
        crate::workspaces::CollaborationError::new(
            "this device signs no change that holds a connection".to_owned(),
        )
    })?;
    workspaces
        .govern(
            workspace,
            crate::workspaces::SignedAsk::here(device, rand::random()),
            &command,
        )
        .await?
        .done()
        .map(drop)
}

/// Record that the person of this device holds each of `apps`' connections in `workspace` that
/// nobody holds yet ([`hold_connection`]), answering the apps it recorded: what the person's own
/// connect of an account, or their first start here, leaves held. A connection someone else
/// holds stays theirs.
///
/// # Errors
/// The workspace refused one of the changes; the ones recorded before it stay.
pub async fn hold_unheld_connections(
    workspaces: &Workspaces,
    workspace: &str,
    apps: impl IntoIterator<Item = String>,
) -> Result<Vec<String>, crate::workspaces::CollaborationError> {
    let mut held = Vec::new();
    for app in apps {
        if connection_delegate(workspaces, workspace, &app)
            .await
            .is_none()
        {
            hold_connection(workspaces, workspace, &app, true).await?;
            held.push(app);
        }
    }
    Ok(held)
}

/// The lease ids of every turn that runs `address` once all start with this.
#[must_use]
pub fn once_leases(address: &str) -> String {
    format!("once/{address}/")
}

/// Who a turn that runs once acts as: a device takes it only where it can act as them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Actor {
    /// A person, by their person id: a saved automation runs as the person who saved it.
    Person(String),
    /// An agent, by its id: its turn acts with its own key.
    Agent(String),
}

impl Turn {
    /// The lease the turn is claimed under, and its done row is kept under.
    #[must_use]
    pub fn lease(&self) -> String {
        match self {
            Self::Invocation { id, .. } => format!("invocation/{}", id.0),
            Self::Linux { id, .. } => format!("linux/{}", id.0),
            Self::Connection { app, .. } => connection_lease(app),
            Self::Once {
                address, inputs, ..
            } => {
                let inputs = serde_json::to_vec(&canonical(inputs)).unwrap_or_default();
                format!("{}{}", once_leases(address), blake3::hash(&inputs).to_hex())
            }
        }
    }

    /// The turn that runs `address` once over `inputs`: its name is the address and a hash of
    /// the inputs' canonical form, the same on every device that saw what started it.
    #[must_use]
    pub fn once(address: impl Into<String>, inputs: serde_json::Value) -> Self {
        Self::Once {
            address: address.into(),
            inputs,
            actor: None,
            about: None,
            starter: None,
            came_up_ms: None,
        }
    }

    /// The turn that keeps `app`'s connection, which needs every capability in `needs`.
    #[must_use]
    pub fn connection(app: impl Into<String>, needs: Vec<String>) -> Self {
        Self::Connection {
            app: app.into(),
            needs,
            came_up_ms: None,
        }
    }

    /// This connection turn, seen free by this device at `at_ms`.
    #[must_use]
    pub fn free_since(mut self, at_ms: i64) -> Self {
        if let Self::Connection { came_up_ms, .. } = &mut self {
            *came_up_ms = Some(at_ms);
        }
        self
    }

    /// This turn, acting as `who`: only a device that can act as them takes it.
    #[must_use]
    pub fn acting_as(mut self, who: Actor) -> Self {
        if let Self::Once { actor, .. } = &mut self {
            *actor = Some(who);
        }
        self
    }

    /// This turn, about the record `record` of `app`: only a device that opens it takes it.
    #[must_use]
    pub fn about(mut self, app: impl Into<String>, record: impl Into<String>) -> Self {
        if let Self::Once { about, .. } = &mut self {
            *about = Some((app.into(), record.into()));
        }
        self
    }

    /// This turn, started on `device` at `at_ms`: that device takes it at once, and the others
    /// in their order after it.
    #[must_use]
    pub fn started(mut self, device: [u8; 32], at_ms: i64) -> Self {
        if let Self::Once {
            starter,
            came_up_ms,
            ..
        } = &mut self
        {
            *starter = Some(device);
            *came_up_ms = Some(at_ms);
        }
        self
    }

    /// The device the turn started on; `None` for an action that runs once
    /// that every device that may take it starts.
    #[must_use]
    pub const fn starter(&self) -> Option<[u8; 32]> {
        match self {
            Self::Invocation { requester, .. } | Self::Linux { requester, .. } => Some(*requester),
            Self::Once { starter, .. } => *starter,
            Self::Connection { .. } => None,
        }
    }

    /// Whether the starter asked this device to take the turn, which it does
    /// only when it cannot run the work itself.
    const fn asked(&self) -> bool {
        matches!(self, Self::Invocation { .. } | Self::Linux { .. })
    }

    /// When the turn came up, ms since the epoch; `None` for one asked of
    /// this device now.
    const fn came_up_ms(&self) -> Option<i64> {
        match self {
            Self::Invocation { .. } | Self::Linux { .. } => None,
            Self::Once { came_up_ms, .. } | Self::Connection { came_up_ms, .. } => *came_up_ms,
        }
    }
}

/// Why a device may not take a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ineligible {
    /// The person's entry for this device among their servers offers no
    /// compute, or it was retired, or there is no entry.
    OffersNoCompute,
    /// This device's dispatch answers neither the app nor an engine that
    /// performs the action.
    CannotRun,
    /// It does not keep every input of the job.
    InputsElsewhere,
    /// The workspace does not let this device open the record the work is
    /// about.
    CannotOpen,
    /// The workspace does not let the device that asked run the action.
    NotPermitted,
    /// This device runs no Linux machines.
    RunsNoLinux,
    /// It runs as many Linux machines as it has room for.
    NoRoomForLinux,
    /// The workspace's Linux machine is kept on another device.
    MachineElsewhere,
    /// This device runs no agent engine.
    RunsNoAgents,
    /// This device does not act for whoever the turn acts as, and why: its engine told it so,
    /// or its person's work runs on another of their devices.
    CannotActAs(String),
    /// This device runs no app's connection.
    RunsNoConnections,
    /// The app whose connection it is is not installed on this device.
    NotInstalled,
    /// This device does not give the app a capability it needs.
    LacksCapability,
    /// This device runs on its battery.
    OnBattery,
    /// The workspace does not let this device read the sealed records the app keeps.
    CannotReadSealed,
    /// The person runs none of their work here: they excluded this device in the workspace
    /// ([`tilo_action_policy::Change::SetDeviceWork`]).
    Excluded,
    /// No person holds the app's connection: none recorded it as theirs
    /// ([`tilo_action_policy::Change::SetDelegation`]), so its program starts nowhere.
    NobodyHolds,
    /// The person who holds the app's connection is not this device's: only a device of
    /// theirs starts its program, since it acts as them.
    NotHolders,
}

impl fmt::Display for Ineligible {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CannotActAs(why) => {
                write!(
                    f,
                    "this device does not act for whoever the turn acts as: {why}"
                )
            }
            Self::OffersNoCompute => f.write_str("this device offers no compute"),
            Self::CannotRun => f.write_str("this device cannot run the action"),
            Self::InputsElsewhere => f.write_str("this device does not keep every input"),
            Self::CannotOpen => f.write_str("this device cannot open the record the work is about"),
            Self::NotPermitted => {
                f.write_str("the workspace does not let the device that asked run this")
            }
            Self::RunsNoLinux => f.write_str("this device runs no Linux machines"),
            Self::NoRoomForLinux => {
                f.write_str("this device has no room for another Linux machine")
            }
            Self::MachineElsewhere => {
                f.write_str("the workspace's Linux machine is kept on another device")
            }
            Self::RunsNoAgents => f.write_str("this device runs no agents"),
            Self::RunsNoConnections => f.write_str("this device runs no app's connection"),
            Self::NotInstalled => f.write_str("the app is not installed on this device"),
            Self::LacksCapability => {
                f.write_str("this device does not give the app a capability it needs")
            }
            Self::OnBattery => f.write_str("this device runs on its battery"),
            Self::CannotReadSealed => {
                f.write_str("this device cannot read the app's sealed records")
            }
            Self::Excluded => f.write_str("no device you allow runs this work"),
            Self::NobodyHolds => f.write_str(NOBODY_HOLDS),
            Self::NotHolders => {
                f.write_str("this device is not one of the person's who holds this connection")
            }
        }
    }
}

/// Why a device does not take a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotTaken {
    /// Another device claimed it first.
    TakenBy([u8; 32]),
    /// This device may not take it.
    Ineligible(Ineligible),
    /// The claim could not be written.
    Unwritten(String),
    /// A device earlier in the order may still claim it: this device asks
    /// again from `at_ms`, ms since the epoch.
    Waiting {
        /// When this device's turn in the order comes.
        at_ms: i64,
    },
    /// A device did the turn already, and kept that it did and what it answered.
    Done(serde_json::Value),
}

impl fmt::Display for NotTaken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TakenBy(device) => {
                let mut short = hex::encode(device);
                short.truncate(8);
                write!(f, "the turn is taken by {short}")
            }
            Self::Ineligible(why) => write!(f, "{why}"),
            Self::Unwritten(why) => write!(f, "the claim was not written: {why}"),
            Self::Waiting { .. } => f.write_str("waiting for the device that started it"),
            Self::Done(_) => f.write_str("the turn was done already"),
        }
    }
}

/// This device's claim on a turn: renewed while the turn runs, released when
/// it is done.
pub struct Claim {
    workspaces: Workspaces,
    workspace: String,
    lease: String,
    device: [u8; 32],
    /// The person who holds the turn, by their id: for a connection, the holder of its live
    /// delegation ([`connection_delegate`]), what its program acts for; else the person of the
    /// device whose claim took it.
    holder: String,
    /// Whether a renewal that was not written loses the turn: a connection
    /// must not run on where no device reads that it still does.
    written_only: bool,
}

impl Claim {
    /// The person who holds the turn ([`Self::holder`]): for a connection, the holder of its
    /// live delegation. A connection's program runs on their behalf, decided by what they may
    /// and the app's grants together.
    #[must_use]
    pub fn holder(&self) -> &str {
        &self.holder
    }

    /// Push the claim out again. `false` once another device claimed the turn,
    /// as it does after two devices claimed it at once and their claims met:
    /// the device that renews then stops the work. For a connection turn,
    /// `false` too when the renewal could not be written: the other devices
    /// read the claim going silent, and one of them takes the turn over.
    pub async fn renew(&self) -> bool {
        if self
            .workspaces
            .lease_holder(&self.workspace, &self.lease)
            .await
            .ok()
            .flatten()
            .is_some_and(|holder| holder != self.device)
        {
            return false;
        }
        if let Err(error) = self
            .workspaces
            .write_lease(&self.workspace, &self.lease, CLAIM_TTL_MS)
            .await
        {
            tracing::warn!(lease = %self.lease, %error, "a turn's claim was not renewed");
            if self.written_only {
                return false;
            }
        }
        self.workspaces
            .lease_holder(&self.workspace, &self.lease)
            .await
            .ok()
            .flatten()
            == Some(self.device)
    }

    /// Let go of the turn, which is done.
    pub async fn release(self) {
        if let Err(error) = self
            .workspaces
            .write_lease(&self.workspace, &self.lease, 0)
            .await
        {
            tracing::warn!(lease = %self.lease, %error, "a finished turn's claim was not released");
        }
    }
}

/// Whether this device takes `turn` of `workspace` now, in the order every
/// device keeps ([`Order::WORKSPACE`]): its claim when it does, or whose turn
/// it is and why not.
///
/// # Errors
///
/// [`NotTaken`]: another device claimed the turn, it is done, it is not this
/// device's turn in the order yet, this device may not take it, or its claim
/// could not be written.
pub async fn takes_turn(
    workspaces: &Workspaces,
    workspace: &str,
    turn: &Turn,
) -> Result<Claim, NotTaken> {
    takes_turn_in(workspaces, workspace, turn, Order::WORKSPACE).await
}

/// [`takes_turn`], with the waits of `order`.
///
/// # Errors
///
/// As [`takes_turn`].
pub async fn takes_turn_in(
    workspaces: &Workspaces,
    workspace: &str,
    turn: &Turn,
    order: Order,
) -> Result<Claim, NotTaken> {
    takes_turn_inner(workspaces, workspace, turn, order, false).await
}

/// Like [`takes_turn`], except an explicit user retry bypasses a prior `Done` record so a failed
/// or finished turn can be run again. Still enforces eligibility and live leases so two devices
/// never run the turn concurrently.
///
/// # Errors
///
/// As [`takes_turn`], except [`NotTaken::Done`] is bypassed.
pub async fn takes_turn_retrying(
    workspaces: &Workspaces,
    workspace: &str,
    turn: &Turn,
) -> Result<Claim, NotTaken> {
    takes_turn_inner(workspaces, workspace, turn, Order::WORKSPACE, true).await
}

async fn takes_turn_inner(
    workspaces: &Workspaces,
    workspace: &str,
    turn: &Turn,
    order: Order,
    bypass_done: bool,
) -> Result<Claim, NotTaken> {
    let lease = turn.lease();
    tracing::debug!(%workspace, %lease, bypass_done, "a turn's claim is read");
    if !bypass_done && let Some(answer) = turn_done(workspaces, workspace, turn).await {
        return Err(NotTaken::Done(answer));
    }
    tracing::debug!(%workspace, %lease, "a turn's done state is read");
    eligibility(workspaces, workspace, turn).await.map_err(|why| {
        tracing::debug!(%workspace, %lease, %why, "a turn's eligibility is decided: this device does not take it");
        NotTaken::Ineligible(why)
    })?;
    let device = workspaces.lease_device(workspace).await;
    tracing::debug!(%workspace, %lease, "a turn's eligibility is decided");
    let holder = workspaces
        .lease_holder(workspace, &lease)
        .await
        .ok()
        .flatten();
    tracing::debug!(%workspace, %lease, held = holder.is_some(), "a turn's lease is read");
    if let Some(holder) = holder.filter(|holder| *holder != device) {
        return Err(NotTaken::TakenBy(holder));
    }
    if holder.is_none()
        && let Some(at_ms) = turn_comes(workspaces, turn, device, order).await
        && tilo_clock::unix_now_ms_i64() < at_ms
    {
        return Err(NotTaken::Waiting { at_ms });
    }
    tracing::debug!(%workspace, %lease, "a turn's lease is written");
    let written = workspaces
        .write_lease(workspace, &lease, CLAIM_TTL_MS)
        .await;
    tracing::debug!(%workspace, %lease, written = written.is_ok(), "a turn's lease answered");
    match workspaces
        .lease_holder(workspace, &lease)
        .await
        .ok()
        .flatten()
    {
        Some(holder) if holder == device => {
            // A connection's program acts for the person its live delegation names, read again
            // here: never whoever's device claimed the turn.
            let person = match turn {
                Turn::Connection { app, .. } => connection_delegate(workspaces, workspace, app)
                    .await
                    .ok_or(NotTaken::Ineligible(Ineligible::NobodyHolds))?,
                _ => hex::encode(workspaces.device_cert().user_public_key),
            };
            // The device holding an app's connection starts its program, which reaches and
            // watches the app's own record from its first moment. A workspace that runs no
            // version of the app has no kind its store declares and no grant for its records,
            // so the version this device holds is installed first, as an open installs it
            // ([`Workspaces::runs_or_installs`]). Then the record has its root before the
            // program starts, made here as an install makes it, through the package this
            // device installed when the build carries none of the app. One device holds the
            // lease, so no two do this before they sync.
            if let Turn::Connection { app, .. } = turn {
                // The install's future is kept on the heap: it carries a whole governance
                // call, and every claim made here stands beside it.
                #[cfg(feature = "apps")]
                let _ = Box::pin(workspaces.runs_or_installs(
                    workspace,
                    app,
                    workspaces.app_releases(),
                ))
                .await;
                let package = workspaces
                    .host_connections()
                    .and_then(|host| host.package(workspace, app));
                workspaces
                    .root_installed(workspace, app, package.as_ref())
                    .await;
            }
            Ok(Claim {
                workspaces: workspaces.clone(),
                workspace: workspace.to_owned(),
                lease,
                device,
                holder: person,
                written_only: matches!(turn, Turn::Connection { .. }),
            })
        }
        Some(holder) => Err(NotTaken::TakenBy(holder)),
        None => Err(NotTaken::Unwritten(
            written.err().unwrap_or_else(|| "it was not kept".into()),
        )),
    }
}

/// When this device's place in the order lets it claim `turn`, ms since the
/// epoch; `None` for at once.
async fn turn_comes(
    workspaces: &Workspaces,
    turn: &Turn,
    device: [u8; 32],
    order: Order,
) -> Option<i64> {
    if let Turn::Connection { came_up_ms, .. } = turn {
        if always_on(workspaces).await {
            return None;
        }
        let wait = i64::try_from(order.server_grace.as_millis()).unwrap_or(i64::MAX);
        let came_up = came_up_ms.unwrap_or_else(tilo_clock::unix_now_ms_i64);
        return Some(came_up.saturating_add(wait));
    }
    if turn.starter().is_none_or(|starter| starter == device) {
        return None;
    }
    let came_up = turn.came_up_ms()?;
    let wait = if always_on(workspaces).await {
        if turn.asked() {
            return None;
        }
        order.server_grace
    } else {
        order.other_grace
    };
    Some(came_up.saturating_add(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX)))
}

/// Where a call to an app's actions runs ([`connection_call`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionCall {
    /// Here: this device has the lease of the app's connection, or the app keeps none this
    /// device knows of.
    Here,
    /// On the device that has the lease of the app's connection, which runs its process.
    On([u8; 32]),
    /// Nowhere yet: no device has the lease, and why. Nothing starts here for the call, so the
    /// connection never runs twice.
    Unplaced(String),
}

/// Where a call to `app`'s actions in `workspace` runs, when `app` keeps a long-lived connection
/// ([`Turn::Connection`]): on the one device that has the connection's lease, since only that
/// device runs the app's process. A call is never what claims the lease: where no device has it,
/// the answer says why this device does not take it, or that it takes it shortly.
pub async fn connection_call(
    workspaces: &Workspaces,
    workspace: &str,
    app: &str,
) -> ConnectionCall {
    let leased = connection_holder(workspaces, workspace, app)
        .await
        .ok()
        .flatten();
    if let Some(leased) = leased {
        return if leased == workspaces.lease_device(workspace).await {
            ConnectionCall::Here
        } else {
            ConnectionCall::On(leased)
        };
    }
    let Some(needs) = workspaces.host_connections().and_then(|host| {
        host.connections()
            .into_iter()
            .find_map(|(kept, needs)| (kept == app).then_some(needs))
    }) else {
        return ConnectionCall::Here;
    };
    ConnectionCall::Unplaced(
        match eligibility(workspaces, workspace, &Turn::connection(app, needs)).await {
            Err(why) => format!("no device runs this app's connection, and {why}"),
            Ok(()) => {
                "no device runs this app's connection yet: this device takes it shortly".to_owned()
            }
        },
    )
}

/// Whether this device is one of its person's always-on servers: it has an
/// entry among their servers that was not retired.
async fn always_on(workspaces: &Workspaces) -> bool {
    let person = workspaces.device_cert().user_public_key;
    server_entry(workspaces, &person)
        .await
        .is_some_and(|entry| !entry.retired)
}

/// What the device of `workspace` that did `turn` answered, once one kept that it did.
pub async fn turn_done(
    workspaces: &Workspaces,
    workspace: &str,
    turn: &Turn,
) -> Option<serde_json::Value> {
    workspaces
        .lease_done(workspace, &turn.lease())
        .await
        .ok()
        .flatten()
}

/// Keep that this device did `turn` of `workspace`, and what it answered:
/// every device then reads the turn as done ([`NotTaken::Done`]).
///
/// # Errors
///
/// The workspace is not kept here, or the row could not be written.
pub async fn keep_done(
    workspaces: &Workspaces,
    workspace: &str,
    turn: &Turn,
    answer: serde_json::Value,
) -> Result<(), String> {
    workspaces
        .write_done(workspace, &turn.lease(), answer)
        .await
}

/// Whether this device offers compute to its person's workspaces: the person's
/// entry for it among their servers says so and it was not retired.
pub async fn offers_compute(workspaces: &Workspaces) -> bool {
    let person = workspaces.device_cert().user_public_key;
    server_entry(workspaces, &person)
        .await
        .is_some_and(|entry| entry.compute && !entry.retired)
}

/// Whether this device takes the shortcuts of `workspace`'s members other than its own person, as
/// its person chose: they offer its compute among their servers, and its work setting takes the
/// work of that workspace's members. Arming and taking a firing both ask it, beside the
/// workspace's own say ([`tilo_peer_state::StatePeer::runs_shortcuts_of`]).
pub async fn takes_members_shortcuts(workspaces: &Workspaces, workspace: &str) -> bool {
    // Read on its own allocation: every turn's eligibility awaits this, and the read of the
    // person's servers would otherwise grow each of those futures by its whole size.
    workspaces.takes_members_work_in(workspace) && Box::pin(offers_compute(workspaces)).await
}

/// Whether `person` runs none of their own work on this device, as they said in `workspace`
/// ([`tilo_action_policy::Change::SetDeviceWork`]): their shortcuts, their agents' turns and the
/// actions their other devices offload then wait for another device they allow. Every host of
/// the workspace reads the same say, whoever's device it is.
pub async fn excluded_from_work(workspaces: &Workspaces, workspace: &str, person: &str) -> bool {
    let device = workspaces.device_cert().device_public_key;
    workspaces
        .policy_of(workspace)
        .await
        .is_some_and(|policy| policy.excludes_work(person, &device))
}

/// This device's entry among the servers of the person whose root is `person`.
async fn server_entry(workspaces: &Workspaces, person: &[u8; 32]) -> Option<servers::Server> {
    let device = workspaces.device_cert().device_public_key;
    let servers = servers::read_on(workspaces, &person_workspace_id(person)).await;
    servers
        .ok()?
        .servers
        .get(&servers::device_id(&device))
        .cloned()
}

/// Whether this device may take `turn` in `workspace` now, or why not: what a device that
/// holds a turn for long asks again while it keeps it.
///
/// # Errors
/// Why this device may not take it.
pub async fn eligible(
    workspaces: &Workspaces,
    workspace: &str,
    turn: &Turn,
) -> Result<(), Ineligible> {
    eligibility(workspaces, workspace, turn).await
}

/// Whether this device may take `turn` in `workspace`, or why not.
async fn eligibility(
    workspaces: &Workspaces,
    workspace: &str,
    turn: &Turn,
) -> Result<(), Ineligible> {
    let device = workspaces.device_cert().device_public_key;
    match turn {
        Turn::Invocation { requester, job, .. } => {
            if !offers_compute(workspaces).await {
                return Err(Ineligible::OffersNoCompute);
            }
            // The device that asked is its person's: their say over where their work runs holds.
            let asked_for = workspaces
                .device_in(workspace, requester)
                .map(|cert| hex::encode(cert.user_public_key));
            if let Some(person) = asked_for
                && excluded_from_work(workspaces, workspace, &person).await
            {
                return Err(Ineligible::Excluded);
            }
            if !workspaces.serves_turn(workspace, job) {
                return Err(Ineligible::CannotRun);
            }
            if !workspaces.holds_turn(workspace, job) {
                return Err(Ineligible::InputsElsewhere);
            }
            if !workspaces
                .opens_record(device, workspace, &job.app, &job.resource)
                .await
            {
                return Err(Ineligible::CannotOpen);
            }
            if !workspaces.permits_job(*requester, workspace, job).await {
                return Err(Ineligible::NotPermitted);
            }
            Ok(())
        }
        Turn::Linux { .. } => {
            let linux = workspaces.host_linux().ok_or(Ineligible::RunsNoLinux)?;
            let device = workspaces.lease_device(workspace).await;
            let machine_on = workspaces
                .lease_holder(workspace, &linux.machine_lease())
                .await
                .ok()
                .flatten();
            match machine_on {
                Some(machine_on) if machine_on == device => Ok(()),
                Some(_) => Err(Ineligible::MachineElsewhere),
                None if linux.has_room() => Ok(()),
                None => Err(Ineligible::NoRoomForLinux),
            }
        }
        Turn::Connection { app, needs, .. } => {
            // Its program acts as the person who holds it, so it runs on a device of theirs
            // alone, and nowhere while nobody holds it.
            let holder = connection_delegate(workspaces, workspace, app)
                .await
                .ok_or(Ineligible::NobodyHolds)?;
            if holder != hex::encode(workspaces.device_cert().user_public_key) {
                return Err(Ineligible::NotHolders);
            }
            let host = workspaces
                .host_connections()
                .ok_or(Ineligible::RunsNoConnections)?;
            if !host.installed(app) {
                return Err(Ineligible::NotInstalled);
            }
            if !needs
                .iter()
                .all(|capability| host.gives(workspace, app, capability))
            {
                return Err(Ineligible::LacksCapability);
            }
            if !host.on_power() {
                return Err(Ineligible::OnBattery);
            }
            if !workspaces
                .reads_app_document(device, workspace, app, "")
                .await
            {
                return Err(Ineligible::CannotReadSealed);
            }
            Ok(())
        }
        Turn::Once {
            address,
            actor,
            about,
            ..
        } => {
            once_eligible(
                workspaces,
                workspace,
                device,
                address,
                actor.as_ref(),
                about.as_ref(),
            )
            .await
        }
    }
}

/// Whether this device may take a turn that runs once, or why not: whether it opens the record
/// the turn is about, and whether it may act as whoever the turn acts as.
async fn once_eligible(
    workspaces: &Workspaces,
    workspace: &str,
    device: [u8; 32],
    address: &str,
    actor: Option<&Actor>,
    about: Option<&(String, String)>,
) -> Result<(), Ineligible> {
    if let Some((app, record)) = about {
        tracing::debug!(%workspace, app, record, "a turn's record is asked to open");
        if !workspaces
            .opens_record(device, workspace, app, record)
            .await
        {
            return Err(Ineligible::CannotOpen);
        }
        tracing::debug!(%workspace, app, record, "a turn's record opens");
    }
    match actor {
        Some(Actor::Person(person)) => once_as_person(workspaces, workspace, person).await,
        Some(Actor::Agent(agent)) => once_as_agent(workspaces, workspace, agent).await,
        None => once_unattributed_eligible(workspaces, workspace, device, address).await,
    }
}

/// Whether this device may run the workspace's work as `person`: never one they excluded from
/// their work in the workspace, whoever's device it is; else their own device runs it, and a
/// device the workspace names as running its work runs a member's shortcuts for them as their
/// saved proof says, so their automations go on while none of their own devices is up
/// ([`tilo_peer_state::StatePeer::runs_shortcuts_of`]). Nobody's work runs as someone the
/// workspace does not name among its members.
async fn once_as_person(
    workspaces: &Workspaces,
    workspace: &str,
    person: &str,
) -> Result<(), Ineligible> {
    if excluded_from_work(workspaces, workspace, person).await {
        return Err(Ineligible::Excluded);
    }
    let device = workspaces.device_cert().device_public_key;
    let state = workspaces.state(workspace).await;
    // This device's person is the one the workspace knows it as, as every device admitting what
    // it writes reads it ([`tilo_peer_state::StatePeer::person_of_device`]).
    let serving = state
        .as_ref()
        .and_then(|state| state.person_of_device(&device))
        .map(hex::encode);
    let Some((state, serving)) = state.zip(serving) else {
        return Err(cannot_act_as());
    };
    let member = tilo_failure::ignored!(
        "a person named by no root is no member: their work runs nowhere",
        <[u8; 32] as hex::FromHex>::from_hex(person)
    )
    .is_ok_and(|root| state.is_member(&root));
    if !member {
        return Err(cannot_act_as());
    }
    // Another member's work runs here only while its person lets this device take it, whatever
    // its address in the workspace still says.
    let chosen = person.eq_ignore_ascii_case(&serving)
        || takes_members_shortcuts(workspaces, workspace).await;
    if chosen && state.runs_shortcuts_of(&device, &serving, person) {
        Ok(())
    } else {
        Err(cannot_act_as())
    }
}

/// Why this device does not run a person's work as them.
fn cannot_act_as() -> Ineligible {
    Ineligible::CannotActAs(
        "their work runs on one of their own devices, or on one the workspace names as running \
         its work"
            .to_owned(),
    )
}

/// Whether this device may take an agent's turn: it acts only for its own person's agents, so
/// that person's say in the workspace decides whether their work runs here.
async fn once_as_agent(
    workspaces: &Workspaces,
    workspace: &str,
    agent: &str,
) -> Result<(), Ineligible> {
    let person = hex::encode(workspaces.device_cert().user_public_key);
    if excluded_from_work(workspaces, workspace, &person).await {
        return Err(Ineligible::Excluded);
    }
    let engine = workspaces.agent_keys().ok_or(Ineligible::RunsNoAgents)?;
    engine
        .acts_as(workspace, agent)
        .await
        .map_err(Ineligible::CannotActAs)
}

/// Whether this device may run a `turn` in `workspace` once for the address `address`, which no
/// person's or agent's identity stands behind, or why not.
async fn once_unattributed_eligible(
    workspaces: &Workspaces,
    workspace: &str,
    device: [u8; 32],
    address: &str,
) -> Result<(), Ineligible> {
    let (app, resource, action) = once_parts(address).ok_or(Ineligible::CannotOpen)?;
    if !workspaces
        .opens_record(device, workspace, app, resource)
        .await
    {
        return Err(Ineligible::CannotOpen);
    }
    if !workspaces
        .permits_action(device, workspace, (app, resource, action))
        .await
    {
        return Err(Ineligible::NotPermitted);
    }
    Ok(())
}

/// The Linux machines a device runs its workspaces' shells, terminals and
/// Browser in.
pub trait HostLinux: Send + Sync {
    /// The lease of a workspace the device keeping its machine claims: a
    /// machine stays where its disk is.
    fn machine_lease(&self) -> String;

    /// Whether this device has room to start one more machine.
    fn has_room(&self) -> bool;

    /// What answers the machine's actions here: a run, a terminal, a branch
    /// or delete of the machine, a Browser.
    fn runs(&self) -> Arc<dyn ActionProvider + Send + Sync>;
}

/// Why a device could not start an app's connection, and when it may try again: a start that
/// fails is retried after `again`, which the device doubles while the same failure repeats and
/// caps, so a failing app is not started in a loop. An app that stopped failing is still asked
/// after the cap: a reinstall or a runtime it needs installed is found that way, and nothing is
/// started before then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartRefusal {
    /// Why it did not come up, as the app or its launcher said it: its first error lines.
    pub reason: String,
    /// How long before this device may try again.
    pub again: Duration,
}

/// The apps whose long-lived connection this device runs ([`Turn::Connection`]):
/// what [`takes_turn`] asks before it lets the device take one, and what the
/// device that holds the lease starts and stops the app's process with.
pub trait HostConnections: Send + Sync {
    /// The apps installed here that keep a connection, each with the
    /// capabilities it declares it needs.
    fn connections(&self) -> Vec<(String, Vec<String>)>;

    /// Whether `app` is installed on this device.
    fn installed(&self, app: &str) -> bool;

    /// Whether this device gives `app` the capability `capability` in `workspace`.
    fn gives(&self, workspace: &str, app: &str, capability: &str) -> bool;

    /// Whether this device runs on external power, or has no battery.
    fn on_power(&self) -> bool;

    /// Start `app`'s process in `workspace` with no window, unless it runs
    /// there already, answering once the app is up. It runs on behalf of
    /// `holder`, the person who holds the connection ([`Claim::holder`]):
    /// whatever it reads or writes is decided by what they may and what the
    /// app is granted, both.
    ///
    /// # Errors
    /// Why the process did not start ([`StartRefusal`]), and when this device may try again.
    fn start<'a>(
        &'a self,
        workspace: &'a str,
        app: &'a str,
        holder: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), StartRefusal>> + Send + 'a>>;

    /// Whether the process this device started for `app` in `workspace` runs.
    fn runs(&self, workspace: &str, app: &str) -> bool;

    /// The process this device started for `app`'s connection in `workspace` has ended: why,
    /// when that is a failure to wait out like a start that never came up, and how long before
    /// it may start again. `None` when it ran long enough that its next start comes at once.
    /// Called once for each end, before the next start is asked for.
    fn ended(&self, _workspace: &str, _app: &str) -> Option<StartRefusal> {
        None
    }

    /// Stop the process this device started for `app` in `workspace`.
    fn stop(&self, workspace: &str, app: &str);

    /// The package of `app` this device installed, verified as a start of it verifies it: what
    /// its record of `workspace` is read and rooted through. `None` where the build carries the
    /// app's package itself, or none of it is installed here.
    fn package(&self, _workspace: &str, _app: &str) -> Option<crate::tl_records::Package> {
        None
    }
}

/// The agent engine a device runs, as [`takes_turn`] asks it about an agent.
pub trait AgentEngine: Send + Sync {
    /// Whether this device can act as `agent` of `workspace`: its engine holds the agent's
    /// approved key, or can make it.
    ///
    /// # Errors
    /// Why it cannot, in words its person reads: no key of the agent was made here, or the
    /// agent's person's root has not approved the one this device made for it.
    fn acts_as<'a>(
        &'a self,
        workspace: &'a str,
        agent: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>;

    /// The public key this device makes for `agent` of `workspace`, where it runs the agent
    /// ([`Self::acts_as`]), whether or not its person's root has certified it here. The device
    /// that made an agent's key takes the firings its shortcuts start at once; every other
    /// device waits the grace for when that device is away. `None` where this device makes no
    /// key for it.
    fn key_here(&self, _workspace: &str, _agent: &str) -> Option<[u8; 32]> {
        None
    }

    /// The agents whose answer this engine takes, by id with their names, in every workspace
    /// it runs agents of.
    fn answering(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// Start `agent`'s turn in `workspace` on `place`, the cause of the change a trigger `saver`
    /// keeps fired on, with `event` what the change said, as the answer invocation `invocation`:
    /// whether this device took the turn, or why it
    /// did not start, once the turn ended. The reply the turn writes names `invocation`, and
    /// the invocation's cancel sets `stop`, which ends the turn at its next step.
    #[cfg(feature = "agents")]
    fn answer(
        &self,
        workspace: String,
        agent: String,
        place: Where,
        event: tilo_automation::dispatch::DocumentEvent,
        saver: String,
        (invocation, stop): (
            tilo_actions::InvocationId,
            Arc<std::sync::atomic::AtomicBool>,
        ),
    ) -> Pending<Result<Started, String>> {
        let _ = (workspace, agent, place, event, saver, invocation, stop);
        Pending::ready(Err(
            "this device's agent engine answers no trigger".to_owned()
        ))
    }

    /// [`Self::answer`], telling the invocation what the turn does as it goes (`reports`): how
    /// far it got, for whoever follows it, and which calls are its steps.
    #[cfg(feature = "agents")]
    fn answer_reporting(
        &self,
        workspace: String,
        agent: String,
        place: Where,
        event: tilo_automation::dispatch::DocumentEvent,
        saver: String,
        invocation: (
            tilo_actions::InvocationId,
            Arc<std::sync::atomic::AtomicBool>,
        ),
        reports: TurnReports,
    ) -> Pending<Result<Started, String>> {
        let _ = reports;
        self.answer(workspace, agent, place, event, saver, invocation)
    }

    /// [`Self::answer_reporting`], carrying whether the invocation is an explicit user retry
    /// (which bypasses a prior `Done` record) and returning structured [`TurnFailure`] so the
    /// scheduler does not retry permanent refusals (missing model, invalid key, etc.).
    #[cfg(feature = "agents")]
    #[allow(
        clippy::too_many_arguments,
        reason = "mirrors answer_reporting with explicit_retry flag"
    )]
    fn answer_turn(
        &self,
        workspace: String,
        agent: String,
        place: Where,
        event: tilo_automation::dispatch::DocumentEvent,
        saver: String,
        invocation: (
            tilo_actions::InvocationId,
            Arc<std::sync::atomic::AtomicBool>,
        ),
        reports: TurnReports,
        explicit_retry: bool,
    ) -> Pending<Result<Started, TurnFailure>> {
        let _ = explicit_retry;
        self.answer_reporting(workspace, agent, place, event, saver, invocation, reports)
            .map(|result| result.map_err(TurnFailure::retryable))
    }
}

/// Why an agent's turn failed, and whether the scheduler should retry it automatically.
#[cfg(feature = "agents")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnFailure {
    /// Human-readable reason the turn did not complete.
    pub message: String,
    /// `false` for permanent refusals (no model linked, invalid key, denied policy) that must
    /// not be automatically re-queued by the trigger scheduler.
    pub retryable: bool,
}

#[cfg(feature = "agents")]
impl TurnFailure {
    /// A transient failure that the scheduler may retry with backoff.
    #[must_use]
    pub fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }

    /// A permanent refusal that must not be automatically retried (still retryable explicitly
    /// by the user once they fix the underlying configuration).
    #[must_use]
    pub fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }
}

#[cfg(feature = "agents")]
impl From<TurnFailure> for String {
    fn from(failure: TurnFailure) -> Self {
        failure.message
    }
}

#[cfg(feature = "agents")]
impl std::fmt::Display for TurnFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// What a turn tells the invocation that started it as it goes.
#[cfg(feature = "agents")]
#[derive(Clone)]
pub struct TurnReports {
    /// How far it got, for whoever follows it: a turn of the person's own says the phase it is
    /// in and the calls of its answer it has carried out; a cause asking for them (a reminder,
    /// an event, software acting for them) says nothing.
    pub progress: tilo_actions::remote::ReportsProgress,
    /// Which calls are its steps: those made as the caller its tools call as, all but the calls
    /// of the resource named (its writes of its own reply into the conversation it answers).
    pub steps: NotesSteps,
}

/// Notes that the calls made as a turn's run (the caller its tools call as) are its steps, all
/// but those of the resource named ([`TurnReports::steps`]).
#[cfg(feature = "agents")]
pub type NotesSteps = Arc<dyn Fn(&tilo_actions::remote::Caller, &str) + Send + Sync>;

#[cfg(feature = "agents")]
impl Default for TurnReports {
    fn default() -> Self {
        Self {
            progress: Arc::new(|_, _, _| {}),
            steps: Arc::new(|_, _| {}),
        }
    }
}

/// The change that starts a turn, as the answer action takes it: the app it was made in, the
/// kind and id of the item it made or changed, the resource that item is nested in, and the
/// change itself. Every device that saw the change names the same cause.
#[cfg(feature = "agents")]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Where {
    /// The app the change was made in.
    pub app: String,
    /// The kind of the item it made or changed.
    pub kind: String,
    /// The item's store id.
    #[serde(rename = "resource")]
    pub item: String,
    /// The id of the resource the item is nested in, when it is nested in one: a message's
    /// conversation or thread.
    #[serde(rename = "in", default, skip_serializing_if = "String::is_empty")]
    pub record: String,
    /// The change's hash, hex.
    pub change: String,
    /// The task's assignment or resumption, as named by the action that requested work.
    /// Absent on other resources and on tasks written before they named their assignments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment_generation: Option<String>,
}

#[cfg(feature = "agents")]
impl Where {
    /// The cause of `event`: a message of Chat, a task of Tasks, a message of Mail, or a report
    /// on the workspace's moderation record. `None` for a change of anything else, which no
    /// agent's trigger answers.
    #[must_use]
    pub fn of(event: &tilo_automation::dispatch::DocumentEvent) -> Option<Self> {
        use crate::agent_shortcuts::{CHAT, MAIL, MAIL_MESSAGE, MESSAGE, MODERATION, TASK, TASKS};

        let app = match event.kind.as_str() {
            MESSAGE => CHAT,
            TASK => TASKS,
            MAIL_MESSAGE => MAIL,
            MODERATION => MODERATION,
            _ => return None,
        };
        Some(Self {
            app: app.to_owned(),
            kind: event.kind.clone(),
            item: event.item.as_ref()?.id.clone(),
            // The resource the item is nested in, as the change read it.
            record: event
                .after
                .as_ref()
                .and_then(|after| after.pointer("/$in/$id"))
                .and_then(serde_json::Value::as_str)
                .filter(|id| !id.is_empty())
                .map_or_else(|| event.record.clone(), str::to_owned),
            change: event.change.clone(),
            assignment_generation: crate::agent_shortcuts::assignment_generation(event)
                .map(str::to_owned),
        })
    }

    /// One answer per item, except that each assignment of a task asks for a fresh session.
    /// Keep the original lease id of older tasks and of messages, even when they are edited.
    #[must_use]
    pub fn inputs(&self) -> serde_json::Value {
        let mut inputs =
            serde_json::json!({"app": self.app, "kind": self.kind, "resource": self.item});
        if let Some(generation) = &self.assignment_generation
            && let Some(fields) = inputs.as_object_mut()
        {
            fields.insert(
                crate::agent_shortcuts::ASSIGNMENT.to_owned(),
                serde_json::Value::String(generation.clone()),
            );
        }
        inputs
    }

    /// The item that asked, as an action's argument that picks an existing resource takes it
    /// ([`tilo_actions::resource_reference_schema`]): its app, kind and id.
    #[must_use]
    pub fn reference(&self) -> serde_json::Value {
        serde_json::json!({"app": self.app, "kind": self.kind, "id": self.item, "label": ""})
    }

    /// Internal turn/policy key naming where the ask lives (`app/record`). This is an internal
    /// resource key (often a UUID), not an MCP tool path.
    #[must_use]
    pub fn conversation(&self) -> String {
        format!("{}/{}", self.app, self.record)
    }
}

/// What became of a turn a trigger started ([`AgentEngine::answer`]).
#[cfg(feature = "agents")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Started {
    /// This device took the turn and ran it: what answered its model calls and what they used
    /// and cost (`provider`, `model`, `tokens`, `cost_usd`), as its invocation keeps them.
    Taken(serde_json::Value),
    /// Another device took it, or did it already: why this one did not.
    Elsewhere(String),
}

/// `inputs` with every object's keys in order and every whole number as an integer: the same
/// inputs, however they were written, hash to the same lease.
///
/// Kept apart from `tilo_canonical_json` on purpose: `tilo_canonical_json` preserves `serde_json`'s
/// float spelling so `{"a":1.0}` encodes as `{"a":1.0}`, whereas lease keys normalize whole floats
/// below `2^53` to integers so `{"a":1.0}` encodes as `{"a":1}` and matches `{"a":1}`. Merging
/// this into `tilo_canonical_json` would change existing `Turn::Once` lease hashes.
fn canonical(inputs: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match inputs {
        Value::Object(fields) => {
            let mut sorted: Vec<_> = fields.iter().collect();
            sorted.sort_by_key(|(key, _)| *key);
            Value::Object(
                sorted
                    .into_iter()
                    .map(|(key, value)| (key.clone(), canonical(value)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
        Value::Number(number) => number
            .as_f64()
            .filter(|float| float.fract() == 0.0 && float.abs() < 2f64.powi(53))
            .filter(|_| number.is_f64())
            .map_or_else(
                || inputs.clone(),
                #[expect(clippy::cast_possible_truncation, reason = "a whole number below 2^53")]
                |whole| Value::from(whole as i64),
            ),
        _ => inputs.clone(),
    }
}

/// The app, resource and action of an action address `<app>/<resource>#<action>`.
fn once_parts(address: &str) -> Option<(&str, &str, &str)> {
    let (at, action) = address.rsplit_once('#')?;
    let (app, resource) = at.split_once('/')?;
    (!app.is_empty() && !resource.is_empty() && !action.is_empty())
        .then_some((app, resource, action))
}

/// The content a device keeps for its workspaces' devices: as [`takes_turn`]
/// asks it about a turn, whether every input the action reads is here.
pub trait KeepsContent: Send + Sync {
    /// Whether this device keeps every one of `job`'s inputs already.
    fn holds(&self, workspace: &str, job: &Job) -> bool;
}

#[cfg(test)]
mod tests {
    use super::{Turn, canonical};

    #[test]
    fn canonical_normalizes_whole_floats_to_integers_for_lease_keys() {
        let whole_float: serde_json::Value = serde_json::from_str(r#"{"a":1.0}"#).unwrap();
        let encoded = serde_json::to_vec(&canonical(&whole_float)).unwrap();
        assert_eq!(encoded, br#"{"a":1}"#);

        let lease = Turn::once("so.tilo.notes/notebook-1#migrate", whole_float).lease();
        assert_eq!(
            lease,
            format!(
                "once/so.tilo.notes/notebook-1#migrate/{}",
                blake3::hash(br#"{"a":1}"#).to_hex()
            )
        );
    }
}
