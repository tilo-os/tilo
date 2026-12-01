//! The scratchpad app (`apps/tl/scratchpad/app.tl`) end to end: the one note a workspace keeps,
//! its editor, and the name it takes from its first line.

#[cfg(test)]
mod cases {
    use crate::common::*;
    use tilolang_runtime::rich::RichValue;
    use tilolang_runtime::{EditOutcome, Runtime, Value};

    const SOURCE: &str = concat!(
        include_str!("../../../../apps/tl/scratchpad/app.tl"),
        "\n",
        include_str!("../../../../apps/tl/scratchpad/0001-a-note.scenario.tl"),
        "\n",
        include_str!("../../../../apps/tl/scratchpad/0002-a-long-note.scenario.tl"),
    );

    /// The note, opened on its page, with the editor a person writes in.
    fn opened() -> (
        App,
        Runtime,
        TestAuthority,
        tilolang_runtime::ResourceRef,
        tilolang_runtime::ViewInstance,
    ) {
        let app = App::compile(SOURCE, &[]);
        let auth = TestAuthority::new();
        let rt = Runtime::new(device_store(), auth.clone()).unwrap();
        auth.trust(&app.load(&rt));
        let n = rt.create_root("Note").unwrap();
        let view = rt
            .open_view(&me(), &app.view("note_page"), vec![Value::resource(&n)])
            .unwrap();
        (app, rt, auth, n, view)
    }

    tilo_test_env::scenario! {
        fn the_scratchpad_is_one_note_its_editor_writes;

        phase a_new_note_opens_empty_and_its_editor_takes_what_is_written;
        {
            let (_app, rt, _auth, n, mut view) = opened();
            assert_eq!(rt.read(&n, "body").unwrap(), Value::Rich(RichValue::default()));
            let editors = of_kind(view.tree(), "ui.BlockEditor");
            assert_eq!(editors.len(), 1, "the page is the note's editor:\n{}", dump(view.tree()));
            let body = editors[0].key.clone();
            assert_eq!(
                view.edit(&body, &Value::Rich(RichValue::from_text("Buy stamps."))).unwrap(),
                EditOutcome::Applied
            );
            view.poll_patches().unwrap();
            let Value::Rich(body) = rt.read(&n, "body").unwrap() else {
                panic!("the note's body is rich text");
            };
            let said: Vec<&str> = body.blocks.iter().map(|block| block.text.as_str()).collect();
            assert_eq!(said, ["Buy stamps."]);
            // The system keeps the write: the note's making and its one edit are two versions.
            assert_eq!(rt.versions(&n).unwrap().len(), 2, "the write is one change of the note");
        }

        phase the_note_is_named_by_the_first_line_it_holds;
        {
            let (_app, rt, _auth, n, mut view) = opened();
            // An unwritten note is named as the app is: the root has no line to take one from.
            assert_eq!(rt.title(&n).unwrap(), "Scratchpad");
            let body = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
            view.edit(
                &body,
                &Value::Rich(RichValue::from_text(
                    "Notes for Thursday\n\nPick up the printed tickets before noon.",
                )),
            )
            .unwrap();
            view.poll_patches().unwrap();
            assert_eq!(rt.title(&n).unwrap(), "Notes for Thursday");
        }
    }

    /// A burst of typing into the note's rich editor is one step of the person's however slowly
    /// the store writes each key: every keystroke says when the person's window took it, and the
    /// run is timed by that, never by the store's own delays between its writes.
    #[test]
    fn a_slow_write_of_each_key_does_not_end_a_rich_notes_burst() {
        let app = App::compile(SOURCE, &[]);
        let auth = TestAuthority::new();
        let store = device_store();
        // The pause is a pause in the person's typing, and the person here types a key each
        // millisecond: a store that spends longer than the pause on each write is no pause.
        store.set_edit_pause(std::time::Duration::from_millis(5));
        let rt = Runtime::new(store.clone(), auth.clone()).unwrap();
        auth.trust(&app.load(&rt));
        let n = rt.create_root("Note").unwrap();
        let view = rt
            .open_view(&me(), &app.view("note_page"), vec![Value::resource(&n)])
            .unwrap();
        let body = of_kind(view.tree(), "ui.BlockEditor")[0].key.clone();
        let taken_at = 1_700_000_000_000;
        let mut text = String::new();
        for (i, letter) in "later".chars().enumerate() {
            text.push(letter);
            let value = Value::Rich(RichValue::from_text(text.as_str()));
            let outcome = view
                .edit_in(
                    &body,
                    &value,
                    None,
                    Some(taken_at + u64::try_from(i).unwrap()),
                )
                .unwrap();
            assert_eq!(outcome, EditOutcome::Applied);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let typed = |rt: &Runtime| match rt.read(&n, "body").unwrap() {
            Value::Rich(rich) => rich.written_text(),
            other => panic!("the note's body is rich text: {other:?}"),
        };
        assert_eq!(typed(&rt), "later");
        assert!(store.undo_last(Some(&me())).unwrap());
        assert_eq!(
            typed(&rt),
            "",
            "one undo takes back the run the person typed, not the store's delays between its \
             writes"
        );
    }

    #[test]
    fn the_scenarios_stage_the_sample_note_and_one_long_enough_to_scroll() {
        let app = App::compile(SOURCE, &[]);
        let names: Vec<&str> = app
            .meta()
            .scenarios
            .iter()
            .map(|scenario| scenario.name.as_str())
            .collect();
        assert_eq!(names, ["a note", "a long note"]);
    }
}
