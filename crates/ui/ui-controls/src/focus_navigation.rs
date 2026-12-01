//! Spatial focus policy shared by native and portable hosts.
use taffy::NodeId;
use vello::kurbo::Rect;
use winit::keyboard::NamedKey;

#[derive(Debug, Clone, Copy)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}
impl Direction {
    pub fn from_key(key: NamedKey) -> Option<Self> {
        match key {
            NamedKey::ArrowUp => Some(Self::Up),
            NamedKey::ArrowDown => Some(Self::Down),
            NamedKey::ArrowLeft => Some(Self::Left),
            NamedKey::ArrowRight => Some(Self::Right),
            _ => None,
        }
    }
}
/// Keep tree order for ties, as the native host always has.
pub fn next(
    current: (NodeId, Rect),
    candidates: impl IntoIterator<Item = (NodeId, Rect)>,
    direction: Direction,
) -> Option<NodeId> {
    let center = current.1.center();
    let mut best = None;
    let mut best_score = f64::MAX;
    for (id, rect) in candidates {
        if id == current.0 {
            continue;
        }
        let delta = rect.center() - center;
        let (primary, cross, eligible) = match direction {
            Direction::Up => (-delta.y, delta.x.abs(), delta.y < -1.0),
            Direction::Down => (delta.y, delta.x.abs(), delta.y > 1.0),
            Direction::Left => (-delta.x, delta.y.abs(), delta.x < -1.0),
            Direction::Right => (delta.x, delta.y.abs(), delta.x > 1.0),
        };
        let score = primary + cross * 2.0;
        if eligible && score < best_score {
            best_score = score;
            best = Some(id);
        }
    }
    best
}

use taffy::TaffyTree;
use tilo_ui_base::widget::Widget;

/// Whether `widget` and what it has stay out of the focus order: the `hidden` flag of its accessibility
/// node, read through [`Widget::accessibility_hidden`] so traversal does not build each node (and
/// resolve its translated name) for one flag.
pub fn hidden(widget: &dyn Widget) -> bool {
    let hidden = widget.accessibility_hidden();
    debug_assert_eq!(
        hidden,
        widget
            .accessibility_root()
            .is_some_and(|node| node.state.hidden),
        "{}: Widget::accessibility_hidden disagrees with the hidden flag of its accessibility node",
        widget.name(),
    );
    hidden
}
type NodeOwners = std::collections::HashMap<NodeId, *mut dyn Widget>;

fn laid_out_children<'w>(
    node_id: NodeId,
    widget: &'w dyn Widget,
    taffy: &TaffyTree<()>,
    owners: &NodeOwners,
) -> Vec<(&'w dyn Widget, NodeId)> {
    let children = widget.children();
    if let [child] = children.as_slice()
        && owners.get(&node_id).is_some_and(|&owner| {
            !std::ptr::addr_eq(owner.cast_const(), std::ptr::from_ref(widget))
        })
    {
        return vec![(*child, node_id)];
    }
    let child_nodes = taffy.children(node_id).unwrap_or_default();
    let children: Vec<(&'w dyn Widget, NodeId)> = children.into_iter().zip(child_nodes).collect();
    // A container painted in one order and read in another (a shell's sidebar drawn over the
    // content it stands beside) names the order the keyboard walks its children in.
    let Some(order) = widget.focus_child_order() else {
        return children;
    };
    let mut slots: Vec<Option<(&'w dyn Widget, NodeId)>> = children.into_iter().map(Some).collect();
    order
        .into_iter()
        .filter_map(|index| slots.get_mut(index).and_then(Option::take))
        .collect()
}

fn collect_focusable(
    node_id: NodeId,
    widget: &dyn Widget,
    taffy: &TaffyTree<()>,
    owners: &NodeOwners,
    order: &mut Vec<NodeId>,
) {
    let Ok(_entry) = tilo_ui_base::widget::bound_nodes::enter_widget(widget) else {
        return;
    };
    if widget.is_focusable() && widget.is_enabled() {
        order.push(node_id);
    }
    for (child_widget, child_node) in laid_out_children(node_id, widget, taffy, owners) {
        collect_focusable(child_node, child_widget, taffy, owners, order);
    }
}
fn find_trap_focusables(
    node_id: NodeId,
    widget: &dyn Widget,
    taffy: &TaffyTree<()>,
    owners: &NodeOwners,
) -> Option<Vec<NodeId>> {
    let Ok(_entry) = tilo_ui_base::widget::bound_nodes::enter_widget(widget) else {
        return None;
    };
    for (child_widget, child_node) in laid_out_children(node_id, widget, taffy, owners) {
        if let Some(inner) = find_trap_focusables(child_node, child_widget, taffy, owners) {
            return Some(inner);
        }
    }
    if widget.traps_focus() {
        let mut order = Vec::new();
        collect_focusable(node_id, widget, taffy, owners, &mut order);
        return Some(order);
    }
    None
}

/// The deepest trapping subtree owns the keyboard order.
pub fn order(
    root: NodeId,
    widget: &dyn Widget,
    taffy: &TaffyTree<()>,
    owners: &NodeOwners,
) -> (Vec<NodeId>, bool) {
    if let Some(order) = find_trap_focusables(root, widget, taffy, owners) {
        return (order, true);
    }
    let mut order = vec![];
    collect_focusable(root, widget, taffy, owners, &mut order);
    (order, false)
}

/// The same deepest-trap policy through an admitted composition map, `child_order` naming the
/// order a node walks its children in where that differs from the layout's (`None` as drawn).
pub fn mapped_order(
    root: NodeId,
    taffy: &TaffyTree<()>,
    inspect: impl Fn(NodeId) -> (bool, bool, bool),
    child_order: impl Fn(NodeId) -> Option<Vec<usize>>,
) -> (Vec<NodeId>, bool) {
    fn trap(
        node: NodeId,
        taffy: &TaffyTree<()>,
        inspect: &mut impl FnMut(NodeId) -> (bool, bool, bool),
        child_order: &impl Fn(NodeId) -> Option<Vec<usize>>,
    ) -> Option<NodeId> {
        let (_, traps, hidden) = inspect(node);
        if hidden {
            return None;
        }
        for child in walked_children(node, taffy, child_order) {
            if let Some(found) = trap(child, taffy, inspect, child_order) {
                return Some(found);
            }
        }
        traps.then_some(node)
    }
    let mut inspected = std::collections::HashMap::new();
    let mut inspect_once = |node| *inspected.entry(node).or_insert_with(|| inspect(node));
    let trapped = trap(root, taffy, &mut inspect_once, &child_order);
    let mut pending = vec![trapped.unwrap_or(root)];
    let mut order = Vec::new();
    while let Some(node) = pending.pop() {
        let (focusable, _, hidden) = inspect_once(node);
        if hidden {
            continue;
        }
        if focusable {
            order.push(node);
        }
        pending.extend(walked_children(node, taffy, &child_order).into_iter().rev());
    }
    (order, trapped.is_some())
}

/// The children of `node` in the order a keyboard walks them: the order `child_order` names,
/// else as they are laid out.
fn walked_children(
    node: NodeId,
    taffy: &TaffyTree<()>,
    child_order: &impl Fn(NodeId) -> Option<Vec<usize>>,
) -> Vec<NodeId> {
    let children = taffy.children(node).unwrap_or_default();
    let Some(order) = child_order(node) else {
        return children;
    };
    let mut slots: Vec<Option<NodeId>> = children.into_iter().map(Some).collect();
    order
        .into_iter()
        .filter_map(|index| slots.get_mut(index).and_then(Option::take))
        .collect()
}
#[allow(
    clippy::option_option,
    reason = "the outer Option is whether focus changes; the inner one is the new, possibly empty, focus"
)]
pub fn reconcile_trap(
    active: &mut bool,
    before: &mut Option<NodeId>,
    focused: Option<NodeId>,
    order: &[NodeId],
    trapped: bool,
    entry: Option<NodeId>,
) -> Option<Option<NodeId>> {
    let opening = || entry.or_else(|| order.first().copied());
    let change = match (*active, trapped) {
        (false, true) => {
            *before = focused;
            Some(opening())
        }
        // Focus goes back to where it was before the trap, unless what the
        // trap chose moved it somewhere that outlives the trap (a menu's
        // "Rename" focusing the name it opened for editing).
        (true, false) => {
            let before = before.take();
            if focused.is_some_and(|id| order.contains(&id) && Some(id) != before) {
                None
            } else {
                Some(before.filter(|id| order.contains(id)))
            }
        }
        (true, true) if !focused.is_some_and(|id| order.contains(&id)) => Some(opening()),
        _ => None,
    };
    *active = trapped;
    change
}
/// Keyboard travel (Tab, Shift+Tab, directional focus) outside a trap stays inside the laid-out
/// keyboard scope ([`tilo_ui_base::widget::Marks::SCOPES_KEYBOARD_FOCUS`]): `order` narrowed to
/// the scope's subtree, empty when the scope has no control (travel then moves nowhere rather than
/// onto the chrome around it).
pub fn within_keyboard_scope(
    order: Vec<NodeId>,
    scopes: &[NodeId],
    taffy: &TaffyTree<()>,
) -> Vec<NodeId> {
    let Some(&scope) = scopes.first() else {
        return order;
    };
    order
        .into_iter()
        .filter(|&node| is_within(node, scope, taffy))
        .collect()
}
/// What the focus walk asks of one node: whether it takes focus, whether it
/// traps it, and whether it is hidden from assistive technology (which
/// hides its subtree from focus too). Reads the node `hidden` flag
/// ([`hidden`]), never its accessibility node or the subtree a document
/// exports.
pub fn probe(widget: &dyn Widget) -> (bool, bool, bool) {
    (
        widget.is_focusable() && widget.is_enabled(),
        widget.traps_focus(),
        hidden(widget),
    )
}

/// Nodes a surface laid over the app (an embedded History surface) keeps focus from, for one
/// recomputation of the current layout. It owns only node ids and never survives a layout or
/// input-capture change.
#[derive(Default)]
pub struct FocusRestrictions {
    pub denied: std::collections::HashSet<NodeId>,
}

impl FocusRestrictions {
    /// The restrictions that deny focus to `denied`: what the surfaces over a window's app keep.
    #[must_use]
    pub fn denying(denied: std::collections::HashSet<NodeId>) -> Self {
        Self { denied }
    }

    pub fn allows(&self, node: NodeId) -> bool {
        !self.denied.contains(&node)
    }
}

/// A surface the host lays over a window's app (its History) as focus order reads it: the nodes it
/// lays out, whether it takes all input, and whether it traps focus.
pub trait FocusSurface {
    /// The layout nodes the surface owns.
    fn owned_nodes(&self, taffy: &TaffyTree<()>) -> std::collections::HashSet<NodeId>;
    /// Whether only the surface's own nodes take focus.
    fn captures_input(&self) -> bool;
    /// Whether the surface traps focus.
    fn review_is_open(&self) -> bool;
}

/// Focus order over the admitted layout map from `root`, for the native
/// window and the frame harness alike: embedded History's restrictions
/// apply, while the host's History captures input only its nodes take
/// focus, and otherwise they come after the app's. `inspect` answers
/// [`probe`] for a mapped node (`None` when it is not mapped). Returns the
/// order and whether something traps focus (an open History review does).
pub fn layout_map_order(
    root: NodeId,
    taffy: &TaffyTree<()>,
    restrictions: &FocusRestrictions,
    history: Option<&dyn FocusSurface>,
    inspect: impl Fn(NodeId) -> Option<(bool, bool, bool)>,
    child_order: impl Fn(NodeId) -> Option<Vec<usize>>,
) -> (Vec<NodeId>, bool) {
    use tilo_sort::CompactSort as _;
    let owned = history
        .map(|history| history.owned_nodes(taffy))
        .unwrap_or_default();
    let captures = history.is_some_and(|history| history.captures_input());
    let (mut order, trapped) = mapped_order(
        root,
        taffy,
        |node| {
            let allowed = restrictions.allows(node) && (!captures || owned.contains(&node));
            let (focusable, traps, hidden) = inspect(node).unwrap_or_default();
            (allowed && focusable, allowed && traps, hidden)
        },
        child_order,
    );
    if !captures {
        order.compact_sort_by_key(|id| owned.contains(id));
    }
    (
        order,
        trapped || history.is_some_and(|history| history.review_is_open()),
    )
}

fn is_within(mut node: NodeId, scope: NodeId, taffy: &TaffyTree<()>) -> bool {
    loop {
        if node == scope {
            return true;
        }
        match taffy.parent(node) {
            Some(parent) => node = parent,
            None => return false,
        }
    }
}

pub fn keyboard_nav_allowed(modal: Option<Rect>, trapped: bool) -> bool {
    modal.is_none() || trapped
}
/// Where `focused` stands in `order`: the nearest node at or above it that the order holds, so a
/// row inside a list that takes the stop as one continues from the stop that holds it, never from
/// the window's first.
fn held_by(order: &[NodeId], focused: NodeId, taffy: &TaffyTree<()>) -> Option<usize> {
    let mut at = Some(focused);
    while let Some(node) = at {
        if let Some(position) = order.iter().position(|&held| held == node) {
            return Some(position);
        }
        at = taffy.parent(node);
    }
    None
}

pub fn tab_index(
    order: &[NodeId],
    focused: Option<NodeId>,
    back: bool,
    taffy: &TaffyTree<()>,
) -> Option<usize> {
    if order.is_empty() {
        return None;
    }
    Some(match focused.and_then(|id| held_by(order, id, taffy)) {
        Some(0) if back => order.len() - 1,
        Some(i) if back => i - 1,
        Some(i) => (i + 1) % order.len(),
        None => 0,
    })
}

#[cfg(test)]
mod trap_tests {
    use super::*;

    tilo_test_env::scenario! {
        /// The focus order under traps and hidden subtrees, and where focus goes when a trap
        /// closes.
        /// Each phase was a test of its own and builds its own fixture.
        fn a_focus_trap_orders_its_nodes_once_and_restores_focus_on_closing;

        phase mapped_history_focus_order_keeps_nested_traps_and_hidden_subtrees;
        {
            let mut tree = TaffyTree::new();
            let first = tree.new_leaf(taffy::Style::default()).unwrap();
            let second = tree.new_leaf(taffy::Style::default()).unwrap();
            let inner = tree
                .new_with_children(taffy::Style::default(), &[first, second])
                .unwrap();
            let outer = tree
                .new_with_children(taffy::Style::default(), &[inner])
                .unwrap();
            let hidden_trap = tree.new_leaf(taffy::Style::default()).unwrap();
            let hidden = tree
                .new_with_children(taffy::Style::default(), &[hidden_trap])
                .unwrap();
            let later_trap = tree.new_leaf(taffy::Style::default()).unwrap();
            let root = tree
                .new_with_children(taffy::Style::default(), &[hidden, outer, later_trap])
                .unwrap();
            let visited = std::cell::RefCell::new(Vec::new());
            let (order, trapped) = mapped_order(
                root,
                &tree,
                |node| {
                    visited.borrow_mut().push(node);
                    (
                        node == first || node == second || node == later_trap,
                        node == outer || node == inner || node == hidden_trap || node == later_trap,
                        node == hidden,
                    )
                },
                |_| None,
            );
            assert!(trapped);
            assert_eq!(order, [first, second]);
            assert!(
                !visited.borrow().contains(&hidden_trap),
                "a hidden ancestor prunes even a nested trap",
            );
        }

        phase a_closing_trap_restores_focus_unless_its_choice_moved_it;
        {
            let ids: Vec<NodeId> = (0..4_u64).map(NodeId::from).collect();
            let [canvas, label, menu, other] = [ids[0], ids[1], ids[2], ids[3]];
            let page = [canvas, label, other];
            let (mut active, mut before) = (false, None);
            assert_eq!(
                reconcile_trap(&mut active, &mut before, Some(canvas), &[menu], true, None),
                Some(Some(menu))
            );
            assert_eq!(
                reconcile_trap(&mut active, &mut before, Some(menu), &page, false, None),
                Some(Some(canvas))
            );
            assert_eq!(
                reconcile_trap(&mut active, &mut before, Some(canvas), &[menu], true, None),
                Some(Some(menu))
            );
            assert_eq!(
                reconcile_trap(&mut active, &mut before, Some(label), &page, false, None),
                None
            );
            assert_eq!(before, None);
        }
    }
}

#[cfg(test)]
mod travel_tests {
    use super::*;

    /// The keyboard on a row inside a list that takes the stop as one travels after that list:
    /// Tab leaves the list rather than returning to the window's first stop, and Shift+Tab goes
    /// back past it.
    #[test]
    fn a_row_inside_a_list_travels_after_its_list() {
        let mut tree = TaffyTree::new();
        let row = tree.new_leaf(taffy::Style::default()).unwrap();
        let list = tree
            .new_with_children(taffy::Style::default(), &[row])
            .unwrap();
        let after = tree.new_leaf(taffy::Style::default()).unwrap();
        let order = [list, after];
        assert_eq!(
            tab_index(&order, Some(row), false, &tree),
            Some(1),
            "the keyboard on a row continues after the list that holds it"
        );
        assert_eq!(
            tab_index(&order, Some(row), true, &tree),
            Some(1),
            "back from the window's first stop wraps to its last"
        );
        assert_eq!(
            tab_index(&order, Some(after), false, &tree),
            Some(0),
            "the stop after the list wraps to the first"
        );
        assert_eq!(
            tab_index(&order, None, false, &tree),
            Some(0),
            "no keyboard starts the travel at its first stop"
        );
    }

    /// A container drawn in one order and read in another names the order the keyboard walks
    /// its children in: a shell paints its sidebar over the content it reads before.
    #[test]
    fn a_container_walks_its_children_in_the_order_it_names() {
        let mut tree = TaffyTree::new();
        let content = tree.new_leaf(taffy::Style::default()).unwrap();
        let sidebar = tree.new_leaf(taffy::Style::default()).unwrap();
        let root = tree
            .new_with_children(taffy::Style::default(), &[content, sidebar])
            .unwrap();
        let inspect = |_| (true, false, false);
        assert_eq!(
            mapped_order(root, &tree, inspect, |_| None).0,
            [root, content, sidebar],
            "as drawn, the content stands first"
        );
        assert_eq!(
            mapped_order(root, &tree, inspect, |node| (node == root)
                .then(|| vec![1, 0]))
            .0,
            [root, sidebar, content],
            "named, the sidebar is read before the content it is painted over"
        );
    }
}
