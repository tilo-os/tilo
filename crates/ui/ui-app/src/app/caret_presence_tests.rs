//! What a window says of its person's caret: the keyboard a window hands its first control as it
//! opens is not where the person is, so nothing is said of that caret until their own input
//! reaches the window.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test fixtures: a failed step is the assertion"
)]

use super::*;
use crate::app::{AppSurface, SurfaceDamage};
use std::sync::{Arc, Mutex};
use vello::Scene;
use winit::dpi::PhysicalSize;
use winit::window::CursorIcon;

struct Window;

impl AppSurface for Window {
    fn scale_factor(&self) -> f64 {
        1.0
    }
    fn inner_size(&self) -> PhysicalSize<u32> {
        PhysicalSize::new(480, 320)
    }
    fn request_redraw(&self) {}
    fn set_cursor(&self, _: CursorIcon) {}
}

type Said = Arc<
    Mutex<
        Vec<(
            tilo_ui_base::presence::PresenceKey,
            ::collaboration::PresencePayload,
        )>,
    >,
>;

/// A window showing one field, with the keyboard in it as a window hands it over as it opens,
/// and every presence word it says recorded: the field's key, and what it said of it.
fn opening_window() -> (App, tilo_ui_base::presence::PresenceKey, Said) {
    let field = crate::widget::TextInput::new(vec![tilo_ui_base::presence::PathSegment::Field(
        "body".into(),
    )])
    .with_id("body");
    let key =
        tilo_ui_base::presence::capability::presence_key(&field).expect("the field has a key");
    let mut app = App::new(
        State::new(),
        Box::new(crate::widget::Column::new().push(Box::new(field))),
    );
    app.set_theme(tilo_ui_base::theme::Theme::light());
    let mut damage = SurfaceDamage::copying().drawing_only_damage();
    let mut scene = Scene::new();
    app.surface_frame_with_damage(&Window, &mut scene, &mut damage);
    app.took_keyboard();
    app.focus_order_edge(false);
    assert!(
        app.focus_presence().is_some(),
        "the window hands its one field the keyboard as it opens"
    );
    let said: Said = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&said);
    app.set_presence_broadcast_sink(move |key, payload| {
        recorded
            .lock()
            .unwrap()
            .push((key.clone(), payload.clone()));
    });
    (app, key, said)
}

fn said_of(
    said: &Said,
    key: &tilo_ui_base::presence::PresenceKey,
) -> Vec<::collaboration::PresencePayload> {
    said.lock()
        .unwrap()
        .iter()
        .filter(|(at, _)| at == key)
        .map(|(_, payload)| payload.clone())
        .collect()
}

/// The pointer moving over a window says nothing of its caret: the field the window handed the
/// keyboard to holds a caret nobody put there. The person's press says where it is.
#[test]
fn a_window_says_no_caret_until_the_persons_input_places_one() {
    let (mut app, key, said) = opening_window();
    app.surface_input(
        &Window,
        tilo_ui_base::synthetic_input::cursor_moved(20.0, 20.0),
        false,
    );
    app.surface_input(
        &Window,
        winit::event::WindowEvent::Ime(winit::event::Ime::Enabled),
        false,
    );
    assert!(
        said_of(&said, &key).is_empty(),
        "a window that opened says no caret of its own, but said {:?}",
        said_of(&said, &key)
    );
    app.surface_input(&Window, tilo_ui_base::synthetic_input::mouse_press(), false);
    assert!(
        said_of(&said, &key)
            .iter()
            .any(|payload| matches!(payload, ::collaboration::PresencePayload::Caret { .. })),
        "the person's press says where their caret is, but said {:?}",
        said_of(&said, &key)
    );
}
