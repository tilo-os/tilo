//! Declaring and running a framework app on the toolkit's component runtime.

use std::any::TypeId;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use tilo_resource::{Reader, Resource};
use tilo_ui_base::i18n::EmbeddedCatalog;
use tilo_ui_base::permissions::ActionKind;
use tilo_ui_base::permissions::LivePermissions;
use tilo_ui_base::permissions::MemberId;
use tilo_ui_base::widget::Element;
use ui_app::application::{
    AppComponent, ApplicationDefinition, ComponentBehaviour, ComponentFactory, LaunchTarget,
    ProcessContext, RestoreInput,
};
use ui_app::launch::LaunchError;
use ui_app::resource::{DocumentId, ResourceType};
use ui_app::shown_actions::ShownAction;
use ui_app::storage::AppStorage;
use ui_app::widget::IconDescriptor;

// Launching (live windows, captures, headless drives, test hosts) discovers
// native presentation and profiles; a browser host prepares components itself.
#[cfg(not(target_arch = "wasm32"))]
use {
    tilo_ui_base::permissions::Role,
    ui_app::application::{
        ApplicationOwner, Capture, ComponentRunnerInputs, NativeProcess, PreparedComponentInputs,
    },
    ui_app::headless::Driver,
    ui_app::launch::{LaunchArgs, LaunchSpec},
    ui_app::resource::DocumentCheckout,
};

use super::launch::{Command, Helper};
use super::live::Live;
use super::root::ResourceRoot;
use super::scenario::{Launched, Run};
use super::view::ViewCx;
use tilo_lock::MutexRecover as _;

/// The id, title and icon of an app named at launch ([`ResourceApp::named`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppName {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: Option<&'static str>,
}

/// A framework app: one resource type and a view of it.
///
/// Everything else — storage, sync, collaboration, history, undo,
/// permissions, the action palette, the agent and script API, search — is
/// provided. See the [module docs](super).
pub trait ResourceApp: 'static {
    /// The resource this app edits.
    type Resource: Resource;
    /// The application id, e.g. `"so.tilo.scratchpad"`.
    const ID: &'static str;
    /// What the app is called when no catalogue names it: its source
    /// language's name, for a host that shows the app before it has one (a
    /// launch listing a package it has not run). An app that
    /// [ships a catalogue](Self::catalog) names its title there instead, in
    /// [`Self::TITLE_KEY`], so a German window is not titled in English.
    const TITLE: &'static str = "";
    /// The catalogue message that names the app, in every language the app
    /// ships, and what its window, its launcher entry and its dock row read.
    /// Every app with a catalogue sets it.
    const TITLE_KEY: &'static str = "";
    /// A named icon; defaults to the app id's last segment.
    const ICON: Option<&'static str> = None;
    /// How every window hosting the app treats it: focus after a rebuild,
    /// live appearance, and whether captures withhold it. An app that shows
    /// secrets declares `capture_protected` here, so the live launch, the
    /// shell and every other host of its component protect it alike; an
    /// on-screen keyboard declares its window an
    /// [input surface](ui_app::application::WindowRole::InputSurface).
    const BEHAVIOUR: ComponentBehaviour = ComponentBehaviour::DEFAULT;
    /// Media types (`type/subtype`, lowercase) of the files the app opens
    /// when a host hands it one (a file association, a file dropped on its
    /// icon, a path of that type on its command line); [`Self::launch`]
    /// receives the file. `"*/*"`
    /// ([`ANY_MEDIA_TYPE`](ui_app::application::ANY_MEDIA_TYPE)) opens every
    /// file, a file whose name says nothing of its type as
    /// `application/octet-stream`.
    const OPENS: &'static [&'static str] = &[];
    /// How many arguments (paths, URLs) a launch may name;
    /// [`Self::launch_resource`] and [`Self::launch`] receive them.
    const ARGUMENTS: usize = 0;
    /// The app's own command-line options that take a value
    /// (`--purpose number` or `--purpose=number`): how this window runs
    /// rather than what it opens. [`Self::launch`] reads them from its
    /// [`LaunchInput::option`](super::LaunchInput::option), views and surfaces from
    /// [`ResourceEnv::launch_option`](super::ResourceEnv::launch_option).
    const OPTIONS: &'static [&'static str] = &[];
    /// The app's own switches, which take no value (`--debug-hit-areas`):
    /// [`LaunchInput::flag`](super::LaunchInput::flag), [`ResourceEnv::launch_flag`](super::ResourceEnv::launch_flag).
    const FLAGS: &'static [&'static str] = &[];
    /// Whether the app opens private windows (`--private`): a window on a
    /// profile of its own that is thrown away with the process — its record,
    /// settings and files never reach the person's — and that attaches to
    /// no runtime, so nothing it shows syncs or is shared. It holds none of
    /// the person's own records ([`ResourceEnv::profile_resource`](super::ResourceEnv::profile_resource)
    /// answers `None`), and its view tells with [`ResourceEnv::is_private`](super::ResourceEnv::is_private).
    const PRIVATE_WINDOWS: bool = false;
    /// What of the machine it runs on the app shows (its journal, its
    /// processes, its drives, the person's real files). A headless drive
    /// that captures it must then name one of its [scenarios](Self::scenarios)
    /// and is built from that scenario's fixtures, so no picture of the app
    /// shows the machine of whoever took it.
    const READS_HOST: &'static [ui_app::launch::HostSource] = &[];

    /// The app this process is, when only the launch knows it: a runtime that runs a package
    /// (a tilolang app) is the package's app, with its id, title and icon, rather than
    /// [`Self::ID`], [`Self::TITLE`] and [`Self::ICON`]. Asked once per process, before the
    /// definition is first made.
    fn named() -> Option<AppName> {
        None
    }

    /// Build the view. Called once for the live app, and again for every
    /// historical version History mode shows (with a read-only context), so
    /// it must build widgets and nothing else.
    fn view(cx: &mut ViewCx<Self::Resource>) -> Element;

    /// Whether the framework says in the window's bar how this window's record saves. An app
    /// whose window shows another app's save status — the tilolang window, over the app it draws
    /// — presents it itself, and says so here: one window says one save, not two.
    const PRESENTS_RECORD_SAVE: bool = true;

    /// The window shows before the workspace's record is read: an app that keeps
    /// what its first frame shows beside the record (a tilolang app's
    /// index) opens a record this device holds off the frame, shows
    /// [`Self::opening`] meanwhile, and builds [`Self::view`] once the record
    /// is had. Only for an app that keeps one record per workspace.
    const OPENS_BEFORE_RESOURCE: bool = false;

    /// What the window shows while the workspace's record is read off the frame
    /// ([`Self::OPENS_BEFORE_RESOURCE`]); `None` waits for the record. What it
    /// returns is handed to [`Self::view`] once the record is had, as a
    /// service lent to the window ([`ResourceEnv::take_lent`](super::ResourceEnv::take_lent)):
    /// the view keeps showing it rather than building it again.
    fn opening(cx: &OpeningCx<'_>) -> Option<Box<dyn OpeningView>> {
        let _ = cx;
        None
    }

    /// The label of the open resource in the palette and in history.
    fn label(state: &<Self::Resource as Resource>::State) -> String {
        let _ = state;
        <Self::Resource as Resource>::LABEL.to_owned()
    }

    /// The commands the app's binary runs instead of opening a window.
    fn commands() -> &'static [Command] {
        &[]
    }

    /// The helpers the app's binary also is ([`Helper`]), asked in order
    /// before the app starts.
    fn helpers() -> &'static [Helper] {
        &[]
    }

    /// Whether the app takes part in the workspace runtime of the workspace it is
    /// launched in. An app that only runs on this device (an imager on a
    /// platform without the runtime) says no.
    const ATTACHES_RUNTIME: bool = true;

    /// The app's message catalog, loaded before its view is built in every
    /// host that mounts the app, so the view's lookups find its messages.
    fn catalog() -> Option<&'static EmbeddedCatalog> {
        None
    }

    /// Named screenshot scenarios for `--shots --scenario NAME`; `--shots-dir`
    /// captures every one.
    fn scenarios() -> &'static [&'static str] {
        &[]
    }

    /// The viewport a capture of `scenario` (`None` for a plain `--shots`)
    /// is drawn at, unless `--viewport` names one: a narrow scenario's
    /// phone-sized window.
    fn shot_viewport(scenario: Option<&str>) -> (u32, u32) {
        let _ = scenario;
        (1280, 800)
    }

    /// What a person does in the scene that the scenario's actions and
    /// staged view state cannot show: text typed into an editor, a drag
    /// held over its drop target, a menu opened with a right click. Driven
    /// on `input` through the window's own event path after the actions
    /// and staging, so the frame shows the app's real answer to that input.
    /// Must be deterministic, like the rest of the scenario.
    fn scenario_input(
        name: Option<&str>,
        input: &mut ui_app::headless::Driver,
    ) -> Result<(), String> {
        let _ = (name, input);
        Ok(())
    }
}

/// What [`ResourceApp::opening`] builds with: who the window is for, the workspace, and the record
/// on its way.
pub struct OpeningCx<'a> {
    pub(crate) me: &'a MemberId,
    pub(crate) workspace: String,
    pub(crate) files: ui_app::storage::AppFiles,
}

impl OpeningCx<'_> {
    /// Who the window is for.
    #[must_use]
    pub fn me(&self) -> &MemberId {
        self.me
    }

    /// The workspace the window shows, as [`ResourceEnv::workspace`](super::ResourceEnv::workspace) names it.
    #[must_use]
    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    /// The app's private file areas, as [`ResourceEnv::storage`](super::ResourceEnv::storage) gives
    /// them to the view.
    #[must_use]
    pub fn files(&self) -> ui_app::storage::AppFiles {
        self.files.clone()
    }
}

/// What a window shows before its record ([`ResourceApp::opening`]): a widget that the view
/// takes over as the service it was lent.
pub trait OpeningView: tilo_ui_base::widget::Widget {
    /// This, as the service lent to the view.
    fn into_lent(self: Box<Self>) -> Box<dyn std::any::Any>;
}

impl<W: tilo_ui_base::widget::Widget + 'static> OpeningView for W {
    fn into_lent(self: Box<Self>) -> Box<dyn std::any::Any> {
        self
    }
}

type Leaked = &'static (dyn std::any::Any + Send + Sync);

pub(crate) fn leaked<T: Send + Sync + 'static>(
    key: TypeId,
    make: impl FnOnce() -> T,
) -> &'static T {
    let mut make = Some(make);
    let entry = leaked_entry(key, &mut || match make.take() {
        Some(make) => Box::leak(Box::new(make())) as Leaked,
        None => unreachable_definition(),
    });
    // One value per (type, T) key is ever inserted, so the downcast holds.
    entry
        .downcast_ref::<T>()
        .unwrap_or_else(|| unreachable_definition())
}

/// The value kept under `key`, made by `make` the first time. Not generic,
/// so the table is compiled once rather than for every app and key.
#[inline(never)]
fn leaked_entry(key: TypeId, make: &mut dyn FnMut() -> Leaked) -> Leaked {
    static TABLE: OnceLock<Mutex<HashMap<TypeId, Leaked>>> = OnceLock::new();
    let table = TABLE.get_or_init(Mutex::default);
    let mut table = table.lock_recover();
    *table.entry(key).or_insert_with(make)
}

#[allow(
    clippy::panic,
    reason = "a keyed table entry of the wrong type is a framework bug"
)]
fn unreachable_definition() -> ! {
    panic!("framework definition table holds a value of another type")
}

struct DefinitionKey<A>(std::marker::PhantomData<A>);

/// The definition of `A`, made once and kept for the process.
pub fn definition<A: ResourceApp>() -> &'static ApplicationDefinition {
    leaked(TypeId::of::<DefinitionKey<A>>(), definition_of::<A>)
}

fn definition_of<A: ResourceApp>() -> ApplicationDefinition {
    // An app's window opens the one record the workspace keeps of it: every
    // window of it there opens the same, across closing, reopening and
    // restarts, and keeps only its view of it.
    application_definition(hooks::<A>(), A::OPENS, create::<A>)
}

#[inline(never)]
fn application_definition(
    app: &AppHooks,
    opens: &'static [&'static str],
    create: ComponentFactory,
) -> ApplicationDefinition {
    ApplicationDefinition {
        app_id: app.id().into(),
        title: app.title().into(),
        icon: icon(app),
        resource_type: ResourceType::new(app.kind),
        opens,
        workspace_resource: true,
        opens_before_resource: app.opens_before_resource,
        create,
    }
}

fn icon(app: &AppHooks) -> IconDescriptor {
    IconDescriptor::Named(
        app.icon_name()
            .unwrap_or_else(|| app.id().rsplit('.').next().unwrap_or_else(|| app.id()))
            .to_owned(),
    )
}

/// What the launch path, the window and History read of an app: its
/// constants, and shims over the parts that need its types. One table per
/// app; everything that reads it is compiled once for every app.
pub(crate) struct AppHooks {
    id: &'static str,
    /// [`ResourceApp::TITLE`], per app id so the answer is resolved once.
    title: fn(&'static str) -> &'static str,
    icon: Option<&'static str>,
    /// [`ResourceApp::named`] — the app's name when the launch gives it.
    named: fn() -> Option<AppName>,
    /// [`Resource::KIND`] of the app's resource.
    pub(crate) kind: &'static str,
    /// [`Resource::LABEL`] of the app's resource.
    label: &'static str,
    behaviour: ComponentBehaviour,
    #[cfg(tilo_native_runner)]
    private_windows: bool,
    #[cfg(tilo_native_runner)]
    attaches_runtime: bool,
    #[cfg(tilo_native_runner)]
    options: &'static [&'static str],
    #[cfg(tilo_native_runner)]
    flags: &'static [&'static str],
    catalog: fn() -> Option<&'static EmbeddedCatalog>,
    definition: fn() -> &'static ApplicationDefinition,
    declarations: fn() -> Rc<[tilo_resource::Declaration]>,
    new_resource: fn(&mut ProcessContext) -> Result<(), LaunchError>,
    open: OpenRoot,
    opens_before_resource: bool,
    pub(crate) opening: fn(&OpeningCx<'_>) -> Option<Box<dyn OpeningView>>,
    pub(crate) action_registry: fn() -> tilo_actions::ActionRegistry,
    history: fn() -> &'static ui_app::history_mode::HistoryDefinition,
}

type OpenRoot = fn(
    &mut ProcessContext,
    Editing,
) -> Result<Result<Box<dyn ui_app::widget::AppWidget>, String>, LaunchError>;

struct Hooks<A>(std::marker::PhantomData<A>);

impl<A: ResourceApp> Hooks<A> {
    const HOOKS: AppHooks = AppHooks {
        id: A::ID,
        title: titled::<A>,
        icon: A::ICON,
        named: A::named,
        kind: <A::Resource as Resource>::KIND,
        label: <A::Resource as Resource>::LABEL,
        behaviour: A::BEHAVIOUR,
        #[cfg(tilo_native_runner)]
        private_windows: A::PRIVATE_WINDOWS,
        #[cfg(tilo_native_runner)]
        attaches_runtime: A::ATTACHES_RUNTIME,
        #[cfg(tilo_native_runner)]
        options: A::OPTIONS,
        #[cfg(tilo_native_runner)]
        flags: A::FLAGS,
        catalog: A::catalog,
        definition: definition::<A>,
        declarations: declarations_of::<A::Resource>,
        new_resource: new_resource::<A>,
        open: open_root::<A>,
        opens_before_resource: A::OPENS_BEFORE_RESOURCE,
        opening: A::opening,
        action_registry: action_registry::<A>,
        history: super::preview::history_definition::<A>,
    };
}

impl AppHooks {
    pub(crate) fn id(&self) -> &'static str {
        (self.named)().map_or(self.id, |named| named.id)
    }

    pub(crate) fn title(&self) -> &'static str {
        match (self.named)() {
            Some(named) => named.title,
            None => (self.title)(self.id()),
        }
    }

    fn icon_name(&self) -> Option<&'static str> {
        (self.named)().map_or(self.icon, |named| named.icon)
    }
}

pub(crate) fn hooks<A: ResourceApp>() -> &'static AppHooks {
    &Hooks::<A>::HOOKS
}

/// Titles resolved from an app's catalogue: (app id, locale, title).
static TITLES: Mutex<Vec<(&'static str, String, &'static str)>> = Mutex::new(Vec::new());

/// [`ResourceApp::TITLE_KEY`] for the app `id`, in the language the person
/// reads, or [`ResourceApp::TITLE`] where the app gives no key.
fn titled<A: ResourceApp>(id: &'static str) -> &'static str {
    let (Some(catalog), false) = (A::catalog(), A::TITLE_KEY.is_empty()) else {
        return A::TITLE;
    };
    let locale = catalog.current_locale();
    let mut titles = TITLES.lock_recover();
    if let Some((_, _, title)) = titles
        .iter()
        .find(|(app, kept, _)| *app == id && *kept == locale)
    {
        return title;
    }
    let title: &'static str = Box::leak(catalog.t(A::TITLE_KEY).into_boxed_str());
    titles.push((id, locale, title));
    title
}

fn declarations_of<R: Resource>() -> Rc<[tilo_resource::Declaration]> {
    tilo_resource::vocabulary::<R>().declarations()
}

/// How a root is built: live for a person, or read-only over a past version.
pub(crate) enum Editing {
    Live {
        permissions: LivePermissions,
        me: MemberId,
        run: Box<Run>,
    },
    ReadOnly(Box<Run>),
}

fn write_scope(app: &AppHooks) -> ShownAction {
    ShownAction::app(app.id(), ActionKind::Undoable)
}

/// The root of `A`'s window over `reader`: the view `A` builds, in the
/// window's frame.
pub(crate) fn build_root<A: ResourceApp>(
    reader: Reader<A::Resource>,
    editing: Editing,
    storage: AppStorage,
    hosted: super::settings::Hosted,
) -> ResourceRoot {
    let app = hooks::<A>();
    let (permissions, me, run) = match editing {
        Editing::Live {
            permissions,
            me,
            run,
        } => (Some(permissions), Some(me), *run),
        Editing::ReadOnly(run) => (None, None, *run),
    };
    let run = run.for_member(me.as_ref());
    let wake = hosted.wake.clone().filter(|_| run.mode.is_live());
    let storage = super::settings::ViewStorage::new(storage, hosted, app.id());
    let label = A::label(reader.state());
    let live = Live::new(reader);
    let alive = Rc::new(());
    let mut cx = ViewCx::root(live, &alive, me, run, storage, wake);
    let content = A::view(&mut cx);
    let root = ResourceRoot::new(
        (app.title(), icon(app)),
        label,
        cx,
        alive,
        content,
        A::PRESENTS_RECORD_SAVE,
    );
    let live = permissions.is_some();
    let mut root = root.following(permissions, write_scope(app));
    // A window shown over other apps' content paints no ground of its own:
    // what it does not paint shows what is under it, and a keyboard that
    // hides its keys takes the whole of its window with them.
    if matches!(
        A::BEHAVIOUR.window,
        ui_app::application::WindowRole::Sheet | ui_app::application::WindowRole::InputSurface
    ) {
        root = root.without_ground();
    }
    #[cfg(not(target_family = "wasm"))]
    if live {
        root = root.drawing_past(super::preview::draw_past::<A>);
    }
    #[cfg(target_family = "wasm")]
    let _ = live;
    root
}

pub(crate) fn action_registry<A: ResourceApp>() -> tilo_actions::ActionRegistry {
    tilo_actions::ActionRegistry::with(tilo_resource::group::register::<A::Resource>)
}

fn new_resource<A: ResourceApp>(context: &mut ProcessContext) -> Result<(), LaunchError> {
    context
        .initialize_new_resource_seeded(
            |doc| <A::Resource as Resource>::initialize(doc).map_err(|error| error.to_string()),
            |_| Ok(()),
        )
        .map_err(LaunchError::Record)
}

fn migrate_older(
    context: &ProcessContext,
    needs: fn(&tilo_resource::Doc) -> bool,
    migrate: &mut dyn FnMut(&mut tilo_resource::Doc) -> Result<bool, String>,
) -> Result<Result<(), String>, LaunchError> {
    let older = context.read_resource(needs).map_err(LaunchError::Record)?;
    Ok(if older {
        context.migrate_resource(|doc| migrate(doc)).map(drop)
    } else {
        Ok(())
    })
}

fn open_root<A: ResourceApp>(
    context: &mut ProcessContext,
    editing: Editing,
) -> Result<Result<Box<dyn ui_app::widget::AppWidget>, String>, LaunchError> {
    let id = context.record().id.route().to_owned();
    let workspace = context.records().workspace();
    let migrated = migrate_older(
        context,
        tilo_resource::evolution::needs_migrate::<A::Resource>,
        &mut |doc| {
            tilo_resource::founding::bring_up_resource::<A::Resource>(&workspace, &id, doc)
                .map_err(|error| error.to_string())
        },
    )?;
    let read = context
        .read_resource(|doc| {
            Reader::<A::Resource>::read(doc)
                .map_err(|error| tilo_resource::Unreadable::of::<A::Resource>(doc, &error).reason)
        })
        .map_err(LaunchError::Record)?;
    let reader = match migrated.and(read) {
        Ok(reader) => reader,
        Err(reason) => return Ok(Err(reason)),
    };
    let root = build_root::<A>(reader, editing, context.storage(), hosted(context));
    Ok(Ok(root.into_widget()))
}

fn opening_component(
    app: &'static AppHooks,
    mut context: ProcessContext,
    view: Box<dyn OpeningView>,
    record: ui_app::resource::ResourceOpening,
    restore: &RestoreInput,
) -> AppComponent {
    let arguments = context.take_launch_arguments();
    let options = context.take_launch_options();
    let handoff = context.take_handoff();
    let lent = context.take_lent();
    let restore = restore.clone();
    let reopener = context.reopener();
    let checkout = record.checkout().clone();
    let build: super::opening::Build = Box::new(move |shown| {
        let definition = (app.definition)();
        let (mut context, target) = reopener.prepare(definition, checkout.id)?;
        context.provide_launch_arguments(arguments.clone());
        context.provide_launch_options(options);
        if let Some(handoff) = handoff {
            context.provide_handoff(handoff);
        }
        for service in lent {
            context.lend_boxed(service);
        }
        context.lend(super::Opened::new(shown));
        let component = definition.instantiate(context, target, restore)?;
        Ok(ui_app::application::ComponentReplacement::new(
            component, arguments,
        ))
    });
    let root = super::opening::OpeningRoot::new(view, record, build, (app.title(), icon(app)));
    let mut component = AppComponent::new(context, Box::new(root), (app.action_registry)());
    component.set_behaviour(app.behaviour);
    component
}

/// What the host gives the window beside its record.
pub(crate) fn hosted(context: &ProcessContext) -> super::settings::Hosted {
    super::settings::Hosted {
        device: Some(context.device_id().to_owned()),
        records: Some((context.records().clone(), Some(context.live_permissions()))),
        workspace: context
            .workspace_resources()
            .cloned()
            .map(|records| (records, context.wake_handle())),
        wake: Some(context.wake_handle()),
    }
}

fn unopened(app: &AppHooks, context: ProcessContext, reason: &str) -> AppComponent {
    let unopened = super::root::Unopened::new(
        app.title(),
        icon(app),
        (app.kind, app.label),
        &(app.declarations)(),
        reason,
    );
    let mut component = AppComponent::new(context, unopened.boxed(), (app.action_registry)());
    component.set_behaviour(app.behaviour);
    // An earlier version of the record may still read as the resource:
    // History shows its versions and restores one, as in the app's own window.
    if let Err(error) = component.register_document_history((app.history)()) {
        tracing::warn!(%error, "the unopened record shows without its History");
    }
    component
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "the toolkit's ComponentFactory signature passes the target owned"
)]
fn create<A: ResourceApp>(
    context: ProcessContext,
    target: LaunchTarget,
    restore: RestoreInput,
) -> Result<AppComponent, LaunchError> {
    // The window's record is founded by the type the app holds of it, the same on every device.
    context.records().declare_type(
        <A::Resource as Resource>::KIND,
        <A::Resource as Resource>::surface,
    );
    create_component(hooks::<A>(), context, &target, &restore)
}

fn create_component(
    app: &'static AppHooks,
    mut context: ProcessContext,
    target: &LaunchTarget,
    restore: &RestoreInput,
) -> Result<AppComponent, LaunchError> {
    if let Some(catalog) = (app.catalog)() {
        catalog.ensure();
    } else {
        // A window with no catalogue of its own — a sheet of the frames, a system menu — still
        // speaks the person's language: the toolkit's own labels are part of every window, and on
        // a thread with no catalogue yet they install it in the desktop's language.
        tilo_ui_base::i18n::I18nManager::register_widget_messages();
    }
    // The window's record is being read off the frame: the window shows what the app shows
    // before it, and opens as below once the record is had.
    if let Some(record) = context.resource_opening() {
        let opening = OpeningCx {
            me: context.author(),
            workspace: context.records().home(),
            files: context.files(),
        };
        if let Some(view) = (app.opening)(&opening) {
            return Ok(opening_component(app, context, view, record, restore));
        }
        // An app that shows nothing before its record waits for it to be decoded; while the
        // workspace has not answered for it, the window shows the shape of the page on its way.
        // One the workspace answers it holds none of is made as the window's first frame
        // builds over it.
        if !record.take_in(true).map_err(LaunchError::Record)? {
            let arriving = Box::new(ui_app::widget::Skeleton::new(
                tilo_ui_base::widget::SkeletonShape::Page,
            ));
            return Ok(opening_component(app, context, arriving, record, restore));
        }
    }
    let editing = start_resource(app, &mut context, target)?;
    window(app, context, editing)
}

fn start_resource(
    app: &'static AppHooks,
    context: &mut ProcessContext,
    target: &LaunchTarget,
) -> Result<Editing, LaunchError> {
    // The workspace's record of the app, opened for the first time.
    if matches!(target, LaunchTarget::New | LaunchTarget::PrimaryNew) {
        (app.new_resource)(context)?;
    }
    document_content(context)?;
    let file = context.take_open_file();
    let arguments = context.take_launch_arguments();
    let capture = context.capture().is_some();
    // A window someone uses can open another record in its place; a
    // capture shows the one it staged.
    let opener = (!capture).then(|| {
        let reopener = context.reopener();
        super::launch::OpenHere::new(move |arguments| open_in_place(app, &reopener, arguments))
    });
    let run = if capture {
        Run::capture(context.content().cloned())
    } else {
        Run::live(context.content().cloned())
            .in_private(context.is_private())
            .in_embedded(context.is_embedded())
    };
    if let Some(file) = &file {
        file.report_opened(app.kind);
    }
    let run = run
        .launched(Launched {
            record: Some(context.record().id.clone()),
            arguments,
            lent: super::scenario::Lent::new(context.take_lent()),
            reveal: std::cell::RefCell::new(
                ui_app::window_link::requested_reveal().or_else(|| revealed(target)),
            ),
        })
        .opening_with(opener);
    Ok(Editing::Live {
        permissions: context.live_permissions(),
        me: context.author().clone(),
        run: Box::new(run),
    })
}

fn window(
    app: &'static AppHooks,
    mut context: ProcessContext,
    editing: Editing,
) -> Result<AppComponent, LaunchError> {
    let root = match (app.open)(&mut context, editing)? {
        Ok(root) => root,
        Err(reason) => return Ok(unopened(app, context, &reason)),
    };
    let mut component = AppComponent::new(context, root, (app.action_registry)());
    component.set_behaviour(app.behaviour);
    component
        .register_document_history((app.history)())
        .map_err(|error| LaunchError::Operation(error.to_string()))?;
    Ok(component)
}

/// The item a launch on a record asked to show: the resource its `open`
/// names.
fn revealed(target: &LaunchTarget) -> Option<String> {
    match target {
        LaunchTarget::Record {
            reveal: Some(address),
            ..
        } if address.action == tilo_actions::remote::APPLICATION_OPEN_ACTION => {
            Some(address.resource.clone())
        }
        _ => None,
    }
}

/// Join the content store the host lent a window to its record's route:
/// content the record references and this device lacks is asked of the
/// route, and content the app stores reaches the record's other readers.
/// A capture keeps its fixture's store as it is: it reaches nothing outside.
fn document_content(context: &mut ProcessContext) -> Result<(), LaunchError> {
    if context.capture().is_some() {
        return Ok(());
    }
    let Some(local) = context.content().cloned() else {
        return Ok(());
    };
    let route = resource_route(context)?;
    let link = ::collaboration::document_content::ContentLink::of_window();
    // The window keeps its content link: another window of the app on this thread
    // reads its own, never this one's queue of wants.
    ::collaboration::document_content::keep_link(&context.wake_handle(), Arc::clone(&link));
    // Whatever carries the record's content for the process (a browser
    // page's replication) asks for and hands over this window's too, and
    // what it stores is sealed for the members of the record's workspace.
    ::collaboration::document_content::ContentLink::show_on_route(&route, &link);
    context.provide_content(::collaboration::document_content::DocumentContent::store(
        local, link,
    ));
    Ok(())
}

/// The route of the record the window opens, or the refusal to open it:
/// content the app would store for a record this host cannot name a route for
/// is sealed under a key of its own, which nothing carries to the record's
/// other readers and no member of its workspace holds. A window that would
/// lose what it writes is refused before it writes, not sealed for nobody.
///
/// # Errors
/// As [`route_in`].
pub(super) fn resource_route(
    context: &ProcessContext,
) -> Result<::collaboration::RouteSpec, LaunchError> {
    route_in(context.records(), context.app_id(), &context.record().id)
}

/// The route of `record` in `records`, `app`'s store, or the refusal to open a window on it.
///
/// # Errors
/// A record whose workspace this host cannot name: a window opened outside
/// every workspace, or on a profile opened by a name rather than an id.
fn route_in(
    records: &ui_app::resource::ResourceStore,
    app: &str,
    record: &DocumentId,
) -> Result<::collaboration::RouteSpec, LaunchError> {
    records.wire_route(record).map_err(|error| {
        LaunchError::Operation(format!(
            "{app} has no workspace on this device to keep its records in ({error})"
        ))
    })
}

#[cfg(not(target_arch = "wasm32"))]
const CAPTURE_INSTANCE: u64 = 1;

/// Prepare `definition` on `host`: the record a launch named, else the one
/// the instance showed last, else the workspace's default.
#[cfg(tilo_native_runner)]
pub(crate) fn prepare_on(
    host: &mut ApplicationOwner,
    definition: &ApplicationDefinition,
    instance: u64,
    named: Option<DocumentId>,
    inputs: ComponentRunnerInputs,
) -> Result<PreparedComponentInputs, LaunchError> {
    // A workspace's records are read on its route too: a host that cannot name one is refused
    // here, saying so, before the record is read or anything is written.
    route_in(
        &host.resources_for(definition)?,
        definition.app_id(),
        &DocumentId::workspace_default(),
    )?;
    let kind = definition.resource_type.clone();
    match named {
        // A launch naming the workspace's own record (a notification about
        // something in it) opens it as a launch naming nothing does.
        Some(id) if !(id.is_package_primary() && definition.keeps_workspace_resource()) => host
            .prepare_resource(
                definition,
                instance,
                DocumentCheckout::new(id, kind),
                inputs,
            ),
        _ => host.prepare_default(
            definition,
            instance,
            DocumentCheckout::new(DocumentId::workspace_default(), kind),
            None,
            inputs,
        ),
    }
}

/// Prepare `A` for a launch: the record its arguments name, and the
/// arguments handed to the component for [`ResourceApp::launch`]. A first
/// argument naming a file of a type the app [opens](ResourceApp::OPENS) is
/// also handed over as that file, as a desktop handing it the file would.
#[cfg(tilo_native_runner)]
fn prepare_app<A: ResourceApp>(
    definition: &ApplicationDefinition,
    args: &LaunchArgs,
) -> Result<PreparedComponentInputs, LaunchError> {
    prepare_hooked(hooks::<A>(), definition, args)
}

#[cfg(tilo_native_runner)]
fn prepare_hooked(
    app: &AppHooks,
    definition: &ApplicationDefinition,
    args: &LaunchArgs,
) -> Result<PreparedComponentInputs, LaunchError> {
    let kept_here = kept_on_this_device(app, definition);
    // A window brought back, which its launch names nothing for, opens on the file or folder it
    // showed as the launch that first opened it there did.
    let restored = if args.positionals().is_empty()
        && !isolated(args, app.private_windows && args.has(PRIVATE_FLAG))
        && args.value("--data-dir").is_none()
        && kept_here.is_none()
    {
        NativeProcess::window_shows(definition)?
            .map(|path| vec![path.to_string_lossy().into_owned()])
    } else {
        None
    };
    let (record, arguments) =
        resource_argument(restored.as_deref().unwrap_or_else(|| args.positionals()));
    let options = launch_options(app, args);
    let named = record;
    // A recording replays in a private window: nothing it shows reaches
    // the person's records, devices or members.
    let private = (app.private_windows && args.has(PRIVATE_FLAG)) || names_recording(arguments);
    let mut prepared = prepare_named(definition, args, named, private, kept_here.as_deref())?;
    // A window someone looks at shows before its record. What drives or photographs one acts
    // on the record from its first step: it waits for it.
    let drives = args.headless.is_some()
        || args.shots.is_some()
        || args.responsive_matrix.is_some()
        || args.native_audit;
    if drives && let Some(record) = prepared.context.resource_opening() {
        record.take_in(true).map_err(LaunchError::Record)?;
    }
    hand_launch(definition, arguments, &mut prepared)?;
    prepared.context.provide_launch_options(options);
    // The session launches the target of a playback handoff with where it
    // stood in its environment; a capture continues nothing, and neither does
    // a later window the shell opens in the process.
    if args.shots.is_none()
        && ui_app::window_link::requested_instance().is_none()
        && let Some(handoff) = process_handoff()
    {
        prepared.context.provide_handoff(handoff);
    }
    Ok(prepared)
}

/// Whether the launch names a recording to replay: a first argument that
/// is a path to one.
#[cfg(tilo_native_runner)]
fn names_recording(arguments: &[String]) -> bool {
    arguments
        .first()
        .filter(|argument| !argument.contains("://"))
        .and_then(|path| tilo_ui_base::dnd::mime_for_path(std::path::Path::new(path)))
        == Some(tilo_content::RECORDING.mime)
}

/// The playback handoff the session handed this process at its start.
#[cfg(tilo_native_runner)]
fn process_handoff() -> Option<ui_app::application::PlaybackHandoff> {
    let position_ms = std::env::var("TILO_MEDIA_HANDOFF_POSITION_MS")
        .ok()?
        .parse()
        .ok()?;
    Some(ui_app::application::PlaybackHandoff {
        position_ms,
        resume_playing: std::env::var("TILO_MEDIA_HANDOFF_RESUME_PLAYING")
            .is_ok_and(|value| value == "1"),
        title: std::env::var("TILO_MEDIA_HANDOFF_TITLE")
            .ok()
            .filter(|title| !title.trim().is_empty()),
    })
}

/// The options of `A`'s own that `args` named, in declaration order.
#[cfg(tilo_native_runner)]
fn launch_options(app: &AppHooks, args: &LaunchArgs) -> Vec<ui_app::application::LaunchOption> {
    let options = app.options.iter().filter_map(|&name| {
        args.value(name)
            .map(|value| ui_app::application::LaunchOption {
                name: name.to_owned(),
                value: Some(value.to_owned()),
            })
    });
    let flags = app
        .flags
        .iter()
        .filter(|&&name| args.has(name))
        .map(|&name| ui_app::application::LaunchOption {
            name: name.to_owned(),
            value: None,
        });
    options.chain(flags).collect()
}

/// Hand a prepared component what its launch named: the arguments, and the
/// file the first one names when the app opens its type and it is a path
/// rather than a URL.
#[cfg(tilo_native_runner)]
pub(crate) fn hand_launch(
    definition: &ApplicationDefinition,
    arguments: &[String],
    prepared: &mut PreparedComponentInputs,
) -> Result<(), LaunchError> {
    hand_launch_to(definition, arguments, &mut prepared.context)
}

/// Hand `context` what a launch naming `arguments` names: the arguments,
/// and on a device with paths the file the first one names when the app
/// opens its type.
#[cfg_attr(
    not(tilo_native_runner),
    expect(
        clippy::unnecessary_wraps,
        reason = "only a device with paths reads a file"
    )
)]
fn hand_launch_to(
    definition: &ApplicationDefinition,
    arguments: &[String],
    context: &mut ProcessContext,
) -> Result<(), LaunchError> {
    // A URL (`https://…`, `file://…`) is an argument for the app to resolve,
    // not a path on this device.
    #[cfg(tilo_native_runner)]
    if let Some(path) = arguments
        .first()
        .filter(|argument| !argument.contains("://"))
        .map(std::path::Path::new)
        && let Some(file) = launched_file(definition, path)?
    {
        context.provide_open_file(file);
    }
    #[cfg(not(tilo_native_runner))]
    let _ = definition;
    context.provide_launch_arguments(arguments.to_vec());
    Ok(())
}

/// Open, in the window `reopener` belongs to, what a launch of `app` naming
/// `arguments` opens ([`ResourceApp::launch_resource`], [`ResourceApp::launch`]):
/// the component built for that record takes the window, its own record and
/// history with it. The store's refusal of the record, an unreadable file
/// or the app's refusal to build leaves the window as it is, and is the
/// answer the returned outcome gives.
fn open_in_place(
    app: &'static AppHooks,
    reopener: &ui_app::application::Reopener,
    arguments: Vec<String>,
) -> ui_app::application::ReplacementOutcome {
    // Built when the host takes it: the record store is busy while the
    // asking view handles the event or operation that asked.
    reopener.replace_with(move |reopener| {
        let definition = (app.definition)();
        // A record named by its uri (one of the app's documents a list
        // offers) opens as a launch naming it does.
        let (named, rest) = resource_argument(&arguments);
        let record = named.unwrap_or_else(DocumentId::minted);
        let (mut context, target) = reopener.prepare(definition, record)?;
        hand_launch_to(definition, rest, &mut context)?;
        let component = definition.instantiate(context, target, RestoreInput::None)?;
        Ok(ui_app::application::ComponentReplacement::new(
            component, arguments,
        ))
    })
}

/// The file at `path` to hand the component, when `definition` opens its
/// type; `None` for any other argument (a URL, a folder, another type).
#[cfg(tilo_native_runner)]
fn launched_file(
    definition: &ApplicationDefinition,
    path: &std::path::Path,
) -> Result<Option<ui_app::application::OpenFile>, LaunchError> {
    // A regular file whose name says nothing of its type is plain bytes.
    let Some(media_type) = tilo_ui_base::dnd::mime_for_path(path)
        .or_else(|| path.is_file().then_some("application/octet-stream"))
        .filter(|media_type| definition.opens_media_type(media_type))
    else {
        return Ok(None);
    };
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let unreadable = |error: String| {
        LaunchError::Operation(format!("{} cannot be read: {error}", path.display()))
    };
    let bytes = tilo_files::file_at(path)
        .and_then(|(dir, file)| tilo_files::blocking::read(&dir, &file))
        .map_err(|error| unreadable(error.to_string()))?;
    let (file, _receipt) =
        ui_app::application::OpenFile::new(&name, media_type, bytes).map_err(unreadable)?;
    Ok(Some(file))
}

#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
fn prepare_definition(
    definition: &ApplicationDefinition,
    args: &LaunchArgs,
) -> Result<PreparedComponentInputs, LaunchError> {
    let (record, _) = resource_argument(args.positionals());
    prepare_named(definition, args, record, false, None)
}

/// Where an app that takes part in no workspace runtime keeps its window's records when nothing
/// handed it a connection to Tilo on the device: a profile of this device's own, as a
/// `--data-dir` launch keeps them. Such an app runs only here, or is Tilo on this device itself
/// (a phone's app, which starts the device's daemon in its own process and so has no runtime to
/// attach to) and has handed its window no connection: until a person's identity has the phone.
/// `None` for every other launch, which reads its records over its connection.
#[cfg(tilo_native_runner)]
fn kept_on_this_device(
    app: &AppHooks,
    definition: &ApplicationDefinition,
) -> Option<std::path::PathBuf> {
    if app.attaches_runtime || ui_app::launch::connection_handed() || NativeProcess::connected() {
        return None;
    }
    tilo_paths::data_dir().map(|data| data.join(definition.app_id()))
}

/// The record a launch names with a first argument
/// `tilo-record:<id>` ([`DocumentId::uri`]), as the session launches an app to
/// run an action on one of its records, and the arguments after it.
fn resource_argument(arguments: &[String]) -> (Option<DocumentId>, &[String]) {
    match arguments.split_first() {
        Some((first, rest)) => match DocumentId::from_uri(first) {
            Some(record) => (Some(record), rest),
            None => (None, arguments),
        },
        None => (None, arguments),
    }
}

#[cfg(all(test, tilo_native_runner))]
mod resource_argument_tests {
    use super::*;

    #[test]
    fn a_record_uri_names_the_record_and_is_not_handed_to_the_app() {
        let record = DocumentId::minted();
        let arguments = vec![record.uri(), "--then".to_owned()];
        let (named, rest) = resource_argument(&arguments);
        assert_eq!(named, Some(record));
        assert_eq!(rest, ["--then".to_owned()]);

        let plain = vec!["notes.md".to_owned()];
        assert_eq!(resource_argument(&plain), (None, plain.as_slice()));
        assert_eq!(resource_argument(&[]), (None, [].as_slice()));
    }
}

/// Whether the launch is a capture's window: a screenshot, or a headless drive that names a
/// scenario, built from that scenario's fixtures on a profile of its own.
#[cfg(tilo_native_runner)]
fn captured(args: &LaunchArgs) -> bool {
    args.shots.is_some()
        || args.responsive_matrix.is_some()
        || (args.headless.is_some() && args.scenario.is_some())
}

/// Whether the launch runs on a private profile removed with the process: captures, audits,
/// headless driving, first-frame measurements and private windows never touch the person's, unless
/// a headless drive or a measurement names its profile with `--data-dir`.
#[cfg(tilo_native_runner)]
fn isolated(args: &LaunchArgs, private: bool) -> bool {
    private
        || captured(args)
        || args.native_audit
        || ((args.headless.is_some() || args.first_frame) && args.value("--data-dir").is_none())
}

#[cfg(tilo_native_runner)]
fn prepare_named(
    definition: &ApplicationDefinition,
    args: &LaunchArgs,
    named: Option<DocumentId>,
    private: bool,
    kept_here: Option<&std::path::Path>,
) -> Result<PreparedComponentInputs, LaunchError> {
    let inputs = ComponentRunnerInputs::from_native_process();
    let captured = captured(args);
    if isolated(args, private) {
        let profile = super::profile::Kept::fresh()?;
        let profile_root = profile.path().to_path_buf();
        let content = profile_content(profile.path());
        // The profile is a workspace of its own, which nothing else keeps: it is
        // named by an id, so the records kept in it have a route, and it holds
        // its own members' keys, so what its windows store is sealed once for
        // it and reaches nothing outside ([`super::profile::hold_workspace_keys`]).
        // Its records live as long as the process, in its memory.
        let workspace = tilo_resource::fresh_uuid().to_string();
        let mut host = ApplicationOwner::with_port(
            Some((profile.records(), true)),
            definition.app_id(),
            "capture-device".into(),
            &workspace,
            MemberId::person("capture-author"),
            tilo_ui_base::permissions::SharedPermissions::default(),
            tilo_actions::ActionContext::default(),
        )?;
        let mut prepared = prepare_on(&mut host, definition, CAPTURE_INSTANCE, named, inputs)?;
        prepared.context.provide_content(content);
        prepared.context.provide_harness_device(
            super::harness_device::HarnessDevice::member_of(
                &workspace,
                &MemberId::person("capture-author"),
                Role::Owner,
            )
            .shown(),
        );
        // An audit and a headless drive certify and drive the app someone
        // uses; only a screenshot, or a drive of a named scenario, is built
        // from fixtures.
        if captured {
            // A drive invokes what the scene publishes; a screenshot only
            // photographs it.
            let scenario = args.scenario.clone();
            let capture = if args.headless.is_some() {
                Capture::driven(scenario)
            } else {
                Capture::new(scenario)
            };
            prepared.context.provide_capture(capture);
        }
        if private {
            prepared.context.provide_private();
        }
        let prepared = super::profile::in_profile(prepared, &profile_root, definition.app_id());
        super::profile::hold_workspace_keys(&prepared.context, &workspace)?;
        return Ok(prepared);
    }
    if let Some(directory) = args
        .value("--data-dir")
        .map(std::path::Path::new)
        .or(kept_here)
    {
        let author = ::collaboration::local_user_id();
        let mut host = super::profile::data_dir_host(
            directory,
            definition.app_id(),
            &author,
            tilo_ui_base::permissions::SharedPermissions::default(),
        )?;
        let mut prepared = prepare_on(
            &mut host,
            definition,
            super::profile::DATA_DIR_INSTANCE,
            named,
            inputs,
        )?;
        prepared
            .context
            .provide_content(super::profile::data_dir_content(directory));
        prepared.context.provide_harness_device(
            super::harness_device::HarnessDevice::member_of(
                super::profile::DATA_DIR_WORKSPACE,
                &author,
                Role::Owner,
            )
            .shown(),
        );
        let prepared = super::profile::in_profile(
            prepared,
            &super::profile::data_dir_root(directory),
            definition.app_id(),
        );
        super::profile::hold_workspace_keys(&prepared.context, super::profile::DATA_DIR_WORKSPACE)?;
        return Ok(prepared);
    }
    let mut prepared = NativeProcess::prepare_window(definition, named, inputs)?;
    prepared
        .context
        .provide_content(tilo_content_device::for_app());
    Ok(prepared)
}

/// The content store of a profile the launch keeps in `directory`: the
/// bytes its records name live with them, and go with them.
#[cfg(tilo_native_runner)]
pub(crate) fn profile_content(directory: &std::path::Path) -> tilo_content::ContentStore {
    tilo_content::ContentStore::in_dir(directory.join("content"))
}

/// Take the launch's actions ([`ResourceApp::launch`]) as the live host's
/// first idle tick does, before anything else drives the window.
#[cfg(tilo_native_runner)]
pub(crate) fn settle_launch(driver: &mut Driver) {
    driver.wait_until(tilo_process_services::time::Duration::ZERO, |_| true);
}

#[cfg(not(target_arch = "wasm32"))]
fn capture<A: ResourceApp>(driver: &mut Driver, args: &LaunchArgs) -> Result<(), LaunchError> {
    settle_launch(driver);
    super::stage::stage::<A>(driver, args.scenario.as_deref())
}

#[cfg(not(target_arch = "wasm32"))]
fn shot_viewport<A: ResourceApp>(args: &LaunchArgs) -> (u32, u32) {
    A::shot_viewport(args.scenario.as_deref())
}

#[cfg(tilo_native_runner)]
struct LiveOptionsKey<A>(std::marker::PhantomData<A>);

/// The options a live launch of `A` takes: its profile, its commands and its
/// own options.
#[cfg(tilo_native_runner)]
fn live_options<A: ResourceApp>() -> &'static [&'static str] {
    leaked(TypeId::of::<LiveOptionsKey<A>>(), || {
        let mut options = vec!["--data-dir"];
        options.extend(A::commands().iter().map(|command| command.option));
        options.extend(A::OPTIONS);
        options
    })
    .as_slice()
}

#[cfg(tilo_native_runner)]
struct LiveFlagsKey<A>(std::marker::PhantomData<A>);

/// The switches a live launch of `A` takes: its own, and `--private` when it
/// opens private windows.
#[cfg(tilo_native_runner)]
fn live_flags<A: ResourceApp>() -> &'static [&'static str] {
    leaked(TypeId::of::<LiveFlagsKey<A>>(), || {
        let mut flags = A::FLAGS.to_vec();
        if A::PRIVATE_WINDOWS {
            flags.push(PRIVATE_FLAG);
        }
        flags
    })
    .as_slice()
}

/// Run the command a launch of `A` names, if it names one.
#[cfg(tilo_native_runner)]
fn run_command<A: ResourceApp>(args: &LaunchArgs) -> Result<bool, LaunchError> {
    for command in A::commands() {
        if let Some(value) = args.value(command.option) {
            (command.run)(value)
                .map_err(|error| LaunchError::Operation(format!("{}: {error}", command.option)))?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// The flag that opens a private window of an app that offers them.
#[cfg(tilo_native_runner)]
const PRIVATE_FLAG: &str = "--private";

/// The launch specification of `A`, for apps that add options to it.
#[cfg(tilo_native_runner)]
pub fn launch_spec<A: ResourceApp>() -> LaunchSpec {
    let spec = LaunchSpec::from_definition(definition::<A>())
        .component_host(prepare_app::<A>)
        .native_services()
        .capture_scenario(capture::<A>)
        .shot_viewport(shot_viewport::<A>)
        .scenarios(A::scenarios())
        .reads_host(A::READS_HOST)
        .max_positionals(A::ARGUMENTS)
        .command_handler(run_command::<A>)
        .allowed_options(&["--data-dir"])
        .allowed_live_options(live_options::<A>())
        .allowed_live_flags(live_flags::<A>());
    let spec = if !A::ATTACHES_RUNTIME {
        // Such an app attaches to no runtime beside it, but a process that is its own launcher
        // (a phone running the device's daemon) attaches its window to the workspace over the
        // connection it handed it, as any launched app's window is.
        spec.runtime_attachment(|_| ui_app::launch::connection_handed())
    } else if A::PRIVATE_WINDOWS {
        // A private window is nobody's runtime member: it neither syncs
        // nor shares what it shows.
        spec.runtime_attachment(|args| !args.has(PRIVATE_FLAG))
    } else {
        spec
    };
    // An input surface types into other apps' fields: nothing drives it
    // without a person. It is a session service the compositor starts
    // without a workspace, so it has no workspace runtime to attach to.
    if A::BEHAVIOUR.window == ui_app::application::WindowRole::InputSurface {
        spec.disable_headless().runtime_attachment(|_| false)
    } else {
        spec
    }
}

/// Named for the same apps that build a native [`LaunchSpec`]; the browser
/// host mounts [`definition`] itself and never runs this path.
#[cfg(not(tilo_native_runner))]
pub fn launch_spec<A: ResourceApp>() -> crate::launch::LaunchSpec {
    crate::launch::LaunchSpec::from_definition(definition::<A>())
}

/// The launch specification of any application definition: the standard
/// component host, record and launch modes, without a resource type's
/// capture scenarios.
#[cfg(feature = "native")]
#[cfg(not(target_arch = "wasm32"))]
pub fn definition_launch_spec(definition: &'static ApplicationDefinition) -> LaunchSpec {
    LaunchSpec::from_definition(definition)
        .component_host(prepare_definition)
        .native_services()
        .allowed_options(&["--data-dir"])
        .allowed_live_options(&["--data-dir"])
}

/// Run `A`: the live window, or `--shots`, `--headless` and the other
/// standard launch modes. Needs the native runner (the default `native`
/// feature); a host without it drives [`launch_spec`] itself.
#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
pub fn run<A: ResourceApp>() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = run_helper::<A>(&args) {
        #[allow(
            clippy::exit,
            reason = "a helper the binary is ends the process with its own exit code"
        )]
        std::process::exit(code);
    }
    crate::launch::run_or_exit(&launch_spec::<A>());
}

/// Run the first of `A`'s [helpers](ResourceApp::helpers) that `args` is
/// for, answering the exit code the process ends with; `None` when the
/// command line is the app's own.
pub fn run_helper<A: ResourceApp>(args: &[String]) -> Option<i32> {
    for helper in A::helpers() {
        match (helper.run)(args) {
            Ok(None) => {}
            Ok(Some(code)) => return Some(code),
            Err(error) => {
                eprintln!("Error: {error}");
                return Some(1);
            }
        }
    }
    None
}
