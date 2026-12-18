//! Writer opens the recording setting the file was saved with, even before any edits were made.

#![allow(clippy::expect_used, clippy::panic, reason = "test assertions")]

mod support;

use tilo_ui_base::Theme;
use tilolang_runtime::{Actor, InvokeOutcome, Value, blob::FileValue, ids::MemberId};
use tilolang_tilo::instance::Platform;
use tilolang_window::{OpenedFile, Opening, Window};

const WRITER: &str = "so.tilo.word-processor";
const SIZE: (u32, u32) = (624, 490);

#[test]
fn writer_reads_recording_from_the_opened_document() {
    let packages = support::packages_of("word-processor");
    let window = support::open_app(WRITER, &packages, SIZE, Theme::light());
    let host = window.instance.host().expect("Writer started");
    let doc = host.root_of(WRITER).expect("document");
    let package = host.package(WRITER).expect("Writer loaded");
    let call = |name: &str, arg: Value| {
        let action = package.meta.action_named(name).expect("Writer action");
        match host.runtime().invoke_action(
            &Actor::from(MemberId::person(support::PERSON)),
            (action.id.as_str(), vec![Value::resource(&doc), arg]),
        ) {
            Ok(InvokeOutcome::Done(value)) => value,
            other => panic!("{name}: {other:?}"),
        }
    };
    let check = |file: OpenedFile<'_>, recording: bool| {
        let mut opening = Opening::new(SIZE, Theme::light());
        opening.open = Some(file);
        let mut reader = Window::open(WRITER, &packages, opening).expect("Writer opens");
        support::settle(&mut reader);
        let host = reader.instance.host().expect("reader started");
        let page = host.root_of(WRITER).expect("opened document");
        let read = |field| host.runtime().read(&page, field).expect("document field");
        assert_eq!(read("notice"), Value::text(""), "{}", file.name);
        assert_eq!(read("source_name"), Value::text(file.name));
        assert_eq!(
            read("record_changes"),
            Value::Bool(recording),
            "{}",
            file.name
        );
        assert_eq!(
            support::shows(&reader, "Recording changes"),
            recording,
            "{}",
            file.name
        );
    };

    check(
        OpenedFile {
            name: "walk.rtf",
            media: "application/rtf",
            bytes: br"{\rtf1\ansi Writer walked this file}",
        },
        false,
    );

    call("replace_body", Value::text("A draft."));
    for recording in [false, true] {
        call("set_recording", Value::Bool(recording));
        for format in ["docx", "odt"] {
            let Value::File(file) = call("export_document", Value::text(format)) else {
                panic!("expected a {format} file");
            };
            let bytes = packages.read_content(&file.hash).expect("exported bytes");
            check(
                OpenedFile {
                    name: &file.name,
                    media: &file.media,
                    bytes: &bytes,
                },
                recording,
            );
        }
    }

    // An unavailable file reports why it could not open and leaves the current draft alone.
    let missing = FileValue::new("Missing.rtf", "application/rtf", 10, "0".repeat(64));
    call("open_document", Value::file(missing));
    let read = |field| host.runtime().read(&doc, field).expect("document field");
    assert!(matches!(read("notice"), Value::Text(why) if why.contains("Missing.rtf")));
    assert_eq!(read("record_changes"), Value::Bool(true));
    assert!(matches!(read("body"), Value::Rich(body) if body.written_text() == "A draft."));
}
