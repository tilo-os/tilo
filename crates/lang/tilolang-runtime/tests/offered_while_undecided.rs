//! An action the window's device has not answered for yet is offered as it stands, and a render
//! after it offers it the same: what a person sees never flickers between disabled and enabled
//! while the answer is on its way. Pressed while the answer is on its way, the call is decided by
//! the device: when it refuses, the control stands disabled at the next render with the designed
//! reason, saying why it was refused and who can allow it. A change the person turned off
//! themselves also offers the page they can turn it back on, through a link beside the control.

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
    use tilolang_runtime::ids::{Actor, MemberId, ModuleHash};
    use tilolang_runtime::{
        ActionInfo, Authority, Decision, InvokeOutcome, NameHost, Refusal, Runtime, Value, Words,
    };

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

    /// The person's device bounds the call and has not said yet; it says `said` once it does, and
    /// refuses it with `refusal` when it says no.
    struct Undecided {
        said: Rc<Cell<Option<Decision>>>,
        refusal: Option<Refusal>,
    }

    impl Authority for Undecided {
        fn decide(&self, _: &Actor, _: &[ModuleHash], _: &ActionInfo) -> Decision {
            self.said.get().unwrap_or(Decision::Deny)
        }

        fn undecided(&self, _: &Actor, _: &[ModuleHash], _: &ActionInfo) -> bool {
            self.said.get().is_none()
        }

        fn refused(&self, _: &Actor, _: &[ModuleHash], _: &ActionInfo) -> Option<Refusal> {
            self.refusal.clone()
        }
    }

    /// The names the window reads from the workspace's members: Ana, and everyone else by id.
    struct Ana;

    impl NameHost for Ana {
        fn name(&self, who: &Actor) -> Option<String> {
            Some(match who {
                Actor::Member(MemberId::Person(_)) => "Ana".to_owned(),
                _ => who.id().to_owned(),
            })
        }
    }

    /// The words without a catalogue: each source stands, with its arguments put in.
    struct Plain;

    impl Words for Plain {
        fn add(&self, _: &[(String, String)]) {}
        fn add_used(&self, _: &[(String, String)]) {}
        fn word(&self, _: &str, args: &[(String, String)], source: &str) -> String {
            let mut out = source.to_owned();
            for (name, value) in args {
                out = out.replace(&format!("{{ ${name} }}"), value);
            }
            out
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

    /// The links in `node`, each as what it says and the page it opens.
    fn links(node: &tilolang_runtime::UiNode, out: &mut Vec<(String, String)>) {
        if node.kind == "ui.Link" {
            let label = match node.props.get("label") {
                Some(Value::Text(label)) => label.clone(),
                _ => String::new(),
            };
            let url = match node.props.get("url") {
                Some(Value::Text(url)) => url.clone(),
                _ => String::new(),
            };
            out.push((label, url));
        }
        for child in &node.children {
            links(child, out);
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

    /// The controls and links a render shows for the door's action.
    type Shown = (Vec<(bool, String)>, Vec<(String, String)>);

    /// The control and the link a render shows for the door's action.
    fn shown(rt: &Runtime, app: &App, root: &tilolang_runtime::ResourceRef) -> Shown {
        let view = rt
            .open_view(&me(), &app.view("door"), vec![Value::resource(root)])
            .expect("the door's view");
        let mut offered = Vec::new();
        offers(view.tree(), &mut offered);
        assert!(!offered.is_empty(), "the shell offers its action");
        let mut opens = Vec::new();
        links(view.tree(), &mut opens);
        (offered, opens)
    }

    tilo_test_env::scenario! {
        fn an_action_the_device_has_not_answered_is_offered_the_same_until_it_does;

        phase an_answer_on_its_way_is_no_denial;
        {
            let app = App::compile(SOURCE, &[]);
            let said = Rc::new(Cell::new(None));
            let rt = Runtime::new(
                ResourceStore::in_memory(),
                Undecided { said: Rc::clone(&said), refusal: None },
            )
            .expect("a runtime");
            app.load(&rt);
            let root = rt.create_root("Door").expect("the door's root");
            let first = shown(&rt, &app, &root);
            assert_eq!(
                first,
                shown(&rt, &app, &root),
                "a render with nothing changed offers the action as it stood"
            );
            assert!(
                first.0.iter().all(|(enabled, _)| *enabled),
                "an answer on its way is no denial, and draws nothing refused: {first:?}"
            );
        }

        phase nothing_refused_offers_no_permissions_link_anywhere;
        {
            let app = App::compile(SOURCE, &[]);
            let said = Rc::new(Cell::new(Some(Decision::Allow)));
            let rt = Runtime::new(
                ResourceStore::in_memory(),
                Undecided { said: Rc::clone(&said), refusal: None },
            )
            .expect("a runtime");
            app.load(&rt);
            let root = rt.create_root("Door").expect("the door's root");
            let (offered, opens) = shown(&rt, &app, &root);
            assert!(!offered.is_empty(), "the bar offers its actions");
            assert!(
                offered.iter().all(|(enabled, _)| *enabled),
                "nothing is refused: {offered:?}"
            );
            assert!(
                opens.is_empty(),
                "nothing refused, and no page offered anywhere: {opens:?}"
            );
        }

        phase a_refusal_the_person_set_themselves_says_so;

        {
            let app = App::compile(SOURCE, &[]);
            let said = Rc::new(Cell::new(None));
            let rt = Runtime::new(
                ResourceStore::in_memory(),
                Undecided { said: Rc::clone(&said), refusal: Some(Refusal::Own) },
            )
            .expect("a runtime");
            app.load(&rt);
            let root = rt.create_root("Door").expect("the door's root");
            let view = rt
                .open_view(&me(), &app.view("door"), vec![Value::resource(&root)])
                .expect("the door's view");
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
            said.set(Some(Decision::Deny));
            let (offered, opens) = shown(&rt, &app, &root);
            assert_eq!(
                offered,
                vec![(false, "You turned this off in Permissions.".to_owned())],
                "the next render leaves one control disabled, saying the person turned it off"
            );
            assert!(
                opens.is_empty(),
                "the way to the page is never a header-row control: {opens:?}"
            );
        }

        phase a_refusal_the_workspace_gave_names_its_owners;
        {
            let app = App::compile(SOURCE, &[]);
            let said = Rc::new(Cell::new(None));
            let rt = Runtime::new(
                ResourceStore::in_memory(),
                Undecided {
                    said: Rc::clone(&said),
                    refusal: Some(Refusal::Members(vec![MemberId::person("ana")])),
                },
            )
            .expect("a runtime");
            rt.set_name_host(Ana);
            rt.set_words(Plain);
            app.load(&rt);
            let root = rt.create_root("Door").expect("the door's root");
            let view = rt
                .open_view(&me(), &app.view("door"), vec![Value::resource(&root)])
                .expect("the door's view");
            let mut keys = Vec::new();
            action_keys(view.tree(), &mut keys);
            let [key] = keys.as_slice() else {
                panic!("the shell offers one action: {keys:?}");
            };
            assert_eq!(view.press(key).expect("the press"), InvokeOutcome::Denied);
            said.set(Some(Decision::Deny));
            let (offered, opens) = shown(&rt, &app, &root);
            assert_eq!(
                offered,
                vec![(
                    false,
                    "You don't have permission to make this change here. Ask Ana for access."
                        .to_owned()
                )],
                "the refusal names the owner who can allow it"
            );
            assert!(opens.is_empty(), "there is no page of the person's own to open");
        }

        phase a_refusal_a_window_cannot_name_names_a_workspace_owner;
        {
            let app = App::compile(SOURCE, &[]);
            let said = Rc::new(Cell::new(None));
            let rt = Runtime::new(
                ResourceStore::in_memory(),
                Undecided {
                    said: Rc::clone(&said),
                    refusal: Some(Refusal::Members(vec![MemberId::person("ana")])),
                },
            )
            .expect("a runtime");
            // No name host: the window cannot read the members, so it names nobody.
            app.load(&rt);
            let root = rt.create_root("Door").expect("the door's root");
            let view = rt
                .open_view(&me(), &app.view("door"), vec![Value::resource(&root)])
                .expect("the door's view");
            let mut keys = Vec::new();
            action_keys(view.tree(), &mut keys);
            let [key] = keys.as_slice() else {
                panic!("the shell offers one action: {keys:?}");
            };
            assert_eq!(view.press(key).expect("the press"), InvokeOutcome::Denied);
            said.set(Some(Decision::Deny));
            let (offered, opens) = shown(&rt, &app, &root);
            assert!(opens.is_empty(), "no link stands in the bar: {opens:?}");
            assert_eq!(
                offered,
                vec![(
                    false,
                    "You don't have permission to make this change here. Ask a workspace owner \
                     for access."
                        .to_owned()
                )],
                "a window that cannot read the members names no one, and sends the person to an owner"
            );
        }
    }
}
