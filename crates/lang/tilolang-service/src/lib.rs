//! A workspace's tilolang resources as a session service: every root and item a loaded package
//! holds is a session resource, read through [`Service::read`] and changed through its actions.
//!
//! Nothing here is per app. The catalogue is the workspace's published trees, kept by the
//! incremental republisher ([`Publications`]), with each package's own actions beside them,
//! exactly as an app's instance publishes them on its connection. A resource's reading is its
//! fields as the runtime reads them, each by its field id, encoded as the runtime encodes a
//! value ([`tilolang_runtime::value::to_json`]); a reference in it names the resource it points
//! at by its published id (`tl:<app>:<id>`) and its type as `<app>#<Type>`. That is what a
//! runtime that loads the package as another app's
//! ([`tilolang_runtime::Runtime::load_foreign_package`]) reads back
//! ([`tilolang_runtime::Runtime::set_reading`]): the shell composes a note's own view over the
//! note's reading, and the reading is the resource the notes app shows.
//!
//! Every resource lives in the device's one resource store, which the host's runtime reads and
//! writes ([`tilolang_tilo::resources::ResourceStore`]). An invocation is the published action's own:
//! the API builds it through the action's spec, which runs it in the runtime as the invoker's
//! step, and what it wrote is sent to the store when the run ends. What the workspace wrote
//! elsewhere reaches the store, which tells this service through its watch.
//!
//! Each published root carries the history verbs every app's resource answers: its versions are
//! listed from the store, and an invocation is taken back by the store's undo, here as in an
//! app's instance, so a resource no app's process holds still offers its History and its undo.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use collab_types::history::verbs::{self, EDIT_TYPE, HistoryEdit, HistoryView, VIEW_TYPE};
use serde_json::{Map, Value as Json};
use tilo_actions::remote::signed_invocation::PRESS_RUN_LIMIT_NS;
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_resource::Effect as _;
use tilo_service::{Service, Started};
use tilolang_runtime::InvokeOutcome;
use tilolang_runtime::store::{ChangeNote, Mutation, Scalar, Store as _};
use tilolang_runtime::value::{ResourceRef, Value};

use tilolang_tilo::action::{ACTION_TYPE, DynAction, EDIT_FLAG_ACTION, EDIT_TEXT_ACTION};
use tilolang_tilo::host::Host;
use tilolang_tilo::naming::resource_id;
use tilolang_tilo::publish::{Planner, Publications, publish_package, split_published};
use tilolang_tilo::readings::{reading_of, resource_at};
use tilolang_tilo::runtime::Actor;
use tilolang_tilo::versions::{each_published, published_refs, store_ref, version_entry, versions};

mod calls;
pub mod notices;

/// The history verbs a published root answers here: undo and redo through the store's undo, and
/// its versions as the store keeps them, and what differs from one of them now.
const HISTORY_VERBS: [&str; 8] = [
    "undo",
    "redo",
    "history",
    "diff",
    "restore",
    "checkpoint",
    "review-restore",
    "restore-reviewed",
];

/// How many versions the history verb lists when it is not told.
const HISTORY_LAST: usize = 50;

/// What fills an app's resources in a workspace that holds none of them yet.
type Seed = Box<dyn Fn(&Host) -> Result<(), String>>;

/// The seed has landed. Until the workspace answers its listing the local sample is
/// read-only, and only visible while that same store still answers for the same owner.
struct AcceptedSeed {
    store: std::rc::Weak<dyn tilo_service::WorkspaceStore>,
    access: tilo_actions::policy::MemberAccess,
    current: bool,
    withdrawal_reported: bool,
}

impl AcceptedSeed {
    fn here(&self, store: &std::rc::Rc<dyn tilo_service::WorkspaceStore>) -> bool {
        std::ptr::addr_eq(self.store.as_ptr(), std::rc::Rc::as_ptr(store))
    }
}

/// The workspace's tilolang resources, published to the session.
pub struct ResourceService {
    /// The runtime the resources are read through, over the device's resource store.
    host: Host,
    planner: Arc<dyn Planner>,
    publications: Publications,
    /// What moved in the store since the last poll: a reading moves with any field of its
    /// resource, also one no published tree shows (a note's body).
    watch: tilolang_tilo::resources::Watch,
    /// Who the changes made here are steps of.
    person: String,
    /// What `now` reads: the system time, or what a test fixes.
    clock: Box<dyn Fn() -> String>,
    /// The resources whose readings moved since [`Service::moved`] was last asked, by their
    /// published ids, and whether something moved that names no one resource (the workspace
    /// moved on elsewhere).
    moved: BTreeSet<String>,
    moved_unsaid: bool,
    /// The packages the session runs itself (the shell), whose resources it keeps beside the
    /// apps': each its compiled module, its description embedded, so a connection reads the
    /// package's resources by its app as it reads any app's.
    shared: BTreeMap<String, Arc<[u8]>>,
    /// The outside services its packages' types with an origin are kept in step with, by
    /// origin (`imap`, `youtube`): each native code this service runs beside the resources,
    /// reached through the connection the session hands it ([`Service::connect`]).
    origins: tilolang_tilo::origin::Origins,
    /// What wakes the session's loop when an origin has an answer and work waits.
    origin_waker: Option<tilolang_tilo::background::Waker>,
    /// The notices this device shows its person, and what it told already
    /// ([`crate::notices::Notices`]).
    notices: crate::notices::Notices,
    /// Where they are shown: the session's notifications. Until it is set, nothing is shown.
    tell: Option<Box<dyn tilo_service::notice::Notices>>,
    /// The places a resource's `open` asked the session for since [`Service::take_open`] last
    /// took them, each with the actor that asked: opening is the session's arranging step, never
    /// a change of the resource.
    opens: Vec<(tilo_actions::ActionInvoker, tilo_service::Open)>,
    /// The place the invocation now running is asked in, by the resource that place shows — the
    /// conversation of the turn an agent asks in — or empty for the place in front: what a
    /// resource it opens stands beside ([`Service::note_beside`]).
    beside: String,
    /// The one app this service publishes ([`Self::of_app`]); `None` for every package it loads.
    only: Option<String>,
    /// The words its host reads in, kept for a host opened again over another store
    /// ([`Self::share`]).
    words: Option<std::rc::Rc<dyn tilolang_tilo::runtime::Words>>,
    /// Whether this service is the session's own ([`Self::session_document`]): the one that
    /// publishes the packages the session runs itself (the shell), started whether or not the
    /// session seeds any app, so a program names the shell the session shows.
    session_document: bool,
    /// What fills the app's resources in a workspace that holds none of them yet
    /// ([`Self::set_seed`]).
    seed: Option<Seed>,
    /// Whether the service reads and writes the workspace's store
    /// ([`Service::keep_in_workspace`]).
    in_workspace: bool,
    /// The workspace store a move began its seed in. A move asked again after a pass went on
    /// without the workspace's answers seeds that workspace again, whatever of the seed it took:
    /// that part is the resources this seed writes, not a workspace that holds the app already.
    seeding: Option<std::rc::Weak<dyn tilo_service::WorkspaceStore>>,
    /// A completed seed waiting only for its first listing. Never write it again on a read retry.
    seeded: Option<AcceptedSeed>,
    /// Where the app's resources open on the web, where this host mints their links
    /// ([`tilolang_tilo::share`]): set by the session that knows the workspace's entry.
    link_home: Option<tilolang_tilo::share::LinkHome>,
    /// The connection the app's calls of other apps go over, once the session holds the
    /// workspace ([`Service::reach_workspace`]).
    out: Option<calls::OutCalls>,
    /// The invocations whose run read what the workspace's store had not answered yet, each run
    /// again on the poll after the store answers, as a view that read it draws again.
    unanswered: Vec<Unanswered>,
}

/// An invocation that met a read the workspace's store had not answered yet: its run was rolled
/// back, and it runs again, as it was asked, once the store answers.
struct Unanswered {
    action: String,
    resource: String,
    arguments: Map<String, Json>,
    invoker: tilo_actions::ActionInvoker,
    /// How it was admitted when it was asked: the person's press or approve it ran as, which its
    /// run again is too, so what its own code calls is decided as it was the first time.
    admitted: tilolang_tilo::page::Admitted,
    /// When it was admitted to wait, in seconds since the epoch. A press covers a run for
    /// [`PRESS_RUN_LIMIT_NS`], and the store answering after that is no longer the press's run.
    held_since: Option<i64>,
    answer: tilo_actions::remote::Completer<Result<ActionOutput, ApiError>>,
}

impl Unanswered {
    /// Whether the store answered within the press's run: no later than [`PRESS_RUN_LIMIT_NS`]
    /// after it was admitted. A session's own press carries no signed time, so the wait begins
    /// when the press is admitted. Past the bound, or with an unread clock, it is not: a wait is
    /// never answered longer than a press covers it.
    fn within_press_run(&self, now: Option<i64>) -> bool {
        let (Some(held), Some(now)) = (self.held_since, now) else {
            return false;
        };
        let limit = i64::try_from(PRESS_RUN_LIMIT_NS / 1_000_000_000).unwrap_or(i64::MAX);
        now.saturating_sub(held) <= limit
    }
}

/// Whether `error` is a run that met a read the workspace's store has not answered yet: one that
/// waits, never one that failed.
fn waits_on_the_store(error: &ApiError) -> bool {
    tilolang_runtime::store::not_answered(&error.to_string())
}

impl ResourceService {
    /// The resources `host` reads, its packages loaded, published for `person`.
    #[must_use]
    pub fn new(host: Host, person: impl Into<String>) -> Self {
        let person: String = person.into();
        let planner: Arc<dyn Planner> = Arc::new(host.handle());
        let publications = Publications::new(&host);
        let watch = host.store().watch();
        let mut service = Self {
            host,
            planner,
            publications,
            watch,
            notices: crate::notices::Notices::new(person.clone()),
            tell: None,
            person,
            clock: Box::new(tilolang_tilo::clock::system_time),
            moved: BTreeSet::new(),
            moved_unsaid: false,
            shared: BTreeMap::new(),
            origins: tilolang_tilo::origin::Origins::default(),
            origin_waker: None,
            opens: Vec::new(),
            beside: String::new(),
            only: None,
            words: None,
            session_document: false,
            seed: None,
            in_workspace: false,
            seeding: None,
            seeded: None,
            link_home: None,
            out: None,
            unanswered: Vec::new(),
        };
        service.publications.update(&service.host, &service.planner);
        let _ = service.watch.take();
        service
    }

    /// The session's own service, which publishes the packages the session runs itself (the
    /// shell, [`Service::share`]): started whether or not the session seeds any app, so the
    /// package the shell actually shows is one a REPL's or an agent's program names, and its
    /// resources are read by its app as Notes' are.
    #[must_use]
    pub fn session_document(host: Host, person: impl Into<String>) -> Self {
        Self {
            session_document: true,
            ..Self::new(host, person)
        }
    }

    /// The resources of the app `app` that `host` reads, its package loaded (with the packages it
    /// is made with), published for `person`: the packages it is made with are its own parts,
    /// which another app's service offers again where it is made with them too.
    #[must_use]
    pub fn of_app(app: impl Into<String>, host: Host, person: impl Into<String>) -> Self {
        Self {
            only: Some(app.into()),
            ..Self::new(host, person)
        }
    }

    /// Mint the links this service answers for its resources under `home`, where the workspace's
    /// host announces a page ([`tilolang_tilo::share`]); without one `share-link` is refused, as an
    /// app's root refuses it.
    pub fn set_link_home(&mut self, home: Option<tilolang_tilo::share::LinkHome>) {
        self.link_home = home;
    }

    /// Fill the app's resources with `seed` where they are kept in a workspace the person owns
    /// that holds none of them yet ([`Service::keep_in_workspace`]): a development session's seed
    /// data, written once, and never into a workspace the person joined.
    pub fn set_seed(&mut self, seed: impl Fn(&Host) -> Result<(), String> + 'static) {
        self.seed = Some(Box::new(seed));
    }

    /// Read and write `store` from now on, with every package the host runs loaded again over it.
    /// The store is the one the session's own parts write into (the shell's), whose host decides
    /// their actions by the shell's own policy; this service only reads it and publishes it.
    fn rehost(&mut self, store: tilolang_tilo::resources::ResourceStore) -> Result<(), String> {
        let host = self.host_over(store, || None)?;
        let publications = Publications::new(&host);
        let planner = Arc::new(host.handle());
        self.install(host, publications, planner);
        Ok(())
    }

    /// A host over `store` with every package this service's host runs loaded again over it,
    /// deciding every action it runs by `access`: the person's access where `store` keeps its
    /// resources.
    fn host_over(
        &self,
        store: tilolang_tilo::resources::ResourceStore,
        access: impl Fn() -> Option<tilo_actions::policy::MemberAccess> + 'static,
    ) -> Result<Host, String> {
        let host = Host::open(store, self.host.viewer().clone(), None, access)
            .map_err(|error| error.to_string())?;
        if let Some(words) = &self.words {
            host.set_words(std::rc::Rc::clone(words));
        }
        for package in self.host.packages() {
            host.load_module(&package.wasm, package.meta.clone(), package.ids.clone())
                .map_err(|error| format!("{}: {error}", package.meta.app))?;
        }
        // The apps it does not run, described here again (the workspace's members,
        // `use tilo.workspace`): the seed that fills this store, and an action invoked on it
        // later, reads their roots as it does on the host this one replaces.
        for meta in self.host.runtime().descriptions() {
            host.runtime()
                .load_foreign(meta.clone())
                .map_err(|error| format!("{}: {error}", meta.app))?;
        }
        Ok(host)
    }

    /// Read and write through `host` from now on.
    fn install(&mut self, host: Host, publications: Publications, planner: Arc<dyn Planner>) {
        self.planner = planner;
        self.publications = publications;
        self.watch = host.store().watch();
        self.host = host;
        // The connector an origin was reached over is the same one across a new host: what the
        // packages hand their outside effects is routed to it there too, so a record moved into
        // the workspace keeps reaching the service that keeps it in step.
        self.route_effects();
        // And the connection its app calls other apps over.
        self.send_calls();
    }

    /// Send what the app's code calls of other apps over the connection the daemon vouches for
    /// as the app. A service that publishes every package it
    /// loads calls nothing as one app.
    fn send_calls(&self) {
        if let (Some(out), Some(app)) = (&self.out, &self.only) {
            out.install(&self.host, app, &self.person);
        }
    }

    /// What an effect of a package's action hands an origin goes to that origin; anything this
    /// service does not carry out itself (the development log's `post`) goes to the log, as a
    /// window without a sink does.
    fn route_effects(&self) {
        if self.origins.borrow().is_empty() {
            return;
        }
        self.host
            .runtime()
            .set_sink(tilolang_tilo::origin::RoutingSink {
                origins: std::rc::Rc::clone(&self.origins),
                rest: Box::new(tilolang_tilo::sink::LogSink::dev()),
            });
    }

    /// Read the resources in `words`.
    pub fn set_words(&mut self, words: std::rc::Rc<dyn tilolang_tilo::runtime::Words>) {
        self.host.set_words(std::rc::Rc::clone(&words));
        self.words = Some(words);
    }

    /// A replaced route, withdrawn access or different person cannot inherit a pending listing.
    fn seed_visible(&self) -> bool {
        self.seeded.as_ref().is_none_or(|seed| {
            seed.current
                && seed.access.person_id() == Some(self.person.as_str())
                && seed
                    .store
                    .upgrade()
                    .and_then(|store| store.access())
                    .as_ref()
                    == Some(&seed.access)
        })
    }

    /// Whether this service publishes the resources and actions of `app`.
    fn offers(&self, app: &str) -> bool {
        self.only.as_deref().is_none_or(|only| only == app) && !self.each_members_own(app)
    }

    /// Whether this service keeps `app`'s resources: the app's own service, or the session's for
    /// the packages it runs itself (the shell); the session's loads every package to read it.
    fn answers_for(&self, app: &str) -> bool {
        match &self.only {
            Some(only) => only == app && self.offers(app),
            None if self.session_document => self.shared.contains_key(app),
            None => {
                self.shared.contains_key(app)
                    || self.keeps_own_resources(app).is_some() && self.offers(app)
            }
        }
    }

    /// Whether each member keeps `app`'s records in their own workspace: the person's own app
    /// instance publishes them, never the workspace's service. The shell's are the session's.
    fn each_members_own(&self, app: &str) -> bool {
        self.keeps_own_resources(app) == Some(true)
            && !(self.session_document && app == "so.tilo.shell")
    }

    /// Whether `app`'s loaded package says each member keeps its records; `None` when no package
    /// of it is loaded. Read where the host keeps the package: the services' page asks this of
    /// every action it lists, each time it is made again, and a copy of the package each time
    /// (every view, action and type it declares) held the session's loop for seconds a page.
    fn keeps_own_resources(&self, app: &str) -> Option<bool> {
        self.host.find_in_packages(|package| {
            (package.meta.app == app).then(|| package.meta.keeps_own_resources())
        })
    }

    /// Publish the package `share` names, which the session runs itself, with the apps' this
    /// service publishes: its roots are made in the store, and what its parts write there is
    /// published from then on, as the store's watch tells it. A REPL or an agent's task reads and
    /// changes them by the package's app, as it does Notes'.
    ///
    /// Only the session's own service ([`Self::session_document`]) publishes the packages the
    /// session runs itself.
    pub fn share(&mut self, share: &tilo_service::Share<'_>) -> Result<(), String> {
        if !self.session_document || self.only.is_some() {
            return Ok(());
        }
        let Some(meta) = tilolang_tilo::runtime::Meta::from_wasm(share.wasm) else {
            return Err(format!("{} carries no description", share.app));
        };
        // The package's resources are in the store its parts write into: the service reads that
        // one from now on.
        if let Some(store) = share
            .store
            .downcast_ref::<tilolang_tilo::resources::ResourceStore>()
            && !store.same(self.host.store())
        {
            self.rehost(store.clone())?;
        }
        self.host
            .load_module(share.wasm, meta.clone(), String::new())
            .map_err(|error| format!("{}: {error}", meta.app))?;
        for root in &meta.named_roots {
            self.host
                .root_resource(&meta.app, &root.ty)
                .map_err(|error| format!("{}'s root {}: {error}", meta.app, root.name))?;
        }
        self.shared.insert(meta.app, Arc::from(share.wasm));
        self.publications.update(&self.host, &self.planner);
        let _ = self.watch.take();
        Ok(())
    }

    /// The runtime the resources are read through.
    #[must_use]
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// Reach the connector of `origin` at the far end of `connection`: the origin that keeps
    /// the packages' types of its kinds in step with the service, native code this service runs
    /// beside the resources, asks the connector over the socket.
    ///
    /// The connector is the process the session started for the app in the sandbox its
    /// manifest declares for the origin: this service asks through it, never holding the
    /// network or the credentials itself.
    #[cfg(unix)]
    pub fn connect_origin(
        &mut self,
        origin: &str,
        connection: std::os::fd::OwnedFd,
    ) -> Result<(), String> {
        let wake = self.origin_waker.clone().unwrap_or_else(|| Arc::new(|| {}));
        let stream = tilo_socket::Stream::from(connection);
        let shared = tilolang_tilo::origin::remote(origin, stream, wake)?;
        self.origins.borrow_mut().push(shared);
        self.route_effects();
        Ok(())
    }

    /// Have `wake` called when an origin has something for the next [`Service::poll`]: an
    /// answer from the service it asked.
    pub fn set_origin_waker(&mut self, wake: tilolang_tilo::background::Waker) {
        self.origin_waker = Some(wake);
    }

    /// Poll each origin, and carry out the outside effects the packages queued that wait for
    /// it: what it wrote goes to the store as the origin's change and is published. Whether
    /// anything was written.
    fn poll_origins(&mut self) -> bool {
        if self.origins.borrow().is_empty() {
            return false;
        }
        let now = tilolang_tilo::clock::system_time();
        let waker = self.origin_waker.clone().unwrap_or_else(|| Arc::new(|| {}));
        let origins: Vec<tilolang_tilo::origin::SharedOrigin> = self.origins.borrow().clone();
        let mut wrote = false;
        // The outside effects a package's action queued, handed to the origin that carries
        // them out: an effect queued since the last pass goes now, whether or not any origin is
        // already due (an origin is due once something is handed to it).
        match self.host.settle_effects() {
            Ok(settled) if settled.written > 0 => wrote = true,
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "outside effects could not be settled"),
        }
        for origin in &origins {
            if !origin.borrow().due() {
                continue;
            }
            // The app whose types hold this origin's kinds: the package that declares them, so
            // an origin writes the resources of the app that holds them.
            let name = origin.borrow().name().to_owned();
            let prefix = format!("{name}.");
            let app = self
                .host
                .packages()
                .iter()
                .rev()
                .find(|package| {
                    package.meta.types.iter().any(|ty| {
                        ty.origin
                            .as_deref()
                            .is_some_and(|kind| kind.starts_with(&prefix))
                    })
                })
                .map(|package| package.meta.app.clone())
                .unwrap_or_default();
            let cx = tilolang_tilo::origin::OriginCx {
                host: &self.host,
                app: &app,
                waker: &waker,
                now: now.clone(),
            };
            if origin.borrow_mut().poll(&cx).wrote {
                wrote = true;
            }
        }
        if wrote {
            self.publications.update(&self.host, &self.planner);
        }
        wrote
    }

    /// Whether anything moved in the store since the last call. What moved is kept for
    /// [`Service::moved`]: every published resource of a document written in, by its published
    /// id, or that everything did when the workspace moved on elsewhere.
    fn watched(&mut self) -> bool {
        let moved = self.watch.take();
        if moved.is_empty() {
            return false;
        }
        if moved.everything {
            self.moved_unsaid = true;
            return true;
        }
        let mut named = BTreeSet::new();
        for tree in self.publications.trees().values() {
            each_published(tree, &mut |spec| {
                let Some((_, path)) = split_published(spec.id.as_str()) else {
                    return;
                };
                let doc = path.split_once('/').map_or(path, |(doc, _)| doc);
                if moved.docs.contains(doc) {
                    named.insert(spec.id.as_str().to_owned());
                }
            });
        }
        // A resource no published tree shows yet (one just made) names nothing to say: what
        // lists it moved, and is said as everything.
        if named.is_empty() {
            self.moved_unsaid = true;
        }
        self.moved.extend(named);
        true
    }

    /// The direct edit (a bound control's) of the field `arguments` name in the resource
    /// `resource`, as `by`'s change: what a view composed over its reading elsewhere sends when
    /// the person types into it. `None` for a resource that is not one of these packages'.
    /// A flag (`flag`) may come as its text, as an API that knows no parameter type for it
    /// hands it on.
    fn direct_edit(
        &self,
        resource: &str,
        flag: bool,
        arguments: &Map<String, Json>,
        by: &tilolang_tilo::runtime::Actor,
    ) -> Option<Result<(), String>> {
        let (app, path) = split_published(resource)?;
        let package = self.host.package(app)?;
        let at = resource_at(&self.host, app, path)?;
        let declared = package.meta.types.iter().find(|ty| ty.id == at.ty)?;
        let field = arguments
            .get("field")
            .and_then(Json::as_str)
            .unwrap_or_default();
        let mut value = arguments.get("value").cloned().unwrap_or(Json::Null);
        if flag && let Some(said) = value.as_str() {
            match said.parse::<bool>() {
                Ok(set) => value = Json::Bool(set),
                Err(_) => return Some(Err(format!("`{said}` is not a flag"))),
            }
        }
        Some(self.edit_field(&package.meta, declared, &at, field, &value, by))
    }

    /// The action that settles the field the edit `action` of `resource` names, with the
    /// arguments it takes the edit's value as: `None` where no action settles that field.
    fn settled_edit(
        &self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Json>,
    ) -> Option<(String, Map<String, Json>)> {
        let (app, path) = split_published(resource)?;
        let package = self.host.package(app)?;
        let at = resource_at(&self.host, app, path)?;
        let declared = package.meta.types.iter().find(|ty| ty.id == at.ty)?;
        tilolang_tilo::publish::settled_edit(&package.meta, declared, action, arguments)
    }

    /// Set the field `field` (by its name, the spelling the edit verbs offer, or by its id) of
    /// `at`, a resource of the type `declared` of `meta`, to `value`, as `by`'s change.
    fn edit_field(
        &self,
        meta: &tilolang_tilo::runtime::Meta,
        declared: &tilolang::meta::TypeMeta,
        at: &ResourceRef,
        field: &str,
        value: &Json,
        by: &tilolang_tilo::runtime::Actor,
    ) -> Result<(), String> {
        use tilolang::types::MergeKind;
        let declared_field = declared
            .fields
            .iter()
            .find(|known| known.name == field)
            .or_else(|| declared.fields.iter().find(|known| known.id == field))
            .ok_or_else(|| {
                let names: Vec<&str> = declared
                    .fields
                    .iter()
                    .map(|known| known.name.as_str())
                    .collect();
                format!(
                    "the type `{}` has no field `{field}`; its fields are: {}",
                    declared.name,
                    names.join(", ")
                )
            })?;
        let id = declared_field.id.clone();
        let rich = matches!(declared_field.ty.trim(), "RichText" | "std.RichText");
        let mutation = match (declared_field.merge, value) {
            // A rich text comes as its words, a paragraph a line, or as the runtime's encoding
            // of it where it carries more than words.
            (MergeKind::Text, value) if rich => {
                let value = match value {
                    Json::String(text) => tilolang_runtime::rich::RichValue::from_text(text),
                    encoded => match tilolang_runtime::value::from_json(encoded)
                        .map_err(|why| format!("the field `{field}` takes a rich text: {why}"))?
                    {
                        Value::Rich(rich) => rich,
                        _ => return Err(format!("the field `{field}` takes a rich text")),
                    },
                };
                Mutation::SetRich { field: id, value }
            }
            (MergeKind::Text, Json::String(text)) => Mutation::SetText {
                field: id,
                text: text.clone(),
            },
            (MergeKind::Register, value) => Mutation::SetRegister {
                field: id,
                value: scalar_of(&self.host.argument(meta, value, &declared_field.ty)?)?,
            },
            _ => return Err(format!("the field `{field}` cannot be set to that value")),
        };
        let verb = if value.is_boolean() {
            EDIT_FLAG_ACTION
        } else {
            EDIT_TEXT_ACTION
        };
        let mut store = self.host.store().clone();
        let txn = store.begin().map_err(|error| error.to_string())?;
        if let Err(error) = store.apply(txn, at, &mutation) {
            store.rollback(txn);
            return Err(error.to_string());
        }
        store
            .commit(
                txn,
                &ChangeNote {
                    action: verb.to_owned(),
                    args: serde_json::json!([declared_field.id, value]),
                    invoker: Some(by.clone()),
                    touched: vec![at.id_string()],
                    ..ChangeNote::default()
                },
            )
            .map_err(|error| error.to_string())
    }

    /// The link into an app that opens links, asked at `address`: this service runs the app's own
    /// `open_link` with it, as the host of an app's window does, and what it names is opened where
    /// the window shows it, `beside` the place the asking turn is in.
    fn open_link_asked(
        &mut self,
        payload: &[u8],
        address: &ActionAddress,
        invoker: &tilo_actions::ActionInvoker,
        beside: String,
    ) -> Result<Started, ApiError> {
        let collab_types::app_actions::AppLink::OpenLink { link: asked } =
            collab_types::app_actions::AppLink::from_payload(payload)
                .map_err(|error| ApiError::InvalidArguments(error.to_string()))?;
        let link = asked;
        let app = tilolang_tilo::publish::app_of(&address.resource)
            .ok_or_else(|| ApiError::Unknown(address.clone()))?
            .to_owned();
        let made = self
            .run_open_link(&app, &link, &invoker.acting.by)
            .map_err(ApiError::Failed)?;
        if let Some(published) = &made {
            let open = tilo_service::Open {
                resource: published.clone(),
                view: String::new(),
                beside,
            };
            self.opens.push((invoker.clone(), open));
        }
        Ok(Started::Done(ActionOutput {
            value: None,
            resources: made.into_iter().collect(),
        }))
    }

    /// Run the published `action` of `resource` with `arguments` as `invoker`'s step: the one
    /// path [`Service::invoke`] and [`Service::invoke_for`] share.
    ///
    /// A resource's `open` is not a change of the resource: it is published so a caller — an
    /// agent reading the catalogue, a view offering it — finds it at the resource, and the
    /// session carries it out as its own arranging step, placing the resource with its view
    /// beside the place the asking turn is in. What was asked waits in [`Self::opens`] for the
    /// session's next pass, which places it with the same `open` the layout's own action runs.
    fn run(
        &mut self,
        action: &str,
        resource: &str,
        arguments: &Map<String, Json>,
        invoker: &tilo_actions::ActionInvoker,
    ) -> Result<Started, ApiError> {
        match self.run_now(action, resource, arguments, invoker) {
            // The run read what the store has not answered yet, and was rolled back: the
            // invocation waits for the answer, and runs again once it comes.
            Err(error) if waits_on_the_store(&error) => {
                let (answer, later) = tilo_actions::remote::pending();
                self.unanswered.push(Unanswered {
                    action: action.to_owned(),
                    resource: resource.to_owned(),
                    arguments: arguments.clone(),
                    invoker: invoker.clone(),
                    admitted: tilolang_tilo::page::Admitted::now(),
                    held_since: self.now(),
                    answer,
                });
                Ok(Started::Later(later))
            }
            ran => ran,
        }
    }

    /// Run again each invocation that waited on the store's answer ([`Self::run`]): one the
    /// store still has not answered waits on. Whether any was answered.
    fn run_unanswered(&mut self) -> bool {
        let mut answered = false;
        for waiting in std::mem::take(&mut self.unanswered) {
            if waiting.answer.is_abandoned() {
                continue;
            }
            // The run again is made as it was admitted: the poll it runs on is nobody's press,
            // and made outside any scope it would count as one the dispatch already answered. A
            // press or approve covers the run for [`PRESS_RUN_LIMIT_NS`]; past it the person's yes
            // no longer covers the run, and running it as the app's own code would drop the
            // confirm their press owes: they are told to press it again.
            if waiting.admitted.is_a_yes() && !waiting.within_press_run(self.now()) {
                answered = true;
                waiting.answer.complete(Err(ApiError::Refused {
                    code: "press-lapsed".to_owned(),
                    reason: "This took too long to run after you pressed it. Press it again."
                        .to_owned(),
                }));
                continue;
            }
            let ran = waiting.admitted.again(|| {
                self.run_now(
                    &waiting.action,
                    &waiting.resource,
                    &waiting.arguments,
                    &waiting.invoker,
                )
            });
            match ran {
                Err(error) if waits_on_the_store(&error) => self.unanswered.push(waiting),
                Err(error) => {
                    answered = true;
                    waiting.answer.complete(Err(error));
                }
                Ok(Started::Done(output)) => {
                    answered = true;
                    waiting.answer.complete(Ok(output));
                }
                // Taken to run on the device: what it makes lands in what this service reads.
                Ok(Started::Accepted) => {
                    answered = true;
                    waiting.answer.complete(Ok(ActionOutput::default()));
                }
                Ok(Started::Later(later)) => {
                    answered = true;
                    let answer = waiting.answer;
                    later.then(move |ended| {
                        answer.complete(ended.unwrap_or_else(|| {
                            Err(ApiError::Failed(
                                "the action's run ended before it answered".to_owned(),
                            ))
                        }));
                    });
                }
            }
        }
        answered
    }

    /// [`Self::run`], once: what it answers now.
    fn run_now(
        &mut self,
        action: &str,
        resource: &str,
        arguments: &Map<String, Json>,
        invoker: &tilo_actions::ActionInvoker,
    ) -> Result<Started, ApiError> {
        if self.seeded.is_some() {
            return Err(ApiError::Unavailable {
                code: tilo_actions::api::NOT_READY.to_owned(),
                reason: tilo_actions::api::NOT_READY_REASON.to_owned(),
            });
        }
        let address = ActionAddress::new(resource, action);
        if tilolang_tilo::publish::app_of(resource).is_some_and(|app| self.each_members_own(app)) {
            return Err(ApiError::Unknown(address));
        }
        // An edit of a field an action settles (`settles: t.status`) is that action, given the
        // value: a view composed elsewhere, another app's program and an agent set a task's
        // status as its own page does, and what the action keeps in step follows.
        if let Some((settler, arguments)) = self.settled_edit(resource, action, arguments) {
            return self.run_now(&settler, resource, &arguments, invoker);
        }
        // The place this invocation is asked in, taken as this one's: a note from the step that
        // brought it stands for it alone, never for the next invocation the service answers.
        let beside = std::mem::take(&mut self.beside);
        let by = &invoker.acting.by;
        let mut returned: Option<tilo_actions::ActionOutput> = None;
        let mut later = None;
        // What the action writes is told apart from what was written before it.
        let _ = self.host.store().take_wrote("");
        if action == EDIT_TEXT_ACTION || action == EDIT_FLAG_ACTION {
            self.direct_edit(resource, action == EDIT_FLAG_ACTION, arguments, by)
                .ok_or_else(|| ApiError::Unknown(address.clone()))?
                .map_err(ApiError::InvalidArguments)?;
        } else {
            // The action is planned to be carried out at once: it runs once, as the invoker's
            // step, and what it wrote goes to the store when its run ends.
            let resources = self.resources();
            let encoded = self.host.carrying_out(by, || {
                tilo_actions::api::encode_json(&resources, &address, arguments)
            })?;
            if encoded.type_id == tilolang_tilo::effects::OPEN_OPERATION {
                let mut open =
                    open_asked(&encoded.payload, resource).map_err(ApiError::InvalidArguments)?;
                open.beside = beside;
                self.opens.push((invoker.clone(), open));
                return Ok(Started::Done(ActionOutput::default()));
            }
            if tilo_resource::share::handles(&encoded.type_id) {
                // A link is the workspace's to mint, under the page its host announces: this
                // service answers for the resources it publishes, as an app's root does for its
                // own.
                let app = tilolang_tilo::publish::app_of(resource)
                    .ok_or_else(|| ApiError::Unknown(address.clone()))?;
                let output =
                    tilolang_tilo::share::answer(&encoded.payload, app, self.link_home.as_ref())
                        .map_err(ApiError::Failed)?;
                return Ok(Started::Done(output));
            }
            if encoded.type_id == collab_types::app_actions::OPEN_LINK_OPERATION {
                return self.open_link_asked(&encoded.payload, &address, invoker, beside);
            }
            if let Some(answer) =
                self.history_asked(&encoded.type_id, &encoded.payload, resource, by)
            {
                return answer;
            }
            if encoded.type_id != ACTION_TYPE {
                return Err(ApiError::Unknown(address));
            }
            let planned: DynAction = serde_json::from_slice(&encoded.payload)
                .map_err(|error| ApiError::InvalidArguments(error.to_string()))?;
            let returned_value = self.host.take_returned(&planned.action_id);
            returned = Some(
                self.host
                    .action_output(&planned.app, &planned.action_id, returned_value.as_ref())
                    .map_err(ApiError::Failed)?,
            );
            // A call the run made through the dispatch: the run goes on with its answer, and the
            // invocation is answered when the run ends.
            later = self.out.as_mut().and_then(|out| out.wait_on(&self.host));
        }
        if let Some(refused) = self.host.store().take_refusal() {
            return Err(ApiError::Failed(refused));
        }
        // What it made is published before it is answered, so the caller's next invocation
        // reaches it.
        // The answer names the characters it wrote: the window draws them in the writer's
        // colour, ending at the writer's caret.
        let wrote = tilolang_tilo::publish::app_of(resource)
            .and_then(|app| self.host.store().take_wrote(app));
        self.publications.update(&self.host, &self.planner);
        self.told();
        if let Some(later) = later {
            return Ok(Started::Later(later));
        }
        let mut output = returned.unwrap_or_default();
        // What the action wrote is named beside what it answered. An action that wrote nothing
        // (a read) still answers with what it returned.
        if let Some(wrote) = wrote {
            output.value = ActionOutput::noting_wrote(output.value, &wrote);
        }
        Ok(Started::Done(output))
    }

    /// A change to, or a view of, `resource`'s history, when that is what was asked (`type_id`
    /// is the history's edit or view): its answer. `None` for any other action.
    fn history_asked(
        &mut self,
        type_id: &str,
        payload: &[u8],
        resource: &str,
        by: &tilolang_tilo::runtime::Actor,
    ) -> Option<Result<Started, ApiError>> {
        let value = if type_id == EDIT_TYPE {
            verbs::edit_from_payload(payload)
                .map_err(ApiError::InvalidArguments)
                .and_then(|edit| {
                    let value = self
                        .history_edit(&edit, resource, by)
                        .map_err(ApiError::Failed)?;
                    self.publications.update(&self.host, &self.planner);
                    self.told();
                    Ok(value)
                })
        } else if type_id == VIEW_TYPE {
            verbs::view_from_payload(payload)
                .map_err(ApiError::InvalidArguments)
                .and_then(|view| {
                    self.history_view(&view, resource, by)
                        .map_err(ApiError::Failed)
                })
        } else {
            return None;
        };
        Some(value.map(|value| {
            Started::Done(ActionOutput {
                value: Some(value),
                resources: Vec::new(),
            })
        }))
    }

    /// Run the app's own `open_link` with `link`, on the root it acts on: what an opened link,
    /// a shell's delivery and an agent all make it do. What it made, by its published id.
    fn run_open_link(
        &self,
        app: &str,
        link: &str,
        by: &tilolang_runtime::ids::Actor,
    ) -> Result<Option<String>, String> {
        let package = self
            .host
            .package(app)
            .ok_or_else(|| format!("`{app}` is not loaded here"))?;
        let target = tilolang_tilo::meta::open_link_root(&package.meta)
            .ok_or_else(|| format!("`{app}` does not open links"))?;
        let action = package
            .meta
            .actions
            .iter()
            .find(|action| !action.scenario && action.name == tilolang_tilo::meta::OPEN_LINK_ACTION)
            .ok_or_else(|| format!("`{app}` does not open links"))?
            .clone();
        let root = self
            .host
            .root_resource(app, &target.id)
            .map_err(|error| error.to_string())?;
        match self.host.runtime().invoke_action(
            by,
            (
                action.id.as_str(),
                vec![Value::resource(&root), Value::text(link)],
            ),
        ) {
            Ok(InvokeOutcome::Done(Value::Ref(made))) => {
                let made = std::rc::Rc::unwrap_or_clone(made.target);
                Ok(Some(resource_id(app, &made.id_string())))
            }
            Ok(InvokeOutcome::Done(_)) => Ok(None),
            Ok(other) => Err(format!("`{link}` was not opened: {other:?}")),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Apply the history verb `edit`, invoked on the published root `resource` by `by`: an
    /// invocation taken back by the store's undo, or the last steps written here taken back or
    /// brought back. What the verb did, as its caller is answered.
    fn history_edit(
        &self,
        edit: &HistoryEdit,
        resource: &str,
        by: &tilolang_tilo::runtime::Actor,
    ) -> Result<Json, String> {
        crate::edit(&self.host, &[self.tree(resource)?], edit, by)
    }

    /// Answer the history view `view` of the published root `resource`: its versions and those
    /// of every resource published in it, oldest first, the last ones it asks for, each as
    /// `reader`, who asked, reads it: an agent acting for this service's person reads no more
    /// than it is granted.
    fn history_view(
        &self,
        view: &HistoryView,
        resource: &str,
        reader: &tilolang_tilo::runtime::Actor,
    ) -> Result<Json, String> {
        history(&self.host, &[self.tree(resource)?], view, reader)
    }

    /// The published root `resource`.
    fn tree(&self, resource: &str) -> Result<&ResourceSpec, String> {
        self.publications
            .trees()
            .values()
            .find(|tree| tree.id.as_str() == resource)
            .map(|tree| &**tree)
            .ok_or_else(|| format!("{resource} keeps no history here"))
    }
}

/// Carry out the history verb `edit` on the published resources `trees`, which `host` reads, as
/// `by`'s: an invocation taken back by the store's undo, the last steps written there taken back
/// or brought back, or a restore or checkpoint of them. What the verb did, as its caller is
/// answered. What an app's window and the session's service both answer the edit verb with.
///
/// # Errors
/// The verb is not one it offers, the store refused it, or a step names nothing in `trees`.
pub fn edit(
    host: &Host,
    trees: &[&ResourceSpec],
    edit: &HistoryEdit,
    by: &tilolang_tilo::runtime::Actor,
) -> Result<Json, String> {
    let store = host.store();
    let failed = |error: tilolang_runtime::store::StoreError| error.to_string();
    match edit {
        HistoryEdit::Undo {
            invocation: Some(invocation),
            by: None,
            to: None,
            step: None,
            ..
        } => {
            // A step through history takes back only what its actor may read: an invocation
            // whose changes write a record kept from them answers as one this history does not
            // hold, and nothing of it is taken back.
            takes_back(host, trees, invocation, by)?;
            store.undo(invocation, Some(by)).map_err(failed)?;
            Ok(serde_json::json!({ "undone": [invocation] }))
        }
        HistoryEdit::Undo {
            step: Some(step),
            invocation: None,
            by: None,
            to: None,
            ..
        } => {
            // A change the window names is the step of its version, which is the invocation
            // that wrote it; a run group is the invocation itself, which the store takes back.
            // A version of a record its actor does not read is no step of theirs to resolve.
            let resolved = trees
                .iter()
                .map(|tree| versions(host, tree))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .filter(|version| reads_id(host, by, &version.resource))
                .find(|version| !step.is_empty() && version.change.starts_with(step.as_str()))
                .and_then(|version| version.gesture);
            let invocation = resolved.unwrap_or_else(|| step.clone());
            takes_back(host, trees, &invocation, by)?;
            store.undo(&invocation, Some(by)).map_err(failed)?;
            Ok(serde_json::json!({ "undone": [invocation] }))
        }
        HistoryEdit::Undo {
            steps,
            invocation: None,
            by: None,
            to: None,
            step: None,
            chosen: None,
        } => {
            // The last steps read from the record's log, not from a list this instance kept:
            // the store may have been opened for the call that asked.
            let undone = store
                .undo_steps(steps.unwrap_or(1), Some(by))
                .map_err(failed)?;
            // A caller with no step of their own to take back is refused, in the words both
            // the window's Edit resource and an app's published history verb answer with: a
            // success of nothing tells a person or an agent nothing.
            if undone == 0 {
                return Err("nothing to undo".to_owned());
            }
            Ok(serde_json::json!({ "undone": undone }))
        }
        HistoryEdit::Redo { steps, undos: None } => {
            let redone = store
                .redo_steps(steps.unwrap_or(1), Some(by))
                .map_err(failed)?;
            if redone == 0 {
                return Err("nothing to redo".to_owned());
            }
            Ok(serde_json::json!({ "redone": redone }))
        }
        HistoryEdit::Redo { undos: Some(_), .. } => {
            Err("this app brings back whole invocations".to_owned())
        }
        HistoryEdit::Undo { .. } => Err(
            "undo takes an invocation or a step from history, or how many of your last steps"
                .to_owned(),
        ),
        HistoryEdit::Restore { .. }
        | HistoryEdit::RestoreReviewed { .. }
        | HistoryEdit::Checkpoint { .. }
        | HistoryEdit::Name { .. } => version_edit(host, trees, edit, by),
    }
}

/// Answer the history view `view` of the published resources `trees`, which `host` reads, to
/// `reader`: their versions and those of every resource published in them, oldest first, the
/// last ones it asks for. What an app's window and the session's service both answer the
/// `history` verb with. A change of a resource only some members read (`type Direct (readers:
/// people)`) is listed to them alone, those `reader` may not read left out.
///
/// # Errors
/// The view is not a resource's history, or the store did not read a resource's versions.
pub fn history(
    host: &Host,
    trees: &[&ResourceSpec],
    view: &HistoryView,
    reader: &tilolang_tilo::runtime::Actor,
) -> Result<Json, String> {
    let last = match view {
        HistoryView::History { last } => *last,
        HistoryView::ReviewRestore { version, paths } => {
            return review_restore(host, trees, version, paths, reader);
        }
        HistoryView::Diff { from, to } => {
            return diff(host, trees, from, to.as_deref(), reader);
        }
    };
    let versions = readable_versions(host, trees, reader)?;
    let total = versions.len();
    let last = last.map_or(HISTORY_LAST, |last| usize::try_from(last).unwrap_or(1));
    let listed: Vec<Json> = versions
        .into_iter()
        .skip(total.saturating_sub(last))
        .map(|(app, version)| version_entry(host, &app, &version, Some(reader)))
        .collect();
    Ok(serde_json::json!({ "versions": listed, "total": total }))
}

/// The versions of the published resources `trees` and of every resource published in them that
/// `reader` may read, each with the app that publishes it, oldest first: a version of a resource
/// the reader may not read is no part of their history, and a version names what it placed,
/// removed or was made from only where they read it.
fn readable_versions(
    host: &Host,
    trees: &[&ResourceSpec],
    reader: &Actor,
) -> Result<Vec<(String, tilolang_runtime::store::Version)>, String> {
    let reads = host.reads_for(reader);
    let mut versions = Vec::new();
    for tree in trees {
        let app = tilolang_tilo::publish::app_of(tree.id.as_str()).unwrap_or_default();
        versions.extend(
            self::versions(host, tree)?
                .into_iter()
                .filter(|version| {
                    host.store()
                        .type_of_id(&version.resource)
                        .and_then(|ty| ResourceRef::parse_id(&version.resource, ty))
                        .is_none_or(|at| reads(&at))
                })
                .map(|mut version| {
                    version.placed.retain(|id| reads_id(host, reader, id));
                    version.left = version.left.filter(|at| reads_id(host, reader, &at.holder));
                    version.from = version.from.filter(|from| reads(from));
                    (app.to_owned(), version)
                }),
        );
    }
    versions.sort_by(|(_, a), (_, b)| a.order().cmp(&b.order()));
    Ok(versions)
}

/// Carry out on the published resources `trees`, which `host` reads, the history verb `edit` that
/// goes back to a version or names one, as `by`'s step: a restore of them (or of the ones it
/// names) to a version, one a review saw, or a checkpoint of each. What the verb did, as its
/// caller is answered. What an app's window and the session's service both answer these verbs
/// with.
///
/// # Errors
/// The verb is an undo or a redo, or the store refused it: the version is none of theirs,
/// they moved since the review, or they stand as they did then.
pub fn version_edit(
    host: &Host,
    trees: &[&ResourceSpec],
    edit: &HistoryEdit,
    by: &tilolang_tilo::runtime::Actor,
) -> Result<Json, String> {
    let store = host.store();
    let refs: Vec<ResourceRef> = trees
        .iter()
        .flat_map(|tree| published_refs(host, tree))
        .collect();
    let failed = |error: tilolang_runtime::store::StoreError| error.to_string();
    match edit {
        HistoryEdit::Restore { version, ids, .. } => {
            let only = ids.as_ref().map(|ids| {
                ids.iter()
                    .map(|id| {
                        split_published(id)
                            .map_or(id.as_str(), |(_, path)| path)
                            .to_owned()
                    })
                    .collect::<Vec<String>>()
            });
            // A restore writes what the store's review of the version says differs, and only
            // what its actor may read: one naming a record kept from them is refused as a
            // version they do not hold, so nothing they cannot see moves and the refusal tells
            // them nothing of what is kept.
            let (version, differing, live) =
                readable_restore(host, (trees, &refs), version, only.as_deref(), by)?
                    .ok_or_else(|| missing_version(host))?;
            let restored = store
                .restore_version(&refs, &version, Some(differing), Some(live), Some(by))
                .map_err(failed)?;
            Ok(serde_json::json!({ "restored": restored }))
        }
        HistoryEdit::RestoreReviewed { review } => {
            let version = review
                .target_heads()
                .first()
                .ok_or("the review names no version")?;
            // The review was read over the resources it names: the restore is checked, and
            // carried out, over those alone, so the documents it pins are the ones the review
            // read and no other record of the tree moves its live heads. A review is kept from
            // a reader as the records it names are: the ones they do not read are not theirs to
            // restore, and one naming none of theirs is refused as a version they do not hold.
            let (version, differing, _) =
                readable_restore(host, (trees, &refs), version, Some(review.paths()), by)?
                    .ok_or_else(|| missing_version(host))?;
            let reviewed: Vec<ResourceRef> = refs
                .iter()
                .filter(|at| differing.iter().any(|id| id == &at.id_string()))
                .cloned()
                .collect();
            let scope = if reviewed.is_empty() {
                &refs
            } else {
                &reviewed
            };
            let restored = store
                .restore_version(
                    scope,
                    &version,
                    Some(differing),
                    Some(review.live_heads().to_vec()),
                    Some(by),
                )
                .map_err(failed)?;
            Ok(serde_json::json!({ "restored": restored }))
        }
        HistoryEdit::Checkpoint { name } => {
            // Each of them the store keeps; what the app publishes beside them (its host's
            // own resource) keeps no history.
            let roots: Vec<ResourceRef> = trees
                .iter()
                .filter_map(|tree| store_ref(host, tree))
                .collect();
            if roots.is_empty() {
                return Err("nothing here keeps a history to name a version of".to_owned());
            }
            for root in &roots {
                store.name_version(root, name, Some(by)).map_err(failed)?;
            }
            Ok(serde_json::json!({ "checkpoint": name }))
        }
        // The store keeps a tilolang app's history by invocation; it names no run of changes.
        HistoryEdit::Undo { .. } | HistoryEdit::Redo { .. } | HistoryEdit::Name { .. } => {
            Err(format!("{} takes no version", edit.verb()))
        }
    }
}

/// What a restore writes that its actor may read: the version it goes back to, by its change, the
/// records that differ, by id, and the heads the review read, which the restore takes as its
/// precondition.
type RestoreWrites = (String, Vec<String>, Vec<String>);

/// Whether `id` names a resource its reader may read: one kept from them, and one this store
/// holds none of, answer alike.
fn reads_id(host: &Host, by: &Actor, id: &str) -> bool {
    let ty = host.store().type_of_id(id);
    ty.and_then(|ty| ResourceRef::parse_id(id, ty))
        .is_some_and(|at| host.reads_for(by)(&at))
}

/// What a restore of the published `trees` (whose resources are `refs`) to `version` writes that
/// `by` may read: the ids of the differing records they read, of those `only` names, and the
/// heads of the documents of the records they read, which the restore takes as its precondition
/// so nothing moves between this reading and the write. `None` when the version is not in their history or they name
/// nothing of theirs: a record or a version kept from them, one that is not there and a version
/// that is not there answer alike. What a diff and a review of a restore show them too.
fn readable_restore(
    host: &Host,
    (trees, refs): (&[&ResourceSpec], &[ResourceRef]),
    version: &str,
    only: Option<&[String]>,
    by: &Actor,
) -> Result<Option<RestoreWrites>, String> {
    // A checkpoint's name names the newest checkpoint of that name they read.
    let Some((_, theirs)) = readable_versions(host, trees, by)?
        .into_iter()
        .rev()
        .find(|(_, held)| held.change == version || held.named.as_deref() == Some(version))
    else {
        return Ok(None);
    };
    let version = theirs.change;
    let mut review = match host.store().review_restore(refs, &version) {
        Ok(review) => review,
        Err(tilolang_runtime::store::StoreError::Backend(_)) => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if only.is_some_and(|only| !only.iter().any(|id| reads_id(host, by, id))) {
        return Ok(None);
    }
    review
        .differing
        .retain(|id| reads_id(host, by, id) && only.is_none_or(|only| only.contains(id)));
    // A head is theirs to see as the records of its document are: the store read it as this
    // device's person, whom the actor need not be.
    let live = review
        .live
        .into_iter()
        .filter(|(_, ids)| ids.iter().any(|id| reads_id(host, by, id)))
        .map(|(head, _)| head)
        .collect();
    Ok(Some((version, review.differing, live)))
}

/// Whether `by` may take back `invocation` over the published `trees`: every version it wrote is
/// one they read, and it wrote one there at all. A step that wrote what they may not read is no
/// step they can take back, refused as an invocation this history does not hold, and one this
/// history does not hold answers alike.
fn takes_back(host: &Host, trees: &[&ResourceSpec], call: &str, by: &Actor) -> Result<(), String> {
    let mut wrote = false;
    for tree in trees {
        for version in versions(host, tree)? {
            if version.invocation.as_deref() == Some(call) {
                wrote = true;
                if !reads_id(host, by, &version.resource) {
                    return Err("nothing to undo".to_owned());
                }
            }
        }
    }
    if wrote {
        Ok(())
    } else {
        Err("nothing to undo".to_owned())
    }
}

/// The words a history edit is refused with when it would write a resource its actor may not
/// read: a version that is not in their history, which is what a record kept from them answers
/// with, so the refusal tells them nothing of what is kept.
fn missing_version(host: &Host) -> String {
    host.runtime().words().word(
        "tilolang-history-missing",
        &[],
        "it is not in this record's history",
    )
}

/// What restoring the published resources `trees` to `version` would change, of the ones
/// `paths` names (every one that differs when it names none): the review `restore-reviewed`
/// takes, and the items it restores by their published ids.
fn review_restore(
    host: &Host,
    trees: &[&ResourceSpec],
    version: &str,
    paths: &[String],
    reader: &Actor,
) -> Result<Json, String> {
    let refs: Vec<ResourceRef> = trees
        .iter()
        .flat_map(|tree| published_refs(host, tree))
        .collect();
    let asked: Vec<String> = paths
        .iter()
        .map(|path| {
            split_published(path)
                .map_or(path.as_str(), |(_, id)| id)
                .to_owned()
        })
        .collect();
    let only = (!asked.is_empty()).then_some(asked.as_slice());
    let (version, selected, live) = readable_restore(host, (trees, &refs), version, only, reader)?
        .ok_or_else(|| missing_version(host))?;
    if selected.is_empty() {
        return Err("nothing of what you asked for differs from that version".to_owned());
    }
    let items = published_items(host, trees, &selected);
    let review = verbs::review::RestoreReview::new(vec![version], live, selected);
    Ok(serde_json::json!({ "review": review, "items": items }))
}

/// What differs between the version `from` (a change, a checkpoint, or a checkpoint's name) of
/// the published resources `trees` and how they stand now: each resource, by the id it is
/// published under. The store compares a version with now alone, so a later version `to` is
/// refused in words that say so.
fn diff(
    host: &Host,
    trees: &[&ResourceSpec],
    from: &str,
    to: Option<&str>,
    reader: &Actor,
) -> Result<Json, String> {
    if to.is_some_and(|to| !to.trim().is_empty()) {
        return Err(
            "a diff here compares a version with how things stand now: leave out `to`".to_owned(),
        );
    }
    let refs: Vec<ResourceRef> = trees
        .iter()
        .flat_map(|tree| published_refs(host, tree))
        .collect();
    let (_, differing, _) = readable_restore(host, (trees, &refs), from, None, reader)?
        .ok_or_else(|| missing_version(host))?;
    let items = published_items(host, trees, &differing);
    Ok(serde_json::json!({ "from": from, "to": "now", "items": items }))
}

/// Each of the store's `ids` by the id it is published under in `trees`; one made after a
/// version, or removed since, by the app's that publishes them.
fn published_items(host: &Host, trees: &[&ResourceSpec], ids: &[String]) -> Vec<Json> {
    let mut published = BTreeMap::new();
    let mut app = None;
    for tree in trees {
        each_published(tree, &mut |spec| {
            if let (Some((owner, path)), Some(_)) =
                (split_published(spec.id.as_str()), store_ref(host, spec))
            {
                app.get_or_insert_with(|| owner.to_owned());
                published.insert(path.to_owned(), spec.id.as_str().to_owned());
            }
        });
    }
    let app = app.unwrap_or_default();
    ids.iter()
        .map(|id| {
            let item = published
                .get(id)
                .cloned()
                .unwrap_or_else(|| resource_id(&app, id));
            serde_json::json!({ "item": item })
        })
        .collect()
}

/// The scalar a register holds for `value`.
fn scalar_of(value: &Value) -> Result<Scalar, String> {
    Ok(match value {
        Value::Bool(flag) => Scalar::Bool(*flag),
        Value::Int(number) => Scalar::Int(*number),
        Value::Float(number) => Scalar::Float(*number),
        Value::Text(text) => Scalar::Text(text.clone()),
        other => Scalar::Json(tilolang_runtime::value::to_json(other)?),
    })
}

/// The place the `open` effect `payload` names: the resource the invocation addresses — the
/// published id of the root or item whose `open` ran — and the view it shows, empty for the
/// type's primary one.
fn open_asked(payload: &[u8], resource: &str) -> Result<tilo_service::Open, String> {
    use tilo_resource::Effect as _;
    let open = tilolang_tilo::effects::OpenEffect::from_payload(payload)
        .map_err(|error| error.to_string())?;
    // What the effect names is what opens: an item of the document, by its published id (what a
    // search hit on the item invokes its document's `open` with), is the place to stand. An effect
    // that names only its own resource's store id opens the resource the invocation addressed, as
    // it did. A place in a text opens the resource that holds it.
    let (anchor, _) = tilolang_tilo::search::split_anchor(open.anchor());
    let resource = if tilolang_tilo::publish::split_published(anchor).is_some() {
        anchor.to_owned()
    } else {
        resource.to_owned()
    };
    Ok(tilo_service::Open {
        resource,
        view: open.view().unwrap_or_default().to_owned(),
        beside: String::new(),
    })
}

/// How long each step of a poll took, said when the whole poll held the session's turn long
/// enough to be felt: the session names the service that was slow, and this names its step.
struct Steps {
    began: std::time::Instant,
    last: std::time::Instant,
    took: Vec<(&'static str, std::time::Duration)>,
}

impl Steps {
    /// A poll this long is felt as a held frame: what the session warns of for a whole service.
    const FELT: std::time::Duration = std::time::Duration::from_millis(50);

    fn begin() -> Self {
        let now = std::time::Instant::now();
        Self {
            began: now,
            last: now,
            took: Vec::with_capacity(8),
        }
    }

    /// The step `step` ended now.
    fn took(&mut self, step: &'static str) {
        let now = std::time::Instant::now();
        self.took
            .push((step, now.saturating_duration_since(self.last)));
        self.last = now;
    }

    /// Say each step's time, when the whole poll was felt.
    fn say(&self) {
        if self.last.saturating_duration_since(self.began) < Self::FELT {
            return;
        }
        let steps: Vec<String> = self
            .took
            .iter()
            .filter(|(_, took)| took.as_millis() > 0)
            .map(|(step, took)| format!("{step} {} ms", took.as_millis()))
            .collect();
        tracing::warn!(
            took_ms = self.last.saturating_duration_since(self.began).as_millis(),
            steps = steps.join(", "),
            "a poll of the published resources held the session's turn"
        );
    }
}

impl ResourceService {
    /// Run what the packages have due at this device's clock: a trigger runs here whether a
    /// window of its app is open or not, once per instant across the workspace's devices (the
    /// store keeps what the trigger last did for the resource). Whether anything ran.
    fn trigger(&self) -> bool {
        let Some(now) = self.now() else {
            return false;
        };
        self.host.run_triggers(now) > 0
    }

    /// How long until what the packages have due next: the service's next poll runs it then, so
    /// nothing polls for it.
    #[must_use]
    pub fn wakes_in(&self) -> Option<std::time::Duration> {
        let now = self.now()?;
        let at = self.host.next_trigger(now)?;
        Some(std::time::Duration::from_secs(
            u64::try_from(at.saturating_sub(now)).unwrap_or(0),
        ))
    }

    /// Where the notices the workspace holds for this device's person are shown: the session's
    /// notifications, the ones every app's notification goes through.
    pub fn set_tell(&mut self, tell: impl tilo_service::notice::Notices + 'static) {
        self.tell = Some(Box::new(tell));
    }

    /// The device these notices are shown on: one named by a notice other than this shows
    /// nothing of it, so an alarm meant for the phone does not ring on the laptop.
    pub fn set_device(&mut self, device: impl Into<String>) {
        self.notices.set_device(device);
    }

    /// What this device's person has told, to keep across restarts: the notices it shows no
    /// more ([`crate::notices::Notices::kept`]).
    #[must_use]
    pub fn told_kept(&self) -> Vec<String> {
        self.notices.kept()
    }

    /// Take up what this device told before it restarted: none of those notices is told again.
    pub fn take_up_told(&mut self, kept: impl IntoIterator<Item = String>) {
        self.notices.remember(kept);
    }

    /// The person at this device saw the notice `id` — they opened or dismissed what it showed —
    /// so it is marked seen for every device of theirs, and its notification here is taken back.
    pub fn notice_seen(&mut self, id: &str) {
        if let Err(error) = self.notices.seen(&self.host, id) {
            tracing::warn!(%error, notice = id, "a notice was not marked seen");
            return;
        }
        self.told();
    }

    /// Mark seen the notices the person dismissed on this device since the last look: their
    /// notification closed because they dismissed it ([`tilo_service::notice::Closed::Dismissed`]),
    /// not because it ran out or because another device of theirs saw it.
    fn dismissed(&mut self) {
        let Some(tell) = &self.tell else {
            return;
        };
        let ids: Vec<String> = tell
            .take_closed()
            .into_iter()
            .filter(|(_, reason)| *reason == tilo_service::notice::Closed::Dismissed)
            .filter_map(|(tag, _)| self.notices.shown_as(&tag).map(str::to_owned))
            .collect();
        for id in ids {
            self.notice_seen(&id);
        }
    }

    /// Run the actions the person chose on the notices this device showed: each is one of the
    /// app's actions on what the notice opens, run as the person, and choosing it is seeing the
    /// notice, so every device of theirs takes it back.
    fn chosen(&mut self) {
        let chosen = match &self.tell {
            Some(tell) => tell.take_chosen_actions(),
            None => return,
        };
        for (tag, action) in chosen {
            let Some(id) = self.notices.shown_as(&tag).map(str::to_owned) else {
                continue;
            };
            if let Err(error) = self.run_notice_action(&id, &action) {
                tracing::warn!(%error, %id, %action, "a notice's action did not run");
            }
            self.notice_seen(&id);
        }
    }

    /// Run `action`, one of the app's actions by name, on what the notice `id` opens, as the
    /// person at this device.
    fn run_notice_action(&self, id: &str, action: &str) -> Result<(), String> {
        let notice = ResourceRef::root(id.to_owned(), tilolang::NOTICE_TYPE.to_owned());
        let opens = match self.host.runtime().read(&notice, tilolang::NOTICE_OPENS) {
            Ok(Value::Ref(reference)) => ResourceRef::clone(&reference.target),
            other => return Err(format!("the notice opens nothing it can run: {other:?}")),
        };
        let schema = tilolang_tilo::schema::lookup(&opens.ty)
            .ok_or_else(|| format!("no app keeps `{}`", opens.ty))?;
        let package = self
            .host
            .package(&schema.app)
            .ok_or_else(|| format!("{} is not loaded", schema.app))?;
        let named = package
            .meta
            .actions
            .iter()
            .find(|declared| declared.name == action)
            .ok_or_else(|| format!("{} declares no action `{action}`", schema.app))?;
        let by = tilolang_tilo::runtime::Actor::Member(
            tilolang_tilo::runtime::ids::MemberId::person(self.person.as_str()),
        );
        self.host
            .runtime()
            .invoke_action(&by, (named.id.as_str(), vec![Value::resource(&opens)]))
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Show the notices this device's person has not seen, and take back the ones they have
    /// seen since the last look, here or on another device of theirs.
    fn told(&mut self) {
        let Some(tell) = &self.tell else {
            return;
        };
        let told = self.notices.step(&self.host);
        for notice in &told.show {
            tell.show(notice);
        }
        for tag in &told.withdraw {
            tell.withdraw(tag);
        }
    }

    /// What `now` reads: this device's clock, or what a test fixes.
    pub fn set_clock(&mut self, clock: impl Fn() -> String + 'static) {
        self.clock = Box::new(clock);
    }

    /// This device's clock now, in seconds since the epoch.
    fn now(&self) -> Option<i64> {
        tilolang::calendar::instant(&(self.clock)())
    }
}

impl Service for ResourceService {
    /// An app's resources ([`Self::of_app`]) are the ones its windows open in the workspace: the
    /// service reads and writes them there from now on, and fills them with its seed where the
    /// workspace holds none of them yet.
    fn keep_in_workspace(
        &mut self,
        store: &std::rc::Rc<dyn tilo_service::WorkspaceStore>,
    ) -> Result<bool, String> {
        let Some(app) = self.only.clone() else {
            return Ok(false);
        };
        if self.in_workspace {
            return Ok(false);
        }
        // Every action run into the workspace, the seed's included, is decided by the person's
        // access there, as their window decides it: who the workspace's members are, and what the
        // person may do. A host with no access would decide each as owning the whole tree, so
        // nothing runs there before the workspace's policy has reached this device.
        let access = store.access();
        if let Some(seed) = &mut self.seeded {
            seed.current &= seed.here(store) && access.as_ref() == Some(&seed.access);
        }
        let Some(access) = access else {
            return Err("the workspace's policy has not reached this device yet".to_owned());
        };
        // A development session's seed is sample data for the person's own workspace: a
        // workspace they joined is someone else's, and holds what its members wrote, never a
        // fixture each joining device would write into it again.
        let owns = access
            .person_id()
            .is_some_and(|person| access.policy.is_owner(person));
        let port = WorkspacePort::new(std::rc::Rc::clone(store), &app);
        let pending = port.pending.clone();
        let deciding = std::rc::Rc::clone(store);
        // The service moves only once the workspace took the seed: one it refused leaves the
        // service reading the resources it held, and the move is asked again.
        let host = self.host_over(
            tilolang_tilo::resources::ResourceStore::new(std::rc::Rc::new(port)),
            move || deciding.access(),
        )?;
        // Its members are the workspace's own: the seed stages no one, and does only what the
        // person running it does.
        host.runtime().decide_by_workspace();
        // The move is asked again from its start until the workspace answered all of it, and
        // each time writes the same resources: what it mints is minted from the app it moves.
        host.store().mint_from(Some(&app));
        // Seeded once something besides the app's root is kept: a root alone is what a seed the
        // workspace refused partway left (its keys were not here yet), and it is seeded again.
        let held = !owns
            || match host.package(&app) {
                Some(package) => {
                    let mut held = false;
                    for ty in &package.meta.types {
                        if package.meta.roots.contains(&ty.id) {
                            continue;
                        }
                        if !host
                            .store()
                            .resources_of(&ty.id)
                            .map_err(|error| error.to_string())?
                            .is_empty()
                        {
                            held = true;
                            break;
                        }
                    }
                    held
                }
                None => true,
            };
        // A seed that began on an earlier pass is seeded again whole: what the workspace took of
        // it is the same resources this pass writes, and is no workspace holding the app's own.
        // A seed that began in another workspace (the person was shown another before that one
        // answered) is no seed of this one, and only the person's own workspace is seeded.
        let began_here = self
            .seeding
            .as_ref()
            .is_some_and(|began| std::ptr::addr_eq(began.as_ptr(), std::rc::Rc::as_ptr(store)));
        let seeded_here = self.seeded.as_ref().is_some_and(|seed| seed.here(store));
        if owns
            && !seeded_here
            && (began_here || !held)
            && let Some(seed) = &self.seed
        {
            self.seeding = Some(std::rc::Rc::downgrade(store));
            seed(&host)?;
            if let Some(refused) = host.store().take_refusal() {
                return Err(refused);
            }
            self.seeding = None;
            self.seeded = Some(AcceptedSeed {
                store: std::rc::Rc::downgrade(store),
                access,
                current: self.seeded.is_none(),
                withdrawal_reported: false,
            });
        }
        // What the app handed outside waits in the store it is leaving: it goes to the origin it
        // reached before the records move, so an action's effect is not lost with them.
        if !self.origins.borrow().is_empty() {
            self.host.settle_effects()?;
        }
        host.store().mint_from(None);
        let mut publications = Publications::in_workspace(&host, pending);
        let planner: Arc<dyn Planner> = Arc::new(host.handle());
        publications.update(&host, &planner);
        // Only a local scenario just accepted for this owner waits for its first listing.
        // Never carry trees across hosts. An answered empty listing takes effect at once.
        if self.seeded.is_some() && self.seed_visible() && publications.awaiting_first_listing() {
            return Err(tilolang_runtime::store::NOT_ANSWERED.to_owned());
        }
        self.seeded = None;
        self.install(host, publications, planner);
        self.in_workspace = true;
        let _ = self.watch.take();
        self.moved_unsaid = true;
        Ok(true)
    }

    fn own_person(&mut self, person: &str, _earlier: &[String]) {
        if let Some(seed) = &mut self.seeded {
            seed.current &= self.person == person;
        }
        person.clone_into(&mut self.person);
    }

    /// Where this service's resources open on the web, as the session read it from the workspace's
    /// directory: what its `share-link` mints under ([`Self::set_link_home`]).
    fn lend_link_home(&mut self, home: Option<&str>) {
        let home = home.and_then(|home| match serde_json::from_str(home) {
            Ok(home) => Some(home),
            Err(error) => {
                // The session made this JSON; one that does not read leaves this service's
                // links refused, which the session's log says why.
                tracing::warn!(
                    %error,
                    "a workspace's page does not read: its resources have no link"
                );
                None
            }
        });
        self.set_link_home(home);
    }

    fn keeps_session_document(&self) -> bool {
        self.session_document
    }

    fn resources(&self) -> Vec<ResourceSpec> {
        if !self.seed_visible() {
            return Vec::new();
        }
        // Each resource is its package's, as an app's connection says of what it publishes: what
        // places it on the canvas shows it through that app.
        let mut out: Vec<ResourceSpec> = self
            .publications
            .trees()
            .values()
            .filter(|tree| {
                tilolang_tilo::publish::app_of(tree.id.as_str())
                    .is_none_or(|app| !self.each_members_own(app))
            })
            .map(|tree| {
                let mut tree = (**tree).clone();
                kept_by_its_app(&mut tree);
                // The root offers its history, as an app's own resource does in its instance.
                with_history(tree)
            })
            .collect();
        let words = self.host.runtime().words();
        for package in self.host.packages() {
            if !self.offers(&package.meta.app) {
                continue;
            }
            let resource = publish_package(&package.meta, &self.planner, &*words);
            if !resource.actions.is_empty() {
                out.push(resource);
            }
        }
        out
    }

    fn read(&self, resource: &str) -> Option<Json> {
        if !self.seed_visible() {
            return None;
        }
        let app = tilolang_tilo::publish::app_of(resource)?;
        if self.each_members_own(app) {
            return None;
        }
        reading_of(&self.host, resource)
    }

    fn keeps_items(&self, parent: &str) -> bool {
        tilolang_tilo::publish::split_published(parent)
            .is_some_and(|(app, _)| self.answers_for(app) && !self.each_members_own(app))
    }

    /// A record's items, a level at a time: [`Service::resources`] publishes each document
    /// without them, so a listing of ten thousand tasks costs the page it reads.
    fn level(
        &mut self,
        parent: &str,
        page: (usize, usize),
        every: bool,
        admit: &mut dyn FnMut(&tilo_actions::api::PlacedAction) -> bool,
    ) -> Option<(Vec<tilo_actions::api::PlacedAction>, bool)> {
        if !self.seed_visible() {
            return None;
        }
        // A level under an app's own id holds its documents, which the page lists whole.
        let (app, _) = tilolang_tilo::publish::split_published(parent)?;
        if !self.answers_for(app) || self.each_members_own(app) {
            return None;
        }
        let level = self
            .publications
            .held_level(&self.host, &self.planner, parent)?;
        Some(level.page(&self.host, page, every, &mut |placed| {
            admit(&placed).then_some(placed)
        }))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Json>,
    ) -> Result<Started, ApiError> {
        let invoker = tilo_actions::ActionInvoker::person(self.person.clone());
        self.run(action, resource, arguments, &invoker)
    }

    /// [`Service::invoke`] as `invoker` (an agent acting for its person): the change is
    /// attributed to them, and the resources are the same ones.
    fn invoke_for(
        &mut self,
        invoker: &tilo_actions::ActionInvoker,
        _workspace: &str,
        resource: &str,
        action: &str,
        arguments: &Map<String, Json>,
    ) -> Result<Started, ApiError> {
        self.run(action, resource, arguments, invoker)
    }

    /// The places a resource's `open` asked this service for since the last pass: the session
    /// places each through its layout, as its own `open` does.
    fn take_open(&mut self) -> Vec<(tilo_actions::ActionInvoker, tilo_service::Open)> {
        std::mem::take(&mut self.opens)
    }

    /// The place the invocation that follows is asked in, by the resource it shows: the
    /// conversation of the turn an agent asks in, or empty for the place in front. A resource the
    /// invocation opens stands beside it.
    fn note_beside(&mut self, beside: &str) {
        beside.clone_into(&mut self.beside);
    }

    fn poll(&mut self) -> bool {
        // The local sample is frozen during the handoff. Invalidate the session's cached
        // catalogue once if its owner or route goes away, even if no record moved.
        if self.seeded.is_some() {
            let visible = self.seed_visible();
            if let Some(seed) = &mut self.seeded {
                seed.current &= visible;
                if !seed.current && !seed.withdrawal_reported {
                    seed.withdrawal_reported = true;
                    self.moved_unsaid = true;
                    return true;
                }
            }
            return false;
        }
        let mut steps = Steps::begin();
        let touched = self.publications.update(&self.host, &self.planner);
        steps.took("publications");
        let ran = self.trigger();
        steps.took("triggers");
        // What the person dismissed here is their answer to a notice, as their change, and so is
        // the action they chose on one.
        self.dismissed();
        self.chosen();
        steps.took("answered notices");
        // What the workspace holds for this device's person, as the store reached it since the
        // last look.
        self.told();
        steps.took("notices");
        // The origins keep their resources in step with their services, and hand the outside
        // effects the packages queued to them: what they wrote is published.
        let wrote = self.poll_origins();
        steps.took("origins");
        // The runs that waited on a call the dispatch has answered go on.
        let answered = self.out.as_mut().is_some_and(|out| out.answer(&self.host));
        if answered {
            self.publications.update(&self.host, &self.planner);
        }
        steps.took("answered calls");
        // The invocations that waited on the store's answer run again.
        let retried = self.run_unanswered();
        steps.took("retried invocations");
        let watched = self.watched();
        steps.took("moved");
        steps.say();
        watched || !touched.is_empty() || ran || wrote || answered || retried
    }

    fn wakes_in(&self) -> Option<std::time::Duration> {
        ResourceService::wakes_in(self)
    }

    /// What it read of `records` it reads again, and what it publishes of them moves: the
    /// notices, effects and readings it keeps follow the workspace's records as they change
    /// rather than being asked of the workspace on every poll.
    fn records_moved(&mut self, records: &BTreeSet<String>) {
        if !self.in_workspace {
            return;
        }
        // An app's own record, which lists its records, moved: what lists them is read again.
        if records.contains("") {
            self.host.store().moved();
        } else {
            let records: Vec<_> = records
                .iter()
                .map(collab_types::store::MovedRecord::whole)
                .collect();
            self.host.store().moved_records(&records);
        }
    }

    /// What its views and publication read as not answered yet is read again: the store holds the
    /// answer now. A store answering wakes the session without any record moving, so this is the
    /// only word the service gets of it.
    fn store_answered(&mut self, app: &str) {
        if !self.in_workspace || self.only.as_deref() != Some(app) {
            return;
        }
        self.host.runtime().store_answered();
        self.publications.store_answered();
    }

    fn moved(&mut self) -> Option<Vec<String>> {
        self.watched();
        let moved = std::mem::take(&mut self.moved);
        if std::mem::take(&mut self.moved_unsaid) {
            return None;
        }
        Some(moved.into_iter().collect())
    }

    fn module(&self, app: &str) -> Option<Arc<[u8]>> {
        self.shared.get(app).cloned().or_else(|| {
            self.host.find_in_packages(|package| {
                (package.meta.app == app).then(|| Arc::clone(&package.wasm))
            })
        })
    }

    fn apps(&self) -> Vec<String> {
        let loaded = self
            .host
            .packages()
            .into_iter()
            .map(|package| package.meta.app.clone());
        let apps: BTreeSet<String> = loaded.chain(self.shared.keys().cloned()).collect();
        apps.into_iter()
            .filter(|app| self.answers_for(app))
            .collect()
    }

    fn share(&mut self, share: &tilo_service::Share<'_>) -> Result<(), String> {
        Self::share(self, share)
    }

    fn connectors(&self) -> Vec<tilo_service::Connector> {
        // A package's types that hold an outside service's resources: the origins the session
        // runs a connector process for, for the app whose manifest the package is
        // (`tilolang_tilo::origin::origin_types`). Only an origin a crate registered a connector's
        // client for gets one.
        let mut connectors: Vec<tilo_service::Connector> = Vec::new();
        for package in self.host.packages() {
            for ty in &package.meta.types {
                let Some(origin) = ty.origin.as_deref().and_then(|kind| kind.split('.').next())
                else {
                    continue;
                };
                if !tilolang_tilo::origin::served(origin) {
                    continue;
                }
                let connector = tilo_service::Connector {
                    app: package.meta.app.clone(),
                    origin: origin.to_owned(),
                };
                if !connectors.contains(&connector) {
                    connectors.push(connector);
                }
            }
        }
        connectors
    }

    #[cfg(unix)]
    fn connect(&mut self, origin: &str, connection: std::os::fd::OwnedFd) -> Result<(), String> {
        self.connect_origin(origin, connection)
    }

    fn reach_workspace(
        &mut self,
        connect: &tilo_service::ConnectApp,
        workspace: &str,
        wake: tilo_service::Wake,
    ) {
        self.out = Some(calls::OutCalls::new(connect, workspace, wake));
        self.send_calls();
    }

    fn wake_origins(&mut self, wake: tilo_service::Wake) {
        self.set_origin_waker(wake);
    }

    fn settle(&mut self) {
        self.publications.update(&self.host, &self.planner);
    }
}

/// The workspace's store as one app's resources reach it ([`Service::keep_in_workspace`]): every
/// app the session runs itself keeps its resources in a workspace through it, the shell's own
/// included.
pub struct WorkspacePort {
    store: std::rc::Rc<dyn tilo_service::WorkspaceStore>,
    app: String,
    pending: std::rc::Rc<std::cell::Cell<bool>>,
}

impl WorkspacePort {
    /// The resources of `app` in the workspace whose store `store` is.
    #[must_use]
    pub fn new(store: std::rc::Rc<dyn tilo_service::WorkspaceStore>, app: &str) -> Self {
        Self {
            store,
            app: app.to_owned(),
            pending: std::rc::Rc::default(),
        }
    }
}

impl tilolang_tilo::resources::Port for WorkspacePort {
    fn observe_rich(&self) -> bool {
        true
    }

    fn command(
        &self,
        command: collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        let bytes = serde_json::to_vec(&command).map_err(|error| error.to_string())?;
        let reply = self.store.command(&self.app, &bytes)?;
        let answer = serde_json::from_slice(&reply).map_err(|error| error.to_string())?;
        if matches!(answer, collab_types::store::wire::Reply::Pending) {
            self.pending.set(true);
        }
        Ok(answer)
    }

    fn moved(&self) {
        self.store.moved();
    }
}

/// `resource` (a published root) with the history verbs answered here, those it does not offer
/// itself.
pub fn with_history(mut resource: ResourceSpec) -> ResourceSpec {
    for spec in verbs::specs() {
        if HISTORY_VERBS.contains(&spec.id.as_str())
            && !resource
                .actions
                .iter()
                .any(|existing| existing.id == spec.id)
        {
            resource = resource.with_action(spec);
        }
    }
    resource
}

/// Name the app that keeps `resource` and each of its children, by its published id
/// (`tl:<app>:<id>`), where it names none yet.
fn kept_by_its_app(resource: &mut ResourceSpec) {
    if resource.app_id.is_none()
        && let Some((app, _)) = split_published(resource.id.as_str())
    {
        resource.app_id = Some(app.to_owned());
    }
    for child in &mut resource.children {
        kept_by_its_app(child);
    }
}

/// The type a resource of the kind `kind` (`tl.<app>.<Type>`, as [`ResourceService`] publishes
/// it) is, as a runtime that loads its package as another app's names it: `<app>#<Type>`.
/// `None` for a kind no tilolang resource has.
#[must_use]
pub fn reading_type(kind: &str) -> Option<String> {
    let (app, ty) = kind.strip_prefix("tl.")?.rsplit_once('.')?;
    Some(format!("{app}#{ty}"))
}

/// Each resource `records` (the ids a shell's places name) that `resources`, the session's
/// catalogue, holds as a tilolang resource: its id, and its type as the shell's runtime names
/// another app's (`<app>#<Type>`). A place naming nothing the catalogue holds keeps its well.
#[must_use]
pub fn placed_documents<'a>(
    records: impl IntoIterator<Item = &'a str>,
    resources: &[ResourceSpec],
) -> BTreeMap<String, String> {
    records
        .into_iter()
        .filter(|record| !record.is_empty())
        .filter_map(|record| {
            let ty =
                tilo_actions::api::find_resource(resources, record).and_then(reading_type_of)?;
            Some((record.to_owned(), ty))
        })
        .collect()
}

/// The type the shell's runtime names a resource of `spec` by (`<app>#<Type>`): a tilolang
/// resource's (`tl.<app>.<Type>`), or a Rust app's resource, whose kind is the app's own
/// (`tube.Channel`) and whose app the catalogue names. `None` for a resource no app draws.
#[must_use]
pub fn reading_type_of(spec: &ResourceSpec) -> Option<String> {
    if let Some(ty) = reading_type(&spec.kind) {
        return Some(ty);
    }
    let app = spec.app()?;
    let ty = spec.kind.rsplit('.').next()?;
    Some(format!("{app}#{ty}"))
}

/// The id a service answers a view's read of the resource `id` of the type `ty` by: the address
/// the session publishes it under (`tl:<app>:<id>`) for a resource of an app `serves` says a
/// service serves, and the id as the view named it otherwise (a device's resource, the
/// session's own). A view names another app's resource as that app's store does
/// (`chat.workspace/<item>`), or by the address another app's reading hands it — a reference to
/// its record is published (`tl:<app>:<id>`) — and the address parses back to the same resource,
/// so a reading is followed — and published — by the one id the service reads it by. An id that
/// is that address already is kept whole: the app in it is the address's, never the resource's.
#[must_use]
pub fn reading_address(ty: &str, id: &str, serves: impl Fn(&str) -> bool) -> String {
    if id.starts_with("tl:") {
        return id.to_owned();
    }
    match tilolang_tilo::readings::app_of(ty) {
        Some(app) if serves(app) => tilolang_tilo::naming::resource_id(app, id),
        _ => id.to_owned(),
    }
}
