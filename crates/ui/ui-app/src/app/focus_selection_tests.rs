//! Native constructor tests: no window, native input, GPU, or broker qualification.
use super::*;
use crate::widget::{Column, EditableLabel, TextInput};
use automerge::transaction::Transactable;

fn target(app: &App, id: &str) -> NodeId {
    app.layout
        .node_map
        .keys()
        .copied()
        .find(|node| {
            app.inspect_node(*node, |widget| widget.test_id() == Some(id))
                .unwrap_or(false)
        })
        .unwrap()
}

#[test]
fn native_focus_and_selection_follow_only_the_semantic_target() {
    {
        let root = Column::new()
            .push(Box::new(TextInput::local().with_id("body")))
            .push(Box::new(EditableLabel::new("Title").with_id("title")));
        let mut app = App::new_with_controlled_inputs(State::new(), Box::new(root));
        app.init_layout();
        let body = target(&app, "body");
        let title = target(&app, "title");
        app.set_focused_node(Some(body));
        let selection = tilo_ui_base::a11y::Action::SetSelection {
            anchor: 0,
            focus: 0,
        };
        app.dispatch_a11y_action(
            tilo_ui_base::accesskit_bridge::layout_node_id(title),
            &selection,
        );
        assert_eq!(app.focused_node, Some(title));
        assert!(
            app.inspect_node(title, |widget| widget.is_focused())
                .unwrap()
        );
        app.dispatch_a11y_action(
            tilo_ui_base::accesskit_bridge::layout_node_id(body),
            &selection,
        );
        assert_eq!(app.focused_node, Some(title));
        let root = app.layout.root_node.unwrap();
        run_layout_pass(&mut app, root, 900, 650, 1.0, true, None).unwrap();
        let title = target(&app, "title");
        assert_eq!(app.focused_node, Some(title));
        assert!(
            app.inspect_node(title, |widget| widget.is_focused())
                .unwrap()
        );
        assert_eq!(app.state.doc.pending_ops(), 0);
        assert!(app.state.doc.base_heads().is_empty());
    }

    {
        use tilo_ui_base::widget::layout::AnonymousFocusProbe;
        let mut app = App::new_with_controlled_inputs(
            State::new(),
            Box::new(AnonymousFocusProbe::new("own selection")),
        );
        app.init_layout();
        let old = app.layout.root_node.unwrap();
        app.set_focused_node(Some(old));
        app.layout.structure_dirty = true;
        app.layout.layout_dirty = true;
        run_layout_pass(&mut app, old, 900, 650, 1.0, true, None).unwrap();
        let current = app.layout.root_node.unwrap();
        assert_ne!(old, current);
        assert_eq!(app.focused_node, Some(current));
        assert_eq!(
            app.inspect_node(current, |widget| {
                tilo_ui_base::widget::undo_points::get_state(widget)
            })
            .unwrap()
            .as_deref(),
            Some("own selection")
        );
    }

    {
        use tilo_ui_base::widget::layout::AnonymousFocusProbe;
        for disabled in [false, true] {
            let mut root = Column::new();
            let mut probe = AnonymousFocusProbe::new("one");
            probe.enabled = !disabled;
            root = root.push(Box::new(probe));
            if !disabled {
                root = root.push(Box::new(AnonymousFocusProbe::new("two")));
            }
            let mut app = App::new_with_controlled_inputs(State::new(), Box::new(root));
            app.init_layout();
            app.focused_node = None;
            app.layout.structure_dirty = true;
            app.layout.layout_dirty = true;
            let old = app.layout.root_node.unwrap();
            run_layout_pass(&mut app, old, 900, 650, 1.0, true, None).unwrap();
            assert!(app.focused_node.is_none());
        }
    }
}

/// A view that remounts its children every frame reuses a layout slot until the
/// slot's generation reaches the range walk ids used to begin at. The control at
/// that node must still resolve and take an action.
#[test]
fn a_control_at_a_reused_layout_slot_takes_an_action() {
    let root = Box::new(EditableLabel::new("Title").with_id("title"));
    let mut app = App::new_with_controlled_inputs(State::new(), root);
    app.init_layout();
    let old = app.layout.root_node.unwrap();
    let style = app.layout.taffy.style(old).unwrap().clone();
    let host = app.layout.host_node;
    let pointer = app.layout.node_map.remove(&old).unwrap();
    app.layout.taffy.remove(old).unwrap();
    // A slot freed and taken again, as a widget remounting its children every
    // frame does, walks its generation up one at a time.
    let mut slot = app.layout.taffy.new_leaf(style.clone()).unwrap();
    for _ in 0..32_768 {
        app.layout.taffy.remove(slot).unwrap();
        slot = app.layout.taffy.new_leaf(style.clone()).unwrap();
    }
    assert!(
        u64::from(slot) >= 1u64 << 48,
        "the slot's generation passed the range walk ids used to begin at"
    );
    if let Some(host) = host {
        let mut children = app.layout.taffy.children(host).unwrap();
        for child in &mut children {
            if *child == old {
                *child = slot;
            }
        }
        app.layout.taffy.set_children(host, &children).unwrap();
    }
    app.layout.node_map.insert(slot, pointer);
    app.layout.root_node = Some(slot);
    if app.layout.host_child == Some(old) {
        app.layout.host_child = Some(slot);
    }
    app.layout.layout_dirty = true;
    run_layout_pass(&mut app, slot, 900, 650, 1.0, false, None).unwrap();
    // SAFETY: the test owns the app's live tree, and the pass above settled it.
    unsafe {
        app.bindings.rebuild(
            app.root_widget.as_ref(),
            &app.layout.taffy,
            slot,
            &app.layout.node_map,
        );
    }

    let id = tilo_ui_base::accesskit_bridge::widget_node_id(Some(slot), 0);
    app.dispatch_a11y_action(
        id,
        &tilo_ui_base::a11y::Action::SetSelection {
            anchor: 0,
            focus: 0,
        },
    );
    assert_eq!(app.focused_node, Some(slot), "the action reached the node");
    assert!(
        app.inspect_node(slot, |widget| widget.is_focused())
            .unwrap(),
        "the control took the focus the action gave it"
    );
}
