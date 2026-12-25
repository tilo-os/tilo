//! One app instance in a tilolang host: the app's runtime over the workspace's store, on the
//! broker connection the session opened for that app's launch, driving its window with component
//! patches.
//!
//! What the window's own process did before (the framework's root) is the instance's here:
//!
//! - **The store:** every resource the app keeps is in the workspace's store, read and written
//!   over the instance's connection ([`crate::connection`]). What an action writes is sent as
//!   one change of whoever invoked it, under its invocation.
//! - **Actions:** the instance publishes the app's resources and actions on its connection, as
//!   the toolkit publishes an app's ([`tilo_actions::api::survey`], deltas through
//!   [`SurfacePublication`]), and runs what the broker delivers: an action the broker admitted for
//!   its invoker is built through the published spec and applied as that invoker's step. It
//!   offers an action directory on the connection too, answering it from what it published
//!   ([`PublishedDirectory`]): what makes the instance one the API and agents can browse.
//! - **What every app publishes:** on its app's resource the instance publishes the history
//!   verbs (Undo, Redo, History, ...: `collab_types::history::verbs`), `read`
//!   (`tilo_resource::read`), `outline` (`collab_types::app_actions::AppOutline`) and, where it
//!   shows a window, "Show this window" (`collab_types::app_actions::WindowAction`), and answers them
//!   as a framework app does: undo and redo through the store, `read` through the runtime,
//!   `outline` as the lines of its views (`crate::outline`), and "Show this window" by asking its
//!   window to come forward. The person's Undo on a notice in the window is the same `undo`, as
//!   theirs: there is one undo.
//! - **The window:** a window's instance sends it patches and hears what the person did over the
//!   patch connection; an instance that shows nothing ([`Spec::shows`]) sends its patches nowhere
//!   and hears nothing.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value as Json;

use crate::connection::Connection;
use crate::personal::PersonalDocument;
use collab_types::app_actions::{AppOutline, OUTLINE_PICTURE_UNAVAILABLE};
use collab_types::history::verbs::{EDIT_TYPE, HistoryEdit, VIEW_TYPE};
use collaboration::action_directory::PublishedDirectory;
use collaboration::{
    ActionDirectoryRequest, CollabEvent, CollabRequest, SurfaceDelta, SurfacePublication,
};
use runtime_portal::process_link::Shows;
use tilo_actions::{
    ActionAddress, ActionContext, ActionDescriptor, ActionInvoker, EncodedAction, InvocationUpdate,
    ResourceSpec,
};
use tilo_render_protocol::WireError;
use tilo_render_protocol::patch::{InvokedBy, ToUi, Transport};
use tilo_resource::Effect as _;
use tilo_ui_model::host_chrome::edit::{EDIT_RESOURCE, edit_resource};
use tilo_ui_model::undo::{UndoRequest, UndoStatus};
use tilolang_tilo::action::{ACTION_TYPE, DynAction};
use tilolang_tilo::background::Waker;
use tilolang_tilo::bundle::Bundle;
use tilolang_tilo::call::Callees;
use tilolang_tilo::dispatched::{CallLink, Dispatched};
use tilolang_tilo::host::{Awaits, Host};
use tilolang_tilo::instance::{Config, Instance, LaterBuilds, Locale, Mode, Platform, Publication};
use tilolang_tilo::naming::HOST_RESOURCE;
use tilolang_tilo::publish::{Caller, Moved, Planner, Publications, publish_package};
use tilolang_tilo::resources::ResourceStore;
use tilolang_tilo::runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_tilo::runtime::ids::MemberId;
use tilolang_tilo::runtime::{InvokeOutcome, RunOutcome, Value};
use tilolang_tilo::used::UsedApp;
use tilolang_tilo::{HostEffect, OpenEffect};

mod contributed;
#[cfg(test)]
mod page_resume;
mod presses;
mod used;
use contributed::PendingListFind;
use presses::{PressLine, Presses};
use tilolang_tilo::instance::PressCalls as _;
use tilolang_tilo::platform_apps::Roots;
use used::{Used, used_apps};

use crate::call::Calls;
use crate::daemon_line::call_media_ask;
use crate::invocations::Invocations;
use crate::shell_page::ShellPage;
use tilolang_tilo::surface::PLAYBACK_APP;

use crate::phrases::Phrases;
use crate::presence::Presence;

thread_local! {
    /// The caller of the invocation being built on this thread, as the broker delivered it.
    static CALLER: RefCell<Option<Caller>> = const { RefCell::new(None) };
    /// The invocation the broker is serving on this thread, as the app's code runs for it: the
    /// calls that code makes are its children.
    static SERVING: RefCell<Option<Serving>> = const { RefCell::new(None) };
    /// The invocations whose device job answers them: a call that starts one stays open until the
    /// job ends, so the app answers none of them itself. The device runs the job's `done:` action
    /// as a child of the call and ends the call with its outcome, or with the job's own.
    static ANSWERED_BY_JOB: RefCell<HashSet<tilo_actions::InvocationId>> =
        RefCell::new(HashSet::new());
}

/// The invocation `invocation`'s device job ends it: the app leaves the call to the device.
#[cfg(feature = "app-launch")]
fn answered_by_job(invocation: tilo_actions::InvocationId) {
    ANSWERED_BY_JOB.with(|held| {
        held.borrow_mut().insert(invocation);
    });
}

/// Whether `invocation`'s device job ends it: the device answers the call, once the job has.
fn a_job_answers(invocation: tilo_actions::InvocationId) -> bool {
    ANSWERED_BY_JOB.with(|held| held.borrow().contains(&invocation))
}

/// The invocation the broker served, whose code runs on this thread: the calls it makes continue
/// it, decided as its caller's and scoped to its authority.
#[derive(Clone, Debug)]
struct Serving {
    invocation: tilo_actions::InvocationId,
    /// The person the served invocation acts for, when the broker named one.
    person: Option<String>,
    /// The action it names, as the app publishes it or by its id; empty for a run that goes on
    /// with no action named.
    action: String,
}

/// What one instance is: the app, the workspace, the window and who is at it, as the session named
/// them for the app's launch.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub app: String,
    pub workspace: String,
    /// The window's instance.
    pub instance: u64,
    /// The member at the window.
    pub person: String,
    /// The tilolang apps installed here, by id, each with the id its documents are kept under: a
    /// package the app uses that is one of them is another app, read from its own document.
    pub installed: BTreeMap<String, String>,
    /// The person's language (`de-DE`), the one their windows read in, as the session resolved it
    /// (`InstanceRequest::language`): the window speaks it where the package ships it, and the
    /// package's source language otherwise. Empty for a session that names none, whose host reads
    /// its own process's language.
    pub language: String,
    /// The workspace's content as this window reads it (`InstanceRequest::content`): its owners'
    /// limits on what members post there and the content a limit refused. `None` where the device
    /// reads none, and then the root reads as no limit and no refusal.
    pub content: Option<tilolang_tilo::content::WorkspaceContent>,
    /// Whether the instance shows a window or runs with none (`InstanceRequest::shows`): an
    /// instance that shows nothing draws no window, offers no window verb, and runs the app's
    /// actions on its document alone.
    pub shows: Shows,
    /// Where the workspace's resources open on the web, as the session handed it
    /// (`InstanceRequest::link_home`): what `share-link` mints under, and nothing where the
    /// workspace's host serves no page.
    pub link_home: Option<tilolang_tilo::share::LinkHome>,
    /// What the providers the device registered publish at fixed addresses
    /// (`InstanceRequest::provided`): a package the app uses that is one of them is called at
    /// the addresses its provider registered, through the dispatch as any app's call is.
    pub provided: Vec<tilo_actions::remote::ProvidedPackage>,
    /// What the person's device said of the actions the app declares, handed with the launch
    /// (`InstanceRequest::verdicts`): what the window shows and acts on before it asked anything.
    pub verdicts: Vec<tilo_actions::shown::ActionDecision>,
    /// The instance is a view a web page of the workspace shows, not a window the person's
    /// desktop holds (`InstanceRequest::page`): a page fills a whole browser tab, and the shell
    /// it shows reads the device's dispatch where a window's reads the session.
    pub page: bool,
}

impl Spec {
    /// The reader of the shell shown on a web page of the workspace's desktop, which reads its
    /// layout, apps and windows from the device's dispatch; no other instance has one.
    fn shell_page(&self, instance: &mut Instance) -> Option<ShellPage> {
        (self.page && self.app == crate::shell_page::SHELL_APP && self.shows == Shows::View)
            .then(|| ShellPage::new(&self.workspace, &self.person, instance))
    }

    /// The instance `instance` of `app`, of the workspace `workspace`, with `person` at its
    /// window: no other app is installed for it to read, so what it uses is its own.
    #[must_use]
    pub fn new(
        app: impl Into<String>,
        workspace: impl Into<String>,
        instance: u64,
        person: impl Into<String>,
    ) -> Self {
        Self {
            app: app.into(),
            workspace: workspace.into(),
            instance,
            person: person.into(),
            installed: BTreeMap::new(),
            language: String::new(),
            content: None,
            shows: Shows::View,
            link_home: None,
            provided: Vec::new(),
            verdicts: Vec::new(),
            page: false,
        }
    }

    /// [`Self::new`] for the window `person` reads at, in the language `language` names.
    #[must_use]
    pub fn in_language(mut self, language: impl Into<String>) -> Self {
        self.language = language.into();
        self
    }

    /// [`Self::new`] for an instance that shows `shows`: a window, or nothing.
    #[must_use]
    pub fn showing(mut self, shows: Shows) -> Self {
        self.shows = shows;
        self
    }
}

/// What each step of a turn took, in microseconds, in the order they ran.
struct TurnClock {
    last: std::time::Instant,
    steps: Vec<(&'static str, u128)>,
}

impl TurnClock {
    fn start() -> Self {
        Self {
            last: std::time::Instant::now(),
            steps: Vec::new(),
        }
    }

    /// The step `step` ended now.
    fn mark(&mut self, step: &'static str) {
        let now = std::time::Instant::now();
        self.steps
            .push((step, now.duration_since(self.last).as_micros()));
        self.last = now;
    }
}

/// The transport of an instance that shows nothing ([`Shows::Nothing`]): every batch the runtime
/// sends its window is dropped, and no window ever sent one.
#[derive(Debug, Default)]
pub struct NoView;

impl Transport for NoView {
    fn send(&mut self, _batch: Vec<u8>) -> Result<(), WireError> {
        Ok(())
    }

    fn recv(&mut self) -> Result<Option<Vec<u8>>, WireError> {
        Ok(None)
    }
}

/// The words the window of `spec` reads in: the language the session named for the person, or,
/// where it named none, the one this host's process runs in, against the languages `bundle`'s
/// package ships (`tilo_history::window_language`). Every word the window paints — its app's own
/// and the frames' — comes from a catalogue in that language.
fn window_phrases(base: &Phrases, spec: &Spec, bundle: &Bundle) -> Phrases {
    let catalogues = bundle.catalogues();
    let shipped: Vec<&str> = catalogues
        .iter()
        .map(|(locale, _)| locale.as_str())
        .collect();
    let language = (!spec.language.is_empty()).then_some(spec.language.as_str());
    base.for_window(language, &shipped)
}

/// How many surfaces a window keeps surveyed, by the inputs they were surveyed from: enough for
/// going back and forth between what a person looks at.
const SURVEYED: usize = 8;

/// The identity of the next surface built, in this process: see `Surface::generation`.
static GENERATIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// What a [`Surface`]'s resources are built from: the published documents' revision, the
/// loaded packages, the updates that saw a change, and the resources the window shows (its
/// rows, as published ids) — a change in what a person can reach publishes too.
type SurfaceInputs = (
    u64,
    Vec<tilolang_tilo::runtime::PackageId>,
    u64,
    Vec<String>,
);

/// The part of [`SurfaceInputs`] the directory depends on: the document's revision, the loaded
/// packages and the updates that saw a change. What the window shows is not in it — the
/// directory answers questions about the whole workspace, so a change that only brings other
/// rows on screen leaves it as it was.
type DirectoryInputs = (u64, Vec<tilolang_tilo::runtime::PackageId>, u64);

/// What the instance publishes on its connection: the workspace's documents with their actions, kept up
/// to date change by change.
struct Surface {
    /// The instance's app: its resource carries what every app publishes.
    app: String,
    /// The verbs of its window: "Show this window", in the person's language, a window's alone,
    /// and reading what it shows.
    window: Vec<tilo_actions::ActionSpec>,
    /// This surface's identity, which a surface built after it never shares: what the survey a
    /// window kept of it is kept by.
    generation: u64,
    /// Whether the surface publishes the resources anyone may call on, since no view bounds what
    /// it holds: a call that shows nothing, whose caller names what it calls.
    everything: bool,
    /// What the device's providers registered for the app, at the addresses they answer at
    /// ([`Spec::provided`]): the app offers them wherever it runs, as its own code calls them.
    provided: Vec<ResourceSpec>,
    /// The package app whose provider answers each of `provided`, by the address it is at.
    provided_by: BTreeMap<String, String>,
    /// The system Edit actions the instance offers for the broker, beside the app's resources.
    edit: RefCell<EditPublished>,
    host: Host,
    planner: Arc<dyn Planner>,
    publications: RefCell<Publications>,
}

impl Surface {
    fn new(
        app: &str,
        window: Vec<tilo_actions::ActionSpec>,
        everything: bool,
        provided: &[tilo_actions::remote::ProvidedPackage],
        host: &Host,
    ) -> Self {
        let handle = Arc::new(
            host.handle()
                .with_caller(|| CALLER.with(|caller| caller.borrow().clone())),
        );
        let mut publications = Publications::new(host);
        if everything {
            // A surface with no window offers what a call can name on it, which is a record of
            // its own app: what every other package keeps is the directory's, and reading it
            // here costs the first call the whole workspace.
            publications.own_app(app);
        } else {
            // What the window shows is published, and what an invocation names is published
            // when it names it (`addressed`). A workspace of ten thousand costs an open what it
            // shows.
            publications.window();
        }
        let planner: Arc<dyn Planner> = handle;
        let surface = Self {
            app: app.to_owned(),
            window,
            generation: GENERATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            everything,
            provided: provided
                .iter()
                .flat_map(|package| {
                    package
                        .resources
                        .iter()
                        .map(|resource| resource.resource(&package.title))
                })
                .collect(),
            provided_by: provided
                .iter()
                .flat_map(|package| {
                    package
                        .resources
                        .iter()
                        .map(|resource| (resource.address.clone(), package.app.clone()))
                })
                .collect(),
            edit: RefCell::new(EditPublished::default()),
            host: host.clone(),
            planner,
            publications: RefCell::new(publications),
        };
        surface.update();
        surface
    }

    /// The package app whose provider answers `encoded`, built for `address`: one of the
    /// actions a provided resource declares, which this host hands on rather than runs.
    fn provider_of(&self, address: &ActionAddress, encoded: &EncodedAction) -> Option<&str> {
        let app = self.provided_by.get(&address.resource)?;
        let resource = self
            .provided
            .iter()
            .find(|resource| resource.id.as_str() == address.resource)?;
        (encoded.type_id == format!("{}/{}", resource.kind, address.action)).then_some(app.as_str())
    }

    fn update(&self) {
        self.publications
            .borrow_mut()
            .update(&self.host, &self.planner);
    }

    /// The resource trees the window published, each kept as the surface read it: what an undo
    /// of the person's steps reads the record's history through.
    fn history_trees(&self) -> Vec<Rc<ResourceSpec>> {
        self.publications
            .borrow()
            .trees()
            .values()
            .cloned()
            .collect()
    }

    /// What [`Self::resources`] is built from, besides what never changes for this surface: the
    /// published documents' revision, the loaded packages, the updates that saw a change, and the
    /// ids of the resources the window shows.
    fn inputs(&self, shown: &[String]) -> SurfaceInputs {
        (
            self.publications.borrow().revision(),
            self.host.package_ids(),
            self.publications.borrow().moved(),
            shown.to_vec(),
        )
    }

    /// The resources the instance publishes: the host's own resource, the workspace's documents
    /// with their actions, and each package's actions that take no document or act on one of its
    /// roots (the instance's own app's with what every app publishes).
    ///
    /// `shown` bounds what a document publishes to what the window reaches: its level's target and
    /// the rows on screen. `None` is the whole workspace, what a caller that asks the directory
    /// reads, and what a surface with no window publishes whatever it is asked with: a call names
    /// what it calls, and what one call made is there for the next to name. Read bounded, the
    /// document a call landed in would be published as far as the root alone.
    ///
    /// A document is published before the package catalogue: what the window holds and the actions
    /// its own resources offer are what a person came to do, so the palette lists them first, and
    /// the verbs the platform adds for every app (`with_app_actions`) follow the app's own.
    fn resources(&self, shown: Option<&[String]>) -> Vec<ResourceSpec> {
        let mut out = vec![tilolang_tilo::publish::host_resource()];
        let trees = {
            let mut publications = self.publications.borrow_mut();
            match shown {
                Some(shown) if !self.everything => {
                    publications.reached(&self.host, &self.planner, &self.app, shown)
                }
                // What an instance with no window offers: its own app's records.
                Some(_) => publications.own(&self.host, &self.planner, &self.app),
                None => publications.everything(&self.host, &self.planner),
            }
        };
        out.extend(trees.into_iter().map(Rc::unwrap_or_clone));
        let words = self.host.runtime().words();
        for package in self.host.packages() {
            // A window shows its own app: its row is the one a person reads there, and the rows
            // of the packages its code uses are their own windows' (or the directory's), where
            // a caller names their document-less actions.
            if shown.is_some() && package.meta.app != self.app {
                continue;
            }
            let mut resource = publish_package(&package.meta, &self.planner, &*words);
            if package.meta.app == self.app {
                resource = with_app_actions(resource, &self.window);
            }
            if !resource.actions.is_empty() {
                out.push(resource);
            }
        }
        // The app's code calls the packages the device provides it by the addresses their
        // providers answer at, and a caller naming one of their actions reaches the same provider:
        // the surface offers them where they stand, as the app's own code calls them, whatever
        // the window shows.
        for resource in &self.provided {
            if !out
                .iter()
                .any(|have| have.id.as_str() == resource.id.as_str())
            {
                out.push(resource.clone());
            }
        }
        out
    }

    /// What an invocation of `address` resolves against: every app's own actions, and the
    /// resource the address names, published down to it — what a caller that asks of one
    /// resource reads, whatever a window shows.
    fn addressed(&self, shown: &[String], address: &str) -> Vec<ResourceSpec> {
        self.with_addressed(self.resources(Some(shown)), address)
    }

    /// `resources` with what the address names, added as the document publishes it when the window
    /// does not show it: an invocation resolves against the resource it names, whatever the
    /// window shows.
    fn with_addressed(&self, mut resources: Vec<ResourceSpec>, address: &str) -> Vec<ResourceSpec> {
        if resources.iter().any(|resource| holds(resource, address)) {
            return resources;
        }
        if let Some(tree) =
            self.publications
                .borrow_mut()
                .addressed(&self.host, &self.planner, address)
            && let Some(spec) = find(&tree, address)
        {
            resources.push(spec);
        }
        resources
    }

    /// The resources an invocation of `address` resolves against: `resources` when one of them
    /// publishes it, or else every resource the workspace holds, since a caller names the document
    /// an action acts on whatever a window shows. An address no resource publishes is refused by
    /// the API as it is.
    fn naming(&self, resources: Vec<ResourceSpec>, address: &ActionAddress) -> Vec<ResourceSpec> {
        if tilo_actions::api::locate(&resources, address).is_some() {
            return resources;
        }
        let every = self.resources(None);
        if tilo_actions::api::locate(&every, address).is_some() {
            return every;
        }
        resources
    }
}

/// `spec` without its children: the resource itself, its actions and its views.
fn shallow(spec: &ResourceSpec) -> ResourceSpec {
    ResourceSpec {
        id: spec.id.clone(),
        kind: spec.kind.clone(),
        label: spec.label.clone(),
        presentation: spec.presentation.clone(),
        semantic_identity: spec.semantic_identity.clone(),
        app_id: spec.app_id.clone(),
        children: Vec::new(),
        actions: spec.actions.clone(),
        views: spec.views.clone(),
        personal: spec.personal,
        workspace: spec.workspace.clone(),
        resource_type: spec.resource_type.clone(),
    }
}

/// `spec` or a resource under it, its address `address`: without children, which no address
/// resolves through.
fn find(spec: &ResourceSpec, address: &str) -> Option<ResourceSpec> {
    if spec.id.as_str() == address {
        return Some(shallow(spec));
    }
    spec.children.iter().find_map(|child| find(child, address))
}

/// Whether `spec` or a resource under it is `address`.
fn holds(spec: &ResourceSpec, address: &str) -> bool {
    spec.id.as_str() == address || spec.children.iter().any(|child| holds(child, address))
}

/// The instance's hold on its surface: while the instance publishes, it is the instance's.
struct Held(Rc<Surface>);

impl Publication for Held {
    fn update(&self) {
        self.0.update();
    }

    /// What a window reaches is read in the frame that reached it, as far as one pass waits:
    /// nothing is read off the frame.
    fn pending(&self) -> bool {
        false
    }

    fn behind(&self) -> bool {
        self.0.publications.borrow().behind(&self.0.host)
    }

    fn settle(&self) -> bool {
        self.0.update();
        false
    }

    fn visited(&self) -> u64 {
        self.0.publications.borrow().visited()
    }

    fn sweeps(&self) -> u64 {
        self.0.publications.borrow().sweeps()
    }

    fn unavailable(&self) -> tilolang_tilo::runtime::Unavailable {
        self.0.publications.borrow().unavailable()
    }
}

/// `resource` with what every app publishes, those it does not offer itself: the history verbs
/// of its document, `read`, and the verbs of its window where the instance shows one.
fn with_app_actions(resource: ResourceSpec, window: &[tilo_actions::ActionSpec]) -> ResourceSpec {
    let mut resource = tilolang_service::with_history(resource);
    for spec in std::iter::once(tilo_resource::read::spec(None)).chain(window.iter().cloned()) {
        if !resource
            .actions
            .iter()
            .any(|existing| existing.id == spec.id)
        {
            resource = resource.with_action(spec);
        }
    }
    resource
}

type SurfaceSlot = Rc<RefCell<Option<Rc<Surface>>>>;

type BuildsSlot = Rc<RefCell<Option<Arc<LaterBuilds>>>>;

/// The person's formats and time zone, as the session handed them over the host's api.
#[derive(Default)]
pub struct PersonFormats {
    formats: Cell<tilo_formats::RegionFormats>,
    /// The zone they read their dates and clocks in, by the name the time-zone database gives it:
    /// none reads the device's own, as a host that names no zone does.
    zone: RefCell<Option<(String, tilo_local_time::Zone)>>,
}

/// The person's formats and zone, shared by every instance the host runs, so a change in
/// Settings reaches them together.
pub type Formats = Rc<PersonFormats>;

impl PersonFormats {
    /// The person's formats.
    #[must_use]
    pub fn get(&self) -> tilo_formats::RegionFormats {
        self.formats.get()
    }

    /// Keep `formats` as the person's.
    pub fn set(&self, formats: tilo_formats::RegionFormats) {
        self.formats.set(formats);
    }

    /// The zone the person reads their dates and clocks in: the one they chose, else the one
    /// their browser is in; none where the session names none.
    #[must_use]
    pub fn zone(&self) -> Option<tilo_local_time::Zone> {
        self.zone.borrow().as_ref().map(|(_, zone)| zone.clone())
    }

    /// Keep the zone `name` names as the person's, where this device knows it. Answers whether
    /// the zone it held differs from it.
    pub fn set_zone(&self, name: Option<&str>) -> bool {
        let zone = name.and_then(|name| {
            tilo_local_time::Zone::named(name).map(|zone| (name.to_owned(), zone))
        });
        let mut held = self.zone.borrow_mut();
        if held.as_ref().map(|(held, _)| held.as_str())
            == zone.as_ref().map(|(name, _)| name.as_str())
        {
            return false;
        }
        *held = zone;
        true
    }
}

/// What the instance asks of the host: its package, the platform's phrases and clock, waking the
/// host, and publishing on its connection.
struct HostPlatform {
    bundle: Arc<Bundle>,
    /// The host the instance runs, once it loaded: what a job's handlers are read against.
    host: RefCell<Option<tilolang_tilo::host::HostHandle>>,
    /// The apps installed here ([`Spec::installed`]): a package the app uses that is one of them
    /// is loaded as another app's.
    installed: BTreeMap<String, String>,
    /// Whether this instance shows a window: its surface offers "Show this window" only when one
    /// exists to bring forward.
    shows: Shows,
    /// What the device's providers registered for the app ([`Spec::provided`]).
    provided: Vec<tilo_actions::remote::ProvidedPackage>,
    /// The words of this window: its app's own and its frames', in the language the window speaks
    /// (the person's where the package ships it), so what its dates and clocks read in is the same
    /// language the toolkit's own say them in.
    phrases: Rc<Phrases>,
    /// The person's formats, which their clock and dates read by.
    formats: Formats,
    wake: Waker,
    surface: SurfaceSlot,
    /// The later builds the instance follows ([`Hosted::follow_builds`]).
    builds: BuildsSlot,
    /// The device content store of the app in its workspace, which the session opened for this
    /// instance: what a chosen file's bytes are kept in and its document's pictures are read
    /// from. `None` on a session that handed none, and then this window keeps no content: a
    /// store it kept itself would be a second one, which nothing else of the device reads.
    content: Option<tilo_content::ContentStore>,
    /// The person's own chooser, which the session opened for this instance.
    chooser: Option<std::sync::Arc<dyn tilo_dialogs::FilePicker>>,
    /// The person's clipboard, which the session opened for this instance.
    clipboard: Option<std::sync::Arc<tilo_clipboard::service::Connected>>,
    /// The device's preview cache, shared with every other instance of this host and opened the
    /// first time one is asked for.
    thumbnails: Option<std::sync::Arc<std::sync::OnceLock<Arc<thumbnail::ThumbnailService>>>>,
    /// The session's tools service, over the connection the session made for this instance: what
    /// `File.open` asks which app opens a file and starts it.
    tools: Option<std::sync::Arc<runtime_interface::tools::Service>>,
    /// The device's engine work, when the session handed this instance a host for it instead of
    /// the process's own: what `engine.call`, `engine.start`, `engine.stream`, `engine.job` and
    /// `engine.cancel` reach first. A test that hands the real engine runs the app's asks against
    /// it; a session hands none and the process's linked or loaded engines answer.
    engine: Option<std::sync::Arc<dyn tilolang_runtime::host_work::EngineHost>>,
    /// What a person asking for a file is told when the session opened no chooser.
    no_chooser: String,
    /// The member the instance acts for: whose changes a watched folder's action makes.
    person: String,
    /// The workspace the instance runs in: whose device a job it starts is recorded on.
    workspace: String,
    /// The folders this instance watches, shared with the frames that run their actions.
    watches: Rc<crate::files::Watches>,
    #[cfg(feature = "app-launch")]
    window_jobs: crate::invocations::WindowJobs,
    /// The platform packages this bundle uses, loaded into its host before the bundle links.
    platform: Rc<RefCell<Roots>>,
    /// Why a package this instance needs did not load, once its host opened: what refuses the
    /// window rather than leaving it drawing its waiting state for ever.
    refused: RefCell<Option<String>>,
    /// What wakes this instance when a followed platform root publishes a reading.
    root_wake: tilo_wake::WakeHandle,
    /// The vault items this window shows the code of, each followed from where the session
    /// publishes it: the code reaches the view as a reading, never as a record or a change.
    vaults: Rc<RefCell<BTreeMap<String, VaultWatch>>>,
    /// The checks the project's host runs for this instance's served invocations.
    checks: Rc<crate::approved_checks::Checks>,
    #[cfg(feature = "app-launch")]
    terminals: Rc<RefCell<Terminals>>,
    /// The jobs whose work is the app's own action, as the device records them.
    #[cfg(feature = "app-launch")]
    step_jobs: RefCell<BTreeMap<String, crate::engines::Recorded>>,
}

/// One vault item this window follows: its reading, and the code last read from it.
struct VaultWatch {
    item: collaboration::SessionResource,
    /// The code last read, kept for the frames between two readings.
    reading: Option<tilolang_tilo::runtime::host_work::VaultCode>,
}

impl HostPlatform {
    /// The content store this window keeps files in: the device's for the app in its workspace,
    /// which the session opened for it. A window the session handed none keeps none: a store of
    /// its own would be a second one, which nothing else of the device reads.
    fn store(&self) -> Result<&tilo_content::ContentStore, String> {
        self.content
            .as_ref()
            .ok_or_else(|| "this computer keeps no content for the app".to_owned())
    }

    /// The person's chooser, through which the app reaches the files and folders they chose for
    /// it, and nothing else of this computer.
    fn chosen_files(&self) -> Result<&dyn tilo_dialogs::FilePicker, String> {
        self.chooser
            .as_deref()
            .ok_or_else(|| crate::files::NO_CHOSEN_FILES.to_owned())
    }

    /// The device's preview cache, opened the first time a preview is asked for; `None` on a host
    /// that keeps no previews.
    fn previews(&self) -> Option<Arc<thumbnail::ThumbnailService>> {
        let shared = self.thumbnails.as_ref()?;
        Some(Arc::clone(shared.get_or_init(|| {
            Arc::new(
                thumbnail::ThumbnailService::open_default(1)
                    .unwrap_or_else(|_| thumbnail::ThumbnailService::ephemeral(1)),
            )
        })))
    }
}

/// One `tilolang-process` hosts multiple windows of different apps on a single thread — some
/// shipping the person's language, some English-only — and receives region formats over the
/// session API rather than reading toolkit thread-locals (this crate depends on `tilo-ui` for
/// presence decoding and agent task sessions, not on `tilo-app-window`). Each window therefore
/// keeps its own [`Phrases`] and reads the session-pushed [`Formats`] cell.
///
/// `words_revision` moves when the session pushes a language change (`Hosted::speak`) or a
/// package or later build adds catalogues (`Phrases::add_package`). Nothing in `tilolang-process`
/// reads on-disk language packs: its chrome and toolkit catalogues are compiled into the binary
/// and change only with a new build.
impl Locale for HostPlatform {
    fn add_words(&self, _window: bool, catalogues: &[(String, String)]) {
        // The window's language was already chosen in `Phrases::for_window` from the package's
        // shipped locales and the session's `Spec::language`.
        self.phrases.add_package(catalogues);
    }

    fn words_revision(&self) -> u64 {
        self.phrases.revision()
    }

    fn language(&self) -> String {
        self.phrases.language()
    }

    fn formats(&self) -> tilo_formats::RegionFormats {
        self.formats.get()
    }

    fn format_words(&self) -> &dyn tilo_formats::Words {
        &*self.phrases
    }
}

impl HostPlatform {
    /// The moment now as the person reads it: their zone where the session named one, else this
    /// device's.
    fn person_moment(&self) -> tilolang_tilo::instance::Zoned {
        match self.formats.zone() {
            Some(zone) => zone.at(tilo_local_time::now_instant()),
            None => tilolang_tilo::instance::wall_moment(),
        }
    }
}

/// This device's content store, as the Passwords engine asks for a file's bytes and keeps what it
/// makes: the file address an app holds names the content, never a path.
#[cfg(all(
    feature = "app-launch",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
struct EngineContent<'a>(&'a HostPlatform);

#[cfg(all(
    feature = "app-launch",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
impl passwords_engine::Device for EngineContent<'_> {
    fn read(&self, hash: &str) -> Option<Vec<u8>> {
        self.0.read_content(hash)
    }

    fn keep(&self, name: &str, media: &str, bytes: &[u8]) -> Result<String, String> {
        self.0
            .keep_content(name, media, bytes)
            .map(|file| file.hash)
    }
}

/// What a stream running beside the host hands over as frames arrive: each is published where the
/// window paints live pictures from, kept for the embedder that reads them, and the window is woken
/// to draw it. Never polled.
#[cfg(feature = "app-launch")]
struct StreamFrames {
    push: Arc<dyn tilolang_engine::Push>,
    wake: Waker,
}

/// The frames of `stream`, handed to a loaded engine that makes them.
#[cfg(feature = "app-launch")]
fn frames_of(stream: &Arc<StreamFrames>) -> tilo_engine_loader::Frames {
    let context = Arc::as_ptr(stream).cast_mut().cast::<std::ffi::c_void>();
    tilo_engine_loader::Frames::new(context, pushed, said)
}

/// What a stream a loaded engine runs said of itself: kept where a view reads `engine.state`
/// and the window is woken to show it.
#[cfg(feature = "app-launch")]
fn said(context: *mut std::ffi::c_void, slot: &str, state: &str) {
    // SAFETY: the context is the `StreamFrames` the stream's caller kept for the process's life.
    let frames = unsafe { &*context.cast::<StreamFrames>() };
    tilolang_engine::Push::state(frames, slot, state);
}

/// One frame a loaded engine made, shown by the window the stream belongs to.
#[cfg(feature = "app-launch")]
fn pushed(
    context: *mut std::ffi::c_void,
    slot: &str,
    generation: u64,
    width: u32,
    height: u32,
    pixels: &[u8],
) {
    // SAFETY: the context is the `StreamFrames` the stream's caller kept for the process's life.
    let frames = unsafe { &*context.cast::<StreamFrames>() };
    tilolang_engine::Push::frame(
        frames,
        tilolang_engine::Frame {
            slot: slot.to_owned(),
            generation,
            width,
            height,
            pixels: Arc::new(pixels.to_vec()),
        },
    );
}

/// The streams loaded engines run, by the job's id: what their frames reach while they run.
#[cfg(feature = "app-launch")]
fn streams() -> &'static std::sync::Mutex<std::collections::BTreeMap<String, Arc<StreamFrames>>> {
    static STREAMS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::BTreeMap<String, Arc<StreamFrames>>>,
    > = std::sync::OnceLock::new();
    STREAMS.get_or_init(|| std::sync::Mutex::new(std::collections::BTreeMap::new()))
}

#[cfg(feature = "app-launch")]
impl tilolang_engine::Push for StreamFrames {
    fn frame(&self, frame: tilolang_engine::Frame) {
        ui_core::live_pictures::publish(
            &frame.slot,
            frame.generation,
            frame.width,
            frame.height,
            Arc::clone(&frame.pixels),
        );
        self.push.frame(frame);
        (self.wake)();
    }

    fn state(&self, slot: &str, state: &str) {
        self.push.state(slot, state);
        (self.wake)();
    }

    fn ended(&self, slot: &str, state: &str) {
        self.push.ended(slot, state);
        (self.wake)();
    }
}

impl HostPlatform {
    /// What a job of `app` runs as it moves and once it ends, as `{done, progress}`: each the
    /// app's own action as it publishes it ([`tilolang_tilo::host::HostHandle::published_handler`]), `null` with
    /// neither.
    ///
    /// # Errors
    ///
    /// A handler that is no action the app publishes on one of its resources, in words the app
    /// shows.
    #[cfg(feature = "app-launch")]
    /// Whether `action` of `app`, by the name it publishes or its id, waits on a job it starts.
    fn waits(&self, app: &str, action: &str) -> bool {
        if action.is_empty() {
            return false;
        }
        self.host
            .borrow()
            .as_ref()
            .is_some_and(|host| host.waits(app, action))
    }

    fn published_handlers(
        &self,
        app: &str,
        handlers: &tilolang_tilo::runtime::host_work::JobHandlers,
    ) -> Result<serde_json::Value, String> {
        if handlers.done.is_none() && handlers.progress.is_none() {
            return Ok(serde_json::Value::Null);
        }
        let host = self.host.borrow();
        let host = host
            .as_ref()
            .ok_or_else(|| "the app has not started yet".to_owned())?;
        let published = |handler: Option<&serde_json::Value>| {
            handler
                .map(|handler| host.published_handler(app, handler))
                .transpose()
        };
        Ok(serde_json::json!({
            "done": published(handlers.done.as_ref())?,
            "progress": published(handlers.progress.as_ref())?,
        }))
    }

    /// Register the engines that keep what they make in this app's content store: each holds
    /// the store this instance was handed, so a job it runs keeps its file there as it ends.
    #[cfg(feature = "app-launch")]
    fn register_content_engines(&self) {
        let Ok(store) = self.store() else {
            // A window the session handed no store keeps nothing: the engines that would keep
            // what they make are not registered, rather than keeping it where nothing reads it.
            return;
        };
        #[cfg(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64")))]
        crate::print_centre_engine::register(store);
        crate::photos_engine::register(store, self.previews(), self.chooser.clone());
        // A terminal's pictures and transcripts are kept in this app's store, as its window's
        // own content; what wakes the window when the grid changed is the toolbox's, set when
        // the session is handed to it.
        tilo_terminal::ops::configure(store.clone(), None);
    }
}

impl Platform for HostPlatform {
    fn load_refused(&self) -> Option<String> {
        self.refused.borrow().clone()
    }

    /// The latest later build when there is one that loads, else the package the instance was
    /// started with.
    fn load(&self, host: &Host) -> u64 {
        // A package this instance needs did not load the first time: it stays refused, and the
        // turn that saw the reason ends it.
        if self.refused.borrow().is_some() {
            return 0;
        }
        *self.host.borrow_mut() = Some(host.handle());
        // The platform's packages are descriptions the bundle's `use`s name: loaded before the
        // bundle, whose types read them.
        self.platform
            .borrow_mut()
            .load(host, &self.bundle.meta.uses, &self.root_wake);
        // The packages the device's providers publish for this app are descriptions too: the
        // bundle was compiled against them, and an action reference its code makes to one reads
        // here as any package's does, then goes out as a child call at the address the provider
        // answers.
        if let Err(refused) = self.load_provided(host) {
            // A package this instance needs did not load: refuse the instance rather than show a
            // window that waits on it for ever. Its turn ends it, and the reason is said there.
            *self.refused.borrow_mut() = Some(refused);
            return 0;
        }
        // Playback is a bundled library. Its sessions are items in the calling
        // app's document, even on devices that also install the package.
        // Run its actions under the caller's authority on those same items.
        let installed = |app: &str| app != PLAYBACK_APP && self.installed.contains_key(app);
        if let Some(update) = self.builds().and_then(|builds| builds.latest()) {
            match host.load_bundle_using(&update.bundle, installed) {
                Ok(_) => {
                    // The app's preferences are the settings service's record: followed where
                    // the settings publish them, read as the app declared them until then.
                    self.platform.borrow_mut().load_prefs(
                        host,
                        &update.bundle.meta,
                        &self.root_wake,
                    );
                    return update.generation;
                }
                Err(error) => {
                    tracing::error!(app = update.bundle.meta.app, %error, "the later build did not load");
                }
            }
        }
        if let Err(error) = host.load_bundle_using(&self.bundle, installed) {
            tracing::error!(app = self.bundle.meta.app, %error, "the package did not load");
        }
        self.platform
            .borrow_mut()
            .load_prefs(host, &self.bundle.meta, &self.root_wake);
        0
    }

    fn builds(&self) -> Option<Arc<LaterBuilds>> {
        self.builds.borrow().clone()
    }

    /// The code of this moment from the vault item `reference` names: followed from where the
    /// session publishes the item's reading, computed where the seed is. Nothing is written down,
    /// and the reading wakes the window so the view draws the new code.
    fn vault_code(&self, reference: &str) -> Option<tilolang_tilo::runtime::host_work::VaultCode> {
        let mut vaults = self.vaults.borrow_mut();
        if !vaults.contains_key(reference) {
            let item =
                match collaboration::SessionResource::follow(reference, self.root_wake.clone()) {
                    Ok(item) => item,
                    Err(error) => {
                        tracing::debug!(%reference, %error, "the vault item is not followed");
                        return None;
                    }
                };
            vaults.insert(
                reference.to_owned(),
                VaultWatch {
                    item,
                    reading: None,
                },
            );
        }
        let watch = vaults.get_mut(reference)?;
        if let Some(collaboration::PublishedReading::Reading(text)) = watch.item.latest()
            && let Some(code) = vault_reading(&text)
        {
            watch.reading = Some(code);
        }
        watch.reading.clone()
    }

    /// Receivers decide each change against the surface of the build that runs now.
    fn surface_changed(&self, app: &str, bundle: &Bundle) {
        match bundle.surface() {
            Ok(surface) => collab_types::app_surface::register_package(app, &surface),
            // The surface registered before stays: receivers keep deciding against it.
            Err(error) => tracing::error!(app, %error, "the later build's surface is unusable"),
        }
    }

    fn locale(&self) -> Option<&dyn Locale> {
        Some(self)
    }

    /// A size, a size of a whole or a rate as the window reads it, in the units chosen: the
    /// window's language, so it reads in the language its words do, over the person's number
    /// style. The toolkit's one formatter draws all of them.
    fn quantity(&self, quantity: tilo_formats::Quantity) -> String {
        tilo_formats::quantity(
            quantity,
            self.formats.get(),
            &self.phrases.locale(),
            self.phrases.as_ref(),
        )
    }

    fn phrase(&self, id: &str, args: &[(String, String)]) -> String {
        self.phrases.say(id, args)
    }

    fn now(&self) -> String {
        tilolang_tilo::instance::wall_now()
    }

    fn moment(&self) -> tilolang_tilo::instance::Zoned {
        // The person's zone, where the session named one: every instance on this thread reads
        // their dates and clocks in it, whatever zone the device itself is in.
        self.person_moment()
    }

    /// The person's zone as its IANA name: the one the session named, else this device's. What a
    /// repeating item keeps its wall time of day in across a change of clocks.
    fn zone_name(&self) -> Option<String> {
        self.formats
            .zone()
            .and_then(|zone| zone.name())
            .or_else(tilo_local_time::local_zone_name)
    }

    fn web(
        &self,
        request: &tilolang_tilo::runtime::run::WebRequest,
    ) -> tilolang_tilo::runtime::web::WebReply {
        crate::web::fetch(request)
    }

    fn read_content(&self, hash: &str) -> Option<Vec<u8>> {
        crate::files::read(self.store().ok()?, hash)
    }

    fn read_content_range(&self, hash: &str, from: u64, length: u64) -> Option<Vec<u8>> {
        crate::files::read_range(self.store().ok()?, hash, from, length)
    }
    /// The device's PDF engine: the one reader crate over the one PDF engine, answering every
    /// `pdf.*` call from the bytes the runtime read out of the content store.
    fn pdf(&self) -> Option<std::rc::Rc<dyn tilolang_tilo::runtime::pdf::PdfHost>> {
        Some(crate::pdf::Engine::host())
    }

    /// The device's drawing engine: `tilo-canvas-engine` over the artwork's records, answering
    /// every `canvas.*` call from the text and picture bytes the runtime read.
    fn canvas(&self) -> Option<std::rc::Rc<dyn tilolang_tilo::runtime::canvas::CanvasHost>> {
        Some(crate::canvas::Engine::host())
    }

    /// The engines this process links. The Passwords engine keeps what it makes in the app's
    /// content store, which this instance holds, so it is answered here; every other app's asks go
    /// to the registry ([`crate::engines::register_all`]), the content engines among them.
    #[cfg(feature = "app-launch")]
    fn engine_call(
        &self,
        app: &str,
        op: &str,
        input: &str,
        caller: tilolang_engine::Caller,
    ) -> Result<String, String> {
        // The host the session handed this instance answers first, when it handed one: a test's
        // real engine stands for the device's own.
        if let Some(engine) = &self.engine {
            return engine.call(app, op, input);
        }
        // The app whose engine answers, which for a device's development build is the app it is a
        // build of: its engine is the app's own, and the id it runs under is the build's.
        let engine_app = tilo_app_id::build_of(app);
        // The engines this process opens from its runtime bundle rather than linking: an app's
        // typesetting, its document checks, its text merges, and the ones that follow them.
        if crate::loaded_engines::answers(engine_app) {
            return crate::loaded_engines::call(self, engine_app, op, input);
        }
        #[cfg(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64")))]
        {
            if engine_app == passwords_engine::APP {
                let device = EngineContent(self);
                if let Some(answer) = crate::passwords_vault::call(&device, op, input) {
                    return answer;
                }
                return passwords_engine::call(&device, engine_app, op, input);
            }
        }
        crate::engines::register_all();
        self.register_content_engines();
        // A synchronous read belongs to this instance's workspace. It carries
        // no delegated invocation, so the device admits it as the app itself.
        let answer = tilo_action_line::continues(&self.workspace, None, || {
            tilolang_engine::answer_as(engine_app, op, input, caller)
        })?;
        if engine_app == tilo_terminal::ops::APP && op == "open" {
            let opened: serde_json::Value =
                serde_json::from_str(&answer).map_err(|error| error.to_string())?;
            if let Some(id) = opened.get("shell").and_then(serde_json::Value::as_str)
                && let Some(live) = tilo_terminal::live::get(id)
            {
                let session = tilo_terminal::toolkit::LiveSession::new(Arc::clone(&live));
                live.set_wake(Arc::clone(&self.wake));
                self.terminals.borrow_mut().opened.insert(
                    id.to_owned(),
                    (session, tilo_app_window::terminal::Publisher::default()),
                );
            }
        }
        Ok(answer)
    }

    /// A job, started where its op runs: the device's shared engine host, or this process for
    /// work that needs what the app's own process holds. The call it runs for is its caller, and
    /// its engine answers `admitted`, the run asking as the device admitted it.
    ///
    /// A job whose work is the app's own action (`handlers.step`) runs here, in batches.
    #[cfg(feature = "app-launch")]
    fn engine_start(
        &self,
        app: &str,
        op: &str,
        input: &str,
        handlers: &tilolang_tilo::runtime::host_work::JobHandlers,
        admitted: tilolang_engine::Caller,
    ) -> Result<String, String> {
        if let Some(engine) = &self.engine {
            return engine.start_as(app, op, input, handlers, admitted);
        }
        let step = handlers.step.is_some();
        let loaded = crate::loaded_engines::answers(app);
        if !loaded {
            crate::engines::register_all();
            self.register_content_engines();
        }
        let served = SERVING.with(|served| served.borrow().clone());
        let invocation = served
            .as_ref()
            .map(|served| served.invocation.to_string())
            .unwrap_or_default();
        // A run of an action that waits on its job answers the invocation itself once the job
        // ended: the job's record says so, so the device's end of it does not answer for it.
        let waited = served
            .as_ref()
            .is_some_and(|served| self.waits(app, &served.action));
        let by = served
            .as_ref()
            .and_then(|served| served.person.clone())
            .unwrap_or_else(|| self.person.clone());
        // A job the device records answers the call that started it: the app leaves that call
        // open, and the device ends it with the job's `done:` action's outcome. A run that waits
        // on its job answers the invocation itself instead, once the job ended.
        let answered = served
            .as_ref()
            .filter(|_| !waited && crate::engines::recorded())
            .map(|served| served.invocation);
        // Opening a window runs locally. There is no broker invocation to own
        // its callbacks, so follow the same job record in this instance.
        let local = served.is_none()
            && crate::engines::recorded()
            && (handlers.done.is_some() || handlers.progress.is_some());
        let mut published = self.published_handlers(app, handlers)?;
        if waited {
            if !published.is_object() {
                published = serde_json::json!({});
            }
            if let Some(fields) = published.as_object_mut() {
                fields.insert(
                    runtime_portal::process_link::JOB_WAITED.to_owned(),
                    serde_json::Value::Bool(true),
                );
            }
        }
        let caller = crate::engines::Caller {
            app,
            workspace: &self.workspace,
            invocation: &invocation,
            by: &by,
            handlers: &published,
            admitted,
        };
        let answer = if step {
            match crate::engines::record_here(&caller, op) {
                Some(recorded) => {
                    let recorded = recorded?;
                    let path = recorded.path().to_owned();
                    self.step_jobs.borrow_mut().insert(path.clone(), recorded);
                    Ok(path)
                }
                None => Ok(format!("job-{}", uuid::Uuid::new_v4().simple())),
            }
        } else if loaded {
            crate::engines::start_loaded(&caller, op, input, |job, moved| {
                crate::loaded_engines::start(self.store()?, app, job, op, input, moved)
            })
        } else {
            crate::engines::start(&caller, op, input)
        };
        if let Ok(path) = &answer {
            if let Some(invocation) = answered {
                answered_by_job(invocation);
            } else if local {
                self.window_jobs.keep(path, &by, handlers);
            }
        }
        answer
    }

    #[cfg(feature = "app-launch")]
    fn engine_stream(
        &self,
        app: &str,
        op: &str,
        input: &str,
        push: Arc<dyn tilolang_engine::Push>,
    ) -> Result<String, String> {
        if let Some(engine) = &self.engine {
            return engine.stream(app, op, input, push);
        }
        let frames = Arc::new(StreamFrames {
            push,
            wake: self.waker(),
        });
        if crate::loaded_engines::answers(app) {
            let answer = crate::loaded_engines::stream(self, app, op, input, &frames_of(&frames))?;
            // Kept for the process's life, as the engine's own job table is: the thread the
            // engine started may hand one last frame after the app stops showing it.
            streams()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(answer.clone(), Arc::clone(&frames));
            return Ok(answer);
        }
        self.register_content_engines();
        tilolang_engine::stream(app, op, input, frames)
    }

    /// A check the project's host approved, for the invocation the broker is serving on this
    /// thread, as the device's work for that invocation, through the one dispatch; its record is
    /// the device's, as every job's is.
    fn approved_check(&self, app: &str, check_id: &str) -> Result<String, String> {
        let served = SERVING.with(|served| served.borrow().clone());
        let invocation = served
            .as_ref()
            .map(|served| served.invocation.to_string())
            .unwrap_or_default();
        let by = served
            .as_ref()
            .and_then(|served| served.person.clone())
            .unwrap_or_else(|| self.person.clone());
        self.checks.start(
            served
                .as_ref()
                .map(|served| crate::approved_checks::Served {
                    invocation: served.invocation,
                    action: &served.action,
                }),
            check_id,
            || {
                crate::engines::record_here(
                    &crate::engines::Caller {
                        app,
                        workspace: &self.workspace,
                        invocation: &invocation,
                        by: &by,
                        handlers: &serde_json::Value::Null,
                        admitted: tilolang_engine::Caller::Unknown,
                    },
                    "check",
                )
            },
        )
    }

    #[cfg(not(feature = "app-launch"))]
    fn engine_job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
        if let Some(engine) = &self.engine {
            return engine.job(job);
        }
        Ok(self.checks.status(job).map_or_else(
            || crate::engines::job(job),
            |said| tilolang_engine::record_of(job, &said),
        ))
    }

    #[cfg(not(feature = "app-launch"))]
    fn engine_cancel(&self, job: &str) -> bool {
        if let Some(engine) = &self.engine {
            return engine.cancel(job);
        }
        self.checks.cancel(job) || crate::engines::cancel(job)
    }

    /// The job's record as it was last read from the device's records, or a check's as the
    /// project's host says it stands.
    #[cfg(feature = "app-launch")]
    fn engine_job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
        if let Some(engine) = &self.engine {
            return engine.job(job);
        }
        if let Some(said) = self.checks.status(job) {
            return Ok(tilolang_engine::record_of(job, &said));
        }
        if let Some(record) = crate::engines::job(job) {
            return Ok(Some(record));
        }
        // A stream a loaded engine runs keeps no record: its engine says how it stands.
        match crate::loaded_engines::status(self, job) {
            Some(said) => Ok(tilolang_engine::record_of(job, &said?)),
            None => Ok(None),
        }
    }

    #[cfg(feature = "app-launch")]
    fn engine_cancel(&self, job: &str) -> bool {
        if let Some(engine) = &self.engine {
            return engine.cancel(job);
        }
        if self.checks.cancel(job) {
            return true;
        }
        if let Some(cancelled) = crate::loaded_engines::cancel(self, job) {
            return cancelled;
        }
        // A stream's last frame goes with its job: the window shows the session closed, not a
        // frozen screen.
        ui_core::live_pictures::forget(job);
        crate::engines::cancel(job)
    }

    #[cfg(feature = "app-launch")]
    fn moved(&self, path: &str, record: &serde_json::Value) {
        crate::engines::read_record(path, record);
        let state = record["state"]
            .as_str()
            .and_then(tilolang_engine::State::from_word)
            .unwrap_or(tilolang_engine::State::Running);
        let detail = record.get("detail").cloned().unwrap_or_default();
        let mut jobs = self.step_jobs.borrow_mut();
        if let Some(recorded) = jobs.get(path) {
            recorded.moved(state, &detail);
        }
        if state.ended() {
            jobs.remove(path);
        }
    }

    fn choose_files(
        &self,
        request: &tilolang_tilo::runtime::blob::FileRequest,
    ) -> Result<Vec<tilolang_tilo::runtime::blob::FileValue>, String> {
        // The person is asked whether or not this session handed the app a store, and the file
        // they choose is kept in the device's store, which is the only one.
        let Some(chooser) = self.chooser.as_deref() else {
            return Err(self.no_chooser.clone());
        };
        crate::files::choose(self.store()?, chooser, request)
    }

    fn choose_folder(
        &self,
        request: &tilolang_tilo::runtime::blob::FileRequest,
    ) -> Result<Option<String>, String> {
        let Some(chooser) = self.chooser.as_deref() else {
            return Err(self.no_chooser.clone());
        };
        crate::files::choose_folder(chooser, request)
    }

    fn save_file(
        &self,
        request: &tilolang_tilo::runtime::blob::SaveRequest,
        content: &[u8],
    ) -> Result<tilolang_tilo::runtime::blob::Saved, String> {
        let Some(chooser) = self.chooser.as_deref() else {
            return Err(self.no_chooser.clone());
        };
        crate::files::save(chooser, request, content)
    }

    fn write_back_file(
        &self,
        file: &tilolang_tilo::runtime::blob::FileValue,
        reference: &str,
        content: &[u8],
    ) -> Result<(), String> {
        let Some(chooser) = self.chooser.as_deref() else {
            return Err(self.no_chooser.clone());
        };
        crate::files::write_back(chooser, file, reference, content)
    }

    fn keep_content(
        &self,
        name: &str,
        media: &str,
        bytes: &[u8],
    ) -> Result<tilolang_tilo::runtime::blob::FileValue, String> {
        crate::files::keep(self.store()?, name, media, bytes)
    }

    /// `File.thumbnail(size)`: a preview no larger than `size` pixels a side, from the device's
    /// shared cache; `None` for a file that has no preview.
    fn thumbnail(
        &self,
        file: &tilolang_tilo::runtime::blob::FileValue,
        size: u32,
    ) -> Result<Option<tilolang_tilo::runtime::blob::FileValue>, String> {
        let Some(thumbnails) = self.previews() else {
            return Err("this host keeps no previews".to_owned());
        };
        crate::files::thumbnail(self.store()?, &thumbnails, file, size)
    }

    /// `File.preview(path, size)`: a preview of the device file at `path`, no larger than `size`
    /// pixels a side, from the same cache; `None` for a file that has no preview.
    fn preview_file(
        &self,
        path: &str,
        size: u32,
    ) -> Result<Option<tilolang_tilo::runtime::blob::FileValue>, String> {
        let Some(shared) = self.thumbnails.as_ref() else {
            return Err("this host keeps no previews".to_owned());
        };
        let thumbnails = shared.get_or_init(|| {
            Arc::new(
                thumbnail::ThumbnailService::open_default(1)
                    .unwrap_or_else(|_| thumbnail::ThumbnailService::ephemeral(1)),
            )
        });
        crate::files::preview(self.store()?, thumbnails, std::path::Path::new(path), size)
    }

    /// `clipboard.copy` and `clipboard.copy_image`: the person's copy, offered on the selection
    /// the session holds, as any app's copy is.
    fn copy_clipboard(&self, mime: &str, bytes: &[u8]) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|clipboard| clipboard.copy(mime, bytes))
    }

    /// `clipboard.copy_secret`: a secret copy on the session's selection, marked so histories and
    /// device sync do not keep it, and taken off again once it has done its job.
    fn copy_secret_clipboard(&self, text: &str, clear_after: std::time::Duration) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|clipboard| clipboard.copy_secret(text, clear_after))
    }

    /// `clipboard.paste` and `clipboard.paste_image`: what the person's selection holds.
    fn paste_clipboard(&self, types: &[&str]) -> Option<(String, Vec<u8>)> {
        self.clipboard
            .as_ref()
            .and_then(|clipboard| clipboard.paste(types))
    }

    /// `File.list`: a folder the person chose for the app, through their chooser, which opens it
    /// only while their grant stands.
    fn list_files(&self, path: &str) -> Result<Vec<tilolang_tilo::runtime::files::Entry>, String> {
        crate::files::list(self.chosen_files()?, path)
    }

    fn stat_file(
        &self,
        path: &str,
    ) -> Result<Option<tilolang_tilo::runtime::files::Entry>, String> {
        crate::files::stat(self.chosen_files()?, path)
    }

    fn read_file_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        crate::files::read_bytes(self.chosen_files()?, path)
    }

    fn read_file_prefix(&self, path: &str, limit: u64) -> Result<Vec<u8>, String> {
        crate::files::read_prefix(self.chosen_files()?, path, limit)
    }

    /// `File.watch`: a folder the person chose for the app, through their chooser, which opens it
    /// only while their grant stands. The watch is then the platform's on the folder itself.
    fn watch_folder(&self, path: &str, run: &str) -> Result<String, String> {
        // A path the chooser never answered is refused here, as `File.list` refuses it: watching
        // is a way of reading what changes in the folder.
        crate::files::stat(self.chosen_files()?, path)?;
        self.watches.watch(path, run, &self.person)
    }

    fn unwatch_folder(&self, token: &str) {
        self.watches.unwatch(token);
    }

    fn make_folder(&self, path: &str) -> Result<tilolang_tilo::runtime::files::Entry, String> {
        crate::files::mkdir(path)
    }

    fn compress_files(&self, paths: &[String], to: &str) -> Result<i64, String> {
        crate::files::compress(paths, to)
    }

    /// `tool.document_apps`: the shell's own decision, by the file's first bytes and its name.
    fn document_apps(
        &self,
        path: &str,
    ) -> Result<Vec<tilolang_tilo::runtime::files::DocumentApp>, String> {
        let Some(tools) = self.tools.as_deref() else {
            return Err("the shell is not answering which app opens a file".to_owned());
        };
        tools.list_document_apps(path).map(|apps| {
            apps.into_iter()
                .map(|app| tilolang_tilo::runtime::files::DocumentApp {
                    id: app.id,
                    name: app.name,
                    is_default: app.is_default,
                    icon: app.icon.unwrap_or_default(),
                })
                .collect()
        })
    }

    fn open_with_app(&self, path: &str, app: &str) -> Result<(), String> {
        let Some(tools) = self.tools.as_deref() else {
            return Err("the shell is not answering which app opens a file".to_owned());
        };
        tools.open_document(path, Some(app))
    }

    fn open_terminal_at(&self, folder: &str) -> Result<(), String> {
        let Some(tools) = self.tools.as_deref() else {
            return Err("the shell is not answering which app opens a file".to_owned());
        };
        tools
            .ask(runtime_interface::tools::ToolIntent::Terminal {
                directory: Some(folder.to_owned()),
            })
            .map(drop)
    }

    /// `tool.open_link`: the shell opens the address with the app that opens links of its
    /// scheme, as a person pressing a link does.
    fn open_link(&self, url: &str) -> Result<(), String> {
        let Some(tools) = self.tools.as_deref() else {
            return Err("the shell is not answering which app opens a link".to_owned());
        };
        tools.open_link(url)
    }

    /// What the shell opened this app with: the launcher hands it the tool context it was
    /// started for (`TILO_TOOL_CONTEXT`), and an app opened on its own has none.
    fn launch_context(&self) -> String {
        const MAX_BYTES: usize = 16 * 1024;
        let Ok(context) = std::env::var(runtime_interface::tools::TOOL_CONTEXT_ENV) else {
            return String::new();
        };
        if context.len() > MAX_BYTES {
            return String::new();
        }
        match serde_json::from_str::<serde_json::Value>(&context) {
            Ok(_) => context,
            Err(error) => {
                tracing::warn!(%error, "the tool context the app was started with is not JSON");
                String::new()
            }
        }
    }

    fn open_container_shell(&self, container: &str, engine: &str) -> Result<(), String> {
        let Some(tools) = self.tools.as_deref() else {
            return Err("the shell is not answering a terminal".to_owned());
        };
        let engine = match engine {
            "distrobox" => runtime_interface::tools::ContainerEngine::Distrobox,
            "podman" => runtime_interface::tools::ContainerEngine::Podman,
            other => return Err(format!("no `{other}` runs a container shell")),
        };
        tools
            .ask(runtime_interface::tools::ToolIntent::ContainerShell {
                container: container.to_owned(),
                engine,
            })
            .map(drop)
    }

    fn extract_file(&self, from: &str, to: &str) -> Result<i64, String> {
        crate::files::extract(from, to)
    }

    fn write_file(
        &self,
        path: &str,
        bytes: &[u8],
    ) -> Result<tilolang_tilo::runtime::files::Entry, String> {
        crate::files::write(self.chosen_files()?, path, bytes)
    }

    fn rename_file(
        &self,
        path: &str,
        name: &str,
    ) -> Result<tilolang_tilo::runtime::files::Entry, String> {
        crate::files::rename(path, name)
    }

    fn move_file(
        &self,
        path: &str,
        folder: &str,
    ) -> Result<tilolang_tilo::runtime::files::Entry, String> {
        crate::files::move_entry(path, folder)
    }

    fn copy_file(
        &self,
        path: &str,
        folder: &str,
    ) -> Result<tilolang_tilo::runtime::files::Entry, String> {
        crate::files::copy(path, folder)
    }

    fn copy_file_to(
        &self,
        path: &str,
        to: &str,
    ) -> Result<tilolang_tilo::runtime::files::Entry, String> {
        crate::files::copy_to(path, to)
    }

    fn remove_file(&self, path: &str) -> Result<bool, String> {
        crate::files::remove(path)
    }

    fn trash_file(&self, path: &str) -> Result<tilolang_tilo::runtime::files::TrashEntry, String> {
        crate::files::trash(path)
    }

    fn trash_entries(&self) -> Result<Vec<tilolang_tilo::runtime::files::TrashEntry>, String> {
        crate::files::trash_entries()
    }

    fn restore_file(&self, name: &str) -> Result<tilolang_tilo::runtime::files::Entry, String> {
        crate::files::restore(name)
    }

    /// `File.open`: the shell answers which app opens the file's kind and starts it. A file an
    /// action holds is read here first, since the decision is made from its bytes and its name;
    /// the session then opens it as content the app that opens it reads, never as a path this
    /// sandbox has not.
    fn open_file(
        &self,
        file: &tilolang_tilo::runtime::files::FileTarget<'_>,
    ) -> Result<(), String> {
        let Some(tools) = self.tools.as_deref() else {
            return Err("the shell is not answering which app opens a file".to_owned());
        };
        match file {
            tilolang_tilo::runtime::files::FileTarget::Path(path) => {
                tools.open_document(path, None)
            }
            tilolang_tilo::runtime::files::FileTarget::Content { name, hash } => {
                let bytes = self
                    .read_content(hash)
                    .ok_or_else(|| format!("the content of `{name}` is not on this device"))?;
                let apps = |kind: &str| tools.list_document_apps(kind);
                let app = runtime_interface::tools::document_app_for_with(&bytes, name, &apps)?;
                let Some(app) = app else {
                    return Err(format!("nothing on this computer opens `{name}`"));
                };
                tools.open_content(name, hash, &app.id)
            }
        }
    }

    fn waker(&self) -> Waker {
        Arc::clone(&self.wake)
    }

    fn publish(&self, host: &Host) -> Option<Box<dyn Publication>> {
        // A window's instance offers to bring its window forward; one that shows nothing has none
        // to bring. Either reads what its window shows, as every app's window does: one that
        // shows nothing reads what a window of it would, so looking at an app needs nothing of
        // it opened first.
        let mut window = Vec::new();
        if self.shows == Shows::View {
            window.push(collab_types::app_actions::activate_spec());
        }
        window.push(collab_types::app_actions::outline_spec());
        // A call that shows nothing has no view to bound what it holds: it publishes the app's
        // resources, which is what a caller names when it calls.
        let everything = self.shows == Shows::Nothing;
        let provided = self.provided_for();
        let surface = Rc::new(Surface::new(
            &self.bundle.meta.app,
            window,
            everything,
            &provided,
            host,
        ));
        *self.surface.borrow_mut() = Some(Rc::clone(&surface));
        Some(Box::new(Held(surface)))
    }
}

impl HostPlatform {
    /// What the device's providers publish for this app: the packages its own code calls by
    /// address, and no other app's.
    fn provided_for(&self) -> Vec<tilo_actions::remote::ProvidedPackage> {
        self.provided
            .iter()
            .filter(|package| {
                package.app == self.bundle.meta.app
                    || self.bundle.meta.uses.contains(&package.app)
                    || self
                        .bundle
                        .imports
                        .iter()
                        .any(|import| import.meta.app == package.app)
            })
            .cloned()
            .collect()
    }

    /// Load each package the device's providers publish for this app into its runtime: the
    /// description its code was compiled against, so the actions it names resolve here, as a
    /// platform package's do, and their calls go to the provider that answers them. A package the
    /// platform already declared for the app's `use`s is left as it is: a package reaches the
    /// runtime once, whichever path names it.
    ///
    /// # Errors
    /// The package does not load, with the app and why: what refuses the window rather than
    /// leaving it waiting on an action that can never resolve.
    fn load_provided(&self, host: &Host) -> Result<(), String> {
        for package in self.provided_for() {
            if host.runtime().holds_app(&package.app) {
                continue;
            }
            let (meta, _) = tilolang_tilo::catalogue::provided(&package);
            host.runtime().load_foreign(meta).map_err(|error| {
                format!(
                    "the package `{}` the device's providers publish did not load: {error}",
                    package.app
                )
            })?;
        }
        Ok(())
    }
}

/// What an instance is handed beside its store: the device's services the session opened for it,
/// and, for a test, the lane its presence travels on in place of the daemon's line.
#[derive(Default)]
pub struct Kept {
    /// The device content store of the app in its workspace, when the session opened one for
    /// this instance: the files a person chooses and the pictures its resources hold are kept
    /// there, outliving the window.
    pub content: Option<tilo_content::ContentStore>,
    /// The person's chooser, when the session opened one for this instance.
    pub chooser: Option<std::sync::Arc<dyn tilo_dialogs::FilePicker>>,
    /// The person's clipboard, when the session opened one for this instance.
    pub clipboard: Option<std::sync::Arc<tilo_clipboard::service::Connected>>,
    /// The device's preview cache, shared with every instance of this host and opened the first
    /// time one is asked for.
    pub thumbnails: Option<std::sync::Arc<std::sync::OnceLock<Arc<thumbnail::ThumbnailService>>>>,
    /// The session's tools service, over the connection it made for this instance: what
    /// `File.open` asks which app opens a file and starts it.
    pub tools: Option<std::sync::Arc<runtime_interface::tools::Service>>,
    /// The device's engine work for this instance, when its host hands one instead of the
    /// process's own linked and loaded engines: what every `engine.*` call reaches first. A test
    /// hands the real engine here; a session hands none.
    pub engine: Option<std::sync::Arc<dyn tilolang_runtime::host_work::EngineHost>>,
    /// The lane the instance says its person's presence on and hears the workspace's, when its
    /// embedder hands one instead of the process's daemon line: a test that plays the device's
    /// live presence for the windows it runs.
    pub presence: Option<std::rc::Rc<dyn crate::presence::Line>>,
}

/// What the actions of the rows a window shows answered, by resource and action: a window asks
/// about every action of every row it shows, and the rows it shows move as it scrolls.
#[derive(Default)]
struct Answers {
    /// The answer to each question, by the resource and then the action it was asked of: a
    /// question is looked up by the names it is asked with, building no key.
    said: std::collections::HashMap<String, std::collections::HashMap<String, Answered>>,
    /// How many answers [`Self::said`] keeps, over every resource.
    kept: usize,
    /// Whether the app says anything of an action per target, by app and published action: an
    /// action whose app declares no presentation, no `applies` and no requirement is offered as
    /// it is published on every row, so no row asks about it.
    decides: std::collections::HashMap<String, std::collections::HashMap<String, bool>>,
    /// The loaded packages the answers were read over: a package that loads is answered again.
    packages: Vec<tilolang_tilo::runtime::PackageId>,
}

/// What one action of one published resource answered, and what reading it read.
struct Answered {
    /// The last update through which the answer's reads were checked ([`Publications::moved`]).
    at: u64,
    /// What the app says of the action on the resource: what it is called there, the icon beside
    /// it and whether it can run; `None` for an action whose app says nothing its target
    /// decides, which is offered as it is published.
    said: Option<tilolang_tilo::host::Offered>,
    /// The fields reading the answer read; `None` for an answer that read beyond the workspace
    /// (the clock, the window's space, the person's view state), which moves without it moving.
    reads: Option<Vec<(String, String)>>,
}

/// A row that shows what an app says of an action on it: what it is called there, the icon
/// beside it and whether it can run. The window's catalogue and the action directory carry the
/// same answer, so both are shown it the same way.
trait Offers {
    fn offers(&mut self, offered: &tilolang_tilo::host::Offered);
}

impl Offers for ActionDescriptor {
    fn offers(&mut self, offered: &tilolang_tilo::host::Offered) {
        if let Some(label) = &offered.label {
            self.action_label.clone_from(label);
        }
        if let Some(icon) = &offered.icon {
            self.icon = Some(icon.clone());
        }
        if let Some(availability) = &offered.availability {
            self.contract.availability = availability.clone();
        }
    }
}

/// How many answers a window's rows keep: a person scrolling a list of ten thousand asks about
/// the rows they reach, so keeping every answer of every row would grow with the workspace.
/// Past this, the answers of rows the window no longer shows go, and the window's own stay: a
/// person going back to a place they just left finds its rows answered.
const ANSWERS_KEPT: usize = 8_192;

impl Answers {
    /// What the action `action` offers on `resource`, as `host` says it now, with the
    /// publications where `at` says: an answer read earlier stands while nothing it read moved
    /// ([`Self::forget`]). An action its app says nothing of per target is answered at once,
    /// keeping nothing.
    fn answer(
        &mut self,
        host: &Host,
        at: u64,
        resource: &str,
        action: &str,
    ) -> Option<tilolang_tilo::host::Offered> {
        if !self.decides(host, resource, action) {
            return None;
        }
        if let Some(answered) = self
            .said
            .get(resource)
            .and_then(|actions| actions.get(action))
        {
            return answered.said.clone();
        }
        let (said, reads) = match host.offered_reading(resource, action) {
            Some((offered, reading)) => (Some(offered), (!reading.beyond).then_some(reading.reads)),
            None => (None, Some(Vec::new())),
        };
        // A caller asking past what the window shows (the directory) starts the answers over
        // once they are full: the window's own make room before it asks ([`Self::make_room`]).
        if self.kept >= ANSWERS_KEPT {
            self.said.clear();
            self.kept = 0;
        }
        let held = self.said.entry(resource.to_owned()).or_default().insert(
            action.to_owned(),
            Answered {
                at,
                said: said.clone(),
                reads,
            },
        );
        if held.is_none() {
            self.kept = self.kept.saturating_add(1);
        }
        said
    }

    /// Whether the app of `resource` says anything of `action` per target: what it is called
    /// there, whether it applies, or what it requires. Read once per action of each package
    /// loaded.
    fn decides(&mut self, host: &Host, resource: &str, action: &str) -> bool {
        let Some(app) = tilolang_tilo::publish::app_of(resource) else {
            return true;
        };
        if let Some(decides) = self
            .decides
            .get(app)
            .and_then(|actions| actions.get(action))
        {
            return *decides;
        }
        let decides = host.decides_per_target(app, action);
        self.decides
            .entry(app.to_owned())
            .or_default()
            .insert(action.to_owned(), decides);
        decides
    }

    /// Room for the answers of the rows the window shows now, `shown`: past [`ANSWERS_KEPT`],
    /// the answers of every other row go, and every answer when the window's own fill it.
    fn make_room(&mut self, shown: &std::collections::BTreeSet<String>) {
        if self.kept < ANSWERS_KEPT {
            return;
        }
        self.said.retain(|resource, _| shown.contains(resource));
        self.kept = self.said.values().map(std::collections::HashMap::len).sum();
        if self.kept >= ANSWERS_KEPT {
            self.said.clear();
            self.kept = 0;
        }
    }

    /// Forget what a change reached since an answer was read ([`Publications::changed_since`]),
    /// and every answer when the packages loaded changed: an answer read nothing but the
    /// workspace, so it stands until a field it read moves. Whether a change reached one, which
    /// is what a surface offering the actions must read again.
    fn forget(
        &mut self,
        publications: &Publications,
        packages: &[tilolang_tilo::runtime::PackageId],
    ) -> bool {
        if packages != self.packages.as_slice() {
            self.packages = packages.to_vec();
            self.said.clear();
            self.kept = 0;
            self.decides.clear();
            return true;
        }
        let mut since: std::collections::HashMap<u64, Option<Moved>> =
            std::collections::HashMap::new();
        let mut moved = false;
        let mut kept = 0;
        let now = publications.moved();
        self.said.retain(|_, actions| {
            actions.retain(|_, answered| {
                let Some(reads) = &answered.reads else {
                    return false;
                };
                if answered.at == now {
                    return true;
                }
                let reached_now = since
                    .entry(answered.at)
                    .or_insert_with(|| publications.changed_since(answered.at))
                    .as_ref()
                    .is_none_or(|moved| reads.iter().any(|read| moved.reaches(read)));
                moved |= reached_now;
                // Every intervening change was checked. On the next batch only the
                // new changes can invalidate an answer that survived this one.
                if !reached_now {
                    answered.at = now;
                }
                !reached_now
            });
            kept = actions.len().saturating_add(kept);
            !actions.is_empty()
        });
        self.kept = kept;
        moved
    }
}

/// What the system's media controls were last told this instance plays: told nothing, told it
/// plays nothing, or told what it plays.
#[derive(Default)]
enum MediaSaid {
    /// The controls have not been told yet.
    #[default]
    Untold,
    /// The controls were told the instance plays nothing.
    Nothing,
    /// The controls were told what the instance plays.
    Playing(runtime_portal::process_link::MediaView),
}

/// The correlations a window's catalogue asks carry: apart from the shell page's own, which
/// counts from one in the same instance, so each answer reaches the ask it answers.
const CATALOGUE_CORRELATION_BASE: u64 = 1 << 62;

/// How long a window waits on an answer before asking again: a catalogue that does not answer
/// (a connection that went away mid-ask) costs a control its statement for no longer than this.
const CATALOGUE_ANSWER_PATIENCE: std::time::Duration = std::time::Duration::from_secs(20);

/// A window's read of the catalogue: the correlation its answer comes under, whether that answer
/// is still due, and whether what the catalogue states may have moved since it was last read. One
/// ask is outstanding at a time, so an answer the window takes up is always the statement it is
/// currently drawing. A change that comes while an ask is out is kept: the window reads again once
/// that answer is in, so nothing it was told about is lost.
#[derive(Default)]
struct CatalogueRead {
    asked_at: Option<std::time::Instant>,
    correlation: u64,
    waiting: bool,
    /// What the catalogue states may differ now from the answer last taken up: the next frame
    /// reads it.
    due: bool,
    /// Whether the connection was ready at the last frame: a link that comes back reads again, as
    /// what it lists may be another device's.
    linked: bool,
}

impl CatalogueRead {
    /// A host's first read: due at once, before anything the window shows waits on it.
    const fn first() -> Self {
        Self {
            asked_at: None,
            correlation: 0,
            waiting: false,
            due: true,
            linked: false,
        }
    }
}

/// Whether `event` may leave the catalogue stating something else: a workspace's records moved,
/// the apps the device holds changed, or a route's access did — what an action's availability is
/// stated from. Presence, a call, an invocation and a document's own content say nothing of it.
fn moves_catalogue(event: &CollabEvent) -> bool {
    matches!(
        event,
        CollabEvent::Context { .. }
            | CollabEvent::ResourcesArrived { .. }
            | CollabEvent::RecordsMoved { .. }
            | CollabEvent::ResourceUnavailable { .. }
            | CollabEvent::KeyAccess { .. }
    )
}

/// The system Edit actions an instance offers for the broker, as its own resource: what it was
/// last sent with, and whether the broker holds it.
#[derive(Default)]
struct EditPublished {
    publication: SurfacePublication,
    descriptors: Vec<ActionDescriptor>,
    /// The Undo and Redo the descriptors offer, as the instance last told its window.
    undoable: Option<(bool, bool)>,
    /// Whether the broker holds the resource as `descriptors` describe it.
    published: bool,
}

impl EditPublished {
    /// Whether the broker holds the resource as `undoable`, the instance's state, offers it.
    fn is_published_with(&self, undoable: Option<(bool, bool)>) -> bool {
        self.published && self.undoable == undoable
    }
}

/// Where a question the window's calls wait for is answered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum AskedOn {
    /// Here, by the shell's card over the windows, as every computer asks.
    #[default]
    Here,
    /// On the person's computer: this device proves no press at the window (a phone's own).
    Elsewhere,
}

/// One app instance. See the module docs.
pub struct Hosted {
    /// What each step of the last turn took ([`Self::turn_steps`]).
    turn_steps: Vec<(&'static str, u128)>,
    spec: Spec,
    /// The app's package: what a read of a past version runs.
    bundle: Arc<Bundle>,
    instance: Instance,
    /// The words of the window, which the instance's platform reads: the person's language
    /// chosen again ([`Self::speak`]) relabels the window where it stands.
    phrases: Rc<Phrases>,
    connection: Connection,
    /// The workspace's emoji record, read on the connection for the window, which has none of
    /// its own: `None` for an instance with no window or no broker.
    emoji: Option<crate::workspace_emoji::FollowedEmoji>,
    /// The workspace's store, as the instance's runtime reads and writes it.
    store: ResourceStore,
    surface: SurfaceSlot,
    builds: BuildsSlot,
    /// What the broker holds of the instance's surface, and the descriptors it was built from.
    published: Option<(Rc<Vec<ActionDescriptor>>, SurfacePublication)>,
    /// The directory the instance answers its connection's directory requests from: what it
    /// last published, browsable by level and name, as the API and agents read it.
    directory: PublishedDirectory,
    /// What the catalogue said cannot run now, and when it was last asked: the actions the
    /// window's controls bind to apps it holds no resource of draw disabled with the reason.
    catalogue: CatalogueRead,
    /// Whether the surface moved since [`Self::directory`] was built ([`Self::publish`],
    /// [`Self::relabel`]): it is built again when it is next asked, not on every change.
    directory_behind: bool,
    /// What [`Self::directory`] was built from ([`DirectoryInputs`]): a publication whose
    /// inputs it covers leaves the directory as it was, so a workspace of ten thousand items
    /// surveys its api once, not once per row scrolled onto the screen.
    directory_from: Option<DirectoryInputs>,
    /// The surface, journal position and access of the last complete directory.
    /// The surface can have advanced several times since a caller last asked.
    directory_read: Option<(u64, u64, Option<tilo_action_policy::MemberAccess>)>,
    /// The surface and its inputs ([`Surface::inputs`]) the broker's copy was built from: while
    /// they are the same, a turn publishes without building anything.
    published_from: Option<(Rc<Surface>, SurfaceInputs)>,
    /// The descriptors each surface surveyed into, by the inputs it was surveyed from: what the
    /// window offers, kept for [`SURVEYED`] of them, so a window that goes back to what it
    /// showed reads the actions it read then rather than surveying the surface again.
    surveyed: BTreeMap<(u64, SurfaceInputs), Rc<Vec<ActionDescriptor>>>,
    /// Why the surface was last refused instead of published: empty once it publishes.
    refused: Vec<tilo_actions::ContractViolation>,
    /// What can run on the rows the window shows, and what reading each answer read: a scroll or
    /// a place switch asks again only for the rows that came into view, and only when what their
    /// answers read moved ([`Answers`]).
    answers: Answers,
    /// What wakes the host for the next frame: a picture, a state or an end it was handed, and
    /// the waits a host finished.
    wake: Waker,
    /// The other apps the app uses, each read through its own package ([`Used`]).
    used: Vec<Used>,
    /// How a call of another app's action is built, from the packages this app may use.
    callees: Rc<Callees>,
    /// The child calls sent, by the invocation each went out under: what each answers as.
    waiting_calls: Rc<RefCell<BTreeMap<String, Invocation>>>,
    /// The child calls a run waits on, by the invocation each went out under.
    children: Rc<RefCell<BTreeMap<String, Child>>>,
    /// The runs that wait for a job they started to end (`engine.wait`), by the job's path.
    awaited_jobs: RefCell<BTreeMap<String, Child>>,
    /// The window's presses that run here and wait, by their run: the press and whether its
    /// action is primary, so what it made shows as that press's once the run ends.
    waited_presses: RefCell<BTreeMap<String, (u64, bool)>>,
    /// Where the person was ([`tilolang_tilo::instance::Instance::moves`]) when the file the app
    /// was opened with began a run that waits, by that run: what it made opens once it ended
    /// only if they did not move on meanwhile.
    waited_opens: RefCell<BTreeMap<String, u64>>,
    /// Whether the call running now is a press no serial proves (a program's act on the window,
    /// an accessibility action): what it opens opens aside, as an agent's does.
    unproven: std::cell::Cell<bool>,
    /// What each awaited job said of itself last, as its served invocation was told, and how
    /// many times it was told: a job's move is told once.
    jobs_told: RefCell<BTreeMap<String, (u64, serde_json::Value)>>,
    /// The person's presses on their way through the dispatch, each a call of its own.
    presses: Rc<RefCell<Presses>>,
    /// The invocations whose cancel was passed on to the calls their runs wait on: a run that
    /// ends failing once its call stopped answers its invocation as stopped.
    stopping: RefCell<std::collections::HashSet<tilo_actions::InvocationId>>,
    /// Whether the runtime sends its calls of other apps' actions on this instance's connection.
    sending: bool,
    /// Where a question the window's calls wait for is answered ([`Self::answer_elsewhere`]): a
    /// device that proves no press at the window (a phone's own) asks it on the person's computer.
    asked_on: AskedOn,
    /// The list find a window asked for whose lists its app has not narrowed yet: what the next
    /// frame counts once the views ran.
    pending_list_find: Option<PendingListFind>,
    /// The rows each window's list showed before its search, by `<resource>@<window>`: what a
    /// narrowing counts of.
    list_totals: BTreeMap<String, usize>,
    /// Whether the runs an earlier host over this store left waiting were ended.
    left_runs_ended: bool,
    platform: Rc<RefCell<Roots>>,
    /// The identity-service connection the instance's connection signs through, held for as
    /// long as the instance runs.
    #[allow(
        dead_code,
        reason = "held open, never read: the connection signs through it"
    )]
    identity: Option<runtime_portal::process_link::Descriptor>,
    /// The scope the instance's code runs in, its document's content store registered for it.
    scope: DocumentScope,
    /// The workspace's content as the person reads it now: the launch's, until the device says
    /// it changed ([`Self::set_content`]). The instance serves it as `workspace.content` each
    /// frame it moved.
    content: Rc<RefCell<Option<tilolang_tilo::content::WorkspaceContent>>>,
    /// What the device says the person may do of each action the window reads: refused until it
    /// said, and followed while the window is open ([`Self::follow_verdicts`]).
    verdicts: Verdicts,
    /// The workspace's document of each person's own state: what the person picked in the views
    /// and what they have seen, given to the views and kept back as they change it.
    personal: PersonalDocument,
    /// The person's own state of the resources this window reads another window's of, by app.
    shown_state: BTreeMap<String, PersonalDocument>,
    /// The resources this window's views read a state of (`state_shown`).
    shown_asked: Rc<RefCell<BTreeSet<String>>>,
    /// Who else is where in the document, as the connection hears it, and what the instance last
    /// said of its own person there.
    presence: Presence,
    /// The lane the instance says and hears that presence on, when its embedder hands one: a test
    /// that plays the device's live presence for the windows it runs. A session's app process
    /// says it on the daemon's line.
    presence_line: Option<std::rc::Rc<dyn crate::presence::Line>>,
    /// Who is in the system's calls the views show, and the steps the person takes in them.
    calls: Calls,
    /// The app's calls of its own page actions raised for what the window's page waits on the
    /// person's yes for.
    page_prompts: crate::page_prompts::PagePrompts,
    /// The invocations the views read (an agent's turn, its steps, what it asks), and the lines
    /// the person ran from them.
    invocations: Invocations,
    /// What the shell reads of the device and carries out for its views, where the instance is
    /// the shell shown with no session ([`ShellPage`]).
    shell: Option<ShellPage>,
    /// What the connection delivered before the instance ran, taken on its first frame.
    early: Vec<CollabEvent>,
    /// The records other devices wrote, as the connection told since the last frame: read again
    /// once, after every event of the frame is in, so a burst of writes is one reading.
    moved_records: Vec<collab_types::store::MovedRecord>,
    /// The launch's file, URI or device-local document. Its action runs once the instance
    /// has its workspace, its view and the device's decisions ([`Self::opened`]).
    opening: Option<Opening>,
    /// The broker's acceptance this window's page belongs to. Rejoining even
    /// the same route must not finish an earlier handover or close its page.
    page_epoch: Option<uuid::Uuid>,
    /// The scenario a capture staged, until the device said what the window read: its steps are
    /// the person's, and a step is taken only once the device answered it.
    staged: Option<String>,
    /// Why the scenario staged last did not run whole, until it is taken
    /// ([`Self::take_stage_failure`]).
    stage_failed: Option<String>,
    /// The content store the app's files are kept in, which the session opened for it: the bytes
    /// of the file its launch named are read from here, as its own `file.text()` reads them.
    files: Option<tilo_content::ContentStore>,
    /// The playback's outputs as the window was last told them: sent again only when the app's
    /// `outputs` Collection changed.
    outputs_sent: Option<Vec<u8>>,
    /// What the system's media controls were last told this instance plays: said again only
    /// when it moved.
    media_said: MediaSaid,
    /// The folders this instance watches for `File.watch`, shared with the platform that
    /// registered them: each turn runs the action of a folder that changed.
    watches: Rc<crate::files::Watches>,
    /// The checks the project's host runs for the invocations the broker served, shared with the
    /// platform that starts them.
    checks: Rc<crate::approved_checks::Checks>,
    #[cfg(feature = "app-launch")]
    terminals: Rc<RefCell<Terminals>>,
}

/// What invoking one action came to.
enum Ran {
    /// It ran, and this is what it answers.
    Done(tilo_actions::ActionOutput),
    /// It waits on a child call it made or on a job's end (`on`), the run that waits on it
    /// (`None` when no run does, the call itself being the served invocation's work), and the
    /// action whose result the run's value is answered as when it ends.
    Waits {
        on: Awaits,
        run: Option<tilolang_tilo::runtime::ids::RunId>,
        action: Option<ServedAction>,
    },
}

/// An invocation this instance runs, which the calls its code makes continue.
#[derive(Clone, Copy, Debug)]
enum Served {
    /// One the broker delivered: the id it delivered it under, and the invocation's own.
    Delivered(u64, tilo_actions::InvocationId),
    /// A press of the person's at the window, run here as it was made
    /// ([`presses`]): answered once the dispatch hands it back.
    Pressed(tilo_actions::InvocationId),
}

impl Served {
    /// The invocation's own id.
    const fn invocation(self) -> tilo_actions::InvocationId {
        match self {
            Self::Delivered(_, invocation) | Self::Pressed(invocation) => invocation,
        }
    }
}

/// How a press of the person's ran here, as far as it runs now.
enum PressRan {
    Done(tilo_actions::ActionOutput),
    Waits {
        on: Awaits,
        run: Option<tilolang_tilo::runtime::ids::RunId>,
        action: Option<ServedAction>,
    },
    Failed(Refused),
}

/// The action a waiting run is a run of, by its app and its id: what the run's value is answered
/// as once it ends, as the action's declared result, the same as a run that never waited.
#[derive(Clone)]
struct ServedAction {
    app: String,
    action: String,
}

/// A child call this instance sent, and what waits on its answer.
struct Child {
    /// The run that waits on the answer, when one does: a run of the action the broker served,
    /// or of the action the app was opened with. `None` for a call made outside a run, whose
    /// answer is the served invocation's own.
    run: Option<tilolang_tilo::runtime::ids::RunId>,
    /// The invocation the answer ends, when the call was made under one: one the broker
    /// delivered, or a press of the person's. `None` for a call made by the app opening a file,
    /// which answers nobody.
    served: Option<Served>,
    /// The person the served invocation acts for, when the broker named one: what the run goes
    /// on as when the answer comes.
    person: Option<String>,
    /// The asked record the call waits in, once the dispatch said a person is asked about it:
    /// the served invocation said so once, naming it.
    asked: Option<String>,
    /// The action the waiting run is a run of, when the served invocation ends with it.
    action: Option<ServedAction>,
    /// The call the served invocation's caller signed, which what the run writes once it goes
    /// on keeps, as what it wrote before it waited did.
    signed: Option<Box<tilo_actions::remote::SignedCall>>,
    /// The served invocation's caller, when the broker delivered it: an agent's run goes on
    /// acting for its person, so what it writes once it goes on is that person's, as what it
    /// wrote before it waited was.
    caller: Option<WaitingCaller>,
}

/// The broker delivery a suspended action resumes under. Keep the admitted
/// invoker, including its device, but never the approval or anything typed.
struct WaitingCaller {
    invoker: ActionInvoker,
    local_owner: bool,
    admitted: tilo_actions::ActionKind,
}

impl WaitingCaller {
    /// A resumed step inherits the admission of the original delivery.
    /// An answer to a prompt is never reissued as part of a resume.
    fn resume<R>(&self, served: Served, run: impl FnOnce() -> R) -> R {
        tilolang_tilo::page::answering_for(
            served.invocation(),
            &self.invoker,
            self.local_owner,
            self.admitted,
            (None, false),
            None,
            run,
        )
    }
}

/// Only the broker's bound for this exact delivery can permit page changes.
/// Missing, stale or inconsistent evidence can never do so.
fn page_admission(
    invocation: tilo_actions::InvocationId,
    invoker: &ActionInvoker,
    context: Option<&ActionContext>,
) -> tilo_actions::ActionKind {
    context
        .filter(|context| {
            context.source_invocation.is_none_or(|id| id == invocation)
                && context
                    .invoker
                    .as_ref()
                    .map_or_else(|| invoker.acting.direct(), |named| named == invoker)
        })
        .and_then(|context| context.kind)
        .unwrap_or(tilo_actions::ActionKind::Read)
}

/// What a run waiting on a call goes on as once it is answered: the person the served invocation
/// acts for, the action the run is a run of, the call its caller signed, and the caller as the
/// broker admitted it, whose person what the run writes from there is made for.
type Waits = (
    Option<String>,
    Option<ServedAction>,
    Option<Box<tilo_actions::remote::SignedCall>>,
    Option<WaitingCaller>,
);

/// The wake scope an instance's code runs in, the device's content store registered for it: an
/// action too large to record whole keeps its large parts there, sealed, and every read of a
/// recorded action reads them back from there, as a native window's actions do
/// ([`tilo_actions::content::register`]). Work the code starts off its thread takes the store
/// along.
struct DocumentScope(tilo_wake::WakeScope);

impl DocumentScope {
    /// The scope of an instance's code, whose wakes wake the host through `wake`.
    fn of(content: tilo_content::ContentStore, wake: &Waker) -> Self {
        let mut scope = tilo_wake::WakeScope::new();
        let sink = Arc::clone(wake);
        if let Err(error) = scope.bind(move |_| sink()) {
            tracing::warn!(?error, "the document's wake scope did not bind");
        }
        tilo_actions::content::register(&scope.handle(), content);
        // What the device's live session hears for the app waits on the daemon's line until the
        // host's next frame: the line wakes the host for it, as the code's own wakes do.
        crate::daemon_line::wake_with(wake);
        Self(scope)
    }

    /// Run the document's code from here until the guard drops.
    fn enter(&self) -> tilo_wake::WakeScopeGuard {
        self.0.enter()
    }
}

/// The workspace's emoji record, read on `connection` for the window of the instance `spec`:
/// the window draws `:name:` with them and has no connection to read them on. `None` for an
/// instance with no window or no broker.
fn follow_emoji(
    spec: &Spec,
    connection: &Connection,
) -> Option<crate::workspace_emoji::FollowedEmoji> {
    (spec.shows != Shows::Nothing && !connection.is_local())
        .then(|| crate::workspace_emoji::FollowedEmoji::new(&spec.workspace, &spec.person))
}

/// What opening a host makes before the host itself: its instance, and the parts the host keeps.
struct Opened {
    instance: Instance,
    surface: SurfaceSlot,
    builds: BuildsSlot,
    /// The workspace's content as the person reads it, which the instance serves as
    /// `workspace.content` each frame it moved.
    content: Rc<RefCell<Option<tilolang_tilo::content::WorkspaceContent>>>,
    /// What the device says the person may do, which the instance reads at each decision.
    verdicts: Verdicts,
    /// The platform roots the instance reads the device through, shared with the host.
    roots: Rc<RefCell<Roots>>,
    watches: Rc<crate::files::Watches>,
    invocations: Invocations,
    used: Vec<Used>,
    personal: PersonalDocument,
    /// The checks the project's host runs for the instance's served invocations.
    checks: Rc<crate::approved_checks::Checks>,
    #[cfg(feature = "app-launch")]
    terminals: Rc<RefCell<Terminals>>,
}

/// One invocation the broker delivered: its id, the invocation's own id, the resource and action
/// it names, what it passes, who invokes and the broker's context.
struct Delivered {
    id: u64,
    invocation: tilo_actions::InvocationId,
    resource: String,
    action: String,
    argument: Option<String>,
    actor: tilo_actions::Actor,
    context: Option<Box<tilo_actions::ActionContext>>,
    /// The role the invoker holds, as the device that admitted the call decided it.
    role: Option<tilo_actions::policy::Role>,
}

/// End the runs an earlier host over `store` left waiting on a child call, through `host`, the
/// runtime now open over it: the invocation each went out as died with that host, and the change
/// it held went with it, so each is ended with the failure that is true of it rather than left
/// waiting for ever.
fn abandon_open_runs(store: &ResourceStore, connection: &Connection, host: &Host, app: &str) {
    for (call, run, action) in store.open_runs() {
        let reason = format!("`{action}` stopped when its app restarted");
        tracing::warn!(%app, %call, %run, %reason);
        match host.runtime().abandon_run(&run, &reason) {
            Ok(Some((request, invocation))) => {
                // The person sees it where the invocation shows: its own record says it ended,
                // with why.
                let Ok(invocation) = invocation.parse() else {
                    continue;
                };
                let update = failed(invocation, Refused::new("action_failed", reason.clone()));
                if let Err(error) = connection
                    .manager()
                    .try_send(CollabRequest::UpdateInvocation {
                        id: request,
                        update,
                    })
                {
                    tracing::warn!(%app, %run, %error, "the ended invocation was not answered");
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%app, %run, %error, "a waiting run could not be ended");
            }
        }
    }
}

/// What the window of `spec`'s instance knows of its device's answers as it opens: what the launch
/// handed, and what it asks with its first frame.
fn launch_verdicts(spec: &Spec, bundle: &Bundle, connection: &Connection) -> Verdicts {
    // What its runtime offers and invokes of the person's own is what their device says, asked
    // as the window reads it: until it said, a call goes to the device to decide.
    let mut verdicts = Verdicts::default();
    if connection.is_local() {
        verdicts.remote = None;
    }
    // What the device said of the app's declared actions with the launch: the window acts on them
    // from its first frame, and keeps asking them so a grant that changes is heard.
    verdicts
        .permissions
        .update(|current| current.handed(&spec.verdicts));
    // And what it says of anything of the app and of each package it uses, which an action it
    // publishes none of (one a scenario or its own code calls) takes: asked with its first frame
    // where it was not handed, as a launch hands it.
    // Each outside capability their code may queue is asked too: an effect goes out only once
    // the device says the workspace lets the app reach it.
    let metas =
        std::iter::once(&bundle.meta).chain(bundle.imports.iter().map(|import| &import.meta));
    let reaches: Vec<tilo_actions::shown::ShownAction> = metas
        .flat_map(|meta| {
            meta.actions.iter().flat_map(move |action| {
                action.outside.iter().map(move |capability| {
                    tilo_actions::shown::ShownAction::reach(&meta.app, capability)
                })
            })
        })
        .collect();
    let apps = std::iter::once(spec.app.as_str())
        .chain(bundle.imports.iter().map(|import| import.meta.app.as_str()));
    verdicts.permissions.update(|current| {
        current.ask_also(
            apps.flat_map(|app| tilo_actions::shown::declared_by(app, &[]))
                .chain(reaches),
        );
    });
    verdicts
}

/// The instance `spec` runs in, on the device services `kept` holds, its words read by `phrases`
/// and written in `formats`: its platform and its access set, inside the
/// document's scope.
#[expect(
    clippy::too_many_lines,
    reason = "one ordered opening of an app run: its used apps, the person's state, checks, platform and verdicts"
)]
fn open_instance(
    spec: &Spec,
    bundle: &Arc<Bundle>,
    (phrases, formats): (&Rc<Phrases>, &Formats),
    kept: &Kept,
    store: &ResourceStore,
    window: Box<dyn Transport>,
    (wake, scope): (&Waker, &DocumentScope),
    connection: &Connection,
) -> Opened {
    let surface: SurfaceSlot = Rc::default();
    let builds: BuildsSlot = Rc::default();
    // The toolkit draws this window in this process, and the toolkit's clipboard is the
    // process's: it reads what its session handed the instance, as the app's own `clipboard`
    // actions do, so a field the person copies in is the person's copy. A process its session
    // handed none keeps the toolkit's refusal.
    #[cfg(feature = "app-launch")]
    if let Some(clipboard) = &kept.clipboard {
        tilo_process_services::process::install_default(
            tilo_process_services::process::current().with_clipboard(Arc::new(
                tilo_clipboard::service::ServiceClipboard::over(Arc::clone(clipboard)),
            )),
        );
    }
    // A control the toolkit draws asks for files the way the app's own `file.choose` does: with
    // the person's chooser the session opened for this instance (the emoji picker's add tile,
    // a picture a control takes). A process its session handed none keeps the toolkit's refusal.
    #[cfg(feature = "app-launch")]
    if let Some(chooser) = &kept.chooser {
        tilo_process_services::process::install_default(
            tilo_process_services::process::current().with_files(Arc::clone(chooser)),
        );
    }
    let in_scope = scope.enter();
    // Where an app run's open spends its time, in the window's own log: what a person waits for
    // between a window's first frame and its app's content.
    let opening = std::time::Instant::now();
    let used = used_apps(spec, bundle, store);
    let used_us = opening.elapsed().as_micros();
    let opening = std::time::Instant::now();
    let personal = PersonalDocument::open(&spec.app, &spec.person, store);
    let personal_us = opening.elapsed().as_micros();
    let watches = Rc::new(crate::files::Watches::new(Arc::clone(wake)));
    let roots = Rc::new(RefCell::new(Roots::default()));
    // A check goes out on the route the instance joined, the one its invocations arrive on; an
    // instance with no broker runs none.
    let opening = std::time::Instant::now();
    let checks = Rc::new(crate::approved_checks::Checks::new(
        (!connection.is_local()).then(|| connection.shared_manager()),
    ));
    let checks_us = opening.elapsed().as_micros();
    #[cfg(feature = "app-launch")]
    let terminals = Rc::new(RefCell::new(Terminals::default()));
    let invocations = Invocations::new(&spec.workspace);
    let platform = HostPlatform {
        #[cfg(feature = "app-launch")]
        window_jobs: invocations.window_jobs.clone(),
        #[cfg(feature = "app-launch")]
        terminals: Rc::clone(&terminals),
        bundle: Arc::clone(bundle),
        host: RefCell::new(None),
        installed: spec.installed.clone(),
        shows: spec.shows,
        provided: spec.provided.clone(),
        phrases: Rc::clone(phrases),
        formats: Rc::clone(formats),
        wake: Arc::clone(wake),
        surface: Rc::clone(&surface),
        builds: Rc::clone(&builds),
        content: kept.content.clone(),
        chooser: kept.chooser.clone(),
        clipboard: kept.clipboard.clone(),
        thumbnails: kept.thumbnails.clone(),
        tools: kept.tools.clone(),
        engine: kept.engine.clone(),
        no_chooser: crate::files::NO_CHOOSER.to_owned(),
        person: spec.person.clone(),
        workspace: spec.workspace.clone(),
        watches: Rc::clone(&watches),
        platform: Rc::clone(&roots),
        refused: RefCell::default(),
        root_wake: scope.0.handle(),
        vaults: Rc::default(),
        checks: Rc::clone(&checks),
        #[cfg(feature = "app-launch")]
        step_jobs: RefCell::default(),
    };
    // A page of the workspace's desktop is the shell's whole screen over the layout; a window
    // of the Shell app is what its header declares (`window: shell_settings for Shell`), as
    // the launcher opens it.
    let opening = std::time::Instant::now();
    let opening_root = if spec.page {
        tilolang_tilo::meta::MetaExt::page_opening(&bundle.meta)
    } else {
        tilolang_tilo::meta::MetaExt::window_opening(&bundle.meta)
    };
    let root = opening_root.map_or_else(tilolang_tilo::host::RootView::default, |(view, root)| {
        tilolang_tilo::host::RootView {
            root: Some(root),
            view: Some(view),
        }
    });
    let mut instance = Instance::new(
        Config {
            app: spec.app.clone(),
            me: spec.person.as_str().into(),
            mode: Mode::Live,
            device: None,
            store: store.clone(),
            root,
            sink: None,
            link_home: None,
        },
        Rc::new(platform),
        // People by what the workspace's member list calls them, once it arrived.
        Rc::new(tilolang_tilo::names::Installed),
        window,
    );
    let run_us = opening.elapsed().as_micros();
    if spec.shows == Shows::Nothing {
        instance.without_window();
    }
    // What the workspace's owners let members post there, and what a limit refused: the device
    // hands it with the instance and says it again when it moved, and the host serves it as
    // `workspace.content` each frame that reads something else.
    let content = Rc::new(RefCell::new(spec.content.clone()));
    let reading = Rc::clone(&content);
    instance.set_content_source(Rc::new(move || reading.borrow().clone()));
    let opening = std::time::Instant::now();
    let verdicts = launch_verdicts(spec, bundle, connection);
    let verdicts_us = opening.elapsed().as_micros();
    tracing::info!(
        target: tilo_startup_metrics::LAUNCH_LATENCY_TARGET,
        app = %spec.app,
        used_us,
        personal_us,
        checks_us,
        run_us,
        verdicts_us,
        "an app run's open, stage by stage"
    );
    if connection.is_local() {
        // A window on a device with no workspace has no device to ask: the one authority decides
        // what it shows and what its code calls, from the app, the packages it is made with, and
        // what the launch itself decided.
        let apps: Vec<String> = std::iter::once(bundle.meta.app.clone())
            .chain(bundle.imports.iter().map(|import| import.meta.app.clone()))
            .collect();
        instance.set_local_window(apps, spec.verdicts.clone());
    } else {
        let read = verdicts.permissions.clone();
        instance.set_verdicts(Rc::new(move |node, kind| {
            read.borrow()
                .said_verdict(&tilo_actions::shown::ShownAction::at(node.clone(), kind))
        }));
    }
    drop(in_scope);
    Opened {
        instance,
        surface,
        builds,
        content,
        verdicts,
        roots,
        watches,
        invocations,
        used,
        personal,
        checks,
        #[cfg(feature = "app-launch")]
        terminals,
    }
}

/// The receipt a message from the dispatch carries: what it says of the call. `None` for a message
/// that is not one.
fn receipt_of(
    message: &tilo_actions::remote::RemoteActionMessage,
) -> Option<tilo_actions::remote::InvocationReceipt> {
    use tilo_actions::remote::{ReceiptStatus, RemoteActionMessage};
    match message {
        RemoteActionMessage::Receipt(receipt) => Some(receipt.clone()),
        RemoteActionMessage::Update {
            state: Some(state), ..
        } => Some(state.receipt()),
        // The dispatch no longer knows a call a run waits on: the run cannot hear from it.
        RemoteActionMessage::Update {
            invocation,
            state: None,
            ..
        } => Some(tilo_actions::remote::InvocationReceipt {
            invocation: *invocation,
            status: ReceiptStatus::Failed {
                error: tilo_actions::ActionFailure {
                    code: "unknown_invocation".into(),
                    message: "the call is no longer known where it ran".into(),
                    details: None,
                    retryable: false,
                },
            },
        }),
        _ => None,
    }
}

enum Opening {
    File(runtime_portal::process_link::OpenedFile),
    Uri(String),
    Fresh,
    Related(String),
    Existing(String),
    Closed,
}

/// The status of the engine serving the exact item a new window is being opened on.
pub(crate) enum PageSource {
    Unopened,
    Live,
    Closed,
}

impl Drop for Hosted {
    /// The published surface holds the host, whose runtime holds the platform that holds the
    /// surface: let go of it, or the instance and its connection outlive it, and the broker goes
    /// on listing it as the app's running provider.
    fn drop(&mut self) {
        self.surface.borrow_mut().take();
    }
}

impl Hosted {
    /// Page windows wait for an opening decision. Keep the route which
    /// delivered it so a later connection cannot confirm an older request.
    fn page_opening(
        spec: &Spec,
        bundle: &Bundle,
        instance: &mut Instance,
        connection: &Connection,
    ) -> (Option<Opening>, Option<uuid::Uuid>) {
        if spec.shows != Shows::View || tilolang_tilo::meta::window_page(&bundle.meta).is_none() {
            return (None, None);
        }
        instance.defer_page();
        let epoch = connection
            .manager()
            .primary_route()
            .map(collaboration::AcceptedRoute::epoch);
        (Some(Opening::Fresh), epoch)
    }

    /// The instance `spec` of `bundle` on `connection`, its resources in `store` and their content
    /// in `content`, its words read by `phrases` and written in `formats`.
    #[must_use]
    pub fn new(
        spec: Spec,
        connection: Connection,
        (store, content): (ResourceStore, tilo_content::ContentStore),
        bundle: Arc<Bundle>,
        kept: &Kept,
        window: Box<dyn Transport>,
        (phrases, formats): (&Rc<Phrases>, &Formats),
        wake: Waker,
    ) -> Self {
        // The window speaks the person's language where its package ships it, and the package's
        // source language otherwise: the frames' words, the app's own words and the history's
        // sentences all follow that language, never the one this host's process runs in.
        let phrases = Rc::new(window_phrases(phrases, &spec, &bundle));
        // The names the session sends for the apps installed here read in the language this
        // window speaks, whatever language the workspace's people are named in.
        collab_types::history::authors::set_names_language(&phrases.locale());
        let scope = DocumentScope::of(content, &wake);
        let Opened {
            mut instance,
            surface,
            builds,
            content: workspace_content,
            verdicts,
            roots: platform_roots,
            watches,
            invocations,
            used,
            personal,
            checks,
            #[cfg(feature = "app-launch")]
            terminals,
        } = open_instance(
            &spec,
            &bundle,
            (&phrases, formats),
            kept,
            &store,
            window,
            (&wake, &scope),
            &connection,
        );
        let (opening, page_epoch) = Self::page_opening(&spec, &bundle, &mut instance, &connection);
        // The shell, shown where no session runs it (a web page of the workspace's desktop),
        // reads its layout, apps and windows from the device's dispatch. A window of the Shell
        // app is the person's own desktop's: its views read the session, and the dispatch the
        // page reads answers it nothing.
        let shell = spec.shell_page(&mut instance);
        // Each press of the person's at the window is a call of its own, recorded with the
        // dispatch and run here at once.
        let presses: Rc<RefCell<Presses>> = Rc::default();
        instance.set_press_calls(Rc::new(press_line_of(&store, &presses, &connection, &spec)));

        Self {
            emoji: follow_emoji(&spec, &connection),
            turn_steps: Vec::new(),
            callees: Rc::new(callees_of(&bundle, &spec.workspace, &spec.provided)),
            presence: Presence::new(&spec.app, &spec.person),
            calls: Calls::new(&spec.person),
            invocations,
            spec,
            bundle,
            instance,
            phrases,
            connection,
            store,
            surface,
            builds,
            published: None,
            directory: PublishedDirectory::default(),
            catalogue: CatalogueRead::first(),
            directory_behind: false,
            directory_from: None,
            directory_read: None,
            published_from: None,
            surveyed: BTreeMap::new(),
            refused: Vec::new(),
            answers: Answers::default(),
            wake,
            used,
            waiting_calls: Rc::default(),
            children: Rc::default(),
            presses,
            stopping: RefCell::default(),
            awaited_jobs: RefCell::default(),
            waited_presses: RefCell::default(),
            waited_opens: RefCell::default(),
            unproven: std::cell::Cell::new(false),
            jobs_told: RefCell::default(),
            sending: false,
            asked_on: AskedOn::Here,
            pending_list_find: None,
            list_totals: BTreeMap::new(),
            left_runs_ended: false,
            platform: platform_roots,
            identity: None,
            scope,
            personal,
            shown_state: BTreeMap::new(),
            shown_asked: Rc::default(),
            content: workspace_content,
            verdicts,
            presence_line: kept.presence.clone(),
            page_prompts: crate::page_prompts::PagePrompts::default(),
            shell,
            early: Vec::new(),
            moved_records: Vec::new(),
            opening,
            page_epoch,
            staged: None,
            stage_failed: None,
            files: kept.content.clone(),
            outputs_sent: None,
            media_said: MediaSaid::Untold,
            watches,
            checks,
            #[cfg(feature = "app-launch")]
            terminals,
        }
    }

    /// Take over each later build `builds` hands over, from the first turn on: before it, as the
    /// instance loads its package.
    pub(crate) fn follow_builds(&self, builds: Arc<LaterBuilds>) {
        *self.builds.borrow_mut() = Some(builds);
    }

    /// Open `file` in the app on the turn that publishes its surface: the action its package
    /// declares for the file's kind runs with it, as a chooser hands a file to an action, and what
    /// it made opens in the window.
    pub fn open_file(&mut self, file: runtime_portal::process_link::OpenedFile) {
        self.opening = Some(Opening::File(file));
    }

    /// Show what `link` names in the app on the turn that publishes its surface: its `open-link`
    /// runs with the link, as a shell hands a link to the app that claims its scheme, and what it
    /// made opens in the window.
    pub fn open_link(&mut self, link: String) {
        self.opening = Some(Opening::Uri(link));
    }

    /// Reconnect only over the app's newly joined route in this workspace.
    /// The engine still belongs to its retained window until that window accepts.
    pub(crate) fn resume_page(&mut self, item: String) -> Result<(), crate::AdmitError> {
        let route = self.connection.route();
        if !matches!(self.opening, Some(Opening::Fresh))
            || route.app_id != self.spec.app
            || route.document.is_some()
            || !uuid::Uuid::parse_str(&self.spec.workspace).is_ok_and(|id| id == route.cluster_id)
            || !self.current_page_route()
        {
            return Err(crate::AdmitError::Open(
                "the page has no matching workspace connection".into(),
            ));
        }
        self.opening = None;
        self.instance.resume_page(item);
        Ok(())
    }

    fn current_page_route(&self) -> bool {
        self.connection
            .manager()
            .primary_route()
            .is_some_and(|joined| {
                joined.route() == self.connection.route() && Some(joined.epoch()) == self.page_epoch
            })
    }

    /// A terminal loss of this page's admitted broker leaves its window
    /// without a command channel. Local windows and other instances do not
    /// depend on this route. A transient join is not a terminal loss.
    pub(crate) fn page_connection_ended(&self) -> bool {
        self.page_epoch.is_some()
            && matches!(
                self.connection.manager().state(),
                collaboration::CollaborationState::Offline(_)
            )
    }

    /// The device-local document named by this launch, until its engine starts.
    pub(crate) fn opening_page(&self) -> Option<&str> {
        match self.opening.as_ref()? {
            Opening::Existing(item) | Opening::Related(item) => Some(item),
            _ => None,
        }
    }

    /// A related page never becomes a fresh page, even if its source disappears while
    /// the instance waits for its workspace or the device's decisions.
    pub(crate) fn page_source(&mut self, source: PageSource) {
        self.opening = match (self.opening.take(), source) {
            (Some(Opening::Existing(item)), PageSource::Live) => Some(Opening::Related(item)),
            (Some(Opening::Existing(_)), PageSource::Closed)
            | (Some(Opening::Related(_)), PageSource::Closed | PageSource::Unopened) => {
                Some(Opening::Closed)
            }
            (opening, _) => opening,
        };
    }

    /// Show `anchor` where a person sees it: in this instance's window when it has one, as a search
    /// hit or an agent's `open` of it does, else in a window the system opens for the place.
    pub fn reveal(&mut self, anchor: String) {
        if self.instance.resuming_page() {
            return;
        }
        if matches!(self.opening, Some(Opening::Fresh)) {
            self.opening = Some(Opening::Existing(anchor));
            return;
        }
        if self.spec.shows == Shows::View {
            self.instance
                .open_requests()
                .borrow_mut()
                .push(OpenEffect::Open { anchor });
            return;
        }
        self.ask_to_show(&anchor);
    }

    /// Ask the system to show `anchor` in a window of this app, for an instance that has none of
    /// its own: the resource's `open`, the one act search hits and a chip's reference open places
    /// with, as this app's own call on its connection. The dispatch delivers it to a window of the
    /// app, or starts one on the place when no window shows it, never to this instance, which has
    /// nothing to show it in.
    fn ask_to_show(&self, anchor: &str) {
        use tilo_actions::remote::{InvokeArgument, InvokeRequest, RemoteActionMessage};
        // The place's own app shows it: an answer naming one of this app's records is this
        // window's to open, and one naming another app's is that app's. The place is named as the
        // answer names it, by the id the app publishes it under.
        let app = tilolang_tilo::publish::split_published(anchor)
            .map_or(self.spec.app.as_str(), |(app, _)| app);
        let request = InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: tilo_actions::remote::application_action_target(
                &self.spec.workspace,
                app,
                anchor,
                collab_types::app_actions::OPEN,
            ),
            argument: InvokeArgument::None,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        if !self.connection.manager().send(CollabRequest::RemoteAction {
            message: RemoteActionMessage::Invoke(request),
            press: tilo_ui_base::press::take_for_call(),
        }) {
            tracing::warn!(%anchor, "a window was not asked to show a place");
        }
    }

    /// Show what a run of the action at `address` answered, by the one rule every way a call
    /// reaches this instance keeps — a press at the window, a press on the system's surfaces
    /// delivered by the broker or to the window, an agent's or a script's call: only a person's
    /// own press (`pressed`, as the host that admitted it attested) moves the window someone is
    /// looking at.
    ///
    /// At a window, what a primary action made is the person's own new item, and opens beside
    /// the list; what another action made shows where the window's view says its kind goes (the
    /// conversation a Join joined), and a kind it has no place for leaves the window as it was.
    /// The window shows one page of a press, the first of several it made (its queue keeps that
    /// rule for every press). A call nobody pressed answers its caller and moves nothing.
    ///
    /// An app with no window has no view to move: its answer asks the system to open a window on
    /// the first place it names, for a person's press, and for another action's answer whoever
    /// called it, since that place is what the call was for — setup's hand-off and a search
    /// hit's page run `open_pane` on a closed Settings. An unpressed primary action's new item
    /// (an agent's new task in a closed Tasks) opens no window.
    /// `press` is the window's press that ran it, or `None` for a call the system delivered.
    fn show_answer(
        &mut self,
        address: &ActionAddress,
        output: &tilo_actions::ActionOutput,
        pressed: bool,
        press: Option<u64>,
    ) {
        // A page an action returns needs a window of its own, whoever asked for it.
        if self.returns_page(address) {
            if let Some(first) = output.resources.first() {
                self.reveal(first.clone());
            }
            return;
        }
        let primary = self.is_primary(address);
        if self.spec.shows == Shows::Nothing {
            if let Some(first) = output.resources.first()
                && (pressed || !primary)
            {
                self.ask_to_show(first);
            }
            return;
        }
        if !pressed {
            return;
        }
        let made = output.resources.iter().cloned();
        self.instance.answer_made(primary, made, press);
    }

    /// What the broker was last handed of the instance's actions.
    #[must_use]
    pub fn published(&self) -> &[ActionDescriptor] {
        self.published
            .as_ref()
            .map_or(&[], |(descriptors, _)| descriptors.as_slice())
    }

    /// Whether the instance owes its window a frame: a change it has not sent, or work it reads
    /// off the frame that changes what it shows.
    #[must_use]
    pub fn owes_a_frame(&self) -> bool {
        self.instance.owes_a_frame()
    }

    /// Why the instance's surface was last refused rather than published: empty while what it
    /// offers is a valid resource/action surface.
    #[must_use]
    pub fn refused(&self) -> &[tilo_actions::ContractViolation] {
        &self.refused
    }

    /// Keep the identity-service connection the instance's connection signs through for as long
    /// as the instance runs.
    #[must_use]
    pub fn holding_identity(mut self, identity: runtime_portal::process_link::Descriptor) -> Self {
        self.identity = Some(identity);
        self
    }

    /// The instance, carried: its shell asks what its person's own devices hold over `line`,
    /// and takes their answers into `held`, the store it runs over in this process's memory.
    #[must_use]
    pub fn carried_over(
        mut self,
        line: crate::shell_page::Line,
        held: Rc<tilolang_tilo::resources::LocalPort>,
    ) -> Self {
        if let Some(shell) = &mut self.shell {
            shell.carry(line, held);
        }
        self
    }

    /// What the instance is.
    #[must_use]
    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    /// Run the call `invocation` at `address`, which the window beside this instance was
    /// delivered, and answer what the app made of it: what a session's broker reads from the
    /// instance's own update, for a caller that waits in this process. `Err` is the app's
    /// refusal, in its words.
    ///
    /// The run is kept as a delivered call is ([`Self::serve`]): its writes are stamped with the
    /// invocation, the calls its code makes continue it, and the instance takes up what it
    /// queued before the answer goes out.
    pub(crate) fn run_for_window(
        &mut self,
        invocation: tilo_actions::InvocationId,
        address: &ActionAddress,
        argument: Option<&str>,
        invoker: &tilo_actions::ActionInvoker,
        ambient: Option<&ActionContext>,
    ) -> Result<tilo_actions::ActionOutput, String> {
        if self.instance.resuming_page() {
            return Err("the page has not reconnected".into());
        }
        let person = self
            .invocation_person(invoker)
            .map_err(|error| format!("{}: {}", error.code, error.message))?;
        let signed = ambient.and_then(|context| context.signed.clone());
        self.store.serve(Some(invocation.0.to_string()));
        self.store.serve_signed(signed);
        SERVING.with(|slot| {
            *slot.borrow_mut() = Some(Serving {
                invocation,
                person: person.map(str::to_owned),
                action: address.action.clone(),
            });
        });
        let approval = ambient.and_then(|context| context.approval.clone());
        let pressed = ambient.is_some_and(|context| context.pressed);
        let prompt = self.page_action(invocation, address, argument, invoker, ambient);
        let outcome = tilolang_tilo::page::answering_for(
            invocation,
            invoker,
            self.window_owner(invoker, ambient),
            page_admission(invocation, invoker, ambient),
            (approval, pressed),
            prompt,
            || self.invoke(address, argument, invoker, ambient),
        );
        SERVING.with(|slot| *slot.borrow_mut() = None);
        self.store.serve(None);
        self.store.serve_signed(None);
        // The action's writes reached the store as it ran: the instance takes up what it queued
        // outside them on its next frame, as it does what a person's own action queues.
        self.instance.commit_planned();
        match outcome {
            Ok(Ran::Done(output)) => {
                self.show_answer(address, &output, pressed, None);
                Ok(output)
            }
            // The run waits on a call it made: its answer comes to the broker that served it,
            // which a window running the instance itself is not.
            Ok(Ran::Waits { .. }) => Err(
                "the app answers this once the call it made ends, which this window cannot wait \
                 for"
                .to_owned(),
            ),
            Err(refused) => Err(format!("{}: {}", refused.code, refused.message)),
        }
    }

    /// The instance's runtime and views.
    #[must_use]
    pub fn instance(&self) -> &Instance {
        &self.instance
    }

    pub(crate) fn step_jobs_waiting(&self) -> bool {
        self.instance
            .host()
            .is_some_and(|host| host.runtime().step_jobs_waiting())
    }

    /// Include deliveries that arrived while an earlier batch waited for the store.
    /// Keep the entire sequence together so a cancellation can still overtake its call.
    pub(crate) fn has_queued_calls(&mut self) -> bool {
        self.early.extend(self.connection.poll());
        self.early.iter().any(|event| {
            matches!(
                event,
                CollabEvent::Invocation { .. } | CollabEvent::InvocationCancellation { .. }
            )
        })
    }

    /// Run one batch of the job this app's own action runs: with or without a window.
    pub fn pump_step_job(&self) -> bool {
        !self.instance.resuming_page()
            && !self.page_connection_ended()
            && self
                .instance
                .host()
                .is_some_and(|host| host.runtime().pump_step_job())
    }

    /// Stop the job `job` if this app's own action runs it: it ends after the batch it runs now.
    pub fn cancel_step_job(&self, job: &str) -> bool {
        self.instance
            .host()
            .is_some_and(|host| host.runtime().cancel_step_job(job))
    }

    /// Take `events`, which the connection delivered while its route joined, on the next frame,
    /// before what arrives then: the workspace's member list, which the broker hands it once.
    pub fn arrived_early(&mut self, events: Vec<CollabEvent>) {
        self.early.extend(events);
    }

    /// How long until the instance shows something else with nothing arriving: the time a view
    /// read moves on (its midnight), or someone heard writing a message goes quiet long enough to
    /// stop reading as typing. `None` when neither waits.
    #[must_use]
    pub fn wakes_in(&self) -> Option<std::time::Duration> {
        // A job of the app's own action waits: turn the instance at once.
        if self.step_jobs_waiting() {
            return Some(std::time::Duration::ZERO);
        }
        // A watch wakes the host from the platform's own watcher when its folder changes: nothing
        // here waits for it.
        [
            self.instance.wakes_in(),
            self.presence.wakes_in(),
            self.calls.wakes_in(),
            self.invocations.wakes_in(),
            self.shell.as_ref().and_then(ShellPage::wakes_in),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The instance's connection to its workspace.
    #[must_use]
    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// The workspace's store, as the instance reads and writes it.
    #[must_use]
    pub fn store(&self) -> &ResourceStore {
        &self.store
    }

    /// The package the instance runs.
    #[must_use]
    pub fn bundle(&self) -> &Bundle {
        &self.bundle
    }

    /// Keep the package's types with an origin in step with `origin`'s service.
    pub fn add_origin(&mut self, origin: tilolang_tilo::origin::SharedOrigin) {
        let _code = self.scope.enter();
        self.instance.add_origin(origin);
    }

    /// Reach the app's held connections through `connections`: what its `connection.*` asks,
    /// from the moment its host starts.
    pub fn hold(&mut self, connections: tilolang_tilo::held::Connections) {
        let _code = self.scope.enter();
        self.instance.hold(connections);
    }

    /// The person's environment changed — their formats, or the name the window calls someone:
    /// every view that shows what only the window knows runs again, and its window shows it.
    pub fn person_changed(&mut self) {
        let _code = self.scope.enter();
        self.instance.person_changed();
    }

    /// Ask the device of what the window read and it was not asked yet, send what is asked, and
    /// take its verdicts as they arrive and each time the grants change: what the views offer is
    /// answered and drawn again. Whether they moved.
    fn follow_verdicts(&mut self) -> bool {
        let verdicts = &mut self.verdicts;
        // What the launch handed over is asked from the first turn too, so a grant that changes
        // later is heard: the device keeps answering the one ask.
        let missed = verdicts
            .permissions
            .update(tilo_actions::verdicts::Verdicts::take_missed);
        // A window with no workspace keeps its records on this device, and has no device to ask
        // about what it shows: what the launch handed over stands, and what it did not decide is
        // decided here, as a device decides a joined window's. The app's own declared actions,
        // and those of the packages it is made with, on their own records are the person's;
        // their network is the launch's decision, which one that decided none did not grant;
        // device services and other apps' resources are by grant, and no workspace here granted
        // them; a node kept in a workspace this device does not have is not here.
        if self.connection.is_local() {
            // A window on a device with no workspace has no device to ask: the one authority
            // decides what it shows, by the same rule it decides the calls made from it.
            let unanswered = verdicts.permissions.borrow().unanswered();
            if unanswered.is_empty() {
                return missed;
            }
            let host = self.instance.host();
            let decisions: Vec<tilo_actions::shown::ActionDecision> = unanswered
                .into_iter()
                .map(|action| {
                    let verdict = host.as_ref().map_or_else(
                        || {
                            tilo_actions::shown::ActionVerdict::Refused(
                                tilo_actions::shown::Refusal::unnamed(tilo_actions::shown::REFUSED),
                            )
                        },
                        |host| host.authority().shown_verdict(&action),
                    );
                    tilo_actions::shown::ActionDecision { verdict, action }
                })
                .collect();
            verdicts
                .permissions
                .update(|current| current.decide(&decisions));
            self.published_from = None;
            self.answers = Answers::default();
            self.person_changed();
            return true;
        }
        if missed || verdicts.shown.is_none() {
            let asked = verdicts.permissions.borrow().asked();
            if asked != verdicts.asked {
                if asked.is_empty() {
                    verdicts.shown = None;
                } else {
                    let app = &self.spec.app;
                    let remote = verdicts
                        .remote
                        .get_or_insert_with(|| tilo_ui_model::remote_of_the_window(app));
                    verdicts.shown = Some(remote.shown(asked.clone()));
                }
                verdicts.asked = asked;
                verdicts.decided = None;
            }
        }
        if self.connection.is_local() {
            if let Some(remote) = &verdicts.remote {
                remote.poll();
            }
        } else if let Some(remote) = verdicts.remote.as_mut() {
            let mut manager = self.connection.manager();
            for request in ui_core::widget::Collaborative::take_collab_requests(remote) {
                if let Err(error) = manager.try_send(request) {
                    tracing::warn!(app = self.spec.app, %error, "the device was not asked what the window shows");
                }
            }
        }
        let Some(call) = verdicts
            .shown
            .as_ref()
            .map(tilo_ui_model::remote_actions::ShownCall::call)
        else {
            return false;
        };
        if verdicts.decided == Some(call.revision()) {
            return false;
        }
        let Some(decisions) = call.get().ready().cloned() else {
            return false;
        };
        verdicts.decided = Some(call.revision());
        verdicts
            .permissions
            .update(|current| current.decide(&decisions));
        self.published_from = None;
        self.answers = Answers::default();
        self.person_changed();
        true
    }

    /// The workspace's content moved, as this device's person reads it (`workspace.content`): its
    /// owners set another limit, or a host refused content or kept it once a limit was raised. The
    /// next frame serves the new reading, so a view shows the refusal or its going where it
    /// stands. Whether it changed.
    pub fn set_content(
        &mut self,
        content: Option<tilolang_tilo::content::WorkspaceContent>,
    ) -> bool {
        if *self.content.borrow() == content {
            return false;
        }
        *self.content.borrow_mut() = content;
        true
    }

    /// The workspace's members moved: someone joined or left, was renamed, or an agent's grant
    /// was made. Its views read the members again through the store and name people again.
    pub fn members_moved(&mut self) {
        self.instance.members_moved();
    }

    /// A question this window's calls raise is answered on the person's computer: the window runs
    /// where no compositor proves its presses (a phone's own, in this process), so it asks them
    /// nothing in place, and a call the dispatch keeps asked says where to answer it.
    pub fn answer_elsewhere(&mut self) {
        self.asked_on = AskedOn::Elsewhere;
    }

    /// The dispatch keeps a call as a question its person answers. A window whose device proves
    /// no press (a phone's own) asks them nothing in place: the question waits for them on their
    /// computer, and the window says where to answer it.
    fn answer_elsewhere_asked(&mut self) {
        if self.asked_on != AskedOn::Elsewhere {
            return;
        }
        self.instance.say(ToUi::Notice {
            words: tilo_render_protocol::patch::Words::phrase("tilolang-ask-answer-on-a-computer"),
            kind: tilo_render_protocol::patch::NoticeKind::Error,
            undo: false,
        });
    }

    /// The person chose `language` (`de-DE`) in Settings: the window reads its words in it where
    /// its package ships it, at once and where it stands — its views, the labels it publishes and
    /// its history's sentences. Whether its words read in another language now.
    pub fn speak(&mut self, language: &str) -> bool {
        if !self.phrases.speak(language) {
            return false;
        }
        let _code = self.scope.enter();
        let locale = self.phrases.locale();
        collab_types::history::authors::set_names_language(&locale);
        // Every word is read again: the views drawn, the window's own chrome and the surface
        // published.
        self.instance.speak(locale);
        self.published_from = None;
        self.answers = Answers::default();
        true
    }

    /// Run the package's scenario `scenario` in the instance, as a capture stages one: its
    /// changes are the person's steps on the instance's document, which its next frame sends.
    /// Its steps are taken once the device said what the window read: now when it has, else on
    /// the turn it answers, and then why it did not run whole is kept for
    /// [`Self::take_stage_failure`].
    ///
    /// # Errors
    ///
    /// Why the scenario run now did not run whole, naming the step that failed, its action and
    /// why ([`Instance::stage`]).
    pub fn stage(&mut self, scenario: &str) -> Result<(), String> {
        let _code = self.scope.enter();
        // A package's first scenario stands on what its outside services hold, which the
        // instance takes in from these samples through the services' origins before it runs.
        tilolang_mail::sample::register();
        #[cfg(feature = "app-launch")]
        tilolang_youtube::sample::register();
        if self.device_answered() {
            return self.instance.stage(scenario);
        }
        self.staged = Some(scenario.to_owned());
        Ok(())
    }

    /// Why the scenario staged before the device answered did not run whole, once it ran: the
    /// step that failed, its action and why. Taken once.
    pub fn take_stage_failure(&mut self) -> Option<String> {
        self.stage_failed.take()
    }

    /// Take what the device answered on the instance's own connection. An instance on no
    /// connection asks on the window's, which hears the answers itself.
    fn hear_verdicts(&mut self, events: &[CollabEvent]) {
        if self.connection.is_local() {
            return;
        }
        if let Some(remote) = self.verdicts.remote.as_mut() {
            for event in events {
                ui_core::widget::Collaborative::handle_collab_event(remote, event);
            }
        }
    }

    /// Run the scenario staged on the window once its device has said what the window read, now
    /// that a frame read it. Whether it ran.
    fn run_staged(&mut self) -> bool {
        self.verdicts.turned = true;
        if !self.device_answered() {
            return false;
        }
        let Some(scenario) = self.staged.take() else {
            return false;
        };
        if let Err(why) = self.instance.stage(&scenario) {
            tracing::warn!(%why, "a scenario staged before the device answered did not run whole");
            self.stage_failed = Some(why);
        }
        true
    }

    /// Whether the device said what the window read: what the person (or a scenario staged as
    /// them) does waits until it did, and is then taken, never dropped. A window handed its
    /// verdicts with its launch has them from its first frame.
    fn device_answered(&self) -> bool {
        self.verdicts.turned && !self.verdicts.permissions.borrow().undecided()
    }

    /// Run the action of each watched folder that changed since the last frame, as the member
    /// the app runs for. Whether any ran: a watch is the folder's own change of listing, and the
    /// action it runs reads the folder again for what changed inside it.
    fn run_watches(&self) -> bool {
        let due = self.watches.take_changed();
        if due.is_empty() {
            return false;
        }
        let Some(host) = self.instance.host() else {
            return false;
        };
        let root = match host.root_of(&self.spec.app) {
            Ok(root) => root,
            Err(error) => {
                tracing::warn!(app = self.spec.app, %error, "a watched folder has no root to act on");
                return false;
            }
        };
        let mut ran = false;
        for (run, actor) in due {
            let actor = tilolang_tilo::runtime::Actor::Member(MemberId::person(actor.as_str()));
            // `File.watch` names the package's action as its source names it (`foldered`); the
            // runtime invokes it by the id the package loaded now holds it under.
            let action = host
                .package(&self.spec.app)
                .and_then(|package| {
                    package
                        .meta
                        .actions
                        .iter()
                        .find(|action| action.id == run || (!action.scenario && action.name == run))
                        .map(|action| action.id.clone())
                })
                .unwrap_or_else(|| run.clone());
            match host
                .runtime()
                .invoke_action(&actor, (action.as_str(), vec![Value::resource(&root)]))
            {
                Ok(_) => ran = true,
                Err(error) => {
                    tracing::warn!(app = self.spec.app, %error, "a watched folder's action failed");
                }
            }
        }
        ran
    }

    /// The jobs the views began reading, followed from now on as they move.
    fn follow_jobs(&mut self) {
        let Some(host) = self.instance.host() else {
            return;
        };
        for job in host.runtime().take_wanted_jobs() {
            self.invocations.follow_job(&job);
        }
        // A run waiting on a job goes on once the job ended, with its last record.
        let awaited: Vec<String> = self.awaited_jobs.borrow().keys().cloned().collect();
        for job in &awaited {
            self.invocations.follow_job(job);
        }
        let ended: Vec<String> = self
            .awaited_jobs
            .borrow()
            .keys()
            .filter(|job| host.runtime().job_has_ended(job))
            .cloned()
            .collect();
        // A job still running says how far it got, as a run in a shell says what it printed:
        // the invocation the waiting run serves is told, so a caller following it sees it move.
        for job in awaited.iter().filter(|job| !ended.contains(job)) {
            let detail = host
                .runtime()
                .job_record(job)
                .and_then(|record| record.get("detail").cloned())
                .filter(|detail| detail.as_object().is_some_and(|fields| !fields.is_empty()));
            let Some(detail) = detail else {
                continue;
            };
            let delivered =
                self.awaited_jobs
                    .borrow()
                    .get(job)
                    .and_then(|child| match child.served {
                        Some(Served::Delivered(id, invocation)) => Some((id, invocation)),
                        _ => None,
                    });
            let Some((id, invocation)) = delivered else {
                continue;
            };
            let sequence = {
                let mut told = self.jobs_told.borrow_mut();
                let last = told.get(job);
                if last.is_some_and(|(_, said)| *said == detail) {
                    continue;
                }
                // The broker takes a stream's items in rising order, the first above 0.
                let sequence = last.map_or(1, |(sequence, _)| sequence.saturating_add(1));
                told.insert(job.clone(), (sequence, detail.clone()));
                sequence
            };
            self.answer_invocation(
                id,
                InvocationUpdate::Item {
                    invocation,
                    sequence,
                    value: detail,
                },
            );
        }
        for job in ended {
            self.jobs_told.borrow_mut().remove(&job);
            let Some(child) = self.awaited_jobs.borrow_mut().remove(&job) else {
                continue;
            };
            let Some(run) = child.run else {
                continue;
            };
            self.job_ended(
                &run,
                child.served,
                (child.person, child.action, child.signed, child.caller),
            );
        }
    }

    /// What the instance needs once the runtime's host is open, before anything the connection
    /// delivered is served.
    /// Give the views the state another window of a resource keeps, as this window's views
    /// asked for it with `state_shown`, each frame.
    fn follow_shown(&mut self) {
        let asked: Vec<String> = self.shown_asked.borrow().iter().cloned().collect();
        let store = self.store.clone();
        for address in asked {
            let Some(app) = tilolang_tilo::publish::app_of(&address) else {
                continue;
            };
            let person = self.spec.person.clone();
            let document = self
                .shown_state
                .entry(app.to_owned())
                .or_insert_with(|| PersonalDocument::open(app, &person, &store));
            if !document.take_moved(&store) {
                continue;
            }
            let window = tilolang_tilo::runtime::view_state::shown_window(&address);
            for slot in
                document.state().slots.iter().filter(|slot| {
                    slot.person.eq_ignore_ascii_case(&person) && slot.window == window
                })
            {
                self.instance
                    .set_shown_state(&address, slot.state.clone(), slot.value.clone());
            }
        }
    }

    fn prepare(&mut self) {
        // A run an earlier host over this store left waiting on a child call cannot be answered:
        // the invocation the call went out as died with that host, and the change the run held
        // went with it. It is ended with the failure that is true of it, rather than left waiting
        // for ever, once the runtime that holds it is open.
        if !self.left_runs_ended
            && let Some(host) = self.instance.host()
        {
            abandon_open_runs(&self.store, &self.connection, &host, &self.spec.app);
            self.left_runs_ended = true;
        }
        // The runtime's calls of other apps' actions go out on this instance's connection, as
        // children of the invocation the broker is serving: installed once the host that makes
        // them is open.
        if !self.sending
            && let Some(host) = self.instance.host()
        {
            let apis = Apis {
                calls: Dispatched::new(
                    self.spec.workspace.clone(),
                    Rc::clone(&self.callees),
                    Rc::clone(&self.waiting_calls),
                    WindowLink {
                        presses: Rc::clone(&self.presses),
                        manager: self.connection.shared_manager(),
                        local: self.connection.is_local(),
                    },
                ),
                presses: Rc::clone(&self.presses),
                platform: Rc::clone(&self.platform),
                shown_asked: Rc::clone(&self.shown_asked),
                shown_read: {
                    let store = self.store.clone();
                    let person = self.spec.person.clone();
                    let app = self.spec.app.clone();
                    Rc::new(move |address: &str, state: &str| {
                        crate::personal::shown_at(&*store.port(), &person, &app, address, state)
                    })
                },
                prefs: self
                    .callees
                    .apps
                    .get(&self.spec.app)
                    .filter(|meta| !meta.prefs.is_empty())
                    .map(|meta| tilolang_tilo::platform::prefs_address(&meta.app)),
            };
            match &self.shell {
                Some(shell) => host.runtime().set_foreign_invoker(shell.invoker(
                    apis,
                    WindowLink {
                        presses: Rc::clone(&self.presses),
                        manager: self.connection.shared_manager(),
                        local: self.connection.is_local(),
                    },
                )),
                None => host.runtime().set_foreign_invoker(apis),
            }
            self.sending = true;
        }
        self.settle_list_find();
        self.follow_shown();
    }

    /// Keep what the person changed of their own state in its document, as theirs: the window's
    /// own slots and, per level's resource it shows, the ones another view of it reads.
    fn keep_personal(&mut self) {
        let shown = self.instance.level_resources();
        let keeps = self
            .instance
            .take_personal(self.personal.state(), self.spec.instance, &shown);
        self.personal.keep(&self.spec.person, &keeps, &self.store);
    }

    /// Run what the broker delivered: whether anything changed. An invocation the broker
    /// cancelled before this frame ran it writes nothing: the caller stopped waiting, so the
    /// app's code never runs for it.
    fn deliver(&mut self, events: Vec<CollabEvent>) -> bool {
        let cancelled: std::collections::HashSet<u64> = events
            .iter()
            .filter_map(|event| match event {
                CollabEvent::InvocationCancellation { id } => Some(*id),
                _ => None,
            })
            .collect();
        let mut changed = false;
        for event in events {
            changed |= self.delivered(event, &cancelled);
        }
        changed
    }

    /// Say where the person is, on the presence line this instance was handed, or the daemon's:
    /// what the instance knows of them, and what its window said (the caret in the field they
    /// type in), which has no connection of its own.
    fn say_presence(&mut self) {
        let presence_line = self.presence_line.clone();
        let say = |said: collab_types::presence::Said| {
            let sent = match &presence_line {
                Some(line) => line.say(&said),
                None => crate::daemon_line::say_presence(&said),
            };
            if let Err(error) = sent {
                tracing::debug!(%error, "the person's presence was not said");
            }
        };
        self.presence.say(&self.instance, say);
        self.instance.take_window_said().into_iter().for_each(say);
    }

    /// Raise or withdraw prompts from this window's engine as calls on the page it serves.
    /// A prompt the device cannot take is declined on that same engine.
    fn take_page_prompts(&mut self) -> bool {
        let prompts = self.instance.take_page_prompts();
        if prompts.is_empty() {
            return false;
        }
        let page = self.instance.front_resource();
        let mut changed = false;
        for prompt in prompts {
            changed |= self.page_prompts.take(
                &prompt,
                (&self.spec.workspace, &self.spec.app, page.as_deref()),
                |request| self.connection.manager().send(request),
                |no| deny_page_prompt(&self.instance, no),
            );
        }
        changed
    }

    /// Follow access decisions and record changes while the window verifies
    /// the binding. Serve no actions or directory until the following frame.
    fn advance_page_resume(&mut self, events: Vec<CollabEvent>) -> bool {
        self.hear_verdicts(&events);
        for event in events {
            match event {
                CollabEvent::Invocation { id, invocation, .. } => self.answer_invocation(
                    id,
                    failed(
                        invocation,
                        Refused::new("action_unavailable", "the page has not reconnected"),
                    ),
                ),
                CollabEvent::RecordsMoved { records } => self.instance.records_moved(&records),
                CollabEvent::Handoff { request } => self.handoff(&request),
                _ => {}
            }
        }
        let changed = self.follow_verdicts();
        self.verdicts.turned = true;
        let decided = self.device_answered();
        self.instance.advance_page_resume(decided) || changed
    }

    /// Establish the shell roots before a view draws, then deliver the
    /// pending answers to record reads.
    fn sync_window(&mut self) {
        if let Some(shell) = &mut self.shell {
            shell.seed(&mut self.instance);
        }
        self.instance.sync();
        if self.connection.store_answered() {
            self.instance.store_answered();
        }
    }

    /// One frame: what the connection delivered taken in, what the person did run (its writes
    /// sent to the store as it ran), what the broker delivered run, and the surface published.
    /// Whether anything changed.
    pub fn turn(&mut self) -> bool {
        let mut clock = TurnClock::start();
        let _code = self.scope.enter();
        let mut events = std::mem::take(&mut self.early);
        events.extend(self.connection.poll());
        if self.page_connection_ended() {
            return false;
        }
        if self.instance.resuming_page() && !self.current_page_route() {
            self.instance.refuse_page_resume();
            return true;
        }
        let mut changed = !events.is_empty();
        if let Some(emoji) = &mut self.emoji {
            events.retain(|event| !emoji.take(event));
        }
        self.sync_window();
        clock.mark("sync");
        if self.instance.resuming_page() {
            changed |= self.advance_page_resume(std::mem::take(&mut events));
            if self.instance.resuming_page() {
                return changed;
            }
            // The connection survived the acknowledgment turn. Process any
            // input following it now, before a close can end this instance.
        }
        self.prepare();
        clock.mark("prepare");
        // What the person picked and saw, as their own document keeps it, before the views run.
        if self.personal.take_moved(&self.store)
            && !self
                .instance
                .bring_personal(self.personal.state(), self.spec.instance)
        {
            self.personal.moved_again();
        }
        clock.mark("personal");
        self.hear_verdicts(&events);
        // Who else is here and who is writing, before the views that show it run.
        changed |= self.take_events(&mut events);
        // What the catalogue says cannot run now, asked again as it comes due: a control the
        // views bind to another app's action draws disabled, with the reason, and enables when
        // the app publishes it can run.
        clock.mark("events");
        self.follow_catalogue();
        clock.mark("catalogue");
        // The platform's roots are followed before the views run, so the first frame reads what
        // the session publishes rather than an app's waiting state.
        changed |= self.read_platform();
        clock.mark("platform");
        changed |= self.instance.update();
        clock.mark("update");
        changed |= self.follow_verdicts();
        changed |= self.run_staged();
        clock.mark("staged");
        // The presses the window's controls and forms ran, each recorded with the dispatch as
        // the call it ran as.
        for pressed in self.instance.take_pressed() {
            self.pressed(pressed);
        }
        self.follow_jobs();
        // A watched folder that changed runs its action now, as the person's own step.
        changed |= self.run_watches();
        let chose = self.chosen();
        changed |= chose;
        // A press that ran this turn, as it was chosen or once the person allowed it, shows what
        // it made after the views ran.
        if chose || self.instance.presses_untold() {
            self.instance.show_ran();
        }
        // After what the person did before asking is written: an undo takes back their last
        // step, typing they did just before it included.
        changed |= self.take_steps();
        // Where the person is, who is in a call and whether they write there, as the views now
        // stand.
        // The steps the person took in a call, through the system's call service.
        for (target, step) in self.instance.take_call_steps() {
            self.calls.step(&target, step);
        }
        if self.instance.reads_calls() || self.calls.joined() || self.calls.awaiting() {
            self.calls
                .say(|request| call_media_ask(self.spec.instance, request).ok());
        }
        changed |= self.take_page_prompts();
        // The invocations the views read, read again while they run, and the lines the person
        // ran, run as their own steps.
        let connection = &self.connection;
        for (target, line) in self.instance.take_line_runs() {
            self.invocations.run_line(&target, &line);
        }
        self.invocations.follow(&self.instance, &self.connection);
        self.invocations
            .say(|request| connection.manager().send(request));
        if let Some(shell) = &mut self.shell {
            changed |= shell.turn(&mut self.instance);
            shell.say(|request| connection.manager().send(request));
            // What the shell's turn asked of the desktop goes with this frame, not the next: the
            // page's window is answered once it ran the press, and what that press asks the
            // device (a window placed or closed) must be with the window by then, so the answer
            // that follows carries it out.
            self.instance.flush();
        }
        self.say_presence();
        changed |= self.say_emoji();
        self.keep_personal();
        changed |= self.deliver(events);
        // What the checks the project's host runs for served invocations reported, and how the
        // ones that ended ended, as those invocations' progress and answers.
        for (id, update) in self.checks.owed() {
            self.answer_invocation(id, update);
            changed = true;
        }
        clock.mark("calls");
        changed |= self.records_moved();
        clock.mark("records");
        changed |= self.read_used();
        clock.mark("used");

        self.publish();
        clock.mark("publish");
        self.answer_directory();
        if self.device_answered() {
            changed |= self.opened();
        }
        clock.mark("opened");
        changed |= self.send_window_outputs();
        clock.mark("outputs");
        self.turn_steps = clock.steps;
        changed
    }

    /// What the last turn's steps took, each as `step=µs`: what an open's early turns log.
    #[must_use]
    pub fn turn_steps(&self) -> String {
        self.turn_steps
            .iter()
            .map(|(step, us)| format!("{step}={us}"))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Call what the person asked of the workspace's emoji at the window, read them on, and tell
    /// the window what changed: the emoji, how its calls went, why one did not happen. Whether the
    /// window was told anything.
    fn say_emoji(&mut self) -> bool {
        let asks = self.instance.take_emoji_asks();
        let Some(emoji) = &mut self.emoji else {
            return false;
        };
        {
            let mut manager = self.connection.manager();
            for asked in asks {
                emoji.ask(asked, &mut manager);
            }
            emoji.say(&mut manager);
        }
        let (mut told, failures) = emoji.take_answers();
        told.extend(emoji.show());
        let changed = !told.is_empty() || !failures.is_empty();
        for message in told {
            self.instance.say(message);
        }
        for why in failures {
            self.instance.failed(why);
        }
        changed
    }

    /// Take in who else is here, who writes and what they run from the frame's `events`, before
    /// the views that show them run. Whether any took one.
    fn take_events(&mut self, events: &mut Vec<CollabEvent>) -> bool {
        // What the catalogue states may have moved with what the connections carried: the window
        // reads it again on this frame, once the ask it may have out is answered.
        if events.iter().any(moves_catalogue) {
            self.catalogue.due = true;
        }
        let before = events.len();
        events.retain(|event| {
            !self.invocations.take(event)
                && !self.shell.as_mut().is_some_and(|shell| shell.take(event))
        });
        let mut took = events.len() != before;
        // The live presence and the call service answer on the line's own lanes, not this
        // connection's events.
        let heard = match &self.presence_line {
            Some(line) => line.heard(),
            None => crate::daemon_line::presence_heard(),
        };
        took |= self.presence.heard(heard);
        took |= self.calls.answers(crate::daemon_line::call_media_answers());
        self.presence.show(&mut self.instance);
        self.calls.show(&mut self.instance);
        self.invocations.show(&mut self.instance);
        took
    }

    /// Run the action the app was opened with, once the instance has published its surface: the
    /// action the package declares for a file's kind, as a chooser hands one to an action, or its
    /// `open-link` with a link, as a shell hands one to the app that claims its scheme. What the
    /// action made opens in the window, as a press of a primary action's does. Whether anything
    /// was opened.
    /// Deliver output after the turn established what this window shows.
    fn send_window_outputs(&mut self) -> bool {
        let changed = self.say_outputs();
        #[cfg(feature = "app-launch")]
        let changed = self.terminals.borrow_mut().turn(&mut self.instance) || changed;
        changed
    }

    /// Tell the window where the app's playback plays, when that changed: the session's
    /// `outputs` Collection, each item with its own id, kind, device, name, volume and whether it
    /// stays in step. An app that plays nothing sends none.
    fn say_outputs(&mut self) -> bool {
        if !self
            .bundle
            .imports
            .iter()
            .any(|import| import.meta.app == PLAYBACK_APP)
        {
            return false;
        }
        let Some(host) = self.instance.host() else {
            return false;
        };
        let Ok(root) = host.root_of(&self.spec.app) else {
            return false;
        };
        let runtime = host.runtime();
        let Ok(Value::Ref(playing)) = runtime.read(&root, "playing") else {
            return false;
        };
        let Ok(Value::List(items)) = runtime.read(&playing.target, "outputs") else {
            return false;
        };
        let text = |output: &tilolang_tilo::runtime::ResourceRef, field: &str| match runtime
            .read(output, field)
        {
            Ok(Value::Text(value)) => value,
            _ => String::new(),
        };
        let mut outputs: Vec<serde_json::Value> = Vec::with_capacity(items.len());
        for item in &items {
            let Value::Ref(output) = item else {
                continue;
            };
            let volume = match runtime.read(&output.target, "volume") {
                Ok(Value::Float(volume)) => volume,
                _ => 1.0,
            };
            let synced = match runtime.read(&output.target, "synced") {
                Ok(Value::Bool(synced)) => synced,
                _ => true,
            };
            outputs.push(serde_json::json!({
                "id": output.target.id_string(),
                "kind": text(&output.target, "kind"),
                "device": text(&output.target, "device"),
                "name": text(&output.target, "name"),
                "volume": volume,
                "synced": synced,
            }));
        }
        let Ok(bytes) = serde_json::to_vec(&outputs) else {
            return false;
        };
        if self.outputs_sent.as_deref() == Some(bytes.as_slice()) {
            return false;
        }
        self.outputs_sent = Some(bytes.clone());
        self.instance.say(ToUi::Outputs(bytes));
        self.instance.flush();
        true
    }

    /// What this instance plays, as the system's media controls show it, when it moved since the
    /// last turn said it: its Playback's reading, or `None` when it plays nothing.
    pub fn media(&mut self) -> Option<Option<runtime_portal::process_link::MediaView>> {
        let view = self.media_view();
        let unchanged = match (&self.media_said, &view) {
            (MediaSaid::Nothing, None) => true,
            (MediaSaid::Playing(said), Some(view)) => said == view,
            _ => false,
        };
        if unchanged {
            return None;
        }
        self.media_said = match &view {
            Some(view) => MediaSaid::Playing(view.clone()),
            None => MediaSaid::Nothing,
        };
        Some(view)
    }

    /// The Playback this instance holds, as the system's controls read it: what it is called,
    /// where it stands, how long it runs and what a person can ask of it.
    fn media_view(&self) -> Option<runtime_portal::process_link::MediaView> {
        if !self
            .bundle
            .imports
            .iter()
            .any(|import| import.meta.app == PLAYBACK_APP)
        {
            return None;
        }
        let host = self.instance.host()?;
        let root = host.root_of(&self.spec.app).ok()?;
        let runtime = host.runtime();
        let Ok(Value::Opt(Some(playing))) = runtime.read(&root, "playing") else {
            return None;
        };
        let Value::Ref(playing) = *playing else {
            return None;
        };
        let at = &playing.target;
        // A Playback that stands still is nothing the controls show: the board leaves it out.
        let state = match runtime.read(at, "state") {
            Ok(Value::Enum(state)) => state.variant,
            _ => return None,
        };
        if state == "stopped" {
            return None;
        }
        let text = |field: &str| match runtime.read(at, field) {
            Ok(Value::Text(text)) => text,
            _ => String::new(),
        };
        let number = |field: &str| match runtime.read(at, field) {
            Ok(Value::Float(value)) => value,
            Ok(Value::Int(value)) => tilo_ui_base::num::f64_of_i64(value),
            _ => 0.0,
        };
        let queue = match runtime.read(at, "queue") {
            Ok(Value::List(items)) => items.len(),
            _ => 0,
        };
        let seconds = |value: f64| tilo_ui_base::num::i64_of_f64(value.max(0.0) * 1_000_000.0);
        Some(runtime_portal::process_link::MediaView {
            id: at.id_string(),
            identity: self.bundle.meta.title.clone(),
            title: text("title"),
            artist: text("artist"),
            art_url: text("cover"),
            playing: state == "playing",
            position_us: seconds(number("at")),
            length_us: seconds(number("length")),
            volume: number("volume"),
            rate: 1.0,
            can_next: queue > 1,
            can_prev: queue > 1,
        })
    }

    /// Run the media control `command` as this instance's Playback's own action, so every
    /// control the desktop carries out is a real action on the resource.
    ///
    /// # Errors
    ///
    /// Nothing plays here, or the action did not run.
    pub fn run_media_command(
        &mut self,
        command: runtime_portal::process_link::MediaCommand,
    ) -> Result<(), String> {
        if self.instance.resuming_page() {
            return Err("the page has not reconnected".into());
        }
        let host = self
            .instance
            .host()
            .ok_or_else(|| "the app has not started".to_owned())?;
        let root = host
            .root_of(&self.spec.app)
            .map_err(|error| error.to_string())?;
        let playing = match host.runtime().read(&root, "playing") {
            Ok(Value::Opt(Some(playing))) => match *playing {
                Value::Ref(playing) => (*playing.target).clone(),
                _ => return Err("nothing plays here".to_owned()),
            },
            _ => return Err("nothing plays here".to_owned()),
        };
        let length = match host.runtime().read(&playing, "length") {
            Ok(Value::Float(length)) => length,
            _ => 0.0,
        };
        let (name, args) = media_action(command, &playing, length);
        let action = self
            .bundle
            .imports
            .iter()
            .find(|import| import.meta.app == PLAYBACK_APP)
            .and_then(|import| {
                import
                    .meta
                    .actions
                    .iter()
                    .find(|action| !action.scenario && action.name == name)
            })
            .map(|action| action.id.clone())
            .ok_or_else(|| format!("the player declares no `{name}`"))?;
        let actor = tilolang_tilo::runtime::Actor::Member(MemberId::person(&self.spec.person));
        host.runtime()
            .invoke_action(&actor, (action.as_str(), args))
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// Run the action the package declares for the file the app was opened with, once the
    /// instance has published its surface: what a person gets by opening a file in the app, as a
    /// chooser hands one to an action. What the action made opens in the window, as a press of a
    /// primary action's does. Whether a file was opened.
    fn opened(&mut self) -> bool {
        if self.opening.is_some()
            && tilolang_tilo::meta::window_page(&self.bundle.meta).is_some()
            && self
                .instance
                .view(tilo_render_protocol::patch::Level::Root)
                .is_none()
        {
            return false;
        }
        let Some(open) = self.opening.take() else {
            return false;
        };
        match open {
            Opening::File(file) => self.opened_file(file),
            Opening::Uri(link) => {
                if let Err(why) = self.run_open_link(&link, true) {
                    self.instance.failed(why);
                }
            }
            Opening::Fresh => self.instance.start_page(None),
            Opening::Related(source) => self.instance.start_page(Some(&source)),
            Opening::Existing(anchor) => self.reveal(anchor),
            Opening::Closed => self.instance.page_failed(),
        }
        if tilolang_tilo::meta::window_page(&self.bundle.meta).is_some() {
            self.instance.show_ran();
        }
        true
    }

    /// Run the action `file`'s kind declares for it, and open what it made.
    fn opened_file(&mut self, file: runtime_portal::process_link::OpenedFile) {
        let opening = match &file.name {
            Some(name) => format!("`{name}`"),
            None => "the file".to_owned(),
        };
        // The action its package declares for this kind of file: the extension the name ends in,
        // which is the narrower claim, else the media type the name declares.
        let media =
            tilolang_tilo::runtime::blob::media_of(file.name.as_deref().unwrap_or_default());
        let declared =
            tilolang_tilo::meta::action_opening(&self.bundle.meta, file.name.as_deref(), &media)
                .cloned();
        let Some(action) = declared else {
            // The app does not open this kind of file: its window shows its records, and says why
            // rather than opening a window that took nothing.
            self.instance
                .failed(format!("`{}` does not open {opening}", self.spec.app));
            return;
        };
        self.open_declared(&action, file, &opening);
    }

    /// Run the package's `open_link` with `link`, and open what it made: a `tube:` link shows
    /// the video, channel or playlist it names, as a press of a row shows one. An app that
    /// declares none says so rather than opening a window that took nothing.
    /// `shows` is whether what it names comes to the front ([`shows_in_front`]); else it opens
    /// aside ([`tilolang_tilo::instance::Instance::opens_aside`]).
    fn run_open_link(&mut self, link: &str, shows: bool) -> Result<(), String> {
        let Some((target, action)) = tilolang_tilo::meta::open_link(&self.bundle.meta) else {
            return Err(format!("`{}` does not open links", self.spec.app));
        };
        let action = action.clone();
        let target = target.clone();
        let host = self
            .instance
            .host()
            .ok_or_else(|| "the app has not started".to_owned())?;
        let root = host
            .root_resource(&self.spec.app, &target.id)
            .map_err(|error| error.to_string())?;
        let actor = tilolang_tilo::runtime::Actor::Member(MemberId::person(&self.spec.person));
        match host.runtime().invoke_action(
            &actor,
            (
                action.id.as_str(),
                vec![Value::resource(&root), Value::text(link)],
            ),
        ) {
            Ok(InvokeOutcome::Done(Value::Ref(made))) => {
                let made = Rc::unwrap_or_clone(made.target);
                let made = tilolang_tilo::naming::resource_id(&self.spec.app, &made.id_string());
                if shows {
                    self.instance.opens_what_it_made(0, made);
                } else {
                    self.instance.opens_aside(OpenEffect::Open { anchor: made });
                }
                Ok(())
            }
            Ok(InvokeOutcome::Done(_)) => Ok(()),
            Ok(other) => Err(format!("`{link}` was not opened: {other:?}")),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Run `action` with `file` on the root it opens into, as a view's `file.choose` runs the
    /// action it hands the file to, and open what it made. A file whose bytes are a workspace
    /// file's manifest is joined to the file it is first.
    fn open_declared(
        &mut self,
        action: &tilolang_tilo::tilolang::meta::ActionMeta,
        file: runtime_portal::process_link::OpenedFile,
        opening: &str,
    ) {
        let Some(target) = tilolang_tilo::meta::opening_root(&self.bundle.meta, action) else {
            return;
        };
        let media =
            tilolang_tilo::runtime::blob::media_of(file.name.as_deref().unwrap_or_default());
        // What a person's file is: its bytes, or the chunks of a workspace file the store keeps a
        // manifest of, joined as the file they are.
        let Some(content) = self.files.as_ref() else {
            self.instance
                .failed(crate::files::NO_CONTENT_STORE.to_owned());
            return;
        };
        let Some(bytes) = ui_core::content::manifest::read(content, &file.hash) else {
            self.instance.failed(format!("{opening} could not be read"));
            return;
        };
        let opened = tilolang_tilo::runtime::blob::FileValue::new(
            file.name.unwrap_or_default(),
            media,
            i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            file.hash,
        );
        let Some(host) = self.instance.host() else {
            return;
        };
        let root = match host.root_resource(&self.spec.app, &target.id) {
            Ok(root) => root,
            Err(error) => {
                self.instance.failed(error.to_string());
                return;
            }
        };
        let actor = tilolang_tilo::runtime::Actor::Member(MemberId::person(&self.spec.person));
        let outcome = host.runtime().invoke_action(
            &actor,
            (
                action.id.as_str(),
                vec![Value::resource(&root), Value::file(opened)],
            ),
        );
        let made = match outcome {
            Ok(InvokeOutcome::Done(Value::Ref(made))) => {
                Some(std::rc::Rc::unwrap_or_clone(made.target))
            }
            // Nothing is made: an action that made no resource, and a call that waits on
            // another app or on a person, which answers nobody here.
            Ok(InvokeOutcome::Done(_) | InvokeOutcome::Asked(_)) => None,
            Ok(InvokeOutcome::Waits { run, call }) => {
                self.keep_open(&run, Some(self.instance.moves()));
                self.waiting(
                    Awaits::Call(call),
                    Some(run),
                    None,
                    (None, None, None, None),
                );
                None
            }
            Ok(InvokeOutcome::WaitsJob { run, job }) => {
                self.keep_open(&run, Some(self.instance.moves()));
                self.waiting(Awaits::Job(job), Some(run), None, (None, None, None, None));
                None
            }
            Ok(other) => {
                self.instance
                    .failed(format!("{opening} was not opened: {other:?}"));
                return;
            }
            Err(error) => {
                self.instance.failed(error.to_string());
                return;
            }
        };
        if let Some(made) = made {
            self.instance.opens_what_it_made(
                0,
                tilolang_tilo::naming::resource_id(&self.spec.app, &made.id_string()),
            );
        }
    }

    /// Each undo and redo the person asked for, in order, carried out under the call they signed
    /// for it. Whether what the instance holds changed.
    fn take_steps(&mut self) -> bool {
        let mut took = false;
        while let Some(asked) = self.instance.take_history() {
            took |= self.take_step(&asked);
            self.instance.asked_ran();
            // Taking a step back, or bringing one back, changes what the window's next undo and
            // redo would do: the record's history is read again in both directions, once per ask.
            self.instance.recheck_undoable();
        }
        if took {
            // The window hears what it does now with this turn's frame, not the next.
            self.instance.flush();
        }
        took
    }

    /// One history ask carried out on the store: the person's step taken back or brought back,
    /// or answered with why it cannot be. Whether what the instance holds changed.
    fn take_step(&mut self, asked: &tilolang_tilo::instance::HistoryAsk) -> bool {
        let by = tilolang_tilo::runtime::Actor::Member(MemberId::person(self.spec.person.as_str()));
        let Some(host) = self.instance.host() else {
            self.instance
                .failed("the app has not started yet".to_owned());
            return true;
        };
        // A name is the version of the record the person read it on, named here by the store
        // itself: the app's trees are named by their roots, which is not the record a window
        // showing an item reads.
        if let tilolang_tilo::instance::HistoryAsk::NameVersion { target, name } = asked {
            return match host.store().name_version(target, name, Some(&by)) {
                Ok(()) => {
                    self.store_moved();
                    true
                }
                Err(error) => {
                    tracing::warn!(app = self.spec.app, %error, "a version name failed");
                    self.instance.failed(error.to_string());
                    true
                }
            };
        }
        // The trees the window published: a change the person named is resolved to the step of
        // its version there.
        let surfaced = self.surface.borrow().as_ref().cloned();
        let published: Vec<Rc<ResourceSpec>> = surfaced
            .as_ref()
            .map_or_else(Vec::new, |surface| surface.history_trees());
        // An ask that names a resource changes only the tree that publishes it: a restore or a
        // name never touches the window's other records. An undo names none, and is the
        // person's own step wherever the window published it.
        let held: Vec<Rc<ResourceSpec>> = match asked.target() {
            Some(target) => published
                .into_iter()
                .filter(|tree| tree_holds(tree, target))
                .collect(),
            None => published,
        };
        if asked.target().is_some() && held.is_empty() {
            self.instance.failed(
                "This window does not show the resource whose history this is, so it cannot \
                 carry it out."
                    .to_owned(),
            );
            return true;
        }
        match carry_history(&host, &held, asked, &by) {
            Ok(_) => {
                self.store_moved();
                true
            }
            Err(error) => {
                tracing::warn!(app = self.spec.app, ?asked, %error, "an undo or redo failed");
                self.instance.failed(error);
                true
            }
        }
    }

    /// The workspace's resources moved, here or in another device's window: what the instance
    /// read of the store is read again, and the other apps whose resources it reads are read
    /// again too, so what it shows moves with them.
    fn store_moved(&mut self) {
        self.instance.store_moved();
        for used in &mut self.used {
            used.moved = true;
        }
    }

    /// The records other devices wrote, every one the frame's events named, read again in one
    /// go: what this window read of them is read again, and the other apps whose resources it
    /// reads are read again too, so what it shows moves with them. Whether any moved.
    fn records_moved(&mut self) -> bool {
        if self.moved_records.is_empty() {
            return false;
        }
        let records = std::mem::take(&mut self.moved_records);
        self.instance.records_moved(&records);
        for used in &mut self.used {
            used.moved = true;
        }
        true
    }

    /// Fill what can run now on the resources the window shows ([`Instance::shown_resources`]):
    /// the rows its palette offers are the actions on what it draws, and a condition is the
    /// app's to answer for them. Every other row is answered when a caller asks about it
    /// ([`Self::answer_directory`]), so nothing carries a condition's answer for every item a
    /// query could name.
    ///
    /// An answer stands while nothing it read moved ([`Answers`]): a scroll shows rows whose
    /// answers are known, and costs only the rows that came into view.
    ///
    /// `shown` is [`Instance::shown_resources`] as the caller read it this frame: reading it
    /// builds a reference to every row the window shows, so a frame reads it once.
    fn answer_what_the_window_shows(
        &mut self,
        shown: &BTreeSet<String>,
        descriptors: &mut [ActionDescriptor],
    ) {
        let Some(host) = self.instance.host() else {
            return;
        };
        self.forget_answers();
        self.answers.make_room(shown);
        let at = self.moved();
        for descriptor in descriptors {
            if !shown.contains(&descriptor.address.resource) {
                continue;
            }
            self.show_offer(&host, at, descriptor);
        }
    }

    /// Dim, for the person at the window, an action their device refuses them on a document that
    /// holds its own keys, saying why in the device's words. The device decides by the document's
    /// own rules as well as the workspace's grants; one it has not answered yet is asked with the
    /// window's next questions, and one that asks first stays pressable: the press stops on the
    /// Ask bar.
    fn apply_document_verdicts(&self, descriptors: &mut [ActionDescriptor]) {
        let route = self.connection.route();
        let document = route.document.as_deref().unwrap_or("");
        if !collab_types::validator::requires_independent_document_keys(&route.app_id, document) {
            return;
        }
        let verdicts = self.verdicts.permissions.borrow();
        for descriptor in descriptors {
            let need = descriptor.contract.need();
            let question = tilo_actions::shown::ShownAction::at(
                tilo_actions::action_node(
                    &tilo_action_policy::TreePath::root(),
                    &route.app_id,
                    &descriptor.resource_kind,
                    document,
                    need.field.as_deref(),
                    &descriptor.address.action,
                ),
                need.kind,
            );
            if verdicts.said(&question) == Some(tilo_action_policy::Answer::Deny) {
                descriptor.contract.availability = tilo_actions::Availability::Unavailable {
                    code: tilo_actions::Availability::NOT_ALLOWED.to_owned(),
                    reason: verdicts
                        .refusal(&question)
                        .unwrap_or_else(|| self.phrases.say("tilolang-ask-denied", &[])),
                };
            }
        }
    }

    /// What the app says of `descriptor`'s action on its resource now, as the window shows it:
    /// what it is called there, the icon beside it, and whether it can run ([`Answers`]).
    fn show_offer(&mut self, host: &Host, at: u64, descriptor: &mut ActionDescriptor) {
        let Some(offered) = self.answers.answer(
            host,
            at,
            &descriptor.address.resource,
            &descriptor.address.action,
        ) else {
            return;
        };
        descriptor.offers(&offered);
    }

    /// Where the publications stand now: what an answer is read at, and how far it stands
    /// without being read again.
    fn moved(&self) -> u64 {
        self.surface
            .borrow()
            .as_ref()
            .map_or(0, |surface| surface.publications.borrow().moved())
    }

    /// Forget the answers a change since reached ([`Answers::forget`]): what a window shows is
    /// answered again only where what it read moved, and rows no change reached keep theirs.
    /// Whether a change reached one, which is what a surface offering the actions reads again.
    fn forget_answers(&mut self) -> bool {
        let surface = self.surface.borrow().clone();
        let Some(surface) = surface else {
            return false;
        };
        let publications = surface.publications.borrow();
        let packages = surface.host.package_ids();
        self.answers.forget(&publications, &packages)
    }

    /// Offer the instance's action directory on its connection, once it is connected, and
    /// answer what was asked of it since the last frame from what the instance published.
    fn answer_directory(&mut self) {
        let mut requests = {
            let mut manager = self.connection.manager();
            manager.publish_action_directory(self.spec.app.clone());
            manager.take_action_directory_requests()
        };
        // The caller can leave while a frame runs. Leave the directory behind
        // until a live request needs the new snapshot.
        requests.retain(|request| match request {
            ActionDirectoryRequest::Query { reply, .. } => !reply.is_closed(),
            ActionDirectoryRequest::Resolve { reply, .. } => !reply.is_closed(),
        });
        if requests.is_empty() {
            return;
        }
        if self.directory_behind {
            self.catch_up_directory();
        }
        // What an action can run for is its app's to say, and it says it for the rows a caller
        // asks about: the surface carries what exists and what it offers, and a requirement's
        // answer only for what the window shows.
        let Some(host) = self.instance.host() else {
            for request in requests {
                let request = self.kept_request(request);
                self.directory.answer(request);
            }
            return;
        };
        self.forget_answers();
        let requests: Vec<ActionDirectoryRequest> = requests
            .into_iter()
            .map(|request| self.kept_request(request))
            .collect();
        let at = self.moved();
        let answers = &mut self.answers;
        for request in requests {
            self.directory.answer_refreshed(request, |row| {
                let Some(descriptor) = row.descriptor.as_mut() else {
                    return;
                };
                if let Some(offered) = answers.answer(
                    &host,
                    at,
                    &descriptor.address.resource,
                    &descriptor.address.action,
                ) {
                    descriptor.offers(&offered);
                }
            });
        }
    }

    /// `request` naming the resource an answer named by its published id (`tl:<app>:<id>`), where
    /// the directory keeps the id the app does (`<id>`): the same row, at the address this
    /// directory answers it. An action's answer names what it made or revealed by the published
    /// id, so a caller that follows it must reach the action here.
    fn kept_request(&self, request: ActionDirectoryRequest) -> ActionDirectoryRequest {
        match request {
            ActionDirectoryRequest::Resolve {
                revision,
                resource,
                action,
                reply,
            } => {
                let resource = kept_address(&self.directory, &resource, &action);
                ActionDirectoryRequest::Resolve {
                    revision,
                    resource,
                    action,
                    reply,
                }
            }
            other @ ActionDirectoryRequest::Query { .. } => other,
        }
    }

    /// Build the directory from what the instance publishes now, when it is first asked after
    /// the surface moved.
    fn catch_up_directory(&mut self) {
        self.directory_behind = false;
        let Some(surface) = self.surface.borrow().clone() else {
            return;
        };
        let access = surface.host.authority().access();
        let at = surface.publications.borrow().moved();
        let previous = self
            .directory_read
            .replace((surface.generation, at, access.clone()));
        if let Some((generation, since, held)) = previous
            && generation == surface.generation
            && held == access
            && let Some((prefix, tree)) = surface.publications.borrow_mut().appended(
                &surface.host,
                &surface.planner,
                since,
                |id| self.directory.children(id),
            )
            && self.directory.append_children(prefix, &tree)
        {
            return;
        }
        // The directory answers what a caller asks of the whole workspace, not of the rows a
        // window shows: it is built from every resource when it is asked, and surveyed with
        // them. The surface the broker holds is the window's, which is not the same set.
        let mut resources = surface.resources(None);
        // Keep the app's documents and package together ahead of imports. A bounded
        // directory read must reach the package even before the first document exists.
        resources.sort_by_key(|resource| {
            tilolang_tilo::publish::app_of(resource.id.as_str()) != Some(surface.app.as_str())
        });
        let descriptors = tilo_actions::api::survey(&resources);
        self.directory.publish(&resources, &descriptors);
    }

    /// Run what the broker delivered on the instance's connection. Every event that waits on an
    /// answer from the instance is answered: an invocation with its outcome, a handoff step with
    /// what the host does of it. The rest says something the instance does not keep (presence,
    /// cursors, results of requests it never makes), but for what it names: what each app
    /// installed here is called rides with the context, and is what this window's history reads
    /// another app's change as.
    fn delivered(
        &mut self,
        event: CollabEvent,
        cancelled: &std::collections::HashSet<u64>,
    ) -> bool {
        if let CollabEvent::Context { apps, .. } = &event {
            // Apps installed or removed since the last frame: what views show of who made a change is published again.
            if collab_types::history::authors::set_installed_apps(apps.clone()) {
                self.instance.person_changed();
            }
            return true;
        }
        let (id, invocation, resource, action, argument, actor, context, role) = match event {
            CollabEvent::Invocation {
                id,
                invocation,
                resource,
                action,
                argument,
                actor,
                context,
                role,
            } => {
                // The caller stopped waiting before this frame ran it: the app's code does not
                // run, nothing is written, and the broker, which cancelled it, expects no answer.
                if cancelled.contains(&id) {
                    tracing::debug!(id, "an invocation cancelled before it ran is not run");
                    return false;
                }
                tracing::debug!(
                    id,
                    invocation = %invocation.0,
                    resource = %resource,
                    action = %action,
                    "the dispatch delivered an invocation"
                );
                (
                    id, invocation, resource, action, argument, actor, context, role,
                )
            }
            CollabEvent::Handoff { request } => {
                self.handoff(&request);
                return true;
            }
            CollabEvent::RemoteAction { message } => {
                // A call raised for the page's prompt that ended without running is the page's
                // no; one that goes on is followed until it moves.
                match self.page_prompts.answered(&message) {
                    Some(crate::page_prompts::Answered::No(no)) => {
                        deny_page_prompt(&self.instance, &no);
                        return true;
                    }
                    Some(crate::page_prompts::Answered::Goes(invocation)) => {
                        self.observe(invocation, "a prompt's call is not followed");
                        return true;
                    }
                    Some(crate::page_prompts::Answered::Said) => return true,
                    None => {}
                }
                // A check's call is the checks' to follow; its end answers the invocation it
                // is the work of.
                if self.checks.heard(&message) {
                    return true;
                }
                return self.answered(&message);
            }
            CollabEvent::InvocationCancellation { id } => {
                // A run that waits on a call stops that call, by the call's own cancel through
                // the dispatch: its answer ends the run, and the run answers the invocation.
                // Any other invocation ran to its end in the frame it arrived in and was
                // answered there: a cancellation that was not in that frame stops nothing.
                if !self.stop_calls_of(id) {
                    tracing::debug!(id, "a cancellation of an invocation already answered");
                }
                return false;
            }
            CollabEvent::RecordsMoved { records } => {
                // Another window or device wrote these records: what this window read of the
                // resources they name is read again with the rest of the frame's events, once,
                // however many ops moved them.
                self.moved_records.extend(records);
                return false;
            }
            _ => return false,
        };
        self.serve(Delivered {
            id,
            invocation,
            resource,
            action,
            argument,
            actor,
            context,
            role,
        })
    }

    /// A member's own document is theirs alone, in both the app process and
    /// the in-process window. Check this before reading any of the document.
    fn invocation_person<'a>(
        &self,
        invoker: &'a ActionInvoker,
    ) -> Result<Option<&'a str>, Refused> {
        let person = invoker
            .acting
            .by
            .member_id()
            .and_then(MemberId::person_id)
            .or_else(|| invoker.acting.acted_for_person());
        let route = self.connection.route();
        if route
            .document
            .as_deref()
            .and_then(collab_types::person_document_context)
            .is_some()
            && person.and_then(collab_types::person_workspace_of) != Some(route.cluster_id)
        {
            return Err(Refused::new(
                "permission_denied",
                "this is another member's own document",
            ));
        }
        Ok(person)
    }

    /// Run the invocation the broker delivered, as the invoker it admitted: its action's code, or
    /// what it calls that answers later. Whether it changed the instance.
    fn serve(&mut self, delivered: Delivered) -> bool {
        let Delivered {
            id,
            invocation,
            resource,
            action,
            argument,
            actor,
            context,
            role,
        } = delivered;
        // A press of the person's, handed back: it ran here when they pressed, and is answered
        // with how it came out, never run again.
        if self.handed_back(id, invocation) {
            return true;
        }
        let address = ActionAddress::new(resource, action);
        // The call the window asked the person about for a press of theirs, delivered by their
        // yes: the window's press it finishes.
        let asked = self.asked_ended(self.asked_call(invocation, context.as_deref()));
        // The invoker is who the broker admitted, with the member and the person it acts
        // for that the broker set in the delivery's context; nothing else is trusted.
        let invoker = ActionInvoker::delivered(&actor, context.as_deref());
        let person = match self.invocation_person(&invoker) {
            Ok(person) => person.map(str::to_owned),
            Err(refused) => {
                self.answer_invocation(id, failed(invocation, refused));
                return true;
            }
        };
        let attributed = context
            .as_deref()
            .map(|context| context.clone().with_invoker(invoker.clone()));
        // What the action writes is stamped with the invocation the broker admitted, so the
        // workspace's history tells the step by the call that made it.
        self.store.serve(Some(invocation.0.to_string()));
        // Each change keeps the call its caller signed, as a change made for a caller must: every
        // device reading the record checks that caller asked for it, and with which key.
        let signed = context.as_deref().and_then(|c| c.signed.clone());
        self.store.serve_signed(signed.clone());
        let serving = Serving {
            invocation,
            person: person.clone(),
            action: address.action.clone(),
        };
        SERVING.with(|slot| *slot.borrow_mut() = Some(serving));
        // The person's approve it came back with, and whether their own press on the system's
        // surfaces made it (as the host that admitted it attested).
        let (approval, pressed) = attributed
            .as_ref()
            .map_or((None, false), |c| (c.approval.clone(), c.pressed));
        // The app's code reads the invoker's role as the device that admitted the call decided it,
        // for this call alone.
        let carried = role.zip(self.instance.host());
        if let Some((role, host)) = &carried {
            host.authority().carry_role(&invoker.acting.by, *role);
        }
        let local_owner = self.window_owner(&invoker, context.as_deref());
        let admitted = page_admission(invocation, &invoker, context.as_deref());
        let prompt = self.page_action(
            invocation,
            &address,
            argument.as_deref(),
            &invoker,
            context.as_deref(),
        );
        let outcome = tilolang_tilo::page::answering_for(
            invocation,
            &invoker,
            local_owner,
            admitted,
            (approval, pressed),
            prompt,
            || self.invoke(&address, argument.as_deref(), &invoker, attributed.as_ref()),
        );
        if let Some((_, host)) = &carried {
            host.authority().drop_role(&invoker.acting.by);
        }
        SERVING.with(|slot| *slot.borrow_mut() = None);
        self.store.serve(None);
        self.store.serve_signed(None);
        let caller = WaitingCaller {
            invoker,
            local_owner,
            admitted,
        };
        let answer = match outcome {
            // A check the project's host approved that the run started is the invocation's
            // work: it stays open until the check ends, and is answered then.
            Ok(Ran::Done(output)) if self.checks.continues(id, invocation, &output) => None,
            Ok(Ran::Done(output)) => {
                // The person's own act opens what it made: their press, or the call they allowed
                // when the window asked — the action they chose through an assistive activation
                // is theirs once they said yes, as a press of it is. Any other call shows its
                // answer by the one rule every delivery keeps ([`Self::show_answer`]).
                if !self.shows_asked(asked.as_ref(), &output) {
                    self.show_answer(&address, &output, pressed, None);
                }
                Some(InvocationUpdate::Succeeded { invocation, output })
            }
            // What it calls answers later: the invocation ends with the run, not now.
            Ok(Ran::Waits { on, run, action }) => {
                let waits = (person, action, signed, Some(caller));
                self.waiting(on, run, Some(Served::Delivered(id, invocation)), waits);
                None
            }
            Err(error) => {
                self.checks.abandon(invocation);
                Some(failed(invocation, error))
            }
        };
        // The action's writes reached the store as it ran: what it queued outside the workspace
        // waits as a declared effect, and the instance settles it on its next frame, as it does
        // what a person's own action queues.
        self.instance.commit_planned();
        if let Some(answer) = answer {
            self.answer_invocation(id, answer);
        }
        true
    }

    /// Hand the instance the readings of the platform roots its bundle reads, and follow the ones
    /// its views asked for. Whether a reading moved, which runs those views again.
    fn read_platform(&self) -> bool {
        let Some(host) = self.instance.host() else {
            return false;
        };
        let read_now = self.instance.foreign_reads();
        self.platform
            .borrow_mut()
            .read(&host, |target| read_now.contains(target))
    }

    /// Read the catalogue what cannot run now, when it may state something else than the window
    /// shows, and take the answer up when it comes ([`Self::answered`]): a control the views bind
    /// to another app's action is drawn disabled, with the reason the app publishes, though this
    /// window holds no resource of that app.
    ///
    /// The first read comes once the link is up, and each after what the catalogue states may have
    /// moved ([`moves_catalogue`]); a window nobody changes reads nothing and wakes for nothing.
    fn follow_catalogue(&mut self) {
        let ready = self.connection.manager().state().is_ready();
        if ready && !self.catalogue.linked {
            // What the catalogue stated before a link went may be another device's now, and the
            // ask the old link carried was never answered: read it whole.
            self.catalogue.due = true;
            self.catalogue.waiting = false;
            self.catalogue.asked_at = None;
        }
        self.catalogue.linked = ready;
        if !self.catalogue.due {
            return;
        }
        let now = std::time::Instant::now();
        // One ask at a time: an answer is applied as the statement the window draws, so a second
        // ask must not leave the first's answer naming an ask the window no longer waits for.
        if self.catalogue.waiting
            && self
                .catalogue
                .asked_at
                .is_some_and(|asked| now.duration_since(asked) < CATALOGUE_ANSWER_PATIENCE)
        {
            return;
        }
        self.catalogue.correlation = self.catalogue.correlation.wrapping_add(1);
        self.catalogue.asked_at = Some(now);
        let message = tilo_actions::remote::RemoteActionMessage::CatalogueRequest {
            correlation: CATALOGUE_CORRELATION_BASE.wrapping_add(self.catalogue.correlation),
            query: tilo_actions::remote::CatalogueQuery {
                max_results: tilo_actions::remote::MAX_CATALOGUE_PAGE,
                unavailable_only: true,
                ..tilo_actions::remote::CatalogueQuery::default()
            },
        };
        let sent = self
            .connection
            .manager()
            .send(collaboration::CollabRequest::RemoteAction {
                message,
                press: None,
            });
        if sent {
            self.catalogue.waiting = true;
            self.catalogue.due = false;
        } else {
            // The connection could not take it: asked again on the next frame.
            self.catalogue.asked_at = None;
        }
    }

    /// Bring the other apps' readings up to date: what their documents took in is read again, and
    /// the readings the views asked for since are answered. A reading that moved runs the views
    /// that read it again on the next frame. Whether any did.
    fn read_used(&mut self) -> bool {
        if self.used.is_empty() {
            return false;
        }
        let Some(host) = self.instance.host() else {
            return false;
        };
        let runtime = host.runtime();
        let mut moved = false;
        for used in &mut self.used {
            if std::mem::take(&mut used.moved) {
                moved |= used.app.refresh(runtime);
            }
        }
        let mut apps: Vec<&mut UsedApp> = self.used.iter_mut().map(|used| &mut used.app).collect();
        moved |= tilolang_tilo::used::answer(runtime, &mut apps);
        if moved {
            (self.wake)();
        }
        moved
    }

    /// Keep the child call `call` as one a run waits on, and as a step of the invocation the
    /// broker served (`served`) when it was made under one. The run goes on with the answer, and
    /// the served invocation ends with the run.
    fn waiting(
        &self,
        on: Awaits,
        run: Option<tilolang_tilo::runtime::ids::RunId>,
        served: Option<Served>,
        (person, action, signed, caller): Waits,
    ) {
        // The invocation this run serves outlives this host: it is recorded with the run, so a
        // host starting over the store answers it if the run cannot go on. A press ends with
        // the connection that made it.
        if let (Some(run), Some(Served::Delivered(id, invocation)), Some(host)) =
            (&run, &served, self.instance.host())
            && let Err(error) = host.runtime().serving(run, *id, &invocation.0.to_string())
        {
            tracing::warn!(%run, %error, "the served invocation was not kept with the run");
        }
        let child = Child {
            run,
            served,
            person,
            asked: None,
            action,
            signed,
            caller,
        };
        match on {
            Awaits::Call(call) => {
                self.children.borrow_mut().insert(call, child);
            }
            // Its record is followed as it moves ([`Self::follow_jobs`]), and the run goes on
            // once it ended.
            Awaits::Job(job) => {
                self.awaited_jobs.borrow_mut().insert(job, child);
            }
        }
    }

    /// Keep the window's press `pressed` with the run `run` that waits, so what it made shows as
    /// that press's once it ends ([`Self::waited_presses`]).
    fn keep_press(&self, run: &tilolang_tilo::runtime::ids::RunId, pressed: Option<(u64, bool)>) {
        if let Some(pressed) = pressed {
            self.waited_presses
                .borrow_mut()
                .insert(run.clone(), pressed);
        }
    }

    /// Show the record `id` a run no invocation serves made once it ended: a window's press that
    /// waited (`pressed`), whose answer shows as that press's, or the action the app was opened
    /// with, which opens it in the window as a primary action's answer opens when it never waited
    /// ([`Self::open_declared`]), unless the person moved on since it began (`opened`).
    fn show_what_a_wait_made(
        &mut self,
        id: &str,
        pressed: Option<(u64, bool)>,
        opened: Option<u64>,
    ) {
        let made = tilolang_tilo::naming::resource_id(&self.spec.app, id);
        match pressed {
            Some((0, primary)) => {
                if primary {
                    self.instance.opens_aside(OpenEffect::Open { anchor: made });
                }
            }
            Some((press, primary)) => self.instance.answer_made(primary, [made], Some(press)),
            None if opened.is_some_and(|mark| self.instance.moved_on_since(mark)) => {}
            None => self.instance.opens_what_it_made(0, made),
        }
    }

    /// Keep where the person was (`mark`) with the run `run` of the file the app was opened with,
    /// which waits ([`Self::waited_opens`]).
    fn keep_open(&self, run: &tilolang_tilo::runtime::ids::RunId, mark: Option<u64>) {
        if let Some(mark) = mark {
            self.waited_opens.borrow_mut().insert(run.clone(), mark);
        }
    }

    /// Ask the dispatch how the call `invocation`, which a run or view handler waits on, stands
    /// once it has moved on: the answer waits until it ends, or for a while, and then asked again.
    /// A call the dispatch runs in the background is answered this way, never on its own.
    fn follow(&self, invocation: tilo_actions::InvocationId) {
        let call = invocation.0.to_string();
        let waited = self.children.borrow().contains_key(&call)
            || self.waiting_calls.borrow().contains_key(&call)
            || self
                .instance
                .host()
                .is_some_and(|host| host.runtime().awaits_call(&call));
        if !waited {
            return;
        }
        self.observe(invocation, "a call a run or view waits on is not followed");
    }

    /// Ask the dispatch how `invocation` stands once it has moved on, or after a while; `unsent`
    /// says what is lost when the ask cannot go out.
    fn observe(&self, invocation: tilo_actions::InvocationId, unsent: &str) {
        let message = tilo_actions::remote::RemoteActionMessage::Observe {
            correlation: 0,
            invocation,
            wait_ms: Some(FOLLOW_MS),
            seen: None,
        };
        if let Err(error) = self
            .connection
            .manager()
            .try_send(CollabRequest::RemoteAction {
                message,
                press: None,
            })
        {
            tracing::warn!(app = self.spec.app, %error, "{unsent}");
        }
    }

    /// Stop each call a run serving the invocation the dispatch delivered as `served` waits on,
    /// and the check it started that it waits on once its run ended. Whether any waits.
    fn stop_calls_of(&self, served: u64) -> bool {
        let pressed = self.presses.borrow().delivered_as(served);
        let of_this = |child: &Child| {
            child.served.is_some_and(|of| match of {
                Served::Delivered(id, _) => id == served,
                Served::Pressed(press) => Some(press) == pressed,
            })
        };
        // A job a run of it waits on stops: the run goes on with the job cancelled.
        let jobs: Vec<(String, Served)> = self
            .awaited_jobs
            .borrow()
            .iter()
            .filter(|(_, child)| of_this(child))
            .filter_map(|(job, child)| Some((job.clone(), child.served?)))
            .collect();
        // The run then ends on its stopped job, cancelled rather than failed.
        self.stopping
            .borrow_mut()
            .extend(jobs.iter().map(|(_, of)| of.invocation()));
        let jobs: Vec<String> = jobs.into_iter().map(|(job, _)| job).collect();
        if let Some(host) = self.instance.host() {
            for job in &jobs {
                if !host.runtime().cancel_job(job) {
                    tracing::warn!(app = self.spec.app, %job, "a stopped run's job was not stopped");
                }
            }
        }
        let calls: Vec<(String, Served)> = self
            .children
            .borrow()
            .iter()
            .filter_map(|(call, child)| {
                let of = child.served?;
                match of {
                    Served::Delivered(id, _) => id == served,
                    Served::Pressed(press) => Some(press) == pressed,
                }
                .then(|| (call.clone(), of))
            })
            .collect();
        self.stopping
            .borrow_mut()
            .extend(calls.iter().map(|(_, of)| of.invocation()));
        let calls: Vec<String> = calls
            .into_iter()
            .map(|(call, _)| call)
            .chain(
                self.checks
                    .waited_on_by(served)
                    .iter()
                    .map(ToString::to_string),
            )
            .collect();
        for call in &calls {
            let Ok(invocation) = call.parse::<tilo_actions::InvocationId>() else {
                continue;
            };
            let message = tilo_actions::remote::RemoteActionMessage::Cancel { invocation };
            if let Err(error) = self
                .connection
                .manager()
                .try_send(CollabRequest::RemoteAction {
                    message,
                    press: None,
                })
            {
                tracing::warn!(app = self.spec.app, %error, "a stopped run's call was not stopped");
            }
        }
        !calls.is_empty() || !jobs.is_empty()
    }

    /// What another app's api answered of a child call: the run waiting on it goes on, and the
    /// invocation the broker served is answered when the run ends. Whether the message was an
    /// answer this instance waits on.
    /// The call `call` a run waits on waits in the asked record `record` for a person's yes: the
    /// invocation the run serves says it is asked, naming that record, as the dispatch says of
    /// any call it keeps asked, so whoever made it reads that it waits for a person and not
    /// that it hangs. Its result follows once they answer. Said once per record.
    fn asked_in(&self, call: tilo_actions::InvocationId, record: String) {
        let served = {
            let mut children = self.children.borrow_mut();
            let Some(child) = children.get_mut(&call.0.to_string()) else {
                return;
            };
            if child.asked.as_deref() == Some(record.as_str()) {
                return;
            }
            child.asked = Some(record.clone());
            child.served
        };
        // A press says it was asked once the dispatch has handed it back; until then the ask's
        // own record is what the person sees.
        let delivered = match served {
            Some(Served::Delivered(id, invocation)) => Some((id, invocation)),
            Some(Served::Pressed(press)) => {
                self.presses.borrow().delivered(press).map(|id| (id, press))
            }
            None => None,
        };
        let Some((id, invocation)) = delivered else {
            return;
        };
        self.answer_invocation(
            id,
            InvocationUpdate::Progress {
                invocation,
                sequence: 1,
                phase: tilo_actions::remote::asked::ASKED_PHASE.to_owned(),
                completed: None,
                total: None,
                message: Some(record),
            },
        );
    }

    /// What the dispatch says of a press it has not handed back: refused, the calls it made
    /// continue nothing, and each is answered so. Whether that was this answer's whole work.
    fn refused_press(&mut self, receipt: &tilo_actions::remote::InvocationReceipt) -> bool {
        use tilo_actions::remote::RemoteActionMessage;
        let Some((refusal, held)) =
            tilolang_tilo::dispatched::refusal(&receipt.status).and_then(|refusal| {
                let held = self
                    .presses
                    .borrow_mut()
                    .refused(receipt.invocation, refusal.clone())?;
                Some((refusal, held))
            })
        else {
            return false;
        };
        tracing::warn!(app = self.spec.app, refusal, "the dispatch refused a press");
        // Each call is answered as the press was, in the dispatch's own words.
        for call in held {
            let refused = RemoteActionMessage::Receipt(tilo_actions::remote::InvocationReceipt {
                invocation: call.request().invocation,
                status: receipt.status.clone(),
            });
            self.answered(&refused);
        }
        true
    }

    /// What the catalogue answered of what cannot run now ([`Self::follow_catalogue`]): the
    /// controls the views bind to those actions draw disabled, with their reasons, and run again
    /// as it moves. Whether `message` was such an answer: one to an ask the window has moved past
    /// says nothing new, and is taken up as it is.
    fn answered_catalogue(&mut self, message: &tilo_actions::remote::RemoteActionMessage) -> bool {
        let tilo_actions::remote::RemoteActionMessage::CatalogueResponse {
            correlation,
            result,
        } = message
        else {
            return false;
        };
        if *correlation < CATALOGUE_CORRELATION_BASE {
            return false;
        }
        if *correlation == CATALOGUE_CORRELATION_BASE.wrapping_add(self.catalogue.correlation) {
            self.catalogue.waiting = false;
            if let (Ok(page), Some(host)) = (result, self.instance.host()) {
                host.runtime().set_unavailable_actions(
                    tilolang_tilo::published::unavailable_from_catalogue(page),
                );
            }
        }
        true
    }

    #[allow(
        clippy::too_many_lines,
        reason = "handles catalogue, progress, and final receipt messages from the action host"
    )]
    fn answered(&mut self, message: &tilo_actions::remote::RemoteActionMessage) -> bool {
        use tilo_actions::remote::{ActionCallError, ReceiptStatus, RemoteActionMessage};
        if self.answered_catalogue(message) {
            return true;
        }
        if let RemoteActionMessage::Update {
            invocation,
            state: Some(state),
            ..
        } = message
            && let InvocationUpdate::Progress {
                phase,
                message: record,
                ..
            } = &state.update
            && phase == tilo_actions::remote::asked::ASKED_PHASE
        {
            self.answer_elsewhere_asked();
            self.asked_in(*invocation, record.clone().unwrap_or_default());
        }
        let Some(receipt) = receipt_of(message) else {
            return false;
        };
        if self.refused_press(&receipt) {
            return true;
        }
        // The dispatch admitted it and runs it: it is followed until it ends.
        if matches!(receipt.status, ReceiptStatus::Accepted) {
            self.follow(receipt.invocation);
            return false;
        }
        // A person is being asked about it: the dispatch keeps it open and answers once they
        // have, so the run keeps waiting.
        if matches!(
            &receipt.status,
            ReceiptStatus::Rejected {
                error: ActionCallError::ConfirmationRequired { .. }
            }
        ) {
            return false;
        }
        // The person declined the window's press, or it never reached them: the window hears
        // it ended, and what it held for it goes on.
        self.asked_ended(receipt.invocation);
        let call = receipt.invocation.0.to_string();
        // A view that waited on this call to run what follows a pressed action hears it ended
        // now: the person's yes ran it, or ended nothing.
        let woke_view = self.instance.host().is_some_and(|host| {
            let done = matches!(receipt.status, ReceiptStatus::Completed { .. });
            host.runtime().call_ended(&call, done)
        });
        let invocation = self.waiting_calls.borrow_mut().remove(&call);
        // A call that asked a person waits on what it is about as an `Invocation` resource:
        // answered, it waits no more.
        if let (Some(asked), Some(host)) = (&invocation, self.instance.host()) {
            let state = match &receipt.status {
                ReceiptStatus::Completed { .. } => "done",
                ReceiptStatus::Failed { .. } => "failed",
                _ => "declined",
            };
            match host
                .runtime()
                .call_answered(&call, &asked.resources(), state)
            {
                Ok(()) => self.instance.commit_planned(),
                Err(error) => {
                    tracing::warn!(%call, %error, "an answered call's record kept waiting");
                }
            }
        }
        let Some(child) = self.children.borrow_mut().remove(&call) else {
            // A view's direct press has no parent run to report its failure.
            // Leave the continuation (including any draft clear) cancelled,
            // but tell the person why their press did nothing.
            if woke_view
                && !matches!(receipt.status, ReceiptStatus::Cancelled { .. })
                && let Some(why) = tilolang_tilo::dispatched::refusal(&receipt.status)
            {
                self.instance.failed(why);
            }
            // A view handler (`let x = foreign.action(); ...`) may also wait on this call's
            // typed answer outside a run.
            if self.instance.has_pending_view_call(&call)
                && let Some(answer) = tilolang_tilo::dispatched::answer_of(
                    &self.callees,
                    &call,
                    invocation.as_ref(),
                    &receipt.status,
                )
            {
                if let Err(error) = self.instance.answer_call(&call, answer) {
                    tracing::warn!(%call, %error, "a view continuation failed after its call ended");
                }
                return true;
            }
            // A call made outside a run (a press, whose answer the dispatch read when it ran
            // the action), or one this instance has already answered.
            return woke_view;
        };
        let Some(answer) = tilolang_tilo::dispatched::answer_of(
            &self.callees,
            &call,
            invocation.as_ref(),
            &receipt.status,
        ) else {
            return false;
        };
        match (child.run, child.served) {
            (Some(run), served) => {
                let waits = (child.person, child.action, child.signed, child.caller);
                self.resume(&run, served, waits, answer);
            }
            // The call itself is the served invocation's work: its answer ends it.
            (None, Some(served)) => {
                let invocation = served.invocation();
                let update = match receipt.status {
                    ReceiptStatus::Completed { output } => {
                        InvocationUpdate::Succeeded { invocation, output }
                    }
                    ReceiptStatus::Failed { error } => {
                        InvocationUpdate::Failed { invocation, error }
                    }
                    ReceiptStatus::Cancelled { message } => InvocationUpdate::Cancelled {
                        invocation,
                        message,
                    },
                    ReceiptStatus::Rejected { error } => {
                        failed(invocation, Refused::new(error.code(), error.said()))
                    }
                    ReceiptStatus::Accepted => return false,
                };
                self.instance.commit_planned();
                self.answer_served(served, update);
            }
            (None, None) => {}
        }
        true
    }

    /// Run the run `run` on with the child call's answer: it either ends, and the invocation
    /// the broker served is answered with what it did, or it waits on another call, kept here
    /// under the id that call went out with.
    fn resume(
        &mut self,
        run: &tilolang_tilo::runtime::ids::RunId,
        served: Option<Served>,
        waits: Waits,
        answer: Invoked,
    ) {
        self.run_on(run, served, waits, |runtime, run| {
            runtime.answer_call(run, answer)
        });
    }

    /// Run on the run `run`, which waited for the job it named to end, now that it has: as
    /// [`Self::resume`] does with a call's answer, the wait reads the job's last record.
    fn job_ended(
        &mut self,
        run: &tilolang_tilo::runtime::ids::RunId,
        served: Option<Served>,
        waits: Waits,
    ) {
        self.run_on(
            run,
            served,
            waits,
            tilolang_tilo::runtime::Runtime::job_ended,
        );
    }

    /// Run on the run `run` through `step`, as the invocation it serves: it ends, and the served
    /// invocation is answered with what it did, or it waits again, kept here.
    fn run_on(
        &mut self,
        run: &tilolang_tilo::runtime::ids::RunId,
        served: Option<Served>,
        (person, action, signed, caller): Waits,
        step: impl FnOnce(
            &tilolang_tilo::runtime::Runtime,
            &tilolang_tilo::runtime::ids::RunId,
        ) -> Result<RunOutcome, tilolang_tilo::runtime::RuntimeError>,
    ) {
        let Some(host) = self.instance.host() else {
            return;
        };
        // The run goes on as the invocation it serves: what it writes from here is that
        // invocation's step, and a call it makes continues it.
        if let Some(invocation) = served.map(Served::invocation) {
            self.store.serve(Some(invocation.0.to_string()));
            self.store.serve_signed(signed.clone());
            SERVING.with(|slot| {
                *slot.borrow_mut() = Some(Serving {
                    invocation,
                    person: person.clone(),
                    action: action
                        .as_ref()
                        .map(|action| action.action.clone())
                        .unwrap_or_default(),
                });
            });
        }
        // What it writes from here is made for the person its caller acts for, as what it wrote
        // before it waited was: an agent's record under `readers: author` is its person's.
        let acting = caller.as_ref().map(|waiting| {
            let caller = Caller::from(&waiting.invoker);
            self.store
                .acting_for(caller.on_behalf_of.clone(), caller.acting_for())
        });
        let outcome = match (served, &caller) {
            (Some(served), Some(waiting)) => waiting.resume(served, || step(host.runtime(), run)),
            _ => step(host.runtime(), run),
        };
        let pressed = self.waited_presses.borrow_mut().remove(run);
        let opened = self.waited_opens.borrow_mut().remove(run);
        drop(acting);
        SERVING.with(|slot| *slot.borrow_mut() = None);
        self.store.serve(None);
        self.store.serve_signed(None);
        match outcome {
            Ok(RunOutcome::Done(value)) => {
                self.instance.commit_planned();
                if let Some(served) = served {
                    let invocation = served.invocation();
                    self.stopping.borrow_mut().remove(&invocation);
                    // The run's value is the action's answer, as its declared result, as it is
                    // for a run that never waited.
                    let output = match &action {
                        Some(action) => host
                            .action_output(&action.app, &action.action, Some(&value))
                            .map_err(|error| Refused::new("action_failed", error)),
                        // A run whose action is not named answers only that it ended.
                        None => Ok(tilo_actions::ActionOutput::default()),
                    };
                    match output {
                        // A check the run started before it waited is still the invocation's
                        // work.
                        Ok(output)
                            if matches!(served, Served::Delivered(id, _)
                                if self.checks.continues(id, invocation, &output)) => {}
                        Ok(output) => {
                            let update = InvocationUpdate::Succeeded { invocation, output };
                            self.answer_served(served, update);
                        }
                        Err(refused) => {
                            self.checks.abandon(invocation);
                            self.answer_served(served, failed(invocation, refused));
                        }
                    }
                } else if let Value::Ref(made) = &value {
                    self.show_what_a_wait_made(&made.target.id_string(), pressed, opened);
                }
            }
            Ok(RunOutcome::Waits { run, call }) => {
                self.keep_press(&run, pressed);
                self.keep_open(&run, opened);
                self.waiting(
                    Awaits::Call(call),
                    Some(run),
                    served,
                    (person, action, signed, caller),
                );
            }
            Ok(RunOutcome::WaitsJob { run, job }) => {
                self.keep_press(&run, pressed);
                self.keep_open(&run, opened);
                self.waiting(
                    Awaits::Job(job),
                    Some(run),
                    served,
                    (person, action, signed, caller),
                );
            }
            Err(error) => {
                self.instance.commit_planned();
                if let Some(served) = served {
                    let invocation = served.invocation();
                    self.checks.abandon(invocation);
                    // A run whose invocation was cancelled ends when the call it waited on
                    // stopped: it was stopped, not failed.
                    let update = if self.stopping.borrow_mut().remove(&invocation) {
                        InvocationUpdate::Cancelled {
                            invocation,
                            message: Some(error.to_string()),
                        }
                    } else {
                        failed(invocation, Refused::new("action_failed", error.to_string()))
                    };
                    self.answer_served(served, update);
                } else if opened.is_some_and(|mark| !self.instance.moved_on_since(mark)) {
                    self.instance.failed(error.to_string());
                }
            }
        }
    }

    /// Answer `served` with `update`: an invocation the broker delivered at once, a press once
    /// the dispatch has handed it back.
    fn answer_served(&self, served: Served, update: InvocationUpdate) {
        match served {
            Served::Delivered(id, _) => self.answer_invocation(id, update),
            Served::Pressed(press) => {
                let now = self.presses.borrow_mut().ended(press, update);
                if let Some((id, update)) = now {
                    self.answer_invocation(id, update);
                }
            }
        }
    }

    /// What makes the person's presses calls, for a press [`Self::chosen`] runs.
    fn press_line(&self) -> PressLine {
        PressLine {
            store: self.store.clone(),
            presses: Rc::clone(&self.presses),
            manager: self.connection.shared_manager(),
            app: self.spec.app.clone(),
            person: self.spec.person.clone(),
            recorded: !self.connection.is_local(),
        }
    }

    /// The press `pressed` a control or a form of the window ran, recorded with the dispatch
    /// with how it came out.
    fn pressed(&self, pressed: tilolang_tilo::instance::Pressed) {
        use tilolang_tilo::instance::PressOutcome;
        let tilolang_tilo::instance::Pressed {
            invocation,
            outcome,
            ..
        } = pressed;
        let ran = match outcome {
            PressOutcome::Done(value) => PressRan::Done(output_of(&self.spec.app, &value)),
            PressOutcome::Waits { run, on } => PressRan::Waits {
                on,
                run: Some(run),
                action: None,
            },
            // The action waits for the person's yes, as the call it made of itself: that call
            // continues the press, and its answer is the press's. A yes runs the call and the
            // press is answered with what it did; a no is the press's refusal, in their words.
            PressOutcome::Asked(call) => PressRan::Waits {
                on: Awaits::Call(call),
                run: None,
                action: None,
            },
            PressOutcome::Failed(why) => PressRan::Failed(Refused::new("action_failed", why)),
        };
        // The press was announced before the action ran ([`PressCalls::announce`]).
        self.press_ran(invocation, ran);
    }

    /// Tell the dispatch the press `invocation` of the app's action at `address`, with `argument`,
    /// is running: it is admitted as the person whose press it was and kept as its invocation
    /// record, which what the press writes is read against. A press announces itself before it
    /// runs, so a copy reading its changes knows the call that made them, and a job the action
    /// starts names a call the device has.
    fn announce_press(
        &self,
        invocation: tilo_actions::InvocationId,
        address: &ActionAddress,
        argument: tilo_actions::remote::InvokeArgument,
    ) {
        self.press_line().tell(invocation, address, argument);
    }

    /// The press `invocation` ran here as far as it runs now, to `ran`: it is answered with how
    /// it came out once the dispatch hands it back.
    fn press_ran(&self, invocation: tilo_actions::InvocationId, ran: PressRan) {
        let served = Served::Pressed(invocation);
        match ran {
            PressRan::Done(output) => {
                self.answer_served(served, InvocationUpdate::Succeeded { invocation, output });
            }
            PressRan::Waits { on, run, action } => {
                let person = Some(self.spec.person.clone());
                self.waiting(on, run, Some(served), (person, action, None, None));
            }
            PressRan::Failed(refused) => self.answer_served(served, failed(invocation, refused)),
        }
    }

    /// The dispatch handed back the invocation `invocation` under `id`: when it is a press of
    /// the person's, which ran here already, it is answered with how it came out, or once it
    /// ends, and the calls it made meanwhile go now: one by address is answered on the daemon's
    /// line, and the run that waits on it goes on. Whether it was one.
    fn handed_back(&mut self, id: u64, invocation: tilo_actions::InvocationId) -> bool {
        let Some(handed) = self.presses.borrow_mut().handed_back(invocation, id) else {
            return false;
        };
        tracing::debug!(
            id,
            press = %invocation.0,
            held = handed.held.len(),
            "the dispatch handed the person's press back"
        );
        // A press that ended already has no run waiting on a call by address: its run stopped
        // (a trap) after it made one, and the call is not made.
        let ended = handed.ended.is_some();
        for held in handed.held {
            let request = match held {
                presses::Held::Window(request) => request,
                presses::Held::Line(request) if ended => {
                    tracing::debug!(
                        app = self.spec.app,
                        call = %request.invocation.0,
                        "a press that ended made a call by address, which is not made"
                    );
                    continue;
                }
                presses::Held::Line(request) => {
                    self.answer_line_call(request);
                    continue;
                }
            };
            let message = tilo_actions::remote::RemoteActionMessage::Invoke(request);
            if let Err(error) = self
                .connection
                .manager()
                .try_send(CollabRequest::RemoteAction {
                    message,
                    press: None,
                })
            {
                tracing::warn!(app = self.spec.app, %error, "a press's call did not reach the dispatch");
            }
        }
        if let Some(update) = handed.ended {
            self.answer_invocation(id, update);
        }
        true
    }

    /// Ask the call by address `request`, which a press made before the dispatch had it, on the
    /// daemon's line now, and go on with the run that waits on its answer: the press has not
    /// ended, so its run waits on this call.
    #[expect(
        clippy::panic,
        reason = "a press that has not ended made the call from a run waiting on it: a call with no such run is a broken host, not a refusal anyone can act on"
    )]
    fn answer_line_call(&mut self, request: tilo_actions::remote::InvokeRequest) {
        let call = request.invocation.0.to_string();
        let Some(Child {
            run: Some(run),
            served,
            person,
            action,
            signed,
            caller,
            ..
        }) = self.children.borrow_mut().remove(&call)
        else {
            panic!("the press's call by address {call} has no run waiting on it");
        };
        let answer = asked_on_the_line(request);
        self.resume(&run, served, (person, action, signed, caller), answer);
    }

    /// Hand the broker the outcome of the invocation `id`. An answer the connection does not
    /// take leaves its invoker waiting until the broker ends the invocation with the connection:
    /// that is said here.
    ///
    /// An invocation whose device job ends it is answered there, not here: the call stays open
    /// until the job ends, and the device ends it with the job's `done:` action's outcome. The
    /// app's own answer would end the call early and leave the handler nobody to run for.
    fn answer_invocation(&self, id: u64, update: InvocationUpdate) {
        if update.is_terminal() && a_job_answers(update.invocation()) {
            return;
        }
        if let Err(error) = self
            .connection
            .manager()
            .try_send(CollabRequest::UpdateInvocation { id, update })
        {
            tracing::error!(
                app = self.spec.app,
                instance = self.spec.instance,
                id,
                %error,
                "an invocation's outcome did not reach the broker"
            );
        }
    }

    /// Answer the shell's handoff step `request`: a checkpoint writes the document's on-disk copy
    /// and is done.
    fn handoff(&self, request: &collaboration::handoff::HandoffRequest) {
        use collaboration::handoff::{HandoffReport, HandoffRequest};
        // Every write is in the store as it is made: nothing waits to be kept.
        let HandoffRequest::Checkpoint { token } = request;
        let report = HandoffReport::Done { token: *token };
        if let Err(error) = self
            .connection
            .manager()
            .try_send(CollabRequest::ReportHandoff {
                message: report.encode(),
            })
        {
            tracing::error!(
                app = self.spec.app,
                instance = self.spec.instance,
                %error,
                "a handoff step's answer did not reach the shell"
            );
        }
    }

    /// What a press of a control that names a flag field asks the document's own edit of it, found
    /// as `edit` (a box a view binds to a field and gives no action of its own): to mark the field
    /// the other way. `None` where `edit` names no document, or `field` is not a flag of it.
    fn toggled(&self, edit: &ActionAddress, field: &str) -> Option<String> {
        let host = self.instance.host()?;
        let read = host
            .read_resource(
                &tilolang_tilo::ReadAsk::of(Some(&edit.resource)),
                &host.reads_for(host.viewer()),
            )
            .ok()?;
        let package = host.package(&self.spec.app)?;
        let field = package
            .meta
            .type_named(read.get("type")?.as_str()?)?
            .fields
            .iter()
            .find(|declared| declared.id == field)?;
        let on = read.get("fields")?.get(&field.name)?.as_bool()?;
        let arguments = serde_json::json!({ "field": field.id, "value": !on });
        Some(format!(
            "{}{arguments}",
            tilo_actions::ARGUMENTS_JSON_PREFIX
        ))
    }

    /// The action `address` runs, built through the specs the window publishes: the one it names,
    /// or — where it names a field of a document instead (a box the view binds to the field and gives
    /// no action of its own) — the document's own edit of that field, found as any action on the
    /// document is, with the value a press of it gives.
    fn encode_named(
        &self,
        surface: &Surface,
        shown: &[String],
        address: &ActionAddress,
        argument: Option<&str>,
    ) -> (ActionAddress, Result<EncodedAction, tilo_actions::ApiError>) {
        let named_of = |address: &ActionAddress| {
            surface.naming(surface.addressed(shown, &address.resource), address)
        };
        let resources = named_of(address);
        let encoded = encode(&resources, address, argument);
        if encoded
            .as_ref()
            .is_err_and(|error| matches!(error, tilo_actions::ApiError::Unknown(_)))
        {
            let edit = ActionAddress {
                action: tilolang_tilo::action::EDIT_FLAG_ACTION.to_owned(),
                ..address.clone()
            };
            let resources = named_of(&edit);
            if let Some(arguments) = self.toggled(&edit, &address.action)
                && let Ok(run) = encode(&resources, &edit, Some(&arguments))
            {
                return (edit, Ok(run));
            }
        }
        (address.clone(), encoded)
    }

    /// Only the approved action on this window's own page can answer a system question.
    /// Use the broker's address and arguments, never the command the package builds.
    fn page_action<'a>(
        &self,
        invocation: tilo_actions::InvocationId,
        address: &'a ActionAddress,
        argument: Option<&'a str>,
        invoker: &ActionInvoker,
        context: Option<&ActionContext>,
    ) -> Option<(&'a str, &'a str)> {
        let context = context?;
        let approval = context.approval.as_ref()?;
        if approval.record.workspace != self.spec.workspace
            || approval.record.record.trim().is_empty()
            || context
                .invoker
                .as_ref()
                .is_some_and(|named| named != invoker)
            || (context.invoker.is_none() && !invoker.acting.direct())
        {
            return None;
        }
        if let Some(device) = &invoker.device {
            let key = hex::decode(&device.id).ok()?.try_into().ok()?;
            if *device != tilo_actions::InvokerDevice::certified(key, &device.name) {
                return None;
            }
        }
        if let Some(signed) = &context.signed {
            let statement = signed.signed.statement();
            if statement.invocation != invocation || statement.workspace != self.spec.workspace {
                return None;
            }
        }
        let page = self.instance.page_resource()?;
        let argument = argument?.strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX)?;
        (address.resource == page).then_some((address.action.as_str(), argument))
    }

    /// A private window is for its person on this device. The broker supplies
    /// the actor, any remote origin and the local device that executes a call.
    /// A grant to an agent of that person cannot stand in for the person.
    fn window_owner(&self, invoker: &ActionInvoker, context: Option<&ActionContext>) -> bool {
        if self.spec.person.is_empty()
            || tilolang_tilo::page::is_unadmitted()
            || context
                .and_then(|context| context.invoker.as_ref())
                .is_some_and(|named| named != invoker)
            || invoker.acting.direct_person() != Some(self.spec.person.as_str())
            || invoker.acting.agent_session.is_some()
            || invoker.device.is_some()
            || invoker
                .acting
                .app()
                .is_some_and(|app| app.as_str() != self.spec.app || !invoker.holds_connection)
        {
            return false;
        }
        if let Some(context) = context
            && let Some(call) = context.signed.as_ref()
        {
            return context.executing_device.as_deref()
                == Some(hex::encode(call.signed.statement().signer).as_str());
        }
        true
    }

    /// Build the action `address` names for `invoker`, through the spec the instance publishes
    /// now, and run it: building it runs it, as the invoker's step, and its writes go to the
    /// store; the host's own vocabulary is answered by the runtime, as the invoker's.
    #[allow(
        clippy::too_many_lines,
        reason = "one invocation's routing: the app's edits, its verbs, its host vocabulary and the system's link"
    )]
    fn invoke(
        &mut self,
        address: &ActionAddress,
        argument: Option<&str>,
        invoker: &ActionInvoker,
        ambient: Option<&ActionContext>,
    ) -> Result<Ran, Refused> {
        // Decide this before resolving a verb or reading any part of the surface.
        // It covers aliases, generic reads, history and the window outline too.
        if self.instance.private_page() && !self.window_owner(invoker, ambient) {
            return Err(Refused::new("permission_denied", "This page is private"));
        }
        let surface = self
            .surface
            .borrow()
            .clone()
            .ok_or_else(|| Refused::new("action_unavailable", "the app has not started yet"))?;
        let shown = self.shown();
        let by_person = invoker.acting.is_person();
        let caller = Caller::from(invoker);
        let host = self
            .instance
            .host()
            .ok_or_else(|| Refused::new("action_unavailable", "the app has not started yet"))?;
        // The directory of another window may still resolve a page or a
        // download nested under it. Check the record before even building
        // a generic edit, a history call or an action selected by its alias.
        if tilolang_tilo::meta::window_page(&self.bundle.meta).is_some()
            && !self.window_owner(invoker, ambient)
            && let Some((_, item)) = tilolang_tilo::publish::split_published(&address.resource)
            && let Some(at) = tilolang_tilo::runtime::ResourceRef::parse_id(item, String::new())
            && host.private_page_item(&at)
        {
            return Err(Refused::new("permission_denied", "This page is private"));
        }
        // An action's target can be addressable without being drawn. Page operations are
        // different: a live engine is the engine of exactly the document in this window.
        if tilolang_tilo::meta::window_page(&self.bundle.meta).is_some()
            && let Some(action) = host.published_action(&address.resource, &address.action)
            && tilolang_tilo::meta::uses_window_page(&self.bundle.meta, &action)
            && self.instance.page_resource().as_deref() != Some(address.resource.as_str())
        {
            return Err(Refused::new(
                "action_unavailable",
                "This window does not show that page",
            ));
        }
        // The system's Edit actions are the host's own, published as their own resource: the same
        // step the person's shortcut takes, carried out as the call's invoker, so a caller that
        // names the window's Undo takes back its own step.
        if address.resource == EDIT_RESOURCE {
            if self.instance.undoable().is_none() {
                return Err(Refused::new(
                    "action_unknown",
                    "this window offers no Edit actions",
                ));
            }
            take_edit(&host, &surface, address, invoker)?;
            self.store_moved();
            // What the window's next Undo and Redo would do moved with it: the record's history
            // is read again, and the Edit resource republished.
            self.instance.recheck_undoable();
            return Ok(Ran::Done(tilo_actions::ActionOutput::default()));
        }
        // The action runs as it is built: the run that builds it is the one whose writes the
        // store takes.
        CALLER.with(|slot| *slot.borrow_mut() = Some(caller.clone()));
        // Work the caller groups as one (an agent's session) is what the action's changes are
        // steps of: they say so, and a review of that work lists them.
        let run = ambient
            .and_then(|ambient| ambient.group.as_ref())
            .map(|group| tilolang_tilo::runtime::store::Run {
                id: group.id.clone(),
                title: group.label.clone().unwrap_or_default(),
                declared: group.declared_id.clone(),
            });
        // Held to the end of the invocation, whichever way it ends: what a host verb it names
        // writes after it is built (a block run) is a step of the work too.
        let _run = run.map(|run| InRun::new(&self.store, run));
        // What the action writes is told apart from what was written before it.
        let _ = self.store.take_wrote("");
        // Planning a carried action also commits its writes. A refusal from the store
        // takes precedence over the builder's generic invalid-arguments result.
        let planned = self.store.check_document_write(|| {
            host.carrying_out(&invoker.acting.by, || {
                self.encode_named(&surface, &shown, address, argument)
            })
        });
        CALLER.with(|slot| *slot.borrow_mut() = None);
        let (address, encoded) =
            planned.map_err(|error| Refused::new(error.code(), error.to_string()))?;
        let encoded = encoded.map_err(|error| Refused::new(api_code(&error), error.to_string()))?;
        if encoded.type_id == tilo_actions::resource::INVALID_ARGUMENTS_TYPE {
            return Err(Refused::new(
                "action_invalid_arguments",
                String::from_utf8_lossy(&encoded.payload),
            ));
        }
        if let Some(app) = surface.provider_of(&address, &encoded) {
            return self.hand_on(app, &address, argument);
        }
        if encoded.type_id == tilolang_tilo::action::CONTRIBUTED_ACTION_TYPE {
            // What a component the view places contributes: a document editor's find and
            // replace, answered here where the document is.
            return self
                .run_contributed(&encoded.payload, &invoker.acting.by)
                .map(Ran::Done);
        }
        if encoded.type_id == EDIT_TYPE {
            // A history verb, on the document as the invoker's own step.
            let edit: HistoryEdit =
                collab_types::history::verbs::edit_from_payload(&encoded.payload)
                    .map_err(|error| Refused::new("action_invalid_arguments", error))?;
            let resources = surface.resources(Some(&shown));
            let trees = history_trees(&resources, &address)?;
            let value = tilolang_service::edit(&host, &trees, &edit, &invoker.acting.by)
                .map_err(|error| Refused::new("action_failed", error))?;
            self.store_moved();
            return Ok(Ran::Done(tilo_actions::ActionOutput {
                value: Some(value),
                resources: Vec::new(),
            }));
        }
        if encoded.type_id == VIEW_TYPE {
            return Self::history_view(
                &surface,
                &shown,
                &address,
                &encoded.payload,
                &host,
                &self.phrases,
                &invoker.acting.by,
            )
            .map(Ran::Done);
        }
        if encoded.type_id == tilo_resource::read::TYPE {
            return self
                .read(&encoded.payload, &caller.reader())
                .map_err(|error| Refused::new("action_failed", error))
                .map(Ran::Done);
        }
        if encoded.type_id == collab_types::app_actions::ACTIVATE_OPERATION {
            self.instance.activate_window();
            return Ok(Ran::Done(tilo_actions::remote::activation_requested()));
        }
        if encoded.type_id == collab_types::app_actions::OUTLINE_OPERATION {
            let AppOutline::Outline {
                anchor, picture, ..
            } = AppOutline::from_payload(&encoded.payload)
                .map_err(|error| Refused::new("action_invalid_arguments", error.to_string()))?;
            // The window is read as it stands: what it shows is the person's to open.
            if anchor.is_some_and(|anchor| !anchor.is_empty()) {
                return Err(Refused::new(
                    "action_invalid_arguments",
                    "a tilolang window is read as it stands; open the item first",
                ));
            }
            self.instance.open_to_read();
            let mut read = crate::outline::read(&self.instance);
            if picture.unwrap_or(false)
                && let Some(fields) = read
                    .value
                    .as_mut()
                    .and_then(serde_json::Value::as_object_mut)
            {
                fields.insert(
                    OUTLINE_PICTURE_UNAVAILABLE.into(),
                    "a tilolang window is read as text: its lines are exactly what it shows, \
                     with the address of each control's action"
                        .into(),
                );
            }
            return Ok(Ran::Done(read));
        }
        if encoded.type_id == ACTION_TYPE {
            let action: DynAction = serde_json::from_slice(&encoded.payload)
                .map_err(|error| Refused::new("action_invalid_arguments", error.to_string()))?;
            if let Some(why) = self.store.take_refusal() {
                return Err(Refused::new("action_failed", why));
            }
            // What the action asked of another app, or of the app's own action the authority
            // asks a person about, went through the dispatch as a child call: the invocation
            // waits on its answer, and is answered when it comes.
            if let Some(waiting) = host.take_waiting() {
                return Ok(Ran::Waits {
                    on: waiting.on,
                    run: waiting.run,
                    action: Some(ServedAction {
                        app: action.app,
                        action: action.action_id,
                    }),
                });
            }
            // The answer names the characters it wrote: the window draws them in the writer's
            // colour, ending at the writer's caret.
            let mut output = returned(&host, &action)?;
            if let Some(wrote) = self.store.take_wrote(&action.app) {
                output.value = tilo_actions::ActionOutput::noting_wrote(output.value, &wrote);
            }
            return Ok(Ran::Done(output));
        }
        if address.resource == HOST_RESOURCE
            && encoded.type_id == <HostEffect as tilo_resource::Effect>::OPERATION
        {
            let effect = <HostEffect as tilo_resource::Effect>::from_payload(&encoded.payload)
                .map_err(|error| Refused::new("action_invalid_arguments", error.to_string()))?;
            let output = host
                .answer(effect, Some(&caller))
                .map_err(|error| Refused::new("action_failed", error))?;
            if let Some(why) = self.store.take_refusal() {
                return Err(Refused::new("action_failed", why));
            }
            return Ok(Ran::Done(output));
        }
        if encoded.type_id == <OpenEffect as tilo_resource::Effect>::OPERATION {
            let in_front = !self.unproven.get() && shows_in_front(invoker, ambient, &self.spec.app);
            return self
                .open_from_action(&encoded.payload, by_person, in_front)
                .map(Ran::Done);
        }
        if tilo_resource::share::handles(&encoded.type_id) {
            return self.shared(encoded.payload.as_slice()).map(Ran::Done);
        }
        if encoded.type_id == collab_types::app_actions::OPEN_LINK_OPERATION {
            let in_front = !self.unproven.get() && shows_in_front(invoker, ambient, &self.spec.app);
            return self
                .open_link_from_action(&encoded.payload, in_front)
                .map(Ran::Done);
        }
        Err(Refused::new(
            "action_unknown",
            format!("the tilolang host does not run `{}`", encoded.type_id),
        ))
    }

    /// Hand the call of `address`, an action a package the device provides declares, to that
    /// package's provider through the dispatch, as the app's own code calls it: the invocation
    /// being served waits on its answer, and is answered with it.
    fn hand_on(
        &self,
        app: &str,
        address: &ActionAddress,
        argument: Option<&str>,
    ) -> Result<Ran, Refused> {
        let invocation = tilo_actions::InvocationId::new();
        let request = tilo_actions::remote::InvokeRequest {
            asks: false,
            invocation,
            target: tilo_actions::remote::application_action_target(
                &self.spec.workspace,
                app,
                address.resource.clone(),
                address.action.clone(),
            ),
            argument: tilo_actions::remote::InvokeArgument::from_slot(argument),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let link = WindowLink {
            presses: Rc::clone(&self.presses),
            manager: self.connection.shared_manager(),
            local: self.connection.is_local(),
        };
        link.send(app, request)
            .map_err(|error| Refused::new("action_unavailable", error))?;
        Ok(Ran::Waits {
            on: Awaits::Call(invocation.0.to_string()),
            run: None,
            action: None,
        })
    }

    /// The link to the resource the `share-link` frame `payload` names, minted under the
    /// workspace's page as the session named it to this host: the frame is the app's own, so a
    /// person copying a link, the palette and an agent asking for one all hear the same URL.
    fn shared(&self, payload: &[u8]) -> Result<tilo_actions::ActionOutput, Refused> {
        tilolang_tilo::share::answer(payload, &self.bundle.meta.app, self.spec.link_home.as_ref())
            .map_err(|why| Refused::new("action_failed", why))
    }

    /// Show what the link the system's `open-link` carries names, by running the app's own
    /// `open_link` with it: the same path a window opened with the link takes, so a link a shell
    /// delivers reaches the app whether or not a window of it was open.
    fn open_link_from_action(
        &mut self,
        payload: &[u8],
        shows: bool,
    ) -> Result<tilo_actions::ActionOutput, Refused> {
        let collab_types::app_actions::AppLink::OpenLink { link } =
            collab_types::app_actions::AppLink::from_payload(payload)
                .map_err(|error| Refused::new("action_invalid_arguments", error.to_string()))?;
        self.run_open_link(&link, shows)
            .map_err(|why| Refused::new("action_failed", why))?;
        Ok(tilo_actions::ActionOutput::default())
    }

    fn open_from_action(
        &mut self,
        payload: &[u8],
        by_person: bool,
        shows: bool,
    ) -> Result<tilo_actions::ActionOutput, Refused> {
        // A search hit the person chose: the window shows what it names. An agent's `open`
        // opens aside ([`shows_in_front`]).
        let open = <OpenEffect as tilo_resource::Effect>::from_payload(payload)
            .map_err(|error| Refused::new("action_invalid_arguments", error.to_string()))?;
        if !shows {
            self.instance.opens_aside(open);
            return Ok(tilo_actions::ActionOutput::default());
        }
        self.instance.open_requests().borrow_mut().push(open);
        // A person who chose it comes to see it: the window showing it comes forward. An
        // agent's `open` leaves the person where they are.
        if by_person {
            self.instance.activate_window();
        }
        Ok(tilo_actions::ActionOutput::default())
    }

    /// Answer a history view of the resource `address` names: the versions the store holds of
    /// it and of what it is published with, oldest first, as many as it asks for, each with the
    /// sentence it reads as in the words of `phrases`, as `reader`, who asked, reads them.
    fn history_view(
        surface: &Surface,
        shown: &[String],
        address: &ActionAddress,
        payload: &[u8],
        host: &Host,
        phrases: &Phrases,
        reader: &tilolang_tilo::runtime::Actor,
    ) -> Result<tilo_actions::ActionOutput, Refused> {
        let view = collab_types::history::verbs::view_from_payload(payload)
            .map_err(|error| Refused::new("action_invalid_arguments", error))?;
        let resources = surface.resources(Some(shown));
        let trees = history_trees(&resources, address)?;
        let mut value = tilolang_service::history(host, &trees, &view, reader)
            .map_err(|error| Refused::new("action_failed", error))?;
        tilolang_tilo::versions::say_versions(&mut value, &resources, phrases, &phrases.locale());
        Ok(tilo_actions::ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        })
    }

    /// Answer `read` (`tilo_resource::read`) for `reader`: what the store holds that they may
    /// read, through the runtime.
    fn read(
        &self,
        payload: &[u8],
        reader: &tilolang_tilo::runtime::Actor,
    ) -> Result<tilo_actions::ActionOutput, String> {
        let args: serde_json::Value = if payload.is_empty() {
            serde_json::Value::Null
        } else {
            tilo_actions::decode_json(payload).map_err(|error| error.to_string())?
        };
        // A version read as `null` is no version: the caller read the resource as it is now.
        if args
            .get("version")
            .is_some_and(|version| !version.is_null())
        {
            return Err(
                "a past version of this app's resources is read from its versions".to_owned(),
            );
        }
        let host = self
            .instance
            .host()
            .ok_or_else(|| "the app has not started yet".to_owned())?;
        let value =
            host.answer_read_with_sources(Some(&self.bundle.meta.app), &args, reader, |_| None)?;
        Ok(tilo_actions::ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        })
    }

    /// The resources the window shows, as published ids, with the resources that hold them: a
    /// row's actions are published on its own resource, and a resource publishes with what
    /// holds it (the document's tree). What the surface a window reads is bounded by.
    fn shown(&self) -> Vec<String> {
        Self::holding(&self.instance.shown_resources())
    }

    /// `shown` with the resources that hold each of them ([`Self::shown`]).
    fn holding(shown: &BTreeSet<String>) -> Vec<String> {
        let mut out = BTreeSet::new();
        for id in shown {
            let mut held = id.as_str();
            out.insert(id.clone());
            while let Some((parent, _)) = held.rsplit_once('/') {
                if !parent.contains(':') {
                    break;
                }
                out.insert(parent.to_owned());
                held = parent;
            }
        }
        out.into_iter().collect()
    }

    /// Open the host and offer what it publishes, before its first frame runs: a host with
    /// nothing to show is opened for the callers of its actions, and a call that started it is
    /// answered once it is open rather than once its first frame settles. A window's opener
    /// runs the first half of its frame here, so what it offers already carries the document the
    /// window shows and the actions offered on it; what the store holds of that document is
    /// read off the frames that follow.
    pub fn offer(&mut self) {
        self.instance.open_host();
        if self.spec.shows == Shows::View {
            // The first half of a frame: the root view opens, and what it shows is what is
            // offered. It sends the window its first tree too, so the frame that follows draws
            // the document the actions are offered on.
            self.instance.sync();
        }
        self.publish();
    }

    /// Publish what the instance offers, when it changed since the broker last took it: the app's
    /// own surface, and the system Edit actions beside it.
    fn publish(&mut self) {
        if self.instance.resuming_page() || self.surface.borrow().is_none() {
            return;
        }
        self.publish_surface();
        self.publish_edit();
    }

    /// Publish the app's surface, when it changed since the broker last took it.
    fn publish_surface(&mut self) {
        let Some(surface) = self.surface.borrow().clone() else {
            return;
        };
        // What the store moved since the publication last read it, before what the surface is
        // built from is read off it: a document that came to exist is an input as much as one
        // that changed. A write a run made may reach the store after the frame that published
        // what it offered then, and a publication that listened only to the frame's own moves
        // would leave that document, and the verbs its root offers, out of the surface and the
        // catalogue until something else moved.
        surface.update();
        // Nothing the surface is built from changed since the broker took it: a keystroke into
        // a field nothing published reads, and every turn that changed nothing, cost no more
        // with ten thousand documents or items than with one. What the window shows is read
        // once a frame: reading it builds a reference to each row it shows.
        let rows = self.instance.shown_resources();
        let shown = Self::holding(&rows);
        let inputs = surface.inputs(&shown);
        let whole = (inputs.0, inputs.1.clone(), inputs.2);
        if self.directory_from.as_ref() != Some(&whole) {
            self.directory_from = Some(whole);
            self.directory_behind = true;
        }
        if self
            .published_from
            .as_ref()
            .is_some_and(|(from, at)| Rc::ptr_eq(from, &surface) && *at == inputs)
        {
            return;
        }
        if self.relabel(&surface, &rows, inputs.clone()) {
            return;
        }
        let _phase = tilo_resource::profiling::Phase::start("tl.host.publish");
        let descriptors = match self.survey(&surface, &inputs, &rows, &shown) {
            Ok(descriptors) => descriptors,
            Err(violations) => {
                self.refuse(violations);
                return;
            }
        };
        self.refused.clear();
        // The directory is built when a caller asks for it: what the surface holds is the
        // snapshot's input, not the answer to a question nobody asked.
        if self
            .published
            .as_ref()
            .is_some_and(|(held, _)| Rc::ptr_eq(held, &descriptors) || *held == descriptors)
        {
            self.published_from = Some((surface, inputs));
            return;
        }
        let prior = self
            .published
            .as_ref()
            .map(|(held, state)| (state, held.as_slice()));
        // A surface the broker holds nothing of is sent as a reset, which clears what it holds of
        // the Edit resource too: that resource is offered again once the app's surface is.
        if prior.is_none() {
            *surface.edit.borrow_mut() = EditPublished::default();
        }
        let (delta, state) = SurfacePublication::next(prior, &descriptors);
        if delta.is_empty() || self.send_surface(delta) {
            self.published = Some((descriptors, state));
            self.published_from = Some((surface, inputs));
        } else {
            // A surface the connection did not take is offered again on the next frame, whole:
            // the window took this change, and what the broker holds is older.
            self.published = None;
            self.published_from = None;
        }
    }

    /// Publish the system Edit actions the instance offers for the broker, as one resource of its
    /// own: whether the person's Undo and Redo would take back or bring back a step, as its
    /// window's chrome shows them. Their availability is the state the instance already keeps, so
    /// a change costs that one resource, whatever the app publishes.
    fn publish_edit(&mut self) {
        let Some(surface) = self.surface.borrow().clone() else {
            return;
        };
        let undoable = self.instance.undoable();
        if surface.edit.borrow().is_published_with(undoable) {
            return;
        }
        let spec = undoable.map(|(undo, redo)| {
            edit_resource(&UndoStatus {
                can_undo: undo,
                can_redo: redo,
                ..UndoStatus::default()
            })
        });
        let descriptors = spec.as_ref().map_or_else(Vec::new, |spec| {
            tilo_actions::api::survey(std::slice::from_ref(spec))
        });
        let (delta, state) = {
            let edit = surface.edit.borrow();
            let prior = (&edit.publication, edit.descriptors.as_slice());
            SurfacePublication::next(Some(prior), &descriptors)
        };
        let mut edit = surface.edit.borrow_mut();
        if delta.is_empty() || self.send_surface(delta) {
            edit.publication = state;
            edit.descriptors = descriptors;
            edit.undoable = undoable;
            edit.published = true;
        } else {
            // The broker did not take it: offered again on the next turn, which the window took
            // as well.
            edit.published = false;
        }
    }

    /// What the surface `surface` surveys into for the resources `shown` the window reaches (its
    /// `rows` with what holds them), from `inputs`: one read of the surface for what a window
    /// shows, and, when the window comes back to a scene it showed before, the survey it kept of
    /// it. `Err` with the violations that refuse the surface.
    fn survey(
        &mut self,
        surface: &Rc<Surface>,
        inputs: &SurfaceInputs,
        rows: &BTreeSet<String>,
        shown: &[String],
    ) -> Result<Rc<Vec<ActionDescriptor>>, Vec<tilo_actions::ContractViolation>> {
        let key = (surface.generation, inputs.clone());
        if let Some(descriptors) = self.surveyed.get(&key) {
            return Ok(Rc::clone(descriptors));
        }
        let resources = surface.resources(Some(shown));
        let mut handlers: HashSet<String> = HashSet::from([
            <HostEffect as tilo_resource::Effect>::OPERATION.to_owned(),
            <OpenEffect as tilo_resource::Effect>::OPERATION.to_owned(),
            VIEW_TYPE.to_owned(),
            EDIT_TYPE.to_owned(),
            tilo_resource::read::TYPE.to_owned(),
            collab_types::app_actions::ACTIVATE_OPERATION.to_owned(),
            // The system's own verbs every resource with a view offers, which this host mints
            // ([`tilolang_tilo::share`]) rather than the app.
            tilo_resource::share::SHARE_TYPE.to_owned(),
            tilo_resource::share::SHARE_INVITE_TYPE.to_owned(),
            // The link into an app that opens links, which this host answers by running the
            // app's own `open_link` ([`Self::open_link_from_action`]).
            collab_types::app_actions::OPEN_LINK_OPERATION.to_owned(),
            // What the window shows, read as lines (`crate::outline`).
            collab_types::app_actions::OUTLINE_OPERATION.to_owned(),
        ]);
        // What a provider's own actions encode as is the provider's to answer: this host hands
        // them on, so it declares the handlers they name.
        for resource in &resources {
            for action in &resource.actions {
                if let Some(operation) = &action.operation_type {
                    handlers.insert(operation.clone());
                }
            }
        }
        let registry = tilo_actions::ActionRegistry::with(tilolang_tilo::action::register_actions);
        let violations = tilo_actions::validate_surface(&resources, &registry, &handlers);
        if !violations.is_empty() {
            return Err(violations);
        }
        let mut descriptors = tilo_actions::api::survey(&resources);
        // The broker chooses a live publisher of the exact address. A windowless instance
        // publishes its whole library and could otherwise take an agent's call for a page
        // that another window serves. The directory still describes the complete library.
        if let Some(page) = tilolang_tilo::meta::window_page(&self.bundle.meta) {
            use tilolang_tilo::meta::MetaExt as _;
            let kind = self.bundle.meta.kind_of(&page.name);
            let current = self.instance.page_resource();
            descriptors.retain(|action| {
                action.resource_kind != kind
                    || current.as_deref() == Some(action.address.resource.as_str())
                    || action.address.action == collab_types::app_actions::OPEN
            });
        }
        self.answer_what_the_window_shows(rows, &mut descriptors);
        self.apply_document_verdicts(&mut descriptors);
        if self.surveyed.len() >= SURVEYED
            && let Some(oldest) = self.surveyed.keys().next().cloned()
        {
            self.surveyed.remove(&oldest);
        }
        let descriptors = Rc::new(descriptors);
        self.surveyed.insert(key, Rc::clone(&descriptors));
        Ok(descriptors)
    }

    /// Refuse the surface the violations name: the directory is told none, and the window holds
    /// none of what it offered.
    fn refuse(&mut self, violations: Vec<tilo_actions::ContractViolation>) {
        for violation in &violations {
            tracing::error!(
                address = %violation.address,
                reason = %violation.reason,
                "refusing to publish an invalid resource/action surface"
            );
        }
        // A stale catalogue that looks valid is worse than none.
        self.directory.withdraw();
        self.directory_read = None;
        self.directory_behind = false;
        self.directory_from = None;
        if self.published.is_none() {
            // The window may hold a surface the broker did not take: it holds none now.
            say_surface(
                &mut self.instance,
                &SurfaceDelta {
                    reset: true,
                    ..SurfaceDelta::default()
                },
            );
        }
        if self
            .published
            .as_ref()
            .is_some_and(|(held, _)| !held.is_empty())
        {
            let (delta, state) = SurfacePublication::next(
                self.published.as_ref().map(|(d, s)| (s, d.as_slice())),
                &[],
            );
            if self.send_surface(delta) {
                self.published = Some((Rc::default(), state));
                self.published_from = None;
            }
        }
        // The window and the broker hold none of the surface: the Edit resource is offered
        // again with the next surface, so a call reaches the window that replaces this one.
        if let Some(surface) = self.surface.borrow().clone() {
            *surface.edit.borrow_mut() = EditPublished::default();
        }
        self.refused = violations;
    }

    /// Run the next action the person chose at the window as their own step: the same api an
    /// invocation the broker delivered for them takes, so the action runs for them however it
    /// reached the app. One a frame, so what a press opened is sent, and the window hears it
    /// ran, before the press after it ([`tilolang_tilo::instance::Instance::show_ran`]).
    /// Whether there was one.
    fn chosen(&mut self) -> bool {
        let Some(tilolang_tilo::instance::Chosen {
            fired: press,
            address,
            argument,
            by,
        }) = self.instance.take_chosen()
        else {
            return false;
        };
        let serial = match by {
            InvokedBy::Pressed(serial) => Some(serial),
            InvokedBy::Unproven => None,
        };
        // A check the project's host approved runs for an invocation the workspace holds, which
        // its invoker can follow and stop: the press goes through the dispatch, and the check
        // runs when the broker delivers it back.
        if address.action == tilo_action_services::approved_checks::ACTION_ID {
            self.dispatch_press(&address, argument.as_deref(), serial);
            self.instance.asked_ran();
            self.instance.press_ran(press);
            return true;
        }
        // A call no press of the person's proves (made while the window handled no input of
        // theirs: a program's act on the window, an accessibility action) is not theirs to run
        // here: it goes through the dispatch as the app's own call, which asks them first, and
        // runs when the broker delivers it back once they said yes. A call the window serves
        // (a page reader's) is that call's already. An instance with no broker (a disabled
        // manager: the app's own document on this device alone) has nowhere to send it: it runs
        // below as its caller's call, which no one admitted, so what asks does not run.
        if by == InvokedBy::Unproven
            && !self.connection.is_local()
            && self.store.serving().is_none()
        {
            let opens_what_it_made = self.is_primary(&address);
            self.instance.asked_ran();
            // The window's press waits for the person's answer: their yes delivers the call,
            // which finishes it as the call of a press they made ([`Self::serve`]); anything else
            // ends it here.
            match self.ask_unpressed(&address, argument.as_deref()) {
                Some(call) => self.presses.borrow_mut().ask(
                    call,
                    presses::AskedPress {
                        fired: press,
                        opens_what_it_made,
                    },
                ),
                None => self.instance.press_ran(press),
            }
            return true;
        }
        // The press is a call of its own: it runs here now, as that call, and the dispatch hears
        // of it first, so the changes it writes are read as the call's they are, by the person
        // who pressed.
        let invoker = ActionInvoker::person(self.spec.person.clone());
        let call = self.press_line().begin(&address, serial);
        if let Some(invocation) = call {
            self.announce_press(
                invocation,
                &address,
                tilo_actions::remote::InvokeArgument::from_slot(argument.as_deref()),
            );
        }
        // A press the window proved is the person's act, as a press in the app's view is: what
        // its action confirms on a press waits for their yes, and what its code calls runs as
        // theirs ([`tilolang_tilo::page::answering`]). Only the compositor's serial proves a
        // press: a call with none on a window with no workspace is its caller's, decided as one
        // nobody admitted ([`tilolang_tilo::page::unadmitted`]).
        self.unproven.set(serial.is_none());
        let ran = if serial.is_none() && self.connection.is_local() {
            tilolang_tilo::page::unadmitted(|| {
                self.invoke(&address, argument.as_deref(), &invoker, None)
            })
        } else {
            tilolang_tilo::page::answering((None, serial.is_some()), || {
                self.invoke(&address, argument.as_deref(), &invoker, None)
            })
        };
        self.unproven.set(false);
        // What the press wrote before its action waits on an answer stands on screen while it
        // waits: the views hear those fields now, and a run that fails tells them again as it
        // takes the writes back.
        if matches!(&ran, Ok(Ran::Waits { .. })) {
            self.store.tell_written();
        }
        if call.is_some() {
            self.press_line().end();
        }
        // What the press was asked under is the window's again.
        self.instance.asked_ran();
        if let Some(invocation) = call {
            let outcome = match &ran {
                Ok(Ran::Done(output)) => PressRan::Done(output.clone()),
                Ok(Ran::Waits { on, run, action }) => PressRan::Waits {
                    on: on.clone(),
                    run: run.clone(),
                    action: action.clone(),
                },
                Err(refused) => PressRan::Failed(refused.clone()),
            };
            self.press_ran(invocation, outcome);
        }
        match ran {
            // A press that ran as a call waits as that call, kept with the rest of it.
            Ok(Ran::Waits { .. }) if call.is_some() => {}
            // A press no serial proves that runs here (a program's act on a window with no broker,
            // an accessibility action, a press on a page served to another's call) is no press of
            // the person's: what it made opens aside.
            Ok(Ran::Done(output)) if serial.is_none() => {
                if self.is_primary(&address)
                    && let Some(made) = output.resources.first()
                {
                    self.instance.opens_aside(OpenEffect::Open {
                        anchor: made.clone(),
                    });
                }
            }
            // The person pressed it at the window.
            Ok(Ran::Done(output)) => self.show_answer(&address, &output, true, Some(press)),
            // It calls another app and waits on the answer: the run goes on when it comes. A
            // press answers nobody, so nothing is answered for it; what it made shows as this
            // press's then.
            Ok(Ran::Waits { on, run, .. }) => {
                if let Some(run) = &run {
                    // An unproven press keeps no press of the person's: what it made opens aside.
                    let press = if serial.is_some() { press } else { 0 };
                    self.keep_press(run, Some((press, self.is_primary(&address))));
                }
                self.waiting(on, run, None, (None, None, None, None));
            }
            Err(refused) => self.instance.failed(refused.message),
        }
        // What the press queued outside the workspace waits as a declared effect, and the
        // instance settles it on its next frame, as it does a delivered invocation's: a press
        // that only reaches outside (Check now) writes nothing else that would wake it.
        self.instance.commit_planned();
        // The press ran: once it is in the document this frame sends what it opened, then tells
        // the window it ran, so what the person typed after it goes there.
        self.instance.press_ran(press);
        true
    }

    /// Send the person's press of `serial` of `address` with `argument` through the dispatch, as
    /// the app's call of its own action: the broker admits it as theirs and delivers it back to
    /// run.
    fn dispatch_press(
        &mut self,
        address: &ActionAddress,
        argument: Option<&str>,
        serial: Option<u32>,
    ) {
        use tilo_actions::remote::InvokeArgument;
        let given = argument.map_or("{}", |given| {
            given
                .strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX)
                .unwrap_or(given)
        });
        let arguments = match serde_json::from_str::<serde_json::Value>(given) {
            Ok(serde_json::Value::Object(arguments)) => arguments,
            Ok(other) => {
                self.instance.failed(format!(
                    "The check's arguments are not named values: {other}"
                ));
                return;
            }
            Err(error) => {
                self.instance
                    .failed(format!("The check's arguments could not be read: {error}"));
                return;
            }
        };
        if self
            .dispatch_own(address, InvokeArgument::Json(arguments), false, serial)
            .is_none()
        {
            self.instance
                .failed("The workspace could not be reached to run the check".to_owned());
        }
    }

    /// The person answered the call `call` the window asked them about for a press of theirs
    /// ([`Self::chosen`]): that press ran, or ended with nothing run, and the turn shows what it
    /// made once it is in the document, then tells the window it ran ([`Self::turn`]). What it
    /// adds is told from what was added before it, as for a press. The press, when it was one.
    fn asked_ended(&mut self, call: tilo_actions::InvocationId) -> Option<presses::AskedPress> {
        let asked = self.presses.borrow_mut().asked_ended(call)?;
        let _ = self.store.take_inserted();
        self.instance.press_ran(asked.fired);
        Some(asked)
    }

    /// The call a delivery of `invocation` with `context` answers: the call the window asked the
    /// person about, which their yes names as its record, so a delivery that comes as a call of
    /// its own is still that press's; else `invocation` itself.
    fn asked_call(
        &self,
        invocation: tilo_actions::InvocationId,
        context: Option<&tilo_actions::ActionContext>,
    ) -> tilo_actions::InvocationId {
        context
            .and_then(|context| context.approval.as_ref())
            .and_then(|approval| {
                let id = approval
                    .record
                    .record
                    .strip_prefix(tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER)?
                    .strip_prefix('/')?;
                tilo_failure::ignored!(
                    "a record that names no call is no call the window asked about",
                    id.parse::<tilo_actions::InvocationId>().ok()
                )
            })
            .filter(|call| self.presses.borrow().is_asked(*call))
            .unwrap_or(invocation)
    }

    /// Show what the window's press `asked` made, run once the person said yes, as what a press
    /// of theirs made shows: what it wrote is a change of the store, and it opens for that press.
    /// Whether the call was such a press.
    fn shows_asked(
        &mut self,
        asked: Option<&presses::AskedPress>,
        output: &tilo_actions::ActionOutput,
    ) -> bool {
        let Some(asked) = asked else {
            return false;
        };
        self.store_moved();
        for anchor in output.resources.iter().cloned() {
            if asked.opens_what_it_made {
                self.instance.opens_what_it_made(asked.fired, anchor);
            } else {
                self.instance.shows_what_it_made(asked.fired, anchor);
            }
        }
        true
    }

    /// Send the call of `address` with `argument` no press of the person's proves through the
    /// dispatch, as the app's own call that asks them first: it runs when the broker delivers it
    /// back, once they said yes.
    /// The call that asks, when it went.
    fn ask_unpressed(
        &mut self,
        address: &ActionAddress,
        argument: Option<&str>,
    ) -> Option<tilo_actions::InvocationId> {
        let argument = tilo_actions::remote::InvokeArgument::from_slot(argument);
        let call = self.dispatch_own(address, argument, true, None);
        if call.is_none() {
            self.instance
                .failed("The workspace could not be reached to ask you first".to_owned());
        }
        call
    }

    /// Send the app's own call of its action `address` with `argument` through the dispatch,
    /// asking the person first where `asks`, as the press of `serial`. The call, when it went.
    fn dispatch_own(
        &self,
        address: &ActionAddress,
        argument: tilo_actions::remote::InvokeArgument,
        asks: bool,
        serial: Option<u32>,
    ) -> Option<tilo_actions::InvocationId> {
        use tilo_actions::remote::{InvokeRequest, RemoteActionMessage};
        let request = InvokeRequest {
            asks,
            invocation: tilo_actions::InvocationId::new(),
            target: tilo_actions::remote::application_action_target(
                &self.spec.workspace,
                &self.spec.app,
                address.resource.clone(),
                address.action.clone(),
            ),
            argument,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let call = request.invocation;
        self.connection
            .manager()
            .send(CollabRequest::RemoteAction {
                message: RemoteActionMessage::Invoke(request),
                press: serial,
            })
            .then_some(call)
    }

    /// Whether the app declares the action `address` names `primary`: what it made is the
    /// person's own new item, which opens as a page of its own when they press it, at the window
    /// or on the system's surfaces ([`Self::show_answer`]).
    fn is_primary(&self, address: &ActionAddress) -> bool {
        self.instance
            .host()
            .and_then(|host| host.published_action(&address.resource, &address.action))
            .is_some_and(|action| tilolang_tilo::surface::is_primary(&action))
    }

    /// An action returning a window's page needs an engine, including when invoked through
    /// the action API. Incidental inserts made during an action are not a request to open one.
    fn returns_page(&self, address: &ActionAddress) -> bool {
        tilolang_tilo::meta::window_page(&self.bundle.meta).is_some()
            && self
                .instance
                .host()
                .and_then(|host| host.published_action(&address.resource, &address.action))
                .is_some_and(|action| {
                    tilolang_tilo::meta::returns_window_page(&self.bundle.meta, &action)
                })
    }

    /// Publish a change to the surface that moved only labels (a note's title typed into) as
    /// those resources alone: their descriptors patched, and a delta of them, at the cost of
    /// what changed whatever the notebook. `inputs` are the surface's ([`Surface::inputs`]).
    /// Whether this turn's publishing is done; when the surface changed in more than labels
    /// since the broker took it, the caller builds it whole.
    ///
    /// Nothing is validated again: no rule reads a label. A change no label moved with is done
    /// here too when it read nothing an action offered on the window's rows reads either (a note's
    /// body typed into). When it did reach one, what the app says of those actions — what it is
    /// called there, the icon beside it and whether it can run — is read again and patched into
    /// the descriptors held here, since that is not a label and the change may have moved it (a
    /// task checked off, and `Clear done` can run now): the notebook is not read again for it.
    fn relabel(
        &mut self,
        surface: &Rc<Surface>,
        rows: &BTreeSet<String>,
        inputs: SurfaceInputs,
    ) -> bool {
        let Some((from, taken)) = &self.published_from else {
            return false;
        };
        if !Rc::ptr_eq(from, surface) || taken.1 != inputs.1 || taken.3 != inputs.3 {
            return false;
        }
        let Some(labels) = surface.publications.borrow().labels_since(taken.0) else {
            return false;
        };
        let answered = self.forget_answers();
        if labels.is_empty() && !answered {
            self.published_from = Some((Rc::clone(surface), inputs));
            return true;
        }
        let Some((held, mut state)) = self.published.take() else {
            return false;
        };
        if labels
            .iter()
            .any(|(resource, _)| state.indices(resource).is_none())
        {
            self.published = Some((held, state));
            return false;
        }
        // The survey the patched descriptors were read of stands for inputs no publication reads
        // again: they are patched in place rather than copied.
        self.surveyed.retain(|_, kept| !Rc::ptr_eq(kept, &held));
        // What the answers were read of, to send only the resources whose descriptors moved.
        let before = answered.then(|| Rc::clone(&held));
        let mut descriptors = Rc::unwrap_or_clone(held);
        let _phase = tilo_resource::profiling::Phase::start("tl.host.relabel");
        for (resource, label) in &labels {
            for index in state.indices(resource).unwrap_or_default() {
                if let Some(descriptor) = descriptors.get_mut(*index) {
                    descriptor.resource_label.clone_from(label);
                }
            }
        }
        self.directory_behind = true;
        if answered {
            self.answer_what_the_window_shows(rows, &mut descriptors);
            // What the device refuses on a document that holds its own keys is read again with
            // the rest, as a surface read whole reads it.
            self.apply_document_verdicts(&mut descriptors);
            self.apply_document_verdicts(&mut descriptors);
        }
        let published = if let Some(before) = &before {
            let (delta, state) =
                SurfacePublication::next(Some((&state, before.as_slice())), &descriptors);
            Some((delta, state))
        } else {
            let changed: Vec<&str> = labels
                .iter()
                .map(|(resource, _)| resource.as_str())
                .collect();
            state
                .relabel(&descriptors, &changed)
                .map(|delta| (delta, state))
        };
        let Some((delta, state)) = published else {
            // What the broker holds of these resources is unknown: the caller reads the surface
            // whole this turn, as a reset.
            self.published = None;
            self.published_from = None;
            return false;
        };
        if !delta.is_empty() && !self.send_surface(delta) {
            // What the broker holds is no longer what was patched: a later turn sends the
            // surface whole, as a reset.
            self.published = None;
            self.published_from = None;
            return true;
        }
        self.published = Some((Rc::new(descriptors), state));
        self.published_from = Some((Rc::clone(surface), inputs));
        true
    }

    /// Hand the window and the broker `delta` of the instance's surface. Whether the broker took
    /// it: a document on this device alone has no broker, and its window's catalogue is all there
    /// is to publish to. The window takes it whether or not the broker does: a surface the broker
    /// did not take is sent again whole, which the window takes as well.
    fn send_surface(&mut self, delta: SurfaceDelta) -> bool {
        say_surface(&mut self.instance, &delta);
        self.connection.is_local()
            || self
                .connection
                .manager()
                .send(CollabRequest::PublishActionSurface { delta })
    }

    /// What the instance holds is in the store as it is written: nothing waits as it ends.
    pub fn flush(&mut self) {}

    /// The window closed, and its page with it: every call raised for what the page waited on is
    /// withdrawn, so its person is asked no more, and what closing a window of what it showed
    /// does runs ([`Instance::window_closed`]).
    pub fn window_closed(&mut self) {
        let connection = &self.connection;
        self.page_prompts
            .withdraw_all(|request| connection.manager().send(request));
        // Its window is gone: the invocations the device addresses to the app now belong to the
        // window that replaces it, or to an instance the device starts with no window. This one
        // takes no more of them, while the runs it already made finish, so a window's close never
        // leaves a connection the device keeps handing work to with no window to answer it.
        if let Err(error) = self.connection.manager().stop_invocations() {
            tracing::debug!(%error, "an instance whose window closed takes invocations on");
        }
        // A disconnect during handover is not the person closing the retained
        // window. An old host that lost its broker cannot release its page either.
        if !self.instance.resuming_page()
            && (self.instance.page_resource().is_none()
                || self.connection.is_local()
                || self.current_page_route())
        {
            self.instance.window_closed();
        }
    }

    /// Whether this instance takes the invocations the device addresses to its app's document:
    /// `false` once its window closed, whose replacement takes them, while what it already runs
    /// finishes.
    #[must_use]
    pub fn takes_invocations(&self) -> bool {
        !self.instance.resuming_page() && !self.connection.manager().invocations_stopped()
    }

    /// Whether the instance still owns a press, a call it made, or a job it runs itself.
    #[must_use]
    pub fn waits_on_calls(&self) -> bool {
        self.presses.borrow().any_open()
            || !self.children.borrow().is_empty()
            || self.step_jobs_waiting()
            || self.invocations.owes_step_callback()
    }

    /// What the workspace's document of each person's own state holds, as this instance holds it.
    #[must_use]
    pub fn personal(&self) -> &tilolang_tilo::personal::PersonalState {
        self.personal.state()
    }
}

/// How long one ask of how a call stands waits while the call has not moved: as long as the
/// dispatch holds one ([`tilo_actions::remote::MAX_REMOTE_WAIT`]).
const FOLLOW_MS: u32 = 10_000;

/// Where the runtime sends the calls an app makes of another app's action, or of its own action
/// the authority asks a person about first: what this host answers itself, and every other call
/// through the dispatch at once, as a child of the invocation being served; the run that made it
/// waits on the answer ([`Hosted::answered`]).
struct Apis {
    /// The calls the dispatch answers, sent on the instance's connection.
    calls: Dispatched<WindowLink>,
    /// The person's presses the dispatch has not handed back: a call by address one makes waits
    /// for that, as a call on the window's connection does.
    presses: Rc<RefCell<Presses>>,
    /// The platform packages this window reads: their resources are no records here, and what a
    /// view changes of one runs where the session serves it, before the calling action goes on.
    platform: Rc<RefCell<Roots>>,
    /// Where this app's own preferences are published (`settings/apps/<app>`), when it declares
    /// any: a field set on them is that field's setter in the settings service.
    prefs: Option<String>,
    /// The resources the window's views read another window's state of, which each frame
    /// follows so a view runs again when it moves.
    shown_asked: Rc<RefCell<BTreeSet<String>>>,
    /// What the person's own record keeps of a resource's state now, read as this app.
    shown_read: ShownRead,
}

/// Reads what the person's record keeps of a resource's state, as the app asking: `Ok(None)`
/// when no window keeps one, and the refusal when the asking app may not read it.
type ShownRead = Rc<dyn Fn(&str, &str) -> Result<Option<Json>, String>>;

/// The instance's connection, as the calls its runtime makes reach the dispatch: each continues
/// the invocation the broker is serving on this thread, decided as its caller's.
struct WindowLink {
    /// The person's presses the dispatch has not handed back: a call one makes waits for that.
    presses: Rc<RefCell<Presses>>,
    /// The instance's connection, to send the call on.
    manager: Rc<RefCell<collaboration::CollaborationManager>>,
    /// The connection has no broker: a window with no workspace, whose asked calls reach no
    /// dispatch to keep them.
    local: bool,
}

impl CallLink for WindowLink {
    fn asks_reach_a_person(&self) -> bool {
        !self.local
    }

    fn send(
        &self,
        app: &str,
        mut request: tilo_actions::remote::InvokeRequest,
    ) -> Result<(), String> {
        // The call continues the invocation the broker is serving on this thread, decided as
        // its caller's. A call the authority asks a person about goes the same way: the
        // dispatch keeps it as its invocation record, asked, and answers once they have
        // (`delegate::Invocation::Action::asks`).
        let served = SERVING.with(|served| served.borrow().clone());
        request.on_behalf_of = served.as_ref().map(|served| served.invocation);
        tracing::debug!(
            to = app,
            provider = %request.target.provider,
            resource = %request.target.address.resource,
            action = %request.target.address.action,
            on_behalf_of = served
                .as_ref()
                .map(|served| served.invocation.0.to_string()),
            person = served.as_ref().and_then(|served| served.person.as_deref()),
            "a child call goes through the dispatch"
        );
        // A call a press makes before the dispatch has the press goes once it does, so the
        // dispatch knows what it continues.
        let provider = request.target.provider.clone();
        let request = match &served {
            Some(served) => match self
                .presses
                .borrow_mut()
                .hold(served.invocation, presses::Held::Window(request))
            {
                presses::Holding::Send(held) => Some((*held).into_request()),
                presses::Holding::Kept => {
                    tracing::debug!(
                        press = %served.invocation.0,
                        %provider,
                        "a child call waits for the dispatch to hand the press back"
                    );
                    None
                }
                presses::Holding::Refused(refusal) => return Err(refusal),
            },
            None => Some(request),
        };
        if let Some(request) = request {
            let press = tilo_ui_base::press::take_for(&request);
            let message = tilo_actions::remote::RemoteActionMessage::Invoke(request);
            self.manager
                .borrow_mut()
                .try_send(CollabRequest::RemoteAction { message, press })
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

impl Apis {
    /// What this host answers of a call before the dispatch has it: one of its own preferences'
    /// setters, and a platform app's resource the session's services read.
    fn answered_here(&self, invocation: &Invocation) -> Option<Invoked> {
        // The app's preferences are its section in the settings service
        // (`settings/apps/<app>`): a control bound to one invokes that field's setter, the same
        // change Settings makes, recorded in the settings' history. No app reaches another's.
        if let Some(own) = self.prefs.as_deref() {
            let app = own.strip_prefix("settings/apps/").unwrap_or(own).to_owned();
            let target = match invocation {
                Invocation::Action {
                    target: Some(target),
                    ..
                }
                | Invocation::Edit { target, .. } => Some(target),
                Invocation::Action { .. } => None,
            };
            if let Some(target) = target {
                if let Some(refusal) =
                    tilolang_tilo::platform_apps::refuse_foreign_prefs(&target.id_string(), &app)
                {
                    return Some(Invoked::Refused(refusal));
                }
                if target.id_string() == own
                    && let Invocation::Edit { field, value, .. } = invocation
                {
                    let (verb, arguments) =
                        tilolang_tilo::platform_apps::prefs_setter(field, value);
                    return Some(
                        match self.platform.borrow().invoke(own, &verb, &arguments) {
                            Ok(()) => Invoked::Done(tilolang_tilo::runtime::Value::Unit),
                            Err(refusal) => {
                                tracing::warn!(
                                    resource = own,
                                    setter = verb,
                                    %refusal,
                                    "a preference's setter was refused"
                                );
                                Invoked::Refused(refusal)
                            }
                        },
                    );
                }
            }
        }
        // A platform app's resource is answered by the session's services, and its refusal is
        // the calling action's result, not a change that lands later as a reading.
        if let Some((app, resource, action, tilo_actions::remote::InvokeArgument::Json(arguments))) =
            api_ask(invocation)
            && self.platform.borrow().reads(&app)
        {
            use tilolang_tilo::runtime::Value;
            return Some(
                match self
                    .platform
                    .borrow()
                    .invoke(&resource, &action, &arguments)
                {
                    Ok(()) => Invoked::Done(Value::Unit),
                    Err(refusal) => Invoked::Refused(refusal),
                },
            );
        }
        None
    }
}

impl Invoker for Apis {
    fn asks_reach_a_person(&self) -> bool {
        self.calls.asks_reach_a_person()
    }

    fn invoke(&self, invocation: &Invocation) -> Invoked {
        if let Some(answer) = self.answered_here(invocation) {
            return answer;
        }
        self.calls.invoke(invocation)
    }

    /// One action at the settled address, called on the daemon's line. It continues the
    /// invocation this thread serves, decided as its caller's, as a child call does; with none
    /// being served it is this app's own. A press the dispatch has not handed back keeps the
    /// call until it does, so the dispatch knows the press it continues: the run waits for it
    /// ([`Hosted::handed_back`]).
    fn call(&self, address: &str, arguments: &Json) -> Invoked {
        let Some(arguments) = arguments.as_object().cloned() else {
            return Invoked::Refused(
                "`call` takes its arguments as one object, by name".to_owned(),
            );
        };
        let mut request = tilo_actions::remote::InvokeRequest::at_path(address, arguments);
        request.on_behalf_of =
            SERVING.with(|served| served.borrow().as_ref().map(|s| s.invocation));
        let request = match request.on_behalf_of {
            Some(served) => {
                let call = request.invocation.0.to_string();
                match self
                    .presses
                    .borrow_mut()
                    .hold(served, presses::Held::Line(request))
                {
                    presses::Holding::Send(held) => (*held).into_request(),
                    presses::Holding::Kept => return Invoked::Pending(call),
                    presses::Holding::Refused(refusal) => return Invoked::Refused(refusal),
                }
            }
            None => request,
        };
        asked_on_the_line(request)
    }

    /// What the window showing `address` keeps of its `state`, from the person's record: only
    /// the shell, the app itself, and an app that uses it may read it.
    fn state_shown(&self, address: &str, state: &str) -> Result<Option<Json>, String> {
        let found = (self.shown_read)(address, state)?;
        self.shown_asked.borrow_mut().insert(address.to_owned());
        Ok(found)
    }
}

/// What the daemon answers the call by address `request` on this process's line, as the run that
/// made it reads it: its value, or why it did not run.
fn asked_on_the_line(request: tilo_actions::remote::InvokeRequest) -> Invoked {
    match crate::daemon_line::ask(request) {
        Ok(answer) => Invoked::Done(tilolang_tilo::runtime::Value::Json(Box::new(answer))),
        Err(refusal) => Invoked::Refused(refusal),
    }
}

/// Every package this app may call, by app, in the workspace it calls them in: what a child call
/// is built from. A package a registered provider publishes is called at the addresses it
/// registered (`provided`).
fn callees_of(
    bundle: &Bundle,
    workspace: &str,
    provided: &[tilo_actions::remote::ProvidedPackage],
) -> Callees {
    let mut callees = Callees {
        apps: bundle
            .imports
            .iter()
            .map(|import| &import.meta)
            .chain([&bundle.meta])
            .map(|meta| (meta.app.clone(), meta.clone()))
            .collect(),
        workspace: Some(workspace.to_owned()),
        ..Default::default()
    };
    // The platform's packages the app uses, which this process has no module for: what the
    // registry's own verbs (`tilo.actions`) are declared by, and what their answers read as.
    for app in &bundle.meta.uses {
        if let Ok(meta) = tilolang_tilo::platform::platform_package(app) {
            callees.apps.insert(app.clone(), meta);
        }
    }
    callees.provide(provided);
    callees
}

/// What a view or an action of this window asks of another app's api: the app, the resource,
/// the action's name and its arguments as the api takes them. `None` for an invocation that
/// names no target.
fn api_ask(
    invocation: &tilolang_tilo::runtime::delegate::Invocation,
) -> Option<(String, String, String, tilo_actions::remote::InvokeArgument)> {
    use tilolang_tilo::runtime::Value;
    use tilolang_tilo::runtime::delegate::Invocation;
    match invocation {
        Invocation::Action {
            app,
            name,
            target: Some(target),
            from,
            ..
        } => {
            let mut arguments = invocation.api_arguments();
            if let Some(from) = from {
                arguments.insert(
                    tilo_actions::params::FROM_ARGUMENT.to_owned(),
                    tilo_actions::params::MadeFrom {
                        resource: from.id_string(),
                        kind: from.ty.clone(),
                    }
                    .to_json(),
                );
            }
            // The app's api takes it by the name it publishes it under.
            Some((
                app.to_string(),
                target.id_string(),
                name.clone(),
                tilo_actions::remote::InvokeArgument::Json(arguments),
            ))
        }
        Invocation::Action { .. } => None,
        Invocation::Edit {
            app,
            target,
            field,
            value,
            ..
        } => {
            let action = match value {
                Value::Bool(_) => tilolang_tilo::action::EDIT_FLAG_ACTION,
                _ => tilolang_tilo::action::EDIT_TEXT_ACTION,
            };
            let value = tilolang_tilo::runtime::value::to_argument(value).unwrap_or_default();
            let arguments = serde_json::Map::from_iter([
                // The field as its type names it, which the API's edit takes.
                ("field".to_owned(), field.clone().into()),
                ("value".to_owned(), value),
            ]);
            Some((
                app.to_string(),
                target.id_string(),
                action.to_owned(),
                tilo_actions::remote::InvokeArgument::Json(arguments),
            ))
        }
    }
}

/// Why an invocation was refused, as the broker reports it to its invoker.
#[derive(Clone, Debug)]
struct Refused {
    code: String,
    message: String,
}

impl Refused {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

fn failed(invocation: tilo_actions::InvocationId, refused: Refused) -> InvocationUpdate {
    InvocationUpdate::Failed {
        invocation,
        error: tilo_actions::ActionFailure {
            code: refused.code,
            message: refused.message,
            details: None,
            retryable: false,
        },
    }
}

/// The action `address` names, built through its published spec from `argument`: typed JSON
/// arguments, or the legacy text of a prompted action.
fn encode(
    resources: &[tilo_actions::ResourceSpec],
    address: &ActionAddress,
    argument: Option<&str>,
) -> Result<EncodedAction, tilo_actions::ApiError> {
    match argument.and_then(|text| text.strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX)) {
        Some(json) => {
            let arguments: serde_json::Map<String, serde_json::Value> = serde_json::from_str(json)
                .map_err(|error| tilo_actions::ApiError::InvalidArguments(error.to_string()))?;
            tilo_actions::api::encode_json(resources, address, &arguments)
        }
        None => tilo_actions::api::encode(resources, address, argument),
    }
}

fn api_code(error: &tilo_actions::ApiError) -> &'static str {
    match error {
        tilo_actions::ApiError::Unknown(_) => "action_unknown",
        tilo_actions::ApiError::Unavailable { .. } => "action_unavailable",
        _ => "action_invalid_arguments",
    }
}

/// What is written while it is held is a step of the run it names ([`ResourceStore::set_run`]).
struct InRun(ResourceStore);

impl InRun {
    fn new(store: &ResourceStore, run: tilolang_tilo::runtime::store::Run) -> Self {
        store.set_run(Some(run));
        Self(store.clone())
    }
}

impl Drop for InRun {
    fn drop(&mut self) {
        self.0.set_run(None);
    }
}

/// A rejection, or a request that never reached the dispatch, releases the engine's prompt.
fn deny_page_prompt(instance: &Instance, no: &str) {
    if instance.ask_page(no).is_err() {
        tracing::warn!("the page was not told no");
    }
}

/// What the action `action` returned: the value its declaration carries as data, and the
/// resource it made, by its published id, which a task's program goes on with.
fn returned(
    host: &tilolang_tilo::host::Host,
    action: &DynAction,
) -> Result<tilo_actions::ActionOutput, Refused> {
    let value = host.take_returned(&action.action_id);
    host.action_output(&action.app, &action.action_id, value.as_ref())
        .map_err(|error| Refused::new("action_failed", error))
}

/// Tell the window of `instance` the change `delta` of the surface the instance publishes, as
/// the broker takes it: the actions the person's command palette offers there.
fn say_surface(instance: &mut Instance, delta: &SurfaceDelta) {
    let bytes = match serde_json::to_vec(delta) {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::error!(%error, "an action surface did not encode");
            return;
        }
    };
    instance.say(ToUi::Actions(bytes));
    // The window takes it now, not on the frame after.
    instance.flush();
}

/// What records each press of the person's at `spec`'s window as the call it made of itself.
fn press_line_of(
    store: &ResourceStore,
    presses: &Rc<RefCell<Presses>>,
    connection: &Connection,
    spec: &Spec,
) -> PressLine {
    PressLine {
        store: store.clone(),
        presses: Rc::clone(presses),
        manager: connection.shared_manager(),
        app: spec.app.clone(),
        person: spec.person.clone(),
        recorded: !connection.is_local(),
    }
}

/// A content store held in memory: what an instance on this device alone keeps its content in.
#[must_use]
pub fn memory_content() -> tilo_content::ContentStore {
    tilo_content::ContentStore::memory()
}

/// Whether an open a call asks for comes to the front of the window: a press the host that
/// admitted the call attested, or the person's own system handing them what they followed (a link
/// they opened, a search hit they chose), which reaches a window of `app` straight or through
/// `app`'s own instance that has no window. An agent's or another app's call nobody pressed moves
/// nothing the person looks at or types in: what it names opens aside, and the window offers to
/// show it.
fn shows_in_front(invoker: &ActionInvoker, ambient: Option<&ActionContext>, app: &str) -> bool {
    ambient.is_some_and(|context| context.pressed)
        || (invoker.acting.is_person()
            && invoker
                .acting
                .app
                .as_ref()
                .is_none_or(|through| through.as_str() == app))
}

/// The Playback action the media control `command` runs, and the arguments it takes beside the
/// Playback: the resource the person's controls act on.
fn media_action(
    command: runtime_portal::process_link::MediaCommand,
    playing: &tilolang_tilo::runtime::ResourceRef,
    length: f64,
) -> (&'static str, Vec<Value>) {
    let target = Value::resource(playing);
    match command {
        runtime_portal::process_link::MediaCommand::Play => ("play", vec![target]),
        // The player has no stop of its own: a stop stands it still, which is its pause.
        runtime_portal::process_link::MediaCommand::Pause
        | runtime_portal::process_link::MediaCommand::Stop => ("pause", vec![target]),
        runtime_portal::process_link::MediaCommand::Toggle => ("toggle", vec![target]),
        runtime_portal::process_link::MediaCommand::Next => ("next", vec![target]),
        runtime_portal::process_link::MediaCommand::Previous => ("previous", vec![target]),
        runtime_portal::process_link::MediaCommand::SeekBy(micros) => {
            ("seek_by", vec![target, Value::Int(micros / 1_000_000)])
        }
        runtime_portal::process_link::MediaCommand::SeekTo(micros) => {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a playhead in whole microseconds reads as a place in the video"
            )]
            let place = if length > 0.0 {
                micros as f64 / 1_000_000.0 / length
            } else {
                0.0
            };
            ("seek", vec![target, Value::Float(place.clamp(0.0, 1.0))])
        }
        runtime_portal::process_link::MediaCommand::SetVolume(level) => (
            "set_volume",
            vec![target, Value::Float(level.clamp(0.0, 1.0))],
        ),
        runtime_portal::process_link::MediaCommand::Mute => ("mute", vec![target]),
    }
}

/// The code a vault item's reading states: the digits, how long they last, and how the service
/// makes them.
fn vault_reading(text: &str) -> Option<tilolang_tilo::runtime::host_work::VaultCode> {
    #[derive(serde::Deserialize)]
    struct Reading {
        code: String,
        until: String,
        period: i64,
        digits: i64,
        algorithm: String,
    }
    let reading: Reading = serde_json::from_str(text).ok()?;
    Some(tilolang_tilo::runtime::host_work::VaultCode {
        code: reading.code,
        until: reading.until,
        period: reading.period,
        digits: reading.digits,
        algorithm: reading.algorithm,
    })
}

/// The published resources whose history the resource `address` names keeps, of those
/// `resources` the window publishes: the one it names, or every one for the app's own resource,
/// which has the history of everything the app keeps.
fn history_trees<'a>(
    resources: &'a [ResourceSpec],
    address: &ActionAddress,
) -> Result<Vec<&'a ResourceSpec>, Refused> {
    let tree = resources
        .iter()
        .find(|tree| tree.id.as_str() == address.resource)
        .ok_or_else(|| {
            Refused::new(
                "action_unavailable",
                format!("{} keeps no history here", address.resource),
            )
        })?;
    Ok(
        if address
            .resource
            .strip_prefix("tl:")
            .is_some_and(|app| !app.contains(':'))
        {
            resources.iter().collect()
        } else {
            vec![tree]
        },
    )
}

/// How the history verb `asked` is put to the store: the person's last step taken back, the step
/// a version or run names taken back, or the steps it brought back. The one form both the
/// window's Undo and Redo ([`Hosted::take_step`]) and the `tilo.host:edit` invocation
/// ([`take_edit`]) use.
fn history_edit(asked: &tilolang_tilo::instance::HistoryAsk) -> HistoryEdit {
    use tilolang_tilo::instance::HistoryAsk;
    match asked {
        HistoryAsk::Undo => HistoryEdit::Undo {
            steps: Some(1),
            invocation: None,
            by: None,
            to: None,
            step: None,
            chosen: None,
        },
        HistoryAsk::Redo => HistoryEdit::Redo {
            steps: Some(1),
            undos: None,
        },
        HistoryAsk::UndoStep(step) | HistoryAsk::UndoRun(step) => HistoryEdit::Undo {
            steps: None,
            invocation: None,
            by: None,
            to: None,
            step: Some(step.clone()),
            chosen: None,
        },
        HistoryAsk::Restore {
            version,
            heads,
            paths,
            ..
        } => HistoryEdit::RestoreReviewed {
            review: collab_types::history::verbs::review::RestoreReview::new(
                vec![version.clone()],
                heads.clone(),
                paths.clone(),
            ),
        },
        HistoryAsk::NameVersion { name, .. } => HistoryEdit::Checkpoint { name: name.clone() },
    }
}

/// Whether the published `tree` is the document `target` stands in: its published path is the
/// target's document, which every tree names at its root.
fn tree_holds(tree: &ResourceSpec, target: &tilolang_tilo::runtime::ResourceRef) -> bool {
    tilolang_tilo::publish::split_published(tree.id.as_str())
        .is_some_and(|(_, path)| path == target.doc.as_str())
}

/// The history verb `asked` carried out on `host` over the trees `resources` the window published,
/// as `by`'s: how many steps it took back or brought back.
fn carry_history(
    host: &Host,
    resources: &[Rc<ResourceSpec>],
    asked: &tilolang_tilo::instance::HistoryAsk,
    by: &tilolang_tilo::runtime::Actor,
) -> Result<u64, String> {
    let trees: Vec<&ResourceSpec> = resources.iter().map(Rc::as_ref).collect();
    let value = tilolang_service::edit(host, &trees, &history_edit(asked), by)?;
    Ok(steps_taken(&value))
}

/// How many steps `value`, the answer to a history edit, took back or brought back: none when it
/// names a step that was already gone.
fn steps_taken(value: &Json) -> u64 {
    value
        .get("undone")
        .or_else(|| value.get("redone"))
        .and_then(Json::as_u64)
        .unwrap_or(0)
}

/// The system's Edit action `address` names (`undo` or `redo`), carried out as `invoker` over the
/// trees `surface` published: the same step the person's Undo and Redo at the window take
/// ([`Hosted::take_step`]), so a caller that names the window's Edit action takes back its own
/// step. Answers nothing, as the Edit resource declares and a Rust app's Edit answers, refusing a
/// call that finds no step.
fn take_edit(
    host: &Host,
    surface: &Surface,
    address: &ActionAddress,
    invoker: &ActionInvoker,
) -> Result<(), Refused> {
    use tilolang_tilo::instance::HistoryAsk;
    let request = match address.action.as_str() {
        "undo" => UndoRequest::Undo,
        "redo" => UndoRequest::Redo,
        other => {
            return Err(Refused::new(
                "action_unknown",
                format!("`{EDIT_RESOURCE}` offers no `{other}`"),
            ));
        }
    };
    let asked = match request {
        UndoRequest::Undo => HistoryAsk::Undo,
        UndoRequest::Redo => HistoryAsk::Redo,
    };
    let held = surface.history_trees();
    // A caller with nothing to take back is refused by the shared edit itself, in its words, so
    // the Edit resource and an app's published history verb say the same thing.
    carry_history(host, &held, &asked, &invoker.acting.by)
        .map_err(|error| Refused::new("action_failed", error))?;
    Ok(())
}

/// What the press whose run `value` returned answers: the resource it made, if any.
fn output_of(app: &str, value: &Value) -> tilo_actions::ActionOutput {
    match value {
        Value::Ref(made) => tilo_actions::ActionOutput {
            value: None,
            resources: vec![tilolang_tilo::naming::resource_id(
                app,
                &made.target.id_string(),
            )],
        },
        _ => tilo_actions::ActionOutput::default(),
    }
}

/// `resource` as the directory `directory` names it: as given while it answers it, else the id
/// the app keeps for the published id `tl:<app>:<id>`, when it answers that. An action's answer
/// names what it made or revealed by the published id, so a caller that follows the answer
/// reaches the row the app published under its own id.
fn kept_address(directory: &PublishedDirectory, resource: &str, action: &str) -> String {
    if directory.answers(resource, action) {
        return resource.to_owned();
    }
    tilolang_tilo::publish::split_published(resource)
        .filter(|(_, path)| directory.answers(path, action))
        .map_or_else(|| resource.to_owned(), |(_, path)| path.to_owned())
}

/// What a window's device says its person may do, as the window asks it.
struct Verdicts {
    /// The device's verdicts, which the instance reads at each decision.
    permissions: tilo_actions::verdicts::SharedPermissions,
    /// The connection the window asks its device on. `None` for an instance on no connection
    /// (one a window runs in its own process): it asks on the window's own, which the window
    /// drains and answers, once it first asks.
    remote: Option<tilo_ui_model::remote_actions::RemoteActions>,
    /// What was asked last, and the ask the device keeps answering.
    asked: Vec<tilo_actions::shown::ShownAction>,
    shown: Option<tilo_ui_model::remote_actions::ShownCall>,
    /// The revision of the verdicts taken last.
    decided: Option<u64>,
    /// Whether the window ran a frame, which reads what it asks.
    turned: bool,
}

impl Default for Verdicts {
    fn default() -> Self {
        Self {
            permissions: tilo_actions::verdicts::SharedPermissions::default(),
            remote: Some(tilo_ui_model::remote_actions::RemoteActions::current()),
            asked: Vec::new(),
            shown: None,
            decided: None,
            turned: false,
        }
    }
}

#[cfg(test)]
mod kept_address_tests {
    use super::kept_address;
    use collaboration::action_directory::PublishedDirectory;
    use tilo_actions::{ActionSpec, OperationKind, ResourceSpec};

    fn action(id: &str) -> ActionSpec {
        ActionSpec::operation(id, id, OperationKind::Effect, "test.directory", &0usize)
            .expect("a test action builds")
    }

    /// A directory publishing a report of Chat, under the id the app keeps for it.
    fn directory() -> PublishedDirectory {
        let resources = vec![
            ResourceSpec::new("root-lmdoxbnn", "so.tilo.chat.Conversations", "Chat"),
            ResourceSpec::new("root-lmdoxbnn/i01a2", "so.tilo.chat.Report", "Report")
                .with_action(action("decide")),
        ];
        let mut directory = PublishedDirectory::default();
        directory.publish(&resources, &tilo_actions::api::survey(&resources));
        directory
    }

    /// The published id an answer names resolves the row the app published under its own id; an
    /// address the directory answers is left as it is; one it knows nothing of stays as asked,
    /// so the refusal names what the caller asked for.
    #[test]
    fn a_published_id_reaches_the_id_the_app_keeps() {
        let directory = directory();
        assert_eq!(
            kept_address(&directory, "tl:so.tilo.chat:root-lmdoxbnn/i01a2", "decide"),
            "root-lmdoxbnn/i01a2"
        );
        assert_eq!(
            kept_address(&directory, "root-lmdoxbnn/i01a2", "decide"),
            "root-lmdoxbnn/i01a2"
        );
        assert_eq!(
            kept_address(&directory, "tl:so.tilo.chat:nothing", "decide"),
            "tl:so.tilo.chat:nothing"
        );
    }
}

#[cfg(test)]
mod resource_scope_tests {
    use super::tree_holds;
    use tilo_actions::ResourceSpec;
    use tilolang_tilo::runtime::ResourceRef;

    /// Two trees a window publishes, of two documents, and the asks that name records in each:
    /// an ask that names a record keeps to the one tree that publishes it, so a restore or a
    /// name changes nothing of the other document the window shows.
    #[test]
    fn an_ask_that_names_a_record_keeps_to_its_own_tree() {
        let notes = ResourceSpec::new("tl:so.tilo.notes:r1", "notes.Notebook", "Notebook");
        let tasks = ResourceSpec::new("tl:so.tilo.tasks:r9", "tasks.Board", "Tasks");
        let notebook = ResourceRef::root("r1", "notes.Notebook");
        let note = notebook.item("n1", "notes.Note");
        let task = ResourceRef::root("r9", "tasks.Board").item("t1", "tasks.Task");

        assert!(tree_holds(&notes, &notebook), "a tree holds its own root");
        assert!(
            tree_holds(&notes, &note),
            "and every record in its document"
        );
        assert!(!tree_holds(&tasks, &note), "and no record of another");
        assert!(tree_holds(&tasks, &task));
        assert!(!tree_holds(&notes, &task));
        // A document whose id holds slashes of its own (a device's) is a tree of its own.
        let device = ResourceSpec::new(
            "tl:so.tilo.readings:devices/a/readings",
            "readings.Readings",
            "Readings",
        );
        let reading = ResourceRef::root("devices/a/readings", "readings.Readings");
        assert!(tree_holds(&device, &reading));
        assert!(
            !tree_holds(&notes, &reading),
            "a tree is never another's because their ids share a word"
        );
    }
}

/// Only a session opened by this very instance can be presented or take
/// input on its connection. Naming another instance's id in a view is
/// insufficient, even when both instances share their engine process.
#[cfg(feature = "app-launch")]
#[derive(Default)]
struct Terminals {
    opened: BTreeMap<
        String,
        (
            tilo_terminal::toolkit::LiveSession,
            tilo_app_window::terminal::Publisher,
        ),
    >,
}

#[cfg(feature = "app-launch")]
impl Terminals {
    fn turn(&mut self, instance: &mut Instance) -> bool {
        use tilo_app_window::terminal::Publisher;
        self.opened
            .retain(|id, _| tilo_terminal::live::get(id).is_some());
        for (id, bytes) in instance.take_terminal_input() {
            if let Some((session, _)) = self.opened.get(&id)
                && instance.shows_terminal(&id)
            {
                Publisher::apply(session, &bytes);
            }
        }
        let mut changed = false;
        for (id, (session, publisher)) in &mut self.opened {
            if instance.shows_terminal(id)
                && let Some(frame) = publisher.changed(session)
            {
                instance.say(ToUi::Terminal {
                    session: id.clone(),
                    frame,
                });
                changed = true;
            }
        }
        if changed {
            instance.flush();
        }
        changed
    }
}
