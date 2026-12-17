//! The platform's phrases the standard library's frames say (`phrase("tilolang-empty")`), in
//! the person's language, without the toolkit: the app window's own catalogue and the toolkit's
//! locale catalogues — the words dates and clocks are written in — read through the platform's
//! toolkit-free Fluent catalogue (`tilo_history::Catalogue`).

use std::cell::{Cell, RefCell};

use tilo_history::{Catalogue, FluentArgs, Messages as _};

const SOURCE: (&str, &str) = (
    "en-US",
    include_str!("../../../sdk/tilo-app-window/locales/en-US.ftl"),
);
const TRANSLATIONS: &[(&str, &str)] = &[(
    "de-DE",
    include_str!("../../../sdk/tilo-app-window/locales/de-DE.ftl"),
)];

/// The words the toolkit writes dates, clocks and numbers with (`tilo_ui_base::format`), which a host
/// without the toolkit says too: the same catalogues the toolkit reads, so a date reads the same
/// in a window and in what its host wrote beside it.
const TOOLKIT: (&str, &str) = (
    "en-US",
    include_str!("../../../platform/tilo-i18n/locales/en-US.ftl"),
);
const TOOLKIT_TRANSLATIONS: &[(&str, &str)] = &[(
    "de-DE",
    include_str!("../../../platform/tilo-i18n/locales/de-DE.ftl"),
)];

/// `translations`' phrases of `wanted`, in its own language when there are any, else `source`.
fn choose_in(
    translations: &'static [(&'static str, &'static str)],
    wanted: &str,
    source: &'static (&'static str, &'static str),
) -> &'static (&'static str, &'static str) {
    tilo_paths::matching(wanted, translations.iter().map(|(tag, _)| *tag))
        .and_then(|position| translations.get(position))
        .unwrap_or(source)
}

/// The phrases of one language.
pub struct Phrases {
    /// The language the phrases were asked for, normalized (`de-DE`): the person's, as their
    /// session named it, else the one this process runs in. A window takes it as the language the
    /// person prefers (`de`), whatever language the window itself reads in.
    preference: RefCell<String>,
    /// The language the phrases are in (`de-DE`): the window's, chosen among the languages the
    /// package it shows ships. It is not the language of the host's own catalogue, which need not
    /// have a translation in it: an app written in a language the host's chrome has none of still
    /// reads its own words in it.
    locale: RefCell<String>,
    /// The languages the window's package ships, which its language is chosen among: `None` for
    /// phrases of no window, which speak the language they were asked for.
    shipped: Option<Vec<String>>,
    /// Every package's catalogues taken in ([`Self::add_package`]): what the catalogue is built
    /// from again when the person chooses another language ([`Self::speak`]).
    packages: RefCell<Vec<Vec<(String, String)>>>,
    catalogue: RefCell<Catalogue>,
    /// Moves whenever the active window language or package catalogues change, so published
    /// action labels and nouns are rebuilt in the new words.
    revision: Cell<u64>,
}

/// The host's own words and the toolkit's, in `wanted` or in the closest language the catalogues
/// have (the same language, else the source's).
fn chrome(wanted: &str) -> Catalogue {
    let mut sources = Vec::new();
    // The host's own words, and the toolkit's beside them: a key both hold reads as the host's.
    // Each falls back to its source language on its own, so a language the host's chrome has no
    // translation for still reads its source rather than nothing at all.
    for (translations, source) in [(TRANSLATIONS, &SOURCE), (TOOLKIT_TRANSLATIONS, &TOOLKIT)] {
        let chosen = choose_in(translations, wanted, source);
        sources.push(chosen.1);
        if chosen.0 != source.0 {
            sources.push(source.1);
        }
    }
    Catalogue::new(wanted, &sources)
}

impl Phrases {
    /// The phrases of `locale` (`de-DE`, `de_DE.UTF-8`): the host's own words and the toolkit's,
    /// in that language or in the closest the catalogues have (the same language, else the
    /// source's), and every package's words added later ([`Self::add_package`]) in it. A phrase a
    /// translation lacks reads in the source language.
    #[must_use]
    pub fn new(locale: &str) -> Self {
        let wanted = tilo_paths::locale_tag(locale);
        Self {
            catalogue: RefCell::new(chrome(&wanted)),
            preference: RefCell::new(wanted.clone()),
            locale: RefCell::new(wanted),
            shipped: None,
            packages: RefCell::default(),
            revision: Cell::new(0),
        }
    }

    /// The phrases of the window of a package that ships `shipped`, the languages of its
    /// catalogues, in the language the window speaks: `language`, the person's as their session
    /// named it, when the package ships it, the package's source language otherwise
    /// ([`tilo_history::window_language`]); where the session named none, the language this
    /// process runs in. The frames' words, the app's own and the history's sentences all read in
    /// it, so the window reads in one language throughout. What the person types dates and times
    /// in stays their own language, whatever language the window reads in ([`Self::language`]).
    #[must_use]
    pub fn for_window(&self, language: Option<&str>, shipped: &[&str]) -> Self {
        let preference = self.preference.borrow().clone();
        let window = Self {
            shipped: Some(shipped.iter().map(|&locale| locale.to_owned()).collect()),
            ..Self::new(&preference)
        };
        if let Some(language) = language {
            window.speak(language);
        } else {
            window.speak(&preference);
        }
        window
    }

    /// Speak `language` (`de-DE`), the person's as they chose it now: a window's phrases read in
    /// it where its package ships it, as [`Self::for_window`] chooses, with every package's words
    /// taken in so far. An empty `language` names none and changes nothing. Whether the words
    /// read in another language now.
    pub fn speak(&self, language: &str) -> bool {
        let language = language.trim();
        if language.is_empty() {
            return false;
        }
        let preference = tilo_paths::locale_tag(language);
        let locale = match &self.shipped {
            Some(shipped) => {
                let shipped: Vec<&str> = shipped.iter().map(String::as_str).collect();
                tilo_history::window_language(Some(&preference), &shipped)
            }
            None => preference.clone(),
        };
        *self.preference.borrow_mut() = preference;
        if *self.locale.borrow() == locale {
            return false;
        }
        *self.catalogue.borrow_mut() = chrome(&locale);
        *self.locale.borrow_mut() = locale;
        for catalogues in self.packages.borrow().iter() {
            self.take_in(catalogues);
        }
        self.revision.set(self.revision.get().wrapping_add(1));
        true
    }

    /// Monotonic revision of these phrases: advances when the active display locale changes
    /// ([`Self::speak`]) or package catalogues are added ([`Self::add_package`]).
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision.get()
    }

    /// The language the phrases are in (`en-US`).
    #[must_use]
    pub fn locale(&self) -> String {
        self.locale.borrow().clone()
    }

    /// The language the person prefers (`de` for `de-DE`), the one they type dates and times
    /// in, whatever language the window's phrases are in.
    #[must_use]
    pub fn language(&self) -> String {
        let language = tilo_paths::language_of(&self.preference.borrow());
        if language.is_empty() {
            "en".to_owned()
        } else {
            language
        }
    }

    /// The phrases of the language the process's environment names.
    #[must_use]
    pub fn from_env() -> Self {
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
            .unwrap_or_else(|| SOURCE.0.to_owned());
        Self::new(&locale)
    }

    /// The phrase `id` with `args`; the id itself when there is no such phrase.
    #[must_use]
    pub fn say(&self, id: &str, args: &[(String, String)]) -> String {
        let mut fluent = FluentArgs::new();
        for (name, value) in args {
            // A number stays a number, so a plural rule selects by it (`[one]` for 1).
            match value.parse::<f64>() {
                Ok(number) => fluent.set(name.as_str(), number),
                Err(_) => fluent.set(name.as_str(), value.as_str()),
            }
        }
        self.catalogue
            .borrow()
            .format(id, &fluent)
            .unwrap_or_else(|| id.to_owned())
    }

    /// Takes in a package's catalogues, `(locale, Fluent text)` (i18n.md): the source language's,
    /// then the one in these phrases' language over it, so a translation wins and a message it
    /// lacks reads in the source language. A later build's words replace its earlier build's.
    pub fn add_package(&self, catalogues: &[(String, String)]) {
        self.take_in(catalogues);
        self.packages.borrow_mut().push(catalogues.to_vec());
        if !catalogues.is_empty() {
            self.revision.set(self.revision.get().wrapping_add(1));
        }
    }

    fn take_in(&self, catalogues: &[(String, String)]) {
        let locale = self.locale.borrow();
        let mut catalogue = self.catalogue.borrow_mut();
        let translation =
            tilo_paths::matching(&locale, catalogues.iter().map(|(tag, _)| tag.as_str()))
                .and_then(|position| catalogues.get(position));
        if let Some((_, text)) = catalogues.iter().find(|(locale, _)| locale == SOURCE.0) {
            catalogue.add(text);
        }
        if let Some((_, text)) = translation {
            catalogue.add(text);
        }
    }
}

/// The window's catalogues as history reads an app's words for a step: an action's `did` with the
/// step's arguments.
impl tilo_history::Messages for Phrases {
    fn format(&self, key: &str, args: &FluentArgs<'_>) -> Option<String> {
        self.catalogue.borrow().format(key, args)
    }

    fn has(&self, key: &str) -> bool {
        self.catalogue.borrow().has(key)
    }
}

impl tilo_formats::Words for Phrases {
    fn word(&self, key: &str, args: &[(&str, tilo_formats::Word)]) -> String {
        let mut fluent = FluentArgs::new();
        for (name, value) in args {
            match value {
                // Keep numbers numeric for plural selection and text verbatim so zero-padded
                // calendar fields (`"05"`, `"06"`) are not turned into unpadded numbers.
                tilo_formats::Word::Number(n) => fluent.set(*name, *n),
                tilo_formats::Word::Text(text) => fluent.set(*name, text.as_str()),
            }
        }
        self.catalogue
            .borrow()
            .format(key, &fluent)
            .unwrap_or_else(|| key.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn phrases_read_in_the_language_of_the_person_the_session_and_the_package;

        phase a_packages_words_read_in_the_persons_language;
        // A package's words read in the person's language (i18n.md): its translation where it has
        // one, its source language where it lacks one, a type's noun by count.
        {
            let catalogues = [
                (
                    "en-US".to_owned(),
                    "d-new = New note\nd-pin = Pin\nd-note = Note\n    .noun = { $count ->\n        [one] note\n       *[other] notes\n    }\n".to_owned(),
                ),
                (
                    "de-DE".to_owned(),
                    "d-new = Neue Notiz\nd-note = Notiz\n    .noun = { $count ->\n        [one] Notiz\n       *[other] Notizen\n    }\n".to_owned(),
                ),
            ];
            let count = |n: &str| vec![("count".to_owned(), n.to_owned())];
            let german = Phrases::new("de_DE.UTF-8");
            german.add_package(&catalogues);
            assert_eq!(german.say("d-new", &[]), "Neue Notiz");
            assert_eq!(
                german.say("d-pin", &[]),
                "Pin",
                "a word the translation lacks is the source's"
            );
            assert_eq!(german.say("d-note.noun", &count("1")), "Notiz");
            assert_eq!(german.say("d-note.noun", &count("2")), "Notizen");
            let english = Phrases::new("en-US");
            english.add_package(&catalogues);
            assert_eq!(english.say("d-new", &[]), "New note");
            assert_eq!(english.say("d-note.noun", &count("2")), "notes");
            assert_eq!(
                english.say("d-gone", &[]),
                "d-gone",
                "no catalogue: the key, as a phrase is"
            );
            // A later build of the package: what it says replaces what the earlier build said.
            german.add_package(&[
                ("en-US".to_owned(), "d-new = Add a note\nd-pin = Pin it\n".to_owned()),
                ("de-DE".to_owned(), "d-new = Notiz anlegen\n".to_owned()),
            ]);
            assert_eq!(german.say("d-new", &[]), "Notiz anlegen");
            assert_eq!(german.say("d-pin", &[]), "Pin it");
        }

        phase a_windows_phrases_are_in_the_language_its_package_ships;
        // A window speaks the language its package ships: an English-only app reads English even
        // where the person's own language is German.
        {
            let german_host = Phrases::new("de_DE.UTF-8");
            assert_ne!(
                german_host.say("tilolang-empty", &[]),
                "Nothing here yet",
                "the host's own language is German"
            );
            let english_only = german_host.for_window(None, &["en-US"]);
            assert_eq!(english_only.locale(), "en-US");
            assert_eq!(english_only.say("tilolang-empty", &[]), "Nothing here yet");
            let both = german_host.for_window(None, &["en-US", "de-DE"]);
            assert_eq!(both.locale(), "de-DE", "the person's, when it ships it");
        }

        phase a_windows_language_is_the_one_the_session_names;
        // The window reads in the language the person's session names, whatever language this host's
        // own process runs in: the host that draws a German window may well have started in the
        // source language, and the app's words still come from its German catalogue.
        {
            let english_host = Phrases::new("en-US");
            let german = english_host.for_window(Some("de-DE"), &["en-US", "de-DE"]);
            assert_eq!(german.locale(), "de-DE");
            german.add_package(&[("de-DE".to_owned(), "d-clean = Morgenroutine\n".to_owned())]);
            assert_eq!(german.say("d-clean", &[]), "Morgenroutine");
            assert_ne!(
                german.say("tilolang-empty", &[]),
                "Nothing here yet",
                "the frames' words follow the window too"
            );
            // A window whose package ships no German still reads the German the person types their
            // dates in: the language they prefer is theirs, whatever the window speaks.
            let english_only = english_host.for_window(Some("de-DE"), &["en-US"]);
            assert_eq!(english_only.locale(), "en-US");
            assert_eq!(english_only.language(), "de");
            // A language the host's own catalogue has no translation for is the app's to speak: the
            // window's language is the one chosen, never the host chrome's nearest one.
            let portuguese = english_host.for_window(Some("pt-BR"), &["en-US", "pt-BR"]);
            assert_eq!(portuguese.locale(), "pt-BR");
            portuguese.add_package(&[("pt-BR".to_owned(), "d-clean = Limpeza matinal\n".to_owned())]);
            assert_eq!(portuguese.say("d-clean", &[]), "Limpeza matinal");
        }

        phase the_standard_librarys_phrases_read_in_the_persons_language;
        {
            let english = Phrases::new("en-US");
            for id in [
                "tilolang-all",
                "tilolang-empty",
                "tilolang-empty-kind",
                "tilolang-none-selected",
                "tilolang-sort",
                "tilolang-done",
                "tilolang-no-date",
                "tilolang-all-done",
                "tilolang-all-caught-up",
                "tilolang-add",
            ] {
                let kind = [("kind".to_owned(), "notes".to_owned())];
                assert_ne!(english.say(id, &kind), id, "{id} has a phrase");
            }
            let german = Phrases::new("de_DE.UTF-8");
            assert_ne!(
                german.say("tilolang-empty", &[]),
                english.say("tilolang-empty", &[]),
                "German has its own"
            );
            assert_eq!(
                german.say(
                    "tilolang-empty-kind",
                    &[("kind".to_owned(), "Notizen".to_owned())]
                ),
                "Noch keine Notizen",
                "a list that finds nothing reads in the person's language"
            );
            assert_eq!(english.say("no-such-phrase", &[]), "no-such-phrase");
        }

        phase the_toolkits_time_words_read_in_the_persons_language;
        // `std.ago` says how long ago something was in the toolkit's words, which are the
        // toolkit's catalogue beside the host's: a German window reads them German, a count of
        // one takes its singular, and the buckets are the ones a `ui.Time` draws.
        {
            let german = Phrases::new("de_DE.UTF-8");
            let count = |n: i64| [("count".to_owned(), n.to_string())];
            assert_eq!(german.say("relative-ago-just-now", &[]), "gerade eben");
            assert_eq!(german.say("relative-ago-minutes", &count(2)), "vor 2 Min.");
            assert_eq!(
                german.say("relative-ago-days", &count(1)),
                "vor 1 Tag",
                "a count of one has its own phrasing"
            );
            assert_eq!(german.say("relative-ago-years", &count(3)), "vor 3 Jahren");
            let english = Phrases::new("en-US");
            assert_eq!(tilo_formats::ago(180, &english), "3 min ago");
            assert_eq!(tilo_formats::ago(180, &german), "vor 3 Min.");
            assert_eq!(tilo_formats::ago(90_000, &german), "gestern");
        }

        phase formatted_dates_preserve_zero_padded_fields_like_the_toolkit;
        // `format-date-language` in German writes `{ $day2 }.{ $month2 }.{ $year }`: zero-padded
        // text arguments (`"05"`, `"06"`) must stay text rather than being re-parsed as numbers
        // (which stripped their leading zeros into `5.6.2026`, disagreeing with the toolkit).
        {
            let german = Phrases::new("de-DE");
            let formats = tilo_formats::RegionFormats {
                date: tilo_formats::DateStyle::Language,
                ..tilo_formats::RegionFormats::default()
            };
            let day = jiff::civil::Date::new(2026, 6, 5).expect("valid date");
            assert_eq!(
                tilo_formats::date(formats, day, &german),
                "05.06.2026",
                "German language date keeps zero-padded day and month"
            );
        }
    }
}
