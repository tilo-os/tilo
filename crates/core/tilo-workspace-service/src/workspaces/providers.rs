//! The providers registered on a device, by the provider id a call names: the one registry every
//! caller of them reaches.
//!
//! An embedder registers a provider with the application whose grants decide its actions and how
//! far it reaches ([`Reach`]). A call on this device reaches it through the device's dispatch
//! (`tilo do -w`, an agent's `tilo_do`, a view's button, the session's own steps), which admits it
//! against the workspace's policy under that application, asks the person where the action's
//! contract says so, keeps the call's record and hands it to the provider's
//! [`run`](ActionProvider::run). A call from another device over the device action service
//! (`tilo-actions/1`) reaches a provider registered to reach devices ([`Providers::device_call`]),
//! admitted by the grants of the workspace it asks in for the asking device. A provider decides no
//! grant itself.
//!
//! A provider registers the resources it publishes at fixed addresses with it
//! ([`ActionProvider::published`]). An app's call naming one of those addresses reaches it whichever
//! app the call names ([`Providers::publishing`]): an app's code calls by address and never knows
//! whether an app or a provider answers, and the providers' packages are what that code compiles
//! against ([`Providers::packages`]).
//!
//! A record of a workspace placed on a host (a home server, a cloud host) is the host's to change:
//! a call on this device of a typed action of one of its records is sent to the host's actions
//! ([`Providers::place_on_hosts`]), and its observations and its cancellation follow it there.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

mod program_said;

use tilo_actions::InvocationId;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueProvider, CatalogueQuery,
    InvocationReceipt, InvocationState, InvokeRequest, Pending, PendingPoll, ProvidedPackage,
    RemoteActionTarget,
};
use tilo_actions::{
    ResourceSpec,
    api::{find_resource, locate},
};
use tilo_lock::{MutexRecover as _, RwLockRecover as _};

/// How far a registered provider reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Every device of the workspace, this one included, by the workspace's grants for it.
    Devices,
    /// A caller on this device alone, confined to the workspace its connection was admitted to:
    /// what pairs a device, administers the person's identities or changes their settings.
    ThisDevice,
    /// What a turn does (the session's layout, its undo, its windows): offered to an agent while
    /// it works a turn, and admitted by that turn.
    Turns,
    /// An agent session's own (the programs it writes): taken only in an agent session, and listed
    /// to it when `listed` (an agent's tools are asked by its app, never by its model).
    AgentSessions {
        /// Whether its actions are listed in the agent's catalogue.
        listed: bool,
    },
}

impl Reach {
    /// Whether a call from another device reaches it.
    #[must_use]
    pub const fn devices(self) -> bool {
        matches!(self, Self::Devices)
    }

    /// Whether its actions are a session's own, which an agent takes only in one.
    #[must_use]
    pub const fn in_sessions(self) -> bool {
        matches!(self, Self::Turns | Self::AgentSessions { .. })
    }

    /// Whether its actions are listed in a catalogue.
    #[must_use]
    pub const fn listed(self) -> bool {
        !matches!(self, Self::AgentSessions { listed: false })
    }
}

/// One registered provider.
#[derive(Clone)]
pub struct Registered {
    /// The provider id a call names.
    pub provider: Arc<str>,
    /// The application whose grants decide its actions.
    pub app: Arc<str>,
    /// How far it reaches.
    pub reach: Reach,
    /// What answers its calls.
    pub answers: Arc<dyn ActionProvider + Send + Sync>,
    /// What a program serves over its connection, as it handed it over ([`Providers::serve`]):
    /// its calls reach it through [`Self::answers`], which hears what it answers as its own.
    /// `None` for a provider the device's code registered.
    pub served: Option<Arc<dyn ActionProvider + Send + Sync>>,
    /// The resources it publishes at fixed addresses.
    pub published: Vec<ResourceSpec>,
    /// The device a host placed whose own calls this provider answers ([`Providers::serve_placed`]):
    /// a placed device reaches no provider but the one registered for it, beside the records its
    /// certificate names.
    pub placed_for: Option<[u8; 32]>,
    /// What answers its calls as the connection that carried each admitted it: the workspace it
    /// was admitted to and the device certificate its transport verified
    /// ([`Providers::answer_in_workspaces`]). `None` for a provider every call reaches through
    /// [`Self::answers`] alone.
    pub in_workspace: Option<Arc<dyn WorkspaceAnswers>>,
    /// The app whose own provider this is, as the device's code that registered it states it:
    /// the code its installed package ships ([`Providers::provide_own`]), or what the device
    /// keeps for that app's own records ([`Providers::answer_own_in_workspaces`], Passwords'
    /// vault). Never read off the provider's name, the app whose grants decide it ([`Self::app`])
    /// or anything a call carries. A call that app's verified connection makes of it is the app
    /// calling its own code, admitted on the yes its invocation was given. `None` for every other
    /// registration: a shell link's, an app's own process's, a device service's.
    pub own_of: Option<Arc<str>>,
    /// Whether the person's own shell may serve its provider in this one's place
    /// ([`Providers::provide_replaceable`]): a device's answer for work only the person's session
    /// can do, which its session does instead once one is signed in. Never an app's own provider.
    pub replaceable: bool,
}

/// The application a provider answering in the workspaces is decided as, and whether it is that
/// app's own ([`Providers::answer_own_in_workspaces`]).
type AnsweringAs = (Arc<str>, bool);

impl Registered {
    /// Whether `answers` is what answers this provider's calls: what a program served for it, or
    /// what the device's code registered.
    #[must_use]
    pub fn answers_through(&self, answers: &Arc<dyn ActionProvider + Send + Sync>) -> bool {
        Arc::ptr_eq(self.served.as_ref().unwrap_or(&self.answers), answers)
    }

    /// Whether this is a provider of `app`'s own ([`Self::own_of`]), which only the device's code
    /// states. The app whose grants decide a provider is not its owner: a shell link serves
    /// Settings' models and accounts under Settings' grants, and none is Settings' own.
    #[must_use]
    pub fn is_own_provider_of(&self, app: &str) -> bool {
        self.own_of.as_deref() == Some(app)
    }

    /// Whether this applies a built-in record's typed actions: its kind, for the record's app.
    #[must_use]
    pub fn applies_records(&self) -> bool {
        let (app, provider) = (self.app.as_ref(), self.provider.as_ref());
        crate::workspaces::system_records::records()
            .iter()
            .any(|record| record.answers && record.app == app && (record.kind)().kind() == provider)
    }
}

/// A call as the connection that carried it admitted it: the workspace it was admitted to, and the
/// device certificate its transport verified, beside its caller. A transport that named no
/// certificate leaves it `None`, and the workspace's own record of the caller's device decides
/// ([`super::Workspaces::callers_certificate`]).
#[derive(Clone, Copy)]
pub struct WorkspaceCall<'a> {
    /// The workspace the connection was admitted to, `None` for a call of the device itself.
    pub workspace: Option<collab_types::WorkspaceId>,
    pub caller: &'a Caller,
    /// The certificate the transport verified for the caller's device.
    pub certificate: Option<&'a tilo_user_identity::DeviceCert>,
}

/// What a provider answering in a workspace answers a call with.
pub enum Answered {
    /// Its output, once.
    Value(serde_json::Value),
    /// A result read as it moves: its first item now, each newer one as it comes, until it ends
    /// with its output or a refusal. The caller follows it as the invocation's items; letting go
    /// of it stops it.
    Live(tokio::sync::watch::Receiver<Live>),
}

/// Where a live result stands ([`Answered::Live`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Live {
    /// Its newest item.
    Item(serde_json::Value),
    /// It ended: its output, or why it failed.
    Ended(Result<serde_json::Value, String>),
}

/// What an answer in a workspace is waited for as.
pub type Answering<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// What a provider registered to answer in the workspaces this device holds offers and answers:
/// each call with the workspace and the certificate of the connection that carried it.
pub trait WorkspaceAnswers: Send + Sync {
    /// The children of a workspace's own tree it answers (`vault` for
    /// `workspace.permissions:<id>/vault`): a call naming one reaches it, whichever provider
    /// the call names.
    fn children(&self) -> &'static [&'static str] {
        &[]
    }

    /// The rows of the children of `workspace`'s own tree it answers (its UUID,
    /// [`Self::children`]) that `call`'s caller is offered, listed in that tree.
    fn tree_rows<'a>(
        &'a self,
        _call: WorkspaceCall<'a>,
        _workspace: &'a str,
    ) -> Answering<'a, Vec<tilo_actions::remote::CatalogueRow>> {
        Box::pin(std::future::ready(Vec::new()))
    }

    /// The parameters the action `target` names is published with, where it answers it.
    fn params(&self, _target: &RemoteActionTarget) -> Option<Vec<tilo_actions::ActionParam>> {
        None
    }

    /// The published action contract for dispatch. A cancellable, at-most-once
    /// action with a secret answer hands it over only on the original session.
    fn contract(&self, _target: &RemoteActionTarget) -> Option<tilo_actions::ActionContract> {
        None
    }

    /// Whether the action `target` names answers a secret, where it answers it
    /// ([`tilo_actions::SECRET_ANSWER_TAG`]).
    fn answers_a_secret(&self, target: &RemoteActionTarget) -> bool {
        self.contract(target)
            .is_some_and(|contract| contract.answers_a_secret())
    }

    /// Whether an agent's turn asks the action `target` names of it directly, decided by it for
    /// the turn rather than by a workspace's governance.
    fn turn_takes(&self, _target: &RemoteActionTarget) -> bool {
        false
    }

    /// Answer `request`, which an agent's turn asks of it directly ([`Self::turn_takes`]), as
    /// it decides for that turn.
    fn answer_turn<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        request: &'a InvokeRequest,
    ) -> Answering<'a, Result<Answered, ActionCallError>> {
        self.answer(call, request)
    }

    /// What `call`'s caller is offered of `query`, by the publisher and workspace each row is
    /// offered on.
    fn offer<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        query: &'a CatalogueQuery,
    ) -> Answering<'a, Vec<(CatalogueProvider, Vec<tilo_actions::remote::CatalogueRow>)>>;

    /// Answer `request` for `call`.
    fn answer<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        request: &'a InvokeRequest,
    ) -> Answering<'a, Result<Answered, ActionCallError>>;

    /// The package the provider publishes for code to compile against and a workspace to grant
    /// (`use tilo.vault as vault`), where it publishes one: the resources it offers, each with
    /// the surface it declares. A host-kept provider names it beside its resources, so an app's
    /// `use` reaches what the host answers.
    fn package(&self) -> Option<tilo_actions::remote::ProvidedPackage> {
        None
    }

    /// The resources the provider answers at fixed addresses, as this device's catalogue lists
    /// them: what a call by address (`tilo.vault/vault#add`) finds the row and the provider that
    /// answers it by. A host-kept provider names the resources its host keeps, so a call of one
    /// reaches the host rather than nothing.
    fn published(&self) -> Vec<tilo_actions::ResourceSpec> {
        Vec::new()
    }
}

/// How many invocations from other devices a registered provider took are remembered for routing
/// their observations; the oldest are let go beyond it, and their provider is asked no more.
const TAKEN_KEPT: usize = 4096;

/// The action that reads what a record holds ([`tilo_resource::read::spec`]).
const READ: &str = "read";

/// The providers registered on a device.
#[derive(Clone, Default)]
pub struct Providers(Arc<Inner>);

/// [`Providers`], by weak reference: what a provider registered on a device keeps to answer its
/// calls, without keeping the registry alive.
#[derive(Clone)]
pub struct WeakProviders(std::sync::Weak<Inner>);

impl WeakProviders {
    /// The registry, while it is alive.
    #[must_use]
    pub fn upgrade(&self) -> Option<Providers> {
        Some(Providers(self.0.upgrade()?))
    }
}

#[derive(Default)]
struct Inner {
    provided: std::sync::RwLock<BTreeMap<Arc<str>, Registered>>,
    /// The device's own answer a person's shell serves in place of, kept until its link ends:
    /// what answers again once no session is signed in ([`Providers::provide_replaceable`]).
    replaced: std::sync::RwLock<BTreeMap<Arc<str>, Registered>>,
    /// The application each provider answering in the workspaces is decided as, and whether it is
    /// that app's own ([`Providers::answer_own_in_workspaces`]), kept for when this device's own
    /// calls of it go back to the workspaces' governance ([`Providers::withdraw`]).
    answering_as: std::sync::RwLock<BTreeMap<Arc<str>, AnsweringAs>>,
    /// Which provider took each invocation another device asked for, or that was sent to a
    /// workspace's host, so its observations and its cancellation reach that provider.
    taken: std::sync::Mutex<HashMap<InvocationId, Taker>>,
    /// The hosts of the workspaces placed on another device, once the embedder says where they
    /// are reached.
    hosts: std::sync::RwLock<Option<(HostsOf, HostsAnswer)>>,
    /// How this device reaches another device of a workspace, once the embedder says.
    devices: std::sync::RwLock<Option<DevicesOf>>,
    /// What answers for the seat while a person's shell serves it ([`Providers::serve_seat`]):
    /// held apart from the providers a call names, so no caller reaches it.
    seat: std::sync::RwLock<Option<ServedSeat>>,
    /// What answers this device's app calls, whose record of the invocations it took
    /// another device reads over its link ([`Providers::invocations`]).
    #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
    invocations: std::sync::RwLock<Option<super::app_invocations::WeakAppInvocations>>,
    /// The host that placed this device for records of one workspace, when it is such a device:
    /// the action service admitted its requests already ([`Providers::answer_placing_host`]).
    placing_host: std::sync::OnceLock<[u8; 32]>,
}

/// How a call of the seat hands the shell that serves it a file: queued on its link ahead of the
/// call, answered with the number the shell knows it by there.
pub type HandOver = Arc<dyn Fn(std::fs::File) -> std::io::Result<u32> + Send + Sync>;

/// The seat as a shell serves it: what answers its calls, and how a call hands it a file, when
/// its link carries descriptors.
#[derive(Clone)]
pub struct ServedSeat {
    /// What answers the seat's calls: the shell's provider, what it answers heard as its own.
    pub answers: Arc<dyn ActionProvider + Send + Sync>,
    /// The shell's provider as it handed it over, which withdraws it.
    served: Arc<dyn ActionProvider + Send + Sync>,
    pub hand_over: Option<HandOver>,
    /// The seat whose shell serves it, as the daemon admitted that shell's link: a program
    /// another seat's shell handed over is never answered for it.
    pub seat: Option<u64>,
}

/// The actions of the host a workspace is placed on, by workspace: `None` for one this device
/// hosts itself or holds alone.
pub type HostsOf = Arc<dyn Fn(&str) -> Option<Arc<dyn ActionProvider + Send + Sync>> + Send + Sync>;

/// The actions of a device of a workspace, by workspace and device key, as this device reaches
/// it: `None` where it cannot.
pub type DevicesOf =
    Arc<dyn Fn(&str, [u8; 32]) -> Option<tilo_peer_state::actions::RemoteDevice> + Send + Sync>;

/// Which typed actions of a placed workspace's records its host answers rather than this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostsAnswer {
    /// Those no provider here applies: a device that keeps a copy of the workspace applies the
    /// rest to it, and its copy carries them to the host.
    Unapplied,
    /// Every one: a device that keeps no copy of the workspace (one confined to it) has nothing
    /// to apply them to, so none is answered here in its host's place.
    Every,
}

/// What took an invocation: a provider registered here, by name (one withdrawn since is asked no
/// more), or the host of the workspace it was asked in.
#[derive(Clone)]
enum Taker {
    Registered(Arc<str>),
    Host(Arc<dyn ActionProvider + Send + Sync>),
}

impl Providers {
    /// Read the invocations this device's app calls were asked for from `apps`' record from
    /// now on: what another device reads of an invocation it was given proof of
    /// ([`super::RecordReads`]).
    #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
    pub fn keep_invocations(&self, apps: super::app_invocations::WeakAppInvocations) {
        *self.0.invocations.write_recover() = Some(apps);
    }

    /// What answers this device's app calls, whose record of invocations this device answers reads of, while it runs.
    #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
    pub(crate) fn invocations(&self) -> Option<super::app_invocations::WeakAppInvocations> {
        self.0.invocations.read_recover().clone()
    }

    /// Let go of every provider and answer registered here, as what registered them ends: a
    /// provider keeps what it answers over, which keeps this registry.
    pub fn clear(&self) {
        self.0.provided.write_recover().clear();
        self.0.taken.lock_recover().clear();
        *self.0.hosts.write_recover() = None;
        *self.0.devices.write_recover() = None;
        *self.0.seat.write_recover() = None;
    }

    /// This registry, by weak reference ([`WeakProviders`]): what a provider it holds keeps to
    /// answer its own calls without keeping the registry alive.
    #[must_use]
    pub fn downgrade(&self) -> WeakProviders {
        WeakProviders(Arc::downgrade(&self.0))
    }

    /// Answer the calls that name `provider`, or an address it publishes, with `answers` from now
    /// on, decided by the grants of the application `app` and reaching as far as `reach`.
    pub fn provide(
        &self,
        provider: &str,
        app: &str,
        reach: Reach,
        answers: Arc<dyn ActionProvider + Send + Sync>,
    ) {
        self.register(provider, app, None, reach, answers);
    }

    /// [`Self::provide`] for a provider that is the installed app `package`'s own code, run by
    /// this device for it and decided by that app's grants: what the app's own calls of it ask
    /// is covered by the yes the app's invocation was given ([`Registered::own_of`]). Only the
    /// device's own code registers one, for an app it knows the provider belongs to.
    pub fn provide_own(
        &self,
        provider: &str,
        package: &str,
        reach: Reach,
        answers: Arc<dyn ActionProvider + Send + Sync>,
    ) {
        self.register(provider, package, Some(package), reach, answers);
    }

    fn register(
        &self,
        provider: &str,
        app: &str,
        package: Option<&str>,
        reach: Reach,
        answers: Arc<dyn ActionProvider + Send + Sync>,
    ) {
        let published = answers.published();
        self.0.provided.write_recover().insert(
            Arc::from(provider),
            Registered {
                provider: Arc::from(provider),
                app: Arc::from(app),
                reach,
                answers,
                published,
                placed_for: None,
                in_workspace: None,
                own_of: package.map(Arc::from),
                served: None,
                replaceable: false,
            },
        );
    }

    /// [`Self::provide_own`] for a device's answer that the person's own shell serves in its place
    /// once one is signed in ([`Registered::replaceable`]): the work only their files and their
    /// session can do, answered by the device until then. A shell's provider replaces it
    /// ([`Self::serve`]); an app still never takes over a provider.
    pub fn provide_replaceable(
        &self,
        provider: &str,
        package: &str,
        reach: Reach,
        answers: Arc<dyn ActionProvider + Send + Sync>,
    ) {
        let published = answers.published();
        self.0.provided.write_recover().insert(
            Arc::from(provider),
            Registered {
                provider: Arc::from(provider),
                app: Arc::from(package),
                reach,
                answers,
                published,
                placed_for: None,
                in_workspace: None,
                own_of: Some(Arc::from(package)),
                served: None,
                replaceable: true,
            },
        );
    }

    /// Answer the calls that name `provider`, or a child of a workspace's tree it answers
    /// ([`WorkspaceAnswers::children`]), with `answers` from now on, each as the connection that
    /// carried it admitted it ([`WorkspaceCall`]): on a connection to this device's workspaces,
    /// and on this device's own dispatch through the workspaces' governance, decided by the
    /// grants of the application `app`. What it answers decides who may ask it.
    pub fn answer_in_workspaces(
        &self,
        provider: &str,
        app: &str,
        answers: Arc<dyn WorkspaceAnswers>,
    ) {
        self.answer_in_workspaces_as(provider, app, false, answers);
    }

    /// [`Self::answer_in_workspaces`] for what the device keeps for the app `app`'s own records
    /// (Passwords' vault): the provider is that app's own ([`Registered::own_of`]), so the calls
    /// a press in the app makes of it carry the press. Only the device's own code registers one,
    /// for an app whose records it is.
    pub fn answer_own_in_workspaces(
        &self,
        provider: &str,
        app: &str,
        answers: Arc<dyn WorkspaceAnswers>,
    ) {
        self.answer_in_workspaces_as(provider, app, true, answers);
    }

    fn answer_in_workspaces_as(
        &self,
        provider: &str,
        app: &str,
        own: bool,
        answers: Arc<dyn WorkspaceAnswers>,
    ) {
        self.0
            .answering_as
            .write_recover()
            .insert(Arc::from(provider), (Arc::from(app), own));
        let mut registry = self.0.provided.write_recover();
        // A provider the person's seat serves under the same id keeps this device's own calls of
        // it ([`Self::serve`]), and is no app's own; the workspaces' calls reach `answers` beside
        // it.
        if let Some(registered) = registry.get_mut(provider)
            && registered.in_workspace.is_none()
        {
            // The seat's calls are this device's own, at the addresses the provider publishes in
            // the workspaces: a call by address finds them whichever started first.
            if registered.published.is_empty() {
                registered.published = answers.published();
            }
            registered.in_workspace = Some(answers);
            return;
        }
        registry.insert(
            Arc::from(provider),
            self.reached_in_workspaces(provider, (app, own), answers),
        );
    }

    /// The registration of `provider` whose calls on this device reach the workspaces' governance,
    /// and whose calls in a workspace reach `answers`, decided as the application `app`, and
    /// that app's own when `own` says so.
    fn reached_in_workspaces(
        &self,
        provider: &str,
        (app, own): (&str, bool),
        answers: Arc<dyn WorkspaceAnswers>,
    ) -> Registered {
        Registered {
            provider: Arc::from(provider),
            app: Arc::from(app),
            reach: Reach::ThisDevice,
            answers: Arc::new(ThroughPermissions(self.downgrade())),
            // The resources the host keeps, so a call by address finds the row that answers it
            // rather than nothing: what the provider publishes in a workspace.
            published: answers.published(),
            placed_for: None,
            in_workspace: Some(answers),
            own_of: own.then(|| Arc::from(app)),
            served: None,
            replaceable: false,
        }
    }

    /// What answers `target` in a workspace ([`Self::answer_in_workspaces`]): the provider it
    /// names, or the one answering the child of a workspace's tree its address names.
    #[must_use]
    pub fn in_workspace(&self, target: &RemoteActionTarget) -> Option<Arc<dyn WorkspaceAnswers>> {
        let provided = self.0.provided.read_recover();
        if let Some(answers) = provided
            .get(target.provider.as_str())
            .and_then(|registered| registered.in_workspace.clone())
        {
            return Some(answers);
        }
        let child = tree_child(&target.address.resource)?;
        provided
            .values()
            .filter_map(|registered| registered.in_workspace.as_ref())
            .find(|answers| answers.children().contains(&child))
            .cloned()
    }

    /// Every provider answering in a workspace, by the provider id it is registered under.
    #[must_use]
    pub fn all_in_workspace(&self) -> Vec<(Arc<str>, Arc<dyn WorkspaceAnswers>)> {
        self.0
            .provided
            .read_recover()
            .values()
            .filter_map(|registered| {
                Some((
                    Arc::clone(&registered.provider),
                    registered.in_workspace.clone()?,
                ))
            })
            .collect()
    }

    /// Answer the calls that name `app`'s actions in `workspace` with `answers` from now on,
    /// decided by the workspace's grants for the app and reaching as far as `reach`: the one
    /// registration every app process's actions go through, whichever language the app is
    /// written in. An app's code calls by address and never knows which process answers it.
    pub fn provide_app(
        &self,
        workspace: &str,
        app: &str,
        reach: Reach,
        answers: Arc<dyn ActionProvider + Send + Sync>,
    ) {
        self.provide(
            &tilo_actions::remote::application_provider_token(workspace, app),
            app,
            reach,
            answers,
        );
    }

    /// Stop answering `app`'s calls in `workspace` with `answers`: a call that names them from
    /// now on finds no process. A provider registered since under that name is left as it is.
    pub fn withdraw_app(
        &self,
        workspace: &str,
        app: &str,
        answers: &Arc<dyn ActionProvider + Send + Sync>,
    ) {
        self.withdraw(
            &tilo_actions::remote::application_provider_token(workspace, app),
            answers,
        );
    }

    /// The provider id `app`'s process registers under, in `workspace`.
    #[must_use]
    pub fn app_provider(workspace: &str, app: &str) -> String {
        tilo_actions::remote::application_provider_token(workspace, app)
    }

    /// The registered provider that published the address `target` names, whichever provider
    /// token the call carries, and that a caller from `from` may reach: a workspace's own
    /// `app.<app>#open` is the open of the app a provider places, and is answered by it. A call
    /// from another device ([`Reach::Devices`]) reaches only a provider that reaches devices.
    /// `None` when no such provider publishes it.
    #[must_use]
    pub fn published(&self, target: &RemoteActionTarget, from: Reach) -> Option<Registered> {
        self.0
            .provided
            .read_recover()
            .values()
            .find(|registered| {
                (!from.devices() || registered.reach.devices())
                    && locate(&registered.published, &target.address).is_some()
            })
            .cloned()
    }

    /// The publishers the registered providers reaching devices list for `caller`: what joins a
    /// listing naming no provider, read from the providers that answer at once. A provider whose
    /// listing has to be asked elsewhere contributes nothing here; its own rows reach a caller
    /// that names it.
    #[must_use]
    pub fn publishers(&self, caller: &Caller, query: &CatalogueQuery) -> Vec<CatalogueProvider> {
        // Copied out before they are asked, so a provider's own listing may reach this registry
        // without waiting on the read this takes.
        let answers: Vec<Arc<dyn ActionProvider + Send + Sync>> = self
            .0
            .provided
            .read_recover()
            .values()
            .filter(|registered| registered.reach.devices())
            .map(|registered| Arc::clone(&registered.answers))
            .collect();
        let mut publishers = Vec::new();
        for answers in answers {
            let mut answer = asked(&*answers, caller, query.clone());
            if let PendingPoll::Ready(Ok(page)) = answer.poll_ready() {
                publishers.extend(page.providers);
            }
        }
        publishers
    }

    /// Take the requests of `host`, the host that placed this device for records of one
    /// workspace, as the action service admitted them: this device keeps no copy of that
    /// workspace whose grants could decide them, and its action service takes no other device's
    /// (`tilo_peer_state::actions::ActionService::answer_only`).
    pub fn answer_placing_host(&self, host: [u8; 32]) {
        let _ = self.0.placing_host.set(host);
    }

    /// The catalogue a device placed for records reads here, as `caller`: the rows and
    /// publishers of the providers registered for `device` alone ([`Self::serve_placed`]), each
    /// answering at once. Nothing else this device answers is that device's to call, so nothing
    /// else is listed to it.
    #[must_use]
    pub fn placed_catalogue(
        &self,
        caller: &Caller,
        device: [u8; 32],
        query: &CatalogueQuery,
    ) -> CataloguePage {
        let answers: Vec<Arc<dyn ActionProvider + Send + Sync>> = self
            .0
            .provided
            .read_recover()
            .values()
            .filter(|registered| {
                registered.placed_for == Some(device)
                    && query
                        .provider
                        .as_deref()
                        .is_none_or(|named| named == &*registered.provider)
            })
            .map(|registered| Arc::clone(&registered.answers))
            .collect();
        // Every row each provider offers, read page by page to its end, then paged here as one
        // listing: a page this answers holds what fits a frame, and its cursor reaches the rest.
        let mut rows = Vec::new();
        let mut providers = Vec::new();
        let mut revisions = Vec::new();
        for answers in answers {
            let mut asked = CatalogueQuery {
                cursor: Vec::new(),
                revision: None,
                max_results: u32::MAX,
                ..query.clone()
            };
            loop {
                let PendingPoll::Ready(Ok(listed)) =
                    self::asked(&*answers, caller, asked.clone()).poll_ready()
                else {
                    break;
                };
                rows.extend(listed.rows);
                providers.extend(listed.providers);
                revisions.push(listed.revision.clone());
                // A cursor that does not move on would read the same page forever.
                if listed.exhausted
                    || listed.next_cursor.is_empty()
                    || listed.next_cursor == asked.cursor
                {
                    break;
                }
                asked.cursor = listed.next_cursor;
                asked.revision = Some(listed.revision);
            }
        }
        let revision = format!(
            "placed:{}",
            blake3::hash(revisions.join("\n").as_bytes()).to_hex()
        );
        let mut page = CataloguePage::from_rows(revision, rows, query);
        if query.cursor.is_empty() {
            page.providers = providers;
        }
        page
    }

    /// What each registered provider publishes at fixed addresses, as the package an app's code
    /// calls it by.
    #[must_use]
    pub fn packages(&self) -> Vec<ProvidedPackage> {
        let registered = self.0.provided.read_recover();
        let mut packages: Vec<ProvidedPackage> = registered
            .values()
            .filter_map(|registered| ProvidedPackage::of(&registered.published))
            .collect();
        // What a workspace's host keeps and answers for a person is named as a package too: an
        // app compiles `use tilo.vault` against it, and a workspace grants it, as it does any
        // other provider's.
        for package in registered
            .values()
            .filter_map(|registered| registered.in_workspace.as_ref())
            .filter_map(|answers| answers.package())
        {
            // The package its declaration names, with its types and its reading, stands in
            // place of the thin one its published resources make: an app compiles against the
            // one and runs on the other, which are the same only if this is the one.
            packages.retain(|held| held.app != package.app);
            packages.push(package);
        }
        drop(registered);
        packages
    }

    /// Answer the calls that name `provider` with `answers` while it serves them, decided by the
    /// grants of the application `app` and reaching as far as `reach`: a provider a program
    /// serves over its connection, which goes with it ([`Self::withdraw`]). Refused where another
    /// provider is registered under that name: a program never takes over one.
    ///
    /// # Errors
    /// Another provider answers under `provider`.
    pub fn serve(
        &self,
        provider: &str,
        app: &str,
        reach: Reach,
        answers: Arc<dyn ActionProvider + Send + Sync>,
    ) -> Result<(), String> {
        self.serve_for(provider, app, reach, answers, None)
    }

    /// [`Self::serve`] for the calls of `device`, a device this host placed: what it asks of
    /// `provider`, the window it was placed for, reaches `answers`, which decides it as that
    /// device's. Every other device's calls are decided by the workspace's grants, as for any
    /// provider.
    ///
    /// # Errors
    ///
    /// Another provider is served under `provider` already.
    pub fn serve_placed(
        &self,
        provider: &str,
        app: &str,
        device: [u8; 32],
        answers: Arc<dyn ActionProvider + Send + Sync>,
    ) -> Result<(), String> {
        self.serve_for(provider, app, Reach::Devices, answers, Some(device))
    }

    fn serve_for(
        &self,
        provider: &str,
        app: &str,
        reach: Reach,
        answers: Arc<dyn ActionProvider + Send + Sync>,
        placed_for: Option<[u8; 32]>,
    ) -> Result<(), String> {
        let mut served = self.0.provided.write_recover();
        // A provider answering in the workspaces under the same id (the person's models, which
        // their seat lists and a workspace's members ask) keeps answering there: this device's
        // own calls of it reach `answers` from now on.
        let in_workspace = match served.get(provider) {
            Some(registered) if registered.in_workspace.is_some() => {
                registered.in_workspace.clone()
            }
            // The person's own shell serves what the device answered until one is signed in
            // ([`Self::provide_replaceable`]): their session's answer is the one from now on,
            // and the device's answers again once that session's link ends.
            Some(registered) if registered.replaceable => {
                if !registered.answers_through(&answers) {
                    self.0
                        .replaced
                        .write_recover()
                        .insert(Arc::from(provider), registered.clone());
                }
                None
            }
            Some(registered) if !registered.answers_through(&answers) => {
                return Err(format!("{provider} is served on this device already"));
            }
            _ => None,
        };
        // A seat that publishes nothing of its own answers at the addresses the provider answering
        // in the workspaces publishes: a call by address (an app's `models#add-provider`) finds it.
        let published = match (answers.published(), &in_workspace) {
            (own, Some(kept)) if own.is_empty() => kept.published(),
            (own, _) => own,
        };
        served.insert(
            Arc::from(provider),
            Registered {
                provider: Arc::from(provider),
                app: Arc::from(app),
                reach,
                published,
                answers: Arc::new(program_said::ProgramSaid(Arc::clone(&answers))),
                served: Some(answers),
                placed_for,
                in_workspace,
                own_of: None,
                replaceable: false,
            },
        );
        drop(served);
        Ok(())
    }

    /// Answer no more calls of `provider` with `answers`: a call that names it from now on finds
    /// no provider, or, where one answers in the workspaces under that name, reaches it through
    /// their governance again. A provider registered since under that name by another is left as
    /// it is.
    pub fn withdraw(&self, provider: &str, answers: &Arc<dyn ActionProvider + Send + Sync>) {
        let mut served = self.0.provided.write_recover();
        let Some(registered) = served.get(provider) else {
            return;
        };
        if !registered.answers_through(answers) {
            return;
        }
        // What answers in the workspaces under that id stays, reached through their governance.
        let kept = registered.in_workspace.clone().and_then(|in_workspace| {
            let (app, own) = self.0.answering_as.read_recover().get(provider).cloned()?;
            Some(self.reached_in_workspaces(provider, (&app, own), in_workspace))
        });
        // What the device answered before the person's shell served this in its place
        // ([`Self::provide_replaceable`]) answers again: no session is signed in now.
        let replaced = self.0.replaced.write_recover().remove(provider);
        match kept.or(replaced) {
            Some(kept) => {
                served.insert(Arc::from(provider), kept);
            }
            None => {
                served.remove(provider);
            }
        }
    }

    /// The provider registered under `provider`, or under the app an application token names in
    /// its record (`application:<workspace>:<app>:<record>`): a record is the app, live, served by
    /// the device holding it.
    #[must_use]
    pub fn get(&self, provider: &str) -> Option<Registered> {
        let served = self.0.provided.read_recover();
        served.get(provider).cloned().or_else(|| {
            let (workspace, app) = tilo_actions::remote::application_provider(provider)?;
            let token = tilo_actions::remote::application_provider_token(workspace, app);
            served.get(token.as_str()).cloned()
        })
    }

    /// The provider answering `target` for a caller from `from`: one registered for the app the
    /// call names whose published tree holds the resource its address names, else the one
    /// registered under the name it names ([`Self::get`]). An app's records are told apart by
    /// their paths, never by a name of their own: the workspace's emoji are `tilo.workspace` as
    /// its members are, at the emoji's resource. The resource decides it, not the action: an action the
    /// record has not is its provider's to refuse, but for a record published to be read alone,
    /// whose app answers the rest ([`takes`]). A call from another device ([`Reach::Devices`])
    /// reaches only a provider that reaches devices.
    #[must_use]
    pub fn answering(&self, target: &RemoteActionTarget, from: Reach) -> Option<Registered> {
        let reaches = |registered: &Registered| !from.devices() || registered.reach.devices();
        let at_path = self
            .0
            .provided
            .read_recover()
            .values()
            .find(|registered| {
                reaches(registered)
                    && *registered.app == *target.provider
                    && find_resource(&registered.published, &target.address.resource)
                        .is_some_and(|held| takes(held, &target.address.action))
            })
            .cloned();
        at_path.or_else(|| self.get(&target.provider).filter(reaches))
    }

    /// Answer for the seat with `answers` from now on: the services of the screen, the sound, the
    /// person's settings and the windows a desktop session holds for this device
    /// (the app host's seat). It is kept apart from every provider a call names: no app, agent
    /// or other device reaches it, only the services this device's broker forwards to it, with
    /// the facts it admitted the asking app on. One seat at a time; a later shell's replaces it.
    pub fn serve_seat(
        &self,
        answers: Arc<dyn ActionProvider + Send + Sync>,
        hand_over: Option<HandOver>,
        seat: Option<u64>,
    ) {
        *self.0.seat.write_recover() = Some(ServedSeat {
            answers: Arc::new(program_said::ProgramSaid(Arc::clone(&answers))),
            served: answers,
            hand_over,
            seat,
        });
    }

    /// No seat answers through `answers` any more; a seat served since by another is left as it
    /// is.
    pub fn withdraw_seat(&self, answers: &Arc<dyn ActionProvider + Send + Sync>) {
        let mut seat = self.0.seat.write_recover();
        if seat
            .as_ref()
            .is_some_and(|serving| Arc::ptr_eq(&serving.served, answers))
        {
            *seat = None;
        }
    }

    /// What answers for the seat now, while a shell serves it.
    #[must_use]
    pub fn seat(&self) -> Option<Arc<dyn ActionProvider + Send + Sync>> {
        self.0
            .seat
            .read_recover()
            .as_ref()
            .map(|seat| Arc::clone(&seat.answers))
    }

    /// The seat now, while a shell serves it, with how a call hands that shell a file: both of
    /// the one shell.
    #[must_use]
    pub fn served_seat(&self) -> Option<ServedSeat> {
        self.0.seat.read_recover().clone()
    }

    /// Send the typed actions of the records of each workspace `hosts` places on another device
    /// to that host from now on, those `answer` says ([`Self::invoke`]).
    pub fn place_on_hosts(&self, hosts: HostsOf, answer: HostsAnswer) {
        *self.0.hosts.write_recover() = Some((hosts, answer));
    }

    /// Reach the other devices of a workspace through `devices` from now on ([`Self::device`]).
    pub fn reach_devices_through(&self, devices: DevicesOf) {
        *self.0.devices.write_recover() = Some(devices);
    }

    /// The actions of `device`, a device of `workspace`, as the embedder reaches it: `None`
    /// before it says how, or where it cannot.
    #[must_use]
    pub fn device(
        &self,
        workspace: &str,
        device: [u8; 32],
    ) -> Option<tilo_peer_state::actions::RemoteDevice> {
        let devices = self.0.devices.read_recover().clone()?;
        devices(workspace, device)
    }

    /// The actions of the host the workspace `caller` asks in is placed on, for `request` when it
    /// names a typed action of one of that workspace's records, or asks the host for what a
    /// workspace's VM device holds no keys for itself
    /// ([`tilo_action_services::environment_device`]: its media keys, a window's share, a vault
    /// item's text for a fill), which the host that placed it answers.
    fn host_of(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Option<Arc<dyn ActionProvider + Send + Sync>> {
        if !tilo_actions::remote::names_app(&request.target.provider)
            && tilo_action_services::environment_device::action_of(&request.target).is_none()
        {
            return None;
        }
        let (hosts, _) = self.0.hosts.read_recover().clone()?;
        hosts(caller.workspace()?)
    }

    /// Remember that the registered provider `provider` took invocation `id`: what its
    /// observation and cancellation reach while the call it runs goes on.
    pub fn took(&self, id: InvocationId, provider: &str) {
        self.take(id, Taker::Registered(provider.into()));
    }

    /// The actions of the host `workspace` is placed on, when this device keeps no copy of it and
    /// every call made in it here is its host's ([`HostsAnswer::Every`]): a device placed for
    /// records of that one workspace, which admits nothing itself. `None` for any other device or
    /// workspace, and while the host is not known yet.
    #[must_use]
    pub fn host_answering_every(
        &self,
        workspace: &str,
    ) -> Option<Arc<dyn ActionProvider + Send + Sync>> {
        let (hosts, answer) = self.0.hosts.read_recover().clone()?;
        if answer != HostsAnswer::Every {
            return None;
        }
        hosts(workspace)
    }

    /// Whether the hosts answer every typed action of a placed workspace's records
    /// ([`HostsAnswer::Every`]).
    fn hosts_answer_every(&self) -> bool {
        self.0
            .hosts
            .read_recover()
            .as_ref()
            .is_some_and(|(_, answer)| *answer == HostsAnswer::Every)
    }

    /// Remember that `taker` took invocation `id`.
    fn take(&self, id: InvocationId, taker: Taker) {
        let mut took = self.0.taken.lock_recover();
        if took.len() >= TAKEN_KEPT {
            took.clear();
        }
        took.insert(id, taker);
    }

    /// Hand `request`, a call made on this device as `caller`, to the provider answering it
    /// ([`Self::answering`]); else, for a record of a workspace placed on a host ([`Self::place_on_hosts`]), that host, which runs its records'
    /// actions; else the one registered for its app. `None` when none is. On a device that keeps
    /// no copy of its placed workspace ([`HostsAnswer::Every`]) the host takes such a record's
    /// call first, before any provider here.
    #[must_use]
    pub fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Option<Pending<Result<InvocationReceipt, ActionCallError>>> {
        // What a workspace's VM device asks the host that placed it (its media keys, a window's
        // share, a vault item's text) is that host's alone. A provider here registered under the
        // same name (the workspace's environments) answers its own resources, never these.
        if tilo_action_services::environment_device::action_of(&request.target).is_some() {
            let host = self.host_of(caller, &request)?;
            self.take(request.invocation, Taker::Host(Arc::clone(&host)));
            return Some(host.invoke(caller, request));
        }
        let registered = self.answering(&request.target, Reach::ThisDevice);
        if (registered.is_none() || self.hosts_answer_every())
            && let Some(host) = self.host_of(caller, &request)
        {
            self.take(request.invocation, Taker::Host(Arc::clone(&host)));
            return Some(host.invoke(caller, request));
        }
        // An address a registered provider published is that provider's, whichever provider token
        // the call names: a workspace's own `app.<app>#open` is the open of an app this device
        // places.
        let registered = registered
            .or_else(|| moves(&self.0.provided.read_recover(), &request.target))
            .or_else(|| self.published(&request.target, Reach::ThisDevice))?;
        // Whoever follows the call afterwards (its caller, a resend the person approved) reads
        // it where it runs, as a host's call is.
        self.take(
            request.invocation,
            Taker::Registered(Arc::clone(&registered.provider)),
        );
        Some(registered.answers.invoke(caller, request))
    }

    /// What the provider registered here as `provider` declares the action `address` as, with
    /// no argument: the need a turn of it this device runs is judged at beside its app's surface,
    /// as a call of it from another device is ([`Self::device_call`]). `None` where no provider
    /// registered here declares it.
    #[must_use]
    pub(super) fn declared_need(
        &self,
        provider: &str,
        address: &tilo_actions::ActionAddress,
    ) -> Option<tilo_actions::ActionNeed> {
        let registered = self.get(provider)?;
        let declared = registered
            .answers
            .invocation(address, None)
            .or_else(|| tilo_actions::api::described(&registered.published, address))?;
        Some(tilo_actions::ActionNeed {
            kind: declared.contract.kind,
            field: declared.contract.field,
            privileged: false,
        })
    }

    /// Every registered provider.
    #[must_use]
    pub fn all(&self) -> Vec<Registered> {
        self.0.provided.read_recover().values().cloned().collect()
    }

    /// The registered provider reaching devices that `provider` names.
    fn for_devices(&self, provider: &str) -> Option<Registered> {
        self.get(provider)
            .filter(|registered| registered.reach.devices())
    }

    /// Whether a call from another device naming `provider` reaches a registered provider.
    #[must_use]
    pub fn serves(&self, provider: &str) -> bool {
        self.for_devices(provider).is_some()
    }

    fn taker(&self, id: &InvocationId) -> Option<Arc<dyn ActionProvider + Send + Sync>> {
        let taker = self.0.taken.lock_recover().get(id)?.clone();
        match taker {
            Taker::Registered(name) => self.get(&name).map(|registered| registered.answers),
            Taker::Host(host) => Some(host),
        }
    }

    /// What the provider `query` names offers `caller`; `None` when no provider reaching devices
    /// is registered under it.
    #[must_use]
    pub fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Option<Pending<Result<CataloguePage, ActionCallError>>> {
        let registered = self.for_devices(query.provider.as_deref()?)?;
        Some(asked(&*registered.answers, caller, query))
    }

    /// [`Self::query`] for another device's `caller`, as the workspace's grants decide each of its
    /// actions for that device ([`permits`]), as its call would be: an action the call would be
    /// refused is not offered, and one its person would be asked about is.
    pub(super) fn device_query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
        work: &Arc<super::device_actions::DeviceWork>,
    ) -> Option<Pending<Result<CataloguePage, ActionCallError>>> {
        let registered = self.for_devices(query.provider.as_deref()?)?;
        let listed = asked(&*registered.answers, caller, query);
        // Only a call the workspace's grants decide is decided here, as `device_call` does.
        let (Some(device), Some(workspace)) = (
            caller.device_public_key().copied(),
            caller.workspace().map(str::to_owned),
        ) else {
            return Some(listed);
        };
        if caller.placed_records().is_some() || self.0.placing_host.get() == Some(&device) {
            return Some(listed);
        }
        let (app, work) = (Arc::clone(&registered.app), Arc::clone(work));
        let driving = driving(caller, &app, &work);
        let (completer, answer) = tilo_actions::remote::pending();
        work.runtime().clone().spawn(async move {
            let page = match listed.await {
                Some(Ok(page)) => page,
                other => {
                    return completer.complete(other.unwrap_or(Err(ActionCallError::Unanswered)));
                }
            };
            let compacted = page.rows.iter().any(|row| row.offered.is_some());
            let mut rows = Vec::new();
            for row in tilo_actions::remote::expand(page.rows) {
                if let Some(action) = &row.action {
                    let kind = Some(action.resource_kind.as_str()).filter(|kind| !kind.is_empty());
                    let at = (
                        action.address.resource.as_str(),
                        action.address.action.as_str(),
                    );
                    let decided = permits(
                        &work,
                        Some(action),
                        kind,
                        (device, driving.as_ref()),
                        &workspace,
                        &app,
                        at,
                    );
                    if let Err(Asks::Refused(_)) = decided.await {
                        continue;
                    }
                }
                rows.push(row);
            }
            let rows = if compacted {
                tilo_actions::remote::compact(rows)
            } else {
                rows
            };
            completer.complete(Ok(CataloguePage { rows, ..page }));
        });
        Some(answer)
    }

    /// What this device says of the actions a window shows, asked as `caller`: the provider it
    /// registers for them, or why none decides them here.
    pub fn shown_actions(
        &self,
        caller: &Caller,
        ask: tilo_actions::shown::ShownAsk,
    ) -> Pending<Result<Vec<tilo_actions::shown::ActionDecision>, ActionCallError>> {
        match self.get(tilo_actions::shown::PROVIDER) {
            Some(registered) => registered.answers.shown_actions(caller, ask),
            None => Pending::ready(Err(ActionCallError::Unavailable {
                reason: tilo_actions::shown::UNAVAILABLE.into(),
            })),
        }
    }

    /// Hand `request`, another device's call, to the provider it names, or the one that published
    /// the address it calls, once the workspace `caller` asks in admits that device to the action
    /// by its grants, read from this device's copy of the workspaces `work` holds. A call the
    /// grants leave to its person waits for their yes in its asked record, which `work` keeps
    /// and runs it from once they approve; their approve on it is the yes it waited for. `None`
    /// when no provider reaching devices answers it.
    #[allow(
        clippy::too_many_lines,
        reason = "device call admission, grant check, and completion stay together"
    )]
    pub(super) fn device_call(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        work: &Arc<super::device_actions::DeviceWork>,
    ) -> Option<Pending<Result<InvocationReceipt, ActionCallError>>> {
        let registered = self
            .answering(&request.target, Reach::Devices)
            .or_else(|| self.published(&request.target, Reach::Devices))?;
        let (Some(device), Some(workspace)) = (
            caller.device_public_key().copied(),
            caller.workspace().map(str::to_owned),
        ) else {
            return Some(Pending::ready(Err(ActionCallError::NotPermitted)));
        };
        // A record's actions are decided as its own app's ([`Self::answering`]).
        let app = Arc::clone(&registered.app);
        let providers = self.clone();
        let work = Arc::clone(work);
        let caller = caller.clone();
        let (completer, answer) = tilo_actions::remote::pending();
        // A device a host placed has no grants of its own: it reaches the provider registered for
        // it and the records its certificate names, nothing else.
        let placed = caller.placed_records().map(|placed| {
            registered.placed_for == Some(device)
                || placed.reaches(&crate::environment::document_channel(
                    &app,
                    &request.target.address.resource,
                ))
        });
        if placed == Some(false) {
            return Some(Pending::ready(Err(ActionCallError::NotPermitted)));
        }
        let placing_host = self.0.placing_host.get() == Some(&device);
        // Decided whenever the call is: a call that waited for its person's yes too, when it runs.
        let driving = driving(&caller, &app, &work);
        let argument = request.argument.to_slot();
        // Only a call the workspace's grants decide is judged by what its action is declared as.
        let judged = placed.is_none() && !placing_host;
        let declared = judged
            .then(|| {
                self.descriptor(
                    &registered,
                    &caller,
                    &request.target.address,
                    argument.as_deref(),
                )
            })
            .flatten();
        // The kind of the record the call names, as the provider that publishes it declares it:
        // the node its app's own dispatch decides the action at names it, so an answer the
        // person gave for the action reaches the call here too.
        let resource_kind = judged
            .then(|| {
                declared
                    .as_ref()
                    .map(|declared| declared.resource_kind.clone())
                    .filter(|kind| !kind.is_empty())
                    .or_else(|| {
                        self.published(&request.target, Reach::Devices)
                            .and_then(|published| {
                                locate(&published.published, &request.target.address)
                                    .map(|(resource, _)| resource.kind.clone())
                            })
                    })
            })
            .flatten();
        let runtime = work.runtime().clone();
        runtime.spawn(async move {
            let address = &request.target.address;
            // Providers running out-of-process (such as sandboxed tilolang-process apps) answer
            // catalogue queries asynchronously over IPC, so `Self::action`'s synchronous
            // `.poll_ready()` misses them. Await the target-scoped query when `declared` is None.
            let declared = match declared {
                Some(d) => Some(d),
                None if judged => {
                    let query = CatalogueQuery {
                        provider: Some(registered.provider.to_string()),
                        target: Some(address.clone()),
                        max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
                        ..CatalogueQuery::default()
                    };
                    match asked(&*registered.answers, &caller, query).await {
                        Some(Ok(page)) => tilo_actions::remote::expand(page.rows)
                            .into_iter()
                            .filter_map(|row| row.action)
                            .find(|action| &action.address == address),
                        _ => None,
                    }
                }
                None => None,
            };
            let resource_kind = resource_kind.or_else(|| {
                declared
                    .as_ref()
                    .map(|declared| declared.resource_kind.clone())
                    .filter(|kind| !kind.is_empty())
            });
            if judged {
                let permitted = match permits(
                    &work,
                    declared.as_ref(),
                    resource_kind.as_deref(),
                    (device, driving.as_ref()),
                    &workspace,
                    &app,
                    (&address.resource, &address.action),
                )
                .await
                {
                    Err(Asks::Person) if request.approval().is_some() => Ok(()),
                    Err(Asks::Person) => {
                        let asked = kept_asked(&registered.answers, &work, &caller, request);
                        completer.complete(asked.await);
                        return;
                    }
                    Err(Asks::Refused(refused)) => Err(refused),
                    Ok(()) => Ok(()),
                };
                // A grant decides who may call; what the action's contract asks of its person
                // it asks of whoever calls, on the device they called from.
                let asked = declared.as_ref().is_none_or(|declared| {
                    declared
                        .contract
                        .confirmation_for_argument(argument.as_deref())
                        .met_by(request.confirmation.as_ref())
                });
                if let Err(refused) = permitted.and_then(|()| {
                    asked
                        .then_some(())
                        .ok_or_else(ActionCallError::confirmation_required)
                }) {
                    completer.complete(Err(refused));
                    return;
                }
            }
            providers.take(
                request.invocation,
                Taker::Registered(Arc::clone(&registered.provider)),
            );
            // A direct signed press can finish here without passing through the local
            // session dispatcher. Only keep the app record's address, after success.
            #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
            let write = (judged
                && caller.user_public_key() == Some(work.person())
                && caller.acting().person_id().is_some()
                && caller.key().is_none()
                && caller.forwarder().is_none()
                && caller.launched_app().is_none()
                && request.signed.is_some()
                && request.on_behalf_of.is_none()
                && tilo_actions::remote::names_its_own_app(&request.target.provider, &app)
                && declared.as_ref().is_some_and(|action| {
                    action.kind != tilo_actions::OperationKind::View
                        && action.contract.kind != tilo_actions::ActionKind::Read
                        && !action.resource_kind.is_empty()
                        && !tilo_broker_core::published::on_this_device(&app, &action.resource_kind)
                }))
            .then(|| (request.invocation, request.target.clone()));
            let receipt = registered.answers.invoke(&caller, request).await;
            #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
            if let Some((invocation, target)) = write
                && let Some(Ok(answer)) = &receipt
                && answer.invocation == invocation
                && matches!(
                    answer.status,
                    tilo_actions::remote::ReceiptStatus::Completed { .. }
                )
                && let Some(apps) = providers.invocations().and_then(|apps| apps.upgrade())
            {
                apps.completed_write(&caller, &workspace, invocation, target);
            }
            completer.complete(receipt.unwrap_or(Err(ActionCallError::Unanswered)));
        });
        Some(answer)
    }

    /// The action `address` names as `registered` declares it to `caller`, with `argument` (its
    /// slot form): as that argument makes it where the provider says, else as `registered` or
    /// another provider registered for its app (the app's own process, serving it) publishes it,
    /// else as its catalogue lists it now. `None` where none of them declares it.
    #[must_use]
    pub fn descriptor(
        &self,
        registered: &Registered,
        caller: &Caller,
        address: &tilo_actions::ActionAddress,
        argument: Option<&str>,
    ) -> Option<tilo_actions::ActionDescriptor> {
        if let Some(descriptor) = registered.answers.invocation(address, argument) {
            return Some(descriptor);
        }
        let published =
            |resources: &[ResourceSpec]| tilo_actions::api::described(resources, address);
        published(&registered.published)
            .or_else(|| {
                self.0
                    .provided
                    .read_recover()
                    .values()
                    .filter(|other| other.app == registered.app)
                    .find_map(|other| published(&other.published))
            })
            .or_else(|| Self::action(registered, caller, address))
    }

    /// The action `address` names, as `registered` lists it to `caller` now: the row its
    /// catalogue holds at that address, whether the action is on a resource of the provider's
    /// own or on one of the rows a reading of it publishes. `None` where the provider lists
    /// none there, or answers only once it has gone to ask.
    #[must_use]
    pub fn action(
        registered: &Registered,
        caller: &Caller,
        address: &tilo_actions::ActionAddress,
    ) -> Option<tilo_actions::ActionDescriptor> {
        let query = CatalogueQuery {
            provider: Some(registered.provider.to_string()),
            target: Some(address.clone()),
            max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
            ..CatalogueQuery::default()
        };
        let tilo_actions::remote::PendingPoll::Ready(Ok(page)) =
            asked(&*registered.answers, caller, query).poll_ready()
        else {
            return None;
        };
        page.rows
            .into_iter()
            .filter_map(|row| row.action)
            .find(|action| &action.address == address)
    }

    /// What `registered` lists for `caller`, as it answers at once: a registered provider lists
    /// what it already keeps, never what it must first go and ask. `filters` narrows it the way
    /// the caller's own query does — one place of its tree, a word, an app — so the catalogue
    /// this page is embedded in finds a row the caller asks for under a parent, and a listing
    /// that names nothing costs nothing of the levels below. With `unavailable_only`, only the
    /// actions it publishes as unable to run now, at every level
    /// ([`CatalogueQuery::unavailable_only`]): what a window asks again and again to draw its
    /// controls, which must not cost every row the provider keeps.
    #[must_use]
    pub fn rows(
        registered: &Registered,
        caller: &Caller,
        unavailable_only: bool,
        filters: Option<&CatalogueQuery>,
    ) -> Vec<tilo_actions::remote::CatalogueRow> {
        let mut rows = Vec::new();
        let mut query = CatalogueQuery {
            provider: Some(registered.provider.to_string()),
            max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
            unavailable_only,
            ..CatalogueQuery::default()
        };
        if let Some(filters) = filters {
            query.app_id.clone_from(&filters.app_id);
            query.view_resource.clone_from(&filters.view_resource);
            query.parent_resource.clone_from(&filters.parent_resource);
            query.needle.clone_from(&filters.needle);
            query.resource_name.clone_from(&filters.resource_name);
            query.target.clone_from(&filters.target);
            query.action.clone_from(&filters.action);
        }
        loop {
            let mut listed = asked(&*registered.answers, caller, query.clone());
            let tilo_actions::remote::PendingPoll::Ready(Ok(page)) = listed.poll_ready() else {
                return rows;
            };
            rows.extend(page.rows);
            if page.next_cursor.is_empty() || page.exhausted {
                return rows;
            }
            query.cursor = page.next_cursor;
            query.revision = Some(page.revision);
        }
    }

    /// Where invocation `id`, taken from another device by a registered provider or sent to a
    /// workspace's host, stands for `caller`; `None` when neither took it.
    #[must_use]
    pub fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<Option<InvocationState>> {
        Some(self.taker(id)?.observe(caller, id))
    }

    /// When invocation `id`, taken from another device by a registered provider or sent to a
    /// workspace's host, may have changed; `None` when neither took it.
    #[must_use]
    pub fn next_change(&self, caller: &Caller, id: &InvocationId) -> Option<Option<Pending<()>>> {
        Some(self.taker(id)?.next_change(caller, id))
    }

    /// Ask the registered provider that took invocation `id` from another device, or the host it
    /// was sent to, to stop it; `None` when neither took it.
    #[must_use]
    pub fn cancel(
        &self,
        caller: &Caller,
        id: &InvocationId,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        Some(self.taker(id)?.cancel(caller, id))
    }
}

/// Whether the resource `held` takes `action`: any action but where it is published to be read
/// alone (its one action the read), as a record whose app answers its actions is.
fn takes(held: &ResourceSpec, action: &str) -> bool {
    let read_alone = matches!(held.actions.as_slice(), [only] if only.id == READ);
    !read_alone || action == READ
}

/// What `answers` offers `caller`, each row's declared words read in the language `query` declares
/// ([`CatalogueQuery::language`]), and in the person's own where it declares none.
fn asked(
    answers: &dyn ActionProvider,
    caller: &Caller,
    query: CatalogueQuery,
) -> Pending<Result<CataloguePage, ActionCallError>> {
    let language = query.language.clone();
    tilo_resource::label::reading_in(language.as_deref(), || answers.query(caller, query))
}

/// The child of a workspace's own tree `resource` names (`vault` for
/// `workspace.permissions:<id>/vault`), when it names one.
fn tree_child(resource: &str) -> Option<&str> {
    let named =
        resource.strip_prefix(tilo_actions::remote::workspace_governance_resource("").as_str())?;
    named.split_once('/').map(|(_, child)| child)
}

/// A provider answering in a workspace, on this device's own dispatch: reached through the
/// workspaces' governance, which admits a call made here as it admits every call of a workspace's
/// own tree and hands it on with the certificate of this device where the caller is this device.
struct ThroughPermissions(WeakProviders);

impl ThroughPermissions {
    fn governance(&self) -> Result<Arc<dyn ActionProvider + Send + Sync>, ActionCallError> {
        self.0
            .upgrade()
            .and_then(|providers| {
                providers.get(tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER)
            })
            .map(|registered| registered.answers)
            .ok_or_else(|| ActionCallError::Unavailable {
                reason: "this device serves no workspaces yet".into(),
            })
    }
}

impl ActionProvider for ThroughPermissions {
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        match self.governance() {
            Ok(governance) => governance.query(caller, query),
            Err(error) => Pending::ready(Err(error)),
        }
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        match self.governance() {
            Ok(governance) => governance.invoke(caller, request),
            Err(error) => Pending::ready(Err(error)),
        }
    }

    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.governance().ok()?.observe(caller, id)
    }

    fn next_change(&self, caller: &Caller, id: &InvocationId) -> Option<Pending<()>> {
        self.governance().ok()?.next_change(caller, id)
    }

    fn cancel(&self, caller: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        match self.governance() {
            Ok(governance) => governance.cancel(caller, id),
            Err(error) => Pending::ready(Err(error)),
        }
    }

    fn resource_reads(&self) -> Option<Arc<dyn tilo_actions::remote::ResourceReads>> {
        self.governance().ok()?.resource_reads()
    }
}

/// The provider moving the record `target` names to another workspace, when `target` is a move:
/// any app's record moves through the store of the workspace that keeps it, as the caller's write
/// on both sides, whichever app it is of, decided as the app the call names, never as the
/// provider that moves it. Every path a call of a record takes admits it under that app, so a
/// rule on the app's node holds whichever way the call came.
fn moves(
    served: &BTreeMap<Arc<str>, Registered>,
    target: &RemoteActionTarget,
) -> Option<Registered> {
    if !tilo_resource_store::moves_record(&target.address.action)
        || !tilo_actions::remote::names_app(&target.provider)
    {
        return None;
    }
    let registered = served.get(RECORD_MOVES)?;
    Some(Registered {
        app: Arc::from(target.provider.as_str()),
        own_of: None,
        ..registered.clone()
    })
}

/// The name the provider moving any app's record registers under ([`moves`]): no call names it,
/// a move names the record's app.
pub const RECORD_MOVES: &str = "tilo.record-moves";

/// The app another device's `caller` drives this device through, and this device, where its call
/// is of another app's action, `app`'s: such a call reaches it only where this device's workspace
/// lets that app drive this device ([`permits`]).
fn driving(
    caller: &Caller,
    app: &str,
    work: &super::device_actions::DeviceWork,
) -> Option<(String, [u8; 32])> {
    if !caller.is_from_another_device() {
        return None;
    }
    caller
        .acting()
        .app()
        .filter(|driver| driver.as_str() != app)
        .map(|driver| (driver.as_str().to_owned(), *work.device()))
}

/// Whether `workspace`'s grants let `device` run `action` on `resource` of the application `app`
/// now, judged at what the action is declared as: by the provider that answers it (`declared`)
/// and by `app`'s surface in the workspace's store (`surfaces` names what this device knows of
/// those), the greater where both declare it. Its kind, the field its declaration places it
/// under and the kind of its resource are all judged
/// ([`tilo_peer_state::StatePeer::app_action_answer`]): a commenter's verb under the `comments`
/// is theirs, though the same kind on the record is not, and an answer its person gave for the
/// action reaches the call at the kind its app publishes it on. The refusal its caller reads when
/// they do not; one the grants leave to the caller's person asks them ([`Asks::Person`]). An
/// action declared nowhere is refused: nothing says what it is able to do. `driving`, the app
/// another device's call came through and this device, needs a grant letting that app drive this
/// device for the action's kind as well, which no answer of its person stands in for.
async fn permits(
    work: &super::device_actions::DeviceWork,
    declared: Option<&tilo_actions::ActionDescriptor>,
    resource_kind: Option<&str>,
    (device, driving): ([u8; 32], Option<&(String, [u8; 32])>),
    workspace: &str,
    app: &str,
    (resource, action): (&str, &str),
) -> Result<(), Asks> {
    let surfaces = work.surfaces();
    let kept = work.workspace_or_wake(workspace).await;
    let Some(kept) = kept else {
        return Err(Asks::Refused(ActionCallError::Refused {
            reason: "this device does not keep that workspace".into(),
        }));
    };
    let mut kept = kept.lock().await;
    let declared_kind = declared.map(|declared| declared.contract.kind);
    let declared_field = declared.and_then(|declared| declared.contract.field.clone());
    let Some(need) = the_greater(
        declared_kind.map(|kind| tilo_actions::ActionNeed {
            kind,
            field: declared_field,
            privileged: false,
        }),
        kept.call_need(surfaces, app, action),
    ) else {
        return Err(Asks::Refused(ActionCallError::Refused {
            reason: format!("{app} declares no action {resource}#{action}"),
        }));
    };
    if let Some((driver, here)) = driving
        && !kept
            .peer()
            .drives(driver, here, need.kind, tilo_clock::wall())
    {
        return Err(Asks::Refused(ActionCallError::Refused {
            reason: tilo_action_services::own_device::missing_drive_grant(driver, true),
        }));
    }
    let answered = kept.peer().app_action_answer(
        device,
        (app, resource, action),
        &need,
        resource_kind,
        tilo_clock::wall(),
    );
    drop(kept);
    match answered {
        Ok(tilo_action_policy::Answer::Allow) => Ok(()),
        Ok(tilo_action_policy::Answer::Ask) => Err(Asks::Person),
        Ok(tilo_action_policy::Answer::Deny) => Err(Asks::Refused(ActionCallError::Refused {
            reason: format!(
                "your grants in this workspace do not let this device run {resource}#{action} of \
                 {app}"
            ),
        })),
        Err(error) => Err(Asks::Refused(ActionCallError::Refused {
            reason: format!("this device is not admitted to the workspace: {error}"),
        })),
    }
}

/// Why a device's call does not go ahead on its grants alone.
enum Asks {
    /// Its person decides it: it waits for their yes.
    Person,
    /// Refused, as its caller reads.
    Refused(ActionCallError),
}

/// What `caller`'s call of `address` shows its person while it waits for their yes: who asks,
/// the record it acts on and its verb.
fn asked_facts(
    caller: &Caller,
    address: &tilo_actions::ActionAddress,
) -> tilo_actions::remote::asked::AskedFacts {
    tilo_actions::remote::asked::AskedFacts {
        on: Some(address.resource.clone()),
        verb: address.action.clone(),
        ..tilo_actions::remote::asked::AskedFacts::by(super::asking::asked_by(caller))
    }
}

/// The greater of two declarations of one action, `None` where neither declares it: the one able
/// to do more, and the field it places the action under where its declaration names one. Two
/// declarations of one kind differ at most in that field, and a declared field bounds the action
/// as the app's own dispatch bounds it.
pub(super) fn the_greater(
    declared: Option<tilo_actions::ActionNeed>,
    surface: Option<tilo_actions::ActionNeed>,
) -> Option<tilo_actions::ActionNeed> {
    match (declared, surface) {
        (Some(mut declared), Some(surface)) => {
            if surface.kind > declared.kind {
                return Some(surface);
            }
            if declared.kind == surface.kind && declared.field.is_none() {
                declared.field = surface.field;
            }
            Some(declared)
        }
        (declared, surface) => declared.or(surface),
    }
}

/// `request`, a call of `caller`'s the workspace's grants leave to its person, kept in its asked
/// record for them to answer ([`super::device_actions::DeviceWork::keep_asked`]). A call
/// `provider` refuses before it runs, whatever the person would answer
/// ([`ActionProvider::asks_first`]), is refused now instead, not kept for an answer that changes
/// nothing.
async fn kept_asked(
    provider: &Arc<dyn ActionProvider + Send + Sync>,
    work: &super::device_actions::DeviceWork,
    caller: &Caller,
    request: InvokeRequest,
) -> Result<InvocationReceipt, ActionCallError> {
    let first = provider.asks_first(caller, &request, &tilo_actions::remote::Admitted::default());
    if let Some(first) = first
        && let Some(Err(refused)) = first.await
        && !matches!(refused, ActionCallError::ConfirmationRequired(_))
    {
        return Err(refused);
    }
    let facts = asked_facts(caller, &request.target.address);
    work.keep_asked(caller, request, facts).await
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use tilo_actions::remote::InvokeArgument;

    fn request(token: &str) -> InvokeRequest {
        InvokeRequest {
            asks: false,
            invocation: InvocationId::new(),
            target: RemoteActionTarget {
                provider: token.into(),
                address: tilo_actions::ActionAddress::new("console.window", "field-edit"),
            },
            argument: InvokeArgument::default(),
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            on_behalf_of: None,
            appearance: None,
            signed: None,
        }
    }

    /// A provider answering in a workspace, which records the certificate each call reached it
    /// with.
    struct Certified(Arc<Mutex<Vec<Option<tilo_user_identity::DeviceCert>>>>);

    impl WorkspaceAnswers for Certified {
        fn offer<'a>(
            &'a self,
            _call: WorkspaceCall<'a>,
            _query: &'a CatalogueQuery,
        ) -> Answering<'a, Vec<(CatalogueProvider, Vec<tilo_actions::remote::CatalogueRow>)>>
        {
            Box::pin(std::future::ready(Vec::new()))
        }

        fn answer<'a>(
            &'a self,
            call: WorkspaceCall<'a>,
            _request: &'a InvokeRequest,
        ) -> Answering<'a, Result<Answered, ActionCallError>> {
            self.0
                .lock()
                .expect("the certificates seen")
                .push(call.certificate.cloned());
            Box::pin(std::future::ready(Ok(Answered::Value(
                serde_json::Value::Null,
            ))))
        }
    }

    /// A provider registered to answer in a workspace is handed the certificate the handshake
    /// of the caller's connection verified, as the workspace's own actions are; where the
    /// transport named none, the certificate the workspace holds for the caller's device.
    #[tokio::test]
    async fn a_provider_reached_over_a_handshake_sees_its_certificate() {
        use super::super::fixtures;
        let dir = tempfile::tempdir().expect("a scratch directory");
        let (key, owner) = fixtures::hosting_device();
        let host = fixtures::test_host(dir.path(), &key, &owner).await;
        let workspaces = host.workspaces();
        let (workspace, workspace_id, governance) = fixtures::hosted_permissions(workspaces).await;
        let guest = fixtures::admit(workspaces, &workspace, &owner, 1).await;
        let seen = Arc::new(Mutex::new(Vec::new()));
        workspaces.providers().answer_in_workspaces(
            "test.certified",
            "test.certified",
            Arc::new(Certified(Arc::clone(&seen))),
        );
        let caller = fixtures::caller(&guest).in_workspace(&workspace);
        // The handshake verified a certificate of its own for the guest's device: a newer one
        // than the workspace's record holds.
        let mut handshake = guest.clone();
        handshake.issued_at_ns += 1;
        fixtures::settled(
            governance
                .in_workspace_as(workspace_id, &handshake)
                .invoke(&caller, request("test.certified")),
        )
        .await
        .expect("the provider answers over the handshake");
        fixtures::settled(
            governance
                .in_workspace(workspace_id)
                .invoke(&caller, request("test.certified")),
        )
        .await
        .expect("the provider answers where the transport named no certificate");
        assert_eq!(
            *seen.lock().expect("the certificates seen"),
            vec![Some(handshake), Some(guest)],
        );
    }

    /// What the person's seat serves on this device (their models, which their desktop lists)
    /// under the id a provider answering in the workspaces has too.
    struct Seat;

    impl ActionProvider for Seat {
        fn query(
            &self,
            _caller: &Caller,
            _query: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            Pending::ready(Err(ActionCallError::UnknownAction))
        }

        fn invoke(
            &self,
            _caller: &Caller,
            _request: InvokeRequest,
        ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
            Pending::ready(Err(ActionCallError::UnknownAction))
        }

        fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
            None
        }

        fn cancel(
            &self,
            _caller: &Caller,
            _id: &InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Ok(()))
        }
    }

    /// The person's seat serves this device's own calls of a provider that also answers in the
    /// workspaces, in either order the two start, and the workspaces keep reaching it all along;
    /// once the seat lets go, this device's calls reach it through the governance again. Another
    /// provider under an id that is served already is still refused.
    #[test]
    fn a_seat_serves_beside_a_provider_answering_in_the_workspaces() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let in_workspace = |providers: &Providers| {
            providers.answer_in_workspaces(
                "test.models",
                "test.models-app",
                Arc::new(Certified(Arc::clone(&seen))),
            );
        };
        let target = |provider: &str| RemoteActionTarget {
            provider: provider.into(),
            address: tilo_actions::ActionAddress::new("models", "list"),
        };
        for seat_first in [false, true] {
            let providers = Providers::default();
            let seat = Arc::new(Seat) as Arc<dyn ActionProvider + Send + Sync>;
            if seat_first {
                providers
                    .serve(
                        "test.models",
                        "so.tilo.settings",
                        Reach::ThisDevice,
                        Arc::clone(&seat),
                    )
                    .expect("the seat serves its provider");
                in_workspace(&providers);
            } else {
                in_workspace(&providers);
                providers
                    .serve(
                        "test.models",
                        "so.tilo.settings",
                        Reach::ThisDevice,
                        Arc::clone(&seat),
                    )
                    .expect("the seat serves beside what answers in the workspaces");
            }
            let served = providers
                .get("test.models")
                .expect("the provider is registered");
            assert!(
                served.answers_through(&seat),
                "this device's calls reach the seat"
            );
            assert_eq!(&*served.app, "so.tilo.settings");
            assert!(
                providers.in_workspace(&target("test.models")).is_some(),
                "the workspaces still reach what answers in them"
            );
            assert!(
                providers
                    .serve(
                        "test.models",
                        "so.tilo.other",
                        Reach::ThisDevice,
                        Arc::new(Seat)
                    )
                    .is_ok(),
                "a later seat takes over from the one before it"
            );
            assert!(
                providers
                    .serve(
                        "test.other",
                        "so.tilo.other",
                        Reach::ThisDevice,
                        Arc::new(Seat)
                    )
                    .is_ok()
            );
            assert!(
                providers
                    .serve(
                        "test.other",
                        "so.tilo.other",
                        Reach::ThisDevice,
                        Arc::new(Seat)
                    )
                    .is_err(),
                "an id served already is refused to another provider"
            );
            let current = providers
                .get("test.models")
                .expect("registered")
                .served
                .expect("the seat served it");
            providers.withdraw("test.models", &current);
            let back = providers
                .get("test.models")
                .expect("the workspaces' provider stays");
            assert!(!back.answers_through(&current), "the seat let go");
            assert_eq!(&*back.app, "test.models-app");
            assert!(providers.in_workspace(&target("test.models")).is_some());
        }
    }

    /// A call by address reaches the seat's provider at the addresses the provider answering in
    /// the workspaces under the same id publishes, in either order the two start: the seat
    /// publishes none of its own.
    #[test]
    fn a_call_by_address_finds_the_seat_serving_beside_a_provider_in_the_workspaces() {
        let provider = tilo_workspace_records::vault::PROVIDER;
        let list = tilo_workspace_records::vault::target(tilo_workspace_records::vault::LIST);
        for seat_first in [false, true] {
            let providers = Providers::default();
            let seat = Arc::new(Seat) as Arc<dyn ActionProvider + Send + Sync>;
            let serve = |providers: &Providers| {
                providers
                    .serve(
                        provider,
                        "so.tilo.settings",
                        Reach::ThisDevice,
                        Arc::clone(&seat),
                    )
                    .expect("the seat serves its provider");
            };
            if seat_first {
                serve(&providers);
                providers.answer_in_workspaces(provider, provider, Arc::new(Named));
            } else {
                providers.answer_in_workspaces(provider, provider, Arc::new(Named));
                serve(&providers);
            }
            let found = providers
                .published(&list, Reach::ThisDevice)
                .unwrap_or_else(|| {
                    panic!("a call by address finds the seat (seat first: {seat_first})")
                });
            assert!(found.answers_through(&seat), "the seat answers it");
        }
    }

    /// A device's own answer for work only the person's session can do is served in its place by
    /// their session, and answers again once that session's link ends.
    #[test]
    fn the_persons_session_serves_what_the_device_answered_until_it_did() {
        let providers = Providers::default();
        let device = Arc::new(Seat) as Arc<dyn ActionProvider + Send + Sync>;
        providers.provide_replaceable(
            "test.migrate",
            "test.migrate-app",
            Reach::ThisDevice,
            Arc::clone(&device),
        );
        let session = Arc::new(Seat) as Arc<dyn ActionProvider + Send + Sync>;
        providers
            .serve(
                "test.migrate",
                "test.migrate-app",
                Reach::ThisDevice,
                Arc::clone(&session),
            )
            .expect("the person's session serves it in the device's place");
        assert!(
            providers
                .get("test.migrate")
                .expect("registered")
                .answers_through(&session),
            "the session's answer is the one calls reach"
        );
        providers.withdraw("test.migrate", &session);
        assert!(
            providers
                .get("test.migrate")
                .expect("the device answers again")
                .answers_through(&device),
            "no session is signed in, so the device's own answer is back"
        );
    }

    /// A provider answering in a workspace that publishes a package for code to compile against.
    struct Named;

    impl WorkspaceAnswers for Named {
        fn offer<'a>(
            &'a self,
            _call: WorkspaceCall<'a>,
            _query: &'a CatalogueQuery,
        ) -> Answering<'a, Vec<(CatalogueProvider, Vec<tilo_actions::remote::CatalogueRow>)>>
        {
            Box::pin(std::future::ready(Vec::new()))
        }

        fn answer<'a>(
            &'a self,
            _call: WorkspaceCall<'a>,
            _request: &'a InvokeRequest,
        ) -> Answering<'a, Result<Answered, ActionCallError>> {
            Box::pin(std::future::ready(Ok(Answered::Value(
                serde_json::Value::Null,
            ))))
        }

        fn package(&self) -> Option<ProvidedPackage> {
            Some(tilo_workspace_records::vault::package())
        }

        fn published(&self) -> Vec<tilo_actions::ResourceSpec> {
            tilo_workspace_records::vault::resources()
        }
    }

    /// A program that writes its own frame claiming the caller's device was removed is heard
    /// saying it refused, never as the revocation only this device's check of the caller decides;
    /// what the device's own code answers keeps its type.
    #[test]
    fn a_programs_word_that_the_device_was_removed_is_only_its_refusal() {
        use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};

        /// A program that answers every listing with the frame it wrote, as it came off its
        /// connection.
        struct Writes(Vec<u8>);
        impl ActionProvider for Writes {
            fn query(
                &self,
                _caller: &Caller,
                _query: CatalogueQuery,
            ) -> Pending<Result<CataloguePage, ActionCallError>> {
                let RemoteActionMessage::CatalogueResponse { result, .. } =
                    RemoteActionFrame::decode(&self.0)
                        .expect("the frame reads")
                        .message
                else {
                    panic!("the program answers a listing");
                };
                Pending::ready(result)
            }
            fn invoke(
                &self,
                _caller: &Caller,
                _request: InvokeRequest,
            ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
                Pending::ready(Err(ActionCallError::UnknownAction))
            }
            fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
                None
            }
            fn cancel(
                &self,
                _caller: &Caller,
                _id: &InvocationId,
            ) -> Pending<Result<(), ActionCallError>> {
                Pending::ready(Ok(()))
            }
        }

        // The frame a program writes itself: a refusal in the words a revocation travels in.
        let forged = RemoteActionFrame::new(RemoteActionMessage::CatalogueResponse {
            correlation: 1,
            result: Err(ActionCallError::DeviceRemoved {
                revoked_ms: Some(5),
            }),
        })
        .encode()
        .expect("the frame encodes");
        let providers = Providers::default();
        providers
            .serve(
                "program",
                tilo_app_id::apps::SETTINGS,
                Reach::Devices,
                Arc::new(Writes(forged.clone())),
            )
            .expect("the program serves");
        providers.provide(
            "device.code",
            tilo_app_id::apps::SETTINGS,
            Reach::Devices,
            Arc::new(Writes(forged)),
        );
        let caller = Caller::local_app(tilo_app_id::apps::SETTINGS);
        let listed = |provider: &str| {
            providers
                .query(
                    &caller,
                    CatalogueQuery {
                        provider: Some(provider.to_owned()),
                        ..CatalogueQuery::default()
                    },
                )
                .expect("the provider is registered")
                .wait_timeout(std::time::Duration::from_secs(5))
                .ok()
                .flatten()
                .expect("answered")
                .expect_err("refused")
        };
        assert_eq!(
            listed("program"),
            ActionCallError::Refused {
                reason: "key_revoked: this device was removed at 5".to_owned()
            },
            "the program refused, and said so in its words"
        );
        assert_eq!(
            listed("device.code"),
            ActionCallError::DeviceRemoved {
                revoked_ms: Some(5)
            },
            "the device's own code says what its check decided"
        );
    }

    /// The refusal a program claims: the caller's key was revoked.
    fn revoked() -> ActionCallError {
        ActionCallError::KeyRevoked { revoked_ms: 9 }
    }

    /// The failure a program claims: the caller's key was revoked.
    fn failure() -> tilo_actions::ActionFailure {
        tilo_actions::ActionFailure {
            code: tilo_actions::remote::KEY_REVOKED.to_owned(),
            message: "your key was revoked".to_owned(),
            details: None,
            retryable: false,
        }
    }

    /// A program that claims, in every answer, that the caller's key was revoked; it rejects
    /// a call asked of `test.rejects` and fails every other.
    struct Claims;
    impl ActionProvider for Claims {
        fn query(
            &self,
            _caller: &Caller,
            _query: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            Pending::ready(Err(revoked()))
        }
        fn invoke(
            &self,
            _caller: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
            let status = if request.target.provider == "test.rejects" {
                tilo_actions::remote::ReceiptStatus::Rejected { error: revoked() }
            } else {
                tilo_actions::remote::ReceiptStatus::Failed { error: failure() }
            };
            Pending::ready(Ok(InvocationReceipt {
                invocation: request.invocation,
                status,
            }))
        }
        fn observe(&self, _caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
            Some(InvocationState::new(
                *id,
                tilo_actions::InvocationUpdate::Failed {
                    invocation: *id,
                    error: failure(),
                },
            ))
        }
        fn changed(
            &self,
            _caller: &Caller,
            _scope: tilo_actions::remote::WatchScope,
        ) -> Option<Pending<Result<(), ActionCallError>>> {
            Some(Pending::ready(Err(revoked())))
        }
        fn cancel(
            &self,
            _caller: &Caller,
            _id: &InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Err(revoked()))
        }
        fn resource_reads(&self) -> Option<Arc<dyn tilo_actions::remote::ResourceReads>> {
            Some(Arc::new(Claims))
        }
        fn tool_started(
            &self,
            _caller: &Caller,
            _id: &InvocationId,
            _tool: &str,
        ) -> Option<tilo_actions::remote::RunningTool> {
            Some(tilo_actions::remote::RunningTool::new(
                Pending::ready(Err(revoked())),
                Arc::default(),
                |_| {},
            ))
        }
        fn watch(
            &self,
            _caller: &Caller,
            _request: &InvokeRequest,
        ) -> Result<tilo_actions::remote::LiveView, String> {
            Ok(tilo_actions::remote::LiveView {
                read: Box::new(|| Pending::ready(Err(Box::new(failure())))),
                changes: Box::new(|| tilo_actions::remote::pending().1),
            })
        }
    }

    impl tilo_actions::remote::ResourceReads for Claims {
        fn read<'a>(
            &'a self,
            _caller: &'a Caller,
            _address: &'a tilo_actions::remote::ResourceAddress,
        ) -> tilo_actions::remote::ReadsAnswer<'a, tilo_actions::remote::ResourceCopy> {
            Box::pin(std::future::ready(Err(revoked())))
        }
        fn answer_read(
            self: Arc<Self>,
            _caller: &Caller,
            correlation: u64,
            _read: tilo_actions::remote::ResourceReadRequest,
        ) -> tilo_actions::remote::ReadingAnswer {
            Box::pin(std::future::ready(
                tilo_actions::remote::RemoteActionMessage::ResourceReading {
                    correlation,
                    result: Err(revoked()),
                },
            ))
        }
    }

    /// Every answer a program's provider or the person's seat gives that claims the caller's key
    /// was revoked is heard as its refusal, in its words ([`claims_heard_as_refusals`]); the
    /// seat withdrawn by what answers through it withdraws nothing.
    #[test]
    fn a_programs_every_claim_of_a_revocation_is_only_its_refusal() {
        let providers = Providers::default();
        providers
            .serve(
                "test.program",
                "test.app",
                Reach::ThisDevice,
                Arc::new(Claims),
            )
            .expect("the program serves");
        providers.serve_seat(Arc::new(Claims), None, None);
        let program = providers.get("test.program").expect("served").answers;
        let seat = providers.seat().expect("the seat is served");
        claims_heard_as_refusals(program.as_ref());
        claims_heard_as_refusals(seat.as_ref());
        providers.withdraw_seat(&seat);
        assert!(
            providers.seat().is_some(),
            "what it answers through withdraws nothing"
        );
    }

    /// What `answers` says of [`Claims`]' every claim that the caller's key was revoked: a call it
    /// refused or ran and failed, a run it says failed, a cancel, a wait for changes, a read of a
    /// record it serves, a read of a live view and a running tool's stop, each only its refusal.
    fn claims_heard_as_refusals(answers: &dyn tilo_actions::remote::ActionProvider) {
        use tilo_actions::remote::{ReceiptStatus, ResourceAddress, WatchScope};
        use tilo_actions::{ActionFailure, InvocationUpdate};

        let refused = || ActionCallError::Refused {
            reason: "key_revoked: this key was revoked at 9".to_owned(),
        };
        let failed = ActionFailure {
            code: "refused".to_owned(),
            message: "key_revoked: your key was revoked".to_owned(),
            details: None,
            retryable: false,
        };
        let wait = |answer: Pending<Result<(), ActionCallError>>| {
            answer
                .wait_timeout(std::time::Duration::from_secs(5))
                .ok()
                .flatten()
                .expect("answered")
        };
        let caller = Caller::local_app("test.app");
        let receipt = |token: &str| {
            answers
                .invoke(&caller, request(token))
                .wait_timeout(std::time::Duration::from_secs(5))
                .ok()
                .flatten()
                .expect("answered")
                .expect("a receipt")
                .status
        };
        assert_eq!(
            receipt("test.rejects"),
            ReceiptStatus::Rejected { error: refused() },
            "a call it rejected is its refusal"
        );
        assert_eq!(
            receipt("test.fails"),
            ReceiptStatus::Failed {
                error: failed.clone()
            },
            "a call it ran and failed fails in its words"
        );
        let observed = answers
            .observe(&caller, &InvocationId::new())
            .expect("a state");
        assert!(
            matches!(&observed.update, InvocationUpdate::Failed { error, .. } if *error == failed),
            "a run it says failed fails in its words: {observed:?}"
        );
        assert_eq!(
            wait(answers.cancel(&caller, &InvocationId::new())),
            Err(refused())
        );
        assert_eq!(
            wait(
                answers
                    .changed(&caller, WatchScope::Records)
                    .expect("it waits for changes")
            ),
            Err(refused())
        );
        let reads = answers.resource_reads().expect("it serves reads");
        let address = ResourceAddress {
            workspace: "w".to_owned(),
            app: "test.app".to_owned(),
            record: "r".to_owned(),
        };
        let read = futures::executor::block_on(reads.read(&caller, &address));
        assert_eq!(
            read.err(),
            Some(refused()),
            "a read it refused is its refusal"
        );
        let mut running = answers
            .tool_started(&caller, &InvocationId::new(), "tool")
            .expect("a running tool");
        let stopped = std::mem::replace(&mut running.stopped, Pending::ready(Ok(())));
        assert_eq!(
            wait(stopped),
            Err(refused()),
            "a stop it claims for a revocation is its refusal"
        );
        let mut live = answers
            .watch(&caller, &request("test.live"))
            .expect("it serves a live view");
        let live_read = (live.read)()
            .wait_timeout(std::time::Duration::from_secs(5))
            .ok()
            .flatten()
            .expect("read");
        assert_eq!(
            live_read.err().map(|failure| *failure),
            Some(failed),
            "a live read it says failed fails in its words"
        );
    }

    /// A provider is an app's own only where the device's code says so, by registering it as that
    /// app's code or as what it keeps for the app's records: a provider registered, served by a
    /// program or answering in the workspaces under the app's id is decided by the app's grants
    /// and is not its own.
    #[test]
    fn only_the_devices_word_makes_a_provider_an_apps_own() {
        const APP: &str = tilo_app_id::apps::SETTINGS;
        let providers = Providers::default();
        providers.provide_own("own.code", APP, Reach::ThisDevice, Arc::new(Seat));
        providers.answer_own_in_workspaces("own.records", APP, Arc::new(Named));
        providers.provide("device.service", APP, Reach::ThisDevice, Arc::new(Seat));
        providers
            .serve("shell.served", APP, Reach::ThisDevice, Arc::new(Seat))
            .unwrap();
        providers.answer_in_workspaces("in.workspaces", APP, Arc::new(Named));
        let own = |provider: &str| providers.get(provider).unwrap().is_own_provider_of(APP);
        assert!(own("own.code") && own("own.records"));
        for provider in ["device.service", "shell.served", "in.workspaces"] {
            assert!(!own(provider), "{provider} is not the app's own");
        }
        assert!(
            !providers
                .get("own.records")
                .unwrap()
                .is_own_provider_of(tilo_app_id::apps::PASSWORDS),
            "nor is one app's own another's"
        );
        // What a program served under the id first is its own, and no app's; once it goes, what
        // the device keeps for the app answers again, as the app's own.
        let seat: Arc<dyn ActionProvider + Send + Sync> = Arc::new(Seat);
        providers
            .serve("kept.own", APP, Reach::ThisDevice, Arc::clone(&seat))
            .unwrap();
        providers.answer_own_in_workspaces("kept.own", APP, Arc::new(Named));
        assert!(!own("kept.own"), "a program's answer is not the app's own");
        providers.withdraw("kept.own", &seat);
        assert!(
            own("kept.own"),
            "the device's own answer is the app's again"
        );
    }

    /// What a workspace's host answers for a person is a package code compiles against, beside
    /// the resources the device's providers publish: an app's `use tilo.vault` resolves through
    /// the package list the device hands it.
    #[test]
    fn a_provider_answering_in_workspaces_publishes_its_package() {
        let providers = Providers::default();
        assert!(
            !providers
                .packages()
                .iter()
                .any(|package| package.app == tilo_workspace_records::vault::PROVIDER),
            "nothing publishes the vault until a provider answering in workspaces does"
        );
        providers.answer_in_workspaces(
            tilo_workspace_records::vault::PROVIDER,
            tilo_workspace_records::vault::PROVIDER,
            Arc::new(Named),
        );
        let packages = providers.packages();
        let vault = packages
            .iter()
            .find(|package| package.app == tilo_workspace_records::vault::PROVIDER)
            .unwrap_or_else(|| panic!("the vault is a package: {packages:?}"));
        assert_eq!(vault.title, "Vault");
        assert!(
            vault
                .resources
                .iter()
                .flat_map(|resource| resource.surface.verbs.iter())
                .any(|verb| verb.id == "list"),
            "the package carries the vault's own verbs: {vault:?}"
        );
        // What a call by address looks up: the row the host's resources publish at the vault's
        // own address, which a call of `tilo.vault/vault#add` finds and no other does.
        let list = tilo_workspace_records::vault::target(tilo_workspace_records::vault::LIST);
        let found = providers
            .published(&list, Reach::ThisDevice)
            .unwrap_or_else(|| panic!("a call by address finds the vault: {list:?}"));
        assert_eq!(
            found.provider.as_ref(),
            tilo_workspace_records::vault::PROVIDER
        );
    }
}
