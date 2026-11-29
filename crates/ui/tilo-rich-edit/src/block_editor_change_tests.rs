//! What the editor tells a view about the changes a document records: each change's id, whether
//! it removed words, and the words it covers, so a review panel quotes a change before a person
//! answers it.

use tilo_ui_graph::rich::{Attr, Block, Mark as RichMark, RichText};

use crate::block_editor_body::{BodyBinding, Markup};

/// A binding to a field the view writes, over `rich`.
fn bound(rich: RichText) -> tilo_ui_base::component::Bound<RichText> {
    let queue = tilo_ui_base::Intents::<tilo_ui_base::component::Fired>::default();
    tilo_ui_base::component::Bound {
        state: tilo_ui_base::LocalState::new(rich),
        edits: Some(tilo_ui_base::component::Intent::new(
            &queue, "doc", "richtext",
        )),
        ..tilo_ui_base::component::Bound::default()
    }
}

fn paragraph(text: &str, marks: Vec<RichMark>) -> Block {
    Block {
        kind: "paragraph".to_owned(),
        text: text.to_owned(),
        marks,
        attrs: Default::default(),
    }
}

fn marked(start: usize, end: usize, name: &str, id: &str) -> RichMark {
    RichMark {
        start,
        end,
        name: name.to_owned(),
        value: Attr::Text(id.to_owned()),
    }
}

#[test]
fn a_change_is_reported_with_the_words_it_covers() {
    let rich = RichText {
        blocks: vec![paragraph(
            "The first of next month.",
            vec![marked(13, 23, "del", "ada")],
        )],
        ..RichText::default()
    };
    let (body, _) = BodyBinding::of(bound(rich), Default::default(), None, true, Markup::All);
    assert_eq!(
        body.changes(),
        vec![("ada".to_owned(), true, "next month".to_owned())],
        "the deletion is reported with the words it strikes"
    );
}

#[test]
fn one_change_over_two_paragraphs_reads_as_one_entry_with_both_places() {
    let rich = RichText {
        blocks: vec![
            paragraph(
                "The first of next month.",
                vec![marked(13, 23, "del", "ada")],
            ),
            paragraph("Read it twice today.", vec![marked(8, 13, "del", "ada")]),
        ],
        ..RichText::default()
    };
    let (body, _) = BodyBinding::of(bound(rich), Default::default(), None, true, Markup::All);
    assert_eq!(
        body.changes(),
        vec![("ada".to_owned(), true, "next month … twice".to_owned())],
        "one gesture stays one change, with each place it covers"
    );
}
