//! What an invocation read that a replay cannot compute again: the clock and zone are recorded
//! where the invocation reads them, kept beside an action's change and in a run's journal, so a
//! replay answers from the record instead of the host.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::support::*;
    use tilolang_runtime::run::{Clock, JournalEntry};
    use tilolang_runtime::{InvokeOutcome, ResourceRef, RunOutcome, Runtime, Store, Value};

    /// Two hours ahead of UTC: their midnight is 22:00 UTC.
    const ZONE: i64 = 2 * 3600;
    const ZONE_NAME: &str = "Europe/Berlin";

    const NOTE: &str = r#"app so.tilo.stamp "Stamp"

type Note {
    text: Text
    at: Time = Time("2026-01-01T00:00:00Z")
}

action stamp(n: Note) uses time {
    n.at = now
}

action retitle(n: Note, text: Text) {
    n.text = text
}
"#;

    const DEMO: &str = r#"app so.tilo.demo "Demo"

type Board {
    marks: Int merge counter
}

action mark(b: Board) {
    b.marks += 1
}
"#;

    /// The runner's action reads the clock, then invokes another package's action, which asks.
    const RUNNER: &str = r#"app so.tilo.runner "Runner"

use so.tilo.demo as demo

action start(b: demo.Board) -> Time uses time {
    let started = now
    demo.mark(b)
    return started
}
"#;

    struct HostClock {
        now: Rc<RefCell<String>>,
    }

    impl HostClock {
        fn new(now: &str) -> Self {
            Self {
                now: Rc::new(RefCell::new(now.to_owned())),
            }
        }

        fn set(&self, now: &str) {
            now.clone_into(&mut self.now.borrow_mut());
        }

        fn install(&self, rt: &Runtime) {
            let reading = Rc::clone(&self.now);
            rt.set_clock(move || reading.borrow().clone());
            rt.set_zone(move || ZONE);
            rt.set_zone_name(move || Some(ZONE_NAME.to_owned()));
        }
    }

    fn runtime(clock: &HostClock) -> (Runtime, ResourceStore) {
        let store = ResourceStore::in_memory();
        let rt = Runtime::new(store.clone(), TestAuthority::new()).unwrap();
        clock.install(&rt);
        (rt, store)
    }

    /// The writer writes its note, then invokes another package's action, which asks.
    const WRITER: &str = r#"app so.tilo.writer "Writer"

use so.tilo.demo as demo

type Doc {
    text: Text
}

action begin(d: Doc, b: demo.Board) {
    d.text = "opened"
    demo.mark(b)
    d.text = "done"
}
"#;

    fn text(rt: &Runtime, note: &ResourceRef) -> String {
        match rt.read(note, "text").unwrap() {
            Value::Text(t) => t,
            other => panic!("text is {other:?}"),
        }
    }

    fn marks(rt: &Runtime, board: &ResourceRef) -> i64 {
        match rt.read(board, "marks").unwrap() {
            Value::Int(n) => n,
            other => panic!("marks is {other:?}"),
        }
    }
}
