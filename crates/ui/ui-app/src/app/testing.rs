//! Shared test fixtures for the app runner and host-chrome tests.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::wildcard_imports,
    reason = "test fixture helpers"
)]

#[cfg(feature = "native")]
use super::*;
use crate::State;
use automerge::{ROOT, transaction::Transactable};

#[cfg(feature = "native")]
pub fn app() -> App {
    app_on(historical_state())
}

pub fn historical_state() -> State {
    let mut state = State::new();
    state.doc.put(ROOT, "body", "old").unwrap();
    state.commit_action(None, None);
    state.doc.put(ROOT, "body", "live").unwrap();
    state.commit_action(None, None);
    state
}

#[cfg(feature = "native")]
pub fn app_on(state: State) -> App {
    app_with_root(state, Box::new(crate::widget::Column::new()))
}

#[cfg(feature = "native")]
pub fn app_with_root(state: State, root: Box<dyn tilo_ui_base::widget::Widget>) -> App {
    App::new_with_controlled_inputs(state, root)
}

#[cfg(feature = "native")]
pub fn layout(app: &mut App) {
    app.init_layout();
    let root = app.layout.root_node.unwrap();
    assert!(run_layout_pass(app, root, 900, 650, 1.0, true, None).is_some());
    let mut scene = vello::Scene::new();
    draw_frame_content(app, &mut scene, 900, 650, 1.0, None);
    complete_native_frame_content(app, |_| {});
}

#[cfg(feature = "native")]
pub fn native_chrome_app() -> App {
    let mut app = app();
    app.present_history_in_header();
    layout(&mut app);
    app
}

#[cfg(feature = "native")]
pub fn draw_prepared_component_test_frame(app: &mut App) {
    super::draw_prepared_component_test_frame(app);
}
