//! The references the workspaces on this device hold, read and written through the daemon's
//! stores ([`tilo_session_search::references`]).
//!
//! The references are read away from the session's loop, and again whenever the change stream
//! says a record of this device moved; search takes what was last read.

use std::sync::Arc;

use tilo_session_search::references::{self, References, Store};

use crate::platform::records::{Changes, Reading, Watch};

/// The workspaces this device holds, as `view` reads them where the session has one, else as the
/// daemon's documents `reads` answer.
#[must_use]
pub fn held(
    view: Option<&Arc<crate::workspace_view::WorkspaceView>>,
    reads: Arc<collab_types::document_read::SharedPort>,
) -> Held {
    let Some(view) = view else {
        return Arc::new(move || reads.workspaces());
    };
    let view = Arc::clone(view);
    Arc::new(move || {
        view.workspaces()
            .into_iter()
            .map(|workspace| workspace.to_string())
            .collect()
    })
}

/// The workspaces this device holds, by their ids: what the references are read from.
pub type Held = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// The references the workspaces this device holds hold, read through the stores at `daemon` as
/// the device's person, again whenever `changes` says a record moved. `held` names those
/// workspaces, as the session knows them: a read does not ask the daemon that again.
#[must_use]
pub fn over(
    daemon: tilo_session_client::daemon_documents::DaemonShell,
    changes: Changes,
    held: Held,
) -> References {
    let store = store_at(daemon);
    let reading = Arc::clone(&store);
    let read = Reading::start(
        "tilo-search-references",
        changes.clone(),
        Watch::Any,
        move || references::read(&held(), reading.as_ref()),
        || {},
    );
    References::new(
        store,
        Arc::new(move || read.get()),
        Arc::new(move |here, id| {
            changes.note(here, references::REFERENCES_APP, id, false);
        }),
    )
}

/// The stores of the workspaces the daemon `daemon` holds, asked on the session's link to it.
fn store_at(daemon: tilo_session_client::daemon_documents::DaemonShell) -> Arc<Store> {
    use runtime_collab::wire::shell::{ShellCall, ShellReply};
    Arc::new(move |workspace, app, command| {
        let command = serde_json::to_string(command).map_err(|error| error.to_string())?;
        match daemon.ask_blocking(ShellCall::Resources {
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            command,
        })? {
            ShellReply::Resources(reply) => serde_json::from_str(&reply?)
                .map_err(|error| format!("the store's answer does not read: {error}")),
            other => Err(format!(
                "the daemon answered a resource command with {other:?}"
            )),
        }
    })
}

/// What a test brings: a note of a Rust app's records in a workspace the daemon holds, written as
/// the app's window writes it.
#[cfg(test)]
pub(crate) mod testing {
    use collab_types::store::wire::{Command, Reply};
    use collab_types::store::{Cell, Value};
    use tilo_resource_store::reference::Named;

    use crate::daemon_fixture::TestDaemon;

    pub(crate) use tilo_session_search::references::stamp;

    pub(crate) const NOTES: &str = "so.tilo.notes";

    /// What Notes' package declares: one kind of record, a note with a title.
    const NOTES_TYPES: &str = r#"{"format":2,"resources":[{"fields":[{"path":"title","type":"text"}],"kind":"notes.note","label":"Note","verbs":[{"id":"add","kind":"undoable"}],"version":1}]}"#;

    /// Run `command` on `app`'s records of `workspace` as the device's person, as a window of the
    /// app does.
    pub(crate) fn command(
        daemon: &TestDaemon,
        workspace: &str,
        app: &str,
        command: Command,
    ) -> Result<Reply, String> {
        let workspaces = daemon.workspaces().clone();
        let (workspace, app) = (workspace.to_owned(), app.to_owned());
        tilo_rt::app()
            .block_on(async move {
                workspaces
                    .own_resource_command(
                        &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                            ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
                        ),
                        &workspace,
                        &app,
                        command,
                        Vec::new(),
                    )
                    .await
            })
            .expect("the runtime runs")
    }

    /// A note of `workspace` called "Groceries", which Notes, installed on the device and run by
    /// the workspace, keeps in the workspace's store: the device's daemon and the session both
    /// know the types it declares, as installing it names them to each and the version the
    /// workspace runs is the one whose types its store declares.
    pub(crate) fn groceries(daemon: &TestDaemon, workspace: &str) -> Named {
        // What the store and the app host read is the compiled form's canonical bytes, so the
        // fixture is canonicalized rather than kept as one written spelling of it.
        let types =
            collab_types::surface::canonical_json(NOTES_TYPES).expect("the fixture is JSON");
        daemon
            .workspaces()
            .declare_package_surface(NOTES, types.as_bytes());
        tilo_app_host::register_package_surface(NOTES, types.as_bytes());
        tilo_rt::app()
            .block_on(tilo_workspace_service::workspaces::fixtures::runs_app(
                daemon.workspaces(),
                workspace,
                NOTES,
            ))
            .expect("the runtime runs")
            .expect("the workspace runs Notes");
        command(
            daemon,
            workspace,
            NOTES,
            Command::Put {
                kind: "notes.note".to_owned(),
                id: "groceries".to_owned(),
                resource: collab_types::store::Resource {
                    readers: collab_types::EVERY_MEMBER.to_owned(),
                    parent: None,
                    order: None,
                    fields: [(
                        "title".to_owned(),
                        Cell::One(Value::Text("Groceries".to_owned())),
                    )]
                    .into(),
                    read: None,
                },
                stamp: stamp("add"),
            },
        )
        .expect("the workspace keeps the note");
        Named {
            workspace: workspace.to_owned(),
            app: NOTES.to_owned(),
            record: "groceries".to_owned(),
            kind: "notes.note".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use collab_types::store::wire::{Command, Reply};
    use tilo_resource_store::reference;

    use tilo_session_search::references::{Bring, REFERENCES_APP};

    use super::testing::{NOTES, command, groceries, stamp};
    use super::{held, over};
    use crate::daemon_fixture::TestDaemon;

    const KITCHEN: &str = "6d1c1f36-0000-4000-8000-000000000001";
    const STUDIO: &str = "6d1c1f36-0000-4000-8000-000000000002";

    /// A record of a Rust app brought into another workspace is a reference there, named as the
    /// record is; taking the reference out again leaves the record as it was where it lives.
    #[test]
    fn a_brought_record_is_a_reference_whose_removal_leaves_the_record() {
        let daemon = TestDaemon::writing(&[KITCHEN, STUDIO]);
        let note = groceries(&daemon, KITCHEN);
        let references = over(daemon.shell(), daemon.changes(), held(None, daemon.reads()));
        let names = [
            (KITCHEN.to_owned(), "Kitchen".to_owned()),
            (STUDIO.to_owned(), "Studio".to_owned()),
        ];

        assert!(
            matches!(
                references.bring(STUDIO, KITCHEN, NOTES, "plans"),
                Err(Bring::Unreadable)
            ),
            "a record no one may read there is not brought"
        );
        references
            .bring(STUDIO, KITCHEN, NOTES, &note.record)
            .expect("brought here");
        tilo_test_env::wait_until("the reference is read", || {
            !references.rows(STUDIO, &names).is_empty()
        });
        let rows = references.rows(STUDIO, &names);
        let [row] = rows.as_slice() else {
            panic!("one reference: {rows:?}");
        };
        assert_eq!(row.id, note.id());
        let opens = row.opens.as_ref().expect("the person may read the note");
        assert_eq!(opens.title, "Groceries", "named as the record is");
        assert_eq!(
            (opens.workspace.as_str(), opens.from.as_deref()),
            (KITCHEN, Some("Kitchen"))
        );
        assert!(
            references.rows(KITCHEN, &names).is_empty(),
            "Kitchen holds the record itself"
        );

        // Only the verb that brings makes one: an app's own verb does not.
        let mut elsewhere = note.clone();
        elsewhere.record = "plans".to_owned();
        let unbrought = command(
            &daemon,
            STUDIO,
            REFERENCES_APP,
            Command::Put {
                kind: reference::KIND.to_owned(),
                id: elsewhere.id(),
                resource: collab_types::store::Resource {
                    readers: collab_types::EVERY_MEMBER.to_owned(),
                    parent: None,
                    order: None,
                    fields: elsewhere.fields(),
                    read: None,
                },
                stamp: stamp("add"),
            },
        );
        assert!(unbrought.is_err(), "{unbrought:?}");

        // Taken out again under the verb that removes one.
        references
            .remove(STUDIO, &note.id())
            .expect("the reference is taken out");
        tilo_test_env::wait_until("the removal is read", || {
            references.rows(STUDIO, &names).is_empty()
        });
        let kept = command(
            &daemon,
            KITCHEN,
            NOTES,
            Command::Get {
                kind: note.kind.clone(),
                id: note.record,
            },
        );
        let Ok(Reply::Resource(Some(kept))) = kept else {
            panic!("the note stays in Kitchen: {kept:?}");
        };
        assert_eq!(
            kept.scalar("title"),
            collab_types::store::Value::Text("Groceries".to_owned()),
            "as it was"
        );
    }
}
