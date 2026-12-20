//! Keep the editor mounted while the person decides. A discard authorizes
//! only leaving this presentation. It never retries an edit or signs a call.
use std::cell::Cell;
use std::rc::Rc;

use tilo_ui_base::widget::WindowCloseAdmission;
use ui::component_lifecycle::ComponentLifecycle;
use ui::widget::ModalDialog;

use super::{Absent, AppWindow, Fit, Level, Pane, ToApp, ToUi, UiNode, Value, of_level, t};

pub(super) enum Departure {
    Asking {
        navigation: Option<Box<ToApp>>,
        focus: Option<String>,
        discard: Rc<Cell<Option<bool>>>,
    },
    CloseRequested,
    Closing,
}

impl AppWindow {
    fn ask_leave(&mut self, navigation: Option<ToApp>) {
        if self.departure.is_some() || self.form.is_some() || self.ask.is_some() {
            return;
        }
        let discard = Rc::new(Cell::new(None));
        let yes = Rc::clone(&discard);
        let no = Rc::clone(&discard);
        let mut body = UiNode::empty("ui.Text", "leave");
        body.props
            .insert("value".into(), Value::Text(t("tilolang-leave-body")));
        let fields = self.reconciler.borrow_mut().build(&body);
        let sheet = ModalDialog::new(t("tilolang-leave-title"), Pane::new(fields))
            .with_destructive(true)
            .primary_action(t("tilolang-leave-discard"), move || yes.set(Some(true)))
            .secondary_action(t("tilolang-form-cancel"), move || no.set(Some(false)))
            .with_foot_sheet()
            .open(true);
        self.departure = Some(Departure::Asking {
            navigation: navigation.map(Box::new),
            focus: self.focused_field(),
            discard,
        });
        self.set_body_part(Self::FORM_PART, Box::new(sheet), Fit::hug());
    }

    pub(super) fn cancel_leave(&mut self) {
        if let Some(Departure::Asking { .. }) = self.departure.take() {
            self.set_body_part(Self::FORM_PART, Box::new(Absent::new()), Fit::hug());
        }
    }

    fn navigation(message: &ToApp) -> bool {
        matches!(
            message,
            ToApp::Back | ToApp::Open { .. } | ToApp::OpenReference { .. }
        )
    }

    pub(super) fn navigation_pending(&self) -> bool {
        matches!(&self.departure, Some(Departure::Asking { discard, .. }) if discard.get() == Some(true))
            || self.out.iter().any(Self::navigation)
    }

    // receive() accounts for input before applying an incoming frame. An
    // old request can therefore already be queued, but not yet signed.
    pub(super) fn retire_navigation(&mut self) {
        self.cancel_leave();
        self.out.retain(|message| !Self::navigation(message));
    }

    // A new presentation, field revision, or outcome retires the question
    // and its callbacks. Never carry a decision across a redraw of its data.
    pub(super) fn leave_update(&mut self, message: &ToUi) {
        // A passive label cannot supply a navigation target. Keep the
        // unsent gesture, but never carry a discard decision across updates.
        if let ToUi::Patch { level, patches } = message {
            let view = match level {
                Level::Root => self.root.as_ref(),
                Level::Detail => self.detail.as_ref(),
            };
            if let Some(view) = view
                && patches.iter().all(|patch| passive_text(&view.tree, patch))
            {
                self.cancel_leave();
                return;
            }
        }
        if let ToUi::Opened { target, .. } = message {
            self.announced_target = Some(target.clone());
        }
        if matches!(
            message,
            ToUi::Opened { .. }
                | ToUi::Loading
                | ToUi::NotStarted(_)
                | ToUi::CloseWindow
                | ToUi::ResumePage { .. }
                | ToUi::PageItem { .. }
                | ToUi::Page { .. }
                | ToUi::PageFor { .. }
                | ToUi::Open { .. }
                | ToUi::Close
                | ToUi::Patch { .. }
                | ToUi::Form(_)
                | ToUi::Ask(_)
                | ToUi::History(_)
                | ToUi::Front { .. }
        ) {
            self.retire_navigation();
        } else if matches!(message, ToUi::Bound { .. } | ToUi::Save(_)) {
            self.cancel_leave();
        }
    }

    fn pending_input(&self) -> bool {
        !self.typed.is_empty()
            || !self.awaiting_edits.is_empty()
            || !self.persisting.is_empty()
            || self.keys.composing
    }

    pub(super) fn guard_departure(&mut self) {
        if self.departure.is_none() && !self.pending_input() {
            return;
        }
        let held = self
            .typed
            .iter()
            .any(|t| t.key.as_ref().is_none_or(|k| of_level(Level::Detail, k)));
        let dirty_detail = self.detail.is_some()
            && (held
                || self.keys.composing
                || self
                    .awaiting_edits
                    .iter()
                    .chain(&self.persisting)
                    .any(|k| of_level(Level::Detail, k)));
        let mut request = None;
        let asking = self.departure.is_some();
        let mut changed = false;
        self.out.retain(|message| {
            let leaves = match message {
                ToApp::Back | ToApp::OpenReference { .. } => dirty_detail,
                ToApp::Open { resource } => {
                    dirty_detail
                        && (self.announced_target.as_ref() == Some(resource)
                            || self.detail.as_ref().is_some_and(|d| d.target != *resource))
                }
                _ => false,
            };
            if leaves {
                request.get_or_insert_with(|| message.clone());
            } else if asking
                && (super::press_of(message).is_some()
                    || matches!(message, ToApp::SaveAgain | ToApp::Serving { .. }))
            {
                changed = true;
            }
            !leaves
        });
        if changed {
            self.cancel_leave();
        }
        // Unplaced text still belongs to the press that will place it. Do
        // not discard it or forward it into a replacement presentation.
        if let Some(message) = request {
            if held || self.keys.composing {
                self.say_notice(&t("tilolang-leave-wait"), super::wire::NoticeKind::Warning);
            } else {
                self.ask_leave(Some(message));
            }
        }
        let Some(Departure::Asking { discard, .. }) = &self.departure else {
            return;
        };
        let Some(accepted) = discard.take() else {
            return;
        };
        let Some(Departure::Asking {
            navigation, focus, ..
        }) = self.departure.take()
        else {
            return;
        };
        self.set_body_part(Self::FORM_PART, Box::new(Absent::new()), Fit::hug());
        if !accepted {
            if let Some(key) = focus {
                self.ask_focus(key);
            }
        } else if let Some(message) = navigation {
            self.out.push(*message);
        } else {
            self.departure = Some(Departure::CloseRequested);
        }
    }
}

impl ComponentLifecycle for AppWindow {
    fn on_window_close_requested(&mut self) -> WindowCloseAdmission {
        if !self.events.is_empty() || self.keys.composing {
            self.cancel_leave();
            return WindowCloseAdmission::Defer;
        }
        if !self.pending_input() || matches!(self.departure, Some(Departure::Closing)) {
            self.cancel_leave();
            return WindowCloseAdmission::Allow;
        }
        self.ask_leave(None);
        WindowCloseAdmission::Defer
    }

    fn take_window_close_intent(&mut self) -> bool {
        if matches!(self.departure, Some(Departure::CloseRequested)) {
            self.departure = Some(Departure::Closing);
            return true;
        }
        false
    }
}

fn passive_text(mut node: &UiNode, patch: &super::wire::Patch) -> bool {
    let super::wire::Patch::SetProp { path, name, .. } = patch else {
        return false;
    };
    // A label inside a clickable row may identify the item being opened.
    let passive = |n: &UiNode| n.events.is_empty() && n.binding.is_none() && n.anchor.is_none();
    for key in path {
        if !passive(node) {
            return false;
        }
        let Some(child) = node.children.iter().find(|child| child.key == *key) else {
            return false;
        };
        node = child;
    }
    name == "value" && node.kind == "ui.Text" && passive(node)
}
