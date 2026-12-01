//! The rich-text gestures a window sends, as the app takes them: each field's value as the
//! window's last gesture of it left it, so a gesture sent as the words it spliced
//! ([`ToApp::SpliceRich`]) reads as the whole gesture it is.

use std::collections::HashMap;

use tilo_render_protocol::patch::{Level, ResourceRef, ToApp, Words, rich};

/// The field a rich gesture is of: the level it was made in, the resource and the field's key.
type Field = (Level, ResourceRef, String);

/// Each rich-text field's value as the window's last gesture of it left it: what the window's next
/// gesture of it goes on from.
#[derive(Default)]
pub(super) struct Chains(HashMap<Field, rich::RichText>);

impl Chains {
    /// `message` as the app carries it out: a gesture sent as the words it spliced made whole
    /// again, from the value the window's last gesture of the field left, which it leaves the
    /// field at from now on. Every other message is as it came.
    ///
    /// # Errors
    /// A splice of a field the window sent no gesture of before, or of a place that value lacks:
    /// the window and the app no longer agree on what it holds.
    pub(super) fn resolve(&mut self, message: ToApp) -> Result<ToApp, Words> {
        match message {
            ToApp::EditRich {
                level,
                target,
                key,
                edits,
                gesture,
            } => {
                self.0
                    .insert((level, target.clone(), key.clone()), edits.now.clone());
                Ok(ToApp::EditRich {
                    level,
                    target,
                    key,
                    edits,
                    gesture,
                })
            }
            ToApp::SpliceRich {
                level,
                target,
                key,
                block,
                at,
                delete,
                insert,
                marks,
                record,
                accepted,
                gesture,
            } => {
                let field = (level, target, key);
                let Some(held) = self.0.get_mut(&field) else {
                    return Err(lost());
                };
                let base = held.clone();
                let paragraph = usize::try_from(block)
                    .ok()
                    .and_then(|block| held.blocks.get_mut(block))
                    .ok_or_else(lost)?;
                let text = spliced(&paragraph.text, at, delete, &insert).ok_or_else(lost)?;
                paragraph.text = text;
                paragraph.marks = marks;
                let now = held.clone();
                let (level, target, key) = field;
                Ok(ToApp::EditRich {
                    level,
                    target,
                    key,
                    edits: rich::RichEdits {
                        base,
                        now,
                        record,
                        accepted,
                    },
                    gesture,
                })
            }
            other => Ok(other),
        }
    }
}

/// What the window is told of a splice that does not resolve.
fn lost() -> Words {
    Words::Plain("the window's typing went on from text the app does not hold".to_owned())
}

/// `text` with the `delete` characters at character `at` given way to `insert`; `None` where
/// `text` has no such characters.
fn spliced(text: &str, at: u32, delete: u32, insert: &str) -> Option<String> {
    let at = usize::try_from(at).ok()?;
    let delete = usize::try_from(delete).ok()?;
    let byte = |chars: usize| {
        text.char_indices()
            .map(|(byte, _)| byte)
            .chain(std::iter::once(text.len()))
            .nth(chars)
    };
    let start = byte(at)?;
    let end = byte(at.checked_add(delete)?)?;
    let mut out = String::with_capacity(text.len().saturating_add(insert.len()));
    out.push_str(text.get(..start)?);
    out.push_str(insert);
    out.push_str(text.get(end..)?);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note() -> ResourceRef {
        ResourceRef {
            id: "doc/notes:a".to_owned(),
            ty: "notes.Note".to_owned(),
        }
    }

    fn paragraph(text: &str) -> rich::RichText {
        rich::RichText {
            blocks: vec![rich::Block {
                kind: "paragraph".to_owned(),
                text: text.to_owned(),
                ..rich::Block::default()
            }],
            ..rich::RichText::default()
        }
    }

    fn whole(base: &str, now: &str) -> ToApp {
        ToApp::EditRich {
            level: Level::Root,
            target: note(),
            key: "body".to_owned(),
            edits: rich::RichEdits {
                base: paragraph(base),
                now: paragraph(now),
                record: false,
                accepted: false,
            },
            gesture: None,
        }
    }

    fn typed(at: u32, insert: &str) -> ToApp {
        ToApp::SpliceRich {
            level: Level::Root,
            target: note(),
            key: "body".to_owned(),
            block: 0,
            at,
            delete: 0,
            insert: insert.to_owned(),
            marks: Vec::new(),
            record: false,
            accepted: false,
            gesture: None,
        }
    }

    fn gesture(message: &ToApp) -> (String, String) {
        match message {
            ToApp::EditRich { edits, .. } => (
                edits.base.blocks[0].text.clone(),
                edits.now.blocks[0].text.clone(),
            ),
            other => panic!("a gesture: {other:?}"),
        }
    }

    /// A splice goes on from the value the field's last gesture made, in characters: it is
    /// that whole gesture, and the next one goes on from what it made.
    #[test]
    fn a_splice_is_the_gesture_from_what_the_last_one_made() {
        let mut chains = Chains::default();
        let first = chains.resolve(whole("", "Héllo")).expect("a whole gesture");
        assert_eq!(gesture(&first), (String::new(), "Héllo".to_owned()));
        let typed_on = chains.resolve(typed(5, " world")).expect("a splice");
        assert_eq!(
            gesture(&typed_on),
            ("Héllo".to_owned(), "Héllo world".to_owned())
        );
        let again = chains.resolve(typed(11, "!")).expect("a splice");
        assert_eq!(
            gesture(&again),
            ("Héllo world".to_owned(), "Héllo world!".to_owned())
        );
    }

    /// A splice of a field the window sent nothing of before cannot be placed, nor one past
    /// its paragraph's end: it is refused.
    #[test]
    fn a_splice_with_nothing_to_go_on_from_is_refused() {
        let mut chains = Chains::default();
        assert!(chains.resolve(typed(0, "a")).is_err());
        assert!(chains.resolve(whole("", "a")).is_ok());
        assert!(
            chains.resolve(typed(5, "b")).is_err(),
            "past the paragraph's end"
        );
    }
}
