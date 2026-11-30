//! Compile fixture for the Rust starter `tilolang new --rust-framework` writes.
//!
//! The starter's own sources are included unchanged, under the id and title a generated app
//! gives them, and the generated tests are compiled and run here: they prove the starter builds,
//! publishes its action, and that an edit through it is one step in history and undo.

extern crate self as generated_app;

pub mod locales {
    const EN_US: &str = include_str!("../../../crates/lang/tilo-app-builder/templates/starter.ftl");

    /// The starter's catalog, as `src/locales.rs` builds it.
    pub static CATALOG: ui::i18n::EmbeddedCatalog =
        ui::i18n::EmbeddedCatalog::new("en-US", &[("en-US", EN_US)]).with_system_locale();
}

/// The application id and title the fixture runs the starter under.
pub const APP_ID: &str = "so.tilo.template-smoke";
pub const APP_TITLE: &str = "Template smoke";

include!("../../../crates/lang/tilo-app-builder/templates/starter.rs");

#[cfg(test)]
mod starter_tests {
    include!("../../../crates/lang/tilo-app-builder/templates/tests/starter.rs");
}

#[cfg(test)]
mod native_tests {
    include!("../../../crates/lang/tilo-app-builder/templates/tests/native.rs");
}
