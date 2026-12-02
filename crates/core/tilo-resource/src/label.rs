//! The words the resource model derives itself: a parameter's title and a kind's noun.
//!
//! What a person calls a kind, a declaration's word and the host's catalogue lookup that reads
//! them are `tilo-label`'s, below the model so that both the model and the toolkit read a
//! catalogue without either reaching the other. This module re-exports that contract
//! (`tilo_resource::label::…`) and adds the two readings that need the model's own types.

use tilo_actions::Noun;

pub use tilo_actions::{message_key, noun_key};
pub use tilo_label::*;
pub use tilo_label::{declared_catalogue, declared_names};

/// `params`, each called what the catalogue of `word` calls it where it
/// holds a word for it: the action's own (`<action key>-<param>`), else the
/// one every action of `scope` (an operation or a kind) shares
/// (`<scope>-<param>`). A parameter neither names keeps its schema as it is.
#[must_use]
pub fn titled(
    word: &Word,
    scope: &str,
    params: Vec<tilo_actions::ActionParam>,
) -> Vec<tilo_actions::ActionParam> {
    let scope = message_key(scope);
    params
        .into_iter()
        .map(|param| {
            let name = message_key(param.name.as_ref());
            let title = word_of(word.catalogue, &format!("{}-{name}", word.key))
                .or_else(|| word_of(word.catalogue, &format!("{scope}-{name}")));
            match title {
                Some(title) => param.described(title),
                None => param,
            }
        })
        .collect()
}

/// The noun `derived` for the type of `kind`, in the person's language: the
/// catalogue's message for it, one and several, where one of theirs holds
/// it, `derived` otherwise. A kind's noun is code's to derive and the
/// catalogue's to refine, never a list of irregulars in code.
#[must_use]
pub fn localized_noun(kind: &str, derived: tilo_actions::Noun) -> tilo_actions::Noun {
    let (one, many) = noun_words(&noun_key(kind), derived.one, derived.many);
    Noun { one, many }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_refines_its_noun_from_its_entry_and_keeps_the_derived_one_without_it() {
        install_noun(|key, count| match (key, count) {
            ("notes-note-noun", 1) => Some("notebook".to_owned()),
            ("notes-note-noun", 2) => Some("notebooks".to_owned()),
            _ => None,
        });
        assert_eq!(noun_key("notes.note"), "notes-note-noun");
        assert_eq!(
            localized_noun("notes.note", tilo_actions::Noun::of_type("Note")),
            tilo_actions::Noun::new("notebook", "notebooks"),
            "the catalogue says what the app calls it"
        );
        assert_eq!(
            localized_noun("lock.screen", tilo_actions::Noun::of_type("Screen")),
            tilo_actions::Noun::new("screen", "screens"),
            "a noun no catalogue holds is the derived one"
        );
    }
}
