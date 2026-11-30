//! Action parameter defaults run when the action is invoked (convergence design 1.1): an
//! invocation that leaves the argument out gets the default, computed on the invoker's state
//! and recorded as the argument; an explicit argument wins.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use serde_json::json;
    use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Value};

    const SOURCE: &str = r#"app so.tilo.checks "Checks"

type Todo {
    title: Text
    done: Bool = false
    archived: Bool = false
}

/// Checks or unchecks an item.
action check(item: Todo, done: Bool = not item.done) (label: if done { "Check" } else { "Uncheck" }, icon: .check, on: item.done) {
    item.done = done
}

action check_twice(item: Todo) {
    check(item)
    check(item)
}

action tick(item: Todo) {
    check(item)
}

action file(item: Todo, archived: Bool = not item.archived, title: Text) {
    item.archived = archived
    item.title = title
}

action mark(item: Todo) {
    file(item, title: "marked")
}

action unfile(item: Todo) {
    applies item.archived "Nothing is filed"
    item.archived = false
}

view item(item: Todo) {
    stack {
        button(check(item)) as tick
        button(check(item, done: false)) as clear
        button(file(item, title: "from the view")) as file_it
        button("Finish", on: check(item, done: true).then(unfile(item))) as finish
    }
}
"#;

    struct World {
        rt: Runtime,
        app: App,
        item: ResourceRef,
    }

    impl World {
        fn new() -> Self {
            let app = App::compile(SOURCE, &[]);
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            app.load(&rt);
            let item = rt.create("Todo").unwrap();
            Self { rt, app, item }
        }

        fn done(&self) -> Value {
            self.rt.read(&self.item, "done").unwrap()
        }

        fn check(&self, args: Vec<Value>) -> InvokeOutcome {
            let id = self.app.action("check");
            self.rt.invoke_action(&me(), (id.as_str(), args)).unwrap()
        }

        /// The arguments each change of the item recorded, in order, for the action `name`.
        fn recorded(&self, name: &str) -> Vec<serde_json::Value> {
            let id = self.app.action(name);
            self.rt
                .history(&self.item.doc)
                .unwrap()
                .into_iter()
                .filter(|note| note.action == id)
                .map(|note| note.args)
                .collect()
        }
    }
}
