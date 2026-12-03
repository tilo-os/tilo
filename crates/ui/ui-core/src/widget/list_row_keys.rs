//! How a focused row answers the keyboard: the arrows arm one of its actions and Enter or
//! Space runs it, Space toggles a leading checkbox, Delete runs its destructive action, and
//! a key a command in its menu declares runs that command.

use winit::event::ElementState;
use winit::event::WindowEvent;
use winit::keyboard::Key;
use winit::keyboard::NamedKey;

use tilo_ui_base::widget::controls::ActivationKey;

use super::Leading;
use super::ListRow;

/// What an activation key does on a focused row.
#[derive(Clone, Copy)]
pub(super) enum RowActivation {
    /// Run the row's action the arrows armed, by its index among the ones shown.
    Armed(usize),
    /// Check or clear the row's leading box.
    Check,
    /// The row's own activation, which its activation part answers.
    Own,
}

impl ListRow {
    /// What `key` does on this row: the one answer its key handler acts on and the person's
    /// press of the row is credited by. Nothing for a disabled row or a key that activates
    /// nothing.
    pub(super) fn activation_on(&self, key: ActivationKey) -> Option<RowActivation> {
        if self.activation.state.disabled || !key.activates() {
            return None;
        }
        Some(if let Some(armed) = self.armed_action {
            RowActivation::Armed(armed)
        } else if key == ActivationKey::Space
            && matches!(self.leading, Some(Leading::Checkbox { .. }))
        {
            RowActivation::Check
        } else {
            RowActivation::Own
        })
    }

    /// Arrow keys step through the actions of a focused row; Enter or Space runs the armed
    /// one, Escape disarms.
    pub(super) fn handle_key(
        &mut self,
        event: &WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        let WindowEvent::KeyboardInput { event, .. } = event else {
            return false;
        };
        if !self.activation.state.focused
            || self.activation.state.disabled
            || event.state != ElementState::Pressed
        {
            return false;
        }
        let count = self.shown_actions().len();
        let handled = match &event.logical_key {
            Key::Named(NamedKey::ArrowRight) if count > 0 => {
                self.armed_action = Some(
                    self.armed_action
                        .map_or(0, |i| i.saturating_add(1).min(count.saturating_sub(1))),
                );
                true
            }
            Key::Named(NamedKey::ArrowLeft) if self.armed_action.is_some() => {
                self.armed_action = self.armed_action.and_then(|i| i.checked_sub(1));
                true
            }
            Key::Named(NamedKey::Escape) if self.armed_action.is_some() => {
                self.armed_action = None;
                true
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                match ActivationKey::of(&event.logical_key).and_then(|key| self.activation_on(key))
                {
                    Some(RowActivation::Armed(armed)) => self.run_action(armed),
                    Some(RowActivation::Check) => self.toggle_checkbox(),
                    Some(RowActivation::Own) | None => false,
                }
            }
            Key::Named(NamedKey::Delete) => match &mut self.swipe {
                Some(swipe) if swipe.destructive => {
                    swipe.run();
                    true
                }
                _ => false,
            },
            _ => false,
        };
        let handled = handled
            || tilo_ui_base::platform::Shortcut::pressed(
                &event.logical_key,
                ctx.modifiers.state(),
                tilo_ui_base::platform::PlatformConventions::default(),
            )
            .and_then(|pressed| {
                self.shortcuts
                    .iter()
                    .find(|(declared, _)| declared.same_press(&pressed))
                    .map(|(_, run)| run.clone())
            })
            .is_some_and(|run| {
                run();
                true
            });
        if handled {
            self.dirty = true;
            *ctx.handled = true;
        }
        handled
    }
}
