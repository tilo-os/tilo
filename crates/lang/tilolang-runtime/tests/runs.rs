//! Runs: an action that calls another action journals the call, a call that needs a person's yes
//! waits through the dispatch, answering it replays the run from the journal, and the journaled
//! calls are not executed again.

#[cfg(test)]
mod cases {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use crate::support::*;
    use tilolang_runtime::delegate::Invoked;
    use tilolang_runtime::files::{Entry, FilesHost};
    use tilolang_runtime::{InvokeOutcome, ModelHost, Pending, RunOutcome, Runtime, Store, Value};

    fn incs(w: &World, c: &tilolang_runtime::ResourceRef) -> usize {
        w.rt.history(&c.doc)
            .unwrap()
            .iter()
            .filter(|n| n.action == "inc")
            .count()
    }

    fn world() -> (World, tilolang_runtime::ResourceRef) {
        let w = World::new();
        w.rt.load_package(&stranger_wasm(), stranger_meta())
            .unwrap();
        let c = w.counter();
        (w, c)
    }

    fn run(w: &World, action: &str, args: Vec<Value>) -> InvokeOutcome {
        w.rt.invoke_action(&w.me, (action.to_owned(), args))
            .unwrap()
    }

    /// The run every call of `inc` in `c`'s document was made in.
    fn invocations(w: &World, c: &tilolang_runtime::ResourceRef) -> Vec<Option<String>> {
        w.rt.history(&c.doc)
            .unwrap()
            .into_iter()
            .filter(|n| n.action == "inc")
            .map(|n| n.invocation)
            .collect()
    }

    struct CountingModel(Rc<Cell<u32>>);

    impl ModelHost for CountingModel {
        fn call(&self, kind: &str, input: &Value) -> Result<Value, String> {
            self.0.set(self.0.get().saturating_add(1));
            Ok(Value::text(format!(
                "{kind}:{}",
                input.as_text().unwrap_or("?")
            )))
        }
    }

    /// An action that reads its collection, calls its own insert for each name it lacks, and
    /// writes again: every call and every write of the run happens once, though the run is run
    /// again from its start after each call.
    const ATLAS: &str = r#"app so.tilo.atlas "Atlas"

type Item {
    name: Text
}

type Board {
    items: Collection<Item>
    taken: Int merge counter
}

root Board

default view board for Board

view board(b: Board) {
    text("{b.items.len()}")
}

action add(b: Board, name: Text) {
    b.items.insert(Item(name: name))
}

action take(b: Board, names: List<Text>) -> Int {
    let known = b.items.count()
    for name in names {
        if not b.items.any(i -> i.name == name) {
            add(b, name)
        }
    }
    b.taken += 1
    return b.items.count() - known
}
"#;

    /// An app that asks the device a question whose answer moves on, and then calls one of two
    /// actions of its own by what the answer said: a run that replays must read the answer it
    /// read the first time, or it takes the other branch and diverges from its journal.
    const POLLED: &str = r#"app so.tilo.polled "Polled"

op "next"

type Note {
    name: Text
}

type Lib {
    notes: Collection<Note>
    state: Text
}

root Lib

default view lib for Lib

view lib(l: Lib) {
    text("{l.state}")
}

action land(l: Lib, name: Text) {
    l.notes.insert(Note(name: name))
}

action other(l: Lib, name: Text) {
    l.state = "other {name}"
}

action poll(l: Lib) -> Text {
    match engine.call("next", "") {
        .ok(step) => {
            if step == "1" {
                land(l, "one")
                l.state = "one"
            } else {
                other(l, "two")
                l.state = "two"
            }
            l.state
        }
        .err(why) => why
    }
}
"#;

    /// The device work an app asks for: each answer is the count it was asked at, moving on with
    /// every question, as a job's progress does.
    #[derive(Clone, Default)]
    struct Moving(Rc<Cell<u32>>);

    impl tilolang_runtime::host_work::EngineHost for Moving {
        fn call(&self, _app: &str, _op: &str, _input: &str) -> Result<String, String> {
            let n = self.0.get().saturating_add(1);
            self.0.set(n);
            Ok(n.to_string())
        }

        fn start(
            &self,
            _app: &str,
            _op: &str,
            _input: &str,
            _handlers: &tilolang_runtime::host_work::JobHandlers,
        ) -> Result<String, String> {
            self.call("", "", "")
        }

        fn job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
            let said = || -> Result<String, String> { self.call("", "", "") };
            Ok(said()
                .ok()
                .and_then(|said| tilolang_engine::record_of(job, &said)))
        }

        fn cancel(&self, _job: &str) -> bool {
            true
        }
    }

    /// A device that checks what a design holds: its answer is an action of its own app, which a
    /// person allows before it runs, as a call that reaches outside the caller's package does.
    const DEVICE: &str = r#"app so.tilo.device "Device"

type Desk {
    asked: Int merge counter
}

root Desk

default view desk for Desk

view desk(d: Desk) {
    text("{d.asked}")
}

/// The device's verdict on a design of `left` parts.
action verdict(d: Desk, left: Int) -> Text {
    d.asked += 1
    return "holds {left}"
}
"#;

    /// An action that removes a part and then asks the device about what is left: the run waits
    /// on the device between the two, and the answer goes on from where it asked.
    const TRIM: &str = r#"app so.tilo.trim "Trim"

use so.tilo.device as device

type Part {
    name: Text
}

type Design {
    parts: Collection<Part>
    verdict: Text
    trims: Int merge counter
}

root Design

default view design for Design

view design(g: Design) {
    text("{g.parts.len()}")
}

action add(g: Design, name: Text) {
    g.parts.insert(Part(name: name))
}

action trim(g: Design, d: device.Desk, name: Text) -> Text {
    for held in g.parts {
        if held.name == name { g.parts.remove(held) }
    }
    let said = device.verdict(d, g.parts.count())
    g.verdict = said
    g.trims += 1
    return said
}

/// Removes the parts a filter picks out and the ones `remove_where` matches, then asks.
action prune(g: Design, d: device.Desk, first: Text, second: Text) -> Text {
    for held in g.parts.filter(p -> p.name == first) {
        g.parts.remove(held)
    }
    let gone = g.parts.remove_where(p -> p.name == second)
    let said = device.verdict(d, g.parts.count())
    g.verdict = "{said} after {gone}"
    g.trims += 1
    return said
}
"#;

    struct Trim {
        rt: Runtime,
        app: App,
        dispatch: Dispatch,
        design: tilolang_runtime::ResourceRef,
        desk: tilolang_runtime::ResourceRef,
    }

    fn trim_world() -> Trim {
        let device = App::compile(DEVICE, &[]);
        let trim = App::compile(TRIM, &[device.meta().clone()]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        device.load(&rt);
        trim.load(&rt);
        let dispatch = Dispatch::new();
        rt.set_foreign_invoker(dispatch.clone());
        let design = rt.create_root("Design").unwrap();
        let desk = rt.create_root("Desk").unwrap();
        let add = trim.action("add");
        for name in ["a", "b", "c"] {
            rt.invoke_action(
                &me(),
                (
                    add.as_str(),
                    vec![Value::resource(&design), Value::text(name)],
                ),
            )
            .unwrap();
        }
        Trim {
            rt,
            app: trim,
            dispatch,
            design,
            desk,
        }
    }

    impl Trim {
        fn start(&self, name: &str) -> InvokeOutcome {
            self.rt
                .invoke_action(
                    &me(),
                    (
                        self.app.action("trim").as_str(),
                        vec![
                            Value::resource(&self.design),
                            Value::resource(&self.desk),
                            Value::text(name),
                        ],
                    ),
                )
                .unwrap()
        }

        fn names(&self) -> Vec<String> {
            let Value::List(parts) = self.rt.read(&self.design, "parts").unwrap() else {
                panic!("parts reads a list");
            };
            parts
                .iter()
                .map(|part| {
                    let Value::Ref(r) = part else {
                        panic!("a part is a reference")
                    };
                    self.rt
                        .read(&r.target, "name")
                        .unwrap()
                        .as_text()
                        .unwrap()
                        .to_owned()
                })
                .collect()
        }

        /// The invocation each change the trim made to the design belongs to.
        fn trim_changes(&self) -> Vec<Option<String>> {
            let trim = self.app.action("trim");
            self.rt
                .history(&self.design.doc)
                .unwrap()
                .into_iter()
                .filter(|note| note.action == trim)
                .map(|note| note.invocation)
                .collect()
        }
    }

    /// An app that moves a file on the device and then asks the device's own app about what is
    /// left: the run waits on the device between the two, and going on replays the move it made.
    const MOVER: &str = r#"app so.tilo.mover "Mover"

use so.tilo.device as device

type Shelf {
    moved: Text
    refused: Text
}

root Shelf

default view shelf for Shelf

view shelf(s: Shelf) {
    text("{s.moved}")
}

action move_then_ask(s: Shelf, d: device.Desk, from: Text, folder: Text) -> Text uses files {
    match File.move(from, folder) {
        .ok(moved) => {
            s.moved = moved.path
        }
        .err(why) => {
            s.moved = ""
            s.refused = why
        }
    }
    let said = device.verdict(d, 1)
    s.moved = said
    return said
}
"#;

    /// This device's files, by path: a move takes one out of where it stood, so a run that went
    /// on and moved it again would find nothing there.
    #[derive(Clone, Default)]
    struct Disk {
        files: Rc<RefCell<BTreeMap<String, String>>>,
        moves: Rc<Cell<u32>>,
    }

    impl Disk {
        fn file(&self, path: &str) {
            let name = path.rsplit('/').next().unwrap_or(path).to_owned();
            self.files.borrow_mut().insert(path.to_owned(), name);
        }

        fn holds(&self, path: &str) -> bool {
            self.files.borrow().contains_key(path)
        }
    }

    impl FilesHost for Disk {
        fn list(&self, _path: &str) -> Result<Vec<Entry>, String> {
            Err("the test reads no folder".to_owned())
        }

        fn stat(&self, path: &str) -> Result<Option<Entry>, String> {
            Ok(self.files.borrow().get(path).map(|name| Entry {
                name: name.clone(),
                path: path.to_owned(),
                folder: false,
                size: 0,
                modified: 0,
                hidden: false,
            }))
        }

        fn read(&self, _path: &str) -> Result<Vec<u8>, String> {
            Err("the test reads no file".to_owned())
        }

        fn watch(&self, path: &str, _run: &str) -> Result<String, String> {
            Ok(format!("watch:{path}"))
        }

        fn move_entry(&self, path: &str, folder: &str) -> Result<Entry, String> {
            self.moves.set(self.moves.get().saturating_add(1));
            let mut files = self.files.borrow_mut();
            let Some(name) = files.remove(path) else {
                return Err(format!("nothing stands at {path}"));
            };
            let to = format!("{folder}/{name}");
            files.insert(to.clone(), name.clone());
            Ok(Entry {
                name,
                path: to,
                folder: false,
                size: 0,
                modified: 0,
                hidden: false,
            })
        }
    }

    /// A package whose action makes a resource and answers it, as the discussion makes a comment.
    const SHELF: &str = r#"app so.tilo.shelf "Shelf"

type Note {
    title: Text
}

type Notes {
    items: Collection<Note>
}

root shelf: Notes

default view notes for Notes

view notes(n: Notes) {
    text("{n.items.len()}")
}

action make(all: Notes, title: Text) -> Note {
    require title != "" "Name the note first"
    all.items.insert(Note(title: title))
}
"#;

    /// A package whose action asks the shelf for a note and goes on with the one it answers.
    const DESK: &str = r#"app so.tilo.desk "Desk"

use so.tilo.shelf as shelf

type Pad {
    last: Text
    said: Text
}

root Pad

default view pad for Pad

view pad(p: Pad) {
    text(p.said)
}

action jot(p: Pad, title: Text) -> shelf.Note {
    let n = shelf.make(shelf.shelf, title).made_from(p)
    p.last = n.id()
    p.said = "kept {n.title}"
    n
}
"#;

    struct Jot {
        rt: Runtime,
        auth: TestAuthority,
        desk: App,
        dispatch: Dispatch,
        pad: tilolang_runtime::ResourceRef,
    }

    fn jot_world() -> Jot {
        let shelf = App::compile(SHELF, &[]);
        let desk = App::compile(DESK, &[shelf.meta().clone()]);
        let auth = TestAuthority::new();
        let rt = Runtime::new(ResourceStore::in_memory(), auth.clone()).unwrap();
        shelf.load(&rt);
        desk.load(&rt);
        let dispatch = Dispatch::new();
        rt.set_foreign_invoker(dispatch.clone());
        rt.create_root("Notes").unwrap();
        let pad = rt.create_root("Pad").unwrap();
        Jot {
            rt,
            auth,
            desk,
            dispatch,
            pad,
        }
    }

    impl Jot {
        fn jot(&self, title: &str) -> Result<InvokeOutcome, tilolang_runtime::RuntimeError> {
            self.rt.invoke_action(
                &me(),
                (
                    self.desk.action("jot").as_str(),
                    vec![Value::resource(&self.pad), Value::text(title)],
                ),
            )
        }

        /// The note `answer` is, as the caller went on with it.
        fn kept(&self, answer: &Value) -> tilolang_runtime::ResourceRef {
            let Value::Ref(note) = answer else {
                panic!("the call answers the note it made: {answer:?}");
            };
            assert_eq!(
                self.rt.read(&self.pad, "last").unwrap(),
                Value::text(note.target.id_string()),
                "the caller read the id of the note it was answered"
            );
            tilolang_runtime::ResourceRef::clone(&note.target)
        }
    }

    tilo_test_env::scenario! {
        fn an_action_goes_on_with_the_resource_another_packages_action_answers;

        phase a_call_allowed_at_once_answers_the_note_it_made;
        {
            let w = jot_world();
            w.auth.trust(&Runtime::module_hash(&w.desk.compiled.wasm));
            let Ok(InvokeOutcome::Done(answer)) = w.jot("Groceries") else {
                panic!("a trusted call runs at once");
            };
            let note = w.kept(&answer);
            assert_eq!(w.rt.read(&note, "title").unwrap(), Value::text("Groceries"));
            assert_eq!(
                w.rt.read(&w.pad, "said").unwrap(),
                Value::text("kept Groceries")
            );
        }

        phase a_call_that_asks_first_answers_the_note_when_it_is_allowed;
        {
            let w = jot_world();
            let Ok(InvokeOutcome::Waits { run, .. }) = w.jot("Groceries") else {
                panic!("the other package's action is asked about first");
            };
            let RunOutcome::Done(answer) = w.dispatch.allow(&w.rt, &run) else {
                panic!("the run ends once the call is answered");
            };
            let note = w.kept(&answer);
            assert_eq!(w.rt.read(&note, "title").unwrap(), Value::text("Groceries"));
            assert_eq!(
                w.rt.read(&w.pad, "said").unwrap(),
                Value::text("kept Groceries")
            );
        }

        phase a_refused_call_stops_the_caller_with_why;
        {
            let w = jot_world();
            w.auth.trust(&Runtime::module_hash(&w.desk.compiled.wasm));
            let error = w.jot("").expect_err("the callee refused, so the caller cannot go on");
            assert!(error.to_string().contains("Name the note first"), "{error}");
            assert_eq!(w.rt.read(&w.pad, "said").unwrap(), Value::text(""));
        }

        phase a_declined_call_stops_the_caller;
        {
            let w = jot_world();
            let Ok(InvokeOutcome::Waits { run, .. }) = w.jot("Groceries") else {
                panic!("the other package's action is asked about first");
            };
            let error = decline(&w.rt, &run);
            assert!(
                matches!(error, tilolang_runtime::RuntimeError::Denied(_)),
                "{error}"
            );
            assert_eq!(w.rt.read(&w.pad, "said").unwrap(), Value::text(""));
        }
    }

    tilo_test_env::scenario! {
        fn runs_1;

        phase an_action_calling_another_apps_actions_is_one_action_of_the_workspace;
        {
            let (w, c) = world();
            w.auth.trust(&Runtime::module_hash(&stranger_wasm()));
            assert_eq!(
                run(&w, "ask", vec![Value::resource(&c)]),
                InvokeOutcome::Done(Value::Int(2))
            );
            let calls = invocations(&w, &c);
            assert_eq!(calls.len(), 2);
            assert_eq!(
                calls[0], calls[1],
                "the other app's actions are steps of the one action that called them"
            );
            assert!(
                w.rt.history(&c.doc)
                    .unwrap()
                    .iter()
                    .all(|n| n.action != "ask"),
                "the callee's change stays the callee's, inside the caller's action"
            );
        }

        phase model_calls_are_journaled_and_not_repeated_on_replay;
        {
            let (w, c) = world();
            let calls = Rc::new(Cell::new(0));
            w.rt.set_model_host(CountingModel(Rc::clone(&calls)));
            let InvokeOutcome::Waits { run, .. } = run(&w, "m", vec![Value::resource(&c)]) else {
                panic!("expected a wait");
            };
            assert_eq!(calls.get(), 1);
            let out = w.dispatch.allow(&w.rt, &run);
            assert_eq!(out, RunOutcome::Done(Value::text("classify:hello")));
            assert_eq!(calls.get(), 1, "the replay used the journaled answer");
        }

        phase a_run_that_calls_an_action_reads_the_device_answer_it_read;
        {
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            let device = Moving::default();
            rt.set_engine(device.clone());
            let app = App::compile(POLLED, &[]);
            app.load(&rt);
            let lib = rt.create_root("Lib").unwrap();
            let poll = app.action("poll");
            let out = rt
                .invoke_action(&me(), (poll.as_str(), vec![Value::resource(&lib)]))
                .unwrap();
            assert_eq!(
                out,
                InvokeOutcome::Done(Value::text("one")),
                "the branch the first answer chose is the one the run stays on"
            );
            assert_eq!(
                device.0.get(),
                1,
                "the device was asked once, not again for the replay"
            );
            match rt.read(&lib, "notes").unwrap() {
                Value::List(items) => assert_eq!(items.len(), 1, "the call it made once"),
                other => panic!("notes reads {other:?}"),
            }
            assert_eq!(rt.read(&lib, "state").unwrap(), Value::text("one"));
        }

        phase an_action_that_calls_one_of_its_own_runs_each_call_once;
        {
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            let app = App::compile(ATLAS, &[]);
            app.load(&rt);
            let board = rt.create_root("Board").unwrap();
            let take = app.action("take");
            let out = rt
                .invoke_action(
                    &me(),
                    (
                        take.as_str(),
                        vec![
                            Value::resource(&board),
                            Value::List(vec![Value::text("one"), Value::text("two")]),
                        ],
                    ),
                )
                .unwrap();
            assert_eq!(out, InvokeOutcome::Done(Value::Int(2)), "{out:?}");
            match rt.read(&board, "items").unwrap() {
                Value::List(items) => assert_eq!(items.len(), 2, "each call inserted one item once"),
                other => panic!("items reads {other:?}"),
            }
            assert_eq!(
                rt.read(&board, "taken").unwrap(),
                Value::Int(1),
                "the write after the calls happens once"
            );
            let add = app.action("add");
            assert_eq!(
                rt.history(&board.doc)
                    .unwrap()
                    .iter()
                    .filter(|note| note.action == add)
                    .count(),
                2,
                "each call is one change, and ten replays make no more"
            );
        }

        phase a_run_that_moved_a_file_before_it_waited_moves_it_no_more_when_it_goes_on;
        {
            let device = App::compile(DEVICE, &[]);
            let mover = App::compile(MOVER, &[device.meta().clone()]);
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            device.load(&rt);
            mover.load(&rt);
            let disk = Disk::default();
            disk.file("~/Downloads/report.pdf");
            rt.set_device_files(disk.clone());
            let dispatch = Dispatch::new();
            rt.set_foreign_invoker(dispatch.clone());
            let shelf = rt.create_root("Shelf").unwrap();
            let desk_root = rt.create_root("Desk").unwrap();
            let move_then_ask = mover.action("move_then_ask");
            let InvokeOutcome::Waits { run, .. } = rt
                .invoke_action(
                    &me(),
                    (
                        move_then_ask.as_str(),
                        vec![
                            Value::resource(&shelf),
                            Value::resource(&desk_root),
                            Value::text("~/Downloads/report.pdf"),
                            Value::text("~/Documents"),
                        ],
                    ),
                )
                .unwrap()
            else {
                panic!("the device's verdict is asked of a person first");
            };
            assert!(disk.holds("~/Documents/report.pdf"), "the file moved");
            assert!(
                !disk.holds("~/Downloads/report.pdf"),
                "and left where it stood"
            );
            let out = dispatch.allow(&rt, &run);
            assert_eq!(
                out,
                RunOutcome::Done(Value::text("holds 1")),
                "the run went on from the answer it asked for, on the branch the move took"
            );
            assert_eq!(
                disk.moves.get(),
                1,
                "going on answered the move it made once instead of moving the file again"
            );
            assert!(
                disk.holds("~/Documents/report.pdf"),
                "the file stands where the first run moved it"
            );
            assert_eq!(rt.read(&shelf, "moved").unwrap(), Value::text("holds 1"));
            assert_eq!(rt.read(&shelf, "refused").unwrap(), Value::text(""));
            assert_eq!(rt.read(&desk_root, "asked").unwrap(), Value::Int(1));
        }
    }
}
