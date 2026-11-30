//! What this session reaches of the device's daemon on the shell link it was handed: the person's
//! workspaces' records, and an app's resources.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use tilo_desktop_model::WorkspaceId;
use ui::resource::{DocumentAsk, DocumentPort, DocumentRead};

use crate::landing::{Writing, Written};
use crate::workspace_view::WorkspaceView;

/// What the session's own roles read and write of the person's workspaces: the device's daemon
/// keeps them, and answers on the shell `link` it handed this session; and each write the daemon
/// takes, which the desktop reads its layouts again by.
pub(crate) fn session_documents(
    link: tilo_app_host::services::DeviceDaemon,
    runtime: tokio::runtime::Handle,
    deadline: std::time::Duration,
) -> (
    Arc<dyn tilo_peer_state::workspace_documents::DeviceDocuments>,
    Arc<dyn tilo_peer_state::workspace_documents::DeviceWrites>,
    tilo_session_client::daemon_documents::DaemonWritesFeed,
    tilo_session_client::daemon_documents::DaemonShell,
) {
    let (documents, writes, shell) = tilo_session_client::daemon_documents::on_shell(
        tilo_session_client::daemon_documents::DaemonShell::answering_within(
            link, runtime, deadline,
        ),
    );
    let feed = tilo_session_client::daemon_documents::DaemonWritesFeed::start(&shell);
    (documents, writes, feed, shell)
}

/// `command` of `app`'s resources in `workspace`, answered by the daemon as the device's person,
/// from a thread of its own that waits for the answer as long as the connection's deadline and no
/// longer: a daemon that never answers fails the command, saying so
/// ([`tilo_session_client::daemon_documents::DID_NOT_ANSWER`]), rather than holding the thread.
pub(crate) fn daemon_resource_command_waiting(
    shell: &tilo_session_client::daemon_documents::DaemonShell,
    workspace: String,
    app: String,
    command: &collab_types::store::wire::Command,
) -> Result<collab_types::store::wire::Reply, String> {
    use runtime_collab::wire::shell::{ShellCall, ShellReply};
    let command = serde_json::to_string(command)
        .map_err(|error| format!("a resource command does not encode: {error}"))?;
    match shell.ask_blocking(ShellCall::Resources {
        workspace,
        app,
        command,
    })? {
        ShellReply::Resources(answer) => serde_json::from_str(&answer?)
            .map_err(|error| format!("the daemon's answer does not read: {error}")),
        other => Err(format!("the daemon answered something else: {other:?}")),
    }
}

/// The workspaces the device's daemon holds, as the session reads and writes a record of theirs
/// itself — the record a window carries to another workspace — through a store on any thread
/// ([`Self::port`]).
#[derive(Clone)]
pub(crate) struct DeviceWorkspaces {
    /// How the person's workspaces stand on the device's daemon, which holds them.
    view: Arc<WorkspaceView>,
    /// The documents of the workspaces this device's service holds.
    reads: Arc<dyn tilo_peer_state::workspace_documents::DeviceDocuments>,
    /// What this device's service writes into a workspace's documents: where a write of the
    /// session's reaches the workspace, signed, sealed and kept as this device's.
    writes: Arc<dyn tilo_peer_state::workspace_documents::DeviceWrites>,
    /// The stream of record changes, told what the session wrote once the workspace took it.
    changes: crate::platform::records::Changes,
}

/// The session's records' way to the workspaces' copy: this device's service's own reads and
/// writes of it. Until the session holds the copy, every record is on its way and every write
/// waits for it.
struct EnginePort {
    /// The workspaces' copy once the session holds it, shared with the writes waiting for it.
    attached: Rc<RefCell<Option<Rc<DeviceWorkspaces>>>>,
    wake: tilo_service::Wake,
}

impl EnginePort {
    fn attached(&self) -> Option<Rc<DeviceWorkspaces>> {
        self.attached.borrow().clone()
    }
}

/// What the service holds of one document, as a store reads it.
fn wire_read(read: tilo_peer_state::workspace_documents::DocumentRead) -> DocumentRead {
    use tilo_peer_state::workspace_documents::DocumentRead as Held;
    match read {
        Held::Whole {
            revision,
            heads,
            bytes,
            hint,
        } => DocumentRead::Whole {
            revision,
            heads,
            bytes,
            hint,
        },
        Held::Changes {
            revision,
            heads,
            bytes,
        } => DocumentRead::Changes {
            revision,
            heads,
            bytes,
        },
        Held::Unchanged(revision) => DocumentRead::Unchanged(revision),
        Held::Absent => DocumentRead::Absent,
        Held::Pending => DocumentRead::Pending,
    }
}

impl DocumentPort for EnginePort {
    fn read(
        &self,
        app: &str,
        workspace: &str,
        reads: Option<Vec<DocumentAsk>>,
    ) -> Result<Vec<(String, DocumentRead)>, String> {
        let Some(attached) = self.attached() else {
            // Nothing reads before the session holds the workspaces: each record is on its way.
            return Ok(reads
                .unwrap_or_default()
                .into_iter()
                .map(|ask| (ask.id, DocumentRead::Pending))
                .collect());
        };
        let Some(reads) = reads else {
            return Ok(attached
                .reads
                .listing(workspace)?
                .into_iter()
                .filter(|listed| listed.address.app == app)
                .map(|listed| (listed.address.record, DocumentRead::Held))
                .collect());
        };
        reads
            .into_iter()
            .map(|ask| {
                let since: Option<Vec<[u8; 32]>> = ask.since;
                let read = attached
                    .reads
                    .read(workspace, app, &ask.id, since.as_deref())?;
                Ok((ask.id, wire_read(read)))
            })
            .collect()
    }

    fn write(
        &self,
        app: &str,
        workspace: &str,
        id: &str,
        kind: &str,
        changes: Vec<u8>,
    ) -> ui::resource::Written {
        let kind = kind.to_owned();
        let Some(room) = WorkspaceId::parse(workspace) else {
            let mut refused = Some(Err(format!("{workspace} names no workspace")));
            return Box::new(move |_| refused.take());
        };
        let key: DocumentKey = (workspace.to_owned(), app.to_owned(), id.to_owned());
        let wake = Arc::clone(&self.wake);
        let held = Rc::clone(&self.attached);
        let mut writing: Option<Writing> = None;
        Box::new(move |patience| {
            // A write made before the session holds the workspaces waits for them: what the
            // session keeps as it starts reaches the workspace once it is there.
            let attached = held.borrow().clone()?;
            if writing.is_none() {
                // A workspace the daemon does not hold yet (one still being founded) takes the
                // write once it does. The daemon writes it to the workspace's store as its
                // device, founding the record when the workspace holds none of it.
                if !attached.view.holds(room) {
                    return None;
                }
                let (writes, key, changes, kind) = (
                    Arc::clone(&attached.writes),
                    key.clone(),
                    changes.clone(),
                    kind.clone(),
                );
                writing = Some(Writing::write(Arc::clone(&wake), async move {
                    writes
                        .write(
                            &key.0,
                            &changes,
                            tilo_peer_state::workspace_documents::DocumentWriting {
                                app: &key.1,
                                kind: Some(&kind),
                                record: &key.2,
                            },
                        )
                        .await
                }));
            }
            let written = writing.as_mut()?.within(patience)?;
            Some(attached.written(&key, written))
        })
    }
}

impl DeviceWorkspaces {
    /// The way a store on this thread reads and writes these workspaces' records.
    pub(crate) fn port(&self) -> Rc<dyn DocumentPort> {
        Rc::new(EnginePort {
            attached: Rc::new(RefCell::new(Some(Rc::new(self.clone())))),
            wake: Arc::new(|| {}),
        })
    }

    /// Take what the write of `key` came to: the roles that follow records are told of a write the
    /// workspace took. This device's apps hear it from the daemon, as they hear a member's.
    fn written(
        &self,
        (workspace, app, record): &DocumentKey,
        written: Written,
    ) -> Result<(), String> {
        match written {
            Ok(()) => {
                self.changes.note(workspace, app, record, false);
                Ok(())
            }
            // A change the workspace's rules refuse is told to whoever wrote it (the write
            // answered with the typed refusal) and filed where the person's activity reads it.
            Err(error) => Err(error.to_string()),
        }
    }
}

/// A record, by workspace, app and wire record.
type DocumentKey = (String, String, String);

/// A document a service of the session keeps in a workspace: one other threads write too.
impl DeviceWorkspaces {
    /// The workspaces `view` says the daemon holds, read through `reads` and written through
    /// `writes`; a write the workspace took is noted on `changes`.
    pub(crate) fn new(
        view: Arc<WorkspaceView>,
        reads: Arc<dyn tilo_peer_state::workspace_documents::DeviceDocuments>,
        writes: Arc<dyn tilo_peer_state::workspace_documents::DeviceWrites>,
        changes: crate::platform::records::Changes,
    ) -> Self {
        Self {
            view,
            reads,
            writes,
            changes,
        }
    }
}
