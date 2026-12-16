//! What restoring a version would change, read before the person confirms it: `review_restore`.
//! It pins the heads of the documents it reads and writes nothing, so a review is read as often
//! as the person asks and the restore is what carries it out.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Value};

    const SOURCE: &str = r#"app so.tilo.review "Review"

type Note {
    title: Text
}

type Board {
    notes: Collection<Note>
}

root Board

default view board for Board

view board(b: Board) {
    ui.Text("Board")
}

action add_note(b: Board, title: Text) -> Note {
    b.notes.insert(Note(title: title))
}

action retitle(n: Note, title: Text) {
    n.title = title
}

/// Why a version is not here, in words: the record it names, and the version.
action gap(n: Note, version: Text) -> Text {
    version_gap(n, version)
}

/// Why History cannot show this kind, in words: empty for a kind that keeps one.
action coverage(r: host.Resource) -> Text {
    history_coverage(r)
}

/// What restoring `n` to `version` would change: the version it heard, how many resources
/// differ from it, and how many heads of its documents it pinned.
action looked(n: Note, version: Text) -> List<Text> {
    let review = review_restore(n, version)
    [review.version, "{review.paths.len()}", "{review.heads.len()}"]
}

/// The restore and the name a person confirms at the window, as controls that hand what they
/// read to the host.
view history(n: Note, version: Text) {
    ui.Button("Restore") {
        on press: restore(review_restore(n, version))
    }
    ui.Button("Name") {
        on press: name_version(n, "First")
    }
}
"#;

    struct Review {
        rt: Runtime,
        app: App,
        board: ResourceRef,
    }

    impl Review {
        fn new() -> Self {
            let app = App::compile(SOURCE, &[]);
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            app.load(&rt);
            let board = rt.create_root("Board").unwrap();
            Self { rt, app, board }
        }

        fn call(&self, action: &str, args: Vec<Value>) -> tilolang_runtime::InvokeOutcome {
            self.rt
                .invoke_action(&me(), (self.app.action(action).as_str(), args))
                .unwrap()
        }

        fn add_note(&self, title: &str) -> ResourceRef {
            returned_ref(self.call(
                "add_note",
                vec![Value::resource(&self.board), Value::text(title)],
            ))
        }

        fn retitle(&self, note: &ResourceRef, title: &str) {
            self.call("retitle", vec![Value::resource(note), Value::text(title)]);
        }

        /// Why the app says the version `version` of `note` is not here, or nothing.
        fn gap(&self, note: &ResourceRef, version: &str) -> String {
            text_of(self.call("gap", vec![Value::resource(note), Value::text(version)]))
        }

        /// What the app's `looked` action answers of a review of `note` at `version`: the
        /// version, the count of differing resources, and the count of heads.
        fn looked(&self, note: &ResourceRef, version: &str) -> (String, String, String) {
            let texts =
                texts_of(self.call("looked", vec![Value::resource(note), Value::text(version)]));
            (texts[0].clone(), texts[1].clone(), texts[2].clone())
        }
    }

    /// The one text `out` answers.
    fn text_of(out: InvokeOutcome) -> String {
        match out {
            InvokeOutcome::Done(Value::Text(text)) => text,
            other => panic!("not a text: {other:?}"),
        }
    }

    fn texts_of(out: InvokeOutcome) -> Vec<String> {
        match out {
            InvokeOutcome::Done(Value::List(items)) => items
                .into_iter()
                .map(|item| match item {
                    Value::Text(text) => text,
                    other => panic!("not a text: {other:?}"),
                })
                .collect(),
            other => panic!("not a list: {other:?}"),
        }
    }

    /// The key of the button labelled `label` in the view's tree.
    fn button(tree: &tilolang_runtime::UiNode, label: &str) -> String {
        tree.of_kind("ui.Button")
            .into_iter()
            .find(|node| node.props.get("label").and_then(Value::as_text) == Some(label))
            .unwrap_or_else(|| panic!("no button {label}"))
            .key
            .clone()
    }

    /// A window's bar opens History as a view written over the system's (`std.history`), whose
    /// states std declares: it shows the steps of what the window shows, with the field a person
    /// names the version in bound to std's own state.
    #[test]
    fn a_windows_history_shows_over_the_systems_view() {
        let view = Review::new();
        let note = view.add_note("Groceries");
        view.retitle(&note, "Shopping");
        let history = view
            .rt
            .open_written_view(
                &me(),
                "view history(of: host.Resource) {\n    std.history(of)\n}\n",
                &me(),
                vec![Value::resource(&note)],
            )
            .unwrap();
        let tree = history.tree();
        assert!(
            tree.of_kind("ui.Section").iter().any(|node| {
                node.props.get("title").and_then(Value::as_text) == Some("tilolang-history-of")
            }),
            "the window's History shows: {tree:?}"
        );
        assert!(
            tree.of_kind("ui.TextInput").iter().any(|node| {
                node.props.get("placeholder").and_then(Value::as_text)
                    == Some("tilolang-history-name-placeholder")
            }),
            "it offers to name the version the note stands at"
        );
    }

    #[test]
    fn history_says_what_it_can_show_in_words() {
        let view = Review::new();
        let note = view.add_note("Groceries");
        let versions = view.rt.versions(&note).unwrap();
        let made = versions[0].change.clone();

        // A version the record holds is here; one it does not says why.
        assert_eq!(view.gap(&note, &made), "", "the making is in the record");
        let missing = view.gap(&note, "0000000");
        assert!(!missing.is_empty(), "a version the record lacks says why");

        // A kind that keeps no history is classified so, in words, never as an empty history:
        // another app's resource names its own history, which this device does not keep.
        let foreign = Value::Ref(tilolang_runtime::RefValue {
            target: std::rc::Rc::new(ResourceRef {
                doc: "r1".to_owned(),
                item: None,
                ty: "so.tilo.other#Thing".to_owned(),
            }),
            author: None,
        });
        let said = text_of(view.call("coverage", vec![foreign]));
        assert_eq!(said, "this kind keeps no history");
        // And a kind that keeps one says nothing: there is nothing to explain.
        let own = text_of(view.call("coverage", vec![Value::resource(&note)]));
        assert_eq!(own, "");
    }

    #[test]
    fn a_restore_and_a_name_hand_the_host_the_resource_they_are_about() {
        let view = Review::new();
        let note = view.add_note("Groceries");
        view.retitle(&note, "Shopping");
        let versions = view.rt.versions(&note).unwrap();
        let made = versions[0].change.clone();
        let mut window = view
            .rt
            .open_view(
                &me(),
                &view.app.view("history"),
                vec![Value::resource(&note), Value::text(&made)],
            )
            .unwrap();

        // The name a control sends names the version the note stands at; it writes nothing
        // itself, and the window hands the host the resource it is about.
        let name = button(window.tree(), "Name");
        window.press(&name).unwrap();
        assert_eq!(
            window.poll_events(),
            vec![tilolang_runtime::ViewEvent::NameVersion {
                target: note.clone(),
                name: "First".to_owned(),
            }],
            "the name is the host's to carry out, on the note"
        );
        assert_eq!(
            view.rt.versions(&note).unwrap(),
            versions,
            "a press wrote nothing"
        );

        // The restore carries the version, the heads the review pinned, and the path that
        // differs: the note alone.
        let restore = button(window.tree(), "Restore");
        window.press(&restore).unwrap();
        match window.poll_events().as_slice() {
            [
                tilolang_runtime::ViewEvent::Restore {
                    target,
                    version,
                    heads,
                    paths,
                },
            ] => {
                assert_eq!(target, &note);
                assert_eq!(version, &made);
                assert_eq!(
                    heads.len(),
                    1,
                    "the document's one head is pinned: {heads:?}"
                );
                assert_eq!(paths, &vec![note.id_string()], "the note is what differs");
            }
            other => panic!("a restore was asked of the host: {other:?}"),
        }
        assert_eq!(view.rt.versions(&note).unwrap(), versions);
    }

    #[test]
    fn a_review_names_the_version_pins_its_heads_and_writes_nothing() {
        let view = Review::new();
        let note = view.add_note("Groceries");
        view.retitle(&note, "Shopping");
        let versions = view.rt.versions(&note).unwrap();
        assert_eq!(versions.len(), 2, "a making and a change: {versions:?}");
        let made = versions[0].change.clone();
        let now = versions[1].change.clone();
        let before = view.rt.versions(&note).unwrap();

        // Read against the making: the note differs from it, and the document's one head is
        // pinned. Reading wrote nothing.
        let (version, differing, heads) = view.looked(&note, &made);
        assert_eq!(version, made, "the review names the version it read");
        assert_eq!(differing, "1", "the note differs from its making");
        assert_eq!(heads, "1", "the document's head is pinned");
        assert_eq!(
            view.rt.versions(&note).unwrap(),
            before,
            "a review writes nothing"
        );

        // Read against the version it stands at: nothing differs, and the heads stay pinned.
        let (version, differing, heads) = view.looked(&note, &now);
        assert_eq!(version, now);
        assert_eq!(differing, "0", "the note is the version it read");
        assert_eq!(heads, "1");

        // Another change moves the document: a review read before it pinned the heads it held
        // then, and reading again pins the ones it holds now.
        let pinned = before.last().unwrap().change.clone();
        view.retitle(&note, "Weekly shop");
        let after = view.rt.versions(&note).unwrap();
        assert_eq!(after.len(), 3);
        let (_, differing, _) = view.looked(&note, &pinned);
        assert_eq!(
            differing, "1",
            "the note differs from the version before the last change"
        );
    }
}
