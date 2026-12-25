//! The walk of the published tree: from the workspace root to the resource an address names,
//! over whatever provider serves it.
//!
//! The root is the workspace. Its children are what publishes there: each app (running or
//! installed), the workspace's own resources (`workspace`), the host's services, the
//! workspace's folder (`files`) and its invocations (`invocations`), each with the provider
//! that serves it. Below a child, a name is resolved against that provider's live directory,
//! level by level, as deep as its resources nest. Every caller resolves addresses here: the MCP
//! tools, the REST API and the command line, each over its own [`ActionProvider`].

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tilo_lock::MutexRecover as _;

use super::level::read_on;
use super::{
    Address, Level, Node, Segment, Titles, TypeNames, app_meant, count_titles, is_program_form,
    level_of, path_name, pick, pick_action, place_among, rank,
};
use crate::ActionDescriptor;
use crate::InvocationId;
use crate::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationState,
};

/// Resource rows one directory level reads at most, across its pages.
pub const LEVEL_PAGES: usize = 4;
/// Times a name not found is looked for again, after pauses that double from 5 ms to 200 ms:
/// about seven tenths of a second in all.
const LOOKS_AGAIN: u32 = 8;
/// The moment those looks come to. A level that was read on past its bound is looked through
/// again only within it: one that takes longer to read whole is not read whole eight times.
const LOOKS_MOMENT: Duration = Duration::from_millis(700);
/// Rows asked per page.
pub const PAGE_ROWS: u32 = 128;
/// Containers at an app's top level whose contents the app's root also
/// offers: a notebook's pages are the app's own.
pub const ROOT_PEEK: usize = 3;
/// Containers a name that is not where it was looked for reads on, one by
/// one, before it is called missing.
pub const DEEP_READS: usize = 16;
/// Longest name asked of an app whole; a longer one is a key or an id.
const NAME_BYTES: usize = 256;
/// Resources a listing's first page holds: what a level read near is read to.
pub const LISTED_NEAR: usize = 40;
/// The longest pause between two reads of a directory level that keeps
/// changing while it is read.
pub const RESTART_PAUSE_MAX: Duration = Duration::from_millis(200);
/// Pages of installed apps read at most: a page holds 256.
const INSTALLED_PAGES: usize = 4;
/// How long a level that keeps moving on, or that its app cannot read now, is read again.
pub const LEVEL_WAIT: Duration = Duration::from_secs(5);
/// How long starting an app is followed, over as many waits as it takes.
pub const START_WAIT: Duration = Duration::from_secs(60);
/// How long one wait for an invocation to settle lasts when its caller names none.
pub const SETTLE_WAIT: Duration = Duration::from_secs(5);
/// Paths and apps a tree keeps resolved at most: a caller naming ever new paths does not grow
/// them without end.
pub const RESOLVED_PATHS: usize = 256;
/// The resolved paths a tree keeps for its listings, at most: a page of any listing reads the
/// one its cursor names, and a caller of thousands of anything holds only these.
const LISTING_RESOLUTIONS: usize = 32;
/// The app that shows the workspace's folder: the folder is every workspace's own, served
/// by the framework rather than installed into it.
pub const FILES_APP: &str = "so.tilo.file-explorer";
/// How long a catalogue page is waited for, and a workspace that refused it as not serving
/// yet: a server that restarted serves one again within a minute, and a call that gave up
/// sooner sent its caller after evidence it never had.
pub const ANSWER_WAIT: Duration = Duration::from_secs(60);

/// How a tree asks its provider for a catalogue page, when not by the provider's own
/// `query`: a bridge on a shared runtime asks off that runtime's thread.
pub type Asker<P> = Box<
    dyn Fn(
            &P,
            &Caller,
            CatalogueQuery,
        ) -> crate::remote::Pending<Result<CataloguePage, ActionCallError>>
        + Send
        + Sync,
>;

/// `future`'s output, or none once `wait` passed first.
pub async fn within<F: Future>(pause: &dyn Pause, wait: Duration, future: F) -> Option<F::Output> {
    Within {
        future: Box::pin(future),
        timer: pause.pause(wait),
    }
    .await
}

struct Within<F> {
    future: Pin<Box<F>>,
    timer: Pin<Box<dyn Future<Output = ()> + Send>>,
}

impl<F: Future> Future for Within<F> {
    type Output = Option<F::Output>;

    fn poll(
        mut self: Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        if let std::task::Poll::Ready(output) = self.future.as_mut().poll(context) {
            return std::task::Poll::Ready(Some(output));
        }
        self.timer.as_mut().poll(context).map(|()| None)
    }
}

/// How a tree waits: a pause between two reads of a directory that keeps moving, and the
/// clock its deadlines are measured on. The walk itself runs on no executor of its own, so
/// it builds wherever the provider does (a browser page included).
pub trait Pause: Send + Sync {
    /// Resolves once `how_long` has passed.
    fn pause(&self, how_long: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>>;
    /// Where this clock stands, from an origin of its own: only differences are read.
    fn now(&self) -> Duration;
}

/// The directory levels one call read, by the resource each holds.
pub type Levels = HashMap<String, Level>;

/// A path resolved against the live directory, kept for the pages that list on from it.
pub type ListingResolution = Arc<Resolved>;

/// Why an address did not resolve, or a call on it did not start. Each says what happened in
/// the words a caller is answered with ([`fmt::Display`]); a caller that tells a refusal apart
/// reads the variant.
#[derive(Clone, Debug)]
pub enum Unresolved {
    /// The provider refused a query asked on the way.
    Asked(ActionCallError),
    /// The provider dropped a query without answering it.
    Stopped,
    /// A directory kept moving on while it was read.
    KeptChanging,
    /// An app cannot read its directory right now.
    CannotListNow,
    /// What a query named could not be listed, and why.
    Unavailable(String),
    /// No resource under `at` goes by `name`; `has` are the addresses of those it lists.
    NoSuch {
        name: String,
        at: String,
        has: Vec<String>,
    },
    /// The app `name` is installed but runs nowhere; `opens` when the caller may start it.
    NotRunning { name: String, opens: bool },
    /// The caller may not start the app `name`.
    MayNotOpen { name: String },
    /// No running app is named `name`, and the installed ones could not be read.
    InstalledUnread {
        name: String,
        reason: Box<Unresolved>,
    },
    /// Starting `app_id` did not end in its running: how it ended instead, and the code its
    /// start failed with (empty when it did not fail).
    NotStarted {
        app_id: String,
        why: String,
        code: String,
    },
    /// What `app_id` lists has no action `action`; `said` names what it has.
    NoAction {
        app_id: String,
        action: String,
        said: String,
    },
    /// A name the walk could not place, said whole (one several resources or apps carry, a
    /// window of another app, an action no resource offers).
    Said(String),
}

impl Unresolved {
    /// Whether this is no refusal but what the address names, said: an app that is
    /// installed and not running. A listing answers it as its page.
    #[must_use]
    pub const fn is_note(&self) -> bool {
        matches!(self, Self::NotRunning { .. })
    }

    /// Whether this says the app that was asked has gone — its provider stopped answering, or
    /// answered that what it served is unavailable — so what a session kept of it is stale. A
    /// decision about a name, such as no resource by it, is not.
    #[must_use]
    pub const fn app_gone(&self) -> bool {
        matches!(
            self,
            Self::Stopped | Self::Asked(ActionCallError::Unavailable { .. })
        )
    }

    /// What this says, without the code it starts with.
    #[must_use]
    pub fn words(&self) -> String {
        let said = self.to_string();
        match said.split_once(": ") {
            Some((code, rest))
                if !code.is_empty()
                    && code
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'_') =>
            {
                rest.to_owned()
            }
            _ => said,
        }
    }
}

impl From<String> for Unresolved {
    fn from(said: String) -> Self {
        Self::Said(said)
    }
}

impl From<&str> for Unresolved {
    fn from(said: &str) -> Self {
        Self::Said(said.to_owned())
    }
}

impl From<ActionCallError> for Unresolved {
    fn from(refused: ActionCallError) -> Self {
        Self::Asked(refused)
    }
}

impl fmt::Display for Unresolved {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Asked(refused) => out.write_str(&refused.said()),
            Self::Stopped => out.write_str("the desktop's actions stopped answering"),
            Self::KeptChanging => {
                out.write_str("the app's directory kept changing while it was read; try again")
            }
            Self::CannotListNow => {
                out.write_str("the app cannot list what it has right now; try again")
            }
            Self::Unavailable(reason) | Self::Said(reason) => out.write_str(reason),
            Self::NoAction { said, .. } => write!(out, "unknown_action: {said}"),
            Self::NoSuch { name, at, has } if has.is_empty() => {
                write!(out, "no {name} in {at}; it lists nothing here")
            }
            Self::NoSuch { name, at, has } => {
                write!(out, "no {name} in {at}; it has: {}", list_names(has))
            }
            Self::NotRunning { name, opens: true } => write!(
                out,
                "not_found: {name} is installed but not running; start it with tilo_do {}#open, or run one of its actions and it starts first",
                path_name(name)
            ),
            Self::NotRunning { name, opens: false } => write!(
                out,
                "not_found: {name} is installed but not running, and {}",
                may_not_open(name)
            ),
            Self::MayNotOpen { name } => out.write_str(&may_not_open(name)),
            Self::InstalledUnread { name, reason } => write!(
                out,
                "no running app is named {name}, and the installed apps could not be read: {}",
                reason.words()
            ),
            // A start refused for a reason the same call is asked again for (the workspace
            // not serving the caller yet, or not answering) keeps that code before its words,
            // so a caller reading them is told to ask again rather than that nothing is there.
            Self::NotStarted { app_id, why, code } if ActionCallError::ask_again_code(code) => {
                write!(out, "{code}: {app_id} did not start: {why}")
            }
            Self::NotStarted { app_id, why, .. } => write!(out, "{app_id} did not start: {why}"),
        }
    }
}

impl std::error::Error for Unresolved {}

/// Why an installed app this caller may not open stays closed, and who changes that.
fn may_not_open(name: &str) -> String {
    format!(
        "this agent may not open {name}: the person decides which apps an agent may use in this workspace"
    )
}

/// How many names an error lists before it stops, the rest counted.
#[must_use]
pub fn list_names(names: &[String]) -> String {
    let mut shown: Vec<&str> = names
        .iter()
        .take(super::NAMES_LISTED)
        .map(String::as_str)
        .collect();
    let more = names.len().saturating_sub(super::NAMES_LISTED);
    let tail = format!("… +{more}");
    if more > 0 {
        shown.push(&tail);
    }
    shown.join(", ")
}

/// [`list_names`], or `none` for no names: an empty list reads as a sentence cut short.
#[must_use]
pub fn list_or_none(names: &[String]) -> String {
    if names.is_empty() {
        "none".to_owned()
    } else {
        list_names(names)
    }
}

/// The pause before the `read`th read of a directory level that keeps changing: none before
/// the second, then doubling from 5 ms to [`RESTART_PAUSE_MAX`].
#[must_use]
pub fn restart_pause(read: u32) -> Duration {
    let Some(doublings) = read.checked_sub(2) else {
        return Duration::ZERO;
    };
    Duration::from_millis(5)
        .checked_mul(1_u32.checked_shl(doublings).unwrap_or(u32::MAX))
        .map_or(RESTART_PAUSE_MAX, |pause| pause.min(RESTART_PAUSE_MAX))
}

/// Whether `id` is a chain's resource: the head of the items an app keeps as one list.
#[must_use]
pub fn is_chain(id: &str) -> bool {
    id.strip_prefix("chain:")
        .is_some_and(|document| !document.is_empty())
}

/// Put the resources the app `app_id` keeps, and the actions they place on the app, before the
/// others its directory holds: every app's directory publishes the workspace's documents, so a
/// document of a package the app's code uses may stand before the app's own.
fn app_first(app_id: &str, level: &mut Level) {
    level
        .children
        .sort_by_key(|node| !kept_by(&node.id, app_id));
    level
        .own
        .sort_by_key(|action| !kept_by(&action.address.resource, app_id));
}

/// Whether `id`, a published resource's id (`tl:<app>:<resource>`, or `tl:<app>` for the app's
/// own resource), is one the app `app` keeps: its own resource or one of its documents.
pub fn kept_by(id: &str, app: &str) -> bool {
    id.strip_prefix("tl:").is_some_and(|rest| {
        rest == app
            || rest
                .strip_prefix(app)
                .is_some_and(|rest| rest.starts_with(':'))
    })
}

/// The child of the workspace root a path starts with, as it was written (`browser@4711`). A
/// device's settings section (`devices/<id>/settings/power`) is the settings app's, as a person's
/// (`settings/appearance`) is; any other resource a device keeps of its own names its app right
/// after the device (`devices/<id>/<app>/…`), as a root each device keeps its own does. No app is
/// called `devices`.
#[must_use]
pub fn app_of(parsed: &Address) -> String {
    if device_section(parsed) {
        return tilo_app_id::apps::SETTINGS.to_owned();
    }
    if is_device_resource(parsed)
        && let Some(app) = parsed.segments.get(2)
    {
        return app.written();
    }
    parsed
        .segments
        .first()
        .map(Segment::written)
        .unwrap_or_default()
}

/// Whether `parsed` is a resource a device keeps of its own (`devices/<id>/…`).
#[must_use]
pub fn is_device_resource(parsed: &Address) -> bool {
    parsed
        .segments
        .first()
        .is_some_and(|first| first.written() == "devices")
}

/// Whether `parsed` names a device's settings section, which its app finds by its whole address.
fn device_section(parsed: &Address) -> bool {
    parsed
        .segments
        .first()
        .is_some_and(|first| first.written() == "devices")
        && crate::remote::settings_resources::is_section(&parsed.resource())
}

/// Whether `parsed` names an app after a device (`devices/<id>/<app>/…`), whose provider answers
/// at that address. The person's devices themselves (`devices`, `devices/<id>`) name none.
fn names_device_app(parsed: &Address) -> bool {
    is_device_resource(parsed) && parsed.segments.len() > 2 && !device_section(parsed)
}

/// The segments of a path below the child of the root it starts with: below its app, which a
/// device's own resources name after the device (`devices/<id>/<app>/…`).
#[must_use]
pub fn below_app(parsed: &Address) -> &[Segment] {
    if names_device_app(parsed) {
        return parsed.segments.get(3..).unwrap_or_default();
    }
    parsed.segments.get(1..).unwrap_or_default()
}

/// Whether a segment of `parsed` below its root child names a type the way a program writes
/// one (`tasks.Task`): only then are a program's type names asked for.
#[must_use]
pub fn names_a_type(parsed: &Address) -> bool {
    below_app(parsed)
        .iter()
        .any(|segment| is_program_form(&segment.written()))
}

/// Whether `name` names Files, every workspace's own folder: its name, the last part of its id,
/// or its id, in any case and however its words are parted (`file_explorer`).
#[must_use]
pub fn names_files(name: &str) -> bool {
    let name = super::folded(name);
    ["files", "file-explorer", FILES_APP]
        .iter()
        .any(|files| name == super::folded(files))
}

pub(super) const FOLDER_KIND: &str = "folder";
/// The kind a search names a file of the workspace's folder by, as the search publishes it.
pub(super) const FOUND_FILE: &str = "file";

/// A path below the workspace's Files root. An explicit device or window names its own
/// resources, and an action on the root itself may name a device operation.
pub(super) fn workspace_entry(parsed: &Address) -> bool {
    !is_device_resource(parsed) && !below_app(parsed).is_empty() && names_files(&app_of(parsed))
}

/// The app a name beginning with a kind names (`tasks.tracker` is the Tasks
/// app's tracker), when the name is one kind and no app: a kind is the app's
/// own name and one more word, and an item's kind names its collection after
/// that (`tasks.issues.issues`, `tasks.issues.links`), where a package's id is
/// a domain and its names.
#[must_use]
pub fn type_address(name: &str) -> Option<&str> {
    let (app, kind) = name.split_once('.')?;
    (!app.is_empty() && !kind.is_empty() && !kind.starts_with('.') && !kind.ends_with('.'))
        .then_some(app)
}

/// The running app `name` names among `running`: its id whole, or the last part of it.
///
/// # Errors
/// No running app is named so, or several are.
pub fn app_named(name: &str, running: &[&str]) -> Result<String, String> {
    if running.contains(&name) {
        return Ok(name.to_owned());
    }
    let mut by_tail = running
        .iter()
        .filter(|id| {
            id.rsplit('.')
                .next()
                .is_some_and(|tail| tail.eq_ignore_ascii_case(name))
        })
        .collect::<Vec<_>>();
    by_tail.dedup();
    match by_tail.as_slice() {
        [one] => Ok((**one).to_owned()),
        [] => Err(not_running(name, running)),
        many => Err(format!(
            "{name} names several running apps: {}; name one",
            many.iter().map(|id| **id).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// Why `app_id` cannot be addressed: what is running instead, under the
/// name to use for each, and how to start an app that is not.
#[must_use]
pub fn not_running(app_id: &str, running: &[&str]) -> String {
    let mut ids = running.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let listed = if ids.is_empty() {
        "no app is running".to_owned()
    } else {
        format!(
            "running: {}",
            ids.iter()
                .map(|id| match id.rsplit_once('.') {
                    Some((_, tail)) => format!("{id} ({tail})"),
                    None => (*id).to_owned(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    format!(
        "{app_id} is not running ({listed}); name a running app by its id, or start one with tilo_do <app>#open"
    )
}

/// Whether `provider`, listed as `entry`, is a window of an app, or a record a device serves under
/// the app's own id whoever has it open (a host serving its workspace's records): the app, live,
/// as opposed to a service of the host's that answers for an app id and names no record.
#[must_use]
pub fn is_window(provider: &str, entry: &Value) -> bool {
    provider.parse::<u64>().is_ok()
        || (entry["app_id"].as_str() == Some(provider)
            && entry["document_id"]
                .as_str()
                .is_some_and(|record| !record.is_empty()))
}

/// The published tree of one workspace as one caller walks it, over `P`.
///
/// It keeps what it read for the calls after: the directory levels of each provider, the
/// app each name means and the paths its listings resolved, each bounded. What it kept is
/// checked by the provider when a call reaches it, so a stale one costs a refusal, never a
/// wrong write; a refusal drops what was kept of that app ([`Self::forget_app`]).
#[derive(Clone)]
pub struct Tree<P> {
    provider: P,
    caller: Caller,
    workspace: String,
    pause: Arc<dyn Pause>,
    asker: Option<Arc<Asker<P>>>,
    /// The directory levels read, by the provider that serves them and the resource they hold.
    dirs: Arc<Mutex<HashMap<String, Levels>>>,
    /// Where each name was found: the provider a call found or started the app on, the app an
    /// installed name means, or a decision no grant can change — never what this caller may
    /// open, which the workspace decides on every call.
    apps: Arc<Mutex<HashMap<String, Looked>>>,
    /// The paths listings resolved, by the path as written and the directory revision they
    /// were resolved at.
    listings: Arc<Mutex<HashMap<(String, String), ListingResolution>>>,
    /// What each service of an app lists on the app's own level beside the service a path
    /// resolved at, by the service, the app as the path named it and how far it was read: kept
    /// with the catalogue revision every level of it was read at ([`Self::service_listed`]).
    services: Arc<Mutex<ServicesKept>>,
    /// The language its caller reads, stamped onto every catalogue page it asks for one that
    /// names none: a listing names its actions in it.
    language: Option<String>,
}

impl<P> Tree<P> {
    /// The tree of `workspace` as `caller` walks it over `provider`, pausing with `pause`.
    pub fn new(provider: P, caller: Caller, workspace: String, pause: Arc<dyn Pause>) -> Self {
        Self {
            provider,
            caller,
            workspace,
            pause,
            asker: None,
            dirs: Arc::default(),
            apps: Arc::default(),
            listings: Arc::default(),
            services: Arc::default(),
            language: None,
        }
    }

    /// The tree asking its catalogue pages with `asker` rather than the provider's `query`.
    #[must_use]
    pub fn asking(mut self, asker: Asker<P>) -> Self {
        self.asker = Some(Arc::new(asker));
        self
    }

    /// This tree read in `language` (`de-DE`), where a page it asks for names none: a listing
    /// names its actions in it.
    #[must_use]
    pub fn in_language(mut self, language: Option<String>) -> Self {
        self.language = language;
        self
    }

    /// [`Self::in_language`] on a tree already held.
    pub fn set_language(&mut self, language: Option<String>) {
        self.language = language;
    }

    /// The provider every call of this tree goes to.
    pub const fn provider(&self) -> &P {
        &self.provider
    }

    /// Who walks it.
    pub const fn caller(&self) -> &Caller {
        &self.caller
    }

    /// An app's directory revision covers its records. The grants of a
    /// delegated caller can change independently while its session stays open.
    pub(super) fn reuse_records(&self) -> bool {
        !self.caller.acting().is_agent()
    }

    /// The workspace it is the tree of.
    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    /// How it waits.
    pub fn pause(&self) -> &Arc<dyn Pause> {
        &self.pause
    }

    /// The resolution `path` was listed by at the directory revision `revision`, when this
    /// tree listed one: a later page reads by it instead of resolving the path again.
    pub fn listing_resolution(&self, path: &str, revision: &str) -> Option<ListingResolution> {
        if revision.is_empty() {
            return None;
        }
        self.listings
            .lock_recover()
            .get(&(path.to_owned(), revision.to_owned()))
            .cloned()
    }

    /// Keep the resolution `path` was listed by at `revision`, for the page that reads on
    /// from it. The newest [`LISTING_RESOLUTIONS`] are kept; what was listed before those is
    /// resolved again when it is listed again.
    pub fn remember_listing_resolution(
        &self,
        path: &str,
        revision: &str,
        resolved: &ListingResolution,
    ) {
        if revision.is_empty() {
            return;
        }
        let mut kept = self.listings.lock_recover();
        if kept.len() >= LISTING_RESOLUTIONS {
            kept.clear();
        }
        kept.insert((path.to_owned(), revision.to_owned()), Arc::clone(resolved));
    }
}

impl<P: ActionProvider + Sync + Clone + Send + 'static> Tree<P> {
    /// The provider's word on `invocation`, read off a runtime's worker
    /// ([`observed_off_the_worker`](crate::remote::observed_off_the_worker)): a provider that
    /// waits on a device must not wait on the worker the answer needs.
    pub(super) async fn observed(&self, invocation: &InvocationId) -> Option<InvocationState> {
        crate::remote::observed_off_the_worker(
            self.provider.clone(),
            self.caller.clone(),
            *invocation,
        )
        .await
    }

    /// One catalogue page asked of the provider as this tree's caller, waited for until it
    /// answers, for at most [`ANSWER_WAIT`]. A workspace that just started opens the documents
    /// a listing reads before it answers, and an ask given up sooner left the caller waiting
    /// for an answer it was already sent. A workspace a server is not serving yet refuses the
    /// ask and takes it once it does: its session moving is the signal to ask again.
    ///
    /// # Errors
    /// The provider refused it, did not answer in time, or dropped it unanswered.
    pub async fn ask(&self, mut query: CatalogueQuery) -> Result<CataloguePage, Unresolved> {
        // A page asked for in no language is read in the one this caller reads.
        if query.language.is_none() {
            query.language.clone_from(&self.language);
        }
        let until = self.pause.now().saturating_add(ANSWER_WAIT);
        let left = || until.saturating_sub(self.pause.now());
        loop {
            let asked = match &self.asker {
                Some(asker) => asker(&self.provider, &self.caller, query.clone()),
                None => self.provider.query(&self.caller, query.clone()),
            };
            // No answer is not an answer that nothing is there: the caller hears it went
            // unanswered, never that the path names nothing.
            let answer = match within(&*self.pause, left(), asked).await {
                None => return Err(Unresolved::Asked(ActionCallError::Unanswered)),
                Some(None) => return Err(Unresolved::Stopped),
                Some(Some(answer)) => answer,
            };
            if matches!(answer, Err(ActionCallError::NotReady))
                && let Some(moved) = self.provider.session_state_changed(&self.caller)
                && within(&*self.pause, left(), moved).await.is_some()
            {
                continue;
            }
            return answer.map_err(Unresolved::Asked);
        }
    }

    /// Every publisher in this caller's workspace, each by its provider id with what it is: an
    /// application's window (a numeric peer) or one of the host's own services
    /// (`tilo.desktop`), by the app id it answers for, and whether a listing browses it. Host
    /// services first, then windows oldest first, so the newest window of an app is its last
    /// entry. With them, the revision the provider answered at.
    ///
    /// # Errors
    /// The provider could not be asked.
    pub async fn providers(&self) -> Result<(String, Vec<(String, Value)>), Unresolved> {
        let page = self
            .ask(CatalogueQuery {
                max_results: 0,
                ..CatalogueQuery::default()
            })
            .await?;
        let mut listed = page
            .providers
            .into_iter()
            .filter(|provider| provider.workspace == self.workspace)
            .map(|provider| {
                let peer = provider.provider.parse::<u64>().ok();
                let mut entry = serde_json::json!({
                    "provider": provider.provider,
                    "app_id": provider.app_id,
                    "document_id": provider.document_id,
                    "browsable": provider.browsable,
                });
                if let (Some(peer), Some(fields)) = (peer, entry.as_object_mut()) {
                    fields.insert("peer_id".to_owned(), serde_json::json!(peer));
                    fields.insert(
                        "uri".to_owned(),
                        serde_json::json!(format!("tilo://apps/{peer}")),
                    );
                }
                (provider.provider, entry)
            })
            .collect::<Vec<_>>();
        listed.sort_by_key(|(provider, _)| (provider.parse::<u64>().ok(), provider.clone()));
        Ok((page.revision, listed))
    }
}

/// What an app name names.
#[derive(Clone)]
pub enum AppRef {
    /// A running publisher of the app: its newest window, the window the
    /// path named (`browser@4711`, `pinned`), or the host's own service
    /// answering for it (`desktop`).
    Running {
        app_id: String,
        provider: String,
        pinned: bool,
    },
    /// `opens` when this caller may start it.
    Installed { app_id: String, opens: bool },
}

impl AppRef {
    /// The app's id, as the workspace names it.
    pub fn app_id(&self) -> &str {
        match self {
            Self::Running { app_id, .. } | Self::Installed { app_id, .. } => app_id,
        }
    }
}

/// What looking a name up came to, as this tree keeps it.
///
/// Only where an app was found or started is kept, and a decision about a name that is no
/// permission answer (no app by it, or several). What this caller may open is never kept: the
/// workspace decides that on every call, so a grant withdrawn since the last call is refused by
/// the next one, and one given since is not refused from here.
#[derive(Clone)]
enum Looked {
    /// The app runs on this provider: a call found it there, or a start this session made put it
    /// there.
    Found(AppRef),
    /// The name means this installed app. Where the app is, never what this caller may do with
    /// it: every call that starts it is admitted by the workspace as it makes it.
    Named(String),
    /// A decision about the name that no grant can change.
    Refused(Unresolved),
}

/// The one resource an already-read level names exactly as `name`: its id
/// first, then its label. `None` for a name several resources carry, or one
/// none of them does.
fn named_among(level: &Level, name: &str) -> Option<Node> {
    let children = level.whole_children();
    if let [only] = children
        .iter()
        .filter(|node| node.names_id(name))
        .collect::<Vec<_>>()
        .as_slice()
    {
        return Some((*only).clone());
    }
    match children
        .iter()
        .filter(|node| node.answers_to(name) == Some(0))
        .collect::<Vec<_>>()
        .as_slice()
    {
        [only] => Some((*only).clone()),
        _ => None,
    }
}

/// An app installed for the workspace, as the workspace lists it.
pub struct InstalledApp {
    pub app_id: String,
    pub label: String,
    /// Whether this caller may open it: the workspace names an app it may
    /// not open without the action.
    pub opens: bool,
    /// What its signed package publishes (`surface.toml`), as the workspace's
    /// listing carries it: the types an agent reads before the app opens.
    pub surface: Option<String>,
}

impl InstalledApp {
    /// The app as naming it answers: its newest window `window` while it
    /// runs, else the app to open.
    pub fn named(&self, window: Option<String>) -> AppRef {
        let app_id = self.app_id.clone();
        match window {
            Some(provider) => AppRef::Running {
                app_id,
                provider,
                pinned: false,
            },
            None => AppRef::Installed {
                app_id,
                opens: self.opens,
            },
        }
    }
}

/// A path resolved against the live directory.
pub struct Resolved {
    pub app_id: String,
    pub provider: String,
    /// Written back as a path: the app and the names down to the target.
    pub path: String,
    /// The target resource; `None` for the app itself.
    pub node: Option<Node>,
    /// Actions on the target (the app's root actions for the app itself).
    pub actions: Vec<ActionDescriptor>,
    /// The service offering each action the app's other services published, where it is not
    /// the service the path resolved at: the listing shows the action from that service, and a
    /// call of it runs there.
    pub offered_by: HashMap<crate::ActionAddress, String>,
    /// The services of the app that could not be read, each with why: the listing holds what
    /// the others publish, and a name found nowhere says these may hold it.
    pub unread: Vec<(String, String)>,
    /// Its children (the app's resources for the app itself).
    pub children: Vec<Node>,
    /// The nodes this resolution passed through, root first.
    pub chain: Vec<Node>,
    /// The directory levels the resolution read, which what the call does
    /// next (finding the action that reads the target) reads again from
    /// here rather than asking the app twice.
    pub levels: Levels,
    /// The directory revision the target was found at.
    pub revision: String,
}

impl Resolved {
    /// The service of the app offering `address`, where it is one beside the service the path
    /// resolved at: what the app's listing shows the action from, and where its call runs.
    #[must_use]
    pub fn offering(&self, address: &crate::ActionAddress) -> Option<&str> {
        self.offered_by.get(address).map(String::as_str)
    }

    /// The services of the app that could not be read, said as a sentence a caller reads: `None`
    /// when every one was.
    #[must_use]
    pub fn unread_words(&self) -> Option<String> {
        (!self.unread.is_empty()).then(|| {
            self.unread
                .iter()
                .map(|(service, why)| format!("{service} could not be read: {why}"))
                .collect::<Vec<_>>()
                .join("; ")
        })
    }
}

/// What each service of an app listed, by the service, the app as a path named it and how far it
/// was read.
type ServicesKept = HashMap<(String, String, usize), ServiceListed>;

/// What one service of an app lists on the app's own level, and the catalogue revision it was
/// read at ([`Tree::service_listed`]).
#[derive(Clone)]
struct ServiceListed {
    revision: String,
    children: Vec<Node>,
    actions: Vec<ActionDescriptor>,
}

/// Whether `page` says of itself that it is not all there is and cannot be gone on from: it
/// stopped at a limit, is not the end and offers no cursor. An app answers so when its
/// directory cannot be read now and when a page of it broke off.
pub fn cannot_be_read_now(page: &crate::remote::CataloguePage) -> bool {
    page.budget_exhausted && !page.exhausted && page.next_cursor.is_empty()
}

impl<P: ActionProvider + Sync + Clone + Send + 'static> Tree<P> {
    /// One directory level: the resources under `parent` and their actions,
    /// over as many pages as a bounded read takes.
    pub async fn level(
        &self,
        provider: &str,
        parent: &str,
        levels: &mut Levels,
    ) -> Result<Level, Unresolved> {
        if let Some(read) = levels.get(parent) {
            return Ok(read.clone());
        }
        let read = self
            .read_level(provider, parent, None, usize::MAX)
            .await?
            .ok_or("the app's directory kept changing while it was read; try again")?;
        levels.insert(parent.to_owned(), read.clone());
        Ok(read)
    }

    /// One directory level, read as far as one page of a listing holds:
    /// enough to name a resource and what it holds on its first page, and
    /// extended by whoever pages past it ([`Self::level_reaching`],
    /// [`Self::level_holding`]). A listing reads one page of a directory of
    /// thousands per call, not a fixed stretch of it.
    pub async fn level_near(
        &self,
        provider: &str,
        parent: &str,
        levels: &mut Levels,
    ) -> Result<Level, Unresolved> {
        if let Some(read) = levels.get(parent) {
            return Ok(read.clone());
        }
        let read = self
            .read_level(provider, parent, None, LISTED_NEAR)
            .await?
            .ok_or("the app's directory kept changing while it was read; try again")?;
        levels.insert(parent.to_owned(), read.clone());
        Ok(read)
    }

    /// The directory levels this session read in `provider`, as the last call
    /// left them: what a call resolving a path there starts from.
    pub fn levels_kept(&self, provider: &str) -> Levels {
        self.dirs
            .lock_recover()
            .get(provider)
            .cloned()
            .unwrap_or_default()
    }

    /// Keep what a call resolving its path in `provider` read, for the calls
    /// after it: a write on another of the app's resources is resolved from
    /// what the workspace already answered.
    pub fn keep_levels(&self, provider: &str, levels: &Levels) {
        let mut dirs = self.dirs.lock_recover();
        if dirs.len() >= RESOLVED_PATHS && !dirs.contains_key(provider) {
            dirs.clear();
        }
        dirs.insert(provider.to_owned(), levels.clone());
    }

    /// Forget the app `app_id` the session found, after the workspace refused a
    /// call as one the app does not offer: the app or its directory moved
    /// since, so the next call looks both up again. What the workspace decided
    /// about other names — a name several apps carry, or none — is dropped with
    /// it: the catalogue moved, and the calls that follow read it once more.
    pub fn forget_app(&self, app_id: &str) {
        self.apps.lock_recover().retain(|_, looked| match looked {
            Looked::Found(app) => app.app_id() != app_id,
            // The binding is where the app was looked up: an app that moved is looked up again.
            Looked::Named(known) => known != app_id,
            Looked::Refused(_) => false,
        });
        self.dirs.lock_recover().clear();
        self.services.lock_recover().clear();
    }

    /// The app `name` means: a running one by its id or last part, else an
    /// installed one the workspace offers to open.
    ///
    /// Where a name was found is kept: every call in an app names it again, and
    /// looking it up asks the workspace which apps run and which are installed
    /// — two catalogue reads, for each call. So a running app is answered from
    /// here after the first call, as a name that means an installed app is, and
    /// so is a start this session made ([`Self::saw_running`]) and a decision
    /// about a name no grant can change. What this caller may open is not kept:
    /// an app that is not known to run here is looked up on every call, so a
    /// grant given or withdrawn is decided by the call it reaches. A call the
    /// app refuses drops what was kept ([`McpServer::forget_app`]), so an app
    /// that moved is looked up again.
    pub async fn app_ref(&self, name: &str) -> Result<AppRef, Unresolved> {
        let known = {
            let apps = self.apps.lock_recover();
            match apps.get(name) {
                Some(Looked::Found(app)) => Some(Ok(app.clone())),
                Some(Looked::Refused(why)) => Some(Err(why.clone())),
                // Where the name's app runs, if a call in this session found it running.
                Some(Looked::Named(app_id)) => apps.get(app_id).and_then(|found| match found {
                    Looked::Found(app) => Some(Ok(app.clone())),
                    _ => None,
                }),
                None => None,
            }
        };
        if let Some(known) = known {
            return known;
        }
        let looked;
        let answer = match self.app_ref_live(name).await {
            // Where the app runs, and nothing this caller may do with it.
            Ok(app @ AppRef::Running { .. }) => {
                looked = Looked::Found(app.clone());
                Ok(app)
            }
            // Where the name's app is installed. What this caller may open is not kept: every
            // call that starts the app is admitted by the workspace as it makes it.
            Ok(app @ AppRef::Installed { .. }) => {
                looked = Looked::Named(app.app_id().to_owned());
                Ok(app)
            }
            // A decision about the name that no grant can change: several apps carry it, or no
            // app answers to it. Kept, as a running app is. What could not be read now — a
            // catalogue that did not answer, a directory that kept moving — is asked again next
            // time.
            Err(why @ Unresolved::Said(_)) => {
                looked = Looked::Refused(why.clone());
                Err(why)
            }
            Err(other) => return Err(other),
        };
        let mut apps = self.apps.lock_recover();
        if apps.len() >= RESOLVED_PATHS && !apps.contains_key(name) {
            apps.clear();
        }
        apps.insert(name.to_owned(), looked);
        answer
    }

    /// Keep `app_id` as running on `provider`: what a start this session made, or a call an app
    /// answered at, proves. Every name this tree knew the app by is kept so too, so the call
    /// after a start invokes the app instead of starting it again.
    pub fn saw_running(&self, app_id: &str, provider: &str) {
        let running = AppRef::Running {
            app_id: app_id.to_owned(),
            provider: provider.to_owned(),
            pinned: false,
        };
        let mut apps = self.apps.lock_recover();
        for looked in apps.values_mut() {
            let known = match looked {
                // A name that pinned one window of the app keeps naming that window: only the
                // app found by its own names is what a start or a call says runs. A refusal
                // names no app that runs.
                Looked::Found(AppRef::Running { pinned: true, .. }) | Looked::Refused(_) => false,
                Looked::Found(app) => app.app_id() == app_id,
                Looked::Named(known) => known == app_id,
            };
            if known {
                *looked = Looked::Found(running.clone());
            }
        }
        if matches!(
            apps.get(app_id),
            Some(Looked::Found(AppRef::Running { pinned: true, .. }))
        ) {
            return;
        }
        if apps.len() >= RESOLVED_PATHS && !apps.contains_key(app_id) {
            apps.clear();
        }
        apps.insert(app_id.to_owned(), Looked::Found(running));
    }

    /// [`Self::app_ref`] as the live directory answers it, asked of the
    /// workspace: the app a running one is by its id or last part, else an
    /// installed one the workspace offers to open.
    pub async fn app_ref_live(&self, name: &str) -> Result<AppRef, Unresolved> {
        // Files is every workspace's own folder, served by the framework
        // rather than installed into it: `files#open` reaches it wherever the
        // workspace is, and puts a file into its tree.
        if names_files(name) {
            return Ok(AppRef::Installed {
                app_id: FILES_APP.to_owned(),
                opens: true,
            });
        }
        let (name, instance) = match name.rsplit_once('@') {
            Some((app, instance)) if !instance.trim().is_empty() => {
                (app.trim(), Some(instance.trim()))
            }
            _ => (name, None),
        };
        let (_, running) = self.providers().await?;
        if let Some(instance) = instance {
            return pinned_window(&running, name, instance);
        }
        let ids_where = |window: bool| {
            running
                .iter()
                .filter(|(provider, app)| is_window(provider, app) == window)
                .filter_map(|(_, app)| app["app_id"].as_str())
                .collect::<Vec<_>>()
        };
        let newest = |app_id: &str, window: bool| {
            running
                .iter()
                .rev()
                .filter(|(provider, app)| is_window(provider, app) == window)
                .find(|(_, app)| app["app_id"].as_str() == Some(app_id))
                .map(|(provider, _)| provider.clone())
        };
        let windows = ids_where(true);
        match app_named(name, &windows) {
            Ok(app_id) => {
                let provider =
                    newest(&app_id, true).ok_or_else(|| not_running(&app_id, &windows))?;
                return Ok(AppRef::Running {
                    app_id,
                    provider,
                    pinned: false,
                });
            }
            Err(error) if error.contains("names several") => return Err(error.into()),
            Err(_) => {}
        }
        let installed = self.installed().await;
        // The name the listing shows an app by (`Files`) is that app.
        // Prefer a live window/record provider, then a non-record host service
        // answering for the same app id (e.g. mail, calendar, assistant).
        if let Some(app) = installed
            .as_ref()
            .ok()
            .and_then(|apps| listed_as(apps, name))
        {
            return Ok(app.named(newest(&app.app_id, true).or_else(|| newest(&app.app_id, false))));
        }
        let services = ids_where(false);
        match app_named(name, &services) {
            Ok(app_id) => {
                if let Some(provider) = newest(&app_id, false) {
                    return Ok(AppRef::Running {
                        app_id,
                        provider,
                        pinned: false,
                    });
                }
            }
            Err(error) if error.contains("names several") => return Err(error.into()),
            Err(_) => {}
        }
        // An installed list that could not be read is said, never taken for
        // an empty one: the agent would conclude the app does not exist.
        let installed = installed.map_err(|reason| Unresolved::InstalledUnread {
            name: name.to_owned(),
            reason: Box::new(reason),
        })?;
        let ids = installed
            .iter()
            .map(|app| app.app_id.as_str())
            .collect::<Vec<_>>();
        match app_named(name, &ids) {
            Ok(app_id) => {
                let opens = installed
                    .iter()
                    .any(|app| app.app_id == app_id && app.opens);
                Ok(AppRef::Installed { app_id, opens })
            }
            Err(error) if error.contains("names several") => Err(error.into()),
            // No app is called exactly that: the name is read once more as a model writes one.
            Err(_) => freely_named(name, &running, &installed),
        }
    }

    /// The surface the app `app_id` publishes, as the workspace's catalogue carries it on the
    /// row the app's provider publishes: for an app that is no installed application, such as
    /// the workspace's own actions. Only a row of the app itself counts, since a workspace
    /// carries its own surface on a root row that a query for another app may answer beside the
    /// rows asked for. `None` when no row of the app names one.
    pub async fn surface_of(&self, app_id: &str) -> Option<String> {
        let page = self
            .ask(CatalogueQuery {
                app_id: Some(app_id.to_owned()),
                max_results: 8,
                ..CatalogueQuery::default()
            })
            .await
            .ok()?;
        page.rows
            .into_iter()
            .filter(|row| row.app_id == app_id)
            .find_map(|row| row.surface)
    }

    /// The apps installed for this workspace, with their labels and whether
    /// this caller may open them. The workspace answers them by their kind,
    /// whole, wherever they fall among its other rows (governance, shortcuts),
    /// so a workspace with many of those still lists every app.
    pub async fn installed(&self) -> Result<Vec<InstalledApp>, Unresolved> {
        let provider = crate::remote::workspace_provider(&self.workspace);
        let mut apps: Vec<InstalledApp> = Vec::new();
        let mut cursor = Vec::new();
        let mut revision = None;
        for _ in 0..INSTALLED_PAGES {
            let page = self
                .ask(CatalogueQuery {
                    provider: Some(provider.clone()),
                    resource_name: Some(crate::remote::APPLICATION_RESOURCE_KIND.to_owned()),
                    max_results: crate::remote::MAX_CATALOGUE_PAGE,
                    cursor: std::mem::take(&mut cursor),
                    revision: revision.take(),
                    ..CatalogueQuery::default()
                })
                .await?;
            for row in page.rows {
                let Some(app_id) = row
                    .resource
                    .id
                    .strip_prefix(crate::remote::APPLICATION_RESOURCE_PREFIX)
                    .filter(|app_id| !app_id.starts_with("host:"))
                else {
                    continue;
                };
                // The workspace offers an action on an app (open, or close
                // while it runs) only to a caller that may use it, and names
                // one it may not without any: a running app shows only its
                // close, and is still this caller's to open.
                let opens = row.action.is_some();
                match apps.iter_mut().find(|app| app.app_id == app_id) {
                    Some(app) => {
                        app.opens |= opens;
                        if row.surface.is_some() {
                            app.surface.clone_from(&row.surface);
                        }
                    }
                    None => apps.push(InstalledApp {
                        app_id: app_id.to_owned(),
                        label: row.resource.label.clone(),
                        opens,
                        surface: row.surface.clone(),
                    }),
                }
            }
            if page.exhausted || page.next_cursor.is_empty() {
                break;
            }
            cursor = page.next_cursor;
            revision = Some(page.revision);
        }
        Ok(apps)
    }

    /// The resources under `parent` that `name` names (by label or kind),
    /// asked of the app whole: one note among a notebook's thousands costs
    /// the rows naming it, not a page of every note. `None` when the app
    /// cannot say (a host from before parents were named answers about its
    /// top level), and the level is listed instead.
    pub async fn named(
        &self,
        provider: &str,
        parent: &str,
        name: &str,
    ) -> Result<Option<Level>, Unresolved> {
        let name = name.trim();
        if name.is_empty() || name.len() > NAME_BYTES {
            return Ok(None);
        }
        let Ok(page) = self
            .ask(CatalogueQuery {
                provider: Some(provider.to_owned()),
                parent_resource: (!parent.is_empty()).then(|| parent.to_owned()),
                resource_name: Some(name.to_owned()),
                max_results: PAGE_ROWS,
                ..CatalogueQuery::default()
            })
            .await
        else {
            return Ok(None);
        };
        if !page.exhausted
            || page.stale_cursor
            || page.rows.iter().any(|row| row.parent_resource != parent)
        {
            return Ok(None);
        }
        let mut named = level_of(&page.rows, parent);
        named.revision = page.revision;
        Ok(Some(named))
    }

    /// What `name` may mean at the app's level, asked by name: the app's top
    /// level and, inside each of its containers, what `name` names there,
    /// less what another of them owns; `None` when one cannot be asked.
    pub async fn named_at_app(
        &self,
        provider: &str,
        name: &str,
        levels: &mut Levels,
    ) -> Result<Option<Level>, Unresolved> {
        // What this call already holds of the app's own level answers the name
        // where it names one resource exactly: the session keeps the directory
        // it read, so a call on another of the app's resources costs itself.
        if let Some(root) = levels.get("").cloned()
            && let Some(only) = named_among(&root, name)
        {
            return Ok(Some(Level {
                own: Vec::new(),
                children: vec![only],
                revision: root.revision,
                pages: Arc::default(),
                before: Arc::default(),
            }));
        }
        // A name the app's own level carries is asked of the app by name
        // first: a chain it keeps is answered from the head part publishing
        // it, never a page of the listing built from every item the app
        // shows. A name no one resource there answers is listed as before.
        if let Some(among) = self.named(provider, "", name).await?
            && let [only] = among.children.as_slice()
        {
            return Ok(Some(Level {
                own: Vec::new(),
                children: vec![only.clone()],
                revision: among.revision,
                pages: Arc::default(),
                before: Arc::default(),
            }));
        }
        let root = self.level(provider, "", levels).await?;
        let mut revision = root.revision.clone();
        // A name the app's own level carries exactly is answered there: its id
        // first, then its label. The containers hold the resource's items,
        // and asking each of them for a name it is not (the resource's own
        // name, most often) lists every item it holds.
        let by_id: Vec<&Node> = root
            .children
            .iter()
            .filter(|node| node.names_id(name))
            .collect();
        let by_label: Vec<&Node> = root
            .children
            .iter()
            .filter(|node| node.answers_to(name) == Some(0))
            .collect();
        for named in [by_id, by_label] {
            if let [only] = named.as_slice() {
                return Ok(Some(Level {
                    own: Vec::new(),
                    children: vec![(**only).clone()],
                    revision,
                    pages: Arc::default(),
                    before: Arc::default(),
                }));
            }
        }
        let mut pool = root.children.clone();
        for container in root
            .children
            .iter()
            .filter(|node| node.container)
            .take(ROOT_PEEK)
        {
            let Some(inside) = self.named(provider, &container.id, name).await? else {
                return Ok(None);
            };
            revision = inside.revision;
            for child in inside.children {
                if !pool.iter().any(|seen| seen.id == child.id) {
                    pool.push(child);
                }
            }
        }
        let all = pool.clone();
        pool.retain(|node| !all.iter().any(|owner| owner.beside(node)));
        Ok(Some(Level {
            own: Vec::new(),
            children: pool,
            revision,
            pages: Arc::default(),
            before: Arc::default(),
        }))
    }

    /// The resource `segment` names under `parent` (the app itself for
    /// `None`), and the resources it was named among. A name only one
    /// resource there carries is asked of the app by name; anything else (a
    /// key, the start of a name, a name several carry, one that is not
    /// there) is decided on the whole level, as listing it shows. With them
    /// comes the directory revision it was found at. `at` is the address the
    /// level is listed at, which a name not found is answered with.
    pub async fn step(
        &self,
        provider: &str,
        at: &str,
        parent: Option<&Node>,
        segment: &str,
        levels: &mut Levels,
        forms: Option<&dyn TypeNames>,
    ) -> Result<(Node, Level), Unresolved> {
        let asked = match parent {
            Some(owner) if !levels.contains_key(&owner.id) => {
                self.named(provider, &owner.id, segment).await?
            }
            None => self.named_at_app(provider, segment, levels).await?,
            Some(_) => None,
        };
        if let Some(among) = asked {
            // What the app answered is the resource the segment names: one
            // whose id it is, before any label, else one its label names
            // exactly. Either costs the answer, not a read of the level.
            let mut named = among.children.iter().filter(|node| node.names_id(segment));
            if let (Some(only), None) = (named.next(), named.next()) {
                let only = only.clone();
                return Ok((only, among));
            }
            let mut named = among
                .children
                .iter()
                .filter(|node| node.answers_to(segment) == Some(0));
            if let (Some(only), None) = (named.next(), named.next()) {
                let only = only.clone();
                return Ok((only, among));
            }
        }
        // An app's directory is rebuilt whenever its document changes, and for an instant it
        // lists less than it has. A name not found is looked for again for a moment, the
        // levels read anew, before the app is said not to have it.
        let began = self.pause().now();
        let mut looks: u32 = 0;
        loop {
            // A level is read as far as its bound, and a directory that holds more goes on
            // past it. A name the pages read first do not carry is looked for on the pages
            // after them, to the directory's end, before it is looked for anywhere else: what
            // a resource holds is found under it wherever it falls in the directory, and
            // only a name no page carries is not there.
            let (picked, here) = if let Some(owner) = parent {
                self.level_holding(provider, &owner.id, levels, |level| {
                    Ok(pick(segment, level.whole_children(), forms)?.cloned())
                })
                .await?
            } else {
                let here = self.app_children(provider, levels).await?;
                (pick(segment, &here.children, forms)?.cloned(), here)
            };
            let found = match picked {
                Some(node) => Some(node),
                None => self.deep(provider, segment, parent, levels, forms).await?,
            };
            if let Some(found) = found {
                return Ok((found, here));
            }
            if looks >= LOOKS_AGAIN
                || (read_on(&here) && self.pause().now().saturating_sub(began) >= LOOKS_MOMENT)
            {
                // Each name as the address that takes it, not the word alone:
                // a caller reading where it went wrong writes the next call
                // from what it is told, and a word it cannot place is no
                // address at all.
                let addresses: Vec<_> = (here.children.iter())
                    .map(|node| format!("{at}/{}", node.name(&here.children)))
                    .collect();
                return Err(Unresolved::NoSuch {
                    name: segment.to_owned(),
                    at: at.to_owned(),
                    has: addresses,
                });
            }
            looks = looks.saturating_add(1);
            self.pause()
                .pause(restart_pause(looks.saturating_add(1)))
                .await;
            levels.clear();
        }
    }

    /// A resource `name` names somewhere below `within` (or anywhere in the
    /// app), found among the nodes this call has read and then by reading
    /// the containers it has not: a note's body is published beside the
    /// note rather than inside it, and its key says whose it is.
    pub async fn deep(
        &self,
        provider: &str,
        name: &str,
        within: Option<&Node>,
        levels: &mut Levels,
        forms: Option<&dyn TypeNames>,
    ) -> Result<Option<Node>, Unresolved> {
        let named = |levels: &Levels| {
            let pool: Vec<Node> = levels
                .values()
                .flat_map(|level| level.whole_children().iter())
                .filter(|node| {
                    within.is_none_or(|owner| {
                        node.key.contains(owner.token()) || Self::below(node, owner, levels)
                    }) && rank(name, node, forms).is_some()
                })
                .cloned()
                .collect();
            Ok(pick(name, &pool, forms)?.cloned())
        };
        self.deep_by(provider, levels, &[], named, |node| {
            node.container.then_some(0)
        })
        .await
    }

    /// The first row `found` answers among the levels this call has read, reading one more
    /// level at a time until it answers one or nothing is left to read: the level of the
    /// unread row `next` ranks lowest, where a row it ranks `None` is never read. A row is
    /// first asked for `names` ([`Self::named_kept`]) and read whole only after: one note among
    /// a notebook's thousands costs the rows naming it, and a level read whole stops at its
    /// bound before the rest.
    pub async fn deep_by(
        &self,
        provider: &str,
        levels: &mut Levels,
        names: &[&str],
        found: impl Fn(&Levels) -> Result<Option<Node>, Unresolved>,
        next: impl Fn(&Node) -> Option<u8>,
    ) -> Result<Option<Node>, Unresolved> {
        for _ in 0..=DEEP_READS {
            if let Some(node) = found(levels)? {
                return Ok(Some(node));
            }
            let unread = levels
                .values()
                .flat_map(|level| level.children.iter())
                .filter(|node| !levels.contains_key(&node.id))
                .filter_map(|node| {
                    let asked =
                        (names.iter()).all(|name| levels.contains_key(&kept(&node.id, name)));
                    Some(((asked, next(node)?), node.id.clone()))
                })
                .min_by_key(|(rank, _)| *rank);
            let Some(((asked, _), unread)) = unread else {
                return Ok(None);
            };
            if asked {
                self.level(provider, &unread, levels).await?;
            }
            for name in names.iter().filter(|_| !asked) {
                self.named_kept(provider, &unread, name, levels).await;
            }
        }
        Ok(None)
    }

    /// What `parent` answers `name` ([`Self::named`]), kept in `levels` beside the levels read
    /// whole so one walk asks it once: empty where the app cannot say.
    pub async fn named_kept(
        &self,
        provider: &str,
        parent: &str,
        name: &str,
        levels: &mut Levels,
    ) -> Level {
        let key = kept(parent, name);
        if let Some(answer) = levels.get(&key) {
            return answer.clone();
        }
        let answer = self.named(provider, parent, name).await.ok().flatten();
        let answer = answer.unwrap_or_default();
        levels.insert(key, answer.clone());
        answer
    }

    /// Whether `node`'s parent chain, as far as this call has read it,
    /// reaches `owner`.
    fn below(node: &Node, owner: &Node, levels: &Levels) -> bool {
        let mut parent = node.parent.clone();
        for _ in 0..8 {
            if parent.is_empty() {
                return false;
            }
            if parent == owner.id {
                return true;
            }
            let Some(next) = levels
                .values()
                .flat_map(|level| level.children.iter())
                .find(|candidate| candidate.id == parent)
            else {
                return false;
            };
            parent.clone_from(&next.parent);
        }
        false
    }

    /// Resolve a whole path. A segment written the way a program types a type (`tasks.Task`)
    /// is read as that type first: it names the resource whose published kind the listing
    /// prints that name for. Only a segment written that way is asked of the task's programs,
    /// so a path of titles (`notes/Todo`) does not start a task's host to read a name already
    /// said; a form no app declares falls back to the plain reading, where it may be a title.
    ///
    /// With the resolution come the forms it was read by (`None` when it was read plainly), so
    /// a caller that shows what it found names the type the same way without asking again.
    pub async fn resolve(
        &self,
        parsed: &Address,
        forms: Option<&dyn TypeNames>,
    ) -> Result<(Resolved, bool), Unresolved> {
        if let Some(forms) = forms.filter(|_| names_a_type(parsed)) {
            match self.resolve_with(parsed, Some(forms), usize::MAX).await {
                // A path of segments resolves to a resource only when it walked every one: an
                // empty chain is a name no resource answered.
                Ok(found) if !found.chain.is_empty() => return Ok((found, true)),
                Ok(_) => {}
                Err(note) if note.is_note() => {}
                Err(other) => return Err(other),
            }
        }
        self.resolve_with(parsed, None, usize::MAX)
            .await
            .map(|found| (found, false))
    }

    /// The target the settled address `path` names (`so.tilo.notes/notes/n1#find`), as an
    /// agent's call resolves one: the app the path starts with, started where this caller may
    /// and it runs nowhere, the resource its names walk to, and the action after `#` among what
    /// that resource publishes. A caller that cannot name a provider itself asks the dispatch
    /// for this, the one resolution every way in uses.
    ///
    /// # Errors
    /// The path names no action, the walk does not reach the resource, or the resource offers
    /// no action by that name.
    pub async fn target_at(
        &self,
        path: &str,
        arguments: &serde_json::Map<String, Value>,
    ) -> Result<crate::remote::RemoteActionTarget, String> {
        let parsed = Address::parse(path)?;
        let action = parsed.action.clone().ok_or_else(|| {
            format!("`{path}` names no action: write `<app>/<resource>#<action>`")
        })?;
        if let Some(target) = self.folder_target(&parsed, &action, arguments) {
            return Ok(target);
        }
        let (resolved, _) = self
            .resolve(&parsed, None)
            .await
            .map_err(|why| why.to_string())?;
        let picked = pick_action(&action, &resolved.actions, &resolved.path)?;
        Ok(crate::remote::RemoteActionTarget {
            provider: resolved.provider,
            address: picked.address.clone(),
        })
    }

    /// The target of Files' `action` on the workspace's own folder by a path in it, which starts
    /// no Files: a change or a put of content (`open` with `content` or `files`) is the device's
    /// that keeps the tree, and a read is the workspace's. `None` for any other call, and for one
    /// naming a `device`, whose own disk Files on that device changes or reads; a `read-text` of
    /// a path from `/` or `~` is a computer's own file, read there too.
    pub fn folder_target(
        &self,
        parsed: &Address,
        action: &str,
        arguments: &serde_json::Map<String, Value>,
    ) -> Option<crate::remote::RemoteActionTarget> {
        use crate::remote::{APPLICATION_OPEN_ACTION, RemoteActionTarget};
        if !below_app(parsed).is_empty()
            || !names_files(&app_of(parsed))
            || arguments.contains_key("device")
        {
            return None;
        }
        let puts = action == APPLICATION_OPEN_ACTION
            && (arguments.contains_key("content") || arguments.contains_key("files"));
        if puts || crate::remote::DEVICE_FILES_VERBS.contains(&action) {
            return Some(RemoteActionTarget {
                provider: crate::remote::DEVICE_FILES_PROVIDER.to_owned(),
                address: crate::api::ActionAddress::new(crate::remote::DEVICE_FILES_FOLDER, action),
            });
        }
        let on_a_computer = action == "read-text"
            && !arguments.contains_key("content")
            && arguments
                .get("file")
                .and_then(Value::as_str)
                .is_none_or(|file| file.trim_start().starts_with(['/', '~']));
        (crate::remote::WORKSPACE_FILES_READS.contains(&action) && !on_a_computer).then(|| {
            RemoteActionTarget {
                provider: crate::remote::workspace_provider(&self.workspace),
                address: crate::api::ActionAddress::new(
                    format!("{}{FILES_APP}", crate::remote::APPLICATION_RESOURCE_PREFIX),
                    action,
                ),
            }
        })
    }

    /// `parsed` resolved in the workspace's own folder, wherever its tree is kept — never in a
    /// window of Files, whose rows are that device's own folder: the workspace's files and
    /// folders are the rows the workspace's listing offers, and its reads are answered by
    /// whoever keeps the tree. `reaching` is how many of the folder's entries to read for a
    /// listing's page and one past it, or every one.
    ///
    /// # Errors
    /// The path names nothing in the folder, or the folder could not be read.
    pub async fn folder_resolved(
        &self,
        parsed: &Address,
        forms: Option<&dyn TypeNames>,
        reaching: usize,
    ) -> Result<Resolved, Unresolved> {
        let provider = crate::remote::workspace_provider(self.workspace());
        let app_id = FILES_APP.to_owned();
        let mut levels = Levels::new();
        let entries = below_app(parsed);
        if entries.is_empty() || is_device_resource(parsed) {
            return self
                .resolve_in(parsed, app_id, provider, true, forms, &mut levels, reaching)
                .await;
        }
        // The workspace provider also lists installed apps. Its Files container publishes
        // every entry by its full path, including the paths a listing escapes as one segment.
        // Look there directly so a missing or hidden file never resolves to an app.
        let root = format!("{}{app_id}", crate::remote::APPLICATION_RESOURCE_PREFIX);
        let name = entries
            .iter()
            .map(Segment::written)
            .collect::<Vec<_>>()
            .join("/");
        let find = |level: &Level| {
            level
                .whole_children()
                .iter()
                .find(|node| {
                    matches!(node.resource_type.as_str(), FOUND_FILE | FOLDER_KIND)
                        && node.label == name
                })
                .cloned()
        };
        let (entry, level) = match self.named(&provider, &root, &name).await? {
            Some(level) => (find(&level), level),
            None => {
                self.level_holding(&provider, &root, &mut levels, |level| Ok(find(level)))
                    .await?
            }
        };
        let node = entry.ok_or_else(|| {
            Unresolved::Said(format!("not_found: no {name} in {}", app_of(parsed)))
        })?;
        // A call needs only the action already published on the row. Only a listing
        // of the entry itself needs a page of what it holds.
        let children = if parsed.action.is_some() {
            Vec::new()
        } else {
            self.level_near(&provider, &node.id, &mut levels)
                .await?
                .children
        };
        let mut path = app_of(parsed).to_lowercase();
        for segment in entries {
            path.push('/');
            path.push_str(&path_name(&segment.written()));
        }
        Ok(Resolved {
            app_id,
            provider,
            path,
            node: Some(node.clone()),
            actions: node.actions.clone(),
            children,
            chain: vec![node],
            levels,
            revision: level.revision,
            offered_by: HashMap::new(),
            unread: Vec::new(),
        })
    }

    /// [`Self::resolve`] reading the names a path segment may go by as `forms` says they are
    /// written: a segment names a type by the name a listing prints for it (`tasks.Task`),
    /// which `forms` reads back as its kind. `reaching` is how many resources of an app's own
    /// page to read its containers for: a listing reads the page's end and one past it, and
    /// a read takes every one (`usize::MAX`).
    pub async fn resolve_with(
        &self,
        parsed: &Address,
        forms: Option<&dyn TypeNames>,
        reaching: usize,
    ) -> Result<Resolved, Unresolved> {
        if workspace_entry(parsed) {
            return self.folder_resolved(parsed, forms, reaching).await;
        }
        let mut levels = Levels::new();
        let reference = match self.app_ref(&app_of(parsed)).await {
            Ok(reference) => reference,
            Err(why) => match self.app_of_type(&app_of(parsed)).await {
                Some((app_id, provider, _)) => {
                    return self
                        .resolve_in(parsed, app_id, provider, true, forms, &mut levels, reaching)
                        .await;
                }
                None => return Err(why),
            },
        };
        // An app this tree found running is kept for the calls after this one, which is only
        // right while it still answers: one that stopped since is looked up again, so the call
        // after this refusal asks the workspace where the app is instead of failing here again.
        let about = reference.app_id().to_owned();
        let resolved = match reference {
            AppRef::Running {
                app_id,
                provider,
                pinned: true,
            } => {
                self.resolve_in(parsed, app_id, provider, true, forms, &mut levels, reaching)
                    .await
            }
            AppRef::Running {
                app_id, provider, ..
            } => {
                self.resolve_published(parsed, app_id, provider, true, forms, &mut levels, reaching)
                    .await
            }
            // Reading what an installed app holds starts it without a window, as an action on
            // it does: a path names the app's resources, not one of its processes.
            AppRef::Installed {
                app_id,
                opens: true,
            } => {
                let provider = self.started_provider(&app_id, None).await?;
                self.resolve_published(parsed, app_id, provider, true, forms, &mut levels, reaching)
                    .await
            }
            AppRef::Installed { opens: false, .. } => Err(Unresolved::NotRunning {
                name: app_of(parsed),
                opens: false,
            }),
        };
        if let Err(why) = &resolved
            && why.app_gone()
        {
            self.forget_app(&about);
        }
        resolved
    }

    /// [`Self::resolve_in`] the newest instance `newest` of `app_id`, or, when
    /// it has published nothing for the path, the app's older instances in
    /// turn. A path names the app, not one of its processes: an instance
    /// lists as running a moment before it publishes its directory, and must
    /// not hide an older one that has (an agent saw an app's actions, and
    /// the next call found none).
    pub async fn resolve_published(
        &self,
        parsed: &Address,
        app_id: String,
        newest: String,
        list: bool,
        forms: Option<&dyn TypeNames>,
        levels: &mut Levels,
        reaching: usize,
    ) -> Result<Resolved, Unresolved> {
        let published = |found: &Resolved| {
            !found.chain.is_empty() || !found.actions.is_empty() || !found.children.is_empty()
        };
        let first = self
            .resolve_in(
                parsed,
                app_id.clone(),
                newest.clone(),
                list,
                forms,
                levels,
                reaching,
            )
            .await;
        if first.as_ref().is_ok_and(published) {
            // An app several services publish (Settings: its sections, its Wi-Fi, its models)
            // is what all of them list: one service's resources are not the whole app.
            return match first {
                Ok(found) if list && found.node.is_none() => {
                    self.with_services(parsed, found, forms, reaching).await
                }
                other => other,
            };
        }
        // The levels here are the newest instance's: an older one keeps its
        // directory, and reading it under this one's name would name the wrong
        // resources.
        levels.clear();
        // Only then are the running apps asked again, for the older instances.
        let older: Vec<String> = self
            .providers()
            .await?
            .1
            .iter()
            .rev()
            .filter(|(_, app)| app["app_id"].as_str() == Some(app_id.as_str()))
            .map(|(peer, _)| peer.clone())
            .filter(|peer| *peer != newest)
            .collect();
        for provider in older {
            // Another service of the app names its resources among the ones the services listed
            // before it publish, as the app's listing names them ([`Self::with_services`]).
            if let Ok(Some(mut before)) = self.services_before(&app_id, &newest, &provider).await
                && let Ok(mut root) = self.level(&provider, "", levels).await
            {
                place_among(
                    root.children
                        .iter_mut()
                        .filter(|node| node.parent.is_empty()),
                    &mut before,
                );
                levels.insert(String::new(), root);
            }
            let resolved = self
                .resolve_in(
                    parsed,
                    app_id.clone(),
                    provider,
                    list,
                    forms,
                    levels,
                    reaching,
                )
                .await;
            if resolved.as_ref().is_ok_and(published) {
                return resolved;
            }
        }
        first
    }

    /// `found`, the app's own level as one service publishing the app lists it, with what every
    /// other service publishing the app lists beside it.
    async fn with_services(
        &self,
        parsed: &Address,
        mut found: Resolved,
        forms: Option<&dyn TypeNames>,
        reaching: usize,
    ) -> Result<Resolved, Unresolved> {
        let (revision, providers) = self.providers().await?;
        // A window, or a record a device serves, is the app live: it lists what it shows.
        if (providers.iter()).any(|(peer, app)| *peer == found.provider && is_window(peer, app)) {
            return Ok(found);
        }
        let services: Vec<String> = providers
            .into_iter()
            .filter(|(peer, app)| {
                app["app_id"].as_str() == Some(found.app_id.as_str())
                    && *peer != found.provider
                    && !is_window(peer, app)
            })
            .map(|(peer, _)| peer)
            .collect();
        // The app's own level is one level whoever publishes it: a title a service's resource
        // shares with one listed before it is placed after that one, which is the place a path
        // to it is resolved by.
        let mut seen = Titles::new();
        count_titles(
            found
                .children
                .iter()
                .filter(|child| child.parent.is_empty()),
            &mut seen,
        );
        // One resource and one action are one however many services publish them: the first in
        // that order keeps it, so each service after it is told what is taken in constant time,
        // not the whole of what stands before it.
        let mut held_children: HashSet<String> = found
            .children
            .iter()
            .map(|child| child.id.clone())
            .collect();
        let mut held_actions: HashSet<crate::ActionAddress> = found
            .actions
            .iter()
            .map(|action| action.address.clone())
            .collect();
        for provider in services {
            // One service that cannot be read is not the app: what the others publish is
            // listed and called, and the service is named where a name is found nowhere.
            let other = match self
                .service_listed(
                    parsed,
                    (&found.app_id, &provider),
                    &revision,
                    forms,
                    reaching,
                )
                .await
            {
                Ok(other) => other,
                Err(why) => {
                    tracing::warn!(
                        app = %found.app_id,
                        service = %provider,
                        error = %why,
                        "a service of the app could not be read; the app is read without it"
                    );
                    found.unread.push((provider, why.to_string()));
                    continue;
                }
            };
            let mut children: Vec<Node> = other
                .children
                .into_iter()
                .filter(|child| held_children.insert(child.id.clone()))
                .collect();
            place_among(
                children.iter_mut().filter(|child| child.parent.is_empty()),
                &mut seen,
            );
            let actions: Vec<ActionDescriptor> = other
                .actions
                .into_iter()
                .filter(|action| held_actions.insert(action.address.clone()))
                .collect();
            // The service publishing each action is the one the listing shows it from, so a
            // call of it runs there rather than at the service beside it.
            found.offered_by.extend(
                actions
                    .iter()
                    .map(|action| (action.address.clone(), provider.clone())),
            );
            found.children.extend(children);
            found.actions.extend(actions);
        }
        Ok(found)
    }

    /// What `service` of `app_id` lists on the app's own level, for [`Self::with_services`] to
    /// merge. A service whose every level answered at the catalogue's own revision `revision`
    /// is kept from that read until the catalogue's revision moves: the revision moves with any
    /// change to what it publishes, so what is kept is never stale. A service answering at a
    /// revision of its own is read on every call.
    async fn service_listed(
        &self,
        parsed: &Address,
        (app_id, service): (&str, &str),
        revision: &str,
        forms: Option<&dyn TypeNames>,
        reaching: usize,
    ) -> Result<ServiceListed, Unresolved> {
        let key = (service.to_owned(), app_of(parsed).to_lowercase(), reaching);
        let kept = self
            .services
            .lock_recover()
            .get(&key)
            .filter(|kept| {
                self.reuse_records() && !revision.is_empty() && kept.revision == revision
            })
            .cloned();
        if let Some(kept) = kept {
            return Ok(kept);
        }
        let mut levels = Levels::new();
        let other = self
            .resolve_in(
                parsed,
                app_id.to_owned(),
                service.to_owned(),
                true,
                forms,
                &mut levels,
                reaching,
            )
            .await?;
        let listed = ServiceListed {
            revision: revision.to_owned(),
            children: other.children,
            actions: other.actions,
        };
        let at_revision = self.reuse_records()
            && !revision.is_empty()
            && !other.levels.is_empty()
            && other
                .levels
                .values()
                .all(|level| level.revision == revision);
        let mut kept = self.services.lock_recover();
        if at_revision {
            if kept.len() >= RESOLVED_PATHS && !kept.contains_key(&key) {
                kept.clear();
            }
            kept.insert(key, listed.clone());
        } else {
            kept.remove(&key);
        }
        drop(kept);
        Ok(listed)
    }

    /// The titles the app's own level holds in what `newest` and the services listed before
    /// `provider` publish, as [`Self::with_services`] lists them; `None` when `provider` is no
    /// service listed beside `newest` (an older instance of the app, which names its own).
    async fn services_before(
        &self,
        app_id: &str,
        newest: &str,
        provider: &str,
    ) -> Result<Option<Titles>, Unresolved> {
        let providers = self.providers().await?.1;
        if (providers.iter()).any(|(peer, app)| peer == newest && is_window(peer, app)) {
            return Ok(None);
        }
        let services: Vec<String> = providers
            .into_iter()
            .filter(|(peer, app)| {
                app["app_id"].as_str() == Some(app_id) && peer != newest && !is_window(peer, app)
            })
            .map(|(peer, _)| peer)
            .collect();
        let Some(at) = services.iter().position(|service| service == provider) else {
            return Ok(None);
        };
        let mut seen = Titles::new();
        for peer in std::iter::once(newest).chain(services.iter().take(at).map(String::as_str)) {
            let root = self.level(peer, "", &mut Levels::new()).await?;
            count_titles(
                root.children.iter().filter(|node| node.parent.is_empty()),
                &mut seen,
            );
        }
        Ok(Some(seen))
    }

    /// Resolve the segments of `parsed` in the running app `app_id`, whose
    /// instance is `provider`. With `list`, what the target holds and the
    /// actions on it are read too; without, a resource on the path is only
    /// found (an action named on it is resolved by its address). `forms` is how
    /// a path segment may name a type the way a program types it
    /// (`tasks.Task`), as a listing names it. `reaching` is how far what an
    /// app's own page merges from its containers is read: a listing's end and
    /// one resource past it, or every one ([`Self::app_children_reading`]).
    pub async fn resolve_in(
        &self,
        parsed: &Address,
        app_id: String,
        provider: String,
        list: bool,
        forms: Option<&dyn TypeNames>,
        levels: &mut Levels,
        reaching: usize,
    ) -> Result<Resolved, Unresolved> {
        let app = app_of(parsed).to_lowercase();
        // What an action answered is a path the next call takes as it is:
        // `tasks.tracker/issues/7` names one resource whole, where its parts
        // named one at a time would name every kind that shares a word. A resource a device
        // keeps is named by the address its provider answers at (`devices/<id>/<app>`), which no
        // level of the app's own names.
        if type_address(&app_of(parsed)).is_some()
            || device_section(parsed)
            || names_device_app(parsed)
        {
            let address = parsed.resource();
            if let Some(found) = self
                .by_item_address(&app_id, &provider, &address, levels)
                .await?
            {
                return Ok(found);
            }
        }
        let mut chain: Vec<Node> = Vec::new();
        // What each resource on the path was named among, and the revision
        // the last of them was found at.
        let mut among: Vec<Vec<Node>> = Vec::new();
        let mut revision = String::new();
        // The address each level is listed at, as the app's own listing writes
        // it: what a name not found there is answered with.
        let mut at = app.clone();
        for segment in below_app(parsed) {
            let (found, siblings) = self
                .step(
                    &provider,
                    &at,
                    chain.last(),
                    &segment.written(),
                    levels,
                    forms,
                )
                .await?;
            at = format!("{at}/{}", found.name(&siblings.children));
            chain.push(found);
            among.push(siblings.children);
            revision = siblings.revision;
        }
        let mut here = match chain.last() {
            Some(_) if !list => Level::default(),
            Some(node) => self.level_near(&provider, &node.id, levels).await?,
            None => {
                // What the app's containers hold (a notebook's notes) is read for a listing.
                // An action named on the app is found on the app's own level first
                // ([`Self::pick_action_in`]): `notes#create-page` is the notebook's, and
                // reading every note to find it would grow with the notebook.
                let mut root = self.app_root(&app_id, &provider, levels).await?;
                if list {
                    root = self
                        .app_children_reading(&provider, levels, root, Some(reaching))
                        .await?;
                }
                as_the_service(&provider, &mut root);
                root
            }
        };
        // The app's own resources first, and the actions they place on it: an app's directory
        // publishes the workspace's documents, so a document of a package its code uses can
        // stand before the app's own. A read of the app answers the app's own root, and the
        // action `app#action` names is the app's.
        app_first(&app_id, &mut here);
        let mut written = app;
        if let Some(owner) = chain.last() {
            // Published beside the resource, not inside it, but its key says
            // whose it is: listed as one of its children.
            let token = owner.token().to_owned();
            let related: Vec<Node> = levels
                .values()
                .flat_map(|level| level.children.iter())
                .filter(|node| {
                    token.len() >= 8
                        && node.id != owner.id
                        && node.key.contains(&token)
                        && !here.children.iter().any(|child| child.id == node.id)
                })
                .cloned()
                .collect();
            here.children.extend(related);
        }
        let mut previous: Option<Node> = None;
        for ((node, siblings), segment) in chain.iter().zip(&among).zip(below_app(parsed)) {
            // A lookup by key can return just that row. Its title then looks unique even
            // when a sibling owns the unsuffixed name. Keep the key that resolved here.
            let asked = segment.written();
            if node.names_id(&asked) {
                written = format!("{written}/{}", path_name(&asked));
                previous = Some(node.clone());
                continue;
            }
            // Named against what it sits among and the resource it sits
            // under, whose title it may share.
            let mut named = siblings.clone();
            named.extend(previous.clone());
            written = format!("{written}/{}", node.found_name(&named));
            previous = Some(node.clone());
        }
        Ok(Resolved {
            app_id,
            provider,
            path: written,
            node: chain.last().cloned(),
            // A directory that hoists a resource's actions into its parent's
            // listing lists them there, not under the resource.
            actions: if here.own.is_empty() {
                chain
                    .last()
                    .map(|node| node.actions.clone())
                    .unwrap_or_default()
            } else {
                here.own
            },
            children: here.children,
            chain,
            levels: levels.clone(),
            revision,
            offered_by: HashMap::new(),
            unread: Vec::new(),
        })
    }
}

/// The key [`Tree::named_kept`] keeps what `parent` answered `name` under among a walk's levels,
/// which no resource id is.
fn kept(parent: &str, name: &str) -> String {
    format!("{parent}\u{0}{}", name.trim())
}

/// Why `name` names no app: how a running app is addressed, and the apps
/// running and installed.
fn no_app_named(name: &str, running: &[(String, Value)], installed: &[InstalledApp]) -> String {
    let running_ids = running
        .iter()
        .filter_map(|(_, app)| app["app_id"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    let installed_ids = installed
        .iter()
        .map(|app| app.app_id.clone())
        .collect::<Vec<_>>();
    format!(
        "unknown_app: no app {name}; name a running app by its id or last part, e.g. {}. Running {}; installed {}",
        running_ids.first().map_or("<app_id>", String::as_str),
        list_or_none(&app_names(&running_ids)),
        list_or_none(&app_names(&installed_ids)),
    )
}

/// The one installed app the listing shows by the name `name` (`Files` for
/// `file-explorer`), any case.
pub fn listed_as<'a>(installed: &'a [InstalledApp], name: &str) -> Option<&'a InstalledApp> {
    let mut named = installed
        .iter()
        .filter(|app| app.label.eq_ignore_ascii_case(name));
    named.next().filter(|_| named.next().is_none())
}

/// The app `name` means where no app is called exactly that: the name read once more as a
/// model writes one (`word_processor`, `WordProcessor`, `Word`), among the installed apps as
/// this caller is listed them and the apps of the providers it may use, and no others. What it
/// finds is opened and acted in as the listing says this caller may. A word that still names
/// none (`host` for the Browser, `so.tilo.browser`) is a guess, so the running apps are named
/// as they are to be addressed.
fn freely_named(
    name: &str,
    running: &[(String, Value)],
    installed: &[InstalledApp],
) -> Result<AppRef, Unresolved> {
    let listed: Vec<(&str, &str)> = installed
        .iter()
        .map(|app| (app.app_id.as_str(), app.label.as_str()))
        .chain(
            running
                .iter()
                .filter_map(|(_, app)| Some((app["app_id"].as_str()?, ""))),
        )
        .collect();
    let Some(app_id) = app_meant(name, &listed)? else {
        return Err(no_app_named(name, running, installed).into());
    };
    // Its newest window, or else whatever answers for it without one.
    let newest = |window: bool| {
        running
            .iter()
            .rev()
            .filter(|(provider, app)| is_window(provider, app) == window)
            .find(|(_, app)| app["app_id"].as_str() == Some(app_id.as_str()))
            .map(|(provider, _)| provider.clone())
    };
    if let Some(app) = installed.iter().find(|app| app.app_id == app_id) {
        return Ok(app.named(newest(true).or_else(|| newest(false))));
    }
    let provider = newest(true).or_else(|| newest(false));
    match provider {
        Some(provider) => Ok(AppRef::Running {
            app_id,
            provider,
            pinned: false,
        }),
        None => Err(no_app_named(name, running, installed).into()),
    }
}

pub fn app_names(ids: &[String]) -> Vec<String> {
    let mut names: Vec<String> = ids
        .iter()
        .map(|id| id.rsplit('.').next().unwrap_or(id).to_lowercase())
        .collect();
    names.sort();
    names.dedup();
    names
}

impl<P: ActionProvider + Sync + Clone + Send + 'static> Tree<P> {
    /// The app a kind names (`tasks.tracker` is the Tasks app's tracker), as
    /// the app id and the provider serving it: a kind begins with the app it
    /// belongs to. `None` when the name is no kind, or its app is not here or
    /// is not the agent's to open.
    ///
    /// An app that is installed but not running is started without a window,
    /// as an action on it is: a cold link addresses a resource of the app the
    /// device never showed, and the app that publishes it serves its kind once
    /// it runs.
    pub async fn app_of_type(&self, name: &str) -> Option<(String, String, bool)> {
        let app = type_address(name)?;
        let (app_id, provider, pinned) = match self.app_ref(app).await.ok()? {
            AppRef::Running {
                app_id,
                provider,
                pinned,
            } => (app_id, provider, pinned),
            AppRef::Installed {
                app_id,
                opens: true,
            } => {
                let provider = self.started_provider(&app_id, None).await.ok()?;
                (app_id, provider, false)
            }
            AppRef::Installed { opens: false, .. } => return None,
        };
        if pinned {
            return Some((app_id, provider, pinned));
        }
        // What the kind names, never one of the app's other documents that happens to be first:
        // a kind's directory lists a resource of it (`tasks.issues` is the issues' chain, and
        // `tasks.tracker` the tracker's own document). The app's documents are asked in turn,
        // newest first, and the first that lists the kind answers.
        let kind = name
            .strip_prefix(app)
            .and_then(|rest| rest.strip_prefix('.'))?
            .to_owned();
        let naming = |node: &Node| {
            node.resource_type == kind || node.resource_type.starts_with(&format!("{kind}."))
        };
        let mut candidates = vec![provider.clone()];
        if let Ok((_, running)) = self.providers().await {
            candidates.extend(
                running
                    .iter()
                    .rev()
                    .filter(|(_, app)| app["app_id"].as_str() == Some(app_id.as_str()))
                    .map(|(provider, _)| provider.clone()),
            );
        }
        candidates.dedup();
        for provider in candidates {
            let mut levels = Levels::new();
            let Ok(level) = self.level(&provider, "", &mut levels).await else {
                continue;
            };
            if level.children.iter().any(naming) {
                return Some((app_id, provider, false));
            }
        }
        Some((app_id, provider, false))
    }
}

/// The one window `instance` (a provider an `open` or `tilo_ls` named) among `running`, which
/// must be of the app `name`: the agent means that window, never another of the app's.
fn pinned_window(
    running: &[(String, Value)],
    name: &str,
    instance: &str,
) -> Result<AppRef, Unresolved> {
    let (provider, entry) = running
        .iter()
        .find(|(provider, _)| provider == instance)
        .ok_or_else(|| format!("no running window {instance}; tilo_ls lists the running apps"))?;
    let app_id = entry["app_id"]
        .as_str()
        .ok_or_else(|| format!("window {instance} names no app"))?
        .to_owned();
    if app_named(name, &[app_id.as_str()]).is_err() {
        return Err(format!(
            "window {instance} is {}, not {name}",
            app_names(std::slice::from_ref(&app_id)).join("")
        )
        .into());
    }
    Ok(AppRef::Running {
        app_id,
        provider: provider.clone(),
        pinned: true,
    })
}

/// The top level `root` of the host service `provider`, as the service itself
/// answers it.
pub fn as_the_service(provider: &str, root: &mut Level) {
    // A host service (the desktop's layout, on `desktop:session`)
    // publishes everything on its one resource: its actions are
    // the service's own, `desktop#<action>`. A resource's one
    // container (Tasks' tracker) holds what the app offers more.
    if provider.parse::<u64>().is_err()
        && root.own.is_empty()
        && let [only] = root.children.as_slice()
        && !only.container
    {
        root.own = only.actions.clone();
    }
    // A host service's one top resource holding more (a workspace's
    // governance, holding its servers and apps) is the service
    // itself: its actions are the service's own (`workspace#member.list`),
    // and what it holds is listed as the service's.
    if provider.parse::<u64>().is_err()
        && root.own.is_empty()
        && let [only] = root
            .children
            .iter()
            .filter(|node| node.parent.is_empty())
            .collect::<Vec<_>>()
            .as_slice()
        && only.container
    {
        let only = (*only).clone();
        root.own = only.actions;
        root.children.retain(|node| node.id != only.id);
    }
}
impl From<Unresolved> for String {
    fn from(unresolved: Unresolved) -> Self {
        unresolved.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outcome::{ActionOutput, InvocationId};
    use crate::remote::{
        ActionCallError, ActionProvider, CataloguePage, CatalogueProvider, CatalogueQuery,
        InvocationState, InvokeArgument, InvokeRequest, Pending, ReceiptStatus, RemoteActionTarget,
    };
    use crate::tree::{LsAsk, PlainForms, Walk};
    use std::sync::Arc;
    use std::time::Duration;

    /// A walk with no clock: no test here waits for one.
    struct NoPause;

    impl Pause for NoPause {
        fn pause(&self, _how_long: Duration) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
            Box::pin(std::future::ready(()))
        }

        fn now(&self) -> Duration {
            Duration::ZERO
        }
    }

    /// One browsable app's window and one a listing does not browse, as a workspace publishes
    /// them, with nothing in either directory. It keeps the language each page was asked in.
    #[derive(Clone, Default)]
    struct Published(std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>);

    impl ActionProvider for Published {
        fn query(
            &self,
            _caller: &Caller,
            query: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(query.language.clone());
            Pending::ready(Ok(if query.provider.is_some() {
                CataloguePage {
                    revision: "1".into(),
                    exhausted: true,
                    ..CataloguePage::default()
                }
            } else {
                CataloguePage {
                    revision: "1".into(),
                    providers: vec![
                        CatalogueProvider {
                            provider: "1".into(),
                            app_id: "so.tilo.notes".into(),
                            workspace: "acme".into(),
                            document_id: String::new(),
                            browsable: true,
                            live: false,
                        },
                        CatalogueProvider {
                            provider: "2".into(),
                            app_id: "so.tilo.hooks".into(),
                            workspace: "acme".into(),
                            document_id: String::new(),
                            browsable: false,
                            live: false,
                        },
                    ],
                    ..CataloguePage::default()
                }
            }))
        }

        fn invoke(
            &self,
            _caller: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<crate::remote::InvocationReceipt, ActionCallError>> {
            Pending::ready(Ok(crate::remote::InvocationReceipt {
                invocation: request.invocation,
                status: ReceiptStatus::Completed {
                    output: ActionOutput::default(),
                },
            }))
        }

        fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
            None
        }

        fn cancel(
            &self,
            _caller: &Caller,
            _id: &InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Ok(()))
        }
    }

    fn walk() -> Walk<Arc<Published>> {
        Walk::new(Tree::new(
            Arc::new(Published::default()),
            Caller::authenticated([1; 32], [2; 32]),
            "acme".to_owned(),
            Arc::new(NoPause),
        ))
    }

    #[tokio::test]
    async fn a_walk_names_its_rows_in_the_language_its_caller_reads() {
        let walk = walk();
        let pages = Arc::clone(&walk.provider().0);
        let _ = walk
            .clone()
            .in_language(Some("de-DE".to_owned()))
            .ls(LsAsk::default(), std::future::ready(None::<PlainForms>))
            .await
            .unwrap();
        let asked = pages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert!(!asked.is_empty(), "the walk asked for a page");
        assert!(
            asked
                .iter()
                .all(|language| language.as_deref() == Some("de-DE")),
            "every page is asked in the caller's language: {asked:?}"
        );
        // A walk that names no language asks for none: the workspace reads the person's own.
        pages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        let _ = walk
            .clone()
            .ls(LsAsk::default(), std::future::ready(None::<PlainForms>))
            .await
            .unwrap();
        let asked = pages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert!(
            asked.iter().all(Option::is_none),
            "a walk with no language asks for none: {asked:?}"
        );
    }

    #[tokio::test]
    async fn a_provider_a_listing_does_not_browse_is_still_reached_by_its_path() {
        let walk = walk();
        let (_, published) = walk.providers().await.unwrap();
        assert_eq!(published.len(), 2, "every publisher of the workspace");
        let walked = walk
            .ls(LsAsk::default(), std::future::ready(None::<PlainForms>))
            .await
            .unwrap();
        let listing = walked.listing.unwrap();
        let names: Vec<&str> = listing.rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["notes"], "the apps a listing shows");
        let reference = walk.app_ref("hooks").await.unwrap();
        assert!(
            matches!(reference, AppRef::Running { ref provider, .. } if provider == "2"),
            "a path naming it resolves where it runs"
        );
    }

    /// A notebook of twenty notes, two of them titled `Todo` (the second and the fourteenth),
    /// each holding one part, served four rows a page under cursors of the provider's own: a
    /// listing of more than a page reads on from where the page before stopped.
    #[derive(Clone, Default)]
    struct Notebook {
        offset_pages: bool,
        mixed_notes: bool,
        extra: usize,
        related: bool,
        change: Arc<std::sync::atomic::AtomicI32>,
        reads: Arc<std::sync::atomic::AtomicUsize>,
    }

    /// The notes [`Notebook`] holds: `(id, title)`.
    fn notes() -> Vec<(String, String)> {
        (0..20)
            .map(|at| {
                let title = if at == 1 || at == 13 {
                    "Todo".to_owned()
                } else {
                    format!("Note {at}")
                };
                (format!("note-{at}"), title)
            })
            .collect()
    }

    fn resource_row(
        parent: &str,
        id: &str,
        kind: &str,
        label: &str,
    ) -> crate::remote::CatalogueRow {
        crate::remote::CatalogueRow {
            provider: "1".into(),
            app_id: "so.tilo.notes".into(),
            parent_resource: parent.to_owned(),
            resource: crate::remote::CatalogueResource {
                id: id.to_owned(),
                kind: kind.to_owned(),
                label: label.to_owned(),
                presentation: None,
            },
            has_children: true,
            ..crate::remote::CatalogueRow::default()
        }
    }

    impl Notebook {
        fn rows(&self, parent: &str, query: &CatalogueQuery) -> Vec<crate::remote::CatalogueRow> {
            let mut rows: Vec<crate::remote::CatalogueRow> = match parent {
                "" => vec![resource_row("", "notebook", "notes.Notebook", "Notebook")],
                "notebook" => notes()
                    .iter()
                    .map(|(id, title)| resource_row("notebook", id, "notes.Note", title))
                    .collect(),
                note => vec![resource_row(
                    note,
                    &format!("{note}/part"),
                    "notes.Part",
                    "Part",
                )],
            };
            if self.offset_pages && parent.is_empty() {
                rows = ["create", "export", "import", "share", "sort"]
                    .into_iter()
                    .map(|name| {
                        let mut row = resource_row("", "notebook", "notes.Notebook", "Notebook");
                        row.action = Some(resource_action("notes.Notebook", "notebook", name));
                        row
                    })
                    .collect();
                if self.mixed_notes {
                    rows.extend((5..29).map(|n| {
                        let mut row = resource_row("", "notebook", "notes.Notebook", "Notebook");
                        row.action = Some(resource_action(
                            "notes.Notebook",
                            "notebook",
                            &format!("verb_{n}"),
                        ));
                        row
                    }));
                }
                if self.related {
                    let mut side = resource_row("", "notebook-side", "notes.Part", "Side");
                    side.has_children = false;
                    rows.push(side);
                    // Resolve through the whole root, where the sibling is visible.
                    if query.resource_name.is_some() {
                        rows.clear();
                    }
                }
            }
            rows
        }
    }

    impl ActionProvider for Notebook {
        fn query(
            &self,
            _caller: &Caller,
            query: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            if query.provider.is_none() {
                return Pending::ready(Ok(CataloguePage {
                    revision: "1".into(),
                    providers: vec![CatalogueProvider {
                        provider: "1".into(),
                        app_id: "so.tilo.notes".into(),
                        workspace: "acme".into(),
                        document_id: String::new(),
                        browsable: true,
                        live: false,
                    }],
                    ..CataloguePage::default()
                }));
            }
            let parent = query.parent_resource.clone().unwrap_or_default();
            let mut rows = self.rows(&parent, &query);
            if let Some(name) = &query.resource_name {
                rows.retain(|row| row.resource.label.eq_ignore_ascii_case(name));
            } else if !query.needle.is_empty() {
                rows.clear();
            }
            if self.offset_pages && parent == "notebook" {
                use std::sync::atomic::Ordering::Relaxed;
                self.reads.fetch_add(1, Relaxed);
                if self.mixed_notes {
                    rows.truncate(17);
                }
                let change = self.change.load(Relaxed);
                let revision = format!("r{change}");
                if query.revision.as_ref().is_some_and(|old| old != &revision) {
                    return Pending::ready(Ok(CataloguePage {
                        revision,
                        stale_cursor: true,
                        ..CataloguePage::default()
                    }));
                }
                rows.extend((0..self.extra).map(|n| {
                    resource_row("notebook", &format!("extra-{n}"), "notes.Note", "Todo")
                }));
                if change > 0 {
                    rows.push(resource_row("notebook", "later", "notes.Note", "Later"));
                } else if change < 0 {
                    rows.pop();
                }
                let from = if query.cursor.is_empty() {
                    0
                } else {
                    usize::try_from(u64::from_le_bytes(query.cursor.try_into().unwrap())).unwrap()
                };
                let end = from.saturating_add(3).min(rows.len());
                return Pending::ready(Ok(CataloguePage {
                    revision,
                    rows: rows.get(from..end).unwrap_or_default().to_vec(),
                    exhausted: end == rows.len(),
                    next_cursor: if end < rows.len() {
                        u64::try_from(end).unwrap().to_le_bytes().to_vec()
                    } else {
                        Vec::new()
                    },
                    ..CataloguePage::default()
                }));
            }
            let from: usize = String::from_utf8_lossy(&query.cursor)
                .strip_prefix('p')
                .and_then(|from| from.parse().ok())
                .unwrap_or(0);
            let end = if self.offset_pages {
                rows.len()
            } else {
                from.saturating_add(4).min(rows.len())
            };
            let more = end < rows.len();
            Pending::ready(Ok(CataloguePage {
                revision: "r1".into(),
                rows: rows.get(from..end).unwrap_or_default().to_vec(),
                exhausted: !more,
                next_cursor: if more {
                    format!("p{end}").into_bytes()
                } else {
                    Vec::new()
                },
                ..CataloguePage::default()
            }))
        }

        fn invoke(
            &self,
            _caller: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<crate::remote::InvocationReceipt, ActionCallError>> {
            Pending::ready(Ok(crate::remote::InvocationReceipt {
                invocation: request.invocation,
                status: ReceiptStatus::Completed {
                    output: ActionOutput::default(),
                },
            }))
        }

        fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
            None
        }

        fn cancel(
            &self,
            _caller: &Caller,
            _id: &InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn seventeen_notes_and_twenty_nine_actions_share_one_budget() {
        let provider = Arc::new(Notebook {
            offset_pages: true,
            mixed_notes: true,
            ..Notebook::default()
        });
        let walk = Walk::new(Tree::new(
            provider.clone(),
            Caller::authenticated([1; 32], [2; 32]),
            "acme".to_owned(),
            Arc::new(NoPause),
        ));
        let mut whole = Vec::new();
        for (limit, pages) in [
            (48, vec![(17, 29, 0)]),
            (17, vec![(17, 0, 29), (0, 17, 12), (0, 12, 0)]),
            (31, vec![(17, 14, 15), (0, 15, 0)]),
            (20, vec![(17, 3, 26), (0, 20, 6), (0, 6, 0)]),
            (40, vec![(17, 23, 6), (0, 6, 0)]),
        ] {
            let mut cursor: Option<String> = None;
            let mut seen = Vec::new();
            for (rows, actions, left) in pages {
                let page = walk
                    .ls(
                        LsAsk {
                            path: Some("notes/Notebook"),
                            cursor: cursor.as_deref(),
                            limit: Some(limit),
                            kind: None,
                        },
                        std::future::ready(None::<PlainForms>),
                    )
                    .await
                    .unwrap()
                    .listing
                    .unwrap();
                assert_eq!(
                    (page.rows.len(), page.actions.len(), page.left),
                    (rows, actions, Some(left))
                );
                seen.extend(page.rows.into_iter().map(|row| row.path));
                seen.extend(page.actions.into_iter().map(|action| action.id));
                cursor = page.next_cursor;
                assert_eq!(cursor.is_some(), left != 0);
            }
            if whole.is_empty() {
                whole = seen;
            } else {
                assert_eq!(seen, whole);
            }
        }
    }

    #[tokio::test]
    async fn actions_after_a_paged_directory_continue_once() {
        let walk = Walk::new(Tree::new(
            Arc::new(Notebook {
                offset_pages: true,
                ..Notebook::default()
            }),
            Caller::authenticated([1; 32], [2; 32]),
            "acme".to_owned(),
            Arc::new(NoPause),
        ));
        let ask = |limit| LsAsk {
            path: Some("notes/Notebook"),
            limit: Some(limit),
            ..LsAsk::default()
        };
        let forms = || std::future::ready(None::<PlainForms>);
        let whole = walk.ls(ask(100), forms()).await.unwrap().listing.unwrap();
        assert_eq!((whole.rows.len(), whole.actions.len()), (20, 5));
        let paths = |page: &crate::tree::answers::Listing| {
            page.rows
                .iter()
                .map(|row| row.path.clone())
                .collect::<Vec<_>>()
        };
        let verbs = |page: &crate::tree::answers::Listing| {
            page.actions
                .iter()
                .map(|action| action.id.clone())
                .collect::<Vec<_>>()
        };
        // One entry at a time, sparse provider pages, exact boundary,
        // a mixed page, and a one-entry tail.
        for limit in [0, 7, 20, 23, 24] {
            let mut cursor = None;
            let mut rows = Vec::new();
            let mut actions = Vec::new();
            for _ in 0..25 {
                let page = walk
                    .ls(
                        LsAsk {
                            cursor: cursor.as_deref(),
                            ..ask(limit)
                        },
                        forms(),
                    )
                    .await
                    .unwrap()
                    .listing
                    .unwrap();
                let size = page.rows.len() + page.actions.len();
                assert!((1..=limit.max(1)).contains(&size));
                assert!(actions.is_empty() || page.rows.is_empty());
                rows.extend(paths(&page));
                actions.extend(verbs(&page));
                if let Some(left) = page.left {
                    assert_eq!(rows.len() + actions.len() + left, 25);
                }
                cursor = page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            assert!(cursor.is_none());
            assert_eq!(rows, paths(&whole));
            assert_eq!(actions, verbs(&whole));
        }
        // An old end mark without an anchor or title counts must be
        // resolved from the start. A numeric offset remains a plain offset.
        let mixed = walk.ls(ask(23), forms()).await.unwrap().listing.unwrap();
        let written = mixed.next_cursor.unwrap();
        let old = written.split('.').take(4).collect::<Vec<_>>().join(".");
        assert_eq!(old.split('.').count(), 4);
        for cursor in [old.as_str(), "23", "999"] {
            let last = walk
                .ls(
                    LsAsk {
                        cursor: Some(cursor),
                        ..ask(23)
                    },
                    forms(),
                )
                .await
                .unwrap()
                .listing
                .unwrap();
            assert!(last.rows.is_empty());
            assert_eq!(last.actions.len(), if cursor == "999" { 0 } else { 2 });
            assert!(last.next_cursor.is_none());
        }
        let boundary = walk.ls(ask(20), forms()).await.unwrap().listing.unwrap();
        let mark = crate::tree::LsCursor::parse(&boundary.next_cursor.unwrap()).unwrap();
        assert_eq!(mark.after.as_deref(), Some("note-19"));
        assert!(mark.resume.is_some());
        assert!(
            walk.ls(
                LsAsk {
                    cursor: Some("bad"),
                    ..ask(2)
                },
                forms()
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn a_directory_tail_checks_its_revision_without_rewalking_the_notes() {
        use std::sync::atomic::Ordering::Relaxed;
        for change in [0, -1, 1] {
            let provider = Arc::new(Notebook {
                offset_pages: true,
                extra: 100,
                ..Notebook::default()
            });
            let walk = Walk::new(Tree::new(
                provider.clone(),
                Caller::authenticated([1; 32], [2; 32]),
                "acme".to_owned(),
                Arc::new(NoPause),
            ));
            let path = Some("notes/Notebook");
            let forms = || std::future::ready(None::<PlainForms>);
            let first = walk
                .ls(
                    LsAsk {
                        path,
                        limit: Some(123),
                        ..LsAsk::default()
                    },
                    forms(),
                )
                .await
                .unwrap()
                .listing
                .unwrap();
            assert_eq!(
                (first.rows.len(), first.actions.len(), first.left),
                (120, 3, Some(2))
            );
            let cursor = first.next_cursor.unwrap();
            assert!(provider.reads.swap(0, Relaxed) >= 40);
            provider.change.store(change, Relaxed);
            let rest = walk
                .ls(
                    LsAsk {
                        path,
                        cursor: Some(&cursor),
                        ..LsAsk::default()
                    },
                    forms(),
                )
                .await;
            if change == 0 {
                let last = rest.unwrap().listing.unwrap();
                assert_eq!(
                    (last.rows.len(), last.actions.len(), last.left),
                    (0, 2, Some(0))
                );
                assert_eq!(provider.reads.load(Relaxed), 1);
            } else {
                assert!(matches!(
                    rest,
                    Err(Unresolved::Asked(ActionCallError::StaleRevision))
                ));
            }
        }
    }

    #[tokio::test]
    async fn a_related_row_precedes_the_first_action_once() {
        let walk = Walk::new(Tree::new(
            Arc::new(Notebook {
                offset_pages: true,
                related: true,
                ..Notebook::default()
            }),
            Caller::authenticated([1; 32], [2; 32]),
            "acme".to_owned(),
            Arc::new(NoPause),
        ));
        let path = Some("notes/Notebook");
        let forms = || std::future::ready(None::<PlainForms>);
        let first = walk
            .ls(
                LsAsk {
                    path,
                    limit: Some(21),
                    ..LsAsk::default()
                },
                forms(),
            )
            .await
            .unwrap()
            .listing
            .unwrap();
        assert_eq!(first.rows.last().unwrap().label, "Side");
        assert!(first.actions.is_empty());
        let cursor = first.next_cursor.unwrap();
        let last = walk
            .ls(
                LsAsk {
                    path,
                    cursor: Some(&cursor),
                    ..LsAsk::default()
                },
                forms(),
            )
            .await
            .unwrap()
            .listing
            .unwrap();
        assert!(last.rows.is_empty());
        assert_eq!(last.actions.len(), 5);
        assert!(last.next_cursor.is_none());
    }

    #[tokio::test]
    async fn related_rows_and_names_survive_small_mixed_pages() {
        let walk = Walk::new(Tree::new(
            Arc::new(Notebook {
                offset_pages: true,
                related: true,
                ..Notebook::default()
            }),
            Caller::authenticated([1; 32], [2; 32]),
            "acme".to_owned(),
            Arc::new(NoPause),
        ));
        let mut expected = Vec::new();
        for limit in [100, 1, 4, 7, 19, 20, 22, 25] {
            let mut cursor = None;
            let mut seen = Vec::new();
            for _ in 0..26 {
                let page = walk
                    .ls(
                        LsAsk {
                            path: Some("notes/Notebook"),
                            limit: Some(limit),
                            cursor: cursor.as_deref(),
                            ..LsAsk::default()
                        },
                        std::future::ready(None::<PlainForms>),
                    )
                    .await
                    .unwrap()
                    .listing
                    .unwrap();
                assert!((1..=limit).contains(&(page.rows.len() + page.actions.len())));
                seen.extend(
                    page.rows
                        .into_iter()
                        .map(|row| (row.id, row.name, row.path)),
                );
                seen.extend(
                    page.actions
                        .into_iter()
                        .map(|a| (None, a.id, String::new())),
                );
                cursor = page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            assert!(cursor.is_none());
            assert_eq!(seen.len(), 26);
            assert_eq!(seen[20].0.as_deref(), Some("notebook-side"));
            assert_ne!(seen[1].2, seen[13].2);
            if limit == 100 {
                expected = seen;
            } else {
                assert_eq!(seen, expected, "limit {limit}");
            }
        }
    }

    /// The notebook's notes as a listing of `limit` rows a page names them, page after page, by
    /// id: what each row is called and the path that names it.
    async fn listed_notes(
        walk: &Walk<Arc<Notebook>>,
        limit: usize,
    ) -> Vec<(String, String, String)> {
        let mut named = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let listing = walk
                .ls(
                    LsAsk {
                        path: Some("notes/Notebook"),
                        cursor: cursor.as_deref(),
                        limit: Some(limit),
                        kind: Some("resources"),
                    },
                    std::future::ready(None::<PlainForms>),
                )
                .await
                .unwrap()
                .listing
                .unwrap();
            named.extend(listing.rows.iter().map(|row| {
                (
                    row.id.clone().unwrap_or_default(),
                    row.name.clone(),
                    row.path.clone(),
                )
            }));
            match listing.next_cursor {
                Some(next) => cursor = Some(next),
                None => return named,
            }
        }
    }

    /// Two notes sharing a title on either side of where a listing's page ends are named alike
    /// whether the listing is read in pages or whole, and each name reaches the note it was
    /// listed for: the page read on from a cursor places each note among those of its title
    /// as a read from the start does.
    #[tokio::test]
    async fn a_title_shared_across_a_page_boundary_names_the_same_rows_paged_and_whole() {
        let walk = Walk::new(Tree::new(
            Arc::new(Notebook::default()),
            Caller::authenticated([1; 32], [2; 32]),
            "acme".to_owned(),
            Arc::new(NoPause),
        ));
        let whole = listed_notes(&walk, 100).await;
        let paged = listed_notes(&walk, 5).await;
        assert_eq!(whole.len(), 20, "every note is listed: {whole:?}");
        assert_eq!(
            paged, whole,
            "a listing in pages names each note as the whole one does"
        );
        let todo = |id: &str| {
            whole
                .iter()
                .find(|(listed, _, _)| listed == id)
                .map(|(_, name, path)| (name.clone(), path.clone()))
                .unwrap()
        };
        assert_eq!(todo("note-1").0, "Todo", "the first of the title keeps it");
        assert_eq!(todo("note-13").0, "Todo 2", "the second wears its place");
        for (id, _, path) in &paged {
            let listing = walk
                .ls(
                    LsAsk {
                        path: Some(path),
                        ..LsAsk::default()
                    },
                    std::future::ready(None::<PlainForms>),
                )
                .await
                .unwrap()
                .listing
                .unwrap();
            let parts: Vec<Option<&str>> =
                listing.rows.iter().map(|row| row.id.as_deref()).collect();
            assert_eq!(
                parts,
                [Some(format!("{id}/part").as_str())],
                "{path} reaches the note it was listed for"
            );
        }
    }

    /// The app two services publish, as the session is: its own (`so.tilo.board`) offers a
    /// control titled "Tasks", and the services beside it (`board.services`) a record of the same
    /// title, holding one task, and another of notes.
    #[derive(Clone, Default)]
    struct Board;

    const BOARD: &str = "so.tilo.board";
    const BOARD_SERVICES: &str = "board.services";

    impl ActionProvider for Board {
        fn query(
            &self,
            _caller: &Caller,
            query: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            let Some(provider) = query.provider.clone() else {
                return Pending::ready(Ok(CataloguePage {
                    revision: "1".into(),
                    providers: [BOARD_SERVICES, BOARD]
                        .map(|provider| CatalogueProvider {
                            provider: provider.into(),
                            app_id: BOARD.into(),
                            workspace: "acme".into(),
                            document_id: String::new(),
                            browsable: true,
                            live: false,
                        })
                        .to_vec(),
                    ..CataloguePage::default()
                }));
            };
            let row = |parent: &str, id: &str, kind: &str, label: &str, holds: bool| {
                crate::remote::CatalogueRow {
                    provider: provider.clone(),
                    app_id: BOARD.into(),
                    parent_resource: parent.to_owned(),
                    resource: crate::remote::CatalogueResource {
                        id: id.to_owned(),
                        kind: kind.to_owned(),
                        label: label.to_owned(),
                        presentation: None,
                    },
                    has_children: holds,
                    ..crate::remote::CatalogueRow::default()
                }
            };
            let parent = query.parent_resource.clone().unwrap_or_default();
            let mut rows = match (provider.as_str(), parent.as_str()) {
                (BOARD, "") => vec![row("", "control", "tilo.ui.control", "Tasks", false)],
                (BOARD_SERVICES, "") => vec![
                    row("", "tasks", "board.Tasks", "Tasks", true),
                    row("", "notes", "board.Notes", "Notes", false),
                ],
                (BOARD_SERVICES, "tasks") => vec![row(
                    "tasks",
                    "tasks/water",
                    "board.Task",
                    "Water the plants",
                    false,
                )],
                _ => Vec::new(),
            };
            if let Some(name) = &query.resource_name {
                rows.retain(|row| row.resource.label.eq_ignore_ascii_case(name));
            } else if !query.needle.is_empty() {
                rows.clear();
            }
            Pending::ready(Ok(CataloguePage {
                revision: "r1".into(),
                rows,
                exhausted: true,
                ..CataloguePage::default()
            }))
        }

        fn invoke(
            &self,
            _caller: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<crate::remote::InvocationReceipt, ActionCallError>> {
            Pending::ready(Ok(crate::remote::InvocationReceipt {
                invocation: request.invocation,
                status: ReceiptStatus::Completed {
                    output: ActionOutput::default(),
                },
            }))
        }

        fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
            None
        }

        fn cancel(
            &self,
            _caller: &Caller,
            _id: &InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Ok(()))
        }
    }

    /// What `path` lists of the board, as one listing of every row.
    async fn board_listing(walk: &Walk<Arc<Board>>, path: &str) -> crate::tree::answers::Listing {
        walk.ls(
            LsAsk {
                path: Some(path),
                kind: Some("resources"),
                ..LsAsk::default()
            },
            std::future::ready(None::<PlainForms>),
        )
        .await
        .unwrap_or_else(|why| panic!("{path} lists: {why:?}"))
        .listing
        .unwrap_or_else(|why| panic!("{path} is a listing: {why}"))
    }

    /// A title the app's own service gives one resource and a service beside it gives another
    /// names each apart in the app's listing, and the name each is listed by reaches it: the
    /// second is placed after the first, in the listing and in a path alike.
    #[tokio::test]
    async fn a_title_two_services_of_an_app_share_names_each_its_own() {
        let walk = Walk::new(Tree::new(
            Arc::new(Board),
            Caller::authenticated([1; 32], [2; 32]),
            "acme".to_owned(),
            Arc::new(NoPause),
        ));
        let listing = board_listing(&walk, "board").await;
        let path_of = |id: &str| {
            listing
                .rows
                .iter()
                .find(|row| row.id.as_deref() == Some(id))
                .map_or_else(
                    || panic!("{id} is listed: {:?}", listing.rows),
                    |row| row.path.clone(),
                )
        };
        let (control, tasks) = (path_of("control"), path_of("tasks"));
        assert_ne!(control, tasks, "the control and the record are named apart");
        let held = board_listing(&walk, &tasks).await;
        let rows: Vec<Option<&str>> = held.rows.iter().map(|row| row.id.as_deref()).collect();
        assert_eq!(
            rows,
            [Some("tasks/water")],
            "{tasks} reaches the record the services publish"
        );
    }

    /// An app no window shows, published by two services of its own: the one listed first offers
    /// the app's verb on its package, the one listed after it a record of the app's with
    /// nothing of the kind. A server that keeps a person's workspace serves Chat so before
    /// anything opens Chat there.
    #[derive(Clone, Default)]
    struct Chat;

    const CHAT: &str = "so.tilo.chat";
    const CHAT_EMOJI: &str = "chat.emoji";

    fn resource_action(kind: &str, resource: &str, action: &str) -> crate::ActionDescriptor {
        crate::ActionDescriptor {
            did: None,
            state: crate::ActionState::default(),
            semantic_identity: None,
            address: crate::ActionAddress::new(resource, action),
            resource_kind: kind.into(),
            resource_label: resource.into(),
            action_label: action.into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: crate::ExecutionLocus::ClientLocal,
            kind: crate::OperationKind::Document,
            contract: crate::ActionContract::default(),
            input: crate::InputSpec::None,
            params: Vec::new(),
            view: None,
        }
    }

    #[tokio::test]
    async fn an_import_cannot_answer_for_an_apps_missing_or_denied_action() {
        use crate::remote::{CatalogueRow, TestProvider};
        use crate::tree::{CallAsk, Calling};

        const APP: &str = "so.tilo.calendar";
        const IMPORT: &str = "tl:so.tilo.tasks:root-list";
        let mut denied =
            resource_action("Calendars", "tl:so.tilo.calendar:root-calendar", "new_task");
        denied.contract.availability = crate::Availability::not_allowed(None);
        let service = TestProvider::new().with_catalogue(move |_, query| {
            assert_eq!(query.provider.as_deref(), Some("7"));
            let mut rows = Vec::new();
            if query.parent_resource.is_none() {
                for action in [
                    resource_action("Tasks", IMPORT, "new_task"),
                    resource_action("Tasks", IMPORT, "assign"),
                    denied.clone(),
                ] {
                    if query
                        .action
                        .as_ref()
                        .is_none_or(|name| *name == action.address.action)
                    {
                        rows.push(CatalogueRow::for_action("7", APP, action));
                    }
                }
            }
            Ok(CataloguePage {
                rows,
                exhausted: true,
                ..Default::default()
            })
        });
        let walk = Walk::new(Tree::new(
            Arc::new(service),
            Caller::authenticated([1; 32], [2; 32]),
            "acme".to_owned(),
            Arc::new(NoPause),
        ));
        let call = |path: String| {
            let walk = walk.clone();
            async move {
                let parsed = Address::parse(&path).unwrap();
                walk.call(CallAsk {
                    parsed: &parsed,
                    action: parsed.action.as_deref().unwrap(),
                    arguments: &serde_json::Map::new(),
                    wait_ms: None,
                    forms: None,
                    acting: Some((APP.into(), "7".into(), true)),
                })
                .await
            }
        };
        assert!(matches!(call(format!("{APP}#new_task")).await,
            Err(why) if why.to_string().starts_with("not_permitted:")));
        assert!(matches!(
            call(format!("{APP}#assign")).await,
            Ok(Calling::Unnamed { .. })
        ));
        // A path naming that resource explicitly still reaches its own offer.
        let Ok(Calling::At(found)) = call(format!("{APP}/{IMPORT}#new_task")).await else {
            panic!("the imported resource offers new_task")
        };
        assert_eq!(
            found.action.address,
            crate::ActionAddress::new(IMPORT, "new_task")
        );
    }

    #[tokio::test]
    async fn a_folder_change_is_described_only_from_the_callers_exact_offer() {
        use crate::remote::{
            CatalogueRow, DEVICE_FILES_FOLDER, DEVICE_FILES_PROVIDER, TestProvider,
        };

        let provider = DEVICE_FILES_PROVIDER;
        let folder = DEVICE_FILES_FOLDER;
        let mut write = resource_action(folder, folder, "write-file");
        write.params.push(crate::ActionParam::required(
            "name",
            crate::ParamType::Text,
            "Name",
        ));
        let mut page = CataloguePage {
            providers: vec![CatalogueProvider {
                provider: provider.into(),
                app_id: FILES_APP.into(),
                workspace: "acme".into(),
                browsable: true,
                ..CatalogueProvider::default()
            }],
            rows: vec![CatalogueRow::for_action(provider, FILES_APP, write.clone())],
            exhausted: true,
            ..CataloguePage::default()
        };
        let describe = |path: &'static str, reply: Result<CataloguePage, ActionCallError>| async move {
            let service = Arc::new(TestProvider::new().with_catalogue(move |_, query| {
                assert!(query.provider.is_none());
                assert_eq!(query.app_id.as_deref(), Some(FILES_APP));
                assert_eq!(
                    query.target,
                    Some(crate::ActionAddress::new(folder, "write-file"))
                );
                reply.clone()
            }));
            let walk = Walk::new(Tree::new(
                service.clone(),
                Caller::authenticated([1; 32], [2; 32]),
                "acme".into(),
                Arc::new(NoPause),
            ));
            let result = walk
                .ls(
                    LsAsk {
                        path: Some(path),
                        ..LsAsk::default()
                    },
                    std::future::ready(None::<PlainForms>),
                )
                .await;
            assert!(
                service.asked().is_empty(),
                "describing a write must not launch or invoke"
            );
            result
        };
        let path = "files#write-file";
        for alias in [
            path,
            "File_Explorer#write-file",
            "so.tilo.file-explorer#write-file",
        ] {
            let shown = describe(alias, Ok(page.clone())).await.unwrap();
            let listing = shown.listing.unwrap();
            assert_eq!(listing.actions.len(), 1);
            assert_eq!(listing.actions[0].id, "write-file");
            assert_eq!(listing.actions[0].params[0].name, "name");
            assert!(listing.actions[0].params[0].required);
        }
        assert!(matches!(
            describe(path, Err(ActionCallError::NotPermitted)).await,
            Err(Unresolved::Asked(ActionCallError::NotPermitted))
        ));
        page.stale_cursor = true;
        assert!(matches!(
            describe(path, Ok(page.clone())).await,
            Err(Unresolved::CannotListNow)
        ));
        page.stale_cursor = false;
        for (code, reason) in [("offline", "Device offline"), ("busy", "Wait: in use")] {
            write.contract.availability = crate::Availability::Unavailable {
                code: code.into(),
                reason: reason.into(),
            };
            page.rows[0].action = Some(write.clone());
            let Err(Unresolved::Unavailable(why)) = describe(path, Ok(page.clone())).await else {
                panic!("an unavailable offer must not declare a call");
            };
            assert_eq!(why, format!("action_unavailable: {code}: {reason}"));
        }
        write.contract.availability = crate::Availability::not_allowed(None);
        page.rows[0].action = Some(write);
        assert!(
            matches!(describe(path, Ok(page.clone())).await, Err(why) if why.to_string().starts_with("not_permitted:"))
        );
        page.rows[0].provider = "other".into();
        assert!(matches!(
            describe(path, Ok(page)).await,
            Err(Unresolved::NoAction { .. })
        ));
    }

    impl ActionProvider for Chat {
        fn query(
            &self,
            _caller: &Caller,
            query: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            let Some(provider) = query.provider.clone() else {
                return Pending::ready(Ok(CataloguePage {
                    revision: "1".into(),
                    providers: [CHAT, CHAT_EMOJI]
                        .map(|provider| CatalogueProvider {
                            provider: provider.into(),
                            app_id: CHAT.into(),
                            workspace: "acme".into(),
                            document_id: String::new(),
                            browsable: true,
                            live: false,
                        })
                        .to_vec(),
                    ..CataloguePage::default()
                }));
            };
            let offered = |resource: &str, action: &str| {
                crate::remote::CatalogueRow::for_action(
                    provider.clone(),
                    CHAT,
                    resource_action("chat.Resource", resource, action),
                )
            };
            let parent = query.parent_resource.clone().unwrap_or_default();
            let mut rows = match (provider.as_str(), parent.as_str()) {
                (CHAT, "") => vec![offered("tl:so.tilo.chat", "new_channel")],
                (CHAT_EMOJI, "") => vec![offered("emoji", "add-emoji")],
                _ => Vec::new(),
            };
            if let Some(target) = &query.target {
                rows.retain(|row| {
                    row.action
                        .as_ref()
                        .is_some_and(|action| action.address == *target)
                });
            }
            Pending::ready(Ok(CataloguePage {
                revision: "r1".into(),
                rows,
                exhausted: true,
                ..CataloguePage::default()
            }))
        }

        fn invoke(
            &self,
            _caller: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<crate::remote::InvocationReceipt, ActionCallError>> {
            Pending::ready(Ok(crate::remote::InvocationReceipt {
                invocation: request.invocation,
                status: ReceiptStatus::Completed {
                    output: ActionOutput::default(),
                },
            }))
        }

        fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
            None
        }

        fn cancel(
            &self,
            _caller: &Caller,
            _id: &InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Ok(()))
        }
    }

    /// An action of the app that one of its services offers is called there, though the app
    /// was resolved at another of its services: the call finds what the app's listing shows,
    /// never answering that the app has no such action.
    #[tokio::test]
    async fn an_action_one_service_of_an_app_offers_is_called_there() {
        let walk = Walk::new(Tree::new(
            Arc::new(Chat),
            Caller::authenticated([1; 32], [2; 32]),
            "acme".to_owned(),
            Arc::new(NoPause),
        ));
        let calls = |action: &'static str| {
            let walk = walk.clone();
            async move {
                let parsed = crate::tree::Address::parse(&format!("{CHAT}#{action}")).unwrap();
                let arguments = serde_json::Map::new();
                walk.call(crate::tree::CallAsk {
                    parsed: &parsed,
                    action,
                    arguments: &arguments,
                    wait_ms: None,
                    forms: None,
                    acting: None,
                })
                .await
            }
        };
        for (action, provider) in [("new_channel", CHAT), ("add-emoji", CHAT_EMOJI)] {
            match calls(action).await {
                Ok(crate::tree::Calling::At(call)) => assert_eq!(
                    (call.provider.as_str(), call.action.address.action.as_str()),
                    (provider, action),
                    "{action} is called at the service offering it"
                ),
                Ok(_) => panic!("{action} is called, not launched or left unnamed"),
                Err(why) => panic!("{action} is called: {why}"),
            }
        }
        match calls("no_such_action").await {
            Ok(crate::tree::Calling::Unnamed { error, .. }) => {
                assert!(error.contains("has no action no_such_action"), "{error}");
            }
            Ok(_) => panic!("an action no service offers is not called"),
            Err(why) => panic!("an action no service offers is left unnamed: {why}"),
        }
    }

    /// An app three services publish, `alpha`, `bravo` and the newest, `charlie`, each laid out
    /// as a case says: its copy of an action on the app's root, or on a resource a container of
    /// its root holds. Every copy is on the same resource, so copies share an address and are
    /// told apart by their labels and the service answering for them.
    #[derive(Clone, Default)]
    struct Duet {
        ran: Arc<std::sync::Mutex<Vec<String>>>,
        /// What each service publishes under each parent resource (`""` its root).
        rows: Arc<std::sync::Mutex<Vec<(String, String, crate::remote::CatalogueRow)>>>,
        /// How many times the workspace's catalogue was read.
        asked: Arc<std::sync::atomic::AtomicUsize>,
        /// The catalogue's revision, which every page answers at, as the workspace's broker
        /// answers every host service's: it moves with any change to what a service publishes.
        version: Arc<std::sync::atomic::AtomicU64>,
        /// A service whose every read fails.
        unreadable: Option<&'static str>,
    }

    const DUET: &str = "duet.duet";
    const DUET_ALPHA: &str = "duet.alpha";
    const DUET_BRAVO: &str = "duet.bravo";
    const DUET_CHARLIE: &str = "duet.charlie";

    /// Where a service of [`Duet`] offers its copy of an action.
    #[derive(Clone, Copy)]
    enum Offers {
        /// On its one root resource, so the action is the service's own.
        Root,
        /// On a resource a container at its root holds, beside another root resource.
        Held,
    }

    fn duet_action(action: &str, label: &str) -> crate::ActionDescriptor {
        crate::ActionDescriptor {
            did: None,
            state: crate::ActionState::default(),
            semantic_identity: None,
            address: crate::ActionAddress::new("duet.board", action),
            resource_kind: "duet.Resource".into(),
            resource_label: "duet.board".into(),
            action_label: label.into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: crate::ExecutionLocus::ClientLocal,
            kind: crate::OperationKind::Document,
            contract: crate::ActionContract::default(),
            input: crate::InputSpec::None,
            params: Vec::new(),
            view: None,
        }
    }

    /// One row of a service of the app: a resource under `parent`, whether it holds rows below
    /// it, and the action it offers.
    fn duet_row(
        provider: &str,
        resource: &str,
        parent: &str,
        container: bool,
        action: Option<crate::ActionDescriptor>,
    ) -> crate::remote::CatalogueRow {
        crate::remote::CatalogueRow {
            provider: provider.into(),
            app_id: DUET.into(),
            parent_resource: parent.into(),
            resource: crate::remote::CatalogueResource {
                id: resource.into(),
                kind: "duet.Resource".into(),
                label: resource.into(),
                presentation: None,
            },
            action,
            has_children: container,
            ..crate::remote::CatalogueRow::default()
        }
    }

    impl Duet {
        /// The app with each service offering `(service, action id, label, where)`.
        fn of(offers: &[(&str, &str, &str, Offers)]) -> Self {
            let mut rows = Vec::new();
            for &(provider, action, label, offers) in offers {
                let action = Some(duet_action(action, label));
                let row = |parent: &str, resource: &str, container, action| {
                    (
                        provider.to_owned(),
                        parent.to_owned(),
                        duet_row(provider, resource, parent, container, action),
                    )
                };
                match offers {
                    Offers::Root => rows.push(row("", "duet.board", false, action)),
                    Offers::Held => {
                        let desk = format!("{provider}.desk");
                        rows.push(row("", &desk, true, None));
                        rows.push(row("", &format!("{provider}.lounge"), false, None));
                        rows.push(row(&desk, "duet.board", false, action));
                    }
                }
            }
            Self {
                rows: Arc::new(std::sync::Mutex::new(rows)),
                ..Self::default()
            }
        }

        /// The app with `service` answering no read.
        fn unreadable(self, service: &'static str) -> Self {
            Self {
                unreadable: Some(service),
                ..self
            }
        }

        /// `service` labels its action `id` `label` now, and the catalogue's revision moves.
        fn relabel(&self, service: &str, id: &str, label: &str) {
            let mut rows = self
                .rows
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (offering, _, row) in rows.iter_mut() {
                if let Some(action) = row.action.as_mut()
                    && offering == service
                    && action.address.action == id
                {
                    action.action_label = label.into();
                }
            }
            drop(rows);
            self.version
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }

        fn asked(&self) -> usize {
            self.asked.load(std::sync::atomic::Ordering::Relaxed)
        }

        /// The service publishing the copy of an action with this id and label.
        fn service_of(&self, id: &str, label: &str) -> String {
            self.rows
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .find_map(|(provider, _, row)| {
                    row.action
                        .as_ref()
                        .is_some_and(|action| {
                            action.address.action == id && action.action_label == label
                        })
                        .then(|| provider.clone())
                })
                .unwrap_or_else(|| panic!("no service offers {id} labelled {label}"))
        }
    }

    impl ActionProvider for Duet {
        fn query(
            &self,
            _caller: &Caller,
            query: CatalogueQuery,
        ) -> Pending<Result<CataloguePage, ActionCallError>> {
            self.asked
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let revision = format!(
                "v{}",
                self.version.load(std::sync::atomic::Ordering::Relaxed)
            );
            let Some(provider) = query.provider.clone() else {
                return Pending::ready(Ok(CataloguePage {
                    revision,
                    providers: [DUET_ALPHA, DUET_BRAVO, DUET_CHARLIE]
                        .map(|provider| CatalogueProvider {
                            provider: provider.into(),
                            app_id: DUET.into(),
                            workspace: "acme".into(),
                            document_id: String::new(),
                            browsable: true,
                            live: false,
                        })
                        .to_vec(),
                    ..CataloguePage::default()
                }));
            };
            if self.unreadable == Some(provider.as_str()) {
                return Pending::ready(Err(ActionCallError::Unavailable {
                    reason: "it stopped answering".into(),
                }));
            }
            let parent = query.parent_resource.clone().unwrap_or_default();
            let mut rows: Vec<crate::remote::CatalogueRow> = self
                .rows
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .filter(|(offering, under, _)| *offering == provider && *under == parent)
                .map(|(.., row)| row.clone())
                .collect();
            if let Some(target) = &query.target {
                rows.retain(|row| {
                    row.action
                        .as_ref()
                        .is_some_and(|action| action.address == *target)
                });
            }
            Pending::ready(Ok(CataloguePage {
                revision,
                rows,
                exhausted: true,
                ..CataloguePage::default()
            }))
        }

        fn invoke(
            &self,
            _caller: &Caller,
            request: InvokeRequest,
        ) -> Pending<Result<crate::remote::InvocationReceipt, ActionCallError>> {
            self.ran
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(request.target.provider.clone());
            Pending::ready(Ok(crate::remote::InvocationReceipt {
                invocation: request.invocation,
                status: ReceiptStatus::Completed {
                    output: ActionOutput::default(),
                },
            }))
        }

        fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
            None
        }

        fn cancel(
            &self,
            _caller: &Caller,
            _id: &InvocationId,
        ) -> Pending<Result<(), ActionCallError>> {
            Pending::ready(Ok(()))
        }
    }

    /// `name` called on the app, as a person's call and `tilo do` call it: the service the app's
    /// listing shows it from, which must be the service the call is made at and the one the
    /// workspace is asked to run it.
    async fn called_where_listed(duet: &Duet, name: &str) -> String {
        let walk = duet_walk(duet);
        let named = format!("{DUET}#{name}");
        let shown = walk
            .ls(
                LsAsk {
                    path: Some(&named),
                    ..LsAsk::default()
                },
                std::future::ready(None::<PlainForms>),
            )
            .await
            .expect("the action lists")
            .listing
            .expect("the action is a listing");
        let [shown] = shown.actions.as_slice() else {
            panic!("{named} lists one action: {:?}", shown.actions);
        };
        let listed = duet.service_of(&shown.id, &shown.label);
        // The app's own listing shows the same copy under that id.
        let app = walk
            .ls(
                LsAsk {
                    path: Some(DUET),
                    kind: Some("actions"),
                    ..LsAsk::default()
                },
                std::future::ready(None::<PlainForms>),
            )
            .await
            .expect("the app lists")
            .listing
            .expect("the app is a listing");
        if let Some(row) = app.actions.iter().find(|row| row.id == name) {
            assert_eq!(
                row.label, shown.label,
                "{DUET} lists {name} as {named} does"
            );
        }
        let parsed = Address::parse(&named).unwrap();
        let arguments = serde_json::Map::new();
        let crate::tree::Calling::At(call) = walk
            .call(crate::tree::CallAsk {
                parsed: &parsed,
                action: name,
                arguments: &arguments,
                wait_ms: None,
                forms: None,
                acting: None,
            })
            .await
            .unwrap_or_else(|why| panic!("{named} is called: {why}"))
        else {
            panic!("{named} is called, not launched or left unnamed");
        };
        assert_eq!(
            (call.provider.as_str(), call.action.action_label.as_str()),
            (listed.as_str(), shown.label.as_str()),
            "{named} is called at the service its listing shows it from"
        );
        walk.invoke(
            RemoteActionTarget {
                provider: call.provider.clone(),
                address: call.action.address.clone(),
            },
            InvokeArgument::Json(arguments),
            InvocationId::new(),
            None,
            None,
        )
        .await
        .expect("the action runs");
        assert_eq!(
            duet.ran
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_slice(),
            std::slice::from_ref(&listed),
            "the workspace runs {named} at the service listed"
        );
        listed
    }

    /// The newest service and another both offer the action on the app's root: the newest's
    /// copy is listed and called.
    #[tokio::test]
    async fn an_action_two_services_offer_at_the_root_runs_at_the_newest() {
        let duet = Duet::of(&[
            (DUET_ALPHA, "announce", "alpha's announce", Offers::Root),
            (DUET_CHARLIE, "announce", "charlie's announce", Offers::Root),
        ]);
        assert_eq!(called_where_listed(&duet, "announce").await, DUET_CHARLIE);
    }

    /// The newest service holds the action in a container and another offers it on the app's
    /// root under the same address. The app's own actions come before what its containers hold,
    /// so the id names the other service's root copy, listed and called alike; the label of the
    /// newest's copy names that one.
    #[tokio::test]
    async fn an_action_the_newest_holds_and_another_offers_at_the_root_runs_where_listed() {
        let layout = [
            (DUET_ALPHA, "announce", "alpha's announce", Offers::Root),
            (DUET_CHARLIE, "announce", "charlie's announce", Offers::Held),
        ];
        assert_eq!(
            called_where_listed(&Duet::of(&layout), "announce").await,
            DUET_ALPHA
        );
        assert_eq!(
            called_where_listed(&Duet::of(&layout), "charlie's announce").await,
            DUET_CHARLIE
        );
    }

    /// The newest service offers the action on the app's root and another holds it in a
    /// container: the newest's root copy is listed and called.
    #[tokio::test]
    async fn an_action_the_newest_offers_at_the_root_and_another_holds_runs_at_the_newest() {
        let duet = Duet::of(&[
            (DUET_ALPHA, "announce", "alpha's announce", Offers::Held),
            (DUET_CHARLIE, "announce", "charlie's announce", Offers::Root),
        ]);
        assert_eq!(called_where_listed(&duet, "announce").await, DUET_CHARLIE);
    }

    /// The newest service lacks the action and two others offer it: the first of them in the
    /// listing's order offering it on the app's root is listed and called, whether the other
    /// offers it on the root too or holds it in a container.
    #[tokio::test]
    async fn an_action_the_newest_lacks_runs_where_the_listing_shows_it() {
        let cases = [
            (Offers::Root, Offers::Root, DUET_ALPHA),
            (Offers::Root, Offers::Held, DUET_ALPHA),
            (Offers::Held, Offers::Root, DUET_BRAVO),
        ];
        for (alpha, bravo, runs_at) in cases {
            let duet = Duet::of(&[
                (DUET_ALPHA, "announce", "alpha's announce", alpha),
                (DUET_BRAVO, "announce", "bravo's announce", bravo),
                (DUET_CHARLIE, "convene", "charlie convenes", Offers::Root),
            ]);
            assert_eq!(called_where_listed(&duet, "announce").await, runs_at);
        }
    }

    /// The newest service offers an action whose label is the id of one another service offers
    /// on the app's root. Across the app's services an id names an action before a label does,
    /// so the other service's copy is listed and called.
    #[tokio::test]
    async fn an_action_one_service_names_by_id_runs_there_over_the_newest_by_label() {
        let duet = Duet::of(&[
            (DUET_ALPHA, "announce", "alpha's announce", Offers::Root),
            (DUET_CHARLIE, "herald", "announce", Offers::Root),
        ]);
        assert_eq!(called_where_listed(&duet, "announce").await, DUET_ALPHA);
    }

    fn duet_walk(duet: &Duet) -> Walk<Duet> {
        Walk::new(Tree::new(
            duet.clone(),
            Caller::authenticated([1; 32], [2; 32]),
            "acme".to_owned(),
            Arc::new(NoPause),
        ))
    }

    /// One service of the app answers no read. The app is the others: an action another
    /// offers is listed and called there, and the listing names the one it could not read.
    #[tokio::test]
    async fn a_service_that_cannot_be_read_leaves_the_app_to_the_others() {
        let duet = Duet::of(&[
            (DUET_ALPHA, "announce", "alpha's announce", Offers::Root),
            (DUET_BRAVO, "salute", "bravo salutes", Offers::Root),
            (DUET_CHARLIE, "convene", "charlie convenes", Offers::Root),
        ])
        .unreadable(DUET_BRAVO);
        assert_eq!(called_where_listed(&duet, "announce").await, DUET_ALPHA);
        let listed = duet_walk(&duet)
            .ls(
                LsAsk {
                    path: Some(DUET),
                    ..LsAsk::default()
                },
                std::future::ready(None::<PlainForms>),
            )
            .await
            .expect("the app lists")
            .listing
            .expect("the app is a listing");
        let ids: Vec<&str> = listed.actions.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            ids,
            ["convene", "announce"],
            "the others' actions are listed"
        );
        assert_eq!(
            listed.unread,
            [crate::tree::answers::UnreadService {
                service: DUET_BRAVO.into(),
                error: "unavailable: it stopped answering".into(),
            }],
            "the listing names the service it could not read"
        );
    }

    /// The action only a service that answers no read offers: the call finds it nowhere and
    /// says which service could not be read, as listing it does.
    #[tokio::test]
    async fn an_action_only_a_service_that_cannot_be_read_offers_names_that_service() {
        let duet = Duet::of(&[
            (DUET_ALPHA, "salute", "alpha salutes", Offers::Root),
            (DUET_BRAVO, "announce", "bravo's announce", Offers::Root),
            (DUET_CHARLIE, "convene", "charlie convenes", Offers::Root),
        ])
        .unreadable(DUET_BRAVO);
        let walk = duet_walk(&duet);
        let crate::tree::Calling::Unnamed { error, .. } = call_named(&walk, "announce").await
        else {
            panic!("announce is offered by no service that could be read");
        };
        assert!(
            error.contains("has no action announce")
                && error.contains("duet.bravo could not be read"),
            "{error}"
        );
        let named = format!("{DUET}#announce");
        let Err(Unresolved::NoAction { said, .. }) = walk
            .ls(
                LsAsk {
                    path: Some(&named),
                    ..LsAsk::default()
                },
                std::future::ready(None::<PlainForms>),
            )
            .await
        else {
            panic!("listing announce finds it nowhere");
        };
        assert!(said.contains("duet.bravo could not be read"), "{said}");
    }

    /// What the app's other services list is read once while the catalogue stands at one
    /// revision, and again the moment it moves: a call after a service relabels its action runs
    /// the action as it is now.
    #[tokio::test]
    async fn what_the_other_services_list_is_kept_until_the_catalogue_moves() {
        let duet = Duet::of(&[
            (DUET_ALPHA, "announce", "alpha's announce", Offers::Root),
            (DUET_BRAVO, "salute", "bravo salutes", Offers::Root),
            (DUET_CHARLIE, "convene", "charlie convenes", Offers::Root),
        ]);
        let walk = duet_walk(&duet);
        let called = |calling: crate::tree::Calling| match calling {
            crate::tree::Calling::At(call) => (call.provider, call.action.action_label),
            _ => panic!("announce is called"),
        };
        let alpha = |label: &str| (DUET_ALPHA.to_owned(), label.to_owned());
        assert_eq!(
            called(call_named(&walk, "announce").await),
            alpha("alpha's announce")
        );
        let before = duet.asked();
        assert_eq!(
            called(call_named(&walk, "announce").await),
            alpha("alpha's announce")
        );
        assert_eq!(
            duet.asked() - before,
            1,
            "a call at the same revision reads only which services there are"
        );
        duet.relabel(DUET_ALPHA, "announce", "alpha announces anew");
        assert_eq!(
            called(call_named(&walk, "announce").await),
            alpha("alpha announces anew"),
            "the call after the change runs the action as it is now"
        );
    }

    async fn call_named(walk: &Walk<Duet>, name: &str) -> crate::tree::Calling {
        let parsed = Address::parse(&format!("{DUET}#{name}")).unwrap();
        let arguments = serde_json::Map::new();
        walk.call(crate::tree::CallAsk {
            parsed: &parsed,
            action: name,
            arguments: &arguments,
            wait_ms: None,
            forms: None,
            acting: None,
        })
        .await
        .unwrap_or_else(|why| panic!("{name} is called: {why}"))
    }
}
