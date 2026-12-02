//! A control the shell presses reaches the window after the input the shell sent before it: a
//! save pressed as the person's typing is still on its way reads every character typed.

#![cfg(all(feature = "native", unix))]

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use taffy::{NodeId, TaffyTree};
use tilo_ui_base::theme::Theme;
use vello::kurbo::{Point, Rect};

use crate::floating_surface::FloatingSurfaceHostMessage;
use crate::window_targets::TargetAction;
use tilo_ui_base::{
    synthetic_input::char_key,
    synthetic_input::cursor_moved,
    synthetic_input::mouse_press,
    synthetic_input::mouse_release,
    widget::{TaffyTreeExt as _, Widget},
};

use super::App;
use super::framework_history_tests::{app_with_root, layout};

struct Window;

impl crate::app::AppSurface for Window {
    fn scale_factor(&self) -> f64 {
        1.0
    }
    fn inner_size(&self) -> winit::dpi::PhysicalSize<u32> {
        winit::dpi::PhysicalSize::new(900, 650)
    }
    fn request_redraw(&self) {}
    fn set_cursor(&self, _: winit::window::CursorIcon) {}
}

/// A window showing a field and the button that saves what it holds; `secret` makes it a
/// password field, whose state a form's save reads as it reads a plain field's.
fn window(secret: bool) -> (App, Rc<RefCell<Vec<String>>>) {
    let saved = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&saved);
    let name = tilo_ui_base::LocalState::new(String::new());
    let read = name.clone();
    let field = crate::widget::TextInput::from_state(&name)
        .with_id("name")
        .with_accessible_name("Display name")
        .with_secret(secret);
    let save = crate::widget::Button::new("save", "Save").on_click(move || {
        sink.borrow_mut().push(read.get());
    });
    let column = crate::widget::Column::new()
        .push(Box::new(field))
        .push(Box::new(save));
    let mut app = app_with_root(crate::State::new(), Box::new(column));
    layout(&mut app);
    (app, saved)
}

/// Tell the window the shell pressed the control `name` of its content, after the input with
/// the serial `after_input` (the shell's).
fn press_from_shell(app: &mut App, name: &str, role: &str, after_input: Option<u32>) {
    app.test_deliver_host_message(FloatingSurfaceHostMessage::PressTarget {
        name: name.to_owned(),
        role: role.to_owned(),
        identity: None,
        action: TargetAction::Activate,
        after_input,
        press: None,
    });
}

/// Where the window draws the control `test_id`.
fn find_rect(root: &dyn tilo_ui_base::widget::Widget, test_id: &str) -> Option<Rect> {
    if root.test_id() == Some(test_id) {
        return Some(root.get_rect());
    }
    root.children()
        .into_iter()
        .find_map(|child| find_rect(child, test_id))
}

/// Point at `at` and press the left button, as a person does.
fn click(app: &mut App, at: Point) {
    app.surface_input(&Window, cursor_moved(at.x, at.y), false);
    app.surface_input(&Window, mouse_press(), false);
    app.surface_input(&Window, mouse_release(), false);
}

/// A save the shell presses while the typing before it is still queued for the window runs
/// after that typing: the field holds every character typed before the press.
#[test]
fn a_save_pressed_while_the_typing_before_it_is_queued_runs_after_it() {
    let (mut app, saved) = window(false);
    let field = find_rect(app.root_widget.as_ref(), "name")
        .unwrap_or_else(|| panic!("the window draws the name field"));
    click(&mut app, field.center());
    // The keys the person typed are queued for the window but not handed it yet: the shell
    // wrote the press after that input, before the window read it.
    press_from_shell(&mut app, "Save", "Button", Some(7));
    for ch in "Ada".chars() {
        app.surface_input(&Window, char_key(&ch.to_string()), false);
    }
    assert!(
        saved.borrow().is_empty(),
        "the save waits for the typing before it: {:?}",
        saved.borrow()
    );
    // The window takes the typing its event loop held: the save reads it, in order.
    app.input_handled(7);
    assert_eq!(
        saved.borrow().as_slice(),
        ["Ada"],
        "the save reads every character typed before the press"
    );
}

/// A click that focuses a field takes the keys typed straight after it, before the window drew a
/// frame: the first letter is the field's, never lost to the control the keyboard was in before.
#[test]
fn a_click_that_focuses_a_field_takes_the_keys_typed_straight_after_it() {
    let (mut app, saved) = window(false);
    let field = find_rect(app.root_widget.as_ref(), "name")
        .unwrap_or_else(|| panic!("the window draws the name field"));
    click(&mut app, field.center());
    // The person types at once, before a frame carried the focus the click asked for.
    app.surface_input(&Window, char_key("A"), false);
    press_from_shell(&mut app, "Save", "Button", None);
    assert_eq!(
        saved.borrow().as_slice(),
        ["A"],
        "the first key is the field the click focused"
    );
}

/// A save the shell presses with no input queued for the window runs at once: the ordering
/// holds no press back that has nothing before it.
#[test]
fn a_save_pressed_with_nothing_queued_runs_at_once() {
    let (mut app, saved) = window(false);
    press_from_shell(&mut app, "Save", "Button", None);
    assert_eq!(
        saved.borrow().as_slice(),
        [""],
        "the save runs with what the field holds now"
    );
}

/// A password field writes what was typed into it where its form's save reads it, as a plain
/// field does: a save pressed after the person typed their password receives it, never an
/// empty draft.
#[test]
fn a_password_typed_before_the_press_is_what_the_save_reads() {
    let (mut app, saved) = window(true);
    let field = find_rect(app.root_widget.as_ref(), "name")
        .unwrap_or_else(|| panic!("the window draws the password field"));
    click(&mut app, field.center());
    press_from_shell(&mut app, "Save", "Button", Some(9));
    for ch in "s3cret".chars() {
        app.surface_input(&Window, char_key(&ch.to_string()), false);
    }
    assert!(
        saved.borrow().is_empty(),
        "the save waits for the password typed before it"
    );
    app.input_handled(9);
    assert_eq!(
        saved.borrow().as_slice(),
        ["s3cret"],
        "the save reads the password the person typed"
    );
}

/// A field the shell presses by name takes the keyboard where it stands, as a person's click
/// does: what is typed next is the field's, and the save beside it reads it. A screen reader, an
/// agent and a walk reach a field this way, never by the words that name it.
#[test]
fn a_field_pressed_by_name_takes_the_keyboard_and_what_is_typed() {
    let (mut app, saved) = window(false);
    press_from_shell(&mut app, "Display name", "TextInput", None);
    for ch in "Ada".chars() {
        app.surface_input(&Window, char_key(&ch.to_string()), false);
    }
    press_from_shell(&mut app, "Save", "Button", None);
    assert_eq!(
        saved.borrow().as_slice(),
        ["Ada"],
        "the field the press named took the typing and the caret"
    );
}

/// A page whose one button draws only after the app says so: a press of it before that waits.
struct LatePage {
    shown: Rc<Cell<bool>>,
    pressed: Rc<Cell<u32>>,
    children: Vec<Box<dyn Widget>>,
    rect: Rect,
}

impl Widget for LatePage {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.children.clear();
        if self.shown.get() {
            let count = Rc::clone(&self.pressed);
            self.children.push(Box::new(
                crate::widget::Button::new("later", "Later")
                    .on_click(move || count.set(count.get() + 1)),
            ));
        }
        let kids: Vec<NodeId> = self
            .children
            .iter_mut()
            .map(|child| child.build_layout(taffy, theme, node_map))
            .collect();
        taffy.widget_node(taffy::Style::default(), &kids, node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        if let Ok(child_nodes) = taffy.children(node) {
            for (child, &at) in self.children.iter_mut().zip(child_nodes.iter()) {
                child.apply_layout(taffy, at, Point::new(self.rect.x0, self.rect.y0));
            }
        }
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.children.iter().map(Box::as_ref).collect()
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.children
            .iter_mut()
            .map(|child| child.as_mut() as &mut (dyn Widget + '_))
            .collect()
    }

    fn name(&self) -> &'static str {
        "LatePage"
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }
}

/// A press of a control a page draws later waits for that page, and runs there once it draws.
#[test]
fn a_press_waits_for_a_page_that_draws_it_later() {
    let shown = Rc::new(Cell::new(false));
    let pressed = Rc::new(Cell::new(0));
    let mut app = app_with_root(
        crate::State::new(),
        Box::new(LatePage {
            shown: Rc::clone(&shown),
            pressed: Rc::clone(&pressed),
            children: Vec::new(),
            rect: Rect::ZERO,
        }),
    );
    layout(&mut app);
    press_from_shell(&mut app, "Later", "Button", None);
    assert_eq!(
        app.floating.held_presses.len(),
        1,
        "a press of a control the page has not drawn waits"
    );
    // The app's page arrives and the frame that draws it runs.
    shown.set(true);
    layout(&mut app);
    app.release_held_input(&Window);
    assert_eq!(
        pressed.get(),
        1,
        "the press runs on the control the page drew"
    );
    assert!(
        app.floating.held_presses.is_empty(),
        "and nothing is left waiting"
    );
}

/// A root holding a call the window queued itself, as a host script does, and no person's
/// press names. The call is not attached to the window's control domain: it waits where the app
/// put it, as one the window has not dispatched yet.
struct QueuedCall {
    call: Rc<RefCell<tilo_ui_base::widget::ActionEmitter<()>>>,
    children: Vec<Box<dyn Widget>>,
    child_node: Option<NodeId>,
    rect: Rect,
}

impl Widget for QueuedCall {
    tilo_ui_base::provides!(dyn tilo_ui_base::widget::controls::ActionControls);

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let kids: Vec<NodeId> = self
            .children
            .iter_mut()
            .map(|child| child.build_layout(taffy, theme, node_map))
            .collect();
        self.child_node = kids.first().copied();
        taffy.widget_node(taffy::Style::default(), &kids, node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        if let Ok(child_nodes) = taffy.children(node) {
            for (child, &at) in self.children.iter_mut().zip(child_nodes.iter()) {
                child.apply_layout(taffy, at, Point::new(self.rect.x0, self.rect.y0));
            }
        }
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        let Some(node) = self.child_node else {
            return;
        };
        tilo_ui_base::widget::route_to_children(&mut self.children, &[node], event, ctx);
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.children.iter().map(Box::as_ref).collect()
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.children
            .iter_mut()
            .map(|child| child.as_mut() as &mut (dyn Widget + '_))
            .collect()
    }

    fn name(&self) -> &'static str {
        "QueuedCall"
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }
}

impl tilo_ui_base::widget::controls::ActionControls for QueuedCall {
    fn has_pending_control_invocation(&self) -> bool {
        self.call.borrow().has_pending()
    }

    fn has_pending_pressed_control_invocation(&self) -> bool {
        self.call.borrow().has_pending_pressed()
    }
}

/// Keys typed while the window holds only a call it queued itself land at once: nothing the
/// person pressed waits for them, so no character waits on that call.
#[test]
fn keys_typed_while_only_a_queued_call_is_pending_land_at_once() {
    let name = tilo_ui_base::LocalState::new(String::new());
    let read = name.clone();
    let field = crate::widget::TextInput::from_state(&name)
        .with_id("name")
        .with_accessible_name("Display name");
    let call = Rc::new(RefCell::new(tilo_ui_base::widget::ActionEmitter::new(
        tilo_ui_controls::Bind::bound(
            tilo_actions::ActionBinding::unit_for(
                &crate::history_mode::testing::resource(),
                "export",
            )
            .unwrap(),
        ),
    )));
    let content = crate::widget::Column::new().push(Box::new(field));
    let mut app = app_with_root(
        crate::State::new(),
        Box::new(QueuedCall {
            call: Rc::clone(&call),
            children: vec![Box::new(content)],
            child_node: None,
            rect: Rect::ZERO,
        }),
    );
    layout(&mut app);
    let field = find_rect(app.root_widget.as_ref(), "name")
        .unwrap_or_else(|| panic!("the window draws the name field"));
    click(&mut app, field.center());
    call.borrow_mut().emit(()).unwrap();
    for ch in "Ada".chars() {
        app.surface_input(&Window, char_key(&ch.to_string()), false);
    }
    assert_eq!(
        read.get(),
        "Ada",
        "a call the window queued itself holds no typing"
    );
}

/// A click on Save after the person typed into the field runs after the typing, and the save
/// holds every character: a pointer press never jumps ahead of held keys.
#[test]
fn a_save_clicked_after_typing_sees_the_typed_text() {
    let (mut app, saved) = window(false);
    let field = find_rect(app.root_widget.as_ref(), "name")
        .unwrap_or_else(|| panic!("the window draws the name field"));
    click(&mut app, field.center());
    for ch in "Ada".chars() {
        app.surface_input(&Window, char_key(&ch.to_string()), false);
    }
    let save = find_rect(app.root_widget.as_ref(), "save")
        .unwrap_or_else(|| panic!("the window draws Save"));
    click(&mut app, save.center());
    assert_eq!(
        saved.borrow().as_slice(),
        ["Ada".to_owned()],
        "the Save click sees the typed text"
    );
}
