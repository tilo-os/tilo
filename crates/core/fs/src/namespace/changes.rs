//! The namespace document, announcing its own changes.
//!
//! Whatever keeps derived state in step with the namespace (the persister
//! that writes it to disk, the pinned-hydration worker) needs to learn that
//! it changed. Asking on a timer costs a wakeup per tick for the life of the
//! mount, whether anything happened or not. Announcing at each of
//! the dozens of mutation sites would be fragile: a site that forgets loses
//! a change from disk without a sound. So the document itself announces.
//!
//! Changing an Automerge document takes `&mut` access to it, and the only
//! `&mut` path to [`ChangeTrackedDoc`]'s document is its `DerefMut`, which
//! announces. Every edit, today's and tomorrow's, is therefore announced
//! by type. The few `&mut` operations that never move the heads (reading
//! them, saving, generating a sync message, looking up a change) are
//! inherent methods here, which method resolution picks before the deref,
//! so reads and saves stay quiet. Receiving a sync message announces only
//! when it brought changes: an idle exchange carries heads and nothing
//! else. A spurious announcement costs a subscriber one look at the heads;
//! a missed one would leave a change unpersisted, so anything new goes
//! through the deref and announces.
//!
//! Copies share the announcements. Transactional paths (checked restore,
//! the transaction coordinator) edit a clone of the live namespace and then
//! put the clone in its place (`*namespace = candidate`): the subscribers
//! must keep hearing from the namespace that took over, and must hear of the
//! replacement itself. So a clone announces on the same channel, and a
//! document announces when it is dropped, as the replaced one is.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use automerge::transaction::{CommitOptions, Transactable as _};
use automerge::{AutoCommit, ChangeHash};
use collab_types::FrameworkChange;
use fs_protocol::FileAction;
use tilo_actions::{ActionContext, Described, Did, GroupOf};
use tokio::sync::watch;

/// What the pending edits of one document of the tree did, and for whom: the change they become
/// names it ([`ChangeTrackedDoc::commit_named`]).
#[derive(Clone, Debug, Default)]
struct Naming {
    /// The document's id, as the change's entry names its resource.
    document: String,
    /// The first actions, up to what an entry holds.
    first: Vec<(Did, String)>,
    /// How many actions the edits are.
    count: u32,
    /// Every distinct verb among them.
    distinct: Vec<Did>,
    /// Whether every action named the first one's node: a file made and written, say, which
    /// that file's History lists.
    one_node: bool,
    /// Who they were done by and in which call: `None` for the person at this device.
    ambient: Option<ActionContext>,
    /// The process that did them, where the mount knows it: an editor's save during a copy is a
    /// step of its own, which Undo takes back apart from the copy.
    process: Option<u32>,
}

impl Naming {
    fn context(&self) -> Option<ActionContext> {
        let ((first, item), rest) = self.first.split_first()?;
        let described = if rest.is_empty() && self.count == 1 {
            Described::new(first.clone())
        } else {
            Described::new(Did::Group(GroupOf {
                members: self.first.iter().map(|(did, _)| did.clone()).collect(),
                count: self.count,
                distinct: self.distinct.clone(),
            }))
        };
        let described = if self.one_node {
            described.on(item.clone(), item.clone())
        } else {
            described
        };
        let context = fs_protocol::file_action::change_context(&self.document, described, None);
        Some(match &self.ambient {
            Some(ambient) => context.enriched_by(ambient),
            None => context,
        })
    }
}

/// An [`AutoCommit`] whose every mutable access is announced to
/// [`ChangeTrackedDoc::subscribe`]rs.
pub(super) struct ChangeTrackedDoc {
    doc: AutoCommit,
    /// What the edits not yet committed did, once one of them was a file action.
    naming: Option<Naming>,
    /// The person whose certified device this mount is, when it is one: who made what the
    /// document committed with no file action naming it (`None` for a bare mount, which is no
    /// person's).
    person: Option<tilo_actions::MemberId>,
    /// Moves on with every possible change. The value carries nothing: a
    /// subscriber learns "something may have changed since you last looked"
    /// and looks. Shared with every clone.
    changes: Arc<watch::Sender<()>>,
    /// Which state the document is in, unique in the process: moved on with every possible
    /// change, as [`Self::changes`] is, and the same in a copy only while neither changed. What
    /// keeps the tree on disk compares it to tell a document it kept is unchanged without
    /// reading the document's heads, so a write into one of a large tree's documents costs that
    /// document and not every one ([`Self::revision`]).
    revision: u64,
    /// The number of the last file action written into this document, and of the last one a
    /// change it committed holds: what the journal's frames say they cover
    /// ([`crate::kept_documents`]).
    written: u64,
    committed: u64,
    /// How many of the pending edits file actions made: edits beyond them are ones no file action
    /// the journal holds would make again.
    by_actions: usize,
    /// Whether a change this document committed holds edits no file action made, and is not in
    /// the journal yet: what keeps the tree writes it out whole rather than the actions.
    unjournaled: bool,
}

/// How many file actions one change of a document holds at most: a copy's window of files is
/// one change, each file made and written, up to a chunk's worth of files.
const ACTIONS_PER_CHANGE: usize = 2 * fs_protocol::tree::CHUNK_NODES;

/// The next [`ChangeTrackedDoc::revision`] of any document in the process.
pub(super) fn next_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl ChangeTrackedDoc {
    pub(super) fn new(doc: AutoCommit, person: Option<tilo_actions::MemberId>) -> Self {
        Self {
            doc,
            naming: None,
            person,
            changes: Arc::new(watch::Sender::new(())),
            revision: next_revision(),
            written: 0,
            committed: 0,
            by_actions: 0,
            unjournaled: false,
        }
    }

    /// A document announcing on `with`'s channel: one more record of the same namespace.
    pub(super) fn sharing(doc: AutoCommit, with: &Self) -> Self {
        Self {
            doc,
            naming: None,
            person: with.person.clone(),
            changes: Arc::clone(&with.changes),
            revision: next_revision(),
            written: 0,
            committed: 0,
            by_actions: 0,
            unjournaled: false,
        }
    }

    /// Write `action`, file action number `number`, into this document, the document
    /// `document` of the tree, done in `ambient` (who did it and in which call; `None`: the
    /// person at this device) by `process`. Edits of one writer gather into one change, as a
    /// folder copied in is one change per document; a different writer's edit, or another
    /// process's, closes the change first, so each change names only who made it and is one step
    /// of theirs.
    pub(super) fn write_action(
        &mut self,
        document: &str,
        action: &FileAction,
        (ambient, process): (Option<&ActionContext>, Option<u32>),
        (number, nodes): (u64, Option<&automerge::ObjId>),
    ) -> Result<(), tilo_actions::ActionError> {
        let closes = tracing::trace_span!("namespace.action.close_change").entered();
        if self.naming.as_ref().is_some_and(|naming| {
            naming.ambient.as_ref() != ambient
                || naming.process != process
                || usize::try_from(naming.count).unwrap_or(usize::MAX) >= ACTIONS_PER_CHANGE
        }) || self.doc.pending_ops() > self.by_actions
        {
            self.commit_named();
        }
        drop(closes);
        tracing::trace_span!("namespace.action.write").in_scope(|| match nodes {
            Some(nodes) => action.write_in(self, nodes),
            None => action.write(self),
        })?;
        let _names = tracing::trace_span!("namespace.action.name").entered();
        self.name(document, action.described().what, action.node(), ambient);
        if let Some(naming) = self.naming.as_mut() {
            naming.process = process;
        }
        self.by_actions = self.doc.pending_ops();
        self.written = self.written.max(number);
        Ok(())
    }

    /// Name what this document changed, and no file action wrote, as the tree's verb `verb`
    /// on `node`, done in `ambient`: the tree's own document founded as its root folder's
    /// making, or listing the chunk a new node is made in as that node's making. A member is
    /// granted these as the creating verbs they are part of, never as an edit of the whole
    /// document, which only owners may make of a document with an outbox.
    pub(super) fn name_as(
        &mut self,
        document: &str,
        verb: Did,
        node: &str,
        ambient: Option<&ActionContext>,
    ) {
        if self
            .naming
            .as_ref()
            .is_some_and(|naming| naming.ambient.as_ref() != ambient)
        {
            self.commit_named();
        }
        self.name(document, verb, node, ambient);
        self.by_actions = self.doc.pending_ops();
    }

    fn name(&mut self, document: &str, verb: Did, node: &str, ambient: Option<&ActionContext>) {
        let naming = self.naming.get_or_insert_with(|| Naming {
            document: document.to_owned(),
            ambient: ambient.cloned(),
            one_node: true,
            ..Naming::default()
        });
        naming.one_node &= naming.first.first().is_none_or(|(_, first)| first == node);
        if naming.first.len() < tilo_actions::entry::MAX_GROUP_MEMBERS {
            naming.first.push((verb.clone(), node.to_owned()));
        }
        naming.count = naming.count.saturating_add(1);
        if !naming.distinct.contains(&verb) {
            naming.distinct.push(verb);
        }
    }

    /// Tell subscribers the namespace may have changed: for state beside
    /// the document that subscribers also persist (sync progress).
    pub(super) fn announce(&self) {
        self.changes.send_modify(|()| {});
    }

    /// A receiver that sees every announcement made after this call.
    pub(super) fn subscribe(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }

    /// Write as `person`, under `actor`, from now on: what was committed before is named as it
    /// was written, and what the mount changed since is committed naming `person` — it was
    /// nobody's yet, and a change committed under the name the tree is leaving is refused by
    /// every holder that knows the device as `person`.
    pub(super) fn act_as(&mut self, person: tilo_actions::MemberId, actor: automerge::ActorId) {
        self.person = Some(person);
        self.commit_named();
        self.doc.set_actor(actor);
    }

    /// Take `doc` in place of this document, what it holds beyond its last change committed as
    /// the mount's edit ([`Self::commit_named`]): a record founded again holds what this one read
    /// as, written by the mount.
    pub(super) fn found_again(&mut self, doc: AutoCommit) {
        self.doc = doc;
        self.commit_named();
        self.revision = next_revision();
        self.announce();
    }

    /// Take `doc`'s place as the document, announcing it to the same
    /// subscribers: what a namespace that took a peer's document whole does,
    /// so the state kept beside it follows the document that replaced it.
    pub(super) fn replace_document(&mut self, mut doc: AutoCommit) {
        if doc.get_heads() != self.doc.get_heads() {
            self.doc = doc;
            self.revision = next_revision();
            self.announce();
        }
    }

    // Quiet `&mut` operations: none of these changes what the document
    // holds. (`get_heads` and the saves close a pending transaction, but
    // that transaction's edits were announced when they were made.) Closing
    // it is where the mount's edit becomes a change, so that is where it is
    // named as what it is.

    /// Commit what the document changed as a mount's edit of the tree: the
    /// change names what produced it, which no app action may have, as every change a device
    /// signs must ([`collab_types::check_claimed`]). What no file action named is the mount's
    /// person's own edit of the document; a bare mount is no person's and names nobody.
    ///
    /// A file action done before the mount learned whose device it is names no one in its
    /// ambient, and is committed as the person the mount knows now: a change that names nobody
    /// is refused wherever it is read, and the record it belongs to never goes out.
    pub(super) fn commit_named(&mut self) {
        let naming = self.naming.take();
        let pending = self.doc.pending_ops();
        if pending == 0 {
            self.by_actions = 0;
            return;
        }
        // Edits no file action made are kept by writing the change out, not by the actions.
        self.unjournaled |= pending > self.by_actions;
        self.by_actions = 0;
        self.committed = self.written;
        let messages = tracing::trace_span!("namespace.change_message").entered();
        let mut naming = naming.and_then(|naming| naming.context());
        if let Some(context) = naming.as_mut()
            && context.invoker.is_none()
        {
            context.invoker = self.person.clone().map(tilo_actions::ActionInvoker::member);
        }
        let message = naming
            .and_then(|context| context.entry_in(&self.doc))
            .unwrap_or_else(|| match &self.person {
                Some(person) => tilo_actions::ActionContext::whole_edit_by(
                    &tilo_actions::Acting::member(person.clone()),
                    &self.doc,
                ),
                None => FrameworkChange::Native.change_message(),
            });
        drop(messages);
        let _commits = tracing::trace_span!("namespace.commit").entered();
        self.doc
            .commit_with(CommitOptions::default().with_message(message));
    }

    /// Which state the document is in: two reads that answer the same revision read the same
    /// heads, and an edit moves it on.
    pub(super) const fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the document's changes name a person: what `act_as` makes them name, and what a
    /// change of the mount made before it cannot.
    pub(super) const fn named(&self) -> bool {
        self.person.is_some()
    }

    /// Whether the document holds an edit the file actions written into it since its journal
    /// last took it do not make again: one made outside a file action, pending or committed.
    pub(super) fn holds_unjournaled(&self) -> bool {
        self.unjournaled || self.doc.pending_ops() > self.by_actions
    }

    /// The number of the last file action the changes this document committed hold: what a
    /// frame of its changes covers, read once every edit is committed.
    pub(super) const fn committed_action(&self) -> u64 {
        self.committed
    }

    /// The journal took every change this document committed.
    pub(super) const fn journaled(&mut self) {
        self.unjournaled = false;
    }

    pub(super) fn get_heads(&mut self) -> Vec<ChangeHash> {
        self.commit_named();
        self.doc.get_heads()
    }

    pub(super) fn save(&mut self) -> Vec<u8> {
        self.commit_named();
        self.doc.save()
    }

    pub(super) fn save_incremental(&mut self) -> Vec<u8> {
        self.commit_named();
        self.doc.save_incremental()
    }

    pub(super) fn save_after(&mut self, heads: &[ChangeHash]) -> Vec<u8> {
        self.commit_named();
        self.doc.save_after(heads)
    }

    /// Record the patches of the changes applied from now on: what a peer's
    /// delta touched, and only that, so derived state follows it without a
    /// walk over the document.
    pub(super) fn arm_patches(&mut self) {
        self.commit_named();
        self.doc.update_diff_cursor();
    }

    /// The patches of everything applied since [`Self::arm_patches`].
    /// The document re-arms past them, so [`Self::disarm_patches`] is what
    /// stops the log from growing again.
    pub(super) fn take_patches(&mut self) -> Vec<automerge::Patch> {
        self.commit_named();
        self.doc.diff_incremental()
    }

    pub(super) fn disarm_patches(&mut self) {
        self.commit_named();
        self.doc.reset_diff_cursor();
    }

    /// The changes this document holds beyond `heads`.
    pub(super) fn get_changes(&mut self, heads: &[ChangeHash]) -> Vec<automerge::Change> {
        self.commit_named();
        self.doc.get_changes(heads)
    }

    pub(super) fn has_change(&mut self, hash: &ChangeHash) -> bool {
        self.commit_named();
        self.doc.get_change_meta_by_hash(hash).is_some()
    }

    /// This document as far as it stands on `derived`'s founding alone: `None` when that
    /// founding is its only first change, else the document of the changes that build on
    /// nothing but it (`derived` itself when it does not hold it). A founding that is not the
    /// one the record derives is left out, with everything built on it: a mount named its root
    /// before its workspace said whose device it was, and no workspace admits what stands on
    /// that. What builds on the derived founding alone stays — the workspace's own history
    /// among it — so what the record reads as is written again over it as a change of the
    /// mount's, never over the founding alone. Only `named` may leave a founding out, since
    /// what it reads as must be written again by someone.
    pub(super) fn founded_apart(
        &mut self,
        mut derived: AutoCommit,
        named: bool,
    ) -> Result<Option<AutoCommit>, automerge::AutomergeError> {
        let Some(founding) = derived.get_heads().first().copied() else {
            return Ok(None);
        };
        let founding = &founding;
        self.commit_named();
        let genesis = FrameworkChange::Genesis.change_message();
        let mut changes: Vec<(ChangeHash, Vec<ChangeHash>, bool)> = self
            .doc
            .get_changes_meta(&[])
            .into_iter()
            .map(|change| {
                // A founding that is not the one the record derives: a mount named its root
                // before its workspace said whose device it was.
                let stray =
                    change.hash != *founding && change.message.as_deref() == Some(genesis.as_str());
                (change.hash, change.deps, stray)
            })
            .collect();
        let refused_line = named && changes.iter().any(|(_, _, stray)| *stray);
        // The refused founding goes, and with it what depends on it: the changes after this
        // that name it in their dependencies are never reached by the closure below, which
        // walks only what builds on the founding the record derives.
        changes.retain(|(_, _, stray)| !*stray);
        let another_founding = changes
            .iter()
            .any(|(hash, deps, _)| deps.is_empty() && hash != founding);
        if !another_founding && !refused_line {
            return Ok(None);
        }
        if !changes.iter().any(|(hash, _, _)| hash == founding) {
            return Ok(Some(derived));
        }
        // The changes that build on the founding alone, whatever order they were listed in.
        let mut alone = std::collections::HashSet::from([*founding]);
        loop {
            let before = alone.len();
            changes.retain(|(hash, deps, _)| {
                let on_it = !deps.is_empty() && deps.iter().all(|dep| alone.contains(dep));
                if on_it {
                    alone.insert(*hash);
                }
                !on_it
            });
            if alone.len() == before {
                break;
            }
        }
        let built_on: std::collections::HashSet<ChangeHash> = alone
            .iter()
            .filter_map(|hash| self.doc.get_change_meta_by_hash(hash).map(|meta| meta.deps))
            .flatten()
            .collect();
        let heads: Vec<ChangeHash> = alone.difference(&built_on).copied().collect();
        self.doc.fork_at(&heads).map(Some)
    }
}

impl Clone for ChangeTrackedDoc {
    /// A copy announces to this document's subscribers: it may take this
    /// one's place.
    fn clone(&self) -> Self {
        Self {
            doc: self.doc.clone(),
            naming: self.naming.clone(),
            person: self.person.clone(),
            changes: Arc::clone(&self.changes),
            revision: self.revision,
            written: self.written,
            committed: self.committed,
            by_actions: self.by_actions,
            unjournaled: self.unjournaled,
        }
    }
}

impl Drop for ChangeTrackedDoc {
    /// A document dropped may have been replaced by a copy holding other
    /// changes; subscribers look again.
    fn drop(&mut self) {
        self.announce();
    }
}

impl Deref for ChangeTrackedDoc {
    type Target = AutoCommit;

    fn deref(&self) -> &AutoCommit {
        &self.doc
    }
}

impl DerefMut for ChangeTrackedDoc {
    fn deref_mut(&mut self) -> &mut AutoCommit {
        self.revision = next_revision();
        self.announce();
        &mut self.doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use automerge::ROOT;
    use automerge::transaction::Transactable;

    #[test]
    fn edits_announce_and_reads_and_saves_do_not() {
        let mut doc = ChangeTrackedDoc::new(AutoCommit::new(), None);
        let mut changes = doc.subscribe();
        let _ = doc.get_heads();
        let _ = doc.save();
        let _ = doc.save_incremental();
        let heads = doc.get_heads();
        let _ = doc.save_after(&heads);
        assert!(
            !changes.has_changed().unwrap(),
            "a read or a save announced a change"
        );

        doc.put(&ROOT, "name", "value").unwrap();
        assert!(changes.has_changed().unwrap(), "an edit was not announced");
        changes.borrow_and_update();

        // A copy edited and put in the original's place, as a transaction
        // commits: its edits and the replacement are announced, and the
        // subscription keeps working afterwards.
        let mut copy = doc.clone();
        copy.put(&ROOT, "other", "value").unwrap();
        assert!(
            changes.has_changed().unwrap(),
            "a copy's edit was not announced"
        );
        changes.borrow_and_update();
        doc = copy;
        assert!(
            changes.has_changed().unwrap(),
            "the replacement was not announced"
        );
        changes.borrow_and_update();
        doc.put(&ROOT, "after", "value").unwrap();
        assert!(
            changes.has_changed().unwrap(),
            "an edit after the replacement was not announced"
        );
    }
}
