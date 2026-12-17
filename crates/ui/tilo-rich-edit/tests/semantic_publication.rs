//! The host's accessibility walk over a long block-editor document, driven as a host drives an
//! app it shows: input through `surface_input`, frames through `surface_frame`, then the refresh
//! the host reads. A frame that changed nothing walks no widgets; a change publishes on its own
//! frame.

use std::cell::Cell;

use tilo_rich_edit::BlockEditor;
use tilo_ui_app::app::{App, AppSurface};
use tilo_ui_model::State;
use vello::Scene;
use winit::event::ElementState;

struct Region {
    size: (u32, u32),
    redraw: Cell<bool>,
}

impl AppSurface for Region {
    fn scale_factor(&self) -> f64 {
        1.0
    }
    fn inner_size(&self) -> winit::dpi::PhysicalSize<u32> {
        winit::dpi::PhysicalSize::new(self.size.0, self.size.1)
    }
    fn request_redraw(&self) {
        self.redraw.set(true);
    }
    fn set_cursor(&self, _cursor: winit::window::CursorIcon) {}
}

/// A long document in a scroller, in a window too short to show it: an app
/// worker with its own wake scope, as a hosted app runs, so a frame with no
/// wake pending synchronizes nothing.
fn long_document_app() -> (App, Region) {
    tilo_ui_base::i18n::I18nManager::init("en-US");
    let scope = tilo_process_services::wake::WakeScope::new();
    let _entry = scope.enter();
    let body = (0..48)
        .map(|index| {
            format!(
                "Paragraph {index}: {}\n\n",
                "ordinary notebook prose that wraps across the editor. ".repeat(3)
            )
        })
        .collect::<String>();
    let root = tilo_ui::widget::Scrollable::new_vertical()
        .with_child(Box::new(BlockEditor::from_markdown(&body)));
    let app = App::from_scoped_parts_with_controlled_inputs(scope, State::new(), Box::new(root));
    let region = Region {
        size: (900, 480),
        redraw: Cell::new(false),
    };
    (app, region)
}

/// A native frame already refreshes the tree when keeping its controls for
/// the shell. A second refresh reports only changes since that publication.
fn host_frame(app: &mut App, region: &Region) -> tilo_ui_model::a11y_tree::TreeDelta {
    let mut scene = Scene::new();
    for _ in 0..3 {
        scene.reset();
        if !app.surface_frame(region, &mut scene) || !app.unsettled() {
            break;
        }
    }
    app.refresh_semantic_tree()
}

/// The text field of the block that reads `prefix`, as the tree has it.
fn block_text<'a>(
    tree: &'a tilo_ui_model::a11y_tree::SemanticTree,
    prefix: &str,
) -> &'a tilo_ui_model::a11y_tree::SemanticNode {
    tree.iter()
        .find(|node| {
            node.name.as_deref() == Some("Block text")
                && node
                    .value
                    .as_deref()
                    .is_some_and(|value| value.starts_with(prefix))
        })
        .unwrap_or_else(|| {
            let nodes: Vec<_> = tree
                .iter()
                .take(40)
                .map(|node| (node.role, node.name.clone(), node.value.clone()))
                .collect();
            panic!("no block text reads {prefix:?}: {nodes:#?}")
        })
}

/// The app at rest after its first frames, the first block focused by a
/// click on it, as a person starts typing.
fn settled_with_first_block_focused() -> (App, Region) {
    let (mut app, region) = long_document_app();
    for _ in 0..3 {
        host_frame(&mut app, &region);
    }
    let bounds = block_text(app.semantic_tree(), "Paragraph 0:")
        .bounds
        .expect("the first block has bounds");
    let at = bounds.center();
    for event in [
        tilo_ui_base::synthetic_input::cursor_moved(at.x, at.y),
        tilo_ui_base::synthetic_input::mouse_press(),
        tilo_ui_base::synthetic_input::mouse_release(),
    ] {
        app.surface_input(&region, event, false);
    }
    host_frame(&mut app, &region);
    assert!(
        block_text(app.semantic_tree(), "Paragraph 0:")
            .state
            .focused,
        "the click focuses the first block, and its frame says so"
    );
    for _ in 0..3 {
        host_frame(&mut app, &region);
    }
    (app, region)
}

#[test]
fn unchanged_frames_walk_no_widgets() {
    let (mut app, region) = settled_with_first_block_focused();
    let nodes = app.semantic_tree().len();
    let walks = app.semantic_tree_builds();
    for _ in 0..20 {
        let delta = host_frame(&mut app, &region);
        assert!(delta.is_empty(), "an unchanged frame publishes {delta:?}");
    }
    assert_eq!(
        app.semantic_tree_builds(),
        walks,
        "idle frames walked the widgets"
    );
    assert_eq!(app.semantic_tree().len(), nodes, "nothing changed the tree");
}

#[test]
fn a_keystroke_publishes_its_block_on_its_own_frame() {
    let (mut app, region) = settled_with_first_block_focused();
    let id = block_text(app.semantic_tree(), "Paragraph 0:").id.clone();
    let before: Vec<_> = app.semantic_tree().iter().cloned().collect();
    let key = winit::keyboard::Key::Character("Z".into());
    app.surface_input(
        &region,
        tilo_ui_base::synthetic_input::key_input(&key, ElementState::Pressed),
        false,
    );
    host_frame(&mut app, &region);
    let typed = app
        .semantic_tree()
        .node(&id)
        .and_then(|node| node.value.clone())
        .expect("the edited block keeps its node");
    assert!(
        typed.contains('Z'),
        "the frame that shows the key publishes it: {typed:?}"
    );
    // Compare the published frames directly, including changes the native
    // host already observed. A keystroke must keep every node's identity.
    assert_eq!(app.semantic_tree().len(), before.len());
    let mut changed = Vec::new();
    for old in &before {
        let current = app
            .semantic_tree()
            .node(&old.id)
            .expect("a node disappeared");
        if current != old {
            changed.push(old.id.clone());
        }
    }
    assert!(changed.contains(&id));
    assert!(
        changed.len() <= 4,
        "a keystroke changed more than its block: {changed:?}"
    );
    // Released, and at rest again: nothing more to publish or walk.
    app.surface_input(
        &region,
        tilo_ui_base::synthetic_input::key_input(&key, ElementState::Released),
        false,
    );
    host_frame(&mut app, &region);
    for _ in 0..5 {
        assert!(
            host_frame(&mut app, &region).is_empty(),
            "at rest, nothing publishes"
        );
    }
}

#[test]
fn a_scroll_publishes_the_bounds_it_moved_on_its_own_frame() {
    let (mut app, region) = settled_with_first_block_focused();
    let id = block_text(app.semantic_tree(), "Paragraph 3:").id.clone();
    let before = app
        .semantic_tree()
        .node(&id)
        .and_then(|node| node.bounds)
        .expect("a block has bounds");
    app.surface_input(
        &region,
        tilo_ui_base::synthetic_input::cursor_moved(300.0, 240.0),
        false,
    );
    host_frame(&mut app, &region);
    assert!(app.surface_input(
        &region,
        tilo_ui_base::synthetic_input::mouse_wheel(0.0, -2.0),
        false
    ));
    host_frame(&mut app, &region);
    let after = app
        .semantic_tree()
        .node(&id)
        .and_then(|node| node.bounds)
        .expect("the block keeps its bounds");
    assert!(
        after.y0 < before.y0,
        "the frame that shows the scroll publishes where the block went: {before:?} -> {after:?}"
    );
}

#[test]
fn a_focus_move_publishes_on_its_own_frame() {
    let (mut app, region) = settled_with_first_block_focused();
    let first = block_text(app.semantic_tree(), "Paragraph 0:").id.clone();
    let second = block_text(app.semantic_tree(), "Paragraph 1:");
    let (second, at) = (
        second.id.clone(),
        second.bounds.expect("the second block has bounds").center(),
    );
    for event in [
        tilo_ui_base::synthetic_input::cursor_moved(at.x, at.y),
        tilo_ui_base::synthetic_input::mouse_press(),
        tilo_ui_base::synthetic_input::mouse_release(),
    ] {
        app.surface_input(&region, event, false);
    }
    host_frame(&mut app, &region);
    let focused = |id: &tilo_ui_base::a11y::SemanticId| {
        app.semantic_tree()
            .node(id)
            .is_some_and(|node| node.state.focused)
    };
    assert!(
        focused(&second) && !focused(&first),
        "the frame that moves focus publishes where it went"
    );
}

#[test]
fn assistive_focus_reaches_the_block_that_receives_the_next_key() {
    let (mut app, region) = long_document_app();
    host_frame(&mut app, &region);
    let field = app
        .build_a11y_tree_update(1.0)
        .nodes
        .into_iter()
        .find(|(_, node)| {
            node.label() == Some("Block text")
                && node
                    .value()
                    .is_some_and(|text| text.starts_with("Paragraph 1:"))
        })
        .expect("the second paragraph has an editable field")
        .0;
    app.dispatch_a11y_action_checked(field, &tilo_ui_base::a11y::Action::Focus)
        .expect("the editor accepts focus");
    host_frame(&mut app, &region);
    assert_eq!(app.build_a11y_tree_update(1.0).focus, field);
    let key = winit::keyboard::Key::Character("Z".into());
    app.surface_input(
        &region,
        tilo_ui_base::synthetic_input::key_input(&key, ElementState::Pressed),
        false,
    );
    host_frame(&mut app, &region);
    let edited = app.build_a11y_tree_update(1.0);
    assert!(
        edited.nodes.iter().any(|(id, node)| {
            *id == field && node.value().is_some_and(|text| text.contains('Z'))
        })
    );
}
