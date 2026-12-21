//! Who a device is in the workspace and what it may do: the certificates a
//! replica keeps for it, the role and grants that decide its changes, and the
//! governance each of those is checked against.

use std::collections::BTreeSet;
use tilo_action_policy::ActingPolicy as _;
use tilo_action_policy::Answer;

use super::written_under::Under;
use super::{
    ActionKind, AutoCommit, DeviceCert, DeviceRow, MemberAccess, MembershipError, Role, Route,
    SignedOp, StatePeer, SystemTime, TreePath, WorkspacePolicy, backend, document_surface, now_ns,
    resource_type, workspace,
};
use collab_types::signer::DeviceSigner;

/// How a write is read: `retained` for one a holder hands on from what it kept, and `applied`
/// for one this device already applied or admitted, whose surface was decided then.
#[derive(Clone, Copy)]
pub(super) struct Reading<'base> {
    pub retained: bool,
    pub applied: bool,
    /// A write read again from a record's log, as opening, checking or compacting the record
    /// reads every write it holds: its refusal was told where the write was admitted, and a read
    /// names what it reads without, so it is not told again at each read.
    pub in_log: bool,
    /// The record an opened write of a sealed record is decided over: its plaintext as the
    /// writes before it that were taken in build it ([`super::sealed_compaction::take_write`]).
    /// This device holds such a record sealed, so the copy it keeps names none of what the
    /// write changes. `None` decides a write over that copy, as a write in the clear is.
    pub base: Option<&'base AutoCommit>,
    /// What the write is, where no op carries it as itself.
    pub carried: Carried,
}

/// What a write is, as the op that carries it says or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Carried {
    /// What its op carries says.
    AsItsOp,
    /// A record sent whole, though no op carries it: one past what an op holds was sent as
    /// segments, and is decided by the changes of the record they make.
    Whole,
}

/// What a refused change made by a key adds: the workspace holds no grant
/// its person approved for the key (or its grant was revoked), and the one
/// command that approves one.
const KEY_NOT_APPROVED: &str = ". This key is not approved for this workspace, or its grant \
     was revoked: the person types `tilo do account/keys#create name=\"<name>\"` and approves the new key in \
     their Tilo tab (on their own computer, `tilo login` again)";

/// How a write is decided ([`StatePeer::written_as`]): what its author may
/// do, and whether it is history of a device its person removed since.
type Written = (MemberAccess, bool);

/// The action a change names is the one its caller signed, once the app's own surface publishes
/// the two names as one action.
fn published_name(id: &str) -> Option<String> {
    collab_types::app_surface::published_name(id)
}

/// What a change of a write names: the caller it was made for, or that it records no call.
enum NamedCall {
    /// The change records no call and is passed over. `bare` is set when it names no maker at
    /// all, which leaves a write nobody was named for bare.
    Passed { bare: bool },
    /// The change was made for `person`; `effect` says whether it is a step its action declares.
    For { person: String, effect: bool },
}

/// A caller a change was made for, as the change's history entry names them
/// and the signed invocation it keeps proves it: the person who asked, and
/// their access in the governance this copy judges the write by.
pub(super) struct CallerAccess {
    person: String,
    access: MemberAccess,
    /// Every change made for the call is a step its action declares, which the device that
    /// keeps the record took for it ([`tilo_server_protocol::invocation::declared_effect`]).
    /// Such a step is the call's effect: it was decided once, when the call was allowed, so
    /// it is decided as the caller's own step and never again as an edit of the record by
    /// whoever acted for them.
    effect: bool,
}

impl CallerAccess {
    /// The caller `person`, whose access under `policy` decides the call, with `keys`, the
    /// keys approved at the write.
    fn of(
        person: String,
        policy: std::sync::Arc<tilo_action_policy::WorkspacePolicy>,
        keys: Vec<tilo_action_policy::Grant>,
    ) -> Self {
        let access = MemberAccess::person(policy, person.clone()).granted(keys);
        Self {
            person,
            access,
            effect: true,
        }
    }
}

/// The changes of a cleartext change `envelope`, when its payload carries
/// them: `None` for a sealed one, a checkpoint, or bytes that do not parse.
fn cleartext_changes_of(envelope: &SignedOp) -> Option<Vec<automerge::Change>> {
    if envelope.encryption.is_some() {
        return None;
    }
    let collab_types::DocumentMutation::Incremental(bytes) =
        collab_types::DocumentMutation::decode(&envelope.payload).ok()?
    else {
        return None;
    };
    tilo_failure::ignored!(
        "change bytes that do not parse name no caller",
        collab_admission::parse_changes(&bytes).ok()
    )
}

/// The changes a cleartext `envelope` of a record carries, sent as changes or whole: none for a
/// sealed one this receiver has not opened, and `None` for bytes that do not read as changes.
fn tree_changes_of(envelope: &SignedOp) -> Option<Vec<automerge::Change>> {
    if envelope.encryption.is_some() {
        return Some(Vec::new());
    }
    match collab_types::DocumentMutation::decode(&envelope.payload).ok()? {
        collab_types::DocumentMutation::Snapshot(bytes) => automerge::Automerge::load(&bytes)
            .ok()
            .map(|whole| whole.get_changes(&[])),
        collab_types::DocumentMutation::Incremental(_) => cleartext_changes_of(envelope),
    }
}

/// The answer `member` gives a change's invoker taking the action at `node`, the caller whose
/// own signed call the change carries having its say too: a caller refused is named in
/// `caller_refused`. `owner_of` is the access of the person who saved the automation an invoker
/// is a run of, where that person may be named by it ([`StatePeer::automation_owner`]). The
/// stricter of every answer that bounds it: where the rules ask first, it is the person's own
/// yes that lets it, which only a caller that can ask them waits for.
pub(super) fn answering<'a>(
    caller: Option<&'a CallerAccess>,
    member: &'a MemberAccess,
    owner_of: &'a dyn Fn(&tilo_member_types::Acting) -> Option<MemberAccess>,
    cx: &'a tilo_action_policy::Context,
    caller_refused: &'a std::cell::RefCell<Option<(String, String, ActionKind)>>,
) -> impl Fn(Option<&tilo_member_types::Acting>, &TreePath, ActionKind) -> Answer + 'a {
    move |invoker, node, kind| {
        // An agent a device that is not its person's runs hands its session to the agent: it
        // acts with its person's preset, as an agent on that person's own device does. A
        // change's record keeps who the agent acted for; the device that wrote it is the
        // author's, and its person is not.
        let handed;
        let invoker = match invoker {
            Some(acting)
                if acting.is_agent()
                    && acting
                        .acted_for_person()
                        .is_some_and(|person| Some(person) != member.acting.person_id()) =>
            {
                handed = acting.clone().handed();
                Some(&handed)
            }
            other => other,
        };
        // The device that signed the change bounds it, whatever member the
        // change names.
        let signer = collab_types::ChangeAuthor::answer(member, None, node, kind, cx);
        let Some(acting) = invoker.filter(|_| signer != Answer::Deny) else {
            return signer;
        };
        // Who the change was written for: the member must be the device's
        // own person or an agent it runs, the caller whose own signed call
        // the change carries, or the person who saved the automation whose
        // run it is: that run's trigger is theirs, so a scheduled run needs
        // no fresh call. No one else's change may name them.
        let by_signer = member.may_write_for(acting);
        let by_caller = caller
            .as_ref()
            .is_some_and(|caller| caller.access.may_write_for(acting));
        let owner = (!by_signer && !by_caller)
            .then(|| owner_of(acting))
            .flatten();
        if !by_signer && !by_caller && owner.is_none() {
            return Answer::Deny;
        }
        // A step the called action declares, which the record's host took for the call: the
        // call was decided once, when it was allowed (its person's yes, or a lasting grant,
        // which an agent's call keeps beside it), and the step is that call's effect. Neither
        // the caller nor whoever acted for them is decided again as editing the record, which a
        // record the workspace keeps apart grants nobody: only that the caller is still one of
        // the workspace's members.
        if let Some(caller) = caller.as_ref()
            && caller.effect
            && by_caller
        {
            if caller.access.policy.active_role(&caller.person).is_some() {
                return signer;
            }
            if signer == Answer::Allow {
                *caller_refused.borrow_mut() =
                    Some((caller.person.clone(), node.to_string(), kind));
            }
            return Answer::Deny;
        }
        let answer = signer.min(match &owner {
            Some(owner) => collab_types::ChangeAuthor::answer(owner, Some(acting), node, kind, cx),
            None if by_signer => {
                collab_types::ChangeAuthor::answer(member, Some(acting), node, kind, cx)
            }
            None => Answer::Allow,
        });
        // The caller asked for this action, so the member list must let
        // them take it, not only the device that ran it for them.
        let Some(caller) = caller.as_ref().filter(|_| by_caller) else {
            return answer;
        };
        let theirs =
            collab_types::ChangeAuthor::answer(&caller.access, Some(acting), node, kind, cx);
        // The signer's own question is its refusal, not the caller's.
        if theirs != Answer::Allow && signer == Answer::Allow {
            *caller_refused.borrow_mut() = Some((caller.person.clone(), node.to_string(), kind));
        }
        answer.min(theirs)
    }
}

/// Whether [`answering`] lets the change: a write's receivers take no change on a question,
/// since nobody is there to answer it.
pub(super) fn allowing<'a>(
    caller: Option<&'a CallerAccess>,
    member: &'a MemberAccess,
    owner_of: &'a dyn Fn(&tilo_member_types::Acting) -> Option<MemberAccess>,
    cx: &'a tilo_action_policy::Context,
    caller_refused: &'a std::cell::RefCell<Option<(String, String, ActionKind)>>,
) -> impl Fn(Option<&tilo_member_types::Acting>, &TreePath, ActionKind) -> bool + 'a {
    let answers = answering(caller, member, owner_of, cx, caller_refused);
    move |invoker, node, kind| answers(invoker, node, kind) == Answer::Allow
}

/// `allows`, noting in `own` when it refuses the app `app` acting by itself: the right an app has
/// to its own records is whether the workspace runs it ([`sets_aside_refused`]).
fn noting_own_refusal<'a>(
    allows: impl Fn(Option<&tilo_member_types::Acting>, &TreePath, ActionKind) -> bool + 'a,
    app: &'a str,
    own: &'a std::cell::Cell<bool>,
) -> impl Fn(Option<&tilo_member_types::Acting>, &TreePath, ActionKind) -> bool + 'a {
    move |invoker, node, kind| {
        let allowed = allows(invoker, node, kind);
        if !allowed
            && invoker
                .and_then(|acting| acting.by.app())
                .is_some_and(|by| by == app)
        {
            own.set(true);
        }
        allowed
    }
}

/// Who a device is, apart from the workspace's policy: its person, whether
/// its device is foreign, the delegation it holds, and the one workspace its
/// person's root confined it to, if any.
pub(crate) type MemberOf = (String, bool, Option<crate::state::ActingAs>, Option<String>);

/// `person`'s access under `policy`, held to the foreign-device bound on a
/// `foreign` device, to `delegate`'s bound on a delegate's, and to the one
/// workspace a device is `confined` to.
pub(crate) fn access_of(
    policy: impl Into<std::sync::Arc<WorkspacePolicy>>,
    (person, foreign, delegate, confined): MemberOf,
) -> MemberAccess {
    let mut access = MemberAccess::person(policy, person).confined_to(confined);
    if foreign {
        access = access.on_foreign_device();
    }
    if let Some(delegation) = delegate {
        access = access.acting_as(delegation.actor, delegation.grants);
    }
    access
}

/// What a placed device reaches in a workspace ([`StatePeer::placed_device`]): the
/// person it acts as, and the records its certificate names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedDevice {
    /// The root key of the person the device acts as: whom history names.
    pub person: [u8; 32],
    /// The records of this workspace it reaches, and nothing else.
    pub records: tilo_user_identity::PlacedRecords,
}

/// What [`StatePeer::authorize_document`] decided of a change.
pub(super) enum Authorized {
    /// It is its author's to make, under `member`. `history` when its
    /// author's device was removed since and the cut of the removal keeps
    /// the change ([`crate::removals`]). `by_owner` when its author wrote
    /// it as one of the workspace's administrators ([`StatePeer::wrote_as_administrator`]),
    /// as the governance it was judged by says.
    Admit {
        member: Box<MemberAccess>,
        history: bool,
        by_owner: bool,
    },
    /// Not decided until what it waits for is here.
    Hold(crate::MissingPrerequisite),
}

/// Why [`StatePeer::authorize_document`] refuses a change.
pub(super) enum AuthorizeRefusal {
    /// The change is not its sender's own, or its author holds nothing here: why, as its author
    /// is told it.
    Denied(crate::AdmissionError),
    /// The workspace's rules refuse it: what its author's session is told, typed as a server's
    /// refusal of a change is, and in words that name who made the change and which device
    /// signed it.
    Rules(collab_types::ReceiptRefusal, String),
}

impl std::fmt::Display for AuthorizeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Denied(refusal) => refusal.fmt(f),
            Self::Rules(_, said) => f.write_str(said),
        }
    }
}

impl From<AuthorizeRefusal> for String {
    fn from(refusal: AuthorizeRefusal) -> Self {
        refusal.to_string()
    }
}

impl StatePeer {
    pub(super) fn has_listed_admission(&self, cert: &DeviceCert) -> bool {
        self.core.workspace_doc.as_ref().is_some_and(|doc| {
            doc.policy().identities.values().any(|bytes| {
                DeviceRow::decode(bytes)
                    .is_ok_and(|identity| identity.device_cert == *cert && identity.has_admission())
            })
        })
    }

    /// A current member's device. What it writes into the workspace is admitted
    /// as far as its person's role and grants reach, as every receiver admits
    /// it (`workspace::membership`).
    pub fn require_member_writer(
        &self,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<(), String> {
        self.require_member_device(&key.device_public_key(), now)
    }

    /// [`Self::require_member_writer`] of a device whose signature was made
    /// elsewhere: a page signs with the key its ownership holds.
    pub(crate) fn require_member_device(
        &self,
        device: &[u8; 32],
        now: SystemTime,
    ) -> Result<(), String> {
        self.certificate(device, now)
            .map_err(|error| error.to_string())?;
        self.role(device, now)
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// `device`'s certificate when it is one of the owner's devices, current
    /// at `now`: the owner's own device publishes the records they wrote, from
    /// any device their root certifies, so no one device of theirs is needed
    /// and a revoked one hands nothing over.
    pub(super) fn owner_device(
        &self,
        device: &[u8; 32],
        now: SystemTime,
    ) -> Result<&DeviceCert, String> {
        let cert = self
            .certificate(device, now)
            .map_err(|error| error.to_string())?;
        if cert.user_public_key != self.core.owner {
            return Err("the publisher is not a device of the workspace's owner".into());
        }
        Ok(cert)
    }

    /// Whether `device` is a known, unrevoked device, at no particular time:
    /// for evidence a device signed earlier, of any person taking part.
    #[must_use]
    pub(super) fn known_device(&self, device: &[u8; 32]) -> bool {
        self.core
            .certificates
            .get(device)
            .is_some_and(|cert| !self.core.revocations.refuses(cert))
    }

    /// The certificate this workspace's identities hold for `device`, verified against its
    /// person's root when it was taken in and not revoked since: whose device it is and what it
    /// is called, as far as the workspace proves it. `None` for a device it proves nothing of.
    #[must_use]
    pub fn verified_device(&self, device: &[u8; 32]) -> Option<DeviceCert> {
        self.core
            .certificates
            .get(device)
            .filter(|cert| {
                cert.device_public_key == *device && !self.core.revocations.refuses(cert)
            })
            .map(|cert| cert.as_ref().clone())
    }

    /// The certificate the workspace itself holds for `device`: its member row for the device,
    /// or the signed address naming it among those keeping the workspace (its server). The
    /// workspace's word can name another person than the certificate the device carries now: a
    /// device certified again for another person stays in the workspaces it joined under the
    /// first. `None` for a device the workspace names nowhere.
    #[must_use]
    pub fn workspace_certificate(&self, device: &[u8; 32]) -> Option<DeviceCert> {
        if let Some(verified) = self
            .core
            .workspace_doc
            .as_ref()
            .and_then(|doc| doc.identity_certificates().get(&hex::encode(device)))
        {
            return Some(verified.as_ref().clone());
        }
        self.governance()
            .keeping_devices()
            .into_iter()
            .find(|hint| hint.host.device_public_key == *device)
            .map(|hint| hint.host)
    }

    /// The person `device` is a device of, as the workspace knows it: its member row for the
    /// device, the signed address naming it among those keeping the workspace, or the
    /// certificate a link's hello brought for a device the workspace names nowhere. `None` for
    /// a device this copy has met nowhere, or whose certificate a revocation here refuses.
    #[must_use]
    pub fn person_of_device(&self, device: &[u8; 32]) -> Option<[u8; 32]> {
        let unrevoked = |cert: &DeviceCert| {
            (!self.core.revocations.refuses(cert)).then_some(cert.user_public_key)
        };
        if let Some(cert) = self.workspace_certificate(device) {
            return unrevoked(&cert);
        }
        self.verified_device(device)
            .map(|cert| cert.user_public_key)
    }

    /// Whether `person` is a member of this workspace, at any role: the owner,
    /// or anyone the governance this replica holds names as a member.
    #[must_use]
    pub fn is_member(&self, person: &[u8; 32]) -> bool {
        self.core.workspace_doc.as_ref().is_some_and(|doc| {
            doc.workspace_policy(&self.core.workspace)
                .is_member(&hex::encode(person))
        })
    }

    /// Whether `policy` keeps the signer `allows` decides from any file of the workspace's tree:
    /// a grant of undoing at one of the tree's items that, whatever it answers, leaves them not
    /// allowed there (a Deny, or an Ask, which a receiver takes as no). Read from the policy, not
    /// from the record sent, so a record new to this peer is no way around it.
    fn kept_from_a_file(
        &self,
        policy: &tilo_action_policy::WorkspacePolicy,
        allows: &impl Fn(Option<&tilo_member_types::Acting>, &TreePath, ActionKind) -> bool,
    ) -> bool {
        let tree = collab_types::receipt::tree_node_in(&self.core.workspace);
        policy.grants.iter().any(|grant| {
            grant.kinds.contains(ActionKind::Undoable)
                && tree.covers(&grant.node)
                && !allows(None, &grant.node, ActionKind::Undoable)
        })
    }

    /// Whether `person` administers the workspace's history: its owner, or one of
    /// its administrators as the governance this replica holds names them.
    /// Their devices sign the workspace's checkpoints and bases and relay
    /// what its members write, so a workspace whose owner handed it on keeps
    /// being served by the administrator that holds it, visibly, through the
    /// grant every member reads and its owner may withdraw.
    #[must_use]
    pub fn administers_history(&self, person: &[u8; 32]) -> bool {
        *person == self.core.owner
            || self.core.workspace_doc.as_ref().is_some_and(|doc| {
                doc.workspace_policy(&self.core.workspace)
                    .is_administrator(&hex::encode(person))
            })
    }

    /// The workspace's administrators, by their root keys, as the governance
    /// this replica holds names them ([`Self::administers_history`]).
    #[must_use]
    pub(super) fn administrator_roots(&self) -> Vec<[u8; 32]> {
        let Some(doc) = self.core.workspace_doc.as_ref() else {
            return Vec::new();
        };
        doc.workspace_policy(&self.core.workspace)
            .administrators()
            .filter_map(|person| {
                let mut root = [0; 32];
                hex::decode_to_slice(person, &mut root).ok()?;
                Some(root)
            })
            .collect()
    }

    /// Whether `device` is a known, unrevoked device of a person who administers
    /// the workspace's history ([`Self::administers_history`]), at no particular
    /// time: for evidence a device of theirs signed earlier.
    #[must_use]
    pub fn signed_by_administrator(&self, device: &[u8; 32]) -> bool {
        self.known_device(device)
            && self
                .core
                .certificates
                .get(device)
                .is_some_and(|cert| self.administers_history(&cert.user_public_key))
    }

    /// Verified public identity metadata; never includes signing keys.
    pub fn certificates(&self) -> Vec<DeviceCert> {
        self.core
            .certificates
            .values()
            .map(|cert| cert.as_ref().clone())
            .collect()
    }

    /// Whether a replica that takes in this peer's governance at `now` holds
    /// `cert` from that governance alone: an identity row lists the device
    /// with this very certificate, the import takes the row (the owner's
    /// device, an admitted device or a member's), and the certificate is
    /// valid at `now`, as the import checks a certificate it did not hold.
    /// A newcomer is then sent the certificate once, in the governance,
    /// rather than again beside it in its bootstrap's roster or its device's
    /// identity hello.
    #[must_use]
    pub fn governance_certifies(&self, cert: &DeviceCert, now: SystemTime) -> bool {
        let Some(doc) = self.core.workspace_doc.as_ref() else {
            return false;
        };
        let key = hex::encode(cert.device_public_key);
        let Some(Ok(identity)) = doc.identities().get(&key) else {
            return false;
        };
        if identity.device_cert != *cert
            || doc
                .identity_certificates()
                .get(&key)
                .is_none_or(|verified| verified.current_typed(now_ns(now)).is_err())
        {
            return false;
        }
        let person = hex::encode(cert.user_public_key);
        cert.user_public_key == self.core.owner
            || identity.has_admission()
            || doc
                .workspace_policy(&self.core.workspace)
                .members
                .contains_key(&person)
    }

    /// The certificates a replica built from a join answer needs beside this
    /// peer's governance: every certificate this peer holds that the
    /// governance does not carry on its own ([`Self::governance_certifies`]),
    /// and always those of `kept`, the device the answer is for and the host
    /// that answers, and this peer's own device's, which a replica
    /// holds before any governance arrives. In a workspace of hundreds the
    /// roster repeated every member's certificate the governance after it
    /// carries.
    #[must_use]
    pub fn roster_beside_governance(&self, kept: &[[u8; 32]], now: SystemTime) -> Vec<DeviceCert> {
        self.core
            .certificates
            .values()
            .map(AsRef::as_ref)
            .filter(|cert| {
                kept.contains(&cert.device_public_key)
                    || cert.device_public_key == self.core.origin
                    || !self.governance_certifies(cert, now)
            })
            .cloned()
            .collect()
    }

    /// Whether `other` holds everything authorization reads from this
    /// replica as this one does: its governance, the certificates and
    /// revocations it holds and the receipts its governance is checked
    /// against. Its app records are not part of it. Copies are compared, not
    /// contents, where a change detaches the copy: two that share it are
    /// the same.
    pub(crate) fn same_policy(&self, other: &Self) -> bool {
        let (ours, theirs) = (&self.core, &other.core);
        let governance = match (&ours.workspace_doc, &theirs.workspace_doc) {
            (None, None) => true,
            (Some(ours), Some(theirs)) => {
                crate::cached_document::CachedDocument::same_state(ours, theirs)
            }
            _ => false,
        };
        governance
            && ours.workspace == theirs.workspace
            && ours.owner == theirs.owner
            && ours.origin == theirs.origin
            && ours.receipts == theirs.receipts
            && (crate::shared::Shared::ptr_eq(&ours.certificates, &theirs.certificates)
                || ours
                    .certificates
                    .iter()
                    .map(|(key, cert)| (key, cert.as_ref()))
                    .eq(theirs
                        .certificates
                        .iter()
                        .map(|(key, cert)| (key, cert.as_ref()))))
            && ours
                .placed_devices
                .iter()
                .map(|(key, cert)| (key, cert.as_ref()))
                .eq(theirs
                    .placed_devices
                    .iter()
                    .map(|(key, cert)| (key, cert.as_ref())))
            && self.revocations() == other.revocations()
    }

    /// What `device` writes `app`'s `document` with: a member device's permissions, or, for a
    /// device placed for records, what its certificate gives it there ([`Self::placed_access`]),
    /// so a write it drafts itself is decided as every copy that takes it in decides it.
    ///
    /// # Errors
    /// As [`Self::permissions`], or as [`Self::placed_access`] for a placed device.
    pub(crate) fn write_access(
        &self,
        device: &[u8; 32],
        (app, document): (&str, &str),
        now: SystemTime,
    ) -> Result<MemberAccess, MembershipError> {
        if self.core.placed_devices.contains_key(device) {
            return self.placed_access(device, app, document, now);
        }
        self.permissions(*device, now)
    }

    pub fn revocations(&self) -> Vec<tilo_user_identity::RevocationEntry> {
        self.core.revocations_list()
    }
    /// Where this replica stands on each writer's line of each record: what a device replaying
    /// its history sends after. A record whose stored history was set aside stands nowhere, as one
    /// this replica lacks does, so its whole history is sent again ([`Self::quarantined`]).
    pub fn replay_floors(&self) -> Vec<(String, String, [u8; 32], u64)> {
        let mut rows = self
            .core
            .documents
            .iter()
            .filter(|(_, document)| document.quarantine.is_none())
            .flat_map(|(route, document)| {
                document
                    .channel
                    .last_seq_per_author
                    .iter()
                    .map(|(author, seq)| {
                        (
                            route.app.clone(),
                            route.record.clone(),
                            *author.as_bytes(),
                            *seq,
                        )
                    })
            })
            .collect::<Vec<_>>();
        rows.sort();
        rows
    }
    /// Where this replica stands on `author`'s line of `app`'s record `record`: its row of
    /// [`Self::replay_floors`], 0 where that names none.
    #[must_use]
    pub fn replay_floor(&self, app: &str, record: &str, author: &[u8; 32]) -> u64 {
        self.core
            .documents
            .get(&Route::of(app, record))
            .filter(|document| document.quarantine.is_none())
            .and_then(|document| {
                document
                    .channel
                    .last_seq_per_author
                    .get(&collab_types::Ed25519PublicKey::from_bytes(*author))
                    .copied()
            })
            .unwrap_or(0)
    }
    /// The person who owns the workspace: their root key.
    #[must_use]
    pub fn owner(&self) -> [u8; 32] {
        self.core.owner
    }
    /// The certificates of the owner's devices this replica knows.
    #[must_use]
    pub fn owner_certificates(&self) -> Vec<DeviceCert> {
        self.core
            .certificates
            .values()
            .filter(|cert| cert.user_public_key == self.core.owner)
            .map(|cert| cert.as_ref().clone())
            .collect()
    }
    /// The workspace this peer holds, named as its documents and the wire name
    /// it.
    #[must_use]
    pub fn workspace_id(&self) -> &str {
        &self.core.workspace
    }
    /// Whether the certificate the workspace holds for `source` has run out:
    /// the device is certified here, by a certificate past its expiry.
    #[must_use]
    pub fn certificate_expired(&self, source: &[u8; 32], now: SystemTime) -> bool {
        matches!(
            self.core.certificate_typed(source, now),
            Err(backend::CertificateLookupError::Validity(
                tilo_user_identity::DeviceCertError::Expired
            ))
        )
    }
    /// The access of the device `source` now: its person, the workspace's
    /// policy as admitted, the grants for its software, and whether it is held
    /// to the foreign-device bound or to a delegate's.
    ///
    /// # Errors
    /// Returns [`MembershipError`] saying why the device holds no authority
    /// here: an unknown, expired or revoked certificate, a device absent from
    /// governance, or a person who is no longer a member.
    pub fn permissions(
        &self,
        source: [u8; 32],
        now: SystemTime,
    ) -> Result<MemberAccess, MembershipError> {
        // The workspace document read here is the one the policy is decided
        // against, and the peer holds it for its whole life.
        let policy = self
            .core
            .workspace_doc
            .as_ref()
            .ok_or(MembershipError::RulesMissing)?
            .shared_policy(&self.core.workspace);
        Ok(access_of(policy, self.member_of(&source, now)?).granted(self.approved_keys(now)))
    }
    /// The access of the owner of this workspace, their own personal workspace, on `cert`: a
    /// key of theirs this replica holds no certificate for, whose certificate a call they signed
    /// carried, verified with that call. Their root certified it, as it certifies every device of
    /// theirs, and it is a plain device's: no agent's grant, no placed records, no stand-in.
    ///
    /// # Errors
    /// The key is not the owner's, not a plain device's, revoked here, or this is no person's
    /// own workspace.
    pub fn owner_key_access(
        &self,
        cert: &DeviceCert,
        now: SystemTime,
    ) -> Result<MemberAccess, MembershipError> {
        let owner = self.core.owner;
        let plain = cert.capabilities.agent.is_none()
            && cert.capabilities.records.is_none()
            && !cert.capabilities.stand_in;
        if cert.user_public_key != owner
            || !plain
            || self.core.workspace != tilo_action_policy::roles::person_workspace_id(&owner)
        {
            return Err(MembershipError::NoMembership);
        }
        if self.governance().revoked_key(&cert.device_public_key) {
            return Err(MembershipError::Revoked);
        }
        let policy = self
            .core
            .workspace_doc
            .as_ref()
            .ok_or(MembershipError::RulesMissing)?
            .shared_policy(&self.core.workspace);
        Ok(access_of(
            policy,
            (
                hex::encode(owner),
                backend::member::foreign(cert, &self.core.origin),
                None,
                cert.capabilities.workspace_name(),
            ),
        )
        .granted(self.approved_keys(now)))
    }
    /// The access of the device `source` under `policy`, the workspace's
    /// own: [`Self::permissions`]'s access, sharing the policy every
    /// member device's access holds.
    pub(crate) fn member_with(
        &self,
        source: [u8; 32],
        policy: std::sync::Arc<WorkspacePolicy>,
        approved: &[tilo_action_policy::Grant],
        now: SystemTime,
    ) -> Result<MemberAccess, MembershipError> {
        Ok(access_of(policy, self.member_of(&source, now)?).granted(approved.iter().cloned()))
    }
    /// Who the device `source` is at `now`, apart from the workspace's policy
    /// ([`MemberOf`]).
    fn member_of(&self, source: &[u8; 32], now: SystemTime) -> Result<MemberOf, MembershipError> {
        // A key its person revoked here is nobody's member: every read, write and action it
        // would make is refused, as the workspace's governance calls refuse it.
        if self.governance().revoked_key(source) {
            return Err(MembershipError::Revoked);
        }
        match backend::member::role(&self.core, source, now) {
            Ok((_, delegate)) => {
                // Whom the workspace knows this device as decides what it may do: its own row
                // or the address naming it among those keeping the workspace, not the
                // certificate the device carries now.
                let cert = match self.workspace_certificate(source) {
                    Some(cert) => cert,
                    None => self.certificate(source, now)?.clone(),
                };
                let person = hex::encode(cert.user_public_key);
                Ok((
                    person,
                    backend::member::foreign(&cert, &self.core.origin),
                    delegate,
                    cert.capabilities.workspace_name(),
                ))
            }
            Err(error) => Err(error),
        }
    }
    /// What `source` may do, for a write of its history: [`Self::permissions`]
    /// as if its person had not removed the device since. Asked only of a
    /// write the cut of the removal keeps ([`Self::written_as`]); it never
    /// says what the device may do now.
    fn permissions_in_history(
        &self,
        source: &[u8; 32],
        now: SystemTime,
    ) -> Result<MemberAccess, MembershipError> {
        let policy = self
            .core
            .workspace_doc
            .as_ref()
            .ok_or(MembershipError::RulesMissing)?
            .shared_policy(&self.core.workspace);
        let (_, delegate) = backend::member::role_in_history(&self.core, source, now)?;
        let cert = self
            .core
            .certificate_held(source, now)
            .map_err(MembershipError::from)?;
        Ok(access_of(
            policy,
            (
                hex::encode(cert.user_public_key),
                backend::member::foreign(cert, &self.core.origin),
                delegate,
                cert.capabilities.workspace_name(),
            ),
        )
        .granted(self.approved_keys(now)))
    }
    /// How `write`, a write to `document` of `app`, is decided at `now`: what
    /// its author may do, and whether the write is history of a device its
    /// person removed since. `None` while the
    /// removal is known here and its cut is not: nothing is decided about
    /// the write until then.
    ///
    /// Removing a device takes its future, not its person's past. A removed
    /// device's write is history when the cut of its removal keeps it
    /// ([`crate::removals`]): the workspace had taken it when the removal
    /// was recorded, and it is decided as its person's, as it was then.
    /// Every other write of a removed device is refused, whoever hands it
    /// over and whatever time it claims: its place in the document decides,
    /// never a clock.
    ///
    /// A member who takes their work back from a server takes the server's
    /// future for them in the same way. What the cut of their withdrawal
    /// keeps of the server's work is history, decided as that member's work
    /// as it was and answered with the form that keeps it
    /// ([`Self::withdrawal_keeping`]); every other write the server makes for
    /// them is refused.
    ///
    /// # Errors
    /// Why the author may not make the write, as [`Self::permissions`].
    pub(super) fn written_as(
        &self,
        app: &str,
        document: &str,
        write: &SignedOp,
        now: SystemTime,
    ) -> Result<Option<Written>, MembershipError> {
        let author = write.author.as_bytes();
        if self.core.placed_devices.contains_key(author) {
            return self
                .placed_access(author, app, document, now)
                .map(|member| Some((member, false)));
        }
        match self.permissions(*author, now) {
            Ok(member) => Ok(Some((member, false))),
            Err(MembershipError::Revoked) => {
                // The cut is read where it is kept: the governance this copy
                // holds now, whatever the write is judged by.
                let Some(workspace) = self.governance_held_now().map(|doc| &**doc) else {
                    return Err(MembershipError::Revoked);
                };
                // A compaction restates history under a number its author
                // used before, so its number says nothing: the cut names the
                // very compactions the workspace had taken.
                let compaction = if write.kind == collab_types::OpKind::Compaction {
                    Some(
                        self.write_id(app, document, write)
                            .ok_or(MembershipError::Revoked)?,
                    )
                } else {
                    None
                };
                // Cuts that do not read keep nothing: the device stays refused.
                match crate::removals::place(
                    workspace,
                    author,
                    (app, document),
                    write.seq,
                    compaction.as_ref(),
                ) {
                    Ok(crate::removals::Place::Before) => self
                        .permissions_in_history(author, now)
                        .map(|member| Some((member, true))),
                    Ok(crate::removals::Place::Unrecorded) => Ok(None),
                    Ok(crate::removals::Place::After) | Err(_) => Err(MembershipError::Revoked),
                }
            }
            Err(error) => Err(error),
        }
    }
    /// What `source`, a device placed for records of this workspace, may do
    /// writing or reading `document` of `app`: what its person may from a device that is not
    /// theirs ([`tilo_action_policy::Cap::FOREIGN_DEVICE`]: content, never the
    /// workspace's members or settings), when the record is one its
    /// certificate names, and nothing otherwise. Its certificate alone decides,
    /// on every device that keeps the workspace: no roster row lists it, and
    /// history names its person.
    ///
    /// # Errors
    /// The record is none its certificate names
    /// ([`MembershipError::OutsideItsRecords`]), its certificate has run out or
    /// is revoked, or its person is no member here.
    pub(super) fn placed_access(
        &self,
        source: &[u8; 32],
        app: &str,
        document: &str,
        now: SystemTime,
    ) -> Result<MemberAccess, MembershipError> {
        let placed = self
            .placed_device(source, now)
            .ok_or(MembershipError::UnknownDevice)??;
        if !placed
            .records
            .reaches(&neighbour_wire::app_document_group(app, document))
        {
            return Err(MembershipError::OutsideItsRecords);
        }
        let policy = self
            .core
            .workspace_doc
            .as_ref()
            .ok_or(MembershipError::RulesMissing)?
            .shared_policy(&self.core.workspace);
        Ok(access_of(
            policy,
            (
                hex::encode(placed.person),
                true,
                None,
                Some(self.core.workspace.clone()),
            ),
        ))
    }
    /// What the author of `write`, a write to `document` of `app`, may do, for
    /// whoever hands the write to an app: what its device may now, or, for a
    /// device its person removed since, what its person may when the cut of
    /// the removal keeps the write ([`Self::written_as`]).
    ///
    /// # Errors
    /// Why the author may not make the write, as [`Self::permissions`]; a
    /// removed device's write whose cut is not here yet is
    /// [`MembershipError::Revoked`] too.
    ///
    /// The write is one this copy took, judged by the governance it was
    /// written under ([`Self::judged_under`]).
    pub fn permissions_as_written(
        &self,
        app: &str,
        document: &str,
        write: &SignedOp,
        now: SystemTime,
    ) -> Result<MemberAccess, MembershipError> {
        let written = match self
            .judged_under(app, document, write, true)
            .map_err(|_| MembershipError::RulesMissing)?
        {
            Under::Now | Under::Unresolved(None) => self.written_as(app, document, write, now)?,
            Under::Past(judged) | Under::Unresolved(Some(judged)) => {
                judged.written_as(app, document, write, now)?
            }
            Under::Missing => return Err(MembershipError::RulesMissing),
        };
        written
            .map(|(member, _)| member)
            .ok_or(MembershipError::Revoked)
    }
    /// Whether the device that wrote a change is one of an administrator's
    /// ([`Self::administers_history`]): a known device of theirs now, or, for a
    /// change that is `history`, one they removed since.
    pub(super) fn wrote_as_administrator(&self, device: &[u8; 32], history: bool) -> bool {
        self.signed_by_administrator(device)
            || (history
                && self
                    .core
                    .certificates
                    .get(device)
                    .is_some_and(|cert| self.administers_history(&cert.user_public_key)))
    }
    /// The id the cut of a removal names `write`, a write to `document` of
    /// `app`, by: `None` when the write does not encode.
    pub(super) fn write_id(&self, app: &str, document: &str, write: &SignedOp) -> Option<[u8; 32]> {
        crate::admission::DocumentAdmission::from_op(&self.core.workspace, app, document, write)
            .ok()
            .map(|admitted| admitted.operation_id())
    }
    /// What this replica has taken of `device`, by route
    /// ([`crate::coverage::route_key`]): the number of its last write and its
    /// compactions in each document's history. What the cut of its removal
    /// holds.
    pub(super) fn taken_from(
        &self,
        device: &[u8; 32],
    ) -> std::collections::BTreeMap<String, crate::removals::Held> {
        let author = collab_types::Ed25519PublicKey::from_bytes(*device);
        self.core
            .documents
            .iter()
            .filter_map(|(route, document)| {
                let (app, document_id) = (&route.app, &route.record);
                let held = crate::removals::Held {
                    last: document
                        .channel
                        .last_seq_per_author
                        .get(&author)
                        .copied()
                        .unwrap_or(0),
                    compactions: document
                        .sealed
                        .iter()
                        .filter(|write| {
                            write.author == author && write.kind == collab_types::OpKind::Compaction
                        })
                        .filter_map(|write| self.write_id(app, document_id, &write))
                        .collect(),
                };
                (held != crate::removals::Held::default())
                    .then(|| (crate::coverage::route_key(app, document_id), held))
            })
            .collect()
    }
    /// What `device` reaches here when it was placed for records of this workspace
    /// ([`tilo_user_identity::DeviceCapabilities::records`]): `None` for any other
    /// device. The one admission both of the workspace's links ask, its state link and its
    /// actions link: the confinement is read from the certificate this copy verified, and the
    /// device is admitted while that certificate is valid and unrevoked, the host that issued
    /// it unrevoked, and the person it acts as a member here. It is in no roster and no list of
    /// the workspace's devices.
    ///
    /// # Errors
    /// Inside the `Some`: why the placed device reaches nothing now.
    pub fn placed_device(
        &self,
        device: &[u8; 32],
        now: SystemTime,
    ) -> Option<Result<PlacedDevice, MembershipError>> {
        if !self.core.placed_devices.contains_key(device) {
            return None;
        }
        let decided = || {
            let (cert, records) = self.core.placed_certificate(device, now)?;
            let policy = self
                .core
                .workspace_doc
                .as_ref()
                .ok_or(MembershipError::RulesMissing)?
                .workspace_policy(&self.core.workspace);
            backend::member::role_in(
                policy,
                &self.core.workspace,
                (&hex::encode(cert.user_public_key), device),
            )
            .ok_or(MembershipError::NoMembership)?;
            Ok(PlacedDevice {
                person: cert.user_public_key,
                records: records.clone(),
            })
        };
        Some(decided())
    }
    /// The certificate `device` proved itself with, when this replica knows it as a placed
    /// device ([`Self::placed_device`]): what a host decides its link by once it said hello,
    /// whether or not it is admitted now.
    #[must_use]
    pub fn placed_device_certificate(&self, device: &[u8; 32]) -> Option<DeviceCert> {
        self.core
            .placed_devices
            .get(device)
            .map(|verified| verified.as_ref().clone())
    }
    /// [`Self::permissions`] as the text refusal the workspace's own write paths
    /// report to the app that asked.
    pub(crate) fn membership(
        &self,
        device: [u8; 32],
        now: SystemTime,
    ) -> Result<MemberAccess, String> {
        self.permissions(device, now)
            .map_err(|error| error.to_string())
    }
    /// Whether the device `source` may run `action` of `resource` in `app`
    /// here now, an action its app declares as `need` (its kind, and the
    /// field of the resource it sits under, where its declaration names
    /// one): the workspace's per-action permission for whatever its actor is
    /// decides it at the node the app's own dispatch decides it at
    /// ([`tilo_actions::action_node`]), never the kind of member a device
    /// belongs to. That node names the resource's kind where the caller knows
    /// it (`resource_kind`), so an answer its person gave for the action
    /// reaches the call however it arrived: a verb its app declares under the
    /// `comments` is decided where comments are, and one of a resource of a
    /// kind is decided inside that kind.
    ///
    /// # Errors
    ///
    /// Why the device is no member of this workspace at all, as
    /// [`Self::permissions`].
    pub fn permits_app_action(
        &self,
        source: [u8; 32],
        (app, resource, action): (&str, &str, &str),
        need: &tilo_actions::ActionNeed,
        resource_kind: Option<&str>,
        now: SystemTime,
    ) -> Result<bool, MembershipError> {
        Ok(
            self.app_action_answer(source, (app, resource, action), need, resource_kind, now)?
                == tilo_action_policy::Answer::Allow,
        )
    }

    /// What the workspace's per-action permission answers `source` for `action` of `resource` in
    /// `app` here now ([`Self::permits_app_action`]): allowed, refused, or waiting for the
    /// person's answer, which a device call retries once it reaches this device.
    ///
    /// # Errors
    ///
    /// Why the device is no member of this workspace at all, as
    /// [`Self::permissions`].
    pub fn app_action_answer(
        &self,
        source: [u8; 32],
        (app, resource, action): (&str, &str, &str),
        need: &tilo_actions::ActionNeed,
        resource_kind: Option<&str>,
        now: SystemTime,
    ) -> Result<tilo_action_policy::Answer, MembershipError> {
        let member = self.permissions(source, now)?;
        let base = TreePath::workspace(&member.policy.workspace);
        let node = if let Some(kind) = resource_kind.filter(|kind| !kind.is_empty()) {
            tilo_actions::action_node(&base, app, kind, resource, need.field.as_deref(), action)
        } else {
            // An action whose kind this caller cannot name is decided at the
            // resource: a grant naming the kind alone is not it.
            let node = base.app(app).rest().resource(resource).rest();
            match need.field.as_deref() {
                Some(field) => node.field(field),
                None => node,
            }
            .action(action)
        };
        Ok(member.answer(&node, need.kind, &tilo_action_policy::Context::at_time(now)))
    }

    /// Whether this workspace's grants let `app` drive `device` now, for a call of `kind`
    /// ([`tilo_action_policy::roles::drives`]): what a call another device sends through an app
    /// to another app's action on `device` needs besides its own caller's grants.
    #[must_use]
    pub fn drives(
        &self,
        app: &str,
        device: &[u8; 32],
        kind: tilo_actions::ActionKind,
        now: SystemTime,
    ) -> bool {
        let Some(document) = self.core.workspace_doc.as_ref() else {
            return false;
        };
        let policy = document.shared_policy(&self.core.workspace);
        tilo_action_policy::roles::drives(
            &policy.grants,
            (policy.workspace.as_str(), app, device),
            Some(kind),
            &tilo_action_policy::Context::at_time(now),
        )
    }

    /// Whether the device `source` may open `resource` of `app` here now: read
    /// the record the work it would take is about.
    ///
    /// # Errors
    ///
    /// Why the device is no member of this workspace at all, as
    /// [`Self::permissions`].
    pub fn opens_app_record(
        &self,
        source: [u8; 32],
        app: &str,
        resource: &str,
        now: SystemTime,
    ) -> Result<bool, MembershipError> {
        let member = self.permissions(source, now)?;
        let node = TreePath::workspace(&member.policy.workspace)
            .app(app)
            .rest()
            .resource(resource);
        Ok(member.allows(&node, ActionKind::Read, now))
    }

    /// Whether the device `source` reads every key the workspace admitted: its policy lets it
    /// revoke the workspace's grants, which it does not do blind.
    ///
    /// # Errors
    ///
    /// Why the device is no member of this workspace at all, as [`Self::permissions`].
    pub fn reads_every_key(
        &self,
        source: [u8; 32],
        now: SystemTime,
    ) -> Result<bool, MembershipError> {
        use tilo_action_policy::roles::{GOVERNANCE_KIND, governance, governance_action};
        let member = self.permissions(source, now)?;
        let node = governance_action(&member.policy.workspace, governance::REVOKE);
        Ok(member.allows(&node, GOVERNANCE_KIND, now))
    }
    /// The app surface this peer names in the changes it signs for `app`'s
    /// records, if it names one.
    #[must_use]
    pub fn signed_surface(&self, app: &str) -> Option<[u8; 32]> {
        self.app_surfaces.0.as_ref().and_then(|of| of(app))
    }
    /// Make this peer a workspace host's copy of its workspace: the changes it makes
    /// from now on go under the host's own actor ([`workspace_host_actor`]).
    pub fn write_as_workspace_host(&mut self) {
        self.workspace_host = true;
    }
    /// Tell this copy which device it is the copy of: what it writes against
    /// a base that replaced its history is carried onto the base
    /// ([`Self::receive_from`]).
    pub fn write_as_device(&mut self, device: [u8; 32]) {
        self.own_device = Some(device);
    }

    /// Make this copy `device`'s own member copy, whatever copy it was before: what it writes
    /// goes under that device's actor ([`workspace_device_actor`]), as a device that keeps no
    /// workspace writes. A host's copy, handed to another device to write on, is not that
    /// device's.
    pub fn write_as_member(&mut self, device: [u8; 32]) {
        self.workspace_host = false;
        self.write_as_device(device);
    }

    /// This copy as `device`'s own member copy ([`Self::write_as_member`]).
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn as_member_of(mut self, device: [u8; 32]) -> Self {
        self.write_as_member(device);
        self
    }

    /// Hold the key of the device whose copy this is ([`Self::write_as_device`]): what signs the
    /// workspace changes this copy writes itself. No app reads it: every change stays the
    /// device's, under the actor it was written as.
    ///
    /// # Errors
    /// `signer` is not the key of the device this copy writes as.
    pub fn hold_device_signer(
        &mut self,
        signer: std::sync::Arc<dyn DeviceSigner>,
    ) -> Result<(), String> {
        if self.own_device != Some(signer.device_public_key()) {
            return Err("a peer signs only as the device whose copy it is".into());
        }
        self.signer = Some(signer);
        Ok(())
    }

    /// The key of the device whose copy this is, when it is held here.
    pub(crate) fn device_signer(&self) -> Option<std::sync::Arc<dyn DeviceSigner>> {
        self.signer.clone()
    }

    /// The Automerge actor this peer makes the workspace changes `key` signs
    /// under: the device key for a replica, [`workspace_host_actor`] for a workspace
    /// host's copy.
    pub(crate) fn workspace_actor_of(&self, key: &dyn DeviceSigner) -> automerge::ActorId {
        self.workspace_actor_for(&key.device_public_key())
    }

    /// [`Self::workspace_actor_of`] by the signing device's public key: the device's actor of
    /// the workspace's generation, so no generation gives out numbers another one gave.
    #[must_use]
    pub fn workspace_actor_for(&self, device: &[u8; 32]) -> automerge::ActorId {
        let generation = self
            .core
            .workspace_doc
            .as_deref()
            .map_or(0, crate::workspace::base::generation);
        self.workspace_actor_in(device, generation)
    }

    /// The actor this copy makes the workspace changes a device signs under, in the workspace's
    /// `generation`: [`workspace_host_actor_at`] for a workspace host's copy,
    /// [`workspace_device_actor_at`] for a member copy's.
    #[must_use]
    pub fn workspace_actor_in(&self, device: &[u8; 32], generation: u64) -> automerge::ActorId {
        if self.workspace_host && self.own_device.is_none_or(|own| own == *device) {
            crate::workspace_host_actor_at(device, generation)
        } else {
            crate::workspace_device_actor_at(device, generation)
        }
    }

    /// The admitted workspace's security basis
    /// ([`workspace::basis::security_basis`]) under this replica's
    /// revocations, reading the identity rows its governance state decoded
    /// once, and worked out once for that state: every copy of this replica
    /// that holds the same governance answers with it. `None` while no
    /// workspace is admitted.
    pub fn security_basis(&self) -> Option<Result<[u8; 32], workspace::basis::BasisError>> {
        let doc = self.core.workspace_doc.as_ref()?;
        Some(doc.security_basis(&self.revocations()))
    }

    /// Committed, admitted workspace only. Callers cannot mutate the admission owner.
    pub fn admitted_workspace(&self) -> Option<&AutoCommit> {
        self.core.workspace_doc.as_deref()
    }

    /// Read permission for an exact canonical document using the same actor and
    /// resource vocabulary as document mutation admission.
    pub fn check_document_read(
        &self,
        device: [u8; 32],
        app: &str,
        document: &str,
        now: SystemTime,
    ) -> Result<(), String> {
        let member = self.read_access(device, app, document, now)?;
        if self.reads_document_as(&member, (app, document), now) {
            Ok(())
        } else {
            Err(format!("document read forbidden: {app}/{document}"))
        }
    }

    /// Whether `member` reads `document` of `app` now: what the policy allows, except for one
    /// person's own record of a kind no declaration names, which has no reader.
    pub(super) fn reads_document_as(
        &self,
        member: &MemberAccess,
        (app, document): (&str, &str),
        now: SystemTime,
    ) -> bool {
        !collab_types::is_person_record(document)
            && self.check_read_as(member, (app, document), now).is_ok()
    }

    /// The access the device `device` reads `document` of `app` under now: a member device's own,
    /// or, for a device confined to some records, its certificate's, which reaches those records
    /// alone and reads as its person does from a device that is not theirs.
    ///
    /// What the access then allows at a node below the record is its policy's to decide
    /// ([`MemberAccess::allows`]): this answers who reads, and which records they reach.
    ///
    /// # Errors
    /// Why the device reads nothing here: a certificate the workspace knows no member by, or a
    /// record outside a confined device's.
    pub fn read_access(
        &self,
        device: [u8; 32],
        app: &str,
        document: &str,
        now: SystemTime,
    ) -> Result<MemberAccess, String> {
        // A device confined to one record reads that record alone, as its person may: its
        // certificate decides, as it does what it writes.
        if self.core.placed_devices.contains_key(&device) {
            self.placed_access(&device, app, document, now)
                .map_err(|error| error.to_string())
        } else {
            self.membership(device, now)
        }
    }

    pub(super) fn check_read_as(
        &self,
        member: &MemberAccess,
        (app, document): (&str, &str),
        now: SystemTime,
    ) -> Result<(), String> {
        if backend::access::document_read(
            &member.authority(),
            &self.core.workspace,
            (app, document),
            now,
        ) {
            Ok(())
        } else {
            Err(format!("document read forbidden: {app}/{document}"))
        }
    }

    /// Whether `(app, document)` lies outside what this replica's own device's person reads: a
    /// member given some of the workspace reads that part alone, and a device whose person the
    /// workspace gives no role reads nothing, so neither keeps another record's changes, whatever
    /// a sender offers. A device the workspace names a keeper or a store of it keeps it whole, a
    /// device placed for some of its records reaches those its certificate names, and one whose
    /// person holds the whole workspace reads all of it.
    pub(super) fn outside_own_part(&self, (app, document): (&str, &str), now: SystemTime) -> bool {
        if self.core.workspace_doc.is_none() {
            return false;
        }
        // The device whose copy this is, once its own program said so: a replica no device of
        // its own runs reads nothing and keeps nothing by that.
        let Some(device) = self.own_device else {
            return false;
        };
        // A device the workspace names among those keeping or storing it holds the workspace
        // whole by that name: it is no person's device here, and retains what it is sent.
        if self.governance().holder_role(&device).is_some() {
            return false;
        }
        // A device placed for some of the workspace's records reaches those, and what its
        // certificate names decides it ([`Self::placed_access`]): no person's part narrows it.
        if self.core.placed_devices.contains_key(&device) {
            return false;
        }
        // A device this copy does not list yet — a page whose entry is in flight — keeps what it
        // is sent: its own row is among the changes arriving, and a device that drops what it is
        // offered before that row lands never reads again.
        if self.core.certificates.get(&device).is_none() {
            return false;
        }
        tilo_failure::ignored!(
            "the workspace lists the device's own person no role, so no part of the record is \
             theirs to read or to keep",
            !self
                .permissions(device, now)
                .is_ok_and(|member| self.check_read_as(&member, (app, document), now).is_ok())
        )
    }

    /// Whether `member` holds the keys of `document` of `app`: it reads the
    /// document, or may act on some part of it, which it cannot do without
    /// the content the keys seal.
    fn holds_document_keys_as(
        &self,
        member: &MemberAccess,
        (app, document): (&str, &str),
        now: SystemTime,
    ) -> bool {
        // One person's record of a kind no declaration names has no device keeping its keys: its
        // id names no readers, so no role, owner or grant is given them.
        if collab_types::is_person_record(document) {
            return false;
        }
        if self.check_read_as(member, (app, document), now).is_ok() {
            return true;
        }
        let root = collab_types::document_access_target(app, document).unwrap_or(document);
        if collab_types::is_unread_record(app, root) {
            return false;
        }
        // A sealed record is kept under keys of its own: a member a rule refuses to read is
        // given none of them, whatever it may otherwise act on there.
        if collab_types::sealed_kind(app, root).is_some() {
            return false;
        }
        let kind = self
            .core
            .documents
            .get(&Route {
                app: app.into(),
                record: root.into(),
            })
            .and_then(|held| super::resource_type(&*held.doc));
        backend::access::document_reached(
            &member.authority(),
            &self.core.workspace,
            (app, document),
            kind.as_deref(),
            now,
        )
    }

    /// Certified key holders whose current authority allows reading this
    /// document. Store-only devices never receive content keys. A call's media
    /// keys ([`collab_types::calls::media_document`]) go only to the devices
    /// of the people the call's rule admits now.
    pub fn document_key_holders(
        &self,
        app: &str,
        document: &str,
        now: SystemTime,
    ) -> Result<BTreeSet<[u8; 32]>, String> {
        let devices: Vec<_> = self.governance().key_holders(now)?.into_iter().collect();
        let mut holders: BTreeSet<[u8; 32]> = self
            .governance()
            .access_of(&devices, now)?
            .into_iter()
            .filter_map(|(device, member)| {
                self.holds_document_keys_as(&member, (app, document), now)
                    .then_some(device)
            })
            .collect();
        if app == collab_types::scope::MEDIA_APP
            && let Some((tag, generation)) = collab_types::calls::parse_media_document(document)
        {
            let (rules, persons) = self.governance().call_gate(now)?;
            let rule = rules
                .into_iter()
                .find(|(channel, _)| collab_types::calls::tag(channel) == tag)
                .map(|(_, rule)| rule)
                .unwrap_or_default();
            // Only the rule's current generation has holders. Nobody takes keys of one it has
            // not reached, which a change leaving them out would then seal under; and nobody is
            // added to one it moved past, so a person let back in is never handed the keys of
            // what was said while they were left out.
            if generation != rule.generation {
                return Ok(BTreeSet::new());
            }
            // No device holds them by role: whichever device the rule admits needs them first
            // founds the group.
            holders.retain(|device| rule.may(persons.get(device).map(String::as_str)).any());
        }
        Ok(holders)
    }

    /// Devices allowed by both workspace policy and the document's declared readers.
    pub fn document_key_holders_read_by(
        &self,
        (app, document): (&str, &str),
        named: Option<&str>,
        now: SystemTime,
    ) -> Result<BTreeSet<[u8; 32]>, String> {
        let mut devices = self.document_key_holders(app, document, now)?;
        if let Some(named) = named {
            let Some(named) = collab_types::Readers::parse(named).and_then(|set| set.named())
            else {
                return Err("invalid named readers".into());
            };
            let allowed = self.governance().reader_key_holders(&named, now)?;
            devices.retain(|device| allowed.contains(device));
        }
        Ok(devices)
    }

    /// Whether sealing with the workspace key would give this document to a
    /// device whose read access is restricted.
    pub fn requires_document_keys(
        &self,
        app: &str,
        document: &str,
        now: SystemTime,
    ) -> Result<bool, String> {
        self.document_keys_basis(now).requires(app, document)
    }

    /// What deciding [`Self::requires_document_keys`] of many documents at `now`
    /// reads once for all of them: who holds the workspace's keys and what each
    /// may do. Asked document by document, a device holding a workspace of
    /// hundreds re-derived every key holder's access for each record it opened.
    #[must_use]
    pub fn document_keys_basis(&self, now: SystemTime) -> DocumentKeysBasis<'_> {
        DocumentKeysBasis {
            peer: self,
            now,
            holders: std::cell::OnceCell::new(),
        }
    }

    /// Validate the group bound into the signed encryption metadata. A
    /// historical write may still use the original workspace key.
    pub(super) fn check_document_key_scope(
        &self,
        (app, document): (&str, &str),
        readers: Option<&str>,
        encryption: Option<collab_types::EncryptionMetadata>,
        now: SystemTime,
        historical: bool,
    ) -> Result<(), String> {
        if let Some(collab_types::EncryptionMetadata {
            scheme: collab_types::EncryptionScheme::DocumentContentKey { group, .. },
            ..
        }) = encryption
        {
            let workspace = collab_types::WorkspaceId::parse(&self.core.workspace)
                .ok_or("invalid workspace for a document key group")?;
            let scope = neighbour_wire::KeyScope::document(workspace, app, document, readers)
                .ok_or("readers do not match the document")?;
            return (group == scope.group())
                .then_some(())
                .ok_or_else(|| "the encryption group belongs to another document".to_owned());
        }
        if neighbour_wire::KeyScope::has_named_readers(document) || readers.is_some() {
            let workspace = collab_types::WorkspaceId::parse(&self.core.workspace)
                .ok_or("invalid workspace for a reader set")?;
            neighbour_wire::KeyScope::document(workspace, app, document, readers)
                .ok_or("readers do not match the document")?;
            if encryption.is_none() {
                return Err("a named reader set requires encryption".into());
            }
        }
        if !historical
            && self.has_governance()
            && self.requires_document_keys(app, document, now)?
        {
            return Err("this document requires its own encryption group".into());
        }
        Ok(())
    }
    pub fn has_governance(&self) -> bool {
        self.core.workspace_doc.is_some()
    }
    /// An encrypted record a replica without exact admission evidence could
    /// only mark, not keep. A replica with exact admissions keeps every sealed write, as its
    /// ciphertext or, as the key holder, as the plaintext it verified.
    pub fn incomplete_reason(&self) -> Option<String> {
        (!self.core.exact_selected
            && self
                .core
                .documents
                .values()
                .any(|entry| entry.encryption_required))
        .then(|| {
            "incomplete: authenticated persisted MLS group required; plaintext downgrade forbidden"
                .into()
        })
    }
    pub(super) fn certificate(
        &self,
        source: &[u8; 32],
        now: SystemTime,
    ) -> Result<&DeviceCert, MembershipError> {
        self.core.certificate_typed(source, now).map_err(Into::into)
    }

    /// `source`'s role in the workspace now, capped for a delegate's device.
    ///
    /// # Errors
    /// Why `source` holds no role here, as [`Self::permissions`].
    pub fn role(&self, source: &[u8; 32], now: SystemTime) -> Result<Role, MembershipError> {
        backend::member::role(&self.core, source, now).map(|(role, _)| role)
    }

    /// Whether the change this copy last took in, written here or arriving, was refused for
    /// giving someone else a place or a grant in a person's own workspace: what its writer is told
    /// in their own words, an invitation to a shared workspace instead.
    #[must_use]
    pub const fn refused_as_own(&self) -> bool {
        self.refused_as_own
    }

    /// What the keys their people approved for this workspace, and the agent
    /// devices they delegated, may do at
    /// `now`, as grants naming each key's agent
    /// ([`collab_types::workspace_grant::key_agent_id`]): what an agent of its
    /// person may ([`tilo_member_types::Acting::handed_preset`]). A key is
    /// approved where the workspace holds its certificate, which its person's
    /// root signed, live, as an agent's grant reaching this workspace, and
    /// lists no end of its grant: no revocation, and no expiry reached. That
    /// certificate is the grant its person signed when they approved the key,
    /// so whoever carries the key's calls out and signs what they change
    /// decides nothing about it: every device that holds the workspace reads
    /// the same grants, and the person and the signer still bound the agent.
    pub(crate) fn approved_keys(&self, now: SystemTime) -> Vec<tilo_action_policy::Grant> {
        let approved_devices = self.core.approving_devices();
        let workspace = &self.core.workspace;
        let now_ms = now_ns(now) / 1_000_000;
        let workspace_doc = self.core.workspace_doc.as_ref();
        // The workspace lists the grant once a server admitted the key to it;
        // its person revoking it there, or its expiry passing, ends it,
        // whatever its certificate says. So it ends the grants below, both the
        // one its certificate names and the one its delegation does.
        let ended = |device: &[u8; 32]| {
            workspace_doc.is_some_and(|doc| {
                super::workspace_grants::ended_key_in(doc, device, now_ms).is_some()
            })
        };
        let mut grants = Vec::new();
        for device in approved_devices.iter() {
            if ended(device) {
                continue;
            }
            // The key's certificate, where its person's root signed it as an agent reaching this
            // workspace: the grant its calls act as ([`collab_types::workspace_grant::key_agent_id`]).
            if let Ok(cert) = self.certificate(device, now)
                && cert
                    .capabilities
                    .agent
                    .as_ref()
                    .is_some_and(|scope| scope.reaches(workspace))
            {
                grants.extend(
                    tilo_member_types::Acting::handed_agent(
                        collab_types::workspace_grant::key_agent_id(device),
                        hex::encode(cert.user_public_key),
                    )
                    .handed_preset(workspace),
                );
            }
            // The agent its person delegated, with the delegation their root signed, which the
            // workspace holds the same way. An agent its certificate names by id acts as that
            // id, never as the id its key has, and needs its grants under it.
            if let Ok((_, Some(delegate))) = backend::member::role(&self.core, device, now)
                && delegate
                    .actor
                    .member_id()
                    .is_some_and(|member| member.agent_id().is_some())
            {
                grants.extend(delegate.grants);
            }
        }
        // One path per live key: a key its certificate and its delegation name the same way
        // contributes its grants once.
        let mut seen = std::collections::HashSet::new();
        grants.retain(|grant| seen.insert(grant.clone()));
        grants
    }

    /// The heads of the workspace's governance as this peer holds it: what a
    /// write it drafts or admits says it was written under
    /// ([`SignedOp::governance`]).
    ///
    /// # Errors
    /// This peer holds no governance of the workspace, so no write of it can
    /// say what it was decided under.
    pub(crate) fn governance_heads(&self) -> Result<Vec<[u8; 32]>, String> {
        let doc = self
            .core
            .workspace_doc
            .as_ref()
            .ok_or("the workspace's governance is not here to write under")?;
        Ok(automerge::transaction::Transactable::base_heads(&**doc)
            .into_iter()
            .map(|head| head.0)
            .collect())
    }

    /// The authority of `source` for the change `envelope` makes on `record`
    /// of `app_id`, judged by the governance it was written under
    /// ([`Self::judged_under`]): refused when that governance does not grant
    /// it, held while what it is decided against is not here: that
    /// governance, its app surface, or the cut of its author's removal
    /// ([`Self::written_as`]). `retained` for a change a holder hands on from
    /// what it kept.
    pub(super) fn authorize_document(
        &self,
        source: &[u8; 32],
        app_id: &str,
        record: &str,
        envelope: &SignedOp,
        authorization_time: SystemTime,
        retained: bool,
    ) -> Result<Authorized, AuthorizeRefusal> {
        self.authorize_document_as(
            source,
            app_id,
            record,
            envelope,
            (envelope, None),
            authorization_time,
            Reading {
                retained,
                applied: false,
                in_log: false,
                base: None,
                carried: Carried::AsItsOp,
            },
        )
    }

    /// [`Self::authorize_document`] for `envelope`, a sealed write whose
    /// plaintext this device opened as `changes`: the write's identity, the
    /// governance heads it names and its author's authority are `envelope`'s,
    /// and what its changes say of who made them, the invocation a caller
    /// signed included, is `changes`'. A write too large for one op is
    /// decided by the changes it opened to (`opened`), which `changes` then
    /// does not carry. `applied` for a write this device already applied or
    /// admitted, whose surface was decided then.
    pub(super) fn authorize_document_as(
        &self,
        source: &[u8; 32],
        app_id: &str,
        record: &str,
        envelope: &SignedOp,
        changes: (&SignedOp, Option<&[automerge::Change]>),
        authorization_time: SystemTime,
        reading: Reading<'_>,
    ) -> Result<Authorized, AuthorizeRefusal> {
        let decided = self.authorized_as(
            source,
            app_id,
            record,
            envelope,
            changes,
            authorization_time,
            reading,
        );
        // A change is told refused once it is: a refusal under the governance it names that a
        // later one may decide otherwise is a wait, and a write read again was told before.
        if let Err(AuthorizeRefusal::Rules(refusal, _)) = &decided
            && !reading.in_log
        {
            tracing::warn!(
                route = ?Route {
                    app: app_id.into(),
                    record: record.into(),
                },
                signer = %hex::encode(source),
                invokers = ?named_invokers(envelope),
                %refusal,
                "a change was refused"
            );
        }
        decided
    }

    /// [`Self::authorize_document_as`], untold.
    fn authorized_as(
        &self,
        source: &[u8; 32],
        app_id: &str,
        record: &str,
        envelope: &SignedOp,
        changes: (&SignedOp, Option<&[automerge::Change]>),
        authorization_time: SystemTime,
        reading: Reading<'_>,
    ) -> Result<Authorized, AuthorizeRefusal> {
        if envelope.author.as_bytes() != source {
            return Err(AuthorizeRefusal::Denied(crate::AdmissionError::forbidden(
                "the change is not its sender's own",
            )));
        }
        let decided = match self
            .judged_under(app_id, record, envelope, reading.retained)
            .map_err(|error| AuthorizeRefusal::Denied(crate::AdmissionError::malformed(error)))?
        {
            Under::Missing => return Ok(Authorized::Hold(crate::MissingPrerequisite::Rules)),
            Under::Now => self.decide_written(
                source,
                app_id,
                record,
                envelope,
                changes,
                authorization_time,
                reading,
            )?,
            Under::Past(judged) => judged.decide_written(
                source,
                app_id,
                record,
                envelope,
                changes,
                authorization_time,
                reading,
            )?,
            // The governance it names may be on its way: what this copy holds
            // refusing it, it waits for that.
            Under::Unresolved(judged) => {
                match judged.as_deref().unwrap_or(self).decide_written(
                    source,
                    app_id,
                    record,
                    envelope,
                    changes,
                    authorization_time,
                    reading,
                ) {
                    Ok(decided) => decided,
                    Err(_) => {
                        return Ok(Authorized::Hold(crate::MissingPrerequisite::Rules));
                    }
                }
            }
        };
        Ok(decided)
    }

    /// How a change of `app`'s records naming `surface` is decided, as the workspace this peer
    /// judges by runs the app: under the surface it names when that is the one the workspace
    /// runs, or the app never ran a version; under it and the running one together when it is
    /// one the workspace ran before; and set aside otherwise. This is the one place a surface the
    /// workspace has not run is decided, and it never refuses: a change set aside is decided
    /// again once the workspace runs more, so a copy that has not seen a version yet keeps out
    /// nothing a copy that has takes in.
    pub(crate) fn surface_gate(&self, app: &str, surface: Option<[u8; 32]>) -> SurfaceGate {
        surface_gate(surface, self.running_surface(app), || {
            let apps = self.apps();
            apps.ran(app)
                .iter()
                .filter_map(crate::workspace_membership::AppRelease::surface_hash)
                .collect()
        })
    }

    /// Whether a change of `app_id` the policy refused waits for the apps instead
    /// ([`sets_aside_refused`]): `own_refused` when the app itself was refused its own records.
    fn refusal_waits(&self, app_id: &str, envelope: &SignedOp, own_refused: bool) -> bool {
        envelope.kind == collab_types::OpKind::Change
            && sets_aside_refused(
                own_refused,
                self.governance().app_version(app_id).is_some(),
                || self.ran_app(app_id),
            )
    }

    /// [`Self::surface_gate`] for a change; anything else is decided as it stands.
    fn change_gate(&self, app_id: &str, envelope: &SignedOp) -> SurfaceGate {
        if envelope.kind == collab_types::OpKind::Change {
            self.surface_gate(app_id, envelope.surface)
        } else {
            SurfaceGate::Decide
        }
    }

    /// Whether this device already applied or admitted `envelope`: its changes are in the record
    /// it holds, or its admission index names it. Such a write was decided when it was taken in;
    /// reading it again keeps the surface it was read under and decides the rest as now.
    pub(super) fn applied_or_admitted(
        &self,
        (app_id, record): (&str, &str),
        envelope: &SignedOp,
        mutation: &collab_types::DocumentMutation,
    ) -> bool {
        let hashes: Vec<_> = match mutation {
            collab_types::DocumentMutation::Incremental(bytes) => {
                tilo_automerge_isolate::change_hashes(bytes).unwrap_or_default()
            }
            // A whole record stands for every change it holds: a checkpoint this device took in
            // first among them.
            collab_types::DocumentMutation::Snapshot(bytes) => tilo_failure::ignored!(
                "a snapshot that does not load stands for no change of the record",
                AutoCommit::load(bytes)
            )
            .map(|mut document| {
                document
                    .get_changes(&[])
                    .iter()
                    .map(automerge::Change::hash)
                    .collect()
            })
            .unwrap_or_default(),
        };
        if hashes.is_empty() {
            return false;
        }
        let admitted = crate::admission::AdmissionKey {
            workspace: self.core.workspace.clone(),
            app: app_id.to_owned(),
            record: record.to_owned(),
            author: *envelope.author.as_bytes(),
            sequence: envelope.seq,
        };
        let document = self.core.documents.get(&Route {
            app: app_id.into(),
            record: record.into(),
        });
        // A write a checkpoint this device took in stands in for is covered by that checkpoint's
        // mark on its author.
        let covered = document.is_some_and(|document| {
            document
                .covered
                .get(&hex::encode(envelope.author.as_bytes()))
                .is_some_and(|floor| *floor >= envelope.seq)
        });
        covered
            || self.core.exact_admissions.get(&admitted).is_some()
            || document.is_some_and(|document| {
                hashes
                    .iter()
                    .all(|hash| automerge::ReadDoc::has_change(&*document.doc, hash))
            })
    }

    /// [`Self::authorize_document`] by the governance this peer holds.
    #[expect(
        clippy::too_many_lines,
        reason = "one decision, from the writer's standing to the surface it names"
    )]
    fn decide_written(
        &self,
        source: &[u8; 32],
        app_id: &str,
        record: &str,
        envelope: &SignedOp,
        (changes, opened): (&SignedOp, Option<&[automerge::Change]>),
        authorization_time: SystemTime,
        reading: Reading<'_>,
    ) -> Result<Authorized, AuthorizeRefusal> {
        let written = self
            .written_as(app_id, record, envelope, authorization_time)
            .map_err(|error| AuthorizeRefusal::Denied(error.into()))?;
        let Some((member, history)) = written else {
            return Ok(Authorized::Hold(crate::MissingPrerequisite::RemovalCut));
        };
        // A change is decided under the surface it names ([`Self::surface_gate`]); a write this
        // device already applied was decided then, and keeps the surface it was taken under.
        let gate = if reading.applied {
            SurfaceGate::Decide
        } else {
            self.change_gate(app_id, envelope)
        };
        if gate == SurfaceGate::SetAside {
            return Ok(Authorized::Hold(crate::MissingPrerequisite::AppSurface));
        }
        let route = Route {
            app: app_id.into(),
            record: record.into(),
        };
        // The document as this peer holds it, read only when changes are
        // decided against app surfaces: which of the app's resources it is,
        // and which units a change writes.
        // An opened write of a sealed record is read over the record opened so far, never over
        // the copy this peer keeps of it, which holds none of its writes.
        let read_over = reading.base.or_else(|| {
            self.core
                .documents
                .get(&route)
                .map(|document| &*document.doc)
        });
        let enforced = self.surfaces.enforced();
        let document = enforced.then_some(read_over).flatten();
        let kind = document.and_then(resource_type);
        let pinned = document.and_then(document_surface);
        // A change is read over the record as this peer holds it: what it wrote is mapped by the
        // kind's own units, never by an index the record keeps or one a change brings. A doc
        // this peer does not hold yet is read over an empty one: its first changes found it.
        let held = match document {
            Some(_) if opened.is_none() && changes.encryption.is_some() => None,
            Some(document) => Some(document.clone()),
            None => enforced.then(AutoCommit::new),
        };
        let cx = tilo_action_policy::Context::at_time(authorization_time);
        // A change a host made for a caller on another device proves who asked
        // with the invocation the caller signed.
        let caller = self.recorded_caller(
            app_id,
            record,
            source,
            (changes, opened),
            &member,
            authorization_time,
        )?;
        // What the caller was refused, when the author was granted the claim
        // but the caller was not: the node and kind the claim was decided at,
        // as the one builder of decision nodes names them.
        let caller_refused = std::cell::RefCell::new(None);
        // Whether the app itself was refused the right to its own records.
        let own_refused = std::cell::Cell::new(false);
        // Whom an automation's run is decided as; its changes were bound to the saved steps as
        // their calls were read ([`Self::recorded_caller`]).
        let owner_of = |invoker: &tilo_member_types::Acting| {
            self.shortcut_run(invoker, (source, &member), authorization_time)
                .ok()
                .map(|(owner, _)| owner)
        };
        let allows = allowing(caller.as_ref(), &member, &owner_of, &cx, &caller_refused);
        let allows = noting_own_refusal(allows, app_id, &own_refused);
        // A write of a history one of the person's devices imported: what it made naming no one
        // is the person's, as the import step said.
        let imported = self
            .governance()
            .imported_invoker(source, app_id, record, envelope.seq);
        // A device that administers the workspace's history checkpoints its records: the owner,
        // who is kept from nothing, or an administrator the policy keeps from no file, whose
        // record would otherwise carry that file in.
        let checkpoints = member.acting.person_id().is_some_and(|person| {
            person == hex::encode(self.core.owner)
                || self.core.workspace_doc.as_ref().is_some_and(|doc| {
                    let policy = doc.workspace_policy(&self.core.workspace);
                    policy.is_administrator(person) && !self.kept_from_a_file(policy, &allows)
                })
        });
        let sent_whole = reading.carried == Carried::Whole
            || matches!(
                collab_types::DocumentMutation::decode(&changes.payload),
                Ok(collab_types::DocumentMutation::Snapshot(_))
            );
        // Such a device's record sent whole in the clear is that checkpoint of the record, the
        // owner's write of it as it stands, and is decided as itself, never change by change at
        // the grants of the moment. Sealed, it is read as its changes. Either way only such a
        // sender re-addresses content: a stamp saying so is the writer's word, and an import
        // step in the governance is too, since any member's device signs one of its own.
        let sent = if !sent_whole {
            collab_admission::Whole::Pieces
        } else if checkpoints && envelope.encryption.is_none() {
            collab_admission::Whole::Checkpoint
        } else {
            collab_admission::Whole::Read {
                readdresses: checkpoints,
            }
        };
        // A change a holder hands on from its store was admitted when it was made: one that
        // names no kind of the records it writes keeps the verdict it got then.
        let decide = if reading.applied && reading.base.is_none() {
            collab_admission::receipt::decide_op_rechecked
        } else if reading.retained {
            collab_admission::decide_op_replayed
        } else {
            collab_admission::receipt::decide_opened_checked
        };
        // The invocations the changes keep, and the calls a host made them for, are checked above
        // as they are read: this decides their grants and units, once.
        let written = collab_types::WrittenDocument {
            workspace: &self.core.workspace,
            app: app_id,
            document: record,
        };
        let held_again = matches!(gate, SurfaceGate::AlsoUnder(_)).then(|| held.clone());
        let decide_under = |surfaces: &collab_types::Surfaces, held| {
            decide(
                (changes, opened),
                &written,
                (kind.as_deref(), held, pinned),
                // The record as this peer keeps it, surfaces enforced or not: what decides a
                // genesis-named change is whether the record already has what someone made.
                read_over.map(AutoCommit::committed_document),
                surfaces,
                &allows,
                // A framework change that names no one is its signer's: the device's person, or
                // the agent its key is certified for.
                (imported.as_ref(), Some(&member.acting)),
                sent,
            )
        };
        let decided = decide_under(&self.surfaces, held);
        // A write of the files tree is decided against where the tree places its nodes too.
        let decided = match decided {
            Ok(collab_types::Receipt::Admit) => self
                .tree_placement_refusal(
                    (app_id, record),
                    read_over.map(AutoCommit::committed_document),
                    || {
                        opened.map_or_else(
                            || tree_changes_of(changes),
                            |opened| Some(opened.to_vec()),
                        )
                    },
                    authorization_time,
                )
                .map_or(Ok(collab_types::Receipt::Admit), Err),
            decided => decided,
        };
        // A change an earlier version made is taken in only where the version the workspace runs
        // admits it too. What only the earlier one allows is set aside, never refused: it comes
        // back if the workspace runs that version again.
        if let (Ok(collab_types::Receipt::Admit), SurfaceGate::AlsoUnder(running), Some(held)) =
            (&decided, gate, held_again)
            && !matches!(
                decide_under(&under_both(&self.surfaces, running), held),
                Ok(collab_types::Receipt::Admit)
            )
        {
            return Ok(Authorized::Hold(crate::MissingPrerequisite::AppSurface));
        }
        drop(allows);
        match decided {
            Ok(collab_types::Receipt::Admit) => Ok(Authorized::Admit {
                by_owner: self.wrote_as_administrator(source, history),
                member: Box::new(member),
                history,
            }),
            Ok(collab_types::Receipt::Hold) => {
                Ok(Authorized::Hold(crate::MissingPrerequisite::AppSurface))
            }
            Err(_) if self.refusal_waits(app_id, envelope, own_refused.get()) => {
                Ok(Authorized::Hold(crate::MissingPrerequisite::AppSurface))
            }
            Err(refusal) => {
                // The author was granted the claim and its caller was not:
                // the refusal is the caller's, not the author's.
                let refusal = match caller_refused.borrow().clone() {
                    Some((person, node, kind)) => {
                        collab_types::ReceiptRefusal::CallerNotGranted { person, node, kind }
                    }
                    None => refusal,
                };
                let said = refused_change(&refusal, &route, source, envelope);
                Err(AuthorizeRefusal::Rules(refusal, said))
            }
        }
    }

    /// The caller a change `envelope` of `record` in `app_id` was made for, if
    /// any: a history entry that keeps the invocation a caller signed was made
    /// for that caller, so it must check. `Ok(None)` for a change a device
    /// made for itself, which keeps no invocation and needs none.
    ///
    /// A sealed op reads the calls its claims carry, outside the ciphertext
    /// ([`Self::carried_caller`]): this device keeps no keys of the record.
    ///
    /// The caller's access is taken under the governance this copy judges the
    /// write by ([`Self::decide_written`]), never the governance it holds now
    /// when that is not the one the write names.
    fn recorded_caller(
        &self,
        app_id: &str,
        record: &str,
        source: &[u8; 32],
        (envelope, opened): (&SignedOp, Option<&[automerge::Change]>),
        member: &MemberAccess,
        authorization_time: SystemTime,
    ) -> Result<Option<CallerAccess>, AuthorizeRefusal> {
        let parsed;
        let changes = if let Some(opened) = opened {
            opened
        } else {
            let Some(changes) = cleartext_changes_of(envelope) else {
                return self.carried_caller(
                    app_id,
                    record,
                    source,
                    envelope,
                    member,
                    authorization_time,
                );
            };
            parsed = changes;
            parsed.as_slice()
        };
        self.callers_named_in(
            app_id,
            record,
            source,
            envelope,
            changes,
            member,
            authorization_time,
        )
    }

    /// The caller a sealed `envelope`'s claims name, each carried call checked:
    /// the caller's signature over the call, its certificate, the member the
    /// claim names, and the action and record the claim declares. A claim
    /// naming a member this device may write for and carrying no call needs
    /// none; one naming another with no call is refused, as it is by a device
    /// that opens it.
    fn carried_caller(
        &self,
        app_id: &str,
        record: &str,
        source: &[u8; 32],
        envelope: &SignedOp,
        member: &MemberAccess,
        authorization_time: SystemTime,
    ) -> Result<Option<CallerAccess>, AuthorizeRefusal> {
        let route = Route {
            app: app_id.into(),
            record: record.into(),
        };
        let document = collab_types::WrittenDocument {
            workspace: &self.core.workspace,
            app: app_id,
            document: record,
        };
        let keeper = self.signed_by_administrator(source).then_some(source);
        let mut caller: Option<CallerAccess> = None;
        let mut bare = false;
        for claim in &envelope.claims {
            let Some(invoker) = claim.invoker.as_deref() else {
                continue;
            };
            // Every call a claim carries is checked, whether or not it names a
            // caller elsewhere: a call beside a member this device may write
            // for must still be that member's.
            let Some(call) = claim.call.as_deref() else {
                if invoker.is_automation() {
                    let takes =
                        super::shortcut_runs::Taken::of_claim(claim, (app_id, Some(record)));
                    self.run_takes(invoker, (source, member), &takes, authorization_time)
                        .map_err(|why| refused_run(&route, source, envelope, why))?;
                    bare = true;
                    continue;
                }
                if member.may_write_for(invoker) {
                    bare = true;
                    continue;
                }
                return Err(refused_invocation(
                    &route,
                    source,
                    envelope,
                    "a change made for a caller carries no invocation that caller signed",
                ));
            };
            let certificate = tilo_server_protocol::invocation::verify_carried(
                call,
                (
                    &self.core.workspace,
                    keeper,
                    crate::state::now_ns(envelope.timestamp),
                ),
                &document,
                claim,
                &self.core.revocations,
                Some(&published_name),
            )
            .map_err(|error| {
                refused_invocation(
                    &route,
                    source,
                    envelope,
                    &format!("the invocation a change made for a caller does not check: {error}"),
                )
            })?;
            let effect = keeper.is_some()
                && tilo_server_protocol::invocation::carried_effect(
                    call,
                    &document,
                    claim,
                    Some(&published_name),
                );
            // A call the keeper carried out for an agent, and signed as the device that did, is
            // the call of the person the agent acts for.
            let person = match invoker.acted_for_person() {
                Some(person) if effect && certificate.device_public_key == *source => {
                    person.to_owned()
                }
                _ => hex::encode(certificate.user_public_key),
            };
            caller = Some(self.called_by(
                (&route, source, envelope),
                caller,
                person,
                (member, authorization_time),
                effect,
            )?);
        }
        if bare && let Some(caller) = caller.as_mut() {
            caller.effect = false;
        }
        Ok(caller)
    }

    /// `held`, the caller the changes of one write named so far, with `person`, whom the next
    /// change made for a call names: as a step its action declares (`effect`) or not.
    fn called_by(
        &self,
        (route, source, envelope): (&Route, &[u8; 32], &SignedOp),
        held: Option<CallerAccess>,
        person: String,
        (member, authorization_time): (&MemberAccess, SystemTime),
        effect: bool,
    ) -> Result<CallerAccess, AuthorizeRefusal> {
        let mut caller = match held {
            Some(held) if held.person != person => {
                return Err(refused_invocation(
                    route,
                    source,
                    envelope,
                    "the changes of one action name more than one caller",
                ));
            }
            Some(held) => held,
            // The member list at the write's heads decides the caller: the role and grants its
            // person had then, and the keys approved then.
            None => CallerAccess::of(
                person,
                member.policy.clone(),
                self.approved_keys(authorization_time),
            ),
        };
        caller.effect &= effect;
        Ok(caller)
    }

    /// The history entry a resource store's change keeps in its stamp, when the stamp keeps the
    /// call its caller signed: checked from there as every change's kept invocation is.
    fn stamped_context(
        app_id: &str,
        route: &Route,
        source: &[u8; 32],
        envelope: &SignedOp,
        change: &automerge::Change,
    ) -> Result<Option<tilo_actions::ActionContext>, AuthorizeRefusal> {
        let Some(stamp) = change.message().and_then(collab_types::Stamp::of_message) else {
            return Ok(None);
        };
        tilo_server_protocol::invocation::stamped_context(&stamp, app_id).map_err(|error| {
            refused_invocation(
                route,
                source,
                envelope,
                &format!("the invocation a change made for a caller does not check: {error}"),
            )
        })
    }

    /// What `change` of `envelope`, signed by `source` for the record `route`, names: the caller
    /// it was made for, or that it records no call. `keeper` is the host that keeps the record,
    /// when this device is one.
    ///
    /// # Errors
    /// The change names a caller whose invocation does not check, or names no one where the
    /// workspace requires one.
    fn change_named(
        &self,
        route: &Route,
        source: &[u8; 32],
        envelope: &SignedOp,
        (change, calls): (&automerge::Change, &tilo_actions::stamp::KeptCalls),
        (keeper, member): (
            Option<tilo_server_protocol::invocation::RecordHost<'_>>,
            &MemberAccess,
        ),
        authorization_time: SystemTime,
    ) -> Result<NamedCall, AuthorizeRefusal> {
        let app_id = route.app.as_str();
        // A record's step to its storage version is one every holder derives alike
        // ([`collab_types::document::founding::chain`]): it names no one, as a derived founding
        // does, and the store admits it only as the step its kind and id derive. Every change
        // someone makes still names who made it.
        if derived_step(change) {
            return Ok(NamedCall::Passed { bare: false });
        }
        // A store's write keeps its call once per document, and its other changes name it by
        // digest: one whose call its write does not keep is refused, as a forged call is.
        let entry = change
            .message()
            .map(|message| {
                tilo_actions::ActionContext::from_change_message_in(message, calls).map_err(
                    |error| refused_invocation(route, source, envelope, &error.to_string()),
                )
            })
            .transpose()?
            .flatten();
        // A resource store's change keeps the invocation its caller signed in its stamp, where
        // its history entry is the verb it ran: it is checked as an entry is.
        let stamped = match entry {
            Some(_) => None,
            None => Self::stamped_context(app_id, route, source, envelope, change)?,
        };
        let Some(context) = entry.or(stamped) else {
            // A change with no history entry names its maker in its own message, or is one every
            // holder derives alike; one that names no one is refused, unless an import step
            // holds the write as the person's.
            if collab_admission::maker_of(change) == collab_admission::Maker::Nobody
                && self
                    .governance()
                    .imported_invoker(source, app_id, &route.record, envelope.seq)
                    .is_none()
            {
                return Err(refused_no_invoker(route, source, envelope));
            }
            // An edit a shortcut's run names with no entry is bound to its saved steps as an
            // entry's is.
            if let Some(acting) = collab_types::claim::invoker_of(change) {
                self.run_takes(
                    &acting,
                    (source, member),
                    &change_takes(&route.app, &route.record, change, calls),
                    authorization_time,
                )
                .map_err(|why| refused_run(route, source, envelope, why))?;
            }
            return Ok(NamedCall::Passed { bare: false });
        };
        // Every invocation a change keeps is checked, whether or not it names a caller
        // elsewhere.
        let certificate = tilo_server_protocol::invocation::verify_recorded(
            &context,
            (&self.core.workspace, app_id, keeper),
            &self.core.revocations,
            (
                crate::state::now_ns(authorization_time),
                crate::state::now_ns(envelope.timestamp),
            ),
            Some(&published_name),
        )
        .map_err(|error| {
            refused_invocation(
                route,
                source,
                envelope,
                &format!("the invocation a change made for a caller does not check: {error}"),
            )
        })?;
        let Some(invoker) = context.invoker.as_ref() else {
            // Made naming no one: the person's own, when an import step holds the write.
            if self
                .governance()
                .imported_invoker(source, app_id, &route.record, envelope.seq)
                .is_some()
            {
                return Ok(NamedCall::Passed { bare: false });
            }
            return Err(refused_no_invoker(route, source, envelope));
        };
        // A change that carries the invocation its caller signed was made for that caller: its
        // certificate says who they are. One that carries none was made by the device itself,
        // for its own member — unless it names a device it was made from, which must prove it.
        match certificate {
            Some(certificate) => {
                let effect = keeper.is_some()
                    && tilo_server_protocol::invocation::declared_effect(
                        &context,
                        app_id,
                        Some(&published_name),
                    );
                Ok(NamedCall::For {
                    person: called_person(&invoker.acting, &certificate, source, effect),
                    effect,
                })
            }
            None if invoker.device.is_none() => self
                .run_takes(
                    &invoker.acting,
                    (source, member),
                    &change_takes(&route.app, &route.record, change, calls),
                    authorization_time,
                )
                .map(|()| NamedCall::Passed { bare: true })
                .map_err(|why| refused_run(route, source, envelope, why)),
            None => Err(refused_invocation(
                route,
                source,
                envelope,
                "a change made for a caller carries no invocation that caller signed",
            )),
        }
    }

    /// The caller the changes `changes` of `envelope` name, each invocation
    /// they keep checked — in a history entry, or in a resource store's
    /// change in its stamp: what [`Self::recorded_caller`] asks of a received
    /// change, and a device opening a sealed write asks of the open one.
    pub(super) fn callers_named_in(
        &self,
        app_id: &str,
        record: &str,
        source: &[u8; 32],
        envelope: &SignedOp,
        changes: &[automerge::Change],
        member: &MemberAccess,
        authorization_time: SystemTime,
    ) -> Result<Option<CallerAccess>, AuthorizeRefusal> {
        let route = Route {
            app: app_id.into(),
            record: record.into(),
        };
        // A step a called action declares it takes in another record counts only when the
        // device that wrote it keeps the workspace's records: its host. Any other device writes
        // nothing for a call but the call's own.
        let keeper = self.signed_by_administrator(source).then_some(
            tilo_server_protocol::invocation::RecordHost {
                app: app_id,
                device: source,
            },
        );
        let mut caller: Option<CallerAccess> = None;
        let mut bare = false;
        let calls = tilo_actions::stamp::KeptCalls::of_changes(changes);
        for change in changes {
            let (person, effect) = match self.change_named(
                &route,
                source,
                envelope,
                (change, &calls),
                (keeper, member),
                authorization_time,
            )? {
                NamedCall::Passed { bare: named_bare } => {
                    bare |= named_bare;
                    continue;
                }
                NamedCall::For { person, effect } => (person, effect),
            };
            caller = Some(self.called_by(
                (&route, source, envelope),
                caller,
                person,
                (member, authorization_time),
                effect,
            )?);
        }
        if bare && let Some(caller) = caller.as_mut() {
            caller.effect = false;
        }
        Ok(caller)
    }
}

/// What the change `change` of `record` in `app` takes, read from its claim as a sealed change's
/// claim is read ([`super::shortcut_runs::Taken::of_claim`]), its call read from `calls`. A change
/// that names no claim takes nothing a saved step takes.
fn change_takes(
    app: &str,
    record: &str,
    change: &automerge::Change,
    calls: &tilo_actions::stamp::KeptCalls,
) -> Vec<super::shortcut_runs::Taken> {
    tilo_failure::ignored!(
        "a change that names no claim takes nothing a saved step takes",
        collab_types::claim::ChangeClaim::of_change_in(
            change.hash().0,
            change.message(),
            Vec::new(),
            calls,
        )
        .ok()
    )
    .map_or_else(
        || vec![super::shortcut_runs::Taken::Other],
        |claim| super::shortcut_runs::Taken::of_claim(&claim, (app, Some(record))),
    )
}

/// The refusal of a change naming a shortcut's run that is not one, for why
/// ([`StatePeer::automation_owner`]).
fn refused_run(
    route: &Route,
    source: &[u8; 32],
    envelope: &SignedOp,
    why: super::shortcut_runs::RunRefused,
) -> AuthorizeRefusal {
    refused_invocation(route, source, envelope, why.reason())
}

/// `reason` as a change of `route` from `source` is refused: typed as the
/// workspace's rules refuse a change, and in words that name who made it and
/// which device signed it.
fn refused_invocation(
    route: &Route,
    source: &[u8; 32],
    envelope: &SignedOp,
    reason: &str,
) -> AuthorizeRefusal {
    let refusal = collab_types::ReceiptRefusal::SignedInvocation(reason.to_owned());
    let said = refused_change(&refusal, route, source, envelope);
    AuthorizeRefusal::Rules(refusal, said)
}

/// A change of `route` from `source` that names no invoker is refused: every
/// change says who made it, a device's own person or agent or a caller that
/// signed.
///
/// A compaction and a checkpoint are no changes of their own: they carry
/// other writes, which keep their own invokers, and they are judged by those
/// and by their signer. They are exempt from this rule for that reason, and
/// not from admission.
fn refused_no_invoker(route: &Route, source: &[u8; 32], envelope: &SignedOp) -> AuthorizeRefusal {
    let refusal = collab_types::ReceiptRefusal::NoInvoker;
    let said = refused_change(&refusal, route, source, envelope);
    AuthorizeRefusal::Rules(refusal, said)
}

/// Whether `change` is a record's step of its version chain, which every holder derives alike
/// from the record alone: a migration that rewrites nothing. Its kind's type declares it, and
/// [`collab_types::document::founding::chain`] makes the one the store admits.
fn derived_step(change: &automerge::Change) -> bool {
    tilo_actions::stamp::Stamp::of(change)
        .and_then(|stamp| stamp.migration())
        .is_some_and(|(_, rewrite)| !rewrite)
}

/// Who `envelope` names as having made its changes, as a refusal names them.
fn named_invokers(envelope: &SignedOp) -> Vec<String> {
    collab_admission::claimed_invokers(envelope)
        .iter()
        .map(|invoker| serde_json::to_string(invoker).unwrap_or_default())
        .collect()
}

/// What a change the workspace's rules refuse by `refusal` is told: who the
/// change names as having made it and which device signed it, what a refusal
/// report needs to say whose change it was. A key the workspace holds no grant
/// for is told how to get one. The refusal is logged where the write's decision
/// ends ([`StatePeer::authorize_document_as`]), once it stands.
fn refused_change(
    refusal: &collab_types::ReceiptRefusal,
    route: &impl std::fmt::Debug,
    source: &[u8; 32],
    envelope: &SignedOp,
) -> String {
    let claimed = collab_admission::claimed_invokers(envelope);
    let invokers = named_invokers(envelope);
    // A key the workspace holds no grant for is told how to get one.
    let by_key = claimed.iter().any(|invoker| {
        invoker.nodes().into_iter().any(|node| {
            node.agent_id()
                .and_then(tilo_member_types::key_of_agent)
                .is_some()
        })
    });
    tracing::debug!(route = ?route, %refusal, "a rule refuses a change");
    let mut said = format!(
        "document change forbidden: {refusal} (made by {}, signed by device {})",
        if invokers.is_empty() {
            "its signer".to_owned()
        } else {
            invokers.join(", ")
        },
        hex::encode(source)
    );
    if by_key {
        said.push_str(KEY_NOT_APPROVED);
    }
    said
}

/// The key holders of one state of a workspace's governance at one moment, read
/// once for every document asked of them ([`StatePeer::document_keys_basis`]).
pub struct DocumentKeysBasis<'p> {
    peer: &'p StatePeer,
    now: SystemTime,
    holders: std::cell::OnceCell<Result<KeyAccess, String>>,
}

/// Every device holding a workspace's keys, and the access of each that is a member's.
type KeyAccess = (
    Vec<[u8; 32]>,
    std::collections::BTreeMap<[u8; 32], MemberAccess>,
);

impl DocumentKeysBasis<'_> {
    /// The workspace's key holders and their access, read on the first document that needs them.
    fn holders(&self) -> Result<&KeyAccess, String> {
        self.holders
            .get_or_init(|| {
                crate::work::key_access_read();
                let governance = self.peer.governance();
                let devices: Vec<_> = governance.key_holders(self.now)?.into_iter().collect();
                let access = governance.access_of(&devices, self.now)?;
                Ok((devices, access))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// [`StatePeer::requires_document_keys`] of `document` of `app`.
    pub fn requires(&self, app: &str, document: &str) -> Result<bool, String> {
        let (peer, now) = (self.peer, self.now);
        if collab_types::validator::requires_independent_document_keys(app, document)
            || peer.publication().has_document_keys(app, document)
        {
            return Ok(true);
        }
        let governance = peer.governance();
        let policy = peer
            .core
            .workspace_doc
            .as_ref()
            .ok_or("workspace governance missing")?
            .workspace_policy(&peer.core.workspace);
        let node = collab_types::document_node(&peer.core.workspace, app, document);
        let node = tilo_action_policy::roles::decided_node(&node);
        let cx = tilo_action_policy::Context::at_time(now);
        // A rule can exclude a person before they join on a device. Protect
        // the history now, before that device receives the workspace key.
        if policy.grants.iter().any(|grant| {
            grant.kinds.contains(ActionKind::Read)
                && grant.answer != tilo_action_policy::Answer::Allow
                && grant.is_live(&cx)
                && cx.covers(&grant.node, &node)
        }) {
            return Ok(true);
        }
        let (devices, access) = self.holders()?;
        Ok(devices.iter().any(|device| match access.get(device) {
            Some(member) => !peer.holds_document_keys_as(member, (app, document), now),
            // A holder the governance names to hold the workspace's keys reads
            // what they seal because it is named so, not through a member's
            // role. A server that takes no member's work, or no longer does,
            // has no member access, and the workspace key reaches it by right.
            None => governance.holder_role(device) != Some(super::CopyRole::KeyHolder),
        }))
    }
}

/// Whose call a change that keeps a checked invocation is: the person its certificate names,
/// or, for a call the record's keeper carried out for an agent and signed as the device that
/// did (`effect` declared, signed by `source`), the person the agent acts for.
fn called_person(
    acting: &tilo_member_types::Acting,
    certificate: &DeviceCert,
    source: &[u8; 32],
    effect: bool,
) -> String {
    match acting.acted_for_person() {
        Some(person) if effect && certificate.device_public_key == *source => person.to_owned(),
        _ => hex::encode(certificate.user_public_key),
    }
}

/// How the surface a change names lets it be decided ([`StatePeer::surface_gate`]). There is no
/// refusal here: a surface the workspace has not run sets a change aside, to be decided again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceGate {
    /// Under the surface the change names.
    Decide,
    /// Under the surface it names, an earlier version's, and the one the workspace runs, both:
    /// what only the earlier one allows is set aside.
    AlsoUnder([u8; 32]),
    /// Set aside until the workspace runs the surface it names.
    SetAside,
}

/// [`StatePeer::surface_gate`] by what it reads: the surface a change names, the one the
/// workspace runs, and those it ran. While a version runs, a change naming another surface is
/// never decided under that surface alone, even where what the workspace ran reads as nothing
/// (a copy that has not taken in that part yet): it is decided under the running one too.
pub(crate) fn surface_gate(
    named: Option<[u8; 32]>,
    running: Option<[u8; 32]>,
    ran: impl FnOnce() -> BTreeSet<[u8; 32]>,
) -> SurfaceGate {
    match (named, running) {
        (None, None) => SurfaceGate::Decide,
        (Some(named), Some(running)) if named == running => SurfaceGate::Decide,
        (None, Some(_)) => SurfaceGate::SetAside,
        (Some(named), Some(running)) => {
            let ran = ran();
            if ran.is_empty() || ran.contains(&named) {
                SurfaceGate::AlsoUnder(running)
            } else {
                SurfaceGate::SetAside
            }
        }
        (Some(named), None) => {
            let ran = ran();
            if ran.is_empty() || ran.contains(&named) {
                SurfaceGate::Decide
            } else {
                SurfaceGate::SetAside
            }
        }
    }
}

/// Whether a change the workspace's policy refused is set aside instead, by what this copy's apps
/// say of its app: the one place a refusal waits for the apps. While the app is installed a
/// refusal stands. While it is not, the app's own write (`own_refused`: the app itself was
/// refused the right to its own records) waits, as this copy's apps may not show its install
/// yet; so does any change of an app the workspace `ran`, whose write may predate its
/// uninstall. Reading the apps again decides them once more. Anything else is refused.
///
/// `own_refused` is set when any check of the change refuses the app itself, so a change that
/// also has a part its member had no right to waits too, and is refused once the apps show the
/// app installed. An op names no heads of the apps it was written under, so a copy cannot tell
/// an install it has not read from an app that was never installed: the write waits until this
/// copy reads other apps ([`StatePeer::redecide_set_aside`]).
pub(crate) fn sets_aside_refused(
    own_refused: bool,
    installed: bool,
    ran: impl FnOnce() -> bool,
) -> bool {
    !installed && (own_refused || ran())
}

/// `surfaces`, each surface a change names read together with `running`'s: what both declare.
/// Where the running surface is not here yet, neither is the pair, and the change waits for it.
fn under_both(surfaces: &collab_types::Surfaces, running: [u8; 32]) -> collab_types::Surfaces {
    match surfaces.source() {
        Some(source) => collab_types::Surfaces::from_source(std::sync::Arc::new(BothSources {
            source: std::sync::Arc::clone(source),
            running,
        })),
        None => surfaces.clone(),
    }
}

/// The surfaces a source finds, each with the running surface of its record's kind.
struct BothSources {
    source: std::sync::Arc<dyn collab_types::SurfaceSource>,
    running: [u8; 32],
}

impl collab_types::SurfaceSource for BothSources {
    fn surface(
        &self,
        document: &collab_types::WrittenDocument<'_>,
        kind: Option<&str>,
        named: Option<&[u8; 32]>,
    ) -> Option<std::sync::Arc<dyn collab_types::ReceiptSurface>> {
        let named = self.source.surface(document, kind, named)?;
        let running = self.source.surface(document, kind, Some(&self.running))?;
        // A receiver's surfaces are read where it decides, on one thread, as every source's are.
        #[allow(
            clippy::arc_with_non_send_sync,
            reason = "a surface source answers surfaces that are neither Send nor Sync"
        )]
        let both = std::sync::Arc::new(Both { named, running });
        Some(both)
    }
}

/// What two surfaces of one kind both declare.
struct Both {
    named: std::sync::Arc<dyn collab_types::ReceiptSurface>,
    running: std::sync::Arc<dyn collab_types::ReceiptSurface>,
}

impl collab_types::ReceiptSurface for Both {
    fn kind(&self) -> &str {
        self.named.kind()
    }
    fn verb(&self, action: &str) -> Option<(tilo_action_types::ActionKind, Option<String>)> {
        let named = self.named.verb(action)?;
        (self.running.verb(action)? == named).then_some(named)
    }
    fn produced_by(&self, action: &str) -> bool {
        self.named.produced_by(action) && self.running.produced_by(action)
    }
    fn parent_action(&self, action: &str) -> Option<(tilo_action_types::ActionKind, &str)> {
        let named = self.named.parent_action(action)?;
        (self.running.parent_action(action)? == named).then_some(named)
    }
    fn action_name<'a>(&'a self, action: &str) -> Option<&'a str> {
        self.named.action_name(action)
    }
    fn editable(&self, path: &[tilo_actions::PathStep]) -> bool {
        self.named.editable(path) && self.running.editable(path)
    }
    fn names_field(&self, path: &[tilo_actions::PathStep]) -> bool {
        // A field either surface names is judged by both: one that does not name it offers no
        // edit of it, so the write is refused rather than taken as a key neither guards.
        self.named.names_field(path) || self.running.names_field(path)
    }
    fn footprint(
        &self,
        action: &collab_types::claim::ClaimedAction,
    ) -> Vec<collab_types::UnitPath> {
        // A surface that keeps a unit inside its record (`record`) writes it as part of the
        // record: a change naming that surface may write what the running one keeps apart, as
        // the version that wrote it does and every holder of its own admits it.
        let named = self.named.footprint(action);
        let patterns = self.named.units();
        let takes_record = named.contains(&Vec::new());
        let in_named_record = |unit: &collab_types::UnitPath| {
            let keys: Vec<String> = unit
                .iter()
                .map(|step| match step {
                    tilo_actions::PathStep::Field(key) => key.clone(),
                    _ => collab_types::surface::ANY_ITEM.to_owned(),
                })
                .collect();
            !patterns.iter().any(|pattern| {
                let pattern: Vec<&String> = pattern.iter().filter(|key| *key != "v").collect();
                pattern.len() <= keys.len()
                    && pattern.iter().zip(&keys).all(|(want, key)| {
                        want.as_str() == collab_types::surface::ANY_ITEM || *want == key
                    })
            })
        };
        self.running
            .footprint(action)
            .into_iter()
            .filter(|unit| named.contains(unit) || (takes_record && in_named_record(unit)))
            .collect()
    }
    fn outboxes(&self) -> Vec<collab_types::UnitPath> {
        let running = self.running.outboxes();
        self.named
            .outboxes()
            .into_iter()
            .filter(|unit| running.contains(unit))
            .collect()
    }
    fn units(&self) -> Vec<Vec<String>> {
        // The union is the finer partition: a unit either version declares is told apart, so a
        // write of a unit the running version makes read-only is judged as writing it.
        let mut units = self.named.units();
        for unit in self.running.units() {
            if !units.contains(&unit) {
                units.push(unit);
            }
        }
        units
    }
}
