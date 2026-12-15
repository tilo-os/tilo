//! `RichText`: tilo-doc's rich text as a tilolang type, with references to people and
//! resources, merged by splices and marks.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::rich::{Reference, RichValue};
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Value};

    const SOURCE: &str = include_str!("../../tilolang/tests/fixtures/richtext.tl");

    struct Workspace {
        rt: Runtime,
        app: App,
        board: ResourceRef,
    }

    impl Workspace {
        fn on(store: &ResourceStore, board: Option<&ResourceRef>) -> Self {
            // Every replica runs the same compiled package, as every device does.
            thread_local! {
                static COMPILED: App = App::compile(SOURCE, &[]);
            }
            let app = COMPILED.with(Clone::clone);
            let rt = Runtime::new(store.clone(), TestAuthority::new()).unwrap();
            app.load(&rt);
            let board = board
                .cloned()
                .unwrap_or_else(|| rt.create("Board").unwrap());
            Self { rt, app, board }
        }

        fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action(action);
            self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap()
        }

        fn done(&self, action: &str, args: Vec<Value>) -> Value {
            match self.call(action, args) {
                InvokeOutcome::Done(v) => v,
                other => panic!("{action}: {other:?}"),
            }
        }

        fn task(&self, title: &str) -> ResourceRef {
            returned_ref(self.call(
                "add_task",
                vec![Value::resource(&self.board), Value::text(title)],
            ))
        }

        fn say_text(&self, text: &str) -> ResourceRef {
            returned_ref(self.call(
                "say_text",
                vec![Value::resource(&self.board), Value::text(text)],
            ))
        }

        fn body(&self, post: &ResourceRef) -> RichValue {
            match self.rt.read(post, "body").unwrap() {
                Value::Rich(r) => r,
                other => panic!("body reads as {other:?}"),
            }
        }

        fn int(&self, action: &str, post: &ResourceRef) -> i64 {
            match self.done(action, vec![Value::resource(post)]) {
                Value::Int(i) => i,
                Value::Opt(Some(v)) => v.as_int().unwrap(),
                other => panic!("{action} answered {other:?}"),
            }
        }
    }

    #[test]
    fn search_reports_each_occurrence_in_original_characters() {
        let w = Workspace::on(&ResourceStore::in_memory(), None);
        let post = w.say_text("İ 🐈 Café CAFÉ\nCafé");
        let matches = |words: &str| {
            w.done(
                "matches_in",
                vec![Value::resource(&post), Value::text(words)],
            )
        };
        let span = |block, start, end| {
            Value::List(vec![Value::Int(block), Value::Int(start), Value::Int(end)])
        };
        assert_eq!(
            matches("café"),
            Value::List(vec![span(0, 4, 8), span(0, 9, 13), span(1, 0, 4)])
        );
        assert_eq!(matches("i\u{307}"), Value::List(vec![span(0, 0, 1)]));
        assert_eq!(matches(""), Value::List(vec![]));
        assert_eq!(matches("É\nC"), Value::List(vec![]));
    }

    /// The document an HTML text says: its paragraphs and links read, and no script or style of
    /// it part of the text. The pictures it names are the sources they name, kept where they were
    /// named until someone brings them in.
    #[test]
    fn an_html_text_reads_as_the_document_it_says() {
        let store = ResourceStore::in_memory();
        let w = Workspace::on(&store, None);
        let made = w.call(
            "post_html",
            vec![
                Value::resource(&w.board),
                Value::text(
                    "<p>Hello <strong>Ada</strong>,</p>\
                     <p>The <a href=\"https://tilo.sh\">plan</a> is ready.</p>\
                     <img src=\"https://pictures.example/lighthouse.png\" alt=\"the lighthouse\">\
                     <script>alert('secret words')</script><style>p { color: red; }</style>",
                ),
            ],
        );
        let InvokeOutcome::Done(Value::Ref(post)) = made else {
            panic!("post_html answered {made:?}");
        };
        let post = (*post.target).clone();
        let body = w.body(&post);
        let text = body.written_text();
        assert!(
            text.contains("Hello Ada,") && text.contains("The plan is ready."),
            "the document's words are its paragraphs: {text}"
        );
        assert!(
            !text.contains("secret words") && !text.contains("color:red"),
            "nothing a script or a style says is part of the text: {text}"
        );
        assert_eq!(
            body.images(),
            ["https://pictures.example/lighthouse.png"],
            "the pictures it names are the sources it wrote"
        );
    }

    /// The addresses a document's links name: each once, in the order they stand, whichever way
    /// the link was written.
    #[test]
    fn a_documents_links_are_the_addresses_they_name() {
        let store = ResourceStore::in_memory();
        let w = Workspace::on(&store, None);
        let InvokeOutcome::Done(Value::Ref(post)) = w.call(
            "post_html",
            vec![
                Value::resource(&w.board),
                Value::text(
                    "<p>Read the <a href=\"https://tilo.sh/plan\">plan</a>, then \
                     <a href=\"https://tilo.sh/plan\">it</a> again.</p>\
                     <p>Write to <a href=\"mailto:ada@analytical.example\">Ada</a>.</p>",
                ),
            ],
        ) else {
            panic!("post_html answers the post");
        };
        let post = (*post.target).clone();
        let answered = w.done("links_of", vec![Value::resource(&post)]);
        let Value::List(items) = answered else {
            panic!("links_of answers a list: {answered:?}");
        };
        let links: Vec<String> = items
            .iter()
            .filter_map(|item| item.as_text().map(str::to_owned))
            .collect();
        assert_eq!(
            links,
            ["https://tilo.sh/plan", "mailto:ada@analytical.example"],
            "each address once, in the order it stands"
        );
    }
}
