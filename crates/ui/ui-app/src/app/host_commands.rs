//! This app as the host chrome sees it: its commands, and the one local API
//! they enter.

use super::App;
use crate::host_chrome::edit::{EDIT_OPERATION, EDIT_RESOURCE, edit_resource};
use crate::host_chrome::model::{self, HostCommand, RecentChange};
#[cfg(feature = "model")]
use crate::state::StateHistory as _;
use tilo_ui_base::platform::HostShortcut;

/// Changes whenever a host command's label, enabled state or presence may
/// have, so the host chrome rebuilds only then.
#[cfg(all(feature = "native", not(target_os = "android")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HostCommandsKey {
    undo: u64,
    framework_history_open: bool,
    palette: bool,
    focus: Option<taffy::NodeId>,
    local_history: Option<(bool, bool, bool)>,
    resources: (u64, u64),
    /// Recent changes show relative times, which age by the minute.
    minute: u64,
}

/// The Edit API: the one undo, reached by keyboard, menu and automation.
impl App {
    /// Run an `tilo.host:edit` operation: the same undo the keyboard does.
    pub(super) fn execute_edit_operation(
        &mut self,
        encoded: &tilo_actions::EncodedAction,
    ) -> Result<(), String> {
        debug_assert_eq!(encoded.type_id, EDIT_OPERATION);
        let request =
            serde_json::from_slice(&encoded.payload).map_err(|_| "Invalid Edit operation")?;
        self.perform_undo_request(request);
        Ok(())
    }

    pub(super) fn edit_resource_for(
        &mut self,
        address: &tilo_actions::ActionAddress,
    ) -> Option<tilo_actions::ResourceSpec> {
        (address.resource == EDIT_RESOURCE).then(|| self.focused_edit_resource())
    }

    fn focused_edit_resource(&mut self) -> tilo_actions::ResourceSpec {
        let mut resource = edit_resource(&self.focused_undo_status());
        if tilo_ui_base::widget::undo_access::local_undo_is_deferred(self.root_widget.as_ref()) {
            for action in &mut resource.actions {
                let ty = action.type_mut();
                ty.contract.execution =
                    tilo_actions::ExecutionMode::Background { cancellable: false };
                ty.contract.result = tilo_actions::ResultSpec::Job;
                // The page's own editing history on this device.
                ty.contract.tags.push(tilo_actions::OWN_DEVICE_SCOPE.into());
                ty.description = Some(tilo_ui_base::i18n::I18nManager::lookup_plain(
                    "host-native-page-history-scope",
                ));
            }
        }
        if matches!(
            tilo_ui_base::widget::undo_access::local_undo_status(self.root_widget.as_ref()),
            Some(tilo_ui_base::widget::undo_access::LocalUndoStatus::Pending)
        ) {
            for action in &mut resource.actions {
                action.type_mut().contract.availability = tilo_actions::Availability::Unavailable {
                    code: "native_history_unobserved".into(),
                    reason: tilo_ui_base::i18n::I18nManager::lookup_plain(
                        "host-native-history-unobserved",
                    ),
                };
            }
        }
        resource
    }

    #[cfg(feature = "model")]
    pub(super) fn refresh_local_undo_discovery(&mut self) -> bool {
        let status =
            tilo_ui_base::widget::undo_access::local_undo_status(self.root_widget.as_ref())
                .map(|s| s.key());
        if status == self.actions.local_history_status {
            return false;
        }
        self.actions.local_history_status = status;
        self.invalidate_widget_resource_cache();
        true
    }

    /// Undo or redo for the local author, offered first to a focused
    /// component with its own history (a text field), then to the focused
    /// document. Keyboard, menu and automation all land here.
    /// Whether it moved anything.
    pub(crate) fn perform_undo_request(
        &mut self,
        request: tilo_ui_base::widget::undo_access::UndoRequest,
    ) -> bool {
        if tilo_ui_base::widget::undo_access::handle_local_undo_request(
            self.root_widget.as_mut(),
            request,
        ) {
            self.needs_sync = true;
            return true;
        }
        // A document's history is Tilo's model's: without it only a field's own undo moves.
        #[cfg(feature = "model")]
        let moved = self.perform_document_undo(request);
        #[cfg(not(feature = "model"))]
        let moved = false;
        moved
    }

    /// Undo or redo in the focused document, for the local author.
    #[cfg(feature = "model")]
    fn perform_document_undo(
        &mut self,
        request: tilo_ui_base::widget::undo_access::UndoRequest,
    ) -> bool {
        // Otherwise round-tripping document undo/redo loses caret position.
        let current_meta = tilo_ui_base::widget::undo_points::get_state(self.root_widget.as_ref());
        let current_focus_idx = self
            .focused_node
            .and_then(|id| self.focusable_order.iter().position(|x| *x == id));
        let binding = self
            .focused_node
            .and_then(|node| {
                self.bindings
                    .binding_for(node)
                    .map(|binding| crate::bound_dispatch::callback_binding_of(&*binding).clone())
            })
            .or_else(|| crate::bound_dispatch::callback_binding(&*self.root_widget));
        if let Some(binding) = binding {
            let moved = self.move_bound_history(&binding, request);
            if moved {
                self.needs_sync = true;
                self.layout.layout_dirty = true;
            }
            return moved;
        }
        let owned = self
            .focused_node
            .is_some_and(|node| self.bindings.owns_document(node));
        let author = Some(&self.local_author);
        let entry = match request {
            tilo_ui_base::widget::undo_access::UndoRequest::Undo => {
                self.state.undo_as(author, current_focus_idx, current_meta)
            }
            tilo_ui_base::widget::undo_access::UndoRequest::Redo => {
                self.state.redo_as(author, current_focus_idx, current_meta)
            }
        };
        let Some(entry) = entry else {
            return false;
        };
        if owned {
            self.needs_sync = true;
            self.layout.layout_dirty = true;
        } else {
            self.apply_undo_entry(entry);
        }
        true
    }

    #[cfg(feature = "model")]
    /// Undo or redo in `binding`'s document. A history holding a step that
    /// queued an outside consequence moves through the document's published
    /// history action at the broker, so its inverse is a new admitted
    /// invocation; any other moves in place. Whether it moved.
    pub(super) fn move_bound_history(
        &mut self,
        binding: &crate::bound_dispatch::CallbackBinding,
        request: tilo_ui_base::widget::undo_access::UndoRequest,
    ) -> bool {
        if self.collaboration.manager.is_connected() {
            match binding.history_uses_compensation(&mut self.state.doc) {
                Ok(true) => {
                    return match self.invoke_bound_history(binding, request) {
                        Ok(_) => true,
                        Err(error) => {
                            tracing::warn!(%error, "document history admission refused");
                            false
                        }
                    };
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(?error, "document history owner unavailable");
                    return false;
                }
            }
        }
        binding
            .history_request(&mut self.state.doc, request)
            .ok()
            .flatten()
            .is_some()
    }

    /// What Undo would do for the target the keyboard would undo in. Reads a
    /// snapshot, so a pending edit keeps its undo step open.
    pub(super) fn focused_undo_status(&mut self) -> tilo_ui_base::widget::undo_access::UndoStatus {
        if let Some(local) =
            tilo_ui_base::widget::undo_access::local_undo_status(self.root_widget.as_ref())
        {
            return match local {
                tilo_ui_base::widget::undo_access::LocalUndoStatus::Ready(status) => status,
                tilo_ui_base::widget::undo_access::LocalUndoStatus::Pending => Default::default(),
            };
        }
        #[cfg(feature = "model")]
        let status = self.focused_document_undo_status();
        #[cfg(not(feature = "model"))]
        let status = tilo_ui_base::widget::undo_access::UndoStatus::default();
        status
    }

    #[cfg(feature = "model")]
    fn focused_document_undo_status(&mut self) -> tilo_ui_base::widget::undo_access::UndoStatus {
        let focused = self.focused_node;
        if let Some(binding) = focused
            .and_then(|node| {
                self.bindings
                    .binding_for(node)
                    .map(|binding| crate::bound_dispatch::callback_binding_of(&*binding).clone())
            })
            .or_else(|| crate::bound_dispatch::callback_binding(&*self.root_widget))
        {
            return binding.undo_status(&mut self.state.doc).unwrap_or_default();
        }
        self.state.undo_status_snapshot(Some(&self.local_author))
    }
}

impl App {
    /// The commands the host chrome presents. Recent changes are read from
    /// the document history, so only a History menu asks for them.
    pub fn host_commands(&mut self, with_recent_changes: bool) -> Vec<HostCommand> {
        let declared = self.collect_declared_resources();
        // The window offers the system Edit actions itself, unless what it shows already
        // publishes them (an app window whose instance runs it elsewhere puts them on the surface
        // it sends): one `tilo.host:edit` per window, and its menu shows Undo once.
        let mut resources = if declared
            .iter()
            .any(|resource| resource.id.as_str() == EDIT_RESOURCE)
        {
            Vec::new()
        } else {
            vec![self.focused_edit_resource()]
        };
        resources.extend(self.history_local_resources());
        if self.palette_presented()
            && let Some(search) = resources.iter_mut().find(|resource| {
                resource.id.as_str() == crate::widget::search_request::SEARCH_RESOURCE
            })
        {
            // The open palette answers its own shortcut by closing.
            for action in &mut search.actions {
                action.type_mut().contract.availability = tilo_actions::Availability::Unavailable {
                    code: "search_open".into(),
                    reason: tilo_ui_base::i18n::I18nManager::lookup_plain("host-search"),
                };
            }
        }
        resources.extend(declared);
        let recent = if with_recent_changes {
            self.recent_changes()
        } else {
            Vec::new()
        };
        model::host_commands(
            &resources,
            &recent,
            self.input.platform,
            tilo_process_services::time::wall(),
        )
    }

    /// A counter that moves whenever the document's history does: Tilo's model keeps that
    /// history, and without it a field's own undo stands in the key alone.
    #[cfg(all(feature = "native", not(target_os = "android")))]
    fn document_history_revision(&self) -> u64 {
        #[cfg(feature = "model")]
        let revision = self.state.history_revision();
        #[cfg(not(feature = "model"))]
        let revision = 0;
        revision
    }

    #[cfg(all(feature = "native", not(target_os = "android")))]
    pub(crate) fn host_commands_key(&self) -> HostCommandsKey {
        HostCommandsKey {
            undo: self.document_history_revision(),
            framework_history_open: self.history_open(),
            palette: self.palette_presented(),
            focus: self.focused_node,
            local_history: tilo_ui_base::widget::undo_access::local_undo_status(
                self.root_widget.as_ref(),
            )
            .map(|s| s.key()),
            resources: (
                self.actions.resource_generation.get(),
                self.actions.permission_generation.get(),
            ),
            minute: tilo_process_services::time::unix_now() / 60,
        }
    }

    /// Activate a host command through the same local API the palette and
    /// assistive technology enter. Returns whether the API accepted it.
    pub fn invoke_host_command(&mut self, invocation: &tilo_actions::ControlInvocation) -> bool {
        let argument = (!invocation.arguments.is_empty()).then(|| {
            format!(
                "{}{}",
                tilo_actions::ARGUMENTS_JSON_PREFIX,
                serde_json::Value::Object(invocation.arguments.clone())
            )
        });
        self.invoke_local_address(&invocation.address, argument.as_deref())
    }

    /// The command a host shortcut stands for, invoked; `false` when it is
    /// unavailable, so the key can still reach the app.
    pub fn invoke_host_shortcut(&mut self, service: HostShortcut) -> bool {
        let shortcut = service.shortcut(self.input.platform);
        let invocation = self
            .host_commands(false)
            .into_iter()
            .find(|command| command.enabled && command.shortcut.as_ref() == Some(&shortcut))
            .and_then(|command| command.invocation());
        invocation.is_some_and(|invocation| self.invoke_host_command(&invocation))
    }

    /// The newest changes people made, as this app's History lists them.
    fn recent_changes(&self) -> Vec<RecentChange> {
        #[cfg(feature = "model")]
        let recent = self
            .history_rows()
            .iter()
            .rev()
            .take(model::RECENT_CHANGES)
            .map(RecentChange::from_entry)
            .collect();
        // History is Tilo's model's: without it there are no changes to list.
        #[cfg(not(feature = "model"))]
        let recent = Vec::new();
        recent
    }

    /// The rows whichever History serves this app lists, in causal order.
    #[cfg(feature = "model")]
    fn history_rows(&self) -> Vec<crate::widget::HistoryEntry> {
        self.history
            .as_ref()
            .map(|history| history.current_entries(&self.state.doc))
            .unwrap_or_default()
    }
}
