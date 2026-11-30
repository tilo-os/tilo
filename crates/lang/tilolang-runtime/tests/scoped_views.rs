//! A view written in one package and shown from another reads the names of the package that
//! declared it: its own, and the ones its `use`s give other packages (`other.label()` in a
//! library's view, wherever the view is called). The package showing it gains nothing of them.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{ResourceRef, Runtime, Value};

    const OTHER: &str = r#"app so.tilo.scoped.other "Other"

fn label() -> Text {
    "from the other"
}
"#;

    /// A view that reads a package the library `use`s, by the name the library gives it.
    const LIB: &str = r#"app so.tilo.scoped.lib "Lib"

use so.tilo.scoped.other as other

type Card {
    title: Text
}

template view card(c: Card) {
    ui.Text("{c.title}: {other.label()}")
}
"#;

    /// A package that shows the library's view and never names the package it reads. It builds
    /// the library's type too, so the type's own path resolves where the two packages meet.
    const CALLER: &str = r#"app so.tilo.scoped.caller "Caller"

use so.tilo.scoped.lib as lib

type Notes {
    title: Text
}

root Notes

default view window for Notes

view window(n: Notes) {
    lib.card(c: lib.Card(title: "Hi"))
}
"#;

    /// Two packages that share one name, each reading its own: the library `use`s `accounts` for
    /// one, and its caller `use`s `accounts` for another.
    const ACCOUNTS: &str = r#"app so.tilo.scoped.accounts "Accounts"

fn label() -> Text {
    "the workspace's accounts"
}
"#;

    const MAIL: &str = r#"app so.tilo.scoped.mail "Mail"

fn label() -> Text {
    "a mailbox's accounts"
}
"#;

    const CLASH_LIB: &str = r#"app so.tilo.scoped.clash "Clash"

use so.tilo.scoped.accounts as accounts

template view card() {
    ui.Text(accounts.label())
}
"#;

    const CLASH_CALLER: &str = r#"app so.tilo.scoped.show "Show"

use so.tilo.scoped.clash as clash
use so.tilo.scoped.mail as accounts

type Notes {
    title: Text
}

root Notes

default view window for Notes

view window(n: Notes) {
    clash.card()
    ui.Text(accounts.label())
}
"#;

    fn runtime() -> Runtime {
        Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap()
    }

    fn res(r: &ResourceRef) -> Value {
        Value::resource(r)
    }

    fn texts(node: &tilolang_runtime::UiNode) -> Vec<String> {
        of_kind(node, "ui.Text")
            .into_iter()
            .map(|t| text_prop(t, "value"))
            .collect()
    }

    tilo_test_env::scenario! {
        fn scoped_views_1;

        phase a_views_own_use_alias_reads_where_the_view_expands;
        // `so.tilo.scoped.caller` imports the library and never the package its view reads: the
        // view's `other.label()` is the library's name, resolved when it expands, and the call
        // runs against the loaded package.
        {
            let other = App::compile(OTHER, &[]);
            let lib = App::compile(LIB, &[other.meta().clone()]);
            // The compile holds both packages, as a build's dependency order hands them over; the
            // caller `use`s only the library.
            let caller = App::compile(CALLER, &[lib.meta().clone(), other.meta().clone()]);
            assert!(
                caller.meta().uses.contains(&other.meta().app),
                "the code the caller expands calls the library's package, so the caller uses it: {:?}",
                caller.meta().uses
            );
            let rt = runtime();
            other.load(&rt);
            lib.load(&rt);
            caller.load(&rt);
            let n = rt.create_root("Notes").unwrap();
            let view = rt
                .open_view(&me(), &caller.view("window"), vec![res(&n)])
                .unwrap();
            assert_eq!(texts(view.tree()), ["Hi: from the other"]);
        }

        phase the_caller_and_the_library_each_keep_their_own_binding_of_one_alias;
        // Both packages call their binding `accounts`. The expanded view is the library's, so it
        // reads the workspace's accounts; the caller's own code keeps the mailbox's.
        {
            let accounts = App::compile(ACCOUNTS, &[]);
            let mail = App::compile(MAIL, &[]);
            let lib = App::compile(CLASH_LIB, &[accounts.meta().clone()]);
            let caller = App::compile(
                CLASH_CALLER,
                &[
                    lib.meta().clone(),
                    mail.meta().clone(),
                    accounts.meta().clone(),
                ],
            );
            let rt = runtime();
            accounts.load(&rt);
            mail.load(&rt);
            lib.load(&rt);
            caller.load(&rt);
            let n = rt.create_root("Notes").unwrap();
            let view = rt
                .open_view(&me(), &caller.view("window"), vec![res(&n)])
                .unwrap();
            assert_eq!(
                texts(view.tree()),
                ["the workspace's accounts", "a mailbox's accounts"],
                "the library's view reads the workspace's accounts, the caller's own code the mailbox's"
            );
        }
    }
}
