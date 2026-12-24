//! The window's one shell, composed from its views' shells. Each view builds its own shell
//! (`ui.NavShell`, `std` builds one for every frame). The window shows them as the columns of one:
//! the root's sidebar and overview, and the content, header and kind of the window after it
//! (workspace-model.md). Composing them is the platform's, as is what holds for any shell of a
//! window, whoever built it:
//! - a header never repeats what its column's content offers: an action the content shows as a
//!   button, or toggles with a control bound to the state it toggles;
//! - a header never repeats a title its content edits as its large title;
//! - a window offers search once: beside an overview, the next column's header has none.
//!
//! The window after the root's keeps its own keys in the composed tree, each carrying [`DETAIL`],
//! so what its controls report reaches its view.

use crate::adapter::{PART, kind};
use crate::{Event, UiNode, Value};

/// What the keys of the window after the root's carry in the composed tree.
pub const DETAIL: &str = tilo_render_protocol::patch::DETAIL;

/// The event of the composed shell that goes back from the window after the root's.
pub const BACK: &str = "back";

/// The prop of a view's shell that says the window opened it as a page of its own: it stands
/// over what the window showed, a list beside it or not, and carries Back.
pub const PAGE: &str = tilo_render_protocol::patch::PAGE;

/// Whether `tree` is a view opened as a page of its own ([`PAGE`]).
#[must_use]
pub fn is_page(tree: &UiNode) -> bool {
    fn marked(node: &UiNode) -> bool {
        node.props.get(PAGE) == Some(&Value::Bool(true)) || node.children.iter().any(marked)
    }
    marked(tree)
}

/// The prop of a composed shell whose window has nothing at all to list, so it shows the app's one
/// state where its columns are ([`nothing_listed`]).
pub const NOTHING_LISTED: &str = "nothing_listed";

fn shell_kind() -> String {
    kind("NavShell")
}

#[must_use]
pub fn shell_of(tree: &UiNode) -> Option<&UiNode> {
    if tree.kind == shell_kind() {
        return Some(tree);
    }
    if tree.kind == "fragment" {
        return tree.children.iter().find_map(shell_of);
    }
    None
}

/// What a view draws beside its shell: a sheet, a dialog or a menu stands in the window's top
/// layer, so it is never dropped with the fragments around the shell.
#[must_use]
pub fn surfaces(tree: &UiNode) -> Vec<UiNode> {
    fn find(tree: &UiNode, out: &mut Vec<UiNode>) -> bool {
        if tree.kind == shell_kind() {
            return true;
        }
        if tree.kind != "fragment" {
            return false;
        }
        let mut at = None;
        for (index, child) in tree.children.iter().enumerate() {
            if find(child, out) {
                at = Some(index);
                break;
            }
        }
        let Some(at) = at else {
            return false;
        };
        for (index, child) in tree.children.iter().enumerate() {
            if index != at {
                out.push(child.clone());
            }
        }
        true
    }
    let mut out = Vec::new();
    find(tree, &mut out);
    out
}

/// The window's root: its `shell`, filled by the window, and the surfaces drawn beside it over
/// it. A view with no sheets beside it is the shell alone.
#[must_use]
pub fn with_surfaces(shell: UiNode, beside: Vec<UiNode>) -> UiNode {
    if beside.is_empty() {
        return shell;
    }
    let mut shell = shell;
    shell.props.insert("fill".to_owned(), Value::Float(1.0));
    let mut root = UiNode::empty("layers", &format!("{}~beside", shell.key));
    root.children.push(shell);
    root.children.extend(beside);
    root
}

#[must_use]
pub fn as_shell(tree: &UiNode) -> UiNode {
    if let Some(shell) = shell_of(tree) {
        return shell.clone();
    }
    let mut shell = UiNode::empty(&shell_kind(), &format!("{}~shell", tree.key));
    let content = if row(tree) {
        framed(tree, &shell.key)
    } else {
        // The window's content fills the room it is given: a view's root is a call of a view, a
        // fragment that draws nothing and takes no width unless it says `fill`, so the view that
        // stands in the shell asks for the room the window gives it. A page keeps its own
        // height and its gutter: `fill` on a page means the page fills its pane, which reads
        // the side gutter away, so a page root grows and scrolls in the shell instead.
        let mut content = tree.clone();
        if content.kind != "page" {
            content.props.insert("fill".to_owned(), Value::Float(1.0));
        }
        content
    };
    shell
        .children
        .push(part("content", &shell.key, vec![content]));
    shell
}

fn row(tree: &UiNode) -> bool {
    row_like(&tree.kind)
}

/// Whether a node of `kind` is a row of a list: what a list shows of an item, whose own
/// commands answer while that row is selected rather than for the window.
pub(crate) fn row_like(node_kind: &str) -> bool {
    [
        kind("ListRow"),
        kind("TreeViewRow"),
        kind("SwipeRow"),
        kind("ListItem"),
    ]
    .iter()
    .any(|row| row.as_str() == node_kind)
}

/// A row as a window's content: a page from its top, at the readable measure, scrolling under the
/// header. A view that is not a row keeps the column: a body that fills (a `layers`, a canvas)
/// fills it.
fn framed(tree: &UiNode, owner: &str) -> UiNode {
    let mut stack = UiNode::empty("stack", &format!("{owner}#stack"));
    stack
        .props
        .insert("gap".to_owned(), Value::Text("section".to_owned()));
    stack.children.push(tree.clone());
    let mut page = UiNode::empty("page", &format!("{owner}#page"));
    page.children.push(stack);
    let mut scroll = UiNode::empty(&kind("Scroll"), &format!("{owner}#scroll"));
    scroll.children.push(page);
    scroll
}

fn part(name: &str, owner: &str, children: Vec<UiNode>) -> UiNode {
    let mut node = UiNode::empty(PART, &format!("{owner}#{name}"));
    node.props
        .insert("name".to_owned(), Value::Text(name.to_owned()));
    node.children = children;
    node
}

pub(crate) fn part_children<'a>(shell: &'a UiNode, name: &str) -> &'a [UiNode] {
    shell
        .children
        .iter()
        .find(|child| {
            child.kind == PART
                && matches!(child.props.get("name"), Some(Value::Text(part)) if part == name)
        })
        .map_or(&[], |child| child.children.as_slice())
}

/// The content the shell's views give: their named `content` part where one stands, else the
/// children they gave without a part's name, which are the shell's default part.
fn content_children(shell: &UiNode) -> Vec<UiNode> {
    let named = part_children(shell, "content");
    if named.is_empty() {
        shell
            .children
            .iter()
            .filter(|child| child.kind != PART)
            .cloned()
            .collect()
    } else {
        named.to_vec()
    }
}

fn with_part(mut shell: UiNode, name: &str, children: Vec<UiNode>) -> UiNode {
    let owner = shell.key.clone();
    shell.children.retain(|child| {
        !(child.kind == PART
            && matches!(child.props.get("name"), Some(Value::Text(part)) if part == name))
    });
    if !children.is_empty() {
        shell.children.push(part(name, &owner, children));
    }
    shell
}

#[must_use]
pub fn has_overview(shell: &UiNode) -> bool {
    !part_children(shell, "overview").is_empty()
}

/// The prop naming the title of the view a list is under, and the one naming how many things that
/// title counts: what [`ui::widget::VirtualListProps`] reads, which the shell hands the lists of
/// its content column (`view_title`, `view_count`).
const VIEW_TITLE: &str = "view_title";
const VIEW_COUNT: &str = "view_count";

/// What the window `shell` shows, as its headers name it: its content column's title (the page, the
/// record, the place the window is at), else its overview's, else its sidebar's, and nothing where
/// none of them names one. A desktop names its tab, its switcher entry and its assistive-technology
/// node by this.
#[must_use]
pub fn shown_title(shell: &UiNode) -> Option<&str> {
    ["title", "overview_title", "sidebar_title"]
        .iter()
        .find_map(|prop| match shell.props.get(*prop) {
            Some(Value::Text(title)) => {
                let title = title.trim();
                (!title.is_empty()).then_some(title)
            }
            _ => None,
        })
}

/// The tree with each titled view's title handed to the lists it holds: a list whose rows all stand
/// in one group then heads no group of them when that heading says what the view's title already
/// says (the same words, counting the same rows left to do), so the title over the list says it
/// once. A view's title is the one its content header reads (`title:` and `count:`), and it reaches
/// the lists of that column under whatever the app puts between them. A shell's other columns say
/// their own things and hand nothing: an overview lists under its own title.
#[must_use]
pub fn titled_lists(mut node: UiNode) -> UiNode {
    hand_title(&mut node, None);
    node
}

pub(crate) type Title = (String, Option<i64>);

fn content_title(node: &UiNode) -> Option<Title> {
    let words = match node.props.get("title") {
        Some(Value::Text(title)) if !title.trim().is_empty() => title.clone(),
        _ => return None,
    };
    let count = match node.props.get("count") {
        Some(Value::Int(count)) => Some(*count),
        _ => None,
    };
    Some((words, count))
}

/// The title [`titled_lists`] hands the node at `path` (keys from `tree`'s children down), as
/// `tree`'s nodes over it hand it down: what a subtree normalized on its own is handed
/// ([`hand_title`]).
pub(crate) fn title_at(tree: &UiNode, path: &[String]) -> Option<Title> {
    let mut node = tree;
    let mut title: Option<Title> = None;
    for key in path {
        let shell = is_shell(node);
        let here = if shell { content_title(node) } else { title };
        let child = node.children.iter().find(|child| child.key == *key)?;
        title = (!shell || is_content_part(child)).then_some(here).flatten();
        node = child;
    }
    title
}

fn is_shell(node: &UiNode) -> bool {
    crate::adapter::component_name(&node.kind) == Some("NavShell")
}

fn is_content_part(child: &UiNode) -> bool {
    child.kind == PART
        && matches!(child.props.get("name"), Some(Value::Text(name)) if name == "content")
}

/// Hand `title` down the tree: into a list that stands in it, and into what the tree holds.
pub(crate) fn hand_title(node: &mut UiNode, title: Option<&Title>) {
    let shell = is_shell(node);
    let here = if shell {
        content_title(node)
    } else {
        title.cloned()
    };
    if let Some((words, count)) = &here
        && crate::adapter::component_name(&node.kind) == Some("VirtualList")
    {
        node.props
            .insert(VIEW_TITLE.to_owned(), Value::Text(words.clone()));
        match count {
            Some(count) => node.props.insert(VIEW_COUNT.to_owned(), Value::Int(*count)),
            None => node.props.remove(VIEW_COUNT),
        };
    }
    for child in &mut node.children {
        // A shell gives its title to the column it heads, and none to the others.
        let content = !shell || is_content_part(child);
        if content {
            hand_title(child, here.as_ref());
        } else {
            hand_title(child, None);
        }
    }
}

#[must_use]
pub fn offers_switch(shell: &UiNode) -> bool {
    ["actions", "overview_actions"].into_iter().any(|name| {
        part_children(shell, name)
            .iter()
            .any(|node| node.kind == kind("ViewTabs"))
    })
}

const HEADER_PROPS: &[&str] = &[
    "title",
    "title_short",
    "count",
    "content_kind",
    "content_key",
];

/// Whether `nodes` only stand in for content not chosen yet: empty states, or nothing.
fn placeholder(nodes: &[UiNode]) -> bool {
    nodes.iter().all(|node| {
        node.kind == kind("EmptyState")
            || (node.kind == "fragment" && placeholder(&node.children))
            // A start state can sit under an optional overlay such as an import preview.
            // Once the overlay opens, its controls make this real content.
            || (node.kind == "layers"
                && !node.children.is_empty()
                && placeholder(&node.children))
    })
}

/// The window's shell: the root's shell, with the window after it (its shell, keys carrying
/// [`DETAIL`]) as its content column. Beside an overview the next column is the content; in place
/// of the root's content it is pushed, with Back: a shell that can go back carries the event
/// [`BACK`], which the window answers itself. Beside a sidebar, a root whose content only stands in
/// for what the sidebar chooses (a chat's channels over "No channel open") has nothing to go back
/// to: the sidebar is how one goes elsewhere. A window with nothing at all to list shows the app's
/// own state for it once, alone ([`nothing_listed`]).
#[must_use]
pub fn compose(root: &UiNode, detail: Option<&UiNode>) -> UiNode {
    nothing_listed(at_window(root, detail))
}

fn only_states(node: &UiNode) -> bool {
    let wrapper = node.kind == PART
        || [
            "fragment",
            "stack",
            "column",
            "row",
            "grid",
            "page",
            "primary",
            "secondary",
            "spacer",
        ]
        .contains(&node.kind.as_str())
        || node.kind == kind("Scroll");
    node.kind == kind("EmptyState") || (wrapper && node.children.iter().all(only_states))
}

fn first_state(nodes: &[UiNode]) -> Option<&UiNode> {
    fn state(node: &UiNode) -> Option<&UiNode> {
        if node.kind == kind("EmptyState") {
            return Some(node);
        }
        node.children.iter().find_map(state)
    }
    nodes.iter().find_map(state)
}

/// The window with nothing at all to list: one empty state spanning it, where the overview, the
/// content and the inspector stand, and no column drawing a second one beside it. The app says what
/// it has none of where that list would stand (a chat's places over "No channels yet"), and what is
/// where the thing it chooses would show ("No channel open"). While neither holds a list nor a
/// thing (no channel at all, a first run), the window shows the app's words once
/// ([`tilo_ui_nav::NavShell::nothing_listed`]), on the screen a window opens on, so a narrow window
/// fronts the same state whichever column stood in front before. The app's words are all it adds:
/// the state's title, its icon and the line under them are the ones it declared. Its bar keeps the
/// actions its columns offered, so the way to make the first thing is there at every width, and the
/// columns come back with the first one.
///
/// A sidebar whose header carries the app's own controls (a notebook's File menu, the marks of the
/// accounts a mailbox reads) is chrome, not a state: folding the window around its state would hide
/// the only way to the commands that fill it. Such a window keeps its columns, each state where its
/// column stands.
#[must_use]
pub fn nothing_listed(mut shell: UiNode) -> UiNode {
    let sidebar_kept = !part_children(&shell, "sidebar").is_empty()
        && !part_children(&shell, "sidebar_actions").is_empty();
    if sidebar_kept {
        return shell;
    }
    // The places' state first, since it says what the list would hold; then the overview's, the
    // list's own; then the content's, which says what would stand there. A view gives its
    // content without a part's name (the shell's default part), so the shell's unnamed children
    // are its content when no named content part stands beside them.
    let mut state = None;
    for name in ["sidebar", "overview", "content"] {
        let children: Vec<UiNode> = if name == "content" {
            content_children(&shell)
        } else {
            part_children(&shell, name).to_vec()
        };
        if !children.iter().all(only_states) {
            return shell;
        }
        if state.is_none() {
            state = first_state(&children).cloned();
        }
    }
    let Some(state) = state else {
        return shell;
    };
    // The bar keeps what the columns offered: the way to make the first thing is there, where the
    // column that held it is gone.
    let offered_actions = part_children(&shell, "actions");
    let bar = if offered_actions.is_empty() {
        part_children(&shell, "overview_actions").to_vec()
    } else {
        offered_actions.to_vec()
    };
    // The state stands where the content stood: a content given without a name goes with it,
    // so the one column never holds the app's state and what it replaced alike.
    shell.children.retain(|child| child.kind == PART);
    shell = with_part(shell, "sidebar", Vec::new());
    shell = with_part(shell, "overview", Vec::new());
    shell = with_part(shell, "actions", bar);
    shell = with_part(shell, "content", vec![state]);
    shell
        .props
        .insert(NOTHING_LISTED.to_owned(), Value::Bool(true));
    // The window opens on its one state: no column keeps a front for a column that is gone.
    shell.props.remove("pane");
    shell
}

/// Whether the window's body holds only an empty state: nothing is chosen or open there, so a
/// one-column window has nothing to show in the body and opens on its sidebar instead.
#[must_use]
pub fn shows_nothing(shell: &UiNode) -> bool {
    let content = part_children(shell, "content");
    !content.is_empty() && placeholder(content)
}

/// Whether the list the window offers in `part` (its overview, or a sidebar of places or a tree)
/// has nothing to choose: no rows to pick and no empty state of its own. A one-column window
/// whose list is empty opens on the body's state instead, the only thing there is to show.
#[must_use]
pub fn lists_nothing(shell: &UiNode, part: &str) -> bool {
    let children = part_children(shell, part);
    children.is_empty() || (!children.iter().any(draws_rows) && first_state(children).is_none())
}

/// Whether `node` draws rows a person chooses from: a list, a tree, a grid, a table or the
/// sidebar's places.
fn draws_rows(node: &UiNode) -> bool {
    matches!(
        node.kind.as_str(),
        "ui.VirtualList"
            | "ui.TreeView"
            | "ui.MediaGrid"
            | "ui.DataTable"
            | "ui.ListItem"
            | "ui.NavList"
            | "ui.NavItem"
    ) || node.children.iter().any(draws_rows)
}

/// Present a one-column window's whole-empty body in its list: the body holds only the start
/// state and the list has nothing to choose, so a copy of that state is drawn in the list's body,
/// under the list's own header, while the body's own stands beside it (a one-column window shows
/// only the list, and an emptied body column leaves the reading layout nothing to settle on). A
/// detail column's "‹" would say the person came from somewhere.
/// Return the two keys so the window can route the copy to the original event.
pub(crate) fn mirror_in_list(shell: &mut UiNode) -> Option<(String, String)> {
    let name = if has_overview(shell) {
        "overview"
    } else {
        "sidebar"
    };
    let state = first_state(part_children(shell, "content"))?;
    let copy = prefixed(state, "list#");
    let route = (copy.key.clone(), state.key.clone());
    let part = part_mut(shell, name)?;
    if let Some(docked) = first_mut(part, &|node| node.kind == kind("Docked")) {
        docked.children.insert(0, copy);
    } else {
        part.children.insert(0, copy);
    }
    Some(route)
}

fn part_mut<'a>(shell: &'a mut UiNode, name: &str) -> Option<&'a mut UiNode> {
    shell.children.iter_mut().find(|child| {
        child.kind == PART
            && matches!(
                child.props.get("name"),
                Some(Value::Text(part)) if part == name
            )
    })
}

/// The first node of `node`'s subtree, itself included, that `want` holds.
fn first_mut<'a>(node: &'a mut UiNode, want: &dyn Fn(&UiNode) -> bool) -> Option<&'a mut UiNode> {
    if want(node) {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| first_mut(child, want))
}

/// Whether `key` names a node in `tree`.
#[must_use]
pub fn holds_key(tree: &UiNode, key: &str) -> bool {
    tree.key == key || tree.children.iter().any(|child| holds_key(child, key))
}

/// The event an empty state offering the window's primary action runs it by.
pub const OFFERED: &str = "act";

/// The window's primary action as its bar's control: its key, the words it reads by and what
/// pressing it runs.
fn primary_action(shell: &UiNode) -> Option<(String, String, Event)> {
    ["actions", "overview_actions"]
        .into_iter()
        .flat_map(|part| part_children(shell, part))
        .find_map(|node| {
            let primary = node.kind == kind("Button")
                && node.props.get("role") == Some(&Value::text("primary"));
            let Some(Value::Text(label)) = node.props.get("label") else {
                return None;
            };
            let press = node.events.get("press")?;
            (primary && press.invokes.is_some())
                .then(|| (node.key.clone(), label.clone(), press.clone()))
        })
}

/// A populated tree on its own screen has no body bar. Keep its creation command
/// reachable there too. The two bars can trade places without rebuilding the view.
pub(crate) fn tree_primary(shell: &mut UiNode) -> Option<(String, String)> {
    fn contains_tree(node: &UiNode) -> bool {
        node.kind == "ui.TreeView" || node.children.iter().any(contains_tree)
    }
    if has_overview(shell) || !part_children(shell, "sidebar").iter().any(contains_tree) {
        return None;
    }
    let (key, label, press) = primary_action(shell)?;
    let button = part_children(shell, "actions")
        .iter()
        .find(|node| node.key == key)?;
    let copy = prefixed(button, "list#");
    let bar = part_mut(shell, "sidebar_actions")?;
    if bar.children.iter().any(|node| {
        node.props.get("role") == Some(&Value::text("primary"))
            || node.props.get("label") == Some(&Value::text(label.as_str()))
            || node.events.get("press") == Some(&press)
    }) {
        return None;
    }
    let mapping = (copy.key.clone(), key);
    bar.children.insert(0, copy);
    Some(mapping)
}

/// Let the empty states of `columns` offer the window's primary action: a state that says
/// nothing is there yet is also where the first one is made. A state that names its own action
/// keeps it. At a size that stands the columns beside the body the window offers the action in
/// its bar too; a one-column window's front column has no bar control of the body's, so its
/// state is where the way to fill it stands, with `message` naming it under the state's words.
///
/// Answers each state that offers it, by key, with the key of the bar's control: a press of the
/// state is a press of that control, which the view declared with what it runs on (the open
/// notebook a note is made in), so the app runs it as the view gave it, wherever the window
/// draws it.
pub fn offer_primary(
    shell: &mut UiNode,
    columns: &[&str],
    message: Option<&str>,
) -> Vec<(String, String)> {
    let Some((control, label, press)) = primary_action(shell) else {
        return Vec::new();
    };
    let mut offered = Vec::new();
    for column in columns {
        let Some(part) = shell.children.iter_mut().find(|child| {
            child.kind == PART
                && matches!(
                    child.props.get("name"),
                    Some(Value::Text(name)) if name == column
                )
        }) else {
            continue;
        };
        for node in &mut part.children {
            offer_state(node, &label, &press, message, &mut offered);
        }
    }
    offered
        .into_iter()
        .map(|state| (state, control.clone()))
        .collect()
}

/// Put `label`, `press` and `message` in the empty state `node` holds, where it names no action
/// yet: the line under the state's words says what the control beside it starts. The keys of the
/// states that offer it go in `offered`.
fn offer_state(
    node: &mut UiNode,
    label: &str,
    press: &Event,
    message: Option<&str>,
    offered: &mut Vec<String>,
) {
    if node.kind == kind("EmptyState") && !node.props.contains_key("action") {
        node.props.insert("action".to_owned(), Value::text(label));
        if let Some(message) = message
            && !node.props.contains_key("message")
        {
            node.props
                .insert("message".to_owned(), Value::text(message));
        }
        node.events.insert(OFFERED.to_owned(), press.clone());
        offered.push(node.key.clone());
        return;
    }
    for child in &mut node.children {
        offer_state(child, label, press, message, offered);
    }
}

fn show_playing_track(node: &mut UiNode) {
    if node.kind == "ui.MediaTransport" {
        node.props.remove("controls_only");
    } else {
        for child in &mut node.children {
            show_playing_track(child);
        }
    }
}

fn at_window(root: &UiNode, detail: Option<&UiNode>) -> UiNode {
    let overview = has_overview(root);
    let mut shell = root.clone();
    let chooses =
        !part_children(root, "sidebar").is_empty() && placeholder(part_children(root, "content"));
    // A view opened as a page of its own stands over what the window showed, a list beside it or
    // not, and Back returns to it.
    let page = detail.is_some_and(is_page);
    if page || (!overview && !chooses && (detail.is_some() || !root.events.contains_key(BACK))) {
        // A pushed document takes precedence. At the root, keep the view's own
        // Back handler and its live availability for navigation within the view.
        shell.events.insert(BACK.to_owned(), Event::default());
        shell
            .props
            .insert("can_go_back".to_owned(), Value::Bool(detail.is_some()));
    }
    let Some(detail) = detail else {
        return shell;
    };
    // A window after the root's that shows one thing with views of its own (a list it draws, or the
    // switch between the views its type declares) moves the window there: the window's shell is
    // its, with the root's sidebar (the places to go back by) where the view brings none of its
    // own, and the root's list and its controls step aside. The window is built anew where it
    // moves to, so its bar is the one what it shows offers, never a merge of the two.
    if has_overview(detail) || offers_switch(detail) {
        let mut moved = detail.clone();
        // The window keeps the root's places (the way back beside what it shows) while the root
        // offers any; a root that lists nothing beside its content hands the places to the view
        // that moves the window, which lists its own.
        let (places, own_places) = places_for(root, detail);
        moved = with_part(moved, "sidebar", places);
        for name in ["can_go_back", "back", "pane"] {
            if let Some(value) = root.props.get(name) {
                moved.props.insert((*name).to_owned(), value.clone());
            }
        }
        // The title over those places is the one that names them: the view's own where they are
        // its, the root's where they are the root's.
        if !own_places {
            match root.props.get("sidebar_title") {
                Some(value) => {
                    moved
                        .props
                        .insert("sidebar_title".to_owned(), value.clone());
                }
                None => {
                    moved.props.remove("sidebar_title");
                }
            }
        }
        if page {
            // The page moved the window where it stands, and Back returns from it all the same.
            moved.events.insert(BACK.to_owned(), Event::default());
            moved
                .props
                .insert("can_go_back".to_owned(), Value::Bool(true));
        } else if root.events.contains_key(BACK) {
            moved.events.insert(BACK.to_owned(), Event::default());
        }
        return header_rules(moved);
    }
    for name in HEADER_PROPS {
        match detail.props.get(*name) {
            Some(value) => {
                shell.props.insert((*name).to_owned(), value.clone());
            }
            None => {
                shell.props.remove(*name);
            }
        }
    }
    // A detail with its own inspector owns that column while it is in front.
    // Otherwise keep the root's inspector, as for a selection in Files.
    if let Some(inspector) = detail.children.iter().find(|node| {
        node.kind == PART
            && matches!(node.props.get("name"), Some(Value::Text(name)) if name == "inspector")
    }) {
        shell = with_part(shell, "inspector", inspector.children.clone());
        for name in ["inspector_open", "inspector_collapse"] {
            shell.props.remove(name);
            if let Some(value) = detail.props.get(name) {
                shell.props.insert(name.to_owned(), value.clone());
            }
        }
    }
    // A player can omit its track while the content presents the cover and
    // title. The band stays mounted when we replace that content, so it must
    // identify what is playing again, even on an unrelated detail page.
    if let Some(band) = shell.children.iter_mut().find(|child| {
        child.kind == PART
            && matches!(child.props.get("name"), Some(Value::Text(name)) if name == "band")
    }) {
        show_playing_track(band);
    }
    let shell = bring_places(shell, detail, page || (!overview && !chooses));
    let mut actions: Vec<UiNode> = part_children(detail, "actions").to_vec();
    if has_overview(&shell) {
        // The overview's header searches for the window.
        actions.retain(|node| node.kind != kind("SearchButton"));
    }
    let content = part_children(detail, "content").to_vec();
    // The leading controls belong to the content just like its actions.
    // A list opened over a document must not keep editing the hidden
    // document. Back composes the original toolbar from the root again.
    let shell = with_part(shell, "leading", part_children(detail, "leading").to_vec());
    let shell = with_part(shell, "actions", actions);
    with_part(shell, "content", content)
}

/// The places a window shows beside the view it moves into: the root's, the way back beside what
/// it shows, while the root offers any; a root that lists nothing beside its content hands the
/// window to the view that moves it, which lists its own. The flag says they are the view's.
fn places_for(root: &UiNode, view: &UiNode) -> (Vec<UiNode>, bool) {
    let root_places = part_children(root, "sidebar");
    if root_places.is_empty() {
        (part_children(view, "sidebar").to_vec(), true)
    } else {
        (root_places.to_vec(), false)
    }
}

/// A pushed page can supply navigation within the document, such as a book's
/// contents. Beside an overview, the root's places still navigate that list.
fn bring_places(shell: UiNode, view: &UiNode, pushed: bool) -> UiNode {
    let places = part_children(view, "sidebar");
    if places.is_empty() || (!pushed && !part_children(&shell, "sidebar").is_empty()) {
        return shell;
    }
    let mut shell = with_part(shell, "sidebar", places.to_vec());
    shell = with_part(
        shell,
        "sidebar_actions",
        part_children(view, "sidebar_actions").to_vec(),
    );
    // The view that supplies the sidebar also decides how it collapses.
    // A library opened directly at a section should show that section on
    // a narrow display, with the other sections available in its drawer.
    for prop in ["sidebar_title", "sidebar_collapse", "sidebar_open"] {
        if let Some(value) = view.props.get(prop) {
            shell.props.insert(prop.to_owned(), value.clone());
        } else {
            shell.props.remove(prop);
        }
    }
    shell
}

/// Apply the header rules to the composed shell: its bar repeats no action its content or its
/// sidebar offers (an empty sidebar's "New channel"), whichever part the bar's controls stand in. A
/// title the content shows as its own heading is the shell's business, not the window's: the shell
/// leaves it to the heading and takes it back once that scrolls away.
#[must_use]
pub fn header_rules(mut shell: UiNode) -> UiNode {
    let mut shown: Vec<String> = Vec::new();
    let mut bound: Vec<(String, String)> = Vec::new();
    for part in ["content", "sidebar"] {
        for node in part_children(&shell, part) {
            offered(node, &mut shown, &mut bound);
        }
    }
    let repeated = |node: &UiNode, event: &str| -> bool {
        let label = match node.props.get("label") {
            Some(Value::Text(label)) => label.as_str(),
            _ => "",
        };
        // A label names a control only where it says something: an icon-only button named for
        // assistive technology alone is no line of the content, so the bar keeps it.
        (!label.trim().is_empty() && shown.iter().any(|shown| shown == label))
            || node
                .events
                .get(event)
                .and_then(|event| event.toggles.as_ref())
                .is_some_and(|toggled| bound.contains(toggled))
    };
    let kept = |node: &UiNode| -> Option<UiNode> {
        if node.kind == kind("Button") {
            return (!repeated(node, "press")).then(|| node.clone());
        }
        if node.kind == kind("MenuButton") {
            let mut menu = node.clone();
            menu.children
                .retain(|item| item.kind != kind("MenuItem") || !repeated(item, "choose"));
            // The commands the menu holds, wherever the view's calls and loops put them (a loop of
            // commands stands in a fragment), and those it is given as actions of the resource it
            // offers.
            let commands = crate::adapter::description_of(node).is_some_and(|description| {
                crate::adapter::part_components(node, description, "items")
                    .iter()
                    .any(|item| item.kind == kind("MenuItem") && !repeated(item, "choose"))
            }) || matches!(
                node.props.get("actions"),
                Some(Value::List(items)) if !items.is_empty()
            );
            return commands.then_some(menu);
        }
        Some(node.clone())
    };
    for part in ["actions", "overview_actions"] {
        let children = part_children(&shell, part);
        let mut actions: Vec<UiNode> = Vec::new();
        for node in children.iter().filter_map(&kept) {
            // The same call twice is one control to a person: a read run again and a bar's own
            // addition can both name it, and the bar lists it once. A press that opens a view
            // says no call, so two of those are two controls.
            let call = node
                .events
                .get("press")
                .filter(|event| event.invokes.is_some());
            let already = call.is_some_and(|call| {
                actions
                    .iter()
                    .any(|kept: &UiNode| kept.events.get("press") == Some(call))
            });
            if !already {
                actions.push(node);
            }
        }
        shell = with_part(shell, part, actions);
    }
    shell
}

/// What `node`'s content offers: the labels of the actions it draws itself and the fields its
/// controls are bound to.
fn offered(node: &UiNode, shown: &mut Vec<String>, bound: &mut Vec<(String, String)>) {
    if node.kind == kind("Button")
        && node.events.contains_key("press")
        && let Some(Value::Text(label)) = node.props.get("label")
        && !label.trim().is_empty()
    {
        shown.push(label.clone());
    }
    // An empty state's one call to action is drawn by the widget itself, so its label is the
    // state's, not a button's.
    if node.kind == kind("EmptyState")
        && let Some(Value::Text(label)) = node.props.get("action")
    {
        shown.push(label.clone());
    }
    if let Some((target, field)) = node.binding.as_ref().and_then(|binding| binding.field()) {
        bound.push((target.to_owned(), field.to_owned()));
    }
    for child in &node.children {
        offered(child, shown, bound);
    }
}

#[must_use]
pub fn prefixed(node: &UiNode, prefix: &str) -> UiNode {
    if prefix.is_empty() {
        return node.clone();
    }
    UiNode {
        kind: node.kind.clone(),
        key: format!("{prefix}{}", node.key),
        props: node.props.clone(),
        binding: node.binding.clone(),
        events: node.events.clone(),
        anchor: node.anchor.clone(),
        children: node
            .children
            .iter()
            .map(|child| prefixed(child, prefix))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(kind_name: &str, key: &str, props: &[(&str, Value)]) -> UiNode {
        let mut node = UiNode::empty(&kind(kind_name), key);
        for (name, value) in props {
            node.props.insert((*name).to_owned(), value.clone());
        }
        node
    }

    fn button(key: &str, label: &str) -> UiNode {
        let mut button = node("Button", key, &[("label", Value::text(label))]);
        button.events.insert("press".to_owned(), Event::default());
        button
    }

    fn shell(key: &str, parts: Vec<(&str, Vec<UiNode>)>, props: &[(&str, Value)]) -> UiNode {
        let mut shell = node("NavShell", key, props);
        for (name, children) in parts {
            shell.children.push(part(name, key, children));
        }
        shell
    }

    fn find(node: &UiNode, key: &str) -> Option<UiNode> {
        if node.key == key {
            return Some(node.clone());
        }
        node.children.iter().find_map(|child| find(child, key))
    }

    fn stack(key: &str, children: Vec<UiNode>) -> UiNode {
        let mut stack = UiNode::empty("stack", key);
        stack.children = children;
        stack
    }

    #[test]
    fn the_open_clip_can_show_its_queue_beside_the_player_and_give_the_column_back() {
        let library = shell(
            "library",
            vec![
                ("content", vec![node("ListRow", "clip", &[])]),
                ("inspector", vec![node("Button", "sort", &[])]),
            ],
            &[
                ("inspector_open", Value::Bool(false)),
                ("inspector_collapse", Value::text("drawer")),
            ],
        );
        let clip = shell(
            "clip",
            vec![
                ("content", vec![node("VideoPlayer", "player", &[])]),
                ("inspector", vec![node("Button", "queue", &[])]),
            ],
            &[("inspector_open", Value::Bool(true))],
        );
        let playing = compose(&library, Some(&prefixed(&clip, DETAIL)));
        assert!(holds_key(&playing, &format!("{DETAIL}queue")));
        assert!(holds_key(&playing, &format!("{DETAIL}player")));
        assert!(!holds_key(&playing, "sort"));
        assert_eq!(
            playing.props.get("inspector_open"),
            Some(&Value::Bool(true))
        );
        assert!(!playing.props.contains_key("inspector_collapse"));
        let back = compose(&library, None);
        assert!(holds_key(&back, "sort"));
        assert_eq!(back.props.get("inspector_open"), Some(&Value::Bool(false)));
    }

    #[test]
    fn a_window_s_titles_reach_the_lists_of_its_content_column() {
        let titled = shell(
            "today",
            vec![
                ("overview", vec![node("VirtualList", "places", &[])]),
                (
                    "content",
                    vec![stack("column", vec![node("VirtualList", "rows", &[])])],
                ),
            ],
            &[("title", Value::text("Today")), ("count", Value::Int(2))],
        );
        let handed = titled_lists(titled);
        let list =
            |key: &str| -> UiNode { find(&handed, key).expect("the list stands where it was") };
        let rows = list("rows");
        assert_eq!(
            rows.props.get("view_title"),
            Some(&Value::text("Today")),
            "the content list hears the title over it"
        );
        assert_eq!(rows.props.get("view_count"), Some(&Value::Int(2)));
        assert!(
            !list("places").props.contains_key("view_title"),
            "the overview lists under its own title"
        );
    }

    #[test]
    fn a_window_with_no_title_hands_none_to_its_lists() {
        let untitled = shell(
            "places",
            vec![("content", vec![node("VirtualList", "rows", &[])])],
            &[],
        );
        let handed = titled_lists(untitled);
        assert!(
            !part_children(&handed, "content")[0]
                .props
                .contains_key("view_title"),
            "no title stands over the list: its headings stand as they say"
        );
    }

    #[test]
    fn switching_content_keeps_only_the_visible_documents_tools() {
        let editor = shell(
            "notebook",
            vec![
                ("sidebar", vec![node("TreeView", "tree", &[])]),
                ("leading", vec![node("Toolbar", "format", &[])]),
                ("content", vec![node("Scroll", "note", &[])]),
            ],
            &[],
        );
        let list = shell(
            "notes",
            vec![("content", vec![node("VirtualList", "rows", &[])])],
            &[],
        );
        let open = compose(&editor, Some(&list));
        assert!(part_children(&open, "leading").is_empty());
        assert_eq!(part_children(&open, "sidebar")[0].key, "tree");
        let other = prefixed(&editor, DETAIL);
        let switched = compose(&editor, Some(&other));
        assert_eq!(part_children(&switched, "leading")[0].key, "detail~format");
        let back = compose(&editor, None);
        assert_eq!(part_children(&back, "leading")[0].key, "format");
    }

    #[test]
    fn the_next_window_is_the_content_beside_an_overview_and_its_header_searches_not() {
        let root = shell(
            "root",
            vec![
                ("overview", vec![node("VirtualList", "list", &[])]),
                ("overview_actions", vec![node("SearchButton", "s", &[])]),
                ("content", vec![node("EmptyState", "none", &[])]),
            ],
            &[("overview_title", Value::text("All notes"))],
        );
        let detail = prefixed(
            &shell(
                "note",
                vec![
                    (
                        "actions",
                        vec![node("SearchButton", "s2", &[]), button("pin", "Pin")],
                    ),
                    ("content", vec![node("Scroll", "body", &[])]),
                ],
                &[
                    ("title", Value::text("Q3 plan")),
                    ("content_kind", Value::text("document")),
                ],
            ),
            DETAIL,
        );
        let composed = compose(&root, Some(&detail));
        assert_eq!(composed.key, "root", "the root's shell stays");
        assert_eq!(composed.props.get("title"), Some(&Value::text("Q3 plan")));
        assert_eq!(
            composed.props.get("overview_title"),
            Some(&Value::text("All notes"))
        );
        let content: Vec<&str> = part_children(&composed, "content")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(content, ["detail~body"]);
        let actions: Vec<&str> = part_children(&composed, "actions")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(actions, ["detail~pin"], "one search, the overview's");
        assert!(
            !composed.events.contains_key(BACK),
            "beside an overview, the shell goes back by itself"
        );
        // A page's window pushes the next one, with Back.
        let page = shell(
            "page",
            vec![("content", vec![node("Scroll", "c", &[])])],
            &[],
        );
        let pushed = compose(&page, Some(&detail));
        assert!(pushed.events.contains_key(BACK));
        assert_eq!(pushed.props.get("can_go_back"), Some(&Value::Bool(true)));
        let alone = compose(&page, None);
        assert_eq!(alone.props.get("can_go_back"), Some(&Value::Bool(false)));
        // Beside a sidebar over a placeholder, the sidebar chooses: no Back.
        let channels = shell(
            "channels",
            vec![
                ("sidebar", vec![node("NavList", "nav", &[])]),
                ("content", vec![node("EmptyState", "none", &[])]),
            ],
            &[],
        );
        let chosen = compose(&channels, Some(&detail));
        assert!(!chosen.events.contains_key(BACK));
        assert_eq!(chosen.props.get("can_go_back"), None);
    }

    /// A view opened as a page of its own (`open(r, view: v)`) carries Back even beside an
    /// overview: it stands over what the window showed, and Back returns to it.
    #[test]
    fn a_page_of_its_own_goes_back_beside_an_overview() {
        let root = shell(
            "root",
            vec![
                ("overview", vec![node("VirtualList", "list", &[])]),
                ("content", vec![node("EmptyState", "none", &[])]),
            ],
            &[("overview_title", Value::text("All notes"))],
        );
        let page = prefixed(
            &shell(
                "note",
                vec![("content", vec![node("Scroll", "body", &[])])],
                &[("page", Value::Bool(true))],
            ),
            DETAIL,
        );
        let composed = compose(&root, Some(&page));
        assert!(
            composed.events.contains_key(BACK),
            "the page carries Back beside the overview"
        );
        assert_eq!(composed.props.get("can_go_back"), Some(&Value::Bool(true)));
    }

    #[test]
    fn a_window_after_the_roots_with_a_list_of_its_own_moves_the_window_there() {
        let root = shell(
            "home",
            vec![
                ("overview", vec![node("VirtualList", "inbox", &[])]),
                (
                    "overview_actions",
                    vec![
                        node("SearchButton", "search", &[]),
                        button("new-task", "New task"),
                    ],
                ),
                ("content", vec![node("EmptyState", "nothing", &[])]),
            ],
            &[
                ("overview_title", Value::text("Inbox")),
                ("overview_count", Value::Int(4)),
            ],
        );
        let project = prefixed(
            &shell(
                "project",
                vec![
                    ("overview", vec![node("VirtualList", "tasks", &[])]),
                    (
                        "overview_actions",
                        vec![
                            node("SearchButton", "search-p", &[]),
                            button("add", "New task"),
                            node("ViewTabs", "views", &[]),
                        ],
                    ),
                    ("content", vec![node("EmptyState", "none", &[])]),
                ],
                &[
                    ("overview_title", Value::text("Launch")),
                    ("overview_count", Value::Int(2)),
                    ("content_kind", Value::text("document")),
                ],
            ),
            DETAIL,
        );
        let composed = compose(&root, Some(&project));
        let overview: Vec<&str> = part_children(&composed, "overview")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(
            overview,
            ["detail~tasks"],
            "the window moved to the project"
        );
        assert_eq!(
            composed.props.get("overview_title"),
            Some(&Value::text("Launch"))
        );
        assert_eq!(composed.props.get("overview_count"), Some(&Value::Int(2)));
        let actions: Vec<&str> = part_children(&composed, "overview_actions")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(
            actions,
            ["detail~search-p", "detail~add", "detail~views"],
            "the project's own bar, its switch with it"
        );
    }

    #[test]
    fn a_player_names_the_song_while_its_cover_page_is_away() {
        let mut stack = UiNode::empty("stack", "player");
        stack.children.push(node(
            "MediaTransport",
            "transport",
            &[
                ("controls_only", Value::Bool(true)),
                ("title", Value::text("First Light")),
            ],
        ));
        let home = shell(
            "home",
            vec![
                ("band", vec![stack]),
                ("content", vec![node("Image", "cover", &[])]),
            ],
            &[],
        );
        let songs = shell(
            "songs",
            vec![("content", vec![node("VirtualList", "tracks", &[])])],
            &[],
        );
        let open = compose(&home, Some(&songs));
        assert!(find(&open, "cover").is_none());
        let player = find(&open, "transport").expect("the player stays mounted");
        assert_eq!(player.props.get("title"), Some(&Value::text("First Light")));
        assert!(!player.props.contains_key("controls_only"));
        let back = compose(&home, None);
        assert!(find(&back, "cover").is_some());
        assert_eq!(
            find(&back, "transport")
                .expect("the player stays mounted")
                .props
                .get("controls_only"),
            Some(&Value::Bool(true))
        );
    }

    #[test]
    fn opening_a_book_replaces_the_shelf_places_until_back() {
        let shelf = shell(
            "library",
            vec![
                ("sidebar", vec![node("NavList", "collections", &[])]),
                ("sidebar_actions", vec![button("add", "Add collection")]),
                ("content", vec![node("MediaGrid", "books", &[])]),
            ],
            &[
                ("sidebar_title", Value::text("Library")),
                ("sidebar_open", Value::Bool(false)),
                ("content_key", Value::text("favorites")),
            ],
        );
        let book = prefixed(
            &shell(
                "book",
                vec![
                    ("sidebar", vec![node("Scroll", "chapters", &[])]),
                    ("content", vec![node("Reading", "page", &[])]),
                ],
                &[("sidebar_title", Value::text("Contents"))],
            ),
            DETAIL,
        );
        let open = compose(&shelf, Some(&book));
        assert_eq!(
            open.props.get("sidebar_title"),
            Some(&Value::text("Contents"))
        );
        assert!(find(&open, "detail~chapters").is_some());
        assert!(find(&open, "collections").is_none());
        assert!(part_children(&open, "sidebar_actions").is_empty());
        assert!(!open.props.contains_key("sidebar_open"));
        assert!(!open.props.contains_key("content_key"));
        assert_eq!(open.props.get("can_go_back"), Some(&Value::Bool(true)));
        let back = compose(&shelf, None);
        assert!(find(&back, "collections").is_some());
        assert_eq!(
            back.props.get("content_key"),
            Some(&Value::text("favorites"))
        );
    }

    /// A view that moves the window into what it shows brings its own places beside it when the
    /// window had none of its own: a page window's library lists history and bookmarks there.
    #[test]
    fn a_view_that_moves_the_window_brings_its_own_places_where_the_window_had_none() {
        let page = shell(
            "page",
            vec![("content", vec![node("EmptyState", "none", &[])])],
            &[],
        );
        let library = prefixed(
            &shell(
                "library",
                vec![
                    ("sidebar", vec![node("NavList", "places", &[])]),
                    ("content", vec![node("VirtualList", "pages", &[])]),
                ],
                &[
                    ("sidebar_title", Value::text("Library")),
                    ("title_short", Value::text("Ch 1")),
                    ("sidebar_collapse", Value::Enum("drawer".into())),
                    ("content_kind", Value::text("list")),
                ],
            ),
            DETAIL,
        );
        let composed = compose(&page, Some(&library));
        assert_eq!(
            composed.props.get("title_short"),
            Some(&Value::text("Ch 1"))
        );
        let sidebar: Vec<&str> = part_children(&composed, "sidebar")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(
            sidebar,
            ["detail~places"],
            "the library's places stand beside what it lists"
        );
        assert_eq!(
            composed.props.get("sidebar_title"),
            Some(&Value::text("Library")),
            "and the title over them names them"
        );
        assert_eq!(
            composed.props.get("sidebar_collapse"),
            Some(&Value::Enum("drawer".into()))
        );
        // The window's own places stay the window's, a view's own beside.
        let root = shell(
            "home",
            vec![
                ("sidebar", vec![node("NavList", "inbox", &[])]),
                ("content", vec![node("EmptyState", "none", &[])]),
            ],
            &[],
        );
        let note = prefixed(
            &shell(
                "note",
                vec![
                    ("sidebar", vec![node("NavList", "own", &[])]),
                    ("content", vec![node("Scroll", "body", &[])]),
                ],
                &[],
            ),
            DETAIL,
        );
        let composed = compose(&root, Some(&note));
        let sidebar: Vec<&str> = part_children(&composed, "sidebar")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(sidebar, ["inbox"], "the window's places are the window's");
        let composed = compose(&root, Some(&library));
        assert!(!composed.props.contains_key("sidebar_collapse"));
    }

    #[test]
    fn a_header_repeats_no_button_its_content_has() {
        let build = || {
            let mut title = node("TextInput", "t", &[("title", Value::Int(1))]);
            title.binding = None;
            let mut more = node("MenuButton", "more", &[("label", Value::text("More"))]);
            let mut item = node("MenuItem", "add", &[("label", Value::text("Increment"))]);
            item.events.insert("choose".to_owned(), Event::default());
            more.children.push(item);
            shell(
                "page",
                vec![
                    (
                        "actions",
                        vec![
                            node("SearchButton", "s", &[]),
                            button("dec", "Decrement"),
                            more,
                            button("share", "Share"),
                        ],
                    ),
                    (
                        "content",
                        vec![UiNode {
                            children: vec![
                                title,
                                button("c-dec", "Decrement"),
                                button("c-inc", "Increment"),
                            ],
                            ..UiNode::empty("stack", "body")
                        }],
                    ),
                ],
                &[("title", Value::text("Counter"))],
            )
        };
        let ruled = header_rules(build());
        let actions: Vec<&str> = part_children(&ruled, "actions")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(actions, ["s", "share"], "an emptied More menu goes too");
        assert_eq!(
            ruled.props.get("title"),
            Some(&Value::text("Counter")),
            "the bar keeps the title: the shell hides it while the page's heading shows it"
        );
    }

    // A header action drawn as its icon alone is named for assistive technology, not by a label:
    // the content's own icon-only buttons say nothing, so they mark nothing repeated and the bar
    // keeps every one of its actions.
    #[test]
    fn a_bar_keeps_its_icon_only_actions_beside_the_content_s_empty_labels() {
        let action = |key: &str, label: &str, name: Option<&str>, icon: Option<&str>| {
            let mut props = vec![("label", Value::text(label))];
            if let Some(icon) = icon {
                props.push(("icon", Value::text(icon)));
                props.push(("icon_only", Value::Bool(true)));
            }
            if let Some(name) = name {
                props.push(("accessible_name", Value::text(name)));
            }
            let mut button = node("Button", key, &props);
            // Each runs a call of its own, as a real view's controls do.
            let press = Event {
                toggles: Some((key.to_owned(), "on".to_owned())),
                ..Event::default()
            };
            button.events.insert("press".to_owned(), press);
            button
        };
        let bare = shell(
            "calendar",
            vec![
                (
                    "actions",
                    vec![
                        action("event", "New event", None, Some("plus")),
                        action("help", "", Some("Keyboard shortcuts"), Some("circle-help")),
                        action("sync", "", Some("Sync calendars"), Some("refresh")),
                    ],
                ),
                (
                    "content",
                    vec![
                        action("prev", "", Some("Previous week"), Some("chevron-left")),
                        action("next", "", Some("Next week"), Some("chevron-right")),
                    ],
                ),
            ],
            &[],
        );
        let ruled = header_rules(bare);
        let actions: Vec<&str> = part_children(&ruled, "actions")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(
            actions,
            ["event", "help", "sync"],
            "the bar keeps the actions named for a reader alone"
        );
    }

    // One bar lists one call once: the same press that a read ran again put in the bar twice is
    // one control to a person.
    #[test]
    fn a_bar_lists_the_same_call_once() {
        let call = |key: &str| {
            let mut button = button(key, "New task");
            let press = Event {
                invokes: Some(crate::Invocation {
                    resource: "so.tilo.tasks".to_owned(),
                    key: None,
                    action: "new_task".to_owned(),
                    press: None,
                    whole: false,
                }),
                ..Event::default()
            };
            button.events.insert("press".to_owned(), press);
            button
        };
        let ruled = header_rules(shell(
            "tasks",
            vec![("actions", vec![call("new"), call("new-again")])],
            &[],
        ));
        let actions: Vec<&str> = part_children(&ruled, "actions")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(actions, ["new"], "the same call stands once");
    }

    #[test]
    fn a_bar_steps_aside_for_the_call_to_action_its_empty_content_offers() {
        // No channels yet: the empty state is where the first one is made, so the bar does not
        // offer the same action twice. Once the state goes, the bar keeps it.
        let empty = |key: &str| node("EmptyState", key, &[("action", Value::text("New channel"))]);
        let bare = shell(
            "channels",
            vec![
                ("actions", vec![button("new", "New channel")]),
                ("content", vec![empty("none")]),
            ],
            &[],
        );
        let ruled = header_rules(bare);
        assert!(
            part_children(&ruled, "actions").is_empty(),
            "the empty state's own action is the only one"
        );

        // The same rule where the window's controls stand over an overview's column.
        let over = shell(
            "channels",
            vec![
                (
                    "overview_actions",
                    vec![button("new", "New channel"), button("find", "Find")],
                ),
                ("content", vec![empty("none")]),
            ],
            &[],
        );
        let ruled = header_rules(over);
        let actions: Vec<&str> = part_children(&ruled, "overview_actions")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(
            actions,
            ["find"],
            "an overview bar keeps only what it alone offers"
        );

        // The same where the sidebar lists nothing and its empty state makes the first one.
        let listing_nothing = shell(
            "channels",
            vec![
                ("actions", vec![button("new", "New channel")]),
                ("sidebar", vec![empty("none")]),
                ("content", vec![node("EmptyState", "unopened", &[])]),
            ],
            &[],
        );
        assert!(
            part_children(&header_rules(listing_nothing), "actions").is_empty(),
            "the sidebar's empty state holds the one New channel"
        );

        let filled = shell(
            "channels",
            vec![
                ("actions", vec![button("new", "New channel")]),
                ("content", vec![button("channel", "# general")]),
            ],
            &[],
        );
        let ruled = header_rules(filled);
        assert_eq!(
            part_children(&ruled, "actions").len(),
            1,
            "the bar keeps its primary once the content offers nothing"
        );
    }

    /// The window is named by what it shows: the page its content column heads, else the place its
    /// overview does, else its sidebar's, and by nothing where the shell names none of them.
    #[test]
    fn the_window_is_named_by_the_title_its_shell_heads_what_it_shows_with() {
        let content = shell(
            "tasks",
            vec![("content", vec![])],
            &[
                ("sidebar_title", Value::text("Tasks")),
                ("title", Value::text("Today")),
            ],
        );
        assert_eq!(shown_title(&content), Some("Today"));

        let overview = shell(
            "notes",
            vec![("overview", vec![])],
            &[
                ("sidebar_title", Value::text("Notes")),
                ("overview_title", Value::text("Q3 plan")),
            ],
        );
        assert_eq!(
            shown_title(&overview),
            Some("Q3 plan"),
            "the column beside the sidebar names what is open in it"
        );

        let sidebar = shell(
            "files",
            vec![("sidebar", vec![])],
            &[("sidebar_title", Value::text("Files"))],
        );
        assert_eq!(shown_title(&sidebar), Some("Files"));

        let unnamed = shell("blank", vec![], &[("title", Value::text("   "))]);
        assert_eq!(shown_title(&unnamed), None, "a blank heading names nothing");
    }

    fn empty_places() -> (UiNode, UiNode) {
        let empty = |key: &str, title: &str| {
            node(
                "EmptyState",
                key,
                &[
                    ("title", Value::text(title)),
                    ("icon", Value::text("hash")),
                    (
                        "message",
                        Value::text("Channels are where your workspace talks."),
                    ),
                ],
            )
        };
        let places = empty("none", "No channels yet");
        let unopened = empty("unopened", "No channel open");
        (places, unopened)
    }

    /// An app's line for what its content pane says while nothing is open stands there until a
    /// page opens in it: the page takes the pane, and the line comes back when the page closes.
    #[test]
    fn a_layered_start_state_is_empty_only_until_its_preview_opens() {
        let mut layers = UiNode::empty("layers", "body");
        layers.children.push(node("EmptyState", "start", &[]));
        let window = |body| shell("window", vec![("content", vec![body])], &[]);
        assert!(shows_nothing(&window(layers.clone())));
        layers.children.push(button("preview", "Review import"));
        assert!(!shows_nothing(&window(layers)));
    }

    #[test]
    fn an_apps_content_placeholder_stands_until_a_page_opens_in_it() {
        let placeholder = node(
            "EmptyState",
            "unopened",
            &[("title", Value::text("No article selected"))],
        );
        let root = shell(
            "feeds",
            vec![
                (
                    "overview",
                    vec![stack("list", vec![button("row", "A quiet morning")])],
                ),
                ("content", vec![placeholder]),
            ],
            &[("content_kind", Value::Enum("reading".to_owned()))],
        );
        let alone = compose(&root, None);
        let content = part_children(&alone, "content");
        assert_eq!(
            content.first().and_then(|state| state.props.get("title")),
            Some(&Value::text("No article selected")),
            "the window says nothing is open where the article would read: {content:?}"
        );

        let page = shell(
            "article",
            vec![(
                "content",
                vec![node(
                    "Text",
                    "body",
                    &[("text", Value::text("The streets are empty."))],
                )],
            )],
            &[("title", Value::text("A quiet morning"))],
        );
        let opened = compose(&root, Some(&page));
        assert!(
            find(&opened, "unopened").is_none(),
            "the page takes the pane, and the line with it"
        );
        assert!(
            find(&opened, "body").is_some(),
            "what opened stands where the line did"
        );
    }

    #[test]
    fn a_window_with_nothing_at_all_to_list_shows_one_state_alone() {
        let (places, unopened) = empty_places();
        let bare = shell(
            "channels",
            vec![
                ("actions", vec![button("new", "New channel")]),
                ("sidebar", vec![places]),
                ("content", vec![unopened]),
            ],
            &[("sidebar_title", Value::text("Channels"))],
        );
        let composed = compose(&bare, None);
        assert_eq!(
            composed.props.get("nothing_listed"),
            Some(&Value::Bool(true)),
            "the window says it lists nothing"
        );
        assert!(
            part_children(&composed, "sidebar").is_empty(),
            "the places draw no second state"
        );
        assert!(
            find(&composed, "unopened").is_none(),
            "nor what stood where a thing would"
        );
        let content = part_children(&composed, "content");
        assert_eq!(
            content.len(),
            1,
            "one state stands where the columns do: {content:?}"
        );
        assert_eq!(
            content[0].props.get("title"),
            Some(&Value::text("No channels yet")),
            "the words the app declares for what it has none of, once"
        );
        assert_eq!(
            content[0].props.get("message"),
            Some(&Value::text("Channels are where your workspace talks.")),
            "with the line it says the thing is for"
        );
        let actions: Vec<&str> = part_children(&composed, "actions")
            .iter()
            .map(|node| node.key.as_str())
            .collect();
        assert_eq!(actions, ["new"], "the bar keeps the way to make the first");
        // The window opens on that one state: no column keeps the front of one that is gone.
        assert!(!composed.props.contains_key("pane"));
    }

    #[test]
    fn a_window_whose_sidebar_holds_the_app_s_commands_keeps_its_columns() {
        // An empty notebook: its places say they list nothing, and the sidebar's header keeps the
        // File menu that imports what would fill it. Folding the window around one state would
        // take that menu, the sidebar's name and the way in away, so the columns stand.
        let (places, unopened) = empty_places();
        let menu = node("MenuButton", "file", &[("label", Value::text("File"))]);
        let notebook = shell(
            "notes",
            vec![
                ("actions", vec![button("new", "New note")]),
                ("sidebar_actions", vec![menu]),
                ("sidebar", vec![places]),
                ("content", vec![unopened.clone()]),
            ],
            &[("sidebar_title", Value::text("Notes"))],
        );
        let composed = compose(&notebook, None);
        assert!(
            !composed.props.contains_key("nothing_listed"),
            "the window keeps its columns"
        );
        assert_eq!(
            part_children(&composed, "sidebar")
                .iter()
                .map(|node| node.key.as_str())
                .collect::<Vec<_>>(),
            ["none"],
            "the places' state stands where the places do"
        );
        assert!(
            find(&composed, "unopened").is_some(),
            "and what stands where a note would stays there"
        );
        assert_eq!(
            part_children(&composed, "sidebar_actions")
                .iter()
                .map(|node| node.key.as_str())
                .collect::<Vec<_>>(),
            ["file"],
            "the File menu stays in the sidebar's header"
        );
        assert_eq!(
            composed.props.get("sidebar_title"),
            Some(&Value::text("Notes")),
            "the sidebar keeps its name, which names the window"
        );
        assert_eq!(
            shown_title(&composed),
            Some("Notes"),
            "and the window is named by it while no note is open"
        );
        assert_eq!(
            part_children(&composed, "actions")
                .iter()
                .map(|node| node.key.as_str())
                .collect::<Vec<_>>(),
            ["new"],
            "the bar still offers the way to start the first note"
        );

        // A header's controls have no row to stand in without the column: the window folds as it
        // did, and its bar keeps what its content offered.
        let headless = shell(
            "notes",
            vec![
                ("actions", vec![button("new", "New note")]),
                ("sidebar_actions", vec![node("MenuButton", "file", &[])]),
                ("content", vec![unopened]),
            ],
            &[],
        );
        let folded = compose(&headless, None);
        assert_eq!(
            folded.props.get("nothing_listed"),
            Some(&Value::Bool(true)),
            "with no places column, one state stands for the window"
        );
    }

    #[test]
    fn a_window_that_lists_something_keeps_its_columns() {
        let (places, unopened) = empty_places();
        // The places hold a place to choose: the window lists it, and what stands where a thing
        // would shows beside it.
        let listing = shell(
            "channels",
            vec![
                ("actions", vec![button("new", "New channel")]),
                ("sidebar", vec![node("NavList", "nav", &[])]),
                ("content", vec![unopened]),
            ],
            &[],
        );
        let composed = compose(&listing, None);
        assert!(!composed.props.contains_key("nothing_listed"));
        assert!(!part_children(&composed, "sidebar").is_empty());
        assert_eq!(part_children(&composed, "content").len(), 1);

        // Nothing to choose from and something chosen: a conversation open in a window whose places
        // say they hold none keeps both.
        let opened = shell(
            "channels",
            vec![
                ("sidebar", vec![places.clone()]),
                (
                    "content",
                    vec![node("Text", "said", &[("text", Value::text("# design"))])],
                ),
            ],
            &[],
        );
        assert!(!compose(&opened, None).props.contains_key("nothing_listed"));

        // The window after the root's brings something to show: both columns stand.
        let root = shell(
            "channels",
            vec![
                ("actions", vec![button("new", "New channel")]),
                ("sidebar", vec![places]),
                ("content", vec![node("EmptyState", "unopened", &[])]),
            ],
            &[],
        );
        let detail = prefixed(
            &shell(
                "conversation",
                vec![(
                    "content",
                    vec![node("Text", "said", &[("text", Value::text("hello"))])],
                )],
                &[("title", Value::text("# design"))],
            ),
            DETAIL,
        );
        let composed = compose(&root, Some(&detail));
        assert!(!composed.props.contains_key("nothing_listed"));
        assert_eq!(
            composed.props.get("title"),
            Some(&Value::text("# design")),
            "the window shows the conversation"
        );
    }

    #[test]
    fn a_row_view_with_no_shell_of_its_own_is_drawn_in_a_page() {
        let row = node(
            "ListRow",
            "summary",
            &[("title", Value::text("Take the bins out"))],
        );
        let shelled = as_shell(&row);
        assert_eq!(shelled.kind, kind("NavShell"), "the window's shell");
        let content = part_children(&shelled, "content");
        let [scroll] = content else {
            panic!("the shell's content, not {:?}", content.len());
        };
        assert_eq!(
            scroll.kind,
            kind("Scroll"),
            "a page scrolls under the header"
        );
        let [page] = scroll.children.as_slice() else {
            panic!("the scroll holds the page");
        };
        assert_eq!(page.kind, "page", "the page pads it and holds its measure");
        let [stack] = page.children.as_slice() else {
            panic!("the page holds the stack");
        };
        assert_eq!(stack.kind, "stack");
        assert_eq!(
            stack.children.first().map(|node| node.key.as_str()),
            Some("summary"),
            "the view's own tree, whole"
        );
        let filling = node("layers", "shell", &[]);
        let filled = as_shell(&filling);
        let content = part_children(&filled, "content");
        assert_eq!(
            content.first().map(|node| node.key.as_str()),
            Some("shell"),
            "a body that fills the window keeps the column"
        );
        // A view's root is a call of a view, a fragment that takes no width unless it asks: the
        // window's content asks for the room the window gives it.
        let mut body = UiNode::empty("fragment", "body");
        body.children.push(node("layers", "inside", &[]));
        let wrapped = as_shell(&body);
        let content = part_children(&wrapped, "content");
        assert_eq!(
            content.first().map(|node| node.kind.as_str()),
            Some("fragment")
        );
        assert!(
            content
                .first()
                .is_some_and(|node| node.props.contains_key("fill")),
            "the window's content fills the room it is given"
        );
        // A page asks for the room itself and keeps its gutter: `fill` on a page would read its
        // side gutter away (a page that fills its pane has no sides), so the shell leaves a page
        // root at its own height to scroll in the room.
        let doc = UiNode::empty("page", "doc");
        let wrapped = as_shell(&doc);
        let content = part_children(&wrapped, "content");
        assert_eq!(content.first().map(|node| node.kind.as_str()), Some("page"));
        assert!(
            !content
                .first()
                .is_some_and(|node| node.props.contains_key("fill")),
            "a page keeps its own height and its gutter"
        );
    }

    #[test]
    fn a_window_with_nothing_listed_gives_its_content_once() {
        // An app gives its content without a part's name, and its sidebar holds only the empty
        // state of the place: the window folds to that one state, and its content column holds
        // it once, never the state beside what it replaced.
        let mut window = node("NavShell", "window", &[("title", Value::text("Disks"))]);
        window.children.push(part(
            "sidebar",
            "window",
            vec![node("EmptyState", "none", &[])],
        ));
        window.children.push(node("EmptyState", "content", &[]));
        let folded = nothing_listed(window);
        assert!(
            folded.props.contains_key(NOTHING_LISTED),
            "the window folds to its one state"
        );
        let content = content_children(&folded);
        assert_eq!(content.len(), 1, "one content view, never two: {content:?}");
        assert_eq!(
            content[0].key, "none",
            "the sidebar's state stands in content"
        );
    }

    /// A view that draws a sheet beside its shell keeps it: the sheet is the window's top layer
    /// over the shell, never dropped with the fragments around the shell.
    #[test]
    fn a_sheet_beside_a_shell_is_kept_over_it() {
        let mut body = UiNode::empty("fragment", "body");
        body.children
            .push(shell("window", vec![], &[("title", Value::text("Files"))]));
        body.children.push(node(
            "ModalDialog",
            "sheet",
            &[("title", Value::text("About"))],
        ));
        let beside = surfaces(&body);
        assert_eq!(beside.len(), 1, "the sheet stands beside the shell");
        assert_eq!(beside[0].key, "sheet");
        let root = with_surfaces(as_shell(&body), beside);
        assert_eq!(root.kind, "layers", "the sheet stands over the shell");
        assert_eq!(
            root.children
                .iter()
                .map(|child| child.key.as_str())
                .collect::<Vec<_>>(),
            ["window", "sheet"]
        );
        assert_eq!(
            root.children[0].props.get("fill"),
            Some(&Value::Float(1.0)),
            "the shell fills the window it stands in"
        );
    }
}
