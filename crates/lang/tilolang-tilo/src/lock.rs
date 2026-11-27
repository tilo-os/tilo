//! The lock screen (`apps/tl/lock`) as the session runs it: its package, compiled from the
//! sources this build ships ([`compile`]). The lock screen is trusted: the session draws it over
//! every display while the session is locked, over its `lock` reading, so it always runs this
//! build's copy and never a package a person installed or bound in its place.

use crate::tilolang::Compiled;

/// The lock screen's package id.
pub const LOCK_APP: &str = "so.tilo.lock";

/// The view that draws the lock screen over the session's `lock` reading.
pub const LOCK_VIEW: &str = "lock";

/// Every file of the lock screen's package the session runs, by the name the package knows it
/// by: its scenarios stay with its shots and tests.
const FILES: &[(&str, &str)] = &[("app.tl", include_str!("../../../../apps/tl/lock/app.tl"))];

/// The package's ids lock.
const IDS: &str = include_str!("../../../../apps/tl/lock/app.ids");

/// The lock screen's translations, by locale, travelling in its module as an installed app's do.
const CATALOGUES: [(&str, &str); 1] = [(
    "de-DE",
    include_str!("../../../../apps/tl/lock/locales/de-DE.ftl"),
)];

/// The lock screen's package, compiled over the platform's descriptions. Compiled once per
/// process.
///
/// # Errors
/// The package's diagnostics, rendered with their file names: every build of the lock screen is
/// checked against them, so this fails loudly in a test.
pub fn compile() -> Result<Compiled, String> {
    static COMPILED: std::sync::OnceLock<Result<Compiled, String>> = std::sync::OnceLock::new();
    COMPILED
        .get_or_init(|| crate::keyboard::shipped("apps/tl/lock", FILES, IDS, &CATALOGUES))
        .clone()
}

#[cfg(test)]
mod tests {
    /// The lock screen this build ships compiles over the platform it runs on: a session never
    /// locks with nothing that could unlock it.
    #[test]
    fn the_shipped_lock_screen_compiles() {
        let compiled = super::compile().unwrap_or_else(|error| panic!("{error}"));
        assert!(
            compiled
                .meta
                .views
                .iter()
                .any(|view| view.name == super::LOCK_VIEW),
            "the lock view is in the package"
        );
    }
}
