//! Who may make a change, by the verb it names and the kind it writes: the grant the workspace's
//! governance gives the change's author, read once for a batch of proposals and judged at the
//! governance the change was written under ([`tilo_peer_state::StatePeer::permissions_as_written`]).
//!
//! The store checks that what a change writes lies within what its verb declares it writes; this
//! decides whether its author may invoke that verb on each kind it touches. A step through
//! history that names the verb it takes back is judged by that verb's grant too
//! ([`VerbGrants::may_take_back`]), so taking a change back asks for no less than making it.
//! Platform verbs go on keeping their own checks ([`keeps_its_own_check`]): what they admit is
//! the store's rule, not a grant. An agent's change is judged by the lesser of the agent and the
//! person it acts for, which the authority of the access it was written under already is.

use web_time::SystemTime;

use tilo_action_policy::MemberAccess;
use tilo_resource_store::Schema;

/// The grant lookup for one proposal batch: the author's access at the governance the batch's
/// write names, and the app whose kinds its verbs are judged on.
pub(super) struct VerbGrants {
    /// The author's access, or why the governance the write names gives them none here.
    access: Result<MemberAccess, String>,
    app: String,
    author: [u8; 32],
    now: SystemTime,
}

impl VerbGrants {
    /// The lookup for a write of `app` by `author`, its access `access` as the governance the
    /// write was made under names it, or why it names none. No access refuses every change but a
    /// platform verb's.
    pub(super) fn of(
        access: Result<MemberAccess, String>,
        app: &str,
        author: [u8; 32],
        now: SystemTime,
    ) -> Self {
        Self {
            access,
            app: app.to_owned(),
            author,
            now,
        }
    }

    /// What a call of `app`'s action `action` needs as `schema` declares it: the kind it is judged
    /// at and the field it sits under, where its declaration names one. `None` when no declaration
    /// of `app` names it: such a call is refused, never judged at a kind it was given.
    pub(super) fn call_need(
        schema: &Schema,
        app: &str,
        action: &str,
    ) -> Option<tilo_actions::ActionNeed> {
        schema.declared_need(app, action)
    }

    /// Whether `author` may invoke `verb` on `record`, a record of `kind`, at the batch's basis: the grant
    /// the workspace's governance gives them at that verb's node, for a change that is undoable
    /// ground. A platform verb keeps its own check. Another author's change is not this batch's.
    ///
    /// A member's own record (their view of the workspace's layout) is theirs to change however
    /// the role they hold treats everyone's records of its kind, and another member's is not.
    pub(super) fn may(&self, author: &[u8; 32], verb: &str, (kind, record): (&str, &str)) -> bool {
        if keeps_its_own_check(verb) {
            return true;
        }
        if *author != self.author {
            return false;
        }
        let Ok(access) = &self.access else {
            return false;
        };
        // The apps the workspace runs are installed by whoever it lets install apps, whatever the
        // verb: installing, uninstalling, or taking either back.
        if kind == tilo_resource_store::apps::KIND {
            return access
                .policy
                .check_action(
                    &access.authority(),
                    tilo_action_policy::roles::governance::INSTALL_APP,
                    &tilo_action_policy::Context::at_time(self.now),
                    false,
                )
                .is_ok();
        }
        // A member's own record is decided at the record, where it is theirs; every other record
        // at the verb's node on its kind, where a verb's grants are given.
        let node = access.policy.node().app(self.app.as_str()).kind(kind);
        let node = if tilo_action_policy::roles::is_persons_own_record(&self.app, record) {
            node.resource(record)
        } else {
            node
        };
        access.allows(
            &node.action(verb),
            tilo_action_types::ActionKind::Undoable,
            self.now,
        )
    }

    /// Whether `author` may take back the step `stamp` names, on `at` (a kind and its record): a step
    /// through history that says which step it moves is judged by the grant of that step's verb
    /// too, so taking a change back does no more than making it did. A step that names no verb
    /// to take back, or no step at all, keeps its own check.
    pub(super) fn may_take_back(
        &self,
        author: &[u8; 32],
        stamp: &collab_types::Stamp,
        at: (&str, &str),
    ) -> bool {
        let Some(tilo_actions::Did::History(step)) = stamp
            .context
            .as_deref()
            .and_then(|context| context.what.as_ref())
        else {
            return true;
        };
        if step.verb.is_empty() {
            return true;
        }
        self.may(author, &step.verb, at)
    }

    /// Whether `author` may make the change `stamp` names on `record`, a record of `kind`, both
    /// by its verb and by the step it takes back ([`Self::may`], [`Self::may_take_back`]), judged
    /// at that record's node; and if not, why.
    pub(super) fn judge(
        &self,
        author: &[u8; 32],
        stamp: &collab_types::Stamp,
        (kind, record): (&str, &str),
    ) -> Result<(), String> {
        let refused = |verb: &str| match &self.access {
            _ if *author != self.author => "another device's change is not this write's".to_owned(),
            Err(why) => format!(
                "the governance it was written under gives its author no access here: {why}"
            ),
            Ok(_) => format!(
                "the governance it was written under grants its author no `{verb}` on `{kind}`"
            ),
        };
        if !self.may(author, &stamp.verb, (kind, record)) {
            return Err(refused(&stamp.verb));
        }
        if !self.may_take_back(author, stamp, (kind, record)) {
            let step = match stamp
                .context
                .as_deref()
                .and_then(|context| context.what.as_ref())
            {
                Some(tilo_actions::Did::History(step)) => step.verb.as_str(),
                _ => "",
            };
            return Err(format!("taking back a step: {}", refused(step)));
        }
        Ok(())
    }
}

/// Whether `verb`'s admission is the store's own, never a grant's: the platform's verbs (every
/// name it writes under, `$create`, `$move`, `$branch`, `$origin` and the outbox's), the verb of
/// migration, which declares what it writes, and the history marks (`checkpoint`, `describe`,
/// `link`), which write no kind for a grant to be judged on. A mark's author is decided by the
/// rule that its stamp names them ([`super::platform_write_belongs`]).
pub(super) fn keeps_its_own_check(verb: &str) -> bool {
    verb.starts_with('$') || matches!(verb, "migrate" | "checkpoint" | "describe" | "link")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tilo_action_policy::{
        Answer, Grant, Grantee, MemberAccess, Role, TreePath, WorkspacePolicy,
    };
    use tilo_action_types::KindSet;
    use tilo_member_types::{Actor, MemberId};

    use super::VerbGrants;

    const WORKSPACE: &str = "11111111-1111-4111-8111-111111111111";
    const OWNER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const EDITOR: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const DEVICE: [u8; 32] = [7; 32];
    const APP: &str = "so.tilo.tasks";
    const KIND: &str = "tl.so.tilo.tasks.Task";
    const VERB: &str = "archive";

    fn node() -> TreePath {
        TreePath::workspace(WORKSPACE)
            .app(APP)
            .kind(KIND)
            .action(VERB)
    }

    /// A workspace whose editor does or does not hold `archive` on the task kind: the grant a
    /// workspace adds or takes away at that verb's node.
    fn policy(answer: Answer) -> WorkspacePolicy {
        let mut policy = WorkspacePolicy::new(WORKSPACE, OWNER);
        policy
            .members
            .insert(EDITOR.to_owned(), Role::Editor.into());
        policy.grants.push(Grant::new(
            "verb",
            Grantee::person(EDITOR),
            node(),
            KindSet::UNDOABLE,
            answer,
            Grantee::role(Role::Owner),
        ));
        policy
    }

    fn grants(policy: WorkspacePolicy) -> VerbGrants {
        let access = MemberAccess::person(Arc::new(policy), EDITOR);
        VerbGrants::of(Ok(access), APP, DEVICE, tilo_clock::wall())
    }

    #[test]
    fn a_member_without_the_verb_may_not_make_its_change_and_one_with_it_may() {
        let refused = grants(policy(Answer::Deny));
        assert!(
            !refused.may(&DEVICE, VERB, (KIND, "a-task")),
            "an editor without it is refused"
        );
        assert!(
            refused.may(&DEVICE, "edit", (KIND, "a-task")),
            "the editor's ordinary edits stand"
        );
        let admitted = grants(policy(Answer::Allow));
        assert!(
            admitted.may(&DEVICE, VERB, (KIND, "a-task")),
            "a granted verb is admitted"
        );
    }

    #[test]
    fn the_lookup_judges_at_the_basis_it_was_built_from() {
        // The change was written while the verb was granted, and arrives after it was taken
        // away: every holder judges it by the grants the write named, which are these.
        let before = grants(policy(Answer::Allow));
        let after = grants(policy(Answer::Deny));
        assert!(
            before.may(&DEVICE, VERB, (KIND, "a-task")),
            "the grant it was written under admits it"
        );
        assert!(
            !after.may(&DEVICE, VERB, (KIND, "a-task")),
            "the revoking grant refuses it"
        );
    }

    #[test]
    fn an_agents_change_is_judged_by_its_person_too() {
        let policy = policy(Answer::Deny);
        let access = MemberAccess::person(Arc::new(policy), EDITOR)
            .acting_as(Actor::Member(MemberId::agent("scout", EDITOR)), Vec::new());
        let grants = VerbGrants::of(Ok(access), APP, DEVICE, tilo_clock::wall());
        assert!(
            !grants.may(&DEVICE, VERB, (KIND, "a-task")),
            "an agent does no more than the person it acts for"
        );
    }

    /// Each member keeps their own view of the workspace's layout, a record of a kind whose
    /// records the editor role may not change: the editor changes their own view, and not the
    /// owner's.
    #[test]
    fn a_member_changes_their_own_record_of_a_kind_each_person_keeps_and_no_one_elses() {
        let mut policy = WorkspacePolicy::new(WORKSPACE, OWNER);
        policy
            .members
            .insert(EDITOR.to_owned(), Role::Editor.into());
        let access = MemberAccess::person(Arc::new(policy), EDITOR);
        // The layout's views as the shared desktop keeps them: one record of the kind for each
        // person, under their id.
        let (app, kind) = ("so.tilo.browser-desktop", "desktop.person-view");
        let grants = VerbGrants::of(Ok(access), app, DEVICE, tilo_clock::wall());
        let typed = collab_types::Stamp {
            verb: tilo_actions::stamp::Stamp::TYPE_VERB.to_owned(),
            ..collab_types::Stamp::default()
        };
        assert_eq!(
            grants.judge(&DEVICE, &typed, (kind, &format!("view-of-{EDITOR}"))),
            Ok(()),
            "the editor's own view"
        );
        assert!(
            grants
                .judge(&DEVICE, &typed, (kind, &format!("view-of-{OWNER}")))
                .is_err(),
            "the owner's view is not the editor's to change"
        );
    }

    #[test]
    fn another_devices_change_is_no_business_of_this_lookup() {
        let grants = grants(policy(Answer::Allow));
        assert!(!grants.may(&[9; 32], VERB, (KIND, "a-task")));
    }

    #[test]
    fn a_platform_verb_keeps_its_own_check() {
        let no_access = VerbGrants::of(
            Err("its governance is not here yet".to_owned()),
            APP,
            DEVICE,
            tilo_clock::wall(),
        );
        for verb in [
            "$create", "$move", "$branch", "$origin", "$settle", "migrate",
        ] {
            assert!(
                no_access.may(&DEVICE, verb, (KIND, "a-task")),
                "`{verb}` is judged by the store, not a grant"
            );
        }
        assert!(
            !no_access.may(&DEVICE, VERB, (KIND, "a-task")),
            "no access admits no app verb"
        );
    }

    /// A change under `verb` whose history step names the invocation it moves and the verb that
    /// invocation was made as, as an undo or a restore writes one.
    fn undo_stamp(verb: &str, takes_back: &str) -> collab_types::Stamp {
        use tilo_actions::{ActionContext, Did, HistoryOp, HistoryStep};
        collab_types::Stamp {
            verb: verb.to_owned(),
            context: Some(Box::new(ActionContext {
                what: Some(Did::History(HistoryStep {
                    op: HistoryOp::Undo,
                    steps: 1,
                    of: None,
                    undoes: Some("the invocation".to_owned()),
                    verb: takes_back.to_owned(),
                })),
                ..ActionContext::default()
            })),
            ..collab_types::Stamp::default()
        }
    }

    /// A step taken back is admitted by the grant of the verb it takes back, as well as by its
    /// own: an editor without that verb may not take its change back, and one with it may. The
    /// path a store's undo writes, which names the verb as its own, is judged the same way.
    #[test]
    fn a_step_taken_back_is_judged_by_the_verb_it_takes_back() {
        let refused = grants(policy(Answer::Deny));
        let undoing = undo_stamp("$undo", VERB);
        assert!(
            !refused.may_take_back(&DEVICE, &undoing, (KIND, "a-task")),
            "an editor without the verb it takes back may not take its change back"
        );
        assert!(
            refused.may(&DEVICE, "$undo", (KIND, "a-task")),
            "the platform's own verb keeps its check, which is why the step's is asked too"
        );
        let admitted = grants(policy(Answer::Allow));
        assert!(
            admitted.may_take_back(&DEVICE, &undoing, (KIND, "a-task")),
            "with the verb it takes back, the step is admitted"
        );
        // A store's undo names the verb it takes back as its own, and `may` asks it directly.
        let named = undo_stamp(VERB, VERB);
        assert!(!refused.may(&DEVICE, &named.verb, (KIND, "a-task")));
        assert!(!refused.may_take_back(&DEVICE, &named, (KIND, "a-task")));
        assert!(admitted.may(&DEVICE, &named.verb, (KIND, "a-task")));
        // A restore names no verb it takes back: its own check stands.
        let restoring = undo_stamp("$restore", "");
        assert!(refused.may_take_back(&DEVICE, &restoring, (KIND, "a-task")));
    }

    /// A refused change says which check refused it: the grant its verb lacks, the step it takes
    /// back, or the access the governance it was written under gives its author none of.
    #[test]
    fn a_refusal_says_which_check_failed() {
        let made = |verb: &str| collab_types::Stamp {
            verb: verb.to_owned(),
            ..collab_types::Stamp::default()
        };
        let no_access = VerbGrants::of(
            Err("its governance is not here yet".to_owned()),
            APP,
            DEVICE,
            tilo_clock::wall(),
        );
        let rows = [
            (
                grants(policy(Answer::Deny)),
                made(VERB),
                "the governance it was written under grants its author no `archive` on \
                 `tl.so.tilo.tasks.Task`",
            ),
            (
                grants(policy(Answer::Deny)),
                undo_stamp("$undo", VERB),
                "taking back a step: the governance it was written under grants its author no \
                 `archive` on `tl.so.tilo.tasks.Task`",
            ),
            (
                no_access,
                made(VERB),
                "the governance it was written under gives its author no access here: its \
                 governance is not here yet",
            ),
        ];
        for (grants, stamp, why) in rows {
            assert_eq!(
                grants.judge(&DEVICE, &stamp, (KIND, "a-task")),
                Err(why.to_owned())
            );
        }
        assert_eq!(
            grants(policy(Answer::Allow)).judge(&DEVICE, &made(VERB), (KIND, "a-task")),
            Ok(())
        );
    }

    /// The lookup's cost on a realistic batch: one access read, then a grant question per
    /// touched kind. Run with `--nocapture` to read the numbers.
    #[test]
    fn a_batchs_grant_questions_are_cheap() {
        const TOUCHED: u32 = 1_000;
        let grants = grants(policy(Answer::Allow));
        let at = std::time::Instant::now();
        let mut allowed: u32 = 0;
        for _ in 0..TOUCHED {
            allowed += u32::from(grants.may(&DEVICE, VERB, (KIND, "a-task")));
        }
        let took = at.elapsed();
        assert_eq!(allowed, TOUCHED);
        eprintln!(
            "verb grants: {TOUCHED} questions in {took:?} ({:.3} µs each); the old closure \
             answered the batch in one bool",
            took.as_secs_f64() * 1e6 / f64::from(TOUCHED)
        );
    }
}
