//! Who may make a change, by the verb it names and the kind it writes: the grant the workspace's
//! governance gives the change's author, read once for a batch of proposals and judged at the
//! governance the change was written under ([`tilo_peer_state::StatePeer::permissions_as_written`]).
//!
//! The store checks that what a change writes lies within what its verb declares it writes; this
//! decides whether its author may invoke that verb on each kind it touches. A step through
//! history is judged by whose step it moves ([`VerbGrants::may_take_back`]): a member takes back
//! their own, and someone else's only where they may moderate the record.
//! Platform verbs go on keeping their own checks ([`keeps_its_own_check`]): what they admit is
//! the store's rule, not a grant. An agent's change is judged by the lesser of the agent and the
//! person it acts for, which the authority of the access it was written under already is.

use web_time::SystemTime;

use tilo_action_policy::MemberAccess;
use tilo_resource_store::{Schema, admit::named_verbs};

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

    /// Whether `author` may take back, or bring back again, the step `stamp` moves on `at` (a kind
    /// and its record), whose invocation `taken_back` names its maker as the document holds it:
    /// their own step, or anyone else's where they may moderate the record
    /// ([`collab_types::receipt::may_take_back`]), the rule every device keeping an app's document
    /// decides a step through history by too. A change that moves no invocation keeps its own
    /// check. The step it moves is one of its earlier changes, so its document holds it; one it
    /// does not hold names nobody, and is no one's own.
    pub(super) fn may_take_back(
        &self,
        author: &[u8; 32],
        stamp: &collab_types::Stamp,
        taken_back: &tilo_resource_store::TakenBack,
        at: (&str, &str),
    ) -> bool {
        let tilo_resource_store::TakenBack::Step(of) = taken_back else {
            return true;
        };
        if *author != self.author {
            return false;
        }
        let by = collab_types::claim::stamp_invoker(stamp).ok();
        collab_types::receipt::may_take_back(by.as_ref(), of.as_ref(), || {
            self.moderates(author, at)
        })
    }

    /// Whether `author` may act on what others made of `record`, a record of `kind`: its
    /// moderation ([`collab_types::receipt::moderating_undo`]). The apps the workspace runs are
    /// moderated by whoever it lets install apps.
    fn moderates(&self, author: &[u8; 32], (kind, record): (&str, &str)) -> bool {
        if kind == tilo_resource_store::apps::KIND {
            return self.may(author, "undo", (kind, record));
        }
        let Ok(access) = &self.access else {
            return false;
        };
        let record = access
            .policy
            .node()
            .app(self.app.as_str())
            .kind(kind)
            .resource(record);
        access.allows(
            &collab_types::receipt::moderating_undo(record),
            tilo_action_types::ActionKind::Undoable,
            self.now,
        )
    }

    /// Whether `author` may make the change `stamp` names on `record`, a record of `kind`, both
    /// by every verb it names ([`tilo_resource_store::admit::named_verbs`]) and, for a step
    /// through history, by whose step it moves ([`Self::may`], [`Self::may_take_back`]), judged
    /// at that record's node; and if not, why.
    pub(super) fn judge(
        &self,
        author: &[u8; 32],
        stamp: &collab_types::Stamp,
        taken_back: &tilo_resource_store::TakenBack,
        (kind, record): (&str, &str),
    ) -> Result<(), tilo_resource_store::Refusal> {
        let refused = |verb: &str| match &self.access {
            _ if *author != self.author => "another device's change is not this write's".to_owned(),
            Err(why) => format!(
                "the governance it was written under gives its author no access here: {why}"
            ),
            Ok(_) => format!(
                "the governance it was written under grants its author no `{verb}` on `{kind}`"
            ),
        };
        // Its own verb, and every action of a group its entry names: any of them admits its writes.
        // An empty verb, which `named_verbs` leaves out, is asked for too.
        let own = stamp.verb.is_empty().then_some("");
        let mut verbs = own.into_iter().chain(named_verbs(stamp));
        if let Some(verb) = verbs.find(|verb| !self.may(author, verb, (kind, record))) {
            return Err(tilo_resource_store::Refusal::NotPermitted(refused(verb)));
        }
        if !self.may_take_back(author, stamp, taken_back, (kind, record)) {
            return Err(tilo_resource_store::Refusal::NotYourStep);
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
    use tilo_resource_store::TakenBack;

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
            grants.judge(
                &DEVICE,
                &typed,
                &TakenBack::Nothing,
                (kind, &format!("view-of-{EDITOR}"))
            ),
            Ok(()),
            "the editor's own view"
        );
        assert!(
            grants
                .judge(
                    &DEVICE,
                    &typed,
                    &TakenBack::Nothing,
                    (kind, &format!("view-of-{OWNER}"))
                )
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

    /// The stamp of `invoker`'s undo of one invocation, as a store's undo writes it.
    fn undo_by(invoker: &str) -> collab_types::Stamp {
        use tilo_actions::{ActionContext, Did, HistoryOp, HistoryStep};
        collab_types::Stamp {
            verb: "$undo".to_owned(),
            invoker: invoker.to_owned(),
            undoes: Some("the invocation".to_owned()),
            context: Some(Box::new(ActionContext {
                what: Some(Did::History(HistoryStep {
                    op: HistoryOp::Undo,
                    steps: 1,
                    of: None,
                    undoes: Some("the invocation".to_owned()),
                    verb: VERB.to_owned(),
                })),
                ..ActionContext::default()
            })),
            ..collab_types::Stamp::default()
        }
    }

    /// The lookup for `member`, who holds `role` in a workspace the owner made.
    fn grants_of(member: &str, role: Role) -> VerbGrants {
        let mut policy = WorkspacePolicy::new(WORKSPACE, OWNER);
        policy.members.insert(member.to_owned(), role.into());
        let access = MemberAccess::person(Arc::new(policy), member);
        VerbGrants::of(Ok(access), APP, DEVICE, tilo_clock::wall())
    }

    /// Taking back a step is judged by whose step it is: an Editor takes back their own, and the
    /// steps an agent took for them, and not the owner's, which is moderation; a Moderator may.
    #[test]
    fn a_member_takes_back_their_own_step_and_a_moderator_anyones() {
        const MODERATOR: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
        let at = (KIND, "a-task");
        let owners = tilo_actions::Acting::person(OWNER);
        let editor = grants_of(EDITOR, Role::Editor);
        assert_eq!(
            editor.judge(
                &DEVICE,
                &undo_by(EDITOR),
                &TakenBack::Step(Some(owners.clone())),
                at
            ),
            Err(tilo_resource_store::Refusal::NotYourStep),
            "an Editor may not take back the owner's step"
        );
        assert_eq!(
            editor.judge(&DEVICE, &undo_by(EDITOR), &TakenBack::Step(None), at),
            Err(tilo_resource_store::Refusal::NotYourStep),
            "nor a step that names nobody"
        );
        assert_eq!(
            super::super::refused_words(&tilo_resource_store::Refusal::NotYourStep),
            "You can only undo your own changes here.",
            "the Editor reads why in their words"
        );
        assert_eq!(
            crate::i18n::message(
                Some("de-DE"),
                "store-refused-not-your-step",
                &tilo_history::FluentArgs::new()
            ),
            "Du kannst hier nur deine eigenen Änderungen rückgängig machen."
        );
        let own = tilo_actions::Acting::person(EDITOR);
        assert_eq!(
            editor.judge(&DEVICE, &undo_by(EDITOR), &TakenBack::Step(Some(own)), at),
            Ok(()),
            "their own step is theirs to take back"
        );
        let agents = tilo_actions::Acting::agent("scout", EDITOR)
            .acting_for(tilo_actions::Acting::person(EDITOR));
        assert_eq!(
            editor.judge(
                &DEVICE,
                &undo_by(EDITOR),
                &TakenBack::Step(Some(agents)),
                at
            ),
            Ok(()),
            "and so is the step their agent took for them"
        );
        let moderator = grants_of(MODERATOR, Role::Moderator);
        assert_eq!(
            moderator.judge(
                &DEVICE,
                &undo_by(MODERATOR),
                &TakenBack::Step(Some(owners)),
                at
            ),
            Ok(()),
            "a Moderator may take back anyone's step"
        );
    }

    /// A refused change says which check refused it: the grant its verb lacks, or the access the
    /// governance it was written under gives its author none of.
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
                no_access,
                made(VERB),
                "the governance it was written under gives its author no access here: its \
                 governance is not here yet",
            ),
        ];
        for (grants, stamp, why) in rows {
            assert_eq!(
                grants.judge(&DEVICE, &stamp, &TakenBack::Nothing, (KIND, "a-task")),
                Err(tilo_resource_store::Refusal::NotPermitted(why.to_owned()))
            );
        }
        assert_eq!(
            grants(policy(Answer::Allow)).judge(
                &DEVICE,
                &made(VERB),
                &TakenBack::Nothing,
                (KIND, "a-task")
            ),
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
