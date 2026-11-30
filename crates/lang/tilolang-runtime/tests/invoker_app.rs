//! `invoker.app()`: the app whose process a call came through, as the daemon attested it. An
//! action admits one app's process by it and refuses another app's, and a person's own call.
//! A person's press in an app's window is theirs, through that app.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{Runtime, Value};

    const SOURCE: &str = r#"app so.tilo.bridge "Bridge"

type Bridge {
    relayed: Collection<Relayed>
}

type Relayed {
    text: Text
    through: Text
}

/// What only the bridge's own program may do: say what arrived on the other side.
fn the_bridge(who: Actor) -> Bool {
    (who.app() ?? "") == "so.tilo.discord"
}

action relay(b: Bridge, text: Text) {
    require the_bridge(invoker) "Only the Discord bridge relays"
    b.relayed.insert(Relayed(text: text, through: invoker.app() ?? ""))
}

/// What anyone may note: who it was, and through which app.
action note(b: Bridge) {
    b.relayed.insert(Relayed(text: invoker.person(), through: invoker.app() ?? ""))
}

view bridge(b: Bridge) {
    stack {
        button("Note", on: note(b)) as noted
        button("Relay", on: relay(b, "pressed")) as relayed
    }
}
"#;

    #[test]
    fn an_action_admits_the_attested_app_and_refuses_another_and_a_person() {
        let app = App::compile(SOURCE, &[]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        app.load(&rt);
        let bridge = rt.create("Bridge").unwrap();
        let relay = app.action("relay");
        let call = |through: Option<&str>, text: &str| {
            rt.invoke_admitted_through(
                &person("ada"),
                through,
                (
                    relay.as_str(),
                    vec![Value::resource(&bridge), Value::text(text)],
                ),
                None,
            )
        };

        call(Some("so.tilo.discord"), "hello").expect("the Discord bridge's process is admitted");
        for (through, who) in [(Some("so.tilo.other"), "another app"), (None, "a person")] {
            let refused = call(through, "sneaky").expect_err(who);
            assert!(
                refused
                    .to_string()
                    .contains("Only the Discord bridge relays"),
                "{who} is refused with the action's reason: {refused}"
            );
        }

        let relayed = format!("{:?}", rt.read(&bridge, "relayed").unwrap());
        assert!(
            !relayed.contains("sneaky"),
            "a refused call changed nothing: {relayed}"
        );
    }

    #[test]
    fn a_press_in_the_apps_window_is_the_person_through_that_app() {
        let app = App::compile(SOURCE, &[]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        app.load(&rt);
        let bridge = rt.create("Bridge").unwrap();
        let ada = person("ada");
        let window = rt
            .open_view(&ada, &app.view("bridge"), vec![Value::resource(&bridge)])
            .unwrap();

        window.press(&app.anchor("bridge", "noted")).unwrap();
        let Value::List(noted) = rt.read(&bridge, "relayed").unwrap() else {
            panic!("the bridge holds what was noted");
        };
        let [Value::Ref(noted)] = noted.as_slice() else {
            panic!("one press notes once: {noted:?}");
        };
        assert_eq!(
            rt.read(&noted.target, "through").unwrap(),
            Value::text("so.tilo.bridge"),
            "the press went through the window's app"
        );
        assert_eq!(
            rt.read(&noted.target, "text").unwrap(),
            Value::text("ada"),
            "the person pressed, not the app"
        );

        // The window's app is not another app's process: the Discord bridge's action stays its own.
        let refused = window
            .press(&app.anchor("bridge", "relayed"))
            .expect_err("a press in another app's window is not the bridge");
        assert!(
            refused
                .to_string()
                .contains("Only the Discord bridge relays"),
            "{refused}"
        );
    }
}
