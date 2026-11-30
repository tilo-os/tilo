//! `page.call`: the page a window shows is asked once, its answer is a journal entry a replay
//! answers from, and a window that shows no page is a value the run carries on with.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    use serde_json::json;
    use tilolang_runtime::page::PageHost;
    use tilolang_runtime::run::JournalEntry;
    use tilolang_runtime::{Runtime, Value};

    const READER: &str = r#"app so.tilo.pagedemo "Page demo"

type Feed {
    text: Text
}

action look(f: Feed) uses page {
    f.text = page.call("\{\"request\":\"outline\"}")
}
"#;

    /// What the window's page answers, and every request it was asked.
    #[derive(Clone, Default)]
    struct FakePage {
        requests: Rc<RefCell<Vec<String>>>,
        answer: Rc<RefCell<Option<String>>>,
    }

    impl FakePage {
        fn answering(answer: &str) -> Self {
            Self {
                requests: Rc::new(RefCell::new(Vec::new())),
                answer: Rc::new(RefCell::new(Some(answer.to_owned()))),
            }
        }

        fn requests(&self) -> Vec<String> {
            self.requests.borrow().clone()
        }
    }

    impl PageHost for FakePage {
        fn call(&self, request: &str) -> Result<String, String> {
            self.requests.borrow_mut().push(request.to_owned());
            Ok(self
                .answer
                .borrow()
                .clone()
                .unwrap_or_else(|| json!({"error": "the test gave no answer"}).to_string()))
        }
    }

    struct World {
        rt: Runtime,
        reader: App,
        feed: tilolang_runtime::ResourceRef,
    }

    fn world(page: Option<&FakePage>) -> World {
        let reader = App::compile(READER, &[]);
        let store = ResourceStore::in_memory();
        let rt = Runtime::new(store, TestAuthority::new()).unwrap();
        if let Some(page) = page {
            rt.set_page(page.clone());
        }
        reader.load(&rt);
        let feed = rt.create("Feed").unwrap();
        World { rt, reader, feed }
    }

    fn feed(rt: &Runtime, feed: &tilolang_runtime::ResourceRef) -> String {
        match rt.read(feed, "text").unwrap() {
            Value::Text(text) => text,
            other => panic!("feed is {other:?}"),
        }
    }

    fn effects(rt: &Runtime, feed: &tilolang_runtime::ResourceRef) -> Vec<JournalEntry> {
        rt.history(&feed.doc)
            .unwrap()
            .last()
            .expect("the change the action made")
            .effects
            .clone()
    }
}
