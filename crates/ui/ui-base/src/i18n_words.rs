//! The words the toolkit says about Tilo's model, which the catalogue crate below it does not
//! know: an edit an app declined, in the language the window reads.

use fluent::FluentArgs;
use tilo_actions::Declined;

use crate::i18n::{widget_text, widget_text_with};

/// What a window says about an edit an app declined ([`Declined`]) in the language this thread
/// reads, for a window that draws it itself.
#[must_use]
pub fn declined_text(reason: Declined) -> String {
    let (key, args) = reason.words(|bytes| {
        crate::format::Formats::current().sized(bytes, crate::format::Units::Mebibytes)
    });
    if args.is_empty() {
        return widget_text(&key);
    }
    let mut fluent = FluentArgs::new();
    for (name, value) in &args {
        fluent.set(name.as_str(), value.as_str());
    }
    widget_text_with(&key, Some(&fluent))
}
