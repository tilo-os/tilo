//! The tilolang tool: what `tilolang build`, `tilolang run` and `tilolang dev` do. Every other
//! command is the compiler's ([`tilolang::cli`]).

#[cfg(all(test, feature = "window"))]
mod action_routes;
pub mod cores;
pub mod describe;
pub mod dev;
pub mod examples;
pub mod fonts;
#[cfg(feature = "window")]
pub mod layout_check;
#[cfg(feature = "window")]
pub mod profile;
pub mod repl;
pub mod run;
mod session;

use std::path::PathBuf;

use tilo_app_package::pack::SigningIdentity;

pub use tilo_app_builder::tilolang_package as package;
pub use tilo_app_builder::tilolang_package::{identity_at, load_identity, package_dirs};
pub use tilolang_tilo::platform::{compile, compile_for, compile_where};

/// Run in a checkout, the tool compiles against the checkout's standard library, as it does
/// against the packages beside the one it builds: an edit of it takes effect without rebuilding
/// the tool. Elsewhere it compiles against the one it was built with.
///
/// # Errors
/// The checkout's standard library does not load.
pub fn load_checkout_stdlib() -> Result<(), String> {
    let tree = std::env::current_dir()
        .ok()
        .and_then(|dir| tilolang::stdlib::in_tree(&dir));
    match tree.map(|dir| tilolang::stdlib::load_from(&dir)) {
        Some(Err(error)) => Err(error),
        _ => Ok(()),
    }
}

/// The publisher identity a command signs with when it names no key file: this machine's
/// publisher key (`$TILO_PUBLISHER_KEY`, else the secret store), the one `tilolang keys` creates
/// and `tilolang publish` signs entries with, so a package and its registry entry name one
/// publisher. Only where there is no store, as on a build machine without a secret service, is it
/// the development key in [`state_dir`].
pub fn publisher_identity() -> Result<SigningIdentity, String> {
    use app_registry::publisher::key;
    match key::discover(&key::machine_store()).map_err(|error| format!("{error:#}"))? {
        Some(key) => Ok(SigningIdentity::from_seed(&key.to_bytes())),
        None => identity_at(&state_dir().join("publisher.json")),
    }
}

/// Where the tool keeps its state: the development key and the nested sessions' state.
#[must_use]
pub fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .unwrap_or_else(std::env::temp_dir)
        .join("tilolang")
}
