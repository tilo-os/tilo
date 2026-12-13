impl App {
    /// Kept for callers that poll for component swaps; mounted windows swap views inside their
    /// instance rather than replacing an `AppComponent`.
    pub fn swap_requested_component(&mut self) -> bool {
        false
    }

    #[cfg(feature = "model")]
    #[cfg(any(test, feature = "test-support"))]
    pub fn collaboration_manager(&self) -> &CollaborationManager {
        &self.collaboration.manager
    }

    #[cfg(feature = "model")]
    #[cfg(feature = "native")]
    fn autosave_tick(&self) -> Result<(), String> {
        Ok(())
    }

    /// Save what the window holds as it goes, suspends or gives its place.
    #[cfg(feature = "native")]
    fn autosave_flush(&mut self) {
        #[cfg(feature = "model")]
        for error in crate::component_lifecycle::checkpoint_components(self.root_widget.as_mut()) {
            tracing::error!(%error, "could not save the window's state");
        }
    }
}
