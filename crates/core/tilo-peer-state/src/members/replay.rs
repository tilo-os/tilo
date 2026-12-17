//! The workspace's membership, derived from its operations, the same way on
//! every device.
//!
//! Every receiver keeps every operation it is sent (admission refuses a
//! changed or unproven blob, never a member's own change), so the set of
//! operations a device holds is the workspace's record of who changed what.
//! Replay is a function of that set and the workspace's owner alone:
//!
//! - the workspace starts as its owner's ([`WorkspacePolicy::new`]): the owner
//!   and every role's preset grants, no one else;
//! - the operations are applied in one deterministic order: no operation
//!   before one it was written on top of, and operations written concurrently
//!   ordered by their author's access in the workspace as it stands when
//!   they are reached — the owner's first, then an administrator's, then
//!   everyone else's — and, among equals, by id;
//! - each is decided against the membership at the point it is reached
//!   ([`tilo_action_policy::WorkspacePolicy::apply`]), and an admission by
//!   the invitation it redeems as the membership then stands, so an operation
//!   a writer was not allowed to make changes nothing, and every device
//!   holding the same operations applies exactly the same ones.
//!
//! Two devices that hold the same operations therefore hold the same
//! membership. A device that holds fewer catches up as operations arrive; one
//! that holds an operation it cannot apply keeps it and is unaffected by it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use automerge::{AutoCommit, ROOT, ReadDoc, ScalarValue, Value, transaction::Transactable};
use tilo_action_policy::agent_answers::is_answer;
use tilo_action_policy::{Change, Context, GrantId, Grantee, Role, WorkspacePolicy, roles};

use super::op::{MembershipOpCommand, OpId, SignedMembershipOp};
use crate::state::signer_access;
use crate::workspace::GovernanceRow;

/// The operations a workspace document holds, by id.
pub type HeldOps = BTreeMap<OpId, std::sync::Arc<SignedMembershipOp>>;

/// Every operation `doc` holds, by id, that proves its author in `workspace`. A blob that
/// does not decode, or whose signature is not its author device's, is kept in
/// the document and ignored here: admission refuses such a blob, and one sent
/// another way still never counts.
#[must_use]
pub fn ops(doc: &AutoCommit, workspace: &str) -> HeldOps {
    raw(doc)
        .into_values()
        .filter_map(|bytes| {
            tilo_failure::ignored!(
                "an operation that does not prove its author, or cannot be keyed by its own id, \
                 counts for nothing",
                SignedMembershipOp::verified_stored(&bytes, workspace).ok()
            )
        })
        .collect()
}

/// The operations no other operation was written on top of: the membership
/// heads a device writing now names as its parents.
#[must_use]
pub fn heads(held: &HeldOps) -> Vec<OpId> {
    let mut heads: BTreeSet<OpId> = held.keys().copied().collect();
    for op in held.values() {
        for parent in &op.parents {
            heads.remove(parent);
        }
    }
    heads.into_iter().collect()
}

/// The workspace's membership as `doc`'s operations make it. No app has a right to its own
/// records, or Settings to the system's settings, in it: that right is whether the app is
/// installed, which the workspace's apps say and its document does not
/// ([`crate::state::with_installed_apps`]).
#[must_use]
pub fn replay(doc: &AutoCommit, workspace: &str) -> WorkspacePolicy {
    let mut policy = stored(doc, workspace);
    policy
        .grants
        .retain(|grant| !tilo_action_policy::roles::is_install_grant(grant));
    policy
}

/// The workspace's membership exactly as `doc`'s operations make it, the grants they keep
/// included: what a new operation is decided against, as every device replaying the log decides
/// it.
#[must_use]
pub fn stored(doc: &AutoCommit, workspace: &str) -> WorkspacePolicy {
    replayed(doc, workspace).policy.clone()
}

/// Whether the replay of `doc` moved the workspace's owner from the one its
/// `owner` row names: the ownership transfer it carries, the one way a
/// workspace's owner changes. A state whose owner moved without one names an
/// owner the workspace was never handed to.
#[must_use]
pub fn owner_moved(doc: &AutoCommit, workspace: &str) -> bool {
    replayed(doc, workspace).owner_moved
}

/// The state `doc` reads as: what [`replay`] and [`owner_moved`] answer from.
fn replayed(doc: &AutoCommit, workspace: &str) -> std::sync::Arc<Replayed> {
    // A change is replayed where it is written and again where it is taken
    // in, from the same document state: the membership that state gives is
    // remembered by its heads. A document with a change still open is not
    // the state its heads name, and is replayed as it is.
    if doc.pending_ops() > 0 {
        return std::sync::Arc::new(replayed_from(doc, workspace));
    }
    let heads = doc.base_heads();
    if let Some(replayed) = recall(workspace, &heads) {
        return replayed;
    }
    let replayed = std::sync::Arc::new(replayed_from(doc, workspace));
    keep(workspace, heads, std::sync::Arc::clone(&replayed));
    replayed
}

/// The membership a document state gives, as [`replay`] keeps it.
#[derive(Clone)]
struct Replayed {
    policy: WorkspacePolicy,
    /// The document keys of the state's operations.
    op_keys: BTreeSet<String>,
    /// The state's membership heads ([`heads`]).
    heads: BTreeSet<OpId>,
    /// Whether an admission the state holds admitted no one: an invitation
    /// part arriving later could let it.
    unadmitted: bool,
    /// Whether a transfer the state carries moved the owner from the one its
    /// `owner` row names.
    owner_moved: bool,
    /// When each grant the state's operations write was given, in nanoseconds
    /// since the Unix epoch, by its id: the latest time an operation wrote it.
    grant_times: BTreeMap<GrantId, u64>,
    /// The operations the replay applied, with the people each is about: what a reader of the
    /// workspace's members takes a change's subject from ([`subjects`]). An operation its author
    /// was not allowed to make changed nothing, and names no one.
    applied: BTreeMap<OpId, Vec<Subject>>,
    /// The grants operations took back, and those taken back before each.
    take_backs: TakeBacks,
}

/// One person an applied membership operation is about, with the action it took on them: a
/// change's verb (`ban`, `set-role`), or `join` for an admission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subject {
    pub action: &'static str,
    pub person: String,
}

/// The people each operation the replay of `doc` applied is about, by the operation's id
/// ([`Subject`]): read from the signed operation itself, never from what a change's message
/// says, and only of an operation its author was allowed to make.
#[must_use]
pub fn subjects(doc: &AutoCommit, workspace: &str) -> BTreeMap<OpId, Vec<Subject>> {
    replayed(doc, workspace).applied.clone()
}

/// The people `op`, applied, is about.
fn subjects_of(op: &SignedMembershipOp) -> Vec<Subject> {
    match &op.command {
        MembershipOpCommand::Admit { person, .. } | MembershipOpCommand::Enter { person, .. } => {
            vec![Subject {
                action: roles::governance::JOIN,
                person: hex::encode(person),
            }]
        }
        MembershipOpCommand::Project { changes } => changes
            .iter()
            .filter_map(|change| {
                Some(Subject {
                    action: change.action(),
                    person: change.person()?.to_owned(),
                })
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Number of lock shards for cached membership replay states so concurrent
/// readers across many workspaces do not contend on a single mutex.
const STATE_SHARDS: usize = 32;
/// The states of one workspace a write and the admissions after it read
/// again.
const REMEMBERED: usize = 2;
/// The workspaces whose states are kept per shard (32 * 64 = 2,048 total).
const WORKSPACES_PER_SHARD: usize = 64;

/// The document states whose membership was read, by workspace and heads.
type Shard = std::sync::Mutex<crate::kept_states::KeptStates<std::sync::Arc<Replayed>>>;

fn states() -> &'static [Shard; STATE_SHARDS] {
    static STATES: std::sync::OnceLock<[Shard; STATE_SHARDS]> = std::sync::OnceLock::new();
    STATES.get_or_init(|| {
        std::array::from_fn(|_| {
            std::sync::Mutex::new(crate::kept_states::KeptStates::new(
                REMEMBERED,
                WORKSPACES_PER_SHARD,
            ))
        })
    })
}

fn shard_for(workspace: &str) -> &'static Shard {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in workspace.as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let idx = usize::try_from(hash & ((STATE_SHARDS as u64).saturating_sub(1))).unwrap_or(0);
    #[expect(
        clippy::indexing_slicing,
        reason = "idx is bit-masked to 0..STATE_SHARDS"
    )]
    &states()[idx]
}

pub(crate) fn evict(workspace: &str) {
    if let Ok(mut states) = shard_for(workspace).lock() {
        states.evict(workspace);
    }
}

fn recall(workspace: &str, heads: &[automerge::ChangeHash]) -> Option<std::sync::Arc<Replayed>> {
    shard_for(workspace)
        .lock()
        .ok()
        .and_then(|mut states| states.recall(workspace, heads))
}

fn keep(workspace: &str, heads: Vec<automerge::ChangeHash>, replayed: std::sync::Arc<Replayed>) {
    if let Ok(mut states) = shard_for(workspace).lock() {
        states.keep(workspace, heads, replayed);
    }
}

/// Remember the membership of `after`, the state at `before` with `changes`
/// on top, when the changes add operations written on top of every head the
/// state held and change nothing else a replay reads.
///
/// Such an operation is the last the order reaches, whoever wrote it: every
/// other operation is one it was written on top of. Its effect on the
/// membership remembered for `before` is therefore its effect on the whole
/// replay, and an admission or a name costs no replay of every operation the
/// workspace holds.
pub(crate) fn carry(
    before: &[automerge::ChangeHash],
    after: &AutoCommit,
    changes: &[automerge::Change],
    workspace: &str,
) {
    use crate::state::invitation_receipts::{PARTS_KEY, RECEIPTS_KEY};
    if after.pending_ops() > 0 {
        return;
    }
    let Some(replayed) = recall(workspace, before) else {
        return;
    };
    let mut replayed = std::sync::Arc::unwrap_or_clone(replayed);
    let Some(touched) = crate::workspace::rows::touched(after, changes) else {
        return;
    };
    let mut added: HeldOps = BTreeMap::new();
    for key in touched.keys() {
        match key.as_str() {
            // The owner starts the replay, and a saved set's rules decide
            // the grants assigned from it.
            tilo_desktop_model::projection::WORKSPACE_OWNER_KEY
            | tilo_desktop_model::projection::WORKSPACE_PRESETS_KEY => return,
            // A receipt or part admits no one by itself; one that completes an
            // admission the state turned away makes it replay whole.
            RECEIPTS_KEY | PARTS_KEY if replayed.unadmitted => return,
            _ => {}
        }
        if super::op::keyed(key).is_none() {
            continue;
        }
        if !replayed.op_keys.insert(key.clone()) {
            // An operation the state held, written over.
            return;
        }
        let Some((Value::Scalar(value), _)) = after.get(ROOT, key.as_str()).ok().flatten() else {
            return;
        };
        let ScalarValue::Bytes(bytes) = value.as_ref() else {
            return;
        };
        if let Ok((id, op)) = tilo_failure::ignored!(
            "an operation that does not prove its writer is never applied, so it moves nothing",
            SignedMembershipOp::verified_stored(bytes, workspace)
        ) {
            added.insert(id, op);
        }
    }
    let mut log = Log::new(after, workspace);
    while !added.is_empty() {
        let Some(id) = added
            .iter()
            .find(|(_, op)| replayed.heads.iter().all(|head| op.parents.contains(head)))
            .map(|(id, _)| *id)
        else {
            return;
        };
        let Some(op) = added.remove(&id) else {
            return;
        };
        let owner = replayed.policy.owner.clone();
        let inherited = replayed.take_backs.inherited(&op.parents);
        let superseded = replayed.take_backs.superseding(&op, &inherited);
        let before = grant_ids(&replayed.policy);
        let (admitted, applied) = op_effect(&mut replayed.policy, &op, &mut log, &superseded);
        replayed.take_backs.note(
            id,
            &op,
            inherited,
            &before,
            &grant_ids(&replayed.policy),
            applied,
        );
        replayed.unadmitted |= !admitted;
        if applied {
            replayed.applied.insert(id, subjects_of(&op));
        }
        log.record_entry(&op);
        replayed.owner_moved |= replayed.policy.owner != owner;
        note_grant_times(&op, &mut replayed.grant_times);
        replayed.heads = BTreeSet::from([id]);
    }
    order(&mut replayed.policy);
    // Every carry a test makes is checked against replaying the state.
    #[cfg(test)]
    {
        let whole = read_replay(after, workspace);
        assert!(
            whole.policy == replayed.policy,
            "a carried membership is the one its state replays to"
        );
        assert_eq!(
            whole.owner_moved, replayed.owner_moved,
            "a carried membership moved the owner as its state replays to"
        );
        assert_eq!(
            whole.grant_times, replayed.grant_times,
            "a carried membership names the grants' times as its state replays to"
        );
        assert_eq!(
            whole.applied, replayed.applied,
            "a carried membership applied the operations its state replays"
        );
    }
    keep(workspace, after.base_heads(), std::sync::Arc::new(replayed));
}

/// [`replay`], read from the document.
fn replayed_from(doc: &AutoCommit, workspace: &str) -> Replayed {
    crate::work::replayed();
    read_replay(doc, workspace)
}

/// [`replayed_from`], uncounted.
fn read_replay(doc: &AutoCommit, workspace: &str) -> Replayed {
    let raw = raw(doc);
    let op_keys = raw
        .keys()
        .map(|key| format!("{}/{key}", super::op::MEMBERS_KEY))
        .collect();
    let held: HeldOps = raw
        .into_values()
        .filter_map(|bytes| {
            tilo_failure::ignored!(
                "an operation that does not prove its author, or cannot be keyed by its own id, \
                 counts for nothing",
                SignedMembershipOp::verified_stored(&bytes, workspace).ok()
            )
        })
        .collect();
    let reached = replay_held(doc, workspace, &held);
    Replayed {
        policy: reached.policy,
        op_keys,
        heads: heads(&held).into_iter().collect(),
        unadmitted: reached.unadmitted,
        owner_moved: reached.owner_moved,
        grant_times: grant_times_of(&held),
        applied: reached.applied,
        take_backs: reached.take_backs,
    }
}

/// When each grant `held`'s operations write was given, in nanoseconds since the Unix epoch, by
/// its id: the latest time an operation wrote it. A grant revoked and given again is the time it
/// was last given.
fn grant_times_of(held: &HeldOps) -> BTreeMap<GrantId, u64> {
    let mut times: BTreeMap<GrantId, u64> = BTreeMap::new();
    for op in held.values() {
        note_grant_times(op, &mut times);
    }
    times
}

/// Note in `times` when each grant `op` writes was given, by its id: the latest time an operation
/// wrote one is the time it was last given.
fn note_grant_times(op: &SignedMembershipOp, times: &mut BTreeMap<GrantId, u64>) {
    let MembershipOpCommand::Project { changes } = &op.command else {
        return;
    };
    for change in changes {
        if let Change::Grant(grant) = change {
            times
                .entry(grant.id.clone())
                .and_modify(|at| *at = (*at).max(op.at_ns))
                .or_insert(op.at_ns);
        }
    }
}

/// When each grant the workspace `doc`'s operations write was given, in nanoseconds since the Unix
/// epoch, by its id: what [`crate::state::PeerGovernance::member_grant_times`] answers from. Read
/// from the state the replay keeps, so a write and the lists after it pay for it once.
#[must_use]
pub fn grant_times(doc: &AutoCommit, workspace: &str) -> BTreeMap<GrantId, u64> {
    replayed(doc, workspace).grant_times.clone()
}

/// [`heads`] of `doc`'s operations: those of a state whose membership was
/// read ([`replay`]) as it was remembered with it, so a write on a workspace
/// whose log holds an operation for every admission does not decode the log
/// to name its parents.
#[must_use]
pub fn heads_of(doc: &AutoCommit, workspace: &str) -> Vec<OpId> {
    if doc.pending_ops() == 0
        && let Some(found) = recall(workspace, &doc.base_heads())
    {
        #[cfg(test)]
        assert_eq!(
            found.heads,
            heads(&ops(doc, workspace)).into_iter().collect(),
            "remembered membership heads are the state's"
        );
        return found.heads.iter().copied().collect();
    }
    heads(&ops(doc, workspace))
}

/// The membership a workspace starts from: its owner's, as the `owner` row
/// names them, with every role's preset grants; with no owner yet, the presets
/// alone.
pub(super) fn start(doc: &AutoCommit, workspace: &str) -> WorkspacePolicy {
    let owner = doc
        .get(ROOT, tilo_desktop_model::projection::WORKSPACE_OWNER_KEY)
        .ok()
        .flatten()
        .and_then(|(value, _)| value.into_string().ok());
    match owner {
        Some(owner) => WorkspacePolicy::new(workspace, owner),
        None => WorkspacePolicy::unowned(workspace, &Grantee::role(Role::Owner)),
    }
    .with_current_roles()
}

/// The membership `held`, `doc`'s operations, give, and what the operations themselves tell a
/// reader after the replay.
struct Reached {
    policy: WorkspacePolicy,
    /// Whether an admission admitted no one.
    unadmitted: bool,
    /// Whether a transfer moved the owner from the one the `owner` row names.
    owner_moved: bool,
    /// The operations the replay applied, with the people each is about.
    applied: BTreeMap<OpId, Vec<Subject>>,
    /// The grants operations took back, and those taken back before each.
    take_backs: TakeBacks,
}

fn replay_held(doc: &AutoCommit, workspace: &str, held: &HeldOps) -> Reached {
    let mut policy = start(doc, workspace);
    let mut log = Log::new(doc, workspace);
    let mut unadmitted = false;
    let mut owner_moved = false;
    let mut applied = BTreeMap::new();
    let mut take_backs = TakeBacks::default();
    let mut waiting: HashMap<OpId, usize> = HashMap::with_capacity(held.len());
    let mut children: HashMap<OpId, Vec<OpId>> = HashMap::new();
    let mut ready_by_tier: [BTreeSet<OpId>; 3] = Default::default();
    let mut ready_by_person: HashMap<String, Vec<OpId>> = HashMap::new();
    let mut admins: HashSet<String> = policy
        .grants
        .iter()
        .map(|g| g.id.as_str().to_owned())
        .collect();
    for (id, op) in held {
        let parents: BTreeSet<OpId> = op.parents.iter().copied().collect();
        if parents.is_empty() {
            enqueue_ready(
                *id,
                op,
                (&policy, &admins),
                (&mut ready_by_tier, &mut ready_by_person),
            );
            continue;
        }
        for parent in &parents {
            children.entry(*parent).or_default().push(*id);
        }
        waiting.insert(*id, parents.len());
    }
    while let Some(next) = ready_by_tier.iter_mut().find_map(BTreeSet::pop_first) {
        if let Some(op) = held.get(&next) {
            let owner = policy.owner.clone();
            let prev = (policy.grants.len(), policy.members.len());
            let inherited = take_backs.inherited(&op.parents);
            let superseded = take_backs.superseding(op, &inherited);
            let before = grant_ids(&policy);
            let (admitted, took) = op_effect(&mut policy, op, &mut log, &superseded);
            unadmitted |= !admitted;
            if took {
                applied.insert(next, subjects_of(op));
            }
            take_backs.note(next, op, inherited, &before, &grant_ids(&policy), took);
            log.record_entry(op);
            owner_moved |= policy.owner != owner;
            let is_proj = matches!(op.command, MembershipOpCommand::Project { .. });
            if is_proj
                || (matches!(
                    op.command,
                    MembershipOpCommand::Admit { .. } | MembershipOpCommand::Enter { .. }
                ) && (policy.grants.len(), policy.members.len()) != prev)
            {
                let next_admins: HashSet<String> = policy
                    .grants
                    .iter()
                    .map(|g| g.id.as_str().to_owned())
                    .collect();
                if next_admins != admins || is_proj {
                    admins = next_admins;
                    rebalance_tiers(&policy, &admins, &mut ready_by_tier, &ready_by_person);
                }
            }
        }
        for child in children.remove(&next).unwrap_or_default() {
            if let Some(count) = waiting.get_mut(&child) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    waiting.remove(&child);
                    if let Some(op) = held.get(&child) {
                        enqueue_ready(
                            child,
                            op,
                            (&policy, &admins),
                            (&mut ready_by_tier, &mut ready_by_person),
                        );
                    }
                }
            }
        }
    }
    order(&mut policy);
    Reached {
        policy,
        unadmitted,
        owner_moved,
        applied,
        take_backs,
    }
}

fn enqueue_ready(
    id: OpId,
    op: &SignedMembershipOp,
    (policy, admins): (&WorkspacePolicy, &HashSet<String>),
    (tiers, by_person): (&mut [BTreeSet<OpId>; 3], &mut HashMap<String, Vec<OpId>>),
) {
    let person = op.person();
    if let Some(b) = tiers.get_mut(usize::from(tier_with_admins(policy, admins, &person))) {
        b.insert(id);
    }
    by_person.entry(person).or_default().push(id);
}

fn tier_with_admins(policy: &WorkspacePolicy, grants: &HashSet<String>, person: &str) -> u8 {
    if policy.role_of(person) == Some(Role::Owner) {
        0
    } else if grants.contains(roles::administrator_grant_id(person).as_str()) {
        1
    } else {
        2
    }
}

fn rebalance_tiers(
    policy: &WorkspacePolicy,
    grants: &HashSet<String>,
    ready_by_tier: &mut [BTreeSet<OpId>; 3],
    ready_by_person: &HashMap<String, Vec<OpId>>,
) {
    let active: HashSet<OpId> = ready_by_tier.iter_mut().flat_map(std::mem::take).collect();
    if active.is_empty() {
        return;
    }
    for (person, ids) in ready_by_person {
        if let Some(b) =
            ready_by_tier.get_mut(usize::from(tier_with_admins(policy, grants, person)))
        {
            b.extend(ids.iter().copied().filter(|id| active.contains(id)));
        }
    }
}

/// The grants `op` gives that a take-back already removed, which `op` was not written on top of.
///
/// The grants each operation took back, and the grants taken back before it: an operation that
/// gives a grant again stands only where it was written on top of the take-back. One written
/// beside it, on a copy that had not heard of it, does not give it again: a grant taken back
/// once stays taken back, whichever copy either came from.
#[derive(Clone, Default)]
struct TakeBacks {
    /// The grants each operation took back, by the operation.
    by_op: BTreeMap<OpId, BTreeSet<GrantId>>,
    /// The grants taken back before an operation, by the operation.
    before: BTreeMap<OpId, BTreeSet<GrantId>>,
}

impl TakeBacks {
    /// The grants taken back before an operation written on top of `parents`.
    fn inherited(&self, parents: &[OpId]) -> BTreeSet<GrantId> {
        parents
            .iter()
            .filter_map(|parent| self.before.get(parent))
            .flatten()
            .cloned()
            .collect()
    }

    /// The grants `op` gives that a take-back already removed, which `op` was not written on top
    /// of: `inherited` names the grants taken back before it, and a take-back of one of its
    /// grants in neither that set nor `op` itself is one its copy had not heard of. The
    /// take-back wins over such a grant.
    fn superseding(
        &self,
        op: &SignedMembershipOp,
        inherited: &BTreeSet<GrantId>,
    ) -> BTreeSet<GrantId> {
        let MembershipOpCommand::Project { changes } = &op.command else {
            return BTreeSet::new();
        };
        let mut superseded = BTreeSet::new();
        for change in changes {
            let Change::Grant(grant) = change else {
                continue;
            };
            if inherited.contains(&grant.id) {
                continue;
            }
            if self.by_op.values().any(|taken| taken.contains(&grant.id)) {
                superseded.insert(grant.id.clone());
            }
        }
        superseded
    }

    /// Note what `op` took back: the grants its changes revoke by name, and the grants `before`
    /// held that `after` does not, `inherited` being what was taken back before it.
    fn note(
        &mut self,
        id: OpId,
        op: &SignedMembershipOp,
        inherited: BTreeSet<GrantId>,
        before: &BTreeSet<GrantId>,
        after: &BTreeSet<GrantId>,
        applied: bool,
    ) {
        let mut removed: BTreeSet<GrantId> = before.difference(after).cloned().collect();
        if applied {
            // A take-back names the grant it removes even where this copy holds none of it: one
            // a copy beside this gave is not given again by that.
            removed.extend(revoked_by(op));
        }
        let mut taken = inherited;
        if !removed.is_empty() {
            taken.extend(removed.iter().cloned());
            self.by_op.insert(id, removed);
        }
        if !taken.is_empty() {
            self.before.insert(id, taken);
        }
    }
}

/// The ids of the grants `policy` holds.
fn grant_ids(policy: &WorkspacePolicy) -> BTreeSet<GrantId> {
    policy.grants.iter().map(|grant| grant.id.clone()).collect()
}

/// The grants `op`, a `Project` operation, takes back by name.
fn revoked_by(op: &SignedMembershipOp) -> BTreeSet<GrantId> {
    let MembershipOpCommand::Project { changes } = &op.command else {
        return BTreeSet::new();
    };
    changes
        .iter()
        .filter_map(|change| match change {
            Change::Revoke(id) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

/// The grants of a membership in the one order every device reads them in: by
/// id. Which grant comes first is no part of what a workspace allows.
pub(super) fn order(policy: &mut WorkspacePolicy) {
    policy
        .grants
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
}

/// The invitation log of the document a replay reads, its parts read once
/// and only when an admission needs them.
struct Log<'a> {
    doc: &'a AutoCommit,
    workspace: &'a str,
    parts: Option<BTreeMap<String, Vec<Vec<u8>>>>,
    /// The change that wrote each entry-setting operation, by operation id:
    /// the entry it settled is read once from there, not once per admission.
    entry_changes: Option<BTreeMap<OpId, automerge::ChangeHash>>,
    /// The entry in force after each operation the replay has reached, by its
    /// id: a later operation reads what its parents' place held, so a guest's
    /// admission is judged by the entry of its own time and no other.
    entries: BTreeMap<OpId, Option<EntryAt>>,
    /// Each author's row and grant as the document holds them, read once however many
    /// operations the author wrote.
    authors: BTreeMap<[u8; 32], HeldAuthor>,
}

/// An author's row and grant as the replayed document holds them, and the changes that removed
/// the device, unanswered: what [`effect`] judges each of its operations by, at the operation's
/// own time.
type HeldAuthor = (
    Option<crate::state::DeviceRow>,
    Option<collab_types::workspace_grant::WorkspaceGrant>,
    Vec<automerge::ChangeHash>,
);

/// The entry a workspace's governance recorded, and the digest an admission
/// names it by.
type EntryAt = (tilo_action_policy::EntryPolicy, [u8; 32]);

impl<'a> Log<'a> {
    const fn new(doc: &'a AutoCommit, workspace: &'a str) -> Self {
        Self {
            doc,
            workspace,
            parts: None,
            entry_changes: None,
            entries: BTreeMap::new(),
            authors: BTreeMap::new(),
        }
    }

    /// The row and grant the document holds for `device`, read on its first operation.
    fn author(&mut self, device: &[u8; 32]) -> &HeldAuthor {
        let doc = self.doc;
        self.authors
            .entry(*device)
            .or_insert_with(|| held_author(doc, device))
    }

    /// The entry in force where `parents` stand, from the causal order the
    /// replay walks: the entry the latest of them left. Concurrent parents
    /// that settled different entries resolve the same way everywhere, by
    /// the last operation's id.
    fn entry_at_parents(&self, parents: &[OpId]) -> Option<EntryAt> {
        let mut latest: Option<(OpId, EntryAt)> = None;
        for parent in parents {
            let Some(Some(entry)) = self.entries.get(parent) else {
                continue;
            };
            if latest.as_ref().is_none_or(|(id, _)| parent > id) {
                latest = Some((*parent, entry.clone()));
            }
        }
        latest.map(|(_, entry)| entry)
    }

    /// Record the entry in force after `op`, once its effect is applied: what
    /// its parents left, or what it itself settled where it changed the
    /// workspace's entry.
    fn record_entry(&mut self, op: &SignedMembershipOp) {
        let Ok(id) = op.id() else {
            return;
        };
        let mut entry = self.entry_at_parents(&op.parents);
        if let MembershipOpCommand::Governance { rows } = &op.command
            && rows.contains(&GovernanceRow::Settings)
        {
            entry = self.entry_settled_by(id).or(entry);
        }
        self.entries.insert(id, entry);
    }

    /// The entry the operation `id` settled, read once from the change that
    /// wrote it: the only place a replay reads the document's entry, and only
    /// for an operation that changed it.
    fn entry_settled_by(&mut self, id: OpId) -> Option<EntryAt> {
        let hash = self.entry_changes().get(&id).copied()?;
        let mut doc = self.doc.clone();
        let forked = doc.fork_at(&[hash]).ok()?;
        let policy = tilo_desktop_model::projection::workspace_entry_of(&forked);
        let digest = crate::state::entry_digest(&policy).ok()?;
        Some((policy, digest))
    }

    /// The change that wrote each operation changing the workspace's entry,
    /// read once: every other membership operation is not even decoded.
    fn entry_changes(&mut self) -> &BTreeMap<OpId, automerge::ChangeHash> {
        self.entry_changes.get_or_insert_with(|| {
            let mut doc = self.doc.clone();
            let mut changes = BTreeMap::new();
            let mut op_keys: Vec<(String, automerge::ChangeHash)> = Vec::new();
            for change in doc.get_changes(&[]) {
                let hash = change.hash();
                let decoded = change.decode();
                for operation in decoded.operations {
                    if operation.obj != automerge::legacy::ObjectId::Root {
                        continue;
                    }
                    let automerge::legacy::Key::Map(key) = operation.key else {
                        continue;
                    };
                    if crate::members::op::keyed(&key).is_some() {
                        op_keys.push((key.to_string(), hash));
                    }
                }
            }
            for (key, hash) in op_keys {
                let Some(id) = crate::members::op::keyed(&key) else {
                    continue;
                };
                let Some(id) = tilo_failure::ignored!(
                    "a membership operation key that is no id names no operation, so no entry it wrote is read",
                    hex::decode(id).ok()
                )
                .and_then(|id| <[u8; 32]>::try_from(id).ok())
                .map(OpId)
                else {
                    continue;
                };
                let Some(operation) = doc.get(automerge::ROOT, key.as_str()).ok().flatten() else {
                    continue;
                };
                let automerge::Value::Scalar(value) = operation.0 else {
                    continue;
                };
                let automerge::ScalarValue::Bytes(bytes) = value.as_ref() else {
                    continue;
                };
                let Ok((_, op)) = SignedMembershipOp::verified_stored(bytes, self.workspace) else {
                    continue;
                };
                if let MembershipOpCommand::Governance { rows } = &op.command
                    && rows.contains(&GovernanceRow::Settings)
                {
                    changes.insert(id, hash);
                }
            }
            changes
        })
    }

    /// Admit `person` into `policy` under the entry `entry` their device
    /// named, as the workspace's governance held the entry where the
    /// operation sits: the named entry must be that one, it must open to
    /// people who ask, and the person takes its role. The owner and a banned
    /// person come in neither. Whether it admitted anyone.
    fn enter(
        &self,
        policy: &mut WorkspacePolicy,
        op: &SignedMembershipOp,
        entry: [u8; 32],
        person: [u8; 32],
    ) -> bool {
        let person_hex = hex::encode(person);
        if policy.is_owner(&person_hex) || policy.is_banned(&person_hex) {
            return false;
        }
        // An operation a replay of one new change reaches was written on every
        // head the state held ([`carry`]), so where its parents' places were
        // not walked here, the entry now is the entry at its place.
        let entry_now = || {
            let policy = tilo_desktop_model::projection::workspace_entry_of(self.doc);
            crate::state::entry_digest(&policy)
                .ok()
                .map(|digest| (policy, digest))
        };
        let Some((at, digest)) = self.entry_at_parents(&op.parents).or_else(entry_now) else {
            return false;
        };
        if digest != entry {
            return false;
        }
        let Some(role) = at.open_role() else {
            return false;
        };
        policy
            .joined
            .entry(person_hex.clone())
            .or_insert(op.at_ns / 1_000_000);
        // Someone who is a member already keeps the role they hold: the entry
        // is how someone enters, not the place they hold now.
        policy
            .members
            .entry(person_hex)
            .or_insert_with(|| role.into());
        true
    }
    /// Admit `person` into `policy` by the invitation `invite`, as recorded at
    /// `at_ns`: the log holds their receipt for it, the invitation it names
    /// admits them as `policy` stands ([`crate::workspace::membership::invitation_admits`]),
    /// and they are neither its owner nor banned. Someone already a member
    /// keeps the role they hold: a redemption is how someone entered, not the
    /// role they hold now. False when it admits no one.
    fn admit(
        &mut self,
        policy: &mut WorkspacePolicy,
        invite: [u8; 32],
        person: [u8; 32],
        at_ns: u64,
    ) -> bool {
        let Ok(values) = tilo_failure::ignored!(
            "a log this device cannot read admits no one",
            crate::workspace::invitation_receipts_of(self.doc, &hex::encode(invite))
        ) else {
            return false;
        };
        let parts = self.parts.get_or_insert_with(|| {
            tilo_failure::ignored!(
                "parts this device cannot read complete no receipt",
                crate::state::invitation_receipts::parts(self.doc).unwrap_or_default()
            )
        });
        let Some(signed) = values.iter().find_map(|value| {
            let logged = crate::state::StoredReceipt::decode(value).ok()?;
            (logged.receipt.user_public_key == person && logged.receipt.invite_id == invite)
                .then(|| {
                    logged.invitation(|digest| {
                        crate::state::invitation_receipts::part_in(parts, digest)
                    })
                })
                .flatten()
        }) else {
            return false;
        };
        let Ok(admitted) = crate::workspace::membership::invitation_admission(
            policy,
            self.workspace,
            &signed,
            person,
            at_ns,
        ) else {
            return false;
        };
        let person = hex::encode(person);
        if policy.is_owner(&person) || policy.is_banned(&person) {
            return false;
        }
        let crate::workspace::membership::Admitted {
            grant,
            administrator_by,
            owner_by,
        } = admitted;
        policy
            .joined
            .entry(person.clone())
            .or_insert(at_ns / 1_000_000);
        let newcomer = !policy.members.contains_key(&person);
        policy
            .members
            .entry(person.clone())
            .or_insert_with(|| grant.member_role().into());
        // An administrator's invitation makes its holder one as they enter,
        // given by whom it carries the making of: every device replays the
        // same admission to the same grants. Someone already a member keeps
        // what they hold, as with their role.
        if let Some(by) = administrator_by.filter(|_| newcomer) {
            let workspace = self.workspace;
            for grant in [
                roles::administrator_grant(workspace, &person, Grantee::person(by.clone())),
                roles::administrator_moderation_grant(workspace, &person, Grantee::person(by)),
            ] {
                if policy.grants.iter().all(|held| held.id != grant.id) {
                    policy.grants.push(grant);
                }
            }
        }
        // An owner's invitation hands the workspace to its redeemer as they join: its issuer
        // signed the authority, and every device replays the same hand-over.
        if owner_by.is_some() {
            let cx = Context::at(at_ns / 1_000_000);
            policy.hand_over(&person, &cx);
        }
        true
    }
}

/// Fold one operation into the membership: the changes it carries, in order,
/// each decided against the membership as the operations before it left it. An
/// operation with a change its author's grants do not allow changes nothing:
/// one refused step takes the whole operation with it, so a writer cannot slip
/// a change past the membership by putting an allowed one in front of it.
/// Whether it admitted whoever an admission names (false only for an admission that admitted no
/// one), and whether it took effect at all.
fn op_effect(
    policy: &mut WorkspacePolicy,
    op: &SignedMembershipOp,
    log: &mut Log,
    superseded: &BTreeSet<GrantId>,
) -> (bool, bool) {
    match &op.command {
        MembershipOpCommand::Governance { .. }
        | MembershipOpCommand::Compact { .. }
        | MembershipOpCommand::Readmit { .. } => (true, true),
        MembershipOpCommand::Admit { invite, person } => {
            if !log.admit(policy, *invite, *person, op.at_ns) {
                return (false, false);
            }
            order(policy);
            (true, true)
        }
        MembershipOpCommand::Enter { entry, person } => {
            if !log.enter(policy, op, *entry, *person) {
                return (false, false);
            }
            order(policy);
            (true, true)
        }
        MembershipOpCommand::Project { .. } => {
            let Ok(next) = tilo_failure::ignored!(
                "a change this author's grants do not allow takes the whole operation with it",
                effect(
                    (log.doc, log.author(&op.author.device_public_key)),
                    policy,
                    op,
                    superseded
                )
            ) else {
                return (true, false);
            };
            *policy = next;
            order(policy);
            (true, true)
        }
    }
}

/// [`replay`] of the workspace `doc` declares itself (its `workspace` row).
#[must_use]
pub fn replay_declared(doc: &AutoCommit) -> WorkspacePolicy {
    let workspace = doc
        .get(ROOT, "workspace")
        .ok()
        .flatten()
        .and_then(|(value, _)| value.into_string().ok())
        .unwrap_or_default();
    replay(doc, &workspace)
}

/// The people the workspace `doc` names in its governance as its owner and members, by
/// person id: who still holds what they made on its desktop
/// ([`tilo_desktop_model::ownership::released`]). `None` when it lists nobody
/// (not heard yet), so nothing is taken as released before the list arrives.
#[must_use]
pub fn people(doc: &AutoCommit) -> Option<BTreeSet<String>> {
    let policy = replay_declared(doc);
    let people: BTreeSet<String> = policy.members.into_keys().chain(policy.owner).collect();
    (!people.is_empty()).then_some(people)
}

/// The membership a [`MembershipOpCommand::Project`] operation `op` leaves
/// `policy` at ([`op_effect`]), or the first of its changes its author's grants
/// do not allow, with why.
fn effect(
    (doc, (held_row, grant, removal)): (&AutoCommit, &HeldAuthor),
    policy: &WorkspacePolicy,
    op: &SignedMembershipOp,
    superseded: &BTreeSet<GrantId>,
) -> Result<WorkspacePolicy, Box<(Change, String)>> {
    let MembershipOpCommand::Project { changes } = &op.command else {
        return Ok(policy.clone());
    };
    let cx = Context::at(op.at_ns / 1_000_000);
    let mut next = policy.clone();
    let device = hex::encode(op.author.device_public_key);
    // A device the workspace removed wrote as a member only what its removal had seen.
    if let (false, Some(first)) = (removal.is_empty(), changes.first()) {
        let seen = op.id().ok().is_some_and(|id| {
            removal.iter().any(|removal| {
                doc.get_at(ROOT, super::op::op_key(id).as_str(), &[*removal])
                    .ok()
                    .flatten()
                    .is_some()
            })
        });
        if !seen {
            return Err(Box::new((
                first.clone(),
                "its device's removal had not seen it".to_owned(),
            )));
        }
    }
    // The writer's row as this document holds it; a document that lists no row for it still
    // carries the certificate its operation signed with, and no delegation beyond it. Its
    // standing is the same for every change of the operation: read once, against the one grant
    // the document holds for its key.
    let row = held_row
        .clone()
        .unwrap_or_else(|| crate::state::DeviceRow::bare(op.author.clone()));
    let standing = match changes.first() {
        None => None,
        Some(first) => Some(
            signer_access(
                &row,
                &next.workspace,
                (op.at_ns, Some(op.at_ns)),
                grant.as_ref(),
            )
            .map_err(|why| Box::new((first.clone(), why.to_string())))?,
        ),
    };
    let person = standing
        .as_ref()
        .map_or_else(|| op.person(), |standing| hex::encode(standing.person));
    let agent = standing
        .as_ref()
        .and_then(|standing| standing.agent.clone());
    for change in changes {
        // A grant a copy had not heard taken back is not given again: the take-back wins over
        // it ([`replay_held`]).
        if let Change::Grant(grant) = change
            && superseded.contains(&grant.id)
        {
            continue;
        }
        // The change is decided against the membership as the changes before
        // it left it, and applied to the operation's own copy. One the
        // workspace's grants do not allow may still be the member's by their
        // own rule: a saved set they assign. A member shares a window from the device it runs
        // on; the owner's and an administrator's devices host shares for those who ask them.
        if let Change::SetScopedRole { scope, .. } = change
            && !next.is_owner(&person)
            && !next.is_administrator(&person)
        {
            crate::workspace::share::window_is_the_writers(&device, scope)
                .map_err(|why| Box::new((change.clone(), why)))?;
        }
        // A key acting as an agent writes no answer: what an agent may do is its person's say.
        let caps = &op.author.capabilities;
        let is_agent_key =
            matches!(&caps.agent, Some(s) if s.agent_grant().is_some() || !caps.server_key);
        if (agent.is_some() || is_agent_key)
            && matches!(change, Change::Grant(grant) if is_answer(grant))
        {
            return Err(Box::new((
                change.clone(),
                "an agent answers for no one".into(),
            )));
        }
        let mut after = next.clone();
        // The change is its writer's: the device that signed the operation, with the delegation
        // its own row names. An agent writes as the agent, never with its person's authority.
        let access = crate::state::access_of(
            std::sync::Arc::new(next.clone()),
            (
                person.clone(),
                row.device_cert.capabilities.foreign && !next.is_owner(&person),
                agent.clone(),
                row.device_cert.capabilities.workspace_name(),
            ),
        );
        let authority = access.authority();
        next = match after.apply(&person, &authority, change.clone(), &cx, false) {
            Ok(()) => after,
            Err(refusal) => crate::workspace::share::members_own(
                &next,
                || tilo_desktop_model::projection::workspace_presets_of(doc),
                (&person, &authority, &cx),
                change,
            )
            .map_err(|own| {
                // A member's own rule covers grants alone: why it did not cover one is part of
                // the answer, and says nothing about any other change.
                let why = match change {
                    Change::Grant(_) => format!("{refusal}; {own}"),
                    _ => refusal.to_string(),
                };
                Box::new((change.clone(), why))
            })?,
        };
    }
    Ok(next)
}

/// The row and grant `doc` holds for `device`, and the change that marked it removed.
fn held_author(doc: &AutoCommit, device: &[u8; 32]) -> HeldAuthor {
    (
        crate::workspace::signer_row(doc, device),
        crate::state::workspace_grants::grant_at(doc, device, None),
        crate::workspace::removal_of(doc, device),
    )
}

/// Why `op`, written on top of the membership `policy`, changes nothing: the
/// first of its changes its author's grants do not allow, and the answer it
/// got. `None` when it applies.
#[must_use]
pub fn refused(
    doc: &AutoCommit,
    policy: &WorkspacePolicy,
    op: &SignedMembershipOp,
) -> Option<String> {
    // Whether its author may make the change, which is no part of what a take-back beside it
    // does: a grant such an operation would not give again is still the author's to write.
    let held = held_author(doc, &op.author.device_public_key);
    effect((doc, &held), policy, op, &BTreeSet::new())
        .err()
        .map(|refused| refused.1)
}

/// Whether `candidate` keeps every operation `before` holds and adds only
/// operations that prove their writer in `workspace`, and how many it adds.
///
/// Admission refuses a batch that changes or removes a held operation: an
/// operation is immutable, and a device that cannot drop one cannot drop the
/// change it made.
pub fn growth(
    before: Option<&AutoCommit>,
    candidate: &AutoCommit,
    workspace: &str,
) -> Result<usize, String> {
    let held = raw(candidate);
    let before = before.map(raw).unwrap_or_default();
    for (key, bytes) in &before {
        match held.get(key) {
            Some(held) if held == bytes => {}
            Some(_) => return Err("the workspace's membership operations were changed".into()),
            None => {
                return Err("the workspace's membership operations were removed".into());
            }
        }
    }
    let mut added: usize = 0;
    for (key, bytes) in held {
        if before.contains_key(&key) {
            continue;
        }
        // An operation that does not prove its writer is refused, and one stored
        // under a key that is not its own id with it.
        let (id, _) = SignedMembershipOp::verified_stored(&bytes, workspace)?;
        if id.to_key() != key {
            return Err("a membership operation is stored under another operation's id".into());
        }
        added = added.saturating_add(1);
    }
    Ok(added)
}

/// The workspace document's membership operations as stored, by operation key:
/// each under its own root key ([`super::op::op_key`]).
pub(crate) fn raw(doc: &AutoCommit) -> BTreeMap<String, Vec<u8>> {
    let mut held = BTreeMap::new();
    for key in doc.keys(ROOT) {
        let Some(op_key) = super::op::keyed(&key) else {
            continue;
        };
        if let Some((Value::Scalar(value), _)) = doc.get(ROOT, key.as_str()).ok().flatten()
            && let ScalarValue::Bytes(bytes) = value.as_ref()
        {
            held.insert(op_key.to_owned(), bytes.clone());
        }
    }
    held
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::members::op::tests_support::device;

    #[test]
    fn a_recalled_membership_is_one_shared_allocation() {
        let owner = device(1);
        let mut doc = AutoCommit::new();
        doc.put(ROOT, "workspace", "the-shared-replay-test")
            .unwrap();
        doc.put(ROOT, "owner", hex::encode(owner.1.user_public_key))
            .unwrap();
        doc.commit();
        let first = replayed(&doc, "the-shared-replay-test");
        let second = replayed(&doc, "the-shared-replay-test");
        assert!(
            std::sync::Arc::ptr_eq(&first, &second),
            "a recalled membership is handed out as the one kept state, not a copy"
        );
    }
}
