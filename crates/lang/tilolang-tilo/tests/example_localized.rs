//! The localized example (`examples/apps/localized`): every word a person reads is a message, read
//! in their language. The count reads in each language's own forms, arguments follow the
//! language, no text bypasses the catalogue, and the shelf cannot go below empty.

use tilo_ui_base::i18n::{I18nManager, PSEUDO_OPEN, PseudoLocale};
use tilolang_runtime::{InvokeOutcome, ResourceRef, Value, ViewInstance};

use crate::fixtures::{
    Replica, Workspace, action_id, bound_key, field_id, person, texts_props_held,
};

const LOCALIZED: (&str, &str) = (
    include_str!("../../../../examples/apps/localized/app.tl"),
    include_str!("../../../../examples/apps/localized/app.ids"),
);
const GERMAN: &str = include_str!("../../../../examples/apps/localized/locales/de-DE.ftl");
const APP: &str = "so.tilo.example.localized";

/// The props of a drawn view that hold words a person reads.
const WORDS: &[&str] = &[
    "text",
    "label",
    "placeholder",
    "title",
    "message",
    "caption",
    "description",
    "hint",
    "value",
];

/// Ada's shelf, read in `locale` with the package's German beside its English, whatever the
/// machine running the test speaks.
fn shelf(locale: &str) -> (Replica, ResourceRef) {
    let german = tilolang::messages::module_catalogue(GERMAN);
    I18nManager::install(
        "en-US",
        locale,
        &[("en-US", ""), ("de-DE", german.as_str())],
    )
    .expect("the words");
    let (ada, _) = Replica::new("ada", Workspace::new(), &[LOCALIZED]);
    ada.host.set_words(crate::words::Toolkit);
    let root = ada.root(APP);
    ada.commit();
    (ada, root)
}

fn shown(view: &ViewInstance) -> Vec<String> {
    texts_props_held(view, WORDS, true)
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect()
}

/// The person now reads `locale`, as the instance tells its window when they change language.
fn speak(view: &mut ViewInstance, locale: &str) {
    I18nManager::set_locale(locale);
    view.person_moved();
}

#[track_caller]
fn says(view: &mut ViewInstance, words: &str) {
    view.poll_patches().unwrap();
    let shown = shown(view);
    assert!(
        shown.iter().any(|text| text == words),
        "the window should read {words:?}: {shown:?}"
    );
}

fn invoke(ada: &Replica, at: &ResourceRef, name: &str) -> Result<InvokeOutcome, String> {
    let meta = ada.host.package(APP).unwrap().meta;
    let outcome = ada
        .host
        .runtime()
        .invoke_action(
            &person("ada"),
            (action_id(&meta, name).as_str(), vec![Value::resource(at)]),
        )
        .map_err(|e| e.to_string());
    ada.commit();
    outcome
}

/// Plural forms come from the catalogue, per language.
#[test]
fn counts_use_each_languages_plural_forms() {
    let (ada, at) = shelf("en-US");
    let mut view = ada.view(APP);
    says(&mut view, "The shelf is empty.");
    invoke(&ada, &at, "add_book").unwrap();
    says(&mut view, "One book on the shelf.");
    invoke(&ada, &at, "add_book").unwrap();
    says(&mut view, "2 books on the shelf.");

    speak(&mut view, "de-DE");
    says(&mut view, "2 Bücher im Regal.");
    invoke(&ada, &at, "remove_book").unwrap();
    says(&mut view, "Ein Buch im Regal.");
    invoke(&ada, &at, "remove_book").unwrap();
    says(&mut view, "Das Regal ist leer.");
}

/// Arguments are placed by the catalogue, and the window changes language where it stands.
#[test]
fn arguments_follow_the_language() {
    let (ada, _) = shelf("en-US");
    let mut view = ada.view(APP);
    says(&mut view, "Welcome!");
    let meta = ada.host.package(APP).unwrap().meta;
    let reader = bound_key(&view, &field_id(&meta, "Shelf", "reader"));
    view.edit(&reader, &Value::text("Ada")).unwrap();
    ada.commit();
    says(&mut view, "Welcome, Ada!");
    speak(&mut view, "de-DE");
    says(&mut view, "Willkommen, Ada!");
    says(&mut view, "Buch hinzufügen");
    says(&mut view, "Dein Name");
}

/// Under the pseudo-locale every message is bracketed and lengthened, so a literal that bypassed
/// the catalogue stands out, and so does a layout that cannot take longer words.
#[test]
fn no_text_bypasses_the_catalogue() {
    let (ada, _) = shelf("en-US");
    I18nManager::set_pseudo_locale(PseudoLocale::Expanded);
    let view = ada.view(APP);
    let shown = shown(&view);
    I18nManager::set_pseudo_locale(PseudoLocale::Off);
    assert!(shown.len() > 5, "{shown:?}");
    let literal: Vec<&String> = shown
        .iter()
        .filter(|text| !text.contains(PSEUDO_OPEN))
        .collect();
    assert!(literal.is_empty(), "not from the catalogue: {literal:?}");
}

/// Taking a book off an empty shelf is refused, and changes nothing.
#[test]
fn the_shelf_cannot_go_below_empty() {
    let (ada, at) = shelf("en-US");
    assert!(!matches!(
        invoke(&ada, &at, "remove_book"),
        Ok(InvokeOutcome::Done(_))
    ));
    assert_eq!(ada.read(&at, "books"), Value::Int(0));
}

/// History says what each action did in the reader's language.
#[test]
fn history_reads_in_the_readers_language() {
    let ada = person("ada");
    let app =
        crate::fixtures::Pane::install_with_ids(&ada, LOCALIZED.0, LOCALIZED.1).rooted("Shelf");
    let s = app.root_value();
    app.call("add_book", vec![s.clone()]);
    app.call("remove_book", vec![s]);
    let english = app.history(app.root(), "en-US", "");
    let german = app.history(app.root(), "de-DE", GERMAN);
    let last = |said: &[String]| said[said.len() - 2..].to_vec();
    let (en, de) = (last(&english), last(&german));
    assert!(en[0].starts_with("Put a book on the shelf"), "{english:?}");
    assert!(
        en[1].starts_with("Took a book off the shelf"),
        "{english:?}"
    );
    assert!(
        de[0].starts_with("Stellte ein Buch ins Regal"),
        "{german:?}"
    );
    assert!(
        de[1].starts_with("Nahm ein Buch aus dem Regal"),
        "{german:?}"
    );
}

/// Every control that causes an effect is bound: to a field or to an action.
#[test]
fn every_control_is_bound() {
    let (ada, _) = shelf("en-US");
    crate::fixtures::every_control_is_bound(&ada.view(APP));
}
