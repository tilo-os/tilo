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

/// What restoring `n` to `version` would change: the version it heard, how many resources
/// differ from it, and how many heads of its documents it pinned.
action looked(n: Note, version: Text) -> List<Text> {
    let review = review_restore(n, version)
    [review.version, "{review.paths.len()}", "{review.heads.len()}"]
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

        /// What the app's `looked` action answers of a review of `note` at `version`: the
        /// version, the count of differing resources, and the count of heads.
        fn looked(&self, note: &ResourceRef, version: &str) -> (String, String, String) {
            let texts =
                texts_of(self.call("looked", vec![Value::resource(note), Value::text(version)]));
            (texts[0].clone(), texts[1].clone(), texts[2].clone())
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
