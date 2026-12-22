//! A view written in one package and shown from another resolves in the scope of the package
//! that declared it: its own `use` names are its own there, and the package showing it gains none
//! of them. A build that was given no package the view reads says so, naming both.

use crate::common::{compile_with, validate};
use tilolang::{Compiled, PackageMeta};

const OTHER: &str = r#"app so.tilo.scoped.other "Other"

fn label() -> Text {
    "from the other"
}
"#;

const LIB: &str = r#"app so.tilo.scoped.lib "Lib"

use so.tilo.scoped.other as other

type Card {
    title: Text
}

template view card(c: Card) {
    ui.Text("{c.title}: {other.label()}")
}
"#;

fn lib_and_other() -> (Compiled, PackageMeta) {
    let other = compile_with(OTHER, &[]).unwrap_or_else(|d| panic!("{d:#?}"));
    let lib =
        compile_with(LIB, std::slice::from_ref(&other.meta)).unwrap_or_else(|d| panic!("{d:#?}"));
    (lib, other.meta)
}

/// A package that shows the library's view; `body` is its code after the library's `use`.
fn caller(body: &str) -> String {
    format!("app so.tilo.scoped.caller \"Caller\"\n\nuse so.tilo.scoped.lib as lib\n{body}")
}

tilo_test_env::scenario! {
    fn template_scope_1;

    phase a_view_resolves_its_own_packages_uses_where_it_expands;
    // The caller imports the library and never the package the library's view reads: the view
    // compiles, and the caller's metadata says it uses that package, since the code it expands
    // calls it.
    {
        let (lib, other) = lib_and_other();
        let src = caller("type Notes {\n    title: Text\n}\n\nview window(n: Notes) {\n    lib.card(c: lib.Card(title: \"Hi\"))\n}\n");
        let compiled = compile_with(&src, &[lib.meta, other.clone()])
            .unwrap_or_else(|d| panic!("{d:#?}"));
        validate(&compiled.wasm);
        assert!(
            compiled.meta.uses.contains(&other.app),
            "the caller's code expands a call into the library's package, so it uses it: {:?}",
            compiled.meta.uses
        );
    }

    phase the_caller_cannot_write_the_librarys_alias_itself;
    // The view's names are the library's, in the library's scope: the package showing it writes
    // `other.label()` and is told it knows no `other`, though the same name in the library works.
    {
        let (lib, other) = lib_and_other();
        let src = caller("type Notes {\n    title: Text\n}\n\nview window(n: Notes) {\n    lib.card(c: lib.Card(title: \"Hi\"))\n    ui.Text(other.label())\n}\n");
        let diags = compile_with(&src, &[lib.meta, other]).expect_err("the caller gains no name of the library's");
        let codes: Vec<&str> = diags.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["E014"], "{diags:#?}");
        assert!(
            diags[0].message.contains("unknown name `other`"),
            "{}",
            diags[0].message
        );
    }

    phase a_build_given_no_package_a_view_reads_says_which_it_is;
    // A view whose package was compiled without one of its `use`s cannot expand, and nothing the
    // caller writes makes it: the error names the missing package and the one that reads it.
    {
        let (lib, other) = lib_and_other();
        let src = caller("type Notes {\n    title: Text\n}\n\nview window(n: Notes) {\n    lib.card(c: lib.Card(title: \"Hi\"))\n}\n");
        let diags = compile_with(&src, &[lib.meta]).expect_err("a package the view reads is missing");
        let codes: Vec<&str> = diags.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["E014"], "{diags:#?}");
        let message = &diags[0].message;
        assert!(
            message.contains(&other.app) && message.contains("so.tilo.scoped.lib"),
            "the error names the package read and the view's own: {message}"
        );
    }
}

#[test]
fn a_template_can_frame_another_use_of_itself_in_the_callers_content() {
    let src = r#"app so.tilo.nesting "Nesting"

template view frame(content: View) {
    stack {
        content
    }
}

template view detail_panel(content: View) {
    frame {
        ui.Text("Heading")
        content
    }
}

type Notes {
    title: Text
}

view window(n: Notes) {
    frame {
        detail_panel {
            frame {
                ui.Text("Body")
            }
        }
    }
}
"#;
    let compiled = compile_with(src, &[]).unwrap_or_else(|d| panic!("{d:#?}"));
    validate(&compiled.wasm);
}

#[test]
fn passing_a_recursive_call_through_another_templates_content_is_still_an_error() {
    let src = r#"app so.tilo.nesting "Nesting"

template view frame(content: View) {
    stack {
        content
    }
}

template view detail_panel() {
    frame {
        detail_panel()
    }
}

type Notes {
    title: Text
}

view window(n: Notes) {
    detail_panel()
}
"#;
    let errors = compile_with(src, &[]).expect_err("the detail_panel expands itself");
    assert!(
        errors
            .iter()
            .any(|d| d.code == "E061" && d.message.contains("detail_panel")),
        "{errors:#?}"
    );
}
