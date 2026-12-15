//! The runtime provides every import the compiler can emit, with the same signature.

use tilolang::types::Vt;
use tilolang_runtime::abi::IMPORTS;

fn letters(types: &[Vt]) -> String {
    types
        .iter()
        .map(|t| match t {
            Vt::I32 => 'i',
            Vt::I64 => 'l',
            Vt::F64 => 'f',
        })
        .collect()
}

#[test]
fn every_compiler_import_has_a_host_with_the_same_signature() {
    for imp in tilolang::abi::Imp::ALL {
        let row = IMPORTS
            .iter()
            .find(|(_, name, _, _)| *name == imp.name())
            .unwrap_or_else(|| panic!("the runtime has no import `{}`", imp.name()));
        assert_eq!(row.2, letters(imp.params()), "params of {}", imp.name());
        assert_eq!(row.3, letters(imp.results()), "results of {}", imp.name());
    }
}

#[test]
fn a_package_built_before_quantity_text_still_links() {
    let w = crate::support::World::new();
    let wasm = crate::support::Wat::new()
        .func(r#"(func (export "a_size") (result i32) (call $tl_size_text (i64.const 1500000) (i64.const 0)))(func (export "a_of") (result i32) (call $tl_size_of (i64.const 2200000) (i64.const 3600000) (i64.const 0)))"#)
        .build();
    let meta = crate::support::meta(serde_json::json!({"app": "x.old", "actions": [
        {"id": "size", "name": "size", "class": "read", "result": "Text"},
        {"id": "of", "name": "of", "class": "read", "result": "Text"}]}));
    w.rt.load_package(&wasm, meta).unwrap();
    let text = |name: &str| match w.rt.invoke_action(&w.me, (name, vec![])).unwrap() {
        tilolang_runtime::InvokeOutcome::Done(tilolang_runtime::Value::Text(text)) => text,
        other => panic!("not a text: {other:?}"),
    };
    assert_eq!(text("size"), "1.5 MB");
    assert_eq!(text("of"), "2.2 MB of 3.6 MB");
    let lock = tilolang::ids::IdsLock::parse(tilolang::stdlib::IDS).unwrap();
    assert!(lock.retired().any(|(n, i)| n == "mib" && i == "razyaukq"));
}
