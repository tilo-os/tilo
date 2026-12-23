// The app's side of the core its frames run.

impl App {
    pub(crate) fn tree(&self) -> crate::app_core::AppTree<'_> {
        crate::app_core::AppTree {
            root: self.root_widget.as_ref(),
            bindings: &self.bindings,
            node_map: &self.layout.node_map,
            taffy: &self.layout.taffy,
            focused: self.focused_node,
            root_node: self.layout.root_node,
            #[cfg(feature = "model")]
            pointer: &self.input.pointer,
        }
    }

    pub(crate) fn document(&mut self) -> crate::app_core::HostDocument<'_> {
        crate::app_core::HostDocument {
            state: &mut self.state,
            bindings: &self.bindings,
            node_map: &self.layout.node_map,
        }
    }

    /// Whether the window's History is open.
    #[cfg(all(feature = "native", not(target_os = "android")))]
    pub(crate) fn history_open(&self) -> bool {
        false
    }

    /// The action palette, open or arriving. Tilo's model is the action layer it searches and
    /// runs: without it a window has none.
    pub(crate) fn palette_widget(&self) -> Option<&dyn Widget> {
        #[cfg(feature = "model")]
        let palette = self
            .actions
            .action_palette
            .as_deref()
            .map(|palette| palette as &dyn Widget);
        #[cfg(not(feature = "model"))]
        let palette = None;
        palette
    }

    /// [`Self::palette_widget`], to change.
    pub(crate) fn palette_widget_mut(&mut self) -> Option<&mut dyn Widget> {
        #[cfg(feature = "model")]
        let palette = self
            .actions
            .action_palette
            .as_deref_mut()
            .map(|palette| palette as &mut dyn Widget);
        #[cfg(not(feature = "model"))]
        let palette = None;
        palette
    }

    /// The action palette while it takes the window.
    pub(crate) fn presented_palette(&self) -> Option<&dyn Widget> {
        #[cfg(feature = "model")]
        let palette = self
            .actions
            .action_palette
            .as_deref()
            .filter(|palette| palette.is_presented())
            .map(|palette| palette as &dyn Widget);
        #[cfg(not(feature = "model"))]
        let palette = None;
        palette
    }

    /// Whether the action palette is open.
    pub(crate) fn palette_open(&self) -> bool {
        self.palette_widget().is_some()
    }

    /// Whether the action palette takes the window.
    pub(crate) fn palette_presented(&self) -> bool {
        self.presented_palette().is_some()
    }

    /// Whether the action palette is still arriving or leaving.
    pub(crate) fn palette_moving(&self) -> bool {
        #[cfg(feature = "model")]
        let moving = self
            .actions
            .action_palette
            .as_deref()
            .is_some_and(crate::action_palette::ActionPalette::is_moving);
        #[cfg(not(feature = "model"))]
        let moving = false;
        moving
    }

    pub(crate) fn visit_layout_roots(&self, visit: &mut dyn FnMut(&dyn Widget)) {
        visit(self.root_widget.as_ref());
        if let Some(palette) = self.palette_widget() {
            visit(palette);
        }
    }

    /// What the window presents: the palette while it takes the window, else the app's own surface.
    pub(crate) fn presentation_roots(&self) -> Vec<&dyn Widget> {
        let mut roots: Vec<&dyn Widget> = Vec::new();
        if let Some(palette) = self.presented_palette() {
            roots.push(palette);
            return roots;
        }
        roots.push(self.root_widget.as_ref());
        roots
    }

    pub(crate) fn pointer_hovers(&self) -> bool {
        // Dragging across a stationary control must not bring its
        // tooltip up over the item being carried.
        self.input.pointer.buttons == 0 && self.input.interaction.supports_hover()
    }

    pub(crate) fn adopted_layout_mut(&mut self) -> &mut crate::retained_widgets::Adopted {
        &mut self.layout.adopted
    }

    pub(crate) fn layout_mut(&mut self) -> crate::app_core::HostLayout<'_> {
        crate::app_core::HostLayout {
            taffy: &mut self.layout.taffy,
            node_map: &mut self.layout.node_map,
            bindings: &mut self.bindings,
            focused: &mut self.focused_node,
        }
    }

    pub(crate) fn discard_layout_maps(&mut self) {
        self.bindings.clear();
        self.layout.node_map.clear();
        self.layout.adopted.clear();
        self.layout.request_rebuild();
    }

    pub(crate) fn layout_admitted(&mut self) {
        self.layout.admissions = self.layout.admissions.wrapping_add(1);
    }

    #[cfg(all(test, feature = "model"))]
    pub(crate) fn composition_replaced(&mut self) -> bool {
        self.forget_replaced_widgets()
    }

    pub(crate) fn remount_parts(&mut self) -> crate::app_core::HostRemount<'_> {
        crate::app_core::HostRemount {
            root: self.root_widget.as_mut(),
            state: &self.state,
            theme: &self.theme,
            taffy: &mut self.layout.taffy,
            node_map: &mut self.layout.node_map,
            bindings: &mut self.bindings,
            #[cfg(feature = "model")]
            close_reports: &mut self.component_close_reports,
            interaction: self.input.interaction,
        }
    }

    pub(crate) fn begin_remount(&mut self) -> bool {
        self.layout.remount = false;
        !self.layout.structure_dirty && self.layout.root_node.is_some()
    }

    pub(crate) fn remount_requested(&self) -> bool {
        self.layout.remount
    }

    pub(crate) fn remounted(&mut self, built: usize) {
        self.layout.remounts = self.layout.remounts.wrapping_add(1);
        let built = u64::try_from(built).unwrap_or(u64::MAX);
        self.layout.frames.nodes_built = self.layout.frames.nodes_built.saturating_add(built);
        self.layout.layout_dirty = true;
        // Fresh controls have not seen where the pointer is.
        self.input.pointer_replay.mark_unsettled();
        self.needs_sync = false;
        self.invalidate_widget_resource_cache();
    }

    pub(crate) fn composition_dirty(&mut self) -> bool {
        self.take_composition_dirty()
    }

    pub(crate) fn widget_reached(&mut self) {
        self.mark_semantic_tree_stale();
    }

    #[cfg(feature = "model")]
    pub(crate) fn host_root_mut(&mut self) -> &mut dyn Widget {
        self.root_widget.as_mut()
    }

    #[cfg(feature = "model")]
    pub(crate) fn acting_for_mut(
        &mut self,
    ) -> &mut std::collections::HashMap<
        tilo_actions::InvocationId,
        crate::invocation_scope::Continuation,
    > {
        &mut self.actions.acting_for
    }
}

impl App {
    /// The modifier keys held now.
    pub(crate) fn modifiers(&self) -> &winit::event::Modifiers {
        &self.input.modifiers
    }

    pub(crate) fn platform(&self) -> tilo_ui_base::platform::PlatformConventions {
        self.input.platform
    }

    /// The focus order, kept inside the keyboard scope (the focused shell
    /// window, [`tilo_ui_base::widget::Marks::SCOPES_KEYBOARD_FOCUS`])
    /// unless a trap owns the keyboard.
    pub(crate) fn keyboard_travel_order(&self) -> Vec<taffy::NodeId> {
        if self.accessibility.focus_trap_active {
            return self.focusable_order.clone();
        }
        self.tree()
            .within_keyboard_scope(self.focusable_order.clone())
    }

    pub(crate) fn keyboard_entry_order(&self) -> Vec<taffy::NodeId> {
        self.focusable_order.clone()
    }

    pub(crate) fn keyboard_entry_owed(&mut self) -> &mut bool {
        &mut self.input.keyboard_entry_owed
    }

    pub(crate) fn move_focus(&mut self, node: Option<taffy::NodeId>) {
        self.set_focused_node(node);
    }

    pub(crate) fn key_fallback_acted(&mut self) {
        self.needs_sync = true;
        self.layout.layout_dirty = true;
    }

    pub(crate) fn root_event(&mut self) -> Option<crate::app_core::RootEvent<'_>> {
        Some(crate::app_core::RootEvent {
            node: self.layout.root_node?,
            root: self.root_widget.as_mut(),
            state: &mut self.state,
            modifiers: &self.input.modifiers,
            taffy: &self.layout.taffy,
            scale_factor: 1.0,
        })
    }

    pub(crate) fn tab_order_continues_in_host(&self) -> bool {
        self.input.tab_order_continues_in_host
    }
}
