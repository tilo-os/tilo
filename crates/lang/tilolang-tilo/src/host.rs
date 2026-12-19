//! [`Host`] — the tilolang runtime wired to the platform, without any UI.
//!
//! A host owns one [`Runtime`] over a [`ResourceStore`] and the platform's [`TiloAuthority`]. It
//! compiles and loads packages, keeps their record schemas registered, opens a package's root
//! resource (`root T`, one per workspace) through the default view of its type, and plans api
//! invocations into [`DynAction`]s. The
//! window widget in `tilolang-process` drives it; so do the collaboration tests, with no window.
//!
//! The runtime is single-threaded. The closures the action api calls are `Send + Sync`, so they
//! hold a [`HostHandle`]: an id that finds its host in a thread-local registry, on the thread
//! that built it. A call from another thread is refused with a message.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value as Json;
use tilolang::{IdsLock, PackageMeta};
use tilolang_runtime::ids::AppId;
use tilolang_runtime::meta::{Meta, Ty, parse_ty};
use tilolang_runtime::store::Store as _;
use tilolang_runtime::value::{ResourceRef, Value, from_json};
use tilolang_runtime::{
    Actor, InvokeOutcome, ModuleHash, PackageId, Reading, Runtime, RuntimeError, StoreError,
    ViewInstance,
};

use crate::action::{Authorship, DynAction};
use crate::authority::TiloAuthority;
use crate::clock::system_time;
use crate::meta::MetaExt as _;
use crate::publish::{Caller, PlanRequest, Planner};
use crate::resources::{ResourceStore, Turn};
use crate::schema::lookup;
use tilo_action_policy::MemberAccess;

/// An action's arguments as it runs them, and as its invocation records them; `None` when the
/// line a person typed names no item, so the action does not run.
type PlannedArgs = Option<(Vec<Value>, serde_json::Map<String, Json>)>;

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("{0}")]
    Compile(String),
    #[error("{0}")]
    Runtime(#[from] RuntimeError),
    #[error("{0}")]
    Store(#[from] StoreError),
    #[error("{0}")]
    NotFound(String),
}

/// What an app says of one of its actions on one resource now: what it is called there, the
/// icon beside it, and whether it can run on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offered {
    /// What the app calls the action on this resource, for one whose presentation follows its
    /// target (`label: if t.done { "Reopen" } else { "Complete" }`); `None` for one offered as
    /// its package publishes it.
    pub label: Option<String>,
    /// The icon name its presentation gives there.
    pub icon: Option<String>,
    /// Whether it can run on the resource now, and why not; `None` when the app keeps nothing
    /// its target decides, and offers it as it is.
    pub availability: Option<tilo_actions::Availability>,
}

#[derive(Clone, Copy)]
enum OfferScope {
    Presentation,
    WithAvailability,
}

/// What reading `a` and `b` read of the workspace, each field once ([`Reading`]).
fn merged(a: Reading, b: Reading) -> Reading {
    let mut reads = a.reads;
    reads.extend(b.reads);
    reads.sort_unstable();
    reads.dedup();
    Reading {
        reads,
        beyond: a.beyond || b.beyond,
    }
}

/// A loaded package.
#[derive(Clone, Debug)]
pub struct Package {
    pub meta: Meta,
    pub id: PackageId,
    /// The ids lock after compiling, to write back next to the source.
    pub ids: String,
    /// The compiled module, its metadata embedded: what another runtime loads to draw this
    /// package's resources through its own views ([`Host::load_foreign_package`]).
    pub wasm: std::sync::Arc<[u8]>,
}

impl Package {
    /// The view the launcher opens and the type of the resource it opens it over: the root and
    /// view the app's header declares (`window: shell_settings for Shell`), else the package's
    /// first root type (`root T`) and the default view declared for it.
    #[must_use]
    pub fn main(&self) -> Option<(String, String)> {
        self.meta.window_opening()
    }

    /// The view a page of the app shows and the type of the resource it opens it over: the
    /// package's whole-screen view (`screen "Desktop shell"`) over the root it draws, else
    /// [`Self::main`]. A page fills a whole browser tab, as a screen fills a display; a window of
    /// the app shows what [`Self::main`] names.
    #[must_use]
    pub fn page(&self) -> Option<(String, String)> {
        self.meta.page_opening()
    }

    /// The type id of the root `name` names: a named root (`root notes: Notes`), or a root by
    /// its type's name or id. `None` when the package declares no such root.
    #[must_use]
    pub fn root_type(&self, name: &str) -> Option<String> {
        if let Some(named) = self.meta.named_roots.iter().find(|root| root.name == name) {
            return Some(named.ty.clone());
        }
        self.meta
            .roots
            .iter()
            .find(|ty| {
                **ty == name
                    || self
                        .meta
                        .types
                        .iter()
                        .any(|t| t.id == **ty && t.name == name)
            })
            .cloned()
    }

    /// The id of the view `name` names: its declared name, or its id. `None` when the package
    /// declares no such view.
    #[must_use]
    pub fn view_id(&self, name: &str) -> Option<String> {
        self.meta
            .views
            .iter()
            .find(|view| view.name == name || view.id == name)
            .map(|view| view.id.clone())
    }
}

/// What one settle of the declared effects did ([`Host::settle_effects`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EffectsSettled {
    /// How many changes it wrote, each queued for the API.
    pub written: usize,
    /// It marked an effect as being handed over, or the sink could not take one, which a
    /// settle yet to come hands over: whoever settles owes another settle, without waiting for
    /// anything else to happen.
    pub owes_settle: bool,
}

/// The root of a package a view opens over, and the view itself, each chosen by name: a package
/// with more than one root (the shell's `Shell` and its `Layout`) says which layer a view
/// is, rather than taking the first root. `None`s take the package's first root and that
/// type's default view, as the launcher opens an app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RootView {
    /// The root, by a named root's name or by its type's name or id.
    pub root: Option<String>,
    /// The view, by its declared name or id.
    pub view: Option<String>,
}

/// What a stopped run waits on before it goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Awaits {
    /// The answer to the invocation the child call went out under, as [`Runtime::answer_call`]
    /// resumes the run with it.
    Call(String),
    /// The end of the job the device runs, by its path (`engine.wait`), as
    /// [`Runtime::job_ended`] runs the run on once it ended.
    Job(String),
}

/// A call a run made through the dispatch and waits on: the invocation it went out under, and
/// the run that waits, when the action it was made in runs as one (`None` for a press, whose
/// call the dispatch runs on its own).
pub struct Waiting {
    /// What it waits on: the child call it made, or the end of a job it started.
    pub on: Awaits,
    /// The run that waits on the answer; `None` when the call is the whole of the work.
    pub run: Option<tilolang_runtime::ids::RunId>,
}

pub(crate) struct HostInner {
    handle: u64,
    runtime: Runtime,
    store: ResourceStore,
    authority: TiloAuthority,
    /// The store's reader decision for this workspace, as the runtime's own member reads answer.
    pub(crate) record_reads: std::sync::Arc<crate::members::MemberRecordReads>,
    viewer: Actor,
    packages: RefCell<Vec<Rc<Package>>>,
    /// The calls carried plans wait on, each for its embedder to register and answer.
    pub(crate) suspended: RefCell<std::collections::VecDeque<Waiting>>,
    /// What the run of the action being planned stopped at, for its embedder to register once the
    /// plan is the change the document commits ([`Self::plan`]).
    stopped: RefCell<Option<Waiting>>,
    /// What each action's plan last returned, by the action: the value its invocation returns,
    /// a resource as the reference it made. Publishing what an app offers plans every action, so
    /// one place for the last would give one action another's value; each is kept by its action
    /// and taken when that action's value is asked for ([`Host::take_returned`]).
    returned: RefCell<HashMap<String, Value>>,
    /// When the packages' triggers next have something to run.
    triggers: crate::triggers::Schedule,
    /// Whether a migration waits for its turn: another device runs it, or none may yet
    /// ([`Host::migrate`]). Time can end this wait, so a window asks again a little later.
    migrations_wait: Cell<bool>,
    /// Whether a retired field waits for the workspace to run the build that retires it: a window
    /// asks again on the move that brings it, never on every frame.
    retire_waits: Cell<bool>,
    /// Whether a retired field waits for the store's answer on its way: a window asks again on
    /// that answer, which no move ends and no time brings.
    retire_answer_waits: Cell<bool>,
    /// The apps whose retired fields the store refused: the host says so once for each and
    /// leaves them as they stand until that app is opened again, rather than asking on every
    /// move.
    retire_refused: RefCell<BTreeSet<String>>,
    /// The outside effects a pass could not settle, as they stood, by id: the sink generation
    /// they were tried with and the effects' ids. A rule refusal is final, so they are not
    /// written for on every pass; a sink that can now take them asks once more
    /// ([`Host::settle_effects`]).
    effects_refused: RefCell<Option<(u64, Vec<String>)>>,
    /// What moved in the store since a settle was refused: a person's write or a change another
    /// device made asks the workspace for the waiting effects once more
    /// ([`Host::settle_effects`]).
    effects_watch: crate::resources::Watch,
    /// Whether the next plan is the run of an invocation the document applies next
    /// ([`Host::carrying_out`]): what it writes stays, as the change the document commits.
    carried: Cell<bool>,
    /// The person and policy the runtime's members were last given from ([`Host::follow_members`]).
    pub(crate) members_from: RefCell<Option<crate::members::MembersFrom>>,
    /// What moved in the store since the workspace's members' resource was last read
    /// ([`Host::read_workspace_members`]).
    pub(crate) members_watch: crate::resources::Watch,
    /// Whether the workspace's members' resource is read again at the next follow: a change of
    /// the policy or a member action of this host's may have moved it.
    pub(crate) members_stale: Cell<bool>,
    /// Whether the reading of the workspace's members' resource moved since an embedder last
    /// took it: what tells a view that reads a name that the person it names moved, whoever
    /// followed the reading in between ([`Host::follow_members`]).
    pub(crate) members_named_moved: Cell<bool>,
    /// The members its last read of the workspace's members' resource named, by id, with what
    /// the workspace says of each: what a view calls people and wears their colours by.
    pub(crate) member_rows:
        RefCell<Rc<std::collections::HashMap<collab_types::MemberId, collab_types::Member>>>,
    /// Whether a reading of the workspace's members' resource has arrived: a workspace's
    /// members' record is published by its governance, and until this host read one it is no
    /// emptiness to read, so a trigger that may tell the members waits for it.
    pub(crate) members_known: Cell<bool>,
    /// Whether this host has asked its store for the workspace's members while no reading had
    /// arrived: it asks once, and then waits for the store's notice that the record moved.
    pub(crate) members_asked: Cell<bool>,
    /// Whether the last read of the workspace's members found nobody and has already asked the
    /// store once more for the record as it stands: an absent reading re-reads once, and then
    /// waits for the record's own move rather than polling it.
    pub(crate) members_reread: Cell<bool>,
    /// Whether this host is a window's ([`Host::as_window`]): it keeps no policy, since its device
    /// decides, yet it is in that device's workspace, so its members are known only once read.
    pub(crate) window: Cell<bool>,
    /// Whether the workspace's members come to this host as a reading its embedder publishes
    /// ([`Host::let_members_be_read_elsewhere`](crate::members::Host::let_members_be_read_elsewhere)):
    /// a window whose store is not the workspace whose people it shows, as the shell's is.
    pub(crate) members_elsewhere: Cell<bool>,
    /// Where the workspace's content is read from, when its embedder has one
    /// ([`Host::follow_content`](crate::content::Host::follow_content)).
    pub(crate) content_source: RefCell<Option<crate::content::ContentSource>>,
}

thread_local! {
    static LIVE: RefCell<HashMap<u64, Weak<HostInner>>> = RefCell::new(HashMap::new());
}

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

impl Drop for HostInner {
    fn drop(&mut self) {
        let handle = self.handle;
        let _ = LIVE.try_with(|live| live.borrow_mut().remove(&handle));
    }
}

/// The tilolang runtime on the platform. Clones share one runtime.
#[derive(Clone)]
pub struct Host {
    pub(crate) inner: Rc<HostInner>,
}

/// What the API's closures hold in place of the host: see the module docs.
#[derive(Clone)]
pub struct HostHandle {
    id: u64,
    caller: Option<Arc<crate::publish::CallerSource>>,
}

impl std::fmt::Debug for HostHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostHandle")
            .field("id", &self.id)
            .field("caller", &self.caller.is_some())
            .finish()
    }
}

impl HostHandle {
    /// This handle, planning for whoever `source` says is invoking.
    #[must_use]
    pub fn with_caller(
        mut self,
        source: impl Fn() -> Option<Caller> + Send + Sync + 'static,
    ) -> Self {
        self.caller = Some(Arc::new(source));
        self
    }
}

impl HostHandle {
    /// What a job's `done:` or `progress:` runs, as the app publishes it: `handler` (as the
    /// runtime wrote it, [`tilolang_runtime::value::job_handler_to_json`]) as
    /// `{resource, action, arguments}`, the action `app` publishes on the resource its first
    /// argument is, with each other argument by its parameter's name and the job's own left as
    /// `{"$job": null}`, which the device fills with the job's record when it runs it.
    ///
    /// # Errors
    ///
    /// The handler is no action `app` publishes on a resource: a scenario's, another app's, or one
    /// whose first argument is no resource. The words say so to the person.
    pub fn published_handler(&self, app: &str, handler: &Json) -> Result<Json, String> {
        with_host(self.id, |host| published_handler(host, app, handler))
    }

    /// Whether `action` of `app`, by the name it publishes or its id, waits on a job it starts
    /// (`engine.wait`, [`tilolang::meta::ActionMeta::waits`]): its run answers the invocation once
    /// the job ended.
    #[must_use]
    pub fn waits(&self, app: &str, action: &str) -> bool {
        with_host(self.id, |host| {
            Ok(host.package_of(app).is_ok_and(|package| {
                package.meta.actions.iter().any(|declared| {
                    declared.waits
                        && (declared.id == action
                            || crate::meta::published_name(declared) == action)
                })
            }))
        })
        .unwrap_or(false)
    }
}

/// [`HostHandle::published_handler`] over the packages `host` runs.
fn published_handler(host: &HostInner, app: &str, handler: &Json) -> Result<Json, String> {
    const SLOT: &str = "$job";
    let call = tilolang_runtime::value::job_handler_call(handler, &Value::Unit)?;
    let slots: Vec<bool> = handler
        .get("args")
        .and_then(Json::as_array)
        .map(|args| args.iter().map(|arg| arg.get(SLOT).is_some()).collect())
        .unwrap_or_default();
    let packages = host.packages.borrow();
    let refused = || {
        "What runs when the job moves or ends must be one of this app's own actions on one of \
         its resources."
            .to_owned()
    };
    let package = packages
        .iter()
        .find(|package| package.meta.app == app)
        .ok_or_else(refused)?;
    let declared = package
        .meta
        .actions
        .iter()
        .find(|action| action.id == call.action && !action.scenario)
        .ok_or_else(refused)?;
    let Some(Value::Ref(on)) = call.args.first() else {
        return Err(refused());
    };
    let owner = |other: &str| {
        packages
            .iter()
            .find(|package| package.meta.app == other)
            .map(|package| package.meta.clone())
            .ok_or_else(|| format!("no package of {other} runs here"))
    };
    let mut arguments = serde_json::Map::new();
    for (at, (param, value)) in declared.params.iter().zip(&call.args).enumerate().skip(1) {
        let argument = if slots.get(at).copied().unwrap_or(false) {
            serde_json::json!({ SLOT: null })
        } else {
            let ty = parse_ty(&param.ty, app)?;
            argument_json(&owner, &package.meta, value, &ty)?
        };
        arguments.insert(param.name.clone(), argument);
    }
    Ok(serde_json::json!({
        "resource": crate::call::address_of(app, &on.target),
        "action": declared.name,
        "arguments": arguments,
    }))
}

fn with_host<T>(id: u64, run: impl FnOnce(&HostInner) -> Result<T, String>) -> Result<T, String> {
    let host = LIVE
        .with(|live| live.borrow().get(&id).and_then(Weak::upgrade))
        .ok_or_else(|| "the tilolang host is not running on this thread".to_owned())?;
    run(&host)
}

impl Planner for HostHandle {
    fn plan(&self, request: &PlanRequest<'_>) -> Result<DynAction, String> {
        with_host(self.id, |host| host.plan(request))
    }

    fn caller(&self) -> Option<Caller> {
        self.caller.as_ref().and_then(|source| source())
    }
}

pub(crate) fn value_of(
    host: &HostInner,
    meta: &Meta,
    json: &Json,
    ty: &str,
) -> Result<Value, String> {
    value_of_ty(host, meta, json, &parse_ty(ty, &meta.app)?)
}

/// The value of the type `ty` an argument given as `json` stands for, as the API publishes the
/// parameter ([`crate::surface::published_param`]): a document by the catalogue's reference to it
/// (or its resource id), a plain enum by the name of its case, an actor as the workspace
/// target it is, lists and options as plain JSON. A value encoded as the runtime stores it
/// ([`from_json`]) is taken as it is.
fn value_of_ty(host: &HostInner, meta: &Meta, json: &Json, ty: &Ty) -> Result<Value, String> {
    match (ty, json) {
        // A job, as its device records it: what a `done:` or `progress:` handler is handed when
        // the device runs it as the app's published action.
        (Ty::Record(key), Json::Object(_))
            if key.app == tilolang::host::HOST_APP && key.name == "Job" =>
        {
            Ok(tilolang_runtime::host_work::job_value(json))
        }
        (Ty::Record(key), _) => {
            // A parameter may be a type of another app of the workspace: one this host runs, or one
            // it reads a document of (Today's cleanup over the Tasks list it shows). A document of an
            // app this host does not run is read through its own description, and its type is the
            // `<app>#<Type>` a reading is kept under.
            let (kind, type_id) = if key.app == meta.app {
                let declared = meta
                    .type_named(&key.name)
                    .ok_or_else(|| format!("unknown type `{}`", key.name))?;
                (meta.kind_of(&declared.name), declared.id.clone())
            } else if let Some(declared) = host.package_of(&key.app).ok().and_then(|owner| {
                owner
                    .meta
                    .type_named(&key.name)
                    .map(|named| named.id.clone())
            }) {
                (format!("tl.{}.{}", key.app, key.name), declared)
            } else {
                (
                    format!("tl.{}.{}", key.app, key.name),
                    format!("{}#{}", key.app, key.name),
                )
            };
            let text = match json {
                Json::String(text) => text.as_str(),
                Json::Object(reference) => {
                    if reference.get("kind").and_then(Json::as_str) != Some(kind.as_str()) {
                        return Err(format!("a {} is a resource of kind `{kind}`", key.name));
                    }
                    reference
                        .get("id")
                        .and_then(Json::as_str)
                        .ok_or_else(|| format!("a {} reference names its id", key.name))?
                }
                _ => return Err(format!("a {} is given by a reference to it", key.name)),
            };
            // The published id of the resource (`tl:<app>:<id>`), or the id inside the app.
            let id = text
                .strip_prefix(&crate::naming::resource_id(&key.app, ""))
                .unwrap_or(text);
            let target = ResourceRef::parse_id(id, type_id)
                .ok_or_else(|| format!("`{text}` is not a resource id"))?;
            Ok(Value::resource(&target))
        }
        (Ty::Enum(key), Json::String(case)) if key.app == meta.app => {
            let declared = meta
                .enums
                .iter()
                .find(|declared| declared.name == key.name)
                .ok_or_else(|| format!("unknown enum `{}`", key.name))?;
            let variant = declared
                .variants
                .iter()
                .find(|variant| variant.name == *case || variant.id == *case)
                .filter(|variant| variant.fields.is_empty())
                .ok_or_else(|| format!("`{case}` is not a case of {}", key.name))?;
            Ok(Value::Enum(tilolang_runtime::value::EnumValue {
                ty: declared.id.clone(),
                variant: variant.id.clone(),
                fields: std::collections::BTreeMap::new(),
            }))
        }
        (Ty::Actor, Json::Object(target)) if target.len() == 1 => actor_value(json),
        // Rich text given as text: its lines as paragraphs.
        (Ty::RichText, Json::String(text)) => Ok(Value::Rich(
            tilolang_runtime::rich::RichValue::from_text(text),
        )),
        (Ty::Option(inner), _) => optional_value(host, meta, json, inner),
        (Ty::List(inner) | Ty::Set(inner) | Ty::Collection(inner), Json::Array(items)) => items
            .iter()
            .map(|item| value_of_ty(host, meta, item, inner))
            .collect::<Result<_, _>>()
            .map(Value::List),
        (Ty::Tuple(types), Json::Array(items)) if types.len() == items.len() => types
            .iter()
            .zip(items)
            .map(|(ty, item)| value_of_ty(host, meta, item, ty))
            .collect::<Result<_, _>>()
            .map(Value::Tuple),
        // The runtime's own encoding of a file (`{"file": {…}}`), which an invocation records and
        // a task's call carries, or the object a caller hands in (`{"content", "name", "media",
        // "size"}`), which the action's published parameter declares ([`file_value`]).
        (Ty::File, Json::Object(object)) if object.len() == 1 && object.contains_key("file") => {
            from_json(json)
        }
        (Ty::File, Json::Object(_)) => file_value(json),
        (Ty::Float, Json::Number(number)) => number
            .as_f64()
            .map(Value::Float)
            .ok_or_else(|| "number out of range".to_owned()),
        (Ty::Time, Json::String(text)) => time_value(text),
        (Ty::Duration, _) => duration_value(json),
        // A JSON document is taken as it was given, whatever its shape.
        (Ty::Json, _) => Ok(Value::Json(Box::new(json.clone()))),
        // A union of documents: the reference's kind says which of them it is.
        (Ty::Union(keys), _) => union_value(host, meta, json, keys),
        _ => from_json(json),
    }
}

fn optional_value(host: &HostInner, meta: &Meta, json: &Json, inner: &Ty) -> Result<Value, String> {
    match (inner, json) {
        (_, Json::Null) => Ok(Value::none()),
        (Ty::Time, Json::Object(encoded)) => match (encoded.get("some"), encoded.get("none")) {
            (Some(Json::String(text)), None) if encoded.len() == 1 => {
                time_value(text).map(Value::some)
            }
            (None, Some(Json::Null)) if encoded.len() == 1 => Ok(Value::none()),
            _ => Err("Expected an optional time.".into()),
        },
        (_, Json::Object(encoded))
            if encoded.contains_key("some") || encoded.contains_key("none") =>
        {
            from_json(json)
        }
        _ => Ok(Value::some(value_of_ty(host, meta, json, inner)?)),
    }
}

/// Published date-time arguments name instants. Convert once, before the app
/// compares, saves or reads a Time in the person's zone. The language holds
/// whole UTC seconds, so never round a reminder or clamp a leap second.
fn time_value(text: &str) -> Result<Value, String> {
    if !tilo_actions::params::looks_like_rfc3339(text) {
        return Err("Expected an RFC 3339 timestamp with a time zone.".into());
    }
    if text.get(17..19) == Some("60") {
        return Err("Use a whole second from 00 to 59 for this time.".into());
    }
    // RFC 3339 leaves precision open. Check every digit before passing a
    // whole second to Jiff, including digits beyond nanosecond precision.
    let whole;
    let text = if let Some((second, fraction)) = text.split_once('.') {
        let zone = fraction.trim_start_matches('0');
        if zone.starts_with(|c: char| c.is_ascii_digit()) {
            return Err("Use a whole second for this time.".into());
        }
        whole = format!("{second}{zone}");
        &whole
    } else {
        text
    };
    // The same Timestamp range is needed downstream by Core::local_wall.
    // Test the instant, not the calendar day written in the caller's zone.
    let instant = text.parse::<jiff::Timestamp>().map_err(|_| {
        "This time is outside the supported range for local calendar conversion.".to_owned()
    })?;
    let utc = instant.to_string();
    tilolang::types::check_time(&utc)?;
    Ok(Value::Text(utc))
}

/// An actor as arguments name one: a member (`{"person": id}`), else an actor as values carry
/// one.
fn actor_value(json: &Json) -> Result<Value, String> {
    match serde_json::from_value::<tilolang_runtime::ids::MemberId>(json.clone()) {
        Ok(member) => Ok(Value::Actor(Actor::Member(member))),
        Err(_) => from_json(json).and_then(|value| match value {
            Value::Actor(actor) => Ok(Value::Actor(actor)),
            _ => Err("an actor is a person or an agent".to_owned()),
        }),
    }
}

/// A file as a caller hands one in: the content reference a put answered, and what the file is
/// (`{"content", "name", "media", "size"}`), which is what an action's file answer gives back
/// ([`answer_json`]).
fn file_value(json: &Json) -> Result<Value, String> {
    tilolang_runtime::blob::file_from_json(json).map(|file| Value::File(Rc::new(file)))
}

/// Whole seconds for a `Duration` parameter, bare or in the boxed scalar form (`{"some": N}`)
/// that a view event or recorded value keeps until `marshal` unboxes it, matching `Int`.
fn duration_value(json: &Json) -> Result<Value, String> {
    let invalid = || "a duration is a whole number of seconds".to_owned();
    match json {
        Json::Number(number) => number.as_i64().map(Value::Int).ok_or_else(invalid),
        Json::Object(encoded) if encoded.len() == 1 => match encoded.get("some") {
            Some(Json::Number(number)) => number
                .as_i64()
                .map(|secs| Value::some(Value::Int(secs)))
                .ok_or_else(invalid),
            _ => Err(invalid()),
        },
        _ => Err(invalid()),
    }
}

/// The document of one of the types `keys` that the reference `json` names by its kind.
fn union_value(
    host: &HostInner,
    meta: &Meta,
    json: &Json,
    keys: &[tilolang_runtime::meta::TypeKey],
) -> Result<Value, String> {
    let Json::Object(reference) = json else {
        return Err(format!(
            "a {} is given by a reference naming its kind",
            union_label(keys)
        ));
    };
    let kind = reference.get("kind").and_then(Json::as_str);
    let key = keys
        .iter()
        .find(|key| Some(crate::surface::resource_type(key).as_str()) == kind)
        .ok_or_else(|| {
            format!(
                "a {} is a resource of kind {}, not {}",
                union_label(keys),
                keys.iter()
                    .map(crate::surface::resource_type)
                    .collect::<Vec<_>>()
                    .join(" or "),
                kind.unwrap_or("none")
            )
        })?;
    value_of_ty(host, meta, json, &Ty::Record(key.clone()))
}

fn union_label(keys: &[tilolang_runtime::meta::TypeKey]) -> String {
    keys.iter()
        .map(|key| key.name.as_str())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// `meta` as a runtime that does not run its app loads it: each of its roots (`root Mail`,
/// `root notes: Notes`) named as the resource its app publishes it as, the root's document
/// (`root-<type id>`) by its published id. A root it names already is left as it is.
fn published_roots(meta: &Meta) -> Meta {
    let mut meta = meta.clone();
    let device_roots = meta.device_roots.clone();
    meta.roots.retain(|ty| !device_roots.contains(ty));
    for ty in meta.roots.clone() {
        let published = crate::naming::resource_id(&meta.app, &format!("root-{ty}"));
        if let Some(named) = meta.named_roots.iter_mut().find(|root| root.ty == ty) {
            named.published.get_or_insert(published);
        } else {
            // An unnamed root (`root Mail`) is reached by its type alone; its name here
            // is its type's, which no `alias.name` of another package's code reaches.
            let name = meta
                .types
                .iter()
                .find(|declared| declared.id == ty)
                .map_or_else(|| ty.clone(), |declared| declared.name.clone());
            meta.named_roots.push(tilolang::meta::NamedRootMeta {
                name,
                ty,
                published: Some(published),
                device: false,
            });
        }
    }
    meta
}

/// The published id of every resource `value` names, in the order it names them: what an
/// invocation's output lists as the resources it made or revealed, each as its app publishes it
/// (`tl:<app>:<id>`). `app_of` names the app whose package declares a resource's type; `app` is
/// the app the action ran in, for a type no package here declares.
fn resources_named(
    value: &Value,
    app: &str,
    app_of: &dyn Fn(&str) -> Option<String>,
    out: &mut Vec<String>,
) {
    match value {
        Value::Ref(made) => {
            let owner = app_of(&made.target.ty).unwrap_or_else(|| app.to_owned());
            out.push(crate::naming::resource_id(&owner, &made.target.id_string()));
        }
        Value::List(items) | Value::Tuple(items) => {
            for item in items {
                resources_named(item, app, app_of, out);
            }
        }
        Value::Opt(Some(inner)) => resources_named(inner, app, app_of, out),
        _ => {}
    }
}

/// How each resource `value` names reads, by its id: `title` of each reference in it.
fn titles_named(
    value: &Value,
    title: &dyn Fn(&ResourceRef) -> String,
    out: &mut HashMap<String, String>,
) {
    match value {
        Value::Ref(named) => {
            out.entry(named.target.id_string())
                .or_insert_with(|| title(&named.target));
        }
        Value::List(items) | Value::Tuple(items) => {
            for item in items {
                titles_named(item, title, out);
            }
        }
        Value::Opt(Some(inner)) => titles_named(inner, title, out),
        _ => {}
    }
}

/// `answer` with each resource reference in it labelled as `titles` reads its id.
fn titled(answer: &mut Json, titles: &HashMap<String, String>) {
    match answer {
        Json::Array(items) => items.iter_mut().for_each(|item| titled(item, titles)),
        Json::Object(fields) => {
            let title = match (fields.get("kind"), fields.get("id").and_then(Json::as_str)) {
                (Some(_), Some(id)) => titles.get(id).cloned(),
                _ => None,
            };
            if let (Some(title), Some(Json::String(label))) = (title, fields.get_mut("label"))
                && label.is_empty()
            {
                *label = title;
            }
            fields.values_mut().for_each(|field| titled(field, titles));
        }
        _ => {}
    }
}

/// A plain enum's case by its name, or an enum with payloads encoded whole: what an action's
/// parameter of the enum `key` of `meta` takes for `chosen`, which `value` holds.
fn enum_json(
    meta: &Meta,
    key: &tilolang_runtime::meta::TypeKey,
    chosen: &tilolang_runtime::value::EnumValue,
    value: &Value,
) -> Result<Json, String> {
    let declared = meta
        .enums
        .iter()
        .find(|declared| declared.name == key.name)
        .ok_or_else(|| format!("unknown enum `{}`", key.name))?;
    let plain = declared
        .variants
        .iter()
        .all(|variant| variant.fields.is_empty());
    match declared
        .variants
        .iter()
        .find(|variant| variant.id == chosen.variant)
    {
        Some(variant) if plain => Ok(Json::String(variant.name.clone())),
        Some(_) => tilolang_runtime::value::to_json(value),
        None => Err(format!(
            "`{}` is not a case of {}",
            chosen.variant, key.name
        )),
    }
}

/// What an action answered, in the API's JSON: as [`argument_json`] gives its value, except a
/// file, which is answered by the reference to its content and what it is, the way a caller passes
/// one in (`{"content": "tilo.content:<reference>", "name", "media", "size"}`), so a caller reads
/// the bytes or hands the file on to an action that takes one.
fn answer_json(
    owner: &dyn Fn(&str) -> Result<Meta, String>,
    meta: &Meta,
    value: &Value,
    ty: &Ty,
) -> Result<Json, String> {
    match (ty, value) {
        (Ty::File, Value::File(file)) => {
            let content = tilo_actions::content_resource(&file.hash).ok_or_else(|| {
                format!(
                    "the file {} the action answered holds no content",
                    file.name
                )
            })?;
            let mut answered = serde_json::json!({
                "content": content,
                "name": file.name,
                "media": file.media,
            });
            if file.size >= 0
                && let Some(fields) = answered.as_object_mut()
            {
                fields.insert("size".to_owned(), Json::from(file.size));
            }
            Ok(answered)
        }
        (Ty::Option(_), Value::Opt(None)) => Ok(Json::Null),
        (Ty::Option(inner), Value::Opt(Some(present))) => answer_json(owner, meta, present, inner),
        (Ty::Option(inner), present) => answer_json(owner, meta, present, inner),
        (Ty::List(inner) | Ty::Set(inner) | Ty::Collection(inner), Value::List(items)) => items
            .iter()
            .map(|item| answer_json(owner, meta, item, inner))
            .collect::<Result<Vec<_>, _>>()
            .map(Json::Array),
        _ => argument_json(owner, meta, value, ty),
    }
}

/// The argument `value` of the type `ty`, as the API takes it: in the shape the action's
/// published parameter declares ([`crate::surface::published_param`]), which the broker binds
/// before it delivers, and which [`value_of`] reads back as the same value. A document by the
/// catalogue's reference to it, of its own type, so a union or a type of another app says which
/// it is; a plain enum by its case's name; an actor as the workspace target it is; an option
/// as its value, or null; lists and tuples item by item; rich text as its text, or encoded
/// whole when it holds more than text. `owner` finds the package of an app the type names.
#[allow(
    clippy::too_many_lines,
    reason = "one arm per kind of type, each saying its shape on the API"
)]
pub fn argument_json(
    owner: &dyn Fn(&str) -> Result<Meta, String>,
    meta: &Meta,
    value: &Value,
    ty: &Ty,
) -> Result<Json, String> {
    use tilolang_runtime::value::to_json;
    let reference = |key: &tilolang_runtime::meta::TypeKey,
                     target: &ResourceRef|
     -> Result<Option<Json>, String> {
        let found = if key.app == meta.app {
            meta.type_named(&key.name).cloned()
        } else {
            owner(&key.app)?.type_named(&key.name).cloned()
        };
        let declared = found.ok_or_else(|| format!("unknown type `{}`", key.name))?;
        let matches_ty = declared.id == target.ty
            || target.ty == format!("{}#{}", key.app, declared.name)
            || target.ty == format!("{}#{}", key.app, declared.id);
        Ok(matches_ty.then(|| {
            serde_json::json!({
                "app": key.app,
                "kind": crate::surface::resource_type(key),
                "id": target.id_string(),
                "label": "",
            })
        }))
    };
    match (ty, value) {
        (Ty::Record(key), Value::Ref(r)) => reference(key, &r.target)?
            .ok_or_else(|| format!("the resource {} is no {}", r.target.id_string(), key.name)),
        (Ty::Union(keys), Value::Ref(r)) => {
            for key in keys {
                if let Some(json) = reference(key, &r.target)? {
                    return Ok(json);
                }
            }
            Err(format!(
                "the resource {} is no {}",
                r.target.id_string(),
                union_label(keys)
            ))
        }
        (Ty::Option(_), Value::Opt(None)) => Ok(Json::Null),
        (Ty::Option(inner), Value::Opt(Some(present))) => {
            argument_json(owner, meta, present, inner)
        }
        (Ty::Option(inner), present) => argument_json(owner, meta, present, inner),
        (Ty::List(inner) | Ty::Set(inner) | Ty::Collection(inner), Value::List(items)) => items
            .iter()
            .map(|item| argument_json(owner, meta, item, inner))
            .collect::<Result<_, _>>()
            .map(Json::Array),
        (Ty::Tuple(types), Value::Tuple(items)) if types.len() == items.len() => types
            .iter()
            .zip(items)
            .map(|(ty, item)| argument_json(owner, meta, item, ty))
            .collect::<Result<_, _>>()
            .map(Json::Array),
        // A scalar a view carried from an event is boxed until it reaches the action it is passed
        // to; the API takes the plain value `published_param` declares.
        (ty, Value::Opt(Some(present))) if ty.is_scalar() => {
            argument_json(owner, meta, present, ty)
        }
        // A flag travels as the integer the guest boxed it as.
        (Ty::Bool, Value::Int(n)) => Ok(Json::Bool(*n != 0)),
        // A plain enum's parameter chooses among its cases by name
        // ([`crate::surface::published_param`]); one with payloads takes the value encoded.
        (Ty::Enum(key), Value::Enum(chosen)) if key.app == meta.app => {
            enum_json(meta, key, chosen, value)
        }
        // A record value — one built in the code rather than held in a collection — is data, as
        // `json.encode` writes it: its fields under their names, each as the value it holds.
        (Ty::Record(key), Value::Rec(rec)) => {
            let declared = if key.app == meta.app {
                meta.type_named(&key.name).cloned()
            } else {
                owner(&key.app)?.type_named(&key.name).cloned()
            };
            let declared = declared.ok_or_else(|| format!("unknown type `{}`", key.name))?;
            let fields_of = if key.app == meta.app {
                meta.clone()
            } else {
                owner(&key.app)?
            };
            let mut out = serde_json::Map::new();
            for field in &declared.fields {
                let Some(value) = rec.fields.get(&field.id) else {
                    continue;
                };
                let ty = parse_ty(&field.ty, &key.app)?;
                out.insert(
                    field.name.clone(),
                    argument_json(owner, &fields_of, value, &ty)?,
                );
            }
            Ok(Json::Object(out))
        }
        (Ty::Record(_) | Ty::Union(_), other) => Err(format!(
            "a resource is given by a reference to it, not {}",
            to_json(other).unwrap_or(Json::Null)
        )),
        // A person and rich text as every caller gives them.
        (_, Value::Actor(_) | Value::Rich(_)) => tilolang_runtime::value::to_argument(value),
        // A `json.Value` travels as the document it is: an action called by address receives
        // the arguments object the caller passed, not the runtime's tagged encoding of it.
        (Ty::Json, Value::Json(json)) => Ok((**json).clone()),
        _ => to_json(value),
    }
}

impl HostInner {
    pub(crate) fn admit_agent(&self, caller: &Caller) {
        self.authority
            .admit_agent(&caller.actor, caller.on_behalf_of.as_deref());
        if let Some(run) = &caller.run {
            self.authority.admit_run(&caller.actor, run.clone());
        }
        self.runtime.acts_for(&caller.actor, &caller.principal());
    }

    pub(crate) fn package_of(&self, app: &str) -> Result<Rc<Package>, String> {
        self.packages
            .borrow()
            .iter()
            .find(|package| package.meta.app == app)
            .cloned()
            .ok_or_else(|| format!("no package {app}"))
    }

    /// What `app`'s package declares: one this host runs, or another app's it loaded to show
    /// and call ([`Host::load_foreign_package`]), whose types a call's answer is of.
    fn meta_of(&self, app: &str) -> Result<Meta, String> {
        self.runtime
            .meta_of(app)
            .ok_or_else(|| format!("no package {app}"))
    }

    fn plan(&self, request: &PlanRequest<'_>) -> Result<DynAction, String> {
        // Planning is a trial run: whatever it wrote is dropped before the store sees it, so asking
        // for an action (to describe it, to offer it) never changes the workspace. It runs the
        // action, so it is counted: a frame that shows controls plans none. The run of an
        // invocation the document applies next keeps what it wrote: those writes are the change
        // the document commits, and the action runs once.
        let _phase = tilo_resource::profiling::Phase::start("tl.plan");
        let carried = self.carried.replace(false);
        let checkpoint = self.store.checkpoint();
        let planned = self.plan_in_mirror(request);
        let stopped = self.stopped.take();
        if carried && planned.is_ok() {
            self.store
                .keep(checkpoint)
                .map_err(|error| error.to_string())?;
            self.suspended.borrow_mut().extend(stopped);
        } else {
            self.store.rewind(checkpoint);
        }
        planned
    }

    /// The argument `value` of `param` as an invocation records it: as the API takes it, so
    /// the recorded invocation reads back as it ran ([`argument_json`]).
    fn recorded(
        &self,
        meta: &Meta,
        param: &tilolang::meta::ParamMeta,
        value: &Value,
    ) -> Result<Json, String> {
        argument_json(
            &|app| self.meta_of(app),
            meta,
            value,
            &parse_ty(&param.ty, &meta.app)?,
        )
    }

    /// What `action` returned, for its invocation's value.
    ///
    /// The answer is the action's own: a plan the API made of some other action (publishing a
    /// surface plans each action) writes that action's answer, never this one's, and an
    /// invocation that changed nothing clears only its own. Each answer is taken once
    /// ([`Host::take_returned`]), so one action's plan never answers another's invocation.
    fn returned_by(&self, action: &str, outcome: &InvokeOutcome) {
        let mut returned = self.returned.borrow_mut();
        match outcome {
            // `Unit` is an action that returned nothing, which is no value to give.
            InvokeOutcome::Done(value) if !matches!(value, Value::Unit) => {
                returned.insert(action.to_owned(), value.clone());
            }
            // It waits: what it made is answered when the call it waits on comes back.
            InvokeOutcome::Done(_)
            | InvokeOutcome::Denied
            | InvokeOutcome::Waits { .. }
            | InvokeOutcome::WaitsJob { .. }
            | InvokeOutcome::Asked(_) => {
                returned.remove(action);
            }
        }
    }

    /// Whether the action `action` can run on the published resource `resource` now: whether it
    /// can apply to it where a view offers it at all, and the requirements its target alone
    /// decides, as its app says them, in the person at the window's eyes. `None` when the app
    /// keeps neither, or when one cannot be read.
    ///
    /// Asked of the one resource a caller names, when it names it: an action directory answers
    /// the rows it is asked for, an invoked action is refused before it runs, and a window
    /// published the answer for what it shows, so no surface carries a condition's answer for
    /// every item it holds. `holds_connection` is the caller's
    /// ([`crate::publish::Caller::holds_connection`]), for an invoked action's requirement.
    fn availability(
        &self,
        resource: &str,
        action: &str,
        (who, holds_connection): (&Actor, bool),
    ) -> Option<tilo_actions::Availability> {
        self.offered_reading(
            resource,
            action,
            (who, holds_connection),
            OfferScope::WithAvailability,
        )
        .and_then(|(offered, _)| offered.availability)
    }

    /// What the action `action` offers on the published resource `resource` now, as its app says
    /// it: what it is called there and the icon beside it, when the app presents it per target,
    /// whether it can run on it now — and what reading all of that read of the workspace, so a
    /// caller keeping the answer asks again only when one of those fields moves ([`Reading`]).
    /// `None` when the app presents nothing of the action and keeps no requirement it can
    /// decide, or when one cannot be read.
    fn offered_reading(
        &self,
        resource: &str,
        action: &str,
        (who, holds_connection): (&Actor, bool),
        scope: OfferScope,
    ) -> Option<(Offered, Reading)> {
        // What asking reads of the app's package: the action's declaration and the type of its
        // target. Copied out of the registry by value, not the package: a package is the whole
        // app's compiled metadata, and a window asks this once for each action of each row it
        // shows, so cloning it here would cost more than reading the requirements.
        let (app, has_guard, has_applies, has_present, declared) = {
            let packages = self.packages.borrow();
            let package = packages
                .iter()
                .find(|package| package.meta.actions.iter().any(|held| held.id == action))?;
            let meta = package.meta.actions.iter().find(|held| held.id == action)?;
            let declared = package.meta.target_of(&meta.params)?.id.clone();
            (
                package.meta.app.clone(),
                meta.guard,
                meta.applies,
                meta.present.is_some(),
                declared,
            )
        };
        if !has_guard && !has_applies && !has_present {
            return None;
        }
        let id = resource
            .strip_prefix(&crate::naming::resource_id(&app, ""))
            .unwrap_or(resource);
        let target = ResourceRef::parse_id(id, declared)?;
        if self.store.private_page_item(&target) {
            return None;
        }
        // What deciding the action read: what it shows, what applies decided, and what its
        // requirement did.
        let mut read = Reading::default();
        let mut offered = Offered::default();
        if has_present {
            // What it is called and the icon beside it on this resource, as its presentation
            // gives them now: a menu of a finished task offers "Reopen", not "Complete".
            match self.runtime.presentation_reading(action, &target, who) {
                Ok((presented, read_here)) => {
                    if let Some(presented) = presented {
                        offered.label = presented.label;
                        offered.icon = presented.icon;
                    }
                    read = read_here;
                }
                // A presentation that cannot be read says nothing of the action: it is offered
                // as its package publishes it.
                Err(_) => return None,
            }
        }
        // A directory row describes an action. Checking every requirement here can read the
        // entire collection once per item. Availability is decided separately when asked.
        if matches!(scope, OfferScope::Presentation) {
            return has_present.then_some((offered, read));
        }
        // Where the action cannot apply at all, the offer leaves it out: that reason is the
        // answer, before what it needs to run.
        let decided = |reason: Option<String>| match reason {
            Some(reason) => tilo_actions::Availability::Unavailable {
                code: tilo_actions::Availability::UNMET.to_owned(),
                reason,
            },
            None => tilo_actions::Availability::Available,
        };
        if has_applies {
            match self.runtime.applies_reading(action, &target, who) {
                Ok((Some(reason), applies)) => {
                    offered.availability = Some(decided(Some(reason)));
                    return Some((offered, merged(read, applies)));
                }
                Ok((None, applies)) => read = merged(read, applies),
                // A condition that cannot be read says nothing of the action: it is offered,
                // and refuses with its reason when it runs.
                Err(_) => return None,
            }
        }
        if !has_guard {
            offered.availability = Some(decided(None));
            return Some((offered, read));
        }
        match self
            .runtime
            .refusal_reading(action, &target, who, holds_connection)
        {
            Ok((reason, guard)) => {
                offered.availability = Some(decided(reason));
                Some((offered, merged(read, guard)))
            }
            Err(_) => None,
        }
    }

    /// Run the call the API admitted for `invoker`, made through `through`'s process when it
    /// names one, which the host may have verified is the program launched for its connection. A call the person approved on the system's confirm is the run they answered:
    /// what its own code calls runs on that yes. One they made with a press the host attested
    /// (a palette's row, a menu's item, a shortcut's key) is their act, as a press in the app's
    /// window is: what its own code calls runs, though a rule that asks them first still waits
    /// for their yes. One nobody admitted ([`crate::page::unadmitted`]) is decided as its
    /// caller's. Any other asks again for what asks.
    fn run_admitted(
        &self,
        invoker: &Actor,
        through: Option<tilolang_runtime::Through<'_>>,
        action: (&str, Vec<Value>),
        from: Option<&ResourceRef>,
    ) -> Result<InvokeOutcome, RuntimeError> {
        if crate::page::is_unadmitted() {
            self.runtime
                .invoke_unproven_through(invoker, through, action, from)
        } else if crate::page::approved() {
            self.runtime
                .invoke_approved_through(invoker, through, action, from)
        } else if crate::page::pressed() {
            self.runtime
                .invoke_pressed_through(invoker, through, action, from)
        } else {
            self.runtime
                .invoke_admitted_through(invoker, through, action, from)
        }
    }

    fn plan_in_mirror(&self, request: &PlanRequest<'_>) -> Result<DynAction, String> {
        let package = self.package_of(request.app)?;
        let program = request
            .caller
            .filter(|caller| {
                caller.actor != self.viewer
                    || !crate::page::local_owner(&caller.actor, self.store.serving().as_deref())
            })
            .map(|_| self.store.program_reads());
        if program.is_some()
            && let Some(target) = request
                .resource
                .and_then(|id| ResourceRef::parse_id(id, String::new()))
            && self.store.private_page_item(&target)
        {
            return Err("This page is private".to_owned());
        }
        // An edit of a field an action settles is that action, given the value.
        if let Some(settled) = self.settled_plan(&package, request)? {
            return Ok(settled);
        }
        // The runtime sees the invoker the API admitted: an agent's task delegate for itself,
        // the person at the window otherwise.
        let invoker = request
            .caller
            .map_or_else(|| self.viewer.clone(), |caller| caller.actor.clone());
        // A bound control's edit of a field is no declared action: it writes the field itself,
        // once the authority lets the invoker change the app's resources, as a window's edit is
        // decided. A viewer, or an agent acting for one, is refused before anything is written.
        if crate::publish::is_direct_edit(request.action_id)
            && !self.runtime.may_edit(&invoker, &package.meta.app)
        {
            return Err(format!(
                "{} may not change {}",
                tilolang_runtime::ids::actor_text(&invoker),
                package.meta.app
            ));
        }
        let edit = {
            let words = self.runtime.words();
            crate::publish::plan_edit(&self.store, &package.meta, request, &invoker, &*words)
        };
        if let Some(edit) = edit {
            return edit;
        }
        let action = self.admitted_action(&package, request, &invoker)?;
        if let Some(caller) = request.caller.filter(|caller| caller.agent) {
            self.admit_agent(caller);
        }
        // The records an agent makes belong to the person it acts for: a type that names
        // `readers: author` seals them to that person, not to the agent's own membership.
        let _acting_for = self.store.acting_for(
            request
                .caller
                .and_then(|caller| caller.on_behalf_of.clone()),
            request.caller.and_then(crate::publish::Caller::acting_for),
        );
        let recorded = self.run_planned(&package, request, action, &invoker)?;
        Ok(DynAction {
            app: request.app.to_owned(),
            kind: request.kind.to_owned(),
            action_id: request.action_id.to_owned(),
            args: Json::Object(recorded),
            authorship: Authorship {
                invoker: Some(invoker),
                chain: Vec::new(),
                module: package.id.0.clone(),
                at: None,
                from: request.from.cloned(),
                count: 1,
                invocation: None,
                gesture: None,
            },
        })
    }

    /// The plan of `request` when it edits a field an action of `package` settles: that action,
    /// given the value. `None` for any other invocation.
    fn settled_plan(
        &self,
        package: &Package,
        request: &PlanRequest<'_>,
    ) -> Result<Option<DynAction>, String> {
        let Some(declared) = package
            .meta
            .types
            .iter()
            .find(|declared| package.meta.kind_of(&declared.name) == request.kind)
        else {
            return Ok(None);
        };
        let Some((settler, args)) =
            crate::publish::settled_edit(&package.meta, declared, request.action_id, request.args)
        else {
            return Ok(None);
        };
        self.plan_in_mirror(&PlanRequest {
            action_id: &settler,
            args: &args,
            ..*request
        })
        .map(Some)
    }

    /// The action `request` names in `package`, refused before it runs when it is a scenario (a
    /// fixture only a seed runs) or its requirement cannot be met for `invoker`.
    fn admitted_action<'a>(
        &self,
        package: &'a Package,
        request: &PlanRequest<'_>,
        invoker: &Actor,
    ) -> Result<&'a tilolang::meta::ActionMeta, String> {
        // A scenario is a fixture: only a seed runs it, straight on the runtime. Through the
        // API, as a person, an agent or another app calls, it is no action.
        let action = package
            .meta
            .actions
            .iter()
            .find(|action| action.id == request.action_id && !action.scenario)
            .ok_or_else(|| format!("no action {}", request.action_id))?;
        // A requirement is the app's, and the app is what can read it: an action published
        // while its rule held, or one an agent addresses by name, is refused here, before it
        // runs, with its rule's reason, decided for the invoker it then runs as.
        if let Some(target) = request.resource
            && let Some(tilo_actions::Availability::Unavailable { reason, .. }) = self.availability(
                target,
                request.action_id,
                (
                    invoker,
                    request
                        .caller
                        .is_some_and(|caller| caller.app.is_some() && caller.holds_connection),
                ),
            )
        {
            return Err(reason);
        }
        Ok(action)
    }

    /// Run the admitted `action` of `package`, returning what its invocation records as the
    /// plan's arguments. A line that names nothing runs nothing and records itself.
    fn run_planned(
        &self,
        package: &Package,
        request: &PlanRequest<'_>,
        action: &tilolang::meta::ActionMeta,
        invoker: &Actor,
    ) -> Result<serde_json::Map<String, Json>, String> {
        // What the action writes is told apart from what was written before it: a call that
        // makes nothing — the one line typed names no item — answers nothing made, and what
        // another write made is neither its answer nor a later one's.
        self.store.take_made();
        let Some((args, recorded)) = self.planned_args(package, action, request)? else {
            // The one line typed names nothing — only space and what the action's other
            // parameters take — so the action does not run and makes no change.
            return Ok(request.args.clone());
        };
        // The API admitted the call before it asked for its plan, asking the person first
        // where it had to: the run does not ask them again.
        let outcome = self
            .run_admitted(
                invoker,
                request.caller.and_then(|caller| {
                    Some(tilolang_runtime::Through {
                        app: caller.app.as_deref()?,
                        holds_connection: caller.holds_connection,
                    })
                }),
                (request.action_id, args),
                request.from,
            )
            .map_err(|error| error.to_string())?;
        self.returned_by(request.action_id, &outcome);
        match outcome {
            InvokeOutcome::Done(_) => {}
            // It waits on a call it made through the dispatch: the run goes on with the
            // answer, and the plan is the change it wrote before waiting. A press's call
            // answers nobody, and the dispatch runs it.
            InvokeOutcome::Waits { run, call } => {
                self.stopped.replace(Some(Waiting {
                    on: Awaits::Call(call),
                    run: Some(run),
                }));
            }
            // It waits for a job it started to end: the run goes on once it has, and the plan
            // is the change it wrote before waiting.
            InvokeOutcome::WaitsJob { run, job } => {
                self.stopped.replace(Some(Waiting {
                    on: Awaits::Job(job),
                    run: Some(run),
                }));
            }
            // It needs a person's yes first: the call went through the dispatch, which
            // records it as an asked invocation and answers with the result.
            InvokeOutcome::Asked(call) => {
                self.stopped.replace(Some(Waiting {
                    on: Awaits::Call(call),
                    run: None,
                }));
            }
            InvokeOutcome::Denied => return Err("the action is not allowed".to_owned()),
        }
        Ok(recorded)
    }

    /// The action's arguments as its invocation records them: those the API was given, and
    /// each left out that has a default computed now, on the invoker's state, since what the
    /// person saw is the argument. `None` when the line typed names no item, so the action
    /// does not run at all.
    fn planned_args(
        &self,
        package: &Package,
        action: &tilolang::meta::ActionMeta,
        request: &PlanRequest<'_>,
    ) -> Result<PlannedArgs, String> {
        let mut given: Vec<Option<Value>> = Vec::new();
        let mut params = action.params.iter();
        // What the action acts on: the first parameter's type, or, when it takes a union of
        // types (`to: TextChannel | Thread | Direct`), the case the invoked resource is of, as
        // the row the action was invoked on names its kind.
        let case = package.meta.target_of(&action.params).or_else(|| {
            let name = request
                .kind
                .strip_prefix(&format!("tl.{}.", package.meta.app))?;
            package.meta.type_named(name)
        });
        if let (Some(target), Some(declared)) = (request.resource, case) {
            let target = ResourceRef::parse_id(target, declared.id.clone())
                .ok_or_else(|| format!("`{target}` is not a resource id"))?;
            given.push(Some(Value::resource(&target)));
            params.next();
        }
        // What a person typed as one line, when the action takes an entry and the API was
        // given it: the words it holds fill the parameters they name, and the entry takes the
        // rest, so one line from a palette makes the same task as one from the app's entry.
        // It is the call's only argument: a call that names its other parameters was given
        // them, and reads its entry as the text it is, not as a line to fill the rest from.
        let entry = action.params.iter().find(|param| param.entry);
        let entry_text = entry
            .filter(|_| request.args.len() == 1)
            .and_then(|param| request.args.get(&param.name))
            .and_then(Json::as_str);
        let mut computed = Vec::new();
        for param in params {
            if entry_text.is_some() && entry.is_some_and(|entry| entry.name == param.name) {
                computed.push(param);
                given.push(None);
                continue;
            }
            match request.args.get(&param.name) {
                None if param.default.is_some() => {
                    computed.push(param);
                    given.push(None);
                }
                json => {
                    let json = json.cloned().unwrap_or(Json::Null);
                    given.push(Some(value_of(self, &package.meta, &json, &param.ty)?));
                }
            }
        }
        if let Some(text) = entry_text {
            let Some(filled) = self
                .runtime
                .fill_entry(request.action_id, given, text)
                .map_err(|error| error.to_string())?
            else {
                return Ok(None);
            };
            given = filled;
        }
        let args = self
            .runtime
            .complete_args(request.action_id, given)
            .map_err(|error| error.to_string())?;
        let mut recorded = request.args.clone();
        for param in computed {
            let index = action
                .params
                .iter()
                .position(|declared| declared.name == param.name);
            if let Some(value) = index.and_then(|index| args.get(index)) {
                let json = self.recorded(&package.meta, param, value)?;
                recorded.insert(param.name.clone(), json);
            }
        }
        Ok(Some((args, recorded)))
    }
}

impl Host {
    /// A host for `viewer` over a store of its own, in memory: a device with no workspace, and
    /// the tests. `access` reads the viewer's member access in the workspace: what the runtime
    /// invokes is decided by the workspace's policy ([`TiloAuthority`]).
    ///
    /// # Errors
    /// The runtime cannot be set up, which is a bug.
    pub fn new(
        viewer: Actor,
        access: impl Fn() -> Option<MemberAccess> + 'static,
    ) -> Result<Self, HostError> {
        Self::open(ResourceStore::in_memory(), viewer, None, access)
    }

    /// A host for `viewer` over `store`, on the device `device`: the device that carries out the
    /// outside effects this host queues. A host without one is a device of its own.
    ///
    /// # Errors
    /// The runtime cannot be set up, which is a bug.
    pub fn open(
        store: ResourceStore,
        viewer: Actor,
        device: Option<&str>,
        access: impl Fn() -> Option<MemberAccess> + 'static,
    ) -> Result<Self, HostError> {
        // The host's own record types (`Invocation`) are stored like any other resource.
        let host_meta = tilolang::host_meta();
        host_meta.register_schemas();
        store.declare(&host_meta);
        store.set_writer(viewer.clone());
        // A reader field is placed by the workspace's one read decision, the same check the
        // runtime's members are given: the store keeps no policy of its own.
        let record_reads = std::sync::Arc::new(crate::members::MemberRecordReads::default());
        record_reads.follow(access(), &viewer);
        store.set_record_reader(record_reads.clone());
        // What the runtime invokes is decided by the workspace's one policy: the person's access,
        // an agent's delegation and the answers the person gave it, and the code's authors.
        let authority = TiloAuthority::new(viewer.clone(), access);
        let runtime = Runtime::new(store.clone(), authority.clone())?;
        authority.read_by(runtime.read_decision());
        runtime.set_clock(system_time);
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        let triggers = crate::triggers::Schedule::new(store.watch());
        let members_watch = store.watch();
        // The workspace's members are built by its governance, not kept as a document of this
        // store: follow the record, so its making and every move of the whole workspace name it
        // to this host's watch, and a record that appears after the first read is read.
        store.follow_document(tilo_resource_store::WORKSPACE_MEMBERS_ID);
        // Armed when a settle is refused, and not before: a watch starts out as "everything
        // may have moved".
        let effects_watch = store.watch();
        let _ = effects_watch.take();
        runtime.set_device(device);
        runtime.set_members_root(&crate::platform::workspace_members());
        let inner = Rc::new(HostInner {
            handle,
            runtime,
            store,
            authority,
            record_reads,
            viewer,
            packages: RefCell::new(Vec::new()),
            suspended: RefCell::default(),
            stopped: RefCell::default(),
            returned: RefCell::default(),
            triggers,
            migrations_wait: Cell::new(false),
            retire_waits: Cell::new(false),
            retire_answer_waits: Cell::new(false),
            retire_refused: RefCell::default(),
            effects_refused: RefCell::default(),
            effects_watch,
            carried: Cell::new(false),
            members_from: RefCell::new(None),
            members_watch,
            members_stale: Cell::new(true),
            members_named_moved: Cell::new(false),
            member_rows: RefCell::new(Rc::new(std::collections::HashMap::new())),
            members_known: Cell::new(false),
            members_asked: Cell::new(false),
            members_reread: Cell::new(false),
            window: Cell::new(false),
            members_elsewhere: Cell::new(false),
            content_source: RefCell::new(None),
        });
        LIVE.with(|live| live.borrow_mut().insert(handle, Rc::downgrade(&inner)));
        // A scenario naming a person (`person("Mia")`) carries out the workspace's add-member
        // action, as its viewer: the person is in the workspace's members' resource from then on.
        let adds = Rc::downgrade(&inner);
        inner
            .runtime
            .set_member_adder(move |who| match adds.upgrade() {
                Some(inner) => Self { inner }.add_workspace_member(who),
                None => Err("the host closed".to_owned()),
            });
        let host = Self { inner };
        // A host names the people its own member reading names, and what its catalogue knows
        // otherwise, as a window names them by the reading its instance hands it: a host no
        // instance was made over (a service's, a test's) names them too. An instance made over
        // this host replaces these names with its own, which read the same rows.
        host.inner
            .runtime
            .set_name_host(crate::names::HostNames::of_host(
                &host.inner,
                Rc::new(crate::names::Installed),
            ));
        // What an app reads of the workspace's members stands from the first frame: the policy
        // the host decides by (or the empty list of a host that has none yet).
        host.follow_members();
        Ok(host)
    }

    /// Replace what `now` reads (the system time until then): tests and captures fix it. The
    /// clock answers ISO-8601 UTC text, `YYYY-MM-DDTHH:MM:SSZ`.
    pub fn set_clock(&self, clock: impl Fn() -> String + 'static) {
        let clock = Rc::new(clock);
        self.inner.store.set_now({
            let clock = Rc::clone(&clock);
            move || clock()
        });
        self.inner.runtime.set_clock(move || clock());
    }

    /// Where the person is, in seconds east of UTC (until then: 0): what `today` reads.
    pub fn set_zone(&self, zone: impl Fn() -> i64 + 'static) {
        self.inner.runtime.set_zone(zone);
    }

    /// Where the words packages and the platform show come from, in the person's language
    /// (`phrase(...)`, declarations' labels and nouns, and what a reference to a resource they
    /// do not hold says wherever rich text is read for them).
    pub fn set_words(&self, words: impl crate::runtime::Words + 'static) {
        self.inner.runtime.set_words(words);
    }

    /// The handle the API's closures hold.
    #[must_use]
    pub fn handle(&self) -> HostHandle {
        HostHandle {
            id: self.inner.handle,
            caller: None,
        }
    }

    /// Admit `caller` as software acting for a person: a task. It acts with that person's
    /// authority bounded by its delegation and the answers the person gave it in the workspace; its
    /// code is trusted as far as that goes.
    pub fn admit_agent(&self, caller: &Caller) {
        self.inner.admit_agent(caller);
    }

    /// The next call a carried plan waits on, with the run that waits on it (`None` when the
    /// call is the whole of the work): what the embedder registers so the answer resumes it.
    #[must_use]
    pub fn take_waiting(&self) -> Option<Waiting> {
        self.inner.suspended.borrow_mut().pop_front()
    }

    /// Whether an outside effect this device has yet to carry out waits, and may be settled: one
    /// the workspace refused as it stood is not written for again until something changes
    /// ([`Self::settle_effects`]).
    #[must_use]
    pub fn effects_wait(&self) -> bool {
        let pending = self.inner.store.pending_effects();
        // A service reachable again, or a write of anyone's since, asks for what waited once
        // more: the refused ones are tried with it.
        if self.inner.runtime.retry_asked() || self.inner.effects_watch.moved() {
            return !pending.is_empty();
        }
        let refused = self.inner.effects_refused.borrow();
        let refused = refused
            .as_ref()
            .filter(|(sink, _)| *sink == self.inner.runtime.sink_generation());
        refused.map_or(!pending.is_empty(), |(_, ids)| {
            pending.iter().any(|entry| !ids.contains(&entry.id))
        })
    }

    /// Carry out the outside effects of this device that wait in the document
    /// ([`Runtime::settle`]): each is marked as being handed over, then goes to the sink once,
    /// and what became of it is queued for the API like any other change. One the sink takes
    /// without answering is waited on, never handed over again. What `delivery(r)` reads follows
    /// the document either way.
    ///
    /// A write the workspace refuses is final, not something to try again on every pass: the
    /// effects waiting as they stood are left unwritten until a person's next one queues or a
    /// service reachable again asks for them, so a workspace that refuses the app its records is
    /// not written to on every frame.
    ///
    /// # Errors
    /// No sink is set, or the store failed.
    pub fn settle_effects(&self) -> Result<EffectsSettled, String> {
        if !self.effects_wait() {
            self.inner.runtime.refresh_deliveries();
            return Ok(EffectsSettled::default());
        }
        match self.inner.runtime.settle() {
            Ok(report) => {
                *self.inner.effects_refused.borrow_mut() = None;
                Ok(EffectsSettled {
                    written: [
                        report.failed.len(),
                        report.marked,
                        report.awaited,
                        report.deferred,
                        report.waiting,
                        report.unknown,
                    ]
                    .into_iter()
                    .fold(report.delivered, usize::saturating_add),
                    owes_settle: report.marked > 0 || report.deferred > 0,
                })
            }
            Err(error) => {
                let ids: Vec<String> = self
                    .inner
                    .store
                    .pending_effects()
                    .into_iter()
                    .map(|entry| entry.id)
                    .collect();
                *self.inner.effects_refused.borrow_mut() =
                    Some((self.inner.runtime.sink_generation(), ids));
                // What moved until now is what led to this attempt; the next write asks again.
                let _ = self.inner.effects_watch.take();
                Err(error.to_string())
            }
        }
    }

    /// The runtime, for blocks, programs and the catalogue.
    #[must_use]
    pub fn runtime(&self) -> &Runtime {
        &self.inner.runtime
    }

    #[must_use]
    pub fn store(&self) -> &ResourceStore {
        &self.inner.store
    }

    /// Whether `at` is a private Browser page or a record held by one. The window
    /// may still use it locally, but a delegated reader must never see its contents.
    #[must_use]
    pub fn private_page_item(&self, at: &ResourceRef) -> bool {
        self.store().private_page_item(at)
    }

    /// Host a window: the person's own part of what it invokes is what their device says
    /// (`verdicts`), and what the device synced here is theirs to read and to place as theirs.
    pub fn as_window(&self, verdicts: Rc<crate::authority::VerdictSource>) {
        self.inner.authority.set_verdicts(verdicts);
        self.inner.record_reads.as_window(&self.inner.viewer);
        self.inner.window.set(true);
        // Members taken as known while this host decided by no policy are known only once read.
        if !self.inner.members_elsewhere.get() {
            self.inner.members_known.set(false);
            self.inner.members_stale.set(true);
        }
    }

    /// Host a window on a device with no workspace: the records of `apps` — the app and the
    /// packages it is made with — are the person's own private store, and `handed` is what the
    /// launch decided of what the window shows. What the window shows and what its code calls
    /// are decided by the one authority, as a joined window's are by its device.
    pub fn as_local_window(
        &self,
        apps: impl IntoIterator<Item = String>,
        handed: Vec<tilo_actions::shown::ActionDecision>,
    ) {
        self.inner.authority.as_local_window(apps, handed);
        self.inner.record_reads.as_window(&self.inner.viewer);
        self.inner.window.set(true);
        if !self.inner.members_elsewhere.get() {
            self.inner.members_known.set(false);
            self.inner.members_stale.set(true);
        }
    }

    #[must_use]
    pub fn authority(&self) -> &TiloAuthority {
        &self.inner.authority
    }

    /// Whether the action published as `action` can run on the published resource `resource`
    /// now, as its app says: the requirements its target alone decides hold for the person at the window, or the
    /// first that does not and why. `None` when the app keeps no requirement its target could
    /// decide, and the action is offered as it is.
    #[must_use]
    pub fn availability(&self, resource: &str, action: &str) -> Option<tilo_actions::Availability> {
        let id = self.published_action(resource, action)?.id;
        self.inner
            .availability(resource, &id, (&self.inner.viewer, false))
    }

    /// What the action published as `action` offers on the published resource `resource` now, as
    /// its app says it ([`Offered`]), with what reading the answer read of the workspace: the fields it read,
    /// each once, so a caller keeping the answer knows what has to move for it to be read again,
    /// and whether it read beyond the workspace at all ([`Reading`]). `None` when the app
    /// presents nothing of the action and keeps no requirement it can decide, or when one cannot
    /// be read.
    #[must_use]
    pub fn offered_reading(&self, resource: &str, action: &str) -> Option<(Offered, Reading)> {
        let id = self.published_action(resource, action)?.id;
        self.inner.offered_reading(
            resource,
            &id,
            (&self.inner.viewer, false),
            OfferScope::WithAvailability,
        )
    }

    /// The label and icon of a published action for this viewer, with their dependencies.
    /// A listing needs only this part of [`Self::offered_reading`].
    #[must_use]
    pub fn presentation_reading(&self, resource: &str, action: &str) -> Option<(Offered, Reading)> {
        let declared = self.published_action(resource, action)?;
        declared.present.as_ref()?;
        self.inner.offered_reading(
            resource,
            &declared.id,
            (&self.inner.viewer, false),
            OfferScope::Presentation,
        )
    }

    /// Whether `app` says anything of the action it publishes as `action` per target: what it is
    /// called there, whether it applies, or what it requires ([`Self::offered_reading`]). An
    /// action that says none of them is offered as it is published on every resource, so a
    /// window asks nothing about it of any row.
    #[must_use]
    pub fn decides_per_target(&self, app: &str, action: &str) -> bool {
        self.find_in_packages(|package| {
            (package.meta.app == app).then(|| {
                package.meta.actions.iter().any(|declared| {
                    !declared.scenario
                        && crate::meta::published_name(declared) == action
                        && (declared.guard || declared.applies || declared.present.is_some())
                })
            })
        })
        .unwrap_or(false)
    }

    /// The action the API publishes as `action` on `resource`: one of the package whose
    /// resource it is (`tl:<app>:<id>`, `tl:<app>`), by the name the app publishes it under or
    /// the id its declaration keeps
    /// ([`MetaExt::action_published_as`](crate::meta::MetaExt::action_published_as)).
    #[must_use]
    pub fn published_action(
        &self,
        resource: &str,
        action: &str,
    ) -> Option<tilolang_runtime::meta::ActionMeta> {
        let app = crate::publish::app_of(resource)?;
        self.find_in_packages(|package| {
            if package.meta.app != app {
                return None;
            }
            // An action's name belongs to its resource type: where two of the package's types
            // each have an action of this name, the one of the resource it is called on.
            let named: Vec<&tilolang_runtime::meta::ActionMeta> = package
                .meta
                .actions
                .iter()
                .filter(|declared| {
                    !declared.scenario
                        && (crate::meta::published_name(declared) == action
                            || declared.id == action)
                })
                .collect();
            if named.len() < 2 {
                return package.meta.action_published_as(action).cloned();
            }
            let id = resource.strip_prefix(&crate::naming::resource_id(app, ""))?;
            let ty = self.store().type_of_id(id)?;
            let name = &package.meta.types.iter().find(|t| t.id == ty)?.name;
            named
                .into_iter()
                .find(|declared| declared.params.first().is_some_and(|p| p.ty == *name))
                .cloned()
        })
    }

    /// Run `encode`, the API building an invocation that is carried out as soon as it is built:
    /// the action it plans keeps what it wrote in the store, so the action does not run a second
    /// time. Every other plan is a trial and is taken back.
    pub fn carrying_out<R>(&self, author: &crate::runtime::Actor, encode: impl FnOnce() -> R) -> R {
        self.inner.carried.set(true);
        let _ = author;
        let out = encode();
        self.inner.carried.set(false);
        out
    }

    /// What `action` returned when it was last planned here, for whoever invoked it, once: the
    /// value its invocation carries, a resource as the reference it made.
    #[must_use]
    pub fn take_returned(&self, action: &str) -> Option<Value> {
        self.inner.returned.borrow_mut().remove(action)
    }

    /// What `action` of `app` answered as `value`, as the output of its invocation: the value
    /// its declared result carries as data ([`crate::publish::result_ty`]), and the resources it
    /// made or touched, by their published ids (`tl:<app>:<id>`).
    ///
    /// A value of a type the API carries no data for (a file, the bytes of a response) names
    /// the resource it made alone: the app shows it rather than reading it out.
    ///
    /// What the call made is answered beside what it declared, as a native write answers it
    /// ([`tilo_actions::contract::MADE_FIELDS`]): each record the store created while the action
    /// ran, by its id and the published id its app names it by (`tl:<app>:<id>`), so a caller
    /// reaches what it made with the answer alone (`tilo_do` answers it). `value` is the returned
    /// value, when the action's run answered one: a run that made records and declared no result
    /// answers them still.
    ///
    /// # Errors
    /// The value is not of the action's declared result type, or a type it names is in a package
    /// this host does not hold: it cannot be read as what the action declared.
    pub fn action_output(
        &self,
        app: &str,
        action: &str,
        value: Option<&Value>,
    ) -> Result<tilo_actions::ActionOutput, String> {
        let package = self.inner.package_of(app)?;
        let Some(declared) = package
            .meta
            .actions
            .iter()
            .find(|declared| declared.id == action)
        else {
            // A bound control's edit is no declared action: its plan writes the field, and it
            // answers no value of its own, as a press of the control answers none.
            let bound = crate::action::BLOCK_EDITS
                .iter()
                .map(|edit| edit.id)
                .chain(crate::action::DIRECT_EDITS.iter().map(|edit| edit.id))
                .any(|edit| edit == action);
            return if bound {
                Ok(tilo_actions::ActionOutput::default())
            } else {
                Err(format!("no action {action} in {app}"))
            };
        };
        let app_of = |ty: &str| self.app_of_type(ty);
        let mut output = tilo_actions::ActionOutput::default();
        if let Some(value) = value {
            resources_named(value, app, &app_of, &mut output.resources);
            if let Some(ty) = crate::publish::result_ty(&package.meta, declared) {
                let owner = |app: &str| self.inner.meta_of(app);
                let mut answered = answer_json(&owner, &package.meta, value, &ty)?;
                // An answer names a resource by its address and how it reads, as a picker
                // shows it: a caller reads what it found without a read of each.
                let mut titles = HashMap::new();
                titles_named(value, &|at| self.label_at(at), &mut titles);
                titled(&mut answered, &titles);
                output.value = Some(answered);
            }
        }
        let made = self.inner.store.take_made();
        if !made.is_empty() {
            let mut seen: std::collections::HashSet<String> =
                output.resources.iter().cloned().collect();
            let mut entries = Vec::with_capacity(made.len());
            for made in made {
                let id = made.id_string();
                let owner = app_of(&made.ty).unwrap_or_else(|| app.to_owned());
                let address = crate::naming::resource_id(&owner, &id);
                if seen.insert(address.clone()) {
                    output.resources.push(address.clone());
                }
                entries.push(serde_json::json!({"id": id, "address": address}));
            }
            // A result the API carries as data is an object, which the answer rides beside; an
            // answer that is not one (a summary in words) is kept as it is, and `resources`
            // names what the call made.
            output.value = match output.value.take() {
                Some(serde_json::Value::Object(mut fields)) => {
                    fields.insert("made".to_owned(), serde_json::Value::Array(entries));
                    Some(serde_json::Value::Object(fields))
                }
                None | Some(serde_json::Value::Null) => Some(serde_json::json!({
                    "made": serde_json::Value::Array(entries),
                })),
                kept => kept,
            };
        }
        Ok(output)
    }

    #[must_use]
    pub fn viewer(&self) -> &Actor {
        &self.inner.viewer
    }

    /// Compile `source` against the packages already loaded and the platform's packages it names,
    /// register its schemas, load its module and trust it (a built-in package). A package names
    /// another app's published types (Contacts' directory, a device's roots) without that app
    /// being loaded here, as it does when the workspace compiles a built-in one.
    pub fn load_builtin(&self, source: &str, ids: &str) -> Result<Package, HostError> {
        let lock = IdsLock::parse(ids).map_err(|error| HostError::Compile(error.to_string()))?;
        let mut imports =
            crate::platform::named_platform_packages(source).map_err(HostError::Compile)?;
        imports.extend(
            self.inner
                .packages
                .borrow()
                .iter()
                .map(|package| package.meta.clone()),
        );
        let compiled =
            tilolang::compile_package(source, &lock, &imports).map_err(|diagnostics| {
                HostError::Compile(
                    diagnostics
                        .iter()
                        .map(|diagnostic| diagnostic.render("app.tl"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
            })?;
        self.load_compiled(&compiled)
    }

    /// Load a compiled package and trust it (a built-in package, or the package being developed).
    /// A package of the same app that is already loaded is replaced: its resources keep their
    /// state, and views opened over the old version must be opened again to run the new code.
    pub fn load_compiled(&self, compiled: &tilolang::Compiled) -> Result<Package, HostError> {
        self.load_module(
            &compiled.wasm,
            compiled.meta.clone(),
            compiled.ids.to_text(),
        )
    }

    /// Load the package an installed app is, after the packages it uses: their views draw and
    /// their actions run on the resources of theirs it holds (a board's todo rows), each
    /// package under its own authority, as if it ran on its own.
    pub fn load_bundle(&self, bundle: &crate::bundle::Bundle) -> Result<Package, HostError> {
        self.load_bundle_using(bundle, |_| false)
    }

    /// [`Self::load_bundle`], with each package it uses for which `other` holds loaded as
    /// another app's ([`Self::load_foreign_package`]): an app of its own, whose documents stay in
    /// its own document and are read from there, and whose actions run at its own api.
    pub fn load_bundle_using(
        &self,
        bundle: &crate::bundle::Bundle,
        other: impl Fn(&str) -> bool,
    ) -> Result<Package, HostError> {
        // Every package's code here, the apps it uses among them, runs as this app's.
        self.inner.runtime.set_process_app(&bundle.meta.app);
        for import in &bundle.imports {
            if other(&import.meta.app) {
                self.load_foreign_package(&import.wasm, &import.meta)?;
            } else {
                self.load_module(&import.wasm, import.meta.clone(), String::new())?;
            }
        }
        self.load_module(&bundle.wasm, bundle.meta.clone(), bundle.ids.clone())
    }

    /// Load a package from its compiled module alone, with the metadata the module embeds, and
    /// trust it: how a launcher starts a built-in package compiled when Tilo was built, so that
    /// launching compiles no tilolang. The package has no ids lock to write back.
    pub fn load_wasm(&self, wasm: &[u8]) -> Result<Package, HostError> {
        let meta = PackageMeta::from_wasm(wasm).ok_or_else(|| {
            HostError::Compile("the module embeds no tilolang metadata".to_owned())
        })?;
        self.load_module(wasm, meta, String::new())
    }

    /// Load a compiled module with its metadata and trust it; see [`Self::load_compiled`].
    pub fn load_module(&self, wasm: &[u8], meta: Meta, ids: String) -> Result<Package, HostError> {
        let id = self.inner.runtime.reload_package(wasm, meta.clone())?;
        meta.register_schemas();
        let lock = tilo_failure::ignored!(
            "a package with no readable ids lock retired no ids",
            IdsLock::parse(&ids).ok()
        );
        let active: BTreeSet<&str> = lock
            .as_ref()
            .map(|lock| lock.entries().map(|(_, id)| id).collect())
            .unwrap_or_default();
        // The retired names a live declaration still holds are renames: what an earlier version
        // wrote under them is read as this one. A removed field's names are not carried.
        let former: Vec<(String, String)> = lock
            .as_ref()
            .map(|lock| {
                lock.retired()
                    .filter(|(_, id)| active.contains(*id))
                    .map(|(name, id)| (name.to_owned(), id.to_owned()))
                    .collect()
            })
            .unwrap_or_default();
        self.inner.store.declare_with(&meta, &former);
        // The package's own table too: an action applied or described outside this store (a
        // receiver replaying it, a task's api) resolves its record's type by this version.
        crate::schema::register_package(&meta, &id);
        // A package loaded from the module compiled into this build ships no surface file of its
        // own: the host generates it from the metadata, as `tilolang build` writes it for an
        // installed app, so the changes it makes name a surface this process decides them
        // against. A package that named its own surface keeps it.
        if collab_types::app_surface::hash_of(&meta.app).is_none() {
            let reads: Vec<Meta> = meta
                .uses
                .iter()
                .filter_map(|app| self.package(app).map(|package| package.meta))
                .collect();
            if let Ok(bytes) = crate::surface::surface_bytes_reading(
                &[&meta],
                &reads,
                &tilolang_runtime::SourceWords,
            ) {
                collab_types::app_surface::register_package(&meta.app, &bytes);
            }
        }
        self.inner.authority.load(&id, &meta);
        let package = Rc::new(Package {
            meta,
            id,
            ids,
            wasm: std::sync::Arc::from(wasm),
        });
        self.inner.triggers.forget();
        {
            let mut packages = self.inner.packages.borrow_mut();
            match packages
                .iter_mut()
                .find(|loaded| loaded.meta.app == package.meta.app)
            {
                Some(loaded) => *loaded = Rc::clone(&package),
                None => packages.push(Rc::clone(&package)),
            }
        }
        // The package's kinds place its reader fields at their own nodes from now on.
        self.inner.record_reads.follow_with_kinds(
            self.inner.authority.access(),
            self.viewer(),
            crate::members::kind_nodes(self),
        );
        self.describe_platform_apps(&package.meta);
        Ok(Package::clone(&package))
    }

    /// Describe, in this host's runtime, the platform apps `meta` names without their code: their
    /// types make the references the package writes real (`workspace.members`), and what a view
    /// reads of them comes from the readings this host serves. A package is compiled against the
    /// apps its `use`s name, so every package loaded here — compiled from source, from a module,
    /// or in a bundle — declares the same descriptions, through this one path. An app this host
    /// runs already keeps its package.
    fn describe_platform_apps(&self, meta: &Meta) {
        crate::platform::load(self.runtime(), &meta.uses);
    }

    /// Load the package of an app this host does not run, trusted: its views draw resources of
    /// that app from the readings the session hands in ([`tilolang_runtime::Runtime::set_reading`]),
    /// and what they change is sent to those resources' apis through the runtime's invoker.
    /// The store keeps none of its documents, so the package is not among [`Self::packages`];
    /// its code is decided by the host's authority as the app's own, as a loaded package's is.
    ///
    /// # Errors
    /// The module does not link.
    ///
    /// Its views read its roots as they do in its own app (`let m = root Mail`): each root is
    /// the resource its app publishes it as ([`crate::naming::resource_id`]), whose reading
    /// the session hands in as it does any other of that app's.
    pub fn load_foreign_package(&self, wasm: &[u8], meta: &Meta) -> Result<(), HostError> {
        let meta = published_roots(meta);
        let id = self
            .inner
            .runtime
            .load_foreign_package(wasm, meta.clone())?;
        self.inner.authority.load(&id, &meta);
        self.describe_platform_apps(&meta);
        Ok(())
    }

    /// Unload the package of the app `app` this host does not run, once nothing here shows
    /// any of its resources: its views run here no more, and the readings of its resources
    /// are forgotten. Whether it was loaded.
    pub fn unload_foreign(&self, app: &str) -> bool {
        let unloaded = self.inner.runtime.unload_foreign(app);
        if unloaded {
            self.inner.authority.forget_app(app);
        }
        unloaded
    }

    /// Every loaded package.
    #[must_use]
    pub fn packages(&self) -> Vec<Rc<Package>> {
        self.inner.packages.borrow().clone()
    }

    /// The ids of the loaded packages, in the order they loaded: what a publisher compares to
    /// know the host runs other packages now.
    #[must_use]
    pub fn package_ids(&self) -> Vec<tilolang_runtime::PackageId> {
        self.inner
            .packages
            .borrow()
            .iter()
            .map(|package| package.id.clone())
            .collect()
    }

    /// The loaded package `app` as the host keeps it: what a frame reads of a package (an
    /// action's parameters, a type's fields) is read there, never from a copy of all of it.
    pub(crate) fn loaded(&self, app: &str) -> Option<Rc<Package>> {
        self.inner.package_of(app).ok()
    }

    /// A copy of the loaded package `app`.
    #[must_use]
    pub fn package(&self, app: &str) -> Option<Package> {
        self.inner
            .package_of(app)
            .ok()
            .map(|package| Package::clone(&package))
    }

    /// The first thing `find` finds in a loaded package, read where the packages are kept: what
    /// a frame looks up (an action's meta, an enum's cases) without copying every package.
    /// `find` must not load or drop a package.
    pub fn find_in_packages<R>(&self, mut find: impl FnMut(&Package) -> Option<R>) -> Option<R> {
        self.inner
            .packages
            .borrow()
            .iter()
            .find_map(|package| find(package))
    }

    /// The package's root resource: the one per-workspace resource of its root type, created the
    /// first time it is wanted: its first root type with a default view, as the launcher opens
    /// an app.
    pub fn root_of(&self, app: &str) -> Result<ResourceRef, HostError> {
        self.root_of_layer(app, &RootView::default())
    }

    /// The root `chosen` names in `app`, created the first time it is wanted
    /// ([`RootView::default`] takes the package's first root).
    pub fn root_of_layer(&self, app: &str, chosen: &RootView) -> Result<ResourceRef, HostError> {
        let ty = self.root_type_of(app, chosen)?;
        self.root_resource(app, &ty)
    }

    /// Publishing the target of a windowless app needs only its address.
    /// The first action that writes it makes the root in its transaction.
    pub(crate) fn root_address(
        &self,
        app: &str,
        chosen: &RootView,
    ) -> Result<ResourceRef, HostError> {
        let ty = self.root_type_of(app, chosen)?;
        Ok(self.root_ref(app, &ty, self.device_root_of(app, &ty)?))
    }

    /// The root `chosen` names in `app` alone ([`Self::root_of_layer`]), without making what this
    /// device keeps of the app: the root an instance of it holds and a caller names, wanted
    /// before an action reads any of the device's own.
    pub fn own_root_of_layer(
        &self,
        app: &str,
        chosen: &RootView,
    ) -> Result<ResourceRef, HostError> {
        let ty = self.root_type_of(app, chosen)?;
        self.own_root_resource(app, &ty)
    }

    /// The package's root resource of the root type `ty` (a type id): what a named root
    /// (`root shell: Shell`) is, by the id the checker gives it, or what
    /// [`Self::root_of_layer`] names. Created the first time it is wanted, as
    /// [`Self::root_of`] does.
    pub fn root_resource(&self, app: &str, ty: &str) -> Result<ResourceRef, HostError> {
        let device_root = self.device_root_of(app, ty)?;
        // Opening an app makes what this device keeps of it (`device root readings: Readings`):
        // its window is never of those roots, so this is when they are wanted.
        if !device_root {
            let device_roots: Vec<String> = self
                .find_in_packages(|package| {
                    (package.meta.app == app).then(|| package.meta.device_roots.clone())
                })
                .unwrap_or_default();
            for device_ty in device_roots {
                if let Err(error) = self.root_resource(app, &device_ty) {
                    tracing::warn!(app, %error, "a root this device keeps of its own could not be made");
                }
            }
        }
        self.hold_root(app, ty, device_root)
    }

    /// [`Self::root_resource`] for the root `ty` alone, created the first time it is wanted: what
    /// an instance holds, without the roots this device keeps of the app, which are made when an
    /// action reads them.
    pub fn own_root_resource(&self, app: &str, ty: &str) -> Result<ResourceRef, HostError> {
        let device_root = self.device_root_of(app, ty)?;
        self.hold_root(app, ty, device_root)
    }

    /// Whether the store holds the root `ty` of `app` now: the resource [`Self::root_resource`]
    /// names, and makes where the store answers it holds none.
    ///
    /// A caller that writes a root's own making asks this first: a root made over one the
    /// workspace may hold already is a write the workspace refuses. An answer still on its way is
    /// [`StoreError::Pending`], never a root held, and the caller that may wait asks again once the
    /// store answers ([`crate::shell::make_roots`]).
    ///
    /// # Errors
    /// The package is not loaded, or the store has not answered yet.
    pub fn root_made(&self, app: &str, ty: &str) -> Result<bool, HostError> {
        let device_root = self.device_root_of(app, ty)?;
        let root = self.root_ref(app, ty, device_root);
        self.inner.store.presence(&root).map_err(HostError::Store)
    }

    /// The resource a root of the root type `ty` of `app` stands at: by its type's id, or under
    /// the device this host runs as for a root each device keeps of its own.
    fn root_ref(&self, app: &str, ty: &str, device_root: bool) -> ResourceRef {
        let id = if device_root {
            self.inner.runtime.device_root_doc(app, ty)
        } else {
            format!("root-{ty}")
        };
        ResourceRef::root(id, ty.to_owned())
    }

    /// Whether `app` is loaded and `ty` is a root this device keeps of its own [`Self::root_resource`].
    fn device_root_of(&self, app: &str, ty: &str) -> Result<bool, HostError> {
        let app_is_loaded = self
            .find_in_packages(|package| (package.meta.app == app).then_some(()))
            .is_some();
        if !app_is_loaded {
            return Err(HostError::NotFound(format!("package {app}")));
        }
        Ok(self
            .find_in_packages(|package| {
                (package.meta.app == app && package.meta.is_device_root(ty)).then_some(())
            })
            .is_some())
    }

    /// The root resource of `app` of the root type `ty`, made where the store holds none yet.
    fn hold_root(&self, app: &str, ty: &str, device_root: bool) -> Result<ResourceRef, HostError> {
        let root = self.root_ref(app, ty, device_root);
        // A root the store has not answered for is named by its id all the same: the views that
        // read it draw their waiting state, and the host that keeps the record makes it once the
        // record answered ([`crate::shell::make_roots`]). Making it now would be making one the
        // record may hold already.
        if self.inner.store.presence(&root).unwrap_or(true) {
            return Ok(root);
        }
        // A root whose type keeps nothing (a window onto other apps' records, as Assistant is)
        // has nothing to start with: it reads as it would start without being made, and making
        // it would be a write to a record its app publishes no field of.
        let keeps_nothing = self
            .find_in_packages(|package| {
                (package.meta.app == app).then(|| {
                    package
                        .meta
                        .types
                        .iter()
                        .any(|declared| declared.id == ty && declared.fields.is_empty())
                })
            })
            .unwrap_or(false);
        if keeps_nothing {
            return Ok(root);
        }
        tracing::debug!(app, ty, root = %root.doc, "this store holds none of a root, so it is made");
        // Made with what its type starts with, in one change that is nobody's: what a package
        // fills its first start with is there before the window that asked for the root is
        // drawn, and nothing about it is anyone's to catch up on.
        Ok(self.inner.runtime.create_root_at(&root.doc, ty)?)
    }

    /// The type id of the root `chosen` names in `app`: the named root, or a root by its type's
    /// name or id, or the package's first root with a default view when none is named.
    ///
    /// # Errors
    /// The package is not loaded, names no such root, or its first root has no default view.
    fn root_type_of(&self, app: &str, chosen: &RootView) -> Result<String, HostError> {
        let package = self
            .package(app)
            .ok_or_else(|| HostError::NotFound(format!("package {app}")))?;
        if let Some(name) = &chosen.root {
            return package
                .root_type(name)
                .ok_or_else(|| HostError::NotFound(format!("a root `{name}` in {app}")));
        }
        package
            .main()
            .map(|(_, ty)| ty)
            .ok_or_else(|| HostError::NotFound(format!("a root type with a default view in {app}")))
    }

    /// Run each loaded package's migrations (`migration action`): once on each resource of the
    /// migration's target type that an earlier version of the package wrote (one this version
    /// makes is marked migrated in its making), as an action of the package version
    /// (the app acting by itself), which records in the same change that it
    /// ran. A field the new build keeps as `RichText` where the old one kept `Text` has its
    /// text carried into rich text first, the same words ([`crate::store`]'s
    /// `upgrade_plain_text`). Each migration of a resource runs once in the workspace, on the
    /// device whose turn it is ([`ResourceStore::take_turn`]): one another device runs, or none
    /// may run yet, waits ([`Self::migrations_wait`]). Returns how many migrations ran here. A
    /// migration that is refused or fails leaves its resource as it was, to be tried again the
    /// next time.
    ///
    /// Also drops the fields each build's ids lock retired ([`Self::retire_dropped_fields`]),
    /// once the workspace runs the build that retired them.
    pub fn migrate(&self) -> usize {
        self.inner.migrations_wait.set(false);
        self.inner.retire_waits.set(false);
        self.inner.retire_answer_waits.set(false);
        let mut ran: usize = 0;
        for package in self.packages() {
            for migration in package.meta.migrations() {
                let Some(ty) = migration
                    .params
                    .first()
                    .and_then(|target| package.meta.type_named(&target.ty))
                else {
                    continue;
                };
                for doc in self.inner.store.resources_of(&ty.id).unwrap_or_default() {
                    ran = ran.saturating_add(self.migrate_doc(&package, &ty.id, &doc));
                }
            }
            ran = ran.saturating_add(self.retire_fields(&package));
        }
        ran
    }

    /// Drop the fields this build's ids lock retired, once the workspace runs this build.
    fn retire_fields(&self, package: &Package) -> usize {
        let app = package.meta.app.as_str();
        if self.inner.retire_refused.borrow().contains(app) {
            // A drop the store refused is not asked again by this host: it said so once.
            return 0;
        }
        let Some(lock) = tilo_failure::ignored!(
            "a package with no readable ids lock retired no ids",
            IdsLock::parse(&package.ids).ok()
        ) else {
            return 0;
        };
        let active_ids: Vec<String> = lock.entries().map(|(_, id)| id.to_owned()).collect();
        let active_names: Vec<String> = lock.entries().map(|(name, _)| name.to_owned()).collect();
        let retired: Vec<(String, String)> = lock
            .retired()
            .map(|(name, id)| (name.to_owned(), id.to_owned()))
            .collect();
        if retired.is_empty() {
            return 0;
        }
        let invoker = tilo_actions::stamp::Stamp::by(&self.inner.viewer);
        match self.inner.store.retire(
            app,
            (
                active_ids.as_slice(),
                active_names.as_slice(),
                retired.as_slice(),
            ),
            collab_types::app_surface::hash_of(app),
            &invoker,
        ) {
            Ok((dropped, waiting)) => {
                if waiting {
                    self.inner.retire_waits.set(true);
                }
                dropped
            }
            // The store has not answered yet: its answer is on its way, the same wait a read
            // draws, never a refusal to say each time the window moves.
            Err(StoreError::Pending(why)) => {
                tracing::debug!(app, %why, "a package's retired fields wait for the store's answer");
                self.inner.retire_answer_waits.set(true);
                0
            }
            Err(error) => {
                self.inner
                    .retire_refused
                    .borrow_mut()
                    .insert(app.to_owned());
                tracing::warn!(app, %error, "retired fields were not dropped");
                0
            }
        }
    }

    /// Do each of `package`'s migrations of the type `ty` (a type id) that has not happened on
    /// the resource `doc`, as the package's own invocation. Answers how many happened.
    fn migrate_doc(&self, package: &Package, ty: &str, doc: &str) -> usize {
        let mut ran: usize = 0;
        for migration in package.meta.migrations() {
            let Some(target) = migration
                .params
                .first()
                .and_then(|target| package.meta.type_named(&target.ty))
            else {
                continue;
            };
            let target_ref = ResourceRef::root(doc, ty.to_owned());
            if target.id != ty || self.inner.store.migrated(&target_ref, &migration.id) {
                continue;
            }
            let at = Value::resource(&target_ref);
            // The migration of this resource is the workspace's once: the device whose turn it is
            // runs it, and the mark it writes in the resource tells every device it ran.
            let address = format!("{}/{doc}#{}", package.meta.app, migration.id);
            match self.inner.store.take_turn(&address, &Json::Null) {
                Turn::Take => {}
                Turn::Done(_) => continue,
                Turn::Later => {
                    self.inner.migrations_wait.set(true);
                    continue;
                }
            }
            // The package updating its own documents, not the person at the window: the change
            // is the package version's, under the platform's migration actor.
            let by = Actor::App(AppId::from(package.meta.app.as_str()));
            self.inner.store.migrating(&target_ref, &migration.id);
            let outcome = self
                .inner
                .runtime
                .invoke_action(&by, (migration.id.as_str(), vec![at]));
            let done = matches!(outcome, Ok(InvokeOutcome::Done(_)));
            if let Err(error) = self
                .inner
                .store
                .migrated_by(&target_ref, &migration.id, &by, done)
            {
                tracing::warn!(%error, "a migration that ran is not marked");
            }
            // A write the workspace refused is said in the app's window, in the workspace's
            // words: the person learns the app could not keep its records.
            if let Some(refused) = self.inner.store.take_refusal() {
                self.say_refused(refused);
            }
            match outcome {
                Ok(InvokeOutcome::Done(answer)) => {
                    self.inner.store.turn_done(
                        &address,
                        &Json::Null,
                        crate::triggers::answer_json(&answer),
                    );
                    ran = ran.saturating_add(1);
                }
                other => tracing::warn!(
                    app = package.meta.app,
                    migration = migration.name,
                    doc,
                    ?other,
                    "a migration did not run"
                ),
            }
        }
        ran
    }

    /// Say `refused`, why the workspace refused a write the app made by itself (a trigger, a
    /// migration), in the app's window: the workspace words it for the person.
    pub(crate) fn say_refused(&self, refused: String) {
        self.inner.runtime.say(tilolang_runtime::notice::Said {
            text: refused,
            kind: tilolang_runtime::notice::Kind::Error,
            undo: false,
        });
    }

    /// Whether a migration or a retired field [`Self::migrate`] met waits: it is worth asking
    /// again when what it waits for comes, a turn in time, a move, or the store's answer.
    #[must_use]
    pub fn migrations_wait(&self) -> bool {
        self.inner.migrations_wait.get()
            || self.inner.retire_waits.get()
            || self.inner.retire_answer_waits.get()
    }

    /// Whether a retired field waits for the store's answer on its way.
    #[must_use]
    pub fn retire_answer_waits(&self) -> bool {
        self.inner.retire_answer_waits.get()
    }

    /// Whether a migration of the package waits for its turn, which time ends, rather than a
    /// retired field waiting for the workspace's build, which it does not.
    #[must_use]
    pub fn migration_turn_waits(&self) -> bool {
        self.inner.migrations_wait.get()
    }

    /// Run what the packages declare comes due at `now` (seconds since the epoch): each
    /// trigger, for each document of its type, as the app's own invocation
    /// ([`crate::authority::trigger_actor`]), whose change documents in the same edit what
    /// the trigger last did for the document. Each run is the workspace's once, on the device
    /// whose turn it is ([`ResourceStore::take_turn`]); a run the devices missed while all were
    /// off runs once when one comes up. Returns how many ran here.
    pub fn run_triggers(&self, now: i64) -> usize {
        crate::triggers::run_due(self, &self.inner.triggers, now)
    }

    /// Read the workspace's members again as this host's store answers them now, and give them to
    /// the runtime whether or not a move was seen since the last read: what a trigger tells the
    /// workspace's members reads them as they stand when it runs.
    pub(crate) fn refresh_members(&self) {
        self.inner.members_stale.set(true);
        self.read_workspace_members();
    }

    /// Whether the workspace's members have been read: a reading has arrived, or the host is in
    /// no workspace whose members it could name. A trigger that may tell the members waits until
    /// it is so, rather than telling an empty list.
    #[must_use]
    pub(crate) fn members_known(&self) -> bool {
        self.inner.members_known.get()
    }

    /// Ask this host's store for the workspace's members, once while no reading has arrived: a
    /// due trigger waits for the reading then, and the store's notice that the members' record
    /// moved is what asks again — nothing is polled.
    pub(crate) fn ask_members_once(&self) {
        if !self.inner.members_asked.replace(true) {
            self.refresh_members();
        }
    }

    /// What this host's triggers that name a device land on `device`, the device of `person`,
    /// after `now`: the moments it arms its own wakeups for ([`crate::triggers::landing`]).
    #[must_use]
    pub fn landing(&self, device: &str, person: &str, now: i64) -> Vec<crate::triggers::Landing> {
        crate::triggers::landing(self, device, person, now)
    }

    /// The next instant strictly after `now` at which a trigger has something to run: what the
    /// host waits for, so nothing polls for it. `None` when no trigger will come due again, and
    /// while the workspace's members have not been read: a due trigger waits for that reading,
    /// and the store's notice that the members' record moved wakes the host when it arrives, so
    /// no window wakes for a run that cannot happen yet.
    #[must_use]
    pub fn next_trigger(&self, now: i64) -> Option<i64> {
        if !self.members_known() {
            return None;
        }
        crate::triggers::next_due(self, &self.inner.triggers, now)
    }

    /// Open the window of `app`'s root resource, through the default view of its type: its
    /// first root type with a default view, as the launcher opens an app.
    pub fn open_main(&self, app: &str) -> Result<ViewInstance, HostError> {
        self.open_layer(app, &RootView::default())
    }

    /// Whether the view `chosen` names in `app` fills a whole screen (`screen "Lock screen"`)
    /// rather than a window's frame: a host lays it at the display's full size with no app-window
    /// frame, as the session draws the shell and the lock screen. The root and the view resolve
    /// as [`Self::open_layer_at`] resolves them, without making what this device keeps of the app.
    #[must_use]
    pub fn opens_a_screen(&self, app: &str, chosen: &RootView) -> bool {
        let Some(package) = self.package(app) else {
            return false;
        };
        let view = match (&chosen.view, &chosen.root) {
            (Some(name), _) => package.view_id(name),
            (None, Some(_)) => self
                .root_type_of(app, chosen)
                .ok()
                .and_then(|ty| package.meta.default_view(&ty).map(str::to_owned)),
            (None, None) => package.main().map(|(view, _)| view),
        };
        view.and_then(|id| package.meta.views.iter().find(|view| view.id == id))
            .is_some_and(tilolang::meta::ViewMeta::is_screen)
    }

    /// Open the window of the layer `chosen` names in `app`: the root it names and the view it
    /// names ([`RootView::default`] takes the package's first root and that type's default
    /// view).
    pub fn open_layer(&self, app: &str, chosen: &RootView) -> Result<ViewInstance, HostError> {
        self.open_layer_at(app, chosen).map(|(_, view)| view)
    }

    /// [`Self::open_layer`] with the resource it opened: the window's level keeps the root it
    /// shows, so what is opened is resolved once rather than once for the root and once for the
    /// view.
    ///
    /// A view that takes nothing (`view phone()`, a shell's own screen for a host with no desktop)
    /// opens over the root without taking it: the root is the window's, and a view says whether it
    /// is one of its arguments.
    pub fn open_layer_at(
        &self,
        app: &str,
        chosen: &RootView,
    ) -> Result<(ResourceRef, ViewInstance), HostError> {
        self.open_layer_beside(app, chosen, &[])
    }

    /// [`Self::open_layer_at`] with the resources the view reads beside its root, passed after it
    /// in the order it declares them: a view of a package's own record that also reads the
    /// session's state (`view editor(m: Markup, c: session.Captures)`) opens with both.
    pub fn open_layer_beside(
        &self,
        app: &str,
        chosen: &RootView,
        beside: &[ResourceRef],
    ) -> Result<(ResourceRef, ViewInstance), HostError> {
        let root = self.root_of_layer(app, chosen)?;
        let view = self.open_view_beside(app, chosen, beside, &root)?;
        Ok((root, view))
    }

    /// [`Self::open_layer_beside`] around `root`, the root `chosen` names, as the caller already
    /// resolved it: a window that ran the root's opening before it showed the view keeps the root
    /// it resolved, and asks the store for it once rather than once for the opening and once for
    /// the view.
    ///
    /// # Errors
    ///
    /// The package is not loaded, or it declares no view for `chosen`.
    pub fn open_view_beside(
        &self,
        app: &str,
        chosen: &RootView,
        beside: &[ResourceRef],
        root: &ResourceRef,
    ) -> Result<ViewInstance, HostError> {
        let package = self
            .package(app)
            .ok_or_else(|| HostError::NotFound(format!("package {app}")))?;
        let view = match (&chosen.view, &chosen.root) {
            (Some(name), _) => package.view_id(name),
            (None, Some(_)) => package.meta.default_view(&root.ty).map(str::to_owned),
            (None, None) => package.main().map(|(view, _)| view),
        };
        let view = view.ok_or_else(|| {
            HostError::NotFound(format!(
                "a view for {} in {app}",
                chosen.view.as_deref().unwrap_or("the root")
            ))
        })?;
        let declared = package
            .meta
            .views
            .iter()
            .find(|meta| meta.id == view)
            .map_or(0, |meta| meta.params.len());
        let args = if declared == 0 {
            Vec::new()
        } else {
            let mut args = vec![Value::resource(root)];
            args.extend(
                beside
                    .iter()
                    .take(declared.saturating_sub(1))
                    .map(Value::resource),
            );
            args
        };
        // The view reads the names of the members as they stand: a reading served before it
        // opened is the view's baseline, not a movement it must be told of, since no view showed
        // a name before it.
        self.follow_members();
        Ok(self
            .inner
            .runtime
            .open_view(&self.inner.viewer, &view, args)?)
    }

    /// Open the window of `resource`, as `open(r)` in a view asks: through `view`, or the default
    /// view of its type.
    pub fn open_resource(
        &self,
        resource: &ResourceRef,
        view: Option<&str>,
    ) -> Result<ViewInstance, HostError> {
        Ok(self
            .inner
            .runtime
            .open_resource(&self.inner.viewer, resource, view)?)
    }

    /// Plan an action as the API would, without an API.
    ///
    /// # Errors
    /// As [`Planner::plan`].
    pub fn plan(&self, request: &PlanRequest<'_>) -> Result<DynAction, String> {
        self.inner.plan(request)
    }

    /// The published documents of the workspace: each resource of a loaded package with its type name.
    #[must_use]
    pub fn records(&self) -> Vec<(Rc<Package>, String, String)> {
        self.records_of(None)
    }

    /// The records of the app `app`'s own package ([`Self::records`]): the documents an instance
    /// of it holds, and the ones a call on it names. Asking only its package's types is what a
    /// surface with no window publishes, so opening one costs what the app keeps and not what the
    /// whole workspace does.
    #[must_use]
    pub fn records_of_app(&self, app: &str) -> Vec<(Rc<Package>, String, String)> {
        self.records_of(Some(app))
    }

    /// Every record [`Self::records`] answers, or only the app `app`'s own.
    fn records_of(&self, app: Option<&str>) -> Vec<(Rc<Package>, String, String)> {
        self.listed_records(app).unwrap_or_default()
    }

    /// The records [`Self::records`] answers, or only the app `app`'s own, as the store answered
    /// them: `None` while it has not answered a listing yet, which lists what it has not read
    /// rather than what the workspace holds. A type whose listing failed lists none of its
    /// records.
    #[must_use]
    pub fn listed_records(&self, app: Option<&str>) -> Option<Vec<(Rc<Package>, String, String)>> {
        let mut out = Vec::new();
        for package in self
            .packages()
            .into_iter()
            .filter(|package| app.is_none_or(|app| package.meta.app == app))
        {
            for declared in &package.meta.types {
                let docs = match self.inner.store.resources_of(&declared.id) {
                    Ok(docs) => docs,
                    Err(StoreError::Pending(_)) => return None,
                    Err(_) => Vec::new(),
                };
                for doc in docs {
                    if self.inner.store.kinds().page_item(&declared.id)
                        && ResourceRef::parse_id(&doc, declared.id.clone())
                            .is_none_or(|at| self.private_page_item(&at))
                    {
                        continue;
                    }
                    out.push((Rc::clone(&package), declared.name.clone(), doc));
                }
            }
        }
        Some(out)
    }

    /// Whether `module` is trusted code.
    #[must_use]
    pub fn trusts(&self, module: &ModuleHash) -> bool {
        self.inner
            .packages
            .borrow()
            .iter()
            .any(|package| &package.id == module)
    }

    /// The label of a published root resource of the type `ty`; see [`Self::label_at`].
    #[must_use]
    pub fn label_of(&self, doc: &str, ty: &str) -> String {
        self.label_at(&ResourceRef::root(doc, ty.to_owned()))
    }

    /// The label of the resource `at`, as it is published: its first text, and while it has
    /// none, what its package calls one of its type (see [`crate::publish::untitled`]); never its
    /// id.
    #[must_use]
    pub fn label_at(&self, at: &ResourceRef) -> String {
        self.label_words_at(at).0
    }

    /// [`Self::label_at`], with the message of its app's catalogue the label reads while no text
    /// of the resource names it: what history names it by in the reader's language.
    #[must_use]
    pub fn label_words_at(&self, at: &ResourceRef) -> (String, Option<String>) {
        if let Some(text) = self.inner.store.first_text(at) {
            return (text, None);
        }
        let package = self
            .inner
            .packages
            .borrow()
            .iter()
            .find(|package| {
                package
                    .meta
                    .types
                    .iter()
                    .any(|declared| declared.id == at.ty)
            })
            .cloned();
        match (package, lookup(&at.ty)) {
            (Some(package), Some(schema)) => {
                let words = self.runtime().words();
                let (key, _) = crate::publish::untitled_message(&package.meta, schema);
                (
                    crate::publish::untitled(&package.meta, schema, &*words),
                    Some(key),
                )
            }
            (None, Some(schema)) => (schema.spoken_name(), None),
            (_, None) => (at.ty.clone(), None),
        }
    }

    /// The argument of the type `ty` (as metadata writes it) of an action of `meta` that
    /// `json` gives, read as the API reads an invocation's arguments: a resource by its id, a
    /// case by its name, a person as the workspace target they are.
    pub fn argument(&self, meta: &Meta, json: &Json, ty: &str) -> Result<Value, String> {
        value_of(&self.inner, meta, json, ty)
    }
}

#[cfg(test)]
mod tests {
    use super::argument_json;
    use tilolang_runtime::meta::{Meta, Ty};
    use tilolang_runtime::value::Value;

    #[test]
    fn published_times_name_the_same_instant_across_offsets() {
        for (given, expected) in [
            ("2026-12-22T23:45:00-05:00", "2026-12-23T04:45:00Z"),
            ("2026-12-23T10:15:00+05:30", "2026-12-23T04:45:00Z"),
            ("2026-12-23T04:45:00+00:00", "2026-12-23T04:45:00Z"),
            ("2026-12-23T04:45:00Z", "2026-12-23T04:45:00Z"),
            ("2027-01-01T00:30:00.000+05:45", "2026-12-31T18:45:00Z"),
            ("2028-03-01t00:01:02+01:00", "2028-02-29T23:01:02Z"),
            ("2026-01-01T00:00:00.0000000000Z", "2026-01-01T00:00:00Z"),
            (
                "2026-01-01T00:00:00.00000000000+03:30",
                "2025-12-31T20:30:00Z",
            ),
            ("9999-12-30T22:00:00Z", "9999-12-30T22:00:00Z"),
            ("9999-12-31T03:45:00+05:45", "9999-12-30T22:00:00Z"),
            ("1969-12-31 23:59:59z", "1969-12-31T23:59:59Z"),
        ] {
            assert_eq!(
                super::time_value(given),
                Ok(Value::text(expected)),
                "{given}"
            );
        }
        for invalid in [
            "2026-02-30T10:00:00Z",
            "2026-12-22T10:00:00+24:00",
            "2026-12-22T10:00:00-01:60",
            "2026-12-22T10:00:00+0500",
            "2026-12-22T10:00:00",
            "2026-12-22T10:00:60Z",
            "2026-12-22T10:00:00.0000000001Z",
            "2026-12-22T10:00:00.5-03:30",
            "0000-01-01T00:00:00+01:00",
            "9999-12-31T23:59:59-01:00",
            "9999-12-31T23:59:59Z",
            "9999-12-30T22:00:01Z",
            "9999-12-31T03:45:01+05:45",
        ] {
            assert!(super::time_value(invalid).is_err(), "{invalid}");
        }
    }

    /// A `json.Value` argument is the document the code passed: an action called by its address
    /// receives its `arguments` object unchanged, never the runtime's tagged encoding of it.
    #[test]
    fn a_json_value_argument_travels_as_the_document_it_is() {
        let meta = Meta {
            app: "tilo.actions".to_owned(),
            ..Meta::default()
        };
        let document = serde_json::json!({"title": "Take the ferry"});
        let owner = |app: &str| -> Result<Meta, String> { Err(format!("no package {app}")) };
        assert_eq!(
            argument_json(
                &owner,
                &meta,
                &Value::Json(Box::new(document.clone())),
                &Ty::Json
            ),
            Ok(document)
        );
    }
}
