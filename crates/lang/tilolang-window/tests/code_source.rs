//! The source file handed to Code opens in its editor even in a populated project.

#![allow(clippy::expect_used, clippy::panic, reason = "test assertions")]

mod support;

use support::{packages_of, settle};
use tilo_ui_base::Theme;
use tilolang_runtime::{ResourceRef, Value};
use tilolang_window::{OpenedFile, Opening, Window};

const APP: &str = "so.tilo.code-editor";
const SOURCE: OpenedFile<'static> = OpenedFile {
    name: "walk.rs",
    media: "application/octet-stream",
    bytes: "// café\r\nfn walked_by_files() {}\r\n".as_bytes(),
};

fn editing(window: &Window) -> ResourceRef {
    let tree = window
        .instance
        .detail_tree()
        .or_else(|| window.instance.root_tree())
        .expect("project");
    let (entry, _) = tree
        .first_of_kind("ui.CodeEditor")
        .and_then(|editor| editor.binding.as_ref())
        .and_then(|binding| binding.field())
        .expect("editor bound to a file");
    entry.clone()
}

#[test]
fn opening_source_selects_the_new_entry_and_preserves_the_project() {
    tilo_app_window::i18n::ensure();
    let packages = packages_of("code-editor");
    for (scenario, theme) in [
        (Some("a python project"), Theme::dark()),
        (None, Theme::light()),
    ] {
        let mut opening = Opening::new((1280, 800), theme);
        opening.scenario = scenario;
        opening.open = Some(SOURCE);
        let mut window = Window::open(APP, &packages, opening).expect("open Rust source");
        let host = window.instance.host().expect("instance host");
        let rt = host.runtime();
        let entry = editing(&window);
        assert_eq!(
            rt.read(&entry, "name").expect("name").as_text(),
            Some(SOURCE.name)
        );
        settle(&mut window);
        assert_eq!(editing(&window), entry);
        assert_eq!(
            rt.read(&entry, "language").expect("language").as_text(),
            Some("Rust")
        );
        for field in ["text", "written"] {
            let value = rt.read(&entry, field).expect("file text");
            assert_eq!(
                value.as_text().expect("text").as_bytes(),
                SOURCE.bytes,
                "{field}"
            );
        }
        let project = host.root_of(APP).expect("project");
        let Value::List(files) = rt.read(&project, "files").expect("project entries") else {
            panic!("expected project entries")
        };
        assert_eq!(files.len(), if scenario.is_some() { 4 } else { 1 });
        if scenario.is_some() {
            let original = files
                .iter()
                .find_map(|file| {
                    let Value::Ref(file) = file else { return None };
                    (rt.read(&file.target, "name").expect("name").as_text() == Some("app.py"))
                        .then_some(&file.target)
                })
                .expect("original Python file");
            let previous =
                "def greet(name):\n    return name\n\ndef main():\n    print(greet(\"Tilo\"))\n";
            assert_eq!(
                rt.read(original, "text").expect("text").as_text(),
                Some(previous)
            );
        }
    }
}

#[test]
fn source_with_invalid_text_is_refused() {
    tilo_app_window::i18n::ensure();
    let packages = packages_of("code-editor");
    let mut opening = Opening::new((1280, 800), Theme::light());
    opening.open = Some(OpenedFile {
        bytes: b"\xff",
        ..SOURCE
    });
    let Err(why) = Window::open(APP, &packages, opening) else {
        panic!("opened invalid text")
    };
    assert!(
        why.contains("walk.rs") && why.contains("is not text"),
        "{why}"
    );
}
