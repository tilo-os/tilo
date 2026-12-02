use fluent::{FluentArgs, FluentBundle, FluentResource, FluentValue};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use thiserror::Error;
use unic_langid::LanguageIdentifier;

static REGION_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Changes whenever the person's region formats change (bumped by `tilo_ui_base::format::region`).
#[must_use]
pub fn region_revision() -> u64 {
    REGION_REVISION.load(std::sync::atomic::Ordering::Acquire)
}

/// Record that the person's region formats changed so retained text re-renders.
pub fn bump_region_revision() {
    REGION_REVISION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// An owned value to interpolate into a localized message.
#[derive(Clone, Debug, PartialEq)]
pub enum ArgValue {
    Number(f64),
    Text(String),
}

impl ArgValue {
    fn to_fluent(&self) -> FluentValue<'_> {
        match self {
            ArgValue::Number(n) => FluentValue::from(*n),
            ArgValue::Text(s) => FluentValue::from(s.as_str()),
        }
    }
}

impl From<&str> for ArgValue {
    fn from(s: &str) -> Self {
        ArgValue::Text(s.to_string())
    }
}
impl From<String> for ArgValue {
    fn from(s: String) -> Self {
        ArgValue::Text(s)
    }
}
impl From<&String> for ArgValue {
    fn from(s: &String) -> Self {
        ArgValue::Text(s.clone())
    }
}
impl From<std::borrow::Cow<'_, str>> for ArgValue {
    fn from(s: std::borrow::Cow<'_, str>) -> Self {
        ArgValue::Text(s.into_owned())
    }
}

#[cfg(feature = "model")]
impl From<&tilo_resource::label::Argument> for ArgValue {
    fn from(argument: &tilo_resource::label::Argument) -> Self {
        match argument {
            tilo_resource::label::Argument::Text(text) => ArgValue::Text(text.clone()),
            tilo_resource::label::Argument::Number(number) => ArgValue::Number(*number),
        }
    }
}

/// The Fluent message a label, placeholder or button shows: looked up in the active locale when drawn,
/// shown verbatim when no catalog has it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LabelKey(std::borrow::Cow<'static, str>);

impl LabelKey {
    /// The message `key`.
    #[must_use]
    pub const fn new(key: &'static str) -> Self {
        Self(std::borrow::Cow::Borrowed(key))
    }

    /// The message id.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for LabelKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for LabelKey {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<&LabelKey> for LabelKey {
    fn from(key: &LabelKey) -> Self {
        key.clone()
    }
}

impl From<&str> for LabelKey {
    fn from(key: &str) -> Self {
        Self(std::borrow::Cow::Owned(key.to_owned()))
    }
}

impl From<String> for LabelKey {
    fn from(key: String) -> Self {
        Self(std::borrow::Cow::Owned(key))
    }
}

impl From<&String> for LabelKey {
    fn from(key: &String) -> Self {
        Self(std::borrow::Cow::Owned(key.clone()))
    }
}

impl From<LabelKey> for String {
    fn from(key: LabelKey) -> Self {
        key.0.into_owned()
    }
}

macro_rules! arg_from_number_lossless {
    ($($t:ty),*) => {$(
        impl From<$t> for ArgValue {
            fn from(n: $t) -> Self { ArgValue::Number(f64::from(n)) }
        }
    )*};
}
arg_from_number_lossless!(i8, i16, i32, u8, u16, u32, f32);

/// Narrowing conversions into `f64`, for display/interpolation only: a fluent message shows a
/// *formatted* number, not an exact one, so losing precision above 2^52 — a magnitude no UI counter or
/// index realistically reaches — is a deliberate, harmless approximation.
macro_rules! arg_from_number_lossy {
    ($($t:ty),*) => {$(
        impl From<$t> for ArgValue {
            #[allow(
                clippy::cast_precision_loss,
                reason = "display-only formatting; precision above 2^52 is never meaningful in a UI string"
            )]
            fn from(n: $t) -> Self { ArgValue::Number(n as f64) }
        }
    )*};
}
arg_from_number_lossy!(i64, isize, u64, usize);

impl From<f64> for ArgValue {
    fn from(n: f64) -> Self {
        ArgValue::Number(n)
    }
}

/// A bundle of catalogues whose parsed resources are shared with every thread that loaded the same text
/// ([`shared_resource`]).
type Bundle = FluentBundle<Arc<FluentResource>>;

pub struct I18nManager {
    /// Every catalogue added on this thread, by locale, the locales in the order they were first added.
    catalogs: Vec<(LanguageIdentifier, Vec<CatalogText>)>,
    /// The parsed catalogues of the active language and the source locale.
    pub bundles: HashMap<LanguageIdentifier, LoadedBundle>,
    /// The languages a window catalogue added on this thread is in: the languages this window speaks
    /// (see [`Self::speaking_locale`]).
    spoken: Vec<LanguageIdentifier>,
    source_locale: LanguageIdentifier,
    /// The source catalogue rebuilt under the active locale, keyed by the revision, source count and
    /// locale it was built for.
    localized_source: std::cell::RefCell<Option<LocalizedSource>>,
    id: u64,
    pub current_locale: LanguageIdentifier,
    revision: u64,
}

/// Where one catalogue's Fluent text comes from. Text is parsed only while its language is shown, so a
/// catalogue in a language nobody using the shell reads costs its embedded bytes and nothing else.
#[derive(Clone)]
enum CatalogText {
    Embedded(&'static str),
    Pack(LanguagePack, &'static str),
    Parsed(Arc<FluentResource>),
}

impl CatalogText {
    fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Embedded(a), Self::Embedded(b)) => std::ptr::eq(*a, *b) || a == b,
            (Self::Pack(a, la), Self::Pack(b, lb)) => a.id == b.id && la == lb,
            (Self::Parsed(a), Self::Parsed(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn is_widget_label(&self) -> bool {
        matches!(self, Self::Embedded(text) if WIDGET_CATALOG
            .catalogs
            .iter()
            .any(|(_, source)| std::ptr::eq(*text, *source)))
    }

    /// The parsed resource: `None` for text that does not parse (a translator's typo degrades to "not
    /// loaded") or a pack no longer installed.
    fn resource(&self) -> Option<Arc<FluentResource>> {
        match self {
            Self::Embedded(text) => shared_resource(std::borrow::Cow::Borrowed(text)).ok(),
            Self::Pack(pack, locale) => {
                shared_resource(std::borrow::Cow::Owned(pack.read(locale)?)).ok()
            }
            Self::Parsed(resource) => Some(Arc::clone(resource)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Window,
    /// Words every window shows: they ride along in its language and never choose it.
    Shared,
}

pub struct LoadedBundle {
    bundle: Bundle,
    /// The resources added to `bundle`, in order.
    pub resources: Vec<Arc<FluentResource>>,
    read: usize,
}

impl LoadedBundle {
    fn new(locale: &LanguageIdentifier) -> Self {
        Self {
            bundle: new_bundle(locale),
            resources: Vec::new(),
            read: 0,
        }
    }
}

/// Add `locale`'s catalogues to `bundles`, the ones it has not read yet: what a window that
/// speaks `locale` resolves in ([`I18nManager::parse_shown`], [`I18nManager::parse_language`]).
fn parse_catalogues(
    bundles: &mut HashMap<LanguageIdentifier, LoadedBundle>,
    locale: &LanguageIdentifier,
    texts: &[CatalogText],
) {
    let loaded = bundles
        .entry(locale.clone())
        .or_insert_with(|| LoadedBundle::new(locale));
    for text in texts.iter().skip(loaded.read) {
        if let Some(resource) = text.resource() {
            let _ = loaded.bundle.add_resource(Arc::clone(&resource));
            loaded.resources.push(resource);
        }
    }
    loaded.read = texts.len();
}

/// Every parsed catalogue in the process, by a hash of its text.
static PARSED: std::sync::Mutex<Vec<(u64, std::sync::Weak<FluentResource>)>> =
    std::sync::Mutex::new(Vec::new());

fn shared_resource(text: std::borrow::Cow<'_, str>) -> Result<Arc<FluentResource>, String> {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    let hash = hasher.finish();
    let resource = {
        let mut parsed = PARSED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        parsed.retain(|(_, resource)| resource.strong_count() > 0);
        if let Some(resource) = parsed
            .iter()
            .filter(|(held, _)| *held == hash)
            .filter_map(|(_, resource)| resource.upgrade())
            .find(|resource| resource.source() == text.as_ref())
        {
            return Ok(resource);
        }
        let resource = FluentResource::try_new(text.into_owned())
            .map_err(|(_, errors)| format!("{errors:?}"))?;
        let resource = Arc::new(resource);
        parsed.push((hash, Arc::downgrade(&resource)));
        resource
    };
    Ok(resource)
}

/// Layout-stress translation mode used by screenshots and acceptance tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PseudoLocale {
    #[default]
    Off,
    Expanded,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum I18nError {
    #[error("invalid locale {0:?}")]
    InvalidLocale(String),
    #[error("locale {0:?} occurs more than once in the catalog")]
    DuplicateLocale(String),
    #[error("the source locale {0:?} has no catalog")]
    MissingSource(String),
    #[error("invalid Fluent resource for {locale:?}: {details}")]
    InvalidResource { locale: String, details: String },
}

thread_local! {
    pub static MANAGER: std::cell::RefCell<Option<I18nManager>> = const { std::cell::RefCell::new(None) };
    /// Explicit person locale installed on this thread ([`set_person_locale`]), kept separate from
    /// the window's display locale (`I18nManager::current_locale`). `None` falls back directly to
    /// [`preferred_language`] from Settings / the system locale.
    pub static PERSON_LOCALE: std::cell::RefCell<Option<LanguageIdentifier>> =
        const { std::cell::RefCell::new(None) };
    pub static PSEUDO_LOCALE: Cell<PseudoLocale> = const { Cell::new(PseudoLocale::Off) };
    pub static PSEUDO_REVISION: Cell<u64> = const { Cell::new(0) };
    /// Whether this thread reads an answer's words in its caller's language ([`reading`]).
    static READING_ANSWER: Cell<bool> = const { Cell::new(false) };
    /// Messages resolved without variables, under the manager and revision they were resolved at
    /// ([`I18nManager::lookup`]).
    static PLAIN_LOOKUPS: std::cell::RefCell<PlainLookups> = std::cell::RefCell::default();
    /// The words resolved from a catalogue in another language than the window's, `(key, locale)`, each
    /// key once ([`I18nManager::foreign_words`]).
    static FOREIGN_WORDS: std::cell::RefCell<Vec<(String, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    // Shared controls remain readable even when an app installs only its own
    // catalog. App translations always take precedence over this source.
    pub static TOOLKIT_SOURCE: Result<Bundle, I18nError> =
        make_bundle(&parse_locale_or_default("en-US"), include_str!("../locales/en-US.ftl"));
}

/// What [`I18nManager::lookup`] resolved without variables since the catalogues, the locale,
/// pseudo-localisation or the region formats last changed: the same key resolves to the same text until
/// one of them does.
#[derive(Default)]
struct PlainLookups {
    stamp: Option<(Option<u64>, u64)>,
    texts: HashMap<String, String>,
}

impl PlainLookups {
    /// At most this many texts are kept; past it they are resolved again.
    const MAX: usize = 4096;
}

struct LocalizedSource {
    revision: u64,
    texts: usize,
    locale: LanguageIdentifier,
    bundle: Bundle,
}

/// The pseudo-locale language subtag (`qps-ploc`, `qps-plocm`): selecting it renders source copy
/// through the [`PseudoLocale::Expanded`] transform.
const PSEUDO_LANGUAGE: &str = "qps";

thread_local! {
    static NEXT_MANAGER_ID: Cell<u64> = const { Cell::new(0) };
}

fn next_manager_id() -> u64 {
    NEXT_MANAGER_ID.with(|next| {
        let id = next.get();
        next.set(id.wrapping_add(1));
        id
    })
}

pub fn manager_id() -> Option<u64> {
    MANAGER.with(|manager| manager.borrow().as_ref().map(|manager| manager.id))
}

/// The markers a pseudo-localised string is wrapped in. They are what makes the copy findable in a
/// frame at a glance, so exactly one pair may surround any string.
pub const PSEUDO_OPEN: char = '⟦';
pub const PSEUDO_CLOSE: char = '⟧';

pub fn pseudo_expand(value: &str) -> String {
    // Copy reaches the screen localised more than once in places: a section
    // header composed from two already-localised fragments, a title set from a
    // string that was translated on its way in. Expanding that again renders
    // `⟦⟦Wíí-Fíí⟧⟧`, and the review then counts a doubling that is an artefact
    // of the transform rather than a string that is too long. Expansion is
    // therefore idempotent: one pair of markers, wherever the copy came from.
    if value.starts_with(PSEUDO_OPEN) && value.ends_with(PSEUDO_CLOSE) && value.len() > 2 {
        return value.to_owned();
    }
    let mut expanded = String::with_capacity(value.len().saturating_mul(2).saturating_add(4));
    expanded.push(PSEUDO_OPEN);
    for ch in value.chars() {
        let replacement = match ch {
            'a' => "áa",
            'A' => "ÁA",
            'e' => "ée",
            'E' => "ÉE",
            'i' => "íi",
            'I' => "ÍI",
            'o' => "óo",
            'O' => "ÓO",
            'u' => "úu",
            'U' => "ÚU",
            'y' => "ýy",
            'Y' => "ÝY",
            _ => {
                expanded.push(ch);
                continue;
            }
        };
        expanded.push_str(replacement);
    }
    expanded.push(PSEUDO_CLOSE);
    expanded
}

/// Expand `value` unless pseudo-localisation is off and the active locale is not a pseudo-locale.
fn apply_pseudo_locale(value: String, args: Option<&FluentArgs>, pseudo_language: bool) -> String {
    let mode = PSEUDO_LOCALE.with(Cell::get);
    if mode == PseudoLocale::Off && !pseudo_language {
        return value;
    }
    // Nothing says nothing: a bound text with no words yet — a save status
    // that has nothing to report — must not become a pair of markers, which
    // is how a review finds copy that is too long rather than copy that is
    // absent.
    if value.is_empty() {
        return value;
    }
    // Copy composed from copy already localised — a date heading, "⟦Tue⟧,
    // ⟦Jun⟧ 30", a section header of two translated fragments — carries its
    // marks inside it. Wrapping it again draws a doubled pair, which a
    // review reads as a defect in the string rather than in the transform.
    if value.contains(PSEUDO_OPEN) || value.contains(PSEUDO_CLOSE) {
        return value;
    }
    let data: Vec<&str> = args
        .into_iter()
        .flat_map(FluentArgs::iter)
        .filter_map(|(_, value)| match value {
            FluentValue::String(text) if !text.is_empty() => Some(text.as_ref()),
            _ => None,
        })
        .collect();
    if data.is_empty() {
        return pseudo_expand(&value);
    }
    // Private-use markers survive the expansion untouched, so each argument
    // is swapped out, the copy expanded, and the argument restored.
    let marker = |index: usize| format!("\u{e000}{index}\u{e001}");
    let mut protected = value;
    for (index, text) in data.iter().enumerate() {
        protected = protected.replace(text, &marker(index));
    }
    let mut expanded = pseudo_expand(&protected);
    for (index, text) in data.iter().enumerate() {
        expanded = expanded.replace(&marker(index), text);
    }
    expanded
}

/// Parse a BCP-47 locale tag, falling back to `en-US` on a malformed value (e.g. `en-US` is a
/// compile-time-known-valid literal, so the final `unwrap_or_default` (BCP-47 "und", undefined) is a
/// belt and braces path that's never actually reached.
pub fn parse_locale_or_default(locale: &str) -> LanguageIdentifier {
    parse_locale(locale).unwrap_or_else(|_| "en-US".parse().unwrap_or_default())
}

pub fn parse_locale(locale: &str) -> Result<LanguageIdentifier, I18nError> {
    tilo_process::environment::parse_posix_locale(locale)
        .ok_or_else(|| I18nError::InvalidLocale(locale.to_owned()))
}

/// The language this shell speaks, as a BCP 47 tag: the one the person chose in Settings, or else the
/// locale the device runs in ([`settings_model::appearance::preferred_language`]).
#[must_use]
pub fn preferred_language() -> Option<String> {
    settings_model::appearance::preferred_language()
}

fn preferred_locale() -> Option<LanguageIdentifier> {
    preferred_language().and_then(|language| parse_locale(&language).ok())
}

/// The language the person prefers (`de-DE`), from an explicit [`set_person_locale`] on this
/// thread or else from Settings / the device ([`preferred_language`]).
///
/// One source for both choosing a window's display language ([`window_language`]) and parsing
/// dates and times the person types in words — never narrowed by an English-only app's display
/// locale (`I18nManager::set_locale`).
#[must_use]
pub fn person_locale() -> Option<String> {
    PERSON_LOCALE
        .with(|held| held.borrow().clone())
        .or_else(preferred_locale)
        .map(|locale| locale.to_string())
}

/// Set the person's preferred language on this thread, separately from the window's display
/// language (`I18nManager::set_locale`), returning the previous thread-local override (`None` when
/// none was set, so callers restoring state can distinguish "unset" from a resolved setting).
/// `None` (or `C` / an unparseable tag) clears the thread override so [`person_locale`] reads
/// Settings / the device again.
///
/// Does not move [`I18nManager::revision`]: nothing drawn by a view changes unless the window's
/// display locale also moves.
pub fn set_person_locale(locale: Option<&str>) -> Option<String> {
    let parsed = locale.and_then(|tag| parse_locale(tag).ok());
    PERSON_LOCALE
        .with(|held| std::mem::replace(&mut *held.borrow_mut(), parsed))
        .map(|previous| previous.to_string())
}

/// Select the language the person chose on this thread, when it is not the one selected: a choice made
/// in Settings while the app runs relabels it (the [`I18nManager::revision`] moves).
pub fn follow_configured_language() {
    if let Some(locale) = preferred_locale() {
        let tag = locale.to_string();
        let _ = set_person_locale(Some(&tag));
        let loaded = MANAGER.with(|manager| {
            manager
                .borrow()
                .as_ref()
                .is_none_or(|manager| manager.speaks(&locale))
        });
        if !loaded {
            refresh_language_packs();
        }
        I18nManager::set_locale(&tag);
    } else {
        let _ = set_person_locale(None);
        I18nManager::set_locale_or_source("C");
    }
}

/// The language a window speaks, chosen once from the person's preference ([`person_locale`]) and
/// the languages what the window shows ships (`shipped`, the locales of its catalogues): the
/// language they prefer when it is among them, the same language in another region when that is,
/// the source language when it ships that, else the first it ships.
#[must_use]
pub fn window_language(shipped: &[&str]) -> String {
    let preference = person_locale();
    tilo_history::window_language(preference.as_deref(), shipped)
}

/// Install a package's catalogues (`(locale, Fluent text)`) and make this window speak one language:
/// the person's when the package ships it, the package's source language otherwise.
pub fn speak_window_language(catalogues: &[(String, String)]) -> String {
    // The toolkit's own labels first: on a thread with no catalogue yet they install it, in
    // the shell's language, so the window's language is chosen over a catalogue that exists
    // rather than one built after it and left speaking the shell's.
    I18nManager::register_widget_messages();
    for (locale, text) in catalogues {
        I18nManager::add_resource(locale, text.clone());
    }
    let shipped: Vec<&str> = catalogues
        .iter()
        .map(|(locale, _)| locale.as_str())
        .collect();
    let language = window_language(&shipped);
    I18nManager::set_locale(&language);
    language
}

fn new_bundle(locale: &LanguageIdentifier) -> Bundle {
    let mut bundle = FluentBundle::new(vec![locale.clone()]);
    // Don't wrap interpolated variables in Unicode bidi isolation marks
    // (FSI/PDI) — we render to a single run, so "Count is { $n }" should
    // read "Count is 5", not "Count is \u{2068}5\u{2069}".
    bundle.set_use_isolating(false);
    bundle
}

pub fn make_bundle(locale: &LanguageIdentifier, source: &str) -> Result<Bundle, I18nError> {
    let invalid = |details: String| I18nError::InvalidResource {
        locale: locale.to_string(),
        details,
    };
    let resource = shared_resource(std::borrow::Cow::Borrowed(source)).map_err(invalid)?;
    let mut bundle = new_bundle(locale);
    bundle
        .add_resource(resource)
        .map_err(|errors| invalid(format!("{errors:?}")))?;
    Ok(bundle)
}

/// Log, once per message and thread, that `key` formatted only with errors in every catalogue: its
/// caller left a variable out, or the message references one that does not exist.
fn report_unformatted(key: &str) {
    thread_local! {
        static REPORTED: std::cell::RefCell<std::collections::HashSet<String>> =
            std::cell::RefCell::new(std::collections::HashSet::new());
    }
    if REPORTED.with(|reported| reported.borrow_mut().insert(key.to_owned())) {
        tracing::error!(
            message_key = key,
            "a message was shown with a placeable unfilled: its caller passed no value for a variable it names"
        );
    }
}

/// Note that `key` showed in `locale`, when that is a language other than the window's (`speaking`):
/// one window speaks one language, and every other is a word it should not say
/// ([`I18nManager::foreign_words`]).
fn resource_foreign(key: &str, locale: &LanguageIdentifier, speaking: &LanguageIdentifier) {
    if locale.language == speaking.language {
        return;
    }
    FOREIGN_WORDS.with(|seen| {
        let mut seen = seen.borrow_mut();
        if !seen.iter().any(|(held, _)| held == key) {
            seen.push((key.to_owned(), locale.to_string()));
        }
    });
}

/// Formats a message through a chain of bundles.
struct Resolution<'k, 'a> {
    key: &'k str,
    args: Option<&'a FluentArgs<'a>>,
    partial: Option<String>,
}

impl Resolution<'_, '_> {
    fn attempt(&mut self, bundle: &Bundle) -> Option<String> {
        match tilo_history::format_message(bundle, self.key, self.args)? {
            (value, true) => Some(value),
            (value, false) => {
                self.partial.get_or_insert(value);
                None
            }
        }
    }
}

/// The toolkit's own widget labels, in every language it ships, part of every manager from its start
/// ([`I18nManager::replace`]).
static WIDGET_CATALOG: EmbeddedCatalog = EmbeddedCatalog::new(
    "en-US",
    &[
        ("en-US", include_str!("../locales/en-US.ftl")),
        ("de-DE", include_str!("../locales/de-DE.ftl")),
    ],
)
.with_system_locale()
.as_shared();

/// Resolve a toolkit message in the host's locale, with its arguments.
pub fn widget_format(key: &str, args: &[(&str, ArgValue)]) -> String {
    // A thread that has loaded no catalogue resolves the toolkit's words from its own source
    // (`I18nManager::finish`): reading a word installs nothing. Loading the catalogue there would
    // install a manager from the toolkit's labels alone, selecting the system language for the
    // thread before the window it serves says which language it speaks. A thread with a manager
    // has its own words, and the toolkit's labels join them.
    if manager_id().is_some() {
        WIDGET_CATALOG.ensure();
    }
    I18nManager::format(key, args)
}

/// Resolve one of the toolkit's own messages in the host's locale.
#[must_use]
pub fn widget_text(key: &str) -> String {
    widget_text_with(key, None)
}

/// [`widget_text`] with the message's arguments.
#[must_use]
pub fn widget_text_with(key: &str, args: Option<&fluent::FluentArgs<'_>>) -> String {
    if manager_id().is_some() {
        WIDGET_CATALOG.ensure();
    }
    I18nManager::lookup(key, args)
}

/// What a window says about an edit an app declined ([`tilo_actions::Declined`]) in the language
/// this thread reads, for a window that draws it itself.
#[must_use]
pub fn declined_text(reason: tilo_actions::Declined) -> String {
    let (key, args) = reason.words();
    if args.is_empty() {
        return widget_text(&key);
    }
    let mut fluent = FluentArgs::new();
    for (name, value) in &args {
        fluent.set(name.as_str(), value.as_str());
    }
    widget_text_with(&key, Some(&fluent))
}

/// The name a control is announced by: `name` taken as text when the caller resolved it (`resolved`,
/// the row's caption an app localized itself), else as the message id [`widget_text`] resolves.
#[must_use]
pub fn spoken_name(name: &str, resolved: bool) -> Option<String> {
    let said = if resolved {
        name.to_owned()
    } else {
        widget_text(name)
    };
    (!said.is_empty()).then_some(said)
}

/// A resource's name in the language this thread reads: the catalogue entry for its kind
/// ([`tilo_resource::label::message_key`]) when one is loaded, and nothing when none is, so the
/// resource keeps the name it declares.
#[cfg(feature = "model")]
fn resource_label(
    catalogue: Option<&'static tilo_resource::label::Catalogue>,
    key: &str,
    arguments: &[(&str, tilo_resource::label::Argument)],
    fill: tilo_resource::label::Fill,
) -> Option<String> {
    if let Some(catalogue) = catalogue {
        declared_catalogue(catalogue).ensure();
    }
    manager_id()?;
    let arguments: Vec<(&str, ArgValue)> = arguments
        .iter()
        .map(|(name, value)| (*name, ArgValue::from(value)))
        .collect();
    if fill == tilo_resource::label::Fill::Whole {
        // A message with no placeable takes no arguments: handing Fluent an
        // empty set of them is not the same as asking for the whole message.
        if arguments.is_empty() {
            return I18nManager::lookup_complete(key, None);
        }
        let mut fluent_args = FluentArgs::new();
        for (name, value) in &arguments {
            fluent_args.set(*name, value.to_fluent());
        }
        return I18nManager::lookup_complete(key, Some(&fluent_args));
    }
    let said = I18nManager::format(key, &arguments);
    (said != key).then_some(said)
}

/// The catalogue a declaration names its words in, loaded as any crate's embedded one: its words ride
/// along in the window's language ([`EmbeddedCatalog::as_shared`]), its other languages read from the
/// language packs.
#[cfg(feature = "model")]
fn declared_catalogue(
    catalogue: &'static tilo_resource::label::Catalogue,
) -> &'static EmbeddedCatalog {
    // One crate's catalogue and a test's, or another build's, share a package
    // name: which messages they hold is the directory they were read from.
    static LOADED: std::sync::Mutex<Vec<((&'static str, &'static str), &'static EmbeddedCatalog)>> =
        std::sync::Mutex::new(Vec::new());
    let key = (catalogue.id, catalogue.dir);
    let mut loaded = LOADED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, held)) = loaded.iter().find(|(held, _)| *held == key) {
        return held;
    }
    let sources: &'static [(&'static str, &'static str)] =
        Box::leak(Box::new([("en-US", catalogue.source)]));
    let held: &'static EmbeddedCatalog = Box::leak(Box::new(
        EmbeddedCatalog::new("en-US", sources)
            .with_language_pack(LanguagePack {
                id: catalogue.id,
                locales: catalogue.locales,
                source_dir: catalogue.dir,
            })
            .with_system_locale()
            .as_shared(),
    ));
    loaded.push((key, held));
    held
}

/// Name every resource and action this process publishes through this thread's catalogues
/// ([`resource_label`]), and read one answer's words in the language its caller declares
/// ([`reading`]): what a window does when it loads its words, and a daemon when it starts.
#[cfg(feature = "model")]
pub fn install_resource_words() {
    tilo_resource::label::install(resource_label, I18nManager::revision);
    tilo_resource::label::install_noun(resource_noun);
    tilo_resource::label::install_reading(reading);
}

/// This thread reading its words in `language` until the answer drops, its own words back then: a
/// thread that keeps a window's words reads them as they are where `language` is `None`, any
/// other the person's language ([`preferred_language`]). A language no catalogue has reads the
/// source. Each language's words are kept on the thread between answers, so work that reads them
/// each time it runs loads them once.
#[cfg(feature = "model")]
fn reading(language: Option<&str>) -> Box<dyn std::any::Any> {
    thread_local! {
        static READERS: std::cell::RefCell<HashMap<String, I18nManager>> =
            std::cell::RefCell::default();
    }
    struct Restored {
        language: String,
        own: Option<I18nManager>,
        answering: bool,
    }
    impl Drop for Restored {
        fn drop(&mut self) {
            READING_ANSWER.with(|reading| reading.set(self.answering));
            let own = self.own.take();
            if let Some(reader) =
                MANAGER.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), own))
            {
                READERS.with(|readers| {
                    readers
                        .borrow_mut()
                        .insert(std::mem::take(&mut self.language), reader);
                });
            }
        }
    }
    // A window's thread is the one that keeps its own words: a thread that only loaded a crate's
    // shared catalogue speaks for no window, and reads the person's language like any other.
    let windowed = MANAGER.with(|slot| {
        slot.borrow().as_ref().is_some_and(|manager| {
            !manager.spoken.is_empty()
                || manager.current_locale.language.as_str() == PSEUDO_LANGUAGE
        })
    });
    let Some(language) = language
        .map(str::to_owned)
        .or_else(|| if windowed { None } else { preferred_language() })
    else {
        return Box::new(());
    };
    let locale = parse_locale_or_default(&language);
    let own = MANAGER.with(|slot| slot.borrow_mut().take());
    let kept = READERS.with(|readers| readers.borrow_mut().remove(&language));
    if let Some(reader) = kept {
        MANAGER.with(|slot| *slot.borrow_mut() = Some(reader));
    } else {
        I18nManager::replace(
            parse_locale_or_default("en-US"),
            locale.clone(),
            vec![(locale.clone(), Vec::new())],
            vec![locale.clone()],
        );
        // What is kept of the words read at a revision is kept for its language: one answer's
        // words are never another language's.
        let revision = {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = std::hash::DefaultHasher::new();
            locale.to_string().hash(&mut hasher);
            hasher.finish() | (1 << 63)
        };
        MANAGER.with(|slot| {
            if let Some(manager) = slot.borrow_mut().as_mut() {
                manager.revision = revision;
            }
        });
    }
    let answering = READING_ANSWER.with(|reading| reading.replace(true));
    Box::new(Restored {
        language,
        own,
        answering,
    })
}

/// [`resource_label`] of a kind's noun, formatted with the count `1` (one of it) or `2` (several): the
/// catalogue's Fluent selector picks the singular or the plural in the reader's language.
fn resource_noun(key: &str, count: u32) -> Option<String> {
    manager_id()?;
    let said = I18nManager::format(key, &[("count", ArgValue::from(count))]);
    (said != key).then_some(said)
}

/// What one of the collection `key` names is, in this window's language, with its article ("an issue",
/// "eine Aufgabe"): the noun the app's catalogue writes for it ([`tilo_resource::label::noun_key`]).
#[must_use]
pub fn noun(key: &str) -> Option<String> {
    resource_noun(key, 1)
}

impl I18nManager {
    /// Register shared widget labels in every bundled language without replacing an application's
    /// catalogs or its selected language.
    pub fn register_widget_messages() {
        WIDGET_CATALOG.ensure();
    }

    pub fn init(locale: &str) {
        let locale = parse_locale_or_default(locale);
        Self::replace(
            locale.clone(),
            locale.clone(),
            vec![(locale.clone(), Vec::new())],
            vec![locale],
        );
    }

    /// Install a manager with `catalogs`, selecting `active`, in place of the thread's current one.
    fn replace(
        source_locale: LanguageIdentifier,
        active: LanguageIdentifier,
        catalogs: Vec<(LanguageIdentifier, Vec<CatalogText>)>,
        spoken: Vec<LanguageIdentifier>,
    ) {
        MANAGER.with(|slot| {
            let revision = slot
                .borrow()
                .as_ref()
                .map_or(1, |manager| manager.revision.wrapping_add(1));
            let mut manager = Self {
                catalogs,
                bundles: HashMap::new(),
                spoken,
                source_locale,
                localized_source: std::cell::RefCell::new(None),
                id: next_manager_id(),
                current_locale: active,
                revision,
            };
            manager.parse_shown();
            *slot.borrow_mut() = Some(manager);
        });
        WIDGET_CATALOG.ensure();
        // From here on every resource this thread publishes is named in the
        // language it just selected, and named again when that moves; so are
        // the nouns search names it by.
        #[cfg(feature = "model")]
        install_resource_words();
    }

    /// Whether the thread holds words of a window — a package's, or chrome a host draws around it —
    /// rather than only the toolkit's own labels, which say nothing about its language.
    fn has_window_words(&self) -> bool {
        self.catalogs
            .iter()
            .any(|(_, texts)| texts.iter().any(|text| !text.is_widget_label()))
    }

    /// Whether this window speaks `locale`'s language: a catalogue of its own is in it (see
    /// [`Self::speaking_locale`]).
    fn speaks(&self, locale: &LanguageIdentifier) -> bool {
        self.spoken
            .iter()
            .any(|spoken| spoken.language == locale.language)
    }

    /// Parse the catalogues of the locales shown that are not parsed yet, and drop those of locales no
    /// longer shown.
    fn parse_shown(&mut self) {
        let Self {
            catalogs,
            bundles,
            source_locale,
            current_locale,
            ..
        } = self;
        let shows = |locale: &LanguageIdentifier| {
            locale.language == current_locale.language || locale == source_locale
        };
        bundles.retain(|locale, _| shows(locale));
        for (locale, texts) in catalogs.iter() {
            if shows(locale) {
                parse_catalogues(bundles, locale, texts);
            }
        }
    }

    /// Parse the catalogues of `language` that are not parsed yet, keeping the ones the thread
    /// shows: what a window in a language other than the thread's own reads
    /// ([`Self::lookup_in`]).
    fn parse_language(&mut self, language: &LanguageIdentifier) {
        let Self {
            catalogs, bundles, ..
        } = self;
        for (locale, texts) in catalogs.iter() {
            if locale.language == language.language {
                parse_catalogues(bundles, locale, texts);
            }
        }
    }

    /// Add `text` to `locale`'s catalogues, parsing it if the locale is shown. A [`Role::Window`]
    /// catalogue makes `locale`'s language one this window speaks ([`Self::speaking_locale`]); a
    /// [`Role::Shared`] one rides along in it and never does.
    fn add_catalog(&mut self, locale: LanguageIdentifier, text: CatalogText, role: Role) {
        if role == Role::Window
            && !self
                .spoken
                .iter()
                .any(|spoken| spoken.language == locale.language)
        {
            self.spoken.push(locale.clone());
        }
        match self.catalogs.iter_mut().find(|(held, _)| *held == locale) {
            Some((_, texts)) if texts.iter().any(|held| held.is(&text)) => return,
            Some((_, texts)) => {
                let at = if text.is_widget_label() {
                    texts.len()
                } else {
                    texts
                        .iter()
                        .position(CatalogText::is_widget_label)
                        .unwrap_or(texts.len())
                };
                texts.insert(at, text);
                if self
                    .bundles
                    .get(&locale)
                    .is_some_and(|loaded| at < loaded.read)
                {
                    self.bundles.remove(&locale);
                }
            }
            None => self.catalogs.push((locale, vec![text])),
        }
        self.parse_shown();
        self.revision = self.revision.wrapping_add(1);
    }

    /// Atomically install every bundled Fluent catalog and select an explicit active locale.
    pub fn install(
        source_locale: &str,
        active_locale: &str,
        catalogs: &[(&str, &str)],
    ) -> Result<(), I18nError> {
        let source_locale = parse_locale(source_locale)?;
        let active_locale = parse_locale(active_locale)?;
        let mut parsed: Vec<(LanguageIdentifier, Vec<CatalogText>)> = Vec::new();
        for (locale, source) in catalogs {
            let locale = parse_locale(locale)?;
            if parsed.iter().any(|(held, _)| *held == locale) {
                return Err(I18nError::DuplicateLocale(locale.to_string()));
            }
            let invalid = |details: String| I18nError::InvalidResource {
                locale: locale.to_string(),
                details,
            };
            let resource = shared_resource(std::borrow::Cow::Borrowed(source)).map_err(invalid)?;
            // Built only to report messages that collide.
            new_bundle(&locale)
                .add_resource(Arc::clone(&resource))
                .map_err(|errors| invalid(format!("{errors:?}")))?;
            parsed.push((locale, vec![CatalogText::Parsed(resource)]));
        }
        if !parsed.iter().any(|(locale, _)| *locale == source_locale) {
            return Err(I18nError::MissingSource(source_locale.to_string()));
        }
        let spoken: Vec<LanguageIdentifier> =
            parsed.iter().map(|(locale, _)| locale.clone()).collect();
        Self::replace(source_locale, active_locale, parsed, spoken);
        Ok(())
    }

    /// Install catalogs in the interface language ([`preferred_language`]: the person's choice in
    /// Settings, else the system locale) with source-locale fallback.
    pub fn install_system(source_locale: &str, catalogs: &[(&str, &str)]) -> Result<(), I18nError> {
        let active = preferred_locale()
            .map_or_else(|| source_locale.to_owned(), |locale| locale.to_string());
        Self::install(source_locale, &active, catalogs)
    }

    /// The words of the window this process draws, in `locale`: a language it is written in becomes one
    /// the window speaks.
    pub fn add_resource(locale: &str, ftl_source: String) {
        Self::add_resource_as(locale, ftl_source, Role::Window);
    }

    /// The words of another window's package, one this process reads or runs for someone else: they
    /// ride along like the toolkit's labels and say nothing about the language this process draws in.
    pub fn add_shared_resource(locale: &str, ftl_source: String) {
        Self::add_resource_as(locale, ftl_source, Role::Shared);
    }

    fn add_resource_as(locale: &str, ftl_source: String, role: Role) {
        let locale = parse_locale_or_default(locale);
        // A malformed `.ftl` resource degrades to "not loaded" — `lookup`
        // already falls back to the raw key when no message is found,
        // which is a safer failure mode than panicking the whole app over
        // a translator's typo.
        let Ok(resource) = shared_resource(std::borrow::Cow::Owned(ftl_source)) else {
            return;
        };
        MANAGER.with(|m| {
            if let Some(manager) = m.borrow_mut().as_mut() {
                manager.add_catalog(locale, CatalogText::Parsed(resource), role);
            }
        });
    }

    pub fn set_locale(locale: &str) {
        let lang_id = parse_locale(locale).ok();
        MANAGER.with(|m| {
            if let (Some(mgr), Some(lang_id)) = (m.borrow_mut().as_mut(), lang_id)
                && mgr.current_locale != lang_id
            {
                mgr.current_locale = lang_id;
                mgr.parse_shown();
                mgr.revision = mgr.revision.wrapping_add(1);
            }
        });
    }

    /// Select `locale`, or the source locale when `locale` is `C`, `POSIX` or does not parse — where
    /// [`Self::set_locale`] would keep the current selection.
    pub fn set_locale_or_source(locale: &str) {
        if parse_locale(locale).is_ok() {
            Self::set_locale(locale);
            return;
        }
        let source = MANAGER.with(|manager| {
            manager
                .borrow()
                .as_ref()
                .map(|manager| manager.source_locale.to_string())
        });
        if let Some(source) = source {
            Self::set_locale(&source);
        }
    }

    /// Whether a catalogue installed on this thread, in the active language or the source, defines
    /// `key`.
    #[must_use]
    pub fn has_message(key: &str) -> bool {
        MANAGER.with(|manager| {
            manager.borrow().as_ref().is_some_and(|manager| {
                manager.bundles.values().any(|loaded| {
                    let bundle = &loaded.bundle;
                    bundle.get_message(key).is_some_and(|m| m.value().is_some())
                        || key.rsplit_once('.').is_some_and(|(name, attribute)| {
                            bundle
                                .get_message(name)
                                .is_some_and(|m| m.get_attribute(attribute).is_some())
                        })
                })
            })
        })
    }

    /// The locale the window selected: the person's choice when Settings or the device named one,
    /// whatever the window's own catalogues carry.
    #[must_use]
    pub fn current_locale() -> String {
        MANAGER.with(|manager| {
            manager.borrow().as_ref().map_or_else(
                || "en-US".to_owned(),
                |manager| manager.current_locale.to_string(),
            )
        })
    }

    /// The words this thread resolved from a catalogue in a language other than the window's
    /// ([`Self::window_locale`]), `(message key, catalogue locale)` in the order they were first shown,
    /// and each key once.
    #[must_use]
    pub fn foreign_words() -> Vec<(String, String)> {
        FOREIGN_WORDS.with(|seen| seen.borrow().clone())
    }

    /// Forget the words [`Self::foreign_words`] holds, for a check that starts a new window.
    pub fn clear_foreign_words() {
        FOREIGN_WORDS.with(|seen| seen.borrow_mut().clear());
    }

    /// The language this thread's window resolves in: the selected locale when the window's own
    /// catalogues are in it, the source language otherwise (the rule of
    /// [`I18nManager::speaking_locale`]).
    #[must_use]
    pub fn window_locale() -> String {
        MANAGER.with(|manager| {
            manager.borrow().as_ref().map_or_else(
                || "en-US".to_owned(),
                |manager| manager.speaking_locale().to_string(),
            )
        })
    }

    /// Monotonic retained-widget invalidation token. It changes only when a
    /// catalog, the active locale or the person's region formats change, so
    /// text that shows dates and numbers re-renders with the language.
    #[must_use]
    pub fn revision() -> u64 {
        let catalog = MANAGER.with(|manager| {
            manager
                .borrow()
                .as_ref()
                .map_or(0, |manager| manager.revision)
        });
        catalog
            .wrapping_add(PSEUDO_REVISION.with(Cell::get))
            .wrapping_add(region_revision())
    }

    /// Enable or disable pseudo-localized output.
    pub fn set_pseudo_locale(mode: PseudoLocale) {
        PSEUDO_LOCALE.with(|current| {
            if current.replace(mode) != mode {
                PSEUDO_REVISION.with(|revision| {
                    revision.set(revision.get().wrapping_add(1));
                });
            }
        });
    }

    #[must_use]
    pub fn pseudo_locale() -> PseudoLocale {
        PSEUDO_LOCALE.with(Cell::get)
    }

    /// Resolve `key` in the window's language ([`Self::speaking_locale`]: the selected locale when its
    /// catalogues are in it, the source language otherwise).
    pub fn lookup(key: &str, args: Option<&FluentArgs>) -> String {
        if args.is_some() {
            return Self::resolve_lookup(key, args);
        }
        let stamp = (manager_id(), Self::revision());
        let kept = PLAIN_LOOKUPS.with(|kept| {
            let kept = kept.borrow();
            (kept.stamp == Some(stamp))
                .then(|| kept.texts.get(key).cloned())
                .flatten()
        });
        if let Some(text) = kept {
            return text;
        }
        let text = Self::resolve_lookup(key, None);
        PLAIN_LOOKUPS.with(|kept| {
            let mut kept = kept.borrow_mut();
            if kept.stamp != Some(stamp) || kept.texts.len() >= PlainLookups::MAX {
                kept.stamp = Some(stamp);
                kept.texts.clear();
            }
            kept.texts.insert(key.to_owned(), text.clone());
        });
        text
    }

    /// Resolve `key` in `locale` (`de-DE`) through the catalogues this thread holds, whatever
    /// language the window speaks: a host that draws several windows in one process reads each
    /// window's words in the language that window speaks, without narrowing the others.
    ///
    /// `locale`'s own catalogue is tried first, then the source language, so a word the locale
    /// lacks reads in the package's source, never in another of its translations.
    pub fn lookup_in(locale: &str, key: &str, args: Option<&FluentArgs>) -> String {
        let current = parse_locale_or_default(locale);
        let mut resolution = Resolution {
            key,
            args,
            partial: None,
        };
        let (resolved, pseudo_language) = MANAGER.with(|m| {
            let mut m = m.borrow_mut();
            let Some(manager) = m.as_mut() else {
                return (None, false);
            };
            let pseudo_language = manager.current_locale.language.as_str() == PSEUDO_LANGUAGE;
            // What this thread's own selection does not show is not parsed yet: a window that
            // speaks another language reads the catalogues of its own language, parsed here.
            manager.parse_language(&current);
            (
                manager.resolve_in(&current, &mut resolution),
                pseudo_language,
            )
        });
        Self::finish(resolution, resolved, args, pseudo_language)
    }

    /// Resolve `key` in `locale` ([`Self::lookup_in`]), interpolating named variables.
    #[must_use]
    pub fn format_in(locale: &str, key: &str, args: &[(&str, ArgValue)]) -> String {
        if args.is_empty() {
            return Self::lookup_in(locale, key, None);
        }
        let mut fluent_args = FluentArgs::new();
        for (name, value) in args {
            fluent_args.set(*name, value.to_fluent());
        }
        Self::lookup_in(locale, key, Some(&fluent_args))
    }

    fn resolve_lookup(key: &str, args: Option<&FluentArgs>) -> String {
        let mut resolution = Resolution {
            key,
            args,
            partial: None,
        };
        let (resolved, pseudo_language) = MANAGER.with(|m| {
            let manager = m.borrow();
            let Some(manager) = manager.as_ref() else {
                return (None, false);
            };
            let pseudo_language = manager.current_locale.language.as_str() == PSEUDO_LANGUAGE;
            (manager.resolve(&mut resolution), pseudo_language)
        });
        Self::finish(resolution, resolved, args, pseudo_language)
    }

    /// What a lookup answers when the thread's catalogues did or did not hold it: the toolkit's
    /// own source, the best a message formats to, or the key itself.
    fn finish(
        mut resolution: Resolution<'_, '_>,
        resolved: Option<String>,
        args: Option<&FluentArgs>,
        pseudo_language: bool,
    ) -> String {
        let resolved = resolved
            .or_else(|| {
                TOOLKIT_SOURCE.with(|source| {
                    source
                        .as_ref()
                        .ok()
                        .and_then(|bundle| resolution.attempt(bundle))
                })
            })
            .or_else(|| {
                // Every catalogue formats it only with errors: a variable
                // the caller did not pass, or a reference to no message.
                // Shown as best it can be, and said once per message.
                let partial = resolution.partial.take()?;
                report_unformatted(resolution.key);
                Some(partial)
            })
            .unwrap_or_else(|| resolution.key.to_string());
        apply_pseudo_locale(resolved, args, pseudo_language)
    }

    /// The language this window speaks: the selected one when the window's own words are in it, else
    /// the source.
    fn speaking_locale(&self) -> &LanguageIdentifier {
        if self.spoken.is_empty() && !self.has_window_words() {
            return &self.current_locale;
        }
        if self.speaks(&self.current_locale) {
            &self.current_locale
        } else {
            &self.source_locale
        }
    }

    fn resolve(&self, resolution: &mut Resolution<'_, '_>) -> Option<String> {
        let current = self.speaking_locale().clone();
        self.resolve_in(&current, resolution)
    }

    /// [`Self::resolve`] in `current`, the language one window of this process speaks
    /// ([`Self::lookup_in`]).
    fn resolve_in(
        &self,
        current: &LanguageIdentifier,
        resolution: &mut Resolution<'_, '_>,
    ) -> Option<String> {
        let same_language = |locale: &&LanguageIdentifier| locale.language == current.language;
        let order = || self.catalogs.iter().map(|(locale, _)| locale);
        let generic = order()
            .filter(same_language)
            .find(|locale| locale.region.is_none() && locale.script.is_none());
        let chain = std::iter::once(current)
            .chain(generic)
            .chain(order().filter(same_language));
        let mut tried: Vec<&LanguageIdentifier> = Vec::new();
        for locale in chain {
            if tried.contains(&locale) {
                continue;
            }
            tried.push(locale);
            if let Some(value) = self
                .bundles
                .get(locale)
                .and_then(|loaded| resolution.attempt(&loaded.bundle))
            {
                resource_foreign(resolution.key, locale, current);
                return Some(value);
            }
        }
        if tried.contains(&&self.source_locale) {
            return None;
        }
        let source = self.bundles.get(&self.source_locale)?;
        if *current != self.source_locale && !source.resources.is_empty() {
            let mut cached = self.localized_source.borrow_mut();
            let stale = cached.as_ref().is_none_or(|c| {
                c.revision != self.revision
                    || c.texts != source.resources.len()
                    || c.locale != *current
            });
            if stale {
                let mut bundle = new_bundle(current);
                for resource in &source.resources {
                    let _ = bundle.add_resource(Arc::clone(resource));
                }
                *cached = Some(LocalizedSource {
                    revision: self.revision,
                    texts: source.resources.len(),
                    locale: current.clone(),
                    bundle,
                });
            }
            let said = cached
                .as_ref()
                .and_then(|localized| resolution.attempt(&localized.bundle));
            if said.is_some() {
                resource_foreign(resolution.key, &self.source_locale, current);
            }
            return said;
        }
        let said = resolution.attempt(&source.bundle);
        if said.is_some() {
            resource_foreign(resolution.key, &self.source_locale, current);
        }
        said
    }

    /// Resolve a message without variables.
    #[must_use]
    pub fn lookup_plain(key: &str) -> String {
        Self::lookup(key, None)
    }

    /// Resolve `key`, interpolating named variables into the message's placeables (e.g.
    #[must_use]
    pub fn lookup_complete(key: &str, args: Option<&FluentArgs>) -> Option<String> {
        let mut resolution = Resolution {
            key,
            args,
            partial: None,
        };
        let (resolved, pseudo_language) = MANAGER.with(|m| {
            let manager = m.borrow();
            match manager.as_ref() {
                Some(manager) => {
                    let pseudo_language =
                        manager.current_locale.language.as_str() == PSEUDO_LANGUAGE;
                    (manager.resolve(&mut resolution), pseudo_language)
                }
                None => (None, false),
            }
        });
        let resolved = resolved.or_else(|| {
            TOOLKIT_SOURCE.with(|source| {
                source
                    .as_ref()
                    .ok()
                    .and_then(|bundle| resolution.attempt(bundle))
            })
        })?;
        Some(apply_pseudo_locale(resolved, args, pseudo_language))
    }

    #[must_use]
    pub fn format(key: &str, args: &[(&str, ArgValue)]) -> String {
        if args.is_empty() {
            return Self::lookup(key, None);
        }
        let mut fluent_args = FluentArgs::new();
        for (name, value) in args {
            fluent_args.set(*name, value.to_fluent());
        }
        Self::lookup(key, Some(&fluent_args))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FreshLocale {
    Source,
    System,
}

/// An application's Fluent catalogues, embedded with `include_str!` and
/// loaded on first use on each thread.
///
/// Apps declare one `static` and route every string through it, so a
/// `--shots` render, a unit test and a live session resolve the same copy
/// with no build step or runtime file I/O:
///
/// ```ignore
/// static CATALOG: ui::i18n::EmbeddedCatalog = ui::i18n::EmbeddedCatalog::new(
///     "en-US",
///     &[("en-US", include_str!("../locales/en-US.ftl"))],
///     "chat-mention-agent-tag",
/// );
/// pub fn t(key: &str) -> String { CATALOG.t(key) }
/// ```
///
/// The manager is thread-local, so loading is per thread and idempotent. A
/// host (the shell or the app runner) may already have installed a manager
/// with the user's locale; that one is never replaced — the catalogues are
/// added to it. A fresh manager is installed only when the thread has none.
#[derive(Debug)]
pub struct EmbeddedCatalog {
    source_locale: &'static str,
    catalogs: &'static [(&'static str, &'static str)],
    fresh_locale: FreshLocale,
    pinned_locale: Option<&'static str>,
    pack: Option<LanguagePack>,
    shared: bool,
}

/// Where a catalogue's other languages come from: the language packs. Each other language is a shared
/// language pack, installed for the languages the person uses and the same bytes for everyone:
/// `<root>/<locale>/<id>.ftl` for every catalogue that has that language, one directory per locale.
#[derive(Debug, Clone, Copy)]
pub struct LanguagePack {
    /// The catalogue's name in a pack: its crate's package name.
    pub id: &'static str,
    /// Every locale the catalogue is translated into, its source among them.
    pub locales: &'static [&'static str],
    /// The crate's `locales/` directory where it was built, read when it exists (`<dir>/<locale>.ftl`).
    pub source_dir: &'static str,
}

/// Where a sandboxed app sees the person's language packs: the launcher binds them here, read-only.
pub const SANDBOX_LANGUAGE_PACKS: &str = "/var/lib/tilo/language-packs";

/// Where the OS image's language packs are: the language it was installed in.
pub const IMAGE_LANGUAGE_PACKS: &str = "/usr/share/tilo/language-packs";

/// Where installed language packs are, in the order they are read: the ones the person installed
/// ([`tilo_paths::language_packs_dir`], or where a sandbox sees them, [`SANDBOX_LANGUAGE_PACKS`]), then
/// the image's.
#[must_use]
pub fn language_pack_roots() -> Vec<std::path::PathBuf> {
    tilo_paths::language_packs_dir()
        .into_iter()
        .chain([SANDBOX_LANGUAGE_PACKS, IMAGE_LANGUAGE_PACKS].map(std::path::PathBuf::from))
        .collect()
}

/// Moves when a language pack is installed while the process runs: every catalogue reads its languages
/// again the next time it is used.
static PACKS_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Read the installed language packs again: one installed since the catalogues loaded (the language a
/// person just chose) is read the next time each catalogue is used.
pub fn refresh_language_packs() {
    PACKS_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn interned(locale: &str) -> &'static str {
    static LOCALES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut locales = LOCALES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(known) = locales.iter().find(|known| **known == locale) {
        return known;
    }
    let leaked: &'static str = Box::leak(locale.to_owned().into_boxed_str());
    locales.push(leaked);
    leaked
}

impl LanguagePack {
    /// Where `locale`'s catalogue would be, in the order they are read.
    fn candidates(&self, locale: &str) -> impl Iterator<Item = std::path::PathBuf> {
        let file = format!("{}.ftl", self.id);
        language_pack_roots()
            .into_iter()
            .map(move |root| root.join(locale).join(&file))
            .chain(std::iter::once(
                std::path::Path::new(self.source_dir).join(format!("{locale}.ftl")),
            ))
    }

    /// The Fluent source of `locale`'s catalogue, from the first root that has it.
    #[must_use]
    pub fn read(&self, locale: &str) -> Option<String> {
        self.candidates(locale).find_map(|path| {
            let bytes = tilo_files::native::bounded::read(&path, MAX_LANGUAGE_PACK_BYTES).ok()?;
            String::from_utf8(bytes).ok()
        })
    }

    /// Whether `locale`'s catalogue is installed: in a pack, or beside the crate where it was built.
    #[must_use]
    pub fn has(&self, locale: &str) -> bool {
        self.candidates(locale).any(|path| path.is_file())
    }

    /// Every locale this catalogue has installed: the ones it was built with and every pack installed
    /// since that carries it (a language the registry offers later reads as any other).
    #[must_use]
    pub fn installed_locales(&self) -> Vec<&'static str> {
        let file = format!("{}.ftl", self.id);
        let mut locales: Vec<&'static str> = self
            .locales
            .iter()
            .copied()
            .filter(|locale| self.has(locale))
            .collect();
        for root in language_pack_roots() {
            let Ok(names) = tilo_files::native::entry_names(&root) else {
                continue;
            };
            for name in names {
                let Some(name) = name.to_str() else {
                    continue;
                };
                if parse_locale(name).is_ok()
                    && !locales.contains(&name)
                    && root.join(name).join(&file).is_file()
                {
                    locales.push(interned(name));
                }
            }
        }
        locales
    }
}

/// The language `tag` names, as its language pack is named ([`tilo_paths::language_of`]): `de` of
/// `de-DE`.
pub use tilo_paths::language_of;

/// `tag`'s language in its own words, as a language picker offers it: a person looking for their
/// language reads it in that language, once, whatever region the tag adds.
#[must_use]
pub fn language_name(tag: &str) -> String {
    match language_of(tag).as_str() {
        "en" => "English".to_owned(),
        "de" => "Deutsch".to_owned(),
        _ => tag.to_owned(),
    }
}

/// The languages this desktop speaks, each by the tag a setting names it by
/// ([`language_of`]) and its own words ([`language_name`]): the toolkit's own languages and the
/// language packs installed beside them, in the order its catalogue names them. A person picks
/// their language from these, and nothing outside them is a language the desktop can show.
#[must_use]
pub fn spoken_languages() -> Vec<(String, String)> {
    let mut spoken: Vec<(String, String)> = Vec::new();
    for tag in WIDGET_CATALOG.languages() {
        let language = language_of(tag);
        if !spoken.iter().any(|(held, _)| *held == language) {
            let name = language_name(&language);
            spoken.push((language, name));
        }
    }
    spoken
}

const MAX_LANGUAGE_PACK_BYTES: u64 = 4 << 20;

thread_local! {
    /// The embedded catalogues this thread has loaded, by the address of their sources, with the
    /// manager they were loaded into.
    static EMBEDDED_LOADED: std::cell::RefCell<Vec<(usize, u64, u64)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

impl EmbeddedCatalog {
    /// Catalogues keyed by locale, one of which is `source_locale`.
    #[must_use]
    pub const fn new(
        source_locale: &'static str,
        catalogs: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            source_locale,
            catalogs,
            fresh_locale: FreshLocale::Source,
            pinned_locale: None,
            pack: None,
            shared: false,
        }
    }

    /// The words ride along in the window's language instead of deciding it: a catalogue every window
    /// shows (the toolkit's widget labels, the Settings index) is written in languages the window
    /// itself may not speak ([`I18nManager::speaking_locale`]).
    #[must_use]
    pub const fn as_shared(mut self) -> Self {
        self.shared = true;
        self
    }

    /// Read the catalogue's other languages from the language packs ([`LanguagePack`]) when it loads.
    #[must_use]
    pub const fn with_language_pack(mut self, pack: LanguagePack) -> Self {
        self.pack = Some(pack);
        self
    }

    /// Every language's Fluent source, by tag: the embedded ones and those the installed language packs
    /// hold. For content that must be read in every language at once, such as the words search matches
    /// whatever language the shell speaks.
    #[must_use]
    pub fn every_source(&self) -> Vec<(&'static str, std::borrow::Cow<'static, str>)> {
        let mut sources: Vec<(&'static str, std::borrow::Cow<'static, str>)> = self
            .catalogs
            .iter()
            .map(|(locale, source)| (*locale, std::borrow::Cow::Borrowed(*source)))
            .collect();
        if let Some(pack) = &self.pack {
            for locale in pack.installed_locales() {
                let language = language_of(locale);
                if sources
                    .iter()
                    .any(|(held, _)| language_of(held) == language)
                {
                    continue;
                }
                if let Some(source) = pack.read(locale) {
                    sources.push((locale, std::borrow::Cow::Owned(source)));
                }
            }
        }
        sources
    }

    /// Every language's words for `key`, each once, in the order of [`Self::every_source`]: what a
    /// stored name the app itself wrote can be recognised by, whichever language wrote it (a built-in's
    /// name kept in a record before the reader's language was known).
    #[must_use]
    pub fn every_value(&self, key: &str) -> Vec<String> {
        // Keys are few and the answer never depends on the selected language,
        // so it is read once per catalogue until the language packs move.
        type EveryValueSlot = (usize, Option<&'static str>, String);
        type EveryValueCache = std::collections::HashMap<EveryValueSlot, (u64, Vec<String>)>;
        thread_local! {
            static VALUES: std::cell::RefCell<EveryValueCache> =
                std::cell::RefCell::new(std::collections::HashMap::new());
        }
        let catalogue = self.catalogs.as_ptr().addr();
        let generation = PACKS_GENERATION.load(std::sync::atomic::Ordering::Relaxed);
        let slot = (catalogue, self.pack.map(|pack| pack.id), key.to_owned());
        if let Some(held) = VALUES.with(|values| {
            values
                .borrow()
                .get(&slot)
                .filter(|(held, _)| *held == generation)
                .map(|(_, words)| words.clone())
        }) {
            return held;
        }
        let words: Vec<String> = self
            .every_source()
            .into_iter()
            .filter_map(|(locale, source)| {
                let resource = shared_resource(source).ok()?;
                let mut bundle = new_bundle(&parse_locale_or_default(locale));
                bundle.add_resource(resource).ok()?;
                let message = bundle.get_message(key)?;
                let mut errors = Vec::new();
                Some(
                    bundle
                        .format_pattern(message.value()?, None, &mut errors)
                        .into_owned(),
                )
            })
            .collect();
        VALUES.with(|values| {
            values
                .borrow_mut()
                .insert(slot, (generation, words.clone()));
        });
        words
    }

    /// The languages this catalogue can show, each tag once: the embedded ones and those with an
    /// installed pack, in the order the catalogue names them.
    #[must_use]
    pub fn languages(&self) -> Vec<&'static str> {
        let mut languages: Vec<&'static str> =
            self.catalogs.iter().map(|(locale, _)| *locale).collect();
        if let Some(pack) = &self.pack {
            for locale in pack.installed_locales() {
                if !languages.contains(&locale) {
                    languages.push(locale);
                }
            }
        }
        languages
    }

    /// The Fluent source of the source locale's catalogue.
    #[must_use]
    pub fn source(&self) -> Option<&'static str> {
        self.catalogs
            .iter()
            .find(|(locale, _)| *locale == self.source_locale)
            .map(|(_, source)| *source)
    }

    /// A thread with no manager gets one selecting the interface language from the person's settings,
    /// the system locale as its default (see [`I18nManager::install_system`]).
    #[must_use]
    pub const fn with_system_locale(mut self) -> Self {
        self.fresh_locale = FreshLocale::System;
        self
    }

    /// Select `locale` when this catalogue first loads into a thread's manager, even over a host's
    /// choice.
    #[must_use]
    pub const fn with_pinned_locale(mut self, locale: &'static str) -> Self {
        self.pinned_locale = Some(locale);
        self
    }

    /// Load the catalogues on this thread if they are not loaded yet.
    pub fn ensure(&self) {
        let manager = manager_id();
        let key = self.catalogs.as_ptr().addr();
        let packs = PACKS_GENERATION.load(std::sync::atomic::Ordering::Relaxed);
        let (loaded, in_this_manager) = EMBEDDED_LOADED.with(|loaded| {
            let loaded = loaded.borrow();
            let entry = loaded
                .iter()
                .find(|&&(loaded, id, _)| loaded == key && Some(id) == manager);
            (
                entry.is_some_and(|&(_, _, generation)| generation == packs),
                entry.is_some(),
            )
        });
        if loaded {
            return;
        }
        let texts = self.catalog_texts();
        let role = if self.shared {
            Role::Shared
        } else {
            Role::Window
        };
        if manager.is_some() {
            MANAGER.with(|slot| {
                if let Some(manager) = slot.borrow_mut().as_mut() {
                    for (locale, text) in texts {
                        manager.add_catalog(locale, text, role);
                    }
                }
            });
        } else {
            self.install_fresh(texts);
        }
        // Only a first load pins: reading the packs again (any thread may ask
        // for that) must not undo a locale chosen since.
        // A pin chooses a window's language, never the one an answer is read in ([`reading`]).
        if let Some(locale) = self.pinned_locale
            && !in_this_manager
            && !READING_ANSWER.with(Cell::get)
        {
            I18nManager::set_locale(locale);
        }
        if let Some(id) = manager_id() {
            EMBEDDED_LOADED.with(|loaded| {
                let mut loaded = loaded.borrow_mut();
                loaded.retain(|&(loaded, _, _)| loaded != key);
                loaded.push((key, id, packs));
            });
        }
    }

    /// Every catalogue, unparsed: the embedded ones and those the installed language packs hold, read
    /// when their language is shown.
    fn catalog_texts(&self) -> Vec<(LanguageIdentifier, CatalogText)> {
        let mut texts: Vec<(&'static str, CatalogText)> = self
            .catalogs
            .iter()
            .map(|(locale, source)| (*locale, CatalogText::Embedded(source)))
            .collect();
        if let Some(pack) = self.pack {
            for locale in pack.installed_locales() {
                if !texts.iter().any(|(held, _)| *held == locale) {
                    texts.push((locale, CatalogText::Pack(pack, locale)));
                }
            }
        }
        texts
            .into_iter()
            .filter_map(|(locale, text)| Some((parse_locale(locale).ok()?, text)))
            .collect()
    }

    fn install_fresh(&self, texts: Vec<(LanguageIdentifier, CatalogText)>) {
        let source = parse_locale_or_default(self.source_locale);
        let active = match self.fresh_locale {
            FreshLocale::Source => source.clone(),
            FreshLocale::System => preferred_locale().unwrap_or_else(|| source.clone()),
        };
        let mut catalogs: Vec<(LanguageIdentifier, Vec<CatalogText>)> = Vec::new();
        for (locale, text) in texts {
            match catalogs.iter_mut().find(|(held, _)| *held == locale) {
                Some((_, held)) => held.push(text),
                None => catalogs.push((locale, vec![text])),
            }
        }
        // A catalogue with a syntax error leaves the others loaded: each
        // degrades on its own. A shared catalogue speaks for no window: it is
        // the only one here, and the window's own words are not.
        let spoken = if self.shared {
            Vec::new()
        } else {
            catalogs.iter().map(|(locale, _)| locale.clone()).collect()
        };
        I18nManager::replace(source, active, catalogs, spoken);
    }

    /// Resolve `key` in the active locale.
    #[must_use]
    pub fn t(&self, key: &str) -> String {
        self.ensure();
        I18nManager::lookup(key, None)
    }

    /// Resolve `key`, interpolating named variables.
    #[must_use]
    pub fn t_args(&self, key: &str, args: &[(&str, ArgValue)]) -> String {
        self.ensure();
        I18nManager::format(key, args)
    }

    /// Select `locale` (BCP-47 or POSIX, e.g.
    pub fn set_locale(&self, locale: &str) {
        self.ensure();
        I18nManager::set_locale_or_source(locale);
    }

    /// The active locale's BCP-47 tag on this thread.
    #[must_use]
    pub fn current_locale(&self) -> String {
        self.ensure();
        I18nManager::current_locale()
    }
}

/// Define the calling crate's [`EmbeddedCatalog`]: `locales/en-US.ftl` in the crate embedded as the
/// source, the crate's other `locales/<locale>.ftl` read from the language packs ([`LanguagePack`],
/// named by the crate's package name), the user's locale when no host chose one, and source copy pinned
/// in the crate's own tests.
#[macro_export]
macro_rules! embedded_catalog {
    ($vis:vis static $name:ident, [$($locale:literal),+ $(,)?]) => {
        $vis static $name: $crate::EmbeddedCatalog = {
            // Only the source catalogue is embedded; the other languages
            // come from the language packs.
            let catalog = $crate::EmbeddedCatalog::new(
                "en-US",
                &[(
                    "en-US",
                    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/locales/en-US.ftl")),
                )],
            )
            .with_language_pack($crate::LanguagePack {
                id: env!("CARGO_PKG_NAME"),
                locales: &[$($locale),+],
                source_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/locales"),
            })
            .with_system_locale();
            #[cfg(test)]
            let catalog = catalog.with_pinned_locale("en-US");
            catalog
        };
    };
    ($vis:vis fn, [$($locale:literal),+ $(,)?]) => {
        $crate::embedded_catalog!($vis static CATALOG, [$($locale),+]);

        #[allow(dead_code, reason = "a crate may resolve only plain or only interpolated copy")]
        $vis fn t(key: &str) -> String {
            CATALOG.t(key)
        }

        #[allow(dead_code, reason = "a crate may resolve only plain or only interpolated copy")]
        $vis fn t_args(key: &str, args: &[(&str, $crate::ArgValue)]) -> String {
            CATALOG.t_args(key, args)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::{TOOLKIT_SOURCE, make_bundle, parse_locale_or_default};

    /// A catalogue that does not parse leaves the toolkit with no source bundle at all, so every
    /// date, clock, number and duration reads as its key — `format-month-day-year` where a date
    /// belongs. A comparison of keys cannot see it: a file can lose a whole line and keep every
    /// key it held. The parser reads both catalogues here.
    #[test]
    fn the_toolkit_catalogues_parse() {
        TOOLKIT_SOURCE.with(|source| {
            if let Err(error) = source {
                panic!("the toolkit's en-US catalogue does not parse: {error}");
            }
        });
        for (locale, text) in [
            ("en-US", include_str!("../locales/en-US.ftl")),
            ("de-DE", include_str!("../locales/de-DE.ftl")),
        ] {
            let tag = parse_locale_or_default(locale);
            if let Err(error) = make_bundle(&tag, text) {
                panic!("the toolkit's {locale} catalogue does not parse: {error}");
            }
        }
    }
}
