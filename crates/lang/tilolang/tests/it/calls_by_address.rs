//! `actions.call` names the action it calls by its address. Named by a literal the compiler can
//! read, the call is that action's: the action making it is classed by it, a write as a write and
//! a read as a read. Built as the code runs, the call's class is decided where it is admitted, and
//! the action making it is published as one whose effect depends on what it calls.

use std::fmt::Write as _;

use crate::common::{compile, compile_with};
use tilolang::types::EffectClass;

const NOTES: &str = r#"app t.notes "Notes"

type Note {
    text: Text
}

action write(n: Note, text: Text) {
    n.text = text
}

action peek(n: Note) -> Text {
    return n.text
}
"#;

/// The calling package, its actions each calling `address` (a tilolang string, quotes included).
fn caller(addresses: &[(&str, &str)]) -> String {
    let mut src = String::from(
        "app t.caller \"Caller\"\nuse t.notes as notes\nuse tilo.actions as actions\n\n\
         fn empty() -> Option<json.Value> {\n    match json.parse(\"\\{\\}\") {\n        \
         .ok(value) => .some(value),\n        .err(why) => .none,\n    }\n}\n",
    );
    for (name, address) in addresses {
        let _ = write!(
            src,
            "\naction {name}(verb: Text) {{\n    if let ask = empty() {{\n        \
             actions.call(address: {address}, arguments: ask)\n    }}\n}}\n"
        );
    }
    // An action that calls one of these by name reaches what it reaches.
    src.push_str("\naction through(verb: Text) {\n    built(verb)\n}\n");
    src
}

#[test]
fn a_call_by_a_literal_address_is_the_action_it_names() {
    let notes = compile(NOTES).meta;
    let src = caller(&[
        ("save", "\"t.notes/notes.note:1#write\""),
        ("look", "\"t.notes/notes.note:1#peek\""),
        ("built", "\"t.notes/notes.note:1#{verb}\""),
        ("nowhere", "\"t.notes/notes.note:1#missing\""),
    ]);
    let compiled =
        compile_with(&src, &[notes, tilolang::actions_meta()]).unwrap_or_else(|d| panic!("{d:#?}"));
    let action = |name: &str| {
        compiled
            .meta
            .actions
            .iter()
            .find(|action| action.name == name)
            .unwrap_or_else(|| panic!("the caller declares `{name}`"))
            .clone()
    };

    let save = action("save");
    assert_eq!(
        save.class,
        EffectClass::Undoable,
        "a write by address is a write"
    );
    assert!(!save.calls_by_address, "its address names what it calls");

    let look = action("look");
    assert_eq!(look.class, EffectClass::Read, "a read by address is a read");
    assert!(!look.calls_by_address);

    let built = action("built");
    assert!(
        built.calls_by_address,
        "an address built as the code runs is decided where the call is admitted"
    );
    assert_eq!(
        built.class,
        EffectClass::Read,
        "and adds no class of its own here, so a read made that way asks nobody"
    );

    let nowhere = action("nowhere");
    assert!(
        nowhere.calls_by_address,
        "an address naming no action known here is decided where it is admitted"
    );

    let through = action("through");
    assert!(
        through.calls_by_address,
        "an action calling one that calls by a built address depends on what that calls too"
    );
}
