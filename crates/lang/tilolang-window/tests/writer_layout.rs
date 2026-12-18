//! A short Writer window leaves the first line above the status band when opening a file.

#![allow(clippy::expect_used, reason = "test assertions")]

mod support;

use tilo_ui_base::{
    Theme,
    accesskit::{Node, Role},
};
use tilolang_window::{OpenedFile, Opening, Window};

#[test]
fn a_short_read_only_window_shows_the_warning_and_the_first_line() {
    let packages = support::packages_of("word-processor");
    tilo_app_window::i18n::ensure();
    for theme in [Theme::light(), Theme::dark()] {
        let mut opening = Opening::new((624, 490), theme);
        opening.open = Some(OpenedFile {
            name: "Note.rtf",
            media: "application/rtf",
            bytes: br"{\rtf1\ansi A short note.}",
        });
        let mut window = Window::open("so.tilo.word-processor", &packages, opening)
            .expect("Writer opens the note");
        support::settle(&mut window);

        let nodes = window.harness.a11y_nodes();
        let bounds = |role, name: &str| {
            nodes
                .iter()
                .map(|(_, node)| node)
                .find(|node| {
                    !node.is_hidden()
                        && node.role() == role
                        && node.label().or_else(|| node.value()) == Some(name)
                })
                .and_then(Node::bounds)
                .expect("visible document element")
        };
        let warning = bounds(Role::Group, "This document is open to view only");
        let title = bounds(Role::TextInput, "Title");
        let reaction = bounds(Role::Button, "Add reaction");
        let line = bounds(Role::TextRun, "A short note.");
        let zoom = bounds(Role::Button, "Zoom out");
        assert!(warning.y0 >= 0.0 && warning.y1 <= title.y0);
        assert!(title.y1 <= reaction.y0 && reaction.y1 <= line.y0);
        assert!(
            line.y1 <= zoom.y0,
            "first line {line:?}, status band control {zoom:?}"
        );
    }
}
