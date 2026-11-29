//! The capture studio (`apps/tl/captures`) as the session runs it: its package,
//! compiled from the sources this build ships ([`compile`]).
//!
//! The studio is the system's own: the session draws its view over the display
//! the person works on, over the `captures` reading, so every session has it
//! whether or not a person's app store holds the package. It runs this build's
//! copy, never a package a person installed or bound in its place.

use crate::tilolang::Compiled;

/// The capture studio's package id.
pub const CAPTURES_APP: &str = "so.tilo.captures";

/// The view that draws the studio over the session's `captures` reading.
pub const CAPTURES_VIEW: &str = "bar";

/// Every file of the studio's package, by the name the package knows it by.
const FILES: &[(&str, &str)] = &[(
    "app.tl",
    include_str!("../../../../apps/tl/captures/app.tl"),
)];

/// The package's ids lock.
const IDS: &str = include_str!("../../../../apps/tl/captures/app.ids");

/// The studio's translations, by locale, travelling in its module as an
/// installed app's do.
const CATALOGUES: [(&str, &str); 1] = [(
    "de-DE",
    include_str!("../../../../apps/tl/captures/locales/de-DE.ftl"),
)];

/// The studio's package, compiled over the session's and the platform's
/// descriptions. Compiled once per process.
///
/// # Errors
/// The package's diagnostics, rendered with their file names: every build of the
/// studio is checked against them, so this fails loudly in a test.
pub fn compile() -> Result<Compiled, String> {
    static COMPILED: std::sync::OnceLock<Result<Compiled, String>> = std::sync::OnceLock::new();
    COMPILED
        .get_or_init(|| crate::keyboard::shipped("apps/tl/captures", FILES, IDS, &CATALOGUES))
        .clone()
}

#[cfg(test)]
mod tests {
    /// The studio this build ships compiles over the platform it runs on: a
    /// session never comes up with nothing that could take a capture.
    #[test]
    fn the_shipped_capture_studio_compiles() {
        let compiled = super::compile().unwrap_or_else(|error| panic!("{error}"));
        assert!(
            compiled
                .meta
                .views
                .iter()
                .any(|view| view.name == super::CAPTURES_VIEW),
            "the studio's view is in the package"
        );
    }
}
