//! Component patches: how a tilolang app's window reaches the room's UI host, and what the
//! person did comes back.
//!
//! The scene protocol carries pixels an app's toolkit recorded. This one carries what a
//! tilolang app's views *are*: trees of the toolkit's described components
//! (`tilo_ui_graph::component`) and the language's layout primitives, keyed by stable keys,
//! and the changes the runtime planned to them. The UI host (the room's render service) holds
//! the widgets, lays them out, shapes text, draws and takes input; the app (its view
//! instances, in an app host) holds the data. So:
//!
//! - **The app sends its views** ([`ToUi`]): a level's tree when it opens, the runtime's
//!   patches to it after, the rows of virtual lists the host asked for, what bound controls
//!   show, and what the window says (a notice, the Ask bar).
//! - **The host sends what the person did** ([`ToApp`]): events of components (an action
//!   reference fired by key), edits through bindings (text as splices, so concurrent edits
//!   merge), the rows a list shows now, focus and composition. Typing shows in the host's text
//!   field on the next frame; the app hears of it as a splice and never draws it.
//!
//! **Transport-agnostic.** A side sends at most one batch per frame: its messages, in order,
//! encoded as one byte string ([`encode_batch`], [`decode_batch`]). What carries the bytes is
//! the transport's: a socket between processes with a sealed memfd for a large batch
//! ([`unix`]), a `postMessage` between a page and a worker in the browser (the bytes are an
//! `ArrayBuffer` transferred, not copied), or a queue in one process ([`local`]). Nothing here
//! needs a socket, a thread or a clock, so both ends build for `wasm32`.
//!
//! **Hostile until validated.** A batch the UI host receives is decoded once into its own
//! memory and checked ([`validate`]) against the component descriptions and the window's
//! budget before any widget is touched; a batch that fails is refused whole and the window
//! shows the platform's error state, while the host and every other window keep running.
//! A connection is one window of one app: a patch can only name nodes of the trees that
//! window's app sent.

use tilo_actions::ActionAddress;
/// Rich text as a window shows it ([`Value::Rich`]).
pub use tilo_ui_graph::rich;

use serde::{Deserialize, Serialize};

use crate::WireError;

pub mod diff;
pub mod local;
#[cfg(windows)]
pub mod pipe;
#[cfg(unix)]
pub mod unix;
pub mod validate;

/// The version both ends name. A newer end must still read this one's messages.
pub const VERSION: u16 = 5;

/// Whether a node of `kind` is a virtual list on the wire: a `ui.VirtualList`, a `ui.TreeView`,
/// a `ui.MediaGrid` or a `ui.DataTable`, whose rows the app sends apart from the tree
/// ([`ToUi::Rows`]) as the list shows them. A `list` in a view's content is drawn whole (a card's is its preview), so its
/// rows travel in the tree.
#[must_use]
pub fn is_virtual_list(kind: &str) -> bool {
    matches!(
        kind,
        "ui.VirtualList" | "ui.TreeView" | "ui.MediaGrid" | "ui.DataTable"
    )
}

/// The prop of a view's shell that says the window opened it as a page of its own
/// (`open(r, view: v)`, a search hit's view): the window places it over what it showed, a list
/// beside it or not, and gives it the shell's Back.
pub const PAGE: &str = "page";

/// What the keys of the window after the root's carry in the window's composed tree, so what its
/// controls report, and a key the app names for the keyboard, reach that view.
pub const DETAIL: &str = "detail~";

/// One window's two views: the app's root, and the view of the resource `open(r)` (or a
/// row) went to, shown after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Level {
    Root,
    Detail,
}

impl Level {
    /// An overview keeps its search beside an open document. A page
    /// replacing the root takes its search with it, even in a merged frame.
    #[must_use]
    pub fn search_order(detail: bool, overview: bool) -> &'static [Self] {
        match (detail, overview) {
            (false, _) => &[Self::Root],
            (true, false) => &[Self::Detail],
            (true, true) => &[Self::Root, Self::Detail],
        }
    }
}

/// A node of a view's tree: a described component (`ui.ListRow`), a primitive of the language
/// (`stack`, `row`, `list`), a `slot` holding a component's named slot, or a `fragment`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub kind: String,
    /// Stable for as long as the node shows the same thing: widgets are kept by key.
    pub key: String,
    pub props: std::collections::BTreeMap<String, Value>,
    pub binding: Option<Binding>,
    /// What each event does, by the event's name.
    pub events: std::collections::BTreeMap<String, Event>,
    /// The resource or part a link to this node names.
    pub anchor: Option<String>,
    pub children: Vec<Node>,
}

impl Node {
    /// A node of `kind` with `key` and nothing else.
    #[must_use]
    pub fn empty(kind: &str, key: &str) -> Self {
        Self {
            kind: kind.to_owned(),
            key: key.to_owned(),
            ..Self::default()
        }
    }

    /// The node at `path` (keys from this node's children down), if there is one.
    #[must_use]
    pub fn at(&self, path: &[String]) -> Option<&Self> {
        let mut node = self;
        for key in path {
            node = node.children.iter().find(|child| child.key == *key)?;
        }
        Some(node)
    }

    /// The node at `path`, to change it.
    pub fn at_mut(&mut self, path: &[String]) -> Option<&mut Self> {
        let mut node = self;
        for key in path {
            node = node.children.iter_mut().find(|child| child.key == *key)?;
        }
        Some(node)
    }

    /// The node whose key is `key`, anywhere under this one (this one included); the first
    /// found, depth first.
    #[must_use]
    pub fn find(&self, key: &str) -> Option<&Self> {
        if self.key == key {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(key))
    }

    /// Every node of `kind` under this one (this one included), in drawing order.
    #[must_use]
    pub fn of_kind(&self, kind: &str) -> Vec<&Self> {
        let mut out = Vec::new();
        let mut at = vec![self];
        while let Some(node) = at.pop() {
            if node.kind == kind {
                out.push(node);
            }
            at.extend(node.children.iter().rev());
        }
        out
    }

    /// The first node of `kind` under this one (this one included), in drawing order.
    #[must_use]
    pub fn first_of_kind(&self, kind: &str) -> Option<&Self> {
        self.of_kind(kind).into_iter().next()
    }

    /// How many nodes the tree holds, this one included.
    #[must_use]
    pub fn count(&self) -> usize {
        1usize.saturating_add(self.children.iter().map(Self::count).sum::<usize>())
    }
}

/// A resource a node shows or an event carries: its id in the room, and its type.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ResourceRef {
    pub id: String,
    pub ty: String,
}

impl ResourceRef {
    /// The id the resource is named by.
    #[must_use]
    pub fn id_string(&self) -> String {
        self.id.clone()
    }
}

/// Who acted, what the workspace calls them, and the colour it paints them in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub id: tilo_actions::Actor,
    pub name: String,
    /// The presence palette slot the workspace paints them in: their chosen colour, else the one
    /// who they are gives them. `None` where the sender does not know the workspace's members,
    /// and the window derives it from `id` by the same rule.
    #[serde(default)]
    pub hue: Option<u8>,
    /// The picture the workspace shows for them, as the address a face reads its bytes from (a
    /// `data:` or `tilo-blob://` URL). `None` shows their initials.
    #[serde(default)]
    pub picture: Option<String>,
}

/// A value a node holds: the language's values as a view shows them. Formatting (a date the
/// person's way, a number with their separators) is the host's, so values travel as they are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Unit,
    Int(i64),
    Float(f64),
    Bool(bool),
    Text(String),
    List(Vec<Value>),
    Opt(Option<Box<Value>>),
    /// A case of an enum, by name.
    Enum(String),
    /// A case of an enum whose cases carry fields, by name, with its fields by name: a
    /// drawing's `arc`.
    Case {
        case: String,
        fields: Vec<(String, Value)>,
    },
    Ref(ResourceRef),
    Actor(Actor),
    /// Rich text, with how each reference in it reads for the person reading it.
    Rich(rich::RichText),
    /// What a failed or refused part of a view shows.
    Error(String),
    /// A map's entries, each key once, in key order.
    Map(Vec<(Value, Value)>),
    /// An action offered to the person: how a control shows it, and the event of its node
    /// that choosing it fires.
    Action(Offered),
    /// A picture: where its bytes are read from, and what it says to assistive technology.
    Picture(Picture),
    /// A file a person handed the window (dropped on it, or chosen): what it is called, its
    /// media type, its size and the content address its bytes are at.
    File(File),
    /// A record a view names: what refers to it, and how it reads for the person now.
    Link {
        reference: String,
        title: String,
    },
}

/// A file a node hands over ([`Value::File`]): its name, media type, size and content address.
pub use tilo_ui_graph::component::File;
/// An action a node offers ([`Value::Action`]), as the toolkit holds one.
pub use tilo_ui_graph::component::Offered;
/// A picture a node shows ([`Value::Picture`]): its address, and its accessible name.
pub use tilo_ui_graph::component::Picture;

/// The description of the component a node of `kind` is of (`ui.BlockEditor`): what its props
/// are, which is the one list of them a host reads a node's values by.
#[must_use]
pub fn description(kind: &str) -> Option<&'static tilo_ui_graph::component::Description> {
    tilo_ui_graph::component::catalogue().get(kind.strip_prefix("ui.")?)
}

/// The type a described component's prop takes, as the catalogue declares it.
pub use tilo_ui_graph::component::Type as PropType;

impl Value {
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    #[must_use]
    pub fn some(value: Self) -> Self {
        Self::Opt(Some(Box::new(value)))
    }
}

/// What a bound control edits, as the host needs to show and announce it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    /// The record it edits, by the id its app publishes it under, and the field; `None` for the
    /// view's own state.
    pub field: Option<(String, String)>,
    /// The kind its app publishes that record as (`tl.so.tilo.notes.Note`), when it edits
    /// one: with the record, what names the place a control edits however the window composes
    /// around it, as an action on the record is named. Every field is written, `None` included:
    /// the batch is postcard, which cannot skip one.
    pub kind: Option<String>,
    /// What it is called, for assistive technology.
    pub name: String,
}

impl Binding {
    /// The resource (by id) and field it edits, when it edits one.
    #[must_use]
    pub fn field(&self) -> Option<(&str, &str)> {
        self.field
            .as_ref()
            .map(|(target, field)| (target.as_str(), field.as_str()))
    }
}

/// An event a node's view gave it. What it does is the app's: the host reports the event by
/// the node's key and name, and the app applies the action reference its view attached. The
/// host knows only, when that action toggles a field of a resource (`pin` toggles `pinned`),
/// which, so a header does not repeat a control that stands for it; and which action on which
/// resource it runs, so a menu the system completes does not offer it twice.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub toggles: Option<(String, String)>,
    /// What the event runs, when it runs an action on a resource.
    pub invokes: Option<Invocation>,
}

/// An action one event runs, by the address the API runs it by: the resource and the action as
/// the app publishes it there. That address is what the control says it does: nothing the window
/// composes around it and no language changes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invocation {
    /// The resource the action runs on, by the id the app publishes it under.
    pub resource: String,
    /// What tells controls of one action apart, where the view gives them different arguments
    /// that say what they do (an answer to a question: `approve` or `decline`). It stands
    /// between the resource and the action in the identity, so a caller that names a control by
    /// what it does reaches the one it means, and the action stays the address's end. Every field
    /// is written, `None` included: the batch is postcard, which cannot skip one.
    #[serde(default)]
    pub key: Option<String>,
    /// The action as the app publishes it there (`new_note`).
    pub action: String,
    /// The call a press of the control makes, as the interpreter that laid the view out reads it:
    /// the action's address and the arguments the drawn view gives it, as JSON
    /// ([`tilo_actions::remote::press_arguments::PressArguments`]). The press a person signs at
    /// the control is for that call alone. `None` where the view gives the action something only
    /// the moment of the press says, which no press is signed for.
    pub press: Option<String>,
    /// The press fires the control's whole event, of which `action` is the first step
    /// (`answer(t, draft).then(set(draft, ""))`): the control names that action so a person, an
    /// agent or a reader finds it, and the window neither binds the press to it nor hands it
    /// over as its call. The view runs the event, every step of it.
    pub whole: bool,
}

/// One change of a level's tree, against the tree the ones before it left. Paths are keys from
/// the root's children down; the root is the empty path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Patch {
    /// The root itself changed kind or key: the tree anew.
    SetRoot(Node),
    Insert {
        parent: Vec<String>,
        index: u32,
        node: Node,
    },
    Remove {
        parent: Vec<String>,
        key: String,
    },
    Move {
        parent: Vec<String>,
        key: String,
        to: u32,
    },
    SetProp {
        path: Vec<String>,
        name: String,
        value: Option<Value>,
    },
    SetBinding {
        path: Vec<String>,
        binding: Option<Binding>,
    },
    SetEvent {
        path: Vec<String>,
        event: String,
        action: Option<Event>,
    },
    SetAnchor {
        path: Vec<String>,
        anchor: Option<String>,
    },
    /// Part of a list prop replaced in place: `remove` items from `at` on taken out and
    /// `insert` put there. A long list (a collection's items) changes by what changed, never
    /// sent whole again.
    SpliceProp {
        path: Vec<String>,
        name: String,
        at: u32,
        remove: u32,
        insert: Vec<Value>,
    },
}

/// Why `apply` could not take a patch: it names a node the tree does not have.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a patch names a node the tree does not have")]
pub struct Unapplied;

impl Patch {
    /// Apply this patch to `root`.
    pub fn apply(self, root: &mut Node) -> Result<(), Unapplied> {
        match self {
            Self::SetRoot(node) => *root = node,
            Self::Insert {
                parent,
                index,
                node,
            } => {
                let parent = root.at_mut(&parent).ok_or(Unapplied)?;
                let index = usize::try_from(index)
                    .unwrap_or(usize::MAX)
                    .min(parent.children.len());
                parent.children.insert(index, node);
            }
            Self::Remove { parent, key } => {
                let parent = root.at_mut(&parent).ok_or(Unapplied)?;
                let at = parent
                    .children
                    .iter()
                    .position(|child| child.key == key)
                    .ok_or(Unapplied)?;
                parent.children.remove(at);
            }
            Self::Move { parent, key, to } => {
                let parent = root.at_mut(&parent).ok_or(Unapplied)?;
                let at = parent
                    .children
                    .iter()
                    .position(|child| child.key == key)
                    .ok_or(Unapplied)?;
                let moved = parent.children.remove(at);
                let to = usize::try_from(to)
                    .unwrap_or(usize::MAX)
                    .min(parent.children.len());
                parent.children.insert(to, moved);
            }
            Self::SetProp { path, name, value } => {
                let node = root.at_mut(&path).ok_or(Unapplied)?;
                match value {
                    Some(value) => {
                        node.props.insert(name, value);
                    }
                    None => {
                        node.props.remove(&name);
                    }
                }
            }
            Self::SetBinding { path, binding } => {
                root.at_mut(&path).ok_or(Unapplied)?.binding = binding;
            }
            Self::SetEvent {
                path,
                event,
                action,
            } => {
                let node = root.at_mut(&path).ok_or(Unapplied)?;
                match action {
                    Some(action) => {
                        node.events.insert(event, action);
                    }
                    None => {
                        node.events.remove(&event);
                    }
                }
            }
            Self::SetAnchor { path, anchor } => {
                root.at_mut(&path).ok_or(Unapplied)?.anchor = anchor;
            }
            Self::SpliceProp {
                path,
                name,
                at,
                remove,
                insert,
            } => {
                let node = root.at_mut(&path).ok_or(Unapplied)?;
                let Some(Value::List(items)) = node.props.get_mut(&name) else {
                    return Err(Unapplied);
                };
                let at = usize::try_from(at).map_err(|_| Unapplied)?;
                let end = at
                    .checked_add(usize::try_from(remove).map_err(|_| Unapplied)?)
                    .filter(|end| *end <= items.len())
                    .ok_or(Unapplied)?;
                items.splice(at..end, insert);
            }
        }
        Ok(())
    }
}

/// A change of a virtual list's rows, against the rows the ones before it left.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RowChange {
    Inserted {
        index: u32,
        key: String,
    },
    Removed {
        index: u32,
    },
    Moved {
        from: u32,
        to: u32,
    },
    /// A rendered row shows something else now: boxed, as one row is far larger than the index
    /// changes beside it.
    Changed {
        row: Box<Node>,
    },
    /// The list was replaced as a whole: its rows are read anew.
    Reset,
}

/// Words the window says: a phrase of the platform's catalogue (the host says it in the
/// person's language), or text the app made (an error, an action's label).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Words {
    Phrase {
        id: String,
        args: Vec<(String, String)>,
    },
    Plain(String),
}

impl Words {
    #[must_use]
    pub fn phrase(id: &str) -> Self {
        Self::Phrase {
            id: id.to_owned(),
            args: Vec::new(),
        }
    }
}

/// What kind of notice the window shows: the tone its icon and colour take.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoticeKind {
    Info,
    Error,
    Success,
    Warning,
}

/// What brings the window's content column to the front of a narrow window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Front {
    /// What the person did last: a click slides it in, a key lands it.
    Input,
    /// An agent, a script or a search hit: it lands at once.
    Action,
}

/// The Ask bar: trusted chrome naming who asks for what.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    /// The action, as its package names it.
    pub action: String,
    /// Who asks.
    pub invoker: String,
}

/// A person's answer to the Ask bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answer {
    Allow,
    Decline,
    Always,
}

/// An action waiting for its arguments: the form the window shows for what the invocation still
/// needs. The app derives its fields from the action's parameters (each control from the
/// parameter's type), keeps what the person typed as their lens state, and checks each value as
/// the action takes it; the window presents the fields (a sheet over the window, a popover at the
/// control it came from, a sheet from the foot of a narrow window) with the title, submit and
/// cancel, and reports edits by field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent facet the app decides about its form"
)]
pub struct Form {
    /// Which form: edits and answers name it, so ones for a form that closed are dropped.
    pub id: u64,
    /// The action, as its label names it ("Share…").
    pub title: String,
    /// The submit button's label: the action's label without its ellipsis ("Share").
    pub submit: String,
    /// The action takes something away: the submit button is destructive.
    pub destructive: bool,
    /// Every argument parses as its type: submit can be taken.
    pub ready: bool,
    /// Why the action refused the last submit, when that names no field.
    pub error: Option<String>,
    /// The control that ran the action, by level and key: a popover form is anchored to it.
    pub from: Option<(Level, String)>,
    /// Each field's control in `tree` by key, in order, with the text it holds now (what the
    /// person typed, else the default): the window shows it when the form opens.
    pub fields: Vec<(String, String)>,
    /// The call submitting the form makes, as JSON
    /// ([`tilo_actions::remote::press_arguments::PressArguments`]): what the control that ran
    /// the action gave it, and each field by its key in `fields`, whose text the person's submit
    /// signs. `None` for an action no press of the app's runs; a field no press carries (a
    /// secret, a person typed out) fills no call, so its submit is no press.
    pub press: Option<String>,
    /// Every field is short (one line, a switch or a choice): a popover can hold them.
    pub short: bool,
    /// The controls whose choice answers the form by itself, by key: a form's quick choices,
    /// where a pick says everything the form asks, so one tap is one answer.
    pub answers: Vec<String>,
    /// Offer the submit button: a form whose quick choices answer it needs none until the
    /// person is on the way in by hand, so its footer stands as Cancel alone.
    pub confirm: bool,
    /// The fields, laid out: a tree of the same components and content nodes views send.
    pub tree: Node,
}

/// What an app sends its window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToUi {
    /// The window shows the platform's loading state until a level opens.
    Loading,
    /// A level opened (or opened anew): its view's tree, without the rows of its virtual lists,
    /// and the resource it shows. A detail opening with `front` comes to the front of a narrow
    /// window. `capture_protected` says the view declares `protect capture`: wherever it is
    /// shown, a capture or a stream leaves it out.
    Open {
        level: Level,
        target: ResourceRef,
        tree: Node,
        front: Option<Front>,
        capture_protected: bool,
    },
    /// The detail level closed.
    Close,
    /// A level's page comes to the front of a narrow window. When the window draws the item its
    /// own view shows in place (a tree beside what it shows), `shows` is that item and the press
    /// that showed it: what the person types after that press belongs to it.
    Front {
        front: Front,
        shows: Option<(u64, ResourceRef)>,
    },
    /// The runtime's patches to a level's tree.
    Patch { level: Level, patches: Vec<Patch> },
    /// What the bound control `key` shows now. `acked` is the last of its splices the app took:
    /// the host keeps what the person typed after it.
    Bound {
        level: Level,
        key: String,
        value: Value,
        acked: u64,
    },
    /// Rows of the virtual list `list` (its key in the level): how many it has, the keys of
    /// those from `start` on, and those of them rendered.
    Rows {
        level: Level,
        list: String,
        len: u32,
        start: u32,
        keys: Vec<String>,
        rows: Vec<Node>,
    },
    /// What changed of a virtual list's rows, and how many it has now.
    RowsChanged {
        level: Level,
        list: String,
        len: u32,
        changes: Vec<RowChange>,
    },
    /// The view calls of a level that read the space layout gives them, by the keys of their
    /// `fragment`s: what the window measures, so each runs again with the size it was given,
    /// live, and no view that reads none costs a measure. The root view's own is the level's,
    /// which the window tells anyway. Sent when the set changes.
    Spaces { level: Level, keys: Vec<String> },
    Notice {
        words: Words,
        kind: NoticeKind,
        /// The notice offers Undo.
        undo: bool,
    },
    /// The app opened `target` without moving the window, for a call nobody pressed here: the
    /// notice says so in `words`, and its Show sends [`ToApp::Open`] of `target`.
    Opened { words: Words, target: ResourceRef },
    /// The Ask bar, or none.
    Ask(Option<Ask>),
    /// The form of an action waiting for its arguments, or none: it closed (submitted,
    /// cancelled, or the action ran).
    Form(Option<Box<Form>>),
    /// Someone asked to see the window ("Show this window"): it comes forward.
    Activate,
    /// A change mark was activated: show what the task run `run` (its group,
    /// `runtime_collab::task_run_group`) did, where the system keeps its log.
    ShowRun { run: String },
    /// The app ran the first `fired` presses the window sent (`ToApp::Fire`), and sent what
    /// they opened before this. What the person typed after a press goes to the app once it
    /// ran it, into the field focused then.
    Took { fired: u64 },
    /// What changed of the actions the app offers the person at this window, as their command
    /// palette lists them: the change of its published surface the broker takes (a
    /// `SurfaceDelta`, JSON), so each action's description crosses once per resource type
    /// and a resource as its address and what differs for it. Bytes, not a byte at a time: the
    /// first one holds every shape.
    Actions(#[serde(with = "serde_bytes")] Vec<u8>),
    /// The language the window reads in now (`de-DE`): the person chose another in Settings while
    /// it is open. Its own chrome relabels in it, as the app's words the app sends do.
    Speak(String),
    /// What the app's connection heard of the people at the app, which the window shows as a
    /// window with a connection of its own does: the member list, a step of an agent's action.
    /// Carried as the JSON the window's toolkit reads it as.
    Heard(#[serde(with = "serde_bytes")] Vec<u8>),
    /// Whether the window shows the history of what it shows now ([`ToApp::History`]): its bar's
    /// History control stands open while it does. Back, or opening something else, closes it.
    History(bool),
    /// Whether Undo and Redo at this window would take back or bring back a step of the person's,
    /// as the instance's record history says: what the window's Edit actions stand as available.
    /// Sent when it changes, so a window that was never told offers neither.
    Undoable { undo: bool, redo: bool },
    /// Ask the window's page engine to do something, as the app's page actions do: `request` is
    /// the page's own request, encoded (`tilo_webview`'s page protocol), which the window runs
    /// on the engine it holds for this window and answers with [`ToApp::PageAnswer`].
    Page {
        request_id: u32,
        #[serde(with = "serde_bytes")]
        request: Vec<u8>,
    },
    /// The places a playback plays, as the app's `outputs` Collection stands now: JSON, one item
    /// per place with the Collection item's id and the `Output` type's fields. The window process
    /// plays them on the computer's sound devices and casts to a receiver (`tilo-media`'s
    /// playback bridge); it is sent only when the Collection changed.
    Outputs(#[serde(with = "serde_bytes")] Vec<u8>),
    /// The pictures of the system's call the window shows: every picture the app's view shows now
    /// as a tile (`shown`, so a tile whose person stopped showing forgets its last frame), and the
    /// pictures the call delivered since the last message. The window decodes them where it draws
    /// (`ui::live_pictures`), which is what a call's tile reads.
    CallPictures {
        shown: Vec<CallShown>,
        pictures: Vec<CallPicture>,
    },
    /// Where the keyboard goes, as the app asks: `Some(key)` moves it to the control with that
    /// test id, `None` ends its place in an editor (the `blur()` a view applies), as closing the
    /// editor does. The window answers through the same focus request a widget builds with.
    Focus { key: Option<String> },
    /// The app closes its window (the `close()` a view applies, as a terminal whose shell exited
    /// does): it goes as the person closing it does.
    CloseWindow,
    /// Carry out the layout's action `action` with `argument` (its JSON) on the desktop the
    /// device shows this window on ([`ToApp::Desktop`]), as the person it shows the window to: a
    /// shell's Close of a window, its launcher's Open, a drag that moves or sizes one. The device
    /// runs it as that person, as their own session would, never as the app.
    Desktop { action: String, argument: String },
    /// How the save of the person's changes stands: the window's bar says one still under way,
    /// one the store took, and one it refused, which offers to try again
    /// ([`ToApp::SaveAgain`]) until it lands.
    Save(SaveStatus),
    /// The instance did not start, and why, as the session that refused it said: the window
    /// shows that in place of the view it waited for, and nothing more arrives on its connection.
    NotStarted(String),
    /// The workspace's own emoji as the app's connection reads them, sent whenever they or what
    /// the person may do with them change: a window with no connection of its own draws `:name:`
    /// with them and offers them in its emoji picker, as a window that reads the record itself
    /// does. `may_add` is what the person's device says of adding one: the picker offers it only
    /// then.
    Emoji {
        emoji: Vec<ShownEmoji>,
        may_add: bool,
    },
    /// How the person's last add of an emoji ([`ToApp::AddEmoji`]) went: added under the name it
    /// was given, or why not, in the person's words.
    EmojiAdded(Result<String, String>),
    /// The device-local document this page engine serves, or a second one the shell
    /// should open beside it. Only the item id goes to the shell.
    PageItem { item: String, beside: bool },
    /// An action on the page, with the actor its host admitted. Keep the attribution
    /// separate from the request the app wrote. Appending a variant leaves existing
    /// postcard discriminants, including the unnamed [`Self::Page`], intact.
    PageFor {
        request_id: u32,
        invoker: PageInvoker,
        #[serde(with = "serde_bytes")]
        request: Vec<u8>,
    },
    /// After a device service restart, identify the retained document and
    /// its verified owner without invoking any of the app's opening actions.
    ResumePage { item: String, invoker: PageInvoker },
    /// A change of a shell grid shown in this instance's window.
    Terminal {
        session: String,
        #[serde(with = "serde_bytes")]
        frame: Vec<u8>,
    },
}

/// How far the broker admitted this particular request. This is never decoded
/// from the JSON that the app supplied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageAccess {
    /// Only the page outline, changes, field review and activity log.
    Inspect,
    /// A call admitted for changes, or a local action of the window's person.
    Operate,
    /// The host matched and consumed the answer to one system question.
    AnswerPrompt,
}

/// What the window needs to know of one page request. No credentials,
/// approvals or standing grants travel with the actor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageInvoker {
    pub actor: tilo_actions::Actor,
    pub access: PageAccess,
    /// The host verified a direct action of this window's own local person.
    pub local_owner: bool,
    /// The public key and certificate label where the host verified another device.
    /// Both strings are written, even an empty label, as required by postcard.
    pub device: Option<(String, String)>,
}

/// One of the workspace's emoji as a window is sent it ([`ToUi::Emoji`]): its name, without
/// colons, and its picture, a PNG or WebP the size of an emoji.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownEmoji {
    pub name: String,
    #[serde(with = "serde_bytes")]
    pub picture: Vec<u8>,
}

/// The most emoji one [`ToUi::Emoji`] carries: what a workspace keeps
/// (`tilo_workspace_emoji::MAX_EMOJI`).
pub const MAX_EMOJI: usize = 250;

/// The largest an emoji's picture is (`tilo_workspace_emoji::MAX_IMAGE_BYTES`).
pub const MAX_EMOJI_PICTURE_BYTES: usize = 12_000;

/// How a save of the person's changes stands ([`ToUi::Save`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveStatus {
    /// A change of the person's is being written, and the store has not taken it yet.
    Saving,
    /// The store took the last change; nothing of the person's is unsaved.
    Saved,
    /// The store refused the last change, and the app keeps the act that made it for their
    /// Retry. The text says why, in the person's words; empty where the reason is none of
    /// theirs to read, and the window says only that the change is not stored yet.
    Failed(String),
}

/// Which of a person's pictures a call tile shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallPictureSource {
    Camera,
    Screen,
}

/// One picture a view's call tiles show: a person's camera or the screen they share.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallShown {
    /// The person, as the workspace names them (their root key, lowercase hex).
    pub person: String,
    pub source: CallPictureSource,
}

/// One picture the call delivered for a tile: the tilo-video/1 object of a person's camera or
/// screen, as the call received it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallPicture {
    /// The person it shows.
    pub person: String,
    /// The stream it belongs to: one participation's source, for as long as that participation
    /// lasts. A person on two devices, or back after leaving, is another stream; a decoder starts
    /// over with each.
    pub stream: String,
    pub source: CallPictureSource,
    /// The tilo-video/1 object: header and access unit.
    #[serde(with = "serde_bytes")]
    pub object: Vec<u8>,
}

/// The most pictures one [`ToUi::CallPictures`] carries, and the most a tile set shows: what a
/// call view draws at once (`tilo_actions::remote::native_media::MAX_SHOWN`).
pub const MAX_CALL_PICTURES: usize = 64;

/// The largest a [`CallPicture`]'s object is: one coded picture of a call
/// (`tilo_actions::remote::native_media::MAX_PICTURE_BYTES`).
pub const MAX_CALL_PICTURE_BYTES: usize = 512 * 1024;

/// The modifier keys held while the person pressed: what a tilolang press reads as
/// `host.Press`. `command` is Ctrl, or ⌘ on a Mac.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub shift: bool,
    pub command: bool,
    pub alt: bool,
}

/// Whose call an action the window asks its app to run is ([`ToApp::Invoke`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum InvokedBy {
    /// The person's press, by the input serial the window was handling as they made it: the
    /// host admits the call as theirs only where its compositor issued that serial to this
    /// window.
    Pressed(u32),
    /// No press: a call made while the window handled no input of the person's (a program's act
    /// on the window, an assistive technology's). It runs only once they say yes to it.
    Unproven,
}

/// What the person did, as the window tells its app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ToApp {
    /// The event `event` of the node `key` happened, carrying `value` when it carries one.
    Fire {
        level: Level,
        key: String,
        event: String,
        value: Option<Value>,
        /// The gesture the event is one part of, when the person's act made more than one change
        /// (a picture pasted into a document, and the app naming it): its action's change names
        /// it, as the edit that came with it does, so one undo takes both back. A uuid's text.
        gesture: Option<String>,
    },
    /// The checkbox or switch `key` of the view of `target` is now `checked`.
    ///
    /// An edit names the resource the level showed when the person made it: it applies to that
    /// resource, whatever the level shows by the time the app takes it.
    Toggle {
        level: Level,
        target: ResourceRef,
        key: String,
        checked: bool,
    },
    /// Text typed into the bound control `key` of the view of `target`: `delete` bytes at byte
    /// `at` replaced by `insert`, against `shown`, what the control showed. `seq` counts the
    /// control's splices. The app lays the change over the text the field holds by the time it
    /// takes it, which words another member wrote meanwhile may have changed: they stay, and the
    /// typing lands where it was typed among the words both hold.
    Splice {
        level: Level,
        target: ResourceRef,
        key: String,
        seq: u64,
        at: u32,
        delete: u32,
        insert: String,
        shown: String,
        /// When the window took the person's keystroke, in milliseconds since the Unix epoch,
        /// as its own clock reads: a run of typing is one undo step, and the store times the
        /// run by this rather than by when it writes each letter, which a busy machine can
        /// hold back far longer than the person waited. `None` from a window that does not say.
        taken_at: Option<u64>,
    },
    /// The bound control `key` of the view of `target`, which edits a value other than text (a
    /// number, a date), now holds `text`.
    Edit {
        level: Level,
        target: ResourceRef,
        key: String,
        text: String,
        /// As [`ToApp::Splice`]'s `taken_at`.
        taken_at: Option<u64>,
    },
    /// The bound rich-text control `key` of the view of `target` made the gesture `edits`: the
    /// value it was shown and the value it made. The runtime writes the difference into the
    /// field as splices of what the field holds by then, so a change another member made
    /// meanwhile stays, and records each change when the document records changes.
    EditRich {
        level: Level,
        target: ResourceRef,
        key: String,
        edits: rich::RichEdits,
        /// The gesture the edit is one part of, when the person's act made more than one change
        /// ([`ToApp::Fire`]'s `gesture`): both changes are one step of theirs.
        gesture: Option<String>,
        /// As [`ToApp::Splice`]'s `taken_at`.
        taken_at: Option<u64>,
    },
    /// The suggestion in the invocation card `key` was allowed or declined, as a window that drew
    /// answers on the card sends it. Only the system's confirm answers a call that asks a person,
    /// so an app refuses it; it keeps its place so an older window's messages still read.
    Resolve {
        level: Level,
        key: String,
        approve: bool,
    },
    /// A component presenting `resource` was activated: show it.
    Open {
        resource: ResourceRef,
    },
    /// A reference in rich text was activated: open what it refers to, `reference` being the
    /// `mention` mark's value (`tilo_reference::embed`).
    OpenReference {
        reference: String,
    },
    /// Back from the detail level.
    Back,
    /// The virtual list `list` shows the rows `start..end` now, the row `open` — its key —
    /// stands open into its item where it stands ([`ToUi::Rows`] answers with its document), and
    /// the person opened the menu of the row `menu`, which the app sends again with it.
    ///
    /// `store` is the identity of the window's store for that list, minted when the store is
    /// made: a list the window has just built asks with one no answer of the app's was rendered
    /// for, so every row of the range comes again rather than being left to a store that no
    /// longer exists.
    Rows {
        level: Level,
        list: String,
        start: u32,
        end: u32,
        open: Option<String>,
        menu: Option<String>,
        store: u64,
    },
    Answer(Answer),
    /// The field `field` (a key of [`Form::fields`]) of the form `form` now holds `text`: what
    /// was typed, a case or a resource chosen by its name or id, `true` or `false`.
    FormEdit {
        form: u64,
        field: String,
        text: String,
    },
    /// The form `form` was submitted.
    FormSubmit {
        form: u64,
    },
    /// The form `form` was closed without submitting: what was typed stays for next time.
    FormCancel {
        form: u64,
    },
    /// The person asked to take back their last step: Undo on a notice, or the window's undo
    /// (Ctrl+Z, Edit › Undo). The record's undo, the one undo there is: a field the person typed
    /// into keeps no history of its own beside it.
    Undo,
    /// The keyboard focus is in the bound control `key` of `level`, or in none.
    Focus {
        at: Option<(Level, String)>,
    },
    /// An input method is composing in the focused control, or stopped.
    Composing(bool),
    /// The modifier keys held with the pointer now, sent before the event they came with when
    /// they changed: a press with Shift adds to a selection, one with the command key toggles.
    Held(Held),
    /// Layout gave a view of `level` the space `width` by `height` of the window, in `rem` (the
    /// body text size after the person's setting): what its `space` reads (layout.md, "Responding
    /// to space"). `key` is the view call's `fragment`, as [`ToUi::Spaces`] named it, or empty for
    /// the level's own root. `rem` is that body text size in logical pixels, which a view computes
    /// a place in pixels from (a card it keeps where the person dropped it).
    Space {
        level: Level,
        key: String,
        width: f32,
        height: f32,
        rem: f32,
    },
    /// The person asked to bring back what their last undo took back: the window's redo
    /// (Ctrl+Shift+Z, Edit › Redo). The mirror of [`ToApp::Undo`].
    Redo,
    /// The person chose the action `address` from the window's command palette, with the
    /// argument the palette collected: the app runs it as the person's own step.
    Invoke {
        address: ActionAddress,
        argument: Option<String>,
        /// Whose call it is.
        by: InvokedBy,
    },
    /// The person asked to save the changes the workspace has not taken yet again
    /// ([`ToUi::Save`]): the app runs once more the change the store refused.
    SaveAgain,
    /// The window bar's History control was pressed: show the system's history of the resource
    /// the window shows (`open`), or close it and show the resource again.
    History {
        open: bool,
    },
    /// What the person does from now on serves `call`, the invocation they signed for it, as the
    /// member `invoker` names (a stamp's invoker): each change it makes keeps the call, for the
    /// holders that check it. An empty call ends it: what follows is the window's own. A window
    /// shown on a web page sends it around each of its reader's acts. The call is carried as its
    /// JSON, as its argument is.
    Serving {
        #[serde(with = "serde_bytes")]
        call: Vec<u8>,
        invoker: Option<String>,
    },
    /// What became of the page request [`ToUi::Page`] asked for: the page's own answer, encoded,
    /// or a refusal. A page that is gone answers too, so a waiting action is never left waiting.
    PageAnswer {
        request_id: u32,
        #[serde(with = "serde_bytes")]
        answer: Vec<u8>,
    },
    /// The window's page started or stopped waiting on the person's yes (a site asking for the
    /// camera, a download it offers, a server's sign-in, a request kept from leaving): the
    /// engine's prompt, encoded (`tilo_page_engine::codec::prompt_json`). The app raises one as
    /// its call of its own action, which the system keeps as an asked record, and withdraws that
    /// call once the page no longer waits.
    PagePrompt {
        #[serde(with = "serde_bytes")]
        prompt: Vec<u8>,
    },
    /// The layout of the desktop the device shows this window on, as the person it shows the
    /// window to reads it there: the layout's `read` answer, as its JSON. A shell shown where no
    /// session runs it (a web page of the workspace's desktop) is handed its layout this way, as
    /// a session hands its own shell the layout it keeps.
    Desktop {
        layout: String,
    },
    /// The window refused something the app sent and holds no view it can trust: the app sends
    /// each level it shows again whole ([`ToUi::Open`]), as it sends a window it opens, with its
    /// lists' rows and its bound values. Patches are made against what the app last sent, so a
    /// window that left one out can only come back by taking the whole view anew.
    Resend,
    /// The input serial of the person's press, sent before the event it came with when it
    /// changed: a call the app makes for that event names it, and the host admits it as the
    /// person's own only where its compositor issued that serial to this window, once. None
    /// before an event no press of theirs made (a program's act on the window, an assistive
    /// technology's): a call it makes names no press.
    Pressed(Option<u32>),
    /// One word of the window's person in the app's workspace (where their caret stands in a
    /// field, what they select), as a window with no connection of its own says it: the app says
    /// it on its own connection, where the device checks it is the app's and whose it is. The
    /// word's JSON (`collab_types::presence::Said`).
    Said(#[serde(with = "serde_bytes")] Vec<u8>),
    /// The bound rich-text control `key` of the view of `target` changed the words of one
    /// paragraph, as typing does, after the gesture it last sent the app of the control
    /// ([`ToApp::EditRich`] or this): in that gesture's paragraph `block`, `delete` characters at
    /// character `at` gave way to `insert`, and the paragraph's marks are now `marks`. The app
    /// takes it as the gesture from the value that one made to the value this makes, so a key
    /// costs what it changed, never the paragraph it changed, and a run of them waiting for the
    /// app is one change of the field.
    SpliceRich {
        level: Level,
        target: ResourceRef,
        key: String,
        block: u32,
        at: u32,
        delete: u32,
        insert: String,
        marks: Vec<rich::Mark>,
        /// As [`rich::RichEdits::record`].
        record: bool,
        /// As [`rich::RichEdits::accepted`].
        accepted: bool,
        /// As [`ToApp::EditRich`]'s `gesture`.
        gesture: Option<String>,
        /// As [`ToApp::Splice`]'s `taken_at`.
        taken_at: Option<u64>,
    },
    /// The person added `picture`, made the size of an emoji, as one of the workspace's emoji: the
    /// app calls the record's own action for them, and answers how it went
    /// ([`ToUi::EmojiAdded`]). It is named `name`; with `after_file`, `name` is the name of the
    /// file the picture came from, and the emoji takes a free name made from it.
    AddEmoji {
        name: String,
        after_file: bool,
        #[serde(with = "serde_bytes")]
        picture: Vec<u8>,
    },
    /// The person removed the workspace's emoji `name`: their own, or anyone's where the
    /// workspace lets them moderate.
    RemoveEmoji {
        name: String,
    },
    /// The same window accepted the host's view of this existing page.
    /// Only a host waiting for this exact item can finish a recovery.
    PageResumed {
        item: String,
    },
    /// Input for a shell the instance opened and still shows.
    Terminal {
        session: String,
        #[serde(with = "serde_bytes")]
        input: Vec<u8>,
    },
}

impl ToApp {
    /// This message with `taken_at`, the moment the window took the person's keystroke, on the
    /// typing it carries ([`ToApp::Splice`]'s `taken_at` and the edits beside it): every other
    /// message is as it came.
    #[must_use]
    pub fn with_taken_at(self, taken_at: Option<u64>) -> Self {
        match self {
            ToApp::Splice {
                level,
                target,
                key,
                seq,
                at,
                delete,
                insert,
                shown,
                ..
            } => ToApp::Splice {
                level,
                target,
                key,
                seq,
                at,
                delete,
                insert,
                shown,
                taken_at,
            },
            ToApp::Edit {
                level,
                target,
                key,
                text,
                ..
            } => ToApp::Edit {
                level,
                target,
                key,
                text,
                taken_at,
            },
            ToApp::EditRich {
                level,
                target,
                key,
                edits,
                gesture,
                ..
            } => ToApp::EditRich {
                level,
                target,
                key,
                edits,
                gesture,
                taken_at,
            },
            ToApp::SpliceRich {
                level,
                target,
                key,
                block,
                at,
                delete,
                insert,
                marks,
                record,
                accepted,
                gesture,
                ..
            } => ToApp::SpliceRich {
                level,
                target,
                key,
                block,
                at,
                delete,
                insert,
                marks,
                record,
                accepted,
                gesture,
                taken_at,
            },
            other => other,
        }
    }
}

/// Largest batch either side sends or accepts.
pub const MAX_BATCH_BYTES: usize = 16 << 20;

/// Largest page request or answer one message carries: a page's reading, its outline and a
/// picture of it fit, and nothing a page could say grows a window without bound.
pub const MAX_PAGE_BYTES: usize = 8 << 20;

/// One frame's messages as the bytes a transport carries.
///
/// # Errors
/// The messages encode to more than [`MAX_BATCH_BYTES`].
pub fn encode_batch<T: Serialize>(messages: &[T]) -> Result<Vec<u8>, WireError> {
    let mut bytes = Vec::with_capacity(64);
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    let bytes = postcard::to_extend(messages, bytes).map_err(|_| WireError::Malformed("batch"))?;
    if bytes.len() > MAX_BATCH_BYTES {
        return Err(WireError::OverLimit("batch size"));
    }
    Ok(bytes)
}

/// The messages of a batch, read once into the receiver's memory.
///
/// # Errors
/// The bytes are no batch of this version, or are over [`MAX_BATCH_BYTES`].
pub fn decode_batch<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<Vec<T>, WireError> {
    if bytes.len() > MAX_BATCH_BYTES {
        return Err(WireError::OverLimit("batch size"));
    }
    let (version, body) = bytes.split_at_checked(2).ok_or(WireError::Truncated)?;
    if version != VERSION.to_le_bytes() {
        return Err(WireError::Malformed("batch version"));
    }
    let (messages, rest) =
        postcard::take_from_bytes(body).map_err(|_| WireError::Malformed("batch"))?;
    if !rest.is_empty() {
        return Err(WireError::Malformed("bytes after a batch"));
    }
    Ok(messages)
}

/// What carries one side's batches to the other: a queue in one process, a socket and ring
/// between processes, `postMessage` between a page and a worker. At most one batch a frame.
pub trait Transport {
    /// Hand `batch` to the other side.
    fn send(&mut self, batch: Vec<u8>) -> Result<(), WireError>;

    /// The next batch the other side sent, when one waits.
    fn recv(&mut self) -> Result<Option<Vec<u8>>, WireError>;

    /// Wait until the other side sends something, or its end closes. `Ok(false)` where this
    /// transport cannot wait: its other end runs on this thread, so only a turn of it delivers
    /// anything. A transport to another process waits.
    ///
    /// # Errors
    /// The connection failed or closed while waiting.
    fn wait(&mut self) -> Result<bool, WireError> {
        Ok(false)
    }

    /// Whether something sent waits for the other side to make room for it. It goes on this
    /// end's next send, receive or wait, so a host whose window sends nothing more wakes the
    /// window once the connection can take it, rather than leaving it until the person acts again.
    fn waits_for_room(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(key: &str, value: &str) -> Node {
        let mut node = Node::empty("ui.Text", key);
        node.props.insert("value".to_owned(), Value::text(value));
        node
    }

    #[test]
    fn patches_apply_by_key_and_refuse_a_node_the_tree_lacks() {
        let mut root = Node::empty("stack", "s");
        root.children = vec![text("a", "1"), text("b", "2")];
        Patch::Insert {
            parent: Vec::new(),
            index: 0,
            node: text("n", "0"),
        }
        .apply(&mut root)
        .expect("applies");
        Patch::Move {
            parent: Vec::new(),
            key: "b".to_owned(),
            to: 1,
        }
        .apply(&mut root)
        .expect("applies");
        Patch::SetProp {
            path: vec!["a".to_owned()],
            name: "value".to_owned(),
            value: Some(Value::text("3")),
        }
        .apply(&mut root)
        .expect("applies");
        let keys: Vec<&str> = root.children.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["n", "b", "a"]);
        assert_eq!(
            root.find("a").and_then(|a| a.props.get("value")),
            Some(&Value::text("3"))
        );
        assert_eq!(
            Patch::Remove {
                parent: vec!["nowhere".to_owned()],
                key: "a".to_owned()
            }
            .apply(&mut root),
            Err(Unapplied)
        );
    }

    #[test]
    fn a_batch_reads_back_as_it_was_sent_and_scribbles_are_refused() {
        let batch = vec![
            ToUi::Open {
                level: Level::Root,
                target: ResourceRef {
                    id: "doc".to_owned(),
                    ty: "notes.Notebook".to_owned(),
                },
                tree: text("t", "Notes"),
                front: None,

                capture_protected: false,
            },
            ToUi::Patch {
                level: Level::Root,
                patches: vec![Patch::SetProp {
                    path: Vec::new(),
                    name: "value".to_owned(),
                    value: Some(Value::text("Ideas")),
                }],
            },
        ];
        let bytes = encode_batch(&batch).expect("encodes");
        let back: Vec<ToUi> = decode_batch(&bytes).expect("decodes");
        assert_eq!(back, batch);
        for cut in 0..bytes.len() {
            let truncated: Result<Vec<ToUi>, _> = decode_batch(&bytes[..cut]);
            assert!(truncated.is_err() || cut == bytes.len());
        }
        let mut other = bytes;
        other[0] = 9;
        assert!(decode_batch::<ToUi>(&other).is_err(), "another version");
    }

    #[test]
    fn rich_text_reads_back_as_it_was_sent_with_or_without_its_parts() {
        let reference = r#"{"app":"a.b","id":"t1","kind":"a.task"}"#;
        let rich = |marks: Vec<rich::Mark>, embeds: Vec<rich::Embed>| rich::RichText {
            blocks: vec![rich::Block {
                kind: "paragraph".to_owned(),
                text: "see Fix it".to_owned(),
                marks,
                attrs: std::collections::BTreeMap::new(),
            }],
            styles: std::collections::BTreeMap::default(),
            embeds,
        };
        let batch: Vec<ToUi> = [
            rich(Vec::new(), Vec::new()),
            rich(
                vec![rich::Mark {
                    start: 4,
                    end: 10,
                    name: "mention".to_owned(),
                    value: rich::Attr::Text(reference.to_owned()),
                }],
                vec![
                    rich::Embed {
                        reference: reference.to_owned(),
                        view: rich::InlineView::Resource {
                            title: "Fix the build".to_owned(),
                            icon: None,
                            detail: None,
                        },
                        preview: None,
                    },
                    rich::Embed {
                        reference: "u-ada".to_owned(),
                        view: rich::InlineView::Unreadable,
                        preview: None,
                    },
                ],
            ),
        ]
        .into_iter()
        .map(|value| ToUi::Patch {
            level: Level::Root,
            patches: vec![Patch::SetProp {
                path: Vec::new(),
                name: "value".to_owned(),
                value: Some(Value::Rich(value)),
            }],
        })
        .collect();
        let bytes = encode_batch(&batch).expect("encodes");
        assert_eq!(decode_batch::<ToUi>(&bytes).expect("decodes"), batch);
    }

    #[test]
    fn a_rich_inputs_edit_round_trips_empty_or_not() {
        let plain = rich::RichText {
            blocks: vec![rich::Block {
                kind: "paragraph".into(),
                text: "hi".into(),
                ..rich::Block::default()
            }],
            embeds: Vec::new(),
            styles: std::collections::BTreeMap::default(),
        };
        for now in [rich::RichText::default(), plain] {
            let edit = vec![ToApp::EditRich {
                level: Level::Root,
                target: ResourceRef {
                    id: "n1".into(),
                    ty: "Note".into(),
                },
                key: "draft".into(),
                edits: rich::RichEdits {
                    base: rich::RichText::default(),
                    now,
                    record: true,
                    accepted: false,
                },
                gesture: None,
                taken_at: None,
            }];
            let bytes = encode_batch(&edit).expect("encodes");
            assert_eq!(decode_batch::<ToApp>(&bytes).expect("decodes"), edit);
        }
    }

    #[test]
    fn maps_offered_actions_and_list_splices_round_trip_and_apply() {
        let who = |id: &str| {
            Value::Actor(Actor {
                id: tilo_actions::MemberId::person(id).into(),
                name: id.to_owned(),
                hue: None,
                picture: None,
            })
        };
        let reactions = Value::Map(vec![
            (Value::text("👍"), Value::List(vec![who("ada"), who("leo")])),
            (Value::text("🎉"), Value::List(vec![who("mia")])),
        ]);
        let offered = Value::List(vec![Value::Action(Offered {
            label: "Pin".to_owned(),
            icon: Some("pin".to_owned()),
            on: Some(false),
            event: "actions.0".to_owned(),
            ..Offered::default()
        })]);
        let item = |id: &str| {
            Value::Ref(ResourceRef {
                id: id.to_owned(),
                ty: "chat.Message".to_owned(),
            })
        };
        let mut node = Node::empty("ui.Reactions", "r");
        node.props.insert("reactions".to_owned(), reactions);
        node.props.insert("actions".to_owned(), offered);
        node.props.insert(
            "items".to_owned(),
            Value::List(vec![item("m1"), item("m3")]),
        );
        let splice = Patch::SpliceProp {
            path: Vec::new(),
            name: "items".to_owned(),
            at: 1,
            remove: 0,
            insert: vec![item("m2")],
        };
        let batch = vec![
            ToUi::Open {
                level: Level::Root,
                target: ResourceRef {
                    id: "c".to_owned(),
                    ty: "chat.Conversation".to_owned(),
                },
                tree: node.clone(),
                front: None,

                capture_protected: false,
            },
            ToUi::Patch {
                level: Level::Root,
                patches: vec![splice.clone()],
            },
        ];
        let bytes = encode_batch(&batch).expect("encodes");
        assert_eq!(decode_batch::<ToUi>(&bytes).expect("decodes"), batch);
        splice.apply(&mut node).expect("applies");
        assert_eq!(
            node.props.get("items"),
            Some(&Value::List(vec![item("m1"), item("m2"), item("m3")]))
        );
        let past_the_end = Patch::SpliceProp {
            path: Vec::new(),
            name: "items".to_owned(),
            at: 3,
            remove: 1,
            insert: Vec::new(),
        };
        assert_eq!(past_the_end.apply(&mut node), Err(Unapplied));
        let not_a_list = Patch::SpliceProp {
            path: Vec::new(),
            name: "reactions".to_owned(),
            at: 0,
            remove: 0,
            insert: Vec::new(),
        };
        assert_eq!(not_a_list.apply(&mut node), Err(Unapplied));
    }
}
