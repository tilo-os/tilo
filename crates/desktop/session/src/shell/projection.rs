//! The workspace owns the real layout. The shell receives a reading of it
//! with this session's focused workspace, displays and window placements.
//! Each session writes its own projection once for all its displays. Putting
//! that projection into the synced shell record would multiply each row,
//! strip and place by the number of sessions that presented it.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use collab_types::store::wire::{Command, Reply};
use tilo_resource_store::{LocalPort, Port, RecordReader, Schema};
use tilolang_tilo::resources::{ResourceStore, kind_of};
use tilolang_tilo::tilolang::Compiled;

#[cfg(test)]
mod tests;

/// Keep the shell's preferences and actions on their ordinary workspace
/// port. A fresh projection leaves any previously synced copy untouched.
pub(super) fn store(packages: &[Compiled], workspace: Rc<dyn Port>) -> ResourceStore {
    let Some(shell) = packages.last() else {
        return ResourceStore::new(workspace);
    };
    let meta = &shell.meta;
    let Some(layout) = meta
        .types
        .iter()
        .find(|ty| ty.origin.as_deref() == Some("session.layout"))
    else {
        return ResourceStore::new(workspace);
    };
    let kinds = meta
        .types
        .iter()
        .filter(|ty| {
            ty.origin.as_deref().is_some_and(|origin| {
                origin == "session.layout" || origin.starts_with("session.layout_")
            })
        })
        .map(|ty| kind_of(&meta.app, &ty.name))
        .collect();
    ResourceStore::new(Rc::new(Projection {
        root: format!("root-{}", layout.id),
        kinds,
        local: LocalPort::in_memory(),
        workspace,
    }))
}

struct Projection {
    root: String,
    kinds: BTreeSet<String>,
    local: LocalPort,
    workspace: Rc<dyn Port>,
}

impl Projection {
    fn in_layout(&self, id: &str) -> bool {
        id == self.root
            || id
                .strip_prefix(&self.root)
                .is_some_and(|rest| rest.starts_with('/'))
    }

    /// The writer publishes the layout independently of a settings edit.
    /// Keep batches atomic and never send mixed writes to either destination.
    fn local_command(&self, command: &Command) -> Result<bool, String> {
        Ok(match command {
            Command::Put { id, .. }
            | Command::Remove { id, .. }
            | Command::Edit { id, .. }
            | Command::Get { id, .. }
            | Command::Content { id, .. }
            | Command::At { id, .. }
            | Command::Versions { id, .. }
            | Command::VersionEnd { id, .. }
            | Command::KindOf { id }
            | Command::Checkpoint { id, .. }
            | Command::Newest { within: id, .. }
            | Command::ChildrenAt { parent: id, .. } => self.in_layout(id),
            Command::Query(query)
            | Command::Positions { query, .. }
            | Command::PageAt { query, .. }
            | Command::Fields { query, .. } => self.kinds.contains(&query.kind),
            Command::Count { kind, .. }
            | Command::Values { kind, .. }
            | Command::Contents { kind, .. }
            | Command::Removed { kind, .. } => self.kinds.contains(kind),
            Command::Batch(commands) => {
                let mut local = None;
                for cmd in commands {
                    let here = self.local_command(cmd)?;
                    if local.is_some_and(|prior| prior != here) {
                        return Err(
                            "The desktop layout and shell settings need separate changes.".into(),
                        );
                    }
                    local = Some(here);
                }
                local.unwrap_or(false)
            }
            Command::MadeFrom { ids } => {
                let local = ids.first().is_some_and(|id| self.in_layout(id));
                if ids.iter().any(|id| self.in_layout(id) != local) {
                    return Err("The desktop layout and shell settings need separate reads.".into());
                }
                local
            }
            Command::Restore { resources, .. } | Command::ReviewRestore { resources, .. } => {
                if resources.iter().any(|(_, id)| self.in_layout(id)) {
                    return Err("The desktop layout is restored by the session.".into());
                }
                false
            }
            _ => false,
        })
    }
}

impl Port for Projection {
    fn command(&self, command: Command) -> Result<Reply, String> {
        if self.local_command(&command)? {
            self.local.command(command)
        } else {
            self.workspace.command(command)
        }
    }

    fn declare(&self, schema: Schema) {
        self.local.declare(schema.clone());
        self.workspace.declare(schema);
    }

    fn set_record_reader(&self, reader: Arc<dyn RecordReader>) {
        self.local.set_record_reader(Arc::clone(&reader));
        self.workspace.set_record_reader(reader);
    }

    fn moved(&self) {
        self.workspace.moved();
    }
}
