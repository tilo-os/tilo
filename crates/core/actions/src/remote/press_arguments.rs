//! The call a person's press makes, as what they saw when they pressed: the action's address,
//! the arguments the drawn view bound to the control, and the fields they typed into.
//!
//! A press is signed as this template and the texts its fields showed, never as a call someone
//! filled in beforehand: whoever decides the call (the device that keeps the record, each device
//! that reads the change later) fills the template with those texts here, in one way, and admits
//! the press for the call that comes out and for no other ([`PressArguments::call`]). A window and
//! a page sign the same shape, and a value the app's process adds at the moment of the press is
//! in neither, so it is no part of what the person pressed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{InvokeArgument, press_call};
use crate::ActionAddress;
use crate::field_type::FieldType;

/// What a press runs, as the person saw it: the action's address and each of its arguments in
/// the order the action declares them, bound by the drawn view ([`PressSlot::Fixed`]) or typed
/// into one of the form's fields ([`PressSlot::Field`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PressArguments {
    /// Where the action the press runs is published.
    pub address: ActionAddress,
    /// The action's arguments, by parameter name, in declared order.
    pub slots: Vec<(String, PressSlot)>,
}

/// One argument of a press's call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PressSlot {
    /// A value the drawn view bound to the control (the row it stands on, a choice it names) or
    /// a default the app's signed surface declares: what the person saw beside the control.
    Fixed(serde_json::Value),
    /// What the person typed into the form's field `key`, read as `ty`.
    Field { key: String, ty: FieldType },
}

/// Why the texts a press showed are no call of its template's.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PressFillError {
    /// The press showed no text for one of its fields.
    #[error("the press showed nothing for its field {0}")]
    Unshown(String),
    /// A field the action needs was left empty.
    #[error("the field {0} is required")]
    Required(String),
    /// A field's text is not a value of its type, as anyone reading it later reads it.
    #[error("the field {key} does not read as {expected}")]
    Unread { key: String, expected: &'static str },
    /// The field's type is one a press's text never stands for: a secret is never signed, and a
    /// value of a structured type is no single text.
    #[error("the field {0} is of a type a press does not carry")]
    Unsigned(String),
}

impl PressArguments {
    /// The argument the press's call carries, its fields filled with `texts`, the text each of
    /// them showed by its key: what the action is given, by parameter name, or nothing when it
    /// takes nothing more.
    ///
    /// # Errors
    /// A field showed no text, a required one is empty, or a text does not read as its field's
    /// type ([`PressFillError`]).
    pub fn fill(&self, texts: &BTreeMap<String, String>) -> Result<InvokeArgument, PressFillError> {
        let mut arguments = serde_json::Map::new();
        for (name, slot) in &self.slots {
            let value = match slot {
                PressSlot::Fixed(value) => value.clone(),
                PressSlot::Field { key, ty } => {
                    let text = texts
                        .get(key)
                        .ok_or_else(|| PressFillError::Unshown(key.clone()))?;
                    read(key, ty, text)?
                }
            };
            arguments.insert(name.clone(), value);
        }
        Ok(if arguments.is_empty() {
            InvokeArgument::None
        } else {
            InvokeArgument::Json(arguments)
        })
    }

    /// The one call the press makes with `texts`, as [`press_call`] hashes it: what a press is
    /// admitted for.
    ///
    /// # Errors
    /// As [`Self::fill`].
    pub fn call(&self, texts: &BTreeMap<String, String>) -> Result<String, PressFillError> {
        Ok(press_call(&self.address, &self.fill(texts)?))
    }
}

/// `text`, typed into the field `key` of type `ty`, as the value it stands for. Read the same
/// wherever and whenever it is read: a day or a moment is one only in its written form, so words
/// that name one relative to now ("tomorrow") are no press's value.
fn read(key: &str, ty: &FieldType, text: &str) -> Result<serde_json::Value, PressFillError> {
    use serde_json::Value;
    let unread = |expected| PressFillError::Unread {
        key: key.to_owned(),
        expected,
    };
    let (ty, optional) = match ty {
        FieldType::Option(inner) => (&**inner, true),
        ty => (ty, false),
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return match ty {
            _ if optional => Ok(Value::Null),
            // A switch that says nothing is off, which is an answer.
            FieldType::Bool => Ok(Value::Bool(false)),
            _ => Err(PressFillError::Required(key.to_owned())),
        };
    }
    Ok(match ty {
        // Text is kept as typed, its spaces too.
        FieldType::Text | FieldType::RichText => Value::String(text.to_owned()),
        FieldType::Any | FieldType::Identifier | FieldType::Resource(_) => {
            Value::String(trimmed.to_owned())
        }
        FieldType::Bool => Value::Bool(trimmed == "true"),
        FieldType::Int => trimmed
            .parse::<i64>()
            .map(Value::from)
            .map_err(|_| unread("a whole number"))?,
        FieldType::Float => trimmed
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .ok_or_else(|| unread("a number"))?,
        FieldType::Date => {
            trimmed
                .parse::<jiff::civil::Date>()
                .map_err(|_| unread("a day"))?;
            Value::String(trimmed.to_owned())
        }
        FieldType::Time => {
            trimmed
                .parse::<jiff::Timestamp>()
                .map_err(|_| unread("a moment"))?;
            Value::String(trimmed.to_owned())
        }
        FieldType::Duration => trimmed
            .parse::<u64>()
            .map(Value::from)
            .map_err(|_| unread("a number of seconds"))?,
        FieldType::Secret
        | FieldType::Actor
        | FieldType::Named(_)
        | FieldType::Json
        | FieldType::Option(_)
        | FieldType::List(_)
        | FieldType::Set(_)
        | FieldType::Collection(_)
        | FieldType::Map(_)
        | FieldType::Union(_)
        | FieldType::Reactions
        | FieldType::Outbox(_) => return Err(PressFillError::Unsigned(key.to_owned())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn add_item() -> PressArguments {
        PressArguments {
            address: ActionAddress::new("tl:so.tilo.passwords", "new item"),
            slots: vec![
                ("v".to_owned(), PressSlot::Fixed(json!("root-vault"))),
                (
                    "title".to_owned(),
                    PressSlot::Field {
                        key: "title".to_owned(),
                        ty: FieldType::Text,
                    },
                ),
            ],
        }
    }

    fn texts(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, text)| ((*key).to_owned(), (*text).to_owned()))
            .collect()
    }

    fn one(ty: FieldType, text: &str) -> Result<serde_json::Value, PressFillError> {
        let press = PressArguments {
            address: ActionAddress::new("tl:so.tilo.tasks", "plan"),
            slots: vec![(
                "value".to_owned(),
                PressSlot::Field {
                    key: "value".to_owned(),
                    ty,
                },
            )],
        };
        press
            .fill(&texts(&[("value", text)]))
            .map(|filled| match filled {
                InvokeArgument::Json(mut arguments) => {
                    arguments.remove("value").unwrap_or_default()
                }
                _ => serde_json::Value::Null,
            })
    }

    /// A form's press is the call its template makes with what the person typed: the same texts
    /// fill the same call, and a word changed is another call.
    #[test]
    fn a_press_is_the_call_its_template_makes_with_the_texts_shown() {
        let press = add_item();
        let typed = texts(&[("title", "Branch mail")]);
        assert_eq!(
            press.fill(&typed).unwrap(),
            InvokeArgument::Json(serde_json::Map::from_iter([
                ("v".to_owned(), json!("root-vault")),
                ("title".to_owned(), json!("Branch mail")),
            ]))
        );
        assert_eq!(
            press.call(&typed).unwrap(),
            press_call(&press.address, &press.fill(&typed).unwrap()),
            "the call a press is admitted for is the hash of what it fills"
        );
        assert_eq!(press.call(&typed), press.call(&typed.clone()));
        assert_ne!(
            press.call(&typed).unwrap(),
            press.call(&texts(&[("title", "Branch mall")])).unwrap(),
            "another text is another call"
        );
        assert_eq!(
            press.fill(&texts(&[])),
            Err(PressFillError::Unshown("title".to_owned())),
            "a press that showed nothing for its field is no call"
        );
        let bare = PressArguments {
            address: ActionAddress::new("tl:so.tilo.passwords", "lock"),
            slots: Vec::new(),
        };
        assert_eq!(bare.fill(&texts(&[])).unwrap(), InvokeArgument::None);
    }

    #[test]
    fn text_is_kept_as_typed_and_needs_saying() {
        assert_eq!(
            one(FieldType::Text, "  two words ").unwrap(),
            json!("  two words ")
        );
        assert_eq!(one(FieldType::RichText, "a *b*").unwrap(), json!("a *b*"));
        assert_eq!(
            one(FieldType::Text, "   "),
            Err(PressFillError::Required("value".to_owned()))
        );
        assert_eq!(
            one(FieldType::Option(Box::new(FieldType::Text)), ""),
            Ok(serde_json::Value::Null),
            "an optional field left empty is none"
        );
        assert_eq!(
            one(FieldType::Identifier, " mailto:ada@branch.example ").unwrap(),
            json!("mailto:ada@branch.example")
        );
        assert_eq!(
            one(FieldType::Resource("note".to_owned()), " note-1 ").unwrap(),
            json!("note-1")
        );
    }

    #[test]
    fn a_switch_says_true_or_is_off() {
        assert_eq!(one(FieldType::Bool, "true").unwrap(), json!(true));
        assert_eq!(one(FieldType::Bool, "false").unwrap(), json!(false));
        assert_eq!(one(FieldType::Bool, "").unwrap(), json!(false));
    }

    #[test]
    fn numbers_read_whole_or_not_at_all() {
        assert_eq!(one(FieldType::Int, " 42 ").unwrap(), json!(42));
        assert!(matches!(
            one(FieldType::Int, "4.2"),
            Err(PressFillError::Unread { .. })
        ));
        assert_eq!(one(FieldType::Float, "4.5").unwrap(), json!(4.5));
        assert!(matches!(
            one(FieldType::Float, "four"),
            Err(PressFillError::Unread { .. })
        ));
        assert_eq!(one(FieldType::Duration, "90").unwrap(), json!(90));
        assert!(
            matches!(
                one(FieldType::Duration, "5m"),
                Err(PressFillError::Unread { .. })
            ),
            "a length of time is a press's value only in seconds"
        );
    }

    /// A day or a moment reads the same whenever it is read: only in its written form.
    #[test]
    fn days_and_moments_are_read_in_their_written_form_only() {
        assert_eq!(
            one(FieldType::Date, "2026-12-01").unwrap(),
            json!("2026-12-01")
        );
        assert!(matches!(
            one(FieldType::Date, "tomorrow"),
            Err(PressFillError::Unread { .. })
        ));
        assert!(matches!(
            one(FieldType::Date, "2026-02-30"),
            Err(PressFillError::Unread { .. })
        ));
        assert_eq!(
            one(FieldType::Time, "2026-12-01T09:30:00Z").unwrap(),
            json!("2026-12-01T09:30:00Z")
        );
        assert!(matches!(
            one(FieldType::Time, "Mon 9:30"),
            Err(PressFillError::Unread { .. })
        ));
    }

    /// A secret is never signed, and a structured value is no single text: a press with one
    /// proves no call.
    #[test]
    fn a_secret_or_a_structured_field_is_no_press_of_its_text() {
        for ty in [
            FieldType::Secret,
            FieldType::Actor,
            FieldType::Named("Tag".to_owned()),
            FieldType::Json,
            FieldType::List(Box::new(FieldType::Text)),
            FieldType::Set(Box::new(FieldType::Text)),
            FieldType::Collection(Box::new(FieldType::Text)),
            FieldType::Map(Box::new(FieldType::Text)),
            FieldType::Union(vec![FieldType::Text, FieldType::Int]),
            FieldType::Reactions,
            FieldType::Outbox(Box::new(FieldType::Text)),
            FieldType::Option(Box::new(FieldType::Option(Box::new(FieldType::Text)))),
        ] {
            assert_eq!(
                one(ty.clone(), "anything"),
                Err(PressFillError::Unsigned("value".to_owned())),
                "{ty:?}"
            );
        }
    }

    #[test]
    fn a_template_travels_as_it_is() {
        let press = add_item();
        let wire = serde_json::to_string(&press).unwrap();
        assert_eq!(
            serde_json::from_str::<PressArguments>(&wire).unwrap(),
            press
        );
    }
}
