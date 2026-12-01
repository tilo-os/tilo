//! The rich-text gestures a window sends, as the app takes them: each field's value as the
//! window's last gesture of it left it, so a gesture sent as the words it spliced
//! ([`ToApp::SpliceRich`]) reads as the whole gesture it is, and a run of them waiting for the app
//! is taken as one change.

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
                taken_at,
            } => {
                self.0
                    .insert((level, target.clone(), key.clone()), edits.now.clone());
                Ok(ToApp::EditRich {
                    level,
                    target,
                    key,
                    edits,
                    gesture,
                    taken_at,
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
                taken_at,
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
                    taken_at,
                })
            }
            other => Ok(other),
        }
    }

    /// `messages`, each with how many of the window's gestures it stands for: a run of rich
    /// gestures of one field, each going on from the one before, is one gesture from the first
    /// one's value to the last one's, so an app catching up on a burst of typing takes it as one
    /// change rather than replaying every key. A run of presses the device signed is one run too
    /// where they are one member's ([`ToApp::Serving`]): it serves the first of them. A splice
    /// that does not resolve is left as it came, for its refusal to be said.
    pub(super) fn coalesced(&mut self, messages: Vec<ToApp>) -> Vec<(ToApp, u64)> {
        let mut out: Vec<(ToApp, u64)> = Vec::with_capacity(messages.len());
        let mut messages: Vec<Option<ToApp>> = messages.into_iter().map(Some).collect();
        let mut at = 0_usize;
        while let Some(message) = messages.get_mut(at).and_then(Option::take) {
            at = at.saturating_add(1);
            if !matches!(message, ToApp::EditRich { .. } | ToApp::SpliceRich { .. }) {
                out.push((message, 1));
                continue;
            }
            let Ok(ToApp::EditRich {
                level,
                target,
                key,
                edits,
                gesture,
                taken_at,
            }) = self.resolve(message.clone())
            else {
                out.push((message, 1));
                continue;
            };
            // The member the presses are signed for, when the device signs them: the run goes on
            // over the next press's signature only when it is the same member's.
            let signed = out.last().and_then(|(before, _)| match before {
                ToApp::Serving { call, invoker } if !call.is_empty() => invoker.clone(),
                _ => None,
            });
            let mut run = Run {
                field: (level, target, key),
                edits,
                gesture,
                taken_at,
                count: 1,
            };
            let mut after = Vec::new();
            while let Some((told, next_at)) = run.next(&messages, at, signed.as_ref()) {
                let Some(next) = messages.get_mut(next_at).and_then(Option::take) else {
                    break;
                };
                // What the window told of itself between two keys (where the caret is, the
                // keyboard, an input method) is taken after the run, in the order it came.
                after.extend(
                    messages
                        .get_mut(at..told)
                        .into_iter()
                        .flatten()
                        .filter_map(Option::take),
                );
                at = next_at.saturating_add(1);
                if let Ok(ToApp::EditRich {
                    edits,
                    taken_at: next_at,
                    ..
                }) = self.resolve(next.clone())
                {
                    run.edits.now = edits.now;
                    // The run is taken when the last of its keys was, not the first.
                    run.taken_at = next_at;
                    run.count = run.count.saturating_add(1);
                } else {
                    // One that does not go on from the run ends it, and is carried out as it
                    // came, for its refusal to be said.
                    after.push(next);
                    break;
                }
            }
            out.push(run.taken());
            out.extend(after.into_iter().map(|message| (message, 1)));
        }
        out
    }
}

/// A run of rich gestures of one field, each going on from the one before: one gesture from the
/// first one's value to the last one's.
struct Run {
    field: Field,
    edits: rich::RichEdits,
    gesture: Option<String>,
    /// When the window took the last of its keys (`ToApp::Splice`'s `taken_at`).
    taken_at: Option<u64>,
    /// How many of the window's gestures it is.
    count: u64,
}

impl Run {
    /// Where the gesture after `at` that goes on from this run stands in `messages`, and where what
    /// the window told of itself before it ends: past that, and past the end of the last press's
    /// signature and the start of the next one's where they are `signed`'s. `None` where the next
    /// gesture is no part of the run, or none comes.
    fn next(
        &self,
        messages: &[Option<ToApp>],
        at: usize,
        signed: Option<&String>,
    ) -> Option<(usize, usize)> {
        let told = messages
            .get(at..)?
            .iter()
            .position(|message| !message.as_ref().is_some_and(tells_of_window))
            .map_or(messages.len(), |past| at.saturating_add(past));
        let resigned = match (messages.get(told), messages.get(told.saturating_add(1))) {
            (
                Some(Some(ToApp::Serving { call: ended, .. })),
                Some(Some(ToApp::Serving { call, invoker })),
            ) => {
                ended.is_empty()
                    && !call.is_empty()
                    && signed.is_some()
                    && invoker.as_ref() == signed
            }
            _ => false,
        };
        let next_at = if resigned {
            told.saturating_add(2)
        } else {
            told
        };
        self.goes_on(messages.get(next_at)?.as_ref()?)
            .then_some((told, next_at))
    }

    /// Whether `message` is a gesture of this run's field, of its kind, going on from it.
    fn goes_on(&self, message: &ToApp) -> bool {
        let (level, target, key) = &self.field;
        let same = |of_level: &Level, of: &ResourceRef, field: &String, part: &Option<String>| {
            (of_level, of, field) == (level, target, key) && *part == self.gesture
        };
        let kind = (self.edits.record, self.edits.accepted);
        match message {
            ToApp::EditRich {
                level,
                target,
                key,
                edits,
                gesture,
                ..
            } => {
                same(level, target, key, gesture)
                    && (edits.record, edits.accepted) == kind
                    && edits.base == self.edits.now
            }
            ToApp::SpliceRich {
                level,
                target,
                key,
                record,
                accepted,
                gesture,
                ..
            } => same(level, target, key, gesture) && (*record, *accepted) == kind,
            _ => false,
        }
    }

    /// The run as the one gesture it is, and how many of the window's it stands for.
    fn taken(self) -> (ToApp, u64) {
        let (level, target, key) = self.field;
        (
            ToApp::EditRich {
                level,
                target,
                key,
                edits: self.edits,
                gesture: self.gesture,
                taken_at: self.taken_at,
            },
            self.count,
        )
    }
}

/// Whether `message` only tells of the window and the person at it, which a run of typing is
/// taken before without changing what either says.
fn tells_of_window(message: &ToApp) -> bool {
    matches!(
        message,
        ToApp::Said(_) | ToApp::Focus { .. } | ToApp::Composing(_) | ToApp::Held(_)
    )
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
            taken_at: None,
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
            taken_at: None,
        }
    }

    fn serving(call: &[u8]) -> ToApp {
        ToApp::Serving {
            call: call.to_vec(),
            invoker: (!call.is_empty()).then(|| "ada".to_owned()),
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

    /// Keys typed while the app was busy are one change from what the field held before the first
    /// to what the last made, counted as every key they were.
    #[test]
    fn a_run_of_typing_is_one_change_counted_as_its_keys() {
        let mut chains = Chains::default();
        let taken = chains.coalesced(vec![
            whole("", "Héllo"),
            ToApp::Said(b"caret".to_vec()),
            typed(5, " w"),
            typed(7, "orld"),
            ToApp::Undo,
            typed(11, "!"),
        ]);
        assert_eq!(taken.len(), 4, "{taken:?}");
        assert_eq!(
            gesture(&taken[0].0),
            (String::new(), "Héllo world".to_owned())
        );
        assert_eq!(taken[0].1, 3);
        assert!(
            matches!(&taken[1], (ToApp::Said(said), 1) if said == b"caret"),
            "what the window told of itself between the keys comes after them"
        );
        assert!(matches!(taken[2], (ToApp::Undo, 1)));
        assert_eq!(
            gesture(&taken[3].0),
            ("Héllo world".to_owned(), "Héllo world!".to_owned())
        );
    }

    /// Presses the device signed, one member's, run on as one change, which serves the first of
    /// them.
    #[test]
    fn a_run_of_signed_typing_is_one_change_serving_its_first_press() {
        let mut chains = Chains::default();
        let taken = chains.coalesced(vec![
            serving(b"1"),
            whole("", "a"),
            serving(b""),
            serving(b"2"),
            typed(1, "b"),
            serving(b""),
        ]);
        let shapes: Vec<String> = taken
            .iter()
            .map(|(message, count)| match message {
                ToApp::Serving { call, .. } => {
                    format!("serving {:?}", String::from_utf8_lossy(call))
                }
                other => format!("{:?} x{count}", gesture(other)),
            })
            .collect();
        assert_eq!(
            shapes,
            [
                "serving \"1\"".to_owned(),
                "(\"\", \"ab\") x2".to_owned(),
                "serving \"\"".to_owned(),
            ]
        );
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
    /// its paragraph's end: it is left as it came, for its refusal to be said, and refused.
    #[test]
    fn a_splice_with_nothing_to_go_on_from_is_refused() {
        let mut chains = Chains::default();
        let taken = chains.coalesced(vec![typed(0, "a")]);
        assert!(matches!(taken.as_slice(), [(ToApp::SpliceRich { .. }, 1)]));
        assert!(chains.resolve(typed(0, "a")).is_err());
        assert!(chains.resolve(whole("", "a")).is_ok());
        assert!(
            chains.resolve(typed(5, "b")).is_err(),
            "past the paragraph's end"
        );
    }
}
