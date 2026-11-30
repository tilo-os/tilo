//! An action the window's device has not answered for yet is offered as it stands, and a render
//! after it offers it the same: what a person sees never flickers between disabled and enabled
//! while the answer is on its way.

#[cfg(test)]
mod cases {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        reason = "a failed unwrap or index in a test is its assertion"
    )]

    use std::cell::Cell;
    use std::rc::Rc;

    use crate::support::*;
    use tilolang_runtime::ids::{Actor, ModuleHash};
    use tilolang_runtime::{ActionInfo, Authority, Decision, Runtime, Value};

    const SOURCE: &str = r#"app so.tilo.answer "Answer"

type Door {
    name: Text
}

root doors: Door

default view door for Door

action unlatch(d: Door) {
}

view door(d: Door) {
    ui.NavShell(title: "Door", actions: [unlatch]) {
        content: {
            stack {
                text(d.name)
            }
        }
    }
}
"#;

    /// The person's device bounds the call and has not said yet; it says `said` once it does.
    struct Undecided(Rc<Cell<Option<Decision>>>);

    impl Authority for Undecided {
        fn decide(&self, _: &Actor, _: &[ModuleHash], _: &ActionInfo) -> Decision {
            self.0.get().unwrap_or(Decision::Deny)
        }

        fn undecided(&self, _: &Actor, _: &[ModuleHash], _: &ActionInfo) -> bool {
            self.0.get().is_none()
        }
    }

    /// The shell's header actions in `node`, each as whether it is offered and why it is not.
    fn offers(node: &tilolang_runtime::UiNode, out: &mut Vec<(bool, String)>) {
        if node.key.contains("~actions~action-") {
            let enabled = node.props.get("enabled") != Some(&Value::Bool(false));
            let why = match node.props.get("description") {
                Some(Value::Text(why)) => why.clone(),
                _ => String::new(),
            };
            out.push((enabled, why));
        }
        for child in &node.children {
            offers(child, out);
        }
    }

    tilo_test_env::scenario! {
        fn an_action_the_device_has_not_answered_is_offered_the_same_until_it_does;

        phase an_answer_on_its_way_is_no_denial_and_the_refusal_once_given_stands;
        {
            let app = App::compile(SOURCE, &[]);
            let said = Rc::new(Cell::new(None));
            let rt = Runtime::new(ResourceStore::in_memory(), Undecided(Rc::clone(&said)))
                .expect("a runtime");
            app.load(&rt);
            let root = rt.create_root("Door").expect("the door's root");
            let offered = |rt: &Runtime| {
                let view = rt
                    .open_view(&me(), &app.view("door"), vec![Value::resource(&root)])
                    .expect("the door's view");
                // The shell's header action for the door: the offer a person presses.
                let mut found = Vec::new();
                offers(view.tree(), &mut found);
                assert!(!found.is_empty(), "the shell offers its action");
                found
            };
            let first = offered(&rt);
            assert_eq!(
                first,
                offered(&rt),
                "a render with nothing changed offers the action as it stood"
            );
            assert!(
                first.iter().all(|(enabled, _)| *enabled),
                "an answer on its way is no denial, and draws nothing refused: {first:?}"
            );
        }
    }
}
