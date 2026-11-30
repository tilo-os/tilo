//! The Tilo application SDK.
//!
//! The golden path is [`framework`]: declare a resource type and its actions
//! with [`tilo_resource`], write views against a [`framework::ViewCx`], and
//! [`framework::run`] provides storage, sync, collaboration, history, undo,
//! permissions, the action palette, the agent and script API, and search.
//! The CRDT engine is not part of that surface.
//!
//! The rendering toolkit is re-exported unchanged for widgets, custom
//! surfaces and the imperative escape hatches.
//!
//! Application manifests normally rename this package to `ui`:
//!
//! ```toml
//! ui = { package = "tilo-app", path = "../../crates/sdk/tilo-app" }
//! ```
//!
//! That one line is the whole manifest an app needs. Every OS affordance is on
//! by default — history, undo, permissions, collaboration and device sync,
//! the host file chooser, media controls, notifications and GPU video — so an
//! app never picks features to get them. A headless tool that wants only the
//! toolkit sets `default-features = false`.
//!
//! Shell and framework internals may depend on the lower `tilo-ui` package directly;
//! ordinary applications should use this facade.

/// The base every widget is built on, named through the SDK for app authors.
pub use tilo_ui_base::*;
/// The runner's surface services, which differ from the base's by name.
pub use ui_app::surface_services;
pub use ui_app::*;

/// The widgets: the contract, layout and identity every widget shares, and the controls built on them.
pub mod widget {
    pub use tilo_ui_base::widget::*;
    pub use ui_app::widget::*;
}

/// The document editor and the rich text widgets it is made of: a block editor, a rich text
/// line, a rich input, the slash menu and tables.
pub use tilo_rich_edit as rich_edit;

/// Charts and plots: lines, bars, pies, distributions, hierarchies, flows, ranges and stat tiles.
pub use tilo_ui_charts as charts;

/// Drawn surfaces: ink and shapes, byte and diff grids, graph canvases.
pub use tilo_ui_drawing as drawing;

/// Media: image viewers and slideshows, call tiles, screen mirrors and level meters.
pub use tilo_ui_media_widgets as media;

/// Inputs: colour, number, radio, enum, person, time and picture fields, shortcut
/// recording, links, the live clocks and money.
pub use tilo_ui_input_widgets as inputs;

/// The asking surfaces: the file-open surface, find controls, guided pages and the inline
/// permission prompt.
pub use tilo_ui_choosers as choosers;

/// Windows and overlays: floating windows, stages, rails and viewports, docks and boards.
pub use tilo_ui_window_widgets as windows;

/// Assistant surfaces: a model's proposed actions, and the resource and action surface of a
/// small app.
pub use tilo_ui_assistant as assistant;

/// The page a window shows: its engine, the page painter and which of its pages a view shows.
pub use tilo_ui_webview as webview;

/// What a conversation is made of: its list, attachments, delivery and drafts.
pub use tilo_ui_conversation as conversation;

/// The on-screen keyboard's key pad.
pub use tilo_ui_keypad as key_pad;

/// The timelines: the calendar's days, weeks and months, and tracks of spans along a time axis.
pub use tilo_ui_timeline as timeline;

/// The capture studio: screenshots, recordings of the screen or a window, and marking a screenshot up.
pub use tilo_ui_base::capture;

/// The video player: a video with its transport, captions, playback rates and picture in picture.
pub use tilo_ui_video as video_player;

/// The secret prompt: the sheet that asks for a password, a passcode or a key.
pub use tilo_ui_secret as secret_prompt;

/// The search results: the rows, previews and commands system search shows.
pub use tilo_ui_search as search_results;

/// The file picker: the workspace's places and files, to open or save into.
pub use tilo_ui_file_picker as file_picker;

/// The window shell: a sidebar of places, an overview, the content and an inspector.
pub use tilo_ui_nav as nav_shell;

/// The map: children placed at points on a surface that pans and zooms.
pub use tilo_ui_map as map;

/// The host's raw operation protocol stays the toolkit's: this empty module
/// takes the place of `tilo_ui_base::host_operation` in the glob above, so an app
/// cannot name the protocol through the facade. Tests deliver operations with
/// [`framework::HostDelivery`]; the framework reaches `ui_app` directly.
#[doc(hidden)]
pub mod host_operation {}

/// The app framework: a workspace's records, their views, and the chains
/// kept beside them, read and written by every app that opens them.
pub mod framework;
/// Record trees the framework builds at runtime from what a type cannot
/// spell in its declaration: settings sections' setters, an app's
/// preferences, and a person's undo and redo of such a record.
pub mod records;
mod runner;

/// The toolkit's launch vocabulary, with `run` resolved to the runner this
/// build targets: the native event loop on Linux and macOS. A wasm build has
/// no runner: what hosts it mounts the app's definition itself.
pub mod launch {
    #[cfg(not(target_family = "wasm"))]
    pub use crate::runner::{run, run_or_exit};
    pub use ui_app::launch::*;
}

/// The binary entry point of an app, identical on every target.
///
/// ```ignore
/// ui::main!(hello::App);                           // a `ResourceApp`
/// ui::main!(hello::App, init = hello::initialize);  // optional process setup
/// ui::main!(definition = hello::definition);       // fn() -> &'static ApplicationDefinition
/// ```
///
/// On Linux and macOS it runs the native runner with the standard launch
/// modes (`--shots`, `--headless`, …). A wasm build's binary is empty: what
/// hosts it mounts the app's definition itself.
#[macro_export]
macro_rules! main {
    (definition = $definition:expr) => {
        fn main() {
            // A browser page mounts the definition itself; its binary is empty.
            #[cfg(not(target_arch = "wasm32"))]
            $crate::launch::run_or_exit(&$crate::framework::definition_launch_spec($definition()));
        }
    };
    ($app:ty) => {
        $crate::main!($app, init = || {});
    };
    ($app:ty, init = $init:expr) => {
        fn main() {
            ($init)();
            #[cfg(not(target_arch = "wasm32"))]
            $crate::framework::run::<$app>();
        }
    };
}

/// Export the entry points every platform's host enters the app library by.
///
/// Invoke it once at the root of the app library, naming the [`framework::ResourceApp`]
/// type. The reload symbols `tilolang dev` loads into the process that already
/// owns the windows compile only for a `thin` build, the build that links one
/// shared `ui` so the new view is the same type as the windows already on
/// screen. On every target it also defines the library's `definition()`, the
/// entry a web build registers with the browser's toolkit core, as component
/// apps define theirs. On Android it defines `android_main`, which the
/// `NativeActivity` of `tilolang build --platform android` enters: the library
/// built as a `cdylib` is the whole app there, run as [`framework::run`] runs it, after
/// `init` when one is named (`ui::dev_reload_entry!(App, init = ..)`).
#[macro_export]
macro_rules! dev_reload_entry {
    ($app:ty) => {
        $crate::dev_reload_entry!($app, init = || {});
    };
    ($app:ty, init = $init:expr) => {
        $crate::android_main!(|| {
            ($init)();
            $crate::framework::run::<$app>()
        });

        #[cfg(feature = "thin")]
        extern crate runtime_dylib;

        #[cfg(feature = "thin")]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn tilo_dev_apply(
            id: *const u8,
            id_len: usize,
            state: *const u8,
            state_len: usize,
            out: *mut u8,
            out_cap: usize,
        ) -> isize {
            let _ = (id, id_len);
            unsafe {
                $crate::framework::dev_reload::copy_window_state(state, state_len, out, out_cap)
            }
        }

        #[cfg(feature = "thin")]
        #[unsafe(no_mangle)]
        pub extern "C" fn tilo_dev_linked_ui() -> *const () {
            $crate::framework::dev_reload::linked_ui()
        }

        #[cfg(feature = "thin")]
        #[unsafe(no_mangle)]
        pub extern "C" fn tilo_dev_publish_root() -> i32 {
            $crate::framework::dev_reload::publish_root::<$app>()
        }

        /// The app's toolkit definition, which a host running the app in its
        /// own process (the web build, the shell's built-in apps) mounts. It
        /// carries the app's committed surface: such a host runs no package
        /// whose payload could name one. The app's own binary never calls it.
        #[must_use]
        pub fn definition() -> &'static $crate::prelude::ApplicationDefinition {
            $crate::built_in_definition!($app)
        }
    };
}

/// The definition of the [`framework::ResourceApp`] `$app` for a process that
/// starts the app itself (the shell's built-in apps, the web desktop, an
/// agent's member process), naming the app crate's compiled surface
/// (`surface.json`) through `tilo_resource::committed_surface!`: such a process
/// loads no package whose payload names one. An app's library defines its `definition()` with it; the app's
/// own binary uses [`framework::definition`], so it does not carry the file.
#[macro_export]
macro_rules! built_in_definition {
    ($app:ty) => {{
        $crate::register_built_in_surface(
            <$app as $crate::framework::ResourceApp>::ID,
            $crate::tilo_resource::committed_surface!(),
        );
        $crate::framework::definition::<$app>()
    }};
}

/// Name the committed surface of an app a process starts itself, unless a
/// package already named one. Called by [`built_in_definition!`] with the
/// compiled surface the app ships.
#[doc(hidden)]
pub fn register_built_in_surface(app_id: &str, surface: Option<&'static str>) {
    if let Some(json) = surface {
        ui_app::app_surface::register_built_in(app_id, json);
    }
}

/// The resource layer, re-exported under its own name so `#[resource]` and
/// `#[derive(Model)]` expansions resolve through `use ui::prelude::*`.
pub use tilo_resource;

/// The actions every app's window publishes and the opening of an app into a
/// workspace, declared once: what an app offers another app through.
pub use collab_types::app_actions;

/// The workspace's own emoji and its agents: records every window of the
/// workspace opens, re-exported for the app that keeps them and for hosts
/// that show them.
pub use tilo_workspace_agent;
pub use tilo_workspace_emoji;

/// References to what apps keep ([`tilo_reference::ResourceRef`]), which
/// [`framework::ViewCx::reference`] shows and opens, re-exported so an app
/// names them without a dependency of its own.
pub use tilo_reference;

/// The role a member holds in a workspace, which an app's tests open it as.
pub use tilo_action_policy::Role;

/// The collab client (its requests, events and the manager that carries them), re-exported so an
/// app names it without a dependency of its own.
pub use collaboration;

/// The package registry's vocabulary (entries, artifacts, moderation cases)
/// that the SDK's moderation and package APIs speak, re-exported so an app
/// names those types without a dependency of its own.
pub use registry_types as registry;
/// JSON values for action arguments, component props and native-input
/// snapshots, re-exported so an app needs no dependency of its own.
pub use serde_json;
mod copy_catalogue;
/// A view written in the app language, shown where an app places it.
pub mod written_view;
/// Files on every target: capability-scoped directories on Linux and macOS,
/// the origin-private file system in the browser. Use it where `std::fs`
/// would fail on the web.
pub use tilo_files as files;

/// What a hand-written [`Widget`] draws and lays
/// out with: the renderer's scene and transforms, the layout tree and the
/// windowing events. Views built from [`framework::ViewCx`] never name them.
pub mod advanced {
    pub use ui_app::taffy::{NodeId, TaffyTree};
    pub use ui_app::vello::Scene;
    pub use ui_app::vello::kurbo::Affine;
    pub use ui_app::winit::event::WindowEvent;
}

/// The usual imports for application code.
pub mod prelude {
    #[cfg(all(feature = "native", not(target_arch = "wasm32")))]
    pub use crate::framework::run;
    #[cfg(all(not(target_arch = "wasm32"), any(test, feature = "test-support")))]
    pub use crate::framework::testing::HeadlessApp;
    pub use crate::framework::{
        ActionControl, Actions, Bindable, Command, Dispatcher, Each, EditsText, EffectCx,
        EffectStatus, Effected, Fixture, Form, Jobs, LaunchInput, Live, LiveRow, PersonKind,
        PersonResource, Query, ReadFailure, ResourceApp, ResourceSelection, ResourceSurface,
        Resources, RunMode, SeedCx, Setting, Submit, SurfaceCx, TextControl, ViewCx,
        WorkspaceResource,
    };
    pub use tilo_resource::{
        self, ActionCx, ActionDecl, ActionKind, Atom, Collection, Counter, Delta, Demand, Edit,
        Effect, Id, Invoke, MemberId, Model, Outbox, Params, Path, PlainText, Refusal, Replica,
        Resource, SearchEntry, Set, Settled, TextEdit, Undoing, resource,
    };
    pub use tilo_ui_base::i18n::LabelKey;

    pub use crate::nav_shell::{NavMode, NavPane, NavShell};
    pub use crate::search_results::SearchResultsView;
    pub use ::collaboration;
    pub use settings_model::{DeviceClass, Scope, SettingsSchema};
    pub use tilo_ui_assistant::resource_actions;
    pub use tilo_ui_assistant::resource_actions::{ActionForm, ActionValue};
    pub use tilo_ui_base::LatestRequest;
    pub use tilo_ui_base::LatestTask;
    pub use tilo_ui_base::LocalState;
    pub use tilo_ui_base::PresenceCtx;
    pub use tilo_ui_base::TextRenderer;
    pub use tilo_ui_base::Theme;
    pub use tilo_ui_base::collection_transition::ListModelChange;
    pub use tilo_ui_base::presence;
    pub use tilo_ui_base::tokens::TextRole;
    pub use tilo_ui_base::{arriving::Arrival, arriving::Arriving};
    pub use tilo_ui_base::{
        widget::ActionEmitter, widget::AudiencePresentationProvider,
        widget::CompleteContentProvider, widget::ContentKind, widget::ControlBindingKind,
        widget::ControlBindingMetadata, widget::Element, widget::EventCtx,
        widget::FullscreenProvider, widget::NativeViewLifecycle, widget::Spacer, widget::Widget,
    };
    pub use ui_app::application::{
        ANY_MEDIA_TYPE, AppComponent, ApplicationCatalog, ApplicationDefinition,
        ComponentBehaviour, ComponentRunnerInputs, LaunchTarget, OpenFile, PlaybackHandoff,
        PreparedComponentInputs, ProcessContext, ProcessContextInputs, RestoreInput,
    };
    pub use ui_app::application_view::{InstanceViewStore, SavedInstanceView};
    pub use ui_app::floating_surface::FloatingSurfaceProvider;
    pub use ui_app::launch::ComponentHostPreparer;
    pub use ui_app::resource::{
        DOCUMENT_ID_XATTR, DocumentCheckout, DocumentId, ResourceSaveStatus, ResourceType,
        WorkspaceAnswer,
    };
    pub use ui_app::tilo_actions;
    pub use ui_app::tilo_actions::{ActionError, ActionNeed, ActionRegistry, ExecutionLocus};
    pub use ui_app::vello::kurbo::{Point, Rect, Size};
    pub use ui_app::widget::data_table::{
        ColumnDef, ColumnWidth, DataTable, TableModel, TableModelChange,
    };
    pub use ui_app::widget::virtual_list::{ListModel, VirtualList};
    pub use ui_app::widget::{Collaborative, Continuable};
    pub use ui_app::{
        SearchRegistry, State, UndoAccess, UndoRequest, UndoStatus, column, history_source, row,
        search, stack,
    };
    pub use ui_app::{
        widget::Banner, widget::Button, widget::Card, widget::Checkbox, widget::Column,
        widget::Container, widget::Dropdown, widget::EmptyState, widget::FilterCount,
        widget::Filterable, widget::Filtered, widget::FindBar, widget::FindMatch,
        widget::FindOptions, widget::FindScope, widget::Findable, widget::ModelView,
        widget::NavItem, widget::NavList, widget::NavSection, widget::QrWidget, widget::Row,
        widget::Scrollable, widget::SearchField, widget::Slider, widget::Spinner, widget::Stack,
        widget::Text, widget::TextInput, widget::Toggle, widget::labeled_check,
        widget::labeled_field,
    };
}
