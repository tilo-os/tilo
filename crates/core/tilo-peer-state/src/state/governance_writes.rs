//! Writing a governance change as this device: the operation recording what
//! it moved, then taking it in as every member will.
use super::{
    AutoCommit, CachedDocument, NeighbourMsg, StatePeer, SystemTime, TransportOrigin, backend, err,
    now_ns,
};
use automerge::transaction::Transactable as _;
use collab_types::signer::DeviceSigner;
use std::collections::BTreeSet;

/// The action a governance change is made by, while a copy writes one
/// ([`StatePeer::stamp_action`]): the verb every change of it names, and
/// who decided it.
///
/// A governance change says who wrote it and when by its actor and its time.
/// This says which of the workspace's actions it carries out, so an app
/// watching the workspace reads a ban, a removal and an unban apart, as a
/// reader of an ordinary store change does ([`collab_types::Stamp`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionStamp {
    /// The governance action's verb, as its surface declares it (`ban`,
    /// `remove-member`).
    pub verb: &'static str,
    /// Who decided it: the person whose device asked, or the workspace's
    /// moderation bot.
    pub by: tilo_member_types::Actor,
    /// The one administration it is part of: every governance change it
    /// makes names it, so a reader takes a ban's removal and its block as the
    /// one action they are.
    pub invocation: String,
    /// Who proposed it, when `by` took up someone's offer: the member whose
    /// invitation a person accepted to join.
    pub suggested_by: Option<tilo_member_types::Actor>,
}

impl ActionStamp {
    /// The action `verb` decided by `by`, as one administration of its own.
    #[must_use]
    pub fn new(verb: &'static str, by: tilo_member_types::Actor) -> Self {
        Self::of_invocation(verb, by, uuid::Uuid::new_v4().to_string())
    }

    /// The action `verb` decided by `by`, as the administration `invocation`
    /// names: an id the writer settles from what it writes, so a write made
    /// again for the signatures it asked for names the same one.
    #[must_use]
    pub const fn of_invocation(
        verb: &'static str,
        by: tilo_member_types::Actor,
        invocation: String,
    ) -> Self {
        Self {
            verb,
            by,
            invocation,
            suggested_by: None,
        }
    }

    /// The stamp this governance change commits as: its verb, invoker,
    /// invocation and whoever proposed it, and no arguments (one may be a
    /// secret).
    fn as_stamp(&self) -> collab_types::Stamp {
        collab_types::Stamp {
            invoked: String::new(),
            verb: self.verb.to_owned(),
            invoker: collab_types::Stamp::by(&self.by),
            invocation: self.invocation.clone(),
            suggested_by: self
                .suggested_by
                .as_ref()
                .map(collab_types::Stamp::by)
                .unwrap_or_default(),
            ..collab_types::Stamp::default()
        }
    }
}

/// Commit what `doc` holds as one governance change, stamped with `unix_secs`.
///
/// The change says who wrote it and when by itself: its actor names the writing device — or, in a
/// workspace a server keeps, that server's actor — whose certificate among the workspace's own
/// rows names the person it belongs to, and its time is `unix_secs`. `stamp`, when the copy writes
/// as a governance action, names that action and who decided it as the change's message.
///
/// Answers the change it signed, if it wrote any.
///
/// # Errors
/// The device's signer failed; nothing is committed.
pub(crate) fn commit_governance(
    doc: &mut AutoCommit,
    unix_secs: i64,
    stamp: Option<&ActionStamp>,
    key: &dyn DeviceSigner,
) -> Result<Option<automerge::ChangeHash>, String> {
    if doc.pending_ops() == 0 {
        // Commit would make a change of nobody's: roll the empty transaction back instead.
        doc.rollback();
        return Ok(None);
    }
    crate::workspace::signature::commit(doc, key, &options(unix_secs, stamp))
}

/// [`commit_governance`] without a signature: the seed, which its installer signs, or a copy
/// read and never sent.
pub(crate) fn unsigned_commit(doc: &mut AutoCommit, unix_secs: i64, stamp: Option<&ActionStamp>) {
    if doc.pending_ops() == 0 {
        doc.rollback();
    } else {
        doc.commit_with(options(unix_secs, stamp));
    }
}

fn options(unix_secs: i64, stamp: Option<&ActionStamp>) -> automerge::transaction::CommitOptions {
    let options = automerge::transaction::CommitOptions::default().with_time(unix_secs);
    match stamp {
        Some(stamp) => options.with_message(stamp.as_stamp().message()),
        None => options,
    }
}

/// The wall clock in the unit automerge stamps a change's time with, for a governance change whose
/// writer has no `now` handed to it.
pub(crate) fn wall_secs() -> i64 {
    i64::try_from(tilo_clock::try_unix_now().unwrap_or_default()).unwrap_or(i64::MAX)
}

impl StatePeer {
    /// Write this copy's governance changes from now on as the action `verb`
    /// by `by`, until [`Self::clear_action_stamp`]: each change's message
    /// names that action and who decided it, so an app watching the workspace
    /// tells a ban from a removal. Order, admission and what is written stay
    /// exactly as they are.
    pub fn stamp_action(&mut self, verb: &'static str, by: tilo_member_types::Actor) {
        self.action_stamp = Some(ActionStamp::new(verb, by));
    }

    /// Stop naming an action in this copy's governance changes
    /// ([`Self::stamp_action`]).
    pub fn clear_action_stamp(&mut self) {
        self.action_stamp = None;
    }

    /// Make `run`, a governance write that changes the workspace's members,
    /// as `stamp` when its caller names no action of its own: each change it
    /// makes names that action, and none made after it does. A caller that
    /// named the action ([`Self::stamp_action`]) keeps it, with whoever it
    /// says decided it.
    pub(super) fn naming<T>(
        &mut self,
        stamp: Option<ActionStamp>,
        run: impl FnOnce(&mut Self) -> T,
    ) -> T {
        if self.action_stamp.is_some() {
            return run(self);
        }
        let Some(stamp) = stamp else {
            return run(self);
        };
        self.action_stamp = Some(stamp);
        let outcome = run(self);
        self.clear_action_stamp();
        outcome
    }

    /// The action `verb` as `key`'s device writes it at `now`, decided by the
    /// member that device is of: what a change of the members names when its
    /// caller named no action. Its invocation is settled from the governance
    /// it is written on, the action and the time, so a write made again for
    /// its signatures names the same one. `None` for a writer that is no
    /// member, whose write the governance refuses anyway.
    pub(super) fn own_action(
        &self,
        verb: &'static str,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Option<ActionStamp> {
        let by = self
            .membership(key.device_public_key(), now)
            .ok()?
            .acting
            .by;
        Some(self.settled_action(verb, by, now))
    }

    /// The action `verb` by `by` at `now`, its invocation settled from the governance it is
    /// written on, the action and the time: a write made again for its signatures names the same
    /// one.
    fn settled_action(
        &self,
        verb: &'static str,
        by: tilo_member_types::Actor,
        now: SystemTime,
    ) -> ActionStamp {
        let mut hasher = blake3::Hasher::new();
        hasher.update(self.core.workspace.as_bytes());
        for head in self.workspace_heads().unwrap_or_default() {
            hasher.update(&head.0);
        }
        hasher.update(verb.as_bytes());
        hasher.update(collab_types::Stamp::by(&by).as_bytes());
        hasher.update(&now_ns(now).to_le_bytes());
        let invocation = hex::encode(&hasher.finalize().as_bytes()[..16]);
        ActionStamp::of_invocation(verb, by, invocation)
    }

    /// Make `run`, this copy's governance write at `now`, as the action `verb` by the
    /// person `who`: each change it makes names that action, and none made
    /// after it does. The action's invocation is settled ([`Self::own_action`]), so a write made
    /// again for its signatures names the same one.
    pub(super) fn as_action<T>(
        &mut self,
        verb: &'static str,
        who: [u8; 32],
        now: SystemTime,
        run: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let by =
            tilo_member_types::Actor::Member(tilo_member_types::MemberId::person(hex::encode(who)));
        self.action_stamp = Some(self.settled_action(verb, by, now));
        let outcome = run(self);
        self.clear_action_stamp();
        outcome
    }

    /// Write the governance change `doc` holds as `key`'s device, and take it in
    /// as every member will ([`Self::write_membership`] with no membership
    /// change).
    pub(super) fn write_governance(
        &mut self,
        doc: CachedDocument,
        before: &[automerge::ChangeHash],
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        self.write_membership(doc, before, key, now, None)
    }

    /// Write the governance change `doc` holds, and `membership`, the change
    /// to the workspace's membership this device makes with it, as `key`'s
    /// device, and take it in as every member will.
    ///
    /// The membership change is this device's operation on the log every
    /// device replays ([`crate::members::replay`]), and a change its grants do
    /// not allow is refused here rather than written for other devices to
    /// discard. The other parts of the workspace's governance the change moves
    /// are recorded as an operation naming them, so every receiver judges each
    /// by its author's role ([`crate::workspace::membership`]).
    #[cfg_attr(
        test,
        expect(
            clippy::panic_in_result_fn,
            reason = "a test's every governance write checks the narrowed row diff against the whole one"
        )
    )]
    pub(super) fn write_membership(
        &mut self,
        mut doc: CachedDocument,
        before: &[automerge::ChangeHash],
        key: &dyn DeviceSigner,
        now: SystemTime,
        membership: Option<crate::members::MembershipOpCommand>,
    ) -> Result<bool, String> {
        // What the caller wrote and the operations recording it land as one governance change by
        // this device, stamped with its time and, when this copy writes as a governance action,
        // that action: whoever carries the change on, the operations answer for every row it
        // writes ([`crate::workspace::membership`]). The rows are read off a copy of it committed
        // alone, and the change itself stays open until the operations join it. That copy is
        // read here and never sent, so it goes unsigned: only the change the operations join is
        // signed.
        let mut rows_alone = doc.clone();
        unsigned_commit(
            &mut rows_alone,
            super::now_secs(now),
            self.action_stamp.as_ref(),
        );
        let written = rows_alone.get_changes(before);
        // An admission names the device row it writes itself
        // ([`workspace::membership::admit_operations`]).
        let admitted = match &membership {
            Some(crate::members::MembershipOpCommand::Admit { person, .. }) => Some(*person),
            _ => None,
        };
        // An admission, and a readmission, each name the one device row they write.
        let admits = admitted.is_some()
            || matches!(
                &membership,
                Some(crate::members::MembershipOpCommand::Readmit { .. })
            );
        // The agents whose delegation the change withdraws, read before the membership operation
        // is written: it writes no identity row, and the document read with it still open is read
        // whole.
        let withdrawn = crate::standing::newly_withdrawn(
            self.core
                .workspace_doc
                .as_deref()
                .ok_or("missing workspace")?,
            &rows_alone,
        );
        if let Some(membership) = membership {
            self.record_membership(&mut doc, key, now, membership)?;
        }
        let mut rows = {
            let held = self
                .core
                .workspace_doc
                .as_deref()
                .ok_or("missing workspace")?;
            // Only what the change wrote can differ from what is held: the rows of the change
            // committed above, not the operations still open here, which reading the document's
            // changes would close without a stamp.
            let rows = crate::workspace::changed_rows_by(held, &rows_alone, &written, false);
            // Every governance write a test makes checks the narrowed
            // reading against the whole one.
            #[cfg(test)]
            assert_eq!(
                rows,
                crate::workspace::changed_rows(Some(held), Some(&rows_alone), false),
                "the parts a change wrote are the parts it changed"
            );
            rows
        };
        if admits {
            rows.retain(|row| *row != crate::workspace::GovernanceRow::Identities);
        }
        if self.cut_standing_taken(&mut doc, before, key, (admitted, &withdrawn))?
            && !rows.contains(&crate::workspace::GovernanceRow::Standing)
        {
            rows.push(crate::workspace::GovernanceRow::Standing);
        }
        self.record_governance(&mut doc, rows, key, now)?;
        let signed = commit_governance(
            &mut doc,
            super::now_secs(now),
            self.action_stamp.as_ref(),
            key,
        )?;
        // The operations are written on top of every head the state held.
        let recorded = doc.get_changes(before);
        crate::members::replay::carry(before, &doc, &recorded, &self.core.workspace);
        let changes = recorded
            .iter()
            .map(|change| change.raw_bytes().to_vec())
            .collect();
        let workspace = self.core.workspace.clone();
        // The change signed just above is this device's: taking it in checks everything about it
        // but that signature, which it made itself.
        self.signed_here = signed.into_iter().collect();
        let outcome = self.receive_from(
            TransportOrigin::ServerDelta(key.device_public_key()),
            NeighbourMsg::SyncResp { changes, workspace },
            now,
        );
        self.signed_here.clear();
        let outcome = outcome.map_err(|error| error.to_string())?;
        let wrote = outcome.changed || outcome.metadata_changed;
        // The owner's or an administrator's device takes the rows of expired page devices out
        // as it writes: a page certifies a fresh device on every load, and its row would
        // otherwise stay for every visit. Access already leaves an expired device out, so nothing
        // anyone may do changes; the rows go under a writer who may take them out, never under a
        // host's, which holds no role. Its own write finds none left and stops.
        if wrote && self.governs(key, now) {
            self.governance_mut().forget_expired_devices(key, now)?;
        }
        Ok(wrote)
    }

    /// Whether `key`'s device is the owner's or an administrator's, as the member list holds it.
    fn governs(&self, key: &dyn DeviceSigner, now: SystemTime) -> bool {
        let Ok(cert) = self.certificate(&key.device_public_key(), now) else {
            return false;
        };
        let person = hex::encode(cert.user_public_key);
        self.core.workspace_doc.as_ref().is_some_and(|doc| {
            let policy = doc.workspace_policy(&self.core.workspace);
            policy.is_owner(&person) || policy.is_administrator(&person)
        })
    }

    /// Write into `doc`, the governance a change of `key`'s device leaves, the
    /// cut of every standing the change takes away ([`crate::standing`]): of
    /// each person it takes ownership, a role, an assigned role or a grant
    /// from, or gives a refusal, whether the grant names them or a role they
    /// hold, with what this copy had taken of each device
    /// of theirs; of each server it no longer has keep the workspace; and of
    /// each agent whose delegation it withdraws (`withdrawn`). `admitted` is
    /// the person an admission lets in. Whether it wrote any.
    fn cut_standing_taken(
        &self,
        doc: &mut CachedDocument,
        before: &[automerge::ChangeHash],
        key: &dyn DeviceSigner,
        (admitted, withdrawn): (Option<[u8; 32]>, &BTreeSet<[u8; 32]>),
    ) -> Result<bool, String> {
        use crate::standing::{self, Standing};
        let held = self
            .core
            .workspace_doc
            .as_ref()
            .ok_or("missing workspace")?;
        let workspace = &self.core.workspace;
        let was = Standing::all(held.workspace_policy(workspace));
        // An admission gives standing to the person it admits and takes none from anyone: of a
        // newcomer it cuts nothing, and the membership it leaves is not replayed to find that
        // out, which would read every member's operation for each one let in.
        let newcomer = admitted.is_some_and(|person| !was.contains_key(&hex::encode(person)));
        let lost: Vec<(String, Standing)> = if newcomer {
            Vec::new()
        } else {
            let is = Standing::all(&crate::members::replay(doc, workspace));
            was.into_iter()
                .filter(|(person, prior)| {
                    !prior.kept_by(&is.get(person).cloned().unwrap_or_default())
                })
                .collect()
        };
        let id = |subject: &[u8; 32]| {
            let mut hasher = blake3::Hasher::new_derive_key("tilo standing cut v1");
            for head in before {
                hasher.update(&head.0);
            }
            hasher.update(subject);
            hasher.update(&key.device_public_key());
            hex::encode(&hasher.finalize().as_bytes()[..16])
        };
        let mut wrote = false;
        for (person, prior) in lost {
            let Ok(bytes) = hex::decode(&person) else {
                tracing::warn!(
                    person = %person,
                    "a standing a change takes away is keyed by no key; its devices are not reached"
                );
                continue;
            };
            let Ok(root) = <[u8; 32]>::try_from(bytes) else {
                tracing::warn!(
                    person = %person,
                    "a standing a change takes away is keyed by something other than a key; its devices are not reached"
                );
                continue;
            };
            let taken = held
                .identities()
                .values()
                .filter_map(|row| row.as_ref().ok())
                .filter(|row| row.device_cert.user_public_key == root)
                .map(|row| {
                    let device = row.device_cert.device_public_key;
                    (device, self.taken_from(&device))
                })
                .collect();
            standing::write(doc, &root, &id(&root), &prior, &taken)?;
            wrote = true;
        }
        let kept: BTreeSet<[u8; 32]> = super::keeping_devices_of(doc)
            .iter()
            .map(|hint| hint.host.device_public_key)
            .collect();
        let taken_out: BTreeSet<[u8; 32]> = super::keeping_devices_of(held)
            .iter()
            .map(|hint| hint.host.device_public_key)
            .filter(|server| !kept.contains(server))
            .collect();
        for server in taken_out {
            let taken = std::collections::BTreeMap::from([(server, self.taken_from(&server))]);
            standing::write(doc, &server, &id(&server), &Standing::default(), &taken)?;
            wrote = true;
        }
        for agent in withdrawn {
            let taken = std::collections::BTreeMap::from([(*agent, self.taken_from(agent))]);
            standing::write(doc, agent, &id(agent), &Standing::default(), &taken)?;
            wrote = true;
        }
        Ok(wrote)
    }

    /// Write `changes` to the workspace's membership as `key`'s device, and
    /// take them in as every member will. Whether the workspace changed: no
    /// change writes nothing.
    pub(super) fn write_changes(
        &mut self,
        mut doc: CachedDocument,
        changes: Vec<tilo_action_policy::Change>,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        if changes.is_empty() {
            return Ok(false);
        }
        doc.set_actor(self.workspace_actor_of(key));
        let before = doc.get_heads();
        self.write_membership(
            doc,
            &before,
            key,
            now,
            Some(crate::members::MembershipOpCommand::Project { changes }),
        )
    }

    /// Record `command`, this device's membership change, as an operation on
    /// the log every device replays, signing what its change writes before it. A change its
    /// grants do not allow is refused here.
    fn record_membership(
        &self,
        doc: &mut CachedDocument,
        key: &dyn DeviceSigner,
        now: SystemTime,
        command: crate::members::MembershipOpCommand,
    ) -> Result<(), String> {
        use crate::members::{self, SignedMembershipOp};
        let workspace = self.core.workspace.clone();
        let cert = self.signing_certificate(doc, &key.device_public_key(), now)?;
        let op = SignedMembershipOp::signed_writing(
            &workspace,
            &cert,
            key,
            (members::heads_of(doc, &workspace), now_ns(now)),
            command,
            Some(members::op::pending_writes(doc)?),
        )?;
        // Decided as every device replaying the log decides it: against the membership its
        // operations make, never the policy admission reads beside them.
        if let Some(why) = members::refused(doc, &members::stored(doc, &workspace), &op) {
            return Err(why);
        }
        members::put_op(doc, &op)?;
        Ok(())
    }

    /// The certificate `device` signs a membership operation of `doc` as: the
    /// one the workspace holds of it, or, for a device enrolling itself, the
    /// one its own row in `doc` carries, which the change being signed wrote.
    /// Every receiver judges what the operation names by its author all the
    /// same.
    fn signing_certificate(
        &self,
        doc: &CachedDocument,
        device: &[u8; 32],
        now: SystemTime,
    ) -> Result<tilo_user_identity::DeviceCert, String> {
        match self.certificate(device, now) {
            Ok(cert) => Ok(cert.clone()),
            Err(error) => doc
                .identities()
                .get(&hex::encode(device))
                .and_then(|identity| identity.as_ref().ok())
                .map(|identity| identity.device_cert.clone())
                .filter(|cert| cert.device_public_key == *device)
                .ok_or_else(|| error.to_string()),
        }
    }

    /// Record the governance rows `doc` moved as this device's operation, signing what its change
    /// writes before it, so every receiver judges each by its author's role
    /// ([`crate::workspace::membership`]).
    pub(super) fn record_governance(
        &self,
        doc: &mut CachedDocument,
        mut rows: Vec<crate::workspace::GovernanceRow>,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<(), String> {
        use crate::members::{self, MembershipOpCommand, SignedMembershipOp};
        let workspace = self.core.workspace.clone();
        if rows.is_empty() {
            return Ok(());
        }
        rows.sort_unstable();
        let cert = self.signing_certificate(doc, &key.device_public_key(), now)?;
        let op = SignedMembershipOp::signed_writing(
            &workspace,
            &cert,
            key,
            (members::heads_of(doc, &workspace), now_ns(now)),
            MembershipOpCommand::Governance { rows },
            Some(members::op::pending_writes(doc)?),
        )?;
        members::put_op(doc, &op)?;
        Ok(())
    }

    /// Take in the certificates and revocations `doc`'s member identity
    /// rows prove.
    pub(super) fn import_device_rows(
        &mut self,
        doc: &CachedDocument,
        now: SystemTime,
    ) -> Result<bool, String> {
        let (certificates, revocations, changed) = backend::identities::import(
            doc,
            &self.core.certificates,
            &self.core.revocations,
            &self.core.owner,
            now,
        )
        .map_err(err)?;
        self.core.certificates = certificates.into();
        self.core.revocations = revocations;
        Ok(changed)
    }
}
