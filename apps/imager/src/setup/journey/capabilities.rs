//! Admission for the guided prepared-installation pipeline, not raw image writes.

#[derive(Clone)]
pub(super) struct GuidedCapabilities {
    pub(super) prepared_installation: bool,
    /// Early migration uses the host's CLI. Standalone media creation needs no CLI.
    pub(super) login_program: Option<std::path::PathBuf>,
}

impl GuidedCapabilities {
    pub(super) fn native() -> Self {
        // Raw Imager has macOS/Windows writers. The guided identity/source
        // bundle producers and all three installation handoffs are Linux-only.
        Self {
            prepared_installation: cfg!(target_os = "linux"),
            // Match the host command search without running a shell or looking in
            // the working directory. Use this same path when submitting a code.
            login_program: tilo_process::tools::ToolDirs::of(
                std::env::var_os("PATH").as_deref(),
                None,
                None,
            )
            .find("tilo"),
        }
    }

    #[cfg(test)]
    pub(super) fn guided() -> Self {
        Self {
            prepared_installation: true,
            login_program: Some("fixture-tilo".into()),
        }
    }
}
