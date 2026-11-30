//! `invoker.app()`: the app whose process a call came through, as the daemon attested it. An
//! action admits one app's process by it and refuses another app's, and a person's own call.
//! A person's press in an app's window is theirs, through that app.
//!
//! `invoker.holds_connection()`: whether that process is the program the daemon launched for the
//! app's connection, as the host verified its launch attestation. Only that program does; the
//! app's other processes, the app by itself and a person pressing in its window do not.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{Runtime, Through, Value};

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

/// What only the program launched for the app's connection may do: carry a change outside.
action carry(b: Bridge, text: Text) {
    require invoker.holds_connection() "Only the connection's program carries"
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
        button("Carry", on: carry(b, "pressed")) as carried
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
                through.map(Through::app),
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
    fn only_the_program_launched_for_the_connection_holds_it() {
        let app = App::compile(SOURCE, &[]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        app.load(&rt);
        let bridge = rt.create("Bridge").unwrap();
        let carry = app.action("carry");
        let call = |who: &tilolang_runtime::Actor, through: Option<Through<'_>>, text: &str| {
            rt.invoke_admitted_through(
                who,
                through,
                (
                    carry.as_str(),
                    vec![Value::resource(&bridge), Value::text(text)],
                ),
                None,
            )
        };
        let launched = Through {
            app: "so.tilo.bridge",
            holds_connection: true,
        };

        call(&person("ada"), Some(launched), "carried")
            .expect("the program launched for Ada's connection carries");
        let itself =
            tilolang_runtime::Actor::App(tilolang_runtime::ids::AppId::new("so.tilo.bridge"));
        for (who, through, what) in [
            (
                person("ada"),
                Some(Through::app("so.tilo.bridge")),
                "another process of the app",
            ),
            (person("ada"), None, "the person by themselves"),
            (itself, None, "the app by itself"),
        ] {
            let refused = call(&who, through, "sneaky").expect_err(what);
            assert!(
                refused
                    .to_string()
                    .contains("Only the connection's program carries"),
                "{what} is refused with the action's reason: {refused}"
            );
        }

        let Value::List(relayed) = rt.read(&bridge, "relayed").unwrap() else {
            panic!("the bridge holds what was carried");
        };
        let [Value::Ref(carried)] = relayed.as_slice() else {
            panic!("only the launched program's call changed anything: {relayed:?}");
        };
        assert_eq!(
            rt.read(&carried.target, "text").unwrap(),
            Value::text("carried")
        );
    }

    #[test]
    fn a_press_in_the_apps_window_is_the_person_and_holds_no_connection() {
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

        // A press in the app's own window goes through the app, and is still no program launched
        // for its connection.
        let refused = window
            .press(&app.anchor("bridge", "carried"))
            .expect_err("a press in the app's window is not the connection's program");
        assert!(
            refused
                .to_string()
                .contains("Only the connection's program carries"),
            "{refused}"
        );
    }
}
