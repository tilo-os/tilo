//! Window-bar History delegation to a root widget implementing [`crate::widget::WindowHistory`].

use super::App;
use tilo_ui_base::widget::Widget as _;

impl App {
    /// Tell the app whether its window bar presents History and search.
    pub(crate) fn set_window_presents_history(&mut self, tab_presents: bool) {
        self.set_window_presents_bar(tab_presents);
    }

    /// The History control the window shows for this app, if its root widget offers one
    /// ([`crate::widget::WindowHistory`]).
    pub(crate) fn window_history_control(&self) -> Option<crate::history_api::HistoryControl> {
        #[cfg(feature = "model")]
        {
            tilo_ui_base::widget::capability::capability::<dyn crate::widget::WindowHistory>(
                self.root_widget.as_ref(),
            )
            .and_then(crate::widget::WindowHistory::window_history_control)
        }
        #[cfg(not(feature = "model"))]
        {
            None
        }
    }

    /// The window's History control was pressed: run it on the root widget's
    /// [`crate::widget::WindowHistory`].
    pub(crate) fn invoke_window_history_control(
        &mut self,
        control: crate::history_api::HistoryControl,
    ) -> Result<(), String> {
        #[cfg(feature = "model")]
        {
            let history = tilo_ui_base::widget::capability::capability_mut::<
                dyn crate::widget::WindowHistory,
            >(self.root_widget.as_mut())
            .ok_or_else(|| format!("{control:?}: this window keeps no History"))?;
            history.invoke_window_history_control(control)?;
            self.needs_sync = true;
            self.layout.layout_dirty = true;
            Ok(())
        }
        #[cfg(not(feature = "model"))]
        {
            Err(format!("{control:?}: this window keeps no History"))
        }
    }

    /// Present the window's search as the window's palette.
    pub fn present_history_in_header(&mut self) {
        self.search_presented = true;
        self.invalidate_widget_resource_cache();
    }

    /// Build the layout tree for the root widget and (when presented) the action palette,
    /// rebuilding the bound-node map and admitting layout maps.
    pub(super) fn build_presentation(&mut self) {
        let _window = tilo_ui_base::motion::laying_out_window(self.layout.root_node.is_some());
        #[cfg(feature = "model")]
        let palette_node = self
            .actions
            .action_palette
            .as_deref_mut()
            .filter(|palette| palette.is_presented())
            .map(|palette| {
                palette.build_layout(
                    &mut self.layout.taffy,
                    &self.theme,
                    &mut self.layout.node_map,
                )
            });
        let app = self.root_widget.build_layout(
            &mut self.layout.taffy,
            &self.theme,
            &mut self.layout.node_map,
        );
        self.layout.root_node = Some(app);
        #[cfg(feature = "model")]
        let palette = palette_node
            .zip(self.actions.action_palette.as_deref())
            .map(|(node, palette)| (palette as &dyn tilo_ui_base::widget::Widget, node));
        #[cfg(not(feature = "model"))]
        let palette: Option<(&dyn tilo_ui_base::widget::Widget, taffy::NodeId)> = None;
        let roots: Vec<(&dyn tilo_ui_base::widget::Widget, taffy::NodeId)> =
            std::iter::once((self.root_widget.as_ref(), app))
                .chain(palette)
                .collect();
        // SAFETY: every disjoint presentation root belongs to this App.
        unsafe {
            self.bindings
                .rebuild_roots(&roots, &self.layout.taffy, &self.layout.node_map);
        }
        self.admit_layout_maps();
    }

    /// Ask the root widget whether the window may close now, checkpointing components first.
    #[cfg(feature = "native")]
    pub(super) fn admit_native_close_request(&mut self) -> bool {
        #[cfg(feature = "model")]
        {
            if matches!(
                crate::component_lifecycle::on_window_close_requested(self.root_widget.as_mut()),
                tilo_ui_base::widget::WindowCloseAdmission::Defer
            ) {
                return false;
            }
            let errors =
                crate::component_lifecycle::checkpoint_components(self.root_widget.as_mut());
            if !errors.is_empty() {
                for error in errors {
                    tracing::error!(%error, "could not checkpoint window on close");
                }
            }
        }
        true
    }
}
