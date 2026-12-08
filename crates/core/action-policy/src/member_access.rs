//! One acting's access in one workspace, as owned data a host hands to an action API
//! or an app: who acted, the workspace's policy, and the grants the host made
//! for the acting's software.

use crate::ActingPolicy as _;
use serde::{Deserialize, Serialize};

use crate::{Answer, Authority, Context, Grant, TreePath, Verdict, WorkspacePolicy};
use tilo_action_types::ActionKind;
use tilo_clock::time::SystemTime;
use tilo_member_types::{Acting, Actor, MemberId};

/// Who made a change and what they may do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberAccess {
    pub acting: Acting,
    /// Shared, not copied: a host keeps every member device's access in a
    /// workspace, and each holds the workspace's whole policy, so a copy each
    /// made one more member cost a copy of every member's policy. Encoded as
    /// the policy itself.
    pub policy: std::sync::Arc<WorkspacePolicy>,
    /// The grants the host made for the acting's software nodes: an agent's
    /// turn, an automation's steps.
    #[serde(default)]
    pub granted: Vec<Grant>,
    /// The resource kinds the app in `acting` declares: what it may reach in
    /// its own node. `None` where the host does not hold its manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_kinds: Option<Vec<String>>,
    /// The one workspace the device this access is reaches, by its id, when its person's root
    /// confined it to one (a workspace's VM); `None` for a device that reaches every workspace
    /// its person's grants let it. Written always, so no reader takes an access that says it for
    /// one that does not.
    #[serde(default)]
    pub confined_to: Option<String>,
    /// The rules its person saved with the Shortcut whose run this acting is, as grants
    /// ([`crate::Rule::bound_grants`]): every action it takes is decided within them
    /// ([`Authority::within_shortcut`]). Set only in process by the host deciding the run, from
    /// its caller; never encoded, so no access read from elsewhere says it is bounded or not.
    #[serde(skip)]
    pub shortcut: Option<Vec<Grant>>,
    /// What the app in `acting` may reach, where the device deciding holds it to that: a call
    /// another of the person's devices sent through the app is decided within these grants as
    /// well ([`Authority::within_app_reach`]). Set only in process by the host deciding it, from
    /// its own workspace's grants naming the app; never encoded.
    #[serde(skip)]
    pub app_reach: Option<Vec<Grant>>,
    /// The image of the program the acting is, and whether its person gave that program a grant
    /// in any workspace: it is held to what they gave it ([`Authority::with_program`]). Set only
    /// in process by the host deciding it, from its caller; never encoded.
    #[serde(skip)]
    pub program: Option<(crate::Grantee, bool)>,
}

impl MemberAccess {
    /// `acting` in the workspace `policy` names.
    #[must_use]
    pub fn new(policy: impl Into<std::sync::Arc<WorkspacePolicy>>, acting: Acting) -> Self {
        let policy: std::sync::Arc<WorkspacePolicy> = policy.into();
        Self {
            granted: acting.handed_preset(&policy.workspace),
            acting,
            policy,
            app_kinds: None,
            confined_to: None,
            shortcut: None,
            app_reach: None,
            program: None,
        }
    }

    /// A person acting as themselves.
    #[must_use]
    #[track_caller]
    pub fn person(
        policy: impl Into<std::sync::Arc<WorkspacePolicy>>,
        person: impl Into<tilo_member_types::PersonId>,
    ) -> Self {
        Self::new(policy, Acting::person(person))
    }

    /// The same person, acting as `actor` for them, carrying `grants`.
    #[must_use]
    pub fn acting_as(
        mut self,
        actor: tilo_member_types::Actor,
        grants: impl IntoIterator<Item = Grant>,
    ) -> Self {
        let person = self.person_id().map(str::to_owned);
        let foreign_device = self.acting.foreign_device;
        self.acting = match (&actor, person) {
            (
                tilo_member_types::Actor::Member(tilo_member_types::MemberId::Person(_)) | _,
                Some(person),
            ) => Acting::from(actor).acting_for(Acting::person(person)),
            (
                tilo_member_types::Actor::Member(tilo_member_types::MemberId::Person(_)) | _,
                None,
            ) => actor.into(),
        };
        self.acting.foreign_device = foreign_device;
        self.granted.extend(grants);
        self
    }

    /// This access's policy, with `acting` as who acts: `None` when the
    /// acting is not bounded by the person this access is. Every person in
    /// the tree bounds what it may do, so an agent answering someone else for
    /// this access's person ([`Acting::agent_of`]) does no more than either.
    /// The grants the acting's software carries are the caller's to give
    /// ([`Self::granted`]).
    #[must_use]
    pub fn as_acting(mut self, acting: Acting) -> Option<Self> {
        let person = self.person_id()?;
        if !acting.people().contains(&person) {
            return None;
        }
        self.granted
            .extend(acting.handed_preset(&self.policy.workspace));
        self.acting = acting;
        Some(self)
    }

    /// This access as a change naming `invoker` (who made it) is decided,
    /// signed by the device this access is: the invoker's whole tree, bounded
    /// by the signer, every node allowing it ([`Acting::signed_by`]). `None`
    /// when this device may not write for the member `invoker` names
    /// ([`Self::may_write_for`]).
    #[must_use]
    pub fn invoked_by(&self, invoker: &Acting) -> Option<Self> {
        if !self.may_write_for(invoker) {
            return None;
        }
        let acting = invoker.clone().signed_by(&self.acting);
        let mut access = self.clone();
        access
            .granted
            .extend(acting.handed_preset(&self.policy.workspace));
        access.acting = acting;
        Some(access)
    }

    /// Whether a change this device signed may name `invoker` as having made
    /// it: the member is the device's own person, or an agent it runs. The
    /// device's certificate is what says whose it is ([`Self::acting`] is
    /// built from it); this decides the member against it, once for every
    /// receiver. A bot, an automation, an app or a visitor's page acts for this
    /// device's own person or for nobody, through agents it runs: a change that
    /// counts as another person's carries that person's own signed call, which
    /// their access decides, or is the run of an automation that person saved,
    /// which the access of the person its signed record names decides. A device
    /// confined to another workspace than this access's writes for no one here
    /// ([`Self::confined_to`]).
    #[must_use]
    pub fn may_write_for(&self, invoker: &Acting) -> bool {
        if !self.reaches_its_workspace() {
            return false;
        }
        let Some(person) = self.acting.people().first().copied() else {
            // A device acting as nobody (an app's own key) claims no member:
            // its grants decide, as they always did.
            return true;
        };
        let for_own_person = invoker.people().iter().all(|named| *named == person);
        match &invoker.by {
            Actor::Member(MemberId::Person(named)) => {
                // An agent's own key never stands for the person it works for.
                !self.acting.is_agent() && named.as_str() == person && for_own_person
            }
            Actor::Member(MemberId::Agent { id, person: own }) => {
                // An agent of this device's person (and any sub-agent chain under them) may write
                // its own turns, including turns answering another workspace member (`acting_for`
                // includes both the asker and the agent's owner): `Authority::of_acting` intersects
                // every person and agent in the chain, so the write never exceeds either person.
                self.runs_agent(id, own.as_str())
                    && (for_own_person || invoker.people().contains(&person))
                    && invoker
                        .nodes()
                        .into_iter()
                        .filter_map(|node| node.member_id().and_then(MemberId::as_agent))
                        .all(|(agent, owner)| self.runs_agent(agent, owner.as_str()))
            }
            Actor::Member(MemberId::Bot(_))
            | Actor::App(_)
            | Actor::Automation(_)
            | Actor::Visitor(_) => {
                // An agent's own key runs no software for its person: what it runs acts as it.
                !self.acting.is_agent()
                    && for_own_person
                    && invoker
                        .nodes()
                        .into_iter()
                        .filter_map(|node| node.member_id().and_then(MemberId::as_agent))
                        .all(|(id, own)| self.runs_agent(id, own.as_str()))
            }
        }
    }

    /// Whether this access's person runs the agent `agent` acting for
    /// `own`: the agent whose key this device is; a key's agent only through
    /// the grant its person signed for it; or an agent of this device's person,
    /// whose certificate names them and whose grants bound what it may do.
    fn runs_agent(&self, agent: &str, own: &str) -> bool {
        let person = self.acting.people().first().copied().unwrap_or_default();
        if self
            .acting
            .member_id()
            .and_then(tilo_member_types::MemberId::as_agent)
            .is_some_and(|(id, of)| id == agent && of.as_str() == own)
        {
            return true;
        }
        // A key's agent is its own key, or the grant its person signed, which
        // this device holds: no device claims it handed.
        if tilo_member_types::key_of_agent(agent).is_some() {
            return self.granted.iter().any(|grant| {
                grant
                    .grantee
                    .as_agent()
                    .is_some_and(|(id, of)| id == agent && *of == own)
            });
        }
        own == person
    }

    /// The same access, from a device its person's root confined to `workspace` alone (its id),
    /// or to none.
    #[must_use]
    pub fn confined_to(mut self, workspace: Option<String>) -> Self {
        self.confined_to = workspace;
        self
    }

    /// Whether the device this access is reaches the workspace its policy names: every device
    /// does but one confined to another ([`Self::confined_to`]).
    #[must_use]
    pub fn reaches_its_workspace(&self) -> bool {
        self.confined_to
            .as_deref()
            .is_none_or(|only| only.eq_ignore_ascii_case(&self.policy.workspace))
    }

    /// The same access, with the resource kinds the app in it declares.
    #[must_use]
    pub fn in_app(mut self, kinds: impl IntoIterator<Item = String>) -> Self {
        self.app_kinds.get_or_insert_with(Vec::new).extend(kinds);
        self
    }

    /// The same access, the app in it held to what `grants` allow ([`Self::app_reach`]).
    #[must_use]
    pub fn within_app_reach(mut self, grants: Vec<Grant>) -> Self {
        self.app_reach = Some(grants);
        self
    }

    /// The same access, with `grants` for its software.
    #[must_use]
    pub fn granted(mut self, grants: impl IntoIterator<Item = Grant>) -> Self {
        self.granted.extend(grants);
        self
    }

    /// The same access, a Shortcut's run held to `rules`, the rules its person saved with it
    /// ([`Self::shortcut`]); `None` leaves it as it was.
    #[must_use]
    pub fn within_shortcut(mut self, rules: Option<&[crate::Rule]>) -> Self {
        if let Some(rules) = rules {
            self.shortcut = Some(crate::Rule::bound_grants(rules));
        }
        self
    }

    /// The same access, from a device that is not the person's: what such a
    /// device may do applies ([`crate::Cap::FOREIGN_DEVICE`]).
    #[must_use]
    pub fn on_foreign_device(mut self) -> Self {
        self.acting.foreign_device = true;
        self
    }

    /// Who an invocation of this lasting asks
    /// ([`tilo_member_types::Acting::asker`]).
    #[must_use]
    pub fn asker(&self, host_reaches_person: bool) -> crate::Asker {
        self.acting.asker(host_reaches_person)
    }

    /// The people this acting is for, in tree order.
    #[must_use]
    pub fn people(&self) -> Vec<&str> {
        self.acting.people()
    }

    /// The person it acted for, when it is for one.
    #[must_use]
    pub fn person_id(&self) -> Option<&str> {
        self.acting.people().first().copied()
    }

    #[must_use]
    pub fn workspace(&self) -> &str {
        &self.policy.workspace
    }

    /// `relative` (a path below the workspace) as a node of this workspace.
    #[must_use]
    pub fn node(&self, relative: &TreePath) -> TreePath {
        self.policy.node().joined(relative)
    }

    /// The authority this access confers.
    #[must_use]
    pub fn authority(&self) -> Authority<'_> {
        let mut authority = Authority::of_acting(&self.acting, &self.policy, &self.granted)
            .with_program(self.program.as_ref());
        if let Some(rules) = &self.shortcut {
            authority = authority.within_shortcut(crate::Rule::bound_party(rules));
        }
        if let (Some(app), Some(reach)) = (self.acting.app.as_ref(), &self.app_reach) {
            authority = authority.within_app_reach(crate::Party::new(
                vec![crate::Grantee::app(app.as_str())],
                reach,
            ));
        }
        match (self.acting.app.as_ref(), self.app_kinds.as_deref()) {
            (Some(_), Some(kinds)) => authority.in_app(kinds),
            _ => authority,
        }
    }

    /// What this access decides from ([`crate::Effective`]): two accesses with
    /// equal ones may do the same, so a host holding a view made under one keeps
    /// it under the other.
    #[must_use]
    pub fn effective(&self) -> crate::Effective {
        self.authority().effective()
    }

    #[must_use]
    pub fn verdict(&self, node: &TreePath, kind: ActionKind, cx: &Context<'_>) -> Verdict<'_> {
        self.authority().decide(node, kind, cx)
    }

    #[must_use]
    pub fn answer(&self, node: &TreePath, kind: ActionKind, cx: &Context<'_>) -> Answer {
        self.verdict(node, kind, cx).answer
    }

    /// The one decision for `kind` on an item of a tree ([`crate::item`]).
    #[must_use]
    pub fn answer_item(&self, item: crate::Item<'_>, kind: ActionKind, cx: &Context<'_>) -> Answer {
        self.authority().decide_item(item, kind, cx)
    }

    /// Whether this access may take `kind` at `node` at `now`.
    #[must_use]
    pub fn allows(&self, node: &TreePath, kind: ActionKind, now: SystemTime) -> bool {
        self.answer(node, kind, &Context::at_time(now)) == Answer::Allow
    }

    /// The role this access holds in its workspace, as its answers at the nodes that tell one
    /// describe it ([`crate::roles::telling_nodes`]): what an app's code reads as the role of
    /// whoever acts, and decides its `require` by. The acting's own, whatever app or program it
    /// acts through: an agent holds what its own grants and its person's give it.
    #[must_use]
    pub fn role(&self, cx: &Context<'_>) -> crate::Role {
        let whole = Self {
            app_kinds: None,
            app_reach: None,
            program: None,
            ..self.clone()
        };
        let authority = whole.authority();
        crate::roles::role_answered(
            crate::roles::telling_nodes(self.workspace()).map(|node| {
                authority.decide(&node, ActionKind::Undoable, cx).answer == Answer::Allow
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

    /// A device its person confined to one workspace writes for them there, and for no one, not
    /// even them, in any other.
    #[test]
    fn a_confined_device_writes_for_no_one_outside_its_workspace() {
        let person = Acting::person("ada");
        let own = MemberAccess::person(WorkspacePolicy::new(OWN, "ada"), "ada")
            .confined_to(Some(OWN.to_owned()));
        assert!(own.may_write_for(&person));
        assert!(own.invoked_by(&person).is_some());
        let other = MemberAccess::person(WorkspacePolicy::new(OTHER, "ada"), "ada")
            .confined_to(Some(OWN.to_owned()));
        assert!(!other.reaches_its_workspace());
        assert!(!other.may_write_for(&person));
        assert!(other.invoked_by(&person).is_none());
        let unconfined = MemberAccess::person(WorkspacePolicy::new(OTHER, "ada"), "ada");
        assert!(unconfined.may_write_for(&person));
        // What it is confined to travels with the access, so a reader of it refuses the same.
        let read: MemberAccess =
            serde_json::from_str(&serde_json::to_string(&other).unwrap()).unwrap();
        assert!(!read.may_write_for(&person));
    }

    /// Software that is no agent (a bot, an app, an automation) acts for the signing device's
    /// own person or for nobody: one naming another person counts as theirs only through their
    /// own access, never the signer's grants. An agent is decided as it always was.
    #[test]
    fn software_writes_only_for_the_signers_own_person() {
        let policy = WorkspacePolicy::new(OWN, "ada");
        let ada = MemberAccess::person(policy.clone(), "ada");
        let bo = MemberAccess::person(policy, "bo");
        // An agent's own key, whose person is ada.
        let scout = ada
            .clone()
            .acting_as(Acting::agent("scout", "ada").by, Vec::new());
        for software in [
            Acting::bot("b"),
            Acting::by_app("so.tilo.notes"),
            Acting::automation("reminder"),
        ] {
            let for_ada = software.clone().acting_for(Acting::person("ada"));
            assert!(ada.may_write_for(&for_ada), "{for_ada:?}");
            assert!(!bo.may_write_for(&for_ada), "{for_ada:?}");
            assert!(bo.invoked_by(&for_ada).is_none(), "{for_ada:?}");
            assert!(!scout.may_write_for(&for_ada), "{for_ada:?}");
            // Acting for nobody, it claims no one's person.
            assert!(bo.may_write_for(&software), "{software:?}");
            // Through an agent of another person's, it is that agent's to sign.
            let through = software.clone().acting_for(Acting::agent("scout", "ada"));
            assert!(ada.may_write_for(&through), "{through:?}");
            assert!(!bo.may_write_for(&through), "{through:?}");
        }
        let agent = Acting::handed_agent("scout", "ada");
        assert!(ada.may_write_for(&agent));
        assert!(!bo.may_write_for(&agent));
        // Ada's workspace agent answering Bo: Ada's device runs `scout`, and both Bo and Ada bound
        // the acting chain. Bo still cannot sign as Ada's agent, and Ada cannot sign as Bo.
        let mut answering_bo = Acting::handed_agent("scout", "ada");
        answering_bo.acted_for = vec![Acting::person("bo"), Acting::person("ada")];
        assert!(ada.may_write_for(&answering_bo));
        assert!(!bo.may_write_for(&answering_bo));
        assert!(!ada.may_write_for(&Acting::person("bo")));
    }
}
