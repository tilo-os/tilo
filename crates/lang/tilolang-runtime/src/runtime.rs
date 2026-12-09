//! The public face of the runtime.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::Value as Json;

use crate::authority::Authority;
use crate::catalogue::{Signature, catalogue};
use crate::core::{Core, Delivery, ModelHost, OutsideSink};
use crate::engine::{DEFAULT_LIMITS, EngineLimits};
use crate::error::RuntimeError;
use crate::exec::{Admission, InvokeOutcome};
use crate::ids::{Actor, DocId, ModuleHash, PackageId, RunId};
use crate::meta::Meta;
use crate::project::{ProjectOptions, project};
use crate::settle::{AgentBlock, InvocationEntry};
use crate::store::{ChangeNote, EffectEntry, Store, StoreError, Version};
use crate::value::{ActionRef, ResourceRef, Value};
use crate::view_instance::ViewInstance;
use tilolang::{BlockKind, Compiled, CompiledBlock};

/// Someone in the system's call held on a resource, as `call_members(r)` reads them
/// (`host.CallMember`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is one of the call's own switches a view shows: talking, muted, deafened, camera, screen"
)]
pub struct CallMember {
    pub who: Actor,
    /// Whether it is the person looking, from this device.
    pub mine: bool,
    pub speaking: bool,
    pub muted: bool,
    pub deafened: bool,
    pub camera: bool,
    pub screen: bool,
    /// How loud this device plays them, in percent of as they arrive: 100 unless the person set
    /// them otherwise here.
    pub volume: u16,
    /// Someone a bridge carries into the call from another service: which service, what it
    /// calls them, and their picture there. `None` for someone in the call here.
    pub bridged: Option<Bridged>,
    /// Whether it is the person looking, whose call another of their devices handed to this one
    /// and who took it here: the view joins it the way its app joins a call.
    pub handed: bool,
}

/// A microphone the system's call can send from, as `call_inputs(r)` reads them
/// (`host.CallInput`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallInput {
    /// Its id, as `select_call_input` names it.
    pub id: String,
    /// What it is called where the person chooses between them.
    pub label: String,
    /// Whether the call sends from it now.
    pub current: bool,
    /// Whether it is a camera; it is a microphone otherwise.
    pub camera: bool,
}

/// Someone in a call from another service, as the bridge that carries them in says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bridged {
    /// The service (`discord`).
    pub service: String,
    /// What that service calls them.
    pub name: String,
    /// The address of their picture there; empty for none.
    pub avatar: String,
}

/// An invocation on the system's dispatch as its record reads now, as `invoked(id)` reads it
/// (`host.Invoked`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Invoked {
    /// The workspace its record is in, and its id there: what its record is addressed by.
    pub workspace: String,
    pub id: String,
    /// `running`, `waiting`, `ended`, `failed`, `cancelled` or `undone`.
    pub state: String,
    pub action: String,
    pub title: String,
    pub summary: String,
    pub failure: String,
    /// The ids of the invocations it made, oldest first.
    pub calls: Vec<String>,
    pub provider: String,
    pub model: String,
    pub cost: f64,
    /// What it made or revealed, by each resource's published address (`tl:<app>:<id>`).
    pub made: Vec<String>,
    /// How long it ran, in milliseconds; 0 while running or unknown.
    pub duration_ms: i64,
    /// A compact readable summary of what it answered; empty when none.
    pub output: String,
    /// How many changes it made to the workspace's records.
    pub changes: usize,
    /// How many of its changes were taken back since.
    pub undone: usize,
    /// Whether its changes can still be taken back cleanly.
    pub undoable: bool,
    /// Total tokens used across its model calls; 0 when unknown.
    pub tokens: i64,
    /// Input/prompt tokens counted by the provider; 0 when unknown.
    pub input_tokens: i64,
    /// Output/answer tokens counted by the provider; 0 when unknown.
    pub output_tokens: i64,
    /// When the invocation started, in milliseconds since the Unix epoch; 0 when unknown.
    pub started_ms: i64,
}

/// A tilolang line the person ran from a window, as `lines_run(r)` reads it (`host.LineRun`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineRun {
    pub line: String,
    pub running: bool,
    pub said: String,
    pub failed: bool,
}

/// What settling the declared effects did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettleReport {
    pub delivered: usize,
    /// Entries the service refused, with its reason. They are settled as rejected.
    pub failed: Vec<(String, String)>,
    /// Entries marked as being handed over: handed over on the next settle, once the mark is
    /// in the record.
    pub marked: usize,
    /// Entries handed over that the service has not answered yet: they are not handed over
    /// again, only asked what became of them.
    pub awaited: usize,
    /// Entries the sink could not take now: they stay marked as going and are handed over on a
    /// settle yet to come.
    pub deferred: usize,
    /// Entries whose service could not be reached: they wait to go online.
    pub waiting: usize,
    /// Entries another process was handing over when it stopped: outcome unknown.
    pub unknown: usize,
    /// Entries held back until a moment that has not come yet: nothing was done with them.
    pub held: usize,
}

/// This process's token, which an effect entry it marks as being handed over carries: an
/// entry marked by another token was being handed over by a process that stopped (the record
/// has one writer on a device).
fn process_token() -> &'static str {
    static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TOKEN.get_or_init(|| {
        let nanos = tilo_clock::wall()
            .duration_since(tilo_clock::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        // A page is one process, with no id of its own.
        #[cfg(target_arch = "wasm32")]
        let process = 0;
        #[cfg(not(target_arch = "wasm32"))]
        let process = std::process::id();
        format!("{process}-{nanos:x}")
    })
}

/// What evaluating a block produced.
pub enum BlockOutput {
    View(Box<ViewInstance>),
    Action(InvokeOutcome),
    Data(Value),
}

/// An in-memory sink for tests and demos. Clones share the delivered list.
#[derive(Clone, Default)]
pub struct MemorySink {
    delivered: Rc<RefCell<Vec<(String, Json)>>>,
}

impl MemorySink {
    pub fn new() -> Self {
        Self::default()
    }

    /// Everything delivered so far: capability and payload.
    pub fn delivered(&self) -> Vec<(String, Json)> {
        self.delivered.borrow().clone()
    }
}

impl OutsideSink for MemorySink {
    fn deliver(&mut self, capability: &str, payload: &Json) -> crate::core::Delivery {
        self.delivered
            .borrow_mut()
            .push((capability.to_owned(), payload.clone()));
        crate::core::Delivery::Delivered
    }
}

/// The tilolang runtime: loads packages and runs their actions, programs and views.
pub struct Runtime {
    pub(crate) core: Rc<Core>,
}

impl Runtime {
    /// A runtime over `store`, deciding invocations with `authority`.
    ///
    /// # Errors
    ///
    /// A message when the engine cannot be set up, which is a bug.
    pub fn new(
        store: impl Store + 'static,
        authority: impl Authority + 'static,
    ) -> Result<Self, RuntimeError> {
        Self::with_limits(store, authority, DEFAULT_LIMITS)
    }

    /// As [`Runtime::new`], with explicit fuel and memory limits.
    ///
    /// # Errors
    ///
    /// As [`Runtime::new`].
    pub fn with_limits(
        store: impl Store + 'static,
        authority: impl Authority + 'static,
        limits: EngineLimits,
    ) -> Result<Self, RuntimeError> {
        let core = Core::new(Box::new(store), Box::new(authority), limits)
            .map_err(RuntimeError::Package)?;
        let runtime = Self { core };
        // The types the host provides to every module, such as `Invocation`, which a store that
        // keeps resources by kind stores its host resources as.
        runtime
            .core
            .store
            .borrow_mut()
            .declare_package(&tilolang::host_meta());
        runtime.publish_types();
        Ok(runtime)
    }

    /// Compile a module (cached by content hash), check it exports everything its metadata
    /// declares, and register it. Loading the same module twice returns the same id.
    ///
    /// # Errors
    ///
    /// `Package` for a module that does not link, lacks a declared export, or reuses another
    /// package's declaration ids.
    pub fn load_package(&self, wasm: &[u8], meta: Meta) -> Result<PackageId, RuntimeError> {
        self.load_library(&meta)?;
        let hash = self.core.engine.compile(wasm)?;
        self.add_catalogues(wasm, crate::words::WordsRole::Window);
        self.check_exports(&hash, &meta)?;
        // The Rust the package carries answers its own engine asks, here where its code runs.
        crate::carried::register(&meta.app, wasm).map_err(RuntimeError::Package)?;
        let lines = tilolang::meta::lines_from_wasm(wasm);
        let declared = meta.clone();
        let pkg = crate::registry::Package::with_lines(hash.clone(), meta, &lines)
            .map_err(RuntimeError::Package)?;
        self.core
            .registry
            .borrow_mut()
            .add(pkg)
            .map_err(RuntimeError::Package)?;
        self.core.store.borrow_mut().declare_package(&declared);
        self.publish_types();
        Ok(hash)
    }

    /// Load a new version of a package, replacing every loaded version of the same app: what a
    /// development reload does after the sources changed. Resources keep their state, since they
    /// are stored by declaration id; views opened over the old version keep running it until
    /// they are opened again.
    ///
    /// # Errors
    ///
    /// As [`Runtime::load_package`]; the old version stays loaded when the new one is refused.
    pub fn reload_package(&self, wasm: &[u8], meta: Meta) -> Result<PackageId, RuntimeError> {
        self.load_library(&meta)?;
        let hash = self.core.engine.compile(wasm)?;
        // The version loaded now brings its own words: a package reloaded after its catalogues
        // were translated reads them, not the ones it was loaded with before. The window's own
        // package still chooses the language; another app's, running here inline, rides along.
        let role = if self
            .core
            .registry
            .borrow()
            .packages()
            .iter()
            .any(|package| package.foreign && package.meta.app == meta.app)
        {
            crate::words::WordsRole::Used
        } else {
            crate::words::WordsRole::Window
        };
        self.add_catalogues(wasm, role);
        self.check_exports(&hash, &meta)?;
        // The Rust the package carries answers its own engine asks, here where its code runs.
        crate::carried::register(&meta.app, wasm).map_err(RuntimeError::Package)?;
        let lines = tilolang::meta::lines_from_wasm(wasm);
        let declared = meta.clone();
        let pkg = crate::registry::Package::with_lines(hash.clone(), meta, &lines)
            .map_err(RuntimeError::Package)?;
        self.core
            .registry
            .borrow_mut()
            .replace(pkg)
            .map_err(RuntimeError::Package)?;
        self.core.store.borrow_mut().declare_package(&declared);
        self.publish_types();
        Ok(hash)
    }

    /// Give the store the types every loaded package declares: the fields a record's links are
    /// read by.
    fn publish_types(&self) {
        let types = self.core.registry.borrow().loaded_types();
        self.core.store.borrow_mut().loaded_types(&types);
    }

    /// The standard library, `tilo.std`, beside the package `meta` describes, which was compiled
    /// against it ([`Meta::std`]). Every package compiles against it: its views travel to each as
    /// templates it expands where it calls them, and its `fn`s are code a package calls where it
    /// is (`std.reactions_said(keys)`), which runs only with the library loaded beside it. Its
    /// words ride along in the window's language, since a window shows some other package's views
    /// and never the library's own.
    ///
    /// A host handed the library's module (a tilolang runtime bundle carries the one its packages
    /// were built against, and the device hands it over before them) runs every package beside
    /// that one; any other host loads the library the compiler here ships. Either way a package
    /// compiled against another library is refused: its code calls functions and expands
    /// templates of the library it was built with, which are not the ones here. It runs on the
    /// tilolang runtime keyed by its library (`tilolang/<version>+tilolang.<digest>`).
    ///
    /// # Errors
    ///
    /// `Package` for a package compiled against another library than the one here; a message
    /// when the shipped library's module does not compile or link here, which is a bug: the
    /// library ships with the compiler that built this runtime.
    fn load_library(&self, meta: &Meta) -> Result<(), RuntimeError> {
        if meta.app == tilolang::stdlib::APP {
            return Ok(());
        }
        let held = self
            .core
            .registry
            .borrow()
            .packages()
            .iter()
            .find(|package| package.meta.app == tilolang::stdlib::APP)
            .map(|library| library.meta.std.clone());
        let here = held
            .clone()
            .unwrap_or_else(|| tilolang::stdlib::digest().to_owned());
        if meta.std != here {
            return Err(RuntimeError::Package(other_library(
                &meta.app, &meta.std, &here,
            )));
        }
        if held.is_some() {
            return Ok(());
        }
        let compiled = tilolang::stdlib::compiled();
        let hash = self.core.engine.compile(&compiled.wasm)?;
        self.add_catalogues(&compiled.wasm, crate::words::WordsRole::Used);
        self.check_exports(&hash, &compiled.meta)?;
        let lines = tilolang::meta::lines_from_wasm(&compiled.wasm);
        let pkg = crate::registry::Package::library(hash, compiled.meta.clone(), &lines)
            .map_err(RuntimeError::Package)?;
        self.core
            .registry
            .borrow_mut()
            .add(pkg)
            .map_err(RuntimeError::Package)?;
        Ok(())
    }

    fn check_exports(&self, hash: &ModuleHash, meta: &Meta) -> Result<(), RuntimeError> {
        let exports = self.core.engine.exports(hash);
        let wanted = meta
            .actions
            .iter()
            .map(|a| format!("a_{}", a.id))
            .chain(meta.views.iter().map(|v| format!("v_{}", v.id)))
            .chain(meta.fns.iter().map(|f| format!("n_{}", f.id)))
            .chain(
                meta.at_event
                    .iter()
                    .map(|f| tilolang::ir::at_event_export(&f.id)),
            )
            .chain(meta.actions.iter().flat_map(|a| {
                a.params
                    .iter()
                    .filter_map(|p| p.default.as_ref().map(|d| d.export.clone()))
            }))
            .chain(
                meta.actions
                    .iter()
                    .filter(|a| a.guard)
                    .map(|a| tilolang::ir::guard_export(&a.id)),
            )
            .chain(
                meta.actions
                    .iter()
                    .filter(|a| a.applies)
                    .map(|a| tilolang::ir::applies_export(&a.id)),
            );
        for name in wanted {
            if !exports.contains(&name) {
                return Err(RuntimeError::Package(format!(
                    "the module does not export `{name}`"
                )));
            }
        }
        Ok(())
    }

    /// Load a package the compiler produced.
    ///
    /// # Errors
    ///
    /// As [`Runtime::load_package`].
    pub fn load_compiled(&self, compiled: &Compiled) -> Result<PackageId, RuntimeError> {
        self.load_package(&compiled.wasm, compiled.meta.clone())
    }

    /// Load a package from its module alone: the metadata is read from the module's
    /// `tilolang.meta` section.
    ///
    /// # Errors
    ///
    /// `Package` when the module carries no readable metadata; otherwise as
    /// [`Runtime::load_package`].
    pub fn load_wasm(&self, wasm: &[u8]) -> Result<PackageId, RuntimeError> {
        let meta = Meta::from_wasm(wasm).ok_or_else(|| {
            RuntimeError::Package("the module has no readable tilolang.meta".into())
        })?;
        self.load_package(wasm, meta)
    }

    /// Whether a package of the app `app` is loaded here: this runtime's own, or another app's
    /// description ([`Runtime::load_foreign`]). A loader reads it so a package reaches the runtime
    /// once, whichever path names it: an app's `use`s and the device's providers may both.
    #[must_use]
    pub fn holds_app(&self, app: &str) -> bool {
        self.core.registry.borrow().holds_app(app)
    }

    /// Load the description of an app this runtime does not run: its types, actions and views,
    /// and no code. A view takes a resource of it as a parameter, its fields read from the
    /// readings its app publishes ([`Runtime::set_reading`]); an action of it is a child
    /// invocation at the app's own action API ([`crate::delegate`], [`Runtime::set_invoker`]).
    /// An app this runtime runs already keeps the package it runs, and loading its description
    /// answers that package.
    ///
    /// The package is identified by the hash of the description, which stands for the app's
    /// code authorship until a newer description of it replaces it.
    ///
    /// # Errors
    ///
    /// `Package` for a description that does not read, or one that reuses another package's
    /// declaration ids.
    pub fn load_foreign(&self, meta: Meta) -> Result<PackageId, RuntimeError> {
        let app = meta.app.clone();
        // An app this runtime runs already keeps its package: its code is what its own actions
        // and views run, and a description handed here must not stand in for it.
        if let Some(running) = self.core.registry.borrow().running_package_of(&app) {
            return Ok(running.hash.clone());
        }
        let hash = ModuleHash::of_bytes(&meta.to_json_bytes());
        let pkg = crate::registry::Package::foreign(hash, meta).map_err(RuntimeError::Package)?;
        let hash = self
            .core
            .registry
            .borrow_mut()
            .add(pkg)
            .map(|pkg| pkg.hash.clone())
            .map_err(RuntimeError::Package)?;
        self.publish_types();
        self.package_arrived(&app);
        Ok(hash)
    }

    /// Load another app's package with its module: its views run here, inline in the views
    /// that call them (`mail.inbox(m)`, or `show(r)` by the resource's type), as that package's own code,
    /// so what they create and invoke carries its module as the author, never the caller's.
    /// Its records stay its app's: a view of it reads a resource from the reading its app
    /// publishes ([`Runtime::set_reading`]), named by app and type (`mail#Inbox`), and its
    /// actions are child invocations at that app's action API ([`Runtime::set_invoker`]).
    ///
    /// # Errors
    ///
    /// As [`Runtime::load_package`].
    pub fn load_foreign_package(&self, wasm: &[u8], meta: Meta) -> Result<PackageId, RuntimeError> {
        self.load_library(&meta)?;
        let hash = self.core.engine.compile(wasm)?;
        self.add_catalogues(wasm, crate::words::WordsRole::Used);
        self.check_exports(&hash, &meta)?;
        let app = meta.app.clone();
        let pkg = crate::registry::Package::foreign_with_code(hash.clone(), meta)
            .map_err(RuntimeError::Package)?;
        self.core
            .registry
            .borrow_mut()
            .add(pkg)
            .map_err(RuntimeError::Package)?;
        self.publish_types();
        self.package_arrived(&app);
        Ok(hash)
    }

    /// Another app's package is loaded: a view call that read a resource of a type no package
    /// declared until now runs again, and draws it through that app's own views.
    fn package_arrived(&self, app: &str) {
        let arrivals = self.core.wanted_packages.borrow_mut().arrived(app);
        // A package that failed to load here and now arrived: its views draw again, and the
        // failure that stood in for them is forgotten.
        self.core.failed_views.borrow_mut().app_arrived(app);
        self.core.view_states.borrow_mut().set(
            crate::foreign::packages_key(),
            Value::Int(i64::try_from(arrivals).unwrap_or(i64::MAX)),
        );
    }

    /// Unload the app `app` this runtime does not run, which nothing here shows any more: its
    /// package (description or code) is declared here no more, and the readings of its
    /// resources are forgotten. Whether it was loaded.
    pub fn unload_foreign(&self, app: &str) -> bool {
        let removed = self.core.registry.borrow_mut().remove_foreign(app);
        self.core.foreign.borrow_mut().forget_app(app);
        self.core.wanted_packages.borrow_mut().forget(app);
        removed
    }

    /// The resources of apps whose code runs here (`Runtime::load_foreign_package`) that a
    /// view read before their readings came in, each its id and its type (`<app>#<Type>`):
    /// what the host asks the session to publish ([`Runtime::set_reading`]). Each is handed
    /// out once; until its reading comes, it reads as it would start.
    pub fn take_wanted(&self) -> Vec<(String, String)> {
        self.core.foreign.borrow_mut().take_wanted()
    }

    /// The resources of the apps `keep` names that views read before their readings came in,
    /// each its id and type. The rest stay asked for, for the host that answers them.
    pub fn take_wanted_of(&self, keep: impl FnMut(&str) -> bool) -> Vec<(String, String)> {
        self.core.foreign.borrow_mut().take_wanted_of(keep)
    }

    /// The resources `take` names by id and type that views read before their readings came in:
    /// the rest stay asked for, for the host that answers them.
    pub fn take_wanted_if(&self, take: impl FnMut(&str, &str) -> bool) -> Vec<(String, String)> {
        self.core.foreign.borrow_mut().take_wanted_if(take)
    }

    /// The apps whose package a view read a resource of before it was loaded here, each with
    /// the type as the view named it (`<app>#<Type>`): what the host loads
    /// ([`Runtime::load_foreign_package`]). Each app is asked for once; until its package
    /// comes, the view that read it shows its waiting state.
    pub fn take_wanted_packages(&self) -> Vec<(String, String)> {
        self.core.wanted_packages.borrow_mut().take()
    }

    /// Whether a view waits on the package of an app no host has served yet.
    pub fn wants_packages(&self) -> bool {
        self.core.wanted_packages.borrow().wants()
    }

    /// The first unresolved view failure, ignoring pending readings. Inspecting
    /// a window leaves the host's failure and recovery notifications intact.
    #[must_use]
    pub fn current_view_failure(&self) -> Option<crate::error::ViewFailure> {
        self.core
            .failed_views
            .borrow()
            .current()
            .find(|failure| !self.waiting(&failure.reason))
            .cloned()
    }

    /// The view calls that could not be shown since the last call — their package did not load
    /// here, or their view failed when it ran — each an app, a view and why
    /// ([`crate::error::ViewFailure`]). What the host says the person should hear about
    /// (`shell.md` §6, "Nothing can lock a person out"). Each is handed out once.
    pub fn take_view_failures(&self) -> Vec<crate::error::ViewFailure> {
        self.core.failed_views.borrow_mut().take()
    }

    /// The host could not load the package of `app`, for `reason`: a view of its that a screen
    /// calls draws a failed state naming it rather than waiting for a package that is not
    /// coming. [`Runtime::app_loaded`] clears it when the package does load.
    pub fn app_failed(&self, app: &str, reason: String) {
        self.core.failed_views.borrow_mut().app_failed(app, reason);
    }

    /// The apps whose package failed to load and then loaded here: what the host says the
    /// person's choice is back (`shell.md` §6). Each once.
    pub fn take_recovered_apps(&self) -> Vec<String> {
        self.core.failed_views.borrow_mut().take_recovered()
    }

    /// The view calls whose failure ended — the call ran again and succeeded: what the host
    /// says the person's view is back (`shell.md` §6). Each once.
    pub fn take_recovered_views(&self) -> Vec<crate::error::ViewFailure> {
        self.core.failed_views.borrow_mut().take_recovered_views()
    }

    /// Whether `error` — a view call's failure — was waiting on a reading that has not arrived
    /// yet (a place whose app publishes nothing yet, or whose record the session has not
    /// published): the call failed for want of data, not for a fault. A host shows that call's
    /// place its waiting state and draws the rest of the screen; the call runs again when the
    /// reading comes (`Runtime::set_reading`).
    pub fn waiting(&self, error: &str) -> bool {
        self.core.foreign.borrow().waiting(error)
    }

    /// The reading of `target`, a resource of an app this runtime does not run, whole, with the
    /// generation it was read at: what a Rust app's view is handed of the resource it shows.
    ///
    /// `None` before a reading arrived (the host is asked to publish one, as a field read does),
    /// and for a resource this runtime holds: its own records run from here.
    #[must_use]
    pub fn reading(&self, target: &ResourceRef) -> Option<(serde_json::Value, u64)> {
        if !crate::foreign::is_foreign(target) {
            return None;
        }
        self.core.foreign.borrow_mut().whole(target)
    }

    /// The reference `target` names, with its type filled in when it came in by its id alone: a
    /// resource another view dragged onto this one (a chip on a composer, a place's handle on
    /// the canvas) is carried as its published address and nothing more, so the type is read
    /// from the record this runtime holds, else from the reading its app published of it.
    ///
    /// `None` for an address no record holds and no reading names yet — a resource that is
    /// gone, or not synced here. A target that already names its type is returned as it is.
    #[must_use]
    pub fn resolve_ref(&self, target: &ResourceRef) -> Option<ResourceRef> {
        if !target.ty.is_empty() {
            return Some(target.clone());
        }
        self.core.resolve_ref(target)
    }

    /// What `person` has not seen of the items the resource `at` holds, as a reading of it
    /// carries it to another app's runtime ([`crate::store::UNSEEN`]). `None` for a resource
    /// that holds no items.
    #[must_use]
    pub fn unseen_reading(&self, person: &Actor, at: &ResourceRef) -> Option<Json> {
        let (field, item) = self.core.item_collection_of(at)?;
        let first = self.core.first_unseen_of(person, at, &field, &item).ok()?;
        let count = self.core.unread_count_of(person, at).ok().flatten()?;
        Some(serde_json::json!({ "first": first, "count": count }))
    }

    /// Whether this runtime holds a reading of `target` now (`set_reading`): one its session
    /// answered or it followed, which a program reads rather than ask for again.
    #[must_use]
    pub fn holds_reading(&self, target: &ResourceRef) -> bool {
        self.core.foreign.borrow().holds(target)
    }

    /// The reading of `target`, a resource of an app this runtime does not run, as the
    /// session's watch last saw it: the JSON its service read. Views that read a field of it
    /// run again at the next poll. Whether it differs from the reading held before: `false`
    /// when nothing moved.
    ///
    /// # Errors
    ///
    /// `Package` when `target` is a resource this runtime holds (it reads its own record), or
    /// the text is not a reading (JSON holding an object).
    pub fn set_reading(&self, target: &ResourceRef, reading: &str) -> Result<bool, RuntimeError> {
        if !crate::foreign::is_foreign(target) {
            return Err(RuntimeError::Package(format!(
                "`{}` is held here: its fields run from its own record",
                target.id_string()
            )));
        }
        let json: Json = serde_json::from_str(reading).map_err(|error| {
            RuntimeError::Package(format!("the reading of `{}`: {error}", target.id_string()))
        })?;
        if !json.is_object() {
            return Err(RuntimeError::Package(format!(
                "the reading of `{}` is not an object of its fields",
                target.id_string()
            )));
        }
        Ok(self.core.take_reading(target, json))
    }

    /// Say the store this runtime's resources are kept in answered a read it had not answered
    /// yet ([`crate::store::NOT_ANSWERED`]): the views that drew their waiting state for it run
    /// again, and read what the store answered.
    ///
    /// A host says this where its store answers a command a pass had given up waiting for: the
    /// read is asked again, the store answers it at once, and what a view showed as waiting is
    /// drawn as the resource it read.
    pub fn store_answered(&self) {
        self.core.store_answered();
    }

    /// Say this host publishes nothing of `target`, and nothing is coming: a device without the
    /// resource, or a host with no service that publishes it at all.
    ///
    /// A view that reads a field of it reads the field as its type starts — an empty list, none,
    /// off, the empty text, an enum's first case, a record whose own fields read so — and draws
    /// the empty state it draws for a device that has none of the resource. It never waits for a
    /// reading no host will hand in, and never draws a skeleton that cannot fill. A reading the
    /// host hands in later stands in its place ([`Self::set_reading`]).
    ///
    /// # Errors
    ///
    /// `Package` when `target` is a resource this runtime holds (its fields run from its own
    /// record).
    pub fn set_absent(&self, target: &ResourceRef) -> Result<(), RuntimeError> {
        if !crate::foreign::is_foreign(target) {
            return Err(RuntimeError::Package(format!(
                "`{}` is held here: its fields run from its own record",
                target.id_string()
            )));
        }
        self.core.foreign.borrow_mut().absent(target);
        Ok(())
    }

    /// Say this host publishes nothing of any resource of the app `app`, and none is coming: what
    /// a host none of whose services runs the app says (a browser page, which has no session).
    /// Its resources read as their types start, as [`Self::set_absent`] says, including the ones
    /// a view names by an id rather than a root.
    pub fn set_app_absent(&self, app: &str) {
        self.core.foreign.borrow_mut().absent_app(app);
    }

    /// Read who is in the workspace from `root`, its members' resource: the host hands its
    /// reading in as any other ([`Self::set_reading`]), read from the workspace it runs in.
    pub fn set_members_root(&self, root: &ResourceRef) {
        self.core.set_members_root(root);
    }

    /// Carry out the workspace's add-member action with `adder`: what a scenario naming a person
    /// or an agent (`person("Mia")`) does, so they are in the workspace's members' resource.
    pub fn set_member_adder(&self, adder: impl Fn(&Actor) -> Result<(), String> + 'static) {
        self.core.set_member_adder(Rc::new(adder));
    }

    /// Decide by a real workspace's access from now on: the members the host gives are the
    /// workspace's own. A scenario run here stages no one (`person("Leo")` names Leo, who is
    /// in the workspace only if its members say so) and may act only as whoever runs it, so a
    /// seed records nothing in someone else's name. A host without access (a test's, a shot's)
    /// stages the people its scenarios name.
    pub fn decide_by_workspace(&self) {
        self.core.members_decided.set(true);
    }

    /// Whether this runtime decides by a real workspace's access
    /// ([`Self::decide_by_workspace`]).
    #[must_use]
    pub fn decides_by_workspace(&self) -> bool {
        self.core.members_decided.get()
    }

    /// Evaluate an agent block as `actor`. A view renders and
    /// can be pressed; an action application is invoked, asking a person when the authority asks
    /// (the block's module is the author, so the chain starts with it); data is returned.
    ///
    /// # Errors
    ///
    /// `Package` for a module that does not link, a trap, or a value of the wrong type.
    pub fn run_block(
        &self,
        actor: &Actor,
        block: &CompiledBlock,
    ) -> Result<BlockOutput, RuntimeError> {
        let pkg = self.core.load_block(&block.wasm, &block.meta)?;
        match block.kind {
            BlockKind::View => {
                let target = crate::render::ViewTarget {
                    module: pkg.hash.clone(),
                    export: "b_main".to_owned(),
                    view: String::new(),
                    params: Vec::new(),
                };
                let window = crate::view_instance::default_window(&target, &[]);
                let view = ViewInstance::open(
                    Rc::clone(&self.core),
                    (actor.clone(), window),
                    target,
                    Vec::new(),
                )?;
                Ok(BlockOutput::View(Box::new(view)))
            }
            BlockKind::Action => {
                let Value::Action(aref) = self.core.eval_block(&pkg, &block.value_type, None)?
                else {
                    return Err(RuntimeError::Package(
                        "the block did not produce an action".into(),
                    ));
                };
                Ok(BlockOutput::Action(self.core.invoke_direct(actor, &aref)?))
            }
            BlockKind::Data => Ok(BlockOutput::Data(self.core.eval_block(
                &pkg,
                &block.value_type,
                None,
            )?)),
        }
    }

    /// Evaluate the source of a block an agent wrote, as `agent`: a view renders, a value is
    /// projected, and an action application runs or asks a person, recorded as an `Invocation`
    /// resource.
    ///
    /// # Errors
    ///
    /// A store failure while recording the invocation, or a block that traps.
    pub fn run_agent_block(&self, agent: &Actor, source: &str) -> Result<AgentBlock, RuntimeError> {
        self.core.run_agent_block(agent, source)
    }

    /// What the written view `source` by `author` is (`tilolang::written`): checked against
    /// every package this runtime holds, so it reads any type the workspace has installed.
    pub fn check_written_view(
        &self,
        source: &str,
        author: &Actor,
    ) -> Result<crate::written::WrittenViewInfo, Vec<tilolang::Diagnostic>> {
        self.core.check_written_view(source, author)
    }

    /// Open the written view `source` for `viewer` over `args`: it reads what `viewer` reads,
    /// and `author`, who wrote it, is its code author, so what it does with an action asks first
    /// unless the viewer trusts them.
    ///
    /// # Errors
    /// `Package` when it does not compile or takes other arguments; otherwise as
    /// [`Runtime::open_view`].
    pub fn open_written_view(
        &self,
        viewer: &Actor,
        source: &str,
        author: &Actor,
        args: Vec<Value>,
    ) -> Result<ViewInstance, RuntimeError> {
        self.core.open_written_view(viewer, source, author, args)
    }

    /// Record what became of the call `call` that asked a person, now that its answer came back
    /// (`done`, `declined` or `failed`): the `Invocation` resources on the resources of `about`
    /// that name it while it waits say so from then on.
    ///
    /// # Errors
    ///
    /// A store failure while reading or writing one.
    pub fn call_answered(
        &self,
        call: &str,
        about: &[ResourceRef],
        state: &str,
    ) -> Result<(), RuntimeError> {
        self.core.call_answered(call, about, state)
    }

    /// The suggestions waiting on `resource`: each the `Invocation` that names the call asking a
    /// person, and what it says, with the person or agent who suggested it. Empty when nothing
    /// waits on it.
    ///
    /// # Errors
    ///
    /// Never for a resource that exists; a store that cannot be read says nothing waits.
    #[must_use]
    pub fn proposals_of(
        &self,
        resource: &ResourceRef,
    ) -> Vec<(ResourceRef, crate::InvocationEntry)> {
        self.core.proposals_of(resource)
    }

    /// What the host recorded for an `Invocation` resource.
    ///
    /// # Errors
    ///
    /// `NotFound` when the resource is not an invocation.
    pub fn read_invocation(
        &self,
        invocation: &ResourceRef,
    ) -> Result<InvocationEntry, RuntimeError> {
        self.core.read_invocation(invocation)
    }

    /// Create a resource of a type, by id or by a name one loaded package declares.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown or ambiguous type, or a store failure.
    pub fn create(&self, ty: &str) -> Result<ResourceRef, RuntimeError> {
        self.core.make(&self.made_as(ty)?, None)
    }

    /// Create the per-workspace root of a type, by id or by a name one loaded package declares: the
    /// resource `root T` and a named root reach (`root-<type id>`).
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown or ambiguous type; a store failure, or a root that exists.
    pub fn create_root(&self, ty: &str) -> Result<ResourceRef, RuntimeError> {
        let new = self.made_as(ty)?;
        let id = format!("root-{}", new.ty);
        self.core.make(&new, Some(&id))
    }

    /// Create the root of `ty` at the document `id`, which a caller names: the one a root each
    /// device keeps its own stands at ([`Self::device_root_doc`]).
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown or ambiguous type; a store failure, or a root that exists.
    pub fn create_root_at(&self, id: &str, ty: &str) -> Result<ResourceRef, RuntimeError> {
        let new = self.made_as(ty)?;
        self.core.make(&new, Some(id))
    }

    /// Where the root type `ty` of `app` stands when each device keeps its own: under the device
    /// this host runs as (`devices/<device>/<app>/root-<type id>`). Two devices of a person, or of
    /// a workspace, never read each other's.
    #[must_use]
    pub fn device_root_doc(&self, app: &str, ty: &str) -> String {
        format!("devices/{}/{app}/root-{ty}", self.core.device_name())
    }

    /// The device this host runs as (`devices/<device>/…`): the one the host was opened for, or
    /// `local` for a host that is a device of its own.
    pub fn set_device(&self, device: Option<&str>) {
        *self.core.device.borrow_mut() = device.map(str::to_owned);
    }

    /// What a new resource of a type starts as, by id or by a name one loaded package declares.
    fn made_as(&self, ty: &str) -> Result<crate::store::NewResource, RuntimeError> {
        let reg = self.core.registry.borrow();
        let id = reg.resolve_global(ty).map_err(RuntimeError::NotFound)?;
        reg.new_record(&id)
            .ok_or_else(|| RuntimeError::NotFound(format!("type {ty}")))
    }

    /// Read a field of a resource, by field id or name. A resource of an app this runtime does
    /// not run reads its field from the reading its app publishes, as a view's code does.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown type or field; a store failure, or a reading that does not fit
    /// the type the app declares.
    pub fn read(&self, at: &ResourceRef, field: &str) -> Result<Value, RuntimeError> {
        let (_, info) = self
            .core
            .type_of_ref(&at.ty)
            .map_err(RuntimeError::NotFound)?;
        let f = info
            .field_by_id_or_name(field)
            .ok_or_else(|| {
                RuntimeError::NotFound(format!(
                    "field `{field}` of `{}`; fields are: {}",
                    info.name,
                    info.field_names()
                ))
            })?
            .clone();
        self.core
            .read_value(at, &f, None)
            .map_err(RuntimeError::Package)
    }

    /// What `at` is called, the way every surface that names it shows it: its title while it
    /// has one, else the words its type declares for it while untitled, else the package's
    /// title for a root, else its type's name.
    ///
    /// # Errors
    ///
    /// `NotFound` for a type this runtime does not run; a store failure, or a reading that
    /// does not fit the type the app declares.
    pub fn title(&self, at: &ResourceRef) -> Result<String, RuntimeError> {
        let (pkg, info) = self
            .core
            .type_of_ref(&at.ty)
            .map_err(RuntimeError::NotFound)?;
        let declared = pkg
            .meta
            .types
            .iter()
            .find(|ty| ty.id == info.id)
            .ok_or_else(|| RuntimeError::NotFound(format!("type {}", at.ty)))?;
        self.core
            .title_of(at, &pkg.meta, declared)
            .map_err(|fail| match fail {
                crate::engine::HostFail::Trap(message) => RuntimeError::Package(message),
                crate::engine::HostFail::Suspend => RuntimeError::Package("suspended".to_owned()),
            })
    }

    /// Invoke an action as `actor`. The action is an [`ActionRef`], or an
    /// `(action id, args)` pair for a call made straight by the actor.
    pub fn invoke_action(
        &self,
        actor: &Actor,
        action: impl Into<ActionRef>,
    ) -> Result<InvokeOutcome, RuntimeError> {
        self.core.invoke_direct(actor, &action.into())
    }

    /// [`Runtime::invoke_action`] as the run `run`: an invocation every replica names the same
    /// way — a trigger run for a record at an instant, on whichever device comes to run it —
    /// runs as that run on each of them, so the records it writes and the effects it queues are
    /// the same, and the workspace holds each of them once.
    ///
    /// # Errors
    ///
    /// As [`Runtime::invoke_action`].
    pub fn invoke_action_named(
        &self,
        run: &RunId,
        actor: &Actor,
        action: impl Into<ActionRef>,
    ) -> Result<InvokeOutcome, RuntimeError> {
        let action = action.into();
        self.core
            .invoke_direct_as(Some(run), actor, &action, action.from.as_ref())
    }

    /// What [`Runtime::invoke_action_named`] would tell as the run `run`, with the clock at `at`
    /// (an instant as `now` reads it), learned by running it and taking back everything it
    /// wrote: each notice under the id of the record the run writes for it
    /// ([`crate::notify::record_id`]), which a replica that runs the same run at that instant
    /// writes too. No notice is raised to the host, and nothing of the run stays in the store.
    ///
    /// What a device does to learn, ahead of a trigger's instant, what the trigger's run tells
    /// on it: a package's compiler holds such an action to telling and the clock (E149), so
    /// running it ahead reaches nothing outside.
    ///
    /// # Errors
    ///
    /// As [`Runtime::invoke_action`]; a run that was refused or waits tells nothing.
    pub fn rehearse_named(
        &self,
        run: &RunId,
        actor: &Actor,
        action: impl Into<ActionRef>,
        at: &str,
    ) -> Result<Vec<(String, crate::notify::Notice)>, RuntimeError> {
        let action = action.into();
        let rehearsal = format!("rehearsal:{run}");
        let at = at.to_owned();
        let pinned: Box<dyn Fn() -> String> = Box::new(move || at.clone());
        let clock = self.core.clock.replace(Some(pinned));
        let kept = self.core.rehearsed.replace(Some(Vec::new()));
        self.core.store.borrow_mut().begin_run(&rehearsal);
        let outcome = self
            .core
            .invoke_direct_as(Some(run), actor, &action, action.from.as_ref());
        // A rehearsal keeps nothing of what it wrote, not even what a call it made wrote after
        // it answered: it ran ahead to learn what the run tells, and tells no one.
        self.core.store.borrow_mut().discard_run(&rehearsal);
        *self.core.clock.borrow_mut() = clock;
        let told = self.core.rehearsed.replace(kept).unwrap_or_default();
        match outcome? {
            InvokeOutcome::Done(_) => Ok(told),
            _ => Ok(Vec::new()),
        }
    }

    /// [`Runtime::invoke_action`] made from the resource `from`: what the resources the action
    /// creates were made from, recorded in the change it makes (`created(r)?.from`,
    /// [`crate::Store::linked`]). What a "make from this" menu, or an agent working from
    /// something it read, sets.
    ///
    /// # Errors
    ///
    /// As [`Runtime::invoke_action`].
    pub fn invoke_action_from(
        &self,
        actor: &Actor,
        action: impl Into<ActionRef>,
        from: &crate::value::ResourceRef,
    ) -> Result<InvokeOutcome, RuntimeError> {
        self.core
            .invoke_direct_as(None, actor, &action.into(), Some(from))
    }

    /// [`Runtime::invoke_action`] of a call the dispatch delivered, made from `from` when it
    /// names it: the dispatch admitted it for `actor`, asking whoever had to say yes first, so
    /// the run does not ask them again.
    ///
    /// # Errors
    ///
    /// As [`Runtime::invoke_action`].
    pub fn invoke_admitted(
        &self,
        actor: &Actor,
        action: impl Into<ActionRef>,
        from: Option<&crate::value::ResourceRef>,
    ) -> Result<InvokeOutcome, RuntimeError> {
        self.invoke_admitted_through(actor, None, action, from)
    }

    /// [`Runtime::invoke_admitted`] of a call `actor` made through `app`'s process: the dispatch
    /// admitted the connection as a process the device started for that app, and the action reads
    /// it as `invoker.app()`, and as `invoker.holds_connection()` whether the host verified it is
    /// the program launched for that app's connection. `None` is a call made through no app's
    /// process.
    ///
    /// # Errors
    ///
    /// As [`Runtime::invoke_action`].
    pub fn invoke_admitted_through(
        &self,
        actor: &Actor,
        app: Option<crate::Through<'_>>,
        action: impl Into<ActionRef>,
        from: Option<&crate::value::ResourceRef>,
    ) -> Result<InvokeOutcome, RuntimeError> {
        let action = action.into();
        let from = from.or(action.from.as_ref());
        self.core
            .invoke_admitted((actor, app), &action, from, Admission::Answered)
    }

    /// [`Runtime::invoke_admitted_through`] of a call nobody admitted: no dispatch asked for it
    /// and no press of the person's proves it (a program's or an assistive technology's act on
    /// the window). It is decided as the call the app's own code makes for `actor`, so what code
    /// may not do by itself (reaching outside) waits for their yes.
    ///
    /// # Errors
    ///
    /// As [`Runtime::invoke_action`].
    pub fn invoke_unproven_through(
        &self,
        actor: &Actor,
        app: Option<crate::Through<'_>>,
        action: impl Into<ActionRef>,
        from: Option<&crate::value::ResourceRef>,
    ) -> Result<InvokeOutcome, RuntimeError> {
        let action = action.into();
        let from = from.or(action.from.as_ref());
        self.core
            .invoke_admitted((actor, app), &action, from, Admission::Unproven)
    }

    /// [`Runtime::invoke_admitted_through`] of a call the dispatch admitted again on the person's
    /// yes on the system's confirm, to the call as it was shown to them: the run is the one they
    /// answered, so what its own code goes on to call does not ask them again.
    ///
    /// # Errors
    ///
    /// As [`Runtime::invoke_action`].
    pub fn invoke_approved_through(
        &self,
        actor: &Actor,
        app: Option<crate::Through<'_>>,
        action: impl Into<ActionRef>,
        from: Option<&crate::value::ResourceRef>,
    ) -> Result<InvokeOutcome, RuntimeError> {
        let action = action.into();
        let from = from.or(action.from.as_ref());
        self.core
            .invoke_admitted((actor, app), &action, from, Admission::Approved)
    }

    /// [`Runtime::invoke_admitted_through`] of a call the person made themselves with a press
    /// the dispatch attested on the system's own surfaces (a palette's row, a menu's item, a
    /// shortcut's key): their act, as a press in the app's window is. What its own code goes on
    /// to call runs as theirs, though what leaves the system, and what a rule asks them first
    /// about, still waits for their yes.
    ///
    /// # Errors
    ///
    /// As [`Runtime::invoke_action`].
    pub fn invoke_pressed_through(
        &self,
        actor: &Actor,
        app: Option<crate::Through<'_>>,
        action: impl Into<ActionRef>,
        from: Option<&crate::value::ResourceRef>,
    ) -> Result<InvokeOutcome, RuntimeError> {
        let action = action.into();
        let from = from.or(action.from.as_ref());
        self.core.invoke_admitted(
            (actor, app),
            &action,
            from,
            Admission::Pressed { shift: false },
        )
    }

    /// The arguments of an invocation of `action` with those left out (`None`) given their
    /// defaults: each computed now, on the current state, over the arguments before it. What an
    /// invocation records, so that replay never computes a default again.
    ///
    /// # Errors
    ///
    /// An unknown action, an argument left out that has no default, or a default that traps.
    pub fn complete_args(
        &self,
        action: &str,
        given: Vec<Option<Value>>,
    ) -> Result<Vec<Value>, RuntimeError> {
        self.core.complete_args(action, given)
    }

    /// Fills the parameters `given` leaves out of `action` from `text`, the one line a person
    /// typed for it: the entry parameter with the words nothing else took, and the parameters
    /// their types read (a day, a moment, a person, a record). The words name a parameter over
    /// the value the call gave it; that value stands where they say nothing.
    /// [`crate::Runtime::complete_args`] then defaults the rest. Returns the arguments as the
    /// call carries them — as long as the action's parameters, what the call left out
    /// [`None`] — and `None` when the line names nothing, as an entry's text that is only
    /// space and what other parameters take makes no item.
    pub fn fill_entry(
        &self,
        action: &str,
        given: Vec<Option<Value>>,
        text: &str,
    ) -> Result<Option<Vec<Option<Value>>>, RuntimeError> {
        self.core
            .entry_fill_given(action, given, text)
            .map_err(|fail| match fail {
                crate::engine::HostFail::Trap(message) => RuntimeError::Package(message),
                // Filling arguments reads the text and the workspace, never asks a question.
                crate::engine::HostFail::Suspend => {
                    RuntimeError::Package("reading what was typed asked for a decision".to_owned())
                }
            })
    }

    /// The default of the parameter `at` of `action`, computed now over the arguments before
    /// it: what its form starts filled in with. `None` when it has none.
    pub fn default_argument(
        &self,
        action: &str,
        at: usize,
        before: &[Value],
    ) -> Result<Option<Value>, RuntimeError> {
        self.core.default_argument(action, at, before)
    }

    /// The workspace's policy as the host gave it last: each member it names with their role,
    /// in the order the host gave them ([`Self::set_member_policy`]).
    #[must_use]
    pub fn member_policy(&self) -> Vec<crate::members::Member> {
        self.core.members.borrow().policy().to_vec()
    }

    /// The workspace's members now: whom its members' resource names, with the roles its
    /// policy gives them ([`Self::set_member_policy`]).
    #[must_use]
    pub fn members(&self) -> Vec<crate::members::Member> {
        self.core.member_list()
    }

    /// When `text` says something is due ("tomorrow 9"), read now in the person's zone.
    #[must_use]
    pub fn dated(&self, text: &str) -> tilolang::natural::Dated {
        let now = tilolang::calendar::instant(&self.core.clock_now()).unwrap_or(0);
        let offset = self.core.zone.borrow().as_ref().map_or(0, |zone| zone());
        tilolang::natural::dated(text, now, offset)
    }

    /// End the run `run`, which waits on a call nobody can answer any more (a host that restarted
    /// over a store that still holds it): what it wrote is taken back, and `reason` is its last
    /// journaled step ([`crate::exec::Core::abandon_run`]).
    ///
    /// # Errors
    ///
    /// `NotPending` when the run waits on nothing; `NotFound` when no run is; a store failure.
    pub fn abandon_run(
        &self,
        run: &RunId,
        reason: &str,
    ) -> Result<Option<(u64, String)>, RuntimeError> {
        self.core.abandon_run(run, reason)
    }

    /// Record that the run `run` is the invocation `request` (its own id `invocation`) the host
    /// serves ([`crate::exec::Core::serving`]).
    ///
    /// # Errors
    ///
    /// `NotFound` when no run is; a store failure.
    pub fn serving(&self, run: &RunId, request: u64, invocation: &str) -> Result<(), RuntimeError> {
        self.core.serving(run, request, invocation)
    }

    /// Answer the call the run `run` waits on ([`crate::exec::Core::answer_call`]): what it came
    /// to, or a refusal, which ends the run and takes back what it wrote.
    ///
    /// # Errors
    ///
    /// `NotPending` when the run waits on no call; `Denied` when the answer refuses the run;
    /// otherwise as running it on.
    pub fn answer_call(
        &self,
        run: &RunId,
        answer: crate::delegate::Invoked,
    ) -> Result<crate::run::RunOutcome, RuntimeError> {
        self.core.answer_call(run, answer)
    }

    /// Run on the run `run`, which waits for the job it named to end (`engine.wait`), now that
    /// it has ([`Self::job_has_ended`]): the wait reads the job's last record.
    ///
    /// # Errors
    ///
    /// `NotPending` when the run waits on no job; otherwise as running it on.
    pub fn job_ended(&self, run: &RunId) -> Result<crate::run::RunOutcome, RuntimeError> {
        self.core.job_ended(run)
    }

    /// Say that the call `call`, which a view waits on to run what follows it (a `then`),
    /// ended, `done` or not: what a host that answered a person's ask says of the call it ran.
    /// Returns whether a view was awaiting `call`.
    pub fn call_ended(&self, call: &str, done: bool) -> bool {
        self.core.call_ended(call, done)
    }

    /// Whether any view awaits the end of `call` to run what follows it (`a.then(b)`).
    #[must_use]
    pub fn awaits_call(&self, call: &str) -> bool {
        self.core.awaits_call(call)
    }

    /// Open a view for `actor`, in the window of its first resource argument.
    pub fn open_view(
        &self,
        actor: &Actor,
        view: &str,
        args: Vec<Value>,
    ) -> Result<ViewInstance, RuntimeError> {
        let target = self.core.view_target(view)?;
        let window = crate::view_instance::default_window(&target, &args);
        ViewInstance::open(Rc::clone(&self.core), (actor.clone(), window), target, args)
    }

    /// Open a view for `actor` in the window `window`: the state it declares is how their
    /// window shows the resource and where they are in it, that person's own, so another person
    /// looking at the same window is not moved by it.
    pub fn open_window(
        &self,
        actor: &Actor,
        window: &str,
        view: &str,
        args: Vec<Value>,
    ) -> Result<ViewInstance, RuntimeError> {
        let target = self.core.view_target(view)?;
        ViewInstance::open(
            Rc::clone(&self.core),
            (actor.clone(), window.to_owned()),
            target,
            args,
        )
    }

    /// The view `view` of the resource type `ty`: its id when that is what it is, or the name
    /// its package declares it by.
    fn view_of_type(&self, ty: &str, view: &str) -> Result<String, RuntimeError> {
        let registry = self.core.registry.borrow();
        if registry.view_package(view).is_some() {
            return Ok(view.to_owned());
        }
        registry
            .type_info(ty)
            .and_then(|(package, _)| {
                package
                    .meta
                    .views
                    .iter()
                    .find(|declared| declared.name == view || declared.id == view)
                    .map(|declared| declared.id.clone())
            })
            .ok_or_else(|| RuntimeError::NotFound(format!("view {view}")))
    }

    /// The `opened action` of the resource type `ty` (an id), by its id: what opening one of its
    /// resources runs, as the person who opens it. `None` for a type that declares none.
    pub fn opened_action(&self, ty: &str) -> Option<String> {
        let registry = self.core.registry.borrow();
        let (pkg, info) = registry.type_info(ty)?;
        pkg.meta.opened_of(&info.id).map(|action| action.id.clone())
    }

    /// Whether the existing resource's opening action is allowed now, without
    /// running the action or asking for consent again during a handover.
    #[must_use]
    pub fn allows_opening(&self, actor: &Actor, target: &ResourceRef) -> bool {
        self.opened_action(&target.ty)
            .is_some_and(|action| self.core.allows_opening(actor, &action, target))
    }

    /// The `closed action` of the resource type `ty` (an id), by its id: what closing a window of
    /// one of its resources runs, as the person whose window it was. `None` for a type that
    /// declares none.
    pub fn closed_action(&self, ty: &str) -> Option<String> {
        let registry = self.core.registry.borrow();
        let (pkg, info) = registry.type_info(ty)?;
        pkg.meta.closed_of(&info.id).map(|action| action.id.clone())
    }

    /// The view a window of the resource type `ty` (an id) shows by default.
    pub fn default_view(&self, ty: &str) -> Option<String> {
        self.core.registry.borrow().default_view(ty)
    }

    /// Whether `place` (a place's name or id) is one a window of the resource type `ty` (an id)
    /// can be opened at: one its default view declares with `on show`.
    #[must_use]
    pub fn has_place(&self, ty: &str, place: &str) -> bool {
        let registry = self.core.registry.borrow();
        registry.type_info(ty).is_some_and(|(package, info)| {
            package
                .meta
                .places_of(&info.id)
                .iter()
                .any(|declared| declared.name == place || declared.id == place)
        })
    }

    /// The metadata of every package this runtime loaded, the apps whose code it does not run
    /// among them ([`Self::load_foreign`]): what a window reads of a reading's roots and types
    /// where the app that publishes them is not this one.
    #[must_use]
    pub fn metas(&self) -> Vec<Meta> {
        self.core
            .registry
            .borrow()
            .packages()
            .iter()
            .map(|package| package.meta.clone())
            .collect()
    }

    /// Whether `invoker` may write a field of a resource of `app` directly, as a control's edit
    /// or an agent's field edit does: the authority's answer to the edit, decided as the app's
    /// own code writing it, the same answer a window's edit gets. `false` for an app this
    /// runtime does not run.
    #[must_use]
    pub fn may_edit(&self, invoker: &Actor, app: &str) -> bool {
        let Some(package) = self.core.registry.borrow().running_package_of(app) else {
            return false;
        };
        let info = crate::authority::ActionInfo {
            action: "$edit".into(),
            app: crate::ids::AppId::from(app),
            class: crate::meta::EffectClass::Undoable,
            own: true,
            module: package.hash.clone(),
            target: None,
            admitted: false,
            contract: crate::authority::Contract::default(),
        };
        let decided =
            self.core
                .authority
                .decide(invoker, std::slice::from_ref(&package.hash), &info);
        !matches!(decided, crate::authority::Decision::Deny)
    }

    /// The metadata of the package of `app` this runtime loaded, as [`Self::metas`] lists it.
    #[must_use]
    pub fn meta_of(&self, app: &str) -> Option<Meta> {
        let registry = self.core.registry.borrow();
        let packages = registry.packages();
        let package = packages.iter().find(|package| package.meta.app == app)?;
        Some(package.meta.clone())
    }

    /// The descriptions of the apps this runtime does not run ([`Self::load_foreign`]), each
    /// without code: what a host opened over another store describes again, so a package that
    /// reads their roots (a scenario's `workspace.members`) reads there as here.
    #[must_use]
    pub fn descriptions(&self) -> Vec<Meta> {
        self.core
            .registry
            .borrow()
            .packages()
            .iter()
            .filter(|package| package.foreign && !package.code)
            .map(|package| package.meta.clone())
            .collect()
    }

    /// The name of the type `ty` (an id), as its package declares it (`Label`), for a surface
    /// that says what a resource is. `None` for a type this runtime holds no package of.
    pub fn type_name(&self, ty: &str) -> Option<String> {
        self.core
            .registry
            .borrow()
            .type_info(ty)
            .map(|(_, info)| info.name.clone())
    }

    /// The fields of the type `ty` (an id), as a page of one of its resources lists them: each
    /// field's name and its type in the language's words (`Date`, `Collection<Note>`). Empty for
    /// a type this runtime holds no package of.
    pub fn fields_of(&self, ty: &str) -> Vec<(String, String)> {
        self.core
            .registry
            .borrow()
            .type_info(ty)
            .map(|(_, info)| {
                info.fields
                    .iter()
                    .map(|field| (field.name.clone(), field.ty.to_string()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// How `value`, a value of the field type `ty` (as the metadata writes it), reads to a
    /// person: a day or a moment in their formats, a resource by its title, an option holding
    /// nothing as nothing.
    pub fn shown_value(&self, value: &Value, ty: &str) -> String {
        self.core.show_typed_for_a_person(value, ty)
    }

    /// Open the window of `resource` for `actor` (what `open(r)` asks for): through
    /// `view`, or the default view of its type.
    ///
    /// # Errors
    ///
    /// `NotFound` when the type has no default view and none is given; otherwise as
    /// [`Runtime::open_window`].
    pub fn open_resource(
        &self,
        actor: &Actor,
        resource: &ResourceRef,
        view: Option<&str>,
    ) -> Result<ViewInstance, RuntimeError> {
        // A record that says who reads it opens for them alone.
        if !self.core.readers_admit(actor, resource) {
            return Err(RuntimeError::Denied(format!(
                "{} is not yours to read",
                resource.id_string()
            )));
        }
        let view = match view {
            Some(v) => self.view_of_type(&resource.ty, v)?,
            None => self.default_view(&resource.ty).ok_or_else(|| {
                RuntimeError::NotFound(format!("a default view for type {}", resource.ty))
            })?,
        };
        self.open_window(
            actor,
            &resource.id_string(),
            &view,
            vec![Value::resource(resource)],
        )
    }

    /// What an agent sees of a value ([`crate::project`]).
    pub fn project(&self, value: &Value) -> Json {
        project(&self.core, value, ProjectOptions::default())
    }

    /// As [`Runtime::project`] with explicit limits.
    pub fn project_with(&self, value: &Value, opts: ProjectOptions) -> Json {
        project(&self.core, value, opts)
    }

    /// Why the action `action` cannot run on the resource `target` now, as the requirements its
    /// target alone decides say: the first that does not hold, in `viewer`'s words. `None` while
    /// it can run, and for an action whose app keeps no requirement the target decides.
    pub fn refusal(
        &self,
        action: &str,
        target: &ResourceRef,
        viewer: &Actor,
    ) -> Result<Option<String>, RuntimeError> {
        let target = crate::value::RefValue {
            target: Rc::new(target.clone()),
            author: None,
        };
        self.core
            .refusal(action, &target, viewer)
            .map_err(|error| match error {
                crate::engine::HostFail::Trap(message) => RuntimeError::Package(message),
                crate::engine::HostFail::Suspend => {
                    RuntimeError::Package("a guard waited on a decision".into())
                }
            })
    }

    /// As [`Runtime::refusal`], with what reading the requirement read: the fields it read, each
    /// once, and whether it read more than the workspace holds (the clock, the window's space,
    /// the person's view state), which no change in the workspace moves. `holds_connection` says
    /// the host verified `viewer` is the program its daemon launched for the person who holds the
    /// action's app's connection ([`crate::Through::holds_connection`]): what
    /// `invoker.holds_connection()` reads in the requirement.
    pub fn refusal_reading(
        &self,
        action: &str,
        target: &ResourceRef,
        viewer: &Actor,
        holds_connection: bool,
    ) -> Result<(Option<String>, Reading), RuntimeError> {
        let target = crate::value::RefValue {
            target: Rc::new(target.clone()),
            author: None,
        };
        self.core
            .refusal_reading(action, &target, viewer, holds_connection)
            .map_err(|error| match error {
                crate::engine::HostFail::Trap(message) => RuntimeError::Package(message),
                crate::engine::HostFail::Suspend => {
                    RuntimeError::Package("a guard waited on a decision".into())
                }
            })
    }

    /// As [`Runtime::refusal`], with what a view's offer of the action reads: whether the action
    /// can apply to `target` where it is offered at all, and the first reason it cannot.
    pub fn applies_reading(
        &self,
        action: &str,
        target: &ResourceRef,
        viewer: &Actor,
    ) -> Result<(Option<String>, Reading), RuntimeError> {
        let target = crate::value::RefValue {
            target: Rc::new(target.clone()),
            author: None,
        };
        self.core
            .applies_reading(action, &target, viewer)
            .map_err(|error| match error {
                crate::engine::HostFail::Trap(message) => RuntimeError::Package(message),
                crate::engine::HostFail::Suspend => {
                    RuntimeError::Package("an applies condition waited on a decision".into())
                }
            })
    }

    /// What the action `action` shows offered on `target` now: the label, icon and toggled
    /// state its presentation gives it, with what reading them read. `None` for an action whose
    /// app presents nothing of it there.
    ///
    /// # Errors
    ///
    /// A message when the presentation cannot be read.
    pub fn presentation_reading(
        &self,
        action: &str,
        target: &ResourceRef,
        viewer: &Actor,
    ) -> Result<(Option<Presentation>, Reading), RuntimeError> {
        let target = crate::value::RefValue {
            target: Rc::new(target.clone()),
            author: None,
        };
        self.core
            .presentation_reading(action, &target, viewer)
            .map_err(|error| match error {
                crate::engine::HostFail::Trap(message) => RuntimeError::Package(message),
                crate::engine::HostFail::Suspend => {
                    RuntimeError::Package("a presentation waited on a decision".into())
                }
            })
    }

    /// Signatures of every loaded app, for discovery ([`catalogue`](mod@crate::catalogue)).
    /// The standard library is loaded beside them and is no app: what it declares is the code
    /// an app calls, never something a program names an app for.
    pub fn catalogue(&self) -> Vec<Signature> {
        let pkgs = self.core.registry.borrow().packages();
        let metas: Vec<&Meta> = pkgs
            .iter()
            .filter(|p| !p.library)
            .map(|p| &p.meta)
            .collect();
        catalogue(&metas)
    }

    /// Where `web.get` and `web.post` reach: the network of the device whose code makes the
    /// request, which runs each request once, and whose journal entry a replay answers from.
    pub fn set_web(&self, transport: impl crate::web::WebTransport + 'static) {
        *self.core.web.borrow_mut() = Some(Box::new(transport));
    }

    /// Run every package's code here as `app`'s, the app whose process this is: the code of an
    /// app it uses runs inside its sandbox and reaches only the hosts `app` declares, never the
    /// ones the used app's own package does.
    pub fn set_process_app(&self, app: &str) {
        *self.core.process_app.borrow_mut() = Some(app.to_owned());
    }

    /// Where `page.call` reaches: the page the app's window shows. Each call is journaled as
    /// the run makes it, so a run that replays asks the page no second time.
    pub fn set_page(&self, host: impl crate::page::PageHost + 'static) {
        *self.core.page.borrow_mut() = Some(Box::new(host));
    }

    /// The device's files ([`crate::blob`]): the content store a chosen file's bytes are kept
    /// in, what it holds, and the chooser a person picks with. Until it is set, the runtime
    /// holds no files: a chooser offers nothing and `.text()` says the content is not here.
    pub fn set_blobs(&self, host: impl crate::blob::BlobHost + 'static) {
        *self.core.blobs.borrow_mut() = Some(Box::new(host));
    }

    /// The person's clipboard ([`crate::clipboard`]): what a copy offers the device, and what a
    /// paste reads off it. Until it is set, nothing copies and nothing pastes.
    pub fn set_clipboard(&self, host: impl crate::clipboard::ClipboardHost + 'static) {
        *self.core.clipboard.borrow_mut() = Some(Box::new(host));
    }
    /// The families text is set in on this device ([`crate::fonts`]): what a reading face's
    /// picker offers.
    pub fn set_fonts(&self, host: impl crate::fonts::FontHost + 'static) {
        *self.core.fonts.borrow_mut() = Some(Box::new(host));
    }

    /// The host a notice is raised to: the desktop's notifications show it, a test's record
    /// keeps it. The notice is the record the run wrote either way; a host hears each once.
    pub fn set_notices(&self, host: impl crate::notify::Notices + 'static) {
        *self.core.notices.borrow_mut() = Some(Box::new(host));
    }

    /// Say `said` in the app's window as its code would (`notice(...)`): what the host tells the
    /// person of a run it made for the app with nobody's window to say it, such as a trigger the
    /// workspace refused.
    pub fn say(&self, said: crate::notice::Said) {
        self.core.said.borrow_mut().push(said);
    }

    /// What the code said in passing (`notice(...)`) since last asked, for the window the actions
    /// ran from to show in its bar, oldest first.
    pub fn take_said(&self) -> Vec<crate::notice::Said> {
        std::mem::take(&mut *self.core.said.borrow_mut())
    }

    /// The device's PDF engine ([`crate::pdf`]): what `pdf.*` asks of a PDF's bytes. Until it is
    /// set, every call says this device reads no PDFs.
    pub fn set_pdf(&self, host: impl crate::pdf::PdfHost + 'static) {
        *self.core.pdf.borrow_mut() = Box::new(host);
    }

    /// The device's drawing engine ([`crate::canvas`]): what `canvas.*` asks of an artwork's
    /// records. Until it is set, every call says this device cannot draw.
    pub fn set_canvas(&self, host: impl crate::canvas::CanvasHost + 'static) {
        *self.core.canvas.borrow_mut() = Box::new(host);
    }

    /// The device's own folders ([`crate::files`]): what `File.list`, `File.stat`, `File.read`,
    /// `File.watch` and `File.open` reach, within the paths the app was granted. Until it is set,
    /// an app holds no device files and each call says so.
    pub fn set_device_files(&self, host: impl crate::files::FilesHost + 'static) {
        *self.core.files.borrow_mut() = Some(Box::new(host));
    }

    /// The device's engine work ([`crate::host_work`]): what an app's `engine.call`,
    /// `engine.start`, `engine.job` and `engine.cancel` ask it. Until a host is set, every
    /// ask answers with a refusal naming that the device does no such work.
    pub fn set_engine(&self, host: impl crate::host_work::EngineHost + 'static) {
        *self.core.engine_work.borrow_mut() = Some(Box::new(host));
    }

    /// Where the vault answers the code of this moment ([`crate::host_work::VaultHost`]): what
    /// `vault.code` asks. Until a host is set, a code reads as none.
    pub fn set_vault(&self, host: impl crate::host_work::VaultHost + 'static) {
        *self.core.vault.borrow_mut() = Some(Box::new(host));
    }

    /// The job `path` as the device that holds it records it now (its record's JSON, as
    /// `devices/<device>/jobs/<job>` reads): what a view's `engine.job(path)` shows, which runs
    /// again when it moves.
    pub fn set_job(&self, path: &str, record: &serde_json::Value) {
        self.core
            .jobs_read
            .borrow_mut()
            .insert(path.to_owned(), record.clone());
        let key = crate::host_work::job_key(path);
        let value = Value::some(crate::host_work::job_value(record));
        let mut states = self.core.view_states.borrow_mut();
        if states.get(&key) != Some(&value) {
            states.set(key, value);
        }
    }

    /// Whether the job `path` has ended, as this device's engine reads its record now: what a run
    /// waiting on it (`engine.wait`) goes on once it has ([`Self::job_ended`]). A job no engine
    /// here knows of has ended too: the wait says so when the run goes on.
    #[must_use]
    pub fn job_has_ended(&self, path: &str) -> bool {
        self.job_record(path).is_some_and(|record| {
            record
                .get("state")
                .and_then(serde_json::Value::as_str)
                .is_none_or(|state| !matches!(state, "queued" | "running"))
        })
    }

    /// The record of the job `path` as this device's engine holds it now; `None` with no engine,
    /// or for a job it holds no record of.
    #[must_use]
    pub fn job_record(&self, path: &str) -> Option<serde_json::Value> {
        self.core.job_record(path)
    }

    /// Stop the job `path`: what stopping the invocation a run waiting on it serves does. A job
    /// whose work is the app's own action stops here, after the batch it runs now; any other is
    /// the device's engine's to stop. Whether it was stopped.
    pub fn cancel_job(&self, path: &str) -> bool {
        if self.cancel_step_job(path) {
            return true;
        }
        self.core
            .engine_work
            .borrow()
            .as_ref()
            .is_some_and(|host| host.cancel(path))
    }

    /// The jobs views read (`engine.job`) since the last take, which the host follows from now
    /// on, handing each move to [`Self::set_job`] until the job ends.
    pub fn take_wanted_jobs(&self) -> Vec<String> {
        let wanted = std::mem::take(&mut *self.core.jobs_wanted.borrow_mut());
        self.core
            .jobs_followed
            .borrow_mut()
            .extend(wanted.iter().cloned());
        wanted.into_iter().collect()
    }

    /// What a job's `done:` or `progress:` runs, now that it moved: the action `handler` names
    /// (as [`crate::host_work::JobHandlers`] carries it), handed the job as `record` says it
    /// stands. The host invokes it as a call of the person who started the job.
    ///
    /// # Errors
    ///
    /// The handler or the record is not one a start wrote.
    pub fn job_call(
        &self,
        handler: &serde_json::Value,
        record: &serde_json::Value,
    ) -> Result<crate::value::ActionRef, String> {
        crate::value::job_handler_call(handler, &crate::host_work::job_value(record))
    }

    /// The app's held connections ([`crate::host_work::HeldHost`]): what `connection.open`,
    /// `connection.send` and `connection.close` ask. From now on every word a connection says is
    /// kept where a view reads it (`connection.said`), and the window is woken for it. Until a
    /// host is set, every open is refused, saying the device holds no connection for the app.
    pub fn set_held(&self, host: impl crate::host_work::HeldHost + 'static) {
        host.follow(std::sync::Arc::clone(&self.core.live_frames)
            as std::sync::Arc<dyn tilolang_engine::Push>);
        *self.core.held_work.borrow_mut() = Some(Box::new(host));
    }

    /// The newest frame of the stream `slot` a device's engine ran (`engine.stream`): what a
    /// window that shows `tilo-live://<slot>` paints.
    #[must_use]
    pub fn frame(&self, slot: &str) -> Option<tilolang_engine::Frame> {
        self.core.live_frames.get(slot)
    }

    /// Wake `wake` whenever a stream's frame arrives: the window showing the streams.
    pub fn set_frame_wake(&self, wake: crate::host_work::Wake) {
        self.core.live_frames.wake_with(wake);
    }

    /// Where `model_call` goes.
    pub fn set_model_host(&self, host: impl ModelHost + 'static) {
        *self.core.models.borrow_mut() = Some(Box::new(host));
    }

    /// How views show an actor's name. Until it is set, nobody is named: `name()` answers none,
    /// and a view words the unnamed case itself.
    pub fn set_name_host(&self, host: impl crate::core::NameHost + 'static) {
        *self.core.names.borrow_mut() = Some(Box::new(host));
    }

    /// How a day or a time of day reads in a sentence (a row's line, a notice) rather than in a
    /// view node. Until it is set, its stored text.
    pub fn set_shown_host(&self, host: impl crate::core::ShownHost + 'static) {
        *self.core.shown.borrow_mut() = Some(Box::new(host));
    }

    /// How a day or a time of day reads in a sentence, from a plain function a caller already
    /// has: `read` answers a day or a time of day (`kind` is `date` or `time`, `value` its stored
    /// text) in the person's formats, so a caller with the toolkit's formats says them without
    /// naming a trait here.
    pub fn set_shown_by(&self, read: impl Fn(&str, &str) -> String + 'static) {
        *self.core.shown_by.borrow_mut() = Some(Box::new(read));
    }

    /// How a day or a time of day named in a sentence reads (`"{d}"`): a day as `Jun 29`, or
    /// `Jun 29, 2025` another year, a moment as `Jun 29, 6:00 PM`, in the person's formats.
    /// `read` answers a day or a time of day (`kind` is `date` or `time`, `value` its stored
    /// text). Until it is set, the stored text.
    pub fn set_sentence_by(&self, read: impl Fn(&str, &str) -> String + 'static) {
        *self.core.sentence_by.borrow_mut() = Some(Box::new(read));
    }

    /// How a byte count reads as a size (`std.size`), from a plain function a caller already has:
    /// `read` answers `(bytes, units)` in the person's formats. A host that knows the person's
    /// formats but runs no [`crate::core::ShownHost`] says a size by it. Until it is set, the
    /// host's [`crate::core::ShownHost`], then the source formats.
    pub fn set_size_by(&self, read: impl Fn(u64, tilo_formats::Units) -> String + 'static) {
        *self.core.size_by.borrow_mut() = Some(Box::new(read));
    }

    /// How two byte counts of one thing read as sizes (`std.size_of`), from a plain function a
    /// caller already has: `read` answers `(part, whole, units)` in the person's formats and
    /// words. A host that knows the person's formats but runs no [`crate::core::ShownHost`] says
    /// it by this. Until it is set, the host's [`crate::core::ShownHost`], then the source words.
    pub fn set_size_of_by(&self, read: impl Fn(u64, u64, tilo_formats::Units) -> String + 'static) {
        *self.core.size_of_by.borrow_mut() = Some(Box::new(read));
    }

    /// What `now` reads: the current time as ISO-8601 UTC text, `YYYY-MM-DDTHH:MM:SSZ`. The
    /// runtime reads it once per outermost invocation, so the actions one invocation runs see
    /// one time. Until it is set, `now` is `1970-01-01T00:00:00Z`.
    pub fn set_clock(&self, clock: impl Fn() -> String + 'static) {
        *self.core.clock.borrow_mut() = Some(Box::new(clock));
    }

    /// How many seconds the person's clock is ahead of UTC: the zone `dated` reads "tomorrow
    /// 9am" in. Until it is set, UTC.
    pub fn set_zone(&self, zone: impl Fn() -> i64 + 'static) {
        *self.core.zone.borrow_mut() = Some(Box::new(zone));
    }

    /// The person's zone as its IANA name (`Europe/Berlin`): a repeating item keeps its wall time
    /// of day across a change of clocks in it, and a day begins there first. Until it is set, a
    /// day and a moment are read by [`Runtime::set_zone`]'s offset, and an occurrence keeps the
    /// time of day that offset gives it.
    pub fn set_zone_name(&self, zone: impl Fn() -> Option<String> + 'static) {
        *self.core.zone_name.borrow_mut() = Some(Box::new(zone));
    }

    /// The day the person's region starts its week on, as days from Monday (`0`): the day a
    /// day's `start_of_week` goes back to. Monday until it is set.
    pub fn set_week_start(&self, start: impl Fn() -> i64 + 'static) {
        *self.core.week_start.borrow_mut() = Some(Box::new(start));
    }

    /// Where the words packages and the platform show come from, in the reader's language
    /// (`phrase(id, ...)`, a declaration's label and noun). It takes every package's catalogues
    /// loaded so far, and those loaded after: the window's own package's as the word `Words::add`
    /// takes them, a package's it uses as `Words::add_used` does. Until it is set, the source
    /// words stand.
    pub fn set_words(&self, words: impl crate::words::Words + 'static) {
        for (role, catalogues) in self.core.catalogues.borrow().iter() {
            role.hand(&words, catalogues);
        }
        *self.core.words.borrow_mut() = Box::new(words);
    }

    /// Where the words packages and the platform show come from now, in the reader's language:
    /// what a published label, description or noun reads through
    /// ([`crate::words::Words::word`]).
    #[must_use]
    pub fn words(&self) -> std::cell::Ref<'_, dyn crate::words::Words> {
        std::cell::Ref::map(self.core.words.borrow(), |words| &**words)
    }

    /// Takes in the catalogues the module `wasm` carries, as `role` says which package of the
    /// window they belong to.
    fn add_catalogues(&self, wasm: &[u8], role: crate::words::WordsRole) {
        let catalogues = tilolang::meta::locales_from_wasm(wasm);
        if catalogues.is_empty() {
            return;
        }
        role.hand(&**self.core.words.borrow(), &catalogues);
        if let Some((_, source)) = catalogues
            .iter()
            .find(|(locale, _)| locale == tilolang::messages::SOURCE_LOCALE)
        {
            self.core
                .source_words
                .borrow_mut()
                .extend(tilolang::messages::one_line_words(source));
        }
        self.core.catalogues.borrow_mut().push((role, catalogues));
    }

    /// What a reference to a resource the person cannot read says, in their language: the
    /// chip's wording (`tilo_reference::embed::UNSHARED`).
    #[must_use]
    pub fn unshared(&self) -> String {
        self.core.unshared()
    }

    /// The lenses on the resource `resource` (its id) now, as presence reports them: who,
    /// whether it is the person looking, and whether they are composing a message in it. What
    /// `lenses(r)` reads; a view that read the lenses on it runs again when they move.
    pub fn set_lenses(&self, resource: &str, lenses: &[(Actor, bool, bool)]) {
        let key = crate::platform::lens_key(resource);
        let value = Value::List(
            lenses
                .iter()
                .map(|(who, mine, composing)| {
                    Value::Tuple(vec![
                        Value::Actor(who.clone()),
                        Value::Bool(*composing),
                        Value::Bool(*mine),
                    ])
                })
                .collect(),
        );
        let mut states = self.core.view_states.borrow_mut();
        if states.get(&key) != Some(&value) {
            states.set(key, value);
        }
    }

    /// Where each member is in the document of the resource `resource` (its id) now, as their
    /// app declared it with `presence`: the member, their point and what they selected, in the
    /// document's own units. What `spots(r)` reads; a view that read it runs again when one
    /// moves.
    pub fn set_spots(&self, resource: &str, spots: &[(Actor, [f64; 6])]) {
        let key = crate::platform::spot_key(resource);
        let value = Value::List(
            spots
                .iter()
                .map(|(who, at)| {
                    Value::Tuple(vec![
                        Value::Actor(who.clone()),
                        Value::Float(at[0]),
                        Value::Float(at[1]),
                        Value::Float(at[2]),
                        Value::Float(at[3]),
                        Value::Float(at[4]),
                        Value::Float(at[5]),
                    ])
                })
                .collect(),
        );
        let mut states = self.core.view_states.borrow_mut();
        if states.get(&key) != Some(&value) {
            states.set(key, value);
        }
    }

    /// Who is in the system's call held on the resource whose own id is `place` (an item's id,
    /// or a document's for a resource that is no item; [`crate::platform::call_place`]), as the
    /// call service last said: what `call_members(r)` reads. A view that read it runs again when
    /// someone joins, leaves, talks or mutes.
    /// Whether a view read who is in a call: the host follows the system's calls from then on.
    #[must_use]
    pub fn reads_calls(&self) -> bool {
        self.core.calls_read.get()
    }

    /// The microphones the system's call held on the resource whose own id is `place` can send,
    /// as the call service last said: what `call_inputs(r)` reads, and which one it sends from.
    pub fn set_call_inputs(&self, place: &str, inputs: &[CallInput]) {
        let key = crate::platform::call_inputs_key(place);
        let value = Value::List(
            inputs
                .iter()
                .map(|input| {
                    Value::Tuple(vec![
                        Value::Text(input.id.clone()),
                        Value::Text(input.label.clone()),
                        Value::Bool(input.current),
                        Value::Bool(input.camera),
                    ])
                })
                .collect(),
        );
        let mut states = self.core.view_states.borrow_mut();
        if states.get(&key) != Some(&value) {
            states.set(key, value);
        }
    }

    pub fn set_call(&self, place: &str, members: &[CallMember]) {
        let key = crate::platform::call_key(place);
        let value = Value::List(
            members
                .iter()
                .map(|m| {
                    Value::Tuple(vec![
                        Value::Actor(m.who.clone()),
                        Value::Bool(m.mine),
                        Value::Bool(m.speaking),
                        Value::Bool(m.muted),
                        Value::Bool(m.deafened),
                        Value::Bool(m.camera),
                        Value::Bool(m.screen),
                        Value::Int(i64::from(m.volume)),
                        Value::Text(
                            m.bridged
                                .as_ref()
                                .map(|b| b.service.clone())
                                .unwrap_or_default(),
                        ),
                        Value::Text(
                            m.bridged
                                .as_ref()
                                .map(|b| b.name.clone())
                                .unwrap_or_default(),
                        ),
                        Value::Text(
                            m.bridged
                                .as_ref()
                                .map(|b| b.avatar.clone())
                                .unwrap_or_default(),
                        ),
                        Value::Bool(m.handed),
                    ])
                })
                .collect(),
        );
        let mut states = self.core.view_states.borrow_mut();
        if states.get(&key) != Some(&value) {
            states.set(key, value);
        }
    }

    /// The invocations views read (`invoked(id)`), by the id they read them by: the host reads
    /// each one's record, and again while it moves.
    #[must_use]
    pub fn invoked_read(&self) -> Vec<String> {
        self.core.invoked_read.borrow().iter().cloned().collect()
    }

    /// A page follows the reads of the rows it just rendered. Older,
    /// offscreen rows must not turn into a growing history query.
    #[must_use]
    pub fn take_invoked_reads(&self, prefix: &str) -> std::collections::BTreeSet<String> {
        self.core
            .invoked_read
            .borrow_mut()
            .extract_if(.., |key| key.starts_with(prefix))
            .collect()
    }

    /// How the invocation views read by `id` stands, as the host last read its record: what
    /// `invoked(id)` reads. `None` for one whose record names nothing. A view that read it runs
    /// again when it moves.
    pub fn set_invoked(&self, id: &str, invoked: Option<&Invoked>) {
        let key = crate::platform::invoked_key(id);
        let value = invoked
            .and_then(|i| {
                let record = ResourceRef::parse_id(
                    &format!("{}/{}", i.workspace, i.id),
                    tilolang::INVOCATION_TYPE.to_owned(),
                )?;
                Some(Value::Tuple(vec![
                    Value::resource(&record),
                    Value::Text(i.state.clone()),
                    Value::Text(i.action.clone()),
                    Value::Text(i.title.clone()),
                    Value::Text(i.summary.clone()),
                    Value::Text(i.failure.clone()),
                    Value::List(i.calls.iter().cloned().map(Value::Text).collect()),
                    Value::Text(i.provider.clone()),
                    Value::Text(i.model.clone()),
                    Value::Float(i.cost),
                    Value::List(
                        i.made
                            .iter()
                            .map(|address| Value::resource(&ResourceRef::published(address)))
                            .collect(),
                    ),
                    Value::Int(i.duration_ms),
                    Value::Text(i.output.clone()),
                    Value::Int(i64::try_from(i.changes).unwrap_or(i64::MAX)),
                    Value::Int(i64::try_from(i.undone).unwrap_or(i64::MAX)),
                    Value::Bool(i.undoable),
                    Value::Int(i.tokens),
                    Value::Int(i.input_tokens),
                    Value::Int(i.output_tokens),
                    Value::Int(i.started_ms),
                ]))
            })
            .map_or_else(Value::none, Value::some);
        let mut states = self.core.view_states.borrow_mut();
        if states.get(&key) != Some(&value) {
            states.set(key, value);
        }
    }

    /// The lines the person ran from the resource whose own id is `place` (an item's id, or a
    /// document's), oldest first, as the host last said: what `lines_run(r)` reads.
    pub fn set_lines(&self, place: &str, lines: &[LineRun]) {
        let key = crate::platform::lines_key(place);
        let value = Value::List(
            lines
                .iter()
                .map(|l| {
                    Value::Tuple(vec![
                        Value::Text(l.line.clone()),
                        Value::Bool(l.running),
                        Value::Text(l.said.clone()),
                        Value::Bool(l.failed),
                    ])
                })
                .collect(),
        );
        let mut states = self.core.view_states.borrow_mut();
        if states.get(&key) != Some(&value) {
            states.set(key, value);
        }
    }

    /// `person`'s seen mark of the resource `resource` (its id), as their own record keeps it
    /// ([`crate::seen`]): what `unseen(r)` and the marks the host draws read. A view that read
    /// it runs again when it moves.
    pub fn set_seen(&self, person: &Actor, resource: &str, mark: Option<crate::seen::SeenMark>) {
        let key = crate::seen::seen_key(person, resource);
        let value = mark.map_or_else(Value::none, |mark| {
            Value::some(Value::Tuple(vec![
                Value::Text(mark.change),
                Value::Text(mark.at),
            ]))
        });
        let mut states = self.core.view_states.borrow_mut();
        if states.get(&key) != Some(&value) {
            states.set(key, value);
        }
    }

    /// `person`'s seen mark of `resource`, as this runtime holds it.
    #[must_use]
    pub fn seen(&self, person: &Actor, resource: &str) -> Option<crate::seen::SeenMark> {
        self.core.seen_mark(person, resource)
    }

    /// The versions of `at` that `person` has not seen, oldest first: what `unseen(r)` reads
    /// for them.
    ///
    /// # Errors
    ///
    /// The store could not read the versions of `at`.
    pub fn unseen(&self, person: &Actor, at: &ResourceRef) -> Result<Vec<Version>, StoreError> {
        self.core.unseen_of(person, at)
    }

    /// The members whose reading of `coll` ends at `at`, `person` aside: who has read to that
    /// line (`seen_by(c, m)`), read from each member's mark of `coll`.
    ///
    /// # Errors
    ///
    /// The store could not read the versions of `at`.
    pub fn seen_by(
        &self,
        person: &Actor,
        coll: &ResourceRef,
        at: &ResourceRef,
    ) -> Result<Vec<crate::ids::Actor>, StoreError> {
        Ok(self
            .core
            .seen_by_of(person, coll, at)?
            .iter()
            .map(crate::members::Member::who)
            .collect())
    }

    /// `person` has seen every version of `at` there is now: the mark moves to its newest,
    /// and the host is handed it to keep ([`Self::take_seen`]). Nothing happens while there is
    /// nothing unseen.
    ///
    /// # Errors
    ///
    /// The store could not read the versions of `at`.
    pub fn mark_seen(&self, person: &Actor, at: &ResourceRef) -> Result<bool, StoreError> {
        self.core.mark_seen(person, at)
    }

    /// `person` watched a change of `at` by `by` land, its live mark on screen: what they have
    /// not seen of it is seen when all of it is `by`'s. A change of someone else's made while
    /// they were not looking keeps its marks. Whether the mark moved.
    ///
    /// # Errors
    ///
    /// The store could not read the versions of `at`.
    pub fn seen_live(
        &self,
        person: &Actor,
        at: &ResourceRef,
        by: &Actor,
    ) -> Result<bool, StoreError> {
        let unseen = self.core.unseen_of(person, at)?;
        if unseen.is_empty() || unseen.iter().any(|v| v.who.as_ref() != Some(by)) {
            return Ok(false);
        }
        self.core.mark_seen(person, at)
    }

    /// What a write of `field` of a resource of the type `ty` reads with when it renames the
    /// resource ([`crate::did::renamed`]).
    #[must_use]
    pub fn renamed(&self, ty: &str, field: &str) -> Option<crate::did::Said> {
        crate::did::renamed(&self.core.registry.borrow().type_info(ty)?.1, field)
    }

    /// The arguments of the version `v` that the words its action declares for what it did read,
    /// by name ([`crate::did::did_args`]); none for an action that declares none.
    #[must_use]
    pub fn did_args(&self, v: &crate::store::Version) -> Vec<(String, serde_json::Value)> {
        let registry = self.core.registry.borrow();
        registry
            .action_package(&v.action)
            .and_then(|pkg| {
                let action = pkg.action(&v.action)?;
                Some(crate::did::did_args(&pkg.meta, action, &v.args))
            })
            .unwrap_or_default()
    }

    /// Whether the action `action` (an id) declares words for what it did (`did:`).
    #[must_use]
    pub fn declares_did(&self, action: &str) -> bool {
        let registry = self.core.registry.borrow();
        registry
            .action_package(action)
            .and_then(|pkg| pkg.action(action).map(|meta| meta.did.is_some()))
            .unwrap_or(false)
    }

    /// The fields the version `v` changed, with what `reader` may see of each one's value before
    /// and after it ([`crate::changes::FieldChange`]).
    #[must_use]
    pub fn field_changes(
        &self,
        reader: &Actor,
        v: &crate::store::Version,
    ) -> Vec<crate::changes::FieldChange> {
        self.core.field_changes(reader, v)
    }

    /// The runs `person` reviewed, as their own record keeps them: every version of one is
    /// seen. A view that read what is unseen runs again when they move.
    pub fn set_seen_runs(&self, person: &Actor, runs: &[String]) {
        self.core.set_seen_runs(person, runs);
    }

    /// `person` reviewed the run `run` (its group, *Mark all seen*): every version it made
    /// is seen, in every app, and the host is handed it to keep ([`Self::take_seen`]). Whether
    /// it was not reviewed already.
    pub fn mark_run_seen(&self, person: &Actor, run: &str) -> bool {
        let mut runs = self.core.seen_runs(person);
        if runs.iter().any(|seen| seen == run) {
            return false;
        }
        runs.push(run.to_owned());
        self.core.set_seen_runs(person, &runs);
        self.core
            .seen_writes
            .borrow_mut()
            .push(crate::seen::SeenWrite::Run {
                person: person.clone(),
                run: run.to_owned(),
            });
        true
    }

    /// `person` marked everything they had not seen of `resources` seen, in one move (*Mark
    /// all seen*): each is seen up to its newest version, what it holds read to as well, and
    /// the host is handed it to keep ([`Self::take_seen`]). How many marks it moved; the move
    /// can be taken back with [`Self::undo_seen`].
    ///
    /// # Errors
    ///
    /// The store could not read the versions of one of them.
    pub fn mark_all_seen(&self, person: &Actor, resources: &[String]) -> Result<usize, StoreError> {
        self.core.mark_all_seen(person, resources)
    }

    /// Give back what the last catch-up in this runtime took away: every mark it moved, as it
    /// was, and the host is handed it to keep. Whether there was one to take back.
    pub fn undo_seen(&self, person: &Actor) -> bool {
        self.core.undo_seen(person)
    }

    /// The seen marks set here since last asked, for the host to keep in the person's own
    /// record.
    pub fn take_seen(&self) -> Vec<crate::seen::SeenWrite> {
        std::mem::take(&mut *self.core.seen_writes.borrow_mut())
    }

    /// The view state the person set in views since last asked, for the host to
    /// keep in their own record: one entry per slot, as it is now.
    pub fn take_view_writes(&self) -> Vec<(crate::view_state::StateKey, Value)> {
        self.core.view_states.borrow_mut().take_writes()
    }

    /// Put back a slot of view state the person's record keeps: what they picked
    /// here before, or on another device of theirs. A slot already holding it is left alone.
    pub fn set_view_state(&self, key: crate::view_state::StateKey, value: Value) -> bool {
        self.core.view_states.borrow_mut().restore(key, value)
    }

    /// What the slot `key` holds now, when it was ever set: a draft as the window shows it.
    #[must_use]
    pub fn view_state(&self, key: &crate::view_state::StateKey) -> Option<Value> {
        self.core.view_states.borrow().get(key).cloned()
    }

    /// Whether `key` is a secret the person types, which their record never keeps
    /// ([`crate::view_state::ViewStates::is_secret`]).
    #[must_use]
    pub fn is_secret(&self, key: &crate::view_state::StateKey) -> bool {
        self.core.view_states.borrow().is_secret(key)
    }

    /// The staged view states no view of a window has read since: a run that staged one the
    /// window never looks at showed a picture nobody asked for.
    pub fn unread_view_states(&self) -> Vec<String> {
        self.core.view_states.borrow().unread_seeds()
    }

    /// Stage the value the view state `state` of the app `app` starts from, before anyone
    /// picks there: `text` names the value as the app's own code writes it (`Task.today`,
    /// `Side.right`), read against the state's declared type. A window that reads the state
    /// shows it until its person picks there, and it is no one's change to keep.
    pub fn stage_view_state(&self, app: &str, state: &str, text: &str) -> Result<String, String> {
        let (id, value) = {
            let reg = self.core.registry.borrow();
            let pkg = reg
                .packages()
                .into_iter()
                .find(|pkg| pkg.meta.app == app)
                .ok_or_else(|| format!("no loaded package is the app `{app}`"))?;
            let declared = crate::staging::declared_state(&pkg.meta, app, state)?;
            let value = crate::staging::state_value(&reg, app, &pkg.meta, &declared.ty, text)?;
            // A slot holds a scalar the way the view's `set` hands it over, boxed like `some_i`:
            // a view reads the state it was staged in as the state it declares.
            (declared.id, crate::exec::boxed(value))
        };
        self.core.view_states.borrow_mut().seed(&id, value);
        Ok(id)
    }

    /// The workspace's policy now: the role of each member it names, the software its grants
    /// made members, and how its grants decide who of them reads a resource (`None`: everyone
    /// reads everything the workspace holds). What `members(r)`, `std.may_read`, `p.kind()` and
    /// `p.role()` decide by; who is in the workspace is its members' resource
    /// ([`Self::set_members_root`]). The host gives it again whenever its roles or grants
    /// change, and every view that read the members runs again.
    pub fn set_member_policy(
        &self,
        policy: Vec<crate::members::Member>,
        reads: Option<Rc<crate::members::Reads>>,
    ) {
        self.core.set_member_policy(policy, reads);
    }

    /// The read decision the host gave ([`Self::set_member_policy`]), as it stands when asked:
    /// whether an actor reads a resource, decided as the one it acts for ([`Self::acts_for`]), a
    /// Shortcut's run as its person. With no read decision given, every member reads everything.
    pub fn read_decision(&self) -> impl Fn(&Actor, &ResourceRef) -> bool + 'static {
        let core = Rc::downgrade(&self.core);
        move |who: &Actor, at: &ResourceRef| core.upgrade().is_none_or(|c| c.reads_as(who, at))
    }

    /// Whether `who` may read the resource `at`, by the members and the policy the host gave
    /// ([`Self::set_member_policy`]): what `std.may_read(who, r)` answers.
    #[must_use]
    pub fn may_read(&self, who: &Actor, at: &ResourceRef) -> bool {
        self.core.may_read(who, at)
    }

    /// Whether the host gave the workspace's policy ([`Self::set_member_policy`]): until it
    /// does, no member's role is known here, and what a caller reads is what the API admitted it
    /// to.
    #[must_use]
    pub fn knows_members(&self) -> bool {
        self.core.knows_policy()
    }

    /// Whether the records holding `at` let `who` read it: every one from it up to its document
    /// whose type names its readers (`type Direct (readers: people)`) names them. Part of what
    /// [`Self::may_read`] answers, and all of it where no members are given.
    #[must_use]
    pub fn readers_admit(&self, who: &Actor, at: &ResourceRef) -> bool {
        self.core.readers_admit(who, at)
    }

    /// The members who alone read `at`: those every record holding it that names its readers
    /// (`type Direct (readers: people)`) names; `None` when none does, so whoever reads its
    /// document reads it.
    #[must_use]
    pub fn readers(&self, at: &ResourceRef) -> Option<Vec<tilo_member_types::MemberId>> {
        let mut named = self.core.readers_of(at).into_iter().map(|people| {
            people
                .iter()
                .filter_map(|who| who.member_id().cloned())
                .collect::<Vec<_>>()
        });
        let first = named.next()?;
        Some(named.fold(first, |held, people| {
            held.into_iter().filter(|m| people.contains(m)).collect()
        }))
    }

    /// Where settled outside effects go.
    pub fn set_sink(&self, sink: impl OutsideSink + 'static) {
        *self.core.sink.borrow_mut() = Some(Box::new(sink));
        self.core
            .sink_generation
            .set(self.core.sink_generation.get().saturating_add(1));
    }

    /// How many sinks were set so far: a host that stopped settling effects it could not write
    /// compares it, so a sink that can now take them asks for them once more.
    #[must_use]
    pub fn sink_generation(&self) -> u64 {
        self.core.sink_generation.get()
    }

    /// Outside effects queued and not yet settled.
    pub fn pending_effects(&self) -> Vec<EffectEntry> {
        self.core.store.borrow().pending_effects()
    }

    /// The network came back: entries waiting to go online are tried again on the next settle.
    pub fn retry_waiting(&self) {
        self.core.retry_waiting.set(true);
    }

    /// Whether [`Self::retry_waiting`] was asked for and no settle has taken it yet: what a
    /// caller that stopped writing for effects it could not settle asks before it tries again.
    #[must_use]
    pub fn retry_asked(&self) -> bool {
        self.core.retry_waiting.get()
    }

    /// The earliest moment an outside effect waits to be held until, ISO-8601 UTC text
    /// (`outside(.., at:)`): nothing carries it out before then, and the device sleeps until
    /// it. `None` when none is held back.
    #[must_use]
    pub fn next_held(&self) -> Option<String> {
        self.core.store.borrow().next_held_effect()
    }

    /// How long from the clock now until the earliest moment an outside effect is held until:
    /// zero once it has come, so the next settle carries it out. `None` when none is held.
    #[must_use]
    pub fn held_for(&self) -> Option<std::time::Duration> {
        let at = self.next_held()?;
        let at = tilolang::calendar::instant(&at)?;
        let now = tilolang::calendar::instant(&self.core.clock_now()).unwrap_or(0);
        Some(std::time::Duration::from_secs(
            u64::try_from(at.saturating_sub(now)).unwrap_or(0),
        ))
    }

    /// Whether `entry` may go on to the sink. What the workspace does not let the app carry out
    /// is settled as refused here, and never reaches the sink: a queued effect is no grant of the
    /// capability it names. One the device has not answered yet stays queued.
    fn may_go(
        &self,
        entry: &EffectEntry,
        settle: &ChangeNote,
        report: &mut SettleReport,
    ) -> Result<bool, RuntimeError> {
        let Some(reach) = self.core.authority.may_reach(&entry.app, &entry.capability) else {
            return Ok(false);
        };
        // A decided ask is a refusal in words until a real ask path exists, so an effect never
        // waits forever with nothing on screen nor refuses silently.
        let crate::authority::Reach::Refused(reason) = reach else {
            return Ok(true);
        };
        self.core.store.borrow_mut().settle_effect(
            entry,
            &crate::store::Settled::Rejected(reason.clone()),
            settle,
        )?;
        report.failed.push((entry.id.clone(), reason));
        Ok(false)
    }

    /// Carry the queued outside effects out (convergence.md, "What people see"). An entry is
    /// first marked as being handed over, as a change of its own; the next settle, once that
    /// mark is in the record, hands it to the sink, so a process that stops in between leaves
    /// it as outcome unknown rather than sending it twice. An effect the sink takes without
    /// answering is marked as handed over and waited on: the settles after ask what became of
    /// it and never hand it over again. What the sink says settles it (sent, rejected) or has
    /// it wait to go online until [`Self::retry_waiting`]. An entry another process was handing
    /// over, or waiting on, is outcome unknown.
    ///
    /// # Errors
    ///
    /// `Package` when no sink is set; a store failure.
    pub fn settle(&self) -> Result<SettleReport, RuntimeError> {
        use crate::store::{EffectState, Settled};
        let note = |entry: &EffectEntry, action: &str| ChangeNote {
            action: action.into(),
            args: Json::String(entry.id.clone()),
            invoker: None,
            chain: Vec::new(),
            module: String::new(),
            approved_by: None,
            ..ChangeNote::default()
        };
        let mut report = SettleReport::default();
        let retry = self.core.retry_waiting.replace(false);
        let token = process_token();
        let now = tilolang::calendar::instant(&self.core.clock_now()).unwrap_or(0);
        let pending = self.pending_effects();
        if !pending.is_empty() && self.core.sink.borrow().is_none() {
            // Nothing can go, but what `delivery(r)` reads still follows the document.
            self.refresh_deliveries();
            return Err(RuntimeError::Package("no outside sink is set".into()));
        }
        for entry in pending {
            if !self.may_go(&entry, &note(&entry, "$settle"), &mut report)? {
                continue;
            }
            match &entry.state {
                // Another process was handing this entry over, or waiting on it, and stopped:
                // whether it went is not known, and it is never handed over twice.
                EffectState::Sending { by } | EffectState::Awaiting { by } if by != token => {
                    let settle = note(&entry, "$settle");
                    self.core.store.borrow_mut().settle_effect(
                        &entry,
                        &Settled::Unknown,
                        &settle,
                    )?;
                    report.unknown = report.unknown.saturating_add(1);
                }
                // This process's, marked as going and not handed over yet: hand it over.
                EffectState::Sending { .. } => {
                    let delivered = match self.core.sink.borrow_mut().as_mut() {
                        Some(sink) => sink.deliver(&entry.capability, &entry.payload),
                        None => return Err(RuntimeError::Package("no outside sink is set".into())),
                    };
                    if delivered == Delivery::Pending {
                        // The service has it: the record says so, so it is waited on here and in
                        // every process after, and never handed over again.
                        let awaiting = EffectState::Awaiting {
                            by: token.to_owned(),
                        };
                        self.core.store.borrow_mut().mark_effect(
                            &entry,
                            &awaiting,
                            &note(&entry, "$send"),
                        )?;
                        report.awaited = report.awaited.saturating_add(1);
                        continue;
                    }
                    if delivered == Delivery::Deferred {
                        // Nothing went: it stays marked as going, and another settle hands it
                        // over once the sink can take it.
                        report.deferred = report.deferred.saturating_add(1);
                        continue;
                    }
                    self.answer(&entry, delivered, &mut report)?;
                }
                // This process's, handed over: ask what became of it. Nothing is handed over
                // twice.
                EffectState::Awaiting { .. } => {
                    let answered = match self.core.sink.borrow_mut().as_mut() {
                        Some(sink) => sink.outcome(&entry.capability, &entry.payload),
                        None => return Err(RuntimeError::Package("no outside sink is set".into())),
                    };
                    if let Some(delivered) = answered {
                        self.answer(&entry, delivered, &mut report)?;
                    }
                }
                // Resolved by `retry_waiting`, which the origin calls when its service is
                // reachable again.
                EffectState::Waiting { .. } if !retry => {}
                // Held back until a moment the person's action named (undo send): the device
                // carries it out only once the clock reaches it.
                EffectState::Queued | EffectState::Waiting { .. }
                    if entry
                        .held_until
                        .as_deref()
                        .and_then(tilolang::calendar::instant)
                        .is_some_and(|at| at > now) =>
                {
                    report.held = report.held.saturating_add(1);
                }
                EffectState::Queued | EffectState::Waiting { .. } => {
                    let sending = EffectState::Sending {
                        by: token.to_owned(),
                    };
                    self.core.store.borrow_mut().mark_effect(
                        &entry,
                        &sending,
                        &note(&entry, "$send"),
                    )?;
                    report.marked = report.marked.saturating_add(1);
                }
            }
        }
        self.refresh_deliveries();
        Ok(report)
    }

    /// Write what the sink `delivered` of `entry`: its outcome, or why it waits to go online.
    fn answer(
        &self,
        entry: &EffectEntry,
        delivered: Delivery,
        report: &mut SettleReport,
    ) -> Result<(), RuntimeError> {
        use crate::store::Settled;
        let note = |action: &str| ChangeNote {
            action: action.into(),
            args: Json::String(entry.id.clone()),
            invoker: None,
            chain: Vec::new(),
            module: String::new(),
            approved_by: None,
            ..ChangeNote::default()
        };
        let mut store = self.core.store.borrow_mut();
        match delivered {
            Delivery::Pending | Delivery::Deferred => {}
            Delivery::Delivered => {
                store.settle_effect(entry, &Settled::Done, &note("$settle"))?;
                report.delivered = report.delivered.saturating_add(1);
            }
            Delivery::DeliveredWith(reason) => {
                store.settle_effect(entry, &Settled::DoneWith(reason), &note("$settle"))?;
                report.delivered = report.delivered.saturating_add(1);
            }
            Delivery::Rejected(reason) => {
                let outcome = Settled::Rejected(reason.clone());
                store.settle_effect(entry, &outcome, &note("$settle"))?;
                report.failed.push((entry.id.clone(), reason));
            }
            Delivery::Offline(reason) => {
                let waiting = crate::store::EffectState::Waiting { reason };
                store.mark_effect(entry, &waiting, &note("$wait"))?;
                report.waiting = report.waiting.saturating_add(1);
            }
        }
        Ok(())
    }

    /// Bring what `delivery(r)` reads up to date with the declared effects: views showing a resource
    /// whose outside effect moved run again.
    pub fn refresh_deliveries(&self) {
        let states = self.core.store.borrow().effect_states();
        let mut held = self.core.view_states.borrow_mut();
        for (doc, state) in states {
            let key = crate::platform::delivery_key(&doc);
            let value = Value::Tuple(vec![Value::Text(state.state), Value::Text(state.reason)]);
            if held.get(&key) != Some(&value) {
                held.set(key, value);
            }
        }
    }

    /// The notes of a document's changes, oldest first: who changed it, through which code.
    ///
    /// # Errors
    ///
    /// `NotFound` for a missing document.
    pub fn history(&self, doc: &DocId) -> Result<Vec<ChangeNote>, RuntimeError> {
        Ok(self.core.store.borrow().history(doc)?)
    }

    /// The versions of the resource `at`, oldest first ([`Version::order`]): who made each
    /// change that changed it, when, and by which action.
    ///
    /// # Errors
    ///
    /// As [`Runtime::history`].
    pub fn versions(&self, at: &ResourceRef) -> Result<Vec<Version>, RuntimeError> {
        Ok(self.core.store.borrow().versions(at)?)
    }

    /// The modules currently compiled.
    pub fn compiled_modules(&self) -> usize {
        self.core.engine.cached_modules()
    }

    /// This runtime's engine: its instances, its limits and its profile.
    pub fn engine(&self) -> &crate::engine::Engine {
        &self.core.engine
    }

    /// Count what each unit of the packages' code costs from here on: the fuel each call
    /// spends, what it reads of the store, and the offers it publishes, by the unit that ran
    /// ([`crate::cost`]). Cheap while off, which it is until asked: a window opened after this
    /// is what [`Self::costs`] then reports.
    pub fn record_costs(&self, on: bool) {
        self.core.costs.record(on);
        if on {
            self.reset_costs();
        }
    }

    /// Forget what the units cost, keeping [`Self::record_costs`] as it is: what separates one
    /// interaction from the next.
    pub fn reset_costs(&self) {
        let reads = self.core.store.borrow().reads();
        self.core.costs.reset(reads);
    }

    /// What the units cost since [`Self::record_costs`] turned it on or [`Self::reset_costs`]
    /// last cleared it, the one that cost the most fuel first; `None` while nothing is counted.
    #[must_use]
    pub fn costs(&self) -> Option<crate::cost::Costs> {
        self.core
            .costs
            .on()
            .then(|| self.core.costs.costs(self.core.store.borrow().reads()))
    }

    /// How many references to collection items views and code built so far: what reading
    /// collections materialized, a count that does not depend on the machine.
    pub fn items_built(&self) -> u64 {
        self.core.items_built.get()
    }

    /// Hash of a module's bytes, the id [`Runtime::load_package`] returns for it.
    pub fn module_hash(wasm: &[u8]) -> ModuleHash {
        ModuleHash::of_bytes(wasm)
    }
}

/// What an action shows offered on a target, as its app presents it there (`present`): what it
/// is called, the icon beside it, and whether the state it toggles is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Presentation {
    /// The label the presentation reads for the target.
    pub label: Option<String>,
    /// The icon name it reads there.
    pub icon: Option<String>,
    /// Whether the state it toggles is on, for an action whose presentation says.
    pub on: Option<bool>,
}

/// What reading an action's requirements read of the workspace: the fields, each once, and
/// whether they read more than the workspace holds, which no change in it moves.
#[derive(Clone, Debug, Default)]
pub struct Reading {
    /// The fields the requirements read, by resource and field. A requirement of an item reads
    /// the item's own fields, and a collection it read whole reads every item's under it.
    pub reads: Vec<(String, String)>,
    /// Whether they read the clock, the window's space or the person's view state: the answer
    /// moves without the workspace moving, so it is not kept.
    pub beyond: bool,
}

/// Why a package compiled against the standard library `built` does not load on a runtime that
/// carries `here`.
fn other_library(app: &str, built: &str, here: &str) -> String {
    if built.is_empty() {
        format!(
            "{app} records no standard library it was compiled against: build it again with this \
             Tilo, whose runtime carries the standard library {here}"
        )
    } else {
        format!(
            "{app} was compiled against the standard library {built}, and this runtime carries \
             {here}: it runs on the tilolang runtime built for its library \
             (`tilolang/<version>+tilolang.{built}`), or here once it is built again with this Tilo"
        )
    }
}
