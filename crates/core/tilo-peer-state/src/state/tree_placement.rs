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

use std::time::SystemTime;

use automerge::Automerge;
use collab_types::tree_placement::{self, ChunkReaders};
use tilo_action_types::ActionKind;

use super::Route;
use super::StatePeer;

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

    /// Why the cleartext changes of `record` (read by `changes` only for a record of the tree), a record of the workspace's files tree read over
    /// `held`, are refused by where the tree places its nodes; `None` when they are not, or when
    /// `record` is no part of the tree.
    pub(super) fn tree_placement_refusal(
        &self,
        (app, record): (&str, &str),
        held: Option<&Automerge>,
        changes: impl FnOnce() -> Vec<automerge::Change>,
        now: SystemTime,
    ) -> Option<collab_types::ReceiptRefusal> {
        let (chunk, named) = tree_placement::chunk_of_record(record)?;
        let writes = collab_types::receipt::tree_writes(record, held, &changes(), false)?;
        let refused = || {
            Some(collab_types::tree_refusal(&collab_types::WrittenDocument {
                workspace: &self.core.workspace,
                app,
                document: record,
            }))
        };
        if chunk == 0 {
            for write in writes.values() {
                for (node, placed) in &write.placed {
                    let readers = write.listed.get(placed).cloned().unwrap_or_else(|| {
                        held.map_or(ChunkReaders::Unlisted, |held| {
                            tree_placement::chunk_readers(held, *placed)
                        })
                    });
                    if !self.file_read_by(node, &readers, now) {
                        return refused();
                    }
                }
            }
            return None;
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
        let moved_away = writes.values().flat_map(|write| &write.kept).any(|node| {
            tree_placement::placed_chunk(index, node).is_some_and(|placed| placed != chunk)
        });
        if moved_away {
            return refused();
        }
        None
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
