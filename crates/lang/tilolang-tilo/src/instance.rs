//! An app instance: one window of a tilolang app as its app host runs it, without the toolkit.
//!
//! The instance holds what the window shows and does, as data: the host over the device's store,
//! the window's two views (the root, and the view of the resource `open(r)` or a row went to),
//! the rows of their virtual lists, and what bound controls show. It sends its window component patches and hears
//! what the person did, over the patch protocol (`tilo_render_protocol::patch`), through any
//! transport: a queue beside a window in one process, the UI host's socket, or `postMessage`
//! from a worker. What builds, lays out, draws and takes input is the window's.
//!
//! Each frame the instance
//!
//! 1. takes what the person did and runs it in the runtime, which writes it to the store as one
//!    attributed, undoable change of the person's,
//! 2. re-runs a view if what it read changed, and sends the window the patches that bring its
//!    copy of the view's tree up to date.
//!
//! What holds for every window is the platform's, and so the instance's: the lenses on each
//! resource are what presence reports; a destructive action a person runs offers Undo; a
//! primary action a person runs shows what it made.

mod convert;
mod document;
mod facts;
pub mod form;
mod history;
pub use history::WINDOW_HISTORY;
mod patches;
mod person_state;
mod press;
mod rich_chain;
pub use patches::spliced;
use patches::{patch_in_place, show_content_rows, sort, virtual_list_paths};
pub use press::{PressCalls, PressOutcome, Pressed};
pub mod rows;
mod shown;
mod views;

pub use convert::{
    PREVIEW_CHARS, inline_title, inline_view, link_of, preview, published_of, shown_values,
    window_tree,
};
pub(crate) use convert::{bound_values, convert_with, referenced_resource, rows_message};
pub mod wire;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use tilo_actions::ActionAddress;
use tilo_render_protocol::patch::{self as ui, InvokedBy, Level, ToApp, ToUi, Transport, Words};

use crate::bundle::Bundle;
use crate::host::{Host, Package, RootView};
use crate::resources::ResourceStore;
use crate::runtime::ids::MemberId;
use crate::runtime::meta::{Meta, TypeMeta};
use crate::runtime::{
    ActionRef, Actor, BindTarget, Binding, EditOutcome, InvokeOutcome, NameHost, OutsideSink,
    Patch, RefValue, ResourceRef, UiNode, Value, ViewInstance,
};
use crate::upgrade::Upgrade;
use facts::Facts;
use rows::ListRows;
use tilo_member_types::PersonId;
use wire::Convert;

/// How long a migration that waits for its turn waits before it is asked for again, in seconds.
const MIGRATE_AGAIN_S: i64 = 5;

/// How many lists a level keeps what the window holds of: a view lists at a few keys, and the
/// keys a place-switching view names past this start the count again.
const HOLDS_KEPT: usize = 64;

/// What an instance runs as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A window someone uses.
    Live,
    /// A past version, previewed read-only: nothing it does is committed.
    Past,
    /// A capture of a scenario.
    Capture,
}

/// What the one Undo button in the window bar currently refers to.
enum UndoOffer {
    Seen,
    // The local invocation at the time of the notice. If it changes, the
    // window's ordinary Undo would now take back a different edit.
    Change(Option<String>),
}

/// What the person asked of their history at the window: the document's undo or redo
/// (`ToApp::Undo`, `ToApp::Redo`), or an undo a view applied (`undo(v)`, `undo(run)`), as the
/// one who runs the instance carries it out on the document through its history verb `undo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryAsk {
    /// Take back their last step.
    Undo,
    /// Bring back what their last undo took back.
    Redo,
    /// Take back the step the change (a change id of the document) is part of.
    UndoStep(String),
    /// Take back every step of the run (its group).
    UndoRun(String),
    /// Restore the resource `target` to `version`, only while its documents still stand at the
    /// heads a review pinned (`heads`), changing only the resources it saw differ (`paths`).
    Restore {
        target: ResourceRef,
        version: String,
        heads: Vec<String>,
        paths: Vec<String>,
    },
    /// Name the version the resource `target` stands at, or remove its name when `name` is
    /// empty.
    NameVersion { target: ResourceRef, name: String },
}

impl HistoryAsk {
    /// The resource the ask is about, where it names one: a restore or a name changes only that
    /// resource's tree, never every record the window published.
    #[must_use]
    pub fn target(&self) -> Option<&ResourceRef> {
        match self {
            Self::Undo | Self::Redo | Self::UndoStep(_) | Self::UndoRun(_) => None,
            Self::Restore { target, .. } | Self::NameVersion { target, .. } => Some(target),
        }
    }
}

/// The call the person signed for what they did at the window, and the member it names: what
/// they asked for is carried out under it, in the frame that runs it as well as the one it came in.
#[derive(Clone, Debug)]
struct WindowCall {
    call: tilo_actions::remote::SignedCall,
    invoker: Option<String>,
}

/// An action the person chose at the window, which the host runs as their own step
/// ([`Instance::take_chosen`]).
#[derive(Debug)]
pub struct Chosen {
    /// The press it is, as the window counted it.
    pub fired: u64,
    pub address: ActionAddress,
    /// The argument the palette collected.
    pub argument: Option<String>,
    /// Whose call it is, as the window said.
    pub by: InvokedBy,
}

/// What the person asked for at the window that the host carries out in a later frame, and the
/// calls they signed for it.
#[derive(Default)]
struct Asked {
    /// The actions the person chose at the window (a press, the palette), with the press each
    /// is and the call they signed for it, in order, until the host runs them as the person's own
    /// steps.
    chosen: VecDeque<(Chosen, Option<WindowCall>)>,
    /// The call the window serves now (`ToApp::Serving`), until it ends it.
    window: Option<WindowCall>,
    /// Whether the store serves a call a chosen action or an undo was asked under, rather than
    /// the window's, until it ran ([`Instance::asked_ran`]).
    lent: bool,
}

/// A failed gesture remains visible. The next gesture starts there, but the
/// shared merge still starts where this local run first diverged.
enum LocalEdit {
    Text {
        base: String,
        visible: String,
        seq: u64,
        unread: Option<Unread>,
    },
    Rich(ui::rich::RichEdits),
}

// Only the first mandatory read failed, before edit_at could offer a write.
struct Unread {
    call: Option<String>,
}

impl Unread {
    // continue_draft already matched the serving signer. A new signed press
    // carries its own invocation, never the one belonging to the failed read.
    fn fresh(&self, store: &ResourceStore) -> bool {
        match (&self.call, store.serving()) {
            (None, None) => true,
            (Some(old), Some(new)) => old != &new && store.serving_signer().is_some(),
            _ => false,
        }
    }
}

struct Draft {
    destination: Destination,
    owner: PersonId,
    signer: Option<String>,
    generation: u64,
    event: LocalEdit,
    gestures: u64,
}

/// Only combine a retained draft with independent changes. A replaced
/// field is not an insertion point at the end of the replacement.
fn independent(base: &str, current: &str, wanted: &str) -> bool {
    let Some(other) = tilo_actions::splice_between(base, current) else {
        return true;
    };
    // A shared prefix or suffix does not establish continuity across a
    // replacement. At the same seam even two identical insertions may
    // belong to different writers, or one may have lost its receipt.
    if base.is_empty() || other.delete != 0 {
        return false;
    }
    tilo_actions::splice_between(base, wanted).is_none_or(|ours| {
        ours.at.saturating_add(ours.delete) < other.at
            || other.at.saturating_add(other.delete) < ours.at
    })
}

/// A pending paragraph has no stable coordinates across a structural
/// replacement. Leave conflicting drafts visible rather than overwrite marks.
fn independent_rich(edits: &ui::rich::RichEdits, current: &ui::rich::RichText) -> bool {
    let base = &edits.base.blocks;
    if *base == current.blocks {
        return true;
    }
    base.len() == current.blocks.len()
        && base.len() == edits.now.blocks.len()
        && base.iter().zip(&current.blocks).zip(&edits.now.blocks).all(
            |((before, held), wanted)| {
                before == held
                    || before == wanted
                    || (before.kind == held.kind
                        && before.attrs == held.attrs
                        && before.marks.is_empty()
                        && held.marks.is_empty()
                        && wanted.marks.is_empty()
                        && independent(&before.text, &held.text, &wanted.text))
            },
        )
}

impl Instance {
    fn continue_draft(&self, level: Level, key: &str) -> Result<Option<&Draft>, Words> {
        let Some(draft) = self.level(level).and_then(|view| view.drafts.get(key)) else {
            return Ok(None);
        };
        if self.retry_destination.as_ref() != Some(&draft.destination)
            || self.me != draft.owner
            || self.generation != draft.generation
            || self.store.serving_signer() != draft.signer
        {
            return Err(Words::phrase("tilolang-retry-stale"));
        }
        Ok(Some(draft))
    }

    fn keep_draft(&mut self, level: Level, key: &str, event: LocalEdit) {
        let Some(destination @ Destination::Field(..)) = self.retry_destination.clone() else {
            return;
        };
        let draft = Draft {
            destination,
            owner: self.me.clone(),
            signer: self.store.serving_signer(),
            generation: self.generation,
            event,
            gestures: self.taking,
        };
        if let Some(view) = self.level_mut(level) {
            view.drafts.insert(key.to_owned(), draft);
        }
    }
}

/// A control key alone can mean another record, selection or draft by the next frame.
#[derive(Clone, PartialEq)]
enum Destination {
    Action(ActionRef),
    Field(ResourceRef, String),
}

struct Retry {
    event: ToApp,
    view: std::rc::Weak<RefCell<ViewInstance>>,
    destination: Destination,
    owner: PersonId,
    call: Option<String>,
    signer: Option<String>,
    generation: u64,
    held: ui::Held,
    changes: crate::resources::Watch,
}

/// An act under way that may write, and the save status it found: what the status goes back to
/// when the act wrote nothing ([`Instance::follow_save`]).
struct SavingAct {
    before: Option<ui::SaveStatus>,
}

/// A later build of the package, in a development session.
#[derive(Clone)]
pub struct Update {
    /// Counts the builds taken since launch, from 1.
    pub generation: u64,
    pub bundle: Arc<Bundle>,
}

/// The later builds of one package, as they arrive while its instances run: the latest, and what
/// wakes each instance that follows them. A development session hands them over the host's api;
/// `tilolang dev` without one, from the directory it publishes builds into.
#[derive(Default)]
pub struct LaterBuilds(std::sync::Mutex<Arrived>);

#[derive(Default)]
struct Arrived {
    latest: Option<Update>,
    /// What each following instance is woken by, while it lives.
    wakes: Vec<std::sync::Weak<dyn Fn() + Send + Sync>>,
}

impl LaterBuilds {
    fn arrived(&self) -> std::sync::MutexGuard<'_, Arrived> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The latest later build, once there is one.
    #[must_use]
    pub fn latest(&self) -> Option<Update> {
        self.arrived().latest.clone()
    }

    /// Call `wake` whenever a later build arrives, for as long as it lives.
    pub fn follow(&self, wake: &crate::background::Waker) {
        let mut arrived = self.arrived();
        arrived.wakes.retain(|wake| wake.strong_count() > 0);
        arrived.wakes.push(Arc::downgrade(wake));
    }

    /// Take `bundle` as the latest later build, and wake every instance that follows them.
    pub fn hand_over(&self, bundle: Bundle) {
        let mut arrived = self.arrived();
        let generation = arrived
            .latest
            .as_ref()
            .map_or(1, |update| update.generation.saturating_add(1));
        arrived.latest = Some(Update {
            generation,
            bundle: Arc::new(bundle),
        });
        arrived.wakes.retain(|wake| wake.strong_count() > 0);
        let wakes: Vec<_> = arrived
            .wakes
            .iter()
            .filter_map(std::sync::Weak::upgrade)
            .collect();
        drop(arrived);
        for wake in wakes {
            wake();
        }
    }
}

/// What the instance publishes on the API while it lives: the workspace's documents with their
/// actions, kept up to date change by change.
pub trait Publication {
    /// Bring what is published up to date with the document.
    fn update(&self);
    /// Whether documents are still being read off the frame.
    fn pending(&self) -> bool;
    /// Whether the store moved since what is published was last brought up to date: a write
    /// the window's own actions made tells the frame nothing else, and what is published, the
    /// label and availability each action offers on its target among it, must follow it.
    fn behind(&self) -> bool {
        false
    }
    /// Bring what is published up to date, waiting for the documents being read off the frame:
    /// for an embedder with no frame to take them in on, which reads what is published once it
    /// covers the document. Whether what is published changed.
    fn settle(&self) -> bool {
        self.update();
        false
    }
    /// How many records the updates so far have looked at, one per document per turn: what
    /// publishing a change costs, whatever the workspace holds.
    fn visited(&self) -> u64 {
        0
    }
    /// How many times the updates so far have read every document in full
    /// ([`Publications::sweeps`](crate::publish::Publications::sweeps)).
    fn sweeps(&self) -> u64 {
        0
    }
    /// The actions the resources it publishes say cannot run now, each with its reason
    /// ([`tilolang_runtime::unavailable`]): what a view's control bound to one draws disabled.
    fn unavailable(&self) -> tilolang_runtime::Unavailable {
        tilolang_runtime::Unavailable::default()
    }
}

mod platform;

pub use platform::{
    GlobalLocale, Locale, Platform, PlatformBlobs, PlatformClipboard, PlatformFiles, PlatformFonts,
    PlatformWeb, PlatformWords, SharedCanvas, SharedPdf, Zoned, sentence_at, shown_at, wall_moment,
    wall_now,
};
#[cfg(all(not(target_family = "wasm"), feature = "test-support"))]
pub mod testing;

/// How an instance starts.
pub struct Config {
    /// The package the window runs.
    pub app: String,
    /// The person at the window.
    pub me: PersonId,
    pub mode: Mode,
    /// The device that carries out the outside effects the workspace queues.
    pub device: Option<String>,
    /// The store the workspace's resources are read from and written to.
    pub store: ResourceStore,
    /// Where outside effects go; the development log when `None`.
    pub sink: Option<Box<dyn OutsideSink>>,
    /// The root and the view the window opens over, each by name. A package with more than one
    /// root (the shell's `Shell` and its `Layout`) says which layer this window is;
    /// [`RootView::default`] takes the package's first root and its default view, as the
    /// launcher opens an app.
    pub root: RootView,
    /// Where the workspace's resources open on the web, where its embedder knows it: what the
    /// window's `share-link` mints under ([`crate::share`], [`Instance::share_link`]). `None` on
    /// a page no workspace stands behind, and then the link is refused with the system's words.
    pub link_home: Option<crate::share::LinkHome>,
}

/// The names of the workspace, as the runtime asks for them.
#[derive(Clone)]
struct SharedNames(Rc<dyn NameHost>);

impl NameHost for SharedNames {
    fn name(&self, who: &Actor) -> Option<String> {
        self.0.name(who)
    }

    fn hue(&self, who: &Actor) -> Option<u8> {
        self.0.hue(who)
    }

    fn picture(&self, who: &Actor) -> Option<String> {
        self.0.picture(who)
    }
}

/// How the platform reads a day or a time of day in a sentence, as the runtime asks for it.
struct PlatformShown(Rc<dyn Platform>);

impl crate::runtime::ShownHost for PlatformShown {
    fn shown(&self, kind: &str, value: &str) -> String {
        self.0.shown(kind, value)
    }

    fn clock(&self, hour: u32, minute: u32) -> String {
        self.0.clock(hour, minute)
    }

    fn quantity(&self, quantity: tilolang_runtime::Quantity) -> String {
        self.0.quantity(quantity)
    }
}

/// Where an edit the window made applies: the level's own view showing the item, the level's view
/// showing another item of the same list, or a view of the item opened for the edit.
enum Place {
    /// The level's own view, showing the item.
    Here(Rc<RefCell<ViewInstance>>),
    /// The level's own view, drawing another item of its page: `before` is the item it shows.
    Beside {
        view: Rc<RefCell<ViewInstance>>,
        before: ResourceRef,
    },
    /// A view of the item, opened for the edit.
    Fresh(Rc<RefCell<ViewInstance>>),
}

impl Place {
    /// Whether the level shows the item the edit was made in.
    fn shown(&self) -> bool {
        matches!(self, Self::Here(_) | Self::Beside { .. })
    }

    fn view(&self) -> &Rc<RefCell<ViewInstance>> {
        match self {
            Self::Here(view) | Self::Beside { view, .. } | Self::Fresh(view) => view,
        }
    }

    fn into_view(self) -> Rc<RefCell<ViewInstance>> {
        match self {
            Self::Here(view) | Self::Beside { view, .. } | Self::Fresh(view) => view,
        }
    }
}

/// A paragraph a search hit asked the window to show, which the editor of the text holding it
/// shows.
struct Revealing {
    /// The resource whose text holds the paragraph, by its published id, as the window names
    /// what a control is bound to.
    resource: String,
    /// The paragraph, by its place in that text.
    block: crate::search::Block,
}

/// One of the window's two views: a resource shown through a view.
struct Shown {
    target: ResourceRef,
    /// The item of the window's own view this level shows in place (a tree beside what it
    /// shows), when it shows one there: edits to its page apply to the level's own view.
    in_place: Option<ResourceRef>,
    /// The view `open(r, view: v)` named, when it named one; the default view of the type
    /// otherwise.
    with: Option<String>,
    view: Rc<RefCell<ViewInstance>>,
    /// The tree the window holds, as last sent: patches are against it.
    sent: Option<ui::Node>,
    /// The rows of its virtual lists, by the list's key.
    lists: BTreeMap<String, ListRows>,
    /// What each bound control was last sent to show, by key.
    bound: HashMap<String, ui::Value>,
    /// The last splice of each bound control taken, by key.
    acked: HashMap<String, u64>,
    drafts: HashMap<String, Draft>,
    /// The view calls that read the space layout gives them, as last sent: the window measures
    /// these and no others.
    spaces: Option<Vec<String>>,
    /// How many rows from its top the window last said each list of this level holds, by the
    /// list's key: the list shown again under that key (a place switched back to) is sent about
    /// that many with it, the rows the window shows (`rows::FIRST_ROWS` until it said). A list
    /// stands at a key whatever it lists, so these are as many as the view has lists.
    holds: HashMap<String, usize>,
}

impl Shown {
    fn new(target: ResourceRef, mut view: ViewInstance) -> Self {
        show_content_rows(&mut view);
        Self {
            target,
            in_place: None,
            with: None,
            view: Rc::new(RefCell::new(view)),
            sent: None,
            lists: BTreeMap::new(),
            bound: HashMap::new(),
            acked: HashMap::new(),
            drafts: HashMap::new(),
            spaces: None,
            holds: HashMap::new(),
        }
    }
}

/// An action the window ran: what it was, what it returned, and the title of what it was run on,
/// read before it ran, as a destructive one takes its target away.
struct Ran {
    aref: ActionRef,
    result: Value,
    target: Option<String>,
    /// An inline entry has already taken the new record as its binding.
    editing_made: bool,
}

fn entry_edits_result(view: &RefCell<ViewInstance>, key: &str, name: &str, result: &Value) -> bool {
    let Value::Ref(made) = result else {
        return false;
    };
    name == "begin"
        && view.borrow().begun_binding(key).is_some_and(|binding| {
            binding
                .field()
                .is_some_and(|(target, _)| target == made.target.as_ref())
        })
}

/// See the module docs.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent frame flags of one window: started, staged, moved, loading, follows, \
              placed"
)]
pub struct Instance {
    app: String,
    /// The root and the view the window opens over, by name.
    root_view: RootView,
    /// Resources the root view reads beside its root, in the order it declares them: the
    /// session's state a part's own record's view shows (`view editor(m: Markup, c: Captures)`).
    root_beside: Vec<ResourceRef>,
    me: PersonId,
    /// Whether the window took its first place from the person's own state: where its own place
    /// was kept, or, for a window that has none yet, where they last were in the app
    /// ([`Self::bring_personal`]).
    placed: bool,
    mode: Mode,
    device: Option<String>,
    /// Where this window's resources open on the web, when its embedder knows it: what
    /// [`Self::share_link`] mints under.
    link_home: Option<crate::share::LinkHome>,
    store: ResourceStore,
    /// Where the host reads the person's access in the workspace, once its embedder has one.
    access: Rc<RefCell<Option<Rc<crate::authority::AccessSource>>>>,
    /// What the window's device says its person may do, once its embedder asks it
    /// ([`Self::set_verdicts`]).
    verdicts: RefCell<Option<Rc<crate::authority::VerdictSource>>>,
    /// The private store a window on a device with no workspace keeps, and what its launch
    /// decided of what it shows ([`Self::set_local_window`]), handed to the host as it opens.
    local_window: RefCell<Option<(Vec<String>, Vec<tilo_actions::shown::ActionDecision>)>>,
    /// Where the host reads the workspace's content from, once its embedder has one.
    content: Rc<RefCell<Option<crate::content::ContentSource>>>,
    platform: Rc<dyn Platform>,
    names: Rc<dyn NameHost>,
    host: Rc<RefCell<Option<Host>>>,
    publication: Option<Box<dyn Publication>>,
    /// What the publication above last said of the actions its resources publish as unable to
    /// run ([`Publication::unavailable`]): the runtime is told only when it says something else,
    /// so an instance whose own resources say nothing leaves what its origins published as it is
    /// (the shell's session publishes its resources' actions there).
    published_unavailable: tilolang_runtime::Unavailable,
    root: Option<Shown>,
    detail: Option<Shown>,
    /// The facts page of a resource whose type declares no view, in the detail level ([`facts`]).
    facts: Option<Facts>,
    /// The detail level shows the history of what the window shows ([`history`]), in place of
    /// what it showed before, which it shows again when the history closes.
    window_history: Option<history::Before>,
    /// What the facts page says changed since it was drawn.
    facts_stale: bool,
    /// The space the window last said each view of a level has (`ToApp::Space`), by the view
    /// call's key (`""` for the level's own root): a view opened in the level later starts from
    /// it, and a class follows a boundary only past its hysteresis.
    root_space: HashMap<String, crate::runtime::space::Space>,
    detail_space: HashMap<String, crate::runtime::space::Space>,
    transport: Rc<RefCell<Box<dyn Transport>>>,
    /// The page this app's window shows, when one is asked: its calls go to the window.
    page: Option<Rc<crate::page::PageStation>>,
    /// A retained engine owns the page until it accepts this instance on the new connection.
    page_resume: Option<document::Resume>,
    /// What waits to be sent this frame.
    out: Vec<ToUi>,
    /// The lenses on each resource of the package, as presence last reported them.
    lenses: HashMap<String, Vec<(Actor, bool, bool)>>,
    /// Where each member is in each resource's document, as presence last reported it: the
    /// member, their point and what they selected, in the document's own units.
    spots: HashMap<String, Vec<(MemberId, [f64; 6])>>,
    lenses_changed: bool,
    /// The workspace's members' resource named a different list since the window was last told
    /// what people are called ([`Self::take_member_names`]).
    member_names_moved: bool,
    /// Shared snapshot used to distinguish a changed picture from other window invalidations.
    pictured_members: Rc<HashMap<MemberId, collab_types::Member>>,
    /// What presence named the apps' personas it heard by, which the views' names read
    /// ([`Self::set_persona_names`]).
    personas: Rc<RefCell<HashMap<MemberId, String>>>,
    /// Who is in each call the call service told of, by the id it names the call's place by.
    calls: HashMap<String, Vec<crate::runtime::CallMember>>,
    /// The microphones each call's view offers, by the place the call is held on: what
    /// `call_inputs(r)` reads.
    call_inputs: HashMap<String, Vec<crate::runtime::CallInput>>,
    /// The steps the person took in the system's calls, in order, not yet taken by the host.
    call_steps: Vec<(ResourceRef, crate::runtime::CallStep)>,
    /// The tilolang lines the person ran from a view, in order, not yet taken by the host.
    line_runs: Vec<(ResourceRef, String)>,
    terminal_input: Vec<(String, Vec<u8>)>,
    /// What makes each of the person's presses of an app action a call of its own, once the
    /// host that runs the instance said ([`Self::set_press_calls`]).
    press_calls: Option<Rc<dyn PressCalls>>,
    /// The presses that ran as calls, in order, not yet taken by the host.
    pressed: Vec<Pressed>,
    /// What the window's page started or stopped waiting on the person's yes for, as the window
    /// encoded it, in order, not yet taken by the host.
    page_prompts: Vec<Vec<u8>>,
    /// The layout of the desktop the device shows this instance's window on, as the window last
    /// handed it ([`ToApp::Desktop`]) and the host has not taken yet, with the press it counts as.
    desktop: Option<(u64, String)>,
    /// The person's environment moved: their language, their formats, or what the member list
    /// calls someone. What a view shows of any of them is shown again, and what it sent is sent again.
    person_changed: bool,
    open_requests: Rc<RefCell<Vec<crate::effects::OpenEffect>>>,
    /// Whether the view of a shell places what it opens on the canvas, rather than opening a
    /// detail level of the shell's own window ([`Instance::place_opens`]).
    place_opens: bool,
    /// The resources a view of a shell opened since the last turn: the places the session
    /// arranges on the canvas.
    opens_to_place: Vec<(ResourceRef, Option<String>, bool)>,
    /// What a person's press of a primary action made, to open as they asked for it. Every
    /// thing a press made is queued here, by the press; the queue shows one of each press
    /// ([`one_per_press`]).
    pressed_opens: Vec<(u64, String)>,
    /// What another action a person chose made, to show where the window shows what it made: a
    /// note an action made opens in the notebook's tree beside it. A kind the window has no place
    /// for is left where it was, never opened as a page of its own.
    pressed_shows: Vec<(u64, String)>,
    /// What a call nobody pressed here opened: it opens as no press, and the window says so and
    /// offers to show it, never moving from where the person is ([`Self::opens_aside`]).
    aside: Vec<crate::effects::OpenEffect>,
    /// What the window last said it opened through a view of it (an agent's open at a place):
    /// the notice's Show takes the window there ([`Self::show_now`]).
    announced: Option<(tilo_render_protocol::patch::ResourceRef, String)>,
    /// What the window's own view answered for showing this turn (`on show`): an `open` that
    /// answer asks of the same item is the page it names, never another round of showing it.
    answered_shows: Vec<ResourceRef>,
    /// The paragraph a search hit asked the window to show, until an editor of the text that
    /// holds it is told to.
    revealing: Option<Revealing>,
    /// The item a search hit named inside what the window shows (a page of a document, a mark on
    /// it), until a list of the window that lists it, or what it refers to, selects its row.
    selecting: Option<ResourceRef>,
    /// How many paragraphs were asked for: what tells an ask for the paragraph shown last apart
    /// from the one before, so it is shown again.
    reveals: u64,
    settle_due: bool,
    /// Whether the migrations and retired fields were asked since the store last moved: one
    /// that waits for the workspace to run this build is asked again when a move brings what it
    /// waits for, and one that waits for the store's answer when that answer comes, never on
    /// every frame.
    migrate_asked: bool,
    sink: Option<Box<dyn OutsideSink>>,
    /// The app's held connections, until the host they are handed to starts.
    #[cfg(any(unix, windows))]
    connections: Option<crate::held::Connections>,
    /// The outside services the package's types with an origin are kept in step with.
    origins: crate::origin::Origins,
    /// The undos and redos the person asked for, in order, not yet taken, each with the call
    /// they signed for it.
    history: VecDeque<(HistoryAsk, Option<WindowCall>)>,
    undo_offer: Option<UndoOffer>,
    /// The actions the person chose at the window, and the calls they signed for them.
    asked: Asked,
    /// Whether a press of the app's own action on one of its own roots is the host's to run
    /// elsewhere ([`Self::run_own_records_elsewhere`]) rather than here.
    own_records_elsewhere: bool,
    /// Those presses, in order, until the host runs them ([`Self::take_own_record_calls`]).
    own_record_calls: Vec<(ActionAddress, serde_json::Map<String, serde_json::Value>)>,
    /// The scenario a capture stages, while [`Instance::stage`] runs it.
    staged: Option<String>,
    /// The staged scenario's sample data is dated before the story it dates
    /// ([`Instance::stage_story`]).
    story: bool,
    /// Why the scenario [`Instance::stage`] runs did not run whole, which it answers.
    stage_failed: Option<String>,
    /// Why the app's root did not open, until the host that opened it takes it: a window with no
    /// root view stands empty, and shows why it does instead.
    open_failed: Option<String>,
    /// The app's root was on its way when the window opened (the workspace's store had not
    /// answered for it yet): the root opens when the store answers, never as a failure.
    root_on_its_way: bool,
    /// The root's `opened action` ran: a root opened again once its store answered does not run
    /// it a second time.
    opened_ran: bool,
    /// A launch with an item, file or link supplies its own initial page. A hosted window
    /// waits here for the device's decisions, a windowless reader never creates a page.
    page_deferred: bool,
    /// The resource a staged scenario returned, while the window's root was held back for it
    /// ([`Instance::without_window`]): shown once the root opens, as a scenario's own is.
    staged_shown: Option<ResourceRef>,
    /// The view states a window opens with (`--state place=Task.today`), seeded before its root
    /// view is made: the window stands in them from its first frame, never sliding into them
    /// after it has shown.
    seeded_states: Vec<String>,
    /// The states [`Self::seeded_states`] staged, each with the declaration id it landed in:
    /// what a check asks a window to stand on, read back to see the window stood there.
    seeded_ids: Vec<(String, String)>,
    started: bool,
    /// The package has no root of its own to open: everything it shows is opened by its
    /// embedder ([`Instance::without_root`]).
    rootless: bool,
    /// The instance runs with no window, for the callers of its actions
    /// ([`Instance::without_window`]): nobody opens its root.
    windowless: bool,
    loading: bool,
    moved: bool,
    /// Whether the package's migrations ran over the workspace document since the window opened,
    /// and none waits for its turn.
    migrated: bool,
    /// When the migrations that wait for their turn are asked for again, in seconds since the
    /// epoch.
    migrate_again_at: Option<i64>,
    /// The later build this instance runs, 0 for the installed one.
    generation: u64,
    follows: bool,
    /// A later build this instance took, until its embedder asks.
    taken_build: Option<u64>,
    /// The window's keyboard focus: the bound control it is in.
    focus: Option<(Level, String)>,
    composing: bool,
    /// What the window said of its person since the host last said it on the app's connection
    /// ([`ToApp::Said`]): the caret in the field they type in, which only the window knows.
    window_said: Vec<collab_types::presence::Said>,
    /// What the person asked of the workspace's emoji at the window since the host last took it
    /// ([`ToApp::AddEmoji`], [`ToApp::RemoveEmoji`]): the host, which reads the record on the
    /// app's connection, makes it there.
    emoji_asks: Vec<ToApp>,
    /// The modifier keys the window last said are held: what a press's `host.Press` reads.
    held: ui::Held,
    /// How many presses the window sent (`ToApp::Fire`, `ToApp::Invoke`) the instance: the
    /// number each press goes by, in the order they came.
    fired: u64,
    /// Each rich-text field's value as the window's last gesture of it left it: what a gesture
    /// sent as the words it spliced goes on from.
    rich_chains: rich_chain::Chains,
    /// What the window sent that the app has read and not yet carried out, in order.
    ahead: std::collections::VecDeque<(ToApp, u64)>,
    /// How many presses the window had sent when the person last put the keyboard in a field or
    /// typed: what those presses made stands where the view lists it, and opens no page in place
    /// of the one they moved on in.
    moved_on_after: u64,
    /// How many times the person put the keyboard in a field or typed: what a step that waited
    /// made opens only if this has not moved since it began ([`Self::moved_on_since`]).
    moves: u64,
    /// How many of the window's gestures the act being carried out stands for: a run of typing
    /// the window sent while the instance was busy is taken as one change, and counted as the
    /// gestures it was, so the window knows the values the app sends after it took them all.
    taking: u64,
    /// How many calls the system delivered to the instance ([`Self::answer_made`]).
    delivered: u64,
    /// How many presses the instance ran in order: an invocation is run by the host after the
    /// presses it came with, so a later press can run before it.
    ran: u64,
    /// The presses that ran while one before them had not, kept until it does.
    ran_ahead: BTreeSet<u64>,
    /// How many of them it told the window it ran (`ToUi::Took`).
    fired_told: u64,
    /// How many times the window was sent what changed of the tree it shows, one per frame
    /// whose change reached it (a tree's patches, or the rows of its lists): the first tree
    /// after opening, and one per change.
    patches_sent: u64,
    /// How many times the window asked for the rows of one of its lists (`ToApp::Rows`): what a
    /// scroll costs the window in round trips to the instance.
    rows_asked: u64,
    /// The form open in the window: an action waiting for its arguments.
    form: Option<form::Pending>,
    /// How many forms the window was sent: the next one's id.
    forms: u64,
    /// The save status last told the window ([`ToUi::Save`]): what is said only when it changes.
    told_save: Option<ui::SaveStatus>,
    /// Whether Undo and Redo at the window would take back or bring back a step of the person's,
    /// as last told it ([`ToUi::Undoable`]): what is said only when it changes.
    told_undoable: Option<(bool, bool)>,
    /// A refusal that stands, with why: the status said until a save lands.
    save_failed: Option<String>,
    /// An act under way that may write, and the status it found: what the status goes back to
    /// when the act wrote nothing.
    save_live: Option<SavingAct>,
    /// The store's accepted write count when the window last heard a save land.
    save_written: u64,
    /// The act whose write the store refused, kept for the person's Retry
    /// ([`ToApp::SaveAgain`]): the same act runs once per press, and a second refusal stands.
    refused: Option<Box<Retry>>,
    /// The act of the message being carried out, which a refusal keeps in [`Self::refused`].
    retry_act: Option<ToApp>,
    retrying: bool,
    retry_destination: Option<Destination>,
    /// Runs suspended waiting on a foreign call (`Invoked::Pending(call_id)`), keyed by `call_id`.
    waiting_calls: std::collections::BTreeMap<String, crate::runtime::ids::RunId>,
}

/// A control's new value and, for a text splice, its sequence number, or a rich-text gesture.
enum Edited {
    Value(Value, Option<u64>),
    Rich(tilo_render_protocol::patch::rich::RichEdits),
}

impl Instance {
    /// The instance of `config`, sending its window what it shows over `transport`.
    #[must_use]
    #[allow(
        clippy::too_many_lines,
        reason = "one constructor of every field a window runs with"
    )]
    pub fn new(
        config: Config,
        platform: Rc<dyn Platform>,
        names: Rc<dyn NameHost>,
        transport: Box<dyn Transport>,
    ) -> Self {
        let host: Rc<RefCell<Option<Host>>> = Rc::default();
        let names = crate::names::HostNames::new(names, &host);
        let personas = names.personas();
        Self {
            app: config.app,
            root_view: config.root,
            root_beside: Vec::new(),
            me: config.me,
            placed: false,
            mode: config.mode,
            device: config.device,
            link_home: config.link_home,
            store: config.store,
            access: Rc::default(),
            verdicts: RefCell::default(),
            local_window: RefCell::default(),
            content: Rc::default(),
            platform,
            names: Rc::new(names),
            host,
            publication: None,
            published_unavailable: tilolang_runtime::Unavailable::default(),
            root: None,
            detail: None,
            facts: None,
            window_history: None,
            facts_stale: false,
            root_space: HashMap::new(),
            detail_space: HashMap::new(),
            transport: Rc::new(RefCell::new(transport)),
            page: None,
            page_resume: None,
            out: Vec::new(),
            lenses: HashMap::new(),
            spots: HashMap::new(),
            lenses_changed: false,
            member_names_moved: false,
            pictured_members: Rc::default(),
            personas,
            calls: HashMap::new(),
            call_inputs: HashMap::new(),
            call_steps: Vec::new(),
            line_runs: Vec::new(),
            terminal_input: Vec::new(),
            press_calls: None,
            pressed: Vec::new(),
            page_prompts: Vec::new(),
            desktop: None,
            person_changed: false,
            open_requests: Rc::default(),
            place_opens: false,
            opens_to_place: Vec::new(),
            pressed_opens: Vec::new(),
            pressed_shows: Vec::new(),
            aside: Vec::new(),
            announced: None,
            answered_shows: Vec::new(),
            revealing: None,
            selecting: None,
            reveals: 0,
            settle_due: false,
            migrate_asked: false,
            sink: Some(
                config
                    .sink
                    .unwrap_or_else(|| Box::new(crate::sink::LogSink::dev())),
            ),
            #[cfg(any(unix, windows))]
            connections: None,
            origins: Rc::default(),
            history: VecDeque::new(),
            undo_offer: None,
            asked: Asked::default(),
            own_records_elsewhere: false,
            own_record_calls: Vec::new(),
            staged: None,
            story: false,
            stage_failed: None,
            open_failed: None,
            root_on_its_way: false,
            opened_ran: false,
            page_deferred: false,
            staged_shown: None,
            seeded_states: Vec::new(),
            seeded_ids: Vec::new(),
            started: false,
            rootless: false,
            windowless: false,
            loading: false,
            moved: false,
            migrated: false,
            migrate_again_at: None,
            generation: 0,
            follows: false,
            taken_build: None,
            focus: None,
            composing: false,
            window_said: Vec::new(),
            emoji_asks: Vec::new(),
            held: ui::Held::default(),
            fired: 0,
            rich_chains: rich_chain::Chains::default(),
            ahead: std::collections::VecDeque::new(),
            moved_on_after: 0,
            moves: 0,
            taking: 1,
            delivered: 0,
            ran: 0,
            ran_ahead: BTreeSet::new(),
            fired_told: 0,
            patches_sent: 0,
            rows_asked: 0,
            form: None,
            forms: 0,
            told_save: None,
            told_undoable: None,
            save_failed: None,
            save_live: None,
            save_written: 0,
            refused: None,
            retrying: false,
            retry_act: None,
            retry_destination: None,
            waiting_calls: std::collections::BTreeMap::new(),
        }
    }

    /// This instance on the device `device`: the one that carries out the outside effects its
    /// workspace queues. Before the host starts.
    pub fn set_device(&mut self, device: Option<String>) {
        self.device = device;
    }

    /// Run a package that has no root view of its own: what it shows is opened in a level by its
    /// embedder ([`Self::open_with`]), as a view of another app's state is. Before the host
    /// starts.
    pub fn without_root(&mut self) {
        self.rootless = true;
    }

    /// Open the root with the resources `beside` after it, in the order the root view declares
    /// them: the session's state a part's own record's view shows. Before the host starts.
    pub fn open_root_beside(&mut self, beside: &[ResourceRef]) {
        self.root_beside = beside.to_vec();
    }

    /// Run with no window, for whoever invokes the app's actions: the root is opened for them to
    /// act on, but nobody opened it, so its `opened action` (what a person opening it does, such
    /// as starting their window's state) does not run until a caller reads the view
    /// ([`crate::instance::Instance::open_to_read`]). Before the host starts.
    pub fn without_window(&mut self) {
        self.windowless = true;
        self.page_deferred = true;
    }

    /// Read the person's access in the workspace from `source`: what the runtime invokes is decided
    /// by the workspace's policy with it. May come after the host started (a window shown before its
    /// host gave it one).
    pub fn set_access(&self, source: Rc<crate::authority::AccessSource>) {
        *self.access.borrow_mut() = Some(source);
    }

    /// Decide what the person at the window may do by what their device says (`source`), as a
    /// window keeping no member access does: what it does not say yet is refused. The records the
    /// device synced here are the person's to read and to place as theirs; the device decides
    /// again whatever lands. May come after the host started.
    pub fn set_verdicts(&self, source: Rc<crate::authority::VerdictSource>) {
        if let Some(host) = self.host.borrow().as_ref() {
            host.as_window(Rc::clone(&source));
        }
        *self.verdicts.borrow_mut() = Some(source);
    }

    /// The window is on a device with no workspace: the records of `apps` — the app and the
    /// packages it is made with — are the person's own private store, and `handed` is what its
    /// launch decided of what it shows. The host reads both as it opens, and is told at once
    /// where it is already open.
    pub fn set_local_window(
        &self,
        apps: Vec<String>,
        handed: Vec<tilo_actions::shown::ActionDecision>,
    ) {
        if let Some(host) = self.host.borrow().as_ref() {
            host.as_local_window(apps.clone(), handed.clone());
        }
        *self.local_window.borrow_mut() = Some((apps, handed));
    }

    /// Read the workspace's content from `source`: its owners' limits and the content a limit
    /// refused, which the host serves as `workspace.content` each time [`Host::follow_content`]
    /// runs. May come after the host started.
    pub fn set_content_source(&self, source: crate::content::ContentSource) {
        if let Some(host) = self.host.borrow().as_ref() {
            host.set_content_source(Rc::clone(&source));
        }
        *self.content.borrow_mut() = Some(source);
    }

    /// Send the outside effects the instance settles to `sink`. Before the host starts.
    pub fn set_sink(&mut self, sink: Box<dyn OutsideSink>) {
        self.sink = Some(sink);
    }

    /// Hand a starting host what reaches outside the instance: where its settled outside effects
    /// go, and its held connections.
    fn hand_outside(&mut self, host: &Host) {
        if let Some(sink) = self.sink.take() {
            host.runtime().set_sink(crate::origin::RoutingSink {
                origins: Rc::clone(&self.origins),
                rest: sink,
            });
        }
        #[cfg(any(unix, windows))]
        if let Some(connections) = self.connections.take() {
            host.runtime().set_held(connections);
        }
    }

    /// Reach the app's held connections through `connections`: what its `connection.*` asks. An
    /// instance whose host has not started yet hands them to it as it starts.
    #[cfg(any(unix, windows))]
    pub fn hold(&mut self, connections: crate::held::Connections) {
        match self.host() {
            Some(host) => host.runtime().set_held(connections),
            None => self.connections = Some(connections),
        }
    }

    /// Keep the package's types with an origin in step with `origin`'s service, and hand it the
    /// outside effects of its capabilities. One origin of each name stands: a window whose view is
    /// built again hands the origin it already has, and never a second one that would ask the
    /// service for the same effects beside it.
    pub fn add_origin(&mut self, origin: crate::origin::SharedOrigin) {
        let name = origin.borrow().name().to_owned();
        let mut origins = self.origins.borrow_mut();
        if let Some(held) = origins.iter_mut().find(|held| held.borrow().name() == name) {
            *held = origin;
        } else {
            origins.push(origin);
        }
    }

    /// Poll each origin: what the services said is written and handed to the API.
    fn poll_origins(&mut self) -> bool {
        if self.mode != Mode::Live
            || !self
                .origins
                .borrow()
                .iter()
                .any(|origin| origin.borrow().due())
        {
            return false;
        }
        let Some(host) = self.host() else {
            return false;
        };
        let waker = self.platform.waker();
        let cx = crate::origin::OriginCx {
            host: &host,
            app: &self.app,
            waker: &waker,
            now: self.platform.now(),
        };
        let mut wrote = false;
        let origins: Vec<_> = self.origins.borrow().clone();
        for origin in &origins {
            if !origin.borrow().due() {
                continue;
            }
            let polled = origin.borrow_mut().poll(&cx);
            wrote |= polled.wrote;
            self.settle_due |= polled.settle;
        }
        if wrote {
            self.commit_planned();
        }
        wrote
    }

    /// The package the instance runs.
    #[must_use]
    pub fn app(&self) -> &str {
        &self.app
    }

    /// A stored day or moment as the person reads it: the full date in their date style and the
    /// time of day on their clock, in their zone — with the time of day `time` it is due at,
    /// where a view pairs a day with one. `kind` is what the view says the prop holds (`date` or
    /// `time`), and `stored` the ISO text it holds. `None` where the platform names no person,
    /// the text is not a day or moment of that kind, or the kind is neither.
    #[must_use]
    pub fn person_time(&self, kind: &str, stored: &str, time: Option<&str>) -> Option<String> {
        let locale = self.platform.locale()?;
        let (formats, words) = (locale.formats(), locale.format_words());
        match kind {
            "date" => {
                let day: jiff::civil::Date = tilo_failure::ignored!(
                    "a date a view holds that is not one reads no fact",
                    stored.trim().parse().ok()
                )?;
                let time = time
                    .and_then(|time| {
                        tilo_failure::ignored!(
                            "a time of day a view holds that is not one reads no fact",
                            time.trim().parse::<jiff::Timestamp>().ok()
                        )
                    })
                    .map(|at| {
                        at.to_zoned(self.platform.moment().time_zone().clone())
                            .time()
                    });
                Some(match time {
                    Some(time) => tilo_formats::timestamp(formats, day.to_datetime(time), words),
                    None => tilo_formats::date(formats, day, words),
                })
            }
            "time" => {
                let at: jiff::Timestamp = tilo_failure::ignored!(
                    "a moment a view holds that is not one reads no fact",
                    stored.trim().parse().ok()
                )?;
                let zoned = at.to_zoned(self.platform.moment().time_zone().clone());
                Some(tilo_formats::timestamp(formats, zoned.datetime(), words))
            }
            _ => None,
        }
    }

    /// Ask the window to come forward ("Show this window"), with the next frame it is sent.
    pub fn activate_window(&mut self) {
        self.out.push(ToUi::Activate);
    }

    /// Have the window read in `locale` (`de-DE`), the language the instance's words now come in:
    /// its own chrome relabels with the next frame it is sent, and every view that shows a word
    /// is drawn again.
    pub fn speak(&mut self, locale: String) {
        self.out.push(ToUi::Speak(locale));
        self.person_changed = true;
    }

    /// What search hits and agents asked the window to show, until it shows them.
    #[must_use]
    pub fn open_requests(&self) -> Rc<RefCell<Vec<crate::effects::OpenEffect>>> {
        Rc::clone(&self.open_requests)
    }

    /// The link to the resource `resource` of this window's app, minted under the home this
    /// window's embedder handed it ([`Config::link_home`]): what a page's own copy link asks,
    /// answered by the same [`crate::share::answer`] that mints a native window's palette link.
    ///
    /// # Errors
    /// Why no link can be made: no workspace page stands behind this window, or the resource is
    /// not one of this app's.
    pub fn share_link(&self, resource: &str) -> Result<tilo_actions::ActionOutput, String> {
        use crate::meta::MetaExt as _;
        use tilolang_runtime::store::Store as _;
        let host = self.host().ok_or("the app has not started")?;
        let app = crate::publish::app_of(resource)
            .ok_or_else(|| format!("`{resource}` is no resource of an app"))?;
        let package = host
            .loaded(app)
            .ok_or_else(|| format!("`{app}` is not loaded here"))?;
        let path = resource
            .strip_prefix("tl:")
            .and_then(|rest| rest.split_once(':'))
            .map(|(_, path)| path)
            .ok_or_else(|| format!("`{resource}` is no resource of an app"))?;
        let probe = ResourceRef::parse_id(path, String::new())
            .ok_or_else(|| format!("`{resource}` names no resource"))?;
        let ty = host
            .store()
            .type_of(&probe)
            .map_err(|error| error.to_string())?;
        let type_name = package
            .meta
            .type_named(&ty)
            .map_or_else(|| ty.clone(), |declared| declared.name.clone());
        let primary = package.meta.default_view(&ty).map(str::to_owned);
        let views = package
            .meta
            .views_showing(&type_name)
            .into_iter()
            .map(|view| tilo_resource::share::SharedView {
                id: view.id.clone(),
                primary: primary.as_deref() == Some(view.id.as_str()),
                range: false,
                desktop: false,
            })
            .collect();
        let request = tilo_resource::share::ShareRequest {
            resource: resource.to_owned(),
            kind: package.meta.kind_of(&type_name),
            views,
            invite: false,
            args: serde_json::Map::new(),
        };
        let payload = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
        crate::share::answer(&payload, app, self.link_home.as_ref())
    }

    /// Open what a pressed call made, as a page of its own when `primary`: `press` is the
    /// window's press it answers ([`Chosen::fired`]), or `None` for a call the system delivered,
    /// which is no press of the window's: it is numbered from the top of the range down, so it is
    /// one press of its own, never held behind the window's last press nor its typing.
    pub fn answer_made(
        &mut self,
        primary: bool,
        anchors: impl IntoIterator<Item = String>,
        press: Option<u64>,
    ) {
        let press = press.unwrap_or_else(|| {
            self.delivered = self.delivered.saturating_add(1);
            u64::MAX.saturating_sub(self.delivered)
        });
        let queue = if primary {
            &mut self.pressed_opens
        } else {
            &mut self.pressed_shows
        };
        queue.extend(anchors.into_iter().map(|anchor| (press, anchor)));
    }

    /// Show what the person's own step made, as a press of the action that made it does: it
    /// comes to the front as their input does, and takes the keyboard. `press` is the window's
    /// press it answers, or 0 when no press of theirs made it.
    pub fn opens_what_it_made(&mut self, press: u64, anchor: String) {
        self.pressed_opens.push((press, anchor));
    }

    /// A mark of where the person is now: a step that waits keeps it, and what it made opens
    /// once it ended only if they did not move on since ([`Self::moved_on_since`]).
    #[must_use]
    pub const fn moves(&self) -> u64 {
        self.moves
    }

    /// Whether the person put the keyboard in a field or typed since [`Self::moves`] said `mark`.
    #[must_use]
    pub const fn moved_on_since(&self, mark: u64) -> bool {
        self.moves != mark
    }

    /// Show what another action the person chose made, where the window shows the kind of thing
    /// it is: a note an action made opens in the notebook's tree it stands in. The window's view
    /// decides; a kind it has no place for is left as it was, since only a primary action opens
    /// what it made as a page of its own.
    pub fn shows_what_it_made(&mut self, press: u64, anchor: String) {
        self.pressed_shows.push((press, anchor));
    }

    /// Take `open` for a call nobody pressed at this window (an agent's, a script's): what
    /// opening it does runs as no press, and the window says it opened with a Show the person
    /// may press, while what they look at and type in stays where it is.
    pub fn opens_aside(&mut self, open: crate::effects::OpenEffect) {
        self.aside.push(open);
    }

    /// Open what [`Self::opens_aside`] asked, and say so.
    fn take_aside(&mut self) -> bool {
        let aside = std::mem::take(&mut self.aside);
        let Some(host) = self.host().filter(|_| !aside.is_empty()) else {
            return false;
        };
        for open in aside {
            let (anchor, _) = crate::search::split_anchor(open.anchor());
            let anchor = anchor
                .strip_prefix("tl:")
                .and_then(|rest| rest.split_once(':'))
                .map_or(anchor, |(_, id)| id);
            match host.open_plan(&self.app, anchor, open.view()) {
                Ok(plan) => {
                    let Some(target) = plan.target else {
                        continue;
                    };
                    self.run_opened(&target, 0);
                    self.commit_planned();
                    self.announced = plan.view.map(|view| (wire::resource(&target), view));
                    self.out.push(ToUi::Opened {
                        words: Words::Phrase {
                            id: "tilolang-opened".to_owned(),
                            args: vec![("title".to_owned(), title_of(&host, &target))],
                        },
                        target: wire::resource(&target),
                    });
                }
                Err(error) => self.named_nothing(&host, anchor, false, &error),
            }
        }
        true
    }

    /// The host, once the instance opened it.
    #[must_use]
    pub fn host(&self) -> Option<Host> {
        self.host.borrow().clone()
    }

    /// Whether any open view has a `let x = foreign.action(); ...` continuation waiting on
    /// `call_id`.
    #[must_use]
    pub fn has_pending_view_call(&self, call_id: &str) -> bool {
        [Level::Detail, Level::Root].into_iter().any(|level| {
            self.view(level)
                .is_some_and(|view| view.borrow().has_pending_answer(call_id))
        })
    }

    /// Resume a run or view handler suspended on a foreign call (`Invoked::Pending(call_id)`)
    /// once the host receives the daemon's answer.
    pub fn answer_call(
        &mut self,
        call_id: &str,
        answer: crate::runtime::delegate::Invoked,
    ) -> Result<(), String> {
        if let Some(run) = self.waiting_calls.remove(call_id) {
            let Some(host) = self.host() else {
                return Err("the app host is not open".to_owned());
            };
            let outcome = host.runtime().answer_call(&run, answer);
            self.store.tell_written();
            self.moved = true;
            return match outcome {
                Ok(crate::runtime::run::RunOutcome::Waits { run, call }) => {
                    self.waiting_calls.insert(call, run);
                    Ok(())
                }
                Ok(_) => Ok(()),
                Err(error) => Err(error.to_string()),
            };
        }
        let val = match answer {
            crate::runtime::delegate::Invoked::Done(v) => Some(v),
            _ => None,
        };
        for level in [Level::Detail, Level::Root] {
            if let Some(view) = self.view(level) {
                let res = view.borrow().answer_pending_call(call_id, val.clone());
                self.store.tell_written();
                self.moved = true;
                match res {
                    Ok(Some(InvokeOutcome::Waits { run, call })) => {
                        self.waiting_calls.insert(call, run);
                        return Ok(());
                    }
                    Ok(Some(_)) => return Ok(()),
                    Ok(None) => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
        }
        Ok(())
    }

    /// Why this instance is refused. A required package did not load
    /// ([`Platform::load_refused`]) or a retained page could not be verified.
    #[must_use]
    pub fn refused(&self) -> Option<String> {
        if let Some(document::Resume::Refused(why)) = self.page_resume {
            return Some(format!("the retained page could not be verified: {why}"));
        }
        self.platform.load_refused()
    }

    /// How many records the instance's publication has looked at so far, one per document per
    /// turn ([`Publication::visited`]).
    #[must_use]
    pub fn visited_documents(&self) -> u64 {
        self.publication
            .as_ref()
            .map_or(0, |publication| publication.visited())
    }

    /// How many times the instance's publication has read every document in full
    /// ([`Publication::sweeps`]).
    #[must_use]
    pub fn sweeps(&self) -> u64 {
        self.publication
            .as_ref()
            .map_or(0, |publication| publication.sweeps())
    }

    /// How many times the window was sent what changed of its tree so far: one per frame whose
    /// change reached it (a tree's patches, or the rows of its lists), and the first tree after
    /// opening.
    #[must_use]
    pub fn patches_sent(&self) -> u64 {
        self.patches_sent
    }

    /// How many times the window asked for the rows of one of its lists so far.
    #[must_use]
    pub fn rows_asked(&self) -> u64 {
        self.rows_asked
    }

    /// How long from the platform's clock now until the time a view of the window read
    /// (`today` in a query or a filter) next reads differently: the embedder wakes the instance
    /// then (a frame's deadline, its wait's timeout), and that frame runs again exactly the
    /// views that read it. Zero once it has. `None` when no view read the time: nothing about
    /// the time ever wakes the instance.
    #[must_use]
    pub fn wakes_in(&self) -> Option<std::time::Duration> {
        [
            self.views_wake_in(),
            self.held_in(),
            self.trigger_in(),
            self.migrate_in(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// How long until the migrations that wait for their turn are asked for again.
    fn migrate_in(&self) -> Option<std::time::Duration> {
        let at = self.migrate_again_at.filter(|_| !self.migrated)?;
        let now = self.now()?;
        Some(std::time::Duration::from_secs(
            u64::try_from(at.saturating_sub(now)).unwrap_or(0),
        ))
    }

    /// How long until a trigger of this app next has something to run, or a secret the window
    /// shows is to be hidden again: what a window that runs the app's triggers waits for. `None`
    /// when neither will come due, or this window does not run them.
    fn trigger_in(&self) -> Option<std::time::Duration> {
        if self.mode != Mode::Live {
            return None;
        }
        let now = self.now()?;
        let trigger = self.host().and_then(|host| host.next_trigger(now));
        let at = match (trigger, crate::page::next_lapse()) {
            (Some(trigger), Some(lapse)) => trigger.min(lapse),
            (trigger, lapse) => trigger.or(lapse)?,
        };
        Some(std::time::Duration::from_secs(
            u64::try_from(at.saturating_sub(now)).unwrap_or(0),
        ))
    }

    /// The platform's clock now, in seconds since the epoch.
    fn now(&self) -> Option<i64> {
        let clock = self.platform.now();
        let now = tilolang::calendar::instant(&clock);
        if now.is_none() {
            tracing::error!(clock, "the platform's clock reads no time");
        }
        now
    }

    /// How long until the time a view read (`today` in a query) next reads differently.
    fn views_wake_in(&self) -> Option<std::time::Duration> {
        let at = [self.root.as_ref(), self.detail.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|shown| shown.view.borrow().wakes_at())
            .min()?;
        let now = self.now()?;
        Some(std::time::Duration::from_secs(
            u64::try_from(at.saturating_sub(now)).unwrap_or(0),
        ))
    }

    /// How long until an outside effect an action held back (`outside(.., at:)`) is due: the
    /// frame then runs and the host carries it out. `None` when none is held back.
    fn held_in(&self) -> Option<std::time::Duration> {
        self.host()?.runtime().held_for()
    }

    /// The resources of other apps this window's views read, each once: what its host follows
    /// while a view shows one — a reading keyed by a range, say — and what it stops following
    /// once no view does.
    #[must_use]
    pub fn foreign_reads(&self) -> Vec<crate::runtime::ResourceRef> {
        let mut reads: Vec<crate::runtime::ResourceRef> = Vec::new();
        for shown in [self.root.as_ref(), self.detail.as_ref()]
            .into_iter()
            .flatten()
        {
            for target in shown.view.borrow().foreign_reads() {
                if !reads.contains(&target) {
                    reads.push(target);
                }
            }
        }
        reads
    }

    /// The root and the view the window opens over, by name.
    #[must_use]
    pub fn root_view(&self) -> &RootView {
        &self.root_view
    }

    /// The resources the window shows now: its root and, once one is open, the item beside it
    /// or the page it opened.
    #[must_use]
    pub fn shown_targets(&self) -> Vec<ResourceRef> {
        let mut out = Vec::new();
        for shown in [self.root.as_ref(), self.detail.as_ref()]
            .into_iter()
            .flatten()
        {
            out.push(shown.target.clone());
            out.extend(shown.in_place.clone());
        }
        out
    }

    /// Whether a grid for this session is part of what this window was sent.
    #[must_use]
    pub fn shows_terminal(&self, session: &str) -> bool {
        fn shows(node: &ui::Node, session: &str) -> bool {
            (node.kind == "ui.Terminal"
                && matches!(node.props.get("session"), Some(ui::Value::Text(id)) if id == session))
                || node.children.iter().any(|child| shows(child, session))
        }
        [self.root.as_ref(), self.detail.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|level| level.sent.as_ref())
            .any(|node| shows(node, session))
    }

    /// The input the window delivered since the previous turn.
    pub fn take_terminal_input(&mut self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut self.terminal_input)
    }

    /// The root view's tree, as the runtime holds it.
    #[must_use]
    pub fn root_tree(&self) -> Option<UiNode> {
        self.root
            .as_ref()
            .map(|view| view.view.borrow().tree().clone())
    }

    /// Type `query` into the window's search: the frame hears its `search` event where it stands,
    /// narrowing what it lists as the person typing there would. Whether a view took it.
    pub fn fire_search(&mut self, query: &str) -> bool {
        let overview = self.root.as_ref().is_some_and(|shown| {
            shown.view.borrow().tree().children.iter().any(|part| {
                part.kind == "part"
                    && !part.children.is_empty()
                    && part.props.get("name").and_then(Value::as_text) == Some("overview")
            })
        });
        for &level in Level::search_order(self.detail.is_some(), overview) {
            let Some(key) = self
                .level(level)
                .and_then(|shown| search_node(shown.view.borrow().tree()))
            else {
                continue;
            };
            let value = ui::Value::Text(query.to_owned());
            let mut ran = None;
            let fired = self
                .fire(level, &key, "search", Some(&value), None, &mut ran)
                .is_ok();
            // What the event changed of the view is shown now, so the list's rows are counted
            // from what the app answered rather than from the frame before it.
            self.poll_views();
            return fired;
        }
        false
    }

    /// How many rows each list the `level` shows holds now, in the order the views list them: what
    /// the window's search counts of before and after it narrows them.
    #[must_use]
    pub fn list_lengths(&self, level: Level) -> Vec<usize> {
        let Some(shown) = self.level(level) else {
            return Vec::new();
        };
        let lists = virtual_list_paths(shown.view.borrow().tree());
        lists
            .into_iter()
            .filter_map(|(list, _)| shown.lists.get(&list).map(ListRows::len))
            .collect()
    }

    /// The detail view's tree, as the runtime holds it.
    #[must_use]
    pub fn detail_tree(&self) -> Option<UiNode> {
        self.detail
            .as_ref()
            .map(|view| view.view.borrow().tree().clone())
    }

    /// The view of `level`, to read it.
    #[must_use]
    pub fn view(&self, level: Level) -> Option<Rc<RefCell<ViewInstance>>> {
        self.level(level).map(|view| Rc::clone(&view.view))
    }

    /// The keys of the rows the view of `level` renders now in its list `list`.
    #[must_use]
    pub fn shown_rows(&self, level: Level, list: &str) -> Vec<String> {
        let mut shown: Vec<String> = self
            .level(level)
            .and_then(|view| view.lists.get(list))
            .map(|rows| rows.shown().iter().cloned().collect())
            .unwrap_or_default();
        shown.sort();
        shown
    }

    /// The next undo or redo the person asked for, in the order they asked: Undo on a notice,
    /// and the window's undo and redo. It is carried out under the call they signed for it, until
    /// the host says it ran ([`Self::asked_ran`]).
    pub fn take_history(&mut self) -> Option<HistoryAsk> {
        let (asked, call) = self.history.pop_front()?;
        if !matches!(asked, HistoryAsk::NameVersion { .. }) {
            self.dismiss_change_offer();
        }
        self.lend(call);
        Some(asked)
    }

    /// What the person asked for at the window and the host took ([`Self::take_chosen`],
    /// [`Self::take_history`]) ran: what they do next serves the call the window serves.
    pub fn asked_ran(&mut self) {
        if std::mem::take(&mut self.asked.lent) {
            let call = self.asked.window.clone();
            self.serve_call(call);
        }
    }

    /// Serve `call`, the one an ask the host now carries out came under, where there is one.
    fn lend(&mut self, call: Option<WindowCall>) {
        if call.is_some() {
            self.asked.lent = true;
            self.serve_call(call);
        }
    }

    /// Stamp the writes made from now on with `call`, as the member it names, or with none.
    fn serve_call(&self, call: Option<WindowCall>) {
        let Some(host) = self.host() else {
            return;
        };
        let store = host.store();
        let Some(WindowCall { call, invoker }) = call else {
            store.serve(None);
            store.serve_invoker(None);
            store.serve_signed(None);
            return;
        };
        store.serve(Some(call.signed.statement().invocation.0.to_string()));
        store.serve_invoker(invoker);
        store.serve_signed(Some(Box::new(call)));
    }

    /// The steps the person took in the system's calls since last asked, in order: each the
    /// resource the call is held on and what they did there. The host carries them out through
    /// the call service.
    pub fn take_call_steps(&mut self) -> Vec<(ResourceRef, crate::runtime::CallStep)> {
        std::mem::take(&mut self.call_steps)
    }

    /// The tilolang lines the person ran from a view since the host last took them, each with the
    /// resource it was run from: the host runs each through the session's program host.
    pub fn take_line_runs(&mut self) -> Vec<(ResourceRef, String)> {
        std::mem::take(&mut self.line_runs)
    }

    /// Run each press of the person's of an app action (a control's event, a form submitted) as
    /// the call `calls` names for it.
    pub fn set_press_calls(&mut self, calls: Rc<dyn PressCalls>) {
        self.press_calls = Some(calls);
    }

    /// Record every pressed action of this app into [`Self::take_pressed`] even when no native
    /// session dispatch is attached (for example, a browser page forwarding presses over
    /// WebTransport).
    pub fn record_press_calls(&mut self) {
        struct LocalPressCalls;
        impl PressCalls for LocalPressCalls {
            fn begin(
                &self,
                _address: &ActionAddress,
                _press: Option<u32>,
            ) -> Option<tilo_actions::InvocationId> {
                Some(tilo_actions::InvocationId::new())
            }
            fn announce(
                &self,
                _press: tilo_actions::InvocationId,
                _address: &ActionAddress,
                _argument: &tilo_actions::remote::InvokeArgument,
            ) {
            }
            fn end(&self) {}
        }
        self.press_calls = Some(Rc::new(LocalPressCalls));
    }

    /// Run no press of the app's own action on one of its own roots here: the host keeps the
    /// app's records in the person's workspace and runs each such press there, as the person's
    /// call of that action ([`Self::take_own_record_calls`]). What it changes comes back as the
    /// store moves, so every device of theirs, an agent and a web page change the one record.
    pub fn run_own_records_elsewhere(&mut self) {
        self.own_records_elsewhere = true;
    }

    /// The presses of the app's own actions on its own roots since the host last took them, in
    /// order: each the address its root publishes the action at and its arguments by name.
    pub fn take_own_record_calls(
        &mut self,
    ) -> Vec<(ActionAddress, serde_json::Map<String, serde_json::Value>)> {
        std::mem::take(&mut self.own_record_calls)
    }

    /// The call `aref` is on the dispatch when it is the app's own action on one of its own
    /// roots that changes nothing but the app's records (`press::own_record_call`).
    #[must_use]
    pub fn own_record_call(
        &self,
        aref: &ActionRef,
    ) -> Option<(ActionAddress, serde_json::Map<String, serde_json::Value>)> {
        press::own_record_call(&self.host()?, &self.app, aref)
    }

    /// Whether a press of `aref` was handed to the host to run elsewhere: the app's own action on
    /// its own records, while the host runs those where the records are kept.
    fn handed_elsewhere(&mut self, aref: &ActionRef) -> bool {
        if !self.own_records_elsewhere {
            return false;
        }
        let Some(call) = self.own_record_call(aref) else {
            return false;
        };
        self.own_record_calls.push(call);
        true
    }

    /// The presses that ran as calls since the host last took them, in order: the host records
    /// how each came out with the dispatch.
    pub fn take_pressed(&mut self) -> Vec<Pressed> {
        std::mem::take(&mut self.pressed)
    }

    /// Select the web renderer's sandboxed frames instead of an engine transport.
    pub fn use_embedded_pages(&self) {
        if let Some(page) = &self.page {
            page.embedded.set(true);
        }
    }

    /// Ask the window's page `request`, as an action's `page.call` does, outside any run: how the
    /// host tells the page no once a call it raised ended without the person's yes.
    ///
    /// # Errors
    /// The window shows no page yet, or did not answer.
    pub fn ask_page(&self, request: &str) -> Result<String, String> {
        use tilolang_runtime::page::PageHost as _;
        let page = self
            .page
            .as_ref()
            .ok_or_else(|| "this window shows no page yet".to_owned())?;
        let station = crate::page::SharedPage(Rc::clone(page));
        // The window releases its own unanswered system question after withdrawal
        // or a refusal. This host entry point cannot approve it.
        if crate::page::declines_prompt(request) {
            return station.call_for(request, &self.me_actor());
        }
        station.call(request)
    }

    /// The engine has been asked to use a private profile, including while it
    /// starts and if it failed. No action can turn this off.
    #[must_use]
    pub fn private_page(&self) -> bool {
        self.page.as_ref().is_some_and(|page| page.private.get())
    }

    /// What the window's page started or stopped waiting on the person's yes for since the host
    /// last took it, each as the window encoded it: the host raises each as the app's call of
    /// its own action, and withdraws it once the page no longer waits.
    pub fn take_page_prompts(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.page_prompts)
    }

    /// The layout of the desktop the device shows this instance's window on, as its person reads
    /// it there, when the window handed a new one since the host last took it
    /// ([`ToApp::Desktop`]): the layout's `read` answer, as its JSON, with the press the window
    /// counts it as. The host tells the window it ran ([`Self::press_ran`]) once the views were
    /// handed it.
    pub fn take_desktop(&mut self) -> Option<(u64, String)> {
        self.desktop.take()
    }

    /// Ask the device that shows this instance's window on a desktop to carry out the layout's
    /// `action` with `argument` there, as the person it shows the window to ([`ToUi::Desktop`]).
    pub fn ask_desktop(&mut self, action: &str, argument: &serde_json::Value) {
        self.out.push(ToUi::Desktop {
            action: action.to_owned(),
            argument: argument.to_string(),
        });
    }

    /// The invocations the instance's views read (`invoked(id)`), by the id they read each by:
    /// what the host reads the records of.
    #[must_use]
    pub fn invoked_read(&self) -> Vec<String> {
        self.host()
            .map(|host| host.runtime().invoked_read())
            .unwrap_or_default()
    }

    /// The browser may ask for the model of a displayed direct reply, never
    /// for a general invocation or the approvals a native process follows.
    #[must_use]
    pub fn take_reply_model_reads(&self) -> BTreeSet<String> {
        use tilo_action_services::workspace_invocations::ReplyModelRequest;
        if self.app() != tilo_app_id::apps::ASSISTANT {
            return BTreeSet::new();
        }
        self.host()
            .map(|host| {
                host.runtime().take_invoked_reads(
                    tilo_action_services::workspace_invocations::REPLY_MODEL_PREFIX,
                )
            })
            .unwrap_or_default()
            .into_iter()
            .filter(|read| ReplyModelRequest::parse(read).is_some())
            .take(64)
            .collect()
    }

    /// Install only the model caption into a scoped read. A missing,
    /// withdrawn, or malformed record withdraws a previously shown label.
    pub fn set_reply_model(
        &mut self,
        workspace: &str,
        read: &str,
        value: Option<&serde_json::Value>,
    ) {
        use tilo_action_services::workspace_invocations::{ReplyModel, ReplyModelRequest};
        if self.app() != tilo_app_id::apps::ASSISTANT {
            return;
        }
        let Some(request) = ReplyModelRequest::parse(read) else {
            return;
        };
        let caption = value
            .and_then(|value| {
                if let Ok(model) = serde_json::from_value::<ReplyModel>(value.clone()) {
                    Some(model)
                } else {
                    // The decoder's error can quote the untrusted value.
                    tracing::warn!("withdrawing a malformed reply model caption");
                    None
                }
            })
            .filter(|v| !workspace.is_empty() && !v.model.trim().is_empty())
            .map(|v| crate::runtime::Invoked {
                workspace: workspace.to_owned(),
                id: request.turn.0.to_string(),
                state: "ended".to_owned(),
                provider: v.provider,
                model: v.model,
                ..crate::runtime::Invoked::default()
            });
        self.set_invoked(read, caption.as_ref());
    }

    /// How each invocation the views read stands, as the host read its record: `None` for one
    /// whose record names nothing.
    pub fn set_invoked(&mut self, id: &str, invoked: Option<&crate::runtime::Invoked>) {
        if let Some(host) = self.host() {
            host.runtime().set_invoked(id, invoked);
        }
    }

    /// The lines the person ran from the resource whose own id is `place`, as they stand now.
    pub fn set_lines(&mut self, place: &str, lines: &[crate::runtime::LineRun]) {
        if let Some(host) = self.host() {
            host.runtime().set_lines(place, lines);
        }
    }

    /// Whether a view of the instance read who is in a call: its host follows the system's calls
    /// from then on.
    #[must_use]
    pub fn reads_calls(&self) -> bool {
        self.host().is_some_and(|host| host.runtime().reads_calls())
    }

    /// Who is in each call the call service told of now, by the id it names each call's place by
    /// (`call_members(r)` of the resource that id is the own id of): a call not named is empty.
    pub fn set_calls(&mut self, now: HashMap<String, Vec<crate::runtime::CallMember>>) {
        if now == self.calls {
            return;
        }
        if let Some(host) = self.host() {
            for gone in self.calls.keys().filter(|key| !now.contains_key(*key)) {
                host.runtime().set_call(gone, &[]);
            }
            for (place, members) in &now {
                if self.calls.get(place) != Some(members) {
                    host.runtime().set_call(place, members);
                }
            }
        }
        self.calls = now;
        self.lenses_changed = true;
    }

    /// The microphones each call the call service told of can send, by the place it is held on:
    /// what `call_inputs(r)` reads. A call not named offers none.
    pub fn set_call_inputs(&mut self, now: HashMap<String, Vec<crate::runtime::CallInput>>) {
        if now == self.call_inputs {
            return;
        }
        if let Some(host) = self.host() {
            for gone in self
                .call_inputs
                .keys()
                .filter(|key| !now.contains_key(*key))
            {
                host.runtime().set_call_inputs(gone, &[]);
            }
            for (place, inputs) in &now {
                if self.call_inputs.get(place) != Some(inputs) {
                    host.runtime().set_call_inputs(place, inputs);
                }
            }
        }
        self.call_inputs = now;
        self.lenses_changed = true;
    }

    /// The next action the person chose at the window, with the press it is and the argument
    /// the palette collected: the host runs it as the person's own step, the way it runs any
    /// invocation of an action it publishes, and tells the instance it ran
    /// ([`Instance::press_ran`]). One a frame: what a press made opens, and the window hears
    /// it ran, before the press after it.
    pub fn take_chosen(&mut self) -> Option<Chosen> {
        let (chosen, call) = self.asked.chosen.pop_front()?;
        self.lend(call);
        Some(chosen)
    }

    /// Send the window `message` with this frame's batch: what the host knows of the actions it
    /// publishes for the window's person, which the instance does not build itself.
    pub fn say(&mut self, message: ToUi) {
        if let ToUi::Notice { undo, .. } = &message {
            self.undo_offer = undo.then(|| UndoOffer::Change(self.store.last_written()));
        }
        self.out.push(message);
    }

    /// The bound control the window's keyboard focus is in, and whether an input method is
    /// composing in it.
    #[must_use]
    pub fn focus(&self) -> (Option<&(Level, String)>, bool) {
        (self.focus.as_ref(), self.composing)
    }

    /// Run the scenario `scenario` now, as a capture stages it: its packages' first scenarios,
    /// then its own steps, written as the person's.
    ///
    /// # Errors
    ///
    /// Why the scenario did not run whole: the step that failed, the action it ran and why, or a
    /// package it uses that failed its first scenario. A capture or a test of a half-staged
    /// workspace pictures nothing the scenario tells, so the caller stops there.
    pub fn stage(&mut self, scenario: &str) -> Result<(), String> {
        self.staged = Some(scenario.to_owned());
        self.story = false;
        self.run_stage()
    }

    /// [`Self::stage`], as a capture of the story the scenario tells stages it: what it writes
    /// without a time of its own is its sample data, the workspace the story happens to, and is
    /// dated a second before the earliest change it dates.
    ///
    /// # Errors
    ///
    /// As [`Self::stage`].
    pub fn stage_story(&mut self, scenario: &str) -> Result<(), String> {
        self.staged = Some(scenario.to_owned());
        self.story = true;
        self.run_stage()
    }

    /// Run the staged scenario on a frame of its own, and answer whether it ran whole.
    fn run_stage(&mut self) -> Result<(), String> {
        let scenario = self.staged.clone().unwrap_or_default();
        self.stage_failed = None;
        self.frame();
        self.commit_planned();
        if self.staged.take().is_some() {
            return Err(format!(
                "the scenario \"{scenario}\" did not run: {} has no workspace to stage into",
                self.app
            ));
        }
        match self.stage_failed.take() {
            Some(why) => Err(format!("the scenario \"{scenario}\" failed: {why}")),
            None => Ok(()),
        }
    }

    /// The view states the window opens with, seeded before its root view is made: a state a
    /// person left the window in stands in its first frame, never one it slides into after.
    pub fn open_with_states(&mut self, states: Vec<String>) {
        self.seeded_states = states;
    }

    /// Seed [`Self::open_with_states`] on the host, naming a state that does not read as the
    /// failure of the window's opening.
    fn seed_states(&mut self, host: &Host) {
        for state in std::mem::take(&mut self.seeded_states) {
            let staged = state
                .split_once('=')
                .ok_or_else(|| {
                    format!("--state {state} names no value: write `--state place=Task.today`")
                })
                .and_then(|(name, text)| {
                    host.runtime()
                        .stage_view_state(&self.app, name.trim(), text.trim())
                        .map_err(|error| format!("--state {state}: {error}"))
                        .map(|id| (state.clone(), id))
                });
            match staged {
                Ok(staged) => self.seeded_ids.push(staged),
                Err(why) => {
                    self.open_failed = Some(why);
                    return;
                }
            }
        }
    }

    /// The states the window was staged at and never read: a check that asked for a place the
    /// window does not stand on read a picture nobody asked for, and says so rather than passing.
    pub fn unread_states(&self) -> Vec<String> {
        let Some(host) = self.host() else {
            return Vec::new();
        };
        let unread = host.runtime().unread_view_states();
        self.seeded_ids
            .iter()
            .filter(|(_, id)| unread.contains(id))
            .map(|(state, _)| state.clone())
            .collect()
    }

    /// Why the app's root did not open, once the host ran it: a window opens on it, so a host
    /// that took no root shows why rather than an empty window.
    pub fn take_open_failure(&mut self) -> Option<String> {
        self.open_failed.take()
    }

    /// The person's environment changed — the language their window speaks, their formats, or
    /// the name the window calls someone: every view that shows what only the window knows shows
    /// it again, and no other boundary runs.
    pub fn person_changed(&mut self) {
        self.person_changed = true;
    }

    fn level(&self, level: Level) -> Option<&Shown> {
        match level {
            Level::Root => self.root.as_ref(),
            Level::Detail => self.detail.as_ref(),
        }
    }

    fn level_mut(&mut self, level: Level) -> Option<&mut Shown> {
        match level {
            Level::Root => self.root.as_mut(),
            Level::Detail => self.detail.as_mut(),
        }
    }

    // ----- the host ------------------------------------------------------------------------

    /// The page this window shows: a `page.call` is one message to it and one answer back,
    /// asked for the invocation the store says the calling code serves.
    fn page_station(&self) -> Rc<crate::page::PageStation> {
        let serving = self.store.clone();
        let mut station =
            crate::page::PageStation::new(Rc::clone(&self.transport), move || serving.serving());
        station.owner = Some(self.me_actor());
        Rc::new(station)
    }

    /// Hand a host built now what its embedder gave before it: the workspace's content, and what
    /// the window's device says its person may do.
    fn hand_sources(&self, host: &Host) {
        if let Some(source) = self.content.borrow().as_ref() {
            host.set_content_source(Rc::clone(source));
        }
        if let Some(source) = self.verdicts.borrow().as_ref() {
            host.as_window(Rc::clone(source));
        }
        if let Some((apps, handed)) = self.local_window.borrow().as_ref() {
            host.as_local_window(apps.clone(), handed.clone());
        }
    }

    /// The host over the store, built with the package the first time.
    fn host_for(&mut self) -> Option<Host> {
        if let Some(host) = self.host.borrow().as_ref() {
            // Opened on what an earlier version wrote, the package brings it to where it keeps
            // it now; what that writes is written as any change is.
            // Each migration of a resource is the workspace's once: one that another device runs,
            // or that none may run yet, is asked for again a little later.
            let now = self.now();
            if !self.migrated
                && !self.migrate_asked
                && self.mode == Mode::Live
                && self
                    .migrate_again_at
                    .is_none_or(|at| now.is_some_and(|now| now >= at))
            {
                if host.migrate() > 0 {
                    self.moved = true;
                }
                if host.migration_turn_waits() {
                    // Another device's turn comes round in time: ask again a little later.
                    self.migrate_again_at = now.map(|now| now.saturating_add(MIGRATE_AGAIN_S));
                } else {
                    // A retired field waits for a move, or for the store's answer, and no timer.
                    self.migrate_again_at = None;
                    self.migrate_asked = host.migrations_wait();
                    self.migrated = !self.migrate_asked;
                }
            }
            return Some(host.clone());
        }
        self.start_host()
    }

    fn start_host(&mut self) -> Option<Host> {
        // A package refusal ends this instance. A second sync before teardown
        // must neither reload it nor send its window the same failure twice.
        if self.platform.load_refused().is_some() {
            return None;
        }
        let access = Rc::clone(&self.access);
        let built = Host::open(
            self.store.clone(),
            self.me_actor(),
            self.device.as_deref(),
            move || access.borrow().as_ref().and_then(|source| source()),
        );
        let host = match built {
            Ok(host) => host,
            Err(error) => {
                tracing::error!(%error, "the tilolang runtime could not be set up");
                return None;
            }
        };
        self.hand_sources(&host);
        host.runtime()
            .set_name_host(SharedNames(Rc::clone(&self.names)));
        let runtime = host.runtime();
        runtime.set_shown_host(PlatformShown(Rc::clone(&self.platform)));
        let platform = Rc::clone(&self.platform);
        runtime.set_sentence_by(move |kind, value| platform.sentence(kind, value));
        let platform = Rc::clone(&self.platform);
        host.set_clock(move || platform.now());
        host.runtime()
            .set_web(PlatformWeb(Rc::clone(&self.platform)));
        host.runtime()
            .set_blobs(PlatformBlobs(Rc::clone(&self.platform)));
        host.runtime()
            .set_clipboard(PlatformClipboard(Rc::clone(&self.platform)));
        let page = self.page_station();
        host.runtime()
            .set_page(crate::page::SharedPage(Rc::clone(&page)));
        self.page = Some(page);
        if let Some(pdf) = self.platform.pdf() {
            host.runtime().set_pdf(SharedPdf(pdf));
        }
        if let Some(canvas) = self.platform.canvas() {
            host.runtime().set_canvas(SharedCanvas(canvas));
        }
        host.runtime()
            .set_fonts(PlatformFonts(Rc::clone(&self.platform)));
        host.runtime()
            .set_device_files(PlatformFiles(Rc::clone(&self.platform)));
        host.runtime()
            .set_engine(crate::instance::platform::PlatformEngine(Rc::clone(
                &self.platform,
            )));
        host.runtime()
            .set_vault(crate::instance::platform::PlatformVault(Rc::clone(
                &self.platform,
            )));
        let platform = Rc::clone(&self.platform);
        host.set_zone(move || platform.zone());
        let platform = Rc::clone(&self.platform);
        host.runtime().set_zone_name(move || platform.zone_name());
        let platform = Rc::clone(&self.platform);
        host.runtime().set_week_start(move || platform.week_start());
        host.set_words(PlatformWords::new(Rc::clone(&self.platform)));
        self.hand_outside(&host);
        self.generation = self.platform.load(&host);
        if let Some(why) = self.platform.load_refused() {
            // No frame follows a failed load. Tell the window before the host
            // drops the connection at the end of this turn.
            self.say(ToUi::NotStarted(why));
            self.flush();
            return None;
        }
        if let Some(builds) = self.platform.builds()
            && self.mode != Mode::Past
            && !self.follows
        {
            self.follows = true;
            builds.follow(&self.platform.waker());
        }
        if self.mode != Mode::Past {
            // What is published and found of the workspace is read off the frame the first time;
            // the instance takes it in when it is ready.
            let _phase = tilo_resource::profiling::Phase::start("tl.publication.start");
            self.publication = self.platform.publish(&host);
        }
        *self.host.borrow_mut() = Some(host.clone());
        Some(host)
    }

    /// Open the host this instance runs on, and what it publishes with it, without running a
    /// frame: an instance opened for its callers ([`Self::without_window`]) offers what it
    /// publishes as it opens, so the call that started it is answered without waiting for a
    /// frame that has nothing of its own to show.
    pub fn open_host(&mut self) {
        let _ = self.host_for();
    }

    /// The name a bound control is announced by: the field it edits, through what the host
    /// declares of that field — the field's own word in the window's language, and its declared
    /// name in words while the package names it in no catalogue.
    fn field_name(host: &Host, binding: &Binding) -> String {
        announced(binding, |target, field| {
            type_of(host, &target.ty)
                .and_then(|ty| {
                    ty.fields
                        .iter()
                        .find(|declared| declared.id == field)
                        .map(|declared| {
                            // A field the package labels is read by that label, as its forms and
                            // its history name it; the sentence of its name otherwise.
                            let fallback = declared
                                .label
                                .clone()
                                .unwrap_or_else(|| sentence(&declared.name));
                            host.runtime().words().word(
                                &tilolang::messages::key_of(&declared.id),
                                &[],
                                &fallback,
                            )
                        })
                })
                .unwrap_or_default()
        })
    }

    // ----- later builds --------------------------------------------------------------------

    /// Take over the latest later build of the package, when this instance runs an older one:
    /// in place when it reads the state the old one wrote, and otherwise by starting over with
    /// it, as the app's next start would. The host the instance runs on afterwards.
    fn follow_updates(&mut self, host: Host) -> Host {
        let Some(update) = self
            .platform
            .builds()
            .and_then(|builds| builds.latest())
            .filter(|update| update.generation > self.generation && self.mode != Mode::Past)
        else {
            return host;
        };
        self.generation = update.generation;
        let Some(old) = host.loaded(&self.app) else {
            return host;
        };
        let title = old.meta.title.clone();
        let host = match crate::upgrade::compare(&old.meta, &update.bundle.meta) {
            Upgrade::InPlace => match host.load_bundle(&update.bundle) {
                Ok(_) => {
                    self.reopen(&host);
                    tracing::info!("tilolang: {title} runs the new build, with its state");
                    host
                }
                Err(error) => {
                    tracing::warn!(
                        "tilolang: {title} keeps the last build: the new one does not load: {error}"
                    );
                    return host;
                }
            },
            Upgrade::Restart(reason) => {
                tracing::info!(
                    "tilolang: {title}: {reason}; it starts over on the new build, with its data"
                );
                let old = host.clone();
                self.start_over().unwrap_or_else(|| {
                    *self.host.borrow_mut() = Some(old.clone());
                    old
                })
            }
        };
        self.platform.surface_changed(&self.app, &update.bundle);
        self.taken_build = Some(update.generation);
        host
    }

    /// Open the root and the detail again on the package `host` now runs: the same resources,
    /// so the same windows and their view state.
    fn reopen(&mut self, host: &Host) {
        // A history the window showed closes: the level shows what it showed before it.
        let detail = match self.leave_history() {
            Some(before) => {
                if before.is_none() {
                    self.out.push(ToUi::Close);
                }
                before
            }
            None => self
                .detail
                .as_ref()
                .map(|view| (view.target.clone(), view.with.clone())),
        };
        let Ok(target) = host.root_of_layer(&self.app, &self.root_view) else {
            tracing::warn!(app = self.app, "the new build has no root to open");
            return;
        };
        let Ok(view) =
            host.open_view_beside(&self.app, &self.root_view, &self.root_beside, &target)
        else {
            tracing::warn!(app = self.app, "the new build has no root to open");
            return;
        };
        self.root = Some(Shown::new(target, self.spaced(Level::Root, view)));
        if let Some(page) = self.page_document().cloned() {
            self.show_in_place(&page);
        }
        self.send_open(Level::Root, None);
        self.detail = detail.and_then(|(target, with)| {
            let view = host.open_resource(&target, with.as_deref()).ok()?;
            let mut view = Shown::new(target, self.spaced(Level::Detail, view));
            view.with = with;
            Some(view)
        });
        if self.detail.is_some() {
            self.send_open(Level::Detail, None);
        } else {
            self.reopen_facts();
        }
        self.lenses_changed = true;
        // What is published and offered follows the new build's declarations.
        if self.publication.take().is_some() {
            self.publication = self.platform.publish(host);
        }
        self.commit_planned();
    }

    /// Start over: a new runtime that loads the latest build and reads the store afresh, as a
    /// start of the app does. View state and the open detail start over; every resource is the
    /// one the instance had.
    fn start_over(&mut self) -> Option<Host> {
        self.publication = None;
        self.root = None;
        self.leave_history();
        if self.detail.take().is_some() | self.facts.take().is_some() {
            self.out.push(ToUi::Close);
        }
        *self.host.borrow_mut() = None;
        if self.sink.is_none() {
            self.sink = Some(Box::new(crate::sink::LogSink::dev()));
        }
        self.started = false;
        self.store.moved();
        self.host_for()
    }

    // ----- presence ------------------------------------------------------------------------

    /// Bring the lenses the views read up to date with presence: everyone else at each resource
    /// (`peers`, by resource id), and the person themselves at the detail view's resource.
    /// Everyone composing a message in the detail view is a typist there, whether or not they
    /// said they are at it (someone an app carries in from another service only types):
    /// `composers` names them, and their lens reads `composing` (`lenses(c)`), so a
    /// conversation can say "… is typing" without reading a draft.
    pub fn set_peers_and_composers(
        &mut self,
        peers: HashMap<String, Vec<MemberId>>,
        composers: &[MemberId],
    ) {
        let detail = self.detail_target().map(ResourceRef::id_string);
        let mut now: HashMap<String, Vec<(Actor, bool, bool)>> = HashMap::new();
        for (resource, here) in peers {
            let at_detail = detail.as_ref() == Some(&resource);
            let lenses = now.entry(resource).or_default();
            for who in here {
                let typing = at_detail && composers.contains(&who);
                lenses.push((Actor::Member(who), false, typing));
            }
        }
        if let Some(detail) = detail {
            let me = self.me_actor();
            let lenses = now.entry(detail).or_default();
            for who in composers {
                if !lenses.iter().any(|(at, _, _)| at.member_id() == Some(who)) {
                    lenses.push((Actor::Member(who.clone()), false, true));
                }
            }
            lenses.push((me, true, false));
        }
        if now == self.lenses {
            return;
        }
        if let Some(host) = self.host() {
            for gone in self.lenses.keys().filter(|key| !now.contains_key(*key)) {
                host.runtime().set_lenses(gone, &[]);
            }
            for (resource, lenses) in &now {
                if self.lenses.get(resource) != Some(lenses) {
                    host.runtime().set_lenses(resource, lenses);
                }
            }
        }
        self.lenses = now;
        self.lenses_changed = true;
    }

    /// Where each other member is in the document of each resource, as their app declared it
    /// with `presence`, by the resource's id: the member, their point and what they selected, in
    /// the document's own units. What `spots(r)` reads in this app's views.
    pub fn set_spots(&mut self, spots: HashMap<String, Vec<(MemberId, [f64; 6])>>) {
        if spots == self.spots {
            return;
        }
        if let Some(host) = self.host() {
            for gone in self
                .spots
                .keys()
                .filter(|resource| !spots.contains_key(*resource))
            {
                host.runtime().set_spots(gone, &[]);
            }
            for (resource, at) in &spots {
                if self.spots.get(resource) == Some(at) {
                    continue;
                }
                let at: Vec<(Actor, [f64; 6])> = at
                    .iter()
                    .map(|(who, at)| (Actor::Member(who.clone()), *at))
                    .collect();
                host.runtime().set_spots(resource, &at);
            }
        }
        self.spots = spots;
        self.lenses_changed = true;
    }

    /// Where the person looking is in the document a view of the window draws, as the view
    /// declared it with `presence`: the resource it is in, and the point and what they selected,
    /// in the document's own units. The detail view's when it declares one (the document in
    /// front), else the root view's (a window that draws its document itself, like a cut).
    #[must_use]
    pub fn declared_spot(&self) -> Option<(ResourceRef, [f64; 6])> {
        self.level(Level::Detail)
            .and_then(|shown| shown.view.borrow().declared_spot())
            .or_else(|| {
                self.level(Level::Root)
                    .and_then(|shown| shown.view.borrow().declared_spot())
            })
    }

    // ----- staging -------------------------------------------------------------------------

    /// Run the scenario a capture stages: its hidden action fills the workspace.
    fn run_staged(&mut self, host: &Host) {
        let Some(name) = self.staged.take() else {
            return;
        };
        let Some((scenario, seed)) = host.loaded(&self.app).and_then(|package| {
            let scenarios = &package.meta.scenarios;
            let found = scenarios
                .iter()
                .find(|scenario| scenario.name == name)
                .cloned()?;
            let seed = scenarios.first().is_some_and(|first| first.name == name);
            Some((found, seed))
        }) else {
            self.stage_failed = Some(format!("{} has no scenario \"{name}\"", self.app));
            return;
        };
        // What the scenarios write without a time of their own is their sample data, and what
        // they date is the story they tell: the store dates the one before the other.
        let now = self.platform.now();
        if self.story {
            host.store().hold_sample(&now);
        }
        // The packages this one points into (a board's apps) are staged first, each with its
        // first scenario, so a scenario that attaches their roots shows them filled. A first
        // scenario is a seed: what its outside services hold is taken in through their origins
        // before it, as a seeded workspace takes it in.
        let mut failed = Vec::new();
        for used in used_packages(host, &self.app) {
            if let Some(first) = used.meta.scenarios.first() {
                let staged = crate::origin::take_in_samples(host, &used.meta.app, &now)
                    .and_then(|()| self.run_scenario(host, &used.meta.app, &first.action));
                if let Err(why) = staged {
                    failed.push(format!("{} \"{}\": {why}", used.meta.app, first.name));
                }
            }
        }
        if seed && let Err(why) = crate::origin::take_in_samples(host, &self.app, &now) {
            failed.push(format!("{} \"{name}\": {why}", self.app));
        }
        let shown = match self.run_scenario(host, &self.app.clone(), &scenario.action) {
            Ok(shown) => shown,
            Err(why) => {
                failed.push(format!("{} \"{name}\": {why}", self.app));
                None
            }
        };
        if let Err(error) = host.store().release_sample() {
            failed.push(format!(
                "the store refused what the scenario wrote: {error}"
            ));
        }
        if !failed.is_empty() {
            self.stage_failed = Some(failed.join("; "));
        }
        self.commit_planned();
        // A scenario that returns a resource shows it, as a primary action shows what it made:
        // in place in the list of the place it belongs to, when the view lists its type. A
        // script opened it, so a narrow window brings it in front at once.
        if let Some(shown) = shown {
            // A scenario staged before the window's root opens: the resource it shows is shown
            // once the root is there, never opened as a page of its own ([`Self::open_to_read`]).
            if self.windowless && self.root.is_none() {
                self.staged_shown = Some(shown);
            } else {
                self.show_in_window(&shown, Some(ui::Front::Action), 0);
                // A page the view's answer for it asks (`on show` -> `open`) opens in this step.
                self.follow_opens(0);
            }
        }
    }

    /// Run a scenario (its hidden action `action`) of the package `app` over its root: the
    /// resource it returned, when it returns one, or why it did not run whole. A part draws over
    /// another app's state and has no root of its own: its scenario writes what it can without
    /// one.
    fn run_scenario(
        &self,
        host: &Host,
        app: &str,
        action: &str,
    ) -> Result<Option<ResourceRef>, String> {
        let rootless = host
            .loaded(app)
            .is_some_and(|package| package.meta.roots.is_empty());
        if !rootless {
            host.root_of(app)
                .map_err(|error| format!("the package has no root to stage: {error}"))?;
        }
        match host
            .runtime()
            .invoke_action(&self.me_actor(), (action, Vec::new()))
        {
            Ok(InvokeOutcome::Done(Value::Ref(shown))) => {
                Ok(Some(Rc::unwrap_or_clone(shown.target)))
            }
            Ok(InvokeOutcome::Done(_)) => Ok(None),
            Ok(other) => Err(format!("it did not run: {other:?}")),
            Err(error) => Err(error.to_string()),
        }
    }

    // ----- the API ------------------------------------------------------------------------

    fn dismiss_change_offer(&mut self) {
        if matches!(self.undo_offer, Some(UndoOffer::Change(_))) {
            self.notice(Words::Plain(String::new()), ui::NoticeKind::Info);
        }
    }

    fn notice(&mut self, words: Words, kind: ui::NoticeKind) {
        // The window shows one notice at a time: what the one before offered to take back is
        // gone with it.
        self.say(ToUi::Notice {
            words,
            kind,
            undo: false,
        });
    }

    /// What the window says of an open of `anchor` that named nothing (`error`). A record a
    /// reading listed, gone since a link to it was made, is said gone in the view's own words when
    /// its answer for the record's kind refuses it (`require`); anything else could not be
    /// opened. Nothing is shown either way.
    fn named_nothing(&mut self, host: &Host, anchor: &str, through_a_view: bool, error: &str) {
        let refused = (!through_a_view)
            .then(|| host.gone_record(anchor))
            .flatten()
            .and_then(|record| {
                let root = self.root.as_ref()?;
                let refused = root.view.borrow().refuses_to_show(&record);
                refused
                    .inspect_err(|error| {
                        tracing::warn!(%error, "a view did not answer for an item");
                    })
                    .ok()
                    .flatten()
            });
        if let Some(why) = refused {
            self.notice(Words::Plain(why), ui::NoticeKind::Error);
        } else {
            tracing::warn!(%error, "a search hit named nothing in the workspace");
            self.notice(Words::phrase("tilolang-open-failed"), ui::NoticeKind::Error);
        }
    }

    /// What the person asked for did not happen, for `why`, and the window says so: the
    /// document's changes stay on this device (the workspace refused them for good), an undo or
    /// redo failed (somebody else having changed the document since is never a failure: undo
    /// leaves their newer value), or the action they chose from the window's command palette
    /// did not run.
    pub fn failed(&mut self, why: String) {
        self.notice(Words::Plain(why), ui::NoticeKind::Error);
        self.flush();
    }

    /// Whether what `press` made still opens: a press the person moved on after (they put the
    /// keyboard in a field, typed or pressed again while it ran) leaves the page they moved on in. The window
    /// numbers its presses from one, so a press numbered zero is no press of the window's — an
    /// action a host or a scenario ran without one — and nothing moved on after it.
    fn opens_over(&self, press: u64) -> bool {
        press == 0 || (press > self.moved_on_after && press >= self.fired)
    }

    /// Show what a person's press made, and what search hits or agents asked the window to
    /// show.
    fn take_open_requests(&mut self) -> bool {
        let aside = self.take_aside();
        // What a press made comes to the front as the person's input does, and takes the
        // keyboard; a search hit or an agent's `open` moved no hand, and lands at once.
        let (opens, mut shows) = one_per_press(
            std::mem::take(&mut self.pressed_opens),
            std::mem::take(&mut self.pressed_shows),
        );
        let anchors: Vec<(crate::effects::OpenEffect, ui::Front, u64)> = opens
            .into_iter()
            .filter(|(press, _)| self.opens_over(*press))
            .map(|(press, anchor)| {
                (
                    crate::effects::OpenEffect::Open { anchor },
                    ui::Front::Input,
                    press,
                )
            })
            .chain(
                std::mem::take(&mut *self.open_requests.borrow_mut())
                    .into_iter()
                    .map(|open| (open, ui::Front::Action, 0)),
            )
            .collect();
        shows.retain(|(press, _)| self.opens_over(*press));
        if anchors.is_empty() && shows.is_empty() {
            return aside;
        }
        let Some(host) = self.host() else {
            return false;
        };
        // What the views asked before this step is no press of what it shows.
        let mut asked = self.view_events(0);
        for (open, front, press) in anchors {
            // A hit names the published resource (`tl:<app>:<id>`) or the resource's id, and
            // the paragraph of its text to show when it is a hit on one.
            let (anchor, block) = crate::search::split_anchor(open.anchor());
            let anchor = anchor
                .strip_prefix("tl:")
                .and_then(|rest| rest.split_once(':'))
                .map_or(anchor, |(_, id)| id);
            match host.open_plan(&self.app, anchor, open.view()) {
                Ok(plan) => {
                    // The paragraph is shown by the editor of the text that holds it, wherever
                    // the window draws that, once the window shows the resource.
                    let in_text = block.is_some();
                    self.revealing = block.map(|block| Revealing {
                        resource: crate::naming::resource_id(
                            &plan.app,
                            &tilolang_runtime::value::flat_id(anchor),
                        ),
                        block,
                    });
                    // A hit inside what the window shows (a page of the document, not the
                    // document) selects its row there, once a list of the window lists it.
                    self.selecting = plan
                        .target
                        .as_ref()
                        .filter(|target| !in_text && target.id_string() != anchor)
                        .and_then(|_| host.store().type_of_id(anchor))
                        .and_then(|ty| ResourceRef::parse_id(anchor, ty));
                    // The app's own root in its default view is what the window shows already. A
                    // record of another app's reading (a Windows program) is no root of this app,
                    // though the window shows it.
                    let own_root = |target: &ResourceRef| {
                        plan.app == self.app
                            && target.item.is_none()
                            && !tilolang_runtime::foreign::is_foreign(target)
                    };
                    if let Some(target) = plan.target
                        && (!own_root(&target) || plan.view.is_some())
                    {
                        match plan.view.as_deref() {
                            None => self.show_in_window(&target, Some(front), press),
                            Some(view) => self.open_detail(&target, Some(view), Some(front), press),
                        }
                        asked.extend(self.view_events(press));
                    }
                    self.commit_planned();
                }
                Err(error) => self.named_nothing(&host, anchor, open.view().is_some(), &error),
            }
        }
        // What a chosen action made shows where the window shows its kind, and nowhere else: a
        // kind the window has no place for leaves the window as it was.
        for (press, anchor) in shows {
            let anchor = anchor
                .strip_prefix("tl:")
                .and_then(|rest| rest.split_once(':'))
                .map_or(anchor.as_str(), |(_, id)| id);
            match host.open_plan(&self.app, anchor, None) {
                Ok(plan) => {
                    if let Some(target) = plan.target
                        && plan.view.is_none()
                        // A view can explicitly show an imported resource, such as a
                        // Chat thread inside Assistant. Page routes remain app-local.
                        && (plan.app != self.app
                            || !self.route_page(&target, Some(ui::Front::Input), press))
                        && self.show_in_place(&target)
                    {
                        self.out.push(ToUi::Front {
                            front: ui::Front::Input,
                            shows: Some((press, wire::resource(&target))),
                        });
                        asked.extend(self.view_events(press));
                    }
                    self.commit_planned();
                }
                Err(error) => {
                    tracing::warn!(%error, "what an action made named nothing in the workspace");
                }
            }
        }
        // Showing an item runs the view's answer for it (`on show`), which may itself open a
        // page (`open(x)`): that ask is taken in this same step, as the press of what was shown
        // asked it, so the page a primary action made opens in the frame that ran it.
        self.follow_events(asked);
        true
    }

    fn settle_effects(&mut self) -> bool {
        // What waits in the document is settled once the instance reads the document.
        if !std::mem::take(&mut self.settle_due) || self.mode != Mode::Live {
            return false;
        }
        let Some(host) = self.host() else {
            return false;
        };
        match host.settle_effects() {
            Ok(settled) => {
                // What was marked as being handed over is handed over by the next settle,
                // which nothing else would ask for.
                self.settle_due |= settled.owes_settle;
                if settled.written == 0 {
                    return false;
                }
                self.commit_planned();
                true
            }
            Err(error) => {
                tracing::warn!(%error, "outside effects could not be settled");
                false
            }
        }
    }

    /// What follows the runtime's writes: how the save of the person's changes stands, and the
    /// outside effects they queued are settled. A write the store refused keeps the act that made
    /// it, so the person's Retry runs it once more, and the window's bar says so with "Try again".
    pub fn commit_planned(&mut self) {
        if self.mode == Mode::Past {
            return;
        }
        match self.store.take_refusal() {
            Some(why) => {
                let said = refusal_words(self.platform.as_ref(), &why);
                self.refused = self.failed_act();
                self.save_live = None;
                self.tell_save(ui::SaveStatus::Failed(said.clone()));
                self.save_failed = Some(said);
            }
            None => self.follow_save(),
        }
        self.settle_due = true;
    }

    /// Say how a save that was not refused stands: one the store still holds is under way, one
    /// that landed is saved, and an act that wrote nothing leaves the status as it found it.
    fn follow_save(&mut self) {
        if self.store.writing() {
            self.tell_save(ui::SaveStatus::Saving);
            return;
        }
        let written = self.store.write_count();
        if written != self.save_written {
            self.save_written = written;
            self.save_failed = None;
            self.save_live = None;
            self.refused = None;
            self.tell_save(ui::SaveStatus::Saved);
        } else if let Some(act) = self.save_live.take() {
            // The act wrote nothing: what the status said before it stands, a refusal among it.
            let status = match &self.save_failed {
                Some(why) => ui::SaveStatus::Failed(why.clone()),
                None => act.before.unwrap_or(ui::SaveStatus::Saved),
            };
            self.tell_save(status);
        }
    }

    /// An act that may write is under way: the window hears the save begin, and one that waits on
    /// a call keeps saying it until the store takes it.
    fn begin_save(&mut self) {
        self.save_live = Some(SavingAct {
            before: self.told_save.clone(),
        });
        self.tell_save(ui::SaveStatus::Saving);
    }

    /// Tell the window the save status, when it changed.
    fn tell_save(&mut self, status: ui::SaveStatus) {
        if self.told_save.as_ref() == Some(&status) {
            return;
        }
        self.told_save = Some(status.clone());
        self.out.push(ToUi::Save(status));
    }

    /// Whether Undo and Redo at the window would take back or bring back a step of the person's,
    /// as last told it ([`ToUi::Undoable`]): what a window's surface offers of its Edit actions.
    /// `None` before the instance told it, which is every instance that shows no window.
    #[must_use]
    pub fn undoable(&self) -> Option<(bool, bool)> {
        self.told_undoable
    }

    /// Tell the window whether its Undo and Redo would take back or bring back a step of the
    /// person's, as the record's history says now. It walks every document's change graph, so
    /// this is asked when the window opens and after an undo or redo, never as the person types.
    pub fn recheck_undoable(&mut self) {
        let (undo, redo) = self.store.undoable(Some(&self.me_actor()));
        self.say_undoable(undo, redo);
    }

    /// Tell the window [`ToUi::Undoable`] once it changes.
    fn say_undoable(&mut self, undo: bool, redo: bool) {
        if self.told_undoable == Some((undo, redo)) {
            return;
        }
        self.told_undoable = Some((undo, redo));
        self.out.push(ToUi::Undoable { undo, redo });
    }

    fn retry_view(&self, event: &ToApp) -> Option<Rc<RefCell<ViewInstance>>> {
        match event {
            ToApp::Fire { level, .. }
            | ToApp::Toggle { level, .. }
            | ToApp::Splice { level, .. }
            | ToApp::Edit { level, .. }
            | ToApp::EditRich { level, .. } => self.view(*level),
            ToApp::FormSubmit { form } => self
                .form
                .as_ref()
                .filter(|p| p.id == *form)
                .map(|p| Rc::clone(&p.view)),
            _ => None,
        }
    }

    fn destination(&self, event: &ToApp) -> Option<Destination> {
        let view = self.retry_view(event)?;
        match event {
            ToApp::Fire {
                key, event, value, ..
            } => {
                let value = value
                    .as_ref()
                    .and_then(wire::runtime_value)
                    .map(|v| self.resolved(v));
                let held = tilolang_runtime::Held {
                    shift: self.held.shift,
                    command: self.held.command,
                    alt: self.held.alt,
                };
                view.borrow()
                    .fired_action(key, event, value.as_ref(), held)
                    .ok()?
                    .map(Destination::Action)
            }
            ToApp::FormSubmit { .. } => self
                .form
                .as_ref()?
                .completed(&self.host()?)
                .ok()
                .map(Destination::Action),
            ToApp::Toggle { key, target, .. }
            | ToApp::Splice { key, target, .. }
            | ToApp::Edit { key, target, .. }
            | ToApp::EditRich { key, target, .. } => {
                let (record, field) = view.borrow().bound_field_binding(key)?;
                (wire::resource(&record) == *target).then_some(Destination::Field(record, field))
            }
            _ => None,
        }
    }

    fn failed_act(&mut self) -> Option<Box<Retry>> {
        let event = self.retry_act.take()?;
        let destination = self.retry_destination.take()?;
        let view = Rc::downgrade(&self.retry_view(&event)?);
        // A write can depend on records beyond its target. Even a change followed by Undo
        // breaks continuity. Start watching only on failure, after the attempted write.
        let changes = self.store.watch();
        let _ = changes.take();
        Some(Box::new(Retry {
            event,
            view,
            destination,
            changes,
            owner: self.me.clone(),
            call: self.store.serving(),
            signer: self.store.serving_signer(),
            generation: self.generation,
            held: self.held,
        }))
    }

    fn try_again(&mut self) {
        if let Some(retry) = self.refused.take()
            && retry.owner == self.me
            && retry.generation == self.generation
            && retry.call == self.store.serving()
            && retry.signer == self.store.serving_signer()
            && retry.held == self.held
            && !retry.changes.moved()
            && let Some(view) = self.retry_view(&retry.event)
            && retry.view.ptr_eq(&Rc::downgrade(&view))
            && self.destination(&retry.event).as_ref() == Some(&retry.destination)
        {
            self.retrying = true;
            self.event(retry.event);
            self.retrying = false;
        } else if self.save_failed.is_some() {
            self.notice(Words::phrase("tilolang-retry-stale"), ui::NoticeKind::Error);
        }
    }

    // ----- what the person did -------------------------------------------------------------

    /// Take what the window sent and do it. Whether anything was.
    fn receive(&mut self) -> bool {
        let mut changed = false;
        // Take one snapshot before running any handler. A change handler can itself ask
        // the page and receive more typing while it waits. That typing goes first next turn.
        let mut arrived = self
            .page
            .as_ref()
            .map(|page| page.waiting())
            .unwrap_or_default();
        arrived.extend(self.take_arrived());
        self.ahead.extend(self.rich_chains.coalesced(arrived));
        while let Some((message, gestures)) = self.ahead.pop_front() {
            changed = true;
            self.taking = gestures;
            self.event(message);
            self.taking = 1;
        }
        changed
    }

    /// What the window sent that has not been read yet, in the order it sent it.
    fn take_arrived(&self) -> Vec<ToApp> {
        let mut arrived: Vec<ToApp> = Vec::new();
        loop {
            let batch = match self.transport.borrow_mut().recv() {
                Ok(Some(batch)) => batch,
                // Nothing more, or the window closed: the instance ends on this turn.
                Ok(None) | Err(tilo_render_protocol::WireError::Closed) => break,
                Err(error) => {
                    tracing::warn!(%error, "the window's connection failed");
                    break;
                }
            };
            match ui::decode_batch::<ToApp>(&batch) {
                Ok(messages) => arrived.extend(messages),
                Err(error) => tracing::warn!(%error, "the window sent what is no batch"),
            }
        }
        arrived
    }

    /// Layout gave the view of `level` at `key` — the level's own root, or a view call by its
    /// `fragment`'s key — `width` by `height` rem of the window: its `space` follows, with a
    /// class changing only past its boundary by the hysteresis, and the boundary runs again only
    /// when something it read of it changed.
    fn offer_space(&mut self, level: Level, key: &str, width: f64, height: f64, rem: f64) {
        let spaces = match level {
            Level::Root => &mut self.root_space,
            Level::Detail => &mut self.detail_space,
        };
        let space = spaces.get(key).map_or_else(
            || crate::runtime::space::Space::from_rem(width, height).with_rem(rem),
            |before| before.followed(width, height).with_rem(rem),
        );
        spaces.insert(key.to_owned(), space);
        if let Some(view) = self.view(level) {
            view.borrow_mut().set_space(key, space);
        }
    }

    /// `view`, about to be shown in `level`, offered the space the level's root has.
    fn spaced(&self, level: Level, mut view: ViewInstance) -> ViewInstance {
        let space = match level {
            Level::Root => self.root_space.get("").copied(),
            Level::Detail => self.detail_space.get("").copied(),
        };
        if let Some(space) = space {
            view.set_space("", space);
        }
        view
    }

    /// Take in what the window tells of itself and of the person at it, which runs nothing
    /// there and then: where the keyboard is, whether an input method composes, the space a
    /// view has, and the undos and redos asked for, which the one who runs
    /// the instance carries out on the document ([`Self::take_history`]).
    fn window_told(&mut self, told: ToApp) {
        match told {
            // The notice in front takes back what it reported: the marks the person just moved
            // seen, where it was that notice, else the document's last change.
            ToApp::Undo => {
                let taken = matches!(self.undo_offer, Some(UndoOffer::Seen))
                    && self
                        .host()
                        .is_some_and(|host| host.runtime().undo_seen(&self.me_actor()));
                if matches!(self.undo_offer, Some(UndoOffer::Seen)) {
                    self.notice(Words::Plain(String::new()), ui::NoticeKind::Info);
                }
                if !taken {
                    self.history
                        .push_back((HistoryAsk::Undo, self.asked.window.clone()));
                }
            }
            ToApp::Redo => self
                .history
                .push_back((HistoryAsk::Redo, self.asked.window.clone())),
            ToApp::Back if self.window_history.is_some() => self.close_history(),
            ToApp::Back => self.close_detail(),
            // The press the next event came with: a call it makes names it.
            ToApp::Pressed(serial) => tilo_actions::remote::press_points::pressing(serial),
            ToApp::Desktop { layout } => {
                // Counted as the window counts it: a press it waits on.
                self.fired = self.fired.saturating_add(1);
                // One the host did not take yet is taken by the newer one.
                if let Some((older, _)) = self.desktop.replace((self.fired, layout)) {
                    // Taken outside the frame that shows what presses made: the window must not
                    // wait for it.
                    self.press_ran(older);
                    self.tell_took();
                }
            }
            ToApp::Focus { at } => self.focus = at,
            ToApp::Composing(composing) => self.composing = composing,
            ToApp::Said(said) => match serde_json::from_slice(&said) {
                Ok(said) => self.window_said.push(said),
                Err(error) => tracing::warn!(%error, "the window's presence word does not read"),
            },
            ToApp::Held(held) => self.held = held,
            asked @ (ToApp::AddEmoji { .. } | ToApp::RemoveEmoji { .. }) => {
                self.emoji_asks.push(asked);
            }
            // The person asked for a write the store refused to be tried again: the act that
            // made it runs once more, and a second refusal stands.
            ToApp::SaveAgain => self.try_again(),
            // What the person does next serves the call they signed for it: the writes it makes
            // are stamped with it, as the member it names, until the window ends it.
            ToApp::Serving { call, invoker } => {
                let call = if call.is_empty() {
                    None
                } else {
                    match serde_json::from_slice::<tilo_actions::remote::SignedCall>(&call) {
                        Ok(call) => Some(WindowCall { call, invoker }),
                        Err(error) => {
                            tracing::error!(%error, "the window's signed call does not read");
                            return;
                        }
                    }
                };
                self.asked.window.clone_from(&call);
                self.serve_call(call);
            }
            ToApp::Space {
                level,
                key,
                width,
                height,
                rem,
            } => self.offer_space(
                level,
                &key,
                f64::from(width),
                f64::from(height),
                f64::from(rem),
            ),
            other => tracing::error!(?other, "the window told of something it does not"),
        }
    }

    /// Carry out `message`, one thing the window told of the person at it, as a step of theirs,
    /// and send what followed it: what a press made, and what the window hears after a press.
    fn event(&mut self, message: ToApp) {
        // The person pressed "Try again": what the store refused runs once more, as the act it
        // was, and never as a press of the window's.
        if matches!(message, ToApp::SaveAgain) {
            self.try_again();
            return;
        }
        // A new gesture can supersede even an identical draft. Never replay history
        // commands against a different head or a submit after cancellation.
        if matches!(
            message,
            ToApp::Fire { .. }
                | ToApp::Toggle { .. }
                | ToApp::Splice { .. }
                | ToApp::SpliceRich { .. }
                | ToApp::Edit { .. }
                | ToApp::EditRich { .. }
                | ToApp::FormSubmit { .. }
                | ToApp::FormEdit { .. }
                | ToApp::FormCancel { .. }
                | ToApp::Undo
                | ToApp::Redo
                | ToApp::Back
                | ToApp::Open { .. }
                | ToApp::OpenReference { .. }
                | ToApp::History { .. }
                | ToApp::Serving { .. }
                | ToApp::Invoke { .. }
        ) {
            self.refused = None;
        }
        // A rich-text gesture sent as the words it spliced is carried out as the gesture it is.
        let message = match self.rich_chains.resolve(message) {
            Ok(message) => message,
            Err(words) => {
                self.notice(words, ui::NoticeKind::Error);
                return;
            }
        };
        let pressed = matches!(message, ToApp::Fire { .. });
        if moves_on(&message) {
            self.moved_on_after = self.fired;
        }
        if pressed || moves_on(&message) {
            self.moves = self.moves.wrapping_add(1);
        }
        let press = self.carried(message);
        // A press may run one of the app's actions: the frame after it takes in what the action
        // wrote, which the store told the views of, and what is published of it. The store is not
        // what moved — a press that only sets view state writes nothing, and a press that writes
        // names what it changed — so nothing is read again but what the change reached.
        if pressed {
            self.moved = true;
        }
        if pressed {
            let _phase = tilo_resource::profiling::Phase::start("instance.event.pressed");
            // What the press made opens now, and the window hears right after it that the press
            // ran: what the person typed after it goes to what it opened, never to what a later
            // press of the same batch opens.
            // What it opened is drawn before what the person did after the press reaches the
            // view: the page beside the list shows the item the press opened, and what they
            // type into it is that item's. What the person did after the press while it ran
            // is read first: one who moved on keeps their page ([`Self::moved_on_after`]).
            let mut arrived = self.take_arrived();
            // Input already taken by a synchronous page call must precede any later batch.
            // Leave both for the next turn so another page call cannot keep this turn alive.
            let moved_while_waiting = self
                .page
                .as_ref()
                .is_some_and(|page| page.look_ahead(&mut arrived, moves_on));
            self.ahead.extend(self.rich_chains.coalesced(arrived));
            if moved_while_waiting || self.ahead.iter().any(|(message, _)| moves_on(message)) {
                self.moved_on_after = self.fired;
                self.moves = self.moves.wrapping_add(1);
            }
            self.take_open_requests();
            self.poll_views();
            self.press_ran(press);
            self.tell_took();
        }
    }

    /// Carry out one of the person's acts and say what followed it: its refusal in the bar
    /// (unless the store refused its write, which the save status says with its Retry), the save
    /// it made, and what an action it ran made.
    /// The press the window numbered `message`, or 0 when it is none: what it opens and makes
    /// goes by that number, never by one kept from before.
    fn carried(&mut self, message: ToApp) -> u64 {
        let mut ran: Option<Ran> = None;
        let fired = self.fired;
        self.retry_act = retryable(&message);
        self.retry_destination = match &message {
            ToApp::Toggle { .. }
            | ToApp::Splice { .. }
            | ToApp::Edit { .. }
            | ToApp::EditRich { .. } => self.destination(&message),
            _ => None,
        };
        let written = self.store.last_written();
        if announces_saving(&message) {
            self.begin_save();
        }
        let outcome = {
            let _phase = tilo_resource::profiling::Phase::start("instance.event.carry_out");
            self.carry_out(message, &mut ran)
        };
        if let Err(words) = outcome {
            // A write the store refused is said by the save status, which keeps the act for the
            // person's Retry; any other refusal is the bar's to say.
            if !self.store.refused() {
                self.notice(words, ui::NoticeKind::Error);
            }
            // What the controls show goes back to what they are bound to.
            for level in [Level::Root, Level::Detail] {
                if let Some(view) = self.level_mut(level) {
                    view.bound.clear();
                }
                self.send_bound(level);
            }
        }
        {
            let _phase = tilo_resource::profiling::Phase::start("instance.event.commit");
            self.commit_planned();
        }
        // A write of the person's own is a step an undo takes back at once, so the window is told
        // so without walking the record's history, which a keystroke must not. A redo that stood
        // stands: a new step takes back no undo, so it stays offered.
        if self.store.last_written() != written {
            let redo = self.told_undoable.is_some_and(|(_, redo)| redo);
            self.say_undoable(true, redo);
        }
        let press = if self.fired == fired { 0 } else { self.fired };
        if let Some(ran) = ran {
            let _phase = tilo_resource::profiling::Phase::start("instance.event.after_action");
            self.after_action(ran, press);
        }
        // Bind an action's notice to its own write, even if another press
        // is processed before this frame is sent.
        self.take_said();
        self.follow_opens(press);
        self.retry_act = None;
        press
    }

    /// Carry out what the window told `self` of, answering what it could not do in words; `ran`
    /// takes the action it applied, what that returned and what it was run on, when it ran one.
    fn carry_out(&mut self, message: ToApp, ran: &mut Option<Ran>) -> Result<(), Words> {
        match message {
            ToApp::Terminal { session, input } => {
                if self.shows_terminal(&session) {
                    self.terminal_input.push((session, input));
                }
                Ok(())
            }
            ToApp::History { open } => {
                self.show_history(open);
                Ok(())
            }
            // The window refused something it was sent and takes the views whole again.
            ToApp::Resend => {
                for level in [Level::Root, Level::Detail] {
                    self.send_open(level, None);
                }
                Ok(())
            }
            ToApp::Fire {
                level,
                key,
                event,
                value,
                gesture,
            } => self.fire(level, &key, &event, value.as_ref(), gesture.as_deref(), ran),
            edit @ (ToApp::Toggle { .. }
            | ToApp::Splice { .. }
            | ToApp::Edit { .. }
            | ToApp::EditRich { .. }
            | ToApp::SpliceRich { .. }) => self.edit_event(edit),
            // Only the system's confirm answers a call that asks the person: a window's answer to a
            // suggestion's card is none.
            ToApp::Resolve { .. } => Err(Words::phrase("tilolang-ask-needs-approval")),
            ToApp::Open { resource } => {
                self.show_now(&resource);
                Ok(())
            }
            ToApp::OpenReference { reference } => {
                self.open_reference(&reference);
                Ok(())
            }
            ToApp::Rows {
                level,
                list,
                start,
                end,
                open,
                menu,
                store,
            } => {
                self.rows_asked = self.rows_asked.saturating_add(1);
                let range = start as usize..end as usize;
                self.request_rows(
                    level,
                    &list,
                    range,
                    (open.as_deref(), menu.as_deref()),
                    Some(store),
                );
                Ok(())
            }
            // A window draws no asking of its own: the shell's one asking view answers what was
            // asked, through the dispatch. And no page call waits for an answer yet: the window's
            // page runs nothing the app's actions ask of it.
            // A page acknowledgment belongs only to the outstanding handover.
            ToApp::Answer(_) | ToApp::PageAnswer { .. } | ToApp::PageResumed { .. } => Ok(()),
            ToApp::PagePrompt { prompt } => {
                self.page_prompts.push(prompt);
                Ok(())
            }
            ToApp::FormEdit { form, field, text } => {
                self.form_edit(form, &field, text);
                Ok(())
            }
            ToApp::FormSubmit { form } => self.form_submit(form, ran),
            ToApp::FormCancel { form } => {
                self.form_cancel(form);
                Ok(())
            }
            told @ (ToApp::Back
            | ToApp::Undo
            | ToApp::Redo
            | ToApp::Focus { .. }
            | ToApp::Composing(_)
            | ToApp::Said(_)
            | ToApp::Held(_)
            | ToApp::Pressed(_)
            | ToApp::SaveAgain
            | ToApp::Space { .. }
            | ToApp::Serving { .. }
            | ToApp::Desktop { .. }
            | ToApp::AddEmoji { .. }
            | ToApp::RemoveEmoji { .. }) => {
                self.window_told(told);
                Ok(())
            }
            ToApp::Invoke {
                address,
                argument,
                by,
            } => {
                self.choose(address, argument, by);
                Ok(())
            }
        }
    }

    /// The press `at` ran: what it made was sent before, or is sent by the frame that followed
    /// it. The window hears how many presses ran in order, so what a person typed after a
    /// press never goes to one still to run: [`Self::show_ran`] tells it, once the keyboard went
    /// to what the presses made, and a press taken outside the frame that shows them tells it
    /// at once.
    pub fn press_ran(&mut self, at: u64) {
        if at != self.ran.saturating_add(1) {
            if at > self.ran {
                self.ran_ahead.insert(at);
            }
            return;
        }
        self.ran = at;
        while self.ran_ahead.remove(&self.ran.saturating_add(1)) {
            self.ran = self.ran.saturating_add(1);
        }
    }

    /// Show what the presses the host ran this frame made ([`Self::press_ran`]) once they are
    /// in the document: what they opened, drawn, and the window told they ran, in the frame that
    /// ran them rather than the next, so the window takes all of it in one frame and what the
    /// person typed after a press goes to what it opened.
    pub fn show_ran(&mut self) {
        self.take_open_requests();
        self.poll_views();
        // What the presses that ran now added takes the keyboard; what anything else added
        // since leaves it where it is.
        let added = self.store.take_inserted();
        if self.ran != self.fired_told {
            self.focus_made(&added);
        }
        self.tell_took();
        self.flush();
    }

    /// Whether presses ran that the window was not told of yet ([`Self::show_ran`] tells it).
    #[must_use]
    pub fn presses_untold(&self) -> bool {
        self.ran != self.fired_told
    }

    /// Tell the window how many of its presses ran, when that changed: what they opened was
    /// sent before.
    fn tell_took(&mut self) {
        if self.ran != self.fired_told {
            self.fired_told = self.ran;
            self.out.push(ToUi::Took { fired: self.ran });
        }
    }

    /// Show the resource `resource` a component was activated for, in front of the window. The
    /// window numbers no press for it, as it numbers none for a reference it opens.
    fn show_now(&mut self, resource: &tilo_render_protocol::patch::ResourceRef) {
        let Some(mut target) = wire::runtime_resource(resource) else {
            return;
        };
        if target.ty.is_empty()
            && let Some(host) = self.host()
            && let Ok(ty) = tilolang_runtime::Store::type_of(host.store(), &target)
        {
            target.ty = ty;
        }
        // The Show of an open at a place takes the window to that place.
        match self.announced.take().filter(|(shown, _)| shown == resource) {
            Some((_, view)) => {
                self.open_detail(&target, Some(&view), Some(ui::Front::Input), 0);
                let asked = self.view_events(0);
                self.follow_events(asked);
                self.commit_planned();
            }
            None => self.show_in_window(&target, Some(ui::Front::Input), 0),
        }
    }

    /// Render the rows `range` of the list `list` of the view of `level` for the window, and the
    /// document of the row `open` — the row open into its item where it stands, which
    /// the window shows and no other row does.
    fn request_rows(
        &mut self,
        level: Level,
        list: &str,
        range: std::ops::Range<usize>,
        held: (Option<&str>, Option<&str>),
        store: Option<u64>,
    ) {
        let Some(host) = self.host() else {
            return;
        };
        let names = Rc::clone(&self.names);
        let Some(view) = self.level_mut(level) else {
            return;
        };
        let handle = Rc::clone(&view.view);
        // What the window holds of a list from its top is what it shows of it: the list shown
        // again at its key is sent as many rows.
        if range.start == 0 && !range.is_empty() {
            if view.holds.len() >= HOLDS_KEPT && !view.holds.contains_key(list) {
                view.holds.clear();
            }
            view.holds.insert(list.to_owned(), range.end);
        }
        let Some(rows) = view.lists.get_mut(list) else {
            return;
        };
        let requested = {
            let _phase = tilo_resource::profiling::Phase::start("instance.rows.request");
            rows.request(range, held, store)
        };
        let message = {
            let _phase = tilo_resource::profiling::Phase::start("instance.rows.message");
            rows_message(&host, &*names, &handle, level, list, requested)
        };
        self.out.push(message);
        // The rows rendered can hold lists of their own, and those scrolled away took theirs.
        let _phase = tilo_resource::profiling::Phase::start("instance.rows.track");
        self.track_lists(level);
        self.tell_spaces(level);
        self.send_bound(level);
    }

    /// Fire the event `name` of the node `key` of the view of `level`, carrying `value`, as one
    /// part of the person's act `gesture` (`None` for an event that is an act of its own); `ran`
    /// takes the action it applied, what that returned and what it was run on, when it ran one.
    fn fire(
        &mut self,
        level: Level,
        key: &str,
        name: &str,
        value: Option<&ui::Value>,
        gesture: Option<&str>,
        ran: &mut Option<Ran>,
    ) -> Result<(), Words> {
        // Counted whatever comes of it: the window waits for every press it sent.
        self.fired = self.fired.saturating_add(1);
        let Some(view) = self.view(level) else {
            return Ok(());
        };
        // A window can queue a deadline before it receives the patch removing
        // the timer (for example, submitting an address ends its debounce).
        // Acknowledge that tick, but still report failures on live controls.
        if name == "tick" && view.borrow().find(key).is_none() {
            return Ok(());
        }
        let value = value.and_then(wire::runtime_value);
        // What a drag from another view carried reaches this view by its published address and
        // nothing more (a chip dropped on a composer, a place's handle dropped on the canvas):
        // its type is read here, from the document this workspace holds or the reading its app
        // published, so the action the drop runs takes the resource it names. An address
        // neither knows yet keeps what it arrived as, and an action taking it as any resource
        // (`host.Resource`) still runs.
        let value = value.map(|value| self.resolved(value));
        let wanting = view
            .borrow()
            .wanting_arguments(key, name, value.as_ref())
            .map_err(|error| Words::Plain(error.to_string()))?;
        if let Some(aref) = wanting
            && self.open_form(level, key, Rc::clone(&view), aref)
        {
            return Ok(());
        }
        let action = view.borrow().event_action(key, name);
        let held = tilolang_runtime::Held {
            shift: self.held.shift,
            command: self.held.command,
            alt: self.held.alt,
        };
        // A check the project's host approved runs only for an invocation the workspace
        // dispatched, which its invoker can follow and stop: a press of it goes through the
        // dispatch, as the palette's does, rather than running here.
        let fired_action = view
            .borrow()
            .fired_action(key, name, value.as_ref(), held)
            .ok()
            .flatten();
        if let Some((address, argument)) = fired_action
            .as_ref()
            .and_then(|aref| self.dispatched_check(aref))
        {
            let call = self.asked.window.clone();
            let chosen = Chosen {
                fired: self.fired,
                address,
                argument: Some(argument),
                // The press the window said this control's event came with.
                by: tilo_actions::remote::press_points::take_for_call()
                    .map_or(InvokedBy::Unproven, InvokedBy::Pressed),
            };
            self.asked.chosen.push_back((chosen, call));
            return Ok(());
        }
        if fired_action
            .as_ref()
            .is_some_and(|aref| self.handed_elsewhere(aref))
        {
            return Ok(());
        }
        // What the action is run on is read before it runs: a destructive one takes it away.
        let target = self
            .host()
            .zip(action.as_ref())
            .and_then(|(host, action)| target_title(&host, action));
        // The press runs as a call of its own, which its writes and the calls it makes continue.
        let press = self.host().and_then(|host| {
            // An event that chains more than one action (`add(d).then(set(open, false))`) runs
            // them as one act of the person's: the call is the chained action's, so what that
            // action starts answers it and its writes are the person's step.
            // The press is given what the person typed up to it: the action with the view's
            // state read now, as it runs, not the slot it names (a view state is no argument).
            let aref = fired_action.as_ref().or(action.as_ref())?;
            press::begin(self.press_calls.as_deref(), &host, &self.app, aref.acting())
        });
        // The dispatch is told of the call before the action runs: a job the action starts names
        // a call the device already has, rather than one still on its way there.
        if let (Some(calls), Some((invocation, address, argument))) = (&self.press_calls, &press) {
            calls.announce(*invocation, address, argument);
        }
        // What the press adds, as it runs here or once the dispatch hands it back, is told from
        // what was added before it.
        let _ = self.store.take_inserted();
        let fired = view
            .borrow()
            .fire_held(key, name, value.as_ref(), gesture, held);
        if self.store.refused() {
            self.retry_destination = fired_action.map(Destination::Action);
        }
        self.pressed_ran(press, &fired);
        match fired {
            Ok(InvokeOutcome::Done(result)) => {
                *ran = action.map(|aref| Ran {
                    aref,
                    editing_made: entry_edits_result(&view, key, name, &result),
                    result,
                    target,
                });
                Ok(())
            }
            // It waits on a call it made through the dispatch, or on a person's yes to one: the
            // record it waits in is drawn by the shell's one asking view, and the answer runs it.
            // What it wrote before it waits stands on screen while it waits — the sheet a step's
            // pick closes — so the views hear those fields now; one that fails takes the writes
            // back and tells them again.
            Ok(InvokeOutcome::Waits { run, call }) => {
                self.waiting_calls.insert(call, run);
                self.store.tell_written();
                self.moved = true;
                Ok(())
            }
            Ok(InvokeOutcome::WaitsJob { .. } | InvokeOutcome::Asked(_)) => {
                self.store.tell_written();
                self.moved = true;
                Ok(())
            }
            Ok(InvokeOutcome::Denied) => Err(Words::phrase("tilolang-ask-denied")),
            Err(crate::runtime::RuntimeError::NobodyToAsk) => {
                Err(Words::phrase("tilolang-ask-nobody"))
            }
            Err(error) => Err(Self::refusal(&error, &|bytes, units| {
                self.platform
                    .quantity(crate::runtime::Quantity::Size { bytes, units })
            })),
        }
    }

    /// The address and the arguments a press of `aref` asks for when it runs a check the
    /// project's host approved (`uses check`): the app's `run-approved-check` on the resource it
    /// runs on, with the check's id. `None` for any other action, which runs here.
    fn dispatched_check(
        &self,
        aref: &crate::runtime::ActionRef,
    ) -> Option<(ActionAddress, String)> {
        let host = self.host()?;
        let app = host.find_in_packages(|package| {
            package
                .meta
                .actions
                .iter()
                .find(|action| action.id == aref.action)
                .filter(|action| crate::meta::runs_approved_check(action))
                .map(|_| package.meta.app.clone())
        })?;
        let (Some(Value::Ref(target)), Some(Value::Text(check_id))) =
            (aref.args.first(), aref.args.get(1))
        else {
            return None;
        };
        let address = ActionAddress::new(
            crate::naming::resource_id(&app, &target.target.id_string()),
            tilo_action_services::approved_checks::ACTION_ID,
        );
        let argument = format!(
            "{}{}",
            tilo_actions::ARGUMENTS_JSON_PREFIX,
            serde_json::json!({ "check_id": check_id })
        );
        Some((address, argument))
    }

    /// The press `press` began ran, as far as it runs now, to `outcome`: kept for the host.
    fn pressed_ran(
        &mut self,
        press: Option<(
            tilo_actions::InvocationId,
            ActionAddress,
            tilo_actions::remote::InvokeArgument,
        )>,
        outcome: &Result<InvokeOutcome, crate::runtime::RuntimeError>,
    ) {
        let Some((invocation, address, argument)) = press else {
            return;
        };
        if let Some(calls) = &self.press_calls {
            calls.end();
        }
        self.pressed.push(Pressed {
            invocation,
            address,
            argument,
            outcome: PressOutcome::of(outcome),
        });
    }

    /// `value` with every reference in it naming its type: a resource a drag from another view
    /// carried reached this one by its published address, and its type is read from the
    /// workspace's document, else from the reading its app published ([`Runtime::resolve_ref`]).
    /// A resource that already names its type, and a value that holds none, is returned as it
    /// is.
    fn resolved(&self, value: Value) -> Value {
        let Some(host) = self.host() else {
            return value;
        };
        let resolve = |target: &ResourceRef| -> Option<ResourceRef> {
            let Some((_, path)) = crate::publish::split_published(&target.doc) else {
                return host.runtime().resolve_ref(target);
            };
            // A local id can also occur under another publisher. Only use a
            // typed reading if it names the address the sender actually gave.
            let known = ResourceRef::parse_id(path, "")
                .and_then(|local| host.runtime().resolve_ref(&local))
                .filter(|item| {
                    item.id_string() == target.doc
                        || published_of(&host, item).is_some_and(|(_, id)| id == target.doc)
                });
            Some(known.unwrap_or_else(|| ResourceRef::published(&target.doc)))
        };
        resolved_value(value, &resolve)
    }

    /// Show the form of `aref`, which the control `key` of the view of `level` ran and which
    /// still needs arguments, instead of running it. Whether it has one: what it needs is
    /// what a form can ask for.
    fn open_form(
        &mut self,
        level: Level,
        key: &str,
        view: Rc<RefCell<ViewInstance>>,
        aref: ActionRef,
    ) -> bool {
        let Some(host) = self.host() else {
            return false;
        };
        let Some(meta) = host
            .packages()
            .into_iter()
            .find(|package| {
                package
                    .meta
                    .actions
                    .iter()
                    .any(|action| action.id == aref.action)
            })
            .map(|package| package.meta.clone())
        else {
            return false;
        };
        self.open_form_with(Some((level, key.to_owned())), view, aref, meta)
    }

    /// Show the form of `aref`, an action of `meta` waiting for arguments a form asks for,
    /// where `from` names the control that ran it, or on its own.
    fn open_form_with(
        &mut self,
        from: Option<(Level, String)>,
        view: Rc<RefCell<ViewInstance>>,
        aref: ActionRef,
        meta: Meta,
    ) -> bool {
        let Some(host) = self.host() else {
            return false;
        };
        let Some(pending) =
            form::Pending::new(self.forms.saturating_add(1), from, view, aref, meta)
        else {
            return false;
        };
        self.forms = pending.id;
        self.out.push(ToUi::Form(Some(Box::new(
            pending.shown(&host, &*self.names),
        ))));
        self.form = Some(pending);
        true
    }

    /// The window's own bar, its palette and anyone else took the action at `address` of this
    /// window, with `argument`, as the call `by` says it is: the host runs it as that call, so it
    /// holds the address and the argument until its next frame. A command that still needs
    /// arguments opens its form first, the one way every action asks for what it was not given.
    fn choose(&mut self, address: ActionAddress, argument: Option<String>, by: InvokedBy) {
        let fired = self.fired.saturating_add(1);
        self.fired = fired;
        if argument.is_none() && self.open_chosen_form(&address) {
            // The press ran: it opened the form. The window waits for every press it sent, so it
            // is told this one ran now, and what the form's answer runs is a press of its own.
            self.press_ran(fired);
            self.tell_took();
            return;
        }
        let call = self.asked.window.clone();
        // The window said which press this call is, by the one rule every call takes its press
        // by: no later call the app makes takes that press again.
        if let InvokedBy::Pressed(serial) = by {
            let _ = tilo_actions::remote::press_points::take(serial);
        }
        let chosen = Chosen {
            fired,
            address,
            argument,
            by,
        };
        self.asked.chosen.push_back((chosen, call));
    }

    /// Show the form of the action `address` names, which the window's bar or the palette ran,
    /// when it still needs arguments a form asks for: the action as the document it is bound to
    /// gives it. Whether it opened one.
    fn open_chosen_form(&mut self, address: &ActionAddress) -> bool {
        let Some(host) = self.host() else {
            return false;
        };
        let Some(action) = host.published_action(&address.resource, &address.action) else {
            return false;
        };
        let Some(meta) = host
            .packages()
            .into_iter()
            .find(|package| {
                crate::publish::app_of(&address.resource) == Some(package.meta.app.as_str())
            })
            .map(|package| package.meta.clone())
        else {
            return false;
        };
        // What the address names the action of, when the action's first parameter is its
        // target: the resource the descriptor was published on.
        let mut args = Vec::new();
        if let Some(target) = meta.target_of(&action.params) {
            // The address names the resource as the API publishes it (`tl:<app>:<id>`); the
            // runtime holds it by its id.
            let id = address
                .resource
                .strip_prefix(&crate::naming::resource_id(&meta.app, ""))
                .unwrap_or(&address.resource);
            let Some(target) = ResourceRef::parse_id(id, target.id.clone()) else {
                return false;
            };
            args.push(Value::resource(&target));
        }
        // What is still to ask is what the action has no default for, as the label's "…" and
        // every form read it: when the address's target leaves nothing, the action runs as it
        // is, as a control that runs it runs it.
        if action.unbound(args.len()).next().is_none() {
            return false;
        }
        let Some(view) = self.view(Level::Root) else {
            return false;
        };
        let aref = ActionRef {
            action: action.id,
            args,
            author: None,
            from: None,
        };
        self.open_form_with(None, Rc::clone(&view), aref, meta)
    }

    /// The person cancelled the form `id`: closed, when it is the one open.
    fn form_cancel(&mut self, id: u64) {
        if self.form.as_ref().is_some_and(|open| open.id == id) {
            self.form = None;
            self.out.push(ToUi::Form(None));
        }
    }

    /// The field `field` of the form `id` now holds `text`: kept, and the form shown as it
    /// reads now.
    fn form_edit(&mut self, id: u64, field: &str, text: String) {
        let Some(host) = self.host() else {
            return;
        };
        let Some(pending) = self.form.as_mut().filter(|open| open.id == id) else {
            return;
        };
        pending.edit(field, text);
        self.out.push(ToUi::Form(Some(Box::new(
            pending.shown(&host, &*self.names),
        ))));
    }

    /// The form `id` was submitted: run its action with what it holds, once. A refusal shows in
    /// the form, which stays open.
    fn form_submit(&mut self, id: u64, ran: &mut Option<Ran>) -> Result<(), Words> {
        let Some(host) = self.host() else {
            return Ok(());
        };
        let Some(pending) = self.form.as_mut().filter(|open| open.id == id) else {
            return Ok(());
        };
        let aref = match pending.completed(&host) {
            Ok(aref) => aref,
            Err((_, why)) => {
                pending.error = Some(why);
                self.out.push(ToUi::Form(Some(Box::new(
                    pending.shown(&host, &*self.names),
                ))));
                return Ok(());
            }
        };
        // A check the project's host approved goes through the dispatch, as a press of it does.
        if let Some((address, argument)) = self.dispatched_check(&aref) {
            if let Some(pending) = self.form.take() {
                pending.forget();
            }
            self.out.push(ToUi::Form(None));
            let call = self.asked.window.clone();
            let chosen = Chosen {
                fired: self.fired,
                address,
                argument: Some(argument),
                // The press the window said this control's event came with.
                by: tilo_actions::remote::press_points::take_for_call()
                    .map_or(InvokedBy::Unproven, InvokedBy::Pressed),
            };
            self.asked.chosen.push_back((chosen, call));
            return Ok(());
        }
        if self.handed_elsewhere(&aref) {
            if let Some(pending) = self.form.take() {
                pending.forget();
            }
            self.out.push(ToUi::Form(None));
            return Ok(());
        }
        let Some(pending) = self.form.as_mut().filter(|open| open.id == id) else {
            return Ok(());
        };
        let target = target_title(&host, &aref);
        let press = press::begin(self.press_calls.as_deref(), &host, &self.app, &aref);
        let outcome = pending.view.borrow().invoke(&aref);
        if self.store.refused() {
            self.retry_destination = Some(Destination::Action(aref.clone()));
        }
        if let Some((invocation, address, argument)) = press {
            if let Some(calls) = &self.press_calls {
                calls.end();
            }
            self.pressed.push(Pressed {
                invocation,
                address,
                argument,
                outcome: PressOutcome::of(&outcome),
            });
        }
        match outcome {
            Ok(InvokeOutcome::Done(result)) => {
                pending.forget();
                self.form = None;
                self.out.push(ToUi::Form(None));
                *ran = Some(Ran {
                    aref,
                    result,
                    target,
                    editing_made: false,
                });
                Ok(())
            }
            // It waits on a call it made through the dispatch, or on a person's yes to one: the
            // record it waits in is drawn by the shell's one asking view, and the answer runs it.
            Ok(InvokeOutcome::Waits { run, call }) => {
                self.waiting_calls.insert(call, run);
                pending.forget();
                self.form = None;
                self.out.push(ToUi::Form(None));
                self.store.tell_written();
                self.moved = true;
                Ok(())
            }
            Ok(InvokeOutcome::WaitsJob { .. } | InvokeOutcome::Asked(_)) => {
                pending.forget();
                self.form = None;
                self.out.push(ToUi::Form(None));
                Ok(())
            }
            Ok(InvokeOutcome::Denied) => Err(Words::phrase("tilolang-ask-denied")),
            Err(error) => {
                pending.error = Some(refusal(&error));
                self.out.push(ToUi::Form(Some(Box::new(
                    pending.shown(&host, &*self.names),
                ))));
                Ok(())
            }
        }
    }

    /// What the person typed or toggled in a bound control, applied to the resource they did it
    /// in.
    fn edit_event(&mut self, message: ToApp) -> Result<(), Words> {
        match message {
            ToApp::Toggle {
                level,
                target,
                key,
                checked,
            } => self.edit(level, &target, &key, Value::Bool(checked), None, None),
            ToApp::Splice {
                level,
                target,
                key,
                seq,
                at,
                delete,
                insert,
                shown,
                taken_at,
            } => self.splice(
                level,
                &target,
                &key,
                seq,
                (at, delete),
                &insert,
                &shown,
                taken_at,
            ),
            ToApp::Edit {
                level,
                target,
                key,
                text,
                taken_at,
            } => self.edit(level, &target, &key, Value::Text(text), None, taken_at),
            ToApp::EditRich {
                level,
                target,
                key,
                edits,
                gesture,
                taken_at,
            } => self.edit_rich(level, &target, &key, edits, gesture.as_deref(), taken_at),
            // Made whole as it arrived ([`Self::event`]).
            ToApp::SpliceRich { .. } => Err(Words::Plain(
                "a rich-text splice reached the instance unresolved".to_owned(),
            )),
            _ => Ok(()),
        }
    }

    /// Where an edit the window made in the control `key` of the view of `level` showing
    /// `target` applies.
    fn edited(&self, level: Level, target: &ui::ResourceRef, key: &str) -> Result<Place, Words> {
        if let Some(shown) = self.level(level) {
            // The level's own view, showing the item the edit was made in: its own page and the
            // rows of its list, which the window names by the level's resource, or the item a
            // control the view draws names. A control the view draws for another item than the
            // one the window named is not this edit's: what the window named is the item the
            // typing was made in, whatever the view shows by the time it arrives. A control of
            // the view's own state is the view's wherever it draws it.
            let here = {
                let view = shown.view.borrow();
                wire::resource(&shown.target) == *target
                    || view.bound_state(key)
                    || view
                        .bound_field_target(key)
                        .is_some_and(|bound| wire::resource(&bound) == *target)
            };
            if here {
                return Ok(Place::Here(Rc::clone(&shown.view)));
            }
            // The window draws its page beside its list for the item it shows: the edit is the
            // item's, and the page shows it again once the edit landed.
            if let Some(before) = &shown.in_place
                && wire::resource(before) != *target
            {
                return Ok(Place::Beside {
                    view: Rc::clone(&shown.view),
                    before: before.clone(),
                });
            }
            if shown.in_place.is_some() {
                return Ok(Place::Here(Rc::clone(&shown.view)));
            }
        }
        let open_failed = || Words::phrase("tilolang-open-failed");
        let host = self.host().ok_or_else(open_failed)?;
        let resource = wire::runtime_resource(target).ok_or_else(open_failed)?;
        let view = host.open_resource(&resource, None).map_err(|error| {
            tracing::warn!(%error, "the resource an edit was made in did not open");
            open_failed()
        })?;
        Ok(Place::Fresh(Rc::new(RefCell::new(view))))
    }

    /// Apply a splice of the bound text control `key` of the view of `target` in `level`:
    /// `delete` bytes at `at` replaced by `insert`, against `before`, the text the control
    /// showed. It is laid over the text the field holds for `target` now, which the view need
    /// not be showing when it arrives, and which another member's words may have changed since
    /// the control showed it: theirs stay, and the typing lands where it was typed.
    #[allow(
        clippy::too_many_arguments,
        reason = "one splice as the window sent it: where it is, what it replaces, and when it \
                  was taken"
    )]
    fn splice(
        &mut self,
        level: Level,
        target: &ui::ResourceRef,
        key: &str,
        seq: u64,
        (at, delete): (u32, u32),
        insert: &str,
        before: &str,
        typed_at: Option<u64>,
    ) -> Result<(), Words> {
        let place = self.edited(level, target, key)?;
        let typed = spliced(before, at as usize, delete as usize, insert);
        let pending = self.continue_draft(level, key)?;
        let mut restated = false;
        let base = match pending.map(|draft| &draft.event) {
            None => std::borrow::Cow::Borrowed(before),
            Some(LocalEdit::Text {
                base,
                visible,
                seq: last,
                ..
            }) if (self.retrying && seq == *last && typed == *visible)
                || (!self.retrying && last.checked_add(1) == Some(seq) && before == visible) =>
            {
                std::borrow::Cow::Owned(base.clone())
            }
            // A direct client can still show the saved base. Accept only a new
            // gesture spelling the complete intent, never replay the old act.
            Some(LocalEdit::Text {
                base,
                visible,
                seq: last,
                unread: Some(read),
            }) if !self.retrying
                && last.checked_add(1) == Some(seq)
                && before == base
                && typed == *visible
                && read.fresh(&self.store) =>
            {
                restated = true;
                std::borrow::Cow::Owned(base.clone())
            }
            _ => return Err(Words::phrase("tilolang-retry-stale")),
        };
        let continuing = pending.is_some();
        let mut unread = None;
        let outcome = (|| {
            // A missing base is not an empty field. Retain the draft even if
            // the read itself fails, without manufacturing a retryable write.
            let current = wire::runtime_resource(target)
                .and_then(|at| place.view().borrow().text_shown(key, &at))
                .ok_or_else(|| {
                    if !continuing && !self.retrying {
                        unread = Some(Unread {
                            call: self.store.serving(),
                        });
                    }
                    Words::phrase("close-save-failed")
                })?;
            if restated && current != before {
                return Err(Words::phrase("tilolang-retry-stale"));
            }
            if continuing
                && (!independent(&base, &current, before) || !independent(&base, &current, &typed))
            {
                return Err(Words::phrase("tilolang-retry-stale"));
            }
            let text = tilo_actions::merged(&base, &current, &typed);
            self.edit_at(
                level,
                target,
                place,
                key,
                &Edited::Value(Value::Text(text), Some(seq)),
                None,
                typed_at,
            )
        })();
        if outcome.is_err() {
            self.keep_draft(
                level,
                key,
                LocalEdit::Text {
                    base: base.into_owned(),
                    visible: typed,
                    seq,
                    unread,
                },
            );
        }
        outcome
    }

    /// Apply an edit of the bound control `key` of the view of `target` in `level`.
    fn edit(
        &mut self,
        level: Level,
        target: &ui::ResourceRef,
        key: &str,
        value: Value,
        gesture: Option<&str>,
        typed_at: Option<u64>,
    ) -> Result<(), Words> {
        let place = self.edited(level, target, key)?;
        self.edit_at(
            level,
            target,
            place,
            key,
            &Edited::Value(value, None),
            gesture,
            typed_at,
        )
    }

    /// Apply a rich-text gesture of the bound control `key` of the view of `target` in `level`:
    /// the value it was shown and the value it made, which the runtime splices into the field.
    fn edit_rich(
        &mut self,
        level: Level,
        target: &ui::ResourceRef,
        key: &str,
        edits: tilo_render_protocol::patch::rich::RichEdits,
        gesture: Option<&str>,
        typed_at: Option<u64>,
    ) -> Result<(), Words> {
        let place = self.edited(level, target, key)?;
        let mut edits = edits;
        let taking = self.taking;
        if let Some(draft) = self.continue_draft(level, key)? {
            let LocalEdit::Rich(previous) = &draft.event else {
                return Err(Words::phrase("tilolang-retry-stale"));
            };
            if (previous.record, previous.accepted) != (edits.record, edits.accepted)
                || if self.retrying {
                    edits.now != previous.now
                } else {
                    edits.base != previous.now
                }
            {
                return Err(Words::phrase("tilolang-retry-stale"));
            }
            edits.base = previous.base.clone();
            let check = match place.view().borrow().bound_value(key) {
                Some(Value::Rich(current)) => {
                    let current = tilolang_runtime::rich::wire_of(&current);
                    (independent_rich(previous, &current) && independent_rich(&edits, &current))
                        .then_some(())
                        .ok_or_else(|| Words::phrase("tilolang-retry-stale"))
                }
                _ => Err(Words::phrase("close-save-failed")),
            };
            self.taking = if self.retrying {
                draft.gestures
            } else {
                draft.gestures.saturating_add(taking)
            };
            if let Err(reason) = check {
                self.keep_draft(level, key, LocalEdit::Rich(edits));
                self.taking = taking;
                return Err(reason);
            }
        }
        let edited = Edited::Rich(edits);
        let outcome = self.edit_at(level, target, place, key, &edited, gesture, typed_at);
        if outcome.is_err()
            && let Edited::Rich(edits) = edited
        {
            self.keep_draft(level, key, LocalEdit::Rich(edits));
        }
        self.taking = taking;
        outcome
    }

    /// Apply the edit of the bound control `key` made in the view of `target` in `level`, where
    /// the window's page draws `target` or another item: the page shows the item while the edit
    /// lands, and the window shows again the item it showed, with what the edit made.
    fn edit_at(
        &mut self,
        level: Level,
        target: &ui::ResourceRef,
        place: Place,
        key: &str,
        edited: &Edited,
        gesture: Option<&str>,
        typed_at: Option<u64>,
    ) -> Result<(), Words> {
        let shown = place.shown();
        let beside = match &place {
            Place::Beside { before, .. } => Some(before.clone()),
            _ => None,
        };
        if beside.is_some()
            && let Some(item) = wire::runtime_resource(target)
        {
            let view = place.view();
            if let Err(error) = view.borrow().show(&item) {
                tracing::warn!(%error, "the item an edit was made in did not show");
                return Err(Words::phrase("tilolang-open-failed"));
            }
            // Drawn, so the fields are the item's own: what the edit names is in its page.
            if let Err(error) = view.borrow_mut().poll_patches() {
                tracing::warn!(%error, "the view an edit was made in did not run");
                return Err(Words::phrase("tilolang-open-failed"));
            }
            let view = place.into_view();
            let outcome = Self::edit_view(
                &view.borrow(),
                key,
                edited,
                gesture,
                typed_at,
                &*self.platform,
            );
            if let Some(before) = beside
                && let Err(error) = view.borrow().show(&before)
            {
                tracing::warn!(%error, "the item the window showed did not show again");
            }
            // The page is what the window showed, drawn again whole: the frame that takes the
            // item it showed and the one it showed the edit in is one.
            if let Some(shown) = self.level_mut(level) {
                shown.sent = None;
                shown.bound.clear();
            }
            outcome?;
            self.record_bound_edit(&view.borrow(), key, edited);
            self.acknowledge_edit(level, key, edited);
            self.send_open(level, None);
            // The edit's own write told the store, and its watchers, which document it
            // changed: the next frame reads again what the host publishes of it (a note's
            // label, while its title has none, is what its body says). Nothing else of the
            // workspace moved, so no other document's tree is rebuilt for a key.
            self.moved = true;
            return Ok(());
        }
        let view = place.into_view();
        Self::edit_view(
            &view.borrow(),
            key,
            edited,
            gesture,
            typed_at,
            &*self.platform,
        )?;
        self.record_bound_edit(&view.borrow(), key, edited);
        if shown {
            self.acknowledge_edit(level, key, edited);
            self.shown_by_window(level, key);
        }
        // Every edit is a write of the store, and its watch named the document: what the
        // window shows of that record — a head's "unsaved", a list's line — reads it again on
        // the next frame, and no other document's tree is rebuilt for it.
        self.moved = true;
        Ok(())
    }

    /// Count an edit only once it applied, before returning its value. Sending the previous
    /// sequence with the new value makes the window discard it as stale, even when this was
    /// the last keystroke and the editor won't send the same value again.
    fn acknowledge_edit(&mut self, level: Level, key: &str, edited: &Edited) {
        let taking = self.taking;
        let Some(held) = self.level_mut(level) else {
            return;
        };
        if matches!(edited, Edited::Rich(_) | Edited::Value(_, Some(_))) {
            held.drafts.remove(key);
        }
        match edited {
            Edited::Value(_, Some(seq)) => {
                let acked = held.acked.entry(key.to_owned()).or_default();
                *acked = (*acked).max(*seq);
            }
            Edited::Rich(_) => {
                let acked = held.acked.entry(key.to_owned()).or_default();
                *acked = acked.saturating_add(taking);
            }
            Edited::Value(_, None) => {}
        }
    }

    fn record_bound_edit(&mut self, view: &ViewInstance, key: &str, edited: &Edited) {
        let Some(calls) = self.press_calls.as_ref() else {
            return;
        };
        let Some((at, field)) = view.bound_field_binding(key) else {
            return;
        };
        let (verb, value_json) = match edited {
            Edited::Value(Value::Text(text), _) => (
                crate::action::EDIT_TEXT_ACTION,
                serde_json::Value::String(
                    view.direct_edit_case_name(&at, &field, text)
                        .unwrap_or_else(|| text.clone()),
                ),
            ),
            Edited::Value(Value::Bool(flag), _) => (
                crate::action::EDIT_FLAG_ACTION,
                serde_json::Value::Bool(*flag),
            ),
            _ => return,
        };
        let address =
            ActionAddress::new(crate::naming::resource_id(&self.app, &at.id_string()), verb);
        let Some(invocation) = calls.begin(&address, None) else {
            return;
        };
        let mut map = serde_json::Map::new();
        map.insert("field".to_owned(), serde_json::Value::String(field));
        map.insert("value".to_owned(), value_json);
        let argument = tilo_actions::remote::InvokeArgument::Json(map);
        calls.announce(invocation, &address, &argument);
        calls.end();
        self.pressed.push(Pressed {
            invocation,
            address,
            argument,
            outcome: PressOutcome::of(&Ok(InvokeOutcome::Done(Value::Unit))),
        });
    }

    fn edit_view(
        view: &ViewInstance,
        key: &str,
        edited: &Edited,
        gesture: Option<&str>,
        typed_at: Option<u64>,
        platform: &dyn Platform,
    ) -> Result<(), Words> {
        let outcome = match edited {
            Edited::Rich(edits) => view.edit_rich_in(key, edits, gesture, typed_at),
            Edited::Value(value, _) => Self::edit_value(view, key, value, gesture, typed_at),
        };
        match outcome {
            Ok(EditOutcome::Applied) => Ok(()),
            Ok(EditOutcome::NeedsApproval) => Err(Words::phrase("tilolang-ask-needs-approval")),
            Ok(EditOutcome::Denied) => Err(Words::phrase("tilolang-ask-denied")),
            Err(error) => Err(Self::refusal(&error, &|bytes, units| {
                platform.quantity(crate::runtime::Quantity::Size { bytes, units })
            })),
        }
    }

    fn edit_value(
        view: &ViewInstance,
        key: &str,
        value: &Value,
        gesture: Option<&str>,
        typed_at: Option<u64>,
    ) -> Result<EditOutcome, tilolang_runtime::RuntimeError> {
        let value = match (value, view.bound_value(key)) {
            (Value::Text(text), Some(Value::Int(_))) => {
                Value::Int(text.trim().parse().map_err(|_| {
                    tilolang_runtime::RuntimeError::BadArgs(format!("`{text}` is no whole number"))
                })?)
            }
            (Value::Text(text), Some(Value::Float(_))) => {
                Value::Float(text.trim().parse().map_err(|_| {
                    tilolang_runtime::RuntimeError::BadArgs(format!("`{text}` is no number"))
                })?)
            }
            _ => value.clone(),
        };
        view.edit_in(key, &value, gesture, typed_at)
    }

    /// What the window says about an edit that did not apply: the reason in the person's own
    /// words when the app declined for one they can act on, else the fault as it is.
    fn refusal(
        error: &tilolang_runtime::RuntimeError,
        size: &dyn Fn(u64, tilo_formats::Units) -> String,
    ) -> Words {
        if let tilolang_runtime::RuntimeError::Store(
            tilolang_runtime::store::StoreError::Declined(reason),
        ) = error
        {
            let (id, args) = reason.words(|bytes| size(bytes, tilo_formats::Units::Mebibytes));
            return Words::Phrase { id, args };
        }
        Words::Plain(error.to_string())
    }

    /// What follows an action a person ran from a control: a destructive one offers Undo,
    /// naming what it was run on; what a primary one made is shown.
    fn after_action(&mut self, ran: Ran, press: u64) {
        let Ran {
            aref,
            result,
            target,
            editing_made,
        } = ran;
        let Some(host) = self.host() else {
            return;
        };
        // The action the control ran, when its app declares it: the platform's own (`file.choose`,
        // which runs the action a file fills and answers what that made) is nobody's and reads as
        // an action with no role.
        let action = host.find_in_packages(|package| {
            package
                .meta
                .actions
                .iter()
                .find(|action| action.id == aref.action)
                .cloned()
        });
        let role = action.as_ref().and_then(|action| action.role.as_deref());
        match (role, &action) {
            (Some("destructive"), Some(action)) => {
                let label = crate::runtime::platform::label_of(action);
                let words = match target {
                    Some(title) => Words::Phrase {
                        id: "tilolang-did".to_owned(),
                        args: vec![("action".to_owned(), label), ("title".to_owned(), title)],
                    },
                    None => Words::Plain(label),
                };
                // A destructive action is undone rather than confirmed.
                self.say(ToUi::Notice {
                    words,
                    kind: ui::NoticeKind::Info,
                    undo: true,
                });
            }
            (Some("primary"), _) => {
                // What a primary action made opens beside the list, as the person asked for it.
                for made in made_resources(&result) {
                    self.pressed_opens.push((press, made.id_string()));
                }
            }
            _ => {}
        }
        // What any other action a person ran from a control made shows where the window shows
        // what it made, as a search hit of it does: a page imported into the notebook stands
        // beside its tree. The app's own view decides; one with no place for it leaves the
        // window as it was.
        // Showing a record the entry is already editing would replace
        // the parent and put the next character in a different control.
        if role != Some("primary") && !editing_made {
            for made in made_resources(&result) {
                self.pressed_shows.push((press, made.id_string()));
            }
        }
    }

    /// The keyboard goes to the first text field the window now draws of what the person's press
    /// added: a mailbox added to a card takes the address typed next, rather than the field the
    /// keyboard was in before. What the window draws no field of leaves the keyboard where it is.
    fn focus_made(&mut self, made: &[String]) {
        fn field_of(node: &UiNode, made: &[String]) -> Option<String> {
            let edits_made = node
                .binding
                .as_ref()
                .and_then(|binding| binding.field())
                .is_some_and(|(target, _)| {
                    let id = target.id_string();
                    made.iter().any(|item| {
                        id == *item
                            || id
                                .strip_suffix(item.as_str())
                                .is_some_and(|parent| parent.ends_with('/'))
                    })
                });
            if node.kind == "ui.TextInput" && edits_made {
                return Some(node.key.clone());
            }
            node.children.iter().find_map(|child| field_of(child, made))
        }
        if made.is_empty() {
            return;
        }
        let key = [Level::Detail, Level::Root].into_iter().find_map(|level| {
            let shown = self.level(level)?;
            let key = field_of(shown.view.borrow().tree(), made)?;
            Some(match level {
                Level::Root => key,
                Level::Detail => format!("{}{key}", tilo_render_protocol::patch::DETAIL),
            })
        });
        if let Some(key) = key {
            self.out.push(ToUi::Focus { key: Some(key) });
        }
    }

    // ----- frames --------------------------------------------------------------------------

    /// Something other than this window changed what the store holds: what it read is read
    /// again by the next frame.
    pub fn store_moved(&mut self) {
        self.store.moved();
        self.moved = true;
    }

    /// Record resource ids withdrawn by an authoritative refresh (`forget_documents`) so open
    /// detail/root pages presenting those resources close on the next frame, and unmark any
    /// resource ids restored by freshly loaded documents.
    pub fn mark_resources_gone(&mut self, gone_ids: &[String], present_ids: &[String]) {
        self.store.mark_gone(gone_ids, present_ids);
        if !gone_ids.is_empty() || !present_ids.is_empty() {
            self.moved = true;
        }
    }

    /// The store answered a read a view drew its waiting state for: the views that waited run
    /// again on this frame, and read what the store says, rather than the window waiting on it.
    /// A root that was on its way when the window opened opens now.
    pub fn store_answered(&mut self) {
        let Some(host) = self.host() else {
            return;
        };
        host.runtime().store_answered();
        if host.retire_answer_waits() {
            // The answer a retired field waited for came: the window asks for the drop once more
            // on its next frame, and waits again if the store has not answered that either.
            self.migrate_asked = false;
        }
        if std::mem::take(&mut self.root_on_its_way) && self.root.is_none() {
            self.open_root(&host);
            self.recheck_undoable();
        }
    }

    /// Records of the workspace moved on ([`ResourceStore::moved_records`]): what this window read
    /// of the resources they name is read again, and what it read of the rest stays.
    pub fn records_moved(&mut self, moved: &[collab_types::store::MovedRecord]) {
        self.store.moved_records(moved);
        self.moved = true;
    }

    /// The first half of a frame: open the host and the root, stage a scenario, and send the
    /// window what changed.
    pub fn sync(&mut self) {
        self.frame();
    }

    fn frame(&mut self) {
        // A recovery reads only the existing root and item. Its own first
        // frame is built by advance_page_resume, without launch or migration.
        if self.resuming_page() {
            return;
        }
        let Some(host) = self.host_for() else {
            return;
        };
        let host = self.follow_updates(host);
        if !self.started {
            self.started = true;
            self.loading = false;
            // What a run stages the view states at is the host's before any view reads it: a
            // window's root below, and a part its host opens over another app's state after this
            // frame, which stands in the same states.
            self.seed_states(&host);
            // An instance with no window opens no view of its own: nobody shows one, and what a
            // caller reads of it is opened when it is read ([`Self::open_to_read`]). Its first
            // frame leaves the app's views to the callers that ask for them.
            if !self.rootless && !self.windowless {
                let _phase = tilo_resource::profiling::Phase::start("tl.view.open_root");
                self.open_root(&host);
                // The window is told what its first Undo and Redo would do: a window never told
                // offers neither, and one opened on an empty record finds nothing to take back.
                self.recheck_undoable();
            }
        }
        // Each trigger run is the workspace's once, on the device whose turn it is.
        if self.mode == Mode::Live
            && let Some(now) = self.now()
            && host.run_triggers(now) > 0
        {
            self.moved = true;
        }
        // A secret shown for its time is hidden again, in every window showing it.
        if let Some(now) = self.now()
            && crate::page::lapse_shown(now)
        {
            self.resend(Level::Root);
            self.resend(Level::Detail);
        }
        if self.staged.is_some() {
            self.run_staged(&host);
        }
        if std::mem::take(&mut self.moved) {
            // The workspace moved: what waited for it (a build that retires fields) is asked
            // again, once. A retired field waiting for the store's answer is asked again on that
            // answer, never on a move.
            if !self.host().is_some_and(|host| host.retire_answer_waits()) {
                self.migrate_asked = false;
            }
            self.settle_due = true;
            self.facts_stale |= self.facts.is_some();
            if let Some(publication) = &self.publication {
                publication.update();
                // What the resources it publishes say cannot run now: a view's control bound to
                // one of their actions draws disabled, with the reason, and again when the app
                // publishes them differently.
                let unpublished = publication.unavailable();
                if unpublished != self.published_unavailable {
                    self.published_unavailable = unpublished.clone();
                    host.runtime().set_unavailable_actions(unpublished);
                }
            }
            // The store's own removals are read with the move that woke this frame.
            let _ = self.store.take_removed();
            self.close_gone_pages();
            self.send_bound(Level::Root);
            self.send_bound(Level::Detail);
        } else {
            // This window's own action removed a resource, which wakes no move of the store: the
            // page of it closes all the same.
            if self.store.take_removed() {
                self.close_gone_pages();
            }
            if let Some(publication) = self
                .publication
                .as_ref()
                .filter(|p| p.pending() || p.behind())
            {
                publication.update();
                let unpublished = publication.unavailable();
                if unpublished != self.published_unavailable {
                    self.published_unavailable = unpublished.clone();
                    host.runtime().set_unavailable_actions(unpublished);
                }
            }
        }
        self.poll_views();
        self.close_gone_pages();
        self.poll_facts();
        self.flush();
    }

    /// Close a page of what the store no longer holds, as the person's own Back does: the record
    /// it shows was removed, or it left the collection it stood in. A change or a removal here is
    /// what asks for it; no frame neither woke reads the store for it. The history the window
    /// shows is the system's page about a resource, its removal included, and stays.
    fn close_gone_pages(&mut self) {
        let page_is_gone = self.window_history.is_none()
            && self
                .detail
                .as_ref()
                .is_some_and(|detail| self.store.known_gone(&detail.target));
        if page_is_gone {
            if self.root.is_some() {
                self.close_detail();
            } else {
                self.show_gone(Level::Detail);
                self.detail = None;
                self.facts = None;
            }
        }
        let root_gone = self
            .root
            .as_ref()
            .is_some_and(|root| self.store.known_gone(&root.target));
        if root_gone {
            self.show_gone(Level::Root);
            self.root = None;
        }
    }

    /// Whether work is still under way off the frame that changes what the window shows: records
    /// the publication is reading.
    #[must_use]
    pub fn pending(&self) -> bool {
        self.publication
            .as_ref()
            .is_some_and(|publication| publication.pending())
    }

    /// Whether a frame has work the window has not seen: a change no sync has sent it yet
    /// (`moved`), a write the declared effects owe ([`Self::settle_owed`]), work under way off the
    /// frame ([`Self::pending`]), or a write what is published has not taken in yet (one the
    /// window's own actions made). A window that owes one syncs before it rests.
    #[must_use]
    pub fn owes_a_frame(&self) -> bool {
        self.moved
            || self.page.as_ref().is_some_and(|page| page.has_waiting())
            || self.settle_owed()
            || self.pending()
            || self
                .publication
                .as_ref()
                .is_some_and(|publication| publication.behind())
    }

    /// Whether the declared effects owe a settlement a frame would take in: only a live window
    /// settles it, only once it reads the document, and only while an effect waits (a
    /// window that commits after every frame, and committed nothing, rests).
    fn settle_owed(&self) -> bool {
        self.settle_due && self.mode == Mode::Live
    }

    /// Wait for the work under way off the frame and take it in, so that what the window shows
    /// next is read from a publication that covers the store: for an embedder with no frame to
    /// take it in on. Whether what the window shows may have moved.
    pub fn settle_pending(&mut self) -> bool {
        let published = self
            .publication
            .as_ref()
            .is_some_and(|publication| publication.settle());
        self.moved |= published;
        published
    }

    /// The second half of a frame: what the person did and what the API answered, run in the
    /// runtime, and what changed sent. Whether anything changed.
    pub fn update(&mut self) -> bool {
        let received = {
            let _phase = tilo_resource::profiling::Phase::start("instance.receive");
            self.receive()
        };
        let opened = self.take_open_requests();
        let pulled = self.poll_origins();
        let settled = self.settle_effects();
        // The person's environment — their language, their formats, what the member list calls
        // someone — changed: the boundaries that show what only the window knows run again, and
        // no other.
        let person = std::mem::take(&mut self.person_changed);
        if person {
            for view in [self.root.as_ref(), self.detail.as_ref()]
                .into_iter()
                .flatten()
            {
                view.view.borrow_mut().person_moved();
            }
            self.facts_stale |= self.facts.is_some();
        }
        // Who is at a resource shows wherever a view reads its lenses.
        let lenses = std::mem::take(&mut self.lenses_changed);
        let members = self.follow_members();
        // What the workspace's owners let members post there, and what a limit refused: the
        // views that read `workspace.content` show a refusal as it stands and as it goes.
        let content = self.host().is_some_and(|host| host.follow_content());
        // The time a view read moved on: the frame its embedder woke for it.
        let timed = self.wakes_in().is_some_and(|wait| wait.is_zero());
        let changed = received
            || opened
            || pulled
            || settled
            || lenses
            || person
            || members
            || content
            || timed;
        // A view runs where something reached it: what a change told its store, a state it
        // read, the time it waits for ([`crate::runtime::ViewInstance::woken`]).
        let changed = {
            let _phase = tilo_resource::profiling::Phase::start("instance.views");
            self.poll_views()
        } || changed;
        let changed = {
            let _phase = tilo_resource::profiling::Phase::start("instance.facts");
            self.poll_facts()
        } || changed;
        if person {
            // A name, a word and how a day or a time of day reads go into a node's value when it
            // is sent: every tree is sent again.
            for level in [Level::Root, Level::Detail] {
                self.resend(level);
            }
            self.refresh_pictures();
        }
        // The presses ran and what they opened is sent: what the person typed after them can
        // go to the field focused now.
        self.tell_took();
        let _phase = tilo_resource::profiling::Phase::start("instance.flush");
        self.flush();
        changed
    }

    /// Give the runtime the workspace's members as the workspace's policy has them now, when it
    /// changed ([`Host::follow_members`]): the host reads the access this instance gives it and
    /// its members' resource, which `names` reads the people this window shows from.
    fn follow_members(&mut self) -> bool {
        let Some(host) = self.host() else {
            return false;
        };
        let changed = host.follow_members();
        if changed {
            self.member_names_moved = true;
            // What a name is called is part of what only the window knows: a view that read one
            // runs again when the member list names someone differently, and no other boundary
            // moves with it.
            self.person_changed = true;
        }
        changed
    }

    /// The workspace's members moved, as its device said: the host reads the members' resource
    /// again now, and the views that name people run with what it answers, as they would had the
    /// store told it of a moved record.
    pub fn members_moved(&mut self) {
        if let Some(host) = self.host() {
            host.refresh_members();
        }
        self.member_names_moved = true;
        self.person_changed = true;
    }

    /// What the workspace's members' resource calls each member, when it named a different list
    /// since the last time: the window that presents this app has no connection of its own, so
    /// what a presence mark of its own draws reads its names here (the host's members read).
    pub fn take_member_names(&mut self) -> Option<Vec<(MemberId, String)>> {
        if !std::mem::take(&mut self.member_names_moved) {
            return None;
        }
        let rows = self.host()?.member_rows();
        let personas = self.personas.borrow();
        Some(
            rows.values()
                .filter(|row| !row.removed && !row.name.trim().is_empty())
                .map(|row| (row.id.clone(), row.name.clone()))
                .chain(personas.iter().map(|(id, name)| (id.clone(), name.clone())))
                .collect(),
        )
    }

    /// What presence names the apps' personas it heard by: someone an app carries in from
    /// another service, who is no member, so the members' resource never names them. A view
    /// that shows one of them shows it again when this names them differently.
    pub fn set_persona_names(&mut self, personas: &HashMap<MemberId, String>) {
        if *self.personas.borrow() == *personas {
            return;
        }
        personas.clone_into(&mut self.personas.borrow_mut());
        self.member_names_moved = true;
        self.person_changed = true;
    }

    /// The person at the window, as the runtime names them.
    fn me_actor(&self) -> Actor {
        Actor::Member(MemberId::Person(self.me.clone()))
    }

    /// Pictures are added when converting actors for the window. An unchanged
    /// actor produces no view patch, even when their picture changed.
    fn refresh_pictures(&mut self) {
        fn affected(node: &UiNode, portraits: &BTreeSet<&MemberId>) -> bool {
            node.props.values().any(|value| {
                let value = match value {
                    Value::Opt(Some(inner)) => inner.as_ref(),
                    other => other,
                };
                matches!(value, Value::Actor(actor) if actor.member_id().is_some_and(|id| portraits.contains(id)))
            }) || node.children.iter().any(|child| affected(child, portraits))
        }
        let Some(host) = self.host() else { return };
        let now = host.member_rows();
        if Rc::ptr_eq(&self.pictured_members, &now) {
            return;
        }
        let before = std::mem::replace(&mut self.pictured_members, Rc::clone(&now));
        let portraits: BTreeSet<_> = before
            .keys()
            .chain(now.keys())
            .filter(|id| {
                before.get(*id).and_then(|m| m.avatar.as_ref())
                    != now.get(*id).and_then(|m| m.avatar.as_ref())
            })
            .collect();
        if portraits.is_empty() {
            return;
        }
        for level in [Level::Root, Level::Detail] {
            let Some(shown) = self.level(level) else {
                continue;
            };
            let messages = convert_with(&host, &*self.names, &shown.view, |convert, view| {
                let mut messages = Vec::new();
                for (list, rows) in &shown.lists {
                    let changes: Vec<_> = rows
                        .shown()
                        .iter()
                        .filter_map(|key| view.find(key))
                        .filter(|row| affected(row, &portraits))
                        .map(|row| ui::RowChange::Changed {
                            row: Box::new(convert.node(row)),
                        })
                        .collect();
                    if !changes.is_empty() {
                        messages.push(ToUi::RowsChanged {
                            level,
                            list: list.clone(),
                            len: u32::try_from(rows.len()).unwrap_or(u32::MAX),
                            changes,
                        });
                    }
                }
                messages
            });
            self.out.extend(messages);
        }
    }

    /// Send the window the tree of `level` again as patches, read anew.
    fn resend(&mut self, level: Level) {
        let Some(host) = self.host() else {
            return;
        };
        let names = Rc::clone(&self.names);
        let Some(view) = self.level_mut(level) else {
            return;
        };
        let tree = window_tree(&host, &*names, &view.view, view.with.is_some());
        let mut patches = Vec::new();
        if let Some(sent) = &view.sent {
            wire::diff(sent, &tree, &mut patches);
        }
        view.sent = Some(tree);
        if !patches.is_empty() {
            self.out.push(ToUi::Patch { level, patches });
        }
    }

    /// What the app's actions said in passing since the window was last sent
    /// (`notice(...)`): each is the window's bar's notice, shown there for a few seconds.
    fn take_said(&mut self) {
        let Some(host) = self.host.borrow().clone() else {
            return;
        };
        for said in host.runtime().take_said() {
            self.say(ToUi::Notice {
                words: Words::Plain(said.text),
                kind: match said.kind {
                    crate::runtime::notice::Kind::Info => ui::NoticeKind::Info,
                    crate::runtime::notice::Kind::Success => ui::NoticeKind::Success,
                    crate::runtime::notice::Kind::Warning => ui::NoticeKind::Warning,
                    crate::runtime::notice::Kind::Error => ui::NoticeKind::Error,
                },
                undo: said.undo,
            });
        }
    }

    /// Send what waits as this frame's batch.
    pub fn flush(&mut self) {
        self.take_said();
        if let Some(UndoOffer::Change(written)) = &self.undo_offer
            && *written != self.store.last_written()
        {
            self.dismiss_change_offer();
        }
        if self.out.is_empty() {
            return;
        }
        let messages = std::mem::take(&mut self.out);
        if messages
            .iter()
            .any(|message| matches!(message, ToUi::Patch { .. } | ToUi::RowsChanged { .. }))
        {
            self.patches_sent = self.patches_sent.saturating_add(1);
        }
        match ui::encode_batch(&messages) {
            Ok(batch) => match self.transport.borrow_mut().send(batch) {
                // A window that closed is shown nothing more.
                Ok(()) => return,
                Err(tilo_render_protocol::WireError::Closed) => {}
                Err(error) => tracing::warn!(%error, "the window's connection failed"),
            },
            Err(error) => tracing::error!(%error, "a frame's batch did not encode"),
        }
        // Never replay a batch. Only invalidate the affected lists for their next read.
        for message in messages {
            if let ToUi::Rows { level, list, .. } | ToUi::RowsChanged { level, list, .. } = message
                && let Some(rows) = self
                    .level_mut(level)
                    .and_then(|view| view.lists.get_mut(&list))
            {
                rows.delivery_failed();
            }
        }
    }
}

/// Why an action refused, as its form says it: what its `require` said, else the error.
fn refusal(error: &crate::runtime::RuntimeError) -> String {
    match error {
        crate::runtime::RuntimeError::Trap(why) | crate::runtime::RuntimeError::BadArgs(why) => {
            why.clone()
        }
        other => other.to_string(),
    }
}

/// The other packages of the workspace whose documents the package `app` holds references to.
fn used_packages(host: &Host, app: &str) -> Vec<Rc<Package>> {
    let Some(own) = host.loaded(app) else {
        return Vec::new();
    };
    host.packages()
        .into_iter()
        .filter(|other| other.meta.app != app)
        .filter(|other| {
            if own.meta.uses.contains(&other.meta.app) {
                return true;
            }
            let prefix = format!("{}.", other.meta.app);
            own.meta
                .types
                .iter()
                .flat_map(|ty| &ty.fields)
                .any(|field| field.ty.contains(&prefix))
        })
        .collect()
}

/// The type `ty` (an id), as the package that declares it declares it.
#[must_use]
pub fn type_of(host: &Host, ty: &str) -> Option<TypeMeta> {
    host.find_in_packages(|package| {
        package
            .meta
            .types
            .iter()
            .find(|declared| declared.id == ty)
            .cloned()
    })
}

/// The name a bound control is announced by, as `field` says what a field of a resource is
/// called. A view state's name is a name in the code (`draft`, `step`), not a word a person
/// says: a control bound to one is named by what the view says it is for — its placeholder,
/// its label — and carries no name of ours.
#[must_use]
pub fn announced(binding: &Binding, field: impl FnOnce(&ResourceRef, &str) -> String) -> String {
    match &binding.target {
        BindTarget::State { .. } => String::new(),
        BindTarget::Field {
            target,
            field: name,
        } => field(target, name),
    }
}

/// `value` with every reference in it resolved through `resolve`, which names the type a
/// reference that arrived by its id alone belongs to: the resource a drop on a view carried,
/// at every place a value holds one (a list a drop carries `[resource, at]`, a tuple). A
/// reference already naming its type, and one `resolve` does not know, is left as it is, so a
/// value never loses what it reached here with.
fn resolved_value(value: Value, resolve: &dyn Fn(&ResourceRef) -> Option<ResourceRef>) -> Value {
    match value {
        Value::Ref(held) => {
            // Only a reference that came by its id alone is read for its type: one that names it
            // is what the view gave (and keeps its shared target), and one `resolve` does not
            // know stays as it arrived, so what the event carried is never lost.
            let Some(target) = held
                .target
                .ty
                .is_empty()
                .then(|| resolve(&held.target))
                .flatten()
            else {
                return Value::Ref(held);
            };
            Value::Ref(RefValue {
                target: Rc::new(target),
                author: held.author,
            })
        }
        Value::List(items) => Value::List(
            items
                .into_iter()
                .map(|item| resolved_value(item, resolve))
                .collect(),
        ),
        Value::Tuple(items) => Value::Tuple(
            items
                .into_iter()
                .map(|item| resolved_value(item, resolve))
                .collect(),
        ),
        Value::Opt(Some(inner)) => Value::Opt(Some(Box::new(resolved_value(*inner, resolve)))),
        other => other,
    }
}

pub use crate::runtime::platform::sentence;

/// The title of a resource, as every surface that names it shows it: its first text field's
/// first line; else, for a package's root, the package's title; else what its type declares for
/// it while untitled; else its type's name.
#[must_use]
pub fn title_of(host: &Host, resource: &ResourceRef) -> String {
    host.runtime().title(resource).unwrap_or_default()
}

/// The title of what `aref` is run on — the item of a list (`remove(s, b)`), or the resource —
/// when it has one. Read before the action runs: a destructive one takes its target away.
fn target_title(host: &Host, aref: &ActionRef) -> Option<String> {
    let target = aref.args.iter().rev().find_map(|arg| match arg {
        Value::Ref(target) => Some(ResourceRef::clone(&target.target)),
        _ => None,
    })?;
    let title = title_of(host, &target);
    (!title.is_empty()).then_some(title)
}

/// The cases of the enum `id`: each case's name, what a control shows for it, and its icon's
/// name.
#[must_use]
pub fn cases(host: &Host, id: &str) -> Vec<wire::Case> {
    host.find_in_packages(|package| {
        package
            .meta
            .enums
            .iter()
            .find(|declared| declared.id == id || declared.name == id)
            .map(|declared| {
                declared
                    .variants
                    .iter()
                    .map(|variant| {
                        let label = if variant.label.is_empty() {
                            sentence(&variant.name)
                        } else {
                            variant.label.clone()
                        };
                        wire::Case {
                            name: variant.name.clone(),
                            label,
                            icon: variant.icon.as_ref().map(|icon| icon.replace('_', "-")),
                        }
                    })
                    .collect()
            })
    })
    .unwrap_or_default()
}

/// What the window's bar says of a write the workspace did not take, from why it did not: the
/// workspace's own words when it refused the write, which are written for the person. Any other
/// failure (a lost connection, a store error) is plumbing: it goes to the log, and the empty text
/// has the window say only that the change is not stored yet.
fn refusal_words(platform: &dyn Platform, why: &str) -> String {
    let refused = why.strip_prefix("refused: ");
    // Both the local store and a remote refusal can carry a diagnostic
    // with serialized actors and a signing device. Keep it out of the bar.
    if refused
        .unwrap_or(why)
        .starts_with("document change forbidden:")
    {
        tracing::warn!(why, "the workspace refused a document change");
        return platform.phrase("tilolang-save-write-refused", &[]);
    }
    if let Some(said) = refused {
        return said.to_owned();
    }
    tracing::warn!(why, "a write did not reach the workspace");
    String::new()
}

#[cfg(test)]
mod tests;

/// The act whose write a refusal would belong to, kept so the person's Retry runs it once more:
/// what writes the document, and the calls that write through it. What only reads, or changes
/// the window or a view's own state, keeps nothing.
fn retryable(message: &ToApp) -> Option<ToApp> {
    match message {
        ToApp::Fire { .. }
        | ToApp::Toggle { .. }
        | ToApp::Splice { .. }
        | ToApp::Edit { .. }
        | ToApp::EditRich { .. }
        | ToApp::FormSubmit { .. } => Some(message.clone()),
        _ => None,
    }
}

/// Whether the act may wait before its write reaches the store (an action that calls out, a
/// form's submit): the window hears the save begin. A splice is written as it is made, and one
/// under way says nothing.
fn announces_saving(message: &ToApp) -> bool {
    matches!(
        message,
        ToApp::Fire { .. } | ToApp::FormSubmit { .. } | ToApp::Undo | ToApp::Redo
    )
}

/// The key of the node in `tree` that hears the window's `search`, if any: the frame the view
/// stands in, as the window's bar tells it what the person typed.
fn search_node(tree: &UiNode) -> Option<String> {
    if tree.events.contains_key("search") {
        return Some(tree.key.clone());
    }
    tree.children.iter().find_map(search_node)
}

/// The resources an action returned, in order: itself, inside an optional (an action that may
/// make nothing, `-> Option<Book>`, still shows what it made when it made one), or each of a list
/// (`-> List<Book>`). Which of them shows is the queue's ([`one_per_press`]).
fn made_resources(value: &Value) -> Vec<&ResourceRef> {
    match value {
        Value::Ref(made) => vec![&made.target],
        Value::Opt(Some(held)) => made_resources(held),
        Value::List(made) => made.iter().flat_map(made_resources).collect(),
        _ => Vec::new(),
    }
}

/// Whether the window's `message` is the person putting the keyboard in a field or typing there,
/// or going elsewhere in the window: back, into its history, or to what a chip names.
fn moves_on(message: &ToApp) -> bool {
    matches!(
        message,
        ToApp::Focus { at: Some(_) }
            | ToApp::Back
            | ToApp::History { .. }
            | ToApp::Open { .. }
            | ToApp::OpenReference { .. }
            | ToApp::Splice { .. }
            | ToApp::Edit { .. }
            | ToApp::EditRich { .. }
            | ToApp::SpliceRich { .. }
            | ToApp::Toggle { .. }
    )
}

/// What presses queued for a window to show: each press's id with the address of what it made.
type Queued = Vec<(u64, String)>;

/// What a window shows of the presses queued since it last showed one: the first thing each
/// press made, and nothing more of it. A window shows one page, so a press that made several (a
/// bulk import, a pair) shows the first, never a pile of pages — whichever way the press reached
/// the window: a control of the window, the palette, or the system's surfaces. A press's opens
/// come before its shows. A call numbered zero is no press of the window's (one the system
/// delivered, a scenario's step): each is its own, shown in the order it came.
fn one_per_press(opens: Queued, shows: Queued) -> (Queued, Queued) {
    let mut answered = std::collections::HashSet::new();
    let mut first = |press: u64| press == 0 || answered.insert(press);
    let opens = opens
        .into_iter()
        .filter(|(press, _)| first(*press))
        .collect();
    let shows = shows
        .into_iter()
        .filter(|(press, _)| first(*press))
        .collect();
    (opens, shows)
}
