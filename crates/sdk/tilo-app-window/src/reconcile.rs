//! The runtime's view tree as retained widgets, reconciled by key. A view evaluates to a tree of
//! [`UiNode`]s with stable keys. The first tree is built into widgets of the shared layout
//! primitives (`Stack`, `Row`, `Grid`, `Split`, `Page`, `Layers`) and the toolkit's controls. When
//! the view runs again, the new tree is reconciled against the old one: a node with the same key
//! and kind keeps its widget (and with it focus, scroll position and text state), a child that is
//! new is built, and one that is gone is dropped. Text, input and checkbox values live in shared
//! state, so a changed value touches no widget. Nothing here draws or measures. Layout belongs to
//! the primitives, and every length is in `rem` or a rhythm token: a view never names a pixel.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::{UiNode, Value};
use tilo_ui_base::LocalState;
use tilo_ui_base::widget::Length;
use tilo_ui_base::{tokens::Rhythm, tokens::TextRole};
use tilo_ui_base::{widget::AvatarSize, widget::Element, widget::Spacer};
use ui::widget::arrange::{
    Align, At, Collapse, Distribute, Fit, Grid, Layers, Navigation, Page, Part, Row, Side, Split,
    Stack,
};
use ui::{
    widget::Avatar, widget::Button, widget::Checkbox, widget::Container, widget::Divider,
    widget::Dropdown, widget::EmptyState, widget::Field, widget::FormSection, widget::Scrollable,
    widget::Section, widget::Segment, widget::Text, widget::Toggle, widget::ToggleGroup,
    widget::labeled_check,
};

use crate::adapter::{Adapter, NodeSource};
use crate::pane::Pane;
use tilo_ui_base::presence::PathSegment;

#[derive(Clone, Debug, PartialEq)]
pub enum UiEvent {
    Press(String),
    Edit(String, String),
    /// A rich-text control's edit: its key, the gesture it made (the value it was shown and the
    /// value it made), and the act it is one part of.
    EditRich(
        String,
        tilo_render_protocol::patch::rich::RichEdits,
        Option<String>,
    ),
    Toggle(String, bool),
    /// An event of the node `key`, named, with the value it carries and the gesture it is one
    /// part of (`None` for an event that is an act of its own).
    Fire(String, String, Option<Value>, Option<String>),
    Open(crate::ResourceRef),
    OpenReference(String),
    /// The offset the wheel or fingers asked of a scroll bound to a host's pan: the host presents
    /// it, by the node `key` that asked.
    Pan(String, f64),
}

/// Where controls report what the person did.
pub type EventSink = Rc<Reports>;

/// What the person did, in the order they did it: what the window's own controls report here, and
/// what the described components report through the view's adapter, which is taken in before each
/// report of the controls' so that neither overtakes the other.
///
/// Each report keeps the press it came from: the serial of the input the window was handling when
/// the control reported, and none for a report made outside one (a test's or an agent's act on the
/// window, an accessibility action). A call the report makes names that press and no other, so a
/// report made later never inherits a press the window handled before it.
#[derive(Default)]
pub struct Reports {
    events: RefCell<Vec<(UiEvent, Option<u32>)>>,
    adapter: RefCell<Option<Adapter>>,
    /// Whether the window is handling the person's input now, until the flush its turn ends with.
    input: std::cell::Cell<bool>,
}

impl Reports {
    pub fn push(&self, event: UiEvent) {
        self.take_in();
        let press = self.press();
        self.events.borrow_mut().push((event, press));
    }

    /// A new serving context cannot inherit navigation from the previous one.
    pub(crate) fn retire_navigation(&self, shell: Option<&str>) {
        self.take_in();
        self.events.borrow_mut().retain(|(event, _)| match event {
            UiEvent::Open(_) | UiEvent::OpenReference(_) => false,
            UiEvent::Fire(key, name, _, _) => {
                name != crate::shell::BACK || Some(key.as_str()) != shell
            }
            _ => true,
        });
    }

    /// What was reported, each with the press it came from, oldest first.
    pub fn take(&self) -> Vec<(UiEvent, Option<u32>)> {
        self.take_in();
        std::mem::take(&mut *self.events.borrow_mut())
    }

    pub fn is_empty(&self) -> bool {
        self.take_in();
        self.events.borrow().is_empty()
    }

    /// The window handles the person's input from now on (`true`), or its turn ended (`false`).
    pub(crate) fn handling_input(&self, input: bool) {
        self.input.set(input);
    }

    /// The press a report made now comes from: the one the window is handling, during the turn
    /// of its input, else the one the shell acts on in it for the person while it does
    /// (`press_points::handling`: a press by name, a palette's row).
    pub(crate) fn press(&self) -> Option<u32> {
        if self.input.get() {
            tilo_ui_base::press::current()
        } else {
            tilo_actions::remote::press_points::handled()
        }
    }

    /// The press a call made now goes with, as [`Self::press`] names it, once: a press the
    /// window is handling goes on one call, so a later call it reaches carries none and is
    /// asked as the app's own.
    pub(crate) fn take_press(&self) -> Option<u32> {
        if self.input.get() {
            tilo_ui_base::press::take_for_call()
        } else {
            tilo_actions::remote::press_points::handled()
                .and_then(tilo_actions::remote::press_points::take)
        }
    }

    /// The components of the view `adapter` builds report to `reports` too, each as it reports,
    /// with the press it came from then: a press the shell makes for the person ends before the
    /// window takes its reports in.
    fn follow(reports: &EventSink, adapter: &Adapter) {
        *reports.adapter.borrow_mut() = Some(adapter.clone());
        let heard = Rc::downgrade(reports);
        adapter.on_fired(move || {
            if let Some(reports) = heard.upgrade() {
                reports.take_in_now();
            }
        });
    }

    fn take_in(&self) {
        let reported = match self.adapter.borrow().as_ref() {
            Some(adapter) => adapter.take_events(),
            None => return,
        };
        self.stamp(reported);
    }

    /// [`Self::take_in`] as a component reports, unless the view is being built or the reports
    /// are being read: those take it in once they are done.
    fn take_in_now(&self) {
        let reported = match self.adapter.try_borrow().as_deref() {
            Ok(Some(adapter)) => adapter.try_take_events(),
            _ => return,
        };
        self.stamp(reported);
    }

    fn stamp(&self, reported: Vec<UiEvent>) {
        if reported.is_empty() {
            return;
        }
        let press = self.press();
        self.events
            .borrow_mut()
            .extend(reported.into_iter().map(|event| (event, press)));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Case {
    /// The variant's name, what the runtime is told.
    pub name: String,
    pub label: String,
    pub icon: Option<tilo_ui_base::icons::Icon>,
}

pub struct Reconciler {
    sink: EventSink,
    texts: HashMap<String, LocalState<String>>,
    flags: HashMap<String, LocalState<bool>>,
    counts: HashMap<String, LocalState<i64>>,
    numbers: HashMap<String, LocalState<f64>>,
    riches: HashMap<String, LocalState<tilo_render_protocol::patch::rich::RichText>>,
    /// The handle on the split that collapses to navigate, the last one built.
    navigation: Option<Navigation>,
    /// What the components it builds report, shared with every reconciler of the same view.
    adapter: Adapter,
    rows: Option<crate::adapter::RowsOf>,
    /// Each component of the view that did not build or take its props, and why: shown as a caption
    /// in its place, and read by whoever checks the view (layout-check, tests), so a component that
    /// does not build is never only a log line. Shared with every reconciler of the same view.
    broken: Rc<RefCell<Vec<String>>>,
    /// The fragments that fill because the filled fragment they are the lone child of does, by key,
    /// each with the weight it passes on: a view call's fragment holds the fragment the view's body
    /// renders in, which holds the view's root, so a call's `fill` reaches that root through each
    /// fragment between ([`fragment_fill`]).
    filling: HashMap<String, f32>,
    /// Whether each node has a definite width of its own to give what it holds, by key: the window
    /// gives its view one, a node that fixes its width has one, and what fills a definite parent
    /// takes its width. A column, page, scroll or split stretches a part across when it has one,
    /// while a row, grid or layer gives a width only to what fills it ([`place`]).
    widths: HashMap<String, bool>,
    /// The gap the container around the node being built lays its parts out with, which a fragment
    /// it places takes when it writes no `gap` of its own: a call of a view stands where the
    /// container would put a part of its own ([`Reconciler::parts_gap`]).
    gap_around: Option<Rhythm>,
    /// The page this window shows a `ui.WebView` with, made when one is first built: one page
    /// per window, so the window holds it and not the app whose view it draws. Its session is
    /// the engine's one reader, which the window also asks for the app's page calls.
    shown_page: crate::page_runner::Page,
    /// The terminal sessions the window holds, as the handles it hands its `ui.Terminal` nodes:
    /// made again whenever a session was opened or released.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) terminals: crate::terminal::Handles,
    /// What changed of the tree an update in place reconciles ([`Self::update_changed`]).
    dirt: Option<Dirt>,
    /// What the window's offered actions changed since the retained widgets were converted from
    /// them ([`crate::window::rebind::Rebound`]): the controls to build again, and the nodes to
    /// walk into to reach them, until the reconcile answering the change has run. `None` while the
    /// window offers what it offered when its widgets were built, so a pass compares nodes for
    /// equality alone and does no per-control work.
    rebound: Option<crate::window::rebind::Rebound>,
}

fn prop<'a>(node: &'a UiNode, name: &str) -> Option<&'a Value> {
    node.props.get(name)
}

#[must_use]
pub fn display(value: &Value) -> String {
    let formats = tilo_ui_base::format::Formats::current();
    match value {
        Value::Text(text) | Value::Error(text) => text.clone(),
        Value::Int(number) => {
            let digits = formats.count(number.unsigned_abs());
            if *number < 0 {
                format!("-{digits}")
            } else {
                digits
            }
        }
        Value::Float(number) => formats.decimal(*number, 2),
        Value::Bool(flag) => flag.to_string(),
        // A case by the name the runtime holds it by: a control that offers the cases finds its own
        // among them by the same name.
        Value::Enum(case) => case.clone(),
        Value::Actor(who) => who.name.clone(),
        Value::Opt(Some(inner)) => display(inner),
        // As the person reading reads it: each reference as its chip reads for them.
        Value::Rich(rich) => tilo_rich_edit::rich_doc::plain_text(rich),
        _ => String::new(),
    }
}

pub(crate) fn flag(node: &UiNode, name: &str) -> bool {
    match prop(node, name) {
        Some(Value::Int(number)) => *number != 0,
        Some(Value::Float(weight)) => *weight != 0.0,
        Some(Value::Bool(flag)) => *flag,
        _ => false,
    }
}

fn token<'a>(node: &'a UiNode, name: &str) -> Option<&'a str> {
    match prop(node, name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

fn cases_of(node: &UiNode) -> Vec<Case> {
    let Some(Value::List(cases)) = prop(node, "cases") else {
        return Vec::new();
    };
    cases
        .iter()
        .filter_map(|case| match case {
            Value::List(parts) => match parts.as_slice() {
                [Value::Text(name), Value::Text(label), icon] => Some(Case {
                    name: name.clone(),
                    label: label.clone(),
                    icon: match icon {
                        Value::Opt(Some(icon)) => match &**icon {
                            Value::Text(icon) => tilo_ui_base::icons::Icon::from_name(icon),
                            _ => None,
                        },
                        _ => None,
                    },
                }),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "layout weights and sizes are small values far inside f32"
)]
/// The weight a node fills its container with: `fill: 2` for a share of it, or `fill: true` for
/// all of it, which is how a view writes a control's or a call's own fill.
fn fill_weight(node: &UiNode) -> Option<f32> {
    number(node, "fill").or_else(|| flag(node, "fill").then_some(1.0))
}

fn number(node: &UiNode, name: &str) -> Option<f32> {
    match prop(node, name) {
        Some(Value::Float(number)) => Some(*number as f32),
        Some(Value::Int(number)) => Some(*number as f32),
        // An offset a host presents is absent where the host has none (`Option<Float>`): the
        // scroll it is bound to then scrolls itself.
        Some(Value::Opt(Some(present))) => match &**present {
            Value::Float(number) => Some(*number as f32),
            Value::Int(number) => Some(*number as f32),
            _ => None,
        },
        _ => None,
    }
}

/// A length argument: a unit-tagged float prop (`min.rem`, `max.dp`).
fn length(node: &UiNode, name: &str) -> Option<Length> {
    number(node, &format!("{name}.rem"))
        .map(Length::Rem)
        .or_else(|| number(node, &format!("{name}.dp")).map(Length::Dp))
}

fn rhythm(node: &UiNode, name: &str, default: Rhythm) -> Rhythm {
    token(node, name).and_then(named_rhythm).unwrap_or(default)
}

pub(crate) fn named_rhythm(name: &str) -> Option<Rhythm> {
    Some(match name {
        "none" => Rhythm::None,
        "tight" => Rhythm::Tight,
        "related" => Rhythm::Related,
        "sibling" => Rhythm::Sibling,
        "section" => Rhythm::Section,
        "group" => Rhythm::Group,
        _ => return None,
    })
}

fn align(node: &UiNode, default: Align) -> Align {
    match token(node, "align") {
        Some("start") => Align::Start,
        Some("center") => Align::Center,
        Some("end") => Align::End,
        Some("stretch") => Align::Stretch,
        _ => default,
    }
}

fn position(node: &UiNode) -> Option<At> {
    Some(match token(node, "at")? {
        "top_leading" => At::TopLeading,
        "top" => At::Top,
        "top_trailing" => At::TopTrailing,
        "leading" => At::Leading,
        "center" => At::Center,
        "trailing" => At::Trailing,
        "bottom_leading" => At::BottomLeading,
        "bottom" => At::Bottom,
        "bottom_trailing" => At::BottomTrailing,
        _ => return None,
    })
}

/// How many leads a node reserves before its own content (`lead: 1`): a document's body is one lead
/// in, under the text its heading's control leads to.
fn lead(node: &UiNode) -> i16 {
    match prop(node, "lead") {
        Some(Value::Int(count)) => i16::try_from(*count).unwrap_or(0),
        _ => 0,
    }
}

/// The pace a container's parts move at when what it holds changes (`motion: .calm`), when it names
/// one: read as a component's `motion:` is. The checker admits only the cases a `Motion` has, so a
/// case it does not know is said and the container keeps the standard pace.
fn feel(node: &UiNode) -> Option<tilo_ui_base::motion::Feel> {
    use tilo_ui_base::component::PropType;
    let case = tilo_ui_base::component::Value::Text(token(node, "motion")?.to_owned());
    match tilo_ui_base::motion::Feel::from_value(&case) {
        Ok(feel) => Some(feel),
        Err(error) => {
            tracing::warn!(%error, key = %node.key, "a container's motion is not a pace");
            None
        }
    }
}

/// The tree as it is drawn: a `page` inside another page, or inside a block's view, is a plain
/// stack. A page is the outermost layout of a window (gutter, readable measure); a view shown
/// within another view's layout takes the width that layout offers and adds no second gutter.
#[must_use]
pub fn normalize(node: &UiNode) -> UiNode {
    drawn(page_once(node, true))
}

/// [`normalize`] without the rows a virtual list holds: what a window builds, as the list reads
/// those as it shows them.
#[must_use]
pub fn normalize_shown(node: &UiNode) -> UiNode {
    drawn(page_once(node, false))
}

fn drawn(out: UiNode) -> UiNode {
    drawn_within(out, &Within::default())
}

fn drawn_within(mut out: UiNode, within: &Within) -> UiNode {
    crate::attach::hoist_in(&mut out);
    crate::attach::raise_menus(&mut out);
    crate::shell::hand_title(&mut out, within.title.as_ref());
    crate::date::under_heading(out, within.heading.as_deref())
}

/// What the nodes over a subtree hand it as [`normalize_shown`] draws the whole tree: whether it
/// stands inside a page or an embed, and the title and heading said over it.
#[derive(Default)]
struct Within {
    inside: bool,
    title: Option<crate::shell::Title>,
    heading: Option<String>,
}

impl Within {
    /// What `drawn`, a tree as [`normalize_shown`] drew it, hands the node at `path`.
    fn at(drawn: &UiNode, path: &[String]) -> Self {
        let mut inside = false;
        let mut node = drawn;
        for key in path {
            inside |= node.kind == "page" || node.kind == "embed";
            match node.children.iter().find(|child| child.key == *key) {
                Some(child) => node = child,
                None => break,
            }
        }
        Self {
            inside,
            title: crate::shell::title_at(drawn, path),
            heading: crate::date::heading_at(drawn, path),
        }
    }
}

/// The subtrees of `drawn`, the tree [`normalize_shown`] drew of a view's tree before the view
/// changed at `paths` (keys from the root's children down), drawn again from `tree`, the view's
/// tree now, in place: each where a change stands, or over it where what is drawn there reads
/// more of the tree than that node (a fragment's menu its layout takes, a list item's
/// attachments, the rows of a virtual list), or where the widgets the reconciler keeps for it are
/// reached only through it. What changed, for the reconciler ([`Reconciler::update_changed`]);
/// `None` when that is the view's root, and the whole tree is to be drawn anew.
pub(crate) fn redraw_changed(
    drawn: &mut UiNode,
    tree: &UiNode,
    paths: &[Vec<String>],
) -> Option<Dirt> {
    let mut roots: Vec<Vec<String>> = Vec::with_capacity(paths.len());
    for path in paths {
        roots.push(redrawn_root(drawn, tree, path)?);
    }
    roots.sort();
    roots.dedup();
    // A change under another that is drawn again is drawn with it.
    let mut outermost: Vec<Vec<String>> = Vec::with_capacity(roots.len());
    for root in roots {
        if !outermost.iter().any(|outer| root.starts_with(outer)) {
            outermost.push(root);
        }
    }
    let mut dirt = Dirt {
        over: std::collections::HashSet::new(),
        replaced: HashMap::with_capacity(outermost.len()),
        inside: 0,
    };
    let mut fresh = Vec::with_capacity(outermost.len());
    for path in &outermost {
        let within = Within::at(drawn, path);
        fresh.push(drawn_within(
            page_once_from(tree.at(path)?, within.inside, false),
            &within,
        ));
        // Every node over it is met against itself (the root, which the caller may move, always
        // is); it stands where the node it replaces stood.
        let mut node = &*drawn;
        for (depth, key) in path.iter().enumerate() {
            if depth > 0 {
                dirt.over.insert(address(node));
            }
            node = node.children.iter().find(|child| child.key == *key)?;
        }
    }
    for (path, fresh) in outermost.iter().zip(fresh) {
        if let Some(slot) = drawn.at_mut(path) {
            let old = std::mem::replace(slot, fresh);
            dirt.replaced.insert(address(slot), Rc::new(old));
        }
    }
    Some(dirt)
}

/// The path of the subtree drawn again for a change at `path`: see [`redraw_changed`]. `None` when
/// that is the root.
fn redrawn_root(drawn: &UiNode, tree: &UiNode, path: &[String]) -> Option<Vec<String>> {
    /// The nodes along `path` from `root`, `root` first, as far as it holds them.
    fn along<'a>(root: &'a UiNode, path: &[String]) -> Vec<&'a UiNode> {
        let mut nodes = vec![root];
        for key in path {
            let next = nodes
                .last()
                .and_then(|node| node.children.iter().find(|child| child.key == *key));
            match next {
                Some(next) => nodes.push(next),
                None => break,
            }
        }
        nodes
    }
    let raw = along(tree, path);
    let shown = along(drawn, path);
    // A node a later change took away: its parent's children changed.
    let mut len = raw.len().saturating_sub(1);
    // The outermost list item over the change takes the attachments its row holds, and a virtual
    // list draws no rows here: either is drawn again whole.
    if let Some(depth) = raw.iter().take(len).position(|node| {
        node.kind == "ui.ListItem" || tilo_render_protocol::patch::is_virtual_list(&node.kind)
    }) {
        len = depth;
    }
    loop {
        let was = len;
        // A fragment and a menu are drawn where their layout takes them.
        while len > 0
            && raw
                .get(len)
                .is_some_and(|node| node.kind == "fragment" || crate::attach::is_menu(node))
        {
            len = len.saturating_sub(1);
        }
        // Every node over it reaches the widget of the next without reading what changed.
        if let Some(depth) =
            (0..len).find(
                |depth| match (shown.get(*depth), shown.get(depth.saturating_add(1))) {
                    (Some(parent), Some(child)) => !passes_through(parent, child),
                    _ => true,
                },
            )
        {
            len = depth;
        }
        if len == was {
            break;
        }
    }
    (len > 0).then(|| path.iter().take(len).cloned().collect())
}

/// Whether the reconciler reaches the widget of `child` from `parent`'s, both of a drawn tree,
/// without reading what `child` holds: so a change inside `child` alone is reconciled from there
/// while `parent`'s widget stands as it is ([`Dirt`]).
fn passes_through(parent: &UiNode, child: &UiNode) -> bool {
    if crate::attach::is_menu(child) {
        return false;
    }
    let menu = crate::attach::arranges(&parent.kind) && crate::attach::menu_of(parent).is_some();
    if let Some(description) = crate::adapter::description_of(parent) {
        // A component reads its data parts whole; the views of its view parts are reconciled where
        // they stand.
        return !menu
            && description
                .parts
                .iter()
                .filter(|part| part.accepts == tilo_ui_base::component::Accepts::View)
                .any(|part| {
                    crate::adapter::part_nodes(parent, description, &part.name)
                        .iter()
                        .any(|node| std::ptr::eq(*node, child))
                });
    }
    if menu && !is_container(&parent.kind) {
        return false;
    }
    match parent.kind.as_str() {
        "split" | "scroll" | "embed" => true,
        kind => is_container(kind),
    }
}

/// What an update reconciles in place of a whole tree against another: the one drawn tree, of
/// which only the subtrees [`redraw_changed`] drew again changed. Each node of it over one of
/// those, by its address, is reconciled against itself (its own props and its children's keys
/// are as they were); each of those against the subtree it replaced; and every other node is as
/// it was.
pub(crate) struct Dirt {
    over: std::collections::HashSet<usize>,
    replaced: HashMap<usize, Rc<UiNode>>,
    /// How deep the reconciler is inside a subtree drawn again, which it reconciles as a whole
    /// tree against the one it replaced.
    inside: usize,
}

fn address(node: &UiNode) -> usize {
    std::ptr::from_ref(node) as usize
}

impl Dirt {
    fn met(&self, node: &UiNode) -> Met {
        if self.inside > 0 {
            return Met::Trees;
        }
        let at = address(node);
        if let Some(old) = self.replaced.get(&at) {
            return Met::Replaced(Rc::clone(old));
        }
        if self.over.contains(&at) {
            Met::Over
        } else {
            Met::Unchanged
        }
    }

    /// `node` as it was: the subtree it replaced, or itself.
    fn before<'a>(&'a self, node: &'a UiNode) -> &'a UiNode {
        if self.inside > 0 {
            return node;
        }
        self.replaced.get(&address(node)).map_or(node, |old| old)
    }

    /// Whether `node` holds a change of this update: it was drawn again, or is over one that was.
    fn holds_change(&self, node: &UiNode) -> bool {
        if self.inside > 0 {
            return false;
        }
        let at = address(node);
        self.over.contains(&at) || self.replaced.contains_key(&at)
    }
}

/// How the reconciler meets a node of the tree it updates.
enum Met {
    /// As two whole trees: no dirt, or inside a subtree drawn again.
    Trees,
    /// Over a change: against itself.
    Over,
    /// Drawn again: against the subtree it replaced.
    Replaced(Rc<UiNode>),
    /// As it was.
    Unchanged,
}

fn page_once(node: &UiNode, rows: bool) -> UiNode {
    page_once_from(node, false, rows)
}

fn page_once_from(node: &UiNode, inside: bool, rows: bool) -> UiNode {
    fn walk(node: &UiNode, inside: bool, rows: bool) -> UiNode {
        let nested = inside || node.kind == "page" || node.kind == "embed";
        // A page inside another is a stack: it keeps its children and nothing of its own.
        let (kind, props) = if inside && node.kind == "page" {
            ("stack".to_owned(), std::collections::BTreeMap::new())
        } else {
            (node.kind.clone(), node.props.clone())
        };
        let drops_rows = !rows && tilo_render_protocol::patch::is_virtual_list(&node.kind);
        UiNode {
            kind,
            key: node.key.clone(),
            props,
            binding: node.binding.clone(),
            events: node.events.clone(),
            anchor: node.anchor.clone(),
            children: (node.children.iter())
                .filter(|child| !drops_rows || child.kind == crate::adapter::PART)
                .map(|child| walk(child, nested, rows))
                .collect(),
        }
    }
    walk(node, inside, rows)
}

/// How a child is sized in its container: `fill`, `min:`, `max:` bound its inline size.
pub(crate) fn fit_of(node: &UiNode) -> Fit {
    // A list that is its column's scroller fills that column: its rows are as wide as it is, so
    // it has no width of its own to hug beside another control in a row.
    let in_column = tilo_render_protocol::patch::is_virtual_list(&node.kind)
        && !matches!(node.props.get("in_column"), Some(Value::Bool(false)));
    let mut fit = match fill_weight(node) {
        Some(weight) => Fit::fill(weight),
        None if in_column => Fit::fill(1.0),
        None => Fit::hug(),
    };
    // A grid's `min` is its columns' least width, not its own: it takes the width it is given and
    // holds as many such columns as fit, one where none does.
    if node.kind != "grid" {
        fit.width.min = length(node, "min");
    }
    fit.width.max = length(node, "max");
    if let Some(ratio) = number(node, "aspect") {
        fit = fit.aspect(ratio);
    }
    fit
}

/// How `child` is sized in its container `parent`: the fit its own arguments ask for, the columns
/// it spans, where it sits among layers.
#[cfg(test)]
fn placement(parent: &UiNode, child: &UiNode) -> Placement {
    placement_in(parent, None, child, true)
}

/// Whether `parent` is a row that gives its room to what stands beside it: not one that wraps its
/// items at their own width (chips and tags), and not one whose spacer has said where the room goes;
/// a group that must give way when it is short of room leaves the spacer out and takes the room.
fn room_giving_row(parent: &UiNode, child: &UiNode) -> bool {
    parent.kind == "row"
        && !flag(parent, "wrap")
        && !parent
            .children
            .iter()
            .any(|sibling| sibling.kind == "spacer")
        && fill_weight(child).is_none()
}

/// A component is its root: where the row gives its room to what stands beside it, a component
/// whose built root lays parts out takes it as that primitive container would, at the narrowest and
/// widest the call names. A button or a magnified dock tile keeps its own size, and so does a
/// surface that names a width (`ui.FloatingPanel(width: 360)`, a dialog), which draws at that
/// width and is placed by the row's own alignment: a row that hands it all its room leaves
/// `distribute: .end` nothing to place it with, and the panel stands at the row's leading edge.
fn fit_as_the_root(
    fit: &mut Fit,
    parent: &UiNode,
    child: &UiNode,
    built: &Element,
    gives_room: bool,
) {
    if gives_room
        && number(child, "width").is_none()
        && crate::adapter::description_of(child).is_some()
        && room_giving_row(parent, child)
        && built.holds_parts()
    {
        *fit = Fit::fill(1.0);
        fit.width.min = length(child, "min");
        fit.width.max = length(child, "max");
    }
}

/// The weight `child` fills its container `parent` with because `parent` is a fragment that fills,
/// by its own `fill` or by `inherited` (the weight the fragment it is the lone child of passed on),
/// and `child` is all it holds and asks nothing of its own: a call of a view stands for what the
/// view draws.
fn fragment_fill(parent: &UiNode, inherited: Option<f32>, child: &UiNode) -> Option<f32> {
    if parent.kind != "fragment" || parent.children.len() != 1 || fill_weight(child).is_some() {
        return None;
    }
    fill_weight(parent).or(inherited)
}

fn placement_in(
    parent: &UiNode,
    inherited: Option<f32>,
    child: &UiNode,
    gives_room: bool,
) -> Placement {
    let mut fit = fit_of(child);
    // Beside siblings in a row that has a width of its own, a container takes the room they leave
    // instead of hugging its content, so what it holds lays out in the width the row offers. A row
    // that wraps flows its items at their own width instead, as chips and tags do; and a row with a
    // spacer has said where its room goes, so its containers hold what they hold and the spacer
    // takes the rest (a bar's leading and trailing parts, each a group of its own). A row whose
    // group must give way when it is short of room (a card's title truncating beside its menu)
    // leaves the spacer out: the group then takes the room itself.
    if gives_room
        && room_giving_row(parent, child)
        && (is_container(&child.kind) || child.kind == "embed")
    {
        fit = Fit::fill(1.0);
        fit.width.min = length(child, "min");
        fit.width.max = length(child, "max");
    }
    // A call of a view stands for what the view draws: `show(r, fill)` or a filled call of a view
    // asks the view itself to fill, so the lone root it draws (a window's NavShell, a list) takes
    // the fragment's room instead of hugging its content. The view's body is a fragment of its own
    // inside the call's, and a view whose root is a call of another view is one more: each passes
    // the fill on.
    if let Some(weight) = fragment_fill(parent, inherited, child) {
        let min = fit.width.min;
        let max = fit.width.max;
        fit = Fit::fill(weight);
        fit.width.min = min;
        fit.width.max = max;
    }
    if child.kind == "spacer" {
        fit = Fit::fill(1.0);
    }
    // A height the view fixes (`height: 20rem`), as a width's `min` and `max` do: a surface a
    // room was measured for takes exactly that room, and what it holds scrolls inside it.
    if let Some(height) = length(child, "height") {
        fit.height.min = Some(height);
        fit.height.max = Some(height);
    } else if parent.kind == "ui.Card" && child.kind != "row" && composer_with_tools(parent) {
        // A first question has room for a second line before the tools.
        // Keep the height open so a longer draft can grow with the text.
        fit.height.min = Some(Length::Rem(4.5));
    }
    let span = match prop(child, "span") {
        Some(Value::Int(span)) => u16::try_from(*span).unwrap_or(1).max(1),
        _ => 1,
    };
    Placement {
        fit,
        span,
        at: position(child),
        offset: offset(parent, child),
    }
}

/// How far `node` moves from the position it is placed at (`x: 320, y: 180`), when it names both
/// and sits in a `layers` as a layout of its own: a place the system settled for a surface. A
/// component's own `x` and `y` (a map's pin) are its business, not a layer's, so they never move a
/// part.
fn offset(parent: &UiNode, node: &UiNode) -> Option<(f32, f32)> {
    if parent.kind != "layers" || crate::adapter::component_name(&node.kind).is_some() {
        return None;
    }
    let x = number(node, "x")?;
    let y = number(node, "y")?;
    Some((x, y))
}

/// Both standard composers place a submitting draft alongside its actions.
/// A conditional action can be inside a transparent fragment.
fn composer_row(node: &UiNode) -> bool {
    fn parts(node: &UiNode, draft: &mut bool, action: &mut bool) -> bool {
        node.children.iter().all(|child| {
            match child.kind.as_str() {
                "fragment" => return parts(child, draft, action),
                "ui.RichInput" if !*draft && child.events.contains_key("submit") => *draft = true,
                "ui.Button" => *action = true,
                _ => return false,
            }
            true
        })
    }
    let (mut draft, mut action) = (false, false);
    node.kind == "row" && parts(node, &mut draft, &mut action) && draft && action
}

/// A draft followed by its wrapping action row shares one focus surface. A view
/// call can put the draft under one or more single-child fragments. Keep those
/// fragments in place so their bindings and keys survive changes to the tools.
fn composer_with_tools(node: &UiNode) -> bool {
    // A plain draft card has its actions below the input. Titled,
    // decorated or interactive cards keep their normal component behavior.
    let card = node.kind == "ui.Card"
        && node.props.is_empty()
        && node.events.is_empty()
        && node.binding.is_none();
    if !card && node.kind != "stack" {
        return false;
    }
    let [draft, tools] = node.children.as_slice() else {
        return false;
    };
    if tools.kind != "row" || !flag(tools, "wrap") {
        return false;
    }
    let mut draft = draft;
    while draft.kind == "fragment" {
        let [child] = draft.children.as_slice() else {
            return false;
        };
        draft = child;
    }
    if card {
        draft.kind == "ui.RichInput" && draft.events.contains_key("submit")
    } else {
        composer_row(draft)
    }
}

/// The shell of a node: everything of it but its children. Two nodes with equal shells keep their
/// container widget; only the children are reconciled.
fn same_shell(a: &UiNode, b: &UiNode) -> bool {
    a.kind == b.kind
        && a.key == b.key
        && composer_row(a) == composer_row(b)
        && composer_with_tools(a) == composer_with_tools(b)
        && a.props == b.props
        && a.binding == b.binding
        && a.events.keys().eq(b.events.keys())
}

fn is_container(kind: &str) -> bool {
    matches!(
        kind,
        "stack"
            | "column"
            | "fragment"
            | "row"
            | "grid"
            | "split"
            | "page"
            | "layers"
            | "primary"
            | "secondary"
            // A component whose own layout is a row or a column of its parts.
            | "ui.DragRun"
    )
}

/// Whether a node a described component's part holds has a width of its own: one it fixes, one it
/// fills, or the width a component's layout stretches a layout container across. A call of a view
/// (a fragment) and a control stand at their own size unless they fill or fix one, so a component
/// whose body hugs its content gives the row it holds no room ([`Reconciler::part_view`]).
fn part_holds_width(node: &UiNode, fit: &Fit) -> bool {
    let fixed = fit.width.min.is_some() && fit.width.min == fit.width.max;
    let container = (is_container(&node.kind) && node.kind != "fragment") || node.kind == "scroll";
    fixed || fit.width.fill.is_some() || container
}

/// Container widgets, whatever their layout, as the keyed reconciler reaches their children: each
/// change through the container's part operations, which describe it to the window.
trait PartContainer {
    fn child_mut(&mut self, index: usize) -> Option<&mut Element>;
    fn replace(&mut self, index: usize, element: Element);
    fn insert(&mut self, index: usize, part: Part);
    fn remove(&mut self, index: usize);
    fn move_part(&mut self, from: usize, to: usize);
    fn set_placement(&mut self, index: usize, placement: Placement);
    fn set_lead(&mut self, lead: i16);
    fn set_feel(&mut self, feel: tilo_ui_base::motion::Feel);
}

impl<L: ui::widget::arrange::Layout + 'static> PartContainer for ui::widget::arrange::Arranged<L> {
    fn child_mut(&mut self, index: usize) -> Option<&mut Element> {
        ui::widget::arrange::Arranged::child_mut(self, index)
    }

    fn replace(&mut self, index: usize, element: Element) {
        ui::widget::arrange::Arranged::replace(self, index, element);
    }

    fn insert(&mut self, index: usize, part: Part) {
        ui::widget::arrange::Arranged::insert(self, index, part);
    }

    fn remove(&mut self, index: usize) {
        ui::widget::arrange::Arranged::remove(self, index);
    }

    fn move_part(&mut self, from: usize, to: usize) {
        ui::widget::arrange::Arranged::move_part(self, from, to);
    }

    fn set_placement(&mut self, index: usize, placement: Placement) {
        let Placement {
            fit,
            span,
            at,
            offset,
        } = placement;
        ui::widget::arrange::Arranged::set_placement(self, index, fit, span, at);
        ui::widget::arrange::Arranged::set_offset(self, index, offset);
    }

    fn set_lead(&mut self, lead: i16) {
        ui::widget::arrange::Arranged::set_lead(self, lead);
    }

    fn set_feel(&mut self, feel: tilo_ui_base::motion::Feel) {
        ui::widget::arrange::Arranged::set_feel(self, feel);
    }
}

#[derive(Clone, Copy)]
struct Placement {
    fit: Fit,
    span: u16,
    at: Option<At>,
    /// How far a layer placed `at` moves from that position: a place the system settled (the
    /// caret a surface was opened beside), in logical pixels.
    offset: Option<(f32, f32)>,
}

fn with_part_container<R>(
    element: &mut Element,
    run: impl FnOnce(&mut dyn PartContainer) -> R,
) -> Option<R> {
    use ui::widget::arrange::Arranged;
    use ui::widget::arrange::{FlexLayout, GridLayout, LayersLayout, PageLayout, SplitLayout};
    let any = element.as_any_mut()?;
    if any.is::<tilo_rich_edit::ComposerRow>() {
        return any
            .downcast_mut::<tilo_rich_edit::ComposerRow>()
            .map(|composer| run(composer.row_mut()));
    }
    if any.is::<Arranged<FlexLayout>>() {
        return any
            .downcast_mut::<Arranged<FlexLayout>>()
            .map(|container| run(container));
    }
    if any.is::<Arranged<GridLayout>>() {
        return any
            .downcast_mut::<Arranged<GridLayout>>()
            .map(|container| run(container));
    }
    if any.is::<Arranged<SplitLayout>>() {
        return any
            .downcast_mut::<Arranged<SplitLayout>>()
            .map(|container| run(container));
    }
    if any.is::<Arranged<PageLayout>>() {
        return any
            .downcast_mut::<Arranged<PageLayout>>()
            .map(|container| run(container));
    }
    if any.is::<Arranged<LayersLayout>>() {
        return any
            .downcast_mut::<Arranged<LayersLayout>>()
            .map(|container| run(container));
    }
    None
}

/// Whether the view says what it shows is swapped whole when another page comes (`transition:
/// .cross_fade` on a stage): the old page keeps its place while it fades out and the new one fades
/// in over it.
fn swapping(node: &UiNode) -> bool {
    token(node, "transition") == Some("cross_fade")
}

/// Whether `new` shows the same page `old` did: the stage holds the same nodes, by key and kind.
/// A stage's page is what stands in it: another branch of the view (a surface for the shell's
/// places) or another slide's elements, each keyed by what it shows. What changes inside the page
/// is the page's own: a place moved, a zoom asked for, or a window arriving on a canvas is
/// reconciled where it stands, so the canvas keeps its camera and pans to what arrived rather
/// than fading into a canvas of its own.
fn content_kept(old: &UiNode, new: &UiNode) -> bool {
    old.children.len() == new.children.len()
        && old
            .children
            .iter()
            .zip(&new.children)
            .all(|(old, new)| old.key == new.key && old.kind == new.kind)
}

/// The pace a stage's swap plays at (its `motion:`, the theme's own otherwise) and the room it
/// fills, read from the stage's node.
fn pace_swap(swapped: &mut tilo_ui_window_widgets::Swapped, node: &UiNode) {
    swapped.set_feel(feel(node).unwrap_or_default());
    let fill = if flag(node, "fill") {
        fill_weight(node).unwrap_or(1.0)
    } else {
        0.0
    };
    swapped.set_fill(fill);
}

impl Reconciler {
    #[must_use]
    pub fn new(sink: EventSink) -> Self {
        let adapter = Adapter::default();
        Reports::follow(&sink, &adapter);
        Self {
            sink,
            texts: HashMap::new(),
            flags: HashMap::new(),
            counts: HashMap::new(),
            numbers: HashMap::new(),
            riches: HashMap::new(),
            navigation: None,
            adapter,
            rows: None,
            broken: Rc::default(),
            filling: HashMap::new(),
            widths: HashMap::new(),
            gap_around: None,
            shown_page: Rc::default(),
            #[cfg(not(target_arch = "wasm32"))]
            terminals: crate::terminal::Handles::default(),
            dirt: None,
            rebound: None,
        }
    }

    /// A reconciler of the same view as `other`: its widgets report to the same sink and adapter.
    #[must_use]
    pub fn sharing(other: &Self) -> Self {
        Self {
            sink: Rc::clone(&other.sink),
            texts: HashMap::new(),
            flags: HashMap::new(),
            counts: HashMap::new(),
            numbers: HashMap::new(),
            riches: HashMap::new(),
            navigation: None,
            adapter: other.adapter.clone(),
            rows: other.rows.clone(),
            broken: Rc::clone(&other.broken),
            filling: HashMap::new(),
            widths: HashMap::new(),
            gap_around: None,
            shown_page: Rc::clone(&other.shown_page),
            #[cfg(not(target_arch = "wasm32"))]
            terminals: crate::terminal::Handles::default(),
            dirt: None,
            rebound: None,
        }
    }

    #[must_use]
    pub fn broken(&self) -> Vec<String> {
        self.broken.borrow().clone()
    }

    /// The page this window shows, as the reconciler hands it to its views: the window keeps
    /// the same one to answer its app's page calls.
    #[must_use]
    pub fn page_handle(&self) -> crate::page_runner::Page {
        Rc::clone(&self.shown_page)
    }

    fn note_broken(&self, node: &UiNode, error: &tilo_ui_base::component::Error) {
        tracing::warn!(%error, key = %node.key, "a component of the view did not build");
        self.broken
            .borrow_mut()
            .push(format!("{} ({}): {error}", node.kind, node.key));
    }

    #[must_use]
    pub fn with_rows(mut self, rows: crate::adapter::RowsOf) -> Self {
        self.rows = Some(rows);
        self
    }

    #[must_use]
    pub fn rows_of(&self, key: &str) -> Option<tilo_ui_base::component::SharedRows> {
        self.rows.as_ref().and_then(|rows| rows(key))
    }

    #[must_use]
    pub fn adapter(&self) -> &Adapter {
        &self.adapter
    }

    /// The window offers actions other than those its retained widgets were converted from
    /// ([`crate::window::rebind::rebound`]): `changed` names the controls to build again and the
    /// nodes the reconcile walks into to reach them. Called once for each change of the inventory,
    /// never once a pass.
    pub(crate) fn rebound(&mut self, changed: Option<crate::window::rebind::Rebound>) {
        self.rebound = changed;
    }

    /// Whether a reconcile has to walk into a tree its nodes answer for equality: the window
    /// offers actions its widgets were converted from others for. O(1), so a pass over a window
    /// whose inventory stands costs nothing for it.
    pub(crate) fn rebinding(&self) -> bool {
        self.rebound
            .as_ref()
            .is_some_and(|changed| !changed.is_empty())
    }

    /// The reconcile answering a change of the offered actions has run: its widgets are converted
    /// from the actions the window offers now.
    pub(crate) fn reconciled(&mut self) {
        self.rebound = None;
    }

    /// Whether the node `node` is a control to build again, or leads to one whose conversion reads
    /// the offered actions differently now ([`Self::rebound`]).
    fn holds_rebind(&self, node: &UiNode) -> bool {
        self.rebound
            .as_ref()
            .is_some_and(|changed| changed.holds(&node.key))
    }

    pub fn report_to(&mut self, adapter: Adapter) {
        self.adapter = adapter;
    }

    /// Empty the text every control whose key `ours` names holds: the controls of a page that
    /// shows another resource now.
    pub fn clear_texts(&mut self, ours: impl Fn(&str) -> bool) {
        for (key, state) in &self.texts {
            if ours(key) && !state.with(String::is_empty) {
                state.set(String::new());
            }
        }
    }

    pub(crate) fn forget_editor(&mut self, key: &str) {
        self.texts.remove(key);
    }

    pub fn text_state(&mut self, key: &str) -> LocalState<String> {
        self.texts
            .entry(key.to_owned())
            .or_insert_with(|| LocalState::new(String::new()))
            .clone()
    }

    pub fn flag_state(&mut self, key: &str) -> LocalState<bool> {
        self.flags
            .entry(key.to_owned())
            .or_insert_with(|| LocalState::new(false))
            .clone()
    }

    pub fn count_state(&mut self, key: &str) -> LocalState<i64> {
        self.counts
            .entry(key.to_owned())
            .or_insert_with(|| LocalState::new(0))
            .clone()
    }

    pub fn number_state(&mut self, key: &str) -> LocalState<f64> {
        self.numbers
            .entry(key.to_owned())
            .or_insert_with(|| LocalState::new(0.0))
            .clone()
    }

    pub fn set_count(&self, key: &str, number: i64) -> bool {
        if let Some(state) = self.counts.get(key)
            && state.get() != number
        {
            state.set(number);
            return true;
        }
        false
    }

    pub fn set_number(&self, key: &str, number: f64) -> bool {
        if let Some(state) = self.numbers.get(key)
            && state.get().total_cmp(&number).is_ne()
        {
            state.set(number);
            return true;
        }
        false
    }

    pub fn rich_state(
        &mut self,
        key: &str,
    ) -> LocalState<tilo_render_protocol::patch::rich::RichText> {
        self.riches
            .entry(key.to_owned())
            .or_insert_with(|| {
                LocalState::new(tilo_render_protocol::patch::rich::RichText::default())
            })
            .clone()
    }

    pub fn set_rich(&self, key: &str, rich: &tilo_render_protocol::patch::rich::RichText) -> bool {
        if let Some(state) = self.riches.get(key)
            && state.with(|shown| shown != rich)
        {
            state.set(rich.clone());
            return true;
        }
        false
    }

    /// The handle on the split of the view that collapses to one pane at a time, when it has one.
    #[must_use]
    pub fn navigation(&self) -> Option<Navigation> {
        self.navigation.clone()
    }

    /// The text the control `key` shows now, where it holds one.
    #[must_use]
    pub fn shown_text(&self, key: &str) -> Option<String> {
        self.texts.get(key).map(|state| state.with(Clone::clone))
    }

    /// Whether the switch `key` shows on now, where it holds one.
    #[must_use]
    pub fn shown_flag(&self, key: &str) -> Option<bool> {
        self.flags.get(key).map(LocalState::get)
    }

    pub fn set_text(&self, key: &str, text: &str) -> bool {
        if let Some(state) = self.texts.get(key)
            && state.with(|shown| shown != text)
        {
            state.set(text.to_owned());
            return true;
        }
        false
    }

    pub fn set_flag(&self, key: &str, checked: bool) -> bool {
        if let Some(state) = self.flags.get(key)
            && state.get() != checked
        {
            state.set(checked);
            return true;
        }
        false
    }

    pub fn build(&mut self, node: &UiNode) -> Element {
        // The first node built is the view's root, which the window, the pane that shows it, gives
        // the room it fills: a root nothing placed has a width of its own, and what it holds is
        // laid out in it.
        if self.widths.is_empty() {
            self.widths.insert(node.key.clone(), true);
        }
        let mut element = self.build_kind(node);
        // A container's lead is room of its own, over the padding it keeps: what it holds is that
        // far in from its leading edge, under the text a heading's control leads to.
        let lead = lead(node);
        if lead > 0 {
            with_part_container(&mut element, |container| container.set_lead(lead));
        }
        if let Some(feel) = feel(node) {
            with_part_container(&mut element, |container| container.set_feel(feel));
        }
        self.with_menu(node, element)
    }

    /// The layout `node` stands in, in the area its view's `ui.ContextMenu` opens from
    /// ([`ui::widget::ContextMenuArea`]): a secondary press anywhere in the layout, where nothing
    /// the press lands on took it, opens the menu at the pointer, and the Menu key or Shift+F10
    /// opens it on what has the keyboard. A component keeps what it holds: a menu in a card or a
    /// section's own view is not the card's, and builds as the component that it cannot.
    fn with_menu(&mut self, node: &UiNode, content: Element) -> Element {
        if !crate::attach::arranges(&node.kind) {
            return content;
        }
        let Some(menu) = crate::attach::menu_of(node) else {
            return content;
        };
        match self.menu_parts(menu) {
            Ok(parts) => Box::new(ui::widget::ContextMenuArea::of_menu(content, parts)),
            Err(error) => {
                self.note_broken(menu, &error);
                content
            }
        }
    }

    /// The rows the menu component `node` offers, as the window reads them: each is the action the
    /// view bound to it, so choosing one runs that action as every other press of it does.
    fn menu_parts(
        &mut self,
        node: &UiNode,
    ) -> Result<Vec<ui::widget::MenuPart>, tilo_ui_base::component::Error> {
        use tilo_ui_base::component::Component as _;
        let description = crate::adapter::description_of(node)
            .ok_or_else(|| tilo_ui_base::component::Error::unknown(&node.kind))?;
        let mut source = NodeSource::new(node, description, self);
        ui::widget::ContextMenuProps::from_source(&mut source).map(|props| props.items)
    }

    fn build_kind(&mut self, node: &UiNode) -> Element {
        if node.kind == "ui.Card" && composer_with_tools(node) {
            return self.stack(node, Rhythm::None);
        }
        if crate::adapter::component_name(&node.kind).is_some() {
            // A component lays its own parts out: a call of a view it holds takes the gap of the
            // component's part, never of the layout the component stands in.
            let around = self.gap_around;
            self.gap_around = Some(self.parts_gap(node));
            let built = self.component(node);
            self.gap_around = around;
            return built;
        }
        match node.kind.as_str() {
            "stack" | "column" | "fragment" | "primary" | "secondary" => {
                // A call of a view draws nothing of its own: what the view's body puts in it
                // stands as the container around the call would lay out its own parts, unless
                // the call writes a `gap` of its own.
                let default = if node.kind == "fragment" {
                    self.gap_around.unwrap_or(Rhythm::Tight)
                } else {
                    Rhythm::Sibling
                };
                self.stack(node, default)
            }
            "row" => self.row(node),
            "grid" => self.grid(node),
            "split" => self.split(node),
            "page" => self.page(node),
            "layers" => self.layers(node),
            "scroll" => self.scroll(node),
            // A spacer takes the room its row or column leaves (`placement`).
            "spacer" => Box::new(Spacer::new().with_id(node.key.clone())),
            "divider" => Box::new(Divider::horizontal()),
            "form" | "field" => self.holder(node),
            "toggle" => self.toggle(node),
            "choice" => self.choice(node),
            "list" => self.rows(node),
            "item" => self.stack(node, Rhythm::Tight),
            "checkbox" => self.checkbox(node),
            "date" => self.date(node),
            "image" => self.image(node),
            "embed" => self.embed(node),
            "invocation" => self.invocation_card(node),
            "error" => self.error_block(node),
            _ => self.text_of(node, "", TextRole::Caption),
        }
    }

    /// The page a `ui.WebView` node shows: the engine it draws, the session that reads the
    /// engine's events once (the window's own page, which the app's page calls are answered
    /// from), and which of the window's pages it is. A node marked `surface: "panel"` shows the
    /// window's second page — an extension's side panel, the page it asked the person to sign in
    /// on — whose events the window's one session reads too, so the view is handed no session and
    /// reports nothing. A panel the window no longer holds (it went the moment before the app's
    /// record caught up) shows nothing rather than the page behind it.
    fn page_shown_by(
        &self,
        node: &UiNode,
    ) -> (
        tilo_ui_webview::SharedEngine,
        Option<crate::page_runner::Page>,
        tilo_ui_webview::Surface,
    ) {
        let panel =
            matches!(node.props.get("surface"), Some(Value::Text(surface)) if surface == "panel");
        if panel {
            return if let Some(engine) = crate::page_runner::panel_engine(&self.shown_page) {
                (engine, None, tilo_ui_webview::Surface::Panel)
            } else {
                let missing: tilo_ui_webview::SharedEngine =
                    tilo_webview::chromium::UnavailableEngine::new(String::new());
                (missing, None, tilo_ui_webview::Surface::Panel)
            };
        }
        (
            crate::page_runner::engine_of(&self.shown_page),
            Some(Rc::clone(&self.shown_page)),
            tilo_ui_webview::Surface::Page,
        )
    }

    fn component(&mut self, node: &UiNode) -> Element {
        let Some(description) = crate::adapter::description_of(node) else {
            self.note_broken(node, &tilo_ui_base::component::Error::unknown(&node.kind));
            return self.text_of(node, "", TextRole::Caption);
        };
        // A page is shown with the window's engine: the window holds it, and hands it to the
        // view while the view is built, beside the session that reads the engine's events once.
        // The window's second page (an extension's side panel, a sign-in page) has an engine of
        // its own, which a node marked `surface: "panel"` is handed.
        let outer = tilo_ui_webview::window_engine();
        let outer_page = tilo_ui_webview::window_page();
        let outer_surface = tilo_ui_webview::window_surface();
        if description.name == "WebView" {
            let (engine, page, surface) = self.page_shown_by(node);
            tilo_ui_webview::set_window_engine(Some(engine));
            tilo_ui_webview::set_window_page(page);
            tilo_ui_webview::set_window_surface(surface);
        }
        let built = {
            #[cfg(not(target_arch = "wasm32"))]
            let _sessions = (description.name == "Terminal").then(|| self.terminals.enter(node));
            let mut source = NodeSource::new(node, description, self);
            // The control says what it does, where it is built (`Registry::build`): the window
            // may move it between its bar, an empty state and a header row, and the person may read
            // the window in another language, and what it does stays what it does.
            crate::adapter::components().build(&description.name, &mut source)
        };
        tilo_ui_webview::set_window_engine(outer);
        tilo_ui_webview::set_window_page(outer_page);
        tilo_ui_webview::set_window_surface(outer_surface);
        let mut element = built.unwrap_or_else(|error| {
            self.note_broken(node, &error);
            self.text_of(node, "", TextRole::Caption)
        });
        if fill_weight(node).is_some()
            && let Some(button) = element
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<ui::widget::Button>())
        {
            button.set_fill_width(true);
        }
        Self::with_item_menu(element)
    }

    /// The element with the menu its own items offer: a grid whose items name a menu of their
    /// own (a calendar's event) opens it where the press or the Menu key lands, through the
    /// shared menu, as a list's row opens its row's.
    fn with_item_menu(content: Element) -> Element {
        let Some(timeline) = content
            .as_any()
            .and_then(|any| any.downcast_ref::<tilo_ui_timeline::Timeline>())
        else {
            return content;
        };
        if !timeline.has_item_menus() {
            return content;
        }
        Box::new(ui::widget::ContextMenuArea::over_content(
            content,
            |content, at| {
                content
                    .as_any()
                    .and_then(|any| any.downcast_ref::<tilo_ui_timeline::Timeline>())
                    .map(|timeline| timeline.menus_at(at))
                    .unwrap_or_default()
            },
        ))
    }

    /// Whether the component node `new_node` is still the control `old_node` was, where the call
    /// its press makes changed: the same call, or a field bound to the view's own state whose
    /// arguments the view now fills differently. A field's press runs the words typed in it so
    /// far, which change with every key; it keeps its widget (and the keyboard) through them.
    /// A control the view now binds to another action is another control, and is built again.
    fn same_control(&self, old_node: &UiNode, new_node: &UiNode) -> bool {
        let same_call = self.adapter.said_of(old_node).1 == self.adapter.said_of(new_node).1;
        let same_state = new_node
            .binding
            .as_ref()
            .is_some_and(|binding| binding.field.is_none())
            && old_node.binding == new_node.binding
            && self.adapter.identity_of(old_node) == self.adapter.identity_of(new_node);
        new_node.binding.is_some() && (same_call || same_state)
    }

    /// Bring `widget`, built for the component node `old_node`, to `new_node`: its props in place
    /// where the widget takes them, and the views in its parts reconciled where they stand. `Some`
    /// is the widget built anew when it could not.
    fn update_component(
        &mut self,
        widget: &mut Element,
        old_node: &UiNode,
        new_node: &UiNode,
        description: &'static tilo_ui_base::component::Description,
    ) -> Option<Element> {
        // A control to build again among a part's components (a row's own buttons, a menu's
        // commands) is drawn by this widget's own build, not in a view it keeps: the widget is
        // built again around them, as one whose views changed is not enough.
        if let Some(changed) = self.rebound.as_ref()
            && description
                .parts
                .iter()
                .filter(|part| part.accepts.reads_components())
                .any(|part| {
                    crate::adapter::part_components(new_node, description, &part.name)
                        .iter()
                        .any(|child| changed.holds_below(child))
                })
        {
            return Some(self.build(new_node));
        }
        if self.adapter.said_of(old_node) != self.adapter.said_of(new_node)
            && !(self.same_control(old_node, new_node)
                && self
                    .adapter
                    .identity_of(new_node)
                    .is_some_and(|identity| widget.identify(&identity)))
        {
            return Some(self.build(new_node));
        }
        if !crate::adapter::same_data(old_node, new_node, description) {
            let taken = {
                #[cfg(not(target_arch = "wasm32"))]
                let _sessions =
                    (description.name == "Terminal").then(|| self.terminals.enter(new_node));
                let mut source = NodeSource::in_place(new_node, description, self);
                crate::adapter::components().update(&description.name, widget, &mut source)
            };
            match taken {
                Ok(true) => {}
                Ok(false) => return Some(self.build(new_node)),
                Err(error) => {
                    self.note_broken(new_node, &error);
                    return Some(self.build(new_node));
                }
            }
        }
        // Each part of the widget takes its views by key, in place: those gone removed, those kept
        // moved and reconciled where they stand, those new built.
        for part in description
            .parts
            .iter()
            .filter(|part| part.accepts == tilo_ui_base::component::Accepts::View)
        {
            let old = crate::adapter::part_nodes(old_node, description, &part.name);
            let new = crate::adapter::part_nodes(new_node, description, &part.name);
            if self.same_nodes(&old, &new) {
                continue;
            }
            let Some(views) =
                crate::adapter::components().part_views(&description.name, widget, &part.name)
            else {
                return Some(self.build(new_node));
            };
            // A call of a view among them takes the gap of the component's part, as one it builds
            // with does ([`Self::build_kind`]).
            let around = self.gap_around;
            self.gap_around = Some(self.parts_gap(new_node));
            self.reconcile_views(views, &old, &new);
            self.gap_around = around;
        }
        // A part of components whose own views changed (a run's items, each holding a view of its
        // own): the part's views change where they stand, so the widget keeps what they hold
        // instead of being built again around them.
        for part in description
            .parts
            .iter()
            .filter(|part| part.accepts.reads_components())
        {
            let old = crate::adapter::part_components(old_node, description, &part.name);
            let new = crate::adapter::part_components(new_node, description, &part.name);
            for child in &new {
                let Some(item) = crate::adapter::description_of(child) else {
                    continue;
                };
                let Some(before) = old
                    .iter()
                    .find(|old| old.key == child.key && old.kind == child.kind)
                else {
                    continue;
                };
                for of in item
                    .parts
                    .iter()
                    .filter(|of| of.accepts == tilo_ui_base::component::Accepts::View)
                {
                    let old = crate::adapter::part_nodes(before, item, &of.name);
                    let new = crate::adapter::part_nodes(child, item, &of.name);
                    if self.same_nodes(&old, &new) {
                        continue;
                    }
                    let Some(views) = crate::adapter::components().item_views(
                        &description.name,
                        widget,
                        &part.name,
                        &child.key,
                        &of.name,
                    ) else {
                        return Some(self.build(new_node));
                    };
                    self.reconcile_views(views, &old, &new);
                }
            }
        }
        None
    }

    /// Bring the views of one part, built for `old`, to `new` by key: those gone removed, those
    /// kept moved to their place and reconciled in it, those new built and inserted.
    fn reconcile_views(
        &mut self,
        views: &mut dyn tilo_ui_base::component::PartViews,
        old: &[&UiNode],
        new: &[&UiNode],
    ) {
        let mut held: Vec<&UiNode> = old.to_vec();
        for index in (0..held.len()).rev() {
            let gone = held
                .get(index)
                .is_some_and(|old| !new.iter().any(|child| child.key == old.key));
            if gone {
                views.remove(index);
                held.remove(index);
            }
        }
        for (index, &child) in new.iter().enumerate() {
            let Some(at) = held.iter().position(|old| old.key == child.key) else {
                let view = self.part_view(child);
                views.insert(index, view);
                held.insert(index, child);
                continue;
            };
            if at != index {
                views.move_view(at, index);
                let moved = held.remove(at);
                held.insert(index, moved);
            }
            let Some(&before) = held.get(index) else {
                continue;
            };
            // A view whose owner swapped what it showed out for what comes (a window's tab
            // fading): the view it keeps beside the slot is the one that fades, and the slot
            // takes the part built afresh, so the content is never left empty.
            if views.prepare_swap(index) {
                let built = self.part_view(child);
                views.replace(index, built);
                continue;
            }
            let Some(view) = views.view_mut(index) else {
                continue;
            };
            // The view carries the fit its node asks for, so a view that comes to say `fill` asks
            // for the room the component gives it from the next build on (the part keeps the fit it
            // was placed with, as a rule a view's own arguments do not change under its key). A
            // [`Fitted`] asking for nothing sizes as a bare view does.
            if let Some(fitted) = view
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<ui::widget::Fitted>())
            {
                fitted.set_fit(fit_of(child));
                let replaced = match fitted
                    .content_mut()
                    .as_any_mut()
                    .and_then(|any| any.downcast_mut::<Pane>())
                {
                    Some(pane) => {
                        if let Some(replaced) = self.update_in(pane.content_mut(), before, child) {
                            pane.replace(replaced);
                        }
                        None
                    }
                    None => self.update_in(fitted.content_mut(), before, child),
                };
                if let Some(replaced) = replaced {
                    *fitted.content_mut() = replaced;
                }
                continue;
            }
            let replaced = match view.as_any_mut().and_then(|any| any.downcast_mut::<Pane>()) {
                Some(pane) => {
                    if let Some(replaced) = self.update_in(pane.content_mut(), before, child) {
                        pane.replace(replaced);
                    }
                    None
                }
                None => self.update_in(view, before, child),
            };
            if let Some(replaced) = replaced {
                views.replace(index, replaced);
            }
        }
    }

    /// `node`, built, as the view a described component's part holds: a component as its widget, a
    /// view of another kind in a pane the reconciler reaches again, each in a
    /// [`ui::widget::Fitted`] carrying the fit its node wrote, so a view that says `fill` fills the
    /// part the component puts it in ([`ui::widget::arrange::Part::new`] takes the fit).
    pub(crate) fn part_view(&mut self, node: &UiNode) -> Element {
        let fit = fit_of(node);
        // What a component lays out in a part it holds has the width the component's own layout
        // gives it: the layout containers a view is made of are stretched across, a call of a view
        // stands where the component puts it and takes a width only where it fills or fixes one,
        // and a node with a width of its own keeps it ([`part_holds_width`]).
        self.widths
            .insert(node.key.clone(), part_holds_width(node, &fit));
        let built = self.build(node);
        let pane: Element = if crate::adapter::description_of(node).is_some() {
            built
        } else {
            Box::new(Pane::new(built))
        };
        if fit == Fit::hug() {
            return pane;
        }
        Box::new(ui::widget::Fitted::new(pane, fit))
    }

    fn parts(&mut self, node: &UiNode) -> Vec<Part> {
        placed(node)
            .into_iter()
            .map(|child| self.part(node, &child))
            .collect()
    }

    /// How `child` is sized in its container `parent` ([`placement_in`]), and, for a fragment that
    /// fills because `parent` passes its fill on, the weight it passes on in turn: placed before it
    /// is built, so what it holds is placed knowing it.
    fn place(&mut self, parent: &UiNode, placed: &Placed<'_>) -> Placement {
        let child = placed.node;
        let through = &placed.through;
        let inherited = self.filling.get(&parent.key).copied();
        // A row gives its room to what stands beside it only where the row has a width of its own,
        // and nothing says a node has one but the window it stands in, a width it fixes and a fill
        // against a parent that has one ([`place`]): a node no ancestor gave a width to gives none,
        // so a component's body that hugs its content gives what it holds no room.
        let gives_room = self.widths.get(&parent.key).copied().unwrap_or(false);
        let mut placement = placement_in(parent, inherited, child, gives_room);
        // A fragment draws nothing of its own, so what it asks for is the child under it:
        // a `for`'s fill reaches each row it places in a row or a grid, and the narrowest width it
        // names floors each of them; where it stands among layers is where each row stands.
        let mut passed = None;
        let mut aspect = None;
        for fragment in through {
            if placement.at.is_none() {
                placement.at = position(fragment);
            }
            if placement.offset.is_none() {
                placement.offset = offset(parent, fragment);
            }
            passed = fill_weight(fragment).or(passed);
            if prop(child, "min").is_none()
                && let Some(min) = length(fragment, "min")
            {
                placement.fit.width.min = Some(min);
            }
            if prop(child, "max").is_none()
                && let Some(max) = length(fragment, "max")
            {
                placement.fit.width.max = Some(max);
            }
            if prop(child, "aspect").is_none() && aspect.is_none() {
                aspect = number(fragment, "aspect");
            }
        }
        // The child's own arguments win; else it takes the weight the fragments pass on.
        if let Some(weight) = passed.filter(|_| fill_weight(child).is_none()) {
            let (min, max) = (placement.fit.width.min, placement.fit.width.max);
            placement.fit = Fit::fill(weight);
            placement.fit.width.min = min;
            placement.fit.width.max = max;
        }
        if let Some(ratio) = aspect {
            placement.fit = placement.fit.aspect(ratio);
        }
        match fragment_fill(parent, inherited, child) {
            Some(weight) if child.kind == "fragment" => {
                self.filling.insert(child.key.clone(), weight);
            }
            _ => {
                self.filling.remove(&child.key);
            }
        }
        // Whether the child has a width of its own to give what it holds: a width it fixes itself,
        // or one it takes from a parent that has one — a column, page, scroll or split stretches
        // what stands in it across, a fragment passes on what its container gave it, and a layer
        // or a grid stretches the layout containers it stacks or holds in its cells across its
        // box. A row gives a width only to what fills it, so what hugs beside its siblings keeps
        // its own. A node with none gives none, never a width because its kind is a container or
        // because no ancestor said ([`place`]).
        let stretches = match parent.kind.as_str() {
            "row" => placement.fit.width.fill.is_some(),
            // A layer or a grid stretches the layout containers it stacks or holds in its cells
            // across its box; one the view placed at a point keeps its own size there.
            "layers" => {
                placement.fit.width.fill.is_some()
                    || (placement.at.is_none()
                        && (is_container(&child.kind) || child.kind == "scroll"))
            }
            "grid" => {
                placement.fit.width.fill.is_some()
                    || is_container(&child.kind)
                    || child.kind == "scroll"
            }
            _ => true,
        };
        let fixed =
            placement.fit.width.min.is_some() && placement.fit.width.min == placement.fit.width.max;
        let definite = fixed || (stretches && gives_room);
        self.widths.insert(child.key.clone(), definite);
        placement
    }

    /// The rhythm `parent` lays its parts out with: what a fragment it places inherits when it
    /// writes no `gap` of its own, so a call of a view takes the spacing of the container it stands
    /// in rather than a gap of its own. A row, a grid and layers place what a loop's fragment holds
    /// one by one, never the fragment as a stack ([`placed`]); a split stands its panes apart by its
    /// own gutter, not by a rhythm.
    fn parts_gap(&self, parent: &UiNode) -> Rhythm {
        match parent.kind.as_str() {
            "stack" | "column" | "primary" | "secondary" | "grid" => {
                rhythm(parent, "gap", Rhythm::Sibling)
            }
            "embed" | "invocation" | "row" => rhythm(parent, "gap", Rhythm::Related),
            // A fragment's parts take its gap, which it wrote or took from its container.
            "fragment" => rhythm(parent, "gap", self.gap_around.unwrap_or(Rhythm::Tight)),
            "scroll" => Rhythm::Sibling,
            // A page's parts stand its content gutter apart, as the toolkit's pages and the form
            // composition's page space their sections; the toolkit's `ui.Page` holds the same
            // sections, so a call of a view it holds takes their spacing.
            "page" | "ui.Page" => Rhythm::Group,
            _ => Rhythm::Tight,
        }
    }

    fn part(&mut self, parent: &UiNode, placed: &Placed<'_>) -> Part {
        let child = placed.node;
        let Placement {
            fit,
            span,
            at,
            offset,
        } = self.place(parent, placed);
        let around = self.gap_around;
        self.gap_around = Some(self.parts_gap(parent));
        let built = self.build(child);
        self.gap_around = around;
        let mut fit = fit;
        let gives_room = self.widths.get(&parent.key).copied().unwrap_or(false);
        fit_as_the_root(&mut fit, parent, child, &built, gives_room);
        let mut part = Part::new(built);
        part.fit = fit;
        part.span = span;
        part.at = at;
        part.offset = offset;
        part
    }

    /// Build `node` with no container's gap around it: a widget that lays its own parts out — a
    /// split's pane, a field's controls, a suggestion's sentence — is no layout primitive's part,
    /// so a call of a view it holds takes no gap from the layout that holds the widget.
    fn build_apart(&mut self, node: &UiNode) -> Element {
        let around = self.gap_around.take();
        let built = self.build(node);
        self.gap_around = around;
        built
    }

    fn stack(&mut self, node: &UiNode, default: Rhythm) -> Element {
        let mut stack = Stack::stack()
            .fill_width()
            .gap(rhythm(node, "gap", default))
            .padding(rhythm(node, "padding", Rhythm::None))
            .align(align(node, Align::Stretch))
            .with_id(node.key.clone());
        for part in self.parts(node) {
            stack = stack.push_part(part);
        }
        if composer_with_tools(node) {
            return Box::new(tilo_rich_edit::ComposerRow::with_tools(stack));
        }
        Box::new(stack)
    }

    fn row(&mut self, node: &UiNode) -> Element {
        let mut row = Row::row()
            .fill_width()
            .gap(rhythm(node, "gap", Rhythm::Related))
            .padding(rhythm(node, "padding", Rhythm::None))
            .distribute(match token(node, "distribute") {
                Some("center") => Distribute::Center,
                Some("end") => Distribute::End,
                Some("between") => Distribute::Between,
                _ => Distribute::Start,
            })
            .with_id(node.key.clone());
        if flag(node, "wrap") {
            row = row.wrap();
        }
        // An `align` the view wrote places every part across the row; unwritten, the row
        // centres what hugs and stretches what fills.
        if token(node, "align").is_some() {
            row = row.align(align(node, Align::Center));
        }
        for part in self.parts(node) {
            row = row.push_part(part);
        }
        if composer_row(node) {
            return Box::new(tilo_rich_edit::ComposerRow::new(row));
        }
        Box::new(row)
    }

    fn grid(&mut self, node: &UiNode) -> Element {
        let mut grid = match (number(node, "columns"), length(node, "min")) {
            (Some(columns), _) => Grid::columns(columns as u16),
            (None, min) => Grid::auto(min.unwrap_or(Length::Rem(11.0))),
        }
        .gap(rhythm(node, "gap", Rhythm::Sibling))
        .with_id(node.key.clone());
        // A dashboard's cards list different things: each is as tall as what it lists.
        if holds_cards(node) {
            grid = grid.hugging();
        }
        for part in self.parts(node) {
            grid = grid.push_part(part);
        }
        Box::new(grid)
    }

    fn split(&mut self, node: &UiNode) -> Element {
        let minimum = |kind: &str, default: f32| {
            node.children
                .iter()
                .find(|child| child.kind == kind)
                .and_then(|pane| length(pane, "min"))
                .unwrap_or(Length::Rem(default))
        };
        let mut split = Split::new(minimum("primary", 16.0), minimum("secondary", 20.0))
            .side(match token(node, "side") {
                Some("trailing") => Side::Trailing,
                _ => Side::Leading,
            })
            .collapse(match token(node, "collapse") {
                Some("drawer") => Collapse::Drawer,
                Some("navigate") => Collapse::Navigate,
                _ => Collapse::Stack,
            })
            .with_id(node.key.clone());
        if let Some(ratio) = number(node, "ratio") {
            split = split.ratio(ratio);
        }
        // `drawer: state`: the view decides whether the collapsed secondary pane stands open.
        split.set_drawer_open(flag(node, "drawer"));
        if token(node, "collapse") == Some("navigate") {
            self.navigation = Some(split.navigation());
        }
        for child in &node.children {
            if crate::attach::is_menu(child) {
                continue;
            }
            let mut part = Part::new(self.build_apart(child));
            part.fit = Fit::hug();
            split = split.push_part(part);
        }
        Box::new(split)
    }

    fn page(&mut self, node: &UiNode) -> Element {
        let mut page = if flag(node, "full") {
            Page::full()
        } else {
            Page::new()
        };
        // A page that fills takes the height its pane gives it: a canvas's content (a board's
        // levels) is on the pane's floor, and what it holds scrolls inside it.
        if flag(node, "fill") {
            page = page.filling();
        }
        let mut page = page.with_id(node.key.clone());
        for part in self.parts(node) {
            page = page.push_part(part);
        }
        Box::new(page)
    }

    fn layers(&mut self, node: &UiNode) -> Element {
        let mut layers = Layers::layers().with_id(node.key.clone());
        for part in self.parts(node) {
            layers = layers.push_part(part);
        }
        Box::new(layers)
    }

    fn scroll(&mut self, node: &UiNode) -> Element {
        let mut inner = Stack::stack()
            .fill_width()
            .gap(Rhythm::Sibling)
            .with_id(format!("{}~content", node.key));
        for part in self.parts(node) {
            inner = inner.push_part(part);
        }
        // A surface that fills its pane gives what it holds the pane's height, so its content is
        // the pane's size and pans inside it instead of growing: the shell a person pans, and a row
        // of windows kept to their own widths whose bars and apps fill the room between the shell's
        // edges.
        // A centred surface stands its content in the middle of the room it is given: it takes the
        // room itself, and its content keeps its own height in a wrapper at least as tall as the
        // room, so a longer one scrolls from its top.
        let centred = flag(node, "centre");
        let filling = (flag(node, "fill") || token(node, "axis") == Some("both")) && !centred;
        if filling {
            inner = inner.fill_height();
        }
        let across = token(node, "axis");
        let scroll = if filling {
            let axis = match across {
                Some("horizontal") => tilo_ui_base::widget::ScrollAxis::Horizontal,
                Some("both") => tilo_ui_base::widget::ScrollAxis::Both,
                _ => tilo_ui_base::widget::ScrollAxis::Vertical,
            };
            Scrollable::new(axis).fill_parent_height()
        } else if across == Some("horizontal") {
            Scrollable::new_horizontal()
        } else if centred {
            Scrollable::new_vertical().fill_parent_height()
        } else {
            Scrollable::new_vertical().fit_content_height()
        };
        // A row that shares the shell's width by weight fills it when its children fit, and scrolls
        // once their least widths need more.
        let scroll = if filling && across == Some("horizontal") {
            scroll.with_content_min_viewport_width()
        } else {
            scroll
        };
        // Sideways, the edge that shows the row cuts it while more stands past: the fade says so.
        let mut scroll = if across == Some("horizontal") {
            scroll.with_edge_fade()
        } else {
            scroll
        };
        // A prompt or an empty state whose few lines stand in the middle of the room it is given,
        // and at its top once it is taller and scrolls.
        if centred {
            scroll = scroll.with_content_min_viewport_height().centred(true);
        }
        if let Some(keep) = token(node, "keep") {
            scroll.keep_in_view(keep);
        }
        // The offset a host presents (the shell's row in front, whose pan the desktop keeps): the
        // view draws there, and what the person's wheel or fingers ask goes back to the host as
        // the offset to present.
        if let Some(target) = number(node, "offset") {
            let sink = Rc::clone(&self.sink);
            let key = node.key.clone();
            scroll = scroll.bound_to(
                target,
                Rc::new(move |offset| sink.push(UiEvent::Pan(key.clone(), offset))),
            );
        }
        Box::new(scroll.with_child(Box::new(inner)))
    }

    fn text_of(&mut self, node: &UiNode, value: &str, role: TextRole) -> Element {
        let state = self
            .texts
            .entry(node.key.clone())
            .or_insert_with(|| LocalState::new(value.to_owned()))
            .clone();
        state.set(value.to_owned());
        Box::new(
            Text::from_state(&state, |shown: &String| shown.clone())
                .with_role(role)
                .with_id(node.key.clone()),
        )
    }

    fn date(&mut self, node: &UiNode) -> Element {
        let state = self
            .texts
            .entry(node.key.clone())
            .or_insert_with(|| LocalState::new(String::new()))
            .clone();
        Box::new(crate::date::DateControl::new(
            &node.key,
            &state,
            &self.sink,
            flag(node, "optional"),
        ))
    }

    fn checkbox(&mut self, node: &UiNode) -> Element {
        let state = self
            .flags
            .entry(node.key.clone())
            .or_insert_with(|| LocalState::new(false))
            .clone();
        let sink = Rc::clone(&self.sink);
        let key = node.key.clone();
        let label = crate::date::shown(node, "label").unwrap_or_default();
        let control = Checkbox::from_state(&state)
            .on_choose(&node.key, move |checked| {
                sink.push(UiEvent::Toggle(key.clone(), checked));
            })
            .with_enabled(prop(node, "enabled").is_none() || flag(node, "enabled"));
        Box::new(labeled_check(label, control))
    }

    /// A block an agent or a person wrote, rendered inline: its result in a card, so it reads as
    /// somebody's message, not as part of the app.
    fn embed(&mut self, node: &UiNode) -> Element {
        let inner = self.stack(node, Rhythm::Related);
        if !frames(node) {
            // A view made of objects (an agent's answer of cards) is as they are: a card is never
            // in another, so the boundary draws nothing of its own.
            return Box::new(Container::new().with_no_padding().with_child(inner));
        }
        // A view boundary: the card takes the width its column offers, up to the readable measure,
        // and the embedded view lays itself out in what it was given.
        Box::new(
            Container::new()
                .with_background()
                .readable()
                .with_child(inner),
        )
    }

    /// What became of an action block when it was posted, drawn from the invocation record: a
    /// suggestion waiting on a person is its own block ([`Self::suggestion`]).
    fn invocation_card(&mut self, node: &UiNode) -> Element {
        if flag(node, "proposed") {
            return self.suggestion(node);
        }
        let state = token(node, "state").unwrap_or("pending");
        let name = crate::date::shown(node, "label").unwrap_or_default();
        let mut card = Stack::stack()
            .gap(Rhythm::Related)
            .with_id(node.key.clone());
        let status = crate::i18n::t(&format!("tilolang-invocation-{state}"));
        let header = Row::row()
            .fill_width()
            .gap(Rhythm::Related)
            .distribute(Distribute::Between)
            .push_part(self.fixed_text(&format!("{}~name", node.key), &name, TextRole::Label))
            .push_part(self.fixed_text(&format!("{}~state", node.key), &status, TextRole::Caption));
        card = card.push_part(Part::new(Box::new(header)));
        if let Some(result) = crate::date::shown(node, "result") {
            card = card.push_part(self.fixed_text(
                &format!("{}~result", node.key),
                &result,
                TextRole::Body,
            ));
        }
        for part in self.parts(node) {
            card = card.push_part(part);
        }
        Box::new(card)
    }

    /// A call waiting on the person's yes, drawn where they see what it is about: one calm block
    /// on the inset surface saying who suggests it and what it would do, in the words it would
    /// say, each value as its type shows it (a day as the day fact). The person answers it where
    /// the system asks them, never in the app.
    fn suggestion(&mut self, node: &UiNode) -> Element {
        let author = match prop(node, "author") {
            Some(Value::Actor(who)) => {
                tilo_ui_base::component::Person::new(who.id.clone(), who.name.clone())
            }
            other => tilo_ui_base::component::Person::named(other.map(display).unwrap_or_default()),
        };
        let says = crate::i18n::word(
            "tilolang-suggestion-says",
            &[("name".to_owned(), author.name.clone())],
            "{name} suggests:",
        );
        let mut sentence = Row::row()
            .gap(Rhythm::Tight)
            .wrap()
            .with_id(format!("{}~says", node.key))
            .push(Box::new(Avatar::of(author).size(AvatarSize::Small)))
            .push_part(self.fixed_text(&format!("{}~by", node.key), &says, TextRole::Body));
        for child in &node.children {
            sentence = sentence.push(self.build_apart(child));
        }
        Box::new(
            Container::new()
                .with_background()
                .with_inset(Rhythm::Related)
                .with_child(Box::new(
                    Stack::stack()
                        .fill_width()
                        .with_id(node.key.clone())
                        .push(Box::new(sentence)),
                )),
        )
    }

    fn error_block(&mut self, node: &UiNode) -> Element {
        let mut block = Stack::stack()
            .gap(Rhythm::Tight)
            .with_id(node.key.clone())
            .push_part(self.fixed_text(
                &format!("{}~title", node.key),
                &crate::i18n::t("tilolang-embed-error"),
                TextRole::Label,
            ));
        for child in &node.children {
            let line = crate::date::shown(child, "value").unwrap_or_default();
            block = block.push_part(self.fixed_text(&child.key, &line, TextRole::Code));
        }
        Box::new(block)
    }

    fn fixed_text(&mut self, key: &str, value: &str, role: TextRole) -> Part {
        let state = self
            .texts
            .entry(key.to_owned())
            .or_insert_with(|| LocalState::new(value.to_owned()))
            .clone();
        state.set(value.to_owned());
        Part::new(Box::new(
            Text::from_state(&state, |shown: &String| shown.clone())
                .with_role(role)
                .with_id(key),
        ))
    }

    fn image(&mut self, node: &UiNode) -> Element {
        let alt = prop(node, "alt").or_else(|| prop(node, "src")).map(display);
        self.text_of(node, &alt.unwrap_or_default(), TextRole::Caption)
    }

    /// A form or a field: the native widget, with each part of its content in a [`Pane`] the
    /// reconciler reaches again, so content that runs again keeps its widgets.
    fn holder(&mut self, node: &UiNode) -> Element {
        let mut section = FormSection::untitled();
        if node.kind == "field" {
            return Box::new(section.field(self.field_of(node)));
        }
        for child in &node.children {
            if child.kind == "field" {
                section = section.field(self.field_of(child));
            } else {
                section = section.content(self.pane(child));
            }
        }
        Box::new(section)
    }

    /// The field `node`: its label and every control its block holds, one under the next. A day and
    /// the time of that day are one field's two controls.
    fn field_of(&mut self, node: &UiNode) -> Field {
        let mut panes: Vec<Element> = node.children.iter().map(|child| self.pane(child)).collect();
        let content = match panes.len() {
            0 => Box::new(Spacer::token(tilo_ui_base::tokens::SpacingStep::S0)) as Element,
            1 => panes.remove(0),
            _ => {
                let mut stack = Stack::stack();
                for pane in panes {
                    stack = stack.push(pane);
                }
                Box::new(stack)
            }
        };
        let label = crate::date::shown(node, "label").unwrap_or_default();
        let help = crate::date::shown(node, "help").unwrap_or_default();
        let error = crate::date::shown(node, "error").unwrap_or_default();
        let field = if label.is_empty() {
            // The form's title says what its one field asks: no label beside it.
            Field::unlabeled(content)
        } else {
            Field::custom(label, content)
        };
        let field = if help.is_empty() {
            field
        } else {
            field.with_help(help)
        };
        // What is wrong with the value, under it, the control marked invalid: empty while
        // nothing is.
        if error.is_empty() {
            field
        } else {
            field.with_error(error)
        }
    }

    fn pane(&mut self, node: &UiNode) -> Element {
        Box::new(Pane::new(self.build_apart(node)))
    }

    /// A holder whose shape is the same keeps its widget; each part is reconciled in its pane.
    fn update_holder(
        &mut self,
        widget: &mut Element,
        old_node: &UiNode,
        new_node: &UiNode,
    ) -> Option<Element> {
        if holder_shape(old_node) != holder_shape(new_node) {
            return Some(self.build(new_node));
        }
        let old_parts = holder_parts(old_node);
        let new_parts = holder_parts(new_node);
        let mut panes = Vec::new();
        collect_panes(widget.as_mut(), &mut panes);
        if panes.len() != new_parts.len() {
            return Some(self.build(new_node));
        }
        for ((pane, before), after) in panes.into_iter().zip(old_parts).zip(new_parts) {
            if let Some(replaced) = self.update_in(pane.content_mut(), before, after) {
                pane.replace(replaced);
            }
        }
        None
    }

    fn toggle(&mut self, node: &UiNode) -> Element {
        let state = self
            .flags
            .entry(node.key.clone())
            .or_insert_with(|| LocalState::new(false))
            .clone();
        let sink = Rc::clone(&self.sink);
        let key = node.key.clone();
        let label = crate::date::shown(node, "label").unwrap_or_default();
        let control = Toggle::from_state(&state).on_choose(&node.key, move |checked| {
            sink.push(UiEvent::Toggle(key.clone(), checked));
        });
        Box::new(FormSection::untitled().field(Field::new(label, control)))
    }

    /// A choice of an enum's cases: segments for a few, a menu for more.
    fn choice(&self, node: &UiNode) -> Element {
        let cases = cases_of(node);
        let selected = match prop(node, "selected") {
            Some(Value::Text(case)) => Some(case.clone()),
            Some(Value::Enum(variant)) => Some(variant.clone()),
            _ => None,
        };
        let at = selected
            .as_ref()
            .and_then(|case| cases.iter().position(|shown| shown.name == *case));
        let sink = Rc::clone(&self.sink);
        let key = node.key.clone();
        let names: Vec<String> = cases.iter().map(|case| case.name.clone()).collect();
        // A form's quick choices are one under the next, each the width of the field and read as a
        // row: the label at its leading edge, and what the choice stands for at its trailing edge
        // where the choice says its cases hold one ("Tomorrow morning … Sat 09:00"). A label is
        // never squeezed or elided, and every choice is one press.
        if flag(node, "list") {
            let mut list = Stack::stack().fill_width().gap(Rhythm::Tight);
            for (index, case) in cases.iter().enumerate() {
                let sink = Rc::clone(&self.sink);
                let key = node.key.clone();
                let name = case.name.clone();
                let mut button = Button::new(&format!("{}~{index}", node.key), &case.label)
                    .fill_width()
                    .toggled(at == Some(index));
                if let Some(detail) = crate::date::shown_case(node, &case.name) {
                    button = button.with_detail(detail);
                }
                list = list.push(Box::new(button.on_click(move || {
                    sink.push(UiEvent::Fire(
                        key.clone(),
                        format!("pick.{name}"),
                        None,
                        None,
                    ));
                })));
            }
            return Box::new(list);
        }
        // A few cases are segments; more, or people and resources (`menu`), a menu.
        if cases.len() <= 4 && !flag(node, "menu") {
            let segments = cases
                .iter()
                .map(|case| Segment::new(case.label.clone()))
                .collect();
            Box::new(
                ToggleGroup::new(segments, at.unwrap_or(usize::MAX)).on_choose(
                    &node.key,
                    move |index| {
                        if let Some(case) = names.get(index) {
                            sink.push(UiEvent::Fire(
                                key.clone(),
                                format!("pick.{case}"),
                                None,
                                None,
                            ));
                        }
                    },
                ),
            )
        } else {
            let labels: Vec<String> = cases.iter().map(|case| case.label.clone()).collect();
            let state = LocalState::new(
                at.and_then(|index| labels.get(index).cloned())
                    .unwrap_or_default(),
            );
            let chosen = labels.clone();
            let placeholder = crate::date::shown(node, "placeholder").unwrap_or_default();
            Box::new(
                Dropdown::from_state(labels, &state)
                    .with_id(&node.key)
                    .with_placeholder(&placeholder)
                    .on_change(move |label| {
                        if let Some(case) = chosen
                            .iter()
                            .position(|shown| shown == label)
                            .and_then(|index| names.get(index))
                        {
                            sink.push(UiEvent::Fire(
                                key.clone(),
                                format!("pick.{case}"),
                                None,
                                None,
                            ));
                        }
                    }),
            )
        }
    }

    fn rows(&mut self, node: &UiNode) -> Element {
        let row_kind = crate::adapter::kind("ListRow");
        let rows: Vec<Element> = node
            .children
            .iter()
            .map(|item| {
                let row = item.first_of_kind(&row_kind).unwrap_or(item);
                self.build(row)
            })
            .collect();
        if rows.is_empty() {
            let empty = crate::date::shown(node, "empty").unwrap_or_default();
            return Box::new(EmptyState::new(empty).inline());
        }
        Box::new(Section::new(rows))
    }

    /// Bring `old`, the widget built for `old_node`, up to date with `new_node`: the same widget,
    /// changed in place, or the one built in its stead.
    pub fn update(&mut self, mut old: Element, old_node: &UiNode, new_node: &UiNode) -> Element {
        self.update_in(&mut old, old_node, new_node).unwrap_or(old)
    }

    /// Bring `widget`, built for `old_node`, up to date with `new_node` in place: a changed value
    /// sets the widget that shows it, which draws itself again, and a container's children are
    /// inserted, removed, moved or replaced by key through its part operations. `Some` is a widget
    /// built for `new_node` that its container shows instead (through its own `replace`): `widget`
    /// could not take the change.
    pub fn update_in(
        &mut self,
        widget: &mut Element,
        old_node: &UiNode,
        new_node: &UiNode,
    ) -> Option<Element> {
        match self
            .dirt
            .as_ref()
            .map_or(Met::Trees, |dirt| dirt.met(new_node))
        {
            Met::Trees => {
                if old_node == new_node && !self.holds_rebind(new_node) {
                    return None;
                }
            }
            Met::Unchanged => return None,
            Met::Over => {}
            Met::Replaced(old) => {
                self.dirt_inside(1);
                let replaced = self.update_in(widget, &old, new_node);
                self.dirt_inside(-1);
                return replaced;
            }
        }
        self.renew(widget, old_node, new_node)
    }

    /// `widget` brought to `new_node` ([`Self::update_node`]), a scroller it holds built again in
    /// its place keeping the place the person scrolled to: a page, a list or a reader whose
    /// content changed does not take them back to the top.
    fn renew(
        &mut self,
        widget: &mut Element,
        old_node: &UiNode,
        new_node: &UiNode,
    ) -> Option<Element> {
        let mut replaced = self.update_node(widget, old_node, new_node);
        if let Some(fresh) = &mut replaced {
            keep_scrolled_place(widget.as_mut(), fresh.as_mut());
        }
        replaced
    }

    /// Bring `widget`, built for the drawn tree `drawn` was before the subtrees `dirt` names
    /// ([`redraw_changed`]) were drawn again, up to date with it:
    /// only what holds those subtrees is reconciled, and every other widget stands as it is.
    /// `Some` as [`Self::update_in`] says.
    pub(crate) fn update_changed(
        &mut self,
        widget: &mut Element,
        drawn: &UiNode,
        dirt: Dirt,
    ) -> Option<Element> {
        let held = self.dirt.replace(dirt);
        let replaced = self.renew(widget, drawn, drawn);
        self.dirt = held;
        replaced
    }

    fn dirt_inside(&mut self, step: isize) {
        if let Some(dirt) = self.dirt.as_mut() {
            dirt.inside = dirt.inside.saturating_add_signed(step);
        }
    }

    /// Whether the nodes `old` and `new` of one part are the same: equal, and (in an update in
    /// place) none of them holds a change.
    fn same_nodes(&self, old: &[&UiNode], new: &[&UiNode]) -> bool {
        old == new
            && self
                .dirt
                .as_ref()
                .is_none_or(|dirt| !new.iter().any(|node| dirt.holds_change(node)))
            && !new.iter().any(|node| self.holds_rebind(node))
    }

    /// [`Self::update_in`] of a node that changed.
    fn update_node(
        &mut self,
        widget: &mut Element,
        old_node: &UiNode,
        new_node: &UiNode,
    ) -> Option<Element> {
        if old_node.kind != new_node.kind || old_node.key != new_node.key {
            return Some(self.build(new_node));
        }
        // A control whose conversion reads actions other than those it was built from is built
        // again in its place, as one whose kind changed is.
        if self
            .rebound
            .as_ref()
            .is_some_and(|changed| changed.rebuilds(&new_node.key))
        {
            return Some(self.build(new_node));
        }
        // A stage shows one page at a time and says its content is swapped whole
        // (`transition: .cross_fade`): the page it showed stays laid out and fades out while the
        // new one fades in. Met again while it swaps, it swaps again, or changes the page it
        // shows in place without a new swap. The toolkit's `ui.Swapped` is the same widget as a
        // component, and takes its own props and parts like any other.
        if crate::adapter::description_of(new_node).is_none()
            && let Some(swapped) = widget
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<tilo_ui_window_widgets::Swapped>())
        {
            return self.swapped_in(swapped, old_node, new_node);
        }
        if swapping(new_node) && !content_kept(old_node, new_node) {
            let previous = std::mem::replace(widget, Box::new(Spacer::fixed(0.0)));
            return Some(self.swap(previous, new_node));
        }
        // A layout its view gave a menu ([`Self::with_menu`]): what it stands for changes where it
        // stands, and the menu it offers is read again when the view gave it another.
        if let Some(area) = widget
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<ui::widget::ContextMenuArea>())
        {
            return self.update_menu_area(area, old_node, new_node);
        }
        if new_node.kind == "ui.Card" {
            let grouped = widget
                .as_any()
                .is_some_and(<dyn std::any::Any>::is::<tilo_rich_edit::ComposerRow>);
            if grouped != composer_with_tools(new_node) {
                return Some(self.build(new_node));
            }
            if grouped {
                let kept = self.reconcile_children(widget, old_node, new_node);
                return (!kept).then(|| self.build(new_node));
            }
        }
        if let Some(description) = crate::adapter::description_of(new_node) {
            return self.update_component(widget, old_node, new_node, description);
        }
        match new_node.kind.as_str() {
            "image" => {
                if same_shell_but(old_node, new_node, "value") {
                    let value =
                        crate::date::shown_brief(new_node, "value", None).unwrap_or_default();
                    self.set_text(&new_node.key, &value);
                    return None;
                }
                Some(self.build(new_node))
            }
            "form" | "field" => self.update_holder(widget, old_node, new_node),
            "checkbox" | "date" => (!same_shell(old_node, new_node)).then(|| self.build(new_node)),
            // A split whose drawer opened or closed: the same container keeps its panes (and
            // what they hold) and moves them, instead of a fresh shell landing at once.
            "split" if same_shell_but(old_node, new_node, "drawer") => {
                let Some(split) = widget
                    .as_any_mut()
                    .and_then(|any| any.downcast_mut::<Split>())
                else {
                    return Some(self.build(new_node));
                };
                split.set_drawer_open(flag(new_node, "drawer"));
                let kept = self.reconcile_children(widget, old_node, new_node);
                (!kept).then(|| self.build(new_node))
            }
            "scroll" if same_shell_but(old_node, new_node, "offset") => {
                self.update_scroll(widget, old_node, new_node)
            }
            "embed" if same_shell(old_node, new_node) && frames(old_node) == frames(new_node) => {
                let Some(card) = widget
                    .as_any_mut()
                    .and_then(|any| any.downcast_mut::<Container>())
                else {
                    return Some(self.build(new_node));
                };
                let kept = card
                    .child_mut()
                    .is_some_and(|inner| self.reconcile_children(inner, old_node, new_node));
                (!kept).then(|| self.build(new_node))
            }
            kind if is_container(kind) && same_shell(old_node, new_node) => {
                let kept = self.reconcile_children(widget, old_node, new_node);
                (!kept).then(|| self.build(new_node))
            }
            kind if is_container(kind) => Some(self.rebuild_shell(widget, old_node, new_node)),
            _ => Some(self.build(new_node)),
        }
    }

    /// A scroll met again: its content is reconciled in place, and a node that is a view of a
    /// host's offset is drawn there and reports what the person asks of it.
    fn update_scroll(
        &mut self,
        widget: &mut Element,
        old_node: &UiNode,
        new_node: &UiNode,
    ) -> Option<Element> {
        let Some(scroll) = widget
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<Scrollable>())
        else {
            return Some(self.build(new_node));
        };
        let kept = scroll
            .child_mut()
            .is_some_and(|content| self.reconcile_children(content, old_node, new_node));
        // A view of a host's offset draws where the host presents it, and the person's asks go
        // back to that host: no kept front and no reveal move it behind the host's back.
        let bound = number(new_node, "offset");
        if let Some(target) = bound {
            if !scroll.reports_asked() {
                let sink = Rc::clone(&self.sink);
                let key = new_node.key.clone();
                scroll.set_ask(Rc::new(move |offset| {
                    sink.push(UiEvent::Pan(key.clone(), offset));
                }));
            }
            scroll.set_bound(Some(target));
        } else {
            scroll.set_bound(None);
        }
        if bound.is_none() {
            if let Some(keep) = token(new_node, "keep") {
                scroll.keep_in_view(keep);
            }
            // A surface the person pans (a strip deck) shows what just arrived on it: a card put
            // on a canvas, or the window of a place just placed, comes into view.
            if kept {
                let canvas = token(new_node, "axis") == Some("both");
                let kind = if canvas { "Card" } else { "WindowFrame" };
                let arrived = self.arrived(old_node, new_node, kind).or_else(|| {
                    canvas
                        .then(|| self.arrived(old_node, new_node, "WindowFrame"))
                        .flatten()
                });
                if let Some(arrived) = arrived {
                    scroll.reveal_on_layout(arrived);
                }
            }
        }
        (!kept).then(|| self.build(new_node))
    }

    /// A layout's menu area met again ([`Self::with_menu`]): the layout it wraps takes what the
    /// view changed where it stands, and the menu it offers is read again when the view gave it
    /// another.
    fn update_menu_area(
        &mut self,
        area: &mut ui::widget::ContextMenuArea,
        old_node: &UiNode,
        new_node: &UiNode,
    ) -> Option<Element> {
        let (Some(before), Some(after)) = (
            crate::attach::menu_of(old_node),
            crate::attach::menu_of(new_node),
        ) else {
            // The view gives the layout a menu now, or took it away: another element around it.
            return Some(self.build(new_node));
        };
        // A row whose conversion reads the actions offered now is built again, as its menu's
        // parts are closed around it until it is read: `before != after` alone would keep the
        // rows the view made before the catalogue arrived.
        let rebound = self
            .rebound
            .as_ref()
            .is_some_and(|changed| changed.holds_below(after));
        if before != after || rebound {
            match self.menu_parts(after) {
                Ok(parts) => area.set_menu(parts),
                Err(error) => {
                    self.note_broken(after, &error);
                    return Some(self.build(new_node));
                }
            }
        }
        // The layout is the area's content, and what it holds changes where it stands. A layout the
        // view builds around again (its own arguments changed, or one the window reaches only by
        // building it anew) is built again with its menu.
        if is_container(&new_node.kind) && same_shell(old_node, new_node) {
            let kept = self.reconcile_children(area.content_element_mut(), old_node, new_node);
            return (!kept).then(|| self.build(new_node));
        }
        Some(self.build(new_node))
    }

    /// The view `previous`, built for the page a stage showed, swapped for what `new_node` shows:
    /// the old one stays laid out while it fades out and the new one fades in over it
    /// ([`tilo_ui_window_widgets::Swapped`]), at the pace the stage's `motion:` names.
    fn swap(&mut self, previous: Element, new_node: &UiNode) -> Element {
        let current = self.build(new_node);
        let mut swapped =
            tilo_ui_window_widgets::Swapped::new(previous, current).with_id(new_node.key.clone());
        pace_swap(&mut swapped, new_node);
        Box::new(swapped)
    }

    /// A stage met again after a swap: a page swapped for another swaps again, from the page it
    /// shows; a change of the same page changes the view it shows in place, which keeps fading in
    /// while the swap plays and, once it has played, stands on its own with the change.
    fn swapped_in(
        &mut self,
        swapped: &mut tilo_ui_window_widgets::Swapped,
        old_node: &UiNode,
        new_node: &UiNode,
    ) -> Option<Element> {
        pace_swap(swapped, new_node);
        if swapping(new_node) && !content_kept(old_node, new_node) {
            swapped.swap(self.build(new_node));
            return None;
        }
        let mut shown = std::mem::replace(swapped.current_mut(), Box::new(Spacer::fixed(0.0)));
        if let Some(built) = self.update_in(&mut shown, old_node, new_node) {
            shown = built;
        }
        if swapped.is_swapping() {
            *swapped.current_mut() = shown;
            return None;
        }
        Some(shown)
    }

    /// Reconcile the children of `container`, built for `old_node`, with `new_node`'s by key,
    /// through its part operations: whether it is a container that could.
    fn reconcile_children(
        &mut self,
        container: &mut Element,
        old_node: &UiNode,
        new_node: &UiNode,
    ) -> bool {
        with_part_container(container, |container| {
            self.reconcile_parts(container, old_node, new_node);
        })
        .is_some()
    }

    /// A container whose own arguments changed: a new shell around the children, which keep their
    /// widgets.
    fn rebuild_shell(
        &mut self,
        old: &mut Element,
        old_node: &UiNode,
        new_node: &UiNode,
    ) -> Element {
        let mut fresh = self.build(&UiNode {
            children: Vec::new(),
            ..new_node.clone()
        });
        let moved = with_part_container(old, |old_container| {
            with_part_container(&mut fresh, |container| {
                for (index, child) in placed(old_node).into_iter().enumerate() {
                    let widget = old_container
                        .child_mut(index)
                        .map(|held| std::mem::replace(held, Box::new(Spacer::fixed(0.0))));
                    let Some(widget) = widget else {
                        break;
                    };
                    let Placement {
                        mut fit,
                        span,
                        at,
                        offset,
                    } = self.place(old_node, &child);
                    let gives_room = self.widths.get(&old_node.key).copied().unwrap_or(false);
                    fit_as_the_root(&mut fit, old_node, child.node, &widget, gives_room);
                    let mut part = Part::new(widget);
                    part.fit = fit;
                    part.span = span;
                    part.at = at;
                    part.offset = offset;
                    container.insert(index, part);
                }
            })
        })
        .flatten();
        if moved.is_none() {
            return self.build(new_node);
        }
        let old_shell = UiNode {
            props: new_node.props.clone(),
            ..old_node.clone()
        };
        if self.reconcile_children(&mut fresh, &old_shell, new_node) {
            fresh
        } else {
            self.build(new_node)
        }
    }

    /// Bring the parts of `container`, built for `old_node`'s children, to `new_node`'s by key: those
    /// gone removed, those kept moved to their place and reconciled in it, those new built and
    /// inserted.
    fn reconcile_parts(
        &mut self,
        container: &mut dyn PartContainer,
        old_node: &UiNode,
        new_node: &UiNode,
    ) {
        let mut held = placed(old_node);
        let placing = placed(new_node);
        for index in (0..held.len()).rev() {
            let gone = held
                .get(index)
                .is_some_and(|old| !placing.iter().any(|child| child.node.key == old.node.key));
            if gone {
                container.remove(index);
                held.remove(index);
            }
        }
        for (index, child) in placing.into_iter().enumerate() {
            let node = child.node;
            let Some(at) = held.iter().position(|old| old.node.key == node.key) else {
                let part = self.part(new_node, &child);
                container.insert(index, part);
                held.insert(index, child);
                continue;
            };
            if at != index {
                container.move_part(at, index);
                let moved = held.remove(at);
                held.insert(index, moved);
            }
            let Some(old_child) = held.get(index).map(|old| old.node) else {
                continue;
            };
            let mut placement = self.place(new_node, &child);
            if let Some(held) = container.child_mut(index) {
                let gives_room = self.widths.get(&new_node.key).copied().unwrap_or(false);
                fit_as_the_root(&mut placement.fit, new_node, node, &*held, gives_room);
            }
            let replaced = container
                .child_mut(index)
                .and_then(|widget| self.update_in(widget, old_child, node));
            if let Some(replaced) = replaced {
                container.replace(index, replaced);
            }
            container.set_placement(index, placement);
        }
    }
}

/// The scroller `widget` is, or the first one it frames under its own parts (a page's, under its
/// gutter).
fn scroller_in(
    widget: &mut dyn tilo_ui_base::widget::Widget,
) -> Option<&mut ui::widget::Scrollable> {
    if widget
        .as_any_mut()
        .is_some_and(|any| any.is::<ui::widget::Scrollable>())
    {
        return widget
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<ui::widget::Scrollable>());
    }
    widget
        .children_mut()
        .into_iter()
        .find_map(|child| scroller_in(child))
}

/// A scroller built again where one stood keeps the place the person scrolled to: the one in
/// what was shown gives its offset to the one built in its stead, which the first layout clamps
/// to what it comes to hold.
fn keep_scrolled_place(
    old: &mut dyn tilo_ui_base::widget::Widget,
    new: &mut dyn tilo_ui_base::widget::Widget,
) {
    let Some((x, y)) = scroller_in(old).map(|scroller| (scroller.offset_x(), scroller.offset_y()))
    else {
        return;
    };
    if let Some(scroller) = scroller_in(new) {
        scroller.keep_offset(x, y);
    }
}

/// The nodes a holder shows each in a pane: a section's or card's children, a form's fields'
/// controls (or its other content), a field's controls.
fn holder_parts(node: &UiNode) -> Vec<&UiNode> {
    match node.kind.as_str() {
        "form" => node
            .children
            .iter()
            .flat_map(|child| {
                if child.kind == "field" {
                    child.children.iter().collect::<Vec<_>>()
                } else {
                    vec![child]
                }
            })
            .collect(),
        _ => node.children.iter().collect(),
    }
}

/// What a holder's widget is built from besides its parts' contents: its own props, and the key,
/// kind and props of each part (a field's label).
type PartShape = (String, String, Vec<(String, Value)>);

/// Where a bound control is for presence: the resource and the field it edits, so members at
/// the same field see each other's carets. A control bound to view state has none.
pub(crate) fn presence_path(node: &UiNode) -> Vec<PathSegment> {
    node.binding
        .as_ref()
        .and_then(|binding| binding.field())
        .map(|(target, field)| {
            vec![
                PathSegment::Field("tilolang".to_owned()),
                PathSegment::Field(target.to_owned()),
                PathSegment::Field(field.to_owned()),
            ]
        })
        .unwrap_or_default()
}

impl Reconciler {
    /// The component `name` that arrived under `new_node` since `old_node`, by its key: the last of
    /// `new_node`'s outermost such (a place on a shell, not what its content holds) `old_node` did
    /// not hold. A card's body, or a window's frame, is laid out under its key, which is what the
    /// scroll holding it finds it by ([`Scrollable::reveal_on_layout`]): a canvas pans to the card
    /// just put on it, and a row to the window just placed in it, as the shell's own row does, so
    /// what just came onto the shell is where the person can see it.
    fn arrived(&self, old_node: &UiNode, new_node: &UiNode, name: &str) -> Option<String> {
        fn outermost<'a>(
            node: &'a UiNode,
            name: &str,
            dirt: Option<&'a Dirt>,
            out: &mut Vec<&'a str>,
        ) {
            // In an update in place, the tree as it was holds what each subtree drawn again
            // replaced, and nothing under that is drawn again.
            let node = match dirt {
                Some(dirt) => {
                    let before = dirt.before(node);
                    if !std::ptr::eq(before, node) {
                        return outermost(before, name, None, out);
                    }
                    before
                }
                None => node,
            };
            if crate::adapter::component_name(&node.kind) == Some(name) {
                out.push(&node.key);
                return;
            }
            for child in &node.children {
                outermost(child, name, dirt, out);
            }
        }
        let (mut before, mut now) = (Vec::new(), Vec::new());
        outermost(old_node, name, self.dirt.as_ref(), &mut before);
        outermost(new_node, name, None, &mut now);
        now.into_iter()
            .rev()
            .find(|key| !before.contains(key))
            .map(str::to_owned)
    }
}

/// Whether the embedded view `node` is framed as one object: unless it is made of objects itself,
/// its cards at its top or in its top layout.
fn frames(node: &UiNode) -> bool {
    !node
        .children
        .iter()
        .any(|child| child.kind == "ui.Card" || holds_cards(child))
}

/// The children `node` places in its parts. What a `for` or an `if` places in a grid, a row or
/// layers arrives as a fragment; there each of its children is a cell, an item or a layer of its
/// own, where a fragment built as a stack would pile them into one. Elsewhere a fragment is a part
/// of its own, its children stacked tight.
fn placed(node: &UiNode) -> Vec<Placed<'_>> {
    // A row, a grid and layers place every child a loop's fragment holds, as parts of their own, so
    // a row's items share the row's spans one by one and each layer stands where it says (`at`,
    // `x`, `y`) over the others. Every other container keeps a fragment as a part of
    // its own: a view call is a box where the view put it, and what the view asks for is
    // asked of that box.
    fn flatten<'a>(
        node: &'a UiNode,
        holds_menu: bool,
        through: &mut Vec<&'a UiNode>,
        out: &mut Vec<Placed<'a>>,
    ) {
        for child in &node.children {
            if holds_menu && crate::attach::is_menu(child) {
                continue;
            }
            if child.kind == "fragment" {
                through.push(child);
                flatten(child, holds_menu, through, out);
                through.pop();
            } else {
                out.push(Placed {
                    node: child,
                    through: through.clone(),
                });
            }
        }
    }
    // A layout's menu is no part of it: the area it opens from stands around the layout, so the
    // menu takes no place of its own ([`Reconciler::with_menu`]).
    let holds_menu = crate::attach::arranges(&node.kind);
    let mut out = Vec::new();
    if matches!(node.kind.as_str(), "grid" | "row" | "layers") {
        flatten(node, holds_menu, &mut Vec::new(), &mut out);
    } else {
        out.extend(
            node.children
                .iter()
                .filter(|child| !(holds_menu && crate::attach::is_menu(child)))
                .map(|child| Placed {
                    node: child,
                    through: Vec::new(),
                }),
        );
    }
    out
}

/// A child a container places, and the fragments it stands through, outermost first: a fragment
/// draws nothing of its own, so the sizing and placement it asks for are the child's.
struct Placed<'a> {
    node: &'a UiNode,
    through: Vec<&'a UiNode>,
}

fn holds_cards(node: &UiNode) -> bool {
    node.children.iter().any(|child| match child.kind.as_str() {
        "ui.Card" => true,
        "fragment" => holds_cards(child),
        _ => false,
    })
}

fn holder_shape(node: &UiNode) -> Vec<PartShape> {
    let entry = |node: &UiNode| {
        (
            node.key.clone(),
            node.kind.clone(),
            node.props
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect::<Vec<_>>(),
        )
    };
    // A part in its pane changes in place: its key and kind are all the shape needs of it.
    let shallow = |node: &UiNode| (node.key.clone(), node.kind.clone(), Vec::new());
    let mut shape = vec![entry(node)];
    match node.kind.as_str() {
        "field" => shape.extend(node.children.iter().map(shallow)),
        "form" => {
            for child in &node.children {
                shape.push(entry(child));
                if child.kind == "field" {
                    shape.extend(child.children.iter().map(shallow));
                }
            }
        }
        _ => shape.extend(node.children.iter().map(entry)),
    }
    shape
}

fn collect_panes<'a>(
    widget: &'a mut dyn tilo_ui_base::widget::Widget,
    out: &mut Vec<&'a mut Pane>,
) {
    if widget.as_any().is_some_and(<dyn std::any::Any>::is::<Pane>) {
        if let Some(pane) = widget
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<Pane>())
        {
            out.push(pane);
        }
        return;
    }
    for child in widget.children_mut() {
        collect_panes(child, out);
    }
}

/// Whether `a` and `b` have the same shell but for their property `name`, which the widget built
/// for `a` takes in place.
fn same_shell_but(a: &UiNode, b: &UiNode, name: &str) -> bool {
    let strip = |node: &UiNode| {
        let mut props = node.props.clone();
        props.remove(name);
        props
    };
    a.kind == b.kind
        && a.key == b.key
        && a.binding == b.binding
        && a.events.keys().eq(b.events.keys())
        && strip(a) == strip(b)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn node(kind: &str, key: &str) -> UiNode {
        UiNode {
            kind: kind.to_owned(),
            key: key.to_owned(),
            props: BTreeMap::new(),
            binding: None,
            events: BTreeMap::new(),
            anchor: None,
            children: Vec::new(),
        }
    }

    fn text(key: &str, value: &str) -> UiNode {
        let mut node = node("ui.Text", key);
        node.props.insert("value".to_owned(), Value::text(value));
        node
    }

    fn stack(key: &str, children: Vec<UiNode>) -> UiNode {
        UiNode {
            children,
            ..node("stack", key)
        }
    }

    fn reconciler() -> Reconciler {
        Reconciler::new(Rc::default())
    }

    fn first_draft(
        widget: &mut dyn tilo_ui_base::widget::Widget,
    ) -> &mut dyn tilo_ui_base::widget::Widget {
        if widget
            .as_any()
            .is_some_and(<dyn std::any::Any>::is::<tilo_rich_edit::RichInput>)
        {
            return widget;
        }
        first_draft(
            widget
                .children_mut()
                .into_iter()
                .next()
                .expect("draft inside its view"),
        )
    }

    #[test]
    fn connecting_a_model_keeps_focus_in_the_first_question() {
        use tilo_ui_controls::testing::lay_out;

        let mut input = node("ui.RichInput", "question");
        input.events.insert(
            "submit".into(),
            tilo_render_protocol::patch::Event::default(),
        );
        let mut tools = node("row", "actions");
        tools.props.insert("wrap".into(), Value::Bool(true));
        tools.children.push(node("ui.Button", "choose"));
        let mut card = node("ui.Card", "question-card");
        card.children = vec![input, tools];
        let mut window = reconciler();
        let mut field = window.build(&card);
        lay_out(field.as_mut(), 360.0, 180.0).unwrap();
        first_draft(field.as_mut()).set_focus(true);

        let mut ready = card.clone();
        ready.children[1].children = vec![node("ui.Button", "models"), node("ui.Button", "start")];
        let mut next = window.update(field, &card, &ready);
        lay_out(next.as_mut(), 300.0, 180.0).unwrap();
        assert!(first_draft(next.as_mut()).is_focused());

        let mut titled = ready.clone();
        titled.props.insert("title".into(), Value::text("Question"));
        let regular = window.update(next, &ready, &titled);
        assert_eq!(regular.name(), "Card");
    }

    #[test]
    fn a_wrapped_toolbar_keeps_the_draft_focused_when_send_becomes_stop() {
        use tilo_ui_controls::testing::lay_out;

        let view = |action: &str| {
            let mut input = node("ui.RichInput", "draft");
            input.events.insert(
                "submit".into(),
                tilo_render_protocol::patch::Event::default(),
            );
            let mut button = node("ui.Button", action);
            button.props.insert("label".into(), Value::text(action));
            let mut row = node("row", "editor");
            row.children = vec![input, button];
            let mut call = node("fragment", "call");
            call.children.push(row);
            let mut tools = node("row", "tools");
            tools.props.insert("wrap".into(), Value::Bool(true));
            tools.children.push(text("model", "Model"));
            stack("composer", vec![call, tools])
        };
        let check_inset = |field: &mut dyn tilo_ui_base::widget::Widget| {
            let draft = first_draft(field).get_rect();
            let tools = field
                .children_mut()
                .into_iter()
                .nth(1)
                .expect("tools")
                .get_rect();
            assert!(
                (draft.x0 - tools.x0).abs() < 1.0,
                "{draft:?} above {tools:?}"
            );
            assert!(draft.y1 <= tools.y0);
        };
        let mut window = reconciler();
        let old = view("Send");
        let mut field = window.build(&old);
        lay_out(field.as_mut(), 480.0, 120.0).unwrap();
        check_inset(field.as_mut());
        first_draft(field.as_mut()).set_focus(true);
        let mut next = window.update(field, &old, &view("Stop"));
        lay_out(next.as_mut(), 300.0, 140.0).unwrap();
        check_inset(next.as_mut());
        assert!(first_draft(next.as_mut()).is_focused());
    }

    #[test]
    fn updating_a_reading_page_keeps_the_press_until_its_section_changes() {
        use tilo_ui_base::synthetic_input::{cursor_moved, mouse_press};
        use tilo_ui_controls::testing::{dispatch, lay_out};

        let mut page = node("ui.Reading", "book");
        page.props.insert("section".into(), Value::Int(0));
        page.events.insert(
            "selected".into(),
            tilo_render_protocol::patch::Event::default(),
        );
        let mut window = reconciler();
        let mut reader = window.build(&page);
        lay_out(reader.as_mut(), 480.0, 320.0).unwrap();
        dispatch(reader.as_mut(), &cursor_moved(140.0, 160.0));
        dispatch(reader.as_mut(), &mouse_press());
        assert!(reader.wants_pointer_capture());

        let mut marked = page.clone();
        marked.props.insert("bookmarked".into(), Value::Bool(true));
        let reader = window.update(reader, &page, &marked);
        assert!(reader.wants_pointer_capture());

        let mut next = marked.clone();
        next.props.insert("section".into(), Value::Int(1));
        let reader = window.update(reader, &marked, &next);
        assert!(!reader.wants_pointer_capture());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn switching_a_terminal_in_place_attaches_the_new_shell() {
        use std::sync::Arc;
        use ui::terminal::{Engine, SessionHandle, Sessions};
        use ui::widget::{Terminal, terminal::Missing};

        struct Shells(Sessions);
        impl Engine for Shells {
            fn revision(&self) -> u64 {
                1
            }
            fn sessions(&self) -> Sessions {
                self.0.clone()
            }
        }

        let first: SessionHandle = Arc::new(Missing);
        let second: SessionHandle = Arc::new(Missing);
        ui::terminal::set_engine(Arc::new(Shells(Sessions::from([
            ("first".into(), first.clone()),
            ("second".into(), second.clone()),
        ]))));
        let grid = |session: &str| {
            let mut grid = node("ui.Terminal", "grid");
            grid.props.insert("session".into(), Value::text(session));
            grid
        };
        let attached = |element: &Element| {
            let terminal = element
                .as_any()
                .unwrap()
                .downcast_ref::<Terminal>()
                .unwrap();
            terminal.session().clone()
        };
        let mut window = reconciler();
        let old = grid("first");
        let built = window.build(&old);
        assert!(Arc::ptr_eq(&attached(&built), &first));
        let updated = window.update(built, &old, &grid("second"));
        assert!(Arc::ptr_eq(&attached(&updated), &second));
        assert!(ui::terminal::window_sessions().is_none());
    }

    fn identities(container: &Element) -> Vec<usize> {
        container
            .children()
            .iter()
            .map(|child| {
                std::ptr::from_ref::<dyn tilo_ui_base::widget::Widget>(*child).cast::<()>() as usize
            })
            .collect()
    }

    /// A component that does not build is shown as an empty caption in its place, and said: whoever
    /// checks the view (layout-check, a test) reads why, never only a log line.
    #[test]
    fn a_component_that_does_not_build_is_recorded_with_why() {
        let mut reconciler = reconciler();
        // `ui.Text` requires its value; an unknown component is not described at all.
        let view = stack("s", vec![node("ui.Text", "t"), node("ui.Nothing", "n")]);
        let _ = reconciler.build(&view);
        let broken = reconciler.broken();
        assert_eq!(broken.len(), 2, "both are recorded: {broken:?}");
        assert!(
            broken
                .iter()
                .any(|b| b.contains("ui.Text (t)") && b.contains("value"))
        );
        assert!(broken.iter().any(|b| b.contains("ui.Nothing (n)")));
        // Every reconciler of the same view records into the one list.
        let rows = Reconciler::sharing(&reconciler);
        assert_eq!(rows.broken().len(), 2);
    }

    /// Every widget under `widget`, itself included, by address.
    fn every_widget(widget: &dyn tilo_ui_base::widget::Widget, out: &mut Vec<usize>) {
        out.push(std::ptr::from_ref(widget).cast::<()>() as usize);
        for child in widget.children() {
            every_widget(child, out);
        }
    }

    fn with(mut node: UiNode, props: &[(&str, Value)], children: Vec<UiNode>) -> UiNode {
        for (name, value) in props {
            node.props.insert((*name).to_owned(), value.clone());
        }
        node.children = children;
        node
    }

    /// A shell's tree as a part draws it: places in a row, each a view embedded with its page,
    /// a menu a fragment holds for its layout, a day's heading over a row that names the day, a
    /// navigation shell handing its title to the list it heads, and a list item whose row holds
    /// its menu.
    fn shell_tree() -> UiNode {
        let place = |key: &str, title: &str| {
            with(
                node("embed", key),
                &[],
                vec![with(
                    node("page", &format!("{key}-page")),
                    &[],
                    vec![
                        text(&format!("{key}-title"), title),
                        with(
                            node("fragment", &format!("{key}-menus")),
                            &[],
                            vec![node(crate::attach::MENU, &format!("{key}-menu"))],
                        ),
                    ],
                )],
            )
        };
        let day = "2026-06-30";
        stack(
            "shell",
            vec![
                with(
                    node("row", "strip"),
                    &[],
                    vec![with(
                        node("fragment", "places"),
                        &[],
                        vec![place("a", "Alpha"), place("b", "Beta")],
                    )],
                ),
                with(
                    node("stack", "day"),
                    &[
                        ("group", Value::text(day)),
                        ("group:as", Value::text("date")),
                    ],
                    vec![with(
                        node("ui.ListRow", "standup"),
                        &[
                            ("title", Value::text("Standup")),
                            ("meta", Value::text(format!("{day}T09:00:00Z"))),
                            ("meta:as", Value::text("date")),
                        ],
                        vec![],
                    )],
                ),
                with(
                    node("ui.NavShell", "nav"),
                    &[("title", Value::text("Inbox"))],
                    vec![with(
                        node(crate::adapter::PART, "nav#content"),
                        &[("name", Value::text("content"))],
                        vec![stack(
                            "listing",
                            vec![node("ui.VirtualList", "list"), text("count", "3")],
                        )],
                    )],
                ),
                with(
                    node("ui.ListItem", "item"),
                    &[],
                    vec![stack(
                        "item-row",
                        vec![
                            text("item-title", "Item"),
                            node(crate::attach::MENU, "item-menu"),
                        ],
                    )],
                ),
            ],
        )
    }

    fn at(path: &[&str]) -> Vec<String> {
        path.iter().map(|key| (*key).to_owned()).collect()
    }

    fn set(path: &[&str], name: &str, value: &str) -> wire_patch::Patch {
        wire_patch::Patch::SetProp {
            path: at(path),
            name: name.to_owned(),
            value: Some(Value::text(value)),
        }
    }

    use tilo_render_protocol::patch as wire_patch;

    /// Run `test` with the clock at the day a capture shows, so a day's heading reads the same on
    /// every run.
    fn at_capture_day<T>(test: impl FnOnce() -> T) -> T {
        let at = tilo_ui_base::clock::capture_wall().expect("the capture day exists");
        tilo_process_services::time::testing::with_wall(at, test)
    }

    /// What a view's patches changed is drawn again where it stands, and the tree drawn so is the
    /// one the whole view draws: a menu its layout takes, a list item's attachments, the heading
    /// and the title said over a node, a page inside an embedded view.
    #[test]
    fn what_a_patch_changed_is_drawn_again_as_the_whole_tree_draws_it() {
        at_capture_day(|| {
            let mut tree = shell_tree();
            let mut drawn = normalize_shown(&tree);
            let steps: Vec<Vec<wire_patch::Patch>> = vec![
                vec![set(
                    &["strip", "places", "a", "a-page", "a-title"],
                    "value",
                    "Alpha 2",
                )],
                vec![wire_patch::Patch::Insert {
                    parent: at(&["strip", "places", "a", "a-page", "a-menus"]),
                    index: 1,
                    node: node(crate::attach::MENU, "a-menu-2"),
                }],
                vec![wire_patch::Patch::Insert {
                    parent: at(&["strip", "places"]),
                    index: 2,
                    node: with(
                        node("embed", "c"),
                        &[],
                        vec![with(
                            node("page", "c-page"),
                            &[],
                            vec![text("c-title", "Gamma")],
                        )],
                    ),
                }],
                vec![
                    set(&["day", "standup"], "title", "Standup moved"),
                    set(&["nav", "nav#content", "listing", "count"], "value", "4"),
                ],
                vec![set(&["nav"], "title", "Archive")],
                vec![set(&["item", "item-row", "item-title"], "value", "Item 2")],
                vec![wire_patch::Patch::Remove {
                    parent: at(&["strip", "places", "b", "b-page"]),
                    key: "b-title".to_owned(),
                }],
                vec![
                    set(
                        &["strip", "places", "c", "c-page", "c-title"],
                        "value",
                        "Gamma 2",
                    ),
                    wire_patch::Patch::Remove {
                        parent: at(&["strip", "places"]),
                        key: "c".to_owned(),
                    },
                ],
            ];
            for patches in steps {
                let paths: Vec<Vec<String>> = patches
                    .iter()
                    .filter_map(|patch| crate::window::changed_at(patch).map(<[String]>::to_vec))
                    .collect();
                for patch in patches {
                    patch.apply(&mut tree).expect("the patch applies");
                }
                redraw_changed(&mut drawn, &tree, &paths).expect("drawn again in place");
                assert_eq!(drawn, normalize_shown(&tree), "after a change at {paths:?}");
            }
        });
    }

    /// An update in place reconciles only the places that changed: every widget of the others
    /// stands, and what it keeps and builds is what reconciling the whole trees keeps and builds.
    #[test]
    fn an_update_in_place_keeps_every_widget_a_whole_update_keeps() {
        let place = |key: &str, title: &str| {
            with(
                node("embed", key),
                &[],
                vec![stack(
                    &format!("{key}-body"),
                    vec![text(&format!("{key}-title"), title)],
                )],
            )
        };
        let shell = |a: &str| {
            stack(
                "shell",
                vec![with(
                    node("row", "strip"),
                    &[],
                    vec![with(
                        node("fragment", "places"),
                        &[],
                        vec![place("a", a), place("b", "Beta")],
                    )],
                )],
            )
        };
        let (old_tree, new_tree) = (shell("Alpha"), shell("Alpha 2"));
        let old = normalize_shown(&old_tree);

        let mut whole = reconciler();
        let mut whole_built = whole.build(&old);
        let mut before = Vec::new();
        every_widget(whole_built.as_ref(), &mut before);
        if let Some(replaced) = whole.update_in(&mut whole_built, &old, &normalize_shown(&new_tree))
        {
            whole_built = replaced;
        }
        let mut after = Vec::new();
        every_widget(whole_built.as_ref(), &mut after);
        let whole_kept: Vec<bool> = after.iter().map(|widget| before.contains(widget)).collect();

        let mut in_place = reconciler();
        let mut built = in_place.build(&old);
        let mut before = Vec::new();
        every_widget(built.as_ref(), &mut before);
        let mut drawn = old.clone();
        let path = at(&["strip", "places", "a", "a-body", "a-title"]);
        let dirt = redraw_changed(&mut drawn, &new_tree, &[path]).expect("drawn in place");
        let title = drawn
            .at(&at(&["strip", "places", "a", "a-body", "a-title"]))
            .expect("the title");
        assert_eq!(
            dirt.replaced.keys().copied().collect::<Vec<_>>(),
            vec![address(title)],
            "only the text that changed is drawn again"
        );
        // The tree moves to where its window keeps it: what changed is found by the nodes the
        // tree holds, wherever its root stands.
        let drawn = Box::new(drawn);
        if let Some(swapped) = in_place.update_changed(&mut built, &drawn, dirt) {
            built = swapped;
        }
        let mut after = Vec::new();
        every_widget(built.as_ref(), &mut after);
        let kept: Vec<bool> = after.iter().map(|widget| before.contains(widget)).collect();
        assert_eq!(kept, whole_kept);
        assert!(
            kept.iter().all(|kept| *kept),
            "a changed value keeps its widget: {kept:?}"
        );
    }

    #[test]
    fn a_changed_value_keeps_the_widget_that_shows_it() {
        let mut reconciler = reconciler();
        let old = stack("s", vec![text("a", "0"), text("b", "x")]);
        let built = reconciler.build(&old);
        let before = identities(&built);
        let new = stack("s", vec![text("a", "1"), text("b", "x")]);
        let updated = reconciler.update(built, &old, &new);
        assert_eq!(identities(&updated), before, "no widget was rebuilt");
    }

    #[test]
    fn children_keep_their_widgets_across_inserts_removals_and_moves() {
        let mut reconciler = reconciler();
        let old = stack("s", vec![text("a", "a"), text("b", "b"), text("c", "c")]);
        let built = reconciler.build(&old);
        let [a, _, c] = identities(&built)[..] else {
            panic!("three children");
        };
        // A new child at the front, `b` gone, `c` moved before `a`.
        let new = stack("s", vec![text("n", "n"), text("c", "c"), text("a", "a")]);
        let updated = reconciler.update(built, &old, &new);
        let after = identities(&updated);
        assert_eq!(after.len(), 3);
        assert_eq!(&after[1..], &[c, a], "kept widgets follow their keys");
        assert_eq!(
            updated.children().first().and_then(|new| new.test_id()),
            Some("n"),
            "the new child is built for its node"
        );
    }

    #[test]
    fn a_container_whose_arguments_changed_keeps_its_children() {
        let mut reconciler = reconciler();
        let old = stack("s", vec![text("a", "a")]);
        let built = reconciler.build(&old);
        let before = identities(&built);
        let mut new = stack("s", vec![text("a", "a")]);
        new.props.insert("gap".to_owned(), Value::text("section"));
        let updated = reconciler.update(built, &old, &new);
        assert_eq!(identities(&updated), before);
    }

    #[test]
    fn a_field_shows_every_control_it_holds() {
        let mut day = node("ui.DateField", "day");
        day.props
            .insert("value".to_owned(), Value::text("2026-06-30"));
        let mut time = node("ui.TimePicker", "time");
        time.props.insert("value".to_owned(), Value::text("09:00"));
        let field = UiNode {
            children: vec![day, time],
            props: [("label".to_owned(), Value::text("Due"))]
                .into_iter()
                .collect(),
            ..node("field", "due")
        };
        assert_eq!(
            holder_parts(&field).len(),
            2,
            "the day and the time of that day are both the field's"
        );
        let mut reconciler = reconciler();
        let mut built = reconciler.build(&field);
        let mut panes = Vec::new();
        collect_panes(built.as_mut(), &mut panes);
        let before: Vec<usize> = panes
            .iter()
            .map(|pane| {
                std::ptr::from_ref::<dyn tilo_ui_base::widget::Widget>(*pane).cast::<()>() as usize
            })
            .collect();
        assert_eq!(before.len(), 2, "both controls sit in a pane");
        // The time moves: both panes stay, and each reconciles in place.
        let mut new = field.clone();
        new.children[1]
            .props
            .insert("value".to_owned(), Value::text("10:30"));
        let mut updated = reconciler.update(built, &field, &new);
        let mut panes = Vec::new();
        collect_panes(updated.as_mut(), &mut panes);
        let after: Vec<usize> = panes
            .iter()
            .map(|pane| {
                std::ptr::from_ref::<dyn tilo_ui_base::widget::Widget>(*pane).cast::<()>() as usize
            })
            .collect();
        assert_eq!(after, before, "both keep their pane");
    }

    fn layout(
        element: &mut Element,
    ) -> &mut ui::widget::arrange::Arranged<ui::widget::arrange::FlexLayout> {
        element
            .as_any_mut()
            .and_then(|any| any.downcast_mut())
            .expect("a stack is a layout")
    }

    #[test]
    fn a_container_that_leads_stands_its_content_one_lead_in() {
        let mut reconciler = reconciler();
        let mut led = stack("s", vec![text("a", "a")]);
        led.props.insert("lead".to_owned(), Value::Int(1));
        let mut built = reconciler.build(&led);
        assert_eq!(
            layout(&mut built).lead(),
            1,
            "the node's lead is the container's"
        );
        let mut plain = reconciler.build(&stack("p", vec![text("b", "b")]));
        assert_eq!(
            layout(&mut plain).lead(),
            0,
            "a container without one keeps its edge"
        );
    }

    #[test]
    fn a_node_of_another_kind_is_built_again() {
        let mut reconciler = reconciler();
        let old = stack("s", vec![text("a", "a")]);
        let built = reconciler.build(&old);
        let before = identities(&built);
        let new = stack("s", vec![node("divider", "a")]);
        let updated = reconciler.update(built, &old, &new);
        assert_ne!(identities(&updated), before);
    }

    #[test]
    fn a_split_s_drawer_opens_and_closes_from_the_view_state() {
        fn drawer(open: bool) -> UiNode {
            let mut split = node("split", "sp");
            split
                .props
                .insert("collapse".to_owned(), Value::text("drawer"));
            if open {
                split.props.insert("drawer".to_owned(), Value::Bool(true));
            }
            split.children = vec![node("primary", "p"), node("secondary", "q")];
            split
        }
        let mut reconciler = reconciler();
        let built = reconciler.build(&drawer(true));
        let open = built
            .as_any()
            .and_then(|any| any.downcast_ref::<Split>())
            .expect("a split");
        assert!(open.drawer_open(), "the view opened the drawer");
        // Closing it keeps the same container: the panes and what holds them stay.
        let closed = reconciler.update(built, &drawer(true), &drawer(false));
        let closed = closed
            .as_any()
            .and_then(|any| any.downcast_ref::<Split>())
            .expect("still a split");
        assert!(!closed.drawer_open(), "the view closed the drawer");
        // A drawer the view opens starts closed and opens through the same path.
        let shut = reconciler.build(&drawer(false));
        let opened = reconciler.update(shut, &drawer(false), &drawer(true));
        assert!(
            opened
                .as_any()
                .and_then(|any| any.downcast_ref::<Split>())
                .is_some_and(Split::drawer_open)
        );
    }

    #[test]
    fn every_primitive_of_the_language_builds() {
        let mut reconciler = reconciler();
        let mut split = node("split", "sp");
        let mut primary = node("primary", "p");
        primary
            .props
            .insert("min.rem".to_owned(), Value::Float(18.0));
        primary.children.push(text("pt", "primary"));
        let mut secondary = node("secondary", "q");
        secondary
            .props
            .insert("min.rem".to_owned(), Value::Float(22.0));
        secondary.children.push(text("st", "secondary"));
        split.children = vec![primary, secondary];
        let mut grid = node("grid", "g");
        grid.props.insert("min.rem".to_owned(), Value::Float(11.0));
        grid.children = vec![text("g1", "one"), text("g2", "two")];
        let mut page = node("page", "pg");
        page.props.insert("full".to_owned(), Value::Int(1));
        page.children = vec![split, grid];
        let mut row = node("row", "r");
        row.props
            .insert("distribute".to_owned(), Value::text("between"));
        row.children = vec![
            text("rt", "left"),
            node("spacer", "sp1"),
            node("divider", "dv"),
        ];
        let layers = UiNode {
            children: vec![text("l1", "base"), {
                let mut over = text("l2", "over");
                over.props
                    .insert("at".to_owned(), Value::text("bottom_trailing"));
                over
            }],
            ..node("layers", "ly")
        };
        let scroll = UiNode {
            children: vec![page, row, layers],
            ..node("scroll", "sc")
        };
        let built = reconciler.build(&scroll);
        assert!(built.children().len() <= 1);
    }

    #[test]
    fn a_retained_web_view_only_offers_its_ordinary_page_while_enabled() {
        use tilo_page_engine::PageSession;
        use tilo_webview::{WebViewEvent, test_engine::TestEngine};

        let mut reconciler = reconciler();
        let page = reconciler.page_handle();
        let test = TestEngine::new();
        *page.borrow_mut() = Some(PageSession::new(test.clone()));
        let window = ui::hosted_window::HostedWindow::new();
        let _scope = ui::window_toolbar::enter(Some(&window));
        let disabled = node("ui.WebView", "page");
        let mut ordinary = disabled.clone();
        ordinary
            .props
            .insert("continuable".into(), Value::Bool(true));
        let mut view = reconciler.build(&disabled);
        test.push_event(WebViewEvent::UriChanged("https://example.org/first".into()));
        view.sync(&(), &());
        assert!(ui::window_toolbar::offered_page().is_none());

        let mut view = reconciler.update(view, &disabled, &ordinary);
        view.sync(&(), &());
        assert_eq!(
            ui::window_toolbar::offered_page().as_deref(),
            Some("https://example.org/first")
        );
        test.push_event(WebViewEvent::UriChanged(
            "https://example.org/second".into(),
        ));
        view.sync(&(), &());
        assert_eq!(
            ui::window_toolbar::offered_page().as_deref(),
            Some("https://example.org/second")
        );
        let view = reconciler.update(view, &ordinary, &disabled);
        assert!(ui::window_toolbar::offered_page().is_none());
        let mut view = reconciler.update(view, &disabled, &ordinary);
        view.sync(&(), &());
        assert!(ui::window_toolbar::offered_page().is_some());
        *page.borrow_mut() = Some(PageSession::unavailable_private(
            "profile unavailable".into(),
        ));
        view.sync(&(), &());
        assert!(ui::window_toolbar::offered_page().is_none());
    }

    #[test]
    fn a_view_marked_as_the_windows_second_page_shows_it() {
        use tilo_page_engine::PageSession;
        use tilo_webview::test_engine::TestEngine;
        use tilo_webview::{ExtensionSidePanelChange, SharedEngine, WebViewEvent};

        let reconciler = reconciler();
        let page = reconciler.page_handle();
        let test = TestEngine::new();
        let id = "abcdefghijklmnopabcdefghijklmnop".to_owned();
        let url = format!("chrome-extension://{id}/panel.html");
        test.push_event(WebViewEvent::ExtensionSidePanel {
            id,
            change: ExtensionSidePanelChange::Open(url),
        });
        *page.borrow_mut() = Some(PageSession::new(test as SharedEngine));
        // The window takes what its page said of itself once a frame.
        let noted = crate::page_runner::notes(&page);
        assert!(noted.iter().any(|note| note.contains("\"panel\"")));
        let panel = crate::page_runner::panel_engine(&page).expect("the window shows a panel");

        // The node the app draws beside the page shows the panel's engine, and the window's
        // session reads it, so the view is handed none.
        let mut marked = node("ui.WebView", "panel");
        marked
            .props
            .insert("surface".to_owned(), Value::text("panel"));
        let (engine, session, surface) = reconciler.page_shown_by(&marked);
        assert!(
            std::sync::Arc::ptr_eq(&engine, &panel),
            "the panel's page draws the panel's engine"
        );
        assert!(session.is_none());
        assert_eq!(surface, tilo_ui_webview::Surface::Panel);

        // The page the person browsed still draws the window's own engine, read by its session.
        let plain = node("ui.WebView", "page");
        let (engine, session, surface) = reconciler.page_shown_by(&plain);
        assert!(!std::sync::Arc::ptr_eq(&engine, &panel));
        assert!(session.is_some(), "the window's one session reads its page");
        assert_eq!(surface, tilo_ui_webview::Surface::Page);
    }

    #[test]
    fn values_read_the_way_people_read_them() {
        assert_eq!(display(&Value::text("hi")), "hi");
        assert_eq!(display(&Value::Int(2)), "2");
        assert_eq!(display(&Value::Int(-2)), "-2");
        assert_eq!(display(&Value::some(Value::Int(3))), "3");
        assert_eq!(display(&Value::Unit), "");
    }

    #[test]
    fn rich_text_reads_as_its_reader_reads_each_reference() {
        use tilo_render_protocol::patch::rich::{Attr, Block, Embed, InlineView, Mark, RichText};
        const TASK: &str =
            r#"{"app":"so.tilo.lang.board","id":"tl:so.tilo.lang.board:d/f:t1","kind":""}"#;
        // The window is told how the reference reads for the person it shows the text to.
        let read_as = |view: InlineView| {
            Value::Rich(RichText {
                blocks: vec![Block {
                    kind: "paragraph".into(),
                    text: "Notes in Acquisition plan".into(),
                    marks: vec![Mark {
                        start: 9,
                        end: 25,
                        name: "mention".into(),
                        value: Attr::Text(TASK.into()),
                    }],
                    attrs: BTreeMap::new(),
                }],
                styles: BTreeMap::new(),
                embeds: vec![Embed {
                    reference: TASK.into(),
                    view,
                    preview: None,
                }],
            })
        };
        let holder = read_as(InlineView::Resource {
            title: "Merger timeline".into(),
            icon: None,
            detail: None,
        });
        assert_eq!(display(&holder), "Notes in Merger timeline");
        assert_eq!(
            display(&read_as(InlineView::Unreadable)),
            "Notes in Not shared with you"
        );
    }

    /// The built view as a window shows it: the window's place fills the surface the host gives
    /// the window, and the view takes the room that place gives it.
    fn window_content(
        built: Box<dyn tilo_ui_base::widget::Widget>,
    ) -> Box<dyn tilo_ui_base::widget::Widget> {
        Box::new(
            ui::widget::Container::new()
                .with_no_padding()
                .filling()
                .with_child(built),
        )
    }

    fn laid_out(view: &UiNode, size: (u32, u32), key: &str) -> ui::vello::kurbo::Rect {
        let built = reconciler().build(view);
        let harness = ui::headless::Driver::new(ui::State::new(), window_content(built), size);
        tilo_ui_base::widget::find_test_id(harness.root_widget(), key)
            .unwrap_or_else(|| panic!("{key} is built"))
            .get_rect()
    }

    /// Every keyed node of `view`, by key, in a window of `size`.
    fn laid_out_all(
        view: &UiNode,
        size: (u32, u32),
    ) -> std::collections::BTreeMap<String, ui::vello::kurbo::Rect> {
        let built = reconciler().build(view);
        let harness = ui::headless::Driver::new(ui::State::new(), window_content(built), size);
        harness.targets().into_iter().collect()
    }

    /// A control that fills takes its row's room: a panel written `fill: true` (a boolean, as a
    /// view writes a control's own fill) stands as wide as the row, never as wide as what it
    /// holds, so a long field inside a phone's panel cannot widen the panel past the display.
    #[test]
    fn a_control_that_fills_takes_its_rows_room() {
        let mut field = node("ui.TextInput", "field");
        field.props.insert("fill".to_owned(), Value::Bool(true));
        let mut row = node("row", "bar");
        row.children = vec![field];
        let built = reconciler().build(&row);
        let harness =
            ui::headless::Driver::new(ui::State::new(), window_content(built), (304, 360));
        let rect = harness
            .inspection()
            .root
            .nodes()
            .into_iter()
            .find(|node| node.widget == "TextInput")
            .map(|node| node.rect)
            .expect("the field is laid out");
        assert!(
            (rect[2] - 304.0).abs() < 1.0,
            "the field fills its row: {rect:?}"
        );
    }

    /// A run whose items change before layout composed it still draws each item's view: the
    /// window takes the run's props in place without building the views in its items, and a bar
    /// that took those unbuilt items for what its parts show drew neither the person's face nor
    /// the bell.
    #[test]
    fn a_run_changed_before_it_is_laid_out_draws_each_items_view() {
        let bar = |group: &str| {
            let item = |key: &str, group: &str| {
                with(
                    node("ui.DragItem", key),
                    &[
                        ("title", Value::text(key)),
                        ("group", Value::Enum(group.to_owned())),
                    ],
                    vec![text(&format!("{key}-view"), key)],
                )
            };
            with(
                node("ui.DragRun", "bar"),
                &[],
                vec![item("face", group), item("bell", "trailing")],
            )
        };
        let (old, new) = (bar("leading"), bar("trailing"));
        let mut reconciler = reconciler();
        let built = reconciler.build(&old);
        let built = reconciler.update(built, &old, &new);
        let shown = ui::headless::Driver::new(ui::State::new(), window_content(built), (480, 48));
        for key in ["face-view", "bell-view"] {
            let rect = tilo_ui_base::widget::find_test_id(shown.root_widget(), key)
                .unwrap_or_else(|| panic!("{key} is drawn"))
                .get_rect();
            assert!(rect.width() > 0.0, "{key} has room: {rect:?}");
        }
    }

    /// The widgets a row builds, laid out in a window of `size`, each with its rect.
    fn widgets_laid_out(row: &UiNode, size: (u32, u32)) -> Vec<(String, [f64; 4])> {
        let built = reconciler().build(row);
        let shown = ui::headless::Driver::new(ui::State::new(), window_content(built), size);
        let nodes = shown.inspection();
        nodes
            .root
            .nodes()
            .into_iter()
            .map(|node| (node.widget.clone(), node.rect))
            .collect()
    }

    /// A component is its root: a card (a group of parts) takes its row's room as a stack does,
    /// sharing it beside another container, while a button beside them keeps its own size.
    #[test]
    fn a_component_takes_the_room_its_root_would() {
        let mut button = node("ui.Button", "button");
        button
            .props
            .insert("label".to_owned(), Value::text("Press"));
        let mut row = node("row", "bar");
        row.children = vec![node("ui.Card", "card"), node("stack", "stack"), button];
        let nodes = widgets_laid_out(&row, (320, 120));
        let rect = |widget: &str| {
            let found = nodes.iter().find(|(name, _)| name == widget);
            found.unwrap_or_else(|| panic!("{widget} is laid out")).1
        };
        let (card, stack, button) = (rect("Card"), rect("Stack"), rect("Button"));
        let shares = (card[2] - stack[2]).abs() < 40.0;
        assert!(card[2] > 100.0 && shares, "{card:?} {stack:?}");
        assert!(button[2] < 120.0, "{button:?}");
    }

    /// A component that declares a width stands at it in a row, where the row's alignment puts
    /// it: the room its root would take reaches one that declares none, and never fills the row a
    /// declared width was to be placed in. A face, which lays out no parts, keeps its own size
    /// beside them.
    #[test]
    fn a_component_keeps_the_width_it_declares() {
        let in_a_row = |child: UiNode, widget: &str| {
            let mut row = node("row", "row");
            row.props
                .insert("distribute".to_owned(), Value::text("end"));
            row.children = vec![child];
            let nodes = widgets_laid_out(&row, (1280, 400));
            let found = nodes.iter().find(|(name, _)| name == widget);
            found.expect("the root is laid out").1
        };
        let panel = |width: bool| {
            let mut panel = node("ui.FloatingPanel", "panel");
            if width {
                panel.props.insert("width".to_owned(), Value::Float(480.0));
            }
            panel
        };
        let declared = in_a_row(panel(true), "FloatingPanel");
        assert!((declared[2] - 480.0).abs() < 1.0, "{declared:?}");
        assert!(
            (declared[0] + declared[2] - 1280.0).abs() < 1.0,
            "the row's end places the panel that declares its width: {declared:?}"
        );
        let free = in_a_row(panel(false), "FloatingPanel");
        assert!(free[2] > 1200.0, "{free:?}");
        let mut magnified = node("ui.Magnify", "tile");
        magnified.props.insert("zoom".to_owned(), Value::Float(1.2));
        let mut face = node("ui.Button", "face");
        face.props.insert("label".to_owned(), Value::text("Item"));
        magnified.children = vec![face];
        let tile = in_a_row(magnified, "Magnify");
        assert!(tile[2] < 200.0, "a face keeps its own size: {tile:?}");
    }

    /// A container that forgets to say it lays parts out would hug in a row quietly: the roots a
    /// component can be today are asked their fact here, the containers saying so and the faces
    /// not.
    #[test]
    fn the_roots_that_lay_parts_out_say_so() {
        use tilo_ui_base::widget::Widget as _;
        assert!(ui::widget::arrange::Stack::stack().holds_parts());
        assert!(ui::widget::arrange::Row::row().holds_parts());
        assert!(ui::widget::Container::new().holds_parts());
        let face = Box::new(ui::widget::Spacer::fixed(4.0));
        assert!(!ui::widget::Fitted::new(face, Fit::hug()).holds_parts());
    }

    /// A row stands at its own size in a layer that places it: it has no width of its own to give,
    /// so what fills it keeps its content's width rather than collapsing to the row's padding.
    #[test]
    fn a_row_in_a_layer_keeps_its_contents_width() {
        let mut button = node("ui.Button", "button");
        button
            .props
            .insert("label".to_owned(), Value::text("New strip"));
        let mut card = node("ui.Card", "card");
        card.children = vec![button];
        let mut row = node("row", "row");
        row.props.insert("at".to_owned(), Value::text("trailing"));
        row.props.insert("padding".to_owned(), Value::text("tight"));
        row.children = vec![card];
        let mut layers = node("layers", "layers");
        layers.props.insert("fill".to_owned(), Value::Int(1));
        layers.children = vec![row];
        let nodes = widgets_laid_out(&layers, (320, 200));
        let found = nodes.iter().find(|(name, _)| name == "Card");
        let card = found.expect("the card is laid out").1;
        assert!(card[2] >= 48.0, "the card keeps its room: {card:?}");
    }

    /// A component whose body hugs its content gives what stands in it no width: a row inside
    /// such a body lays its two layout children at the widths they draw at, rather than splitting
    /// a room neither of them was given.
    #[test]
    fn a_hugging_component_gives_its_row_no_room() {
        let block = |key: &str, words: &str| {
            let mut block = node("stack", key);
            block.children = vec![text(&format!("{key}-text"), words)];
            block
        };
        let mut row = node("row", "row");
        row.children = vec![
            block("short", "Short"),
            block("long", "A considerably longer label"),
        ];
        // A call of a view whose body is the row, held by a rounded chrome: the toolkit's body
        // that hugs what it holds (the dock's own shape).
        let mut body = node("fragment", "body");
        body.children = vec![row];
        let mut chrome = node("ui.Chrome", "chrome");
        chrome
            .props
            .insert("shape".to_owned(), Value::text("rounded"));
        chrome.children = vec![body];
        let nodes = widgets_laid_out(&chrome, (320, 200));
        let stacks: Vec<f64> = nodes
            .iter()
            .filter(|(name, _)| name == "Stack")
            .map(|(_, rect)| rect[2])
            .collect();
        // The call of a view draws a stack of its own around the row; its two children come last.
        assert!(
            stacks.len() >= 2,
            "the row's blocks are laid out: {stacks:?}"
        );
        let blocks = &stacks[stacks.len() - 2..];
        assert!(
            blocks.iter().all(|width| *width < 300.0),
            "neither block takes room the row was not given: {blocks:?}"
        );
        assert!(
            (blocks[0] - blocks[1]).abs() > 10.0,
            "each block stands at its content's width: {blocks:?}"
        );
    }

    /// `fill` in the language lowers to a part's `Fit::fill`, and a scroll view to a
    /// `Scrollable` that fills its parent. A page of many lines stands in a scroll view that
    /// fills the room it is given.
    fn filling_scroll(key: &str) -> UiNode {
        let mut content = node("stack", &format!("{key}~content"));
        content.children = (0..80)
            .map(|index| text(&format!("{key}-line-{index}"), "A line of the page"))
            .collect();
        let mut scroll = node("scroll", key);
        scroll.props.insert("fill".to_owned(), Value::Int(1));
        scroll.children = vec![content];
        scroll
    }

    /// A stack written `fill`, the language's `gap: .none`, with `strip` above `content`: the
    /// shape a place's handle stood in over the place's body (`stack(gap: .none, fill) {
    /// handle; content }`). The window it is shown in is the place.
    fn stack_over(strip: UiNode, content: UiNode) -> UiNode {
        let mut root = node("stack", "root");
        root.props.insert("fill".to_owned(), Value::Int(1));
        root.props.insert("gap".to_owned(), Value::text("none"));
        root.children = vec![strip, content];
        root
    }

    /// One line of text in a plain stack: a strip that hugs what it holds.
    fn strip(key: &str) -> UiNode {
        let mut strip = node("stack", key);
        strip.children = vec![text(&format!("{key}-text"), "Move place")];
        strip
    }

    /// A filled call of a view (`show(r, fill)`): the call is a fragment, the view's body one
    /// more, and the view's root inside them.
    fn filled_call_of_stack(key: &str, content: UiNode) -> UiNode {
        let mut body = node("fragment", &format!("{key}~body"));
        body.children = vec![content];
        let mut call = node("fragment", key);
        call.props.insert("fill".to_owned(), Value::Int(1));
        call.children = vec![body];
        call
    }

    /// The scroll view in a view built of stacks: the only `Scrollable` in the tree.
    fn the_scrollable(view: &UiNode, size: (u32, u32)) -> ui::vello::kurbo::Rect {
        fn walk(w: &dyn tilo_ui_base::widget::Widget, out: &mut Option<ui::vello::kurbo::Rect>) {
            if w.name() == "Scrollable" {
                *out = Some(w.get_rect());
            }
            for child in w.children() {
                walk(child, out);
            }
        }
        let built = reconciler().build(view);
        let harness = ui::headless::Driver::new(ui::State::new(), window_content(built), size);
        let mut found = None;
        walk(harness.root_widget(), &mut found);
        found.expect("the view holds a scroll view")
    }

    /// A stack written `fill` with something above filling content: the filled content takes
    /// the room under what is above it, and never pushes the stack past the place's height.
    ///
    /// The language lowers `stack(gap: .none, fill) { handle; content }` to `Fit::fill` on the
    /// filled part and a hug on the plain one, and the stack itself to an `Arranged` filling the
    /// place: this holds that lowering to the rule — the filled part takes its share, and its
    /// content scrolls or clips inside it.
    #[test]
    fn a_stack_of_a_strip_above_filling_content_keeps_the_content_in_the_place() {
        let place = stack_over(
            strip("strip"),
            filled_call_of_stack("call", filling_scroll("scroll")),
        );
        let rects = laid_out_all(&place, (400, 520));
        let root = *rects.get("root").expect("the stack");
        let strip = *rects.get("strip").expect("the strip");
        let scroll = the_scrollable(&place, (400, 520));
        assert!(
            (root.height() - 520.0).abs() <= 1.0,
            "the stack is the place's height: {root:?}"
        );
        assert!(
            strip.height() > 0.0 && strip.height() < 100.0,
            "the strip hugs its one line: {strip:?}"
        );
        assert!(
            (scroll.y0 - strip.y1).abs() <= 1.0,
            "the content starts under the strip: {scroll:?} under {strip:?}"
        );
        assert!(
            scroll.y1 <= 521.0,
            "the content's room ends in the place: {scroll:?}"
        );
    }

    /// A `spacer` in a row takes the room its neighbours leave, so what follows it stands at
    /// the row's trailing edge (a bar's status), and a group beside it holds what it holds
    /// rather than taking that room itself.
    /// A `spacer` in a row takes the room its neighbours leave, so what follows it is at the row's
    /// trailing edge (a bar's status), and a group beside it holds what it holds rather than taking
    /// that room itself.
    #[test]
    fn a_spacer_sends_what_follows_it_to_the_rows_trailing_edge() {
        let mut trailing = stack("end", vec![text("b", "trailing")]);
        trailing.kind = "row".to_owned();
        let row = UiNode {
            children: vec![text("a", "leading"), node("spacer", "gap"), trailing],
            ..node("row", "bar")
        };
        let end = laid_out(&row, (800, 200), "end");
        assert!(
            (end.x1 - 800.0).abs() < 1.0,
            "the trailing group ends at the row's edge: {end:?}"
        );
        assert!(end.width() < 200.0, "it hugs its text: {end:?}");
    }

    /// A call of a view draws nothing of its own: what the view's body holds stands as the
    /// container around the call would lay out its own parts. A pane of sections called from a
    /// stack keeps the stack's gap, a call in a page the page's, a call wrapped in another call's
    /// body the same again, and a call that writes a `gap` of its own keeps it.
    #[test]
    fn a_fragments_parts_take_the_gap_of_the_container_it_stands_in() {
        /// How far apart the texts `above` and `below` stand in `kind`, with `gap`, behind
        /// `children`.
        fn spread(kind: &str, gap: Option<&str>, children: Vec<UiNode>) -> f64 {
            let mut container = node(kind, "container");
            if let Some(gap) = gap {
                container.props.insert("gap".to_owned(), Value::text(gap));
            }
            container.children = children;
            let rects = laid_out_all(&container, (400, 600));
            rects["below"].y0 - rects["above"].y1
        }
        // What a container's own parts stand apart by, with no fragment between them.
        fn apart(gap: &str) -> f64 {
            spread(
                "stack",
                Some(gap),
                vec![text("above", "Above"), text("below", "Below")],
            )
        }
        let call = |gap: Option<&str>| {
            let mut body = node("fragment", "call~body");
            body.children = vec![text("above", "Above"), text("below", "Below")];
            let mut call = node("fragment", "call");
            if let Some(gap) = gap {
                call.props.insert("gap".to_owned(), Value::text(gap));
            }
            call.children = vec![body];
            call
        };
        let sections = apart("group");
        assert!(sections > 0.0, "a group of parts stands apart");
        let in_stack = spread("stack", Some("group"), vec![call(None)]);
        assert!(
            (in_stack - sections).abs() < 0.5,
            "the call's parts keep the stack's gap: {in_stack} against {sections}"
        );
        let nested = spread(
            "stack",
            Some("group"),
            vec![UiNode {
                children: vec![call(None)],
                ..node("fragment", "outer")
            }],
        );
        assert!(
            (nested - sections).abs() < 0.5,
            "a call in another's body passes the gap on: {nested} against {sections}"
        );
        let in_page = spread("page", None, vec![call(None)]);
        assert!(
            (in_page - sections).abs() < 0.5,
            "a page lays its parts a group apart: {in_page} against {sections}"
        );
        let in_toolkit_page = spread("ui.Page", None, vec![call(None)]);
        assert!(
            (in_toolkit_page - sections).abs() < 0.5,
            "a call under the toolkit's page takes its sections' gap: {in_toolkit_page} against \
             {sections}"
        );
        let own = spread("stack", Some("group"), vec![call(Some("tight"))]);
        let tight = apart("tight");
        assert!(
            (own - tight).abs() < 0.5,
            "a call that writes its own gap keeps it: {own} against {tight}"
        );
    }

    /// A pane's call comes into a page the view already built: the call built where it stands
    /// takes the page's gap, as one the page was built under does.
    #[test]
    fn a_view_call_put_under_a_toolkit_page_takes_its_gap() {
        fn page(call: &str) -> UiNode {
            let mut body = node("fragment", call);
            body.children = vec![
                text(&format!("{call}~above"), "Above"),
                text(&format!("{call}~below"), "Below"),
            ];
            UiNode {
                children: vec![body],
                ..node("ui.Page", "page")
            }
        }
        let (old, new) = (page("one"), page("two"));
        let mut reconciler = reconciler();
        let built = reconciler.build(&old);
        let updated = reconciler.update(built, &old, &new);
        let harness =
            ui::headless::Driver::new(ui::State::new(), window_content(updated), (500, 600));
        let rects: std::collections::BTreeMap<String, ui::vello::kurbo::Rect> =
            harness.targets().into_iter().collect();
        let gap = rects["two~below"].y0 - rects["two~above"].y1;
        assert!(
            (gap - 24.0).abs() < 0.5,
            "the call put in the page stands its sections a group apart: {gap}"
        );
    }

    /// A page scrolled down is built again when what it holds changes, and the page that comes
    /// keeps the place the person scrolled to: a reading that updates under them does not take
    /// them back to the top.
    #[test]
    fn a_page_built_again_keeps_the_place_the_person_scrolled_to() {
        use tilo_ui_base::widget::Widget;

        fn scroller(widget: &mut dyn Widget) -> &mut ui::widget::Scrollable {
            scroller_in(widget).expect("the page holds a scroller")
        }
        fn page(call: &str) -> UiNode {
            let mut body = node("fragment", call);
            body.children = (0..40)
                .map(|line| text(&format!("{call}-{line}"), "A line of the page"))
                .collect();
            UiNode {
                children: vec![body],
                ..node("ui.Page", "page")
            }
        }
        let (old, new) = (page("one"), page("two"));
        let mut reconciler = reconciler();
        let mut built = reconciler.build(&old);
        {
            let scroll = scroller(built.as_mut());
            scroll.set_viewport_size(720.0, 400.0);
            scroll.set_content_size(720.0, 2000.0);
            scroll.set_offset_y(600.0);
            assert!(
                (scroll.offset_y() - 600.0).abs() < 1e-3,
                "the fixture scrolled"
            );
        }
        let mut updated = reconciler.update(built, &old, &new);
        assert!(
            (scroller(updated.as_mut()).offset_y() - 600.0).abs() < 1e-3,
            "the page built again keeps the place the person scrolled to"
        );
    }

    /// A filled call of a view (`show(r, fill)`, a filled call of another package's view) stands
    /// for the view: the root the view draws takes the call's whole room, as a window's shell does,
    /// rather than hugging its content.
    #[test]
    fn a_filled_view_calls_root_takes_the_calls_room() {
        let mut call = node("fragment", "call");
        call.props.insert("fill".to_owned(), Value::Int(1));
        call.children = vec![stack("root", vec![text("t", "one line")])];
        let view = stack("window", vec![call]);
        let root = laid_out(&view, (400, 600), "root");
        assert!(
            (root.height() - 600.0).abs() < 1.0,
            "the view's root fills the call: {root:?}"
        );
    }

    /// A view's body renders in a fragment of its own inside its call's, and a view whose root is a
    /// call of another view (a mailbox's view listing through its list's view) puts one call inside
    /// the other: a filled call reaches the root the innermost view draws, as it is built and once
    /// the view draws something else there.
    #[test]
    fn a_filled_calls_fill_reaches_the_root_of_the_view_it_calls_through_each_fragment() {
        let body = |key: &str, child: UiNode| UiNode {
            children: vec![child],
            ..node("fragment", key)
        };
        let call = |key: &str, child: UiNode| body(key, body(&format!("{key}~body"), child));
        let view = |root: UiNode| {
            let mut outer = call("outer", call("inner", root));
            outer.props.insert("fill".to_owned(), Value::Int(1));
            stack("window", vec![outer])
        };
        let first = view(stack("root", vec![text("t", "one line")]));
        let root = laid_out(&first, (400, 600), "root");
        assert!(
            (root.height() - 600.0).abs() < 1.0,
            "the innermost view's root fills the outer call: {root:?}"
        );

        let mut reconciler = reconciler();
        let built = reconciler.build(&view(text("empty", "Nothing here")));
        let next = view(stack("root", vec![text("t", "one line")]));
        let updated = reconciler.update(built, &view(text("empty", "Nothing here")), &next);
        let harness =
            ui::headless::Driver::new(ui::State::new(), window_content(updated), (400, 600));
        let root = tilo_ui_base::widget::find_test_id(harness.root_widget(), "root")
            .expect("the root is built")
            .get_rect();
        assert!(
            (root.height() - 600.0).abs() < 1.0,
            "what the view draws next fills the call too: {root:?}"
        );
    }

    /// A grid's `min` is the least width of its columns, never its own: on a phone narrower than
    /// one column it takes the width it is given and holds one column, rather than reaching past
    /// the window. A stack's `min` stays its own least width.
    #[test]
    fn a_grids_least_column_width_is_not_its_own_least_width() {
        let with_min = |kind: &str| {
            let mut child = node(kind, "c");
            child.props.insert("min.rem".to_owned(), Value::Float(22.0));
            placement(&stack("s", Vec::new()), &child).fit.width.min
        };
        assert_eq!(with_min("grid"), None);
        assert_eq!(with_min("stack"), Some(Length::Rem(22.0)));
    }

    /// What a `for` places in a grid (a fragment per item) fills the grid's cells one by one,
    /// rather than each item piling its cells into one; and an item added later takes cells of its
    /// own while those already shown keep their widgets.
    #[test]
    fn a_grids_cells_from_a_for_are_each_a_cell_and_keep_their_widgets() {
        let item = |key: &str, cells: [&str; 3]| UiNode {
            children: cells
                .iter()
                .map(|cell| text(&format!("{key}{cell}"), cell))
                .collect(),
            ..node("fragment", key)
        };
        let grid = |items: Vec<UiNode>| {
            let mut grid = node("grid", "g");
            grid.props.insert("columns".to_owned(), Value::Int(3));
            grid.children = items;
            grid
        };
        let mut reconciler = reconciler();
        let old = grid(vec![item("a", ["Title", "Old", "New"])]);
        let built = reconciler.build(&old);
        let before = identities(&built);
        assert_eq!(
            before.len(),
            3,
            "each of the item's cells is a cell of the grid"
        );
        let new = grid(vec![
            item("a", ["Title", "Old", "New"]),
            item("b", ["Due", "Mon", "Tue"]),
        ]);
        let updated = reconciler.update(built, &old, &new);
        let after = identities(&updated);
        assert_eq!(
            after.len(),
            6,
            "the added item's cells are cells of their own"
        );
        assert_eq!(
            after[..3],
            before[..],
            "the cells already shown keep their widgets"
        );
    }

    /// A stack standing at `x`, `y` from the top leading corner of the layers it is in, as a
    /// floating window stands over the rows of a desktop.
    fn standing_at(key: &str, x: i64, y: i64) -> UiNode {
        let mut stack = stack(key, vec![text(&format!("{key}-text"), "Notes")]);
        stack
            .props
            .insert("at".to_owned(), Value::text("top_leading"));
        stack.props.insert("x".to_owned(), Value::Int(x));
        stack.props.insert("y".to_owned(), Value::Int(y));
        stack
    }

    fn layers_over(children: Vec<UiNode>) -> UiNode {
        let mut base = stack("base", vec![text("base-text", "rows")]);
        base.props.insert("fill".to_owned(), Value::Int(1));
        let mut layers = node("layers", "ly");
        layers.props.insert("fill".to_owned(), Value::Int(1));
        layers.children = std::iter::once(base).chain(children).collect();
        layers
    }

    /// Where `key` stands from the layers' top leading corner.
    fn from_layers(rects: &BTreeMap<String, ui::vello::kurbo::Rect>, key: &str) -> (f64, f64) {
        let layers = rects["ly"];
        let rect = rects
            .get(key)
            .unwrap_or_else(|| panic!("{key} is laid out: {rects:?}"));
        (rect.x0 - layers.x0, rect.y0 - layers.y0)
    }

    /// The rows of a `for` under `layers` each stand where they say, as a stack written straight
    /// in the layers does: a row is a fragment, and the view made of the loop's body one more
    /// inside it, yet each row is a layer of its own rather than one layer piling them. An
    /// argument that does not read the item (`at: .top_leading`) is the row's, on its fragment.
    #[test]
    fn positioned_rows_of_a_for_under_layers_stand_at_their_x_and_y() {
        let row = |key: &str, x: i64, y: i64| {
            let mut stack = standing_at(key, x, y);
            let at = stack.props.remove("at").expect("the stack names its place");
            let mut body = node("fragment", &format!("{key}~body"));
            body.children = vec![stack];
            let mut row = node("fragment", &format!("{key}~row"));
            row.props.insert("at".to_owned(), at);
            row.children = vec![body];
            row
        };
        let view = layers_over(vec![
            standing_at("direct", 40, 30),
            UiNode {
                children: vec![row("a", 320, 160), row("b", 80, 400)],
                ..node("fragment", "for")
            },
        ]);
        let rects = laid_out_all(&view, (1280, 800));
        assert_eq!(from_layers(&rects, "direct"), (40.0, 30.0));
        assert_eq!(from_layers(&rects, "a"), (320.0, 160.0), "{rects:?}");
        assert_eq!(from_layers(&rects, "b"), (80.0, 400.0), "{rects:?}");
    }

    /// What an `if` places under `layers` stands where it says, as a stack written straight in
    /// the layers does.
    #[test]
    fn a_positioned_stack_an_if_places_under_layers_stands_at_its_x_and_y() {
        let view = layers_over(vec![UiNode {
            children: vec![standing_at("shown", 320, 160)],
            ..node("fragment", "if")
        }]);
        let rects = laid_out_all(&view, (1280, 800));
        assert_eq!(from_layers(&rects, "shown"), (320.0, 160.0), "{rects:?}");
    }
}
