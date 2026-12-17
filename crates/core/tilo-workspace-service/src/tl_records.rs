//! A tilolang app's record of a workspace, as a device's own roles read and change it: through
//! the app's own package, as a given member, each write reaching the workspace's resource store
//! as it is made.
//!
//! The workspace service keeps what every record read and write needs — the store
//! ([`crate::workspaces::Workspaces::record_command`]), the workspace's policy, and the route a
//! record is addressed at — and the tilolang runtime, which the daemon's program links and mounts
//! ([`Tilolang`]), answers the rest: the packages built into the build, the host that runs them,
//! and the versions its store lists. This module is the boundary between the two: the traits a
//! binary implements for its language ([`Records`], [`RichText`], [`crate::styles::Reader`]),
//! the types they answer in ([`Raised`], and [`Package`], the app's package as this device has
//! it), the value it hands over ([`Tilolang`]), and the record a store is read through
//! ([`Record`]).
//!
//! - **The record** ([`Record`]): an app's record of a workspace as this device's workspace
//!   service holds it, which a tilolang store reads and writes through
//!   ([`crate::workspaces::Workspaces::record_command`]).
//! - **The runtime** ([`Records`]): the packages a record is read through, compiled once and
//!   kept, and the host that reads and changes it: what a device's own roles use when they act
//!   on tilolang resources with no window of the app open. A host is bound to its thread, so the
//!   work runs on a blocking thread of its own ([`Workspaces::record_rows`] and the rest), and
//!   only what the caller asked for comes back.
//!
//! Only the packages built into the build run here; an app a workspace installed is untrusted
//! code and runs only on a device that installed it: its windows there, and what search reads of
//! it with none open ([`Workspaces::record_entries_of`], given that device's verified package).
//!
//! Who may do what is decided by the host's authority, from the workspace's policy as the
//! acting member holds it: an agent within its delegation, a bot within its grants. The caller
//! names the member it acts as; code on this device that calls here is the device's own.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[cfg(any(feature = "apps", feature = "agents"))]
use collab_types::store::wire::{Command, Reply};
use serde_json::{Map, Value as Json};
use tilo_action_policy::{MemberAccess, WorkspacePolicy};
use tilo_actions::remote::{CataloguePage, CatalogueQuery, CatalogueRow};
use tilo_actions::{ActionAddress, ActionContext, ActionInvoker, ActionOutput, ApiError};

use crate::workspaces::Workspaces;

/// The store a record is read and written through: [`Record`] for a workspace's, or one in
/// memory for a record of no workspace.
pub use tilo_resource_store::{LocalPort, Port};

/// What a tilolang app's record of a workspace is read and changed through: the packages built
/// into the build, the host that runs them, and its history. Implemented by the tilolang runtime
/// the daemon's program links ([`Tilolang`]).
pub trait Records: Send + Sync {
    /// Whether this build carries a package of `app`.
    fn built_in(&self, app: &str) -> bool;

    /// The compiled surface this build's own sources compile to for `app`: the types and verbs a
    /// workspace's store judges the app's records' writes by.
    fn surface(&self, app: &str) -> Option<Vec<u8>>;

    /// Each package's surface file, as `tilolang build` writes it for an installed app.
    fn surfaces(&self) -> Vec<(String, Vec<u8>)>;

    /// The name of each field of the type `ty` the built-in app `app` declares, by the id the
    /// record keeps it under: how a value the record holds whole is read by its names.
    fn field_names(&self, app: &str, ty: &str) -> BTreeMap<String, String>;

    /// What `app`'s record publishes, each action in the row of the resource holding it, as the
    /// record's `person` reads it. `None` for an app this build runs no package of, or a record
    /// that does not open.
    fn rows(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        app: &str,
    ) -> Option<Vec<CatalogueRow>>;

    /// The page of [`Self::rows`] `query` asks for.
    fn page(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        app: &str,
        query: &CatalogueQuery,
    ) -> Option<CataloguePage>;

    /// Every version of the record's resources, oldest first, each as its history lists it.
    fn changes(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        app: &str,
    ) -> Option<Vec<Json>>;

    /// Take back the changes of `undo`'s invocations in `app`'s record, made as `acting` (an agent
    /// for its person, as it acts: handed its person's session or under a key of its own), as one
    /// run of `run` (its id and title), for `undo`'s call, the call its caller signed when one
    /// asked for it: the undo carries that call's invocation and keeps the call, so every reader
    /// checks that the call declares taking back changes of the record. How many were taken back.
    ///
    /// # Errors
    /// The record does not open, or a change could not be taken back.
    fn undo(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        acting: &tilo_actions::Acting,
        app: &str,
        run: (&str, &str),
        undo: (&[String], Option<&tilo_actions::remote::SignedCall>),
    ) -> Result<u32, String>;

    /// Whether `version` is a change `who` made.
    fn wrote(&self, version: &Json, who: &tilo_actions::MemberId) -> bool;

    /// What `app` keeps in the record's workspace publishes to search, read as the record's
    /// person reads it, through its app's built-in package or through `installed`'s.
    ///
    /// # Errors
    /// No package of `app` is installed or built in, the package does not load, or the record
    /// does not open.
    fn entries(
        &self,
        record: Record,
        policy: Arc<WorkspacePolicy>,
        viewer: &tilo_actions::Actor,
        app: &str,
        installed: Option<&runtime_portal::process_link::Module>,
    ) -> Result<Vec<tilo_resource::search_index::IndexEntry>, String>;

    /// What `app` keeps in the store document `document` of the record's workspace publishes to
    /// search, read as the record's person reads it: the entries of the resources that document
    /// holds now, through its app's built-in package or through `installed`'s.
    ///
    /// # Errors
    /// As [`Self::entries`].
    fn entries_of(
        &self,
        record: Record,
        policy: Arc<WorkspacePolicy>,
        viewer: &tilo_actions::Actor,
        app: &str,
        document: &str,
        installed: Option<&runtime_portal::process_link::Module>,
    ) -> Result<Vec<tilo_resource::search_index::IndexEntry>, String>;

    /// Run `app`'s published action `address` with `arguments`, as `viewer` reads it and as
    /// `invoker` invokes it, within the invocation `context` names: what it answered.
    ///
    /// # Errors
    /// As any call of a published action: unknown, unavailable, invalid arguments, refused.
    fn apply(
        &self,
        record: Record,
        policy: Arc<WorkspacePolicy>,
        access: Arc<MemberAccess>,
        viewer: tilo_actions::Actor,
        app: &str,
        action: (ActionAddress, Map<String, Json>),
        call: (ActionInvoker, ActionContext),
    ) -> Result<ActionOutput, ApiError>;

    /// Make `app`'s root in `record` where it has none yet, empty, as `person`, through
    /// `package`, the app's package as this device has it (`None` for the one this build
    /// carries): what the app's actions on its whole are invoked on, so its record offers them
    /// before anyone opened the app.
    ///
    /// # Errors
    /// The record does not open, or the workspace refused the root.
    fn root(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        person: &str,
        app: &str,
        package: Option<&Package>,
    ) -> Result<(), String>;

    /// The notices `app` wrote in `record` that `person` has not seen, read through `package`,
    /// the app's package as this device has it: what a device of theirs shows them.
    ///
    /// # Errors
    /// The record does not open, or its notices do not read.
    fn notices(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        person: &str,
        app: &str,
        package: Option<&Package>,
    ) -> Result<Vec<Raised>, String>;

    /// Mark the notice `doc` of `app`'s record seen by `person`: no device of theirs raises it
    /// again.
    ///
    /// # Errors
    /// The record does not open, or the write was refused.
    fn notice_seen(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        person: &str,
        app: &str,
        package: Option<&Package>,
        doc: &str,
    ) -> Result<(), String>;

    /// Run `action`, one of `app`'s actions on what the notice `doc` opens, as `person`.
    ///
    /// # Errors
    /// The record does not open, the app does not declare the action, or it was refused.
    fn notice_action(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        person: &str,
        app: &str,
        package: Option<&Package>,
        doc: &str,
        action: &str,
    ) -> Result<(), String>;

    /// Run `action`, one of `app`'s actions, on the resource `opens` (its type and id) as
    /// `person`: what a notice offering it runs, whether or not the notice is in the record yet.
    ///
    /// # Errors
    /// The record does not open, the app does not declare the action, or it was refused.
    fn act_on(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        person: &str,
        app: (&str, Option<&Package>),
        opens: (&str, &str),
        action: &str,
    ) -> Result<(), String>;

    /// The moments `app`'s triggers land on `device`, the device of `person`, after `now_s`
    /// (seconds since the epoch), read through `package`: each with what it tells there, so the
    /// device arms its own wakeup for it.
    ///
    /// # Errors
    /// The record does not open.
    fn wakeups(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        here: (&str, &str),
        app: &str,
        package: Option<&Package>,
        now_s: i64,
    ) -> Result<Vec<Wakeup>, String>;

    /// Serve the records of every app built into the build on `workspaces`, from now on.
    fn serve(&self, workspaces: &Workspaces);

    /// Release any cached readings of stores that have stopped. Providers
    /// that open each reading for one request have nothing to release.
    fn release_stopped(&self) {}
}

/// A moment one of an app's triggers lands on this device (`at r.when on r.device`): what the
/// device arms its own wakeup with, so the moment comes there offline and asleep too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wakeup {
    /// The trigger and the record: one wakeup, moved as the record's instant moves.
    pub key: String,
    /// The instant, in ms since the epoch.
    pub at_ms: i64,
    /// What it tells here, each under the id of the notice record the trigger's run writes
    /// ([`Raised::doc`]): a device that rang it shows that notice no more when it arrives.
    pub told: Vec<Raised>,
}

/// The package a record is read through here: the one this build carries for the app, the one
/// this device installed, or one the language compiled here (a test's app).
#[derive(Clone)]
pub enum Package {
    /// The package this build carries.
    BuiltIn,
    /// The package this device installed, verified as a launch of it verifies it.
    Installed(runtime_portal::process_link::Module),
    /// A package the language compiled here, as a test's app is: what a program that mounts a
    /// language in this process reads a record of an app it compiled itself through.
    Compiled(Compiled),
}

/// A package the language compiled in this build, as a test's app is: core keeps it as the
/// language handed it over and gives it back the same way, and never looks inside.
#[derive(Clone)]
pub struct Compiled(Arc<dyn std::any::Any + Send + Sync>);

impl Compiled {
    /// `packages`, the language's own compiled packages, kept for it to read back.
    #[must_use]
    pub fn new<T: std::any::Any + Send + Sync>(packages: T) -> Self {
        Self(Arc::new(packages))
    }

    /// The packages, as the language compiled them.
    #[must_use]
    pub fn as_language<T: std::any::Any>(&self) -> Option<&T> {
        self.0.downcast_ref()
    }
}

/// A notice an app wrote in its record, as this device reads it: what it says, what a person may
/// choose on it, and the device the app addressed it to (empty for every device of the person's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raised {
    /// The id the notice document keeps in the app's record.
    pub doc: String,
    /// What the notice says.
    pub title: String,
    /// The words under its title.
    pub body: String,
    /// The actions it offers, each its key and the words of its label.
    pub actions: Vec<(String, String)>,
    /// The device it is for, empty for every device of the person's.
    pub device: String,
    /// What it opens, which an action it offers runs on: the resource's type and its id.
    pub opens: (String, String),
}

/// The rich text a record's published action takes, as the runtime writes it.
pub trait RichText: Send + Sync {
    /// A body naming `to` as `label`, and nothing else.
    ///
    /// # Errors
    /// The value does not write as a record's rich text.
    fn reference(&self, label: &str, to: &tilo_reference::Embed) -> Result<Json, String>;

    /// A body naming `to` as `label`, then `text` after it.
    ///
    /// # Errors
    /// The value does not write as a record's rich text.
    fn mention(&self, label: &str, to: &tilo_reference::Embed, text: &str) -> Result<Json, String>;
}

/// What the binary that links the tilolang runtime hands a workspace service: the records of the
/// apps built into the build, the styles a device's installed packages offer, and the rich text a
/// record's actions take. A service its program mounted nothing on runs the core alone: it reads
/// and changes no tilolang record, and offers the styles a store carries.
#[derive(Clone)]
pub struct Tilolang {
    /// The records of the apps built into the build.
    pub records: Arc<dyn Records>,
    /// The styles the device's installed packages offer ([`crate::styles::Reader`]).
    pub styles: Arc<dyn crate::styles::Reader>,
    /// The rich text a record's published action takes ([`RichText`]).
    pub rich_text: Arc<dyn RichText>,
}

/// An app's record of a workspace, as this device's own workspace service holds it: what a
/// [`Port`] over it reads and writes. It can be sent to another thread; the store it makes
/// cannot.
#[derive(Clone)]
pub struct Record {
    workspaces: Workspaces,
    workspace: String,
    app: String,
    /// The person the record reads as: what of it they may read, and nothing else. Every
    /// record names one, so nothing reads as the person whose device serves it by default.
    reader: String,
    /// The reactor a command waits on. A record without one only reads, waiting as a search
    /// does.
    #[cfg_attr(
        not(feature = "apps"),
        expect(
            dead_code,
            reason = "the reactor an app's record writes run on; no app writes without `apps`"
        )
    )]
    runtime: Option<tokio::runtime::Handle>,
    /// The first write the workspace refused, as it said why: shared by every copy, so a
    /// program that ran on one learns its run was refused ([`Self::refused`]).
    refused: Arc<Mutex<Option<String>>>,
}

/// Files made during one built-in action. An archive can read its parts
/// while it is being made. Only files in the successful answer leave the app.
#[cfg(feature = "content")]
pub struct ActionFiles {
    shelf: Arc<dyn crate::content::ContentShelf>,
    scope: crate::content::ContentScope,
    made: std::cell::RefCell<std::collections::BTreeSet<String>>,
}

#[cfg(feature = "content")]
impl ActionFiles {
    /// Keep an intermediate file in this app's scope.
    ///
    /// # Errors
    /// The file exceeds the content limit or the store could not keep it.
    pub fn keep(&self, bytes: &[u8]) -> Result<String, String> {
        if bytes.len() as u64 > crate::content::MAX_CONTENT_BYTES {
            return Err("content is larger than a record may reference".into());
        }
        let hash = tilo_content::hash_bytes(bytes);
        self.shelf.keep(&self.scope, &hash, bytes)?;
        self.made.borrow_mut().insert(hash.clone());
        Ok(hash)
    }

    /// Read a file made by this action, including a part of an archive.
    #[must_use]
    pub fn read(&self, hash: &str) -> Option<Vec<u8>> {
        if !self.made.borrow().contains(hash) {
            return None;
        }
        self.shelf.read(&self.scope, hash)
    }

    /// Deliver a generated file named by the action's answer to its workspace.
    ///
    /// # Errors
    /// The store could not hand over a file the action generated.
    pub fn deliver(&self, hash: &str) -> Result<(), String> {
        if self.made.borrow().contains(hash)
            && !crate::content::shelf_puts(Arc::clone(&self.shelf)).hand_over(
                &self.scope.workspace,
                &self.scope.app,
                hash,
            )?
        {
            return Err("the file this action made is no longer available".into());
        }
        Ok(())
    }
}

impl Record {
    /// Which service holds this reading and when its store stops serving.
    #[must_use]
    pub fn stops_changed(&self) -> tokio::sync::watch::Receiver<bool> {
        self.workspaces.stops_changed()
    }

    /// The person the record reads as.
    #[must_use]
    pub fn reader(&self) -> &str {
        &self.reader
    }

    /// The workspace the record is of.
    #[must_use]
    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    /// The app the record is of.
    #[must_use]
    pub fn app(&self) -> &str {
        &self.app
    }

    /// Every write to the workspace's records from now on, this device's and the ones it takes
    /// in, each told once it reads here ([`Workspaces::document_writes`]): what a reading of the
    /// record kept between asks reads again by.
    #[must_use]
    pub fn writes(&self) -> tokio::sync::broadcast::Receiver<crate::workspaces::ResourceWrite> {
        self.workspaces.document_writes()
    }

    /// The files one action of this record creates on a device with a shelf.
    #[cfg(feature = "content")]
    #[must_use]
    pub fn action_files(&self) -> Option<ActionFiles> {
        let scope = crate::content::ContentScope {
            workspace: self.workspace.clone(),
            app: self.app.clone(),
        };
        if !scope.names_a_store() {
            return None;
        }
        Some(ActionFiles {
            shelf: self.workspaces.record_shelf()?,
            scope,
            made: std::cell::RefCell::default(),
        })
    }

    /// The bytes of the content `hash` names that the record's workspace holds: what the app's
    /// own code reads of a file an action is handed ([`Workspaces::workspace_content`]). Only
    /// the record's workspace answers.
    ///
    /// # Errors
    /// Why the workspace holds none of it here.
    pub fn content(&self, hash: &str) -> Result<Vec<u8>, String> {
        self.workspaces.workspace_content(&self.workspace, hash)
    }

    /// The workspace's agents record as tilolang reads it (`workspace:tilo.workspace.agent`),
    /// when the workspace keeps one.
    #[cfg(feature = "apps")]
    #[must_use]
    pub fn workspace_agents_reading(&self) -> Option<Json> {
        let runtime = self.runtime.as_ref()?;
        let workspaces = self.workspaces.clone();
        let workspace = self.workspace.clone();
        let list = collab_types::workspace_document_id(tilo_workspace_agent::KIND);
        let agents = runtime.block_on(async move {
            workspaces
                .read_resource::<tilo_workspace_agent::WorkspaceAgents>(
                    &workspace,
                    (tilo_workspace_agent::OWNER, &list),
                )
                .await
                .ok()
                .flatten()
        })?;
        Some(tilo_resource::read::reading::<
            tilo_workspace_agent::WorkspaceAgents,
        >(&agents))
    }

    /// Why the workspace refused the first write it refused through this record, when it
    /// refused one: what was written before it stands, and nothing after it was sent.
    #[must_use]
    pub fn refused(&self) -> Option<String> {
        self.refused
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// `command` carried out by the workspace service, a refusal kept as [`Self::refused`].
    #[cfg(any(feature = "apps", feature = "agents"))]
    async fn carry(
        workspaces: Workspaces,
        (workspace, app, reader): (String, String, String),
        command: Command,
        refused: Arc<Mutex<Option<String>>>,
    ) -> Result<Reply, String> {
        use crate::workspaces::RecordFailure;
        workspaces
            .record_command(&workspace, &app, &reader, command)
            .await
            .map_err(|failure| match failure {
                RecordFailure::Refused(why) => {
                    refused
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .get_or_insert_with(|| why.clone());
                    why
                }
                RecordFailure::Failed(error) => error,
            })
    }
}

/// The port a record is read and written through, on the host that serves apps or runs agents.
#[cfg(any(feature = "apps", feature = "agents"))]
impl Port for Record {
    fn held(&self, document: &str) -> Option<Vec<(String, String)>> {
        self.workspaces.held_resources(&self.workspace, document)
    }

    fn command(&self, command: Command) -> Result<Reply, String> {
        // An action that runs once in the workspace (a trigger's run) is this device's to run
        // when the workspace gives it the turn, as it is for a window of the app.
        #[cfg(feature = "apps")]
        if let Command::Turn {
            address,
            inputs,
            answer,
        } = command
        {
            let Some(runtime) = &self.runtime else {
                return Err(format!(
                    "{}'s record was opened to be read, and runs no action",
                    self.app
                ));
            };
            let workspaces = self.workspaces.clone();
            let (workspace, app) = (self.workspace.clone(), self.app.clone());
            return Self::wait(runtime, async move {
                workspaces
                    .once_turn(&workspace, &app, address, inputs, answer)
                    .await
                    .map(Reply::Turn)
            });
        }
        // A read answers from the store the workspace reads through without its lock: it needs no
        // reactor and no thread of its own, and never waits for a write that waits on the key
        // service or a link, nor for a whole pass of the record's index.
        if !command.writes() {
            if let Some(answer) =
                self.workspaces
                    .read_record_now(&self.workspace, &self.reader, &command)
            {
                return answer;
            }
            // A workspace whose reading is not kept here yet reads as it opens: it waits for the
            // workspace's lock once, on a thread of its own.
            let workspaces = self.workspaces.clone();
            let (workspace, reader, command) =
                (self.workspace.clone(), self.reader.clone(), command);
            return crate::device_documents::on_its_own(async move {
                workspaces
                    .resource_read(&workspace, &reader, &command)
                    .await
            });
        }
        let workspaces = self.workspaces.clone();
        let (workspace, app, reader) = (
            self.workspace.clone(),
            self.app.clone(),
            self.reader.clone(),
        );
        let Some(runtime) = &self.runtime else {
            return Err(format!(
                "{app}'s record was opened to be read, and takes no write"
            ));
        };
        let carried = Self::carry(
            workspaces,
            (workspace, app, reader),
            command,
            Arc::clone(&self.refused),
        );
        Self::wait(runtime, carried)
    }
}

#[cfg(any(feature = "apps", feature = "agents"))]
impl Record {
    /// `work` carried out on `runtime`. A first write can wait for this device's group keys on
    /// the reactor; a thread already inside the reactor (a bot's run is driven by it) waits
    /// from a thread of its own.
    fn wait(
        runtime: &tokio::runtime::Handle,
        work: impl std::future::Future<Output = Result<Reply, String>> + Send,
    ) -> Result<Reply, String> {
        if tokio::runtime::Handle::try_current().is_err() {
            return runtime.block_on(work);
        }
        std::thread::scope(
            |scope| match scope.spawn(|| runtime.block_on(work)).join() {
                Ok(reply) => reply,
                Err(panic) => std::panic::resume_unwind(panic),
            },
        )
    }
}

/// One published action of a tilolang record of a workspace, as a host applies it: the app, who
/// reads and invokes it, the action and its arguments, and whether it only reads.
pub struct RecordCall<'a> {
    /// The record's app, as its package and its resources name it.
    pub app: &'a str,
    /// The person the action's reads answer, and as whom it is written.
    pub viewer: tilo_actions::Actor,
    /// Who invokes it, as the API admitted the caller.
    pub invoker: &'a ActionInvoker,
    /// The caller the API admitted: the record's own authority decides the action for it, an
    /// agent held to its delegation and to the bound the workspace's list of agents keeps.
    pub caller: &'a tilo_actions::remote::Caller,
    /// The run the invocation is a step of, as the host stamps it on what it changes.
    pub context: &'a ActionContext,
    /// The action's address in the resource's vocabulary, its resource resolved.
    pub address: &'a ActionAddress,
    /// Its arguments, as the action API binds them.
    pub arguments: &'a Map<String, Json>,
    /// Whether it reads the record rather than changing it: nothing it wrote on the way is kept.
    pub read: bool,
}

/// The member `id` names, as a tilolang actor.
#[must_use]
pub fn member(id: tilo_actions::MemberId) -> tilo_actions::Actor {
    tilo_actions::Actor::Member(id)
}

/// Why a program over the app `app`, which this build does not carry, does not run here.
#[must_use]
pub fn runs_elsewhere(app: &str) -> String {
    format!(
        "this program's app {app} runs only on a device that has it open: this server runs only \
         the apps built into it"
    )
}

impl Workspaces {
    /// `app`'s record of `workspace`, as this device's workspace service holds it, read as
    /// `reader` reads it: a read answers from the store the workspace reads through without its
    /// lock, and a write is carried on the service's writes thread, whose thread nothing else
    /// uses, or on the reactor this is called on where the service has none.
    ///
    /// # Errors
    /// No reactor is here to carry the record's writes.
    pub fn tl_record(&self, workspace: &str, app: &str, reader: &str) -> Result<Record, String> {
        let runtime = self
            .record_writes_runtime()
            .ok_or_else(|| format!("{app}'s record is written on a reactor"))?;
        Ok(self.opened_record(workspace, app, reader, Some(runtime)))
    }

    /// `app`'s record of `workspace` to be read on this thread, waiting as a search does: it
    /// takes no write.
    #[must_use]
    pub fn record_to_read(&self, workspace: &str, app: &str, person: &str) -> Record {
        self.opened_record(workspace, app, person, None)
    }

    fn opened_record(
        &self,
        workspace: &str,
        app: &str,
        reader: &str,
        runtime: Option<tokio::runtime::Handle>,
    ) -> Record {
        Record {
            workspaces: self.clone(),
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            reader: reader.to_owned(),
            runtime,
            refused: Arc::default(),
        }
    }

    /// The versions of `route`'s record of `workspace` that `person` may read, oldest first,
    /// each as its history lists it: what a caller reads of the record's changes. `None` for an
    /// app this build runs no package of, a record that does not read now, or a service no
    /// tilolang runtime was mounted on. Nothing is written.
    #[must_use]
    pub fn record_changes(
        &self,
        workspace: &str,
        route: &collab_types::DocumentRoute,
        person: &str,
    ) -> Option<Vec<Json>> {
        let records = self.tilolang()?.records;
        let record = self.record_to_read(workspace, &route.app_id, person);
        let policy = self.policy_now(workspace).map(Arc::new);
        records.changes(record, policy, &route.app_id)
    }

    /// What `route`'s record of `workspace` publishes, each action in the row of the resource
    /// holding it, read as `person` reads it through its app's built-in package. `None` for an
    /// app this build runs no package of, or a record that does not open.
    #[must_use]
    pub fn record_rows(
        &self,
        workspace: &str,
        route: &collab_types::DocumentRoute,
        person: &str,
    ) -> Option<Vec<CatalogueRow>> {
        let records = self.tilolang()?.records;
        let record = self.record_to_read(workspace, &route.app_id, person);
        let policy = self.policy_now(workspace).map(Arc::new);
        records.rows(record, policy, &route.app_id)
    }

    /// The page of what `route`'s record of `workspace` publishes that `query` asks for, read as
    /// `person` reads it ([`Workspaces::record_rows`]). `None` as for [`Self::record_rows`].
    #[must_use]
    pub fn record_page(
        &self,
        workspace: &str,
        route: &collab_types::DocumentRoute,
        person: &str,
        query: &CatalogueQuery,
    ) -> Option<CataloguePage> {
        let records = self.tilolang()?.records;
        let record = self.record_to_read(workspace, &route.app_id, person);
        let policy = self.policy_now(workspace).map(Arc::new);
        records.page(record, policy, &route.app_id, query)
    }

    /// What `app` keeps in `workspace` publishes to search, read from the workspace's resource
    /// store as `person` reads it: every entry of the app's resources, so search finds
    /// the app's resources on a device that never opened a window of it. The app is read through
    /// `installed`, its package as this device installed it and verified as a launch verifies it
    /// (what its windows run here), and without one through the package built into this build.
    ///
    /// # Errors
    /// No tilolang runtime is mounted, no package of `app` is installed or built in, the package
    /// does not load, the workspace's policy does not read here, or the record does not open.
    pub fn record_entries(
        &self,
        workspace: &str,
        app: &str,
        installed: Option<&runtime_portal::process_link::Module>,
        person: &str,
    ) -> Result<Vec<tilo_resource::search_index::IndexEntry>, String> {
        let records = self
            .tilolang()
            .ok_or_else(|| "this device runs no tilolang runtime".to_owned())?
            .records;
        let record = self.record_to_read(workspace, app, person);
        // Without the policy nobody's reads are known, and every resource would read as anyone's.
        let policy = self
            .policy_now(workspace)
            .map(Arc::new)
            .ok_or_else(|| format!("{workspace}'s policy does not read here"))?;
        let viewer = tilo_actions::Actor::Member(tilo_actions::MemberId::person(person.to_owned()));
        records.entries(record, policy, &viewer, app, installed)
    }

    /// Whether this device reads `app`'s records here itself: a tilolang package it carries or
    /// installed, or a record kind the system keeps ([`Self::record_entries_of`]). What the
    /// device's search index asks before it reads a record from the store rather than from the
    /// app's own binary.
    #[must_use]
    pub fn reads_record_here(&self, app: &str) -> bool {
        self.tilolang()
            .is_some_and(|tilolang| tilolang.records.built_in(app))
            || crate::workspaces::system_records::keeps(app)
    }

    /// The record whose reading answers for `app`'s `record`: the record itself, or the one
    /// document a record kept in parts reads whole (a workspace's files tree is one record per
    /// chunk, and its chunks are read as the tree).
    #[must_use]
    pub fn search_slot(&self, app: &str, record: &str) -> String {
        let _ = self;
        search_slot_for(app, record)
    }

    /// What `app` keeps in the store document `document` of `workspace` publishes to search,
    /// read from the workspace's resource store as `person` reads it: every entry the resources
    /// that document holds now. The app and the person are read as [`Self::record_entries`]
    /// reads them.
    ///
    /// # Errors
    /// As [`Self::record_entries`], for a name an app's own reader reads.
    pub fn record_entries_of(
        &self,
        workspace: &str,
        app: &str,
        document: &str,
        installed: Option<&runtime_portal::process_link::Module>,
        person: &str,
    ) -> Result<Vec<tilo_resource::search_index::IndexEntry>, String> {
        // A record kind the system keeps is read by the system itself, from the workspace's
        // store, with no app installed and no window open: the same read path, one producer.
        if let Some(entries) = self.system_record_entries(workspace, app, document)? {
            return Ok(entries);
        }
        // A name goes to the app's own reader only where this device has one for the app: the
        // package it installed, or the one this build carries. A system owner's document, and one
        // no package reads (a workspace's list of the apps it runs), is no index work: nothing of
        // an app's own reads it, so no read fails for it.
        let Some(tilolang) = self.tilolang() else {
            return Ok(Vec::new());
        };
        if installed.is_none() && !tilolang.records.built_in(app) {
            return Ok(Vec::new());
        }
        let records = tilolang.records;
        let record = self.record_to_read(workspace, app, person);
        // Without the policy nobody's reads are known, and every resource would read as anyone's.
        let policy = self
            .policy_now(workspace)
            .map(Arc::new)
            .ok_or_else(|| format!("{workspace}'s policy does not read here"))?;
        let viewer = tilo_actions::Actor::Member(tilo_actions::MemberId::person(person.to_owned()));
        records.entries_of(record, policy, &viewer, app, document, installed)
    }

    /// Apply `call`, a published action of an app's record of `workspace`, through the app's
    /// built-in package. A read answers the core read as the person the caller acts for reads
    /// it, from a record that takes no write. A write reaches the workspace's store as it is
    /// made (`Workspaces::record_command`), stamped with the caller as its invoker: whether they
    /// may was decided under their grants by the host that admitted the call.
    ///
    /// # Errors
    /// No tilolang runtime is mounted, this build carries no package of the app, the record does
    /// not open, the action is unknown, refused or fails, or the workspace refused what it wrote.
    pub async fn apply_record_action(
        &self,
        workspace: &str,
        call: RecordCall<'_>,
    ) -> Result<ActionOutput, ApiError> {
        let RecordCall {
            app,
            viewer,
            invoker,
            caller,
            context,
            address,
            arguments,
            read,
        } = call;
        let records = self
            .tilolang()
            .ok_or_else(|| ApiError::Failed("this device runs no tilolang runtime".to_owned()))?
            .records;
        if !records.built_in(app) {
            return Err(ApiError::Unavailable {
                code: "runs_elsewhere".into(),
                reason: runs_elsewhere(app),
            });
        }
        // The record reads only what the person the caller acts for may read, a write's reads too.
        let person = crate::workspaces::person_reading(caller);
        let record = if read {
            self.record_to_read(workspace, app, &person)
        } else {
            self.tl_record(workspace, app, &person)
                .map_err(ApiError::Failed)?
        };
        let policy = self
            .policy_of(workspace)
            .await
            .map(Arc::new)
            .ok_or_else(|| ApiError::Failed(format!("{workspace}'s policy does not read here")))?;
        // The record's own authority decides the action as the caller: this device writes it,
        // so nothing else stops an agent from doing what its delegation does not give it.
        let access = Arc::new(caller.access(Arc::clone(&policy)));
        let app = app.to_owned();
        let (invoker, context) = (invoker.clone(), context.clone());
        tracing::debug!(
            %workspace,
            app,
            resource = %address.resource,
            action = %address.action,
            read,
            acting = ?invoker.acting,
            "a record action is applied"
        );
        let action = address.action.clone();
        let logged_app = app.clone();
        let (address, arguments) = (address.clone(), arguments.clone());
        let applied = tokio::task::spawn_blocking(move || {
            records.apply(
                record,
                policy,
                access,
                viewer,
                &app,
                (address, arguments),
                (invoker, context),
            )
        })
        .await
        .map_err(|error| ApiError::Failed(error.to_string()))?;
        match &applied {
            Ok(_) => {
                tracing::debug!(%workspace, app = %logged_app, %action, "a record action landed");
            }
            Err(error) => {
                tracing::warn!(%workspace, app = %logged_app, %action, %error, "a record action was refused");
            }
        }
        applied
    }

    /// Make `app`'s root in `workspace`'s record of it where it has none yet, empty, through
    /// `package`, the app's package as this device has it (`None` for the one this build
    /// carries): what the app's actions on its whole are invoked on. A record no device wrote
    /// yet has its channel founded here first, as a window opening it would.
    ///
    /// The root is this device's own change, made as its own person: no caller signed a call
    /// that makes it, and a device writes a change for another person only with the call they
    /// signed. Whoever's ask or install wanted it, the workspace decides it as a write of this
    /// device's person (on a server that made the workspace for someone, an administrator's).
    ///
    /// # Errors
    /// The app is neither built in nor installed here, its package does not load, or the record
    /// could not be opened or written.
    pub async fn root_app(
        &self,
        workspace: &str,
        app: &str,
        package: Option<&Package>,
    ) -> Result<(), String> {
        // The store declares the version's types from the surface it names, and a version's
        // surface is content of the workspace: one this device does not hold yet is asked for
        // before the root is written, so the write is judged rather than refused as a kind no
        // surface declares. A surface that does not come leaves the write to say so.
        let _ = self.running_surface(workspace, app).await;
        let person = hex::encode(self.device_person());
        let records = self.running(app)?;
        let route = collab_types::DocumentRoute {
            app_id: app.to_owned(),
            cluster_id: workspace.to_owned(),
            document: String::new(),
        };
        // One this device may not found is founded elsewhere, and the write says so if it
        // still has none.
        if let Some(Err(error)) = self.own_route_keys(&route, true).await {
            tracing::debug!(%error, app, "the record's channel is not founded here");
        }
        let record = self.tl_record(workspace, app, &person)?;
        let policy = self.policy_of(workspace).await.map(Arc::new);
        let (app, package) = (app.to_owned(), package.cloned());
        tokio::task::spawn_blocking(move || {
            records.root(record, policy, &person, &app, package.as_ref())
        })
        .await
        .map_err(|error| error.to_string())?
    }

    /// The notices `app` raised in `workspace` that `person` has not seen, read through
    /// `package`, the app's package as this device has it (`None` for the one this build
    /// carries): what a device of theirs shows them.
    ///
    /// # Errors
    /// The app is neither built in nor installed here, its package does not load, or the record
    /// could not be opened or read.
    pub async fn app_notices(
        &self,
        workspace: &str,
        app: &str,
        package: Option<&Package>,
        person: &str,
    ) -> Result<Vec<Raised>, String> {
        let records = self.running(app)?;
        let record = self.tl_record(workspace, app, person)?;
        let policy = self.policy_of(workspace).await.map(Arc::new);
        let (reader, app, package) = (person.to_owned(), app.to_owned(), package.cloned());
        tokio::task::spawn_blocking(move || {
            records.notices(record, policy, &reader, &app, package.as_ref())
        })
        .await
        .map_err(|error| error.to_string())?
    }

    /// Mark the notice `doc` in `app`'s record of `workspace` seen by `person`: no device of
    /// theirs raises it again.
    ///
    /// # Errors
    /// The app's record could not be opened, or the write was refused.
    pub async fn notice_seen(
        &self,
        workspace: &str,
        app: &str,
        package: Option<&Package>,
        person: &str,
        doc: &str,
    ) -> Result<(), String> {
        let records = self.running(app)?;
        let record = self.tl_record(workspace, app, person)?;
        let policy = self.policy_of(workspace).await.map(Arc::new);
        let (reader, app, package, doc) = (
            person.to_owned(),
            app.to_owned(),
            package.cloned(),
            doc.to_owned(),
        );
        tokio::task::spawn_blocking(move || {
            records.notice_seen(record, policy, &reader, &app, package.as_ref(), &doc)
        })
        .await
        .map_err(|error| error.to_string())?
    }

    /// Run `action`, one of `app`'s actions on what the notice `doc` opens, as `person`.
    ///
    /// # Errors
    /// The app's record could not be opened, the action is not the app's, or it was refused.
    pub async fn notice_action(
        &self,
        workspace: &str,
        app: &str,
        package: Option<&Package>,
        person: &str,
        doc: &str,
        action: &str,
    ) -> Result<(), String> {
        let records = self.running(app)?;
        let record = self.tl_record(workspace, app, person)?;
        let policy = self.policy_of(workspace).await.map(Arc::new);
        let (reader, app, package, doc, action) = (
            person.to_owned(),
            app.to_owned(),
            package.cloned(),
            doc.to_owned(),
            action.to_owned(),
        );
        tokio::task::spawn_blocking(move || {
            records.notice_action(
                record,
                policy,
                &reader,
                &app,
                package.as_ref(),
                &doc,
                &action,
            )
        })
        .await
        .map_err(|error| error.to_string())?
    }

    /// The moments `app`'s triggers land on `device`, of `person`, in `workspace` after `now_ms`,
    /// read through `package`, the app's package as this device has it (`None` for the one this
    /// build carries): what this device arms its own wakeups for.
    ///
    /// # Errors
    /// The app is neither built in nor installed here, its package does not load, or the record
    /// could not be opened.
    pub async fn app_wakeups(
        &self,
        workspace: &str,
        app: &str,
        package: Option<&Package>,
        (person, device): (&str, &str),
        now_ms: i64,
    ) -> Result<Vec<Wakeup>, String> {
        let records = self.running(app)?;
        let record = self.tl_record(workspace, app, person)?;
        let policy = self.policy_of(workspace).await.map(Arc::new);
        let (person, device, app, package) = (
            person.to_owned(),
            device.to_owned(),
            app.to_owned(),
            package.cloned(),
        );
        tokio::task::spawn_blocking(move || {
            records.wakeups(
                record,
                policy,
                (&person, &device),
                &app,
                package.as_ref(),
                now_ms.div_euclid(1000),
            )
        })
        .await
        .map_err(|error| error.to_string())?
    }

    /// Run `action`, one of `app`'s actions, on the resource `opens` (its type and id) of its
    /// record of `workspace`, as `person`, read through `package`: what a wakeup's button runs,
    /// with no network.
    ///
    /// # Errors
    /// The record could not be opened, the action is not the app's, or it was refused.
    pub async fn wakeup_action(
        &self,
        workspace: &str,
        (app, package): (&str, Option<&Package>),
        person: &str,
        opens: (&str, &str),
        action: &str,
    ) -> Result<(), String> {
        let records = self.running(app)?;
        let record = self.tl_record(workspace, app, person)?;
        let policy = self.policy_of(workspace).await.map(Arc::new);
        let (person, app, package, ty, id, action) = (
            person.to_owned(),
            app.to_owned(),
            package.cloned(),
            opens.0.to_owned(),
            opens.1.to_owned(),
            action.to_owned(),
        );
        tokio::task::spawn_blocking(move || {
            records.act_on(
                record,
                policy,
                &person,
                (&app, package.as_ref()),
                (&ty, &id),
                &action,
            )
        })
        .await
        .map_err(|error| error.to_string())?
    }

    /// The records a tilolang app's record is read and changed through here, or why `app` runs
    /// only on a device that has it open.
    fn running(&self, app: &str) -> Result<Arc<dyn Records>, String> {
        self.tilolang()
            .map(|tilolang| tilolang.records)
            .ok_or_else(|| runs_elsewhere(app))
    }
}

fn search_slot_for(app: &str, record: &str) -> String {
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    if app == fs_protocol::tree::FILES_APP {
        let is_tree_content =
            tilo_resource_store::content_resource(record).is_some_and(|(kind, id)| {
                kind == fs_protocol::tree::TREE_KIND
                    && fs_protocol::tree::chunk_of_record(id).is_some()
            });
        let is_tree_store_doc = record
            .split_once('/')
            .and_then(|(_, rest)| rest.split_once('#').or_else(|| rest.split_once('~')))
            .is_some_and(|(kind, _)| kind == fs_protocol::tree::TREE_KIND);
        if is_tree_content
            || is_tree_store_doc
            || fs_protocol::tree::chunk_of_record(record).is_some()
        {
            return fs_protocol::tree::document_id();
        }
    }
    let _ = (app, record);
    record.to_owned()
}

#[cfg(all(test, feature = "files", not(target_arch = "wasm32")))]
mod search_slot_tests {
    use super::search_slot_for;

    #[test]
    fn files_tree_chunks_and_store_docs_collapse_to_one_slot() {
        let app = fs_protocol::tree::FILES_APP;
        let tree = fs_protocol::tree::document_id();
        let chunk = fs_protocol::tree::chunk_document_id(38);
        assert_eq!(search_slot_for(app, &tree), tree);
        assert_eq!(search_slot_for(app, &chunk), tree);
        assert_eq!(
            search_slot_for(app, &format!("*/files.tree/{tree}~0")),
            tree
        );
        assert_eq!(
            search_slot_for(app, &format!("*/files.tree/{chunk}~0")),
            tree
        );
        assert_eq!(search_slot_for(app, "*/files.tree#0"), tree);
        assert_eq!(search_slot_for(app, "*/files.tree~0"), tree);
        assert_eq!(search_slot_for("so.tilo.notes", &chunk), chunk);
    }
}
