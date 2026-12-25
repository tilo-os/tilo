//! A tilolang app's record of a workspace, as a device's own roles read and change it: through
//! the app's own package, as a given member, each write reaching the workspace's resource store
//! as it is made.
//!
//! This is what a device's own roles use when they act on tilolang resources with no window of
//! the app open: the agent engine writing its reply, a bridge posting into a
//! channel, a moderator reading reports. Nothing here is per app.
//!
//! - **Packages** ([`Packages`]): the packages a record is read through, compiled once and kept,
//!   in the order they load (what an app uses first, the app last).
//! - **Opened** ([`Opened`]): a tilolang host over a record's store on the calling thread. It
//!   reads any resource ([`Opened::host`]), and runs any action of a loaded package as any member
//!   ([`Opened::invoke`]): the action's own code runs it, and what it writes goes to the store
//!   stamped with that member as its invoker.
//!
//! The store a host reads and writes is the workspace service's
//! ([`tilo_workspace_service::tl_records::Record`]), held on the workspace service and taken as
//! the port the runtime's store sends each command to. [`with_tl_record`] opens a record for one
//! call. A host is bound to its thread, so the call runs on a blocking thread of its own and
//! hands back only what the caller's closure returns.
//!
//! Only the packages built into this build ([`built_in`]) run here; an app a workspace installed
//! is untrusted code and runs only on a device that installed it: its windows there, and what
//! search reads of it with none open, given that device's verified package.
//!
//! Who may do what is decided by the host's authority, from the workspace's policy as the
//! acting member holds it: an agent within its delegation, a bot within its grants
//! ([`Opened::open_with`]). The caller names the member it acts as; code on this device that
//! calls here is the device's own.

mod kept;
pub mod provided;

pub(crate) use kept::Kept;

include!("records/compile.rs");
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use collab_types::history::verbs::{self, HistoryEdit};
use serde_json::{Map, Value as Json};
use tilo_action_policy::{MemberAccess, WorkspacePolicy};
use tilo_actions::remote::{CataloguePage, CatalogueQuery, CatalogueRow};
use tilo_actions::{
    ActionAddress, ActionContext, ActionInvoker, ActionOutput, ApiError, ResourceSpec,
};
use tilo_resource::search_index::IndexEntry;
use tilo_workspace_service::tl_records::{ActionFiles, Records};
use tilo_workspace_service::workspaces::Workspaces;

use tilolang_tilo::action::{ACTION_TYPE, DynAction};
use tilolang_tilo::host::Host;
use tilolang_tilo::meta::MetaExt as _;
use tilolang_tilo::publish::{Caller, Planner, Publications, publish_package};
use tilolang_tilo::runtime::store::Run;
use tilolang_tilo::runtime::{Actor, InvokeOutcome, ResourceRef, Value};

pub use tilo_workspace_service::tl_records::{
    Package, Raised, Record, RecordCall, Wakeup, member, runs_elsewhere,
};
pub use tilolang_tilo::resources::{LocalPort, Port, ResourceStore};
pub use tilolang_tilo::runtime;

/// The packages a record is read and changed through, compiled once: those the app uses first,
/// the app itself last, and the platform's packages any of them uses (the workspace's contact
/// directory), which the session publishes and a host holds by their published types.
#[derive(Clone)]
pub struct Packages(
    Arc<Vec<tilolang_tilo::tilolang::Compiled>>,
    Arc<Vec<tilolang_tilo::tilolang::PackageMeta>>,
);

impl Packages {
    /// Compile `sources` (each a package's source and its `app.ids`), each against those before
    /// it and the platform's packages.
    ///
    /// # Errors
    /// A source does not compile: its diagnostics.
    pub fn compile(sources: &[(&str, &str)]) -> Result<Self, String> {
        let platform = tilolang_tilo::platform::platform_packages()?;
        Ok(Self::of(compile_each(sources, &platform)?, &platform))
    }

    /// `compiled`, each package after those it uses, with the platform's packages any of them
    /// uses.
    fn of(
        compiled: Vec<tilolang_tilo::tilolang::Compiled>,
        platform: &[tilolang_tilo::tilolang::PackageMeta],
    ) -> Self {
        let used: Vec<_> = platform
            .iter()
            .filter(|meta| {
                compiled
                    .iter()
                    .any(|package| package.meta.uses.contains(&meta.app))
            })
            .cloned()
            .collect();
        Self(Arc::new(compiled), Arc::new(used))
    }

    /// The packages of each app among these, each with those before it: every app of a group
    /// compiled together has a record of its own, read through its own package and the ones it
    /// was compiled after, as much as the group's last app does.
    fn each_app(&self) -> impl Iterator<Item = Self> + '_ {
        (1..=self.0.len()).map(|count| {
            Self::of(
                self.0.iter().take(count).cloned().collect(),
                self.1.as_slice(),
            )
        })
    }

    /// Load these packages into `host`: the platform's packages they use, the session's, held by
    /// the types they publish as a window holds them, then each package, the app's last: each
    /// package's metadata as it loaded.
    ///
    /// # Errors
    /// A package does not load.
    pub fn load_into(&self, host: &Host) -> Result<Vec<runtime::Meta>, String> {
        for meta in self.1.iter() {
            host.runtime()
                .load_foreign(meta.clone())
                .map_err(|error| format!("{} does not load: {error:?}", meta.app))?;
        }
        let loaded = self.0.iter().map(|package| host.load_compiled(package));
        loaded
            .map(|package| {
                package
                    .map(|package| package.meta)
                    .map_err(|error| error.to_string())
            })
            .collect()
    }

    /// The app the record is of: the last package's.
    #[must_use]
    pub fn app(&self) -> &str {
        self.0
            .last()
            .map_or("", |package| package.meta.app.as_str())
    }

    /// The compiled surface of `app` among the packages: the types and verbs a workspace's store
    /// judges the app's records' writes by.
    #[must_use]
    pub fn surface(&self, app: &str) -> Option<Vec<u8>> {
        self.surfaces()
            .into_iter()
            .find(|(named, _)| named == app)
            .map(|(_, bytes)| bytes)
    }

    /// The id the app's declaration keeps for its action published as `name`: what a change it
    /// made records.
    #[must_use]
    pub fn action_id(&self, name: &str) -> Option<String> {
        let package = self.0.last()?;
        Some(package.meta.action_published_as(name)?.id.clone())
    }

    /// The action whose declaration id is `id`, of whichever of the packages declares it: what a
    /// change it made is decided as.
    #[must_use]
    pub fn declared(&self, id: &str) -> Option<Declared> {
        self.0.iter().find_map(|package| {
            let meta = &package.meta;
            let action = meta.actions.iter().find(|declared| declared.id == id)?;
            Some(Declared {
                app: meta.app.clone(),
                name: action.name.clone(),
                kind: tilolang_tilo::meta::action_kind(action.class),
                targets: meta
                    .targets_of(&action.params)
                    .into_iter()
                    .map(|ty| meta.kind_of(&ty.name))
                    .collect(),
                package: meta.package_kind(),
            })
        })
    }

    /// Each package's surface file, as `tilolang build` writes it for an installed app: the
    /// types and verbs a workspace's store judges the record's writes by, each package reading
    /// those it uses.
    #[must_use]
    pub fn surfaces(&self) -> Vec<(String, Vec<u8>)> {
        self.0
            .iter()
            .filter_map(|package| {
                let bytes = record_surface(
                    &package.meta,
                    &self.0.iter().map(|used| &used.meta).chain(self.1.iter()),
                )
                .ok()?;
                Some((package.meta.app.clone(), bytes))
            })
            .collect()
    }

    /// The name of each field of the type `ty` one of the packages declares, by the id the
    /// record keeps it under: how a value the record holds whole is read by its names.
    #[must_use]
    pub fn field_names(&self, ty: &str) -> BTreeMap<String, String> {
        self.0
            .iter()
            .flat_map(|package| &package.meta.types)
            .find(|declared| declared.name == ty)
            .map(|declared| {
                declared
                    .fields
                    .iter()
                    .map(|field| (field.id.clone(), field.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The name the app publishes the action whose declaration id is `id`: what a change it made
    /// is read as, since history keeps the id a rename does not disturb.
    #[must_use]
    pub fn action_name(&self, id: &str) -> Option<String> {
        let package = self.0.last()?;
        package
            .meta
            .actions
            .iter()
            .find(|declared| declared.id == id)
            .map(|declared| declared.name.clone())
    }
}

/// An action a package declares, as a change it made is decided: at the resource it was invoked
/// on, under the name it is published by.
pub struct Declared {
    /// The app whose package declares it.
    pub app: String,
    /// The name it is published by.
    pub name: String,
    /// What it does: reads, changes what can be taken back, or reaches outside.
    pub kind: tilo_actions::ActionKind,
    /// The kinds of the resources it is invoked on, each type its first parameter takes; none
    /// for an action invoked on no resource.
    pub targets: Vec<String>,
    /// The kind it is published under when it is invoked on no resource: its package's.
    pub package: String,
}

/// The packages built into this build, each app after those it uses: each one's module and ids
/// lock, as the build compiled them (`build.rs`).
const BUILT_IN: &[&[(&[u8], &str)]] = include!(concat!(env!("OUT_DIR"), "/built_in.rs"));

/// Fallback compiled surfaces for catalogue apps compiled by `build.rs` so the workspace store can
/// judge web-client writes without registering a `BuiltInRecords` provider that would shadow
/// installed packages.
const CATALOGUE_SURFACES: &[(&str, &[u8])] =
    include!(concat!(env!("OUT_DIR"), "/catalogue_surfaces.rs"));

/// The packages `app`'s record is read through when the app is built into this build, compiled
/// once: what runs in this device's own process. `None` for any other app, a workspace's
/// installed one included.
///
/// # Errors
/// A built-in package does not compile, which is a bug of this build.
pub fn built_in(app: &str) -> Result<Option<Packages>, String> {
    Ok(compiled()
        .as_ref()
        .map_err(Clone::clone)?
        .iter()
        .find(|packages| packages.app() == app)
        .cloned())
}

/// The apps whose records this build runs from its own packages: every app built in, each after
/// those it uses.
///
/// # Panics
/// A built-in package does not compile, which is a bug of this build.
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "a built-in package that does not compile is a bug of this build"
)]
pub fn built_in_apps() -> Vec<String> {
    compiled()
        .as_ref()
        .expect("the packages built into this build compile")
        .iter()
        .map(|packages| packages.app().to_owned())
        .collect()
}

/// The packages of each app built into this build, read once from the modules the build
/// compiled, as an installed package's payload is: an app compiled before others in its group is
/// read through its own packages, never through the group's last app.
fn compiled() -> &'static Result<Vec<Packages>, String> {
    static COMPILED: OnceLock<Result<Vec<Packages>, String>> = OnceLock::new();
    COMPILED.get_or_init(|| {
        let platform = tilolang_tilo::platform::platform_packages()?;
        let mut each = Vec::new();
        for group in BUILT_IN {
            let compiled = group.iter().map(|(wasm, ids)| {
                Ok(tilolang_tilo::tilolang::Compiled {
                    meta: tilolang_tilo::tilolang::PackageMeta::from_wasm(wasm)
                        .ok_or("a built-in module embeds no metadata")?,
                    ids: tilolang_tilo::tilolang::IdsLock::parse(ids)
                        .map_err(|error| error.to_string())?,
                    wasm: wasm.to_vec(),
                })
            });
            let compiled = compiled.collect::<Result<Vec<_>, String>>()?;
            for pkg in Packages::of(compiled, &platform).each_app() {
                if !each
                    .iter()
                    .any(|existing: &Packages| existing.app() == pkg.app())
                {
                    each.push(pkg);
                }
            }
        }
        Ok(each)
    })
}

/// An app's record opened on this thread: a host over it with its packages loaded.
pub struct Opened {
    access: Option<Arc<MemberAccess>>,
    members: Option<Arc<WorkspacePolicy>>,
    host: Host,
    app: String,
    /// The Shortcut whose run what is invoked here is ([`Opened::in_run_of`]).
    run_of: Option<String>,
    /// What the record publishes as its viewer reads it, made by the first read of it and kept:
    /// the next page publishes again only what moved since ([`Shown`]).
    shown: RefCell<Option<Shown>>,
}

/// The record as the host's viewer reads it, kept between reads: one planner, so the action
/// types of each package are built once, and one publication, which reads again only the
/// documents the store tells it moved.
struct Shown {
    planner: Arc<dyn Planner>,
    publications: Publications,
}

impl Opened {
    /// Open the record `store` holds through `packages` for `viewer`: the member as whom the
    /// platform's own writes are made. `policy` is the workspace's, as this device reads it:
    /// the host's members and who of them reads what (`members(r)`, `std.may_read`,
    /// [`Self::readers`]). Without one, the host knows no members, and nobody reads anything.
    ///
    /// # Errors
    /// The host or a package does not load.
    pub fn open(
        store: ResourceStore,
        packages: &Packages,
        viewer: Actor,
        policy: Option<Arc<WorkspacePolicy>>,
    ) -> Result<Self, String> {
        Self::open_with(store, packages, viewer, None, policy)
    }

    /// [`Self::open`] with the access its own authority decides invocations by given: the
    /// workspace's policy as the actor runs it, for a program with its own grants; `None` leaves
    /// its authority open, as code on this device that acts for the workspace does. `members` is
    /// the policy the host's members and their reads are read from.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub fn open_with(
        store: ResourceStore,
        packages: &Packages,
        viewer: Actor,
        access: Option<Arc<MemberAccess>>,
        members: Option<Arc<WorkspacePolicy>>,
    ) -> Result<Self, String> {
        Self::open_loading(store, (viewer, access, members), packages.app(), |host| {
            packages.load_into(host).map(drop)
        })
    }

    /// [`Self::open_with`] for `app`'s record, its packages loaded by `load`: the built-in ones,
    /// or the package a device installed.
    pub(crate) fn open_loading(
        store: ResourceStore,
        (viewer, access, members): (
            Actor,
            Option<Arc<MemberAccess>>,
            Option<Arc<WorkspacePolicy>>,
        ),
        app: &str,
        load: impl FnOnce(&Host) -> Result<(), String>,
    ) -> Result<Self, String> {
        // What the host's own authority decides invocations by: without an access it knows no
        // grants, and leaves every action to the caller.
        let retained = (access.clone(), members.clone());
        let host = Host::open(store, viewer, None, move || {
            access.as_ref().map(|access| (**access).clone())
        })
        .map_err(|error| error.to_string())?;
        load(&host)?;
        // Whom a resource's people field names reads it as the access decides: the store's
        // reader decision follows it, as a window's host does each frame.
        host.follow_members();
        if let Some(policy) = members
            && let Some(owner) = policy.owner.clone()
        {
            let me = tilo_member_types::PersonId::parse(&owner).map_err(|error| {
                format!("the workspace's owner {owner:?} is no person: {error}")
            })?;
            // The owner stands at no window here: whoever the policy names, the host names the
            // same.
            let access = MemberAccess::person(policy, me.clone());
            host.give_member_policy(&access, &me);
        }
        Ok(Self {
            access: retained.0,
            members: retained.1,
            host,
            app: app.to_owned(),
            run_of: None,
            shown: RefCell::new(None),
        })
    }

    /// The host the record is read through: [`Host::runtime`] reads any field of any resource,
    /// [`Host::store`] its history and links.
    #[must_use]
    pub const fn host(&self) -> &Host {
        &self.host
    }

    /// The app the record is of.
    #[must_use]
    pub fn app(&self) -> &str {
        &self.app
    }

    /// The members of the workspace who may read `at`, as its policy decides
    /// (`std.may_read`): none where the record was opened without the policy.
    #[must_use]
    pub fn readers(&self, at: &ResourceRef) -> Vec<Actor> {
        let runtime = self.host.runtime();
        runtime
            .members()
            .iter()
            .map(tilolang_tilo::runtime::members::Member::who)
            .filter(|who| runtime.may_read(who, at))
            .collect()
    }

    /// Every version of the record's resources, oldest first, each as its history lists it
    /// ([`tilolang_tilo::versions::version_entry`]). A version of a resource not every
    /// member may read names the members who may as `readers`, the way a change only some
    /// members read is listed, so that what passes it on tells it to them alone: the store's
    /// versions as a feed of the workspace's changes reads them.
    ///
    /// # Errors
    /// The store did not read a resource's versions.
    pub fn changes(&self) -> Result<Vec<Json>, String> {
        let planner = self.planner(None);
        let trees = Publications::new(&self.host).everything(&self.host, &planner);
        let mut versions = Vec::new();
        for tree in &trees {
            let app = tilolang_tilo::publish::app_of(tree.id.as_str())
                .unwrap_or(&self.app)
                .to_owned();
            versions.extend(
                tilolang_tilo::versions::versions(&self.host, tree)?
                    .into_iter()
                    .map(|version| (app.clone(), version)),
            );
        }
        versions.sort_by(|(_, a), (_, b)| a.order().cmp(&b.order()));
        let everyone = self.host.runtime().members().len();
        let store = self.host.store();
        Ok(versions
            .into_iter()
            .map(|(app, version)| {
                let mut entry =
                    tilolang_tilo::versions::version_entry(&self.host, &app, &version, None);
                let readers = store
                    .type_of_id(&version.resource)
                    .and_then(|ty| ResourceRef::parse_id(&version.resource, ty))
                    .map(|at| self.readers(&at));
                if let Some(readers) = readers.filter(|readers| readers.len() < everyone)
                    && let Some(fields) = entry.as_object_mut()
                {
                    let named: Vec<Json> = readers
                        .iter()
                        .filter_map(|who| match who {
                            Actor::Member(member) => {
                                Some(Json::String(tilo_actions::contract::reader_name(member)))
                            }
                            _ => None,
                        })
                        .collect();
                    fields.insert("readers".to_owned(), Json::Array(named));
                }
                entry
            })
            .collect())
    }

    /// Mark what is invoked from here on as a run of the Shortcut `shortcut` (an event, a
    /// reminder) acting for its person: each change it makes is a step of that run, so what
    /// reads the workspace's changes knows its own output by it rather than by who it acted as.
    pub fn in_run_of(&mut self, shortcut: impl Into<String>) {
        self.run_of = Some(shortcut.into());
    }

    /// Run `act`, what is written while it runs a step of `run` (or of the Shortcut this was
    /// marked a run of), and fail with what the store refused of it.
    fn writing<R>(
        &self,
        run: Option<Run>,
        act: impl FnOnce() -> Result<R, String>,
    ) -> Result<R, String> {
        let store = self.host.store();
        let run = run.or_else(|| {
            self.run_of.clone().map(|shortcut| Run {
                id: shortcut,
                title: String::new(),
                declared: None,
            })
        });
        let ran = run.is_some();
        if ran {
            store.set_run(run);
        }
        let answer = act();
        if ran {
            store.set_run(None);
        }
        let answer = answer?;
        match store.take_refusal() {
            Some(refused) => Err(refused),
            None => Ok(answer),
        }
    }

    /// Run `app`'s action `action` with `args` as `who`, made from `from` when given (what it
    /// creates is made from that resource: `created(r)?.from`). Answers what the action returned.
    ///
    /// # Errors
    /// The package has no such action, the action was refused or failed, or the workspace
    /// refused what it wrote.
    pub fn invoke(
        &mut self,
        who: &Actor,
        (app, action): (&str, &str),
        args: Vec<Value>,
        from: Option<&ResourceRef>,
    ) -> Result<Value, String> {
        let package = self
            .host
            .package(app)
            .ok_or_else(|| format!("{app} is not loaded here"))?;
        let id = package
            .meta
            .actions
            .iter()
            .find(|declared| declared.name == action)
            .map(|declared| declared.id.clone())
            .ok_or_else(|| format!("{app} has no action {action}"))?;
        let runtime = self.host.runtime();
        let outcome = self.writing(None, || {
            match from {
                Some(from) => runtime.invoke_action_from(who, (id.as_str(), args), from),
                None => runtime.invoke_action(who, (id.as_str(), args)),
            }
            .map_err(|error| error.to_string())
        })?;
        match outcome {
            InvokeOutcome::Done(value) => Ok(value),
            InvokeOutcome::Denied => Err(format!("{app}#{action} was refused")),
            InvokeOutcome::Asked(_) | InvokeOutcome::Waits { .. } => {
                Err(format!("{app}#{action} waits for an answer"))
            }
            InvokeOutcome::WaitsJob { job, .. } => Err(format!(
                "{app}#{action} waits for the job {job}, which no device runs here"
            )),
        }
    }

    /// The app's root resource, made the first time it is wanted, as a launcher opening the app
    /// makes it: what the app's own actions are published on.
    ///
    /// # Errors
    /// The package has no root, or the workspace refused making it.
    pub fn open_root(&mut self) -> Result<ResourceRef, String> {
        self.writing(None, || {
            self.host
                .root_of(&self.app)
                .map_err(|error| error.to_string())
        })
    }

    /// `read` of what the record publishes as the host's viewer reads it, through the planner
    /// and publication kept between reads ([`Shown`]).
    fn shown<R>(&self, read: impl FnOnce(&Arc<dyn Planner>, &mut Publications) -> R) -> R {
        let mut shown = self.shown.borrow_mut();
        let Shown {
            planner,
            publications,
        } = shown.get_or_insert_with(|| {
            // Imported packages participate in actions, but their documents
            // belong in their own app's catalogue.
            let mut publications = Publications::for_record(&self.host);
            publications.own_app(&self.app);
            Shown {
                planner: self.planner(None),
                publications,
            }
        });
        read(planner, publications)
    }

    /// What plans an action of the record for `invoker`, or for the host's viewer.
    fn planner(&self, invoker: Option<&ActionInvoker>) -> Arc<dyn Planner> {
        let handle = self.host.handle();
        match invoker.map(Caller::from) {
            Some(caller) => Arc::new(handle.with_caller(move || Some(caller.clone()))),
            None => Arc::new(handle),
        }
    }

    /// The resources of the app's own packages, published after the record's documents: what
    /// carries the actions that take no resource.
    fn own(&self, planner: &Arc<dyn Planner>) -> Vec<ResourceSpec> {
        let words = self.host.runtime().words();
        self.host
            .packages()
            .iter()
            .filter(|package| package.meta.app == self.app)
            .map(|package| publish_package(&package.meta, planner, &*words))
            .filter(|resource| !resource.actions.is_empty())
            .map(|resource| {
                if resource.actions.iter().any(|action| action.id == "undo") {
                    return resource;
                }
                let Some(mut undo) = verbs::specs().into_iter().find(|s| s.id == "undo") else {
                    return resource;
                };
                undo.narrow_param("invocation", |param| {
                    param.required = true;
                    param.nullable = false;
                });
                resource.with_action(undo)
            })
            .collect()
    }

    /// Ask about the published address as this record's viewer, before matching the row's
    /// words. Keep the publication when there is no presentation to read. A kept record can
    /// change between queries, so keep no answer here, even for the same address.
    fn catalogue_row(&self, mut placed: tilo_actions::api::PlacedAction) -> CatalogueRow {
        let action = &mut placed.action;
        let address = &action.address;
        if let Some((offer, _)) = self
            .host
            .presentation_reading(&address.resource, &address.action)
        {
            if let Some(label) = offer.label {
                action.action_label = label;
            }
            if let Some(icon) = offer.icon {
                action.icon = Some(icon);
            }
        }
        CatalogueRow::for_placed_action("", &self.app, placed)
    }

    /// Every action the record's resources publish, each in the row of the resource holding it,
    /// as a catalogue lists them.
    #[must_use]
    pub fn rows(&self) -> Vec<CatalogueRow> {
        let resources = self.shown(|planner, publications| {
            // Only the documents that moved since the last read are read again.
            publications.update(&self.host, planner);
            let mut out: Vec<ResourceSpec> = publications
                .own(&self.host, planner, &self.app)
                .into_iter()
                .map(std::rc::Rc::unwrap_or_clone)
                .collect();
            out.extend(self.own(planner));
            out
        });
        tilo_actions::api::survey_placed(&resources)
            .into_iter()
            .map(|placed| self.catalogue_row(placed))
            .collect()
    }

    /// The row of the action `address`, as the host's viewer is offered it: its resource
    /// published down from its document, and nothing else of the record, or the app's own
    /// resources for an action that takes none. `None` when the record offers no such action.
    #[must_use]
    pub fn offered(&self, address: &ActionAddress) -> Option<CatalogueRow> {
        let resources = self.shown(|planner, publications| {
            let mut out: Vec<ResourceSpec> = publications
                .addressed(&self.host, planner, &address.resource)
                .map(std::rc::Rc::unwrap_or_clone)
                .into_iter()
                .collect();
            out.extend(self.own(planner));
            out
        });
        tilo_actions::api::survey_placed(&resources)
            .into_iter()
            .find(|placed| placed.action.address == *address)
            .map(|placed| self.catalogue_row(placed))
    }

    /// The page of [`Self::rows`] `query` asks for: the rows it admits from its cursor on, at
    /// most its page size, and a cursor past them while more follow. What a caller listing the
    /// record a level at a time is answered.
    ///
    /// A page publishes the level it lists and not the record: the resources directly under
    /// `query`'s parent (or the top), and of them the ones whose rows it answers, so a page of
    /// 40 rows under ten thousand tasks costs about 40 rows. A query that narrows by nothing a
    /// row says counts the rows before its cursor by resource without publishing them; one that
    /// narrows by its words, a resource's name or a view publishes each resource of the level
    /// to ask, still never the rest of the record. A query for one exact action (`target`) reads
    /// the resource its address names ([`Self::offered`]); only one for an action by its id alone
    /// (`action`) publishes the whole record, to find it under whichever parent holds it.
    #[must_use]
    pub fn page(&self, query: &CatalogueQuery) -> CataloguePage {
        let (offset, size) = (query.offset(), query.page_size());
        // One exact action is found where its address says, never by publishing the record.
        if let (Some(target), None) = (&query.target, &query.action) {
            let rows: Vec<CatalogueRow> = self
                .offered(target)
                .filter(|row| query.admits(row))
                .into_iter()
                .skip(offset)
                .collect();
            return CataloguePage::window(String::new(), rows, query, false);
        }
        if query.action.is_some() {
            let mut admitted = self
                .rows()
                .into_iter()
                .filter(|row| query.admits(row))
                .skip(offset);
            let rows: Vec<CatalogueRow> = admitted.by_ref().take(size).collect();
            let more = admitted.next().is_some();
            return CataloguePage::window(String::new(), rows, query, more);
        }
        // Every row the record publishes is its app's.
        if query.app_id.as_deref().is_some_and(|app| app != self.app) {
            return CataloguePage::window(String::new(), Vec::new(), query, false);
        }
        // An empty parent names the top, as it does for the rows a query admits.
        let parent = query
            .parent_resource
            .as_deref()
            .filter(|parent| !parent.is_empty());
        let level = self.shown(|planner, publications| {
            let mut level = publications.level(&self.host, planner, parent);
            if parent.is_none() {
                for resource in self.own(planner) {
                    level.then(resource);
                }
            }
            level
        });
        let every = query.needle.is_empty()
            && query.resource_name.is_none()
            && query.view_resource.is_none();
        let (rows, more) = level.page(&self.host, (offset, size), every, &mut |placed| {
            let row = self.catalogue_row(placed);
            query.admits(&row).then_some(row)
        });
        CataloguePage::window(String::new(), rows, query, more)
    }

    /// Run the published action `address` with `arguments` as `invoker`: found among the
    /// record's published resources, its arguments typed by its declared parameters, run by its
    /// own code as it is planned, and written as a step of the work `context` groups it in,
    /// under the invocation `context` names. A `read` answers the core read, as `invoker` reads.
    ///
    /// # Errors
    /// As any call of a published action: unknown, unavailable, invalid arguments, refused.
    pub fn invoke_published(
        &mut self,
        address: &ActionAddress,
        arguments: &Map<String, Json>,
        invoker: &ActionInvoker,
        context: &ActionContext,
    ) -> Result<ActionOutput, ApiError> {
        // The resource the call names, published down from its document, and the app's own
        // packages: never the rest of the record, which a call would otherwise read whole.
        let planner = self.planner(Some(invoker));
        let mut resources: Vec<ResourceSpec> = Publications::for_record(&self.host)
            .addressed(&self.host, &planner, &address.resource)
            .map(std::rc::Rc::unwrap_or_clone)
            .into_iter()
            .collect();
        resources.extend(self.own(&planner));
        let store = self.host.store();
        let run = context.group.as_ref().map(|group| Run {
            id: group.id.clone(),
            title: group.label.clone().unwrap_or_default(),
            declared: group.declared_id.clone(),
        });
        // What the action writes is stamped with the invocation it serves, so the workspace's
        // history tells the step by the call that made it.
        store.serve(
            context
                .source_invocation
                .map(|invocation| invocation.0.to_string()),
        );
        // The change keeps the call its caller signed, as a change made for a caller must:
        // every holder checks that caller asked for it, and with which key.
        store.serve_signed(context.signed.clone());
        let encoded = self.writing(run, || {
            Ok(self.host.carrying_out(&invoker.acting.by, || {
                let encoded = tilo_actions::api::encode_json(&resources, address, arguments)?;
                if encoded.type_id == verbs::EDIT_TYPE {
                    let edit = verbs::edit_from_payload(&encoded.payload)
                        .map_err(ApiError::InvalidArguments)?;
                    let HistoryEdit::Undo {
                        invocation: Some(id),
                        steps: None,
                        by: None,
                        to: None,
                        step: None,
                        chosen: None,
                    } = edit
                    else {
                        return Err(ApiError::InvalidArguments(
                            "name one invocation to take back".into(),
                        ));
                    };
                    store
                        .undo_own(&id, &invoker.acting.by)
                        .map_err(|error| ApiError::Failed(error.to_string()))?;
                }
                Ok(encoded)
            }))
        });
        store.serve(None);
        store.serve_signed(None);
        let encoded = encoded.map_err(ApiError::Failed)??;
        if encoded.type_id == verbs::EDIT_TYPE {
            return Ok(ActionOutput::default());
        }
        if encoded.type_id == tilo_resource::read::TYPE {
            let args = if encoded.payload.is_empty() {
                Json::Null
            } else {
                tilo_actions::decode_json(&encoded.payload)
                    .map_err(|error| ApiError::InvalidArguments(error.to_string()))?
            };
            let sources = RefCell::new(std::collections::HashMap::<String, Host>::new());
            let reader = Caller::from(invoker).reader();
            return self
                .host
                .answer_read_with_sources(Some(self.app()), &args, &reader, |app| {
                    if let Some(host) = sources.borrow().get(app) {
                        return Some(host.clone());
                    }
                    let packages = built_in(app).ok()??;
                    let opened = Self::open_with(
                        ResourceStore::new(self.host.store().port()),
                        &packages,
                        self.host.viewer().clone(),
                        self.access.clone(),
                        self.members.clone(),
                    )
                    .ok()?;
                    sources
                        .borrow_mut()
                        .insert(app.to_owned(), opened.host.clone());
                    Some(opened.host)
                })
                .map(|value| ActionOutput {
                    value: Some(value),
                    resources: Vec::new(),
                })
                .map_err(ApiError::Failed);
        }
        if encoded.type_id != ACTION_TYPE {
            return Err(ApiError::Unknown(address.clone()));
        }
        let action: DynAction = serde_json::from_slice(&encoded.payload)
            .map_err(|error| ApiError::InvalidArguments(error.to_string()))?;
        let returned = self.host.take_returned(&action.action_id);
        self.host
            .action_output(&action.app, &action.action_id, returned.as_ref())
            .map_err(ApiError::Failed)
    }
}

/// The store a record's commands go to.
pub(crate) fn store(record: Record) -> ResourceStore {
    ResourceStore::new(Rc::new(record))
}

/// `record` opened by `open` over its store, its app's code reading the files its workspace
/// holds ([`WorkspaceFiles`]): an action handed a file reads it here as a window of the app
/// reads it.
///
/// # Errors
/// As `open`.
fn on_record(
    record: Record,
    open: impl FnOnce(ResourceStore) -> Result<Opened, String>,
) -> Result<Opened, String> {
    open_record(record, None, open)
}

fn open_record(
    record: Record,
    generated: Option<Rc<ActionFiles>>,
    open: impl FnOnce(ResourceStore) -> Result<Opened, String>,
) -> Result<Opened, String> {
    let files = WorkspaceFiles {
        record: record.clone(),
        generated,
    };
    let agents = record.workspace_agents_reading();
    let opened = open(store(record))?;
    opened.host.runtime().set_blobs(files);
    if let Some(reading) = agents
        && let Some(target) = ResourceRef::parse_id(
            "workspace:tilo.workspace.agent",
            "tilo.workspace#WorkspaceAgent",
        )
    {
        let _ = opened
            .host
            .runtime()
            .set_reading(&target, &reading.to_string());
    }
    Ok(opened)
}

/// A headless action reads workspace files and the files it has made so far.
/// Nobody is at a window to choose a file or name where one is saved.
struct WorkspaceFiles {
    record: Record,
    generated: Option<Rc<ActionFiles>>,
}

/// File answers, including lists of files, use the same reference as an input.
fn deliver_files(files: &ActionFiles, value: &Json) -> Result<(), String> {
    if let Some(items) = value.as_array() {
        for item in items {
            deliver_files(files, item)?;
        }
    } else if let Some(hash) = value
        .get("content")
        .and_then(Json::as_str)
        .and_then(tilo_actions::content_hash)
    {
        files.deliver(hash)?;
    }
    Ok(())
}

/// What an app running with no window is told when it asks a person for a file.
const NOBODY_AT_A_WINDOW: &str =
    "nobody is at a window of this app to choose a file; name the file instead";

impl runtime::blob::BlobHost for WorkspaceFiles {
    fn read(&self, hash: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.generated.as_ref().and_then(|files| files.read(hash)) {
            return Some(bytes);
        }
        self.record
            .content(hash)
            .inspect_err(|why| tracing::debug!(hash, why, "an app's file is not read here"))
            .ok()
    }

    fn keep(
        &self,
        name: &str,
        media: &str,
        bytes: &[u8],
    ) -> Result<runtime::blob::FileValue, String> {
        let files = self.generated.as_ref().ok_or("this host keeps no files")?;
        let hash = files.keep(bytes)?;
        Ok(runtime::blob::FileValue::new(
            name,
            media,
            i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            hash,
        ))
    }

    fn choose(
        &self,
        _: &runtime::blob::FileRequest,
    ) -> Result<Vec<runtime::blob::FileValue>, String> {
        Err(NOBODY_AT_A_WINDOW.to_owned())
    }

    fn save(
        &self,
        _: &runtime::blob::SaveRequest,
        _: &[u8],
    ) -> Result<runtime::blob::Saved, String> {
        Err(NOBODY_AT_A_WINDOW.to_owned())
    }
}

/// `record` opened through `package` for `viewer`, with `policy` the workspace's: the app's
/// built-in package, the module this device installed, or the packages a program compiled here.
///
/// # Errors
/// The app is neither built in nor installed here, or its package does not load.
pub(crate) fn opened_with(
    record: Record,
    policy: Option<Arc<WorkspacePolicy>>,
    viewer: Actor,
    app: &str,
    package: Option<Package>,
) -> Result<Opened, String> {
    match package {
        Some(Package::Installed(module)) => {
            let bundle =
                tilolang_tilo::bundle::Bundle::from_parts(module.wasm, module.ids, &module.imports)
                    .map_err(|error| format!("{app}'s package does not read: {error}"))?;
            if bundle.meta.app != app {
                return Err(format!(
                    "{app} is installed as the package of {}",
                    bundle.meta.app
                ));
            }
            on_record(record, |store| {
                Opened::open_loading(store, (viewer, None, policy), app, |host| {
                    host.load_bundle(&bundle)
                        .map(drop)
                        .map_err(|error| format!("{app} does not load: {error}"))
                })
            })
        }
        Some(Package::Compiled(compiled)) => {
            let packages: &Packages = compiled
                .as_language()
                .ok_or_else(|| format!("{app}'s package is another language's"))?;
            on_record(record, |store| {
                Opened::open(store, packages, viewer, policy)
            })
        }
        Some(Package::BuiltIn) | None => {
            let packages = built_in(app)?.ok_or_else(|| runs_elsewhere(app))?;
            on_record(record, |store| {
                Opened::open(store, &packages, viewer, policy)
            })
        }
    }
}

/// Open `packages`' app's record of `workspace` for `viewer`, reading what `reader` may read,
/// and run `work` on it: what `work` answered. Each write `work` makes reaches the workspace as
/// it is made, so a write the workspace refuses fails `work` and leaves what came before it
/// standing.
///
/// # Errors
/// The record could not be opened, or `work` failed.
pub async fn with_tl_record<R: Send + 'static>(
    workspaces: &Workspaces,
    workspace: &str,
    packages: &Packages,
    (viewer, reader): (Actor, &str),
    work: impl FnOnce(&mut Opened) -> Result<R, String> + Send + 'static,
) -> Result<R, String> {
    let record = workspaces.tl_record(workspace, packages.app(), reader)?;
    let packages = packages.clone();
    let policy = workspaces.policy_of(workspace).await.map(Arc::new);
    tokio::task::spawn_blocking(move || {
        let mut opened = on_record(record, |store| {
            Opened::open(store, &packages, viewer, policy)
        })?;
        work(&mut opened)
    })
    .await
    .map_err(|error| error.to_string())?
}

impl crate::Service {
    /// `read` of `app`'s built-in record as its reader reads it, on the reading kept for it
    /// ([`Kept`]): `None`, and a warning, for an app built into no package here, a record that
    /// does not open, or a read that fails.
    fn kept_read<R: Send + 'static>(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        app: &str,
        read: impl FnOnce(&Opened, &str) -> Result<R, String> + Send + 'static,
    ) -> Option<R> {
        let packages = match built_in(app) {
            Ok(packages) => packages?,
            Err(error) => {
                tracing::warn!(%app, %error, "a built-in package does not compile");
                return None;
            }
        };
        let viewer = Actor::Member(tilo_actions::MemberId::person(record.reader().to_owned()));
        let open = move |record, policy| {
            on_record(record, |store| {
                Opened::open(store, &packages, viewer, policy)
            })
        };
        match self.kept.read(record, policy, open, read) {
            Ok(Ok(read)) => Some(read),
            Ok(Err(error)) | Err(error) => {
                tracing::warn!(%app, %error, "a record read does not answer");
                None
            }
        }
    }
}

/// The records of the apps built into this build, as a device's own roles read and change them.
impl Records for crate::Service {
    fn built_in(&self, app: &str) -> bool {
        built_in(app).is_ok_and(|packages| packages.is_some())
    }

    fn surface(&self, app: &str) -> Option<Vec<u8>> {
        built_in(app)
            .ok()
            .flatten()
            .and_then(|packages| packages.surface(app))
            .or_else(|| {
                CATALOGUE_SURFACES
                    .iter()
                    .find(|(id, _)| *id == app)
                    .map(|(_, bytes)| bytes.to_vec())
            })
    }

    #[expect(
        clippy::expect_used,
        reason = "a built-in package that does not compile is a bug of this build"
    )]
    fn surfaces(&self) -> Vec<(String, Vec<u8>)> {
        use collab_types::app_surface::{BuiltInPackage, Surfaces};
        Surfaces::process().name_packages(include!(concat!(env!("OUT_DIR"), "/packages.rs")));
        compiled()
            .as_ref()
            .expect("the packages built into this build compile")
            .iter()
            .filter_map(|packages| {
                Some((packages.app().to_owned(), packages.surface(packages.app())?))
            })
            .chain(
                CATALOGUE_SURFACES
                    .iter()
                    .map(|(app, bytes)| ((*app).to_owned(), bytes.to_vec())),
            )
            .collect()
    }

    fn field_names(&self, app: &str, ty: &str) -> BTreeMap<String, String> {
        built_in(app)
            .ok()
            .flatten()
            .map(|packages| packages.field_names(ty))
            .unwrap_or_default()
    }

    fn rows(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        app: &str,
    ) -> Option<Vec<CatalogueRow>> {
        self.kept_read(record, policy, app, |opened, _| Ok(opened.rows()))
    }

    fn page(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        app: &str,
        query: &CatalogueQuery,
    ) -> Option<CataloguePage> {
        let query = query.clone();
        self.kept_read(record, policy, app, move |opened, revision| {
            if !query.by_resource || query.parent_resource.is_none() {
                return Ok(opened.page(&query));
            }
            if !query.cursor.is_empty() && query.revision.as_deref() != Some(revision) {
                return Ok(CataloguePage::stale(revision.to_owned()));
            }
            let mut page = opened.page(&query);
            revision.clone_into(&mut page.revision);
            Ok(page)
        })
    }

    fn changes(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        app: &str,
    ) -> Option<Vec<Json>> {
        self.kept_read(record, policy, app, |opened, _| {
            opened
                .changes()
                .map_err(|error| format!("a record's versions do not read: {error}"))
        })
    }

    fn undo(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        acting: &tilo_actions::Acting,
        app: &str,
        run: (&str, &str),
        (invocations, call): (&[String], Option<&tilo_actions::remote::SignedCall>),
    ) -> Result<u32, String> {
        // The agent takes the changes back for the person it works for, as every write an agent
        // makes is made for them, and each change records how it acted.
        let viewer = &acting.by;
        let person = record.reader().to_owned();
        let opened = opened_with(record, policy, viewer.clone(), app, None)?;
        let store = opened.host().store();
        let _for = store.acting_for(Some(person), Some(acting.clone()));
        let (id, title) = run;
        store.set_run(Some(Run {
            id: id.to_owned(),
            title: title.to_owned(),
            declared: None,
        }));
        // The undo serves the call that asked for it: it carries the call's invocation and
        // keeps what its caller signed, as every write made for a call does.
        store.serve(call.map(|call| call.signed.statement().invocation.0.to_string()));
        store.serve_signed(call.cloned().map(Box::new));
        let mut undone = 0_u32;
        let mut failure = None;
        for invocation in invocations {
            match store.undo(invocation, Some(viewer)) {
                Ok(_) => undone = undone.saturating_add(1),
                Err(error) => {
                    failure = Some(error.to_string());
                    break;
                }
            }
        }
        store.set_run(None);
        store.serve(None);
        store.serve_signed(None);
        // What the workspace refused of the undo is the undo's answer, never a count.
        if let Some(refused) = store.take_refusal() {
            return Err(refused);
        }
        failure.map_or(Ok(undone), Err)
    }

    fn wrote(&self, version: &Json, who: &tilo_actions::MemberId) -> bool {
        // What the platform wrote on the person's behalf (`$create`, the record's root made when
        // they first used the app, and every other `$` write) is no action of theirs: taking it
        // back would take the record from everyone.
        let platforms = version
            .get("action")
            .and_then(Json::as_str)
            .is_some_and(|action| action.starts_with('$'));
        !platforms
            && version
                .get("who")
                .and_then(|wrote| {
                    tilo_failure::ignored!(
                        "a version whose who names nobody is no person's change",
                        serde_json::from_value::<Option<Actor>>(wrote.clone()).ok()
                    )
                })
                .flatten()
                .and_then(|wrote| wrote.member_id().cloned())
                .is_some_and(|wrote| &wrote == who)
    }

    fn entries(
        &self,
        record: Record,
        policy: Arc<WorkspacePolicy>,
        viewer: &Actor,
        app: &str,
        installed: Option<&runtime_portal::process_link::Module>,
    ) -> Result<Vec<IndexEntry>, String> {
        let opened = opened_with(
            record,
            Some(policy),
            viewer.clone(),
            app,
            installed.map(|module| Package::Installed(module.clone())),
        )?;
        Ok(tilolang_tilo::search::whole(opened.host()))
    }

    fn entries_of(
        &self,
        record: Record,
        policy: Arc<WorkspacePolicy>,
        viewer: &Actor,
        app: &str,
        document: &str,
        installed: Option<&runtime_portal::process_link::Module>,
    ) -> Result<Vec<IndexEntry>, String> {
        let opened = opened_with(
            record,
            Some(policy),
            viewer.clone(),
            app,
            installed.map(|module| Package::Installed(module.clone())),
        )?;
        tilolang_tilo::search::entries_in(opened.host(), app, document)
    }

    fn apply(
        &self,
        record: Record,
        policy: Arc<WorkspacePolicy>,
        access: Arc<MemberAccess>,
        viewer: Actor,
        app: &str,
        action: (ActionAddress, Map<String, Json>),
        call: (ActionInvoker, ActionContext),
    ) -> Result<ActionOutput, ApiError> {
        let (address, arguments) = action;
        let (invoker, context) = call;
        let packages =
            built_in(app)
                .map_err(ApiError::Failed)?
                .ok_or_else(|| ApiError::Unavailable {
                    code: "runs_elsewhere".into(),
                    reason: runs_elsewhere(app),
                })?;
        let files = record.action_files().map(Rc::new);
        let mut opened = open_record(record, files.clone(), |store| {
            Opened::open_with(store, &packages, viewer, Some(access), Some(policy))
        })
        .map_err(ApiError::Failed)?;
        let output = opened.invoke_published(&address, &arguments, &invoker, &context)?;
        if let (Some(files), Some(value)) = (files, &output.value) {
            deliver_files(&files, value).map_err(ApiError::Failed)?;
        }
        Ok(output)
    }

    fn serve(&self, workspaces: &Workspaces) {
        provided::register(workspaces);
    }

    fn release_stopped(&self) {
        self.kept.release_stopped();
    }

    fn root(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        person: &str,
        app: &str,
        package: Option<&Package>,
    ) -> Result<(), String> {
        let opened = crate::notices::open(record, policy, person, app, package.cloned())?;
        opened
            .host()
            .root_of(app)
            .map(drop)
            .map_err(|error| format!("{app}'s root is not made: {error}"))
    }

    fn notices(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        person: &str,
        app: &str,
        package: Option<&Package>,
    ) -> Result<Vec<Raised>, String> {
        let opened = crate::notices::open(record, policy, person, app, package.cloned())?;
        crate::notices::raised(&opened, person)
    }

    fn notice_seen(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        person: &str,
        app: &str,
        package: Option<&Package>,
        doc: &str,
    ) -> Result<(), String> {
        let opened = crate::notices::open(record, policy, person, app, package.cloned())?;
        crate::notices::seen(&opened, person, doc)
    }

    fn act_on(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        person: &str,
        (app, package): (&str, Option<&Package>),
        opens: (&str, &str),
        action: &str,
    ) -> Result<(), String> {
        let opened = crate::notices::open(record, policy, person, app, package.cloned())?;
        let at = ResourceRef::parse_id(opens.1, opens.0)
            .ok_or_else(|| format!("`{}` names no resource", opens.1))?;
        crate::notices::choose_on(&opened, person, &at, action)
    }

    fn wakeups(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        (person, device): (&str, &str),
        app: &str,
        package: Option<&Package>,
        now_s: i64,
    ) -> Result<Vec<Wakeup>, String> {
        let opened = crate::notices::open(record, policy, person, app, package.cloned())?;
        Ok(crate::notices::wakeups(&opened, person, device, now_s))
    }

    fn notice_action(
        &self,
        record: Record,
        policy: Option<Arc<WorkspacePolicy>>,
        person: &str,
        app: &str,
        package: Option<&Package>,
        doc: &str,
        action: &str,
    ) -> Result<(), String> {
        let opened = crate::notices::open(record, policy, person, app, package.cloned())?;
        crate::notices::choose(&opened, person, doc, action)
    }
}
