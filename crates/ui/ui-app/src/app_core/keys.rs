//! What a key no widget took does: the app's fallbacks for Tab, arrows, Enter and Space, range steps
//! and the shell's tab chords, written once.

use taffy::{NodeId, TaffyTree};
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use crate::focus_navigation::Direction;

/// The app root and what dispatching an event to it needs.
pub(crate) struct RootEvent<'a> {
    pub(crate) root: &'a mut dyn tilo_ui_base::widget::Widget,
    pub(crate) state: &'a mut crate::State,
    pub(crate) modifiers: &'a winit::event::Modifiers,
    pub(crate) taffy: &'a TaffyTree<()>,
    pub(crate) node: NodeId,
    pub(crate) scale_factor: f64,
}

impl RootEvent<'_> {
    /// Hand `event` to the root widget.
    pub(crate) fn dispatch(
        self,
        event: &WindowEvent,
        handled: &mut bool,
        focus_target: &mut Option<NodeId>,
    ) {
        tilo_ui_base::input_generation::note();
        self.root.handle_event(
            event,
            &mut tilo_ui_base::widget::EventCtx {
                scale_factor: self.scale_factor,
                modifiers: self.modifiers,
                state: tilo_ui_base::widget::Edits::lend(&mut self.state.doc),
                path: &self.state.root,
                handled,
                focus_target,
                node_id: self.node,
                taffy: self.taffy,
            },
        );
    }
}

fn pressed_named(event: &WindowEvent) -> Option<NamedKey> {
    match event {
        WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    logical_key: Key::Named(named),
                    state: ElementState::Pressed,
                    ..
                },
            ..
        } => Some(*named),
        _ => None,
    }
}

impl crate::app::App {
    /// Whether History holds the keyboard.
    pub(crate) fn history_captures_input(&self) -> bool {
        false
    }

    /// Move focus to the nearest control in `direction`, or to the first one when nothing holds focus.
    /// Whether the focus moved: a direction no control lies that way is left to the host, which
    /// moves the desktop's focus on (a shell's bar handing it to a window).
    pub(crate) fn navigate_focus(&mut self, direction: Direction) -> bool {
        let order = self.keyboard_travel_order();
        let Some(current) = self.tree().focused else {
            if let Some(&first) = order.first() {
                self.move_focus(Some(first));
                return true;
            }
            return false;
        };
        let Ok(current_rect) = self.inspect_node(current, |widget| widget.get_rect()) else {
            return false;
        };
        let next = crate::focus_navigation::next(
            (current, current_rect),
            order.iter().filter_map(|&id| {
                self.inspect_node(id, |widget| widget.get_rect())
                    .ok()
                    .map(|rect| (id, rect))
            }),
            direction,
        );
        if let Some(next) = next {
            self.move_focus(Some(next));
            return true;
        }
        false
    }

    /// Tab (Shift+Tab when `shift`) through the travel order.
    pub(crate) fn focus_tab(&mut self, shift: bool) -> bool {
        let order = self.keyboard_travel_order();
        let len = order.len();
        if len == 0 {
            return false;
        }
        let focused = self.tree().focused;
        if self.tab_order_continues_in_host() {
            let at = focused.and_then(|id| order.iter().position(|&n| n == id));
            if at == Some(if shift { 0 } else { len - 1 }) {
                self.move_focus(None);
                return false;
            }
        }
        let next = {
            let tree = self.tree();
            crate::focus_navigation::tab_index(&order, focused, shift, tree.taffy)
        };
        let Some(next) = next else {
            return false;
        };
        if let Some(&id) = order.get(next) {
            self.move_focus(Some(id));
        }
        true
    }

    /// Tab and Shift+Tab move focus, unless the focused widget takes Tab or `navigation` is fenced by a
    /// modal or focus trap.
    pub(crate) fn handle_tab_navigation(&mut self, event: &WindowEvent, navigation: bool) -> bool {
        if !navigation
            || pressed_named(event) != Some(NamedKey::Tab)
            || self.focused_widget_wants_tab_input()
        {
            return false;
        }
        let modifiers = self.modifiers().state();
        if modifiers.control_key() || modifiers.alt_key() || modifiers.super_key() {
            return false;
        }
        self.focus_tab(modifiers.shift_key())
    }

    /// Whether `event` is a key that activates the focused control, as a click would: Enter or
    /// Space pressed, without Shift or Super.
    pub(crate) fn is_activation_key(&self, event: &WindowEvent) -> bool {
        let modifiers = self.modifiers().state();
        !modifiers.super_key()
            && !modifiers.shift_key()
            && matches!(
                pressed_named(event),
                Some(NamedKey::Enter | NamedKey::Space)
            )
    }

    /// Enter or Space no widget consumed activates the focused control, as a click would. Releases
    /// never activate.
    pub(crate) fn handle_unconsumed_activation_key(
        &mut self,
        event: &WindowEvent,
        handled: &mut bool,
    ) {
        if *handled || !self.is_activation_key(event) {
            return;
        }
        if self.tree().root.name() == "Terminal"
            && !self.history_captures_input()
            && let Some(root) = self.root_event()
        {
            root.dispatch(event, handled, &mut None);
            if *handled {
                self.key_fallback_acted();
                return;
            }
        }
        let Some(focused) = self.tree().focused else {
            return;
        };
        // Activation takes the accessibility route, which can report the action
        // outside the widget's input handler. Carry only this key's own serial.
        let serial = tilo_presentation::key_stamp(event).map(|(serial, _)| serial);
        if tilo_actions::remote::press_points::handling(serial, || {
            self.perform_node_action(focused, &tilo_ui_base::a11y::Action::Activate)
                .unwrap_or(false)
        }) {
            *handled = true;
            self.key_fallback_acted();
        }
    }

    /// The shell's tab chords (Ctrl+T, Ctrl+Shift+T, Ctrl+W; Cmd on macOS) when no widget consumed
    /// the press: tabs are the shell's, so every app answers them the same way through
    /// [`crate::shell_tabs`].
    pub(crate) fn handle_unconsumed_tab_chord(&self, event: &WindowEvent, handled: &mut bool) {
        if *handled {
            return;
        }
        let WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    logical_key,
                    state: ElementState::Pressed,
                    repeat: false,
                    ..
                },
            ..
        } = event
        else {
            return;
        };
        let modifiers = self.modifiers().state();
        let command = self.platform().command_modifier_down(modifiers);
        let other = modifiers.alt_key() || (modifiers.control_key() && modifiers.super_key());
        if let Some(request) =
            crate::shell_tabs::chord_request(logical_key, command, modifiers.shift_key(), other)
        {
            crate::shell_tabs::request(request);
            *handled = true;
        }
    }

    /// A focused range control steps on Left and Right no widget consumed: one step, four with Shift,
    /// to its ends with the command modifier.
    pub(crate) fn handle_unconsumed_range_key(&mut self, event: &WindowEvent, handled: &mut bool) {
        use tilo_ui_base::a11y::Action;
        if *handled {
            return;
        }
        let Some(named) = pressed_named(event) else {
            return;
        };
        let modifiers = self.modifiers().state();
        let command = self.platform().command_modifier_down(modifiers);
        let times = if modifiers.shift_key() { 4 } else { 1 };
        let (action, times) = match named {
            NamedKey::ArrowLeft if command => (Action::SetValue("0".into()), 1),
            NamedKey::ArrowRight if command => (Action::SetValue("100".into()), 1),
            NamedKey::ArrowLeft => (Action::Decrement, times),
            NamedKey::ArrowRight => (Action::Increment, times),
            _ => return,
        };
        let Some(focused) = self.tree().focused else {
            return;
        };
        let mut any = false;
        for _ in 0..times {
            any |= self.perform_node_action(focused, &action).unwrap_or(false);
        }
        if any {
            *handled = true;
            self.key_fallback_acted();
        }
    }

    /// An arrow no widget consumed moves focus (only with Alt when `require_alt`), behind the same
    /// modal and trap fence as Tab. A direction no control lies that way is not taken: the host
    /// answers it, moving the desktop's focus on from the surface it reached.
    pub(crate) fn handle_unconsumed_directional_key(
        &mut self,
        event: &WindowEvent,
        navigation: bool,
        require_alt: bool,
        handled: &mut bool,
    ) {
        if *handled || !navigation || (require_alt && !self.modifiers().state().alt_key()) {
            return;
        }
        let Some(direction) = pressed_named(event).and_then(Direction::from_key) else {
            return;
        };
        if self.navigate_focus(direction) {
            *handled = true;
        }
    }

    // Use the same scoped order as Tab, including items outside the viewport.
    // A nested strip owns its own ends. Give editors and ranges first refusal.
    fn focus_strip_end(&mut self, key: NamedKey) -> bool {
        let tree = self.tree();
        let Some(current) = tree.focused else {
            return false;
        };
        let mut ancestor = tree.taffy.parent(current);
        while let Some(strip) = ancestor {
            if self
                .inspect_node(strip, |widget| {
                    widget
                        .as_any()
                        .and_then(|any| any.downcast_ref::<crate::widget::Scrollable>())
                        .is_some_and(crate::widget::Scrollable::is_strip)
                })
                .unwrap_or(false)
            {
                let order = self.keyboard_travel_order();
                let mut items = order.into_iter().filter(|&node| {
                    std::iter::successors(tree.taffy.parent(node), |&id| tree.taffy.parent(id))
                        .any(|id| id == strip)
                });
                let target = if key == NamedKey::Home {
                    items.next()
                } else {
                    items.next_back()
                };
                if let Some(target) = target {
                    if target != current {
                        self.move_focus(Some(target));
                    }
                    return true;
                }
                return false;
            }
            ancestor = tree.taffy.parent(strip);
        }
        false
    }

    /// Every fallback, in order, for a key the widgets left unhandled.
    pub(crate) fn handle_unconsumed_key(
        &mut self,
        event: &WindowEvent,
        navigation: bool,
        tab_chords: bool,
        handled: &mut bool,
    ) {
        if !*handled
            && navigation
            && let Some(key @ (NamedKey::Home | NamedKey::End)) = pressed_named(event)
            && self.modifiers().state().is_empty()
        {
            *handled = self.focus_strip_end(key);
        }
        self.handle_unconsumed_directional_key(event, navigation, true, handled);
        self.handle_unconsumed_activation_key(event, handled);
        if !*handled && self.handle_unconsumed_host_key(event) {
            *handled = true;
        }
        if tab_chords {
            self.handle_unconsumed_tab_chord(event, handled);
        }
        self.handle_unconsumed_range_key(event, handled);
        self.handle_unconsumed_directional_key(event, navigation, false, handled);
        // A direction the window's own controls have nothing left for leaves the window: a
        // window the shell launched asks it to move the desktop's focus on from here, to the
        // controls beside it and the windows beside theirs.
        if !*handled
            && navigation
            && crate::window_toolbar::is_hosted()
            && let Some(direction) = pressed_named(event).and_then(Direction::from_key)
        {
            use crate::shell_tabs::FocusDirection;
            crate::shell_tabs::focus_left(match direction {
                Direction::Up => FocusDirection::Up,
                Direction::Down => FocusDirection::Down,
                Direction::Left => FocusDirection::Left,
                Direction::Right => FocusDirection::Right,
            });
        }
    }

    /// The control of `order` that takes the keyboard when its app does without one of its own choosing
    /// ([`tilo_ui_base::widget::keyboard_entry_rank`]).
    pub(crate) fn keyboard_entry(&self, order: &[NodeId]) -> Option<NodeId> {
        // Every control of a long list is asked its entry rank: the scope of the component they
        // belong to is held for the walk, not opened and closed for each of them.
        let tree = self.tree();
        let mut sweep =
            tilo_ui_base::widget::bound_nodes::NodeSweep::new(tree.bindings, tree.node_map);
        let mut automatic = None;
        'controls: for &node in order {
            // SAFETY: the host owns this stable tree; only the rank and bounds leave the visit.
            let Ok(Some((rank, mut bounds))) = (unsafe {
                sweep.inspect(node, |widget| {
                    tilo_ui_base::widget::keyboard_entry_rank(widget)
                        .map(|rank| (rank, widget.get_rect()))
                })
            }) else {
                continue;
            };
            if rank == 0 {
                return Some(node);
            }
            if automatic.is_some() {
                continue;
            }
            // Opening a pane must not scroll past its first controls to reach a field.
            // Explicit defaults above and deliberate Tab travel can still reveal it.
            let mut parent = tree.taffy.parent(node);
            while let Some(id) = parent {
                // SAFETY: same stable tree, with no reference held from the previous visit.
                if let Ok(Some(clip)) =
                    unsafe { sweep.inspect(id, |widget| widget.child_clip_rect()) }
                {
                    bounds = bounds.intersect(clip);
                    if bounds.is_zero_area() {
                        continue 'controls;
                    }
                }
                parent = tree.taffy.parent(id);
            }
            automatic = Some(node);
        }
        automatic
    }

    /// The window took the keyboard (it opened, was brought forward, or the person pressed one of the
    /// app's slots in its bar): when nothing in it holds the keyboard, the app's keyboard entry takes
    /// it, so what is typed next reaches the app. Never a button merely for being first.
    pub(crate) fn hand_keyboard_to_app(&mut self) {
        *self.keyboard_entry_owed() = false;
        if self.tree().focused.is_some() {
            return;
        }
        let order = self.keyboard_entry_order();
        match self.keyboard_entry(&order) {
            Some(target) => self.move_focus(Some(target)),
            None => *self.keyboard_entry_owed() = true,
        }
    }

    /// A tree was built while the window owes its entry the keyboard: the entry takes it, if nothing in
    /// the window took it meanwhile.
    pub(crate) fn hand_owed_keyboard(&mut self) {
        if std::mem::take(self.keyboard_entry_owed()) {
            self.hand_keyboard_to_app();
        }
    }

    /// Keys the host answers itself, after Enter and Space and before the shell's tab chords.
    #[cfg(all(feature = "native", feature = "model"))]
    pub(crate) fn handle_unconsumed_host_key(&mut self, event: &WindowEvent) -> bool {
        self.handle_unconsumed_search_key(event) || self.handle_unconsumed_typed_key(event)
    }

    /// Without the native host, or Tilo's model that search and the send-to box belong to, the
    /// host answers no key of its own: the key goes on.
    #[cfg(not(all(feature = "native", feature = "model")))]
    pub(crate) fn handle_unconsumed_host_key(&self, _event: &WindowEvent) -> bool {
        false
    }
}
