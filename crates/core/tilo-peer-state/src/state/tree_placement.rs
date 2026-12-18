//! A write of the workspace's files tree, decided against where the tree's own record places
//! each node and who reads each chunk ([`collab_types::tree_placement`]): what a receiver that
//! keeps the tree's own record decides beside the write's grants.
//!
//! A node whose readers changed moved to a chunk sealed to its new readers. The chunk it left
//! takes no further write of it but the deletion of its entry, so a build that does not know
//! the move, writing the node where its id says, is refused rather than carrying the change to
//! the people it was moved away from. A placement moves a node only into a chunk whose readers
//! are the file's readers as the workspace's policy has them, and a chunk sealed to readers
//! takes writes only under the set its listing names.

use automerge::Automerge;
use collab_types::tree_placement::{self, ChunkReaders};
use tilo_action_types::ActionKind;

use super::{Route, StatePeer, SystemTime};

impl StatePeer {
    /// The record chunk `chunk` of `app`'s files tree travels as, as the tree's own record this
    /// peer keeps lists who reads it.
    #[must_use]
    pub fn tree_chunk_record(&self, app: &str, chunk: u32) -> String {
        let readers = self
            .core
            .documents
            .get(&Route {
                app: app.into(),
                record: tree_placement::tree_chunk_record(0),
            })
            .map_or(ChunkReaders::Unlisted, |index| {
                tree_placement::chunk_readers(&*index.doc, chunk)
            });
        tree_placement::chunk_record(chunk, readers.set())
    }

    /// The reader set a write of `record`, a chunk of `app`'s files tree sealed to one, is
    /// sealed for, as the tree's own record this peer keeps lists it; `None` for any other
    /// record.
    #[must_use]
    pub fn tree_chunk_readers(&self, app: &str, record: &str) -> Option<String> {
        let (chunk, Some(_)) = tree_placement::chunk_of_record(record)? else {
            return None;
        };
        (self.tree_chunk_record(app, chunk) == record).then(|| {
            let index = self.core.documents.get(&Route {
                app: app.into(),
                record: tree_placement::tree_chunk_record(0),
            })?;
            tree_placement::chunk_readers(&*index.doc, chunk)
                .set()
                .map(str::to_owned)
        })?
    }

    /// Why the cleartext changes of `record` (read by `changes` only for a record of the tree,
    /// `None` when they do not parse), a record of the workspace's files tree read over `held`,
    /// are refused by where the tree places its nodes; `None` when they are not, or when
    /// `record` is no part of the tree.
    pub(super) fn tree_placement_refusal(
        &self,
        (app, record): (&str, &str),
        held: Option<&Automerge>,
        changes: impl FnOnce() -> Option<Vec<automerge::Change>>,
        now: SystemTime,
    ) -> Option<collab_types::ReceiptRefusal> {
        let (chunk, named) = tree_placement::chunk_of_record(record)?;
        let refused = || {
            Some(collab_types::tree_refusal(&collab_types::WrittenDocument {
                workspace: &self.core.workspace,
                app,
                document: record,
            }))
        };
        let Some(changes) = changes() else {
            return refused();
        };
        let writes = collab_types::receipt::tree_writes(record, held, &changes, false)?;
        if chunk == 0 {
            return self
                .index_placements_refused(held, &changes, writes.values(), now)
                .then(refused)
                .flatten();
        }
        let index = self.core.documents.get(&Route {
            app: app.into(),
            record: tree_placement::tree_chunk_record(0),
        });
        let index = index.map(|index| &*index.doc)?;
        // A chunk sealed to readers is written only as the set its listing names: a record of
        // the same chunk under other readers is no part of the tree.
        let listed = tree_placement::chunk_readers(index, chunk);
        let sealed_as = listed.set().map(collab_types::reader_set_name);
        if listed != ChunkReaders::Unlisted && sealed_as.as_deref() != named {
            return refused();
        }
        // A node placed in another chunk is written here only where its readers read this
        // chunk: the chunk a move takes it to, its write arriving before the placement does. The
        // chunk it left, read by others, takes none of it.
        let readers = match listed {
            ChunkReaders::Unlisted => ChunkReaders::Every,
            listed => listed,
        };
        let moved_away = writes.values().flat_map(|write| &write.kept).any(|node| {
            tree_placement::placed_chunk(index, node).is_some_and(|placed| placed != chunk)
                && !self.file_read_by(node, &readers, now)
        });
        if moved_away {
            return refused();
        }
        None
    }

    /// Whether changes of the tree's own record, read over `held` as `writes`, list a chunk or
    /// place a node where the workspace's policy refuses it: decided on the record as the
    /// changes leave it, so a placement into a chunk an earlier change of them lists reads that
    /// listing, and two listings of one chunk for different readers, which the record would
    /// keep side by side, are refused together.
    fn index_placements_refused<'a>(
        &self,
        held: Option<&Automerge>,
        changes: &[automerge::Change],
        writes: impl Iterator<Item = &'a collab_types::receipt::TreeWrite> + Clone,
        now: SystemTime,
    ) -> bool {
        use automerge::ReadDoc as _;
        let places = writes
            .clone()
            .any(|write| !write.placed.is_empty() || !write.listed.is_empty() || write.founds);
        if !places {
            return false;
        }
        let mut after = held.map_or_else(Automerge::new, Automerge::fork);
        if after.apply_changes(changes.iter().cloned()).is_err() {
            return true;
        }
        let listed: std::collections::BTreeSet<u32> = writes
            .clone()
            .flat_map(|write| write.listed.keys().copied())
            .collect();
        let chunks = after
            .get(automerge::ROOT, collab_types::receipt::FILES_TREE_CHUNKS)
            .ok()
            .flatten()
            .map(|(_, chunks)| chunks);
        let split = listed.iter().any(|chunk| {
            let all = chunks
                .as_ref()
                .and_then(|chunks| after.get_all(chunks, chunk.to_string()).ok())
                .unwrap_or_default();
            all.iter()
                .map(|(value, _)| ChunkReaders::of(value))
                .collect::<Vec<_>>()
                .windows(2)
                .any(|pair| matches!(pair, [a, b] if a != b))
        });
        split
            || writes
                .flat_map(|write| &write.placed)
                .any(|(node, placed)| {
                    !self.file_read_by(node, &tree_placement::chunk_readers(&after, *placed), now)
                })
    }

    /// The files of `app`'s tree whose readers the workspace's policy changed since they were
    /// placed, each with the reader set it is to move to (`None`: every member), when the person
    /// of root key `person` may change who reads them; none otherwise. A file the policy keeps
    /// from some members by denying them goes to a set of everyone but them, so a member who
    /// joins later reads it; one only some members are let into goes to a set of those people.
    #[must_use]
    pub fn tree_readers_due(
        &self,
        app: &str,
        person: &[u8; 32],
        now: SystemTime,
    ) -> Vec<(String, Option<String>)> {
        use tilo_action_policy::{Answer, roles};
        let governance = self.governance();
        let (Ok(policy), Ok(members)) =
            (governance.member_policy(), governance.current_members(now))
        else {
            return Vec::new();
        };
        let workspace = &self.core.workspace;
        let cx = tilo_action_policy::Context::at_time(now);
        let grants = policy
            .party(&hex::encode(person))
            .decide(
                &roles::governance_action(workspace, roles::governance::GRANT),
                roles::GOVERNANCE_KIND,
                &cx,
            )
            .answer
            == Answer::Allow;
        if !grants {
            return Vec::new();
        }
        let index = self.core.documents.get(&Route {
            app: app.into(),
            record: tree_placement::tree_chunk_record(0),
        });
        let placed = index
            .map(|index| tree_placement::placements(&*index.doc))
            .unwrap_or_default();
        let shared = policy.grants.iter().filter_map(|grant| {
            let node = grant.node.segments().last()?.id()?;
            (collab_types::node_scope(workspace, node) == grant.node).then(|| node.to_owned())
        });
        let nodes: std::collections::BTreeSet<String> =
            shared.chain(placed.keys().cloned()).collect();
        nodes
            .into_iter()
            .filter_map(|node| {
                let scope = collab_types::node_scope(workspace, &node);
                let (readers, kept): (Vec<[u8; 32]>, Vec<[u8; 32]>) =
                    members.iter().partition(|member| {
                        policy
                            .party(&hex::encode(member))
                            .decide(&scope, ActionKind::Read, &cx)
                            .answer
                            == Answer::Allow
                    });
                let denied = |member: &[u8; 32]| {
                    policy.grants.iter().any(|grant| {
                        grant.answer == Answer::Deny
                            && grant.node == scope
                            && grant.kinds.contains(ActionKind::Read)
                            && grant.grantee
                                == tilo_action_policy::Grantee::person(hex::encode(member))
                    })
                };
                // A file kept from the person themselves is moved by someone who reads it: this
                // device could not seal it to its readers.
                if kept.contains(person) {
                    return None;
                }
                let wanted = if kept.is_empty() {
                    None
                } else if kept.iter().all(denied) {
                    Some(collab_types::Readers::EveryoneBut(kept.into_iter().collect()).text())
                } else {
                    Some(collab_types::Readers::people(readers)?.text())
                };
                let current = placed.get(&node).and_then(|chunk| {
                    index.and_then(|index| {
                        tree_placement::chunk_readers(&*index.doc, *chunk)
                            .set()
                            .map(str::to_owned)
                    })
                });
                (wanted != current).then_some((node, wanted))
            })
            .collect()
    }

    /// What [`Self::tree_readers_due`] reads for `app`'s tree, as heads: the workspace's
    /// governance and the tree's own record. The answer is the same while these are.
    #[must_use]
    pub fn tree_readers_basis(&self, app: &str) -> Vec<automerge::ChangeHash> {
        let governance = self
            .core
            .workspace_doc
            .as_ref()
            .map(|doc| automerge::transaction::Transactable::base_heads(&**doc))
            .unwrap_or_default();
        let index = self
            .core
            .documents
            .get(&Route {
                app: app.into(),
                record: tree_placement::tree_chunk_record(0),
            })
            .map(|index| automerge::transaction::Transactable::base_heads(&*index.doc))
            .unwrap_or_default();
        governance.into_iter().chain(index).collect()
    }

    /// Whether the members who read `readers` are the members the workspace's policy lets read
    /// the tree's node `node` at `now`: every one of them, and no one else.
    fn file_read_by(&self, node: &str, readers: &ChunkReaders, now: SystemTime) -> bool {
        let readers = match readers {
            ChunkReaders::Every => collab_types::Readers::EveryMember,
            ChunkReaders::Set(text) => match tree_placement::tree_readers(text) {
                Some(readers) => readers,
                None => return false,
            },
            ChunkReaders::Unlisted | ChunkReaders::Unreadable => return false,
        };
        let governance = self.governance();
        let (Ok(policy), Ok(members)) =
            (governance.member_policy(), governance.current_members(now))
        else {
            return false;
        };
        let scope = collab_types::node_scope(&self.core.workspace, node);
        let cx = tilo_action_policy::Context::at_time(now);
        members.iter().all(|person| {
            let reads = policy
                .party(&hex::encode(person))
                .decide(&scope, ActionKind::Read, &cx)
                .answer
                == tilo_action_policy::Answer::Allow;
            reads == tree_placement::tree_readers_include(&readers, person)
        })
    }
}
