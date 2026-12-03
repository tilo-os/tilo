//! An open menu's rows as the host reaches them: a row that runs a published action
//! ([`MenuItem::for_action`]) is bound to that action under the target its accessibility
//! node names, and the widget that opened the menu runs the action behind the row when the row
//! is chosen, by a person or through its accessibility action.

use super::{ContextMenu, MenuItem};
use vello::kurbo::Point;

impl ContextMenu {
    /// The owner's top-level rows a person can choose now that run a published action, with
    /// their index.
    fn action_rows(&self) -> Vec<(usize, tilo_actions::ActionAddress)> {
        if !self.open {
            return Vec::new();
        }
        let own = self.own_rows.unwrap_or(self.items.len());
        self.items
            .iter()
            .enumerate()
            .take(own)
            .filter(|(_, item)| item.is_enabled() && item.label().is_some())
            .filter(|(_, item)| item.submenu_items().is_none())
            .filter_map(|(index, item)| Some((index, item.action_address()?)))
            .collect()
    }

    /// The actions of the row at `point`, in the open nested menu drawn over this one first:
    /// none for a row that runs no action (one of the menu's own, one that is off, or one that
    /// opens a nested menu) and none between the rows or on the menu's edge, which stand over
    /// what the menu was opened on. `None` off the open menus.
    fn row_actions_at(&self, point: [f64; 2]) -> Option<Vec<tilo_actions::ActionAddress>> {
        if let Some((_, nested)) = &self.submenu
            && let Some(actions) = nested.row_actions_at(point)
        {
            return Some(actions);
        }
        let Some(row) = self.item_at(point) else {
            return (self.open && self.rect.contains(Point::new(point[0], point[1])))
                .then(Vec::new);
        };
        Some(
            self.items
                .get(row)
                .filter(|item| item.is_enabled() && item.submenu_items().is_none())
                .and_then(MenuItem::action_address)
                .into_iter()
                .collect(),
        )
    }

    /// The actions of the row the keyboard is on, in the open nested menu first: none for a row
    /// that runs no action of its own, or where the keyboard is on no row.
    fn keyboard_row_actions(&self) -> Vec<tilo_actions::ActionAddress> {
        if let Some((_, nested)) = &self.submenu
            && nested.is_open()
        {
            return nested.keyboard_row_actions();
        }
        if !self.is_open() {
            return Vec::new();
        }
        self.hovered()
            .and_then(|row| self.items.get(row))
            .filter(|item| item.is_enabled() && item.submenu_items().is_none())
            .and_then(MenuItem::action_address)
            .into_iter()
            .collect()
    }

    /// Every press the menu's rows hold, nested rows under their parent.
    fn presses(&self) -> Vec<tilo_ui_base::widget::Press> {
        fn collect(items: &[MenuItem], into: &mut Vec<tilo_ui_base::widget::Press>) {
            for item in items {
                if let Some(press) = item.press() {
                    into.push(press.clone());
                }
                if let MenuItem::Action {
                    submenu: Some(nested),
                    ..
                } = item
                {
                    collect(nested, into);
                }
            }
        }
        let mut presses = Vec::new();
        collect(&self.items, &mut presses);
        presses
    }
}

impl tilo_ui_base::widget::controls::ActionControls for ContextMenu {
    fn attach_controls(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
        for press in self.presses() {
            press.attach(domain, attachment);
        }
    }

    /// The row under `point` is the control a press there reaches: the action it runs, and no
    /// other row's.
    fn action_addresses_at(
        &self,
        point: tilo_ui_base::kurbo::Point,
    ) -> Option<Vec<tilo_actions::ActionAddress>> {
        self.row_actions_at([point.x, point.y])
    }

    /// Enter on the open menu runs the row the keyboard is on (in the nested menu, when one is
    /// open), and no other row's. Space types into the menu's query and runs no row.
    fn focused_action_addresses(
        &self,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> Option<Vec<tilo_actions::ActionAddress>> {
        if key != tilo_ui_base::widget::controls::ActivationKey::Enter {
            return Some(Vec::new());
        }
        Some(self.keyboard_row_actions())
    }

    /// A row pressed before the menu closed hands its invocation over here.
    fn take_control_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        self.presses().into_iter().find_map(|press| press.take())
    }

    fn refresh_control_action_availability(
        &mut self,
        allowed: &std::collections::HashSet<tilo_actions::ActionAddress>,
    ) {
        let mut changed = false;
        for press in self.presses() {
            changed |= press.refresh_availability(allowed);
        }
        if changed {
            self.dirty = true;
        }
    }

    /// Each row that runs an action is bound to it, under the target its accessibility node
    /// names.
    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        let mut bindings = tilo_ui_base::widget::controls::default_bindings(self);
        for (index, address) in self.action_rows() {
            bindings.push(tilo_ui_base::widget::ControlBindingMetadata {
                control_id: format!("context-menu:item:{index}"),
                kind: tilo_ui_base::widget::ControlBindingKind::Action(address),
            });
        }
        bindings
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ContextMenu, MenuItem};

    /// A row that runs a published action is that action, named as the row's binding; a row
    /// of the menu's own binds nothing.
    #[test]
    fn a_row_that_runs_a_published_action_is_bound_to_it() {
        let share = tilo_actions::ActionAddress::new("doc:1", "share");
        let mut menu = ContextMenu::with_items(vec![
            MenuItem::selection("Share").for_action(share.clone()),
            MenuItem::selection("Rename"),
        ]);
        menu.open_at([0.0, 0.0]);
        let bindings = tilo_ui_base::widget::controls::control_action_bindings(&menu)
            .into_iter()
            .filter_map(|binding| match binding.kind {
                tilo_ui_base::widget::ControlBindingKind::Action(address) => {
                    Some((binding.control_id, address))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(bindings, [("context-menu:item:0".to_owned(), share)]);
    }
}
