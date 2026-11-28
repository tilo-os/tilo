//! What the tab bar says to assistive technology, read on the real export path.

use std::collections::HashMap;

use accesskit::{Action as AkAction, Node as AkNode, NodeId as AkNodeId, Role as AkRole};
use taffy::TaffyTree;

use super::{TabBar, TabDescriptor};
use tilo_ui_base::accesskit_bridge::build_tree_update;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;

fn access_nodes(root: &mut dyn Widget) -> Vec<(AkNodeId, AkNode)> {
    let theme = Theme::dark();
    let mut taffy = TaffyTree::<()>::new();
    let mut node_map: HashMap<taffy::NodeId, *mut dyn Widget> = HashMap::new();
    root.build_layout(&mut taffy, &theme, &mut node_map);
    build_tree_update(&*root, &node_map, None, 1.0).nodes
}

fn of_role(nodes: &[(AkNodeId, AkNode)], role: AkRole) -> Vec<&AkNode> {
    nodes
        .iter()
        .filter(|(_, n)| n.role() == role)
        .map(|(_, n)| n)
        .collect()
}

fn by_label<'a>(nodes: &'a [(AkNodeId, AkNode)], role: AkRole, label: &str) -> &'a AkNode {
    nodes
        .iter()
        .find(|(_, n)| n.role() == role && n.label() == Some(label))
        .map_or_else(|| panic!("no {role:?} node labelled {label:?}"), |(_, n)| n)
}

#[test]
fn tab_bar_exposes_each_tab_with_selected_state() {
    let mut bar = TabBar::new(
        "grp",
        vec![
            TabDescriptor::new(1, "Overview"),
            TabDescriptor::new(2, "Details"),
            TabDescriptor::new(3, "History"),
        ],
        2, // "Details" active
    );
    let nodes = access_nodes(&mut bar);

    let lists = of_role(&nodes, AkRole::TabList);
    assert_eq!(lists.len(), 1, "one tab list");
    assert_eq!(
        lists[0].value(),
        Some("Details"),
        "value is the active tab title"
    );

    let tabs = of_role(&nodes, AkRole::Tab);
    assert_eq!(tabs.len(), 3, "one Tab per descriptor");
    let details = by_label(&nodes, AkRole::Tab, "Details");
    let overview = by_label(&nodes, AkRole::Tab, "Overview");
    assert_eq!(details.is_selected(), Some(true), "active tab is selected");
    assert_eq!(
        overview.is_selected(),
        Some(false),
        "inactive tab is not selected"
    );
    assert_eq!(details.position_in_set(), Some(2));
    assert_eq!(details.size_of_set(), Some(3));
    assert!(
        details.supports_action(AkAction::Click),
        "tabs are activatable"
    );
    assert!(
        !details.supports_action(AkAction::ScrollIntoView),
        "an unpositioned drawn control does not advertise virtual-row scrolling"
    );
}
