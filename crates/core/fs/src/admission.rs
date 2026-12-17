//! Who may change a workspace's files through this filesystem: the workspace's own action
//! grants, asked the way every receiver of the change asks them.
//!
//! A program that writes, renames or removes a file in the mount makes a file action of the
//! tree ([`fs_protocol::FileAction`]), signed by this device and naming who made it
//! ([`crate::writer`]). Every holder of the workspace then decides that change by the author
//! device's access in the workspace, invoked by the change's invoker
//! ([`tilo_action_policy::MemberAccess::invoked_by`]), at the file action's node
//! ([`fs_protocol::file_action::verb_node`]), and merges it only on an outright Allow. The mount
//! asks the same question before it writes: a change no holder would take is refused here, as a
//! read-only file system, instead of being written on this device and never reaching anyone.
//! A role change, a revoked grant or an agent's narrowed delegation answers at the next
//! operation; nothing is decided at mount time.
//!
//! Nothing is admitted without the workspace's policy. A mount shown before this device holds
//! it (the first seconds after a login) holds each write until the policy arrives rather than
//! refusing it, so a person's first save does not fail; once a policy is held, a source that
//! cannot be read for a moment answers with the newest one held.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tilo_action_policy::{Answer, Context, MemberAccess, TreePath, WorkspacePolicy};
use tilo_action_types::ActionKind;
use tilo_lock::MutexRecover as _;
use tilo_member_types::{Acting, MemberId};

/// How long a policy read from its source answers before it is read again: a burst of file
/// operations asks once, and a changed policy answers within a second.
const POLICY_FRESH: Duration = Duration::from_secs(1);

/// How long a write waits for the workspace's policy while this device holds none yet: long
/// enough for a device that just logged in to receive it, after which the write is refused.
const POLICY_WAIT: Duration = Duration::from_secs(120);

/// How often a waiting write asks the source again.
const POLICY_POLL: Duration = Duration::from_millis(50);

/// Where the workspace's policy comes from, as this device holds it now; `None` while it holds
/// none.
pub type PolicySource = dyn Fn() -> Option<WorkspacePolicy> + Send + Sync;

/// The workspace's policy and the person it knows this device as, as this device holds the
/// workspace now; `None` while it holds no policy, or names the device as no one's yet.
pub type AdmittingSource = dyn Fn() -> Option<(WorkspacePolicy, MemberId)> + Send + Sync;

/// Whether a file action this device signs, naming `invoker` and taking `action`, may take the
/// action at the node and kind `at` names, from the device's own access in the workspace: what
/// every receiver of the change decides it by (`tilo_peer_state::StatePeer::decides_invoked`).
pub type Decides = dyn Fn(&MemberAccess, &Acting, &tilo_actions::ActionKey, (&TreePath, ActionKind)) -> Answer
    + Send
    + Sync;

/// A policy held, with the person at this device it answers for.
type Held = (Arc<WorkspacePolicy>, Acting);

/// The admission of the file actions one mount writes for one workspace.
pub struct FileAdmission {
    /// The policy, and the device writing the changes as receivers name their author: the
    /// person the workspace knows it as, on their own device.
    source: Box<AdmittingSource>,
    /// Whom a file action naming an invoker is decided as ([`Decides`]).
    decides: Box<Decides>,
    held: Mutex<Option<(Instant, Held)>>,
    /// Whether the policy last asked names an app in a grant ([`Self::names_apps`]).
    names_apps: Mutex<Option<(Arc<WorkspacePolicy>, bool)>>,
    /// How long a write waits for a first policy ([`POLICY_WAIT`]).
    wait: Duration,
    /// On a mount that decides the apps alone ([`Self::for_hosted_apps`]): the person whose
    /// own requests the mount's access list decides, as their id.
    apps_alone: Option<String>,
    /// The policy the device daemon tells, where that is the source, and which telling of it
    /// the policy held was read after: a newer one is read at once, not after
    /// [`POLICY_FRESH`].
    told: Option<(Arc<ToldPolicy>, std::sync::atomic::AtomicU64)>,
}

impl std::fmt::Debug for FileAdmission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileAdmission").finish_non_exhaustive()
    }
}

impl FileAdmission {
    /// The admission of what this device writes for `person` (their root key, hex), deciding by
    /// the policy `source` reads. `None` for a person key that is none.
    #[must_use]
    pub fn new(person: &str, source: Box<PolicySource>, decides: Box<Decides>) -> Option<Self> {
        let person = MemberId::parsed_person(person)?;
        Some(Self::known_as(
            Box::new(move || source().map(|policy| (policy, person.clone()))),
            decides,
        ))
    }

    /// The admission of what this device writes for the person its workspace knows it as,
    /// deciding by the policy: both as `source` reads them, and an action naming an invoker as
    /// `decides` says. A device certified for more than one person acts in each workspace as the
    /// one it was admitted for there.
    #[must_use]
    pub fn known_as(source: Box<AdmittingSource>, decides: Box<Decides>) -> Self {
        Self {
            source,
            decides,
            held: Mutex::new(None),
            names_apps: Mutex::new(None),
            wait: POLICY_WAIT,
            apps_alone: None,
            told: None,
        }
    }

    /// The admission of the apps the device's app host runs, acting for `person` (their root
    /// key, hex) on a mount whose access list decides the person's own requests: each app
    /// decided by its own grant in the policy the device daemon told (`policy`), for the
    /// workspace whose folder `layout` shows. Nothing an app asks is admitted while no policy is
    /// told. `None` for a person key that is none.
    #[must_use]
    pub fn for_hosted_apps(
        person: &str,
        policy: Arc<ToldPolicy>,
        layout: crate::fs::layout::Layout,
    ) -> Option<Self> {
        let person = MemberId::parsed_person(person)?;
        let id = Acting::member(person.clone()).person_id()?.to_owned();
        let told = Arc::clone(&policy);
        let mut admission = Self::known_as(
            Box::new(move || {
                policy
                    .of(layout.served())
                    .map(|policy| (policy, person.clone()))
            }),
            access_invoked_by(),
        )
        .waiting_at_most(Duration::ZERO);
        admission.apps_alone = Some(id);
        admission.told = Some((told, std::sync::atomic::AtomicU64::new(0)));
        Some(admission)
    }

    /// Whether this admission decides what `invoker` (the person at this device when `None`)
    /// does: everyone's on a person's own mount, an app's alone on one whose access list
    /// decides the person ([`Self::for_hosted_apps`]).
    #[must_use]
    pub fn decides(&self, invoker: Option<&Acting>) -> bool {
        self.apps_alone.is_none() || invoker.is_some_and(|invoker| invoker.app.is_some())
    }

    /// The same admission, a write waiting at most `wait` for a first policy.
    #[must_use]
    pub const fn waiting_at_most(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// The workspace's policy: the one read within [`POLICY_FRESH`], else the source's now,
    /// else the newest held. With none ever held, waits for the source to have one.
    fn policy(&self) -> Option<Held> {
        let held = self.held.lock_recover().clone();
        if let Some((read, policy)) = &held
            && self.fresh(*read)
        {
            return Some(policy.clone());
        }
        if let Some(policy) = self.read() {
            return Some(policy);
        }
        if let Some((_, policy)) = held {
            return Some(policy);
        }
        let started = Instant::now();
        while started.elapsed() < self.wait {
            std::thread::sleep(POLICY_POLL.min(self.wait.saturating_sub(started.elapsed())));
            if let Some(policy) = self.read() {
                return Some(policy);
            }
        }
        None
    }

    /// [`Self::policy`] without waiting for a first one: `None` while none is held.
    fn policy_now(&self) -> Option<Held> {
        let held = self.held.lock_recover().clone();
        if let Some((read, policy)) = &held
            && self.fresh(*read)
        {
            return Some(policy.clone());
        }
        self.read().or_else(|| held.map(|(_, policy)| policy))
    }

    /// Whether a policy read at `read` still answers: read within [`POLICY_FRESH`], and after
    /// the newest telling of a told policy.
    fn fresh(&self, read: Instant) -> bool {
        read.elapsed() < POLICY_FRESH
            && self.told.as_ref().is_none_or(|(told, seen)| {
                told.tellings() == seen.load(std::sync::atomic::Ordering::Acquire)
            })
    }

    /// The source's policy now, kept as the newest held.
    fn read(&self) -> Option<Held> {
        if let Some((told, seen)) = &self.told {
            seen.store(told.tellings(), std::sync::atomic::Ordering::Release);
        }
        let (policy, person) = (self.source)()?;
        let policy = (Arc::new(policy), Acting::member(person));
        *self.held.lock_recover() = Some((Instant::now(), policy.clone()));
        Some(policy)
    }

    /// The person the workspace knows this device as (their id), as last read: whom a program
    /// writing in the folder writes for. Never waits; `None` while nothing names them.
    #[must_use]
    pub fn person(&self) -> Option<String> {
        if let Some(person) = &self.apps_alone {
            return Some(person.clone());
        }
        let held = self.held.lock_recover().clone();
        let fresh = held
            .as_ref()
            .filter(|(read, _)| self.fresh(*read))
            .map(|(_, held)| held.clone());
        let (_, acting) = fresh
            .or_else(|| self.read())
            .or_else(|| held.map(|(_, held)| held))?;
        acting.person_id().map(str::to_owned)
    }

    /// Whether the filesystem may show this workspace's files to the device.
    #[must_use]
    pub fn reads(&self) -> bool {
        if self.apps_alone.is_some() {
            return true;
        }
        self.policy().is_some_and(|(policy, signer)| {
            let access = MemberAccess::new(policy, signer);
            let document = access.node(
                &tilo_action_policy::TreePath::root()
                    .app(fs_protocol::tree::FILES_APP)
                    .resource(fs_protocol::tree::document_id()),
            );
            access.answer(
                &document,
                ActionKind::Read,
                &Context::at_time(tilo_clock::wall()),
            ) == Answer::Allow
        })
    }

    /// Whether the workspace's policy names any app in a grant of something of its files: only
    /// then can an app read less of them than the person it runs for, and only then is a reading
    /// process's app worth naming ([`Self::app_reads`]). Asked on every lookup, so the answer is
    /// kept for the policy held.
    #[must_use]
    pub fn names_apps(&self) -> bool {
        let Some((policy, _)) = self.policy_now() else {
            return false;
        };
        let mut known = self.names_apps.lock_recover();
        if let Some((of, names)) = &*known
            && Arc::ptr_eq(of, &policy)
        {
            return *names;
        }
        let files = tilo_action_policy::TreePath::workspace(policy.workspace.clone())
            .joined(&fs_protocol::file_action::tree_node());
        let names = policy.grants.iter().any(|grant| {
            matches!(grant.grantee, tilo_action_policy::Grantee::App(_))
                && grant.node.overlaps(&files)
        });
        *known = Some((policy, names));
        names
    }

    /// Whether the app `invoker` names, acting for the person at this device, may read the
    /// tree's node `node` (the tree as a whole with no node named): the person's own access,
    /// bounded by what the workspace's grants to that app answer there ([`app_answer`]). Decided
    /// at the node the file actions on it are, as [`Self::admits`] decides a write there; an ask
    /// is a refusal, as nobody answers one for a read either.
    #[must_use]
    pub fn app_reads(&self, invoker: &Acting, node: Option<&str>) -> bool {
        let Some((policy, signer)) = self.policy() else {
            return false;
        };
        let access = MemberAccess::new(policy, signer);
        let tree = fs_protocol::file_action::tree_node();
        let at = access.node(&match node {
            Some(node) => tree.item(node),
            None => tree,
        });
        let cx = Context::at_time(tilo_clock::wall());
        let person = access.invoked_by(invoker).map_or(Answer::Deny, |access| {
            access.answer(&at, ActionKind::Read, &cx)
        });
        person.min(app_answer(
            &access.policy,
            invoker,
            &at,
            ActionKind::Read,
            &cx,
        )) == Answer::Allow
    }

    /// Whether the workspace's grants to the app `invoker` acts through let it take the file
    /// action `verb` at the tree's node `node` (the tree as a whole with no node named): what a
    /// change an app makes reaches besides the node it names, as the folder a new file is made
    /// in, or the folder and file a move puts it over ([`app_answer`]).
    #[must_use]
    pub fn app_admits(&self, invoker: &Acting, node: Option<&str>, verb: &str) -> bool {
        let Some((policy, signer)) = self.policy() else {
            return false;
        };
        let access = MemberAccess::new(policy, signer);
        let at = access.node(&fs_protocol::file_action::verb_node(node, verb));
        app_answer(
            &access.policy,
            invoker,
            &at,
            ActionKind::Undoable,
            &Context::at_time(tilo_clock::wall()),
        ) == Answer::Allow
    }

    /// Whether `invoker` (the person at this device when `None`) may take the file action
    /// `verb` on the tree's node `node`, or on the tree as a whole with no node named, inside the
    /// folders `above` (their nodes, nearest first). Waits for the workspace's policy while this
    /// device holds none, and is refused only once that wait ends without one: no receiver could
    /// decide it either.
    ///
    /// A Deny on writing the item or any folder above it is final
    /// ([`tilo_action_policy::item`]): whatever the workspace grants at the file action's node,
    /// nothing is written there.
    #[must_use]
    pub fn admits(
        &self,
        invoker: Option<&Acting>,
        (node, above): (Option<&str>, &[String]),
        verb: &str,
    ) -> bool {
        if !self.decides(invoker) {
            return true;
        }
        let Some((policy, signer)) = self.policy() else {
            return false;
        };
        let workspace = policy.workspace.clone();
        let access = MemberAccess::new(policy, signer);
        let at = access.node(&fs_protocol::file_action::verb_node(node, verb));
        let chain: Vec<TreePath> = (node.into_iter().chain(above.iter().map(String::as_str)))
            .map(|item| fs_protocol::file_action::node_scope(&workspace, item))
            .collect();
        let cx = Context::at_time(tilo_clock::wall());
        let denied = |access: &MemberAccess| {
            (access.authority()).denied_on(&chain, ActionKind::Undoable, &cx)
        };
        if denied(&access)
            || invoker
                .and_then(|invoker| access.invoked_by(invoker))
                .is_some_and(|invoked| denied(&invoked))
        {
            return false;
        }
        // An ask is a refusal: nobody answers one for a file operation, and no receiver takes a
        // change on one.
        if let Some(invoker) = invoker {
            let action = tilo_actions::ActionKey::new(
                fs_protocol::tree::FILES_APP,
                fs_protocol::file_action::FILE_ACTION_TYPE,
                verb,
            );
            (self.decides)(&access, invoker, &action, (&at, ActionKind::Undoable)).min(app_answer(
                &access.policy,
                invoker,
                &at,
                ActionKind::Undoable,
                &cx,
            )) == Answer::Allow
        } else {
            access.answer(&at, ActionKind::Undoable, &cx) == Answer::Allow
        }
    }
}

/// A file action naming an invoker decided by the device's own access in the workspace, and
/// that access as the invoker acts through it: what a mount the device daemon does not serve
/// decides by, holding none of the daemon's saved shortcuts.
fn access_invoked_by() -> Box<Decides> {
    Box::new(|access, invoker, _, (node, kind)| {
        let cx = Context::at_time(tilo_clock::wall());
        access.answer(node, kind, &cx).min(
            access
                .invoked_by(invoker)
                .map_or(Answer::Deny, |access| access.answer(node, kind, &cx)),
        )
    })
}

/// The policy of the workspace a mount serves, as the device daemon last told the mount it:
/// what a mount the daemon does not serve in its own process decides apps by.
#[derive(Debug, Default)]
pub struct ToldPolicy {
    held: Mutex<Option<(String, WorkspacePolicy)>>,
    /// How many times a policy was told.
    tellings: std::sync::atomic::AtomicU64,
}

impl ToldPolicy {
    /// Hold what the daemon told: the workspace's id and its policy (JSON), replacing what it
    /// told before.
    ///
    /// # Errors
    /// What was told is no workspace's policy.
    pub fn told(&self, json: &str) -> Result<(), serde_json::Error> {
        let told = serde_json::from_str(json)?;
        *self.held.lock_recover() = Some(told);
        self.tellings
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Ok(())
    }

    /// How many times a policy was told: a holder of an older one reads it again.
    #[must_use]
    pub fn tellings(&self) -> u64 {
        self.tellings.load(std::sync::atomic::Ordering::Acquire)
    }

    /// The policy last told, when it is the one of `served`, the workspace whose folder the
    /// mount shows (any, for a mount that shows its one tree at its root): `None` while none
    /// was told.
    #[must_use]
    pub fn of(&self, served: Option<&str>) -> Option<WorkspacePolicy> {
        self.held
            .lock_recover()
            .as_ref()
            .filter(|(workspace, _)| served.is_none_or(|served| served == workspace))
            .map(|(_, policy)| policy.clone())
    }
}

/// What the workspace's grants to the app `invoker` acts through answer for `kind` at `node`:
/// Allow where none of them reaches the node, so an app reads and writes what its person does
/// until the workspace says otherwise there. A grant that refuses the app the node, or any node
/// above it, refuses it, whatever the person may do.
fn app_answer(
    policy: &WorkspacePolicy,
    invoker: &Acting,
    node: &TreePath,
    kind: ActionKind,
    cx: &Context<'_>,
) -> Answer {
    let Some(app) = &invoker.app else {
        return Answer::Allow;
    };
    let decided = tilo_action_policy::decide(
        &policy.grants,
        &[tilo_action_policy::Grantee::app(app.as_str())],
        node,
        kind,
        cx,
    );
    decided.grant().map_or(Answer::Allow, |_| decided.answer)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fs_protocol::file_action::verbs;
    use tilo_action_policy::Role;

    const OWNER: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const EDITOR: &str = "2222222222222222222222222222222222222222222222222222222222222222";
    const VIEWER: &str = "3333333333333333333333333333333333333333333333333333333333333333";

    fn policy() -> WorkspacePolicy {
        let mut policy = WorkspacePolicy::new("w", OWNER);
        policy.members.insert(EDITOR.into(), Role::Editor.into());
        policy.members.insert(VIEWER.into(), Role::Viewer.into());
        policy
    }

    /// A device's own access invoked by the invoker, as a workspace with no saved shortcuts
    /// decides it.
    pub(crate) fn invoked_by() -> Box<Decides> {
        super::access_invoked_by()
    }

    fn admission(person: &str, policy: Option<WorkspacePolicy>) -> FileAdmission {
        let policy = Mutex::new(policy);
        FileAdmission::new(
            person,
            Box::new(move || policy.lock_recover().clone()),
            invoked_by(),
        )
        .expect("a person's key")
        .waiting_at_most(Duration::from_millis(200))
    }

    /// An admission whose source has a policy only from its `arrives`-th read on, and none
    /// again from its `leaves`-th.
    fn arriving(arrives: usize, leaves: usize) -> FileAdmission {
        let reads = std::sync::atomic::AtomicUsize::new(0);
        FileAdmission::new(
            EDITOR,
            Box::new(move || {
                let read = reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                (arrives..leaves).contains(&read).then(policy)
            }),
            invoked_by(),
        )
        .expect("a person's key")
        .waiting_at_most(Duration::from_secs(10))
    }

    /// A file action the workspace asks its person about first is refused: nobody answers for a
    /// file operation, and no receiver takes a change on a question.
    #[test]
    fn a_file_action_asked_first_is_refused() {
        let decided = |answer: Answer| {
            FileAdmission::new(
                EDITOR,
                Box::new(|| Some(policy())),
                Box::new(move |_, _, _, _| answer),
            )
            .expect("a person's key")
            .admits(Some(&Acting::person(EDITOR)), (None, &[]), verbs::WRITE)
        };
        assert!(decided(Answer::Allow));
        assert!(!decided(Answer::Ask));
    }

    tilo_test_env::scenario! {
        fn a_mount_admits_a_file_action_as_the_workspace_decides_it;

        phase the_role_decides_what_the_person_at_this_device_changes;
        {
            for verb in verbs::ALL {
                assert!(admission(OWNER, Some(policy())).admits(None, (Some("n1"), &[]), verb));
                assert!(admission(EDITOR, Some(policy())).admits(None, (Some("n1"), &[]), verb));
                assert!(!admission(VIEWER, Some(policy())).admits(None, (Some("n1"), &[]), verb));
            }
        }

        phase a_device_acts_as_the_person_its_workspace_knows_it_as;
        {
            // The device is certified for a person the workspace has no role for, and admitted
            // into it as another: what it shows and writes is the admitted person's to decide.
            const STRANGER: &str =
                "4444444444444444444444444444444444444444444444444444444444444444";
            assert!(!admission(STRANGER, Some(policy())).reads());
            let known = |person: Option<&'static str>| {
                FileAdmission::known_as(
                    Box::new(move || Some((policy(), MemberId::parsed_person(person?)?))),
                    invoked_by(),
                )
                .waiting_at_most(Duration::from_millis(200))
            };
            assert!(known(Some(EDITOR)).reads());
            assert_eq!(known(Some(EDITOR)).person().as_deref(), Some(EDITOR));
            assert!(known(Some(EDITOR)).admits(None, (Some("n1"), &[]), verbs::WRITE));
            assert!(known(Some(VIEWER)).reads());
            assert!(!known(Some(VIEWER)).admits(None, (Some("n1"), &[]), verbs::WRITE));
            // A workspace that names the device as no one's yet shows and takes nothing.
            assert!(!known(None).reads());
            assert_eq!(known(None).person(), None);
            assert!(!known(None).admits(None, (Some("n1"), &[]), verbs::WRITE));
        }

        phase nothing_is_written_while_no_policy_is_held;
        {
            assert!(!admission(OWNER, None).admits(None, (None, &[]), verbs::WRITE));
        }

        phase a_first_write_waits_for_the_policy_instead_of_failing;
        {
            // The device has no policy for its first few reads, as right after a login.
            let admission = arriving(5, usize::MAX);
            assert!(admission.admits(None, (Some("n1"), &[]), verbs::WRITE));
        }

        phase a_policy_held_answers_while_the_source_cannot_be_read;
        {
            let admission = arriving(0, 1);
            assert!(admission.admits(None, (Some("n1"), &[]), verbs::WRITE));
            std::thread::sleep(POLICY_FRESH);
            assert!(
                admission.admits(None, (Some("n1"), &[]), verbs::WRITE),
                "the newest policy held still answers"
            );
        }

        phase a_handed_agent_writes_for_its_person_within_their_role;
        {
            let agent = |person: &str| {
                Acting::agent("claude", person)
                    .handed()
                    .in_session("s1")
                    .acting_for(Acting::person(person))
            };
            let for_editor = agent(EDITOR);
            let editor = admission(EDITOR, Some(policy()));
            assert!(editor.admits(Some(&for_editor), (None, &[]), verbs::WRITE));
            let for_viewer = agent(VIEWER);
            let viewer = admission(VIEWER, Some(policy()));
            assert!(!viewer.admits(Some(&for_viewer), (None, &[]), verbs::WRITE));
        }

        phase an_invoker_is_decided_as_the_workspace_decides_it;
        {
            // The device's own access does not write for an automation acting for the owner;
            // the workspace decides it as the owner's run when that action is a step of theirs.
            let run = Acting::automation("nightly").acting_for(Acting::person(OWNER));
            let asked = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&asked);
            let decides: Box<Decides> = Box::new(move |access, invoker, action, (node, kind)| {
                seen.lock_recover().push(action.clone());
                MemberAccess::person(access.policy.clone(), OWNER)
                    .invoked_by(invoker)
                    .filter(|_| action.action == verbs::WRITE)
                    .map_or(Answer::Deny, |access| {
                        access.answer(node, kind, &Context::at_time(tilo_clock::wall()))
                    })
            });
            let policy = policy();
            let admission =
                FileAdmission::new(EDITOR, Box::new(move || Some(policy.clone())), decides)
                    .expect("a person's key");
            assert!(admission.admits(Some(&run), (Some("n1"), &[]), verbs::WRITE));
            assert!(!admission.admits(Some(&run), (Some("n1"), &[]), verbs::TRASH));
            assert_eq!(
                asked.lock_recover().first(),
                Some(&tilo_actions::ActionKey::new(
                    fs_protocol::tree::FILES_APP,
                    fs_protocol::file_action::FILE_ACTION_TYPE,
                    verbs::WRITE,
                )),
                "the file action is the action the run takes"
            );
        }

        phase a_program_writes_with_its_person_s_access;
        {
            let editor = crate::writer::Writer::Program {
                id: "org.gnome.TextEditor".into(),
                name: "Text Editor".into(),
            };
            let app = crate::writer::Writer::App { id: "so.tilo.notes".into() };
            for writer in [editor, app] {
                for (person, may) in [(OWNER, true), (EDITOR, true), (VIEWER, false)] {
                    let invoker = writer.invoker(Some(person)).expect("a program names itself");
                    let admits = admission(person, Some(policy())).admits(
                        Some(&invoker.acting),
                        (Some("n1"), &[]),
                        verbs::WRITE,
                    );
                    assert_eq!(admits, may, "{writer:?} for {person}");
                }
            }
        }

        phase a_deny_on_the_tree_refuses_even_its_owner_s_agent;
        {
            let mut denied = policy();
            denied.grants.push(tilo_action_policy::Grant::new(
                "no-agent-writes",
                tilo_action_policy::Grantee::agent("claude", OWNER),
                tilo_action_policy::TreePath::workspace("w")
                    .joined(&fs_protocol::file_action::tree_node()),
                tilo_action_types::KindSet::UNDOABLE,
                Answer::Deny,
                tilo_action_policy::Grantee::person(OWNER),
            ));
            let agent = Acting::agent("claude", OWNER)
                .handed()
                .acting_for(Acting::person(OWNER));
            let admission = admission(OWNER, Some(denied));
            assert!(!admission.admits(Some(&agent), (Some("n1"), &[]), verbs::WRITE));
            assert!(admission.admits(None, (Some("n1"), &[]), verbs::WRITE));
        }

        phase a_deny_on_writing_a_folder_refuses_every_write_inside_it;
        {
            let mut denied = policy();
            denied.grants.push(tilo_action_policy::Grant::new(
                "no-writes-in-f1",
                tilo_action_policy::Grantee::person(EDITOR),
                fs_protocol::file_action::node_scope("w", "f1"),
                tilo_action_types::KindSet::UNDOABLE,
                Answer::Deny,
                tilo_action_policy::Grantee::person(OWNER),
            ));
            let editor = admission(EDITOR, Some(denied));
            let inside = ["f1".to_owned()];
            for verb in verbs::ALL {
                assert!(!editor.admits(None, (Some("n1"), &inside), verb), "{verb} in f1");
                assert!(!editor.admits(None, (Some("f1"), &[]), verb), "{verb} on f1");
                assert!(editor.admits(None, (Some("n2"), &[]), verb), "{verb} beside f1");
            }
            let run = Acting::agent("claude", EDITOR)
                .handed()
                .acting_for(Acting::person(EDITOR));
            assert!(!editor.admits(Some(&run), (Some("n1"), &inside), verbs::WRITE));
        }
    }
}
