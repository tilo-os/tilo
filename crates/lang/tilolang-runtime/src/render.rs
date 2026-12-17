//! Running views and blocks: the view frame, the UI tree built from it, and the resolution of
//! foreign view nodes (`view:<app>:<view id>`) into nested boundaries.

use std::collections::HashSet;
use std::rc::Rc;

use crate::colls::{CollSeen, merge_seen};
use crate::core::Core;
use crate::error::RuntimeError;
use crate::handles::{FrameKind, Retained, ViewState};
use crate::host_ui::VIEW_STATE;
use crate::ids::{Actor, ModuleHash, ViewId};
use crate::meta::ParamMeta;
use crate::registry::Package;
use crate::space::Space;
use crate::value::{RefValue, Value};
use crate::view::{LIST_LEN, NodeBuild, PREVIEW, UiNode};
use crate::view_state::StateKey;

/// Nested foreign views deeper than this are refused: a module that applies views in a loop
/// would otherwise exhaust the host's stack.
const MAX_VIEW_DEPTH: usize = 32;

/// The prefix of the kind of a node that applies another package's view.
pub(crate) const FOREIGN_VIEW: &str = "view:";
/// The kind of a node that renders a block's source (`embed(source, author: who)`).
pub(crate) const EMBED: &str = "embed";
/// The kind of a node that draws a resource through its type's default view (`show(r)`): a
/// call of that view, which package's it is known only once the resource is.
const SHOW: &str = "show";
/// The property of a `show` node holding the resource it draws.
const SHOWN: &str = "of";
/// The property of a `show` node naming the view it draws the resource through (its id or
/// name); empty or absent for its type's default view.
const SHOWN_AS: &str = "view";
/// `show(r, row: true)`: draw the resource as a list of its type draws each item, through the
/// row its type declares.
const SHOWN_AS_ROW: &str = "row";
/// The prefix of the properties of such a node that carry the view's arguments.
pub(crate) const ARG_PREFIX: &str = "arg.";
/// The prefix of the kind of the node a UI loop lowers to (`for:<app>:<row view id>`): one row
/// per item of its `items`, each the row view called with the item and the node's `arg.<name>`
/// properties, and a boundary of its own.
pub(crate) const FOR_EACH: &str = "for:";
/// The property of a loop's node that holds its items.
pub const ITEMS: &str = "items";
/// The properties of a loop's node over a range (`for i in 0..n`) in place of its items: the
/// range's first number, and the number it stops before. Nothing is built for the numbers.
pub const ITEMS_FROM: &str = "items_from";
pub const ITEMS_TO: &str = "items_to";
/// The property of a `ui.VirtualList` naming the item where the person looking has seen
/// nothing yet (`first_unseen`): the list draws its divider over the row that shows it.
pub const UNSEEN_FROM: &str = "unseen_from";
/// The property of a loop's node that names the parameter of its row view the item goes to.
const EACH: &str = "each";
/// The kind of a named part of a node (a table's `columns:`).
const PART: &str = "part";
/// The property of a loop's node that holds the key suffix of the rows around it.
const SUFFIX: &str = "suffix";
/// The parameter of a row view that takes the row's key suffix (`<suffix>/<item key>`).
const ROW_KEY: &str = "$key";

/// A view export of a loaded module.
#[derive(Clone, Debug)]
pub struct ViewTarget {
    pub module: ModuleHash,
    pub export: String,
    /// The id of the view it renders, `""` for a block's view, which no type offers.
    pub view: String,
    pub params: Vec<ParamMeta>,
}

/// A rendered view: its tree, what it read, and the action references it retained.
pub struct Rendered {
    pub root: UiNode,
    pub reads: Vec<(String, String)>,
    /// What it saw of the collections it read item by item.
    pub(crate) colls: Vec<CollSeen>,
    pub space_reads: Vec<(String, f64)>,
    /// Whether it showed anything only the window knows: a name, a format, a word.
    pub person_reads: bool,
    pub retained: Vec<Retained>,
    /// The view state slots read, with their generations.
    pub state_reads: Vec<(StateKey, u64)>,
    /// The value each slot read had, its default included.
    pub state_seen: Vec<(StateKey, Value)>,
    /// When the time it read next reads differently (seconds since 1970, UTC); `None` when it
    /// read no time.
    pub changes_at: Option<i64>,
    /// The resources the tree draws through their own view (`show(r)`), by id: what the window
    /// shows, published with it.
    pub shown: Vec<String>,
    /// Where the person looking is in a document the view draws, as it declared with `presence`:
    /// the resource, and the point and what they selected, in the document's own units.
    pub spot: Option<(crate::value::ResourceRef, [f64; 6])>,
}

/// Whether a boundary drew the waiting state for a reading on its way
/// ([`Core::render_boundary_waiting`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waited {
    Yes,
    No,
}

pub(crate) struct Acc {
    pub reads: Vec<(String, String)>,
    pub colls: Vec<CollSeen>,
    pub space_reads: Vec<(String, f64)>,
    pub person_reads: bool,
    pub retained: Vec<Retained>,
    pub state_reads: Vec<(StateKey, u64)>,
    pub state_seen: Vec<(StateKey, Value)>,
    pub changes_at: Option<i64>,
    /// The resources the tree draws through their own view (`show(r)`), by
    /// [`ResourceRef::id_string`]: what the window shows, and what its host publishes.
    pub shown: Vec<String>,
}

/// The earlier of two instants at which something read changes; `None` stands for never.
pub(crate) fn earliest(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// What a view boundary is offered: its space, the window and the person looking at it, and
/// how deep the nesting is.
#[derive(Clone, Copy)]
pub(crate) struct Offer<'a> {
    pub space: Space,
    pub viewer: &'a Actor,
    pub window: &'a str,
    pub depth: usize,
}

impl Offer<'_> {
    pub fn deeper(self) -> Self {
        Self {
            depth: self.depth.saturating_add(1),
            ..self
        }
    }
}

pub(crate) struct Build<'a> {
    pub nodes: &'a [NodeBuild],
    pub offer: Offer<'a>,
}

/// Where the walk over a view's nodes is.
#[derive(Clone, Copy)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent fact of where the walk is: in a list, under its divider, in an open row, building its item's menu"
)]
pub(crate) struct Walk<'a> {
    pub level: usize,
    /// The key the nodes here go under, `None` at the root of a view.
    pub prefix: Option<&'a str>,
    /// Whether the nodes here are the rows of a `list`.
    pub in_list: bool,
    /// Whether the nodes here are a row of a `list` that stands a divider where its unseen part
    /// starts (`unseen_from:`), which already says of a row there that it is new.
    pub says_new: bool,
    /// Whether the nodes here are a row held open into its item where it stands: a view the
    /// row calls runs as the open row's, so the slot holding the item's document is built in it
    /// (`row_open`), and in no closed row.
    pub open: bool,
    /// Whether the nodes here build the menu of the item a row shows ([`ViewState::menu`]).
    pub menu: bool,
    /// How many rows that list shows, when it is a card's preview (its `preview` property):
    /// the rows after those are never shown, so they are not built.
    pub preview: Option<usize>,
}

impl<'a> Walk<'a> {
    /// The walk of `n`'s children, reached under `key` from `walk`.
    fn below(walk: Self, n: &'a NodeBuild, key: &'a str) -> Self {
        // A view call's keys are the same at every call site, so they go under the call's key.
        let calls = n.kind == "fragment" || n.kind.starts_with(FOREIGN_VIEW) || n.kind == SHOW;
        let listed = crate::view::is_virtual(&n.kind);
        Self {
            level: walk.level.saturating_add(1),
            prefix: if calls { Some(key) } else { walk.prefix },
            in_list: listed,
            says_new: walk.says_new,
            // A row's own tree — the nodes a template's block was lowered into as well as the
            // row view's — says whether it stands open; a call's tree is the callee's to walk.
            open: walk.open,
            menu: walk.menu,
            preview: match n.props.get(PREVIEW) {
                Some(Value::Int(rows)) if n.kind == "list" => usize::try_from(*rows).ok(),
                _ => None,
            },
        }
    }
}

/// The `fragment` node a call of another package's view stands for: the node it replaces, the
/// key it takes, and the events it keeps. A call that can be shown fills it with the callee's
/// boundary; one that cannot draws a failed or waiting state in it instead.
struct Fragment<'a> {
    /// The node the call compiled to, whose props and anchor the fragment takes.
    n: &'a NodeBuild,
    /// The key the fragment stands at in the tree, the call's own.
    key: String,
    /// The retained events of the call, wired to the fragment.
    events: std::collections::BTreeMap<String, Retained>,
}

/// A view call met while building a tree: the boundary the host renders.
pub(crate) struct Stub<'a> {
    /// The key the call's node has in the tree.
    pub key: &'a str,
    /// Shared: every row of a loop calls the one view.
    pub target: Rc<ViewTarget>,
    pub args: Vec<Value>,
    /// A row of a `list`: rendered when the host shows it, not now.
    pub lazy: bool,
    /// Whether the call stands in a row the host shows open into its item: what its tree gives
    /// as the row's document is built here, and in no closed row.
    pub open: bool,
    /// Whether the call builds the menu of the item its row shows ([`ViewState::menu`]).
    pub menu: bool,
    pub depth: usize,
}

/// Renders the view calls of a tree as boundaries of their own.
pub(crate) trait Boundaries {
    /// The children of the `fragment` that stands for the call: the callee's tree, or nothing
    /// for a row that is not shown yet, or for a boundary whose tree the caller keeps.
    fn boundary(&mut self, stub: Stub<'_>) -> Result<Vec<UiNode>, RuntimeError>;

    /// Take the rows of a loop over a collection to keep: their boundaries are met next.
    fn rows(&mut self, rows: LoopRows);

    /// Whether the rows of a `list` are virtual: built when the host shows them, and absent
    /// from the tree until then.
    fn virtualizes(&self) -> bool;

    /// The rows of a `list` that are virtual: the ones built so far that still stand, as the
    /// list's children, in order. Nothing is built per item: the list's length and each row's
    /// key are read from `rows` when the host asks.
    fn virtual_rows(&mut self, rows: VirtualRows) -> Result<Vec<UiNode>, RuntimeError>;
}

/// What the rows of a virtual list are made from: the items of a collection, read from its
/// listing as they are needed, or a list of values.
#[derive(Clone)]
pub(crate) enum RowSource {
    Coll(Rc<crate::value::CollRef>),
    List(Rc<[Value]>),
    /// The whole numbers from the first up to the second, none of them built.
    Range(i64, i64),
}

/// The rows of a `list` that the host shows as it scrolls: the list's key, how each row is
/// made, and from what.
pub(crate) struct VirtualRows {
    pub list: String,
    pub rows: RowsOf,
    pub source: RowSource,
}

/// How a boundary is rendered: under which key, and who renders its view calls.
pub(crate) struct Scoped<'p, 'b> {
    pub prefix: Option<&'p str>,
    /// Whether the tree rendered is a row of a `list` that stands a divider where its unseen
    /// part starts (`unseen_from:`) (see [`Walk::says_new`]).
    pub says_new: bool,
    /// Whether the tree rendered is a row of a `list` held open into its item where it
    /// stands (see [`Walk::open`]).
    pub open: bool,
    /// Whether the tree rendered builds the menu of the item its row shows
    /// ([`ViewState::menu`]).
    pub menu: bool,
    pub boundaries: Option<&'b mut dyn Boundaries>,
}

/// Prefix every key of a nested tree with the key of the node that holds it. A view called
/// per row, or a block embedded in two messages, would otherwise repeat its keys, and a key
/// must name one node in the tree for a press or an edit to find it.
pub(crate) fn scope(prefix: &str, mut tree: UiNode) -> UiNode {
    // An anchored node keeps its key: the anchor is the address people and agents use.
    if tree.anchor.is_none() {
        tree.key = format!("{prefix}~{}", tree.key);
    }
    tree.children = tree
        .children
        .into_iter()
        .map(|c| scope(prefix, c))
        .collect();
    tree
}

impl Acc {
    /// Take on what a nested boundary read and retained, and hand back its tree.
    pub fn absorb(&mut self, nested: Rendered) -> UiNode {
        self.reads.extend(nested.reads);
        merge_seen(&mut self.colls, nested.colls);
        self.space_reads.extend(nested.space_reads);
        self.person_reads |= nested.person_reads;
        self.retained.extend(nested.retained);
        self.state_reads.extend(nested.state_reads);
        self.state_seen.extend(nested.state_seen);
        self.changes_at = earliest(self.changes_at, nested.changes_at);
        self.shown.extend(nested.shown);
        nested.root
    }
}

impl Core {
    /// The target of the view with this id.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown view.
    pub fn view_target(&self, view: &str) -> Result<ViewTarget, RuntimeError> {
        let pkg = self
            .registry
            .borrow()
            .view_package(view)
            .ok_or_else(|| RuntimeError::NotFound(format!("view {view}")))?;
        let meta = pkg
            .view(view)
            .ok_or_else(|| RuntimeError::NotFound(format!("view {view}")))?;
        Ok(ViewTarget {
            module: pkg.hash.clone(),
            export: format!("v_{view}"),
            view: view.to_owned(),
            params: meta.params.clone(),
        })
    }

    /// Call a view's own function for an item it answers for (`on show`), in a frame of the
    /// window the view runs in: the action it makes reads and sets that window's state, as one
    /// the view's render makes does.
    pub(crate) fn call_in_view(
        &self,
        pkg: &Package,
        export: &str,
        params: &[ParamMeta],
        args: &[Value],
        window: &str,
        viewer: &Actor,
        result: &str,
    ) -> Result<Value, RuntimeError> {
        self.frames.borrow_mut().push(
            pkg.hash.clone(),
            FrameKind::View(ViewState {
                window: window.to_owned(),
                ..ViewState::of(viewer.clone(), pkg.hash.clone())
            }),
        );
        let out = self.call_in_frame(pkg, export, params, args, Some(result));
        self.frames.borrow_mut().pop();
        out
    }

    /// Pop the view even when its call failed, preserving what can wake it.
    fn finish_view_frame(
        &self,
        root: Result<Value, RuntimeError>,
        args: &[Value],
        view: &str,
        retry: &mut Vec<StateKey>,
    ) -> Result<(usize, ViewState), RuntimeError> {
        // The host's surfaces are read while the view's frame still stands: the actions they
        // show are the declarations of what it rendered, presented as the view presents them.
        let surfaced = match &root {
            Ok(Value::Node(root)) => self.surfaces(*root, args, view),
            _ => Ok(()),
        };
        let frame = self.frames.borrow_mut().pop();
        let Some(FrameKind::View(state)) = frame.map(|f| f.kind) else {
            return Err(RuntimeError::Package("the view frame vanished".into()));
        };
        // A trap discards the unfinished tree. Keep the readings it used so
        // a corrected reading can replace the error without reopening the app.
        if root.is_err() {
            retry.extend(state.state_reads.iter().filter_map(|(key, _)| {
                crate::foreign::reading_target(&key.state).map(|_| key.clone())
            }));
        }
        let Value::Node(root) = root? else {
            return Err(RuntimeError::Package("a view must return a ui node".into()));
        };
        surfaced?;
        Ok((root, state))
    }

    /// Render a view as its own boundary. `author` replaces the module as the author of what
    /// the view creates: an embedded block is written by its actor, not by its module.
    /// View calls inside are resolved in place, their reads joining this view's.
    pub(crate) fn render_at(
        &self,
        target: &ViewTarget,
        args: &[Value],
        offer: Offer<'_>,
        author: Option<&ModuleHash>,
    ) -> Result<Rendered, RuntimeError> {
        self.render_boundary(target, args, offer, author, None, &mut Vec::new())
    }

    /// Render a view as its own boundary, its keys under `scope` (the key of the node that
    /// holds it, `None` at the root). With `boundaries`, a view call inside is not resolved
    /// here but handed to it: the node becomes a `fragment` holding what it answers, and the
    /// callee's reads are its own, not this view's.
    pub(crate) fn render_boundary(
        &self,
        target: &ViewTarget,
        args: &[Value],
        offer: Offer<'_>,
        author: Option<&ModuleHash>,
        scoped: Option<Scoped<'_, '_>>,
        retry: &mut Vec<StateKey>,
    ) -> Result<Rendered, RuntimeError> {
        let (space, depth) = (offer.space, offer.depth);
        if depth > MAX_VIEW_DEPTH {
            return Err(RuntimeError::Package(format!(
                "views are nested more than {MAX_VIEW_DEPTH} deep"
            )));
        }
        // The window's own view: the one its bar switched the resource to, when its type
        // offers more than one. The state is read here and noted in the frame once it is
        // popped, so choosing another view in the bar runs the window again.
        let (chosen, chosen_state) = if depth == 0 {
            self.window_view(target, args, offer)
        } else {
            (None, None)
        };
        let target = chosen.as_ref().unwrap_or(target);
        let pkg = self
            .registry
            .borrow()
            .package(&target.module)
            .ok_or_else(|| RuntimeError::NotFound(format!("module {}", target.module)))?;
        // A written view's module is its writer's code wherever it renders: at its root, in the
        // rows its loops render, in whatever view of its own it calls.
        let author = author
            .cloned()
            .or_else(|| self.written_author(&pkg.hash))
            .unwrap_or_else(|| pkg.hash.clone());
        // A general resource view nested in a window (for example a discussion)
        // can stay at the same call site while the resource changes. Keep both
        // the person's state and the controls that edit it with that resource.
        // The actor and owning window remain part of the state key.
        let subject = match (target.params.first(), args.first()) {
            (Some(param), Some(Value::Ref(r))) if depth > 0 && param.ty == "tilo.host.Resource" => {
                let id = r.target.id_string();
                Some(blake3::hash(format!("{}:{id}", r.target.ty).as_bytes()).to_hex())
            }
            _ => None,
        };
        let open = scoped.as_ref().is_some_and(|scoped| scoped.open);
        let menu = scoped.as_ref().is_none_or(|scoped| scoped.menu);
        self.frames.borrow_mut().push(
            author,
            FrameKind::View(ViewState {
                space,
                open,
                menu,
                window: subject.as_ref().map_or_else(
                    || offer.window.to_owned(),
                    |id| format!("{}~{id}", offer.window),
                ),
                ..ViewState::of(offer.viewer.clone(), pkg.hash.clone())
            }),
        );
        let root = self.call_in_frame(&pkg, &target.export, &target.params, args, Some("View"));
        let (root, state) = self.finish_view_frame(root, args, &target.view, retry)?;
        let state_spot = state.declared_spot;
        let mut acc = Acc {
            reads: state.reads,
            colls: state.colls,
            space_reads: state.space_reads,
            person_reads: state.person_reads,
            retained: Vec::new(),
            state_reads: state.state_reads,
            state_seen: state.state_seen,
            changes_at: state.changes_at,
            shown: Vec::new(),
        };
        if let Some((key, generation, seen)) = chosen_state {
            acc.state_reads.push((key.clone(), generation));
            acc.state_seen.push((key, seen));
        }
        let cx = Build {
            nodes: &state.nodes,
            offer,
        };
        let (prefix, says_new, hook) = match scoped {
            Some(Scoped {
                prefix,
                says_new,
                boundaries,
                ..
            }) => (prefix, says_new, boundaries),
            None => (None, false, None),
        };
        let scoped_prefix = prefix.zip(subject).map(|(key, id)| format!("{key}~{id}"));
        let walk = Walk {
            level: 0,
            prefix: scoped_prefix.as_deref().or(prefix),
            in_list: false,
            says_new,
            open,
            menu,
            preview: None,
        };
        let tree = self.build_node(&cx, root, walk, &mut acc, hook)?;
        Ok(Rendered {
            root: tree,
            reads: acc.reads,
            colls: acc.colls,
            space_reads: acc.space_reads,
            person_reads: acc.person_reads,
            retained: acc.retained,
            state_reads: acc.state_reads,
            state_seen: acc.state_seen,
            changes_at: acc.changes_at,
            shown: acc.shown,
            spot: state_spot,
        })
    }

    /// Render a view as a boundary, and when it fails for want of a reading that has not
    /// arrived yet (its app publishes nothing yet, or the session has not published its
    /// record), the waiting node in its place: the whole tree stands, and this place shows that
    /// reading is still coming rather than failing the screen around it. The boundary reads the
    /// slot that moves when the reading comes, so it runs again then, and the reading is asked
    /// of the host in the meantime.
    ///
    /// A call that cannot be shown at all — its package did not load here, or its view failed
    /// when it ran — draws a failed state naming it, and is reported once (`shell.md` §6).
    ///
    /// Only a view *call* gets that: the boundary of a window's own root view is the window
    /// itself, and a fault in it must reach the caller (the window's host says the app could
    /// not be drawn), never stand in as a page that could not be shown.
    ///
    /// Whether it drew the waiting state comes with it: a boundary that showed its content
    /// before keeps it while a run again waits ([`crate::live`]).
    pub(crate) fn render_boundary_waiting(
        &self,
        key: &str,
        target: &ViewTarget,
        args: &[Value],
        offer: Offer<'_>,
        scoped: Option<Scoped<'_, '_>>,
    ) -> Result<(Rendered, Waited), RuntimeError> {
        let is_root = key.is_empty();
        let mut retry = Vec::new();
        match self.render_boundary(target, args, offer, None, scoped, &mut retry) {
            Ok(rendered) => {
                if !is_root {
                    self.failed_views.borrow_mut().cleared(key);
                }
                Ok((rendered, Waited::No))
            }
            Err(error) if self.read_waited(&error) => Ok((self.waiting_rendered(key), Waited::Yes)),
            Err(error) if crate::store::unanswered(&error.to_string()) => {
                Ok((self.unanswered_rendered(key), Waited::No))
            }
            Err(error) if is_root => Err(error),
            Err(RuntimeError::ViewFailed(failure)) => {
                self.failed_views.borrow_mut().note(key, (*failure).clone());
                Ok((self.failed_rendered(key, &failure, retry), Waited::No))
            }
            // A call whose own view failed when it ran: its export is the view it named, and
            // its failure is that call's, not the screen's.
            Err(error) => {
                let (app, view) = self.app_and_view_of(target);
                let failure = crate::error::ViewFailure {
                    app,
                    view,
                    reason: error.to_string(),
                };
                self.failed_views.borrow_mut().note(key, failure.clone());
                Ok((self.failed_rendered(key, &failure, retry), Waited::No))
            }
        }
    }

    /// The app the package of `target` is and the name of its view, as the runtime loaded
    /// them: what a failure reports, so a person reads `me.styles:timeline`, never an internal
    /// id.
    fn app_and_view_of(&self, target: &ViewTarget) -> (String, String) {
        let registry = self.registry.borrow();
        let Some(package) = registry.package(&target.module) else {
            return (String::new(), target.view.clone());
        };
        let view = package
            .view(&target.view)
            .map_or_else(|| target.view.clone(), |view| view.name.clone());
        (package.meta.app.clone(), view)
    }

    /// Whether `error` is a read waiting on a reading that has not arrived: kept per message,
    /// so each of several places waiting on its own reading is told apart from a fault beside it.
    fn read_waited(&self, error: &RuntimeError) -> bool {
        self.foreign.borrow().waiting(&error.to_string())
    }

    /// What a view call waiting on a reading renders as it stands: the toolkit's waiting state
    /// (its skeleton, saying "Loading" to assistive technology), keyed by where the call
    /// stands, with the slot that moves when the reading comes noted as read so the call runs
    /// again then.
    fn waiting_rendered(&self, key: &str) -> Rendered {
        let root = UiNode {
            kind: "ui.Skeleton".to_owned(),
            // The call it stands in keys it: two calls waiting side by side are two parts of
            // their holder, never one key twice.
            key: if key.is_empty() {
                "waiting".to_owned()
            } else {
                format!("{key}/waiting")
            },
            props: std::collections::BTreeMap::from([("shape".to_owned(), Value::text("page"))]),
            binding: None,
            events: std::collections::BTreeMap::new(),
            anchor: None,
            children: Vec::new(),
        };
        self.placeholder(
            root,
            [
                crate::foreign::arrived_key(),
                crate::foreign::store_answered_key(),
                crate::foreign::packages_key(),
            ],
        )
    }

    /// Only the slots that can replace this placeholder invalidate it.
    fn placeholder(&self, root: UiNode, keys: impl IntoIterator<Item = StateKey>) -> Rendered {
        let states = self.view_states.borrow();
        let mut state_reads = Vec::new();
        let mut state_seen = Vec::new();
        for key in keys {
            state_reads.push((key.clone(), states.generation(&key)));
            let seen = states.get(&key).cloned().unwrap_or_else(Value::none);
            state_seen.push((key, seen));
        }
        Rendered {
            root,
            reads: Vec::new(),
            colls: Vec::new(),
            space_reads: Vec::new(),
            person_reads: false,
            retained: Vec::new(),
            state_reads,
            state_seen,
            changes_at: None,
            shown: Vec::new(),
            spot: None,
        }
    }

    /// What a view whose read the device keeping it did not answer renders, root or call: a
    /// state saying so, run again on what wakes a waiting view, so the read is asked again.
    fn unanswered_rendered(&self, key: &str) -> Rendered {
        let mut rendered = self.waiting_rendered(key);
        let title = self.word_args(
            "tilolang-view-unanswered",
            &[],
            "The device keeping this didn't answer",
        );
        "ui.EmptyState".clone_into(&mut rendered.root.kind);
        rendered.root.key = format!("{key}/unanswered");
        rendered.root.props = std::collections::BTreeMap::from([
            ("title".to_owned(), Value::text(title)),
            ("error".to_owned(), Value::Bool(true)),
        ]);
        rendered
    }

    /// A failed call retries when its package arrives or a reading it used changes.
    fn failed_rendered(
        &self,
        key: &str,
        failure: &crate::error::ViewFailure,
        mut retry: Vec<StateKey>,
    ) -> Rendered {
        // The words are the reader's, through the words the host set, so a person in any
        // language reads what happened: the title, with the reason under it. The reason is the
        // empty state's message, not a child of it: the component draws the props it declares,
        // so a reason put in a child would never be shown nor heard.
        let title = self.word_args("tilolang-view-failed", &[], "This couldn't be shown");
        let mut props = std::collections::BTreeMap::from([
            ("title".to_owned(), Value::text(title)),
            ("error".to_owned(), Value::Bool(true)),
        ]);
        if !failure.reason.is_empty() {
            props.insert("message".to_owned(), Value::text(failure.reason.as_str()));
        }
        let root = UiNode {
            kind: "ui.EmptyState".to_owned(),
            key: format!("{key}/failed"),
            props,
            binding: None,
            events: std::collections::BTreeMap::new(),
            anchor: None,
            children: Vec::new(),
        };
        retry.push(crate::foreign::packages_key());
        self.placeholder(root, retry)
    }

    fn build_node<'h>(
        &self,
        cx: &Build<'_>,
        at: usize,
        walk: Walk<'_>,
        acc: &mut Acc,
        mut hook: Option<&mut (dyn Boundaries + 'h)>,
    ) -> Result<UiNode, RuntimeError> {
        if walk.level > cx.nodes.len() {
            return Err(RuntimeError::Package("the ui tree contains a cycle".into()));
        }
        let n = cx
            .nodes
            .get(at)
            .ok_or_else(|| RuntimeError::Package("unknown ui node".into()))?;
        // An anchored node keeps its key: the anchor is the address people and agents use.
        let key = match (walk.prefix, &n.anchor) {
            (Some(prefix), None) => format!("{prefix}~{}", n.key),
            _ => n.key.clone(),
        };
        let events: std::collections::BTreeMap<String, Retained> = n
            .events
            .iter()
            .map(|(name, v)| {
                let r = self.frames.borrow_mut().retain(v.clone());
                acc.retained.push(r);
                (name.clone(), r)
            })
            .collect();
        // A call of another package's view: its boundary renders it where it stands, and this
        // node is the fragment the boundary's tree goes in. A call that cannot be shown draws
        // its failed state here instead (`shell.md` §6).
        if let Some(boundaries) = hook.as_deref_mut()
            && let Some(call) = self.view_call(&n.kind, &n.props, cx.offer, acc)
        {
            let fragment = Fragment { n, key, events };
            return self.view_call_node(cx, fragment, walk, acc, boundaries, call);
        }
        let below = Walk::below(walk, n, key.as_str());
        let (children, rows_total) = self.build_children(cx, (n, &key), below, acc, hook)?;
        let mut props = n.props.clone();
        if below.preview.is_some() {
            // How many rows the list has, the ones not built included: the count it carries
            // when its rows are built in place ([`crate::view::LIST_LEN`]), else the rows its
            // loops made.
            props
                .entry(LIST_LEN.to_owned())
                .or_insert_with(|| Value::Int(i64::try_from(rows_total).unwrap_or(i64::MAX)));
        }
        let mut node = UiNode {
            kind: n.kind.clone(),
            key,
            props,
            binding: n.binding.clone(),
            events,
            anchor: n.anchor.clone(),
            children,
        };
        if let Some(call) = self.view_call(&n.kind, &node.props, cx.offer, acc) {
            self.resolve_foreign(cx, call?, &mut node, acc)?;
        } else if n.kind == EMBED {
            self.resolve_embed(cx, &mut node, acc);
        } else if n.kind == crate::embed::PROPOSALS {
            self.resolve_proposals(&mut node, acc);
        } else {
            // The collection a loop of the node lists, whose removed items it may stand in for.
            let listed = n.children.iter().find_map(|c| {
                let child = cx.nodes.get(*c)?;
                match child.props.get(ITEMS) {
                    Some(Value::Coll(coll)) if child.kind.starts_with(FOR_EACH) => {
                        Some(Rc::clone(coll))
                    }
                    _ => None,
                }
            });
            self.mark_unseen(
                &mut node,
                (cx.offer.viewer, cx.offer.window),
                listed.as_deref(),
                walk,
                acc,
            )?;
        }
        Ok(node)
    }

    /// The fragment a call of another package's view stands for: its props without the
    /// arguments passed, and the tree its boundary renders for it.
    fn foreign_view(
        cx: &Build<'_>,
        fragment: Fragment<'_>,
        (vt, args): (ViewTarget, Vec<Value>),
        walk: Walk<'_>,
        boundaries: &mut dyn Boundaries,
    ) -> Result<UiNode, RuntimeError> {
        let Fragment { n, key, events } = fragment;
        let mut props = n.props.clone();
        props.retain(|name, _| !name.starts_with(ARG_PREFIX) && name != SHOWN);
        let children = boundaries.boundary(Stub {
            key: &key,
            target: Rc::new(vt),
            args,
            lazy: walk.in_list,
            open: walk.open,
            menu: walk.menu,
            depth: cx.offer.depth.saturating_add(1),
        })?;
        Ok(UiNode {
            kind: "fragment".to_owned(),
            key,
            props,
            binding: n.binding.clone(),
            events,
            anchor: n.anchor.clone(),
            children,
        })
    }

    /// The fragment a view call waiting on another app's package stands for: its props without
    /// the arguments passed, and the toolkit's waiting state where its tree would go. The call
    /// runs again when the package arrives ([`crate::foreign::packages_key`]), which the
    /// waiting state notes as read.
    fn waiting_view(fragment: Fragment<'_>, acc: &mut Acc, waiting: Rendered) -> UiNode {
        let Fragment { n, key, events } = fragment;
        let mut props = n.props.clone();
        props.retain(|name, _| !name.starts_with(ARG_PREFIX) && name != SHOWN);
        UiNode {
            kind: "fragment".to_owned(),
            key,
            props,
            binding: n.binding.clone(),
            events,
            anchor: n.anchor.clone(),
            children: vec![acc.absorb(waiting)],
        }
    }

    /// The fragment a call of another package's view stands for, or the failed state it draws
    /// where it stands when it cannot be shown (`shell.md` §6, "Nothing can lock a person
    /// out"): a package the runtime does not hold yet waits for the session to publish it, a
    /// package that failed to load or a view that failed draws the failed state and its host is
    /// told once.
    fn view_call_node(
        &self,
        cx: &Build<'_>,
        fragment: Fragment<'_>,
        walk: Walk<'_>,
        acc: &mut Acc,
        boundaries: &mut dyn Boundaries,
        call: Result<(ViewTarget, Vec<Value>), RuntimeError>,
    ) -> Result<UiNode, RuntimeError> {
        let key = fragment.key.clone();
        match call {
            // The call's failure is over when its boundary renders it and the view runs
            // ([`Self::render_boundary_waiting`]): resolving its name says nothing about that, as
            // a view that traps here traps again.
            Ok(call) => Self::foreign_view(cx, fragment, call, walk, boundaries),
            // A call of an app whose package this runtime does not hold: the session publishes
            // it, and until it comes the call waits where it stands, so the rest of the view
            // draws. A call that failed for anything else is the caller's to report.
            Err(error) if self.read_waited(&error) => {
                let waiting = self.waiting_rendered(&key);
                Ok(Self::waiting_view(fragment, acc, waiting))
            }
            Err(RuntimeError::ViewFailed(failure)) => {
                self.failed_views
                    .borrow_mut()
                    .note(&key, (*failure).clone());
                let failed = self.failed_rendered(&key, &failure, Vec::new());
                Ok(Self::waiting_view(fragment, acc, failed))
            }
            // The call names a view the runtime cannot reach (its package is here but does not
            // declare it, or the node is malformed): it draws a failed state where it stands, as
            // one whose package failed to load does, and the host is told once.
            Err(error) => {
                let named = fragment
                    .n
                    .kind
                    .strip_prefix(FOREIGN_VIEW)
                    .unwrap_or_default();
                let (app, view) = match named.split_once(':') {
                    Some((app, view)) => (app.to_owned(), view.to_owned()),
                    None => (String::new(), named.to_owned()),
                };
                let failure = crate::error::ViewFailure {
                    app,
                    view,
                    reason: error.to_string(),
                };
                self.failed_views.borrow_mut().note(&key, failure.clone());
                let failed = self.failed_rendered(&key, &failure, Vec::new());
                Ok(Self::waiting_view(fragment, acc, failed))
            }
        }
    }

    /// The children of `n`, its loops' rows in their places, and how many there are: a
    /// preview's rows not built included.
    fn build_children<'h>(
        &self,
        cx: &Build<'_>,
        (n, key): (&NodeBuild, &str),
        below: Walk<'_>,
        acc: &mut Acc,
        mut hook: Option<&mut (dyn Boundaries + 'h)>,
    ) -> Result<(Vec<UiNode>, usize), RuntimeError> {
        let mut rows_total = 0usize;
        let mut shown = 0usize;
        let mut keys = HashSet::new();
        let mut children = Vec::with_capacity(n.children.len());
        // A virtual list's named parts (a table's `columns:`) are no rows of it: the rows beside
        // them still stand alone, and the parts go after them, so a row's place among the list's
        // children is its place among the rows built.
        let virtual_list = crate::view::is_virtual(&n.kind);
        let is_part = |c: &usize| cx.nodes.get(*c).is_some_and(|child| child.kind == PART);
        let alone = n.children.len() == 1
            || (virtual_list && n.children.iter().filter(|c| !is_part(c)).count() == 1);
        let order: Vec<&usize> = if virtual_list {
            let (parts, rest): (Vec<&usize>, Vec<&usize>) =
                n.children.iter().partition(|c| is_part(c));
            rest.into_iter().chain(parts).collect()
        } else {
            n.children.iter().collect()
        };
        for c in order {
            let rows = match cx.nodes.get(*c) {
                Some(loop_node) if loop_node.kind.starts_with(FOR_EACH) => {
                    // Rows alone among their parent's children can follow their collection.
                    let parent = alone.then_some(key);
                    let (rows, total) =
                        self.build_rows(cx, (loop_node, parent), below, acc, hook.as_deref_mut())?;
                    rows_total = rows_total.saturating_add(total);
                    rows
                }
                _ => {
                    rows_total = rows_total.saturating_add(1);
                    // A card's rows stand in the tree already when a template's list lowers
                    // them in place: it shows the first of them as a preview of a loop's rows
                    // does, and the list still counts them all.
                    let item = cx.nodes.get(*c).is_some_and(|child| child.kind == "item");
                    if item && below.preview.is_some_and(|rows| shown >= rows) {
                        continue;
                    }
                    if item {
                        shown = shown.saturating_add(1);
                    }
                    vec![self.build_node(cx, *c, below, acc, hook.as_deref_mut())?]
                }
            };
            for child in rows {
                if !keys.insert(child.key.clone()) {
                    return Err(RuntimeError::Package(format!(
                        "duplicate key `{}` among the children of `{}`",
                        child.key, n.key
                    )));
                }
                children.push(child);
            }
        }
        Ok((children, rows_total))
    }

    /// The items of the loop's node `n`: its list, its collection as read now, or its range.
    fn loop_items<'n>(&self, n: &'n NodeBuild) -> Result<Items<'n>, RuntimeError> {
        Ok(
            match (
                n.props.get(ITEMS),
                n.props.get(ITEMS_FROM),
                n.props.get(ITEMS_TO),
            ) {
                (Some(Value::List(items)), ..) => Items::List(items),
                (Some(Value::Coll(coll)), ..) => Items::Coll(
                    coll,
                    self.coll_listing(coll).map_err(RuntimeError::Package)?,
                ),
                (None, Some(Value::Int(lo)), Some(Value::Int(hi))) => Items::Range(*lo, *hi),
                _ => {
                    return Err(RuntimeError::Package(format!(
                        "the loop `{}` has no list of items",
                        n.key
                    )));
                }
            },
        )
    }

    /// The rows of a loop's node, in its place among its parent's children: per item, a
    /// `fragment` keyed by the item that stands for the row view called on it. With
    /// `boundaries` each row is a boundary of its own (rendered when shown, for a row of a
    /// `list`); without, each is rendered here and its reads join this view's. In a preview
    /// only the rows it shows are built. Returns them and how many items the loop has.
    ///
    /// A loop over a collection that is the only child of `parent` hands its rows to the
    /// boundaries ([`Boundaries::rows`]): they follow the collection's inserts and removals
    /// from then on, and the view holding the loop does not depend on which items it has.
    fn build_rows<'h>(
        &self,
        cx: &Build<'_>,
        (n, parent): (&NodeBuild, Option<&str>),
        walk: Walk<'_>,
        acc: &mut Acc,
        mut hook: Option<&mut (dyn Boundaries + 'h)>,
    ) -> Result<(Vec<UiNode>, usize), RuntimeError> {
        let target = n.kind.strip_prefix(FOR_EACH).unwrap_or_default();
        let key = match walk.prefix {
            Some(prefix) => format!("{prefix}~{}", n.key),
            None => n.key.clone(),
        };
        let items = self.loop_items(n)?;
        let suffix = match n.props.get(SUFFIX) {
            Some(Value::Text(suffix)) => suffix.clone(),
            _ => String::new(),
        };
        let (vt, args) = self.rows_call(target, &n.props)?;
        // The sizing and placement the compiler took out of a one-node body: each row's.
        let layout: std::collections::BTreeMap<String, Value> = n
            .props
            .iter()
            .filter(|(name, _)| {
                ![ITEMS, ITEMS_FROM, ITEMS_TO, SUFFIX, EACH].contains(&name.as_str())
                    && !name.starts_with(ARG_PREFIX)
            })
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let template = RowsOf {
            key,
            suffix,
            target: Rc::new(vt),
            args,
            layout,
            lazy: walk.in_list,
            depth: cx.offer.depth.saturating_add(1),
        };
        let total = items.len();
        // The rows of a `list`, alone in it, are virtual: none is built until the host shows
        // it, so the list costs the rows on screen, not its length.
        if walk.in_list
            && walk.preview.is_none()
            && let (Some(list), Some(boundaries)) = (parent, hook.as_deref_mut())
            && boundaries.virtualizes()
        {
            let source = match &items {
                Items::Coll(coll, _) => {
                    boundaries.rows(LoopRows {
                        coll: Rc::clone(coll),
                        resource: coll.target.id_string(),
                        parent: list.to_owned(),
                        rows: template.clone(),
                    });
                    RowSource::Coll(Rc::clone(coll))
                }
                Items::List(values) => RowSource::List(Rc::from(*values)),
                Items::Range(lo, hi) => RowSource::Range(*lo, *hi),
            };
            let rows = boundaries.virtual_rows(VirtualRows {
                list: list.to_owned(),
                rows: template,
                source,
            })?;
            return Ok((rows, total));
        }
        let shown = walk.preview.map_or(total, |rows| rows.min(total));
        // The rows depend on the collection's items: in a preview, on its length and the items
        // it shows; for rows the boundaries keep, on nothing here; else on all of them.
        if let Items::Coll(coll, listing) = &items {
            if walk.preview.is_some() {
                acc.colls.push(CollSeen::shown(coll, listing, shown));
            } else if let (Some(parent), Some(boundaries)) = (parent, hook.as_deref_mut()) {
                boundaries.rows(LoopRows {
                    coll: Rc::clone(coll),
                    resource: coll.target.id_string(),
                    parent: parent.to_owned(),
                    rows: template.clone(),
                });
            } else if coll.derived() {
                // Which items a filtered collection has is no field of it: the rows depend on
                // each of them.
                acc.colls.push(CollSeen::shown(coll, listing, total));
            } else {
                acc.reads
                    .push((coll.target.id_string(), coll.field.clone()));
            }
        }
        let mut rows = Vec::with_capacity(shown.min(FIRST_ROWS));
        for i in 0..shown {
            let Some(item) = items.get(self, i) else {
                break;
            };
            let (row_key, args) = items.row(&template, &item, i);
            let children = if let Some(boundaries) = hook.as_deref_mut() {
                boundaries.boundary(template.stub(&row_key, args))?
            } else {
                let nested = self.render_at(&template.target, &args, cx.offer.deeper(), None)?;
                vec![scope(&row_key, acc.absorb(nested))]
            };
            rows.push(template.fragment(row_key, children));
        }
        Ok((rows, total))
    }

    /// The view a loop's node calls per row and what it passes each parameter: the item to
    /// the one the node's `each` names, the row's key suffix to `$key`, and the node's
    /// `arg.<name>` properties to the rest.
    fn rows_call(
        &self,
        target: &str,
        props: &std::collections::BTreeMap<String, Value>,
    ) -> Result<(ViewTarget, Vec<RowArg>), RuntimeError> {
        let (app, view) = target
            .split_once(':')
            .ok_or_else(|| RuntimeError::Package(format!("malformed loop node `{target}`")))?;
        let vt = self.view_target(view)?;
        let own = self
            .registry
            .borrow()
            .package(&vt.module)
            .is_some_and(|pkg| pkg.meta.app == app);
        if !own {
            return Err(RuntimeError::Package(format!(
                "the row view {view} does not belong to app `{app}`"
            )));
        }
        let each = match props.get(EACH) {
            Some(Value::Text(each)) => each.as_str(),
            _ => vt.params.first().map_or("", |p| p.name.as_str()),
        };
        let around = vt
            .params
            .iter()
            .map(|p| {
                if p.name == each {
                    return Ok(RowArg::Item);
                }
                if p.name == ROW_KEY {
                    return Ok(RowArg::Key);
                }
                props
                    .get(&format!("{ARG_PREFIX}{}", p.name))
                    .cloned()
                    .map(RowArg::Value)
                    .ok_or_else(|| {
                        RuntimeError::Package(format!(
                            "the loop node for `{view}` is missing the value `{}`",
                            p.name
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok((vt, around))
    }

    /// The view a node of kind `kind` calls and its arguments, when it calls one: another
    /// package's view by name (`view:<app>:<view id>`), or a resource's type's default view
    /// (`show(r)`).
    fn view_call(
        &self,
        kind: &str,
        props: &std::collections::BTreeMap<String, Value>,
        offer: Offer<'_>,
        acc: &mut Acc,
    ) -> Option<Result<(ViewTarget, Vec<Value>), RuntimeError>> {
        if let Some(target) = kind.strip_prefix(FOREIGN_VIEW) {
            return Some(self.call_of(target, props));
        }
        if kind == SHOW {
            // What the tree draws through its own view is what the window shows: the resource
            // is recorded with the call, so the window's host publishes it and its actions.
            if let Some(Value::Ref(held)) = props.get(SHOWN) {
                acc.shown.push(held.target.id_string());
            }
            return Some(self.shown_view(props, offer, acc));
        }
        None
    }

    /// The view a `show` node draws its resource through, called on it: the one its `view`
    /// names (an offered view of the resource's package that takes the resource alone, by id or
    /// name); else the view the person chose for it in the window's bar
    /// ([`chosen_view`](Self::chosen_view)); else its type's default view. A type without a
    /// default view is an error: a shell asks `meta(r).opens` before it shows a resource. The
    /// view is its own package's code wherever it is drawn, another app's
    /// (`Runtime::load_foreign_package`) included.
    fn shown_view(
        &self,
        props: &std::collections::BTreeMap<String, Value>,
        offer: Offer<'_>,
        acc: &mut Acc,
    ) -> Result<(ViewTarget, Vec<Value>), RuntimeError> {
        let Some(Value::Ref(shown)) = props.get(SHOWN) else {
            return Err(RuntimeError::Package(
                "`show` was given no resource to draw".into(),
            ));
        };
        let ty = &shown.target.ty;
        let named = match props.get(SHOWN_AS) {
            Some(Value::Text(view)) if !view.is_empty() => Some(view.as_str()),
            _ => None,
        };
        let row = matches!(props.get(SHOWN_AS_ROW), Some(Value::Bool(true)));
        let chosen = match named {
            Some(_) => None,
            None if row => None,
            None => self.chosen_view(shown, offer, acc),
        };
        let view = {
            let found = {
                let registry = self.registry.borrow();
                match (named, row) {
                    // A named view: the resource's own package's, or — when the name is a view
                    // an installed package declares of a shared type, a style
                    // (`shell.md` §6) — that package's, so a `show` draws a style another
                    // package wrote.
                    (Some(view), _) => registry
                        .view_of_type(ty, view)
                        .or_else(|| registry.style_view(ty, view)),
                    (None, true) => registry.row_view(ty),
                    (None, false) => match chosen {
                        Some(view) => Some(view),
                        None => registry.default_view(ty),
                    },
                }
            };
            found.ok_or_else(|| {
                // A style reference names its package (`app:view`). One whose package this
                // runtime does not hold yet is the ask for that package, and the call waits on
                // it — the session publishes it, and the shell draws it when it arrives
                // (`missing_view`). But a package that already failed to load here is not
                // coming: the call draws a failed state naming it, never a skeleton for ever
                // (`shell.md` §6, "Nothing can lock a person out").
                let style = named.filter(|_| !row).and_then(|view| view.split_once(':'));
                let failed = style.and_then(|(app, _)| {
                    self.failed_views
                        .borrow()
                        .failed_app(app)
                        .map(|reason| (app.to_owned(), reason.to_owned()))
                });
                if let Some((app, reason)) = failed {
                    let view = named.unwrap_or_default().to_owned();
                    return RuntimeError::ViewFailed(Box::new(crate::error::ViewFailure {
                        app,
                        view,
                        reason,
                    }));
                }
                if let Some((app, _)) = style
                    && !Self::own_package(app, ty, &self.registry.borrow())
                {
                    return self.missing_view(app, named.unwrap_or_default());
                }
                if let Some(view) = named {
                    return RuntimeError::Package(format!(
                        "`show`: `{ty}` has no view `{view}` that takes it alone"
                    ));
                }
                if row {
                    return RuntimeError::Package(format!(
                        "`show`: the type `{ty}` declares no row view to draw it as a row"
                    ));
                }
                RuntimeError::Package(format!(
                    "`show`: the type `{ty}` has no default view to draw it with"
                ))
            })?
        };
        let vt = self.view_target(&view)?;
        if vt.params.len() != 1 {
            return Err(RuntimeError::Package(format!(
                "`show`: the view {view} of `{ty}` takes {} arguments, not the resource alone",
                vt.params.len()
            )));
        }
        Ok((vt, vec![Value::Ref(shown.clone())]))
    }

    /// Whether `app` is the package that holds the type `ty`: its own package declares that
    /// type. A style reference names another package (`me.styles:timeline`), which this answers
    /// `false` for.
    fn own_package(app: &str, ty: &str, registry: &crate::registry::Registry) -> bool {
        match crate::meta::foreign_type(ty) {
            Some(key) => key.app == app,
            None => registry
                .type_info(ty)
                .is_some_and(|(pkg, _)| pkg.meta.app == app),
        }
    }

    /// The view a window's own boundary shows its resource through, and the state it read to
    /// know: the one the bar's view switch chose among the views of the resource's type, when
    /// there is one and it is not the view the window opened on. `None` when the type offers a
    /// single view or the person chose none; the state is still returned for such a type, so
    /// that choosing one runs the window again.
    fn window_view(
        &self,
        target: &ViewTarget,
        args: &[Value],
        offer: Offer<'_>,
    ) -> (
        Option<ViewTarget>,
        Option<(crate::view_state::StateKey, u64, Value)>,
    ) {
        let Some(Value::Ref(resource)) = args.first() else {
            return (None, None);
        };
        let views = {
            let registry = self.registry.borrow();
            registry.views_of_type(&resource.target.ty)
        };
        if views.len() < 2 {
            return (None, None);
        }
        let key = StateKey::view(
            offer.window,
            offer.viewer.clone(),
            format!("{VIEW_STATE}{}", resource.target.id_string()),
        );
        let (held, generation) = {
            let states = self.view_states.borrow();
            (states.get(&key).cloned(), states.generation(&key))
        };
        let seen = held.clone().unwrap_or_else(Value::none);
        let chosen = if let Some(Value::Int(index)) = held
            && let Ok(index) = usize::try_from(index)
            && let Some((id, _)) = views.get(index)
            && *id != target.view
        {
            self.view_target(id).ok()
        } else {
            None
        };
        (chosen, Some((key, generation, seen)))
    }

    /// The view a `show` node draws its resource through: the one a person chose in the bar's
    /// view switch (the tab of [`surfaces`](Core::surfaces), kept in the view state slot
    /// [`VIEW_STATE`] names for the resource, read here so the window runs again when it
    /// changes). `None` while nobody chose, or the choice names a view the resource's type does
    /// not offer any more.
    fn chosen_view(&self, resource: &RefValue, offer: Offer<'_>, acc: &mut Acc) -> Option<ViewId> {
        let key = StateKey::view(
            offer.window,
            offer.viewer.clone(),
            format!("{VIEW_STATE}{}", resource.target.id_string()),
        );
        let held = {
            let states = self.view_states.borrow();
            let held = states.get(&key).cloned();
            acc.state_reads.push((key.clone(), states.generation(&key)));
            acc.state_seen
                .push((key, held.clone().unwrap_or_else(Value::none)));
            held
        };
        let Some(Value::Int(index)) = held else {
            return None;
        };
        let index = usize::try_from(index).ok()?;
        let views = { self.registry.borrow().views_of_type(&resource.target.ty) };
        views.get(index).map(|(id, _)| id.clone())
    }

    /// The view a `view:<app>:<view id>` node applies and its arguments, from the node's
    /// `arg.<name>` properties. A view of an app whose package this runtime does not hold is
    /// the ask for that package, and the call waits on it ([`Core::missing_view`]).
    pub(crate) fn call_of(
        &self,
        target: &str,
        props: &std::collections::BTreeMap<String, Value>,
    ) -> Result<(ViewTarget, Vec<Value>), RuntimeError> {
        let (app, view) = target
            .split_once(':')
            .ok_or_else(|| RuntimeError::Package(format!("malformed view node `{target}`")))?;
        let vt = self
            .view_target(view)
            .map_err(|_: RuntimeError| self.missing_view(app, view))?;
        let pkg: std::rc::Rc<Package> = self
            .registry
            .borrow()
            .package(&vt.module)
            .ok_or_else(|| RuntimeError::NotFound(format!("module {}", vt.module)))?;
        if pkg.meta.app != app {
            return Err(RuntimeError::Package(format!(
                "view {view} belongs to app `{}`, not `{app}`",
                pkg.meta.app
            )));
        }
        let args = vt
            .params
            .iter()
            .map(|p| {
                props
                    .get(&format!("{ARG_PREFIX}{}", p.name))
                    .cloned()
                    .ok_or_else(|| {
                        RuntimeError::Package(format!(
                            "the view node for `{view}` is missing the argument `{}`",
                            p.name
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok((vt, args))
    }

    /// Replace a node applying a view with a `fragment` holding that view's tree, rendered in
    /// place: its reads join the outer view's. The nested view's code is its own package's,
    /// so its action references are authored by that package.
    fn resolve_foreign(
        &self,
        cx: &Build<'_>,
        (vt, args): (ViewTarget, Vec<Value>),
        node: &mut UiNode,
        acc: &mut Acc,
    ) -> Result<(), RuntimeError> {
        node.props.remove(SHOWN);
        let nested = self.render_at(&vt, &args, cx.offer.deeper(), None)?;
        let root = acc.absorb(nested);
        "fragment".clone_into(&mut node.kind);
        node.props.retain(|name, _| !name.starts_with(ARG_PREFIX));
        node.children = vec![scope(&node.key, root)];
        Ok(())
    }

    // blocks

    /// Compile and register the module of a block.
    ///
    /// # Errors
    ///
    /// `Package` for a module that does not link.
    pub fn load_block(
        &self,
        wasm: &[u8],
        meta: &tilolang::PackageMeta,
    ) -> Result<std::rc::Rc<Package>, RuntimeError> {
        let hash = self.engine.compile(wasm)?;
        let catalogues = tilolang::meta::locales_from_wasm(wasm);
        if !catalogues.is_empty() {
            crate::words::WordsRole::Used.hand(&**self.words.borrow(), &catalogues);
            if let Some((_, source)) = catalogues
                .iter()
                .find(|(locale, _)| locale == tilolang::messages::SOURCE_LOCALE)
            {
                self.source_words
                    .borrow_mut()
                    .extend(tilolang::messages::one_line_words(source));
            }
            self.catalogues
                .borrow_mut()
                .push((crate::words::WordsRole::Used, catalogues));
        }
        let pkg = Package::new(hash, meta.clone()).map_err(RuntimeError::Package)?;
        self.registry
            .borrow_mut()
            .add(pkg)
            .map_err(RuntimeError::Package)
    }

    /// Run a block's `b_main`, which takes no arguments, and read its value.
    pub fn eval_block(
        &self,
        pkg: &Package,
        value_type: &str,
        author: Option<&ModuleHash>,
    ) -> Result<Value, RuntimeError> {
        self.frames
            .borrow_mut()
            .push(author.unwrap_or(&pkg.hash).clone(), FrameKind::Pure);
        let out = self.call_in_frame(pkg, "b_main", &[], &[], Some(value_type));
        self.frames.borrow_mut().pop();
        out
    }
}

/// The items a loop's node holds: a list of values, or a collection read item by item.
enum Items<'a> {
    List(&'a [Value]),
    Coll(
        &'a std::rc::Rc<crate::value::CollRef>,
        std::rc::Rc<crate::store::Listing>,
    ),
    /// The whole numbers `lo..hi`.
    Range(i64, i64),
}

impl Items<'_> {
    fn len(&self) -> usize {
        match self {
            Self::List(items) => items.len(),
            Self::Coll(_, listing) => listing.len(),
            Self::Range(lo, hi) => range_len(*lo, *hi),
        }
    }

    /// The `index`th item, as a value.
    fn get(&self, core: &Core, index: usize) -> Option<Value> {
        match self {
            Self::List(items) => items.get(index).cloned(),
            Self::Coll(coll, listing) => listing.get(index).map(|id| core.item_ref(coll, &id)),
            Self::Range(lo, hi) => range_item(*lo, *hi, index),
        }
    }

    /// The key and arguments of the row of `item`, the `index`th: a number of a range is keyed
    /// by itself, as the same loop lowered in place keys it.
    fn row(&self, template: &RowsOf, item: &Value, index: usize) -> (String, Vec<Value>) {
        match (self, item) {
            (Self::Range(..), Value::Int(number)) => template.row_keyed(item, &number.to_string()),
            _ => template.row(item, index),
        }
    }
}

/// How many rows a loop makes room for before it builds them: a loop over a range of any
/// length grows as it builds, rather than holding room for every number at once.
const FIRST_ROWS: usize = 64;

/// How many whole numbers `lo..hi` holds: none when it ends where or before it starts.
pub(crate) fn range_len(lo: i64, hi: i64) -> usize {
    usize::try_from(hi.saturating_sub(lo)).unwrap_or(0)
}

/// The `index`th whole number of `lo..hi`, when it holds one.
pub(crate) fn range_item(lo: i64, hi: i64, index: usize) -> Option<Value> {
    let number = lo.checked_add(i64::try_from(index).ok()?)?;
    (number < hi).then_some(Value::Int(number))
}

/// What keys the row of `item`, the `index`th of its loop: a resource by its id, any other
/// value by its place.
pub(crate) fn item_key(item: &Value, index: usize) -> String {
    match item {
        Value::Ref(r) => r.target.id_string(),
        _ => index.to_string(),
    }
}

/// How a loop makes its rows: the row view, what each of its parameters takes, and the key
/// and layout of each row's `fragment`.
#[derive(Clone)]
pub(crate) struct RowsOf {
    /// The loop's key: each row's is `<key>/<item key>`.
    key: String,
    /// The key suffix of the rows around the loop.
    suffix: String,
    target: Rc<ViewTarget>,
    args: Vec<RowArg>,
    layout: std::collections::BTreeMap<String, Value>,
    /// Rows of a `list`: rendered when the host shows them.
    pub lazy: bool,
    pub depth: usize,
}

impl RowsOf {
    /// The key of the row whose item is keyed `item_key` (see [`item_key`]).
    pub fn key_of(&self, item_key: &str) -> String {
        format!("{}/{item_key}", self.key)
    }

    /// The key of the row of the item `id` of `coll`, without a reference to it: the item's
    /// as its reference writes it.
    pub fn coll_row_key(&self, coll: &crate::value::CollRef, id: &str) -> String {
        format!("{}/{}/{id}", self.key, coll.target.doc)
    }

    /// The item of `coll` whose row is keyed `key`, as [`Self::coll_row_key`] wrote it.
    pub fn coll_row_id<'k>(&self, coll: &crate::value::CollRef, key: &'k str) -> Option<&'k str> {
        key.strip_prefix(format!("{}/{}/", self.key, coll.target.doc).as_str())
    }

    /// The key of the row of `item`, the `index`th, and the row view's arguments.
    pub fn row(&self, item: &Value, index: usize) -> (String, Vec<Value>) {
        self.row_keyed(item, &item_key(item, index))
    }

    /// The key of the row of `item`, keyed `item_key` among its loop's rows, and the row view's
    /// arguments.
    pub fn row_keyed(&self, item: &Value, item_key: &str) -> (String, Vec<Value>) {
        let row_key = format!("{}/{item_key}", self.key);
        let args = self
            .args
            .iter()
            .map(|arg| match arg {
                RowArg::Item => item.clone(),
                RowArg::Key => Value::Text(format!("{}/{item_key}", self.suffix)),
                RowArg::Value(value) => value.clone(),
            })
            .collect();
        (row_key, args)
    }

    /// Whether `other` makes its rows as this does: the same view of the same items, with the
    /// same arguments and layout. Rows built from this template stand for `other`'s too.
    pub fn makes_as(&self, other: &Self) -> bool {
        self.key == other.key
            && self.suffix == other.suffix
            && self.target.module == other.target.module
            && self.target.export == other.target.export
            && self.args == other.args
            && self.layout == other.layout
            && self.lazy == other.lazy
            && self.depth == other.depth
    }

    /// The boundary of the row keyed `key`, called with `args`.
    pub fn stub<'k>(&self, key: &'k str, args: Vec<Value>) -> Stub<'k> {
        Stub {
            key,
            target: Rc::clone(&self.target),
            args,
            lazy: self.lazy,
            // The row's own: the call stands in the list's rows, and what the list shows open
            // is the row's to say.
            open: false,
            // What the list asks a menu of is the row's to say too.
            menu: true,
            depth: self.depth,
        }
    }

    /// The `fragment` that stands for the row keyed `key` in the tree.
    pub fn fragment(&self, key: String, children: Vec<UiNode>) -> UiNode {
        UiNode {
            kind: "fragment".to_owned(),
            key,
            props: self.layout.clone(),
            binding: None,
            events: std::collections::BTreeMap::new(),
            anchor: None,
            children,
        }
    }
}

/// The rows of a loop over a collection, alone among the children of the node keyed
/// `parent`: kept by the boundaries, which apply the collection's inserts and removals to
/// them.
pub(crate) struct LoopRows {
    pub coll: Rc<crate::value::CollRef>,
    /// The collection's resource, as [`crate::value::ResourceRef::id_string`] writes it.
    pub resource: String,
    pub parent: String,
    pub rows: RowsOf,
}

impl LoopRows {
    /// The key of the row of the item `id` and the row view's arguments.
    pub fn row(&self, core: &Core, id: &str) -> (String, Vec<Value>) {
        self.rows.row(&core.item_ref(&self.coll, id), 0)
    }

    /// The key of the row of the item `id`, without a reference to it.
    pub fn row_key(&self, id: &str) -> String {
        self.rows.coll_row_key(&self.coll, id)
    }
}

/// What a row view's parameter takes.
#[derive(Clone, PartialEq)]
enum RowArg {
    Item,
    /// The row's key suffix.
    Key,
    Value(Value),
}
