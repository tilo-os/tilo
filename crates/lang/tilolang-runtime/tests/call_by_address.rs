//! A call by address: the dispatch answers, or refuses in the words the code reads.

#[cfg(test)]
mod cases {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::support::*;
    use serde_json::{Value as Json, json};
    use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
    use tilolang_runtime::run::RunOutcome;
    use tilolang_runtime::{ActionRef, InvokeOutcome, Runtime, Value};

    const SOURCE: &str = r#"app so.tilo.probe "Probe"

action find(arguments: json.Value) -> json.Value {
    call("so.tilo.notes/notes/n1", "find", arguments)
}

action try_find(arguments: json.Value) -> Text {
    match try_call("so.tilo.notes/notes/n1", "find", arguments) {
        .ok(found) => json.encode(found),
        .err(why) => why,
    }
}
"#;

    #[derive(Clone, Default)]
    struct Answers {
        refusal: Rc<RefCell<Option<String>>>,
        /// The calls go out later: each waits under this id.
        later: Rc<RefCell<Option<String>>>,
    }

    impl Invoker for Answers {
        fn invoke(&self, invocation: &Invocation) -> Invoked {
            panic!("a call by address is the dispatch's call: {invocation:?}");
        }

        fn call(&self, address: &str, arguments: &Json) -> Invoked {
            let wanted = ("so.tilo.notes/notes/n1#find", &json!({"query": "x"}));
            if (address, arguments) != wanted {
                return Invoked::Refused(format!("unexpected call {address} {arguments}"));
            }
            if let Some(call) = self.later.borrow().clone() {
                return Invoked::Pending(call);
            }
            match self.refusal.borrow().clone() {
                Some(why) => Invoked::Refused(why),
                None => Invoked::Done(Value::Json(Box::new(json!({"matches": 5})))),
            }
        }
    }

    #[test]
    fn a_call_reads_the_dispatchs_answer_and_its_refusal() {
        let dispatch = Answers::default();
        let app = App::compile(SOURCE, &[]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        rt.set_foreign_invoker(dispatch.clone());
        app.load(&rt);
        let run = |name: &str| {
            let action = app.action(name);
            let arguments = Value::Json(Box::new(json!({"query": "x"})));
            rt.invoke_action(&me(), (action.as_str(), vec![arguments]))
        };
        let answer = || InvokeOutcome::Done(Value::Json(Box::new(json!({"matches": 5}))));
        assert_eq!(run("find").expect("the call ran"), answer());
        *dispatch.refusal.borrow_mut() = Some("You may not read this note".to_owned());
        assert_eq!(
            run("try_find").expect("the try ran"),
            InvokeOutcome::Done(Value::Text("You may not read this note".to_owned())),
            "the refusal reaches the code in the dispatch's own words"
        );
        let err = run("find").expect_err("a call fails the action with the refusal");
        assert!(
            err.to_string().contains("You may not read this note"),
            "{err}"
        );
    }

    /// A call that cannot go out yet waits: the run stops at it, and goes on once its answer is
    /// given, reading it as the call's value. A refusal given later reaches the code in the
    /// dispatch's words, as one given at once does, and never ends the run itself.
    #[test]
    fn a_call_that_goes_out_later_goes_on_with_its_answer() {
        let dispatch = Answers::default();
        *dispatch.later.borrow_mut() = Some("call-1".to_owned());
        let app = App::compile(SOURCE, &[]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        rt.set_foreign_invoker(dispatch);
        app.load(&rt);
        let waits = |name: &str| {
            let action = app.action(name);
            let arguments = Value::Json(Box::new(json!({"query": "x"})));
            match rt.invoke_action(&me(), (action.as_str(), vec![arguments])) {
                Ok(InvokeOutcome::Waits { run, call }) => {
                    assert_eq!(call, "call-1", "the run waits on the call it made");
                    run
                }
                other => panic!("{name} waits for its call: {other:?}"),
            }
        };
        let found = json!({"matches": 5});
        let run = waits("find");
        assert_eq!(
            rt.answer_call(&run, Invoked::Done(Value::Json(Box::new(found.clone()))))
                .expect("the run goes on"),
            RunOutcome::Done(Value::Json(Box::new(found))),
        );
        let run = waits("try_find");
        assert_eq!(
            rt.answer_call(
                &run,
                Invoked::Refused("You may not read this note".to_owned())
            )
            .expect("a refusal is the code's to read"),
            RunOutcome::Done(Value::Text("You may not read this note".to_owned())),
        );
    }

    /// `many` applies one action over many items as one change. An action that calls another
    /// by address makes a change per call, so `many` refuses it rather than running it.
    #[test]
    fn many_refuses_an_action_that_calls_by_address() {
        let app = App::compile(SOURCE, &[]);
        let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
        rt.set_foreign_invoker(Answers::default());
        app.load(&rt);
        let find = |query: &str| {
            Value::Action(ActionRef::new(
                app.action("find"),
                vec![Value::Json(Box::new(json!({ "query": query })))],
            ))
        };
        let many = ActionRef::new("$many", vec![Value::List(vec![find("x"), find("y")])]);
        let err = rt
            .invoke_action(&me(), many)
            .expect_err("`many` refuses an action that calls by address");
        assert!(err.to_string().contains("makes a change per call"), "{err}");
    }
}
