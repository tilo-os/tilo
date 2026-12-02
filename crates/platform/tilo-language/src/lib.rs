//! A catalogue's message and the one language a window reads among the ones it ships.
//!
//! The toolkit's catalogue (`tilo-i18n`) and the history's sentences (`tilo-history`) both format
//! a Fluent message out of a bundle and choose the language a window speaks from what it ships;
//! neither needs the other, and both sit above this platform layer.

use fluent::{FluentArgs, FluentBundle, FluentResource};
use unic_langid::LanguageIdentifier;

pub const SOURCE_LOCALE: &str = "en-US";

/// The language `locale` names: its BCP-47 tag as a `LanguageIdentifier`, the source language when
/// it names none (a POSIX `C`, a malformed tag).
#[must_use]
pub fn tag(locale: &str) -> LanguageIdentifier {
    tilo_paths::locale_tag(locale)
        .parse()
        .or_else(|_| SOURCE_LOCALE.parse())
        .unwrap_or_default()
}

/// The language a window speaks, chosen once from the person's preference and the languages
/// what it shows ships: the language they prefer when it ships it (`de-DE` for a `de-DE`
/// preference), the language of theirs it ships in another region (`de-DE` for `de-AT`), the
/// source language when it ships that, else the first language it ships. A window speaks one
/// language: an app that ships a translation leaves nothing in it in another. No preference (or
/// a malformed one) is the source language when it ships, the first one otherwise.
#[must_use]
pub fn window_language(preference: Option<&str>, shipped: &[&str]) -> String {
    if shipped.is_empty() {
        return preference.map_or_else(|| SOURCE_LOCALE.to_owned(), |p| tag(p).to_string());
    }
    if let Some(preference) = preference
        && let Some(position) = tilo_paths::matching(preference, shipped.iter().copied())
        && let Some(tag) = shipped.get(position)
    {
        return (*tag).to_owned();
    }
    shipped
        .iter()
        .find(|tag| tilo_paths::language_of(tag) == tilo_paths::language_of(SOURCE_LOCALE))
        .or_else(|| shipped.first())
        .map_or_else(|| SOURCE_LOCALE.to_owned(), |tag| (*tag).to_owned())
}

/// Format the message `key` of `bundle`, or the attribute it names (`message.attribute`:
/// Fluent keys hold no `.`), with whether it formatted without errors (a missing variable, an
/// unknown reference).
pub fn format_message<R: std::borrow::Borrow<FluentResource>>(
    bundle: &FluentBundle<R>,
    key: &str,
    args: Option<&FluentArgs<'_>>,
) -> Option<(String, bool)> {
    let pattern = if let Some(message) = bundle.get_message(key) {
        message.value()?
    } else {
        let (name, attribute) = key.rsplit_once('.')?;
        bundle.get_message(name)?.get_attribute(attribute)?.value()
    };
    let mut errors = Vec::new();
    let text = bundle
        .format_pattern(pattern, args, &mut errors)
        .into_owned();
    Some((text, errors.is_empty()))
}
