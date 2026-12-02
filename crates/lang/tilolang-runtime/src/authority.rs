//! The `Authority` trait: how the runtime asks the platform's policy.
//!
//! Before it runs an action on anyone's behalf (a press, a step of a run, a block), the runtime
//! asks the authority with the invoker, the authorship chain (every code author between the
//! invoker and the action) and what the action is. The answer is Allow, Ask or Deny; Ask
//! suspends the invocation as a suggestion. The rules are authority.md's; the platform decides
//! them in its one policy (`tilolang_tilo::authority::TiloAuthority`, over `tilo_action_policy`).

use crate::ids::{ActionId, Actor, AppId, MemberId, ModuleHash};
use crate::meta::{ActionMeta, EffectClass};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

/// Why the authority refuses a call, as far as a control needs to say who can allow it: never
/// the rules themselves. A refusal names the kind and the members who can allow it; a window
/// names them through the members it can read, and says "a workspace owner" where it cannot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The person turned it off themselves, in their own settings.
    Own,
    /// The workspace's rule: these members can allow it, by id.
    Members(Vec<MemberId>),
    /// The authority cannot say who can allow it.
    Unnamed,
}

/// What the authority needs to know about the action being invoked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionInfo {
    pub action: ActionId,
    pub app: AppId,
    pub class: EffectClass,
    /// The module that wrote the action expression is the module that declares the action.
    pub own: bool,
    /// The module that declares the action.
    pub module: ModuleHash,
    /// The resource the invocation acts on, when it addresses one: its published id and the
    /// kind of its type. The authority decides the action at that node, as the change it makes
    /// is claimed there.
    pub target: Option<ActionTarget>,
    /// The dispatch delivered the call, admitted for its invoker on their device: what that
    /// device says of them was said there. A call made in the process itself (a press in the
    /// window, what code calls on the way) was not.
    pub admitted: bool,
    /// What the action's signed contract says a call of it asks of the person, apart from any
    /// grant: the policy decides whether they may, this whether they mean to.
    pub contract: Contract,
}

/// What an action's signed contract says of a call of it, as the package declares it: whether it
/// destroys something and whether it leaves the system for good. Read once from the action's
/// declaration ([`Contract::of`]) and carried with every call of it, so the decision of a call and
/// the invocation the dispatch is sent read the same declaration, and its published contract says
/// the same ([`ActionMeta::confirms`]).
///
/// A tilolang action declares nothing privileged: no flag stands for it here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Contract {
    /// It destroys something (`destructive action`).
    pub destructive: bool,
    /// It leaves the workspace, itself or through an own action it calls: it hands data to
    /// another party or service (it shares, sends, mails, uploads or publishes). Nothing brings
    /// that back, so even the person's own press of it asks first, and their yes to another
    /// action never covers it. Reaching the person's own device (a copy to its clipboard, an
    /// export to its disk) does not leave: their proven press of that is their yes, though an
    /// agent's or an unproven call of it still asks. Where such a copy goes on its own
    /// afterwards (a clipboard that syncs elsewhere) is not this action's leaving.
    pub leaves: bool,
}

impl Contract {
    /// What `meta` declares.
    #[must_use]
    pub fn of(meta: &ActionMeta) -> Self {
        Self {
            destructive: meta.role.as_deref() == Some("destructive"),
            leaves: meta.leaves,
        }
    }
}

impl ActionInfo {
    /// What a person's own press of the action waits for, by its contract: the reading its
    /// published contract and catalogue offer say ([`ActionMeta::confirms`]).
    #[must_use]
    pub fn confirms(&self) -> tilolang::types::Confirms {
        tilolang::meta::confirms(self.class, self.contract.destructive, self.contract.leaves)
    }
}

/// A resource an action is invoked on, as the policy names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionTarget {
    /// The document it stands in, published (`tl:<app>:<doc>`).
    pub document: String,
    /// The item, when the resource is one of its document's; `None` for the document itself.
    pub item: Option<String>,
    /// The kind of its type (`tl.<app>.<Type>`).
    pub kind: String,
}

/// What an authority says of an app's outside reach: whether the effect its code queued may go,
/// or the words a person reads for why it stays. A decided ask is a refusal in words until a real
/// ask path exists, so an effect neither waits forever nor refuses silently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    /// It may go, and reaches the sink.
    Allowed,
    /// It stays, and this is what the person reads.
    Refused(String),
}

impl Reach {
    /// Whether the effect may go.
    #[must_use]
    pub fn allows(&self) -> bool {
        matches!(self, Self::Allowed)
    }
}

pub trait Authority {
    /// `chain` is the authorship chain, outermost first: each code author between the
    /// invoker and the action. It is empty for a call made straight by an actor.
    fn decide(&self, invoker: &Actor, chain: &[ModuleHash], action: &ActionInfo) -> Decision;

    /// Whether `invoker`'s call of `action` through `chain` waits on their device, which has not
    /// said yet what they may do of it, while nothing here refuses it: the call goes to the
    /// dispatch, which decides it on the device and runs it, asks them, or refuses it there. A
    /// runtime whose person's device decides nothing here has none.
    fn undecided(&self, invoker: &Actor, chain: &[ModuleHash], action: &ActionInfo) -> bool {
        let _ = (invoker, chain, action);
        false
    }

    /// Why `invoker`'s call of `action` through `chain` is refused, where the authority can say:
    /// whose rule refused it, and the members who can allow it. `None` when it is not refused,
    /// or the authority does not say.
    fn refused(
        &self,
        invoker: &Actor,
        chain: &[ModuleHash],
        action: &ActionInfo,
    ) -> Option<Refusal> {
        let _ = (invoker, chain, action);
        None
    }

    /// Whether a rule asks `invoker` first before `action` runs: one of their own, or the
    /// workspace's for them, apart from what the code that led there may do. A person's own
    /// press answers what its code asks (they pressed it); only such a rule waits for their yes
    /// on the system's confirm. A runtime without a platform has no such rules.
    fn asks_first(&self, invoker: &Actor, action: &ActionInfo) -> bool {
        let _ = (invoker, action);
        false
    }

    /// Whether the workspace still lets `app`'s code reach `host` with `uses web`. What the
    /// package declares is checked before this ([`crate::web::granted`]); a workspace that
    /// revoked a host refuses it here, and the request answers as a value.
    fn may_fetch(&self, _app: &str, _host: &str) -> bool {
        true
    }

    /// Whether `app` may carry out the outside effect `capability` (`smtp.send`) that the
    /// workspace queued: what the workspace granted it, judged when the effect is carried out
    /// rather than when it is queued. An entry the workspace does not let the app carry out
    /// settles as refused, and never reaches the sink. `None` while whoever decides it has not
    /// said yet: the entry stays queued until they do.
    /// What `app` may do with the outside effect `capability` (`smtp.send`) that its code queued:
    /// the workspace's say, judged when the effect is carried out rather than when it is queued.
    /// [`Reach::Refused`] carries the words a person reads. `None` while whoever decides it has
    /// not said yet: the entry stays queued until they do.
    fn may_reach(&self, _app: &str, _capability: &str) -> Option<Reach> {
        Some(Reach::Allowed)
    }

    /// The role `who` holds in the workspace, where whoever decides here said it: `Some(None)`
    /// for someone given none. `None` where this authority says nothing of roles, and the
    /// workspace's policy the host gave answers instead ([`crate::Runtime::set_member_policy`]).
    fn role_of(&self, _who: &Actor) -> Option<Option<tilo_actions::policy::Role>> {
        None
    }
}
