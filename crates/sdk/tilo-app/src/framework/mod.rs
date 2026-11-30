//! The window root every app runs in: a record kept in the app's workspace,
//! a view over it, and the window around that view.
//!
//! A tilolang app's window is a [`ResourceApp`] over its workspace's record:
//! the view hosts the window its instance draws ([`ResourceSurface`]) and the
//! root gives it the content ground, the unreadable-document state, the
//! window's save status ([`Saves`]), launches and in-place reloads.
//!
//! * **Run mode.** A view is built for a window someone uses, a past version
//!   in History, or a screenshot ([`RunMode`], from [`ResourceEnv::mode`]).
//!   Only a live view starts work that reaches outside the process.
//! * **Opening before the record** — a window whose first frame does not
//!   need the record ([`ResourceApp::OPENS_BEFORE_RESOURCE`]) shows
//!   [`ResourceApp::opening`] at once and hands what the person did in it to
//!   the view once the record is read ([`Opened`]).
//! * **Screenshot scenarios** (`--shots --scenario NAME`) stage the surface
//!   ([`ResourceSurface::stage`]) and drive [`ResourceApp::scenario_input`]
//!   through the window's event path; [`stage`] runs one on any harness.
//! * **Profiles** — a private window and `--data-dir` open on a profile of
//!   their own, keeping settings, files and records there.

mod app;
#[cfg(not(target_arch = "wasm32"))]
pub mod dev_reload;
mod emoji;
mod env;
mod launch;
mod live;
mod opening;
mod people;
mod preview;
mod profile;
mod root;
mod save_notice;
mod saves;
mod scenario;
mod settings;
mod stage;
// The harnesses that stand in for a device run where the native presentation does.
#[cfg(not(target_arch = "wasm32"))]
pub use ui_app::harness_device;
mod surface;
// The test drives open native windows, which the browser has not got.
#[cfg(not(target_arch = "wasm32"))]
pub mod testing;
mod view;

pub use app::launch_spec;
pub use app::{AppName, OpeningCx, OpeningView, ResourceApp, definition, run_helper};
#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
pub use app::{definition_launch_spec, run};
pub use env::ResourceEnv;
pub use launch::{Command, Helper, LaunchInput, OpenHere};
pub use live::Live;
pub use opening::Opened;
pub use people::{Actor, People};
pub use saves::Saves;
pub use scenario::RunMode;
pub use settings::Setting;
pub use stage::stage;
pub use surface::{ResourceSelection, ResourceSurface};
pub use ui_app::{settings_device::read_settings_on, settings_device::settings_device};
pub use view::ViewCx;
