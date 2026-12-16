//! The one decision on an item of a tree whose items are no nodes below one another.
//!
//! A workspace's files tree keeps each file and folder as its own node, directly under the
//! tree, so a grant on a folder's node covers none of what the folder holds. The folders above
//! an item stand in for that: an item is decided with its own node and each folder's above it
//! ([`Item::chain`]), and every reader of the tree (a listing, a reading, a mount's list, a write,
//! a receiver of one) asks this one rule instead of deciding at the tree's node alone.
//!
//! A Deny is final: a live Deny naming the party on the item or on any folder above it refuses
//! the item, whatever a share of a folder around it, the party's role over the whole tree or a
//! path above it allows. A ban holds everything off, as it does everywhere
//! ([`Party::held_off`]). Otherwise the item is allowed where the decision over the whole tree
//! allows it, or where the nearest item, from the item up, that holds a rule for the party (a
//! share's part, or a live grant naming them for that kind, whatever it answers) allows it: a
//! folder shared to read inside one shared to edit is only read.

use tilo_action_types::ActionKind;

use crate::{Answer, Authority, Basis, Context, Decision, Party, TreePath};

/// One item of a tree, as the rule decides it.
#[derive(Clone, Copy, Debug)]
pub struct Item<'a> {
    /// The nodes the tree as a whole is decided at for this item: the party's role over the
    /// whole tree lets it in only where every one of them allows. The first is the tree's own
    /// records: a Deny there keeps the party from all of the tree. A Deny on another (listing
    /// the tree, writing a file anywhere in it) keeps only what the whole tree's decision gives,
    /// and a share of an item still lets them into that item.
    pub whole: &'a [TreePath],
    /// The item's own node, then each folder's above it, nearest first.
    pub chain: &'a [TreePath],
}

impl<'g> Party<'g> {
    /// The one decision for `kind` on `item` ([`crate::item`]).
    #[must_use]
    pub fn decide_item(&self, item: Item<'_>, kind: ActionKind, cx: &Context<'_>) -> Decision<'g> {
        if let Some(denied) = self.denied_item(item, kind, cx) {
            return denied;
        }
        let nearest = (item.chain.iter()).find(|node| self.rules_at(node, kind, cx));
        let mut whole = None;
        for node in item.whole {
            let decided = self.decide(node, kind, cx);
            let allows = decided.answer == Answer::Allow;
            whole = Some(decided);
            if !allows {
                break;
            }
        }
        match (whole, nearest) {
            (Some(whole), _) if whole.answer == Answer::Allow => whole,
            (_, Some(node)) => self.decide(node, kind, cx),
            (whole, None) => whole.unwrap_or(Decision {
                answer: Answer::Deny,
                basis: Basis::NoGrant,
            }),
        }
    }

    /// The live Deny naming the party for `kind` that refuses `item` whatever else allows it
    /// ([`crate::item`]): one on the item or a folder above it ([`Self::denied_on`]), or one
    /// whose node covers the tree's own records, the first of `item.whole` (on the tree, its app
    /// or the whole workspace), which is a Deny on the folder above everything.
    #[must_use]
    pub fn denied_item(
        &self,
        item: Item<'_>,
        kind: ActionKind,
        cx: &Context<'_>,
    ) -> Option<Decision<'g>> {
        self.denied_on(item.chain, kind, cx).or_else(|| {
            let records = item.whole.first()?;
            let here = self.decide_unscoped(records, kind, cx);
            if here.answer == Answer::Allow && matches!(here.basis, Basis::Owner) {
                return None;
            }
            if here.answer == Answer::Deny && here.grant().is_some() {
                return Some(here);
            }
            // Any live Deny naming the party over the records, whatever Allow a more specific
            // node or grantee wins the decision there with.
            self.deciding(cx)
                .find(|grant| {
                    grant.answer == Answer::Deny
                        && grant.kinds.contains(kind)
                        && grant.is_live(cx)
                        && cx.covers(&grant.node, records)
                })
                .map(|deny| Decision {
                    answer: Answer::Deny,
                    basis: Basis::Grant(deny),
                })
        })
    }

    /// The live Deny naming the party for `kind` on one of `chain` (an item's node and its
    /// folders'), which refuses the item whatever else allows it ([`crate::item`]). Found
    /// whatever part of the workspace the party's role is over: a share of a folder makes a Deny
    /// inside it no less a rule.
    #[must_use]
    pub fn denied_on(
        &self,
        chain: &[TreePath],
        kind: ActionKind,
        cx: &Context<'_>,
    ) -> Option<Decision<'g>> {
        chain.iter().find_map(|node| {
            let here = self.decide_unscoped(node, kind, cx);
            if here.answer == Answer::Allow && matches!(here.basis, Basis::Owner) {
                return None;
            }
            if here.answer == Answer::Deny && here.grant().is_some_and(|deny| deny.node == *node) {
                return Some(here);
            }
            // Any live Deny naming the party there, whatever Allow a more specific grantee wins
            // the node's decision with: a Deny to their role stands beside a share to them.
            self.deciding(cx)
                .find(|grant| {
                    grant.answer == Answer::Deny
                        && grant.node == *node
                        && grant.kinds.contains(kind)
                        && grant.is_live(cx)
                })
                .map(|deny| Decision {
                    answer: Answer::Deny,
                    basis: Basis::Grant(deny),
                })
        })
    }

    /// The nodes the party holds a rule at ([`Self::rules_at`], of any kind): where the one
    /// decision on an item can differ from the one above it.
    pub fn ruled_nodes<'s>(
        &'s self,
        cx: &'s Context<'_>,
    ) -> impl Iterator<Item = &'s TreePath> + 's {
        let parts = self.scope.iter().flat_map(|(_, parts)| parts);
        let grants = self
            .deciding(cx)
            .filter(|grant| grant.is_live(cx))
            .map(|grant| &grant.node);
        parts.chain(grants)
    }

    /// Whether the party holds a rule for `kind` at exactly `node`: a part of the workspace its
    /// role is over, which says what the party does there of every kind, or a live grant naming
    /// it there for `kind`, whatever it answers.
    fn rules_at(&self, node: &TreePath, kind: ActionKind, cx: &Context<'_>) -> bool {
        let scoped = (self.scope.as_ref()).is_some_and(|(_, parts)| parts.contains(node));
        scoped
            || self
                .deciding(cx)
                .any(|grant| grant.node == *node && grant.kinds.contains(kind) && grant.is_live(cx))
    }
}

impl Authority<'_> {
    /// The nodes the person or a delegation bounding them holds a rule at
    /// ([`Party::ruled_nodes`]).
    pub fn ruled_nodes<'s>(
        &'s self,
        cx: &'s Context<'_>,
    ) -> impl Iterator<Item = &'s TreePath> + 's {
        std::iter::once(&self.person)
            .chain(&self.bounds)
            .flat_map(move |party| party.ruled_nodes(cx))
    }

    /// The live Deny naming the person or a delegation bounding them for `kind` on one of
    /// `chain` ([`Party::denied_on`]).
    #[must_use]
    pub fn denied_on(&self, chain: &[TreePath], kind: ActionKind, cx: &Context<'_>) -> bool {
        std::iter::once(&self.person)
            .chain(&self.bounds)
            .any(|party| party.denied_on(chain, kind, cx).is_some())
    }

    /// The one decision for `kind` on `item` ([`crate::item`]), for the person and every
    /// delegation bounding them: a delegation never does more than the person, and a Deny on
    /// the item's chain naming any of them is final.
    #[must_use]
    pub fn decide_item(&self, item: Item<'_>, kind: ActionKind, cx: &Context<'_>) -> Answer {
        let held = item
            .whole
            .first()
            .map_or(Answer::Allow, |node| self.held_answer(node, kind, cx));
        std::iter::once(&self.person)
            .chain(&self.bounds)
            .map(|party| party.decide_item(item, kind, cx).answer)
            .fold(held, Answer::min)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Grant, Grantee, Role, ScopedRole, WorkspacePolicy, roles};
    use tilo_action_types::KindSet;

    const OWNER: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const PERSON: &str = "2222222222222222222222222222222222222222222222222222222222222222";

    /// A tree's item node, as the files tree names one: under the tree, beside every other.
    fn item(workspace: &str, id: &str) -> TreePath {
        TreePath::workspace(workspace)
            .app("files")
            .kind("tree")
            .resource("tree")
            .item(id)
    }

    struct Tree {
        policy: WorkspacePolicy,
    }

    impl Tree {
        fn new() -> Self {
            Self {
                policy: WorkspacePolicy::new("w", OWNER),
            }
        }

        fn grant(&mut self, id: &str, at: &str, kinds: KindSet, answer: Answer) {
            self.policy.grants.push(Grant::new(
                id,
                Grantee::person(PERSON),
                item("w", at),
                kinds,
                answer,
                Grantee::person(OWNER),
            ));
        }

        fn share(&mut self, at: &str, role: Role) {
            let assigned = self
                .policy
                .members
                .entry(PERSON.to_owned())
                .or_insert_with(|| crate::RoleAssignment { scopes: Vec::new() });
            assigned.scopes.push(ScopedRole {
                scope: item("w", at),
                role,
                by: OWNER.into(),
            });
            self.policy = self.policy.clone().with_current_roles();
        }

        /// `PERSON`'s answer for `kind` on the item whose chain is `chain` (item first).
        fn answer(&self, chain: &[&str], kind: ActionKind) -> Answer {
            let whole = [TreePath::workspace("w").app("files")];
            let chain: Vec<TreePath> = chain.iter().map(|at| item("w", at)).collect();
            let cx = Context::at(1);
            self.policy
                .party(PERSON)
                .decide_item(
                    Item {
                        whole: &whole,
                        chain: &chain,
                    },
                    kind,
                    &cx,
                )
                .answer
        }
    }

    const SECRET: [&str; 3] = ["secret", "private", "trip"];
    const NOTES: [&str; 2] = ["notes", "trip"];

    /// A Deny on a folder takes what it holds from a whole-workspace role, and from a share of a
    /// folder around it.
    #[test]
    fn a_deny_above_an_item_is_final() {
        let mut role = Tree::new();
        role.policy
            .members
            .insert(PERSON.into(), Role::Editor.into());
        role.grant("deny", "private", KindSet::ALL, Answer::Deny);
        assert_eq!(role.answer(&SECRET, ActionKind::Read), Answer::Deny);
        assert_eq!(role.answer(&NOTES, ActionKind::Undoable), Answer::Allow);

        let mut shared = Tree::new();
        shared.share("trip", Role::Editor);
        shared.grant("deny", "private", KindSet::UNDOABLE, Answer::Deny);
        assert_eq!(shared.answer(&SECRET, ActionKind::Read), Answer::Allow);
        assert_eq!(shared.answer(&SECRET, ActionKind::Undoable), Answer::Deny);
        assert_eq!(shared.answer(&NOTES, ActionKind::Undoable), Answer::Allow);
    }

    /// The nearest share decides: a folder shared to read inside one shared to edit is read.
    #[test]
    fn the_nearest_share_decides() {
        let mut tree = Tree::new();
        tree.share("trip", Role::Editor);
        tree.share("private", Role::Viewer);
        assert_eq!(tree.answer(&SECRET, ActionKind::Read), Answer::Allow);
        assert_eq!(tree.answer(&SECRET, ActionKind::Undoable), Answer::Deny);
        assert_eq!(tree.answer(&NOTES, ActionKind::Undoable), Answer::Allow);
    }

    /// A ban holds a share off, and a share of nothing above an item reaches none of it.
    #[test]
    fn a_ban_outranks_every_share() {
        let mut tree = Tree::new();
        tree.grant("share", "trip", KindSet::READ, Answer::Allow);
        assert_eq!(tree.answer(&NOTES, ActionKind::Read), Answer::Allow);
        assert_eq!(tree.answer(&["old"], ActionKind::Read), Answer::Deny);
        tree.policy
            .grants
            .push(roles::block_grant("w", PERSON, Grantee::person(OWNER)));
        assert_eq!(tree.answer(&NOTES, ActionKind::Read), Answer::Deny);
    }

    /// A Deny over the whole tree is one on the folder above everything: a share of an item
    /// inside it lifts none of it.
    #[test]
    fn a_deny_over_the_whole_tree_outranks_a_share() {
        let mut tree = Tree::new();
        tree.share("trip", Role::Editor);
        assert_eq!(tree.answer(&NOTES, ActionKind::Read), Answer::Allow);
        tree.policy.grants.push(Grant::new(
            "deny-files",
            Grantee::person(PERSON),
            TreePath::workspace("w").app("files"),
            KindSet::ALL,
            Answer::Deny,
            Grantee::person(OWNER),
        ));
        assert_eq!(tree.answer(&NOTES, ActionKind::Read), Answer::Deny);
    }

    /// A Deny over the tree's records, on the app that keeps the tree or on the workspace, is one
    /// on the folder above everything too: a share of an item inside it lifts none of it.
    #[test]
    fn a_deny_above_the_trees_records_outranks_a_share() {
        let records = TreePath::workspace("w")
            .app("files")
            .kind("tree")
            .resource("tree");
        for over in [
            TreePath::workspace("w").app("files"),
            TreePath::workspace("w"),
        ] {
            let mut tree = Tree::new();
            tree.share("trip", Role::Editor);
            tree.policy.grants.push(Grant::new(
                "deny-over",
                Grantee::person(PERSON),
                over.clone(),
                KindSet::READ,
                Answer::Deny,
                Grantee::person(OWNER),
            ));
            let whole = [records.clone()];
            let chain: Vec<TreePath> = NOTES.iter().map(|at| item("w", at)).collect();
            let cx = Context::at(1);
            let party = tree.policy.party(PERSON);
            let item = Item {
                whole: &whole,
                chain: &chain,
            };
            assert_eq!(
                party.decide_item(item, ActionKind::Read, &cx).answer,
                Answer::Deny,
                "a Deny on {over:?} is lifted by a share"
            );
            assert!(party.denied_item(item, ActionKind::Read, &cx).is_some());
        }
    }

    /// A Deny to a role the person holds stands beside a share of the same folder to them: the
    /// share names them more closely, and the Deny is still final.
    #[test]
    fn a_deny_to_their_role_stands_beside_a_share_to_them() {
        let mut tree = Tree::new();
        tree.policy
            .members
            .insert(PERSON.into(), Role::Viewer.into());
        tree.grant("share", "trip", KindSet::ALL, Answer::Allow);
        tree.policy.grants.push(Grant::new(
            "deny-viewers",
            Grantee::role(Role::Viewer),
            item("w", "trip"),
            KindSet::ALL,
            Answer::Deny,
            Grantee::person(OWNER),
        ));
        assert_eq!(tree.answer(&NOTES, ActionKind::Read), Answer::Deny);
    }
}
