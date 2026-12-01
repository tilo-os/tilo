//! A package that carries its own Rust: the module its crate compiled to rides in the package's
//! module, the runtime loads it when it loads the package, and the view it draws is built of the
//! toolkit's components whose controls run the actions the tilolang view handed it.
//!
//! The guests here are written in the text format, answering one fixed reply, so the test needs
//! no wasm toolchain; `tilolang-cli`'s outside-repo test builds a real crate with the SDK.

#[cfg(test)]
mod cases {
    use crate::support::*;
    use tilolang_runtime::{InvokeOutcome, Runtime, Value};

    const SOURCE: &str = r#"app t.rung "Rung"

type Counter {
    value: Int merge counter
}

root Counter

default view board for Counter

action increment(c: Counter) {
    c.value += 1
}

action reset(c: Counter) {
    c.value -= c.value
}

view board(c: Counter) {
    engine.view("board", "{c.value}", places: [c])
}
"#;

    /// A module speaking the package Rust interface that answers every ask with `answer`.
    fn guest(answer: &serde_json::Value, imports: &str) -> Vec<u8> {
        let bytes = serde_json::to_vec(answer).unwrap();
        let data = bytes.iter().fold(String::new(), |mut data, byte| {
            use std::fmt::Write as _;
            let _ = write!(data, "\\{byte:02x}");
            data
        });
        let packed = (1024_u64 << 32) | u64::try_from(bytes.len()).unwrap();
        wat::parse_str(format!(
            r#"(module
                {imports}
                (memory (export "memory") 1)
                (data (i32.const 1024) "{data}")
                (func (export "tilolang_rust_abi") (result i32) i32.const 1)
                (func (export "tilolang_rust_buffer") (param i32) (result i32) i32.const 0)
                (func (export "tilolang_rust_call") (param i32) (result i64) i64.const {packed}))"#
        ))
        .unwrap()
    }

    fn board() -> serde_json::Value {
        let tree = serde_json::json!({
            "kind": "stack",
            "children": [
                {"kind": "ui.Text", "props": {"value": "drawn in Rust", "role": "title"}},
                {"kind": "ui.Button", "key": "add", "props": {"label": "Add one"},
                 "on": {"press": {"run": "increment", "args": [{"place": 0}]}}},
            ],
        });
        serde_json::json!({ "ok": tree.to_string() })
    }

    tilo_test_env::scenario! {
        fn a_package_s_rust_draws_its_view_and_its_controls_run_the_package_s_actions;

        phase the_view_is_the_toolkit_s_components_and_its_button_runs_the_action;
        {
            let mut app = App::compile(SOURCE, &[]);
            app.compiled.wasm = tilolang::meta::with_rust(&app.compiled.wasm, &guest(&board(), ""));
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            app.load(&rt);
            let c = rt.create("Counter").unwrap();
            let view = rt
                .open_view(&me(), &app.view("board"), vec![Value::resource(&c)])
                .unwrap();
            let texts = of_kind(view.tree(), "ui.Text");
            assert_eq!(texts[0].props["value"], Value::text("drawn in Rust"), "{}", dump(view.tree()));
            let buttons = of_kind(view.tree(), "ui.Button");
            let [button] = buttons.as_slice() else { panic!("{}", dump(view.tree())) };
            let key = button.key.clone();
            assert_eq!(key.rsplit('.').next(), Some("add"), "{key}");
            assert!(matches!(view.press(&key).unwrap(), InvokeOutcome::Done(_)));
            assert_eq!(rt.read(&c, "value").unwrap(), Value::Int(1));
        }

        phase the_package_s_rust_answers_its_engine_asks_and_no_other_app_s;
        {
            let mut app = App::compile(SOURCE, &[]);
            let shout = serde_json::json!({ "ok": "HELLO" });
            app.compiled.wasm = tilolang::meta::with_rust(&app.compiled.wasm, &guest(&shout, ""));
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            app.load(&rt);
            assert_eq!(tilolang_engine::answer("t.rung", "shout", "hello"), Ok("HELLO".to_owned()));
            assert!(tilolang_engine::answer("t.other", "shout", "hello").is_err());
            assert!(
                tilolang_engine::view("t.other", "board", "").is_err(),
                "an app that carries no Rust draws no Rust view"
            );
        }

        phase a_control_reaching_past_its_package_or_its_view_stops_the_view;
        {
            let refused = |press: serde_json::Value| {
                let mut app = App::compile(SOURCE, &[]);
                let tree = serde_json::json!({
                    "kind": "ui.Button", "props": {"label": "Wipe"}, "on": {"press": press},
                });
                let answer = serde_json::json!({ "ok": tree.to_string() });
                app.compiled.wasm =
                    tilolang::meta::with_rust(&app.compiled.wasm, &guest(&answer, ""));
                let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
                app.load(&rt);
                let c = rt.create("Counter").unwrap();
                rt.open_view(&me(), &app.view("board"), vec![Value::resource(&c)])
                    .err()
                    .expect("the view is refused")
                    .to_string()
            };
            let undeclared = refused(serde_json::json!({ "run": "wipe" }));
            assert!(
                undeclared.contains("`wipe`") && undeclared.contains("does not declare"),
                "{undeclared}"
            );
            let unhanded =
                refused(serde_json::json!({ "run": "increment", "args": [{"place": 3}] }));
            assert!(
                unhanded.contains("resource 3") && unhanded.contains("handed 1"),
                "{unhanded}"
            );
        }

        phase rust_that_imports_anything_is_refused_with_the_package;
        {
            let mut app = App::compile(SOURCE, &[]);
            let reaching = guest(&board(), r#"(import "env" "open" (func (param i32)))"#);
            app.compiled.wasm = tilolang::meta::with_rust(&app.compiled.wasm, &reaching);
            let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
            let refused = rt.load_compiled(&app.compiled).unwrap_err().to_string();
            assert!(refused.contains("env::open"), "{refused}");
        }
    }
}
