//! `web.get` and `web.post`: a request runs once, on the device whose code makes it, its answer
//! is a journal entry a replay answers from, a host the package did not declare is refused as a
//! value, and a network failure is a value too.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::rc::Rc;

    use serde_json::json;

    use crate::support::*;
    use tilolang_runtime::run::{JournalEntry, RunOutcome, WebRequest};
    use tilolang_runtime::web::{WebReply, WebTransport};
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Store, Value};

    const DEMO: &str = r#"app so.tilo.feeddemo "Feed demo"

type Board {
    marks: Int merge counter
    feed: Text
}

action mark(b: Board) {
    b.marks += 1
}
"#;

    const READER: &str = r#"app so.tilo.reader "Reader" (web: ["example.com"])

use so.tilo.feeddemo as demo

type Feed {
    text: Text
    status: Text
}

action fetch(f: Feed) uses web {
    let r = web.get("https://example.com/feed", headers: ["Accept: text/plain"], if_none_match: "v1")
    f.text = r.text()
}

action post_to(f: Feed) uses web {
    let r = web.post("https://example.com/send", body: "hi", headers: ["Content-Type: text/plain"])
    f.text = "{r.status} {r.status_text}"
}

action post_bytes_to(f: Feed) uses web {
    let r = web.post("https://example.com/upload", bytes: 4096)
    f.text = "{r.status} {r.status_text}"
}

action post_too_much(f: Feed) uses web {
    let r = web.post("https://example.com/upload", bytes: 100000000)
    f.text = "{r.status} {r.status_text}"
}

action timed(f: Feed) uses web {
    let r = web.get("https://example.com/feed")
    f.text = "{r.duration_ms}"
}

action ask_elsewhere(f: Feed) uses web {
    let r = web.get("https://evil.example/x")
    f.text = "{r.status} {r.status_text}"
}

action start(f: Feed, b: demo.Board) -> Text uses web {
    let r = web.get("https://example.com/feed")
    demo.mark(b)
    return r.text()
}
"#;

    /// What the invoking device's network answers, and every request it was asked to make.
    #[derive(Clone, Default)]
    struct FakeWeb {
        requests: Rc<RefCell<Vec<WebRequest>>>,
        reply: Rc<RefCell<Option<WebReply>>>,
        /// How long the device's network takes to answer, for a test that reads the time.
        delay: Rc<RefCell<Option<std::time::Duration>>>,
    }

    impl FakeWeb {
        fn answering(reply: WebReply) -> Self {
            Self {
                requests: Rc::new(RefCell::new(Vec::new())),
                reply: Rc::new(RefCell::new(Some(reply))),
                delay: Rc::new(RefCell::new(None)),
            }
        }

        fn after(delay: std::time::Duration, reply: WebReply) -> Self {
            let web = Self::answering(reply);
            *web.delay.borrow_mut() = Some(delay);
            web
        }

        fn requests(&self) -> Vec<WebRequest> {
            self.requests.borrow().clone()
        }
    }

    impl WebTransport for FakeWeb {
        fn fetch(&self, request: &WebRequest) -> WebReply {
            self.requests.borrow_mut().push(request.clone());
            if let Some(delay) = *self.delay.borrow() {
                std::thread::sleep(delay);
            }
            self.reply
                .borrow()
                .clone()
                .unwrap_or_else(|| WebReply::failed("the test gave no answer"))
        }
    }

    fn hello() -> WebReply {
        WebReply {
            status: 200,
            status_text: "OK".to_owned(),
            headers: vec!["ETag: \"v2\"".to_owned()],
            body: b"hello".to_vec(),
        }
    }

    struct World {
        rt: Runtime,
        store: ResourceStore,
        reader: App,
        feed: ResourceRef,
        board: ResourceRef,
        dispatch: Dispatch,
    }

    fn world(web: &FakeWeb) -> World {
        let demo = App::compile(DEMO, &[]);
        let reader = App::compile(READER, &[demo.meta().clone()]);
        let store = ResourceStore::in_memory();
        let rt = Runtime::new(store.clone(), TestAuthority::new()).unwrap();
        rt.set_web(web.clone());
        let dispatch = Dispatch::new();
        rt.set_foreign_invoker(dispatch.clone());
        demo.load(&rt);
        reader.load(&rt);
        let feed = rt.create("Feed").unwrap();
        let board = rt.create("Board").unwrap();
        World {
            rt,
            store,
            reader,
            feed,
            board,
            dispatch,
        }
    }

    fn feed(rt: &Runtime, feed: &ResourceRef) -> String {
        match rt.read(feed, "text").unwrap() {
            Value::Text(text) => text,
            other => panic!("feed is {other:?}"),
        }
    }

    fn effects(rt: &Runtime, feed: &ResourceRef) -> Vec<JournalEntry> {
        rt.history(&feed.doc)
            .unwrap()
            .last()
            .expect("the change the action made")
            .effects
            .clone()
    }

    const DESK: &str = r#"app so.tilo.weatherdesk "Weather desk" (web: ["used.example"])

type Station {
    text: Text
}

action refresh(s: Station) uses web {
    let r = web.get("https://used.example/now")
    s.text = "{r.status} {r.status_text}"
}
"#;

    /// A runtime holding the weather desk's package and a planner that uses it, the planner's
    /// declaration `planner`; the process is the planner's when `process` says so.
    fn desk_in(planner: &str, process: bool, web: &FakeWeb) -> (Runtime, App, ResourceRef) {
        let desk = App::compile(DESK, &[]);
        let planner = App::compile(planner, &[desk.meta().clone()]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        rt.set_web(web.clone());
        if process {
            rt.set_process_app(&planner.meta().app);
        }
        desk.load(&rt);
        planner.load(&rt);
        let station = rt.create("Station").unwrap();
        (rt, desk, station)
    }

    fn refreshed(rt: &Runtime, desk: &App, station: &ResourceRef) -> String {
        rt.invoke_action(
            &me(),
            (
                desk.action("refresh").as_str(),
                vec![Value::resource(station)],
            ),
        )
        .unwrap();
        match rt.read(station, "text").unwrap() {
            Value::Text(text) => text,
            other => panic!("the station's text is {other:?}"),
        }
    }

    /// The code of an app another app uses runs in that app's process under its grants: the
    /// used app's own `web:` comes nowhere with it, and the hosts the importer declares are the
    /// ones its code reaches.
    #[test]
    fn imported_code_reaches_the_web_under_the_importers_grants_only() {
        let plain = r#"app so.tilo.planner "Planner"

use so.tilo.weatherdesk as desk

type Plan {
    note: Text
}
"#;
        let web = FakeWeb::answering(hello());
        let (rt, desk, station) = desk_in(plain, true, &web);
        let said = refreshed(&rt, &desk, &station);
        assert!(
            said.contains("`so.tilo.planner` may not reach `used.example`")
                && said.contains("`so.tilo.weatherdesk`'s code runs in it"),
            "{said}"
        );
        assert!(web.requests().is_empty(), "no request left the process");

        // The same package on its own is its own app, with its own grant.
        let web = FakeWeb::answering(hello());
        let (rt, desk, station) = desk_in(plain, false, &web);
        assert_eq!(refreshed(&rt, &desk, &station), "200 OK");
        assert_eq!(web.requests().len(), 1);

        // An importer that declares the host itself grants it to the code it runs.
        let granting = plain.replace(r#""Planner""#, r#""Planner" (web: ["used.example"])"#);
        let web = FakeWeb::answering(hello());
        let (rt, desk, station) = desk_in(&granting, true, &web);
        assert_eq!(refreshed(&rt, &desk, &station), "200 OK");
        assert_eq!(web.requests().len(), 1);
    }
}
