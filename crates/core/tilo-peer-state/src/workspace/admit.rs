//! The one admission rule for a workspace document a peer sends (`SyncResp`).
//!
//! The native peer ([`crate::StatePeer`]) and the shell's workspace tree both
//! receive the same workspace document — owner, capabilities, identities,
//! coverage, durability, receipts and window contents — so both admit it
//! here. What differs between them is only data: how the receiver identifies
//! the sender ([`Writer`]) and whose workspace it is. Each caller keeps its own
//! storage and projection.
//!
//! The whole batch is refused or the whole candidate is returned: a partial
//! merge would advance local heads past refused operations.
use automerge::AutoCommit;
use std::collections::{BTreeMap, BTreeSet};
use tilo_action_policy::{Answer, Context, TreePath};
use tilo_action_types::ActionKind;

/// How the receiver knows the sender's access in the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SenderAccess {
    /// The receiver resolved the sender to this person root, from a device
    /// held to the foreign-device bound or not. The batch needs undoable
    /// changes on the workspace allowed under the policy the receiver already
    /// holds.
    Member { person: [u8; 32], foreign: bool },
    /// The receiver's transport decided this sender may change the workspace before
    /// it delivered the batch, and the receiver has no roster entry of its own to
    /// decide it again (the shell's network check, `peer_workspace_allows`). Every
    /// other check still applies.
    TransportAuthorized,
    /// The sender holds no role in the workspace: a device enrolling
    /// itself, or a holder that is no member and so carries what members
    /// signed without writing anything of its own. What it may write is its
    /// own admission and nothing else ([`enrolling_writes`]).
    Enrolling,
}

/// The sender of a batch, as the receiver's transport authenticated it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Writer<'a> {
    /// The authenticated sender key, spelt the way the topology registry
    /// names it.
    pub key: &'a str,
    pub access: SenderAccess,
}

/// Everything [`admit_workspace_changes`] decides a batch against.
#[derive(Clone, Copy, Debug)]
pub struct WorkspaceAdmission<'a> {
    /// The workspace document the receiver holds now; the candidate is built on it.
    pub before: Option<&'a AutoCommit>,
    /// The policy `before` holds, as the receiver keeps it read: whom a batch is judged against
    /// as it gives a place or a grant ([`kept_to_its_person`]).
    pub held: Option<&'a tilo_action_policy::WorkspacePolicy>,
    /// The workspace id as governance and capability scopes spell it.
    pub workspace: &'a str,
    pub source: Writer<'a>,
    /// The workspace's owner, as the governance held names them.
    pub owner: &'a [u8; 32],
    /// The workspace's administrators, by root, as the governance held
    /// names them ([`Writer::keeps_history`]).
    pub administrators: &'a [[u8; 32]],
    /// The devices whose signed operations on the workspace's founding anchor
    /// a first governance this replica takes in with nothing held before it:
    /// the device it was joined through and its own ([`first_member_list`]).
    pub anchors: &'a [[u8; 32]],
    /// The instant the batch is judged at, in nanoseconds since the Unix
    /// epoch: grant expiry, and the certificate a saved shortcut's proof
    /// carries. Not whole seconds: a certificate issued earlier in this
    /// second is already valid.
    pub now_ns: u64,
    /// The changes of the batch this device signed itself a moment ago, as it takes in its own
    /// write: their signatures are not checked again, and every other check holds them as it
    /// holds any change. Empty for a batch another device sent.
    pub signed_here: &'a [automerge::ChangeHash],
}

/// A batch every check admitted.
#[derive(Debug)]
pub struct AdmittedWorkspace {
    pub candidate: AutoCommit,
    /// The candidate is a newer base ([`super::base`]) replacing the
    /// document held, not that document with the batch applied.
    pub rebased: bool,
    /// The checkpoint coverage and durable receipt routes the batch wrote, when that is all of
    /// the governance it wrote: what follows it reads those routes alone. `None` when it wrote
    /// anything else, or did not say where it wrote.
    pub checkpoints_only: Option<BTreeSet<String>>,
}

/// The coverage and durable receipt routes `touched` names, or `None` when it names either map
/// whole.
fn checkpoint_routes(touched: &BTreeMap<String, super::rows::Wrote>) -> Option<BTreeSet<String>> {
    let mut routes = BTreeSet::new();
    for key in [crate::coverage::FIELD_V2, crate::durability::FIELD_V2] {
        match touched.get(key) {
            None => {}
            Some(super::rows::Wrote::Entries(entries)) => routes.extend(entries.iter().cloned()),
            Some(super::rows::Wrote::Whole) => return None,
        }
    }
    Some(routes)
}

/// [`checkpoint_routes`] when `touched` names nothing but them.
fn only_checkpoints(touched: &BTreeMap<String, super::rows::Wrote>) -> Option<BTreeSet<String>> {
    touched
        .keys()
        .all(|key| key == crate::coverage::FIELD_V2 || key == crate::durability::FIELD_V2)
        .then(|| checkpoint_routes(touched))
        .flatten()
}

/// Why a batch was refused. Display strings are the peer-state messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceRefusal {
    /// Nothing is held to check the sender's membership against.
    RulesMissing,
    /// The sender may not change the workspace.
    WriteForbidden,
    /// The batch does not decode, or isolated admission refused it.
    Malformed(String),
    /// The document names a different workspace than the one it answers.
    DeclaredWorkspaceMismatch,
    /// The batch changes governance the writer's role does not permit, or
    /// governance no operation of its own names.
    GovernanceWriter,
    /// The batch starts the workspace over from another founding: a document
    /// founded afresh under the workspace's id, by a device that never held
    /// what the workspace holds ([`super::base::Lineage::Refounded`]).
    Refounded,
    /// A member's membership change is not theirs to make.
    Membership(String),
    /// The batch rewrites an effect receipt.
    ReceiptImmutable,
    /// The batch redeems an invitation the workspace already redeemed, or
    /// takes a redemption back.
    RedemptionImmutable,
    /// The batch records an effect receipt, or anchors archived ones,
    /// outside its writer's own slice ([`super::effect_slices_in`]).
    ReceiptWriter,
    /// The batch keeps, rewrites or clears a write refusal outside its
    /// writer's own device's slice, or one no such device signed
    /// ([`super::refusal_slices_in`]).
    RefusalWriter,
    /// The batch keeps, rewrites or clears a checkpoint check outside its
    /// writer's own device's slice, or one no such device signed
    /// ([`super::checkpoint_check_slices_in`]).
    CheckpointCheckWriter,
    Coverage(String),
    /// A change erases or lowers the cut of a device's removal
    /// ([`crate::removals::monotonic`]), or of a change that took standing
    /// away ([`crate::standing::monotonic`]).
    Removals(String),
    /// The batch rewinds a durable receipt.
    Durability(String),
    /// The batch adds or changes the shortcut `0` naming who saved it
    /// without that person's device's proof ([`super::saved_shortcut`]).
    ShortcutAuthorship(String),
    /// A change writes governance no operation in it signed
    /// ([`super::membership::MembershipRefusal::Unsigned`]): history an older build wrote apart
    /// from its operation, or a write relayed beside another device's.
    Unsigned,
    /// A change's actor is not one the device that signed it writes as: a change put under
    /// another device's actor.
    ForeignActor,
    /// A change of a device the workspace removed that its removal had not seen: what the device
    /// wrote after, or beside, being taken out.
    RemovedSigner,
    /// A change's signature does not hold: none, undecodable, or not its device's over the change.
    ChangeSignature(String),
    /// The batch starts the workspace's history where no device takes it
    /// from: a base no device of its owner or an administrator signed, or,
    /// for a device holding nothing of it yet, anything but its founding or
    /// such a base ([`super::compaction`]).
    Compaction(super::compaction::CompactionRefusal),
    /// The batch gives someone else a place or a grant in a person's own workspace.
    PersonWorkspace,
}

impl std::fmt::Display for WorkspaceRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RulesMissing => f.write_str("the workspace's rules are not here yet"),
            Self::WriteForbidden => f.write_str("workspace write forbidden"),
            Self::Malformed(error)
            | Self::Coverage(error)
            | Self::Removals(error)
            | Self::Durability(error)
            | Self::ChangeSignature(error)
            | Self::Membership(error) => f.write_str(error),
            Self::DeclaredWorkspaceMismatch => f.write_str("declared workspace mismatch"),
            Self::GovernanceWriter => f.write_str("governance is not this writer's to change"),
            Self::Unsigned => {
                f.write_str("a change writes governance no operation of its writer signed")
            }
            Self::ForeignActor => {
                f.write_str("a change is written under a device actor that did not sign it")
            }
            Self::RemovedSigner => f.write_str(
                "a change of a device removed from the workspace that its removal had not seen",
            ),
            Self::Refounded => f.write_str(
                "the workspace was founded once already: a document founded again under its id \
                 replaces nothing it holds",
            ),
            Self::ReceiptImmutable => f.write_str("effect receipt is immutable"),
            Self::RedemptionImmutable => {
                f.write_str("an invitation has conflicting redemption receipts")
            }
            Self::ReceiptWriter => f.write_str("effect receipt is not its writer's own"),
            Self::RefusalWriter => f.write_str("write refusal is not its recorder's own"),
            Self::CheckpointCheckWriter => f.write_str("checkpoint check is not its device's own"),
            Self::Compaction(refusal) => refusal.fmt(f),
            Self::PersonWorkspace => {
                f.write_str("a person's own workspace gives no one else a place or a grant")
            }
            Self::ShortcutAuthorship(shortcut) => write!(
                f,
                "the shortcut `{shortcut}` names who saved it without their device's proof"
            ),
        }
    }
}

impl WorkspaceRefusal {
    /// The class of the refusal, as the batch's writer is told it.
    #[must_use]
    pub const fn reason(&self) -> neighbour_wire::RefusalReason {
        use neighbour_wire::RefusalReason;
        match self {
            Self::RulesMissing => RefusalReason::MissingDependency,
            Self::WriteForbidden
            | Self::GovernanceWriter
            | Self::Membership(_)
            | Self::ReceiptWriter
            | Self::RefusalWriter
            | Self::CheckpointCheckWriter
            | Self::Compaction(_)
            | Self::ShortcutAuthorship(_)
            | Self::PersonWorkspace
            | Self::ForeignActor
            | Self::RemovedSigner => RefusalReason::Forbidden,
            Self::Malformed(_) | Self::DeclaredWorkspaceMismatch | Self::Coverage(_) => {
                RefusalReason::Malformed
            }
            Self::Unsigned | Self::ChangeSignature(_) => RefusalReason::Unsigned,
            Self::Refounded
            | Self::ReceiptImmutable
            | Self::RedemptionImmutable
            | Self::Removals(_)
            | Self::Durability(_) => RefusalReason::Conflict,
        }
    }
}

impl std::error::Error for WorkspaceRefusal {}

/// Why [`admit_workspace_changes`] answered nothing. Only [`Self::Refused`] is
/// a verdict on the batch; [`Self::Device`] is this device failing to decide it
/// (an isolated worker crashed, overran its deadline or never started), which
/// says nothing about what the sender wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdmissionFailure {
    Refused(WorkspaceRefusal),
    Device(String),
}
impl AdmissionFailure {
    /// Whether this device failed to decide the batch, rather than refusing it.
    #[must_use]
    pub fn is_device_failure(&self) -> bool {
        matches!(self, Self::Device(_))
    }
}
impl std::fmt::Display for AdmissionFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(refusal) => refusal.fmt(f),
            Self::Device(reason) => f.write_str(reason),
        }
    }
}
impl std::error::Error for AdmissionFailure {}
impl From<WorkspaceRefusal> for AdmissionFailure {
    fn from(refusal: WorkspaceRefusal) -> Self {
        Self::Refused(refusal)
    }
}

/// Admit `changes` to `input.before`: build the candidate and run every check a
/// workspace document must pass, in one place for every receiver.
///
/// 1. With nothing held, the batch is a first governance ([`first_member_list`]).
/// 2. A sender holding no role writes only its own admission
///    ([`enrolling_writes`]), and so does one who only reads, beyond their
///    own receipts and shares.
/// 3. Otherwise the sender may make undoable changes on the workspace, or
///    only what one who reads it writes ([`may_write`]); every governance
///    change is an operation its author's role permits, the owner's included.
/// 4. The batch decodes under the shared incoming limits ([`super::candidate`]).
/// 5. Then [`checked`].
///
/// # Errors
///
/// The first [`WorkspaceRefusal`] that applies, or [`AdmissionFailure::Device`]
/// when this device could not decide the batch; nothing is admitted then.
pub fn admit_workspace_changes(
    input: WorkspaceAdmission<'_>,
    changes: &[Vec<u8>],
) -> Result<AdmittedWorkspace, AdmissionFailure> {
    if input.before.is_none() {
        return first_member_list(&input, changes);
    }
    if matches!(input.source.access, SenderAccess::Enrolling) {
        return enrolling_writes(&input, changes);
    }
    let writes = may_write(input.before, input.workspace, &input.source, input.now_ns)?;
    match super::base::lineage(input.before, changes) {
        super::base::Lineage::Same { changes, replaced } => {
            // Changes waiting in the document that the batch shows to be of
            // another history go before the batch is applied.
            let pruned = super::base::pruned(input.before, replaced);
            let mut candidate = super::candidate(pruned.as_ref().or(input.before), &changes)?;
            super::base::foreign_base_write(&candidate, &changes)?;
            // One who only reads the workspace records only their own receipts
            // and gives only their own shares, and writes their own way in as
            // a device holding no role does: a reader's device redeeming its
            // invitation, or listing itself.
            if !writes
                && carries_own(&input, &changes)
                && !super::only_reader_writes_differ(input.before, &candidate)
                && !narrows_own_address(&input, &changes, &candidate)
            {
                return enrolling_writes(&input, &changes);
            }
            // What a batch changes in the workspace's governance is what its
            // operations say it changes, each of them its author's to make: a
            // membership change replays under its writer's grants
            // ([`super::membership`]), and a governance change is the row its
            // operation names, judged by its author's role. The owner's
            // devices write theirs the same way.
            let grown = crate::members::growth(input.before, &candidate, input.workspace)
                .map_err(WorkspaceRefusal::Membership)?;
            // Each change is its signer's before any operation of it is judged: what the candidate
            // newly applied, not the batch's bytes (a change of another history waits, and a
            // queued change the batch finally applies is judged too).
            let applied = applied_changes(&mut candidate, input.before);
            // The operations are judged on the changes applied, in the order they were.
            let operations_on = (grown > 0).then(|| bytes_of(&applied));
            let judged = input.before.unwrap_or(&candidate);
            let signers = super::signed_actors(
                judged,
                &candidate,
                applied,
                input.workspace,
                (input.before, input.signed_here),
            )?;
            // Where the changes it applied write, as their signers' checks read them. Governance
            // is read there too, never every row: a record's checkpoint costs what it wrote
            // however many records the workspace covers.
            let touched = super::touched_by(&signers);
            let changed_rows = input
                .before
                .map(|before| super::rows::changed_rows_where(before, &candidate, &touched, true));
            // What a device whose person holds `SETTINGS` may publish without an operation naming
            // the rows: checkpoints, and only its own. Asked only of a batch that writes one.
            let held = super::Held::new(judged, input.workspace);
            imported_history_allowed(&held, &signers, input.now_ns)?;
            if let Some(before) = input.before {
                super::marks_kept(before, &candidate, &touched, input.workspace)?;
                super::marks_judged(&held, (before, &candidate), &touched, input.now_ns, false)?;
            }
            let keeps = if grown > 0
                && super::rows::CHECKPOINT_KEYS
                    .iter()
                    .any(|key| touched.contains_key(*key))
            {
                held.checkpoint_publishers(input.now_ns, &signers)
            } else {
                BTreeSet::new()
            };
            // Governance a batch changes is judged here, where the rows it wrote are read: an
            // operation's change, or a keeper's checkpoints. Anything else it changes is refused.
            if let Some(applied) = operations_on {
                super::membership::admit_operations(
                    input.before,
                    &candidate,
                    &applied,
                    input.workspace,
                    (input.now_ns, &keeps),
                )
                .map_err(membership)?;
                kept_to_its_person(&input, &candidate)?;
            } else if let Some(changed) = changed_rows.filter(|changed| !changed.is_empty()) {
                // A change to the workspace's governance is an operation's: a
                // batch that changes it without one changes nothing, but for
                // the checkpoints a keeper publishes as it publishes them.
                if changed != [super::GovernanceRow::Checkpoints] {
                    return Err(WorkspaceRefusal::GovernanceWriter.into());
                }
            }
            // Every gate reads each change's signer as the policy already held names it.
            super::signers_permitted(&input, &held, &candidate, &signers)?;
            let routes = checkpoint_routes(&touched);
            checked(&input, &candidate, routes.as_ref())?;
            Ok(AdmittedWorkspace {
                checkpoints_only: only_checkpoints(&touched),
                candidate,
                rebased: false,
            })
        }
        super::base::Lineage::Newer { base, changes } => {
            let mut candidate = super::candidate_on(*base, &changes)?;
            // A newer base is its maker's signed compaction, whoever carried
            // it: a device of the owner's or of an administrator's, as the
            // base's own member list names them. A base holds the workspace as
            // it stands, so it carries every governance change made since the
            // receiver's copy: an admission, a hand-over. It is taken whole
            // when it keeps every membership operation the receiver holds and
            // each one it adds proves its author, as a first governance is.
            // An administrator's base changes what the operations it adds say
            // it changes, each its author's to make, as in a batch.
            super::base::foreign_base_write(&candidate, &changes)?;
            let authored = applied_changes(&mut candidate, input.before);
            let judged = input.before.unwrap_or(&candidate);
            let signers = super::signed_actors(
                judged,
                &candidate,
                authored,
                input.workspace,
                (input.before, input.signed_here),
            )?;
            let held = super::Held::new(judged, input.workspace);
            // A base's own change is not read as a batch's are: an operation it holds that this
            // build cannot read is named in the log where the base is refused.
            base_admitted(&input, &held, &candidate, &signers).map_err(|error| {
                let held = crate::members::replay::raw(&candidate);
                crate::members::op::logged(error, held.values().map(Vec::as_slice))
            })?;
            Ok(AdmittedWorkspace {
                candidate,
                rebased: true,
                checkpoints_only: None,
            })
        }
        super::base::Lineage::Refounded => Err(WorkspaceRefusal::Refounded.into()),
    }
}

/// An import step says which of a person's writes that name no one are theirs, and every receiver
/// admits those as the person's: it decides what the workspace's history is, so the workspace's
/// administrators alone write one, whatever else the batch carries.
fn imported_history_allowed(
    held: &super::Held<'_>,
    signers: &BTreeMap<[u8; 32], Vec<super::SignedChange>>,
    now_ns: u64,
) -> Result<(), WorkspaceRefusal> {
    let imported_writers = super::signers_writing_prefix(signers, crate::IMPORTED_HISTORY_PREFIX);
    if imported_writers.is_empty() {
        return Ok(());
    }
    let settings = held.checkpoint_publishers(now_ns, signers);
    if imported_writers
        .iter()
        .any(|signer| !settings.contains(signer))
    {
        return Err(WorkspaceRefusal::GovernanceWriter);
    }
    Ok(())
}

/// Whether `candidate`, a newer base `signers` signed, is taken in over `held`: its maker is one
/// who keeps the workspace's history, it keeps every operation and mark the receiver holds, and
/// each operation it adds is its author's to make.
fn base_admitted(
    input: &WorkspaceAdmission<'_>,
    held: &super::Held<'_>,
    candidate: &AutoCommit,
    signers: &BTreeMap<[u8; 32], Vec<super::SignedChange>>,
) -> Result<(), AdmissionFailure> {
    super::signers_permitted(input, held, candidate, signers)?;
    base_keeps_marks(held, input.before, candidate, input.now_ns)?;
    let maker = super::compaction::compacted_by(candidate, input.workspace, input.owner)
        .map_err(WorkspaceRefusal::Compaction)?;
    crate::members::growth(input.before, candidate, input.workspace)
        .map_err(WorkspaceRefusal::Membership)?;
    let keeps = held.checkpoint_publishers(input.now_ns, signers);
    if maker != *input.owner
        && let Some(before) = input.before
    {
        super::membership::admit_base_operations(
            before,
            candidate,
            input.workspace,
            (input.now_ns, &keeps),
        )
        .map_err(membership)?;
    }
    // Whoever made it, a base gives no one else what a batch could not.
    kept_to_its_person(input, candidate)?;
    // The receiver projects what it owns onto the base it adopts, so a
    // base leaving out or changing its entries holds only until then.
    checked(input, candidate, None)?;
    Ok(())
}

/// Whether a base keeps every mark `before` holds against a device, as it keeps every operation
/// ([`super::marks_kept`], read over every row).
fn base_keeps_marks(
    held: &super::Held<'_>,
    before: Option<&AutoCommit>,
    candidate: &AutoCommit,
    now_ns: u64,
) -> Result<(), WorkspaceRefusal> {
    let Some(before) = before else {
        return Ok(());
    };
    let whole: BTreeMap<String, super::rows::Wrote> =
        [crate::marks::FIELD_V1, "peer_identities_v1"]
            .map(|key| (key.to_owned(), super::rows::Wrote::Whole))
            .into_iter()
            .collect();
    super::marks_kept(before, candidate, &whole, held.workspace)?;
    super::marks_judged(held, (before, candidate), &whole, now_ns, true)
}

/// The workspace's governance as this replica first takes it in, with nothing
/// held to judge it against: whoever sends it, every membership operation it
/// holds proves its author, it names this workspace and an owner, and one of
/// `input.anchors` signed its founding or an operation written on top of it:
/// the device this replica joined through, or its own device, which signs its
/// admission only on the governance that device answered its join with. A
/// document founded anywhere else holds none, so it changes nothing here.
fn first_member_list(
    input: &WorkspaceAdmission<'_>,
    changes: &[Vec<u8>],
) -> Result<AdmittedWorkspace, AdmissionFailure> {
    let (mut candidate, rebased, changes) = match super::base::lineage(None, changes) {
        super::base::Lineage::Same { changes, .. } => {
            (super::candidate(None, &changes)?, false, changes)
        }
        super::base::Lineage::Newer { base, changes } => {
            (super::candidate_on(*base, &changes)?, true, changes)
        }
        super::base::Lineage::Refounded => return Err(WorkspaceRefusal::Refounded.into()),
    };
    let declared = uuid::Uuid::parse_str(input.workspace)
        .map_err(|_| WorkspaceRefusal::DeclaredWorkspaceMismatch)?;
    if super::declared_workspace_mismatches(&candidate, declared) {
        return Err(WorkspaceRefusal::DeclaredWorkspaceMismatch.into());
    }
    // It starts at the workspace's founding or at a base its owner or an administrator signed,
    // and nowhere else: whoever carried it cannot hand this replica a history of its own making.
    super::compaction::verified_start(&candidate, input.workspace)
        .map_err(WorkspaceRefusal::Compaction)?;
    super::base::foreign_base_write(&candidate, &changes)?;
    crate::members::growth(None, &candidate, input.workspace)
        .map_err(WorkspaceRefusal::Membership)?;
    // The changes this first copy newly applied, never the batch's unfiltered bytes.
    let applied = applied_changes(&mut candidate, None);
    let signers = super::signed_actors(
        &candidate,
        &candidate,
        applied,
        input.workspace,
        (None, input.signed_here),
    )?;
    // With no rules held yet, no role is judged here: each signer stood when it wrote, as its
    // change's own past says, and each change writes its own device's rows, never another's. The
    // founding change trusts its own signer's signature, under the row it founds the workspace
    // with, as a copy holding the whole history would read that row.
    super::signers_permitted(
        input,
        &super::Held::new(&candidate, input.workspace),
        &candidate,
        &signers,
    )?;
    let policy = super::policy_of(&candidate, input.workspace);
    if policy.owner().is_none() {
        return Err(WorkspaceRefusal::RulesMissing.into());
    }
    // A person's own workspace arrives holding no one else, whoever carried it.
    kept_to_its_person(input, &candidate)?;
    // An anchor's device row or signed address anyone can copy into a history of their own. An
    // operation it signed on top of this history's founding, or that founding itself, only it
    // signs, and only on the history it holds.
    let founder = super::governance_of(Some(&candidate)).owner;
    let ops = crate::members::ops(&candidate, input.workspace);
    let signed_on_founding = |device: &[u8; 32]| {
        let mut next: Vec<_> = ops
            .values()
            .filter(|op| op.author.device_public_key == *device)
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        while let Some(op) = next.pop() {
            if op.parents.is_empty() && founder.as_deref() == Some(op.person().as_str()) {
                return true;
            }
            next.extend(
                op.parents
                    .iter()
                    .filter(|id| seen.insert(**id))
                    .filter_map(|id| ops.get(id)),
            );
        }
        false
    };
    if !input.anchors.iter().any(signed_on_founding) {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    }
    Ok(AdmittedWorkspace {
        candidate,
        rebased,
        checkpoints_only: None,
    })
}

/// Whether `changes` carry a change the sender's own device signed: a sender that only reads
/// the workspace writes its own way in as a device holding no role does, and what it relays of
/// others' is each signer's, judged as theirs.
fn carries_own(input: &WorkspaceAdmission<'_>, changes: &[Vec<u8>]) -> bool {
    let mut sender = [0; 32];
    hex::decode_to_slice(input.source.key, &mut sender).is_err()
        || changes.iter().any(|bytes| {
            automerge::Change::try_from(bytes.as_slice())
                .ok()
                .and_then(|change| super::signature::signer_of(&change))
                == Some(sender)
        })
}

/// Whether `candidate` changes nothing of the workspace's governance but the address one host
/// signed for itself among the workspace's hosts, signed again where it answers now or to offer
/// less ([`crate::state::resigns_own_entry`]), and the operation recording it: what a host writes
/// whatever its person's role. This trusts the host's own signature: every change of `changes` is
/// signed by the device whose address resigns, whichever device carried them, and
/// [`super::signed_actors`] verifies each. The operation is then judged as every writer's is.
fn narrows_own_address(
    input: &WorkspaceAdmission<'_>,
    changes: &[Vec<u8>],
    candidate: &AutoCommit,
) -> bool {
    let Some(before) = input.before else {
        return false;
    };
    let mut signers = changes.iter().map(|bytes| {
        automerge::Change::try_from(bytes.as_slice())
            .ok()
            .and_then(|change| super::signature::signer_of(&change))
    });
    let Some(Some(device)) = signers.next() else {
        return false;
    };
    if !signers.all(|signer| signer == Some(device)) {
        return false;
    }
    super::only_keys_differ(
        Some(before),
        candidate,
        &[
            crate::state::WORKSPACE_KEEPING_DEVICES_KEY,
            crate::members::MEMBERS_KEY,
        ],
    ) && crate::state::resigns_own_entry((before, candidate), &device, input.now_ns)
}

/// What a governance batch from a sender holding no role may change: the
/// device rows and display names an admission writes, the invitation it
/// redeems, the membership operations it signs, and the grant a key its person
/// made for an agent or a program is admitted under. A change no held row lists
/// its signer under writes only these, whichever device carries it.
pub(super) const OWN_ADMISSION_KEYS: [&str; 6] = [
    "peers",
    "peer_identities_v1",
    crate::state::invitation_receipts::RECEIPTS_KEY,
    crate::state::invitation_receipts::PARTS_KEY,
    crate::members::MEMBERS_KEY,
    collab_types::workspace_grant::WORKSPACE_GRANTS_KEY,
];

/// What a sender holding no role may write: its own admission, signed by its
/// own device and nothing else. That is the redemption of an invitation
/// naming its person (`Admit { person }` of the author's own person, the
/// invitation its authority), or the device row of a further device of a
/// person the list names, written by that device (`Governance { rows:
/// [Identities] }`, admissible because its certificate chains to a root the
/// list names). Each added operation is authored by the sending device under
/// one certificate, and the only device row and name it writes are its own,
/// the row holding that certificate; every other part of the workspace stays
/// as held. [`super::membership::admit_operations`] then judges the
/// operations as for any writer. A holder that is no member carries what
/// members signed, each frame under its author, and writes nothing of its
/// own: its own copy's row, an admission of someone else or any record is
/// refused.
fn enrolling_writes(
    input: &WorkspaceAdmission<'_>,
    changes: &[Vec<u8>],
) -> Result<AdmittedWorkspace, AdmissionFailure> {
    let before = input.before.ok_or(WorkspaceRefusal::RulesMissing)?;
    let mut sender = [0; 32];
    hex::decode_to_slice(input.source.key, &mut sender)
        .map_err(|_| WorkspaceRefusal::WriteForbidden)?;
    let super::base::Lineage::Same { changes, replaced } =
        super::base::lineage(Some(before), changes)
    else {
        return Err(WorkspaceRefusal::GovernanceWriter.into());
    };
    let pruned = super::base::pruned(Some(before), replaced);
    let mut candidate = super::candidate(Some(pruned.as_ref().unwrap_or(before)), &changes)?;
    super::base::foreign_base_write(&candidate, &changes)?;
    if !super::only_keys_differ(Some(before), &candidate, &OWN_ADMISSION_KEYS) {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    }
    // Read only where the changes the candidate applied wrote, never the workspace's every row:
    // a device listing itself costs what it wrote however many are listed, and a change an
    // earlier batch left waiting that this one releases is read with it.
    let applied = applied_changes(&mut candidate, Some(before));
    let touched =
        super::rows::touched(&candidate, &applied).ok_or(WorkspaceRefusal::WriteForbidden)?;
    super::marks_kept(before, &candidate, &touched, input.workspace)?;
    crate::marks::founded_kept(before, &candidate, false)?;
    // A key its person made, listed already, records the grant it is admitted under beside
    // the row it wrote: that grant alone, and only its own. Such a batch adds no operation, and
    // its grant is judged below, once its changes prove their signer.
    let grants_only = !touched.is_empty()
        && touched
            .keys()
            .all(|key| key == collab_types::workspace_grant::WORKSPACE_GRANTS_KEY);
    // Its own admission only, before any signature is read: what no held member may write is
    // refused as a forbidden workspace write, whatever device carried it.
    if !grants_only {
        let author = own_operations((before, &candidate), &touched, (sender, input.workspace))?;
        only_own_rows((before, &candidate), &touched, sender, &author)?;
    }
    let grown = crate::members::growth(Some(before), &candidate, input.workspace)
        .map_err(WorkspaceRefusal::Membership)?;
    if !grants_only && grown == 0 {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    }
    // Every change on every route is its signer's, a grant-only batch included. An enrolling
    // batch trusts the enrolling device's own signature alone: its redemption or admission, its
    // own row, and a key's own grant are each signed by the device whose operations they are.
    let operations_on = bytes_of(&applied);
    let signers = super::signed_actors(
        before,
        &candidate,
        applied,
        input.workspace,
        (Some(before), input.signed_here),
    )?;
    if signers.keys().any(|signer| *signer != sender) {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    }
    if grants_only {
        let author = listed(before, input.workspace, sender)?;
        own_grant((before, &candidate), &touched, &author)?;
        checked(input, &candidate, checkpoint_routes(&touched).as_ref())?;
        return Ok(AdmittedWorkspace {
            candidate,
            rebased: false,
            checkpoints_only: None,
        });
    }
    super::membership::admit_operations(
        Some(before),
        &candidate,
        &operations_on,
        input.workspace,
        (input.now_ns, &BTreeSet::new()),
    )
    .map_err(membership)?;
    kept_to_its_person(input, &candidate)?;
    checked(input, &candidate, checkpoint_routes(&touched).as_ref())?;
    Ok(AdmittedWorkspace {
        candidate,
        rebased: false,
        checkpoints_only: None,
    })
}

/// A batch, a base or a first copy giving anyone but its person a place or a grant in their own
/// workspace is refused, written here or arriving, on every path a change is taken in by
/// ([`super::membership::gives_another`]).
fn kept_to_its_person(
    input: &WorkspaceAdmission<'_>,
    candidate: &AutoCommit,
) -> Result<(), WorkspaceRefusal> {
    let held = input.before.zip(input.held);
    if super::membership::gives_another(input.workspace, held, candidate) {
        return Err(WorkspaceRefusal::PersonWorkspace);
    }
    Ok(())
}

/// The membership operations `candidate` adds to `before` where the batch
/// touched it, all `sender`'s own: its admission of its own person, its own
/// device row, or the owner's root's word to keep the workspace for them.
/// Answers their author.
fn own_operations(
    (before, candidate): (&AutoCommit, &AutoCommit),
    touched: &std::collections::BTreeMap<String, super::rows::Wrote>,
    (sender, workspace): ([u8; 32], &str),
) -> Result<tilo_user_identity::DeviceCert, AdmissionFailure> {
    let added: Vec<_> = touched
        .keys()
        .filter(|key| crate::members::op::keyed(key).is_some())
        .filter(|key| super::membership::values(before, &[], key).is_empty())
        .flat_map(|key| super::membership::values(candidate, &[], key))
        .filter_map(|bytes| {
            tilo_failure::ignored!(
                "an operation that does not prove its author changes nothing",
                crate::members::SignedMembershipOp::verified_stored(&bytes, workspace).ok()
            )
            .map(|(_, op)| op)
        })
        .collect();
    let Some(first) = added.first() else {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    };
    let author = first.author.clone();
    let own = added.iter().all(|op| {
        op.author == author
            && op.author.device_public_key == sender
            && match &op.command {
                crate::members::MembershipOpCommand::Admit { person, .. }
                | crate::members::MembershipOpCommand::Enter { person, .. } => {
                    *person == op.author.user_public_key
                }
                crate::members::MembershipOpCommand::Governance { rows } => {
                    *rows == [super::GovernanceRow::Identities]
                }
                // The owner's root's word for the sender's own device, which only it carries in.
                crate::members::MembershipOpCommand::Project { changes } => {
                    let [change] = changes.as_slice() else {
                        return false;
                    };
                    crate::state::own_word(change, &sender)
                }
                crate::members::MembershipOpCommand::Compact { .. }
                | crate::members::MembershipOpCommand::Readmit { .. } => false,
            }
    });
    if !own {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    }
    Ok(author)
}

/// The certificate `before` keeps `sender`'s device on its member list under, its person holding a
/// role in `workspace`.
fn listed(
    before: &AutoCommit,
    workspace: &str,
    sender: [u8; 32],
) -> Result<tilo_user_identity::DeviceCert, AdmissionFailure> {
    let Some(cert) = super::signer_row(before, &sender)
        .filter(|row| !row.removed)
        .map(|row| row.device_cert)
    else {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    };
    let policy = super::policy_of(before, workspace);
    if cert.device_public_key != sender
        || policy
            .active_role(&hex::encode(cert.user_public_key))
            .is_none()
    {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    }
    Ok(cert)
}

/// Whether the rows the batch changed are `sender`'s own: the only device row
/// it writes holds the certificate its operations are signed under, and the
/// names it writes are its own person's, and the only grant it records is the
/// one its own certificate is admitted under.
fn only_own_rows(
    (before, candidate): (&AutoCommit, &AutoCommit),
    touched: &std::collections::BTreeMap<String, super::rows::Wrote>,
    sender: [u8; 32],
    author: &tilo_user_identity::DeviceCert,
) -> Result<(), AdmissionFailure> {
    let own_key = hex::encode(sender);
    let person_key = hex::encode(author.user_public_key);
    let identity_of =
        |key: &str| match super::membership::winner(candidate, "peer_identities_v1", key) {
            Some(automerge::ScalarValue::Bytes(bytes)) => tilo_failure::ignored!(
                "a device row that does not decode is no device's own",
                crate::state::DeviceRow::decode(&bytes).ok()
            ),
            _ => None,
        };
    // The entries the batch changed of one of the maps an admission writes; a
    // map rewritten whole is no device's own row.
    let entries = |key: &str| -> Result<Vec<String>, AdmissionFailure> {
        match touched.get(key) {
            None => Ok(Vec::new()),
            Some(super::rows::Wrote::Entries(entries)) => Ok(entries
                .iter()
                .filter(|entry| {
                    super::membership::winner(before, key, entry)
                        != super::membership::winner(candidate, key, entry)
                })
                .cloned()
                .collect()),
            Some(super::rows::Wrote::Whole) => Err(WorkspaceRefusal::WriteForbidden.into()),
        }
    };
    // The only device row it writes is its own, holding the certificate its
    // operations are signed under; it takes no row away.
    let rows = entries("peer_identities_v1")?.into_iter().any(|device| {
        device != own_key
            || identity_of(&device).is_none_or(|identity| identity.device_cert != *author)
    });
    // A person's name is kept beside each device of theirs: naming
    // themselves, a device names every device of its own person, and none of
    // anyone else's.
    let names = entries("peers")?.into_iter().any(|key| {
        key != own_key
            && key != person_key
            && identity_of(&key).is_none_or(|identity| {
                identity.device_cert.user_public_key != author.user_public_key
            })
    });
    if rows || names {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    }
    own_grant((before, candidate), touched, author)
}

/// Whether the grants the batch wrote are only `author`'s own: the entry its
/// key is listed under, naming that key and its person with the scope, expiry,
/// minting key and issue time its certificate gives, unrevoked, and written over
/// no revocation. A grant names no role: what the key may do stays its
/// person's place in the workspace. The first
/// grant a workspace records makes the map they are kept in.
fn own_grant(
    (before, candidate): (&AutoCommit, &AutoCommit),
    touched: &std::collections::BTreeMap<String, super::rows::Wrote>,
    author: &tilo_user_identity::DeviceCert,
) -> Result<(), AdmissionFailure> {
    use automerge::ReadDoc as _;
    use collab_types::workspace_grant::{WORKSPACE_GRANTS_KEY, WorkspaceGrant};
    let grants = |doc: &AutoCommit| match doc.get(automerge::ROOT, WORKSPACE_GRANTS_KEY) {
        Ok(Some((automerge::Value::Object(automerge::ObjType::Map), grants))) => Some(grants),
        _ => None,
    };
    let written: Vec<String> = match touched.get(WORKSPACE_GRANTS_KEY) {
        None => return Ok(()),
        Some(super::rows::Wrote::Entries(entries)) => entries.iter().cloned().collect(),
        Some(super::rows::Wrote::Whole) => match (grants(before), grants(candidate)) {
            (None, Some(made)) => candidate.keys(&made).collect(),
            _ => return Err(WorkspaceRefusal::WriteForbidden.into()),
        },
    };
    let read = |doc: &AutoCommit, entry: &str| match super::membership::winner(
        doc,
        WORKSPACE_GRANTS_KEY,
        entry,
    ) {
        Some(automerge::ScalarValue::Str(json)) => tilo_failure::ignored!(
            "a grant that does not decode is no key's own",
            serde_json::from_str::<WorkspaceGrant>(&json).ok()
        ),
        _ => None,
    };
    let id = WorkspaceGrant::id_of(&author.device_public_key);
    let Some(scope) = author
        .capabilities
        .agent
        .as_ref()
        .map(tilo_user_identity::AgentScope::workspace_name)
    else {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    };
    // Everything but its name is its certificate's: where it reaches, until when, which key
    // minted it and since when, as its own admission writes it
    // ([`crate::PeerGovernanceMut::author_own_grant`]).
    let parent = author
        .issuer
        .as_deref()
        .map(|issuer| WorkspaceGrant::id_of(&issuer.device_public_key));
    let own = written.iter().all(|entry| {
        *entry == id
            && read(candidate, entry).is_some_and(|grant| {
                grant.id == id
                    && grant.device == hex::encode(author.device_public_key)
                    && grant.person == hex::encode(author.user_public_key)
                    && grant.scope == scope
                    && grant.expires_ms == author.expires_at_ns.map(|expiry| expiry / 1_000_000)
                    && grant.parent == parent
                    && grant.created_ms == author.issued_at_ns / 1_000_000
                    && grant.revoked_ms.is_none()
            })
            && super::membership::winner(before, WORKSPACE_GRANTS_KEY, entry)
                .is_none_or(|_| read(before, entry).is_some_and(|grant| grant.revoked_ms.is_none()))
    });
    if !own {
        return Err(WorkspaceRefusal::WriteForbidden.into());
    }
    Ok(())
}

fn membership(refusal: super::membership::MembershipRefusal) -> AdmissionFailure {
    match refusal {
        super::membership::MembershipRefusal::Device(reason) => AdmissionFailure::Device(reason),
        super::membership::MembershipRefusal::NotMembership => {
            WorkspaceRefusal::GovernanceWriter.into()
        }
        super::membership::MembershipRefusal::Unsigned => WorkspaceRefusal::Unsigned.into(),
        refusal => WorkspaceRefusal::Membership(refusal.to_string()).into(),
    }
}

/// Check a candidate workspace document, however it was built: from
/// `input.before` and a batch ([`admit_workspace_changes`]), or as a whole
/// checkpoint replacing it.
///
/// 1. The document names this workspace ([`super::declared_workspace_mismatches`]).
/// 2. Governance changed beyond what an operation of the batch or its writer's
///    own membership change admits is refused ([`WorkspaceRefusal::GovernanceWriter`]):
///    by the caller, which reads the rows the batch wrote rather than every row.
/// 3. Effect receipts are immutable ([`super::immutable_receipts`]).
/// 4. Every invitation keeps the one redemption the workspace recorded for it
///    ([`super::redemptions_kept`]).
/// 5. Coverage and durable receipts never rewind
///    ([`crate::coverage::monotonic`], [`crate::durability::monotonic`]), and
/// 6. A shortcut names as who saved it only a proven saver
///    ([`super::saved_shortcut`]).
///
/// A change's own rows of the per-device slices are judged with its signer
/// ([`super::signers_permitted`]).
///
/// # Errors
///
/// The first [`WorkspaceRefusal`] that applies.
fn checked(
    input: &WorkspaceAdmission<'_>,
    candidate: &AutoCommit,
    routes: Option<&BTreeSet<String>>,
) -> Result<(), WorkspaceRefusal> {
    let WorkspaceAdmission {
        before,
        workspace,
        now_ns,
        ..
    } = *input;
    let declared = uuid::Uuid::parse_str(workspace)
        .map_err(|_| WorkspaceRefusal::DeclaredWorkspaceMismatch)?;
    if super::declared_workspace_mismatches(candidate, declared) {
        return Err(WorkspaceRefusal::DeclaredWorkspaceMismatch);
    }
    // Every writer, the owner's devices included: it relays and merges what members
    // write, so who sent a batch says nothing about who saved a shortcut.
    saved_shortcuts_proven(before, candidate, workspace, now_ns)?;
    if !super::immutable_receipts(before, candidate) {
        return Err(WorkspaceRefusal::ReceiptImmutable);
    }
    // One redemption per invitation for every writer, the owner's devices
    // included: whichever device answered, it admits one person at a time.
    if !super::redemptions_kept(before, candidate) {
        return Err(WorkspaceRefusal::RedemptionImmutable);
    }
    crate::coverage::monotonic_of(before, candidate, routes).map_err(WorkspaceRefusal::Coverage)?;
    crate::removals::monotonic(before, candidate).map_err(WorkspaceRefusal::Removals)?;
    crate::standing::monotonic(before, candidate).map_err(WorkspaceRefusal::Removals)?;
    crate::durability::monotonic_of(before, candidate, routes).map_err(WorkspaceRefusal::Durability)
}

/// A shortcut a batch adds or changes names, as who saved it, no one or the
/// person whose device signed it in this workspace, by a proof that holds now
/// ([`super::saved_shortcut::proven_saver`]). A shortcut the workspace already
/// holds, unchanged, is not written, so one saved before proofs existed stays
/// as it is: it runs by hand and never arms. A document received with nothing
/// held before it is not a change to judge; what it names is judged where it
/// counts, each time a trigger arms.
fn saved_shortcuts_proven(
    before: Option<&AutoCommit>,
    candidate: &AutoCommit,
    workspace: &str,
    now_ns: u64,
) -> Result<(), WorkspaceRefusal> {
    use std::collections::{HashMap, HashSet};
    use tilo_desktop_model::projection::workspace_shortcuts_of;
    let Some(before) = before else {
        return Ok(());
    };
    let held = workspace_shortcuts_of(before);
    let mut exact = HashSet::with_capacity(held.len());
    let mut by_id: HashMap<&str, Vec<&str>> = HashMap::with_capacity(held.len());
    for s in &held {
        exact.insert((s.id(), s.json()));
        by_id.entry(s.id()).or_default().push(s.json());
    }
    let parse_json = |j: &str| {
        tilo_failure::ignored!(
            "malformed shortcut json compares as None, matching SavedShortcut::eq",
            serde_json::from_str::<serde_json::Value>(j).ok()
        )
    };
    let mut parsed: HashMap<&str, HashSet<Option<serde_json::Value>>> = HashMap::new();
    let mut is_held = |s: &tilo_automation::SavedShortcut| {
        if exact.contains(&(s.id(), s.json())) {
            return true;
        }
        let Some((&id, priors)) = by_id.get_key_value(s.id()) else {
            return false;
        };
        let vals = parsed
            .entry(id)
            .or_insert_with(|| priors.iter().map(|j| parse_json(j)).collect());
        vals.contains(&parse_json(s.json()))
    };
    let mut written = workspace_shortcuts_of(candidate)
        .into_iter()
        .filter(|saved| !is_held(saved))
        .filter_map(|saved| {
            tilo_failure::ignored!(
                "a shortcut that does not decode proves no saver, so admits nothing",
                saved.decode().ok()
            )
        })
        .filter(|shortcut| shortcut.saved_by.is_some())
        .peekable();
    if written.peek().is_none() {
        return Ok(());
    }
    let revocations = super::saved_shortcut::workspace_revocations(candidate);
    for shortcut in written {
        if super::saved_shortcut::proven_saver(workspace, &shortcut, &revocations, now_ns)
            != shortcut.saved_by
        {
            return Err(WorkspaceRefusal::ShortcutAuthorship(shortcut.id));
        }
    }
    Ok(())
}

/// `changes` as they are sent.
fn bytes_of(changes: &[automerge::Change]) -> Vec<Vec<u8>> {
    changes
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect()
}

/// The changes `candidate` holds past `before`'s heads, as they are sent: read from the
/// candidate itself, which the caller owns, never from a copy of it.
fn applied_changes(
    candidate: &mut AutoCommit,
    before: Option<&AutoCommit>,
) -> Vec<automerge::Change> {
    let heads = before.map(AutoCommit::committed_heads).unwrap_or_default();
    candidate.get_changes(&heads)
}

/// Whether a sender may make undoable changes on the workspace (`true`), or only read it and so
/// record its own effect receipts and give its own shares (`false`), decided against the policy
/// already held — never the one the batch brings.
fn may_write(
    before: Option<&AutoCommit>,
    workspace: &str,
    source: &Writer<'_>,
    now_ns: u64,
) -> Result<bool, WorkspaceRefusal> {
    let (person, foreign) = match source.access {
        SenderAccess::Member { person, foreign } => (person, foreign),
        SenderAccess::TransportAuthorized => return Ok(true),
        SenderAccess::Enrolling => return Ok(false),
    };
    let before = before.ok_or(WorkspaceRefusal::RulesMissing)?;
    let policy = crate::workspace::policy_of(before, workspace);
    let person = hex::encode(person);
    if policy.active_role(&person).is_none() {
        return Err(WorkspaceRefusal::WriteForbidden);
    }
    let authority = policy.person_on_device(&person, foreign);
    let cx = Context::at_secs(now_ns / 1_000_000_000);
    let allows = |kind| {
        authority
            .decide(&TreePath::workspace(workspace), kind, &cx)
            .answer
            == Answer::Allow
    };
    if allows(ActionKind::Undoable) {
        Ok(true)
    } else if allows(ActionKind::Read) {
        Ok(false)
    } else {
        Err(WorkspaceRefusal::WriteForbidden)
    }
}

#[cfg(test)]
mod tests;
