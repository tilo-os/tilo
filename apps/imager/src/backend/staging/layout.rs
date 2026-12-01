//! Where a staged plan's machine finds what the live installer staged there.
//!
//! These are paths of the machine being installed, not of the host that stages them, so they
//! live beside the staging protocol rather than in the installer app's own layout.

/// Where a staged plan's machine finds the single-use ticket it logs in with in the live
/// installer's own filesystem, owner-only: the path the installer's `tilo login` reads.
pub const STAGED_TOKEN_PATH: &str = "/etc/tilo/ticket";
/// Where a staged plan's machine finds the prebuilt layers a development install applies before
/// its first boot, owner-only.
pub const STAGED_DEVELOPMENT_LAYERS_DIR: &str = "/etc/tilo/development-layers";
/// Where a development live medium finds the layers it applies to its own root before the
/// installer starts, owner-only. A medium is a Tilo machine too: a program the installer runs
/// from it (the daemon, the CLI, the sign-in and the install helpers) reaches it as a layer the
/// same way the installed system takes its own, without rebuilding the sealed medium.
pub const STAGED_MEDIUM_LAYERS_DIR: &str = "/etc/tilo/medium-layers";
