//! The words of the actions every record shares: a record is read, a field is changed, a typed
//! change is applied, and several are applied as one, whatever kind of record it is. Each is
//! named by the catalogue beside this crate in the language this thread reads now.

use crate::label::{Argument, Catalogue, Word};

crate::declared_catalogue!(pub(crate) CATALOGUE);

/// `source`, the catalogue's `key`, in the language this thread reads now: the declared text
/// where no catalogue of the person's holds it, or no process installed one.
pub(crate) fn word(key: &'static str, source: &'static str) -> String {
    Word {
        key,
        source,
        catalogue: Some(&CATALOGUE),
        arguments: Vec::new(),
    }
    .read()
}

/// [`word`], its `{ $kind }` named by the record's label, read in the same language by the
/// record's own catalogue where it holds it ([`crate::label::localized`]).
pub(crate) fn word_of_kind(
    key: &'static str,
    source: &'static str,
    (kind, label, catalogue): (&str, &str, Option<&'static Catalogue>),
) -> String {
    let kind = crate::label::localized(kind, label, catalogue);
    Word {
        key,
        source,
        catalogue: Some(&CATALOGUE),
        arguments: vec![("kind", Argument::from(kind))],
    }
    .read()
}
