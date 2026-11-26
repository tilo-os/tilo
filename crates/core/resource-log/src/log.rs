//! One log on one device: the resources it keeps, the order it has applied, and its own
//! entries the order has not reached yet.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::action::{Action, ApplyError, Apps, Committed, Edit, Tx, TxContext, Undo, refuse, run};
use crate::batch::{Batch, BatchHeader, EpochCertificate, Head};
use crate::entry::{Body, Entry, EntryHead, Sealer};
use crate::id::{DeviceKey, Hash, LogId, MemberId, Position, ResourceId, Signer, WorkspaceId};
use crate::state::{LogState, Resource};
use crate::text::CharSpan;
use crate::value::Value;
use crate::workspace::{Directories, Directory, Effect, Timeline, WithWorkspace};

/// What a device keeps of a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Keeps {
    /// Every resource.
    All,
    /// These resources (and the ones entries that touch them make).
    Part(BTreeSet<ResourceId>),
}

impl Keeps {
    pub fn is_all(&self) -> bool {
        matches!(self, Self::All)
    }

    pub fn contains(&self, id: ResourceId) -> bool {
        match self {
            Self::All => true,
            Self::Part(ids) => ids.contains(&id),
        }
    }

    /// Whether an entry that changes `touches` on `target` concerns this device.
    pub fn concerns(&self, target: ResourceId, touches: &[ResourceId]) -> bool {
        match self {
            Self::All => true,
            Self::Part(ids) => ids.contains(&target) || touches.iter().any(|t| ids.contains(t)),
        }
    }
}

/// What happened to one entry.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Outcome {
    /// Applied; these resources changed.
    Applied(BTreeSet<ResourceId>),
    /// Refused here and on every device, with the reason.
    Refused(String),
    /// Concerns nothing this device keeps.
    Skipped,
    /// Reads what this device does not keep; these kept resources must be fetched again.
    Stale(Vec<ResourceId>),
}

/// Why a batch or answer could not be taken.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum LogError {
    #[error("the batch starts after this log's head: batches between are missing")]
    NotNext,
    #[error("the batch is for the next place but does not continue this log's chain")]
    Conflicts,
    #[error("the batch's entries do not match it")]
    WrongEntries,
    #[error("the workspace log has not reached the batch's grants stamp {0}")]
    NeedWorkspace(Position),
    #[error("the batch's grants stamp {0} is before this device's copy of the grants")]
    StampTooOld(Position),
    #[error("the epoch certificate is not signed by a majority of servers")]
    BadCertificate,
    #[error("this log was not started")]
    NotStarted,
}

/// The services an apply needs.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub workspace: WorkspaceId,
    pub apps: &'a dyn Apps,
    pub sealer: &'a dyn Sealer,
}

/// An invocation, before it is an entry.
#[derive(Clone, Debug)]
pub struct Invocation {
    pub target: ResourceId,
    pub action: Action,
    pub args: Value,
    pub package: Option<Hash>,
    pub acting_for: Option<MemberId>,
    pub approver: Option<Arc<Signer>>,
    pub task: Option<ResourceId>,
    pub gesture: Option<u64>,
}

impl Invocation {
    pub fn new(target: ResourceId, action: Action) -> Self {
        Self {
            target,
            action,
            args: Value::Null,
            package: None,
            acting_for: None,
            approver: None,
            task: None,
            gesture: None,
        }
    }

    pub fn edit(target: ResourceId, edit: Edit) -> Self {
        Self::new(target, Action::Edit(edit))
    }

    pub fn verb(target: ResourceId, app: &str, name: &str, args: Value) -> Self {
        Self {
            args,
            ..Self::new(
                target,
                Action::Verb {
                    app: app.to_owned(),
                    name: name.to_owned(),
                },
            )
        }
    }
}

struct Pending {
    entry: Entry,
    body: Body,
    applied: Option<Committed>,
    /// The workspace position whose grants it last ran under, `None` in the workspace log,
    /// which checks itself.
    grants: Option<Position>,
}

/// A log's checkpoint: what a device keeps of it at a position.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Checkpoint {
    pub log: LogId,
    pub head: Head,
    pub lamport: u64,
    pub keeps: Keeps,
    pub next_seq: u64,
    pub resources: Vec<Resource>,
}

/// One log on one device.
pub struct Log {
    pub id: LogId,
    /// Whether this is the workspace log, which checks its entries against itself.
    checks_itself: bool,
    state: LogState,
    keeps: Keeps,
    head: Head,
    stale: BTreeSet<ResourceId>,
    pending: Vec<Pending>,
    /// How many times a pending entry ran again because the order put another before it.
    replayed: u64,
    next_seq: u64,
    /// Entries this device admitted as origin that no batch carries yet.
    open: Vec<Entry>,
    open_grants: Position,
    /// Certificates for later epochs, adopted when the head reaches them.
    epochs: Vec<EpochCertificate>,
    /// This device's own entries since the last trim, by position, to send again if a new
    /// origin did not have them.
    own: Vec<(Position, Entry)>,
    /// In the workspace log, its members, devices, grants and servers over its positions,
    /// advanced by each entry's touched resources so no entry rebuilds them.
    timeline: Option<Timeline>,
    /// The position the timeline starts at: 0 when it was built entry by entry, else the
    /// position of the state it was rebuilt from.
    timeline_from: Position,
}

impl Log {
    pub fn new(id: LogId, keeps: Keeps, workspace_log: bool) -> Self {
        Self {
            id,
            checks_itself: workspace_log,
            state: LogState::new(id),
            keeps,
            head: Head::default(),
            stale: BTreeSet::new(),
            pending: Vec::new(),
            replayed: 0,
            next_seq: 1,
            open: Vec::new(),
            open_grants: 0,
            epochs: Vec::new(),
            own: Vec::new(),
            timeline: workspace_log.then(Timeline::default),
            timeline_from: 0,
        }
    }

    /// The workspace log's timeline, and the position it starts at.
    pub fn timeline(&self) -> Option<(&Timeline, Position)> {
        self.timeline.as_ref().map(|t| (t, self.timeline_from))
    }

    /// The workspace log's directory just before `position`.
    fn own_directory(&self, workspace: WorkspaceId, position: Position) -> Option<Directory> {
        self.timeline
            .as_ref()
            .map(|t| t.at(workspace, self.id, position.saturating_sub(1)))
    }

    fn advance_timeline(&self, touched: &BTreeSet<ResourceId>, position: Position) {
        if let Some(t) = &self.timeline {
            t.advance(&self.state, touched, position);
        }
    }

    fn cut_timeline(&self, after: Position) {
        if let Some(t) = &self.timeline {
            t.truncate_after(after);
        }
    }

    fn rebuild_timeline(&mut self) {
        if let Some(t) = &self.timeline {
            t.rebuild(&self.state);
            self.timeline_from = self.state.position;
        }
    }

    pub fn state(&self) -> &LogState {
        &self.state
    }

    pub fn head(&self) -> Head {
        self.head
    }

    pub fn keeps(&self) -> &Keeps {
        &self.keeps
    }

    pub fn stale(&self) -> &BTreeSet<ResourceId> {
        &self.stale
    }

    /// How many times a pending entry of this device's ran again because the order put
    /// another before it.
    pub fn replayed(&self) -> u64 {
        self.replayed
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    pub fn pending_entries(&self) -> impl Iterator<Item = &Entry> {
        self.pending.iter().map(|p| &p.entry)
    }

    /// Adds resources to what this device keeps; they are fetched by the caller.
    pub fn keep(&mut self, ids: impl IntoIterator<Item = ResourceId>) {
        if let Keeps::Part(set) = &mut self.keeps {
            set.extend(ids);
        }
    }

    /// Drops resources this device keeps, to stay within its budget.
    pub fn forget(&mut self, ids: &[ResourceId]) {
        if let Keeps::Part(set) = &mut self.keeps {
            for id in ids {
                set.remove(id);
                self.state.forget(*id);
                self.stale.remove(id);
            }
        }
    }

    /// Drops one of this device's pending entries the origin refused, and returns the
    /// pending entries refused once it is gone; `None` when it was not pending.
    pub fn drop_pending(
        &mut self,
        id: Hash,
        directory: Option<&Directory>,
        env: Env<'_>,
    ) -> Option<Vec<(Entry, String)>> {
        let at = self.pending.iter().position(|p| p.entry.id() == id)?;
        self.unapply_pending();
        self.pending.remove(at);
        Some(self.reapply_pending(directory, env))
    }

    /// Sets the origin this log expects before its first batch.
    pub fn set_origin(&mut self, origin: DeviceKey) {
        if self.head.position == 0 && self.open.is_empty() {
            self.head.origin = origin;
        }
    }

    // ----- invoking -----

    /// Runs an invocation on this device, provisionally, and makes the entry to send.
    pub fn invoke(
        &mut self,
        signer: &Signer,
        member: MemberId,
        directory: Option<&Directory>,
        inv: Invocation,
        env: Env<'_>,
    ) -> Result<Entry, ApplyError> {
        let pending = self.invoke_inner(signer, member, directory, inv, env)?;
        let entry = pending.entry.clone();
        self.pending.push(pending);
        Ok(entry)
    }

    fn invoke_inner(
        &mut self,
        signer: &Signer,
        member: MemberId,
        directory: Option<&Directory>,
        inv: Invocation,
        env: Env<'_>,
    ) -> Result<Pending, ApplyError> {
        let seq = self.next_seq;
        let lamport = self.state.lamport.saturating_add(1);
        let position = self.provisional_position();
        let mut body = Body {
            target: inv.target,
            action: inv.action,
            package: inv.package,
            args: inv.args,
            lamport,
            touches: Vec::new(),
            approval: None,
            task: inv.task,
            gesture: inv.gesture,
        };
        if let Some(approver) = &inv.approver {
            body.approve(approver, env.workspace, self.id, member);
        }
        let genesis = self.is_genesis(position);
        // The workspace log checks itself: a device writing to it checks against its own
        // copy, including entries of its own not yet ordered.
        let own = if genesis {
            None
        } else {
            self.own_directory(env.workspace, position)
        };
        let directory = own.as_ref().or(directory);
        if !genesis {
            let directory = directory.ok_or_else(|| {
                ApplyError::Refused("this device has no workspace yet".to_owned())
            })?;
            check_author(directory, signer.device(), member, inv.acting_for)?;
        }
        let ctx = TxContext {
            log: self.id,
            position,
            device: signer.device(),
            seq,
            lamport,
        };
        let complete = self.keeps.is_all();
        let apps = WithWorkspace {
            workspace: env.workspace,
            apps: env.apps,
        };
        let mut tx = Tx::new(&mut self.state, ctx, complete);
        let run_result = run_checked(
            &mut tx,
            &apps,
            Checking {
                directory,
                workspace: env.workspace,
                genesis,
            },
            Caller {
                member,
                acting_for: inv.acting_for,
            },
            &body,
        );
        if let Err(e) = run_result.and_then(|()| run_checks(&tx, &apps)) {
            tx.rollback();
            return Err(e);
        }
        let touches: Vec<ResourceId> = tx.touched().iter().copied().collect();
        let applied = tx.commit();
        if genesis
            && Directory::from_state(env.workspace, &self.state)
                .device_member(signer.device())
                .is_none_or(|m| m != member)
        {
            applied.undo(&mut self.state);
            return refuse("a workspace's first entry makes its founder a member with this device");
        }
        self.advance_timeline(&applied.touched, position);
        body.touches = touches;
        self.next_seq = seq.saturating_add(1);
        let head = EntryHead {
            workspace: env.workspace,
            log: self.id,
            member,
            acting_for: inv.acting_for,
            seq,
        };
        let entry = Entry::new(signer, env.sealer, head, &body);
        let grants = if self.checks_itself {
            None
        } else {
            directory.map(|d| d.position)
        };
        Ok(Pending {
            entry,
            body,
            applied: Some(applied),
            grants,
        })
    }

    fn provisional_position(&self) -> Position {
        self.head
            .position
            .saturating_add(self.open.len() as u64)
            .saturating_add(self.pending.len() as u64)
            .saturating_add(1)
    }

    fn is_genesis(&self, position: Position) -> bool {
        self.checks_itself && position == 1
    }

    fn unapply_pending(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        for p in self.pending.iter_mut().rev() {
            if let Some(applied) = p.applied.take() {
                applied.undo(&mut self.state);
            }
        }
        self.cut_timeline(self.head.position.saturating_add(self.open.len() as u64));
    }

    /// Runs this device's pending entries again on top of the order. Entries now refused
    /// are dropped and returned.
    fn reapply_pending(
        &mut self,
        directory: Option<&Directory>,
        env: Env<'_>,
    ) -> Vec<(Entry, String)> {
        let mut refused = Vec::new();
        let pending = std::mem::take(&mut self.pending);
        self.replayed = self.replayed.saturating_add(pending.len() as u64);
        let base = self.head.position.saturating_add(self.open.len() as u64);
        for mut p in pending {
            let position = base
                .saturating_add(self.pending.len() as u64)
                .saturating_add(1);
            match self.run_entry(&p.entry, &p.body, position, directory, env) {
                Ok(applied) => {
                    p.applied = Some(applied);
                    p.grants = if self.checks_itself {
                        None
                    } else {
                        directory.map(|d| d.position)
                    };
                    self.pending.push(p);
                }
                Err(ApplyError::Refused(reason)) => refused.push((p.entry, reason)),
                Err(ApplyError::Missing(_)) => self.pending.push(p),
            }
        }
        refused
    }

    // ----- applying the order -----

    /// Runs one entry at `position`: the checks every device makes, then the action.
    fn run_entry(
        &mut self,
        entry: &Entry,
        body: &Body,
        position: Position,
        directory: Option<&Directory>,
        env: Env<'_>,
    ) -> Result<Committed, ApplyError> {
        let envelope = &entry.envelope;
        if envelope.log != self.id {
            return refuse("the entry is for another log");
        }
        if envelope.workspace != env.workspace {
            return refuse("the entry is for another workspace");
        }
        let genesis = self.is_genesis(position);
        let own = if genesis {
            None
        } else {
            self.own_directory(env.workspace, position)
        };
        let directory = own.as_ref().or(directory);
        if !genesis {
            let directory =
                directory.ok_or_else(|| ApplyError::Refused("no directory".to_owned()))?;
            check_author(
                directory,
                envelope.device,
                envelope.member,
                envelope.acting_for,
            )?;
        }
        let ctx = TxContext {
            log: self.id,
            position,
            device: envelope.device,
            seq: envelope.seq,
            lamport: body.lamport,
        };
        let apps = WithWorkspace {
            workspace: env.workspace,
            apps: env.apps,
        };
        let mut tx = Tx::new(&mut self.state, ctx, self.keeps.is_all());
        let result = run_checked(
            &mut tx,
            &apps,
            Checking {
                directory,
                workspace: env.workspace,
                genesis,
            },
            Caller {
                member: envelope.member,
                acting_for: envelope.acting_for,
            },
            body,
        )
        .and_then(|()| {
            let declared: BTreeSet<ResourceId> = body.touches.iter().copied().collect();
            if tx.touched().is_subset(&declared) {
                Ok(())
            } else {
                refuse("the action changed a resource its entry does not name")
            }
        })
        .and_then(|()| run_checks(&tx, &apps));
        if let Err(e) = result {
            tx.rollback();
            return Err(e);
        }
        let applied = tx.commit();
        if genesis
            && Directory::from_state(env.workspace, &self.state).device_member(envelope.device)
                != Some(envelope.member)
        {
            applied.undo(&mut self.state);
            return refuse("a workspace's first entry makes its founder a member with this device");
        }
        self.advance_timeline(&applied.touched, position);
        Ok(applied)
    }

    /// Applies one ordered entry. `body` is given when the caller already opened it.
    fn apply_ordered(
        &mut self,
        entry: &Entry,
        body: Option<Body>,
        position: Position,
        directory: Option<&Directory>,
        env: Env<'_>,
    ) -> Outcome {
        if !entry.is_signed() {
            return Outcome::Refused("the entry's signature does not check".to_owned());
        }
        let Some(body) = body.or_else(|| entry.open(env.sealer)) else {
            return Outcome::Refused("the entry's body does not open".to_owned());
        };
        if !self.keeps.concerns(body.target, &body.touches) {
            return Outcome::Skipped;
        }
        match self.run_entry(entry, &body, position, directory, env) {
            Ok(applied) => {
                if let Keeps::Part(set) = &mut self.keeps {
                    set.extend(applied.touched.iter().copied());
                }
                for id in &applied.touched {
                    self.stale.remove(id);
                }
                Outcome::Applied(applied.touched)
            }
            Err(ApplyError::Refused(reason)) => Outcome::Refused(reason),
            Err(ApplyError::Missing(_)) => {
                let stale: Vec<ResourceId> = std::iter::once(body.target)
                    .chain(body.touches.iter().copied())
                    .filter(|id| self.keeps.contains(*id))
                    .collect();
                self.stale.extend(stale.iter().copied());
                Outcome::Stale(stale)
            }
        }
    }

    /// A log with nothing ordered has only guessed its origin from placement, which a
    /// device that has not caught up with the workspace guesses wrong. The first batch's
    /// origin is taken when the workspace, as of the batch's stamp, names it a server; the
    /// workspace log's own first batch is checked by its founding entry instead.
    fn adopt_first_origin(&mut self, batch: &Batch, directories: &Directories) {
        let h = &batch.header;
        if self.head.position != 0
            || self.head.epoch != 0
            || h.epoch != 0
            || h.first != 1
            || h.origin == self.head.origin
        {
            return;
        }
        let server = self.checks_itself
            || directories
                .at(h.grants)
                .is_some_and(|d| d.is_server(h.origin));
        if server && batch.is_signed() {
            self.head.origin = h.origin;
        }
    }

    /// Applies a batch. `entries` holds each entry this device receives, `None` for those
    /// it does not (a device that keeps part of the log gets only the ones that concern
    /// it). Returns each entry's outcome, and this device's pending entries the order now
    /// refuses.
    pub fn apply_batch(
        &mut self,
        batch: &Batch,
        entries: &[Option<Entry>],
        directories: &Directories,
        env: Env<'_>,
    ) -> Result<Applied, LogError> {
        self.adopt_due_epoch(batch);
        self.adopt_first_origin(batch, directories);
        if !batch.follows(&self.head) {
            return Err(
                if batch.header.first > self.head.position.saturating_add(1) {
                    LogError::NotNext
                } else {
                    LogError::Conflicts
                },
            );
        }
        if entries.len() != batch.header.entries.len() {
            return Err(LogError::WrongEntries);
        }
        let directory = if self.checks_itself {
            None
        } else {
            let stamp = batch.header.grants;
            let missing = if stamp < directories.first() {
                LogError::StampTooOld(stamp)
            } else {
                LogError::NeedWorkspace(stamp)
            };
            Some(directories.at(stamp).ok_or(missing)?)
        };
        for (id, entry) in batch.header.entries.iter().zip(entries) {
            match entry {
                Some(e) if e.id() != *id => return Err(LogError::WrongEntries),
                None if self.keeps.is_all() => return Err(LogError::WrongEntries),
                _ => {}
            }
        }
        let mut outcomes = Vec::with_capacity(entries.len());
        let confirmed = self.confirm_own(
            batch,
            directory.as_deref().map(|d| d.position),
            &mut outcomes,
        );
        if confirmed == entries.len()
            || self.commute(
                batch,
                entries,
                confirmed,
                directory.as_deref(),
                env,
                &mut outcomes,
            )
        {
            self.head = batch.head();
            self.state.position = self.head.position;
            return Ok(Applied {
                outcomes,
                refused: Vec::new(),
            });
        }
        self.unapply_pending();
        for (i, (id, entry)) in batch
            .header
            .entries
            .iter()
            .zip(entries)
            .enumerate()
            .skip(confirmed)
        {
            let position = batch.header.first.saturating_add(i as u64);
            let own = self
                .pending
                .iter()
                .position(|p| p.entry.id() == *id)
                .map(|at| self.pending.remove(at));
            let outcome = match (own, entry) {
                (Some(p), _) => {
                    let outcome = self.apply_ordered(
                        &p.entry,
                        Some(p.body),
                        position,
                        directory.as_deref(),
                        env,
                    );
                    self.own.push((position, p.entry));
                    outcome
                }
                (None, Some(e)) => self.apply_ordered(e, None, position, directory.as_deref(), env),
                (None, None) => Outcome::Skipped,
            };
            outcomes.push((position, *id, outcome));
        }
        self.head = batch.head();
        self.state.position = self.head.position;
        let latest = directories.latest();
        let refused = self.reapply_pending(latest.as_deref(), env);
        Ok(Applied { outcomes, refused })
    }

    /// Confirms this device's own pending entries that open the batch, in the order it
    /// made them and under the grants they ran with: nothing came before them, so they are
    /// already applied as the order has them. Returns how many it confirmed.
    fn confirm_own(
        &mut self,
        batch: &Batch,
        grants: Option<Position>,
        outcomes: &mut Vec<(Position, Hash, Outcome)>,
    ) -> usize {
        let mut n = 0_usize;
        for (id, p) in batch.header.entries.iter().zip(&self.pending) {
            if p.entry.id() != *id || p.applied.is_none() || p.grants != grants {
                break;
            }
            n = n.saturating_add(1);
        }
        for (i, p) in self.pending.drain(..n).enumerate() {
            let position = batch.header.first.saturating_add(i as u64);
            let touched = p.applied.map(|a| a.touched).unwrap_or_default();
            outcomes.push((position, p.entry.id(), Outcome::Applied(touched)));
            self.own.push((position, p.entry));
        }
        n
    }

    /// Applies the rest of a batch, from `from`, on top of this device's pending entries
    /// without taking them back, when all of them are text splices that delete nothing
    /// the other side deletes, into types whose checks do not read text. Such splices
    /// commute: characters are placed by their ids, not by when they arrive, so the text
    /// ends as the order makes it. Returns false, having changed nothing, otherwise.
    fn commute(
        &mut self,
        batch: &Batch,
        entries: &[Option<Entry>],
        from: usize,
        directory: Option<&Directory>,
        env: Env<'_>,
        outcomes: &mut Vec<(Position, Hash, Outcome)>,
    ) -> bool {
        if self.checks_itself || self.pending.is_empty() {
            return false;
        }
        let apps = WithWorkspace {
            workspace: env.workspace,
            apps: env.apps,
        };
        let Some(ours) = self.pending_splices(&apps) else {
            return false;
        };
        let mut bodies = Vec::new();
        for (id, entry) in batch.header.entries.iter().zip(entries).skip(from) {
            let Some(body) = entry.as_ref().and_then(|e| e.open(env.sealer)) else {
                return false;
            };
            let mut deletes = Vec::new();
            let commutes = !self.pending.iter().any(|p| p.entry.id() == *id)
                && splices_only(&body.action, &mut deletes)
                && !deletes.iter().any(|d| ours.iter().any(|o| overlaps(d, o)))
                && !std::iter::once(body.target)
                    .chain(body.touches.iter().copied())
                    .any(|r| self.reads_text(&apps, r));
            if !commutes {
                return false;
            }
            bodies.push(body);
        }
        let mut last = BTreeMap::new();
        let theirs = batch
            .header
            .entries
            .iter()
            .zip(entries)
            .enumerate()
            .skip(from);
        for ((i, (id, entry)), body) in theirs.zip(bodies) {
            let Some(e) = entry else { continue };
            let position = batch.header.first.saturating_add(i as u64);
            let outcome = self.apply_ordered(e, Some(body), position, directory, env);
            if let Outcome::Applied(touched) = &outcome {
                last.extend(touched.iter().map(|r| (*r, position)));
            }
            outcomes.push((position, *id, outcome));
        }
        let base = batch.head().position.saturating_add(self.open.len() as u64);
        self.renumber_pending(base, last);
        true
    }

    /// What this device's pending entries delete, when every one of them is text splices
    /// that made no new field into types whose checks do not read text.
    fn pending_splices(&self, apps: &WithWorkspace<'_>) -> Option<Vec<CharSpan>> {
        let mut deletes = Vec::new();
        for p in &self.pending {
            let applied = p.applied.as_ref()?;
            if !splices_only(&p.body.action, &mut deletes) {
                return None;
            }
            for u in &applied.undo {
                match u {
                    Undo::Splice { id, new_field, .. }
                        if !*new_field && !self.reads_text(apps, *id) => {}
                    _ => return None,
                }
            }
        }
        Some(deletes)
    }

    fn reads_text(&self, apps: &WithWorkspace<'_>, id: ResourceId) -> bool {
        self.state
            .get(id)
            .is_some_and(|r| apps.check_reads_text(&r.resource_type))
    }

    /// Moves this device's pending entries after entries the order put before them:
    /// each now runs at a later position, so what they restore when taken back, and when
    /// the resources they touch last changed, follow. `last` holds where the order last
    /// changed each resource.
    fn renumber_pending(&mut self, base: Position, mut last: BTreeMap<ResourceId, Position>) {
        let mut touched = BTreeSet::new();
        for (k, p) in self.pending.iter_mut().enumerate() {
            let position = base.saturating_add(k as u64).saturating_add(1);
            let Some(applied) = &mut p.applied else {
                continue;
            };
            for u in &mut applied.undo {
                if let Undo::Splice { id, changed, .. } = u
                    && let Some(before) = last.get(id)
                {
                    *changed = *before;
                }
            }
            for id in &applied.touched {
                last.insert(*id, position);
                touched.insert(*id);
            }
        }
        for id in touched {
            if let Some(position) = last.get(&id) {
                self.state.mark_changed(id, *position);
            }
        }
    }

    // ----- the origin -----

    /// Admits an entry as this log's origin: the clear checks, then the entry applied at
    /// the next position. A refused entry gets no position.
    pub fn admit(
        &mut self,
        entry: Entry,
        directory: &Directory,
        env: Env<'_>,
    ) -> Result<Position, String> {
        if !entry.is_signed() {
            return Err("the entry's signature does not check".to_owned());
        }
        if !self.keeps.is_all() {
            return Err("an origin keeps its whole log".to_owned());
        }
        let position = self
            .head
            .position
            .saturating_add(self.open.len() as u64)
            .saturating_add(1);
        let body = entry
            .open(env.sealer)
            .ok_or("the entry's body does not open")?;
        let applied = self
            .run_entry(&entry, &body, position, Some(directory), env)
            .map_err(|e| match e {
                ApplyError::Refused(reason) => reason,
                ApplyError::Missing(_) => "the origin is missing resources".to_owned(),
            })?;
        drop(applied);
        if self.open.is_empty() {
            self.open_grants = if self.checks_itself {
                position.saturating_sub(1)
            } else {
                directory.position
            };
        }
        self.open.push(entry);
        self.state.position = position;
        Ok(position)
    }

    /// The workspace log position the open batch is stamped with, if one is open.
    pub fn open_grants(&self) -> Option<Position> {
        (!self.open.is_empty()).then_some(self.open_grants)
    }

    /// Signs the admitted entries as the next batch.
    pub fn cut(&mut self, origin: &Signer) -> Option<(Batch, Vec<Entry>)> {
        if self.open.is_empty() {
            return None;
        }
        let entries = std::mem::take(&mut self.open);
        let header = BatchHeader {
            log: self.id,
            epoch: self.head.epoch,
            origin: origin.device(),
            first: self.head.position.saturating_add(1),
            entries: entries.iter().map(Entry::id).collect(),
            grants: self.open_grants,
            prev: self.head.batch,
        };
        let batch = Batch::new(origin, header);
        self.head = batch.head();
        self.state.position = self.head.position;
        Some((batch, entries))
    }

    // ----- epochs -----

    /// Takes a certificate that moves this log to a new origin. When this device's head
    /// is past the position the new origin continues from, what it applied after that is
    /// void: everything it keeps is stale, and its own entries there are returned to send
    /// again. `None` when this log already had the certificate.
    pub fn adopt_epoch(
        &mut self,
        cert: &EpochCertificate,
        servers: &[DeviceKey],
    ) -> Result<Option<Vec<Entry>>, LogError> {
        if cert.log != self.id || !cert.is_valid(servers) {
            return Err(LogError::BadCertificate);
        }
        if cert.epoch <= self.head.epoch || self.epochs.iter().any(|c| c.epoch == cert.epoch) {
            return Ok(None);
        }
        if cert.position == self.head.position && cert.batch == self.head.batch {
            self.head = cert.head();
            return Ok(Some(Vec::new()));
        }
        if cert.position < self.head.position {
            let resend: Vec<Entry> = self
                .own
                .iter()
                .filter(|(p, _)| *p > cert.position)
                .map(|(_, e)| e.clone())
                .collect();
            self.own.retain(|(p, _)| *p <= cert.position);
            self.stale.extend(self.state.ids());
            self.head = cert.head();
            self.state.position = cert.position;
            return Ok(Some(resend));
        }
        self.epochs.push(cert.clone());
        Ok(Some(Vec::new()))
    }

    fn adopt_due_epoch(&mut self, batch: &Batch) {
        if batch.header.epoch <= self.head.epoch {
            return;
        }
        if let Some(at) = self.epochs.iter().position(|c| {
            c.epoch == batch.header.epoch
                && c.position == self.head.position
                && c.batch == self.head.batch
        }) {
            let cert = self.epochs.remove(at);
            self.head = cert.head();
        }
    }

    // ----- state from elsewhere -----

    /// Takes resources answered by a server at `head`. Resources this device keeps that
    /// the answer does not carry and that are older become stale.
    pub fn absorb(
        &mut self,
        head: Head,
        resources: Vec<Resource>,
        covers: Covers,
        directories: &Directories,
        env: Env<'_>,
    ) {
        if head.position < self.head.position {
            return;
        }
        let whole = covers == Covers::Whole;
        self.unapply_pending();
        if whole {
            self.state = LogState::new(self.id);
            self.keeps = Keeps::All;
            self.stale.clear();
        } else if head.position > self.head.position && covers != Covers::Since(self.head.position)
        {
            let carried: BTreeSet<ResourceId> = resources.iter().map(|r| r.id).collect();
            self.stale
                .extend(self.state.ids().filter(|id| !carried.contains(id)));
        }
        for r in resources {
            self.stale.remove(&r.id);
            if let Keeps::Part(set) = &mut self.keeps {
                set.insert(r.id);
            }
            self.state.put(r);
        }
        if head.position > self.head.position || whole {
            self.head = head;
        }
        self.state.position = self.head.position;
        // Resources from elsewhere carry no entries to advance by.
        self.rebuild_timeline();
        let latest = directories.latest();
        self.reapply_pending(latest.as_deref(), env);
    }

    /// Resources this device keeps that changed after `since`, at its head.
    pub fn changed_since(&self, since: Position) -> Vec<&Resource> {
        self.state
            .changed_since(since)
            .into_iter()
            .filter_map(|id| self.state.get(id))
            .collect()
    }

    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            log: self.id,
            head: self.head,
            lamport: self.state.lamport,
            keeps: self.keeps.clone(),
            next_seq: self.next_seq,
            resources: self.state.resources().cloned().collect(),
        }
    }

    pub fn from_checkpoint(checkpoint: Checkpoint, workspace_log: bool) -> Self {
        let mut log = Self::new(checkpoint.log, checkpoint.keeps, workspace_log);
        for r in checkpoint.resources {
            log.state.put(r);
        }
        log.state.lamport = log.state.lamport.max(checkpoint.lamport);
        log.state.position = checkpoint.head.position;
        log.head = checkpoint.head;
        log.next_seq = checkpoint.next_seq;
        log.rebuild_timeline();
        log
    }

    /// Forgets this device's own entries at or before `position`, once no epoch change can
    /// void them.
    pub fn trim_own(&mut self, position: Position) {
        self.own.retain(|(p, _)| *p > position);
    }
}

/// Which resources a state answer holds, and so what a device may conclude about the
/// ones it keeps that the answer leaves out.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Covers {
    /// Every resource of the log.
    Whole,
    /// Every resource the device keeps that changed after this position: the rest are
    /// still current at the answer's head.
    Since(Position),
    /// Only the resources asked for: the rest may have changed.
    Asked,
}

/// What applying a batch did.
#[derive(Debug, Default)]
pub struct Applied {
    pub outcomes: Vec<(Position, Hash, Outcome)>,
    /// This device's pending entries the order now refuses.
    pub refused: Vec<(Entry, String)>,
}

fn check_author(
    directory: &Directory,
    device: DeviceKey,
    member: MemberId,
    acting_for: Option<MemberId>,
) -> Result<(), ApplyError> {
    if directory.device_member(device) != Some(member) {
        return refuse("the device is not certified for the member");
    }
    if directory.acts_for(member) != acting_for {
        return refuse("an agent acts for its own person, and only an agent names one");
    }
    Ok(())
}

/// Checks every call's grant against the state as the action runs, then runs it.
/// Who an entry's calls are checked as.
#[derive(Clone, Copy)]
struct Caller {
    member: MemberId,
    acting_for: Option<MemberId>,
}

/// What an entry's calls are checked against.
#[derive(Clone, Copy)]
struct Checking<'a> {
    directory: Option<&'a Directory>,
    workspace: WorkspaceId,
    /// A workspace's founding entry, which has no grants to check against yet.
    genesis: bool,
}

fn run_checked(
    tx: &mut Tx<'_>,
    apps: &dyn Apps,
    checking: Checking<'_>,
    caller: Caller,
    body: &Body,
) -> Result<(), ApplyError> {
    let calls: Vec<(ResourceId, Action)> = match &body.action {
        Action::Group(calls) => calls.clone(),
        other => vec![(body.target, other.clone())],
    };
    let Caller { member, acting_for } = caller;
    let Checking {
        directory,
        workspace,
        genesis,
    } = checking;
    for (target, action) in &calls {
        if !genesis {
            let directory =
                directory.ok_or_else(|| ApplyError::Refused("no directory".to_owned()))?;
            for (on, name) in action.calls(*target) {
                let (chain, resource_type) = match (&action, tx.get(on)) {
                    (
                        Action::Edit(Edit::Start {
                            resource_type,
                            ancestors,
                            ..
                        }),
                        _,
                    ) => {
                        let mut chain = ancestors.clone();
                        chain.push(on);
                        (chain, resource_type.clone())
                    }
                    (_, Ok(r)) => {
                        let resource_type = r.resource_type.clone();
                        let mut chain = tx_ancestors(tx, on)?;
                        chain.push(on);
                        (chain, resource_type)
                    }
                    (_, Err(e)) => return Err(e),
                };
                match directory.decide_for(member, acting_for, &chain, &resource_type, &name) {
                    Effect::Allow => {}
                    Effect::Deny => return refuse(format!("not allowed: {name}")),
                    Effect::Ask => {
                        let asked = acting_for.unwrap_or(member);
                        let approved = body
                            .approval_valid(workspace, tx.context().log, member)
                            .and_then(|d| directory.device_member(d))
                            .is_some_and(|m| m == asked);
                        if !approved {
                            return refuse(format!("{name} needs to be approved"));
                        }
                    }
                }
            }
        }
        run(tx, apps, *target, action, body.package, &body.args)?;
    }
    Ok(())
}

fn tx_ancestors(tx: &Tx<'_>, id: ResourceId) -> Result<Vec<ResourceId>, ApplyError> {
    let mut up = Vec::new();
    let mut at = tx.get(id)?;
    loop {
        match &at.placement {
            crate::state::Placement::Root { ancestors } => {
                let mut out = ancestors.clone();
                up.reverse();
                out.extend(up);
                return Ok(out);
            }
            crate::state::Placement::Child { parent, .. } => {
                up.push(*parent);
                if up.len() > 4096 {
                    return refuse("the resource is nested too deep");
                }
                at = tx.get(*parent)?;
            }
        }
    }
}

fn run_checks(tx: &Tx<'_>, apps: &dyn Apps) -> Result<(), ApplyError> {
    for id in tx.touched() {
        if let Ok(r) = tx.get(*id)
            && !r.removed
        {
            apps.check(tx, r)?;
        }
    }
    Ok(())
}

/// Whether `action` is text splices only, adding what they delete to `deletes`.
fn splices_only(action: &Action, deletes: &mut Vec<CharSpan>) -> bool {
    match action {
        Action::Edit(Edit::Splice { delete, .. }) => {
            deletes.extend(delete.iter().copied());
            true
        }
        Action::Group(calls) => calls.iter().all(|(_, a)| splices_only(a, deletes)),
        _ => false,
    }
}

fn overlaps(a: &CharSpan, b: &CharSpan) -> bool {
    a.start.device == b.start.device
        && a.start.lamport < b.start.lamport.saturating_add(b.len)
        && b.start.lamport < a.start.lamport.saturating_add(a.len)
}
