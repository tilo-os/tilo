//! The emitted modules validate and have the shape `codegen` describes.

use crate::common::{compile, compile_fixture, compile_with, fixture, todo_meta, validate};
use tilolang::abi::Imp;
use tilolang::{Compiled, PackageMeta};
use wasmparser::{Parser, Payload};

struct Shape {
    imports: Vec<(String, String)>,
    exports: Vec<String>,
    data_segments: usize,
    custom: Vec<String>,
}

fn shape(wasm: &[u8]) -> Shape {
    let mut s = Shape {
        imports: Vec::new(),
        exports: Vec::new(),
        data_segments: 0,
        custom: Vec::new(),
    };
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.expect("parses") {
            Payload::ImportSection(r) => {
                for imp in r.into_imports() {
                    let imp = imp.expect("import");
                    s.imports
                        .push((imp.module.to_string(), imp.name.to_string()));
                }
            }
            Payload::ExportSection(r) => {
                for e in r {
                    s.exports.push(e.expect("export").name.to_string());
                }
            }
            Payload::DataSection(r) => s.data_segments = r.count() as usize,
            Payload::CustomSection(c) => s.custom.push(c.name().to_string()),
            _ => {}
        }
    }
    s
}

fn assert_shape(c: &Compiled) {
    validate(&c.wasm);
    let s = shape(&c.wasm);
    let known: Vec<&str> = Imp::ALL.iter().map(|i| i.name()).collect();
    for (module, name) in &s.imports {
        assert_eq!(module, "tl");
        assert!(
            known.contains(&name.as_str()),
            "import {name} is not in the host import table"
        );
    }
    assert!(s.exports.contains(&"memory".to_string()));
    for a in &c.meta.actions {
        assert!(s.exports.contains(&format!("a_{}", a.id)));
    }
    for v in &c.meta.views {
        assert!(s.exports.contains(&format!("v_{}", v.id)));
    }
    for f in &c.meta.fns {
        assert!(s.exports.contains(&format!("n_{}", f.id)));
    }
    assert!(s.custom.contains(&"tilolang.meta".to_string()));
    // The module carries the build's metadata, less what only the build reads: the words, which
    // its source catalogue carries, and what each view reaches, which the manifest declares.
    let mut carried = c.meta.clone();
    carried.words.clear();
    for view in &mut carried.views {
        view.reaches.clear();
    }
    assert_eq!(PackageMeta::from_wasm(&c.wasm).as_ref(), Some(&carried));
    assert!(
        tilolang::meta::locales_from_wasm(&c.wasm)
            .iter()
            .any(|(locale, _)| locale == tilolang::messages::SOURCE_LOCALE),
        "the module carries its source catalogue"
    );
    assert_eq!(c.meta.module_hash.len(), 64);
}

tilo_test_env::scenario! {
    /// The emitted modules validate and have the shape `codegen` describes.
    fn the_emitted_modules_validate_and_have_their_shape;

    phase the_counter_validates_and_has_the_module_shape;
    {
        let c = compile_fixture("counter.tl", &[]);
        assert_shape(&c);
        let s = shape(&c.wasm);
        assert!(s.data_segments >= 1, "string literals are data segments");
        let names: Vec<&str> = s.imports.iter().map(|(_, n)| n.as_str()).collect();
        for want in [
            "str_lit",
            "res_add_i",
            "res_get_i",
            "ui_node",
            "int_to_str",
            "ui_on",
            "ui_anchor",
            "ui_child",
            "act_ref",
            "list_new",
            "list_push_h",
        ] {
            assert!(names.contains(&want), "{want} missing from {names:?}");
        }
        assert!(!names.contains(&"invoke"));
    }

    phase the_todo_app_validates;
    {
        let c = compile_fixture("todo.tl", &[]);
        assert_shape(&c);
        let names: Vec<String> = shape(&c.wasm).imports.into_iter().map(|(_, n)| n).collect();
        for want in [
            "coll_insert",
            "coll_remove",
            "coll_move",
            "rec_new",
            "rec_set_h",
            "ui_bind",
        ] {
            assert!(names.contains(&want.to_string()), "{want} missing");
        }
        // The Bool field default and the checkbox bind use the field ids as string literals.
        let list = c
            .meta
            .types
            .iter()
            .find(|t| t.name == "TodoList")
            .expect("type");
        assert_eq!(
            list.fields
                .iter()
                .find(|f| f.name == "items")
                .map(|f| f.merge),
            Some(tilolang::types::MergeKind::Structural)
        );
        let todo = c
            .meta
            .types
            .iter()
            .find(|t| t.name == "Todo")
            .expect("type");
        assert_eq!(todo.fields[1].default, Some(serde_json::json!(false)));
    }

    phase an_action_that_invokes_a_foreign_action_validates;
    {
        let c = compile_with(&fixture("cleanup.tl"), &[todo_meta()]).expect("compiles");
        assert_shape(&c);
        let names: Vec<String> = shape(&c.wasm).imports.into_iter().map(|(_, n)| n).collect();
        assert!(names.contains(&"invoke".to_string()));
        assert!(names.contains(&"act_ref".to_string()));
    }

    phase a_call_member_is_played_at_the_volume_the_checker_types;
    {
        // `set_call_volume` takes the percent as a Float (the checker types `50.to_float()` so), and
        // the import it calls must take an f64: a table that said i32 emitted an f64 where the
        // module declared one, and every package drawing the call view compiled to a module the
        // host refused.
        let src = "type Call {\n    title: Text\n}\n\
        view member(of: Call, who: Actor) {\n    ui.MenuItem(\"volume\") {\n        on choose: set_call_volume(of, who, 50.to_float())\n    }\n}";
        let c = crate::common::compile_body(src);
        assert_shape(&c);
        assert!(
            shape(&c.wasm)
                .imports
                .into_iter()
                .any(|(_, name)| name == "act_call_volume")
        );
    }

    phase control_flow_and_scalars_validate;
    {
        let src = "type T {\n    n: Int\n    f: Float\n    b: Bool\n    s: Text\n}\n\
        fn calc(a: Int, b: Float, ok: Bool) -> Float {\n    let x = a.to_float() * b\n    if ok and a > 2 or not ok {\n        x = x + 1.5\n    }\n    for i in [1, 2, 3] {\n        x += i.to_float()\n    }\n    return if x > 0.0 { -x } else { x / 2.0 }\n}\n\
        fn label(a: Int, s: Text) -> Text {\n    if s < \"m\" {\n        return \"{a}{s}\"\n    }\n    return s + \"!\"\n}\n\
        action put(t: T, v: Int) -> Int {\n    t.n = v\n    t.f = 1.5\n    t.b = true\n    t.s = \"x\"\n    return t.n\n}\n\
        fn opt(t: T) -> Int {\n    let o: Option<Int> = t.n\n    let base = match o {\n        .some(n) => n,\n        .none => 0,\n    }\n    return base + [1, 2].filter(x -> x > 1).count(y -> y > 0) + (1, \"a\").len()\n}";
        let c = crate::common::compile_body(src.replace("+ (1, \"a\").len()", "").as_str());
        assert_shape(&c);
    }

    phase enums_matches_and_block_values_validate;
    {
        let src = "enum Shape {\n    dot\n    line\n    disc\n}\n\
        type Dot {\n    on: Bool\n}\ntype Disc {\n    r: Float\n    label: Text\n}\ntype Mark = Dot | Disc\n\
        type P {\n    s: Shape\n    o: Option<Shape>\n    marks: Collection<Mark>\n    pick: Option<Mark>\n}\n\
        fn size(m: Mark) -> Float {\n    match m {\n        d: Dot => if d.on { 1.0 } else { 0.0 },\n        c: Disc => {\n            if c.label == \"\" {\n                return c.r\n            }\n            c.r * 2.0\n        }\n    }\n}\n\
        fn same(a: Shape, b: Shape) -> Bool {\n    a == b\n}\n\
        action swap(p: P) {\n    p.o = .some(p.s)\n    p.s = .disc\n    let m = p.marks.insert(Disc(r: 1.5, label: \"x\"))\n    p.pick = m\n    match p.o {\n        .some(_) => {\n            p.s = .dot\n        }\n        .none => {}\n    }\n}\n\
        view v(p: P) {\n    state shown: Shape = .dot\n    state n: Text\n    match p.s {\n        .dot => text(\"dot\"),\n        .line => text(n),\n        .disc => stack(gap: .tight) {\n            text(\"disc\")\n        }\n    }\n    for m in p.marks {\n        match m {\n            d: Dot => text(\"dot\"),\n            c: Disc => text(c.label),\n        }\n    }\n    button(\"Line\", on: set(shown, .line))\n    input(bind: n, placeholder: \"Text\")\n}";
        let c = crate::common::compile_body(src);
        assert_shape(&c);
        let names: Vec<String> = shape(&c.wasm).imports.into_iter().map(|(_, n)| n).collect();
        for want in [
            "enum_new",
            "enum_is",
            "ref_is",
            "value_eq",
            "state_get",
            "act_set",
            "ui_bind_state",
        ] {
            assert!(
                names.contains(&want.to_string()),
                "{want} is not imported: {names:?}"
            );
        }
    }

    phase a_ui_loop_is_one_node_whose_rows_are_views_of_their_own;
    {
        // The todo list's rows are an inline `row { ... }`: its body becomes a view on the item.
        let c = compile_fixture("todo.tl", &[]);
        let row = c
            .meta
            .views
            .iter()
            .find(|v| v.id.ends_with("~row0"))
            .expect("the loop body's view");
        assert_eq!(row.params[0].name, "item");
        assert_eq!(row.params.last().map(|p| p.name.as_str()), Some("$key"));
        // The host keys the rows (by the item's id, or a plain value's place): the module builds
        // no keys and walks no list for the loop.
        let plain = compile(
            "app t.y \"Y\"\nview v(l: List<Int>) {\n    for x in l {\n        text(\"{x}\")\n    }\n}\n",
        );
        assert_shape(&plain);
        let names: Vec<String> = shape(&plain.wasm)
            .imports
            .into_iter()
            .map(|(_, n)| n)
            .collect();
        for unused in ["list_get_i", "ref_id"] {
            assert!(!names.contains(&unused.to_owned()), "{unused} in {names:?}");
        }
        // A body that is one view call on the item calls that view per row: no view is made.
        let direct = compile(
            "app t.d \"D\"\nview one(n: Int) {\n    text(\"{n}\")\n}\nview v(l: List<Int>) {\n    stack {\n        for x in l {\n            one(x)\n        }\n    }\n}\n",
        );
        assert_eq!(direct.meta.views.len(), 2, "{:?}", direct.meta.views);
    }

    phase views_call_views_and_apply_foreign_views;
    {
        let src = "app t.z \"Z\"\nview inner(n: Int) {\n    text(\"{n}\")\n}\nview outer() {\n    stack {\n        for i in [1, 2] {\n            inner(i)\n        }\n    }\n}\n";
        let c = compile(src);
        assert_shape(&c);
    }

    phase a_packages_catalogues_travel_in_its_module;
    // A package's catalogues travel in its module (`tilolang.locales`, i18n.md): the module still
    // validates, its hash is the module's without them, and they read back as they were written.
    {
        let source = tilolang::PackageSource::single(&fixture("counter.tl")).with_locales([
            ("de-DE".to_owned(), "d-x = Zähler\n".to_owned()),
            ("en-US".to_owned(), "d-x = Counter\n".to_owned()),
        ]);
        let with = tilolang::compile_package_source_with(
            &source,
            &tilolang::IdsLock::new(),
            &[],
            &mut tilolang::SeededEntropy(7),
        )
        .expect("compiles");
        let without = compile_fixture("counter.tl", &[]);
        validate(&with.wasm);
        assert!(
            shape(&with.wasm)
                .custom
                .contains(&"tilolang.locales".to_string())
        );
        assert_eq!(with.meta.module_hash, without.meta.module_hash);
        // The module carries the source catalogue its sources write, not the copy on disk beside
        // them, and the source language comes first; a translation travels as it stands.
        let locales = tilolang::meta::locales_from_wasm(&with.wasm);
        assert_eq!(locales.len(), 2);
        assert_eq!(locales[0].0, "en-US");
        assert!(
            locales[0]
                .1
                .contains(".doc = A counter that several people can bump at once."),
            "{}",
            locales[0].1
        );
        assert!(!locales[0].1.contains("d-x = Counter"), "{}", locales[0].1);
        assert_eq!(
            locales[1],
            ("de-DE".to_owned(), "d-x = Zähler\n".to_owned())
        );
        // The same package with no translations beside its sources carries its source catalogue
        // alone: what the build writes from the sources, never a copy on disk.
        let source = tilolang::meta::locales_from_wasm(&without.wasm);
        assert_eq!(source.len(), 1, "{source:?}");
        assert_eq!(source[0].0, tilolang::messages::SOURCE_LOCALE, "{source:?}");
    }

    phase large_catalogues_and_source_locations_fit_without_losing_their_text;
    {
        use tilolang::meta::{self, Line};
        let lines: Vec<_> = (1..=500).map(|line| Line {
            export: format!("action_{line}"),
            file: "accounts.tl".into(),
            line,
        }).collect();
        use std::fmt::Write as _;
        let mut text = String::new();
        for n in 1..=500 {
            writeln!(text, "label-{n} = Übertragung {n}").unwrap();
        }
        let locales = vec![("de-DE".to_owned(), text)];
        let mut wasm = wasm_encoder::Module::new().finish();
        meta::append_lines(&mut wasm, &lines);
        meta::append_locales(&mut wasm, &locales);
        validate(&wasm);
        assert!(wasm.len() < locales[0].1.len());
        assert_eq!(meta::lines_from_wasm(&wasm), lines);
        assert_eq!(meta::locales_from_wasm(&wasm), locales);
        *wasm.last_mut().unwrap() ^= 1;
        assert!(meta::locales_from_wasm(&wasm).is_empty());
        assert_eq!(meta::lines_from_wasm(&wasm), lines);

        // A previous compiler wrote plain JSON even for large sections.
        let mut old = wasm_encoder::Module::new();
        old.section(&wasm_encoder::CustomSection {
            name: meta::LOCALES_SECTION.into(),
            data: serde_json::to_vec(&locales).unwrap().into(),
        });
        assert_eq!(meta::locales_from_wasm(&old.finish()), locales);
    }

    phase a_file_is_a_field_and_a_parameters_type;
    // A `File` reaches the metadata as the type it is, so a host reads a field's and a
    // parameter's type as the file it holds.
    {
        let compiled = crate::common::compile_body(
            "type N {\n    body: Text\n    picture: Option<File>\n}\n
         action put(n: N, picture: File) {\n    n.picture = picture\n}",
        );
        let note = compiled
            .meta
            .types
            .iter()
            .find(|t| t.name == "N")
            .expect("the type");
        let picture = note
            .fields
            .iter()
            .find(|f| f.name == "picture")
            .expect("the field");
        assert_eq!(picture.ty, "Option<File>");
        let put = compiled
            .meta
            .actions
            .iter()
            .find(|a| a.name == "put")
            .expect("the action");
        assert_eq!(put.params.get(1).map(|p| p.ty.as_str()), Some("File"));
    }
}

/// A template's type parameter that no argument binds (a defaulted `Option<M>` the call leaves
/// `.none`) still yields a module that validates: the branch reading it never runs, but the host
/// refuses a module whose dead code has the wrong type.
#[test]
fn a_type_parameter_a_call_leaves_unbound_still_validates() {
    let c = crate::common::compile_body(
        "type Note {\n    body: Text\n}\ntype Book {\n    notes: Collection<Note>\n}\nroot book: Book\ndefault view book for Book\nview latest<M>(count: Int, last: Option<M> = .none) {\n    text(\"{count}\")\n    if let m = last, made = created(m) {\n        ui.Avatar(who: made.who)\n        text(meta(m).title)\n        ui.Time(made.at)\n    }\n}\nview book(b: Book) {\n    latest(b.notes.len())\n    latest(b.notes.len(), last: b.notes.last())\n}\n",
    );
    validate(&c.wasm);
}
