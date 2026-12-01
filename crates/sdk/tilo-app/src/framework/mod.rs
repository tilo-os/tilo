//! The window of an app whose instance keeps its own state.
//!
//! A tl window and the Phone mount the view of their app's instance directly
//! ([`mount::launch_root`]): an app id, title, icon and behaviour, the capture scenarios it stages,
//! and the widget it shows, with no workspace record of its own. What the window still has — its
//! identity, its one save status, the items a search hit or an agent opens, and the presentation
//! an agent reads or asks for — is the mount's ([`mount`], `ui_app::mount`).
//!
//! Profiles: a private window and `--data-dir` open on a profile of their own, keeping their files
//! there.

#[cfg(not(target_arch = "wasm32"))]
pub mod dev_reload;
mod emoji;
pub mod mount;
mod people;
mod profile;
mod settings;
// The harnesses that stand in for a device run where the native presentation does.
// The test drives open native windows, which the browser has not got.
#[cfg(not(target_arch = "wasm32"))]
pub mod testing;
#[cfg(not(target_arch = "wasm32"))]
pub use ui_app::harness_device;

pub use mount::{failed, launch_root, prepare as prepare_mount};
pub use ui_app::{settings_device::read_settings_on, settings_device::settings_device};
