//! What one keystroke in a rich text costs the store: the merge a writer sends for one character
//! typed in a marked paragraph, in a paragraph of 5,000 characters with 200 marks and in a
//! document of 200 such paragraphs. The writer hands over the whole text each time, as a rich
//! text field does; the store writes only what changed. Prints the median per keystroke.
//!
//! Measure with:
//!
//!     cargo bench -p tilo-resource-store --bench keystroke

#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    clippy::print_stdout,
    reason = "a measurement prints what it counted"
)]
#![expect(
    clippy::expect_used,
    reason = "a benchmark fixture fails rather than measure a half-written store"
)]

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use collab_types::store::Resource;
use collab_types::store::wire::{Command, Edit};
use serde_json::{Value as Json, json};
use tilo_resource_store::wire::write;
use tilo_resource_store::{Stamp, Store};

const KIND: &str = "Note";
const CHARS: usize = 5_000;
const MARKS: usize = 200;

/// One paragraph: its words, and its marks as `(start, end, name)`.
#[derive(Clone)]
struct Paragraph {
    text: Vec<char>,
    marks: Vec<(usize, usize, &'static str)>,
}

impl Paragraph {
    fn new() -> Self {
        let words = "the quick brown fox jumps over the lazy dog ";
        let text: Vec<char> = words.chars().cycle().take(CHARS).collect();
        let step = CHARS / MARKS;
        let marks = (0..MARKS)
            .map(|n| {
                let start = n * step;
                (
                    start,
                    start + step / 2,
                    if n % 2 == 0 { "strong" } else { "em" },
                )
            })
            .collect();
        Self { text, marks }
    }

    /// One character typed at `at`, as the editor hands it over: the marks after it move on by
    /// one, and one it is typed inside of takes it in.
    fn type_at(&mut self, at: usize) {
        self.text.insert(at, 'x');
        for (start, end, _) in &mut self.marks {
            if *start >= at {
                *start += 1;
                *end += 1;
            } else if *end > at {
                *end += 1;
            }
        }
    }

    fn json(&self) -> Json {
        json!({
            "id": "",
            "kind": "paragraph",
            "text": self.text.iter().collect::<String>(),
            "marks": self.marks.iter().map(|(start, end, name)| json!({
                "start": start, "end": end, "name": name, "value": true,
            })).collect::<Vec<_>>(),
        })
    }
}

/// The body the writer hands over: every paragraph, as a rich text field writes it.
fn body(paragraphs: &[Paragraph]) -> Json {
    json!({"blocks": paragraphs.iter().map(Paragraph::json).collect::<Vec<_>>()})
}

fn merge(store: &mut Store, body: Json) {
    write(
        store,
        Command::Edit {
            kind: KIND.to_owned(),
            id: "a".to_owned(),
            edits: vec![Edit::Merge {
                field: "body".to_owned(),
                value: body,
                texts: vec!["text".to_owned()],
            }],
            stamp: Stamp::default(),
        },
    )
    .expect("a keystroke is written");
}

/// The median time of a keystroke typed `repeats` times in the middle of paragraph `typed` of a
/// document of `count` paragraphs.
fn keystrokes(count: usize, repeats: usize) -> Duration {
    let mut store = Store::new("bench");
    store
        .put(
            KIND,
            "a",
            Resource {
                readers: "members".to_owned(),
                parent: None,
                order: None,
                fields: BTreeMap::new(),
                read: None,
            },
            &Stamp::default(),
        )
        .expect("the note is made");
    let mut paragraphs = vec![Paragraph::new(); count];
    merge(&mut store, body(&paragraphs));
    let typed = count / 2;
    let mut times = Vec::with_capacity(repeats);
    for n in 0..repeats {
        paragraphs
            .get_mut(typed)
            .expect("the typed paragraph")
            .type_at(CHARS / 2 + n);
        let body = body(&paragraphs);
        let start = Instant::now();
        merge(&mut store, body);
        times.push(start.elapsed());
    }
    times.sort();
    *times.get(times.len() / 2).expect("a keystroke was timed")
}

fn main() {
    let one = keystrokes(1, 200);
    println!(
        "one paragraph ({CHARS} characters, {MARKS} marks): {one:?} a keystroke (median of 200)"
    );
    let document = keystrokes(200, 30);
    println!("200 such paragraphs: {document:?} a keystroke (median of 30)");
}
