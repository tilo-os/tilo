//! A tab bar's focus is kept by its canonical name across a rebuild, and never handed to another
//! bar that remains.

use std::collections::HashMap;

use taffy::TaffyTree;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::widget::bound_nodes::BoundNodeMap;
use tilo_ui_base::widget::layout::CompositionFocus;

use super::{TabBar, TabDescriptor};

#[test]
fn canonical_tab_focus_survives_reorder_but_never_transfers_to_a_remaining_peer() {
    use tilo_ui_controls::widget::Column;
    let bar = |id| {
        Box::new(TabBar::new(
            &format!("g{id}"),
            vec![TabDescriptor::new(id, "Tab")],
            id,
        )) as Box<dyn Widget>
    };
    let mut old = Column::new().push(bar(3)).push(bar(4));
    let mut tree = TaffyTree::new();
    let mut nodes = HashMap::new();
    let mut bindings = BoundNodeMap::new();
    let root = old.build_layout(&mut tree, &tilo_ui_base::Theme::dark(), &mut nodes);
    unsafe {
        bindings.rebuild(&old, &tree, root, &nodes);
    }
    let source = *nodes
        .keys()
        .find(|&&node| unsafe {
            tilo_ui_base::widget::bound_nodes::inspect_bound_node(
                &bindings,
                &nodes,
                node,
                |widget| {
                    widget
                        .accessibility()
                        .and_then(|a| a.semantic_key)
                        .as_deref()
                        == Some("tabbar:g3")
                },
            )
            .unwrap_or(false)
        })
        .unwrap();
    let focus = unsafe { CompositionFocus::capture(Some(source), &nodes, &bindings) }.unwrap();
    for ids in [vec![4, 3], vec![4]] {
        nodes.clear();
        bindings.clear();
        let mut rebuilt = Column::new();
        for id in &ids {
            rebuilt = rebuilt.push(bar(*id));
        }
        let root = rebuilt.build_layout(&mut tree, &tilo_ui_base::Theme::dark(), &mut nodes);
        unsafe {
            bindings.rebuild(&rebuilt, &tree, root, &nodes);
        }
        let restored = unsafe { focus.restore(&nodes, &bindings, None) };
        assert_eq!(restored.is_some(), ids.contains(&3));
        if let Some(node) = restored {
            assert!(unsafe {
                tilo_ui_base::widget::bound_nodes::inspect_bound_node(
                    &bindings,
                    &nodes,
                    node,
                    |widget| {
                        widget
                            .accessibility()
                            .and_then(|a| a.semantic_key)
                            .as_deref()
                            == Some("tabbar:g3")
                    },
                )
                .unwrap()
            });
        }
    }
}
