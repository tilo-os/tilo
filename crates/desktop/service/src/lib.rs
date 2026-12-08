//! A session service as the session hosts it.
//!
//! A service (connectivity, audio, power, ...) has no view. It publishes
//! resources: each one a reading of the device (Wi-Fi's networks, the sound
//! outputs, the power mode) and the actions that change it. Quick settings,
//! Settings, the desktop, a script and an agent read the same readings and
//! invoke the same actions, by address, through the session's action API.
//!
//! A service's actions are an [`Effect`](tilo_resource::Effect) vocabulary: its specs are derived
//! ([`offer`]) and an invocation is decoded back into the vocabulary
//! ([`decode`]) after the published spec checked its arguments and its
//! availability. The device calls behind them (`NetworkManager`, `BlueZ`,
//! `PipeWire`) block, so they run on the service's [`Worker`]: an action
//! is [`Started::Accepted`] at once and its result lands in the reading.
//!
//! What needs a person's answer is asked on an [`AskSender`]: the session
//! raises each question as an asked record its person answers.
//!
//! [`Services`] is the session's side: every service it started, with one
//! catalogue, one reader and one api over them.

pub use tilo_actions::asks;
pub mod lines;
pub mod notice;
mod worker;

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};

pub use asks::{Answer, AskReceiver, AskSender, Asked, Question};
pub use worker::{Jobs, LoopWake, Wake, Worker};

/// What an invocation started.
pub enum Started {
    /// It finished on return, with this output.
    Done(ActionOutput),
    /// It was taken and runs on the device; its result lands in the
    /// service's reading.
    Accepted,
    /// Its work is async (a signature, a commit into a workspace's document)
    /// and runs off the loop: the asker hears this answer when it lands,
    /// as it hears [`Self::Done`]'s at once.
    Later(tilo_actions::remote::Pending<Result<ActionOutput, ApiError>>),
}

impl std::fmt::Debug for Started {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Done(output) => f.debug_tuple("Done").field(output).finish(),
            Self::Accepted => f.write_str("Accepted"),
            Self::Later(_) => f.write_str("Later"),
        }
    }
}

/// Two answers still to come are never known to be the same.
impl PartialEq for Started {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Done(one), Self::Done(other)) => one == other,
            (Self::Accepted, Self::Accepted) => true,
            _ => false,
        }
    }
}

/// A place an invocation asked the session to open: the resource, and the view it is shown
/// through when it is not the resource's primary one (`docs/designs/app-language/one-app-model.md`
/// §3, "`open(r)` places r with its default view, beside where it was asked, for every app").
///
/// Opening a place is the system's, never a resource's own act (shell.md §8, "The canvas composes
/// views; it opens nothing"). A service that keeps a resource's document publishes its `open` as the
/// other actions are published — an agent and a view read the catalogue the same way — and answers
/// it here: the invocation changed nothing of the document, and the session places the resource
/// through its layout, as [`crate::Service::take_open`] hands it over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    /// The resource to place, by its published id.
    pub resource: String,
    /// The view to show it through; empty for its primary one.
    pub view: String,
    /// The place it stands beside, by the resource that place shows: the conversation whose turn
    /// asked, when an agent's invocation queued it. Empty means the place in front.
    pub beside: String,
}

/// One service the session runs.
pub trait Service {
    /// Who sits at this device, as the session knows them before it starts
    /// the service: the person's id, which what they do here is theirs
    /// under, and the ids they went by before this device had an identity.
    /// A service that records who changed what authors its changes as this
    /// person; one that records none ignores it.
    fn own_person(&mut self, _person: &str, _earlier: &[String]) {}

    /// What it publishes now: its resources, each with its actions.
    fn resources(&self) -> Vec<ResourceSpec>;

    /// The action at `address` it answers, as it would publish it: one of its published
    /// resources' by default. A service answering a family of addresses it cannot list (another
    /// of the person's devices' settings, an app's preference set for the first time) answers
    /// them too.
    fn resolve(&self, address: &ActionAddress) -> Option<tilo_actions::ActionSpec> {
        tilo_actions::api::resolve(&self.resources(), address).cloned()
    }

    /// What the actions on the row `row` are like now, when they differ from
    /// their declaration: a drive's write action while it is mounted, a
    /// window's verbs while its app is unresponsive. Read for every published
    /// child, so the palette, agents and scripts follow the row it is about;
    /// the row's own actions that are not named stay as they are.
    fn row_status(&self, _row: &str) -> Vec<tilo_actions::RowStatus> {
        Vec::new()
    }

    /// The reading of `resource` now, as its state's JSON; `None` for a
    /// resource it does not publish.
    fn read(&self, resource: &str) -> Option<Value>;

    /// What the lists its readings keep offer search, each item by the resource holding it: its
    /// own title and how choosing it opens it (a container, a drive, a printer, a journal
    /// record). Read with the resources, so a reading's items are found whether or not the app
    /// that shows them runs.
    fn search_rows(&self) -> Vec<(String, tilo_actions::ReadingRow)> {
        Vec::new()
    }

    /// Whether `parent`, a resource it publishes, keeps its items apart from
    /// [`Self::resources`], read a level at a time through [`Self::level`]: told from what the
    /// service is, never by reading the items, so a page naming thousands of records costs no
    /// read of what they hold.
    fn keeps_items(&self, _parent: &str) -> bool {
        false
    }

    /// The rows of the level directly under `parent`, a resource it publishes whose items
    /// [`Self::resources`] leaves out (a record's tasks, a notebook's notes): the `size` rows
    /// `admit` admits from the `offset`th on, as [`tilo_actions::api::survey_placed`] would list
    /// them under `parent`, and whether more follow. With `every`, `admit` admits every row, so
    /// the rows before `offset` are counted rather than published. `None` when it publishes no
    /// resource `parent` whose items it keeps apart.
    fn level(
        &mut self,
        _parent: &str,
        _page: (usize, usize),
        _every: bool,
        _admit: &mut dyn FnMut(&tilo_actions::api::PlacedAction) -> bool,
    ) -> Option<(Vec<tilo_actions::api::PlacedAction>, bool)> {
        None
    }

    /// [`Self::read`] for the app `app` reading in `workspace`: a resource of the device that
    /// answers for whoever reads it — this computer's Windows programs, whose sandbox and
    /// running state are the workspace's — reads that app's workspace. The default is the
    /// device's, read once for every reader.
    fn read_for(&self, _app: &str, _workspace: &str, resource: &str) -> Option<Value> {
        self.read(resource)
    }

    /// Carry out the action `action` of its resource `resource`.
    ///
    /// # Errors
    /// The API's refusal (no such action, bad arguments, unavailable) or
    /// why the device did not do it.
    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError>;

    /// The person who sits at this device, as [`Self::own_person`] told the service: whom a call
    /// made through an app is theirs under. `None` for a service that records none.
    fn person_at_this_device(&self) -> Option<&str> {
        None
    }

    /// [`Self::invoke`] for the app `app` acting in `workspace`: a device action whose work
    /// happens in a workspace — a Windows program opening under its sandbox — acts there. The
    /// person at this device acts through the app, so its reach stands, and a service that
    /// narrows an app reads the app from [`tilo_actions::Acting::app`]. An empty `app` is the
    /// person acting on their own surface, as the shell's own presses are.
    ///
    /// # Errors
    /// The API's refusal.
    fn invoke_for(
        &mut self,
        app: &str,
        _workspace: &str,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if app.is_empty() {
            return self.invoke(resource, action, arguments);
        }
        let acting = tilo_actions::Acting::person(self.person_at_this_device().unwrap_or_default())
            .in_app(app);
        let invoker = tilo_actions::ActionInvoker::admitted(&acting);
        self.invoke_as(&invoker, resource, action, arguments)
    }

    /// [`Self::invoke`] as `invoker` (an agent, a script), which what the change makes is
    /// attributed to. The default runs it as the person at this device, as [`Self::invoke`] does.
    ///
    /// # Errors
    /// The API's refusal.
    fn invoke_as(
        &mut self,
        _invoker: &tilo_actions::ActionInvoker,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        self.invoke(resource, action, arguments)
    }

    /// [`Self::invoke_as`] as a step of the run `run` (an agent's run, a task's): what the change
    /// makes is that run's, which History groups and an undo of the run takes back whole. The
    /// default runs it as [`Self::invoke_as`], for a service that keeps no history of its own.
    ///
    /// # Errors
    /// The API's refusal.
    fn invoke_in_run(
        &mut self,
        invoker: &tilo_actions::ActionInvoker,
        run: &tilo_actions::WorkGroup,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let _ = run;
        self.invoke_as(invoker, resource, action, arguments)
    }

    /// Take in what landed from the device since the last call. Whether a
    /// reading changed.
    fn poll(&mut self) -> bool {
        false
    }

    /// How long until something it keeps is due on a clock of its own — a
    /// package's trigger at the instant it names — so the session's wait ends
    /// then and its next pass does it. `None` when nothing it keeps is timed.
    fn wakes_in(&self) -> Option<std::time::Duration> {
        None
    }

    /// Wait until every device call it started has landed, and take them
    /// in: what a headless run does before it reads.
    fn settle(&mut self) {}

    /// The records `records` of the workspace it keeps resources in ([`Self::keep_in_workspace`])
    /// moved, written by an app, another device or the session, each by its route (empty for an
    /// app's own record, which lists its records): what it read of them it reads again at its
    /// next poll, and nothing else. A service that reads no workspace ignores it.
    fn records_moved(&mut self, _records: &std::collections::BTreeSet<String>) {}

    /// The store of the workspace it keeps resources in answered a command of the app `app` that
    /// a pass had gone on without: what it read as not answered yet it reads again at its next
    /// poll. A service that reads no workspace ignores it.
    fn store_answered(&mut self, _app: &str) {}

    /// The resources whose readings moved since the last call, by id: what
    /// a reader following a few of them reads again, and only those. `None`
    /// when it cannot say which, so any of its readings may have moved.
    fn moved(&mut self) -> Option<Vec<String>> {
        None
    }

    /// The compiled module of the app `app` whose documents it publishes, its
    /// description embedded: what a shell loads to draw those documents
    /// through the app's own views. `None` for an app it keeps nothing of.
    fn module(&self, _app: &str) -> Option<std::sync::Arc<[u8]>> {
        None
    }

    /// The places [`Self::invoke`] and [`Self::invoke_as`] were asked to open since this was last
    /// taken, each with the actor that asked: an invocation of a resource's `open` changes nothing
    /// of the document, and opening is the system's ([`Open`], shell.md §8, "The canvas composes
    /// views; it opens nothing"). The session places each through its layout, attributed to
    /// that actor and admitted as the same step `shell:layout#open` is. A service that
    /// publishes no `open` has nothing to take.
    fn take_open(&mut self) -> Vec<(tilo_actions::ActionInvoker, Open)> {
        Vec::new()
    }

    /// The place the invocations that follow are asked in, by the resource that place shows: the
    /// conversation of a turn an agent acts in, or empty for the place in front. A place an
    /// invocation opens stands beside it (`docs/designs/app-language/one-app-model.md` §3).
    /// [`crate::Services::invoke_as_beside`] sets it for one invocation; a service that opens no
    /// place has nothing to note.
    fn note_beside(&mut self, _beside: &str) {}

    /// The apps whose resources this service keeps, running their packages itself (the shell, a
    /// seeded session's Tasks): a connection's programs compile against their modules.
    fn apps(&self) -> Vec<String> {
        Vec::new()
    }

    /// Whether this service is the session's own document — the one document the packages the
    /// session runs itself (the shell) keep their documents in, published to every connection by
    /// its app. The session starts one when it runs the shell and no seeded document is among its
    /// services; a session with two would keep the shell's package twice.
    fn keeps_session_document(&self) -> bool {
        false
    }

    /// Keep the apps' resources this service runs over in the workspace the person is in, from
    /// now on: `store` answers the workspace's store for each app, the one the app's windows, an
    /// agent and the person's other devices write and read. Whether the service moved there.
    ///
    /// # Errors
    /// The workspace's store refused what the service wrote there.
    fn keep_in_workspace(
        &mut self,
        store: &std::rc::Rc<dyn WorkspaceStore>,
    ) -> Result<bool, String> {
        let _ = store;
        Ok(false)
    }

    /// Publish the package `share` names, which the session runs itself (the shell), with the
    /// records an app's are: its roots are made, and what its parts write into the document
    /// it keeps them in (`share.documents`) is published to every connection from then on.
    ///
    /// The default keeps none: a service that runs no package of its own has nothing to share.
    ///
    /// # Errors
    /// The package's roots cannot be made, or its document does not apply.
    fn share(&mut self, _share: &Share<'_>) -> Result<(), String> {
        Ok(())
    }

    /// Take in what the parts of a [`Self::share`]d package wrote into the document they share.
    /// Whether anything was.
    ///
    /// # Errors
    /// The changes do not apply.
    fn follow(&mut self) -> Result<bool, String> {
        Ok(false)
    }

    /// The outside origins this service keeps its documents in step with
    /// (`docs/architecture/apps.md` §1, §8): for each, the app whose package declares it and
    /// the origin's name (`imap`, `youtube`). The session starts one connector process per app
    /// and origin, in the sandbox the app's signed manifest declares for it, and hands the
    /// service the connection back with [`Self::connect`].
    fn connectors(&self) -> Vec<Connector> {
        Vec::new()
    }

    /// Reach the connector of `origin`, at the far end of `connection`: what the service asks
    /// the outside service, and what it answers, travel there. The session calls it once per
    /// [`Connector`] the service names, when it has started the connector.
    ///
    /// # Errors
    /// The connection cannot be used.
    #[cfg(unix)]
    fn connect(&mut self, _origin: &str, _connection: std::os::fd::OwnedFd) -> Result<(), String> {
        Ok(())
    }

    /// Keep what the documents of `app` reference in the content store `store` names for it: where
    /// an action too large to record whole keeps its large parts, which the session offers on that
    /// document's route so the document's other readers fetch them from there. A service that keeps no
    /// document of its own keeps none, and takes no store.
    fn lend_content(&mut self, _store: &mut dyn FnMut(&str) -> tilo_content::ContentStore) {}

    /// Mint the links to the resources this service publishes under the page `home` is (a
    /// `tilolang_tilo::share::LinkHome` as JSON): where the workspace's host serves them on the
    /// web, as the session lends it to an app's window. `None` where the host serves no page, and
    /// then `share-link` is refused with the system's words. A service with no link of its own
    /// takes none.
    fn lend_link_home(&mut self, _home: Option<&str>) {}

    /// Have `wake` called whenever an origin this service keeps in step answers, so the
    /// session's loop polls it and the answer lands in its documents.
    fn wake_origins(&mut self, _wake: Wake) {}

    /// Send the calls the apps this service runs make of other apps' actions, and of their own
    /// actions a person is asked about first, in `workspace`, each over the connection `connect`
    /// opens for the calling app: one the device's daemon vouches for as that app, as it vouches
    /// for the app's window, so the dispatch decides the call as it decides the window's and asks
    /// the person where it has to. Its answer wakes the session's loop with `wake`. A service
    /// that runs no app's code makes no such call.
    fn reach_workspace(&mut self, _connect: &ConnectApp, _workspace: &str, _wake: Wake) {}
}

/// One app's calls of actions in its workspace, sent over a connection the device's daemon
/// vouches for as that app.
pub trait AppCalls {
    /// Send `request` as the app's call, and follow it: `ended` is told how it ended, off the
    /// session's loop.
    ///
    /// # Errors
    /// The connection is gone, so the call was not sent.
    fn send(
        &self,
        request: tilo_actions::remote::InvokeRequest,
        ended: Box<dyn FnOnce(tilo_actions::remote::ReceiptStatus) + Send>,
    ) -> Result<(), String>;
}

/// The app a connection is vouched for as, and the record of it its calls are decided on: the
/// record the app's window joins, by its key and kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallsFrom {
    pub app: String,
    pub record: String,
    pub kind: String,
}

/// What opens the connection an app's calls go over ([`AppCalls`]).
pub type ConnectApp = std::rc::Rc<dyn Fn(&CallsFrom) -> Result<std::rc::Rc<dyn AppCalls>, String>>;

/// An outside origin a service keeps its documents in step with: the app whose package declares
/// it, and the origin's name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Connector {
    /// The app, by its package id (`so.tilo.tube`): the launch whose manifest names the
    /// origin, and whose sandbox the connector runs in.
    pub app: String,
    /// The origin's name, as the manifest and the app's capabilities name it (`youtube`).
    pub origin: String,
}

/// A package the session runs itself, handed to [`Service::share`]: which it is, its compiled
/// module, and the document its parts keep the documents in.
pub struct Share<'a> {
    /// The app's id, as its package names it (`so.tilo.shell`).
    pub app: &'a str,
    /// Its compiled module, its description embedded.
    pub wasm: &'a [u8],
    /// The store its parts write into and draw from, as the host that runs the package keeps it
    /// (a tilolang package's `ResourceStore`): the service publishes what it holds.
    pub store: &'a dyn std::any::Any,
}

/// The store of the workspace the person is in, as the session reaches it for the apps it runs
/// itself ([`Service::keep_in_workspace`]).
pub trait WorkspaceStore {
    /// Answer `command`, a store command in the store's encoding (JSON), for the resources of
    /// the app `app` in the workspace, with the reply in the same encoding. Bytes, as an app's
    /// connection carries them, so the session's services link no store of their own.
    ///
    /// A store the device's daemon holds may answer the store's [`Pending`](collab_types::store::wire::Reply::Pending)
    /// reply: it has not answered yet, which is not a refusal. A reader that meets it treats the
    /// command as one to ask again, and the views that read it as waiting, never failed.
    ///
    /// # Errors
    /// The workspace's store cannot be reached, or refused the command.
    fn command(&self, app: &str, command: &[u8]) -> Result<Vec<u8>, String>;

    /// The person's access in the workspace as its policy stands now: who its members are and
    /// what the person may do there. Every action the session's apps run into the workspace is
    /// decided by it, the actions their seeds run included, as an app's window decides them.
    /// `None` while the workspace's policy has not reached this device: nothing may run into the
    /// workspace until it has.
    fn access(&self) -> Option<tilo_actions::policy::MemberAccess>;

    /// The workspace's resources moved on elsewhere: answers the store kept of the reads it was
    /// asked are read again. A store that keeps none has nothing to forget.
    fn moved(&self) {}
}

/// `resource` offering every action of the vocabulary `E`.
pub use tilo_resource::offer;

/// Mark the action `action` of `resource` unavailable, with why: the
/// device has no such radio, the daemon is not running.
pub fn unavailable(resource: &mut ResourceSpec, action: &str, code: &str, reason: &str) {
    for spec in &mut resource.actions {
        if spec.id == action {
            *spec = spec.clone().unavailable(code, reason);
        }
    }
}

/// The effect of `E` an invocation of an action `resource` publishes names.
pub use tilo_resource::decode;

/// A reading as its JSON, for [`Service::read`].
#[must_use]
pub fn reading<T: serde::Serialize>(state: &T) -> Value {
    serde_json::to_value(state).unwrap_or_else(|error| {
        tracing::warn!(%error, "a service reading did not serialise");
        Value::Null
    })
}

/// How long one service may take in what landed on the session's turn before it is said: past it,
/// the frame a person is waiting for waits on the service.
const SLOW_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// One service's resources as [`Services`] last listed them, and the stamp of that list.
struct Listed {
    stamp: u64,
    resources: Vec<ResourceSpec>,
}

/// Every service the session started: one catalogue, reader and api.
#[derive(Default)]
pub struct Services {
    started: Vec<Box<dyn Service>>,
    /// Moves whenever what they publish may have changed: a service was
    /// added, an action ran, a reading landed. A reader of the catalogue
    /// reads it again only when this moved.
    revision: u64,
    /// Moves only when a service is added: the resources that are published
    /// at all, which a watcher of one no service serves asks about again
    /// then, and never at every reading of another.
    catalogue: u64,
    /// Per service, whether what it publishes may have changed since
    /// [`Self::moved_among`] last asked: what a service that cannot say
    /// which of its readings moved is read again for.
    stirred: Vec<bool>,
    /// Per service, what it publishes as last listed, its rows' statuses applied: `None` once it
    /// may have changed. A reading that lands on one service lists that one again and no other,
    /// so a catalogue of many services costs one service's list per change, not all of theirs.
    listed: std::cell::RefCell<Vec<Option<Listed>>>,
    /// How many lists [`Self::listed`] made: each list is stamped with the count it was made at.
    listings: std::cell::Cell<u64>,
    /// What opens the connections the services' apps call other apps over, once the session
    /// holds the workspace ([`Service::reach_workspace`]): a service added later reaches it too.
    connect: Option<(ConnectApp, String, Wake)>,
}

impl Services {
    /// Every outside origin the services keep their documents in step with, by app and origin:
    /// what the session starts connectors for.
    #[must_use]
    pub fn connectors(&self) -> Vec<Connector> {
        let mut connectors: Vec<Connector> = Vec::new();
        for service in &self.started {
            for connector in service.connectors() {
                if !connectors.contains(&connector) {
                    connectors.push(connector);
                }
            }
        }
        connectors
    }

    /// Have `wake` called whenever an origin a service keeps in step has an answer, so the
    /// session's loop polls the service and the answer lands in its documents.
    pub fn wake_origins(&mut self, wake: &Wake) {
        for service in &mut self.started {
            if !service.connectors().is_empty() {
                service.wake_origins(std::sync::Arc::clone(wake));
            }
        }
    }

    /// Send the calls the services' apps make of other apps' actions in `workspace` over the
    /// connections `connect` opens, waking the session's loop with `wake` when one is answered
    /// ([`Service::reach_workspace`]).
    pub fn reach_workspace(&mut self, connect: &ConnectApp, workspace: &str, wake: &Wake) {
        for service in &mut self.started {
            service.reach_workspace(connect, workspace, std::sync::Arc::clone(wake));
        }
        self.connect = Some((
            std::rc::Rc::clone(connect),
            workspace.to_owned(),
            std::sync::Arc::clone(wake),
        ));
    }

    /// Host `service` too.
    pub fn add(&mut self, mut service: Box<dyn Service>) {
        if let Some((connect, workspace, wake)) = &self.connect {
            service.reach_workspace(connect, workspace, std::sync::Arc::clone(wake));
        }
        self.started.push(service);
        self.stirred.push(true);
        self.listed.get_mut().push(None);
        self.catalogue = self.catalogue.wrapping_add(1);
        self.revision = self.revision.wrapping_add(1);
    }

    /// The resources that are published at all, as a number that moves only
    /// when a service is added: equal revisions publish the same set.
    #[must_use]
    pub const fn catalogue_revision(&self) -> u64 {
        self.catalogue
    }

    /// Of `followed`, the resources whose readings moved since the last
    /// call: each service names those of its readings that moved, and one
    /// that cannot say which names every followed resource it publishes,
    /// once something of its moved.
    pub fn moved_among(
        &mut self,
        followed: &std::collections::BTreeSet<String>,
    ) -> std::collections::BTreeSet<String> {
        let mut moved = std::collections::BTreeSet::new();
        for (service, stirred) in self.started.iter_mut().zip(&mut self.stirred) {
            let was_stirred = std::mem::take(stirred);
            match service.moved() {
                Some(ids) => moved.extend(ids.into_iter().filter(|id| followed.contains(id))),
                None if was_stirred => moved.extend(
                    followed
                        .iter()
                        .filter(|id| service.read(id).is_some())
                        .cloned(),
                ),
                None => {}
            }
        }
        moved
    }

    /// The compiled module of the app `app`, from the service keeping its
    /// documents; see [`Service::module`].
    #[must_use]
    pub fn module(&self, app: &str) -> Option<std::sync::Arc<[u8]>> {
        self.started.iter().find_map(|service| service.module(app))
    }

    /// The places the services were asked to open since this was last taken, each with the actor
    /// that asked; see [`Service::take_open`].
    #[must_use]
    pub fn take_open(&mut self) -> Vec<(tilo_actions::ActionInvoker, Open)> {
        let opened: Vec<(tilo_actions::ActionInvoker, Open)> = self
            .started
            .iter_mut()
            .flat_map(|service| service.take_open())
            .collect();
        if !opened.is_empty() {
            self.changed();
        }
        opened
    }

    /// The apps whose packages the services run themselves; see [`Service::apps`].
    #[must_use]
    pub fn apps(&self) -> Vec<String> {
        self.started
            .iter()
            .flat_map(|service| service.apps())
            .collect()
    }

    /// Tell every service the records `records` of the workspace they keep resources in moved
    /// ([`Service::records_moved`]).
    pub fn records_moved(&mut self, records: &std::collections::BTreeSet<String>) {
        if records.is_empty() {
            return;
        }
        for service in &mut self.started {
            service.records_moved(records);
        }
    }

    /// Tell every service the workspace's store answered commands of the apps `apps` that a pass
    /// had gone on without ([`Service::store_answered`]).
    pub fn store_answered(&mut self, apps: &[String]) {
        for service in &mut self.started {
            for app in apps {
                service.store_answered(app);
            }
        }
    }

    /// Keep the apps' resources the services run over in the workspace the person is in, from
    /// now on ([`Service::keep_in_workspace`]). Whether any service moved there.
    ///
    /// # Errors
    /// The workspace's store refused what a service wrote there.
    pub fn keep_in_workspace(
        &mut self,
        store: &std::rc::Rc<dyn WorkspaceStore>,
    ) -> Result<bool, String> {
        let mut moved = false;
        let mut refused = None;
        // One service the store refuses leaves the others to move.
        for service in &mut self.started {
            match service.keep_in_workspace(store) {
                Ok(kept) => moved |= kept,
                Err(error) => refused = refused.or(Some(error)),
            }
        }
        if moved {
            self.changed();
        }
        refused.map_or(Ok(moved), Err)
    }

    /// Keep what the services' documents reference in the store `store` names for each document's app:
    /// what the session lends the documents it keeps itself (see [`Service::lend_content`]).
    pub fn lend_content(&mut self, store: &mut dyn FnMut(&str) -> tilo_content::ContentStore) {
        for service in &mut self.started {
            service.lend_content(store);
        }
    }

    /// Lend every service the page the workspace's resources open on the web: what a resource's
    /// `share-link` mints under (see [`Service::lend_link_home`]).
    pub fn lend_link_home(&mut self, home: Option<&str>) {
        for service in &mut self.started {
            service.lend_link_home(home);
        }
    }

    /// Publish the package `share` names, which the session runs itself (the shell), with the
    /// apps' documents: offered to every service, the one keeping those documents takes it.
    ///
    /// # Errors
    /// A service's document does not apply.
    pub fn share(&mut self, share: &Share<'_>) -> Result<(), String> {
        for service in &mut self.started {
            service.share(share)?;
        }
        self.changed();
        Ok(())
    }

    /// Take in what the parts of the packages [`Self::share`]d wrote into the documents they
    /// share since the last pass, and publish it. Whether anything was.
    ///
    /// # Errors
    /// A service's shared document does not apply.
    pub fn follow_shared(&mut self) -> Result<bool, String> {
        let mut followed = false;
        for service in &mut self.started {
            followed |= service.follow()?;
        }
        if followed {
            self.changed();
        }
        Ok(followed)
    }

    /// [`Self::invoke`] as `invoker` (an agent, a script): what the change it makes is
    /// attributed to, as a step of the run `run` when it is one of a run's
    /// ([`Service::invoke_in_run`]). The service's own api decides whether the caller may.
    ///
    /// # Errors
    /// The service's refusal.
    pub fn invoke_as(
        &mut self,
        invoker: &tilo_actions::ActionInvoker,
        run: Option<&tilo_actions::WorkGroup>,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        self.invoke_as_beside(invoker, run, resource, action, arguments, "")
    }

    /// [`Self::invoke_as`] with the place the ask is in named: the resource the place shows — the
    /// conversation of the turn an agent asks in — or empty for the place in front. A place the
    /// invocation opens stands beside it (`docs/designs/app-language/one-app-model.md` §3).
    ///
    /// # Errors
    /// The service's refusal.
    pub fn invoke_as_beside(
        &mut self,
        invoker: &tilo_actions::ActionInvoker,
        run: Option<&tilo_actions::WorkGroup>,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
        beside: &str,
    ) -> Result<Started, ApiError> {
        let address = ActionAddress::new(resource, action);
        let index = self
            .started
            .iter()
            .position(|service| {
                tilo_actions::api::resolve(&service.resources(), &address).is_some()
            })
            .ok_or_else(|| ApiError::Unknown(address.clone()))?;
        let service = self
            .started
            .get_mut(index)
            .ok_or_else(|| ApiError::Unknown(address.clone()))?;
        service.note_beside(beside);
        let started = match run {
            Some(run) => service.invoke_in_run(invoker, run, resource, action, arguments),
            None => service.invoke_as(invoker, resource, action, arguments),
        };
        if let Some(stirred) = self.stirred.get_mut(index) {
            *stirred = true;
        }
        if started.is_ok() {
            self.moved(index);
        }
        started
    }

    /// Where what they publish stands: equal revisions publish the same.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// What every service publishes may have changed.
    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.listed.get_mut().fill_with(|| None);
    }

    /// What the service at `index` publishes may have changed, and no other's.
    fn moved(&mut self, index: usize) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(listed) = self.listed.get_mut().get_mut(index) {
            *listed = None;
        }
    }

    /// Whether it hosts none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.started.is_empty()
    }

    /// Everything the services publish now.
    #[must_use]
    pub fn resources(&self) -> Vec<ResourceSpec> {
        let mut all = Vec::new();
        self.each_listed(&mut |_, _, resources| all.extend(resources.iter().cloned()));
        all
    }

    /// What each service publishes now, in the order they were added, with the stamp of its
    /// list: a stamp moves only when that service's list was made again, so a reader that keeps
    /// what it made of each service's list makes it again for the one whose stamp moved, not for
    /// all of them at every reading.
    pub fn each_listed(&self, visit: &mut dyn FnMut(usize, u64, &[ResourceSpec])) {
        let mut listed = self.listed.borrow_mut();
        listed.resize_with(self.started.len(), || None);
        for (at, (service, kept)) in self.started.iter().zip(listed.iter_mut()).enumerate() {
            let listed = kept.get_or_insert_with(|| {
                let mut resources = service.resources();
                tilo_actions::apply_row_statuses(&mut resources, |row| service.row_status(row));
                let stamp = self.listings.get().wrapping_add(1);
                self.listings.set(stamp);
                Listed { stamp, resources }
            });
            visit(at, listed.stamp, &listed.resources);
        }
    }

    /// The reading of `resource`, from the service publishing it.
    #[must_use]
    pub fn read(&self, resource: &str) -> Option<Value> {
        self.started
            .iter()
            .find_map(|service| service.read(resource))
    }

    /// The items the services' readings list, each by the resource whose reading lists it, as
    /// search finds them.
    #[must_use]
    pub fn search_rows(&self) -> Vec<(String, tilo_actions::ReadingRow)> {
        self.started
            .iter()
            .flat_map(|service| service.search_rows())
            .collect()
    }

    /// Whether a service keeps the items of `parent` apart ([`Service::keeps_items`]).
    #[must_use]
    pub fn keeps_items(&self, parent: &str) -> bool {
        self.started
            .iter()
            .any(|service| service.keeps_items(parent))
    }

    /// The rows of the level directly under `parent`, from the service publishing it whose items
    /// it keeps apart ([`Service::level`]); `None` when none does.
    pub fn level(
        &mut self,
        parent: &str,
        page: (usize, usize),
        every: bool,
        admit: &mut dyn FnMut(&tilo_actions::api::PlacedAction) -> bool,
    ) -> Option<(Vec<tilo_actions::api::PlacedAction>, bool)> {
        self.started
            .iter_mut()
            .find_map(|service| service.level(parent, page, every, admit))
    }

    /// The reading of `resource` for the app `app` reading in `workspace`: a device resource that
    /// answers for its reader is read as that app's workspace.
    #[must_use]
    pub fn read_for(&self, app: &str, workspace: &str, resource: &str) -> Option<Value> {
        self.started
            .iter()
            .find_map(|service| service.read_for(app, workspace, resource))
    }

    /// Carry out `action` of `resource` for the app `app` acting in `workspace`: on the service
    /// that answers it, as [`Self::invoke`] finds it, so an app reaches what a service answers
    /// beyond what it lists (the setter of a preference the app never set before).
    ///
    /// # Errors
    /// The service's refusal.
    pub fn invoke_for(
        &mut self,
        app: &str,
        workspace: &str,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Option<Result<Started, ApiError>> {
        let address = ActionAddress::new(resource, action);
        let index = self
            .started
            .iter()
            .position(|service| service.resolve(&address).is_some())?;
        let service = self.started.get_mut(index)?;
        let started = service.invoke_for(app, workspace, resource, action, arguments);
        if let Some(stirred) = self.stirred.get_mut(index) {
            *stirred = true;
        }
        if started.is_ok() {
            self.changed();
        }
        Some(started)
    }

    /// The reading of `resource`, as what its service publishes; `None` when no service publishes
    /// it or it does not read back.
    #[must_use]
    pub fn published<T: serde::de::DeserializeOwned>(&self, resource: &str) -> Option<T> {
        serde_json::from_value(self.read(resource)?)
            .inspect_err(|error| tracing::warn!(%error, resource, "a reading does not read back"))
            .ok()
    }

    /// Invoke `action` of `resource` on the service publishing it; `None`
    /// when no service does. An action whose contract asks for
    /// confirmation (restart, power off) is refused with
    /// [`ApiError::ConfirmationRequired`]; once the person confirmed it,
    /// the caller invokes it with [`Self::invoke_confirmed`].
    pub fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Option<Result<Started, ApiError>> {
        self.route(resource, action, arguments, false, None)
    }

    /// [`Self::invoke`] as `invoker` (an agent, a script), behind the same confirmation:
    /// what the change it makes is attributed to, where the API's caller is not the person.
    pub fn invoke_by(
        &mut self,
        invoker: &tilo_actions::ActionInvoker,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Option<Result<Started, ApiError>> {
        self.route(resource, action, arguments, false, Some(invoker))
    }

    /// [`Self::invoke`] after the person confirmed it.
    pub fn invoke_confirmed(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Option<Result<Started, ApiError>> {
        self.route(resource, action, arguments, true, None)
    }

    fn route(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
        confirmed: bool,
        invoker: Option<&tilo_actions::ActionInvoker>,
    ) -> Option<Result<Started, ApiError>> {
        let address = ActionAddress::new(resource, action);
        let (index, asks) = self
            .started
            .iter()
            .enumerate()
            .find_map(|(index, service)| {
                let spec = service.resolve(&address)?;
                let asks = !matches!(
                    spec.confirmation_for_json(arguments),
                    tilo_actions::ConfirmationPolicy::None
                );
                Some((index, asks))
            })?;
        if asks && !confirmed {
            return Some(Err(ApiError::ConfirmationRequired));
        }
        let service = self.started.get_mut(index)?;
        let started = match invoker {
            Some(invoker) => service.invoke_as(invoker, resource, action, arguments),
            None => service.invoke(resource, action, arguments),
        };
        if let Some(stirred) = self.stirred.get_mut(index) {
            *stirred = true;
        }
        self.moved(index);
        Some(started)
    }

    /// Take in what landed on every service. Whether a reading changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        let listed = self.listed.get_mut();
        listed.resize_with(self.started.len(), || None);
        for ((service, stirred), kept) in self
            .started
            .iter_mut()
            .zip(&mut self.stirred)
            .zip(listed.iter_mut())
        {
            let began = std::time::Instant::now();
            let moved = service.poll();
            // A service polls on the session's turn: one that holds it holds every frame, and
            // a person typing feels each millisecond of it.
            let took = began.elapsed();
            if took > SLOW_POLL {
                let published = service.resources();
                let kind = published.first().map_or("", |spec| spec.kind.as_str());
                tracing::warn!(
                    service = kind,
                    took_ms = took.as_millis(),
                    "a service held the session's turn taking in what landed"
                );
            }
            if moved {
                *kept = None;
            }
            *stirred |= moved;
            changed |= moved;
        }
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        changed
    }

    /// How long until the soonest thing a service keeps is due: the session ends
    /// its wait then (see [`Service::wakes_in`]).
    #[must_use]
    pub fn wakes_in(&self) -> Option<std::time::Duration> {
        self.started
            .iter()
            .filter_map(|service| service.wakes_in())
            .min()
    }

    /// Wait for every service's device calls to land.
    pub fn settle(&mut self) {
        for service in &mut self.started {
            service.settle();
        }
        self.stirred.fill(true);
        self.changed();
    }
}

/// Several services served as one: what a helper process serving more
/// than one over its pipes ([`lines::serve`]) hands it. The session asked
/// the person first where an action asks it, so what arrives is confirmed.
impl Service for Services {
    fn resources(&self) -> Vec<ResourceSpec> {
        Self::resources(self)
    }

    fn read(&self, resource: &str) -> Option<Value> {
        Self::read(self, resource)
    }

    fn level(
        &mut self,
        parent: &str,
        page: (usize, usize),
        every: bool,
        admit: &mut dyn FnMut(&tilo_actions::api::PlacedAction) -> bool,
    ) -> Option<(Vec<tilo_actions::api::PlacedAction>, bool)> {
        Self::level(self, parent, page, every, admit)
    }

    fn keeps_items(&self, parent: &str) -> bool {
        Self::keeps_items(self, parent)
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        self.invoke_confirmed(resource, action, arguments)
            .unwrap_or_else(|| Err(ApiError::Unknown(ActionAddress::new(resource, action))))
    }

    fn poll(&mut self) -> bool {
        Self::poll(self)
    }

    fn wakes_in(&self) -> Option<std::time::Duration> {
        Self::wakes_in(self)
    }

    fn settle(&mut self) {
        Self::settle(self);
    }

    fn module(&self, app: &str) -> Option<std::sync::Arc<[u8]>> {
        Self::module(self, app)
    }

    fn apps(&self) -> Vec<String> {
        Self::apps(self)
    }

    #[cfg(unix)]
    fn connect(&mut self, origin: &str, connection: std::os::fd::OwnedFd) -> Result<(), String> {
        // The service that names `origin` takes it; a session with two is asked for the first.
        let mut connection = Some(connection);
        for service in &mut self.started {
            if !service
                .connectors()
                .iter()
                .any(|connector| connector.origin == origin)
            {
                continue;
            }
            let Some(given) = connection.take() else {
                break;
            };
            service.connect(origin, given)?;
        }
        Ok(())
    }

    fn reach_workspace(&mut self, connect: &ConnectApp, workspace: &str, wake: Wake) {
        Self::reach_workspace(self, connect, workspace, &wake);
    }
}

#[cfg(test)]
mod tests;
