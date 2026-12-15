//! Environment records, kept where Terminal keeps its own: as Terminal's documents in their
//! workspace's one store, which this device's workspace service holds and syncs.
//!
//! The runtime holds no connection to the workspace of its own. It asks the device's daemon,
//! which holds this device's workspaces, to read and write Terminal's documents for it (its
//! `terminalRecords` device action), naming the workspace the Terminal window runs for: a
//! workspace it cannot name is no workspace's, and the daemon refuses it. Each read takes the
//! record whole, and each change is written as the changes after what was read, so two processes
//! changing one record merge, and every change carries history and an author. Without the daemon
//! there is no record to read: the person is told so ([`RecordError::Unreachable`]), and nothing
//! is kept on the side.
//!
//! Each workspace has its own environments ([`crate::workspace`]). An app names a record by key
//! only ([`tilo_environment::is_record_key`]); the workspace and the owning app are fixed here,
//! never taken from a request.

pub(crate) mod line;

use std::path::{Path, PathBuf};

use automerge::ChangeHash;
use collab_types::store::wire::{Bytes, Command, RecordPage, RecordPages, Reply};
use tilo_capabilities::CapOverride;
use tilo_device_identity::login::TERMINAL_RECORDS;
use tilo_device_identity::login::daemon::DeviceActions;
use tilo_environment::{DEFAULT_NAME, DEFAULT_RECORD, Environment, is_record_key};
use tilo_resource::{AppNamed, Doc, Invoke, Replica, Resource};

use crate::images::Images;
use crate::workspace::Confinement;

pub const PRIMARY_WORKSPACE: &str = crate::workspace::PRIMARY;

/// What every environment record's document id starts with: Terminal keeps documents of its own
/// beside them.
const DOCUMENT_PREFIX: &str = "environment:";

/// How many bytes of changes one write carries: what fits a request line to the daemon once
/// written as base64.
const RUN_BYTES: usize = 512 * 1024;

/// Why a record could not be read or changed.
#[derive(Debug, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum RecordError {
    #[error("{0:?} does not name an environment record")]
    BadKey(String),
    #[error("there is no environment {0:?}")]
    Missing(String),
    #[error("the environment record could not be stored: {0}")]
    Store(String),
    #[error(
        "environments are kept in your workspace, and Tilo's device service that keeps it is not \
         running on this computer"
    )]
    Unreachable,
    #[error("the environment record is unreadable: {0}")]
    Model(String),
    #[error("{0}")]
    Refused(String),
    #[error("no environment can be created: {0}")]
    NoRuntime(String),
}

/// One record as the workspace holds it: its document, and the heads a change to it is written
/// after.
struct Held {
    doc: Doc,
    heads: Vec<ChangeHash>,
}

#[derive(Debug, Clone)]
pub struct Records {
    /// The device daemon's native endpoint, which keeps Terminal's documents.
    callback: Option<crate::store::Callback>,
    documents: PathBuf,
    workspace: String,
    confinement: Option<Confinement>,
    /// The person the daemon writes the records as, as its answers name them: whom each change
    /// made here names as its maker.
    person: std::sync::OnceLock<String>,
}

impl Records {
    /// The primary workspace's records, kept by the daemon at `documents`.
    pub fn at(documents: impl Into<PathBuf>) -> Self {
        Self {
            callback: None,
            documents: documents.into(),
            workspace: PRIMARY_WORKSPACE.to_owned(),
            confinement: None,
            person: std::sync::OnceLock::new(),
        }
    }

    /// The records of the workspace `store` is of
    /// ([`Store::for_workspace`](crate::store::Store::for_workspace)), held
    /// to its confinement: a grant of another workspace's files is refused,
    /// and one that reached the record anyway is not read.
    pub fn of(store: &crate::store::Store) -> Self {
        Self {
            callback: store.callback.clone(),
            documents: store.records_root().to_path_buf(),
            workspace: store.workspace_id().as_str().to_owned(),
            confinement: store.confinement(),
            person: std::sync::OnceLock::new(),
        }
    }

    /// The device daemon's native endpoint, which keeps Terminal's documents.
    pub fn documents(&self) -> &Path {
        &self.documents
    }

    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    fn is_primary(&self) -> bool {
        self.workspace == PRIMARY_WORKSPACE
    }

    /// Refuse what `after` was granted that `before` was not and the
    /// confinement does not admit.
    fn confined(&self, before: &[CapOverride], after: &[CapOverride]) -> Result<(), RecordError> {
        let Some(confinement) = &self.confinement else {
            return Ok(());
        };
        match after
            .iter()
            .filter(|grant| !before.contains(grant))
            .find(|grant| !confinement.admits(grant))
        {
            Some(CapOverride {
                scope: tilo_capabilities::Scope::FsPath(path),
                ..
            }) => Err(RecordError::Refused(confinement.refusal(path))),
            Some(_) => Err(RecordError::Refused(
                "that grant is not this workspace's".into(),
            )),
            None => Ok(()),
        }
    }

    /// The id of the document holding the record `key`, among Terminal's documents in the
    /// workspace.
    ///
    /// # Errors
    /// Returns [`RecordError::BadKey`] for a key that is not a record key.
    pub fn document_id(&self, key: &str) -> Result<String, RecordError> {
        check_key(key)?;
        Ok(format!("{DOCUMENT_PREFIX}{key}"))
    }

    fn ask(&self, command: &Command) -> Result<serde_json::Value, RecordError> {
        // Without a device of the person's there is no daemon to ask.
        if self.documents.as_os_str().is_empty() {
            return Err(RecordError::Unreachable);
        }
        let workspace = (!self.is_primary()).then_some(self.workspace.as_str());
        let mut args = serde_json::json!({ "workspace": workspace, "command": command });
        if let Some(callback) = &self.callback {
            callback.attach(&mut args);
        }
        DeviceActions::at(&self.documents)
            .ask(TERMINAL_RECORDS, args)
            .map_err(|refused| {
                if refused.not_running() {
                    tracing::info!(%refused, "ush: no daemon keeps Terminal's documents");
                    RecordError::Unreachable
                } else {
                    RecordError::Refused(refused.message)
                }
            })
    }

    /// Carry out `command` on Terminal's documents in this workspace, through the device's
    /// daemon. The primary workspace is no workspace the daemon knows, and it says so.
    fn command(&self, command: &Command) -> Result<Reply, RecordError> {
        let answer = match &self.callback {
            Some(crate::store::Callback::Setup(line)) => line.ask(command)?,
            _ => self.ask(command)?,
        };
        if let Some(person) = answer.get("person").and_then(serde_json::Value::as_str) {
            let _ = self.person.set(person.to_owned());
        }
        let reply = answer
            .get("reply")
            .cloned()
            .ok_or_else(|| RecordError::Store(format!("the daemon answered {answer}")))?;
        serde_json::from_value(reply).map_err(|e| RecordError::Store(e.to_string()))
    }

    /// The person the daemon writes the records as, asked of it once.
    fn person(&self) -> Result<&str, RecordError> {
        if self.person.get().is_none() {
            self.command(&Command::Records)?;
        }
        self.person
            .get()
            .map(String::as_str)
            .ok_or_else(|| RecordError::Store("the daemon named nobody it writes as".into()))
    }

    /// The record `key`'s changes past `after` as the workspace holds them, joined from every
    /// page, and the heads they bring it to: none of either for a record it holds nothing of.
    fn record_changes(
        &self,
        key: &str,
        after: &[[u8; 32]],
    ) -> Result<(Vec<u8>, Vec<[u8; 32]>), RecordError> {
        let record = self.document_id(key)?;
        let after: Vec<String> = after
            .iter()
            .map(|head| ChangeHash(*head).to_string())
            .collect();
        let (mut pages, mut from) = (RecordPages::default(), 0);
        loop {
            let reply = self.command(&Command::RecordChanges {
                record: Some(record.clone()),
                after: after.clone(),
                from,
            })?;
            match pages.join(reply) {
                Ok(RecordPage::From(next)) => from = next,
                Ok(RecordPage::Pending) => {
                    return Err(RecordError::Store(
                        "it is still on its way to this device; try again in a moment".into(),
                    ));
                }
                // The store holds no such record: it is new here.
                Ok(RecordPage::Absent) => return Ok((Vec::new(), Vec::new())),
                Ok(RecordPage::Done { changes, heads }) => {
                    let heads = heads
                        .iter()
                        .map(|head| head.parse::<ChangeHash>().map(|head| head.0))
                        .collect::<Result<_, _>>()
                        .map_err(|_| RecordError::Store("the workspace named no change".into()))?;
                    return Ok((changes, heads));
                }
                Err(reply) => {
                    return Err(RecordError::Store(format!(
                        "the workspace answered a read with {reply:?}"
                    )));
                }
            }
        }
    }

    fn read(&self, key: &str) -> Result<Option<Held>, RecordError> {
        let (changes, heads) = self.record_changes(key, &[])?;
        if heads.is_empty() {
            return Ok(None);
        }
        let mut doc = Doc::load(&changes).map_err(|e| RecordError::Model(e.to_string()))?;
        let heads = doc.get_heads();
        Ok(Some(Held { doc, heads }))
    }

    /// The heads the record `key` stands at, when they are not `heads`: what tells a holder of
    /// the record that it changed. `None` while it is unchanged.
    ///
    /// # Errors
    /// A bad key, or a workspace that could not be asked.
    pub fn changed_since(
        &self,
        key: &str,
        heads: &[[u8; 32]],
    ) -> Result<Option<Vec<[u8; 32]>>, RecordError> {
        let (_, now) = self.record_changes(key, heads)?;
        Ok((now.as_slice() != heads).then_some(now))
    }

    /// Write what `doc` holds after `stored`, or all of it, founding the record, with none.
    fn write(
        &self,
        key: &str,
        doc: &mut Doc,
        stored: Option<&[ChangeHash]>,
    ) -> Result<(), RecordError> {
        let changes = doc.save_after(stored.unwrap_or_default());
        if changes.is_empty() {
            return Ok(());
        }
        let record = self.document_id(key)?;
        let runs: Vec<&[u8]> = changes.chunks(RUN_BYTES).collect();
        for (index, run) in runs.iter().enumerate() {
            match self.command(&Command::RecordChange {
                record: Some(record.clone()),
                changes: Bytes(run.to_vec()),
                more: index < runs.len().saturating_sub(1),
                commit: None,
            })? {
                Reply::Written => {}
                other => {
                    return Err(RecordError::Store(format!(
                        "the workspace answered a write with {other:?}"
                    )));
                }
            }
        }
        Ok(())
    }

    fn load_current(&self, key: &str) -> Result<Option<Held>, RecordError> {
        let Some(mut held) = self.read(key)? else {
            return Ok(None);
        };
        let record = self.document_id(key)?;
        if tilo_resource::founding::bring_up_resource::<Environment>(
            &self.workspace,
            &record,
            &mut held.doc,
        )
        .map_err(|e| RecordError::Model(e.to_string()))?
        {
            self.write(key, &mut held.doc, Some(held.heads.as_slice()))?;
            held.heads = held.doc.get_heads();
        }
        Ok(Some(held))
    }

    pub fn load(&self, key: &str) -> Result<Option<Environment>, RecordError> {
        let Some(held) = self.load_current(key)? else {
            return Ok(None);
        };
        let mut environment =
            Environment::read(&held.doc).map_err(|e| RecordError::Model(e.to_string()))?;
        self.check_workspace(key, &environment)?;
        // A grant this workspace may not hold, written by a Tilo that did not refuse it,
        // is not read, so no session is built with it.
        if let Some(confinement) = &self.confinement {
            environment.grants.retain(|grant| confinement.admits(grant));
        }
        Ok(Some(environment))
    }

    /// A record here that names another workspace is not this one's to open.
    /// One that names none was made before environments belonged to a workspace.
    fn check_workspace(&self, key: &str, environment: &Environment) -> Result<(), RecordError> {
        let named =
            crate::workspace::WorkspaceId::of_record(environment).map_err(RecordError::Model)?;
        if environment.workspace.is_empty() || named.as_str() == self.workspace {
            Ok(())
        } else {
            Err(RecordError::Refused(format!(
                "the environment {key:?} kept with workspace {}'s belongs to workspace {named}",
                self.workspace
            )))
        }
    }

    /// Make the record `key` holding `env`, unless one exists; returns what
    /// the record holds afterwards. The record is made as this workspace's.
    ///
    /// # Errors
    /// Returns an error for a bad key, a grant the workspace may not hold, or a
    /// store that refuses the write.
    pub fn create(&self, key: &str, env: &Environment) -> Result<Environment, RecordError> {
        if self.load_current(key)?.is_some() {
            return self
                .load(key)?
                .ok_or_else(|| RecordError::Missing(key.to_owned()));
        }
        let env = Environment {
            workspace: self.workspace.clone(),
            ..env.clone()
        };
        self.confined(&[], &env.grants)?;
        // Made through the record's own verbs, as Terminal's: the workspace takes each change by
        // the verb it names, on the founding every holder derives of the record.
        let mut replica = Replica::<Environment>::from_doc(self.founded(key)?)
            .as_author(self.person()?)
            .in_app(tilo_environment::OWNER_APP_ID, "Terminal");
        let mut made = vec![Environment::MAKE.with((
            env.name.clone(),
            env.runtime.clone(),
            env.workspace.clone(),
        ))];
        for tool in &env.tools {
            for (arch, image) in &tool.images {
                made.push(Environment::ADD_TOOL.with((
                    tool.packages.clone(),
                    arch.clone(),
                    image.clone(),
                )));
            }
        }
        if !env.home_dir.is_empty() {
            made.push(Environment::SET_HOME.with(env.home_dir.clone()));
        }
        for grant in &env.grants {
            made.push(granting(grant)?);
        }
        for invoke in made {
            replica
                .apply_confirmed(invoke)
                .map_err(|e| RecordError::Refused(e.to_string()))?;
        }
        let made = replica
            .state()
            .map_err(|e| RecordError::Model(e.to_string()))?;
        self.write(key, replica.doc_mut(), None)?;
        Ok(made)
    }

    /// The record `key` as it is founded: the derived founding of its kind and id in this
    /// workspace, which every holder makes alike and the workspace admits only as that, then the
    /// record's initial content as the person's own edit of the record they made, as an app's
    /// record is founded.
    fn founded(&self, key: &str) -> Result<Doc, RecordError> {
        let model = |e: &dyn std::fmt::Display| RecordError::Model(e.to_string());
        let record = self.document_id(key)?;
        let containers = tilo_resource::founding::of_kind(&Environment::surface());
        let mut doc = Doc::new();
        let scope = tilo_resource::founding::Scope {
            workspace: &self.workspace,
            kind: Environment::KIND,
            id: &record,
        };
        let founding = tilo_resource::founding::chain(scope, Environment::VERSION, &containers)
            .map_err(|e| model(&e))?;
        tilo_automerge::ApplyIncoming::apply_incoming(&mut doc, founding).map_err(|e| model(&e))?;
        Environment::initialize(&mut doc).map_err(|e| model(&e))?;
        doc.commit_with(
            automerge::transaction::CommitOptions::default().with_message(
                tilo_actions::ActionContext::whole_edit_by(
                    &tilo_actions::Acting::person(self.person()?),
                    &doc,
                ),
            ),
        );
        Ok(doc)
    }

    /// Make the environment `key` of these records one of `into`'s: the record's whole
    /// history, forked under a writer of its own, with one more change naming `into`'s
    /// workspace as its own and its home and grants of this workspace's files as the same
    /// places in `into`'s. `rehome` names the path a path of this workspace's
    /// files takes in `into`'s, `None` for one outside them. File actions not carried out yet stay
    /// with the record they were asked of. Answers whether there was a record to branch.
    ///
    /// # Errors
    /// A bad key, a record `into` already holds, a grant `into` may not hold, or a store that
    /// refuses the write.
    pub fn branch_into(
        &self,
        key: &str,
        into: &Self,
        rehome: &dyn Fn(&str) -> Option<String>,
    ) -> Result<bool, RecordError> {
        let Some(mut held) = self.load_current(key)? else {
            return Ok(false);
        };
        if into.read(key)?.is_some() {
            return Err(RecordError::Refused(format!(
                "workspace {} has an environment {key:?} already",
                into.workspace
            )));
        }
        let mut doc = held.doc.fork();
        let mut environment =
            Environment::read(&doc).map_err(|e| RecordError::Model(e.to_string()))?;
        self.check_workspace(key, &environment)?;
        environment.workspace.clone_from(&into.workspace);
        if let Some(home) = rehome(&environment.home_dir) {
            environment.home_dir = home;
        }
        for grant in &mut environment.grants {
            let tilo_capabilities::Scope::FsPath(path) = &grant.scope else {
                continue;
            };
            let Some(moved) = rehome(path) else {
                continue;
            };
            let write = grant.access == tilo_capabilities::Access::Write;
            let made = tilo_environment::dir_grant(Path::new(&moved), write)
                .map_err(RecordError::Refused)?;
            grant.scope = made.scope;
            grant.id = made.id;
        }
        environment.files = tilo_environment::Environment::default().files;
        into.confined(&[], &environment.grants)?;
        environment
            .write_resource(&mut doc)
            .map_err(|e| RecordError::Model(e.to_string()))?;
        // The step that founds the record in the branch names the store's branch verb: the fork
        // keeps the history it was copied with, and this one step says where it is now.
        let step = collab_types::document::identity::branch_step(
            key,
            Environment::KIND,
            Environment::LABEL,
        );
        let message = step
            .entry_in(&doc)
            .ok_or_else(|| RecordError::Model("the branch's step names no entry".to_owned()))?;
        doc.commit_with(automerge::transaction::CommitOptions::default().with_message(message));
        into.write(key, &mut doc, None)?;
        Ok(true)
    }

    pub fn keys(&self) -> Result<Vec<String>, RecordError> {
        let reply = self.command(&Command::Records)?;
        let Reply::Ids(ids) = reply else {
            return Err(RecordError::Store(format!(
                "the workspace answered a listing with {reply:?}"
            )));
        };
        let prefix = DOCUMENT_PREFIX;
        let mut keys: Vec<String> = ids
            .into_iter()
            .filter_map(|id| Some(id.strip_prefix(prefix)?.to_owned()))
            .filter(|key| is_record_key(key))
            .filter(|key| self.load(key).ok().flatten().is_some())
            .collect();
        keys.sort();
        Ok(keys)
    }

    pub fn resolvable(&self, key: Option<&str>, images: &dyn Images) -> Result<(), RecordError> {
        let key = key.unwrap_or(DEFAULT_RECORD);
        if self.load(key)?.is_some() {
            return Ok(());
        }
        if key != DEFAULT_RECORD {
            return Err(RecordError::Missing(key.to_owned()));
        }
        images
            .current_runtime()
            .map(drop)
            .map_err(RecordError::NoRuntime)
    }

    /// The environment a session names, creating the default environment on
    /// first use with the system store's current `env-runtime`. Any other
    /// missing record is an error: only the default comes into being by
    /// being asked for.
    ///
    /// # Errors
    /// Returns an error when the record is missing (and not the default), no
    /// runtime is installed to create the default with, or the store fails.
    pub fn resolve(
        &self,
        key: Option<&str>,
        images: &dyn Images,
    ) -> Result<(String, Environment), RecordError> {
        let key = key.unwrap_or(DEFAULT_RECORD);
        if let Some(env) = self.load(key)? {
            return Ok((key.to_owned(), env));
        }
        if key != DEFAULT_RECORD {
            return Err(RecordError::Missing(key.to_owned()));
        }
        let (release, runtime) = images.current_runtime().map_err(RecordError::NoRuntime)?;
        let env = self.create(
            key,
            &Environment::new(
                DEFAULT_NAME,
                &release,
                tilo_environment::host_arch(),
                &runtime,
            ),
        )?;
        Ok((key.to_owned(), env))
    }

    pub fn apply(
        &self,
        key: &str,
        invoke: Invoke<Environment>,
    ) -> Result<Environment, RecordError> {
        let held = self
            .load_current(key)?
            .ok_or_else(|| RecordError::Missing(key.to_owned()))?;
        let mut replica = Replica::<Environment>::from_doc(held.doc)
            .as_author(self.person()?)
            .in_app(tilo_environment::OWNER_APP_ID, "Terminal");
        let before = replica
            .state()
            .map_err(|e| RecordError::Model(e.to_string()))?;
        self.check_workspace(key, &before)?;
        replica
            .apply_confirmed(invoke)
            .map_err(|e| RecordError::Refused(e.to_string()))?;
        let mut after = replica
            .state()
            .map_err(|e| RecordError::Model(e.to_string()))?;
        self.confined(&before.grants, &after.grants)?;
        self.write(key, replica.doc_mut(), Some(held.heads.as_slice()))?;
        if let Some(confinement) = &self.confinement {
            after.grants.retain(|grant| confinement.admits(grant));
        }
        Ok(after)
    }
}

/// The verb that grants what `grant` does: a directory, or a host.
fn granting(grant: &tilo_capabilities::CapOverride) -> Result<Invoke<Environment>, RecordError> {
    use tilo_capabilities::Access;
    use tilo_capabilities::Scope;
    match &grant.scope {
        Scope::FsPath(path) => {
            Ok(Environment::GRANT_DIR.with((path.clone(), grant.access == Access::Write)))
        }
        Scope::NetHost(host) => Ok(Environment::ALLOW_HOST.with(host.clone())),
        other => Err(RecordError::Refused(format!(
            "an environment is made granting a directory or a host, not {other:?}"
        ))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invoker {
    Person(String),
    Agent { agent: String, person: String },
}

impl Records {
    /// Open the record `key` as `invoker`, let `act` apply its actions to
    /// it, and write what they changed: one write, so a reader never sees
    /// half of what `act` did.
    ///
    /// # Errors
    /// What `act` returns (nothing is written then), or an error reading
    /// or writing the record.
    pub fn act<T>(
        &self,
        key: &str,
        invoker: &Invoker,
        act: impl FnOnce(&mut Replica<Environment, AppNamed>) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        self.act_within(key, invoker, None, act)
    }

    pub fn act_within<T>(
        &self,
        key: &str,
        invoker: &Invoker,
        run: Option<&crate::broker::RunGroup>,
        act: impl FnOnce(&mut Replica<Environment, AppNamed>) -> Result<T, RecordError>,
    ) -> Result<T, RecordError> {
        let held = self
            .load_current(key)?
            .ok_or_else(|| RecordError::Missing(key.to_owned()))?;
        let replica = Replica::<Environment>::from_doc(held.doc)
            .in_app(tilo_environment::OWNER_APP_ID, "Terminal");
        let replica = match invoker {
            Invoker::Person(person) => replica.as_author(person),
            Invoker::Agent { agent, person } => replica.as_agent_for(agent, person),
        };
        let mut replica = match run {
            Some(run) => replica.within_group(&run.id, &run.label, crate::broker::COMMAND_GROUP),
            None => replica,
        };
        let before = replica
            .state()
            .map_err(|e| RecordError::Model(e.to_string()))?;
        self.check_workspace(key, &before)?;
        let answer = act(&mut replica)?;
        if self.confinement.is_some() {
            let after = replica
                .state()
                .map_err(|e| RecordError::Model(e.to_string()))?;
            self.confined(&before.grants, &after.grants)?;
        }
        self.write(key, replica.doc_mut(), Some(held.heads.as_slice()))?;
        Ok(answer)
    }

    pub fn history(&self, key: &str) -> Result<Vec<tilo_resource::history::Version>, RecordError> {
        let mut held = self
            .load_current(key)?
            .ok_or_else(|| RecordError::Missing(key.to_owned()))?;
        Ok(tilo_resource::history::versions(&mut held.doc))
    }
}

fn check_key(key: &str) -> Result<(), RecordError> {
    if is_record_key(key) {
        Ok(())
    } else {
        Err(RecordError::BadKey(key.to_owned()))
    }
}

/// The device's daemon as it keeps Terminal's documents: its native endpoint answering the
/// `terminalRecords` device action as the daemon does, a command naming no workspace refused. For
/// tests, which run with no daemon.
#[cfg(any(test, feature = "test-workspace"))]
#[allow(
    clippy::expect_used,
    reason = "a fixture that cannot serve is a test that cannot run"
)]
pub mod testing {
    use std::collections::BTreeMap;
    use std::io::{BufRead as _, Write as _};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use tilo_files::native::socket;

    use automerge::AutoCommit;
    use collab_types::store::wire::{Bytes, Command, Reply};
    use serde_json::{Value, json};
    use tilo_automerge::ApplyIncoming as _;

    /// What the daemon says of a command naming no workspace.
    pub const NO_WORKSPACE: &str = "Terminal's environments and shells are a workspace's, and \
                                    this names none: open Terminal in a workspace";

    type Documents = Arc<Mutex<BTreeMap<(String, String), AutoCommit>>>;

    pub struct Workspace {
        socket: PathBuf,
        documents: Documents,
        stopping: Arc<AtomicBool>,
        served: Option<std::thread::JoinHandle<()>>,
    }

    impl Workspace {
        /// Answer the daemon's Terminal documents at `socket`, its native endpoint, until
        /// dropped.
        #[must_use]
        pub fn serve(socket: &Path) -> Self {
            Self::serving(socket, None)
        }

        /// [`Self::serve`], carrying a command that names no workspace out in `unnamed`, when
        /// one is named here, rather than refusing it as the daemon does.
        fn serving(socket: &Path, unnamed: Option<&'static str>) -> Self {
            if let Some(parent) = socket.parent() {
                std::fs::create_dir_all(parent).expect("the daemon socket's directory");
            }
            let listener = socket::bind(socket).expect("the daemon's socket");
            let documents = Documents::default();
            let stopping = Arc::new(AtomicBool::new(false));
            let served = {
                let (documents, stopping) = (Arc::clone(&documents), Arc::clone(&stopping));
                std::thread::spawn(move || {
                    for stream in listener.incoming() {
                        if stopping.load(Ordering::Acquire) {
                            return;
                        }
                        let Ok(stream) = stream else { continue };
                        // One asker that says nothing holds up no other for long.
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
                        let mut line = String::new();
                        let Ok(read) = std::io::BufReader::new(&stream).read_line(&mut line) else {
                            continue;
                        };
                        if read == 0 {
                            continue;
                        }
                        let answer = called(&documents, unnamed, &line);
                        let _ = writeln!(&stream, "{answer}");
                    }
                })
            };
            Self {
                socket: socket.to_owned(),
                documents,
                stopping,
                served: Some(served),
            }
        }

        #[must_use]
        pub fn socket(&self) -> &Path {
            &self.socket
        }

        /// Whether `workspace` holds Terminal's document `id`.
        #[must_use]
        pub fn holds(&self, workspace: &str, id: &str) -> bool {
            self.documents
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(&(workspace.to_owned(), id.to_owned()))
        }

        /// Move the document `id` from `from` to `to`, as a copy of another Tilo's could arrive.
        pub fn move_document(&self, from: &str, to: &str, id: &str) {
            let mut documents = self
                .documents
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let doc = documents
                .remove(&(from.to_owned(), id.to_owned()))
                .expect("the document to move");
            documents.insert((to.to_owned(), id.to_owned()), doc);
        }
    }

    /// Serve Terminal's documents at `socket` for as long as this process runs, unless they
    /// are served there already: for a test whose sessions and supervisors come and go around one
    /// workspace. Such a test is of what ush does with a record, not of where it is kept, so a
    /// store of no workspace (`Store::at`) keeps its records here as the primary workspace's,
    /// which the daemon itself refuses ([`Workspace::serve`] holds that).
    pub fn keep_serving(socket: &Path) {
        SERVED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(socket.to_owned())
            .or_insert_with(|| Workspace::serving(socket, Some(crate::workspace::PRIMARY)));
    }

    /// Whether the workspace [`keep_serving`] serves at `socket` holds Terminal's document `id`
    /// in `workspace`.
    #[must_use]
    pub fn kept(socket: &Path, workspace: &str, id: &str) -> bool {
        SERVED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(socket)
            .is_some_and(|served| served.holds(workspace, id))
    }

    static SERVED: Mutex<BTreeMap<PathBuf, Workspace>> = Mutex::new(BTreeMap::new());

    impl Drop for Workspace {
        fn drop(&mut self) {
            self.stopping.store(true, Ordering::Release);
            // The accept that waits is answered, and sees it is to stop.
            drop(socket::connect(&self.socket));
            if let Some(served) = self.served.take() {
                let _ = served.join();
            }
            let _ = std::fs::remove_file(&self.socket);
        }
    }

    /// The daemon's answer line to the tool call `line`.
    fn called(documents: &Documents, unnamed: Option<&str>, line: &str) -> Value {
        let call: Value = serde_json::from_str(line).unwrap_or_default();
        let args = call
            .pointer("/params/arguments/args")
            .cloned()
            .unwrap_or_default();
        let path = call
            .pointer("/params/arguments/path")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let answer = if path.ends_with(&format!(
            "#{}",
            tilo_device_identity::login::TERMINAL_RECORDS
        )) {
            answer(documents, unnamed, &args)
        } else {
            Err(format!("this daemon answers no {path}"))
        };
        let structured = match answer {
            // The daemon names the person it writes as, as every answer of the device's does.
            Ok(reply) => json!({"status": "ok", "result": {"reply": reply, "person": "ada"}}),
            Err(message) => {
                json!({"status": "failed", "error": {"code": "shell-runtime", "message": message}})
            }
        };
        json!({"jsonrpc": "2.0", "id": call.get("id"), "result": {
            "content": [{"type": "text", "text": ""}],
            "structuredContent": structured,
        }})
    }

    fn answer(documents: &Documents, unnamed: Option<&str>, args: &Value) -> Result<Value, String> {
        let workspace = args
            .get("workspace")
            .and_then(Value::as_str)
            .filter(|workspace| !workspace.is_empty())
            .or(unnamed)
            .ok_or(NO_WORKSPACE)?;
        let command: Command =
            serde_json::from_value(args.get("command").cloned().unwrap_or_default())
                .map_err(|error| error.to_string())?;
        let reply = carry_out(
            &mut documents.lock().unwrap_or_else(PoisonError::into_inner),
            workspace,
            command,
        )?;
        serde_json::to_value(&reply).map_err(|error| error.to_string())
    }

    fn carry_out(
        documents: &mut BTreeMap<(String, String), AutoCommit>,
        workspace: &str,
        command: Command,
    ) -> Result<Reply, String> {
        Ok(match command {
            Command::Records => Reply::Ids(
                documents
                    .keys()
                    .filter(|(held, _)| held == workspace)
                    .map(|(_, id)| id.clone())
                    .collect(),
            ),
            Command::RecordChanges {
                record: Some(id),
                after,
                ..
            } => match documents.get_mut(&(workspace.to_owned(), id)) {
                None => Reply::RecordChanges {
                    changes: Bytes::default(),
                    heads: Vec::new(),
                    next: None,
                    pending: false,
                    absent: true,
                },
                Some(doc) => {
                    let known: Vec<automerge::ChangeHash> = after
                        .iter()
                        .filter_map(|head| head.parse().ok())
                        .filter(|head| doc.get_change_by_hash(head).is_some())
                        .collect();
                    Reply::RecordChanges {
                        changes: Bytes(doc.save_after(&known)),
                        heads: doc.get_heads().iter().map(ToString::to_string).collect(),
                        next: None,
                        pending: false,
                        absent: false,
                    }
                }
            },
            Command::RecordChange {
                record: Some(id),
                changes,
                more: false,
                ..
            } => {
                documents
                    .entry((workspace.to_owned(), id))
                    .or_default()
                    .load_incoming(&changes.0)
                    .map_err(|error| error.to_string())?;
                Reply::Written
            }
            // A terminal's records are its own and unsealed here.
            Command::RecordSealed => Reply::Sealed { sealed: false },
            other => return Err(format!("not a command of Terminal's documents: {other:?}")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::testing::Workspace;
    use super::*;
    use tilo_environment::PackageId;

    struct OneRuntime(Option<PackageId>);
    impl Images for OneRuntime {
        fn tree(&self, _id: &PackageId) -> Result<PathBuf, String> {
            Err("no trees in this test".into())
        }
        fn check_tool(&self, _tool: &PackageId, _runtime: &PackageId) -> Result<(), String> {
            Ok(())
        }
        fn current_runtime(&self) -> Result<(String, PackageId), String> {
            self.0
                .map(|id| ("2026.10".to_owned(), id))
                .ok_or_else(|| "no env-runtime is installed".into())
        }
    }

    fn image(byte: u8) -> PackageId {
        PackageId::from_bytes([byte; 32])
    }

    tilo_test_env::scenario! {
        /// `Records`: the environment records of one store.
        fn records_are_created_resolved_and_changed_through_their_actions;

        phase the_default_environment_is_created_on_first_use_and_only_it;
        {
            let dir = tempfile::tempdir().unwrap();
            let (workspace, records) = in_a_workspace(dir.path());

            let err = records.resolve(None, &OneRuntime(None)).unwrap_err();
            assert!(matches!(err, RecordError::NoRuntime(_)), "{err}");

            let (key, env) = records.resolve(None, &OneRuntime(Some(image(1)))).unwrap();
            assert_eq!(key, DEFAULT_RECORD);
            assert_eq!(
                env.runtime_image(tilo_environment::host_arch()).unwrap(),
                image(1)
            );
            assert_eq!(env.runtime.release, "2026.10");
            assert_eq!(env.name, DEFAULT_NAME);
            assert!(
                workspace.holds(W1, &records.document_id(DEFAULT_RECORD).unwrap()),
                "the record is a Terminal document of its workspace"
            );

            // A second resolve reads the record, not the current runtime.
            let (_, again) = records.resolve(None, &OneRuntime(Some(image(2)))).unwrap();
            assert_eq!(
                again.runtime_image(tilo_environment::host_arch()).unwrap(),
                image(1)
            );

            assert!(matches!(
                records.resolve(Some("work"), &OneRuntime(Some(image(1)))),
                Err(RecordError::Missing(_))
            ));
            assert!(matches!(
                records.resolve(Some("../x"), &OneRuntime(Some(image(1)))),
                Err(RecordError::BadKey(_))
            ));
        }

        phase whether_an_environment_resolves_is_answered_without_creating_it;
        {
            let dir = tempfile::tempdir().unwrap();
            let (_workspace, records) = in_a_workspace(dir.path());

            assert!(matches!(
                records.resolvable(None, &OneRuntime(None)),
                Err(RecordError::NoRuntime(_))
            ));
            records
                .resolvable(None, &OneRuntime(Some(image(1))))
                .unwrap();
            assert!(
                records.load(DEFAULT_RECORD).unwrap().is_none(),
                "answering made the default record"
            );

            records.resolve(None, &OneRuntime(Some(image(1)))).unwrap();
            records.resolvable(None, &OneRuntime(None)).unwrap();
            assert!(matches!(
                records.resolvable(Some("work"), &OneRuntime(Some(image(1)))),
                Err(RecordError::Missing(_))
            ));
            assert!(matches!(
                records.resolvable(Some("../x"), &OneRuntime(Some(image(1)))),
                Err(RecordError::BadKey(_))
            ));
        }

        phase actions_change_the_stored_record_and_refusals_change_nothing;
        {
            let dir = tempfile::tempdir().unwrap();
            let (_workspace, records) = in_a_workspace(dir.path());
            records.resolve(None, &OneRuntime(Some(image(1)))).unwrap();

            let env = records
                .apply(
                    DEFAULT_RECORD,
                    Environment::ADD_TOOL.with((
                        vec!["pandoc".into()],
                        tilo_environment::host_arch().to_owned(),
                        image(2).to_string(),
                    )),
                )
                .unwrap();
            assert_eq!(env.tools.len(), 1);
            records
                .apply(
                    DEFAULT_RECORD,
                    Environment::GRANT_DIR.with(("/var/home/you/src".into(), true)),
                )
                .unwrap();

            // Every change of an environment record names Terminal, whose documents the records
            // are: a host decides each of them against Terminal's surface.
            let apps: Vec<String> = records
                .history(DEFAULT_RECORD)
                .unwrap()
                .iter()
                .filter_map(|version| {
                    version
                        .context
                        .as_ref()?
                        .app
                        .as_ref()
                        .map(|app| app.id.clone())
                })
                .collect();
            assert!(
                !apps.is_empty(),
                "the changes reach the record's history"
            );
            assert!(
                apps.iter().all(|app| app == tilo_environment::OWNER_APP_ID),
                "{apps:?}"
            );

            let err = records
                .apply(
                    DEFAULT_RECORD,
                    Environment::GRANT_DIR.with(("/usr".into(), true)),
                )
                .unwrap_err();
            assert!(matches!(err, RecordError::Refused(_)), "{err}");

            let stored = records.load(DEFAULT_RECORD).unwrap().unwrap();
            assert_eq!(stored.tools[0].packages, vec!["pandoc".to_string()]);
            assert_eq!(stored.grants.len(), 1);
            assert!(matches!(
                records.apply("absent", Environment::RENAME.with("x")),
                Err(RecordError::Missing(_))
            ));
        }

        phase without_the_daemon_the_person_is_told_where_environments_are;
        {
            let dir = tempfile::tempdir().unwrap();
            let records = Records::of(&workspace_store(&dir.path().join("ush"), &dir.path().join("files"), W1));
            let err = records.resolve(None, &OneRuntime(Some(image(1)))).unwrap_err();
            assert!(matches!(err, RecordError::Unreachable), "{err}");
            assert_eq!(
                err.to_string(),
                "environments are kept in your workspace, and Tilo's device service that keeps \
                 it is not running on this computer"
            );
        }

        phase an_environment_of_no_workspace_is_refused_in_words;
        {
            let dir = tempfile::tempdir().unwrap();
            let workspace = Workspace::serve(&dir.path().join("native.sock"));
            let primary = Records::at(workspace.socket());
            let err = primary.resolve(None, &OneRuntime(Some(image(1)))).unwrap_err();
            assert!(
                matches!(&err, RecordError::Refused(said) if said == super::testing::NO_WORKSPACE),
                "{err}"
            );
        }
    }

    const W1: &str = "3f2504e0-4f89-11d3-9a0c-0305e82c3301";
    const W2: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";

    /// The daemon's documents and the records of workspace [`W1`], under `dir`.
    fn in_a_workspace(dir: &Path) -> (Workspace, Records) {
        let records = Records::of(&workspace_store(&dir.join("ush"), &dir.join("files"), W1));
        (Workspace::serve(records.documents()), records)
    }

    fn workspace_store(root: &Path, files: &Path, id: &str) -> crate::store::Store {
        crate::store::Store::at(root)
            .with_workspace(files)
            .for_workspace(&crate::workspace::WorkspaceId::parse(Some(id)).unwrap())
    }

    #[test]
    fn guest_setup_keeps_its_supervisors_workspace_without_the_ticket() {
        let dir = tempfile::tempdir().unwrap();
        let (workspace, supervisor) = in_a_workspace(dir.path());
        let mut setup = workspace_store(dir.path(), &dir.path().join("files"), W1);
        setup.setup_records(supervisor.serve_setup().unwrap().into());
        let records = Records::of(&setup);
        let (key, env) = records.resolve(None, &OneRuntime(Some(image(1)))).unwrap();
        assert_eq!(env.workspace, W1);
        assert!(workspace.holds(W1, &records.document_id(&key).unwrap()));
        assert_eq!(Records::of(&setup).keys().unwrap(), vec![key]);
        let other = setup.for_workspace(&crate::workspace::WorkspaceId::parse(Some(W2)).unwrap());
        assert!(matches!(
            Records::of(&other).keys(),
            Err(RecordError::Unreachable)
        ));
    }

    tilo_test_env::scenario! {
        /// `Records` per workspace: each workspace's environments and files.
        fn a_workspaces_environments_and_files_are_its_own;

        phase a_workspace_keeps_its_own_environments;
        {
            let dir = tempfile::tempdir().unwrap();
            let files = dir.path().join("files");
            let w1 = Records::of(&workspace_store(&dir.path().join("ush"), &files, W1));
            let w2 = Records::of(&workspace_store(&dir.path().join("ush"), &files, W2));
            let workspace = Workspace::serve(w1.documents());
            assert_eq!(w1.workspace(), W1);

            let (key, env) = w1.resolve(None, &OneRuntime(Some(image(1)))).unwrap();
            assert_eq!(env.workspace, W1, "the record names its workspace");
            assert!(
                workspace.holds(W1, &w1.document_id(&key).unwrap()),
                "kept in the workspace"
            );
            w1.create("env-only-w1", &env).unwrap();
            assert_eq!(w1.keys().unwrap(), vec!["default", "env-only-w1"]);
            assert!(
                w2.keys().unwrap().is_empty(),
                "another workspace lists none of them"
            );
            assert!(w2.load("env-only-w1").unwrap().is_none());

            // A record moved into another workspace is not its to open.
            workspace.move_document(W1, W2, &w1.document_id("env-only-w1").unwrap());
            assert!(matches!(
                w2.load("env-only-w1"),
                Err(RecordError::Refused(_))
            ));
            assert!(matches!(
                w2.apply("env-only-w1", Environment::RENAME.with("mine")),
                Err(RecordError::Refused(_))
            ));
        }

        phase a_workspace_environment_is_refused_another_workspaces_files;
        {
            let dir = tempfile::tempdir().unwrap();
            let files = dir.path().join("files");
            let tree = |id: &str| files.join(".workspaces").join(id);
            let store = workspace_store(&dir.path().join("ush"), &files, W1);
            let _workspace = Workspace::serve(store.records_root());
            let records = Records::of(&store);
            records.resolve(None, &OneRuntime(Some(image(1)))).unwrap();
            let grant =
                |path: &Path| Environment::GRANT_DIR.with((path.to_string_lossy().into_owned(), true));

            let own = records
                .apply(DEFAULT_RECORD, grant(&tree(W1).join("src")))
                .unwrap();
            assert_eq!(own.grants.len(), 1);
            for refused in [
                tree(W2),
                tree(W2).join("src"),
                files.clone(),
                files.join("Documents"),
            ] {
                let err = records.apply(DEFAULT_RECORD, grant(&refused)).unwrap_err();
                assert!(matches!(err, RecordError::Refused(_)), "{refused:?}: {err}");
            }
            let err = records
                .apply(
                    DEFAULT_RECORD,
                    Environment::SET_HOME.with(tree(W2).to_string_lossy().into_owned()),
                )
                .unwrap_err();
            assert!(matches!(err, RecordError::Refused(_)), "{err}");
            let err = records
                .act(DEFAULT_RECORD, &Invoker::Person("you".into()), |replica| {
                    replica
                        .apply_confirmed(grant(&tree(W2)))
                        .map(drop)
                        .map_err(|e| RecordError::Refused(e.to_string()))
                })
                .unwrap_err();
            assert!(matches!(err, RecordError::Refused(_)), "{err}");
            assert_eq!(
                records.load(DEFAULT_RECORD).unwrap().unwrap().grants,
                own.grants,
                "nothing refused was kept"
            );
            records
                .apply(DEFAULT_RECORD, grant(&dir.path().join("elsewhere")))
                .unwrap();

            // Written past the check (by a Tilo without it), it is not read.
            let unchecked = Records {
                confinement: None,
                ..records.clone()
            };
            unchecked.apply(DEFAULT_RECORD, grant(&tree(W2))).unwrap();
            let read = records.load(DEFAULT_RECORD).unwrap().unwrap();
            assert!(
                read.grants.iter().all(|g| {
                    !matches!(&g.scope, tilo_capabilities::Scope::FsPath(p) if Path::new(p).starts_with(tree(W2)))
                }),
                "{:?}",
                read.grants
            );
            assert_eq!(read.grants.len(), 2);
        }
    }
}
