//! What a device that keeps a person's root runs at it: the calls kept for it
//! ([`AT_ROOT`]) by their other devices, their agents and the hosts of their workspaces.
//!
//! A call only the person's root signs, asked where no root of theirs is kept, waits as its asked
//! record in the workspace it was asked in. A device that keeps the root takes the record in
//! ([`AskedStore::take_in`]) and asks the person there, once. On their approve the runner takes
//! the record before anything runs ([`AskedStore::take`]), so the approve is used once: a second
//! one finds it answered. It runs the call as the person and writes how it ended into the record
//! ([`AskedStore::settle_for`]), which whoever asked follows.
//!
//! The service runs one such call itself: what an agent whose grant reaches one workspace asks
//! a host's `workspace.create-own` for beyond it (a new workspace, under a name or labels, or
//! one of the person's to enter; [`kept_for_root`]). Every host keeps it so, the person's own
//! device that founds their workspaces among them, and the question names where the workspace
//! will live: the host that kept it. On the person's yes it is founded here, as the person and
//! with them as its owner, and placed at that host, only where the question named it. The agent
//! is let work in it only where the person picked that with their approve ([`LET_WORK`]). Every
//! other call is the host's own ([`RootKept`]): the daemon runs the device's root-only actions
//! through it.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Weak};

use serde_json::Value;
use tilo_actions::remote::asked::{
    AT_ROOT, AskedBy, AskedDispatch, AskedFacts, DEVICES_KIND, Fact, KeptAsk,
};
use tilo_actions::remote::{ActionCallError, Caller, InvokeArgument, InvokeRequest};
use tilo_actions::{ActionFailure, ActionOutput, InvocationId, InvocationUpdate};
use tilo_remote_actions::asked::{AskedStore, device_adding, device_may_add};
use tilo_server_protocol::workspaces::{
    CREATE_OWN_WORKSPACE, CREATE_WORKSPACE, CreatedWorkspace, HOST_ACTIONS_PROVIDER,
    HOST_WORKSPACES_RESOURCE, WorkspaceLabels, WorkspaceSummary,
};
use tilo_user_identity::DeviceCert;

use super::{WeakWorkspaces, Workspaces, servers};
use tilo_action_policy::roles::person_workspace_id;

/// What a make asks a device that keeps the person's root for, and may not: one of their
/// workspaces made or entered for a device that is no device of theirs.
pub const NOT_FOR_THIS_DEVICE: &str = "it does not make workspaces for this device";

/// The device that wrote `ask` into its workspace, where its signature over the call holds.
fn written_by(ask: &KeptAsk) -> Option<[u8; 32]> {
    let (device, signature) = ask.written_by.as_ref()?;
    let (mut key, mut signed) = ([0; 32], [0; 64]);
    hex::decode_to_slice(device, &mut key).ok()?;
    hex::decode_to_slice(signature, &mut signed).ok()?;
    let signature = ed25519_dalek::Signature::from_bytes(&signed);
    let verifying = ed25519_dalek::VerifyingKey::from_bytes(&key).ok()?;
    verifying
        .verify_strict(&ask.signed_bytes(), &signature)
        .ok()?;
    Some(key)
}

/// A call the host runs at the root, on its way to how it ended.
pub type RootRun = Pin<Box<dyn Future<Output = InvocationUpdate> + Send>>;

/// A certificate the person's root signs, on its way.
pub type Certifying = Pin<Box<dyn Future<Output = Result<Option<DeviceCert>, String>> + Send>>;

/// What the host that keeps the person's root does with it, beside what this service runs
/// itself: its own operations only that root signs, and the certificate that lets an agent's
/// key work in a workspace.
pub trait RootKept: Send + Sync {
    /// Whether `request` is one of the host's own operations only the person's root signs.
    fn runs(&self, request: &InvokeRequest) -> bool;

    /// Run `request`, which [`Self::runs`], as `caller`'s person with their root, to its end.
    fn run(&self, request: InvokeRequest, caller: Caller) -> RootRun;

    /// Certify the agent key `key` for `workspace` with `person`'s root, under `name`, as the
    /// agent `agent` there: its certificate, or `None` where the person revoked the key.
    fn certify_agent(
        &self,
        person: [u8; 32],
        key: [u8; 32],
        workspace: &str,
        agent: &str,
        name: &str,
    ) -> Certifying;

    /// `person`'s root signing that `device`, this host's, keeps it
    /// ([`tilo_user_identity::root_holder::root_holder_digest`]): `None` where it does not sign.
    fn mark(&self, person: [u8; 32], device: [u8; 32]) -> Option<[u8; 64]>;
}

/// What the person reads on the device that keeps their root before saying yes to making the
/// workspace `name` for their device `asking`.
#[must_use]
pub fn make_question(name: &str, asking: &str) -> AskedFacts {
    let mut args = tilo_history::FluentArgs::new();
    args.set("name", name.to_owned());
    args.set("device", asking.to_owned());
    AskedFacts {
        words: crate::i18n::message(None, "founding-create-question", &args),
        on: Some(name.to_owned()),
        effect: Some(tilo_action_types::ActionKind::Outside),
        ..AskedFacts::default()
    }
}

/// How a device that keeps the person's root takes in a make kept for it
/// ([`Workspaces::make_decides`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decided {
    /// The person is asked here, and it runs on their yes.
    Ask,
    /// It runs now: what the person's grants allow needs no yes.
    Run,
    /// It ends refused, for the reason given, and nobody is asked.
    Refuse(String),
}

/// The choice a make asked by an agent offers its person, by its place among the choices: let
/// the agent that asked work in the new workspace. Not picked, the agent gets no reach there.
pub const LET_WORK: usize = 0;

/// The words of [`LET_WORK`], for the agent `agent`.
#[must_use]
pub fn let_work(agent: &str) -> String {
    format!("Let {agent} work in it")
}

/// What the host asks the device holding the person's root to make or enter.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    /// The name of a new workspace.
    name: Option<String>,
    /// The workspace it names: one of the person's to enter, or the identity a new one takes.
    workspace: Option<String>,
    /// The labels a new workspace is kept under for the person's programs.
    labels: Option<WorkspaceLabels>,
}

impl Asked {
    /// A named create from a person's session reaches the same founder as
    /// create-own. Keep the signed action unchanged. Invitations and transfers
    /// are separate operations and must never be silently reduced to a make.
    pub(crate) fn of(request: &InvokeRequest) -> Option<Self> {
        let target = &request.target;
        if target.provider != HOST_ACTIONS_PROVIDER
            || target.address.resource != HOST_WORKSPACES_RESOURCE
            || !matches!(
                target.address.action.as_str(),
                CREATE_OWN_WORKSPACE | CREATE_WORKSPACE
            )
        {
            return None;
        }
        let InvokeArgument::Json(arguments) = &request.argument else {
            return None;
        };
        let text = |name: &str| {
            arguments
                .get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        if target.address.action == CREATE_WORKSPACE
            && (arguments.len() != 1 || text("name").is_none())
        {
            return None;
        }
        let labels = match arguments.get("labels") {
            None | Some(Value::Null) => None,
            Some(labels) => Some(serde_json::from_value(labels.clone()).ok()?),
        };
        Some(Self {
            name: text("name"),
            workspace: text("workspace"),
            labels,
        })
    }

    /// Whether it enters a workspace already made rather than making one.
    const fn enters(&self) -> bool {
        self.name.is_none() && self.workspace.is_some()
    }
}

/// Whether `request`, asked under `certificate`, waits for a device that keeps its person's
/// root rather than for this host: a key whose grant reaches one workspace already made, asking
/// for more than that (another workspace, a name, labels). No host makes that for the key; the
/// person's own device does, once they say yes there.
#[must_use]
pub fn kept_for_root(certificate: Option<&DeviceCert>, request: &InvokeRequest) -> bool {
    // Only create-own can request more access on behalf of an agent.
    if request.target.address.action != CREATE_OWN_WORKSPACE {
        return false;
    }
    let Some(certificate) = certificate.filter(|certificate| held_to_its_workspace(certificate))
    else {
        return false;
    };
    Asked::of(request).is_some_and(|asked| {
        Workspaces::a_grant_asks_for_more(
            certificate,
            (asked.name.as_deref(), asked.workspace.as_deref()),
            asked.labels.as_ref(),
        )
    })
}

/// Whether `certificate` is an agent's grant that reaches its one workspace and makes none.
fn held_to_its_workspace(certificate: &DeviceCert) -> bool {
    certificate
        .capabilities
        .agent
        .as_ref()
        .is_some_and(|scope| !scope.makes_workspaces())
}

/// Where a make kept for the person's root is placed: the host that kept it, as the person is
/// shown it with the question, so they know where the workspace will live before they say yes.
///
/// It is the host's address for the workspace, signed by the host's device, and nothing beside
/// it: what the person is shown, what their yes lists among their servers and where the
/// workspace is placed are all read from that address once its signature is checked
/// ([`Place::site`]), so a question never shows one site and places or lists another.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Place {
    /// The address the host signed for the workspace, hex postcard.
    signed_address: String,
}

/// A place's host, once the address it signed is checked: its device's certificate, the
/// workspace it answers for, and where it is reached.
type Site = tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1;

impl Place {
    /// The host the place names, its signed address checked against its device's key and
    /// against `workspace`, the one the make makes or enters.
    fn site(&self, workspace: &str) -> Result<Site, String> {
        let hint: tilo_workspace_join::TransportHint =
            super::holding::decode_hex(&self.signed_address)?;
        let (site, _) = Site::authenticate_transport_hint(&hint)
            .map_err(|error| format!("the site a make names does not read: {error}"))?;
        if site.workspace_id.to_string() != workspace {
            return Err(format!(
                "the site a make names answers another workspace than the one it makes: \
                 {workspace}"
            ));
        }
        Ok(site)
    }
}

/// What the person reads of the site before they answer: the name its device was certified
/// under, the web address it signed where it signed one, and its key and addresses.
fn site_facts(site: &Site) -> [Fact; 2] {
    let label = &site.device_certificate.device_label;
    let kept_at = match site.origin.as_deref() {
        Some(origin) => {
            let host = origin.split_once("://").map_or(origin, |(_, host)| host);
            format!("{label}, run by {}", host.trim_end_matches('/'))
        }
        None => label.clone(),
    };
    let mut address = hex::encode(site.device_certificate.device_public_key);
    let reached: Vec<String> = site
        .endpoint_addr
        .addrs
        .iter()
        .map(ToString::to_string)
        .collect();
    if !reached.is_empty() {
        address = format!("{address} ({})", reached.join(", "));
    }
    [Fact::new("Kept at", kept_at), Fact::new("Address", address)]
}

/// The workspace a make `request` is about: the one it names, else the id its invocation makes.
fn made_or_named(request: &InvokeRequest) -> String {
    Asked::of(request)
        .and_then(|asked| asked.workspace)
        .unwrap_or_else(|| made_id(request.invocation))
}

/// Where the make is placed, the site checked as one of the person's: the device that signed
/// its address, and the address it answers at.
///
/// A site the person's own workspace does not name (its founder, a device keeping it, the
/// site serving the copy of it they joined, or a server one of their own devices listed) is
/// refused however the make reached this device, so no agent, app or program acting for them
/// places one of their workspaces somewhere they never chose.
async fn chosen_site(
    workspaces: &Workspaces,
    person: [u8; 32],
    site: &Site,
) -> Result<([u8; 32], iroh_base::EndpointAddr), String> {
    let own = workspaces
        .state(&person_workspace_id(&person))
        .await
        .ok_or_else(|| {
            "this device holds no copy of the person's own workspace, so it cannot say \
             which sites they chose"
                .to_owned()
        })?;
    // The person's own workspace names the places theirs came from: the device that founded
    // it, and the devices keeping it now. A site none of them names is no site of theirs.
    let governance = own.governance();
    let mut named = governance.founder() == Some(site.device_certificate.device_public_key)
        || governance.keeping_devices().iter().any(|keeping| {
            keeping.host.device_public_key == site.device_certificate.device_public_key
                && keeping.host.user_public_key == site.user_public_key
        });
    // A device that entered their own workspace through a site keeps a joined copy of it:
    // the site serving that copy is where their workspace is, and the one they chose.
    if !named
        && let Some(id) = tilo_server_protocol::WorkspaceId::parse(&person_workspace_id(&person))
        && let Some(hint) = workspaces.member_hint(id).await
        && let Ok(serving) =
            tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::from_transport_hint(
                &hint,
            )
    {
        named = serving.device_certificate.device_public_key
            == site.device_certificate.device_public_key;
    }
    // The person's servers record lists the sites they chose to keep their workspaces, when
    // one of their own devices wrote the listing there.
    if !named {
        named = workspaces
            .listed_by_a_person_device(person, site.device_certificate.device_public_key)
            .await;
    }
    if !named {
        return Err(
            "the make names a site this person never chose, so nothing is placed there".to_owned(),
        );
    }
    Ok((
        site.device_certificate.device_public_key,
        site.endpoint_addr.clone(),
    ))
}

/// `facts` as the person is asked a make kept for their root, asked under `certificate` and
/// placed at `place` where the host that kept it keeps workspaces: the agent named as its person
/// named its key, where the workspace will live, and, for a new workspace, the choice to let the
/// agent work in it, which they may leave unpicked. A host that keeps none places nothing: the
/// workspace is made on the device that keeps the root, as one asked there is. Entering a
/// workspace already made is the yes itself.
fn asked_at_root(
    mut facts: AskedFacts,
    certificate: Option<&DeviceCert>,
    request: &InvokeRequest,
    place: Option<&Place>,
) -> Result<AskedFacts, String> {
    let label = certificate.map(|certificate| certificate.device_label.clone());
    let agent = match (&mut facts.by, label) {
        (tilo_actions::remote::asked::AskedBy::Agent(named), Some(label)) => {
            named.name.clone_from(&label);
            label
        }
        (tilo_actions::remote::asked::AskedBy::Agent(named), None) => named.name.clone(),
        (_, label) => label.unwrap_or_else(|| "the agent".to_owned()),
    };
    if let Some(place) = place {
        facts
            .facts
            .extend(site_facts(&place.site(&made_or_named(request))?));
    }
    if request.target.address.action == CREATE_OWN_WORKSPACE
        && !Asked::of(request).is_some_and(|asked| asked.enters())
    {
        facts.choices = vec![let_work(&agent)];
        facts.many = true;
    }
    Ok(facts)
}

/// The facts a make kept for the person's root is shown with: the site the workspace will live
/// at, and the choice to let the key that asked work in it.
///
/// # Errors
/// The place's signed address does not check, or answers another workspace than the make's.
pub fn make_facts(
    facts: AskedFacts,
    certificate: Option<&DeviceCert>,
    request: &InvokeRequest,
    place: Option<&Place>,
) -> Result<AskedFacts, String> {
    asked_at_root(facts, certificate, request, place)
}

/// What a host keeps beside a make it keeps for the person's root: the certificate the agent's
/// key asked under, which names the key and what the person called it, and where the workspace
/// is placed, as the question names it.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MakeContext {
    certificate: DeviceCert,
    #[serde(default)]
    place: Option<Place>,
}

/// The context a host that keeps a make for the person's root keeps beside its record: the
/// certificate the key that asked proved itself with, and the site, its address signed for the
/// workspace it asks for.
pub fn make_context(certificate: &DeviceCert, place: Option<&Place>) -> Result<Value, String> {
    serde_json::to_value(MakeContext {
        certificate: certificate.clone(),
        place: place.cloned(),
    })
    .map_err(|error| error.to_string())
}

/// What a host keeps beside one make as it writes its record: never handed an answer.
pub(crate) struct KeptBeside(pub(crate) Value);

impl AskedDispatch for KeptBeside {
    fn context(&self, _: InvocationId) -> Value {
        self.0.clone()
    }

    fn readmit(&self, _: &Caller, _: InvokeRequest, _: &Value) -> Result<(), ActionCallError> {
        Err(refused(tilo_actions::remote::asked::ANSWERED_AT_ROOT))
    }

    fn declined(&self, _: &Caller, _: InvocationId) -> Result<(), ActionCallError> {
        Ok(())
    }
}

impl Workspaces {
    /// This host, as a make kept here for the person's root is placed at it, its address for
    /// `workspace` signed by its own key.
    ///
    /// # Errors
    ///
    /// The workspace id does not read, or this host cannot sign its address.
    pub fn make_place(&self, workspace: &str) -> Result<Place, String> {
        let id = tilo_server_protocol::WorkspaceId::parse(workspace)
            .ok_or_else(|| format!("{workspace} names no workspace"))?;
        let hint = self
            .host_address(id, tilo_peer_state::CopyRole::KeyHolder)
            .map_err(|error| error.to_string())?;
        let signed_address =
            hex::encode(postcard::to_stdvec(&hint).map_err(|error| error.to_string())?);
        Ok(Place { signed_address })
    }

    /// How this device, which keeps the person's root, takes in the make `caller` kept in
    /// `workspace`: run here where the person's grants allow it, asked of them where they leave
    /// it to them, and refused for a key that is no device of theirs. An agent's key whose grant
    /// reaches one workspace asks for more than it has, which only the person can answer: it is
    /// asked of them, and a yes is what makes it.
    pub fn make_decides(
        &self,
        caller: &Caller,
        workspace: &str,
        request: &InvokeRequest,
    ) -> Decided {
        let person = self.device_cert().user_public_key;
        let Some(device) = caller
            .device_public_key()
            .filter(|_| self.asks_as_the_person(caller, workspace))
        else {
            return if caller.user_public_key() == Some(&person) {
                Decided::Ask
            } else {
                Decided::Refuse(NOT_FOR_THIS_DEVICE.to_owned())
            };
        };
        // An enter is the person letting one of their own devices into a workspace they have:
        // it is theirs to answer, never refused for want of a grant to make one.
        if Asked::of(request).is_some_and(|asked| asked.enters()) {
            return Decided::Run;
        }
        match self.make_granted(workspace, *device) {
            tilo_action_policy::Answer::Allow => Decided::Run,
            tilo_action_policy::Answer::Ask => Decided::Ask,
            tilo_action_policy::Answer::Deny => Decided::Refuse(NOT_FOR_THIS_DEVICE.to_owned()),
        }
    }

    /// Whether `caller`, which kept a make in `workspace`, asks as the person themselves from a
    /// device of theirs other than this one, in their own workspace.
    fn asks_as_the_person(&self, caller: &Caller, workspace: &str) -> bool {
        let own = self.device_cert();
        let person = own.user_public_key;
        let acting = caller.acting();
        !acting.is_agent()
            && acting.is_person()
            && acting.app().is_none()
            && acting.acted_for_person().is_none()
            && caller.launched_app().is_none()
            && caller.user_public_key() == Some(&person)
            && caller.device_public_key() != Some(&own.device_public_key)
            && workspace == person_workspace_id(&person)
    }

    /// What the person's grants in `workspace` answer `device` making one of their workspaces:
    /// it reaches out beyond the device, so a device on an operating system Tilo does not
    /// control is asked about. A device the workspace does not admit is refused.
    fn make_granted(&self, workspace: &str, device: [u8; 32]) -> tilo_action_policy::Answer {
        let now = tilo_clock::wall();
        self.read_now(workspace, |peer| {
            peer.permissions(device, now).map(|access| {
                let node = tilo_action_policy::TreePath::workspace(access.workspace())
                    .app(tilo_app_id::apps::SETTINGS)
                    .rest()
                    .resource("account/workspaces")
                    .rest()
                    .action("create");
                access.answer(
                    &node,
                    tilo_action_types::ActionKind::Outside,
                    &tilo_action_policy::Context::at_time(now),
                )
            })
        })
        .and_then(|(_, answer)| answer.ok())
        .unwrap_or(tilo_action_policy::Answer::Deny)
    }

    /// Whether the person's servers record lists `device` because one of the person's own devices
    /// chose it: their own press, or a `server add` they ran, which their root certified. The
    /// listing counts by the signature it carries alone ([`servers::Listing`]), never by who wrote
    /// the change that put it there. A listing an agent, an app or the server itself signed is
    /// no listing the person made, and is no site of theirs; nor is one signed by a key that is
    /// none of their certified devices now, a key a device they revoked issued among them.
    async fn listed_by_a_person_device(&self, person: [u8; 32], device: [u8; 32]) -> bool {
        let Some(writer) = servers::read_on(self, &person_workspace_id(&person))
            .await
            .ok()
            .and_then(|listed| listed.active(&device)?.listed_by(&person, &device))
        else {
            return false;
        };
        crate::workspaces::person_workspace::devices::of(self, &person)
            .await
            .listed_certified_at(&person, tilo_clock::unix_now_ns())
            .into_iter()
            .any(|listed| {
                listed.cert.device_public_key == writer && listed.cert.capabilities.agent.is_none()
            })
    }

    /// Keep `request`, which `caller` asked under `certificate` and only a device that keeps
    /// the person's root runs, as its asked record for that device, showing `facts` and where
    /// the workspace will live: in the workspace the call acts in, else in the one the key's
    /// grant reaches, else in the person's own workspace here. `None` where no store here keeps
    /// asked records.
    pub(crate) async fn keep_for_root(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        (caller, certificate): (&Caller, Option<&DeviceCert>),
        request: &InvokeRequest,
        facts: AskedFacts,
    ) -> Option<Result<(tilo_actions::remote::asked::RecordRef, AskedFacts), String>> {
        let store = self.asked_store()?;
        let reached = certificate
            .and_then(|certificate| certificate.capabilities.agent.as_ref())
            .and_then(tilo_user_identity::AgentScope::workspace)
            .map(|id| uuid::Uuid::from_bytes(id).to_string());
        let workspace = match workspace_id {
            Some(id) => self.workspace_identity(id).await,
            None => match reached {
                Some(reached) if self.state(&reached).await.is_some() => Some(reached),
                _ => match caller.user_public_key() {
                    Some(person) => self.workspace_asks_wait_in(person).await,
                    None => None,
                },
            },
        };
        let Some(workspace) = workspace else {
            return Some(Err("no workspace here keeps it for its person".to_owned()));
        };
        // The same make asked again under another id, as labelled as before, follows the record
        // kept the first time: the person is asked once, and one workspace is made.
        if let Some(kept) = self.kept_again(&workspace, certificate, request) {
            return Some(Ok((kept.at, kept.facts)));
        }
        // Where the workspace will live: this host's address for it where this host keeps
        // workspaces of people's own, and nowhere where it keeps none: the workspace is founded
        // on the device that keeps the root, and every device of theirs takes it in from the
        // person's list, as one made there is. A device that keeps no workspaces has none to
        // name, and signs nothing.
        let place = if self.keeps_own_workspaces() {
            match self.make_place(&made_or_named(request)) {
                Ok(place) => Some(place),
                Err(why) => return Some(Err(why)),
            }
        } else {
            None
        };
        let facts = match asked_at_root(facts, certificate, request, place.as_ref()) {
            Ok(facts) => facts,
            Err(why) => return Some(Err(why)),
        };
        let context = certificate
            .and_then(|certificate| make_context(certificate, place.as_ref()).ok())
            .unwrap_or(Value::Null);
        let beside: Arc<dyn AskedDispatch> = Arc::new(KeptBeside(context));
        let records = store.writes_for(AT_ROOT, Arc::downgrade(&beside));
        Some(
            records
                .write_asked(&workspace, caller, request, &facts)
                .map(|record| (record, facts)),
        )
    }

    /// The record kept in `workspace` for the root of a make `request` asks again, asked under
    /// `certificate` with the same labels, that waits still: none for a make with no labels.
    fn kept_again(
        &self,
        workspace: &str,
        certificate: Option<&DeviceCert>,
        request: &InvokeRequest,
    ) -> Option<KeptAsk> {
        let asked = Asked::of(request)?;
        asked.labels.as_ref()?;
        let key = certificate?.device_public_key;
        // Read where it was kept: the workspace's record takes it in only once it is written.
        self.asked_store()?
            .kept_in(workspace)
            .into_iter()
            .find(|kept| {
                kept.dispatch == AT_ROOT
                    && kept.outcome.is_none()
                    && kept.request.invocation != request.invocation
                    && kept.caller.clone().restored().device_public_key() == Some(&key)
                    && Asked::of(&kept.request).is_some_and(|before| {
                        before.name == asked.name
                            && before.workspace == asked.workspace
                            && before.labels == asked.labels
                    })
            })
    }

    /// `ended`, how the device that keeps `person`'s root ended a make this host kept for it: one
    /// that made or entered the workspace has it kept here as the person's own once it is placed
    /// here, labelled as it was asked where it was founded.
    pub(crate) async fn took_in(
        &self,
        person: [u8; 32],
        ended: InvocationUpdate,
    ) -> InvocationUpdate {
        let InvocationUpdate::Succeeded { invocation, output } = &ended else {
            return ended;
        };
        let made = match serde_json::from_value::<CreatedWorkspace>(
            output.value.clone().unwrap_or_default(),
        ) {
            Ok(made) => made,
            Err(error) => {
                return failed(
                    *invocation,
                    &format!("the device that keeps your identity answered no workspace: {error}"),
                );
            }
        };
        let workspace = made.workspace.workspace;
        if self.state(&workspace).await.is_none() {
            return failed(
                *invocation,
                &format!("the workspace {workspace} was made, and not placed on this host"),
            );
        }
        if let Some(own) = self.own()
            && let Err(error) = own.record(&person, &workspace)
        {
            return failed(*invocation, &error);
        }
        ended
    }

    /// Run here what waits for a device that keeps the person's root, with `kept`, the root
    /// this host keeps: every call kept for it in the workspaces here is taken in and asked of
    /// the person here, now and as more are kept. Once; a second call keeps the first.
    ///
    /// # Errors
    /// The workspaces keep no store of the calls that wait.
    pub fn serve_at_root(&self, kept: Arc<dyn RootKept>) -> Result<(), String> {
        let store = self
            .asked_store()
            .ok_or("the workspaces here keep no calls that wait")?;
        let at_root = AtRoot::new(&store, self, kept);
        if self
            .inner
            .at_root
            .set(HeldAtRoot::Here(Arc::clone(&at_root)))
            .is_err()
        {
            return Ok(());
        }
        at_root.serve();
        let following = Arc::downgrade(&at_root);
        self.follow_asked_at_root(move |asks| {
            if let Some(at_root) = following.upgrade() {
                at_root.kept_changed(asks);
            }
        });
        Ok(())
    }

    /// Whether this host runs what waits for a device that keeps the person's root: whether it
    /// keeps that root.
    #[must_use]
    pub fn serves_at_root(&self) -> bool {
        self.inner.at_root.get().and_then(HeldAtRoot::get).is_some()
    }

    /// Take `at_root`, a runner its device holds and follows the records for itself, as the one
    /// this host runs while the device keeps it. A host runs one: a second keeps the first.
    pub fn runs_at_root(&self, at_root: &Arc<AtRoot>) {
        if self
            .inner
            .at_root
            .set(HeldAtRoot::Device(Arc::downgrade(at_root)))
            .is_err()
        {
            tracing::warn!(
                "this host runs what waits for its person's root already; it keeps that runner"
            );
        }
    }

    /// The person's root signing that this host keeps it, now: what a change only such a device
    /// makes carries for its receivers to check ([`tilo_user_identity::root_holder`]). `None`
    /// where this host keeps no root, or it does not sign.
    #[must_use]
    pub fn root_mark(&self) -> Option<[u8; 64]> {
        let cert = self.device_cert();
        self.inner
            .at_root
            .get()
            .and_then(HeldAtRoot::get)?
            .kept
            .mark(cert.user_public_key, cert.device_public_key)
    }
}

/// Whether `write` changes what [`Workspaces::certify_offered_agents`] reads: the person's
/// servers, whose entries say which devices offer compute and ask for their agents' keys.
#[cfg(feature = "agents")]
fn offers_agents(write: &super::ResourceWrite) -> bool {
    write.app == super::servers::SERVERS.0 && write.record == super::servers::SERVERS.1
}

/// The runner a host keeps for what waits for its person's root.
pub(crate) enum HeldAtRoot {
    /// Started by the host itself ([`Workspaces::serve_at_root`]), which alone holds it.
    Here(Arc<AtRoot>),
    /// Held by the device that runs it ([`Workspaces::runs_at_root`]): its root keeps that
    /// device's services, which hold these workspaces, so it is held here without keeping it.
    Device(Weak<AtRoot>),
}

impl HeldAtRoot {
    fn get(&self) -> Option<Arc<AtRoot>> {
        match self {
            Self::Here(at_root) => Some(Arc::clone(at_root)),
            Self::Device(at_root) => at_root.upgrade(),
        }
    }
}

/// The one runner of what waits for a device that keeps the person's root, at the store its
/// records are answered through.
pub struct AtRoot {
    store: Arc<AskedStore>,
    workspaces: WeakWorkspaces,
    kept: Arc<dyn RootKept>,
    runtime: tokio::runtime::Handle,
}

impl AtRoot {
    /// The runner at `store`, founding in `workspaces` and running the host's own operations
    /// with `kept`. It answers nothing until it serves ([`Self::serve`]). Call it inside the
    /// runtime the calls run on.
    #[must_use]
    pub fn new(
        store: &Arc<AskedStore>,
        workspaces: &Workspaces,
        kept: Arc<dyn RootKept>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store: Arc::clone(store),
            workspaces: workspaces.downgrade(),
            kept,
            runtime: tokio::runtime::Handle::current(),
        })
    }

    /// Answer here, from now on, the approves of what waits for a device that keeps the
    /// person's root. The store holds this runner weakly: it answers while its holder keeps it.
    pub fn serve(self: &Arc<Self>) {
        let dispatch: Weak<dyn AskedDispatch> = Arc::downgrade(self) as Weak<dyn AskedDispatch>;
        let _ = self.store.for_dispatch(AT_ROOT, dispatch);
        #[cfg(feature = "agents")]
        self.follow_offers();
    }

    /// Certify the keys of the devices that offer the person's workspaces compute, as they and
    /// the agents they run change: what they show on an agent's entry is the person's leave to
    /// run it there, and only a device that keeps their root can certify the key
    /// ([`Workspaces::certify_offered_agents`]).
    #[cfg(feature = "agents")]
    fn follow_offers(self: &Arc<Self>) {
        let Some(workspaces) = self.workspaces.upgrade() else {
            return;
        };
        let mut writes = workspaces.document_writes();
        let weak = Arc::downgrade(self);
        self.runtime.spawn(async move {
            // A write that arrives without its notice (a copy catching up, a hand-over) is read
            // again now and then, so no device's key waits on one that was never told.
            let mut again = tokio::time::interval(std::time::Duration::from_secs(10));
            again.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                let Some(at_root) = weak.upgrade() else {
                    return;
                };
                let Some(workspaces) = at_root.workspaces.upgrade() else {
                    return;
                };
                workspaces
                    .certify_offered_agents(at_root.kept.as_ref())
                    .await;
                loop {
                    tokio::select! {
                        write = writes.recv() => match write {
                            Ok(write) if offers_agents(&write) => break,
                            Ok(_) => {}
                            // A write it missed is in the copies: read every agent and offer again.
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                        },
                        _ = again.tick() => break,
                    }
                }
            }
        });
    }

    /// `asks`, the calls kept for a device that keeps the person's root, as they stand now:
    /// those that wait are taken in, for the person to answer here once.
    pub fn kept_changed(&self, mut asks: Vec<KeptAsk>) {
        let here = self.store.here().map(str::to_owned);
        let (mut asked, mut refused) = (Vec::new(), Vec::new());
        for ask in &mut asks {
            let new = ask.dispatch == AT_ROOT
                && ask.outcome.is_none()
                && ask.taken.is_none()
                && self.store.kept_ask(&ask.at).is_none();
            if !new {
                continue;
            }
            // Any other call waits for the person here: the device that asked reads that it
            // reached a device that keeps their root before they answer.
            if Asked::of(&ask.request).is_none() || ask.request.approval().is_some() {
                if self.adds_unasked(ask) {
                    ask.taken.clone_from(&here);
                } else if ask.seen.is_none() {
                    asked.push(ask.at.clone());
                }
                continue;
            }
            // A make kept here for the person's root waits on their grants for the device that
            // asked: taken in as taken here where they allow it, so it runs without a question.
            let Some(workspaces) = self.workspaces.upgrade() else {
                return;
            };
            let caller = ask.caller.clone().restored();
            match workspaces.make_decides(&caller, &ask.at.workspace, &ask.request) {
                // Taken in as taken here: it runs at once, and nobody is asked.
                Decided::Run => ask.taken.clone_from(&here),
                Decided::Ask if ask.seen.is_none() => asked.push(ask.at.clone()),
                Decided::Ask => {}
                Decided::Refuse(why) => refused.push((ask.request.invocation, why)),
            }
        }
        self.store.take_in(asks);
        for at in asked {
            self.store.seen(&at);
        }
        for (invocation, why) in refused {
            self.store.settle_for(invocation, failed(invocation, &why));
        }
    }

    /// Whether `ask` adds a device for a device of the person's they let add theirs, while they
    /// let it ([`device_may_add`]): it runs at once, and nobody is asked. Who asks is the device
    /// that wrote the record ([`written_by`]), never what its facts say: its card names that
    /// device, and an ask no device signed names none to let.
    fn adds_unasked(&self, ask: &mut KeptAsk) -> bool {
        let writer = written_by(ask);
        if ask.facts.kind == DEVICES_KIND
            && let AskedBy::Device(named) = &mut ask.facts.by
        {
            named.id = writer.map(hex::encode).unwrap_or_default();
        }
        let adding = device_adding(&ask.request, &ask.facts);
        let (Some(workspaces), Some(device), None) = (self.workspaces.upgrade(), adding, &ask.seen)
        else {
            return false;
        };
        let (person, now) = (workspaces.device_cert().user_public_key, tilo_clock::wall());
        let (workspace, person) = (&ask.at.workspace, hex::encode(person));
        let may = |access: tilo_action_policy::MemberAccess| {
            let cx = tilo_action_policy::Context::at_time(now);
            access.person_id() == Some(person.as_str())
                && device_may_add(&access.policy.grants, workspace, device, &cx)
        };
        let read = workspaces.read_now(workspace, |peer| {
            peer.permissions(device, now).is_ok_and(may)
        });
        ask.person == person && read.is_some_and(|(_, may)| may)
    }

    /// What `request` asks, as the person: a new workspace founded once, here, with them as its
    /// owner and placed at the host the question named, or one of theirs entered; the agent
    /// that asked let work in it where they picked that with their approve, or where it asked
    /// to enter.
    #[expect(
        clippy::too_many_lines,
        reason = "one make read top to bottom: whose root, where it is placed, who is let in, and the founding"
    )]
    pub(crate) fn make(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        asked: Asked,
        context: &Value,
    ) -> Result<RootRun, ActionCallError> {
        let workspaces = self
            .workspaces
            .upgrade()
            .ok_or_else(|| refused("this device keeps no workspaces"))?;
        let here = workspaces.device_cert();
        let (person, this_device) = (here.user_public_key, here.device_public_key);
        // The root kept here is the one of the person asked, and no other's.
        if tilo_actions::remote::asked::asked_person(caller) != Some(hex::encode(person)) {
            return Err(refused(
                "it is answered on a device that keeps the root of the person it asks",
            ));
        }
        let (certificate, agent) = agent_of(caller, context)?;
        signed_by_the_agent(&workspaces, request, &certificate)?;
        // Taken up again after this device started again, its approve is not carried: what it
        // founded before is answered, and nothing is founded without the yes in hand.
        let approval = request.approval();
        let answered = approval.and_then(|approval| self.store.kept_ask(&approval.record));
        let MakeContext { place, .. } = serde_json::from_value(context.clone())
            .map_err(|_| refused("the key that asked is not kept with the question"))?;
        // A new workspace's id is the invocation's: a make run again after this device
        // started again finds the one it founded, never founds a second.
        let workspace = asked
            .workspace
            .clone()
            .unwrap_or_else(|| made_id(request.invocation));
        // The site is what its address, signed for this workspace, says, and nothing beside it:
        // what the person was shown, what their yes lists and where the workspace is placed. A
        // host that keeps no workspaces of people's own named none, and the workspace is made
        // here, where the person's root is.
        let site = place
            .as_ref()
            .map(|place| place.site(&workspace))
            .transpose()
            .map_err(|why| refused(&why))?;
        // Placed only where the question the person answered named it.
        if let Some(site) = &site
            && let Some(answered) = &answered
            && !site_facts(site)
                .iter()
                .all(|fact| answered.facts.facts.contains(fact))
        {
            return Err(refused(
                "the workspace is placed only where the question named, and this is another \
                 place: nothing was made",
            ));
        }
        // The person's yes here is their choice of the site the question named, answered on this
        // device of theirs: it is listed among their servers as this device's change before the
        // workspace is made. A make run without it, as their grants allow, lists nothing.
        let approved = approval.is_some();
        // Picked among the choices the person was shown with the question, and only then.
        let let_in = asked.enters()
            || approval.is_some_and(|approval| {
                request.target.address.action == CREATE_OWN_WORKSPACE
                    && approval.chosen.contains(&LET_WORK)
                    && answered
                        .as_ref()
                        .is_some_and(|ask| ask.facts.many && ask.facts.choices.len() > LET_WORK)
            });
        let invocation = request.invocation;
        let kept = Arc::clone(&self.kept);
        Ok(Box::pin(async move {
            // Where it is placed: the site the make named, its address checked against its key
            // and the workspace above, and against the person's own choices before anything is
            // founded there. The person's yes at this device is their choice of the site the
            // question named: it is listed among their servers first, as this device's change,
            // and then the site is checked as one of theirs, which their own listing makes it.
            let placed_at = match &site {
                Some(site) => {
                    if approved
                        && site.device_certificate.device_public_key != this_device
                        && let Err(why) = servers::list(
                            &workspaces,
                            &site.device_certificate,
                            &site.endpoint_addr,
                        )
                        .await
                    {
                        return failed(invocation, &why);
                    }
                    match chosen_site(&workspaces, person, site).await {
                        Ok((at, address)) => (at != this_device).then_some((at, address)),
                        Err(why) => return failed(invocation, &why),
                    }
                }
                None => None,
            };
            let labels = asked.labels.as_ref().filter(|labels| !labels.is_empty());
            let (summary, placed, labelled) = match workspaces.summary(&workspace).await {
                // Founded already, before this device started again: placed where it was then,
                // and the agent enters there as it would have.
                Ok(summary) if asked.workspace.is_none() || is_member(&summary, person) => {
                    let placed = match placed_at {
                        Some((at, _)) if asked.workspace.is_none() => {
                            workspaces.hosts(&workspace).await.ok().and_then(|hints| {
                                hints
                                    .into_iter()
                                    .find(|hint| hint.host.device_public_key == at)
                            })
                        }
                        _ => None,
                    };
                    (summary, placed, false)
                }
                Ok(_) => {
                    return failed(
                        invocation,
                        &format!("{workspace} is not yours, so nothing was made"),
                    );
                }
                Err(_) if asked.enters() => {
                    return failed(
                        invocation,
                        &format!(
                            "This device keeps no {workspace}, so it can't let the agent in there"
                        ),
                    );
                }
                Err(_) => {
                    let name = asked
                        .name
                        .clone()
                        .unwrap_or_else(|| crate::i18n::workspace_name(None));
                    let founded = match placed_at {
                        // Placed before it answers, and labelled before it is placed: the site
                        // the make named reads the answer and takes the workspace in as the
                        // person's own ([`Workspaces::took_in`]), so the workspace is handed over
                        // there, labelled, before the answer is written, and every reader of the
                        // answer finds it so.
                        Some(at) => workspaces
                            .found_placed(&name, Some(&workspace), at, labels)
                            .await
                            .map(|(summary, placed)| (summary, placed, true)),
                        None => workspaces
                            .found(&name, Some(&workspace))
                            .await
                            .map(|summary| (summary, None, false)),
                    };
                    match founded {
                        Ok(founded) => founded,
                        Err(why) => return failed(invocation, &why),
                    }
                }
            };
            // Labelled here, where it was founded and its owner writes, where it was not before
            // it was placed: the host that asked takes it in labelled, never as a device no
            // member of it yet.
            if !labelled
                && let Some(labels) = labels
                && let Err(error) = workspaces.label(&summary.workspace, labels).await
            {
                return failed(invocation, &error.to_string());
            }
            let mut grant = None;
            if let_in {
                let (key, agent, label) = agent;
                match kept
                    .certify_agent(person, key, &summary.workspace, &agent, &label)
                    .await
                {
                    Ok(certified) => grant = certified,
                    Err(why) => {
                        return failed(
                            invocation,
                            &format!("the workspace was made, and the agent was not let in: {why}"),
                        );
                    }
                }
            }
            let entry = let_in.then_some((&certificate, placed));
            let mut made = match workspaces.made_at_root(summary, entry).await {
                Ok(Value::Object(made)) => made,
                Ok(other) => {
                    return failed(invocation, &format!("the workspace answered {other}"));
                }
                Err(error) => return failed(invocation, &error.to_string()),
            };
            if let Some(grant) = grant {
                match serde_json::to_value(grant) {
                    Ok(grant) => {
                        made.insert("grant".into(), grant);
                    }
                    Err(why) => {
                        return failed(
                            invocation,
                            &format!(
                                "the workspace was made, and the agent's grant was lost: {why}"
                            ),
                        );
                    }
                }
            }
            InvocationUpdate::Succeeded {
                invocation,
                output: ActionOutput {
                    value: Some(Value::Object(made)),
                    resources: Vec::new(),
                },
            }
        }))
    }
}

/// Whether `person` is a member of the workspace `summary` describes, not removed.
fn is_member(summary: &WorkspaceSummary, person: [u8; 32]) -> bool {
    summary
        .members
        .iter()
        .any(|member| member.root() == Some(person) && !member.removed)
}

/// Whether `request` is the call the agent whose certificate is `certificate` signed itself, as
/// it asked it, whoever carried it here: a site that kept it carries the ask and never makes one
/// up. Checked as of when the agent signed it, since the person answers it later.
fn signed_by_the_agent(
    workspaces: &Workspaces,
    request: &InvokeRequest,
    certificate: &DeviceCert,
) -> Result<(), ActionCallError> {
    let signed = request.signed.as_ref().ok_or_else(|| {
        refused("the ask carries no signature of the agent that asked: nothing was made")
    })?;
    let revocations = tilo_user_identity::RevocationList::new();
    let issued = signed.statement().issued_at_ns;
    // A host action can come from a session in Work, even though the person's
    // own workspace carries the question. Check the session against the local
    // membership before accepting its signature. The grant to create is still
    // decided in the person's own workspace.
    let scope = &signed.statement().workspace;
    let agent = if request.target.address.action == CREATE_WORKSPACE && !scope.is_empty() {
        let person = certificate.user_public_key;
        if scope != &person_workspace_id(&person) {
            let member = workspaces.read_now(scope, |peer| {
                peer.permissions(certificate.device_public_key, tilo_clock::wall())
                    .is_ok_and(|access| access.person_id() == Some(hex::encode(person).as_str()))
            });
            if !member.is_some_and(|(_, allowed)| allowed) {
                return Err(refused(
                    "the signing device is not a member of that workspace",
                ));
            }
        }
        tilo_server_protocol::invocation::verify_invocation(scope, request, &revocations, issued)
    } else {
        tilo_server_protocol::invocation::verify_host_invocation(request, &revocations, issued)
    }
    .map_err(|error| {
        refused(&format!(
            "the ask is not the call the agent signed ({error}): nothing was made"
        ))
    })?;
    if agent.device_public_key != certificate.device_public_key
        || agent.user_public_key != certificate.user_public_key
        || (request.target.address.action == CREATE_WORKSPACE
            && (agent.capabilities.agent.is_some()
                || agent.capabilities.workspace_name().is_some()))
    {
        return Err(refused(
            "the ask was signed by another key than the agent's: nothing was made",
        ));
    }
    Ok(())
}

/// An agent by its key, the agent it is and the name its person gave it.
type AgentNamed = ([u8; 32], String, String);

/// The agent key that asked, as its certificate kept beside the call names it: the certificate,
/// with its key, the agent it is and the name its person gave it.
fn agent_of(caller: &Caller, context: &Value) -> Result<(DeviceCert, AgentNamed), ActionCallError> {
    let MakeContext { certificate, .. } = serde_json::from_value(context.clone())
        .map_err(|_| refused("the key that asked is not kept with the question"))?;
    let key = *caller
        .device_public_key()
        .ok_or_else(|| refused("the call names no key that asked"))?;
    if certificate.device_public_key != key
        || Some(&certificate.user_public_key) != caller.user_public_key()
    {
        return Err(refused(
            "the key kept with the question is not the one that asked",
        ));
    }
    let agent = caller
        .acting()
        .agent_id()
        .map_or_else(|| tilo_member_types::key_agent_id(&key), str::to_owned);
    let label = certificate.device_label.clone();
    Ok((certificate, (key, agent, label)))
}

/// The id of the workspace the make `invocation` founds.
pub fn made_id(invocation: InvocationId) -> String {
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, invocation.0.as_bytes()).to_string()
}

fn refused(reason: &str) -> ActionCallError {
    ActionCallError::Refused {
        reason: reason.to_owned(),
    }
}

/// How `invocation` ended when it failed with `message`.
fn failed(invocation: InvocationId, message: &str) -> InvocationUpdate {
    InvocationUpdate::Failed {
        invocation,
        error: ActionFailure {
            code: "refused".into(),
            message: message.to_owned(),
            details: None,
            retryable: false,
        },
    }
}

impl AskedDispatch for AtRoot {
    fn context(&self, _: InvocationId) -> Value {
        Value::Null
    }

    /// The person answered it here, once, whatever the action's own confirmation says: it runs
    /// under the root kept here, and how it ended is written into its record for whoever asked.
    fn readmit(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        context: &Value,
    ) -> Result<(), ActionCallError> {
        let run = if let Some(asked) = Asked::of(&request) {
            self.make(caller, &request, asked, context)?
        } else if self.kept.runs(&request) {
            self.kept.run(request.clone(), caller.clone())
        } else {
            return Err(refused(
                "only what the person's root signs is answered at it",
            ));
        };
        // Taken before it runs: a second approve finds it answered, and after a restart this
        // device runs it again, never drops it.
        self.store.take(request.invocation);
        let (store, invocation) = (Arc::clone(&self.store), request.invocation);
        self.runtime.spawn(async move {
            let outcome = run.await;
            store.settle_for(invocation, outcome);
        });
        Ok(())
    }

    fn declined(&self, _: &Caller, invocation: InvocationId) -> Result<(), ActionCallError> {
        self.store.settle_for(
            invocation,
            InvocationUpdate::Cancelled {
                invocation,
                message: Some(tilo_actions::remote::asked::DECLINED.to_owned()),
            },
        );
        Ok(())
    }

    fn withdrawn(&self, _: &Caller, invocation: InvocationId, message: &str) {
        self.store.settle_for(
            invocation,
            InvocationUpdate::Cancelled {
                invocation,
                message: Some(message.to_owned()),
            },
        );
    }
}

#[cfg(test)]
mod device_add_tests {
    #![allow(clippy::unwrap_used, reason = "in a test this is the assertion")]
    use super::{AT_ROOT, AtRoot, KeptAsk};
    use crate::workspaces::fixtures::{self, RootIn, hosting_device, member_device, test_host};
    use ed25519_dalek::{Signer as _, SigningKey};
    use tilo_actions::remote::asked::{AskedRecords as _, DEVICE_ADD_SPAN_MS, Offer, Resolve};

    /// A device asking to add one of `person`'s in `workspace`, signed by `key` as `device`.
    fn adding(workspace: &str, person: [u8; 32], by: Option<(&SigningKey, [u8; 32])>) -> KeptAsk {
        let target = tilo_server_protocol::device_tickets::target("issue");
        let request = tilo_actions::remote::InvokeRequest::plain(target, serde_json::Map::new());
        let mut ask: KeptAsk = serde_json::from_value(serde_json::json!({
            "at": {"workspace": workspace, "record": request.invocation.0.to_string()},
            "person": hex::encode(person), "askedAtMs": 0, "dispatch": AT_ROOT, "context": null,
            "caller": tilo_actions::remote::Caller::authenticated(person, [0; 32]).kept(),
            "request": request, "facts": {"by": {"device": {"id": "", "name": "ci"}},
                "kind": "tilo.device.devices", "plural": "for 24 hours"},
        }))
        .unwrap();
        let signed = by.map(|(key, device)| (device, key.sign(&ask.signed_bytes()).to_bytes()));
        ask.written_by = signed.map(|(device, sig)| (hex::encode(device), hex::encode(sig)));
        ask
    }

    /// The device the person lets add theirs adds them unasked until they take it back or the
    /// day ends; another device of theirs, a forged signature and an unsigned ask are asked.
    #[tokio::test]
    async fn a_device_let_add_devices_adds_them_unasked_for_a_day() {
        let state = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let host = test_host(state.path(), &key, &cert).await;
        let workspaces = host.workspaces();
        let workspace = workspaces.create("Mine").await.unwrap().workspace;
        let (other_key, other) = member_device(workspaces, &workspace, &cert, 7).await;
        let store = workspaces.asked_store().unwrap();
        let root = std::sync::Arc::new(RootIn(fixtures::persons_root()));
        let at_root = AtRoot::new(&store, workspaces, root);
        at_root.serve();
        let (person, me) = (cert.user_public_key, cert.device_public_key);
        let asked = |by| {
            let ask = adding(&workspace, person, by);
            let at = ask.at.clone();
            at_root.kept_changed(vec![ask]);
            store
                .asked_of(&person)
                .into_iter()
                .find(|row| row.record == at)
        };

        let first = asked(Some((&key, me))).unwrap();
        assert!(first.offers.contains(&Offer::ApproveAndGrant), "{first:?}");
        let always = Resolve {
            resolution: Offer::ApproveAndGrant,
            ..Resolve::default()
        };
        let answering = fixtures::caller(&cert).in_workspace(workspace.clone());
        let _ = fixtures::settled(store.resolve(&first.record, &answering, &always)).await;
        let policy = workspaces.policy_of(&workspace).await.unwrap();
        let mine = tilo_action_policy::Grantee::Device(me);
        let grant = policy
            .grants
            .into_iter()
            .find(|grant| grant.grantee == mine)
            .unwrap();

        assert!(asked(Some((&key, me))).is_none(), "it adds unasked");
        let by_other = Some((&other_key, other.device_public_key));
        assert!(asked(by_other).is_some(), "only the device let add them");
        assert!(
            asked(Some((&other_key, me))).is_some(),
            "a forged signature"
        );
        assert!(asked(None).is_some(), "an unsigned ask");
        let after_a_day = tilo_clock::unix_now_ms() + DEVICE_ADD_SPAN_MS + 1;
        let later = tilo_clock::with_wall_ms(after_a_day, || asked(Some((&key, me))));
        assert!(later.is_some(), "a day later it asks again");
        fixtures::taken_back(workspaces, &workspace, &cert, [grant.id]).await;
        assert!(
            asked(Some((&key, me))).is_some(),
            "taken back, it asks again"
        );
    }
}

#[cfg(test)]
mod site_listing_tests {
    #![allow(clippy::unwrap_used, reason = "in a test this is the assertion")]
    use crate::workspaces::fixtures::{self, hosting_device, test_host};
    use crate::workspaces::person_workspace::devices::{DEVICES, Devices};
    use crate::workspaces::{person_workspace, servers};
    use ed25519_dalek::{Signer as _, SigningKey};
    use tilo_action_policy::roles::person_workspace_id;

    /// A site counts as one the person chose by a listing one of their devices signed, and stops
    /// counting once that device is no longer theirs: a key a device they revoked issued signs no
    /// listing of theirs, though its own entry holds no revocation.
    #[tokio::test]
    async fn a_listing_signed_by_what_a_revoked_device_issued_names_no_site() {
        let state = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let host = test_host(state.path(), &key, &cert).await;
        let workspaces = host.workspaces();
        person_workspace::found_named_by_the_fixture(workspaces)
            .await
            .unwrap();
        let person = cert.user_public_key;
        let own = person_workspace_id(&person);
        let root = fixtures::persons_root();
        let laptop_key = SigningKey::from_bytes(&[0x56; 32]);
        let laptop = fixtures::member_cert(&root, &laptop_key, "Laptop");
        let now = tilo_clock::unix_now_ns();
        let service_key = SigningKey::from_bytes(&[0x57; 32]);
        let mut service = tilo_user_identity::prepare_service_cert(
            &laptop,
            service_key.verifying_key().to_bytes(),
            "Laptop's workspaces",
            now,
        );
        tilo_user_identity::sign_device_cert(&mut service, &laptop_key).unwrap();
        for kept in [&laptop, &service] {
            person_workspace::apply_on(workspaces, &own, DEVICES, Devices::keeping(kept).unwrap())
                .await
                .unwrap();
        }

        let site_key = iroh_base::SecretKey::from_bytes(&[0x58; 32]);
        let site = *site_key.public().as_bytes();
        let endpoint = serde_json::to_string(&iroh_base::EndpointAddr::from_parts(
            site_key.public(),
            std::iter::empty(),
        ))
        .unwrap();
        servers::apply_on(
            workspaces,
            &own,
            servers::Servers::ENROLL_SERVER.with((
                hex::encode(site),
                "Attic".to_owned(),
                endpoint.clone(),
            )),
        )
        .await
        .unwrap();
        let signature = service_key.sign(&servers::listing_message(&person, &site, &endpoint));
        servers::apply_on(
            workspaces,
            &own,
            servers::Servers::SIGN_LISTING.with((
                servers::device_id(&site),
                hex::encode(service.device_public_key),
                endpoint,
                hex::encode(signature.to_bytes()),
            )),
        )
        .await
        .unwrap();
        assert!(
            workspaces.listed_by_a_person_device(person, site).await,
            "a listing the laptop's service signed names the site while the laptop is theirs"
        );

        let mut revoked = tilo_user_identity::RevocationEntry {
            user_public_key: person,
            revoked_device_public_key: laptop.device_public_key,
            revoked_at_ns: now + 1,
            reason: tilo_user_identity::RevocationReason::Compromised,
            signature: [0; 64],
        };
        tilo_user_identity::sign_revocation_entry(&mut revoked, &root).unwrap();
        person_workspace::apply_on(
            workspaces,
            &own,
            DEVICES,
            Devices::REVOKE_DEVICE.with((
                hex::encode(laptop.device_public_key),
                hex::encode(postcard::to_allocvec(&revoked).unwrap()),
            )),
        )
        .await
        .unwrap();
        assert!(
            !workspaces.listed_by_a_person_device(person, site).await,
            "what the revoked laptop issued lists no site of theirs"
        );
    }
}
