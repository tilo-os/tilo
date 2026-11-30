//! The references the workspaces on this device hold to records of other workspaces, and the
//! bringing that puts one there.
//!
//! Bringing a record here is one write through the store of the workspace in front: a reference
//! ([`tilo_resource_store::reference`]) naming the record's workspace, app and id. No bytes move
//! between the two workspaces and no id is minted. The reference grants nothing: the record
//! opens where it lives, for whoever may read it there, and a member who may not finds the
//! reference unavailable. Moving a record is the store's `move`.
//!
//! The host runs the workspaces' stores and reads the references away from its loop, again
//! whenever a record of the device moved; search takes what was last read, and offers it as the
//! rows of [`tilo_desktop_search::providers::references`].

use std::sync::Arc;

use collab_types::store::wire::{Command, Reply};
use tilo_desktop_search::providers::references::{Opens, Reference};
use tilo_resource_store::reference::{self, Named};

/// A command on the store of a workspace this device holds, run as its person:
/// `(workspace, app, command)`.
pub type Store = dyn Fn(&str, &str, &Command) -> Result<Reply, String> + Send + Sync;

/// Every reference the workspaces this device holds hold, each by the workspace holding it, as
/// the host last read them.
pub type Read = dyn Fn() -> Arc<Vec<(String, Reference)>> + Send + Sync;

/// What hears that the reference `id` of the workspace `here` was written, so what follows the
/// workspace's records (the reading of the references among them) reads it again.
pub type Wrote = dyn Fn(&str, &str) + Send + Sync;

/// The app the shell keeps a workspace's references under: one for every app's records, since
/// the store places every reference of a workspace together.
pub const REFERENCES_APP: &str = tilo_desktop_model::ownership::DESKTOP_APP;

/// Why a record was not brought here.
#[derive(Debug)]
pub enum Bring {
    /// The person may not read it where it lives, or this device holds nothing of it.
    Unreadable,
    /// The workspace refused the reference, saying why.
    Refused(String),
}

/// A stamp of one invocation of the verb `verb`.
#[must_use]
pub fn stamp(verb: &str) -> tilo_resource_store::Stamp {
    tilo_resource_store::Stamp {
        invoked: String::new(),
        verb: verb.to_owned(),
        invocation: uuid::Uuid::new_v4().to_string(),
        ..tilo_resource_store::Stamp::default()
    }
}

/// The references the workspaces on this device hold, each by the workspace holding it.
pub struct References {
    store: Arc<Store>,
    read: Arc<Read>,
    wrote: Arc<Wrote>,
}

impl References {
    /// The references `read` last read, brought and taken out through `store`, each write told to
    /// `wrote`.
    #[must_use]
    pub fn new(store: Arc<Store>, read: Arc<Read>, wrote: Arc<Wrote>) -> Self {
        Self { store, read, wrote }
    }

    /// Bring the record `record` that the app `app` keeps in the workspace `from` into the
    /// workspace `here`: a reference to it there, put through that workspace's store under the
    /// verb that brings, as the device's person. The record is named by the kind its app keeps
    /// it as, which only someone who may read it there learns.
    ///
    /// # Errors
    /// [`Bring::Unreadable`] where the person may not read the record where it lives, else
    /// [`Bring::Refused`] with why the workspace refused the reference.
    pub fn bring(&self, here: &str, from: &str, app: &str, record: &str) -> Result<(), Bring> {
        let kind = collab_types::app_surface::Surfaces::process()
            .kinds_of(app)
            .into_iter()
            .find(|kind| {
                matches!(
                    (self.store)(
                        from,
                        app,
                        &Command::Get {
                            kind: kind.clone(),
                            id: record.to_owned(),
                        },
                    ),
                    Ok(Reply::Resource(Some(_)))
                )
            })
            .ok_or(Bring::Unreadable)?;
        let named = Named {
            workspace: from.to_owned(),
            app: app.to_owned(),
            record: record.to_owned(),
            kind,
        };
        self.write(
            here,
            &named.id(),
            &Command::Put {
                kind: reference::KIND.to_owned(),
                id: named.id(),
                resource: collab_types::store::Resource {
                    readers: collab_types::EVERY_MEMBER.to_owned(),
                    parent: None,
                    order: None,
                    fields: named.fields(),
                    read: None,
                },
                stamp: stamp(reference::BRING),
            },
        )
        .map_err(Bring::Refused)
    }

    /// Take the reference `id` out of the workspace `here` again, under the verb that removes
    /// one: the record it names stays as it is where it lives.
    ///
    /// # Errors
    /// The workspace refused the removal.
    pub fn remove(&self, here: &str, id: &str) -> Result<(), String> {
        self.write(
            here,
            id,
            &Command::Remove {
                kind: reference::KIND.to_owned(),
                id: id.to_owned(),
                stamp: stamp(reference::REMOVE),
            },
        )
    }

    /// Run `command` on the reference `id` of the workspace `here`, and tell the roles following
    /// the records of the write the workspace took.
    fn write(&self, here: &str, id: &str, command: &Command) -> Result<(), String> {
        (self.store)(here, REFERENCES_APP, command)?;
        (self.wrote)(here, id);
        Ok(())
    }

    /// The rows search shows of the references `workspace` holds, as last read, each saying the
    /// workspace its record lives in by its name in `names` (id, name).
    #[must_use]
    pub fn rows(&self, workspace: &str, names: &[(String, String)]) -> Vec<Reference> {
        (self.read)()
            .iter()
            .filter(|(here, _)| here == workspace)
            .map(|(_, row)| {
                let mut row = row.clone();
                if let Some(opens) = &mut row.opens {
                    opens.from = names
                        .iter()
                        .find(|(id, _)| *id == opens.workspace)
                        .map(|(_, name)| name.clone());
                }
                row
            })
            .collect()
    }
}

/// Every reference the workspaces `held` hold, read through `store`, each with what the person
/// may read of its record.
pub fn read(held: &[String], store: &Store) -> Vec<(String, Reference)> {
    let mut rows = Vec::new();
    for workspace in held {
        let mut query = collab_types::store::Query::of(reference::KIND, 200);
        loop {
            let page = match store(workspace, REFERENCES_APP, &Command::Query(query.clone())) {
                Ok(Reply::Page(page)) => page,
                Ok(other) => {
                    tracing::warn!(?other, workspace, "a workspace's references are not read");
                    break;
                }
                Err(error) => {
                    tracing::warn!(%error, workspace, "a workspace's references are not read");
                    break;
                }
            };
            for (id, indexed) in page.resources {
                if let Some(named) = Named::of(&indexed.fields) {
                    rows.push((
                        workspace.clone(),
                        Reference {
                            id,
                            opens: opens(named, store),
                        },
                    ));
                }
            }
            match page.next {
                Some(next) => query.after = Some(next),
                None => break,
            }
        }
    }
    rows
}

/// What a reference to `named` opens, where the person may read the record where it lives, as
/// that workspace's store decides for them, called by its name, else its kind; nothing where
/// they may not, or this device holds nothing of that workspace.
fn opens(named: Named, store: &Store) -> Option<Opens> {
    let read = store(
        &named.workspace,
        &named.app,
        &Command::Get {
            kind: named.kind.clone(),
            id: named.record.clone(),
        },
    );
    let Ok(Reply::Resource(Some(record))) = read else {
        return None;
    };
    Some(Opens {
        title: ["title", "name"]
            .iter()
            .find_map(|field| match record.scalar(field) {
                collab_types::store::Value::Text(name) if !name.trim().is_empty() => Some(name),
                _ => None,
            })
            .unwrap_or_else(|| named.kind.clone()),
        workspace: named.workspace,
        app: named.app,
        record: named.record,
        from: None,
    })
}
