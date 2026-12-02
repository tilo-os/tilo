//! What a workspace keeps on the host that serves it beside its records: its
//! mail and calendar accounts, its model providers, the services it connected,
//! what its agents learned, and the events its assistant works with. Each account and provider names its sign-in or key, an entry of the
//! workspace's one vault ([`super::vault`]); no secret is kept here. One set
//! per workspace, for all its members, kept under `workspaces/<workspace>/` in
//! the host's state, beside the workspace's asks and grants.
//!
//! The workspace's policy decides who reaches them, as it decides every app's
//! records ([`tilo_action_policy::decide`]). Each store stands at its app's
//! node ([`Store`]): the mail accounts at Mail's, the calendars at
//! Calendar's, the vault's items at Passwords' vault, and the events at
//! Shortcuts'. A member reaches them
//! through their role (an Editor uses the mail accounts and the vault's
//! items, a Viewer reads them), an agent or an API key through its grants,
//! and an owner who wants one closed says so with a grant like any other. A
//! caller the workspace does not have is told what a caller asking for
//! something that does not exist is told; one it has but whose grants do not
//! reach is refused.
//!
//! An app acting by itself, with nobody at it to ask, reaches what the grants
//! naming it allow: those installing it recorded at its own node, and those its
//! signed manifest declares where the service answering the store publishes the
//! action, which is also where the dispatch admits its call
//! ([`Store::service_node`]).
//!
//! What stays a person's own (their formats and zone, what may interrupt
//! them) is kept apart, under `people/<person>/`, and no workspace reaches it.

use std::path::{Path, PathBuf};
use tilo_action_policy::ActingPolicy as _;

use tilo_action_policy::{Answer, Basis, Context, TreePath};
use tilo_action_types::ActionKind;
use tilo_actions::remote::asked::{AskedFacts, Fact};
use tilo_actions::remote::{ActionCallError, Caller, InvokeRequest};
use tilo_member_types::Acting;
use tilo_user_identity::DeviceCert;

use super::{WorkspaceId, Workspaces};

/// Where a store stands in the workspace's policy: an app's node, the kind
/// of resource it is in that app, and the service answering its actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Store {
    app: &'static str,
    kind: &'static str,
    /// The provider the store's actions are answered by: where an app acting by itself holds
    /// the grant its signed manifest declares ([`Self::service_node`]).
    service: &'static str,
}

impl Store {
    /// The workspace's mail accounts, in Mail.
    pub const MAIL: Self = Self {
        app: tilo_app_id::apps::MAIL,
        kind: tilo_workspace_records::accounts::PROVIDER,
        service: tilo_workspace_records::accounts::PROVIDER,
    };
    /// The workspace's calendar accounts, in Calendar: only agents' hosts keep them.
    #[cfg(feature = "agents")]
    pub const CALENDARS: Self = Self {
        app: tilo_app_id::apps::CALENDAR,
        kind: tilo_workspace_records::accounts::PROVIDER,
        service: tilo_workspace_records::accounts::PROVIDER,
    };
    /// The items of the workspace's vault, in Passwords.
    pub const VAULT: Self = Self {
        app: tilo_app_id::apps::PASSWORDS,
        kind: tilo_app_id::passwords::VAULT_KIND,
        service: tilo_workspace_records::vault::PROVIDER,
    };
    /// The workspace's model providers and their keys.
    pub const MODELS: Self = Self {
        app: tilo_workspace_records::models::PROVIDER,
        kind: tilo_workspace_records::models::RESOURCE,
        service: tilo_workspace_records::models::PROVIDER,
    };
    /// The services the workspace connected.
    pub const CONNECTIONS: Self = Self {
        app: tilo_workspace_records::connections::PROVIDER,
        kind: tilo_workspace_records::connections::KIND,
        service: tilo_workspace_records::connections::PROVIDER,
    };
    /// What the workspace's agents learned.
    pub const LEARNED: Self = Self {
        app: super::actions::LEARNED,
        kind: "facts",
        service: super::actions::LEARNED,
    };
    /// The workspace's scheduled work and events, in Shortcuts.
    pub const EVENTS: Self = Self {
        app: tilo_app_id::apps::SHORTCUTS,
        kind: tilo_action_services::workspace_events::KIND,
        service: tilo_actions::remote::WORKSPACE_EVENTS_PROVIDER,
    };

    /// The kinds of the stores whose records `app` is the app of: its vault's items, the mail
    /// accounts it lists, the model providers it holds, the connections and events it saves, and
    /// what its agents learned. Those records are the app's own, though its code publishes none of
    /// their kinds, so the dispatch reaches them as the app itself ([`Self::node`]).
    #[must_use]
    pub fn kinds_of(app: &str) -> Vec<&'static str> {
        [
            Self::MAIL,
            Self::VAULT,
            Self::MODELS,
            Self::CONNECTIONS,
            Self::LEARNED,
            Self::EVENTS,
        ]
        .into_iter()
        .filter(|store| store.app == app)
        .map(|store| store.kind)
        .collect()
    }

    /// The node `action` of this store stands at in `workspace`.
    #[must_use]
    pub fn node(self, workspace: &str, action: &str) -> TreePath {
        TreePath::workspace(workspace)
            .app(self.app)
            .kind(self.kind)
            .rest()
            .action(action)
    }

    /// The node an app acting by itself reaches `action` of this store at in `workspace`: the
    /// service answering it, wherever in that service's tree it publishes the action. The
    /// dispatch admits the app's call of the service at this node too, so one grant of the
    /// app's signed manifest declares the action once.
    #[must_use]
    pub fn service_node(self, workspace: &str, action: &str) -> TreePath {
        TreePath::workspace(workspace)
            .app(self.service)
            .rest()
            .action(action)
    }
}

/// Who asks of a workspace's stores, once its policy let them.
#[derive(Clone, Debug)]
pub struct Reach {
    /// The workspace whose stores they reach.
    pub workspace: WorkspaceId,
    /// The person behind the caller: the person themselves, or the person
    /// whose agent or key it is.
    pub person: [u8; 32],
    /// The agent's name, as its person knows it, when an agent asks.
    pub agent: Option<String>,
    /// What the policy answered: [`Answer::Allow`], or [`Answer::Ask`] for a
    /// call its person is asked about first, theirs or their agent's.
    pub answer: Answer,
    /// The caller as it acted: the person themselves, or the agent acting for
    /// one, which every write a store makes on their behalf names as its
    /// invoker.
    pub acting: Acting,
}

impl Reach {
    /// The name a use is remembered under: the agent's, or none for the
    /// person themselves.
    pub fn by(&self) -> String {
        self.agent.clone().unwrap_or_default()
    }
}

/// Where every workspace's store stands under the host's directory `dir`.
fn workspace_store_root(dir: &Path) -> PathBuf {
    dir.join("workspaces")
}

/// Where `workspace`'s store stands under the host's directory `dir`: named by the hex of its
/// id.
pub fn workspace_store_dir(dir: &Path, workspace: &str) -> PathBuf {
    workspace_store_root(dir).join(hex::encode(workspace.as_bytes()))
}

impl Workspaces {
    /// Whether the agent working a turn as `caller` in `workspace` may do `effect` with `action` of
    /// `store` in its workspace now: the workspace's policy decides it for that
    /// agent acting on its asker's word, as it decides every change the agent
    /// makes to the workspace's records. The agent's own grants and the rules
    /// its entry bounds it to hold whoever asked; the asker's role bounds what
    /// their ask may reach, and a person the workspace no longer admits asks
    /// nothing. A policy that asks first has not refused: the turn waits on
    /// that answer for the one change, and this is where the change is weighed
    /// again after it.
    pub async fn turn_reaches(
        &self,
        (workspace, caller): (WorkspaceId, &Caller),
        store: Store,
        action: &str,
        effect: ActionKind,
    ) -> bool {
        let (Some(agent), Some(person)) = (
            caller
                .acting()
                .member_id()
                .filter(|member| member.is_agent()),
            caller.turn_person().map(hex::encode),
        ) else {
            return false;
        };
        let Some(policy) = self.policy_of(&workspace.to_string()).await else {
            return false;
        };
        if policy.active_role(&person).is_none() {
            return false;
        }
        // The agent works on its asker's word: it reaches what they may, as its own member.
        let acting = tilo_member_types::Acting::member(agent.clone())
            .handed()
            .acting_for(tilo_member_types::Acting::person(person.as_str()));
        // What its delegation hands it: the preset of a handed agent and its caller's grants.
        let mut handed = acting.handed_preset(policy.workspace.as_str());
        handed.extend(caller.granted());
        let Some(access) =
            tilo_action_policy::MemberAccess::person(policy, person.as_str()).as_acting(acting)
        else {
            return false;
        };
        let access = access.granted(caller.granted());
        let node = store.node(access.workspace(), action);
        let cx = Context::at_time(tilo_clock::wall());
        let mut verdict = access.verdict(&node, effect, &cx);
        let narrowed = narrowed(access.policy.as_ref(), caller);
        // A narrowed agent takes only the actions its person's answers name, which each caller
        // checks where the action is taken. The store is what such an action reaches, so the
        // agent's own part reaches it as its grants and its delegation let it.
        if narrowed
            && let Some((id, own_person)) = agent.as_agent()
            && let Some(own) = verdict.parts.last_mut()
        {
            *own = access
                .policy
                .party_of_agent(id, own_person.as_str())
                .with_grants(&handed)
                .decide(&node, effect, &cx);
        }
        let answer = if effect == ActionKind::Read {
            // The agent's own part, decided again above for a narrowed agent, joins its people's.
            if narrowed {
                agent_read(&verdict, narrowed)
            } else {
                verdict.answer
            }
        } else {
            agent_change(&verdict, narrowed)
        };
        answer != Answer::Deny
    }

    /// Where this host keeps what `workspace` keeps on it beside its records:
    /// its accounts, providers and connections.
    pub fn workspace_root(&self, workspace: &str) -> PathBuf {
        workspace_store_dir(&self.inner.dir, workspace)
    }

    /// Whether `caller`, on the device `certificate` certifies, may be offered
    /// `effect` with `action` of `store` in the workspace `workspace_id`
    /// names, as the workspace's policy decides it now: what a listing asks,
    /// which runs nothing. A call decides with [`Self::reaching_call`]. The key `caller` acts
    /// under is any its person certified: that device's, or an agent's or a
    /// program's own key the device carries, decided by the policy for that key
    /// ([`Self::certified_key`]). What the rules ask a
    /// person first is asked of them in every store ([`Answer::Ask`]): making
    /// the call is not their answer, only the confirmation it carries is
    /// ([`Self::allowed`]). An agent its person's session was handed to is
    /// bound by its delegation too: it reads, and a change asks its person
    /// unless they answered that very action in advance.
    ///
    /// Listing is the only place a device agent's key is taken on this host's own
    /// certificate without its signature. That holds because every way of building an
    /// agent caller refuses a key this device did not make the agent; a new way must too.
    ///
    /// # Errors
    /// [`ActionCallError::UnknownAction`] for a caller the workspace does not
    /// have, under a key its person did not certify, or a workspace not hosted
    /// here; [`ActionCallError::NotPermitted`] for one whose grants do not
    /// reach.
    pub async fn reaching(
        &self,
        asked: (Option<WorkspaceId>, &Caller, Option<&DeviceCert>),
        store: Store,
        action: &str,
        effect: ActionKind,
    ) -> Result<Reach, ActionCallError> {
        self.reaching_with(asked, (store, action, effect), None)
            .await
    }

    /// [`Self::reaching`] for the call `request`, whose signature names the key it is the
    /// caller's by ([`Self::certified_key`]): what every path that runs an action decides with.
    ///
    /// # Errors
    /// As [`Self::reaching`].
    pub async fn reaching_call(
        &self,
        asked: (Option<WorkspaceId>, &Caller, Option<&DeviceCert>),
        (store, action, effect): (Store, &str, ActionKind),
        request: &InvokeRequest,
    ) -> Result<Reach, ActionCallError> {
        self.reaching_with(asked, (store, action, effect), Some(request))
            .await
    }

    async fn reaching_with(
        &self,
        (workspace_id, caller, certificate): (Option<WorkspaceId>, &Caller, Option<&DeviceCert>),
        (store, action, effect): (Store, &str, ActionKind),
        request: Option<&InvokeRequest>,
    ) -> Result<Reach, ActionCallError> {
        let workspace = workspace_id.ok_or(ActionCallError::UnknownAction)?;
        let acting = caller.acting();
        // An app acting by itself holds the grants naming it, never a person's: those the
        // workspace recorded (what installing it gave it), and those its device hands it from
        // its signed manifest. With nobody at it to ask, what none of them allows is refused
        // ([`app_alone_answer`]). An agent through an app is no app by itself: it is held to
        // what it may and to what the app may, below.
        if let Some(app) = acting.app()
            && acting.person_id().is_none()
            && !acting.is_agent()
        {
            let policy = self
                .policy_of(&workspace.to_string())
                .await
                .ok_or(ActionCallError::UnknownAction)?;
            let granted = caller.granted();
            let answer = app_alone_answer(
                (app.as_str(), &granted),
                (&policy, &Context::at_time(tilo_clock::wall())),
                (store, action, effect),
            );
            if answer != Answer::Allow {
                return Err(ActionCallError::NotPermitted);
            }
            return Ok(Reach {
                workspace,
                person: self.device_cert().user_public_key,
                agent: None,
                answer,
                acting: acting.clone(),
            });
        }
        let hosted = self
            .held(workspace)
            .await
            .ok_or(ActionCallError::UnknownAction)?;
        let certificate = match self
            .certified_key(workspace, &hosted, (caller, certificate), request)
            .await
        {
            Some(certificate) => certificate,
            // An agent working through an app is told so in words: it reaches only what the
            // invocation it asked of that app proves, while that runs.
            None if acting.is_agent() && acting.app().is_some() => {
                return Err(ActionCallError::refused(through_app_refusal(caller)));
            }
            None => return Err(reaches_nothing(caller, certificate, request, action)),
        };
        let certificate = &certificate;
        let now = tilo_clock::wall();
        let access = hosted
            .lock()
            .await
            .peer()
            .permissions(certificate.device_public_key, now)
            .map_err(|_| ActionCallError::UnknownAction)?;
        // An agent a device of its person's runs acts as itself, with what its person's grant
        // gives it, within what its person may. A Shortcut's run acts as itself too, for its
        // person and through the agent that saved it when one did: each of them bounds it.
        let access = if caller.is_device_agent() || acting.is_automation() {
            caller.held(
                access
                    .as_acting(acting.clone())
                    .ok_or(ActionCallError::UnknownAction)?,
            )
        } else {
            access
        };
        let node = store.node(access.workspace(), action);
        let verdict = access.verdict(&node, effect, &Context::at_time(now));
        // A run of a Shortcut an agent saved is held to what holds that agent.
        let answer = held_answer(caller, (&verdict, &access.policy, &node), (effect, now))?;
        // A call the person's own press in the app's window made, as their device signed that
        // press, is theirs through the app: on the app's own store it reaches what they reach,
        // with no grant of the app's and nobody asked. On anything else the app's grants bound it
        // as they bound any call it makes.
        let pressed = self.pressed_on(workspace, (caller, certificate), store, request)?;
        // A person working through an app reaches only what the app's grants reach too: what
        // installing it gave it, or what its person answers when asked.
        let answer = match acting.app() {
            Some(_) if pressed => answer,
            Some(app) => answer.min(app_answer(
                app.as_str(),
                (access.policy.as_ref(), &caller.granted()),
                (&node, effect),
                &Context::at_time(now),
            )),
            None => answer,
        };
        if answer == Answer::Deny {
            return Err(ActionCallError::NotPermitted);
        }
        let agent = acting.is_agent().then(|| {
            caller
                .agent_name()
                .or_else(|| acting.agent_id())
                .unwrap_or_default()
                .to_owned()
        });
        Ok(Reach {
            workspace,
            person: certificate.user_public_key,
            agent,
            answer,
            acting: acting.clone(),
        })
    }

    /// [`Self::reaching`], carried through: where the policy asks the
    /// caller's person first, `request` goes on only once they approved it,
    /// shown what the action is and where, never its arguments (which may
    /// hold a secret). Without a request (a listing) it reaches only what
    /// needs nobody's yes.
    ///
    /// # Errors
    /// As [`Self::reaching`], or it waits for the person's yes.
    pub async fn reaching_allowed(
        &self,
        asked: (Option<WorkspaceId>, &Caller, Option<&DeviceCert>),
        store: Store,
        action: &str,
        effect: ActionKind,
        request: impl Into<Option<&InvokeRequest>>,
    ) -> Result<Reach, ActionCallError> {
        let request = request.into();
        let reach = self
            .reaching_with(asked, (store, action, effect), request)
            .await?;
        self.allowed(reach, asked.1, store, action, request).await
    }

    /// `reach`, once its person approved `request` where the policy asks them first: the
    /// second half of [`Self::reaching_allowed`], for a caller that looks at what is asked
    /// before it decides whether the question is its own.
    ///
    /// # Errors
    /// It waits for the person's yes.
    pub async fn allowed(
        &self,
        mut reach: Reach,
        caller: &Caller,
        store: Store,
        action: &str,
        request: impl Into<Option<&InvokeRequest>>,
    ) -> Result<Reach, ActionCallError> {
        if reach.answer == Answer::Ask {
            // An agent's change is put to its person, and so is a person's own
            // call of what the rules ask them first: only the confirmation the
            // call carries answers it, the person's approve of the asked record
            // it was kept as ([`InvokeRequest::approval`]). The system's confirm
            // view gives it, and a frame carrying one
            // its record did not hand back is refused where it enters
            // ([`tilo_actions::remote::asked::admit_frame`]), so an app or an
            // agent cannot set it, and it answers this one call only.
            let acting = caller.acting();
            if acting.agent_id().is_none() && acting.person_id().is_none() {
                return Err(ActionCallError::NotPermitted);
            }
            let place = self
                .workspace_name(reach.workspace)
                .await
                .unwrap_or_else(|| store.app.to_owned());
            let facts = AskedFacts {
                destructive: false,
                facts: vec![Fact::new("In", place)],
                verb: action.replace('-', " "),
                ..AskedFacts::by(super::asking::asked_by(caller))
            };
            match request.into() {
                Some(request) => super::asking::approved_or_asks(request, || facts)?,
                None => return Err(ActionCallError::asks(facts)),
            }
            reach.answer = Answer::Allow;
        }
        Ok(reach)
    }

    /// The certificate of the key `caller` acts under, as its person certified it. The one the
    /// transport verified (`transport`) where it is that key's. Else, for a key of the person's
    /// own that a device of theirs carries (an agent's or a program's, which signs its calls
    /// itself), the certificate it signed `request` with, checked against its person's
    /// revocations; or, for a listing (no request) this host makes for its own person's key,
    /// the one the workspace holds for that key: a listing runs nothing, and every call it offers
    /// is checked by its own signature. What the key may do is then the workspace's policy for
    /// it, never the carrying device's.
    ///
    /// `None` for a key its person did not certify here, a call that key did not sign, a listing
    /// another device asks in its name, or a device that carries a key of someone else's.
    async fn certified_key(
        &self,
        workspace: WorkspaceId,
        hosted: &tokio::sync::Mutex<super::HostedWorkspace>,
        (caller, transport): (&Caller, Option<&DeviceCert>),
        request: Option<&InvokeRequest>,
    ) -> Option<DeviceCert> {
        if caller.device_public_key().is_none() {
            return request.and_then(|request| self.pressed_here(workspace, caller, request));
        }
        let (user, key) = (caller.user_public_key()?, caller.device_public_key()?);
        if let Some(transport) = transport {
            if transport.user_public_key != *user {
                return None;
            }
            if transport.device_public_key == *key {
                return Some(transport.clone());
            }
        }
        let held = || async {
            hosted
                .lock()
                .await
                .peer()
                .certificates()
                .into_iter()
                .find(|held| held.device_public_key == *key && held.user_public_key == *user)
        };
        match request {
            Some(request) => {
                let agent = caller.acting().agent_id()?;
                let workspace = workspace.to_string();
                let now = tilo_clock::unix_now_ns();
                let served = request
                    .signed
                    .as_deref()
                    .filter(|signed| signed.serves(request));
                let signed = match served {
                    // A call an app makes while it runs an agent's invocation carries that
                    // invocation, which the app's host attached from the call it serves, still
                    // running: it proves the agent asked that app, and only that app's calls.
                    Some(served) => {
                        let app = caller.acting().app()?;
                        let (called_in, called_app) = served.called_app()?;
                        if called_in != workspace || called_app != app.as_str() {
                            return None;
                        }
                        tilo_server_protocol::invocation::verify_served_agent(
                            &workspace,
                            request,
                            (user, agent, key),
                            &self.revocations(),
                            now,
                        )
                        .ok()?
                    }
                    None => tilo_server_protocol::invocation::verify_agent_invocation(
                        &workspace,
                        request,
                        (user, agent, key),
                        &self.revocations(),
                        now,
                    )
                    .ok()?,
                };
                // The key signed it, and the workspace holds it still.
                held().await.map(|_| signed)
            }
            None if caller.is_device_agent()
                && transport.is_some_and(|transport| transport == self.device_cert()) =>
            {
                held().await
            }
            None => None,
        }
    }
}

/// The answer for a call of one of the workspace's stores: a program's by the grants naming the
/// image it runs at the path the kernel gave it, and never more than the person's own answer,
/// so a grant to an image never widens the person who gave it; an agent's by what it may and
/// its person's; anyone else's the verdict itself. A program no grant names reaches nothing,
/// with nothing said of the action it asked. One their grant names is held to what they gave it,
/// and where the workspace would ask the person first, that question stays theirs to answer.
fn held_answer(
    caller: &Caller,
    (verdict, policy, node): (
        &tilo_action_policy::Verdict<'_>,
        &std::sync::Arc<tilo_action_policy::WorkspacePolicy>,
        &TreePath,
    ),
    (effect, now): (ActionKind, std::time::SystemTime),
) -> Result<Answer, ActionCallError> {
    if caller.handed_program().is_some() {
        let Some((path, sha256)) = caller.program_image() else {
            return Err(ActionCallError::UnknownAction);
        };
        let named = tilo_action_policy::Grantee::Program {
            path: path.to_owned(),
            sha256,
        };
        let granted = caller.granted();
        let authority = tilo_action_policy::Authority::of_acting(caller.acting(), policy, &granted);
        // A program is held to the grants its person gave it, and a grant another member gave it
        // counts for nobody but them: a program their own grants do not name reaches nothing.
        if !authority.program_granted(&named) {
            return Err(ActionCallError::UnknownAction);
        }
        let to_the_program = authority
            .with_program(Some(&(named, false)))
            .decide(node, effect, &Context::at_time(now))
            .answer;
        return match verdict.answer.min(to_the_program) {
            // A call the workspace puts to the person is asked them, whichever program makes it.
            Answer::Deny if verdict.answer == Answer::Ask => Ok(Answer::Ask),
            Answer::Deny => Err(ActionCallError::UnknownAction),
            answer => Ok(answer),
        };
    }
    // An agent reads freely, with its person's access; a change it makes is put to its person
    // first, unless they answered that very action in advance.
    Ok(
        if caller.acting().acting_agent().is_some() && effect != ActionKind::Read {
            agent_change(verdict, narrowed(policy.as_ref(), caller))
        } else if caller.acting().acting_agent().is_some() {
            agent_read(verdict, narrowed(policy.as_ref(), caller))
        } else {
            verdict.answer
        },
    )
}

/// What a call under no key its person certified here is answered: no such action, as for any
/// action the caller cannot reach, with its cause in the log for whoever reads why it failed.
fn reaches_nothing(
    caller: &Caller,
    transport: Option<&DeviceCert>,
    request: Option<&InvokeRequest>,
    action: &str,
) -> ActionCallError {
    tracing::warn!(
        caller = ?caller.acting(),
        key = ?caller.device_public_key().map(hex::encode),
        transport = ?transport.map(|cert| hex::encode(cert.device_public_key)),
        signed = request.and_then(|request| request.signed.as_deref()).is_some(),
        action,
        "a call reaches nothing here: its person certified no key it is made under, and it \
         carries no press of theirs this device signed"
    );
    ActionCallError::UnknownAction
}

/// Whether `request`, which `caller` makes through an app, continues a press of the person's in
/// that app's window: it carries the call their device signed for the press as its proof
/// ([`tilo_actions::remote::Caller::pressed_with`]). An agent's call never does.
fn continues_a_press(caller: &Caller, request: &InvokeRequest) -> bool {
    let acting = caller.acting();
    !acting.is_agent()
        && acting.person_id().is_some()
        && request
            .signed
            .as_deref()
            .is_some_and(|press| press.serves(request) && press.pressed_in().is_some())
}

impl Workspaces {
    /// This device's certificate, for `request` that `caller`, this device's own person with no
    /// key of their own on the call, makes through an app while it carries out their press in that
    /// app's window: the act this device signed for the press, which the call carries as its proof
    /// ([`continues_a_press`]), checked as every press is ([`tilo_server_protocol::invocation::verify_press`]).
    /// A press here is signed the way a press on a page is, and decided the same way: without that
    /// act, or with one another key signed, the call reaches nothing.
    fn pressed_here(
        &self,
        workspace: WorkspaceId,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Option<DeviceCert> {
        let acting = caller.acting();
        let app = acting.app()?;
        if !continues_a_press(caller, request) {
            return None;
        }
        let own = self.device_cert();
        if acting.person_id() != Some(hex::encode(own.user_public_key).as_str()) {
            return None;
        }
        tilo_server_protocol::invocation::verify_press(
            &workspace.to_string(),
            request,
            (app.as_str(), &own.user_public_key, &own.device_public_key),
            &self.revocations(),
            tilo_clock::unix_now_ns(),
        )
        .ok()
    }

    /// Whether `request` is a call the person's own press in an app's window made on that app's
    /// own `store`, its press checked and spent ([`Self::press_admitted`]). A press in one app
    /// admits nothing on another's store.
    ///
    /// # Errors
    /// As [`Self::press_admitted`].
    fn pressed_on(
        &self,
        workspace: WorkspaceId,
        (caller, certificate): (&Caller, &DeviceCert),
        store: Store,
        request: Option<&InvokeRequest>,
    ) -> Result<bool, ActionCallError> {
        match (caller.acting().app(), request) {
            (Some(app), Some(request)) if continues_a_press(caller, request) => Ok(self
                .press_admitted(&workspace.to_string(), app.as_str(), certificate, request)?
                && app.as_str() == store.app),
            _ => Ok(false),
        }
    }

    /// Check the press `request` continues, made through `app` in `workspace` under the key
    /// `certificate` certifies ([`tilo_server_protocol::invocation::verify_press`]), check that its
    /// run is still open here ([`Self::press_run`]), and spend it on this call's action: a second
    /// call taking the same action on it is refused ([`PressesSpent`]).
    ///
    /// The signature holds for minutes either way of its time, so it alone does not say the
    /// press still runs: the call the press made ended here, or ran past
    /// [`tilo_actions::remote::signed_invocation::PRESS_RUN_LIMIT_NS`], and a call under it
    /// after that is the act replayed, however fresh its signature. A press in a window whose
    /// instance runs its action itself lasts
    /// [`tilo_actions::remote::signed_invocation::WINDOW_PRESS_RUN_NS`]. A press too old or dated
    /// too far ahead to admit anything, or one past that bound, is no press: `false`, and the call
    /// is decided as the app's own, so it asks the person rather than failing.
    ///
    /// # Errors
    /// [`ActionCallError::Refused`], saying why, for a press that is not the person's, not made
    /// in this app, whose call ended, or spent.
    fn press_admitted(
        &self,
        workspace: &str,
        app: &str,
        certificate: &DeviceCert,
        request: &InvokeRequest,
    ) -> Result<bool, ActionCallError> {
        use tilo_server_protocol::invocation::InvocationError;
        let refused = |error: InvocationError| ActionCallError::Refused {
            reason: format!("{}: {error}", error.code()),
        };
        let (person, device) = (&certificate.user_public_key, &certificate.device_public_key);
        let now = tilo_clock::unix_now_ns();
        match tilo_server_protocol::invocation::verify_press(
            workspace,
            request,
            (app, person, device),
            &self.revocations(),
            now,
        ) {
            Ok(_) => {}
            Err(InvocationError::Stale) => return Ok(false),
            Err(error) => return Err(refused(error)),
        }
        let press = request
            .signed
            .as_deref()
            .ok_or_else(|| refused(InvocationError::Unsigned))?;
        match self.press_run(
            &press.statement().invocation,
            press.statement().issued_at_ns,
            now,
        ) {
            super::press_runs::PressRun::Ended => {
                return Err(ActionCallError::Refused {
                    reason: "the press this call continues ended: what it made is done".to_owned(),
                });
            }
            super::press_runs::PressRun::Lapsed => return Ok(false),
            super::press_runs::PressRun::Open | super::press_runs::PressRun::Unheard => {}
        }
        if !self.inner.presses_spent.spend(press, request, now) {
            return Err(refused(InvocationError::Replayed));
        }
        Ok(true)
    }
}

/// The calls presses were spent on: by the press's signature and the action each call took, the
/// call that took it. A press takes each action once, so a call replaying a spent press for that
/// action again is refused, while the same call sent again stays that call. Kept while a press is
/// fresh enough to admit anything.
#[derive(Default)]
pub(crate) struct PressesSpent(std::sync::Mutex<std::collections::HashMap<SpentOn, SpentBy>>);

/// A press's signature and the action it was spent on.
type SpentOn = ([u8; 64], String);
/// The call a press was spent on, and when the press was made.
type SpentBy = (tilo_actions::InvocationId, u64);

impl PressesSpent {
    /// Spend `press` on `request` at `now_ns`: `false` where another call took the same action
    /// on it already.
    fn spend(
        &self,
        press: &tilo_actions::remote::SignedInvocation,
        request: &InvokeRequest,
        now_ns: u64,
    ) -> bool {
        use tilo_lock::MutexRecover as _;
        let mut spent = self.0.lock_recover();
        // A press past its freshness admits nothing, so what it was spent on need not be kept.
        spent.retain(|_, (_, issued)| {
            now_ns.abs_diff(*issued)
                <= tilo_actions::remote::signed_invocation::INVOCATION_SIGNATURE_TOLERANCE_NS
        });
        let target = &request.target;
        let action = format!("{}\n{}", target.provider, target.address.encode());
        let (call, _) = *spent
            .entry((*press.signature(), action))
            .or_insert_with(|| (request.invocation, press.statement().issued_at_ns));
        drop(spent);
        call == request.invocation
    }
}

/// What an agent working through an app is told when what it asks there is not the call of an
/// invocation it asked of that app, still running.
fn through_app_refusal(caller: &Caller) -> String {
    let agent = caller
        .agent_name()
        .or_else(|| caller.acting().agent_id())
        .unwrap_or("This agent");
    let app = caller.acting().app().map_or("this app", |app| app.as_str());
    format!(
        "{agent} may not do this through {app}: only what it asked {app} to do, while that runs"
    )
}

/// What `verdict` answers a change an agent makes: what the people it acts for answer, and its
/// own part held to the change's contract, so a change it makes is put to its person unless
/// they answered that very action in advance
/// ([`tilo_action_policy::agent_answers::held_to_contract`]). A part of the agent's that no grant
/// covers is its person's to answer too: their yes admits it for that call, and their "Always"
/// for its scope, which is then the grant that covers it. A part that something denies (its
/// person's answer, a workspace's grant naming it, what the workspace keeps from agents) stays
/// refused, and so does every part no grant covers of an agent its person's answers narrow
/// (`narrowed`): it takes only what those answers name.
pub(super) fn agent_change(verdict: &tilo_action_policy::Verdict<'_>, narrowed: bool) -> Answer {
    let Some((agent, people)) = verdict.parts.split_last() else {
        return verdict.answer;
    };
    let theirs = people
        .iter()
        .map(|part| part.answer)
        .min()
        .unwrap_or(verdict.answer);
    let own = if !narrowed
        && agent.answer == Answer::Deny
        && matches!(agent.basis, tilo_action_policy::Basis::NoGrant)
    {
        Answer::Ask
    } else {
        tilo_action_policy::agent_answers::held_to_contract(agent, true)
    };
    theirs.min(own)
}

/// What `verdict` answers a read an agent makes: what the people it acts for answer, where its
/// own part allows it or no grant covers it and its person's answers do not narrow it
/// (`narrowed`). A part that something denies stays refused.
fn agent_read(verdict: &tilo_action_policy::Verdict<'_>, narrowed: bool) -> Answer {
    let Some((agent, people)) = verdict.parts.split_last() else {
        return verdict.answer;
    };
    let theirs = people
        .iter()
        .map(|part| part.answer)
        .min()
        .unwrap_or(verdict.answer);
    let own = if !narrowed && matches!(agent.basis, tilo_action_policy::Basis::NoGrant) {
        Answer::Allow
    } else {
        agent.answer
    };
    theirs.min(own)
}

/// Whether its own person narrowed the agent `caller` acts as in `policy`: another member's
/// answers for an agent of that id are for their own agent and narrow nothing here
/// ([`tilo_action_policy::WorkspacePolicy::answers_narrow`]).
fn narrowed(policy: &tilo_action_policy::WorkspacePolicy, caller: &Caller) -> bool {
    agent_of(caller).is_some_and(|(agent, person)| {
        policy.answers_narrow(agent, person, &Context::at_time(tilo_clock::wall()))
    })
}

/// What the grants naming `app` answer for `effect` at `node`: the workspace's (what installing
/// the app gave it, or a member gave it since) and those its device hands it from its signed
/// manifest (`granted`). A node none of them reaches is asked of the person, never allowed by
/// the app's name; a grant that denies it refuses it.
fn app_answer(
    app: &str,
    (policy, granted): (
        &tilo_action_policy::WorkspacePolicy,
        &[tilo_action_policy::Grant],
    ),
    (node, effect): (&TreePath, ActionKind),
    cx: &Context<'_>,
) -> Answer {
    let decided = policy
        .party_of(tilo_action_policy::Grantee::app(app))
        .with_grants(granted)
        .decide(node, effect, cx);
    match (decided.answer, decided.basis) {
        (Answer::Deny, tilo_action_policy::Basis::NoGrant) => Answer::Ask,
        (answer, _) => answer,
    }
}

/// What an app acting by itself reaches of `store`'s `action` in `workspace`, as `policy` and
/// the grants `granted` naming it decide at `cx`: at its own app's node, where the records
/// installing it gave it are, and at the service answering the store, where the dispatch admits
/// its call too ([`Store::service_node`]). A rule at either place that denies refuses it;
/// otherwise either may allow it, and neither place covers the other.
fn app_alone_answer(
    (app, granted): (&str, &[tilo_action_policy::Grant]),
    (policy, cx): (&tilo_action_policy::WorkspacePolicy, &Context<'_>),
    (store, action, effect): (Store, &str, ActionKind),
) -> Answer {
    let at = |node: TreePath| {
        policy
            .party_of(tilo_action_policy::Grantee::app(app))
            .with_grants(granted)
            .decide(&node, effect, cx)
    };
    let decisions = [
        at(store.node(&policy.workspace, action)),
        at(store.service_node(&policy.workspace, action)),
    ];
    let denied = decisions
        .iter()
        .any(|decision| decision.answer == Answer::Deny && decision.basis != Basis::NoGrant);
    if denied {
        return Answer::Deny;
    }
    decisions
        .iter()
        .map(|decision| decision.answer)
        .max()
        .unwrap_or(Answer::Deny)
}

/// The agent `caller` acts as and the person it is the agent of, as its member names them: the
/// one person whose answers narrow it. `None` for a caller that is no agent.
#[must_use]
pub fn agent_of(caller: &Caller) -> Option<(&str, &str)> {
    caller
        .acting()
        .acting_agent()?
        .as_agent()
        .map(|(agent, person)| (agent, person.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_action_policy::{Grant, Grantee, Role, Verdict, WorkspacePolicy};
    use tilo_action_types::KindSet;

    const WORKSPACE: &str = "0123456789abcdef0123456789abcdef";
    const IMAGE: &str = "/bin/sleep";
    const SHA: [u8; 32] = [7; 32];

    /// The workspace's policy with one grant naming the program's image at the vault, written by
    /// `granted_by`.
    fn policy(granted_by: &str) -> std::sync::Arc<WorkspacePolicy> {
        let mut policy = WorkspacePolicy::new(WORKSPACE, "owner");
        policy.members.insert("editor".into(), Role::Editor.into());
        policy.grants.push(Grant::new(
            "a program's grant",
            Grantee::Program {
                path: IMAGE.to_owned(),
                sha256: SHA,
            },
            Store::VAULT.node(WORKSPACE, "list"),
            KindSet::READ_UNDOABLE,
            Answer::Allow,
            Grantee::person(granted_by),
        ));
        std::sync::Arc::new(policy)
    }

    /// What `held_answer` answers the person's own program at the vault, whose call the policy
    /// itself allows.
    fn held(policy: &std::sync::Arc<WorkspacePolicy>) -> Result<Answer, ActionCallError> {
        let caller = Caller::local_person("owner")
            .in_workspace(WORKSPACE)
            .from_program("probe")
            .with_program_image(IMAGE, SHA);
        let node = Store::VAULT.node(WORKSPACE, "list");
        let now = tilo_clock::wall();
        let verdict = Verdict {
            answer: Answer::Allow,
            node: node.clone(),
            kind: ActionKind::Read,
            parts: Vec::new(),
            people: 1,
        };
        held_answer(&caller, (&verdict, policy, &node), (ActionKind::Read, now))
    }

    /// A program is held to the grants its person gave it: a grant another member wrote to the
    /// same image is theirs to give, and does not admit the person's program to the person's own
    /// vault.
    #[test]
    fn another_members_grant_does_not_admit_the_persons_program() {
        assert_eq!(
            held(&policy("editor")),
            Err(ActionCallError::UnknownAction),
            "a grant another member gave the image admits nothing of the person's"
        );
        assert_eq!(
            held(&policy("owner")),
            Ok(Answer::Allow),
            "the grant the person gave the image admits their program"
        );
    }
}
