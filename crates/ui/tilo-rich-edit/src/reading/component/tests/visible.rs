use super::*;
use tilo_ui_base::synthetic_input::named_key;

fn passage() -> String {
    (0..100)
        .map(|i| format!("café{i:02}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn turning_through_one_paragraph_reads_each_word_once() {
    let source = passage();
    for (mode, width) in [(ReadingMode::Paged, 240.0), (ReadingMode::TwoUp, 528.0)] {
        let (mut book, _) = reader(&source, None);
        book.mode = mode;
        lay_out(&mut book, width, 150.0).unwrap();
        assert!(book.page_count() > 2);
        let mut spoken = Vec::new();
        for page in 0..book.page_count() {
            if page != 0 {
                dispatch(&mut book, &named_key(NamedKey::ArrowRight));
            }
            let doc = book.accessibility().unwrap();
            let children = doc
                .children
                .iter()
                .map(|n| n.name.as_deref().unwrap())
                .collect::<Vec<_>>();
            let name = doc.name.unwrap();
            assert_eq!(name, children.join(" "));
            spoken.push(name);
        }
        assert_eq!(spoken.join(" "), source);
    }
}

#[test]
fn each_side_of_a_spread_has_its_own_text_and_target() {
    let (mut book, _) = reader(&passage(), None);
    book.mode = ReadingMode::TwoUp;
    lay_out(&mut book, 528.0, 150.0).unwrap();
    let node = book.accessibility().unwrap();
    assert_eq!(node.children.len(), 2);
    assert_ne!(node.children[0].name, node.children[1].name);
    let left = book.synthetic_accessibility_rect(&[0]).unwrap();
    let right = book.synthetic_accessibility_rect(&[1]).unwrap();
    assert!(left.x1 <= 240.0 && right.x0 >= 288.0);
    assert!(book.word_at((264.0, 12.0).into()).is_none());
    for (child, rect) in node.children.iter().zip([left, right]) {
        let band = book.word_at((rect.x0 + 4.0, rect.y0 + 4.0).into()).unwrap();
        let word = passage()
            .chars()
            .skip(band.start)
            .take(band.end - band.start)
            .collect::<String>();
        assert!(child.name.as_deref().unwrap().starts_with(&word));
    }
}

#[test]
fn scrolling_changes_the_exposed_passage() {
    let (mut book, _) = reader(&passage(), None);
    book.mode = ReadingMode::Continuous;
    lay_out(&mut book, 240.0, 150.0).unwrap();
    let first = book.accessibility().unwrap().name.unwrap();
    assert!(first.starts_with("café00") && !first.contains("café99"));
    book.scroll_to(1.0);
    let last = book.accessibility().unwrap().name.unwrap();
    assert!(last.ends_with("café99") && !last.contains("café00"));
}

#[test]
fn author_line_breaks_survive_in_spoken_text() {
    let lines = "Étoiles du soir\nLumières sur la mer";
    let (mut book, _) = reader(lines, None);
    lay_out(&mut book, 480.0, 320.0).unwrap();
    assert_eq!(book.accessibility().unwrap().name.as_deref(), Some(lines));
}
