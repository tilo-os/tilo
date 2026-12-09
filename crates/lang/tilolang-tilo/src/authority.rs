//! [`TiloAuthority`] — who may invoke what on the platform (authority.md).
//!
//! The runtime asks before every invocation it makes on its own (a step of a run, an agent's block,
//! a press in a view), and the answer is the one `tilo_action_policy` gives every api: the
//! person's authority in the workspace ([`MemberAccess`]), bounded by whoever acts for them (an agent, by
//! its delegation and the answers the person gave it) and by every author of the code that led to
//! the action ([`tilo_action_policy::authorship`]), the minimum winning. Code a package wrote is
//! the person running it, as trusted as the package; code a person or an agent wrote (an embedded
//! block) is that person or agent. Built-in and installed packages are trusted, an agent's code as
//! far as its person admitted the agent; a stranger's code asks. Trusted code still asks before
//! reaching outside, unless the workspace grants the person that.
//!
//! A window keeps no member access: its person's own part is what their device says of each
//! action ([`TiloAuthority::set_verdicts`]), refused until it said, and the device decides again
//! whatever lands. Where there is neither (a test, a playground), the person's own part is not
//! decided here: the api decides what they commit. The agent and code bounds still are.
//!
//! An Ask is rendered by the host as trusted chrome, never by wasm.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use tilo_action_policy::ActingPolicy as _;

use tilo_action_policy::{
    Answer, Authority as Policy, Context, Grant, Grantee, MemberAccess, Party, Rule, TreePath,
    authorship,
};
use tilo_member_types::MemberId;
use tilolang_runtime::authority::Reach;
use tilolang_runtime::meta::Meta;
use tilolang_runtime::{ActionInfo, Actor, Authority, Decision, ModuleHash, Refusal, ResourceRef};

use crate::meta::{MetaExt as _, action_kind};

/// Where the host reads the person's access in the workspace, each time it decides.
pub type AccessSource = dyn Fn() -> Option<MemberAccess>;

/// What the device of a window says its person may do of an action, by the action's node below
/// the window's workspace and its kind: `None` until it said.
pub type VerdictSource =
    dyn Fn(&TreePath, tilo_action_types::ActionKind) -> Option<tilo_actions::shown::ActionVerdict>;

/// The workspace a host without an access decides in.
const NO_WORKSPACE: &str = "local";

#[derive(Default)]
struct State {
    /// The code trusted to act as far as its invoker may: module versions, and the actors
    /// whose blocks are trusted ([`ModuleHash::written_by`]).
    trusted: HashSet<ModuleHash>,
    /// The application each loaded module version is the code of.
    apps: HashMap<ModuleHash, String>,
    /// The resource kind each action is published under, by its id.
    kinds: HashMap<String, String>,
    /// The name each action is published under, by its id: what programs and grants name it,
    /// where a change records the id its declaration keeps.
    names: HashMap<String, String>,
    /// The actors the API admitted as software acting for a person, with that person.
    agents: HashMap<Actor, Option<String>>,
    /// What bounds each Shortcut run the API admitted beside its person.
    runs: HashMap<Actor, crate::publish::ShortcutRun>,
    /// The actions each Shortcut run reached through an action its rules allow: what that
    /// action's own package code calls ([`Meta`]'s `reaches`), which is what allowing it allows.
    carried: HashMap<Actor, HashSet<String>>,
    /// The actions each action's own code calls, at any depth, by id, as its package declares.
    reaches: HashMap<String, Vec<String>>,
    /// The hosts each app's package declares its `uses web` requests may reach, as installed.
    web: HashMap<String, Vec<String>>,
    /// The outside capabilities each app's package declares its code can queue (`smtp.send`), by
    /// app, as installed: the grant on which the app's queued effects are carried out.
    outside: HashMap<String, HashSet<String>>,
    /// The `(app, host)` the workspace took away: a request to one answers as a value.
    revoked_web: HashSet<(String, String)>,
    /// The role each invoker being served holds, as the device that admitted their call decided
    /// it ([`TiloAuthority::carry_role`]).
    carried_roles: HashMap<Actor, tilo_action_policy::Role>,
}

/// The platform's authority. Clones share their state.
#[derive(Clone)]
pub struct TiloAuthority {
    viewer: Actor,
    access: Rc<AccessSource>,
    verdicts: Rc<RefCell<Option<Rc<VerdictSource>>>>,
    /// What a window on a device with no workspace keeps instead of a device's answers
    /// ([`TiloAuthority::as_local_window`]).
    local: Rc<RefCell<Option<LocalWindow>>>,
    state: Rc<RefCell<State>>,
    /// Where the runtime's read decision is asked ([`Self::read_by`]).
    reads: Rc<RefCell<Option<Rc<tilolang_runtime::members::ReadDecision>>>>,
}

/// A window on a device with no workspace: the app's own records, and those of the packages it
/// is made with, are the person's own private store, and what its launch decided of what it
/// shows stands as a device's answer would.
struct LocalWindow {
    /// The private store's policy, as the person's access in it: the app's records and the
    /// packages it is made with, by grant, and nothing else.
    access: MemberAccess,
    /// What the launch decided of the window's shown actions.
    handed: Vec<tilo_actions::shown::ActionDecision>,
}

impl TiloAuthority {
    /// The authority of a host for `viewer`, the person at the window, whose member access in the workspace
    /// `access` reads.
    pub fn new(viewer: Actor, access: impl Fn() -> Option<MemberAccess> + 'static) -> Self {
        Self {
            viewer,
            access: Rc::new(access),
            verdicts: Rc::default(),
            local: Rc::default(),
            state: Rc::default(),
            reads: Rc::default(),
        }
    }

    /// Decide who reads a resource by the runtime's read decision, `reads`, whenever it is asked.
    pub(crate) fn read_by(&self, reads: impl Fn(&Actor, &ResourceRef) -> bool + 'static) {
        *self.reads.borrow_mut() = Some(Rc::new(reads));
    }

    /// Whether `who` reads `at` by the runtime's read decision: a member, or a Shortcut's run as
    /// the person it acts for. An app acting by itself and a visitor are decided by the rules
    /// alone.
    pub(crate) fn reads(&self, who: &Actor, at: &ResourceRef) -> bool {
        let ruled = matches!(who, Actor::App(_) | Actor::Visitor(_));
        let reads = self.reads.borrow();
        ruled || reads.as_ref().is_none_or(|reads| reads(who, at))
    }

    /// Decide the person's own part of what the viewer invokes by what their device says
    /// (`source`), as a window does: it keeps no member access of its own.
    pub fn set_verdicts(&self, source: Rc<VerdictSource>) {
        *self.verdicts.borrow_mut() = Some(source);
    }

    /// The window is on a device with no workspace: the records of `apps` — the app and the
    /// packages it is made with — are the person's own private store, and `handed` is what its
    /// launch decided of what it shows. Both what the window shows and the calls its code makes
    /// are decided through the same policy a joined window's device uses, over those grants.
    pub fn as_local_window(
        &self,
        apps: impl IntoIterator<Item = String>,
        handed: Vec<tilo_actions::shown::ActionDecision>,
    ) {
        let person = self
            .viewer
            .member_id()
            .and_then(MemberId::person_id)
            .unwrap_or_default()
            .to_owned();
        // The private store is the person's own, as a workspace is its owner's: they hold the
        // Owner role over it, and the role holds the app's records and those of the packages it
        // is made with. Another app's records and another workspace's nodes no grant here names.
        // Ownership is the role's, never a grant naming the person: the code they run is held
        // to what code may do by itself, as in a workspace, so it asks before reaching outside.
        let mut policy = tilo_action_policy::WorkspacePolicy::unowned(
            NO_WORKSPACE,
            &Grantee::person(person.clone()),
        );
        policy.grants.clear();
        policy.members.insert(
            person.clone(),
            tilo_action_policy::RoleAssignment::from(tilo_action_policy::Role::Owner),
        );
        let owners = Grantee::role(tilo_action_policy::Role::Owner);
        for app in apps {
            policy.grants.push(Grant {
                id: tilo_action_policy::GrantId::new(format!("local-store:{app}")),
                grantee: owners.clone(),
                node: TreePath::workspace(NO_WORKSPACE).app(app.clone()),
                // Every kind on this app's node, as a workspace's owner holds it.
                kinds: tilo_action_types::KindSet::ALL,
                answer: Answer::Allow,
                lifetime: tilo_action_types::Lifetime::UntilRevoked,
                granted_by: Grantee::person(person.clone()),
            });
        }
        let access = MemberAccess::person(policy, person);
        *self.local.borrow_mut() = Some(LocalWindow { access, handed });
    }

    /// The private store's access of a window on a device with no workspace
    /// ([`Self::as_local_window`]).
    fn local_access(&self) -> Option<MemberAccess> {
        self.local
            .borrow()
            .as_ref()
            .map(|window| window.access.clone())
    }

    /// What this window says of `action` for the person to see: what its device answered, or,
    /// with no workspace, the private store's policy — the same `verdict_at` a joined device's
    /// window answers through — with the launch's own decisions standing for its device's.
    #[must_use]
    pub fn shown_verdict(
        &self,
        action: &tilo_actions::shown::ShownAction,
    ) -> tilo_actions::shown::ActionVerdict {
        use tilo_actions::shown::{
            ActionVerdict, NETWORK_REFUSED, NOT_HERE, REACH_REFUSED, REFUSED, Refusal,
        };
        let local = self.local.borrow();
        let Some(window) = local.as_ref() else {
            let said = self
                .verdicts
                .borrow()
                .as_ref()
                .and_then(|source| source(&action.node, action.kind_needed));
            return said.unwrap_or_else(|| ActionVerdict::Refused(Refusal::unnamed(REFUSED)));
        };
        // What the launch's device decided stands as a device's answer would: its network, its
        // outside reach, and the actions it handed decided.
        if let Some(decision) = window
            .handed
            .iter()
            .find(|decision| decision.action == *action)
        {
            return decision.verdict.clone();
        }
        // The app's network and the capabilities it reaches outside through are the launch's
        // decision, as a workspace owner's window holds them after its launch, and one that
        // decided none did not grant them. An action that reaches outside is the store's
        // policy, as a workspace's: its code asks first.
        if action.networked().is_some() {
            return ActionVerdict::Refused(Refusal::unnamed(NETWORK_REFUSED));
        }
        if action.reached().is_some() {
            return ActionVerdict::Refused(Refusal::unnamed(REACH_REFUSED));
        }
        // The store's policy decides the question at the node it names, in the workspace the
        // window's store is; a node kept in another workspace no grant here covers.
        let base = action
            .workspace
            .as_deref()
            .map_or_else(|| TreePath::workspace(NO_WORKSPACE), TreePath::workspace);
        let node = base.join(&action.node);
        let authority = window.access.authority();
        let cx = Context::at_time(tilo_clock::wall());
        let verdict = tilo_action_policy::verdict_at(
            &authority,
            (&node, action.kind_needed, action.privileged),
            None,
            &cx,
        );
        let why = if action.workspace.is_some() {
            NOT_HERE
        } else {
            REFUSED
        };
        match (verdict.answer, verdict.spent()) {
            (Answer::Allow, spent) if spent.is_empty() => ActionVerdict::Allowed,
            (Answer::Allow | Answer::Ask, _) => ActionVerdict::AsksFirst,
            _ => {
                let actor = self.viewer.member_id().cloned();
                ActionVerdict::Refused(Refusal {
                    why: why.to_owned(),
                    allow: tilo_actions::shown::allowance(&verdict, actor.as_ref(), Vec::new()),
                })
            }
        }
    }

    /// The code of `module` is `meta`'s package, trusted: a built-in or installed package.
    pub fn load(&self, module: &ModuleHash, meta: &Meta) {
        let mut state = self.state.borrow_mut();
        state.trusted.insert(module.clone());
        state.apps.insert(module.clone(), meta.app.clone());
        if !meta.web.is_empty() {
            state.web.insert(meta.app.clone(), meta.web.clone());
        }
        for action in &meta.actions {
            let kind = meta
                .target_of(&action.params)
                .map_or_else(|| meta.package_kind(), |ty| meta.kind_of(&ty.name));
            state.kinds.insert(action.id.clone(), kind);
            state.names.insert(action.id.clone(), action.name.clone());
            state.reaches.insert(
                action.id.clone(),
                action
                    .reaches
                    .iter()
                    .map(|reached| reached.action.clone())
                    .collect(),
            );
            if !action.outside.is_empty() {
                state
                    .outside
                    .entry(meta.app.clone())
                    .or_default()
                    .extend(action.outside.iter().cloned());
            }
        }
    }

    /// The hosts each app's code may reach with `uses web`, as its package declares them: what
    /// an install shows, by app, in the order their names sort. A host the workspace revoked is
    /// left out.
    #[must_use]
    pub fn web_grants(&self) -> Vec<(String, Vec<String>)> {
        let state = self.state.borrow();
        let mut apps: Vec<&String> = state.web.keys().collect();
        apps.sort();
        apps.into_iter()
            .map(|app| {
                let hosts = state
                    .web
                    .get(app)
                    .map(|hosts| {
                        hosts
                            .iter()
                            .filter(|host| {
                                !state.revoked_web.contains(&(app.clone(), (*host).clone()))
                            })
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                (app.clone(), hosts)
            })
            .collect()
    }

    /// The workspace refuses `app`'s requests to `host` from now on: the request answers as a
    /// value, saying the workspace revoked the host.
    pub fn revoke_web(&self, app: &str, host: &str) {
        self.state
            .borrow_mut()
            .revoked_web
            .insert((app.to_owned(), host.to_ascii_lowercase()));
    }

    /// The workspace lets `app` reach `host` again, as its package declares it.
    pub fn grant_web(&self, app: &str, host: &str) {
        self.state
            .borrow_mut()
            .revoked_web
            .remove(&(app.to_owned(), host.to_ascii_lowercase()));
    }

    /// The code of the app `app` runs here no more: its modules are trusted no longer, until a
    /// package of it is loaded again ([`Self::load`]).
    pub fn forget_app(&self, app: &str) {
        let mut state = self.state.borrow_mut();
        let modules: Vec<ModuleHash> = state
            .apps
            .iter()
            .filter(|(_, of)| *of == app)
            .map(|(module, _)| module.clone())
            .collect();
        for module in &modules {
            state.trusted.remove(module);
            state.apps.remove(module);
        }
        // What its package declared it may queue is no grant once none of its code is here.
        state.outside.remove(app);
    }

    /// Trust the code of this exact module version.
    pub fn trust(&self, module: &ModuleHash) {
        self.state.borrow_mut().trusted.insert(module.clone());
    }

    /// Withdraw trust. Takes effect at the next invocation.
    pub fn revoke(&self, module: &ModuleHash) {
        self.state.borrow_mut().trusted.remove(module);
    }

    /// Admit `actor` as software acting for `person` (an agent's task): it acts with that
    /// person's authority bounded by its delegation and the answers the person gave it, and the
    /// code it writes is trusted as far as that goes.
    pub fn admit_agent(&self, actor: &Actor, person: Option<&str>) {
        let mut state = self.state.borrow_mut();
        state
            .agents
            .insert(actor.clone(), person.map(str::to_owned));
        state.trusted.insert(ModuleHash::written_by(actor));
    }

    /// Admit `actor` as a Shortcut's unattended run bounded by `run` beside the person it runs
    /// for ([`Self::admit_agent`]): every call it makes, at any depth, is decided within it.
    pub fn admit_run(&self, actor: &Actor, run: crate::publish::ShortcutRun) {
        self.state.borrow_mut().runs.insert(actor.clone(), run);
    }

    /// While `invoker`'s delivered call runs, they hold `role`, as the device that admitted the
    /// call decided it: what the app's code reads as their role, whoever is at the window.
    pub fn carry_role(&self, invoker: &Actor, role: tilo_action_policy::Role) {
        self.state
            .borrow_mut()
            .carried_roles
            .insert(invoker.clone(), role);
    }

    /// `invoker`'s call ended: their role is what their device says again, if anything.
    pub fn drop_role(&self, invoker: &Actor) {
        self.state.borrow_mut().carried_roles.remove(invoker);
    }

    /// The access of the person at the window it decides by now, when it has one.
    #[must_use]
    pub fn access(&self) -> Option<MemberAccess> {
        (self.access)()
    }

    /// Whether `actor` was admitted as software acting for a person.
    #[must_use]
    pub fn is_agent(&self, actor: &Actor) -> bool {
        self.state.borrow().agents.contains_key(actor)
    }
}

/// The grantee `actor` is in the workspace's policy: a member as grants name them, an app as
/// itself, and a visitor as any key. `None` for an automation, which no grant names.
fn grantee(actor: &Actor) -> Option<Grantee> {
    match actor {
        Actor::Member(_) => tilo_action_policy::grantee_of(actor),
        Actor::App(app) => Some(Grantee::App(app.as_str().to_owned())),
        Actor::Visitor(_) => Some(Grantee::AnyKey),
        Actor::Automation(_) => None,
    }
}

/// Who wrote code in the chain that led to an action.
#[derive(PartialEq, Eq)]
enum Author {
    /// A block a person or an agent wrote.
    Block(Grantee),
    /// The package of an app, by its id.
    Package(String),
}

/// What a package's code holds of its own app's documents, trusted or not: it reads and changes
/// what the app keeps as `runner`, the person using it, and reaches nothing outside it.
fn package_records(workspace: &str, app: &str, runner: &Grantee) -> Grant {
    Grant::new(
        format!("package-records:{app}"),
        runner.clone(),
        TreePath::workspace(workspace).app(app.to_owned()),
        tilo_action_types::KindSet::READ_UNDOABLE,
        Answer::Allow,
        runner.clone(),
    )
}

const fn decision(answer: Answer) -> Decision {
    match answer {
        Answer::Allow => Decision::Allow,
        Answer::Ask => Decision::Ask,
        Answer::Deny => Decision::Deny,
    }
}

impl Authority for TiloAuthority {
    fn may_fetch(&self, app: &str, host: &str) -> bool {
        !self
            .state
            .borrow()
            .revoked_web
            .contains(&(app.to_owned(), host.to_ascii_lowercase()))
    }

    /// Whether `app` may carry out `capability`: its package here declares it, and no grant of
    /// the workspace naming the app denies it reaching outside. An app this host does not know,
    /// or a capability its package does not declare, is carried out nowhere; a member who revokes
    /// the app's outside reach stops what it queued from going. A window keeps no grants: its
    /// device says, and until it has, the effect waits. A decided ask is a refusal in words until
    /// a real ask path exists, so an effect neither waits forever nor refuses silently.
    fn may_reach(&self, app: &str, capability: &str) -> Option<Reach> {
        let denied =
            format!("this workspace does not let {app} use {capability}, so nothing went out");
        let state = self.state.borrow();
        if !state
            .outside
            .get(app)
            .is_some_and(|declared| declared.contains(capability))
        {
            return Some(Reach::Refused(denied));
        }
        drop(state);
        let Some(access) = (self.access)() else {
            // A window on a device with no workspace reaches outside only through what its
            // launch decided, as a workspace owner's window does after its launch: one that
            // decided none reaches nothing, in the words its window shows.
            if self.local.borrow().is_some() {
                return Some(
                    match self
                        .shown_verdict(&tilo_actions::shown::ShownAction::reach(app, capability))
                    {
                        tilo_actions::shown::ActionVerdict::Allowed => Reach::Allowed,
                        tilo_actions::shown::ActionVerdict::AsksFirst => {
                            Reach::Refused(format!("{app} needs your OK to use {capability}"))
                        }
                        tilo_actions::shown::ActionVerdict::Refused(refused) => {
                            Reach::Refused(refused.why)
                        }
                    },
                );
            }
            return match &*self.verdicts.borrow() {
                Some(verdicts) => {
                    verdicts(
                        &tilo_actions::shown::ShownAction::reach(app, capability).node,
                        tilo_action_types::ActionKind::Outside,
                    )
                    .map(|verdict| match verdict.answer() {
                        Answer::Allow => Reach::Allowed,
                        // The real ask path is a later diff: until then the ask is a refusal in
                        // words, so the effect does not wait with nothing on screen.
                        Answer::Ask => {
                            Reach::Refused(format!("{app} needs your OK to use {capability}"))
                        }
                        Answer::Deny => Reach::Refused(denied),
                    })
                }
                None => Some(Reach::Allowed),
            };
        };
        let earlier = crate::schema::earlier_ids();
        let cx = Context::at_time(tilo_clock::wall()).with_earlier_ids(&earlier);
        let node = TreePath::workspace(access.workspace()).app(app.to_owned());
        Some(
            if access
                .policy
                .grants
                .iter()
                .chain(&access.granted)
                .any(|grant| {
                    tilo_action_policy::roles::outside_denial_stops(grant, app, capability)
                        && grant.is_live(&cx)
                        && cx.covers(&grant.node, &node)
                })
            {
                Reach::Refused(denied)
            } else {
                Reach::Allowed
            },
        )
    }

    /// The role of whoever's delivered call runs is the one the device that admitted it carried
    /// ([`Self::carry_role`]). The role of the person at a window is what their device says, as
    /// everything they may do is: a window keeps no access of its own. A host that keeps the
    /// workspace's access (a workspace's records, the shell's own parts) answers by its policy
    /// instead.
    fn role_of(&self, who: &Actor) -> Option<Option<tilo_actions::policy::Role>> {
        if let Some(role) = self.state.borrow().carried_roles.get(who) {
            return Some(Some(*role));
        }
        if (self.access)().is_some() || *who != self.viewer {
            return None;
        }
        let verdicts = self.verdicts.borrow();
        let verdicts = verdicts.as_ref()?;
        Some(tilo_actions::shown::held_role(|question| {
            verdicts(&question.node, question.kind_needed).map(|verdict| verdict.answer())
        }))
    }

    /// The decision on the invoker's own call, with no code between them and the action: what
    /// their grants and the workspace's say alone.
    fn asks_first(&self, invoker: &Actor, action: &ActionInfo) -> bool {
        self.decide(invoker, &[], action) == Decision::Ask
    }

    fn decide(&self, invoker: &Actor, chain: &[ModuleHash], action: &ActionInfo) -> Decision {
        let (answer, device, _) = self.judged(invoker, chain, action);
        let decided = decision(answer.min(match device {
            DeviceSays::Nothing => Answer::Allow,
            DeviceSays::NotYet => Answer::Deny,
            DeviceSays::Said(verdict) => verdict.answer(),
        }));
        if decided != Decision::Deny {
            self.carry(invoker, action);
        }
        decided
    }

    fn undecided(&self, invoker: &Actor, chain: &[ModuleHash], action: &ActionInfo) -> bool {
        matches!(
            self.judged(invoker, chain, action),
            (answer, DeviceSays::NotYet, _) if answer != Answer::Deny
        )
    }

    /// Why the call is refused, where it is: the device's own answer when it refuses, which is
    /// what a window shows, and the workspace's rules otherwise.
    fn refused(
        &self,
        invoker: &Actor,
        chain: &[ModuleHash],
        action: &ActionInfo,
    ) -> Option<Refusal> {
        self.judged(invoker, chain, action).2
    }
}

impl TiloAuthority {
    /// A Shortcut's run that was let call `action`: what that action's own package code calls is
    /// what allowing it allows, at any depth.
    fn carry(&self, invoker: &Actor, action: &ActionInfo) {
        let mut state = self.state.borrow_mut();
        if state
            .runs
            .get(invoker)
            .is_none_or(|run| run.grant.is_none())
        {
            return;
        }
        let reached = state
            .reaches
            .get(&action.action)
            .cloned()
            .unwrap_or_default();
        state
            .carried
            .entry(invoker.clone())
            .or_default()
            .extend(reached);
    }
}

/// What the person's device says of a call made in their window.
#[derive(Clone, Debug, PartialEq, Eq)]
enum DeviceSays {
    /// Nothing: the call is not one the device bounds here (no window, an agent's, the app's
    /// own, a read, or one the dispatch already admitted).
    Nothing,
    /// It bounds the call and has not said yet.
    NotYet,
    /// What it said.
    Said(tilo_actions::shown::ActionVerdict),
}

impl TiloAuthority {
    /// What the window's own rules answer of `invoker`'s call of `action` through `chain`, and
    /// what the person's device says of it.
    #[expect(
        clippy::too_many_lines,
        reason = "one decision read in order: the node acted on, the person and their delegation, \
                  then each author of the code that led here"
    )]
    fn judged(
        &self,
        invoker: &Actor,
        chain: &[ModuleHash],
        action: &ActionInfo,
    ) -> (Answer, DeviceSays, Option<Refusal>) {
        // A resource the invoker may not read is none to act on: refused as one not there is,
        // naming nobody who could allow it.
        let target = action.target.as_ref().map(|target| &target.resource);
        if target.is_some_and(|at| !self.reads(invoker, at)) {
            return (Answer::Deny, DeviceSays::Nothing, None);
        }
        // A window on a device with no workspace reads its private store's policy as its
        // access: the same grants a joined window's device decides through.
        let access = self.local_access().or_else(|| (self.access)());
        let state = self.state.borrow();
        let workspace = access
            .as_ref()
            .map_or(NO_WORKSPACE, MemberAccess::workspace);
        // Every grant that speaks for this acting: the workspace's, and those the access itself
        // carries (a bot's own, made for its program).
        let held_grants: Vec<Grant> = access.as_ref().map_or_else(Vec::new, |access| {
            access
                .policy
                .grants
                .iter()
                .chain(&access.granted)
                .cloned()
                .collect()
        });
        let workspace_grants: &[Grant] = &held_grants;
        // The action is decided at the resource it is invoked on, when it addresses one: the
        // kind of that resource's type and the resource itself, as the change it makes is
        // claimed. An action that takes a union of types takes its kind from the argument,
        // which is the resource it acts on.
        let kind = action.target.as_ref().map_or_else(
            || {
                state
                    .kinds
                    .get(&action.action)
                    .cloned()
                    .unwrap_or_else(|| format!("tl.{}", action.app))
            },
            |target| target.kind.clone(),
        );
        let sealed =
            access.is_some() && collab_types::sealed_kind(action.app.as_str(), "").is_some();
        let at = |base: TreePath| {
            let node = base.app(action.app.to_string()).kind(kind.clone());
            match &action.target {
                // A resource stands where its own node stands: the document it is in, or, for an
                // item of it, the item under the app's resources, which is the node a share of that
                // item names. An action and the grant that lets a person write there read one node.
                Some(target) => match &target.resource.item {
                    Some(item) => node
                        .any(tilo_action_policy::Level::Resource)
                        .item(item.clone()),
                    None => node.resource(format!("tl:{}:{}", action.app, target.resource.doc)),
                },
                None if sealed => node.resource(""),
                None => node,
            }
            .action(
                state
                    .names
                    .get(&action.action)
                    .map_or(action.action.as_str(), String::as_str),
            )
        };
        let node = at(TreePath::workspace(workspace));
        let agent = state.agents.get(invoker);
        // Who the person is: the one an agent acts for, or the invoker; the person at the window
        // is the access's person.
        let person = match agent {
            Some(person) => person.as_deref(),
            None => invoker.member_id().and_then(MemberId::person_id),
        };
        let viewer = self.viewer.member_id().and_then(MemberId::person_id);
        let person = person.map(|person| match &access {
            Some(access) if Some(person) == viewer => access.person_id().unwrap_or_default(),
            _ => person,
        });
        // An app acting by itself (a migration of its package updating its documents, or one of
        // its triggers) is no person, and what it writes is decided where every write is: the
        // workspace's admission, by the grants naming the app (installing it gave it its own
        // records, which a member may take back). Nothing here stands in for that decision, as
        // with no member access; the package's code still bounds it.
        let alone = invoker.app().is_some();
        let person_party = match (&access, person, agent) {
            _ if alone => Party::default().owning(TreePath::root()),
            (Some(access), Some(person), _) => access.policy.party(person),
            // An agent nobody delegated: only what the workspace grants it.
            (Some(access), None, _) => grantee(invoker)
                .map_or_else(Party::default, |grantee| access.policy.party_of(grantee)),
            // No member access here: the API decides the person's own part.
            (None, _, _) => Party::default().owning(TreePath::root()),
        };
        // The access is the invoker's own (a person, an agent, a bot): it is what they may do,
        // the grants it carries included, and every part of the acting tree bounds it.
        let mut policy = match &access {
            Some(access) if !alone && access.acting.by == *invoker => access.authority(),
            _ => Policy::person(person_party),
        };
        // The agent acting: the invoker, or the one a Shortcut's run acts through (the agent that
        // saved it), whose own grants bound the run as they bound the agent.
        let run = state.runs.get(invoker);
        let delegate = match invoker.member_id() {
            Some(member) if member.is_agent() => Some(member),
            _ => run.and_then(|run| run.through.as_ref()),
        };
        let delegation = match (agent, person, delegate) {
            (Some(_), Some(person), Some(member)) => Some(
                tilo_member_types::Acting::member(member.clone())
                    .handed()
                    .acting_for(tilo_member_types::Acting::person(person))
                    .handed_preset(workspace),
            ),
            _ => None,
        };
        // Each author of the code that led here, once, with what it holds of its own. A block is
        // its writer's code. A package's code is the person running it, as trusted as the package
        // is: it asks before reaching outside unless the workspace grants the person that, and
        // code nobody installed asks before everything but its own documents.
        // Code run by no one a grant names (an automation's) holds nothing.
        let Some(runner) = person.map(Grantee::person).or_else(|| grantee(invoker)) else {
            return (Answer::Deny, DeviceSays::Nothing, Some(Refusal::Unnamed));
        };
        let mut authors: Vec<(Author, Vec<Grant>)> = Vec::new();
        for module in chain {
            let trusted = state.trusted.contains(module);
            let (author, own) = if let Some(writer) = module.writer() {
                let Some(writer_grantee) = grantee(&writer) else {
                    return (Answer::Deny, DeviceSays::Nothing, Some(Refusal::Unnamed));
                };
                let own = authorship::code_grants(workspace, &writer_grantee, trusted);
                (Author::Block(writer_grantee), own)
            } else {
                // The module that declares the action is the action's app, loaded here or not.
                let app = state.apps.get(module).cloned().unwrap_or_else(|| {
                    if *module == action.module {
                        action.app.to_string()
                    } else {
                        format!("tl-module:{}", module.0)
                    }
                });
                let mut own = authorship::code_grants(workspace, &runner, trusted);
                if action.own && *module == action.module {
                    own.push(package_records(workspace, &app, &runner));
                }
                (Author::Package(app), own)
            };
            match authors.iter_mut().find(|(known, _)| *known == author) {
                Some((_, held)) if trusted => held.extend(own),
                // An untrusted version of the same author asks for all of them.
                Some((_, held)) => *held = own,
                None => authors.push((author, own)),
            }
        }
        // A grant written under an id the app had before (`previously:`) is the app's.
        let earlier = crate::schema::earlier_ids();
        // A window's device decided an agent's call before it reached the window; elsewhere the
        // workspace's grants to the agent bound it here.
        let window = access.is_none() && self.verdicts.borrow().is_some();
        let delegate = delegate.and_then(|member| grantee(&Actor::Member(member.clone())));
        if let (false, Some(delegation), Some(agent)) = (window, &delegation, delegate) {
            // An agent is the pair of its id and its person: the grants naming that pair reach
            // it, never one for another person's agent of the same id.
            policy = policy.bounded_by(
                Party::new(vec![agent], &[])
                    .with_grants(workspace_grants)
                    .with_grants(delegation),
            );
        }
        for (author, own) in &authors {
            policy = policy.bounded_by(match author {
                // A block's author holds only what its code may.
                Author::Block(grantee) => authorship::code_party(grantee, own, &[]),
                // The workspace's grants to the person running a package bound its code too.
                Author::Package(_) => authorship::code_party(&runner, own, workspace_grants),
            });
        }
        let cx = Context::at_time(tilo_clock::wall()).with_earlier_ids(&earlier);
        let verdict = policy.decide(&node, action_kind(action.class), &cx);
        let answer = verdict.answer;
        // A Shortcut's run is decided within the rules its person saved with it, at any depth.
        // Its step itself (no code led to it) the runner decided within them, at the node the
        // catalogue names it by. What an action they allow calls through its own package code is
        // what allowing it allows ([`Self::carry`]); any other call is decided by the rules
        // themselves.
        let answer = match run.and_then(|run| run.grant.as_deref()) {
            None => answer,
            Some(rules) => {
                let carried = chain.is_empty()
                    || state
                        .carried
                        .get(invoker)
                        .is_some_and(|carried| carried.contains(&action.action));
                let within_rules = if carried {
                    Answer::Allow
                } else {
                    let grants = Rule::bound_grants(rules);
                    Party::new(vec![Rule::bound_grantee()], &grants)
                        .decide(&node, action_kind(action.class), &cx)
                        .answer
                };
                answer.min(within_rules)
            }
        };
        // A window's person: what their device says bounds what they change or reach outside from
        // the window. A read touches only what the device synced here. A call the dispatch
        // delivered was admitted on the caller's device, theirs or another member's.
        // What the device's verdict says, and who can allow a refusal, as the device said it.
        let device = match &*self.verdicts.borrow() {
            Some(verdicts)
                if window
                    && !alone
                    && agent.is_none()
                    && !action.admitted
                    && action.class != tilolang_runtime::meta::EffectClass::Read =>
            {
                verdicts(&at(TreePath::root()), action_kind(action.class))
                    .map_or(DeviceSays::NotYet, DeviceSays::Said)
            }
            _ => DeviceSays::Nothing,
        };
        // Who could allow a refusal the workspace's own rules gave: a member the deciding grant
        // names, or the workspace's owners. The person who owns the workspace can allow their
        // own rules themselves.
        let owners = access
            .as_ref()
            .map_or_else(Vec::new, |access| access.policy.owner_members());
        let actor = person.map(MemberId::person);
        let refusal = match &device {
            // The device refused it and the rules did not: its answer is what the window shows.
            DeviceSays::Said(tilo_actions::shown::ActionVerdict::Refused(refused))
                if answer != Answer::Deny =>
            {
                Some(refusal_of(refused.allow.clone()))
            }
            _ if answer == Answer::Deny => Some(refusal_of(tilo_actions::shown::allowance(
                &verdict,
                actor.as_ref(),
                owners,
            ))),
            _ => None,
        };
        (answer, device, refusal)
    }
}

/// The runtime's refusal from the device's answer: the kind and the members, never the rules.
fn refusal_of(allow: tilo_actions::shown::Allow) -> Refusal {
    match allow {
        tilo_actions::shown::Allow::Own => Refusal::Own,
        tilo_actions::shown::Allow::Members(members) => Refusal::Members(members),
        tilo_actions::shown::Allow::Unnamed => Refusal::Unnamed,
    }
}

#[cfg(test)]
mod tests {
    use tilolang_runtime::ids::AppId;

    use super::*;
    use tilo_action_policy::WorkspacePolicy;
    use tilo_action_policy::agent_answers::{self, AnswerScope};
    use tilo_action_types::ActionKind;
    use tilolang_runtime::meta::EffectClass;

    const WORKSPACE: &str = "workspace";
    const PERSON: &str = "ada";
    const APP: &str = "so.tilo.lang.todo";

    fn module() -> ModuleHash {
        ModuleHash("todo-v1".to_owned())
    }

    fn info(class: EffectClass, own: bool) -> ActionInfo {
        ActionInfo {
            action: "remove".to_owned(),
            app: AppId::from(APP),
            class,
            own,
            module: module(),
            target: None,
            admitted: false,
            contract: tilolang_runtime::authority::Contract::default(),
        }
    }

    impl TiloAuthority {
        fn load_trusted_app(&self, module: &ModuleHash, app: &str) {
            let mut state = self.state.borrow_mut();
            state.trusted.insert(module.clone());
            state.apps.insert(module.clone(), app.to_owned());
        }
    }

    fn authority(grants: Vec<Grant>) -> TiloAuthority {
        let mut policy = WorkspacePolicy::new(WORKSPACE, PERSON);
        policy.grants.extend(grants);
        let access = MemberAccess::person(policy, PERSON);
        let authority = TiloAuthority::new(Actor::from(MemberId::person(PERSON)), move || {
            Some(access.clone())
        });
        let mut state = authority.state.borrow_mut();
        state.trusted.insert(module());
        state.apps.insert(module(), APP.to_owned());
        drop(state);
        authority
    }

    tilo_test_env::scenario! {
        fn a_persons_access_and_the_workspaces_denials_decide;

        phase the_persons_agent_answer_denies_the_agent;
        {
            let answer = agent_answers::grant(
                WORKSPACE,
                ("helper", PERSON),
                (&AnswerScope::app(APP), ActionKind::Undoable),
                Answer::Deny,
                Grantee::person(PERSON),
            );
            let authority = authority(vec![answer]);
            authority.admit_agent(&Actor::from(MemberId::agent("helper", PERSON)), Some(PERSON));
            let agent = Actor::from(MemberId::agent("helper", PERSON));
            let own = info(EffectClass::Undoable, true);
            assert_eq!(authority.decide(&agent, &[], &own), Decision::Deny);
            assert_eq!(authority.decide(&agent, &[module()], &own), Decision::Deny);
            // The person at the window is not their agent.
            let me = Actor::from(MemberId::person(PERSON));
            assert_eq!(authority.decide(&me, &[module()], &own), Decision::Allow);
        }

        phase the_workspaces_denials_reach_the_runtime;
        {
            let me = Actor::from(MemberId::person("bob"));
            // Bob is no member: nothing he invokes runs.
            let authority = authority(Vec::new());
            let own = info(EffectClass::Undoable, true);
            assert_eq!(authority.decide(&me, &[module()], &own), Decision::Deny);
            // The owner runs their own app's code.
            assert_eq!(
                authority.decide(&Actor::from(MemberId::person(PERSON)), &[], &own),
                Decision::Allow
            );
        }

        phase without_a_access_the_bounds_still_decide;
        {
            let authority = TiloAuthority::new(Actor::from(MemberId::person(PERSON)), || None);
            authority.admit_agent(&Actor::from(MemberId::agent("helper", PERSON)), Some(PERSON));
            let agent = Actor::from(MemberId::agent("helper", PERSON));
            assert_eq!(
                authority.decide(&agent, &[], &info(EffectClass::Outside, true)),
                Decision::Ask
            );
            let me = Actor::from(MemberId::person(PERSON));
            let stranger = ModuleHash::written_by(&Actor::from(MemberId::person("stranger")));
            assert_eq!(
                authority.decide(&me, &[stranger], &info(EffectClass::Undoable, false)),
                Decision::Ask
            );
            assert_eq!(
                authority.decide(&me, &[], &info(EffectClass::Undoable, true)),
                Decision::Allow
            );
        }

        // A window on a device with no workspace decides through the same policy a joined
        // window's device uses, over its private store: the app and the packages it is made with
        // are the person's own records, held by the Owner role as a workspace's owner holds
        // them; their network and outside capabilities are the launch's decision, and another
        // app's records and another workspace's nodes no grant names.
        phase a_local_window_decides_its_private_store;
        {
            use tilo_actions::shown::{
                ActionDecision, ActionVerdict, NETWORK_REFUSED, NOT_HERE, REACH_REFUSED, REFUSED,
                ShownAction,
            };
            const MADE_WITH: &str = "so.tilo.lang.discussion";
            let authority = TiloAuthority::new(Actor::from(MemberId::person(PERSON)), || None);
            authority.as_local_window([APP.to_owned(), MADE_WITH.to_owned()], Vec::new());
            let said = |action: ShownAction| authority.shown_verdict(&action);
            let why = |action: ShownAction| match said(action) {
                ActionVerdict::Refused(refusal) => refusal.why,
                other => panic!("not refused: {other:?}"),
            };
            assert_eq!(
                said(ShownAction::app(APP, ActionKind::Undoable)),
                ActionVerdict::Allowed,
                "the app's own records are the person's"
            );
            assert_eq!(
                said(ShownAction::app(MADE_WITH, ActionKind::Undoable)),
                ActionVerdict::Allowed,
                "a package the app is made with is its own"
            );
            assert_eq!(
                why(ShownAction::app("so.tilo.tasks", ActionKind::Undoable)),
                REFUSED,
                "another app's records are by grant"
            );
            assert_eq!(
                why(ShownAction::network(APP)),
                NETWORK_REFUSED,
                "the net is the launch's decision, and this launch granted none"
            );
            assert_eq!(why(ShownAction::network(MADE_WITH)), NETWORK_REFUSED);
            assert_eq!(
                why(ShownAction::reach(APP, "smtp.send")),
                REACH_REFUSED,
                "an outside capability of the app's is the launch's decision, and it decided none"
            );
            let elsewhere = ShownAction {
                workspace: Some("another".to_owned()),
                ..ShownAction::app(APP, ActionKind::Undoable)
            };
            assert_eq!(
                why(elsewhere),
                NOT_HERE,
                "a node kept in a workspace this device is not in is not here"
            );
            // What the launch decided stands as a device's answer would.
            authority.as_local_window(
                [APP.to_owned()],
                vec![ActionDecision {
                    action: ShownAction::network(APP),
                    verdict: ActionVerdict::Allowed,
                }],
            );
            assert_eq!(said(ShownAction::network(APP)), ActionVerdict::Allowed);
            // The same authority decides the calls made from the window.
            let me = Actor::from(MemberId::person(PERSON));
            assert_eq!(
                authority.decide(&me, &[module()], &info(EffectClass::Undoable, true)),
                Decision::Allow,
                "the window's own records are the person's to write"
            );
            assert_eq!(
                authority.decide(&me, &[module()], &info(EffectClass::Outside, true)),
                Decision::Ask,
                "the app's code asks before reaching outside, as in a workspace"
            );
        }

        // A window on a device with no workspace answers what its person's code calls as their
        // own workspace answers its owner: the Owner role holds the store, so the code they run
        // holds what code may do by itself, and reaching outside asks in both.
        phase a_local_window_answers_as_its_owners_workspace;
        {
            let me = Actor::from(MemberId::person(PERSON));
            let agent = Actor::from(MemberId::agent("helper", PERSON));
            let workspace = authority(Vec::new());
            let local = TiloAuthority::new(me.clone(), || None);
            local.load_trusted_app(&module(), APP);
            local.as_local_window([APP.to_owned()], Vec::new());
            for authority in [&workspace, &local] {
                authority.admit_agent(&agent, Some(PERSON));
            }
            // The person and the agent acting for them; through the app's code, and with no code
            // in the chain at all (a call made of the action itself).
            for invoker in [&me, &agent] {
                for chain in [vec![module()], Vec::new()] {
                    for class in [EffectClass::Read, EffectClass::Undoable, EffectClass::Outside] {
                        for own in [true, false] {
                            let call = info(class, own);
                            assert_eq!(
                                local.decide(invoker, &chain, &call),
                                workspace.decide(invoker, &chain, &call),
                                "{class:?} (own: {own}) by {invoker:?} through {} answers as in \
                                 the owner's workspace",
                                if chain.is_empty() { "no code" } else { "the app's code" }
                            );
                        }
                    }
                }
            }
            assert_eq!(
                local.decide(&me, &[module()], &info(EffectClass::Outside, true)),
                Decision::Ask,
                "reaching outside asks"
            );
        }
    }

    tilo_test_env::scenario! {
        fn untrusted_code_and_reaching_outside_ask;

        phase an_agent_asks_before_reaching_outside_until_its_person_answers;
        {
            let authority = authority(Vec::new());
            authority.admit_agent(&Actor::from(MemberId::agent("helper", PERSON)), Some(PERSON));
            let agent = Actor::from(MemberId::agent("helper", PERSON));
            let outside = info(EffectClass::Outside, true);
            assert_eq!(authority.decide(&agent, &[], &outside), Decision::Ask);
            let undoable = info(EffectClass::Undoable, true);
            assert_eq!(authority.decide(&agent, &[], &undoable), Decision::Allow);
        }

        phase code_of_an_untrusted_author_asks;
        {
            let authority = authority(Vec::new());
            let me = Actor::from(MemberId::person(PERSON));
            let stranger = ModuleHash::written_by(&Actor::from(MemberId::person("stranger")));
            let foreign = info(EffectClass::Undoable, false);
            assert_eq!(
                authority.decide(&me, std::slice::from_ref(&stranger), &foreign),
                Decision::Ask
            );
            let unknown = ModuleHash("someone-elses".to_owned());
            assert_eq!(authority.decide(&me, &[unknown], &foreign), Decision::Ask);
            authority.trust(&stranger);
            assert_eq!(
                authority.decide(&me, &[stranger], &foreign),
                Decision::Allow
            );
        }

        phase a_trusted_modules_own_action_is_allowed;
        {
            let authority = authority(Vec::new());
            let me = Actor::from(MemberId::person(PERSON));
            let own = info(EffectClass::Undoable, true);
            assert_eq!(authority.decide(&me, &[module()], &own), Decision::Allow);
            // Nor does a block beside it add an author of its own.
            assert_eq!(
                authority.decide(&me, &[module(), module()], &own),
                Decision::Allow
            );
            // Untrusted, it is still an author of its own documents.
            authority.revoke(&module());
            assert_eq!(authority.decide(&me, &[module()], &own), Decision::Allow);
            let foreign = info(EffectClass::Undoable, false);
            assert_eq!(authority.decide(&me, &[module()], &foreign), Decision::Ask);
        }

        phase outside_from_a_strangers_code_asks;
        {
            let authority = authority(Vec::new());
            let me = Actor::from(MemberId::person(PERSON));
            let stranger = ModuleHash::written_by(&Actor::from(MemberId::person("stranger")));
            let outside = info(EffectClass::Outside, false);
            assert_eq!(authority.decide(&me, &[stranger], &outside), Decision::Ask);
            // Trusted code reaching outside asks too, unless the workspace grants the person that.
            assert_eq!(
                authority.decide(&me, &[module()], &info(EffectClass::Outside, true)),
                Decision::Ask
            );
        }

        phase the_owners_own_package_asks_before_reaching_outside_until_the_workspace_grants_it;
        {
            let me = Actor::from(MemberId::person(PERSON));
            let outside = info(EffectClass::Outside, true);
            // Owning the workspace lets the person do anything there, but not their package's code
            // reaching outside unasked.
            assert_eq!(
                authority(Vec::new()).decide(&me, &[module()], &outside),
                Decision::Ask
            );
            // A grant to the person over the whole workspace does not answer for the code either.
            let everything = Grant::new(
                "ada-everything",
                Grantee::person(PERSON),
                TreePath::workspace(WORKSPACE),
                tilo_action_types::KindSet::ALL,
                Answer::Allow,
                Grantee::person(PERSON),
            );
            assert_eq!(
                authority(vec![everything]).decide(&me, &[module()], &outside),
                Decision::Ask
            );
            // The workspace letting the person reach outside from this app does.
            let sends = Grant::new(
                "ada-sends",
                Grantee::person(PERSON),
                TreePath::workspace(WORKSPACE).app(APP),
                tilo_action_types::KindSet::OUTSIDE,
                Answer::Allow,
                Grantee::person(PERSON),
            );
            assert_eq!(
                authority(vec![sends]).decide(&me, &[module()], &outside),
                Decision::Allow
            );
        }

        phase a_packages_declared_hosts_are_shown_and_the_workspace_may_take_one_back;
        {
            let authority = TiloAuthority::new(Actor::from(MemberId::person(PERSON)), || None);
            let meta = Meta {
                app: APP.to_owned(),
                web: vec!["example.com".to_owned(), "*.rss.org".to_owned()],
                ..Meta::default()
            };
            authority.load(&module(), &meta);
            // What an install shows: the hosts the package's header declares.
            assert_eq!(
                authority.web_grants(),
                vec![(
                    APP.to_owned(),
                    vec!["example.com".to_owned(), "*.rss.org".to_owned()]
                )]
            );
            let other = Meta {
                app: "so.tilo.notes".to_owned(),
                ..Meta::default()
            };
            authority.load(&ModuleHash("notes-v1".to_owned()), &other);
            assert_eq!(
                authority.web_grants().len(),
                1,
                "a package declaring none grants none"
            );
            // The workspace takes one host away: the request is refused, and the install says so.
            assert!(authority.may_fetch(APP, "example.com"));
            authority.revoke_web(APP, "Example.COM");
            assert!(!authority.may_fetch(APP, "example.com"));
            assert_eq!(
                authority.web_grants(),
                vec![(APP.to_owned(), vec!["*.rss.org".to_owned()])]
            );
            // Declared or not, a host the workspace did not take away is the package's own to refuse.
            assert!(authority.may_fetch(APP, "not.declared.example"));
            // Reloading the package keeps the revocation, and the workspace may hand it back.
            authority.load(&module(), &meta);
            assert!(!authority.may_fetch(APP, "example.com"));
            authority.grant_web(APP, "example.com");
            assert!(authority.may_fetch(APP, "example.com"));
            assert_eq!(
                authority.web_grants(),
                vec![(
                    APP.to_owned(),
                    vec!["example.com".to_owned(), "*.rss.org".to_owned()]
                )]
            );
        }
    }

    /// A workspace's denial of one outside capability stops that capability alone; a denial that
    /// names none stops the app's whole outside reach.
    #[test]
    fn a_capabilitys_denial_stops_that_capability_alone() {
        let deny = |id: &str| {
            Grant::new(
                id,
                Grantee::app(APP),
                TreePath::workspace(WORKSPACE).app(APP),
                tilo_action_types::KindSet::OUTSIDE,
                Answer::Deny,
                Grantee::person(PERSON),
            )
        };
        let with = |grants: Vec<Grant>| {
            let authority = authority(grants);
            authority.state.borrow_mut().outside.insert(
                APP.to_owned(),
                ["imap.search".to_owned(), "smtp.send".to_owned()]
                    .into_iter()
                    .collect(),
            );
            authority
        };
        let one = with(vec![deny(&format!("outside:{APP}:smtp.send"))]);
        assert_eq!(
            one.may_reach(APP, "smtp.send").map(|r| r.allows()),
            Some(false),
            "the denied one stops"
        );
        assert_eq!(
            one.may_reach(APP, "imap.search").map(|r| r.allows()),
            Some(true),
            "the app's other capability still goes"
        );
        let whole = with(vec![deny("mail-denied")]);
        assert_eq!(
            whole.may_reach(APP, "smtp.send").map(|r| r.allows()),
            Some(false)
        );
        assert_eq!(
            whole.may_reach(APP, "imap.search").map(|r| r.allows()),
            Some(false)
        );
        // A capability no package declared never goes, granted or not.
        assert_eq!(
            with(Vec::new())
                .may_reach(APP, "music.stream")
                .map(|r| r.allows()),
            Some(false)
        );
    }

    /// A window on a device with no workspace reaches outside only through what its launch
    /// decided, as a workspace owner's window does after its launch: a launch that decided none
    /// reaches nothing, and one that decided a capability reaches that one alone.
    #[test]
    fn a_local_window_reaches_only_what_its_launch_decided() {
        use tilo_actions::shown::{ActionDecision, ActionVerdict, ShownAction};
        let authority = TiloAuthority::new(Actor::from(MemberId::person(PERSON)), || None);
        authority.state.borrow_mut().outside.insert(
            APP.to_owned(),
            ["imap.search".to_owned(), "smtp.send".to_owned()]
                .into_iter()
                .collect(),
        );
        authority.as_local_window([APP.to_owned()], Vec::new());
        assert_eq!(
            authority.may_reach(APP, "smtp.send").map(|r| r.allows()),
            Some(false),
            "a launch that decided none reaches nothing"
        );
        authority.as_local_window(
            [APP.to_owned()],
            vec![ActionDecision {
                action: ShownAction::reach(APP, "smtp.send"),
                verdict: ActionVerdict::Allowed,
            }],
        );
        assert_eq!(
            authority.may_reach(APP, "smtp.send").map(|r| r.allows()),
            Some(true),
            "what the launch decided goes"
        );
        assert_eq!(
            authority.may_reach(APP, "imap.search").map(|r| r.allows()),
            Some(false),
            "a capability the launch did not decide stays"
        );
    }

    /// A decided ask neither waits nor refuses silently: until a real ask path exists it is a
    /// refusal in words, naming the capability the person must OK.
    #[test]
    fn a_decided_ask_is_a_refusal_in_words() {
        let authority = TiloAuthority::new(Actor::from(MemberId::person(PERSON)), || None);
        authority.state.borrow_mut().outside.insert(
            APP.to_owned(),
            ["youtube.search".to_owned()].into_iter().collect(),
        );
        authority.set_verdicts(Rc::new(|_, _| {
            Some(tilo_actions::shown::ActionVerdict::AsksFirst)
        }));
        assert_eq!(
            authority.may_reach(APP, "youtube.search"),
            Some(Reach::Refused(format!(
                "{APP} needs your OK to use youtube.search"
            )))
        );
    }

    #[test]
    fn grants_on_the_earlier_id_decide_for_the_renamed_app() {
        const TASKS: &str = "so.tilo.lang.tasks";
        crate::schema::register_previously(TASKS, &[APP.to_owned()]);
        let tasks = ModuleHash("tasks-v2".to_owned());
        let action = |class| ActionInfo {
            action: "remove".to_owned(),
            app: AppId::from(TASKS),
            class,
            own: true,
            module: tasks.clone(),
            target: None,
            admitted: false,
            contract: tilolang_runtime::authority::Contract::default(),
        };
        let renamed = |grants: Vec<Grant>| {
            let authority = authority(grants);
            let mut state = authority.state.borrow_mut();
            state.trusted.insert(tasks.clone());
            state.apps.insert(tasks.clone(), TASKS.to_owned());
            drop(state);
            authority
        };
        let own = action(EffectClass::Undoable);
        let me = Actor::from(MemberId::person(PERSON));
        assert_eq!(
            renamed(Vec::new()).decide(&me, std::slice::from_ref(&tasks), &own),
            Decision::Allow
        );

        // The person's answer for their agent on Todo holds on Tasks.
        let answer = agent_answers::grant(
            WORKSPACE,
            ("helper", PERSON),
            (&AnswerScope::app(APP), ActionKind::Undoable),
            Answer::Deny,
            Grantee::person(PERSON),
        );
        let authority = renamed(vec![answer]);
        authority.admit_agent(
            &Actor::from(MemberId::agent("helper", PERSON)),
            Some(PERSON),
        );
        let agent = Actor::from(MemberId::agent("helper", PERSON));
        assert_eq!(
            authority.decide(&agent, std::slice::from_ref(&tasks), &own),
            Decision::Deny
        );
        // A grant on Todo's node, `workspace/app:todo/**` (the workspace root's path), decides for a
        // member on Tasks.
        let mut policy = WorkspacePolicy::new(WORKSPACE, PERSON);
        let node_denied = Grant::new(
            "no-todo-for-bob",
            Grantee::person("bob"),
            TreePath::workspace(WORKSPACE).app(APP).rest(),
            tilo_action_types::KindSet::ALL,
            Answer::Deny,
            Grantee::person(PERSON),
        );
        let editor = Grant::new(
            "bob-edits",
            Grantee::person("bob"),
            TreePath::workspace(WORKSPACE),
            tilo_action_types::KindSet::ALL,
            Answer::Allow,
            Grantee::person(PERSON),
        );
        policy.grants.extend([node_denied.clone(), editor.clone()]);
        let stored = policy.grants.clone();
        let access = MemberAccess::person(policy.clone(), "bob");
        let bob = TiloAuthority::new(Actor::from(MemberId::person("bob")), move || {
            Some(access.clone())
        });
        bob.load_trusted_app(&tasks, TASKS);
        assert_eq!(
            bob.decide(
                &Actor::from(MemberId::person("bob")),
                std::slice::from_ref(&tasks),
                &own
            ),
            Decision::Deny
        );
        // Another app of the workspace is not Todo's.
        let notes = ActionInfo {
            app: AppId::from("so.tilo.notes"),
            ..action(EffectClass::Undoable)
        };
        assert_eq!(
            bob.decide(&Actor::from(MemberId::person("bob")), &[], &notes),
            Decision::Allow
        );
        // Nothing stored was rewritten: the grants name Todo as they did.
        assert_eq!(policy.grants, stored);
        assert!(stored.contains(&node_denied) && stored.contains(&editor));
    }

    /// A Shortcut's run is decided within the rules its person saved with it at every depth, not
    /// only at its steps: what the action they allowed calls through its own code runs, and a
    /// call beyond the rules is refused though the person may make it.
    #[test]
    fn a_shortcuts_run_calls_nothing_beyond_its_saved_rules() {
        let authority = authority(Vec::new());
        let run = Actor::Automation(tilo_member_types::AutomationId::new("reminder"));
        let allowed = Rule::new(
            TreePath::workspace(WORKSPACE)
                .app(APP)
                .kind(format!("tl.{APP}"))
                .action("remove"),
            tilo_action_types::KindSet::ALL,
            Answer::Allow,
        );
        authority.admit_agent(&run, Some(PERSON));
        authority.admit_run(
            &run,
            crate::publish::ShortcutRun {
                through: None,
                grant: Some(vec![allowed]),
            },
        );
        // What `remove`'s own code calls, as its package declares.
        authority
            .state
            .borrow_mut()
            .reaches
            .insert("remove".to_owned(), vec!["purge".to_owned()]);
        let call = |action: &str| ActionInfo {
            action: action.to_owned(),
            ..info(EffectClass::Undoable, true)
        };
        let person = Actor::from(MemberId::person(PERSON));
        assert_eq!(
            authority.decide(&person, &[module()], &call("add")),
            Decision::Allow
        );
        // Before `remove` runs, what it calls is the rules' to decide, as any call is.
        assert_eq!(
            authority.decide(&run, &[module()], &call("purge")),
            Decision::Deny
        );
        assert_eq!(
            authority.decide(&run, &[module()], &call("remove")),
            Decision::Allow,
            "a call the rules allow runs at any depth"
        );
        assert_eq!(
            authority.decide(&run, &[module()], &call("purge")),
            Decision::Allow
        );
        assert_eq!(
            authority.decide(&run, &[module()], &call("add")),
            Decision::Deny,
            "a nested call beyond the run's rules is refused, though its person may make it"
        );
    }
}
