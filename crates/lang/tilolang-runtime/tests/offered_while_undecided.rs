//! An action the window's device has not answered for yet is offered as it stands, and a render
//! after it offers it the same: what a person sees never flickers between disabled and enabled
//! while the answer is on its way. Pressed while the answer is on its way, the call is decided by
//! the device: when it refuses, the control stands disabled at the next render with the designed
//! reason, saying why it was refused and who can allow it.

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
    use tilolang_runtime::{ActionInfo, Authority, Decision, InvokeOutcome, Runtime, Value};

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

        phase an_answer_on_its_way_is_no_denial;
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

        phase a_refusal_once_given_stands_and_the_control_says_why;
        {
            let app = App::compile(SOURCE, &[]);
            let said = Rc::new(Cell::new(None));
            let rt = Runtime::new(ResourceStore::in_memory(), Undecided(Rc::clone(&said)))
                .expect("a runtime");
            app.load(&rt);
            let root = rt.create_root("Door").expect("the door's root");
            let open = || {
                rt.open_view(&me(), &app.view("door"), vec![Value::resource(&root)])
                    .expect("the door's view")
            };
            let view = open();
            let mut keys = Vec::new();
            action_keys(view.tree(), &mut keys);
            let [key] = keys.as_slice() else {
                panic!("the shell offers one action: {keys:?}");
            };
            // A person presses the offer while their device has not answered: the device bounds
            // the call and refuses it.
            assert_eq!(
                view.press(key).expect("the press"),
                InvokeOutcome::Denied,
                "the device refused the call it had not answered for"
            );
            // The device now says Deny. The next render leaves the control disabled, saying why
            // it was refused and who can allow it, as the designed refusal does everywhere.
            said.set(Some(Decision::Deny));
            let mut after = Vec::new();
            offers(open().tree(), &mut after);
            assert_eq!(
                after,
                vec![(
                    false,
                    "You don't have permission to make this change here. Ask a workspace owner \
                     for access."
                        .to_owned()
                )],
                "the next render shows the refusal at the control: disabled, with its reason"
            );
        }
    }

    /// The shell's header action nodes in `node`, as the keys a person presses.
    fn action_keys(node: &tilolang_runtime::UiNode, out: &mut Vec<String>) {
        if node.key.contains("~actions~action-") {
            out.push(node.key.clone());
        }
        for child in &node.children {
            action_keys(child, out);
        }
    }
}
