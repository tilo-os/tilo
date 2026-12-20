use crate::common::fixture;
use tilolang::{parse, print_module};

const DEMO: &str = r#"app so.tilo.demo "Demo \"quoted\""

use so.tilo.todo as todo
use so.tilo.other

/// A record.
type T {
    /// A counter.
    a: Int merge counter = -1
    b: Float = 1.5
    c: Text merge register = "x\n\{y\}"
    d: Option<Int> = .none
    e: List<(Int, Text)>
    s: Shape = .dot
}

/// A sum type.
enum Shape {
    dot
    /// A line.
    line(len: Int)
    box(w: Int, h: Text)
}

root T

default view v for todo.TodoList

fn calc(x: Int, y: Int) -> Int {
    let z: Int = (x + y) * 2 - -x % 3
    if z > 1 and not (y < 2) or x == 0 {
        return z
    } else if z == 5 {
        return 5
    } else {
        return if x > 1 { x } else { y }
    }
}

fn area(s: Shape) -> Int {
    let k = {
        let base = 2
        base * 3
    }
    match s {
        .dot => 0,
        .line(n) => n * k,
        .box(w, _) => {
            let twice = w * 2
            twice
        }
    }
}

action f(l: todo.TodoList) -> Result<(), Text> {
    let m = [1, 2].map(i -> i + 1)
    todo.add(l, "a {m.len()} b {"nested {1}"}")
    let r = @todo.TodoList:01J8ZK4T
    let t = (1, "two", 3.0e2)
    let s = Shape.box(w: 1, h: "x")
    try todo.rename(l, "n")
}

action a(l: T) -> Int {
    for i in [1, 2, 3] {
        l.a += i
    }
    l.s = .line(len: 2)
    return 1
}

view v(l: todo.TodoList) {
    state order: Shape = .dot
    state picked: Option<Int> = .none
    stack(gap: .section, align: .center) {
        for i in l.items {
            if i.done {
                text("done", role: .caption)
            } else if picked == .some(1) {
                text("picked")
            } else {
                text(i.title) as t
            }
        }
        match order {
            .dot => text("dot"),
            .line(n) => text("{n}"),
            .box(w, h) => {
                text(h)
            }
        }
        button("Line", on: set(order, .line(len: 3)))
        list(l.items) { i -> text(i.title) }
    }
}

scenario "one line" {
    let t = root T
    invoke(a(t), by: invoker, at: 2026-06-29T07:02Z, from: t)
}
"#;

fn print_of(src: &str) -> String {
    print_module(&parse(src).unwrap_or_else(|d| panic!("{d:#?}")))
}

tilo_test_env::scenario! {
    /// The printer: canonical text that parses back, with ids, spans and the app header's facts.
    fn printing_is_canonical_and_parses_back_to_the_same_tree;

    phase a_root_field_is_not_a_qualified_type;
    {
        let src = r#"app test.shelf "Shelf"

type Shelf {
    labels: List<Text>
}

root Shelf
default view shelf_view for Shelf

view shelf_view(s: Shelf) {
    ui.Text("Shelf")
}

fn labels() -> List<Text> {
    let shelf = (root Shelf)
    let names = (shelf.labels)
    return ((root Shelf).labels.filter(s -> s != "")).map(s -> s)
}
"#;
        crate::common::compile(src);
        let printed = print_of(src);
        crate::common::compile(&printed);
        assert!(printed.contains("let shelf = root Shelf\n"));
        assert!(printed.contains("let names = shelf.labels\n"));
        assert!(printed.contains("(root Shelf).labels.filter"));
        assert_eq!(print_of(&printed), printed);
    }

    phase printing_is_idempotent_on_the_demo;
    {
        let once = print_of(DEMO);
        let twice = print_of(&once);
        assert_eq!(once, twice);
    }

    phase printed_text_parses_to_the_same_tree;
    {
        let a = parse(DEMO).expect("demo parses");
        let b = parse(&print_module(&a)).expect("printed demo parses");
        assert_eq!(print_module(&a), print_module(&b));
        assert_eq!(a.items.len(), b.items.len());
    }

    phase fixtures_are_canonical;
    {
        for name in ["counter.tl", "todo.tl", "cleanup.tl"] {
            let src = fixture(name);
            assert_eq!(print_of(&src), src, "{name} is not in canonical form");
        }
    }

    phase precedence_and_parentheses_survive;
    {
        let src = "app t.x \"X\"\n\nfn f(a: Int, b: Int) -> Int {\n    return (a + b) * (a - b) / -(a % b)\n}\n";
        assert_eq!(print_of(src), src);
    }

    phase an_apps_engine_option_survives_printing;
    {
        // A package that shows a web page names the runtime its window runs: rewriting the
        // source must keep the option, or the page stops being shown.
        let src = "app t.x \"X\" (engine: \"tilo-runtime/2026.10.23-chromium\")\n\nfn f() -> Int {\n    return 1\n}\n";
        assert_eq!(print_of(src), src);
    }

    phase a_fields_history_words_print_as_written_and_reach_its_catalogue;
    {
        // What history says a change of a field did is kept through printing, a count of one
        // picks its own words in the catalogue, and a secret field's words never read its value.
        let src = "app t.x \"X\"\n\ntype Policy {\n    hourly: Int (label: \"Hourly\", changed: \"keeps {after} hourly backups\", changed_one: \"keeps one hourly backup\") = 24\n    code: Text (secret, changed: \"changed the code\")\n}\n";
        assert_eq!(print_of(src), src);
        let catalogue = tilolang::messages::source_catalogue(&crate::common::compile(src).meta);
        assert!(
            catalogue.contains("    .changed = { $new ->\n        [one] keeps one hourly backup\n       *[other] keeps { $new } hourly backups\n    }"),
            "{catalogue}"
        );
        assert!(catalogue.contains("    .changed = changed the code"), "{catalogue}");
        assert_eq!(
            crate::common::codes("type P {\n    code: Text (secret, changed: \"set it to {after}\")\n}"),
            vec!["E090"]
        );
    }

    phase a_parameter_marker_prints_as_it_is_written;
    {
        let src = "app t.x \"X\"\n\ntype Item {\n    title: Text\n    saved: Bool\n}\n\naction move(i: Item, above: Option<Item> (above)) {\n    i.title = \"x\"\n}\n\naction keep(i: Item, saved: Bool (label: \"On the Watch later list\") = not i.saved) {\n    i.saved = saved\n}\n\naction sign_in(i: Item, token: Text (secret)) {\n    i.title = token\n}\n";
        assert_eq!(print_of(src), src);
    }

    phase a_keyword_names_a_case_after_a_dot;
    {
        let src = "app t.x \"X\"\n\nview v() {\n    ui.Button(\"Text\", icon: .type)\n}\n";
        assert_eq!(print_of(src), src);
    }

    phase a_views_clock_prints_as_it_is_written_and_a_slot_of_its_name_stays_a_slot;
    {
        let src = "app t.x \"X\"\n\ntype C {\n    n: Int merge counter\n}\n\naction step(c: C) {\n    c.n += 1\n}\n\nview v(c: C) {\n    every 1s: step(c)\n    if c.n > 2 {\n        after Duration(c.n): step(c)\n    }\n}\n";
        assert_eq!(print_of(src), src);
        crate::common::compile(src);
        let slot = "app t.x \"X\"\n\ntemplate view pair(before: View, after: View) {\n    row {\n        before\n        after\n    }\n}\n";
        assert_eq!(print_of(slot), slot);
    }

    phase doc_comments_are_kept;
    {
        let out = print_of(&fixture("counter.tl"));
        assert!(out.contains("/// Add one to the counter."));
        assert!(out.contains("/// The current value."));
    }

    phase comments_are_dropped_and_continuation_lines_join;
    {
        let src = "app t.x \"X\"\n// gone\nfn f(l: List<Int>) -> Int {\n    return l\n        .filter(x -> x > 1)\n        .count(x -> true)\n}\n";
        let out = print_of(src);
        assert!(
            out.contains("return l.filter(x -> x > 1).count(x -> true)"),
            "{out}"
        );
        assert!(!out.contains("gone"));
    }

    phase every_declaration_and_ui_call_has_an_id_and_a_span;
    {
        let m = parse(&fixture("todo.tl")).expect("parses");
        let mut ids = std::collections::BTreeSet::new();
        for item in &m.items {
            match item {
                tilolang::ast::Item::Type(t) => {
                    assert!(ids.insert(t.node));
                    for f in &t.fields {
                        assert!(ids.insert(f.node));
                        assert!(f.span.end > f.span.start);
                    }
                }
                tilolang::ast::Item::Action(a) => {
                    assert!(ids.insert(a.node) && a.span.end > a.span.start);
                }
                tilolang::ast::Item::Fn(f) => assert!(ids.insert(f.node)),
                tilolang::ast::Item::View(v) => assert!(ids.insert(v.node)),
                _ => {}
            }
        }
        assert!(ids.len() > 8);
    }

    phase the_native_vocabulary_is_canonical_and_round_trips;
    {
        assert_eq!(print_of(NATIVE), NATIVE);
        crate::common::compile(NATIVE);
        let a = parse(NATIVE).expect("parses");
        let b = parse(&print_module(&a)).expect("printed text parses");
        assert_eq!(print_module(&a), print_module(&b));
    }

    phase facts_on_one_line_and_lists_in_braces_print_canonically;
    {
        let src = "app t.x \"X\"\nview v(l: L) {\n    facts(l) { text(\"a\") }\n    list(l.items) { i -> text(i.t) }\n}\n";
        let want = "app t.x \"X\"\n\nview v(l: L) {\n    facts(l) {\n        text(\"a\")\n    }\n    list(l.items) { i ->\n        text(i.t)\n    }\n}\n";
        assert_eq!(print_of(src), want);
    }

    phase the_app_header_names_the_ids_the_app_had_before_and_they_reach_the_metadata;
    {
        let src = "app so.tilo.tasks \"Tasks\" (category: .office, previously: so.tilo.lang.todo)\n\ntype N {\n    a: Int\n}\n";
        let module = parse(src).expect("parses");
        assert_eq!(module.app.previously, vec!["so.tilo.lang.todo".to_owned()]);
        assert_eq!(print_module(&module), src);
        let compiled = crate::common::compile_with(src, &[]).expect("compiles");
        assert_eq!(
            compiled.meta.previously,
            vec!["so.tilo.lang.todo".to_owned()]
        );
        let several = "app so.tilo.tasks \"Tasks\" (previously: [so.tilo.lang.todo, so.tilo.todo])\n\ntype N {\n    a: Int\n}\n";
        let module = parse(several).expect("parses");
        assert_eq!(module.app.previously.len(), 2);
        assert_eq!(print_module(&module), several);
    }

    phase the_app_header_declares_the_splash_budget_and_it_reaches_the_metadata;
    {
        let src = "app so.tilo.chat \"Chat\" (category: .network, splash_budget: 250)\n\ntype N {\n    a: Int\n}\n";
        let module = parse(src).expect("parses");
        assert_eq!(module.app.splash_budget, Some(250));
        assert_eq!(print_module(&module), src);
        let compiled = crate::common::compile_with(src, &[]).expect("compiles");
        assert_eq!(compiled.meta.splash_budget, Some(250));
        let plain = crate::common::compile_with("app t.x \"X\"\ntype N {\n    a: Int\n}\n", &[])
            .expect("compiles");
        assert_eq!(plain.meta.splash_budget, None);
    }

    phase the_app_header_declares_the_view_its_window_opens_and_it_reaches_the_metadata;
    {
        let src = "app t.pane \"Pane\" (window: compact for Panel)\n\ntype Panel {\n    title: Text\n}\n\nroot panel: Panel\n\nview whole(p: Panel) {\n    ui.Text(\"{p.title}\", role: .title)\n}\n\nview compact(p: Panel) {\n    ui.Text(\"{p.title}\", role: .title)\n}\n\ndefault view whole for Panel\n";
        let module = parse(src).expect("parses");
        let window = module.app.window.as_ref().expect("the window's view");
        assert_eq!(window.view.name, "compact");
        assert_eq!(window.root.name, "Panel");
        assert_eq!(print_module(&module), src, "the canonical form keeps the option");
        let compiled = crate::common::compile_with(src, &[]).expect("compiles");
        let opening = compiled.meta.window.as_ref().expect("the window's opening");
        assert_eq!(
            opening.root,
            compiled
                .meta
                .types
                .iter()
                .find(|ty| ty.name == "Panel")
                .expect("the type")
                .id
        );
        assert_eq!(
            Some(&opening.view),
            compiled
                .meta
                .views
                .iter()
                .find(|view| view.name == "compact")
                .map(|view| &view.id),
            "the window opens the view it declares, not the root's default view"
        );
    }

    phase the_app_header_names_its_icon_and_category_and_they_reach_the_metadata;
    {
        let src = "app so.tilo.notes \"Notes\" (icon: .file_text, category: .office)\n\ntype N {\n    a: Int\n}\n";
        let module = parse(src).expect("parses");
        assert_eq!(module.app.icon.as_deref(), Some("file_text"));
        assert_eq!(module.app.category.as_deref(), Some("office"));
        assert_eq!(
            print_module(&module),
            src,
            "the canonical form keeps the options"
        );
        let compiled = crate::common::compile_with(src, &[]).expect("compiles");
        assert_eq!(compiled.meta.icon.as_deref(), Some("file_text"));
        assert_eq!(compiled.meta.category.as_deref(), Some("office"));
        let plain = crate::common::compile_with("app t.x \"X\"\ntype N {\n    a: Int\n}\n", &[])
            .expect("compiles");
        assert_eq!((plain.meta.icon, plain.meta.category), (None, None));
        for bad in [
            "app t.x \"X\" (category: .weird)\n",
            "app t.x \"X\" (colour: .red)\n",
            "app t.x \"X\" (icon: .a, icon: .b)\n",
            "app t.x \"X\" (icon: \"a.svg\")\n",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    phase the_app_header_names_its_tag_line_and_keywords_and_they_reach_the_metadata;
    {
        let src = "app so.tilo.notes \"Notes\" (tagline: \"Notes you write together\", keywords: [\"note\", \"memo\"])\n\ntype N {\n    a: Int\n}\n";
        let module = parse(src).expect("parses");
        assert_eq!(module.app.tagline.as_deref(), Some("Notes you write together"));
        assert_eq!(module.app.keywords, vec!["note".to_owned(), "memo".to_owned()]);
        assert_eq!(print_module(&module), src, "the canonical form keeps them");
        let compiled = crate::common::compile_with(src, &[]).expect("compiles");
        assert_eq!(
            compiled.meta.tagline.as_deref(),
            Some("Notes you write together")
        );
        assert_eq!(compiled.meta.keywords, vec!["note".to_owned(), "memo".to_owned()]);
        let plain = crate::common::compile_with("app t.x \"X\"\ntype N {\n    a: Int\n}\n", &[])
            .expect("compiles");
        assert_eq!((plain.meta.tagline, plain.meta.keywords), (None, Vec::new()));
        for bad in [
            "app t.x \"X\" (tagline: \"a\", tagline: \"b\")\n",
            "app t.x \"X\" (keywords: [\"a\"], keywords: [\"b\"])\n",
            "app t.x \"X\" (tagline: .a)\n",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}

/// Every construct of the native vocabulary, in canonical form.
const NATIVE: &str = r#"app so.tilo.notes "Notes" (icon: .file_text, category: .office)

type Note {
    title: Text
    body: Text merge text = ""
    pinned: Bool = false
}

type Notebook {
    notes: Collection<Note>
}

enum NoteFilter {
    /// All notes
    all (icon: .file_text)
    pinned (icon: .pin)
    recent
}

root Notebook

default view notebook for Notebook

default view note for Note

row view note_row for Note

/// Start a note.
primary action new_note(nb: Notebook) -> Note (icon: .plus) {
    return nb.notes.insert(Note(title: ""))
}

destructive action delete(nb: Notebook, n: Note) (icon: .trash_2, label: "Delete note") {
    nb.notes.remove(n)
}

action pin(n: Note) -> Bool (icon: .pin) {
    n.pinned = true
    return true
}

view note_row(n: Note) {
    row(n.title, secondary: n.body, mark: if n.pinned { .pin })
}

view notebook(nb: Notebook) {
    state shown: NoteFilter = NoteFilter.all
    std.list(nb.notes) { (n, at) ->
        ui.ListItem(item: n, presence: at)
    }
}

view note(n: Note) {
    std.document(n) {
        section("About") {
            facts(n)
        }
        button(pin(n))
    }
}

/// A notebook to take shots of.
scenario "a week of notes" {
    let nb = root Notebook
    new_note(nb)
    let mia = person("Mia")
    invoke(new_note(nb), by: mia)
}
"#;
