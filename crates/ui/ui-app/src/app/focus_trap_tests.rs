use super::*;
use crate::widget::Button;
use crate::widget::modal_dialog::ModalDialog;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::{widget::AppModel, widget::ModelPath};

struct TwoKids {
    kids: Vec<Box<dyn Widget>>,
}
impl TwoKids {
    fn new() -> Self {
        Self {
            kids: vec![
                Box::new(Button::new("ok", "OK")),
                Box::new(Button::new("cancel", "Cancel")),
            ],
        }
    }
}
impl Widget for TwoKids {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let kids: Vec<_> = self
            .kids
            .iter_mut()
            .map(|c| c.build_layout(taffy, theme, node_map))
            .collect();
        taffy.widget_node(taffy::Style::default(), &kids, node_map, self)
    }
    fn children(&self) -> Vec<&dyn Widget> {
        self.kids.iter().map(Box::as_ref).collect()
    }
    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.kids
            .iter_mut()
            .map(|c| &mut **c as &mut (dyn Widget + '_))
            .collect()
    }
    fn name(&self) -> &'static str {
        "two-kids"
    }
}

/// A shared `want_open` cell flips the modal's state in `sync`, modelling
/// a host that opens/closes without rebuilding the widget tree.
struct ModalHost {
    outer: Vec<Box<dyn Widget>>,
    modal: ModalDialog<TwoKids>,
    want_open: Rc<Cell<bool>>,
}
impl ModalHost {
    fn new(want_open: Rc<Cell<bool>>) -> Self {
        Self {
            outer: vec![
                Box::new(Button::new("a", "Open")),
                Box::new(Button::new("b", "Other")),
            ],
            modal: ModalDialog::new("Confirm", TwoKids::new()),
            want_open,
        }
    }
}
impl Widget for ModalHost {
    fn sync(&mut self, s: &AppModel, p: &ModelPath) {
        self.modal.set_open(self.want_open.get());
        for c in &mut self.outer {
            c.sync(s, p);
        }
        self.modal.sync(s, p);
    }
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.modal.set_open(self.want_open.get());
        let mut kids: Vec<_> = self
            .outer
            .iter_mut()
            .map(|c| c.build_layout(taffy, theme, node_map))
            .collect();
        kids.push(self.modal.build_layout(taffy, theme, node_map));
        taffy.widget_node(taffy::Style::default(), &kids, node_map, self)
    }
    fn children(&self) -> Vec<&dyn Widget> {
        let mut v: Vec<&dyn Widget> = self.outer.iter().map(Box::as_ref).collect();
        v.push(&self.modal);
        v
    }
    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        let mut v: Vec<&mut (dyn Widget + '_)> = self
            .outer
            .iter_mut()
            .map(|c| &mut **c as &mut (dyn Widget + '_))
            .collect();
        v.push(&mut self.modal as &mut (dyn Widget + '_));
        v
    }
    fn name(&self) -> &'static str {
        "modal-host"
    }
}

/// Built closed; flipping the cell + calling `refresh_focus_order`
/// models the per-frame re-evaluation.
fn host_app() -> (App, Rc<Cell<bool>>) {
    let cell = Rc::new(Cell::new(false));
    let app = App::new_with_controlled_inputs(State::new(), Box::new(ModalHost::new(cell.clone())));
    (app, cell)
}

/// A dialog that builds its answers afresh every time its tree is built, like
/// a sheet that draws itself again from what it now says: none of the nodes
/// the person was on survive, and nothing is left holding the focus flag.
struct FreshAnswers {
    kids: Vec<Box<dyn Widget>>,
}
impl FreshAnswers {
    fn new() -> Self {
        Self { kids: Vec::new() }
    }
    /// The answers drawn again where they stand, as a sheet does when the text
    /// it shows changes: the widgets the person was on are gone before the
    /// next tree is built.
    fn drawn_again(&mut self) {
        self.kids = Self::answers();
    }
    fn answers() -> Vec<Box<dyn Widget>> {
        vec![
            Box::new(Button::new("ok", "OK")),
            Box::new(Button::new("cancel", "Cancel")),
        ]
    }
}
impl Widget for FreshAnswers {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.kids = Self::answers();
        let kids: Vec<_> = self
            .kids
            .iter_mut()
            .map(|c| c.build_layout(taffy, theme, node_map))
            .collect();
        taffy.widget_node(taffy::Style::default(), &kids, node_map, self)
    }
    fn children(&self) -> Vec<&dyn Widget> {
        self.kids.iter().map(Box::as_ref).collect()
    }
    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.kids
            .iter_mut()
            .map(|c| &mut **c as &mut (dyn Widget + '_))
            .collect()
    }
    fn name(&self) -> &'static str {
        "fresh-answers"
    }
}

/// A form that has no field to show when its dialog first lays it out, as one
/// that learns its theme only then: the field arrives on the build after.
struct LateFields {
    show: Rc<Cell<bool>>,
    field: Option<Box<dyn Widget>>,
}
impl LateFields {
    fn new(show: Rc<Cell<bool>>) -> Self {
        Self { show, field: None }
    }
}
impl Widget for LateFields {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        if self.show.get() && self.field.is_none() {
            self.field = Some(Box::new(Button::new("field", "Name")));
        }
        let kids: Vec<_> = self
            .field
            .iter_mut()
            .map(|c| c.build_layout(taffy, theme, node_map))
            .collect();
        taffy.widget_node(taffy::Style::default(), &kids, node_map, self)
    }
    fn children(&self) -> Vec<&dyn Widget> {
        self.field.iter().map(Box::as_ref).collect()
    }
    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.field
            .iter_mut()
            .map(|c| &mut **c as &mut (dyn Widget + '_))
            .collect()
    }
    fn name(&self) -> &'static str {
        "late-fields"
    }
}

tilo_test_env::scenario! {
    fn a_modal_focus_trap_keeps_the_keyboard_inside_and_restores_it;

    phase framework_history_preserves_the_native_apps_own_modal_focus_trap;
    {
        use crate::history_mode::{
            HistoryDefinition, HistoryPresentation, HistoryRegistration, HistoryScopeDefinition,
            HistorySourceRegistration, ManagedRoot,
        };
        static HISTORY: HistoryDefinition = HistoryDefinition {
            app_id: "so.tilo.modal-history-fixture",
            scopes: &[HistoryScopeDefinition {
                key: "document",
                title: "Document",
                presentation: HistoryPresentation::External { reason: "fixture" },
            }],
        };
        let registration = HistoryRegistration::new(
            &HISTORY,
            vec![HistorySourceRegistration::Unversioned {
                scope: "document",
                reason: "fixture",
            }],
        )
        .unwrap();
        let open = Rc::new(Cell::new(false));
        let mut app = App::from_managed_root_with_controlled_inputs(
            State::new(),
            ManagedRoot::new(Box::new(ModalHost::new(open.clone())), registration),
        )
        .unwrap();
        app.init_layout();
        let opener = app
            .focusable_order
            .iter()
            .copied()
            .find(|&node| {
                app.inspect_node(node, |widget| widget.test_id() == Some("a"))
                    .unwrap_or(false)
            })
            .expect("actual opener");
        app.set_focused_node(Some(opener));
        open.set(true);
        app.refresh_focus_order();
        assert!(app.accessibility.focus_trap_active);
        assert_eq!(app.focusable_order.len(), 2);
        for _ in 0..6 {
            assert!(app.focus_tab(false));
            let id = app
                .inspect_node(app.focused_node.unwrap(), |widget| {
                    widget.test_id().map(str::to_owned)
                })
                .unwrap();
            assert!(matches!(id.as_deref(), Some("ok" | "cancel")));
        }
        open.set(false);
        app.refresh_focus_order();
        assert!(!app.accessibility.focus_trap_active);
        assert_eq!(
            app.inspect_node(app.focused_node.expect("restored opener"), |widget| {
                widget.test_id().map(str::to_owned)
            })
            .unwrap()
            .as_deref(),
            Some("a")
        );
    }

    phase modal_focus_trap_confines_cycles_restores_and_names_the_dialog;
    {
        {
            use crate::widget::{Column, Container};
            let root = Column::new()
                .push(Box::new(Button::new("background", "Background")))
                .push(Box::new(
                    Container::new()
                        .with_focus_trap()
                        .with_child(Box::new(TwoKids::new())),
                ));
            let mut app = App::new_with_controlled_inputs(State::new(), Box::new(root));
            app.init_layout();
            assert!(app.accessibility.focus_trap_active);
            assert_eq!(app.focusable_order.len(), 2);
            assert!(app.keyboard_nav_allowed(Some(KurboRect::new(0.0, 0.0, 100.0, 100.0))));
            let first = app.focusable_order[0];
            let second = app.focusable_order[1];
            app.set_focused_node(Some(first));
            assert!(app.focus_tab(false));
            assert_eq!(app.focused_node, Some(second));
            assert!(app.focus_tab(false));
            assert_eq!(app.focused_node, Some(first));
            assert!(app.focus_tab(true));
            assert_eq!(app.focused_node, Some(second));
        }

        {
            let (mut app, _open) = host_app();
            app.init_layout();
            assert!(
                !app.accessibility.focus_trap_active,
                "no trap while the modal is closed"
            );
            assert_eq!(
                app.focusable_order.len(),
                2,
                "closed modal controls stay out of the background focus order"
            );
        }

        {
            let (mut app, open) = host_app();
            app.init_layout();
            let full = app.focusable_order.len();

            open.set(true);
            app.refresh_focus_order();

            assert!(
                app.accessibility.focus_trap_active,
                "an open modal traps focus"
            );
            assert_eq!(
                app.focusable_order.len(),
                2,
                "focus is confined to the modal's two buttons (was {full})"
            );
            assert!(
                app.focused_node
                    .is_some_and(|id| app.focusable_order.contains(&id)),
                "focus moves into the modal when it opens"
            );
        }

        {
            let (mut app, open) = host_app();
            app.init_layout();
            open.set(true);
            app.refresh_focus_order();
            assert!(app.accessibility.focus_trap_active);
            assert_eq!(app.focusable_order.len(), 2);
            let modal_set: std::collections::HashSet<_> = app.focusable_order.iter().copied().collect();
            let first = app.focusable_order[0];
            let second = app.focusable_order[1];

            // Must be allowed EVEN while a modal captures the pointer, or the
            // dialog's buttons would be unreachable by keyboard.
            assert!(
                app.keyboard_nav_allowed(Some(KurboRect::new(0.0, 0.0, 10.0, 10.0))),
                "an active focus trap allows Tab to run (scoped to the modal)"
            );

            app.set_focused_node(Some(first));
            assert!(app.focus_tab(false), "Tab moves focus");
            assert_eq!(
                app.focused_node,
                Some(second),
                "Tab advances within the modal"
            );
            assert!(modal_set.contains(&second));
            assert!(app.focus_tab(false));
            assert_eq!(
                app.focused_node,
                Some(first),
                "Tab from the last wraps to the first"
            );
            assert!(app.focus_tab(true));
            assert_eq!(
                app.focused_node,
                Some(second),
                "Shift+Tab from the first wraps to the last"
            );
            assert!(
                modal_set.contains(&app.focused_node.unwrap()),
                "Shift+Tab stays inside the modal subtree"
            );
        }

        {
            // A pointer-capturing, non-trapping surface (a context menu) must
            // switch off the App's own Tab/arrow navigation.
            let (mut app, _open) = host_app();
            app.init_layout();
            assert!(!app.accessibility.focus_trap_active);
            assert!(
                app.keyboard_nav_allowed(None),
                "with no modal, Tab runs normally"
            );
            assert!(
                !app.keyboard_nav_allowed(Some(KurboRect::new(0.0, 0.0, 10.0, 10.0))),
                "a pointer-capturing surface with no focus trap suppresses App-level Tab"
            );
        }

        {
            let (mut app, open) = host_app();
            app.init_layout();
            let outer = app.focusable_order[0];
            app.set_focused_node(Some(outer));

            open.set(true);
            app.refresh_focus_order();
            assert!(app.accessibility.focus_trap_active);
            assert_ne!(app.focused_node, Some(outer), "focus moved into the modal");

            open.set(false);
            app.refresh_focus_order();
            assert!(
                !app.accessibility.focus_trap_active,
                "trap released when the modal closes"
            );
            assert_eq!(
                app.focused_node,
                Some(outer),
                "focus is restored to where it was before the modal opened"
            );
        }

        {
            use tilo_ui_base::a11y::Role;
            let m = ModalDialog::new("Delete file?", TwoKids::new()).open(true);
            let node = Widget::accessibility(&m).expect("an open dialog is in the tree");
            assert_eq!(node.role, Role::Dialog);
            assert_eq!(node.name.as_deref(), Some("Delete file?"));
            assert!(node.state.modal, "an open modal traps focus → modal flag");
            assert!(!node.state.hidden);
        }
    }

    phase a_trapped_modal_keeps_the_keyboard_where_the_person_put_it_when_what_it_shows_changes;
    {
        let (mut app, open) = host_app();
        app.init_layout();
        open.set(true);
        app.refresh_focus_order();
        assert!(app.accessibility.focus_trap_active);
        let first = app.focusable_order[0];
        let second = app.focusable_order[1];
        let named = |app: &App, id| {
            app.inspect_node(id, |widget| widget.test_id().map(str::to_owned))
                .unwrap()
        };
        app.set_focused_node(Some(first));
        assert!(app.focus_tab(false));
        assert_eq!(app.focused_node, Some(second));
        assert_eq!(named(&app, second).as_deref(), Some("cancel"));

        // The dialog says a second less, or a line of what it is doing changes:
        // its tree is built again under the person's hands. The answer they
        // tabbed to is still the one under the keyboard.
        app.rebuild_structure();
        assert!(app.accessibility.focus_trap_active);
        assert_eq!(
            app.focused_node.and_then(|id| named(&app, id)),
            Some("cancel".to_owned()),
            "the keyboard stays on the answer the person tabbed to"
        );
    }

    phase a_dialog_that_draws_itself_again_keeps_the_keyboard_on_the_answer_chosen;
    {
        let mut app = App::new_with_controlled_inputs(
            State::new(),
            Box::new(ModalDialog::new("Keep this change?", FreshAnswers::new()).open(true)),
        );
        app.init_layout();
        assert!(app.accessibility.focus_trap_active);
        let named = |app: &App, id| {
            app.inspect_node(id, |widget| widget.test_id().map(str::to_owned))
                .unwrap()
        };
        let cancel = app.focusable_order[1];
        app.set_focused_node(Some(cancel));
        assert_eq!(named(&app, cancel).as_deref(), Some("cancel"));

        // What the dialog says changes between one frame and the next, so it draws
        // its answers again where they stand: the widgets the person was on are
        // gone, and with them the focus they held, before the tree is built again.
        app.root_widget
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<ModalDialog<FreshAnswers>>())
            .expect("the dialog is the tree")
            .content_mut()
            .drawn_again();
        app.layout.request_rebuild();
        app.rebuild_structure();
        assert!(app.accessibility.focus_trap_active);
        assert_eq!(
            app.focused_node.and_then(|id| named(&app, id)),
            Some("cancel".to_owned()),
            "the keyboard stays on the answer the person chose"
        );
    }

    phase a_dialog_whose_field_arrives_late_takes_the_keyboard_at_its_entry;
    {
        let show = Rc::new(Cell::new(false));
        let mut app = App::new_with_controlled_inputs(
            State::new(),
            Box::new(
                ModalDialog::new("Add", LateFields::new(Rc::clone(&show))).open(true),
            ),
        );
        app.init_layout();
        assert!(app.accessibility.focus_trap_active);
        assert_eq!(
            app.accessibility.focus_trap_entry, app.focused_node,
            "the trap itself chose the only answer laid out"
        );

        // The form's field is built on the next pass, as one that learns its theme when it is
        // first laid out: the keyboard goes where the modal now starts, not back to the answer
        // the trap could only choose while nothing else was there.
        show.set(true);
        app.layout.request_rebuild();
        app.rebuild_structure();
        let focused = app.focused_node.expect("the trap keeps the keyboard");
        assert_eq!(
            app.inspect_node(focused, |widget| widget.test_id().map(str::to_owned))
                .unwrap()
                .as_deref(),
            Some("field"),
            "the keyboard goes to the entry the modal now shows"
        );
    }

    phase an_opening_popover_starts_on_its_main_answer;
    {
        use crate::widget::Column;
        let pressed = Rc::new(Cell::new(0));
        let share = Rc::clone(&pressed);
        let panel = crate::widget::Popover::with_content(
            Column::new()
                .push(Box::new(Button::new(
                    "always",
                    "Always let Notes share notes",
                )))
                .push(Box::new(
                    Button::new("share", "Share")
                        .role(crate::widget::ButtonRole::Primary)
                        .on_click(move || share.set(share.get() + 1)),
                )),
        )
        .open(true)
        .with_viewport(KurboRect::new(0.0, 0.0, 800.0, 600.0));
        let mut app = App::new_with_controlled_inputs(State::new(), Box::new(panel));
        app.init_layout();
        assert!(
            app.accessibility.focus_trap_active,
            "an open panel traps the keyboard"
        );
        let focused = app.focused_node.expect("the panel starts on an answer");
        assert_eq!(
            app.inspect_node(focused, |widget| widget.test_id().map(str::to_owned))
                .unwrap()
                .as_deref(),
            Some("share"),
            "the panel's main answer, not the first control in it"
        );
        press_enter(&mut app);
        assert_eq!(
            pressed.get(),
            1,
            "Enter gives the answer the panel's main button gives"
        );
    }

    phase a_field_the_dialog_shows_takes_the_keyboard_and_one_behind_it_does_not;
    {
        let open = Rc::new(Cell::new(false));
        let asks = Rc::new(std::cell::RefCell::new(None));
        let mut app = App::new_with_controlled_inputs(
            State::new(),
            Box::new(Asking {
                host: ModalHost::new(Rc::clone(&open)),
                asks: Rc::clone(&asks),
            }),
        );
        app.init_layout();
        open.set(true);
        app.refresh_focus_order();
        assert!(app.accessibility.focus_trap_active);
        let named = |app: &App| {
            app.focused_node.and_then(|id| {
                app.inspect_node(id, |widget| widget.test_id().map(str::to_owned))
                    .unwrap()
            })
        };
        let before = named(&app);

        // A control behind the dialog asks for the keyboard: the dialog keeps it.
        *asks.borrow_mut() = Some("b".to_owned());
        assert!(!app.apply_focus_request());
        assert_eq!(named(&app), before, "nothing behind the dialog takes the keys");
        // So does a view asking for no control at all.
        *asks.borrow_mut() = Some(String::new());
        assert!(!app.apply_focus_request());
        assert_eq!(named(&app), before);

        // What the dialog shows asks, as a field it brings up does: it takes the keyboard.
        *asks.borrow_mut() = Some("cancel".to_owned());
        assert!(app.apply_focus_request());
        assert_eq!(named(&app).as_deref(), Some("cancel"));
    }

    phase an_option_menu_takes_no_control_focus_of_its_own;
    {
        let mut menu = crate::widget::Popover::new().with_items(["One", "Two"]);
        menu.open_at(KurboRect::new(100.0, 40.0, 180.0, 68.0), Some(1));
        assert_eq!(menu.highlighted(), 1, "it opens on the row it was given");
        let mut app = App::new_with_controlled_inputs(State::new(), Box::new(menu));
        app.init_layout();
        assert!(app.accessibility.focus_trap_active);
        assert!(
            app.focusable_order.is_empty(),
            "a menu's rows are its highlighted row, not keyboard stops"
        );
        assert_eq!(
            app.focused_node, None,
            "opening a menu takes no control's keyboard"
        );
    }
}

/// [`ModalHost`] whose tree asks for the keyboard for the control `asks` names, once, as a field
/// that wants focus does when it is built.
struct Asking {
    host: ModalHost,
    asks: Rc<std::cell::RefCell<Option<String>>>,
}
impl Widget for Asking {
    fn sync(&mut self, s: &AppModel, p: &ModelPath) {
        self.host.sync(s, p);
    }
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let kid = self.host.build_layout(taffy, theme, node_map);
        taffy.widget_node(taffy::Style::default(), &[kid], node_map, self)
    }
    fn children(&self) -> Vec<&dyn Widget> {
        vec![&self.host]
    }
    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        vec![&mut self.host as &mut (dyn Widget + '_)]
    }
    fn take_focus_request(&mut self) -> Option<String> {
        self.asks.borrow_mut().take()
    }
    fn name(&self) -> &'static str {
        "asking"
    }
}

/// Enter on what holds the keyboard, through the widget tree and the host's own fallback: the
/// same two steps a window runs.
fn press_enter(app: &mut App) {
    let event = tilo_ui_base::synthetic_input::key_input(
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
        ElementState::Pressed,
    );
    let sent = crate::testing::Dispatch::new()
        .modifiers(app.input.modifiers)
        .doc(&mut app.state.doc)
        .path(&app.state.root)
        .layout(&app.layout.taffy, app.layout.root_node.unwrap())
        .send(app.root_widget.as_mut(), &event);
    let mut handled = sent.handled;
    app.handle_unconsumed_activation_key(&event, &mut handled);
    app.dispatch_control_invocations();
}

/// A focus placed on a node the layout has not drawn yet is told to its widget once the node
/// stands, through the same path every focus takes; the place is cleared then.
#[test]
fn a_focus_placed_on_a_node_not_yet_drawn_is_told_once_it_stands() {
    let field = crate::widget::TextInput::local().with_id("field");
    let mut app = App::new_with_controlled_inputs(State::new(), Box::new(field));
    app.init_layout();
    app.update_focusable_order();
    let node = app.focusable_order[0];
    // The widget's place is not in the layout map yet, as a node the person focused stands
    // before the pass that draws it.
    let widget = app
        .layout
        .node_map
        .remove(&node)
        .expect("the field was laid out");
    app.focused_node = None;
    app.set_focused_node(Some(node));
    assert_eq!(
        app.pending_node_focus,
        Some(node),
        "the place waits for the tree that draws it"
    );
    // The pass draws it.
    app.layout.node_map.insert(node, widget);
    app.apply_focus_request();
    assert!(
        app.inspect_node(node, |widget| widget.is_focused())
            .unwrap_or(false),
        "the widget was told it holds the keyboard"
    );
    assert_eq!(
        app.pending_node_focus, None,
        "the place is cleared once the node stands"
    );
}

/// A focus held for a node not yet drawn is dropped when the keyboard moves on: the node's
/// first layout never takes it back from where the person put it.
#[test]
fn a_focus_held_for_a_node_not_yet_drawn_is_dropped_when_the_keyboard_moves() {
    let first = crate::widget::TextInput::local().with_id("first");
    let second = crate::widget::TextInput::local().with_id("second");
    let mut app = App::new_with_controlled_inputs(
        State::new(),
        Box::new(
            crate::widget::Column::new()
                .push(Box::new(first))
                .push(Box::new(second)),
        ),
    );
    app.init_layout();
    app.update_focusable_order();
    let node = app.focusable_order[0];
    let widget = app
        .layout
        .node_map
        .remove(&node)
        .expect("the field was laid out");
    app.focused_node = None;
    app.set_focused_node(Some(node));
    assert_eq!(app.pending_node_focus, Some(node));
    // The person puts the keyboard somewhere else before the node stands.
    app.set_focused_node(None);
    assert_eq!(
        app.pending_node_focus, None,
        "the place is dropped when the keyboard moves"
    );
    app.layout.node_map.insert(node, widget);
    app.apply_focus_request();
    assert!(
        !app.inspect_node(node, |widget| widget.is_focused())
            .unwrap_or(false),
        "the node's first layout did not take the keyboard back"
    );
}
